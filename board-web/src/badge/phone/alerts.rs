//! The alerts of the fictitious phone: the requests that wait, and what becomes of an answer.

use board_model::badge::messages::{Alert, Ask, Choice, Kind, Outcome, ToPhone, Waiting};

use super::*;

/// How long an answer takes to reach the server.
const RESOLVE_MS: u64 = 1_000;

/// The chat of the message alert, "Semis de printemps" in the list.
const MESSAGE_CHAT: &str = "c7";

const MESSAGE: &str =
    "Tu peux semer les tomates dès la mi-février, à l'intérieur et près d'une fenêtre.";

/// The history of that chat.
pub(super) fn message_history() -> Vec<Message> {
    vec![
        message(true, "Quand semer les tomates ?"),
        message(
            false,
            &format!("{MESSAGE} Repique-les en pots quand elles ont deux vraies feuilles."),
        ),
    ]
}

type Listed = (&'static str, &'static str);

/// Questions and their choices, asked in turn.
const QUESTIONS: [(&str, &[Listed]); 3] = [
    (
        "Quel train veux-tu que je réserve pour samedi ?",
        &[
            ("Départ 8 h 12", "Direct, 3 h 40, 59 €"),
            ("Départ 10 h 46", "Un changement, 4 h 20, 38 €"),
            (
                "Aucun, on y va en voiture",
                "J'annule la recherche de train",
            ),
        ],
    ),
    (
        "Combien de nuits sur place ?",
        &[
            ("Une nuit", "Retour dimanche soir"),
            ("Deux nuits", "Retour lundi matin"),
        ],
    ),
    (
        "Faut-il réserver un hôtel ?",
        &[("Oui, près du lac", "Environ 90 € la nuit"), ("Non", "")],
    ),
];

/// The whole content, which fits on the screen.
const PERMISSION: &str = "À : camille@exemple.fr\nObjet : Horaires de samedi";
/// A content that has to be scrolled. The cut permission shows it as the beginning of a longer one.
const LONG_PERMISSION: &str = "À : camille@exemple.fr\nObjet : Horaires de samedi\nMessage : Salut Camille, notre train arrive samedi à 11 h 52. Peux-tu venir nous chercher à la gare ?\nS'il pleut, prends le grand parapluie et attends-nous sous l'horloge, près de la sortie principale.\nÀ samedi !";

#[derive(Clone, Copy, PartialEq, Eq)]
enum What {
    Question { count: u8 },
    Permission { cut: bool, long: bool },
    Message,
}

impl What {
    fn kind(self) -> Kind {
        match self {
            What::Question { .. } => Kind::Question,
            What::Permission { .. } => Kind::Permission,
            What::Message => Kind::Message,
        }
    }
}

struct Request {
    id: String,
    what: What,
    /// The question that waits for its answer.
    index: u8,
    /// Its alert has reached the badge.
    delivered: bool,
}

impl Request {
    fn alert(&self, sound: bool) -> FromPhone {
        let (title, ask) = match self.what {
            What::Question { count } => {
                let (text, choices) = QUESTIONS[usize::from(self.index)];
                let choice = |&(label, detail): &Listed| Choice {
                    label: label.into(),
                    detail: detail.into(),
                };
                let ask = Ask::Question {
                    index: self.index,
                    count,
                    text: text.into(),
                    choices: choices.iter().map(choice).collect(),
                    other: true,
                };
                ("Week-end à Annecy", ask)
            }
            What::Permission { cut, long } => {
                let ask = Ask::Permission {
                    tool: "Envoyer un e-mail".into(),
                    text: if long { LONG_PERMISSION } else { PERMISSION }.into(),
                    cut,
                };
                ("Mail à Camille", ask)
            }
            What::Message => {
                let ask = Ask::Message {
                    chat: MESSAGE_CHAT.into(),
                    text: MESSAGE.into(),
                };
                ("Semis de printemps", ask)
            }
        };
        FromPhone::Alert(Alert {
            id: self.id.clone(),
            title: title.into(),
            sound,
            ask,
        })
    }

    fn line(&self) -> Waiting {
        let FromPhone::Alert(alert) = self.alert(false) else {
            unreachable!("`alert` makes an alert");
        };
        let text = match alert.ask {
            Ask::Question { text, .. } | Ask::Message { text, .. } => text,
            Ask::Permission { tool, .. } => tool,
        };
        Waiting {
            id: alert.id,
            kind: self.what.kind(),
            title: alert.title,
            text,
        }
    }
}

enum Reply {
    Choice { question: u8 },
    Dictated { question: u8 },
    Decision { allow: bool },
}

#[derive(Default)]
pub(super) struct Alerts {
    /// Oldest first.
    requests: Vec<Request>,
    /// Answers on their way, with the time they arrive.
    due: VecDeque<(u64, String, Reply)>,
    /// The take that answers a question.
    dictation: Option<(Turn, String, u8)>,
    made: u32,
}

impl FakePhone {
    /// A button of the page: 0 question, 1 permission, 2 finished answer, 3 three questions,
    /// 4 cut permission, 5 the latest request is handled elsewhere, 6 long permission.
    pub fn alert(&mut self, now_ms: u64, kind: u8) {
        let what = match kind {
            0 => What::Question { count: 1 },
            1 => What::Permission {
                cut: false,
                long: false,
            },
            2 => What::Message,
            3 => What::Question { count: 3 },
            4 => What::Permission {
                cut: true,
                long: true,
            },
            5 => return self.handled_elsewhere(),
            6 => What::Permission {
                cut: false,
                long: true,
            },
            _ => return,
        };
        self.active_ms = now_ms;
        // One request per conversation: the new one takes the place of the old one.
        self.drop_requests(|request| request.what.kind() == what.kind());
        self.alerts.made += 1;
        let request = Request {
            id: format!("a{}", self.alerts.made),
            what,
            index: 0,
            delivered: self.linked,
        };
        let alert = request.alert(true);
        self.alerts.requests.push(request);
        if self.linked {
            self.outbox.push_back(alert);
            self.send_waiting();
        }
    }

    fn handled_elsewhere(&mut self) {
        if let Some(id) = self.alerts.requests.last().map(|r| r.id.clone()) {
            self.drop_requests(|request| request.id == id);
            self.send_waiting();
        }
    }

    fn drop_requests(&mut self, drop: impl Fn(&Request) -> bool) {
        let (gone, kept): (Vec<Request>, Vec<Request>) = std::mem::take(&mut self.alerts.requests)
            .into_iter()
            .partition(|request| drop(request));
        self.alerts.requests = kept;
        if self.linked {
            let gone = gone.into_iter().map(|r| FromPhone::AlertGone(r.id));
            self.outbox.extend(gone);
        }
    }

    /// Blocks first, the newest first.
    fn send_waiting(&mut self) {
        if !self.linked {
            return;
        }
        let mut items: Vec<Waiting> = self
            .alerts
            .requests
            .iter()
            .rev()
            .map(Request::line)
            .collect();
        items.sort_by_key(|line| line.kind == Kind::Message);
        let count = items.len() as u16;
        self.outbox.push_back(FromPhone::Waiting { items, count });
    }

    /// The link is back: the list, then one alert for what arrived meanwhile, a request before
    /// a message and the newest first.
    pub(super) fn send_alerts(&mut self) {
        if self.alerts.made == 0 {
            return;
        }
        self.send_waiting();
        let missed = self.alerts.requests.iter().filter(|r| !r.delivered);
        let first = missed.max_by_key(|r| r.what != What::Message);
        self.outbox.extend(first.map(|r| r.alert(true)));
        for request in &mut self.alerts.requests {
            request.delivered = true;
        }
    }

    /// The answers on their way, and the take that records one, are lost.
    pub(super) fn lose_answers(&mut self) {
        self.alerts.due.clear();
        self.alerts.dictation = None;
    }

    pub(super) fn handle_alert(&mut self, now_ms: u64, message: ToPhone) {
        match message {
            ToPhone::OpenAlert(id) => self.open_request(id),
            ToPhone::Choose { id, question, .. } => {
                self.answer_later(now_ms, id, Reply::Choice { question });
            }
            ToPhone::Decide { id, allow } => {
                self.answer_later(now_ms, id, Reply::Decision { allow });
            }
            ToPhone::Dictate { turn, id, question } => {
                self.start(now_ms, turn);
                self.alerts.dictation = Some((turn, id, question));
            }
            _ => {}
        }
    }

    fn open_request(&mut self, id: String) {
        match self.alerts.requests.iter().find(|r| r.id == id) {
            Some(request) => self.outbox.push_back(request.alert(false)),
            None => {
                self.outbox.push_back(FromPhone::AlertGone(id));
                self.send_waiting();
            }
        }
    }

    fn answer_later(&mut self, now_ms: u64, id: String, reply: Reply) {
        self.active_ms = now_ms;
        // As the real phone: a second touch on a request being resolved says nothing.
        let resolving = self.alerts.due.iter().any(|due| due.1 == id);
        if resolving && !matches!(reply, Reply::Dictated { .. }) {
            return;
        }
        let due = (now_ms + RESOLVE_MS, id, reply);
        self.alerts.due.push_back(due);
    }

    /// Whether the phrase of `turn` answers a question.
    pub(super) fn send_dictation(&mut self, now_ms: u64, turn: Turn) -> bool {
        let Some((_, id, question)) = self.alerts.dictation.take_if(|d| d.0 == turn) else {
            return false;
        };
        self.listening = false;
        self.answer_later(now_ms, id, Reply::Dictated { question });
        true
    }

    pub(super) fn discard_dictation(&mut self, turn: Turn) {
        self.alerts.dictation.take_if(|d| d.0 == turn);
    }

    /// The chat is read: its message waits no more.
    pub(super) fn read_chat(&mut self, chat: &str) {
        let before = self.alerts.requests.len();
        if chat == MESSAGE_CHAT {
            self.alerts.requests.retain(|r| r.what != What::Message);
        }
        if self.alerts.requests.len() < before {
            self.send_waiting();
        }
    }

    pub(super) fn answers_when_due(&mut self, now_ms: u64) {
        while self.alerts.due.front().is_some_and(|due| now_ms >= due.0) {
            if let Some((_, id, reply)) = self.alerts.due.pop_front() {
                self.active_ms = now_ms;
                self.resolve(id, reply);
            }
        }
    }

    fn resolve(&mut self, id: String, reply: Reply) {
        let Some(at) = self.alerts.requests.iter().position(|r| r.id == id) else {
            let result = FromPhone::AlertResult(id, Outcome::AlreadyHandled);
            return self.outbox.push_back(result);
        };
        let failed = match (self.fault, &reply) {
            (code::NO_NETWORK, _) => Some(Outcome::NoNetwork),
            (code::SESSION, _) => Some(Outcome::SessionExpired),
            (code::NOT_UNDERSTOOD, Reply::Dictated { .. }) => Some(Outcome::NotUnderstood),
            (code::REFUSED, Reply::Dictated { .. }) => Some(Outcome::Failed),
            _ => None,
        };
        if let Some(outcome) = failed {
            return self.outbox.push_back(FromPhone::AlertResult(id, outcome));
        }
        let request = &mut self.alerts.requests[at];
        let outcome = match (request.what, reply) {
            // A choice for another question: the current one is shown again, without sound.
            (What::Question { .. }, Reply::Choice { question }) if question != request.index => {
                let again = request.alert(false);
                return self.outbox.push_back(again);
            }
            (
                What::Question { count },
                Reply::Choice { question } | Reply::Dictated { question },
            ) => {
                if question != request.index {
                    Outcome::AlreadyHandled
                } else if question + 1 < count {
                    request.index += 1;
                    let next = request.alert(false);
                    self.outbox.push_back(next);
                    return self.send_waiting();
                } else {
                    Outcome::Sent
                }
            }
            (What::Permission { cut: true, .. }, Reply::Decision { allow: true }) => {
                Outcome::Failed
            }
            (What::Permission { .. }, Reply::Decision { allow }) => {
                if allow {
                    Outcome::Allowed
                } else {
                    Outcome::Refused
                }
            }
            _ => return,
        };
        let settled = !matches!(outcome, Outcome::Failed | Outcome::AlreadyHandled);
        self.outbox.push_back(FromPhone::AlertResult(id, outcome));
        if settled {
            self.alerts.requests.remove(at);
            self.send_waiting();
        }
    }
}

#[cfg(test)]
mod tests {
    use board_model::badge::messages::{Alert, Ask, FromPhone, Kind, Outcome, ToPhone, Waiting};

    use super::super::tests::{hear, linked};
    use super::*;

    fn alerts(heard: &[FromPhone]) -> Vec<&Alert> {
        heard
            .iter()
            .filter_map(|message| match message {
                FromPhone::Alert(alert) => Some(alert),
                _ => None,
            })
            .collect()
    }

    fn waiting(heard: &[FromPhone]) -> Option<&Vec<Waiting>> {
        heard.iter().rev().find_map(|message| match message {
            FromPhone::Waiting { items, .. } => Some(items),
            _ => None,
        })
    }

    fn results(heard: &[FromPhone]) -> Vec<Outcome> {
        let of = |message: &FromPhone| match message {
            FromPhone::AlertResult(_, outcome) => Some(*outcome),
            _ => None,
        };
        heard.iter().filter_map(of).collect()
    }

    /// The phone after a button of the page, and the alert it sent.
    fn alerted(kind: u8) -> (FakePhone, Alert) {
        let mut phone = linked();
        phone.alert(400, kind);
        let heard = hear(&mut phone, 400, 400);
        let alert = alerts(&heard)[0].clone();
        assert_eq!(waiting(&heard).map(Vec::len), Some(1));
        (phone, alert)
    }

    fn after(phone: &mut FakePhone, now: u64, message: ToPhone) -> Vec<FromPhone> {
        phone.send(now, message);
        hear(phone, now, now + 2_000)
    }

    fn choose(id: &str, question: u8) -> ToPhone {
        let id = id.into();
        ToPhone::Choose {
            id,
            question,
            choice: 1,
        }
    }

    fn decide(id: &str, allow: bool) -> ToPhone {
        ToPhone::Decide {
            id: id.into(),
            allow,
        }
    }

    fn dictate(phone: &mut FakePhone, now: u64, turn: u32, id: &str, question: u8) {
        let id = id.into();
        phone.send(now, ToPhone::Dictate { turn, id, question });
    }

    #[test]
    fn each_button_gives_its_alert() {
        for (kind, title, listed) in [
            (0, "Week-end à Annecy", Kind::Question),
            (1, "Mail à Camille", Kind::Permission),
            (2, "Semis de printemps", Kind::Message),
            (3, "Week-end à Annecy", Kind::Question),
            (4, "Mail à Camille", Kind::Permission),
            (6, "Mail à Camille", Kind::Permission),
        ] {
            let mut phone = linked();
            phone.alert(400, kind);
            let heard = hear(&mut phone, 400, 400);
            let alert = alerts(&heard)[0];
            assert_eq!((alert.title.as_str(), alert.sound), (title, true));
            let line = &waiting(&heard).unwrap()[0];
            assert_eq!((&line.id, line.kind), (&alert.id, listed));
            let shaped = match &alert.ask {
                Ask::Question { count, .. } => *count == if kind == 3 { 3 } else { 1 },
                // Only the plain permission fits on the screen.
                Ask::Permission { cut, text, .. } => {
                    *cut == (kind == 4) && (text.len() < 100) == (kind == 1)
                }
                Ask::Message { chat, .. } => chat == "c7",
            };
            assert!(shaped, "{kind}: {:?}", alert.ask);
        }
    }

    #[test]
    fn blocks_come_first_and_the_newest_of_them() {
        let mut phone = linked();
        for kind in [0, 1, 2] {
            phone.alert(400, kind);
        }
        let heard = hear(&mut phone, 400, 400);
        let kinds: Vec<Kind> = waiting(&heard).unwrap().iter().map(|w| w.kind).collect();
        assert_eq!(kinds, [Kind::Permission, Kind::Question, Kind::Message]);
    }

    #[test]
    fn the_same_button_again_replaces_its_request() {
        let (mut phone, old) = alerted(0);
        phone.alert(500, 0);
        let heard = hear(&mut phone, 500, 500);
        assert!(heard.contains(&FromPhone::AlertGone(old.id)));
        assert_eq!(waiting(&heard).map(Vec::len), Some(1));
    }

    #[test]
    fn a_choice_is_sent_once() {
        let (mut phone, alert) = alerted(0);
        let heard = after(&mut phone, 500, choose(&alert.id, 0));
        assert_eq!(results(&heard), [Outcome::Sent]);
        assert_eq!(waiting(&heard).map(Vec::len), Some(0));
        let heard = after(&mut phone, 3_000, choose(&alert.id, 0));
        assert_eq!(results(&heard), [Outcome::AlreadyHandled]);
    }

    #[test]
    fn three_questions_follow_each_other() {
        let (mut phone, alert) = alerted(3);
        for (now, question) in [(500, 0), (3_000, 1)] {
            let heard = after(&mut phone, now, choose(&alert.id, question));
            assert_eq!(results(&heard), []);
            let next = alerts(&heard)[0];
            assert_eq!((&next.id, next.sound), (&alert.id, false));
            assert!(matches!(next.ask, Ask::Question { index, .. } if index == question + 1));
            assert_eq!(waiting(&heard).map(Vec::len), Some(1));
        }
        let heard = after(&mut phone, 6_000, choose(&alert.id, 2));
        assert_eq!(results(&heard), [Outcome::Sent]);
    }

    #[test]
    fn a_decision_gives_its_outcome_and_a_second_one_none() {
        for (allow, outcome) in [(true, Outcome::Allowed), (false, Outcome::Refused)] {
            let (mut phone, alert) = alerted(1);
            let heard = after(&mut phone, 500, decide(&alert.id, allow));
            assert_eq!(results(&heard), [outcome]);
            assert_eq!(waiting(&heard).map(Vec::len), Some(0));
            let heard = after(&mut phone, 3_000, decide(&alert.id, allow));
            assert_eq!(results(&heard), [Outcome::AlreadyHandled]);
        }
    }

    #[test]
    fn a_cut_permission_is_never_allowed() {
        let (mut phone, alert) = alerted(4);
        let heard = after(&mut phone, 500, decide(&alert.id, true));
        assert_eq!(results(&heard), [Outcome::Failed]);
    }

    #[test]
    fn a_long_permission_can_be_allowed() {
        let (mut phone, alert) = alerted(6);
        assert!(matches!(&alert.ask, Ask::Permission { text, .. } if text.len() > 200));
        let heard = after(&mut phone, 500, decide(&alert.id, true));
        assert_eq!(results(&heard), [Outcome::Allowed]);
    }

    #[test]
    fn a_choice_for_another_question_sends_the_current_one_again() {
        let (mut phone, alert) = alerted(3);
        let heard = after(&mut phone, 500, choose(&alert.id, 2));
        assert_eq!(results(&heard), []);
        let [again] = alerts(&heard)[..] else {
            panic!("no question again");
        };
        assert_eq!((&again.ask, again.sound), (&alert.ask, false));
    }

    #[test]
    fn a_second_answer_on_its_way_says_nothing() {
        for (kind, first, outcome) in [
            (0, choose("a1", 0), Outcome::Sent),
            (1, decide("a1", true), Outcome::Allowed),
        ] {
            let (mut phone, _) = alerted(kind);
            phone.send(500, first.clone());
            let heard = after(&mut phone, 600, first);
            assert_eq!(results(&heard), [outcome]);
        }
    }

    #[test]
    fn a_dictated_answer_to_a_past_question_is_already_handled() {
        let (mut phone, alert) = alerted(3);
        after(&mut phone, 500, choose(&alert.id, 0));
        dictate(&mut phone, 3_000, 1, &alert.id, 0);
        let heard = after(&mut phone, 3_100, ToPhone::Send(1));
        assert_eq!(results(&heard), [Outcome::AlreadyHandled]);
    }

    #[test]
    fn the_link_returns_with_the_list_then_one_alert() {
        let mut phone = linked();
        phone.fault(400, 1);
        for kind in [0, 1, 2] {
            phone.alert(500, kind);
        }
        hear(&mut phone, 500, 500);
        phone.fault(600, 0);
        let heard = hear(&mut phone, 600, 2_000);
        let rang: Vec<&str> = alerts(&heard).iter().map(|a| a.title.as_str()).collect();
        assert_eq!(rang, ["Mail à Camille"]);
        assert!(alerts(&heard)[0].sound);
        let at = |found: fn(&FromPhone) -> bool| heard.iter().position(found);
        assert!(
            at(|m| matches!(m, FromPhone::Waiting { .. }))
                < at(|m| matches!(m, FromPhone::Alert(_)))
        );
        // What was announced once does not ring again at the next return of the link.
        phone.fault(3_000, 1);
        hear(&mut phone, 3_000, 3_000);
        phone.fault(3_100, 0);
        let heard = hear(&mut phone, 3_100, 4_000);
        assert!(alerts(&heard).is_empty());
        assert_eq!(waiting(&heard).map(Vec::len), Some(3));
    }

    #[test]
    fn a_dictated_answer_is_sent_or_moves_to_the_next_question() {
        let (mut phone, alert) = alerted(3);
        dictate(&mut phone, 500, 1, &alert.id, 0);
        let heard = after(&mut phone, 600, ToPhone::Send(1));
        assert!(matches!(
            alerts(&heard)[0].ask,
            Ask::Question { index: 1, .. }
        ));
        assert!(!heard.iter().any(|m| matches!(m, FromPhone::Understood(..))));

        let (mut phone, alert) = alerted(0);
        dictate(&mut phone, 500, 1, &alert.id, 0);
        let heard = after(&mut phone, 600, ToPhone::Send(1));
        assert_eq!(results(&heard), [Outcome::Sent]);
    }

    #[test]
    fn a_discarded_dictation_answers_nothing() {
        let (mut phone, alert) = alerted(0);
        dictate(&mut phone, 500, 1, &alert.id, 0);
        phone.send(600, ToPhone::Discard(1));
        let heard = after(&mut phone, 700, ToPhone::OpenAlert(alert.id.clone()));
        assert_eq!(results(&heard), []);
        assert_eq!(alerts(&heard)[0].id, alert.id);
    }

    #[test]
    fn discarding_another_take_keeps_the_dictated_answer() {
        let (mut phone, alert) = alerted(0);
        dictate(&mut phone, 500, 1, &alert.id, 0);
        phone.send(600, ToPhone::Discard(2));
        let heard = after(&mut phone, 700, ToPhone::Send(1));
        assert_eq!(results(&heard), [Outcome::Sent]);
    }

    #[test]
    fn the_call_of_a_dictated_answer_closes_when_idle() {
        let (mut phone, alert) = alerted(0);
        dictate(&mut phone, 500, 1, &alert.id, 0);
        phone.send(600, ToPhone::Send(1));
        let heard = hear(&mut phone, 600, 30_000);
        assert!(heard.contains(&FromPhone::CallClosed(1)));
    }

    #[test]
    fn an_answer_takes_a_second_to_reach_the_server() {
        let (mut phone, alert) = alerted(1);
        phone.send(500, decide(&alert.id, true));
        assert_eq!(results(&hear(&mut phone, 500, 1_400)), []);
        assert_eq!(results(&hear(&mut phone, 1_500, 1_500)), [Outcome::Allowed]);
    }

    #[test]
    fn the_history_of_the_message_chat_is_a_question_and_its_answer() {
        let mine: Vec<bool> = message_history().iter().map(|m| m.mine).collect();
        assert_eq!(mine, [true, false]);
    }

    #[test]
    fn an_opened_line_is_silent_and_a_handled_one_is_gone() {
        let (mut phone, alert) = alerted(1);
        let heard = after(&mut phone, 500, ToPhone::OpenAlert(alert.id.clone()));
        assert!(!alerts(&heard)[0].sound);
        after(&mut phone, 3_000, decide(&alert.id, false));
        let heard = after(&mut phone, 6_000, ToPhone::OpenAlert(alert.id.clone()));
        assert!(heard.contains(&FromPhone::AlertGone(alert.id)));
    }

    #[test]
    fn handled_elsewhere_while_being_answered() {
        let (mut phone, alert) = alerted(1);
        phone.send(500, decide(&alert.id, true));
        phone.alert(600, 5);
        let heard = hear(&mut phone, 600, 3_000);
        assert!(heard.contains(&FromPhone::AlertGone(alert.id)));
        assert_eq!(results(&heard), [Outcome::AlreadyHandled]);
        assert_eq!(waiting(&heard).map(Vec::len), Some(0));
    }

    #[test]
    fn reading_the_chat_settles_its_message() {
        let (mut phone, _) = alerted(2);
        let heard = after(&mut phone, 500, ToPhone::Select("c7".into()));
        assert_eq!(waiting(&heard).map(Vec::len), Some(0));
        assert!(heard.iter().any(|m| matches!(
            m,
            FromPhone::Messages(list) if list.last().is_some_and(|m| m.text.contains("tomates"))
        )));
    }

    #[test]
    fn an_alert_waits_for_the_link_but_an_answer_does_not() {
        let (mut phone, alert) = alerted(0);
        phone.fault(500, 1);
        phone.send(600, choose(&alert.id, 0));
        phone.alert(700, 1);
        hear(&mut phone, 700, 700);
        phone.fault(800, 0);
        let heard = hear(&mut phone, 800, 4_000);
        assert_eq!(results(&heard), []);
        assert_eq!(alerts(&heard)[0].title, "Mail à Camille");
        assert_eq!(waiting(&heard).map(Vec::len), Some(2));
    }

    #[test]
    fn the_faults_of_the_page_reach_the_answers() {
        for (fault, outcome) in [(2, Outcome::NoNetwork), (7, Outcome::SessionExpired)] {
            let (mut phone, alert) = alerted(1);
            phone.fault(500, fault);
            let heard = after(&mut phone, 500, decide(&alert.id, true));
            assert_eq!(results(&heard), [outcome]);
        }
        for (fault, outcome) in [(5, Outcome::NotUnderstood), (4, Outcome::Failed)] {
            let (mut phone, alert) = alerted(0);
            phone.fault(500, fault);
            dictate(&mut phone, 500, 1, &alert.id, 0);
            let heard = after(&mut phone, 600, ToPhone::Send(1));
            assert_eq!(results(&heard), [outcome]);
        }
    }
}
