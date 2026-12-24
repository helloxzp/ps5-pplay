//! The app's pages, a folder each: the main window (`library`), the game window (`stream`),
//! Settings (`setting`), About and Gyroscope Calibration. What they share is here and in
//! `mac::common` (the window) and `mac::components` (the drawing).

pub mod about;
pub mod calibration;
pub mod library;
pub mod options;
pub mod setting;
pub mod stream;

use std::cell::RefCell;
use std::thread::LocalKey;

use playstation::{Fix, Grade, NetCheck};

use crate::tr::{tr, trf};

/// RustEngine.swift `advice(_:fix:)`: a network verdict in the app's words, over a game and on
/// the console's page.
pub fn advice(check: &NetCheck) -> String {
    match check.fix {
        Fix::None if check.grade == Grade::Great => {
            let ms = check.rtt_ms.map(|ms| ms.round().max(1.0) as i64);
            let (with, without) = if check.advice.starts_with("Great: wired") {
                ("Great: wired, %lld ms", "Great: wired")
            } else if check.advice.starts_with("Great: Wi-Fi") {
                ("Great: Wi-Fi, %lld ms", "Great: Wi-Fi")
            } else {
                ("Great connection, %lld ms", "Great connection")
            };
            ms.map_or_else(|| tr(without), |ms| trf(with, &[&ms]))
        }
        Fix::None => tr("Good connection."),
        Fix::WifiBusy => tr("Wi-Fi is busy: move closer to the router or use 5 GHz."),
        Fix::DroppingData => tr("The network is dropping data: check the cable and the router."),
        Fix::Uneven => tr("The connection is uneven: pause downloads on this network."),
        Fix::SlowOnWifi => tr("The console is slow to answer: use a cable for the console or this device."),
        Fix::SlowNetwork => tr("The console is slow to answer: check that it's on the same home network."),
        Fix::UseCable => tr("Good. A cable would make it steadier."),
        Fix::TurnOffVpn => tr("A VPN is carrying the stream: turn it off for less lag."),
    }
}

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
