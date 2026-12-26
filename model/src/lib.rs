//! Logic of the board that needs no hardware. The firmware and the web simulator share it.

#![no_std]
#![deny(clippy::mem_forget, clippy::large_stack_frames)]

extern crate alloc;

#[cfg(any(test, feature = "std"))]
#[macro_use]
extern crate std;

pub mod adpcm;
pub mod badge;
pub mod ble_logic;
pub mod button;
pub mod clock;
pub mod credentials;
pub mod digits;
pub mod net_state;
pub mod networks;
pub mod ota_logic;
pub mod persist_logic;
pub mod power_logic;
pub mod release;
pub mod rules;
pub mod tone;
pub mod touch;
