//! The smallest free space that a stack has ever had: its free part is painted, then the paint
//! that no frame has covered is counted.

use core::sync::atomic::{AtomicUsize, Ordering};

/// Fills the part of the stack that no frame has reached yet.
const PAINT: u32 = 0x5AFE_57AC;
/// Bytes left alone at the bottom of a stack, where `esp-hal` and `esp-rtos` keep their guard.
const GUARD_SKIP: usize = 128;
/// Bytes left alone below the frame that paints.
const PAINT_MARGIN: usize = 256;

/// One painted stack: its lowest painted address, or 0.
pub struct Painted(AtomicUsize);

impl Painted {
    pub const fn new() -> Painted {
        Painted(AtomicUsize::new(0))
    }

    /// Paints what the running thread has not used yet, before anything deep.
    ///
    /// # Safety
    ///
    /// `bottom` is the lowest address of the stack that this call runs on.
    // Its frame is the limit of what it paints: inlined, that would be the frame of its caller.
    #[inline(never)]
    pub unsafe fn paint(&self, bottom: usize) {
        let bottom = bottom + GUARD_SKIP;
        self.0.store(bottom, Ordering::Relaxed);
        let frame = 0u32;
        let top = core::ptr::from_ref(core::hint::black_box(&frame)).addr() - PAINT_MARGIN;
        for address in (bottom..top).step_by(4) {
            // SAFETY: the address is in the stack of this thread, below every frame in use.
            unsafe {
                core::ptr::with_exposed_provenance_mut::<u32>(address).write_volatile(PAINT);
            };
        }
    }

    /// The smallest free space ever, at least. 0 before `paint`.
    pub fn left(&self) -> usize {
        let bottom = self.0.load(Ordering::Relaxed);
        if bottom == 0 {
            return 0;
        }
        let painted = |address: &usize| {
            // SAFETY: the word is in the stack that `paint` has painted.
            unsafe { core::ptr::with_exposed_provenance::<u32>(*address).read_volatile() == PAINT }
        };
        4 * (bottom..).step_by(4).take_while(painted).count()
    }
}

/// The stack of the main thread, where the screen runs.
pub static MAIN: Painted = Painted::new();

/// Paints the main stack. To call from the main thread.
pub fn paint_main() {
    unsafe extern "C" {
        static _stack_end_cpu0: u32;
    }
    // SAFETY: the symbol of the linker script is the bottom of the main stack.
    unsafe { MAIN.paint((&raw const _stack_end_cpu0).expose_provenance()) };
}
