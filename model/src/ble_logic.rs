//! Pure logic of the BLE link: the static random address from the efuse MAC, which phone may pair,
//! and when a link that does not get ready is closed.
//!
//! This file uses `core` only, so `cargo test` in `model/` runs its tests on the Mac.

/// Random static address of the board, derived from the efuse MAC.
///
/// The efuse MAC lists its most significant byte first, while BLE sends the address least
/// significant byte first, so the bytes are reversed. The two top bits of the last byte, which
/// is the most significant byte of the address, are then set. That marks a static random address.
pub fn static_address(mac: [u8; 6]) -> [u8; 6] {
    let mut address = mac;
    address.reverse();
    address[5] |= 0xC0;
    address
}

/// Whether a phone may pair: any phone while none is bonded, afterwards the bonded one only,
/// after a new install for instance.
pub fn may_pair(bonded: bool, known_peer: bool) -> bool {
    !bonded || known_peer
}

/// The time a link has to be encrypted and subscribed.
pub const SETUP_LIMIT_MS: u64 = 30_000;
/// The same while a pairing code shows, which someone has to type.
pub const PAIRING_LIMIT_MS: u64 = 90_000;

/// Whether a link of this age is to be closed, so that it does not keep the known phone out.
/// `ready` means encrypted and subscribed.
pub fn link_overdue(age_ms: u64, ready: bool, code_shown: bool) -> bool {
    let limit = if code_shown {
        PAIRING_LIMIT_MS
    } else {
        SETUP_LIMIT_MS
    };
    !ready && age_ms >= limit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_may_pair_when_none_is_bonded_or_when_it_is_the_bonded_one() {
        assert!(may_pair(false, false));
        assert!(may_pair(false, true));
        assert!(may_pair(true, true));
        assert!(!may_pair(true, false));
    }

    #[test]
    fn a_link_that_never_gets_ready_is_closed_later_while_a_code_shows() {
        assert!(!link_overdue(SETUP_LIMIT_MS - 1, false, false));
        assert!(link_overdue(SETUP_LIMIT_MS, false, false));
        assert!(!link_overdue(SETUP_LIMIT_MS, false, true));
        assert!(link_overdue(PAIRING_LIMIT_MS, false, true));
        assert!(!link_overdue(u64::MAX, true, false));
    }

    #[test]
    fn address_is_static_random_little_endian() {
        assert_eq!(
            static_address([0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc]),
            [0xbc, 0x9a, 0x78, 0x56, 0x34, 0xd2]
        );
        assert_eq!(
            static_address([0xf4, 0x12, 0x34, 0x56, 0x78, 0x9a]),
            [0x9a, 0x78, 0x56, 0x34, 0x12, 0xf4]
        );
    }
}
