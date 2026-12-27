//! Links the badge state to its scene: touches and buttons in, effects out.

use alloc::collections::VecDeque;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

use log::error;
use slint::{
    ComponentHandle, LogicalPosition, ModelRc, PhysicalSize, PlatformError, SharedString, VecModel,
    Window,
    platform::{PointerEventButton, WindowEvent},
};

use super::browse::ScrollEdge;
use super::gesture::{Gesture, Recognizer, STILL_PX};
use super::memory::{Memory, Notes};
use super::messages::{Alert, Ask, Conversation, Failure, FromPhone, Kind, Message, Waiting};
use super::network::{Action as UpdateAction, Line, NetworkView, Radio};
use super::state::{Badge, Button, Effect, NEW_CONVERSATION, Screen, View};
use super::text::{printable, title};
use crate::touch;

mod ui {
    include!(concat!(env!("OUT_DIR"), "/badge.rs"));
}
pub use ui::{BadgeScene, ConversationRow, Fault, MessageRow, Page, Request};

/// Side of the round screen, in pixels.
const SIZE: u32 = 466;
/// A content this close to an end is at that end.
const EDGE_PX: f32 = 3.0;
/// From this vertical distance, the scrolled area takes the finger from its lines.
const DRAG_PX: u16 = 8;

/// A touch on a line or a button of the scene.
enum Action {
    Choose(usize),
    AskForget,
    AnswerForget(bool),
    OpenWifi,
    OpenUpdate,
    OpenNetworks,
    Rescan,
    Pick(usize),
    ForgetNetwork,
    Key(SharedString),
    Erase,
    ToggleShown,
    Connect,
    Cancel,
    CheckUpdate,
    Install,
    OpenList,
    OpenWaiting(usize),
    PickChoice(usize),
    Decide(bool),
    ReadAll,
}

/// What the finger touches, from its press to its release.
struct Press {
    edge: ScrollEdge,
    scroll: f32,
    at: (u16, u16),
    /// How far the finger went from `at`, and how far up or down it is now.
    drift: u16,
    rise: u16,
    /// This press only stops a flung content.
    stopping: bool,
    /// What is under the finger changed since the press.
    stale: bool,
    held: bool,
}

impl Press {
    fn follow(&mut self, x: u16, y: u16) {
        self.rise = self.at.1.abs_diff(y);
        self.drift = self.drift.max(self.at.0.abs_diff(x)).max(self.rise);
    }

    /// Whether this touch may no longer activate a line or a button.
    fn inert(&self) -> bool {
        self.stopping || self.stale
    }

    /// The gesture that counts: an inert touch neither taps nor holds.
    fn counts(&self, gesture: Option<Gesture>) -> Option<Gesture> {
        gesture.filter(|g| !(self.inert() && matches!(g, Gesture::Tap(..) | Gesture::Hold(..))))
    }

    /// Whether Slint sees the release, which clicks what is under the finger unless the
    /// scrolled area has taken it.
    fn releases(&self, gesture: Option<Gesture>, scrolled: bool, page: Page) -> bool {
        if self.stale {
            false
        } else if self.stopping {
            // A drag may fling again.
            scrolled && self.rise > DRAG_PX
        } else {
            // A long press says the answer again; anywhere else it is a slow tap.
            let slow_tap = self.held && self.drift <= STILL_PX && page != Page::Answer;
            scrolled || slow_tap || matches!(gesture, Some(Gesture::Tap(..)))
        }
    }
}

/// Whether the scrolled content moved by itself at the last turn of the loop. A turn, not a
/// duration: a frame of the board lasts longer than any short window.
#[derive(Default)]
struct Motion {
    scroll: f32,
    observed_ms: u64,
    moving: bool,
}

impl Motion {
    /// `step` comes several times per turn, at the same time: only the first one tells.
    fn observe(&mut self, now_ms: u64, scroll: f32, touched: bool) {
        if now_ms != self.observed_ms {
            self.moving = !touched && scroll != self.scroll;
            self.scroll = scroll;
            self.observed_ms = now_ms;
        }
    }

    fn flung(&self) -> bool {
        self.moving
    }
}

/// What a turn changed in the alert.
#[derive(Default)]
struct RequestChange {
    /// It is read from the top again.
    renewed: bool,
    /// What is under the finger changed.
    changed: bool,
    /// Only its title is new.
    retitled: bool,
}

/// What the scene draws now, to redraw and to scroll back only when it changes.
#[derive(Default)]
struct Shown {
    screen: Option<(Screen, bool)>,
    answer: String,
    current: Option<String>,
    conversations: Vec<Conversation>,
    messages: Vec<Message>,
    networks: Vec<Line>,
    waiting: Vec<Waiting>,
    request: RequestShown,
    /// Counts the new contents, so that the end of one is never read on another.
    content: u32,
}

/// What the scene shows of the alert.
#[derive(Default)]
struct RequestShown {
    alert: Option<(String, Ask)>,
    title: String,
    note: &'static str,
    locked: bool,
    done: bool,
}

/// What a turn changed in the lists.
#[derive(Default)]
struct Lists {
    /// The visible one has another content.
    renewed: bool,
    /// Lines were built again.
    rebuilt: bool,
}

pub struct BadgeApp {
    ui: BadgeScene,
    badge: Badge,
    recognizer: Recognizer,
    actions: Rc<RefCell<VecDeque<Action>>>,
    press: Option<Press>,
    motion: Motion,
    /// The touch that woke the badge does nothing else, up to its release.
    swallowing: bool,
    /// The charge in percent, once read.
    battery: Option<u8>,
    usb: bool,
    shown: Shown,
    /// The permission is read in its scrolled page.
    reading: bool,
    /// The last content that the loop has drawn.
    drawn: u32,
}

impl BadgeApp {
    /// Builds and shows the scene. The caller installs the Slint platform first.
    // Called once at start-up; the large frame is the generated scene's.
    #[allow(clippy::large_stack_frames)]
    pub fn new(
        now_ms: u64,
        memory: &Memory,
        radio: Rc<dyn Radio>,
    ) -> Result<BadgeApp, PlatformError> {
        let ui = BadgeScene::new()?;
        let actions = Rc::new(RefCell::new(VecDeque::new()));
        wire(&ui, &actions);
        ui.window().set_size(PhysicalSize::new(SIZE, SIZE));
        ui.show()?;
        let mut badge = Badge::new(now_ms, memory);
        badge.set_radio(radio);
        let mut app = BadgeApp {
            ui,
            badge,
            recognizer: Recognizer::default(),
            actions,
            press: None,
            motion: Motion::default(),
            swallowing: false,
            battery: None,
            usb: false,
            shown: Shown::default(),
            reading: false,
            drawn: 0,
        };
        app.sync(now_ms);
        Ok(app)
    }

    /// See `Badge::woken_by_pwr`.
    pub fn woken_by_pwr(&mut self, opened_ms: u64) {
        self.badge.woken_by_pwr(opened_ms);
        self.sync(opened_ms);
    }

    pub fn window(&self) -> &Window {
        self.ui.window()
    }

    /// The scene itself, for the tests of what it embeds.
    pub fn scene(&self) -> &BadgeScene {
        &self.ui
    }

    pub fn touch(&mut self, now_ms: u64, event: touch::Event) {
        if matches!(event, touch::Event::Press(..)) && self.wakes(now_ms) {
            self.swallowing = true;
            self.recognizer.touch(now_ms, &touch::Event::Cancel);
        }
        if self.swallowing {
            self.swallowing = !matches!(event, touch::Event::Release(..) | touch::Event::Cancel);
        } else {
            self.follow(now_ms, event);
        }
        self.sync(now_ms);
    }

    /// Every press postpones sleep, and tells whether the badge was asleep.
    fn wakes(&mut self, now_ms: u64) -> bool {
        self.badge.tick(now_ms);
        let slept = self.asleep();
        self.badge.wake(now_ms);
        slept
    }

    fn follow(&mut self, now_ms: u64, event: touch::Event) {
        match event {
            touch::Event::Press(x, y) => self.press = Some(self.pressed((x, y))),
            touch::Event::Move(x, y) | touch::Event::Release(x, y) => {
                if let Some(press) = self.press.as_mut() {
                    press.follow(x, y);
                }
            }
            touch::Event::Cancel => {}
        }
        let ends = matches!(event, touch::Event::Release(..) | touch::Event::Cancel);
        let recognized = self.recognizer.touch(now_ms, &event);
        let gesture = self.press.as_ref().and_then(|p| p.counts(recognized));
        self.point(event, gesture);
        self.apply(now_ms, gesture);
        if ends {
            self.press = None;
            // What the finger moved is not a fling yet.
            self.motion.scroll = self.ui.get_scroll();
        }
    }

    fn pressed(&self, at: (u16, u16)) -> Press {
        Press {
            edge: self.scroll_edge(),
            scroll: self.ui.get_scroll(),
            at,
            drift: 0,
            rise: 0,
            stopping: self.motion.flung(),
            stale: false,
            held: false,
        }
    }

    /// Gives the event to Slint, a release that must activate nothing as a cancel.
    fn point(&mut self, event: touch::Event, gesture: Option<Gesture>) {
        let releases = self.press.as_ref().is_some_and(|press| {
            let scrolled = press.scroll != self.ui.get_scroll();
            press.releases(gesture, scrolled, self.ui.get_page())
        });
        let event = match event {
            touch::Event::Release(..) if !releases => touch::Event::Cancel,
            event => event,
        };
        if let Err(err) = dispatch_touch(self.ui.window(), event) {
            error!("Slint: pointer dispatch failed: {err}");
        }
    }

    /// The gesture first, then what the scene reports.
    fn apply(&mut self, now_ms: u64, gesture: Option<Gesture>) {
        if let (Some(gesture), Some(press)) = (gesture, self.press.as_ref()) {
            self.badge.gesture(now_ms, &gesture, press.edge);
        }
        loop {
            // The borrow ends here: an action can change the scene.
            let action = self.actions.borrow_mut().pop_front();
            match action {
                Some(Action::Choose(row)) => self.badge.choose(now_ms, row),
                Some(Action::AskForget) => self.badge.ask_forget(now_ms),
                Some(Action::AnswerForget(yes)) => self.badge.answer_forget(now_ms, yes),
                Some(Action::OpenWifi) => self.badge.open_wifi(now_ms),
                Some(Action::OpenUpdate) => self.badge.open_update(now_ms),
                Some(Action::OpenNetworks) => self.badge.open_networks(now_ms),
                Some(Action::Rescan) => self.badge.rescan(now_ms),
                Some(Action::Pick(row)) => self.badge.pick(now_ms, row),
                Some(Action::ForgetNetwork) => self.badge.forget_network(now_ms),
                Some(Action::Key(text)) => self.badge.key(now_ms, &text),
                Some(Action::Erase) => self.badge.erase(now_ms),
                Some(Action::ToggleShown) => self.badge.toggle_shown(now_ms),
                Some(Action::Connect) => self.badge.connect(now_ms),
                Some(Action::Cancel) => self.badge.cancel(now_ms),
                Some(Action::CheckUpdate) => self.badge.check_update(now_ms),
                Some(Action::Install) => self.badge.install(now_ms),
                Some(Action::OpenList) => self.badge.open_list(now_ms),
                Some(Action::OpenWaiting(row)) => self.badge.open_waiting(now_ms, row),
                Some(Action::PickChoice(row)) => self.badge.pick_choice(now_ms, row),
                Some(Action::Decide(allow)) => self.badge.decide(now_ms, allow),
                // The next `sync` shows the page.
                Some(Action::ReadAll) => self.reading = true,
                None => break,
            }
        }
    }

    fn scroll_edge(&self) -> ScrollEdge {
        let scrolled = -self.ui.get_scroll();
        ScrollEdge {
            top: scrolled <= EDGE_PX,
            bottom: scrolled >= self.ui.get_scroll_max() - EDGE_PX,
        }
    }

    /// See `Badge::open_alert`.
    pub fn open_alert(&mut self, now_ms: u64) {
        self.badge.open_alert(now_ms);
        self.sync(now_ms);
    }

    /// See `Badge::pick_choice`.
    pub fn pick_choice(&mut self, now_ms: u64, choice: usize) {
        self.badge.pick_choice(now_ms, choice);
        self.sync(now_ms);
    }

    /// See `Badge::decide`.
    pub fn decide(&mut self, now_ms: u64, allow: bool) {
        self.badge.decide(now_ms, allow);
        self.sync(now_ms);
    }

    /// See `Badge::open_waiting`.
    pub fn open_waiting(&mut self, now_ms: u64, row: usize) {
        self.badge.open_waiting(now_ms, row);
        self.sync(now_ms);
    }

    /// See `Badge::read_to_end`.
    pub fn read_to_end(&mut self, now_ms: u64) {
        self.badge.read_to_end(now_ms);
        self.sync(now_ms);
    }

    pub fn button(&mut self, now_ms: u64, button: Button) {
        self.badge.button(now_ms, button);
        self.sync(now_ms);
    }

    pub fn phone(&mut self, now_ms: u64, message: FromPhone) {
        self.badge.phone(now_ms, cleaned(message));
        self.sync(now_ms);
    }

    /// A pairing with a phone succeeded. Without this call, the badge stays unpaired.
    pub fn bonded(&mut self, now_ms: u64) {
        self.badge.bonded(now_ms);
        self.sync(now_ms);
    }

    /// No take nor call: the flash may be written.
    pub fn quiet(&self) -> bool {
        self.badge.quiet()
    }

    /// What the flash must now keep, when it changed. Never during a call nor a take.
    pub fn take_notes(&mut self) -> Option<Notes> {
        self.badge.take_notes()
    }

    pub fn level(&mut self, now_ms: u64, level: f32) {
        self.badge.level(now_ms, level);
        self.sync(now_ms);
    }

    /// See `Badge::playing`.
    pub fn playing(&mut self, now_ms: u64, on: bool) {
        // `step` draws what it changes.
        self.badge.playing(now_ms, on);
    }

    /// See `Badge::sounding`.
    pub fn sounding(&mut self, now_ms: u64, on: bool) {
        self.badge.sounding(now_ms, on);
    }

    pub fn power(&mut self, now_ms: u64, percent: Option<u8>, usb: bool) {
        self.battery = percent;
        self.usb = usb;
        self.badge.set_usb(now_ms, usb);
        self.sync(now_ms);
    }

    /// One turn of the loop. Gives the effects one at a time, until `None`.
    pub fn step(&mut self, now_ms: u64) -> Option<Effect> {
        slint::platform::update_timers_and_animations();
        let scroll = self.ui.get_scroll();
        self.motion.observe(now_ms, scroll, self.press.is_some());
        self.badge.tick(now_ms);
        self.hold(now_ms);
        self.sync(now_ms);
        self.watch_end(now_ms);
        self.badge.take_effect()
    }

    fn hold(&mut self, now_ms: u64) {
        let Some(gesture) = self.recognizer.tick(now_ms) else {
            return;
        };
        let Some(press) = self.press.as_mut() else {
            return;
        };
        press.held = true;
        let gesture = press.counts(Some(gesture));
        self.apply(now_ms, gesture);
    }

    /// The loop has drawn the scene: what it holds now is laid out.
    pub fn drawn(&mut self) {
        self.drawn = self.shown.content;
    }

    /// Tells the badge once the end of a permission is on screen. A content counts once it has
    /// been drawn: a loop can step several times before that.
    fn watch_end(&mut self, now_ms: u64) {
        if self.drawn != self.shown.content
            || self.ui.get_page() != Page::Permission
            || self.ui.get_can_allow()
        {
            return;
        }
        let end = if self.reading {
            // The page never fits: no scroll to do means that it is not laid out.
            self.ui.get_scroll_max() > 0.0 && self.scroll_edge().bottom
        } else {
            self.ui.get_permission_fits()
        };
        if end {
            self.badge.read_to_end(now_ms);
            self.sync(now_ms);
        }
    }

    pub fn asleep(&self) -> bool {
        self.badge.screen() == Screen::Asleep
    }

    /// Copies the view into the scene. Slint ignores a value that did not change.
    fn sync(&mut self, now_ms: u64) {
        let screen = self.badge.screen();
        let ready = self.badge.answer_ready();
        let view = self.badge.view(now_ms);
        let ui = &self.ui;
        let asked = self.shown.request(&view);
        self.reading &= !asked.renewed && screen == Screen::Permission;
        // Another page of the same request starts at its top too.
        let turned = ui.get_reading() != self.reading;
        let lists = self.shown.lists(ui, &view);
        let answered = self.shown.answer(ui, view.text);
        let opened = self.shown.opens((screen, view.confirm_forget));
        let renewed = lists.renewed || answered || opened || asked.renewed || turned;
        let notice = notice(screen, &view, ready);
        let network = self.badge.network_view();
        let relisted = screen == Screen::Networks && self.shown.networks(ui, &network.lines);
        if let Some(press) = self.press.as_mut() {
            press.stale |=
                renewed || asked.changed || lists.rebuilt || relisted || ui.get_notice() != notice;
        }
        show_state(ui, screen, &view);
        show_texts(ui, &view);
        show_network(ui, network);
        show_request(ui, &view, opened || asked.renewed || asked.retitled);
        ui.set_reading(self.reading);
        ui.set_battery(self.battery_text());
        ui.set_notice(notice.into());
        if renewed {
            self.scroll_to_top();
        }
    }

    fn scroll_to_top(&mut self) {
        self.shown.content = self.shown.content.wrapping_add(1);
        self.ui.set_scroll(0.0);
        self.motion.scroll = 0.0;
    }

    fn battery_text(&self) -> SharedString {
        let Some(percent) = self.battery else {
            return SharedString::new();
        };
        let charging = if self.usb { ", en charge" } else { "" };
        format!("{percent} %{charging}").into()
    }
}

impl Shown {
    /// Gives the scene a new list of networks, and tells whether it changed.
    fn networks(&mut self, ui: &BadgeScene, lines: &[Line]) -> bool {
        if self.networks == lines {
            return false;
        }
        self.networks = lines.to_vec();
        let rows: Vec<ConversationRow> = lines
            .iter()
            .map(|line| ConversationRow {
                title: line.name.as_str().into(),
                sub: line.sub.into(),
                selected: line.joined,
            })
            .collect();
        ui.set_networks(ModelRc::new(VecModel::from(rows)));
        true
    }

    /// What changed of the alert. A new content and a new note are read from the top.
    fn request(&mut self, view: &View<'_>) -> RequestChange {
        let shown = &mut self.request;
        let alert = view.alert.map(|alert| (alert.id.as_str(), &alert.ask));
        let content = shown.alert.as_ref().map(|(id, ask)| (id.as_str(), ask));
        let mut change = RequestChange::default();
        if alert != content {
            change.renewed = true;
            shown.alert = alert.map(|(id, ask)| (String::from(id), ask.clone()));
        }
        let title = view.alert.map_or("", |alert| alert.title.as_str());
        if shown.title != title {
            change.retitled = true;
            shown.title = String::from(title);
        }
        change.renewed |= view.alert_note != shown.note && !view.alert_note.is_empty();
        let done = view.answered.is_some();
        change.renewed |= done != shown.done;
        change.changed =
            view.alert_note != shown.note || view.alert_locked != shown.locked || change.renewed;
        shown.note = view.alert_note;
        shown.locked = view.alert_locked;
        shown.done = done;
        change
    }

    /// Gives the scene new lists when they changed.
    fn lists(&mut self, ui: &BadgeScene, view: &View<'_>) -> Lists {
        let first = self.screen.is_none();
        let mut lists = Lists::default();
        let listed = first || self.conversations != view.conversations;
        let current = view.current.map(String::from);
        if listed || self.current != current {
            // Another current conversation only marks another line.
            lists.renewed |= listed && ui.get_page() == Page::Conversations;
            lists.rebuilt = true;
            self.conversations = view.conversations.to_vec();
            self.current = current;
            ui.set_conversations(rows(&self.conversations, self.current.as_deref()));
        }
        if first || self.messages != view.messages {
            lists.renewed |= ui.get_page() == Page::Messages;
            lists.rebuilt = true;
            self.messages = view.messages.to_vec();
            ui.set_messages(bubbles(&self.messages));
        }
        if first || self.waiting != view.waiting {
            lists.renewed |= ui.get_page() == Page::Conversations;
            lists.rebuilt = true;
            self.waiting = view.waiting.to_vec();
            ui.set_waiting(waiting_rows(&self.waiting));
        }
        lists
    }

    /// Takes the answer, and tells whether it is new on the visible page.
    fn answer(&mut self, ui: &BadgeScene, text: &str) -> bool {
        if self.answer == text {
            return false;
        }
        self.answer = String::from(text);
        ui.set_answer(text.into());
        ui.get_page() == Page::Answer
    }

    fn opens(&mut self, screen: (Screen, bool)) -> bool {
        self.screen.replace(screen) != Some(screen)
    }
}

fn show_state(ui: &BadgeScene, screen: Screen, view: &View<'_>) {
    ui.set_page(page(screen));
    if let Screen::Failure(failure) = screen {
        ui.set_fault(fault(failure));
    }
    ui.set_offline(view.offline);
    ui.set_cancelled(view.cancelled);
    ui.set_level(view.level);
    ui.set_cut(view.cut);
    ui.set_muted(view.muted);
    ui.set_speaking(view.speaking);
    // A phone that can say the answer on demand stays silent until then.
    ui.set_discreet(view.can_replay && !view.offline);
    ui.set_confirm(view.confirm_forget);
}

fn show_texts(ui: &BadgeScene, view: &View<'_>) {
    ui.set_heading(view.title.into());
    ui.set_question(view.heard.into());
    let seconds = view.listening_ms / 1_000;
    ui.set_elapsed(format!("{}:{:02}", seconds / 60, seconds % 60).into());
    let code = view
        .pairing_code
        .map(|code| format!("{:03} {:03}", code / 1_000, code % 1_000));
    ui.set_code(code.unwrap_or_default().into());
    let link = if view.offline {
        "hors ligne"
    } else {
        "connecté"
    };
    let phone = match view.phone_name {
        "" => String::from(link),
        name => format!("{name}, {link}"),
    };
    ui.set_phone(phone.into());
}

fn show_network(ui: &BadgeScene, view: NetworkView) {
    ui.set_wifi_row(view.wifi_row.into());
    ui.set_update_row(view.update_row.into());
    ui.set_network_note(view.note.into());
    ui.set_can_forget(view.can_forget);
    ui.set_network_name(view.ssid.into());
    ui.set_password(view.password.into());
    ui.set_password_shown(view.shown);
    ui.set_password_note(view.password_note.into());
    ui.set_password_failed(view.password_failed);
    ui.set_can_connect(view.can_connect);
    ui.set_version(view.version.into());
    ui.set_headline(view.headline.into());
    ui.set_detail(view.detail.into());
    ui.set_failed(view.failed);
    ui.set_percent(view.percent.map_or(-1, i32::from));
    ui.set_action(match view.action {
        UpdateAction::None => 0,
        UpdateAction::Check => 1,
        UpdateAction::Install => 2,
        UpdateAction::Retry => 3,
    });
    ui.set_offers_networks(view.offers_networks);
}

fn show_request(ui: &BadgeScene, view: &View<'_>, fill: bool) {
    ui.set_awaited(awaited(view.waiting_count).into());
    ui.set_locked(view.alert_locked);
    ui.set_allowable(view.allowable);
    ui.set_can_allow(view.can_allow);
    let (done, detail) = view.answered.map_or(("", ""), |chosen| done(view, chosen));
    ui.set_done_title(done.into());
    ui.set_done_text(detail.into());
    // Its place is in the page, not over it.
    ui.set_request_note(view.alert_note.into());
    // Its texts and rows are copied only when they or their page changed.
    if let Some(alert) = view.alert.filter(|_| fill) {
        show_ask(ui, alert);
    }
}

/// What the request says, on the page that shows it.
fn show_ask(ui: &BadgeScene, alert: &Alert) {
    let (request, title, text) = match &alert.ask {
        Ask::Question { text, .. } => (Request::Question, &alert.title, text),
        // Once opened, the tool is what the decision is about.
        Ask::Permission { tool, text, .. } if ui.get_page() == Page::Permission => {
            (Request::Permission, tool, text)
        }
        Ask::Permission { text, .. } => (Request::Permission, &alert.title, text),
        Ask::Message { text, .. } => (Request::Message, &alert.title, text),
    };
    ui.set_request(request);
    ui.set_request_title(title.as_str().into());
    ui.set_request_text(text.as_str().into());
    show_choices(ui, &alert.ask);
}

fn show_choices(ui: &BadgeScene, ask: &Ask) {
    let Ask::Question {
        index,
        count,
        choices,
        ..
    } = ask
    else {
        return;
    };
    let progress = if *count > 1 {
        format!("Question {} sur {count}", u16::from(*index) + 1)
    } else {
        String::new()
    };
    ui.set_progress(progress.into());
    let rows: Vec<_> = choices
        .iter()
        .map(|choice| ConversationRow {
            title: choice.label.as_str().into(),
            sub: choice.detail.as_str().into(),
            selected: false,
        })
        .collect();
    ui.set_choices(ModelRc::new(VecModel::from(rows)));
}

/// The title and the detail of the screen that closes a request.
fn done<'a>(view: &View<'a>, chosen: &'a str) -> (&'a str, &'a str) {
    let tool = match view.alert.map(|alert| &alert.ask) {
        Some(Ask::Permission { tool, .. }) => tool.as_str(),
        _ => "",
    };
    match view.alert_note {
        "Autorisé" => ("Action autorisée", tool),
        "Refusé" => ("Action refusée", tool),
        "Déjà traité" => ("Déjà traité", "Tu as répondu depuis Open WebUI."),
        "Réponse envoyée" => ("Réponse envoyée", chosen),
        failure => (failure, ""),
    }
}

fn awaited(count: u16) -> String {
    match count {
        0 => String::new(),
        count => format!("{count} en attente"),
    }
}

fn waiting_rows(waiting: &[Waiting]) -> ModelRc<ConversationRow> {
    let rows: Vec<_> = waiting
        .iter()
        .map(|line| ConversationRow {
            title: line.title.as_str().into(),
            sub: match line.kind {
                Kind::Question => "Question en attente",
                Kind::Permission => "À autoriser",
                Kind::Message => "Nouveau message",
            }
            .into(),
            selected: false,
        })
        .collect();
    ModelRc::new(VecModel::from(rows))
}

/// The pill over a consulted screen.
fn notice(screen: Screen, view: &View<'_>, ready: bool) -> &'static str {
    let consulted = matches!(
        screen,
        Screen::Conversations
            | Screen::Messages
            | Screen::Settings
            | Screen::Networks
            | Screen::Update
    );
    if !consulted || view.confirm_forget {
        ""
    } else if ready {
        "Réponse prête"
    } else if view.muted && view.main == Screen::Working {
        "Sans la voix"
    } else {
        ""
    }
}

fn rows(conversations: &[Conversation], current: Option<&str>) -> ModelRc<ConversationRow> {
    let new = ConversationRow {
        title: NEW_CONVERSATION.into(),
        sub: SharedString::new(),
        selected: current.is_none(),
    };
    let listed = conversations.iter().map(|conversation| {
        let selected = current == Some(conversation.id.as_str());
        let sub = if selected {
            format!("Actuelle, {}", conversation.when.to_lowercase())
        } else {
            conversation.when.clone()
        };
        ConversationRow {
            title: conversation.title.as_str().into(),
            sub: sub.into(),
            selected,
        }
    });
    let rows: Vec<_> = core::iter::once(new).chain(listed).collect();
    ModelRc::new(VecModel::from(rows))
}

fn bubbles(messages: &[Message]) -> ModelRc<MessageRow> {
    let rows: Vec<_> = messages
        .iter()
        .map(|message| MessageRow {
            mine: message.mine,
            text: message.text.as_str().into(),
        })
        .collect();
    ModelRc::new(VecModel::from(rows))
}

/// The texts of a message, made drawable.
// The lint measures a few strings and a vector, as for `FromPhone` itself.
#[allow(clippy::large_stack_frames)]
fn cleaned(message: FromPhone) -> FromPhone {
    match message {
        FromPhone::Phone { name, can_replay } => FromPhone::Phone {
            name: printable(&name),
            can_replay,
        },
        FromPhone::Current { id, title: name } => FromPhone::Current {
            id,
            title: title(&name),
        },
        FromPhone::Conversations(mut list) => {
            for conversation in &mut list {
                conversation.title = title(&conversation.title);
                conversation.when = printable(&conversation.when);
            }
            FromPhone::Conversations(list)
        }
        FromPhone::Messages(mut list) => {
            for message in &mut list {
                message.text = printable(&message.text);
            }
            FromPhone::Messages(list)
        }
        FromPhone::Understood(turn, text) => FromPhone::Understood(turn, printable(&text)),
        FromPhone::Answer { turn, text, cut } => FromPhone::Answer {
            turn,
            text: printable(&text),
            cut,
        },
        FromPhone::Alert(alert) => FromPhone::Alert(cleaned_alert(alert)),
        FromPhone::Waiting { mut items, count } => {
            items.iter_mut().for_each(clean_line);
            FromPhone::Waiting { items, count }
        }
        other => other,
    }
}

fn clean_line(line: &mut Waiting) {
    line.title = title(&line.title);
    line.text = printable(&line.text);
}

/// A permission is left as it is: the badge shows it exactly, and must see what it cannot.
fn cleaned_alert(mut alert: Alert) -> Alert {
    alert.title = title(&alert.title);
    match &mut alert.ask {
        Ask::Question { text, choices, .. } => {
            *text = printable(text);
            for choice in choices {
                choice.label = printable(&choice.label);
                choice.detail = printable(&choice.detail);
            }
        }
        Ask::Message { text, .. } => *text = printable(text),
        Ask::Permission { .. } => {}
    }
    alert
}

fn page(screen: Screen) -> Page {
    match screen {
        Screen::Home => Page::Home,
        Screen::Listening => Page::Listening,
        Screen::Working => Page::Working,
        Screen::Answer => Page::Answer,
        Screen::Failure(_) => Page::Failure,
        Screen::Approval => Page::Approval,
        Screen::Pairing => Page::Pairing,
        Screen::Conversations => Page::Conversations,
        Screen::Messages => Page::Messages,
        Screen::Settings => Page::Settings,
        Screen::Networks => Page::Networks,
        Screen::Password => Page::Password,
        Screen::Update => Page::Update,
        Screen::Alert => Page::Alert,
        Screen::Question => Page::Question,
        Screen::Permission => Page::Permission,
        Screen::Asleep => Page::Asleep,
    }
}

fn fault(failure: Failure) -> Fault {
    match failure {
        Failure::PhoneMissing => Fault::PhoneMissing,
        Failure::NoNetwork => Fault::NoNetwork,
        Failure::LinkLost => Fault::LinkLost,
        Failure::VoiceUnavailable => Fault::VoiceUnavailable,
        Failure::NotUnderstood => Fault::NotUnderstood,
        Failure::ModelFailed => Fault::ModelFailed,
        Failure::SessionExpired => Fault::SessionExpired,
        Failure::BadgeOutdated => Fault::BadgeOutdated,
        Failure::PhoneOutdated => Fault::PhoneOutdated,
    }
}

fn wire(ui: &BadgeScene, actions: &Rc<RefCell<VecDeque<Action>>>) {
    let queue = actions.clone();
    ui.on_chosen(move |row| {
        queue.borrow_mut().push_back(Action::Choose(row as usize));
    });
    let queue = actions.clone();
    ui.on_forget(move || queue.borrow_mut().push_back(Action::AskForget));
    let queue = actions.clone();
    ui.on_forgetting(move |yes| queue.borrow_mut().push_back(Action::AnswerForget(yes)));
    let queue = actions.clone();
    ui.on_open_wifi(move || queue.borrow_mut().push_back(Action::OpenWifi));
    let queue = actions.clone();
    ui.on_open_update(move || queue.borrow_mut().push_back(Action::OpenUpdate));
    let queue = actions.clone();
    ui.on_open_networks(move || queue.borrow_mut().push_back(Action::OpenNetworks));
    let queue = actions.clone();
    ui.on_rescan(move || queue.borrow_mut().push_back(Action::Rescan));
    let queue = actions.clone();
    ui.on_forget_network(move || queue.borrow_mut().push_back(Action::ForgetNetwork));
    let queue = actions.clone();
    ui.on_erase(move || queue.borrow_mut().push_back(Action::Erase));
    let queue = actions.clone();
    ui.on_toggle_shown(move || queue.borrow_mut().push_back(Action::ToggleShown));
    let queue = actions.clone();
    ui.on_connect(move || queue.borrow_mut().push_back(Action::Connect));
    let queue = actions.clone();
    ui.on_cancel(move || queue.borrow_mut().push_back(Action::Cancel));
    let queue = actions.clone();
    ui.on_check_update(move || queue.borrow_mut().push_back(Action::CheckUpdate));
    let queue = actions.clone();
    ui.on_install(move || queue.borrow_mut().push_back(Action::Install));
    let queue = actions.clone();
    ui.on_picked(move |row| queue.borrow_mut().push_back(Action::Pick(row as usize)));
    let queue = actions.clone();
    ui.on_key(move |text| queue.borrow_mut().push_back(Action::Key(text)));
    let queue = actions.clone();
    ui.on_open_waiting(move || queue.borrow_mut().push_back(Action::OpenList));
    let queue = actions.clone();
    ui.on_waiting_chosen(move |row| {
        queue
            .borrow_mut()
            .push_back(Action::OpenWaiting(row as usize));
    });
    let queue = actions.clone();
    ui.on_picked_choice(move |row| {
        queue
            .borrow_mut()
            .push_back(Action::PickChoice(row as usize));
    });
    let queue = actions.clone();
    ui.on_decided(move |allow| queue.borrow_mut().push_back(Action::Decide(allow)));
    let queue = actions.clone();
    ui.on_read_all(move || queue.borrow_mut().push_back(Action::ReadAll));
}

fn dispatch_touch(window: &Window, event: touch::Event) -> Result<(), PlatformError> {
    let position = |x, y| LogicalPosition::new(f32::from(x), f32::from(y));
    let button = PointerEventButton::Left;
    let pointer_event = match event {
        touch::Event::Press(x, y) => WindowEvent::PointerPressed {
            position: position(x, y),
            button,
        },
        touch::Event::Move(x, y) => WindowEvent::PointerMoved {
            position: position(x, y),
        },
        touch::Event::Release(x, y) => WindowEvent::PointerReleased {
            position: position(x, y),
            button,
        },
        touch::Event::Cancel => WindowEvent::PointerExited,
    };
    window.dispatch_event_with_result(pointer_event)?;
    if matches!(event, touch::Event::Release(..)) {
        window.dispatch_event_with_result(WindowEvent::PointerExited)?;
    }
    Ok(())
}
