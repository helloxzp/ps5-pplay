//! Performance Monitor's other two styles (StreamView.swift `performanceMonitor`): the minimal
//! line in a capsule, and the detailed panel, `StreamReadout` at its timing detail drawn at 0.8
//! its size. Both hug the view's right edge, 12 points in.

use egui::epaint::text::VariationCoords;
use egui::text::LayoutJob;
use egui::{Color32, FontFamily, FontId, Galley, Painter, Pos2, Rect, TextFormat, Vec2, pos2, vec2};
use serde::Deserialize;
use std::sync::Arc;

use super::ui::{Icons, SEMIBOLD};

/// From the view's right edge.
const TRAILING: f32 = 12.0;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Detailed {
    /// From the top of the view, in points.
    pub top: f32,
    /// The console's name.
    pub title: String,
    pub status: String,
    /// The status reports something wrong: a yellow warning before it.
    #[serde(default)]
    pub failed: bool,
    /// Frame rate, delay and data: name, figure, unit.
    pub headlines: Vec<[String; 3]>,
    /// "Time spent on each frame".
    pub timing: String,
    pub stages: Vec<Stage>,
}

/// A stage of a frame: its name, its time, and that time written out.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Stage {
    pub name: String,
    pub ms: f32,
    pub text: String,
}

/// `text` in `.caption` digits, in a capsule `.black.opacity(0.6)`, its middle `mid` down.
pub(super) fn minimal(painter: &Painter, size: Vec2, mid: f32, text: &str) {
    let galley = painter.layout_no_wrap(text.to_owned(), FontId::new(10.0, FontFamily::Monospace), Color32::WHITE);
    let pill = Rect::from_center_size(pos2(0.0, mid), galley.size() + vec2(20.0, 10.0));
    let pill = pill.translate(vec2(size.x - TRAILING - pill.right(), 0.0));
    painter.rect_filled(pill, (pill.height() / 2.0).round() as u8, Color32::from_black_alpha(153));
    painter.galley(pill.min + vec2(10.0, 5.0), galley, Color32::WHITE);
}

/// The panel's scale (`.scaleEffect(0.8, anchor: .topTrailing)`).
const SCALE: f32 = 0.8;
const WIDTH: f32 = 360.0;
/// Panel padding, and the cards' inset inside it.
const INSET: f32 = 14.0;
/// `.white.opacity(0.72)`: brighter than secondary over a bright scene.
const LABEL: Color32 = Color32::from_rgba_premultiplied(184, 184, 184, 184);
const CALLOUT: f32 = 12.0;

/// `StreamReadout(detail: .timing, plainBackdrop: true)`, laid out at full size and drawn at
/// `SCALE`, its top right corner `top` down and 12 in.
pub(super) fn detailed(painter: &Painter, size: Vec2, d: &Detailed, icons: &Icons) {
    let s = SCALE;
    let origin = pos2(size.x - TRAILING - WIDTH * s, d.top);
    // A point of the full-size layout, on screen.
    let at = |x: f32, y: f32| origin + vec2(x, y) * s;
    let font = |size: f32, family: FontFamily| FontId::new(size * s, family);
    let text = |t: &str, f: FontId, color: Color32, weight: f32, wrap: f32| -> Arc<Galley> {
        let mut job = LayoutJob::default();
        job.append(t, 0.0, TextFormat { font_id: f, color, coords: VariationCoords::new([("wght", weight)]), ..Default::default() });
        job.wrap.max_width = wrap * s;
        painter.layout_job(job)
    };
    let rounded = || FontFamily::Name(super::fonts::ROUNDED.into());
    let (content, inner) = (WIDTH - INSET * 2.0, WIDTH - INSET * 4.0);

    // Laid out first: the panel's height comes from them.
    let title = text(&d.title, font(17.0, FontFamily::Proportional), Color32::WHITE, SEMIBOLD, inner);
    let warning = d.failed.then(|| icons.get("exclamationmark.triangle.fill").copied()).flatten();
    let status_wrap = inner - warning.map_or(0.0, |(_, g)| g.x / s + 5.0);
    let status = text(&d.status, font(CALLOUT, FontFamily::Proportional), LABEL, 400.0, status_wrap);
    let column = (inner - 16.0) / 3.0;
    let heads: Vec<_> = d
        .headlines
        .iter()
        .map(|[label, value, unit]| {
            (
                text(label, font(CALLOUT, FontFamily::Proportional), LABEL, 400.0, column),
                text(value, font(30.0, rounded()), Color32::WHITE, SEMIBOLD, f32::INFINITY),
                text(unit, font(CALLOUT, rounded()), LABEL, 510.0, f32::INFINITY),
            )
        })
        .collect();
    let timing = text(&d.timing, font(CALLOUT, FontFamily::Proportional), LABEL, 400.0, content - INSET * 2.0);
    let legend_column = (content - INSET * 2.0 - 16.0) / 3.0;
    let stages: Vec<_> = d
        .stages
        .iter()
        .map(|st| {
            (
                text(&st.name, font(CALLOUT, FontFamily::Proportional), LABEL, 400.0, legend_column - 12.0),
                text(&st.text, font(CALLOUT, FontFamily::Proportional), Color32::WHITE, 400.0, legend_column - 12.0),
            )
        })
        .collect();
    let h = |g: &Arc<Galley>| g.size().y / s;

    let header = 6.0 + h(&title) + 2.0 + h(&status);
    let head_height = heads.iter().map(|(l, v, _)| h(l) + h(v)).fold(0.0, f32::max);
    let legend = stages.iter().map(|(n, v)| h(n).max(7.0) + 1.0 + h(v)).fold(0.0, f32::max);
    let card = INSET + h(&timing) + 10.0 + 6.0 + 10.0 + legend + INSET;
    let height = INSET + header + 16.0 + head_height + 16.0 + card + INSET;
    let panel = Rect::from_min_size(origin, vec2(WIDTH, height) * s);
    painter.rect_filled(panel, (12.0 * s).round() as u8, Color32::from_black_alpha(158));

    // Header: the console, then the status.
    let x = INSET * 2.0;
    let mut y = INSET + 6.0;
    painter.galley(at(x, y), title.clone(), Color32::WHITE);
    y += h(&title) + 2.0;
    let mut sx = x;
    if let Some((tex, g)) = warning {
        let first_line = status.rows.first().map_or(h(&status), |r| r.rect().height() / s);
        let r = Rect::from_center_size(at(sx + g.x / s / 2.0, y + first_line / 2.0), g * s);
        painter.image(tex, r, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::from_rgb(255, 214, 10));
        sx += g.x / s + 5.0;
    }
    painter.galley(at(sx, y), status.clone(), LABEL);
    y += h(&status) + 16.0;

    // The three figures, each a label over its value and unit on one baseline.
    for (i, (label, value, unit)) in heads.iter().enumerate() {
        let cx = x + i as f32 * (column + 8.0);
        painter.galley(at(cx, y), label.clone(), LABEL);
        let vy = y + h(label);
        painter.galley(at(cx, vy), value.clone(), Color32::WHITE);
        // One face for both: its baseline at about 0.8 of a line.
        let baseline = |g: &Arc<Galley>| g.size().y * 0.8 / s;
        painter.galley(at(cx + value.size().x / s + 3.0, vy + baseline(value) - baseline(unit)), unit.clone(), LABEL);
    }
    y += head_height + 16.0;

    // The timing card: its title, one bar of the three stages, and their legend.
    let card_rect = Rect::from_min_size(at(INSET, y), vec2(content, card) * s);
    painter.rect_filled(card_rect, (8.0 * s).round() as u8, Color32::from_rgba_premultiplied(15, 15, 15, 15));
    let cx = INSET * 2.0;
    let mut cy = y + INSET;
    painter.galley(at(cx, cy), timing.clone(), LABEL);
    cy += h(&timing) + 10.0;
    let bar_width = content - INSET * 2.0;
    let bar = Rect::from_min_size(at(cx, cy), vec2(bar_width, 6.0) * s);
    painter.rect_filled(bar, (3.0 * s).round() as u8, Color32::from_white_alpha(31));
    let inks = [Color32::WHITE, Color32::from_white_alpha(153), Color32::from_white_alpha(82)];
    let total: f32 = d.stages.iter().map(|st| st.ms.max(0.0)).sum();
    if total > 0.0 {
        let gap = 2.0;
        let room = bar_width - gap * (d.stages.len().saturating_sub(1)) as f32;
        let mut bx = cx;
        // Clipped to the bar's capsule, as SwiftUI's `.clipShape(.capsule)`.
        let clipped = painter.with_clip_rect(bar);
        for (i, st) in d.stages.iter().enumerate() {
            let w = room * st.ms.max(0.0) / total;
            let seg = Rect::from_min_size(at(bx, cy), vec2(w, 6.0) * s);
            let r = egui::CornerRadius {
                nw: if i == 0 { (3.0 * s) as u8 } else { 0 },
                sw: if i == 0 { (3.0 * s) as u8 } else { 0 },
                ne: if i + 1 == d.stages.len() { (3.0 * s) as u8 } else { 0 },
                se: if i + 1 == d.stages.len() { (3.0 * s) as u8 } else { 0 },
            };
            clipped.rect_filled(seg, r, inks[i.min(2)]);
            bx += w + gap;
        }
    }
    cy += 6.0 + 10.0;
    for (i, (name, value)) in stages.iter().enumerate() {
        let lx = cx + i as f32 * (legend_column + 8.0);
        let line = h(name);
        painter.circle_filled(at(lx + 3.5, cy + line / 2.0), 3.5 * s, inks[i.min(2)]);
        painter.galley(at(lx + 12.0, cy), name.clone(), LABEL);
        painter.galley(at(lx + 12.0, cy + line + 1.0), value.clone(), Color32::WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(draw: impl Fn(&Painter)) -> Rect {
        let ctx = egui::Context::default();
        ctx.set_fonts(super::super::fonts::definitions());
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 600.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| draw(ui.painter()));
        out.textures_delta.clear();
        ctx.tessellate(out.shapes, 2.0).iter().fold(Rect::NOTHING, |r, p| match &p.primitive {
            egui::epaint::Primitive::Mesh(m) => r.union(m.calc_bounds()),
            _ => r,
        })
    }

    #[test]
    fn the_minimal_line_sits_on_the_bars_middle_at_the_right() {
        let b = bounds(|p| minimal(p, vec2(1000.0, 600.0), 32.0, "60 fps · 5 ms · 9.4 Mbps"));
        assert!((b.right() - (1000.0 - TRAILING)).abs() <= 0.5 && (b.center().y - 32.0).abs() <= 0.5, "{b:?}");
    }

    #[test]
    fn the_detailed_panel_is_the_readout_at_four_fifths() {
        let d = Detailed {
            top: 10.0,
            title: "PS5".into(),
            status: "极佳 · 家庭网络".into(),
            failed: false,
            headlines: vec![["帧率".into(), "60".into(), "fps".into()]; 3],
            timing: "每帧所用时间".into(),
            stages: ["接收", "准备", "显示"].map(|n| Stage { name: n.into(), ms: 3.0, text: "3.0 ms".into() }).to_vec(),
        };
        let b = bounds(|p| detailed(p, vec2(1000.0, 600.0), &d, &Icons::new()));
        assert!((b.width() - 288.0).abs() <= 1.0 && (b.right() - 988.0).abs() <= 0.5 && (b.top() - 10.0).abs() <= 0.5, "{b:?}");
    }
}
