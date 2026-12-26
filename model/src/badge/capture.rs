//! The take of the microphone: the left channel of the I2S stream cut into the voice blocks, the
//! level that tells speech from silence, and what to do about a microphone that went mute. No
//! hardware.

use super::messages::Turn;
use super::session::VoiceBlock;
use super::state::SPEECH_LEVEL;
use crate::adpcm::{Adpcm, BLOCK_SAMPLES};

/// The gain from a block's RMS, as a part of full scale, to the level of the badge, whose speech
/// starts at 0.05: an RMS of 102 in PCM units. Set on the board from the log of each take. The
/// first value rests on the recordings of the ES7210 phase, at the same 18 dB: held takes peaked
/// around 2 000, so speech is a few hundred, and the weaker microphone read 17 in a quiet room.
pub const MIC_GAIN: f32 = 16.0;
/// Bytes of one stereo frame: the left sample, then the right one.
const FRAME_BYTES: usize = 4;
/// Samples silenced at the start, 10 ms: the clocks restart there, and a click would pass for
/// speech.
const POP_SAMPLES: usize = 160;
/// Samples after the beep that count for no level, 150 ms: the room still rings with it, and that
/// must not pass for speech, or a silent take would be sent. They are kept in the voice.
const ECHO_SAMPLES: usize = 2_400;
/// Blocks as loud as speech that a take needs before any counts as such: 80 ms in all, since a
/// word said as the microphone opens loses the start to `ECHO_SAMPLES`. The click
/// of a button or a knock lasts one to three blocks, a short « oui » ten and more. The logs of the
/// board give peaks only: 174 to 319 thousandths for speech, 59 for a take without words.
pub const SPEECH_BLOCKS: u32 = 4;
/// A microphone that gives nothing but zeros for this long is dead.
pub const STALL_MS: u64 = 500;
/// A microphone that worked this long after its reopening may be reopened again.
pub const REARM_MS: u64 = 5_000;

/// The level of the badge for a block of this RMS, a part of full scale.
pub fn level(rms: f32) -> f32 {
    (rms * MIC_GAIN).min(1.0)
}

/// `core` has no square root. Two Newton steps from a guess by the exponent are exact to 0.1%.
fn sqrt(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut root = f32::from_bits((x.to_bits() >> 1) + 0x1fbd_1df5);
    for _ in 0..2 {
        root = 0.5 * (root + x / root);
    }
    root
}

/// The samples of a block that count for its level: the silenced ones would make a constant
/// offset pass for sound.
#[derive(Default)]
struct Sound {
    count: i64,
    sum: i64,
    squares: i64,
}

impl Sound {
    fn add(&mut self, sample: i16) {
        let sample = i64::from(sample);
        self.count += 1;
        self.sum += sample;
        self.squares += sample * sample;
    }

    /// Their level, without their constant offset.
    fn level(&self) -> f32 {
        if self.count == 0 {
            return 0.0;
        }
        // Exact in integers, then a part of full scale.
        let spread = self.count * self.squares - self.sum * self.sum;
        let variance = spread as f32 / (self.count * self.count) as f32;
        level(sqrt(variance) / 32_768.0)
    }
}

/// One take, from the opening of the microphone to its end.
pub struct Capture {
    turn: Turn,
    codec: Adpcm,
    pcm: [i16; BLOCK_SAMPLES],
    filled: usize,
    /// The bytes of a stereo frame that is not whole yet.
    frame: [u8; FRAME_BYTES],
    framed: usize,
    /// Samples still to silence.
    pop: usize,
    /// Samples still to keep out of the level.
    echo: usize,
    /// Blocks of the take as loud as speech.
    loud: u32,
    /// The loudest block since the last reading, and of the whole take.
    peak: f32,
    loudest: f32,
    /// The loudest block of what `echo` kept out of the level.
    echoed: f32,
    /// The quietest block with nothing silenced nor missing.
    floor: Option<f32>,
    /// Of the block being filled: what counts for its level, and the echo of the beep.
    sound: Sound,
    ring: Sound,
    /// A left sample that is not zero came since the last `heard`.
    alive: bool,
}

impl Capture {
    // The lint measures the take returned by value, whose block of samples is its bulk.
    #[allow(clippy::large_stack_frames)]
    pub fn new(turn: Turn) -> Capture {
        Capture {
            turn,
            codec: Adpcm::default(),
            pcm: [0; BLOCK_SAMPLES],
            filled: 0,
            frame: [0; FRAME_BYTES],
            framed: 0,
            pop: POP_SAMPLES,
            echo: 0,
            loud: 0,
            peak: 0.0,
            loudest: 0.0,
            echoed: 0.0,
            floor: None,
            sound: Sound::default(),
            ring: Sound::default(),
            alive: false,
        }
    }

    pub fn turn(&self) -> Turn {
        self.turn
    }

    /// The beep has just been played: its echo is no speech.
    pub fn after_beep(&mut self) {
        self.echo = ECHO_SAMPLES;
    }

    /// The stream starts again: what was left of a frame is gone, and it clicks again. A DMA
    /// may stop in the middle of a frame, which would give the other microphone from then on.
    pub fn reopened(&mut self) {
        self.framed = 0;
        self.pop = POP_SAMPLES;
    }

    /// Whether the kept microphone gave anything since the last call. The clocks are the board's
    /// own, so the stream goes on without it, all zeros, which the noise of a working one never
    /// stays.
    pub fn heard(&mut self) -> bool {
        core::mem::take(&mut self.alive)
    }

    /// Takes a piece of the stereo stream, of any length, and gives each block that it completes.
    pub fn add(&mut self, stereo: &[u8], mut out: impl FnMut(VoiceBlock)) {
        for &byte in stereo {
            self.frame[self.framed] = byte;
            self.framed += 1;
            if self.framed < FRAME_BYTES {
                continue;
            }
            self.framed = 0;
            let left = i16::from_le_bytes([self.frame[0], self.frame[1]]);
            self.alive |= left != 0;
            let popped = self.pop > 0;
            self.pop = self.pop.saturating_sub(1);
            self.pcm[self.filled] = if popped { 0 } else { left };
            let echo = self.echo > 0;
            self.echo = self.echo.saturating_sub(1);
            if !popped {
                if echo {
                    self.ring.add(left);
                } else {
                    self.sound.add(left);
                }
            }
            self.filled += 1;
            if self.filled == BLOCK_SAMPLES {
                out(self.block());
            }
        }
    }

    /// Gives what remains as a last block, padded with silence: the end of the last word may be
    /// in it, and it is 20 ms at most.
    pub fn finish(&mut self, out: impl FnOnce(VoiceBlock)) {
        if self.filled > 0 {
            out(self.block());
        }
    }

    /// The loudest level since the last reading.
    pub fn peak(&mut self) -> f32 {
        core::mem::take(&mut self.peak)
    }

    /// The loudest level of the take, its noise floor, to set `MIC_GAIN`, and the loudest level
    /// right after the beep, which counts for neither.
    pub fn summary(&self) -> (f32, f32, f32) {
        (self.loudest, self.floor.unwrap_or(0.0), self.echoed)
    }

    /// Blocks of the take as loud as speech, for the log.
    pub fn loud(&self) -> u32 {
        self.loud
    }

    /// The samples gathered so far, as a block.
    fn block(&mut self) -> VoiceBlock {
        let sound = core::mem::take(&mut self.sound);
        let level = sound.level();
        self.echoed = self.echoed.max(core::mem::take(&mut self.ring).level());
        self.loud = self.loud.saturating_add(u32::from(level >= SPEECH_LEVEL));
        // A short noise must not pass for speech: until enough, the badge hears just under it.
        let heard = if self.loud < SPEECH_BLOCKS {
            level.min(SPEECH_LEVEL * 0.99)
        } else {
            level
        };
        self.peak = self.peak.max(heard);
        self.loudest = self.loudest.max(level);
        if sound.count == BLOCK_SAMPLES as i64 {
            self.floor = Some(self.floor.map_or(level, |floor| floor.min(level)));
        }
        self.pcm[self.filled..].fill(0);
        self.filled = 0;
        let Adpcm { predictor, index } = self.codec;
        VoiceBlock {
            predictor,
            index,
            data: self.codec.encode(&self.pcm),
        }
    }
}

/// What to do about a microphone that went mute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stalled {
    Reopen,
    /// It was reopened already: the take ends.
    GiveUp,
}

/// Watches that the microphone of one take keeps giving. The clock only goes forward.
pub struct Watch {
    heard_ms: u64,
    /// When it was reopened, until it has worked long enough since.
    reopened_ms: Option<u64>,
}

impl Watch {
    pub fn new(now_ms: u64) -> Watch {
        Watch {
            heard_ms: now_ms,
            reopened_ms: None,
        }
    }

    pub fn heard(&mut self, now_ms: u64) {
        self.heard_ms = now_ms;
        self.reopened_ms
            .take_if(|reopened| now_ms.saturating_sub(*reopened) >= REARM_MS);
    }

    pub fn check(&mut self, now_ms: u64) -> Option<Stalled> {
        (now_ms.saturating_sub(self.heard_ms) >= STALL_MS).then(|| self.fail(now_ms))
    }

    /// The DMA ran full and stopped: there is nothing to wait for.
    pub fn overrun(&mut self, now_ms: u64) -> Stalled {
        self.fail(now_ms)
    }

    fn fail(&mut self, now_ms: u64) -> Stalled {
        self.heard_ms = now_ms;
        if self.reopened_ms.replace(now_ms).is_some() {
            Stalled::GiveUp
        } else {
            Stalled::Reopen
        }
    }
}

/// Turns on the two microphones of the ES7210 at `gain`, through `write`.
pub fn activate_pair<E>(
    gain: u8,
    mut write: impl FnMut([u8; 2]) -> Result<(), E>,
) -> Result<(), E> {
    for pair in [
        [0x01, 0x34], // CLOCK_OFF: 0x3f with the shared and MIC1/2 clocks enabled.
        [0x06, 0x00],
        [0x40, 0x43],
        [0x43, gain],
        [0x44, gain],
        [0x45, gain],
        [0x46, gain],
        [0x4b, 0xff],
        [0x4c, 0xff],
        [0x4b, 0x00],
        [0x43, 0x10 | gain],
        [0x44, 0x10 | gain],
    ] {
        write(pair)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::large_stack_frames)]

    use super::*;
    use alloc::vec::Vec;

    /// Stereo bytes of a square wave of `amplitude` on the left, and noise on the right.
    fn stereo(amplitude: i16, frames: usize) -> Vec<u8> {
        let mut bytes = Vec::new();
        for frame in 0..frames {
            let left = if frame / 8 % 2 == 0 {
                amplitude
            } else {
                -amplitude
            };
            bytes.extend_from_slice(&left.to_le_bytes());
            bytes.extend_from_slice(&12_345i16.to_le_bytes());
        }
        bytes
    }

    fn blocks(capture: &mut Capture, bytes: &[u8]) -> Vec<VoiceBlock> {
        let mut blocks = Vec::new();
        capture.add(bytes, |block| blocks.push(block));
        blocks
    }

    fn samples(block: &VoiceBlock) -> [i16; BLOCK_SAMPLES] {
        let mut codec = Adpcm {
            predictor: block.predictor,
            index: block.index,
        };
        codec.decode(&block.data)
    }

    #[test]
    fn only_the_left_microphone_is_kept() {
        let mut capture = Capture::new(1);
        let got = blocks(&mut capture, &stereo(0, BLOCK_SAMPLES * 2));
        assert_eq!(got.len(), 2);
        assert!(samples(&got[1]).iter().all(|s| s.unsigned_abs() < 16));
    }

    #[test]
    fn pieces_of_any_size_give_the_same_blocks() {
        let bytes = stereo(4_000, BLOCK_SAMPLES * 3 + 7);
        let whole = blocks(&mut Capture::new(1), &bytes);
        for size in [1, 3, 5, 256, 1_001] {
            let mut capture = Capture::new(1);
            let mut pieces = Vec::new();
            for piece in bytes.chunks(size) {
                capture.add(piece, |block| pieces.push(block));
            }
            assert_eq!(pieces, whole, "{size}");
        }
    }

    #[test]
    fn each_block_carries_the_state_from_before_it() {
        let got = blocks(&mut Capture::new(1), &stereo(4_000, BLOCK_SAMPLES * 3));
        assert_eq!((got[0].predictor, got[0].index), (0, 0));
        let mut codec = Adpcm::default();
        for block in &got {
            assert_eq!(
                (block.predictor, block.index),
                (codec.predictor, codec.index)
            );
            codec.decode(&block.data);
        }
    }

    #[test]
    fn the_end_pads_the_last_block_with_silence() {
        let mut capture = Capture::new(1);
        assert_eq!(blocks(&mut capture, &stereo(4_000, 500)).len(), 1);
        let mut last = Vec::new();
        capture.finish(|block| last.push(block));
        assert_eq!(last.len(), 1);
        let pcm = samples(&last[0]);
        assert!(pcm[..180].iter().any(|s| s.unsigned_abs() > 2_000));
        assert!(pcm[200..].iter().all(|s| s.unsigned_abs() < 500));
        // Nothing is left to pad.
        capture.finish(|_| panic!("an empty block"));
    }

    #[test]
    fn the_pop_of_the_start_is_silenced_and_not_heard() {
        let mut capture = Capture::new(1);
        let got = blocks(&mut capture, &stereo(30_000, POP_SAMPLES));
        assert!(got.is_empty());
        assert_eq!(capture.peak(), 0.0);
        let mut last = Vec::new();
        capture.finish(|block| last.push(block));
        assert!(samples(&last[0]).iter().all(|s| s.unsigned_abs() < 16));
    }

    #[test]
    fn a_click_is_no_speech() {
        let mut capture = Capture::new(1);
        blocks(&mut capture, &stereo(0, BLOCK_SAMPLES));
        blocks(
            &mut capture,
            &stereo(30_000, BLOCK_SAMPLES * (SPEECH_BLOCKS as usize - 1)),
        );
        assert!(capture.peak() < SPEECH_LEVEL);
        // The log still tells how loud it was, and for how long.
        assert_eq!(capture.summary().0, 1.0);
        assert_eq!(capture.loud(), 3);
    }

    #[test]
    fn a_short_word_is_speech_even_in_two_parts() {
        let mut capture = Capture::new(1);
        blocks(&mut capture, &stereo(0, BLOCK_SAMPLES));
        blocks(&mut capture, &stereo(400, BLOCK_SAMPLES * 2));
        blocks(&mut capture, &stereo(0, BLOCK_SAMPLES * 10));
        assert!(capture.peak() < SPEECH_LEVEL);
        blocks(
            &mut capture,
            &stereo(400, BLOCK_SAMPLES * (SPEECH_BLOCKS as usize - 2)),
        );
        assert!(capture.peak() > SPEECH_LEVEL);
        // From then on, every block counts.
        blocks(&mut capture, &stereo(400, BLOCK_SAMPLES));
        assert!(capture.peak() > SPEECH_LEVEL);
    }

    #[test]
    fn a_peak_is_kept_until_it_is_read() {
        let mut capture = Capture::new(1);
        blocks(&mut capture, &stereo(0, BLOCK_SAMPLES));
        blocks(&mut capture, &stereo(400, BLOCK_SAMPLES * 5));
        // Two seconds of silence, without a reading.
        blocks(&mut capture, &stereo(0, BLOCK_SAMPLES * 100));
        assert!(capture.peak() > SPEECH_LEVEL);
        assert_eq!(capture.peak(), 0.0);
        let (peak, floor, echo) = capture.summary();
        assert_eq!(echo, 0.0);
        assert!(peak > SPEECH_LEVEL);
        assert_eq!(floor, 0.0);
    }

    #[test]
    fn speech_is_above_the_level_of_the_badge_and_silence_below() {
        let level_of = |amplitude, offset: i16| {
            let mut bytes = stereo(amplitude, BLOCK_SAMPLES * 5);
            for frame in bytes.as_chunks_mut::<4>().0 {
                let left = i16::from_le_bytes([frame[0], frame[1]]) + offset;
                frame[..2].copy_from_slice(&left.to_le_bytes());
            }
            let mut capture = Capture::new(1);
            blocks(&mut capture, &bytes);
            capture.peak()
        };
        // Soft speech, then a quiet room.
        assert!(level_of(150, 0) > SPEECH_LEVEL);
        assert!(level_of(25, 0) < SPEECH_LEVEL);
        // A constant offset is no sound.
        assert!(level_of(25, 2_000) < SPEECH_LEVEL);
        assert_eq!(level(0.0), 0.0);
        assert_eq!(level(1.0), 1.0);
        assert!((level(0.01) - 0.01 * MIC_GAIN).abs() < 1e-6);
    }

    #[test]
    fn the_square_root_is_close_enough() {
        for x in [0.0f32, 1e-9, 2.5e-5, 0.01, 0.25, 1.0] {
            assert!((sqrt(x) - x.sqrt()).abs() <= x.sqrt() * 1e-3, "{x}");
        }
    }

    #[test]
    fn the_echo_of_the_beep_is_sent_but_not_heard_as_speech() {
        let mut capture = Capture::new(1);
        capture.after_beep();
        let got = blocks(&mut capture, &stereo(20_000, ECHO_SAMPLES));
        assert!(samples(&got[2]).iter().any(|s| s.unsigned_abs() > 10_000));
        assert_eq!(capture.peak(), 0.0);
        let (peak, floor, echo) = capture.summary();
        assert_eq!((peak, floor), (0.0, 0.0));
        // Kept apart, to see on the board what the beep leaves.
        assert_eq!(echo, 1.0);
        // What comes after is heard, and is no echo.
        blocks(&mut capture, &stereo(0, BLOCK_SAMPLES * 2));
        blocks(&mut capture, &stereo(400, BLOCK_SAMPLES * 5));
        assert!(capture.peak() > SPEECH_LEVEL);
        let (peak, _, after) = capture.summary();
        assert!(peak > SPEECH_LEVEL && peak < echo);
        assert_eq!(after, echo);
    }

    #[test]
    fn a_stream_without_a_left_sample_is_no_microphone() {
        let mut capture = Capture::new(1);
        assert!(!capture.heard());
        // The other microphone alone, cut in the middle of its frames.
        let right = stereo(0, 64);
        blocks(&mut capture, &right[..3]);
        blocks(&mut capture, &right[3..]);
        assert!(!capture.heard());
        // Even while it is silenced.
        blocks(&mut capture, &stereo(1, 8));
        assert!(capture.heard());
        assert!(!capture.heard());
    }

    #[test]
    fn a_reopening_in_the_middle_of_a_frame_keeps_the_left_microphone() {
        let mut capture = Capture::new(1);
        blocks(&mut capture, &stereo(0, 256)[..1_022]);
        capture.reopened();
        let got = blocks(&mut capture, &stereo(0, BLOCK_SAMPLES * 3));
        assert_eq!(got.len(), 3);
        assert!(
            got.iter()
                .all(|block| samples(block).iter().all(|s| s.unsigned_abs() < 16))
        );
    }

    #[test]
    fn the_click_of_a_reopening_gives_no_level() {
        let mut capture = Capture::new(1);
        // The reopening falls in the middle of a block, and its pop goes over the next one.
        blocks(&mut capture, &stereo(0, BLOCK_SAMPLES + 250));
        capture.reopened();
        blocks(&mut capture, &stereo(30_000, POP_SAMPLES));
        blocks(&mut capture, &stereo(0, BLOCK_SAMPLES * 2));
        assert_eq!(capture.peak(), 0.0);
    }

    #[test]
    fn a_mute_microphone_is_reopened_once_then_given_up() {
        let mut watch = Watch::new(1_000);
        assert_eq!(watch.check(1_000 + STALL_MS - 1), None);
        watch.heard(1_400);
        assert_eq!(watch.check(1_400 + STALL_MS - 1), None);
        assert_eq!(watch.check(1_400 + STALL_MS), Some(Stalled::Reopen));
        let reopened = 1_400 + STALL_MS;
        assert_eq!(watch.check(reopened + STALL_MS - 1), None);
        // Even after it spoke again.
        watch.heard(reopened + 100);
        assert_eq!(
            watch.check(reopened + 100 + STALL_MS),
            Some(Stalled::GiveUp)
        );
    }

    #[test]
    fn only_two_failures_close_together_end_a_take() {
        let mut watch = Watch::new(0);
        assert_eq!(watch.overrun(1_000), Stalled::Reopen);
        watch.heard(1_000 + REARM_MS - 1);
        assert_eq!(watch.overrun(1_000 + REARM_MS - 1), Stalled::GiveUp);
        let mut watch = Watch::new(0);
        assert_eq!(watch.overrun(1_000), Stalled::Reopen);
        watch.heard(1_000 + REARM_MS);
        let later = 600_000;
        assert_eq!(watch.overrun(later), Stalled::Reopen);
        // The time of the failure counts, so that the reopened one has its 500 ms.
        assert_eq!(watch.check(later + STALL_MS - 1), None);
        assert_eq!(watch.check(later + STALL_MS), Some(Stalled::GiveUp));
    }

    #[test]
    fn stereo_activation_disables_the_unused_pair_and_stops_on_fault() {
        let mut regs = [0xff; 256];
        activate_pair(6, |[reg, value]| {
            regs[reg as usize] = value;
            Ok::<_, ()>(())
        })
        .unwrap();
        assert_eq!((regs[1], regs[6], regs[0x40]), (0x34, 0, 0x43));
        assert_eq!(&regs[0x43..=0x46], &[0x16, 0x16, 6, 6]);
        assert_eq!(&regs[0x4b..=0x4c], &[0, 0xff]);
        let mut writes = 0;
        assert_eq!(
            activate_pair(6, |_| {
                writes += 1;
                Err(42)
            }),
            Err(42)
        );
        assert_eq!(writes, 1);
    }
}
