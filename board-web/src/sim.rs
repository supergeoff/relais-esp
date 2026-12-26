//! The simulated network and update of the badge page. They run on timelines driven by `advance`,
//! and need no browser, so the tests below run on the Mac.
//!
//! The state machines move only through `advance(now_ms)`. Each step of a chain is dated from the
//! end of the previous one, so one late call finishes everything that came due.

use std::{cell::RefCell, rc::Rc};

use board_model::{
    badge::network::{BootInfo, Command, Radio, UpdateStatus},
    net_state::{Effect, Event, Kind, Phase, Status},
    networks::{Auth, MAX_NETWORKS, Network},
    ota_logic::UpdateFailure,
    release::Version,
    rules,
};

/// Password that the simulated protected networks accept.
pub const PASSWORD: &str = "demo1234";

const SCAN_MS: u64 = 500;
const CONNECT_MS: u64 = 1_000;
const TIME_MS: u64 = 700;
const CHECK_MS: u64 = 1_000;
const DOWNLOAD_MS: u64 = 10_000;
const VERIFY_MS: u64 = 500;
const RESTART_MS: u64 = 1_000;
/// A failing download stops half way.
const FAIL_AT_MS: u64 = DOWNLOAD_MS / 2;

const START: Version = Version {
    major: 1,
    minor: 0,
    patch: 0,
};
const NEXT: Version = Version {
    major: 1,
    minor: 1,
    patch: 0,
};

/// The fictitious networks: name, signal in dBm, security, channel. The channel only serves the
/// comparison with the emulator, which takes it on its command line.
const NETWORKS: [(&str, i8, Auth, u8); 3] = [
    ("demo", -50, Auth::Open, 6),
    ("Voisin", -70, Auth::Wpa2, 1),
    ("Bureau", -75, Auth::Wpa3, 11),
];

/// What the board keeps across a restart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    /// The name of the joined network. The password is never kept.
    pub network: Option<String>,
    pub version: Version,
    pub slot: u8,
    pub rolled_back: bool,
    pub rejected: Option<Version>,
}

impl Default for Saved {
    fn default() -> Saved {
        Saved {
            network: None,
            version: START,
            slot: 0,
            rolled_back: false,
            rejected: None,
        }
    }
}

/// How the simulated update behaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scenario {
    UpToDate,
    NewVersion,
    DownloadFails,
    RolledBack,
}

/// A network step that takes time.
enum Job {
    Scan,
    /// `password` is `None` for the saved network, which was accepted once.
    Connect {
        ssid: Vec<u8>,
        password: Option<Vec<u8>>,
    },
    Time,
    Check,
}

struct Install {
    start_ms: u64,
    fails: bool,
    rolls_back: bool,
    applied: bool,
}

struct Sim {
    saved: Saved,
    booted: BootInfo,
    now_ms: u64,
    phase: Phase,
    job: Option<(u64, Job)>,
    joining: Option<String>,
    /// The typed network and password of a join in progress, dropped as it starts.
    typed: Option<(Vec<u8>, Vec<u8>)>,
    /// When the failed join of a saved network is tried again.
    retry: Option<u64>,
    /// The automatic update check ran once in this boot.
    auto_checked: bool,
    scanned: Option<Vec<Network>>,
    scenario: Scenario,
    status: UpdateStatus,
    available: Option<Version>,
    install: Option<Install>,
}

impl Sim {
    fn new(saved: Saved, now_ms: u64) -> Sim {
        let booted = BootInfo {
            version: saved.version,
            slot: saved.slot,
            rolled_back: saved.rolled_back,
            rejected: saved.rejected,
        };
        let mut sim = Sim {
            booted,
            now_ms,
            phase: Phase::Unconfigured,
            job: None,
            joining: None,
            typed: None,
            retry: None,
            auto_checked: false,
            scanned: None,
            scenario: Scenario::UpToDate,
            status: UpdateStatus::Idle,
            available: None,
            install: None,
            saved,
        };
        let saved = sim.saved.network.is_some();
        sim.fire(Event::Boot { saved }, now_ms);
        sim
    }

    /// Moves the network state machine and runs the effect it asks for.
    fn fire(&mut self, event: Event, at: u64) {
        let (phase, effect) = self.phase.next(event);
        // As in the firmware, only a change of phase drops the pending retry.
        if phase != self.phase {
            self.retry = None;
        }
        self.phase = phase;
        if let Some(effect) = effect {
            self.run_effect(effect, at);
        }
    }

    fn run_effect(&mut self, effect: Effect, at: u64) {
        match effect {
            Effect::Scan => self.job = Some((at + SCAN_MS, Job::Scan)),
            Effect::FetchTime => self.job = Some((at + TIME_MS, Job::Time)),
            Effect::Save => {
                self.saved.network = self.joining.take();
                self.fire(Event::Saved, at);
            }
            Effect::Erase => {
                self.saved.network = None;
                self.fire(Event::Erased, at);
            }
            Effect::Connect { screen } => self.start_attempt(screen, at),
            Effect::RetryIn(seconds) => self.retry = Some(at + u64::from(seconds) * 1_000),
            // The hourly refresh never comes within a session of the page.
            Effect::Disconnect | Effect::RefreshIn(_) => {}
        }
    }

    /// Schedules an attempt: the typed network with its password, or the saved one without.
    fn start_attempt(&mut self, screen: bool, at: u64) {
        let (ssid, password) = match self.typed.take() {
            Some((ssid, password)) if screen => (ssid, Some(password)),
            _ => match self.saved.network.clone() {
                Some(name) => (name.into_bytes(), None),
                None => return,
            },
        };
        self.job = Some((at + CONNECT_MS, Job::Connect { ssid, password }));
    }

    fn busy(&self) -> bool {
        self.job.is_some() || self.install.is_some()
    }

    fn request(&mut self, command: Command) -> bool {
        // A typed join takes the place of the automatic one, whose job it drops.
        let automatic = self.phase.automatic_join();
        let replaces = automatic && matches!(command, Command::Connect(..));
        let status = rules::judged_status(self.phase.status(), automatic, &command);
        if !rules::command_accepted(true, self.busy() && !replaces, status, &command) {
            return false;
        }
        match command {
            Command::Scan => self.fire(Event::Command(Kind::Scan), self.now_ms),
            Command::Connect(credentials, _) => self.start_join(&credentials),
            Command::Rejoin => {
                let event = self.phase.rejoin_event(self.saved.network.is_some());
                self.fire(event, self.now_ms);
            }
            Command::Forget => {
                self.fire(Event::Command(Kind::Forget), self.now_ms);
            }
            Command::CheckUpdate => {
                self.status = UpdateStatus::Checking;
                self.job = Some((self.now_ms + CHECK_MS, Job::Check));
            }
            Command::Install => return self.start_install(),
        }
        true
    }

    fn start_join(&mut self, credentials: &board_model::credentials::Credentials) {
        let ssid = credentials.ssid().to_vec();
        self.joining = Some(String::from_utf8_lossy(&ssid).into_owned());
        self.typed = Some((ssid, credentials.password().to_vec()));
        self.fire(Event::Command(Kind::Connect), self.now_ms);
    }

    /// « Annuler »: the typed join stops, and the saved network is joined again.
    fn cancel_join(&mut self) {
        if let Some((_, Job::Connect { password, .. })) = &self.job
            && password.is_some()
        {
            self.job = None;
            self.joining = None;
            self.fire(Event::Cancelled, self.now_ms);
        }
    }

    fn start_install(&mut self) -> bool {
        if self.available.is_none() {
            return false;
        }
        self.install = Some(Install {
            start_ms: self.now_ms,
            fails: self.scenario == Scenario::DownloadFails,
            rolls_back: self.scenario == Scenario::RolledBack,
            applied: false,
        });
        self.status = UpdateStatus::Downloading(0);
        true
    }

    fn advance(&mut self, now_ms: u64) {
        self.now_ms = self.now_ms.max(now_ms);
        while let Some((at, is_retry)) = self.next_due() {
            if is_retry {
                self.retry = None;
                self.fire(Event::Timer, at);
            } else if let Some((_, job)) = self.job.take() {
                self.finish(job, at);
            }
        }
        self.run_install();
    }

    /// The earliest step that is due now, and whether it is the retry. The retry waits for a
    /// running job, so that it never overwrites it.
    fn next_due(&self) -> Option<(u64, bool)> {
        let job = self.job.as_ref().map(|(at, _)| (*at, false));
        let retry = self
            .retry
            .filter(|_| self.job.is_none())
            .map(|at| (at, true));
        [job, retry]
            .into_iter()
            .flatten()
            .filter(|(at, _)| *at <= self.now_ms)
            .min_by_key(|(at, _)| *at)
    }

    fn finish(&mut self, job: Job, at: u64) {
        match job {
            Job::Scan => self.scanned = Some(listed_networks()),
            Job::Connect { ssid, password } => {
                let event = join_outcome(&ssid, password.as_deref());
                self.fire(event, at);
            }
            Job::Time => {
                self.fire(Event::TimeOk, at);
                self.start_auto_check(at);
            }
            Job::Check => self.finish_check(),
        }
    }

    /// Once the time is known, the board looks for an update by itself, once per boot.
    fn start_auto_check(&mut self, at: u64) {
        if self.phase == Phase::Ready && !self.auto_checked {
            self.auto_checked = true;
            self.status = UpdateStatus::Checking;
            self.job = Some((at + CHECK_MS, Job::Check));
        }
    }

    fn finish_check(&mut self) {
        let latest = match self.scenario {
            Scenario::UpToDate => self.booted.version,
            _ => NEXT,
        };
        let offered = rules::update_offered(latest, self.booted.version, self.booted.rejected);
        self.available = offered.then_some(latest);
        self.status = if self.booted.rejected == Some(latest) {
            UpdateStatus::Rejected(latest)
        } else if offered {
            UpdateStatus::Available(latest)
        } else {
            UpdateStatus::UpToDate
        };
    }

    /// The install is a function of the time since its start, so a long gap lands in the right stage.
    fn run_install(&mut self) {
        let Some(install) = self.install.as_mut() else {
            return;
        };
        let elapsed = self.now_ms.saturating_sub(install.start_ms);
        if install.fails && elapsed >= FAIL_AT_MS {
            self.status = UpdateStatus::Failed(UpdateFailure::Network);
            self.install = None;
            return;
        }
        self.status = install_status(elapsed);
        if elapsed >= DOWNLOAD_MS + VERIFY_MS && !install.applied {
            install.applied = true;
            let rolls_back = install.rolls_back;
            self.apply_install(rolls_back);
        }
    }

    fn apply_install(&mut self, rolls_back: bool) {
        if rolls_back {
            self.saved.rolled_back = true;
            self.saved.rejected = Some(NEXT);
        } else {
            self.saved.version = NEXT;
            self.saved.slot = 1 - self.saved.slot;
            self.saved.rolled_back = false;
            self.saved.rejected = None;
        }
    }

    fn restart_due(&self) -> bool {
        self.install.as_ref().is_some_and(|install| {
            self.now_ms.saturating_sub(install.start_ms) >= DOWNLOAD_MS + VERIFY_MS + RESTART_MS
        })
    }
}

fn listed_networks() -> Vec<Network> {
    NETWORKS
        .iter()
        .filter_map(|(name, rssi, auth, _)| Network::new(name.as_bytes(), *rssi, *auth))
        .collect()
}

/// What the access point answers to an attempt. The saved network, which has no password at
/// hand, was accepted once and is accepted again.
fn join_outcome(ssid: &[u8], password: Option<&[u8]>) -> Event {
    let Some((_, _, auth, _)) = NETWORKS.iter().find(|(name, ..)| name.as_bytes() == ssid) else {
        return Event::DhcpFailed;
    };
    match (auth, password) {
        (Auth::Open, _) | (_, None) => Event::IpUp,
        (_, Some(typed)) if typed == PASSWORD.as_bytes() => Event::IpUp,
        _ => Event::AuthFailed,
    }
}

fn install_status(elapsed: u64) -> UpdateStatus {
    if elapsed >= DOWNLOAD_MS + VERIFY_MS {
        UpdateStatus::Restarting
    } else if elapsed >= DOWNLOAD_MS {
        UpdateStatus::Verifying
    } else {
        // Reaches 100 a little before the end of the download.
        UpdateStatus::Downloading((elapsed * 100 / (DOWNLOAD_MS - 100)).min(100) as u8)
    }
}

/// The simulated board. A clone shares the state, so the badge and the page see the same board.
#[derive(Clone)]
pub struct SimBoard(Rc<RefCell<Sim>>);

impl SimBoard {
    /// A board that just started from `saved`. A saved network is joined again.
    pub fn new(saved: Saved, now_ms: u64) -> SimBoard {
        SimBoard(Rc::new(RefCell::new(Sim::new(saved, now_ms))))
    }

    /// Moves every timeline to `now_ms`.
    pub fn advance(&self, now_ms: u64) {
        self.0.borrow_mut().advance(now_ms);
    }

    pub fn saved(&self) -> Saved {
        self.0.borrow().saved.clone()
    }

    pub fn set_scenario(&self, scenario: Scenario) {
        self.0.borrow_mut().scenario = scenario;
    }

    /// The install ended in a restart, which the page performs by building a new board.
    pub fn restart_due(&self) -> bool {
        self.0.borrow().restart_due()
    }
}

/// The simulated board as the badge sees it. Its radio is always there, so on and off change
/// nothing.
pub struct SimRadio(pub SimBoard);

impl Radio for SimRadio {
    fn on(&self) {}

    fn off(&self) {}

    fn cancel(&self) {
        self.0.0.borrow_mut().cancel_join();
    }

    fn request(&self, command: Command) -> bool {
        self.0.0.borrow_mut().request(command)
    }

    fn status(&self) -> Status {
        self.0.0.borrow().phase.status()
    }

    fn take_scan(&self, out: &mut [Network; MAX_NETWORKS]) -> Option<usize> {
        let found = self.0.0.borrow_mut().scanned.take()?;
        out[..found.len()].copy_from_slice(&found);
        Some(found.len())
    }

    fn saved(&self) -> Option<Network> {
        let name = self.0.saved().network?;
        Network::new(name.as_bytes(), 0, Auth::Open)
    }

    fn update(&self) -> UpdateStatus {
        self.0.0.borrow().status
    }

    fn available(&self) -> Option<Version> {
        self.0.0.borrow().available
    }

    fn boot_info(&self) -> BootInfo {
        self.0.0.borrow().booted
    }

    fn awaiting_verdict(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use board_model::{
        badge::network::{Command, Radio, UpdateStatus},
        credentials::Credentials,
        net_state::{Failure, Status},
        networks::{Auth, MAX_NETWORKS, Network},
    };

    use super::*;

    /// The board behind the badge's radio, with what the page drives.
    fn board() -> SimRadio {
        SimRadio(SimBoard::new(Saved::default(), 0))
    }

    fn connect(board: &SimRadio, ssid: &[u8], password: &[u8], auth: Auth) -> bool {
        board.request(Command::Connect(
            Credentials::new(ssid, password).unwrap(),
            auth,
        ))
    }

    fn ready_on_demo(board: &SimRadio, at: u64) {
        assert!(connect(board, b"demo", b"", Auth::Open));
        // Joined, timed, and the automatic update check over.
        board.0.advance(at + 2_700);
        assert_eq!(board.status(), Status::Ready);
    }

    fn check_update(board: &SimRadio, scenario: Scenario, at: u64) {
        board.0.set_scenario(scenario);
        assert!(board.request(Command::CheckUpdate));
        board.0.advance(at + 1_000);
    }

    #[test]
    fn the_installed_version_is_the_version_of_the_firmware() {
        let manifest = include_str!("../../Cargo.toml");
        let text = manifest
            .lines()
            .find_map(|line| line.strip_prefix("version"))
            .and_then(|rest| rest.split('"').nth(1))
            .expect("the package version");
        assert_eq!(Version::parse(text.as_bytes()), Some(START));
    }

    #[test]
    fn scan_lists_three_networks() {
        let board = board();
        assert!(board.request(Command::Scan));
        board.0.advance(499);
        let mut out = [Network::new(b"x", 0, Auth::Open).unwrap(); MAX_NETWORKS];
        assert_eq!(board.take_scan(&mut out), None);
        board.0.advance(500);
        assert_eq!(board.take_scan(&mut out), Some(3));
        let names: Vec<&[u8]> = out[..3].iter().map(Network::ssid).collect();
        assert_eq!(names, [&b"demo"[..], b"Voisin", b"Bureau"]);
        assert_eq!(out[1].auth, Auth::Wpa2);
        assert_eq!(board.take_scan(&mut out), None);
    }

    #[test]
    fn open_network_gives_the_time() {
        let board = board();
        assert!(connect(&board, b"demo", b"", Auth::Open));
        assert_eq!(board.status(), Status::Connecting);
        board.0.advance(1_000);
        assert_eq!(board.status(), Status::Fetching);
        board.0.advance(1_699);
        board.0.advance(1_700);
        assert_eq!(board.status(), Status::Ready);
    }

    #[test]
    fn wrong_password_is_refused() {
        let board = board();
        assert!(connect(&board, b"Voisin", b"wrongpass1", Auth::Wpa2));
        board.0.advance(1_000);
        assert_eq!(board.status(), Status::Failed(Failure::Auth));
        assert_eq!(board.0.saved().network, None);
    }

    #[test]
    fn right_password_saves_only_the_name() {
        let board = board();
        assert!(connect(&board, b"Voisin", b"demo1234", Auth::Wpa2));
        board.0.advance(1_700);
        assert_eq!(board.status(), Status::Ready);
        let saved = board.0.saved();
        assert_eq!(saved.network.as_deref(), Some("Voisin"));
        assert!(!format!("{saved:?}").contains("demo1234"));
    }

    #[test]
    fn forget_clears_the_network() {
        let board = board();
        ready_on_demo(&board, 0);
        assert!(board.request(Command::Forget));
        assert_eq!(board.status(), Status::Unconfigured);
        assert_eq!(board.0.saved().network, None);
    }

    #[test]
    fn restart_keeps_network_and_version() {
        let board = board();
        ready_on_demo(&board, 0);
        let saved = board.0.saved();
        let again = SimRadio(SimBoard::new(saved.clone(), 0));
        assert_eq!(again.status(), Status::Connecting);
        again.0.advance(1_700);
        assert_eq!(again.status(), Status::Ready);
        assert_eq!(again.0.saved(), saved);
        assert_eq!(again.boot_info().version, START);
    }

    #[test]
    fn download_progresses_to_a_restart() {
        let board = board();
        ready_on_demo(&board, 0);
        check_update(&board, Scenario::NewVersion, 2_700);
        assert_eq!(board.update(), UpdateStatus::Available(NEXT));
        assert_eq!(board.available(), Some(NEXT));
        assert!(board.request(Command::Install));
        let start = 3_700;
        let mut last = 0;
        let mut seen_full = false;
        for at in (start..start + 11_500).step_by(100) {
            board.0.advance(at);
            if let UpdateStatus::Downloading(percent) = board.update() {
                assert!(percent >= last, "progress went back");
                last = percent;
                seen_full |= percent == 100;
            }
        }
        assert!(seen_full);
        assert!(!board.0.restart_due());
        board.0.advance(start + 11_500);
        assert_eq!(board.update(), UpdateStatus::Restarting);
        assert!(board.0.restart_due());
        let saved = board.0.saved();
        assert_eq!((saved.version, saved.slot), (NEXT, 1));
        assert!(!saved.rolled_back);
    }

    #[test]
    fn failed_download_keeps_the_version() {
        let board = board();
        ready_on_demo(&board, 0);
        check_update(&board, Scenario::DownloadFails, 2_700);
        assert!(board.request(Command::Install));
        board.0.advance(30_000);
        assert!(matches!(board.update(), UpdateStatus::Failed(_)));
        assert!(!board.0.restart_due());
        assert_eq!(board.0.saved().version, START);
        assert_eq!(board.0.saved().slot, 0);
    }

    #[test]
    fn rolled_back_install_is_rejected_next_time() {
        let board = board();
        ready_on_demo(&board, 0);
        check_update(&board, Scenario::RolledBack, 2_700);
        assert!(board.request(Command::Install));
        board.0.advance(3_700 + 11_500);
        assert!(board.0.restart_due());
        let saved = board.0.saved();
        assert!(saved.rolled_back);
        assert_eq!(saved.rejected, Some(NEXT));
        assert_eq!((saved.version, saved.slot), (START, 0));

        let again = SimRadio(SimBoard::new(saved, 0));
        again.0.advance(2_700);
        assert_eq!(again.status(), Status::Ready);
        check_update(&again, Scenario::RolledBack, 2_700);
        assert_eq!(again.update(), UpdateStatus::Rejected(NEXT));
    }

    #[test]
    fn long_gap_finishes_the_download() {
        let board = board();
        ready_on_demo(&board, 0);
        check_update(&board, Scenario::NewVersion, 2_700);
        assert!(board.request(Command::Install));
        board.0.advance(3_700 + 60_000);
        assert_eq!(board.update(), UpdateStatus::Restarting);
        assert!(board.0.restart_due());
    }

    #[test]
    fn a_check_that_offers_nothing_clears_available() {
        let board = board();
        ready_on_demo(&board, 0);
        check_update(&board, Scenario::NewVersion, 2_700);
        assert_eq!(board.available(), Some(NEXT));
        check_update(&board, Scenario::UpToDate, 3_700);
        assert_eq!(board.update(), UpdateStatus::UpToDate);
        assert_eq!(board.available(), None);
    }

    #[test]
    fn the_time_starts_an_automatic_check() {
        let board = board();
        board.0.set_scenario(Scenario::NewVersion);
        assert!(connect(&board, b"demo", b"", Auth::Open));
        board.0.advance(1_700);
        assert_eq!(board.update(), UpdateStatus::Checking);
        assert!(!board.request(Command::CheckUpdate));
        board.0.advance(2_699);
        assert_eq!(board.available(), None);
        board.0.advance(2_700);
        assert_eq!(board.update(), UpdateStatus::Available(NEXT));
        assert_eq!(board.available(), Some(NEXT));
    }

    #[test]
    fn a_failed_join_retries_the_saved_network() {
        let board = board();
        ready_on_demo(&board, 0);
        assert!(connect(&board, b"Voisin", b"wrongpass1", Auth::Wpa2));
        board.0.advance(3_700);
        assert_eq!(board.status(), Status::Failed(Failure::Auth));
        board.0.advance(3_700 + 29_999);
        assert_eq!(board.status(), Status::Failed(Failure::Auth));
        board.0.advance(3_700 + 30_000);
        assert_eq!(board.status(), Status::Connecting);
        board.0.advance(3_700 + 31_700);
        assert_eq!(board.status(), Status::Ready);
    }

    #[test]
    fn a_scan_keeps_the_retry() {
        let board = board();
        ready_on_demo(&board, 0);
        assert!(connect(&board, b"Voisin", b"wrongpass1", Auth::Wpa2));
        board.0.advance(3_700);
        assert!(board.request(Command::Scan));
        board.0.advance(3_700 + 60_000);
        assert_eq!(board.status(), Status::Ready);
    }

    #[test]
    fn a_scan_running_when_the_retry_is_due_is_not_overwritten() {
        let board = board();
        ready_on_demo(&board, 0);
        assert!(connect(&board, b"Voisin", b"wrongpass1", Auth::Wpa2));
        board.0.advance(3_700);
        board.0.advance(3_700 + 29_800);
        assert!(board.request(Command::Scan));
        board.0.advance(3_700 + 30_000);
        let mut out = [Network::new(b"x", 0, Auth::Open).unwrap(); MAX_NETWORKS];
        assert_eq!(board.take_scan(&mut out), None);
        board.0.advance(3_700 + 60_000);
        assert_eq!(board.take_scan(&mut out), Some(3));
        assert_eq!(board.status(), Status::Ready);
    }

    #[test]
    fn connect_or_forget_cancels_the_retry() {
        for forget in [false, true] {
            let board = board();
            ready_on_demo(&board, 0);
            assert!(connect(&board, b"Voisin", b"wrongpass1", Auth::Wpa2));
            board.0.advance(3_700);
            if forget {
                assert!(board.request(Command::Forget));
            } else {
                assert!(connect(&board, b"Voisin", b"wrongpass2", Auth::Wpa2));
            }
            // The old retry was due at 33 700 ms, and a new attempt only fails at 4 700 ms.
            board.0.advance(34_000);
            let expected = if forget {
                Status::Unconfigured
            } else {
                Status::Failed(Failure::Auth)
            };
            assert_eq!(board.status(), expected);
        }
    }

    #[test]
    fn a_typed_join_replaces_the_automatic_one() {
        let saved = Saved {
            network: Some(String::from("demo")),
            ..Saved::default()
        };
        let board = SimRadio(SimBoard::new(saved, 0));
        assert_eq!(board.status(), Status::Connecting);
        assert!(connect(&board, b"Voisin", PASSWORD.as_bytes(), Auth::Wpa2));
        board.0.advance(2_700);
        assert_eq!(board.0.saved().network.as_deref(), Some("Voisin"));
    }

    #[test]
    fn a_cancelled_join_saves_nothing() {
        let board = board();
        assert!(connect(&board, b"demo", b"", Auth::Open));
        board.cancel();
        board.0.advance(2_700);
        assert_eq!(board.status(), Status::Unconfigured);
        assert_eq!(board.0.saved().network, None);
    }
}
