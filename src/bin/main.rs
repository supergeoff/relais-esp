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
use embassy_time::{Delay, Instant, Timer};
use esp_backtrace as _;
use esp_hal::{
    Blocking,
    clock::CpuClock,
    dma_rx_buffer, dma_tx_buffer,
    gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull},
    i2c::master::{Config as I2cConfig, I2c, SoftwareTimeout},
    peripherals::{GPIO0, GPIO1, GPIO2, GPIO3, GPIO11, LPWR},
    psram::{Psram, PsramConfig, PsramMode, SpiRamFreq},
    rng::Rng,
    rtc_cntl::Rtc,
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
    thread::{Stack, ThreadSpawner},
};
use log::{error, info};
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
        session::{self, Session},
        state::{Button as BadgeButton, Effect},
    },
    board::Key,
    button, clock, credentials, digits, networks, ota_logic, power_logic, release, touch,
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
#[path = "main/net.rs"]
mod net;
#[path = "main/ota.rs"]
mod ota;
#[path = "main/power.rs"]
mod power;
#[path = "main/records.rs"]
mod records;
#[path = "main/store.rs"]
mod store;

use button::{Button, Transition};
use framebuffer::{FRAME_HEIGHT, FRAME_WIDTH, FRAMEBUFFER_PIXELS};
use store::Store;

esp_bootloader_esp_idf::esp_app_desc!();

type Bus = I2c<'static, esp_hal::Async>;
type Device = I2cDevice<'static, CriticalSectionRawMutex, Bus>;
static I2C_BUS: StaticCell<Mutex<CriticalSectionRawMutex, Bus>> = StaticCell::new();
static IO_STACK: ConstStaticCell<Stack<8192>> = ConstStaticCell::new(Stack::new());
static IO_EXECUTOR: StaticCell<Executor> = StaticCell::new();
/// The flash store. The control task holds it, so that its frame stays small.
static STORE: StaticCell<Store> = StaticCell::new();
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
    esp_println::logger::init_logger_from_env();
    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::max());
    let peripherals = esp_hal::init(config);
    // The amplifier stays off until the badge beeps.
    let amp = Output::new(peripherals.GPIO46, Level::Low, OutputConfig::default());
    info!("Waveshare Rust: starting PSRAM detection");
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
    esp_rtos::start(timg0.timer0);

    let i2c = I2c::new(
        peripherals.I2C1,
        I2cConfig::default()
            .with_frequency(Rate::from_khz(100))
            .with_software_timeout(SoftwareTimeout::Transaction(
                esp_hal::time::Duration::from_millis(5),
            )),
    )
    .map(|i2c| {
        i2c.with_sda(peripherals.GPIO15)
            .with_scl(peripherals.GPIO14)
    });
    let mut i2c = i2c
        .map_err(|err| {
            error!("AXP2101: I2C configuration failed: {err:?}");
            error!("CST92xx: disabled because I2C1 is unavailable");
        })
        .ok();
    match i2c.as_mut() {
        Some(bus) => audio::init(bus).await,
        None => error!("Audio: disabled because I2C1 is unavailable"),
    }
    start_io_tasks(
        i2c,
        peripherals.GPIO2,
        peripherals.GPIO11,
        peripherals.GPIO0,
        peripherals.GPIO3,
    );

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
    if let Some(layout) = framebuffer::psram_layout(pointer, bytes) {
        if let Ok(mut display) = start_display() {
            // The rollback test: this build fails before its self-test, so the bootloader
            // selects the previous image at the next reset. `cfg!` rather than `#[cfg]`, since a
            // cfg-gated panic would make the code after it unreachable in that build.
            if cfg!(feature = "ota-broken") {
                panic!("ota-broken: this build fails before its self-test");
            }
            // SAFETY: The live PSRAM mapping is permanent. The checked layout keeps the
            // aligned, exclusively owned heap after the aligned framebuffer, within PSRAM.
            let framebuffer = unsafe {
                esp_alloc::HEAP.add_region(esp_alloc::HeapRegion::new(
                    pointer.add(layout.heap_offset),
                    layout.heap_bytes,
                    esp_alloc::MemoryCapability::External.into(),
                ));
                // Slint 1.19.1 defines Rgb565Pixel as repr(transparent) over u16;
                // zero-initialize all pixels before creating the exclusive slice.
                let pixels = pointer.cast::<Rgb565Pixel>();
                pixels.write_bytes(0, FRAMEBUFFER_PIXELS);
                core::slice::from_raw_parts_mut(pixels, FRAMEBUFFER_PIXELS)
            };
            // esp-alloc allocates from the first region with room, in insertion order. The
            // internal regions come after the PSRAM region, so Slint and the session keep using
            // PSRAM and the internal RAM stays free for the radio.
            esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 64 * 1024);
            esp_alloc::heap_allocator!(size: 36 * 1024);
            info!("Heap: {}", esp_alloc::HEAP.stats());
            // The RWDT stays disarmed here. `ota::read_boot` arms it only while a self-test waits.
            ota::keep_watchdog(Rtc::new(peripherals.RTC_TIMER).rwdt);
            // The store opens before the radios: the Bluetooth needs the pairing that it keeps.
            let mut store = Store::new(peripherals.FLASH).and_then(|store| STORE.try_init(store));
            let memory = match store.as_mut() {
                Some(store) => store.load_memory().await,
                None => Memory::default(),
            };
            ble::install(new_session());
            let wires = audio::Wires {
                i2s: peripherals.I2S0,
                dma: peripherals.DMA_CH1,
                mclk: peripherals.GPIO16,
                bclk: peripherals.GPIO9,
                ws: peripherals.GPIO45,
                din: peripherals.GPIO10,
                dout: peripherals.GPIO8,
            };
            audio::start(wires, amp);
            // The Bluetooth controller must exist before the Wi-Fi controller. The emulator has no
            // radio.
            if !cfg!(feature = "sim") {
                ble::start(peripherals.BT, memory.bond);
            }
            // The control task runs in this executor (priority 0), next to Slint. The Wi-Fi starts
            // later.
            if let Some(store) = store {
                net::start(spawner, peripherals.WIFI, store);
            }
            match power::report_wake() {
                Ok(token) => spawner.spawn(token),
                Err(err) => error!("Wake: task allocation failed: {err}"),
            }
            // `run_badge` returns `Ok` only for a sleep.
            match run_badge(&mut display, framebuffer, memory).await {
                Ok(()) => go_to_sleep(&mut display, peripherals.LPWR).await,
                Err(err) => error!("Slint: startup failed: {err}"),
            }
        }
    } else {
        error!("CO5300: unusable PSRAM framebuffer and Slint heap ({bytes} bytes)");
    }

    loop {
        info!("Waveshare Rust: PSRAM={bytes} bytes");
        Timer::after_secs(1).await;
    }
}

/// Saves what is pending, switches the panel off and puts it to sleep, then enters the deep sleep.
/// A panel error is logged and does not stop the sequence.
async fn go_to_sleep(display: &mut Co5300<'_>, lpwr: LPWR<'static>) -> ! {
    net::prepare_sleep().await;
    if let Err(err) = display.display_off() {
        error!("CO5300: display off failed: {err:?}");
    }
    if let Err(err) = display.sleep_in() {
        error!("CO5300: sleep in failed: {err:?}");
    }
    // The phone learns at once that the badge is gone, and waits for its next wake.
    ble::close().await;
    power::enter(lpwr).await
}

fn start_io_tasks(
    i2c: Option<I2c<'static, Blocking>>,
    reset: GPIO2<'static>,
    irq: GPIO11<'static>,
    boot: GPIO0<'static>,
    pwr: GPIO3<'static>,
) {
    // Service I2C deadlines and GPIO input during the blocking QSPI transfer.
    // Bind the I2C interrupt on the core where this thread will stay.
    drop(
        ThreadSpawner::from_static(IO_STACK.take())
            .with_pinned_to(Cpu::current())
            .with_priority(1)
            .spawn(move || {
                IO_EXECUTOR.init_with(Executor::new).run(|spawner| {
                    let irq = Input::new(irq, InputConfig::default().with_pull(Pull::Up));
                    let boot = Input::new(boot, InputConfig::default());
                    let pwr = Input::new(pwr, InputConfig::default());
                    power::record_wake(power::pin_that_woke(&irq, &boot, &pwr));
                    if let Some(i2c) = i2c {
                        let bus = I2C_BUS.init(Mutex::new(i2c.into_async()));
                        match power::bus_task(I2cDevice::new(bus), bus) {
                            Ok(token) => spawner.spawn(token),
                            Err(err) => error!("Sleep: task allocation failed: {err}"),
                        }
                        match poll_axp2101(I2cDevice::new(bus)) {
                            Ok(token) => spawner.spawn(token),
                            Err(err) => error!("AXP2101: task allocation failed: {err}"),
                        }
                        let reset = Output::new(reset, Level::High, OutputConfig::default());
                        match read_touch(I2cDevice::new(bus), reset, irq) {
                            Ok(token) => spawner.spawn(token),
                            Err(err) => error!("CST92xx: task allocation failed: {err}"),
                        }
                    }
                    match read_buttons(boot, pwr) {
                        Ok(token) => spawner.spawn(token),
                        Err(err) => error!("Buttons: task allocation failed: {err}"),
                    }
                });
            }),
    );
}

#[embassy_executor::task]
async fn read_buttons(boot: Input<'static>, pwr: Input<'static>) {
    join(watch_button(boot, Key::Boot), watch_button(pwr, Key::Pwr)).await;
}

async fn watch_button(mut pin: Input<'static>, key: Key) {
    let initial_high = pin.is_high();
    info!("Button {key:?}: initial high={initial_high}");
    // BOOT idles high and PWR idles low. A button held at boot starts from its level, so its
    // release is not mistaken for a press.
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
        Timer::after_secs(5).await;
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
    if let Err(err) = driver.init().await {
        error!("CST92xx: initialization failed: {err:?}");
        return;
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
    if irq.is_low() {
        pending.signal(());
    }
    let watch_irq = async {
        loop {
            irq.wait_for_falling_edge().await;
            pending.signal(());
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

/// Builds the badge on the heap, outside `run_badge`, so that its frame stays small.
#[inline(never)]
fn new_app(now_ms: u64, memory: &Memory) -> Result<Box<BadgeApp>, PlatformError> {
    BadgeApp::new(now_ms, memory).map(Box::new)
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
) -> Result<(), PlatformError> {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(DisplayPlatform(window.clone())))
        .map_err(|err| err.to_string())?;
    let mut app = new_app(Instant::now().as_millis(), &memory)?;
    window.set_size(PhysicalSize::new(
        u32::from(FRAME_WIDTH),
        u32::from(FRAME_HEIGHT),
    ));
    let mut power_shown = None;
    let mut first_frame = true;
    // What the flash does not hold yet. It waits for the end of a take or a call.
    let mut unsaved = false;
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
        // The beep that was asked before the take that comes next.
        let mut beep = false;
        while let Some(effect) = app.step(now_ms) {
            match effect {
                Effect::Phone(message) => {
                    match message {
                        // The last blocks of the voice go before it.
                        ToPhone::Send(turn) => audio::close(turn).await,
                        ToPhone::Discard(turn) => audio::discard(turn),
                        _ => {}
                    }
                    let forgetting = message == ToPhone::ForgetPhone;
                    let start = match message {
                        ToPhone::Start(turn) => Some(turn),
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
                Effect::Beep => beep = true,
            }
        }
        if let Some(notes) = app.take_notes() {
            memory.notes = notes;
            unsaved = true;
        }
        if unsaved && app.quiet() {
            net::keep(memory.clone());
            unsaved = false;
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
                power::first_frame(Instant::now().as_millis());
            }
        });
        if app.asleep() && !power::blocked() {
            if unsaved {
                net::keep(memory.clone());
            }
            return Ok(());
        }
        Timer::after_ticks(1).await;
    }
}
