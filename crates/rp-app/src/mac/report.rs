//! Settings › Help › Copy Report (DiagnosticsReport.swift, LastCrash.swift): the app and system
//! versions, the settings that shape a stream, the last game's minute of events, and the last
//! crash. Kept in memory only, a new game replacing the last. The console's name, id and address,
//! and anything that looks like an address or a key, are cut when the report is written.
//!
//! ponytail: the system's own crash report (MetricKit) isn't gathered here; one the SwiftUI app
//! kept is read.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How much of the game's end is kept, before its newest line.
const WINDOW: Duration = Duration::from_secs(60);
const LIMIT: usize = 1000;

struct Game {
    started: Instant,
    model: String,
    firmware: String,
    asked: String,
    /// The console's name, id and address: never written, and cut from every line.
    secrets: Vec<String>,
    picture: Option<String>,
    net_check: Option<String>,
    ending: Option<String>,
}

struct Log {
    game: Option<Game>,
    entries: VecDeque<(Instant, String)>,
}

static LOG: Mutex<Log> = Mutex::new(Log { game: None, entries: VecDeque::new() });

fn log() -> std::sync::MutexGuard<'static, Log> {
    LOG.lock().unwrap_or_else(|e| e.into_inner())
}

/// A game starts: a new report.
pub fn begin(model: &str, firmware: &str, asked: String, secrets: Vec<String>) {
    let mut l = log();
    l.game = Some(Game {
        started: Instant::now(),
        model: model.into(),
        firmware: firmware.into(),
        asked,
        secrets,
        picture: None,
        net_check: None,
        ending: None,
    });
    l.entries.clear();
}

pub fn note(line: String) {
    let mut l = log();
    if l.game.is_none() {
        return;
    }
    let now = Instant::now();
    l.entries.push_back((now, line));
    while l.entries.front().is_some_and(|(at, _)| now.duration_since(*at) > WINDOW) || l.entries.len() > LIMIT {
        l.entries.pop_front();
    }
}

pub fn picture(summary: &str) {
    if let Some(g) = &mut log().game {
        g.picture = Some(summary.into());
    }
}

pub fn net_check(advice: String) {
    if let Some(g) = &mut log().game {
        g.net_check = Some(advice);
    }
}

pub fn end(how: String) {
    if let Some(g) = &mut log().game {
        g.ending = Some(how);
    }
}

/// The settings worth a line: what changes the picture, the sound path and the input path.
const SETTINGS: &[&str] = &[
    "stream.quality", "stream.hdr", "picture.frameRate", "picture.bitrate.manual", "picture.bitrate.mbps", "picture.generatedFrames",
    "picture.sharpen", "picture.superResolution", "picture.superSampling", "picture.color.range", "picture.color.gamut",
    "picture.color.hdrRange", "picture.deband", "picture.chroma", "controls.microphone", "controls.haptics", "controls.adaptiveTriggers",
    "controls.adaptiveTriggers.strength", "controls.gyro", "controls.touchpad", "controls.stick.correction", "sound.volume",
    "sound.muteInBackground", "picture.performanceMonitor", "window.rememberPlace", "stream.quickLaunch", "controls.keyboardMouse",
    "picture.pip",
];

/// The report as of now, as plain text ready to paste into an issue. `known`: the saved
/// consoles' names, ids and addresses, cut like the last game's.
pub fn current(known: Vec<String>) -> String {
    let device = device();
    let l = log();
    let mut secrets = known;
    if let Some(g) = &l.game {
        secrets.extend(g.secrets.iter().cloned());
    }
    let cut = |s: &str| redact(s, &secrets);
    let mut out = vec![
        "PPlayer report".to_owned(),
        format!("App: {}", device.0),
        format!("System: {}, {}", device.1, device.2),
        format!("Controllers: {}", if device.3.is_empty() { "none".into() } else { device.3.join(", ") }),
        format!("Settings: {}", device.4.join(" ")),
        String::new(),
    ];
    if let Some(g) = &l.game {
        out.extend([
            "Last game".to_owned(),
            format!("Console: {}, system software {}", g.model, if g.firmware.is_empty() { "unknown" } else { &g.firmware }),
            "Route: home network".to_owned(),
            format!("Asked for: {}", g.asked),
            format!("Picture: {}", g.picture.as_deref().unwrap_or("never started")),
            format!("Connection check: {}", g.net_check.as_deref().map_or_else(|| "not measured".into(), cut)),
            format!("Ended: {}", g.ending.as_deref().map_or_else(|| "still playing".into(), cut)),
            String::new(),
            format!("Log, last {} seconds (time since the game started)", WINDOW.as_secs()),
        ]);
        out.extend(l.entries.iter().map(|(at, line)| format!("{:7.1}s {}", at.duration_since(g.started).as_secs_f64(), cut(line))));
        if l.entries.is_empty() {
            out.push("(empty)".into());
        }
    } else {
        out.push("No game has been played since PPlayer was opened.".into());
    }
    let crash = crash();
    if let Some(crash) = &crash {
        out.extend(["".into(), "Last crash".into()]);
        out.extend(crash.split('\n').map(cut));
    }
    if l.game.is_some() || crash.is_some() {
        out.extend(["".into(), "Left out: the console's name and id, network addresses and keys.".into()]);
    }
    out.join("\n")
}

/// This Mac's side: the app, the system, the model, the controllers and the settings.
fn device() -> (String, String, String, Vec<String>, Vec<String>) {
    use objc2_foundation::{NSBundle, NSProcessInfo, NSString};
    let info = |key: &str| {
        NSBundle::mainBundle().objectForInfoDictionaryKey(&NSString::from_str(key)).map_or_else(|| "?".into(), |v| super::settings::description(&v))
    };
    let app = format!("{} ({}) on Mac", info("CFBundleShortVersionString"), info("CFBundleVersion"));
    let system = NSProcessInfo::processInfo().operatingSystemVersionString().to_string();
    // The model identifier ("Mac16,1"), which names no one.
    let hardware = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "hw.model"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".into());
    use objc2_game_controller::GCDevice;
    // SAFETY: GameController on the main thread, where the report is made.
    let controllers = unsafe { objc2_game_controller::GCController::controllers() }
        .iter()
        .map(|c| unsafe { c.productCategory() }.to_string())
        .collect();
    let settings = SETTINGS.iter().map(|k| format!("{k}={}", super::settings::describe(k).unwrap_or_else(|| "default".into()))).collect();
    (app, system, hardware, controllers, settings)
}

/// `LastCrash.folder`.
fn crash_folder() -> PathBuf {
    std::path::Path::new(&std::env::var_os("HOME").unwrap_or_default()).join("Library/Application Support/Couchjet/Crash")
}

/// `LastCrash.section`: the engine's last panic and the system's last crash report, if either is
/// from the past 30 days.
fn crash() -> Option<String> {
    let recent = |name: &str| {
        let path = crash_folder().join(name);
        let changed = std::fs::metadata(&path).and_then(|m| m.modified()).ok()?;
        (changed.elapsed().ok()? < Duration::from_secs(30 * 86_400)).then(|| std::fs::read_to_string(&path).ok()).flatten()
    };
    let mut parts = Vec::new();
    if let Some(panic) = recent("panic.txt").filter(|p| !p.is_empty()) {
        let field = |k: &str| panic.lines().find_map(|l| l.strip_prefix(k).and_then(|l| l.strip_prefix('='))).map(str::to_owned);
        let when = field("at").and_then(|s| s.parse::<u64>().ok()).map_or_else(|| "unknown time".into(), |s| format!("{s} (Unix time)"));
        parts.push(format!(
            "Engine panicked, {when}, thread {} at {}\n  {}",
            field("thread").unwrap_or_else(|| "unknown".into()),
            field("location").unwrap_or_else(|| "unknown".into()),
            field("message").unwrap_or_else(|| "(no message)".into())
        ));
    }
    if let Some(system) = recent("system.txt").filter(|s| !s.is_empty()) {
        parts.push(system.trim_matches('\n').to_owned());
    }
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

/// rp-ffi `keepPanics`: a panic is written to the crash folder as the process ends.
pub fn keep_panics() {
    let path = crash_folder();
    let _ = std::fs::create_dir_all(&path);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("(no message)");
        // The last three path parts: a dependency's source sits under the builder's home folder.
        let location = info.location().map_or_else(
            || "unknown".to_owned(),
            |l| {
                let parts: Vec<&str> = l.file().split('/').filter(|p| !p.is_empty()).collect();
                format!("{}:{}", parts[parts.len().saturating_sub(3)..].join("/"), l.line())
            },
        );
        let thread = std::thread::current();
        let text = format!(
            "at={at}\nthread={}\nlocation={location}\nmessage={}\n",
            thread.name().unwrap_or("unnamed"),
            message.replace('\n', " | ")
        );
        let _ = std::fs::write(path.join("panic.txt"), text);
        previous(info);
    }));
}

/// Writes the report to the clipboard.
pub fn copy(known: Vec<String>) {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
    let report = current(known);
    let board = NSPasteboard::generalPasteboard();
    board.clearContents();
    // SAFETY: AppKit's constant.
    board.setString_forType(&objc2_foundation::NSString::from_str(&report), unsafe { NSPasteboardTypeString });
}

/// `Redactor`: cuts the given words (whole words, any case), home folders, app container ids,
/// network addresses (IPv4, IPv6, MAC) and long hex runs (keys, ids) from a line.
pub fn redact(line: &str, secrets: &[String]) -> String {
    let mut text = line.to_owned();
    // Longest first, so a name that contains the address is cut whole.
    let mut words: Vec<&String> = secrets.iter().filter(|s| s.chars().count() >= 3).collect();
    words.sort_by_key(|s| std::cmp::Reverse(s.len()));
    words.dedup();
    for word in words {
        text = replace_word(&text, word, "<console>");
    }
    // A home folder names its owner.
    for home in ["/Users/", "/home/"] {
        let mut out = String::new();
        let mut rest = text.as_str();
        while let Some(i) = rest.find(home) {
            out.push_str(&rest[..i + home.len()]);
            rest = &rest[i + home.len()..];
            let end = rest.find(|c: char| c == '/' || c.is_whitespace()).unwrap_or(rest.len());
            if end > 0 {
                out.push_str("<user>");
            }
            rest = &rest[end..];
        }
        out.push_str(rest);
        text = out;
    }
    // Each run of letters, digits, dots, colons and dashes, judged whole.
    let mut out = String::new();
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        out.push_str(&judge(run));
        run.clear();
    };
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '-') {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            out.push(c);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// `word` cut wherever it stands alone (no letter, digit or `_` either side), any case.
fn replace_word(text: &str, word: &str, with: &str) -> String {
    let lower = text.to_lowercase();
    let target = word.to_lowercase();
    // Lowercasing can change lengths outside ASCII; then only exact matches are cut.
    let (hay, needle) = if lower.len() == text.len() { (lower.as_str(), target.as_str()) } else { (text, word) };
    let inside = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut out = String::new();
    let mut at = 0;
    while let Some(i) = hay[at..].find(needle) {
        let start = at + i;
        let end = start + needle.len();
        if !inside(text[..start].chars().next_back()) && !inside(text[end..].chars().next()) {
            out.push_str(&text[at..start]);
            out.push_str(with);
        } else {
            out.push_str(&text[at..end]);
        }
        at = end;
    }
    out.push_str(&text[at..]);
    out
}

/// A run as written, or what it is if it is an address, a key or an id.
fn judge(run: &str) -> String {
    // A sentence's full stop or colon isn't part of it.
    let body = run.trim_end_matches(['.', ':']);
    let tail = &run[body.len()..];
    let hex = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_hexdigit());
    let parts: Vec<&str> = body.split('.').collect();
    let ipv4 = parts.len() == 4 && parts.iter().all(|p| (1..=3).contains(&p.len()) && p.chars().all(|c| c.is_ascii_digit()));
    let groups: Vec<&str> = body.split(':').collect();
    let colon_address = body.contains(':')
        && groups.iter().all(|g| g.is_empty() || (g.len() <= 4 && hex(g)))
        && (groups.len() >= 4 || body.contains("::"))
        && groups.iter().any(|g| !g.is_empty());
    let dashed: Vec<&str> = body.split('-').collect();
    let uuid = dashed.iter().map(|d| d.len()).eq([8, 4, 4, 4, 12]) && dashed.iter().all(|d| hex(d));
    let what = if ipv4 || colon_address {
        "<address>"
    } else if uuid {
        "<id>"
    } else if body.split(['.', ':', '-']).any(|p| p.len() >= 16 && hex(p)) {
        "<key>"
    } else {
        return run.to_owned();
    };
    format!("{what}{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_keeps_no_name_address_key_or_home() {
        let secrets = vec!["PS5-916".to_owned(), "Net".to_owned()];
        let line = "ps5-916 at 192.168.1.30. mac 5c:96:66:5e:2c:42 fe80::1 fps_net=60 key 0123456789abcdef01 \
                    /Users/someone/Library/x /a/0E5A4C2B-1D3F-4A5B-8C7D-9E0F1A2B3C4D/b 12:30:45 1.2.3";
        let cut = redact(line, &secrets);
        assert_eq!(
            cut,
            "<console> at <address>. mac <address> <address> fps_net=60 key <key> \
             /Users/<user>/Library/x /a/<id>/b 12:30:45 1.2.3"
        );
    }
}
