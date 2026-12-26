//! The screens on a canvas. The page uses the board's own renderer, Slint's software renderer in
//! RGB565 with the embedded fonts, so that the pixels match the firmware's. This file holds the
//! platform, the window and the image.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use slint::{
    PlatformError,
    platform::{
        Platform, WindowAdapter,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType, Rgb565Pixel},
    },
};

/// Side of the round screen, in pixels.
pub const SIZE: usize = 466;

thread_local! {
    /// Time of the page, for Slint's animations.
    pub(crate) static CLOCK_MS: Cell<u64> = const { Cell::new(0) };
    /// The window that the next scene takes.
    static NEXT_WINDOW: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
    static INSTALLED: Cell<bool> = const { Cell::new(false) };
}

struct Page;

impl Platform for Page {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let window = NEXT_WINDOW
            .with(|next| next.borrow_mut().take())
            .unwrap_or_else(|| MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer));
        Ok(window)
    }

    fn duration_since_start(&self) -> Duration {
        Duration::from_millis(CLOCK_MS.get())
    }
}

/// Installs the platform once, and prepares a fresh window for the next scene.
pub(crate) fn new_window() -> Rc<MinimalSoftwareWindow> {
    if !INSTALLED.replace(true) {
        // Fails only when a platform exists already, which the flag above rules out.
        let _ = slint::platform::set_platform(Box::new(Page));
    }
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    NEXT_WINDOW.with(|next| *next.borrow_mut() = Some(window.clone()));
    window
}

/// Draws the scene into `rgba` when it changed, and tells whether it did.
pub(crate) fn render(
    window: &MinimalSoftwareWindow,
    pixels: &mut [Rgb565Pixel],
    rgba: &mut [u8],
) -> bool {
    let drawn = window.draw_if_needed(|renderer| {
        renderer.render(pixels, SIZE);
    });
    if drawn {
        for (out, pixel) in rgba.chunks_exact_mut(4).zip(pixels.iter()) {
            out.copy_from_slice(&expand(pixel.0));
        }
    }
    drawn
}

/// RGB565 to RGBA, each component widened by repeating its high bits.
fn expand(pixel: u16) -> [u8; 4] {
    let (r, g, b) = (
        (pixel >> 11) as u8,
        ((pixel >> 5) & 63) as u8,
        (pixel & 31) as u8,
    );
    [r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2, 255]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expansion_reaches_both_ends() {
        assert_eq!(expand(0), [0, 0, 0, 255]);
        assert_eq!(expand(0xFFFF), [255, 255, 255, 255]);
    }
}
