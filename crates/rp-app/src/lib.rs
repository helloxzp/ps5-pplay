//! The Mac app in Rust (docs/mac-rust-app.md). Phase 0: the stream window, which AppKit hosts
//! and Rust owns whole: its title bar (none: the overlay draws the window's buttons), full
//! screen, resizing (snapping to 16:9), the pointer, and what the overlay shows.

pub mod snap;

#[cfg(target_os = "macos")]
pub mod mac;
