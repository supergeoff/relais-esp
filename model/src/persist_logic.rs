//! The checksum of the records kept in flash.

/// Offset basis of FNV-1a, 32 bits.
const FNV_OFFSET: u32 = 0x811c_9dc5;

/// Prime of FNV-1a, 32 bits.
const FNV_PRIME: u32 = 0x0100_0193;

/// FNV-1a checksum of `data`, 32 bits.
pub fn checksum(data: &[u8]) -> u32 {
    data.iter().fold(FNV_OFFSET, |hash, &byte| {
        (hash ^ u32::from(byte)).wrapping_mul(FNV_PRIME)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_known_value() {
        assert_eq!(checksum(b""), 0x811c_9dc5);
        assert_eq!(checksum(b"a"), 0xe40c_292c);
    }
}
