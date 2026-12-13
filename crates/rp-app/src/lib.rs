//! The app's UI in Rust (docs/mac-rust-app.md):
//!
//! - [`overlay`]: the stream screen (bar, quick menu, popovers, notices, monitor), drawn with
//!   egui into each frame of the picture through rp-media's `overlay::Overlay`. On every Apple
//!   platform: the SwiftUI app drives it through rp-ffi until its stream window is Rust's.
//! - [`mac`]: the Mac's stream window, AppKit through objc2, owned whole: no title bar of its
//!   own, full screen, resizing (snapping to 16:9), the pointer.

pub mod picture;
pub mod snap;
pub mod tr;

#[cfg(target_vendor = "apple")]
pub mod overlay;

#[cfg(target_os = "macos")]
pub mod mac;
