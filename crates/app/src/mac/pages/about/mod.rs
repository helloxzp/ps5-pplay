//! About PPLAY: a small window of the app's own, dark as the others and with no title bar
//! strip: the icon, the name, the version.

use std::cell::RefCell;

use egui::{Color32, Rect, pos2, vec2};
use objc2::MainThreadMarker;

use crate::mac::host::{HostWindow, Placement, WindowSpec};
use crate::mac::ui::{self, BOLD, CALLOUT};
use crate::overlay::parts::WHOLE;
use crate::overlay::theme::{ink, secondary};
use crate::tr::{APP_NAME, system};

const SIZE: (f64, f64) = (280.0, 240.0);
const ICON: f32 = 96.0;

thread_local! {
    static ABOUT: RefCell<Option<HostWindow>> = const { RefCell::new(None) };
}

/// Opens About, or brings it to the front.
pub fn open(mtm: MainThreadMarker) {
    if super::with(&ABOUT, |w| w.show()).is_some() {
        return;
    }
    let title = system("About PPLAY", "关于 PPLAY");
    let spec = WindowSpec { title: &title, size: SIZE, min: SIZE, max: Some(SIZE), toolbar: false, placement: Placement::Middle };
    let Some(window) = HostWindow::open(mtm, spec, false, Box::new(draw)) else { return };
    window.show();
    ABOUT.set(Some(window));
}

fn draw(ui: &mut egui::Ui) {
    let rect = ui.max_rect();
    let painter = ui.painter().clone();
    painter.rect_filled(rect, 0.0, ui::panel());
    let x = rect.center().x;
    let mut y = rect.top() + 36.0;
    if let Some(texture) = icon(ui.ctx()) {
        let at = Rect::from_min_size(pos2(x - ICON / 2.0, y), vec2(ICON, ICON));
        painter.image(texture, at, WHOLE, Color32::WHITE);
    }
    y += ICON + 14.0;
    let name = ui::galley(ui, APP_NAME, 20.0, BOLD, ink(), rect.width());
    ui::centred(&painter, &name, x, y);
    y += name.size().y + 6.0;
    // The version alone, not the build number after it as AppKit's panel had.
    let version = system("Version %@", "版本 %@").replace("%@", env!("CARGO_PKG_VERSION"));
    let version = ui::galley(ui, &version, CALLOUT, 400.0, secondary(), rect.width());
    ui::centred(&painter, &version, x, y);
}

/// The app's icon as a texture, made once.
fn icon(ctx: &egui::Context) -> Option<egui::TextureId> {
    let id = egui::Id::unique("about.icon");
    if let Some(texture) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(texture.id());
    }
    let image = crate::mac::symbols::app_icon(f64::from(ICON))?;
    let color = egui::ColorImage::from_rgba_premultiplied(image.size, &image.rgba);
    let texture = ctx.load_texture("app icon", color, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
    Some(texture.id())
}
