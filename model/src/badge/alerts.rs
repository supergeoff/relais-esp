//! The alert the badge holds: one shown, one waiting, and how it is answered.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use super::gesture::Gesture;
use super::messages::{Alert, Ask, Failure, FromPhone, Kind, Outcome, ToPhone, Turn, Waiting};
use super::speaker::Chime;
use super::state::{Badge, Button, PLAYING_LIMIT_MS, Screen};
use super::text::exact;

/// Touches are ignored this long after what is under the finger changed.
pub const TOUCH_GUARD_MS: u64 = 500;
/// An alert leaves the screen on this long.
pub const ALERT_SLEEP_MS: u64 = 30_000;
/// The longest wait for the result of a choice or a decision.
pub const CHOICE_WAIT_MS: u64 = 10_000;
/// The same for a dictated answer, which the phone transcribes first.
pub const DICTATED_WAIT_MS: u64 = 60_000;
/// How long the result of an answered request stays.
pub const RESULT_MS: u64 = 3_000;

#[derive(Default)]
pub(super) struct Alerts {
    // Boxed: the stack of the board is short.
    shown: Option<Box<Held>>,
    /// The one that waits for the shown one to close.
    next: Option<Box<Held>>,
    pub(super) waiting: Vec<Waiting>,
    pub(super) count: u16,
    /// The line of the list whose content was asked.
    requested: Option<String>,
}

struct Held {
    alert: Alert,
    /// Whether the content of a permission can be drawn whole.
    drawable: bool,
    /// The first touch opened it.
    opened: bool,
    /// Since when this content is on screen; `None` while something else is.
    since: Option<u64>,
    rung: bool,
    /// The permission was scrolled to its end.
    read: bool,
    /// A wait for this content ended without a result, which may still come.
    unanswered: bool,
    /// Handled elsewhere while it was being answered.
    gone: bool,
    note: &'static str,
    /// The label of the choice that was sent.
    chosen: String,
    answer: Answer,
}

#[derive(Clone, Copy)]
enum Answer {
    Idle,
    /// The microphone is open; `back` is the exchange under it.
    Dictating {
        turn: Turn,
        back: Back,
    },
    /// The answer has left. `turn` is the one of a dictated answer.
    Waiting {
        turn: Option<Turn>,
        until: u64,
    },
    Done {
        until: u64,
    },
}

/// The exchange that a dictated take covers for a while.
#[derive(Clone, Copy)]
struct Back {
    screen: Screen,
    turn: Option<Turn>,
    sent: Option<Turn>,
}

const NO_PHONE: &str = "Téléphone introuvable";

fn outcome_note(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Sent => "Réponse envoyée",
        Outcome::Allowed => "Autorisé",
        Outcome::Refused => "Refusé",
        Outcome::AlreadyHandled => "Déjà traité",
        Outcome::Choose => "Choisis une réponse",
        Outcome::NotUnderstood => "Je n'ai pas compris",
        Outcome::NoNetwork => "Pas de réseau",
        Outcome::SessionExpired => "Reconnecte-toi sur le téléphone",
        Outcome::Failed => "L'envoi a échoué",
    }
}

fn failure_note(failure: Failure) -> &'static str {
    match failure {
        Failure::PhoneMissing | Failure::LinkLost => NO_PHONE,
        Failure::NoNetwork => outcome_note(Outcome::NoNetwork),
        Failure::NotUnderstood => outcome_note(Outcome::NotUnderstood),
        Failure::SessionExpired => outcome_note(Outcome::SessionExpired),
        _ => outcome_note(Outcome::Failed),
    }
}

impl Held {
    fn new(mut alert: Alert) -> Box<Held> {
        let mut drawable = true;
        if let Ask::Permission { tool, text, .. } = &mut alert.ask {
            let (tool_shown, tool_whole) = exact(tool);
            let (text_shown, text_whole) = exact(text);
            (*tool, *text) = (tool_shown, text_shown);
            drawable = tool_whole && text_whole;
        }
        Box::new(Held {
            alert,
            drawable,
            opened: false,
            since: None,
            rung: false,
            read: false,
            unanswered: false,
            gone: false,
            note: "",
            chosen: String::new(),
            answer: Answer::Idle,
        })
    }

    /// The same request with another content: whatever was under the finger has changed.
    fn replace(&mut self, new: Held) {
        if self.alert.ask == new.alert.ask && self.drawable == new.drawable {
            self.alert = new.alert;
            return;
        }
        self.alert = new.alert;
        self.drawable = new.drawable;
        self.since = None;
        self.read = false;
        self.unanswered = false;
        self.gone = false;
        self.note = "";
        // A take under way goes on.
        if !matches!(self.answer, Answer::Dictating { .. }) {
            self.answer = Answer::Idle;
        }
    }

    fn blocks(&self) -> bool {
        !matches!(self.alert.ask, Ask::Message { .. })
    }

    /// The question is given back to be answered: its buttons are new on screen.
    fn bring_back(&mut self, note: &'static str) {
        self.answer = Answer::Idle;
        self.note = note;
        self.since = None;
    }

    /// A message never hides a question or a permission.
    fn may_replace(&self, old: Option<&Held>) -> bool {
        self.blocks() || !old.is_some_and(Held::blocks)
    }
}

impl Badge {
    /// An exchange, a voice or a page that an alert does not interrupt.
    fn alert_blocked(&self) -> bool {
        matches!(
            self.screen,
            Screen::Listening | Screen::Working | Screen::Pairing
        ) || self.saying
            || self.speaker_busy
            || self.installing()
            || matches!(
                self.browsing,
                Some(Screen::Networks | Screen::Password | Screen::Update)
            )
    }

    fn visible_alert(&self) -> Option<&Held> {
        let held = self.alerts.shown.as_deref();
        held.filter(|held| held.since.is_some() && !self.alert_blocked())
    }

    /// The screen of the alert over everything else.
    pub(super) fn alert_screen(&self) -> Option<Screen> {
        let held = self.visible_alert()?;
        Some(match held.alert.ask {
            Ask::Question { .. } if held.opened => Screen::Question,
            Ask::Permission { .. } if held.opened => Screen::Permission,
            _ => Screen::Alert,
        })
    }

    /// Puts the held alert on screen as soon as nothing is in the way.
    pub(super) fn present_alert(&mut self, now_ms: u64) {
        if self.alerts.shown.is_none() {
            self.alerts.shown = self.alerts.next.take();
        }
        let blocked = self.alert_blocked();
        let Some(held) = self.alerts.shown.as_mut() else {
            return;
        };
        if blocked {
            held.since = None;
            return;
        }
        if held.since.is_some() {
            return;
        }
        held.since = Some(now_ms);
        let rings = !core::mem::replace(&mut held.rung, true) && held.alert.sound;
        self.wake(now_ms);
        if rings {
            self.chime(Chime::Alert);
        }
    }

    /// What the phone says of a request.
    pub(super) fn alert_message(&mut self, now_ms: u64, message: FromPhone) {
        match message {
            FromPhone::Alert(alert) => self.alert_arrives(now_ms, alert),
            FromPhone::AlertGone(id) => self.alert_gone(&id),
            FromPhone::AlertResult(id, outcome) => self.alert_result(now_ms, &id, outcome),
            _ => {}
        }
    }

    fn alert_arrives(&mut self, now_ms: u64, alert: Alert) {
        self.send(ToPhone::AlertReceived(alert.id.clone()));
        let asked = self
            .alerts
            .requested
            .take_if(|id| *id == alert.id)
            .is_some();
        let mut new = Held::new(alert);
        if asked {
            new.rung = true;
            new.opened = true;
            if let Ask::Message { .. } = new.alert.ask
                && !self.alert_blocked()
            {
                return self.open_chat(&new.alert);
            }
        }
        self.hold_alert(new, asked);
        self.present_alert(now_ms);
    }

    /// One shown and one waiting. An open one is replaced by nothing but what was asked for.
    fn hold_alert(&mut self, new: Box<Held>, asked: bool) {
        let alerts = &mut self.alerts;
        if let Some(shown) = alerts.shown.as_mut()
            && shown.alert.id == new.alert.id
        {
            shown.opened |= new.opened;
            return shown.replace(*new);
        }
        if alerts
            .next
            .as_ref()
            .is_some_and(|n| n.alert.id == new.alert.id)
        {
            alerts.next = None;
        }
        let replaces = alerts.shown.as_ref().is_none_or(|shown| {
            if shown.opened {
                asked && matches!(shown.answer, Answer::Idle)
            } else {
                asked || new.may_replace(Some(shown))
            }
        });
        if replaces {
            alerts.shown = Some(new);
        } else if asked || new.may_replace(alerts.next.as_deref()) {
            alerts.next = Some(new);
        }
    }

    fn alert_gone(&mut self, id: &str) {
        self.alerts.next.take_if(|held| held.alert.id == id);
        if self.alerts.requested.as_deref() == Some(id) {
            self.alerts.requested = None;
        }
        let Some(held) = self.alerts.shown.as_mut() else {
            return;
        };
        if held.alert.id != id {
            return;
        }
        match held.answer {
            Answer::Idle => self.alerts.shown = None,
            Answer::Done { .. } => {}
            _ => held.gone = true,
        }
    }

    /// A list that holds everything that waits drops the alerts it no longer holds.
    pub(super) fn list_waiting(&mut self, items: Vec<Waiting>, count: u16) {
        if usize::from(count) == items.len() {
            let unlisted = |held: &Held| items.iter().all(|line| line.id != held.alert.id);
            self.alerts.next.take_if(|held| unlisted(held));
            let shown = self.alerts.shown.as_ref().filter(|held| unlisted(held));
            if let Some(id) = shown.map(|held| held.alert.id.clone()) {
                self.alert_gone(&id);
            }
        }
        self.alerts.waiting = items;
        self.alerts.count = count;
    }

    fn alert_result(&mut self, now_ms: u64, id: &str, outcome: Outcome) {
        let Some(held) = self.alerts.shown.as_mut() else {
            return;
        };
        let closes = matches!(
            outcome,
            Outcome::Sent | Outcome::Allowed | Outcome::Refused | Outcome::AlreadyHandled
        );
        // A success that comes after the wait still counts; a late failure says nothing more.
        let expected = match held.answer {
            Answer::Waiting { .. } => true,
            Answer::Idle => closes && held.unanswered,
            _ => false,
        };
        if held.alert.id != id || !expected {
            return;
        }
        self.active_ms = now_ms;
        let note = outcome_note(outcome);
        if closes || held.gone {
            held.note = note;
            held.answer = Answer::Done {
                until: now_ms.saturating_add(RESULT_MS),
            };
        } else {
            held.bring_back(note);
        }
    }

    /// Ends the waits that are over.
    pub(super) fn alert_tick(&mut self, now_ms: u64) {
        let Some(held) = self.alerts.shown.as_ref() else {
            return;
        };
        match held.answer {
            Answer::Waiting { until, .. } if now_ms >= until => {
                // The note has its time on screen before sleep.
                self.active_ms = now_ms;
                self.give_back(outcome_note(Outcome::Failed));
            }
            Answer::Done { until } if now_ms >= until => self.alerts.shown = None,
            _ => {}
        }
    }

    /// The answer came to nothing: the question comes back, unless it was handled elsewhere.
    fn give_back(&mut self, note: &'static str) {
        if let Some(held) = self.alerts.shown.as_mut() {
            held.unanswered |= matches!(held.answer, Answer::Waiting { .. });
            if held.gone {
                self.alerts.shown = None;
            } else {
                held.bring_back(note);
            }
        }
    }

    pub(super) fn awaits_result(&self) -> bool {
        let shown = self.alerts.shown.as_ref();
        shown.is_some_and(|held| matches!(held.answer, Answer::Waiting { .. }))
    }

    /// The badge falls asleep: a request it has shown stays in the list only. One that never
    /// reached the screen, held or waiting, will wake it.
    pub(super) fn drop_shown_alert(&mut self) {
        if self.alerts.shown.as_ref().is_some_and(|held| held.rung) {
            self.alerts.shown = None;
        }
    }

    pub(super) fn forget_alerts(&mut self) {
        self.cancel_dictation("");
        self.alerts = Alerts::default();
    }

    /// The speaker plays, and has not been stuck for too long, as for sleep.
    pub(super) fn hear_speaker(&mut self, now_ms: u64) {
        self.speaker_busy = self
            .playing
            .is_some_and(|since| now_ms.saturating_sub(since) < PLAYING_LIMIT_MS);
    }

    /// The visible alert, once it has been there long enough for a touch to mean it.
    fn touched_alert(&self, now_ms: u64) -> Option<&Held> {
        let settled = |since| now_ms.saturating_sub(since) >= TOUCH_GUARD_MS;
        self.visible_alert()
            .filter(|held| held.since.is_some_and(settled))
    }

    pub(super) fn alert_gesture(&mut self, now_ms: u64, gesture: &Gesture) {
        if matches!(gesture, Gesture::Tap(..)) {
            self.open_alert(now_ms);
        }
    }

    /// The first touch on an alert: it opens and chooses nothing.
    pub fn open_alert(&mut self, now_ms: u64) {
        self.tick(now_ms);
        self.active_ms = now_ms;
        if self.screen() != Screen::Alert || self.touched_alert(now_ms).is_none() {
            return;
        }
        let Some(held) = self.alerts.shown.as_mut() else {
            return;
        };
        if let Ask::Message { .. } = held.alert.ask {
            if !self.linked {
                held.note = NO_PHONE;
                return;
            }
            let alert = held.alert.clone();
            return self.open_chat(&alert);
        }
        held.opened = true;
        held.since = Some(now_ms);
    }

    /// Makes the chat of a message the current one, and closes its alert.
    fn select_chat(&mut self, alert: &Alert) {
        let Ask::Message { chat, .. } = &alert.ask else {
            return;
        };
        self.cut_voice();
        self.close_message(chat);
        self.drop_line(&alert.id);
        self.start_over(alert.title.clone());
        self.current = Some(chat.clone());
        self.send(ToPhone::Select(chat.clone()));
    }

    fn open_chat(&mut self, alert: &Alert) {
        self.select_chat(alert);
        self.send(ToPhone::AskMessages);
        self.browse(Some(Screen::Messages));
    }

    /// The chat is being read: its alert has nothing left to say.
    pub(super) fn close_message(&mut self, chat: &str) {
        let of_chat = |held: &mut Box<Held>| matches!(&held.alert.ask, Ask::Message { chat: c, .. } if c == chat);
        let shown = self.alerts.shown.take_if(of_chat);
        let next = self.alerts.next.take_if(of_chat);
        for held in [shown, next].into_iter().flatten() {
            self.drop_line(&held.alert.id);
        }
    }

    /// The line of a message that was opened leaves the list without waiting for the phone.
    fn drop_line(&mut self, id: &str) {
        let before = self.alerts.waiting.len();
        self.alerts
            .waiting
            .retain(|line| line.id != id || line.kind != Kind::Message);
        if self.alerts.waiting.len() < before {
            self.alerts.count = self.alerts.count.saturating_sub(1);
        }
    }

    /// A button over an alert: like a touch, ignored just after what it acts on has changed.
    pub(super) fn alert_button(&mut self, now_ms: u64, button: Button) {
        if self.touched_alert(now_ms).is_none() {
            return;
        }
        match button {
            Button::Pwr => self.alert_pwr(now_ms),
            Button::Boot => self.ignore_alert(now_ms),
        }
    }

    /// PWR over an alert. It never allows anything.
    fn alert_pwr(&mut self, now_ms: u64) {
        let linked = self.linked;
        let Some(held) = self.alerts.shown.as_mut() else {
            return;
        };
        if !matches!(held.answer, Answer::Idle) || matches!(held.alert.ask, Ask::Permission { .. })
        {
            return;
        }
        if !linked {
            held.note = NO_PHONE;
            return;
        }
        match held.alert.ask {
            Ask::Question { index, .. } => {
                held.opened = true;
                held.note = "";
                let id = held.alert.id.clone();
                self.dictate(now_ms, id, index);
            }
            _ => {
                let alert = held.alert.clone();
                self.select_chat(&alert);
                self.open_mic(now_ms);
            }
        }
    }

    fn dictate(&mut self, now_ms: u64, id: String, question: u8) {
        let back = Back {
            screen: self.screen,
            turn: self.turn,
            sent: self.sent.take(),
        };
        // The page or the confirmation under the alert would hide the microphone.
        self.leave_browsing();
        let turn = self.start_take(now_ms);
        if let Some(held) = self.alerts.shown.as_mut() {
            held.answer = Answer::Dictating { turn, back };
        }
        self.send(ToPhone::Dictate { turn, id, question });
    }

    /// Gives the screen back to the exchange under a dictated take. The caller then says what
    /// becomes of the answer.
    fn end_dictation(&mut self) {
        let Some(held) = self.alerts.shown.as_mut() else {
            return;
        };
        let Answer::Dictating { back, .. } = held.answer else {
            return;
        };
        held.since = None;
        self.screen = back.screen;
        self.turn = back.turn;
        self.sent = back.sent;
    }

    fn dictated_turn(&self) -> Option<Turn> {
        match self.alerts.shown.as_ref()?.answer {
            Answer::Dictating { turn, .. } => Some(turn),
            _ => None,
        }
    }

    /// The end of a dictated take: sent if something was said, dropped otherwise. `false` when
    /// the take is not a dictated one.
    pub(super) fn close_dictation(&mut self, now_ms: u64, spoken: bool) -> bool {
        let Some(turn) = self.dictated_turn() else {
            return false;
        };
        if !spoken {
            self.cancel_dictation("");
            self.chime(Chime::Cancelled);
        } else {
            self.send(ToPhone::Send(turn));
            self.end_dictation();
            if let Some(held) = self.alerts.shown.as_mut() {
                held.note = "";
                held.chosen.clear();
                held.answer = Answer::Waiting {
                    turn: Some(turn),
                    until: now_ms.saturating_add(DICTATED_WAIT_MS),
                };
            }
            self.chime(Chime::Sent);
        }
        self.present_alert(now_ms);
        true
    }

    pub(super) fn cancel_dictation(&mut self, note: &'static str) -> bool {
        let Some(turn) = self.dictated_turn() else {
            return false;
        };
        self.send(ToPhone::Discard(turn));
        self.end_dictation();
        self.give_back(note);
        true
    }

    /// The phone gave up on a dictated take. `false` when `turn` is not one.
    pub(super) fn dictation_failed(&mut self, turn: Turn, failure: Failure) -> bool {
        if self.dictated_turn() == Some(turn) {
            return self.cancel_dictation(failure_note(failure));
        }
        let awaited = self.alerts.shown.as_ref().is_some_and(
            |held| matches!(held.answer, Answer::Waiting { turn: Some(t), .. } if t == turn),
        );
        if awaited {
            self.give_back(failure_note(failure));
        }
        awaited
    }

    /// What the exchange under a dictation learns meanwhile goes to what the take gives back.
    /// `false` when the message is not about that exchange.
    pub(super) fn under_dictation(&mut self, now_ms: u64, message: &FromPhone) -> bool {
        let Some(Answer::Dictating { mut back, turn }) =
            self.alerts.shown.as_ref().map(|held| held.answer)
        else {
            return false;
        };
        match *message {
            FromPhone::Understood(t, ref heard) if back.turn == Some(t) => {
                self.heard.clone_from(heard);
            }
            FromPhone::Answer {
                turn: t,
                ref text,
                cut,
            } if back.turn == Some(t) => {
                self.text.clone_from(text);
                self.cut = cut;
                back.screen = Screen::Answer;
                self.active_ms = now_ms;
            }
            FromPhone::Approval(t) if back.turn == Some(t) => {
                back.screen = Screen::Approval;
                self.active_ms = now_ms;
            }
            FromPhone::Failed(t, failure) if back.turn == Some(t) => {
                back.screen = Screen::Failure(failure);
                back.turn = None;
                self.call_open = false;
                self.active_ms = now_ms;
            }
            _ => return false,
        }
        if let Some(held) = self.alerts.shown.as_mut() {
            held.answer = Answer::Dictating { turn, back };
        }
        true
    }

    /// An answer under way is lost with the link.
    pub(super) fn alert_link_lost(&mut self) {
        self.alerts.requested = None;
        if !self.cancel_dictation(NO_PHONE) && self.awaits_result() {
            self.give_back(NO_PHONE);
        }
    }

    /// Sends a choice or a decision, once, if the phone is there.
    fn answer_alert(&mut self, now_ms: u64, message: ToPhone) {
        let linked = self.linked;
        let Some(held) = self.alerts.shown.as_mut() else {
            return;
        };
        if !linked {
            held.note = NO_PHONE;
            return;
        }
        held.note = "";
        held.answer = Answer::Waiting {
            turn: None,
            until: now_ms.saturating_add(CHOICE_WAIT_MS),
        };
        self.send(message);
    }

    /// The alert that a touch on a button may answer now.
    fn answerable(&mut self, now_ms: u64) -> Option<&Held> {
        self.tick(now_ms);
        self.active_ms = now_ms;
        let held = self.touched_alert(now_ms)?;
        (held.opened && matches!(held.answer, Answer::Idle)).then_some(held)
    }

    /// A choice of the question, ranked from 0.
    pub fn pick_choice(&mut self, now_ms: u64, choice: usize) {
        let Some(held) = self.answerable(now_ms) else {
            return;
        };
        let Ask::Question {
            index, ref choices, ..
        } = held.alert.ask
        else {
            return;
        };
        let Some(rank) = u8::try_from(choice).ok().filter(|_| choice < choices.len()) else {
            return;
        };
        let id = held.alert.id.clone();
        let label = choices[usize::from(rank)].label.clone();
        let message = ToPhone::Choose {
            id,
            question: index,
            choice: rank,
        };
        self.answer_alert(now_ms, message);
        if let Some(held) = self.alerts.shown.as_mut() {
            held.chosen = label;
        }
    }

    pub fn decide(&mut self, now_ms: u64, allow: bool) {
        let allowed = self.can_allow();
        let Some(held) = self.answerable(now_ms) else {
            return;
        };
        if !matches!(held.alert.ask, Ask::Permission { .. }) || allow && !allowed {
            return;
        }
        let id = held.alert.id.clone();
        self.answer_alert(now_ms, ToPhone::Decide { id, allow });
    }

    /// The scene shows the end of the permission. No touch is needed for that.
    pub fn read_to_end(&mut self, now_ms: u64) {
        self.tick(now_ms);
        if self.screen() == Screen::Permission
            && let Some(held) = self.alerts.shown.as_mut()
        {
            held.read = true;
        }
    }

    /// A permission that is whole, drawable and read to its end.
    pub(super) fn can_allow(&self) -> bool {
        self.visible_alert().is_some_and(|held| {
            matches!(held.answer, Answer::Idle)
                && matches!(held.alert.ask, Ask::Permission { cut: false, .. })
                && held.drawable
                && held.read
        })
    }

    /// A line of the waiting list: asks the phone what it holds.
    pub fn open_waiting(&mut self, now_ms: u64, row: usize) {
        self.tick(now_ms);
        self.active_ms = now_ms;
        let listed = matches!(self.screen(), Screen::Home | Screen::Conversations);
        let Some(line) = self.alerts.waiting.get(row) else {
            return;
        };
        if !listed || !self.linked {
            return;
        }
        let id = line.id.clone();
        self.alerts.requested = Some(id.clone());
        self.send(ToPhone::OpenAlert(id));
    }

    /// BOOT over an alert closes it; the request stays in the list.
    fn ignore_alert(&mut self, now_ms: u64) {
        // The result of an answer in flight is still to be shown; the wait is bounded.
        if self.awaits_result() {
            return;
        }
        self.alerts.shown = None;
        // The one behind it is new on screen.
        self.present_alert(now_ms);
    }

    /// Whether "Autoriser" may ever be offered for the permission on screen.
    pub(super) fn allowable(&self) -> bool {
        self.visible_alert().is_some_and(|held| {
            matches!(held.alert.ask, Ask::Permission { cut: false, .. }) && held.drawable
        })
    }

    /// Once the request is answered for good: the label of the choice sent, or "".
    pub(super) fn answered_with(&self) -> Option<&str> {
        let held = self.visible_alert()?;
        matches!(held.answer, Answer::Done { .. }).then_some(held.chosen.as_str())
    }

    pub(super) fn alert_view(&self) -> (Option<&Alert>, &'static str, bool) {
        match self.visible_alert() {
            Some(held) => (
                Some(&held.alert),
                held.note,
                matches!(held.answer, Answer::Waiting { .. } | Answer::Done { .. }),
            ),
            None => (None, "", false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::badge::browse::{SLEEP_MS, ScrollEdge};
    use crate::badge::messages::{Choice, FromPhone};
    use crate::badge::state::tests::{answer, answered, drain, linked, speak, working};
    use crate::badge::state::{Effect, SILENCE_MS};
    use alloc::vec;

    const EDGE: ScrollEdge = ScrollEdge {
        top: true,
        bottom: true,
    };

    fn question(index: u8) -> Ask {
        Ask::Question {
            index,
            count: 2,
            text: String::from("Quand ?"),
            choices: vec![Choice {
                label: String::from("Demain"),
                detail: String::new(),
            }],
            other: true,
        }
    }

    fn permission(text: &str, cut: bool) -> Ask {
        Ask::Permission {
            tool: String::from("run"),
            text: String::from(text),
            cut,
        }
    }

    fn message() -> Ask {
        Ask::Message {
            chat: String::from("c1"),
            text: String::from("Fini."),
        }
    }

    fn alert(id: &str, ask: Ask) -> FromPhone {
        FromPhone::Alert(Alert {
            id: String::from(id),
            title: String::from("Essai"),
            sound: true,
            ask,
        })
    }

    fn result(id: &str, outcome: Outcome) -> FromPhone {
        FromPhone::AlertResult(String::from(id), outcome)
    }

    fn sent(message: ToPhone) -> Effect {
        Effect::Phone(message)
    }

    fn received(id: &str) -> Effect {
        sent(ToPhone::AlertReceived(String::from(id)))
    }

    fn tap(badge: &mut Badge, now: u64) {
        badge.gesture(now, &Gesture::Tap(1, 1), EDGE);
    }

    /// An alert shown at 1,000.
    fn alerted(ask: Ask) -> Badge {
        let mut badge = linked();
        badge.phone(1_000, alert("a", ask));
        drain(&mut badge);
        badge
    }

    /// The same, opened at 2,000.
    fn opened(ask: Ask) -> Badge {
        let mut badge = alerted(ask);
        tap(&mut badge, 2_000);
        badge
    }

    fn id(badge: &Badge) -> &str {
        badge.view(0).alert.map_or("", |alert| alert.id.as_str())
    }

    fn note(badge: &Badge) -> &'static str {
        badge.view(0).alert_note
    }

    #[test]
    fn an_alert_wakes_the_badge() {
        let mut badge = linked();
        badge.tick(SLEEP_MS);
        assert_eq!(badge.screen(), Screen::Asleep);
        assert_eq!(drain(&mut badge), [sent(ToPhone::Awake(false))]);
        badge.phone(100_000, alert("a", question(0)));
        assert_eq!(badge.screen(), Screen::Alert);
        assert_eq!(
            drain(&mut badge),
            [
                received("a"),
                sent(ToPhone::Awake(true)),
                Effect::Chime(Chime::Alert)
            ]
        );
    }

    #[test]
    fn an_alert_waits_for_the_end_of_an_exchange() {
        let mut listening = linked();
        listening.button(0, Button::Pwr);
        let working = working();
        let mut pairing = linked();
        pairing.phone(0, FromPhone::PairingCode(Some(1)));
        let mut speaking = answered();
        speak(&mut speaking);
        let mut networks = linked();
        networks.browsing = Some(Screen::Networks);
        let mut password = linked();
        password.browsing = Some(Screen::Password);
        let mut update = linked();
        update.browsing = Some(Screen::Update);
        for mut badge in [
            listening, working, pairing, speaking, networks, password, update,
        ] {
            let before = badge.screen();
            drain(&mut badge);
            badge.phone(1_000, alert("a", question(0)));
            assert_eq!(badge.screen(), before);
            assert_eq!(drain(&mut badge), [received("a")]);
        }

        let mut badge = answered();
        speak(&mut badge);
        badge.phone(400, alert("a", question(0)));
        drain(&mut badge);
        badge.phone(500, FromPhone::Speaking(1, false));
        assert_eq!(badge.screen(), Screen::Alert);
        assert_eq!(drain(&mut badge), [Effect::Chime(Chime::Alert)]);

        let mut badge = working_approval();
        badge.phone(500, alert("a", question(0)));
        assert_eq!(badge.screen(), Screen::Alert);
    }

    fn working_approval() -> Badge {
        let mut badge = working();
        badge.phone(300, FromPhone::Approval(1));
        drain(&mut badge);
        badge
    }

    #[test]
    fn a_block_is_not_hidden_by_a_message() {
        let mut badge = alerted(question(0));
        badge.phone(1_100, alert("m", message()));
        assert_eq!(id(&badge), "a");
        badge.phone(1_200, alert("p", permission("x", false)));
        assert_eq!(id(&badge), "p");
        // The message waits behind the newer block.
        badge.button(1_800, Button::Boot);
        badge.tick(1_900);
        assert_eq!(id(&badge), "m");
        // Waiting, a message does not replace a block either.
        let mut badge = opened(question(0));
        badge.phone(2_100, alert("p", permission("x", false)));
        badge.phone(2_200, alert("m", message()));
        badge.button(2_500, Button::Boot);
        badge.tick(2_600);
        assert_eq!(id(&badge), "p");
    }

    #[test]
    fn an_open_alert_is_not_replaced() {
        let mut badge = opened(question(0));
        badge.phone(3_000, alert("b", question(0)));
        assert_eq!((badge.screen(), id(&badge)), (Screen::Question, "a"));
    }

    #[test]
    fn a_touch_meant_for_the_last_screen_does_nothing() {
        let mut badge = alerted(permission("x", false));
        tap(&mut badge, 1_000 + TOUCH_GUARD_MS - 1);
        assert_eq!(badge.screen(), Screen::Alert);
        tap(&mut badge, 1_000 + TOUCH_GUARD_MS);
        assert_eq!(badge.screen(), Screen::Permission);
        // The touch that opened chooses nothing.
        badge.read_to_end(1_500);
        badge.decide(1_600, true);
        assert_eq!(drain(&mut badge), []);
        // The next question of the request starts the guard again.
        let mut badge = opened(question(0));
        badge.pick_choice(3_000, 0);
        drain(&mut badge);
        badge.phone(3_100, alert("a", question(1)));
        badge.pick_choice(3_200, 0);
        assert_eq!(drain(&mut badge), [received("a")]);
        badge.pick_choice(3_100 + TOUCH_GUARD_MS, 0);
        assert_eq!(drain(&mut badge).len(), 1);
    }

    #[test]
    fn pwr_never_allows() {
        for mut badge in [
            alerted(permission("x", false)),
            opened(permission("x", false)),
        ] {
            let before = badge.screen();
            badge.read_to_end(2_600);
            badge.button(3_000, Button::Pwr);
            assert_eq!(badge.screen(), before);
            assert_eq!(drain(&mut badge), []);
        }
    }

    fn dictating(mut badge: Badge) -> Badge {
        badge.button(3_000, Button::Pwr);
        assert_eq!(badge.screen(), Screen::Listening);
        badge
    }

    #[test]
    fn pwr_dictates_to_a_question() {
        let mut badge = dictating(alerted(question(1)));
        let dictate = sent(ToPhone::Dictate {
            turn: 1,
            id: String::from("a"),
            question: 1,
        });
        assert_eq!(drain(&mut badge), [Effect::Chime(Chime::Open), dictate]);
        badge.level(3_100, 0.5);
        badge.button(3_200, Button::Pwr);
        assert_eq!(badge.screen(), Screen::Question);
        assert!(badge.view(3_200).alert_locked);
        assert_eq!(
            drain(&mut badge),
            [sent(ToPhone::Send(1)), Effect::Chime(Chime::Sent)]
        );
        badge.tick(3_200 + DICTATED_WAIT_MS - 1);
        assert!(badge.view(0).alert_locked);
        badge.phone(62_000, result("a", Outcome::Sent));
        assert_eq!(note(&badge), "Réponse envoyée");
        badge.tick(62_000 + RESULT_MS);
        assert_eq!(badge.screen(), Screen::Home);

        // BOOT and silence drop the phrase and give the question back.
        for discard in [true, false] {
            let mut badge = dictating(opened(question(0)));
            drain(&mut badge);
            if discard {
                badge.button(3_100, Button::Boot);
            } else {
                badge.tick(3_000 + SILENCE_MS);
            }
            assert_eq!(badge.screen(), Screen::Question);
            assert_eq!(
                drain(&mut badge),
                [sent(ToPhone::Discard(1)), Effect::Chime(Chime::Cancelled)]
            );
        }
    }

    #[test]
    fn a_dictated_answer_that_fails_keeps_the_question() {
        for (failure, text) in [
            (Failure::NotUnderstood, "Je n'ai pas compris"),
            (Failure::NoNetwork, "Pas de réseau"),
            (Failure::SessionExpired, "Reconnecte-toi sur le téléphone"),
            (Failure::ModelFailed, "L'envoi a échoué"),
        ] {
            let mut badge = dictating(opened(question(0)));
            badge.level(3_100, 0.5);
            badge.button(3_200, Button::Pwr);
            badge.phone(3_300, FromPhone::Failed(1, failure));
            assert_eq!((badge.screen(), note(&badge)), (Screen::Question, text));
            assert!(!badge.view(0).alert_locked);
        }
        for speak in [true, false] {
            let mut badge = dictating(opened(question(0)));
            if speak {
                badge.level(3_100, 0.5);
                badge.button(3_200, Button::Pwr);
            }
            drain(&mut badge);
            badge.phone(3_300, FromPhone::Link(false));
            assert_eq!(badge.screen(), Screen::Question);
            assert_eq!(note(&badge), "Téléphone introuvable");
            assert!(!badge.view(0).alert_locked);
        }
    }

    #[test]
    fn dictating_leaves_the_exchange_as_it_was() {
        let mut badge = working_approval();
        badge.phone(500, alert("a", question(0)));
        badge.button(3_000, Button::Pwr);
        badge.level(3_100, 0.5);
        badge.button(3_200, Button::Pwr);
        badge.phone(3_300, result("a", Outcome::Sent));
        badge.tick(3_300 + RESULT_MS);
        assert_eq!(badge.screen(), Screen::Approval);
        // The call of the exchange still ends, whichever turn the phone names.
        badge.phone(7_000, FromPhone::CallClosed(2));
        badge.tick(7_000 + SLEEP_MS);
        assert_eq!(badge.screen(), Screen::Asleep);

        // The voice of an answer whose take was dictated over still plays.
        let mut badge = answered();
        badge.phone(500, alert("a", question(0)));
        badge.button(3_000, Button::Pwr);
        badge.button(3_200, Button::Boot);
        speak(&mut badge);
        assert!(badge.view(3_200).speaking);
    }

    #[test]
    fn pwr_answers_a_message_in_its_chat() {
        let mut badge = alerted(message());
        badge.button(2_000, Button::Pwr);
        assert_eq!(badge.screen(), Screen::Listening);
        assert_eq!(badge.view(2_000).current, Some("c1"));
        assert_eq!(
            drain(&mut badge),
            [
                sent(ToPhone::Select(String::from("c1"))),
                Effect::Chime(Chime::Open),
                sent(ToPhone::Start(1))
            ]
        );

        // A touch shows the chat instead.
        let mut badge = opened(message());
        assert_eq!(badge.screen(), Screen::Messages);
        assert_eq!(
            drain(&mut badge),
            [
                sent(ToPhone::Select(String::from("c1"))),
                sent(ToPhone::AskMessages)
            ]
        );
        assert!(badge.view(0).alert.is_none());
    }

    #[test]
    fn boot_ignores_and_the_list_keeps_it() {
        let mut badge = alerted(question(0));
        let line = Waiting {
            id: String::from("a"),
            kind: Kind::Question,
            title: String::from("Essai"),
            text: String::from("Quand ?"),
        };
        badge.phone(
            1_100,
            FromPhone::Waiting {
                items: vec![line],
                count: 3,
            },
        );
        badge.button(1_500, Button::Boot);
        assert_eq!(badge.screen(), Screen::Home);
        assert_eq!(drain(&mut badge), []);
        assert_eq!(badge.view(0).waiting.len(), 1);
        assert_eq!(badge.view(0).waiting_count, 3);
        badge.open_waiting(1_600, 0);
        assert_eq!(
            drain(&mut badge),
            [sent(ToPhone::OpenAlert(String::from("a")))]
        );
        badge.phone(1_700, alert("a", question(0)));
        assert_eq!(badge.screen(), Screen::Question);
    }

    #[test]
    fn a_permission_is_shown_exactly() {
        let mut badge = opened(permission("# a **b** __c__\r\n\td", false));
        badge.read_to_end(3_000);
        let Some(Ask::Permission { text, .. }) = badge.view(0).alert.map(|a| &a.ask) else {
            panic!("no permission");
        };
        assert_eq!(text, "# a **b** __c__\n    d");
        assert!(badge.view(0).can_allow);

        let mut badge = opened(permission("rm 🙂", false));
        badge.read_to_end(3_000);
        let Some(Ask::Permission { text, .. }) = badge.view(0).alert.map(|a| &a.ask) else {
            panic!("no permission");
        };
        assert_eq!(text, "rm ?");
        assert!(!badge.view(0).can_allow);
        badge.decide(3_000, true);
        assert_eq!(drain(&mut badge), []);
    }

    #[test]
    fn allowing_needs_the_whole_text() {
        let mut badge = opened(permission("x", true));
        badge.read_to_end(3_000);
        assert!(!badge.view(0).can_allow);
        let mut badge = opened(permission("x", false));
        badge.decide(3_000, true);
        assert_eq!(drain(&mut badge), []);
        badge.read_to_end(3_100);
        badge.decide(3_200, true);
        let allow = sent(ToPhone::Decide {
            id: String::from("a"),
            allow: true,
        });
        assert_eq!(drain(&mut badge), [allow]);
        // Refusing needs nothing.
        let mut badge = opened(permission("x", true));
        badge.decide(3_000, false);
        assert_eq!(drain(&mut badge).len(), 1);
    }

    #[test]
    fn one_answer_at_a_time() {
        let mut badge = opened(question(0));
        badge.pick_choice(3_000, 0);
        badge.pick_choice(3_000, 0);
        badge.button(3_100, Button::Pwr);
        let choose = sent(ToPhone::Choose {
            id: String::from("a"),
            question: 0,
            choice: 0,
        });
        assert_eq!(drain(&mut badge), [choose]);
    }

    #[test]
    fn a_silent_phone_gives_the_screen_back() {
        let mut badge = opened(question(0));
        badge.pick_choice(3_000, 0);
        badge.tick(3_000 + CHOICE_WAIT_MS - 1);
        assert!(badge.view(0).alert_locked);
        badge.tick(3_000 + CHOICE_WAIT_MS);
        assert!(!badge.view(0).alert_locked);
        assert_eq!(note(&badge), "L'envoi a échoué");
        assert_eq!(badge.screen(), Screen::Question);
    }

    #[test]
    fn nothing_leaves_without_a_link() {
        for ask in [question(0), permission("x", false), message()] {
            let mut badge = alerted(ask);
            badge.phone(1_100, FromPhone::Link(false));
            tap(&mut badge, 2_000);
            badge.pick_choice(3_000, 0);
            badge.decide(3_000, false);
            if badge.screen() != Screen::Permission {
                badge.button(3_100, Button::Pwr);
            }
            assert_eq!(drain(&mut badge), []);
            assert_eq!(note(&badge), "Téléphone introuvable");
        }
    }

    #[test]
    fn gone_while_answering() {
        let gone = FromPhone::AlertGone(String::from("a"));
        let mut badge = opened(question(0));
        badge.phone(3_000, gone.clone());
        assert_eq!(badge.screen(), Screen::Home);

        let mut badge = opened(question(0));
        badge.pick_choice(3_000, 0);
        badge.phone(3_100, gone);
        assert_eq!(badge.screen(), Screen::Question);
        badge.phone(3_200, result("a", Outcome::AlreadyHandled));
        assert_eq!(note(&badge), "Déjà traité");
        badge.tick(3_200 + RESULT_MS);
        assert_eq!(badge.screen(), Screen::Home);
    }

    #[test]
    fn the_alert_beep_follows_the_setting() {
        let mut badge = linked();
        badge.phone(0, FromPhone::Settings { beep: false });
        badge.phone(1_000, alert("a", question(0)));
        assert_eq!(drain(&mut badge), [received("a")]);
    }

    #[test]
    fn it_sleeps_again_after_30_seconds() {
        let mut badge = alerted(question(0));
        badge.tick(1_000 + ALERT_SLEEP_MS - 1);
        assert_eq!(badge.screen(), Screen::Alert);
        badge.tick(1_000 + ALERT_SLEEP_MS);
        assert_eq!(badge.screen(), Screen::Asleep);
        assert_eq!(drain(&mut badge), [sent(ToPhone::Awake(false))]);
        badge.wake(40_000);
        assert_eq!(badge.screen(), Screen::Home);
    }

    fn line(id: &str, kind: Kind) -> Waiting {
        Waiting {
            id: String::from(id),
            kind,
            title: String::from("Essai"),
            text: String::new(),
        }
    }

    fn listed(badge: &mut Badge, kind: Kind) {
        let items = vec![line("a", kind)];
        badge.phone(1_100, FromPhone::Waiting { items, count: 1 });
    }

    #[test]
    fn a_message_line_opens_its_chat_and_leaves_the_list() {
        let mut badge = linked();
        listed(&mut badge, Kind::Message);
        badge.open_waiting(1_200, 0);
        drain(&mut badge);
        badge.phone(1_300, alert("a", message()));
        assert_eq!(badge.screen(), Screen::Messages);
        assert_eq!(badge.view(0).waiting_count, 0);
        assert_eq!(
            drain(&mut badge),
            [
                received("a"),
                sent(ToPhone::Select(String::from("c1"))),
                sent(ToPhone::AskMessages)
            ]
        );
    }

    #[test]
    fn choosing_the_chat_closes_its_alert() {
        let mut badge = answered();
        let chat = crate::badge::messages::Conversation {
            id: String::from("c1"),
            title: String::from("Essai"),
            when: String::new(),
        };
        badge.phone(0, FromPhone::Conversations(vec![chat]));
        listed(&mut badge, Kind::Message);
        badge.browsing = Some(Screen::Conversations);
        // A voice is being said, so the alert waits behind the list.
        speak(&mut badge);
        badge.phone(1_200, alert("a", message()));
        badge.choose(1_200, 1);
        badge.tick(1_300);
        assert_eq!(badge.screen(), Screen::Home);
        assert_eq!(badge.view(0).waiting_count, 0);
    }

    /// A question dictated from 3,000 and sent at 3,200.
    fn dictated_and_sent() -> Badge {
        let mut badge = dictating(opened(question(0)));
        badge.level(3_100, 0.5);
        badge.button(3_200, Button::Pwr);
        drain(&mut badge);
        badge
    }

    #[test]
    fn dictating_leaves_the_consulted_page() {
        for (page, forgetting) in [
            (Screen::Conversations, false),
            (Screen::Messages, false),
            (Screen::Settings, false),
            (Screen::Settings, true),
        ] {
            let mut badge = linked();
            badge.browsing = Some(page);
            badge.forgetting = forgetting;
            badge.phone(1_000, alert("a", question(0)));
            badge.button(2_000, Button::Pwr);
            assert_eq!(badge.screen(), Screen::Listening);
            assert!(!badge.view(2_000).confirm_forget);
        }
    }

    #[test]
    fn a_button_meant_for_the_last_screen_does_nothing() {
        for button in [Button::Pwr, Button::Boot] {
            let mut badge = alerted(question(0));
            badge.button(1_000 + TOUCH_GUARD_MS - 1, button);
            assert_eq!((badge.screen(), id(&badge)), (Screen::Alert, "a"));
            assert_eq!(drain(&mut badge), []);
            // The next question, then a failure that brings it back.
            let mut badge = opened(question(0));
            badge.phone(3_000, alert("a", question(1)));
            drain(&mut badge);
            badge.button(3_100, button);
            assert_eq!(
                (badge.screen(), drain(&mut badge)),
                (Screen::Question, vec![])
            );
            badge.pick_choice(4_000, 0);
            badge.phone(5_000, result("a", Outcome::NoNetwork));
            drain(&mut badge);
            badge.button(5_100, button);
            assert_eq!(
                (badge.screen(), drain(&mut badge)),
                (Screen::Question, vec![])
            );
        }
    }

    #[test]
    fn the_note_of_an_expired_wait_is_seen() {
        let mut badge = dictated_and_sent();
        let expired = 3_200 + DICTATED_WAIT_MS;
        badge.tick(expired);
        assert_eq!(
            (badge.screen(), note(&badge)),
            (Screen::Question, "L'envoi a échoué")
        );
        badge.tick(expired + ALERT_SLEEP_MS - 1);
        assert_eq!(badge.screen(), Screen::Question);
    }

    #[test]
    fn an_alert_never_seen_wakes_the_badge_after_the_one_shown() {
        let mut badge = opened(question(0));
        badge.phone(2_100, alert("b", question(0)));
        drain(&mut badge);
        badge.tick(2_100 + ALERT_SLEEP_MS);
        assert_eq!(badge.screen(), Screen::Asleep);
        badge.tick(2_101 + ALERT_SLEEP_MS);
        assert_eq!((badge.screen(), id(&badge)), (Screen::Alert, "b"));
        assert_eq!(
            drain(&mut badge),
            [
                sent(ToPhone::Awake(false)),
                sent(ToPhone::Awake(true)),
                Effect::Chime(Chime::Alert)
            ]
        );
    }

    #[test]
    fn what_comes_under_a_dictation_is_kept() {
        for (message, screen) in [
            (answer(1), Screen::Answer),
            (FromPhone::Approval(1), Screen::Approval),
            (
                FromPhone::Failed(1, Failure::NoNetwork),
                Screen::Failure(Failure::NoNetwork),
            ),
        ] {
            let mut badge = working_approval();
            badge.phone(500, alert("a", question(0)));
            badge.button(3_000, Button::Pwr);
            badge.phone(3_100, message);
            assert_eq!(badge.screen(), Screen::Listening);
            badge.button(3_200, Button::Boot);
            badge.phone(3_300, FromPhone::AlertGone(String::from("a")));
            badge.tick(4_000);
            assert_eq!(badge.view(0).main, screen);
        }
    }

    #[test]
    fn a_request_handled_elsewhere_closes_however_its_answer_ends() {
        let gone = FromPhone::AlertGone(String::from("a"));
        let mut cancelled = dictating(opened(question(0)));
        cancelled.phone(3_050, gone.clone());
        cancelled.button(3_100, Button::Boot);
        let mut failed = dictated_and_sent();
        failed.phone(3_300, gone.clone());
        failed.phone(3_400, FromPhone::Failed(1, Failure::NotUnderstood));
        let mut lost = dictated_and_sent();
        lost.phone(3_300, gone);
        lost.phone(3_400, FromPhone::Link(false));
        for badge in [cancelled, failed, lost] {
            assert_eq!(badge.screen(), Screen::Home);
        }
    }

    #[test]
    fn a_line_opened_late_does_not_replace_an_answer_in_flight() {
        for answering in [true, false] {
            let mut badge = linked();
            let items = vec![line("b", Kind::Question)];
            badge.phone(0, FromPhone::Waiting { items, count: 1 });
            badge.open_waiting(100, 0);
            badge.phone(1_000, alert("a", question(0)));
            tap(&mut badge, 2_000);
            if answering {
                badge.pick_choice(3_000, 0);
            }
            badge.phone(3_100, alert("b", question(0)));
            assert_eq!(id(&badge), if answering { "a" } else { "b" });
            // It is not lost: it comes once the answer is over.
            if answering {
                badge.phone(3_200, result("a", Outcome::Sent));
                badge.tick(3_200 + RESULT_MS);
                assert_eq!(id(&badge), "b");
            }
        }
    }

    #[test]
    fn boot_leaves_an_answer_in_flight() {
        let mut badge = opened(question(0));
        badge.pick_choice(3_000, 0);
        drain(&mut badge);
        badge.button(4_000, Button::Boot);
        assert_eq!(
            (badge.screen(), drain(&mut badge)),
            (Screen::Question, vec![])
        );
        assert!(badge.view(0).alert_locked);
    }

    #[test]
    fn an_answered_request_offers_nothing() {
        let mut badge = opened(permission("x", false));
        badge.read_to_end(3_000);
        badge.decide(3_000, false);
        badge.phone(3_100, result("a", Outcome::Refused));
        assert!(!badge.view(0).can_allow);
        assert!(badge.view(0).alert_locked);
    }

    #[test]
    fn a_new_link_learns_whether_the_badge_rests() {
        let mut badge = linked();
        badge.phone(100, FromPhone::Link(false));
        badge.phone(200, FromPhone::Link(true));
        assert_eq!(drain(&mut badge), [sent(ToPhone::Awake(true))]);
        badge.phone(300, FromPhone::Link(false));
        badge.tick(300 + SLEEP_MS);
        badge.phone(100_000, FromPhone::Link(true));
        assert_eq!(drain(&mut badge), [sent(ToPhone::Awake(false))]);
    }

    #[test]
    fn a_stuck_speaker_does_not_hold_an_alert_back() {
        let mut badge = linked();
        badge.playing(0, true);
        badge.phone(1_000, alert("a", question(0)));
        assert_eq!(badge.screen(), Screen::Home);
        badge.tick(PLAYING_LIMIT_MS);
        assert_eq!(badge.screen(), Screen::Alert);
    }

    #[test]
    fn the_next_question_ends_the_wait() {
        let mut chosen = opened(question(0));
        chosen.pick_choice(3_000, 0);
        for mut badge in [chosen, dictated_and_sent()] {
            badge.phone(3_300, alert("a", question(1)));
            assert_eq!(badge.screen(), Screen::Question);
            assert!(!badge.view(0).alert_locked);
            assert_eq!(note(&badge), "");
            drain(&mut badge);
            badge.pick_choice(4_000, 0);
            assert_eq!(drain(&mut badge).len(), 1);
        }
    }

    #[test]
    fn a_success_that_comes_after_the_wait_is_shown() {
        for outcome in [
            Outcome::Sent,
            Outcome::Allowed,
            Outcome::Refused,
            Outcome::AlreadyHandled,
        ] {
            let mut badge = opened(permission("x", false));
            badge.read_to_end(3_000);
            badge.decide(3_000, true);
            badge.tick(3_000 + CHOICE_WAIT_MS);
            badge.phone(17_000, result("a", outcome));
            assert_eq!(note(&badge), outcome_note(outcome));
            assert!(badge.view(0).alert_locked && !badge.view(0).can_allow);
            badge.tick(17_000 + RESULT_MS);
            assert_eq!(badge.screen(), Screen::Home);
        }
        // A late failure says nothing more.
        let mut badge = opened(question(0));
        badge.pick_choice(3_000, 0);
        badge.tick(3_000 + CHOICE_WAIT_MS);
        badge.phone(17_000, result("a", Outcome::NoNetwork));
        assert_eq!(note(&badge), "L'envoi a échoué");
        assert!(!badge.view(0).alert_locked);
    }

    #[test]
    fn a_late_result_counts_only_for_the_content_that_waited() {
        // The next question came after the wait of the first was lost with the link.
        let mut badge = dictated_and_sent();
        badge.phone(4_000, FromPhone::Link(false));
        badge.phone(5_000, FromPhone::Link(true));
        badge.phone(6_000, alert("a", question(1)));
        badge.phone(7_000, result("a", Outcome::AlreadyHandled));
        assert_eq!((badge.screen(), note(&badge)), (Screen::Question, ""));
        assert!(!badge.view(0).alert_locked);
        // A content that never waited takes no result, even after a dropped take.
        let mut badge = dictating(opened(question(0)));
        badge.button(3_100, Button::Boot);
        badge.phone(4_000, result("a", Outcome::Sent));
        assert!(!badge.view(0).alert_locked);
    }

    fn list(badge: &mut Badge, now: u64, ids: &[&str], count: u16) {
        let items = ids.iter().map(|id| line(id, Kind::Question)).collect();
        badge.phone(now, FromPhone::Waiting { items, count });
    }

    #[test]
    fn a_complete_list_drops_what_it_no_longer_holds() {
        for mut badge in [alerted(question(0)), opened(question(0))] {
            // Ten lines of more say nothing of the rest.
            list(&mut badge, 3_000, &["z"], 2);
            assert_eq!(id(&badge), "a");
            list(&mut badge, 3_100, &["a"], 1);
            assert_eq!(id(&badge), "a");
            list(&mut badge, 3_200, &[], 0);
            assert_eq!(badge.screen(), Screen::Home);
        }

        // The one that waits goes too, without ringing.
        let mut badge = opened(question(0));
        badge.phone(2_100, alert("b", question(0)));
        drain(&mut badge);
        list(&mut badge, 3_000, &[], 0);
        badge.tick(4_000);
        assert_eq!(badge.screen(), Screen::Home);
        assert_eq!(drain(&mut badge), []);

        // An answer under way ends first.
        for mut badge in [dictating(opened(question(0))), dictated_and_sent()] {
            list(&mut badge, 3_250, &[], 0);
            assert_ne!(badge.screen(), Screen::Home);
            badge.phone(3_300, FromPhone::Failed(1, Failure::NoNetwork));
            assert_eq!(badge.screen(), Screen::Home);
        }
    }

    #[test]
    fn a_question_sent_again_ends_the_wait() {
        let mut badge = opened(question(1));
        badge.pick_choice(3_000, 0);
        badge.phone(3_100, alert("a", question(0)));
        assert_eq!(badge.screen(), Screen::Question);
        assert!(!badge.view(0).alert_locked);
    }

    #[test]
    fn forgetting_the_phone_forgets_its_alerts() {
        let mut badge = opened(question(0));
        badge.phone(2_100, alert("b", question(0)));
        badge.button(2_500, Button::Boot);
        badge.tick(2_600);
        badge.button(3_100, Button::Boot);
        listed(&mut badge, Kind::Question);
        badge.browsing = Some(Screen::Settings);
        badge.ask_forget(3_200);
        badge.answer_forget(3_300, true);
        assert!(badge.view(0).alert.is_none());
        assert_eq!(badge.view(0).waiting_count, 0);
    }
}
