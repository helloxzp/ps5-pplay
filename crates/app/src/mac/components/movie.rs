//! A film as the main window's backdrop: played round and round without sound, its frames handed
//! to the backdrop's shader (`gloss`) as textures, with no copy of them made.

use std::collections::VecDeque;
use std::path::Path;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{AnyThread as _, MainThreadMarker};
use objc2_app_kit::NSImage;
use objc2_av_foundation::{
    AVAsset, AVAssetImageGenerator, AVMediaTypeVideo, AVPlayer, AVPlayerActionAtItemEnd, AVPlayerItem, AVPlayerItemVideoOutput, AVURLAsset, AVVideoComposition,
};
use objc2_core_foundation::CGSize;
use objc2_core_media::CMTime;
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetHeight, CVPixelBufferGetIOSurface, CVPixelBufferGetWidth, kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferMetalCompatibilityKey,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use objc2_metal::{MTLDevice, MTLPixelFormat, MTLTexture, MTLTextureDescriptor, MTLTextureUsage};
use objc2_quartz_core::CACurrentMediaTime;

type Texture = Retained<ProtocolObject<dyn MTLTexture>>;

/// Frames held on to: the GPU may still be drawing from the last two.
const HELD: usize = 3;
/// It starts again this close to its end, in seconds: the last frame's time is short of it.
const END: f64 = 0.04;

pub struct Movie {
    player: Retained<AVPlayer>,
    output: Retained<AVPlayerItemVideoOutput>,
    frames: VecDeque<(Texture, Option<Retained<CVPixelBuffer>>)>,
    /// Seconds.
    length: f64,
    /// A frame's width over its height, the right way up.
    pub shape: f32,
    playing: bool,
}

/// The film at `path`, if the system plays it.
// Its tracks are asked for at once, which waits on the file: a local one, and small to look into.
#[allow(deprecated)]
fn asset(path: &Path) -> Option<Retained<AVURLAsset>> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(path.to_str()?));
    // SAFETY: plain calls; AVFoundation's constant is there on every system this runs on.
    unsafe {
        let asset = AVURLAsset::URLAssetWithURL_options(&url, None);
        (!asset.tracksWithMediaType(AVMediaTypeVideo?).is_empty()).then_some(asset)
    }
}

/// A frame from early in the film at `path`, its longest side at most `most` pixels.
pub fn still(path: &Path, most: f64) -> Option<crate::overlay::link::Image> {
    frame_of(&*asset(path)?, most, 0.1)
}

/// The frame `along` (0 to 1) of the way through `asset`.
fn frame_of(asset: &AVAsset, most: f64, along: f64) -> Option<crate::overlay::link::Image> {
    // SAFETY: plain calls on a live asset; no actual time asked for.
    let frame = unsafe {
        let generator = AVAssetImageGenerator::assetImageGeneratorWithAsset(asset);
        generator.setAppliesPreferredTrackTransform(true);
        generator.setMaximumSize(CGSize::new(most, most));
        let at = CMTime::with_seconds(asset.duration().seconds() * along, 600);
        #[allow(deprecated)]
        generator.copyCGImageAtTime_actualTime_error(at, std::ptr::null_mut()).ok()?
    };
    crate::mac::symbols::whole(&NSImage::initWithCGImage_size(NSImage::alloc(), &frame, CGSize::ZERO))
}

impl Movie {
    #[allow(deprecated)]
    pub fn open(path: &Path, device: &ProtocolObject<dyn MTLDevice>, mtm: MainThreadMarker) -> Option<Movie> {
        let asset = asset(path)?;
        // Until the player has its first frame, and while nothing plays.
        let poster = frame_of(&asset, 1920.0, 0.0)?;
        let shape = poster.size[0] as f32 / poster.size[1] as f32;
        let first = super::gloss::texture(device, poster.size, &poster.rgba)?;
        // SAFETY: plain AVFoundation calls on the main thread; the attributes are CoreVideo's keys
        // with values of the types they take.
        unsafe {
            let turn = asset.tracksWithMediaType(AVMediaTypeVideo?).firstObject()?.preferredTransform();
            let item = AVPlayerItem::playerItemWithAsset(&asset, mtm);
            // Filmed on its side: the output gives frames as stored, unless a composition turns them.
            if (turn.a, turn.b, turn.c, turn.d) != (1.0, 0.0, 0.0, 1.0) {
                item.setVideoComposition(Some(&AVVideoComposition::videoCompositionWithPropertiesOfAsset(&asset)));
            }
            let key = |k: &'static objc2_core_foundation::CFString| -> &NSString { k.as_ref() };
            let (format, yes) = (NSNumber::new_u32(kCVPixelFormatType_32BGRA), NSNumber::new_bool(true));
            let surface: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::new();
            let values: [&AnyObject; 3] = [&format, &yes, &surface];
            let attributes = NSDictionary::from_slices(
                &[key(kCVPixelBufferPixelFormatTypeKey), key(kCVPixelBufferMetalCompatibilityKey), key(kCVPixelBufferIOSurfacePropertiesKey)],
                &values,
            );
            let output = AVPlayerItemVideoOutput::initWithPixelBufferAttributes(AVPlayerItemVideoOutput::alloc(), Some(&attributes));
            item.addOutput(&output);
            let player = AVPlayer::playerWithPlayerItem(Some(&item), mtm);
            player.setMuted(true);
            player.setActionAtItemEnd(AVPlayerActionAtItemEnd::None);
            // A backdrop is no reason to keep the display on.
            player.setPreventsDisplaySleepDuringVideoPlayback(false);
            Some(Movie { player, output, frames: VecDeque::from([(first, None)]), length: asset.duration().seconds(), shape, playing: false })
        }
    }

    /// Plays on, or rests where it is.
    pub fn play(&mut self, on: bool) {
        if on != self.playing {
            self.playing = on;
            // SAFETY: plain calls on the main thread.
            unsafe { if on { self.player.play() } else { self.player.pause() } };
        }
    }

    /// The frame to show now.
    pub fn frame(&mut self, device: &ProtocolObject<dyn MTLDevice>) -> &Texture {
        // SAFETY: plain calls on the main thread; no display time asked for.
        unsafe {
            if self.playing && self.player.currentTime().seconds() >= self.length - END {
                let start = CMTime::with_seconds(0.0, 600);
                self.player.seekToTime_toleranceBefore_toleranceAfter(start, start, start);
            }
            let now = self.output.itemTimeForHostTime(CACurrentMediaTime());
            if self.output.hasNewPixelBufferForItemTime(now)
                && let Some(buffer) = self.output.copyPixelBufferForItemTime_itemTimeForDisplay(now, std::ptr::null_mut())
                && let Some(texture) = on_surface(device, &buffer)
            {
                self.frames.push_back((texture, Some(buffer)));
                if self.frames.len() > HELD {
                    self.frames.pop_front();
                }
            }
        }
        // Never empty: it starts with the poster, and one goes only as another comes.
        &self.frames[self.frames.len() - 1].0
    }
}

/// `buffer`'s own memory as a texture.
fn on_surface(device: &ProtocolObject<dyn MTLDevice>, buffer: &CVPixelBuffer) -> Option<Texture> {
    let surface = CVPixelBufferGetIOSurface(Some(buffer))?;
    // SAFETY: a 2D descriptor of the buffer's own size.
    let descriptor = unsafe {
        MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(MTLPixelFormat::BGRA8Unorm, CVPixelBufferGetWidth(buffer), CVPixelBufferGetHeight(buffer), false)
    };
    descriptor.setUsage(MTLTextureUsage::ShaderRead);
    device.newTextureWithDescriptor_iosurface_plane(&descriptor, &surface, 0)
}
