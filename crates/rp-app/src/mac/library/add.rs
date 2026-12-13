//! Add PlayStation (`AddConsoleSheet`, `FormSheet`): a sheet over the library that takes an IP
//! address and asks that address whether a console is there.
//!
//! ponytail: once added, setup (`PairingSheet`) doesn't open after it; it isn't carried over.

use egui::{Color32, Rect, Sense, pos2, vec2};

use super::Library;
use crate::mac::ui::{self, BODY, BOLD, CALLOUT, SECONDARY};
use crate::tr::{tr, trf};

#[derive(Default)]
pub(super) struct Add {
    address: String,
    searching: bool,
    error: Option<String>,
    /// When it opened, and when it began to close (egui's clock): it eases in and out.
    opened: Option<f64>,
    closing: Option<f64>,
    /// The console answered: the sheet goes.
    found: bool,
}

/// How long the sheet takes to come in, and to go.
const IN: f64 = 0.24;
const OUT: f64 = 0.16;

impl Add {
    /// Closes with its fade; [`draw`] lets it go once faded.
    pub(super) fn close(&mut self, now: f64) {
        self.closing.get_or_insert(now);
    }
}

const WIDTH: f32 = 440.0;
const INSET: f32 = 28.0;
/// The address's size in the field.
const FIELD_TEXT: f32 = 17.0;

fn parts(address: &str) -> Vec<&str> {
    address.trim().split('.').collect()
}

fn valid(address: &str) -> bool {
    let p = parts(address);
    p.len() == 4 && p.iter().all(|s| s.parse::<u8>().is_ok())
}

/// Still on its way to an address: no part over 255, no more than four parts.
fn can_become_valid(address: &str) -> bool {
    let p = parts(address);
    p.len() <= 4 && p.iter().all(|s| s.is_empty() || s.parse::<u8>().is_ok())
}

/// Digits and dots only, as typed; some keyboards type a comma for the dot.
fn cleaned(typed: &str) -> String {
    typed.replace(',', ".").chars().filter(|c| c.is_ascii_digit() || *c == '.').take(15).collect()
}

/// The sheet over `rect`, while one is open. What it asks for runs after the frame.
pub(super) fn draw(ui: &mut egui::Ui, rect: Rect, l: &mut Library) {
    let Some(add) = &mut l.adding else { return };
    // In: it fades in and drops a little into place, easing out as a sheet does. Out: it fades
    // and rises, quicker.
    let now = ui.input(|i| i.time);
    if add.found {
        add.close(now);
    }
    let opened = *add.opened.get_or_insert(now);
    let shown = match add.closing {
        Some(at) if now - at >= OUT => {
            l.adding = None;
            return;
        }
        Some(at) => 1.0 - ((now - at) / OUT) as f32,
        None => (((now - opened) / IN) as f32).min(1.0),
    };
    let eased = 1.0 - (1.0 - shown).powi(3);
    if shown < 1.0 || add.closing.is_some() {
        ui.ctx().request_repaint();
    }
    let closing = add.closing.is_some();
    ui.set_opacity(eased);
    let painter = ui.painter().clone();
    // The window behind dims and takes no clicks.
    painter.rect_filled(rect, 0.0, Color32::from_black_alpha(90));
    ui.interact(rect, egui::Id::unique("add.behind"), Sense::click_and_drag());

    let inner = WIDTH - 2.0 * INSET;
    let title = ui::text(ui, &tr("Add PlayStation"), 17.0, BOLD, Color32::WHITE, inner);
    let how = tr("Type its IP address. On the PlayStation, it’s under Settings ›\u{00A0}Network ›\u{00A0}Connection Status.");
    let how = ui::text(ui, &how, BODY, 400.0, SECONDARY, inner);
    let message = if let Some(e) = &add.error {
        Some((e.clone(), Color32::from_rgb(255, 69, 58)))
    } else if add.searching {
        Some((tr("Looking for it…"), SECONDARY))
    } else if !can_become_valid(&add.address) {
        Some((tr("Each number goes up to 255, as in 192.168.1.30."), SECONDARY))
    } else {
        None
    };
    let message = message.map(|(m, c)| ui::text(ui, &m, CALLOUT, 400.0, c, inner));
    let field_h = 36.0;
    let line = ui::text(ui, " ", CALLOUT, 400.0, SECONDARY, inner).size().y;
    let height = INSET + title.size().y + 6.0 + how.size().y + 20.0 + field_h + 8.0 + message.as_ref().map_or(line, |m| m.size().y) + 14.0 + 40.0 + INSET;
    // Hangs from under the toolbar, as a sheet does.
    let drop = -14.0 * (1.0 - eased);
    let card = Rect::from_min_size(pos2(rect.center().x - WIDTH / 2.0, rect.top() + 52.0 + drop), vec2(WIDTH, height));
    // A window's soft shadow, so it floats over the page.
    painter.add(egui::epaint::Shadow { offset: [0, 10], blur: 36, spread: 0, color: Color32::from_black_alpha(140) }.as_shape(card, 12.0));
    painter.rect_filled(card.expand(1.0), 13.0, Color32::from_white_alpha(28));
    painter.rect_filled(card, 12.0, Color32::from_rgb(40, 40, 42));

    let x = card.left() + INSET;
    let mut y = card.top() + INSET;
    painter.galley(pos2(x, y), title.clone(), Color32::WHITE);
    y += title.size().y + 6.0;
    painter.galley(pos2(x, y), how.clone(), Color32::WHITE);
    y += how.size().y + 20.0;

    // A macOS text field: dark well, hairline edge, the accent ring while typing.
    let field = Rect::from_min_size(pos2(x, y), vec2(inner, field_h));
    let typing = !add.searching && !closing;
    if typing {
        painter.rect_stroke(field.expand(1.0), 8.0, egui::Stroke::new(2.5, ui::ACCENT.gamma_multiply(0.45)), egui::StrokeKind::Outside);
    }
    painter.rect_filled(field, 7.0, Color32::from_black_alpha(70));
    painter.rect_stroke(field, 7.0, egui::Stroke::new(1.0, Color32::from_white_alpha(30)), egui::StrokeKind::Inside);
    let mut typed = add.address.clone();
    let edit = egui::TextEdit::singleline(&mut typed)
        .font(egui::FontId::monospace(FIELD_TEXT))
        .hint_text(egui::RichText::new("192.168.1.30").monospace().size(FIELD_TEXT).color(Color32::from_white_alpha(70)))
        .align(egui::Align2::CENTER_CENTER)
        .frame(egui::Frame::NONE)
        .text_color(Color32::WHITE)
        .desired_width(inner - 24.0)
        .interactive(!add.searching);
    let text_rect = Rect::from_center_size(field.center(), vec2(inner - 24.0, FIELD_TEXT * 1.3));
    let response = ui.put(text_rect, edit);
    if !response.has_focus() && !add.searching && !closing {
        response.request_focus();
    }
    if response.changed() {
        add.address = cleaned(&typed);
        add.error = None;
    }
    y += field_h + 8.0;
    if let Some(m) = message {
        let h = m.size().y;
        painter.galley(pos2(x, y), m, Color32::WHITE);
        y += h;
    } else {
        y += line;
    }
    y += 14.0;

    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    let can_add = valid(&add.address) && !add.searching;
    // The same capsules as the game window's screens, one width.
    let (add_title, cancel_title) = (tr("Add"), tr("Cancel"));
    let size = ui::button_size(ui, &[&add_title, &cancel_title]);
    // Side by side, centred under the field.
    let cancel_rect = Rect::from_min_size(pos2(card.center().x - 6.0 - size.x, y), size);
    let add_rect = Rect::from_min_size(pos2(card.center().x + 6.0, y), size);
    let opacity = |on: bool| if on { 1.0 } else { 0.45 };
    let cancel = ui::capsule(ui, cancel_rect, &cancel_title, false, opacity(!add.searching), !add.searching) || (escape && !add.searching);
    let submit = ui::capsule(ui, add_rect, if add.searching { "" } else { &add_title }, true, opacity(can_add || add.searching), can_add)
        || (enter && can_add);
    if add.searching {
        crate::overlay::switching::spinner(&painter, add_rect.center(), ui.input(|i| i.time), 0.35);
        ui.ctx().request_repaint();
    }
    if closing {
        // Fading out: it takes nothing more.
    } else if cancel {
        add.close(now);
    } else if submit {
        add.searching = true;
        add.error = None;
        super::act(super::Act::Probe(add.address.trim().to_owned()));
    }
}

/// What the address answered: the console, or the line to show.
pub(super) fn answered(l: &mut Library, address: &str, found: Option<super::Console>) {
    let Some(add) = &mut l.adding else { return };
    let Some(found) = found else {
        add.searching = false;
        add.error = Some(trf("No console answered at %@. Check the number and try again.", &[&address]));
        return;
    };
    l.consoles = super::consoles::merge(std::slice::from_ref(&found),&l.consoles, &[], &[]);
    let added = l.consoles.iter().find(|c| c.id == found.id || c.address == found.address).map(|c| c.id.clone());
    l.selection = added.or(l.selection.take());
    if let Some(add) = &mut l.adding {
        // Fades out from the next frame, which has the clock.
        add.found = true;
    }
    l.save();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_four_numbers_up_to_255() {
        assert!(valid("192.168.1.30"));
        assert!(!valid("192.168.1"));
        assert!(!valid("192.168.1.256"));
        assert!(can_become_valid("192.168."));
        assert!(!can_become_valid("300."));
        assert!(!can_become_valid("1.2.3.4.5"));
        assert_eq!(cleaned("192,168.a1.30 "), "192.168.1.30");
    }
}
