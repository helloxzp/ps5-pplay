//! `Form` in `.formStyle(.grouped)`, as the Mac draws it: sections of rounded cards under a
//! header and over a footer, rows with a title and a smaller, dimmer note on the left and their
//! control on the right (a switch, a pop-up button, a slider), a line between rows.
//!
//! ponytail: no pad focus ring and no keyboard focus on the controls; the pop-up's menu opens
//! under its button, not with the chosen item over it.

use egui::{Color32, Rect, Sense, Shape, Stroke, pos2, vec2};

use crate::mac::ui::{self, BODY, SEMIBOLD, SUBHEADLINE, SYMBOL_SEMIBOLD, paint_symbol};
use crate::overlay::parts::middle;
use crate::overlay::theme::{ink, secondary, wash};

/// The Mac's `labelColor`.
pub fn label_color() -> Color32 {
    ink().gamma_multiply(0.85)
}
/// A card's fill, and the lines in and around it.
const CARD: u8 = 10;
const RULE: u8 = 18;
/// A push button's height.
const PUSH: f32 = 22.0;
const PAD_X: f32 = 10.0;
const PAD_Y: f32 = 8.0;

/// A pop-up's choices: `(raw, title)` in groups, each under its heading.
pub type Choices = Vec<(Option<String>, Vec<(String, String)>)>;

/// What a row's control asks for: a choice from a pop-up, which opens after the frame.
pub struct Popup {
    /// The pop-up's rows (`(id, title, checked)`; an empty id a line, a `-` id a heading).
    pub rows: Vec<(String, String, bool)>,
    /// Where it opens, in the window's points from its top left.
    pub at: (f64, f64),
}

/// A section's rows, laid out down its card.
pub struct Rows<'a> {
    ui: &'a mut egui::Ui,
    count: usize,
    /// A pop-up asked for this frame.
    pub popup: &'a mut Option<Popup>,
}

/// A section: `header` over the card, `footer` under it.
pub fn section(ui: &mut egui::Ui, header: Option<&str>, footer: Option<&str>, popup: &mut Option<Popup>, rows: impl FnOnce(&mut Rows)) {
    let width = ui.available_width();
    if let Some(header) = header {
        let text = ui::text(ui, header, BODY, SEMIBOLD, label_color(), width - 2.0 * PAD_X);
        let (rect, _) = ui.allocate_exact_size(vec2(width, text.size().y + 6.0), Sense::hover());
        ui.painter().galley(pos2(rect.left() + PAD_X, rect.top()), text, Color32::WHITE);
    }
    let card = ui.painter().add(Shape::Noop);
    let top = ui.cursor().top();
    let mut list = Rows { ui, count: 0, popup };
    rows(&mut list);
    let ui = list.ui;
    let rect = Rect::from_min_max(pos2(ui.min_rect().left(), top), pos2(ui.min_rect().left() + width, ui.cursor().top()));
    ui.painter().set(card, Shape::rect_filled(rect, 8.0, wash(CARD)));
    ui.painter().rect_stroke(rect, 8.0, Stroke::new(0.5, wash(RULE)), egui::StrokeKind::Inside);
    if let Some(footer) = footer {
        let text = ui::text(ui, footer, SUBHEADLINE, 400.0, secondary(), width - 2.0 * PAD_X);
        let (rect, _) = ui.allocate_exact_size(vec2(width, text.size().y + 6.0), Sense::hover());
        ui.painter().galley(pos2(rect.left() + PAD_X, rect.top() + 6.0), text, Color32::WHITE);
    }
    ui.add_space(20.0);
}

impl Rows<'_> {
    pub fn ctx(&self) -> &egui::Context {
        self.ui.ctx()
    }

    /// A row of `title` and `note` with a control `control` in size on its right: the row's rect
    /// and the control's.
    fn row(&mut self, title: &str, note: Option<&str>, control: egui::Vec2, enabled: bool) -> (Rect, Rect) {
        self.row_in(title, note, control, enabled, usize::MAX, 0.0)
    }

    /// [`Self::row`], its title cut to `lines` lines, its words `lead` further in.
    fn row_in(&mut self, title: &str, note: Option<&str>, control: egui::Vec2, enabled: bool, lines: usize, lead: f32) -> (Rect, Rect) {
        let width = self.ui.available_width();
        let text_width = (width - 2.0 * PAD_X - lead - control.x - 16.0).max(80.0);
        let tint = |c: Color32| if enabled { c } else { c.gamma_multiply(0.4) };
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = text_width;
        job.wrap.max_rows = lines;
        job.append(title, 0.0, crate::overlay::fonts::format(egui::FontId::proportional(BODY), tint(label_color()), 400.0));
        let title = self.ui.ctx().fonts_mut(|f| f.layout_job(job));
        let note = note.filter(|n| !n.is_empty()).map(|n| ui::text(self.ui, n, SUBHEADLINE, 400.0, tint(secondary()), text_width));
        let words = title.size().y + note.as_ref().map_or(0.0, |n| 2.0 + n.size().y);
        let height = words.max(control.y).max(22.0) + 2.0 * PAD_Y;
        let (rect, _) = self.ui.allocate_exact_size(vec2(width, height), Sense::hover());
        self.part(rect);
        let painter = self.ui.painter();
        let mut y = rect.top() + (height - words) / 2.0;
        painter.galley(pos2(rect.left() + PAD_X + lead, y), title.clone(), Color32::WHITE);
        y += title.size().y + 2.0;
        if let Some(note) = note {
            painter.galley(pos2(rect.left() + PAD_X + lead, y), note, Color32::WHITE);
        }
        let control = Rect::from_min_size(pos2(rect.right() - PAD_X - control.x, rect.center().y - control.y / 2.0), control);
        (rect, control)
    }

    /// A switch. True when it was flipped (and stored).
    pub fn toggle(&mut self, title: &str, note: &str, key: &str, default: bool) -> bool {
        let on = crate::mac::settings::bool(key, default);
        if self.switch(title, note, key, on) {
            crate::mac::settings::set_bool(key, !on);
            return true;
        }
        false
    }

    /// A switch showing `on`, kept by the caller. True when clicked.
    pub fn switch(&mut self, title: &str, note: &str, id: &str, on: bool) -> bool {
        let (_, at) = self.row(title, Some(note), vec2(30.0, 17.0), true);
        let response = self.ui.interact(at.expand(4.0), egui::Id::unique(("switch", id)), Sense::click());
        let t = self.ui.ctx().animate_bool_with_time(egui::Id::unique(("switch on", id)), on, 0.15);
        let painter = self.ui.painter();
        let off = wash(40);
        let track = lerp_color(off, ui::ACCENT, t);
        painter.rect_filled(at, at.height() / 2.0, track);
        let knob = at.height() / 2.0 - 1.0;
        let x = at.left() + 1.0 + knob + (at.width() - 2.0 - 2.0 * knob) * t;
        painter.circle_filled(pos2(x, at.center().y), knob, Color32::WHITE);
        response.clicked()
    }

    /// A pop-up button of `choices`, the one stored at `key` (`chosen`) showing. Picking one
    /// sends `set:<key>:<raw>`.
    pub fn picker(&mut self, title: &str, note: Option<&str>, key: &str, chosen: &str, choices: &Choices) {
        let shown = choices.iter().flat_map(|(_, c)| c).find(|(raw, _)| raw == chosen).map_or(String::new(), |(_, t)| t.clone());
        let words = ui::text(self.ui, &shown, BODY, 400.0, label_color(), f32::INFINITY);
        let size = vec2(words.size().x + 30.0, 22.0);
        let (_, at) = self.row(title, note, size, true);
        let response = self.ui.interact(at, egui::Id::unique(("picker", key)), Sense::click());
        let painter = self.ui.painter();
        let fill = if response.is_pointer_button_down_on() { 50 } else if response.hovered() { 34 } else { 22 };
        painter.rect_filled(at, 5.0, wash(fill));
        painter.galley(pos2(at.left() + 8.0, at.center().y - middle(&words)), words, Color32::WHITE);
        paint_symbol(self.ui, "chevron.up.chevron.down", 9.0, SYMBOL_SEMIBOLD, pos2(at.right() - 10.0, at.center().y), label_color());
        if response.clicked() {
            let mut rows = Vec::new();
            for (i, (heading, cases)) in choices.iter().enumerate() {
                if i > 0 {
                    rows.push((String::new(), String::new(), false));
                }
                if let Some(heading) = heading {
                    rows.push(("-".into(), heading.clone(), false));
                }
                rows.extend(cases.iter().map(|(raw, title)| (format!("set:{key}:{raw}"), title.clone(), raw == chosen)));
            }
            *self.popup = Some(Popup { rows, at: (at.left().into(), (at.bottom() + 4.0).into()) });
        }
    }

    /// A slider over `range` by `step` (0 for none), `min` and `max` beside it (words, or a
    /// symbol named `sf:<name>`). The new value while it is dragged.
    #[allow(clippy::too_many_arguments)]
    pub fn slider(&mut self, title: &str, id: &str, value: f64, range: (f64, f64), step: f64, min: &str, max: &str, enabled: bool) -> Option<f64> {
        let width = (self.ui.available_width() * 0.55).max(200.0);
        let (_, at) = self.row(title, None, vec2(width, 22.0), enabled);
        let opacity = if enabled { 1.0 } else { 0.4 };
        let label = |rows: &mut Self, s: &str, right: bool| -> f32 {
            if let Some(name) = s.strip_prefix("sf:") {
                let x = if right { at.right() - 8.0 } else { at.left() + 8.0 };
                paint_symbol(rows.ui, name, BODY, crate::mac::ui::SYMBOL_REGULAR, pos2(x, at.center().y), label_color().gamma_multiply(opacity))
                    .map_or(16.0, |s| s.x.max(16.0))
            } else {
                let text = ui::text(rows.ui, s, SUBHEADLINE, 400.0, label_color().gamma_multiply(opacity), f32::INFINITY);
                let w = text.size().x;
                let x = if right { at.right() - w } else { at.left() };
                rows.ui.painter().galley(pos2(x, at.center().y - text.size().y / 2.0), text, Color32::WHITE);
                w
            }
        };
        let left = label(self, min, false) + 8.0;
        let right = label(self, max, true) + 8.0;
        let track = Rect::from_min_max(pos2(at.left() + left, at.center().y - 2.0), pos2(at.right() - right, at.center().y + 2.0));
        let hit = Rect::from_min_max(pos2(track.left() - 10.0, at.top()), pos2(track.right() + 10.0, at.bottom()));
        let response = self.ui.interact(hit, egui::Id::unique(("slider", id)), if enabled { Sense::click_and_drag() } else { Sense::hover() });
        let mut new = None;
        if let Some(p) = response.interact_pointer_pos().filter(|_| response.dragged() || response.clicked()) {
            let t = ((p.x - track.left()) / track.width()).clamp(0.0, 1.0) as f64;
            let mut v = range.0 + t * (range.1 - range.0);
            if step > 0.0 {
                v = (v / step).round() * step;
            }
            if (v - value).abs() > 1e-6 {
                new = Some(v);
            }
        }
        let shown = new.unwrap_or(value);
        let t = ((shown - range.0) / (range.1 - range.0)).clamp(0.0, 1.0) as f32;
        let x = track.left() + track.width() * t;
        let painter = self.ui.painter();
        painter.rect_filled(track, 2.0, wash(40).gamma_multiply(opacity));
        painter.rect_filled(Rect::from_min_max(track.min, pos2(x, track.bottom())), 2.0, ui::ACCENT.gamma_multiply(opacity));
        painter.circle_filled(pos2(x, track.center().y + 0.5), 10.0, Color32::from_black_alpha(60));
        painter.circle_filled(pos2(x, track.center().y), 9.5, Color32::from_gray(236).gamma_multiply(opacity));
        new
    }

    /// `title` and `note` with push buttons on the right (`(title, enabled)`): the one clicked.
    pub fn actions(&mut self, title: &str, note: Option<&str>, buttons: &[(&str, bool)]) -> Option<usize> {
        let widths: Vec<f32> = buttons.iter().map(|(t, _)| self.push_width(t)).collect();
        let width = widths.iter().sum::<f32>() + 8.0 * (buttons.len().saturating_sub(1)) as f32;
        let (_, at) = self.row(title, note, vec2(width, PUSH), true);
        let mut x = at.left();
        let mut clicked = None;
        for (i, ((title, enabled), width)) in buttons.iter().zip(widths).enumerate() {
            if self.push(pos2(x, at.top()), title, *enabled) {
                clicked = Some(i);
            }
            x += width + 8.0;
        }
        clicked
    }

    fn push_width(&self, title: &str) -> f32 {
        ui::text(self.ui, title, BODY, 400.0, label_color(), f32::INFINITY).size().x + 20.0
    }

    /// The form's push button, its top left at `at`; greyed and still when not `enabled`. True
    /// when clicked.
    fn push(&mut self, at: egui::Pos2, title: &str, enabled: bool) -> bool {
        let opacity = if enabled { 1.0 } else { 0.4 };
        let words = ui::text(self.ui, title, BODY, 400.0, label_color().gamma_multiply(opacity), f32::INFINITY);
        let rect = Rect::from_min_size(at, vec2(words.size().x + 20.0, PUSH));
        // By its row too: a list has the same button on every one (Play, a console each).
        let id = egui::Id::unique(("push", title, self.count));
        let response = self.ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });
        let fill = if response.is_pointer_button_down_on() { 60 } else { 36 };
        self.ui.painter().rect_filled(rect, 5.0, wash(fill).gamma_multiply(opacity));
        self.ui.painter().galley(pos2(rect.left() + 10.0, rect.center().y - middle(&words)), words, Color32::WHITE);
        response.clicked()
    }

    /// The line between the row at `rect` and the one before it, if there is one.
    fn part(&mut self, rect: Rect) {
        if self.count > 0 {
            self.ui.painter().hline(rect.left() + PAD_X..=rect.right() - PAD_X, rect.top(), Stroke::new(0.5, wash(RULE)));
        }
        self.count += 1;
    }

    /// `ControllerStatus`: a symbol before the pad's name and a line about it, and on the right
    /// either a push button (true when clicked) or the charge, a battery symbol in its tint.
    pub fn status(&mut self, symbol: &str, dim: bool, title: &str, note: &str, button: Option<&str>, charge: Option<(String, &str, Color32)>) -> bool {
        let lead = 44.0;
        let charge_words = charge.as_ref().map(|(p, _, _)| ui::text(self.ui, p, BODY, 400.0, secondary(), f32::INFINITY));
        let control = match (button, &charge_words) {
            (Some(b), _) => vec2(self.push_width(b), PUSH),
            (None, Some(c)) => vec2(c.size().x + 5.0 + 28.0, 22.0),
            _ => vec2(0.0, 22.0),
        };
        let (row, at) = self.row_in(title, Some(note), control, true, usize::MAX, lead);
        let tint = if dim { secondary() } else { label_color() };
        paint_symbol(self.ui, symbol, 22.0, crate::mac::ui::SYMBOL_REGULAR, pos2(row.left() + PAD_X + 16.0, row.center().y), tint);
        if let Some(button) = button {
            return self.push(at.min, button, true);
        }
        if let (Some((_, battery, color)), Some(words)) = (charge, charge_words) {
            self.ui.painter().galley(pos2(at.left(), at.center().y - middle(&words)), words.clone(), Color32::WHITE);
            paint_symbol(self.ui, battery, BODY, crate::mac::ui::SYMBOL_REGULAR, pos2(at.right() - 14.0, at.center().y), color);
        }
        false
    }

    /// A small picture (its texture and size) before `title` and `note`, and a push button on the
    /// right. True when it is clicked.
    pub fn picture(&mut self, picture: Option<(egui::TextureId, egui::Vec2)>, title: &str, note: &str, button: &str) -> bool {
        let room = vec2(60.0, 36.0);
        let control = vec2(self.push_width(button), PUSH);
        let (row, at) = self.row_in(title, Some(note), control, true, usize::MAX, room.x + 12.0);
        if let Some((texture, size)) = picture {
            let size = size * (room.x / size.x).min(room.y / size.y);
            let at = Rect::from_center_size(pos2(row.left() + PAD_X + room.x / 2.0, row.center().y), size);
            let shape = egui::epaint::RectShape::filled(at, 4.0, Color32::WHITE).with_texture(texture, crate::overlay::parts::WHOLE);
            self.ui.painter().add(shape);
        }
        self.push(at.min, button, true)
    }

    /// A push button at the row's start. True when clicked.
    pub fn button(&mut self, title: &str) -> bool {
        self.button_if(title, true)
    }

    /// [`Self::button`], greyed and still when not `enabled`.
    pub fn button_if(&mut self, title: &str, enabled: bool) -> bool {
        let width = self.ui.available_width();
        let (rect, _) = self.ui.allocate_exact_size(vec2(width, PUSH + 2.0 * PAD_Y), Sense::hover());
        self.part(rect);
        self.push(rect.min + vec2(PAD_X, PAD_Y), title, enabled)
    }

    /// Words alone, the row's full width, in `color`.
    pub fn words(&mut self, text: &str, color: Color32) {
        let width = self.ui.available_width();
        let words = ui::text(self.ui, text, BODY, 400.0, color, width - 2.0 * PAD_X);
        let (rect, _) = self.ui.allocate_exact_size(vec2(width, words.size().y + 2.0 * PAD_Y), Sense::hover());
        self.part(rect);
        self.ui.painter().galley(pos2(rect.left() + PAD_X, rect.top() + PAD_Y), words, Color32::WHITE);
    }

    /// `DisclosureGroup`: `title` (three lines at most) with a chevron that opens `body` under
    /// it, set in small monospaced type. True when its title was clicked.
    pub fn disclosure(&mut self, id: usize, title: &str, open: bool, body: &str) -> bool {
        let (row, at) = self.row_in(title, None, vec2(12.0, 12.0), true, 3, 0.0);
        let response = self.ui.interact(row, egui::Id::unique(("disclosure", id)), Sense::click());
        let chevron = if open { "chevron.down" } else { "chevron.right" };
        paint_symbol(self.ui, chevron, SUBHEADLINE, SYMBOL_SEMIBOLD, at.center(), secondary());
        if open {
            let width = self.ui.available_width() - 2.0 * PAD_X;
            let mut job = egui::text::LayoutJob::default();
            job.wrap.max_width = width;
            job.append(body, 0.0, egui::TextFormat::simple(egui::FontId::monospace(10.0), label_color()));
            let text = self.ui.ctx().fonts_mut(|f| f.layout_job(job));
            let (rect, _) = self.ui.allocate_exact_size(vec2(width + 2.0 * PAD_X, text.size().y + PAD_Y), Sense::hover());
            self.ui.painter().galley(pos2(rect.left() + PAD_X, rect.top()), text, Color32::WHITE);
        }
        response.clicked()
    }
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgba_premultiplied(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()), m(a.a(), b.a()))
}
