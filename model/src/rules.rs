//! Acceptance rules that the firmware and the web simulator share: which commands the network
//! takes, and which activities keep the board awake.

use crate::{
    badge::network::{Command, UpdateStatus, Work},
    net_state::Status,
    networks::Auth,
    power_logic,
    release::Version,
};

/// The work that a command stands for, if it keeps the board awake.
pub fn work_of(command: &Command) -> Option<Work> {
    match command {
        // « Oublier » counts as a join: a sleep that dropped it would leave the network saved.
        Command::Connect(..) | Command::Rejoin | Command::Forget => Some(Work::Join),
        Command::CheckUpdate | Command::Install => Some(Work::Update),
        Command::Scan => None,
    }
}

/// False for a connect request whose security mode cannot be joined. Scans and forgets always pass.
fn joinable(command: &Command) -> bool {
    match command {
        Command::Connect(_, auth) => !matches!(auth, Auth::Wpa3 | Auth::Unsupported),
        Command::Scan
        | Command::Rejoin
        | Command::Forget
        | Command::CheckUpdate
        | Command::Install => true,
    }
}

/// False for an update command while the network time is not known, since the certificate dates
/// depend on it. `Ready` is the status in which the link is up and the time is known.
fn time_ok_for(command: &Command, status: Status) -> bool {
    match command {
        Command::CheckUpdate | Command::Install => status == Status::Ready,
        Command::Scan | Command::Connect(_, _) | Command::Rejoin | Command::Forget => true,
    }
}

/// Whether the network takes `command`: the radio runs, no command is queued or running, no
/// attempt is in progress, the security mode can be joined, and an update command has the time.
pub fn command_accepted(running: bool, busy: bool, status: Status, command: &Command) -> bool {
    running
        && joinable(command)
        && !busy
        && status != Status::Connecting
        && time_ok_for(command, status)
}

/// The status that `command_accepted` judges by: an automatic join does not refuse a typed one,
/// which replaces it.
pub fn judged_status(status: Status, automatic_join: bool, command: &Command) -> Status {
    if automatic_join && matches!(command, Command::Connect(..)) {
        Status::Unconfigured
    } else {
        status
    }
}

/// What the board does now, as far as sleeping is concerned.
pub struct SleepInputs {
    pub update: UpdateStatus,
    pub work: Option<Work>,
    pub self_test: bool,
}

/// The activities that run now.
pub fn activity(inputs: SleepInputs) -> power_logic::Activity {
    power_logic::Activity {
        update: inputs.work == Some(Work::Update)
            || matches!(
                inputs.update,
                UpdateStatus::Checking
                    | UpdateStatus::Downloading(_)
                    | UpdateStatus::Verifying
                    | UpdateStatus::Restarting
            ),
        self_test: inputs.self_test,
        connecting: inputs.work == Some(Work::Join),
    }
}

/// Whether a check offers `latest`: it is newer than the running version, and it is not the
/// release that the bootloader rolled back.
pub fn update_offered(latest: Version, running: Version, rejected: Option<Version>) -> bool {
    latest > running && rejected != Some(latest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        badge::network::{Command, UpdateStatus, Work},
        credentials::Credentials,
        net_state::{Failure, Status},
        networks::Auth,
        power_logic::Blocker,
        release::Version,
    };

    fn connect(auth: Auth) -> Command {
        Command::Connect(Credentials::new(b"home", b"password1").unwrap(), auth)
    }

    fn all_commands() -> [Command; 5] {
        [
            Command::Scan,
            connect(Auth::Wpa2),
            Command::Forget,
            Command::CheckUpdate,
            Command::Install,
        ]
    }

    fn inputs() -> SleepInputs {
        SleepInputs {
            update: UpdateStatus::Idle,
            work: None,
            self_test: false,
        }
    }

    #[test]
    fn work_of_maps_each_command() {
        assert_eq!(work_of(&connect(Auth::Wpa2)), Some(Work::Join));
        assert_eq!(work_of(&Command::Forget), Some(Work::Join));
        assert_eq!(work_of(&Command::CheckUpdate), Some(Work::Update));
        assert_eq!(work_of(&Command::Install), Some(Work::Update));
        assert_eq!(work_of(&Command::Scan), None);
    }

    #[test]
    fn busy_or_connecting_refuses_a_command() {
        for command in all_commands() {
            assert!(!command_accepted(true, true, Status::Ready, &command));
            assert!(!command_accepted(true, false, Status::Connecting, &command));
        }
        assert!(command_accepted(true, false, Status::Ready, &Command::Scan));
    }

    #[test]
    fn stopped_radio_refuses_a_command() {
        for command in all_commands() {
            assert!(!command_accepted(false, false, Status::Ready, &command));
        }
    }

    #[test]
    fn wpa3_connect_is_refused() {
        for auth in [Auth::Wpa3, Auth::Unsupported] {
            assert!(!command_accepted(
                true,
                false,
                Status::Ready,
                &connect(auth)
            ));
        }
        for auth in [Auth::Open, Auth::Wpa2, Auth::Wpa2Wpa3] {
            assert!(command_accepted(true, false, Status::Ready, &connect(auth)));
        }
    }

    #[test]
    fn update_needs_the_time() {
        let statuses = [
            Status::Unconfigured,
            Status::Fetching,
            Status::Failed(Failure::Radio),
        ];
        for command in [Command::CheckUpdate, Command::Install] {
            for status in statuses {
                assert!(!command_accepted(true, false, status, &command));
            }
            assert!(command_accepted(true, false, Status::Ready, &command));
        }
    }

    #[test]
    fn scan_and_forget_need_no_time() {
        for command in [Command::Scan, Command::Forget, connect(Auth::Open)] {
            for status in [
                Status::Unconfigured,
                Status::Fetching,
                Status::Failed(Failure::Radio),
                Status::Ready,
            ] {
                assert!(command_accepted(true, false, status, &command));
            }
        }
    }

    #[test]
    fn forget_blocks_sleep_as_a_join() {
        let work = work_of(&Command::Forget);
        let blocker = crate::power_logic::blocker(activity(SleepInputs { work, ..inputs() }));
        assert_eq!(blocker, Some(Blocker::Connecting));
    }

    #[test]
    fn available_update_does_not_block_sleep() {
        let update = UpdateStatus::Available(Version::parse(b"0.9.0").unwrap());
        assert_eq!(
            crate::power_logic::blocker(activity(SleepInputs { update, ..inputs() })),
            None
        );
        assert_eq!(crate::power_logic::blocker(activity(inputs())), None);
    }

    #[test]
    fn each_running_update_step_blocks_sleep() {
        for update in [
            UpdateStatus::Checking,
            UpdateStatus::Downloading(1),
            UpdateStatus::Verifying,
            UpdateStatus::Restarting,
        ] {
            assert_eq!(
                crate::power_logic::blocker(activity(SleepInputs { update, ..inputs() })),
                Some(Blocker::Update)
            );
        }
        let work = Some(Work::Update);
        assert_eq!(
            crate::power_logic::blocker(activity(SleepInputs { work, ..inputs() })),
            Some(Blocker::Update)
        );
    }

    fn version(minor: u16) -> Version {
        Version {
            major: 0,
            minor,
            patch: 0,
        }
    }

    #[test]
    fn a_newer_release_is_offered_unless_it_was_rolled_back() {
        let running = version(6);
        assert!(update_offered(version(7), running, None));
        assert!(update_offered(version(7), running, Some(version(5))));
        assert!(!update_offered(version(7), running, Some(version(7))));
        assert!(!update_offered(version(6), running, None));
        assert!(!update_offered(version(5), running, None));
    }

    #[test]
    fn an_automatic_join_lets_a_typed_one_through() {
        let joins = |automatic, command: &Command| {
            let status = judged_status(Status::Connecting, automatic, command);
            command_accepted(true, false, status, command)
        };
        assert!(joins(true, &connect(Auth::Wpa2)));
        assert!(!joins(false, &connect(Auth::Wpa2)));
        assert!(!joins(true, &Command::Scan));
    }
}
