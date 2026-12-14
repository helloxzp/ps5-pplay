//! About PPLAY: a small window of the app's own, dark as the others and with no title bar
//! strip: the icon, the name, the version.

use std::cell::RefCell;

use egui::{Color32, Rect, pos2, vec2};
use objc2::MainThreadMarker;

use super::host::HostWindow;
use super::ui::{self, BOLD, CALLOUT, SECONDARY};
use crate::tr::{APP_NAME, system};

const SIZE: (f64, f64) = (280.0, 240.0);
const ICON: f32 = 96.0;

thread_local! {
    static ABOUT: RefCell<Option<HostWindow>> = const { RefCell::new(None) };
}

/// Opens About, or brings it to the front.
pub(super) fn open(mtm: MainThreadMarker) {
    if ABOUT.with_borrow(|w| w.as_ref().map(HostWindow::show).is_some()) {
        return;
    }
    let title = system("About PPLAY", "关于 PPLAY");
    let Some(window) = HostWindow::open(mtm, &title, SIZE, SIZE, false, false, Box::new(draw)) else { return };
    window.window.setContentMaxSize(objc2_core_foundation::CGSize::new(SIZE.0, SIZE.1));
    window.show();
    ABOUT.set(Some(window));
}

fn draw(ui: &mut egui::Ui) {
    let rect = ui.max_rect();
    let painter = ui.painter().clone();
    painter.rect_filled(rect, 0.0, Color32::from_rgb(30, 30, 30));
    let x = rect.center().x;
    let mut y = rect.top() + 36.0;
    if let Some(texture) = icon(ui.ctx()) {
        let at = Rect::from_min_size(pos2(x - ICON / 2.0, y), vec2(ICON, ICON));
        painter.image(texture, at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }
    y += ICON + 14.0;
    let name = ui::galley(ui, APP_NAME, 20.0, BOLD, Color32::WHITE, rect.width());
    ui::centred(&painter, &name, x, y);
    y += name.size().y + 6.0;
    // The version alone, not the build number after it as AppKit's panel had.
    let version = system("Version %@", "版本 %@").replace("%@", env!("CARGO_PKG_VERSION"));
    let version = ui::galley(ui, &version, CALLOUT, 400.0, SECONDARY, rect.width());
    ui::centred(&painter, &version, x, y);
}

/// The app's icon as a texture, made once.
fn icon(ctx: &egui::Context) -> Option<egui::TextureId> {
    let id = egui::Id::unique("about.icon");
    if let Some(texture) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(texture.id());
    }
    let image = super::symbols::app_icon(f64::from(ICON))?;
    let color = egui::ColorImage::from_rgba_premultiplied(image.size, &image.rgba);
    let texture = ctx.load_texture("app icon", color, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
    Some(texture.id())
}
