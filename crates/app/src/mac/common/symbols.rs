//! SF Symbols for the overlay, drawn by AppKit into RGBA and handed to media by name.

use std::collections::HashSet;
use std::ffi::c_void;
use std::ptr::NonNull;

use objc2::AnyThread as _;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSColor, NSBitmapImageFileType, NSBitmapImageRep, NSCompositingOperation, NSFontWeightSemibold, NSGraphicsContext, NSImageCompressionFactor, NSImageInterpolation, NSImage, NSImageSymbolConfiguration};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGBitmapContextCreate, CGBitmapContextCreateImage, CGBitmapContextGetData, CGColorSpace, CGImageAlphaInfo, kCGColorSpaceSRGB};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};

/// Drawn for the sharpest screen: a smaller one gets it scaled down.
const SCALE: f64 = 2.0;
/// `.body` on the Mac.
const POINT_SIZE: f64 = 13.0;

thread_local! {
    static SENT: std::cell::RefCell<HashSet<String>> = std::cell::RefCell::new(HashSet::new());
}

/// Hands media each of `names` it doesn't have yet. Main thread.
pub fn ensure<'a>(names: impl IntoIterator<Item = &'a str>) {
    for name in names {
        if SENT.with_borrow(|s| s.contains(name)) {
            continue;
        }
        if let Some(image) = render(name) {
            crate::overlay::link::set_image(name.to_owned(), image);
            SENT.with_borrow_mut(|s| s.insert(name.to_owned()));
        }
    }
}

/// `name` at `.body` semibold in white, as premultiplied RGBA rows from the top.
fn render(name: &str) -> Option<crate::overlay::link::Image> {
    // SAFETY: AppKit's constant.
    sized(name, POINT_SIZE, unsafe { NSFontWeightSemibold })
}

/// `name` at `points` and `weight` (an `NSFontWeight`) in white, as `render`. `wifi@0.66` is
/// `wifi` with its variable value at 0.66 (`Image(systemName:variableValue:)`): the bars past
/// it drawn faint.
pub(in crate::mac) fn sized(name: &str, points: f64, weight: f64) -> Option<crate::overlay::link::Image> {
    let (name, value) = match name.split_once('@') {
        Some((n, v)) => (n, v.parse::<f64>().ok()),
        None => (name, None),
    };
    let symbol = match value {
        Some(v) => NSImage::imageWithSystemSymbolName_variableValue_accessibilityDescription(&NSString::from_str(name), v, None)?,
        None => NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)?,
    };
    let white = NSColor::whiteColor();
    let config = NSImageSymbolConfiguration::configurationWithPointSize_weight(points, weight).configurationByApplyingConfiguration(
        &NSImageSymbolConfiguration::configurationWithPaletteColors(&NSArray::from_retained_slice(&[white])),
    );
    let symbol = symbol.imageWithSymbolConfiguration(&config)?;
    let size = symbol.size();
    raster(&symbol, CGRect::ZERO, size)
}

/// The app's icon, `points` square.
pub(in crate::mac) fn app_icon(points: f64) -> Option<crate::overlay::link::Image> {
    let mtm = objc2::MainThreadMarker::new()?;
    let icon = objc2_app_kit::NSApplication::sharedApplication(mtm).applicationIconImage()?;
    raster(&icon, CGRect::ZERO, CGSize::new(points, points))
}

/// `part` (0 to 1 of its width and height, from the top left) of the picture in the file at `path`,
/// in any format the system reads, its longest side at most `most` pixels.
pub(in crate::mac) fn picture(path: &std::path::Path, most: f64, part: egui::Rect) -> Option<crate::overlay::link::Image> {
    let image = NSImage::initWithContentsOfFile(NSImage::alloc(), &NSString::from_str(path.to_str()?))?;
    // Its size in points follows the file's dots per inch: the pixels say how large it is.
    let pixels = image.representations().iter().map(|r| r.pixelsWide().max(r.pixelsHigh())).max()? as f64;
    let whole = image.size();
    let (width, height) = (whole.width * f64::from(part.width()), whole.height * f64::from(part.height()));
    // AppKit counts from the bottom left.
    let from = CGRect::new(CGPoint::new(whole.width * f64::from(part.left()), whole.height * f64::from(1.0 - part.bottom())), CGSize::new(width, height));
    // Pixels a point of the image, or fewer where the part would come out past `most`.
    let dense = pixels / whole.width.max(whole.height).max(1.0);
    let scale = dense.min(most / width.max(height).max(1.0)) / SCALE;
    raster(&image, from, CGSize::new(width * scale, height * scale))
}

/// `image` as a JPEG file's bytes, close to what it was. What is see-through comes out on black.
pub(in crate::mac) fn jpeg(image: &crate::overlay::link::Image) -> Option<Vec<u8>> {
    let [width, height] = image.size;
    let mut rgba = image.rgba.clone();
    if width == 0 || rgba.len() < width * height * 4 {
        return None;
    }
    // SAFETY: the context draws in `rgba`, which holds its rows and outlives it; AppKit's constant.
    unsafe {
        let space = CGColorSpace::with_name(Some(kCGColorSpaceSRGB))?;
        let context = CGBitmapContextCreate(rgba.as_mut_ptr().cast(), width, height, 8, width * 4, Some(&space), CGImageAlphaInfo::PremultipliedLast.0)?;
        let picture = CGBitmapContextCreateImage(Some(&context))?;
        let file = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &picture);
        let quality: &AnyObject = &NSNumber::new_f64(0.92);
        let bytes = file.representationUsingType_properties(NSBitmapImageFileType::JPEG, &NSDictionary::from_slices(&[NSImageCompressionFactor], &[quality]))?;
        Some(bytes.to_vec())
    }
}

/// All of `image`, a pixel for each of its points.
pub(in crate::mac) fn whole(image: &NSImage) -> Option<crate::overlay::link::Image> {
    let size = image.size();
    raster(image, CGRect::ZERO, CGSize::new(size.width / SCALE, size.height / SCALE))
}

/// `from` of `image` (all of it when zero) drawn `size` points large, at [`SCALE`] pixels a point.
fn raster(symbol: &NSImage, from: CGRect, size: CGSize) -> Option<crate::overlay::link::Image> {
    // SAFETY: plain CoreGraphics and AppKit calls with valid arguments, on the main thread.
    unsafe {
        let (width, height) = ((size.width * SCALE).ceil() as usize, (size.height * SCALE).ceil() as usize);
        if width == 0 || height == 0 {
            return None;
        }
        let space = CGColorSpace::with_name(Some(kCGColorSpaceSRGB))?;
        let context = CGBitmapContextCreate(
            std::ptr::null_mut(),
            width,
            height,
            8,
            width * 4,
            Some(&space),
            CGImageAlphaInfo::PremultipliedLast.0,
        )?;
        let graphics = NSGraphicsContext::graphicsContextWithCGContext_flipped(&context, false);
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&graphics));
        // A photo made smaller keeps its detail.
        graphics.setImageInterpolation(NSImageInterpolation::High);
        let all = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width as f64, height as f64));
        symbol.drawInRect_fromRect_operation_fraction(all, from, NSCompositingOperation::SourceOver, 1.0);
        NSGraphicsContext::restoreGraphicsState_class();
        let data: NonNull<c_void> = NonNull::new(CGBitmapContextGetData(Some(&context)))?;
        // A bitmap context keeps its top row first.
        let rgba = std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), width * height * 4).to_vec();
        Some(crate::overlay::link::Image { size: [width, height], scale: SCALE as f32, rgba })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_part_of_a_picture_is_the_part_seen_there() {
        // Four pixels across and two down, a bitmap file's rows from the bottom: blue at the top
        // left, green at the top right, red under the one and white under the other.
        let (red, white, blue, green) = ([0u8, 0, 255], [255u8; 3], [255u8, 0, 0], [0u8, 255, 0]);
        let mut file = Vec::from(*b"BM");
        for n in [54 + 24u32, 0, 54, 40, 4, 2, 1 | 24 << 16, 0, 24, 2835, 2835, 0, 0] {
            file.extend(n.to_le_bytes());
        }
        file.extend([red, red, white, white, blue, blue, green, green].concat());
        let path = std::env::temp_dir().join(format!("pplay-part-{}.bmp", std::process::id()));
        std::fs::write(&path, file).unwrap();
        let seen = |x: f32, y: f32| {
            let part = egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(0.5, 0.5));
            let p = super::picture(&path, 100.0, part).unwrap();
            assert_eq!(p.size, [2, 1], "as many pixels as the part has");
            [p.rgba[0] > 128, p.rgba[1] > 128, p.rgba[2] > 128]
        };
        assert_eq!(seen(0.0, 0.0), [false, false, true]);
        assert_eq!(seen(0.5, 0.0), [false, true, false]);
        assert_eq!(seen(0.0, 0.5), [true, false, false]);
        assert_eq!(seen(0.5, 0.5), [true; 3]);
        // Kept as a JPEG it is the same picture: its bottom right, white, alone.
        let part = egui::Rect::from_min_size(egui::pos2(0.5, 0.5), egui::vec2(0.5, 0.5));
        std::fs::write(&path, super::jpeg(&super::picture(&path, 100.0, part).unwrap()).unwrap()).unwrap();
        let again = super::picture(&path, 100.0, crate::mac::gloss::ALL).unwrap();
        assert!(again.size == [2, 1] && again.rgba.iter().all(|c| *c > 240), "{:?} {:?}", again.size, again.rgba);
        std::fs::write(&path, "no picture").unwrap();
        assert!(super::picture(&path, 100.0, crate::mac::gloss::ALL).is_none());
        std::fs::remove_file(&path).unwrap();
    }
}
