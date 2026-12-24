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
use crate::mac::components::motion::{self, bouncing_symbol, rise};
use crate::mac::ui::{
    self, ACCENT, BODY, BOLD, CALLOUT, HERO_TITLE, MEDIUM, Message, Palette, SEMIBOLD, SUBHEADLINE, SYMBOL_REGULAR,
    SYMBOL_SEMIBOLD, TITLE3, paint_symbol,
};
use crate::overlay::paint;
use crate::overlay::parts::middle;
use crate::overlay::theme::{RED, ink, light, on_ink, secondary, wash};
use crate::tr::{tr, trf};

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
    if width > 0.5 {
        list(ui, Rect::from_min_max(pos2(rect.left() + width - SIDEBAR, rect.top()), pos2(rect.left() + width, rect.bottom())), l);
    }
    // Beside the window's buttons while the sidebar is closed; at the sidebar's far edge open.
    let x = 92.0 + (SIDEBAR - 28.0 - 92.0) * open;
    if toggle(ui, pos2(rect.left() + x, rect.top() + TOOLBAR / 2.0)) {
        l.sidebar = Some(!shown);
    }
    super::add::draw(ui, rect, l);
    super::setup::draw(ui, rect, l);
    super::edit::draw(ui, rect, l);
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
        let wait = if l.sheet_open() { 0.14 } else { 0.0 };
        let gone = motion::fade(now - since - wait, 0.16);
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
    let sections = super::menu_sections(l, &id);
    // Its SF Symbols at the bar's size, made once and kept by `ui::symbol`.
    let icons: std::collections::HashMap<String, (egui::TextureId, egui::Vec2)> = sections
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|s| s["items"].as_array().into_iter().flatten())
        .filter_map(|row| row["icon"].as_str())
        .filter_map(|name| Some((name.to_owned(), ui::symbol(ui.ctx(), name, BODY, SYMBOL_REGULAR)?)))
        .collect();
    let (chosen, dismissed) = crate::overlay::pop_menu(ui.ctx(), menu_id, anchor, &sections, rect.size(), &icons);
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

/// The split view's sidebar button in the toolbar, beside the window's buttons. True when pressed.
fn toggle(ui: &mut egui::Ui, centre: Pos2) -> bool {
    let rect = Rect::from_center_size(centre, vec2(32.0, 28.0));
    let response = ui.interact(rect, egui::Id::unique("toggle sidebar"), Sense::click());
    if response.hovered() {
        let alpha = if response.is_pointer_button_down_on() { 40 } else { 22 };
        ui.painter().rect_filled(rect, 6.0, wash(alpha));
    }
    paint_symbol(ui, "sidebar.left", TITLE3, SYMBOL_REGULAR, centre, ink().gamma_multiply(0.86));
    response.clicked()
}

/// The window's `Gloss` under `rect`, or the flat one if it couldn't be made.
fn backdrop(ui: &egui::Ui, l: &Library, page: Rect, palette: Palette, key: &str, quiet: bool) {
    match l.window.backdrop() {
        // From the page's left edge, as wide as the window (its far side past the window's): the
        // sidebar sliding only moves the backdrop's view, never resizes (and redraws) it, and
        // the desktop shows through the sidebar beside it (the window's `NSVisualEffectView`).
        Some(gloss) => {
            let still = l.menu.is_some() || l.sheet_open();
            gloss.show(Rect::from_min_size(page.min, ui.ctx().content_rect().size()), palette, key, quiet, still);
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
    let (r, g, b) = if light() { (242, 242, 245) } else { (38, 38, 40) };
    painter.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(r, g, b, alpha));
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
    let status = ui::text(ui, &l.status_line(c), TITLE3, MEDIUM, secondary(), width);
    y -= status.size().y;
    painter.galley(pos2(left, y), status, Color32::WHITE);
    y -= 2.0;
    let name = ui::text(ui, &c.name, HERO_TITLE, BOLD, ink(), width);
    y -= name.size().y;
    painter.galley(pos2(left, y), name, Color32::WHITE);

    // Play, and "…".
    let title = primary_title(c);
    let symbol = if c.paired { "play.fill" } else { "arrow.right" };
    let words = ui::text(ui, &title, TITLE3, SEMIBOLD, on_ink(), f32::INFINITY);
    let inner = 20.0 + 6.0 + words.size().x;
    let play = Rect::from_min_size(pos2(left, buttons_top), vec2((inner + 28.0).max(132.0) + 20.0, 44.0));
    let response = ui.interact(play, egui::Id::unique("play"), Sense::click());
    let fill = if response.is_pointer_button_down_on() { ink().gamma_multiply(0.8) } else { ink() };
    let shown = ui::pressed(ui, &response, play, ink(), 1.0);
    painter.rect_filled(shown, shown.height() / 2.0, fill);
    let start = shown.center().x - inner / 2.0;
    let pressed = response.clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter));
    bouncing_symbol(ui, "play", symbol, pos2(start + 10.0, shown.center().y), on_ink(), pressed);
    painter.galley(pos2(start + 26.0, shown.center().y - middle(&words)), words, Color32::WHITE);
    if response.clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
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

    // Connection and Controller: two cards side by side, of one height, narrower with the window;
    // the connection's has the longer lines.
    ui.set_opacity(opacity);
    if !c.paired {
        return;
    }
    // A beat after the hero.
    let (dy, alpha) = rise(ui, "sections", &c.id, 0.08, 0.25);
    ui.multiply_opacity(alpha);
    let top = foot + 28.0 + 8.0 + dy;
    let now = ui.input(|i| i.time);
    if l.testing.is_some() {
        // The glyph's bars step while it measures.
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
    }
    let room = width - CARD_GAP;
    let mut x = left;
    let cards = [(connection(l, c, now), 340.0, 0.6), (controller(), 240.0, 0.4)].map(|(s, most, share)| {
        let width = (room * share).min(most);
        (Words::lay_out(ui, &s, width), s, width)
    });
    let height = cards.iter().map(|(words, ..)| words.height).fold(0.0, f32::max);
    for (words, s, width) in cards {
        section(ui, Rect::from_min_size(pos2(x, top), vec2(width, height)), &s, words);
        x += width + CARD_GAP;
    }
    ui.set_opacity(opacity);
}

/// Between the page's two cards, inside them, and from a card's edge to its words.
const CARD_GAP: f32 = 14.0;
const CARD_PAD: f32 = 14.0;
const CARD_WORDS: f32 = CARD_PAD + 38.0;

/// A section: its symbol (`wifi@0.66` fills two bars of three), headline and lines (each with a
/// symbol of its own and that symbol's tint, if any), greyed when `dim`; `help` shows on hover.
struct Section {
    symbol: String,
    headline: String,
    lines: Vec<(Option<(&'static str, Color32)>, String)>,
    dim: bool,
    help: String,
}

/// A section's words laid out for a card, and the height that takes.
struct Words {
    head: Arc<Galley>,
    lines: Vec<Arc<Galley>>,
    height: f32,
}

impl Words {
    fn lay_out(ui: &egui::Ui, s: &Section, width: f32) -> Words {
        let wrap = width - CARD_WORDS - CARD_PAD;
        let head = ui::text(ui, &s.headline, BODY, SEMIBOLD, if s.dim { secondary() } else { ink() }, wrap);
        let lines: Vec<_> = s.lines.iter().map(|(_, line)| ui::text(ui, line, BODY, 400.0, secondary(), wrap)).collect();
        let height = 2.0 * CARD_PAD + head.size().y + lines.iter().map(|g| 2.0 + g.size().y).sum::<f32>();
        Words { head, lines, height }
    }
}

/// `s` in a card at `rect`: see-through over the moving backdrop, with a hairline edge.
fn section(ui: &mut egui::Ui, rect: Rect, s: &Section, words: Words) {
    let painter = ui.painter().clone();
    let fill = if light() { Color32::from_white_alpha(165) } else { Color32::from_white_alpha(20) };
    painter.rect(rect, 12.0, fill, egui::Stroke::new(0.5, wash(36)), egui::StrokeKind::Inside);
    let left = rect.left() + CARD_WORDS;
    let mut y = rect.top() + CARD_PAD;
    let color = if s.dim { secondary() } else { ink() };
    paint_symbol(ui, &s.symbol, TITLE3, SYMBOL_SEMIBOLD, pos2(rect.left() + CARD_PAD + 13.0, y + middle(&words.head)), color);
    y += words.head.size().y + 2.0;
    painter.galley(pos2(left, rect.top() + CARD_PAD), words.head, color);
    for ((glyph, _), line) in s.lines.iter().zip(words.lines) {
        let mut x = left;
        if let Some((glyph, tint)) = glyph
            && let Some(size) = paint_symbol(ui, glyph, BODY, SYMBOL_REGULAR, pos2(x + 10.0, y + middle(&line)), *tint)
        {
            x += size.x.max(20.0) + 5.0;
        }
        let height = line.size().y;
        painter.galley(pos2(x, y), line, secondary());
        y += height + 2.0;
    }
    // `.help`: the detail for the curious, over the card.
    if !s.help.is_empty() {
        ui.interact(rect, egui::Id::unique(("section help", &s.headline)), Sense::hover()).on_hover_text(&s.help);
    }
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
    let unreachable = c.state == State::Unreachable;
    let game = l.last_games.get(&c.id).filter(|_| !unreachable && c.paired);
    let verdict = game.and_then(|g| g.net_check.as_ref());
    let testing = l.testing.as_deref() == Some(c.id.as_str());
    let checking = testing && verdict.is_none();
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

    let mut lines = Vec::new();
    let explanation = if verdict.is_some() {
        Some(fix.clone().unwrap_or_else(|| tr("Checked the last time you played.")))
    } else if unreachable {
        None
    } else {
        // `LinkInfo.explanation`: how it is connected, and the picture that carries.
        link.map(|&(ms, wired)| {
            let how = tr(if wired { "Connected by cable" } else { "Connected over Wi-Fi" });
            let picture = tr(if ms < 10.0 { "sharp picture" } else { "clear picture" });
            if Quality::from_rtt(ms) == Quality::Fair { trf("%@. Games may feel a little delayed.", &[&how]) } else { trf("%@, %@.", &[&how, &picture]) }
        })
    };
    if !checking && let Some(e) = explanation {
        lines.push((None, e));
    }
    if let Some(g) = game.filter(|g| g.worth_showing()) {
        lines.push((None, trf("Last game: %@", &[&g.line()])));
        // The verdict's fix is already the line above.
        if let Some(cause) = g.cause().filter(|c| Some(c) != fix.as_ref()) {
            lines.push((None, cause));
        }
    }
    // `.help`: the verdict's advice where the row doesn't show it, else the round trip.
    let help = match (verdict, link) {
        (Some(v), _) => if fix.is_none() { crate::mac::pages::advice(v) } else { String::new() },
        (None, Some(&(ms, _))) => {
            let (height, rate) = (if ms < 10.0 { 1080 } else { 720 }, 60);
            trf("%@ ms round trip · %lldp · %lld fps", &[&format!("{ms:.1}"), &height, &rate])
        }
        _ => String::new(),
    };
    Section { symbol, headline, lines, dim: unreachable, help }
}

/// `ControllerSection`: the pad that drives the console.
fn controller() -> Section {
    let Some(name) = crate::mac::pad::shown_name() else {
        return Section {
            symbol: "gamecontroller".into(),
            headline: tr("No controller"),
            lines: vec![(None, tr("Turn it on before you play."))],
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
    Section { symbol: "gamecontroller.fill".into(), headline: name, lines: vec![line], dim: false, help: String::new() }
}

/// `Hero.primaryTitle`.
fn primary_title(c: &Console) -> String {
    if !c.paired {
        return tr("Set Up");
    }
    tr(match c.state {
        State::Resting => "Wake and Play",
        State::Unreachable => "Try to Connect",
        State::Ready => "Play",
    })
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
