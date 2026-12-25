//! What the Mac's egui pages share, as the SwiftUI app's views share them: the type sizes, text
//! laid out at a weight (`fonts::format`), the capsule buttons (`glassCapsuleButton`,
//! `glassProminentCapsuleButton`), the backdrop's palettes (`Backdrop`; the moving one is
//! [`super::gloss`]) and the full-window `MessageScreen` (the failure, the library's empty pages).
//!
//! ponytail: buttons have no glass.

use std::sync::Arc;

use egui::text::LayoutJob;
use egui::{Align, Color32, FontFamily, FontId, Galley, Mesh, Painter, Rect, Sense, Shape, Vec2, pos2, vec2};

use crate::overlay::parts;
use crate::overlay::theme::{ink, light, secondary, wash};
/// The Mac's type, by the pages' short name for it.
pub(in crate::mac) use crate::overlay::theme::{ACCENT, BODY, BOLD, CALLOUT, MEDIUM, SEMIBOLD, SUBHEADLINE, TITLE3};

/// The ground of the small windows (Settings, About, Gyroscope Calibration).
pub fn panel() -> Color32 {
    if light() { Color32::from_rgb(246, 246, 247) } else { Color32::from_rgb(30, 30, 30) }
}
/// `screenTitle`, `heroTitle`.
pub const SCREEN_TITLE: f32 = 32.0;
pub const HERO_TITLE: f32 = 44.0;

/// `Palette`: a backdrop's shadow, body and light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub shadow: Color32,
    pub body: Color32,
    pub light: Color32,
}

impl Palette {
    /// Console on, at the home screen: white light-bar glow.
    pub const STANDBY: Self = Self::hex(0x0B0C0C, 0x262A2C, 0x8F999D);
    /// Rest mode: the console's amber standby light.
    pub const REST: Self = Self::hex(0x0C0907, 0x3D2612, 0xE88A2E);
    /// No answer: the room with the lights off.
    pub const OFFLINE: Self = Self::hex(0x0B0B0B, 0x1D1C1B, 0x4E4A46);

    const fn hex(shadow: u32, body: u32, light: u32) -> Self {
        const fn c(x: u32) -> Color32 {
            Color32::from_rgb((x >> 16) as u8, (x >> 8) as u8, x as u8)
        }
        Self { shadow: c(shadow), body: c(body), light: c(light) }
    }
}

/// `Backdrop`, flat, where no `Gloss` is under the egui (over the stream's picture): the palette's body at the top to its shadow at the bottom, a little of its
/// light up in the top corner. `quiet` holds it lower, for words in the middle of the window.
pub fn backdrop(painter: &Painter, rect: Rect, palette: Palette, quiet: bool) {
    let mix = |a: Color32, b: Color32, t: f32| {
        let m = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t) as u8;
        Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
    };
    let lit = if quiet { 0.08 } else { 0.18 };
    let top_right = mix(palette.body, palette.light, lit);
    let top_left = if quiet { mix(palette.body, palette.shadow, 0.3) } else { palette.body };
    let mut mesh = Mesh::default();
    for (p, c) in [(rect.left_top(), top_left), (rect.right_top(), top_right), (rect.left_bottom(), palette.shadow), (rect.right_bottom(), palette.shadow)] {
        mesh.colored_vertex(p, c);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    painter.add(Shape::mesh(mesh));
}

/// `s` in lines no wider than `wrap`, at `size` and `weight` on SF's weight axis, each line
/// centred (place it with [`centred`]).
pub fn galley(ui: &egui::Ui, s: &str, size: f32, weight: f32, color: Color32, wrap: f32) -> Arc<Galley> {
    layout(ui, s, size, weight, color, wrap, Align::Center)
}

/// As [`galley`], its lines from the left.
pub fn text(ui: &egui::Ui, s: &str, size: f32, weight: f32, color: Color32, wrap: f32) -> Arc<Galley> {
    layout(ui, s, size, weight, color, wrap, Align::LEFT)
}

/// One line of [`text`], cut short with an ellipsis where `width` ends.
pub fn line(ui: &egui::Ui, s: &str, size: f32, weight: f32, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob { wrap: egui::epaint::text::TextWrapping::truncate_at_width(width), ..Default::default() };
    job.append(s, 0.0, crate::overlay::fonts::format(FontId::new(size, FontFamily::Proportional), color, weight));
    ui.ctx().fonts_mut(|f| f.layout_job(job))
}

fn layout(ui: &egui::Ui, s: &str, size: f32, weight: f32, color: Color32, wrap: f32, halign: Align) -> Arc<Galley> {
    let mut job = LayoutJob { halign, ..Default::default() };
    job.wrap.max_width = wrap;
    job.append(s, 0.0, crate::overlay::fonts::format(FontId::new(size, FontFamily::Proportional), color, weight));
    ui.ctx().fonts_mut(|f| f.layout_job(job))
}

/// `galley` with its middle at `x` and its top at `y`. A centred layout's lines sit about x = 0,
/// so its rect starts left of zero: placed by its own rect, not its size.
pub fn centred(painter: &Painter, galley: &Arc<Galley>, x: f32, y: f32) {
    let rect = galley.rect;
    painter.galley(pos2(x - rect.center().x, y - rect.top()), galley.clone(), Color32::WHITE);
}

/// Every capsule button's size (`glassCapsuleButton`, 40 tall): the longest of `words` with 26
/// either side, and no narrower than 160, so the buttons of a screen are one width.
pub fn button_size(ui: &egui::Ui, words: &[&str]) -> Vec2 {
    let widest = words.iter().map(|s| galley(ui, s, BODY, SEMIBOLD, Color32::WHITE, f32::INFINITY).size().x).fold(0.0, f32::max);
    vec2((widest + 52.0).max(160.0), 40.0)
}

/// Every round button's click: held, it gives a little and springs back when let go; a press
/// sends a ring of `ring` out from its edge that fades as it goes. Paints the ring; returns the
/// rect to draw the button in. `rect` is a capsule or a circle (its corners half its height).
pub fn pressed(ui: &egui::Ui, response: &egui::Response, rect: Rect, ring: Color32, opacity: f32) -> Rect {
    let (ctx, id) = (ui.ctx(), response.id);
    let down = response.is_pointer_button_down_on();
    let press = ctx.animate_bool_with_time(id.with("press"), down, 0.09);
    let now = ui.input(|i| i.time);
    if down && ui.input(|i| i.pointer.any_pressed()) {
        ctx.data_mut(|d| d.insert_temp(id.with("ring"), now));
    }
    if let Some(start) = ctx.data(|d| d.get_temp::<f64>(id.with("ring"))) {
        let p = ((now - start) / 0.45) as f32;
        if p < 1.0 {
            let grown = rect.expand(10.0 * (1.0 - (1.0 - p).powi(3)));
            let stroke = egui::Stroke::new(2.0 * (1.0 - p) + 0.5, ring.gamma_multiply(0.6 * (1.0 - p) * opacity));
            ui.painter().rect_stroke(grown, grown.height() / 2.0, stroke, egui::StrokeKind::Outside);
            ctx.request_repaint();
        }
    }
    if press > 0.0 && press < 1.0 {
        ctx.request_repaint();
    }
    Rect::from_center_size(rect.center(), rect.size() * (1.0 - 0.04 * press))
}

/// A capsule button: the accent's when `prominent`, else a plain wash. True when
/// clicked.
pub fn capsule(ui: &mut egui::Ui, rect: Rect, title: &str, prominent: bool, opacity: f32, enabled: bool) -> bool {
    let response = ui.interact(rect, egui::Id::unique(("capsule", title)), if enabled { Sense::click() } else { Sense::hover() });
    let down = response.is_pointer_button_down_on();
    let base = if prominent { ACCENT } else { wash(36) };
    let fill = match (prominent, down, enabled && response.hovered()) {
        (true, true, _) => ACCENT.gamma_multiply(0.75),
        // `CapsuleButtonStyle`: white at 14%, 30% pressed.
        (false, true, _) => wash(77),
        (true, false, true) => ACCENT.lerp_to_gamma(Color32::WHITE, 0.08),
        (false, false, true) => wash(52),
        (_, false, false) => base,
    };
    let shown = pressed(ui, &response, rect, if prominent { ACCENT } else { ink() }, opacity);
    let painter = ui.painter();
    painter.rect_filled(shown, shown.height() / 2.0, fill.gamma_multiply(opacity));
    // Semibold on every one, as the SwiftUI screens'.
    let words = if prominent { Color32::WHITE } else { ink() };
    let text = galley(ui, title, BODY, SEMIBOLD, words.gamma_multiply(opacity), rect.width() - 24.0);
    centred(painter, &text, shown.center().x, shown.center().y - parts::middle(&text));
    response.clicked()
}

/// An SF Symbol as a texture of `ctx`'s, `points` tall-ish at `weight` (an `NSFontWeight`), in
/// white (tint it when painting): its texture and size in points. Made once per context.
pub fn symbol(ctx: &egui::Context, name: &str, points: f32, weight: f64) -> Option<(egui::TextureId, Vec2)> {
    let id = egui::Id::unique(("symbol", name, points.to_bits(), weight.to_bits()));
    if let Some(found) = ctx.data(|d| d.get_temp::<Option<(egui::TextureHandle, Vec2)>>(id)) {
        return found.map(|(t, s)| (t.id(), s));
    }
    let made = crate::mac::symbols::sized(name, f64::from(points), weight).map(|image| {
        let color = egui::ColorImage::from_rgba_premultiplied(image.size, &image.rgba);
        let texture = ctx.load_texture(name, color, egui::TextureOptions::LINEAR);
        (texture, vec2(image.size[0] as f32, image.size[1] as f32) / image.scale)
    });
    ctx.data_mut(|d| d.insert_temp(id, made.clone()));
    made.map(|(t, s)| (t.id(), s))
}

/// Paints `name` (see [`symbol`]) centred on `centre` in `tint`; its size, if it was made.
pub fn paint_symbol(ui: &egui::Ui, name: &str, points: f32, weight: f64, centre: egui::Pos2, tint: Color32) -> Option<Vec2> {
    let (texture, size) = symbol(ui.ctx(), name, points, weight)?;
    parts::icon(ui.painter(), texture, size, centre, tint);
    Some(size)
}

/// A fan of colour swatches, `size` points square: a card with its hole, two more behind it. Drawn
/// here, as SF's `swatchpalette` is busier, its cards ruled into squares. At 17 it is as tall as
/// SF's `sidebar.left` at [`TITLE3`], and its line as thick (measured: 14 and 1.225 points).
pub fn swatches(painter: &Painter, centre: egui::Pos2, size: f32, ink: Color32) {
    // On a square of 24, as icons are drawn.
    let at = |x: f32, y: f32| centre + vec2(x - 12.0, y - 12.0) * (size / 24.0);
    let arc = |x: f32, y: f32, r: f32, from: f32, to: f32| (0..=8).map(move |i| (from + (to - from) * i as f32 / 8.0).to_radians()).map(move |a| at(x + r * a.cos(), y + r * a.sin()));
    let stroke = egui::Stroke::new(size * (1.225 / 17.0), ink);
    let front: Vec<_> = arc(7.0, 17.0, 4.0, 0.0, 180.0).chain(arc(5.0, 5.0, 2.0, 180.0, 270.0)).chain(arc(9.0, 5.0, 2.0, 270.0, 360.0)).collect();
    let middle: Vec<_> = [at(11.0, 8.0)].into_iter().chain(arc(15.0, 7.4, 2.4, 225.0, 315.0)).chain(arc(16.9, 9.3, 2.4, -45.0, 45.0)).chain([at(9.9, 19.8)]).collect();
    let back: Vec<_> = [at(16.7, 13.0)].into_iter().chain(arc(19.0, 15.0, 2.0, 270.0, 360.0)).chain(arc(19.0, 19.0, 2.0, 0.0, 90.0)).chain([at(7.0, 21.0)]).collect();
    painter.add(egui::epaint::PathShape::closed_line(front, stroke));
    painter.add(egui::epaint::PathShape::line(middle, stroke));
    painter.add(egui::epaint::PathShape::line(back, stroke));
    painter.circle_filled(at(7.0, 17.0), size / 22.0, ink);
}

/// `NSFontWeightSemibold`, `NSFontWeightRegular`.
pub const SYMBOL_SEMIBOLD: f64 = 0.3;
pub const SYMBOL_REGULAR: f64 = 0.0;

/// `MessageScreen`: one line that names a full-window state, what is going on, what to check,
/// and a column of buttons, the first prominent. Returns the id of the button pressed (Return
/// presses the first, Escape the last when there are two or more). Drawn over a quiet backdrop
/// the caller lays.
pub struct Message<'a> {
    pub title: &'a str,
    /// Under the title, beside a small spinner: work is going on.
    pub progress: Option<&'a str>,
    pub message: Option<&'a str>,
    /// A symbol and a line each.
    pub steps: &'a [(&'a str, String)],
    pub buttons: &'a [(&'static str, &'a str)],
}

pub fn message(ui: &mut egui::Ui, rect: Rect, m: &Message) -> Option<&'static str> {
    let painter = ui.painter().clone();
    let now = ui.input(|i| i.time);
    let x = rect.center().x;
    let title = galley(ui, m.title, SCREEN_TITLE, BOLD, ink(), rect.width() - 80.0);
    let progress = m.progress.map(|p| text(ui, p, BODY, 400.0, secondary(), 360.0));
    let message = m.message.map(|s| galley(ui, s, BODY, 400.0, secondary(), 380.0));
    let steps: Vec<_> = m.steps.iter().map(|(symbol, line)| (*symbol, text(ui, line, BODY, 400.0, ink(), 380.0 - 36.0))).collect();
    let words: Vec<&str> = m.buttons.iter().map(|(_, t)| *t).collect();
    let button = button_size(ui, &words);

    let mut height = title.size().y;
    height += progress.as_ref().map_or(0.0, |p| 8.0 + p.size().y);
    height += message.as_ref().map_or(0.0, |g| 8.0 + g.size().y);
    if !steps.is_empty() {
        height += 24.0 + steps.iter().map(|(_, g)| g.size().y).sum::<f32>() + 14.0 * (steps.len() - 1) as f32;
    }
    if !m.buttons.is_empty() {
        height += 32.0 + m.buttons.len() as f32 * (button.y + 12.0) - 12.0;
    }
    let mut y = (rect.center().y - height / 2.0).max(rect.top() + 40.0);

    centred(&painter, &title, x, y);
    y += title.size().y;
    if let Some(p) = progress {
        y += 8.0;
        // `ProgressView().controlSize(.small)` beside the words, the pair centred.
        let width = 16.0 + 8.0 + p.size().x;
        let left = x - width / 2.0;
        parts::spinner(&painter, pos2(left + 8.0, y + p.size().y / 2.0), now, 0.5, ink());
        painter.galley(pos2(left + 24.0, y), p.clone(), Color32::WHITE);
        y += p.size().y;
        ui.ctx().request_repaint();
    }
    if let Some(g) = message {
        y += 8.0;
        centred(&painter, &g, x, y);
        y += g.size().y;
    }
    if !steps.is_empty() {
        y += 24.0;
        let left = x - 190.0;
        for (i, (symbol, g)) in steps.iter().enumerate() {
            if i > 0 {
                y += 14.0;
            }
            let line = g.rows.first().map_or(g.size().y, |r| r.height());
            paint_symbol(ui, symbol, BODY, SYMBOL_SEMIBOLD, pos2(left + 12.0, y + line / 2.0), secondary());
            painter.galley(pos2(left + 36.0, y), g.clone(), Color32::WHITE);
            y += g.size().y;
        }
    }
    let mut pressed = None;
    if !m.buttons.is_empty() {
        y += 32.0;
        for (i, (id, title)) in m.buttons.iter().enumerate() {
            let at = Rect::from_min_size(pos2(x - button.x / 2.0, y), button);
            if capsule(ui, at, title, i == 0, 1.0, true) {
                pressed = Some(*id);
            }
            y += button.y + 12.0;
        }
        let (enter, escape) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
        if enter {
            pressed = Some(m.buttons[0].0);
        }
        if escape && m.buttons.len() > 1 {
            pressed = m.buttons.last().map(|b| b.0);
        }
    }
    pressed
}
