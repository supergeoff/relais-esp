//! The voice of an answer, from the frames of the phone to blocks for the speaker: a reserve of
//! encoded frames. No hardware, and the time is an argument.

use alloc::collections::VecDeque;

use super::wire;
use crate::adpcm::{Adpcm, BLOCK_BYTES, BLOCK_SAMPLES};

/// Blocks of 20 ms that the reserve holds: 3 s.
pub const CAPACITY: usize = 150;
/// Blocks in reserve before the voice starts: 200 ms.
const START: usize = 10;
/// A stream with nothing new for this long has ended, or starts with what it has.
const SILENT_MS: u64 = 200;
/// The longest silence that stands for lost frames, in blocks.
const MAX_GAP: u16 = 10;
/// A stream whose first frame comes this soon after a local stop was on its way at that stop, and
/// is stopped too: the phone has not yet heard that it must be silent.
const STOP_HOLD_MS: u64 = 1_000;

/// One block of sound, still encoded.
#[derive(Debug)]
pub struct Block {
    state: Adpcm,
    data: [u8; BLOCK_BYTES],
}

impl Block {
    pub fn samples(&self, pcm: &mut [i16; BLOCK_SAMPLES]) {
        let mut state = self.state;
        state.decode_into(&self.data, pcm);
    }
}

/// What the player gets when it asks for the next 20 ms.
#[derive(Debug)]
pub enum Pull {
    /// The block to play, `None` for 20 ms of silence in the place of a lost frame.
    Sound(Option<Block>),
    /// Nothing yet: ask again in a moment.
    Wait,
    /// There is nothing to play until another frame arrives.
    Over,
}

/// Counts since the start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    /// Frames with sound.
    pub received: u32,
    /// Frames missing from the sequence.
    pub lost: u32,
    /// Times the reserve ran dry before its stream went on.
    pub underruns: u32,
    /// Frames that found the reserve full.
    pub dropped: u32,
}

/// The reserve of one stream at a time.
#[derive(Default)]
pub struct Playback {
    blocks: VecDeque<Option<Block>>,
    stream: Option<u32>,
    next_seq: u16,
    /// Nothing of this stream is played any more.
    stopped: bool,
    started: bool,
    starved: bool,
    /// The stream was given up as over.
    ended: bool,
    /// Until then, a stream that begins is stopped.
    held_until_ms: u64,
    /// Nothing is taken until the link is gone.
    closed: bool,
    last_ms: u64,
    counters: Counters,
}

impl Playback {
    pub const fn new() -> Self {
        Self {
            blocks: VecDeque::new(),
            stream: None,
            next_seq: 0,
            stopped: false,
            started: false,
            starved: false,
            ended: false,
            held_until_ms: 0,
            closed: false,
            last_ms: 0,
            counters: Counters {
                received: 0,
                lost: 0,
                underruns: 0,
                dropped: 0,
            },
        }
    }

    /// Whether sound waits to be played.
    pub fn pending(&self) -> bool {
        !self.blocks.is_empty()
    }

    pub fn counters(&self) -> Counters {
        self.counters
    }

    /// Takes a frame as the phone wrote it. The room for the whole reserve is taken once, with
    /// the first sound.
    // A frame and its block pass by value: a few hundred bytes.
    #[allow(clippy::large_stack_frames)]
    pub fn push(&mut self, frame: &[u8], now_ms: u64) {
        let Some(frame) = wire::speaker_frame(frame) else {
            return;
        };
        if self.closed {
            return;
        }
        let current = self.stream == Some(frame.stream);
        let Some((state, data)) = frame.sound else {
            if current {
                self.silence();
            }
            return;
        };
        self.counters.received += 1;
        if !current {
            self.reset();
            self.stopped = now_ms < self.held_until_ms;
            // Without the room, every frame of the stream counts as dropped.
            let _ = self.blocks.try_reserve_exact(CAPACITY);
            self.stream = Some(frame.stream);
            self.next_seq = frame.seq;
        }
        let gap = frame.seq.wrapping_sub(self.next_seq);
        // Half of the numbers are ahead, the other half late or already heard.
        if self.stopped || gap > u16::MAX / 2 {
            return;
        }
        self.next_seq = frame.seq.wrapping_add(1);
        self.last_ms = now_ms;
        self.counters.lost += u32::from(gap);
        // Both are a hole in what is heard.
        if core::mem::take(&mut self.starved) | core::mem::take(&mut self.ended) {
            self.counters.underruns += 1;
        }
        for _ in 0..gap.min(MAX_GAP) {
            if self.blocks.len() < self.blocks.capacity().min(CAPACITY) {
                self.blocks.push_back(None);
            }
        }
        if self.blocks.len() < self.blocks.capacity().min(CAPACITY) {
            let data = *data;
            self.blocks.push_back(Some(Block { state, data }));
        } else {
            self.counters.dropped += 1;
        }
    }

    /// The next 20 ms. The player asks once for each block that it plays.
    pub fn pull(&mut self, now_ms: u64) -> Pull {
        let silent = now_ms.saturating_sub(self.last_ms) >= SILENT_MS;
        if !self.started {
            if self.blocks.is_empty() {
                return Pull::Over;
            }
            if self.blocks.len() < START && !silent {
                return Pull::Wait;
            }
            self.started = true;
        }
        match self.blocks.pop_front() {
            Some(block) => Pull::Sound(block),
            None if silent => {
                // What may still come gathers a reserve again.
                self.started = false;
                self.starved = false;
                self.ended = true;
                Pull::Over
            }
            None => {
                self.starved = true;
                Pull::Wait
            }
        }
    }

    /// Silences for good the current stream, and one that was on its way, as a button does.
    pub fn stop(&mut self, now_ms: u64) {
        self.held_until_ms = now_ms.saturating_add(STOP_HOLD_MS);
        self.silence();
    }

    /// Lifts the hold of a stop: the phone is asked to say something again. What was stopped
    /// stays so.
    pub fn release(&mut self) {
        self.held_until_ms = 0;
    }

    /// Silences the current stream for good.
    fn silence(&mut self) {
        self.blocks.clear();
        self.stopped = true;
        self.started = false;
        self.starved = false;
        self.ended = false;
    }

    /// Takes nothing more until `clear`: the link is being dropped, with frames still on the air.
    pub fn close(&mut self) {
        self.silence();
        self.closed = true;
    }

    /// Nothing of a stream is left.
    fn reset(&mut self) {
        self.silence();
        self.stream = None;
        self.stopped = false;
    }

    /// Forgets the stream, when its link ends: any stream may follow.
    pub fn clear(&mut self) {
        self.reset();
        self.closed = false;
        self.held_until_ms = 0;
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::badge::wire::{self, HEADER_BYTES};

    /// A frame whose block decodes to a sound that tells `seq` apart from silence.
    fn frame(stream: u32, seq: u16) -> Vec<u8> {
        let state = Adpcm {
            predictor: 1000 + seq as i16 % 1000,
            index: 0,
        };
        wire::voice_frame(stream, seq, state, &[0; BLOCK_BYTES]).to_vec()
    }

    fn push(playback: &mut Playback, stream: u32, seqs: impl IntoIterator<Item = u16>, at: u64) {
        for seq in seqs {
            playback.push(&frame(stream, seq), at);
        }
    }

    /// The first sample of the next block: 0 for silence, else 1000 + `seq`.
    fn sound(playback: &mut Playback, at: u64) -> i16 {
        match playback.pull(at) {
            Pull::Sound(Some(block)) => {
                let mut pcm = [0; BLOCK_SAMPLES];
                block.samples(&mut pcm);
                pcm[0]
            }
            Pull::Sound(None) => 0,
            other => panic!("no sound: {other:?}"),
        }
    }

    fn playing() -> Playback {
        let mut playback = Playback::new();
        push(&mut playback, 1, 0..10, 0);
        playback
    }

    #[test]
    fn nothing_is_over() {
        assert!(matches!(Playback::new().pull(0), Pull::Over));
    }

    #[test]
    fn it_starts_with_200_ms_in_reserve() {
        let mut playback = Playback::new();
        push(&mut playback, 1, 0..9, 0);
        assert!(matches!(playback.pull(0), Pull::Wait));
        push(&mut playback, 1, [9], 10);
        for seq in 0..10 {
            assert_eq!(sound(&mut playback, 10), 1000 + seq);
        }
    }

    #[test]
    fn a_stream_that_ended_short_starts_after_200_ms_of_nothing() {
        let mut playback = Playback::new();
        push(&mut playback, 1, 0..2, 100);
        assert!(matches!(playback.pull(299), Pull::Wait));
        assert_eq!(sound(&mut playback, 300), 1000);
        assert_eq!(sound(&mut playback, 320), 1001);
        assert!(matches!(playback.pull(340), Pull::Over));
    }

    #[test]
    fn an_empty_reserve_waits_then_is_over() {
        let mut playback = playing();
        for _ in 0..10 {
            sound(&mut playback, 0);
        }
        assert!(matches!(playback.pull(199), Pull::Wait));
        assert!(matches!(playback.pull(200), Pull::Over));
        assert_eq!(playback.counters().underruns, 0);
    }

    #[test]
    fn a_reserve_that_ran_dry_before_more_frames_is_an_underrun() {
        let mut playback = playing();
        for _ in 0..10 {
            sound(&mut playback, 0);
        }
        assert!(matches!(playback.pull(50), Pull::Wait));
        assert!(matches!(playback.pull(60), Pull::Wait));
        push(&mut playback, 1, [10], 70);
        assert_eq!(sound(&mut playback, 70), 1010);
        assert_eq!(playback.counters().underruns, 1);
    }

    #[test]
    fn a_stream_resumed_after_it_was_over_gathers_a_reserve_again() {
        let mut playback = playing();
        for _ in 0..10 {
            sound(&mut playback, 0);
        }
        assert!(matches!(playback.pull(500), Pull::Over));
        push(&mut playback, 1, [10], 600);
        assert!(matches!(playback.pull(600), Pull::Wait));
        // The 200 ms that ran dry are heard as a hole.
        assert_eq!(playback.counters().underruns, 1);
    }

    #[test]
    fn a_lost_frame_is_silence_and_is_counted() {
        let mut playback = Playback::new();
        push(&mut playback, 1, [0, 2, 3, 4, 5, 6, 7, 8, 9], 0);
        assert_eq!(sound(&mut playback, 0), 1000);
        assert_eq!(sound(&mut playback, 0), 0);
        assert_eq!(sound(&mut playback, 0), 1002);
        assert_eq!(playback.counters().lost, 1);
        assert_eq!(playback.counters().received, 9);
    }

    #[test]
    fn a_long_hole_is_a_bounded_silence() {
        let mut playback = Playback::new();
        push(&mut playback, 1, [0, 100], 0);
        assert_eq!(sound(&mut playback, 200), 1000);
        for _ in 0..MAX_GAP {
            assert_eq!(sound(&mut playback, 200), 0);
        }
        assert_eq!(sound(&mut playback, 200), 1100);
        assert_eq!(playback.counters().lost, 99);
    }

    #[test]
    fn a_late_or_repeated_frame_is_ignored() {
        let mut playback = Playback::new();
        push(&mut playback, 1, [0, 1, 1, 0], 0);
        assert_eq!(sound(&mut playback, 200), 1000);
        assert_eq!(sound(&mut playback, 200), 1001);
        assert!(matches!(playback.pull(200), Pull::Over));
        assert_eq!(playback.counters().received, 4);
        assert_eq!(playback.counters().lost, 0);
    }

    #[test]
    fn the_sequence_wraps() {
        let mut playback = Playback::new();
        push(&mut playback, 1, [u16::MAX, 0, 1], 0);
        sound(&mut playback, 200);
        sound(&mut playback, 200);
        sound(&mut playback, 200);
        assert!(matches!(playback.pull(200), Pull::Over));
        assert_eq!(playback.counters().lost, 0);
    }

    #[test]
    fn a_new_stream_replaces_the_old_one() {
        let mut playback = playing();
        sound(&mut playback, 0);
        push(&mut playback, 2, 500..510, 0);
        assert_eq!(sound(&mut playback, 0), 1500);
        assert_eq!(playback.counters().lost, 0);
    }

    #[test]
    fn a_frame_without_sound_stops_its_stream_only() {
        let mut playback = playing();
        playback.push(&frame(2, 0)[..HEADER_BYTES], 0);
        assert_eq!(sound(&mut playback, 0), 1000);
        playback.push(&frame(1, 10)[..HEADER_BYTES], 0);
        assert!(matches!(playback.pull(0), Pull::Over));
        push(&mut playback, 1, 10..30, 0);
        assert!(matches!(playback.pull(0), Pull::Over));
        push(&mut playback, 2, 0..10, 0);
        assert_eq!(sound(&mut playback, 0), 1000);
    }

    #[test]
    fn a_stream_stopped_here_stays_silent_until_a_new_one() {
        let mut playback = playing();
        playback.stop(0);
        push(&mut playback, 1, 10..30, 0);
        assert!(matches!(playback.pull(0), Pull::Over));
        push(&mut playback, 2, 0..10, STOP_HOLD_MS);
        assert_eq!(sound(&mut playback, STOP_HOLD_MS), 1000);
    }

    #[test]
    fn a_stream_that_was_on_its_way_at_a_local_stop_stays_silent() {
        let mut playback = Playback::new();
        playback.stop(100);
        push(&mut playback, 1, 0..10, 99 + STOP_HOLD_MS);
        assert!(matches!(playback.pull(99 + STOP_HOLD_MS), Pull::Over));
        // For good, unlike the next one.
        push(&mut playback, 1, 10..20, 100 + STOP_HOLD_MS);
        assert!(matches!(playback.pull(100 + STOP_HOLD_MS), Pull::Over));
        push(&mut playback, 2, 0..10, 100 + STOP_HOLD_MS);
        assert_eq!(sound(&mut playback, 100 + STOP_HOLD_MS), 1000);
    }

    #[test]
    fn a_stop_of_the_phone_holds_no_other_stream() {
        let mut playback = playing();
        playback.push(&frame(1, 10)[..HEADER_BYTES], 0);
        push(&mut playback, 2, 0..10, 0);
        assert_eq!(sound(&mut playback, 0), 1000);
    }

    #[test]
    fn a_closed_reserve_takes_nothing_until_the_link_is_gone() {
        for mut playback in [playing(), Playback::new()] {
            playback.close();
            push(&mut playback, 1, 10..30, 2 * STOP_HOLD_MS);
            push(&mut playback, 2, 0..10, 2 * STOP_HOLD_MS);
            assert!(matches!(playback.pull(3 * STOP_HOLD_MS), Pull::Over));
            playback.clear();
            push(&mut playback, 2, 0..10, 3 * STOP_HOLD_MS);
            assert_eq!(sound(&mut playback, 3 * STOP_HOLD_MS), 1000);
        }
    }

    #[test]
    fn it_tells_whether_something_waits() {
        let mut playback = Playback::new();
        assert!(!playback.pending());
        push(&mut playback, 1, [0], 0);
        assert!(playback.pending());
        playback.stop(0);
        assert!(!playback.pending());
    }

    #[test]
    fn a_replay_is_heard_right_after_a_cut() {
        let mut playback = playing();
        playback.stop(0);
        playback.release();
        push(&mut playback, 1, 10..30, 1);
        assert!(matches!(playback.pull(1), Pull::Over));
        push(&mut playback, 2, 0..10, 1);
        assert_eq!(sound(&mut playback, 1), 1000);
    }

    #[test]
    fn a_cut_link_leaves_nothing_and_any_stream_may_follow() {
        let mut playback = playing();
        playback.stop(0);
        playback.clear();
        assert!(matches!(playback.pull(1000), Pull::Over));
        push(&mut playback, 1, 0..10, 0);
        assert_eq!(sound(&mut playback, 0), 1000);
    }

    #[test]
    fn a_full_reserve_drops_what_arrives() {
        let mut playback = Playback::new();
        push(&mut playback, 1, 0..CAPACITY as u16 + 3, 0);
        assert_eq!(playback.counters().dropped, 3);
        for seq in 0..CAPACITY as i16 {
            assert_eq!(sound(&mut playback, 0), 1000 + seq);
        }
        push(&mut playback, 1, [CAPACITY as u16 + 3], 0);
        assert_eq!(sound(&mut playback, 0), 1000 + CAPACITY as i16 + 3);
        assert_eq!(playback.counters().lost, 0);
    }

    #[test]
    fn a_frame_of_another_length_is_ignored() {
        let mut playback = Playback::new();
        playback.push(&frame(1, 0)[..HEADER_BYTES + 1], 0);
        playback.push(&[], 0);
        assert!(matches!(playback.pull(1000), Pull::Over));
        assert_eq!(playback.counters().received, 0);
    }
}
