//! The badge side of the Bluetooth conversation: the hello, the order of what leaves, and the
//! reserve of voice that waits for the phone. No hardware.

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;

use super::messages::{Failure, FromPhone, ToPhone, Turn};
use super::wire::{self, Reassembly};
use crate::adpcm::{Adpcm, BLOCK_BYTES};

/// Voice blocks of 20 ms that wait for the link: 12 s.
pub const RESERVE: usize = 600;
/// Room in the queue for the messages around the reserve.
const MESSAGES: usize = 16;
const FRAME_BYTES: usize = 9 + BLOCK_BYTES;

/// A block of the microphone, with the codec state from before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceBlock {
    pub predictor: i16,
    pub index: u8,
    pub data: [u8; BLOCK_BYTES],
}

/// One notification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Out {
    /// A fragment of a message.
    Message(Vec<u8>),
    Voice([u8; FRAME_BYTES]),
}

/// What a waiting message is about.
#[derive(Clone, Copy, PartialEq, Eq)]
enum About {
    Start(Turn),
    /// A `Start` that answers a question: it does not wait for another link.
    Dictate(Turn),
    Send(Turn),
    Discard(Turn),
    Mute(Turn),
    Battery,
    NewConversation,
    Select,
    AskMessages,
    /// `Decide` or `Choose`: it leaves on the link where it was asked, or never.
    Decision,
    Awake,
    Other,
}

// A block is kept in place: the reserve is allocated once.
#[allow(clippy::large_enum_variant)]
enum Item {
    Message {
        about: About,
        text: String,
    },
    Voice {
        turn: Turn,
        seq: u16,
        block: VoiceBlock,
    },
}

impl Item {
    fn turn(&self) -> Option<Turn> {
        match self {
            Item::Voice { turn, .. } => Some(*turn),
            Item::Message {
                about:
                    About::Start(turn)
                    | About::Dictate(turn)
                    | About::Send(turn)
                    | About::Discard(turn)
                    | About::Mute(turn),
                ..
            } => Some(*turn),
            Item::Message { .. } => None,
        }
    }

    fn dictated(&self) -> Option<Turn> {
        match self {
            Item::Message {
                about: About::Dictate(turn),
                ..
            } => Some(*turn),
            _ => None,
        }
    }

    fn is(&self, wanted: About) -> bool {
        matches!(self, Item::Message { about, .. } if *about == wanted)
    }
}

/// A message of the phone, read.
// The lint measures the message, whose texts are on the heap.
#[allow(clippy::large_stack_frames)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Incoming {
    /// The version of its `hello`.
    Hello(u32),
    Message(FromPhone),
}

/// Reads a whole message of the phone. It needs no session, so the JSON is parsed outside the
/// lock that guards the one of the badge.
// The lint measures the value returned: its texts are on the heap.
#[allow(clippy::large_stack_frames)]
pub fn parse(text: &str) -> Option<Incoming> {
    wire::decode_hello(text)
        .map(Incoming::Hello)
        .or_else(|| wire::decode(text).map(Incoming::Message))
}

/// What the badge has to learn from the end of a link, in order: the take that `closed` gave as
/// lost, then the link.
pub fn closing(lost: Option<Turn>) -> impl Iterator<Item = FromPhone> {
    let lost = lost.map(|turn| FromPhone::Failed(turn, Failure::LinkLost));
    lost.into_iter().chain([FromPhone::Link(false)])
}

/// One conversation with the phone, over one link after the other.
pub struct Session {
    hello: String,
    /// Set from the subscription of the phone to the end of the link.
    mtu: Option<usize>,
    /// The hello of the phone was accepted on this link.
    ready: bool,
    reassembly: Reassembly,
    /// What waits to leave, in order.
    queue: VecDeque<Item>,
    /// The rest of the message under way.
    fragments: VecDeque<Vec<u8>>,
    /// What the Bluetooth stack had no room for.
    refused: Option<Out>,
    /// The take that accepts voice, and the number of its next block.
    open: Option<Turn>,
    seq: u16,
    /// The last take whose `Start` left on this link, and whether its end left too.
    started: Option<Turn>,
    ended: bool,
    /// Its end is a `Send`: the badge waits for an answer to it.
    awaited: bool,
    /// The phone has said on this link that it is linked, so the badge knows the link.
    heard_link: bool,
    /// What the last message to leave is about: it may still be under way.
    under: About,
    battery: Option<u8>,
    /// Counts the links, to drop a message read from an earlier one.
    number: u32,
    /// The phone was forgotten on this link: it is not listened to any more.
    forgotten: bool,
}

impl Session {
    /// `id` is drawn at random at each start of the badge.
    pub fn new(id: String) -> Session {
        Session {
            hello: wire::encode_hello(&id),
            mtu: None,
            ready: false,
            reassembly: Reassembly::default(),
            queue: VecDeque::with_capacity(RESERVE + MESSAGES),
            fragments: VecDeque::new(),
            refused: None,
            open: None,
            seq: 0,
            started: None,
            ended: false,
            awaited: false,
            heard_link: false,
            under: About::Other,
            battery: None,
            number: 0,
            forgotten: false,
        }
    }

    /// The number of the current link, to give to `accept_from` with what `received` returned.
    pub fn number(&self) -> u32 {
        self.number
    }

    /// The phone listens: `hello` goes first.
    pub fn subscribed(&mut self, mtu: usize) {
        self.number = self.number.wrapping_add(1);
        self.forgotten = false;
        self.heard_link = false;
        self.mtu = Some(mtu);
        self.ready = false;
        self.refused = None;
        self.drop_link_bound();
        self.fragments = wire::fragments(&self.hello, mtu).collect();
    }

    /// The link ended. A take that the phone has only begun to receive is lost with it, and so
    /// is one sent whole before the phone said that it is linked, since the badge would not
    /// learn of this end. The next link starts by discarding it, and its number is returned:
    /// the caller must give `FromPhone::Failed(turn, Failure::LinkLost)` to the badge, which
    /// may not have heard of this link yet and would wait for ever. A take whose `Start` has
    /// not left stays, unless it answers a question, and so does one that left whole. A
    /// decision that has not left whole is forgotten.
    pub fn closed(&mut self) -> Option<Turn> {
        let cut = !self.fragments.is_empty() || matches!(self.refused, Some(Out::Message(_)));
        let cut_end = cut && matches!(self.under, About::Send(_) | About::Discard(_));
        let unnoticed = self.awaited && !core::mem::take(&mut self.heard_link);
        let lost = self
            .started
            .take()
            .filter(|_| !self.ended || cut_end || unnoticed);
        if let Some(turn) = lost {
            self.close(turn);
            self.queue.retain(|item| item.turn() != Some(turn));
            let about = About::Discard(turn);
            let text = wire::encode(&ToPhone::Discard(turn));
            self.queue.push_front(Item::Message { about, text });
        }
        let unsent = self.drop_link_bound();
        if core::mem::take(&mut self.ready) {
            self.battery = None;
        }
        // The pairing goes with the forgotten phone: nothing queued for it may reach the next.
        if core::mem::take(&mut self.forgotten) {
            self.queue.clear();
        }
        self.number = self.number.wrapping_add(1);
        self.mtu = None;
        self.refused = None;
        self.fragments.clear();
        self.reassembly = Reassembly::default();
        unsent.or(lost)
    }

    /// Forgets what must not wait for another link: decisions, and dictated takes of which
    /// nothing has left. The phone has not heard of them, so there is nothing to tell it.
    /// Gives the latest of those takes.
    fn drop_link_bound(&mut self) -> Option<Turn> {
        self.queue.retain(|item| !item.is(About::Decision));
        let mut latest = None;
        while let Some(turn) = self.queue.iter().find_map(Item::dictated) {
            self.close(turn);
            self.queue.retain(|item| item.turn() != Some(turn));
            latest = Some(turn);
        }
        latest
    }

    /// The message of the phone that this fragment completes, to give to `parse`.
    pub fn received(&mut self, fragment: &[u8]) -> Option<String> {
        self.reassembly.add(fragment)
    }

    /// `accept` for a message of the link `number`: nothing once that link has ended.
    pub fn accept_from(&mut self, number: u32, incoming: Incoming) -> Vec<FromPhone> {
        if number != self.number {
            return Vec::new();
        }
        self.accept(incoming)
    }

    /// Applies a message of the phone and gives what the badge has to learn from it.
    pub fn accept(&mut self, incoming: Incoming) -> Vec<FromPhone> {
        match incoming {
            _ if self.forgotten => Vec::new(),
            // A hello left over from a closed link opens nothing.
            Incoming::Hello(_) if self.mtu.is_none() => Vec::new(),
            Incoming::Hello(wire::VERSION) => {
                self.ready = true;
                Vec::new()
            }
            Incoming::Hello(version) => {
                let outdated = if version > wire::VERSION {
                    Failure::BadgeOutdated
                } else {
                    Failure::PhoneOutdated
                };
                alloc::vec![FromPhone::Incompatible(outdated)]
            }
            Incoming::Message(message) if self.ready => {
                self.heard_link |= message == FromPhone::Link(true);
                alloc::vec![message]
            }
            Incoming::Message(_) => Vec::new(),
        }
    }

    pub fn push(&mut self, message: ToPhone) {
        let about = match message {
            ToPhone::Start(turn) => self.open_take(turn),
            // Not opened: its voice is refused and its `Send` dropped.
            ToPhone::Dictate { .. } if !self.ready => return,
            ToPhone::Dictate { turn, .. } => {
                self.open_take(turn);
                About::Dictate(turn)
            }
            ToPhone::Decide { .. } | ToPhone::Choose { .. } if !self.ready => return,
            ToPhone::Decide { .. } | ToPhone::Choose { .. } => About::Decision,
            ToPhone::Awake(_) => {
                self.queue.retain(|item| !item.is(About::Awake));
                About::Awake
            }
            ToPhone::Send(turn) => {
                // A take lost with its link has nothing left to send.
                if !self.close(turn) {
                    return;
                }
                About::Send(turn)
            }
            ToPhone::Discard(turn) => {
                if !self.drop_take(turn) {
                    return;
                }
                About::Discard(turn)
            }
            ToPhone::Mute(turn) => About::Mute(turn),
            // Nothing that waited is for another phone, and an offline one is not told later.
            ToPhone::ForgetPhone => {
                self.queue.clear();
                self.open = None;
                self.started = None;
                self.forgotten = true;
                // The next phone does not know the charge.
                self.battery = None;
                if !self.ready {
                    return;
                }
                About::Other
            }
            // One of each waits at most, so that the queue keeps to its allocation offline.
            ToPhone::NewConversation if self.waits(About::NewConversation) => return,
            ToPhone::NewConversation => About::NewConversation,
            ToPhone::Select(_) => About::Select,
            ToPhone::AskMessages if self.waits(About::AskMessages) => return,
            ToPhone::AskMessages => About::AskMessages,
            _ => About::Other,
        };
        self.enqueue(about, &message);
    }

    /// Accepts the voice of a new take.
    fn open_take(&mut self, turn: Turn) -> About {
        self.open = Some(turn);
        self.seq = 0;
        About::Start(turn)
    }

    fn enqueue(&mut self, about: About, message: &ToPhone) {
        let text = wire::encode(message);
        self.queue.push_back(Item::Message { about, text });
    }

    /// Whether such a message already waits since the last take or chosen conversation: one
    /// asked after either counts again.
    fn waits(&self, about: About) -> bool {
        let since = self.queue.iter().rev();
        since
            .take_while(|item| {
                !matches!(
                    item,
                    Item::Message {
                        about: About::Start(_) | About::Dictate(_) | About::Select,
                        ..
                    }
                )
            })
            .any(|item| item.is(about))
    }

    /// Ends the voice of a take. Tells whether it was open.
    fn close(&mut self, turn: Turn) -> bool {
        self.open.take_if(|open| *open == turn).is_some()
    }

    /// Drops what waits of a take. Tells whether the phone has heard of it, and so must be told.
    fn drop_take(&mut self, turn: Turn) -> bool {
        self.close(turn);
        // The loss of the link has already queued it.
        if self.queue.iter().any(|item| item.is(About::Discard(turn))) {
            return false;
        }
        let unheard = self
            .queue
            .iter()
            .any(|item| item.is(About::Start(turn)) || item.is(About::Dictate(turn)));
        // Unless nothing of the take is known to the phone, a waiting `Mute` may still cut the
        // voice of its answer.
        self.queue
            .retain(|item| item.turn() != Some(turn) || !unheard && item.is(About::Mute(turn)));
        !unheard && self.started == Some(turn)
    }

    /// Keeps a block of the take `turn`. Refused when that take is not open.
    pub fn voice(&mut self, turn: Turn, block: VoiceBlock) -> bool {
        if self.open != Some(turn) {
            return false;
        }
        if self.queue.len() >= RESERVE {
            self.make_room();
        }
        let seq = self.seq;
        self.seq = seq.wrapping_add(1);
        self.queue.push_back(Item::Voice { turn, seq, block });
        true
    }

    /// Drops the oldest block of a full reserve. The numbers show the phone the gap.
    fn make_room(&mut self) {
        let voice = |item: &Item| matches!(item, Item::Voice { .. });
        if self.queue.iter().filter(|item| voice(item)).count() < RESERVE {
            return;
        }
        if let Some(oldest) = self.queue.iter().position(voice) {
            self.queue.remove(oldest);
        }
    }

    /// Tells the phone the charge when it changed. Only the latest value waits.
    pub fn battery(&mut self, percent: u8) {
        if self.battery.replace(percent) == Some(percent) {
            return;
        }
        self.queue.retain(|item| !item.is(About::Battery));
        self.enqueue(About::Battery, &ToPhone::Battery(percent));
    }

    /// Whether nothing more can leave on this link.
    pub fn drained(&self) -> bool {
        self.mtu.is_none()
            || self.refused.is_none()
                && self.fragments.is_empty()
                && (!self.ready || self.queue.is_empty())
    }

    /// The next notification, if the link lets one leave.
    // The lint measures the frame of a voice block, returned by value. This is no iterator: it
    // gives again after `None`.
    #[allow(clippy::large_stack_frames, clippy::should_implement_trait)]
    pub fn next(&mut self) -> Option<Out> {
        let mtu = self.mtu?;
        if let Some(out) = self.refused.take() {
            return Some(out);
        }
        if let Some(fragment) = self.fragments.pop_front() {
            return Some(Out::Message(fragment));
        }
        if !self.ready {
            return None;
        }
        match self.queue.pop_front()? {
            Item::Message { about, text } => {
                self.under = about;
                match about {
                    About::Start(turn) | About::Dictate(turn) => {
                        self.started = Some(turn);
                        self.ended = false;
                        self.awaited = false;
                    }
                    About::Send(turn) | About::Discard(turn) => {
                        self.ended |= self.started == Some(turn);
                        self.awaited |= about == About::Send(turn) && self.started == Some(turn);
                    }
                    _ => {}
                }
                self.fragments = wire::fragments(&text, mtu).collect();
                self.fragments.pop_front().map(Out::Message)
            }
            Item::Voice { turn, seq, block } => {
                let state = Adpcm {
                    predictor: block.predictor,
                    index: block.index,
                };
                Some(Out::Voice(wire::voice_frame(turn, seq, state, &block.data)))
            }
        }
    }

    /// Takes back what could not be sent: it leaves first.
    pub fn unsent(&mut self, out: Out) {
        if self.mtu.is_some() {
            self.refused = Some(out);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::large_stack_frames)]

    use super::*;
    use crate::badge::wire::MAX_MESSAGE;
    use alloc::format;
    use alloc::string::String;
    use alloc::vec;
    use alloc::vec::Vec;

    /// What left, put back together.
    #[derive(Debug, PartialEq)]
    enum Sent {
        Text(String),
        /// Turn and number.
        Voice(u32, u16),
    }

    fn text(message: ToPhone) -> Sent {
        Sent::Text(wire::encode(&message))
    }

    fn drain(session: &mut Session) -> Vec<Sent> {
        let mut reassembly = Reassembly::default();
        let mut sent = Vec::new();
        while let Some(out) = session.next() {
            match out {
                Out::Message(fragment) => {
                    sent.extend(reassembly.add(&fragment).map(Sent::Text));
                }
                Out::Voice(frame) => sent.push(Sent::Voice(
                    u32::from_le_bytes(frame[..4].try_into().unwrap()),
                    u16::from_le_bytes(frame[4..6].try_into().unwrap()),
                )),
            }
        }
        sent
    }

    fn hello() -> Sent {
        Sent::Text(wire::encode_hello("abc"))
    }

    const PHONE_HELLO: &str = r#"{"type":"hello","version":1}"#;

    fn linked() -> Session {
        let mut session = Session::new(String::from("abc"));
        link(&mut session);
        session
    }

    /// As the screen thread does: the text is read, then applied.
    fn hear(session: &mut Session, text: &str) -> Vec<FromPhone> {
        parse(text).map_or_else(Vec::new, |incoming| session.accept(incoming))
    }

    fn link(session: &mut Session) {
        session.subscribed(247);
        assert_eq!(drain(session), [hello()]);
        assert_eq!(hear(session, PHONE_HELLO), []);
    }

    fn heard_link(session: &mut Session) {
        let link = hear(session, r#"{"type":"link","on":true}"#);
        assert_eq!(link, [FromPhone::Link(true)]);
    }

    fn block(n: u8) -> VoiceBlock {
        VoiceBlock {
            predictor: -2,
            index: 3,
            data: [n; BLOCK_BYTES],
        }
    }

    fn speak(session: &mut Session, turn: u32, blocks: usize) {
        for _ in 0..blocks {
            assert!(session.voice(turn, block(0)));
        }
    }

    #[test]
    fn nothing_leaves_before_the_hello_of_the_phone() {
        let mut session = Session::new(String::from("abc"));
        session.push(ToPhone::Start(1));
        speak(&mut session, 1, 2);
        assert_eq!(session.next(), None);
        session.subscribed(247);
        assert_eq!(drain(&mut session), [hello()]);
        assert_eq!(hear(&mut session, r#"{"type":"link","on":true}"#), []);
        assert_eq!(drain(&mut session), []);
        assert_eq!(hear(&mut session, PHONE_HELLO), []);
        assert_eq!(
            drain(&mut session),
            [
                text(ToPhone::Start(1)),
                Sent::Voice(1, 0),
                Sent::Voice(1, 1)
            ]
        );
        assert_eq!(
            hear(&mut session, r#"{"type":"link","on":true}"#),
            [FromPhone::Link(true)]
        );
    }

    #[test]
    fn a_message_is_cut_for_the_link_and_read_back() {
        let mut session = Session::new(String::from("abc"));
        session.subscribed(23);
        let mut fragments = 0;
        let mut reassembly = Reassembly::default();
        let mut read = None;
        while let Some(Out::Message(fragment)) = session.next() {
            assert!(fragment.len() <= 23 - 3);
            fragments += 1;
            read = reassembly.add(&fragment);
        }
        assert!(fragments > 1);
        assert_eq!(read, Some(wire::encode_hello("abc")));
        let mut got = None;
        for fragment in wire::fragments(PHONE_HELLO, 23) {
            got = session.received(&fragment);
        }
        assert_eq!(got.as_deref(), Some(PHONE_HELLO));
    }

    #[test]
    fn voice_of_a_take_leaves_between_its_start_and_its_send() {
        let mut session = linked();
        session.push(ToPhone::Start(1));
        speak(&mut session, 1, 300);
        session.push(ToPhone::Send(1));
        assert!(!session.voice(1, block(0)));
        let mut expected = vec![text(ToPhone::Start(1))];
        expected.extend((0..300).map(|n| Sent::Voice(1, n)));
        expected.push(text(ToPhone::Send(1)));
        assert_eq!(drain(&mut session), expected);
    }

    #[test]
    fn the_frame_carries_the_state_and_the_data() {
        let mut session = linked();
        session.push(ToPhone::Start(7));
        drain(&mut session);
        assert!(session.voice(7, block(9)));
        let state = Adpcm {
            predictor: -2,
            index: 3,
        };
        let frame = wire::voice_frame(7, 0, state, &[9; BLOCK_BYTES]);
        assert_eq!(session.next(), Some(Out::Voice(frame)));
    }

    #[test]
    fn the_blocks_of_a_closed_take_precede_its_send() {
        use crate::badge::capture::Capture;
        let mut session = linked();
        let mut capture = Capture::new(1);
        session.push(ToPhone::Start(1));
        // One block and a half: the close of the microphone pads the second.
        let stereo = vec![0; 480 * 4];
        capture.add(&stereo, |block| assert!(session.voice(1, block)));
        capture.finish(|block| assert!(session.voice(1, block)));
        session.push(ToPhone::Send(1));
        assert!(!session.voice(1, block(0)));
        assert_eq!(
            drain(&mut session),
            [
                text(ToPhone::Start(1)),
                Sent::Voice(1, 0),
                Sent::Voice(1, 1),
                text(ToPhone::Send(1))
            ]
        );
    }

    fn decisions() -> [ToPhone; 2] {
        let id = String::from("a");
        [
            ToPhone::Decide {
                id: id.clone(),
                allow: true,
            },
            ToPhone::Choose {
                id,
                question: 0,
                choice: 1,
            },
        ]
    }

    fn dictate(turn: u32) -> ToPhone {
        ToPhone::Dictate {
            turn,
            id: String::from("a"),
            question: 0,
        }
    }

    #[test]
    fn a_decision_never_waits_for_the_next_link() {
        for decision in decisions() {
            // Pushed with no link, or before the hello of the phone.
            let mut session = Session::new(String::from("abc"));
            session.push(decision.clone());
            session.subscribed(247);
            session.push(decision.clone());
            assert_eq!(drain(&mut session), [hello()]);
            assert_eq!(hear(&mut session, PHONE_HELLO), []);
            assert_eq!(drain(&mut session), []);
            // Still queued when the link ends.
            session.push(decision.clone());
            session.closed();
            link(&mut session);
            assert_eq!(drain(&mut session), []);
            // Only part of its fragments had left.
            session.closed();
            session.subscribed(23);
            drain(&mut session);
            hear(&mut session, PHONE_HELLO);
            session.push(decision.clone());
            assert!(session.next().is_some());
            session.closed();
            link(&mut session);
            assert_eq!(drain(&mut session), []);
            // The phone subscribes again without the end of the link being told.
            session.push(decision.clone());
            link(&mut session);
            assert_eq!(drain(&mut session), []);
            // On a link it leaves at once.
            session.push(decision.clone());
            assert_eq!(drain(&mut session), [text(decision)]);
        }
    }

    #[test]
    fn a_dictated_take_is_lost_with_its_link() {
        // The whole phrase waits in the queue.
        let mut session = linked();
        session.push(dictate(1));
        speak(&mut session, 1, 2);
        session.push(ToPhone::Send(1));
        assert_eq!(session.closed(), Some(1));
        link(&mut session);
        assert_eq!(drain(&mut session), []);
        // Still open: it takes no more voice.
        session.push(dictate(2));
        assert_eq!(session.closed(), Some(2));
        assert!(!session.voice(2, block(0)));
        session.push(ToPhone::Send(2));
        link(&mut session);
        assert_eq!(drain(&mut session), []);
        // Begun: the phone is told to drop it, as for another take.
        session.push(dictate(3));
        session.next();
        assert_eq!(session.closed(), Some(3));
        link(&mut session);
        assert_eq!(drain(&mut session), [text(ToPhone::Discard(3))]);
        // Sent whole on a known link, it is with the phone.
        heard_link(&mut session);
        session.push(dictate(4));
        session.push(ToPhone::Send(4));
        assert_eq!(
            drain(&mut session),
            [text(dictate(4)), text(ToPhone::Send(4))]
        );
        assert_eq!(session.closed(), None);
        // Two wait: both are dropped, and the latest is the lost one.
        link(&mut session);
        session.push(dictate(5));
        session.push(ToPhone::Send(5));
        session.push(dictate(6));
        assert_eq!(session.closed(), Some(6));
        link(&mut session);
        assert_eq!(drain(&mut session), []);
        // Asked with no link: it is not taken at all.
        session.closed();
        session.push(dictate(7));
        assert!(!session.voice(7, block(0)));
        session.push(ToPhone::Send(7));
        link(&mut session);
        assert_eq!(drain(&mut session), []);
        // The phone subscribes again without the end of the link being told.
        session.push(dictate(8));
        speak(&mut session, 8, 1);
        session.push(ToPhone::Send(8));
        link(&mut session);
        assert_eq!(drain(&mut session), []);
    }

    #[test]
    fn only_the_last_awake_waits() {
        let mut session = Session::new(String::from("abc"));
        for on in [true, false, true] {
            session.push(ToPhone::Awake(on));
        }
        link(&mut session);
        assert_eq!(drain(&mut session), [text(ToPhone::Awake(true))]);
    }

    #[test]
    fn voice_needs_an_open_turn() {
        let mut session = linked();
        assert!(!session.voice(1, block(0)));
        session.push(ToPhone::Start(1));
        assert!(!session.voice(2, block(0)));
        session.push(ToPhone::Discard(1));
        assert!(!session.voice(1, block(0)));
    }

    #[test]
    fn a_take_given_up_before_the_link_sends_nothing() {
        let mut session = Session::new(String::from("abc"));
        session.push(ToPhone::Start(1));
        speak(&mut session, 1, 200);
        session.push(ToPhone::Mute(1));
        session.push(ToPhone::Discard(1));
        link(&mut session);
        assert_eq!(drain(&mut session), []);
        // Nor when it was already sent, as when the phone is found missing while waiting.
        session.closed();
        session.push(ToPhone::Start(2));
        speak(&mut session, 2, 1);
        session.push(ToPhone::Send(2));
        session.push(ToPhone::Discard(2));
        link(&mut session);
        assert_eq!(drain(&mut session), []);
    }

    #[test]
    fn a_discard_after_its_start_drops_the_waiting_voice_and_is_sent() {
        let mut session = linked();
        session.push(ToPhone::Start(1));
        speak(&mut session, 1, 2);
        assert!(matches!(session.next(), Some(Out::Message(_))));
        session.push(ToPhone::Discard(1));
        assert_eq!(drain(&mut session), [text(ToPhone::Discard(1))]);
    }

    #[test]
    fn a_new_conversation_asked_offline_leaves_before_the_next_start() {
        let mut session = Session::new(String::from("abc"));
        session.push(ToPhone::NewConversation);
        session.push(ToPhone::Start(1));
        link(&mut session);
        assert_eq!(
            drain(&mut session),
            [text(ToPhone::NewConversation), text(ToPhone::Start(1))]
        );
    }

    #[test]
    fn a_lost_link_drops_the_take_and_starts_again_with_hello() {
        let mut session = linked();
        session.push(ToPhone::Start(1));
        speak(&mut session, 1, 3);
        session.next();
        let refused = session.next().unwrap();
        session.unsent(refused);
        session.push(ToPhone::Send(1));
        session.closed();
        assert_eq!(session.next(), None);
        assert!(!session.voice(1, block(0)));
        // The badge learns of the loss after the session did.
        session.push(ToPhone::Discard(1));
        session.push(ToPhone::Send(1));
        session.push(ToPhone::NewConversation);
        link(&mut session);
        assert_eq!(
            drain(&mut session),
            [text(ToPhone::Discard(1)), text(ToPhone::NewConversation)]
        );
    }

    #[test]
    fn a_link_dropped_before_the_hellos_keeps_the_take() {
        let mut session = Session::new(String::from("abc"));
        session.push(ToPhone::Start(1));
        session.subscribed(247);
        session.next();
        session.closed();
        link(&mut session);
        assert_eq!(drain(&mut session), [text(ToPhone::Start(1))]);
        // A hello left over from a closed link opens nothing.
        session.closed();
        assert_eq!(hear(&mut session, PHONE_HELLO), []);
        session.push(ToPhone::NewConversation);
        assert_eq!(session.next(), None);
    }

    #[test]
    fn a_take_whose_start_has_not_left_survives_the_link() {
        let mut session = linked();
        session.push(ToPhone::Start(1));
        speak(&mut session, 1, 1);
        session.closed();
        speak(&mut session, 1, 1);
        session.push(ToPhone::Send(1));
        link(&mut session);
        assert_eq!(
            drain(&mut session),
            [
                text(ToPhone::Start(1)),
                Sent::Voice(1, 0),
                Sent::Voice(1, 1),
                text(ToPhone::Send(1))
            ]
        );
    }

    use crate::badge::memory::Memory;
    use crate::badge::state::{Badge, Button, Effect, Screen};

    fn bonded() -> Badge {
        let memory = Memory {
            bond: Some([0; 40]),
            ..Memory::default()
        };
        Badge::new(0, &memory)
    }

    /// What the screen thread does with the effects of the badge.
    fn pass(badge: &mut Badge, session: &mut Session) {
        while let Some(effect) = badge.take_effect() {
            if let Effect::Phone(message) = effect {
                session.push(message);
            }
        }
    }

    #[test]
    fn a_take_lost_before_the_badge_heard_of_the_link_is_shown_as_lost() {
        for sent_by_pwr in [false, true] {
            let (mut badge, mut session) = (bonded(), Session::new(String::from("abc")));
            badge.button(0, Button::Pwr);
            badge.level(100, 0.5);
            pass(&mut badge, &mut session);
            speak(&mut session, 1, 3);
            if sent_by_pwr {
                badge.button(200, Button::Pwr);
                pass(&mut badge, &mut session);
            }
            link(&mut session);
            // `Start` and some voice leave, then the link drops before its `Link(true)`.
            session.next();
            session.next();
            let lost = session.closed();
            assert_eq!(lost, Some(1));
            badge.phone(300, FromPhone::Failed(1, Failure::LinkLost));
            pass(&mut badge, &mut session);
            assert_eq!(badge.screen(), Screen::Failure(Failure::LinkLost));
            link(&mut session);
            badge.phone(1_000, FromPhone::Link(true));
            assert_eq!(badge.screen(), Screen::Failure(Failure::LinkLost));
            // The phone frees its microphone, once, and hears nothing else of the take.
            assert_eq!(drain(&mut session), [text(ToPhone::Discard(1))]);
        }
    }

    #[test]
    fn the_discard_of_a_lost_take_leaves_first_on_the_next_link() {
        let mut session = linked();
        session.push(ToPhone::Start(1));
        session.next();
        assert_eq!(session.closed(), Some(1));
        session.push(ToPhone::NewConversation);
        session.push(ToPhone::Discard(1));
        link(&mut session);
        assert_eq!(
            drain(&mut session),
            [text(ToPhone::Discard(1)), text(ToPhone::NewConversation)]
        );
        assert_eq!(session.closed(), None);
    }

    #[test]
    fn a_take_fully_sent_is_not_lost_with_the_link() {
        let mut session = linked();
        heard_link(&mut session);
        session.push(ToPhone::Start(1));
        session.push(ToPhone::Send(1));
        drain(&mut session);
        session.push(ToPhone::Mute(1));
        assert_eq!(session.closed(), None);
        // The badge gives up the answer: the phrase is with the phone already.
        session.push(ToPhone::Discard(1));
        link(&mut session);
        assert_eq!(drain(&mut session), [text(ToPhone::Mute(1))]);
    }

    #[test]
    fn a_send_cut_by_the_link_loses_the_take() {
        let mut session = linked();
        session.push(ToPhone::Start(1));
        drain(&mut session);
        session.subscribed(12);
        drain(&mut session);
        assert_eq!(hear(&mut session, PHONE_HELLO), []);
        session.push(ToPhone::Send(1));
        session.next();
        assert_eq!(session.closed(), Some(1));
    }

    #[test]
    fn one_new_conversation_and_one_request_of_messages_wait() {
        let mut session = Session::new(String::from("abc"));
        for _ in 0..100 {
            session.push(ToPhone::NewConversation);
            session.push(ToPhone::AskMessages);
        }
        assert_eq!(session.queue.len(), 2);
        // One asked after a take still counts, and the take keeps its own.
        session.push(ToPhone::Start(1));
        session.push(ToPhone::Send(1));
        session.push(ToPhone::NewConversation);
        session.push(ToPhone::NewConversation);
        link(&mut session);
        assert_eq!(
            drain(&mut session),
            [
                text(ToPhone::NewConversation),
                text(ToPhone::AskMessages),
                text(ToPhone::Start(1)),
                text(ToPhone::Send(1)),
                text(ToPhone::NewConversation)
            ]
        );
    }

    #[test]
    fn the_next_phone_is_told_the_battery() {
        let mut session = Session::new(String::from("abc"));
        session.battery(82);
        session.push(ToPhone::ForgetPhone);
        link(&mut session);
        session.battery(82);
        assert_eq!(drain(&mut session), [text(ToPhone::Battery(82))]);
    }

    #[test]
    fn a_phone_forgotten_offline_is_not_told_to_the_next_one() {
        let mut session = Session::new(String::from("abc"));
        session.push(ToPhone::NewConversation);
        session.push(ToPhone::ForgetPhone);
        link(&mut session);
        assert_eq!(drain(&mut session), []);
        session.push(ToPhone::ForgetPhone);
        assert_eq!(drain(&mut session), [text(ToPhone::ForgetPhone)]);
    }

    #[test]
    fn a_forget_that_did_not_leave_is_not_told_to_the_next_phone() {
        let mut session = linked();
        session.push(ToPhone::ForgetPhone);
        session.closed();
        link(&mut session);
        assert_eq!(drain(&mut session), []);
    }

    #[test]
    fn a_take_handed_over_before_the_phone_said_linked_is_lost_with_the_link() {
        let mut session = linked();
        session.push(ToPhone::Start(1));
        session.push(ToPhone::Send(1));
        drain(&mut session);
        assert_eq!(session.closed(), Some(1));
        link(&mut session);
        assert_eq!(drain(&mut session), [text(ToPhone::Discard(1))]);
        // A take that the badge gave up needs nothing, and the word of an earlier link is stale.
        heard_link(&mut session);
        session.closed();
        link(&mut session);
        session.push(ToPhone::Start(2));
        session.next();
        session.push(ToPhone::Discard(2));
        drain(&mut session);
        assert_eq!(session.closed(), None);
    }

    #[test]
    fn a_new_conversation_counts_again_after_a_chosen_one() {
        let mut session = Session::new(String::from("abc"));
        session.push(ToPhone::NewConversation);
        session.push(ToPhone::Select(String::from("7")));
        session.push(ToPhone::NewConversation);
        link(&mut session);
        assert_eq!(
            drain(&mut session),
            [
                text(ToPhone::NewConversation),
                text(ToPhone::Select(String::from("7"))),
                text(ToPhone::NewConversation)
            ]
        );
    }

    #[test]
    fn a_message_of_an_earlier_link_is_not_applied_to_the_new_one() {
        let mut session = linked();
        let old = session.number();
        session.closed();
        session.subscribed(247);
        drain(&mut session);
        session.push(ToPhone::NewConversation);
        assert_eq!(session.accept_from(old, parse(PHONE_HELLO).unwrap()), []);
        assert_eq!(drain(&mut session), []);
        let new = session.number();
        assert_ne!(old, new);
        session.accept_from(new, parse(PHONE_HELLO).unwrap());
        assert_eq!(drain(&mut session), [text(ToPhone::NewConversation)]);
    }

    #[test]
    fn nothing_of_a_forgotten_phone_is_applied_and_nothing_of_its_take_is_kept() {
        let mut session = linked();
        session.push(ToPhone::Start(1));
        session.next();
        session.push(ToPhone::ForgetPhone);
        assert_eq!(hear(&mut session, r#"{"type":"link","on":true}"#), []);
        assert_eq!(drain(&mut session), [text(ToPhone::ForgetPhone)]);
        assert_eq!(session.closed(), None);
        link(&mut session);
        assert_eq!(drain(&mut session), []);
        heard_link(&mut session);
    }

    #[test]
    fn the_session_is_drained_once_nothing_can_leave() {
        let mut session = Session::new(String::from("abc"));
        session.push(ToPhone::NewConversation);
        assert!(session.drained());
        session.subscribed(247);
        assert!(!session.drained());
        session.next();
        assert!(session.drained());
        session.accept(parse(PHONE_HELLO).unwrap());
        assert!(!session.drained());
        let out = session.next().unwrap();
        session.unsent(out);
        assert!(!session.drained());
        drain(&mut session);
        assert!(session.drained());
    }

    #[test]
    fn a_lost_link_tells_the_badge_the_take_before_the_link() {
        assert_eq!(
            Vec::from_iter(closing(Some(3))),
            [
                FromPhone::Failed(3, Failure::LinkLost),
                FromPhone::Link(false)
            ]
        );
        assert_eq!(Vec::from_iter(closing(None)), [FromPhone::Link(false)]);
    }

    #[test]
    fn the_sequence_restarts_at_each_take_and_wraps() {
        let mut session = linked();
        session.push(ToPhone::Start(1));
        drain(&mut session);
        for n in 0..=u32::from(u16::MAX) + 1 {
            speak(&mut session, 1, 1);
            assert_eq!(drain(&mut session), [Sent::Voice(1, n as u16)]);
        }
        session.push(ToPhone::Send(1));
        session.push(ToPhone::Start(2));
        drain(&mut session);
        speak(&mut session, 2, 1);
        assert_eq!(drain(&mut session), [Sent::Voice(2, 0)]);
    }

    #[test]
    fn a_full_reserve_drops_the_oldest_block_and_keeps_the_numbers() {
        let mut session = Session::new(String::from("abc"));
        session.push(ToPhone::Start(1));
        speak(&mut session, 1, RESERVE + 2);
        session.push(ToPhone::Send(1));
        link(&mut session);
        let sent = drain(&mut session);
        assert_eq!(sent.len(), RESERVE + 2);
        assert_eq!(sent[0], text(ToPhone::Start(1)));
        assert_eq!(sent[1], Sent::Voice(1, 2));
        assert_eq!(sent[RESERVE], Sent::Voice(1, RESERVE as u16 + 1));
        assert_eq!(sent[RESERVE + 1], text(ToPhone::Send(1)));
    }

    #[test]
    fn another_version_gives_the_side_to_update_and_passes_nothing() {
        for (version, failure) in [(2, Failure::BadgeOutdated), (0, Failure::PhoneOutdated)] {
            let mut session = Session::new(String::from("abc"));
            session.push(ToPhone::NewConversation);
            session.subscribed(247);
            drain(&mut session);
            let hello = format!(r#"{{"type":"hello","version":{version}}}"#);
            assert_eq!(
                hear(&mut session, &hello),
                [FromPhone::Incompatible(failure)]
            );
            assert_eq!(hear(&mut session, r#"{"type":"link","on":true}"#), []);
            assert_eq!(drain(&mut session), []);
        }
    }

    #[test]
    fn a_refused_notification_is_sent_again_first() {
        let mut session = linked();
        session.push(ToPhone::Start(1));
        speak(&mut session, 1, 2);
        let refused = session.next().unwrap();
        session.unsent(refused.clone());
        assert_eq!(session.next(), Some(refused));
    }

    #[test]
    fn the_battery_is_sent_once_per_value() {
        let mut session = linked();
        for (percent, told) in [(82, true), (82, false), (81, true), (81, false)] {
            session.battery(percent);
            let expected = told.then(|| text(ToPhone::Battery(percent)));
            assert_eq!(drain(&mut session), Vec::from_iter(expected), "{percent}");
        }
        session.battery(80);
        session.battery(79);
        session.battery(79);
        // Only the latest value waits.
        assert_eq!(drain(&mut session), [text(ToPhone::Battery(79))]);
        session.battery(79);
        assert_eq!(drain(&mut session), []);
        // The next link is told again.
        session.closed();
        link(&mut session);
        session.battery(79);
        assert_eq!(drain(&mut session), [text(ToPhone::Battery(79))]);
    }

    #[test]
    fn a_dropped_message_gives_its_memory_back() {
        let mut session = linked();
        let long = "a".repeat(MAX_MESSAGE + 1);
        for fragment in wire::fragments(&long, 247) {
            assert_eq!(session.received(&fragment), None);
        }
        assert_eq!(session.reassembly.capacity(), 0);
        let largest = "a".repeat(MAX_MESSAGE);
        let mut cut: Vec<_> = wire::fragments(&largest, 247).collect();
        cut.pop();
        for fragment in cut {
            session.received(&fragment);
            assert!(session.reassembly.capacity() <= MAX_MESSAGE);
        }
    }

    #[test]
    fn an_end_of_take_half_sent_is_lost_with_the_link() {
        let mut session = linked();
        session.push(ToPhone::Start(1));
        drain(&mut session);
        session.subscribed(12);
        drain(&mut session);
        assert_eq!(hear(&mut session, PHONE_HELLO), []);
        // The badge knows of this link: only the cut end tells the loss.
        heard_link(&mut session);
        session.push(ToPhone::Send(1));
        session.next();
        assert_eq!(session.closed(), Some(1));
    }
}
