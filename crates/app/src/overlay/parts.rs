//! Small pieces more than one control is drawn with, here and in the Mac's windows: a picture in
//! its place, the spinner, the tooltip. What only one control has stays with it.

use egui::{Color32, Context, FontId, Galley, Id, LayerId, Order, Painter, Pos2, Rect, Stroke, StrokeKind, TextureId, Vec2, pos2, vec2};
use egui::epaint::Shadow;

use super::theme::{SUBHEADLINE, ink, raised, wash};

/// All of a texture.
pub(crate) const WHOLE: Rect = Rect { min: Pos2::ZERO, max: pos2(1.0, 1.0) };

/// A symbol's `texture`, `size` points large, its middle at `centre`, in `tint`.
pub(crate) fn icon(painter: &Painter, texture: TextureId, size: Vec2, centre: Pos2, tint: Color32) {
    painter.image(texture, Rect::from_center_size(centre, size), WHOLE, tint);
}

/// How far down a line of words its letters have their middle, for setting it level with an icon
/// or in a button. Half the line's height is higher: it counts the room above for accents.
/// Capitals and Chinese share it.
pub(crate) fn middle(line: &Galley) -> f32 {
    let first = line.rows.first().and_then(|r| r.glyphs.first().map(|g| r.pos.y + g.pos.y));
    let size = line.job.sections.first().map(|s| s.format.font_id.size);
    // Half of SF's capitals, 0.705 of its size, over the baseline.
    first.zip(size).map_or(line.size().y / 2.0, |(baseline, size)| baseline - 0.36 * size)
}

/// The Mac's spinning wheel: twelve spokes, the leading one brightest, a turn a second; `scale`
/// 1 for `.large`.
pub(crate) fn spinner(painter: &Painter, centre: Pos2, now: f64, scale: f32, ink: Color32) {
    const SPOKES: usize = 12;
    let lead = ((now % 1.0) * SPOKES as f64) as usize;
    for i in 0..SPOKES {
        let angle = i as f32 / SPOKES as f32 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        let dir = vec2(angle.cos(), angle.sin());
        let age = (lead + SPOKES - i) % SPOKES;
        let alpha = 1.0 - age as f32 / SPOKES as f32 * 0.75;
        let color = ink.gamma_multiply(alpha);
        painter.line_segment([centre + dir * 8.0 * scale, centre + dir * 15.0 * scale], Stroke::new(3.0 * scale, color));
    }
}

/// The pointer rests this long before a tooltip.
const TOOLTIP_DELAY: f64 = 1.0;

/// The system's tooltip, after the pointer rests on `response` for a second: below where the
/// pointer then is, above where there is no room below, kept inside a view `size` large.
pub(crate) fn tooltip(ctx: &Context, response: &egui::Response, text: &str, size: Vec2) {
    let (since, place) = (response.id.with("hover"), response.id.with("hover at"));
    if !response.hovered() || text.is_empty() {
        ctx.data_mut(|d| {
            d.remove_temp::<f64>(since);
            d.remove_temp::<Pos2>(place);
        });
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
    // It stays where it came up while the pointer moves on over the same thing.
    let at = ctx.data_mut(|d| *d.get_temp_mut_or(place, at));
    let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("tooltip")));
    let galley = painter.layout(text.to_owned(), FontId::proportional(SUBHEADLINE), ink().gamma_multiply(0.9), 300.0);
    let pad = vec2(7.0, 4.0);
    let mut rect = Rect::from_min_size(at + vec2(0.0, 22.0), galley.size() + pad * 2.0);
    if rect.bottom() > size.y - 4.0 {
        rect = rect.translate(vec2(0.0, at.y - 6.0 - rect.bottom()));
    }
    rect = rect.translate(vec2((size.x - 4.0 - rect.right()).min(0.0), 0.0));
    painter.add(Shadow { offset: [0, 2], blur: 8, spread: 0, color: Color32::from_black_alpha(50) }.as_shape(rect, 5.0));
    painter.rect(rect, 5.0, raised(), Stroke::new(0.5, wash(40)), StrokeKind::Inside);
    painter.galley(rect.min + pad, galley, Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::super::theme::{BODY, SEMIBOLD};
    use super::*;

    /// Chinese and capitals alike, at the scale of the Mac's own screen, where half the line's
    /// height set them visibly low.
    #[test]
    fn a_lines_middle_is_its_letters() {
        let ctx = Context::default();
        ctx.set_fonts(super::super::fonts::definitions());
        let mut input = egui::RawInput::default();
        input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(2.0);
        let mut out = ctx.run_ui(input, |ui| {
            for (words, weight, size) in [("声音开", 400.0, BODY), ("键盘已关闭", SEMIBOLD, BODY), ("PS5", 400.0, BODY), ("继续", 400.0, 15.0)] {
                let format = super::super::fonts::format(FontId::proportional(size), Color32::WHITE, weight);
                let line = ui.painter().layout_job(egui::text::LayoutJob::single_section(words.into(), format));
                let row = &line.rows[0];
                let ink = row.glyphs.iter().fold(egui::Rangef::NOTHING, |all, g| {
                    let top = row.pos.y + g.pos.y + g.uv_rect.offset.y;
                    egui::Rangef::new(all.min.min(top), all.max.max(top + g.uv_rect.size.y))
                });
                assert!((middle(&line) - ink.center()).abs() < 0.4, "{words}: {} for letters at {ink:?}", middle(&line));
            }
        });
        out.textures_delta.clear();
    }
}
