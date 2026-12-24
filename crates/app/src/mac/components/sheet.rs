//! The library's sheets (`FormSheet`): a card that hangs from under the toolbar over the
//! window, and its parts (title, words, a text field, capsule buttons).

use egui::emath::TSTransform;
use egui::{Color32, Rect, Response, Sense, pos2, vec2};

use crate::mac::components::motion;
use crate::mac::ui::{self, BODY, BOLD, CALLOUT};
use crate::overlay::paint;
use crate::overlay::parts::middle;
use crate::overlay::theme::{RED, ink, light, raised, secondary, wash};

/// A sheet comes and goes as the system's do: it grows into place on a spring of this duration as
/// it fades in, and shrinks a little as it fades out. The card fades as one picture
/// ([`paint::group`]): shape by shape, its shadow showed through, a dark ghost (2026-12-25).
const SPRING: f64 = 0.4;
const FADE_IN: f64 = 0.18;
const OUT: f64 = 0.25;
/// Its size as it starts to come, and as it is gone.
const SMALL: f32 = 0.9;
const GONE: f32 = 0.95;
const INSET: f32 = 28.0;
/// The sheet's right margin beside its scroll bar.
const SCROLL_MARGIN: f32 = 8.0;

/// A sheet's coming and going, on egui's clock.
#[derive(Default)]
pub(in crate::mac) struct Fade {
    /// When it began to come, and whether a frame has shown it since.
    opened: Option<f64>,
    seen: bool,
    closing: Option<f64>,
    /// Asked to close outside a frame (no clock there): closes on the next.
    close_soon: bool,
}

impl Fade {
    /// Goes from the next frame.
    pub(in crate::mac) fn close(&mut self) {
        self.close_soon = true;
    }

    pub(in crate::mac) fn closing(&self) -> bool {
        self.closing.is_some() || self.close_soon
    }
}

/// The sheet `width` wide over `rect`, drawn by `content`, which is handed the fade to close it
/// (and to see that it is closing, when it should take nothing). False once it has gone:
/// the caller lets it go.
pub(in crate::mac) fn show(ui: &mut egui::Ui, rect: Rect, id: &str, width: f32, fade: &mut Fade, content: impl FnOnce(&mut egui::Ui, &mut Fade)) -> bool {
    let now = ui.input(|i| i.time);
    if std::mem::take(&mut fade.close_soon) {
        fade.closing.get_or_insert(now);
    }
    // egui only measures a new `Area` in its first pass, unseen: a second one in the same frame
    // shows it, where the bare page would have for a frame.
    if fade.opened.is_none() {
        ui.ctx().request_discard("a new sheet");
    }
    let mut opened = *fade.opened.get_or_insert(now);
    // Its first frame lays out all its words and takes the longest: the clock starts after it, or
    // the move would jump ahead.
    if !fade.seen && now > opened {
        fade.seen = true;
        opened = now - 1.0 / 120.0;
        fade.opened = Some(opened);
    }
    let (scale, alpha) = match fade.closing {
        Some(at) if now - at >= OUT => return false,
        Some(at) => {
            let gone = motion::fade(now - at, OUT);
            (1.0 - (1.0 - GONE) * gone, 1.0 - gone)
        }
        // Settled: exactly in place, its words sharp.
        None if now - opened >= 1.5 * SPRING => (1.0, 1.0),
        None => (SMALL + (1.0 - SMALL) * motion::smooth(now - opened, SPRING), motion::fade(now - opened, FADE_IN)),
    };
    let scale = if motion::reduced() { 1.0 } else { scale };
    if now - opened < 1.5 * SPRING || fade.closing.is_some() {
        ui.ctx().request_repaint();
    }
    // The window behind takes no clicks. It isn't dimmed: over a light page that read as a flash
    // each time a sheet came up (2026-12-25); the card's shadow sets it apart.
    ui.interact(rect, egui::Id::unique((id, "behind")), Sense::click_and_drag());

    let at = pos2(rect.center().x - width / 2.0, rect.top() + 52.0);
    egui::Area::new(egui::Id::unique(id)).order(egui::Order::Foreground).fixed_pos(at).fade_in(false).show(ui.ctx(), |ui| {
        ui.painter().add(paint::group(alpha));
        // From its top edge's middle, where it hangs.
        let hung = vec2(rect.center().x, at.y);
        ui.ctx().set_transform_layer(ui.layer_id(), TSTransform::new(hung * (1.0 - scale), scale));
        egui::Frame::NONE
            .fill(raised())
            .stroke(egui::Stroke::new(1.0, wash(28)))
            .corner_radius(12.0)
            .shadow(egui::epaint::Shadow { offset: [0, 6], blur: 24, spread: 0, color: Color32::from_black_alpha(70) })
            // The scroll reaches into the right margin, and its bar runs there, clear of the
            // content: over the content it covered the fields' right edges.
            // The top and bottom insets are inside the scroll, so what is drawn past a control's
            // edge (the ring about a focused button) is not cut off by the scroll's clip.
            .inner_margin(egui::Margin { left: INSET as i8, right: SCROLL_MARGIN as i8, top: 0, bottom: 0 })
            .show(ui, |ui| {
                ui.set_width(width - INSET - SCROLL_MARGIN);
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                // Taller than the window allows: it scrolls, as a sheet's form does.
                // The Area's own height is last frame's, so the scroll's is set outright. 24 left
                // under it: with 40, the edit form missed fitting a new window by a few points.
                let tallest = rect.height() - 52.0 - 24.0;
                // Not shrunk to the content's width (egui's default), which put the bar back on
                // the content's edge.
                egui::ScrollArea::vertical().auto_shrink([false, true]).max_height(tallest).min_scrolled_height(tallest).show(ui, |ui| {
                    ui.set_width(width - 2.0 * INSET);
                    ui.add_space(INSET);
                    content(ui, fade);
                    ui.add_space(INSET);
                });
            });
    });
    true
}

/// The sheet's title, bold.
pub(in crate::mac) fn title(ui: &mut egui::Ui, s: &str) {
    let g = ui::text(ui, s, 17.0, BOLD, ink(), ui.available_width());
    put(ui, g);
}

/// Words in `color`, the sheet's width.
pub(in crate::mac) fn words(ui: &mut egui::Ui, s: &str, size: f32, color: Color32) {
    let g = ui::text(ui, s, size, 400.0, color, ui.available_width());
    put(ui, g);
}

/// The body's instructions, secondary.
pub(in crate::mac) fn how(ui: &mut egui::Ui, s: &str) {
    words(ui, s, BODY, secondary());
}

/// A line under a field: an error in red, else a note; one empty line when neither, so the
/// sheet keeps its height.
pub(in crate::mac) fn message(ui: &mut egui::Ui, error: Option<&str>, note: Option<&str>) {
    match (error, note) {
        (Some(e), _) => words(ui, e, CALLOUT, RED),
        (None, Some(n)) => words(ui, n, CALLOUT, secondary()),
        _ => words(ui, " ", CALLOUT, secondary()),
    }
}

fn put(ui: &mut egui::Ui, g: std::sync::Arc<egui::Galley>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), g.size().y), Sense::hover());
    ui.painter().galley(rect.min, g, Color32::WHITE);
}

/// A macOS text field the sheet's width: a dark well, a hairline edge, the accent ring while it
/// has the keys. `size` and `mono` set its type; `centred` its alignment.
pub(in crate::mac) struct Field<'a> {
    pub text: &'a mut String,
    pub hint: &'a str,
    pub size: f32,
    pub mono: bool,
    pub centred: bool,
    pub enabled: bool,
}

pub(in crate::mac) fn field(ui: &mut egui::Ui, id: &str, f: Field) -> Response {
    let height = (f.size * 1.3 + 14.0).max(30.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let font = if f.mono { egui::FontId::monospace(f.size) } else { egui::FontId::proportional(f.size) };
    let hint = egui::RichText::new(f.hint).font(font.clone()).color(ink().gamma_multiply(0.3));
    // Top-aligned: TextEdit is at least `interact_size.y` tall, more than a row, and would centre
    // the text in that, lower than placed below.
    let align = if f.centred { egui::Align2::CENTER_TOP } else { egui::Align2::LEFT_TOP };
    let edit = egui::TextEdit::singleline(f.text)
        .id(egui::Id::unique(("field", id)))
        .font(font.clone())
        .hint_text(hint)
        .align(align)
        .frame(egui::Frame::NONE)
        .text_color(ink())
        .margin(egui::Margin::ZERO)
        .desired_width(rect.width() - 20.0)
        .interactive(f.enabled);
    // One line of this font, placed so its capitals' middle is the well's, as AppKit centres a
    // field's text: the row's own middle is lower than the letters' (room above for accents).
    let (row, middle) = ui.fonts_mut(|fonts| {
        let h = fonts.layout_no_wrap("H".into(), font.clone(), Color32::WHITE);
        let caps = h.rows.first().and_then(|r| r.glyphs.first()).map(|g| g.pos.y + g.uv_rect.offset.y + g.uv_rect.size.y / 2.0);
        let row = fonts.row_height(&font);
        (row, caps.unwrap_or(row / 2.0))
    });
    let inner = Rect::from_min_size(pos2(rect.left() + 10.0, rect.center().y - middle), vec2(rect.width() - 20.0, row));
    let painter = ui.painter().clone();
    // The well first, the text over it.
    painter.rect_filled(rect, 7.0, if light() { Color32::WHITE } else { Color32::from_black_alpha(70) });
    painter.rect_stroke(rect, 7.0, egui::Stroke::new(1.0, wash(30)), egui::StrokeKind::Inside);
    let response = ui.put(inner, edit);
    if response.has_focus() {
        painter.rect_stroke(rect.expand(1.0), 8.0, egui::Stroke::new(2.5, ui::ACCENT.gamma_multiply(0.45)), egui::StrokeKind::Outside);
    }
    response
}

/// A label over a field, as a form row's title.
pub(in crate::mac) fn label(ui: &mut egui::Ui, s: &str) {
    words(ui, s, CALLOUT, secondary());
    ui.add_space(4.0);
}

/// Two or more choices side by side (`.segmented`): the one clicked.
pub(in crate::mac) fn segmented(ui: &mut egui::Ui, id: &str, choices: &[&str], chosen: usize, enabled: bool) -> Option<usize> {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let painter = ui.painter().clone();
    // A groove, the chosen one lifted out of it.
    let (groove, chip) = if light() { (wash(26), Color32::WHITE) } else { (Color32::from_black_alpha(70), wash(46)) };
    painter.rect_filled(rect, 7.0, groove);
    let w = rect.width() / choices.len() as f32;
    let mut picked = None;
    for (i, c) in choices.iter().enumerate() {
        let at = Rect::from_min_size(pos2(rect.left() + w * i as f32, rect.top()), vec2(w, rect.height())).shrink(2.0);
        if i == chosen {
            painter.rect_filled(at, 5.0, chip);
        }
        let g = ui::text(ui, c, BODY, if i == chosen { 600.0 } else { 400.0 }, ink(), f32::INFINITY);
        painter.galley(at.center() - vec2(g.size().x / 2.0, middle(&g)), g, Color32::WHITE);
        let sense = if enabled { Sense::click() } else { Sense::hover() };
        if ui.interact(at, egui::Id::unique(("segment", id, i)), sense).clicked() && i != chosen {
            picked = Some(i);
        }
    }
    picked
}

/// A group's heading in the form, as `Section("Stream")`.
pub(in crate::mac) fn heading(ui: &mut egui::Ui, s: &str) {
    let g = ui::text(ui, s, CALLOUT, 600.0, secondary(), ui.available_width());
    put(ui, g);
    ui.add_space(6.0);
}

/// A `Picker` row: `title` on the left, `value` and a chevron on the right in a well. When
/// clicked, where its menu should come up (the well's bottom left).
pub(in crate::mac) fn picker(ui: &mut egui::Ui, title: &str, value: &str, enabled: bool) -> Option<(f64, f64)> {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    let label = ui::text(ui, title, BODY, 400.0, ink(), row.width() / 2.0);
    ui.painter().galley(pos2(row.left(), row.center().y - middle(&label)), label, Color32::WHITE);
    let words = ui::text(ui, value, BODY, 400.0, ink(), row.width() / 2.0);
    let well = Rect::from_min_max(pos2(row.right() - words.size().x - 34.0, row.top()), row.right_bottom());
    let response = ui.interact(well, egui::Id::unique(("picker", title)), if enabled { Sense::click() } else { Sense::hover() });
    let fill = if response.is_pointer_button_down_on() { 60 } else if response.hovered() { 46 } else { 36 };
    ui.painter().rect_filled(well, 6.0, wash(fill));
    ui.painter().galley(pos2(well.left() + 10.0, well.center().y - middle(&words)), words, Color32::WHITE);
    ui::paint_symbol(ui, "chevron.up.chevron.down", 10.0, ui::SYMBOL_SEMIBOLD, pos2(well.right() - 12.0, well.center().y), secondary());
    response.clicked().then(|| (f64::from(well.left()), f64::from(well.bottom() + 4.0)))
}

/// A link-styled line, centred: true when clicked.
pub(in crate::mac) fn link(ui: &mut egui::Ui, s: &str, enabled: bool) -> bool {
    let tint = if enabled { ui::ACCENT } else { secondary() };
    let g = ui::text(ui, s, CALLOUT, 400.0, tint, ui.available_width());
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), g.size().y), Sense::hover());
    let at = Rect::from_center_size(row.center(), g.size());
    let response = ui.interact(at, egui::Id::unique(("link", s)), if enabled { Sense::click() } else { Sense::hover() });
    let g_color = if response.hovered() && enabled { Color32::WHITE } else { Color32::WHITE.gamma_multiply(0.9) };
    ui.painter().galley(at.min, g, g_color);
    if response.hovered() && enabled {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.clicked()
}

/// Cancel and the action, as the game window's capsules, centred side by side; `busy` puts a
/// spinner in the action. (cancel, action): Escape and Return count as clicks.
pub(in crate::mac) fn buttons(ui: &mut egui::Ui, action: &str, can: bool, busy: bool) -> (bool, bool) {
    let cancel_title = crate::tr::tr("Cancel");
    let size = ui::button_size(ui, &[action, &cancel_title]);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), size.y), Sense::hover());
    let cancel_rect = Rect::from_min_size(pos2(row.center().x - 6.0 - size.x, row.top()), size);
    let action_rect = Rect::from_min_size(pos2(row.center().x + 6.0, row.top()), size);
    let opacity = |on: bool| if on { 1.0 } else { 0.45 };
    let (enter, escape) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
    let cancel = ui::capsule(ui, cancel_rect, &cancel_title, false, opacity(!busy), !busy) || (escape && !busy);
    let go = ui::capsule(ui, action_rect, if busy { "" } else { action }, true, opacity(can || busy), can && !busy) || (enter && can && !busy);
    if busy {
        crate::overlay::parts::spinner(ui.painter(), action_rect.center(), ui.input(|i| i.time), 0.35, Color32::WHITE);
        ui.ctx().request_repaint();
    }
    (cancel, go)
}
