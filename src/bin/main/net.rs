//! The control task: it owns the flash store, writes the records, and runs the Wi-Fi radio.
//!
//! The radio is created when a network page opens (`on`), or at boot when the image waits for its
//! self-test, which needs the network time. It is dropped when the pages are left (`off`), or once
//! the self-test has its verdict. Without it the task still writes what the badge keeps and erases
//! the phone. The tasks run in the main executor (priority 0), next to
//! Slint. The screen reads `status` and `take_scan` without waiting, and sends `request`. The
//! transitions live in `net_state.rs`.
//!
//! The Bluetooth controller must exist before the Wi-Fi controller.

pub use board_model::badge::network::{Command, Work};
use board_model::net_state as state;
use board_model::rules::{command_accepted, judged_status, update_offered, work_of};

use alloc::{boxed::Box, vec::Vec};
use core::{
    cell::{Cell, RefCell},
    convert::Infallible,
    sync::atomic::{AtomicBool, Ordering},
};

use embassy_executor::Spawner;
use embassy_futures::select::{Either, Either3, Either4, select, select3, select4};
use embassy_net::{Config as NetConfig, DhcpConfig, Runner, Stack, StackResources};
use embassy_sync::{
    blocking_mutex::{Mutex, raw::CriticalSectionRawMutex},
    channel::Channel,
    signal::Signal,
};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_hal::{peripherals::WIFI, rng::Trng};
use esp_radio::wifi::{
    AuthenticationMethod, AuthenticationMethodConfig, Config as RadioConfig, ConnectionError,
    ControllerConfig, DisconnectReason, Interface, Password, PowerSaveMode, Ssid, WifiController,
    scan::{AccessPointInfo, ScanConfig},
    sta::StationConfig,
};
use log::{debug, error, info, warn};
use static_cell::StaticCell;

use state::{Effect, Event, Kind, Phase};
pub use state::{Failure, Status};

use board_model::badge::memory::Memory;

use crate::credentials::Credentials;
use crate::https_time;
use crate::networks::{Auth, MAX_NETWORKS, Network, rank};
use crate::ota::{self, SCREEN_READY, TOUCH_READY};
use crate::ota_logic::{self, BootReport, CHECK_RETRY_SECS, VERIFY_SECS};
use crate::release::{Release, Version};
use crate::store::Store;

/// Longest wait for the association, and for the DHCP address after it.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const DHCP_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest wait for the whole time request.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest wait for a scan or a disconnect. Their completion event can be lost, so each call
/// carries its own limit.
const RADIO_CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// Sockets of the network stack: DHCP, DNS and the TCP connection of the time request.
const SOCKETS: usize = 3;

/// Result of the last scan: the networks by signal, and how many are valid.
#[derive(Clone, Copy)]
struct ScanResult {
    networks: [Option<Network>; MAX_NETWORKS],
    count: usize,
}

/// Status line for the screen. It starts as `Unconfigured`, since no radio runs at boot.
static STATUS: Mutex<CriticalSectionRawMutex, Cell<Status>> =
    Mutex::new(Cell::new(Status::Unconfigured));
/// True from the moment a command is accepted until the control task has finished it.
static BUSY: Mutex<CriticalSectionRawMutex, Cell<bool>> = Mutex::new(Cell::new(false));
/// The work of the accepted command, or of the automatic update check. It is set and cleared
/// together with `BUSY`, inside the same lock.
static WORK: Mutex<CriticalSectionRawMutex, Cell<Option<Work>>> = Mutex::new(Cell::new(None));
/// Longest wait for the saves before a sleep.
const SLEEP_SAVE_TIMEOUT: Duration = Duration::from_secs(15);
/// Asks the control task to stop and write the pending saves.
static SLEEP: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Raised by the control task once the saves are written.
static SLEEP_DONE: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Set once the control task runs. Before that, `request` refuses every command.
static RUNNING: AtomicBool = AtomicBool::new(false);
static COMMANDS: Channel<CriticalSectionRawMutex, Command, 1> = Channel::new();
static SCAN: Mutex<CriticalSectionRawMutex, Cell<Option<ScanResult>>> = Mutex::new(Cell::new(None));
/// The network kept in flash, without its password, for the screen.
static SAVED: Mutex<CriticalSectionRawMutex, Cell<Option<Network>>> = Mutex::new(Cell::new(None));
/// No take, call nor sound, as the screen loop last saw it: a flash write stops the processor.
static QUIET: AtomicBool = AtomicBool::new(false);
/// How often a held self-test verdict looks at `QUIET` again.
const HELD_POLL: Duration = Duration::from_secs(1);
/// How often a waiting write looks at `QUIET` again.
const QUIET_POLL: Duration = Duration::from_millis(100);
/// Whether a network page is open, as `on` and `off` last said.
static WANTED: AtomicBool = AtomicBool::new(false);
/// Raised when `WANTED` changed.
static WISH: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Raised by `cancel`.
static CANCEL: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// A join of the saved network runs, which a typed one may replace.
static AUTO_JOIN: AtomicBool = AtomicBool::new(false);
/// Version of the newest release, when it is newer than the running firmware.
static AVAILABLE: Mutex<CriticalSectionRawMutex, Cell<Option<Version>>> =
    Mutex::new(Cell::new(None));
static RESOURCES: StaticCell<StackResources<SOCKETS>> = StaticCell::new();
/// What the control task has to write to the flash.
static PENDING: Mutex<CriticalSectionRawMutex, RefCell<Pending>> =
    Mutex::new(RefCell::new(Pending {
        erase: false,
        keep: None,
    }));
/// Raised when `PENDING` changed.
static RECORDS: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// A record came since the last write. A failed write does not raise it again.
static DUE: AtomicBool = AtomicBool::new(false);

/// The writes that wait. An erase goes before a record kept after it.
#[derive(Default)]
struct Pending {
    erase: bool,
    keep: Option<Memory>,
}

/// Gives the control task what the badge keeps, to write it. Only the latest record waits.
pub fn keep(memory: Memory) {
    PENDING.lock(|pending| pending.borrow_mut().keep = Some(memory));
    DUE.store(true, Ordering::Relaxed);
    RECORDS.signal(());
}

/// Asks the control task to erase everything about the phone.
pub fn erase_phone() {
    PENDING.lock(|pending| {
        *pending.borrow_mut() = Pending {
            erase: true,
            keep: None,
        };
    });
    DUE.store(true, Ordering::Relaxed);
    RECORDS.signal(());
}

/// Writes what waits. A failed write stays pending, without raising `RECORDS`: it is tried again
/// with the next record, or before a sleep or an update.
async fn write_pending(store: &mut Store) {
    DUE.store(false, Ordering::Relaxed);
    let mut pending = PENDING.lock(|pending| pending.take());
    if pending.erase {
        if store.erase_phone().await {
            pending.erase = false;
        } else {
            warn!("Store: the phone is not fully erased");
        }
    }
    // A record kept after an erase waits for it: a later erase would drop it.
    if !pending.erase
        && let Some(memory) = &pending.keep
    {
        if store.save_memory(memory).await {
            pending.keep = None;
        } else {
            warn!("Store: the badge memory is not saved");
        }
    }
    PENDING.lock(|cell| {
        let mut newer = cell.borrow_mut();
        // A newer erase replaces all that failed here, and a newer record the older one.
        if !newer.erase {
            newer.erase = pending.erase;
            newer.keep = newer.keep.take().or(pending.keep);
        }
    });
}

/// Asks the control task to run `command`. Returns `false` and changes nothing when a command is
/// already queued or running, when an attempt is in progress, when the radio is not running, when
/// the network's security mode cannot be joined, or when an update command runs before the network
/// time is known.
pub fn request(command: Command) -> bool {
    let work = work_of(&command);
    if matches!(command, Command::Connect(..)) {
        CANCEL.reset();
    }
    let status = judged_status(status(), AUTO_JOIN.load(Ordering::Relaxed), &command);
    let accepted = BUSY.lock(|busy| {
        if !command_accepted(
            RUNNING.load(Ordering::Relaxed),
            busy.get(),
            status,
            &command,
        ) {
            return false;
        }
        busy.set(true);
        WORK.lock(|cell| cell.set(work));
        true
    });
    if !accepted {
        return false;
    }
    if COMMANDS.try_send(command).is_ok() {
        return true;
    }
    end_busy();
    false
}

/// Clears `BUSY` and the work with it.
fn end_busy() {
    BUSY.lock(|busy| {
        busy.set(false);
        WORK.lock(|cell| cell.set(None));
    });
}

/// The network work in progress or queued, if any.
pub fn work() -> Option<Work> {
    read_cell(&WORK)
}

/// Asks the control task to write the pending saves, and waits for it, 15 s at most. It returns at
/// once when the control task does not run. The task stops serving after this.
pub async fn prepare_sleep() {
    if !RUNNING.load(Ordering::Relaxed) {
        return;
    }
    SLEEP.signal(());
    if with_timeout(SLEEP_SAVE_TIMEOUT, SLEEP_DONE.wait())
        .await
        .is_err()
    {
        warn!("Sleep: the saves did not finish in 15 s");
    }
}

/// Said by the screen loop at each turn, before the effects that open the microphone.
pub fn set_quiet(quiet: bool) {
    QUIET.store(quiet, Ordering::Relaxed);
}

async fn wait_quiet() {
    while !QUIET.load(Ordering::Relaxed) {
        Timer::after(QUIET_POLL).await;
    }
}

/// Waits until a record is due and the flash may be written, outside a take and a call. It loses
/// nothing when dropped, so that the commands and the timers go on meanwhile.
async fn records_due() {
    while !DUE.load(Ordering::Relaxed) {
        RECORDS.wait().await;
    }
    wait_quiet().await;
}

/// Starts the radio, which then joins the saved network. Nothing happens when it already runs.
pub fn on() {
    WANTED.store(true, Ordering::Relaxed);
    WISH.signal(());
}

/// Stops the join and the retries, and drops the radio. An install goes on to its end, and a
/// self-test keeps the radio until its verdict.
pub fn off() {
    WANTED.store(false, Ordering::Relaxed);
    WISH.signal(());
}

/// Stops the typed join that runs.
pub fn cancel() {
    CANCEL.signal(());
}

/// The network kept in flash, read without waiting.
pub fn saved() -> Option<Network> {
    read_cell(&SAVED)
}

fn publish_saved(credentials: Option<&Credentials>) {
    let network = credentials.and_then(|c| Network::new(c.ssid(), 0, auth_of_saved(c)));
    SAVED.lock(|cell| cell.set(network));
}

/// Copy of the value held by a critical-section cell, read without waiting.
fn read_cell<T: Copy>(cell: &Mutex<CriticalSectionRawMutex, Cell<T>>) -> T {
    cell.lock(|cell| cell.get())
}

/// Status line for the screen, read without waiting.
pub fn status() -> Status {
    read_cell(&STATUS)
}

/// Version of the newest release, when it is newer than the running firmware. Read without waiting.
pub fn available() -> Option<Version> {
    read_cell(&AVAILABLE)
}

/// Returns the last scan once, with its networks in `out` and their count. `None` when no new scan
/// finished since the last call.
pub fn take_scan(out: &mut [Network; MAX_NETWORKS]) -> Option<usize> {
    let result = SCAN.lock(|cell| cell.replace(None))?;
    for (slot, entry) in out
        .iter_mut()
        .zip(result.networks.iter())
        .take(result.count)
    {
        if let Some(network) = entry {
            *slot = *network;
        }
    }
    Some(result.count)
}

/// Starts the control task, which takes over the flash store, in `spawner`, the main executor.
pub fn start(spawner: Spawner, wifi: WIFI<'static>, store: &'static mut Store) {
    match control_task(spawner, wifi, store) {
        Ok(token) => spawner.spawn(token),
        Err(err) => error!("Wi-Fi: control task allocation failed: {err}"),
    }
}

/// Creates the Wi-Fi controller and the random source that its radio feeds. A failure is logged
/// and gives `None`: the badge keeps running.
fn create_radio<'d>(wifi: WIFI<'d>) -> Option<(WifiController<'d>, Trng)> {
    // The controller starts the radio. The random source is only usable after that.
    let mut controller = match WifiController::new(wifi, ControllerConfig::default()) {
        Ok(controller) => controller,
        Err(err) => {
            error!("Wi-Fi: controller unavailable: {err:?}");
            return None;
        }
    };
    // Minimum power save, as in the esp-hal coex example, which shares the radio with BLE. A
    // refusal is only logged: the Wi-Fi runs without power save.
    if let Err(err) = controller.set_power_saving(PowerSaveMode::Minimum) {
        warn!("Wi-Fi: power save mode not set: {err:?}");
    }
    match Trng::try_new() {
        Ok(trng) => Some((controller, trng)),
        Err(err) => {
            error!("Wi-Fi: random source unavailable: {err:?}");
            None
        }
    }
}

/// Creates the network stack and spawns the task that runs it. Both stay for the whole boot: with
/// no controller the link is down.
fn create_stack(spawner: Spawner, seed: u64) -> Option<Stack<'static>> {
    let Some(interface) = Interface::try_station() else {
        error!("Wi-Fi: station interface already taken");
        return None;
    };
    let Some(resources) = RESOURCES.try_init(StackResources::new()) else {
        error!("Wi-Fi: network resources already taken");
        return None;
    };
    let (stack, runner) = embassy_net::new(
        interface,
        NetConfig::dhcpv4(DhcpConfig::default()),
        resources,
        seed,
    );
    match network_task(runner) {
        Ok(token) => spawner.spawn(token),
        Err(err) => {
            error!("Wi-Fi: network task allocation failed: {err}");
            return None;
        }
    }
    Some(stack)
}

fn set_status(status: Status) {
    STATUS.lock(|cell| cell.set(status));
}

#[embassy_executor::task]
async fn network_task(mut runner: Runner<'static, Interface>) {
    runner.run().await
}

#[embassy_executor::task]
async fn control_task(spawner: Spawner, wifi: WIFI<'static>, store: &'static mut Store) {
    RUNNING.store(true, Ordering::Relaxed);
    // The self-test deadline of an update is armed first, before any flash work of this boot. An
    // image that waits for its self-test gets its deadline here: `VERIFY_SECS` after the boot,
    // since the embassy clock starts at the boot.
    let verify_by = (ota::read_boot(store) == BootReport::PendingVerify)
        .then(|| Instant::from_secs(VERIFY_SECS));
    // The screen shows the saved network while the radio is off.
    publish_saved(store.load().await.as_ref());
    // The sleep branch is polled first. When it wins, `serve` is dropped with whatever it waits
    // for: a Wi-Fi join, a scan or a request, which have their own timeouts anyway. The flash calls
    // never wait, so none is cut.
    let Either::First(()) =
        select(SLEEP.wait(), serve(spawner, wifi, &mut *store, verify_by)).await;
    write_pending(store).await;
    SLEEP_DONE.signal(());
    core::future::pending::<()>().await;
}

/// What stays from one radio session to the next.
#[derive(Default)]
struct Kept {
    heap_logged: bool,
    /// Deadline of the self-test, in the embassy clock that counts from the boot. Set only when the
    /// bootloader left this image waiting for it.
    verify_by: Option<Instant>,
    /// When a verdict that waits for the end of a take or a call is looked at again.
    held: Option<Instant>,
    /// The self-test verdict was `Valid` once; a failed confirmation is retried without judging again.
    passed: bool,
    /// When the next automatic update check may run, in seconds since the boot. `None` means that
    /// none has run yet, `u64::MAX` that one succeeded and is never repeated, and any other value
    /// is the retry instant after a failed check.
    check_at: Option<u64>,
    /// The newest release, when it is newer than the running firmware.
    available: Option<Release>,
}

/// Writes the records until a page or a command asks for the radio, then serves it until it is no
/// longer wanted.
async fn serve(
    spawner: Spawner,
    mut wifi: WIFI<'static>,
    store: &mut Store,
    verify_by: Option<Instant>,
) -> Infallible {
    let mut kept = Kept {
        verify_by,
        ..Kept::default()
    };
    // Made at the first session.
    let mut stack = None;
    loop {
        // The self-test needs the network time, with or without a page.
        let first = if kept.verify_by.is_some() {
            COMMANDS.try_receive().ok()
        } else {
            wait_for_wish(store).await
        };
        let radio = create_radio(wifi.reborrow()).and_then(|(controller, trng)| {
            if stack.is_none() {
                let seed = (u64::from(trng.random()) << 32) | u64::from(trng.random());
                stack = create_stack(spawner, seed);
            }
            // Unpacked before the tuple, so that a failure drops `trng` before `controller`.
            let stack = stack?;
            Some((controller, trng, stack))
        });
        let Some((controller, trng, stack)) = radio else {
            set_status(Status::Failed(Failure::Radio));
            // An empty result ends the search on the list, which then shows the failure.
            publish_scan(&[]);
            if first.is_some() {
                end_busy();
            }
            // The next wish tries again. The self-test cannot pass without a radio: its watchdog
            // then restarts the board.
            kept.verify_by = None;
            continue;
        };
        let mut control = Control {
            controller,
            stack,
            store: &mut *store,
            trng,
            phase: Phase::Unconfigured,
            link: false,
            deadline: None,
            pending: None,
            saved: None,
            stopping: false,
            replaced: false,
            kept,
        };
        control.run(first).await;
        kept = control.close().await;
    }
}

/// Writes the records as they come, until a command or an opened page asks for the radio.
async fn wait_for_wish(store: &mut Store) -> Option<Command> {
    loop {
        match select3(records_due(), COMMANDS.receive(), WISH.wait()).await {
            Either3::First(()) => write_pending(store).await,
            Either3::Second(command) => {
                // `WANTED` keeps the level: a stale wish would join a network the scan did not see.
                WISH.reset();
                return Some(command);
            }
            // The command asked with the page goes first, so that the join does not run before it.
            Either3::Third(()) if WANTED.load(Ordering::Relaxed) => {
                return COMMANDS.try_receive().ok();
            }
            Either3::Third(()) => {}
        }
    }
}

/// What wakes the control task while it waits.
enum Trigger {
    Command(Command),
    LinkLost,
    Timer,
    /// Records to write.
    Records,
    /// A network page opened or was left.
    Wish,
}

/// Why a join was stopped before its end.
enum Stop {
    Cancel,
    Off,
    Replace(Credentials, Auth),
}

/// One radio session. Only the control task touches the radio, the flash and the time.
struct Control<'a, 'd> {
    /// Declared before the controller: it is dropped first, as the controller drop panics while it lives.
    trng: Trng,
    controller: WifiController<'d>,
    stack: Stack<'static>,
    store: &'a mut Store,
    phase: Phase,
    /// The radio is associated. Set by `join`, cleared when the link drops.
    link: bool,
    /// When the next timer event is due. Cleared each time the phase changes.
    deadline: Option<Instant>,
    /// Typed credentials: joined first, then written to the flash once the link has an address.
    pending: Option<(Credentials, Auth)>,
    /// The saved record, kept in RAM so that a retry needs no flash read.
    saved: Option<Credentials>,
    /// A join was stopped because the pages were left: the session ends.
    stopping: bool,
    /// A typed command took the place of the automatic join, and holds `BUSY` until it is done.
    replaced: bool,
    kept: Kept,
}

impl Control<'_, '_> {
    /// Boot dispatch and the command that asked for the radio, then the loop of commands, link
    /// events, timers and records.
    async fn run(&mut self, first: Option<Command>) {
        self.saved = self.store.load().await;
        let saved = self.saved.is_some();
        info!(
            "Wi-Fi: saved network {}",
            if saved { "found" } else { "absent" }
        );
        match first {
            // The list comes first, so that it does not wait for an absent saved network: that
            // one is joined only when the scan has seen it.
            Some(Command::Scan) => {
                self.command(Command::Scan).await;
                end_busy();
                let seen = self.saved_in_scan();
                self.dispatch(Event::Boot { saved: seen }).await;
            }
            // A typed network takes the place of the automatic join.
            Some(command) => self.serve_command(command).await,
            None => self.dispatch(Event::Boot { saved }).await,
        }
        loop {
            // Before each wait, and so also after the boot dispatch, which reaches `Ready` on its
            // own: waiting first would delay the first update check until the next trigger.
            // No check starts once no page wants the radio.
            if self.after_dispatch() && WANTED.load(Ordering::Relaxed) {
                self.auto_check().await;
            }
            if self.stopping || (!WANTED.load(Ordering::Relaxed) && self.kept.verify_by.is_none()) {
                return;
            }
            match self.wait().await {
                Trigger::Command(command) => self.serve_command(command).await,
                Trigger::LinkLost => {
                    self.link = false;
                    self.dispatch(Event::Lost).await;
                }
                Trigger::Timer => {
                    if self.timer_due() {
                        self.deadline = None;
                        self.dispatch(Event::Timer).await;
                    }
                }
                Trigger::Records => write_pending(self.store).await,
                // The saved network that the first scan did not see.
                Trigger::Wish => {
                    if WANTED.load(Ordering::Relaxed)
                        && self.phase.joins_on_request()
                        && self.saved.is_some()
                    {
                        self.dispatch(Event::Boot { saved: true }).await;
                    }
                }
            }
        }
    }

    /// Closes the connection, then the radio. The controller drop stops the driver and gives its
    /// memory back.
    async fn close(mut self) -> Kept {
        self.drop_link().await;
        let Control {
            controller,
            trng,
            kept,
            ..
        } = self;
        // The radio feeds the random source, which must go first.
        drop(trng);
        drop(controller);
        AUTO_JOIN.store(false, Ordering::Relaxed);
        SCAN.lock(|cell| cell.set(None));
        set_status(Status::Unconfigured);
        info!("Wi-Fi: off, {}", esp_alloc::HEAP.stats());
        kept
    }

    /// Whether the last scan, not yet taken by the screen, holds the saved network.
    fn saved_in_scan(&self) -> bool {
        let Some(saved) = &self.saved else {
            return false;
        };
        SCAN.lock(|cell| {
            cell.get().is_some_and(|result| {
                let mut found = result.networks.iter().flatten();
                found.any(|network| network.ssid() == saved.ssid())
            })
        })
    }

    /// True when the phase timer has run out.
    fn timer_due(&self) -> bool {
        self.deadline.is_some_and(|at| at <= Instant::now())
    }

    /// Waits for a command, a link drop or the timer, whichever comes first.
    async fn wait(&self) -> Trigger {
        let link = self.link;
        let controller = &self.controller;
        let wake = self.wake_at();
        let lost = async {
            if link {
                let _ = controller.wait_for_disconnect_async().await;
            } else {
                core::future::pending::<()>().await;
            }
        };
        let timer = async {
            match wake {
                Some(at) => Timer::at(at).await,
                None => core::future::pending::<()>().await,
            }
        };
        let asked = select(records_due(), WISH.wait());
        match select4(COMMANDS.receive(), lost, timer, asked).await {
            Either4::First(command) => Trigger::Command(command),
            Either4::Second(()) => Trigger::LinkLost,
            Either4::Third(()) => Trigger::Timer,
            Either4::Fourth(Either::First(())) => Trigger::Records,
            Either4::Fourth(Either::Second(())) => Trigger::Wish,
        }
    }

    /// When the control task wakes up next without a command: the phase timer, the self-test
    /// deadline, or the retry of a failed update check. The decision is `ota_logic::wake_at`, which
    /// works on microseconds since the boot.
    fn wake_at(&self) -> Option<Instant> {
        // The embassy clock ticks at 1 MHz (esp-rtos sets `tick-hz-1_000_000`), so a second is
        // exactly 1_000_000 microseconds of this clock. `u64::MAX` marks a check that never
        // repeats: it wakes nothing, so it is left out.
        let check_at = self
            .kept
            .check_at
            .filter(|&secs| secs != u64::MAX)
            .map(|secs| secs.saturating_mul(1_000_000));
        ota_logic::wake_at(
            Instant::now().as_micros(),
            self.deadline.map(|at| at.as_micros()),
            self.kept.verify_by.map(|at| at.as_micros()),
            check_at,
        )
        .map(Instant::from_micros)
        .into_iter()
        .chain(self.kept.held)
        .min()
    }

    /// Runs an accepted command, then frees the place of the next one. A join of the saved network
    /// frees it first, as the automatic one does, so that a typed network can take its place.
    async fn serve_command(&mut self, command: Command) {
        if matches!(command, Command::Rejoin) {
            end_busy();
            self.command(command).await;
        } else {
            self.command(command).await;
            end_busy();
        }
    }

    async fn command(&mut self, command: Command) {
        match command {
            Command::Scan => self.dispatch(Event::Command(Kind::Scan)).await,
            Command::Rejoin => {
                self.dispatch(self.phase.rejoin_event(self.saved.is_some()))
                    .await
            }
            Command::Forget => self.dispatch(Event::Command(Kind::Forget)).await,
            Command::Connect(credentials, auth) => {
                self.pending = Some((credentials, auth));
                self.dispatch(Event::Command(Kind::Connect)).await;
            }
            Command::CheckUpdate => {
                self.check_update().await;
            }
            Command::Install => self.install().await,
        }
    }

    /// Runs after the boot dispatch and after each wake-up. While the self-test waits, it applies
    /// the verdict: `Valid` keeps the image, and `Invalid` restarts the board so that the
    /// bootloader selects the previous one. The deadline is cleared only once `Valid` is written,
    /// so a failed write is retried at the next wake-up. `passed` remembers that the verdict was
    /// `Valid`, so that such a retry is written as `Valid` without judging the checks again. Returns
    /// true when an automatic update check is due: the network time is known and `check_at` has
    /// been reached. The caller runs that check, and `auto_check` then sets `check_at`.
    fn after_dispatch(&mut self) -> bool {
        let step = ota_logic::self_test_step(
            self.kept.verify_by.is_some(),
            self.kept.passed,
            SCREEN_READY.load(Ordering::Relaxed),
            TOUCH_READY.load(Ordering::Relaxed),
            self.phase == Phase::Ready,
            Instant::now().as_secs(),
            self.kept.check_at,
        );
        self.kept.held = None;
        if let Some(valid) = step.confirm {
            // Remember the verdict, so a retry after a wait or a failed write does not judge
            // again.
            self.kept.passed |= valid;
            // The write waits for the end of a take or a call, but not beyond the deadline.
            let now = Instant::now();
            if !QUIET.load(Ordering::Relaxed) && self.kept.verify_by.is_some_and(|at| now < at) {
                self.kept.held = Some(now + HELD_POLL);
                return false;
            }
            if ota::confirm(self.store, valid) && valid {
                self.kept.verify_by = None;
            }
        }
        step.check
    }

    /// The automatic update check of this boot. It holds `BUSY` while it runs, as a command does,
    /// so that a command is refused meanwhile. A success is never repeated during this boot, and a
    /// failure is retried after `CHECK_RETRY_SECS`.
    async fn auto_check(&mut self) {
        // A command accepted meanwhile owns `BUSY` and its work: leave both alone. The loop takes
        // that command next, and `after_dispatch` offers the check again afterwards.
        let started = BUSY.lock(|busy| {
            if busy.get() {
                return false;
            }
            busy.set(true);
            WORK.lock(|cell| cell.set(Some(Work::Update)));
            true
        });
        if !started {
            return;
        }
        let succeeded = self.check_update().await;
        end_busy();
        self.kept.check_at = Some(if succeeded {
            u64::MAX
        } else {
            Instant::now().as_secs().saturating_add(CHECK_RETRY_SECS)
        });
    }

    /// Reads the latest release. A release newer than the running firmware becomes `available`,
    /// unless the bootloader rolled it back (see `UpdateStatus::Rejected`). A failed check keeps the
    /// previous answer, and its failure is shown by the update screen. Returns whether the check succeeded.
    async fn check_update(&mut self) -> bool {
        // The update futures are large. Boxed, they stay out of the frames of the control task.
        let check = Box::pin(ota::check(self.stack, &mut self.trng));
        match check.await {
            Ok(release) => {
                let boot = ota::boot_info();
                let offered = update_offered(release.version, boot.version, boot.rejected);
                self.set_available(offered.then_some(release));
                true
            }
            Err(_) => false,
        }
    }

    /// Installs `available`. `ota::install` returns only when the update stopped, and the update
    /// screen shows why. The Wi-Fi state carries on as before.
    async fn install(&mut self) {
        let Some(release) = self.kept.available else {
            warn!("OTA: no newer release to install");
            return;
        };
        // The reset of an update must not drop a record.
        write_pending(self.store).await;
        let install = Box::pin(ota::install(
            self.stack,
            &mut self.trng,
            self.store,
            &release,
        ));
        let _ = install.await;
    }

    fn set_available(&mut self, release: Option<Release>) {
        self.kept.available = release;
        AVAILABLE.lock(|cell| cell.set(release.map(|release| release.version)));
    }

    /// Applies an event, then the effects it produces, until an effect produces no event.
    async fn dispatch(&mut self, event: Event) {
        let mut event = event;
        loop {
            let (phase, effect) = self.phase.next(event);
            self.set_phase(phase);
            let Some(effect) = effect else {
                break;
            };
            match self.run_effect(effect).await {
                Some(next) => event = next,
                None => break,
            }
        }
        // The command that replaced the automatic join is done.
        if core::mem::take(&mut self.replaced) {
            end_busy();
        }
    }

    fn set_phase(&mut self, phase: Phase) {
        if phase != self.phase {
            self.deadline = None;
        }
        self.phase = phase;
        AUTO_JOIN.store(phase.automatic_join(), Ordering::Relaxed);
        set_status(phase.status());
        debug!("Wi-Fi: phase {phase:?}");
    }

    /// Runs one effect. Returns the event that its result produces, if any.
    async fn run_effect(&mut self, effect: Effect) -> Option<Event> {
        match effect {
            Effect::Scan => {
                self.scan().await;
                None
            }
            Effect::Connect { screen } => self.join_until_stopped(screen).await,
            Effect::Save => {
                self.save().await;
                Some(Event::Saved)
            }
            Effect::Erase => {
                wait_quiet().await;
                if !self.store.forget().await {
                    warn!("Wi-Fi: the saved record stays in flash");
                }
                self.saved = None;
                publish_saved(None);
                Some(Event::Erased)
            }
            Effect::Disconnect => {
                self.drop_link().await;
                None
            }
            // No TLS request starts once the pages are left, except for the self-test.
            Effect::FetchTime
                if !WANTED.load(Ordering::Relaxed) && self.kept.verify_by.is_none() =>
            {
                self.stopping = true;
                None
            }
            Effect::FetchTime => Some(self.fetch_time().await),
            Effect::RetryIn(seconds) | Effect::RefreshIn(seconds) => {
                self.deadline = Some(Instant::now() + Duration::from_secs(u64::from(seconds)));
                None
            }
        }
    }

    /// Runs the join, and stops it when the pages are left, when « Annuler » leaves the typed one,
    /// or when a typed network takes the place of the automatic one.
    async fn join_until_stopped(&mut self, screen: bool) -> Option<Event> {
        let self_test = self.kept.verify_by.is_some();
        let stopped = async {
            loop {
                let cancel = async {
                    if screen {
                        CANCEL.wait().await;
                    } else {
                        core::future::pending::<()>().await;
                    }
                };
                let typed = async {
                    if screen {
                        core::future::pending::<()>().await;
                    }
                    loop {
                        match COMMANDS.receive().await {
                            Command::Connect(credentials, auth) => return (credentials, auth),
                            // Only a typed join is accepted here. Anything else is dropped.
                            _ => end_busy(),
                        }
                    }
                };
                match select3(cancel, typed, WISH.wait()).await {
                    Either3::First(()) => return Stop::Cancel,
                    Either3::Second((credentials, auth)) => {
                        return Stop::Replace(credentials, auth);
                    }
                    Either3::Third(()) if WANTED.load(Ordering::Relaxed) => {}
                    // The self-test needs the saved network: only the typed one stops.
                    Either3::Third(()) if !self_test => return Stop::Off,
                    Either3::Third(()) if screen => return Stop::Cancel,
                    Either3::Third(()) => {}
                }
            }
        };
        // The pages may have been left before this join started, during a scan.
        let stop = if !WANTED.load(Ordering::Relaxed) && !self_test {
            Stop::Off
        } else {
            match select(self.connect(screen), stopped).await {
                Either::First(event) => return Some(event),
                Either::Second(stop) => stop,
            }
        };
        // The dropped join may have left the radio connecting or connected.
        disconnect(&mut self.controller).await;
        self.link = false;
        match stop {
            Stop::Off => {
                self.pending = None;
                self.stopping = true;
                None
            }
            Stop::Cancel => {
                self.pending = None;
                // The automatic join that follows may be replaced in turn.
                end_busy();
                Some(Event::Cancelled)
            }
            Stop::Replace(credentials, auth) => {
                self.pending = Some((credentials, auth));
                self.replaced = true;
                Some(Event::Command(Kind::Connect))
            }
        }
    }

    async fn connect(&mut self, screen: bool) -> Event {
        let event = if screen {
            let Some((credentials, auth)) = self.pending.take() else {
                error!("Wi-Fi: no typed network to join");
                return Event::RadioFailed;
            };
            let event = join(
                &mut self.controller,
                self.stack,
                &mut self.link,
                &credentials,
                auth,
            )
            .await;
            if event == Event::IpUp {
                // Kept until `save` writes it to the flash.
                self.pending = Some((credentials, auth));
            }
            event
        } else {
            let Some(credentials) = self.saved.as_ref() else {
                error!("Wi-Fi: no saved network to join");
                return Event::RadioFailed;
            };
            join(
                &mut self.controller,
                self.stack,
                &mut self.link,
                credentials,
                auth_of_saved(credentials),
            )
            .await
        };
        if event == Event::IpUp && !self.kept.heap_logged {
            self.kept.heap_logged = true;
            info!(
                "Heap after the first connection: {}",
                esp_alloc::HEAP.stats()
            );
        }
        event
    }

    /// Writes the typed credentials, which have just got an address, and keeps them in RAM.
    async fn save(&mut self) {
        let Some((credentials, _)) = self.pending.take() else {
            return;
        };
        // The screen knows the network at once, the flash once no sound can suffer.
        publish_saved(Some(&credentials));
        wait_quiet().await;
        if !self.store.save(&credentials).await {
            warn!("Wi-Fi: the network works, but it was not saved in flash");
        }
        self.saved = Some(credentials);
    }

    async fn drop_link(&mut self) {
        if self.link {
            disconnect(&mut self.controller).await;
            self.link = false;
        }
    }

    async fn scan(&mut self) {
        let started = Instant::now();
        let config = ScanConfig::default();
        // A scan that does not return in time ends with no result, as a failed scan does.
        match with_timeout(RADIO_CALL_TIMEOUT, self.controller.scan_async(&config)).await {
            Ok(Ok(access_points)) => {
                info!(
                    "Wi-Fi: scan in {} ms, {} access points",
                    started.elapsed().as_millis(),
                    access_points.len()
                );
                publish_scan(&access_points);
            }
            Ok(Err(err)) => {
                warn!("Wi-Fi: scan failed: {err:?}");
                publish_scan(&[]);
            }
            Err(_) => {
                warn!("Wi-Fi: scan did not finish within 10 s");
                publish_scan(&[]);
            }
        }
    }

    async fn fetch_time(&mut self) -> Event {
        // The DNS query has no timeout of its own, so the whole request has one.
        let request = https_time::fetch_unix(self.stack, &mut self.trng);
        match with_timeout(REQUEST_TIMEOUT, request).await {
            Ok(Ok(unix)) => {
                https_time::set_clock(unix);
                info!("HTTPS: clock set");
                Event::TimeOk
            }
            Ok(Err(err)) => {
                warn!("HTTPS: time request failed: {err:?}");
                Event::TimeFailed
            }
            Err(_) => {
                warn!("HTTPS: no answer within 30 s");
                Event::TimeFailed
            }
        }
    }
}

/// Associates with the network and waits for its address. Returns the event that tells the
/// state machine how it went. The link flag follows the radio.
async fn join(
    controller: &mut WifiController<'_>,
    stack: Stack<'static>,
    link: &mut bool,
    credentials: &Credentials,
    auth: Auth,
) -> Event {
    let Some(station) = station_config(credentials, auth) else {
        warn!("Wi-Fi: the password does not fit {auth:?}");
        return Event::AuthFailed;
    };
    if *link {
        disconnect(controller).await;
        *link = false;
    }
    if let Err(err) = controller.set_config(&RadioConfig::Station(station)) {
        error!("Wi-Fi: configuration refused: {err:?}");
        return Event::RadioFailed;
    }
    info!("Wi-Fi: joining");
    let started = Instant::now();
    match with_timeout(CONNECT_TIMEOUT, controller.connect_async()).await {
        Err(_) => {
            warn!("Wi-Fi: no association within 30 s");
            disconnect(controller).await;
            Event::DhcpFailed
        }
        Ok(Err(ConnectionError::Failed(info))) => {
            warn!("Wi-Fi: association failed: {:?}", info.reason);
            failure_event(info.reason)
        }
        Ok(Err(err)) => {
            // `ConnectionError::WifiError`, or a variant added by a later esp-radio.
            error!("Wi-Fi: association error: {err:?}");
            Event::RadioFailed
        }
        Ok(Ok(_)) => {
            *link = true;
            info!("Wi-Fi: associated in {} ms", started.elapsed().as_millis());
            let dhcp = Instant::now();
            match with_timeout(DHCP_TIMEOUT, stack.wait_config_up()).await {
                Ok(()) => {
                    info!("Wi-Fi: DHCP address in {} ms", dhcp.elapsed().as_millis());
                    Event::IpUp
                }
                Err(_) => {
                    warn!("Wi-Fi: no DHCP address within 30 s");
                    disconnect(controller).await;
                    *link = false;
                    Event::DhcpFailed
                }
            }
        }
    }
}

/// Drops the association. A disconnect that does not return within `RADIO_CALL_TIMEOUT` is only
/// logged: the caller treats the link as dropped either way.
async fn disconnect(controller: &mut WifiController<'_>) {
    match with_timeout(RADIO_CALL_TIMEOUT, controller.disconnect_async()).await {
        Ok(Ok(_)) => {}
        Ok(Err(err)) => debug!("Wi-Fi: disconnect: {err:?}"),
        Err(_) => warn!("Wi-Fi: disconnect did not finish within 10 s"),
    }
}

/// Station configuration for a network. Open networks take an empty password, and WPA2 takes
/// 8 to 63 characters. WPA3 has no configuration in esp-radio, so it gives `None`.
fn station_config(credentials: &Credentials, auth: Auth) -> Option<StationConfig> {
    let ssid = Ssid::try_from(credentials.ssid()).ok()?;
    let password = credentials.password();
    let authentication = match auth {
        Auth::Open if password.is_empty() => AuthenticationMethodConfig::Open,
        Auth::Wpa2 | Auth::Wpa2Wpa3 if password.len() >= 8 => {
            AuthenticationMethodConfig::Wpa2Personal(Password::try_from(password).ok()?)
        }
        _ => return None,
    };
    Some(
        StationConfig::default()
            .with_ssid(ssid)
            .with_authentication(authentication),
    )
}

/// A record has no security field: an empty password means an open network, any other means WPA2.
fn auth_of_saved(credentials: &Credentials) -> Auth {
    if credentials.password().is_empty() {
        Auth::Open
    } else {
        Auth::Wpa2
    }
}

/// Wrong-password reasons give `AuthFailed`. Other reasons, such as a missing access point,
/// give `DhcpFailed`, the failure for a link that does not come up.
fn failure_event(reason: DisconnectReason) -> Event {
    match reason {
        DisconnectReason::AuthenticationFailed
        | DisconnectReason::FourWayHandshakeTimeout
        | DisconnectReason::HandshakeTimeout
        | DisconnectReason::MicFailure
        | DisconnectReason::IeIn4wayDiffers
        | DisconnectReason::_802_1xAuthenticationFailed => Event::AuthFailed,
        _ => Event::DhcpFailed,
    }
}

/// Keeps the networks of a scan, ranked and without duplicates, for `take_scan`.
fn publish_scan(access_points: &[AccessPointInfo]) {
    let mut found: Vec<Network> = access_points
        .iter()
        .filter_map(|ap| {
            Network::new(
                ap.ssid.as_bytes(),
                ap.signal_strength,
                auth_of(ap.auth_method),
            )
        })
        .collect();
    let count = rank(&mut found);
    let mut networks = [None; MAX_NETWORKS];
    for (slot, network) in networks.iter_mut().zip(&found[..count]) {
        *slot = Some(*network);
    }
    SCAN.lock(|cell| cell.set(Some(ScanResult { networks, count })));
}

/// Maps the radio's security mode to the modes the screen knows. Modes that esp-radio cannot
/// join, such as WPA3 and the enterprise modes, become `Unsupported`.
fn auth_of(method: Option<AuthenticationMethod>) -> Auth {
    match method {
        Some(AuthenticationMethod::None) => Auth::Open,
        // WPA/WPA2 mixed access points also accept WPA2, so they are joined as WPA2.
        Some(AuthenticationMethod::Wpa2Personal | AuthenticationMethod::WpaWpa2Personal) => {
            Auth::Wpa2
        }
        Some(AuthenticationMethod::Wpa2Wpa3Personal) => Auth::Wpa2Wpa3,
        Some(AuthenticationMethod::Wpa3Personal) => Auth::Wpa3,
        _ => Auth::Unsupported,
    }
}
