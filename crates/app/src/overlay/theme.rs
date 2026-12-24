//! The system's colours, type sizes and weights, one place for the stream screen and the Mac's
//! windows; a control keeps only the sizes that are its own.
//!
//! The functions are for windows that come in light and dark. They answer for the dark unless
//! the window being drawn says otherwise ([`set_light`], around each of its passes): everything
//! over a game, drawn on other threads or without asking, stays dark.

use std::cell::Cell;

use egui::Color32;

/// The Mac's text styles: `.title3`, `.body` (and, semibold, `.headline`), `.callout`,
/// `.subheadline`, `.footnote` (and `.caption`).
pub(crate) const TITLE3: f32 = 15.0;
pub(crate) const BODY: f32 = 13.0;
pub(crate) const CALLOUT: f32 = 12.0;
pub(crate) const SUBHEADLINE: f32 = 11.0;
pub(crate) const FOOTNOTE: f32 = 10.0;
/// On SF's weight axis.
pub(crate) const MEDIUM: f32 = 510.0;
pub(crate) const SEMIBOLD: f32 = 590.0;
pub(crate) const BOLD: f32 = 700.0;

/// The accent, blue.
pub(crate) const ACCENT: Color32 = Color32::from_rgb(10, 132, 255);
/// The system's red, for what needs attention.
pub(crate) const RED: Color32 = Color32::from_rgb(255, 69, 58);
/// SwiftUI's `.secondary` on the dark; [`secondary`] where it may be light.
pub(crate) const SECONDARY: Color32 = Color32::from_rgba_premultiplied(153, 153, 153, 153);

thread_local! {
    static LIGHT: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn set_light(on: bool) {
    LIGHT.set(on);
}

pub(crate) fn light() -> bool {
    LIGHT.get()
}

fn pick(dark: Color32, light: Color32) -> Color32 {
    if LIGHT.get() { light } else { dark }
}

/// Words and symbols.
pub(crate) fn ink() -> Color32 {
    pick(Color32::WHITE, Color32::BLACK)
}

/// Words and symbols on a fill of [`ink`].
pub(crate) fn on_ink() -> Color32 {
    pick(Color32::BLACK, Color32::WHITE)
}

/// SwiftUI's `.secondary`.
pub(crate) fn secondary() -> Color32 {
    pick(SECONDARY, Color32::from_black_alpha(145))
}

/// A thin layer of white over the dark, or of black over the light: buttons, cards, hairlines.
pub(crate) fn wash(alpha: u8) -> Color32 {
    pick(Color32::from_white_alpha(alpha), Color32::from_black_alpha((f32::from(alpha) * 0.8) as u8))
}

/// What lies over a window: a sheet, a menu.
pub(crate) fn raised() -> Color32 {
    pick(Color32::from_rgb(40, 40, 42), Color32::from_rgb(250, 250, 251))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_stand_out_from_what_is_under_them_either_way() {
        for on in [false, true] {
            set_light(on);
            let gap = |a: Color32, b: Color32| (i32::from(a.g()) - i32::from(b.g())).abs();
            assert!(gap(ink(), raised()) > 180 && gap(on_ink(), ink()) > 180, "light: {on}");
            assert_eq!(light(), on);
        }
        set_light(false);
    }
}
