//! Decisions of the battery display and of the sleep: the battery line, what blocks a sleep, the
//! idle delay, the wake pins to arm and the button that woke the board.
//!
//! This file uses `core` only, so `cargo test` in `model/` runs its tests on the Mac.

use crate::board::Key;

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

/// Milliseconds without activity after which the board sleeps on battery.
pub const IDLE_MS: u64 = 120_000;

/// Longest hold of the sleep, from the boot, for the first reading of the gauge.
pub const GAUGE_WAIT_MS: u64 = 120_000;

/// Whether the sleep waits for the first reading of the gauge, since the board may be on USB.
/// Past the delay, the board counts as on its battery.
pub fn awaits_gauge(read: bool, since_boot_ms: u64) -> bool {
    !read && since_boot_ms < GAUGE_WAIT_MS
}

/// What the battery gauge tells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Battery {
    /// The last read failed.
    Unknown,
    /// No battery is connected.
    Absent,
    Present {
        percent: u8,
        charging: bool,
    },
}

impl Battery {
    /// The state that the gauge reports: `percent` is `None` when no battery is connected.
    pub fn from_gauge(percent: Option<u8>, charging: bool) -> Self {
        match percent {
            Some(percent) => Self::Present { percent, charging },
            None => Self::Absent,
        }
    }
}

/// Whether the board runs on its battery: one is connected and USB is absent.
pub fn runs_on_battery(battery_present: bool, usb_present: bool) -> bool {
    battery_present && !usb_present
}

/// Longest battery line, in bytes.
const LINE_BYTES: usize = 32;

/// The battery line of the screen, built in a fixed buffer because the module has no allocator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatteryText {
    bytes: [u8; LINE_BYTES],
    len: usize,
}

impl BatteryText {
    fn from_str(text: &str) -> Self {
        let mut line = Self {
            bytes: [0; LINE_BYTES],
            len: 0,
        };
        line.push_str(text);
        line
    }

    /// Appends `text`. A text that does not fit is left out, so the line holds whole texts.
    fn push_str(&mut self, text: &str) {
        let end = self.len + text.len();
        if end <= LINE_BYTES {
            self.bytes[self.len..end].copy_from_slice(text.as_bytes());
            self.len = end;
        }
    }

    /// Appends `number` in decimal.
    fn push_number(&mut self, mut number: u8) {
        let mut digits = [0u8; 3];
        let mut at = digits.len();
        loop {
            at -= 1;
            digits[at] = b'0' + number % 10;
            number /= 10;
            if number == 0 {
                break;
            }
        }
        let end = self.len + digits.len() - at;
        if end <= LINE_BYTES {
            self.bytes[self.len..end].copy_from_slice(&digits[at..]);
            self.len = end;
        }
    }

    /// The text of the line. Only whole UTF-8 texts are pushed, so the bytes are UTF-8.
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or_default()
    }
}

/// Text of the battery line.
pub fn battery_text(battery: Battery) -> BatteryText {
    match battery {
        Battery::Unknown => BatteryText::from_str("Batterie inconnue"),
        Battery::Absent => BatteryText::from_str("Sans batterie"),
        Battery::Present { percent, charging } => {
            let mut line = BatteryText::from_str("Batterie ");
            line.push_number(percent);
            line.push_str(" %");
            if charging {
                line.push_str(", en charge");
            }
            line
        }
    }
}

/// An activity that keeps the board awake.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocker {
    Update,
    SelfTest,
    Recording,
    Playback,
    Soak,
    Connecting,
}

impl Blocker {
    /// Text that tells the user why the board does not sleep.
    pub fn text(self) -> &'static str {
        match self {
            Self::Update => "Mise à jour en cours",
            Self::SelfTest => "Autotest en cours",
            Self::Recording => "Enregistrement en cours",
            Self::Playback => "Lecture en cours",
            Self::Soak => "Essai en cours",
            Self::Connecting => "Connexion Wi-Fi en cours",
        }
    }
}

/// Which activities run now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Activity {
    pub update: bool,
    pub self_test: bool,
    pub recording: bool,
    pub playback: bool,
    pub soak: bool,
    pub connecting: bool,
}

/// The first running activity, in the order of the fields.
pub fn blocker(activity: Activity) -> Option<Blocker> {
    [
        (activity.update, Blocker::Update),
        (activity.self_test, Blocker::SelfTest),
        (activity.recording, Blocker::Recording),
        (activity.playback, Blocker::Playback),
        (activity.soak, Blocker::Soak),
        (activity.connecting, Blocker::Connecting),
    ]
    .into_iter()
    .find_map(|(running, blocker)| running.then_some(blocker))
}

/// Counts the idle time that leads to an automatic sleep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IdleTimer {
    since_ms: Option<u64>,
}

impl IdleTimer {
    pub const fn new() -> Self {
        Self { since_ms: None }
    }

    /// Tells whether `IDLE_MS` have passed since the last call where `active` or `blocked` was
    /// true, or where the board was not on battery. The first call starts the delay.
    pub fn step(&mut self, now_ms: u64, active: bool, blocked: bool, on_battery: bool) -> bool {
        let since = match self.since_ms {
            Some(since) if !(active || blocked || !on_battery) => since,
            _ => now_ms,
        };
        self.since_ms = Some(since);
        now_ms.saturating_sub(since) >= IDLE_MS
    }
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
    fn battery_texts() {
        let text = |percent, charging| battery_text(Battery::Present { percent, charging });
        assert_eq!(text(87, false).as_str(), "Batterie 87 %");
        assert_eq!(text(100, true).as_str(), "Batterie 100 %, en charge");
        assert_eq!(text(0, false).as_str(), "Batterie 0 %");
        assert_eq!(battery_text(Battery::Absent).as_str(), "Sans batterie");
    }

    #[test]
    fn the_sleep_waits_two_minutes_for_the_first_reading() {
        assert!(awaits_gauge(false, 0));
        assert!(awaits_gauge(false, 119_999));
        assert!(!awaits_gauge(false, 120_000));
        assert!(!awaits_gauge(true, 0));
    }

    #[test]
    fn gauge_states() {
        assert_eq!(
            Battery::from_gauge(Some(40), true),
            Battery::Present {
                percent: 40,
                charging: true
            }
        );
        assert_eq!(Battery::from_gauge(None, true), Battery::Absent);
    }

    #[test]
    fn battery_power_needs_a_battery_and_no_usb() {
        assert!(runs_on_battery(true, false));
        assert!(!runs_on_battery(true, true));
        assert!(!runs_on_battery(false, false));
        assert!(!runs_on_battery(false, true));
    }

    #[test]
    fn unknown_battery_text() {
        assert_eq!(battery_text(Battery::Unknown).as_str(), "Batterie inconnue");
    }

    #[test]
    fn each_blocker_has_its_text() {
        let texts = [
            (Blocker::Update, "Mise à jour en cours"),
            (Blocker::SelfTest, "Autotest en cours"),
            (Blocker::Recording, "Enregistrement en cours"),
            (Blocker::Playback, "Lecture en cours"),
            (Blocker::Soak, "Essai en cours"),
            (Blocker::Connecting, "Connexion Wi-Fi en cours"),
        ];
        for (blocker, text) in texts {
            assert_eq!(blocker.text(), text);
        }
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
            recording: true,
            playback: true,
            soak: true,
            connecting: true,
        };
        assert_eq!(blocker(all), Some(Blocker::Update));
        let later = Activity {
            playback: true,
            connecting: true,
            ..Activity::default()
        };
        assert_eq!(blocker(later), Some(Blocker::Playback));
    }

    #[test]
    fn sleeps_after_two_minutes() {
        let mut timer = IdleTimer::new();
        assert!(!timer.step(1_000, false, false, true));
        assert!(!timer.step(1_000 + 119_999, false, false, true));
        assert!(timer.step(1_000 + 120_000, false, false, true));
    }

    #[test]
    fn activity_restarts_the_delay() {
        let mut timer = IdleTimer::new();
        assert!(!timer.step(0, false, false, true));
        assert!(!timer.step(100_000, true, false, true));
        assert!(!timer.step(219_999, false, false, true));
        assert!(timer.step(220_000, false, false, true));
    }

    #[test]
    fn end_of_blocker_restarts_the_delay() {
        let mut timer = IdleTimer::new();
        assert!(!timer.step(0, false, false, true));
        assert!(!timer.step(500_000, false, true, true));
        assert!(!timer.step(500_001, false, false, true));
        assert!(!timer.step(619_999, false, false, true));
        assert!(timer.step(620_000, false, false, true));
    }

    #[test]
    fn usb_restarts_the_delay() {
        let mut timer = IdleTimer::new();
        assert!(!timer.step(0, false, false, false));
        assert!(!timer.step(1_000_000, false, false, false));
        // Unplugging after a long idle time does not sleep at once.
        assert!(!timer.step(1_000_001, false, false, true));
        assert!(!timer.step(1_119_999, false, false, true));
        assert!(timer.step(1_120_000, false, false, true));
    }
}
