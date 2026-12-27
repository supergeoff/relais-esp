//! How a sleeping badge rests: in light sleep, still reachable, or in deep sleep. No hardware.

/// A bonded badge without a link for this long goes to deep sleep.
pub const UNLINKED_LIMIT_MS: u64 = 600_000;
/// Connection interval asked while the badge rests.
pub const REST_INTERVAL_MS: u32 = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rest {
    Light,
    Deep,
}

/// The sleep of a badge that has fallen asleep. `unlinked_ms` is `None` with a link.
pub fn mode(bonded: bool, unlinked_ms: Option<u64>) -> Rest {
    if bonded && unlinked_ms.is_none_or(|ms| ms < UNLINKED_LIMIT_MS) {
        Rest::Light
    } else {
        Rest::Deep
    }
}

/// Whether the phone keeps the link close enough to `REST_INTERVAL_MS`.
pub fn is_slow(interval_ms: u32) -> bool {
    (400..=600).contains(&interval_ms)
}

/// Since when there is no link, on a clock that goes on through light sleep.
#[derive(Default)]
pub struct LinkClock {
    lost_ms: Option<u64>,
}

impl LinkClock {
    /// Takes the state of the link, and tells for how long it has been missing.
    pub fn observe(&mut self, linked: bool, now_ms: u64) -> Option<u64> {
        if linked {
            self.lost_ms = None;
        } else {
            self.lost_ms.get_or_insert(now_ms);
        }
        self.lost_ms.map(|lost| now_ms.saturating_sub(lost))
    }

    /// When the missing link will have lasted `UNLINKED_LIMIT_MS`.
    pub fn deadline_ms(&self) -> Option<u64> {
        self.lost_ms
            .map(|lost| lost.saturating_add(UNLINKED_LIMIT_MS))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paired_badge_rests_lightly() {
        assert_eq!(mode(true, None), Rest::Light);
        assert_eq!(mode(true, Some(0)), Rest::Light);
    }

    #[test]
    fn ten_minutes_without_a_link_sleep_deeply() {
        assert_eq!(mode(true, Some(599_999)), Rest::Light);
        assert_eq!(mode(true, Some(600_000)), Rest::Deep);
    }

    #[test]
    fn a_link_back_restarts_the_count() {
        let mut clock = LinkClock::default();
        assert_eq!(clock.observe(false, 1_000), Some(0));
        assert_eq!(clock.observe(false, 401_000), Some(400_000));
        assert_eq!(clock.deadline_ms(), Some(601_000));
        assert_eq!(clock.observe(true, 500_000), None);
        assert_eq!(clock.deadline_ms(), None);
        assert_eq!(clock.observe(false, 900_000), Some(0));
        assert_eq!(clock.deadline_ms(), Some(1_500_000));
    }

    #[test]
    fn an_unpaired_badge_sleeps_deeply() {
        assert_eq!(mode(false, None), Rest::Deep);
        assert_eq!(mode(false, Some(0)), Rest::Deep);
    }

    #[test]
    fn a_link_off_the_slow_interval_is_asked_again() {
        for ms in [0, 15, 399, 601] {
            assert!(!is_slow(ms), "{ms}");
        }
        for ms in [400, REST_INTERVAL_MS, 600] {
            assert!(is_slow(ms), "{ms}");
        }
    }
}
