//! Where the picture goes in the window: PictureFit.swift's `PictureFit` and
//! `PictureGeometry`, without the pinch (iPad only).

/// The stream's shape.
pub const ASPECT: f64 = 16.0 / 9.0;
/// Safe zoom trims at most 5% of the picture at each edge: console games keep their HUD inside
/// the title-safe area, the inner 90%.
const SAFE_TRIM: f64 = 0.05;

/// `PictureFit`, by its setting's raw value ("fit", "fill", "safeZoom", "16:10", ...).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fit {
    Fit,
    Fill,
    SafeZoom,
    /// A fixed shape: the sides trimmed to it, shown whole.
    Ratio(f64),
}

impl Fit {
    pub fn from_setting(raw: &str) -> Fit {
        match raw {
            "fill" => Fit::Fill,
            "safeZoom" => Fit::SafeZoom,
            "16:9.5" => Fit::Ratio(16.0 / 9.5),
            "16:10" => Fit::Ratio(16.0 / 10.0),
            "4:3" => Fit::Ratio(4.0 / 3.0),
            "5:4" => Fit::Ratio(5.0 / 4.0),
            _ => Fit::Fit,
        }
    }

    /// The shape of the part of the picture kept.
    fn kept_aspect(self) -> f64 {
        match self {
            Fit::Ratio(r) => r,
            _ => ASPECT,
        }
    }
}

/// A rect: x, y, width, height.
pub type Rect = (f64, f64, f64, f64);

/// `pictureRect(in:fit:)`: the whole picture's rect in a view of `size`, centred. In Fill and
/// Safe zoom it hangs over the view's edges; a fixed shape lays out the part kept.
fn picture_rect(size: (f64, f64), fit: Fit) -> Option<Rect> {
    let (w, h) = size;
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let aspect = fit.kept_aspect();
    let (by_width, by_height) = (w / aspect, h);
    let height = match fit {
        Fit::Fill => by_width.max(by_height),
        Fit::SafeZoom => by_width.max(by_height).min(by_width.min(by_height) / (1.0 - 2.0 * SAFE_TRIM)),
        _ => by_width.min(by_height),
    };
    let width = height * aspect;
    Some(((w - width) / 2.0, (h - height) / 2.0, width, height))
}

/// `PictureGeometry.layer`: the drawable's size in pixels, and the part of it on screen in unit
/// coordinates (top left origin) for `contentsRect`.
///
/// Fit takes the view's own shape and the presenter draws the bars: a drawable that covers the
/// screen lets a full-screen window skip the compositor. Otherwise the drawable holds the whole
/// 16:9 picture and the shape only narrows the part shown. `drawable_height` fixes its height in
/// pixels instead (Super Resolution).
pub fn layer(size: (f64, f64), fit: Fit, pixel_scale: f64, drawable_height: Option<f64>) -> Option<((f64, f64), Rect)> {
    let base = picture_rect(size, fit)?;
    if base.2 < 1.0 {
        return None;
    }
    if fit == Fit::Fit && drawable_height.is_none() {
        return Some((((size.0 * pixel_scale).round(), (size.1 * pixel_scale).round()), (0.0, 0.0, 1.0, 1.0)));
    }
    let height = drawable_height.unwrap_or_else(|| (base.3 * pixel_scale).round());
    let drawable = ((height * ASPECT).round(), height);
    // The part of the picture inside the view.
    let (x0, y0) = (base.0.max(0.0), base.1.max(0.0));
    let (x1, y1) = ((base.0 + base.2).min(size.0), (base.1 + base.3).min(size.1));
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    // In the kept part's unit coordinates, then in the whole picture's.
    let kept = fit.kept_aspect() / ASPECT;
    let unit = (
        (1.0 - kept) / 2.0 + (x0 - base.0) / base.2 * kept,
        (y0 - base.1) / base.3,
        (x1 - x0) / base.2 * kept,
        (y1 - y0) / base.3,
    );
    Some((drawable, unit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_takes_the_window_and_the_others_crop_the_picture() {
        // Fit: the drawable is the window's, whatever its shape.
        assert_eq!(layer((1000.0, 1000.0), Fit::Fit, 2.0, None), Some(((2000.0, 2000.0), (0.0, 0.0, 1.0, 1.0))));
        // Fill on a square window: the picture's middle square.
        let ((w, h), (x, y, cw, ch)) = layer((900.0, 900.0), Fit::Fill, 1.0, None).unwrap();
        assert_eq!((w, h), (1600.0, 900.0));
        assert!((x - 0.21875).abs() < 1e-9 && y == 0.0 && (cw - 0.5625).abs() < 1e-9 && ch == 1.0);
        // 4:3 in a 4:3 window: the sides trimmed to 4:3, nothing else.
        let (_, (x, _, cw, _)) = layer((800.0, 600.0), Fit::Ratio(4.0 / 3.0), 1.0, None).unwrap();
        assert!((x - 0.125).abs() < 1e-9 && (cw - 0.75).abs() < 1e-9);
        assert_eq!(Fit::from_setting("16:10"), Fit::Ratio(1.6));
        assert_eq!(layer((0.0, 10.0), Fit::Fit, 1.0, None), None);
        // Super Resolution: a 16:9 drawable of its rows, the whole picture shown.
        assert_eq!(layer((1280.0, 720.0), Fit::Fit, 2.0, Some(2160.0)).map(|l| l.0), Some((3840.0, 2160.0)));
    }
}
