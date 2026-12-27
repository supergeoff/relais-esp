//! The Bluetooth link with RELAIS: advertising, pairing and the two directions of the format. The
//! controller and the host run in their own thread, above the other two, so that the screen never
//! delays the radio. What to say and in which order is the `Session`'s business.

use alloc::{boxed::Box, string::String};
use core::{
    cell::{Cell, RefCell},
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
};

use embassy_executor::Spawner;
use embassy_futures::{
    join::{join, join3},
    select::{Either3, select, select3},
};
use embassy_sync::{
    blocking_mutex::{Mutex, raw::CriticalSectionRawMutex},
    channel::Channel,
    signal::Signal,
};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_hal::{efuse, peripherals::BT, system::Cpu};
use esp_radio::ble::controller::BleConnector;
use esp_rtos::{
    embassy::Executor,
    thread::{Stack, ThreadSpawner},
};
use log::{error, info, warn};
use static_cell::{ConstStaticCell, StaticCell};
use trouble_host::prelude::*;

use board_model::{
    adpcm::BLOCK_SAMPLES,
    badge::{
        playback::{Counters, Playback, Pull},
        rest::{REST_INTERVAL_MS, is_slow},
        session::{Out, Session},
    },
    ble_logic::{link_overdue, may_pair, static_address},
};

use crate::{
    power::{self, Pace},
    stack::Painted,
    times::{self, Mark},
};

/// The name the phone looks for.
const NAME: &str = "RELAIS";
/// Service `6f1d0001-5b0e-4c55-9d0a-3f2b7c1e8a40`, in the byte order of advertising data.
const SERVICE_UUID_LE: [u8; 16] = [
    0x40, 0x8a, 0x1e, 0x7c, 0x2b, 0x3f, 0x0a, 0x9d, 0x55, 0x4c, 0x0e, 0x5b, 0x01, 0x00, 0x1d, 0x6f,
];
/// The largest fragment of the phone, for the ATT MTU of 247 that the packets allow.
const FRAGMENT_MAX: usize = 244;
/// Bytes of the stored pairing.
const BOND_LEN: usize = 40;
/// Longest drain of the session before a link is dropped.
const DRAIN_LIMIT: Duration = Duration::from_secs(2);
/// Time for the stack to put the last notifications on the air.
const FLUSH: Duration = Duration::from_millis(200);
/// Time for the disconnection to leave.
const DISCONNECT: Duration = Duration::from_millis(100);
/// Time for a phone that is refused to fail its encryption and leave.
const REFUSED_STAY: Duration = Duration::from_secs(3);
/// Wait before a notification that found no memory is tried again.
const NOTIFY_RETRY: Duration = Duration::from_millis(5);
pub type Bond = [u8; BOND_LEN];
/// Connection interval in milliseconds, as the phone last set it, 0 without a link.
static INTERVAL_MS: AtomicU32 = AtomicU32::new(0);

/// What the screen thread learns from the link, in order.
pub enum Event {
    /// The pairing code to show, or `None` to take it away.
    Code(Option<u32>),
    /// A pairing succeeded: what to keep.
    Bonded(Bond),
    /// A whole message of the phone, and the number of the link that carried it.
    Text(u32, String),
    /// The link ended, with the take that it lost.
    Closed(Option<u32>),
}

/// The conversation, with its reserve in PSRAM. Every hold is short.
static SESSION: Mutex<CriticalSectionRawMutex, RefCell<Option<Box<Session>>>> =
    Mutex::new(RefCell::new(None));
/// Raised when something may wait to be sent.
static WORK: Signal<CriticalSectionRawMutex, ()> = Signal::new();
pub static EVENTS: Channel<CriticalSectionRawMutex, Event, 8> = Channel::new();
/// The pairing that the stack is to know.
static BOND: Mutex<CriticalSectionRawMutex, Cell<Option<Bond>>> = Mutex::new(Cell::new(None));
/// Raised when `BOND` or `STOPPED` changed, to stop advertising with what was true before.
static CHANGED: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Set for good by `close`: nothing is advertised any more.
static STOPPED: AtomicBool = AtomicBool::new(false);
static CONNECTED: AtomicBool = AtomicBool::new(false);
/// Set at each connection, until `came_up` reads it.
static CAME_UP: AtomicBool = AtomicBool::new(false);
/// Asks to send what remains and to drop the link.
static DROP: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Raised once that link is gone.
static DROPPED: Signal<CriticalSectionRawMutex, ()> = Signal::new();

/// The voice of the answer, from the frames of the phone to the player. Every hold is short.
static PLAYBACK: Mutex<CriticalSectionRawMutex, RefCell<Playback>> =
    Mutex::new(RefCell::new(Playback::new()));
/// Raised when a frame of the voice arrived, or when the reserve was emptied. It serves one
/// waiter: the player.
pub static VOICE: Signal<CriticalSectionRawMutex, ()> = Signal::new();

/// What `next_voice` gave.
pub enum Voice {
    /// The buffer holds the next 20 ms.
    Sound,
    /// Nothing yet: ask again in 10 ms or at `VOICE`.
    Wait,
    /// Nothing to play until `VOICE`.
    Over,
}

/// Fills `pcm` with the next 20 ms of the answer, 16 kHz mono. The player asks once for each
/// block that it plays. It leaves `pcm` as it was for anything else than `Voice::Sound`.
pub fn next_voice(pcm: &mut [i16; BLOCK_SAMPLES]) -> Voice {
    let now_ms = Instant::now().as_millis();
    // The block is decoded outside the lock.
    match PLAYBACK.lock(|cell| cell.borrow_mut().pull(now_ms)) {
        Pull::Sound(block) => {
            match block {
                Some(block) => block.samples(pcm),
                None => pcm.fill(0),
            }
            Voice::Sound
        }
        Pull::Wait => Voice::Wait,
        Pull::Over => Voice::Over,
    }
}

/// Silences the answer that the phone is sending, as PWR or BOOT does. Its later frames are
/// ignored; the next answer is heard.
pub fn stop_voice() {
    let now_ms = Instant::now().as_millis();
    PLAYBACK.lock(|cell| cell.borrow_mut().stop(now_ms));
    VOICE.signal(());
}

/// Lets the next answer be heard at once, even just after a button: the phone is asked to say it.
pub fn release_voice() {
    PLAYBACK.lock(|cell| cell.borrow_mut().release());
}

/// Whether sound of the answer waits to be played.
pub fn voice_pending() -> bool {
    PLAYBACK.lock(|cell| cell.borrow().pending())
}

/// Frames received and lost, underruns and frames dropped, since the start.
pub fn voice_counters() -> Counters {
    PLAYBACK.lock(|cell| cell.borrow().counters())
}

/// Empties the reserve of the voice.
fn clear_voice() {
    PLAYBACK.lock(|cell| cell.borrow_mut().clear());
    VOICE.signal(());
}

/// Empties the reserve and refuses the frames that the link still brings while it drains.
fn close_voice() {
    PLAYBACK.lock(|cell| {
        let mut playback = cell.borrow_mut();
        playback.close();
        // Without a link, no end of link would open it again.
        if !CONNECTED.load(Ordering::Relaxed) {
            playback.clear();
        }
    });
    VOICE.signal(());
}

/// Gives the conversation to the link. Before that, `session` does nothing.
pub fn install(session: Box<Session>) {
    SESSION.lock(|cell| *cell.borrow_mut() = Some(session));
}

/// Runs `f` on the conversation, then wakes the sender.
pub fn session<R>(f: impl FnOnce(&mut Session) -> R) -> Option<R> {
    let result = locked(f);
    WORK.signal(());
    result
}

fn locked<R>(f: impl FnOnce(&mut Session) -> R) -> Option<R> {
    SESSION.lock(|cell| cell.borrow_mut().as_mut().map(|session| f(session)))
}

/// Whether a phone that may pair is connected.
pub fn linked() -> bool {
    CONNECTED.load(Ordering::Relaxed)
}

/// Whether a phone has connected since the last call.
pub fn came_up() -> bool {
    CAME_UP.swap(false, Ordering::Relaxed)
}

/// Waits until what was said has left for the phone, 2 s at most.
pub async fn flush() {
    if !linked() {
        return;
    }
    let drained = async {
        while locked(|session| !session.drained()) == Some(true) {
            Timer::after_millis(10).await;
        }
        Timer::after(FLUSH).await;
    };
    let _ = with_timeout(DRAIN_LIMIT, drained).await;
}

/// Sends what remains, 2 s at most, drops the link and stops advertising, for the sleep. It
/// returns at once without a link.
pub async fn close() {
    STOPPED.store(true, Ordering::Relaxed);
    CHANGED.signal(());
    close_voice();
    drop_link().await;
}

/// Sends what remains as `close` does, drops the link, then removes the pairing: the next phone
/// may pair. The caller erases it from the flash.
pub async fn forget() {
    // The stack keeps it until the link is gone.
    BOND.lock(|cell| cell.set(None));
    CHANGED.signal(());
    close_voice();
    drop_link().await;
}

async fn drop_link() {
    DROPPED.reset();
    DROP.signal(());
    if !CONNECTED.load(Ordering::Relaxed) {
        return;
    }
    let limit = DRAIN_LIMIT + DISCONNECT + DISCONNECT;
    if with_timeout(limit, DROPPED.wait()).await.is_err() {
        warn!("BLE: the link did not end in time");
    }
}

// The lint flags the generated constructors of the service, which return it by value. They run
// once, at the start of the Bluetooth thread.
#[allow(clippy::large_stack_frames)]
mod gatt {
    use board_model::adpcm::BLOCK_BYTES;
    use trouble_host::prelude::*;

    use super::FRAGMENT_MAX;

    #[gatt_server]
    pub struct Server {
        pub relais: RelaisService,
    }

    // The values are never stored: the notifications give their own bytes.
    #[gatt_service(uuid = "6f1d0001-5b0e-4c55-9d0a-3f2b7c1e8a40")]
    pub struct RelaisService {
        #[characteristic(uuid = "6f1d0002-5b0e-4c55-9d0a-3f2b7c1e8a40", notify, permissions(authenticated), value = [0; 9 + BLOCK_BYTES])]
        pub voice: [u8; 9 + BLOCK_BYTES],
        #[characteristic(uuid = "6f1d0003-5b0e-4c55-9d0a-3f2b7c1e8a40", notify, permissions(authenticated), value = [0; 1])]
        pub to_phone: [u8; 1],
        #[characteristic(
            uuid = "6f1d0004-5b0e-4c55-9d0a-3f2b7c1e8a40",
            write,
            permissions(authenticated)
        )]
        pub to_badge: heapless::Vec<u8, FRAGMENT_MAX>,
        // Last, so that the handles that a bonded phone has kept do not move. Its frames go to
        // the reserve of the voice, never to this value.
        #[characteristic(uuid = "6f1d0005-5b0e-4c55-9d0a-3f2b7c1e8a40", write_without_response, permissions(authenticated), value = [0; 9 + BLOCK_BYTES])]
        pub speaker: [u8; 9 + BLOCK_BYTES],
    }
}

use gatt::Server;

type Ble = ExternalController<BleConnector<'static>, 4>;
type Host<'a> = trouble_host::Stack<'a, Ble, DefaultPacketPool>;
type Connected<'a, 'b> = GattConnection<'a, 'b, DefaultPacketPool>;

static BLE_STACK: ConstStaticCell<Stack<20480>> = ConstStaticCell::new(Stack::new());
static BLE_PAINT: Painted = Painted::new();
static BLE_EXECUTOR: StaticCell<Executor> = StaticCell::new();
const BLE_PRIORITY: usize = 2;

/// Starts the Bluetooth thread with the stored pairing. It runs before the Wi-Fi controller is
/// created, as their coexistence wants. A controller failure is logged: the badge runs offline.
pub fn start(bt: BT<'static>, bond: Option<Bond>) {
    BOND.lock(|cell| cell.set(bond));
    let stack = BLE_STACK.take();
    let bottom = core::ptr::from_mut(stack).expose_provenance();
    drop(
        ThreadSpawner::from_static(stack)
            .with_pinned_to(Cpu::current())
            .with_priority(BLE_PRIORITY)
            .spawn(move || {
                // SAFETY: `bottom` is the start of the stack of this thread.
                unsafe { BLE_PAINT.paint(bottom) };
                BLE_EXECUTOR
                    .init_with(Executor::new)
                    .run(|spawner: Spawner| match ble_task(bt) {
                        Ok(token) => spawner.spawn(token),
                        Err(err) => error!("BLE: task allocation failed: {err}"),
                    });
            }),
    );
}

fn encode_bond(bond: &BondInformation) -> Bond {
    let mut out = [0; BOND_LEN];
    out[..16].copy_from_slice(&bond.ltk.to_le_bytes());
    out[16] = bond.identity.addr.kind.into_inner();
    out[17..23].copy_from_slice(&bond.identity.addr.addr.into_inner());
    if let Some(irk) = bond.identity.irk {
        out[23] = 1;
        out[24..].copy_from_slice(&irk.to_le_bytes());
    }
    out
}

fn decode_bond(bytes: &Bond) -> BondInformation {
    let mut ltk = [0; 16];
    ltk.copy_from_slice(&bytes[..16]);
    let mut address = [0; 6];
    address.copy_from_slice(&bytes[17..23]);
    let mut irk = [0; 16];
    irk.copy_from_slice(&bytes[24..]);
    let identity = Identity {
        addr: Address::new(AddrKind::new(bytes[16]), BdAddr::new(address)),
        irk: (bytes[23] == 1)
            .then(|| IdentityResolvingKey::from_le_bytes(irk))
            .flatten(),
    };
    BondInformation::new(
        identity,
        LongTermKey::from_le_bytes(ltk),
        SecurityLevel::EncryptedAuthenticated,
        true,
    )
}

fn board_address() -> Address {
    let mac = efuse::interface_mac_address(efuse::InterfaceMacAddress::Bluetooth);
    let mut bytes = [0; 6];
    bytes.copy_from_slice(mac.as_bytes());
    Address::random(static_address(bytes))
}

/// Makes the stack know the pairing of `BOND`, and no other: the stack adds one while a pairing
/// is still under way, which may fail.
fn reconcile(stack: &Host<'_>) {
    while let Some(identity) =
        stack.with_bond_information(|bonds| bonds.first().map(|bond| bond.identity))
    {
        if stack.remove_bond_information(identity).is_err() {
            warn!("BLE: a pairing could not be removed");
            break;
        }
    }
    if let Some(bond) = BOND.lock(Cell::get)
        && stack.add_bond_information(decode_bond(&bond)).is_err()
    {
        warn!("BLE: the stored pairing was refused");
    }
}

// The lint counts the future of the task, which lives in the executor's static storage. The
// frames that do use the thread's stack are measured by `BLE_PAINT`.
#[allow(clippy::large_stack_frames)]
#[embassy_executor::task]
async fn ble_task(bt: BT<'static>) {
    let config = esp_radio::ble::Config::default().with_modem_sleep(true);
    let connector = match BleConnector::new(bt, config) {
        Ok(connector) => connector,
        Err(err) => return error!("BLE: controller unavailable: {err:?}"),
    };
    let controller: Ble = ExternalController::new(connector);
    let mut resources: HostResources<DefaultPacketPool, 1, 2> = HostResources::new();
    let stack = trouble_host::new(controller, &mut resources)
        .set_random_address(board_address())
        .set_io_capabilities(IoCapabilities::DisplayOnly)
        .build();
    let mut peripheral = stack.peripheral();
    let mut runner = stack.runner();
    let server = match Server::new_with_config(GapConfig::Peripheral(PeripheralConfig {
        name: NAME,
        appearance: &appearance::UNKNOWN,
    })) {
        Ok(server) => server,
        Err(err) => return error!("BLE: GATT server unavailable: {err}"),
    };
    let run_host = async {
        if runner.run().await.is_err() {
            error!("BLE: the host stopped");
        }
    };
    let Some(mut pace) = power::REST.receiver() else {
        return error!("BLE: no receiver for the rest");
    };
    join(run_host, async {
        loop {
            CHANGED.reset();
            reconcile(&stack);
            if STOPPED.load(Ordering::Relaxed) {
                core::future::pending::<()>().await;
            }
            let rest = pace.try_get().unwrap_or(false);
            // A change of pace starts the advertising again, with the other interval.
            match select3(
                advertise(&mut peripheral, &server, rest),
                CHANGED.wait(),
                pace.changed(),
            )
            .await
            {
                Either3::First(Ok(connection)) => {
                    serve(&stack, &server, &connection, &mut pace).await;
                }
                Either3::First(Err(_)) => {
                    warn!("BLE: advertising failed");
                    Timer::after_secs(1).await;
                }
                Either3::Second(()) | Either3::Third(_) => {}
            }
        }
    })
    .await;
}

async fn advertise<'values, 'server, C: Controller>(
    peripheral: &mut Peripheral<'values, C, DefaultPacketPool>,
    server: &'server Server<'values>,
    rest: bool,
) -> Result<Connected<'values, 'server>, BleHostError<C::Error>> {
    let mut adv_data = [0; 31];
    let adv_len = AdStructure::encode_slice(
        &[
            AdStructure::Flags(LE_GENERAL_DISCOVERABLE | BR_EDR_NOT_SUPPORTED),
            AdStructure::CompleteServiceUuids128(&[SERVICE_UUID_LE]),
        ],
        &mut adv_data[..],
    )?;
    let mut scan_data = [0; 31];
    let scan_len = AdStructure::encode_slice(
        &[AdStructure::CompleteLocalName(NAME.as_bytes())],
        &mut scan_data[..],
    )?;
    let params = AdvertisementParameters {
        interval_min: Duration::from_millis(if rest { 1_000 } else { 20 }),
        interval_max: Duration::from_millis(if rest { 1_000 } else { 30 }),
        ..Default::default()
    };
    let advertiser = peripheral
        .advertise(
            &params,
            Advertisement::ConnectableScannableUndirected {
                adv_data: &adv_data[..adv_len],
                scan_data: &scan_data[..scan_len],
            },
        )
        .await?;
    times::mark(Mark::Advertising);
    Ok(advertiser.accept().await?.with_attribute_server(server)?)
}

/// Interval of the link while the badge is awake, in milliseconds.
const FAST_INTERVAL_MS: u32 = 15;
/// Time a new link stays fast before a resting badge slows it, for the discovery and the
/// encryption of the phone.
const SETTLE: Duration = Duration::from_secs(5);

/// Asks the phone for this connection interval. It may refuse, or change it again later.
async fn ask_interval(stack: &Host<'_>, connection: &Connection<'_, DefaultPacketPool>, ms: u32) {
    let interval = Duration::from_millis(u64::from(ms));
    let params = RequestedConnParams {
        min_connection_interval: interval,
        max_connection_interval: interval,
        max_latency: 0,
        min_event_length: Duration::from_millis(0),
        max_event_length: Duration::from_millis(0),
        supervision_timeout: Duration::from_secs(6),
    };
    if connection
        .update_connection_params(stack, &params)
        .await
        .is_err()
    {
        warn!("BLE: interval refused");
    }
}

/// Asks for the fast link: 15 ms interval and 251 byte packets. The phone may refuse. The badge does
/// not ask for 2M; the phone may. 1M hears a weaker signal and carries the voice with room to spare.
async fn tune(stack: &Host<'_>, connection: &Connection<'_, DefaultPacketPool>) {
    ask_interval(stack, connection, FAST_INTERVAL_MS).await;
    if connection
        .update_data_length(stack, 251, 2120)
        .await
        .is_err()
    {
        warn!("BLE: data length refused");
    }
}

/// Slows the link while the badge rests, and asks for the fast one again when it resumes. `tune`
/// has asked for it first.
async fn follow_pace(
    stack: &Host<'_>,
    connection: &Connection<'_, DefaultPacketPool>,
    pace: &mut Pace,
) {
    let start = Instant::now();
    let mut slow = false;
    loop {
        let rest = pace.try_get().unwrap_or(false);
        if rest != slow {
            if rest && start.elapsed() < SETTLE {
                // A wake in the meantime ends the wait.
                select(Timer::at(start + SETTLE), pace.changed()).await;
                continue;
            }
            slow = rest;
            let ms = if rest {
                REST_INTERVAL_MS
            } else {
                FAST_INTERVAL_MS
            };
            ask_interval(stack, connection, ms).await;
        }
        pace.changed().await;
    }
}

/// The code of the controller for the end of a link, and its name when it is a known error.
type Reason = (u8, Option<Error>);

/// What the parts of one connection share.
struct Link {
    code_shown: Cell<bool>,
    /// Encrypted, authenticated and subscribed.
    ready: Cell<bool>,
    /// A notification is under way.
    sending: Cell<bool>,
    /// Why the link ended, once the controller has said it.
    reason: Cell<Option<Reason>>,
    /// The signal of the phone when last read, in dBm.
    rssi: Cell<Option<i8>>,
}

/// Time between two reads of the signal.
const RSSI_PERIOD: Duration = Duration::from_secs(5);

/// Keeps the last signal of the phone, for the line that tells the end of the link. While the badge
/// rests, its wake every 60 s also asks again for the slow interval that the link has left: RELAIS
/// asks Android for a fast one at each connection.
async fn signal(stack: &Host<'_>, connection: &Connection<'_, DefaultPacketPool>, link: &Link) {
    let Some(mut pace) = power::REST.receiver() else {
        return;
    };
    // Whether the last turn was already at rest: `follow_pace` asks at the start of it.
    let mut rested = false;
    loop {
        let rest = pace.try_get().unwrap_or(false);
        if rest && rested && !is_slow(INTERVAL_MS.load(Ordering::Relaxed)) {
            ask_interval(stack, connection, REST_INTERVAL_MS).await;
        }
        rested = rest;
        if let Ok(rssi) = connection.rssi(stack).await {
            link.rssi.set(Some(rssi));
        }
        power::nap(&mut pace, RSSI_PERIOD).await;
    }
}

/// Reads the events of a link that is being cut, up to its end.
async fn ended(connection: &Connected<'_, '_>) -> Reason {
    loop {
        if let GattConnectionEvent::Disconnected { reason } = connection.next().await {
            return (
                reason.into_inner(),
                reason.to_result().map_err(Error::Hci).err(),
            );
        }
    }
}

/// Serves one connection until it ends.
// As for `events`.
#[allow(clippy::large_stack_frames)]
async fn serve(
    stack: &Host<'_>,
    server: &Server<'_>,
    connection: &Connected<'_, '_>,
    pace: &mut Pace,
) {
    let peer = connection.raw().peer_address();
    let bond = BOND.lock(Cell::get).map(|bond| decode_bond(&bond));
    // A private address resolves with the key of the pairing. A controller that has resolved it
    // already gives the identity with the kind 2 or 3, which compares equal to 0 or 1.
    let known = bond
        .as_ref()
        .is_some_and(|bond| bond.identity.match_address(&peer));
    // The only connection is not kept for a phone that may not pair, nor for one accepted while
    // a change or a stop was asked.
    if CHANGED.signaled() || !may_pair(bond.is_some(), known) {
        info!("BLE: connection refused, known phone: {known}");
        if !CHANGED.signaled() {
            let_fail(connection).await;
        }
        connection.raw().disconnect();
        Timer::after(DISCONNECT).await;
        return;
    }
    DROP.reset();
    CONNECTED.store(true, Ordering::Relaxed);
    CAME_UP.store(true, Ordering::Relaxed);
    let link = Link {
        code_shown: Cell::new(false),
        ready: Cell::new(false),
        sending: Cell::new(false),
        reason: Cell::new(None),
        rssi: Cell::new(None),
    };
    let start = Instant::now();
    times::mark(Mark::Connection);
    times::sample_heap();
    info!(
        "BLE: connected at {} s, known phone: {known}",
        start.as_secs()
    );
    if connection.raw().set_bondable(true).is_err() {
        warn!("BLE: the pairing mode was not set");
    }
    // The known phone encrypts again. A phone that pairs starts by itself.
    if known && connection.raw().request_security().is_err() {
        warn!("BLE: the security request failed");
    }

    let background = join3(
        async {
            tune(stack, connection.raw()).await;
            follow_pace(stack, connection.raw(), pace).await;
        },
        sender(server, connection, &link),
        signal(stack, connection.raw(), &link),
    );
    // Only the events, the limit and a drop end.
    select(
        events(server, connection, &link),
        select(select(background, overdue(&link)), dropping(&link)),
    )
    .await;
    connection.raw().disconnect();
    // The host sends it meanwhile: `close` is followed by the deep sleep.
    let reason = match link.reason.take() {
        Some(reason) => {
            Timer::after(DISCONNECT).await;
            Some(reason)
        }
        None => with_timeout(DISCONNECT, ended(connection)).await.ok(),
    };

    // After the link: frames may still arrive while it drains.
    clear_voice();
    CONNECTED.store(false, Ordering::Relaxed);
    INTERVAL_MS.store(0, Ordering::Relaxed);
    DROPPED.signal(());
    let lost = locked(Session::closed).flatten();
    if link.code_shown.get() {
        EVENTS.send(Event::Code(None)).await;
    }
    EVENTS.send(Event::Closed(lost)).await;
    // Numbers to size the stack and the internal heap from.
    info!(
        "BLE: disconnected after {} s, reason {:?} {:?}, last RSSI {:?} dBm, {} bytes of stack and {} bytes of internal heap free",
        start.elapsed().as_secs(),
        reason.as_ref().map(|(code, _)| code),
        reason.as_ref().and_then(|(_, name)| name.as_ref()),
        link.rssi.get(),
        BLE_PAINT.left(),
        esp_alloc::HEAP.free_caps(esp_alloc::MemoryCapability::Internal.into())
    );
}

/// Leaves a forgotten phone, still bonded on its side, ask for the encryption: the stack has no
/// key for it, and it learns from that failure that it is forgotten. Cut at once, it would take
/// the end for a normal one and come back for ever. Nothing it asks is shown nor accepted.
async fn let_fail(connection: &Connected<'_, '_>) {
    if connection.raw().set_bondable(false).is_err() {
        warn!("BLE: the pairing mode was not set");
    }
    let gone = async {
        loop {
            match connection.next().await {
                GattConnectionEvent::Disconnected { .. } => break,
                GattConnectionEvent::PassKeyDisplay(_)
                | GattConnectionEvent::PassKeyConfirm(_)
                | GattConnectionEvent::PassKeyInput => {
                    let _ = connection.raw().pass_key_cancel();
                }
                _ => {}
            }
        }
    };
    // A change or a stop cuts at once.
    let _ = with_timeout(REFUSED_STAY, select(gone, CHANGED.wait())).await;
}

/// Ends once the link stayed unready for too long. The end of a code starts the time again, so
/// that a slow typing does not cut the link that has just paired.
async fn overdue(link: &Link) {
    let mut start = Instant::now();
    let mut shown = false;
    loop {
        let code_shown = link.code_shown.get();
        if core::mem::replace(&mut shown, code_shown) && !code_shown {
            start = Instant::now();
        }
        if link_overdue(start.elapsed().as_millis(), link.ready.get(), code_shown) {
            break;
        }
        // A ready link stays ready: nothing left to watch, and no timer to wake the chip.
        if link.ready.get() {
            core::future::pending::<()>().await;
        }
        Timer::after_secs(1).await;
    }
    warn!("BLE: the link was not set up in time");
}

/// Ends once a requested drop is done: what remains is sent, then the link is cut.
async fn dropping(link: &Link) {
    DROP.wait().await;
    let drained = async {
        while link.sending.get() || locked(|session| !session.drained()) == Some(true) {
            Timer::after_millis(10).await;
        }
        Timer::after(FLUSH).await;
    };
    // The limit holds for a link that takes nothing more.
    let _ = with_timeout(DRAIN_LIMIT, drained).await;
}

/// Sends what the session gives, for as long as the link lasts.
// As for `events`.
#[allow(clippy::large_stack_frames)]
async fn sender(server: &Server<'_>, connection: &Connected<'_, '_>, link: &Link) {
    loop {
        let Some(out) = locked(Session::next).flatten() else {
            WORK.wait().await;
            continue;
        };
        link.sending.set(true);
        let sent = match &out {
            Out::Message(fragment) => {
                server
                    .relais
                    .to_phone
                    .notify_raw(connection, fragment, false)
                    .await
            }
            Out::Voice(frame) => {
                server
                    .relais
                    .voice
                    .notify_raw(connection, frame, false)
                    .await
            }
        };
        match sent {
            Ok(()) => {
                if matches!(out, Out::Voice(_)) {
                    times::mark(Mark::Block);
                }
            }
            Err(Error::OutOfMemory) => {
                locked(|session| session.unsent(out));
                Timer::after(NOTIFY_RETRY).await;
            }
            // The link is going: its end tells the session.
            Err(_) => {
                warn!("BLE: a notification failed");
                Timer::after(NOTIFY_RETRY).await;
            }
        }
        link.sending.set(false);
    }
}

// The lint counts the futures of the link, which live in the executor's static storage.
#[allow(clippy::large_stack_frames)]
async fn events(server: &Server<'_>, connection: &Connected<'_, '_>, link: &Link) {
    // Whether the phone wrote the CCCD on this connection. The stack keeps the subscription of a
    // bonded peer from one connection to the next, before the phone listens again.
    let mut asked = false;
    let mut subscribed = false;
    loop {
        match connection.next().await {
            GattConnectionEvent::Disconnected { reason } => {
                let name = reason.to_result().map_err(Error::Hci).err();
                link.reason.set(Some((reason.into_inner(), name)));
                return;
            }
            GattConnectionEvent::ConnectionParamsUpdated { conn_interval, .. } => {
                let ms = u32::try_from(conn_interval.as_millis()).unwrap_or(u32::MAX);
                INTERVAL_MS.store(ms, Ordering::Relaxed);
            }
            // Only the phone can ask for another one.
            GattConnectionEvent::PhyUpdated { tx_phy, rx_phy } => {
                info!("BLE: PHY now {tx_phy:?} out, {rx_phy:?} in");
            }
            GattConnectionEvent::PassKeyDisplay(key) => {
                link.code_shown.set(true);
                EVENTS.send(Event::Code(Some(key.value()))).await;
            }
            // A pairing without a code to show.
            GattConnectionEvent::PassKeyConfirm(_) | GattConnectionEvent::PassKeyInput => {
                let _ = connection.raw().pass_key_cancel();
                return refuse();
            }
            GattConnectionEvent::PairingComplete {
                security_level,
                bond,
            } => {
                if security_level != SecurityLevel::EncryptedAuthenticated {
                    return refuse();
                }
                // Encrypting again with the stored pairing also ends here, without a bond.
                if let Some(bond) = bond {
                    let bond = encode_bond(&bond);
                    BOND.lock(|cell| cell.set(Some(bond)));
                    EVENTS.send(Event::Bonded(bond)).await;
                    info!("BLE: phone paired");
                } else if BOND.lock(Cell::get).is_none() {
                    // A phone that keeps no pairing would never be known again.
                    return refuse();
                }
                if link.code_shown.replace(false) {
                    EVENTS.send(Event::Code(None)).await;
                }
            }
            GattConnectionEvent::PairingFailed(_) => return refuse(),
            GattConnectionEvent::Gatt { event } => {
                asked |= matches!(&event, GattEvent::Write(write)
                    if Some(write.handle()) == server.relais.to_phone.cccd_handle);
                if let Some(event) = take_voice(server, event) {
                    answer(server, event).await;
                }
            }
            _ => {}
        }
        let authenticated =
            connection.raw().security_level() == Ok(SecurityLevel::EncryptedAuthenticated);
        if !subscribed && asked && authenticated && server.relais.to_phone.should_notify(connection)
        {
            subscribed = true;
            link.ready.set(true);
            let mtu = usize::from(connection.raw().att_mtu());
            session(|session| session.subscribed(mtu));
        }
    }
}

fn refuse() {
    warn!("BLE: pairing or encryption refused");
}

/// Takes a frame of the answer's voice, and gives back any other event. 50 frames come each
/// second: they are only copied, and a write command has no reply.
fn take_voice<'stack, 'server>(
    server: &Server<'_>,
    event: GattEvent<'stack, 'server, DefaultPacketPool>,
) -> Option<GattEvent<'stack, 'server, DefaultPacketPool>> {
    match event {
        GattEvent::Write(write) if write.handle() == server.relais.speaker.handle => {
            let now_ms = Instant::now().as_millis();
            write.with_data(|_, frame| {
                PLAYBACK.lock(|cell| cell.borrow_mut().push(frame, now_ms));
            });
            VOICE.signal(());
            // Dropping the reply sends what a write request would want.
            if write.accept_unprocessed().is_err() {
                warn!("BLE: GATT reply failed");
            }
            None
        }
        event => Some(event),
    }
}

async fn answer(server: &Server<'_>, event: GattEvent<'_, '_, DefaultPacketPool>) {
    if let GattEvent::Write(write) = &event
        && write.handle() == server.relais.to_badge.handle
        && let Some(message) = write.with_data(|_, data| {
            locked(|session| {
                session
                    .received(data)
                    .map(|text| Event::Text(session.number(), text))
            })
            .flatten()
        })
    {
        // Before the reply, so that the phone waits for the screen.
        EVENTS.send(message).await;
    }
    match event.accept() {
        Ok(reply) => reply.send().await,
        Err(_) => warn!("BLE: GATT reply failed"),
    }
}
