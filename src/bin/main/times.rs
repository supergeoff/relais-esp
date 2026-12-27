//! The times from the wake to the steps of the first take, and what is left of the internal RAM
//! and of the main stack. Numbers only. A step is marked with one atomic write, so that no path
//! that carries the voice ever logs.

use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use embassy_time::{Duration, Instant, Timer, with_deadline};
use log::info;

use crate::{power, stack};

/// A step, the first time it is reached.
#[derive(Clone, Copy)]
pub enum Mark {
    Beep,
    Microphone,
    Frame,
    Advertising,
    Connection,
    /// A block of voice given to the Bluetooth stack.
    Block,
}

const MARKS: usize = Mark::Block as usize + 1;
/// Time of each step in milliseconds since the chip started, or 0 before it.
static TIMES: [AtomicU32; MARKS] = [const { AtomicU32::new(0) }; MARKS];
/// The smallest free internal heap seen.
static HEAP_MIN: AtomicUsize = AtomicUsize::new(usize::MAX);
/// Raised by the first block.
static BLOCK: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// The line is written at this time at the latest.
const REPORT_AFTER_MS: u64 = 10_000;
/// The line is written again this long after USB appears, once a computer can listen.
const USB_SETTLE_MS: u64 = 5_000;
/// How often the USB is looked for.
const USB_LOOK_MS: u64 = 500;

pub fn mark(mark: Mark) {
    let now = u32::try_from(Instant::now().as_millis()).unwrap_or(u32::MAX);
    let first = TIMES[mark as usize]
        .compare_exchange(0, now.max(1), Ordering::Relaxed, Ordering::Relaxed)
        .is_ok();
    if first && matches!(mark, Mark::Block) {
        BLOCK.signal(());
    }
}

/// Notes the free internal heap, to keep its smallest value.
pub fn sample_heap() {
    let free = esp_alloc::HEAP.free_caps(esp_alloc::MemoryCapability::Internal.into());
    HEAP_MIN.fetch_min(free, Ordering::Relaxed);
}

/// The smallest free internal heap seen, and the smallest free main stack ever.
pub fn memory() -> (usize, usize) {
    sample_heap();
    (HEAP_MIN.load(Ordering::Relaxed), stack::MAIN.left())
}

/// Writes the line of the times: once the first block has left, or 10 s after the start, then
/// after each arrival of USB, since a wake on battery has nobody to read it.
#[embassy_executor::task]
pub async fn report(wake: u8) {
    let _ = with_deadline(Instant::from_millis(REPORT_AFTER_MS), BLOCK.wait()).await;
    write(wake);
    // A USB that is there already counts as an arrival.
    let mut was_usb = false;
    let Some(mut pace) = power::REST.receiver() else {
        return;
    };
    loop {
        let usb = power::sample().is_some_and(|(_, usb)| usb);
        if usb && !was_usb {
            Timer::after_millis(USB_SETTLE_MS).await;
            write(wake);
        }
        was_usb = usb;
        power::nap(&mut pace, Duration::from_millis(USB_LOOK_MS)).await;
    }
}

/// One line, numbers only. `wake` is 1 for PWR, 2 for touch, 3 for BOOT, 0 otherwise; a time of
/// -1 was not reached.
fn write(wake: u8) {
    let [beep, microphone, frame, advertising, connection, block] =
        core::array::from_fn(|i| match TIMES[i].load(Ordering::Relaxed) {
            0 => -1,
            time => i64::from(time),
        });
    let (heap, stack) = memory();
    info!(
        "Times: wake={wake} beep={beep} mic={microphone} frame={frame} adv={advertising} \
         link={connection} block={block} heap_min={heap} stack_left={stack}"
    );
}
