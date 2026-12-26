//! The sound of the badge: the set-up of the two codecs, then one thread that beeps, streams the
//! microphone to the session, and says the answers: one at a time, never the microphone with the
//! speaker. It holds no DMA nor clock in between: the I2S is built for each take and each answer.
//! What to keep of the stream, and when a microphone is dead, is `capture`'s business; what the
//! speaker plays is `speaker`'s. No voice ever goes to the flash, a file or the log.

use core::{
    cell::Cell,
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
};

use board_model::{
    adpcm::BLOCK_SAMPLES,
    badge::{
        capture::{Capture, Stalled, Watch},
        messages::Turn,
        playback::Counters,
        session::VoiceBlock,
        speaker::{self, Next, STEREO_BYTES, Speech},
    },
    mic, tone,
};
use embassy_executor::Spawner;
use embassy_futures::select::{Either, select};
use embassy_sync::{
    blocking_mutex::{Mutex, raw::CriticalSectionRawMutex},
    channel::Channel,
    signal::Signal,
};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use es7210::{CodecConfig, Es7210, I2sBits, I2sFormat, MicBias, MicGain};
use es8311::{ClockConfig, Es8311, Resolution};
use esp_hal::{
    Async, Blocking,
    delay::Delay,
    dma::{DmaLoopBuf, DmaRxStreamBuf, DmaTxStreamBuf},
    dma_loop_buffer, dma_rx_stream_buffer, dma_tx_stream_buffer,
    gpio::Output,
    i2c::master::I2c,
    i2s::master::{I2s, I2sRx, I2sRxDmaTransfer, I2sTx, I2sTxDmaTransfer, TdmConfig},
    peripherals::{DMA, DMA_CH1, GPIO8, GPIO9, GPIO10, GPIO16, GPIO45, I2S0},
    system::Cpu,
    time::Rate,
};
use esp_rtos::{
    embassy::Executor,
    thread::{Stack, ThreadSpawner},
};
use log::{error, info, warn};
use static_cell::{ConstStaticCell, StaticCell};

use crate::{
    axp2101, ble,
    times::{self, Mark},
};

const SAMPLE_RATE: u32 = tone::SAMPLE_RATE;
const MCLK_RATIO: u32 = 256;
const DMA_CHUNK: usize = 1024;
/// 256 ms of stereo at 16 kHz.
const STREAM_BYTES: usize = DMA_CHUNK * 16;
/// Silence before the beep, 220 ms. Measured on the board with its own microphone: the speaker
/// sounds only 180 to 185 ms after the amplifier is enabled, whatever the lead and the state of the
/// clocks. The rest is a margin. Whether the amplifier or the codec takes that time is not known.
const BEEP_LEAD: usize = tone::SAMPLE_RATE as usize * 220 / 1_000;
/// Silence after it, 16 ms, so that it ends in silence.
const BEEP_TAIL: usize = tone::SAMPLE_RATE as usize * 16 / 1_000;
const BEEP_BYTES: usize = (BEEP_LEAD + tone::BEEP_FRAMES + BEEP_TAIL) * mic::FRAME_BYTES;
/// One buffer serves the beep, which fills it, and the voice, which streams through it.
const OUT_CHUNK: usize = BEEP_BYTES / 32;
/// What the voice keeps ahead in that buffer: 100 ms, of which 60 ms at least are linked for the
/// DMA, since only whole descriptors are.
const AHEAD_BLOCKS: usize = 5;
const AHEAD_BYTES: usize = AHEAD_BLOCKS * STEREO_BYTES;
/// A DMA that takes nothing for this long ends the voice.
const STUCK: Duration = Duration::from_millis(500);
/// Longest wait for the end of the beep and its silences, 296 ms long.
const BEEP_LIMIT: Duration = Duration::from_millis(450);
/// Time for the speaker and the room to fall silent once the amplifier is off.
const HUSH: Duration = Duration::from_millis(20);
/// How often the thread looks at the DMA and at what it was asked.
const POLL: Duration = Duration::from_millis(5);
/// What the DMA holds at a close is read this long after it: one descriptor lasts 16 ms, and
/// shows only once full.
const TAIL: Duration = Duration::from_millis(20);
/// Longest time `close` waits for the last blocks, so that the screen never freezes for long.
const CLOSE_LIMIT: Duration = Duration::from_millis(200);

/// What the I2S uses, lent to it for the time of a take.
pub struct Wires {
    pub i2s: I2S0<'static>,
    pub dma: DMA_CH1<'static>,
    pub mclk: GPIO16<'static>,
    pub bclk: GPIO9<'static>,
    pub ws: GPIO45<'static>,
    pub din: GPIO10<'static>,
    pub dout: GPIO8<'static>,
}

#[derive(Clone, Copy)]
enum Command {
    Open {
        turn: Turn,
        beep: bool,
    },
    Close(Turn),
    Discard(Turn),
    /// Ends the voice being said.
    Hush,
}

static COMMANDS: Channel<CriticalSectionRawMutex, Command, 8> = Channel::new();
/// The take that is wanted open, or 0: turns start at 1.
static OPEN: AtomicU32 = AtomicU32::new(0);
/// The take whose last blocks are in the session.
static CLOSED: Signal<CriticalSectionRawMutex, Turn> = Signal::new();
/// Raised once a take has opened the microphone, or has ended without it.
static OPENED: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// The take that a dead microphone ended.
static FAULT: Signal<CriticalSectionRawMutex, Turn> = Signal::new();
/// The speaker says an answer.
static SPEAKING: AtomicBool = AtomicBool::new(false);
/// The loudest level not read yet.
static LEVEL: Mutex<CriticalSectionRawMutex, Cell<Option<f32>>> = Mutex::new(Cell::new(None));

static AUDIO_STACK: ConstStaticCell<Stack<8192>> = ConstStaticCell::new(Stack::new());
static AUDIO_EXECUTOR: StaticCell<Executor> = StaticCell::new();
/// Below the Bluetooth, above the screen, whose frames must not let the DMA run full.
const AUDIO_PRIORITY: usize = 1;

/// Opens the microphone for the take `turn`, after the beep if `beep`. Nothing if it is open.
pub fn open(turn: Turn, beep: bool) {
    if OPEN.swap(turn, Ordering::Relaxed) == turn {
        return;
    }
    LEVEL.lock(|cell| cell.set(None));
    ask(Command::Open { turn, beep });
}

/// Returns once the microphone of a take has opened, or that take has ended.
pub async fn opened() {
    OPENED.wait().await;
}

/// Closes the microphone, and returns once the last block of the take is in the session.
pub async fn close(turn: Turn) {
    if !forget(turn) {
        return;
    }
    CLOSED.reset();
    ask(Command::Close(turn));
    let done = async { while CLOSED.wait().await != turn {} };
    if with_timeout(CLOSE_LIMIT, done).await.is_err() {
        warn!("Audio: the take did not close in time");
    }
}

/// Closes the microphone of a take that is thrown away, without waiting.
pub fn discard(turn: Turn) {
    if forget(turn) {
        ask(Command::Discard(turn));
    }
}

/// Silences the answer: what is in reserve, what is still on its way, and the speaker.
pub fn hush() {
    ble::stop_voice();
    ask(Command::Hush);
}

/// `hush`, then returns once the speaker is off, for the sleep.
pub async fn silence() {
    hush();
    let off = async {
        while speaking() {
            Timer::after(POLL).await;
        }
    };
    if with_timeout(CLOSE_LIMIT, off).await.is_err() {
        warn!("Audio: the voice did not stop in time");
    }
}

/// Whether the speaker says an answer.
pub fn speaking() -> bool {
    SPEAKING.load(Ordering::Relaxed)
}

/// The loudest level of the microphone since the last call, if it gave a block.
pub fn take_level() -> Option<f32> {
    LEVEL.lock(Cell::take)
}

/// The take that ended because the microphone gave nothing.
pub fn take_fault() -> Option<Turn> {
    FAULT.try_take()
}

/// Whether `turn` was the open take, which it is no longer.
fn forget(turn: Turn) -> bool {
    OPEN.compare_exchange(turn, 0, Ordering::Relaxed, Ordering::Relaxed)
        .is_ok()
}

fn ask(command: Command) {
    if COMMANDS.try_send(command).is_err() {
        warn!("Audio: a request was lost");
    }
}

/// Starts the audio thread.
/// `amp` enables the speaker amplifier.
pub fn start(wires: Wires, amp: Output<'static>) {
    drop(
        ThreadSpawner::from_static(AUDIO_STACK.take())
            .with_pinned_to(Cpu::current())
            .with_priority(AUDIO_PRIORITY)
            .spawn(move || {
                let buffers = Buffers::new();
                AUDIO_EXECUTOR
                    .init_with(Executor::new)
                    .run(|spawner: Spawner| match audio_task(wires, amp, buffers) {
                        Ok(token) => spawner.spawn(token),
                        Err(err) => error!("Audio: task allocation failed: {err}"),
                    });
            }),
    );
}

/// The DMA buffers, away while a transfer holds them.
struct Buffers {
    /// What goes to the speaker: the beep or the voice.
    out: Option<DmaTxStreamBuf>,
    /// The zeros that clock the microphones.
    silence: Option<DmaLoopBuf>,
    data: Option<DmaRxStreamBuf>,
}

impl Buffers {
    // The buffers are static: the frame holds their handles.
    #[allow(clippy::large_stack_frames)]
    fn new() -> Option<Buffers> {
        Some(Buffers {
            out: Some(dma_tx_stream_buffer!(BEEP_BYTES, OUT_CHUNK)),
            silence: Some(dma_loop_buffer!(DMA_CHUNK)),
            data: Some(dma_rx_stream_buffer!(STREAM_BYTES, DMA_CHUNK)),
        })
    }
}

type Tx<'d> = I2sTx<'d, Async>;
type Rx<'d> = I2sRx<'d, Async>;

/// Builds the I2S: its clocks run for as long as the two halves live.
// The configuration passes through the stack of the audio thread.
#[allow(clippy::large_stack_frames)]
fn bus(wires: &mut Wires) -> Option<(Tx<'_>, Rx<'_>)> {
    let config = TdmConfig::new_tdm_philips()
        .with_sample_rate(Rate::from_hz(SAMPLE_RATE))
        // The receiver takes the clocks of the transmitter.
        .with_signal_loopback(true);
    let i2s = I2s::new(wires.i2s.reborrow(), wires.dma.reborrow(), config)
        .inspect_err(|err| error!("Audio: I2S configuration failed: {err:?}"))
        .ok()?;
    let mut i2s = i2s.into_async().with_mclk(wires.mclk.reborrow());
    i2s.i2s_rx = i2s.i2s_rx.with_din(wires.din.reborrow());
    let tx = i2s
        .i2s_tx
        .with_bclk(wires.bclk.reborrow())
        .with_ws(wires.ws.reborrow())
        .with_dout(wires.dout.reborrow());
    Some((tx.build(), i2s.i2s_rx.build()))
}

/// A running capture: the transmitter sends zeros to clock the microphones.
struct Mic<'d> {
    clocks: I2sTxDmaTransfer<'d, Async, DmaLoopBuf>,
    input: I2sRxDmaTransfer<'d, Async, DmaRxStreamBuf>,
}

impl<'d> Mic<'d> {
    // The DMA transfers pass through the stack of the audio thread.
    #[allow(clippy::large_stack_frames)]
    fn open(tx: Tx<'d>, rx: Rx<'d>, buffers: &mut Buffers) -> Option<Mic<'d>> {
        let clocks = match tx.write(buffers.silence.take()?) {
            Ok(clocks) => clocks,
            Err((err, _, silence)) => {
                error!("Audio: clock start failed: {err:?}");
                buffers.silence = Some(silence);
                return None;
            }
        };
        match rx.read(buffers.data.take()?) {
            Ok(input) => Some(Mic { clocks, input }),
            Err((err, _, data)) => {
                error!("Audio: capture start failed: {err:?}");
                buffers.data = Some(data);
                buffers.silence = Some(clocks.stop().1);
                None
            }
        }
    }

    fn close(self, buffers: &mut Buffers) {
        buffers.data = Some(self.input.stop().1);
        buffers.silence = Some(self.clocks.stop().1);
    }
}

/// What ends a take.
enum End {
    /// Its last blocks are wanted.
    Close,
    /// Thrown away, or gone from the session.
    Drop,
    /// The microphone gave nothing, even reopened.
    Dead,
    /// Another take takes its place.
    Next(Command),
}

/// What is asked of the take `turn`, if it ends it.
fn asked(turn: Turn) -> Option<End> {
    while let Ok(command) = COMMANDS.try_receive() {
        match command {
            Command::Close(closing) if closing == turn => return Some(End::Close),
            // Its take has ended already.
            Command::Close(closing) => CLOSED.signal(closing),
            Command::Discard(dropped) if dropped == turn => return Some(End::Drop),
            Command::Open { turn: next, .. } if next != turn => return Some(End::Next(command)),
            Command::Discard(_) | Command::Open { .. } | Command::Hush => {}
        }
    }
    None
}

/// Waits until `until`, unless the take ends before.
async fn wait(turn: Turn, until: Instant) -> Option<End> {
    while Instant::now() < until {
        if let Some(end) = asked(turn) {
            return Some(end);
        }
        Timer::after(POLL).await;
    }
    asked(turn)
}

/// Beeps, then waits for the speaker to fall silent. The microphone is not open yet.
// As for `Mic::open`.
#[allow(clippy::large_stack_frames)]
async fn beep(
    tx: &mut Option<Tx<'_>>,
    amp: &mut Output<'static>,
    buffers: &mut Buffers,
    turn: Turn,
) -> Option<End> {
    // The transmitter first: without it, the sound stays in its place.
    let idle = tx.take()?;
    let Some(mut sound) = buffers.out.take() else {
        *tx = Some(idle);
        return None;
    };
    // Written each time: the voice goes through the same buffer. Full, it is sent once.
    sound.push_with(|bytes| {
        let (frames, _) = bytes.as_chunks_mut::<{ mic::FRAME_BYTES }>();
        for (frame, slots) in frames.iter_mut().enumerate() {
            let [low, high] = tone::beep(frame.wrapping_sub(BEEP_LEAD)).to_le_bytes();
            *slots = [low, high, low, high];
        }
        bytes.len()
    });
    let transfer = match idle.write(sound) {
        Ok(transfer) => transfer,
        Err((err, idle, sound)) => {
            error!("Audio: the beep did not start: {err:?}");
            *tx = Some(idle);
            buffers.out = Some(sound);
            return None;
        }
    };
    amp.set_high();
    times::mark(Mark::Beep);
    let limit = Instant::now() + BEEP_LIMIT;
    // The first look comes after a sleep, once the transfer is under way.
    let end = loop {
        Timer::after_millis(2).await;
        let end = asked(turn);
        if end.is_some() || transfer.is_done() || Instant::now() >= limit {
            break end;
        }
    };
    amp.set_low();
    let (idle, sound) = transfer.stop();
    *tx = Some(idle);
    buffers.out = Some(sound);
    match end {
        Some(end) => Some(end),
        None => wait(turn, Instant::now() + HUSH).await,
    }
}

/// Gives a block to the session. `false` once the take is no longer open there.
fn keep(turn: Turn, block: VoiceBlock) -> bool {
    ble::session(|session| session.voice(turn, block)).unwrap_or(false)
}

/// Moves what the DMA holds into the take. Tells whether it came from a microphone, and whether
/// the take is still open in the session.
// The lint counts the chunk, far below the stack of the audio thread.
#[allow(clippy::large_stack_frames)]
fn drain(mic: &mut Mic<'_>, capture: &mut Capture) -> (bool, bool) {
    let turn = capture.turn();
    let (mut open, mut blocks) = (true, false);
    let mut chunk = [0; 512];
    while open {
        let count = mic.input.pop(&mut chunk);
        if count == 0 {
            break;
        }
        capture.add(&chunk[..count], |block| {
            blocks = true;
            open &= keep(turn, block);
        });
    }
    if blocks {
        let peak = capture.peak();
        LEVEL.lock(|cell| cell.set(Some(cell.get().map_or(peak, |level| level.max(peak)))));
    }
    (capture.heard(), open)
}

/// Whether the capture has filled the DMA, which has stopped. A new transfer clears it.
fn overrun() -> bool {
    // I2S0 uses the channel `DMA_CH1`.
    DMA::regs()
        .ch(1)
        .in_int()
        .raw()
        .read()
        .in_dscr_empty()
        .bit_is_set()
}

/// Streams the microphone until the take ends, or `None` to have it reopened.
async fn stream(
    mut mic: Option<&mut Mic<'_>>,
    capture: &mut Capture,
    watch: &mut Watch,
) -> Option<End> {
    let turn = capture.turn();
    loop {
        match asked(turn) {
            Some(End::Close) => {
                // What was heard up to now is still on its way.
                Timer::after(TAIL).await;
                if let Some(mic) = mic {
                    drain(mic, capture);
                }
                capture.finish(|block| {
                    keep(turn, block);
                });
                return Some(End::Close);
            }
            Some(end) => return Some(end),
            None => {}
        }
        let mut full = false;
        if let Some(mic) = mic.as_deref_mut() {
            // Read before the drain, which takes what it holds before the reopening.
            full = overrun();
            let (heard, open) = drain(mic, capture);
            if !open {
                return Some(End::Drop);
            }
            if heard {
                watch.heard(Instant::now().as_millis());
            }
        }
        let now_ms = Instant::now().as_millis();
        let stalled = if full {
            Some(watch.overrun(now_ms))
        } else {
            watch.check(now_ms)
        };
        match stalled {
            Some(Stalled::Reopen) => {
                warn!("Audio: the microphone stopped (full: {full}), reopening it");
                return None;
            }
            Some(Stalled::GiveUp) => return Some(End::Dead),
            None => Timer::after(POLL).await,
        }
    }
}

/// One take, from the beep to the closing of the microphone.
// The lint counts the capture, which lives in the static storage of the task.
#[allow(clippy::large_stack_frames)]
async fn take(
    wires: &mut Wires,
    amp: &mut Output<'static>,
    buffers: &mut Buffers,
    turn: Turn,
    mut beeping: bool,
) -> End {
    let mut capture = Capture::new(turn);
    let mut watch = None;
    let end = loop {
        // Without an I2S, the watch ends the take as for a dead microphone.
        let (mut tx, rx) = match bus(wires) {
            Some((tx, rx)) => (Some(tx), Some(rx)),
            None => (None, None),
        };
        if core::mem::take(&mut beeping) {
            if let Some(end) = beep(&mut tx, amp, buffers, turn).await {
                break end;
            }
            capture.after_beep();
        }
        if watch.is_some() {
            capture.reopened();
        }
        let mut mic = tx.zip(rx).and_then(|(tx, rx)| Mic::open(tx, rx, buffers));
        if mic.is_some() {
            times::mark(Mark::Microphone);
        }
        OPENED.signal(());
        let watch = watch.get_or_insert_with(|| Watch::new(Instant::now().as_millis()));
        let end = stream(mic.as_mut(), &mut capture, watch).await;
        if let Some(mic) = mic {
            mic.close(buffers);
        }
        if let Some(end) = end {
            break end;
        }
    };
    // Numbers only, to set the gain.
    let (peak, floor, echo) = capture.summary();
    let thousandths = |level: f32| (level * 1_000.0) as u32;
    info!(
        "Audio: take level peak {}/1000, noise floor {}/1000, echo {}/1000",
        thousandths(peak),
        thousandths(floor),
        thousandths(echo)
    );
    end
}

/// What is asked while the speaker talks, if it ends the voice.
fn interrupted() -> Option<Command> {
    while let Ok(command) = COMMANDS.try_receive() {
        match command {
            Command::Open { .. } | Command::Hush => return Some(command),
            // Its take has ended already.
            Command::Close(closing) => CLOSED.signal(closing),
            Command::Discard(_) => {}
        }
    }
    None
}

/// The next block of the answer, for `Speech`.
// As `ble::next_voice`.
#[allow(clippy::large_stack_frames)]
fn pull(pcm: &mut [i16; BLOCK_SAMPLES]) -> Next {
    match ble::next_voice(pcm) {
        ble::Voice::Sound => Next::Sound,
        ble::Voice::Wait => Next::Wait,
        ble::Voice::Over => Next::Over,
    }
}

/// Puts silence ahead of a transfer, which would else send what the buffer last held.
fn prefill(buffer: &mut DmaTxStreamBuf) {
    buffer.push_with(|bytes| {
        let ahead = AHEAD_BYTES.min(bytes.len());
        bytes[..ahead].fill(0);
        ahead
    });
}

/// Says the answer that is in reserve, if there is one, until it ends or something else is asked,
/// which is returned. The amplifier is off and the buffer is back when it returns.
// The DMA transfer and the blocks pass through the stack of the audio thread.
#[allow(clippy::large_stack_frames)]
async fn speak(
    wires: &mut Wires,
    amp: &mut Output<'static>,
    buffers: &mut Buffers,
    logged: &mut Counters,
) -> Option<Command> {
    let mut pcm = [0; BLOCK_SAMPLES];
    let mut speech = match ble::next_voice(&mut pcm) {
        ble::Voice::Sound => Speech::new(Some(pcm)),
        ble::Voice::Wait => Speech::new(None),
        ble::Voice::Over => return None,
    };
    let (tx, _rx) = bus(wires)?;
    let mut buffer = buffers.out.take()?;
    // The start of the silence that wakes the speaker, during which the reserve fills.
    for _ in 0..AHEAD_BLOCKS {
        speech.next(&mut pcm, |_| Next::Wait);
    }
    prefill(&mut buffer);
    let mut transfer = match tx.write(buffer) {
        Ok(transfer) => transfer,
        Err((err, _, buffer)) => {
            error!("Audio: the voice did not start: {err:?}");
            buffers.out = Some(buffer);
            return None;
        }
    };
    SPEAKING.store(true, Ordering::Relaxed);
    amp.set_high();
    let start = Instant::now();
    let mut fed = start;
    let mut restarts = 0u32;
    let asked = 'voice: loop {
        Timer::after(POLL).await;
        if let Some(command) = interrupted() {
            break 'voice Some(command);
        }
        // The DMA ran out before it was fed: it starts again, the amplifier still on.
        if transfer.is_done() {
            restarts += 1;
            let (tx, mut buffer) = transfer.stop();
            prefill(&mut buffer);
            transfer = match tx.write(buffer) {
                Ok(transfer) => transfer,
                Err((err, _, buffer)) => {
                    error!("Audio: the voice did not start again: {err:?}");
                    amp.set_low();
                    buffers.out = Some(buffer);
                    SPEAKING.store(false, Ordering::Relaxed);
                    return None;
                }
            };
        }
        while BEEP_BYTES - transfer.available_bytes() + STEREO_BYTES <= AHEAD_BYTES {
            if !speech.next(&mut pcm, pull) {
                break 'voice None;
            }
            transfer.push(&speaker::stereo(&pcm));
            fed = Instant::now();
        }
        if fed.elapsed() >= STUCK {
            error!("Audio: the voice is stuck");
            ble::stop_voice();
            break 'voice None;
        }
    };
    amp.set_low();
    buffers.out = Some(transfer.stop().1);
    SPEAKING.store(false, Ordering::Relaxed);
    // Numbers only, never what was said.
    let total = ble::voice_counters();
    info!(
        "Audio: voice received {}, lost {}, underruns {}, dropped {}, DMA restarts {restarts}, {} ms",
        total.received - logged.received,
        total.lost - logged.lost,
        total.underruns - logged.underruns,
        total.dropped - logged.dropped,
        start.elapsed().as_millis()
    );
    *logged = total;
    // The speaker falls silent before the microphone may open.
    Timer::after(HUSH).await;
    asked
}

// The lint counts the future of a take, which lives in the executor's static storage.
#[allow(clippy::large_stack_frames)]
#[embassy_executor::task]
async fn audio_task(mut wires: Wires, mut amp: Output<'static>, mut buffers: Option<Buffers>) {
    let mut next = None;
    let mut logged = Counters::default();
    loop {
        let command = match next.take() {
            Some(command) => command,
            None => match select(COMMANDS.receive(), ble::VOICE.wait()).await {
                Either::First(command) => command,
                Either::Second(()) => {
                    if let Some(buffers) = buffers.as_mut() {
                        next = speak(&mut wires, &mut amp, buffers, &mut logged).await;
                    }
                    continue;
                }
            },
        };
        let (turn, beeping) = match command {
            Command::Open { turn, beep } => (turn, beep),
            Command::Close(turn) => {
                CLOSED.signal(turn);
                continue;
            }
            Command::Discard(_) | Command::Hush => continue,
        };
        // The microphone and the speaker never serve at once.
        ble::stop_voice();
        let end = match buffers.as_mut() {
            Some(buffers) => take(&mut wires, &mut amp, buffers, turn, beeping).await,
            // Without them, no take can hear anything.
            None => End::Dead,
        };
        OPENED.signal(());
        match end {
            // Also for a beep cut by the close, whose take is empty.
            End::Close => CLOSED.signal(turn),
            End::Drop => {
                forget(turn);
            }
            End::Dead => {
                error!("Audio: no sound from the microphone, the take ends");
                if forget(turn) {
                    FAULT.signal(turn);
                }
            }
            End::Next(command) => next = Some(command),
        }
    }
}

/// Sets up the ES8311 codec and the ES7210 microphones. A failure is logged.
pub async fn init(bus: &mut I2c<'static, Blocking>) {
    init_codec(bus).await;
    init_mics(bus);
}

async fn init_codec(i2c: &mut I2c<'static, Blocking>) {
    // An empty read buffer is a plain write, which `set_aldo1` uses.
    let mut read = async |addr, write: &[u8], data: &mut [u8]| {
        if data.is_empty() {
            i2c.write(addr, write)
        } else {
            i2c.write_read(addr, write, data)
        }
    };
    let power = async {
        // ALDO1 is off after a deep sleep: switch it on before the check below. A failure is
        // logged, and `tone::powered` then keeps the audio off.
        match axp2101::set_aldo1(&mut read, true).await {
            Ok(true) => {
                info!("Audio: ALDO1 switched back on");
                Timer::after_millis(10).await;
            }
            Ok(false) => {}
            Err(err) => error!("Audio: could not switch ALDO1 on: {err:?}"),
        }
        axp2101::probe(&mut read).await?;
        axp2101::sample(&mut read).await
    }
    .await;
    match power {
        Ok(sample) if tone::powered(sample.aldo1_enabled, sample.aldo1_setpoint_mv) => {}
        Ok(sample) => {
            error!("Audio: unexpected ALDO1 configuration: {sample}");
            return;
        }
        Err(err) => {
            error!("Audio: could not read ALDO1 configuration: {err:?}");
            return;
        }
    }

    let codec = Es8311::new(0x18);
    let clocks = ClockConfig {
        mclk_inverted: false,
        sclk_inverted: false,
        mclk_from_mclk_pin: true,
        mclk_frequency: SAMPLE_RATE * MCLK_RATIO,
        sample_frequency: SAMPLE_RATE,
    };
    let result = codec
        .init(
            i2c,
            &clocks,
            Resolution::Bits16,
            Resolution::Bits16,
            &mut Delay::new(),
        )
        // The driver maps 80% to DAC register 0xCB (+6 dB).
        .and_then(|()| codec.volume_set(i2c, 80, None));
    if let Err(err) = &result {
        error!("ES8311: initialization failed: {err:?}");
    }
}

fn init_mics(bus: &mut I2c<'static, Blocking>) {
    let codec = Es7210::new(0x40);
    let config = CodecConfig {
        sample_rate_hz: SAMPLE_RATE,
        mclk_ratio: MCLK_RATIO,
        i2s_format: I2sFormat::I2S,
        bit_width: I2sBits::Bits16,
        mic_bias: MicBias::V2_55,
        mic_gain: MicGain::Gain18dB,
        tdm_enable: false,
    };
    // The generic driver powers all four PGAs. Apply the BSP stereo selection before restart.
    let gain = config.mic_gain as u8;
    let result = codec.config_codec(bus, &config).and_then(|()| {
        mic::activate_pair(gain, |pair| bus.write(0x40u8, &pair)).map_err(es7210::Error::I2c)?;
        codec.enable(bus)
    });
    if let Err(err) = result {
        error!("ES7210: initialization failed: {err:?}");
    }
}
