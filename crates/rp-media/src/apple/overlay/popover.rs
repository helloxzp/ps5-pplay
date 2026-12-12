//! Popovers drawn by the overlay, as macOS 15 draws them in the dark: a material panel with an
//! arrow at what opened it. Two kinds: a menu (`PopMenu` in the app: rows with a check mark,
//! the row under the pointer lit in the accent colour) and a panel of cards (the stream's
//! details: names on the left, values on the right, notes between).
//!
//! The app sends the content; which popover is open, and where, is kept here.

use egui::epaint::text::{TextWrapping, VariationCoords};
use egui::epaint::{Mesh, Vertex};
use egui::text::LayoutJob;
use egui::{
    Area, Color32, Context, FontFamily, FontId, Galley, Id, Order, Painter, Pos2, Rect, Sense,
    Stroke, TextFormat, Vec2, pos2, vec2,
};
use serde::Deserialize;
use std::sync::Arc;

use super::paint::BACKDROP;
use super::ui::{Icons, SECONDARY, SEMIBOLD};

/// A menu's group of rows, under an optional title.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Section {
    #[serde(default)]
    pub title: Option<String>,
    pub items: Vec<Item>,
}

/// A row of a menu: chosen, it sends `id`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Item {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub checked: bool,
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
const ARROW: Vec2 = vec2(22.0, 10.0);
const RADIUS: u8 = 12;
/// The panel's material over its blurred backdrop.
// ponytail: matched by eye to a screenshot (2026-12-13); a closer match needs the system's
// popover material measured over a flat colour.
const MATERIAL: Color32 = Color32::from_rgba_premultiplied(26, 26, 26, 180);
const BORDER: Color32 = Color32::from_rgba_premultiplied(40, 40, 40, 40);
/// The system's accent, blue.
pub(super) const ACCENT: Color32 = Color32::from_rgb(10, 132, 255);
/// `.tertiary` on white in the dark.
const TERTIARY: Color32 = Color32::from_rgba_premultiplied(66, 66, 66, 66);
/// A card: `.white.opacity(0.06)` at 8 points (before glass).
const CARD: Color32 = Color32::from_rgba_premultiplied(15, 15, 15, 15);
const BODY: f32 = 13.0;
/// `.footnote` and `.caption` on the Mac.
const FOOTNOTE: f32 = 10.0;

/// What the popover's frame does this pass.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Outcome {
    /// A row chosen: its id.
    pub chosen: Option<String>,
    /// The pointer pressed outside the popover and what opened it: it should close.
    pub dismissed: bool,
}

/// The popover's frame: under `anchor` (its arrow at its middle), kept inside `view`, `size`
/// large. `t` fades it.
fn frame(anchor: Rect, size: Vec2, view: Vec2) -> (Rect, f32) {
    let top = anchor.bottom() + ARROW.y;
    let left = (anchor.center().x - size.x / 2.0).clamp(8.0, (view.x - 8.0 - size.x).max(8.0));
    let rect = Rect::from_min_size(pos2(left, top), size);
    let arrow_x = anchor.center().x.clamp(rect.left() + f32::from(RADIUS) + ARROW.x / 2.0, rect.right() - f32::from(RADIUS) - ARROW.x / 2.0);
    (rect, arrow_x)
}

/// The panel and its arrow: the blurred picture, the material, a hairline edge.
fn chrome(painter: &Painter, rect: Rect, arrow_x: f32) {
    // One outline, the arrow part of it, filled once: two shapes would overlap (and each
    // soften its edge) where the arrow meets the panel, drawing the translucent material twice
    // in a line there. The hairline over the outline keeps its edge smooth.
    let outline = outline(rect, arrow_x);
    // Every point of the outline is in plain sight from just under the arrow's base.
    let centre = pos2(arrow_x, rect.top() + 1.0);
    let fan = |texture: egui::TextureId, color: Color32| {
        let mut mesh = Mesh::with_texture(texture);
        mesh.vertices.push(Vertex { pos: centre, uv: Pos2::ZERO, color });
        mesh.vertices.extend(outline.iter().map(|&pos| Vertex { pos, uv: Pos2::ZERO, color }));
        let n = outline.len() as u32;
        mesh.indices.extend((0..n).flat_map(|i| [0, 1 + i, 1 + (i + 1) % n]));
        mesh
    };
    painter.add(fan(BACKDROP, Color32::WHITE));
    painter.add(fan(egui::TextureId::default(), MATERIAL));
    painter.add(egui::epaint::PathShape::closed_line(outline, Stroke::new(0.5, BORDER)));
}

/// The panel's rounded rectangle with the arrow in its top edge at `arrow_x`, clockwise from
/// the top left corner's start.
fn outline(rect: Rect, arrow_x: f32) -> Vec<Pos2> {
    let r = f32::from(RADIUS);
    let corner = |centre: Pos2, from: f32| {
        (0..=8).map(move |i| {
            let a = (from + 90.0 * i as f32 / 8.0).to_radians();
            centre + vec2(a.cos(), a.sin()) * r
        })
    };
    let mut points: Vec<Pos2> = corner(pos2(rect.left() + r, rect.top() + r), 180.0).collect();
    points.extend([
        pos2(arrow_x - ARROW.x / 2.0, rect.top()),
        pos2(arrow_x, rect.top() - ARROW.y),
        pos2(arrow_x + ARROW.x / 2.0, rect.top()),
    ]);
    points.extend(corner(pos2(rect.right() - r, rect.top() + r), 270.0));
    points.extend(corner(pos2(rect.right() - r, rect.bottom() - r), 0.0));
    points.extend(corner(pos2(rect.left() + r, rect.bottom() - r), 90.0));
    points
}

/// Whether the pointer went down this pass outside `inside` and `anchor`.
fn pressed_outside(ctx: &Context, inside: Rect, anchor: Rect) -> bool {
    ctx.input(|i| {
        i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !inside.contains(p) && !anchor.contains(p))
    })
}

// --- Menu -------------------------------------------------------------------------------------

const ROW: f32 = 22.0;
const MENU_PAD: f32 = 5.0;
const ROW_PAD: f32 = 8.0;
const CHECK: f32 = 12.0;

/// A menu under `anchor`, as `PopMenu` lays one out; `id` keeps its hover apart from others'.
pub(super) fn menu(ctx: &Context, id: Id, anchor: Rect, sections: &[Section], view: Vec2) -> Outcome {
    let font = FontId::new(BODY, FontFamily::Proportional);
    let caption = FontId::new(FOOTNOTE, FontFamily::Proportional);
    let painter = ctx.layer_painter(egui::LayerId::new(Order::Foreground, id));
    let titles: Vec<Vec<Arc<Galley>>> = sections
        .iter()
        .map(|s| s.items.iter().map(|i| painter.layout_no_wrap(i.title.clone(), font.clone(), Color32::WHITE)).collect())
        .collect();
    let headers: Vec<Option<Arc<Galley>>> =
        sections.iter().map(|s| s.title.as_ref().map(|t| weighted(&painter, t, &caption, SECONDARY, SEMIBOLD, f32::INFINITY))).collect();
    let widest = titles.iter().flatten().map(|g| g.size().x).fold(0.0, f32::max);
    let row_width = ROW_PAD * 2.0 + CHECK + 6.0 + widest + 16.0;
    let mut height = MENU_PAD * 2.0;
    for (i, s) in sections.iter().enumerate() {
        if i > 0 {
            height += 9.0;
        }
        height += headers[i].as_ref().map_or(0.0, |h| h.size().y + 6.0) + ROW * s.items.len() as f32;
    }
    let width = row_width.max(headers.iter().flatten().map(|h| h.size().x + ROW_PAD * 2.0).fold(0.0, f32::max)) + MENU_PAD * 2.0;
    let (rect, arrow_x) = frame(anchor, vec2(width, height), view);
    let mut outcome = Outcome { dismissed: pressed_outside(ctx, rect.expand2(vec2(0.0, ARROW.y)), anchor), ..Default::default() };

    Area::new(id).fixed_pos(rect.min).order(Order::Foreground).show(ctx, |ui| {
        let rect = Rect::from_min_size(ui.max_rect().min, rect.size());
        ui.allocate_exact_size(rect.size(), Sense::hover());
        let painter = ui.painter();
        chrome(painter, rect, arrow_x);
        let mut y = rect.top() + MENU_PAD;
        let left = rect.left() + MENU_PAD;
        for (i, section) in sections.iter().enumerate() {
            if i > 0 {
                painter.hline(rect.left() + MENU_PAD..=rect.right() - MENU_PAD, y + 4.5, Stroke::new(1.0, Color32::from_white_alpha(25)));
                y += 9.0;
            }
            if let Some(h) = &headers[i] {
                painter.galley(pos2(left + ROW_PAD, y + 3.0), h.clone(), SECONDARY);
                y += h.size().y + 6.0;
            }
            for (j, item) in section.items.iter().enumerate() {
                let row = Rect::from_min_size(pos2(left, y), vec2(rect.width() - MENU_PAD * 2.0, ROW));
                y += ROW;
                let response = ui.interact(row, id.with((i, j)), Sense::click());
                let lit = response.hovered();
                if lit {
                    painter.rect_filled(row, 5, ACCENT);
                }
                if item.checked {
                    check(painter, pos2(row.left() + ROW_PAD + CHECK / 2.0, row.center().y));
                }
                let title = &titles[i][j];
                painter.galley(pos2(row.left() + ROW_PAD + CHECK + 6.0, row.center().y - title.size().y / 2.0), title.clone(), Color32::WHITE);
                if response.clicked() {
                    outcome.chosen = Some(item.id.clone());
                }
            }
        }
    });
    outcome
}

/// A check mark, as SF's `checkmark` at the caption's size, bold.
fn check(painter: &Painter, center: Pos2) {
    let stroke = Stroke::new(1.6, Color32::WHITE);
    let a = center + vec2(-4.0, 0.0);
    let b = center + vec2(-1.2, 3.0);
    let c = center + vec2(4.0, -3.5);
    painter.line_segment([a, b], stroke);
    painter.line_segment([b, c], stroke);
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
    let (rect, arrow_x) = frame(anchor, vec2(PANEL_WIDTH, height), view);
    let open_choices = id.with("choices");
    let mut outcome = Outcome::default();
    // A press in the open choices' menu is inside too.
    let menu_open = ctx.data(|d| d.get_temp::<(usize, usize, Rect)>(open_choices));
    outcome.dismissed = pressed_outside(ctx, rect.expand2(vec2(0.0, ARROW.y)), anchor)
        && !ctx.input(|i| i.pointer.interact_pos()).is_some_and(|p| ctx.layer_id_at(p).is_some_and(|l| l.id == id.with("menu")));

    let mut asked_choices = None;
    Area::new(id).fixed_pos(rect.min).order(Order::Foreground).show(ctx, |ui| {
        let rect = Rect::from_min_size(ui.max_rect().min, rect.size());
        ui.allocate_exact_size(rect.size(), Sense::hover());
        let painter = ui.painter();
        chrome(painter, rect, arrow_x);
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
        let menu = menu(ctx, id.with("menu"), button, sections, view);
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
                painter.image(tex, Rect::from_center_size(pos2(x + size.x / 2.0, right_mid.y), size), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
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
fn weighted(painter: &Painter, s: &str, font: &FontId, color: Color32, weight: f32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.append(s, 0.0, TextFormat { font_id: font.clone(), color, coords: VariationCoords::new([("wght", weight)]), ..Default::default() });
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
            let points = outline(rect, arrow_x);
            let centre = pos2(arrow_x, rect.top() + 1.0);
            // Each slice of the fan turns the same way: none folds back over another.
            for (i, a) in points.iter().enumerate() {
                let b = points[(i + 1) % points.len()];
                let turn = (*a - centre).x * (b - centre).y - (*a - centre).y * (b - centre).x;
                assert!(turn >= 0.0, "slice {i} at arrow {arrow_x} folds back: {turn}");
            }
            assert!(points.iter().any(|p| (p.y - (rect.top() - ARROW.y)).abs() < 0.01), "the tip is in it");
        }
    }

    #[test]
    fn a_popover_stays_inside_the_view_with_its_arrow_at_what_opened_it() {
        let view = vec2(1000.0, 600.0);
        let (rect, arrow) = frame(Rect::from_min_size(pos2(400.0, 12.0), vec2(200.0, 40.0)), vec2(320.0, 300.0), view);
        assert_eq!((rect.center().x, rect.top(), arrow), (500.0, 62.0, 500.0));
        // Near the right edge: moved in, the arrow still under the anchor's middle.
        let (rect, arrow) = frame(Rect::from_min_size(pos2(940.0, 12.0), vec2(32.0, 40.0)), vec2(320.0, 300.0), view);
        assert_eq!((rect.right(), arrow), (992.0, 956.0));
    }

    fn pass(ctx: &Context, time: f64, events: Vec<egui::Event>, draw: impl Fn(&Context) -> Outcome) -> Outcome {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 600.0))), time: Some(time), events, ..Default::default() };
        let mut outcome = Outcome::default();
        let mut out = ctx.run_ui(input, |ui| outcome = draw(ui.ctx()));
        out.textures_delta.clear();
        outcome
    }

    #[test]
    fn a_menu_row_clicked_is_chosen_and_a_press_elsewhere_dismisses() {
        let ctx = Context::default();
        let sections = vec![
            Section { title: None, items: vec![Item { id: "mute".into(), title: "静音".into(), checked: false }] },
            Section { title: Some("音量".into()), items: vec![Item { id: "volume.0".into(), title: "2.0x".into(), checked: true }] },
        ];
        let anchor = Rect::from_min_size(pos2(484.0, 12.0), vec2(32.0, 32.0));
        let id = Id::unique("test.menu");
        let draw = |c: &Context| menu(c, id, anchor, &sections, vec2(1000.0, 600.0));
        pass(&ctx, 0.0, vec![], draw);
        pass(&ctx, 0.1, vec![], draw);
        let area = ctx.memory(|m| m.area_rect(id)).expect("the menu");
        // The first row: 5 in from the menu's corner, 22 tall.
        let row = pos2(area.center().x, area.top() + MENU_PAD + ROW / 2.0);
        let press = |pressed| egui::Event::PointerButton { pos: row, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        pass(&ctx, 0.2, vec![egui::Event::PointerMoved(row), press(true)], draw);
        assert_eq!(pass(&ctx, 0.3, vec![press(false)], draw).chosen.as_deref(), Some("mute"));

        let away = pos2(100.0, 500.0);
        let outcome = pass(&ctx, 0.4, vec![egui::Event::PointerMoved(away), egui::Event::PointerButton { pos: away, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }], draw);
        assert!(outcome.dismissed && outcome.chosen.is_none());
    }
}
