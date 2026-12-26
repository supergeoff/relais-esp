//! IMA ADPCM by blocks of 320 samples (20 ms at 16 kHz), low nibble first.

/// Samples in one block.
pub const BLOCK_SAMPLES: usize = 320;
/// Bytes of one encoded block.
pub const BLOCK_BYTES: usize = BLOCK_SAMPLES / 2;

#[rustfmt::skip]
const STEPS: [u16; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
const INDEX_MOVES: [i8; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];
const MAX_INDEX: u8 = 88;

/// Codec state. The values sent with a block are the ones it had before that block.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Adpcm {
    pub predictor: i16,
    pub index: u8,
}

impl Adpcm {
    pub fn encode(&mut self, pcm: &[i16; BLOCK_SAMPLES]) -> [u8; BLOCK_BYTES] {
        let mut data = [0; BLOCK_BYTES];
        for (byte, pair) in data.iter_mut().zip(pcm.as_chunks::<2>().0) {
            let low = self.encode_sample(pair[0]);
            *byte = low | (self.encode_sample(pair[1]) << 4);
        }
        data
    }

    // The block is returned by value: 640 bytes plus the caller copy.
    #[allow(clippy::large_stack_frames)]
    pub fn decode(&mut self, data: &[u8; BLOCK_BYTES]) -> [i16; BLOCK_SAMPLES] {
        let mut pcm = [0; BLOCK_SAMPLES];
        self.decode_into(data, &mut pcm);
        pcm
    }

    /// As `decode`, without a block by value.
    pub fn decode_into(&mut self, data: &[u8; BLOCK_BYTES], pcm: &mut [i16; BLOCK_SAMPLES]) {
        for (pair, &byte) in pcm.as_chunks_mut::<2>().0.iter_mut().zip(data) {
            pair[0] = self.decode_sample(byte & 0x0f);
            pair[1] = self.decode_sample(byte >> 4);
        }
    }

    fn step(&mut self) -> i32 {
        self.index = self.index.min(MAX_INDEX);
        i32::from(STEPS[usize::from(self.index)])
    }

    fn encode_sample(&mut self, sample: i16) -> u8 {
        let mut step = self.step();
        let mut diff = i32::from(sample) - i32::from(self.predictor);
        let mut code = 0;
        if diff < 0 {
            code = 8;
            diff = -diff;
        }
        for bit in [4, 2, 1] {
            if diff >= step {
                code |= bit;
                diff -= step;
            }
            step >>= 1;
        }
        // The encoder follows the decoder, so that both keep the same state.
        self.decode_sample(code);
        code
    }

    fn decode_sample(&mut self, code: u8) -> i16 {
        let step = self.step();
        let mut diff = step >> 3;
        if code & 4 != 0 {
            diff += step;
        }
        if code & 2 != 0 {
            diff += step >> 1;
        }
        if code & 1 != 0 {
            diff += step >> 2;
        }
        if code & 8 != 0 {
            diff = -diff;
        }
        let next = i32::from(self.predictor) + diff;
        self.predictor = next.clamp(i16::MIN.into(), i16::MAX.into()) as i16;
        self.index = self
            .index
            .saturating_add_signed(INDEX_MOVES[usize::from(code & 7)])
            .min(MAX_INDEX);
        self.predictor
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::large_stack_frames)]

    use super::*;
    use std::collections::HashMap;
    use std::format;
    use std::vec::Vec;

    fn sine() -> [i16; 960] {
        core::array::from_fn(|i| {
            (12000.0 * (core::f64::consts::TAU * 440.0 * i as f64 / 16000.0).sin()).round() as i16
        })
    }

    /// The same file is read by the Kotlin codec of the phone.
    #[test]
    fn matches_the_shared_vectors() {
        let vectors: HashMap<&str, Vec<u8>> = include_str!("../tests/data/adpcm-vectors.txt")
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| {
                let (key, hex) = l.split_once('=').unwrap();
                let bytes = (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                    .collect();
                (key, bytes)
            })
            .collect();
        let le = |s: &[i16]| s.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        let (mut enc, mut dec) = (Adpcm::default(), Adpcm::default());
        for n in 1..=3 {
            let pcm: Vec<i16> = vectors[format!("pcm{n}").as_str()]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&b| i16::from_le_bytes(b))
                .collect();
            let before = enc;
            let data = enc.encode(pcm.as_slice().try_into().unwrap());
            // blockN: seq u16, predictor i16, index u8, kind u8, then the data.
            let block = &vectors[format!("block{n}").as_str()];
            assert_eq!(before.predictor.to_le_bytes(), block[2..4]);
            assert_eq!(before.index, block[4]);
            assert_eq!(data[..], block[6..]);
            assert_eq!(
                le(&dec.decode(&data)),
                vectors[format!("decoded{n}").as_str()]
            );
        }
    }

    #[test]
    fn a_sine_survives_the_round_trip() {
        let pcm = sine();
        let (mut enc, mut dec) = (Adpcm::default(), Adpcm::default());
        let (mut signal, mut noise) = (0.0f64, 0.0f64);
        for block in pcm.as_chunks::<BLOCK_SAMPLES>().0 {
            let data = enc.encode(block);
            for (&a, b) in block.iter().zip(dec.decode(&data)) {
                signal += f64::from(a).powi(2);
                noise += (f64::from(a) - f64::from(b)).powi(2);
            }
        }
        let snr = 10.0 * (signal / noise).log10();
        assert!(snr >= 20.0, "snr {snr}");
    }

    #[test]
    fn a_block_decodes_alone_from_its_own_state() {
        let pcm = sine();
        let (mut enc, mut dec) = (Adpcm::default(), Adpcm::default());
        for block in pcm.as_chunks::<BLOCK_SAMPLES>().0 {
            let before = enc;
            let data = enc.encode(block);
            let mut alone = before;
            assert_eq!(alone.decode(&data), dec.decode(&data));
            assert_eq!(dec, enc);
        }
    }

    #[test]
    fn the_low_nibble_comes_first() {
        let mut pcm = [0i16; BLOCK_SAMPLES];
        pcm[0] = 100;
        assert_eq!(Adpcm::default().encode(&pcm)[0] & 0x0f, 7);
    }

    #[test]
    fn extremes_and_a_wild_index_do_not_overflow() {
        let pcm = core::array::from_fn(|i| if i % 2 == 0 { i16::MAX } else { i16::MIN });
        let mut state = Adpcm {
            predictor: i16::MIN,
            index: 255,
        };
        let data = state.encode(&pcm);
        assert!(state.index <= 88);
        state.index = 255;
        state.decode(&data);
        assert!(state.index <= 88);
    }
}
