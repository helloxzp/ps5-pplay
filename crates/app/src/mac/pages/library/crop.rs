//! Crop: which part of the person's picture or film is behind a console's page, what it
//! is called and, for a picture, what moves over it. It is kept whole, with the part remembered.

use std::path::PathBuf;

use egui::{Color32, Pos2, Rect, Sense, Stroke, StrokeKind, pos2, vec2};

use super::Library;
use super::sheet::{self, Fade, Field};
use crate::mac::pages::options;
use crate::mac::data::backdrop::{Backdrop, Choice};
use crate::mac::gloss;
use crate::overlay::link::Image;
use crate::tr::system;

/// The preview's longest side, in pixels.
const PREVIEW: f64 = 1400.0;
/// The part is never smaller than this much of the picture, across or down.
const LEAST: f32 = 0.1;
/// A corner is taken hold of within this of it, in points.
const GRIP: f32 = 14.0;

pub(super) struct Crop {
    /// The console it is for.
    id: String,
    path: PathBuf,
    /// It is a film, `preview` a frame of it.
    movie: bool,
    /// The picture small, until its texture is made.
    preview: Option<Image>,
    texture: Option<egui::TextureHandle>,
    /// The picture's width over its height.
    shape: f32,
    /// The part kept, in the picture's own width and height (0 to 1); the largest until drawn.
    part: Option<Rect>,
    /// What the person calls it, and for a picture its place in `options::effects`.
    name: String,
    effect: usize,
    /// Where in the part the pointer took hold of it, or which corner it did.
    held: Option<Held>,
    pub fade: Fade,
}

#[derive(Clone, Copy)]
enum Held {
    All(egui::Vec2),
    Corner { right: bool, bottom: bool },
}

impl Crop {
    /// For the console `id`, with the picture or film at `path`. None if it is neither a picture nor a film.
    pub(super) fn new(id: String, path: PathBuf) -> Option<Crop> {
        let picture = crate::mac::symbols::picture(&path, PREVIEW, gloss::ALL);
        let movie = picture.is_none();
        let preview = picture.or_else(|| crate::mac::components::movie::still(&path, PREVIEW))?;
        let shape = preview.size[0] as f32 / preview.size[1] as f32;
        // The file's own name to begin with.
        let name = path.file_stem().and_then(|n| n.to_str()).map(short).unwrap_or_default();
        let effect = Backdrop::load(&id).effect().max(1);
        Some(Crop { id, path, movie, preview: Some(preview), texture: None, shape, part: None, name, effect, held: None, fade: Fade::default() })
    }
}

/// A name as long as a menu's row has room for.
fn short(name: &str) -> String {
    name.trim_start().chars().take(24).collect()
}

/// The largest part `ratio` wide for its height (both in the picture's own units), in its middle.
fn largest(ratio: f32) -> Rect {
    let size = if ratio > 1.0 { vec2(1.0, 1.0 / ratio) } else { vec2(ratio, 1.0) };
    Rect::from_center_size(pos2(0.5, 0.5), size)
}

/// `part` with its top left at `to`, kept inside the picture.
fn moved(part: Rect, to: Pos2) -> Rect {
    let most = pos2(1.0 - part.width(), 1.0 - part.height());
    Rect::from_min_size(pos2(to.x.clamp(0.0, most.x.max(0.0)), to.y.clamp(0.0, most.y.max(0.0))), part.size())
}

/// `part` with one corner pulled to `to`, the one across from it staying; still `ratio`, and inside
/// the picture.
fn pulled(part: Rect, (right, bottom): (bool, bool), to: Pos2, ratio: f32) -> Rect {
    let fixed = pos2(if right { part.left() } else { part.right() }, if bottom { part.top() } else { part.bottom() });
    let room = vec2(if right { 1.0 - fixed.x } else { fixed.x }, if bottom { 1.0 - fixed.y } else { fixed.y });
    let wanted = vec2(if right { to.x - fixed.x } else { fixed.x - to.x }, if bottom { to.y - fixed.y } else { fixed.y - to.y });
    let least = LEAST.max(LEAST * ratio);
    let width = wanted.x.max(wanted.y * ratio).max(least).min(room.x).min(room.y * ratio);
    let size = vec2(width, width / ratio);
    Rect::from_two_pos(fixed, fixed + vec2(if right { size.x } else { -size.x }, if bottom { size.y } else { -size.y }))
}

pub(super) fn draw(ui: &mut egui::Ui, rect: Rect, l: &mut Library) {
    let Some(crop) = &mut l.cropping else { return };
    if let Some(preview) = crop.preview.take() {
        let color = egui::ColorImage::from_rgba_premultiplied(preview.size, &preview.rgba);
        crop.texture = Some(ui.ctx().load_texture("crop", color, egui::TextureOptions::LINEAR));
    }
    let Some(texture) = crop.texture.as_ref().map(egui::TextureHandle::id) else { return };
    // The part is the window's shape, as it fills it.
    let ratio = rect.width() / rect.height() / crop.shape;
    let mut part = crop.part.unwrap_or_else(|| largest(ratio));
    // Chosen in a window of another shape: about the same middle, as wide where it can be.
    if (part.width() / part.height() / ratio - 1.0).abs() > 0.01 {
        let width = part.width().min(ratio);
        part = moved(Rect::from_center_size(part.center(), vec2(width, width / ratio)), part.center() - vec2(width, width / ratio) / 2.0);
    }
    let (held, shape, movie, name, effect) = (&mut crop.held, crop.shape, crop.movie, &mut crop.name, &mut crop.effect);
    let mut save = false;
    let shown_up = sheet::show(ui, rect, "crop", 640.0, &mut crop.fade, |ui, fade| {
        let closing = fade.closing();
        sheet::title(ui, &if movie { system("Video Background", "视频背景") } else { system("Picture Background", "图片背景") });
        ui.add_space(6.0);
        sheet::how(ui, &system("Drag the frame to move it, its corners to resize it. It is the window's shape.", "拖动选框移动位置，拖动四角调整大小。选框的比例与窗口一致。"));
        ui.add_space(16.0);

        // The picture as large as the sheet and the window allow.
        let room = vec2(ui.available_width(), (rect.height() - 52.0 - 24.0 - if movie { 280.0 } else { 340.0 }).max(150.0));
        let size = if room.x / room.y > shape { vec2(room.y * shape, room.y) } else { vec2(room.x, room.x / shape) };
        let (row, _) = ui.allocate_exact_size(vec2(room.x, size.y), Sense::hover());
        let picture = Rect::from_center_size(row.center(), size);
        let on = |r: Rect| Rect::from_min_max(picture.min + r.min.to_vec2() * size, picture.min + r.max.to_vec2() * size);

        // One control for all of it: a press near a corner takes that, else the frame.
        let response = ui.interact(picture.expand(GRIP), egui::Id::unique("crop.frame"), Sense::drag());
        let frame = on(part);
        if response.drag_started() && !closing {
            let at = ui.input(|i| i.pointer.press_origin()).unwrap_or(frame.center());
            let corners = [(false, false, frame.left_top()), (true, false, frame.right_top()), (false, true, frame.left_bottom()), (true, true, frame.right_bottom())];
            *held = match corners.into_iter().find(|(_, _, c)| (*c - at).abs().max_elem() <= GRIP) {
                Some((right, bottom, _)) => Some(Held::Corner { right, bottom }),
                None if frame.contains(at) => Some(Held::All(at - frame.min)),
                None => None,
            };
        }
        if let (Some(held), Some(at)) = (*held, response.interact_pointer_pos().filter(|_| response.dragged())) {
            let unit = |p: Pos2| ((p - picture.min) / size).to_pos2();
            part = match held {
                Held::All(from) => moved(part, unit(at - from)),
                Held::Corner { right, bottom } => pulled(part, (right, bottom), unit(at), ratio),
            };
        }

        let (painter, frame) = (ui.painter(), on(part));
        painter.image(texture, picture, crate::overlay::parts::WHOLE, Color32::WHITE);
        let veil = Color32::from_black_alpha(150);
        for side in [
            Rect::from_min_max(picture.min, pos2(picture.right(), frame.top())),
            Rect::from_min_max(pos2(picture.left(), frame.bottom()), picture.max),
            Rect::from_min_max(pos2(picture.left(), frame.top()), pos2(frame.left(), frame.bottom())),
            Rect::from_min_max(pos2(frame.right(), frame.top()), pos2(picture.right(), frame.bottom())),
        ] {
            painter.rect_filled(side, 0.0, veil);
        }
        for third in [1.0 / 3.0, 2.0 / 3.0] {
            let thin = Stroke::new(0.5, Color32::from_white_alpha(90));
            painter.vline(frame.left() + frame.width() * third, frame.y_range(), thin);
            painter.hline(frame.x_range(), frame.top() + frame.height() * third, thin);
        }
        painter.rect_stroke(frame, 0.0, Stroke::new(1.0, Color32::WHITE), StrokeKind::Inside);
        for (corner, x, y) in [(frame.left_top(), 1.0, 1.0), (frame.right_top(), -1.0, 1.0), (frame.left_bottom(), 1.0, -1.0), (frame.right_bottom(), -1.0, -1.0)] {
            let thick = Stroke::new(3.0, Color32::WHITE);
            let corner = corner + vec2(x, y) * 1.5;
            painter.line_segment([corner - vec2(1.5 * x, 0.0), corner + vec2(16.0 * x, 0.0)], thick);
            painter.line_segment([corner - vec2(0.0, 1.5 * y), corner + vec2(0.0, 16.0 * y)], thick);
        }

        ui.add_space(16.0);
        sheet::label(ui, &crate::tr::tr("Name"));
        let hint = if movie { system("My Video", "我的视频") } else { system("My Picture", "我的图片") };
        let field = Field { text: name, hint: &hint, size: 14.0, mono: false, centred: false, enabled: !closing };
        if sheet::field(ui, "crop.name", field).changed() {
            *name = short(name);
        }
        // A film moves on its own.
        if !movie {
            ui.add_space(12.0);
            sheet::label(ui, &system("Effect", "效果"));
            let titles = options::effects().map(|(_, title, _)| title);
            if let Some(n) = sheet::segmented(ui, "crop.effect", &titles.each_ref().map(String::as_str), *effect, !closing) {
                *effect = n;
            }
        }
        ui.add_space(20.0);
        let (cancel, go) = sheet::buttons(ui, &system("Save", "保存"), true, false);
        if closing {
        } else if cancel {
            fade.close();
        } else if go {
            save = true;
            fade.close();
        }
    });
    crop.part = Some(part);
    if save {
        let effect = if crop.movie { String::new() } else { options::effects()[crop.effect].0.to_owned() };
        let choice = Choice { id: crop.id.clone(), path: crop.path.clone(), movie: crop.movie, part, name: crop.name.trim().to_owned(), effect };
        super::act(super::Act::Keep(Box::new(choice)));
    }
    if !shown_up {
        l.cropping = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inside(r: Rect) -> bool {
        r.left() > -1e-4 && r.top() > -1e-4 && r.right() < 1.0001 && r.bottom() < 1.0001
    }

    #[test]
    fn the_part_keeps_its_shape_and_stays_in_the_picture() {
        for ratio in [0.4, 1.0, 1.9] {
            let all = largest(ratio);
            assert!(inside(all) && (all.width() / all.height() - ratio).abs() < 1e-3);
            let small = pulled(all, (true, true), all.center(), ratio);
            assert!(small.width() < all.width() && small.min == all.min);
            for to in [pos2(-3.0, -3.0), pos2(5.0, 0.2), pos2(0.5, 9.0)] {
                assert!(inside(moved(small, to)), "{ratio} {to:?}");
                for corner in [(false, false), (true, false), (false, true), (true, true)] {
                    let r = pulled(small, corner, to, ratio);
                    assert!(inside(r) && (r.width() / r.height() - ratio).abs() < 1e-2, "{ratio} {to:?} {corner:?} {r:?}");
                    assert!(r.width() >= 0.0999 && r.height() >= 0.0999 || r.width() + 1e-3 >= small.width().min(0.1), "{r:?}");
                }
            }
        }
    }
}
