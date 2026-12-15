//! The newest decoded picture, kept so the app can save a still of the stream.
//!
//! The decode callback only retains the frame (one `CVPixelBuffer` at a time, replacing the
//! previous one); nothing is read or encoded until someone asks. Asking reads the IOSurface on
//! the CPU, converts to SDR sRGB the same way the presenter interprets the samples
//! ([`YuvToRgb`] from the stream's colour space and the buffer's range), downscales and encodes
//! a JPEG with ImageIO.
//!
//! HDR (PQ, BT.2020) is tone-mapped: PQ → nits, BT.2020 → BT.709 primaries in linear light,
//! scaled so 203 nits (BT.2408 reference white) is 1.0, then a shoulder on the brightest channel
//! that leaves everything below [`KNEE`] alone and rolls 1000 nits off to full white.

use std::sync::Mutex;

use objc2_core_foundation::{CFData, CFDictionary, CFMutableData, CFNumber, CFRetained, CFString, CFType};
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage, CGImageAlphaInfo,
    kCGColorSpaceSRGB,
};
use objc2_core_video::{
    CVImageBuffer, CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRowOfPlane,
    CVPixelBufferGetHeightOfPlane, CVPixelBufferGetPixelFormatType, CVPixelBufferGetPlaneCount,
    CVPixelBufferGetWidthOfPlane, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
    kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
    kCVPixelFormatType_420YpCbCr10BiPlanarFullRange,
    kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange,
};
use objc2_image_io::{CGImageDestination, kCGImageDestinationLossyCompressionQuality};

use super::lock;
use crate::color::{SDR_DISPLAY_GAMMA, YuvToRgb};
use crate::dedup::Plane;
use crate::{ColorSpace, LastFrame};

/// Longest side of the still, in pixels.
const MAX_SIDE: usize = 1920;
const JPEG_QUALITY: f64 = 0.8;
/// HDR: nits that map to SDR white before the shoulder (BT.2408 HDR reference white).
const REFERENCE_WHITE_NITS: f32 = 203.0;
/// HDR: nits that reach full white; brighter clips. A common HDR10 mastering peak.
const PEAK_NITS: f32 = 1000.0;
/// HDR: linear level (1.0 = reference white) where the shoulder starts.
const KNEE: f32 = 0.75;

/// The newest decoded frame and how to read it. Outlives the sink on purpose: the app asks for
/// the last picture after the session (and its decoder) has ended.
pub(super) struct Newest(Mutex<Kept>);

struct Kept {
    image: Option<CFRetained<CVImageBuffer>>,
    color: ColorSpace,
}

// SAFETY: a decoded `CVPixelBuffer` is a reference-counted CoreFoundation object without thread
// affinity; nothing writes to it after the decoder hands it over, and retain / release are
// thread-safe. It is only reached through the mutex.
unsafe impl Send for Newest {}
// SAFETY: as above.
unsafe impl Sync for Newest {}

impl Newest {
    pub(super) fn new() -> Self {
        Self(Mutex::new(Kept {
            image: None,
            color: ColorSpace::Sdr709,
        }))
    }

    /// Decode callback: keeps `image` in place of the previous frame. A retain and a swap; the
    /// previous frame goes back to the decoder's pool after the lock is released.
    pub(super) fn keep(&self, image: &CVImageBuffer) {
        let image = objc2_core_foundation::Type::retain(image);
        let previous = lock(&self.0).image.replace(image);
        drop(previous);
    }

    /// The newest decoded frame, if any: drawn again when only the overlay changed.
    pub(super) fn image(&self) -> Option<CFRetained<CVImageBuffer>> {
        lock(&self.0).image.clone()
    }

    /// The stream's colour space, from `configure`. A frame of another colour space is dropped
    /// rather than read the wrong way.
    pub(super) fn set_color(&self, color: ColorSpace) {
        let previous = {
            let mut kept = lock(&self.0);
            if kept.color == color {
                return;
            }
            kept.color = color;
            kept.image.take()
        };
        drop(previous);
    }
}

impl LastFrame for Newest {
    fn jpeg(&self) -> Option<Vec<u8>> {
        let (image, color) = {
            let kept = lock(&self.0);
            (kept.image.clone()?, kept.color)
        };
        jpeg(&image, color)
    }
}

/// `image` (a decoder output: NV12 or P010 layout, either range) as an SDR sRGB JPEG.
fn jpeg(image: &CVImageBuffer, color: ColorSpace) -> Option<Vec<u8>> {
    let (rgb, width, height) = to_srgb(image, color)?;
    encode_jpeg(&rgb, width, height)
}

/// Reads and converts the frame: packed 8-bit sRGB, plus its width and height.
fn to_srgb(image: &CVImageBuffer, color: ColorSpace) -> Option<(Vec<u8>, usize, usize)> {
    #[allow(non_upper_case_globals)]
    let (bit_depth, full_range) = match CVPixelBufferGetPixelFormatType(image) {
        kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange => (8, false),
        kCVPixelFormatType_420YpCbCr8BiPlanarFullRange => (8, true),
        kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange => (10, false),
        kCVPixelFormatType_420YpCbCr10BiPlanarFullRange => (10, true),
        _ => return None,
    };
    if CVPixelBufferGetPlaneCount(image) != 2 {
        return None;
    }
    let locked = Locked::new(image)?;
    let luma = locked.plane(0)?;
    let chroma = locked.plane(1)?;
    let wide = bit_depth > 8;
    let matrix = YuvToRgb::new(bit_depth, color, full_range);

    let (w, h) = (luma.width, luma.height);
    let (out_w, out_h) = fit(w, h);
    let mut rgb = Vec::with_capacity(out_w * out_h * 3);
    for oy in 0..out_h {
        let (y0, y1) = span(oy, out_h, h);
        let (cy0, cy1) = half_span(y0, y1, chroma.height);
        for ox in 0..out_w {
            let (x0, x1) = span(ox, out_w, w);
            let (cx0, cx1) = half_span(x0, x1, chroma.width);
            let y = luma.mean(x0..x1, y0..y1, 1, 0, wide);
            let cb = chroma.mean(cx0..cx1, cy0..cy1, 2, 0, wide);
            let cr = chroma.mean(cx0..cx1, cy0..cy1, 2, 1, wide);
            rgb.extend_from_slice(&srgb_pixel(matrix.apply([y, cb, cr]), color));
        }
    }
    Some((rgb, out_w, out_h))
}

/// The output size: the source scaled down so its longest side is at most [`MAX_SIDE`].
fn fit(w: usize, h: usize) -> (usize, usize) {
    let longest = w.max(h);
    if longest <= MAX_SIDE {
        return (w, h);
    }
    let scale = |v: usize| ((v * MAX_SIDE + longest / 2) / longest).max(1);
    (scale(w), scale(h))
}

/// Source samples `[start, end)` that output sample `i` of `n` covers, out of `len`.
fn span(i: usize, n: usize, len: usize) -> (usize, usize) {
    let start = i * len / n;
    (start, ((i + 1) * len / n).max(start + 1))
}

/// The same span on a half-resolution (chroma) plane of `len` samples.
fn half_span(start: usize, end: usize, len: usize) -> (usize, usize) {
    let start = (start / 2).min(len.saturating_sub(1));
    (start, end.div_ceil(2).clamp(start + 1, len.max(start + 1)))
}

/// One gamma- or PQ-encoded R'G'B' value (as [`YuvToRgb`] produces it) as 8-bit sRGB.
fn srgb_pixel(encoded: [f32; 3], color: ColorSpace) -> [u8; 3] {
    let linear = match color {
        ColorSpace::Sdr709 => encoded.map(|v| v.clamp(0.0, 1.0).powf(SDR_DISPLAY_GAMMA)),
        ColorSpace::HdrPq2020 => {
            let nits = encoded.map(|v| pq_to_nits(v.clamp(0.0, 1.0)) / REFERENCE_WHITE_NITS);
            tone_map(bt2020_to_bt709(nits))
        }
    };
    linear.map(|v| (linear_to_srgb(v.clamp(0.0, 1.0)) * 255.0).round() as u8)
}

/// SMPTE ST 2084 EOTF: a PQ signal in `[0, 1]` to absolute luminance in nits.
fn pq_to_nits(e: f32) -> f32 {
    const M1: f32 = 2610.0 / 16384.0;
    const M2: f32 = 2523.0 / 4096.0 * 128.0;
    const C1: f32 = 3424.0 / 4096.0;
    const C2: f32 = 2413.0 / 4096.0 * 32.0;
    const C3: f32 = 2392.0 / 4096.0 * 32.0;
    let p = e.powf(1.0 / M2);
    ((p - C1).max(0.0) / (C2 - C3 * p)).powf(1.0 / M1) * 10_000.0
}

/// Linear BT.2020 RGB to linear BT.709 RGB (ITU-R BT.2087). Out-of-gamut colours go negative
/// and are clipped later.
fn bt2020_to_bt709([r, g, b]: [f32; 3]) -> [f32; 3] {
    [
        1.6605 * r - 0.5876 * g - 0.0728 * b,
        -0.1246 * r + 1.1329 * g - 0.0083 * b,
        -0.0182 * r - 0.1006 * g + 1.1187 * b,
    ]
}

/// Rolls highlights off into `[0, 1]`. Works on the brightest channel and scales all three by
/// the same factor, so hues hold. Below [`KNEE`] nothing changes; above it an extended Reinhard
/// curve with matching slope at the knee reaches 1.0 at [`PEAK_NITS`].
fn tone_map(rgb: [f32; 3]) -> [f32; 3] {
    let rgb = rgb.map(|v| v.max(0.0));
    let max = rgb[0].max(rgb[1]).max(rgb[2]);
    if max <= KNEE {
        return rgb;
    }
    let room = 1.0 - KNEE;
    let e = (max - KNEE) / room;
    let w = (PEAK_NITS / REFERENCE_WHITE_NITS - KNEE) / room;
    let mapped = KNEE + room * e * (1.0 + e / (w * w)) / (1.0 + e);
    rgb.map(|v| v * mapped / max)
}

/// The sRGB OETF.
fn linear_to_srgb(v: f32) -> f32 {
    if v <= 0.003_130_8 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// Packed 8-bit sRGB to a JPEG, through ImageIO.
fn encode_jpeg(rgb: &[u8], width: usize, height: usize) -> Option<Vec<u8>> {
    let provider = CGDataProvider::with_cf_data(Some(&CFData::from_bytes(rgb)))?;
    // SAFETY: CoreGraphics' own name constant, a read-only static.
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
    // SAFETY: `provider` holds `width * height * 3` bytes laid out as described (8 bits per
    // component, 3 components, no alpha, no row padding); `decode` may be null.
    let image = unsafe {
        CGImage::new(
            width,
            height,
            8,
            24,
            width * 3,
            Some(&space),
            CGBitmapInfo(CGImageAlphaInfo::None.0),
            Some(&provider),
            std::ptr::null(),
            false,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }?;
    let out = CFMutableData::new(None, 0)?;
    // SAFETY: a valid mutable data object and a UTI string; one image; no options.
    let dest = unsafe {
        CGImageDestination::with_data(&out, &CFString::from_static_str("public.jpeg"), 1, None)
    }?;
    // SAFETY: ImageIO's own key constant, a read-only static.
    let quality_key = unsafe { kCGImageDestinationLossyCompressionQuality };
    let quality = CFNumber::new_f64(JPEG_QUALITY);
    let properties = CFDictionary::<CFString, CFType>::from_slices(&[quality_key], &[quality.as_ref()]);
    // SAFETY: valid destination and image; the dictionary maps the documented key to a CFNumber.
    let finished = unsafe {
        dest.add_image(&image, Some(properties.as_opaque()));
        dest.finalize()
    };
    finished.then(|| out.to_vec())
}

/// A pixel buffer locked read-only for CPU access; unlocked on drop.
pub(super) struct Locked<'a>(&'a CVImageBuffer);

impl<'a> Locked<'a> {
    pub(super) fn new(image: &'a CVImageBuffer) -> Option<Self> {
        // SAFETY: valid pixel buffer; read-only lock, paired with the unlock in `drop`.
        let status = unsafe { CVPixelBufferLockBaseAddress(image, CVPixelBufferLockFlags::ReadOnly) };
        (status == 0).then_some(Self(image))
    }

    pub(super) fn plane(&self, index: usize) -> Option<Plane<'_>> {
        let base = CVPixelBufferGetBaseAddressOfPlane(self.0, index);
        let stride = CVPixelBufferGetBytesPerRowOfPlane(self.0, index);
        let width = CVPixelBufferGetWidthOfPlane(self.0, index);
        let height = CVPixelBufferGetHeightOfPlane(self.0, index);
        if base.is_null() || width == 0 || height == 0 {
            return None;
        }
        // SAFETY: while the buffer is locked, the plane's base address points to `height` rows
        // of `stride` bytes (CVPixelBuffer.h), and the lock outlives the borrow.
        let bytes = unsafe { std::slice::from_raw_parts(base.cast::<u8>(), stride * height) };
        Some(Plane {
            bytes,
            stride,
            width,
            height,
        })
    }
}

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        // SAFETY: locked read-only in `new`.
        unsafe { CVPixelBufferUnlockBaseAddress(self.0, CVPixelBufferLockFlags::ReadOnly) };
    }
}

impl Plane<'_> {
    /// The mean normalised texel over a block, as the shader would sample it: 8-bit samples over
    /// 255, 16-bit words over 65535. `step` and `offset` pick one component of interleaved
    /// samples (CbCr: step 2, offset 0 for Cb and 1 for Cr).
    fn mean(
        &self,
        xs: std::ops::Range<usize>,
        ys: std::ops::Range<usize>,
        step: usize,
        offset: usize,
        wide: bool,
    ) -> f32 {
        let mut sum = 0u32;
        let count = (xs.len() * ys.len()) as f32;
        for y in ys {
            let row = &self.bytes[y * self.stride..];
            for x in xs.clone() {
                let i = x * step + offset;
                sum += if wide {
                    u32::from(u16::from_le_bytes([row[2 * i], row[2 * i + 1]]))
                } else {
                    u32::from(row[i])
                };
            }
        }
        let one = if wide { 65535.0 } else { 255.0 };
        sum as f32 / count / one
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::NonNull;

    use objc2_core_video::{CVPixelBufferCreate, kCVPixelBufferIOSurfacePropertiesKey};
    use objc2_image_io::CGImageSource;

    /// An IOSurface-backed buffer like the decoder's, every pixel set to one Y'CbCr code.
    fn frame(width: usize, height: usize, fourcc: u32, code: [u16; 3]) -> CFRetained<CVImageBuffer> {
        let surface = CFDictionary::<CFString, CFType>::empty();
        // SAFETY: CoreVideo's own key constant.
        let keys = unsafe { [kCVPixelBufferIOSurfacePropertiesKey] };
        let attrs = CFDictionary::from_slices(&keys, &[surface.as_ref() as &CFType]);
        let mut out: *mut CVImageBuffer = std::ptr::null_mut();
        // SAFETY: valid arguments; `out` receives a +1 buffer.
        let status = unsafe {
            CVPixelBufferCreate(None, width, height, fourcc, Some(attrs.as_opaque()), NonNull::from(&mut out))
        };
        assert_eq!(status, 0, "CVPixelBufferCreate");
        // SAFETY: created above, so we own one reference.
        let image = unsafe { CFRetained::from_raw(NonNull::new(out).unwrap()) };
        let wide = fourcc == kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange
            || fourcc == kCVPixelFormatType_420YpCbCr10BiPlanarFullRange;
        // SAFETY: valid buffer, locked for writing; each plane spans `height * stride` bytes.
        unsafe {
            assert_eq!(CVPixelBufferLockBaseAddress(&image, CVPixelBufferLockFlags::empty()), 0);
            for plane in 0..2 {
                let base = CVPixelBufferGetBaseAddressOfPlane(&image, plane).cast::<u8>();
                let len = CVPixelBufferGetBytesPerRowOfPlane(&image, plane)
                    * CVPixelBufferGetHeightOfPlane(&image, plane);
                let bytes = std::slice::from_raw_parts_mut(base, len);
                let pattern: Vec<u16> = if plane == 0 { vec![code[0]] } else { vec![code[1], code[2]] };
                if wide {
                    for (i, pair) in bytes.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                        pair.copy_from_slice(&(pattern[i % pattern.len()] << 6).to_le_bytes());
                    }
                } else {
                    for (i, b) in bytes.iter_mut().enumerate() {
                        *b = pattern[i % pattern.len()] as u8;
                    }
                }
            }
            CVPixelBufferUnlockBaseAddress(&image, CVPixelBufferLockFlags::empty());
        }
        image
    }

    /// Decodes `jpeg` and returns its size and the R, G, B of its centre pixel.
    fn decode(jpeg: &[u8]) -> (usize, usize, [u8; 3]) {
        // SAFETY: valid data, no options.
        let source = unsafe { CGImageSource::with_data(&CFData::from_bytes(jpeg), None) }.expect("an image source");
        // SAFETY: valid source, first image, no options.
        let image = unsafe { source.image_at_index(0, None) }.expect("a decodable JPEG");
        let (w, h) = (CGImage::width(Some(&image)), CGImage::height(Some(&image)));
        let pixels = CGDataProvider::data(CGImage::data_provider(Some(&image)).as_deref()).unwrap().to_vec();
        let at = (h / 2) * CGImage::bytes_per_row(Some(&image)) + (w / 2) * CGImage::bits_per_pixel(Some(&image)) / 8;
        (w, h, [pixels[at], pixels[at + 1], pixels[at + 2]])
    }

    fn near(actual: [u8; 3], expected: u8, tolerance: u8) -> bool {
        actual.iter().all(|&c| c.abs_diff(expected) <= tolerance)
    }

    /// BT.709 limited-range mid code (Y' 126) is 19% linear on a 2.4 gamma display, 121 in sRGB.
    #[test]
    fn sdr_frame_becomes_a_jpeg_of_the_same_size() {
        let image = frame(1280, 720, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange, [126, 128, 128]);
        let (w, h, centre) = decode(&jpeg(&image, ColorSpace::Sdr709).unwrap());
        assert_eq!((w, h), (1280, 720));
        assert!(near(centre, 121, 3), "{centre:?}");
    }

    /// A 4K HDR10 frame at 18% of reference white (36.5 nits) comes out as sRGB mid-grey (118),
    /// at most 1920 wide; reference white itself stays below full white, with room for
    /// highlights, and 1000 nits reaches it.
    #[test]
    fn hdr_frame_is_tone_mapped_and_downscaled() {
        let pq_code = |nits: f32| {
            // SMPTE ST 2084 inverse EOTF, 10-bit limited range.
            let (m1, m2) = (0.159_301_76_f32, 78.843_75_f32);
            let (c1, c2, c3) = (0.835_937_5_f32, 18.851_563_f32, 18.6875_f32);
            let y = (nits / 10_000.0).powf(m1);
            let e = ((c1 + c2 * y) / (1.0 + c3 * y)).powf(m2);
            64 + (e * 876.0).round() as u16
        };
        let hdr = |nits| {
            let image = frame(3840, 2160, kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange, [pq_code(nits), 512, 512]);
            decode(&jpeg(&image, ColorSpace::HdrPq2020).unwrap())
        };
        let (w, h, grey) = hdr(36.5);
        assert_eq!((w, h), (1920, 1080));
        assert!(near(grey, 118, 4), "{grey:?}");
        let (_, _, white) = hdr(203.0);
        assert!(white.iter().all(|&c| (228..=248).contains(&c)), "{white:?}");
        let (_, _, peak) = hdr(1000.0);
        assert!(near(peak, 255, 1), "{peak:?}");
    }

    #[test]
    fn full_range_and_unknown_formats() {
        let image = frame(64, 36, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange, [255, 128, 128]);
        let (_, _, white) = decode(&jpeg(&image, ColorSpace::Sdr709).unwrap());
        assert!(near(white, 255, 1), "{white:?}");
        let mut out: *mut CVImageBuffer = std::ptr::null_mut();
        // SAFETY: valid arguments; `out` receives a +1 buffer.
        let status = unsafe { CVPixelBufferCreate(None, 8, 8, u32::from_be_bytes(*b"BGRA"), None, NonNull::from(&mut out)) };
        assert_eq!(status, 0);
        // SAFETY: created above, so we own one reference.
        let bgra = unsafe { CFRetained::from_raw(NonNull::new(out).unwrap()) };
        assert!(jpeg(&bgra, ColorSpace::Sdr709).is_none(), "only decoder layouts are read");
    }

    #[test]
    fn kept_frame_is_replaced_and_dropped_on_a_colour_change() {
        let newest = Newest::new();
        assert!(newest.jpeg().is_none(), "nothing before the first frame");
        newest.keep(&frame(64, 36, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange, [16, 128, 128]));
        newest.keep(&frame(64, 36, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange, [235, 128, 128]));
        let (_, _, white) = decode(&newest.jpeg().unwrap());
        assert!(near(white, 255, 1), "the newer frame wins: {white:?}");
        newest.set_color(ColorSpace::HdrPq2020);
        assert!(newest.jpeg().is_none(), "an SDR frame is not read as HDR");
    }

    #[test]
    fn output_fits_the_longest_side() {
        assert_eq!(fit(3840, 2160), (1920, 1080));
        assert_eq!(fit(1920, 1080), (1920, 1080));
        assert_eq!(fit(2560, 1440), (1920, 1080));
        assert_eq!(fit(1080, 2400), (864, 1920));
    }
}
