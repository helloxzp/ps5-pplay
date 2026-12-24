//! Settings › Help › Stutter Log, on by default: each second that stuttered (a frame lost,
//! given up or not shown) with that second's network figures, and the game's events, appended
//! to `~/.config/pplay/log/stutter.log`. Only numbers and events: no names or addresses.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use objc2_foundation::{NSDate, NSDateFormatter, NSString};

use super::settings;

/// Past this at a game's start, the log moves to `stutter.old.log` (one generation kept).
const MAX_BYTES: u64 = 4 << 20;

/// The second's `stats` line, written beside its `drops` line when that second stuttered.
static LAST_STATS: Mutex<String> = Mutex::new(String::new());
/// The game is up: a second before or after a stream is empty, not a stutter.
static STREAMING: AtomicBool = AtomicBool::new(false);

/// Whether the game is up after this event. The net check comes 5 s into every game and says
/// nothing of it: taken for its end, it kept every later stutter out of the log. Nor does the
/// window going into or out of full screen.
fn streams_after(event: &str, was: bool) -> bool {
    event.starts_with("streaming") || (was && (event.starts_with("net check") || event.starts_with("window: ")))
}

pub fn on() -> bool {
    settings::bool(settings::STUTTER_LOG, true)
}

/// In the config folder, beside the pairings (never touched here).
pub fn path() -> PathBuf {
    super::consoles::keys_dir().join("log/stutter.log")
}

/// A game's event (`streaming`, `ended`, ...), or the second's `stats` line, kept for [`second`].
pub fn event(line: &str) {
    if !on() {
        return;
    }
    if line.starts_with("stats ") {
        line.clone_into(&mut LAST_STATS.lock().unwrap_or_else(|e| e.into_inner()));
    } else {
        STREAMING.store(streams_after(line, STREAMING.load(Ordering::Relaxed)), Ordering::Relaxed);
        if line.starts_with("connecting") {
            rotate();
        }
        append(&[line]);
    }
}

/// A second's `drops` line: written, with the last `stats` line, when the second stuttered.
pub fn second(drops: &str, stuttered: bool) {
    if stuttered && STREAMING.load(Ordering::Relaxed) && on() {
        let stats = LAST_STATS.lock().unwrap_or_else(|e| e.into_inner()).clone();
        append(&[&stats, drops]);
    }
}

fn rotate() {
    let p = path();
    if std::fs::metadata(&p).is_ok_and(|m| m.len() > MAX_BYTES) {
        let _ = std::fs::rename(&p, p.with_file_name("stutter.old.log"));
    }
}

fn append(lines: &[&str]) {
    let p = path();
    let _ = std::fs::create_dir_all(p.parent().unwrap_or(&p));
    let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) else { return };
    let fmt = NSDateFormatter::new();
    fmt.setDateFormat(Some(&NSString::from_str("yyyy-MM-dd HH:mm:ss")));
    let at = fmt.stringFromDate(&NSDate::now());
    for l in lines.iter().filter(|l| !l.is_empty()) {
        let _ = writeln!(f, "{at} {l}");
    }
}

#[cfg(test)]
mod tests {
    use super::streams_after;

    #[test]
    fn a_net_check_mid_game_does_not_end_it() {
        let events = ["connecting", "net check: Good", "streaming 1920 × 1080", "window: full screen", "reconnecting", "streaming", "ended: stopped"];
        let mut on = false;
        let up: Vec<bool> = events.iter().map(|e| { on = streams_after(e, on); on }).collect();
        assert_eq!(up, [false, false, true, true, false, true, false]);
        assert!(streams_after("net check: Good", true));
    }
}
