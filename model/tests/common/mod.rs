//! A platform that draws the badge in memory, and a way to every screen of it. The tests and
//! the `badge_shots` example share it.
#![allow(dead_code)] // Each of them uses a part of it.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use board_model::{
    badge::{
        app::BadgeApp,
        memory::Memory,
        messages::{Conversation, Failure, FromPhone, Message},
        network::{
            Auth, BootInfo, Command, Failure as NetworkFailure, MAX_NETWORKS, Network, Radio,
            Status, UpdateFailure, UpdateStatus, Version,
        },
        state::{Button, Effect},
    },
    touch,
};
use slint::{
    PlatformError,
    platform::{
        Platform, WindowAdapter,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType, Rgb565Pixel},
    },
};

pub const SIZE: usize = 466;

thread_local! {
    static CLOCK_MS: Cell<u64> = const { Cell::new(0) };
    static WINDOW: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
    static INSTALLED: Cell<bool> = const { Cell::new(false) };
}

struct InMemory;

impl Platform for InMemory {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        WINDOW.with(|last| *last.borrow_mut() = Some(window.clone()));
        Ok(window)
    }

    fn duration_since_start(&self) -> Duration {
        Duration::from_millis(CLOCK_MS.get())
    }
}

/// A radio whose state the screens to draw set directly. It refuses nothing.
pub struct FakeRadio {
    pub status: Cell<Status>,
    pub update: Cell<UpdateStatus>,
    pub available: Cell<Option<Version>>,
    pub saved: Cell<Option<Network>>,
    pub scan: RefCell<Option<Vec<Network>>>,
    /// The version that runs.
    pub version: Cell<Version>,
    /// What was asked of it.
    pub asked: RefCell<Vec<&'static str>>,
}

pub const OLD: Version = Version {
    major: 1,
    minor: 0,
    patch: 0,
};
pub const NEWER: Version = Version {
    major: 1,
    minor: 1,
    patch: 0,
};

impl Default for FakeRadio {
    fn default() -> FakeRadio {
        FakeRadio {
            status: Cell::new(Status::Unconfigured),
            update: Cell::new(UpdateStatus::Idle),
            available: Cell::new(None),
            saved: Cell::new(None),
            scan: RefCell::new(None),
            version: Cell::new(OLD),
            asked: RefCell::default(),
        }
    }
}

impl Radio for FakeRadio {
    fn on(&self) {}
    fn off(&self) {}
    fn cancel(&self) {
        self.asked.borrow_mut().push("cancel");
    }
    fn request(&self, command: Command) -> bool {
        self.asked.borrow_mut().push(match command {
            Command::Scan => "scan",
            Command::Connect(..) => "connect",
            Command::Rejoin => "rejoin",
            Command::Forget => "forget",
            Command::CheckUpdate => "check",
            Command::Install => "install",
        });
        true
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
            version: self.version.get(),
            slot: 0,
            rolled_back: false,
            rejected: None,
        }
    }
    fn awaiting_verdict(&self) -> bool {
        false
    }
}

/// A badge and its window, with the time that its scene sees.
pub struct Device {
    pub app: BadgeApp,
    pub radio: Rc<FakeRadio>,
    window: Rc<MinimalSoftwareWindow>,
    pub now_ms: u64,
}

impl Device {
    pub fn new() -> Device {
        Device::with(Some([0; 40]))
    }

    /// A badge that no phone is associated with.
    pub fn unpaired() -> Device {
        Device::with(None)
    }

    fn with(bond: Option<[u8; 40]>) -> Device {
        if !INSTALLED.replace(true) {
            slint::platform::set_platform(Box::new(InMemory)).expect("platform");
        }
        // Slint's clock never goes back on a thread.
        let now_ms = CLOCK_MS.get();
        let memory = Memory {
            bond,
            ..Memory::default()
        };
        let radio = Rc::new(FakeRadio::default());
        let app = BadgeApp::new(now_ms, &memory, radio.clone()).expect("scene");
        let window = WINDOW
            .with(|last| last.borrow_mut().take())
            .expect("a window");
        Device {
            app,
            radio,
            window,
            now_ms,
        }
    }

    /// Lets the time pass, drops the effects and draws, as the loop of a target does.
    pub fn wait(&mut self, ms: u64) {
        self.now_ms += ms;
        CLOCK_MS.set(self.now_ms);
        while self.app.step(self.now_ms).is_some() {}
        self.render();
    }

    /// One turn of a target whose frames last `ms`: the queued touch events, then the loop.
    pub fn turn(&mut self, ms: u64, events: impl IntoIterator<Item = touch::Event>) -> Vec<Effect> {
        self.now_ms += ms;
        CLOCK_MS.set(self.now_ms);
        for event in events {
            self.app.touch(self.now_ms, event);
        }
        let effects = std::iter::from_fn(|| self.app.step(self.now_ms)).collect();
        self.render();
        effects
    }

    pub fn touch(&mut self, event: touch::Event) {
        self.app.touch(self.now_ms, event);
    }

    /// A finger from one point to another, slow enough not to fling the content.
    pub fn drag(&mut self, from: (u16, u16), to: (u16, u16)) {
        self.touch(touch::Event::Press(from.0, from.1));
        for step in 1..=8i32 {
            self.wait(150);
            let at =
                |a: u16, b: u16| (i32::from(a) + (i32::from(b) - i32::from(a)) * step / 8) as u16;
            self.touch(touch::Event::Move(at(from.0, to.0), at(from.1, to.1)));
        }
        self.wait(150);
        self.touch(touch::Event::Release(to.0, to.1));
        self.wait(16);
    }

    pub fn tap(&mut self, x: u16, y: u16) {
        self.touch(touch::Event::Press(x, y));
        self.wait(120);
        self.touch(touch::Event::Release(x, y));
        self.wait(200);
    }

    pub fn phone(&mut self, message: FromPhone) {
        self.app.phone(self.now_ms, message);
    }

    pub fn press(&mut self, button: Button) {
        self.wait(100);
        self.app.button(self.now_ms, button);
    }

    /// The screen as RGB, after a turn of the loop.
    pub fn pixels(&mut self) -> Vec<[u8; 3]> {
        self.wait(16);
        self.render()
    }

    /// Whether a turn of the loop, `ms` later, asks for a new image.
    pub fn redraws(&mut self, ms: u64) -> bool {
        self.now_ms += ms;
        CLOCK_MS.set(self.now_ms);
        while self.app.step(self.now_ms).is_some() {}
        self.window.draw_if_needed(|renderer| {
            renderer.render(&mut vec![Rgb565Pixel(0); SIZE * SIZE], SIZE);
        })
    }

    /// The scene as it stands.
    pub fn render(&mut self) -> Vec<[u8; 3]> {
        let mut frame = vec![Rgb565Pixel(0); SIZE * SIZE];
        self.window.request_redraw();
        self.window.draw_if_needed(|renderer| {
            renderer.render(&mut frame, SIZE);
        });
        frame.iter().map(|pixel| rgb(pixel.0)).collect()
    }
}

fn rgb(pixel: u16) -> [u8; 3] {
    let (r, g, b) = (
        (pixel >> 11) as u8,
        ((pixel >> 5) & 63) as u8,
        (pixel & 31) as u8,
    );
    [r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2]
}

/// The texts that fill the screens.
pub struct Texts {
    pub title: String,
    pub question: String,
    pub answer: String,
}

impl Texts {
    /// Those of the approved mockup.
    pub fn mockup() -> Texts {
        Texts {
            title: CONVERSATIONS[0].0.into(),
            question: QUESTION.into(),
            answer: ANSWER.join("\n\n"),
        }
    }
}

const QUESTION: &str = "Qu'est-ce que je peux cuisiner ce soir avec des courgettes et de la feta ?";
const ANSWER: [&str; 4] = [
    "Tu peux préparer une poêlée de courgettes à la feta, prête en vingt minutes.",
    "Coupe les courgettes en demi-rondelles et fais-les dorer à feu vif dans un filet d'huile d'olive, sans les remuer trop souvent.",
    "Ajoute une gousse d'ail hachée, puis émiette la feta hors du feu pour qu'elle garde sa texture.",
    "Termine avec du citron et de la menthe. Du riz ou des pâtes courtes complètent le plat.",
];
const CONVERSATIONS: [(&str, &str); 10] = [
    ("Dîner avec des courgettes", "Aujourd'hui"),
    ("Itinéraire à vélo du dimanche", "Aujourd'hui"),
    ("Idées de cadeau pour Camille", "Hier"),
    ("Réparer le volet du salon", "Hier"),
    ("Résumé de la réunion du quartier", "Il y a 2 jours"),
    ("Réglages de la carte ESP32", "Il y a 3 jours"),
    ("Semis de printemps", "Il y a 5 jours"),
    ("Comparer deux assurances", "La semaine dernière"),
    ("Recette de pain au levain", "La semaine dernière"),
    ("Week-end à Annecy", "Il y a 2 semaines"),
];

/// Every screen and every failure, named as in the mockup where it has them.
pub const SCREENS: [&str; 55] = [
    "accueil",
    "accueil-annulee",
    "accueil-hors-ligne",
    "ecoute",
    "traitement",
    "traitement-question",
    "traitement-sans-voix",
    "reponse",
    "reponse-voix",
    "reponse-discret",
    "conversations",
    "conversations-pretes",
    "conversations-sans-voix",
    "conversations-hors-ligne",
    "messages",
    "messages-pretes",
    "reglages",
    "reglages-pretes",
    "reglages-oublier",
    "association",
    "validation",
    "panne-telephone",
    "panne-reseau",
    "panne-bluetooth",
    "panne-service",
    "panne-comprehension",
    "panne-echec",
    "session",
    "veille",
    "reglages-connecte",
    "reglages-eteint",
    "reglages-maj",
    "wifi-recherche",
    "wifi-vide",
    "wifi-liste",
    "wifi-echec",
    "wifi-connexion",
    "clavier-connexion",
    "clavier-vide",
    "clavier-saisie",
    "clavier-majuscules",
    "clavier-chiffres",
    "clavier-symboles",
    "clavier-refuse",
    "maj-a-jour",
    "maj-disponible",
    "maj-telechargement",
    "maj-installee",
    "maj-echec",
    "association-sans-telephone",
    "version-badge",
    "version-telephone",
    "wifi-liste-bas",
    "maj-redemarree",
    "maj-sans-reseau",
];

fn linked(texts: &Texts) -> Device {
    let mut device = Device::new();
    device.app.power(device.now_ms, Some(82), false);
    device.phone(FromPhone::Link(true));
    device.phone(FromPhone::Phone {
        name: "Pixel de poche".into(),
        can_replay: false,
    });
    let conversations = CONVERSATIONS.iter().enumerate().map(|(i, &(title, when))| {
        let title = if i == 0 {
            texts.title.clone()
        } else {
            title.into()
        };
        Conversation {
            id: i.to_string(),
            title,
            when: when.into(),
        }
    });
    device.phone(FromPhone::Conversations(conversations.collect()));
    device.phone(FromPhone::Current {
        id: Some("0".into()),
        title: texts.title.clone(),
    });
    let spoken = [
        "Il me reste des courgettes et de la feta.",
        "Une poêlée ou un gratin conviennent bien.",
        "Je n'ai pas beaucoup de temps.",
        "Choisis la poêlée, elle demande vingt minutes.",
        QUESTION,
        ANSWER[0],
    ];
    let messages = spoken.iter().enumerate().map(|(i, &text)| Message {
        mine: i % 2 == 0,
        text: text.into(),
    });
    device.phone(FromPhone::Messages(messages.collect()));
    device
}

/// PWR, a phrase, PWR.
fn sent(device: &mut Device) {
    device.press(Button::Pwr);
    device.app.level(device.now_ms, 0.5);
    device.press(Button::Pwr);
}

fn answer(device: &mut Device, texts: &Texts) {
    device.phone(FromPhone::Understood(1, texts.question.clone()));
    device.phone(FromPhone::Answer {
        turn: 1,
        text: texts.answer.clone(),
        cut: true,
    });
}

/// A linked badge brought to one of `SCREENS`.
pub fn show(name: &str, texts: &Texts) -> Device {
    let mut device = match name {
        "panne-telephone" => Device::new(),
        "association-sans-telephone" => Device::unpaired(),
        _ => linked(texts),
    };
    device.wait(16);
    match name {
        "accueil" => {}
        "accueil-annulee" => {
            device.press(Button::Pwr);
            device.press(Button::Boot);
        }
        "accueil-hors-ligne" => device.phone(FromPhone::Link(false)),
        "ecoute" => {
            device.press(Button::Pwr);
            device.wait(4_000);
            device.app.level(device.now_ms, 0.7);
        }
        "reglages" | "reglages-oublier" => device.drag((233, 120), (233, 320)),
        "messages" => device.drag((233, 320), (233, 120)),
        "conversations" => device.drag((330, 233), (110, 233)),
        "conversations-hors-ligne" => {
            device.phone(FromPhone::Link(false));
            device.drag((330, 233), (110, 233));
        }
        "association" => device.phone(FromPhone::PairingCode(Some(482_915))),
        "veille" => device.wait(20_000),
        "panne-telephone" => {
            sent(&mut device);
            device.wait(11_000);
        }
        "association-sans-telephone" => {}
        "version-badge" => device.phone(FromPhone::Incompatible(Failure::BadgeOutdated)),
        "version-telephone" => device.phone(FromPhone::Incompatible(Failure::PhoneOutdated)),
        _ if name.starts_with("reglages-")
            && name != "reglages-pretes"
            && name != "reglages-oublier" =>
        {
            settings_states(&mut device, name);
        }
        _ if name.starts_with("wifi-") || name.starts_with("clavier-") => {
            network_pages(&mut device, name);
        }
        _ if name.starts_with("maj-") => update_pages(&mut device, name),
        _ => after_sending(&mut device, name, texts),
    }
    if name == "reglages-oublier" {
        ask_forget(&mut device);
    }
    // A screen that the user sees has been drawn.
    device.wait(16);
    device
}

fn after_sending(device: &mut Device, name: &str, texts: &Texts) {
    sent(device);
    let failure = |failure| FromPhone::Failed(1, failure);
    match name {
        "traitement" => {}
        "traitement-question" => device.phone(FromPhone::Understood(1, texts.question.clone())),
        "traitement-sans-voix" => device.press(Button::Boot),
        "reponse" => answer(device, texts),
        "reponse-voix" => {
            answer(device, texts);
            device.phone(FromPhone::Speaking(1, true));
        }
        "reponse-discret" => {
            device.phone(FromPhone::Phone {
                name: "Pixel de poche".into(),
                can_replay: true,
            });
            answer(device, texts);
        }
        "conversations-pretes" => {
            device.drag((330, 233), (110, 233));
            answer(device, texts);
        }
        "messages-pretes" => {
            device.drag((233, 320), (233, 120));
            answer(device, texts);
        }
        "reglages-pretes" => {
            device.drag((233, 120), (233, 320));
            answer(device, texts);
        }
        "conversations-sans-voix" => {
            device.press(Button::Boot);
            device.drag((330, 233), (110, 233));
        }
        "validation" => device.phone(FromPhone::Approval(1)),
        "panne-reseau" => device.phone(failure(Failure::NoNetwork)),
        "panne-bluetooth" => device.phone(FromPhone::Link(false)),
        "panne-service" => device.phone(failure(Failure::VoiceUnavailable)),
        "panne-comprehension" => device.phone(failure(Failure::NotUnderstood)),
        "panne-echec" => device.phone(failure(Failure::ModelFailed)),
        "session" => device.phone(failure(Failure::SessionExpired)),
        _ => panic!("unknown screen {name}"),
    }
}

/// Scrolls the settings to their end and taps « Oublier le téléphone ».
fn ask_forget(device: &mut Device) {
    device.drag((233, 400), (233, 60));
    // Past the fling.
    device.wait(2_000);
    device.tap(233, 305);
}

fn network(name: &str, rssi: i8, auth: Auth) -> Network {
    Network::new(name.as_bytes(), rssi, auth).expect("a name")
}

/// A network joined and saved.
fn connected(device: &Device) {
    device
        .radio
        .saved
        .set(Some(network("Maison", -50, Auth::Wpa2)));
    device.radio.status.set(Status::Ready);
}

fn open_settings(device: &mut Device) {
    device.drag((233, 120), (233, 320));
}

fn settings_states(device: &mut Device, name: &str) {
    match name {
        "reglages-connecte" => {
            connected(device);
            device.radio.update.set(UpdateStatus::UpToDate);
        }
        "reglages-eteint" => device
            .radio
            .saved
            .set(Some(network("Maison", -50, Auth::Wpa2))),
        "reglages-maj" => {
            connected(device);
            device.radio.update.set(UpdateStatus::Available(NEWER));
        }
        _ => panic!("unknown screen {name}"),
    }
    open_settings(device);
    // The two rows are at the bottom.
    device.drag((233, 360), (233, 200));
    device.wait(2_000);
}

/// The list of networks, then the keyboard of its second line.
fn network_pages(device: &mut Device, name: &str) {
    let found = match name {
        "wifi-recherche" => None,
        "wifi-vide" => Some(vec![]),
        _ => {
            device
                .radio
                .saved
                .set(Some(network("Maison", -50, Auth::Wpa2)));
            device.radio.status.set(Status::Ready);
            Some(vec![
                network("Maison", -50, Auth::Wpa2),
                network("Atelier du fond", -60, Auth::Wpa2Wpa3),
                network("Cafe de la gare", -72, Auth::Open),
                network("Voisin", -84, Auth::Wpa2),
                network("Bureau", -86, Auth::Wpa3),
            ])
        }
    };
    *device.radio.scan.borrow_mut() = found;
    open_settings(device);
    device.tap(233, 330);
    if name.starts_with("wifi-") {
        if name == "wifi-connexion" {
            device.tap(233, 340);
            device.radio.status.set(Status::Connecting);
            device.wait(100);
        }
        if name == "wifi-echec" {
            // An open network that does not answer.
            device.tap(233, 340);
            device.radio.status.set(Status::Connecting);
            device.wait(100);
            device
                .radio
                .status
                .set(Status::Failed(NetworkFailure::Dhcp));
            device.wait(100);
        }
        if name == "wifi-liste-bas" {
            device.drag((233, 420), (233, 40));
            device.wait(2_000);
            device.drag((233, 420), (233, 40));
            device.wait(2_000);
        }
        return;
    }
    device.tap(233, 250);
    match name {
        "clavier-vide" => {}
        "clavier-majuscules" => device.tap(100, 276),
        "clavier-chiffres" => device.tap(125, 320),
        "clavier-symboles" => {
            device.tap(125, 320);
            device.tap(382, 276);
        }
        "clavier-saisie" | "clavier-refuse" | "clavier-connexion" => {
            // « azertyui », obviously not a password.
            for x in 0..8 {
                device.tap(85 + 33 * x, 188);
            }
            if name == "clavier-connexion" {
                device.tap(313, 374);
                device.radio.status.set(Status::Connecting);
                device.wait(100);
            }
            if name == "clavier-refuse" {
                device.tap(313, 374);
                device.radio.status.set(Status::Connecting);
                device.wait(100);
                device
                    .radio
                    .status
                    .set(Status::Failed(NetworkFailure::Auth));
                device.wait(100);
            }
        }
        _ => panic!("unknown screen {name}"),
    }
}

fn update_pages(device: &mut Device, name: &str) {
    connected(device);
    match name {
        "maj-a-jour" => device.radio.update.set(UpdateStatus::UpToDate),
        "maj-installee" => device.radio.update.set(UpdateStatus::Restarting),
        "maj-redemarree" => {
            device.radio.version.set(NEWER);
            device.radio.update.set(UpdateStatus::UpToDate);
        }
        "maj-sans-reseau" => device
            .radio
            .status
            .set(Status::Failed(NetworkFailure::Dhcp)),
        _ => {
            device.radio.update.set(UpdateStatus::Available(NEWER));
            device.radio.available.set(Some(NEWER));
        }
    }
    open_settings(device);
    device.tap(233, 420);
    match name {
        "maj-telechargement" => device.radio.update.set(UpdateStatus::Downloading(42)),
        "maj-echec" => device
            .radio
            .update
            .set(UpdateStatus::Failed(UpdateFailure::Network)),
        _ => {}
    }
}
