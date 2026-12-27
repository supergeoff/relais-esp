#![no_std]
#![no_main]
#![deny(clippy::mem_forget, clippy::large_stack_frames)]

extern crate alloc;

use alloc::{boxed::Box, format, rc::Rc, string::ToString};
use core::{sync::atomic::Ordering, time::Duration};

use cst92xx::{CST92xx, Orientation, TouchConfig};

use embassy_embedded_hal::shared_bus::{I2cDeviceError, asynch::i2c::I2cDevice};
use embassy_executor::Spawner;
use embassy_futures::join::join;
use embassy_sync::{
    blocking_mutex::raw::CriticalSectionRawMutex, channel::Channel, mutex::Mutex, signal::Signal,
};
use embassy_time::{Delay, Instant, Timer, with_timeout};
use esp_backtrace as _;
use esp_hal::{
    Blocking,
    clock::CpuClock,
    dma_rx_buffer, dma_tx_buffer,
    gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull, WakeupConfig},
    i2c::master::{Config as I2cConfig, I2c, SoftwareTimeout},
    peripherals::{GPIO0, GPIO1, GPIO2, GPIO3, GPIO11, GPIO14, GPIO15, I2C1, LPWR},
    psram::{Psram, PsramConfig, PsramMode, SpiRamFreq},
    rng::Rng,
    rtc_cntl::{Rtc, WakeLock},
    spi::{
        Mode,
        master::{Config as SpiConfig, Spi, SpiDma},
    },
    system::Cpu,
    time::Rate,
    timer::timg::TimerGroup,
};
use esp_hal_co5300::{Co5300, Config};
use esp_rtos::{
    embassy::Executor,
    sleep,
    thread::{Stack, ThreadSpawner},
};
use log::{error, info, warn};
use slint::{
    PhysicalSize,
    platform::{
        Platform, PlatformError, WindowAdapter,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType, Rgb565Pixel},
    },
};

use static_cell::{ConstStaticCell, StaticCell};

use board_model::{
    badge::{
        app::BadgeApp,
        memory::{Memory, Notes},
        messages::{Failure, FromPhone, ToPhone},
        network,
        rest::{self, Rest},
        session::{self, Session},
        speaker::Chime,
        state::{Button as BadgeButton, Effect, WAKE_TURN, wake_take},
    },
    button::{self, Key},
    clock, credentials, digits, networks, ota_logic, power_logic, release, touch,
};

#[path = "main/audio.rs"]
mod audio;
#[path = "../axp2101.rs"]
mod axp2101;
#[path = "main/ble.rs"]
mod ble;
#[path = "main/board_bus.rs"]
mod board_bus;
#[path = "main/framebuffer.rs"]
mod framebuffer;
#[path = "main/http.rs"]
mod http;
#[path = "main/https.rs"]
mod https;
#[path = "main/https_time.rs"]
mod https_time;
#[path = "main/rest.rs"]
mod light_sleep;
#[path = "main/net.rs"]
mod net;
#[path = "main/ota.rs"]
mod ota;
#[path = "main/power.rs"]
mod power;
#[path = "main/records.rs"]
mod records;
#[path = "main/stack.rs"]
mod stack;
#[path = "main/store.rs"]
mod store;
#[path = "main/times.rs"]
mod times;

use button::{Button, Transition};
use framebuffer::{FRAME_HEIGHT, FRAME_WIDTH, FRAMEBUFFER_PIXELS};
use store::Store;

esp_bootloader_esp_idf::esp_app_desc!();

type Bus = I2c<'static, esp_hal::Async>;
type Device = I2cDevice<'static, CriticalSectionRawMutex, Bus>;
static I2C_BUS: StaticCell<Mutex<CriticalSectionRawMutex, Bus>> = StaticCell::new();
static IO_STACK: ConstStaticCell<Stack<8192>> = ConstStaticCell::new(Stack::new());
static IO_EXECUTOR: StaticCell<Executor> = StaticCell::new();
/// The I2C bus and the touch pins, given to the input thread once the codecs are set up.
static IO_BUS: Signal<CriticalSectionRawMutex, IoBus> = Signal::new();
/// Longest wait for the microphone of the wake take, chime included, before the radio starts.
const OPEN_LIMIT: embassy_time::Duration = embassy_time::Duration::from_millis(1_000);
/// Longest way to the deep sleep, all its own limits together with a margin.
const SLEEP_LIMIT: embassy_time::Duration = embassy_time::Duration::from_secs(40);

struct IoBus {
    i2c: I2c<'static, Blocking>,
    reset: GPIO2<'static>,
    irq: GPIO11<'static>,
}

/// The flash store. The control task holds it, so that its frame stays small.
static STORE: StaticCell<Store> = StaticCell::new();
/// Tries of the set-up of the touch chip.
const TOUCH_TRIES: u32 = 5;
const TOUCH_QUEUE_DEPTH: usize = 8;
static TOUCH_EVENTS: Channel<CriticalSectionRawMutex, touch::Event, TOUCH_QUEUE_DEPTH> =
    Channel::new();

const BUTTON_QUEUE_DEPTH: usize = 8;
static BUTTON_EVENTS: Channel<CriticalSectionRawMutex, Key, BUTTON_QUEUE_DEPTH> = Channel::new();

struct DisplayPlatform(Rc<MinimalSoftwareWindow>);

impl Platform for DisplayPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }

    fn duration_since_start(&self) -> Duration {
        Duration::from_micros(Instant::now().as_micros())
    }
}

/// Restarts the board after esp-backtrace has printed a panic, so a broken
/// update reaches the bootloader's rollback instead of hanging.
#[unsafe(no_mangle)]
fn custom_halt() -> ! {
    esp_hal::system::software_reset()
}

#[esp_rtos::main]
async fn main(spawner: Spawner) -> ! {
    // Nothing long is logged nor set up before the microphone of a wake by PWR is open.
    esp_println::logger::init_logger_from_env();
    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::max());
    let peripherals = esp_hal::init(config);
    stack::paint_main();
    // The amplifier stays off until the badge beeps.
    let amp = Output::new(peripherals.GPIO46, Level::Low, OutputConfig::default());
    // Read before the tasks take the pins.
    let woke = power::woken_by();
    // Finish cache/PSRAM setup before starting any worker or scheduler interrupts.
    let psram = Psram::new(
        peripherals.PSRAM,
        PsramConfig {
            mode: PsramMode::OctalSpi,
            ram_frequency: SpiRamFreq::Freq80m,
            ..Default::default()
        },
    );
    let (pointer, bytes) = psram.raw_parts();

    let timg0 = TimerGroup::new(peripherals.TIMG0);
    // The chip light-sleeps when every task waits and no wake lock is held. This one is released
    // only while the panel of a resting badge is off.
    WakeLock::acquire();
    esp_rtos::start_with_idle_hook(
        timg0.timer0,
        sleep::configure(peripherals.LPWR).light_sleep_hook,
    );
    // The buttons are watched from here on: a press during the boot waits for the screen.
    start_io_tasks(peripherals.GPIO0, peripherals.GPIO3);

    if let Some(layout) = framebuffer::psram_layout(pointer, bytes) {
        // SAFETY: The live PSRAM mapping is permanent. The checked layout keeps the aligned,
        // exclusively owned heap after the aligned framebuffer, within PSRAM.
        unsafe {
            esp_alloc::HEAP.add_region(esp_alloc::HeapRegion::new(
                pointer.add(layout.heap_offset),
                layout.heap_bytes,
                esp_alloc::MemoryCapability::External.into(),
            ));
        }
        // esp-alloc allocates from the first region with room, in insertion order. The internal
        // regions come after the PSRAM region, so Slint and the session keep using PSRAM and the
        // internal RAM stays free for the radio.
        esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 64 * 1024);
        esp_alloc::heap_allocator!(size: 36 * 1024);
        // The RWDT stays disarmed here. `ota::read_boot` arms it only while a self-test waits.
        ota::keep_watchdog(Rtc::new(peripherals.RTC_TIMER).rwdt);
        // The store opens before the radios: the Bluetooth needs the pairing that it keeps.
        let mut store = Store::new(peripherals.FLASH).and_then(|store| STORE.try_init(store));
        let memory = match store.as_mut() {
            Some(store) => store.load_memory().await,
            None => Memory::default(),
        };
        ble::install(new_session());
        match open_i2c(peripherals.I2C1, peripherals.GPIO15, peripherals.GPIO14) {
            Some(mut i2c) => {
                audio::init(&mut i2c).await;
                IO_BUS.signal(IoBus {
                    i2c,
                    reset: peripherals.GPIO2,
                    irq: peripherals.GPIO11,
                });
            }
            None => error!("I2C1 unavailable: no audio, gauge nor touch"),
        }
        audio::start(
            audio::Wires {
                i2s: peripherals.I2S0,
                dma: peripherals.DMA_CH1,
                mclk: peripherals.GPIO16,
                bclk: peripherals.GPIO9,
                ws: peripherals.GPIO45,
                din: peripherals.GPIO10,
                dout: peripherals.GPIO8,
            },
            amp,
        );
        // A software restart, as after an update, is not a wake: an image that waits for its
        // self-test never comes here.
        let early = match woke {
            Some(Key::Pwr) => open_wake_take(&memory).await,
            _ => None,
        };
        // The Bluetooth controller must exist before the Wi-Fi controller. Its set-up holds the
        // processor, so it comes once the microphone is open. The emulator has no radio.
        if !cfg!(feature = "sim") {
            ble::start(peripherals.BT, memory.bond);
        }
        // The control task runs in this executor (priority 0), next to Slint. The Wi-Fi starts
        // later.
        if let Some(store) = store {
            net::start(spawner, peripherals.WIFI, store);
        }
        match times::report(power::wake_cause()) {
            Ok(token) => spawner.spawn(token),
            Err(err) => error!("Times: task allocation failed: {err}"),
        }
        info!("Heap: {}", esp_alloc::HEAP.stats());

        let start_display = || -> Result<Co5300<'static>, ()> {
            let spi = Spi::new(
                peripherals.SPI2,
                SpiConfig::default()
                    .with_frequency(Rate::from_mhz(40))
                    .with_mode(Mode::_0),
            )
            .map_err(|err| error!("CO5300: SPI configuration failed: {err:?}"))?
            .with_sck(peripherals.GPIO38)
            .with_cs(peripherals.GPIO12)
            .with_sio0(peripherals.GPIO4)
            .with_sio1(peripherals.GPIO5)
            .with_sio2(peripherals.GPIO6)
            .with_sio3(peripherals.GPIO7)
            .with_dma(peripherals.DMA_CH0);
            init_display(spi, peripherals.GPIO1)
        };
        if let Ok(mut display) = start_display() {
            // The rollback test: this build fails before its self-test, so the bootloader
            // selects the previous image at the next reset. `cfg!` rather than `#[cfg]`, since a
            // cfg-gated panic would make the code after it unreachable in that build.
            if cfg!(feature = "ota-broken") {
                panic!("ota-broken: this build fails before its self-test");
            }
            // SAFETY: the framebuffer is at the start of the PSRAM, before the heap that the
            // checked layout gave, and nothing else refers to it. Slint 1.19.1 defines
            // Rgb565Pixel as repr(transparent) over u16; zero-initialize all pixels before
            // creating the exclusive slice.
            let framebuffer = unsafe {
                let pixels = pointer.cast::<Rgb565Pixel>();
                pixels.write_bytes(0, FRAMEBUFFER_PIXELS);
                core::slice::from_raw_parts_mut(pixels, FRAMEBUFFER_PIXELS)
            };
            // `run_badge` returns `Ok` only for a sleep.
            match run_badge(&mut display, framebuffer, memory, early).await {
                // SAFETY: the light sleep hook takes the same peripheral, but only while every
                // task waits with no wake lock, and one is held for good from here.
                Ok(()) => go_to_sleep(&mut display, unsafe { LPWR::steal() }).await,
                Err(err) => error!("Slint: startup failed: {err}"),
            }
        }
        // Without a screen, nothing would ever end the wake take and close the microphone.
        if early.is_some() {
            audio::discard(WAKE_TURN);
            ble::session(|session| session.push(ToPhone::Discard(WAKE_TURN)));
        }
    } else {
        error!("CO5300: unusable PSRAM framebuffer and Slint heap ({bytes} bytes)");
    }

    loop {
        info!("Waveshare Rust: PSRAM={bytes} bytes");
        Timer::after_secs(1).await;
    }
}

/// Opens the take of the PWR press that woke the board, before the screen exists, and returns once
/// the microphone runs. Gives the time it was asked, or `None` when no take opens.
async fn open_wake_take(memory: &Memory) -> Option<u64> {
    let beep = wake_take(memory)?;
    let opened_ms = Instant::now().as_millis();
    // The session takes the voice of the take from here on, and keeps it for the phone.
    ble::session(|session| session.push(ToPhone::Start(WAKE_TURN)));
    audio::open(WAKE_TURN, beep);
    if with_timeout(OPEN_LIMIT, audio::opened()).await.is_err() {
        warn!("Audio: the wake take is slow to open");
    }
    Some(opened_ms)
}

/// Saves what is pending, switches the panel off and puts it to sleep, then enters the deep sleep.
/// A panel error is logged and does not stop the sequence.
async fn go_to_sleep(display: &mut Co5300<'_>, lpwr: LPWR<'static>) -> ! {
    ota::guard_sleep(SLEEP_LIMIT);
    let (heap, stack) = times::memory();
    info!("Sleep: heap_min={heap} stack_left={stack}");
    net::prepare_sleep().await;
    audio::silence().await;
    // The phone learns at once that the badge is gone, and waits for its next wake.
    ble::close().await;
    if let Err(err) = display.display_off() {
        error!("CO5300: display off failed: {err:?}");
    }
    if let Err(err) = display.sleep_in() {
        error!("CO5300: sleep in failed: {err:?}");
    }
    power::enter(lpwr).await
}

/// Starts the input thread with the buttons. The I2C tasks join once `IO_BUS` gives the bus.
fn start_io_tasks(boot: GPIO0<'static>, pwr: GPIO3<'static>) {
    // Service I2C deadlines and GPIO input during the blocking QSPI transfer.
    // Bind the I2C interrupt on the core where this thread will stay.
    drop(
        ThreadSpawner::from_static(IO_STACK.take())
            .with_pinned_to(Cpu::current())
            .with_priority(1)
            .spawn(move || {
                IO_EXECUTOR.init_with(Executor::new).run(|spawner| {
                    let boot = Input::new(boot, InputConfig::default());
                    let pwr = Input::new(pwr, InputConfig::default());
                    match read_buttons(boot, pwr) {
                        Ok(token) => spawner.spawn(token),
                        Err(err) => error!("Buttons: task allocation failed: {err}"),
                    }
                    match bus_tasks(spawner) {
                        Ok(token) => spawner.spawn(token),
                        Err(err) => error!("I2C: task allocation failed: {err}"),
                    }
                });
            }),
    );
}

/// Starts the tasks that share the I2C bus, in the thread where its interrupt is bound.
#[embassy_executor::task]
async fn bus_tasks(spawner: Spawner) {
    let IoBus { i2c, reset, irq } = IO_BUS.wait().await;
    let bus = I2C_BUS.init(Mutex::new(i2c.into_async()));
    match power::bus_task(I2cDevice::new(bus), bus) {
        Ok(token) => spawner.spawn(token),
        Err(err) => error!("Sleep: task allocation failed: {err}"),
    }
    match poll_axp2101(I2cDevice::new(bus)) {
        Ok(token) => spawner.spawn(token),
        Err(err) => error!("AXP2101: task allocation failed: {err}"),
    }
    let irq = Input::new(irq, InputConfig::default().with_pull(Pull::Up));
    let reset = Output::new(reset, Level::High, OutputConfig::default());
    match read_touch(I2cDevice::new(bus), reset, irq) {
        Ok(token) => spawner.spawn(token),
        Err(err) => error!("CST92xx: task allocation failed: {err}"),
    }
}

fn open_i2c(
    i2c: I2C1<'static>,
    sda: GPIO15<'static>,
    scl: GPIO14<'static>,
) -> Option<I2c<'static, Blocking>> {
    let config = I2cConfig::default()
        .with_frequency(Rate::from_khz(100))
        .with_software_timeout(SoftwareTimeout::Transaction(
            esp_hal::time::Duration::from_millis(5),
        ));
    I2c::new(i2c, config)
        .map(|i2c| i2c.with_sda(sda).with_scl(scl))
        .inspect_err(|err| error!("I2C1 configuration failed: {err:?}"))
        .ok()
}

#[embassy_executor::task]
async fn read_buttons(boot: Input<'static>, pwr: Input<'static>) {
    join(watch_button(boot, Key::Boot), watch_button(pwr, Key::Pwr)).await;
}

async fn watch_button(mut pin: Input<'static>, key: Key) {
    wake_on_level(&mut pin);
    let initial_high = pin.is_high();
    // BOOT idles high and PWR idles low. A button held at boot starts from its level, so its
    // release is not mistaken for a press, and the PWR that woke the board counts only once.
    let idle_high = match key {
        Key::Boot => true,
        Key::Pwr => false,
    };
    let mut button = Button::starting(idle_high, initial_high);
    loop {
        if button.target_high() {
            pin.wait_for_high().await;
        } else {
            pin.wait_for_low().await;
        }
        Timer::after_millis(20).await;
        let high = pin.is_high();
        if let Some(transition) = button.confirm(high) {
            info!("Button {key:?}: {transition:?}, high={high}");
            if transition == Transition::Press {
                BUTTON_EVENTS.send(key).await;
            }
        }
    }
}

/// Lets the level that the pin waits for end a light sleep.
fn wake_on_level(pin: &mut Input<'_>) {
    let config = WakeupConfig::default().with_low_power_path(true);
    if let Err(err) = pin.apply_wakeup_config(&config) {
        error!("Rest: wake pin configuration failed: {err}");
    }
}

#[embassy_executor::task]
async fn poll_axp2101(mut i2c: Device) {
    let mut transport = async |addr: u8, write: &[u8], read: &mut [u8]| {
        embedded_hal_async::i2c::I2c::write_read(&mut i2c, addr, write, read)
            .await
            .map_err(|err| match err {
                I2cDeviceError::I2c(source) => source,
                I2cDeviceError::Config => unreachable!("I2cDevice does not reconfigure the bus"),
            })
    };
    // A failed probe is tried again: without a reading, the sleep cannot tell about the USB.
    let mut probed = false;
    let Some(mut pace) = power::REST.receiver() else {
        return;
    };
    loop {
        if !probed {
            match axp2101::probe(&mut transport).await {
                Ok(id) => {
                    info!("AXP2101: addr=0x34 id=0x{id:02X}");
                    probed = true;
                }
                Err(err) => error!("AXP2101: probe failed: {err:?}"),
            }
        }
        if probed {
            match axp2101::sample(&mut transport).await {
                Ok(sample) => {
                    info!("AXP2101: {sample}");
                    power::publish(&sample);
                }
                Err(err) => error!("AXP2101: sample failed: {err:?}"),
            }
        }
        power::nap(&mut pace, embassy_time::Duration::from_secs(5)).await;
    }
}

#[embassy_executor::task]
async fn read_touch(device: Device, reset: Output<'static>, mut irq: Input<'static>) {
    let config = TouchConfig {
        orientation: Orientation {
            swap_xy: false,
            mirror_x: true,
            mirror_y: true,
        },
        ..TouchConfig::default().with_target_resolution(FRAME_WIDTH, FRAME_HEIGHT)
    };
    let transport = board_bus::BoardBus(device, async || Timer::after_millis(2).await);
    let mut driver = CST92xx::new(transport, Delay)
        .with_reset(reset)
        .with_config(config);
    // The Bluetooth thread, which starts meanwhile, can hold the processor past the time limit of
    // a transaction: one failure must not leave the badge without touch.
    let mut tries = 1;
    while let Err(err) = driver.init().await {
        if tries == TOUCH_TRIES {
            error!("CST92xx: initialization failed: {err:?}");
            return;
        }
        tries += 1;
        Timer::after_millis(100).await;
    }
    let chip = driver.chip_info();
    info!("CST92xx: {} {chip:?}", driver.model_name());
    if chip.resolution_x == 0 || chip.resolution_y == 0 {
        error!("CST92xx: invalid panel resolution");
        return;
    }
    ota::TOUCH_READY.store(true, Ordering::Relaxed);

    // Coalesce pending IRQs, not decoded pointer transitions. Keep listening
    // while I2C is busy or the display has not yet drained the event queue.
    let pending = Signal::<CriticalSectionRawMutex, ()>::new();
    // A level, not an edge: an edge that ends a light sleep may be gone before the chip sees it.
    wake_on_level(&mut irq);
    let watch_irq = async {
        loop {
            irq.wait_for_low().await;
            pending.signal(());
            irq.wait_for_high().await;
        }
    };
    let read_reports = async {
        let mut pointer = touch::Pointer::default();
        loop {
            pending.wait().await;
            let event = match driver.touches().await {
                // The Waveshare report used by BoardBus contains only the first contact.
                Ok([first, _]) => pointer.update([first.map(|p| (p.track_id, p.x, p.y)), None]),
                Err(err) => {
                    error!("CST92xx: report read failed: {err:?}");
                    pointer.cancel()
                }
            };
            if let Some(event) = event {
                TOUCH_EVENTS.send(event).await;
            }
            // An IRQ storm must not keep taking the bus or keep Slint from running.
            Timer::after_millis(1).await;
        }
    };
    join(watch_irq, read_reports).await;
}

fn init_display(
    spi: SpiDma<'static, Blocking>,
    reset: GPIO1<'static>,
) -> Result<Co5300<'static>, ()> {
    const TX_BYTES: usize = 4096;
    let tx0 = dma_tx_buffer!(TX_BYTES).map_err(|err| error!("CO5300: TX0 DMA: {err:?}"))?;
    let tx1 = dma_tx_buffer!(TX_BYTES).map_err(|err| error!("CO5300: TX1 DMA: {err:?}"))?;
    let rx = dma_rx_buffer!(64).map_err(|err| error!("CO5300: RX DMA: {err:?}"))?;
    let reset = Output::new(reset, Level::High, OutputConfig::default());
    let mut display = Co5300::new(spi, [tx0, tx1], rx, reset, Config::default())
        .map_err(|err| error!("CO5300: driver configuration failed: {err:?}"))?;
    display
        .init()
        .map_err(|err| error!("CO5300: panel initialization failed: {err:?}"))?;
    Ok(display)
}

/// The radio and the update as the pages of the badge see them.
struct Wifi;

impl network::Radio for Wifi {
    fn on(&self) {
        net::on();
    }

    fn off(&self) {
        net::off();
    }

    fn cancel(&self) {
        net::cancel();
    }

    fn request(&self, command: network::Command) -> bool {
        net::request(command)
    }

    fn status(&self) -> network::Status {
        net::status()
    }

    fn take_scan(&self, out: &mut [network::Network; network::MAX_NETWORKS]) -> Option<usize> {
        net::take_scan(out)
    }

    fn saved(&self) -> Option<network::Network> {
        net::saved()
    }

    fn update(&self) -> network::UpdateStatus {
        ota::status()
    }

    fn available(&self) -> Option<network::Version> {
        net::available()
    }

    fn boot_info(&self) -> network::BootInfo {
        ota::boot_info()
    }

    fn awaiting_verdict(&self) -> bool {
        ota::awaiting_verdict()
    }
}

/// Builds the badge on the heap, outside `run_badge`, so that its frame stays small.
#[inline(never)]
fn new_app(now_ms: u64, memory: &Memory) -> Result<Box<BadgeApp>, PlatformError> {
    BadgeApp::new(now_ms, memory, Rc::new(Wifi)).map(Box::new)
}

/// A conversation with the phone, identified at random at each start. Its reserve goes to PSRAM.
#[inline(never)]
fn new_session() -> Box<Session> {
    let rng = Rng::new();
    Box::new(Session::new(format!(
        "{:08x}{:08x}",
        rng.random(),
        rng.random()
    )))
}

/// Gives the badge what the link heard.
fn hear(app: &mut BadgeApp, memory: &mut Memory, now_ms: u64, event: ble::Event) {
    match event {
        ble::Event::Code(code) => app.phone(now_ms, FromPhone::PairingCode(code)),
        ble::Event::Bonded(bond) => {
            memory.bond = Some(bond);
            app.bonded(now_ms);
        }
        ble::Event::Text(number, text) => {
            // Parsed outside the lock.
            let Some(incoming) = session::parse(&text) else {
                return;
            };
            let charge = power::sample().and_then(|(percent, _)| percent);
            let messages = ble::session(|session| {
                let messages = session.accept_from(number, incoming);
                // A new link does not know the charge yet.
                if let Some(percent) = charge {
                    session.battery(percent);
                }
                messages
            });
            for message in messages.unwrap_or_default() {
                app.phone(now_ms, message);
            }
        }
        ble::Event::Closed(lost) => {
            for message in session::closing(lost) {
                app.phone(now_ms, message);
            }
        }
    }
}

/// The screen loop: the inputs go to the badge, its effects to the session and to the flash.
// The lint counts the future, which lives in the static storage of the main task.
#[allow(clippy::large_stack_frames)]
async fn run_badge(
    display: &mut Co5300<'_>,
    framebuffer: &mut [Rgb565Pixel],
    mut memory: Memory,
    early: Option<u64>,
) -> Result<(), PlatformError> {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(DisplayPlatform(window.clone())))
        .map_err(|err| err.to_string())?;
    let mut app = new_app(Instant::now().as_millis(), &memory)?;
    if let Some(opened_ms) = early {
        app.woken_by_pwr(opened_ms);
    }
    window.set_size(PhysicalSize::new(
        u32::from(FRAME_WIDTH),
        u32::from(FRAME_HEIGHT),
    ));
    let mut power_shown = None;
    let mut first_frame = true;
    // What the flash does not hold yet. It waits for the end of a take or a call.
    let mut unsaved = false;
    let mut link = rest::LinkClock::default();
    // Resting: the radio is slow and the codecs are parked. Dark: the panel is off. The wake
    // lock is released while both hold.
    let mut resting = false;
    let mut dark = false;
    // The alert chime that waits for the panel to light.
    let mut ring = false;
    loop {
        let now_ms = Instant::now().as_millis();
        let sample = power::sample();
        if let Some((percent, usb)) = sample
            && power_shown != sample
        {
            power_shown = sample;
            app.power(now_ms, percent, usb);
            if let Some(percent) = percent {
                ble::session(|session| session.battery(percent));
            }
        }
        while let Ok(event) = ble::EVENTS.try_receive() {
            // A pairing is told to the badge before the hello that follows it.
            unsaved |= matches!(event, ble::Event::Bonded(_));
            hear(&mut app, &mut memory, now_ms, event);
        }
        while let Ok(event) = TOUCH_EVENTS.try_receive() {
            app.touch(now_ms, event);
        }
        // Before the buttons, which silence the speaker only while it talks.
        app.playing(now_ms, audio::speaking());
        // Before the buttons: what was said just before PWR counts for its take.
        if let Some(level) = audio::take_level() {
            app.level(now_ms, level);
        }
        if let Some(turn) = audio::take_fault() {
            app.phone(now_ms, FromPhone::Failed(turn, Failure::VoiceUnavailable));
        }
        while let Ok(key) = BUTTON_EVENTS.try_receive() {
            let button = match key {
                Key::Boot => BadgeButton::Boot,
                Key::Pwr => BadgeButton::Pwr,
            };
            app.button(now_ms, button);
        }
        // The codecs come back before the effects, which may play or listen.
        if resting && !app.asleep() {
            light_sleep::resume().await;
            resting = false;
        }
        // Before the effects, which may open the microphone.
        net::set_quiet(app.quiet());
        // The beep that was asked before the take that comes next.
        let mut beep = false;
        while let Some(effect) = app.step(now_ms) {
            match effect {
                Effect::Phone(message) => {
                    match message {
                        // The last blocks of the voice go before it.
                        ToPhone::Send(turn) => audio::close(turn).await,
                        ToPhone::Discard(turn) => audio::discard(turn),
                        ToPhone::Replay => ble::release_voice(),
                        _ => {}
                    }
                    let forgetting = message == ToPhone::ForgetPhone;
                    let start = match message {
                        ToPhone::Start(turn) | ToPhone::Dictate { turn, .. } => Some(turn),
                        _ => None,
                    };
                    ble::session(|session| session.push(message));
                    // The session takes the voice of the take from here on.
                    if let Some(turn) = start {
                        audio::open(turn, core::mem::take(&mut beep));
                    }
                    if forgetting {
                        // The phone is told first, if it is there.
                        ble::forget().await;
                        memory.bond = None;
                        memory.notes = Notes {
                            beep: memory.notes.beep,
                            ..Notes::default()
                        };
                        unsaved = false;
                        net::erase_phone();
                    }
                }
                Effect::Chime(Chime::Open) => beep = true,
                // The take is closed, and what ends it has gone to the session.
                Effect::Chime(Chime::Alert) if dark => ring = true,
                Effect::Chime(chime) => audio::chime(chime),
                Effect::Hush => audio::hush(),
            }
        }
        // After the effects, whose chimes have started by now.
        app.sounding(now_ms, audio::playing());
        if let Some(notes) = app.take_notes() {
            memory.notes = notes;
            unsaved = true;
        }
        if unsaved && app.quiet() {
            net::keep(memory.clone());
            unsaved = false;
        }
        // A resting panel is left alone. Woken, it gets the whole frame before it lights.
        if !resting {
            if dark {
                light_sleep::sleep_out(display);
                window.request_redraw();
            }
            window.draw_if_needed(|renderer| {
                renderer.render(framebuffer, usize::from(FRAME_WIDTH));
                let result = display.write_pixels(
                    0,
                    0,
                    FRAME_WIDTH,
                    FRAME_HEIGHT,
                    framebuffer.iter().map(|pixel| pixel.0),
                );
                if let Err(err) = result {
                    error!("CO5300: frame transfer failed: {err:?}");
                    return;
                }
                display.wait();
                if core::mem::take(&mut first_frame) {
                    info!("CO5300: first Slint frame sent ({FRAME_WIDTH}x{FRAME_HEIGHT})");
                    ota::SCREEN_READY.store(true, Ordering::Relaxed);
                    times::mark(times::Mark::Frame);
                }
            });
            app.drawn();
            if core::mem::take(&mut dark) {
                light_sleep::display_on(display);
                if core::mem::take(&mut ring) {
                    audio::chime(Chime::Alert);
                }
            }
        }
        if ble::came_up() {
            // Even a link that has gone since restarts the count.
            link.observe(true, now_ms);
        }
        let unlinked_ms = link.observe(ble::linked(), now_ms);
        times::sample_heap();
        if app.asleep() && !power::blocked() {
            if unsaved {
                net::keep(memory.clone());
                unsaved = false;
            }
            let bonded = memory.bond.is_some();
            if rest::mode(bonded, unlinked_ms) == Rest::Deep {
                if bonded {
                    light_sleep::leave_for_deep_sleep(resting).await;
                }
                return Ok(());
            }
            if !resting {
                light_sleep::enter(display).await;
                (resting, dark) = (true, true);
            }
            light_sleep::wait(link.deadline_ms()).await;
            continue;
        }
        Timer::after_ticks(1).await;
    }
}
