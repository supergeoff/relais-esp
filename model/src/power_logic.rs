//! Decisions of the battery display and of the sleep: the battery line, what blocks a sleep, the
//! idle delay, the wake pins to arm and the button that woke the board.
//!
//! This file uses `core` only, so `cargo test` in `model/` runs its tests on the Mac.

use crate::button::Key;

/// Looks in a row for which a wake pin must rest before it is armed.
pub const REST_STEPS: u32 = 6;
/// Timer wake of a sleep that no pin can end: short, so that the buttons come back soon.
pub const TIMER_WAKE_MS: u64 = 60_000;

/// How long each wake pin has rested: touch, BOOT, then PWR.
#[derive(Default)]
pub struct Rest {
    streaks: [u32; 3],
}

impl Rest {
    /// One look at the pins. Tells whether all of them have rested long enough to sleep.
    pub fn step(&mut self, at_rest: [bool; 3]) -> bool {
        for (streak, rests) in self.streaks.iter_mut().zip(at_rest) {
            *streak = if rests { streak.saturating_add(1) } else { 0 };
        }
        self.armed() == [true; 3]
    }

    /// The pins to arm. One that is still active would end the sleep at once.
    pub fn armed(&self) -> [bool; 3] {
        self.streaks.map(|streak| streak >= REST_STEPS)
    }
}

/// The timer to arm beside the pins: only without any of them, since a badge never sleeps without
/// a way to wake.
pub fn timer_wake_ms(armed: [bool; 3]) -> Option<u64> {
    (armed == [false; 3]).then_some(TIMER_WAKE_MS)
}

/// What started the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reset {
    DeepSleep,
    Software,
    Other,
}

/// The button that woke the badge. `boot` and `pwr` tell whether these pins ended the deep sleep;
/// `pressed` that the program restarted for a press of PWR, made while it was going to sleep.
pub fn wake_key(reset: Reset, pressed: bool, boot: bool, pwr: bool) -> Option<Key> {
    match reset {
        Reset::DeepSleep if pwr => Some(Key::Pwr),
        Reset::DeepSleep if boot => Some(Key::Boot),
        Reset::Software if pressed => Some(Key::Pwr),
        _ => None,
    }
}

/// Longest hold of the sleep, from the boot, for the first reading of the gauge.
pub const GAUGE_WAIT_MS: u64 = 120_000;

/// Whether the sleep waits for the first reading of the gauge, since the board may be on USB.
/// Past the delay, the board counts as on its battery.
pub fn awaits_gauge(read: bool, since_boot_ms: u64) -> bool {
    !read && since_boot_ms < GAUGE_WAIT_MS
}

/// An activity that keeps the board awake.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocker {
    Update,
    SelfTest,
    Connecting,
}

/// Which activities run now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Activity {
    pub update: bool,
    pub self_test: bool,
    pub connecting: bool,
}

/// The first running activity, in the order of the fields.
pub fn blocker(activity: Activity) -> Option<Blocker> {
    [
        (activity.update, Blocker::Update),
        (activity.self_test, Blocker::SelfTest),
        (activity.connecting, Blocker::Connecting),
    ]
    .into_iter()
    .find_map(|(running, blocker)| running.then_some(blocker))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sleep_arms_the_pins_that_rested() {
        let mut rest = Rest::default();
        for _ in 1..REST_STEPS {
            assert!(!rest.step([true, true, true]));
        }
        assert!(rest.step([true, true, true]));
        assert_eq!(rest.armed(), [true, true, true]);
        assert_eq!(timer_wake_ms(rest.armed()), None);
    }

    #[test]
    fn a_pin_that_does_not_rest_is_not_armed() {
        let mut rest = Rest::default();
        // Touch pulses, BOOT is stuck, PWR rests.
        for step in 0..500 {
            assert!(!rest.step([step % 3 != 0, false, true]));
        }
        assert_eq!(rest.armed(), [false, false, true]);
        assert_eq!(timer_wake_ms(rest.armed()), None);
    }

    #[test]
    fn a_timer_wakes_a_sleep_without_any_pin() {
        let mut rest = Rest::default();
        rest.step([false, false, false]);
        assert_eq!(timer_wake_ms(rest.armed()), Some(TIMER_WAKE_MS));
    }

    #[test]
    fn only_a_sleep_or_a_press_at_shutdown_names_a_key() {
        use Reset::{DeepSleep, Other, Software};
        assert_eq!(wake_key(DeepSleep, false, false, true), Some(Key::Pwr));
        assert_eq!(wake_key(DeepSleep, false, true, false), Some(Key::Boot));
        assert_eq!(wake_key(DeepSleep, false, true, true), Some(Key::Pwr));
        // Touch.
        assert_eq!(wake_key(DeepSleep, false, false, false), None);
        assert_eq!(wake_key(Software, true, false, false), Some(Key::Pwr));
        // An update or a panic.
        assert_eq!(wake_key(Software, false, false, true), None);
        // A power-on: its RTC memory holds anything.
        assert_eq!(wake_key(Other, true, true, true), None);
    }

    #[test]
    fn the_sleep_waits_two_minutes_for_the_first_reading() {
        assert!(awaits_gauge(false, 0));
        assert!(awaits_gauge(false, 119_999));
        assert!(!awaits_gauge(false, 120_000));
        assert!(!awaits_gauge(true, 0));
    }

    #[test]
    fn nothing_blocks_when_idle() {
        assert_eq!(blocker(Activity::default()), None);
    }

    #[test]
    fn first_blocker_wins() {
        let all = Activity {
            update: true,
            self_test: true,
            connecting: true,
        };
        assert_eq!(blocker(all), Some(Blocker::Update));
        let later = Activity {
            connecting: true,
            ..Activity::default()
        };
        assert_eq!(blocker(later), Some(Blocker::Connecting));
    }
}
