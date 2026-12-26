//! What the audio path fixes for the codec.

pub const SAMPLE_RATE: u32 = 16_000;

/// Whether ALDO1, which powers the audio parts, is on at its voltage.
pub fn powered(enabled: bool, mv: Option<u16>) -> bool {
    enabled && mv == Some(3300)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_enabled_aldo1_with_exact_setpoint() {
        assert!(powered(true, Some(3300)));
        assert!(!powered(false, Some(3300)));
        assert!(!powered(true, None));
        assert!(!powered(true, Some(3200)));
        assert!(!powered(true, Some(3400)));
    }
}
