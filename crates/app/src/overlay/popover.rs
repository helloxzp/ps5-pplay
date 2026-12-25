//! Popovers drawn by the overlay, as macOS 15 draws them in the dark: a material panel with an
//! arrow at what opened it. Two kinds: a menu (`PopMenu` in the app: rows with a check mark,
//! the row under the pointer lit in the accent colour) and a panel of cards (the stream's
//! details: names on the left, values on the right, notes between).
//!
//! The app sends the content; which popover is open, and where, is kept here.

use egui::epaint::text::TextWrapping;
use egui::epaint::{Mesh, Vertex};
use egui::text::LayoutJob;
use egui::{
    Area, Color32, Context, FontFamily, FontId, Galley, Id, Order, Painter, Pos2, Rect, Sense,
    Stroke, Vec2, pos2, vec2,
};
use serde::Deserialize;
use std::sync::Arc;

use super::paint::BACKDROP;
use super::parts::icon;
use super::theme::{ACCENT, BODY, FOOTNOTE, SECONDARY, SEMIBOLD};
use super::ui::Icons;

/// A menu's group of rows, under an optional title.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Section {
    #[serde(default)]
    pub title: Option<String>,
    /// Laid out across, each a round icon over its caption, as the bar's buttons; else rows.
    #[serde(default)]
    pub tiles: bool,
    pub items: Vec<Item>,
}

/// A row of a menu: chosen, it sends `id`; with a submenu, it opens that beside it instead.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Item {
    pub id: String,
    pub title: String,
    /// An SF Symbol: a row's in a gutter, a tile's in its circle.
    #[serde(default)]
    pub icon: Option<String>,
    /// Under a tile, as printed on what it presses; else its title.
    #[serde(default)]
    pub caption: Option<String>,
    #[serde(default)]
    pub checked: bool,
    #[serde(default = "enabled")]
    pub enabled: bool,
    /// Choosing it leaves the menu open, for pressing again.
    #[serde(default)]
    pub keeps_open: bool,
    /// The row is a slider, its title the value at the end; moved to step `n`, it sends
    /// `<id>.<n>` and the menu stays open. The item after it is a button at its end: its icon.
    #[serde(default)]
    pub slider: Option<Slider>,
    #[serde(default)]
    pub submenu: Vec<Section>,
}

/// At step `at` of 0 to `of`.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub(super) struct Slider {
    pub at: u32,
    pub of: u32,
}

fn enabled() -> bool {
    true
}

/// Which side of what opened it a popover opens on; its arrow points back.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Edge {
    Below,
    Above,
    /// To its right, the arrow in the popover's left side; the arrow's place is then a y.
    Right,
}

/// Cards of rows and notes between them, 320 points wide.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Block {
    Card { rows: Vec<Row> },
    Note { text: String },
}

/// A name and its value; with `choices`, the value is a pop-up button opening them.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Row {
    pub label: String,
    pub value: Vec<Span>,
    #[serde(default)]
    pub choices: Option<Vec<Section>>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Span {
    pub text: String,
    /// An SF Symbol before the text.
    #[serde(default)]
    pub icon: Option<String>,
    /// SwiftUI's `.tertiary`, else primary.
    #[serde(default)]
    pub quiet: bool,
}

/// The arrow's height, and its width at the panel.
const ARROW: Vec2 = vec2(22.0, 8.0);
const RADIUS: u8 = 12;
/// The panel's material over its blurred backdrop: the regular one, as near as matched.
const MATERIAL: Color32 = super::ui::REGULAR;
/// A dark popover's edge, as AppKit draws it: a dark rim outside, a faint light line just inside.
const RIM: Color32 = Color32::from_black_alpha(150);
const BORDER: Color32 = Color32::from_rgba_premultiplied(26, 26, 26, 26);
/// Its shadow: a tight halo, barely lower. The panel is see-through, so a shadow offset far
/// below would show through it and darken its lower half.
const SHADOW: egui::epaint::Shadow = egui::epaint::Shadow { offset: [0, 2], blur: 16, spread: 0, color: Color32::from_black_alpha(70) };
/// `.tertiary` on white in the dark.
const TERTIARY: Color32 = Color32::from_rgba_premultiplied(66, 66, 66, 66);
/// A card: `.white.opacity(0.06)` at 8 points (before glass).
const CARD: Color32 = Color32::from_rgba_premultiplied(15, 15, 15, 15);

/// What the popover's frame does this pass.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Outcome {
    /// A row chosen: its id.
    pub chosen: Option<String>,
    /// The pointer pressed outside the popover and what opened it: it should close.
    pub dismissed: bool,
    /// What was chosen leaves the menu open.
    pub keep_open: bool,
}

/// Between a popover's arrow and its anchor, on every side: it points at it, not into it.
const GAP: f32 = 2.0;

/// The popover's frame, `size` large: on `edge` of `anchor` (its arrow at its middle), kept
/// inside `view` across.
pub(super) fn frame(anchor: Rect, size: Vec2, view: Vec2, edge: Edge) -> (Rect, f32) {
    let inset = f32::from(RADIUS) + ARROW.x / 2.0;
    let top = match edge {
        Edge::Below => anchor.bottom() + GAP + ARROW.y,
        Edge::Above => anchor.top() - GAP - ARROW.y - size.y,
        Edge::Right => {
            let top = (anchor.center().y - size.y / 2.0).clamp(8.0, (view.y - 8.0 - size.y).max(8.0));
            let rect = Rect::from_min_size(pos2(anchor.right() + GAP + ARROW.y, top), size);
            return (rect, anchor.center().y.clamp(rect.top() + inset, rect.bottom() - inset));
        }
    };
    let left = (anchor.center().x - size.x / 2.0).clamp(8.0, (view.x - 8.0 - size.x).max(8.0));
    let rect = Rect::from_min_size(pos2(left, top), size);
    let arrow_x = anchor.center().x.clamp(rect.left() + inset, rect.right() - inset);
    (rect, arrow_x)
}

/// Popovers in this context are opaque: a window with no picture behind to blur (the library).
pub(crate) fn set_solid(ctx: &Context) {
    ctx.data_mut(|d| d.insert_temp(Id::unique("popover.solid"), true));
}

/// The panel and its arrow (`x` and the side it points from; a submenu has none): the blurred
/// picture, the material, a hairline edge; or, made solid, one opaque fill.
pub(super) fn chrome(painter: &Painter, rect: Rect, arrow: Option<(f32, Edge)>) {
    // One outline, the arrow part of it, filled once: two shapes would overlap (and each
    // soften its edge) where the arrow meets the panel, drawing the translucent material twice
    // in a line there. The hairline over the outline keeps its edge smooth.
    painter.add(SHADOW.as_shape(rect, RADIUS));
    let outline = outline(rect, arrow);
    // Every point of the outline is in plain sight from just inside the arrow's base.
    let centre = match arrow {
        Some((x, Edge::Below)) => pos2(x, rect.top() + 1.0),
        Some((x, Edge::Above)) => pos2(x, rect.bottom() - 1.0),
        Some((y, Edge::Right)) => pos2(rect.left() + 1.0, y),
        None => rect.center(),
    };
    let fan = |texture: egui::TextureId, color: Color32| {
        let mut mesh = Mesh::with_texture(texture);
        mesh.vertices.push(Vertex { pos: centre, uv: Pos2::ZERO, color });
        mesh.vertices.extend(outline.iter().map(|&pos| Vertex { pos, uv: Pos2::ZERO, color }));
        let n = outline.len() as u32;
        mesh.indices.extend((0..n).flat_map(|i| [0, 1 + i, 1 + (i + 1) % n]));
        mesh
    };
    if painter.ctx().data(|d| d.get_temp::<bool>(Id::unique("popover.solid"))).unwrap_or(false) {
        painter.add(fan(egui::TextureId::default(), super::theme::raised()));
    } else {
        painter.add(fan(BACKDROP, Color32::WHITE));
        painter.add(fan(egui::TextureId::default(), MATERIAL));
    }
    let rim = if super::theme::light() { Color32::from_black_alpha(45) } else { RIM };
    painter.add(egui::epaint::PathShape::closed_line(outline, Stroke::new(1.0, rim)));
    // The light line half a point in, so the two don't mix into one grey.
    let inside = self::outline(rect.shrink(0.75), arrow);
    painter.add(egui::epaint::PathShape::closed_line(inside, Stroke::new(0.5, BORDER)));
}

/// The panel's rounded rectangle with the arrow in its top edge at `x` (its bottom one when it
/// opened above), clockwise from the top left corner's start.
fn outline(rect: Rect, arrow: Option<(f32, Edge)>) -> Vec<Pos2> {
    let points = outline_below(rect, arrow.map(|(x, _)| x));
    match arrow {
        // Upside down: the same outline turned over the rectangle's middle.
        Some((_, Edge::Above)) => points.into_iter().map(|p| pos2(p.x, rect.top() + rect.bottom() - p.y)).collect(),
        // In the left side: the top-arrow outline of the rectangle mirrored over its diagonal.
        Some((y, Edge::Right)) => {
            let flip = |p: Pos2| pos2(p.y, p.x);
            let across = Rect::from_min_max(flip(rect.min), flip(rect.max));
            outline_below(across, Some(y)).into_iter().map(flip).collect()
        }
        _ => points,
    }
}

fn outline_below(rect: Rect, arrow_x: Option<f32>) -> Vec<Pos2> {
    let r = f32::from(RADIUS);
    let corner = |centre: Pos2, from: f32| {
        (0..=8).map(move |i| {
            let a = (from + 90.0 * i as f32 / 8.0).to_radians();
            centre + vec2(a.cos(), a.sin()) * r
        })
    };
    let mut points: Vec<Pos2> = corner(pos2(rect.left() + r, rect.top() + r), 180.0).collect();
    if let Some(arrow_x) = arrow_x {
        // A bell, not a triangle, as AppKit draws it: it leaves the edge in a curve and its tip
        // is round. Height (1 + cos πu) / 2 across u in -1…1.
        const STEPS: usize = 16;
        points.extend((0..=STEPS).map(|i| {
            let u = -1.0 + 2.0 * i as f32 / STEPS as f32;
            let lift = (1.0 + (std::f32::consts::PI * u).cos()) / 2.0;
            pos2(arrow_x + u * ARROW.x / 2.0, rect.top() - ARROW.y * lift)
        }));
    }
    points.extend(corner(pos2(rect.right() - r, rect.top() + r), 270.0));
    points.extend(corner(pos2(rect.right() - r, rect.bottom() - r), 0.0));
    points.extend(corner(pos2(rect.left() + r, rect.bottom() - r), 90.0));
    points
}

/// A popover's way in: from this scale at its arrow's tip, over this long.
pub(crate) const APPEAR_SCALE: f32 = 0.85;
pub(crate) const APPEAR: f64 = 0.2;
/// A submenu only fades in, faster (PopMenu's 0.1 s).
const SUBMENU_APPEAR: f64 = 0.1;

/// Brings the popover drawn in `ui` into view: faded in and, when it has an arrow, grown from
/// the arrow's `tip`. Counted from the first pass it is drawn after one it wasn't, so a
/// popover opened again comes in again.
pub(super) fn appear(ui: &mut egui::Ui, tip: Option<Pos2>) {
    let ctx = ui.ctx().clone();
    let key = ui.layer_id().id.with("appear");
    let (pass, now) = (ctx.cumulative_pass_nr(), ctx.input(|i| i.time));
    let since = match ctx.data(|d| d.get_temp::<(u64, f64)>(key)) {
        Some((last, since)) if last + 1 >= pass => since,
        _ => now,
    };
    ctx.data_mut(|d| d.insert_temp(key, (pass, since)));
    let span = if tip.is_some() { APPEAR } else { SUBMENU_APPEAR };
    let t = (((now - since) / span) as f32).clamp(0.0, 1.0);
    if t < 1.0 {
        ctx.request_repaint();
    }
    let eased = egui::emath::easing::cubic_out(t);
    ui.multiply_opacity(eased);
    if let Some(tip) = tip {
        // Scaled about the tip: p ↦ s·p + (1 − s)·tip. The pointer is tested through it too.
        let s = APPEAR_SCALE + (1.0 - APPEAR_SCALE) * eased;
        ctx.set_transform_layer(ui.layer_id(), egui::emath::TSTransform::new(tip.to_vec2() * (1.0 - s), s));
    }
}

/// Where the arrow of a popover at `rect` points: its tip.
pub(super) fn tip(rect: Rect, arrow_x: f32, edge: Edge) -> Pos2 {
    match edge {
        Edge::Below => pos2(arrow_x, rect.top() - ARROW.y),
        Edge::Above => pos2(arrow_x, rect.bottom() + ARROW.y),
        Edge::Right => pos2(rect.left() - ARROW.y, arrow_x),
    }
}

/// Whether the pointer went down this pass outside every one of `inside` and `anchor`.
pub(super) fn pressed_outside(ctx: &Context, inside: &[Rect], anchor: Rect) -> bool {
    ctx.input(|i| {
        i.pointer.any_pressed()
            && i.pointer.interact_pos().is_some_and(|p| !anchor.contains(p) && !inside.iter().any(|r| r.contains(p)))
    })
}

/// The frame with the arrow, for what a press inside counts.
pub(super) fn with_arrow(rect: Rect) -> Rect {
    // Either way it points: a few points more of the side than the arrow takes don't matter.
    rect.expand(ARROW.y)
}

// --- Panel ------------------------------------------------------------------------------------

const PANEL_WIDTH: f32 = 320.0;
const PANEL_PAD: f32 = 16.0;
const CARD_PAD: Vec2 = vec2(12.0, 11.0);
const ROW_GAP: f32 = 10.0;
const BLOCK_GAP: f32 = 8.0;
/// The pop-up button of a row with choices.
const POPUP_HEIGHT: f32 = 20.0;

/// The details panel under `anchor`; a row's choices open as a menu from its pop-up button.
pub(super) fn panel(ctx: &Context, id: Id, anchor: Rect, blocks: &[Block], icons: &Icons, view: Vec2) -> Outcome {
    let font = FontId::new(BODY, FontFamily::Proportional);
    let foot = FontId::new(FOOTNOTE, FontFamily::Proportional);
    let painter = ctx.layer_painter(egui::LayerId::new(Order::Foreground, id));
    let inner = PANEL_WIDTH - PANEL_PAD * 2.0;
    let line = painter.layout_no_wrap("Hg".into(), font.clone(), Color32::WHITE).size().y;
    let row_height = |r: &Row| if r.choices.is_some() { line.max(POPUP_HEIGHT) } else { line };
    // Laid out once for the height, again below to draw.
    let notes: Vec<Option<Arc<Galley>>> = blocks
        .iter()
        .map(|b| match b {
            Block::Note { text } => Some(painter.layout(text.clone(), foot.clone(), SECONDARY, inner - 24.0)),
            Block::Card { .. } => None,
        })
        .collect();
    let mut height = PANEL_PAD * 2.0;
    for (i, block) in blocks.iter().enumerate() {
        if i > 0 {
            height += BLOCK_GAP;
        }
        height += match block {
            Block::Card { rows } => CARD_PAD.y * 2.0 + rows.iter().map(row_height).sum::<f32>() + ROW_GAP * rows.len().saturating_sub(1) as f32,
            Block::Note { .. } => notes[i].as_ref().map_or(0.0, |g| g.size().y) + 6.0,
        };
    }
    let (rect, arrow_x) = frame(anchor, vec2(PANEL_WIDTH, height), view, Edge::Below);
    let open_choices = id.with("choices");
    let mut outcome = Outcome::default();
    // A press in the open choices' menu is inside too.
    let menu_open = ctx.data(|d| d.get_temp::<(usize, usize, Rect)>(open_choices));
    outcome.dismissed = pressed_outside(ctx, &[with_arrow(rect)], anchor) && !super::menu::is_over(ctx, id.with("menu"));

    let mut asked_choices = None;
    Area::new(id).fixed_pos(rect.min).order(Order::Foreground).show(ctx, |ui| {
        let rect = Rect::from_min_size(ui.max_rect().min, rect.size());
        ui.allocate_exact_size(rect.size(), Sense::hover());
        appear(ui, Some(tip(rect, arrow_x, Edge::Below)));
        let painter = ui.painter();
        chrome(painter, rect, Some((arrow_x, Edge::Below)));
        let left = rect.left() + PANEL_PAD;
        let mut y = rect.top() + PANEL_PAD;
        for (i, block) in blocks.iter().enumerate() {
            if i > 0 {
                y += BLOCK_GAP;
            }
            match block {
                Block::Card { rows } => {
                    let h = CARD_PAD.y * 2.0 + rows.iter().map(row_height).sum::<f32>() + ROW_GAP * rows.len().saturating_sub(1) as f32;
                    let card = Rect::from_min_size(pos2(left, y), vec2(inner, h));
                    painter.rect_filled(card, 8, CARD);
                    let mut ry = card.top() + CARD_PAD.y;
                    for (j, row) in rows.iter().enumerate() {
                        let rh = row_height(row);
                        let mid = ry + rh / 2.0;
                        let label = painter.layout_no_wrap(row.label.clone(), font.clone(), SECONDARY);
                        painter.galley(pos2(card.left() + CARD_PAD.x, mid - label.size().y / 2.0), label, SECONDARY);
                        let right = card.right() - CARD_PAD.x;
                        if row.choices.is_some() {
                            let button = popup(painter, &row.value, &font, pos2(right, mid));
                            let response = ui.interact(button, id.with(("popup", i, j)), Sense::click());
                            if response.clicked() {
                                asked_choices = Some((i, j, button, menu_open.is_some_and(|(a, b, _)| (a, b) == (i, j))));
                            }
                        } else {
                            spans(painter, &row.value, &font, icons, pos2(right, mid));
                        }
                        ry += rh + ROW_GAP;
                    }
                    y += h;
                }
                Block::Note { .. } => {
                    if let Some(g) = &notes[i] {
                        painter.galley(pos2(left + 12.0, y), g.clone(), SECONDARY);
                        y += g.size().y + 6.0;
                    }
                }
            }
        }
    });

    // The pop-up's menu: opened or closed by its button, closed by a choice or a press elsewhere.
    match asked_choices {
        Some((_, _, _, true)) => close_choices(ctx, open_choices),
        Some((i, j, button, false)) => ctx.data_mut(|d| {
            d.insert_temp(open_choices, (i, j, button));
        }),
        None => {}
    }
    if let Some((i, j, button)) = ctx.data(|d| d.get_temp::<(usize, usize, Rect)>(open_choices))
        && let Some(Block::Card { rows }) = blocks.get(i)
        && let Some(sections) = rows.get(j).and_then(|r| r.choices.as_ref())
    {
        let menu = super::menu::menu(ctx, id.with("menu"), button, sections, view, Edge::Below, icons);
        if menu.chosen.is_some() || (menu.dismissed && asked_choices.is_none()) {
            close_choices(ctx, open_choices);
        }
        outcome.chosen = menu.chosen;
    }
    if outcome.dismissed {
        close_choices(ctx, open_choices);
    }
    outcome
}

fn close_choices(ctx: &Context, key: Id) {
    ctx.data_mut(|d| {
        d.remove::<(usize, usize, Rect)>(key);
    });
}

/// A row's value, right-aligned at `right_mid`: each span's icon, then its text.
fn spans(painter: &Painter, spans: &[Span], font: &FontId, icons: &Icons, right_mid: Pos2) {
    let mut parts = Vec::new();
    for (k, s) in spans.iter().enumerate() {
        if k > 0 {
            parts.push((None, 6.0));
        }
        if let Some((tex, size)) = s.icon.as_ref().and_then(|n| icons.get(n)) {
            parts.push((Some(Part::Icon(*tex, *size)), size.x));
            parts.push((None, 6.0));
        }
        let color = if s.quiet { TERTIARY } else { Color32::WHITE };
        let g = painter.layout_no_wrap(s.text.clone(), font.clone(), color);
        let w = g.size().x;
        parts.push((Some(Part::Text(g, color)), w));
    }
    let mut x = right_mid.x - parts.iter().map(|(_, w)| w).sum::<f32>();
    for (part, w) in parts {
        match part {
            Some(Part::Icon(tex, size)) => {
                icon(painter, tex, size, pos2(x + size.x / 2.0, right_mid.y), Color32::WHITE);
            }
            Some(Part::Text(g, color)) => {
                let h = g.size().y;
                painter.galley(pos2(x, right_mid.y - h / 2.0), g, color);
            }
            None => {}
        }
        x += w;
    }
}

enum Part {
    Icon(egui::TextureId, Vec2),
    Text(Arc<Galley>, Color32),
}

/// A pop-up button ending at `right_mid`: the value, then the accent's square of chevrons.
/// Returns its frame.
fn popup(painter: &Painter, value: &[Span], font: &FontId, right_mid: Pos2) -> Rect {
    let text = value.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" ");
    let title = weighted(painter, &text, font, Color32::WHITE, SEMIBOLD, f32::INFINITY);
    let square = 16.0;
    let width = 8.0 + title.size().x + 6.0 + square + 2.0;
    let rect = Rect::from_min_size(pos2(right_mid.x - width, right_mid.y - POPUP_HEIGHT / 2.0), vec2(width, POPUP_HEIGHT));
    painter.rect_filled(rect, 5, Color32::from_white_alpha(60));
    painter.galley(pos2(rect.left() + 8.0, rect.center().y - title.size().y / 2.0), title, Color32::WHITE);
    let sq = Rect::from_center_size(pos2(rect.right() - 2.0 - square / 2.0, rect.center().y), Vec2::splat(square));
    painter.rect_filled(sq, 4, ACCENT);
    let stroke = Stroke::new(1.4, Color32::WHITE);
    let c = sq.center();
    painter.line_segment([c + vec2(-3.0, -1.5), c + vec2(0.0, -4.5)], stroke);
    painter.line_segment([c + vec2(0.0, -4.5), c + vec2(3.0, -1.5)], stroke);
    painter.line_segment([c + vec2(-3.0, 1.5), c + vec2(0.0, 4.5)], stroke);
    painter.line_segment([c + vec2(0.0, 4.5), c + vec2(3.0, 1.5)], stroke);
    rect
}

/// `s` at `weight` on SF's weight axis, wrapped at `width`.
pub(super) fn weighted(painter: &Painter, s: &str, font: &FontId, color: Color32, weight: f32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.append(s, 0.0, super::fonts::format(font.clone(), color, weight));
    job.wrap = TextWrapping { max_width: width, ..Default::default() };
    painter.layout_job(job)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_and_its_arrow_fill_as_one_shape_with_no_overlap() {
        // Arrow in the middle and pushed to either end, as `frame` may place it.
        let rect = Rect::from_min_size(pos2(100.0, 50.0), vec2(200.0, 120.0));
        let r = f32::from(RADIUS) + ARROW.x / 2.0;
        for arrow_x in [rect.center().x, rect.left() + r, rect.right() - r] {
            for (edge, centre, tip_y, sign) in [
                (Edge::Below, pos2(arrow_x, rect.top() + 1.0), rect.top() - ARROW.y, 1.0),
                // Turned over, the outline runs the other way round.
                (Edge::Above, pos2(arrow_x, rect.bottom() - 1.0), rect.bottom() + ARROW.y, -1.0),
            ] {
                let points = outline(rect, Some((arrow_x, edge)));
                // Each slice of the fan turns the same way: none folds back over another.
                for (i, a) in points.iter().enumerate() {
                    let b = points[(i + 1) % points.len()];
                    let turn = sign * ((*a - centre).x * (b - centre).y - (*a - centre).y * (b - centre).x);
                    assert!(turn >= 0.0, "{edge:?}: slice {i} at arrow {arrow_x} folds back: {turn}");
                }
                assert!(points.iter().any(|p| (p.y - tip_y).abs() < 0.01), "{edge:?}: the tip is in it");
            }
        }
    }

    #[test]
    fn a_popover_to_the_right_points_left_at_what_opened_it() {
        let view = vec2(1000.0, 600.0);
        let anchor = Rect::from_min_size(pos2(100.0, 300.0), vec2(44.0, 44.0));
        let (rect, y) = frame(anchor, vec2(200.0, 150.0), view, Edge::Right);
        assert_eq!((rect.left(), y), (anchor.right() + GAP + ARROW.y, anchor.center().y));
        assert_eq!(tip(rect, y, Edge::Right), pos2(anchor.right() + GAP, y));
        let points = outline(rect, Some((y, Edge::Right)));
        assert!(points.contains(&pos2(rect.left() - ARROW.y, y)), "the tip is in it");
        assert!(points.iter().all(|p| p.x >= rect.left() - ARROW.y && p.y >= rect.top() && p.y <= rect.bottom()));
    }

    #[test]
    fn a_popover_stays_inside_the_view_with_its_arrow_at_what_opened_it() {
        let view = vec2(1000.0, 600.0);
        let anchor = Rect::from_min_size(pos2(400.0, 12.0), vec2(200.0, 40.0));
        let (rect, arrow) = frame(anchor, vec2(320.0, 300.0), view, Edge::Below);
        assert_eq!((rect.center().x, rect.top(), arrow), (500.0, anchor.bottom() + GAP + ARROW.y, 500.0));
        // Above: its bottom an arrow's height over the anchor.
        let (rect, _) = frame(anchor, vec2(320.0, 300.0), view, Edge::Above);
        assert_eq!(rect.bottom(), anchor.top() - GAP - ARROW.y);
        // Near the right edge: moved in, the arrow still under the anchor's middle.
        let (rect, arrow) = frame(Rect::from_min_size(pos2(940.0, 12.0), vec2(32.0, 40.0)), vec2(320.0, 300.0), view, Edge::Below);
        assert_eq!((rect.right(), arrow), (992.0, 956.0));
    }
}
