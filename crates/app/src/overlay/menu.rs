//! A pop-up menu drawn by the overlay, as `PopMenu` lays one out: a popover with an arrow at
//! what opened it, its submenus beside their rows in panels of the same look. A row lights
//! under the pointer; a submenu opens when the pointer reaches its row and stays while the
//! pointer crosses to it; a press outside every level dismisses it.

use std::sync::Arc;

use egui::{Area, Color32, Context, FontFamily, FontId, Galley, Id, Order, Painter, Pos2, Rect, Sense, Stroke, Vec2, pos2, vec2};

use super::popover::{self, Edge, Item, Outcome, Section};
use super::parts::{self, icon};
use super::theme::{ACCENT, BODY, FOOTNOTE, SEMIBOLD, ink as plain, secondary, wash};
use super::ui::Icons;

const ROW: f32 = 22.0;
/// A level's own padding.
const PAD: f32 = 5.0;
const ROW_PAD: f32 = 8.0;
/// The check mark's room at a row's end, clear of its title.
const CHECK: f32 = 24.0;
/// The icons' column, when a row has one, and the gap to the titles.
const ICON: f32 = 18.0;
const ICON_GAP: f32 = 6.0;
/// A tile's round button, as the bar's.
const CIRCLE: f32 = 32.0;
const TILE_GAP: f32 = 12.0;
/// A slider's row, down to under its tick marks; its track, whose middle is `ROW / 2` down, the
/// room after it for the value, then for the button of the item that follows; its knob's radius.
const SLIDER_ROW: f32 = 28.0;
const TRACK: f32 = 180.0;
const VALUE: f32 = 40.0;
const BUTTON: f32 = 28.0;
const KNOB: f32 = 7.0;
/// A submenu laps over its parent this much, as a menu's does.
const OVERLAP: f32 = 2.0;
/// While the pointer heads for an open submenu, rows it crosses wait this long, once, before
/// one takes over (PopMenu's `holdUntil`).
const HOLD: f64 = 0.3;
/// The pointer's way over this long tells where it heads.
const TRAIL: f64 = 0.1;
/// Toward the submenu by at least this much across, or it is a drift along the list.
const PROGRESS: f32 = 6.0;
/// Levels deeper than this aren't looked for under the pointer.
const DEEPEST: usize = 8;

/// The menu of `sections` on `edge` of `anchor`. `id` keeps its levels and hover apart from
/// others'.
pub(super) fn menu(ctx: &Context, id: Id, anchor: Rect, sections: &[Section], view: Vec2, edge: Edge, icons: &Icons) -> Outcome {
    let painter = ctx.layer_painter(egui::LayerId::new(Order::Foreground, id));
    let open_id = id.with("open");
    let mut open: Vec<usize> = ctx.data(|d| d.get_temp(open_id)).unwrap_or_default();
    let was = open.clone();
    // Where the pointer has been over the last moment, oldest first.
    let trail_id = id.with("trail");
    let (now, at) = ctx.input(|i| (i.time, i.pointer.hover_pos()));
    let mut trail: Vec<(f64, Pos2)> = ctx.data(|d| d.get_temp(trail_id)).unwrap_or_default();
    trail.retain(|(t, _)| now - t <= TRAIL);
    if let Some(at) = at {
        trail.push((now, at));
    }
    ctx.data_mut(|d| d.insert_temp(trail_id, trail.clone()));

    // The first level under its arrow, then each open submenu beside its row.
    let first = lay_out(&painter, sections);
    let (rect, arrow_x) = popover::frame(anchor, first.size, view, edge);
    let mut levels: Vec<(&[Section], Laid, Rect)> = vec![(sections, first, rect)];
    for (depth, &k) in was.iter().enumerate() {
        let (parent, laid, frame) = levels.last().expect("the first level");
        let Some(item) = items(parent).nth(k).map(|(item, _)| item).filter(|i| !i.submenu.is_empty()) else {
            open.truncate(depth);
            break;
        };
        let row = laid.rows[k].translate(frame.min.to_vec2());
        let sub = lay_out(&painter, &item.submenu);
        let frame = submenu_frame(sub.size, row, *frame, view);
        levels.push((&item.submenu, sub, frame));
    }

    let frames: Vec<Rect> = levels.iter().enumerate().map(|(d, (_, _, r))| if d == 0 { popover::with_arrow(*r) } else { *r }).collect();
    let mut outcome = Outcome { dismissed: popover::pressed_outside(ctx, &frames, anchor), ..Default::default() };

    let mut hovered = None;
    let mut clicked = None;
    for (depth, (level, laid, frame)) in levels.iter().enumerate() {
        let arrow = (depth == 0).then_some((arrow_x, edge));
        let (h, c) = draw_level(ctx, level_id(id, depth), level, laid, *frame, arrow, open.get(depth).copied(), icons);
        // The deepest level is on top: its hover wins.
        if let Some(k) = h {
            hovered = Some((depth, k));
        }
        if let Some((k, chosen)) = c {
            clicked = Some((depth, k, chosen));
        }
    }

    if let Some((depth, k, chosen)) = clicked {
        let item = items(levels[depth].0).nth(k).expect("a row drawn").0;
        if item.submenu.is_empty() {
            outcome.chosen = Some(chosen);
            outcome.keep_open = item.keeps_open || item.slider.is_some();
        } else {
            open.truncate(depth);
            open.push(k);
        }
    } else if let Some((depth, k)) = hovered {
        let has_submenu = !items(levels[depth].0).nth(k).expect("a row drawn").0.submenu.is_empty();
        let child = levels.get(depth + 1).map(|(_, _, r)| *r);
        if open.get(depth) == Some(&k) {
            // Back on the row whose submenu is open: that one stays, the levels under it go.
            open.truncate(depth + 1);
        } else if child.is_some_and(|c| held(ctx, id, &trail, c)) {
            // Heading for the open submenu: the rows on the way don't take over.
            ctx.request_repaint();
        } else {
            open.truncate(depth);
            if has_submenu {
                open.push(k);
            }
        }
    } else if at.is_some_and(|p| frames.iter().any(|r| r.contains(p))) {
        // On a level but on no row (a header, a divider, the padding, a row turned off): as
        // it was. Closing here dropped a submenu as the pointer crossed its header.
    } else if at.is_some() && !open.is_empty() {
        // Off every level: the submenus close and no row stays lit, unless the pointer is on its
        // way to the deepest one across a corner outside them.
        let deepest = levels.last().map(|(_, _, r)| *r).expect("the first level");
        if levels.len() > 1 && held(ctx, id, &trail, deepest) {
            ctx.request_repaint();
        } else {
            open.clear();
        }
    }
    // A row chosen or a press outside: the caller closes the menu, drawn already this frame;
    // the next frame, without it, is asked for here (none came until the pointer moved).
    if open != was || outcome.dismissed || outcome.chosen.is_some() {
        ctx.request_repaint();
    }
    ctx.data_mut(|d| d.insert_temp(open_id, open));
    outcome
}

/// The pointer is over one of the levels of the menu `id`.
pub(super) fn is_over(ctx: &Context, id: Id) -> bool {
    let layer = ctx.input(|i| i.pointer.interact_pos()).and_then(|p| ctx.layer_id_at(p));
    layer.is_some_and(|l| (0..DEEPEST).any(|d| l.id == level_id(id, d)))
}

/// Forgets which submenus were open, for the menu to open fresh next time.
pub(super) fn reset(ctx: &Context, id: Id) {
    ctx.data_mut(|d| d.remove::<Vec<usize>>(id.with("open")));
}

/// The pointer heads for the open submenu at `child`, and the moment's grace that gives the
/// rows on the way hasn't run out. The grace starts once: moves within it don't stretch it,
/// or a hand's tremor toward a tall submenu would hold the row under the pointer off for good.
fn held(ctx: &Context, id: Id, trail: &[(f64, Pos2)], child: Rect) -> bool {
    let key = id.with("hold");
    let now = ctx.input(|i| i.time);
    let aiming = match (trail.first(), trail.last()) {
        (Some((_, from)), Some((_, to))) => is_aiming(*from, *to, child),
        _ => false,
    };
    if !aiming {
        ctx.data_mut(|d| d.remove::<f64>(key));
        return false;
    }
    let until = ctx.data_mut(|d| *d.get_temp_mut_or(key, now + HOLD));
    now < until
}

/// Moving from `from` to `to`, the pointer heads for `target`: `to` lies in the triangle
/// between `from` and the target's near edge, and it made some way toward it across
/// (`PopMenuGeometry.isAiming`).
fn is_aiming(from: Pos2, to: Pos2, target: Rect) -> bool {
    let right = target.center().x >= from.x;
    let toward = if right { to.x - from.x } else { from.x - to.x };
    if toward < PROGRESS {
        return false;
    }
    let x = if right { target.left() } else { target.right() };
    let (a, b, c) = (from, pos2(x, target.top()), pos2(x, target.bottom()));
    let side = |p: Pos2, q: Pos2, r: Pos2| (p.x - r.x) * (q.y - r.y) - (q.x - r.x) * (p.y - r.y);
    let (d1, d2, d3) = (side(to, a, b), side(to, b, c), side(to, c, a));
    let negative = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let positive = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(negative && positive)
}

fn level_id(id: Id, depth: usize) -> Id {
    if depth == 0 { id } else { id.with(("level", depth)) }
}

/// Every item, across sections, and whether its section lays out tiles.
fn items(sections: &[Section]) -> impl Iterator<Item = (&Item, bool)> {
    sections.iter().flat_map(|s| s.items.iter().map(move |i| (i, s.tiles)))
}

/// A submenu of `size` beside `row` of its parent `parent`: on the right, its first row level
/// with `row`, slightly over the parent; on the left when the right has no room; moved up or
/// down to stay in `view` (`PopMenuGeometry.submenuFrame`).
fn submenu_frame(size: Vec2, row: Rect, parent: Rect, view: Vec2) -> Rect {
    let mut x = parent.right() - OVERLAP;
    if x + size.x > view.x {
        x = parent.left() + OVERLAP - size.x;
    }
    let x = x.clamp(0.0, (view.x - size.x).max(0.0));
    let y = (row.top() - PAD).clamp(0.0, (view.y - size.y).max(0.0));
    Rect::from_min_size(pos2(x, y), size)
}

/// One level, laid out from its own corner.
struct Laid {
    size: Vec2,
    /// Each item's frame, across sections in order.
    rows: Vec<Rect>,
    /// Where a line parts two sections.
    dividers: Vec<f32>,
    headers: Vec<(Pos2, Arc<Galley>)>,
    /// A row's title, a tile's caption.
    texts: Vec<Arc<Galley>>,
    /// Rows have an icon column.
    icons: bool,
}

fn lay_out(painter: &Painter, sections: &[Section]) -> Laid {
    let font = FontId::new(BODY, FontFamily::Proportional);
    let caption = FontId::new(FOOTNOTE, FontFamily::Proportional);
    let icons = items(sections).any(|(i, tiles)| !tiles && i.icon.is_some());
    let gutter = if icons { ICON + ICON_GAP } else { 0.0 };
    let chevron = if items(sections).any(|(i, _)| !i.submenu.is_empty()) { 10.0 } else { 0.0 };
    let texts: Vec<Arc<Galley>> = items(sections)
        .map(|(i, tiles)| match tiles {
            true => painter.layout_no_wrap(i.caption.clone().unwrap_or_else(|| i.title.clone()), caption.clone(), Color32::WHITE),
            false => painter.layout_no_wrap(i.title.clone(), font.clone(), Color32::WHITE),
        })
        .collect();
    let headers: Vec<Option<Arc<Galley>>> = sections
        .iter()
        .map(|s| s.title.as_ref().map(|t| popover::weighted(painter, t, &caption, secondary(), SEMIBOLD, f32::INFINITY)))
        .collect();

    // Across: the widest row, tile strip or title.
    let mut inner = headers.iter().flatten().map(|h| h.size().x + ROW_PAD * 2.0).fold(0.0, f32::max);
    let mut k = 0;
    for s in sections {
        let texts = &texts[k..k + s.items.len()];
        k += s.items.len();
        inner = inner.max(match s.tiles {
            true => PAD * 2.0 + texts.iter().map(|t| t.size().x.max(CIRCLE)).sum::<f32>() + TILE_GAP * texts.len().saturating_sub(1) as f32,
            false => s.items.iter().zip(texts).map(|(i, t)| match i.slider {
                // One width whatever the value, so the menu holds still under the drag.
                Some(_) => ROW_PAD * 2.0 + TRACK + VALUE + BUTTON,
                None => ROW_PAD * 2.0 + gutter + t.size().x + CHECK + chevron,
            }).fold(0.0, f32::max),
        });
    }

    // Down: sections parted by a line, each under its title.
    let (mut rows, mut dividers, mut placed) = (Vec::new(), Vec::new(), Vec::new());
    let mut y = PAD;
    let mut k = 0;
    for (si, s) in sections.iter().enumerate() {
        if si > 0 {
            dividers.push(y + 4.5);
            y += 9.0;
        }
        if let Some(h) = &headers[si] {
            placed.push((pos2(PAD + ROW_PAD, y + 3.0), h.clone()));
            y += h.size().y + 6.0;
        }
        if s.tiles {
            let tall = CIRCLE + 5.0 + texts[k..k + s.items.len()].iter().map(|t| t.size().y).fold(0.0, f32::max);
            let mut x = PAD * 2.0;
            for t in &texts[k..k + s.items.len()] {
                let w = t.size().x.max(CIRCLE);
                rows.push(Rect::from_min_size(pos2(x, y + PAD), vec2(w, tall)));
                x += w + TILE_GAP;
            }
            y += tall + PAD * 2.0;
        } else {
            let mut after_slider = false;
            for i in &s.items {
                if i.slider.is_some() {
                    rows.push(Rect::from_min_size(pos2(PAD, y), vec2(inner - BUTTON, SLIDER_ROW)));
                    y += SLIDER_ROW;
                } else if after_slider {
                    // At the end of the slider's row.
                    rows.push(Rect::from_min_size(pos2(PAD + inner - BUTTON, y - SLIDER_ROW), vec2(BUTTON, ROW)));
                } else {
                    rows.push(Rect::from_min_size(pos2(PAD, y), vec2(inner, ROW)));
                    y += ROW;
                }
                after_slider = i.slider.is_some();
            }
        }
        k += s.items.len();
    }
    Laid { size: vec2(inner + PAD * 2.0, y + PAD), rows, dividers, headers: placed, texts, icons }
}

/// Draws a level at `frame`; `open` is its row whose submenu is open, lit with it. The row the
/// pointer is over, and the one clicked (or slid) with what it sends, if any.
#[allow(clippy::too_many_arguments)]
fn draw_level(
    ctx: &Context,
    id: Id,
    sections: &[Section],
    laid: &Laid,
    frame: Rect,
    arrow: Option<(f32, Edge)>,
    open: Option<usize>,
    icons: &Icons,
) -> (Option<usize>, Option<(usize, String)>) {
    let (mut hovered, mut clicked) = (None, None);
    Area::new(id).fixed_pos(frame.min).order(Order::Foreground).show(ctx, |ui| {
        let rect = Rect::from_min_size(ui.max_rect().min, laid.size);
        ui.allocate_exact_size(rect.size(), Sense::hover());
        let at = rect.min.to_vec2();
        let arrow = arrow.map(|(x, edge)| match edge {
            popover::Edge::Right => (x + rect.top() - frame.top(), edge),
            _ => (x + rect.left() - frame.left(), edge),
        });
        popover::appear(ui, arrow.map(|(x, edge)| popover::tip(rect, x, edge)));
        let painter = ui.painter();
        popover::chrome(painter, rect, arrow);
        for y in &laid.dividers {
            painter.hline(rect.left() + PAD..=rect.right() - PAD, rect.top() + y, Stroke::new(1.0, wash(25)));
        }
        for (p, g) in &laid.headers {
            painter.galley(*p + at, g.clone(), secondary());
        }
        let gutter = if laid.icons { ICON + ICON_GAP } else { 0.0 };
        let mut after_slider = false;
        for (k, (item, tile)) in items(sections).enumerate() {
            let r = laid.rows[k].translate(at);
            let response = ui.interact(r, id.with(k), if item.slider.is_some() { Sense::click_and_drag() } else { Sense::click() });
            // One row lit a level: the one whose submenu is open, else the one under the pointer.
            let lit = item.enabled && open.map_or(response.hovered(), |o| o == k);
            if item.enabled && response.hovered() {
                hovered = Some(k);
            }
            let text = &laid.texts[k];
            if let Some(s) = item.slider {
                let middle = r.top() + ROW / 2.0;
                let track = Rect::from_min_max(pos2(r.left() + ROW_PAD, middle - 2.0), pos2(r.right() - ROW_PAD - VALUE, middle + 2.0));
                let step = response.interact_pointer_pos().filter(|_| item.enabled).map_or(s.at, |p| {
                    (((p.x - track.left()) / track.width()).clamp(0.0, 1.0) * s.of as f32).round() as u32
                });
                if step != s.at {
                    clicked = Some((k, format!("{}.{step}", item.id)));
                }
                let knob = pos2(track.left() + track.width() * (step as f32 / s.of as f32).min(1.0), track.center().y);
                // A mark a step, the ends' and the middle's longer.
                for n in 0..=s.of {
                    let x = track.left() + track.width() * (n as f32 / s.of as f32);
                    let (tall, ink) = if n * 2 % s.of == 0 { (6.0, 150) } else { (3.0, 80) };
                    painter.vline(x, middle + KNOB + 2.0..=middle + KNOB + 2.0 + tall, Stroke::new(1.0, wash(ink)));
                }
                painter.rect_filled(track, 2.0, wash(40));
                painter.rect_filled(Rect::from_min_max(track.min, pos2(knob.x, track.bottom())), 2.0, ACCENT);
                painter.circle_filled(knob + vec2(0.0, 0.5), KNOB + 0.5, Color32::from_black_alpha(60));
                painter.circle_filled(knob, KNOB, Color32::from_gray(236));
                painter.galley_with_override_text_color(pos2(r.right() - ROW_PAD - text.size().x, middle - parts::middle(text)), text.clone(), plain());
                after_slider = true;
                continue;
            }
            let button = std::mem::take(&mut after_slider);
            if item.enabled && response.clicked() {
                clicked = Some((k, item.id.clone()));
            }
            if tile {
                // `.white.opacity(lit ? 0.3 : 0.14)`, all at 0.4 when it can't be pressed.
                let dim = if item.enabled { 1.0 } else { 0.4 };
                let centre = pos2(r.center().x, r.top() + CIRCLE / 2.0);
                painter.circle_filled(centre, CIRCLE / 2.0, wash(if lit { 77 } else { 36 }).gamma_multiply(dim));
                if let Some((tex, g)) = item.icon.as_ref().and_then(|n| icons.get(n)) {
                    icon(painter, *tex, *g, centre, plain().gamma_multiply(dim));
                }
                let ink = if lit { plain() } else { secondary() };
                painter.galley_with_override_text_color(pos2(r.center().x - text.size().x / 2.0, r.top() + CIRCLE + 5.0), text.clone(), ink.gamma_multiply(dim));
                continue;
            }
            if button {
                // A round button as the tiles are, not a row lit in the accent.
                painter.circle_filled(r.center(), r.height().min(r.width()) / 2.0, wash(if lit { 77 } else { 28 }));
                if let Some((tex, g)) = item.icon.as_ref().and_then(|n| icons.get(n)) {
                    icon(painter, *tex, *g, r.center(), if item.enabled { plain() } else { secondary() });
                }
                continue;
            }
            if lit {
                painter.rect_filled(r, 5, ACCENT);
            }
            // White on the accent; else the theme's.
            let ink = if lit { Color32::WHITE } else if item.enabled { plain() } else { secondary() };
            if let Some((tex, g)) = item.icon.as_ref().and_then(|n| icons.get(n)) {
                icon(painter, *tex, *g, pos2(r.left() + ROW_PAD + ICON / 2.0, r.center().y), ink);
            }
            painter.galley_with_override_text_color(pos2(r.left() + ROW_PAD + gutter, r.center().y - parts::middle(text)), text.clone(), ink);
            if !item.submenu.is_empty() {
                chevron(painter, pos2(r.right() - ROW_PAD - 2.0, r.center().y), ink);
            } else if item.checked {
                check(painter, pos2(r.right() - ROW_PAD - 5.0, r.center().y), ink);
            }
        }
    });
    (hovered, clicked)
}

/// A check mark, as SF's `checkmark` at the caption's size, bold.
fn check(painter: &Painter, centre: Pos2, ink: Color32) {
    let stroke = Stroke::new(1.6, ink);
    let (a, b, c) = (centre + vec2(-4.0, 0.0), centre + vec2(-1.2, 3.0), centre + vec2(4.0, -3.5));
    painter.line_segment([a, b], stroke);
    painter.line_segment([b, c], stroke);
}

/// `chevron.right` at the caption's size, semibold, its point at `tip`.
fn chevron(painter: &Painter, tip: Pos2, ink: Color32) {
    let stroke = Stroke::new(1.4, ink);
    painter.line_segment([tip + vec2(-3.5, -4.0), tip], stroke);
    painter.line_segment([tip, tip + vec2(-3.5, 4.0)], stroke);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, title: &str) -> Item {
        Item {
            id: id.into(),
            title: title.into(),
            icon: None,
            caption: None,
            checked: false,
            enabled: true,
            keeps_open: false,
            slider: None,
            submenu: vec![],
        }
    }

    fn rows(items: Vec<Item>) -> Section {
        Section { title: None, tiles: false, items }
    }

    fn pass(ctx: &Context, time: f64, events: Vec<egui::Event>, draw: impl Fn(&Context) -> Outcome) -> Outcome {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 600.0))), time: Some(time), events, ..Default::default() };
        let mut outcome = Outcome::default();
        let mut out = ctx.run_ui(input, |ui| outcome = draw(ui.ctx()));
        out.textures_delta.clear();
        outcome
    }

    fn press(at: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }
    }

    #[test]
    fn a_menu_row_clicked_is_chosen_and_a_press_elsewhere_dismisses() {
        let ctx = Context::default();
        let sections = vec![
            rows(vec![item("mute", "静音")]),
            Section { title: Some("音量".into()), tiles: false, items: vec![Item { checked: true, ..item("volume.0", "2.0x") }] },
        ];
        let anchor = Rect::from_min_size(pos2(484.0, 12.0), vec2(32.0, 32.0));
        let id = Id::unique("test.menu");
        let draw = |c: &Context| menu(c, id, anchor, &sections, vec2(1000.0, 600.0), Edge::Below, &Icons::new());
        pass(&ctx, 0.0, vec![], draw);
        pass(&ctx, 0.1, vec![], draw);
        let area = ctx.memory(|m| m.area_rect(id)).expect("the menu");
        // The first row: 5 in from the menu's corner, 22 tall.
        let row = pos2(area.center().x, area.top() + PAD + ROW / 2.0);
        pass(&ctx, 0.2, vec![egui::Event::PointerMoved(row), press(row, true)], draw);
        assert_eq!(pass(&ctx, 0.3, vec![press(row, false)], draw).chosen.as_deref(), Some("mute"));

        let away = pos2(100.0, 500.0);
        let outcome = pass(&ctx, 0.4, vec![egui::Event::PointerMoved(away), press(away, true)], draw);
        assert!(outcome.dismissed && outcome.chosen.is_none());
    }

    #[test]
    fn a_slider_sends_its_step_as_it_is_dragged_and_the_menu_stays() {
        let ctx = Context::default();
        let output = Item { submenu: vec![rows(vec![item("output.a", "扬声器")])], ..item("output", "输出") };
        let sections = vec![rows(vec![Item { slider: Some(popover::Slider { at: 10, of: 20 }), ..item("volume", "1.0x") }, output])];
        let anchor = Rect::from_min_size(pos2(484.0, 12.0), vec2(32.0, 32.0));
        let id = Id::unique("test.slider");
        let draw = |c: &Context| menu(c, id, anchor, &sections, vec2(1000.0, 600.0), Edge::Below, &Icons::new());
        // Full size before it is measured.
        for i in 0..30 {
            pass(&ctx, i as f64 / 60.0, vec![], draw);
        }
        let area = ctx.memory(|m| m.area_rect(id)).expect("the menu");
        let at = |t: f32| pos2(area.left() + PAD + ROW_PAD + TRACK * t, area.top() + PAD + ROW / 2.0);
        // Pressed where it stands: nothing to send.
        pass(&ctx, 1.0, vec![egui::Event::PointerMoved(at(0.5))], draw);
        assert_eq!(pass(&ctx, 1.02, vec![press(at(0.5), true)], draw).chosen, None);
        let dragged = pass(&ctx, 1.04, vec![egui::Event::PointerMoved(at(0.75))], draw);
        assert_eq!((dragged.chosen.as_deref(), dragged.keep_open), (Some("volume.15"), true));
        // Past the end, off the menu: the last step, and the menu isn't dismissed.
        let past = pass(&ctx, 1.06, vec![egui::Event::PointerMoved(pos2(990.0, 500.0))], draw);
        assert_eq!((past.chosen.as_deref(), past.dismissed), (Some("volume.20"), false));
        pass(&ctx, 1.08, vec![press(pos2(990.0, 500.0), false)], draw);
        assert_eq!(pass(&ctx, 1.1, vec![egui::Event::PointerMoved(at(0.2))], draw).chosen, None, "let go");

        // The button at its end opens the outputs; back on the slider they close.
        let open = || ctx.data(|d| d.get_temp::<Vec<usize>>(id.with("open")));
        assert!((area.height() - PAD * 2.0 - SLIDER_ROW).abs() <= 1.0, "one row: {area:?}");
        let button = pos2(area.right() - PAD - BUTTON / 2.0, at(0.0).y);
        pass(&ctx, 1.3, vec![egui::Event::PointerMoved(button)], draw);
        pass(&ctx, 1.32, vec![], draw);
        assert_eq!(open(), Some(vec![1]));
        pass(&ctx, 1.6, vec![egui::Event::PointerMoved(at(0.2))], draw);
        pass(&ctx, 1.62, vec![], draw);
        assert_eq!(open(), Some(vec![]));
    }

    #[test]
    fn a_submenu_opens_beside_its_row_above_the_anchor_and_its_rows_are_chosen() {
        let ctx = Context::default();
        let quality = Item { submenu: vec![rows(vec![item("q.low", "流畅"), item("q.high", "清晰")])], ..item("quality", "画质") };
        let sections = vec![rows(vec![quality, item("fit", "画面适配")])];
        // At the bottom of the view, as the quick menu's Picture pill.
        let anchor = Rect::from_min_size(pos2(450.0, 540.0), vec2(100.0, 36.0));
        let id = Id::unique("test.submenu");
        let draw = |c: &Context| menu(c, id, anchor, &sections, vec2(1000.0, 600.0), Edge::Above, &Icons::new());
        pass(&ctx, 0.0, vec![], draw);
        pass(&ctx, 0.02, vec![], draw);
        let area = ctx.memory(|m| m.area_rect(id)).expect("the menu");
        assert!(area.bottom() <= anchor.top() - 7.0, "above the pill: {area:?}");

        // The pointer on the first row: its submenu opens on the right, level with it.
        let row = pos2(area.center().x, area.top() + PAD + ROW / 2.0);
        pass(&ctx, 0.04, vec![egui::Event::PointerMoved(row)], draw);
        pass(&ctx, 0.06, vec![], draw);
        pass(&ctx, 0.08, vec![], draw);
        let sub = ctx.memory(|m| m.area_rect(level_id(id, 1))).expect("the submenu");
        assert!((sub.left() - (area.right() - OVERLAP)).abs() <= 1.0 && (sub.top() - area.top()).abs() <= 1.0, "{sub:?} beside {area:?}");

        // On the submenu but on no row (its padding, as a header or a divider): it stays.
        let padding = pos2(sub.center().x, sub.top() + 2.0);
        for i in 0..20 {
            pass(&ctx, 0.081 + i as f64 * 0.001, vec![egui::Event::PointerMoved(padding)], draw);
        }
        assert_eq!(ctx.data(|d| d.get_temp::<Vec<usize>>(id.with("open"))), Some(vec![0]), "the submenu stays");

        // Its second row, clicked: chosen, the menu then to close.
        let high = pos2(sub.center().x, sub.top() + PAD + ROW * 1.5);
        pass(&ctx, 0.1, vec![egui::Event::PointerMoved(high), press(high, true)], draw);
        let outcome = pass(&ctx, 0.12, vec![press(high, false)], draw);
        assert_eq!((outcome.chosen.as_deref(), outcome.keep_open, outcome.dismissed), (Some("q.high"), false, false));
    }

    #[test]
    fn back_on_an_open_row_its_submenu_stays_and_the_ones_under_it_close() {
        let ctx = Context::default();
        let sdr = Item { submenu: vec![rows(vec![item("range.auto", "自动")])], ..item("sdr", "SDR") };
        let color = Item { submenu: vec![rows(vec![sdr])], ..item("color", "色彩空间") };
        let sections = vec![rows(vec![item("quality", "画质设置"), color])];
        let anchor = Rect::from_min_size(pos2(200.0, 540.0), vec2(100.0, 36.0));
        let id = Id::unique("test.levels");
        let draw = |c: &Context| menu(c, id, anchor, &sections, vec2(1000.0, 600.0), Edge::Above, &Icons::new());
        let mut time = 0.0;
        let mut step = |events: Vec<egui::Event>| {
            time += 1.0 / 60.0;
            pass(&ctx, time, events, draw);
        };
        step(vec![]);
        step(vec![]);
        let first = ctx.memory(|m| m.area_rect(id)).expect("the menu");
        let colour_row = pos2(first.center().x, first.top() + PAD + ROW * 1.5);
        step(vec![egui::Event::PointerMoved(colour_row)]);
        step(vec![]);
        step(vec![]);
        let second = ctx.memory(|m| m.area_rect(level_id(id, 1))).expect("SDR's level");
        step(vec![egui::Event::PointerMoved(pos2(second.center().x, second.top() + PAD + ROW / 2.0))]);
        step(vec![]);
        step(vec![]);
        assert_eq!(ctx.data(|d| d.get_temp::<Vec<usize>>(id.with("open"))), Some(vec![1, 0]), "three levels open");

        // The pointer back on 色彩空间: SDR's level stays, its own submenu goes.
        step(vec![egui::Event::PointerMoved(colour_row)]);
        step(vec![]);
        assert_eq!(ctx.data(|d| d.get_temp::<Vec<usize>>(id.with("open"))), Some(vec![1]));

        // Off the menu altogether, away from the submenu: it closes and no row is lit.
        step(vec![egui::Event::PointerMoved(pos2(first.left() - 120.0, first.center().y))]);
        for _ in 0..30 {
            step(vec![]);
        }
        assert_eq!(ctx.data(|d| d.get_temp::<Vec<usize>>(id.with("open"))), Some(vec![]));
    }

    #[test]
    fn a_menu_grows_in_from_its_arrow_and_does_so_again_when_reopened() {
        let ctx = Context::default();
        let sections = vec![rows(vec![item("mute", "静音")])];
        let anchor = Rect::from_min_size(pos2(484.0, 12.0), vec2(32.0, 32.0));
        let id = Id::unique("test.appear");
        let draw = |c: &Context| menu(c, id, anchor, &sections, vec2(1000.0, 600.0), Edge::Below, &Icons::new());
        let scale = || ctx.layer_transform_to_global(egui::LayerId::new(Order::Foreground, id)).map(|t| t.scaling);
        let frame = 1.0 / 60.0;
        pass(&ctx, 0.0, vec![], draw);
        pass(&ctx, frame, vec![], draw);
        assert!(scale().is_some_and(|s| s < 0.95), "small at first: {:?}", scale());
        let mut time = frame;
        while time < 0.3 {
            time += frame;
            pass(&ctx, time, vec![], draw);
        }
        // Full size: egui keeps no transform for the identity.
        assert_eq!(scale().unwrap_or(1.0), 1.0);

        // Closed for a pass, then open again: it comes in again.
        pass(&ctx, time + frame, vec![], |_| Outcome::default());
        pass(&ctx, time + frame * 2.0, vec![], draw);
        pass(&ctx, time + frame * 3.0, vec![], draw);
        assert!(scale().is_some_and(|s| s < 0.95), "small again: {:?}", scale());
    }

    #[test]
    fn heading_for_a_submenu_is_told_from_drifting_along_the_list() {
        let submenu = Rect::from_min_size(pos2(300.0, 100.0), vec2(150.0, 200.0));
        // Across toward it, within the triangle.
        assert!(is_aiming(pos2(200.0, 150.0), pos2(220.0, 160.0), submenu));
        // Down the list, or away from it.
        assert!(!is_aiming(pos2(200.0, 150.0), pos2(202.0, 180.0), submenu));
        assert!(!is_aiming(pos2(200.0, 150.0), pos2(180.0, 150.0), submenu));
    }
}
