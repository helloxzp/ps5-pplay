//! The quick menu on the Mac (QuickMenu.swift): the stream's readout at the top left, the
//! key guide at the top right where it fits, one row of controls at the bottom; the game left
//! bright behind them. A click on the game resumes it.

use std::sync::Arc;

use egui::{Area, Color32, Context, FontFamily, FontId, Galley, Id, Order, Pos2, Rect, Sense, Shape, Vec2, pos2, vec2};
use serde::Deserialize;

use super::menu;
use super::monitor::{self, Detail, Detailed, Look};
use super::popover::{Edge, Section};
use super::parts::{WHOLE, icon, middle, tooltip};
use super::theme::{BODY, SEMIBOLD};
use super::ui::Icons;

/// `Layout.gutter`: the menu's margin.
const GUTTER: f32 = 40.0;
/// The row of controls from the bottom edge: in the 54 points of letterbox a 16:9 picture
/// leaves on a 16:10 screen, off the picture, as far from the edge as the bar is at the top.
const ROW_BOTTOM: f32 = 2.0;
/// The readout's and the key guide's top: 12 points into the picture, below the same 54.
const PANEL_TOP: f32 = 66.0;
/// Between the panels and the row, and between the readout and the key guide.
const SPACING: f32 = 16.0;
/// A pill's height, its padding across, and the width it allows its symbol, whichever it is.
const PILL: f32 = 36.0;
const PILL_PAD: f32 = 18.0;
const ICON_SLOT: f32 = 20.0;
const LABEL_SPACING: f32 = 6.0;
/// Between a symbol's own edge and the words.
const ICON_GAP: f32 = 8.0;
/// `.white.opacity(0.72)`.
const LABEL: Color32 = Color32::from_rgba_premultiplied(184, 184, 184, 184);
/// What a click on the game, outside every panel, sends.
pub(super) const RESUME: &str = "resume";

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Quick {
    pub readout: Detailed,
    /// Which key is which PS5 button, with keyboard and mouse play on.
    #[serde(default)]
    pub keys: Option<Keys>,
    pub controls: Vec<Pill>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Keys {
    pub title: String,
    pub subtitle: String,
    pub rows: Vec<KeyRow>,
    pub footer: String,
}

/// A PS5 button (a face button wears its shape), and the keys and clicks that press it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct KeyRow {
    pub button: String,
    #[serde(default)]
    pub icon: Option<String>,
    pub inputs: String,
}

/// A control in the row: clicked, it sends `id`; with a menu, it opens that above it instead.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Pill {
    pub id: String,
    pub title: String,
    pub icon: String,
    /// The widest title it flips between, for its width to hold.
    #[serde(default)]
    pub widest: Option<String>,
    /// White with black ink: Resume's.
    #[serde(default)]
    pub primary: bool,
    #[serde(default)]
    pub help: String,
    #[serde(default)]
    pub menu: Vec<Section>,
    /// Space before it in the row.
    #[serde(default)]
    pub lead: f32,
}

/// Draws the quick menu over a view `size` points large; what is pressed goes into `actions`.
/// `Motion.swap`: `.smooth(duration: 0.25)`.
const SWAP: f32 = 0.25;
/// How far the menu rises as it comes in, and sinks as it goes.
const RISE: f32 = 16.0;

/// The menu while it is open: it fades in, rising.
pub(super) fn draw(ctx: &Context, size: Vec2, quick: &Quick, icons: &Icons, actions: &mut Vec<(String, Rect)>) {
    ctx.data_mut(|d| d.insert_temp(kept_id(), quick.clone()));
    let t = shown(ctx, true);
    paint(ctx, size, quick, icons, actions, t, true);
}

/// The menu is closed: the last one fades out, sinking, and takes no clicks while it goes. A
/// pill's menu goes with it at once, not to come back on reopening.
pub(super) fn closed(ctx: &Context, size: Vec2, icons: &Icons) {
    if opened(ctx).is_some() {
        set_opened(ctx, None);
    }
    let t = shown(ctx, false);
    match ctx.data(|d| d.get_temp::<Quick>(kept_id())) {
        Some(quick) if t > 0.0 => paint(ctx, size, &quick, icons, &mut Vec::new(), t, false),
        Some(_) => ctx.data_mut(|d| d.remove::<Quick>(kept_id())),
        None => {}
    }
}

fn kept_id() -> Id {
    Id::unique("quick.kept")
}

fn shown(ctx: &Context, open: bool) -> f32 {
    let t = ctx.animate_bool_with_time_and_easing(Id::unique("quick.shown"), open, SWAP, egui::emath::easing::cubic_out);
    if t > 0.0 && t < 1.0 {
        ctx.request_repaint();
    }
    t
}

#[allow(clippy::too_many_arguments)]
fn paint(ctx: &Context, size: Vec2, quick: &Quick, icons: &Icons, actions: &mut Vec<(String, Rect)>, t: f32, live: bool) {
    let layer = egui::LayerId::new(Order::Middle, Id::unique("quick"));
    ctx.set_transform_layer(layer, egui::emath::TSTransform::from_translation(vec2(0.0, RISE * (1.0 - t))));
    let painter = ctx.layer_painter(layer);
    let font = FontId::new(BODY, FontFamily::Proportional);
    let swallowing = swallow_press_outside_menu(ctx);

    // The row: words where they fit, symbols alone in a narrow window.
    let titles: Vec<(Arc<Galley>, f32)> = quick
        .controls
        .iter()
        .map(|p| {
            let title = painter.layout_no_wrap(p.title.clone(), font.clone(), Color32::WHITE);
            let widest = p.widest.as_ref().map_or(0.0, |w| painter.layout_no_wrap(w.clone(), font.clone(), Color32::WHITE).size().x);
            let width = title.size().x.max(widest);
            (title, width)
        })
        .collect();
    let leads: f32 = quick.controls.iter().skip(1).map(|p| p.lead).sum();
    let worded = |(_, w): &(Arc<Galley>, f32)| PILL_PAD * 2.0 + ICON_SLOT + LABEL_SPACING + w;
    let words = titles.iter().map(worded).sum::<f32>() + leads <= size.x - GUTTER * 2.0;
    let widths: Vec<f32> = titles.iter().map(|t| if words { worded(t) } else { PILL_PAD * 2.0 + ICON_SLOT }).collect();
    let row_width = widths.iter().sum::<f32>() + leads;
    let row_top = size.y - ROW_BOTTOM - PILL;

    // Above it: the readout, as much as fits the height, and the key guide where it fits beside.
    let room = vec2(size.x - GUTTER * 2.0, row_top - SPACING - PANEL_TOP);
    let (readout_size, mut readout) = [Detail::Full, Detail::Timing]
        .into_iter()
        .map(|d| monitor::readout(&painter, &quick.readout, icons, d, Look::Glass, 1.0))
        .find(|(s, _)| s.y <= room.y)
        .unwrap_or_else(|| monitor::readout(&painter, &quick.readout, icons, Detail::Headline, Look::Glass, 1.0));
    let keys = quick.keys.as_ref().map(|k| key_guide(&painter, k, icons)).filter(|(s, _)| monitor::WIDTH + SPACING + s.x <= room.x && s.y <= room.y);

    // Not movable: a movable area takes a press on its background for a drag.
    Area::new(Id::unique("quick")).fixed_pos(Pos2::ZERO).movable(false).interactable(live).order(Order::Middle).show(ctx, |ui| {
        ui.multiply_opacity(t);
        let view = Rect::from_min_size(Pos2::ZERO, size);
        ui.allocate_exact_size(size, Sense::hover());
        // Clicks on the game, behind everything else here, go back to it.
        let behind = ui.interact(view, Id::unique("quick.behind"), Sense::click());
        if behind.clicked() && !swallowing {
            actions.push((RESUME.into(), Rect::NOTHING));
        }

        let painter = ui.painter();
        let place = |shapes: &mut Vec<Shape>, at: Vec2| {
            for s in shapes.iter_mut() {
                s.translate(at);
            }
            painter.extend(std::mem::take(shapes));
        };
        // Clicks on the panels stay in the menu.
        let panel = Rect::from_min_size(pos2(GUTTER, PANEL_TOP), readout_size);
        ui.interact(panel, Id::unique("quick.readout"), Sense::click());
        place(&mut readout, panel.min.to_vec2());
        if let Some((keys_size, mut shapes)) = keys {
            let rect = Rect::from_min_size(pos2(size.x - GUTTER - keys_size.x, PANEL_TOP), keys_size);
            ui.interact(rect, Id::unique("quick.keys"), Sense::click());
            place(&mut shapes, rect.min.to_vec2());
        }

        let open = opened(ctx);
        let mut x = (size.x - row_width) / 2.0;
        for (i, (pill, (title, _))) in quick.controls.iter().zip(&titles).enumerate() {
            if i > 0 {
                x += pill.lead;
            }
            let rect = Rect::from_min_size(pos2(x, row_top), vec2(widths[i], PILL));
            x += widths[i];
            let response = ui.interact(rect, Id::unique(("quick.pill", &pill.id)), Sense::click());
            let pressed = response.is_pointer_button_down_on() || open.as_ref().is_some_and(|(id, _)| id == &pill.id);
            // `.glass(.regular.interactive())`: Resume's tinted white.
            let tint = if pill.primary { Color32::WHITE } else { Color32::TRANSPARENT };
            painter.extend(super::ui::glass(rect, (PILL / 2.0) as u8, tint));
            if pressed {
                painter.rect_filled(rect, (PILL / 2.0) as u8, if pill.primary { Color32::from_black_alpha(30) } else { Color32::from_white_alpha(25) });
            }
            let ink = if pill.primary { Color32::BLACK } else { Color32::WHITE };
            // The symbol and the words as one, in the pill's middle: symbols are of many widths,
            // and in a slot of one the narrow ones left more room before them than after the words.
            let symbol = icons.get(&pill.icon).map_or(0.0, |(_, g)| g.x);
            let content = if words { symbol + ICON_GAP + title.size().x } else { symbol };
            let left = rect.center().x - content / 2.0;
            let slot = pos2(left + symbol / 2.0, rect.center().y);
            let bounce = super::ui::bounced_icon(ctx, response.id, response.clicked());
            for (name, scale, alpha) in super::ui::swapped_icon(ctx, response.id, &pill.icon) {
                if let Some((tex, g)) = icons.get(&name) {
                    icon(painter, *tex, *g * scale * bounce, slot, ink.gamma_multiply(alpha));
                }
            }
            if words {
                let at = pos2(left + symbol + ICON_GAP, rect.center().y - middle(title));
                painter.galley_with_override_text_color(at, title.clone(), ink);
            }
            if response.clicked() && !swallowing {
                if pill.menu.is_empty() {
                    actions.push((pill.id.clone(), rect));
                } else {
                    set_opened(ctx, Some((pill.id.clone(), rect)));
                }
            }
            if open.is_none() {
                tooltip(ctx, &response, &pill.help, size);
            }
        }
    });

    // The open pill's menu, above it.
    let Some((id, anchor)) = opened(ctx) else { return };
    let Some(pill) = quick.controls.iter().find(|p| p.id == id && !p.menu.is_empty()) else {
        set_opened(ctx, None);
        return;
    };
    let outcome = menu::menu(ctx, menu_id(), anchor, &pill.menu, size, Edge::Above, icons);
    if let Some(chosen) = outcome.chosen {
        actions.push((chosen, anchor));
        if !outcome.keep_open {
            set_opened(ctx, None);
        }
    }
}

/// A menu of the row's is open: a press outside it closes it and does nothing else, as a menu
/// takes the click that closes it. True while that press is held.
fn swallow_press_outside_menu(ctx: &Context) -> bool {
    let key = Id::unique("quick.swallow");
    let (pressed, down, released) = ctx.input(|i| (i.pointer.any_pressed(), i.pointer.any_down(), i.pointer.any_released()));
    if opened(ctx).is_some() && pressed && !menu::is_over(ctx, menu_id()) {
        set_opened(ctx, None);
        ctx.data_mut(|d| d.insert_temp(key, true));
    }
    let swallowing = ctx.data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
    // Kept through the release (the click lands then), and no further.
    if swallowing && (released || !down) {
        ctx.data_mut(|d| d.remove::<bool>(key));
    }
    swallowing
}

fn menu_id() -> Id {
    Id::unique("quick.menu")
}

fn opened(ctx: &Context) -> Option<(String, Rect)> {
    ctx.data(|d| d.get_temp(Id::unique("quick.open")))
}

fn set_opened(ctx: &Context, to: Option<(String, Rect)>) {
    let key = Id::unique("quick.open");
    ctx.data_mut(|d| match to {
        Some(open) => {
            d.insert_temp(key, open);
        }
        None => d.remove::<(String, Rect)>(key),
    });
    if opened(ctx).is_none() {
        menu::reset(ctx, menu_id());
    }
    ctx.request_repaint();
}

/// `KeyGuide`, its corner at the origin: its size and shapes.
fn key_guide(painter: &egui::Painter, keys: &Keys, icons: &Icons) -> (Vec2, Vec<Shape>) {
    let text = |s: &str, size: f32, color: Color32, weight: f32| super::ui::text(painter, s, FontId::new(size, FontFamily::Proportional), color, weight);
    let title = text(&keys.title, 17.0, Color32::WHITE, SEMIBOLD);
    let subtitle = text(&keys.subtitle, 11.0, LABEL, 400.0);
    let footer = text(&keys.footer, 11.0, LABEL, 400.0);
    let rows: Vec<_> = keys.rows.iter().map(|r| (text(&r.button, 12.0, LABEL, 400.0), text(&r.inputs, 12.0, Color32::WHITE, SEMIBOLD), r)).collect();
    // The grid: the button's icon slot (14) and name, 16 apart from the inputs.
    let names = 14.0 + 6.0 + rows.iter().map(|(b, _, _)| b.size().x).fold(0.0, f32::max);
    let inputs = rows.iter().map(|(_, k, _)| k.size().x).fold(0.0, f32::max);
    let line = rows.iter().map(|(b, k, _)| b.size().y.max(k.size().y)).fold(0.0, f32::max);
    let grid = vec2(names + 16.0 + inputs, line * rows.len() as f32 + 5.0 * rows.len().saturating_sub(1) as f32);
    let inner_w = grid.x.max(title.size().x).max(subtitle.size().x).max(footer.size().x);
    let head = title.size().y + 2.0 + subtitle.size().y;
    let size = vec2(inner_w + 56.0, 20.0 + head + 10.0 + grid.y + 10.0 + footer.size().y + 28.0);

    let mut out: Vec<Shape> = super::ui::glass(Rect::from_min_size(Pos2::ZERO, size), 12, Color32::from_black_alpha(46)).into();
    let mut galley = |p: Pos2, g: &Arc<Galley>, c: Color32| out.push(Shape::galley_with_override_text_color(p, g.clone(), c));
    let x = 28.0;
    let mut y = 20.0;
    galley(pos2(x, y), &title, Color32::WHITE);
    y += title.size().y + 2.0;
    galley(pos2(x, y), &subtitle, LABEL);
    y += subtitle.size().y + 10.0;
    let mut images = Vec::new();
    for (button, keys, row) in &rows {
        if let Some((tex, g)) = row.icon.as_ref().and_then(|n| icons.get(n)) {
            // `.caption.weight(.bold)`: the symbol at about three quarters of the body's size.
            let r = Rect::from_center_size(pos2(x + 7.0, y + line / 2.0), *g * 0.75);
            images.push(Shape::image(*tex, r, WHOLE, LABEL));
        }
        galley(pos2(x + 20.0, y), button, LABEL);
        galley(pos2(x + names + 16.0, y), keys, Color32::WHITE);
        y += line + 5.0;
    }
    y += 10.0 - 5.0;
    galley(pos2(x, y), &footer, LABEL);
    out.extend(images);
    (size, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quick() -> Quick {
        let menu: Vec<Section> = serde_json::from_str(r#"[{"items": [{"id": "stop", "title": "停止游玩"}]}]"#).expect("a menu");
        let pill = |id: &str, lead: f32, menu: Vec<Section>| Pill {
            id: id.into(),
            title: id.into(),
            icon: String::new(),
            widest: None,
            primary: id == "resume",
            help: String::new(),
            menu,
            lead,
        };
        Quick {
            readout: super::super::monitor::tests::sample(),
            keys: None,
            controls: vec![pill("resume", 0.0, vec![]), pill("sound", 24.0, vec![]), pill("end", 24.0, menu)],
        }
    }

    fn pass(ctx: &Context, time: f64, events: Vec<egui::Event>, q: &Quick) -> Vec<String> {
        let size = vec2(1000.0, 700.0);
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), time: Some(time), events, ..Default::default() };
        let mut actions = Vec::new();
        let mut out = ctx.run_ui(input, |ui| draw(ui.ctx(), size, q, &Icons::new(), &mut actions));
        out.textures_delta.clear();
        actions.into_iter().map(|(id, _)| id).collect()
    }

    fn click(ctx: &Context, time: f64, at: Pos2, q: &Quick) -> Vec<String> {
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let mut got = pass(ctx, time, vec![egui::Event::PointerMoved(at), press(true)], q);
        got.extend(pass(ctx, time + 0.05, vec![press(false)], q));
        got
    }

    /// The meshes drawn in one frame at `time`, the menu open or closed; their bounds.
    fn bounds(ctx: &Context, time: f64, q: Option<&Quick>) -> Rect {
        let size = vec2(1000.0, 700.0);
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), time: Some(time), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| match q {
            Some(q) => draw(ui.ctx(), size, q, &Icons::new(), &mut Vec::new()),
            None => closed(ui.ctx(), size, &Icons::new()),
        });
        out.textures_delta.clear();
        ctx.tessellate(out.shapes, 1.0).iter().fold(Rect::NOTHING, |r, p| match &p.primitive {
            egui::epaint::Primitive::Mesh(m) => r.union(m.calc_bounds()),
            _ => r,
        })
    }

    #[test]
    fn the_menu_rises_in_and_sinks_away_when_closed() {
        let ctx = Context::default();
        let q = quick();
        // Closed first, as in the app (egui takes an animation's first value as settled), then
        // opened: its first frame is wholly faded out, the next shows where it starts.
        bounds(&ctx, 0.0, None);
        bounds(&ctx, 1.0 / 60.0, Some(&q));
        let mut time = 2.0 / 60.0;
        let rising = bounds(&ctx, time, Some(&q));
        let mut open = rising;
        for _ in 0..40 {
            time += 1.0 / 60.0;
            open = bounds(&ctx, time, Some(&q));
        }
        assert!(rising.bottom() > open.bottom() + 1.0, "it rises into place: {rising:?} {open:?}");
        // Closed, it is still there a moment later, lower; then gone.
        time += 1.0 / 60.0;
        let sinking = bounds(&ctx, time, None);
        assert!(sinking.is_positive() && sinking.bottom() > open.bottom(), "{sinking:?}");
        for _ in 0..40 {
            time += 1.0 / 60.0;
            bounds(&ctx, time, None);
        }
        assert!(!bounds(&ctx, time + 1.0 / 60.0, None).is_positive());
    }

    #[test]
    fn the_game_resumes_the_panels_keep_the_click_and_a_menu_opens_above_its_pill() {
        let ctx = Context::default();
        ctx.set_fonts(super::super::fonts::definitions());
        let q = quick();
        pass(&ctx, 0.0, vec![], &q);
        pass(&ctx, 0.05, vec![], &q);
        // A click on the game, and one on the readout.
        assert_eq!(click(&ctx, 0.1, pos2(700.0, 400.0), &q), [RESUME]);
        assert!(click(&ctx, 0.2, pos2(GUTTER + 20.0, PANEL_TOP + 20.0), &q).is_empty());

        // The row sits centred on the bottom margin; Sound answers.
        let pill = |id: &str| ctx.read_response(Id::unique(("quick.pill", id))).expect("a pill").rect;
        let (resume, end) = (pill("resume"), pill("end"));
        assert!(((resume.left() + end.right()) / 2.0 - 500.0).abs() <= 0.5 && end.bottom() == 700.0 - ROW_BOTTOM, "{resume:?} {end:?}");
        let row = end.center().y;
        assert_eq!(click(&ctx, 0.3, pill("sound").center(), &q), ["sound"]);
        // End, the last, opens its menu above it; a press on the game then only closes it.
        let end = end.center();
        assert!(click(&ctx, 0.4, end, &q).is_empty());
        pass(&ctx, 0.5, vec![], &q);
        let menu = ctx.memory(|m| m.area_rect(menu_id())).expect("the End menu");
        assert!(menu.bottom() < row - PILL / 2.0, "{menu:?}");
        assert!(click(&ctx, 0.6, pos2(700.0, 400.0), &q).is_empty());
        assert!(opened(&ctx).is_none());
        assert_eq!(click(&ctx, 0.7, pos2(700.0, 400.0), &q), [RESUME]);
    }
}
