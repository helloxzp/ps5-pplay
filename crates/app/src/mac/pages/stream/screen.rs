//! The stream screen: StreamView.swift's `overlay`, `HUD.overlayBar` and its `details`,
//! `overlayQuick`, `overlayMonitor`, `overlayReadout`, `metalMonitor` and `overlayAction`, and
//! the bar's showing and hiding (`revealChrome`, `toggleChrome`, `toggleQuickMenu`), carried over
//! as they are: same words (the SwiftUI app's catalog, `tr`), icons, ids and settings.
//!
//! ponytail: not carried over yet, each where StreamView has it: the microphone, Picture in
//! Picture, keys-and-mouse play (the switch is kept; the key guide, the play and its pointer
//! notice are not), a console's own settings (`ConsoleProfile`), and a bitrate change
//! restarting the stream (it applies from the next stream).

use std::sync::Arc;
use std::time::{Duration, Instant};

use playstation::{Fix, Grade, NetCheck, Picture, SessionStats};
use media::apple::window::run_on_main;
use session::controller::{BUTTON_OPTIONS, BUTTON_PS, BUTTON_SHARE};
use serde_json::{Value, json};

use super::source::{Connect, Stream};
use super::window::StreamWindow;
use crate::mac::controller::{feedback, keys, pad};
use crate::mac::{settings, symbols, with_app};
use crate::overlay::link;
use crate::tr::{tr, trf};

/// `chromeLinger` on the Mac.
const LINGER: Duration = Duration::from_millis(1500);
/// `barMidY`: bar.rs's PLATE_TOP 2 + 52 / 2.
const BAR_MID: f32 = 28.0;

/// `PerformanceMonitor`.
#[derive(Clone, Copy, PartialEq)]
enum Monitor {
    Off,
    Minimal,
    Detailed,
    MetalHud,
}

/// `StreamQuality`, lightest to sharpest after Automatic.
pub(in crate::mac) const QUALITIES: [&str; 4] = ["auto", "light", "balanced", "sharp"];

pub(in crate::mac) fn quality_title(q: &str) -> String {
    tr(match q {
        "light" => "Smooth",
        "balanced" => "Balanced",
        "sharp" => "Sharp",
        _ => "Automatic",
    })
}

/// `StreamBitrate`: Automatic, then 5 to 50 Mbps by 5.
fn bitrate_choices() -> Vec<Option<i64>> {
    std::iter::once(None).chain((5..=50).step_by(5).map(Some)).collect()
}

fn bitrate_title(mbps: Option<i64>) -> String {
    mbps.map_or_else(|| tr("Automatic"), |m| format!("{m} Mbps"))
}

/// `GameVolume.steps`: 2.0x down to 0.1x.
fn volume_steps() -> Vec<f64> {
    (1..=20).rev().map(|n| n as f64 / 10.0).collect()
}

/// A setting's choices, in groups each under its title (`SettingOption.sections`): the raw value
/// stored and the catalog key of its title.
pub(in crate::mac) type Options = &'static [(Option<&'static str>, &'static [(&'static str, &'static str)])];

pub(in crate::mac) const RANGES: Options = &[(None, &[("0", "Automatic"), ("1", "Limited Range"), ("2", "Full Range")])];
pub(in crate::mac) const GAMUTS: Options =
    &[(None, &[("0", "Standard"), ("1", "sRGB"), ("2", "Display P3"), ("3", "Adobe RGB"), ("4", "Vivid")])];
pub(in crate::mac) const SHARPEN: Options =
    &[(None, &[("0", "Disabled"), ("1", "Low"), ("2", "Medium"), ("3", "High"), ("4", "Very High")])];
/// Raw values are what Settings stores; the order is the menu's.
pub(in crate::mac) const SUPER_RESOLUTION: Options = &[(
    None,
    &[("0", "Disabled"), ("6", "Match Window"), ("1", "2K"), ("2", "2.5K"), ("3", "3K"), ("4", "4K"), ("5", "5K")],
)];
pub(in crate::mac) const SUPER_SAMPLING: Options =
    &[(None, &[("0", "Disabled"), ("1", "Low"), ("2", "Medium"), ("3", "High"), ("4", "Ultra")])];
pub(in crate::mac) const FITS: Options = &[
    (Some("Follow the Screen"), &[("fit", "Fit"), ("safeZoom", "Safe zoom"), ("fill", "Fill")]),
    (Some("Fixed Shape"), &[("16:9", "16:9"), ("16:10", "16:10"), ("4:3", "4:3"), ("5:4", "5:4")]),
];
pub(in crate::mac) const MONITORS: Options = &[(None, &[("0", "Off"), ("1", "Minimal"), ("2", "Detailed"), ("3", "Metal HUD")])];

pub(in crate::mac) const GYRO: Options = &[(
    None,
    &[("off", "Disabled"), ("controller", "Controller Gyroscope"), ("corrected", "Controller Gyroscope, Corrected")],
)];
pub(in crate::mac) const TOUCHPAD: Options = &[(None, &[("full", "Full Touch"), ("pressOnly", "Touchpad Press Only")])];
pub(in crate::mac) const STICK: Options = &[(None, &[("none", "No Correction"), ("zeroing", "Zeroing Correction")])];
/// The settings stored as strings, not numbers.
const STRING_KEYS: &[&str] = &[settings::PICTURE_FIT, pad::GYRO, pad::TOUCHPAD, pad::STICK];

/// `ControllerOptionPickers(asMenu: true)`: the Game menu's Controller Feedback.
fn controller_feedback() -> Value {
    // `FeedbackLevel`: off, or on at a strength, stored as the switch and the strength apart.
    let level = |id: &str, title: &str, switch: &str, strength: &str| {
        let stored = feedback::level_raw(switch, strength);
        let items: Vec<Value> = [("off", "Disabled"), ("light", "Weak"), ("medium", "Medium"), ("strong", "Strong")]
            .iter()
            .map(|(raw, name)| json!({ "id": format!("feedback.{id}.{raw}"), "title": tr(name), "checked": *raw == stored }))
            .collect();
        json!({ "id": format!("feedback.{id}"), "title": tr(title), "submenu": [{ "items": items }] })
    };
    let submenu = |id: &str, title: &str, sections: Vec<Value>| json!({ "id": id, "title": tr(title), "submenu": sections });
    let mut gyro = choices(pad::GYRO, GYRO, None);
    gyro.push(json!({ "items": [{ "id": "feedback.calibrate", "title": tr("Gyroscope Calibration…") }] }));
    json!([{ "items": [
        level("rumble", "Vibration Feedback", feedback::HAPTICS, feedback::VIBRATION_STRENGTH),
        level("triggers", "Trigger Feedback", feedback::TRIGGERS, feedback::TRIGGER_STRENGTH),
        submenu("feedback.gyro", "Gyroscope Feedback", gyro),
        submenu("feedback.touchpad", "Touchpad Feedback", choices(pad::TOUCHPAD, TOUCHPAD, None)),
        submenu("feedback.stick", "Stick Correction", choices(pad::STICK, STICK, None)),
    ] }])
}

/// `PopMenu.choices`: a setting's choices, the stored one checked; the first group under
/// `title` when it has none of its own. Choosing one sends `set:<key>:<raw>`.
fn choices(key: &str, options: Options, title: Option<String>) -> Vec<Value> {
    let stored = stored(key, options);
    options
        .iter()
        .enumerate()
        .map(|(i, (section, cases))| {
            let title = section.map(tr).or_else(|| if i == 0 { title.clone() } else { None });
            json!({ "title": title, "items": cases.iter().map(|(raw, name)| json!({
                "id": format!("set:{key}:{raw}"), "title": tr(name), "checked": *raw == stored,
            })).collect::<Vec<_>>() })
        })
        .collect()
}

/// The raw value of `key`'s choice now, among `options`.
pub(in crate::mac) fn stored(key: &str, options: Options) -> String {
    if STRING_KEYS.contains(&key) {
        // The default: Fit, Controller Gyroscope (the second), Full Touch, No Correction.
        settings::string(key, options[0].1[if key == pad::GYRO { 1 } else { 0 }].0)
    } else {
        settings::int(key, 0).to_string()
    }
}

/// Writes `raw` as `key`'s choice, as Settings and the menus store it.
pub(in crate::mac) fn store(key: &str, raw: &str) {
    if STRING_KEYS.contains(&key) {
        settings::set_string(key, raw);
    } else if let Ok(value) = raw.parse::<i64>() {
        settings::set_int(key, value);
    } else if let Ok(on) = raw.parse::<bool>() {
        settings::set_bool(key, on);
    }
}

/// `PopMenu.toggle`: a stored switch, checked when on. Choosing it sends `set:<key>:<new>`.
fn toggle(title: &str, key: &str, fallback: bool) -> Value {
    let on = settings::bool(key, fallback);
    json!({ "id": format!("set:{key}:{}", !on), "title": title, "checked": on })
}

/// The request a quality makes of the console (`StreamQuality.resolution`, `highQuality`).
/// ponytail: Automatic fits the screen in StreamView; here it asks for 1080p.
pub(in crate::mac) fn picture(quality: &str) -> Picture {
    Picture { height: if quality == "light" { 540 } else { 1080 }, high_quality: quality == "sharp", hdr: false }
}

/// The stream screen's state, on the main thread.
pub(in crate::mac) struct App {
    pub window: StreamWindow,
    /// What plays in the window, while it runs.
    pub stream: Option<Arc<dyn Stream>>,
    pub name: String,
    /// `session.format?.summary`, once the stream runs.
    pub format: Option<String>,
    pub playing_since: Option<Instant>,
    pub stats: SessionStats,
    pub net_check: Option<NetCheck>,
    /// The Metal-style monitor's graph: a reading each report, the last 60.
    pub fps_history: Vec<u32>,
    pub chrome_visible: bool,
    /// Bumped by every reveal, so an older hide timer lets go.
    pub hide_task: u64,
    pub quick_open: bool,
    pub details_open: bool,
    /// On the way into or out of full screen: nothing is drawn.
    pub full_screen_moving: bool,
    pub turning_off: bool,
    pub turn_off_error: Option<String>,
    /// Whether this session asked for HDR, for the HDR switch.
    pub asked_hdr: bool,
    /// `switchingTo`: what the stream is restarting into, while it does.
    pub switching_to: Option<String>,
    /// The notice shown (`toast`): its number, symbol and words. Each new one gets the next
    /// number, so an older one's clock lets the newer one be.
    pub toast: Option<(u64, &'static str, String)>,
    pub toasts: u64,
    /// `heldNetNotice`: a network notice that came while the quick menu was open, shown as it
    /// closes.
    pub held_notice: Option<(&'static str, String)>,
    /// `toldFramegenBehind`: Smoother motion's pause is said once a window.
    pub told_framegen: bool,
    /// The quick menu was open at the last `publish`, to see it close.
    pub was_quick: bool,
    /// `appInFront`: this app is the active one.
    pub in_front: bool,
    /// Over the picture while there's no game to see: connecting, reconnecting, failed.
    pub cover: Option<super::cover::CoverView>,
    /// Starts the stream again (Try Again); none for a clip, which closes when it ends.
    pub connect: Option<Connect>,
    /// For the failure's wording (`ConsoleModel`).
    pub ps5: bool,
    /// The person ended it (Stop, Turn Off, the window closed): the end closes the app, not a
    /// failure screen.
    pub stopping: bool,
}

/// How long a notice stays (StreamView's `.toast(…, for: .seconds(5))`).
const TOAST_TIME: Duration = Duration::from_secs(5);

fn fps(s: &SessionStats) -> u32 {
    s.fps_presented.round() as u32
}

fn number(value: f32, places: usize) -> String {
    format!("{value:.places$}")
}

/// `LinkInfo.Quality(rttMs:).label`.
fn quality_label(rtt_ms: f32) -> String {
    tr(if rtt_ms < 10.0 {
        "Excellent"
    } else if rtt_ms < 25.0 {
        "Good"
    } else {
        "Fair"
    })
}

/// RustEngine.swift `advice(_:fix:)`: the verdict in the app's words. The library's page says
/// it too.
pub(in crate::mac) fn advice(check: &NetCheck) -> String {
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

/// `connectionStatus`: the verdict's advice; a great one gives way to the live grade once the
/// round trip slips.
fn connection_status(check: Option<&NetCheck>, rtt_ms: f32) -> String {
    let excellent = rtt_ms < 10.0;
    if let Some(check) = check
        && (check.grade != Grade::Great || check.fix == Fix::TurnOffVpn || excellent)
    {
        return advice(check);
    }
    quality_label(rtt_ms)
}

/// `playingTime(since:)`.
fn playing_time(since: Instant) -> String {
    let s = since.elapsed().as_secs();
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// `BatteryGlyph`.
pub(in crate::mac) fn battery_icon(level: f32, charging: bool) -> &'static str {
    if charging {
        return "battery.100percent.bolt";
    }
    match level {
        l if l < 0.13 => "battery.0percent",
        l if l < 0.38 => "battery.25percent",
        l if l < 0.63 => "battery.50percent",
        l if l < 0.88 => "battery.75percent",
        _ => "battery.100percent",
    }
}

pub(in crate::mac) fn battery_low(level: f32, charging: bool) -> bool {
    !charging && (level * 100.0).round() < 20.0
}

pub(in crate::mac) fn percent(level: f32) -> String {
    format!("{}%", (level * 100.0).round())
}

/// Every SF Symbol in `state`, for `symbols::ensure`.
fn icons(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, v) in map {
                if matches!(key.as_str(), "icon" | "symbol")
                    && let Some(name) = v.as_str()
                {
                    out.push(name.to_owned());
                }
                icons(v, out);
            }
        }
        Value::Array(items) => items.iter().for_each(|v| icons(v, out)),
        _ => {}
    }
}

impl App {
    fn muted(&self) -> bool {
        settings::bool(settings::SOUND_MUTED, false)
    }

    fn volume(&self) -> f64 {
        settings::f64(settings::SOUND_VOLUME, 1.0)
    }

    fn pinned(&self) -> bool {
        settings::bool(settings::BAR_PINNED, false)
    }

    fn keyboard_mouse(&self) -> bool {
        settings::bool(settings::KEYBOARD_MOUSE, false)
    }

    fn monitor(&self) -> Monitor {
        match settings::int(settings::PERFORMANCE_MONITOR, 0) {
            1 => Monitor::Minimal,
            2 => Monitor::Detailed,
            3 => Monitor::MetalHud,
            _ => Monitor::Off,
        }
    }

    fn quality(&self) -> String {
        settings::string(settings::QUALITY, "auto")
    }

    /// `askedBitrateMbps`: nil for Automatic.
    fn bitrate(&self) -> Option<i64> {
        settings::bool(settings::BITRATE_MANUAL, false).then(|| settings::int(settings::BITRATE_MBPS, 15))
    }

    /// The game's sound as the settings have it.
    /// `setGameSound`: Mute Game Sound, or Mute When in the Background while another app is in
    /// front.
    pub fn apply_sound(&self) {
        if let Some(stream) = &self.stream {
            let away = !self.in_front && settings::bool(settings::MUTE_IN_BACKGROUND, false);
            stream.set_sound(self.muted() || away, self.volume() as f32);
        }
    }

    pub fn on_stats(&mut self, stats: SessionStats) {
        self.stats = stats;
        self.fps_history.push(fps(&stats));
        let over = self.fps_history.len().saturating_sub(60);
        self.fps_history.drain(..over);
        // The flag can stay set for good on a slow Mac, so a notice held back by the quick
        // menu or a restart is given once the game is back in view.
        let told = self.told_framegen;
        self.tell_framegen_behind();
        if told == self.told_framegen {
            self.publish();
        }
    }

    /// The stream is up: `finishArrival`. The bar waits for the person.
    pub fn on_streaming(&mut self, format: String) {
        self.format = Some(format);
        // Settings › Start in Full Screen: the first picture fills the screen, which also lets
        // the system put it on the display without compositing it (much less to the glass).
        let first = self.playing_since.is_none();
        self.playing_since.get_or_insert_with(Instant::now);
        if first && crate::mac::settings::bool(crate::mac::settings::AUTO_FULL_SCREEN, false) && !self.window.is_full_screen() {
            // Once the window has finished coming in: asked during its opening animation, AppKit
            // marks it full screen and never moves it there.
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(600));
                run_on_main(|| {
                    crate::mac::with_app(|app| {
                        if !app.window.is_full_screen() {
                            app.window.toggle_full_screen();
                        }
                    })
                });
            });
        }
        // The new session landed: the switching screen goes.
        self.switching_to = None;
        // The first picture opens the connecting screen onto the game; back from reconnecting,
        // the game is simply there again.
        match self.cover.as_ref().map(|c| c.cover()) {
            Some(super::cover::Cover::Connecting { .. }) => self.cover.as_ref().into_iter().for_each(|c| c.arrive()),
            Some(_) => self.hide_cover(),
            None => {}
        }
        self.publish();
    }

    // MARK: The bar's showing and hiding

    /// A click on the picture: the bar comes up, or goes if it was up (and not pinned).
    pub fn toggle_chrome(&mut self) {
        if !self.chrome_visible {
            return self.reveal_chrome();
        }
        self.hide_task += 1;
        if !self.pinned() && !self.details_open {
            self.chrome_visible = false;
        }
        self.publish();
    }

    pub fn reveal_chrome(&mut self) {
        self.chrome_visible = true;
        self.hide_task += 1;
        self.schedule_hide(self.hide_task, LINGER);
        self.publish();
    }

    fn schedule_hide(&self, task: u64, after: Duration) {
        std::thread::spawn(move || {
            std::thread::sleep(after);
            run_on_main(move || with_app(|app| app.hide_chrome(task)));
        });
    }

    /// The linger is over: not from under a pointer resting on it. The bar goes even under the
    /// quick menu, and closing the menu leaves it away.
    fn hide_chrome(&mut self, task: u64) {
        if task != self.hide_task {
            return;
        }
        if !self.quick_open && link::wants_pointer() {
            return self.schedule_hide(task, Duration::from_millis(500));
        }
        if !self.pinned() && !self.details_open {
            self.chrome_visible = false;
        }
        if !self.quick_open && self.playing_since.is_some() {
            objc2_app_kit::NSCursor::setHiddenUntilMouseMoves(true);
        }
        self.publish();
    }

    /// The pointer moved over the picture: on the bar, it keeps the bar up.
    pub fn pointer_moved(&mut self) {
        if self.chrome_visible && link::wants_pointer() {
            self.reveal_chrome();
        }
    }

    pub fn toggle_quick_menu(&mut self) {
        // Closing it is all the click is for: the bar stays away (unless pinned).
        if self.quick_open {
            self.quick_open = false;
            self.hide_task += 1;
            if !self.pinned() {
                self.chrome_visible = false;
            }
            // Back in the game: the keys and the mouse play again.
            keys::hold(self.keyboard_mouse());
            return self.publish();
        }
        if self.playing_since.is_none() {
            return;
        }
        self.details_open = false;
        self.hide_task += 1;
        self.quick_open = true;
        // The menu needs the pointer.
        keys::hold(false);
        self.publish();
    }

    fn toggle_pin(&mut self) {
        let pinned = !self.pinned();
        settings::set_bool(settings::BAR_PINNED, pinned);
        if pinned {
            self.hide_task += 1;
            self.chrome_visible = true;
            self.publish();
        } else {
            self.reveal_chrome();
        }
    }

    fn set_details_open(&mut self, open: bool) {
        self.details_open = open;
        if open {
            self.hide_task += 1;
            self.chrome_visible = true;
            self.publish();
        } else if self.chrome_visible {
            self.reveal_chrome();
        }
    }

    // MARK: Actions

    /// `overlayAction`: a button or menu row of the overlay.
    pub fn action(&mut self, id: &str) {
        match id {
            "popover.open" => self.set_details_open(true),
            "popover.closed" => self.set_details_open(false),
            "resume" => {
                if self.quick_open {
                    self.toggle_quick_menu();
                }
            }
            "q.sound" | "sound" | "mute" => self.set_muted(!self.muted()),
            "q.keyboard" => {
                settings::set_bool(settings::KEYBOARD_MOUSE, !self.keyboard_mouse());
                self.publish();
            }
            "win.close" | "end" | "end.stop" => self.stop(),
            "win.minimize" => self.window.minimize(),
            "win.fullscreen" => self.window.toggle_full_screen(),
            "ps" | "buttons.ps" => pad::tap(BUTTON_PS),
            "buttons.create" => pad::tap(BUTTON_SHARE),
            "buttons.options" => pad::tap(BUTTON_OPTIONS),
            "menu" => self.toggle_quick_menu(),
            "pin" => self.toggle_pin(),
            "end.rest" => self.end_and_rest(),
            "feedback.calibrate" => {
                if let Some(mtm) = objc2::MainThreadMarker::new() {
                    crate::mac::calibration::open(mtm);
                }
            }
            _ => {
                if let Some((key, raw)) = id.strip_prefix("set:").and_then(|s| s.split_once(':')) {
                    self.set_setting(key, raw);
                } else if let Some(raw) = id.strip_prefix("feedback.rumble.") {
                    feedback::set_level(feedback::HAPTICS, feedback::VIBRATION_STRENGTH, raw);
                    self.setting_changed(feedback::HAPTICS);
                } else if let Some(raw) = id.strip_prefix("feedback.triggers.") {
                    feedback::set_level(feedback::TRIGGERS, feedback::TRIGGER_STRENGTH, raw);
                    self.setting_changed(feedback::TRIGGERS);
                } else if let Some(step) = id.strip_prefix("volume.").and_then(|s| s.parse::<usize>().ok())
                    && let Some(&volume) = volume_steps().get(step)
                {
                    settings::set_f64(settings::SOUND_VOLUME, volume);
                    self.apply_sound();
                    self.publish();
                } else if let Some(q) = id.strip_prefix("quality.")
                    && QUALITIES.contains(&q)
                {
                    self.switch_picture(q);
                } else if let Some(b) = id.strip_prefix("bitrate.") {
                    self.quick_open = false;
                    let mbps = b.parse::<i64>().ok();
                    settings::set_bool(settings::BITRATE_MANUAL, mbps.is_some());
                    if let Some(mbps) = mbps {
                        settings::set_int(settings::BITRATE_MBPS, mbps);
                    }
                    self.publish();
                } else {
                    eprintln!("overlay action not handled yet: {id}");
                }
            }
        }
    }

    fn set_muted(&mut self, muted: bool) {
        settings::set_bool(settings::SOUND_MUTED, muted);
        self.apply_sound();
        self.publish();
    }

    /// `switchPicture(to:)`: the setting, and the stream restarted into it.
    fn switch_picture(&mut self, quality: &str) {
        self.quick_open = false;
        if quality == self.quality() {
            return self.publish();
        }
        let old = self.quality();
        settings::set_string(settings::QUALITY, quality);
        let mut asked = picture(quality);
        asked.hdr = self.asked_hdr;
        if !self.restart(asked, quality_title(quality)) {
            settings::set_string(settings::QUALITY, &old);
        }
        self.publish();
    }

    /// `restart(switchingTo:)`: the stream restarts into `asked`, "Switching to `name`…" over it
    /// until the new picture arrives (`on_streaming`). False, and a notice, when refused.
    fn restart(&mut self, asked: playstation::Picture, name: String) -> bool {
        let Some(stream) = &self.stream else { return false };
        if self.switching_to.is_some() {
            return false;
        }
        self.details_open = false;
        match stream.change_picture(asked) {
            Ok(()) => {
                self.switching_to = Some(name);
                true
            }
            Err(e) => {
                eprintln!("picture: {e}");
                self.show_toast("exclamationmark.triangle", tr("Couldn’t change the picture."));
                false
            }
        }
    }

    /// Ends the session; the window closes once it has said goodbye to the console, or at once
    /// with none running (on the failure screen).
    pub fn stop(&mut self) {
        self.stopping = true;
        keys::hold(false);
        if let Some(stream) = &self.stream {
            stream.stop();
            // The library comes back at once, silent: the session takes a moment to let go (its
            // goodbye to the console; a connect under way runs out first, a few seconds), and
            // the window closes then. Waited for, the ended game hung on screen. A full-screen
            // window stays: ordered out, it left its space empty.
            stream.set_sound(true, 0.0);
            let full = self.window.window.styleMask().contains(objc2_app_kit::NSWindowStyleMask::FullScreen);
            if !full && let Some(mtm) = objc2::MainThreadMarker::new() {
                crate::mac::library::follow(mtm, self.window.window.frame());
            }
            if !full && crate::mac::library::show() {
                self.window.window.orderOut(None);
            }
        } else {
            run_on_main(crate::mac::stream_closed);
        }
    }

    // MARK: The cover

    fn show_cover(&mut self, cover: super::cover::Cover) {
        match &self.cover {
            Some(view) => view.set(cover),
            None => {
                let Some(mtm) = objc2::MainThreadMarker::new() else { return };
                self.cover = super::cover::CoverView::new(mtm, cover);
                self.window.cover(self.cover.as_ref().map(|c| c.view()));
            }
        }
    }

    fn hide_cover(&mut self) {
        if std::env::var_os("RP_STATS_LOG").is_some() {
            let screen = self.window.window.screen();
            eprintln!(
                "event cover hidden screen={:?} fps={:?} frame={:?}",
                screen.as_ref().map(|s| s.localizedName().to_string()),
                screen.as_ref().map(|s| s.maximumFramesPerSecond()),
                self.window.window.frame()
            );
        }
        if self.cover.take().is_some() {
            self.window.cover(None);
            // The game is up: with Keyboard on, the keys and the mouse are its from here.
            if self.keyboard_mouse() && !self.quick_open {
                keys::hold(true);
            }
        }
    }

    /// `SessionEvent::Waking` / `Connecting`: what the connecting screen says is happening.
    pub fn on_connecting(&mut self, waking: bool) {
        let step = tr(if waking { "Waking up…" } else { "Connecting…" });
        // A restart into another picture reports as a connect: its own screen says so.
        if self.switching_to.is_none() {
            self.show_cover(super::cover::Cover::Connecting { name: self.name.clone(), step, waking });
        }
    }

    pub fn on_reconnecting(&mut self) {
        self.quick_open = false;
        if self.switching_to.is_none() {
            self.show_cover(super::cover::Cover::Reconnecting);
        }
        self.publish();
    }

    /// The session ended: closed if the person ended it, else why it ended, with Try Again.
    pub fn on_ended(&mut self, error: Option<playstation::SessionError>) {
        use playstation::SessionError as E;
        self.stream = None;
        if self.stopping || self.connect.is_none() {
            return run_on_main(crate::mac::stream_closed);
        }
        let name = &self.name;
        let (title, message, retry) = match error {
            Some(e) => {
                let was_playing = self.playing_since.is_some();
                let message = match e {
                    E::Unreachable => trf("%@ isn’t answering. Make sure it’s plugged in and connected to the internet, then try again.", &[name]),
                    E::CannotWake if self.ps5 => trf("%@ didn’t wake up. On your PS5, go to Settings ›\u{a0}System ›\u{a0}Power Saving ›\u{a0}Features Available in Rest Mode, and turn on Stay Connected to the Internet and Enable Turning On PS5 from Network.", &[name]),
                    E::CannotWake => trf("%@ didn’t wake up. On your PS4, go to Settings ›\u{a0}Power Saving Settings ›\u{a0}Set Features Available in Rest Mode, and turn on Stay Connected to the Internet and Enable Turning On PS4 from Network.", &[name]),
                    E::Busy => trf("Someone else is playing %@ remotely. When they stop, try again.", &[name]),
                    E::ConnectionLost => trf("The connection to %@ dropped and didn’t come back. Moving closer to your Wi-Fi router can help.", &[name]),
                    E::RemotePlayOff if self.ps5 => trf("Remote Play is turned off on %@. On your PS5, go to Settings ›\u{a0}System ›\u{a0}Remote Play and turn on Enable Remote Play.", &[name]),
                    E::RemotePlayOff => trf("Remote Play is turned off on %@. On your PS4, go to Settings ›\u{a0}Remote Play Connection Settings and turn on Enable Remote Play.", &[name]),
                    E::Other(_) => trf("%@ stopped the game. Try again. If it keeps happening, restart the console.", &[name]),
                };
                // A PS5 resting on Wi-Fi answers nothing here; only PSN reaches it (`psn::wake`).
                let message = if !was_playing && matches!(e, E::Unreachable | E::CannotWake) && crate::mac::psn::account_shown().is_none() {
                    format!(
                        "{message} {}",
                        crate::tr::system(
                            "If it is in rest mode, sign in to PlayStation Network in Settings: it can then be woken through PSN.",
                            "如果它处于静止模式，请在设置中登录 PlayStation Network，之后可以通过 PSN 唤醒它。"
                        )
                    )
                } else {
                    message
                };
                (tr(if was_playing { "Connection lost" } else { "Couldn’t connect" }), message, tr("Try Again"))
            }
            None => (tr("Disconnected"), trf("The connection to %@ ended.", &[name]), tr("Reconnect")),
        };
        self.quick_open = false;
        self.chrome_visible = false;
        self.switching_to = None;
        self.show_cover(super::cover::Cover::Failed { title, message, retry });
        self.publish();
    }

    /// A button on the cover, or the arrival finishing.
    pub fn cover_action(&mut self, id: &str) {
        match id {
            "arrived" => self.hide_cover(),
            "cancel" | "close" => self.stop(),
            "retry" => {
                let Some(connect) = &self.connect else { return };
                match connect(&self.window) {
                    Ok(stream) => {
                        self.stream = Some(stream);
                        self.playing_since = None;
                        self.format = None;
                        self.on_connecting(false);
                        self.apply_sound();
                    }
                    Err(e) => eprintln!("try again: {e}"),
                }
            }
            _ => {}
        }
    }

    /// `endAndRest`: the console to rest mode, then the session ends.
    fn end_and_rest(&mut self) {
        let Some(stream) = self.stream.clone() else { return self.stop() };
        self.stopping = true;
        self.turning_off = true;
        self.turn_off_error = None;
        self.publish();
        std::thread::spawn(move || {
            if let Err(text) = stream.rest() {
                run_on_main(move || {
                    with_app(|app| {
                        app.turning_off = false;
                        app.turn_off_error = Some(text);
                        app.publish();
                    })
                });
            }
        });
    }

    /// The game is in the picture: playing, not restarting into another picture
    /// (`session.phase == .streaming`).
    fn streaming(&self) -> bool {
        self.playing_since.is_some() && self.switching_to.is_none()
    }

    /// A new network verdict (`onChange(of: session.netCheck)`). Bad Wi-Fi or a VPN in the way
    /// gets a small notice, and a VPN is named even on a great link. Any other advice waits in
    /// the bar's status for the person to bring the bar up.
    pub fn on_net_check(&mut self, check: NetCheck) {
        if self.streaming() {
            if check.fix == Fix::TurnOffVpn || check.grade == Grade::Poor {
                let symbol = if check.fix == Fix::TurnOffVpn { "network.badge.shield.half.filled" } else { "wifi.exclamationmark" };
                // Fewer pixels help with lost data and jitter, not with a slow answer.
                let light = matches!(check.fix, Fix::WifiBusy | Fix::DroppingData | Fix::Uneven) && self.quality() != "light";
                let mut text = advice(&check);
                if light {
                    text += &trf(" Or set Picture to %@.", &[&quality_title("light")]);
                }
                // The quick menu shows the advice too, but it may be closed before it's read:
                // the notice waits and comes up when the menu closes.
                if self.quick_open {
                    self.held_notice = Some((symbol, text));
                } else {
                    self.net_check = Some(check);
                    return self.show_toast(symbol, text);
                }
            } else {
                // A newer, better verdict replaces one still waiting.
                self.held_notice = None;
            }
        }
        self.net_check = Some(check);
        self.publish();
    }

    /// `tellFramegenBehind`: Smoother motion was asked for and this Mac can't make the frames in
    /// time; says why the game looks less smooth than promised, once per window.
    fn tell_framegen_behind(&mut self) {
        if self.stats.framegen_behind && !self.told_framegen && self.streaming() && !self.quick_open {
            self.told_framegen = true;
            self.show_toast("gauge.with.dots.needle.33percent", tr("Smoother motion paused. It’ll retry on its own."));
        }
    }

    /// The quick menu closed (`onChange(of: quickMenuOpen)`): one notice at a time, the held
    /// network one first; Smoother motion's stays untold and comes at the next chance. True when
    /// a notice was shown (and so published).
    fn quick_closed(&mut self) -> bool {
        if let Some((symbol, text)) = self.held_notice.take()
            && self.streaming()
        {
            self.show_toast(symbol, text);
            return true;
        }
        let told = self.told_framegen;
        self.tell_framegen_behind();
        told != self.told_framegen
    }

    /// Shows a notice for a few seconds; a newer one replaces it and restarts the clock.
    pub fn show_toast(&mut self, symbol: &'static str, text: String) {
        if std::env::var_os("RP_STATS_LOG").is_some() {
            eprintln!("event toast {text}");
        }
        self.toasts += 1;
        let id = self.toasts;
        self.toast = Some((id, symbol, text));
        self.publish();
        std::thread::spawn(move || {
            std::thread::sleep(TOAST_TIME);
            run_on_main(move || {
                with_app(|app| {
                    if app.toast.as_ref().is_some_and(|t| t.0 == id) {
                        app.toast = None;
                        app.publish();
                    }
                })
            });
        });
    }

    // MARK: What the overlay draws

    /// `overlay`: hands the overlay what to show now.
    pub fn publish(&mut self) {
        // Every way the quick menu closes comes through here.
        if std::mem::replace(&mut self.was_quick, self.quick_open) && !self.quick_open && self.quick_closed() {
            return;
        }
        // While full screen moves AppKit scales a snapshot of the window: nothing is drawn.
        if self.playing_since.is_none() || self.full_screen_moving {
            link::set_state(String::new());
            return;
        }
        let mut state = json!({ "bar": self.bar() });
        state["bar"]["windowControls"] = json!(true);
        if let Some(monitor) = self.overlay_monitor() {
            state["monitor"] = monitor;
        }
        if self.quick_open {
            state["quick"] = self.quick();
        }
        if let Some(to) = &self.switching_to {
            state["switching"] = json!({
                "title": trf("Switching to %@…", &[to]),
                "message": tr("Back in a few seconds. Your game keeps running."),
            });
        }
        // At the top while the quick menu owns the bottom.
        if let Some((id, symbol, text)) = &self.toast {
            state["toast"] = json!({ "id": id.to_string(), "symbol": symbol, "text": text, "top": self.quick_open });
        }
        let mut names = Vec::new();
        icons(&state, &mut names);
        symbols::ensure(names.iter().map(String::as_str));
        link::set_state(state.to_string());
    }

    fn status_text(&self) -> String {
        if self.turning_off {
            return tr("Turning off…");
        }
        self.turn_off_error.clone().unwrap_or_else(|| connection_status(self.net_check.as_ref(), self.stats.rtt_ms))
    }

    fn status_icon(&self) -> &'static str {
        if self.turning_off {
            return "power";
        }
        if self.turn_off_error.is_some() {
            return "exclamationmark.circle";
        }
        // `route?.symbol`: a LAN session is the home network's.
        if self.net_check.as_ref().is_some_and(|c| c.grade == Grade::Poor) { "exclamationmark.triangle" } else { "house" }
    }

    /// `quickMenuStatus`: the connection, and the route.
    fn quick_menu_status(&self) -> String {
        format!("{} · {}", connection_status(self.net_check.as_ref(), self.stats.rtt_ms), tr("Home network"))
    }

    fn sound_icon(&self) -> &'static str {
        let volume = self.volume();
        if self.muted() || volume == 0.0 {
            "speaker.slash.fill"
        } else if volume < 0.34 {
            "speaker.wave.1.fill"
        } else if volume < 0.67 {
            "speaker.wave.2.fill"
        } else {
            "speaker.wave.3.fill"
        }
    }

    /// `HUD.overlayBar`.
    fn bar(&self) -> Value {
        let s = &self.stats;
        let status = self.status_text();
        let advice = self.net_check.as_ref().map(advice);
        let detail = (fps(s) > 0 && s.rtt_ms.is_finite() && !self.turning_off && self.turn_off_error.is_none()
            && Some(&status) != advice.as_ref())
        .then(|| format!("{} ms · {} fps", s.rtt_ms.round() as i64, fps(s)));
        let battery = pad::battery().map(|b| {
            json!({
                "icon": battery_icon(b.level, b.charging),
                "text": percent(b.level),
                "low": battery_low(b.level, b.charging),
                "help": if b.charging { trf("%@ is charging", &[&b.name]) } else { trf("%@ battery", &[&b.name]) },
            })
        });
        let muted = self.muted();
        let chosen = {
            let v = self.volume();
            volume_steps().into_iter().enumerate().min_by(|a, b| (a.1 - v).abs().total_cmp(&(b.1 - v).abs())).map(|(i, _)| i)
        };
        let volume_menu = json!([
            { "items": [{ "id": "mute", "title": tr("Mute"), "checked": muted }] },
            { "title": tr("Volume"), "items": volume_steps().iter().enumerate().map(|(i, step)| json!({
                "id": format!("volume.{i}"), "title": format!("{step:.1}x"), "checked": Some(i) == chosen,
            })).collect::<Vec<_>>() },
        ]);
        let pinned = self.pinned();
        let buttons = json!([
            { "id": "sound", "icon": self.sound_icon(), "dim": muted, "menu": volume_menu,
              "help": if muted { tr("Game sound is off. Click to turn it on (⌃⌘M). Click and hold for volume.") }
                      else { tr("Click to mute game sound (⌃⌘M). Click and hold for volume.") } },
            { "id": "ps", "icon": "playstation.logo", "help": tr("Press the PS button on the console") },
            { "id": "menu", "icon": "square.grid.2x2.fill", "help": tr("Quick menu (⌘K)") },
            { "id": "pin", "icon": if pinned { "pin.fill" } else { "pin" },
              "help": if pinned { tr("The toolbar stays on screen. Click to let it hide.") } else { tr("Keep the toolbar on screen") } },
            { "id": "end", "icon": "xmark", "disabled": self.turning_off, "plain": true,
              "menu": [{ "items": [
                  { "id": "end.stop", "title": tr("Stop Playing") },
                  { "id": "end.rest", "title": trf("Stop and Turn Off %@", &[&self.name]) },
              ] }],
              "help": tr("Stop playing. Click and hold for more.") },
        ]);
        json!({
            // `hudShown`: pinned, the bar stays up over the quick menu too; not while switching.
            "shown": self.chrome_visible && (!self.quick_open || self.pinned()) && self.switching_to.is_none(),
            "status": { "icon": self.status_icon(), "text": status, "detail": detail, "help": tr("Connection details"),
                        "details": self.details() },
            "battery": battery,
            "buttons": buttons,
        })
    }

    /// `HUD.details`: `StreamDetails` as the overlay's panel.
    fn details(&self) -> Value {
        let s = &self.stats;
        let measured = fps(s) > 0 && s.rtt_ms.is_finite();
        let quality = self.quality();
        let qualities = json!([{ "items": QUALITIES.iter().map(|q| json!({
            "id": format!("quality.{q}"), "title": quality_title(q), "checked": *q == quality,
        })).collect::<Vec<_>>() }]);
        let mut blocks = vec![
            json!({ "card": { "rows": [
                { "label": tr("Picture"), "value": [{ "text": quality_title(&quality) }], "choices": qualities },
                { "label": tr("Resolution"), "value": [{ "text": self.format.clone().unwrap_or_else(|| "–".into()) }] },
            ] } }),
            json!({ "note": { "text": tr("Changing the picture pauses it for a few seconds. Your game keeps running.") } }),
        ];
        let frame_rate = if !measured {
            "–".to_owned()
        } else if s.fps_generated > 0.0 {
            trf("%lld fps · %lld made smoother", &[&fps(s), &(s.fps_generated.round() as u32)])
        } else {
            format!("{} fps", fps(s))
        };
        let delay = if measured {
            json!([{ "text": format!("{} ms", number(s.rtt_ms, 0)) }, { "text": quality_label(s.rtt_ms), "quiet": true }])
        } else {
            json!([{ "text": "–" }])
        };
        blocks.push(json!({ "card": { "rows": [
            { "label": tr("Connection"), "value": [{ "text": tr("Home network"), "icon": "house" }] },
            { "label": tr("Delay"), "value": delay },
            { "label": tr("Frame rate"), "value": [{ "text": frame_rate }] },
            { "label": tr("Data"), "value": [{ "text": if measured { format!("{} Mbps", number(s.mbps, 1)) } else { "–".into() } }] },
        ] } }));
        if let Some(check) = &self.net_check {
            blocks.push(json!({ "note": { "text": advice(check) } }));
        }
        let mut session = Vec::new();
        if let Some(b) = pad::battery() {
            session.push(json!({ "label": tr("Controller"), "value": [{ "text": b.name }] }));
            let mut value = vec![json!({ "text": percent(b.level) })];
            if b.charging {
                value.push(json!({ "text": tr("  Charging").trim(), "quiet": true }));
            }
            session.push(json!({ "label": tr("Battery"), "value": value }));
        }
        if let Some(since) = self.playing_since {
            session.push(json!({ "label": tr("Playing for"), "value": [{ "text": playing_time(since) }] }));
        }
        if !session.is_empty() {
            blocks.push(json!({ "card": { "rows": session } }));
        }
        json!(blocks)
    }

    /// `overlayQuick`: the quick menu.
    fn quick(&self) -> Value {
        let notice = self.turn_off_error.clone();
        let status = notice.clone().unwrap_or_else(|| {
            if self.turning_off { tr("Turning off…") } else { self.quick_menu_status() }
        });
        let muted = self.muted();
        let keyboard = self.keyboard_mouse();
        let quality = self.quality();
        let bitrate = self.bitrate();
        let picture = self.picture_menu(&quality, bitrate);
        // PS, Create and Options as on the pad, for a player with only a mouse.
        let buttons = json!([{ "tiles": true, "items": [
            { "id": "buttons.ps", "title": "PS", "icon": "playstation.logo", "caption": "PS", "keepsOpen": true },
            { "id": "buttons.create", "title": tr("Create"), "icon": "camera.viewfinder", "caption": "CREATE", "keepsOpen": true },
            { "id": "buttons.options", "title": tr("Options"), "icon": "line.3.horizontal", "caption": "OPTIONS", "keepsOpen": true },
        ] }]);
        let controls = json!([
            { "id": "resume", "title": tr("Resume"), "icon": "play.fill", "primary": true, "help": tr("Back to the game") },
            { "id": "q.sound", "title": if muted { tr("Sound Off") } else { tr("Sound On") },
              "icon": if muted { "speaker.slash.fill" } else { "speaker.wave.2.fill" }, "widest": tr("Sound Off"),
              "help": if muted { tr("Game sound is muted") } else { tr("Game sound is playing") }, "lead": 24 },
            { "id": "q.keyboard", "title": if keyboard { tr("Keyboard On") } else { tr("Keyboard Off") },
              "icon": "keyboard", "widest": tr("Keyboard Off"), "lead": 8,
              "help": if keyboard { tr("Keys and the mouse play the game. Option-Command gives the pointer back.") }
                      else { tr("Turn on to play with keys and the mouse") } },
            { "id": "q.picture", "title": tr("Picture"), "icon": "sparkles.tv", "lead": 8,
              "help": tr("Changing quality or HDR pauses the picture for a few seconds. Your game keeps running."),
              "menu": picture },
            { "id": "q.buttons", "title": tr("Buttons"), "icon": "gamecontroller.fill", "lead": 8,
              "help": tr("Press PS, Create or Options on the console"), "menu": buttons },
            { "id": "q.stop", "title": tr("Stop"), "icon": "stop.fill", "help": tr("Stop playing leaves the game running"),
              "menu": [{ "items": [
                  { "id": "end", "title": tr("Stop Playing"), "icon": "xmark" },
                  { "id": "end.rest", "title": trf("Stop and Turn Off %@", &[&self.name]), "icon": "power",
                    "enabled": !self.turning_off },
              ] }],
              "lead": 24 },
        ]);
        // With Keyboard on, which key is which PS5 button, beside the panel (`KeyGuide`). The
        // stick's four keys sit together; a button's several keys are a list.
        let guide = keyboard.then(|| {
            let rows: Vec<Value> = keys::GUIDE
                .iter()
                .map(|(button, icon, inputs)| {
                    let names: Vec<String> = inputs.iter().map(|k| tr(k)).collect();
                    json!({ "button": tr(button), "icon": icon, "inputs": names.join(if *button == "Move" { " " } else { ", " }) })
                })
                .collect();
            json!({
                "title": tr("Keys"),
                "subtitle": tr("Keyboard & Mouse"),
                "rows": rows,
                "footer": tr("Option-Command gives the pointer back"),
            })
        });
        json!({ "readout": self.readout(status, notice.is_some(), true), "controls": controls, "keys": guide })
    }

    /// The menu bar's Game menu (`StreamMenu` in CouchjetApp.swift), as `menubar` takes it.
    ///
    /// ponytail: Controller Feedback and Mute When in the Background aren't carried over yet
    /// (nothing here applies them); the microphone and Picture in Picture are shown off.
    pub fn game_menu(&self) -> Value {
        let picture = self.picture_menu(&self.quality(), self.bitrate());
        let part = |id: &str| {
            picture[0]["items"].as_array().and_then(|items| items.iter().find(|i| i["id"] == id)).cloned().unwrap_or(Value::Null)
        };
        let live = self.stream.is_some() && !self.turning_off;
        let v = self.volume();
        let chosen = volume_steps().into_iter().enumerate().min_by(|a, b| (a.1 - v).abs().total_cmp(&(b.1 - v).abs())).map(|(i, _)| i);
        json!([
            { "items": [
                { "id": "end", "title": tr("Stop Playing"), "key": ".", "enabled": !self.turning_off },
                { "id": "end.rest", "title": trf("Stop and Turn Off %@", &[&self.name]), "key": ".", "mods": ["cmd", "shift"],
                  "enabled": live },
            ] },
            { "items": [
                { "id": "mic", "title": tr("Turn On Microphone"), "key": "m", "mods": ["cmd", "shift"], "enabled": false },
                { "id": "feedback", "title": tr("Controller Feedback"), "submenu": controller_feedback() },
            ] },
            { "items": [part("picture.color"), part("picture.fit"), part("picture.enhancement"), part("picture.monitor")] },
            { "items": [
                { "id": "volume", "title": tr("Volume Settings"), "submenu": [{ "items":
                    volume_steps().iter().enumerate().map(|(i, step)| json!({
                        "id": format!("volume.{i}"), "title": format!("{step:.1}x"), "checked": Some(i) == chosen,
                    })).collect::<Vec<_>>() }] },
                { "id": "mute", "title": tr("Mute Game Sound"), "checked": self.muted(), "key": "m", "mods": ["cmd", "ctrl"] },
                toggle(&tr("Mute When in the Background"), settings::MUTE_IN_BACKGROUND, false),
            ] },
            { "items": [
                { "id": "menu", "title": tr("Quick Menu"), "key": "k", "enabled": self.playing_since.is_some() && self.switching_to.is_none() },
                { "id": "pip", "title": tr("Enter Picture in Picture"), "key": "p", "mods": ["cmd", "opt"], "enabled": false },
            ] },
        ])
    }

    /// QuickMenu.swift `pictureMenu`: one submenu per kind, from the settings as it opens.
    fn picture_menu(&self, quality: &str, bitrate: Option<i64>) -> Value {
        let (built_in, screen_hdr) = self.window.screen();
        let ps5 = self.stream.as_ref().is_some_and(|s| s.kind() == session::Kind::Ps5);
        let stream_hdr = self.format.as_deref().is_some_and(|f| f.ends_with("HDR"));
        let submenu = |id: &str, title: String, icon: Option<&str>, sections: Value| {
            json!({ "id": id, "title": title, "icon": icon, "submenu": sections })
        };
        let mut color_hdr = Vec::new();
        if ps5 && screen_hdr {
            color_hdr.push(json!({ "items": [toggle(&tr("Use HDR"), settings::HDR, true)] }));
        }
        color_hdr.extend(choices(settings::HDR_COLOR_RANGE, RANGES, Some(tr("Range"))));
        let mut sdr = choices(settings::COLOR_RANGE, RANGES, Some(tr("Range")));
        sdr.extend(choices(settings::COLOR_GAMUT, GAMUTS, Some(tr("Gamut"))));
        let mut enhance = Vec::new();
        // Sharpening only where it does something: the built-in display, SDR.
        if built_in && !stream_hdr {
            enhance.push(submenu("picture.sharpen", tr("Sharpening"), None, json!(choices(settings::SHARPEN, SHARPEN, None))));
        }
        enhance.extend([
            submenu("picture.filters", tr("Picture Filters"), None, json!([{ "items": [
                toggle(&tr("Smoother Skies and Shadows"), settings::DEBAND, false),
                toggle(&tr("Crisper Color Edges"), settings::CHROMA, false),
            ] }])),
            submenu("picture.superResolution", tr("Super Resolution"), None,
                    json!(choices(settings::SUPER_RESOLUTION, SUPER_RESOLUTION, None))),
            submenu("picture.superSampling", tr("Super Sampling"), None,
                    json!(choices(settings::SUPER_SAMPLING, SUPER_SAMPLING, None))),
        ]);
        json!([{ "items": [
            submenu("picture.quality", tr("Quality Settings"), Some("dial.medium"), json!([{ "items": QUALITIES.iter().map(|q| json!({
                "id": format!("quality.{q}"), "title": quality_title(q), "checked": *q == quality,
            })).collect::<Vec<_>>() }])),
            submenu("picture.bitrate", tr("Bitrate Settings"), Some("speedometer"), json!([{ "items": bitrate_choices().into_iter().map(|m| json!({
                "id": format!("bitrate.{}", m.map_or("auto".into(), |m| m.to_string())),
                "title": bitrate_title(m), "checked": m == bitrate,
            })).collect::<Vec<_>>() }])),
            submenu("picture.color", tr("Color"), Some("paintpalette"), json!([{ "items": [
                submenu("picture.sdr", "SDR".into(), None, json!(sdr)),
                submenu("picture.hdr", "HDR".into(), None, json!(color_hdr)),
            ] }])),
            submenu("picture.enhancement", tr("Enhancement"), Some("wand.and.stars"), json!([{ "items": enhance }])),
            submenu("picture.fit", tr("Picture Fit"), Some("aspectratio"), json!(choices(settings::PICTURE_FIT, FITS, None))),
            submenu("picture.monitor", tr("Performance Monitor"), Some("gauge.with.dots.needle.67percent"),
                    json!(choices(settings::PERFORMANCE_MONITOR, MONITORS, None))),
        ] }])
    }

    /// A choice or a switch of the Picture menu was made: stored, then applied as StreamView's
    /// settings observers do.
    fn set_setting(&mut self, key: &str, raw: &str) {
        store(key, raw);
        self.setting_changed(key);
    }

    /// `key` was just stored, here or in Settings: the game follows it now.
    pub fn setting_changed(&mut self, key: &str) {
        if STRING_KEYS.contains(&key) || key.starts_with("controls.") {
            pad::reload_options();
        }
        // Vibration and the triggers at their new level, now.
        if key == feedback::HAPTICS || key == feedback::TRIGGERS {
            if let Some(stream) = &self.stream {
                feedback::apply_session(stream.as_ref());
            }
            feedback::reapply();
        }
        if key == settings::HDR {
            self.follow_hdr_setting(settings::bool(key, true));
        }
        if [settings::MUTE_IN_BACKGROUND, settings::SOUND_MUTED, settings::SOUND_VOLUME].contains(&key) {
            self.apply_sound();
        }
        self.window.picture_changed();
        self.publish();
    }

    /// `followHDRSetting`: a live stream restarts into HDR, or out of it, when that changes what
    /// it shows.
    fn follow_hdr_setting(&mut self, on: bool) {
        let ps5 = self.stream.as_ref().is_some_and(|s| s.kind() == session::Kind::Ps5);
        let shows = on && ps5 && self.window.screen().1;
        if shows == self.asked_hdr {
            return;
        }
        self.quick_open = false;
        let mut picture = picture(&self.quality());
        picture.hdr = shows;
        let name = if on { "HDR".to_string() } else { tr("standard color") };
        if self.restart(picture, name) {
            self.asked_hdr = shows;
        } else {
            settings::set_bool(settings::HDR, !on);
        }
    }

    /// `overlayMonitor`: Performance Monitor in the style chosen.
    fn overlay_monitor(&self) -> Option<Value> {
        // Out of the quick menu's way.
        if self.quick_open {
            return None;
        }
        let s = &self.stats;
        match self.monitor() {
            Monitor::Off => None,
            Monitor::MetalHud => Some(self.metal_monitor()),
            Monitor::Minimal => Some(json!({ "minimal": {
                "mid": BAR_MID,
                "text": format!("{} fps · {} ms · {} Mbps", fps(s), s.rtt_ms.round() as i64, number(s.mbps, 1)),
            } })),
            Monitor::Detailed => {
                let mut readout = self.readout(self.quick_menu_status(), false, false);
                readout["top"] = json!((BAR_MID - 22.0).max(8.0));
                Some(json!({ "detailed": { "readout": readout } }))
            }
        }
    }

    /// `overlayReadout`: `StreamReadout`'s words and figures; with its table when `table`.
    fn readout(&self, status: String, failed: bool, table: bool) -> Value {
        let s = &self.stats;
        let measured = fps(s) > 0 && s.rtt_ms.is_finite();
        let value = |text: String| if measured { text } else { "–".to_owned() };
        let stage = |name: &str, ms: f32| {
            json!({ "name": tr(name), "ms": if measured { ms } else { 0.0 }, "text": value(format!("{} ms", number(ms, 1))) })
        };
        let mut readout = json!({
            "top": 0,
            "title": self.name,
            "status": status,
            "failed": failed,
            "headlines": [
                [tr("Frame rate"), value(fps(s).to_string()), "fps"],
                // The engine reports an unknown round trip as 0.
                [tr("Delay"), if s.rtt_ms > 0.0 { value(number(s.rtt_ms, 0)) } else { "–".into() }, "ms"],
                [tr("Data"), value(number(s.mbps, 1)), tr("Mbps")],
            ],
            "timing": tr("Time spent on each frame"),
            "stages": [stage("Receive", s.assembly_ms), stage("Prepare", s.decode_ms), stage("Display", s.glass_ms)],
        });
        if !table {
            return readout;
        }
        let row = |label: &str, value: String| json!({ "label": tr(label), "value": value });
        let mut rows = vec![
            row("Picture", self.format.clone().unwrap_or_else(|| "–".into())),
            row("Sent by console", value(format!("{} fps", s.fps_net.round() as u32))),
        ];
        if measured && s.fps_generated > 0.0 {
            rows.push(row("Made smoother", format!("{} fps", s.fps_generated.round() as u32)));
        }
        rows.extend([
            row("Data lost", value(format!("{}%", number(s.loss_pct, 1)))),
            row("Frames not shown", value(s.frames_dropped.to_string())),
            row("Lost on network", value(s.frames_lost_network.to_string())),
            row("Arrived late", value(s.frames_late.to_string())),
            row("Dropped at display", value(s.frames_dropped_display.to_string())),
        ]);
        if let Some(b) = pad::battery() {
            rows.push(json!({
                "label": tr("Controller"),
                "value": percent(b.level) + if b.charging { ", charging" } else { "" },
                "icon": battery_icon(b.level, b.charging),
                "alert": battery_low(b.level, b.charging),
            }));
        }
        if let Some(since) = self.playing_since {
            rows.push(row("Playing for", playing_time(since)));
        }
        readout["table"] = json!(rows);
        readout
    }

    /// `metalMonitor`: the Metal-style monitor.
    fn metal_monitor(&self) -> Value {
        let s = &self.stats;
        let rows = [
            [tr("Picture"), self.format.clone().unwrap_or_else(|| "–".into())],
            [tr("Network"), format!("{} fps · {} Mbps", s.fps_net.round() as u32, number(s.mbps, 1))],
            [tr("RTT"), format!("{:.1} ms", s.rtt_ms)],
            [tr("Receive"), format!("{:.1} ms", s.assembly_ms)],
            [tr("Decode"), format!("{:.1} ms", s.decode_ms)],
            [tr("Display"), format!("{:.1} ms", s.glass_ms)],
            [tr("Dropped"), format!("{} · {} {}", s.frames_dropped, tr("late"), s.frames_late)],
            [tr("Loss"), format!("{:.1}%", s.loss_pct)],
        ];
        let frame = if fps(s) > 0 { format!("{:.2} ms", 1000.0 / fps(s) as f64) } else { "– ms".into() };
        json!({ "metal": {
            "top": (BAR_MID - 22.0).max(8.0), "fps": fps(s), "frame": frame, "graph": self.fps_history, "rows": rows,
        } })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_and_numbers_match_streamview() {
        assert_eq!(playing_time(Instant::now()), "0:00");
        assert_eq!(battery_icon(0.5, false), "battery.50percent");
        assert!(battery_low(0.194, false) && !battery_low(0.196, false) && !battery_low(0.1, true));
        assert_eq!(volume_steps().first(), Some(&2.0));
        assert_eq!(volume_steps().len(), 20);
        assert_eq!(bitrate_choices().len(), 11);
        assert_eq!(picture("light").height, 540);
        assert!(picture("sharp").high_quality && !picture("balanced").high_quality);
    }
}
