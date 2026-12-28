//! The loop of the badge page: what the page does goes to `BadgeApp`, its effects go to the
//! phone, the phone's messages come back, and the scene is drawn.

use std::rc::Rc;

use board_model::{
    badge::{
        app::{BadgeApp, Fault, Page},
        memory::Memory,
        messages::{FromPhone, ToPhone, Turn},
        speaker::Chime,
        state::{Button, Effect},
    },
    touch,
};
use slint::{
    PlatformError,
    platform::software_renderer::{MinimalSoftwareWindow, Rgb565Pixel},
};

use super::{
    phone::{FakePhone, Phone},
    relay::RelayPhone,
};
use crate::{
    screen::{CLOCK_MS, SIZE, new_window, render},
    sim::{Saved, Scenario, SimBoard, SimRadio},
};

/// The battery until the page sets it.
const BATTERY_PERCENT: u8 = 82;

/// The phone on the other side of the link.
// One value lives in the page, and the size of the fictitious one costs nothing.
#[allow(clippy::large_enum_variant)]
enum Handset {
    Fake(FakePhone),
    Relay(RelayPhone),
}

impl Phone for Handset {
    fn send(&mut self, now_ms: u64, message: ToPhone) {
        match self {
            Handset::Fake(phone) => phone.send(now_ms, message),
            Handset::Relay(phone) => phone.send(now_ms, message),
        }
    }

    fn poll(&mut self, now_ms: u64) -> Option<FromPhone> {
        match self {
            Handset::Fake(phone) => phone.poll(now_ms),
            Handset::Relay(phone) => phone.poll(now_ms),
        }
    }
}

pub struct Runtime {
    app: BadgeApp,
    /// The simulated board behind the Wi-Fi and update pages.
    board: SimBoard,
    phone: Handset,
    /// Battery and USB, then earphones and loudspeaker, as the page last set them.
    power: (u8, bool),
    output: (bool, bool),
    window: Rc<MinimalSoftwareWindow>,
    pixels: Vec<Rgb565Pixel>,
    rgba: Vec<u8>,
    now_ms: u64,
    beep: bool,
    /// The black image of the sleeping badge has been sent.
    black_sent: bool,
}

impl Runtime {
    pub fn new(now_ms: u64) -> Result<Runtime, PlatformError> {
        let runtime = Runtime::with(now_ms, Saved::default())?;
        runtime.board.set_scenario(Scenario::NewVersion);
        Ok(runtime)
    }

    fn with(now_ms: u64, saved: Saved) -> Result<Runtime, PlatformError> {
        CLOCK_MS.set(now_ms);
        let window = new_window();
        // The page starts with its phone already associated.
        let memory = Memory {
            bond: Some([0; 40]),
            ..Memory::default()
        };
        let board = SimBoard::new(saved, now_ms);
        let mut app = BadgeApp::new(now_ms, &memory, Rc::new(SimRadio(board.clone())))?;
        app.power(now_ms, Some(BATTERY_PERCENT), false);
        Ok(Runtime {
            app,
            board,
            phone: Handset::Fake(FakePhone::new(now_ms)),
            power: (BATTERY_PERCENT, false),
            output: (true, false),
            window,
            pixels: vec![Rgb565Pixel(0); SIZE * SIZE],
            rgba: vec![255; SIZE * SIZE * 4],
            now_ms,
            beep: false,
            black_sent: false,
        })
    }

    /// One turn of the loop. Gives the RGBA image when the screen changed.
    pub fn frame(&mut self, now_ms: u64) -> Option<&[u8]> {
        self.now_ms = now_ms.max(self.now_ms);
        CLOCK_MS.set(self.now_ms);
        self.board.advance(self.now_ms);
        if self.board.restart_due() {
            self.restart();
        }
        self.exchange();
        if self.app.asleep() {
            return self.black_frame();
        }
        self.black_sent = false;
        let drawn = render(&self.window, &mut self.pixels, &mut self.rgba);
        self.app.drawn();
        drawn.then_some(&self.rgba[..])
    }

    /// The restart that ends an install: a new badge over what the board kept.
    fn restart(&mut self) {
        // A scene that cannot be built leaves the old badge, as a board that fails to start.
        let Ok(mut next) = Runtime::with(self.now_ms, self.board.saved()) else {
            return;
        };
        next.board.set_scenario(Scenario::UpToDate);
        if matches!(self.phone, Handset::Relay(_)) {
            next.phone = Handset::Relay(RelayPhone::default());
        }
        next.power(self.power.0, self.power.1);
        next.output(self.output.0, self.output.1);
        *self = next;
    }

    /// Passes effects and messages both ways until neither side has more.
    fn exchange(&mut self) {
        let now = self.now_ms;
        loop {
            while let Some(effect) = self.app.step(now) {
                match effect {
                    Effect::Phone(message) => self.phone.send(now, message),
                    Effect::Chime(Chime::Open) => self.beep = true,
                    // The page plays the opening beep only.
                    Effect::Chime(_) => {}
                    // The simulated phone says the voice itself.
                    Effect::Hush => {}
                }
            }
            let Some(message) = self.phone.poll(now) else {
                return;
            };
            // Here the end of a pairing is always a success.
            let paired = message == FromPhone::PairingCode(None);
            self.app.phone(now, message);
            if paired {
                self.app.bonded(now);
            }
        }
    }

    fn black_frame(&mut self) -> Option<&[u8]> {
        if std::mem::replace(&mut self.black_sent, true) {
            return None;
        }
        for out in self.rgba.as_chunks_mut::<4>().0 {
            *out = [0, 0, 0, 255];
        }
        // The scene must be drawn whole again once the badge wakes.
        self.window.request_redraw();
        Some(&self.rgba)
    }

    /// A mouse or finger event: 0 down, 1 move, 2 up, 3 cancel.
    pub fn pointer(&mut self, kind: u8, x: f32, y: f32) {
        let at = |v: f32| v.clamp(0.0, (SIZE - 1) as f32) as u16;
        let event = match kind {
            0 => touch::Event::Press(at(x), at(y)),
            1 => touch::Event::Move(at(x), at(y)),
            2 => touch::Event::Release(at(x), at(y)),
            _ => touch::Event::Cancel,
        };
        self.app.touch(self.now_ms, event);
    }

    pub fn press(&mut self, boot: bool) {
        let button = if boot { Button::Boot } else { Button::Pwr };
        self.app.press(self.now_ms, self.now_ms, button);
    }

    /// Microphone level, from 0.0 to 1.0.
    pub fn level(&mut self, level: f32) {
        self.app.level(self.now_ms, level);
    }

    pub fn power(&mut self, percent: u8, usb: bool) {
        self.power = (percent, usb);
        self.app.power(self.now_ms, Some(percent), usb);
    }

    /// A simulated fault, which the relay ignores.
    pub fn fault(&mut self, code: u8) {
        if let Handset::Fake(phone) = &mut self.phone {
            phone.fault(self.now_ms, code);
        }
    }

    /// A button of the alerts, which the relay ignores. See `FakePhone::alert`.
    pub fn alert(&mut self, kind: u8) {
        if let Handset::Fake(phone) = &mut self.phone {
            phone.alert(self.now_ms, kind);
        }
    }

    pub fn output(&mut self, ear: bool, speaker: bool) {
        self.output = (ear, speaker);
        match &mut self.phone {
            Handset::Fake(phone) => phone.output(self.now_ms, ear, speaker),
            Handset::Relay(phone) => phone.output(ear, speaker),
        }
    }

    pub fn voice(&self) -> &'static str {
        match &self.phone {
            Handset::Fake(phone) => phone.voice(),
            Handset::Relay(_) => "",
        }
    }

    /// Changes the phone. The badge starts over, so that neither conversations nor turn numbers
    /// mix, then gets back its power and its sound output.
    pub fn use_phone(&mut self, relay: bool) -> Result<(), PlatformError> {
        if relay == matches!(self.phone, Handset::Relay(_)) {
            return Ok(());
        }
        let mut next = Runtime::new(self.now_ms)?;
        if relay {
            next.phone = Handset::Relay(RelayPhone::default());
        }
        next.power(self.power.0, self.power.1);
        next.output(self.output.0, self.output.1);
        *self = next;
        Ok(())
    }

    fn relay(&mut self) -> Option<&mut RelayPhone> {
        match &mut self.phone {
            Handset::Relay(phone) => Some(phone),
            Handset::Fake(_) => None,
        }
    }

    pub fn relay_link(&mut self, open: bool) {
        if let Some(phone) = self.relay() {
            phone.link(open);
        }
    }

    pub fn relay_receive(&mut self, text: &str) -> bool {
        self.relay().is_some_and(|phone| phone.receive(text))
    }

    pub fn relay_take(&mut self) -> Option<String> {
        self.relay()?.take()
    }

    pub fn relay_turn(&mut self) -> Turn {
        self.relay().map_or(0, |phone| phone.turn())
    }

    /// Whether the microphone opened since the last call.
    pub fn take_beep(&mut self) -> bool {
        std::mem::take(&mut self.beep)
    }

    /// The name of the screen, as the validated mock-up writes it.
    pub fn status(&self) -> &'static str {
        let scene = self.app.scene();
        match scene.get_page() {
            Page::Home => "Accueil",
            Page::Listening => "Écoute",
            Page::Working => "Traitement",
            Page::Answer => "Réponse",
            Page::Failure => fault_name(scene.get_fault()),
            Page::Approval => "Validation",
            Page::Alert => "Alerte",
            Page::Question => "Question",
            Page::Permission => "Autorisation",
            Page::Pairing => "Association",
            Page::Conversations => "Conversations",
            Page::Messages => "Derniers messages",
            Page::Settings => "Réglages",
            Page::Networks => "Wi-Fi",
            Page::Password => "Mot de passe",
            Page::Update => "Mise à jour",
            Page::Asleep => "Veille",
        }
    }

    #[cfg(test)]
    fn scene(&self) -> &board_model::badge::app::BadgeScene {
        self.app.scene()
    }
}

fn fault_name(fault: Fault) -> &'static str {
    match fault {
        Fault::PhoneMissing => "Téléphone injoignable",
        Fault::NoNetwork => "Pas de réseau",
        Fault::LinkLost => "Bluetooth coupé",
        Fault::VoiceUnavailable => "Appel refusé",
        Fault::NotUnderstood => "Non compris",
        Fault::ModelFailed => "Échec du modèle",
        Fault::SessionExpired => "Session expirée",
        Fault::BadgeOutdated => "Badge à mettre à jour",
        Fault::PhoneOutdated => "RELAIS à mettre à jour",
    }
}

#[cfg(test)]
mod tests;
