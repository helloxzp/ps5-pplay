//! Over the last frame while the stream restarts with a new Picture or HDR setting
//! (`SwitchingPicture` in StreamView.swift): the frame frosted and dimmed, a spinner, and what
//! it switches to.

use egui::emath::TSTransform;
use egui::{Color32, Context, FontFamily, FontId, Id, LayerId, Order, Rect, Vec2, pos2, vec2};
use serde::Deserialize;

use super::ui::{SECONDARY, SEMIBOLD};

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Switching {
    /// "Switching to HDR…".
    pub title: String,
    /// "Back in a few seconds. Your game keeps running."
    pub message: String,
}

/// `.title3` on the Mac.
const TITLE: f32 = 15.0;
const BODY: f32 = 13.0;
/// `ProgressView().controlSize(.large)`.
const SPINNER: f32 = 32.0;
/// The VStack's spacing; the title adds 6 above.
const SPACING: f32 = 10.0;

/// Draws `switching`, or the one before it while it fades away.
pub(super) fn draw(ctx: &Context, size: Vec2, switching: Option<&Switching>) {
    let kept = Id::unique("switching.last");
    let since = Id::unique("switching.since");
    let now = ctx.input(|i| i.time);
    if let Some(s) = switching {
        ctx.data_mut(|d| {
            d.insert_temp(kept, s.clone());
            if d.get_temp::<f64>(since).is_none() {
                d.insert_temp(since, now);
            }
        });
    }
    let Some(shown) = switching.cloned().or_else(|| ctx.data(|d| d.get_temp::<Switching>(kept))) else { return };
    // In over 0.3 s, out over 0.25 s.
    let duration = if switching.is_some() { 0.3 } else { 0.25 };
    let t = ctx.animate_bool_with_time_and_easing(Id::unique("switching"), switching.is_some(), duration, egui::emath::easing::quadratic_out);
    if t <= 0.0 {
        ctx.data_mut(|d| {
            d.remove::<Switching>(kept);
            d.remove::<f64>(since);
        });
        return;
    }
    let screen = Rect::from_min_size(pos2(0.0, 0.0), size);
    let back = ctx.layer_painter(LayerId::new(Order::Foreground, Id::unique("switching.back")));
    // Frosts the frozen frame; the dim keeps the words readable on bright scenes.
    let [backdrop, material, _] = super::ui::glass(screen, 0, Color32::TRANSPARENT);
    let mut frost = back.clone();
    frost.multiply_opacity(0.6 * t);
    frost.extend([backdrop, material]);
    back.rect_filled(screen, 0, Color32::from_black_alpha((0.3 * 255.0 * t) as u8));

    // The words come in after the frost: `.smooth(duration: 0.35).delay(0.1)`, from 0.96 and
    // 8 points low.
    let start = ctx.data(|d| d.get_temp::<f64>(since)).unwrap_or(now);
    let c = egui::emath::easing::cubic_out((((now - start - 0.1) / 0.35) as f32).clamp(0.0, 1.0));
    let layer = LayerId::new(Order::Foreground, Id::unique("switching.front"));
    let mut painter = ctx.layer_painter(layer);
    painter.multiply_opacity(c * t);
    let scale = 0.96 + 0.04 * c;
    let centre = screen.center();
    ctx.set_transform_layer(layer, TSTransform::new(centre.to_vec2() * (1.0 - scale) + vec2(0.0, 8.0 * (1.0 - c)), scale));

    let text = |s: &str, size: f32, weight: f32, color: Color32| {
        let mut job = egui::text::LayoutJob::default();
        job.append(s, 0.0, egui::TextFormat {
            font_id: FontId::new(size, FontFamily::Proportional),
            color,
            coords: egui::epaint::text::VariationCoords::new([("wght", weight)]),
            ..Default::default()
        });
        job.halign = egui::Align::Center;
        painter.layout_job(job)
    };
    let title = text(&shown.title, TITLE, SEMIBOLD, Color32::WHITE);
    let message = text(&shown.message, BODY, 400.0, SECONDARY);
    let height = SPINNER + SPACING + 6.0 + title.size().y + SPACING + message.size().y;
    let mut y = centre.y - height / 2.0;
    spinner(&painter, pos2(centre.x, y + SPINNER / 2.0), now, 1.0);
    y += SPINNER + SPACING + 6.0;
    let title_height = title.size().y;
    painter.galley(pos2(centre.x, y), title, Color32::WHITE);
    y += title_height + SPACING;
    painter.galley(pos2(centre.x, y), message, SECONDARY);
    ctx.request_repaint();
}

/// The Mac's spinning wheel: twelve spokes, the leading one brightest, a turn a second; `scale`
/// 1 for `.large`.
pub(crate) fn spinner(painter: &egui::Painter, centre: egui::Pos2, now: f64, scale: f32) {
    const SPOKES: usize = 12;
    let lead = ((now % 1.0) * SPOKES as f64) as usize;
    for i in 0..SPOKES {
        let angle = i as f32 / SPOKES as f32 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        let dir = vec2(angle.cos(), angle.sin());
        let age = (lead + SPOKES - i) % SPOKES;
        let alpha = 1.0 - age as f32 / SPOKES as f32 * 0.75;
        let color = Color32::WHITE.gamma_multiply(alpha);
        painter.line_segment([centre + dir * 8.0 * scale, centre + dir * 15.0 * scale], egui::Stroke::new(3.0 * scale, color));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(ctx: &Context, at: f64, s: Option<&Switching>) -> Rect {
        let size = vec2(800.0, 600.0);
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size)), time: Some(at), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| draw(ui.ctx(), size, s));
        out.textures_delta.clear();
        ctx.tessellate(out.shapes, 1.0).iter().fold(Rect::NOTHING, |r, p| match &p.primitive {
            egui::epaint::Primitive::Mesh(m) if !m.is_empty() => r.union(m.calc_bounds()),
            _ => r,
        })
    }

    #[test]
    fn covers_the_picture_while_switching_and_fades_away_after() {
        let ctx = Context::default();
        let s = Switching { title: "Switching to HDR…".into(), message: "Back in a few seconds.".into() };
        for i in 0..60 {
            bounds(&ctx, i as f64 / 60.0, Some(&s));
        }
        let shown = bounds(&ctx, 1.0, Some(&s));
        assert!(shown.width() >= 799.0 && shown.height() >= 599.0, "{shown:?}");
        for i in 0..60 {
            bounds(&ctx, 1.1 + i as f64 / 60.0, None);
        }
        assert!(!bounds(&ctx, 2.5, None).is_positive());
    }
}
