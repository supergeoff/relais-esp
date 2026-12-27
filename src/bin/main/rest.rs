//! A bonded badge that sleeps stays reachable in automatic light sleep: its panel is off, its
//! codecs are parked, the link is slow, and the screen loop waits for an event instead of turning
//! at each tick. When to rest is `board_model::badge::rest`'s business.

use embassy_futures::select::{select, select3, select4};
use embassy_time::{Duration, Instant, Timer};
use esp_hal::rtc_cntl::WakeLock;
use esp_hal_co5300::Co5300;
use log::error;

use crate::{BUTTON_EVENTS, TOUCH_EVENTS, audio, ble, ota, power};

/// Longest stop of the Bluetooth before the deep sleep, after which the board restarts: another
/// firmware was seen to hang there.
const STOP_LIMIT: Duration = Duration::from_secs(5);
/// Longer than the advertising interval of the rest, so the controller has woken at least once.
const CONTROLLER_WAKE: Duration = Duration::from_millis(1_100);
/// Time for the Bluetooth thread to stop advertising.
const ADVERTISING_STOP: Duration = Duration::from_millis(200);
/// Longest wait without a deadline. The gauge ends it sooner.
const IDLE: Duration = Duration::from_secs(3_600);

/// Switches the panel off, slows the link once the phone has what was said, then lets the chip
/// sleep.
pub async fn enter(display: &mut Co5300<'_>) {
    audio::silence().await;
    if let Err(err) = display.display_off() {
        error!("CO5300: display off failed: {err:?}");
    }
    if let Err(err) = display.sleep_in() {
        error!("CO5300: sleep in failed: {err:?}");
    }
    power::codecs(true).await;
    // A button, a touch or the phone does not wait for it.
    let input = select3(
        BUTTON_EVENTS.ready_to_receive(),
        TOUCH_EVENTS.ready_to_receive(),
        ble::EVENTS.ready_to_receive(),
    );
    select(ble::flush(), input).await;
    power::REST.sender().send(true);
    WakeLock::release();
}

/// Ends the rest, except for the panel. The radio is asked to be fast without waiting for it.
pub async fn resume() {
    WakeLock::acquire();
    power::REST.sender().send(false);
    power::codecs(false).await;
}

/// Wakes the panel, still off, so that a frame can be sent to it.
pub fn sleep_out(display: &mut Co5300<'_>) {
    if let Err(err) = display.sleep_out() {
        error!("CO5300: sleep out failed: {err:?}");
    }
}

pub fn display_on(display: &mut Co5300<'_>) {
    if let Err(err) = display.display_on() {
        error!("CO5300: display on failed: {err:?}");
    }
}

/// Waits for a button, a touch, the phone, a reading of the gauge or `deadline_ms`. It takes
/// nothing from the queues: the screen loop reads them next.
pub async fn wait(deadline_ms: Option<u64>) {
    let deadline = deadline_ms.map_or(Instant::now() + IDLE, Instant::from_millis);
    select4(
        BUTTON_EVENTS.ready_to_receive(),
        TOUCH_EVENTS.ready_to_receive(),
        ble::EVENTS.ready_to_receive(),
        select(power::SAMPLED.wait(), Timer::at(deadline)),
    )
    .await;
}

/// Stops the Bluetooth ahead of the deep sleep, under the hardware watchdog. The wake lock is
/// held for good from here.
pub async fn leave_for_deep_sleep(resting: bool) {
    ota::guard_sleep(STOP_LIMIT);
    if resting {
        WakeLock::acquire();
        Timer::after(CONTROLLER_WAKE).await;
    }
    ble::close().await;
    Timer::after(ADVERTISING_STOP).await;
    ota::disarm_watchdog();
}
