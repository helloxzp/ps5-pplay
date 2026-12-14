//! The app's pages, a folder each: the main window (`library`), the game window (`stream`),
//! Settings (`setting`), About and Gyroscope Calibration. What they share is here and in
//! `mac::common` (the window) and `mac::components` (the drawing).

pub mod about;
pub mod calibration;
pub mod library;
pub mod setting;
pub mod stream;

use std::cell::RefCell;
use std::thread::LocalKey;

/// Where a page keeps its state, one window of it at a time, on the main thread.
pub type Slot<T> = LocalKey<RefCell<Option<T>>>;

/// `f` on the page's state, if it is open and not in use (a frame of it being drawn).
pub fn with<T, R>(slot: &'static Slot<T>, f: impl FnOnce(&mut T) -> R) -> Option<R> {
    slot.with(|s| s.try_borrow_mut().ok().and_then(|mut s| s.as_mut().map(f)))
}

/// The window's drawing: `draw` on the page's state, skipped while it is in use (the page asks
/// for the frame again when done).
pub fn drawer<T: 'static>(slot: &'static Slot<T>, draw: fn(&mut egui::Ui, &mut T)) -> crate::mac::host::Draw {
    Box::new(move |ui| {
        with(slot, |s| draw(ui, s));
    })
}
