//! The take of the microphone: the left channel of the I2S stream cut into the voice blocks, the
//! level that tells speech from silence, and what to do about a microphone that went mute. No
//! hardware.

use super::messages::Turn;
use super::session::VoiceBlock;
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
/// A microphone that gives nothing but zeros for this long is dead.
pub const STALL_MS: u64 = 500;

/// The level of the badge for a block of this RMS, a part of full scale.
pub fn level(rms: f32) -> f32 {
    (rms * MIC_GAIN).min(1.0)
}

/// Whether a piece of the stream comes from a microphone. The clocks are the board's own, so the
/// stream goes on without one, all zeros, which the noise of a working one never stays.
pub fn alive(stereo: &[u8]) -> bool {
    stereo.iter().any(|&byte| byte != 0)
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

/// The level of these samples, without their constant offset.
fn level_of(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let count = samples.len() as i64;
    let (sum, squares) = samples.iter().fold((0, 0), |(sum, squares), &sample| {
        let sample = i64::from(sample);
        (sum + sample, squares + sample * sample)
    });
    // Exact in integers, then a part of full scale.
    let variance = (count * squares - sum * sum) as f32 / (count * count) as f32;
    level(sqrt(variance) / 32_768.0)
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
    /// The loudest block since the last reading, and of the whole take.
    peak: f32,
    loudest: f32,
    /// The quietest whole block, the first one aside.
    floor: Option<f32>,
    first: bool,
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
            peak: 0.0,
            loudest: 0.0,
            floor: None,
            first: true,
        }
    }

    pub fn turn(&self) -> Turn {
        self.turn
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
            self.pcm[self.filled] = if self.pop > 0 {
                self.pop -= 1;
                0
            } else {
                i16::from_le_bytes([self.frame[0], self.frame[1]])
            };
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

    /// The loudest level of the take and its noise floor, to set `MIC_GAIN`.
    pub fn summary(&self) -> (f32, f32) {
        (self.loudest, self.floor.unwrap_or(0.0))
    }

    /// The samples gathered so far, as a block.
    fn block(&mut self) -> VoiceBlock {
        // The silenced samples would make a constant offset pass for sound.
        let silenced = if self.first {
            (POP_SAMPLES - self.pop).min(self.filled)
        } else {
            0
        };
        let level = level_of(&self.pcm[silenced..self.filled]);
        self.peak = self.peak.max(level);
        self.loudest = self.loudest.max(level);
        if !core::mem::take(&mut self.first) && self.filled == BLOCK_SAMPLES {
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
    reopened: bool,
}

impl Watch {
    pub fn new(now_ms: u64) -> Watch {
        Watch {
            heard_ms: now_ms,
            reopened: false,
        }
    }

    pub fn heard(&mut self, now_ms: u64) {
        self.heard_ms = now_ms;
    }

    pub fn check(&mut self, now_ms: u64) -> Option<Stalled> {
        if now_ms.saturating_sub(self.heard_ms) < STALL_MS {
            return None;
        }
        self.heard_ms = now_ms;
        if core::mem::replace(&mut self.reopened, true) {
            Some(Stalled::GiveUp)
        } else {
            Some(Stalled::Reopen)
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::large_stack_frames)]

    use super::*;
    use crate::badge::state::SPEECH_LEVEL;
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
    fn a_peak_is_kept_until_it_is_read() {
        let mut capture = Capture::new(1);
        blocks(&mut capture, &stereo(0, BLOCK_SAMPLES));
        blocks(&mut capture, &stereo(400, BLOCK_SAMPLES));
        // Two seconds of silence, without a reading.
        blocks(&mut capture, &stereo(0, BLOCK_SAMPLES * 100));
        assert!(capture.peak() > SPEECH_LEVEL);
        assert_eq!(capture.peak(), 0.0);
        let (peak, floor) = capture.summary();
        assert!(peak > SPEECH_LEVEL);
        assert_eq!(floor, 0.0);
    }

    #[test]
    fn speech_is_above_the_level_of_the_badge_and_silence_below() {
        let level_of = |amplitude, offset: i16| {
            let mut bytes = stereo(amplitude, BLOCK_SAMPLES * 4);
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
    fn a_stream_of_zeros_is_no_microphone() {
        assert!(!alive(&[]));
        assert!(!alive(&[0; 64]));
        assert!(alive(&stereo(1, 8)));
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
}
