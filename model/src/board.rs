//! Types that the screens and the hardware layers exchange.

pub use crate::badge::network::{BootInfo, Command, UpdateStatus, Work};
use crate::{
    ble_logic::BleStatus,
    mic,
    net_state::Status,
    networks::{MAX_NETWORKS, Network},
    power_logic::{Battery, Blocker},
    release::Version,
    soak_logic::{Refusal, Soak},
};

/// What the storage looks like to the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageState {
    /// The control task has not checked the storage yet.
    Pending,
    /// The storage is missing, or its filesystem could not be used. It stays so until the next boot.
    Unavailable,
    /// The filesystem is mounted. `used_kib` and `free_kib` describe the partition, and `clip` tells
    /// whether a clip is saved and can be replayed.
    Ready {
        used_kib: u32,
        free_kib: u32,
        clip: bool,
    },
}

/// Why a "Relire" did not play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayNotice {
    None,
    /// The saved clip is missing, or fails a check.
    Unreadable,
    /// The filesystem could not be read.
    Unavailable,
}

/// A button of the board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Boot,
    Pwr,
}

/// One reading of the tilt sensor.
pub struct TiltSample {
    pub accel_g: [f32; 2],
    pub bias_g: [f32; 2],
}

/// What the screens ask of the hardware, and what they read back. The firmware implements it over
/// its tasks, and the web page over a simulation. Every method takes `&self`, since the state it
/// reaches is shared with other tasks.
pub trait Board {
    /// Sends a command to the network task. `false` means it was refused and nothing changed.
    fn request(&self, command: Command) -> bool;
    fn network_status(&self) -> Status;
    /// Takes the networks of a finished scan, written to the front of `out`, once per scan.
    fn take_scan(&self, out: &mut [Network; MAX_NETWORKS]) -> Option<usize>;
    /// The release that is newer than the running firmware, if one is known.
    fn available(&self) -> Option<Version>;
    /// The network time, in seconds since the Unix epoch, once known.
    fn now_unix(&self) -> Option<u64>;
    fn update_status(&self) -> UpdateStatus;
    fn boot_info(&self) -> BootInfo;
    /// The running image waits for its self-test.
    fn awaiting_verdict(&self) -> bool;
    /// Plays the test tone of `level`.
    fn play(&self, level: u8);
    /// Applies a volume level to the audio output.
    fn set_volume(&self, level: u8);
    /// Starts a take. `false` when the microphone is busy or absent.
    fn mic_press(&self) -> bool;
    /// Ends a take: `released` when the finger lifted on the button, else the take is cancelled.
    fn mic_end(&self, released: bool);
    fn mic_state(&self) -> Option<mic::State>;
    fn storage(&self) -> StorageState;
    /// The notice of a refused replay, once after it arrived.
    fn take_replay_notice(&self) -> ReplayNotice;
    fn replay_pending(&self) -> bool;
    fn request_replay(&self);
    /// The last battery reading, once after each change.
    fn take_battery_change(&self) -> Option<Battery>;
    fn on_battery(&self) -> bool;
    /// The activity that forbids a sleep now, if any.
    fn sleep_blocker(&self) -> Option<Blocker>;
    /// Asks for a sleep. `automatic` marks the request of the idle delay, whose late refusal stays
    /// silent.
    fn request_sleep(&self, automatic: bool) -> Result<(), Blocker>;
    fn sleep_requested(&self) -> bool;
    /// Called once per turn: `Ok` to sleep now, `Err` when an activity cancelled a request of the
    /// user, `None` when nothing is to be done.
    fn confirm_sleep(&self) -> Option<Result<(), Blocker>>;
    fn soak_start(&self) -> Result<(), Refusal>;
    fn soak_stop(&self);
    fn soak_clear(&self);
    fn soak_active(&self) -> bool;
    /// The current test, or the last finished one, with the present time in milliseconds.
    fn soak(&self) -> Option<(Soak, u64)>;
    fn ble_status(&self) -> BleStatus;
}
