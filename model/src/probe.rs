//! What the `beep-probe` build of the firmware reads in its own recording: the level and the
//! energy at the frequency of the tone, so that the speaker cannot be confused with noise. The
//! samples are those of one microphone at `tone::SAMPLE_RATE`, the integers are in LSB.

use crate::tone::SAMPLE_RATE;

/// Samples of one detection window, 5 ms.
const WINDOW: usize = SAMPLE_RATE as usize / 200;
/// Left out at each end of the tone, 10 ms: its ramps and the delay of the codec.
const EDGE: usize = SAMPLE_RATE as usize / 100;
/// The windows of silence and of the room after the tone, 80 ms.
const QUIET: usize = SAMPLE_RATE as usize * 80 / 1_000;
/// The least amplitude that counts as the tone.
const FLOOR: u32 = 10;

/// One run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Measure {
    /// RMS of the last 80 ms of the recording.
    pub silence: u32,
    /// RMS while the tone is played.
    pub tone: u32,
    /// Amplitude at the frequency of the tone while it is played.
    pub tone_hz: u32,
    /// RMS of the 80 ms that start 10 ms after the tone.
    pub after: u32,
    /// Start of the first 5 ms window that holds the tone, from the rise of the amplifier.
    pub first_ms: Option<u32>,
}

/// The level of the samples without their constant offset.
pub fn rms(samples: &[i16]) -> u32 {
    let count = samples.len() as i64;
    if count == 0 {
        return 0;
    }
    let (sum, squares) = samples.iter().fold((0i64, 0i64), |(sum, squares), &s| {
        let s = i64::from(s);
        (sum + s, squares + s * s)
    });
    ((count * squares - sum * sum) / (count * count))
        .unsigned_abs()
        .isqrt() as u32
}

/// `core` has no cosine. The series is exact far beyond the need from 0 to pi.
fn cos(x: f64) -> f64 {
    let (mut term, mut sum) = (1.0, 1.0);
    for n in 1..14 {
        term *= -x * x / f64::from((2 * n - 1) * 2 * n);
        sum += term;
    }
    sum
}

/// The amplitude of the sine of `hz` in the samples, by the Goertzel filter.
pub fn amplitude(samples: &[i16], hz: u32) -> u32 {
    let count = samples.len();
    if count == 0 {
        return 0;
    }
    // Without the offset, which would leak into a window of few periods.
    let mean = samples.iter().map(|&s| i64::from(s)).sum::<i64>() / count as i64;
    let factor = 2.0 * cos(core::f64::consts::TAU * f64::from(hz) / f64::from(SAMPLE_RATE));
    let (mut last, mut before) = (0.0, 0.0);
    for &s in samples {
        let next = (i64::from(s) - mean) as f64 + factor * last - before;
        before = last;
        last = next;
    }
    let power = last * last + before * before - factor * last * before;
    // The amplitude is twice the magnitude of the sum, over the count.
    let squared = 4.0 * power / (count as f64 * count as f64);
    (squared.max(0.0) as u64).isqrt() as u32
}

/// Reads a recording: `lead` and `len` are the samples before the tone and of the tone as played,
/// `offset_us` the time of the first recorded sample after the rise of the amplifier.
pub fn analyze(record: &[i16], lead: usize, len: usize, hz: u32, offset_us: u64) -> Measure {
    let part = |from: usize, to: usize| {
        record
            .get(from.min(record.len())..to.min(record.len()))
            .unwrap_or_default()
    };
    let played = part(lead + EDGE, lead + len - EDGE.min(len));
    let quiet = part(record.len().saturating_sub(QUIET), record.len());
    let tone_hz = amplitude(played, hz);
    let noise = quiet
        .chunks_exact(WINDOW)
        .map(|window| amplitude(window, hz))
        .max()
        .unwrap_or(0);
    // Half the tone once it is established, and well above what the silence holds.
    let threshold = (tone_hz / 2).max(noise * 4).max(FLOOR);
    let first_ms = (tone_hz >= threshold)
        .then(|| {
            record
                .chunks_exact(WINDOW)
                .position(|window| amplitude(window, hz) >= threshold)
        })
        .flatten()
        .map(|index| (offset_us / 1_000) as u32 + (index * WINDOW) as u32 * 1_000 / SAMPLE_RATE);
    Measure {
        silence: rms(quiet),
        tone: rms(played),
        tone_hz,
        after: rms(part(lead + len + EDGE, lead + len + EDGE + QUIET)),
        first_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tone::{self, SAMPLE_RATE};
    use std::vec::Vec;

    fn square(amplitude: i16, period: usize, len: usize) -> Vec<i16> {
        (0..len)
            .map(|i| {
                if i % period < period / 2 {
                    amplitude
                } else {
                    -amplitude
                }
            })
            .collect()
    }

    fn sine(amplitude: f64, hz: f64, len: usize) -> Vec<i16> {
        (0..len)
            .map(|i| {
                let angle = core::f64::consts::TAU * hz * i as f64 / f64::from(SAMPLE_RATE);
                (amplitude * angle.sin()).round() as i16
            })
            .collect()
    }

    fn close(value: u32, expected: u32) -> bool {
        value.abs_diff(expected) <= expected / 50 + 2
    }

    #[test]
    fn rms_ignores_the_constant_offset() {
        assert_eq!(rms(&[]), 0);
        assert_eq!(rms(&[1_000; 80]), 0);
        let shifted: Vec<i16> = square(300, 16, 160).iter().map(|s| s + 500).collect();
        assert!(close(rms(&shifted), 300));
    }

    #[test]
    fn amplitude_is_that_of_the_sine_at_the_frequency() {
        for hz in [441.0, 1_000.0] {
            let wave = sine(2_000.0, hz, 3_200);
            assert!(close(amplitude(&wave, hz as u32), 2_000), "{hz}");
        }
        assert_eq!(amplitude(&[], 1_000), 0);
    }

    #[test]
    fn amplitude_rejects_the_other_frequencies_and_the_offset() {
        assert!(amplitude(&sine(2_000.0, 3_000.0, 800), 1_000) < 5);
        assert!(amplitude(&[3_000; 800], 1_000) < 5);
    }

    /// Silence, then the tone from `start` to `end`.
    fn heard(start: usize, end: usize, len: usize) -> Vec<i16> {
        let wave = sine(1_000.0, 1_000.0, len);
        (0..len)
            .map(|i| {
                if (start..end).contains(&i) {
                    wave[i]
                } else {
                    (i % 3) as i16
                }
            })
            .collect()
    }

    #[test]
    fn a_tone_gives_its_levels_and_the_time_it_started() {
        // 120 ms of lead, 60 ms of tone, heard 10 ms late.
        let record = heard(2_080, 3_040, 6_000);
        let measure = analyze(&record, 1_920, 960, 1_000, 0);
        assert!(measure.silence <= 1);
        assert!(measure.tone_hz > 700, "{}", measure.tone_hz);
        assert!(measure.tone > 400);
        assert!(measure.after < 250);
        assert_eq!(measure.first_ms, Some(130));
    }

    #[test]
    fn the_start_of_the_recording_counts_in_the_time() {
        let record = heard(80, 9_680, 13_000);
        let measure = analyze(&record, 80, 9_600, 1_000, 2_000);
        assert!(close(measure.tone_hz, 1_000));
        assert_eq!(measure.first_ms, Some(7));
    }

    #[test]
    fn noise_alone_is_no_tone() {
        let record = heard(0, 0, 6_000);
        let measure = analyze(&record, 1_920, 960, 1_000, 0);
        assert_eq!(measure.first_ms, None);
        assert_eq!(measure.tone_hz, 0);
    }

    #[test]
    fn a_short_recording_does_not_panic() {
        let measure = analyze(&[5; 100], 1_920, 960, 1_000, 0);
        assert_eq!(
            (measure.tone, measure.tone_hz, measure.first_ms),
            (0, 0, None)
        );
    }

    #[test]
    fn the_long_tone_is_the_beep_made_longer() {
        for frame in 0..tone::BEEP_FRAMES + 2 {
            assert_eq!(tone::burst(frame, tone::BEEP_FRAMES), tone::beep(frame));
        }
        let long = 9_600;
        let max = (0..long).map(|i| tone::burst(i, long).unsigned_abs()).max();
        assert_eq!(max, Some(8_192));
    }
}
