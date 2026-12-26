//! The battery and the deep sleep: what the gauge reports, what forbids a sleep, the shutdown of
//! the I2C peripherals, the wait for the wake pins to rest, and the sleep itself. The pure
//! decisions live in `power_logic` and `rules`, and the badge decides when it sleeps.

use core::cell::Cell;

use embassy_embedded_hal::shared_bus::I2cDeviceError;
use embassy_sync::{
    blocking_mutex::{Mutex, raw::CriticalSectionRawMutex},
    signal::Signal,
};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_hal::{
    gpio::{Event, Input, InputConfig, Pull, WakeupConfig},
    peripherals::{GPIO, GPIO0, GPIO3, GPIO11, LPWR},
    rtc_cntl::sleep::{LowPower, RtcSleepConfig},
    system::software_reset,
};
use log::{error, info};

use board_model::rules::{SleepInputs, activity};

use crate::{
    BUTTON_EVENTS, Device, TOUCH_EVENTS, axp2101, net, ota,
    power_logic::{awaits_gauge, blocker},
};

/// The shared I2C bus.
type BusMutex = embassy_sync::mutex::Mutex<CriticalSectionRawMutex, crate::Bus>;
type I2cError = esp_hal::i2c::master::Error;

/// Longest wait for `bus_task` to finish.
const BUS_WAIT: Duration = Duration::from_secs(1);
/// Longest wait for the bus freeze.
const FREEZE_WAIT: Duration = Duration::from_millis(100);
/// Longest wait for the wake pins to rest.
const REST_LIMIT_MS: u64 = 5_000;
/// Step of the wait for the wake pins.
const REST_STEP_MS: u64 = 10;
/// Number of steps in a row for which the pins must rest.
const REST_STEPS: u32 = 6;
/// Delay after which the wake line is logged again, from the start of the program.
const REPORT_AFTER_MS: u64 = 10_000;

/// Asks `bus_task` to power the peripherals down.
static STOP_BUS: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Raised by `bus_task` once the peripherals are down.
static BUS_DONE: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Asks `bus_task` to take the bus for good.
static FREEZE_BUS: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Raised by `bus_task` once it holds the bus.
static BUS_FROZEN: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Name of the pin that ended the last sleep.
static WAKE_PIN: Mutex<CriticalSectionRawMutex, Cell<Option<&'static str>>> =
    Mutex::new(Cell::new(None));
/// Time of the first frame, in milliseconds since the start.
static FIRST_FRAME_MS: Mutex<CriticalSectionRawMutex, Cell<Option<u64>>> =
    Mutex::new(Cell::new(None));

/// The last charge read, in percent, and whether USB is present.
type Reading = (Option<u8>, bool);

/// The last reading of the gauge, `None` before the first good one.
static SAMPLE: Mutex<CriticalSectionRawMutex, Cell<Option<Reading>>> = Mutex::new(Cell::new(None));

/// Records a good gauge reading. A failed read is not published, so the last reading stays, and
/// so does the last charge read while no battery is connected.
pub fn publish(sample: &axp2101::Telemetry) {
    SAMPLE.lock(|cell| {
        let last = cell.get().and_then(|(percent, _)| percent);
        cell.set(Some((sample.battery_percent.or(last), sample.usb_present)));
    });
}

/// The charge in percent, if ever read, and whether USB is present. `None` until the first good
/// reading.
pub fn sample() -> Option<Reading> {
    SAMPLE.lock(Cell::get)
}

/// Whether the sleep must wait now: for an update, a self-test, a Wi-Fi join, or the first gauge
/// reading. A flash save does not: `net::prepare_sleep` waits for it.
pub fn blocked() -> bool {
    if awaits_gauge(sample().is_some(), Instant::now().as_millis()) {
        return true;
    }
    blocker(activity(SleepInputs {
        update: ota::status(),
        work: net::work(),
        self_test: ota::awaiting_verdict(),
        mic: None,
        replay_pending: false,
        tone: false,
        campaign: false,
        soak: false,
    }))
    .is_some()
}

/// Keeps the name of the pin that woke the board, or `None` after a power-on or a reset.
pub fn record_wake(pin: Option<&'static str>) {
    WAKE_PIN.lock(|cell| cell.set(pin));
}

/// The pin that ended the last sleep, if any.
pub fn pin_that_woke(touch: &Input<'_>, boot: &Input<'_>, pwr: &Input<'_>) -> Option<&'static str> {
    [(touch, "touch"), (boot, "BOOT"), (pwr, "PWR")]
        .into_iter()
        .find_map(|(pin, name)| pin.caused_wakeup().then_some(name))
}

fn log_wake() {
    let pin = WAKE_PIN.lock(|cell| cell.get()).unwrap_or("none");
    match FIRST_FRAME_MS.lock(|cell| cell.get()) {
        Some(ms) => info!("Wake: pin={pin}, first frame at {ms} ms"),
        None => info!("Wake: pin={pin}, first frame not yet drawn"),
    }
}

/// Called once the first frame is on the screen. Only the first call counts, and it writes the
/// wake line.
pub fn first_frame(now_ms: u64) {
    if FIRST_FRAME_MS.lock(|cell| cell.replace(Some(now_ms)).is_none()) {
        log_wake();
    }
}

/// Writes the wake line again 10 s after the start, when the serial monitor is surely attached.
#[embassy_executor::task]
pub async fn report_wake() {
    Timer::at(Instant::from_millis(REPORT_AFTER_MS)).await;
    log_wake();
}

/// One I2C transaction on the shared bus. An empty `read` is a plain write.
async fn transact(
    device: &mut Device,
    addr: u8,
    write: &[u8],
    read: &mut [u8],
) -> Result<(), I2cError> {
    let result = if read.is_empty() {
        embedded_hal_async::i2c::I2c::write(device, addr, write).await
    } else {
        embedded_hal_async::i2c::I2c::write_read(device, addr, write, read).await
    };
    result.map_err(|err| match err {
        I2cDeviceError::I2c(source) => source,
        I2cDeviceError::Config => unreachable!("I2cDevice does not reconfigure the bus"),
    })
}

/// QMI8658 identity register.
const IMU_WHO_AM_I: u8 = 0x00;
/// QMI8658 CTRL1 register. Bit 0 switches the internal oscillator off.
const IMU_CTRL1: u8 = 0x02;
/// QMI8658 CTRL7 register (sensor enables).
const IMU_CTRL7: u8 = 0x08;

/// Puts the IMU in power-down. It looks for the chip at 0x6B, then at 0x6A, and tells whether it
/// found one.
async fn imu_stop(device: &mut Device) -> Result<bool, I2cError> {
    for address in [0x6b, 0x6a] {
        let mut id = [0];
        if transact(device, address, &[IMU_WHO_AM_I], &mut id)
            .await
            .is_ok()
            && id[0] == 0x05
        {
            transact(device, address, &[IMU_CTRL7, 0x00], &mut []).await?;
            let mut ctrl1 = [0];
            transact(device, address, &[IMU_CTRL1], &mut ctrl1).await?;
            transact(device, address, &[IMU_CTRL1, ctrl1[0] | 1], &mut []).await?;
            return Ok(true);
        }
    }
    Ok(false)
}

/// Powers the IMU and ALDO1 down when `enter` asks, then tells that it is done. It runs in the
/// input thread, where the I2C bus tasks live.
#[embassy_executor::task]
pub async fn bus_task(mut device: Device, bus: &'static BusMutex) {
    STOP_BUS.wait().await;
    match imu_stop(&mut device).await {
        Ok(true) => info!("Sleep: IMU in power-down"),
        Ok(false) => error!("Sleep: no IMU found at 0x6B or 0x6A"),
        Err(err) => error!("Sleep: IMU power-down failed: {err:?}"),
    }
    let mut transport = async |addr: u8, write: &[u8], read: &mut [u8]| {
        transact(&mut device, addr, write, read).await
    };
    match axp2101::set_aldo1(&mut transport, false).await {
        Ok(_) => info!("Sleep: ALDO1 off"),
        Err(err) => error!("Sleep: ALDO1 off failed: {err:?}"),
    }
    BUS_DONE.signal(());
    FREEZE_BUS.wait().await;
    // The guard is never released: no other task touches the bus until the chip sleeps.
    let _frozen = bus.lock().await;
    BUS_FROZEN.signal(());
    core::future::pending::<()>().await;
}

/// Empties the touch and button queues, so that a full queue never blocks the tasks that feed them.
fn drain_queues() {
    while TOUCH_EVENTS.try_receive().is_ok() {}
    while BUTTON_EVENTS.try_receive().is_ok() {}
}

/// Names the pins that are not at rest: the touch signal rests high, BOOT high and PWR low.
fn pins_not_at_rest(
    touch: &Input<'_>,
    boot: &Input<'_>,
    pwr: &Input<'_>,
) -> [Option<&'static str>; 3] {
    [
        touch.is_low().then_some("touch"),
        boot.is_low().then_some("BOOT"),
        pwr.is_high().then_some("PWR"),
    ]
}

/// Waits until the three wake pins rest for 50 ms in a row. Gives up after 5 s and reboots, since a
/// pin that is already at its wake level would end the sleep at once.
async fn wait_for_rest(touch: &Input<'_>, boot: &Input<'_>, pwr: &Input<'_>) {
    let mut rested = 0;
    let mut waited = 0;
    while rested < REST_STEPS {
        if waited >= REST_LIMIT_MS {
            let faulty = pins_not_at_rest(touch, boot, pwr);
            error!("Sleep: pins not at rest after 5 s: {faulty:?}, restarting");
            software_reset();
        }
        Timer::after_millis(REST_STEP_MS).await;
        waited += REST_STEP_MS;
        drain_queues();
        if pins_not_at_rest(touch, boot, pwr)
            .iter()
            .all(Option::is_none)
        {
            rested += 1;
        } else {
            rested = 0;
        }
    }
}

/// Drives GPIO 46 (amplifier enable) low, then holds GPIO 1 and GPIO 2 (reset lines, high). The
/// registers are written directly, as `set_pad_hold` does, because the `Output`s of these pins
/// belong to other tasks and creating them again would release the reset lines for a moment.
///
/// GPIO 1 and 2 are RTC pads, so their hold lasts through deep sleep. GPIO 46 is not held: the
/// external pull-down R31 keeps the amplifier off once the pin is no longer driven. The
/// `Output::new` calls of the next boot release the holds.
fn hold_outputs() {
    // GPIO 46 is bit 14 of the high bank (GPIO 32 and up).
    GPIO::regs()
        .out1_w1tc()
        // SAFETY: the write-one-to-clear field takes any mask, and only the bit of GPIO 46 is set.
        .write(|w| unsafe { w.out1_w1tc().bits(1 << (46 - 32)) });
    LPWR::regs()
        .pad_hold()
        .modify(|_, w| w.touch_pad1().set_bit().touch_pad2().set_bit());
}

/// Arms the wake pins and sleeps. It comes back only when the sleep was refused.
fn arm_and_sleep<'a>(
    touch: &mut Input<'a>,
    boot: &mut Input<'a>,
    pwr: &mut Input<'a>,
    lpwr: LPWR<'static>,
) {
    // One critical section for the arming and the sleep: without it, the interrupt handler of the
    // asynchronous pin tasks would remove the listening before the chip sleeps.
    critical_section::with(|_| {
        hold_outputs();
        let config = WakeupConfig::default().with_low_power_path(true);
        for (pin, event) in [
            (&mut *touch, Event::LowLevel),
            (&mut *boot, Event::LowLevel),
            (&mut *pwr, Event::HighLevel),
        ] {
            if let Err(err) = pin.apply_wakeup_config(&config) {
                error!("Sleep: wake pin configuration failed: {err}");
            }
            pin.listen(event);
        }
        LowPower::new(lpwr).sleep_deep_with_rejection(RtcSleepConfig::deep());
    });
}

/// Enters deep sleep. The radio needs no step of its own: the sleep entry of esp-hal powers it
/// down, and a refused sleep ends in a restart anyway.
pub async fn enter(lpwr: LPWR<'static>) -> ! {
    // Clear answers left by an earlier attempt, so that none is taken for this one.
    BUS_DONE.reset();
    BUS_FROZEN.reset();
    FREEZE_BUS.reset();
    STOP_BUS.signal(());
    if with_timeout(BUS_WAIT, BUS_DONE.wait()).await.is_err() {
        error!("Sleep: the I2C shutdown did not finish in 1 s");
    }
    // SAFETY: the tasks that own these pins only read them and write nothing to their registers,
    // and the program stops here, so nothing else uses them from now on.
    let (mut touch, mut boot, mut pwr) = unsafe {
        (
            Input::new(GPIO11::steal(), InputConfig::default().with_pull(Pull::Up)),
            Input::new(GPIO0::steal(), InputConfig::default()),
            Input::new(GPIO3::steal(), InputConfig::default()),
        )
    };
    wait_for_rest(&touch, &boot, &pwr).await;
    // The freeze comes after the rest wait: until then `read_touch` must keep reading the touch
    // chip, or its interrupt line stays low. A touch in the next milliseconds makes the hardware
    // refuse the sleep, and the restart below handles it.
    FREEZE_BUS.signal(());
    if with_timeout(FREEZE_WAIT, BUS_FROZEN.wait()).await.is_err() {
        error!("Sleep: the I2C bus was not frozen in 100 ms");
    }
    arm_and_sleep(&mut touch, &mut boot, &mut pwr, lpwr);
    error!("Sleep: refused, restarting");
    software_reset()
}
