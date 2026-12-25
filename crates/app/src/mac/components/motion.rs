//! How things move on the Mac's pages: a part rising into place, a symbol bouncing as its button
//! is pressed. Both hold back under Reduce Motion.

use egui::{Color32, Pos2};

use super::ui::{self, SYMBOL_SEMIBOLD, TITLE3};
use crate::overlay::parts;

/// System Settings › Accessibility › Reduce Motion.
pub fn reduced() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

/// A button's symbol with `.symbolEffect(.bounce.byLayer)` on each press (`pressed` this pass):
/// it dips, springs past its size and settles. `key` keeps buttons apart.
pub fn bouncing_symbol(ui: &egui::Ui, key: &str, name: &str, centre: Pos2, tint: Color32, pressed: bool) {
    let pressed_at = egui::Id::unique(("bounce", key));
    let now = ui.input(|i| i.time);
    if pressed && !reduced() {
        ui.ctx().data_mut(|d| d.insert_temp(pressed_at, now));
    }
    let since = ui.ctx().data(|d| d.get_temp::<f64>(pressed_at)).map(|t| now - t);
    if since.is_some_and(|t| t < BOUNCE) {
        ui.ctx().request_repaint();
    }
    let scale = since.map_or(1.0, |t| bounce(t as f32));
    // The symbol made once at its size, drawn scaled: a texture per frame's size would pile up.
    if let Some((texture, size)) = ui::symbol(ui.ctx(), name, TITLE3, SYMBOL_SEMIBOLD) {
        parts::icon(ui.painter(), texture, size * scale, centre, tint);
    }
}

/// `.transition(.rise)`: in from 14 points below, faint to whole, over `span` seconds after
/// `delay`. It starts the first pass `key` is drawn with `token`; another token starts it again.
/// The offset down and the opacity to draw with now. Under Reduce Motion it only fades.
// ponytail: no blur on the way in, as egui has none cheap; the rise and fade carry it.
pub fn rise(ui: &egui::Ui, key: &str, token: &str, delay: f64, span: f64) -> (f32, f32) {
    let id = egui::Id::unique(("rise", key));
    let now = ui.input(|i| i.time);
    let start = match ui.ctx().data(|d| d.get_temp::<(String, f64)>(id)) {
        Some((t, start)) if t == token => start,
        _ => {
            ui.ctx().data_mut(|d| d.insert_temp(id, (token.to_owned(), now)));
            now
        }
    };
    let t = ((now - start - delay) / span).clamp(0.0, 1.0) as f32;
    if t < 1.0 {
        ui.ctx().request_repaint();
    }
    let p = egui::emath::easing::cubic_out(t);
    (if reduced() { 0.0 } else { (1.0 - p) * 14.0 }, 0.2 + 0.8 * p)
}

/// A fade's way from 0 to 1 over `span` seconds, eased at both ends.
pub fn fade(t: f64, span: f64) -> f32 {
    let x = (t / span).clamp(0.0, 1.0) as f32;
    x * x * (3.0 - 2.0 * x)
}

/// How long what a page says takes to give way to what it says next.
const CHANGE: f64 = 0.3;

/// `.contentTransition`: what `id` showed before `value`, while the one gives way to the other, and
/// how far that is (0 to 1). Nothing before it, and 1, the first time and once it is done.
pub fn change<T: Clone + PartialEq + Send + Sync + 'static>(ctx: &egui::Context, id: egui::Id, value: &T) -> (Option<T>, f32) {
    let now = ctx.input(|i| i.time);
    let (_, before, since) = ctx.data_mut(|d| {
        let kept = d.get_temp_mut_or_insert_with(id, || (value.clone(), None, now));
        if kept.0 != *value {
            *kept = (value.clone(), Some(kept.0.clone()), now);
        }
        kept.clone()
    });
    let done = fade(now - since, CHANGE);
    if before.is_none() || done >= 1.0 {
        return (None, 1.0);
    }
    ctx.request_repaint();
    (before, done)
}

/// How long a symbol's bounce lasts, in seconds.
const BOUNCE: f64 = 0.8;

/// The bounce's size at `t` seconds: a damped spring from 1, down to about 0.84 first, a little
/// past 1 after, and 1 again by the end.
fn bounce(t: f32) -> f32 {
    if t >= BOUNCE as f32 {
        return 1.0;
    }
    1.0 - 0.32 * (std::f32::consts::TAU * 1.5 * t).sin() * (-5.0 * t).exp()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_change_starts_from_what_was_there_and_ends() {
        let ctx = egui::Context::default();
        let id = egui::Id::unique("said");
        let at = |time: f64, value: u32| {
            let mut got = None;
            let input = egui::RawInput { time: Some(time), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| got = Some(super::change(ui.ctx(), id, &value)));
            out.textures_delta.clear();
            got.unwrap()
        };
        assert_eq!(at(0.0, 4), (None, 1.0));
        assert_eq!(at(1.0, 7), (Some(4), 0.0));
        let (before, done) = at(1.15, 7);
        assert!(before == Some(4) && (0.4..0.6).contains(&done), "{done}");
        assert_eq!(at(1.4, 7), (None, 1.0));
    }

    #[test]
    fn a_symbol_dips_springs_back_and_settles() {
        let at = |t: f32| super::bounce(t);
        let lowest = (0..80).map(|i| at(i as f32 / 100.0)).fold(f32::MAX, f32::min);
        let highest = (0..80).map(|i| at(i as f32 / 100.0)).fold(f32::MIN, f32::max);
        assert!((0.82..0.9).contains(&lowest), "dips to {lowest}");
        assert!((1.01..1.08).contains(&highest), "springs to {highest}");
        assert_eq!(at(0.0), 1.0);
        assert!((at(0.79) - 1.0).abs() < 0.01 && at(0.8) == 1.0, "no jump at the end");
    }
}
