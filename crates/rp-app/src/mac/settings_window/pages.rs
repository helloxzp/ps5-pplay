//! The pages of Settings carried over: `PicturePage` (with `PictureOptionPickers`' rows),
//! `SoundPage`, `LanguagePage` and `LicensesPage`, word for word.

use std::sync::OnceLock;

use super::form::{Choices, Popup, Rows, section};
use super::{Page, Settings, changed};
use crate::mac::screen::{self, FITS, GAMUTS, MONITORS, Options, QUALITIES, RANGES, SHARPEN, SUPER_RESOLUTION, SUPER_SAMPLING};
use crate::mac::settings::{self as s, bool, f64 as float, int, string};
use crate::tr::{tr, trf};

pub(super) fn show(ui: &mut egui::Ui, settings: &mut Settings, popup: &mut Option<Popup>) {
    match settings.page {
        Page::Picture => picture(ui, popup),
        Page::Sound => sound(ui, popup),
        Page::Language => language(ui, settings, popup),
        Page::Licenses => licenses(ui, settings, popup),
        _ => {}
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
    let chosen = screen::stored(key, options);
    rows.picker(title, note, key, &chosen, &choices(options));
}

fn switch(rows: &mut Rows, title: &str, note: &str, key: &str, default: bool) {
    if rows.toggle(&tr(title), &tr(note), key, default) {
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
        let qualities: Vec<(&str, String)> = QUALITIES.iter().map(|q| (*q, screen::quality_title(q))).collect();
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
        let fit = screen::stored(s::PICTURE_FIT, FITS);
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
            option(rows, &tr("Super Resolution"), s::SUPER_RESOLUTION, SUPER_RESOLUTION, None);
            option(rows, &tr("Super Sampling"), s::SUPER_SAMPLING, SUPER_SAMPLING, None);
            // `GeneratedFramesReach`: macOS 26's frame interpolation, on a screen of 60 Hz or more.
            // ponytail: doesn't ask VideoToolbox whether this Mac supports it.
            let fast: Vec<String> = screens().into_iter().filter(|s| s.2 >= 60).map(|s| s.1).collect();
            if macos_26() && !fast.is_empty() {
                let mut note = tr("Turns 30 fps games into 60. Adds about 20 ms to what you press.");
                if fast.len() < screens().len() {
                    note += &trf(" Works while the game is on %@.", &[&fast.join(&crate::tr::system(" or ", "或"))]);
                }
                if rows.toggle(&tr("Smoother motion"), &note, s::GENERATED_FRAMES, false) {
                    changed(s::GENERATED_FRAMES);
                }
            }
        },
    );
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
        switch(
            rows,
            "Remember Window Position",
            "The main window opens where you last left it, on the same display. If that display isn’t connected, it opens on the main one.",
            s::REMEMBER_WINDOW_PLACE,
            true,
        );
    });
    // ponytail: the Connection section's speed check isn't carried over yet.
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

fn macos_26() -> bool {
    let version = objc2_foundation::NSOperatingSystemVersion { majorVersion: 26, minorVersion: 0, patchVersion: 0 };
    objc2_foundation::NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(version)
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
        if rows.toggle(&tr("Mute game sound"), &trf("Silences the game on this %@ only.", &[&"Mac"]), s::SOUND_MUTED, false) {
            changed(s::SOUND_MUTED);
        }
        switch(rows, "Mute When in the Background", "The game goes quiet while another app is in front, and comes back with PPlayer.", s::MUTE_IN_BACKGROUND, false);
        // ponytail: no chime yet; the setting is kept for when it comes.
        switch(rows, "Play a sound on connect and disconnect", "A short chime when a game starts or ends.", s::CHIMES, true);
    });
    // ponytail: voice chat isn't carried over: the stream doesn't send the microphone yet, so its
    // switch and the permission question stay out.
}

// MARK: Language

/// `AppLanguage`: the system's, or one picked here, each in its own words.
const LANGUAGES: [(&str, &str); 3] = [("", "Same as System"), ("en", "English"), ("zh-Hans", "简体中文")];

fn language(ui: &mut egui::Ui, settings: &mut Settings, popup: &mut Option<Popup>) {
    let stored = s::language();
    let chosen = LANGUAGES.iter().skip(1).find(|(code, _)| stored.starts_with(code)).map_or("", |(code, _)| code);
    let launched = LANGUAGES.iter().skip(1).find(|(code, _)| settings.launched.starts_with(code)).map_or("", |(code, _)| code);
    let pending = chosen != launched;
    let footer = pending.then(|| tr("PPlayer changes language the next time it opens."));
    section(ui, None, footer.as_deref(), popup, |rows| {
        for (code, name) in LANGUAGES {
            let title = if code.is_empty() { tr(name) } else { name.to_owned() };
            if rows.choice(&title, code == chosen) {
                s::set_language(code);
            }
        }
    });
    if pending {
        section(ui, None, None, popup, |rows| {
            if rows.button(&tr("Restart PPlayer")) {
                relaunch();
            }
        });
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
        let all: Vec<License> = serde_json::from_str(include_str!("../../../../../apps/licenses/licenses.json")).unwrap_or_default();
        all.into_iter().filter(|l| l.platforms.iter().any(|p| p == "mac")).collect()
    })
}

fn licenses(ui: &mut egui::Ui, settings: &mut Settings, popup: &mut Option<Popup>) {
    section(ui, None, None, popup, |rows| {
        rows.words(
            &tr("PPlayer is free software under the GNU AGPL 3.0. It is built with these open-source packages, each under its own license."),
            crate::mac::ui::SECONDARY,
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
