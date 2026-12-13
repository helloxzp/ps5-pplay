//! The library page, drawn with egui: LibraryView's sidebar (`Sidebar`, `ConsoleRow`), the
//! selected console's page (`ConsoleDetail`: `Hero`, `ConnectionSection`, `ControllerSection`)
//! and, with no console yet, `FindingView`.
//!
//! ponytail: no sliding in or rising transitions, no symbol bounces, no pad focus ring; no
//! scroll (the page fits the window's 600 minimum).

use egui::{Color32, Pos2, Rect, Sense, pos2, vec2};

use super::consoles::{Console, State};
use super::{Act, Library, act};
use crate::mac::ui::{
    self, ACCENT, BODY, BOLD, CALLOUT, HERO_TITLE, MEDIUM, Message, Palette, SECONDARY, SEMIBOLD, SUBHEADLINE, SYMBOL_REGULAR,
    SYMBOL_SEMIBOLD, TITLE3, paint_symbol,
};
use crate::tr::{tr, trf};

/// The unified toolbar's height: the page's words start under it.
const TOOLBAR: f32 = 52.0;
const SIDEBAR: f32 = 236.0;
const GUTTER: f32 = 40.0;
/// `Layout.connectionHeight`: under the hero, so the Connection figures sit on the fold.
const CONNECTION_HEIGHT: f32 = 120.0;

pub(super) fn draw(ui: &mut egui::Ui, l: &mut Library) {
    let rect = ui.max_rect();
    // One console or none doesn't need a list; it opens when a second one turns up. Toggled by
    // hand, it is the person's from then on.
    let shown = l.sidebar.unwrap_or(l.consoles.len() > 1);
    let open = ui.ctx().animate_bool_with_time(egui::Id::unique("sidebar"), shown, 0.25);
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
}

/// The split view's sidebar button in the toolbar, beside the window's buttons. True when pressed.
fn toggle(ui: &mut egui::Ui, centre: Pos2) -> bool {
    let rect = Rect::from_center_size(centre, vec2(32.0, 28.0));
    let response = ui.interact(rect, egui::Id::unique("toggle sidebar"), Sense::click());
    if response.hovered() {
        let alpha = if response.is_pointer_button_down_on() { 40 } else { 22 };
        ui.painter().rect_filled(rect, 6.0, Color32::from_white_alpha(alpha));
    }
    paint_symbol(ui, "sidebar.left", TITLE3, SYMBOL_REGULAR, centre, Color32::from_white_alpha(220));
    response.clicked()
}

/// The window's `Gloss` under `rect`, or the flat one if it couldn't be made.
fn backdrop(ui: &egui::Ui, l: &Library, rect: Rect, palette: Palette, key: &str, quiet: bool) {
    match l.window.backdrop() {
        Some(gloss) => gloss.show(rect, palette, key, quiet),
        None => ui::backdrop(ui.painter(), rect, palette, quiet),
    }
}

// MARK: Sidebar

fn list(ui: &mut egui::Ui, rect: Rect, l: &Library) {
    let painter = ui.painter().clone();
    painter.rect_filled(rect, 0.0, Color32::from_rgb(38, 38, 40));
    painter.vline(rect.right(), rect.y_range(), egui::Stroke::new(1.0, Color32::from_black_alpha(140)));
    let header = ui::text(ui, &tr("PlayStations"), SUBHEADLINE, BOLD, SECONDARY, f32::INFINITY);
    let mut y = rect.top() + TOOLBAR + 4.0;
    painter.galley(pos2(rect.left() + 18.0, y), header.clone(), Color32::WHITE);
    y += header.size().y + 6.0;
    for console in &l.consoles {
        let name = ui::text(ui, &console.name, BODY, 400.0, Color32::WHITE, rect.width() - 64.0);
        let status = ui::text(ui, &l.status_line(console), SUBHEADLINE, 400.0, SECONDARY, rect.width() - 64.0);
        let height = name.size().y + 1.0 + status.size().y + 12.0;
        let row = Rect::from_min_size(pos2(rect.left() + 10.0, y), vec2(rect.width() - 20.0, height));
        let response = ui.interact(row, egui::Id::unique(("console", &console.id)), Sense::click());
        let selected = l.selection.as_deref() == Some(console.id.as_str());
        if selected {
            painter.rect_filled(row, 6.0, ACCENT);
        }
        let tint = if selected {
            Color32::WHITE
        } else {
            match console.state {
                State::Resting => Palette::REST.light,
                State::Unreachable => SECONDARY,
                State::Ready => Color32::WHITE,
            }
        };
        paint_symbol(ui, console.state_symbol(), BODY, SYMBOL_REGULAR, pos2(row.left() + 16.0, row.center().y), tint);
        let left = row.left() + 36.0;
        painter.galley(pos2(left, row.top() + 6.0), name.clone(), Color32::WHITE);
        let status_color = if selected { Color32::from_white_alpha(200) } else { Color32::WHITE };
        painter.galley(pos2(left, row.top() + 7.0 + name.size().y), status, status_color);
        if response.double_clicked() {
            act(Act::Play(console.id.clone()));
        } else if response.clicked() || response.secondary_clicked() {
            act(Act::Select(console.id.clone()));
        }
        if response.secondary_clicked() {
            let at = response.interact_pointer_pos().unwrap_or(row.left_bottom());
            act(Act::Menu(console.id.clone(), (at.x.into(), at.y.into())));
        }
        y += height + 2.0;
    }
    // Add PlayStation…, pinned to the sidebar's foot.
    let add = tr("Add PlayStation…");
    let words = ui::text(ui, &add, BODY, 400.0, SECONDARY, f32::INFINITY);
    let bottom = rect.bottom() - 14.0 - words.size().y;
    let hit = Rect::from_min_max(pos2(rect.left() + 8.0, bottom - 8.0), pos2(rect.right() - 8.0, rect.bottom() - 6.0));
    let response = ui.interact(hit, egui::Id::unique("add-console"), Sense::click());
    let tint = if response.is_pointer_button_down_on() { Color32::WHITE } else { SECONDARY };
    paint_symbol(ui, "plus", BODY, SYMBOL_REGULAR, pos2(rect.left() + 26.0, bottom + words.size().y / 2.0), tint);
    painter.galley(pos2(rect.left() + 42.0, bottom), words, tint);
    if response.clicked() {
        act(Act::Add);
    }
}

// MARK: Page

fn page(ui: &mut egui::Ui, rect: Rect, l: &Library, c: &Console) {
    let painter = ui.painter().clone();
    // `Console.palette`. ponytail: no game's own tone while it plays.
    let palette = match c.state {
        State::Ready => Palette::STANDBY,
        State::Resting => Palette::REST,
        State::Unreachable => Palette::OFFLINE,
    };
    backdrop(ui, l, rect, palette, &c.id, false);
    let left = rect.left() + GUTTER;
    let width = rect.width() - 2.0 * GUTTER;
    let hero_bottom = rect.top() + (rect.height() - CONNECTION_HEIGHT).max(360.0) - 28.0;

    // The hero, from its foot up.
    let hint = hint(c);
    let hint = ui::text(ui, &hint, CALLOUT, 400.0, SECONDARY, width.min(420.0));
    let mut y = hero_bottom - hint.size().y;
    painter.galley(pos2(left, y), hint, Color32::WHITE);
    y -= 12.0 + 44.0;
    let buttons_top = y;
    y -= 24.0;
    let status = ui::text(ui, &l.status_line(c), TITLE3, MEDIUM, SECONDARY, width);
    y -= status.size().y;
    painter.galley(pos2(left, y), status, Color32::WHITE);
    y -= 2.0;
    let name = ui::text(ui, &c.name, HERO_TITLE, BOLD, Color32::WHITE, width);
    y -= name.size().y;
    painter.galley(pos2(left, y), name, Color32::WHITE);

    // Play, and "…".
    let title = primary_title(c);
    let symbol = if c.paired { "play.fill" } else { "arrow.right" };
    let words = ui::text(ui, &title, TITLE3, SEMIBOLD, Color32::BLACK, f32::INFINITY);
    let inner = 20.0 + 6.0 + words.size().x;
    let play = Rect::from_min_size(pos2(left, buttons_top), vec2((inner + 28.0).max(132.0) + 20.0, 44.0));
    let response = ui.interact(play, egui::Id::unique("play"), Sense::click());
    let fill = if response.is_pointer_button_down_on() { Color32::WHITE.gamma_multiply(0.8) } else { Color32::WHITE };
    let shown = ui::pressed(ui, &response, play, Color32::WHITE, 1.0);
    painter.rect_filled(shown, shown.height() / 2.0, fill);
    let start = shown.center().x - inner / 2.0;
    paint_symbol(ui, symbol, TITLE3, SYMBOL_SEMIBOLD, pos2(start + 10.0, shown.center().y), Color32::BLACK);
    painter.galley(pos2(start + 26.0, shown.center().y - words.size().y / 2.0), words, Color32::WHITE);
    if response.clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        act(Act::Play(c.id.clone()));
    }
    let more = Rect::from_min_size(pos2(play.right() + 12.0, buttons_top), vec2(44.0, 44.0));
    let response = ui.interact(more, egui::Id::unique("more"), Sense::click());
    let fill = if response.is_pointer_button_down_on() { Color32::from_white_alpha(77) } else { Color32::from_white_alpha(36) };
    let shown = ui::pressed(ui, &response, more, Color32::WHITE, 1.0);
    painter.circle_filled(more.center(), shown.height() / 2.0, fill);
    paint_symbol(ui, "ellipsis", TITLE3, SYMBOL_SEMIBOLD, more.center(), Color32::WHITE);
    if response.clicked() {
        act(Act::Menu(c.id.clone(), (more.left().into(), (more.bottom() + 6.0).into())));
    }

    // Connection and Controller: side by side when they fit, stacked when narrow.
    if !c.paired {
        return;
    }
    let top = hero_bottom + 28.0 + 8.0;
    let half = 300.0;
    let connection = section(ui, pos2(left, top), half, &connection(l, c), dim(c));
    let at = if width >= 2.0 * half + 48.0 { pos2(left + half + 48.0, top) } else { pos2(left, top + connection + 16.0) };
    let pad = controller();
    section(ui, at, half, &pad, pad.0 == "gamecontroller");
}

/// The connection row is greyed for a console that doesn't answer.
fn dim(c: &Console) -> bool {
    c.state == State::Unreachable
}

/// A section's symbol, headline and lines (each with a symbol of its own and that symbol's
/// tint, if any): drawn from `at`, `width` wide. Its height.
type Section = (&'static str, String, Vec<(Option<(&'static str, Color32)>, String)>);

fn section(ui: &mut egui::Ui, at: Pos2, width: f32, (symbol, headline, lines): &Section, dim: bool) -> f32 {
    let painter = ui.painter().clone();
    let color = if dim { SECONDARY } else { Color32::WHITE };
    let head = ui::text(ui, headline, BODY, SEMIBOLD, color, width - 40.0);
    let first = head.rows.first().map_or(head.size().y, |r| r.height());
    paint_symbol(ui, symbol, TITLE3, SYMBOL_SEMIBOLD, pos2(at.x + 14.0, at.y + first / 2.0), color);
    let left = at.x + 40.0;
    painter.galley(pos2(left, at.y), head.clone(), Color32::WHITE);
    let mut y = at.y + head.size().y + 2.0;
    for (glyph, line) in lines {
        let words = ui::text(ui, line, BODY, 400.0, SECONDARY, width - 40.0);
        let mut x = left;
        if let Some((glyph, tint)) = glyph {
            let line = words.rows.first().map_or(words.size().y, |r| r.height());
            if let Some(size) = paint_symbol(ui, glyph, BODY, SYMBOL_REGULAR, pos2(x + 10.0, y + line / 2.0), *tint) {
                x += size.x.max(20.0) + 5.0;
            }
        }
        painter.galley(pos2(x, y), words.clone(), Color32::WHITE);
        y += words.size().y + 2.0;
    }
    y - at.y
}

/// `ConnectionSection`, with the quick check's round trip.
fn connection(l: &Library, c: &Console) -> Section {
    if c.state == State::Unreachable {
        return ("wifi.slash", tr("Can’t reach it right now"), vec![]);
    }
    if !c.paired {
        return ("wifi", tr("Set up to check the connection"), vec![]);
    }
    let Some(&(ms, wired)) = l.rtt.get(&c.id).filter(|_| l.testing.as_deref() != Some(c.id.as_str())) else {
        return ("wifi", tr("Checking connection…"), vec![]);
    };
    // `LinkInfo`: the quality from the round trip; the picture it would carry.
    // ponytail: the full Wi-Fi glyph, not filled to the quality's bars.
    let label = match ms {
        m if m < 10.0 => "Excellent",
        m if m < 25.0 => "Good",
        _ => "Fair",
    };
    let how = tr(if wired { "Connected by cable" } else { "Connected over Wi-Fi" });
    let picture = tr(if ms < 10.0 { "sharp picture" } else { "clear picture" });
    let explanation =
        if label == "Fair" { trf("%@. Games may feel a little delayed.", &[&how]) } else { trf("%@, %@.", &[&how, &picture]) };
    ("wifi", trf("%@ connection", &[&tr(label)]), vec![(None, explanation)])
}

/// `ControllerSection`: the pad that drives the console.
fn controller() -> Section {
    let Some(name) = crate::mac::pad::shown_name() else {
        return ("gamecontroller", tr("No controller"), vec![(None, tr("Turn it on before you play."))]);
    };
    let line = match crate::mac::pad::battery() {
        Some(b) => {
            let percent = crate::mac::screen::percent(b.level);
            let low = crate::mac::screen::battery_low(b.level, b.charging);
            let state = if b.charging { Some(tr("Charging")) } else if low { Some(tr("Low battery")) } else { None };
            let tint = if low { Color32::from_rgb(255, 69, 58) } else { SECONDARY };
            let words = state.map_or(percent.clone(), |s| format!("{s} · {percent}"));
            (Some((crate::mac::screen::battery_icon(b.level, b.charging), tint)), words)
        }
        None => (None, tr("Ready")),
    };
    ("gamecontroller.fill", name, vec![line])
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
    let steps = [
        ("power", tr("Turn your PlayStation on, or leave it asleep (rest mode).")),
        ("gearshape", tr("On your PS5, turn on Enable Remote Play in Settings ›\u{a0}System ›\u{a0}Remote Play.")),
        ("wifi", trf("Keep it on the same network as this %@.", &[&"Mac"])),
        ("globe", tr("Away from home? Sign in to PlayStation Network to play over the internet.")),
    ];
    let (looking, still, again) = (tr("Looking for your PlayStation"), tr("Searching this network…"), tr("Search Again"));
    let (none, waiting) = (tr("No PlayStation found yet"), tr("Still looking…"));
    // ponytail: no Sign In… button until its sheet is carried over.
    backdrop(ui, l, rect, Palette::STANDBY, "", true);
    let add = tr("Add PlayStation…");
    let screen = if l.scanned {
        Message { title: &none, progress: Some(&waiting), message: None, steps: &steps, buttons: &[("again", &again), ("add", &add)] }
    } else {
        Message { title: &looking, progress: Some(&still), message: None, steps: &[], buttons: &[] }
    };
    match ui::message(ui, rect, &screen) {
        Some("again") => act(Act::SearchAgain),
        Some("add") => act(Act::Add),
        _ => {}
    }
}
