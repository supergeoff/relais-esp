//! Host tests of the `nvs` records. They run `records.rs` on the mock flash of sequential-storage,
//! which stops in the middle of a write or an erase, included from the firmware sources.

#![cfg_attr(
    not(test),
    allow(dead_code, reason = "the host crate exists only to run its tests")
)]

#[path = "../../../src/bin/main/records.rs"]
mod records;

#[cfg(test)]
mod tests {
    use board_model::badge::memory::{Memory, Notes};
    use board_model::credentials::{Credentials, RECORD_BYTES};
    use futures::executor::block_on;
    use sequential_storage::mock_flash::{MockFlashBase, WriteCountCheck};

    use crate::records::{self, Buffer, Map};

    /// The `nvs` partition: six pages of 4 KiB.
    type Flash = MockFlashBase<6, 4, 1024>;

    fn blank() -> Flash {
        Flash::new(WriteCountCheck::Twice, None, true)
    }

    fn wifi(name: &str) -> Credentials {
        Credentials::new(name.as_bytes(), b"password1").unwrap()
    }

    fn ssid(credentials: Option<Credentials>) -> Option<Vec<u8>> {
        credentials.map(|credentials| credentials.ssid().to_vec())
    }

    /// A paired memory whose texts differ with `n` and whose record is large.
    fn memory(n: u8) -> Memory {
        Memory {
            bond: Some([n; 40]),
            notes: Notes {
                phone_name: format!("phone-{n}"),
                beep: false,
                titles: (0..10)
                    .map(|i| format!("title-{n}-{i}-{}", "x".repeat(45)))
                    .collect(),
            },
        }
    }

    fn erased(beep: bool) -> Memory {
        Memory {
            bond: None,
            notes: Notes {
                beep,
                ..Notes::default()
            },
        }
    }

    fn map(flash: &mut Flash) -> Map<&mut Flash> {
        records::open(flash).unwrap()
    }

    fn load(flash: &mut Flash) -> (Option<Vec<u8>>, Memory) {
        let mut buffer = Buffer::new();
        let mut map = map(flash);
        let wifi = ssid(block_on(records::load_wifi(&mut map, &mut buffer)));
        (wifi, block_on(records::load_memory(&mut map, &mut buffer)))
    }

    fn save(flash: &mut Flash, memory: &Memory) -> bool {
        block_on(records::save_memory(
            &mut map(flash),
            &mut Buffer::new(),
            memory,
        ))
    }

    fn save_wifi(flash: &mut Flash, credentials: &Credentials) -> bool {
        block_on(records::save_wifi(
            &mut map(flash),
            &mut Buffer::new(),
            credentials,
        ))
    }

    fn erase(flash: &mut Flash) -> bool {
        block_on(records::erase_phone(&mut map(flash), &mut Buffer::new()))
    }

    fn holds(flash: &Flash, text: &[u8]) -> bool {
        flash.as_bytes().windows(text.len()).any(|at| at == text)
    }

    #[test]
    fn a_blank_partition_reads_as_nothing() {
        assert_eq!(load(&mut blank()), (None, Memory::default()));
    }

    #[test]
    fn the_records_come_back() {
        let mut flash = blank();
        assert!(save_wifi(&mut flash, &wifi("home")));
        for n in 0..20 {
            assert!(save(&mut flash, &memory(n)));
        }
        assert_eq!(load(&mut flash), (Some(b"home".to_vec()), memory(19)));
    }

    #[test]
    fn a_wifi_record_of_the_demo_is_read_and_its_volume_ignored() {
        use sequential_storage::cache::Cache;
        use sequential_storage::map::{MapConfig, MapStorage};

        let mut flash = blank();
        {
            let mut old = MapStorage::<u8, _, _>::new(
                &mut flash,
                MapConfig::new(Flash::FULL_FLASH_RANGE),
                Cache::new_uncached(),
            );
            let mut buffer = Buffer::new();
            let mut record = [0; RECORD_BYTES];
            let len = wifi("home").encode(&mut record);
            block_on(old.store_item(buffer.bytes(), &1, &&record[..len])).unwrap();
            block_on(old.store_item(buffer.bytes(), &2, &&[1u8, 3][..])).unwrap();
        }
        assert_eq!(
            load(&mut flash),
            (Some(b"home".to_vec()), Memory::default())
        );
    }

    #[test]
    fn a_forgotten_network_is_gone() {
        let mut flash = blank();
        assert!(save(&mut flash, &memory(1)));
        assert!(save_wifi(&mut flash, &wifi("home")));
        assert!(block_on(records::forget_wifi(
            &mut map(&mut flash),
            &mut Buffer::new()
        )));
        assert_eq!(load(&mut flash), (None, memory(1)));
    }

    #[test]
    fn forgetting_the_phone_leaves_no_trace_of_it() {
        for beep in [false, true] {
            let mut flash = blank();
            assert!(save_wifi(&mut flash, &wifi("home")));
            let mut kept = memory(7);
            kept.notes.beep = beep;
            for _ in 0..8 {
                assert!(save(&mut flash, &kept));
            }
            assert!(holds(&flash, b"title-7-"));
            assert!(erase(&mut flash));
            assert_eq!(load(&mut flash), (Some(b"home".to_vec()), erased(beep)));
            for trace in [&b"title-7-"[..], b"phone-7", &[7; 40]] {
                assert!(!holds(&flash, trace));
            }
        }
    }

    #[test]
    fn a_cut_save_gives_the_old_or_the_new_memory() {
        // Every number of earlier saves over the first pages, so that the cut save also lands on a
        // page change. Then around the 31st save, the first that erases a page and migrates it.
        for saves in (1..=14).chain(29..=38) {
            let mut flash = blank();
            assert!(save_wifi(&mut flash, &wifi("home")));
            for n in 0..saves {
                assert!(save(&mut flash, &memory(n)));
            }
            let old = memory(saves - 1);
            for after in 0.. {
                let mut copy = flash.clone();
                copy.bytes_until_shutoff = Some(after);
                let done = save(&mut copy, &memory(100));
                let ran_to_the_end = copy.bytes_until_shutoff.is_some();
                copy.bytes_until_shutoff = None;
                let (wifi, read) = load(&mut copy);
                assert_eq!(wifi, Some(b"home".to_vec()));
                assert!(
                    read == old || read == memory(100),
                    "{saves} saves, cut {after}"
                );
                assert!(save(&mut copy, &memory(101)));
                assert_eq!(load(&mut copy).1, memory(101));
                if ran_to_the_end {
                    assert!(done);
                    break;
                }
            }
        }
    }

    #[test]
    fn a_cut_erase_never_brings_back_an_older_phone() {
        for saves in [1, 3, 6, 11, 14, 30, 31, 36] {
            let mut flash = blank();
            assert!(save_wifi(&mut flash, &wifi("home")));
            for n in 0..saves {
                assert!(save(&mut flash, &memory(n)));
            }
            let last = memory(saves - 1);
            for after in 0.. {
                let mut copy = flash.clone();
                copy.bytes_until_shutoff = Some(after);
                let done = erase(&mut copy);
                let ran_to_the_end = copy.bytes_until_shutoff.is_some();
                copy.bytes_until_shutoff = None;
                let (wifi, read) = load(&mut copy);
                // The old phone, or none: the Wi-Fi may be lost.
                assert!(
                    read == last || read == erased(false) || read == Memory::default(),
                    "{saves} saves, cut {after}: {read:?}"
                );
                assert!(wifi.is_none() || wifi == Some(b"home".to_vec()));
                if read == last {
                    assert_eq!(wifi, Some(b"home".to_vec()));
                }
                if ran_to_the_end {
                    assert!(done);
                    assert_eq!(read, erased(false));
                    break;
                }
            }
        }
    }
}
