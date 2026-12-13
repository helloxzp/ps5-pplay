//! A short notice at the top or bottom of the picture (`ToastHost` in Toast.swift): a
//! controller came or went, the network dipped. The app keeps the clock; this side draws it in
//! and out.

use egui::{Color32, Context, FontFamily, FontId, Id, LayerId, Order, Pos2, Rect, Vec2, pos2, vec2};
use serde::Deserialize;

use super::ui::{Icons, SEMIBOLD};

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Toast {
    /// A new notice, even with the same words, comes in again.
    pub id: String,
    pub symbol: String,
    pub text: String,
    /// At the top edge (the quick menu owns the bottom); else at the bottom.
    #[serde(default)]
    pub top: bool,
}

const HEIGHT: f32 = 40.0;
const PAD: f32 = 16.0;
const LABEL_SPACING: f32 = 6.0;
const BODY: f32 = 13.0;
const TOP_GAP: f32 = 14.0;
const BOTTOM_GAP: f32 = 28.0;
/// `Motion.settle`, `.smooth(duration: 0.45)`.
const SETTLE: f32 = 0.45;

/// Draws `toast`, or the one before it while it slides away.
pub(super) fn draw(ctx: &Context, size: Vec2, toast: Option<&Toast>, icons: &Icons) {
    let kept = Id::unique("toast.last");
    if let Some(t) = toast {
        ctx.data_mut(|d| d.insert_temp(kept, t.clone()));
    }
    let Some(shown) = toast.cloned().or_else(|| ctx.data(|d| d.get_temp::<Toast>(kept))) else { return };
    // A new id starts again from nothing, as SwiftUI's `.id(toast.id)` swaps the view.
    let t = ctx.animate_bool_with_time_and_easing(Id::unique("toast").with(&shown.id), toast.is_some(), SETTLE, egui::emath::easing::cubic_out);
    if t <= 0.0 {
        ctx.data_mut(|d| d.remove::<Toast>(kept));
        return;
    }
    let mut painter = ctx.layer_painter(LayerId::new(Order::Foreground, Id::unique("toast.layer")));
    painter.multiply_opacity(t);
    let font = FontId::new(BODY, FontFamily::Proportional);
    let glyph = icons.get(&shown.symbol).copied();
    let taken = glyph.map_or(0.0, |(_, g)| g.x + LABEL_SPACING);
    let mut job = egui::text::LayoutJob::default();
    job.append(&shown.text, 0.0, egui::TextFormat {
        font_id: font,
        color: Color32::WHITE,
        coords: egui::epaint::text::VariationCoords::new([("wght", SEMIBOLD)]),
        ..Default::default()
    });
    job.wrap = egui::text::TextWrapping {
        max_width: (size.x - 2.0 * (PAD + TOP_GAP) - taken).max(0.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let title = painter.layout_job(job);
    let width = PAD * 2.0 + taken + title.size().x;
    // `.move(edge:)`: in from beyond its edge.
    let travel = (HEIGHT + if shown.top { TOP_GAP } else { BOTTOM_GAP }) * (1.0 - t);
    let y = if shown.top { TOP_GAP - travel } else { size.y - BOTTOM_GAP - HEIGHT + travel };
    let rect = Rect::from_min_size(pos2(((size.x - width) / 2.0).round(), y), vec2(width, HEIGHT));
    painter.extend(super::ui::glass(rect, (HEIGHT / 2.0) as u8, Color32::TRANSPARENT));
    let mut at = rect.left() + PAD;
    if let Some((texture, g)) = glyph {
        painter.image(texture, Rect::from_center_size(pos2(at + g.x / 2.0, rect.center().y), g), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
        at += taken;
    }
    let top = rect.center().y - title.size().y / 2.0;
    painter.galley_with_override_text_color(pos2(at, top), title, Color32::WHITE);
    if t < 1.0 {
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The frames of 60 Hz from `from`, each drawing `toast`; the last frame's meshes' bounds.
    fn frames(ctx: &Context, from: f64, count: usize, toast: Option<&Toast>) -> Rect {
        let size = vec2(800.0, 600.0);
        let mut bounds = Rect::NOTHING;
        for i in 0..count {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                time: Some(from + i as f64 / 60.0),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| draw(ui.ctx(), size, toast, &Icons::new()));
            out.textures_delta.clear();
            bounds = ctx.tessellate(out.shapes, 1.0).iter().fold(Rect::NOTHING, |r, p| match &p.primitive {
                egui::epaint::Primitive::Mesh(m) => r.union(m.calc_bounds()),
                _ => r,
            });
        }
        bounds
    }

    #[test]
    fn a_toast_settles_at_its_edge_and_slides_away_when_cleared() {
        let ctx = Context::default();
        let toast = Toast { id: "1".into(), symbol: "x".into(), text: "Network is slow".into(), top: false };
        let shown = frames(&ctx, 0.0, 60, Some(&toast));
        assert!((shown.bottom() - (600.0 - BOTTOM_GAP)).abs() < 1.0, "{shown:?}");
        assert!((shown.center().x - 400.0).abs() < 1.0);
        // Cleared: still drawn, lower, for a moment; then gone.
        let leaving = frames(&ctx, 1.0, 10, None);
        assert!(leaving.is_positive() && leaving.top() > shown.top(), "{leaving:?}");
        assert!(!frames(&ctx, 1.2, 60, None).is_positive());
        // At the top while the quick menu is open.
        let top = Toast { id: "2".into(), top: true, ..toast };
        assert!((frames(&ctx, 3.0, 60, Some(&top)).top() - TOP_GAP).abs() < 1.0);
    }
}
