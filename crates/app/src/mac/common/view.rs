//! What every Metal view of the app's needs of AppKit (the egui one, the game's, the backdrop's):
//! its layer hosted, the pointer over it, its frames' clock, and whether the app is light or dark
//! now.

use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread as _, MainThreadMarker};
use objc2_app_kit::{
    NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication, NSAutoresizingMaskOptions, NSColor, NSTrackingArea,
    NSTrackingAreaOptions, NSView,
};
use objc2_foundation::{NSArray, NSRunLoop, NSRunLoopCommonModes, NSTimer};
use objc2_quartz_core::{CALayer, CAMetalLayer};

use crate::mac::settings;

/// Makes `view` a layer-hosting one, drawn by `layer`: the layer first, then layer backing. AppKit
/// keeps the layer sized to the view.
pub fn host_layer(view: &NSView, layer: &CAMetalLayer) {
    let layer: &CALayer = layer;
    view.setLayer(Some(layer));
    view.setWantsLayer(true);
}

/// Sends `view` the pointer's moves over it, and its coming and going, in front or not.
pub fn track_pointer(view: &NSView) {
    let options = NSTrackingAreaOptions::MouseMoved
        | NSTrackingAreaOptions::MouseEnteredAndExited
        | NSTrackingAreaOptions::ActiveAlways
        | NSTrackingAreaOptions::InVisibleRect;
    let owner: &AnyObject = view;
    // SAFETY: plain initialiser; the view owns the area and outlives it.
    let area = unsafe { NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), view.bounds(), options, Some(owner), None) };
    view.addTrackingArea(&area);
}

/// Keeps `view` as large as the one it is in.
pub fn fill_parent(view: &NSView) {
    view.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
}

/// Calls `f` every `seconds` on the main thread, through a live resize or a drag too, until the
/// timer is invalidated (it keeps `f`).
pub fn every(seconds: f64, f: impl Fn() + 'static) -> Retained<NSTimer> {
    let block = RcBlock::new(move |_: NonNull<NSTimer>| f());
    // SAFETY: a plain repeating timer; it fires on the main run loop it is added to below, in
    // its common modes.
    unsafe {
        let timer = NSTimer::timerWithTimeInterval_repeats_block(seconds, true, &block);
        NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
        timer
    }
}

/// Settings › Appearance for the whole app: `auto` follows the system's. The windows' own
/// drawing follows AppKit's (`viewDidChangeEffectiveAppearance`), as its menus and alerts do.
pub fn apply_appearance(mtm: MainThreadMarker) {
    // SAFETY: AppKit's constants, read on the main thread.
    let (light, dark) = unsafe { (NSAppearanceNameAqua, NSAppearanceNameDarkAqua) };
    let name = match settings::string(settings::APPEARANCE, "dark").as_str() {
        "auto" => None,
        "light" => Some(light),
        _ => Some(dark),
    };
    NSApplication::sharedApplication(mtm).setAppearance(name.and_then(NSAppearance::appearanceNamed).as_deref());
}

/// The app is light now, chosen or the system's.
pub fn is_light(mtm: MainThreadMarker) -> bool {
    // SAFETY: AppKit's constants, read on the main thread.
    let (light, dark) = unsafe { (NSAppearanceNameAqua, NSAppearanceNameDarkAqua) };
    let now = NSApplication::sharedApplication(mtm).effectiveAppearance();
    now.bestMatchFromAppearancesWithNames(&NSArray::from_slice(&[light, dark])).is_some_and(|n| &*n == light)
}

/// Under the backdrop where it hasn't drawn yet: `Color.ink`, or the light one's paper.
pub fn ground(mtm: MainThreadMarker) -> Retained<NSColor> {
    let (r, g, b) = if is_light(mtm) { (244.0, 247.0, 251.0) } else { (3.0, 5.0, 9.0) };
    NSColor::colorWithSRGBRed_green_blue_alpha(r / 255.0, g / 255.0, b / 255.0, 1.0)
}
