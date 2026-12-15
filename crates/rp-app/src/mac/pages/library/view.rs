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
    let open = egui::emath::easing::cubic_in_out(ui.ctx().animate_bool_with_time(egui::Id::unique("sidebar"), shown, 0.3));
    let width = SIDEBAR * open;
    let detail = Rect::from_min_max(pos2(rect.left() + width, rect.top()), rect.max);
    match l.selected().cloned() {
        Some(console) => page(ui, detail, l, &console),
        None => finding(ui, detail, l),
    }
    if width > 0.5 {
        list(ui, Rect::from_min_max(pos2(rect.left() + width - SIDEBAR, rect.top()), pos2(rect.left() + width, rect.bottom())), l);
    } else {
        // Closed: its rows rise again when it next opens.
        for c in &l.consoles {
            rise_again(ui.ctx(), &format!("row:{}", c.id));
        }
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
    let Some((id, at)) = l.menu.clone() else { return };
    // Where that control is now: the layout moves it (a console coming online renames Play). Gone
    // from the window, its menu goes too.
    let Some(anchor) = ui.ctx().read_response(at).map(|r| r.rect) else {
        l.menu = None;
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
    let menu_id = egui::Id::unique("console.menu");
    let (chosen, dismissed) = crate::overlay::pop_menu(ui.ctx(), menu_id, anchor, &sections, rect.size(), &icons);
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    // A press on what opened it closes it too, as the Mac's menus do: the card, or the More
    // button (which then opens none: `menu_from`). The stream bar's buttons, which toggle
    // their menus themselves, are what `pop_menu` leaves the anchor to.
    let on_anchor = ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| anchor.contains(p)));
    if chosen.is_some() || dismissed || escape || on_anchor {
        ui.ctx().request_repaint();
        l.menu = None;
        ui.ctx().data_mut(|d| d.remove::<Vec<usize>>(menu_id.with("open")));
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
        ui.painter().rect_filled(rect, 6.0, Color32::from_white_alpha(alpha));
    }
    paint_symbol(ui, "sidebar.left", TITLE3, SYMBOL_REGULAR, centre, Color32::from_white_alpha(220));
    response.clicked()
}

/// The window's `Gloss` under `rect`, or the flat one if it couldn't be made.
fn backdrop(ui: &egui::Ui, l: &Library, page: Rect, palette: Palette, key: &str, quiet: bool) {
    match l.window.backdrop() {
        // From the page's left edge, as wide as the window (its far side past the window's): the
        // sidebar sliding only moves the backdrop's view, never resizes (and redraws) it, and
        // the desktop shows through the sidebar beside it (the window's `NSVisualEffectView`).
        Some(gloss) => gloss.show(Rect::from_min_size(page.min, ui.ctx().content_rect().size()), palette, key, quiet),
        None => ui::backdrop(ui.painter(), page, palette, quiet),
    }
}

// MARK: Sidebar

fn list(ui: &mut egui::Ui, rect: Rect, l: &Library) {
    let painter = ui.painter().clone();
    // The sidebar's grey, partly see-through: the desktop behind the window shows through it,
    // blurred (the window's sidebar material). With no backdrop view there is none: solid.
    let alpha = if l.window.backdrop().is_some() { 170 } else { 255 };
    painter.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(38, 38, 40, alpha));
    let header = ui::text(ui, &tr("PlayStations"), SUBHEADLINE, BOLD, SECONDARY, f32::INFINITY);
    let mut y = rect.top() + TOOLBAR + 4.0;
    painter.galley(pos2(rect.left() + 18.0, y), header.clone(), Color32::WHITE);
    y += header.size().y + 6.0;
    let opacity = ui.opacity();
    for (i, console) in l.consoles.iter().enumerate() {
        // Each row rises in as the sidebar opens, one after another, and as a search finds it.
        let (dy, alpha) = rise(ui, &format!("row:{}", console.id), "", i as f64 * 0.05, 0.45);
        ui.set_opacity(opacity * alpha);
        let mut painter = painter.clone();
        painter.multiply_opacity(alpha);
        let name = ui::text(ui, &console.name, BODY, 400.0, Color32::WHITE, rect.width() - 64.0);
        let status = ui::text(ui, &l.status_line(console), SUBHEADLINE, 400.0, SECONDARY, rect.width() - 64.0);
        let height = name.size().y + 1.0 + status.size().y + 12.0;
        let row = Rect::from_min_size(pos2(rect.left() + 10.0, y + dy), vec2(rect.width() - 20.0, height));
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
        if response.secondary_clicked() && !menu_from(l, response.id) {
            // Beside the card, its arrow at the card's middle, wherever the click was.
            act(Act::Menu(console.id.clone(), response.id));
        }
        y += height + 2.0;
    }
    ui.set_opacity(opacity);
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

/// A button's symbol with `.symbolEffect(.bounce.byLayer)` on each press (`pressed` this pass):
/// it dips, springs past its size and settles. Not under Reduce Motion. `key` keeps buttons apart.
fn bouncing_symbol(ui: &egui::Ui, key: &str, name: &str, centre: Pos2, tint: Color32, pressed: bool) {
    let pressed_at = egui::Id::unique(("bounce", key));
    let now = ui.input(|i| i.time);
    if pressed && !objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion() {
        ui.ctx().data_mut(|d| d.insert_temp(pressed_at, now));
    }
    let since = ui.ctx().data(|d| d.get_temp::<f64>(pressed_at)).map(|t| now - t);
    if since.is_some_and(|t| t < BOUNCE) {
        ui.ctx().request_repaint();
    }
    let scale = since.map_or(1.0, |t| bounce(t as f32));
    // The symbol made once at its size, drawn scaled: a texture per frame's size would pile up.
    if let Some((texture, size)) = ui::symbol(ui.ctx(), name, TITLE3, SYMBOL_SEMIBOLD) {
        let at = Rect::from_center_size(centre, size * scale);
        ui.painter().image(texture, at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
    }
}

/// `.transition(.rise)`: in from 14 points below, faint to whole, over `span` seconds after
/// `delay`. It starts the first pass `key` is drawn with `token`; another token starts it again.
/// The offset down and the opacity to draw with now. Under Reduce Motion it only fades.
// ponytail: no blur on the way in, as egui has none cheap; the rise and fade carry it.
fn rise(ui: &egui::Ui, key: &str, token: &str, delay: f64, span: f64) -> (f32, f32) {
    let id = egui::Id::unique(("rise", key));
    let now = ui.input(|i| i.time);
    let start = match ui.ctx().data(|d| d.get_temp::<(String, f64)>(id)) {
        Some((t, start)) if t == token => start,
        _ => {
            ui.ctx().data_mut(|d| d.insert_temp(id, (token.to_owned(), now)));
            now
        }
    };
    let t = ((now - start - delay) / span).clamp(0.0, 1.0) as f32;
    if t < 1.0 {
        ui.ctx().request_repaint();
    }
    let p = egui::emath::easing::cubic_out(t);
    let still = objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
    (if still { 0.0 } else { (1.0 - p) * 14.0 }, 0.2 + 0.8 * p)
}

/// Forgets `key`'s rise, for it to rise again when next drawn.
fn rise_again(ctx: &egui::Context, key: &str) {
    ctx.data_mut(|d| d.remove::<(String, f64)>(egui::Id::unique(("rise", key))));
}

/// How long a symbol's bounce lasts, in seconds.
const BOUNCE: f64 = 0.8;

/// The bounce's size at `t` seconds: a damped spring from 1, down to about 0.84 first, a little
/// past 1 after, and 1 again by the end.
fn bounce(t: f32) -> f32 {
    if t >= BOUNCE as f32 {
        return 1.0;
    }
    1.0 - 0.32 * (std::f32::consts::TAU * 1.5 * t).sin() * (-5.0 * t).exp()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_play_symbol_dips_springs_back_and_settles() {
        let at = |t: f32| super::bounce(t);
        let lowest = (0..80).map(|i| at(i as f32 / 100.0)).fold(f32::MAX, f32::min);
        let highest = (0..80).map(|i| at(i as f32 / 100.0)).fold(f32::MIN, f32::max);
        assert!((0.82..0.9).contains(&lowest), "dips to {lowest}");
        assert!((1.01..1.08).contains(&highest), "springs to {highest}");
        assert_eq!(at(0.0), 1.0);
        assert!((at(0.79) - 1.0).abs() < 0.01 && at(0.8) == 1.0, "no jump at the end");
    }
}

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
    let pressed = response.clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter));
    bouncing_symbol(ui, "play", symbol, pos2(start + 10.0, shown.center().y), Color32::BLACK, pressed);
    painter.galley(pos2(start + 26.0, shown.center().y - words.size().y / 2.0), words, Color32::WHITE);
    if response.clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        act(Act::Play(c.id.clone()));
    }
    let more = Rect::from_min_size(pos2(play.right() + 12.0, buttons_top), vec2(44.0, 44.0));
    let response = ui.interact(more, egui::Id::unique("more"), Sense::click());
    let fill = if response.is_pointer_button_down_on() { Color32::from_white_alpha(77) } else { Color32::from_white_alpha(36) };
    let shown = ui::pressed(ui, &response, more, Color32::WHITE, 1.0);
    painter.circle_filled(more.center(), shown.height() / 2.0, fill);
    bouncing_symbol(ui, "more", "ellipsis", more.center(), Color32::WHITE, response.clicked());
    if response.clicked() && !menu_from(l, response.id) {
        act(Act::Menu(c.id.clone(), response.id));
    }

    // Connection and Controller: side by side when they fit, stacked when narrow.
    ui.set_opacity(opacity);
    if !c.paired {
        return;
    }
    // A beat after the hero.
    let (dy, alpha) = rise(ui, "sections", &c.id, 0.08, 0.25);
    ui.multiply_opacity(alpha);
    let top = foot + 28.0 + 8.0 + dy;
    let half = 300.0;
    let now = ui.input(|i| i.time);
    if l.testing.is_some() {
        // The glyph's bars step while it measures.
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
    }
    let connection = section(ui, pos2(left, top), half, &connection(l, c, now));
    let at = if width >= 2.0 * half + 48.0 { pos2(left + half + 48.0, top) } else { pos2(left, top + connection + 16.0) };
    section(ui, at, half, &controller());
    ui.set_opacity(opacity);
}

/// A section: its symbol (`wifi@0.66` fills two bars of three), headline and lines (each with a
/// symbol of its own and that symbol's tint, if any), greyed when `dim`; `help` shows on hover.
struct Section {
    symbol: String,
    headline: String,
    lines: Vec<(Option<(&'static str, Color32)>, String)>,
    dim: bool,
    help: String,
}

/// `section` drawn from `at`, `width` wide. Its height.
fn section(ui: &mut egui::Ui, at: Pos2, width: f32, s: &Section) -> f32 {
    let painter = ui.painter().clone();
    let color = if s.dim { SECONDARY } else { Color32::WHITE };
    let head = ui::text(ui, &s.headline, BODY, SEMIBOLD, color, width - 40.0);
    let first = head.rows.first().map_or(head.size().y, |r| r.height());
    paint_symbol(ui, &s.symbol, TITLE3, SYMBOL_SEMIBOLD, pos2(at.x + 14.0, at.y + first / 2.0), color);
    let left = at.x + 40.0;
    painter.galley(pos2(left, at.y), head.clone(), Color32::WHITE);
    let mut y = at.y + head.size().y + 2.0;
    let mut widest = head.size().x;
    for (glyph, line) in &s.lines {
        let words = ui::text(ui, line, BODY, 400.0, SECONDARY, width - 40.0);
        let mut x = left;
        if let Some((glyph, tint)) = glyph {
            let line = words.rows.first().map_or(words.size().y, |r| r.height());
            if let Some(size) = paint_symbol(ui, glyph, BODY, SYMBOL_REGULAR, pos2(x + 10.0, y + line / 2.0), *tint) {
                x += size.x.max(20.0) + 5.0;
            }
        }
        painter.galley(pos2(x, y), words.clone(), Color32::WHITE);
        widest = widest.max(x - left + words.size().x);
        y += words.size().y + 2.0;
    }
    // `.help`: the detail for the curious, over the words.
    if !s.help.is_empty() {
        let over = Rect::from_min_max(pos2(left, at.y), pos2(left + widest, y));
        ui.interact(over, egui::Id::unique(("section help", &s.headline)), Sense::hover()).on_hover_text(&s.help);
    }
    y - at.y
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

    fn from_grade(g: rp_playstation::Grade) -> Quality {
        match g {
            rp_playstation::Grade::Great => Quality::Excellent,
            rp_playstation::Grade::Ok => Quality::Good,
            rp_playstation::Grade::Poor => Quality::Weak,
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
    let fix = verdict.filter(|v| v.fix != rp_playstation::Fix::None).map(crate::mac::stream::screen::advice);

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
        (Some(v), _) => if fix.is_none() { crate::mac::stream::screen::advice(v) } else { String::new() },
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
            let percent = crate::mac::screen::percent(b.level);
            let low = crate::mac::screen::battery_low(b.level, b.charging);
            let state = if b.charging { Some(tr("Charging")) } else if low { Some(tr("Low battery")) } else { None };
            let tint = if low { Color32::from_rgb(255, 69, 58) } else { SECONDARY };
            let words = state.map_or(percent.clone(), |s| format!("{s} · {percent}"));
            (Some((crate::mac::screen::battery_icon(b.level, b.charging), tint)), words)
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
