//! The pages of Settings carried over: `PicturePage` (with `PictureOptionPickers`' rows),
//! `ControllerPage`, `ButtonsPage`, `SoundPage` and `LicensesPage`, word for word; and General,
//! this app's own, with `LanguagePage`'s choice in it.

use std::sync::OnceLock;

use super::form::{Choices, Popup, Rows, section};
use super::{Page, Settings, changed};
use crate::mac::common::open_url;
use crate::mac::data::backdrop::{self, Backdrop};
use crate::mac::pages::options::{self, FEEDBACK, FITS, GAMUTS, MONITORS, Options, QUALITIES, RANGES, SHARPEN, SUPER_RESOLUTION, SUPER_SAMPLING};
use crate::mac::settings::{self as s, bool, f64 as float, int, string};
use crate::overlay::theme::{RED, secondary};
use crate::tr::{system, tr, trf};

pub(super) fn show(ui: &mut egui::Ui, settings: &mut Settings, popup: &mut Option<Popup>) {
    match settings.page {
        Page::Account => account(ui, popup),
        Page::General => general(ui, settings, popup),
        Page::Picture => picture(ui, popup),
        Page::Controller => controller(ui, popup),
        Page::Buttons => buttons_page(ui, settings, popup),
        Page::Help => help(ui, popup),
        Page::Sound => sound(ui, popup),
        Page::Licenses => licenses(ui, settings, popup),
    }
}

/// A setting's choices as a pop-up lists them, each title in this app's language.
fn choices(options: Options) -> Choices {
    options
        .iter()
        .map(|(heading, cases)| (heading.map(tr), cases.iter().map(|(raw, name)| ((*raw).to_owned(), tr(name))).collect()))
        .collect()
}

fn plain(cases: &[(&str, String)]) -> Choices {
    vec![(None, cases.iter().map(|(raw, title)| ((*raw).to_owned(), title.clone())).collect())]
}

/// `OptionControls.picker`: a stored choice's row.
fn option(rows: &mut Rows, title: &str, key: &str, options: Options, note: Option<&str>) {
    let chosen = options::stored(key, options);
    rows.picker(title, note, key, &chosen, &choices(options));
}

fn switch(rows: &mut Rows, title: &str, note: &str, key: &str, default: bool) {
    flip(rows, &tr(title), &tr(note), key, default);
}

/// [`switch`] for one that isn't in the SwiftUI app's catalog: worded here, (English, Chinese).
fn own_switch(rows: &mut Rows, title: (&str, &str), note: (&str, &str), key: &str, default: bool) {
    flip(rows, &system(title.0, title.1), &system(note.0, note.1), key, default);
}

/// A stored switch; a game being played follows it when flipped.
fn flip(rows: &mut Rows, title: &str, note: &str, key: &str, default: bool) {
    if rows.toggle(title, note, key, default) {
        changed(key);
    }
}

// MARK: Picture

fn picture(ui: &mut egui::Ui, popup: &mut Option<Popup>) {
    let quality = string(s::QUALITY, "auto");
    let manual = bool(s::BITRATE_MANUAL, false);
    let mbps = int(s::BITRATE_MBPS, 15).clamp(5, 50);
    section(ui, None, None, popup, |rows| {
        let note = tr(match quality.as_str() {
            "sharp" => "The clearest picture. Needs strong Wi-Fi, or it may freeze or stutter.",
            "balanced" => "Almost as clear, and more steady on ordinary Wi-Fi.",
            "light" => "Blurrier, but keeps playing when Wi-Fi is weak or busy.",
            _ => "Picks what looks best on your screen. Good for most people.",
        });
        let qualities: Vec<(&str, String)> = QUALITIES.iter().map(|q| (*q, options::quality_title(q))).collect();
        rows.picker(&tr("Picture"), Some(&note), s::QUALITY, &quality, &plain(&qualities));
        let rates = [("60", tr("60 frames a second")), ("30", tr("30 frames a second"))];
        rows.picker(
            &tr("Frame rate"),
            Some(&tr("60 looks smoother. Changes apply the next time you play.")),
            s::FRAME_RATE,
            &int(s::FRAME_RATE, 60).to_string(),
            &plain(&rates),
        );
        // Streaming Codec over its two settings: HEVC HDR is HDR on, AVC is H.264 with HDR off.
        let codec = if bool(s::HDR, true) {
            "hevcHDR"
        } else if bool(s::H264, false) {
            "avc"
        } else {
            "hevc"
        };
        let codecs = [("avc", "AVC".to_owned()), ("hevc", "HEVC".to_owned()), ("hevcHDR", "HEVC HDR".to_owned())];
        let before = rows.popup.is_some();
        rows.picker(
            &tr("Streaming Codec"),
            Some(&tr("HEVC looks clearer than AVC at the same bitrate. HEVC HDR needs an HDR screen, and a PS4 always sends AVC. Changes apply the next time you play.")),
            "codec",
            codec,
            &plain(&codecs),
        );
        // Its choices are `codec:<name>`, not a stored key's.
        if !before && let Some(p) = rows.popup.as_mut() {
            for row in &mut p.rows {
                if let Some(name) = row.0.strip_prefix("set:codec:") {
                    row.0 = format!("codec:{name}");
                }
            }
        }
        let bitrate_note = if manual {
            let overrides = if quality == "sharp" { tr(" It replaces the extra bitrate of Sharp.") } else { String::new() };
            trf(
                "Asks for %lld Mbps whatever the Picture setting says, which still sets the size.%@ A console sends less than it is asked, and a weak connection steps it down. Changes apply the next time you play.",
                &[&mbps, &overrides],
            )
        } else {
            tr("Uses the bitrate of the Picture setting.")
        };
        let modes = [("false", tr("Automatic")), ("true", tr("Manual"))];
        rows.picker(&tr("Bitrate"), Some(&bitrate_note), s::BITRATE_MANUAL, &manual.to_string(), &plain(&modes));
        if manual
            && let Some(v) = rows.slider(&tr("Manual bitrate"), "bitrate", mbps as f64, (5.0, 50.0), 5.0, "5", "50 Mbps", true)
        {
            s::set_int(s::BITRATE_MBPS, v as i64);
            changed(s::BITRATE_MBPS);
        }
        // `LatencyMode`, Automatic first; Lowest Latency is the default.
        let latency = int(s::LATENCY_MODE, 0);
        let latency_note = tr(match latency {
            3 => "Plays as soon as the connection allows: no delay while it is steady, up to 100 ms while Wi-Fi hiccups.",
            1 => "Plays 50 ms behind, which hides most Wi-Fi hiccups.",
            2 => "Plays 100 ms behind, which hides nearly all Wi-Fi hiccups. Better for slower games.",
            _ => "Shows each frame as soon as it arrives. Wi-Fi hiccups show as stutters.",
        });
        let modes = [("3", tr("Automatic")), ("0", tr("Lowest Latency")), ("1", tr("Balanced")), ("2", tr("Smoothest"))];
        rows.picker(&tr("Latency Mode"), Some(&latency_note), s::LATENCY_MODE, &latency.to_string(), &plain(&modes));
        let monitor_note = match int(s::PERFORMANCE_MONITOR, 0) {
            1 => Some(tr("Frame rate, delay and data in a line at the corner of the game.")),
            2 => Some(tr("The quick menu's readout, with the time spent on each frame, kept at the corner.")),
            3 => Some(tr("A panel in the style of Apple's Metal HUD: frame rate, each frame's time by stage, and a graph of the last minute.")),
            _ => None,
        };
        option(rows, &tr("Performance Monitor"), s::PERFORMANCE_MONITOR, MONITORS, monitor_note.as_deref());
    });
    section(ui, None, None, popup, |rows| {
        let fit = options::stored(s::PICTURE_FIT, FITS);
        let note = match fit.as_str() {
            "fit" => tr("Shows the whole picture. Black bars fill the rest of the screen."),
            "fill" => tr("Fills the screen and trims the edges of the picture."),
            "safeZoom" => tr("Enlarges the picture to hide most of the bars, but keeps scores and maps on screen."),
            shape => trf("Trims the sides of the picture to %@ and shows the rest whole, for a screen of that shape.", &[&shape]),
        };
        option(rows, &tr("Picture Fit"), s::PICTURE_FIT, FITS, Some(&note));
    });
    section(
        ui,
        Some(&tr("Color")),
        Some(&tr("Automatic and Standard show the picture as the console sends it. Change the range only if blacks look grey or shadows lose detail. Wider gamuts make colors more saturated.")),
        popup,
        |rows| {
            option(rows, &tr("SDR Range"), s::COLOR_RANGE, RANGES, None);
            option(rows, &tr("Gamut"), s::COLOR_GAMUT, GAMUTS, None);
            switch(
                rows,
                "Use HDR",
                "Brighter highlights and richer color on an HDR screen. Sharpening, Super Resolution and Super Sampling apply to SDR only.",
                s::HDR,
                true,
            );
            option(rows, &tr("HDR Range"), s::HDR_COLOR_RANGE, RANGES, None);
        },
    );
    section(
        ui,
        Some(&tr("Enhancement")),
        Some(&tr("Super Resolution and Super Sampling use MetalFX for a sharper enlarged picture, at the cost of GPU time; HDR pictures are not enlarged.")),
        popup,
        |rows| {
            // Crisper edges and text, on this Mac's own screen only.
            if screens().iter().any(|s| s.0) {
                option(rows, &tr("Sharpening"), s::SHARPEN, SHARPEN, None);
            }
            switch(rows, "Smoother Skies and Shadows", "Smooths the stepped bands a compressed picture leaves in skies and shadows.", s::DEBAND, false);
            switch(rows, "Crisper Color Edges", "Filters the picture's color more finely, for crisper colored text and icons.", s::CHROMA, false);
            own_switch(
                rows,
                ("Vertical Sync", "垂直同步"),
                (
                    "Each picture waits for the display's next refresh: no tearing, but about 8 ms later on a 120 Hz display.",
                    "每帧画面等显示器下一次刷新再显示：不会撕裂，但在 120 Hz 显示器上大约晚 8 毫秒。",
                ),
                s::VSYNC,
                false,
            );
            option(rows, &tr("Super Resolution"), s::SUPER_RESOLUTION, SUPER_RESOLUTION, None);
            option(rows, &tr("Super Sampling"), s::SUPER_SAMPLING, SUPER_SAMPLING, None);
            let displays = screens();
            if displays.iter().any(|s| s.2 >= 60) {
                let note = system(
                    "Interpolate 30 fps games up to 60 fps, in SDR and HDR. Adds input latency.",
                    "将 30 帧游戏补至最高 60 帧，SDR 与 HDR 均可，会增加操作延迟。",
                );
                flip(rows, &tr("Smoother motion"), &note, s::GENERATED_FRAMES, false);
                if bool(s::GENERATED_FRAMES, false) && displays.iter().any(|s| s.2 >= 120) {
                    own_switch(
                        rows,
                        ("Up to 120 fps (experimental)", "最高 120 帧（实验性）"),
                        (
                            "Interpolate 60 fps games on 120 Hz displays. Fast motion may distort fine details.",
                            "在 120 Hz 屏幕上为 60 帧游戏插帧。快速移动时细节可能失真。",
                        ),
                        s::HIGH_RATE,
                        false,
                    );
                }
            }
        },
    );
    // ponytail: the Connection section's speed check isn't carried over yet.
}

// MARK: General

/// Not a page of the SwiftUI app's: the app and its windows, once at the end of Picture.
fn general(ui: &mut egui::Ui, settings: &Settings, popup: &mut Option<Popup>) {
    section(ui, None, None, popup, |rows| {
        language(rows, &settings.launched);
        // The rest isn't in the SwiftUI app's catalog: worded here.
        let modes = [("auto", system("Automatic", "自动")), ("light", system("Light", "浅色")), ("dark", system("Dark", "深色"))];
        let note = system(
            "PPLAY's own windows. Automatic follows the system. What is shown over a game stays dark.",
            "PPLAY 各个窗口的颜色。“自动”跟随系统。游戏画面上的菜单始终为深色。",
        );
        rows.picker(&system("Appearance", "外观"), Some(&note), s::APPEARANCE, &s::string(s::APPEARANCE, "dark"), &plain(&modes));
        let looks: Vec<_> = options::looks().into_iter().map(|(id, title, _)| (id, title)).collect();
        let note = system(
            "Behind every console without a background of its own. Automatic picks one each time PPLAY opens. The button at the main window's top right sets a console's own, a picture or video of yours too.",
            "用于没有单独设置背景的主机。“自动”每次打开 PPLAY 时随机选一种。主窗口右上角的按钮可以为每台主机单独设置，也可以用自己的图片或视频。",
        );
        rows.picker(&system("Background", "背景"), Some(&note), s::BACKDROP, &s::string(s::BACKDROP, "auto"), &plain(&looks));
        let title = system("Blend the Sidebar with the Background", "侧边栏与背景融合");
        let note = system("The background goes on under the main window's sidebar, which turns to frosted glass. Off, the sidebar is a plain grey.", "背景延伸到主窗口侧边栏的下面，侧边栏变为磨砂玻璃。关闭后侧边栏为单独的灰色。");
        if rows.toggle(&title, &note, s::SIDEBAR_BLEND, false) {
            crate::mac::library::redraw();
        }
        // The person's own, each console's, whether it is what shows there or not.
        for (id, console) in crate::mac::library::names() {
            let b = Backdrop::load(&id);
            if b.path().is_none() {
                continue;
            }
            let kind = if b.movie { system("video", "自定义视频") } else { system("picture", "自定义图片") };
            let note = system(&format!("{console}'s {kind}. Deleting it leaves the original file alone."), &format!("{console} 的{kind}。删除后不影响原文件。"));
            let small = crate::mac::gloss::thumbnail(rows.ctx(), &b);
            if rows.picture(small, &b.title(), &note, &system("Delete", "删除")) && backdrop::delete(&id) {
                crate::mac::library::redraw();
                rows.ctx().request_repaint();
            }
        }
    });
    section(ui, None, None, popup, |rows| {
        // ponytail: Picture in Picture isn't carried over to the game window yet; the setting is kept.
        switch(
            rows,
            "Picture in Picture",
            "When you switch to another app, the game keeps playing in a small window on top, and your controller still works. Option-Command-P does it anytime.",
            s::PICTURE_IN_PICTURE,
            false,
        );
    });
    section(ui, Some(&tr("Game Window")), None, popup, |rows| {
        switch(rows, "Quick Launch", "With a default console, PPlayer opens straight into its game. The main window shows when the game closes.", s::QUICK_LAUNCH, true);
        switch(rows, "Start in Full Screen", "The game fills the screen as soon as its picture arrives.", s::AUTO_FULL_SCREEN, false);
        switch(rows, "Hide the Main Window While Playing", "It comes back when the game window closes.", s::HIDE_LIBRARY, true);
        own_switch(
            rows,
            ("Center the Game Window on the Main Window", "游戏窗口与主窗口居中对齐"),
            (
                "The game window opens centered on the main window, and when the game closes the main window comes back centered where the game window was. Off, the game window opens in the middle of the display you are working on.",
                "游戏窗口以主窗口为中心打开；关闭游戏时，主窗口回到游戏窗口的中心位置。关闭此项后，游戏窗口在你当前操作的显示器中央打开。",
            ),
            s::CENTER_ON_MAIN_WINDOW,
            true,
        );
        switch(
            rows,
            "Remember Window Position",
            "The main window opens where you last left it, on the same display. If that display isn’t connected, it opens on the main one.",
            s::REMEMBER_WINDOW_PLACE,
            true,
        );
        own_switch(
            rows,
            ("Quit When the Main Window Closes", "关闭主窗口时退出应用"),
            (
                "PPLAY quits instead of staying open in the Dock. Not while a game is open.",
                "PPLAY 直接退出，不在程序坞中驻留。游戏进行中时不会退出。",
            ),
            s::QUIT_WITH_MAIN_WINDOW,
            true,
        );
    });
}

/// Each screen: built in, its name, its fastest refresh.
fn screens() -> Vec<(bool, String, isize)> {
    use objc2_foundation::{NSNumber, NSString};
    let Some(mtm) = objc2::MainThreadMarker::new() else { return Vec::new() };
    objc2_app_kit::NSScreen::screens(mtm)
        .iter()
        .map(|screen| {
            let number = screen.deviceDescription().objectForKey(&NSString::from_str("NSScreenNumber"));
            let built_in = number
                .and_then(|n| n.downcast::<NSNumber>().ok())
                .is_some_and(|n| objc2_core_graphics::CGDisplayIsBuiltin(n.unsignedIntValue()));
            (built_in, screen.localizedName().to_string(), screen.maximumFramesPerSecond())
        })
        .collect()
}

// MARK: Controller

fn controller(ui: &mut egui::Ui, popup: &mut Option<Popup>) {
    use crate::mac::controller::{feedback, pad};
    // The pad's coming and going, its charge and the checks' progress are read each frame.
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
    let status = pad::status();
    section(ui, None, None, popup, |rows| {
        let Some((name, dual_sense)) = &status else {
            let note = tr("Turn it on. For a new controller, hold PS + Create (PS + Share on a DualShock 4) until the light flashes, then choose it in Bluetooth settings.");
            if rows.status("gamecontroller", true, &tr("No controller connected"), &note, Some(&tr("Bluetooth Settings…")), None) {
                open_url("x-apple.systempreferences:com.apple.BluetoothSettings");
            }
            return;
        };
        let battery = pad::battery();
        let note = if battery.as_ref().is_some_and(|b| b.charging) {
            tr("Charging")
        } else if *dual_sense {
            tr("Ready")
        } else {
            tr("Ready · Some features need a DualSense")
        };
        // `BatteryGauge`: the figure, and the glyph red only when it runs low.
        let charge = battery.map(|b| (b.percent(), b.symbol(), if b.is_low() { RED } else { secondary() }));
        rows.status("gamecontroller.fill", false, name, &note, None, charge);
    });
    let Some((_, dual_sense)) = status else { return };
    section(ui, None, None, popup, |rows| {
        // The same choices as the Game menu (`ControllerOptionPickers`).
        let rumble = feedback::level_raw(feedback::HAPTICS, feedback::VIBRATION_STRENGTH);
        rows.picker(&tr("Vibration Feedback"), None, "feedback.rumble", &rumble, &choices(FEEDBACK));
        if dual_sense {
            let triggers = feedback::level_raw(feedback::TRIGGERS, feedback::TRIGGER_STRENGTH);
            rows.picker(&tr("Trigger Feedback"), None, "feedback.triggers", &triggers, &choices(FEEDBACK));
        }
        let gyro = options::stored(pad::GYRO, options::GYRO);
        let gyro_note = tr(match gyro.as_str() {
            "off" => "The console gets no motion, as if the controller had no sensors.",
            "corrected" => "The same, less the drift measured by Gyroscope Calibration, so a still controller reads still.",
            _ => "Games that aim or steer by tilting the controller get its motion as it is.",
        });
        option(rows, &tr("Gyroscope Feedback"), pad::GYRO, options::GYRO, Some(&gyro_note));
        if rows.button(&tr("Gyroscope Calibration…"))
            && let Some(mtm) = objc2::MainThreadMarker::new()
        {
            crate::mac::calibration::open(mtm);
        }
        let touchpad = options::stored(pad::TOUCHPAD, options::TOUCHPAD);
        let touchpad_note = tr(if touchpad == "pressOnly" {
            "Only a press of the touchpad reaches the game, so a resting thumb moves nothing."
        } else {
            "Swipes and presses reach the game."
        });
        option(rows, &tr("Touchpad Feedback"), pad::TOUCHPAD, options::TOUCHPAD, Some(&touchpad_note));
        let stick = options::stored(pad::STICK, options::STICK);
        let stick_note = tr(if stick == "zeroing" {
            "A stick near its centre reads as centred, so a worn stick doesn't creep. The drift check's own measure wins where it has one."
        } else {
            "Every movement of the sticks reaches the game."
        });
        option(rows, &tr("Stick Correction"), pad::STICK, options::STICK, Some(&stick_note));
        if dual_sense {
            if crate::mac::settings::bool(feedback::TRIGGERS, true) {
                trigger_check(rows);
            }
        } else {
            // Said rather than hidden, so nobody looks for a switch that isn't there.
            rows.actions(
                &tr("Triggers that push back"),
                Some(&tr("This controller can’t do it: L2 and R2 won’t get stiffer or click in games. It needs a PS5 controller.")),
                &[],
            );
        }
    });
    section(ui, None, None, popup, drift_check);
}

/// `TriggerCheck`: "Feel the triggers".
fn trigger_check(rows: &mut Rows) {
    use crate::mac::controller::feedback;
    let check = feedback::trigger_check();
    let title = tr(if check.checking { "Press both triggers now" } else { "Feel the triggers" });
    let note = match check.responded {
        Some(false) => tr("The triggers didn’t respond. Connect the controller with a USB‑C cable, then try again."),
        Some(true) if check.checking => tr("The right trigger clicks, the left one pushes back."),
        _ => tr("Tightens both triggers for a few seconds, so you know they work."),
    };
    let playing = crate::mac::playing();
    if rows.actions(&title, Some(&note), &[(&tr("Try"), !check.checking && !playing)]).is_some() {
        feedback::check_triggers(playing);
    }
}

/// `DriftCheck`: "Check if a stick moves by itself", and what the last check found.
fn drift_check(rows: &mut Rows) {
    use crate::mac::controller::pad;
    let check = pad::drift_check();
    let (left, right, model) = pad::saved_deadzone();
    let fixed: Vec<(String, f32)> = [(tr("left"), left), (tr("right"), right)].into_iter().filter(|f| f.1 > 0.0).collect();
    let note = if check.checking {
        None
    } else if check.was_touched() {
        let kept = if fixed.is_empty() { String::new() } else { tr(" Your earlier fix stays on.") };
        Some(trf("A stick was far off center. Let go of both sticks and check again. If it keeps happening, the stick needs cleaning or a repair.%@", &[&kept]))
    } else if fixed.is_empty() {
        Some(if check.drift.is_some() {
            tr("Both sticks rest at center. Nothing to fix.")
        } else {
            tr("Finds a stick that drifts and makes games ignore it.")
        })
    } else {
        let on = model.map_or(String::new(), |m| trf(" on every %@", &[&m]));
        let capped = fixed.iter().any(|f| f.1 >= pad::MAX_DEADZONE);
        let mut lines: Vec<String> = fixed
            .iter()
            .map(|(stick, dz)| {
                if *dz >= pad::MAX_DEADZONE {
                    trf(
                        "PPlayer ignores the first 30%% of the %@ stick’s travel%@, which may not stop all of the movement. Cleaning around the stick or a repair usually fixes it.",
                        &[stick, &on],
                    )
                } else {
                    trf("PPlayer ignores tiny movements of the %@ stick%@ (up to %@ of a push).", &[stick, &on, &format!("{}%", (dz * 100.0).round())])
                }
            })
            .collect();
        if !capped {
            lines.push(tr("If games still move on their own, check again."));
        }
        Some(lines.join(" "))
    };
    let title = tr(if check.checking { "Let go of both sticks…" } else { "Check if a stick moves by itself" });
    let (fix_off, check_title) = (tr("Turn Off Fix"), tr("Check"));
    let mut buttons = Vec::new();
    if !fixed.is_empty() && !check.checking {
        buttons.push((fix_off.as_str(), true));
    }
    buttons.push((check_title.as_str(), !check.checking));
    match rows.actions(&title, note.as_deref(), &buttons) {
        Some(i) if buttons[i].0 == fix_off => pad::reset_deadzone(),
        Some(_) => pad::check_drift(),
        None => {}
    }
}

// MARK: Buttons

/// `ButtonsPage`: what each button of a kind of controller does in games.
// ponytail: Keyboard & Mouse isn't offered; keyboard and mouse play isn't carried over.
fn buttons_page(ui: &mut egui::Ui, settings: &Settings, popup: &mut Option<Popup>) {
    use crate::mac::controller::{buttons as b, pad};
    let kind = settings.kind.clone().unwrap_or_else(|| pad::primary_kind().unwrap_or("dualSense").to_owned());
    let mut map = b::saved(&kind);
    let kinds = plain(&b::KINDS.iter().map(|k| (*k, b::kind_title(k))).collect::<Vec<_>>());
    section(ui, None, None, popup, |rows| {
        let note = tr("Choose what each button does in games. PPlayer’s menus keep the usual buttons.");
        rows.picker(&tr("Controller"), Some(&note), "buttons.kind", &kind, &kinds);
    });
    let targets = plain(&b::TARGETS.iter().map(|t| (t.0, b::target_title(t.0))).collect::<Vec<_>>());
    let row = |rows: &mut Rows, map: &b::Map, button: &str| {
        let target = map.get(button);
        let standard = b::standard(button);
        let note = (target != standard).then(|| {
            if standard == "off" { tr("Does nothing by default.") } else { trf("Normally %@.", &[&b::target_title(standard)]) }
        });
        rows.picker(&b::name(&kind, button), note.as_deref(), &format!("buttons.{kind}.{button}"), target, &targets);
    };
    let all = b::buttons(&kind);
    let mut save = false;
    section(ui, None, None, popup, |rows| {
        if kind == "xbox" || kind == "other" {
            let on = map.nintendo();
            let note = tr("Swaps A with B and X with Y, for controllers with A on the right.");
            if rows.switch(&tr("Nintendo layout"), &note, "buttons.nintendo", on) {
                map.set_nintendo(!on);
                save = true;
            }
        }
        for button in all.iter().filter(|b| !b::PADDLES.contains(b)) {
            row(rows, &map, button);
        }
    });
    if all.iter().any(|b| b::PADDLES.contains(b)) {
        section(ui, Some(&tr("Elite paddles")), None, popup, |rows| {
            for button in b::PADDLES {
                row(rows, &map, button);
            }
        });
    }
    section(ui, None, None, popup, |rows| {
        if rows.button_if(&tr("Reset to Default"), !map.is_standard()) {
            map = b::Map::default();
            save = true;
        }
    });
    if save {
        b::save(&kind, &map);
        changed(&b::key(&kind));
    }
}

// MARK: Help

/// `HelpPage`: Report a problem, Copy Report. "Copied" for 4 s after a copy.
fn help(ui: &mut egui::Ui, popup: &mut Option<Popup>) {
    let id = egui::Id::unique("report copied");
    let now = ui.input(|i| i.time);
    let copied_at = ui.ctx().data(|d| d.get_temp::<f64>(id)).filter(|t| now - t < 4.0);
    if let Some(at) = copied_at {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64((4.0 - (now - at)).max(0.0)));
    }
    let note = if copied_at.is_some() {
        tr("Copied. Paste it into your report.")
    } else {
        trf(
            "Copies the app and system versions, this %@’s model, your controller types, your picture and control settings, your console’s model and system software, the last minute of your last game’s log, and the last crash report if PPlayer crashed in the past 30 days. Your console’s name, network addresses and keys are left out.",
            &[&"Mac"],
        )
    };
    let mut copy = false;
    section(ui, None, None, popup, |rows| {
        copy = rows.actions(&tr("Report a problem"), Some(&note), &[(&tr("Copy Report"), true)]).is_some();
        own_switch(
            rows,
            ("Stutter Log", "卡顿日志"),
            (
                "Writes each second that stuttered, with its network figures, to ~/.config/pplay/log/stutter.log. Numbers only: no names or addresses.",
                "把每一秒卡顿及当时的网络数据写入 ~/.config/pplay/log/stutter.log。只有数字，不含名称和地址。",
            ),
            s::STUTTER_LOG,
            true,
        );
    });
    if copy {
        crate::mac::report::copy(crate::mac::library::secrets());
        ui.ctx().data_mut(|d| d.insert_temp(id, now));
    }
}

// MARK: PlayStation Network

/// `AccountPage`: who is signed in, with Sign In or Sign Out; the consoles set up here, each
/// with Play; and the network check.
fn account(ui: &mut egui::Ui, popup: &mut Option<Popup>) {
    use crate::mac::ui::{self, BODY, BOLD, paint_symbol};
    use egui::{Color32, pos2, vec2};
    let shown = crate::mac::psn::account_shown();
    let width = ui.available_width();
    let wrap = (width - 80.0).min(460.0);
    let name = match &shown {
        Some(Some(name)) => name.clone(),
        _ => tr("PlayStation Network"),
    };
    let title = ui::text(ui, &name, 22.0, BOLD, crate::overlay::theme::ink(), wrap);
    let words = match shown {
        Some(_) => trf("Signed in to PlayStation Network. PPlayer uses your account to set up a PlayStation on this %@.", &[&"Mac"]),
        None => trf("Sign in to set up a PlayStation on this %@. Your password goes to Sony, not to PPlayer.", &[&"Mac"]),
    };
    let words = ui::galley(ui, &words, BODY, 400.0, secondary(), wrap);
    let again = matches!(shown, Some(None)).then(|| ui::galley(ui, &tr("Sign in again once to show your PlayStation Network name here."), 12.0, 400.0, secondary(), wrap));
    // Its buttons: Sign In alone; or Sign In Again and Sign Out; or Sign Out.
    let buttons: Vec<(String, bool)> = match shown {
        None => vec![(tr("Sign In…"), true)],
        Some(None) => vec![(tr("Sign In Again…"), false), (tr("Sign Out"), false)],
        Some(Some(_)) => vec![(tr("Sign Out"), false)],
    };
    let titles: Vec<&str> = buttons.iter().map(|(t, _)| t.as_str()).collect();
    let size = ui::button_size(ui, &titles);
    let height = 12.0 + 64.0 + 8.0 + title.size().y + 8.0 + words.size().y + again.as_ref().map_or(0.0, |a| 8.0 + a.size().y) + 14.0 + size.y + 12.0;
    let (block, _) = ui.allocate_exact_size(vec2(width, height), egui::Sense::hover());
    let painter = ui.painter().clone();
    let mid = block.center().x;
    let mut y = block.top() + 12.0;
    // `AccountBadge`: the PlayStation mark on PSN blue.
    painter.circle_filled(pos2(mid, y + 32.0), 32.0, super::Page::Account.tint());
    paint_symbol(ui, "playstation.logo", 28.0, ui::SYMBOL_SEMIBOLD, pos2(mid, y + 32.0), Color32::WHITE);
    y += 64.0 + 8.0;
    painter.galley(pos2(mid - title.size().x / 2.0, y), title.clone(), Color32::WHITE);
    y += title.size().y + 8.0;
    ui::centred(&painter, &words, mid, y);
    y += words.size().y;
    if let Some(again) = again {
        y += 8.0;
        ui::centred(&painter, &again, mid, y);
        y += again.size().y;
    }
    y += 14.0;
    let total = buttons.len() as f32 * size.x + (buttons.len() as f32 - 1.0) * 12.0;
    let mut x = mid - total / 2.0;
    for (title, _) in &buttons {
        let at = egui::Rect::from_min_size(pos2(x, y), size);
        x += size.x + 12.0;
        // Sign In is the page's one prominent button, as `glassProminentButton`.
        if ui::capsule(ui, at, title, shown.is_none(), 1.0, true) {
            if *title == tr("Sign Out") {
                crate::mac::psn::sign_out();
            } else {
                super::sign_in();
            }
        }
    }
    ui.add_space(8.0);

    let paired = crate::mac::library::paired();
    let header = trf("Set up on this %@", &[&"Mac"]);
    let playing = crate::mac::playing();
    let mut play = None;
    section(ui, Some(&header), None, popup, |rows| {
        if paired.is_empty() {
            rows.words(&tr("None yet. Set one up from the library."), secondary());
        }
        for (id, name, line) in &paired {
            // ponytail: no Show Game or context menu (Set Up Again, Remove) here yet; the
            // library has both.
            if rows.actions(name, Some(line), &[(&tr("Play"), !playing)]).is_some() {
                play = Some(id.clone());
            }
        }
    });
    if let Some(id) = play {
        // `leave`: Settings goes, the game comes.
        super::close();
        crate::mac::library::play_from_settings(&id);
    }

    // `NetworkCheckSection`: a few seconds off the main thread; the answer stays for the page.
    let checking = egui::Id::unique("network checking");
    let answer = egui::Id::unique("network answer");
    let busy = ui.ctx().data(|d| d.get_temp::<bool>(checking)).unwrap_or(false);
    let result = ui.ctx().data(|d| d.get_temp::<String>(answer));
    let mut check = false;
    section(ui, None, None, popup, |rows| {
        let title = if busy { tr("Checking…") } else { tr("Check Network for Internet Play") };
        check = rows.button_if(&title, !busy);
        if let Some(result) = &result {
            rows.words(result, secondary());
        }
    });
    if check {
        let ctx = ui.ctx().clone();
        ctx.data_mut(|d| d.insert_temp(checking, true));
        std::thread::spawn(move || {
            let found = crate::mac::psn::check_network();
            ctx.data_mut(|d| {
                d.insert_temp(answer, found);
                d.insert_temp(checking, false);
            });
            ctx.request_repaint();
        });
    }
}

// MARK: Sound

fn sound(ui: &mut egui::Ui, popup: &mut Option<Popup>) {
    let muted = bool(s::SOUND_MUTED, false);
    section(ui, None, None, popup, |rows| {
        let volume = float(s::SOUND_VOLUME, 1.0);
        // `GameVolume.max`: above 1 is louder than the console sends.
        if let Some(v) = rows.slider(&tr("Game volume"), "volume", volume, (0.0, 2.0), 0.0, "sf:speaker.fill", "sf:speaker.wave.3.fill", !muted) {
            s::set_f64(s::SOUND_VOLUME, v);
            changed(s::SOUND_VOLUME);
        }
        flip(rows, &tr("Mute game sound"), &trf("Silences the game on this %@ only.", &[&"Mac"]), s::SOUND_MUTED, false);
        switch(rows, "Mute When in the Background", "The game goes quiet while another app is in front, and comes back with PPlayer.", s::MUTE_IN_BACKGROUND, false);
        // ponytail: no chime yet; the setting is kept for when it comes.
        switch(rows, "Play a sound on connect and disconnect", "A short chime when a game starts or ends.", s::CHIMES, true);
    });
    // ponytail: voice chat isn't carried over: the stream doesn't send the microphone yet, so its
    // switch and the permission question stay out.
}

/// `AppLanguage`: the system's, or one picked here, each in its own words. It takes effect as the
/// app next opens; until then a row offers to do that now. `launched`: what this launch shows.
fn language(rows: &mut Rows, launched: &str) {
    let languages = [("", tr("Same as System")), ("en", "English".to_owned()), ("zh-Hans", "简体中文".to_owned())];
    let among = |stored: &str| languages.iter().skip(1).find(|(code, _)| stored.starts_with(code)).map_or("", |(code, _)| *code);
    let chosen = among(&s::language());
    rows.picker(&tr("Language"), None, super::LANGUAGE, chosen, &plain(&languages));
    if chosen != among(launched)
        && rows.actions(&tr("PPlayer changes language the next time it opens."), None, &[(&tr("Restart PPlayer"), true)]).is_some()
    {
        relaunch();
    }
}

fn relaunch() {
    let path = objc2_foundation::NSBundle::mainBundle().bundlePath().to_string();
    if std::process::Command::new("/usr/bin/open").args(["-n", &path]).spawn().is_ok() {
        std::process::exit(0);
    }
}

// MARK: Licenses

/// One licence text and the packages it covers (`LicenseEntry`).
#[derive(serde::Deserialize)]
struct License {
    packages: Vec<String>,
    platforms: Vec<String>,
    text: String,
}

/// The Mac's entries of `licenses.json`, which `tools/licenses/gen.py` writes.
fn entries() -> &'static [License] {
    static ALL: OnceLock<Vec<License>> = OnceLock::new();
    ALL.get_or_init(|| {
        let all: Vec<License> = serde_json::from_str(include_str!("../../../../../../apps/licenses/licenses.json")).unwrap_or_default();
        all.into_iter().filter(|l| l.platforms.iter().any(|p| p == "mac")).collect()
    })
}

fn licenses(ui: &mut egui::Ui, settings: &mut Settings, popup: &mut Option<Popup>) {
    section(ui, None, None, popup, |rows| {
        rows.words(
            &tr("PPlayer is free software under the GNU AGPL 3.0. It is built with these open-source packages, each under its own license."),
            secondary(),
        );
    });
    section(ui, None, None, popup, |rows| {
        for (i, entry) in entries().iter().enumerate() {
            let open = settings.open.contains(&i);
            if rows.disclosure(i, &entry.packages.join(", "), open, &entry.text) && !settings.open.remove(&i) {
                settings.open.insert(i);
            }
        }
    });
}
