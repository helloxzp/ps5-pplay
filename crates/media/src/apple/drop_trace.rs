//! Diagnostic, `RP_MEDIA_DROP_TRACE=1`: at each frame given up by the presenter, one line on
//! stderr with what happened to the frames of the last [`BACK_US`], to tell frames that came
//! bunched from a screen that took none. Off, it costs one load a call.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::{Mutex, OnceLock};

const BACK_US: u64 = 150_000;

#[derive(Clone, Copy)]
pub(super) enum Step {
    /// Decoded; when its first packet came.
    Decoded { arrival_us: u64 },
    /// Took a drawable, after waiting this long for the layer.
    Drawn { waited_us: u64 },
    /// Metal's callback; when it reached the glass, `None` when skipped.
    Shown { shown_us: Option<u64> },
    GivenUp,
}

static LAST: Mutex<VecDeque<(u64, Step)>> = Mutex::new(VecDeque::new());

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("RP_MEDIA_DROP_TRACE").is_some())
}

/// `step` happened at `now_us` (µs since the sink's epoch).
pub(super) fn note(now_us: u64, step: Step) {
    if !on() {
        return;
    }
    let mut last = super::lock(&LAST);
    last.push_back((now_us, step));
    while last.front().is_some_and(|(t, _)| t + BACK_US < now_us) {
        last.pop_front();
    }
    if matches!(step, Step::GivenUp) {
        let line = line(last.iter().copied(), now_us);
        drop(last);
        eprintln!("{line}");
    }
}

/// Times in ms before the drop: `a-31.2>d-28.0` arrived and decoded, `D` drawn, `S` shown (its
/// callback, then the glass), `X` given up.
fn line(steps: impl Iterator<Item = (u64, Step)>, now_us: u64) -> String {
    let ago = |t: u64| (t as f64 - now_us as f64) / 1000.0;
    let mut out = String::from("droptrace");
    for (t, step) in steps {
        let _ = match step {
            Step::Decoded { arrival_us } => write!(out, " a{:.1}>d{:.1}", ago(arrival_us), ago(t)),
            Step::Drawn { waited_us } => write!(out, " D{:.1}(w{:.1})", ago(t), waited_us as f64 / 1000.0),
            Step::Shown { shown_us: Some(s) } => write!(out, " S{:.1}@{:.1}", ago(t), ago(s)),
            Step::Shown { shown_us: None } => write!(out, " S{:.1}@none", ago(t)),
            Step::GivenUp => write!(out, " X{:.1}", ago(t)),
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_tells_the_times_before_the_drop() {
        let steps = [
            (10_000, Step::Decoded { arrival_us: 8_000 }),
            (11_000, Step::Drawn { waited_us: 200 }),
            (18_000, Step::Shown { shown_us: Some(17_500) }),
            (20_000, Step::GivenUp),
        ];
        assert_eq!(line(steps.into_iter(), 20_000), "droptrace a-12.0>d-10.0 D-9.0(w0.2) S-2.0@-2.5 X0.0");
    }
}
