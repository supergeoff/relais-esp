//! Messages between the badge and the phone.

use alloc::string::String;
use alloc::vec::Vec;

/// Number of a take of the microphone. An answer with an old number is ignored.
pub type Turn = u32;

// As for `FromPhone`: a few strings, no large buffer.
#[allow(clippy::large_stack_frames)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToPhone {
    /// PWR opened the microphone.
    Start(Turn),
    /// PWR closed it: send the phrase.
    Send(Turn),
    /// Drop the phrase.
    Discard(Turn),
    /// Cuts the voice, or mutes it ahead of time.
    Mute(Turn),
    Replay,
    Select(String),
    NewConversation,
    AskMessages,
    ForgetPhone,
    /// Charge in percent.
    Battery(u8),
    AlertReceived(String),
    /// Asks for what a line of the waiting list holds.
    OpenAlert(String),
    /// Ranks from 0.
    Choose {
        id: String,
        question: u8,
        choice: u8,
    },
    Decide {
        id: String,
        allow: bool,
    },
    /// `Start` for a phrase that answers a question.
    Dictate {
        turn: Turn,
        id: String,
        question: u8,
    },
    /// The badge leaves or joins its rest.
    Awake(bool),
}

// The derived code is what the lint measures: a few strings and a vector, no large buffer.
#[allow(clippy::large_stack_frames)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FromPhone {
    Link(bool),
    Phone {
        name: String,
        can_replay: bool,
    },
    Current {
        id: Option<String>,
        title: String,
    },
    /// Ten at most.
    Conversations(Vec<Conversation>),
    /// Six at most.
    Messages(Vec<Message>),
    Understood(Turn, String),
    Answer {
        turn: Turn,
        text: String,
        cut: bool,
    },
    Speaking(Turn, bool),
    Approval(Turn),
    Failed(Turn, Failure),
    /// The call closed. The number is the one of the last `Start` the phone had received then,
    /// so that the end of an old call does not close a newer one.
    CallClosed(Turn),
    PairingCode(Option<u32>),
    Settings {
        beep: bool,
    },
    Alert(Alert),
    /// Handled elsewhere, or read.
    AlertGone(String),
    /// Ten at most; `count` is the total.
    Waiting {
        items: Vec<Waiting>,
        count: u16,
    },
    AlertResult(String, Outcome),
    /// The hello of the phone has another version. `Session` makes it: it is never on the wire.
    Incompatible(Failure),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub when: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub mine: bool,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alert {
    pub id: String,
    pub title: String,
    pub sound: bool,
    pub ask: Ask,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Twelve choices at most.
    Question {
        index: u8,
        count: u8,
        text: String,
        choices: Vec<Choice>,
        other: bool,
    },
    Permission {
        tool: String,
        text: String,
        cut: bool,
    },
    Message {
        chat: String,
        text: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub label: String,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Question,
    Permission,
    Message,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiting {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Sent,
    Allowed,
    Refused,
    AlreadyHandled,
    Choose,
    NotUnderstood,
    NoNetwork,
    SessionExpired,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    PhoneMissing,
    NoNetwork,
    LinkLost,
    VoiceUnavailable,
    NotUnderstood,
    ModelFailed,
    SessionExpired,
    /// The phone speaks a newer version of the format.
    BadgeOutdated,
    /// The phone speaks an older one.
    PhoneOutdated,
}
