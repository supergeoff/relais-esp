//! Version 1 of the badge's Bluetooth format. Mirrors `relay/link/Wire.kt` of the phone.

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use serde_json::{Value, json};

use super::messages::{
    Alert, Ask, Choice, Conversation, Failure, FromPhone, Kind, Message, Outcome, ToPhone, Waiting,
};
use crate::adpcm::{Adpcm, BLOCK_BYTES};

/// Version of the format, told in `hello`.
pub const VERSION: u32 = 1;

/// A longer message is dropped.
pub const MAX_MESSAGE: usize = 32 * 1024;

const FIRST: u8 = 0x80;
const LAST: u8 = 0x40;
const NUMBER: u8 = 0x3f;
/// The header byte and the 3 bytes of the ATT notification or write.
const OVERHEAD: usize = 4;
pub(super) const HEADER_BYTES: usize = 9;
const FRAME_BYTES: usize = HEADER_BYTES + BLOCK_BYTES;

/// The lists that the badge shows are bounded.
const LISTED: usize = 10;
const SHOWN_MESSAGES: usize = 6;
/// An alert with more is ignored: a cut list would hide an answer.
const CHOICES: usize = 12;

/// Cuts `message` for a link of this `mtu`. The cut is on bytes, possibly inside a character.
pub fn fragments(message: &str, mtu: usize) -> impl Iterator<Item = Vec<u8>> {
    let chunks = message
        .as_bytes()
        .chunks(mtu.saturating_sub(OVERHEAD).max(1));
    let count = chunks.len();
    chunks.enumerate().map(move |(n, chunk)| {
        let mut header = n as u8 & NUMBER;
        if n == 0 {
            header |= FIRST;
        }
        if n + 1 == count {
            header |= LAST;
        }
        let mut fragment = Vec::with_capacity(1 + chunk.len());
        fragment.push(header);
        fragment.extend_from_slice(chunk);
        fragment
    })
}

/// Puts fragments back together. A broken sequence drops the message under way, nothing else.
#[derive(Default)]
pub struct Reassembly {
    message: Vec<u8>,
    /// The number of the next fragment, `None` when no message is under way.
    next: Option<u8>,
}

impl Reassembly {
    /// The message that this fragment completes.
    pub fn add(&mut self, fragment: &[u8]) -> Option<String> {
        let Some((&header, payload @ [_, ..])) = fragment.split_first() else {
            self.next = None;
            return None;
        };
        let number = header & NUMBER;
        if header & FIRST != 0 {
            self.message.clear();
            self.next = Some(number);
        }
        let length = self.message.len() + payload.len();
        if self.next != Some(number) || length > MAX_MESSAGE {
            // The board has little memory: a dropped message gives its own back.
            *self = Reassembly::default();
            return None;
        }
        if length > self.message.capacity() {
            // Doubles as a vector does, without going past the largest message.
            let room = length.max(2 * self.message.capacity()).min(MAX_MESSAGE);
            self.message.reserve_exact(room - self.message.len());
        }
        self.message.extend_from_slice(payload);
        if header & LAST == 0 {
            self.next = Some((number + 1) & NUMBER);
            return None;
        }
        self.next = None;
        String::from_utf8(core::mem::take(&mut self.message)).ok()
    }

    #[cfg(test)]
    pub(super) fn capacity(&self) -> usize {
        self.message.capacity()
    }
}

/// 20 ms of the microphone, with the codec state from before the block.
pub fn voice_frame(
    turn: u32,
    seq: u16,
    state: Adpcm,
    data: &[u8; BLOCK_BYTES],
) -> [u8; FRAME_BYTES] {
    let mut frame = [0; FRAME_BYTES];
    frame[..4].copy_from_slice(&turn.to_le_bytes());
    frame[4..6].copy_from_slice(&seq.to_le_bytes());
    frame[6..8].copy_from_slice(&state.predictor.to_le_bytes());
    frame[8] = state.index;
    frame[HEADER_BYTES..].copy_from_slice(data);
    frame
}

/// A frame of the answer's voice, laid out as `voice_frame` writes one.
pub struct SpeakerFrame<'a> {
    pub stream: u32,
    pub seq: u16,
    /// `None` in the frame without sound, which stops its stream.
    pub sound: Option<(Adpcm, &'a [u8; BLOCK_BYTES])>,
}

/// `None` for another length than a header alone or a whole frame.
pub fn speaker_frame(frame: &[u8]) -> Option<SpeakerFrame<'_>> {
    let (header, data) = frame.split_first_chunk::<HEADER_BYTES>()?;
    let [s0, s1, s2, s3, q0, q1, p0, p1, index] = *header;
    let state = Adpcm {
        predictor: i16::from_le_bytes([p0, p1]),
        index,
    };
    let sound = match data.len() {
        0 => None,
        _ => Some((state, data.try_into().ok()?)),
    };
    Some(SpeakerFrame {
        stream: u32::from_le_bytes([s0, s1, s2, s3]),
        seq: u16::from_le_bytes([q0, q1]),
        sound,
    })
}

/// What the badge says first on a link. `session` changes at each start of the badge.
// The same estimate as for `encode`.
#[allow(clippy::large_stack_frames)]
pub fn encode_hello(session: &str) -> String {
    json!({"type": "hello", "version": VERSION, "session": session}).to_string()
}

/// The version of the phone, when `text` is its `hello`.
// The same estimate as for `decode`.
#[allow(clippy::large_stack_frames)]
pub fn decode_hello(text: &str) -> Option<u32> {
    let value: Value = serde_json::from_str(text).ok()?;
    (value["type"] == "hello").then(|| number(&value["version"]))?
}

// The lint measures the temporaries of `json!` and `Value`: trees on the heap, no large buffer.
#[allow(clippy::large_stack_frames)]
pub fn encode(message: &ToPhone) -> String {
    let value = match message {
        ToPhone::Start(turn) => json!({"type": "start", "turn": turn}),
        ToPhone::Send(turn) => json!({"type": "send", "turn": turn}),
        ToPhone::Discard(turn) => json!({"type": "discard", "turn": turn}),
        ToPhone::Mute(turn) => json!({"type": "mute", "turn": turn}),
        ToPhone::Replay => json!({"type": "replay"}),
        ToPhone::Select(id) => json!({"type": "select", "id": id}),
        ToPhone::NewConversation => json!({"type": "new_conversation"}),
        ToPhone::AskMessages => json!({"type": "ask_messages"}),
        ToPhone::ForgetPhone => json!({"type": "forget_phone"}),
        ToPhone::Battery(percent) => json!({"type": "battery", "percent": percent}),
        ToPhone::AlertReceived(id) => json!({"type": "alert_received", "id": id}),
        ToPhone::OpenAlert(id) => json!({"type": "open_alert", "id": id}),
        ToPhone::Choose {
            id,
            question,
            choice,
        } => json!({"type": "choose", "id": id, "question": question, "choice": choice}),
        ToPhone::Decide { id, allow } => json!({"type": "decide", "id": id, "allow": allow}),
        ToPhone::Dictate { turn, id, question } => {
            json!({"type": "dictate", "turn": turn, "id": id, "question": question})
        }
        ToPhone::Awake(on) => json!({"type": "awake", "on": on}),
    };
    value.to_string()
}

fn number(value: &Value) -> Option<u32> {
    value.as_u64()?.try_into().ok()
}

fn string(value: &Value) -> Option<String> {
    value.as_str().map(String::from)
}

/// `null`, or what `read` accepts.
fn optional<T>(value: &Value, read: fn(&Value) -> Option<T>) -> Option<Option<T>> {
    if value.is_null() {
        Some(None)
    } else {
        read(value).map(Some)
    }
}

fn items<T>(value: &Value, max: usize, read: fn(&Value) -> Option<T>) -> Option<Vec<T>> {
    value.as_array()?.iter().take(max).map(read).collect()
}

fn conversation(value: &Value) -> Option<Conversation> {
    Some(Conversation {
        id: string(&value["id"])?,
        title: string(&value["title"])?,
        when: string(&value["when"])?,
    })
}

fn said(value: &Value) -> Option<Message> {
    Some(Message {
        mine: value["mine"].as_bool()?,
        text: string(&value["text"])?,
    })
}

fn failure(value: &Value) -> Option<Failure> {
    Some(match value.as_str()? {
        "phone_missing" => Failure::PhoneMissing,
        "no_network" => Failure::NoNetwork,
        "link_lost" => Failure::LinkLost,
        "voice_unavailable" => Failure::VoiceUnavailable,
        "not_understood" => Failure::NotUnderstood,
        "model_failed" => Failure::ModelFailed,
        "session_expired" => Failure::SessionExpired,
        _ => return None,
    })
}

/// As `items`, but a longer list is not read.
fn all<T>(value: &Value, max: usize, read: fn(&Value) -> Option<T>) -> Option<Vec<T>> {
    (value.as_array()?.len() <= max).then(|| items(value, max, read))?
}

fn byte(value: &Value) -> Option<u8> {
    value.as_u64()?.try_into().ok()
}

fn choice(value: &Value) -> Option<Choice> {
    Some(Choice {
        label: string(&value["label"])?,
        detail: string(&value["detail"])?,
    })
}

// The lint measures the value returned: its texts and choices are on the heap.
#[allow(clippy::large_stack_frames)]
fn ask(value: &Value) -> Option<Ask> {
    Some(match value["kind"].as_str()? {
        "question" => Ask::Question {
            index: byte(&value["index"])?,
            count: byte(&value["count"])?,
            text: string(&value["text"])?,
            choices: all(&value["choices"], CHOICES, choice)?,
            other: value["other"].as_bool()?,
        },
        "permission" => Ask::Permission {
            tool: string(&value["tool"])?,
            text: string(&value["text"])?,
            cut: value["cut"].as_bool()?,
        },
        "message" => Ask::Message {
            chat: string(&value["chat"])?,
            text: string(&value["text"])?,
        },
        _ => return None,
    })
}

fn kind(value: &Value) -> Option<Kind> {
    Some(match value.as_str()? {
        "question" => Kind::Question,
        "permission" => Kind::Permission,
        "message" => Kind::Message,
        _ => return None,
    })
}

fn waiting(value: &Value) -> Option<Waiting> {
    Some(Waiting {
        id: string(&value["id"])?,
        kind: kind(&value["kind"])?,
        title: string(&value["title"])?,
        text: string(&value["text"])?,
    })
}

fn outcome(value: &Value) -> Option<Outcome> {
    Some(match value.as_str()? {
        "sent" => Outcome::Sent,
        "allowed" => Outcome::Allowed,
        "refused" => Outcome::Refused,
        "already_handled" => Outcome::AlreadyHandled,
        "choose" => Outcome::Choose,
        "not_understood" => Outcome::NotUnderstood,
        "no_network" => Outcome::NoNetwork,
        "session_expired" => Outcome::SessionExpired,
        "failed" => Outcome::Failed,
        _ => return None,
    })
}

/// `None` for anything that is not a well-formed message for the badge.
// The lint measures the temporaries of `json!` and `Value`: trees on the heap, no large buffer.
#[allow(clippy::large_stack_frames)]
pub fn decode(text: &str) -> Option<FromPhone> {
    let value: Value = serde_json::from_str(text).ok()?;
    let turn = || number(&value["turn"]);
    Some(match value["type"].as_str()? {
        "link" => FromPhone::Link(value["on"].as_bool()?),
        "phone" => FromPhone::Phone {
            name: string(&value["name"])?,
            can_replay: value["can_replay"].as_bool()?,
        },
        "current" => FromPhone::Current {
            id: optional(&value["id"], string)?,
            title: string(&value["title"])?,
        },
        "conversations" => FromPhone::Conversations(items(&value["items"], LISTED, conversation)?),
        "messages" => FromPhone::Messages(items(&value["items"], SHOWN_MESSAGES, said)?),
        "understood" => FromPhone::Understood(turn()?, string(&value["text"])?),
        "answer" => FromPhone::Answer {
            turn: turn()?,
            text: string(&value["text"])?,
            cut: value["cut"].as_bool()?,
        },
        "speaking" => FromPhone::Speaking(turn()?, value["on"].as_bool()?),
        "approval" => FromPhone::Approval(turn()?),
        "failed" => FromPhone::Failed(turn()?, failure(&value["failure"])?),
        "call_closed" => FromPhone::CallClosed(turn()?),
        "pairing_code" => FromPhone::PairingCode(optional(&value["code"], number)?),
        "settings" => FromPhone::Settings {
            beep: value["beep"].as_bool()?,
        },
        "alert" => FromPhone::Alert(Alert {
            id: string(&value["id"])?,
            title: string(&value["title"])?,
            sound: value["sound"].as_bool()?,
            ask: ask(&value["ask"])?,
        }),
        "alert_gone" => FromPhone::AlertGone(string(&value["id"])?),
        "waiting" => FromPhone::Waiting {
            items: all(&value["items"], LISTED, waiting)?,
            count: value["count"].as_u64()?.try_into().ok()?,
        },
        "alert_result" => {
            FromPhone::AlertResult(string(&value["id"])?, outcome(&value["outcome"])?)
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    // The tests build and compare whole messages.
    #![allow(clippy::large_stack_frames)]

    use super::*;
    use std::collections::HashMap;
    use std::format;
    use std::string::{String, ToString};
    use std::vec::Vec;

    fn vectors() -> HashMap<&'static str, Vec<u8>> {
        include_str!("../../tests/data/link-vectors.txt")
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| {
                let (key, hex) = l.split_once('=').unwrap();
                let bytes = (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                    .collect();
                (key, bytes)
            })
            .collect()
    }

    fn add_all(
        reassembly: &mut Reassembly,
        parts: impl IntoIterator<Item = Vec<u8>>,
    ) -> Vec<String> {
        parts
            .into_iter()
            .filter_map(|p| reassembly.add(&p))
            .collect()
    }

    #[test]
    fn matches_the_shared_vectors() {
        let vectors = vectors();
        let mut reassembly = Reassembly::default();
        for (name, count) in [("short", 1), ("long", 3)] {
            let message =
                String::from_utf8(vectors[format!("{name}.message").as_str()].clone()).unwrap();
            let expected: Vec<Vec<u8>> = (1..=count)
                .map(|n| vectors[format!("{name}.fragment{n}").as_str()].clone())
                .collect();
            assert_eq!(fragments(&message, 247).collect::<Vec<_>>(), expected);
            assert_eq!(add_all(&mut reassembly, expected), [message]);
        }
        assert_eq!(vectors["long.message"].len(), 600);

        let data = core::array::from_fn(|i| i as u8);
        let state = Adpcm {
            predictor: -1234,
            index: 42,
        };
        assert_eq!(
            voice_frame(7, 258, state, &data)[..],
            vectors["voice.frame"]
        );
    }

    #[test]
    fn accents_survive_the_cut() {
        let message = String::from("a") + &"é€".repeat(30);
        let cut: Vec<Vec<u8>> = fragments(&message, 8).collect();
        // At least one fragment starts in the middle of a character.
        assert!(cut.iter().any(|f| f[1] & 0xc0 == 0x80));
        assert!(cut.iter().all(|f| f.len() <= 8 - 3));
        assert_eq!(add_all(&mut Reassembly::default(), cut), [message]);
    }

    #[test]
    fn a_link_without_room_still_cuts_by_one_byte() {
        for mtu in [0, OVERHEAD] {
            let cut = fragments("ab", mtu);
            assert_eq!(add_all(&mut Reassembly::default(), cut), ["ab"], "{mtu}");
        }
    }

    #[test]
    fn a_lost_fragment_drops_only_its_message() {
        let first: Vec<Vec<u8>> = fragments("abcdefghijkl", 8).collect();
        for lost in 0..first.len() {
            let mut received = first.clone();
            received.remove(lost);
            received.extend(fragments("mnopqrstuvwx", 8));
            let read = add_all(&mut Reassembly::default(), received);
            assert_eq!(read, ["mnopqrstuvwx"], "lost {lost}");
        }
    }

    #[test]
    fn a_broken_fragment_drops_only_the_message_under_way() {
        let good: Vec<Vec<u8>> = fragments("abcdefgh", 8).collect();
        let mut reassembly = Reassembly::default();
        for broken in [&[][..], &[0x01]] {
            assert_eq!(reassembly.add(&good[0]), None);
            assert_eq!(reassembly.add(broken), None);
            assert_eq!(reassembly.add(&good[1]), None);
        }
        // Invalid UTF-8.
        assert_eq!(reassembly.add(&[0xc0, 0xff]), None);
        assert_eq!(add_all(&mut reassembly, good), ["abcdefgh"]);
    }

    #[test]
    fn a_message_over_32_kib_is_dropped() {
        let mut reassembly = Reassembly::default();
        let largest = "a".repeat(MAX_MESSAGE);
        // More than 64 fragments: their number wraps.
        let read = add_all(&mut reassembly, fragments(&largest, 247));
        assert_eq!(read, core::slice::from_ref(&largest));
        let over = largest + "a";
        assert!(add_all(&mut reassembly, fragments(&over, 247)).is_empty());
        assert_eq!(add_all(&mut reassembly, fragments("b", 247)), ["b"]);
    }

    #[test]
    fn the_battery_is_written_and_the_settings_are_read() {
        assert_eq!(
            encode(&ToPhone::Battery(82)),
            r#"{"percent":82,"type":"battery"}"#.to_string()
        );
        for beep in [false, true] {
            let text = format!(r#"{{"type":"settings","beep":{beep}}}"#);
            assert_eq!(decode(&text), Some(FromPhone::Settings { beep }));
        }
        for bad in [
            r#"{"type":"settings"}"#,
            r#"{"type":"settings","beep":1}"#,
            "{",
        ] {
            assert_eq!(decode(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_hellos_are_written_and_read() {
        assert_eq!(
            encode_hello("a1"),
            r#"{"session":"a1","type":"hello","version":1}"#
        );
        assert_eq!(decode_hello(r#"{"type":"hello","version":2}"#), Some(2));
        for other in [r#"{"type":"link","version":1}"#, r#"{"type":"hello"}"#, "{"] {
            assert_eq!(decode_hello(other), None, "{other}");
        }
    }

    #[test]
    fn every_message_for_the_phone_is_written() {
        let expected = [
            (ToPhone::Start(1), r#"{"turn":1,"type":"start"}"#),
            (ToPhone::Send(2), r#"{"turn":2,"type":"send"}"#),
            (ToPhone::Discard(3), r#"{"turn":3,"type":"discard"}"#),
            (ToPhone::Mute(4), r#"{"turn":4,"type":"mute"}"#),
            (ToPhone::Replay, r#"{"type":"replay"}"#),
            (
                ToPhone::Select(String::from("c1")),
                r#"{"id":"c1","type":"select"}"#,
            ),
            (ToPhone::NewConversation, r#"{"type":"new_conversation"}"#),
            (ToPhone::AskMessages, r#"{"type":"ask_messages"}"#),
            (ToPhone::ForgetPhone, r#"{"type":"forget_phone"}"#),
        ];
        for (message, text) in expected {
            assert_eq!(encode(&message), text);
        }
    }

    #[test]
    fn every_message_of_the_phone_is_read() {
        let text = String::from;
        let expected = [
            (r#"{"type":"link","on":true}"#, FromPhone::Link(true)),
            (
                r#"{"type":"phone","name":"Poco","can_replay":true}"#,
                FromPhone::Phone {
                    name: text("Poco"),
                    can_replay: true,
                },
            ),
            (
                r#"{"type":"current","id":null,"title":"New"}"#,
                FromPhone::Current {
                    id: None,
                    title: text("New"),
                },
            ),
            (
                r#"{"type":"current","id":"c1","title":"Tea"}"#,
                FromPhone::Current {
                    id: Some(text("c1")),
                    title: text("Tea"),
                },
            ),
            (
                r#"{"type":"understood","turn":1,"text":"hi"}"#,
                FromPhone::Understood(1, text("hi")),
            ),
            (
                r#"{"type":"answer","turn":2,"text":"yes","cut":true}"#,
                FromPhone::Answer {
                    turn: 2,
                    text: text("yes"),
                    cut: true,
                },
            ),
            (
                r#"{"type":"speaking","turn":3,"on":false}"#,
                FromPhone::Speaking(3, false),
            ),
            (r#"{"type":"approval","turn":4}"#, FromPhone::Approval(4)),
            (
                r#"{"type":"call_closed","turn":5}"#,
                FromPhone::CallClosed(5),
            ),
            (
                r#"{"type":"pairing_code","code":123456}"#,
                FromPhone::PairingCode(Some(123_456)),
            ),
            (
                r#"{"type":"pairing_code","code":null}"#,
                FromPhone::PairingCode(None),
            ),
        ];
        for (json, message) in expected {
            assert_eq!(decode(json), Some(message), "{json}");
        }
    }

    #[test]
    fn every_failure_is_read() {
        let expected = [
            ("phone_missing", Failure::PhoneMissing),
            ("no_network", Failure::NoNetwork),
            ("link_lost", Failure::LinkLost),
            ("voice_unavailable", Failure::VoiceUnavailable),
            ("not_understood", Failure::NotUnderstood),
            ("model_failed", Failure::ModelFailed),
            ("session_expired", Failure::SessionExpired),
        ];
        for (name, failure) in expected {
            let json = format!(r#"{{"type":"failed","turn":6,"failure":"{name}"}}"#);
            assert_eq!(decode(&json), Some(FromPhone::Failed(6, failure)));
        }
    }

    #[test]
    fn the_lists_are_read_and_bounded() {
        let conversations = r#"{"id":"c1","title":"Tea","when":"today"},"#.repeat(LISTED + 1);
        let json = format!(
            r#"{{"type":"conversations","items":[{}]}}"#,
            conversations.trim_end_matches(',')
        );
        let one = Conversation {
            id: String::from("c1"),
            title: String::from("Tea"),
            when: String::from("today"),
        };
        assert_eq!(
            decode(&json),
            Some(FromPhone::Conversations(std::vec![one; LISTED]))
        );

        let messages = r#"{"mine":true,"text":"hi"},"#.repeat(SHOWN_MESSAGES + 1);
        let json = format!(
            r#"{{"type":"messages","items":[{}]}}"#,
            messages.trim_end_matches(',')
        );
        let one = Message {
            mine: true,
            text: String::from("hi"),
        };
        assert_eq!(
            decode(&json),
            Some(FromPhone::Messages(std::vec![one; SHOWN_MESSAGES]))
        );
    }

    fn alert(id: &str, title: &str, sound: bool, ask: Ask) -> FromPhone {
        FromPhone::Alert(Alert {
            id: id.to_string(),
            title: title.to_string(),
            sound,
            ask,
        })
    }

    fn line(id: &str, kind: Kind, title: &str, said: &str) -> Waiting {
        Waiting {
            id: id.to_string(),
            kind,
            title: title.to_string(),
            text: said.to_string(),
        }
    }

    #[test]
    fn every_alert_message_round_trips() {
        let lines = include_str!("../../tests/data/alert-messages.txt");
        let (to_badge, to_phone) = lines.split_once("# To the phone.").unwrap();
        let written = |part: &'static str| {
            part.lines()
                .filter(|line| !line.is_empty() && !line.starts_with('#'))
        };
        let text = String::from;
        let result = |id: &str, outcome| FromPhone::AlertResult(id.to_string(), outcome);
        let choice = |label: &str, detail: &str| Choice {
            label: label.to_string(),
            detail: detail.to_string(),
        };
        let question = Ask::Question {
            index: 0,
            count: 2,
            text: text("Quel jour ?"),
            choices: std::vec![choice("Lundi", "Départ à 8 h"), choice("Mardi", "")],
            other: true,
        };
        let permission = Ask::Permission {
            tool: text("run_command"),
            text: text("command : echo **essai**\ndelay : 5"),
            cut: false,
        };
        let message = Ask::Message {
            chat: text("c-3"),
            text: text("Voici la recette."),
        };
        let waiting = std::vec![
            line("a1", Kind::Question, "Voyage à Lyon", "Quel jour ?"),
            line("a2", Kind::Permission, "Serveur", "run_command"),
            line("a3", Kind::Message, "Recette", "Voici la recette."),
        ];
        let expected = [
            alert("a1", "Voyage à Lyon", true, question),
            alert("a2", "Serveur", false, permission),
            alert("a3", "Recette", true, message),
            FromPhone::AlertGone(text("a1")),
            FromPhone::Waiting {
                items: waiting,
                count: 12,
            },
            FromPhone::Waiting {
                items: Vec::new(),
                count: 0,
            },
            result("a1", Outcome::Sent),
            result("a2", Outcome::Allowed),
            result("a2", Outcome::Refused),
            result("a2", Outcome::AlreadyHandled),
            result("a1", Outcome::Choose),
            result("a1", Outcome::NotUnderstood),
            result("a1", Outcome::NoNetwork),
            result("a1", Outcome::SessionExpired),
            result("a1", Outcome::Failed),
        ];
        let read: Vec<_> = written(to_badge).map(decode).collect();
        assert_eq!(read, expected.map(Some));

        let decide = |allow| ToPhone::Decide {
            id: text("a2"),
            allow,
        };
        let sent = [
            ToPhone::AlertReceived(text("a1")),
            ToPhone::OpenAlert(text("a1")),
            ToPhone::Choose {
                id: text("a1"),
                question: 1,
                choice: 2,
            },
            decide(true),
            decide(false),
            ToPhone::Dictate {
                turn: 7,
                id: text("a1"),
                question: 0,
            },
            ToPhone::Awake(true),
            ToPhone::Awake(false),
        ];
        let json = |line: &str| serde_json::from_str::<Value>(line).unwrap();
        let expected: Vec<Value> = written(to_phone).map(json).collect();
        let encoded: Vec<Value> = sent.iter().map(|m| json(&encode(m))).collect();
        assert_eq!(encoded, expected);
    }

    #[test]
    fn an_alert_beyond_its_limits_is_ignored() {
        let listed = |one: &str, count: usize| std::vec![one; count].join(",");
        for (count, read) in [(CHOICES, true), (CHOICES + 1, false)] {
            let json = format!(
                r#"{{"type":"alert","id":"a","title":"t","sound":true,"ask":{{"kind":"question","index":0,"count":1,"text":"?","choices":[{}],"other":false}}}}"#,
                listed(r#"{"label":"l","detail":""}"#, count)
            );
            assert_eq!(decode(&json).is_some(), read, "{count} choices");
        }
        for (count, read) in [(LISTED, true), (LISTED + 1, false)] {
            let json = format!(
                r#"{{"type":"waiting","items":[{}],"count":30}}"#,
                listed(
                    r#"{"id":"a","kind":"message","title":"t","text":"x"}"#,
                    count
                )
            );
            assert_eq!(decode(&json).is_some(), read, "{count} lines");
        }
    }

    #[test]
    fn an_alert_with_an_unknown_or_missing_part_is_ignored() {
        for bad in [
            r#"{"type":"alert","id":"a","title":"t","sound":true,"ask":{"kind":"other","chat":"c","text":"x"}}"#,
            r#"{"type":"alert","title":"t","sound":true,"ask":{"kind":"message","chat":"c","text":"x"}}"#,
            r#"{"type":"waiting","items":[{"id":"a","kind":"other","title":"t","text":"x"}],"count":1}"#,
            r#"{"type":"alert_result","id":"a","outcome":"other"}"#,
        ] {
            assert_eq!(decode(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_malformed_message_is_not_read() {
        for bad in [
            r#"{"type":"unknown"}"#,
            r#"{"turn":1}"#,
            r#"{"type":"approval","turn":-1}"#,
            r#"{"type":"approval","turn":4294967296}"#,
            r#"{"type":"failed","turn":1,"failure":"other"}"#,
            r#"{"type":"pairing_code","code":"123456"}"#,
            r#"{"type":"messages","items":[{"mine":true}]}"#,
            r#"{"type":"conversations","items":null}"#,
        ] {
            assert_eq!(decode(bad), None, "{bad}");
        }
    }
}
