//! The SwiftUI app's settings (its `SettingKey`s), read and written where it keeps them: one
//! person, one set of choices, whichever app shows the stream.

use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_foundation::{NSNumber, NSString, NSUserDefaults};

/// The Mac app's defaults domain (its bundle id).
const DOMAIN: &str = "dev.couchjet.app";

pub const QUALITY: &str = "stream.quality";
pub const BITRATE_MANUAL: &str = "picture.bitrate.manual";
pub const BITRATE_MBPS: &str = "picture.bitrate.mbps";
pub const SOUND_MUTED: &str = "sound.muted";
pub const SOUND_VOLUME: &str = "sound.volume";
/// The output the game plays on, by its id (`audio::outputs`); empty follows the system's.
pub const SOUND_OUTPUT: &str = "sound.output";
pub const MUTE_IN_BACKGROUND:&str = "sound.muteInBackground";
pub const KEYBOARD_MOUSE: &str = "controls.keyboardMouse";
pub const PERFORMANCE_MONITOR: &str = "picture.performanceMonitor";
pub const BAR_PINNED: &str = "stream.barPinned";
pub const PICTURE_FIT: &str = "picture.fit";
pub const HDR: &str = "stream.hdr";
pub const SHARPEN: &str = "picture.sharpen";
pub const HIGH_RATE: &str = "picture.generatedFrames120";
pub const GENERATED_FRAMES: &str = "picture.generatedFrames";
pub const DEBAND: &str = "picture.deband";
/// Settings › Enhancement › Vertical Sync: the picture waits for the display's refresh.
pub const VSYNC: &str = "picture.vsync";
pub const CHROMA: &str = "picture.chroma";
pub const LATENCY_MODE: &str = "stream.latencyMode";
pub const COLOR_RANGE: &str = "picture.color.range";
pub const COLOR_GAMUT: &str = "picture.color.gamut";
pub const HDR_COLOR_RANGE: &str = "picture.color.hdrRange";
pub const SUPER_RESOLUTION: &str = "picture.superResolution";
pub const SUPER_SAMPLING: &str = "picture.superSampling";

/// Library.swift's memory: the consoles (JSON, `KnownConsoles`), the one shown, the one played last.
pub const LIBRARY_CONSOLES: &str = "library.consoles";
pub const LIBRARY_SELECTION: &str = "library.selection";
pub const LIBRARY_LAST_PLAYED: &str = "library.lastPlayed";
pub const LIBRARY_DEFAULT: &str = "library.defaultConsole";
/// The first-launch page was passed (`Library.welcomedKey`).
pub const LIBRARY_WELCOMED: &str = "library.welcomed";
/// Settings › Hide Library While Playing.
pub const HIDE_LIBRARY: &str = "stream.hideLibrary";
pub const FRAME_RATE: &str = "picture.frameRate";
/// Ask a PS5 for H.264 instead of H.265 (Streaming Codec: AVC).
pub const H264: &str = "stream.h264";
pub const PICTURE_IN_PICTURE: &str = "picture.pip";
pub const AUTO_FULL_SCREEN: &str = "stream.autoFullScreen";
pub const REMEMBER_WINDOW_PLACE: &str = "window.rememberPlace";
/// Settings › Appearance of the app's windows: `dark` (the default), `light`, or `auto`, the
/// system's. What is over a game stays dark.
pub const APPEARANCE: &str = "appearance.mode";
/// Settings › Background: the main window's moving backdrop, `auto` (one of them, new each
/// launch), `liquid`, `blades` or `aurora`, for a console without one of its own (`backdrop`).
pub const BACKDROP: &str = "appearance.backdrop";
/// Settings › Blend the Sidebar with the Background: the backdrop goes on under the main window's
/// sidebar, frosted. Off, the sidebar is a plain grey beside it.
pub const SIDEBAR_BLEND: &str = "appearance.sidebarBlend";
/// Settings › Quit When the Main Window Closes: the app ends with it, no game open.
pub const QUIT_WITH_MAIN_WINDOW: &str = "app.quitWithMainWindow";
/// Settings › Center the Game Window on the Main Window: the game window opens centred on it, and it
/// comes back centred where the game window was.
pub const CENTER_ON_MAIN_WINDOW: &str = "window.centerOnMain";
pub const QUICK_LAUNCH: &str = "stream.quickLaunch";
/// A short sound on connect and on disconnect.
pub const CHIMES: &str = "sound.start";
/// Settings › Help › Stutter Log (`data::stutter`), on by default.
pub const STUTTER_LOG: &str = "diagnostics.stutterLog";
/// The Settings page last open.
pub const SETTINGS_PAGE: &str = "settings.page";

fn defaults() -> Option<Retained<NSUserDefaults>> {
    NSUserDefaults::initWithSuiteName(NSUserDefaults::alloc(), Some(&NSString::from_str(DOMAIN)))
}

/// `key` read as `bool(forKey:)`, `double(forKey:)` and `integer(forKey:)` read it when it is set
/// at all: a number, or a string such as `YES` or `30` (a `-key value` launch argument is one).
fn read<T>(key: &str, default: T, get: impl FnOnce(&NSUserDefaults, &NSString) -> T) -> T {
    let Some(d) = defaults() else { return default };
    let key = NSString::from_str(key);
    if d.objectForKey(&key).is_some() { get(&d, &key) } else { default }
}

pub fn bool(key: &str, default: bool) -> bool {
    read(key, default, |d, k| d.boolForKey(k))
}

pub fn f64(key: &str, default: f64) -> f64 {
    read(key, default, |d, k| d.doubleForKey(k))
}

pub fn int(key: &str, default: i64) -> i64 {
    read(key, default, |d, k| d.integerForKey(k) as i64)
}

pub fn string(key: &str, default: &str) -> String {
    defaults()
        .and_then(|d| d.stringForKey(&NSString::from_str(key)))
        .map_or_else(|| default.to_owned(), |s| s.to_string())
}

/// The value at `key` as Foundation writes it (`"\(value)"`), none when unset.
pub fn describe(key: &str) -> Option<String> {
    let object = defaults()?.objectForKey(&NSString::from_str(key))?;
    Some(description(&object))
}

/// `-description` of any object.
pub fn description(object: &objc2::runtime::AnyObject) -> String {
    // SAFETY: every NSObject answers `description` with an NSString.
    let text: Retained<NSString> = unsafe { objc2::msg_send![object, description] };
    text.to_string()
}

/// No value at `key`: its default again.
pub fn remove(key: &str) {
    if let Some(d) = defaults() {
        d.removeObjectForKey(&NSString::from_str(key));
    }
}

/// `AppLanguage.chosen`: the language picked for this app alone (the first of `AppleLanguages`
/// in its own domain, not the system's list); empty for the system's.
pub fn language() -> String {
    let Some(id) = objc2_foundation::NSBundle::mainBundle().bundleIdentifier() else { return String::new() };
    let Some(domain) = NSUserDefaults::standardUserDefaults().persistentDomainForName(&id) else { return String::new() };
    let list = domain.objectForKey(&NSString::from_str("AppleLanguages")).and_then(|o| o.downcast::<objc2_foundation::NSArray>().ok());
    list.and_then(|l| l.firstObject()).and_then(|o| o.downcast::<NSString>().ok()).map_or_else(String::new, |s| s.to_string())
}

/// `AppLanguage.save`: `code` for this app from its next launch, or the system's when empty.
pub fn set_language(code: &str) {
    let standard = NSUserDefaults::standardUserDefaults();
    let key = NSString::from_str("AppleLanguages");
    if code.is_empty() {
        standard.removeObjectForKey(&key);
    } else {
        let list = objc2_foundation::NSArray::from_retained_slice(&[NSString::from_str(code)]);
        // SAFETY: an array of strings, which property lists take.
        unsafe { standard.setObject_forKey(Some(&list), &key) };
    }
}

/// An array of numbers (`[Float]` in the SwiftUI app); empty when there is none.
pub fn floats(key: &str) -> Vec<f32> {
    let Some(array) = defaults().and_then(|d| d.arrayForKey(&NSString::from_str(key))) else { return Vec::new() };
    array.iter().filter_map(|o| o.downcast::<NSNumber>().ok()).map(|n| n.floatValue()).collect()
}

/// Keeps `values` as an array of numbers (`[Float]` in the SwiftUI app).
pub fn set_floats(key: &str, values: &[f32]) {
    if let Some(d) = defaults() {
        let numbers: Vec<Retained<NSNumber>> = values.iter().map(|v| NSNumber::new_f32(*v)).collect();
        let array = objc2_foundation::NSArray::from_retained_slice(&numbers);
        // SAFETY: an array of numbers, which property lists take.
        unsafe { d.setObject_forKey(Some(&array), &NSString::from_str(key)) };
    }
}

pub fn set_bool(key: &str, value: bool) {
    if let Some(d) = defaults() {
        d.setBool_forKey(value, &NSString::from_str(key));
    }
}

pub fn set_f64(key: &str, value: f64) {
    if let Some(d) = defaults() {
        d.setDouble_forKey(value, &NSString::from_str(key));
    }
}

pub fn set_int(key: &str, value: i64) {
    if let Some(d) = defaults() {
        d.setInteger_forKey(value as isize, &NSString::from_str(key));
    }
}

/// The bytes kept at `key` (`UserDefaults.data(forKey:)`).
pub fn data(key: &str) -> Option<Vec<u8>> {
    Some(defaults()?.dataForKey(&NSString::from_str(key))?.to_vec())
}

pub fn set_data(key: &str, value: &[u8]) {
    if let Some(d) = defaults() {
        // SAFETY: an NSData, which property lists take.
        unsafe { d.setObject_forKey(Some(&objc2_foundation::NSData::with_bytes(value)), &NSString::from_str(key)) };
    }
}

pub fn set_string(key: &str, value: &str) {
    if let Some(d) = defaults() {
        // SAFETY: an NSString, which property lists take.
        unsafe { d.setObject_forKey(Some(&NSString::from_str(value)), &NSString::from_str(key)) };
    }
}
