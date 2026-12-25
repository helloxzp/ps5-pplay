//! The library page, drawn with egui: LibraryView's sidebar (`Sidebar`, `ConsoleRow`), the
//! selected console's page (`ConsoleDetail`: `Hero`, `ConnectionSection`, `ControllerSection`)
//! and, with no console yet, `FindingView`.
//!
//! ponytail: no sliding in or rising transitions, no symbol bounces, no pad focus ring; no
//! scroll (the page fits the window's 600 minimum).

use std::sync::Arc;

use egui::{Color32, Galley, Pos2, Rect, Sense, pos2, vec2};

use super::consoles::{Console, State};
use super::{Act, Library, act};
use crate::mac::data::backdrop::Backdrop;
use crate::mac::settings;
use crate::mac::components::motion::{self, bouncing_symbol, rise};
use crate::mac::ui::{
    self, ACCENT, BODY, BOLD, CALLOUT, HERO_TITLE, MEDIUM, Message, Palette, SEMIBOLD, SUBHEADLINE, SYMBOL_REGULAR,
    SYMBOL_SEMIBOLD, TITLE3, paint_symbol,
};
use crate::overlay::paint;
use crate::overlay::parts::{middle, tooltip};
use crate::overlay::popover::Edge;
use crate::overlay::theme::{RED, ink, light, on_ink, secondary, wash};
use crate::tr::{system, tr, trf};

/// The unified toolbar's height: the page's words start under it.
const TOOLBAR: f32 = 52.0;
const SIDEBAR: f32 = 236.0;
/// Add PlayStation…'s height.
const ADD: f32 = 36.0;
const GUTTER: f32 = 40.0;
/// `Layout.connectionHeight`: under the hero, so the Connection figures sit on the fold.
const CONNECTION_HEIGHT: f32 = 120.0;

pub(super) fn draw(ui: &mut egui::Ui, l: &mut Library) {
    let rect = ui.max_rect();
    // One console or none doesn't need a list; it opens when a second one turns up. Toggled by
    // hand, it is the person's from then on.
    let shown = l.sidebar.unwrap_or(l.consoles.len() > 1);
    let open = egui::emath::easing::cubic_in_out(ui.ctx().animate_bool_with_time(egui::Id::unique("sidebar"), shown, 0.3));
    let width = SIDEBAR * open;
    let detail = Rect::from_min_max(pos2(rect.left() + width, rect.top()), rect.max);
    match l.selected().cloned() {
        Some(console) => page(ui, detail, l, &console),
        None => finding(ui, detail, l),
    }
    let side = (width > 0.5).then(|| Rect::from_min_max(pos2(rect.left() + width - SIDEBAR, rect.top()), pos2(rect.left() + width, rect.bottom())));
    l.window.frost(side.filter(|_| blended()));
    if let Some(side) = side {
        list(ui, side, l);
    }
    // Beside the window's buttons while the sidebar is closed; at the sidebar's far edge open.
    let x = 92.0 + (SIDEBAR - 28.0 - 92.0) * open;
    if tool(ui, egui::Id::unique("toggle sidebar"), Some("sidebar.left"), pos2(rect.left() + x, rect.top() + TOOLBAR / 2.0), false).clicked() {
        l.sidebar = Some(!shown);
    }
    // Each console has its own.
    if let Some(id) = l.selected().map(|c| c.id.clone()) {
        let at = pos2(rect.right() - 32.0, rect.top() + TOOLBAR / 2.0);
        let response = tool(ui, super::backdrop_button(), None, at, menu_from(l, super::backdrop_button()));
        if !menu_from(l, response.id) {
            tooltip(ui.ctx(), &response, &system("Change This Console's Background", "更换这台主机的背景"), rect.size());
            if response.clicked() {
                act(Act::Menu(id, response.id));
            }
        }
    }
    super::add::draw(ui, rect, l);
    super::setup::draw(ui, rect, l);
    super::edit::draw(ui, rect, l);
    super::crop::draw(ui, rect, l);
    menu(ui, rect, l);
}

/// The console's menu, as the stream bar's pop-up: its arrow at what opened it, the row under
/// the pointer lit; a row chosen, a press outside or Escape closes it.
fn menu(ui: &mut egui::Ui, rect: Rect, l: &mut Library) {
    let Some((id, at)) = l.menu.clone().or_else(|| l.leaving.as_ref().map(|(m, _)| m.clone())) else { return };
    let menu_id = egui::Id::unique("console.menu");
    if l.menu.is_none()
        && let Some((_, since)) = &mut l.leaving
    {
        let now = ui.input(|i| i.time);
        let since = *since.get_or_insert(now);
        // Under a sheet it opened it waits for the card to cover it: both half there, the page
        // showed through.
        let wait = if l.sheet_open() { 0.08 } else { 0.0 };
        let gone = motion::fade(now - since - wait, 0.12);
        if gone >= 1.0 {
            l.leaving = None;
            return;
        }
        ui.ctx().request_repaint();
        ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, menu_id)).add(paint::group(1.0 - gone));
    }
    // Where that control is now: the layout moves it (a console coming online renames Play). Gone
    // from the window, its menu goes too.
    let Some(anchor) = ui.ctx().read_response(at).map(|r| r.rect) else {
        (l.menu, l.leaving) = (None, None);
        return;
    };
    let sections = super::menu_sections(l, &id, at);
    // Its SF Symbols at the bar's size, made once and kept by `ui::symbol`.
    let icons: std::collections::HashMap<String, (egui::TextureId, egui::Vec2)> = sections
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|s| s["items"].as_array().into_iter().flatten())
        // Its submenus' too, one level down.
        .flat_map(|row| std::iter::once(row).chain(row["submenu"].as_array().into_iter().flatten().flat_map(|s| s["items"].as_array().into_iter().flatten())))
        .filter_map(|row| row["icon"].as_str())
        .filter_map(|name| Some((name.to_owned(), ui::symbol(ui.ctx(), name, BODY, SYMBOL_REGULAR)?)))
        .collect();
    // Under a button in the toolbar, at the window's right edge; else beside what opened it.
    let edge = if at == super::backdrop_button() { Edge::Below } else { Edge::Right };
    let (chosen, dismissed) = crate::overlay::pop_menu(ui.ctx(), menu_id, anchor, &sections, rect.size(), edge, &icons);
    if l.menu.is_none() {
        return;
    }
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    // A press on what opened it closes it too, as the Mac's menus do: the card, or the More
    // button (which then opens none: `menu_from`). The stream bar's buttons, which toggle
    // their menus themselves, are what `pop_menu` leaves the anchor to.
    let on_anchor = ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| anchor.contains(p)));
    if chosen.is_some() || dismissed || escape || on_anchor {
        ui.ctx().request_repaint();
        ui.ctx().data_mut(|d| d.remove::<Vec<usize>>(menu_id.with("open")));
        // A row chosen: `act` closes it, in the frame that shows what was chosen.
        if chosen.is_none() {
            l.close_menu();
        }
    }
    if let Some(pick) = chosen {
        super::menu_chosen(id, &pick);
    }
}

/// The console's menu is up, opened from the control `id`: a click on it closes the menu
/// (`menu`) and opens it again no more.
fn menu_from(l: &Library, id: egui::Id) -> bool {
    l.menu.as_ref().is_some_and(|(_, at)| *at == id)
}

/// A button in the toolbar, as the split view's sidebar one, with `symbol` or else the swatches; lit while what it opened is `open`.
fn tool(ui: &mut egui::Ui, id: egui::Id, symbol: Option<&str>, centre: Pos2, open: bool) -> egui::Response {
    let rect = Rect::from_center_size(centre, vec2(30.0, 30.0));
    let response = ui.interact(rect, id, Sense::click());
    if response.hovered() || open {
        let alpha = if response.is_pointer_button_down_on() { 40 } else { 22 };
        ui.painter().circle_filled(centre, rect.width() / 2.0, wash(alpha));
    }
    let tint = ink().gamma_multiply(0.86);
    match symbol {
        Some(symbol) => _ = paint_symbol(ui, symbol, TITLE3, SYMBOL_REGULAR, centre, tint),
        None => ui::swatches(ui.painter(), centre, 17.0, tint),
    }
    response
}

/// Settings › Blend the Sidebar with the Background.
fn blended() -> bool {
    settings::bool(settings::SIDEBAR_BLEND, false)
}

/// The window's `Gloss` under `rect`, or the flat one if it couldn't be made.
fn backdrop(ui: &egui::Ui, l: &Library, page: Rect, palette: Palette, key: &str, quiet: bool) {
    match l.window.backdrop() {
        // From the page's left edge, as wide as the window (its far side past the window's): the
        // sidebar sliding only moves the backdrop's view, never resizes (and redraws) it, and
        // the desktop shows through the sidebar beside it (the window's `NSVisualEffectView`).
        // Blended, it is under the sidebar too, and stays put as that slides over it.
        Some(gloss) => {
            let from = if blended() { pos2(0.0, page.top()) } else { page.min };
            let still = l.menu.is_some() || l.sheet_open();
            gloss.show(Rect::from_min_size(from, ui.ctx().content_rect().size()), palette, key, &Backdrop::load(key), quiet, still);
        }
        None => ui::backdrop(ui.painter(), page, palette, quiet),
    }
}

// MARK: Sidebar

fn list(ui: &mut egui::Ui, rect: Rect, l: &Library) {
    let painter = ui.painter().clone();
    // The sidebar's grey, partly see-through: the desktop behind the window shows through it,
    // blurred (the window's sidebar material). With no backdrop view there is none: solid.
    let alpha = if l.window.backdrop().is_some() { 170 } else { 255 };
    // Blended, the frost over the backdrop is ground enough.
    if !(blended() && l.window.backdrop().is_some()) {
        let (r, g, b) = if light() { (242, 242, 245) } else { (38, 38, 40) };
        painter.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(r, g, b, alpha));
    }
    let header = ui::text(ui, &tr("PlayStations"), SUBHEADLINE, BOLD, secondary(), f32::INFINITY);
    let mut y = rect.top() + TOOLBAR + 4.0;
    painter.galley(pos2(rect.left() + 18.0, y), header.clone(), Color32::WHITE);
    y += header.size().y + 6.0;
    for console in &l.consoles {
        let selected = l.selection.as_deref() == Some(console.id.as_str());
        // White on the selected row's accent, in either appearance.
        let (words, dim) = if selected { (Color32::WHITE, Color32::from_white_alpha(170)) } else { (ink(), secondary()) };
        let name = ui::text(ui, &console.name, BODY, 400.0, words, rect.width() - 64.0);
        let status = ui::text(ui, &l.status_line(console), SUBHEADLINE, 400.0, dim, rect.width() - 64.0);
        let height = name.size().y + 1.0 + status.size().y + 12.0;
        let row = Rect::from_min_size(pos2(rect.left() + 10.0, y), vec2(rect.width() - 20.0, height));
        let response = ui.interact(row, egui::Id::unique(("console", &console.id)), Sense::click());
        if selected {
            painter.rect_filled(row, 6.0, ACCENT);
        }
        let tint = if selected {
            Color32::WHITE
        } else {
            match console.state {
                State::Resting => Palette::REST.light,
                State::Unreachable => secondary(),
                State::Ready => ink(),
            }
        };
        paint_symbol(ui, console.state_symbol(), BODY, SYMBOL_REGULAR, pos2(row.left() + 16.0, row.center().y), tint);
        let left = row.left() + 36.0;
        painter.galley(pos2(left, row.top() + 6.0), name.clone(), Color32::WHITE);
        painter.galley(pos2(left, row.top() + 7.0 + name.size().y), status, dim);
        if response.double_clicked() {
            act(Act::Play(console.id.clone()));
        } else if response.clicked() || response.secondary_clicked() {
            act(Act::Select(console.id.clone()));
        }
        if response.secondary_clicked() && !menu_from(l, response.id) {
            // Beside the card, its arrow at the card's middle, wherever the click was.
            act(Act::Menu(console.id.clone(), response.id));
        }
        y += height + 2.0;
    }
    // Add PlayStation…, pinned to the sidebar's foot: a button as wide as the rows, its symbol
    // and words in their columns.
    let add = Rect::from_min_max(pos2(rect.left() + 10.0, rect.bottom() - 10.0 - ADD), pos2(rect.right() - 10.0, rect.bottom() - 10.0));
    let response = ui.interact(add, egui::Id::unique("add-console"), Sense::click());
    let fill = if response.is_pointer_button_down_on() { 60 } else if response.hovered() { 38 } else { 24 };
    painter.rect_filled(add, 8.0, wash(fill));
    let words = ui::text(ui, &tr("Add PlayStation…"), BODY, MEDIUM, ink(), add.width() - 44.0);
    paint_symbol(ui, "plus", BODY, SYMBOL_SEMIBOLD, pos2(add.left() + 16.0, add.center().y), ink());
    painter.galley(pos2(add.left() + 36.0, add.center().y - middle(&words)), words, ink());
    if response.clicked() {
        act(Act::Add);
    }
}

// MARK: Page

fn page(ui: &mut egui::Ui, rect: Rect, l: &Library, c: &Console) {
    // `Console.palette`. ponytail: no game's own tone while it plays.
    let palette = match c.state {
        State::Ready => Palette::STANDBY,
        State::Resting => Palette::REST,
        State::Unreachable => Palette::OFFLINE,
    };
    backdrop(ui, l, rect, palette, &c.id, false);
    let left = rect.left() + GUTTER;
    let width = rect.width() - 2.0 * GUTTER;
    let foot = rect.top() + (rect.height() - CONNECTION_HEIGHT).max(360.0) - 28.0;
    // Another console's page rises into place (`Motion.swap`); the backdrop stays put.
    let opacity = ui.opacity();
    let (dy, alpha) = rise(ui, "hero", &c.id, 0.0, 0.25);
    ui.multiply_opacity(alpha);
    let painter = ui.painter().clone();
    let hero_bottom = foot + dy;

    // The hero, from its foot up.
    let hint = hint(c);
    let hint = ui::text(ui, &hint, CALLOUT, 400.0, secondary(), width.min(420.0));
    let mut y = hero_bottom - hint.size().y;
    painter.galley(pos2(left, y), hint, Color32::WHITE);
    y -= 12.0 + 44.0;
    let buttons_top = y;
    y -= 24.0;
    // The name; a click on it lists the consoles to switch to.
    let name = ui::line(ui, &c.name, HERO_TITLE, BOLD, ink(), width);
    y -= name.size().y;
    let over = Rect::from_min_size(pos2(left, y), name.size()).expand2(vec2(10.0, 0.0));
    let response = ui.interact(over, super::switcher(), Sense::click());
    let lit = ui.ctx().animate_bool_with_time(response.id.with("lit"), response.hovered() || menu_from(l, response.id), 0.12);
    let fill = wash(if response.is_pointer_button_down_on() { 40 } else { 22 }).gamma_multiply(lit);
    painter.rect_filled(over, 12.0, fill);
    painter.galley(pos2(left, y), name, Color32::WHITE);
    if !menu_from(l, response.id) {
        tooltip(ui.ctx(), &response, &system("Switch PlayStation", "切换主机"), ui.ctx().content_rect().size());
        if response.clicked() {
            act(Act::Menu(c.id.clone(), response.id));
        }
    }

    // Play, and "…".
    // How the console is, the button says too: its words give way as that changes, and its width
    // goes along. A line of their own came and went, and moved the name with it.
    let says = primary(l, c);
    let lay_out = |ui: &egui::Ui, says: &(&str, String)| ui::line(ui, &says.1, TITLE3, SEMIBOLD, on_ink(), 260.0);
    let inner = |words: &Galley| 20.0 + 6.0 + words.size().x;
    let wide = (inner(&lay_out(ui, &says)) + 28.0).max(132.0) + 20.0;
    let wide = ui.ctx().animate_value_with_time(egui::Id::unique(("play wide", &c.id)), wide, 0.2);
    let play = Rect::from_min_size(pos2(left, buttons_top), vec2(wide, 44.0));
    let response = ui.interact(play, egui::Id::unique("play"), Sense::click());
    let fill = if response.is_pointer_button_down_on() { ink().gamma_multiply(0.8) } else { ink() };
    let shown = ui::pressed(ui, &response, play, ink(), 1.0);
    painter.rect_filled(shown, shown.height() / 2.0, fill);
    let pressed = response.clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter));
    let (before, done) = motion::change(ui.ctx(), egui::Id::unique(("play says", &c.id)), &says);
    give_way(ui, before.as_ref(), Some(&says), done, |ui, says, dy| {
        let words = lay_out(ui, says);
        let (start, y) = (shown.center().x - inner(&words) / 2.0, shown.center().y + dy);
        if says.0.is_empty() {
            crate::overlay::parts::spinner(ui.painter(), pos2(start + 10.0, y), ui.input(|i| i.time), 0.5, on_ink());
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(80));
        } else {
            bouncing_symbol(ui, "play", says.0, pos2(start + 10.0, y), on_ink(), pressed);
        }
        ui.painter().galley(pos2(start + 26.0, y - middle(&words)), words, on_ink());
    });
    if pressed {
        act(Act::Play(c.id.clone()));
    }
    let more = Rect::from_min_size(pos2(play.right() + 12.0, buttons_top), vec2(44.0, 44.0));
    let response = ui.interact(more, egui::Id::unique("more"), Sense::click());
    let fill = if response.is_pointer_button_down_on() { wash(77) } else { wash(36) };
    let shown = ui::pressed(ui, &response, more, ink(), 1.0);
    painter.circle_filled(more.center(), shown.height() / 2.0, fill);
    bouncing_symbol(ui, "more", "ellipsis", more.center(), ink(), response.clicked());
    if response.clicked() && !menu_from(l, response.id) {
        act(Act::Menu(c.id.clone(), response.id));
    }

    // Connection and Controller: two cards side by side, of one size, narrower with the window.
    ui.set_opacity(opacity);
    if !c.paired {
        return;
    }
    // A beat after the hero.
    let (dy, alpha) = rise(ui, "sections", &c.id, 0.08, 0.25);
    ui.multiply_opacity(alpha);
    let top = foot + 28.0 + 8.0 + dy;
    let now = ui.input(|i| i.time);
    if l.testing.is_some() || !l.scanned {
        // The glyph's bars step while it measures.
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
    }
    let width = ((width - CARD_GAP) / 2.0).min(CARD);
    let mut x = left;
    // One height whatever they say, so nothing moves as a check ends or a game does.
    let row = ui::line(ui, "0", BODY, SEMIBOLD, ink(), f32::INFINITY).size().y;
    let height = 2.0 * (CARD_PAD + row) + 2.0;
    for (key, s) in [(c.id.as_str(), connection(l, c, now)), ("controller", controller())] {
        section(ui, Rect::from_min_size(pos2(x, top), vec2(width, height)), key, &s);
        x += width + CARD_GAP;
    }
    ui.set_opacity(opacity);
}

/// Each card's width at most. Between the page's two cards, inside them, and from a card's edge to its words.
const CARD: f32 = 290.0;
const CARD_GAP: f32 = 14.0;
const CARD_PAD: f32 = 14.0;
const CARD_WORDS: f32 = CARD_PAD + 38.0;

/// A part of a card's line: a symbol and its tint, if any, and words.
type Part = (Option<(&'static str, Color32)>, String);

/// A section: its symbol (`wifi@0.66` fills two bars of three), its headline and one line of
/// parts (each with a symbol of its own and that symbol's tint, if any), greyed when `dim`; `help`, all there is to
/// say, shows on hover.
struct Section {
    symbol: String,
    headline: String,
    line: Vec<Part>,
    dim: bool,
    help: String,
}

type Glyph = ((egui::TextureId, egui::Vec2), Color32);

/// `part` laid out in `room`: its symbol and words, and how wide they are together.
fn lay_out(ui: &egui::Ui, (glyph, words): &Part, room: f32) -> ((Option<Glyph>, Arc<Galley>), f32) {
    let glyph = glyph.and_then(|(name, tint)| Some((ui::symbol(ui.ctx(), name, BODY, SYMBOL_REGULAR)?, tint)));
    let wide = glyph.as_ref().map_or(0.0, |((_, size), _)| size.x + 5.0);
    let words = ui::line(ui, words, BODY, 400.0, secondary(), (room - wide).max(0.0));
    let width = wide + words.size().x;
    ((glyph, words), width)
}

/// Runs `draw` for what is there before a change and after it: the one fades out as it rises, and
/// then the other fades in from below, never both at once, one over the other. `done`: how far the
/// change is.
fn give_way<T>(ui: &mut egui::Ui, before: Option<T>, after: Option<T>, done: f32, draw: impl Fn(&mut egui::Ui, T, f32)) {
    let opacity = ui.opacity();
    let (out, come) = ((done / 0.4).min(1.0), ((done - 0.4) / 0.6).max(0.0));
    for (what, alpha, rise) in [(before, 1.0 - out, -4.0 * out), (after, come, 4.0 * (1.0 - come))] {
        if let Some(what) = what.filter(|_| alpha > 0.0) {
            ui.set_opacity(opacity * alpha);
            draw(ui, what, rise);
        }
    }
    ui.set_opacity(opacity);
}

/// `s` in a card at `rect`: see-through over the moving backdrop, with a hairline edge. `key` tells
/// the cards apart; what changes in one gives way to the new, and the rest stays.
fn section(ui: &mut egui::Ui, rect: Rect, key: &str, s: &Section) {
    let painter = ui.painter().clone();
    let fill = if light() { Color32::from_white_alpha(165) } else { Color32::from_white_alpha(20) };
    painter.rect(rect, 12.0, fill, egui::Stroke::new(0.5, wash(36)), egui::StrokeKind::Inside);
    let (left, right) = (rect.left() + CARD_WORDS, rect.right() - CARD_PAD);
    let color = if s.dim { secondary() } else { ink() };
    let id = |part: &str| egui::Id::unique(("card", key, part));
    let ctx = ui.ctx().clone();

    // One over the other, as only the glyph's bars change.
    let (before, done) = motion::change(&ctx, id("symbol"), &s.symbol);
    let opacity = ui.opacity();
    for (symbol, alpha) in [(before.as_ref(), 1.0 - done), (Some(&s.symbol), done)] {
        if let Some(symbol) = symbol {
            ui.set_opacity(opacity * alpha);
            paint_symbol(ui, symbol, TITLE3, SYMBOL_SEMIBOLD, pos2(rect.left() + CARD_PAD + 13.0, rect.center().y), color);
        }
    }
    ui.set_opacity(opacity);

    // In the middle of the card, the headline alone too.
    let row = ui::line(ui, "0", BODY, SEMIBOLD, color, f32::INFINITY).size().y;
    let two = ctx.animate_bool_with_time(id("two rows"), !s.line.is_empty(), 0.2);
    let top = rect.center().y - row / 2.0 - two * (row / 2.0 + 1.0);
    let (before, done) = motion::change(&ctx, id("headline"), &s.headline);
    give_way(ui, before.as_ref(), Some(&s.headline), done, |ui, words, dy| {
        let words = ui::line(ui, words, BODY, SEMIBOLD, color, right - left);
        ui.painter().galley(pos2(left, top + dy), words, color);
    });

    let (before, done) = motion::change(&ctx, id("line"), &s.line);
    let before = before.unwrap_or_else(|| s.line.clone());
    let y = top + row + 2.0;
    let mut x = left;
    for i in 0..before.len().max(s.line.len()) {
        let (old, new) = (before.get(i), s.line.get(i));
        let wide = |part: Option<&Part>| part.map_or(0.0, |p| lay_out(ui, p, right - x).1 + 12.0);
        let (from, to) = (wide(old), wide(new));
        let draw = |ui: &mut egui::Ui, part: &Part, dy: f32| {
            let ((glyph, words), _) = lay_out(ui, part, right - x);
            let mut at = x;
            if let Some(((texture, size), tint)) = glyph {
                crate::overlay::parts::icon(ui.painter(), texture, size, pos2(at + size.x / 2.0, y + dy + middle(&words)), tint);
                at += size.x + 5.0;
            }
            ui.painter().galley(pos2(at, y + dy), words, secondary());
        };
        if old == new {
            give_way(ui, None, new, 1.0, draw);
        } else {
            give_way(ui, old, new, done, draw);
        }
        // What comes after slides along with the change; where nothing was, it is in place at once.
        x += if old.is_none() { to } else { egui::lerp(from..=to, done) };
    }
    // `.help`: the detail for the curious, over the card.
    let response = ui.interact(rect, egui::Id::unique(("section help", &s.headline)), Sense::hover());
    tooltip(ui.ctx(), &response, &s.help, ui.ctx().content_rect().size());
}

/// `LinkInfo.Quality`, from the quick check's round trip or a game's verdict: its word and the
/// share of the Wi-Fi glyph's bars it fills.
#[derive(Clone, Copy, PartialEq)]
enum Quality {
    Excellent,
    Good,
    Fair,
    /// Only from a game's verdict, never from a round trip alone.
    Weak,
}

impl Quality {
    fn from_rtt(ms: f32) -> Quality {
        match ms {
            m if m < 10.0 => Quality::Excellent,
            m if m < 25.0 => Quality::Good,
            _ => Quality::Fair,
        }
    }

    fn from_grade(g: playstation::Grade) -> Quality {
        match g {
            playstation::Grade::Great => Quality::Excellent,
            playstation::Grade::Ok => Quality::Good,
            playstation::Grade::Poor => Quality::Weak,
        }
    }

    fn headline(self) -> String {
        let label = tr(match self {
            Quality::Excellent => "Excellent",
            Quality::Good => "Good",
            Quality::Fair => "Fair",
            Quality::Weak => "Weak",
        });
        trf("%@ connection", &[&label])
    }

    fn bars(self) -> f32 {
        match self {
            Quality::Excellent => 1.0,
            Quality::Good => 0.66,
            Quality::Fair | Quality::Weak => 0.33,
        }
    }
}

/// The Wi-Fi glyph filled to `bars` (0, a third, two thirds or all).
fn wifi(bars: f32) -> String {
    format!("wifi@{:.2}", (bars * 3.0).round() / 3.0)
}

/// `ConnectionSection`: the last game's verdict over the quick check's round trip, and the
/// last game's line.
fn connection(l: &Library, c: &Console, now: f64) -> Section {
    // Before the first search it is only not found yet, as the main button says.
    let looking = c.state == State::Unreachable && !l.scanned;
    let unreachable = c.state == State::Unreachable && !looking;
    let game = l.last_games.get(&c.id).filter(|_| !unreachable && c.paired);
    let verdict = game.and_then(|g| g.net_check.as_ref());
    let testing = l.testing.as_deref() == Some(c.id.as_str());
    let checking = (testing || looking) && verdict.is_none();
    let link = l.rtt.get(&c.id).filter(|_| !testing);
    let fix = verdict.filter(|v| v.fix != playstation::Fix::None).map(crate::mac::pages::advice);

    let quality = verdict.map(|v| Quality::from_grade(v.grade)).or(link.map(|&(ms, _)| Quality::from_rtt(ms)));
    let symbol = if unreachable {
        "wifi.slash".to_owned()
    } else if checking {
        // `.variableColor.iterative`: the bars light one after another while it measures.
        let step = ((now / 0.3) as i64).rem_euclid(4) as f32;
        wifi(step / 3.0)
    } else {
        wifi(quality.map_or(0.0, Quality::bars))
    };
    let headline = if let Some(v) = verdict {
        Quality::from_grade(v.grade).headline()
    } else if unreachable {
        tr("Can’t reach it right now")
    } else if !c.paired {
        tr("Set up to check the connection")
    } else if let Some(q) = link.map(|&(ms, _)| Quality::from_rtt(ms)) {
        q.headline()
    } else {
        tr("Checking connection…")
    };

    let explanation = if verdict.is_some() {
        Some(fix.clone().unwrap_or_else(|| tr("Checked the last time you played.")))
    } else if unreachable {
        None
    } else {
        // `LinkInfo.explanation`: how it is connected, and the picture that carries.
        link.map(|&(ms, wired)| {
            let how = tr(if wired { "Connected by cable" } else { "Connected over Wi-Fi" });
            let picture = tr(if ms < 10.0 { "sharp picture" } else { "clear picture" });
            if Quality::from_rtt(ms) == Quality::Fair { trf("%@, may feel a little delayed.", &[&how]) } else { trf("%@, %@.", &[&how, &picture]) }
        })
    };
    let game = game.filter(|g| g.worth_showing());
    // The one line: what would help, else the last game's figures, else how it is connected.
    let line: Vec<_> = if checking {
        Vec::new()
    } else if let Some(fix) = &fix {
        vec![("exclamationmark.triangle", fix.clone())]
    } else if let Some(g) = game {
        g.figures()
    } else if let Some(&(ms, wired)) = link.filter(|_| !unreachable) {
        let how = if wired { ("cable.connector", system("Cable", "网线")) } else { ("dot.radiowaves.left.and.right", "Wi-Fi".to_owned()) };
        vec![how, ("speedometer", format!("{ms:.0} ms")), ("tv", if ms < 10.0 { "1080p" } else { "720p" }.to_owned())]
    } else {
        explanation.iter().map(|e| ("info.circle", e.clone())).collect()
    };
    let line = line.into_iter().map(|(symbol, words)| (Some((symbol, secondary())), words)).collect();
    // `.help`: all of it, the verdict's advice or the round trip last.
    let mut help: Vec<String> = explanation.filter(|_| !checking).into_iter().collect();
    if let Some(g) = game {
        help.push(trf("Last game: %@", &[&g.line()]));
        help.extend(g.cause().filter(|c| Some(c) != fix.as_ref()));
    }
    help.push(match (verdict, link) {
        (Some(v), _) => if fix.is_none() { crate::mac::pages::advice(v) } else { String::new() },
        (None, Some(&(ms, _))) => {
            let (height, rate) = (if ms < 10.0 { 1080 } else { 720 }, 60);
            trf("%@ ms round trip · %lldp · %lld fps", &[&format!("{ms:.1}"), &height, &rate])
        }
        _ => String::new(),
    });
    help.retain(|h| !h.is_empty());
    Section { symbol, headline, line, dim: unreachable, help: help.join("\n") }
}

/// `ControllerSection`: the pad that drives the console.
fn controller() -> Section {
    let Some(name) = crate::mac::pad::shown_name() else {
        return Section {
            symbol: "gamecontroller".into(),
            headline: tr("No controller"),
            line: vec![(None, tr("Turn it on before you play."))],
            dim: true,
            help: String::new(),
        };
    };
    let line = match crate::mac::pad::battery() {
        Some(b) => {
            let (percent, low) = (b.percent(), b.is_low());
            let state = if b.charging { Some(tr("Charging")) } else if low { Some(tr("Low battery")) } else { None };
            let tint = if low { RED } else { secondary() };
            let words = state.map_or(percent.clone(), |s| format!("{s} · {percent}"));
            (Some((b.symbol(), tint)), words)
        }
        None => (None, tr("Ready")),
    };
    Section { symbol: "gamecontroller.fill".into(), headline: name, line: vec![line], dim: false, help: String::new() }
}

/// `Hero.primaryTitle`: the main button's symbol (none: a spinner) and words, which say how the
/// console is as well.
fn primary(l: &Library, c: &Console) -> (&'static str, String) {
    if !c.paired {
        return ("arrow.right", tr("Set Up"));
    }
    match (c.state, &c.running_app) {
        // Before the first search a silent console is being looked for.
        (State::Unreachable, _) if !l.scanned => ("", tr("Connecting…")),
        (State::Unreachable, _) => ("play.fill", tr("Try to Connect")),
        (State::Resting, _) => ("play.fill", tr("Wake and Play")),
        (State::Ready, Some(app)) => ("play.fill", system(&format!("Play {app}"), &format!("继续玩 {app}"))),
        (State::Ready, None) => ("play.fill", tr("Play")),
    }
}

/// `Hero.hint`: what setup takes, before it starts.
// ponytail: no Remote Play off or VPN lines; without a PlayStation Network sign-in here, the
// setup line is the one that asks for it.
fn hint(c: &Console) -> String {
    if c.paired {
        return String::new();
    }
    trf("One-time setup: sign in to PlayStation Network, then type a code from your TV. After that, %@.", &[&tr("it’s one click")])
}

// MARK: Finding

/// `FindingView`: no console yet.
fn finding(ui: &mut egui::Ui, rect: Rect, l: &Library) {
    // Without a sign-in there is one more thing to try: the account can reach a console that
    // isn't on this network.
    let signed_out = crate::mac::psn::account_shown().is_none();
    let mut steps = vec![
        ("power", tr("Turn your PlayStation on, or leave it asleep (rest mode).")),
        ("gearshape", tr("On your PS5, turn on Enable Remote Play in Settings ›\u{a0}System ›\u{a0}Remote Play.")),
        ("wifi", trf("Keep it on the same network as this %@.", &[&"Mac"])),
    ];
    if signed_out {
        steps.push(("globe", tr("Away from home? Sign in to PlayStation Network to play over the internet.")));
    }
    let (looking, still, again) = (tr("Looking for your PlayStation"), tr("Searching this network…"), tr("Search Again"));
    let (none, waiting) = (tr("No PlayStation found yet"), tr("Still looking…"));
    let (cant_see, off, open) = (tr("PPlayer can’t see your network"), super::add::local_network_off(), tr("Open System Settings"));
    backdrop(ui, l, rect, Palette::STANDBY, "", true);
    let (add, sign_in) = (tr("Add PlayStation…"), tr("Sign In…"));
    let found_nothing: Vec<(&'static str, &str)> = if signed_out {
        vec![("again", &again), ("add", &add), ("signin", &sign_in)]
    } else {
        vec![("again", &again), ("add", &add)]
    };
    // The first launch: what the console needs, and that the system's question comes next.
    let (find, search) = (tr("Find your PlayStation"), tr("Search This Network"));
    let welcome_steps = [
        steps[0].clone(),
        steps[1].clone(),
        steps[2].clone(),
        ("hand.raised", tr("If you’re asked to let PPlayer find devices on your network, choose Allow.")),
    ];
    let screen = if l.welcome {
        Message { title: &find, progress: None, message: None, steps: &welcome_steps, buttons: &[("welcome", &search)] }
    } else if l.denied {
        // A way on if the system's answer was wrong, or was just changed.
        Message { title: &cant_see, progress: None, message: Some(&off), steps: &[], buttons: &[("settings", &open), ("again", &again)] }
    } else if l.scanned {
        Message { title: &none, progress: Some(&waiting), message: None, steps: &steps, buttons: &found_nothing }
    } else {
        Message { title: &looking, progress: Some(&still), message: None, steps: &[], buttons: &[] }
    };
    match ui::message(ui, rect, &screen) {
        Some("again") => act(Act::SearchAgain),
        Some("add") => act(Act::Add),
        Some("signin") => act(Act::SignIn),
        Some("welcome") => act(Act::Welcome),
        Some("settings") => super::open_local_network_settings(),
        _ => {}
    }
}
