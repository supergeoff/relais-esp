//! The battery and the deep sleep: what the gauge reports, what woke the board, what forbids a
//! sleep, the shutdown of the I2C peripherals, the wait for the wake pins to rest, and the sleep
//! itself. The pure decisions live in `power_logic` and `rules`, and the badge decides when it
//! sleeps.

use core::{
    cell::Cell,
    sync::atomic::{AtomicU8, Ordering},
};

use embassy_embedded_hal::shared_bus::I2cDeviceError;
use embassy_futures::select::{Either, select};
use embassy_sync::{
    blocking_mutex::{Mutex, raw::CriticalSectionRawMutex},
    signal::Signal,
    watch::{Receiver, Watch},
};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_hal::{
    gpio::{Event, Input, InputConfig, Pull, WakeupConfig},
    peripherals::{GPIO, GPIO0, GPIO3, GPIO11, LPWR},
    rtc_cntl::{
        SocResetReason, reset_reason,
        sleep::{LowPower, RtcSleepConfig},
    },
    system::{Cpu, software_reset},
};
use log::{error, info};

use board_model::{
    button::Key,
    power_logic::{Reset, Rest, timer_wake_ms, wake_key},
    rules::{SleepInputs, activity},
    touch,
};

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
/// Longest wait for the wake pins to rest, after which an active one is not armed.
const REST_LIMIT_MS: u64 = 5_000;
/// Step of the wait for the wake pins.
const REST_STEP_MS: u64 = 10;
/// Value of `PRESSED` for a restart made for a press of PWR.
const PWR_PRESSED: u32 = 0x5057_5221;

/// Survives a software reset, so that the press of PWR that stopped a sleep counts after it.
/// After a power-on it holds anything.
#[esp_hal::ram(unstable(rtc_fast, persistent))]
static mut PRESSED: u32 = 0;
/// What woke the board, as the log numbers it.
static CAUSE: AtomicU8 = AtomicU8::new(0);

/// Asks `bus_task` to power the peripherals down.
static STOP_BUS: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Raised by `bus_task` once the peripherals are down.
static BUS_DONE: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Asks `bus_task` to take the bus for good.
static FREEZE_BUS: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Raised by `bus_task` once it holds the bus.
static BUS_FROZEN: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// The last charge read, in percent, and whether USB is present.
type Reading = (Option<u8>, bool);

/// The last reading of the gauge, `None` before the first good one.
static SAMPLE: Mutex<CriticalSectionRawMutex, Cell<Option<Reading>>> = Mutex::new(Cell::new(None));

/// Whether the badge rests in light sleep, for the tasks that must slow down.
pub static REST: Watch<CriticalSectionRawMutex, bool, 4> = Watch::new();
/// Raised at each reading of the gauge.
pub static SAMPLED: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Asks `bus_task` to put the codecs and the IMU at rest (`true`) or back.
static CODECS: Signal<CriticalSectionRawMutex, bool> = Signal::new();
/// Raised by `bus_task` once it has done what `CODECS` asked.
static CODECS_DONE: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Period of the polling tasks while the badge rests.
const REST_PERIOD: Duration = Duration::from_secs(60);
/// Longest wait for the codecs.
const CODECS_WAIT: Duration = Duration::from_millis(500);

pub type Pace = Receiver<'static, CriticalSectionRawMutex, bool, 4>;

/// Waits `awake`, or 60 s while the badge rests. A change between the two ends the wait.
pub async fn nap(pace: &mut Pace, awake: Duration) {
    let rest = pace.try_get().unwrap_or(false);
    let period = if rest { REST_PERIOD } else { awake };
    select(Timer::after(period), pace.changed()).await;
}

/// Parks the codecs for the rest, or brings them back, and waits until it is done.
pub async fn codecs(rest: bool) {
    CODECS_DONE.reset();
    CODECS.signal(rest);
    if with_timeout(CODECS_WAIT, CODECS_DONE.wait()).await.is_err() {
        error!("Rest: the codecs did not answer in time");
    }
}

/// Records a good gauge reading. A failed read is not published, so the last reading stays, and
/// so does the last charge read while no battery is connected.
pub fn publish(sample: &axp2101::Telemetry) {
    SAMPLE.lock(|cell| {
        let last = cell.get().and_then(|(percent, _)| percent);
        cell.set(Some((sample.battery_percent.or(last), sample.usb_present)));
    });
    SAMPLED.signal(());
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
    }))
    .is_some()
}

/// The touch, BOOT and PWR pins, as the sleep uses them.
///
/// # Safety
///
/// Nothing else may configure these pins while the three live: at the start, before the tasks own
/// them, or on the way to sleep, when their tasks only read them.
unsafe fn wake_pins() -> (Input<'static>, Input<'static>, Input<'static>) {
    // SAFETY: as the caller promises.
    unsafe {
        (
            Input::new(GPIO11::steal(), InputConfig::default().with_pull(Pull::Up)),
            Input::new(GPIO0::steal(), InputConfig::default()),
            Input::new(GPIO3::steal(), InputConfig::default()),
        )
    }
}

/// The button that woke the board. To call once, at the start and before any other thread.
pub fn woken_by() -> Option<Key> {
    // SAFETY: only the main thread runs, and no task owns a pin yet.
    let (touch, boot, pwr) = unsafe { wake_pins() };
    // SAFETY: only this thread runs, here as in `restart`. It is cleared at once, so that a later
    // reset does not count the press again.
    let pressed = unsafe {
        let pressed = (&raw const PRESSED).read_volatile() == PWR_PRESSED;
        (&raw mut PRESSED).write_volatile(0);
        pressed
    };
    let reset = match reset_reason(Cpu::ProCpu) {
        Some(SocResetReason::CoreDeepSleep) => Reset::DeepSleep,
        Some(SocResetReason::CoreSw | SocResetReason::CpuSw) => Reset::Software,
        _ => Reset::Other,
    };
    let key = wake_key(reset, pressed, boot.caused_wakeup(), pwr.caused_wakeup());
    let cause = match key {
        Some(Key::Pwr) => 1,
        None if reset == Reset::DeepSleep && touch.caused_wakeup() => 2,
        Some(Key::Boot) => 3,
        None => 0,
    };
    CAUSE.store(cause, Ordering::Relaxed);
    key
}

/// 1 for PWR, 2 for touch, 3 for BOOT, 0 for anything else, as `woken_by` found it.
pub fn wake_cause() -> u8 {
    CAUSE.load(Ordering::Relaxed)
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

/// ES7210 address, and the writes that put it at rest: microphones, bias and analog part off,
/// then its clocks. The next start configures it again.
const ES7210: (u8, [[u8; 2]; 5]) = (
    0x40,
    [
        [0x4b, 0xff],
        [0x4c, 0xff],
        [0x40, 0xc0],
        [0x06, 0x07],
        [0x01, 0x7f],
    ],
);
/// The restart that ends the set-up of the ES7210, after its clocks and its power.
const ES7210_RESTART: [[u8; 2]; 2] = [[0x00, 0x71], [0x00, 0x41]];
/// ES8311 address, and the writes that switch the speaker codec off, a part of the suspend of
/// Espressif's `esp_codec_dev` driver in its order: DAC volume at zero, every analog block down,
/// the DAC down, digital reset, clocks off, and the reference down. `Es8311::standby` of the crate
/// writes only two of them. `Es8311::init` sets registers 0x00, 0x01, 0x0D, 0x0E and 0x12 again at
/// the next start, and `Es8311::volume_set` register 0x32.
const ES8311: (u8, [[u8; 2]; 6]) = (
    0x18,
    [
        [0x32, 0x00],
        [0x0e, 0xff],
        [0x12, 0x02],
        [0x00, 0x1f],
        [0x01, 0x00],
        [0x0d, 0xfc],
    ],
);

/// Writes a codec to rest. A failure is logged and ends the writes of that codec.
async fn rest_codec(device: &mut Device, name: &str, (address, writes): (u8, &[[u8; 2]])) {
    for pair in writes {
        if let Err(err) = transact(device, address, pair, &mut []).await {
            error!("Sleep: {name} not at rest: {err:?}");
            return;
        }
    }
}

/// The registers that the writes of `codec` change, with their values now. `None` when a read
/// failed.
async fn read_codec<const N: usize>(
    device: &mut Device,
    name: &str,
    codec: (u8, [[u8; 2]; N]),
) -> Option<[[u8; 2]; N]> {
    let mut saved = codec.1;
    for pair in &mut saved {
        let register = pair[0];
        if let Err(err) = transact(device, codec.0, &[register], &mut pair[1..]).await {
            error!("Rest: {name} not read: {err:?}");
            return None;
        }
    }
    Some(saved)
}

/// Writes a codec back from its rest.
async fn restore_codec(
    device: &mut Device,
    name: &str,
    address: u8,
    writes: impl Iterator<Item = [u8; 2]>,
) {
    for pair in writes {
        if let Err(err) = transact(device, address, &pair, &mut []).await {
            error!("Rest: {name} not restored: {err:?}");
        }
    }
}

/// Puts the IMU and the two codecs at rest when `enter` asks, then tells that it is done. It runs
/// in the input thread, where the I2C bus tasks live.
///
/// ALDO1, which powers the codecs, stays on: the board trial found both I2C lines held low after
/// the first sleep with ALDO1 off, and nothing but a power cycle is known to free them.
// The lint counts the future, which lives in the static storage of the task.
#[allow(clippy::large_stack_frames)]
#[embassy_executor::task]
pub async fn bus_task(mut device: Device, bus: &'static BusMutex) {
    // The codecs also rest and come back with a badge that rests in light sleep. Their registers
    // are read once, so that a bad restore is never taken for the values to come back to.
    let mut mics = None;
    let mut speaker = None;
    while let Either::Second(rest) = select(STOP_BUS.wait(), CODECS.wait()).await {
        if rest {
            if let Err(err) = imu_stop(&mut device).await {
                error!("Rest: IMU power-down failed: {err:?}");
            }
            if mics.is_none() {
                mics = read_codec(&mut device, "ES7210", ES7210).await;
            }
            if mics.is_some() {
                rest_codec(&mut device, "ES7210", (ES7210.0, &ES7210.1)).await;
            }
            if speaker.is_none() {
                speaker = read_codec(&mut device, "ES8311", ES8311).await;
            }
            if speaker.is_some() {
                rest_codec(&mut device, "ES8311", (ES8311.0, &ES8311.1)).await;
            }
        } else {
            // Last register first.
            let writes = speaker.iter().flat_map(|saved| saved.iter().rev().copied());
            restore_codec(&mut device, "ES8311", ES8311.0, writes).await;
            let writes = mics
                .iter()
                .flat_map(|saved| saved.iter().rev().copied().chain(ES7210_RESTART));
            restore_codec(&mut device, "ES7210", ES7210.0, writes).await;
        }
        CODECS_DONE.signal(());
    }
    match imu_stop(&mut device).await {
        Ok(true) => info!("Sleep: IMU in power-down"),
        Ok(false) => error!("Sleep: no IMU found at 0x6B or 0x6A"),
        Err(err) => error!("Sleep: IMU power-down failed: {err:?}"),
    }
    rest_codec(&mut device, "ES7210", (ES7210.0, &ES7210.1)).await;
    rest_codec(&mut device, "ES8311", (ES8311.0, &ES8311.1)).await;
    BUS_DONE.signal(());
    FREEZE_BUS.wait().await;
    // The guard is never released: no other task touches the bus until the chip sleeps.
    let _frozen = bus.lock().await;
    BUS_FROZEN.signal(());
    core::future::pending::<()>().await;
}

/// A press that came while the badge was going to sleep: whether PWR was among them.
type Press = Option<bool>;

/// Empties the touch and button queues, so that a full queue never blocks the tasks that feed
/// them, and keeps what was pressed. The screen loop emptied them before it asked for the sleep.
fn drain_queues(press: &mut Press) {
    while let Ok(event) = TOUCH_EVENTS.try_receive() {
        if matches!(event, touch::Event::Press(..)) {
            press.get_or_insert(false);
        }
    }
    while let Ok((key, _)) = BUTTON_EVENTS.try_receive() {
        *press.get_or_insert(false) |= key == Key::Pwr;
    }
}

/// Restarts the board, as a wake would. `pwr` makes the restart count as a wake by PWR.
fn restart(pwr: bool) -> ! {
    if pwr {
        // SAFETY: the program stops here.
        unsafe { (&raw mut PRESSED).write_volatile(PWR_PRESSED) };
    }
    ota::disarm_watchdog();
    software_reset()
}

/// Waits for the three wake pins to rest, 5 s at most, and gives those to arm. A press meanwhile
/// restarts the board at once, so that it is not lost.
async fn wait_for_rest(touch: &Input<'_>, boot: &Input<'_>, pwr: &Input<'_>) -> [bool; 3] {
    let mut rest = Rest::default();
    let mut press = None;
    let mut waited = 0;
    loop {
        Timer::after_millis(REST_STEP_MS).await;
        waited += REST_STEP_MS;
        drain_queues(&mut press);
        if let Some(pwr) = press {
            info!("Sleep: a press stopped it, restarting");
            restart(pwr);
        }
        // Touch and BOOT rest high, PWR low.
        if rest.step([touch.is_high(), boot.is_high(), pwr.is_low()]) || waited >= REST_LIMIT_MS {
            return rest.armed();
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

/// Keeps the RTC fast memory powered through the deep sleep. The bootloader notes the address of
/// the running image there, at its end, and skips the check of the image at the wake when it finds
/// it (`CONFIG_BOOTLOADER_SKIP_VALIDATE_IN_DEEP_SLEEP`). The bit is written by hand: esp-hal
/// clears it when it starts, and `RtcSleepConfig::set_rtc_fastmem_pd_en` writes no register on the
/// ESP32-S3. ESP-IDF sets it before every sleep.
fn keep_rtc_fast_memory() {
    LPWR::regs()
        .pwc()
        .modify(|_, w| w.fastmem_force_lpu().set_bit());
}

/// Arms the wake pins that rested and sleeps. It comes back only when the sleep was refused.
fn arm_and_sleep(mut pins: [Input<'_>; 3], armed: [bool; 3], lpwr: LPWR<'static>) {
    // One critical section for the arming and the sleep: without it, the interrupt handler of the
    // asynchronous pin tasks would remove the listening before the chip sleeps.
    critical_section::with(|_| {
        hold_outputs();
        keep_rtc_fast_memory();
        ota::disarm_watchdog();
        let config = WakeupConfig::default().with_low_power_path(true);
        let events = [Event::LowLevel, Event::LowLevel, Event::HighLevel];
        for ((pin, event), on) in pins.iter_mut().zip(events).zip(armed) {
            if on {
                if let Err(err) = pin.apply_wakeup_config(&config) {
                    error!("Sleep: wake pin configuration failed: {err}");
                }
                pin.listen(event);
            } else {
                pin.unlisten();
                let _ = pin.apply_wakeup_config(&WakeupConfig::default());
            }
        }
        let mut low_power = LowPower::new(lpwr);
        match timer_wake_ms(armed) {
            Some(ms) => low_power.set_wakeup_deadline(
                esp_hal::time::Instant::now() + esp_hal::time::Duration::from_millis(ms),
            ),
            None => low_power.clear_wakeup_deadline(),
        }
        low_power.sleep_deep_with_rejection(RtcSleepConfig::deep());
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
    let (touch, boot, pwr) = unsafe { wake_pins() };
    let armed = wait_for_rest(&touch, &boot, &pwr).await;
    // The freeze comes after the rest wait: until then `read_touch` must keep reading the touch
    // chip, or its interrupt line stays low. A touch in the next milliseconds makes the hardware
    // refuse the sleep, and the restart below handles it.
    FREEZE_BUS.signal(());
    if with_timeout(FREEZE_WAIT, BUS_FROZEN.wait()).await.is_err() {
        error!("Sleep: the I2C bus was not frozen in 100 ms");
    }
    if armed != [true; 3] {
        error!("Sleep: wake pins armed (touch, BOOT, PWR): {armed:?}");
    }
    // The last look before the point of no return.
    let mut press = None;
    drain_queues(&mut press);
    if let Some(pwr) = press {
        restart(pwr);
    }
    arm_and_sleep([touch, boot, pwr], armed, lpwr);
    error!("Sleep: refused, restarting");
    // SAFETY: the pins were given to `arm_and_sleep`, which has returned.
    let (_, _, pwr) = unsafe { wake_pins() };
    // PWR pressed right then refuses the sleep. A PWR that was not armed is stuck, not pressed.
    restart(armed[2] && pwr.is_high())
}
