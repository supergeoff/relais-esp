//! The Wi-Fi and update pages, opened from the settings, over the radio of the board.
//!
//! The radio is on only while one of these pages shows. A typed password stays in `Entry` until
//! `Radio::request` takes a copy, and nothing logs it.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use super::state::{Badge, Screen};
use crate::credentials::{Credentials, Entry};
pub use crate::net_state::{Failure, Status};
pub use crate::networks::{Auth, MAX_NETWORKS, Network};
pub use crate::ota_logic::UpdateFailure;
use crate::ota_logic::{self, UpdateState};
pub use crate::release::Version;

/// Wait before a failure read without having seen `Connecting` is trusted: an attempt that fails
/// at once can end between two turns.
const SETTLE_MS: u64 = 1_000;
const BUSY_TEXT: &str = "Occupé, réessaie";
const CONNECTING: &str = "Connexion…";

/// Request from the screen. A `Connect` carries the typed credentials, which reach the flash
/// only after the link has an address. `CheckUpdate` and `Install` need the network time.
pub enum Command {
    Scan,
    Connect(Credentials, Auth),
    /// Joins the saved network with the saved password.
    Rejoin,
    Forget,
    CheckUpdate,
    Install,
}

/// Network work that keeps the board awake: joining a network, or reading or installing an update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    Join,
    Update,
}

/// State of the update, as the screen shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateStatus {
    /// Nothing has been asked since the boot.
    Idle,
    /// The latest release is being read.
    Checking,
    /// The running firmware is the latest release, or a newer one.
    UpToDate,
    /// A release newer than the running firmware exists.
    Available(Version),
    /// The firmware is downloading. The value is the share received, in percent.
    Downloading(u8),
    /// The download is complete, and the SHA-256 of the received bytes is compared with the
    /// release digest. The flash is not read back; the bootloader checks the image's own hash.
    Verifying,
    /// The new image is selected, and the device restarts.
    Restarting,
    /// The update stopped. The running firmware and the flash map are unchanged.
    Failed(UpdateFailure),
    /// The release of this version was rolled back, so it is not offered. The bootloader keeps
    /// the rolled-back slot selected in `otadata` until the next update, so this holds at every
    /// boot until a newer release is installed or the board is flashed by cable.
    Rejected(Version),
}

/// What the bootloader started, as `read_boot` found it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BootInfo {
    /// Version of the running firmware.
    pub version: Version,
    /// Number of the running OTA slot: 0 for `ota_0`, 1 for `ota_1`.
    pub slot: u8,
    /// True when the bootloader rolled back a failed update.
    pub rolled_back: bool,
    /// Version of the release that the bootloader rolled back, when it could be read.
    pub rejected: Option<Version>,
}

/// What the pages ask of the hardware, and read back. Every method takes `&self`, since the state
/// it reaches is shared with other tasks.
pub trait Radio {
    /// Starts the radio, if it is not running.
    fn on(&self);
    fn off(&self);
    /// Stops the join that « Annuler » leaves.
    fn cancel(&self);
    /// `false` means the command was refused and nothing changed.
    fn request(&self, command: Command) -> bool;
    fn status(&self) -> Status;
    /// Takes the networks of a finished scan, written to the front of `out`, once per scan.
    fn take_scan(&self, out: &mut [Network; MAX_NETWORKS]) -> Option<usize>;
    /// The network kept in flash, known even while the radio is off.
    fn saved(&self) -> Option<Network>;
    fn update(&self) -> UpdateStatus;
    /// The release that is newer than the running firmware, if one is known.
    fn available(&self) -> Option<Version>;
    fn boot_info(&self) -> BootInfo;
    /// The running image waits for its self-test.
    fn awaiting_verdict(&self) -> bool;
}

/// A badge that was given no radio, as in the tests of the rest.
pub(super) struct NoRadio;

impl Radio for NoRadio {
    fn on(&self) {}
    fn off(&self) {}
    fn cancel(&self) {}
    fn request(&self, _: Command) -> bool {
        false
    }
    fn status(&self) -> Status {
        Status::Unconfigured
    }
    fn take_scan(&self, _: &mut [Network; MAX_NETWORKS]) -> Option<usize> {
        None
    }
    fn saved(&self) -> Option<Network> {
        None
    }
    fn update(&self) -> UpdateStatus {
        UpdateStatus::Idle
    }
    fn available(&self) -> Option<Version> {
        None
    }
    fn boot_info(&self) -> BootInfo {
        let version = Version {
            major: 0,
            minor: 0,
            patch: 0,
        };
        BootInfo {
            version,
            slot: 0,
            rolled_back: false,
            rejected: None,
        }
    }
    fn awaiting_verdict(&self) -> bool {
        false
    }
}

/// A connection asked for, until its result is known.
struct Attempt {
    started_ms: u64,
    /// `Connecting` has been read, so the statuses after it are this attempt's.
    connecting: bool,
    /// Of the saved network, with its saved password. A typed join may take its place.
    rejoin: bool,
}

/// What the pages keep.
pub(super) struct Pages {
    pub(super) radio: Rc<dyn Radio>,
    /// Networks of the last scan. Only the first `count` entries are valid.
    scanned: [Network; MAX_NETWORKS],
    count: usize,
    /// A scan is still to be accepted, or its result still to come.
    wanted: bool,
    scanning: bool,
    /// The network picked for the password.
    chosen: Option<Network>,
    entry: Entry,
    shown: bool,
    /// The error of the last action.
    error: &'static str,
    /// The status of the update when its last command was refused.
    refused: Option<UpdateStatus>,
    /// « Installer » was accepted, and the download has not started yet.
    install_asked: bool,
    attempt: Option<Attempt>,
}

impl Pages {
    pub(super) fn new() -> Pages {
        Pages {
            radio: Rc::new(NoRadio),
            // Placeholders, which `take_scan` overwrites up to `count`.
            scanned: [Network::new(b"-", 0, Auth::Open).expect("a one-byte SSID is valid");
                MAX_NETWORKS],
            count: 0,
            wanted: false,
            scanning: false,
            chosen: None,
            entry: Entry::new(),
            shown: false,
            error: "",
            refused: None,
            install_asked: false,
            attempt: None,
        }
    }

    fn clear_password(&mut self) {
        self.entry.clear();
        self.shown = false;
    }
}

/// What the button of the update page does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Action {
    #[default]
    None,
    Check,
    Install,
    Retry,
}

/// A line of the list of networks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub name: String,
    pub sub: &'static str,
    pub joined: bool,
}

/// What the scene draws of the settings rows and of the pages.
#[derive(Default)]
pub(crate) struct NetworkView {
    pub wifi_row: String,
    pub update_row: String,
    pub lines: Vec<Line>,
    /// Under the title of the list.
    pub note: &'static str,
    pub can_forget: bool,
    pub ssid: String,
    /// Dots, unless the password is shown.
    pub password: String,
    pub shown: bool,
    pub password_note: &'static str,
    pub password_failed: bool,
    pub can_connect: bool,
    pub version: String,
    pub headline: String,
    pub detail: String,
    pub failed: bool,
    /// Of a download.
    pub percent: Option<u8>,
    pub action: Action,
    /// The list of networks is the way out of a missing link.
    pub offers_networks: bool,
    pub installing: bool,
}

/// Characters of the password that the field shows: the last ones typed.
const FIELD_CHARS: usize = 14;

fn is_network_page(screen: Option<Screen>) -> bool {
    matches!(
        screen,
        Some(Screen::Networks | Screen::Password | Screen::Update)
    )
}

/// The text of a radio status that is not a link.
fn failure_line(failure: Failure) -> &'static str {
    match failure {
        Failure::Radio => "Wi-Fi indisponible",
        Failure::Auth => "Mot de passe refusé",
        Failure::Dhcp => "Échec de connexion",
        // The link is up.
        Failure::Time => "",
    }
}

/// The link has an address.
fn joined(status: Status) -> bool {
    matches!(
        status,
        Status::Fetching | Status::Ready | Status::Failed(Failure::Time)
    )
}

fn name(network: &Network) -> String {
    String::from_utf8_lossy(network.ssid()).into_owned()
}

fn signal(rssi: i8) -> &'static str {
    match rssi {
        -55.. => "signal fort",
        -67.. => "bon signal",
        -78.. => "signal moyen",
        _ => "signal faible",
    }
}

impl Badge {
    /// The hardware behind the Wi-Fi and update pages.
    pub fn set_radio(&mut self, radio: Rc<dyn Radio>) {
        self.pages.radio = radio;
    }

    /// Shows `page` over the exchange. The radio follows: on with the first network page, off
    /// with the last. No sound goes on there, since the pages write the flash.
    pub(super) fn browse(&mut self, page: Option<Screen>) {
        let (was, is) = (is_network_page(self.browsing), is_network_page(page));
        if page != Some(Screen::Password) {
            self.pages.clear_password();
            self.pages.attempt = None;
        }
        self.browsing = page;
        if is && !was {
            // A voice still awaited must not start over the page either.
            if self.speaks() || self.sent.is_some() {
                self.mute();
            }
            self.pages.radio.on();
        } else if was && !is {
            self.pages.radio.off();
            self.pages.wanted = false;
            self.pages.install_asked = false;
        }
    }

    /// A download or what follows it: nothing may leave the page, nor put the badge to sleep.
    pub(super) fn installing(&self) -> bool {
        self.browsing == Some(Screen::Update)
            && match self.pages.radio.update() {
                UpdateStatus::Downloading(_)
                | UpdateStatus::Verifying
                | UpdateStatus::Restarting => true,
                UpdateStatus::Available(_) => self.pages.install_asked,
                _ => false,
            }
    }

    /// A finger on a button of a page, which counts only on `page`.
    fn on_page(&mut self, now_ms: u64, page: Screen) -> bool {
        self.tick(now_ms);
        self.active_ms = now_ms;
        self.screen() == page && !self.installing()
    }

    /// The « Wi-Fi » row of the settings.
    pub fn open_wifi(&mut self, now_ms: u64) {
        if self.on_page(now_ms, Screen::Settings) {
            self.list_networks();
        }
    }

    /// The « Mise à jour » row: without a network to join, the list comes first.
    pub fn open_update(&mut self, now_ms: u64) {
        if !self.on_page(now_ms, Screen::Settings) {
            return;
        }
        let radio = &self.pages.radio;
        if radio.saved().is_none() && !joined(radio.status()) {
            return self.list_networks();
        }
        self.pages.refused = None;
        self.browse(Some(Screen::Update));
    }

    /// « Réseaux » on the update page.
    pub fn open_networks(&mut self, now_ms: u64) {
        if self.on_page(now_ms, Screen::Update) {
            self.list_networks();
        }
    }

    fn list_networks(&mut self) {
        self.browse(Some(Screen::Networks));
        self.scan();
    }

    /// « Actualiser ».
    pub fn rescan(&mut self, now_ms: u64) {
        if self.on_page(now_ms, Screen::Networks) {
            self.scan();
        }
    }

    fn scan(&mut self) {
        self.pages.error = "";
        self.pages.wanted = true;
        self.pages.scanning = false;
        self.follow_radio(self.active_ms);
    }

    /// A line of the list. The saved network is joined with its saved password, unless it is
    /// connected already. Else an open one connects at once, and a protected one asks its password.
    pub fn pick(&mut self, now_ms: u64, index: usize) {
        if !self.on_page(now_ms, Screen::Networks)
            || self
                .pages
                .attempt
                .as_ref()
                .is_some_and(|attempt| !attempt.rejoin)
            || index >= self.pages.count
        {
            return;
        }
        let network = self.pages.scanned[index];
        self.pages.error = "";
        let radio = &self.pages.radio;
        let known = radio
            .saved()
            .is_some_and(|saved| saved.ssid() == network.ssid());
        if known && matches!(network.auth, Auth::Open | Auth::Wpa2 | Auth::Wpa2Wpa3) {
            let status = radio.status();
            if !joined(status) {
                self.rejoin(now_ms, network, status);
            }
            return;
        }
        // The join of the saved network gives way to the picked one.
        self.pages.attempt = None;
        match network.auth {
            Auth::Open => {
                if let Some(credentials) = Credentials::new(network.ssid(), b"") {
                    self.join(now_ms, credentials, Auth::Open);
                }
            }
            Auth::Wpa2 | Auth::Wpa2Wpa3 => {
                self.pages.chosen = Some(network);
                self.browse(Some(Screen::Password));
            }
            Auth::Wpa3 | Auth::Unsupported => self.pages.error = "Réseau non pris en charge",
        }
    }

    /// Follows a join of the saved network, asked for unless one is under way.
    fn rejoin(&mut self, now_ms: u64, network: Network, status: Status) {
        let under_way = status == Status::Connecting;
        if under_way || self.pages.radio.request(Command::Rejoin) {
            // The keyboard is for this network, if its password is refused.
            self.pages.chosen = Some(network);
            self.pages.attempt = Some(Attempt {
                started_ms: now_ms,
                connecting: under_way,
                rejoin: true,
            });
        } else {
            self.pages.error = BUSY_TEXT;
        }
    }

    fn join(&mut self, now_ms: u64, credentials: Credentials, auth: Auth) {
        let command = Command::Connect(credentials, auth);
        if self.pages.radio.request(command) {
            self.pages.attempt = Some(Attempt {
                started_ms: now_ms,
                connecting: false,
                rejoin: false,
            });
            self.pages.error = "";
        } else {
            self.pages.error = BUSY_TEXT;
        }
    }

    /// Keys reach the password only while no connection runs.
    fn typing(&mut self, now_ms: u64) -> bool {
        self.on_page(now_ms, Screen::Password) && self.pages.attempt.is_none()
    }

    /// One character of the keyboard. Only printable ASCII is kept.
    pub fn key(&mut self, now_ms: u64, text: &str) {
        if !self.typing(now_ms) {
            return;
        }
        let byte = text.chars().next().and_then(|c| u8::try_from(c).ok());
        if byte.is_some_and(|byte| self.pages.entry.push(byte)) {
            self.pages.error = "";
        }
    }

    pub fn erase(&mut self, now_ms: u64) {
        if self.typing(now_ms) {
            self.pages.entry.pop();
            self.pages.error = "";
        }
    }

    pub fn toggle_shown(&mut self, now_ms: u64) {
        if self.on_page(now_ms, Screen::Password) {
            self.pages.shown = !self.pages.shown;
        }
    }

    /// « Connecter ». A refused request keeps the typed text.
    pub fn connect(&mut self, now_ms: u64) {
        if !self.typing(now_ms) || !self.pages.entry.can_connect(true) {
            return;
        }
        let Some(network) = self.pages.chosen else {
            return;
        };
        let typed = self.pages.entry.as_bytes();
        if let Some(credentials) = Credentials::new(network.ssid(), typed) {
            self.join(now_ms, credentials, network.auth);
        }
    }

    /// « Annuler » on the keyboard.
    pub fn cancel(&mut self, now_ms: u64) {
        if self.on_page(now_ms, Screen::Password) {
            if self.pages.attempt.is_some() {
                self.pages.radio.cancel();
            }
            self.pages.error = "";
            self.browse(Some(Screen::Networks));
        }
    }

    /// « Oublier le réseau ».
    pub fn forget_network(&mut self, now_ms: u64) {
        if self.on_page(now_ms, Screen::Networks) {
            let accepted = self.pages.radio.request(Command::Forget);
            self.pages.error = if accepted { "" } else { BUSY_TEXT };
        }
    }

    /// « Rechercher ».
    pub fn check_update(&mut self, now_ms: u64) {
        if self.on_page(now_ms, Screen::Update) {
            self.update_request(Command::CheckUpdate);
        }
    }

    /// « Installer », which writes the flash: not during a call.
    pub fn install(&mut self, now_ms: u64) {
        if !self.on_page(now_ms, Screen::Update) {
            return;
        }
        if self.call_open {
            self.pages.error = "Attends la fin de l'appel";
            self.pages.refused = Some(self.pages.radio.update());
            return;
        }
        self.cut_voice();
        // A voice still to come would sound over the download.
        self.sent = None;
        self.pages.install_asked = self.update_request(Command::Install);
    }

    fn update_request(&mut self, command: Command) -> bool {
        self.pages.error = "";
        self.pages.refused = None;
        if self.pages.radio.request(command) {
            return true;
        }
        self.pages.error = if self.pages.radio.status() == Status::Ready {
            BUSY_TEXT
        } else {
            ota_logic::failure_text(UpdateFailure::NotReady)
        };
        self.pages.refused = Some(self.pages.radio.update());
        false
    }

    /// Once per turn: asks the waiting scan again, takes its result, follows the connection.
    pub(super) fn follow_radio(&mut self, now_ms: u64) {
        if !is_network_page(self.browsing) {
            return;
        }
        let pages = &mut self.pages;
        // Accepted only until the offer goes: a later offer locks nothing.
        if !matches!(pages.radio.update(), UpdateStatus::Available(_)) {
            pages.install_asked = false;
        }
        if pages.wanted && !pages.scanning {
            pages.scanning = pages.radio.request(Command::Scan);
        }
        if let Some(count) = pages.radio.take_scan(&mut pages.scanned) {
            pages.count = count;
            pages.wanted = false;
            pages.scanning = false;
        }
        self.settle(now_ms);
    }

    /// The result of an attempt is a status read after `Connecting`, or a failure once
    /// `SETTLE_MS` has passed without it.
    fn settle(&mut self, now_ms: u64) {
        let status = self.pages.radio.status();
        let Some(attempt) = self.pages.attempt.as_mut() else {
            return;
        };
        attempt.connecting |= status == Status::Connecting;
        let settled = attempt.connecting || now_ms.saturating_sub(attempt.started_ms) >= SETTLE_MS;
        match status {
            _ if joined(status) && attempt.connecting => {
                self.pages.attempt = None;
                self.pages.error = "";
                if self.browsing == Some(Screen::Password) {
                    self.browse(Some(Screen::Networks));
                }
            }
            Status::Failed(failure) if settled && failure != Failure::Time => {
                if failure == Failure::Auth && attempt.rejoin {
                    self.browse(Some(Screen::Password));
                }
                self.pages.attempt = None;
                self.pages.error = failure_line(failure);
            }
            _ => {}
        }
    }

    pub(crate) fn network_view(&self) -> NetworkView {
        let pages = &self.pages;
        let radio = &pages.radio;
        let status = radio.status();
        let saved = radio.saved();
        let boot = radio.boot_info();
        let mut view = NetworkView {
            wifi_row: wifi_row(status, saved),
            update_row: update_row(boot, radio.update()),
            ..NetworkView::default()
        };
        match self.browsing {
            Some(Screen::Networks) => self.list_view(&mut view, status, saved),
            Some(Screen::Password) => self.password_view(&mut view),
            Some(Screen::Update) => self.update_view(&mut view, status, boot),
            _ => {}
        }
        view
    }

    fn list_view(&self, view: &mut NetworkView, status: Status, saved: Option<Network>) {
        let pages = &self.pages;
        let lines = pages.scanned[..pages.count].iter().map(|network| {
            let known = saved.is_some_and(|saved| saved.ssid() == network.ssid());
            let joined = known && joined(status);
            let sub = match network.auth {
                _ if joined => "Connecté",
                _ if known => "Enregistré",
                Auth::Open => "Ouvert",
                Auth::Wpa2 | Auth::Wpa2Wpa3 => "Protégé",
                Auth::Wpa3 | Auth::Unsupported => "Non pris en charge",
            };
            (network, joined, sub)
        });
        view.lines = lines
            .map(|(network, joined, sub)| Line {
                name: name(network),
                sub: match (sub, signal(network.rssi)) {
                    // The signal matters only where there is a choice.
                    ("Connecté", _) => "Connecté",
                    (sub, "signal faible") if sub == "Protégé" => "Protégé, signal faible",
                    (sub, _) => sub,
                },
                joined,
            })
            .collect();
        view.can_forget = saved.is_some();
        view.note = if !pages.error.is_empty() {
            pages.error
        } else if pages.wanted {
            "Recherche…"
        } else if pages.attempt.is_some() || status == Status::Connecting {
            CONNECTING
        } else if let Status::Failed(failure) = status
            && failure != Failure::Time
        {
            failure_line(failure)
        } else if pages.count == 0 {
            "Aucun réseau trouvé"
        } else {
            ""
        };
    }

    fn password_view(&self, view: &mut NetworkView) {
        let pages = &self.pages;
        view.ssid = pages.chosen.as_ref().map(name).unwrap_or_default();
        let typed = pages.entry.as_bytes();
        let visible = &typed[typed.len().saturating_sub(FIELD_CHARS)..];
        view.password = if pages.shown {
            String::from_utf8_lossy(visible).into_owned()
        } else {
            "•".repeat(visible.len())
        };
        view.shown = pages.shown;
        view.can_connect = pages.entry.can_connect(true) && pages.attempt.is_none();
        view.password_failed = !pages.error.is_empty();
        view.password_note = match pages.attempt {
            _ if view.password_failed => pages.error,
            Some(_) => CONNECTING,
            None => "",
        };
    }

    fn update_view(&self, view: &mut NetworkView, status: Status, boot: BootInfo) {
        let pages = &self.pages;
        let update = pages.radio.update();
        view.version = format!("Version {}", boot.version);
        view.installing = self.installing();
        let pending = pages.radio.awaiting_verdict();
        let offered = pages.radio.available().is_some() && !pending;
        let state = state(update);
        view.action = if view.installing {
            Action::None
        } else if joined(status) && ota_logic::installable(offered, state, pending) {
            if matches!(update, UpdateStatus::Failed(_)) {
                Action::Retry
            } else {
                Action::Install
            }
        } else if joined(status) && update != UpdateStatus::Checking {
            Action::Check
        } else {
            Action::None
        };
        view.offers_networks = !view.installing && !joined(status);
        view.headline = match update {
            UpdateStatus::Checking => String::from("Recherche…"),
            UpdateStatus::UpToDate => String::from("À jour"),
            UpdateStatus::Available(version) => format!("Version {version} disponible"),
            UpdateStatus::Downloading(percent) => {
                view.percent = Some(percent);
                format!("Téléchargement {percent} %")
            }
            UpdateStatus::Verifying => String::from("Vérification"),
            UpdateStatus::Restarting => String::from("Installée"),
            UpdateStatus::Rejected(version) => format!("Version {version} annulée"),
            UpdateStatus::Failed(failure) => {
                view.failed = true;
                String::from(ota_logic::failure_text(failure))
            }
            UpdateStatus::Idle => String::from(match status {
                Status::Ready => "Pas encore recherchée",
                Status::Failed(failure) if failure != Failure::Time => {
                    view.failed = true;
                    failure_line(failure)
                }
                _ => "Connexion au Wi-Fi…",
            }),
        };
        view.detail = String::from(if view.installing {
            if update == UpdateStatus::Restarting {
                "Le badge redémarre."
            } else {
                "Ne débranche pas le badge."
            }
        } else if boot.rolled_back {
            "Dernière installation annulée"
        } else {
            ""
        });
        if !pages.error.is_empty() && pages.refused == Some(update) {
            view.detail = String::from(pages.error);
            view.failed = true;
        }
    }
}

fn state(update: UpdateStatus) -> UpdateState {
    match update {
        UpdateStatus::Idle => UpdateState::Idle,
        UpdateStatus::Checking => UpdateState::Checking,
        UpdateStatus::UpToDate => UpdateState::UpToDate,
        UpdateStatus::Available(_) => UpdateState::Available,
        UpdateStatus::Downloading(percent) => UpdateState::Downloading(percent),
        UpdateStatus::Verifying => UpdateState::Verifying,
        UpdateStatus::Restarting => UpdateState::Restarting,
        UpdateStatus::Failed(failure) => UpdateState::Failed(failure),
        UpdateStatus::Rejected(v) => UpdateState::Rejected((v.major, v.minor, v.patch)),
    }
}

/// The « Wi-Fi » row of the settings.
fn wifi_row(status: Status, saved: Option<Network>) -> String {
    let saved = saved.as_ref().map(name);
    match (status, saved) {
        (_, Some(ssid)) if joined(status) => format!("Connecté à {ssid}"),
        (Status::Connecting, _) => String::from(CONNECTING),
        (Status::Failed(failure), _) if failure != Failure::Time => {
            String::from(failure_line(failure))
        }
        (_, Some(ssid)) => format!("Enregistré : {ssid}"),
        (_, None) => String::from("Aucun réseau enregistré"),
    }
}

/// The « Mise à jour » row of the settings.
fn update_row(boot: BootInfo, update: UpdateStatus) -> String {
    let version = boot.version;
    match update {
        UpdateStatus::UpToDate => format!("Version {version}, à jour"),
        UpdateStatus::Available(newer) => format!("Version {version}, {newer} disponible"),
        _ => format!("Version {version}"),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::badge::browse::{NETWORK_SLEEP_MS, SLEEP_MS, ScrollEdge};
    use crate::badge::gesture::Gesture;
    use crate::badge::messages::FromPhone;
    use crate::badge::messages::ToPhone;
    use crate::badge::state::tests::{answered, drain, linked, speak, working};
    use crate::badge::state::{Button, Effect};
    use alloc::rc::Rc;
    use alloc::vec;
    use alloc::vec::Vec;
    use core::cell::{Cell, RefCell};

    const BOTH: ScrollEdge = ScrollEdge {
        top: true,
        bottom: true,
    };
    const NEWER: Version = Version {
        major: 1,
        minor: 1,
        patch: 0,
    };

    struct Fake {
        calls: RefCell<Vec<String>>,
        status: Cell<Status>,
        update: Cell<UpdateStatus>,
        available: Cell<Option<Version>>,
        accept: Cell<bool>,
        scan: RefCell<Option<Vec<Network>>>,
        saved: Cell<Option<Network>>,
    }

    impl Fake {
        fn calls(&self) -> Vec<String> {
            core::mem::take(&mut self.calls.borrow_mut())
        }

        fn call(&self, text: &str) {
            self.calls.borrow_mut().push(String::from(text));
        }
    }

    impl Radio for Fake {
        fn on(&self) {
            self.call("on");
        }
        fn off(&self) {
            self.call("off");
        }
        fn cancel(&self) {
            self.call("cancel");
        }
        fn request(&self, command: Command) -> bool {
            self.call(match command {
                Command::Scan => "scan",
                Command::Connect(..) => "connect",
                Command::Rejoin => "rejoin",
                Command::Forget => "forget",
                Command::CheckUpdate => "check",
                Command::Install => "install",
            });
            self.accept.get()
        }
        fn status(&self) -> Status {
            self.status.get()
        }
        fn take_scan(&self, out: &mut [Network; MAX_NETWORKS]) -> Option<usize> {
            let found = self.scan.borrow_mut().take()?;
            out[..found.len()].copy_from_slice(&found);
            Some(found.len())
        }
        fn saved(&self) -> Option<Network> {
            self.saved.get()
        }
        fn update(&self) -> UpdateStatus {
            self.update.get()
        }
        fn available(&self) -> Option<Version> {
            self.available.get()
        }
        fn boot_info(&self) -> BootInfo {
            BootInfo {
                version: Version {
                    major: 1,
                    minor: 0,
                    patch: 0,
                },
                slot: 0,
                rolled_back: false,
                rejected: None,
            }
        }
        fn awaiting_verdict(&self) -> bool {
            false
        }
    }

    fn network(name: &str, auth: Auth) -> Network {
        Network::new(name.as_bytes(), -50, auth).unwrap()
    }

    fn fake() -> Rc<Fake> {
        Rc::new(Fake {
            calls: RefCell::default(),
            status: Cell::new(Status::Unconfigured),
            update: Cell::new(UpdateStatus::Idle),
            available: Cell::new(None),
            accept: Cell::new(true),
            scan: RefCell::default(),
            saved: Cell::new(None),
        })
    }

    fn on_settings(mut badge: Badge) -> (Badge, Rc<Fake>) {
        let radio = fake();
        badge.set_radio(radio.clone());
        badge.gesture(0, &Gesture::Down, BOTH);
        drain(&mut badge);
        assert_eq!(badge.screen(), Screen::Settings);
        (badge, radio)
    }

    fn settings() -> (Badge, Rc<Fake>) {
        on_settings(linked())
    }

    /// The list with a protected, an open and a WPA3 network.
    fn listed() -> (Badge, Rc<Fake>) {
        let (mut badge, radio) = settings();
        badge.open_wifi(10);
        *radio.scan.borrow_mut() = Some(vec![
            network("maison", Auth::Wpa2),
            network("cafe", Auth::Open),
            network("neuf", Auth::Wpa3),
        ]);
        badge.tick(20);
        radio.calls();
        (badge, radio)
    }

    fn typed() -> (Badge, Rc<Fake>) {
        let (mut badge, radio) = listed();
        badge.pick(30, 0);
        for key in "faux-mot".chars() {
            badge.key(40, key.encode_utf8(&mut [0; 4]));
        }
        (badge, radio)
    }

    fn installing() -> (Badge, Rc<Fake>) {
        let (mut badge, radio) = settings();
        radio.saved.set(Some(network("maison", Auth::Wpa2)));
        radio.status.set(Status::Ready);
        radio.update.set(UpdateStatus::Available(NEWER));
        radio.available.set(Some(NEWER));
        badge.open_update(10);
        badge.install(20);
        radio.update.set(UpdateStatus::Downloading(40));
        badge.tick(30);
        drain(&mut badge);
        radio.calls();
        (badge, radio)
    }

    #[test]
    fn opening_wifi_turns_the_radio_on_once_and_scans() {
        let (mut badge, radio) = settings();
        badge.open_wifi(10);
        badge.tick(20);
        badge.tick(30);
        assert_eq!(badge.screen(), Screen::Networks);
        assert_eq!(radio.calls(), ["on", "scan"]);
    }

    #[test]
    fn leaving_the_network_pages_turns_the_radio_off() {
        let (mut badge, radio) = listed();
        badge.pick(30, 0);
        badge.cancel(40);
        assert_eq!(badge.screen(), Screen::Networks);
        assert_eq!(radio.calls(), [""; 0]);
        badge.gesture(50, &Gesture::Right, BOTH);
        assert_eq!(badge.screen(), Screen::Settings);
        assert_eq!(radio.calls(), ["off"]);
        badge.gesture(60, &Gesture::Right, BOTH);
        assert_eq!(badge.screen(), Screen::Home);
        assert_eq!(radio.calls(), [""; 0]);
    }

    #[test]
    fn a_swipe_does_not_leave_the_keyboard() {
        let (mut badge, _radio) = typed();
        badge.gesture(50, &Gesture::Right, BOTH);
        assert_eq!(badge.screen(), Screen::Password);
    }

    #[test]
    fn pwr_leaves_the_network_pages_and_listens() {
        let (mut badge, radio) = typed();
        badge.button(50, Button::Pwr);
        assert_eq!(badge.screen(), Screen::Listening);
        assert_eq!(radio.calls(), ["off"]);
    }

    #[test]
    fn an_install_ignores_the_buttons_and_delays_sleep() {
        let (mut badge, radio) = installing();
        badge.button(40, Button::Pwr);
        badge.button(50, Button::Boot);
        badge.gesture(60, &Gesture::Right, BOTH);
        badge.phone(70, FromPhone::PairingCode(Some(482_915)));
        badge.phone(80, FromPhone::PairingCode(None));
        badge.tick(1_000_000);
        assert_eq!(badge.screen(), Screen::Update);
        assert_eq!(drain(&mut badge), []);
        assert_eq!(radio.calls(), [""; 0]);
        radio
            .update
            .set(UpdateStatus::Failed(UpdateFailure::Network));
        badge.button(1_000_100, Button::Pwr);
        assert_eq!(badge.screen(), Screen::Listening);
    }

    #[test]
    fn without_a_saved_network_the_update_leads_to_the_list() {
        let (mut badge, radio) = settings();
        badge.open_update(10);
        assert_eq!(badge.screen(), Screen::Networks);
        assert_eq!(radio.calls(), ["on", "scan"]);

        let (mut badge, radio) = settings();
        radio.saved.set(Some(network("maison", Auth::Wpa2)));
        badge.open_update(10);
        assert_eq!(badge.screen(), Screen::Update);
        assert_eq!(radio.calls(), ["on"]);
        badge.open_networks(20);
        assert_eq!(badge.screen(), Screen::Networks);
        assert_eq!(radio.calls(), ["scan"]);
    }

    #[test]
    fn a_network_page_leaves_two_minutes_before_sleep() {
        let (mut badge, radio) = typed();
        badge.tick(40 + SLEEP_MS);
        assert_eq!(badge.screen(), Screen::Password);
        badge.tick(40 + NETWORK_SLEEP_MS);
        assert_eq!(badge.screen(), Screen::Asleep);
        assert_eq!(radio.calls(), ["off"]);
    }

    #[test]
    fn a_refused_scan_is_asked_again() {
        let (mut badge, radio) = settings();
        radio.accept.set(false);
        badge.open_wifi(10);
        badge.tick(20);
        radio.accept.set(true);
        badge.tick(30);
        badge.tick(40);
        assert_eq!(radio.calls(), ["on", "scan", "scan", "scan"]);
    }

    #[test]
    fn an_accepted_password_returns_to_the_list() {
        let (mut badge, radio) = typed();
        radio.status.set(Status::Connecting);
        badge.connect(100);
        assert_eq!(radio.calls(), ["connect"]);
        assert_eq!(badge.network_view().password_note, "Connexion…");
        badge.tick(150);
        radio.status.set(Status::Ready);
        badge.tick(200);
        assert_eq!(badge.screen(), Screen::Networks);
        assert_eq!(badge.network_view().password, "");
    }

    #[test]
    fn a_refused_password_keeps_the_keyboard() {
        let (mut badge, radio) = typed();
        radio.status.set(Status::Connecting);
        badge.connect(100);
        badge.tick(150);
        radio.status.set(Status::Failed(Failure::Auth));
        badge.tick(200);
        assert_eq!(badge.screen(), Screen::Password);
        assert_eq!(badge.network_view().password_note, "Mot de passe refusé");
    }

    #[test]
    fn a_busy_radio_says_so() {
        let (mut badge, radio) = typed();
        radio.accept.set(false);
        badge.connect(100);
        assert_eq!(badge.network_view().password_note, "Occupé, réessaie");
    }

    #[test]
    fn a_failure_without_connecting_waits_one_second() {
        let (mut badge, radio) = typed();
        badge.connect(100);
        radio.status.set(Status::Failed(Failure::Dhcp));
        badge.tick(1_099);
        assert_eq!(badge.network_view().password_note, "Connexion…");
        badge.tick(1_100);
        assert_eq!(badge.network_view().password_note, "Échec de connexion");
    }

    #[test]
    fn the_password_shows_only_when_asked() {
        let (mut badge, _radio) = typed();
        assert_eq!(badge.network_view().password, "••••••••");
        badge.toggle_shown(50);
        assert_eq!(badge.network_view().password, "faux-mot");
        badge.erase(60);
        assert_eq!(badge.network_view().password, "faux-mo");
        assert!(!badge.network_view().can_connect);
    }

    #[test]
    fn open_and_unsupported_networks() {
        let (mut badge, radio) = listed();
        badge.pick(30, 2);
        assert_eq!(badge.network_view().note, "Réseau non pris en charge");
        badge.pick(40, 1);
        assert_eq!(badge.screen(), Screen::Networks);
        assert_eq!(radio.calls(), ["connect"]);
    }

    #[test]
    fn an_available_update_can_be_installed() {
        let (mut badge, radio) = settings();
        radio.saved.set(Some(network("maison", Auth::Wpa2)));
        radio.status.set(Status::Ready);
        badge.open_update(10);
        assert_eq!(badge.network_view().action, Action::Check);
        radio.update.set(UpdateStatus::Available(NEWER));
        radio.available.set(Some(NEWER));
        let view = badge.network_view();
        assert_eq!(view.headline, "Version 1.1.0 disponible");
        assert_eq!(view.action, Action::Install);
        assert_eq!(view.update_row, "Version 1.0.0, 1.1.0 disponible");
    }

    #[test]
    fn a_refused_update_command_says_why() {
        let (mut badge, radio) = settings();
        radio.saved.set(Some(network("maison", Auth::Wpa2)));
        radio.accept.set(false);
        badge.open_update(10);
        badge.check_update(20);
        assert_eq!(badge.network_view().detail, "Échec : pas encore prêt");
        assert!(badge.network_view().failed);
    }

    #[test]
    fn a_network_page_cuts_the_voice() {
        let (mut badge, _radio) = on_settings(answered());
        speak(&mut badge);
        badge.open_wifi(500);
        assert_eq!(
            drain(&mut badge),
            [Effect::Hush, Effect::Phone(ToPhone::Mute(1))]
        );
    }

    #[test]
    fn a_failed_install_does_not_lock_the_next_offer() {
        let (mut badge, radio) = installing();
        radio
            .update
            .set(UpdateStatus::Failed(UpdateFailure::Network));
        badge.tick(40);
        // The check that is tried again offers the release once more.
        radio.update.set(UpdateStatus::Available(NEWER));
        badge.tick(50);
        badge.gesture(60, &Gesture::Right, BOTH);
        assert_eq!(badge.screen(), Screen::Settings);
        badge.button(70, Button::Pwr);
        assert_eq!(badge.screen(), Screen::Listening);
    }

    #[test]
    fn a_late_failure_stays_long_enough_to_be_read() {
        let (mut badge, radio) = installing();
        badge.tick(1_000_000);
        radio
            .update
            .set(UpdateStatus::Failed(UpdateFailure::Network));
        badge.tick(1_000_100);
        assert_eq!(badge.screen(), Screen::Update);
        badge.tick(1_000_000 + NETWORK_SLEEP_MS);
        assert_eq!(badge.screen(), Screen::Asleep);
    }

    #[test]
    fn a_retried_install_says_so() {
        let (mut badge, radio) = installing();
        radio
            .update
            .set(UpdateStatus::Failed(UpdateFailure::Network));
        badge.tick(40);
        assert_eq!(badge.network_view().action, Action::Retry);
        // A check that failed has nothing to install.
        radio.available.set(None);
        assert_eq!(badge.network_view().action, Action::Check);
    }

    /// An exchange whose answer is awaited, on the settings.
    fn awaiting() -> (Badge, Rc<Fake>) {
        on_settings(working())
    }

    #[test]
    fn an_awaited_voice_is_muted_by_a_network_page() {
        let (mut badge, _radio) = awaiting();
        badge.open_wifi(500);
        assert_eq!(
            drain(&mut badge),
            [Effect::Hush, Effect::Phone(ToPhone::Mute(1))]
        );
        badge.phone(600, FromPhone::Speaking(1, true));
        assert!(!badge.view(600).speaking);
    }

    #[test]
    fn an_install_refused_during_a_call_keeps_the_sound() {
        let (mut badge, radio) = on_settings(answered());
        radio.saved.set(Some(network("maison", Auth::Wpa2)));
        radio.status.set(Status::Ready);
        radio.update.set(UpdateStatus::Available(NEWER));
        radio.available.set(Some(NEWER));
        badge.open_update(500);
        drain(&mut badge);
        radio.calls();
        badge.playing(510, true);
        badge.install(520);
        assert_eq!(drain(&mut badge), []);
        assert_eq!(radio.calls(), [""; 0]);
        assert_eq!(badge.network_view().detail, "Attends la fin de l'appel");
    }

    #[test]
    fn no_other_line_is_picked_while_a_network_is_joined() {
        let (mut badge, radio) = listed();
        badge.pick(30, 1);
        badge.pick(40, 0);
        assert_eq!(badge.screen(), Screen::Networks);
        assert_eq!(radio.calls(), ["connect"]);
    }

    #[test]
    fn a_radio_that_cannot_start_says_so() {
        let (mut badge, radio) = settings();
        badge.open_wifi(10);
        radio.status.set(Status::Failed(Failure::Radio));
        *radio.scan.borrow_mut() = Some(vec![]);
        badge.tick(20);
        assert_eq!(badge.network_view().note, "Wi-Fi indisponible");
    }

    #[test]
    fn cancelling_stops_the_join() {
        let (mut badge, radio) = typed();
        badge.connect(100);
        radio.calls();
        badge.cancel(200);
        assert_eq!(radio.calls(), ["cancel"]);
        assert_eq!(badge.screen(), Screen::Networks);
        // Without a join, there is nothing to stop.
        badge.pick(300, 0);
        badge.cancel(400);
        assert_eq!(radio.calls(), [""; 0]);
    }

    #[test]
    fn nothing_is_installed_without_a_link() {
        let (mut badge, radio) = settings();
        radio.saved.set(Some(network("maison", Auth::Wpa2)));
        radio.update.set(UpdateStatus::Available(NEWER));
        radio.available.set(Some(NEWER));
        radio.status.set(Status::Connecting);
        badge.open_update(10);
        assert_eq!(badge.network_view().action, Action::None);
    }

    /// The list, with « maison » saved and the radio as `status`.
    fn listed_saved(status: Status) -> (Badge, Rc<Fake>) {
        let (badge, radio) = listed();
        radio.saved.set(Some(network("maison", Auth::Wpa2)));
        radio.status.set(status);
        (badge, radio)
    }

    #[test]
    fn the_connected_network_ignores_a_tap() {
        let (mut badge, radio) = listed_saved(Status::Ready);
        badge.pick(30, 0);
        assert_eq!(badge.screen(), Screen::Networks);
        assert_eq!(radio.calls(), [] as [&str; 0]);
    }

    #[test]
    fn the_saved_network_is_joined_without_the_keyboard() {
        let (mut badge, radio) = listed_saved(Status::Unconfigured);
        badge.pick(30, 0);
        assert_eq!(badge.screen(), Screen::Networks);
        assert_eq!(radio.calls(), ["rejoin"]);
        assert_eq!(badge.network_view().note, "Connexion…");
        radio.status.set(Status::Connecting);
        badge.tick(100);
        radio.status.set(Status::Ready);
        badge.tick(200);
        assert_eq!(badge.screen(), Screen::Networks);
        assert_eq!(badge.network_view().note, "");
    }

    #[test]
    fn a_refused_saved_password_opens_the_keyboard() {
        let (mut badge, radio) = listed_saved(Status::Unconfigured);
        badge.pick(30, 0);
        radio.status.set(Status::Connecting);
        badge.tick(100);
        radio.status.set(Status::Failed(Failure::Auth));
        badge.tick(200);
        assert_eq!(badge.screen(), Screen::Password);
        let view = badge.network_view();
        assert_eq!(
            (view.ssid.as_str(), view.password_note),
            ("maison", "Mot de passe refusé")
        );
        badge.key(300, "a");
        assert_eq!(badge.network_view().password, "•");
    }

    #[test]
    fn a_tap_waits_for_the_join_under_way() {
        let (mut badge, radio) = listed_saved(Status::Connecting);
        badge.pick(30, 0);
        assert_eq!(badge.screen(), Screen::Networks);
        assert_eq!(radio.calls(), [] as [&str; 0]);
        radio.status.set(Status::Failed(Failure::Auth));
        badge.tick(200);
        assert_eq!(badge.screen(), Screen::Password);
    }

    #[test]
    fn another_network_is_picked_while_the_saved_one_is_joined() {
        let (mut badge, radio) = listed_saved(Status::Unconfigured);
        badge.pick(30, 0);
        radio.status.set(Status::Connecting);
        badge.tick(100);
        radio.calls();
        badge.pick(200, 1);
        assert_eq!(radio.calls(), ["connect"]);
    }

    #[test]
    fn the_settings_name_the_saved_network_while_the_radio_is_off() {
        let (badge, radio) = settings();
        radio.saved.set(Some(network("maison", Auth::Wpa2)));
        assert_eq!(badge.network_view().wifi_row, "Enregistré : maison");
    }

    #[test]
    fn nothing_is_listed_before_the_first_scan_returns() {
        let (mut badge, radio) = settings();
        badge.open_wifi(10);
        assert_eq!(badge.network_view().lines, []);
        assert!(radio.calls().contains(&String::from("scan")));
    }

    #[test]
    fn leaving_the_keyboard_forgets_the_password_and_the_attempt() {
        let (mut badge, radio) = typed();
        badge.connect(100);
        badge.cancel(110);
        radio.calls();
        badge.pick(120, 1);
        assert_eq!(radio.calls(), ["connect"]);
        let (mut badge, _radio) = typed();
        badge.cancel(100);
        badge.pick(110, 0);
        assert_eq!(badge.network_view().password, "");
    }

    #[test]
    fn a_page_button_counts_only_on_its_page() {
        let (mut badge, radio) = settings();
        badge.rescan(10);
        badge.forget_network(20);
        badge.check_update(30);
        badge.install(40);
        assert_eq!(radio.calls(), [] as [&str; 0]);
    }

    #[test]
    fn keys_do_nothing_while_the_network_is_joined() {
        let (mut badge, _radio) = typed();
        badge.connect(100);
        badge.key(110, "a");
        badge.erase(120);
        badge.erase(130);
        assert_eq!(badge.network_view().password, "••••••••");
    }

    #[test]
    fn a_short_password_is_not_sent() {
        let (mut badge, radio) = listed();
        badge.pick(30, 0);
        // Nothing typed, which only an open network allows.
        badge.connect(40);
        badge.key(50, "a");
        badge.connect(60);
        assert_eq!(radio.calls(), [] as [&str; 0]);
    }

    /// The update page with a release offered.
    fn offered() -> (Badge, Rc<Fake>) {
        let (mut badge, radio) = settings();
        radio.saved.set(Some(network("maison", Auth::Wpa2)));
        radio.status.set(Status::Ready);
        radio.update.set(UpdateStatus::Available(NEWER));
        radio.available.set(Some(NEWER));
        badge.open_update(10);
        radio.calls();
        (badge, radio)
    }

    #[test]
    fn an_accepted_install_locks_the_page_before_the_download_starts() {
        let (mut badge, _radio) = offered();
        badge.install(20);
        badge.tick(30);
        assert!(badge.network_view().installing);
    }

    #[test]
    fn a_refused_install_locks_nothing() {
        let (mut badge, radio) = offered();
        radio.accept.set(false);
        badge.install(20);
        badge.tick(30);
        assert!(!badge.network_view().installing);
    }

    #[test]
    fn leaving_an_offer_locks_nothing_on_the_way_back() {
        let (mut badge, _radio) = offered();
        badge.gesture(20, &Gesture::Left, BOTH);
        assert_eq!(badge.screen(), Screen::Settings);
        badge.open_update(30);
        badge.tick(40);
        assert!(!badge.network_view().installing);
    }

    #[test]
    fn only_the_saved_network_is_marked() {
        let lines = |status| {
            let (badge, _radio) = listed_saved(status);
            let lines = badge.network_view().lines;
            lines
                .iter()
                .map(|line| (line.sub, line.joined))
                .collect::<Vec<_>>()
        };
        let other = [("Ouvert", false), ("Non pris en charge", false)];
        assert_eq!(
            lines(Status::Unconfigured),
            [("Enregistré", false), other[0], other[1]]
        );
        assert_eq!(
            lines(Status::Ready),
            [("Connecté", true), other[0], other[1]]
        );
    }

    #[test]
    fn the_update_page_offers_the_networks_without_a_link() {
        let (badge, radio) = offered();
        assert!(!badge.network_view().offers_networks);
        radio.status.set(Status::Unconfigured);
        assert!(badge.network_view().offers_networks);
        let (badge, radio) = installing();
        radio.status.set(Status::Unconfigured);
        assert!(!badge.network_view().offers_networks);
    }

    #[test]
    fn an_install_says_not_to_unplug_until_the_restart() {
        let (badge, radio) = installing();
        assert_eq!(badge.network_view().detail, "Ne débranche pas le badge.");
        radio.update.set(UpdateStatus::Restarting);
        assert_eq!(badge.network_view().detail, "Le badge redémarre.");
    }
}
