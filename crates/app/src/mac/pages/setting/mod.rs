//! Settings (SettingsView.swift): a window of its own, 720 wide, the pages listed down a sidebar
//! the way System Settings lists its own (`SettingsSidebar`) and the chosen one beside it, a
//! grouped form. It reopens on the page last used. A change reaches a game being played at once.
//!
//! ponytail: no pad focus.

mod sections;

use crate::mac::components::form;

use std::cell::RefCell;
use std::collections::HashSet;

use egui::{Color32, Rect, Sense, pos2, vec2};
use objc2::MainThreadMarker;
use media::apple::window::run_on_main;

use crate::mac::host::{HostWindow, Placement, WindowSpec};
use crate::mac::settings;
use crate::mac::ui::{self, BODY, SEMIBOLD, SUBHEADLINE};
use crate::overlay::theme::{light, secondary};
use crate::tr::{system, tr};

/// `SettingsPage`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Account,
    General,
    Picture,
    Controller,
    Buttons,
    Sound,
    Help,
    Licenses,
}

impl Page {
    const ALL: [Page; 8] =
        [Page::Account, Page::General, Page::Picture, Page::Controller, Page::Buttons, Page::Sound, Page::Help, Page::Licenses];

    fn raw(self) -> &'static str {
        match self {
            Page::Account => "account",
            Page::General => "general",
            Page::Picture => "picture",
            Page::Controller => "controller",
            Page::Buttons => "buttons",
            Page::Sound => "sound",
            Page::Help => "help",
            Page::Licenses => "licenses",
        }
    }

    fn title(self) -> String {
        tr(match self {
            // Not in the SwiftUI app's catalog.
            Page::General => return system("General", "通用"),
            Page::Account => "PlayStation Network",
            Page::Picture => "Picture",
            Page::Controller => "Controller",
            Page::Buttons => "Buttons",
            Page::Sound => "Sound",
            Page::Help => "Help",
            Page::Licenses => "Licenses",
        })
    }

    fn symbol(self) -> &'static str {
        match self {
            Page::Account => "playstation.logo",
            Page::General => "gearshape.fill",
            Page::Picture => "sparkles.tv.fill",
            Page::Controller => "gamecontroller.fill",
            Page::Buttons => "circle.grid.cross.fill",
            Page::Sound => "speaker.wave.2.fill",
            Page::Help => "questionmark",
            Page::Licenses => "doc.text.fill",
        }
    }

    /// The tile behind the symbol, in System Settings' own hues (dark).
    fn tint(self) -> Color32 {
        match self {
            Page::Account => Color32::from_rgb(0, 0x70, 0xD1),
            Page::Picture => Color32::from_rgb(10, 132, 255),
            Page::Buttons => Color32::from_rgb(255, 159, 10),
            Page::Sound => Color32::from_rgb(255, 69, 58),
            Page::General | Page::Controller | Page::Help | Page::Licenses => Color32::from_rgb(142, 142, 147),
        }
    }
}

struct Settings {
    window: HostWindow,
    page: Page,
    /// Licenses open in the Licenses page.
    open: HashSet<usize>,
    /// The language this launch shows (`AppLanguage.launched`).
    launched: String,
    /// Buttons: the kind of controller being edited; until one is picked, the connected one's.
    kind: Option<String>,
}

thread_local! {
    static SETTINGS: RefCell<Option<Settings>> = const { RefCell::new(None) };
}

/// Opens Settings, or brings it to the front.
pub fn open(mtm: MainThreadMarker) {
    if super::with(&SETTINGS, |s| s.window.show()).is_some() {
        return;
    }
    // Fixed width as System Settings has; the height is the person's, pages scroll.
    let title = system("Settings", "设置");
    let spec = WindowSpec {
        title: &title,
        size: (720.0, 560.0),
        min: (720.0, 440.0),
        max: Some((720.0, 10_000.0)),
        toolbar: false,
        placement: Placement::Middle,
    };
    let Some(window) = HostWindow::open(mtm, spec, false, super::drawer(&SETTINGS, draw)) else { return };
    // Software Update has no row anymore: a window last left on it opens on Picture.
    let saved = settings::string(settings::SETTINGS_PAGE, "picture");
    let page = Page::ALL.into_iter().find(|p| p.raw() == saved).unwrap_or(Page::Picture);
    window.show();
    SETTINGS.set(Some(Settings { window, page, open: HashSet::new(), launched: settings::language(), kind: None }));
}

/// Sony's sign-in sheet over Settings, after this frame.
fn sign_in() {
    run_on_main(|| {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let window = SETTINGS.with_borrow(|s| s.as_ref().map(|s| s.window.window.clone()));
        if let Some(window) = window {
            crate::mac::psn::sign_in(mtm, &window, redraw);
        }
    });
}

/// Closes Settings, after this frame.
fn close() {
    run_on_main(|| {
        let window = SETTINGS.with_borrow(|s| s.as_ref().map(|s| s.window.window.clone()));
        if let Some(window) = window {
            window.performClose(None);
        }
    });
}

/// Draws again: the account or a check changed outside a frame.
fn redraw() {
    SETTINGS.with_borrow(|s| {
        if let Some(s) = s {
            s.window.redraw();
        }
    });
}

/// `key` was stored: a game being played follows it now.
fn changed(key: &str) {
    // What the pad sends follows at once, a game open or not.
    if key.starts_with("controls.") {
        crate::mac::controller::pad::reload_options();
    }
    let key = key.to_owned();
    run_on_main(move || crate::mac::with_app(|app| app.setting_changed(&key)));
}

/// The Language pop-up's key: kept as Cocoa's own setting (`settings::set_language`).
const LANGUAGE: &str = "language";

/// A pop-up's choice: `set:<key>:<raw>`, or the Streaming Codec's `codec:<name>`.
fn picked(id: &str) {
    if let Some(codec) = id.strip_prefix("codec:") {
        settings::set_bool(settings::H264, codec == "avc");
        settings::set_bool(settings::HDR, codec == "hevcHDR");
        changed(settings::HDR);
    } else if let Some((key, raw)) = id.strip_prefix("set:").and_then(|s| s.split_once(':')) {
        use crate::mac::controller::{buttons, feedback};
        if key == "buttons.kind" {
            SETTINGS.with_borrow_mut(|s| s.as_mut().map(|s| s.kind = Some(raw.to_owned())));
        } else if let Some((kind, button)) = key.strip_prefix("buttons.").and_then(|k| k.split_once('.')) {
            let mut map = buttons::saved(kind);
            map.set(button, raw);
            buttons::save(kind, &map);
            changed(&buttons::key(kind));
        } else if key == "feedback.rumble" {
            feedback::set_level(feedback::HAPTICS, feedback::VIBRATION_STRENGTH, raw);
            return changed(feedback::HAPTICS);
        } else if key == "feedback.triggers" {
            feedback::set_level(feedback::TRIGGERS, feedback::TRIGGER_STRENGTH, raw);
            return changed(feedback::TRIGGERS);
        } else if key == settings::QUALITY {
            settings::set_string(key, raw);
            changed(key);
        } else if key == LANGUAGE {
            settings::set_language(raw);
        } else if key == settings::APPEARANCE {
            settings::set_string(key, raw);
            if let Some(mtm) = MainThreadMarker::new() {
                crate::mac::view::apply_appearance(mtm);
            }
        } else if key == settings::BACKDROP {
            // The main window's next frame takes it, fading in over the old.
            settings::set_string(key, raw);
            crate::mac::library::redraw();
        } else {
            crate::mac::pages::options::store(key, raw);
            changed(key);
        }
    }
    SETTINGS.with_borrow(|s| {
        if let Some(s) = s {
            s.window.redraw();
        }
    });
}

const SIDEBAR: f32 = 180.0;
/// The window's title bar, transparent over the content.
const TITLE_BAR: f32 = 28.0;

fn draw(ui: &mut egui::Ui, s: &mut Settings) {
    let rect = ui.max_rect();
    let painter = ui.painter().clone();
    painter.rect_filled(rect, 0.0, ui::panel());
    let side = Rect::from_min_max(rect.min, pos2(rect.left() + SIDEBAR, rect.bottom()));
    // No dark line down its edge: the two greys meet directly.
    painter.rect_filled(side, 0.0, if light() { Color32::from_rgb(232, 232, 235) } else { Color32::from_rgb(40, 40, 42) });
    sidebar(ui, side, s);

    let detail = Rect::from_min_max(pos2(side.right() + 1.0, rect.top() + TITLE_BAR), rect.max);
    let mut popup = None;
    ui.scope_builder(egui::UiBuilder::new().max_rect(detail), |ui| {
        egui::ScrollArea::vertical().id_salt(s.page.raw()).auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            ui.add_space(12.0);
            let inner = Rect::from_min_size(pos2(ui.max_rect().left() + 20.0, ui.cursor().top()), vec2(ui.available_width() - 40.0, 0.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_max(inner.min, pos2(inner.right(), f32::INFINITY))), |ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                sections::show(ui, s, &mut popup);
            });
        });
    });
    // After the frame: the menu's own run loop draws this window again while it is up.
    if let Some(form::Popup { rows, at }) = popup {
        run_on_main(move || {
            let view = SETTINGS.with_borrow(|s| s.as_ref().and_then(|s| s.window.window.contentView()));
            if let Some(view) = view {
                crate::mac::menubar::pop_up(&view, at, &rows, picked);
            }
        });
    }
}

fn sidebar(ui: &mut egui::Ui, rect: Rect, s: &mut Settings) {
    let painter = ui.painter().clone();
    let mut y = rect.top() + TITLE_BAR + 10.0;
    let row = |y: f32, height: f32| Rect::from_min_size(pos2(rect.left() + 10.0, y), vec2(rect.width() - 20.0, height));
    // The account row, as the Apple Account row is in System Settings.
    // Signed in: the PSN name over "PlayStation Network" (`AccountRow`).
    let (first, second) = match crate::mac::psn::account_shown() {
        Some(Some(name)) => (name, tr("PlayStation Network")),
        Some(None) => (tr("PlayStation Network"), tr("Signed in")),
        None => (tr("Sign In"), tr("with PlayStation Network")),
    };
    let account = row(y, 44.0);
    let pick = |ui: &mut egui::Ui, s: &mut Settings, at: Rect, page: Page| {
        if s.page == page {
            ui.painter().rect_filled(at, 6.0, ui::ACCENT);
        }
        let response = ui.interact(at, egui::Id::unique(("settings page", page.raw())), Sense::click());
        if response.clicked() && s.page != page {
            s.page = page;
            settings::set_string(settings::SETTINGS_PAGE, page.raw());
        }
    };
    pick(ui, s, account, Page::Account);
    let centre = pos2(account.left() + 6.0 + 17.0, account.center().y);
    painter.circle_filled(centre, 17.0, Page::Account.tint());
    ui::paint_symbol(ui, "playstation.logo", 14.0, ui::SYMBOL_SEMIBOLD, centre, Color32::WHITE);
    // White on the chosen row's accent, in either appearance.
    let words = |page: Page| if s.page == page { (Color32::WHITE, Color32::from_white_alpha(170)) } else { (form::label_color(), secondary()) };
    let (name, note) = words(Page::Account);
    let title = ui::text(ui, &first, BODY, SEMIBOLD, name, rect.width() - 80.0);
    let under = ui::text(ui, &second, SUBHEADLINE, 400.0, note, rect.width() - 80.0);
    let top = account.center().y - (title.size().y + 1.0 + under.size().y) / 2.0;
    painter.galley(pos2(centre.x + 27.0, top), title.clone(), Color32::WHITE);
    painter.galley(pos2(centre.x + 27.0, top + title.size().y + 1.0), under, Color32::WHITE);
    y += 44.0 + 12.0;

    for group in [&[Page::General, Page::Picture, Page::Controller, Page::Buttons, Page::Sound][..], &[Page::Help, Page::Licenses]] {
        for &page in group {
            let at = row(y, 28.0);
            pick(ui, s, at, page);
            // `SettingsIcon`: a white symbol on a coloured rounded square.
            let tile = Rect::from_center_size(pos2(at.left() + 6.0 + 11.0, at.center().y), vec2(22.0, 22.0));
            painter.rect_filled(tile, 22.0 * 0.27, page.tint());
            painter.rect_stroke(tile, 22.0 * 0.27, egui::Stroke::new(0.5, Color32::from_white_alpha(56)), egui::StrokeKind::Inside);
            if let Some((texture, size)) = ui::symbol(ui.ctx(), page.symbol(), 13.0, 0.23) {
                // Fitted to a box inside the tile, so wide symbols keep a margin too.
                let fit = (22.0 * 0.62 / size.x).min(22.0 * 0.62 / size.y);
                crate::overlay::parts::icon(&painter, texture, size * fit, tile.center(), Color32::WHITE);
            }
            let color = if s.page == page { Color32::WHITE } else { form::label_color() };
            let words = ui::text(ui, &page.title(), BODY, 400.0, color, rect.width() - 70.0);
            painter.galley(pos2(tile.right() + 8.0, at.center().y - crate::overlay::parts::middle(&words)), words, Color32::WHITE);
            y += 28.0;
        }
        y += 12.0;
    }
}
