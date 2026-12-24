//! `StreamReadout`, the panel of everything the engine measures (QuickMenu.swift), and
//! Performance Monitor's other two styles (StreamView.swift `performanceMonitor`): the minimal
//! line in a capsule, and the detailed panel, the readout at its timing detail drawn at 0.8 its
//! size. Both monitors hug the view's right edge, 12 points in.

use egui::text::LayoutJob;
use egui::{Color32, CornerRadius, FontFamily, FontId, Galley, Painter, Pos2, Rect, Shape, Vec2, pos2, vec2};
use serde::Deserialize;
use std::sync::Arc;

use super::parts::{WHOLE, middle};
use super::theme::{CALLOUT, RED, SEMIBOLD};
use super::ui::Icons;

/// From the view's right edge.
const TRAILING: f32 = 12.0;

/// What the readout shows, every word and figure as the app wrote it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Detailed {
    /// From the top of the view, in points (as the monitor).
    #[serde(default)]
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
    /// The full detail's table.
    #[serde(default)]
    pub table: Vec<TableRow>,
}

/// A stage of a frame: its name, its time, and that time written out.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Stage {
    pub name: String,
    pub ms: f32,
    pub text: String,
}

/// A name on the left, a reading on the right, an icon before it (red when `alert`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TableRow {
    pub label: String,
    pub value: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub alert: bool,
}

/// How much of the readout fits (`StreamReadout.Detail`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Detail {
    Headline,
    Timing,
    Full,
}

/// What is behind the readout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Look {
    /// Over the game for Performance Monitor: see-through black.
    Plain,
    /// The quick menu's glass, tinted dark.
    Glass,
}

/// `text` in `.caption` digits, in a capsule `.black.opacity(0.6)`, its middle `mid` down.
pub(super) fn minimal(painter: &Painter, size: Vec2, mid: f32, text: &str) {
    let galley = painter.layout_no_wrap(text.to_owned(), FontId::new(10.0, FontFamily::Monospace), Color32::WHITE);
    let pill = Rect::from_center_size(pos2(0.0, mid), galley.size() + vec2(20.0, 10.0));
    let pill = pill.translate(vec2(size.x - TRAILING - pill.right(), 0.0));
    painter.rect_filled(pill, (pill.height() / 2.0).round() as u8, Color32::from_black_alpha(153));
    painter.galley(pill.min + vec2(10.0, 5.0), galley, Color32::WHITE);
}

/// The detailed monitor's scale (`.scaleEffect(0.8, anchor: .topTrailing)`).
const SCALE: f32 = 0.8;
/// The readout's width (`.frame(maxWidth: 360)`).
pub(super) const WIDTH: f32 = 360.0;
/// Panel padding, and the cards' inset inside it.
const INSET: f32 = 14.0;
/// `.white.opacity(0.72)`: brighter than secondary over a bright scene.
const LABEL: Color32 = Color32::from_rgba_premultiplied(184, 184, 184, 184);
/// `.white.opacity(0.06)`, a card's.
const CARD: Color32 = Color32::from_rgba_premultiplied(15, 15, 15, 15);
/// `SystemCorner` before glass.
const PANEL_RADIUS: f32 = 12.0;
const CARD_RADIUS: f32 = 8.0;
/// `.yellow` in the dark.
const YELLOW: Color32 = Color32::from_rgb(255, 214, 10);

/// A table row laid out: its label, its value, the value's icon and whether that is red.
type LaidRow = (Arc<Galley>, Arc<Galley>, Option<(egui::TextureId, Vec2)>, bool);

/// `StreamReadout(detail: .timing, plainBackdrop: true)` at 0.8 its size, its top right corner
/// `top` down and 12 in.
pub(super) fn detailed(painter: &Painter, size: Vec2, d: &Detailed, icons: &Icons) {
    let (panel, shapes) = readout(painter, d, icons, Detail::Timing, Look::Plain, SCALE);
    let at = vec2(size.x - TRAILING - panel.x, d.top);
    painter.extend(shapes.into_iter().map(|mut s| {
        s.translate(at);
        s
    }));
}

/// The readout `WIDTH` wide at `detail`, its corner at the origin, drawn `scale` its size: its
/// size, and the shapes to move into place.
pub(super) fn readout(painter: &Painter, d: &Detailed, icons: &Icons, detail: Detail, look: Look, scale: f32) -> (Vec2, Vec<Shape>) {
    let s = scale;
    // A point of the full-size layout, scaled.
    let at = |x: f32, y: f32| pos2(x, y) * s;
    let font = |size: f32, family: FontFamily| FontId::new(size * s, family);
    let text = |t: &str, f: FontId, color: Color32, weight: f32, wrap: f32| -> Arc<Galley> {
        let mut job = LayoutJob::default();
        job.append(t, 0.0, super::fonts::format(f, color, weight));
        job.wrap.max_width = wrap * s;
        if wrap.is_infinite() {
            job.wrap.max_rows = 1;
        }
        painter.layout_job(job)
    };
    let body = || FontFamily::Proportional;
    let rounded = || FontFamily::Name(super::fonts::ROUNDED.into());
    let (content, inner) = (WIDTH - INSET * 2.0, WIDTH - INSET * 4.0);
    let h = |g: &Arc<Galley>| g.size().y / s;
    let mut out: Vec<Shape> = Vec::new();
    let galley = |out: &mut Vec<Shape>, p: Pos2, g: &Arc<Galley>, color: Color32| {
        out.push(Shape::galley_with_override_text_color(p, g.clone(), color));
    };

    // Laid out first: the panel's height comes from them.
    let title = text(&d.title, font(17.0, body()), Color32::WHITE, SEMIBOLD, inner);
    let warning = d.failed.then(|| icons.get("exclamationmark.triangle.fill").copied()).flatten();
    let status_wrap = inner - warning.map_or(0.0, |(_, g)| g.x + 5.0);
    let status = text(&d.status, font(CALLOUT, body()), LABEL, 400.0, status_wrap);
    let column = (inner - 16.0) / 3.0;
    let heads: Vec<_> = d
        .headlines
        .iter()
        .map(|[label, value, unit]| {
            (
                text(label, font(CALLOUT, body()), LABEL, 400.0, column),
                text(value, font(30.0, rounded()), Color32::WHITE, SEMIBOLD, f32::INFINITY),
                text(unit, font(CALLOUT, rounded()), LABEL, 510.0, f32::INFINITY),
            )
        })
        .collect();
    let card_inner = content - INSET * 2.0;
    let timing = text(&d.timing, font(CALLOUT, body()), LABEL, 400.0, card_inner);
    let legend_column = (card_inner - 16.0) / 3.0;
    let stages: Vec<_> = d
        .stages
        .iter()
        .map(|st| {
            (
                text(&st.name, font(CALLOUT, body()), LABEL, 400.0, legend_column - 12.0),
                text(&st.text, font(CALLOUT, body()), Color32::WHITE, 400.0, legend_column - 12.0),
            )
        })
        .collect();
    let table: Vec<_> = d
        .table
        .iter()
        .map(|r| {
            (
                text(&r.label, font(CALLOUT, body()), LABEL, 400.0, f32::INFINITY),
                text(&r.value, font(CALLOUT, FontFamily::Monospace), Color32::WHITE, 400.0, f32::INFINITY),
                r.icon.as_ref().and_then(|n| icons.get(n)).copied(),
                r.alert,
            )
        })
        .collect();

    let header = 6.0 + h(&title) + 2.0 + h(&status);
    let head_height = heads.iter().map(|(l, v, _)| h(l) + h(v)).fold(0.0, f32::max);
    let legend = stages.iter().map(|(n, v)| h(n).max(7.0) + 1.0 + h(v)).fold(0.0, f32::max);
    let timing_card = INSET + h(&timing) + 10.0 + 6.0 + 10.0 + legend + INSET;
    let line = |r: &LaidRow| h(&r.0).max(h(&r.1));
    let table_card = INSET * 2.0 + table.iter().map(line).sum::<f32>() + 9.0 * table.len().saturating_sub(1) as f32;
    let mut height = INSET + header + 16.0 + head_height + 16.0 + INSET;
    if detail != Detail::Headline {
        height += timing_card;
    }
    if detail == Detail::Full {
        height += 8.0 + table_card;
    }
    let panel = Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, height) * s);
    let radius = CornerRadius::same((PANEL_RADIUS * s).round() as u8);
    match look {
        Look::Plain => out.push(Shape::rect_filled(panel, radius, Color32::from_black_alpha(158))),
        // `.glass(.regular.tint(.black.opacity(0.18)))`.
        Look::Glass => out.extend(super::ui::glass(panel, radius, Color32::from_black_alpha(46))),
    }

    // Header: the console, then the status.
    let x = INSET * 2.0;
    let mut y = INSET + 6.0;
    galley(&mut out, at(x, y), &title, Color32::WHITE);
    y += h(&title) + 2.0;
    let mut sx = x;
    if let Some((tex, g)) = warning {
        let first_line = status.rows.first().map_or(h(&status), |r| r.rect().height() / s);
        let r = Rect::from_center_size(at(sx + g.x / 2.0, y + first_line / 2.0), g * s);
        out.push(Shape::image(tex, r, WHOLE, YELLOW));
        sx += g.x + 5.0;
    }
    galley(&mut out, at(sx, y), &status, LABEL);
    y += h(&status) + 16.0;

    // The three figures, each a label over its value and unit on one baseline, both in the middle
    // of their column: the label stays put as the figure's width changes.
    let w = |g: &Arc<Galley>| g.size().x / s;
    for (i, (label, value, unit)) in heads.iter().enumerate() {
        let mid = x + i as f32 * (column + 8.0) + column / 2.0;
        galley(&mut out, at(mid - w(label) / 2.0, y), label, LABEL);
        let vy = y + h(label);
        let vx = mid - (w(value) + 3.0 + w(unit)) / 2.0;
        galley(&mut out, at(vx, vy), value, Color32::WHITE);
        // One face for both: its baseline at about 0.8 of a line.
        let baseline = |g: &Arc<Galley>| h(g) * 0.8;
        galley(&mut out, at(vx + w(value) + 3.0, vy + baseline(value) - baseline(unit)), unit, LABEL);
    }
    y += head_height + 16.0;
    let card_radius = CornerRadius::same((CARD_RADIUS * s).round() as u8);

    // The timing card: its title, one bar of the three stages, and their legend.
    if detail != Detail::Headline {
        out.push(Shape::rect_filled(Rect::from_min_size(at(INSET, y), vec2(content, timing_card) * s), card_radius, CARD));
        let cx = INSET * 2.0;
        let mut cy = y + INSET;
        galley(&mut out, at(cx, cy), &timing, LABEL);
        cy += h(&timing) + 10.0;
        let bar = Rect::from_min_size(at(cx, cy), vec2(card_inner, 6.0) * s);
        out.push(Shape::rect_filled(bar, (3.0 * s).round() as u8, Color32::from_white_alpha(31)));
        let inks = [Color32::WHITE, Color32::from_white_alpha(153), Color32::from_white_alpha(82)];
        let total: f32 = d.stages.iter().map(|st| st.ms.max(0.0)).sum();
        if total > 0.0 {
            let gap = 2.0;
            let room = card_inner - gap * (d.stages.len().saturating_sub(1)) as f32;
            let mut bx = cx;
            let end = (3.0 * s) as u8;
            for (i, st) in d.stages.iter().enumerate() {
                let w = room * st.ms.max(0.0) / total;
                let seg = Rect::from_min_size(at(bx, cy), vec2(w, 6.0) * s);
                // Round only where the bar's capsule ends, as its `.clipShape(.capsule)`.
                let (first, last) = (i == 0, i + 1 == d.stages.len());
                let r = CornerRadius { nw: if first { end } else { 0 }, sw: if first { end } else { 0 }, ne: if last { end } else { 0 }, se: if last { end } else { 0 } };
                out.push(Shape::rect_filled(seg, r, inks[i.min(2)]));
                bx += w + gap;
            }
        }
        cy += 6.0 + 10.0;
        for (i, (name, value)) in stages.iter().enumerate() {
            // As the figures above: the name over its time in the column's middle, its dot before it.
            let mid = cx + i as f32 * (legend_column + 8.0) + legend_column / 2.0;
            let first = h(name);
            let nx = mid - w(name) / 2.0;
            out.push(Shape::circle_filled(at(nx - 8.5, cy + middle(name) / s), 3.5 * s, inks[i.min(2)]));
            galley(&mut out, at(nx, cy), name, LABEL);
            galley(&mut out, at(mid - w(value) / 2.0, cy + first + 1.0), value, Color32::WHITE);
        }
        y += timing_card;
    }

    // The table: a name on the left, its reading on the right.
    if detail == Detail::Full {
        y += 8.0;
        out.push(Shape::rect_filled(Rect::from_min_size(at(INSET, y), vec2(content, table_card) * s), card_radius, CARD));
        let (left, right) = (INSET * 2.0, INSET + content - INSET);
        let mut ry = y + INSET;
        for row in &table {
            let (label, value, icon, alert) = row;
            let tall = line(row);
            galley(&mut out, at(left, ry), label, LABEL);
            let vx = right - value.size().x / s;
            galley(&mut out, at(vx, ry), value, Color32::WHITE);
            if let Some((tex, g)) = icon {
                let r = Rect::from_center_size(at(vx - 6.0 - g.x / 2.0, ry + tall / 2.0), *g * s);
                out.push(Shape::image(*tex, r, WHOLE, if *alert { RED } else { Color32::WHITE }));
            }
            ry += tall + 9.0;
        }
    }
    (panel.size(), out)
}

#[cfg(test)]
pub(super) mod tests {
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

    pub(in super::super) fn sample() -> Detailed {
        Detailed {
            top: 10.0,
            title: "PS5".into(),
            status: "极佳 · 家庭网络".into(),
            failed: false,
            headlines: vec![["帧率".into(), "60".into(), "fps".into()]; 3],
            timing: "每帧所用时间".into(),
            stages: ["接收", "准备", "显示"].map(|n| Stage { name: n.into(), ms: 3.0, text: "3.0 ms".into() }).to_vec(),
            table: ["画面", "丢包", "已玩时长"].map(|n| TableRow { label: n.into(), value: "1".into(), icon: None, alert: false }).to_vec(),
        }
    }

    #[test]
    fn the_minimal_line_sits_on_the_bars_middle_at_the_right() {
        let b = bounds(|p| minimal(p, vec2(1000.0, 600.0), 32.0, "60 fps · 5 ms · 9.4 Mbps"));
        assert!((b.right() - (1000.0 - TRAILING)).abs() <= 0.5 && (b.center().y - 32.0).abs() <= 0.5, "{b:?}");
    }

    #[test]
    fn the_detailed_panel_is_the_readout_at_four_fifths() {
        let b = bounds(|p| detailed(p, vec2(1000.0, 600.0), &sample(), &Icons::new()));
        assert!((b.width() - 288.0).abs() <= 1.0 && (b.right() - 988.0).abs() <= 0.5 && (b.top() - 10.0).abs() <= 0.5, "{b:?}");
    }

    #[test]
    fn more_detail_is_taller() {
        let ctx = egui::Context::default();
        ctx.set_fonts(super::super::fonts::definitions());
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 600.0))), ..Default::default() };
        let mut heights = vec![];
        let mut out = ctx.run_ui(input, |ui| {
            for detail in [Detail::Headline, Detail::Timing, Detail::Full] {
                heights.push(readout(ui.painter(), &sample(), &Icons::new(), detail, Look::Glass, 1.0).0.y);
            }
        });
        out.textures_delta.clear();
        assert!(heights[0] < heights[1] && heights[1] < heights[2], "{heights:?}");
    }
}
