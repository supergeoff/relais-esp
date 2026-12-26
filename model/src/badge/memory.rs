//! What the badge keeps in flash, and how it is written there.

use alloc::string::String;
use alloc::vec::Vec;

use crate::persist_logic::checksum;

/// The largest record.
pub const MAX_BYTES: usize = 2048;
/// Titles kept for the list shown without the phone.
pub const TITLES: usize = 10;
const TITLE_CHARS: usize = 60;
/// Bounds a text whatever its characters, so that ten titles always fit in the record.
const TITLE_BYTES: usize = 180;
const FORMAT: u8 = 1;
const BONDED: u8 = 1;
const BEEP: u8 = 2;

/// What the badge learns from the phone and shows without it. No conversation identifier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notes {
    pub phone_name: String,
    pub beep: bool,
    pub titles: Vec<String>,
}

impl Default for Notes {
    fn default() -> Notes {
        Notes {
            phone_name: String::new(),
            beep: true,
            titles: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    /// The pairing with the phone, opaque here.
    pub bond: Option<[u8; 40]>,
    pub notes: Notes,
}

/// The beginning of a text that the record keeps, whole characters only.
pub(crate) fn cut(text: &str) -> &str {
    let end = text
        .char_indices()
        .enumerate()
        .take_while(|&(n, (at, c))| n < TITLE_CHARS && at + c.len_utf8() <= TITLE_BYTES)
        .last()
        .map_or(0, |(_, (at, c))| at + c.len_utf8());
    &text[..end]
}

fn put(out: &mut Vec<u8>, text: &str) {
    let text = cut(text);
    // `cut` keeps the length within a byte.
    out.push(text.len() as u8);
    out.extend_from_slice(text.as_bytes());
}

fn take<'a>(bytes: &mut &'a [u8], length: usize) -> Option<&'a [u8]> {
    let (taken, rest) = bytes.split_at_checked(length)?;
    *bytes = rest;
    Some(taken)
}

fn byte(bytes: &mut &[u8]) -> Option<u8> {
    Some(take(bytes, 1)?[0])
}

fn text(bytes: &mut &[u8]) -> Option<String> {
    let length = byte(bytes)?.into();
    String::from_utf8(take(bytes, length)?.to_vec()).ok()
}

impl Memory {
    /// The checksum of the rest, then the format, the flags, the bond and the texts.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(MAX_BYTES);
        out.extend_from_slice(&[0; 4]);
        out.push(FORMAT);
        let bonded = if self.bond.is_some() { BONDED } else { 0 };
        out.push(bonded | if self.notes.beep { BEEP } else { 0 });
        if let Some(bond) = &self.bond {
            out.extend_from_slice(bond);
        }
        put(&mut out, &self.notes.phone_name);
        let titles = self.notes.titles.iter().take(TITLES);
        out.push(titles.len() as u8);
        for title in titles {
            put(&mut out, title);
        }
        let sum = checksum(&out[4..]);
        out[..4].copy_from_slice(&sum.to_le_bytes());
        out
    }

    /// `None` for a record that is cut, altered or of another format.
    // The lint measures the value returned: its texts are on the heap.
    #[allow(clippy::large_stack_frames)]
    pub fn decode(bytes: &[u8]) -> Option<Memory> {
        let (sum, mut rest) = bytes.split_first_chunk::<4>()?;
        if u32::from_le_bytes(*sum) != checksum(rest) || byte(&mut rest)? != FORMAT {
            return None;
        }
        let flags = byte(&mut rest)?;
        let bond = if flags & BONDED != 0 {
            Some(take(&mut rest, 40)?.try_into().ok()?)
        } else {
            None
        };
        let phone_name = text(&mut rest)?;
        let count = byte(&mut rest)?;
        let titles = (0..count).map(|_| text(&mut rest)).collect::<Option<_>>()?;
        Some(Memory {
            bond,
            notes: Notes {
                phone_name,
                beep: flags & BEEP != 0,
                titles,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::large_stack_frames)]

    use super::*;
    use alloc::string::String;
    use alloc::vec;

    fn full() -> Memory {
        Memory {
            bond: Some(core::array::from_fn(|i| i as u8)),
            notes: Notes {
                phone_name: String::from("Poco"),
                beep: false,
                titles: vec![String::from("Thé"), String::from("Café")],
            },
        }
    }

    #[test]
    fn everything_comes_back() {
        for memory in [full(), Memory::default()] {
            assert_eq!(Memory::decode(&memory.encode()), Some(memory));
        }
    }

    #[test]
    fn a_new_badge_beeps() {
        assert!(Memory::default().notes.beep);
    }

    #[test]
    fn a_damaged_record_is_not_read() {
        let bytes = full().encode();
        for length in 0..bytes.len() {
            assert_eq!(Memory::decode(&bytes[..length]), None, "cut at {length}");
        }
        for at in 0..bytes.len() {
            let mut altered = bytes.clone();
            altered[at] ^= 1;
            assert_eq!(Memory::decode(&altered), None, "altered at {at}");
        }
    }

    #[test]
    fn a_long_title_is_cut_between_characters() {
        let mut memory = full();
        memory.notes.titles = vec!["é".repeat(200)];
        let read = Memory::decode(&memory.encode()).unwrap();
        assert_eq!(read.notes.titles, ["é".repeat(60)]);
    }

    #[test]
    fn the_largest_record_fits_with_ten_titles() {
        let mut memory = full();
        memory.notes.phone_name = "€".repeat(200);
        memory.notes.titles = vec!["€".repeat(200); 12];
        let bytes = memory.encode();
        assert!(bytes.len() <= MAX_BYTES, "{}", bytes.len());
        let read = Memory::decode(&bytes).unwrap();
        assert_eq!(read.notes.titles.len(), TITLES);
        assert_eq!(read.notes.titles[9], "€".repeat(60));
        // Four bytes a character: the length in bytes bounds too.
        memory.notes.titles = vec!["🙂".repeat(200); 10];
        assert!(memory.encode().len() <= MAX_BYTES);
    }

    #[test]
    fn a_record_without_a_phone_nor_a_beep_comes_back() {
        let mut memory = full();
        memory.bond = None;
        memory.notes.beep = false;
        assert_eq!(Memory::decode(&memory.encode()), Some(memory));
    }
}
