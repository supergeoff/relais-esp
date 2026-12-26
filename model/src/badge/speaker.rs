//! What the badge's own speaker plays, block by block: silence while the speaker wakes, a chime
//! or the voice of an answer at its level, then a tail. No hardware.

use crate::adpcm::BLOCK_SAMPLES;

/// Bytes of one block of 20 ms as the I2S takes it: two slots of 16 bits for each sample.
pub const STEREO_BYTES: usize = BLOCK_SAMPLES * 4;
/// Blocks of silence before the voice, 220 ms: the speaker sounds only 180 to 185 ms after the
/// amplifier is enabled, as measured for the beep.
const LEAD_BLOCKS: usize = 11;
/// Blocks of silence after the voice, 100 ms: more than the DMA holds, so that the last sound has
/// left it when the amplifier goes off.
const TAIL_BLOCKS: usize = 5;

/// The three chimes, a drop of water in a glass, made by `scripts/chimes.mjs`: 16 bit mono at
/// 16 kHz, whole blocks, already at the level of the voice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chime {
    /// You can talk.
    Open,
    /// The phrase has left.
    Sent,
    /// The take is dropped.
    Cancelled,
}

impl Chime {
    /// Fills `pcm` with its block `index`. `false` past its end.
    pub fn block(self, index: usize, pcm: &mut [i16; BLOCK_SAMPLES]) -> bool {
        let bytes: &[u8] = match self {
            Chime::Open => include_bytes!("../../sounds/open.pcm"),
            Chime::Sent => include_bytes!("../../sounds/sent.pcm"),
            Chime::Cancelled => include_bytes!("../../sounds/cancelled.pcm"),
        };
        let (blocks, _) = bytes.as_chunks::<{ 2 * BLOCK_SAMPLES }>();
        let Some(block) = blocks.get(index) else {
            return false;
        };
        for (sample, &two) in pcm.iter_mut().zip(block.as_chunks().0) {
            *sample = i16::from_le_bytes(two);
        }
        true
    }
}

/// What the reserve gave for the next block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// The buffer holds it.
    Sound,
    /// The buffer holds it, at its level already, as a chime is.
    Ready,
    /// Nothing yet: 20 ms of silence in its place.
    Wait,
    /// Nothing more to play, unless more frames arrive.
    Over,
}

/// Scales a full scale input to a peak of 4,096, as the beep: level 3 of 4 before the codec. The
/// board's own microphone saturated at the level above.
fn level(pcm: &mut [i16; BLOCK_SAMPLES]) {
    for sample in pcm {
        *sample /= 8;
    }
}

// A block of samples passes by value: 640 bytes, 1,280 in stereo.
#[allow(clippy::large_stack_frames)]
/// The block as the I2S takes it, the same sample in both slots.
pub fn stereo(pcm: &[i16; BLOCK_SAMPLES]) -> [u8; STEREO_BYTES] {
    let mut bytes = [0; STEREO_BYTES];
    let (frames, _) = bytes.as_chunks_mut::<4>();
    for (frame, sample) in frames.iter_mut().zip(pcm) {
        let [low, high] = sample.to_le_bytes();
        *frame = [low, high, low, high];
    }
    bytes
}

/// One run of the speaker, from the amplifier's rise to its fall.
pub struct Speech {
    lead: usize,
    /// The block that was taken to learn that there was something to play.
    first: Option<[i16; BLOCK_SAMPLES]>,
    /// Blocks of the tail already given.
    tail: usize,
}

impl Speech {
    // A block of samples passes by value: 640 bytes, 1,280 in stereo.
    #[allow(clippy::large_stack_frames)]
    pub fn new(first: Option<[i16; BLOCK_SAMPLES]>) -> Speech {
        Speech {
            lead: LEAD_BLOCKS,
            first,
            tail: 0,
        }
    }

    // A block of samples passes by value: 640 bytes, 1,280 in stereo.
    #[allow(clippy::large_stack_frames)]
    /// Fills `pcm` with the next 20 ms, taking them from `pull` once the lead is over. `false`
    /// once the tail is out: the amplifier may go off.
    pub fn next(
        &mut self,
        pcm: &mut [i16; BLOCK_SAMPLES],
        pull: impl FnOnce(&mut [i16; BLOCK_SAMPLES]) -> Next,
    ) -> bool {
        let next = if self.lead > 0 {
            self.lead -= 1;
            Next::Wait
        } else if let Some(first) = self.first.take() {
            *pcm = first;
            Next::Sound
        } else {
            pull(pcm)
        };
        if next == Next::Over {
            if self.tail == TAIL_BLOCKS {
                return false;
            }
            self.tail += 1;
        } else {
            self.tail = 0;
        }
        match next {
            Next::Sound => level(pcm),
            Next::Ready => {}
            Next::Wait | Next::Over => pcm.fill(0),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOUD: [i16; BLOCK_SAMPLES] = [i16::MAX; BLOCK_SAMPLES];

    fn sound(pcm: &mut [i16; BLOCK_SAMPLES]) -> Next {
        *pcm = LOUD;
        Next::Sound
    }

    /// The next block, or `None` at the end.
    fn next(
        speech: &mut Speech,
        pull: impl FnOnce(&mut [i16; BLOCK_SAMPLES]) -> Next,
    ) -> Option<i16> {
        let mut pcm = [7; BLOCK_SAMPLES];
        speech.next(&mut pcm, pull).then(|| pcm[0])
    }

    fn awake(mut speech: Speech) -> Speech {
        for _ in 0..LEAD_BLOCKS {
            assert_eq!(next(&mut speech, |_| panic!("pulled in the lead")), Some(0));
        }
        speech
    }

    #[test]
    fn full_scale_peaks_at_the_level_of_the_beep() {
        let mut pcm = [0; BLOCK_SAMPLES];
        pcm[..4].copy_from_slice(&[i16::MAX, i16::MIN, 0, 800]);
        level(&mut pcm);
        assert_eq!(pcm[..4], [4_095, -4_096, 0, 100]);
    }

    #[test]
    fn the_voice_comes_after_220_ms_of_silence() {
        assert_eq!(LEAD_BLOCKS * 20, 220);
        let mut speech = awake(Speech::new(None));
        assert_eq!(next(&mut speech, sound), Some(4_095));
    }

    #[test]
    fn a_block_taken_to_start_comes_first() {
        let mut speech = awake(Speech::new(Some(LOUD)));
        assert_eq!(
            next(&mut speech, |_| panic!("one block at a time")),
            Some(4_095)
        );
        assert_eq!(next(&mut speech, |_| Next::Wait), Some(0));
    }

    #[test]
    fn it_ends_after_a_tail_of_silence() {
        let mut speech = awake(Speech::new(None));
        for _ in 0..TAIL_BLOCKS {
            assert_eq!(next(&mut speech, |_| Next::Over), Some(0));
        }
        assert_eq!(next(&mut speech, |_| Next::Over), None);
    }

    #[test]
    fn a_voice_that_goes_on_during_the_tail_needs_no_lead() {
        for more in [Next::Wait, Next::Sound] {
            let mut speech = awake(Speech::new(None));
            next(&mut speech, |_| Next::Over);
            next(&mut speech, |_| more);
            if more == Next::Sound {
                assert_eq!(next(&mut speech, sound), Some(4_095));
            }
            for _ in 0..TAIL_BLOCKS {
                assert_eq!(next(&mut speech, |_| Next::Over), Some(0));
            }
            assert_eq!(next(&mut speech, |_| Next::Over), None);
        }
    }

    #[test]
    fn both_slots_of_a_frame_hold_the_sample() {
        let mut pcm = [0; BLOCK_SAMPLES];
        pcm[1] = 0x1234;
        let bytes = stereo(&pcm);
        assert_eq!(bytes[..8], [0, 0, 0, 0, 0x34, 0x12, 0x34, 0x12]);
    }

    #[test]
    fn the_chimes_are_whole_blocks_at_the_level_of_the_voice() {
        for (chime, blocks) in [(Chime::Open, 10), (Chime::Sent, 30), (Chime::Cancelled, 28)] {
            let mut pcm = [0; BLOCK_SAMPLES];
            let (mut index, mut peak) = (0, 0);
            while chime.block(index, &mut pcm) {
                index += 1;
                peak = pcm.iter().fold(peak, |most, s| s.unsigned_abs().max(most));
            }
            assert_eq!((index, peak), (blocks, 4_096), "{chime:?}");
        }
    }

    #[test]
    fn a_block_at_its_level_is_left_as_it_is() {
        let mut speech = awake(Speech::new(None));
        assert_eq!(
            next(&mut speech, |pcm| {
                *pcm = LOUD;
                Next::Ready
            }),
            Some(i16::MAX)
        );
    }
}
