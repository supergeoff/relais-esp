//! The `beep-probe` build: the badge plays variants of its beep and records each with its own
//! microphone, both on the same I2S, then logs what it heard. It writes nothing to the flash,
//! never sleeps and starts no radio.

use alloc::vec::Vec;

use board_model::{probe, tone};
use embassy_time::{Duration, Instant, Timer};
use esp_hal::{
    Blocking,
    dma::{DmaRxStreamBuf, DmaTxBuf},
    dma_rx_stream_buffer, dma_tx_buffer,
    gpio::Output,
    i2c::master::I2c,
};
use log::{error, info};

use super::{
    BEEP_LEAD, DMA_CHUNK, POLL, Rx, STREAM_BYTES, Tx, Wires, bus, init_codec, mic, overrun,
};
use crate::power;

const fn samples(ms: u32) -> usize {
    (tone::SAMPLE_RATE * ms / 1_000) as usize
}

/// Silence after the tone, long enough to hear the room fall silent with the amplifier on.
const TAIL: usize = samples(200);
/// The longest variant: 120 ms of lead, 600 ms of tone and the tail.
const MAX_FRAMES: usize = BEEP_LEAD + samples(600) + TAIL;
/// Longest run, far above the longest variant.
const RUN_LIMIT: Duration = Duration::from_millis(1_500);
const SEQUENCES: u32 = 5;
/// Between the starts of two sequences.
const PERIOD: Duration = Duration::from_secs(20);
const REGISTERS: [u8; 12] = [
    0x00, 0x01, 0x02, 0x06, 0x0d, 0x0e, 0x12, 0x13, 0x31, 0x32, 0x37, 0x44,
];

struct Variant {
    letter: char,
    /// The codec is configured while MCLK runs.
    clocked: bool,
    /// Once configured, the clocks stop for 500 ms, then start again.
    restart: bool,
    /// Wait between the configuration and the beep, the clocks as they are.
    wait_ms: u64,
    lead: usize,
    len: usize,
    /// 1000 is the beep's wave, 441 the test tone of the old firmware.
    hz: u32,
}

const BEEP: Variant = Variant {
    letter: 'C',
    clocked: true,
    restart: false,
    wait_ms: 0,
    lead: BEEP_LEAD,
    len: tone::BEEP_FRAMES,
    hz: 1_000,
};

const VARIANTS: [Variant; 7] = [
    Variant {
        letter: 'A',
        clocked: false,
        ..BEEP
    },
    Variant {
        letter: 'B',
        clocked: false,
        len: samples(600),
        ..BEEP
    },
    BEEP,
    Variant {
        letter: 'D',
        lead: samples(5),
        len: samples(600),
        ..BEEP
    },
    Variant {
        letter: 'E',
        restart: true,
        ..BEEP
    },
    Variant {
        letter: 'F',
        lead: 0,
        len: tone::FRAMES,
        hz: 441,
        ..BEEP
    },
    Variant {
        letter: 'G',
        wait_ms: 500,
        ..BEEP
    },
];

impl Variant {
    fn fill(&self, buffer: &mut DmaTxBuf) {
        // Opaque: the Xtensa back end of LLVM fails to select the constant `TAIL * 4`.
        let tail = core::hint::black_box(TAIL);
        let bytes = (self.lead + self.len + tail) * mic::FRAME_BYTES;
        buffer.set_length(bytes);
        let (frames, _) = buffer.as_mut_slice()[..bytes].as_chunks_mut::<{ mic::FRAME_BYTES }>();
        for (frame, slots) in frames.iter_mut().enumerate() {
            let at = frame.wrapping_sub(self.lead);
            let sample = if at >= self.len {
                0
            } else if self.hz == 441 {
                tone::sample(at, 4)
            } else {
                tone::burst(at, self.len)
            };
            let [low, high] = sample.to_le_bytes();
            *slots = [low, high, low, high];
        }
    }
}

/// The DMA buffers, away while a transfer holds them, and the left channel of the recording.
struct Buffers {
    sound: Option<DmaTxBuf>,
    data: Option<DmaRxStreamBuf>,
    record: Vec<i16>,
}

/// Runs the sequences, then idles awake.
// The lint counts the future, which lives in the static storage of the main task.
#[allow(clippy::large_stack_frames)]
pub async fn run(
    i2c: Option<I2c<'static, Blocking>>,
    mut wires: Wires,
    mut amp: Output<'static>,
) -> ! {
    match (i2c, buffers()) {
        (Some(mut i2c), Some(mut buffers)) => {
            for sequence in 1..=SEQUENCES {
                let next = Instant::now() + PERIOD;
                info!("Probe sequence {sequence}/{SEQUENCES}");
                for variant in &VARIANTS {
                    for run in 1..=2 {
                        once(variant, run, &mut i2c, &mut wires, &mut amp, &mut buffers).await;
                        Timer::after_millis(300).await;
                    }
                }
                Timer::at(next).await;
            }
            info!("Probe done");
        }
        _ => error!("Probe: no I2C or no DMA buffer"),
    }
    loop {
        Timer::after_secs(60).await;
    }
}

// The buffers are static: the frame holds their handles.
#[allow(clippy::large_stack_frames)]
fn buffers() -> Option<Buffers> {
    let mut record = Vec::new();
    record
        .try_reserve_exact(samples(RUN_LIMIT.as_millis() as u32 + 500))
        .ok()?;
    Some(Buffers {
        sound: Some(dma_tx_buffer!(MAX_FRAMES * mic::FRAME_BYTES).ok()?),
        data: Some(dma_rx_stream_buffer!(STREAM_BYTES, DMA_CHUNK)),
        record,
    })
}

/// Puts the codec as a wake finds it: the writes of the sleep.
async fn rest(i2c: &mut I2c<'static, Blocking>) {
    let (address, writes) = power::ES8311;
    for pair in writes {
        if let Err(err) = i2c.write(address, &pair) {
            error!("Probe: codec not at rest: {err:?}");
        }
    }
    // For its reference to discharge.
    Timer::after_millis(200).await;
}

// The I2S configuration and the transfers pass through the stack of the main task.
#[allow(clippy::large_stack_frames)]
async fn once(
    variant: &Variant,
    run: u32,
    i2c: &mut I2c<'static, Blocking>,
    wires: &mut Wires,
    amp: &mut Output<'static>,
    buffers: &mut Buffers,
) {
    if let Some(sound) = buffers.sound.as_mut() {
        variant.fill(sound);
    }
    rest(i2c).await;
    if !variant.clocked {
        init_codec(i2c).await;
    }
    let mut i2s = bus(wires);
    if variant.clocked {
        init_codec(i2c).await;
    }
    if variant.restart {
        drop(i2s.take());
        Timer::after_millis(500).await;
        i2s = bus(wires);
    }
    Timer::after_millis(variant.wait_ms).await;
    let Some((tx, rx)) = i2s else {
        return;
    };
    let Some((offset_us, full)) = play(tx, rx, amp, buffers).await else {
        return;
    };
    let letter = variant.letter;
    let measure = probe::analyze(
        &buffers.record,
        variant.lead,
        variant.len,
        variant.hz,
        offset_us,
    );
    info!(
        "Probe {letter} run={run} silence={} tone={} tone_hz={} after={} first={}",
        measure.silence,
        measure.tone,
        measure.tone_hz,
        measure.after,
        measure.first_ms.map_or(-1, i64::from),
    );
    if full || buffers.record.len() < variant.lead + variant.len {
        error!(
            "Probe {letter} run={run}: incomplete recording, {} samples (full: {full})",
            buffers.record.len()
        );
    }
    if run == 1 {
        registers(letter, i2c);
    }
}

fn registers(letter: char, i2c: &mut I2c<'static, Blocking>) {
    let mut values = [0u8; REGISTERS.len()];
    for (register, value) in REGISTERS.iter().zip(&mut values) {
        let mut read = [0];
        if let Err(err) = i2c.write_read(power::ES8311.0, &[*register], &mut read) {
            error!("Probe {letter}: register {register:#04x} unread: {err:?}");
        }
        *value = read[0];
    }
    info!("Probe {letter} registers {REGISTERS:02x?} = {values:02x?}");
}

/// Plays the buffer as `beep` does and records meanwhile. Gives the time of the first recorded
/// sample after the rise of the amplifier, and whether the capture overran.
// The transfers and the chunk pass through the stack of the main task.
#[allow(clippy::large_stack_frames)]
async fn play(
    tx: Tx<'_>,
    rx: Rx<'_>,
    amp: &mut Output<'static>,
    buffers: &mut Buffers,
) -> Option<(u64, bool)> {
    buffers.record.clear();
    let transfer = match tx.write(buffers.sound.take()?) {
        Ok(transfer) => transfer,
        Err((err, _, sound)) => {
            error!("Probe: the sound did not start: {err:?}");
            buffers.sound = Some(sound);
            return None;
        }
    };
    amp.set_high();
    let raised = Instant::now();
    let mut input = match rx.read(buffers.data.take()?) {
        Ok(input) => input,
        Err((err, _, data)) => {
            error!("Probe: the capture did not start: {err:?}");
            amp.set_low();
            buffers.data = Some(data);
            buffers.sound = Some(transfer.stop().1);
            return None;
        }
    };
    let offset_us = raised.elapsed().as_micros();
    let (mut full, mut chunk, mut held) = (false, [0; 512], 0);
    loop {
        Timer::after(POLL).await;
        let done = transfer.is_done() || raised.elapsed() >= RUN_LIMIT;
        full |= overrun();
        // Whole frames only: the bytes of a cut one wait in front for the next piece.
        loop {
            let count = input.pop(&mut chunk[held..]);
            if count == 0 {
                break;
            }
            let (frames, rest) = chunk[..held + count].as_chunks::<{ mic::FRAME_BYTES }>();
            for &[low, high, ..] in frames {
                if buffers.record.len() < buffers.record.capacity() {
                    buffers.record.push(i16::from_le_bytes([low, high]));
                }
            }
            held = rest.len();
            let end = frames.len() * mic::FRAME_BYTES;
            chunk.copy_within(end..end + held, 0);
        }
        if done {
            break;
        }
    }
    amp.set_low();
    buffers.data = Some(input.stop().1);
    buffers.sound = Some(transfer.stop().1);
    Some((offset_us, full))
}
