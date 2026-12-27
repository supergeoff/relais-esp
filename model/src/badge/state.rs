//! State of the badge: buttons, phone messages, microphone level and time in, effects out.

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;

use super::alerts::Alerts;
use super::memory::{self, Memory, Notes};
use super::messages::{Alert, Conversation, Failure, FromPhone, Message, ToPhone, Turn, Waiting};
use super::network::Pages;
use super::speaker::Chime;

/// The microphone closes after this long without speech.
pub const SILENCE_MS: u64 = 20_000;
/// A phone that is still unreachable this long after PWR is missing.
pub const PHONE_TIMEOUT_MS: u64 = 10_000;
/// How long "Phrase annulée" stays.
pub const CANCELLED_NOTE_MS: u64 = 3_000;
/// Level from which the microphone hears speech.
pub const SPEECH_LEVEL: f32 = 0.05;
/// A speaker that still plays after this long no longer keeps the badge awake.
pub const PLAYING_LIMIT_MS: u64 = 10 * 60_000;

/// The number of the take that the wake by PWR opens: the first one of a start.
pub const WAKE_TURN: Turn = 1;

/// Whether PWR, which has just woken the badge, opens a take before the badge is built: `None`
/// without a phone, else whether it beeps first. The caller opens `WAKE_TURN`, then gives it to
/// the badge with `woken_by_pwr`.
pub fn wake_take(memory: &Memory) -> Option<bool> {
    memory.bond.is_some().then_some(memory.notes.beep)
}

pub(super) const NEW_CONVERSATION: &str = "Nouvelle conversation";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Pwr,
    Boot,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    Phone(ToPhone),
    /// Unless the phone's settings turned the beep off.
    Chime(Chime),
    /// Silences the badge's own speaker at once, without waiting for the phone.
    Hush,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Home,
    Listening,
    Working,
    Answer,
    Failure(Failure),
    Approval,
    Pairing,
    Conversations,
    Messages,
    Settings,
    Networks,
    Password,
    Update,
    /// An alert not yet touched.
    Alert,
    Question,
    Permission,
    Asleep,
}

/// What the scene draws.
pub(crate) struct View<'a> {
    /// The screen of the exchange, which goes on under a consulted one.
    pub main: Screen,
    /// The conversation in use; `None` is a new one.
    pub current: Option<&'a str>,
    pub can_replay: bool,
    pub title: &'a str,
    /// The phrase as the phone understood it.
    pub heard: &'a str,
    pub text: &'a str,
    /// The answer goes on in the chat.
    pub cut: bool,
    pub level: f32,
    pub listening_ms: u64,
    /// "Phrase annulée".
    pub cancelled: bool,
    /// "Sans la voix".
    pub muted: bool,
    pub speaking: bool,
    pub pairing_code: Option<u32>,
    pub phone_name: &'a str,
    /// The last list received, readable without the phone.
    pub conversations: &'a [Conversation],
    pub messages: &'a [Message],
    /// "Hors ligne".
    pub offline: bool,
    /// "Oublier le téléphone ?".
    pub confirm_forget: bool,
    /// The alert on screen.
    pub alert: Option<&'a Alert>,
    /// What became of its answer, or "".
    pub alert_note: &'static str,
    /// An answer has left and its result is awaited.
    pub alert_locked: bool,
    /// The requests that wait, blocks first.
    pub waiting: &'a [Waiting],
    pub waiting_count: u16,
    /// Whether "Autoriser" is offered.
    pub can_allow: bool,
    /// The permission on screen is whole and drawable.
    pub allowable: bool,
    /// The answer is over: the label of the choice sent, or "".
    pub answered: Option<&'a str>,
}

pub struct Badge {
    pub(super) screen: Screen,
    effects: VecDeque<Effect>,
    last_turn: Turn,
    /// The take of the call under way.
    call_turn: Turn,
    pub(super) alerts: Alerts,
    /// The turn whose messages still count.
    pub(super) turn: Option<Turn>,
    /// The last turn sent, whose voice may still start, even after a failure.
    pub(super) sent: Option<Turn>,
    /// The turn whose voice is being said, so that a button can cut it.
    pub(super) voice: Option<Turn>,
    /// The voice is heard now, as far as the badge knows: it keeps awake, unlike `voice`,
    /// which stays after a lost link so that a button can still cut it.
    pub(super) saying: bool,
    /// The badge's own speaker plays, since this time. It may go on after `voice` has ended: the
    /// badge still has a reserve to play.
    pub(super) playing: Option<u64>,
    /// `playing` within its limit, for what has no clock.
    pub(super) speaker_busy: bool,
    /// Since when the speaker is on, chimes included, and whether that still holds the flash.
    sounding_since: Option<u64>,
    sounding: bool,
    pub(super) linked: bool,
    opened_ms: u64,
    speech_ms: u64,
    spoken: bool,
    level: f32,
    cancelled_until_ms: u64,
    pub(super) muted: bool,
    /// PWR beeps, unless the phone's settings say otherwise.
    beep: bool,
    title: String,
    pub(super) current: Option<String>,
    pub(super) heard: String,
    pub(super) text: String,
    pub(super) cut: bool,
    pub(super) pairing_code: Option<u32>,
    /// The consulted screen, drawn over `screen`, which keeps going underneath.
    pub(super) browsing: Option<Screen>,
    /// The Wi-Fi and update pages.
    pub(super) pages: Pages,
    /// An answer arrived behind the consulted screen.
    pub(super) ready: bool,
    pub(super) forgetting: bool,
    pub(super) asleep: bool,
    pub(super) usb: bool,
    /// From `Start` until the call closes.
    pub(super) call_open: bool,
    /// Last gesture, button, end of call or USB removal: sleep counts from it.
    pub(super) active_ms: u64,
    pub(super) phone_name: String,
    pub(super) can_replay: bool,
    pub(super) conversations: Vec<Conversation>,
    pub(super) messages: Vec<Message>,
    /// A phone is associated: without one, nothing can receive the voice.
    pub(super) paired: bool,
    /// Which side to update, until a phone links again.
    pub(super) outdated: Option<Failure>,
    /// The notes as last given to the flash, and whether they may differ from them since.
    saved: Notes,
    pub(super) unsaved: bool,
}

impl Badge {
    /// `memory` is what the flash kept.
    // The lint measures the whole state, returned by value.
    #[allow(clippy::large_stack_frames)]
    pub fn new(now_ms: u64, memory: &Memory) -> Badge {
        let paired = memory.bond.is_some();
        // The list to read without the phone: a title alone cannot be chosen.
        let listed = memory.notes.titles.iter().map(|title| Conversation {
            id: String::new(),
            title: title.clone(),
            when: String::new(),
        });
        Badge {
            screen: if paired {
                Screen::Home
            } else {
                Screen::Pairing
            },
            effects: VecDeque::new(),
            last_turn: 0,
            call_turn: 0,
            alerts: Alerts::default(),
            turn: None,
            sent: None,
            voice: None,
            saying: false,
            playing: None,
            speaker_busy: false,
            sounding_since: None,
            sounding: false,
            linked: false,
            opened_ms: now_ms,
            speech_ms: now_ms,
            spoken: false,
            level: 0.0,
            cancelled_until_ms: 0,
            muted: false,
            beep: memory.notes.beep,
            title: String::from(NEW_CONVERSATION),
            current: None,
            heard: String::new(),
            text: String::new(),
            cut: false,
            pairing_code: None,
            browsing: None,
            pages: Pages::new(),
            ready: false,
            forgetting: false,
            asleep: false,
            usb: false,
            call_open: false,
            active_ms: now_ms,
            phone_name: memory.notes.phone_name.clone(),
            can_replay: false,
            conversations: listed.collect(),
            messages: Vec::new(),
            paired,
            outdated: None,
            saved: memory.notes.clone(),
            unsaved: false,
        }
    }

    /// The press of PWR that woke the badge, whose take the caller opened at `opened_ms`, as
    /// `wake_take` said: its beep and its `Start` have gone, and every time of the take counts
    /// from then. To call once, on a new badge.
    pub fn woken_by_pwr(&mut self, opened_ms: u64) {
        if !self.paired {
            return;
        }
        self.open_mic(opened_ms);
        self.effects.clear();
    }

    /// A phone is associated: said by the firmware once a pairing succeeded. Nothing else says
    /// it, since a message of a forgotten phone may arrive late.
    pub fn bonded(&mut self, now_ms: u64) {
        self.tick(now_ms);
        self.paired = true;
        if self.screen == Screen::Pairing && self.pairing_code.is_none() {
            self.active_ms = now_ms;
            self.screen = Screen::Home;
        }
    }

    /// The badge's own speaker starts or stops, as the firmware sees it at each turn.
    pub fn playing(&mut self, now_ms: u64, on: bool) {
        if on {
            self.playing.get_or_insert(now_ms);
        } else if self.playing.take().is_some() {
            self.active_ms = now_ms;
        }
        self.hear_speaker(now_ms);
    }

    /// The speaker is on or off, chimes included, as the firmware sees it at each turn.
    pub fn sounding(&mut self, now_ms: u64, on: bool) {
        self.sounding_since = on.then(|| self.sounding_since.unwrap_or(now_ms));
        self.sounding = self
            .sounding_since
            .is_some_and(|since| now_ms.saturating_sub(since) < PLAYING_LIMIT_MS);
    }

    /// A voice is heard, or about to be: a button may cut it.
    pub(super) fn speaks(&self) -> bool {
        self.voice.is_some() || self.playing.is_some()
    }

    /// No take, call nor sound: the flash may be written, which stops the processor for a moment
    /// and would make a hole in the sound.
    pub fn quiet(&self) -> bool {
        // The phone may close the call of a take while the microphone is still open.
        !self.call_open && self.screen != Screen::Listening && !self.sounding
    }

    /// What to write to the flash, when it changed. Never during a call nor a take.
    pub fn take_notes(&mut self) -> Option<Notes> {
        if !self.quiet() || !core::mem::take(&mut self.unsaved) {
            return None;
        }
        let titles = self.conversations.iter().take(memory::TITLES);
        let notes = Notes {
            phone_name: String::from(memory::cut(&self.phone_name)),
            beep: self.beep,
            titles: titles
                .map(|c| String::from(memory::cut(&c.title)))
                .collect(),
        };
        if notes == self.saved {
            return None;
        }
        self.saved = notes.clone();
        Some(notes)
    }

    pub fn button(&mut self, now_ms: u64, button: Button) {
        let was_listening = self.screen == Screen::Listening;
        // BOOT drops an open take even on the frame where the silence would send it.
        if !(was_listening && button == Button::Boot) {
            self.tick(now_ms);
        }
        self.active_ms = now_ms;
        if self.installing() {
            return;
        }
        match button {
            Button::Boot if self.asleep => self.wake(now_ms),
            _ if !was_listening && self.alert_screen().is_some() => {
                self.alert_button(now_ms, button)
            }
            Button::Boot if self.forgetting => {}
            Button::Pwr if self.screen == Screen::Listening => self.close_mic(now_ms),
            // This press was meant to close the microphone, which `tick` has just done.
            Button::Pwr if was_listening => {}
            Button::Pwr if self.screen == Screen::Pairing => {
                self.wake(now_ms);
                self.cut_voice();
            }
            Button::Pwr => match self.outdated {
                Some(failure) => self.refuse(now_ms, failure),
                None => self.open_mic(now_ms),
            },
            Button::Boot => self.boot(now_ms),
        }
        // A dictated take that ends gives the question back at once.
        self.present_alert(now_ms);
    }

    pub fn phone(&mut self, now_ms: u64, message: FromPhone) {
        self.tick(now_ms);
        self.hear(now_ms, message);
        self.present_alert(now_ms);
    }

    fn hear(&mut self, now_ms: u64, message: FromPhone) {
        match message {
            FromPhone::Link(linked) => self.link(now_ms, linked),
            FromPhone::PairingCode(code) => self.pairing(now_ms, code),
            FromPhone::Incompatible(failure) if self.paired => self.incompatible(now_ms, failure),
            // Still in flight when « Oublier » was confirmed: nothing of it is learned.
            FromPhone::Phone { .. }
            | FromPhone::Conversations(_)
            | FromPhone::Current { .. }
            | FromPhone::Messages(_)
            | FromPhone::Alert(_)
            | FromPhone::AlertGone(_)
            | FromPhone::Waiting { .. }
            | FromPhone::AlertResult(..)
                if !self.paired => {}
            of_alert @ (FromPhone::Alert(_)
            | FromPhone::AlertGone(_)
            | FromPhone::AlertResult(..)) => self.alert_message(now_ms, of_alert),
            FromPhone::Speaking(turn, on) => self.speaking(now_ms, turn, on),
            FromPhone::CallClosed(turn) if turn >= self.call_turn => self.call_closed(now_ms),
            of_turn @ (FromPhone::Understood(..)
            | FromPhone::Answer { .. }
            | FromPhone::Approval(_)
            | FromPhone::Failed(..)) => self.progress(now_ms, of_turn),
            data => self.learn(data),
        }
    }

    /// What the phone knows: itself and the conversations.
    fn learn(&mut self, message: FromPhone) {
        match message {
            FromPhone::Phone { name, can_replay } => {
                self.phone_name = name;
                self.can_replay = can_replay;
                self.unsaved = true;
            }
            FromPhone::Conversations(list) => {
                self.conversations = list;
                self.unsaved = true;
            }
            FromPhone::Messages(list) => self.messages = list,
            FromPhone::Current { id, title } => self.follow_conversation(id, title),
            FromPhone::Settings { beep } => {
                self.beep = beep;
                self.unsaved = true;
            }
            FromPhone::Waiting { items, count } => {
                self.alerts.waiting = items;
                self.alerts.count = count;
            }
            _ => {}
        }
    }

    /// How the request of a turn goes. A message of an old turn is ignored.
    fn progress(&mut self, now_ms: u64, message: FromPhone) {
        if self.under_dictation(now_ms, &message) {
            return;
        }
        match message {
            FromPhone::Understood(turn, heard) if self.awaits(turn) => self.heard = heard,
            FromPhone::Answer { turn, text, cut } if self.awaits(turn) => {
                self.active_ms = now_ms;
                self.answer(text, cut);
            }
            FromPhone::Approval(turn) if self.awaits(turn) => {
                self.active_ms = now_ms;
                self.screen = Screen::Approval;
            }
            FromPhone::Failed(turn, failure) if self.dictation_failed(turn, failure) => {
                self.active_ms = now_ms;
            }
            FromPhone::Failed(turn, failure) if self.turn == Some(turn) => {
                self.failed(now_ms, failure)
            }
            _ => {}
        }
    }

    /// The voice of a turn starts or ends.
    fn speaking(&mut self, now_ms: u64, turn: Turn, on: bool) {
        if on && self.sent == Some(turn) {
            self.voice = Some(turn);
            self.saying = true;
        } else if !on && self.voice == Some(turn) {
            self.drop_voice();
            self.active_ms = now_ms;
        }
    }

    fn call_closed(&mut self, now_ms: u64) {
        self.drop_voice();
        self.end_call(now_ms);
    }

    /// The phone tells which conversation is in use. When it leaves the one whose answer is
    /// shown, outside any exchange, the answer goes too: PWR would not go on with it.
    fn follow_conversation(&mut self, id: Option<String>, title: String) {
        // Naming a new conversation is not leaving it.
        let left = self.current.is_some() && self.current != id;
        let idle = !self.speaks() && self.browsing.is_none();
        if left && idle && self.screen == Screen::Answer {
            self.start_over(String::new());
        }
        self.current = id;
        self.title = title;
    }

    /// Microphone level, from 0.0 to 1.0.
    pub fn level(&mut self, now_ms: u64, level: f32) {
        self.tick(now_ms);
        if self.screen != Screen::Listening {
            return;
        }
        self.level = level;
        if level >= SPEECH_LEVEL {
            self.spoken = true;
            self.speech_ms = now_ms;
        }
    }

    pub fn tick(&mut self, now_ms: u64) {
        let waiting = matches!(self.screen, Screen::Listening | Screen::Working);
        if waiting && !self.linked && now_ms.saturating_sub(self.opened_ms) >= PHONE_TIMEOUT_MS {
            self.discard();
            self.fail(now_ms, Failure::PhoneMissing);
        } else if self.screen == Screen::Listening
            && now_ms.saturating_sub(self.speech_ms) >= SILENCE_MS
        {
            self.close_mic(now_ms);
        }
        self.follow_radio(now_ms);
        self.hear_speaker(now_ms);
        self.alert_tick(now_ms);
        self.present_alert(now_ms);
        self.sleep_when_due(now_ms);
    }

    pub fn take_effect(&mut self) -> Option<Effect> {
        self.effects.pop_front()
    }

    /// The visible screen.
    pub fn screen(&self) -> Screen {
        if self.asleep {
            Screen::Asleep
        } else {
            self.alert_screen()
                .unwrap_or(self.browsing.unwrap_or(self.screen))
        }
    }

    pub(crate) fn view(&self, now_ms: u64) -> View<'_> {
        let listening = self.screen == Screen::Listening;
        let (alert, alert_note, alert_locked) = self.alert_view();
        View {
            alert,
            alert_note,
            alert_locked,
            waiting: &self.alerts.waiting,
            waiting_count: self.alerts.count,
            can_allow: self.can_allow(),
            allowable: self.allowable(),
            answered: self.answered_with(),
            main: self.screen,
            current: self.current.as_deref(),
            can_replay: self.can_replay,
            title: &self.title,
            heard: &self.heard,
            text: &self.text,
            cut: self.cut,
            level: if listening { self.level } else { 0.0 },
            listening_ms: if listening {
                now_ms.saturating_sub(self.opened_ms)
            } else {
                0
            },
            cancelled: now_ms < self.cancelled_until_ms,
            muted: self.muted,
            speaking: self.speaks(),
            pairing_code: self.pairing_code,
            phone_name: &self.phone_name,
            conversations: &self.conversations,
            messages: &self.messages,
            offline: !self.linked,
            confirm_forget: self.forgetting,
        }
    }

    pub(super) fn send(&mut self, message: ToPhone) {
        self.effects.push_back(Effect::Phone(message));
    }

    /// A message of this turn counts, once the microphone is closed.
    fn awaits(&self, turn: Turn) -> bool {
        self.turn == Some(turn) && self.screen != Screen::Listening
    }

    /// Forgets the previous exchange: its messages no longer count.
    pub(super) fn end_turn(&mut self) {
        self.turn = None;
        self.muted = false;
        self.cancelled_until_ms = 0;
    }

    pub(super) fn open_mic(&mut self, now_ms: u64) {
        self.cut_voice();
        self.sent = None;
        self.end_turn();
        self.rouse();
        self.leave_browsing();
        self.call_open = true;
        self.clear_exchange();
        let turn = self.start_take(now_ms);
        self.call_turn = turn;
        self.send(ToPhone::Start(turn));
    }

    /// Opens the microphone on a new turn; the caller says to the phone what it is for.
    pub(super) fn start_take(&mut self, now_ms: u64) -> Turn {
        self.last_turn += 1;
        self.turn = Some(self.last_turn);
        self.opened_ms = now_ms;
        self.speech_ms = now_ms;
        self.spoken = false;
        self.level = 0.0;
        self.screen = Screen::Listening;
        self.chime(Chime::Open);
        self.last_turn
    }

    pub(super) fn chime(&mut self, chime: Chime) {
        if self.beep {
            self.effects.push_back(Effect::Chime(chime));
        }
    }

    fn close_mic(&mut self, now_ms: u64) {
        if self.close_dictation(now_ms, self.spoken) {
            return;
        }
        match self.turn {
            Some(turn) if self.spoken => {
                self.send(ToPhone::Send(turn));
                self.sent = Some(turn);
                self.screen = Screen::Working;
                self.chime(Chime::Sent);
            }
            _ => {
                self.discard();
                self.chime(Chime::Cancelled);
                self.screen = Screen::Home;
            }
        }
    }

    fn discard(&mut self) {
        if let Some(turn) = self.turn {
            self.send(ToPhone::Discard(turn));
        }
        self.sent = None;
        self.end_turn();
        // Without a phone there is no call, and nothing would ever close it.
        self.call_open &= self.linked;
    }

    fn boot(&mut self, now_ms: u64) {
        match self.screen {
            Screen::Pairing => self.cut_voice(),
            Screen::Listening => {
                if !self.cancel_dictation("") {
                    self.discard();
                    self.cancelled_until_ms = now_ms.saturating_add(CANCELLED_NOTE_MS);
                    self.screen = Screen::Home;
                }
                self.chime(Chime::Cancelled);
            }
            _ if self.speaks() => self.mute(),
            Screen::Working if self.muted => {}
            Screen::Working => self.mute(),
            _ => self.new_conversation(),
        }
    }

    fn drop_voice(&mut self) -> Option<Turn> {
        self.saying = false;
        self.voice.take()
    }

    pub(super) fn cut_voice(&mut self) {
        if self.speaks() {
            self.effects.push_back(Effect::Hush);
        }
        if let Some(turn) = self.drop_voice() {
            self.send(ToPhone::Mute(turn));
        }
    }

    /// Cuts the voice being said, or else mutes the awaited one ahead of time.
    pub(super) fn mute(&mut self) {
        // Even with nothing heard yet: the voice may be on its way.
        self.effects.push_back(Effect::Hush);
        if let Some(turn) = self.drop_voice().or(self.turn) {
            self.send(ToPhone::Mute(turn));
        }
        self.sent = None;
        self.muted = self.turn.is_some();
    }

    pub(super) fn new_conversation(&mut self) {
        self.start_over(String::from(NEW_CONVERSATION));
        self.send(ToPhone::NewConversation);
    }

    /// Home on another conversation, with nothing of the previous one.
    pub(super) fn start_over(&mut self, title: String) {
        self.sent = None;
        self.end_turn();
        self.title = title;
        self.current = None;
        self.clear_exchange();
        self.messages.clear();
        self.leave_browsing();
        self.screen = Screen::Home;
    }

    pub(super) fn clear_exchange(&mut self) {
        self.heard.clear();
        self.text.clear();
        self.cut = false;
    }

    fn answer(&mut self, text: String, cut: bool) {
        self.text = text;
        self.cut = cut;
        self.ready = self.browsing.is_some();
        self.screen = Screen::Answer;
    }

    fn fail(&mut self, now_ms: u64, failure: Failure) {
        // Even without a call, the failure stays long enough to be read.
        self.call_open = false;
        self.active_ms = now_ms;
        self.end_turn();
        self.screen = Screen::Failure(failure);
    }

    /// No phrase can leave until one side is updated, not even one that waits for the link.
    fn incompatible(&mut self, now_ms: u64, failure: Failure) {
        self.outdated = Some(failure);
        self.cancel_dictation("");
        if self.screen == Screen::Working {
            self.discard();
        }
        self.leave_browsing();
        self.failed(now_ms, failure);
    }

    /// PWR says again which side to update, instead of opening the microphone.
    fn refuse(&mut self, now_ms: u64, failure: Failure) {
        self.cut_voice();
        self.rouse();
        self.leave_browsing();
        self.fail(now_ms, failure);
    }

    /// The phone gave up. An open microphone closes first.
    fn failed(&mut self, now_ms: u64, failure: Failure) {
        if self.screen == Screen::Listening {
            self.discard();
        }
        self.fail(now_ms, failure);
    }

    /// Losing the link ends the call. A link that was never there waits for the timeout in `tick`.
    fn link(&mut self, now_ms: u64, linked: bool) {
        let lost = self.linked && !linked;
        let found = !self.linked && linked;
        self.linked = linked;
        if found {
            // The phone may have missed a change while the link was down.
            self.send(ToPhone::Awake(!self.asleep));
        }
        if linked {
            self.outdated = None;
        }
        if !lost {
            return;
        }
        self.alert_link_lost();
        self.end_call(now_ms);
        if core::mem::take(&mut self.saying) {
            self.active_ms = now_ms;
        }
        // A phrase announced as lost never leaves later. Its voice may still be cut, in case
        // the phone had it all.
        if self.screen == Screen::Working
            && let Some(turn) = self.turn
        {
            self.send(ToPhone::Discard(turn));
        }
        match self.screen {
            Screen::Listening | Screen::Working | Screen::Approval => {
                self.failed(now_ms, Failure::LinkLost)
            }
            _ => {}
        }
    }

    fn pairing(&mut self, now_ms: u64, code: Option<u32>) {
        self.pairing_code = code;
        if code.is_some() {
            self.cancel_dictation("");
            if self.screen == Screen::Listening {
                self.discard();
            }
            self.end_turn();
            self.end_call(now_ms);
            self.rouse();
            self.leave_browsing();
            self.screen = Screen::Pairing;
        } else if self.screen == Screen::Pairing {
            self.active_ms = now_ms;
            if self.paired {
                self.screen = Screen::Home;
            }
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::badge::browse::{SLEEP_MS, ScrollEdge, UNPAIRED_SLEEP_MS};
    use crate::badge::gesture::Gesture;
    use crate::badge::session::{self, Out, Session, VoiceBlock};
    use crate::badge::wire;
    use alloc::vec::Vec;

    pub(crate) fn drain(badge: &mut Badge) -> Vec<Effect> {
        core::iter::from_fn(|| badge.take_effect()).collect()
    }

    pub(crate) fn bonded() -> Memory {
        Memory {
            bond: Some([0; 40]),
            ..Memory::default()
        }
    }

    pub(crate) fn linked() -> Badge {
        let mut badge = Badge::new(0, &bonded());
        badge.phone(0, FromPhone::Link(true));
        drain(&mut badge);
        badge
    }

    /// Take 1 opened, spoken and sent.
    pub(crate) fn working() -> Badge {
        let mut badge = linked();
        badge.button(0, Button::Pwr);
        badge.level(100, 0.5);
        badge.button(200, Button::Pwr);
        drain(&mut badge);
        badge
    }

    pub(crate) fn answer(turn: Turn) -> FromPhone {
        let text = String::from("Oui.");
        FromPhone::Answer {
            turn,
            text,
            cut: false,
        }
    }

    pub(crate) fn answered() -> Badge {
        let mut badge = working();
        badge.phone(300, answer(1));
        badge
    }

    fn mute() -> Effect {
        Effect::Phone(ToPhone::Mute(1))
    }

    #[test]
    fn a_new_badge_shows_nothing_left_over() {
        let badge = Badge::new(0, &bonded());
        let view = badge.view(0);
        assert!(!view.cancelled && !view.muted && !view.cut && !view.confirm_forget);
        assert_eq!(view.listening_ms, 0);
    }

    #[test]
    fn a_take_opened_at_the_first_instant_is_not_shown_as_cancelled() {
        let mut badge = linked();
        badge.button(0, Button::Pwr);
        assert!(!badge.view(0).cancelled);
    }

    #[test]
    fn the_end_of_another_voice_does_not_end_this_one() {
        let mut badge = answered();
        badge.phone(400, FromPhone::Speaking(1, true));
        badge.phone(500, FromPhone::Speaking(99, false));
        assert!(badge.view(500).speaking);
        badge.phone(600, FromPhone::Speaking(99, true));
        assert!(badge.view(600).speaking);
    }

    #[test]
    fn the_flash_may_be_written_outside_a_take_and_a_call() {
        let mut badge = linked();
        assert!(badge.quiet());
        badge.button(0, Button::Pwr);
        assert!(!badge.quiet());
        // The phone closes the call while the microphone is still open.
        badge.phone(10, FromPhone::CallClosed(1));
        assert!(!badge.quiet());
        badge.button(20, Button::Boot);
        assert!(badge.quiet());
    }

    #[test]
    fn the_flash_waits_for_the_speaker_and_the_call() {
        let mut badge = linked();
        badge.sounding(10, true);
        assert!(!badge.quiet());
        badge.sounding(20, false);
        assert!(badge.quiet());
        // Sent, so the call goes on until the phone closes it.
        let mut badge = working();
        assert!(!badge.quiet());
        badge.phone(400, FromPhone::CallClosed(1));
        assert!(badge.quiet());
    }

    #[test]
    fn pwr_opens_then_sends() {
        let mut badge = linked();
        badge.button(0, Button::Pwr);
        assert_eq!(badge.screen(), Screen::Listening);
        assert_eq!(
            drain(&mut badge),
            [Effect::Chime(Chime::Open), Effect::Phone(ToPhone::Start(1))]
        );
        badge.level(500, SPEECH_LEVEL);
        assert_eq!(badge.view(700).level, SPEECH_LEVEL);
        assert_eq!(badge.view(700).listening_ms, 700);
        badge.button(900, Button::Pwr);
        assert_eq!(badge.screen(), Screen::Working);
        assert_eq!(drain(&mut badge), [Effect::Phone(ToPhone::Send(1)), SENT]);
    }

    #[test]
    fn settings_turn_the_beep_off() {
        let mut badge = linked();
        badge.phone(0, FromPhone::Settings { beep: false });
        badge.button(0, Button::Pwr);
        assert_eq!(drain(&mut badge), [Effect::Phone(ToPhone::Start(1))]);
        // A new link keeps the setting.
        badge.button(10, Button::Boot);
        badge.phone(20, FromPhone::Link(false));
        badge.phone(30, FromPhone::Link(true));
        drain(&mut badge);
        badge.button(40, Button::Pwr);
        assert_eq!(drain(&mut badge), [Effect::Phone(ToPhone::Start(2))]);
        badge.button(50, Button::Boot);
        badge.phone(60, FromPhone::Settings { beep: true });
        drain(&mut badge);
        badge.button(70, Button::Pwr);
        assert_eq!(
            drain(&mut badge),
            [Effect::Chime(Chime::Open), Effect::Phone(ToPhone::Start(3))]
        );
    }

    #[test]
    fn a_silent_take_is_not_sent() {
        let mut badge = linked();
        badge.button(0, Button::Pwr);
        drain(&mut badge);
        badge.level(10, SPEECH_LEVEL - 0.01);
        badge.button(20, Button::Pwr);
        assert_eq!(badge.screen(), Screen::Home);
        assert_eq!(
            drain(&mut badge),
            [Effect::Phone(ToPhone::Discard(1)), CANCELLED]
        );
    }

    #[test]
    fn boot_discards_the_phrase() {
        let mut badge = linked();
        badge.button(0, Button::Pwr);
        badge.level(100, 0.5);
        drain(&mut badge);
        badge.button(1_000, Button::Boot);
        assert_eq!(badge.screen(), Screen::Home);
        assert_eq!(
            drain(&mut badge),
            [Effect::Phone(ToPhone::Discard(1)), CANCELLED]
        );
        assert!(badge.view(1_000 + CANCELLED_NOTE_MS - 1).cancelled);
        assert!(!badge.view(1_000 + CANCELLED_NOTE_MS).cancelled);
        badge.phone(1_100, answer(1));
        assert_eq!(badge.screen(), Screen::Home);
    }

    #[test]
    fn boot_mutes_the_coming_answer() {
        let mut badge = working();
        badge.button(300, Button::Boot);
        assert_eq!(drain(&mut badge), [Effect::Hush, mute()]);
        assert_eq!(badge.screen(), Screen::Working);
        assert!(badge.view(300).muted);
        badge.button(400, Button::Boot);
        assert_eq!(drain(&mut badge), []);
        badge.phone(500, answer(1));
        badge.phone(500, FromPhone::Speaking(1, true));
        assert_eq!(badge.screen(), Screen::Answer);
        assert_eq!(badge.view(500).text, "Oui.");
        assert!(!badge.view(500).speaking);
    }

    #[test]
    fn boot_cuts_the_voice_then_starts_over() {
        let mut badge = answered();
        badge.phone(400, FromPhone::Speaking(1, true));
        badge.button(500, Button::Boot);
        assert_eq!(drain(&mut badge), [Effect::Hush, mute()]);
        assert_eq!(badge.screen(), Screen::Answer);
        badge.button(600, Button::Boot);
        assert_eq!(drain(&mut badge), [Effect::Phone(ToPhone::NewConversation)]);
        assert_eq!(badge.screen(), Screen::Home);
        assert_eq!(badge.view(600).title, "Nouvelle conversation");
        badge.phone(700, answer(1));
        assert_eq!(badge.screen(), Screen::Home);
    }

    #[test]
    fn boot_starts_over_from_any_idle_screen() {
        let mut failed = working();
        failed.phone(300, FromPhone::Failed(1, Failure::NoNetwork));
        let mut approval = working();
        approval.phone(300, FromPhone::Approval(1));
        assert_eq!(approval.screen(), Screen::Approval);

        for mut badge in [linked(), failed, approval] {
            badge.button(400, Button::Boot);
            assert_eq!(drain(&mut badge), [Effect::Phone(ToPhone::NewConversation)]);
            assert_eq!(badge.screen(), Screen::Home);
        }
    }

    #[test]
    fn boot_does_nothing_while_pairing() {
        let mut badge = linked();
        badge.phone(0, FromPhone::PairingCode(Some(482_915)));
        assert_eq!(badge.screen(), Screen::Pairing);
        badge.button(100, Button::Boot);
        assert_eq!(drain(&mut badge), []);
        assert_eq!(badge.screen(), Screen::Pairing);
        badge.phone(200, FromPhone::PairingCode(None));
        assert_eq!(badge.screen(), Screen::Home);
    }

    #[test]
    fn a_bonded_phone_is_listened_to() {
        let mut badge = Badge::new(0, &Memory::default());
        badge.bonded(10);
        badge.phone(
            20,
            FromPhone::Phone {
                name: String::from("Poche"),
                can_replay: false,
            },
        );
        assert_eq!(badge.view(20).phone_name, "Poche");
        assert_eq!(badge.screen(), Screen::Home);
    }

    #[test]
    fn a_bond_leaves_another_screen_and_a_shown_code() {
        let mut answer = answered();
        answer.bonded(500);
        assert_eq!(answer.screen(), Screen::Answer);
        let mut pairing = linked();
        pairing.phone(0, FromPhone::PairingCode(Some(482_915)));
        pairing.bonded(10);
        assert_eq!(pairing.screen(), Screen::Pairing);
    }

    #[test]
    fn a_new_list_of_conversations_is_kept() {
        let mut badge = linked();
        badge.take_notes();
        let conversation = Conversation {
            id: String::from("c1"),
            title: String::from("Courses"),
            when: String::from("Hier"),
        };
        badge.phone(10, FromPhone::Conversations(std::vec![conversation]));
        let titles = badge.take_notes().map(|notes| notes.titles);
        assert_eq!(titles, Some(std::vec![String::from("Courses")]));
    }

    #[test]
    fn a_turn_that_speaks_twice_is_shown_and_cut_again() {
        let mut badge = answered();
        for on in [true, false, true] {
            badge.phone(400, FromPhone::Speaking(1, on));
        }
        assert!(badge.view(400).speaking);
        drain(&mut badge);
        badge.button(500, Button::Pwr);
        let start = Effect::Phone(ToPhone::Start(2));
        assert_eq!(
            drain(&mut badge),
            [Effect::Hush, mute(), Effect::Chime(Chime::Open), start]
        );
    }

    #[test]
    fn pwr_interrupts_the_answer() {
        let mut badge = answered();
        badge.phone(400, FromPhone::Speaking(1, true));
        badge.button(500, Button::Pwr);
        let start = Effect::Phone(ToPhone::Start(2));
        assert_eq!(
            drain(&mut badge),
            [Effect::Hush, mute(), Effect::Chime(Chime::Open), start]
        );
        assert_eq!(badge.screen(), Screen::Listening);
    }

    #[test]
    fn forgotten_mic_closes() {
        let mut silent = linked();
        silent.button(0, Button::Pwr);
        drain(&mut silent);
        silent.tick(SILENCE_MS - 1);
        assert_eq!(silent.screen(), Screen::Listening);
        silent.tick(SILENCE_MS);
        assert_eq!(
            drain(&mut silent),
            [Effect::Phone(ToPhone::Discard(1)), CANCELLED]
        );
        assert_eq!(silent.screen(), Screen::Home);

        let mut spoken = linked();
        spoken.button(0, Button::Pwr);
        spoken.level(5_000, 0.5);
        drain(&mut spoken);
        spoken.tick(5_000 + SILENCE_MS - 1);
        assert_eq!(spoken.screen(), Screen::Listening);
        spoken.tick(5_000 + SILENCE_MS);
        assert_eq!(drain(&mut spoken), [Effect::Phone(ToPhone::Send(1)), SENT]);
        assert_eq!(spoken.screen(), Screen::Working);
    }

    #[test]
    fn boot_on_the_frame_of_the_silence_drops_the_phrase() {
        let mut badge = linked();
        badge.button(0, Button::Pwr);
        badge.level(5_000, 0.5);
        drain(&mut badge);
        badge.button(5_000 + SILENCE_MS, Button::Boot);
        assert_eq!(
            drain(&mut badge),
            [Effect::Phone(ToPhone::Discard(1)), CANCELLED]
        );
        assert_eq!(badge.screen(), Screen::Home);
        assert!(badge.view(5_000 + SILENCE_MS).cancelled);
    }

    fn current(id: Option<&str>) -> FromPhone {
        FromPhone::Current {
            id: id.map(String::from),
            title: String::from("Titre"),
        }
    }

    /// Take 1 answered in conversation `id`, the badge plugged in.
    fn answered_in(id: Option<&str>) -> Badge {
        let mut badge = linked();
        badge.set_usb(0, true);
        badge.phone(0, current(id));
        badge.button(0, Button::Pwr);
        badge.level(100, 0.5);
        badge.button(200, Button::Pwr);
        badge.phone(300, answer(1));
        drain(&mut badge);
        badge
    }

    #[test]
    fn an_answer_goes_with_the_conversation_the_phone_leaves() {
        for next in [None, Some("b")] {
            let mut badge = answered_in(Some("a"));
            badge.phone(600_000, current(next));
            assert_eq!(badge.screen(), Screen::Home);
            let view = badge.view(600_000);
            assert_eq!((view.current, view.title, view.text), (next, "Titre", ""));
            assert_eq!(drain(&mut badge), []);
        }
    }

    #[test]
    fn naming_the_conversation_of_the_exchange_keeps_the_answer() {
        for (before, after) in [(None, Some("n1")), (Some("a"), Some("a")), (None, None)] {
            let mut badge = answered_in(before);
            badge.phone(400, current(after));
            assert_eq!(badge.screen(), Screen::Answer);
            let view = badge.view(400);
            assert_eq!(
                (view.current, view.title, view.text),
                (after, "Titre", "Oui.")
            );
        }
    }

    #[test]
    fn another_conversation_does_not_interrupt_an_exchange() {
        let mut speaking = answered_in(Some("a"));
        speak(&mut speaking);
        speaking.phone(400, current(None));
        assert_eq!(speaking.screen(), Screen::Answer);

        let mut consulting = answered_in(Some("a"));
        consulting.browsing = Some(Screen::Settings);
        consulting.phone(400, current(None));
        assert_eq!(consulting.screen(), Screen::Settings);
        assert_eq!(consulting.view(400).text, "Oui.");
    }

    #[test]
    fn only_the_start_of_the_sent_turn_makes_a_voice() {
        for message in [FromPhone::Speaking(0, true), FromPhone::Speaking(1, false)] {
            let mut badge = answered();
            badge.phone(400, message);
            assert!(!badge.view(400).speaking);
            badge.button(500, Button::Boot);
            let new = Effect::Phone(ToPhone::NewConversation);
            assert_eq!(drain(&mut badge), [new]);
        }
    }

    #[test]
    fn a_button_applies_the_deadlines_that_passed_first() {
        // The phone is missing: PWR on that very frame does not send the phrase.
        let mut listening = Badge::new(0, &bonded());
        listening.button(0, Button::Pwr);
        listening.level(100, 0.5);
        drain(&mut listening);
        listening.button(PHONE_TIMEOUT_MS, Button::Pwr);
        assert_eq!(drain(&mut listening), [Effect::Phone(ToPhone::Discard(1))]);
        assert_eq!(listening.screen(), Screen::Failure(Failure::PhoneMissing));

        // BOOT then starts over from the failure instead of muting the request.
        let mut waiting = Badge::new(0, &bonded());
        waiting.button(0, Button::Pwr);
        waiting.level(100, 0.5);
        waiting.button(200, Button::Pwr);
        drain(&mut waiting);
        waiting.button(PHONE_TIMEOUT_MS, Button::Boot);
        assert_eq!(
            drain(&mut waiting),
            [
                Effect::Phone(ToPhone::Discard(1)),
                Effect::Phone(ToPhone::NewConversation)
            ]
        );
    }

    #[test]
    fn missing_phone_drops_the_phrase() {
        let mut badge = Badge::new(0, &bonded());
        badge.button(1_000, Button::Pwr);
        badge.level(2_000, 0.5);
        badge.button(3_000, Button::Pwr);
        drain(&mut badge);
        badge.tick(1_000 + PHONE_TIMEOUT_MS - 1);
        assert_eq!(badge.screen(), Screen::Working);
        badge.tick(1_000 + PHONE_TIMEOUT_MS);
        assert_eq!(badge.screen(), Screen::Failure(Failure::PhoneMissing));
        assert_eq!(drain(&mut badge), [Effect::Phone(ToPhone::Discard(1))]);
        badge.phone(20_000, FromPhone::Link(true));
        badge.tick(25_000);
        assert_eq!(drain(&mut badge), [Effect::Phone(ToPhone::Awake(true))]);
        assert_eq!(badge.screen(), Screen::Failure(Failure::PhoneMissing));

        let mut listening = Badge::new(0, &bonded());
        listening.button(0, Button::Pwr);
        drain(&mut listening);
        listening.tick(PHONE_TIMEOUT_MS);
        assert_eq!(listening.screen(), Screen::Failure(Failure::PhoneMissing));
        assert_eq!(drain(&mut listening), [Effect::Phone(ToPhone::Discard(1))]);
    }

    #[test]
    fn a_link_in_time_keeps_the_phrase() {
        let mut badge = Badge::new(0, &bonded());
        badge.button(0, Button::Pwr);
        badge.phone(PHONE_TIMEOUT_MS - 1, FromPhone::Link(true));
        badge.tick(PHONE_TIMEOUT_MS);
        assert_eq!(badge.screen(), Screen::Listening);
    }

    #[test]
    fn lost_link_is_shown() {
        let mut badge = working();
        badge.phone(300, FromPhone::Link(false));
        assert_eq!(badge.screen(), Screen::Failure(Failure::LinkLost));
    }

    #[test]
    fn stale_turns_are_ignored() {
        let mut badge = working();
        badge.button(300, Button::Pwr);
        badge.level(400, 0.5);
        badge.button(500, Button::Pwr);
        drain(&mut badge);
        for message in [
            FromPhone::Understood(1, String::from("ancien")),
            answer(1),
            FromPhone::Failed(1, Failure::ModelFailed),
            FromPhone::Speaking(1, true),
            FromPhone::Approval(1),
        ] {
            badge.phone(600, message);
        }
        let view = badge.view(600);
        assert_eq!(badge.screen(), Screen::Working);
        assert_eq!((view.heard, view.text, view.speaking), ("", "", false));
        badge.phone(700, FromPhone::Understood(2, String::from("neuf")));
        assert_eq!(badge.view(700).heard, "neuf");
    }

    pub(crate) fn speak(badge: &mut Badge) {
        badge.phone(300, FromPhone::Speaking(1, true));
    }

    fn model_failed(badge: &mut Badge) {
        badge.phone(400, FromPhone::Failed(1, Failure::ModelFailed));
    }

    /// Take 1 whose voice goes on after its failure.
    fn speaking_after_failure(speaking_first: bool) -> Badge {
        let mut badge = working();
        if speaking_first {
            speak(&mut badge);
            model_failed(&mut badge);
        } else {
            model_failed(&mut badge);
            speak(&mut badge);
        }
        drain(&mut badge);
        badge
    }

    #[test]
    fn pwr_cuts_a_voice_that_outlives_the_failure() {
        for speaking_first in [true, false] {
            let mut badge = speaking_after_failure(speaking_first);
            badge.button(500, Button::Pwr);
            let start = Effect::Phone(ToPhone::Start(2));
            assert_eq!(
                drain(&mut badge),
                [Effect::Hush, mute(), Effect::Chime(Chime::Open), start]
            );
        }
    }

    #[test]
    fn boot_cuts_a_voice_that_outlives_the_failure() {
        for speaking_first in [true, false] {
            let mut badge = speaking_after_failure(speaking_first);
            let screen = badge.screen();
            badge.button(500, Button::Boot);
            assert_eq!(drain(&mut badge), [Effect::Hush, mute()]);
            assert_eq!(badge.screen(), screen);
            badge.button(600, Button::Boot);
            let new = Effect::Phone(ToPhone::NewConversation);
            assert_eq!(drain(&mut badge), [new]);
        }
    }

    #[test]
    fn a_lost_link_does_not_forget_the_voice() {
        let mut badge = answered();
        speak(&mut badge);
        badge.phone(400, FromPhone::Link(false));
        badge.phone(500, FromPhone::Link(true));
        badge.button(600, Button::Boot);
        assert_eq!(
            drain(&mut badge),
            [Effect::Phone(ToPhone::Awake(true)), Effect::Hush, mute()]
        );
    }

    #[test]
    fn a_voice_that_ended_is_not_cut() {
        for end in [FromPhone::Speaking(1, false), FromPhone::CallClosed(1)] {
            let mut badge = answered();
            speak(&mut badge);
            badge.phone(400, end);
            badge.button(500, Button::Boot);
            let new = Effect::Phone(ToPhone::NewConversation);
            assert_eq!(drain(&mut badge), [new]);
        }
    }

    #[test]
    fn pwr_does_nothing_while_pairing_but_cuts_the_voice() {
        for button in [Button::Pwr, Button::Boot] {
            let mut badge = answered();
            speak(&mut badge);
            badge.phone(400, FromPhone::PairingCode(Some(482_915)));
            badge.button(500, button);
            assert_eq!(drain(&mut badge), [Effect::Hush, mute()]);
            badge.button(600, button);
            assert_eq!(drain(&mut badge), []);
            assert_eq!(badge.screen(), Screen::Pairing);
        }
    }

    #[test]
    fn a_failure_while_listening_drops_the_take() {
        let mut badge = linked();
        badge.button(0, Button::Pwr);
        drain(&mut badge);
        badge.phone(100, FromPhone::Failed(1, Failure::VoiceUnavailable));
        assert_eq!(drain(&mut badge), [Effect::Phone(ToPhone::Discard(1))]);
        assert_eq!(badge.screen(), Screen::Failure(Failure::VoiceUnavailable));
    }

    #[test]
    fn a_new_conversation_shows_nothing_of_the_old_one() {
        let mut badge = working();
        badge.phone(300, FromPhone::Understood(1, String::from("Une question")));
        let text = String::from("Oui.");
        let (turn, cut) = (1, true);
        badge.phone(400, FromPhone::Answer { turn, text, cut });
        badge.button(500, Button::Boot);
        let view = badge.view(500);
        assert_eq!((view.heard, view.text, view.cut), ("", "", false));
    }

    const EDGES: ScrollEdge = ScrollEdge {
        top: true,
        bottom: true,
    };

    fn listed(badge: &mut Badge, title: &str) {
        let conversation = Conversation {
            id: String::from("c1"),
            title: String::from(title),
            when: String::from("Hier"),
        };
        badge.phone(10, FromPhone::Conversations(std::vec![conversation]));
    }

    #[test]
    fn without_a_bond_pwr_opens_nothing_and_sleep_waits_two_minutes() {
        let mut badge = Badge::new(0, &Memory::default());
        assert_eq!(badge.screen(), Screen::Pairing);
        badge.button(100, Button::Pwr);
        assert_eq!(badge.screen(), Screen::Pairing);
        assert_eq!(drain(&mut badge), []);
        badge.tick(100 + UNPAIRED_SLEEP_MS - 1);
        assert_eq!(badge.screen(), Screen::Pairing);
        badge.tick(100 + UNPAIRED_SLEEP_MS);
        assert_eq!(badge.screen(), Screen::Asleep);
        // PWR wakes it, still without a microphone.
        badge.button(200_000, Button::Pwr);
        assert_eq!(badge.screen(), Screen::Pairing);
        assert_eq!(drain(&mut badge), []);
    }

    #[test]
    fn a_completed_pairing_opens_the_badge() {
        let mut badge = Badge::new(0, &Memory::default());
        badge.phone(10, FromPhone::PairingCode(Some(482_915)));
        badge.tick(UNPAIRED_SLEEP_MS * 2);
        assert_eq!(badge.screen(), Screen::Pairing);
        // A failed pairing leaves the badge without a phone.
        badge.phone(300_000, FromPhone::PairingCode(None));
        assert_eq!(badge.screen(), Screen::Pairing);
        badge.bonded(300_100);
        assert_eq!(badge.screen(), Screen::Home);
        badge.tick(300_100 + SLEEP_MS);
        assert_eq!(badge.screen(), Screen::Asleep);
    }

    #[test]
    fn with_a_bond_sleep_comes_after_15_seconds() {
        let mut badge = Badge::new(0, &bonded());
        badge.tick(SLEEP_MS);
        assert_eq!(badge.screen(), Screen::Asleep);
    }

    #[test]
    fn reloaded_titles_are_offline_and_cannot_be_chosen() {
        let mut memory = bonded();
        memory.notes.titles = std::vec![String::from("Thé")];
        memory.notes.phone_name = String::from("Poco");
        let mut badge = Badge::new(0, &memory);
        badge.gesture(10, &Gesture::Left, EDGES);
        let view = badge.view(10);
        assert!(view.offline);
        assert_eq!(view.phone_name, "Poco");
        assert_eq!(view.conversations[0].title, "Thé");
        badge.phone(20, FromPhone::Link(true));
        badge.choose(30, 1);
        assert_eq!(badge.screen(), Screen::Conversations);
        assert_eq!(drain(&mut badge), [Effect::Phone(ToPhone::Awake(true))]);
    }

    #[test]
    fn an_outdated_side_is_shown_at_once_and_again_on_pwr() {
        let mut badge = Badge::new(0, &bonded());
        badge.button(0, Button::Pwr);
        badge.level(100, 0.5);
        drain(&mut badge);
        let failure = Screen::Failure(Failure::BadgeOutdated);
        badge.phone(200, FromPhone::Incompatible(Failure::BadgeOutdated));
        assert_eq!(badge.screen(), failure);
        assert_eq!(drain(&mut badge), [Effect::Phone(ToPhone::Discard(1))]);
        badge.button(300, Button::Boot);
        drain(&mut badge);
        badge.tick(300 + SLEEP_MS);
        assert_eq!(badge.screen(), Screen::Asleep);
        badge.button(100_000, Button::Pwr);
        assert_eq!(badge.screen(), failure);
        assert_eq!(drain(&mut badge), []);
        // An updated phone links.
        badge.phone(100_100, FromPhone::Link(true));
        badge.button(100_200, Button::Pwr);
        assert_eq!(badge.screen(), Screen::Listening);
    }

    #[test]
    fn a_phrase_waiting_for_the_phone_is_dropped_by_an_outdated_side() {
        let mut badge = Badge::new(0, &bonded());
        badge.button(0, Button::Pwr);
        badge.level(100, 0.5);
        badge.button(200, Button::Pwr);
        drain(&mut badge);
        badge.phone(300, FromPhone::Incompatible(Failure::PhoneOutdated));
        assert_eq!(drain(&mut badge), [Effect::Phone(ToPhone::Discard(1))]);
    }

    #[test]
    fn notes_are_given_once_changed_and_never_during_a_call() {
        let mut badge = linked();
        assert_eq!(badge.take_notes(), None);
        listed(&mut badge, &"é".repeat(70));
        badge.phone(10, FromPhone::Settings { beep: false });
        badge.button(20, Button::Pwr);
        assert_eq!(badge.take_notes(), None);
        badge.button(30, Button::Boot);
        badge.phone(40, FromPhone::CallClosed(1));
        let notes = badge.take_notes().unwrap();
        assert!(!notes.beep);
        assert_eq!(notes.titles, ["é".repeat(60)]);
        assert_eq!(badge.take_notes(), None);
        // The same list again changes nothing.
        listed(&mut badge, &"é".repeat(70));
        assert_eq!(badge.take_notes(), None);
    }

    #[test]
    fn notes_wait_for_the_microphone_even_once_the_call_closed() {
        let mut badge = linked();
        badge.button(0, Button::Pwr);
        badge.phone(10, FromPhone::Settings { beep: false });
        badge.phone(20, FromPhone::CallClosed(1));
        assert_eq!(badge.take_notes(), None);
        badge.button(30, Button::Boot);
        assert!(badge.take_notes().is_some());
    }

    #[test]
    fn an_unpaired_badge_learns_nothing_and_only_a_pairing_opens_it() {
        let mut badge = Badge::new(0, &Memory::default());
        let phone = FromPhone::Phone {
            name: String::from("Poco"),
            can_replay: true,
        };
        badge.phone(10, phone);
        listed(&mut badge, "Thé");
        badge.phone(20, current(Some("c1")));
        let text = String::from("Bonjour");
        let said = Message { mine: true, text };
        badge.phone(20, FromPhone::Messages(std::vec![said]));
        let view = badge.view(20);
        assert_eq!(
            (view.phone_name, view.current, view.can_replay),
            ("", None, false)
        );
        assert_eq!(view.title, NEW_CONVERSATION);
        assert!(view.conversations.is_empty() && view.messages.is_empty());
        assert_eq!(badge.take_notes(), None);
        badge.phone(30, FromPhone::Link(true));
        badge.phone(40, FromPhone::Incompatible(Failure::BadgeOutdated));
        assert_eq!(badge.screen(), Screen::Pairing);
        badge.button(50, Button::Pwr);
        assert_eq!(badge.screen(), Screen::Pairing);
        assert_eq!(drain(&mut badge), [Effect::Phone(ToPhone::Awake(true))]);
    }

    #[test]
    fn a_phrase_not_sent_when_the_link_drops_never_leaves() {
        let mut badge = working();
        badge.phone(300, FromPhone::Link(false));
        assert_eq!(drain(&mut badge), [Effect::Phone(ToPhone::Discard(1))]);
        // Its voice may still start if the phone had it all.
        badge.phone(400, FromPhone::Link(true));
        badge.phone(500, FromPhone::Speaking(1, true));
        badge.button(600, Button::Boot);
        assert_eq!(
            drain(&mut badge),
            [Effect::Phone(ToPhone::Awake(true)), Effect::Hush, mute()]
        );
    }

    #[test]
    fn forgetting_empties_the_notes() {
        let mut badge = linked();
        listed(&mut badge, "Thé");
        let phone = FromPhone::Phone {
            name: String::from("Poco"),
            can_replay: false,
        };
        badge.phone(10, phone);
        assert!(badge.take_notes().is_some());
        badge.gesture(20, &Gesture::Down, EDGES);
        badge.ask_forget(30);
        badge.answer_forget(40, true);
        let notes = badge.take_notes().unwrap();
        assert_eq!((notes.phone_name.as_str(), notes.titles.len()), ("", 0));
    }

    #[test]
    fn pwr_on_a_mic_that_just_closed_does_not_reopen_it() {
        let mut badge = linked();
        badge.button(0, Button::Pwr);
        badge.level(5_000, 0.5);
        drain(&mut badge);
        badge.button(5_000 + SILENCE_MS, Button::Pwr);
        assert_eq!(drain(&mut badge), [Effect::Phone(ToPhone::Send(1)), SENT]);
        assert_eq!(badge.screen(), Screen::Working);
    }

    #[test]
    fn a_link_lost_while_listening_or_waiting_for_approval() {
        let mut listening = linked();
        listening.button(0, Button::Pwr);
        drain(&mut listening);
        listening.phone(100, FromPhone::Link(false));
        assert_eq!(listening.screen(), Screen::Failure(Failure::LinkLost));
        assert_eq!(drain(&mut listening), [Effect::Phone(ToPhone::Discard(1))]);

        let mut approval = working();
        approval.phone(300, FromPhone::Approval(1));
        approval.phone(400, FromPhone::Link(false));
        assert_eq!(approval.screen(), Screen::Failure(Failure::LinkLost));
    }

    #[test]
    fn buttons_in_the_same_millisecond() {
        for (speech, sequence) in (0..16).flat_map(|s| [(false, s), (true, s)]) {
            let case = std::format!("{sequence:04b}, speech {speech}");
            let mut badge = linked();
            let press = |badge: &mut Badge, button| {
                badge.button(0, button);
                if speech {
                    badge.level(0, 0.5);
                }
            };
            for n in 0..4 {
                let boot = sequence & (1 << n) != 0;
                press(&mut badge, if boot { Button::Boot } else { Button::Pwr });
            }
            press(&mut badge, Button::Pwr);
            if badge.screen() != Screen::Listening {
                press(&mut badge, Button::Pwr);
            }
            assert_eq!(badge.screen(), Screen::Listening, "{case}");
            press(&mut badge, Button::Pwr);

            let mut open = None;
            for effect in drain(&mut badge) {
                match effect {
                    Effect::Phone(ToPhone::Start(turn)) => {
                        assert_eq!(open.replace(turn), None, "{case}");
                    }
                    Effect::Phone(ToPhone::Send(turn)) => {
                        assert!(speech, "{case}");
                        assert_eq!(open.take(), Some(turn), "{case}");
                    }
                    Effect::Phone(ToPhone::Discard(turn)) => {
                        assert_eq!(open.take(), Some(turn), "{case}");
                    }
                    _ => {}
                }
            }
            assert_eq!(open, None, "{case}");
        }
    }

    /// What the phone receives of `session`, once linked: texts, and `voice <turn> <number>`.
    fn received(session: &mut Session) -> Vec<String> {
        session.subscribed(247);
        session.accept(session::Incoming::Hello(wire::VERSION));
        let mut reassembly = wire::Reassembly::default();
        let mut sent = Vec::new();
        while let Some(out) = session.next() {
            match out {
                Out::Message(fragment) => sent.extend(reassembly.add(&fragment)),
                Out::Voice(frame) => sent.push(std::format!("voice {} {}", frame[0], frame[4])),
            }
        }
        sent
    }

    /// What the firmware does before the screen: the session takes the voice of the take.
    fn opened_at_the_wake() -> Session {
        let mut session = Session::new(String::from("abc"));
        session.push(ToPhone::Start(WAKE_TURN));
        let block = VoiceBlock {
            predictor: 0,
            index: 0,
            data: [0; crate::adpcm::BLOCK_BYTES],
        };
        assert!(session.voice(WAKE_TURN, block));
        session
    }

    #[test]
    fn only_a_phone_makes_the_wake_open_a_take() {
        assert_eq!(wake_take(&Memory::default()), None);
        let mut memory = bonded();
        assert_eq!(wake_take(&memory), Some(true));
        memory.notes.beep = false;
        assert_eq!(wake_take(&memory), Some(false));

        let mut unpaired = Badge::new(0, &Memory::default());
        unpaired.woken_by_pwr(0);
        assert_eq!(unpaired.screen(), Screen::Pairing);
        assert_eq!(drain(&mut unpaired), []);
    }

    #[test]
    fn a_press_during_the_boot_closes_the_take_opened_by_the_wake() {
        let mut session = opened_at_the_wake();
        // The screen is built later, then gets what was heard and the press that waited.
        let mut badge = Badge::new(700, &bonded());
        badge.woken_by_pwr(200);
        badge.level(700, 0.5);
        badge.button(700, Button::Pwr);
        assert_eq!(badge.screen(), Screen::Working);
        for effect in drain(&mut badge) {
            match effect {
                Effect::Phone(message) => session.push(message),
                Effect::Chime(Chime::Sent) => {}
                other => panic!("a second chime: {other:?}"),
            }
        }
        assert_eq!(
            received(&mut session),
            [
                wire::encode_hello("abc"),
                wire::encode(&ToPhone::Start(1)),
                String::from("voice 1 0"),
                wire::encode(&ToPhone::Send(1)),
            ]
        );
    }

    #[test]
    fn the_wake_press_counts_once() {
        // PWR, still held when its task starts: only its release is seen, and no press.
        let mut pwr = crate::button::Button::starting(false, true);
        assert_eq!(pwr.confirm(true), None);
        assert_eq!(pwr.confirm(false), Some(crate::button::Transition::Release));
        // The badge is in the take, and asks neither for it again nor for a beep.
        let mut badge = Badge::new(700, &bonded());
        badge.woken_by_pwr(200);
        badge.tick(3_200);
        assert_eq!(badge.screen(), Screen::Listening);
        assert!(!badge.quiet());
        assert_eq!(drain(&mut badge), []);
        // The next take is another one.
        badge.button(3_300, Button::Boot);
        badge.button(3_400, Button::Pwr);
        assert_eq!(
            drain(&mut badge),
            [
                Effect::Phone(ToPhone::Discard(1)),
                CANCELLED,
                Effect::Chime(Chime::Open),
                Effect::Phone(ToPhone::Start(2))
            ]
        );
    }

    #[test]
    fn the_times_of_the_wake_take_count_from_the_wake() {
        let mut missing = Badge::new(700, &bonded());
        missing.woken_by_pwr(200);
        missing.tick(200 + PHONE_TIMEOUT_MS - 1);
        assert_eq!(missing.screen(), Screen::Listening);
        missing.tick(200 + PHONE_TIMEOUT_MS);
        assert_eq!(missing.screen(), Screen::Failure(Failure::PhoneMissing));

        let mut silent = Badge::new(700, &bonded());
        silent.woken_by_pwr(200);
        silent.phone(800, FromPhone::Link(true));
        silent.tick(200 + SILENCE_MS - 1);
        assert_eq!(silent.screen(), Screen::Listening);
        silent.tick(200 + SILENCE_MS);
        assert_eq!(silent.screen(), Screen::Home);
    }

    /// Take 1 answered and said by the badge's own speaker.
    fn aloud() -> Badge {
        let mut badge = answered();
        speak(&mut badge);
        badge.playing(400, true);
        drain(&mut badge);
        badge
    }

    fn said() -> Badge {
        let mut badge = aloud();
        // The phone has sent it all, the badge still plays its reserve.
        badge.phone(500, FromPhone::Speaking(1, false));
        badge
    }

    #[test]
    fn boot_silences_the_badge_at_once() {
        for mut badge in [aloud(), said()] {
            badge.button(600, Button::Boot);
            assert_eq!(drain(&mut badge), [Effect::Hush, mute()]);
            assert_eq!(badge.screen(), Screen::Answer);
        }
    }

    #[test]
    fn pwr_silences_the_badge_before_the_take_opens() {
        let start = Effect::Phone(ToPhone::Start(2));
        let mut badge = aloud();
        badge.button(600, Button::Pwr);
        assert_eq!(
            drain(&mut badge),
            [
                Effect::Hush,
                mute(),
                Effect::Chime(Chime::Open),
                start.clone()
            ]
        );
        let mut badge = said();
        badge.button(600, Button::Pwr);
        assert_eq!(
            drain(&mut badge),
            [Effect::Hush, Effect::Chime(Chime::Open), start]
        );
    }

    #[test]
    fn the_badge_shows_that_it_speaks_until_its_speaker_is_done() {
        let mut badge = said();
        assert!(badge.view(600).speaking);
        badge.playing(700, false);
        assert!(!badge.view(700).speaking);
    }

    #[test]
    fn a_change_of_conversation_leaves_the_answer_being_said() {
        let mut badge = said();
        badge.phone(550, current(Some("a")));
        badge.phone(600, current(None));
        assert_eq!(badge.screen(), Screen::Answer);
    }

    #[test]
    fn the_badge_does_not_sleep_while_its_speaker_plays() {
        let mut badge = said();
        badge.phone(600, FromPhone::CallClosed(1));
        badge.tick(SLEEP_MS * 3);
        badge.playing(SLEEP_MS * 3, true);
        assert_ne!(badge.screen(), Screen::Asleep);
        badge.playing(SLEEP_MS * 3, false);
        badge.tick(SLEEP_MS * 4 - 1);
        assert_ne!(badge.screen(), Screen::Asleep);
        badge.tick(SLEEP_MS * 4);
        assert_eq!(badge.screen(), Screen::Asleep);
    }

    #[test]
    fn a_stuck_speaker_does_not_keep_the_badge_awake() {
        let mut badge = said();
        badge.phone(600, FromPhone::CallClosed(1));
        badge.tick(400 + PLAYING_LIMIT_MS - 1);
        badge.playing(400 + PLAYING_LIMIT_MS - 1, true);
        assert_ne!(badge.screen(), Screen::Asleep);
        badge.tick(400 + PLAYING_LIMIT_MS);
        assert_eq!(badge.screen(), Screen::Asleep);
    }

    /// The voice may be on the air before the speaker knows of it.
    #[test]
    fn a_cut_before_the_first_frame_silences_the_speaker_too() {
        let mut badge = answered();
        speak(&mut badge);
        badge.button(400, Button::Boot);
        assert_eq!(drain(&mut badge), [Effect::Hush, mute()]);
        // Muted ahead, before the phone has said anything.
        let mut badge = working();
        badge.button(400, Button::Boot);
        assert_eq!(drain(&mut badge), [Effect::Hush, mute()]);
    }

    const SENT: Effect = Effect::Chime(Chime::Sent);
    const CANCELLED: Effect = Effect::Chime(Chime::Cancelled);

    fn listening() -> Badge {
        let mut badge = linked();
        badge.button(0, Button::Pwr);
        drain(&mut badge);
        badge
    }

    #[test]
    fn a_take_that_is_sent_chimes_after_the_send() {
        let send = Effect::Phone(ToPhone::Send(1));
        let mut badge = listening();
        badge.level(100, 0.5);
        badge.button(200, Button::Pwr);
        assert_eq!(drain(&mut badge), [send.clone(), SENT]);
        let mut badge = listening();
        badge.level(100, 0.5);
        badge.tick(100 + SILENCE_MS);
        assert_eq!(drain(&mut badge), [send, SENT]);
    }

    #[test]
    fn a_take_that_is_dropped_chimes_so() {
        let discard = Effect::Phone(ToPhone::Discard(1));
        for button in [Button::Pwr, Button::Boot] {
            let mut badge = listening();
            badge.button(200, button);
            assert_eq!(drain(&mut badge), [discard.clone(), CANCELLED]);
        }
        let mut badge = listening();
        badge.tick(SILENCE_MS);
        assert_eq!(drain(&mut badge), [discard, CANCELLED]);
    }

    #[test]
    fn a_failure_and_a_mute_do_not_chime() {
        let mut badge = listening();
        badge.phone(100, FromPhone::Link(false));
        assert!(!drain(&mut badge).contains(&CANCELLED));
        let mut badge = working();
        badge.button(400, Button::Boot);
        assert_eq!(drain(&mut badge), [Effect::Hush, mute()]);
    }

    #[test]
    fn no_chime_when_the_beep_is_off() {
        for button in [Button::Pwr, Button::Boot] {
            let mut badge = linked();
            badge.phone(0, FromPhone::Settings { beep: false });
            badge.button(0, Button::Pwr);
            badge.level(100, 0.5);
            badge.button(200, button);
            assert!(
                !drain(&mut badge)
                    .iter()
                    .any(|effect| matches!(effect, Effect::Chime(_)))
            );
        }
    }

    #[test]
    fn the_flash_waits_for_the_speaker() {
        let mut badge = linked();
        badge.phone(10, FromPhone::Settings { beep: false });
        badge.sounding(20, true);
        assert!(!badge.quiet());
        assert_eq!(badge.take_notes(), None);
        badge.sounding(30, false);
        assert!(badge.quiet());
        assert!(badge.take_notes().is_some());
        // A stuck speaker does not hold it for ever.
        badge.sounding(40, true);
        badge.sounding(40 + PLAYING_LIMIT_MS - 1, true);
        assert!(!badge.quiet());
        badge.sounding(40 + PLAYING_LIMIT_MS, true);
        assert!(badge.quiet());
    }
}
