//! SF Symbols for the overlay, drawn by AppKit into RGBA and handed to rp-media by name.

use std::collections::HashSet;
use std::ffi::c_void;
use std::ptr::NonNull;

use objc2_app_kit::{NSColor, NSFontWeightSemibold, NSGraphicsContext, NSImage, NSImageSymbolConfiguration};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGBitmapContextCreate, CGBitmapContextGetData, CGColorSpace, CGImageAlphaInfo, kCGColorSpaceSRGB};
use objc2_foundation::{NSArray, NSString};

/// Drawn for the sharpest screen: a smaller one gets it scaled down.
const SCALE: f64 = 2.0;
/// `.body` on the Mac.
const POINT_SIZE: f64 = 13.0;

thread_local! {
    static SENT: std::cell::RefCell<HashSet<String>> = std::cell::RefCell::new(HashSet::new());
}

/// Hands rp-media each of `names` it doesn't have yet. Main thread.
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
    raster(&symbol, size)
}

/// The app's icon, `points` square.
pub(in crate::mac) fn app_icon(points: f64) -> Option<crate::overlay::link::Image> {
    let mtm = objc2::MainThreadMarker::new()?;
    let icon = objc2_app_kit::NSApplication::sharedApplication(mtm).applicationIconImage()?;
    raster(&icon, CGSize::new(points, points))
}

/// `image` drawn `size` points large, at [`SCALE`] pixels a point.
fn raster(symbol: &NSImage, size: CGSize) -> Option<crate::overlay::link::Image> {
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
        symbol.drawInRect(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width as f64, height as f64)));
        NSGraphicsContext::restoreGraphicsState_class();
        let data: NonNull<c_void> = NonNull::new(CGBitmapContextGetData(Some(&context)))?;
        // A bitmap context keeps its top row first.
        let rgba = std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), width * height * 4).to_vec();
        Some(crate::overlay::link::Image { size: [width, height], scale: SCALE as f32, rgba })
    }
}
