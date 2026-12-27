//! The phone of the badge page when it is the relay of the Mac. The page carries the JSON texts
//! over its WebSocket, and the voice; this side keeps the messages and their order.

use std::collections::VecDeque;

use board_model::badge::messages::{FromPhone, ToPhone, Turn};
use board_model::badge::wire;
use serde_json::json;

use super::phone::Phone;

/// What waits for the page to take it.
enum Outgoing {
    Badge(ToPhone),
    /// Earphones and loudspeaker.
    Output((bool, bool)),
}

#[derive(Default)]
pub struct RelayPhone {
    /// The socket of the page is open.
    open: bool,
    /// The relay has said `link` on it: only then do the messages of the badge leave.
    linked: bool,
    /// The relay shows a pairing code.
    pairing: bool,
    /// Messages for the badge.
    inbox: VecDeque<FromPhone>,
    /// Messages for the relay, which the page takes while the socket is open.
    outbox: VecDeque<Outgoing>,
    /// Messages of the badge that wait for the link.
    held: VecDeque<ToPhone>,
    /// Earphones and loudspeaker, said again each time the link comes up.
    output: Option<(bool, bool)>,
    /// Number of the last take of the badge.
    turn: Turn,
}

impl Phone for RelayPhone {
    fn send(&mut self, _now_ms: u64, message: ToPhone) {
        if let ToPhone::Start(turn) | ToPhone::Dictate { turn, .. } = message {
            self.turn = turn;
        }
        if self.linked {
            self.outbox.push_back(Outgoing::Badge(message));
        } else {
            self.hold(message);
        }
    }

    fn poll(&mut self, _now_ms: u64) -> Option<FromPhone> {
        self.inbox.pop_front()
    }
}

impl RelayPhone {
    /// The page opened its socket and said hello, or lost it.
    pub fn link(&mut self, open: bool) {
        if open == self.open {
            return;
        }
        self.open = open;
        if open {
            self.outbox.extend(self.output.map(Outgoing::Output));
        } else {
            self.unlink();
            self.outbox.clear();
            self.inbox.push_back(FromPhone::Link(false));
        }
    }

    /// What the page had not taken waits again, under the same rules.
    fn unlink(&mut self) {
        self.linked = false;
        // The output is not held: it is said again at each link.
        for outgoing in std::mem::take(&mut self.outbox) {
            if let Outgoing::Badge(message) = outgoing {
                self.hold(message);
            }
        }
    }

    /// A text of the relay. Tells whether it was a message for the badge.
    pub fn receive(&mut self, text: &str) -> bool {
        let Some(message) = wire::decode(text) else {
            return false;
        };
        match message {
            FromPhone::Link(true) if !self.linked => self.relay_linked(),
            FromPhone::Link(false) => {
                self.unlink();
                self.inbox.push_back(message);
            }
            FromPhone::PairingCode(code) => {
                self.pairing = code.is_some();
                self.inbox.push_back(message);
            }
            _ => self.inbox.push_back(message),
        }
        true
    }

    fn relay_linked(&mut self) {
        self.linked = true;
        self.inbox.push_back(FromPhone::Link(true));
        // The end of a pairing may have been lost with the link: the badge would stay on it.
        if std::mem::take(&mut self.pairing) {
            self.inbox.push_back(FromPhone::PairingCode(None));
        }
        self.outbox.extend(self.held.drain(..).map(Outgoing::Badge));
    }

    /// The next text for the relay.
    pub fn take(&mut self) -> Option<String> {
        self.outbox.pop_front().map(|outgoing| match outgoing {
            Outgoing::Badge(message) => wire::encode(&message),
            Outgoing::Output(output) => encode_output(output),
        })
    }

    pub fn output(&mut self, ear: bool, speaker: bool) {
        self.output = Some((ear, speaker));
        if self.open {
            self.outbox.push_back(Outgoing::Output((ear, speaker)));
        }
    }

    /// The turn of the take under way, which numbers its voice.
    pub fn turn(&self) -> Turn {
        self.turn
    }

    /// Keeps a message for later. A discarded phrase never leaves.
    fn hold(&mut self, message: ToPhone) {
        match message {
            // An answer to an alert leaves at once or not at all.
            ToPhone::Choose { .. } | ToPhone::Decide { .. } | ToPhone::Dictate { .. } => return,
            // A new phrase replaces the one that waits.
            ToPhone::Start(_) => self
                .held
                .retain(|held| !matches!(held, ToPhone::Start(_) | ToPhone::Send(_))),
            ToPhone::Discard(turn) => self
                .held
                .retain(|held| !matches!(held, ToPhone::Start(t) | ToPhone::Send(t) if *t == turn)),
            // The call that heard this phrase is lost, and the phrase with it.
            ToPhone::Send(turn) if !self.held.contains(&ToPhone::Start(turn)) => return,
            _ => {}
        }
        self.held.push_back(message);
    }
}

fn encode_output((ear, speaker): (bool, bool)) -> String {
    json!({"type": "output", "ear": ear, "speaker": speaker}).to_string()
}

#[cfg(test)]
mod tests;
