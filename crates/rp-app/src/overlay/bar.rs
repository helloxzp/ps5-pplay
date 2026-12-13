//! The stream bar (`HUD` in StreamView.swift) as macOS 15 draws it, before Liquid Glass: one
//! dark capsule across the top (`barBackdrop`), the connection and battery in material pills on
//! it, and round buttons in a faint white (`glassCircle`). Sizes are the SwiftUI view's points.

use egui::epaint::RectShape;
use egui::epaint::text::{TextWrapping, VariationCoords};
use egui::text::LayoutJob;
use egui::{
    Area, Color32, Context, CornerRadius, FontFamily, FontId, Galley, Id, LayerId, Order, Painter, Pos2, Rect,
    Sense, Stroke, StrokeKind, TextFormat, Vec2, pos2, vec2,
};
use std::sync::Arc;

use super::paint::BACKDROP;
use super::ui::{Bar, Icons, SECONDARY, SEMIBOLD};

/// The capsule's top: 2 from the top edge, so that the whole 52-point plate sits in the 54 of
/// letterbox a 16:9 picture leaves on a 16:10 screen, off the picture. The quick menu's row
/// keeps the same 2 from the bottom.
const PLATE_TOP: f32 = 2.0;
/// The plate's margin around the row.
const PAD: f32 = 6.0;
/// The pills' height, the row's.
const ROW: f32 = 40.0;
const GAP: f32 = 10.0;
const CIRCLE: f32 = 32.0;
/// The status text's one width (`barStatusWidth`), so the bar doesn't move as it changes.
const STATUS_WIDTH: f32 = 200.0;
const STATUS_PAD: f32 = 16.0;
const BATTERY_PAD: f32 = 14.0;
/// Between a label's icon and its title.
const LABEL_SPACING: f32 = 6.0;
/// `.body` on the Mac.
const BODY: f32 = 13.0;
/// `.black.opacity(0.72)`.
const PLATE: Color32 = Color32::from_black_alpha(184);
/// `.regularMaterial` in the dark, over its blurred backdrop.
// ponytail: matched by eye; to be set against a screenshot of the SwiftUI bar.
const MATERIAL: Color32 = Color32::from_rgba_premultiplied(40, 40, 40, 110);
/// `.white.opacity(0.14)`, and 0.3 pressed.
const CIRCLE_FILL: f32 = 0.14;
const CIRCLE_PRESSED: f32 = 0.30;
/// `.red` in the dark.
const RED: Color32 = Color32::from_rgb(255, 69, 58);
/// A press this long opens the button's menu (`LongPressGesture(minimumDuration: 0.4)`).
const HOLD: f64 = 0.4;
/// The pointer rests this long before a tooltip.
const TOOLTIP_DELAY: f64 = 1.0;

/// One thing in the row, and its width.
enum Item<'a> {
    Status,
    Battery(&'a super::ui::Battery),
    Button(&'a super::ui::Button),
}

/// Draws `bar` sliding in from the top of a view `size` points large; buttons pressed go into
/// `actions`.
pub(super) fn draw(ctx: &Context, size: Vec2, bar: &Bar, icons: &Icons, actions: &mut Vec<(String, Rect)>) {
    // `.move(edge: .top).combined(with: .opacity)` over `.smooth(duration: 0.3)`.
    let t = ctx.animate_bool_with_time_and_easing(Id::unique("bar.shown"), bar.shown, 0.3, egui::emath::easing::cubic_out);
    let swallowing = swallow_press_outside_popover(ctx, actions);
    if t <= 0.0 {
        return;
    }
    let painter = ctx.layer_painter(LayerId::background());
    let font = FontId::new(BODY, FontFamily::Proportional);
    let icon = |name: &str| icons.get(name).copied();
    let battery = bar.battery.as_ref().map(|b| {
        let title = line(&painter, &b.text, &font, Color32::WHITE, f32::INFINITY);
        (b, title)
    });
    let mut items: Vec<(Item, f32)> = vec![(Item::Status, STATUS_WIDTH + STATUS_PAD * 2.0)];
    if let Some((b, title)) = &battery {
        let w = icon(&b.icon).map_or(0.0, |(_, s)| s.x + LABEL_SPACING);
        items.push((Item::Battery(b), BATTERY_PAD * 2.0 + w + title.size().x));
    }
    items.extend(bar.buttons.iter().map(|b| (Item::Button(b), CIRCLE)));
    let row_width = items.iter().map(|(_, w)| w).sum::<f32>() + GAP * (items.len() - 1) as f32;
    let drop = -(PLATE_TOP + ROW + PAD * 2.0) * (1.0 - t);
    // Laid out where it rests; the slide is the layer's transform, which moves it by fractions
    // of a pixel: placed by the area, it moved in whole points, in steps as it slowed.
    let plate = Rect::from_min_size(
        pos2((size.x - row_width) / 2.0 - PAD, PLATE_TOP),
        vec2(row_width + PAD * 2.0, ROW + PAD * 2.0),
    );
    let fade = |c: Color32| c.gamma_multiply(t);
    let layer = LayerId::new(Order::Middle, Id::unique("bar"));
    ctx.set_transform_layer(layer, egui::emath::TSTransform::from_translation(vec2(0.0, drop)));

    // Below its popovers (Foreground) whichever was clicked last: egui raises a clicked area
    // to the top of its order.
    Area::new(layer.id).fixed_pos(plate.min).order(Order::Middle).show(ctx, |ui| {
        // Where egui put it: on whole pixels.
        let plate = Rect::from_min_size(ui.max_rect().min, plate.size());
        ui.allocate_exact_size(plate.size(), Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(plate, radius(plate), fade(PLATE));
        let mut x = plate.left() + PAD;
        let top = plate.top() + PAD;
        for (item, width) in &items {
            let rect = Rect::from_min_size(pos2(x, top), vec2(*width, ROW));
            x += width + GAP;
            match item {
                Item::Status => {
                    glass(painter, rect, t);
                    let s = &bar.status;
                    let inner = rect.shrink2(vec2(STATUS_PAD, 0.0));
                    let detail = s.detail.as_ref().map(|d| line(painter, d, &font, SECONDARY, f32::INFINITY));
                    let glyph = icon(&s.icon);
                    let taken = glyph.map_or(0.0, |(_, g)| g.x + LABEL_SPACING) + detail.as_ref().map_or(0.0, |d| d.size().x + GAP);
                    let title = line(painter, &s.text, &font, Color32::WHITE, (STATUS_WIDTH - taken).max(0.0));
                    let mut at = inner.left();
                    if let Some((tex, g)) = glyph {
                        draw_icon(painter, tex, g, pos2(at + g.x / 2.0, inner.center().y), fade(Color32::WHITE));
                        at += g.x + LABEL_SPACING;
                    }
                    let text_top = inner.center().y - title.size().y / 2.0;
                    let title_width = title.size().x;
                    // Overriding the colour laid out: `galley`'s own only fills in a placeholder,
                    // and the text would stay while the bar fades.
                    painter.galley_with_override_text_color(pos2(at, text_top), title, fade(Color32::WHITE));
                    if let Some(d) = detail {
                        painter.galley_with_override_text_color(pos2(at + title_width + GAP, text_top), d, fade(SECONDARY));
                    }
                    let response = ui.interact(rect, Id::unique("bar.status"), Sense::click());
                    if response.clicked() && !swallowing && !s.details.is_empty() {
                        let open = matches!(popped(ctx), Some(Popped::Details(_)));
                        set_popped(ctx, (!open).then_some(Popped::Details(rect)), actions);
                    }
                    tooltip(ctx, &response, &s.help, size);
                }
                Item::Battery(b) => {
                    glass(painter, rect, t);
                    let Some((_, title)) = battery.as_ref() else { continue };
                    let mut at = rect.left() + BATTERY_PAD;
                    if let Some((tex, g)) = icon(&b.icon) {
                        let tint = if b.low { RED } else { Color32::WHITE };
                        draw_icon(painter, tex, g, pos2(at + g.x / 2.0, rect.center().y), fade(tint));
                        at += g.x + LABEL_SPACING;
                    }
                    painter.galley_with_override_text_color(pos2(at, rect.center().y - title.size().y / 2.0), title.clone(), fade(Color32::WHITE));
                    let response = ui.interact(rect, Id::unique("bar.battery"), Sense::hover());
                    tooltip(ctx, &response, &b.help, size);
                }
                Item::Button(b) => {
                    let circle = Rect::from_center_size(rect.center(), Vec2::splat(CIRCLE));
                    let response = ui.interact(circle, Id::unique(("bar.button", &b.id)), Sense::click());
                    let pressed = !b.plain && !b.disabled && response.is_pointer_button_down_on();
                    // `PressableStyle`: brighter and 0.92 the size while pressed.
                    let p = ctx.animate_bool_with_time(response.id.with("pressed"), pressed, 0.12);
                    let fill = CIRCLE_FILL + (CIRCLE_PRESSED - CIRCLE_FILL) * p;
                    let scale = 1.0 - 0.08 * p;
                    let enabled = if b.disabled { 0.5 } else { 1.0 };
                    painter.circle_filled(circle.center(), CIRCLE / 2.0 * scale, Color32::from_white_alpha((fill * 255.0) as u8).gamma_multiply(t * enabled));
                    let tint = if b.dim { SECONDARY } else { Color32::WHITE };
                    let scale = scale * super::ui::bounced_icon(ctx, response.id, response.clicked() && !b.disabled);
                    for (name, swap, alpha) in super::ui::swapped_icon(ctx, response.id, &b.icon) {
                        if let Some((tex, g)) = icon(&name) {
                            draw_icon(painter, tex, g * scale * swap, circle.center(), tint.gamma_multiply(t * enabled * alpha));
                        }
                    }
                    if !b.disabled && !swallowing && press(ctx, &response, b, circle, actions) {
                        set_popped(ctx, Some(Popped::Menu(b.id.clone(), circle)), actions);
                    }
                    tooltip(ctx, &response, &b.help, size);
                }
            }
        }
    });

    if bar.window_controls {
        window_controls(ctx, t, swallowing, actions);
    }

    // What a click or a hold opened, until a choice, a press elsewhere or the bar going.
    let Some(open) = popped(ctx) else { return };
    if !bar.shown {
        set_popped(ctx, None, actions);
        return;
    }
    let id = Id::unique("bar.popover");
    let outcome = match &open {
        Popped::Details(anchor) => super::popover::panel(ctx, id, *anchor, &bar.status.details, icons, size),
        Popped::Menu(button, anchor) => match bar.buttons.iter().find(|b| &b.id == button) {
            Some(b) if !b.menu.is_empty() => super::menu::menu(ctx, id, *anchor, &b.menu, size, super::popover::Edge::Below, icons),
            _ => super::popover::Outcome { dismissed: true, ..Default::default() },
        },
    };
    let anchor = match &open {
        Popped::Details(r) | Popped::Menu(_, r) => *r,
    };
    if let Some(chosen) = outcome.chosen {
        actions.push((chosen, anchor));
        // A menu closes on a choice; the details stay, as the system's popover does.
        if matches!(open, Popped::Menu(..)) && !outcome.keep_open {
            set_popped(ctx, None, actions);
        }
    } else if outcome.dismissed {
        set_popped(ctx, None, actions);
    }
}

/// The window's three buttons where AppKit puts them: 12 points across, 20 apart, centred 14
/// from the top left; their marks show while the pointer is over any of them.
fn window_controls(ctx: &Context, t: f32, swallowing: bool, actions: &mut Vec<(String, Rect)>) {
    const BUTTONS: [(&str, Color32); 3] = [
        ("win.close", Color32::from_rgb(255, 95, 87)),
        ("win.minimize", Color32::from_rgb(254, 188, 46)),
        ("win.fullscreen", Color32::from_rgb(40, 200, 64)),
    ];
    const DIAMETER: f32 = 12.0;
    let group = Rect::from_min_size(pos2(4.0, 4.0), vec2(60.0, 20.0));
    Area::new(Id::unique("bar.window")).fixed_pos(group.min).order(Order::Middle).movable(false).show(ctx, |ui| {
        ui.allocate_exact_size(group.size(), Sense::hover());
        let over = ui.rect_contains_pointer(group);
        let painter = ui.painter();
        let mark = Color32::from_black_alpha(140).gamma_multiply(t);
        for (i, (id, color)) in BUTTONS.into_iter().enumerate() {
            let c = pos2(14.0 + 20.0 * i as f32, 14.0);
            let rect = Rect::from_center_size(c, Vec2::splat(DIAMETER + 4.0));
            let response = ui.interact(rect, Id::unique(id), Sense::click());
            let pressed = response.is_pointer_button_down_on();
            let fill = if pressed { color.linear_multiply(0.75) } else { color };
            painter.circle(c, DIAMETER / 2.0, fill.gamma_multiply(t), Stroke::new(0.5, Color32::from_black_alpha(40).gamma_multiply(t)));
            if over {
                let stroke = Stroke::new(1.1, mark);
                match i {
                    0 => {
                        painter.line_segment([c + vec2(-2.8, -2.8), c + vec2(2.8, 2.8)], stroke);
                        painter.line_segment([c + vec2(-2.8, 2.8), c + vec2(2.8, -2.8)], stroke);
                    }
                    1 => {
                        painter.line_segment([c + vec2(-3.2, 0.0), c + vec2(3.2, 0.0)], stroke);
                    }
                    _ => {
                        // Two corners pointing apart: full screen.
                        painter.add(egui::Shape::convex_polygon(vec![c + vec2(-3.2, -3.2), c + vec2(1.4, -3.2), c + vec2(-3.2, 1.4)], mark, Stroke::NONE));
                        painter.add(egui::Shape::convex_polygon(vec![c + vec2(3.2, 3.2), c + vec2(-1.4, 3.2), c + vec2(3.2, -1.4)], mark, Stroke::NONE));
                    }
                }
            }
            if response.clicked() && !swallowing && t > 0.5 {
                actions.push((id.to_string(), rect));
            }
        }
    });
}

/// A popover of the bar's, and what it opened from.
#[derive(Debug, Clone, PartialEq)]
enum Popped {
    Details(Rect),
    /// A button's menu, by the button's id.
    Menu(String, Rect),
}

/// While a popover is open the overlay takes every click, as the system's popover does: one
/// outside it closes it and does nothing else, on the bar or in the game.
pub(super) fn holds_pointer(ctx: &Context) -> bool {
    popped(ctx).is_some() || ctx.data(|d| d.get_temp::<bool>(swallow_id())).unwrap_or(false)
}

fn swallow_id() -> Id {
    Id::unique("bar.swallow")
}

/// Closes the popover on a press outside it (and anything it opened), and keeps that press
/// from the bar's buttons until it is let go. True while a press is being kept.
fn swallow_press_outside_popover(ctx: &Context, actions: &mut Vec<(String, Rect)>) -> bool {
    let (pressed, down, released, at) =
        ctx.input(|i| (i.pointer.any_pressed(), i.pointer.any_down(), i.pointer.any_released(), i.pointer.interact_pos()));
    if popped(ctx).is_some() && pressed {
        // The popover and its menus are the foreground areas; the bar sits below them.
        let inside = at.and_then(|p| ctx.layer_id_at(p)).is_some_and(|l| l.order == Order::Foreground);
        if !inside {
            set_popped(ctx, None, actions);
            ctx.data_mut(|d| d.insert_temp(swallow_id(), true));
        }
    }
    let swallowing = ctx.data(|d| d.get_temp::<bool>(swallow_id())).unwrap_or(false);
    // Kept through the release (the click lands then), and no further: a click right after is
    // its own.
    if swallowing && (released || !down) {
        ctx.data_mut(|d| d.remove::<bool>(swallow_id()));
    }
    swallowing
}

fn popped(ctx: &Context) -> Option<Popped> {
    ctx.data(|d| d.get_temp::<Popped>(Id::unique("bar.popped")))
}

/// Opens or closes the bar's popover; the app hears `"popover.open"` and `"popover.closed"`, so
/// the bar stays up while one is open.
fn set_popped(ctx: &Context, to: Option<Popped>, actions: &mut Vec<(String, Rect)>) {
    let was = popped(ctx);
    let key = Id::unique("bar.popped");
    ctx.data_mut(|d| match &to {
        Some(p) => {
            d.insert_temp(key, p.clone());
        }
        None => d.remove::<Popped>(key),
    });
    if to.is_none() {
        // Opened again, a menu starts with its submenus closed.
        super::menu::reset(ctx, Id::unique("bar.popover"));
    }
    match (was.is_some(), to.is_some()) {
        (false, true) => actions.push(("popover.open".into(), Rect::NOTHING)),
        (true, false) => actions.push(("popover.closed".into(), Rect::NOTHING)),
        _ => {}
    }
}

/// A click sends the button's id; a press held `HOLD` on one with a menu returns true (once)
/// instead, for the menu to open.
fn press(ctx: &Context, response: &egui::Response, button: &super::ui::Button, frame: Rect, actions: &mut Vec<(String, Rect)>) -> bool {
    let held = response.id.with("held");
    let fired = ctx.data(|d| d.get_temp::<bool>(held)).unwrap_or(false);
    let mut opened = false;
    if response.is_pointer_button_down_on() {
        let (now, start) = ctx.input(|i| (i.time, i.pointer.press_start_time()));
        if !button.menu.is_empty() && !fired && start.is_some_and(|s| now - s >= HOLD) {
            opened = true;
            ctx.data_mut(|d| d.insert_temp(held, true));
        }
        // To see the hold through while the picture stands still.
        ctx.request_repaint();
    } else {
        if response.clicked() && !fired {
            actions.push((button.id.clone(), frame));
        }
        if fired {
            ctx.data_mut(|d| d.insert_temp(held, false));
        }
    }
    opened
}

/// The system's tooltip, after the pointer rests on `response` for a second: below the pointer,
/// kept inside the view.
pub(super) fn tooltip(ctx: &Context, response: &egui::Response, text: &str, size: Vec2) {
    let since = response.id.with("hover");
    if !response.hovered() || text.is_empty() {
        ctx.data_mut(|d| d.remove_temp::<f64>(since));
        return;
    }
    // As the system's: a click puts it away until the pointer leaves.
    if ctx.input(|i| i.pointer.any_down()) {
        ctx.data_mut(|d| d.insert_temp(since, f64::INFINITY));
        return;
    }
    let now = ctx.input(|i| i.time);
    let start = ctx.data_mut(|d| *d.get_temp_mut_or(since, now));
    if start.is_infinite() {
        return;
    }
    if now - start < TOOLTIP_DELAY {
        ctx.request_repaint();
        return;
    }
    let Some(at) = ctx.input(|i| i.pointer.hover_pos()) else { return };
    let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("bar.tooltip")));
    let galley = painter.layout(text.to_owned(), FontId::proportional(11.0), Color32::from_white_alpha(230), 300.0);
    let pad = vec2(7.0, 4.0);
    let mut rect = Rect::from_min_size(at + vec2(0.0, 22.0), galley.size() + pad * 2.0);
    rect = rect.translate(vec2((size.x - 4.0 - rect.right()).min(0.0), (size.y - 4.0 - rect.bottom()).min(0.0)));
    painter.rect(rect, 5.0, Color32::from_rgb(40, 40, 40), Stroke::new(0.5, Color32::from_white_alpha(40)), StrokeKind::Inside);
    painter.galley(rect.min + pad, galley, Color32::WHITE);
}

/// A material pill: the blurred picture behind it, darkened as the plate darkens it, then the
/// material's tint.
fn glass(painter: &Painter, rect: Rect, alpha: f32) {
    let r = radius(rect);
    painter.add(RectShape::filled(rect, r, Color32::WHITE.gamma_multiply(alpha)).with_texture(BACKDROP, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0))));
    painter.rect_filled(rect, r, PLATE.gamma_multiply(alpha));
    painter.rect_filled(rect, r, MATERIAL.gamma_multiply(alpha));
}

fn radius(rect: Rect) -> CornerRadius {
    CornerRadius::same((rect.height() / 2.0).round() as u8)
}

fn draw_icon(painter: &Painter, texture: egui::TextureId, size: Vec2, center: Pos2, tint: Color32) {
    painter.image(texture, Rect::from_center_size(center, size), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), tint);
}

/// `s` in semibold on one line, cut with an ellipsis past `width`.
fn line(painter: &Painter, s: &str, font: &FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.append(s, 0.0, TextFormat { font_id: font.clone(), color, coords: VariationCoords::new([("wght", SEMIBOLD)]), ..Default::default() });
    job.wrap = TextWrapping { max_width: width, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    painter.layout_job(job)
}

#[cfg(test)]
mod tests {
    use super::super::ui::{Battery, Button, State, Status, draw as draw_state};
    use super::*;

    fn bar(shown: bool) -> Bar {
        // As the app sends it.
        let volume: Vec<super::super::popover::Section> =
            serde_json::from_str(r#"[{"items": [{"id": "mute", "title": "静音"}]}]"#).expect("a menu");
        let button = |id: &str| Button {
            id: id.into(),
            icon: String::new(),
            dim: false,
            disabled: false,
            menu: if id == "sound" { volume.clone() } else { vec![] },
            plain: false,
            help: String::new(),
        };
        Bar {
            shown,
            status: Status { icon: String::new(), text: "极佳".into(), detail: Some("12 ms · 60 fps".into()), help: String::new(), details: vec![] },
            battery: Some(Battery { icon: String::new(), text: "85%".into(), low: false, help: String::new() }),
            buttons: ["mic", "sound", "ps", "menu", "pin", "end"].map(button).to_vec(),
            window_controls: true,
        }
    }

    #[test]
    fn the_window_buttons_sit_at_the_top_left_and_answer() {
        let ctx = Context::default();
        let state = State { bar: Some(bar(true)), ..Default::default() };
        for i in 0..40 {
            pass(&ctx, &state, i as f64 / 60.0, vec![]);
        }
        let click = |at: Pos2, time: f64| {
            pass(&ctx, &state, time, vec![egui::Event::PointerMoved(at)]);
            pass(&ctx, &state, time + 0.02, vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }]);
            pass(&ctx, &state, time + 0.04, vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }])
        };
        let ids = |a: Vec<(String, Rect)>| a.into_iter().map(|(id, _)| id).collect::<Vec<_>>();
        assert_eq!(ids(click(pos2(14.0, 14.0), 1.0)), ["win.close"]);
        assert_eq!(ids(click(pos2(34.0, 14.0), 2.0)), ["win.minimize"]);
        assert_eq!(ids(click(pos2(54.0, 14.0), 3.0)), ["win.fullscreen"]);
        assert!(click(pos2(80.0, 14.0), 4.0).is_empty());
    }

    /// One pass at `time` with `events`; the actions and the area under (500, 30).
    fn pass(ctx: &Context, state: &State, time: f64, events: Vec<egui::Event>) -> Vec<(String, Rect)> {
        let size = vec2(1000.0, 600.0);
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), time: Some(time), events, ..Default::default() };
        let mut actions = Vec::new();
        let mut out = ctx.run_ui(input, |ui| actions = draw_state(ui, size, state, &Icons::new()));
        out.textures_delta.clear();
        actions
    }

    fn click(at: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }
    }

    #[test]
    fn everything_on_the_bar_fades_with_it_text_too() {
        let ctx = egui::Context::default();
        ctx.set_fonts(super::super::fonts::definitions());
        let shown = State { monitor: None, bar: Some(bar(true)), ..Default::default() };
        pass(&ctx, &shown, 0.0, vec![]);
        // Frames a sixtieth apart: egui looks a frame ahead by the last one's length.
        let frame = 1.0 / 60.0;
        pass(&ctx, &shown, 1.0, vec![]);
        pass(&ctx, &shown, 2.0 - frame, vec![]);
        let hidden = State { monitor: None, bar: Some(bar(false)), ..Default::default() };
        let mut time = 2.0;
        while time < 2.13 {
            pass(&ctx, &hidden, time, vec![]);
            time += frame;
        }
        // Halfway through its slide away.
        let size = vec2(1000.0, 600.0);
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), time: Some(time), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            draw_state(ui, size, &hidden, &Icons::new());
        });
        out.textures_delta.clear();
        let alpha = ctx.tessellate(out.shapes, 2.0).iter().fold(0u8, |a, p| match &p.primitive {
            egui::epaint::Primitive::Mesh(m) => m.vertices.iter().map(|v| v.color.a()).fold(a, u8::max),
            _ => a,
        });
        assert!(alpha > 0 && alpha < 230, "the most opaque vertex: {alpha}");
    }

    #[test]
    fn the_bar_sits_centred_at_the_top_and_its_buttons_answer() {
        let ctx = egui::Context::default();
        let state = State { monitor: None, bar: Some(bar(true)), ..Default::default() };
        // Fully in once its slide has run.
        pass(&ctx, &state, 0.0, vec![]);
        pass(&ctx, &state, 1.0, vec![]);
        let plate = ctx.memory(|m| m.area_rect(Id::unique("bar"))).expect("the bar's area");
        // egui puts an area on whole pixels (one a point here).
        assert!((plate.center().x - 500.0).abs() <= 1.0 && (plate.top() - PLATE_TOP).abs() < 0.01, "{plate:?}");
        assert!((plate.height() - 52.0).abs() < 0.01 && (plate.center().y - 28.0).abs() < 0.01, "{plate:?}");
        // The pointer over the plate is the overlay's.
        pass(&ctx, &state, 1.1, vec![egui::Event::PointerMoved(plate.center())]);
        assert!(ctx.is_pointer_over_egui());

        // The last button, End, clicked.
        let end = pos2(plate.right() - PAD - CIRCLE / 2.0, plate.center().y);
        pass(&ctx, &state, 1.2, vec![egui::Event::PointerMoved(end), click(end, true)]);
        let got = pass(&ctx, &state, 1.25, vec![click(end, false)]);
        assert_eq!(got.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["end"]);
        assert!((got[0].1.center() - end).length() < 0.01);

        // Sound, held: its menu opens (and the app hears so), and letting go doesn't mute.
        let sound = end - vec2((CIRCLE + GAP) * 4.0, 0.0);
        pass(&ctx, &state, 2.0, vec![egui::Event::PointerMoved(sound), click(sound, true)]);
        let held = pass(&ctx, &state, 2.5, vec![]);
        assert_eq!(held.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["popover.open"]);
        assert!(pass(&ctx, &state, 2.6, vec![click(sound, false)]).is_empty());
        assert!(matches!(popped(&ctx), Some(Popped::Menu(id, _)) if id == "sound"));
        // Its first row, chosen: the row's id, and the menu closes.
        pass(&ctx, &state, 2.7, vec![]);
        let menu = ctx.memory(|m| m.area_rect(Id::unique("bar.popover"))).expect("the menu");
        let row = pos2(menu.center().x, menu.top() + 5.0 + 11.0);
        pass(&ctx, &state, 2.8, vec![egui::Event::PointerMoved(row), click(row, true)]);
        let chose = pass(&ctx, &state, 2.9, vec![click(row, false)]);
        assert_eq!(chose.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["mute", "popover.closed"]);

        // Open again, a click on End only closes it: no ending, and the game never hears it.
        pass(&ctx, &state, 3.0, vec![egui::Event::PointerMoved(sound), click(sound, true)]);
        pass(&ctx, &state, 3.5, vec![]);
        pass(&ctx, &state, 3.6, vec![click(sound, false)]);
        assert!(holds_pointer(&ctx));
        let pressed = pass(&ctx, &state, 3.7, vec![egui::Event::PointerMoved(end), click(end, true)]);
        let released = pass(&ctx, &state, 3.75, vec![click(end, false)]);
        let got: Vec<_> = pressed.iter().chain(&released).map(|(id, _)| id.as_str()).collect();
        assert_eq!(got, ["popover.closed"]);
        pass(&ctx, &state, 3.8, vec![]);
        assert!(!holds_pointer(&ctx) && popped(&ctx).is_none());

        // Away above the view once hidden; the pointer then goes to the game.
        let hidden = State { monitor: None, bar: Some(bar(false)), ..Default::default() };
        pass(&ctx, &hidden, 4.0, vec![]);
        pass(&ctx, &hidden, 5.0, vec![egui::Event::PointerMoved(plate.center())]);
        pass(&ctx, &hidden, 5.1, vec![]);
        assert!(!ctx.is_pointer_over_egui());
    }
}
