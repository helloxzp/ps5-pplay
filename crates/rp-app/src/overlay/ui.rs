//! What the overlay shows, laid out by hand to match the SwiftUI views it replaces point for
//! point. The app sends every word already in the person's language and every figure already
//! formatted (see [`State`]); this side only draws.

use egui::epaint::text::VariationCoords;
use egui::text::LayoutJob;
use egui::{Align2, Color32, CornerRadius, FontFamily, FontId, Painter, Rect, TextFormat, pos2, vec2};
use serde::Deserialize;

/// The app's view of the overlay, as JSON in the layer's `rpOverlay` key.
#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct State {
    #[serde(default)]
    pub monitor: Option<Monitor>,
    #[serde(default)]
    pub bar: Option<Bar>,
    /// The quick menu, while it is open.
    #[serde(default)]
    pub quick: Option<super::quick::Quick>,
    /// A short notice, while the app shows it.
    #[serde(default)]
    pub toast: Option<super::toast::Toast>,
    /// Over the picture while the stream restarts into a new picture.
    #[serde(default)]
    pub switching: Option<super::switching::Switching>,
}

/// The stream bar at the top (`HUD` in StreamView.swift): kept while it slides away, `shown`
/// false.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Bar {
    pub shown: bool,
    pub status: Status,
    #[serde(default)]
    pub battery: Option<Battery>,
    /// Round buttons, left to right.
    pub buttons: Vec<Button>,
    /// Close, minimize and full screen at the top left, in place of the window's own, which
    /// the app hides while the game plays so nothing sits over the picture.
    #[serde(default)]
    pub window_controls: bool,
}

/// The connection's word and figures; a click opens the details (`"details"`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Status {
    pub icon: String,
    pub text: String,
    /// "12 ms · 60 fps", in the secondary colour after the text.
    #[serde(default)]
    pub detail: Option<String>,
    pub help: String,
    /// The details panel a click opens.
    #[serde(default)]
    pub details: Vec<super::popover::Block>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Battery {
    pub icon: String,
    /// "85%".
    pub text: String,
    /// Drawn red.
    pub low: bool,
    pub help: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Button {
    /// Sent when clicked.
    pub id: String,
    pub icon: String,
    /// The icon in the secondary colour (muted).
    #[serde(default)]
    pub dim: bool,
    #[serde(default)]
    pub disabled: bool,
    /// Opened by holding it; its rows send their ids.
    #[serde(default)]
    pub menu: Vec<super::popover::Section>,
    /// A menu's button: no pressed look, as SwiftUI draws a menu before glass.
    #[serde(default)]
    pub plain: bool,
    pub help: String,
}

/// The app's pictures by name: the texture and its size in points.
pub(super) type Icons = std::collections::HashMap<String, (egui::TextureId, egui::Vec2)>;

/// The performance monitor, in one of the app's styles.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Monitor {
    /// The Metal-style panel: frame rate large, a minute's graph, one row per figure.
    Metal {
        /// From the top of the view, in points.
        top: f32,
        fps: u32,
        /// "16.67 ms".
        frame: String,
        /// A reading a second, oldest first, up to a minute.
        graph: Vec<u32>,
        /// Name and value.
        rows: Vec<[String; 2]>,
    },
    /// One line in a capsule, its middle `mid` from the top.
    Minimal { mid: f32, text: String },
    /// `StreamReadout` at its timing detail, at 0.8 its size.
    Detailed { readout: super::monitor::Detailed },
}

/// SwiftUI's `.secondary` on white in a dark panel.
pub(crate) const SECONDARY: Color32 = Color32::from_rgba_premultiplied(153, 153, 153, 153);
/// SF's semibold on its weight axis.
pub(crate) const SEMIBOLD: f32 = 590.0;
/// `.regularMaterial` in the dark, over its blurred backdrop.
// ponytail: matched by eye to the popover's (2026-12-13); a closer match needs the material
// measured over a flat colour.
pub(super) const REGULAR: Color32 = Color32::from_rgba_premultiplied(26, 26, 26, 180);

/// `.glass(.regular.tint(tint), in: shape)` before glass (`GlassCompat`): `.regularMaterial`
/// over the blurred picture, the tint over that.
pub(super) fn glass(rect: Rect, radius: impl Into<CornerRadius>, tint: Color32) -> [egui::Shape; 3] {
    let radius = radius.into();
    let backdrop = egui::epaint::RectShape::filled(rect, radius, Color32::WHITE)
        .with_texture(super::paint::BACKDROP, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)));
    [backdrop.into(), egui::Shape::rect_filled(rect, radius, REGULAR), egui::Shape::rect_filled(rect, radius, tint)]
}
/// From the view's trailing edge, in points.
const TRAILING: f32 = 12.0;

/// Draws `state` into a view `size` points large; returns the buttons pressed, by id and frame.
pub(super) fn draw(ui: &mut egui::Ui, size: egui::Vec2, state: &State, icons: &Icons) -> Vec<(String, Rect)> {
    let mut actions = Vec::new();
    // In and out with `Motion.swap` (`.smooth(duration: 0.25)`): the last one is kept while it
    // fades, as the quick menu opens over it.
    let ctx = ui.ctx().clone();
    let kept = egui::Id::unique("monitor.last");
    if let Some(m) = &state.monitor {
        ctx.data_mut(|d| d.insert_temp(kept, m.clone()));
    }
    let t = ctx.animate_bool_with_time_and_easing(egui::Id::unique("monitor"), state.monitor.is_some(), 0.25, egui::emath::easing::cubic_out);
    let shown = state.monitor.clone().or_else(|| ctx.data(|d| d.get_temp::<Monitor>(kept)));
    if t <= 0.0 {
        ctx.data_mut(|d| d.remove::<Monitor>(kept));
    } else if let Some(monitor) = shown {
        let mut painter = ui.painter().clone();
        painter.multiply_opacity(t);
        match &monitor {
            Monitor::Metal { top, fps, frame, graph, rows } => metal_hud(&painter, size, *top, *fps, frame, graph, rows),
            Monitor::Minimal { mid, text } => super::monitor::minimal(&painter, size, *mid, text),
            Monitor::Detailed { readout } => super::monitor::detailed(&painter, size, readout, icons),
        }
    }
    super::switching::draw(ui.ctx(), size, state.switching.as_ref());
    if let Some(bar) = &state.bar {
        super::bar::draw(ui.ctx(), size, bar, icons, &mut actions);
    }
    match &state.quick {
        Some(quick) => super::quick::draw(ui.ctx(), size, quick, icons, &mut actions),
        None => super::quick::closed(ui.ctx(), size, icons),
    }
    super::toast::draw(ui.ctx(), size, state.toast.as_ref(), icons);
    actions
}

/// `MetalStyleHUD`: 230 points wide, 10 of padding, rows 3 apart in 11-point SF Mono.
fn metal_hud(painter: &Painter, size: egui::Vec2, top: f32, fps: u32, frame: &str, graph: &[u32], rows: &[[String; 2]]) {
    const WIDTH: f32 = 230.0;
    const PAD: f32 = 10.0;
    const GAP: f32 = 3.0;
    const GRAPH: f32 = 34.0;
    let mono = |size: f32| FontId::new(size, FontFamily::Monospace);
    let small = mono(11.0);
    let row_height = painter.ctx().fonts_mut(|f| f.row_height(&small));
    let big = text(painter, &fps.to_string(), mono(26.0), Color32::WHITE, SEMIBOLD);
    let header = big.size().y;
    let height = PAD * 2.0 + header + GAP + GRAPH + rows.len() as f32 * (GAP + row_height);
    let panel = Rect::from_min_size(pos2(size.x - TRAILING - WIDTH, top), vec2(WIDTH, height));
    painter.rect_filled(panel, CornerRadius::same(10), Color32::from_black_alpha(158));

    let inner = panel.shrink(PAD);
    // First line: the figures on one baseline, the large one's.
    let baseline = inner.top() + header * 0.8;
    painter.galley(inner.left_top(), big.clone(), Color32::WHITE);
    let small_up = row_height * 0.8;
    let fps_label = pos2(inner.left() + big.size().x + 8.0, baseline - small_up);
    painter.text(fps_label, Align2::LEFT_TOP, "FPS", small.clone(), SECONDARY);
    painter.text(pos2(inner.right(), baseline - small_up), Align2::RIGHT_TOP, frame, small.clone(), Color32::WHITE);

    let graph_rect = Rect::from_min_size(pos2(inner.left(), inner.top() + header + GAP), vec2(inner.width(), GRAPH));
    frame_graph(painter, graph_rect, graph);

    let mut y = graph_rect.bottom() + GAP;
    for [name, value] in rows {
        painter.text(pos2(inner.left(), y), Align2::LEFT_TOP, name, small.clone(), SECONDARY);
        painter.text(pos2(inner.right(), y), Align2::RIGHT_TOP, value, small.clone(), Color32::WHITE);
        y += row_height + GAP;
    }
}

/// Frame rate over the last minute, green near its best and red where it fell: one bar a
/// reading, a sixtieth of the width each, newest on the right.
fn frame_graph(painter: &Painter, rect: Rect, history: &[u32]) {
    painter.rect_filled(rect, CornerRadius::ZERO, Color32::from_white_alpha(15));
    let best = history.iter().copied().max().unwrap_or(1).max(1) as f32;
    let w = rect.width() / 60.0;
    for (i, &fps) in history.iter().enumerate() {
        let fps = fps as f32;
        let h = (rect.height() * fps / best).max(1.0);
        let x = rect.right() - (history.len() - i) as f32 * w;
        let color = if fps >= best * 0.9 {
            Color32::from_rgb(52, 199, 89)
        } else if fps >= best * 0.6 {
            Color32::from_rgb(255, 204, 0)
        } else {
            Color32::from_rgb(255, 59, 48)
        };
        painter.rect_filled(Rect::from_min_max(pos2(x, rect.bottom() - h), pos2(x + w - 1.0, rect.bottom())), CornerRadius::ZERO, color);
    }
}

/// How long an icon takes to give way to another (`.contentTransition(.symbolEffect(.replace))`).
const ICON_SWAP: f64 = 0.35;

/// The icons to draw for a button whose icon is now `name`, each with its scale and opacity:
/// SF Symbols' replace, the old one shrinking away as the new one grows in past its size and
/// settles. Just `name` at full size when it hasn't changed lately (or is new here).
pub(super) fn swapped_icon(ctx: &egui::Context, id: egui::Id, name: &str) -> Vec<(String, f32, f32)> {
    let key = id.with("icon");
    let now = ctx.input(|i| i.time);
    let (current, previous, since) = ctx
        .data(|d| d.get_temp::<(String, String, f64)>(key))
        .unwrap_or_else(|| (name.to_owned(), String::new(), f64::NEG_INFINITY));
    let (previous, since) = if current == name { (previous, since) } else { (current, now) };
    ctx.data_mut(|d| d.insert_temp(key, (name.to_owned(), previous.clone(), since)));
    let t = ((now - since) / ICON_SWAP).clamp(0.0, 1.0) as f32;
    if t >= 1.0 {
        return vec![(name.to_owned(), 1.0, 1.0)];
    }
    ctx.request_repaint();
    use egui::emath::easing::{back_out, cubic_out};
    // The old one goes in the first half; the new one comes from a quarter in.
    let gone = cubic_out((t * 2.0).min(1.0));
    let come = ((t - 0.25) / 0.75).clamp(0.0, 1.0);
    vec![
        (previous, 1.0 - 0.5 * gone, 1.0 - gone),
        (name.to_owned(), 0.5 + 0.5 * back_out(come), cubic_out(come)),
    ]
}

/// How long a clicked button's icon bounces (`.symbolEffect(.bounce)`).
const ICON_BOUNCE: f64 = 0.3;

/// The scale of a button's icon as it bounces after a click (`clicked` this frame): down a
/// little, back up past its size, and settled; 1 otherwise.
pub(super) fn bounced_icon(ctx: &egui::Context, id: egui::Id, clicked: bool) -> f32 {
    let key = id.with("bounce");
    let now = ctx.input(|i| i.time);
    if clicked {
        ctx.data_mut(|d| d.insert_temp(key, now));
    }
    let Some(since) = ctx.data(|d| d.get_temp::<f64>(key)) else { return 1.0 };
    let t = ((now - since) / ICON_BOUNCE) as f32;
    if t >= 1.0 {
        ctx.data_mut(|d| d.remove::<f64>(key));
        return 1.0;
    }
    ctx.request_repaint();
    // Three quarters of a swing, dying away: 0.9 at a third, a touch past 1 near the end.
    1.0 - 0.15 * (t * std::f32::consts::TAU * 0.75).sin() * (1.0 - t)
}

/// `s` in `font` at `weight` on SF's weight axis.
pub(super) fn text(painter: &Painter, s: &str, font: FontId, color: Color32, weight: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = LayoutJob::default();
    job.append(s, 0.0, TextFormat { font_id: font, color, coords: VariationCoords::new([("wght", weight)]), ..Default::default() });
    painter.layout_job(job)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_apps_json_reads() {
        let json = r#"{"monitor":{"metal":{"top":30,"fps":60,"frame":"16.67 ms","graph":[60,59],"rows":[["画面","1920 × 1080"]]}}}"#;
        let state: State = serde_json::from_str(json).unwrap();
        let Some(Monitor::Metal { fps, rows, .. }) = state.monitor else { panic!("no monitor") };
        assert_eq!((fps, rows[0][0].as_str()), (60, "画面"));
        assert_eq!(serde_json::from_str::<State>("{}").unwrap(), State::default());
    }

    #[test]
    fn a_new_icon_replaces_the_old_and_a_click_bounces_it() {
        let ctx = egui::Context::default();
        let id = egui::Id::unique("button");
        let at = |time: f64, name: &str, clicked: bool| {
            let mut got = (Vec::new(), 1.0);
            let mut out = ctx.run_ui(egui::RawInput { time: Some(time), ..Default::default() }, |ui| {
                got = (swapped_icon(ui.ctx(), id, name), bounced_icon(ui.ctx(), id, clicked));
            });
            out.textures_delta.clear();
            got
        };
        assert_eq!(at(0.0, "speaker", false).0, vec![("speaker".to_string(), 1.0, 1.0)], "new here: no swap");
        let (swap, _) = at(1.0, "speaker.slash", false);
        assert_eq!(swap.iter().map(|(n, ..)| n.as_str()).collect::<Vec<_>>(), ["speaker", "speaker.slash"]);
        let (swap, _) = at(1.1, "speaker.slash", false);
        assert!(swap[0].2 < 1.0 && swap[1].1 < 1.2, "the old fades as the new grows: {swap:?}");
        assert_eq!(at(1.5, "speaker.slash", false).0.len(), 1, "settled");
        at(2.0, "speaker.slash", true);
        assert!(at(2.1, "speaker.slash", false).1 < 0.95, "pressed in");
        assert_eq!(at(2.5, "speaker.slash", false).1, 1.0, "settled");
    }

    #[test]
    fn the_metal_hud_sits_at_the_top_right() {
        let ctx = egui::Context::default();
        let state = State {
            monitor: Some(Monitor::Metal { top: 30.0, fps: 60, frame: "16.67 ms".into(), graph: vec![60; 60], rows: vec![["a".into(), "b".into()]; 8] }),
            ..Default::default()
        };
        let size = vec2(1000.0, 600.0);
        let out = ctx.run_ui(egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)), ..Default::default() }, |ui| {
            draw(ui, size, &state, &Icons::new());
        });
        let mut out = out;
        out.textures_delta.clear();
        let shapes = ctx.tessellate(out.shapes, 2.0);
        let bounds = shapes.iter().fold(Rect::NOTHING, |r, p| match &p.primitive {
            egui::epaint::Primitive::Mesh(m) => r.union(m.calc_bounds()),
            _ => r,
        });
        // Within the half pixel of anti-aliasing egui feathers edges with.
        assert!((bounds.right() - (1000.0 - TRAILING)).abs() <= 0.5, "{bounds:?}");
        assert!((bounds.top() - 30.0).abs() <= 0.5 && (bounds.width() - 230.0).abs() <= 1.0, "{bounds:?}");
    }
}
