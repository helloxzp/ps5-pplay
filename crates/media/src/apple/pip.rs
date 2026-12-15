//! Picture in Picture on iPad: a second copy of the stream, decoded and drawn by the system.
//!
//! AVKit's Picture in Picture shows only an `AVPlayerLayer` or an `AVSampleBufferDisplayLayer`,
//! never our `CAMetalLayer`. So while the app has set that layer's renderer ([`set_renderer`]),
//! every sink also hands each compressed frame to it; the system decodes and draws it, and keeps
//! doing so in the background, where our own decoder and Metal may not run. While the sink's
//! own picture is off (`set_presenting(false)`: the app left the screen), the sink feeds only
//! the renderer and skips VideoToolbox altogether.
//!
//! The renderer is process-wide, not per sink: the iPad app plays one stream at a time, and this
//! way the app reaches it without a new `EngineStream` call threaded through engine.

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::{Acquire, Release}};

use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CFBoolean, CFMutableDictionary, CFRetained, CFString, kCFBooleanTrue};
use objc2_core_media::{
    CMBlockBuffer, CMSampleBuffer, CMSampleTimingInfo, CMVideoFormatDescription,
    kCMBlockBufferAssureMemoryNowFlag, kCMSampleAttachmentKey_DisplayImmediately, kCMTimeInvalid,
};

/// An `AVSampleBufferVideoRenderer`, handed between threads. It is an
/// AVQueuedSampleBufferRendering, meant to be fed from a media queue: enqueue and flush may come
/// from different threads. (The layer's own `sampleBufferRenderer` property is nonatomic, so the
/// app reads it on the main thread and passes the renderer.)
struct Renderer(Retained<AnyObject>);
// SAFETY: see above.
unsafe impl Send for Renderer {}

static RENDERER: Mutex<Option<Renderer>> = Mutex::new(None);
/// Bumped on every [`set_renderer`], so sinks notice a change with one atomic load per frame.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Sets the `AVSampleBufferVideoRenderer *` every sink also feeds from now on, or stops that
/// when `renderer` is null. Takes its own reference. Any thread.
///
/// # Safety
///
/// `renderer` is null or points to a live `AVSampleBufferVideoRenderer`.
pub unsafe fn set_renderer(renderer: *mut c_void) {
    // SAFETY: caller contract; `retain` returns None for null.
    let renderer = unsafe { Retained::retain(renderer.cast::<AnyObject>()) }.map(Renderer);
    *super::lock(&RENDERER) = renderer;
    GENERATION.fetch_add(1, Release);
}

/// A sink's end of it: the renderer and whether it can take a frame that isn't an IDR.
#[derive(Default)]
pub(crate) struct Mirror {
    seen: u64,
    renderer: Option<Renderer>,
    /// Waiting for an IDR: frames since the last request, so a lost request is asked again.
    waiting: Option<u32>,
}

/// What one [`Mirror::feed`] did.
#[derive(PartialEq, Eq)]
pub(crate) enum Fed {
    /// A frame went in, or was skipped quietly.
    Frame,
    /// The renderer waits for an IDR: ask the console for one.
    AskIdr,
    /// An IDR went in: the renderer has what it waited for.
    Idr,
}

/// How often (in frames) to ask again for the IDR the renderer waits for.
const ASK_EVERY: u32 = 60;

impl Mirror {
    /// Picks up a renderer set or cleared since the last call. True: there is one to feed.
    pub(crate) fn refresh(&mut self) -> bool {
        let generation = GENERATION.load(Acquire);
        if generation != self.seen {
            self.seen = generation;
            self.renderer = super::lock(&RENDERER).as_ref().map(|r| Renderer(r.0.clone()));
            self.waiting = Some(0);
        }
        self.renderer.is_some()
    }

    /// Hands one converted access unit (length-prefixed NAL units for `desc`) to the renderer.
    pub(crate) fn feed(&mut self, data: &[u8], desc: &CMVideoFormatDescription, irap: bool) -> Fed {
        let Some(renderer) = &self.renderer else { return Fed::Frame };
        let renderer = &*renderer.0;
        if self.waiting.is_none() {
            // SAFETY: plain property reads on a live renderer.
            let (status, needs_flush): (isize, bool) =
                unsafe { (msg_send![renderer, status], msg_send![renderer, requiresFlushToResumeDecoding]) };
            // Failed (AVQueuedSampleBufferRenderingStatusFailed): the system took the decoder
            // away, as when the app leaves the screen without Picture in Picture. A flush resets
            // it, and it starts again at the next IDR. Once per failure, not on every frame.
            if status == 2 || needs_flush {
                // SAFETY: `flush` takes no arguments.
                let () = unsafe { msg_send![renderer, flush] };
                self.waiting = Some(0);
            }
        }
        if let Some(waited) = &mut self.waiting
            && !irap
        {
            *waited += 1;
            return if *waited % ASK_EVERY == 1 { Fed::AskIdr } else { Fed::Frame };
        }
        let Some(sample) = copy_sample(data, desc) else {
            self.waiting = Some(0);
            return Fed::AskIdr;
        };
        self.waiting = None;
        // SAFETY: a ready, valid sample buffer for this renderer.
        let () = unsafe { msg_send![renderer, enqueueSampleBuffer: &*sample] };
        if irap { Fed::Idr } else { Fed::Frame }
    }
}

/// A sample buffer around a copy of `data`, to be shown as soon as it is decoded. A copy, not the
/// sink's pooled buffer: the layer may hold samples for a while, and the pool is sized for
/// VideoToolbox alone.
fn copy_sample(data: &[u8], desc: &CMVideoFormatDescription) -> Option<CFRetained<CMSampleBuffer>> {
    let len = data.len();
    let mut block: *mut CMBlockBuffer = ptr::null_mut();
    // SAFETY: null memory block with the default allocator: CoreMedia allocates `len` bytes now
    // (AssureMemoryNow), owned by the block buffer.
    let status = unsafe {
        CMBlockBuffer::create_with_memory_block(
            None,
            ptr::null_mut(),
            len,
            None,
            ptr::null(),
            0,
            len,
            kCMBlockBufferAssureMemoryNowFlag,
            NonNull::from(&mut block),
        )
    };
    // SAFETY: a Create function returned it, so we own one reference.
    let block = unsafe { CFRetained::from_raw(NonNull::new(block).filter(|_| status == 0)?) };
    let source = NonNull::new(data.as_ptr().cast_mut())?.cast::<c_void>();
    // SAFETY: `source` holds `len` bytes; the block buffer has exactly `len` bytes of its own.
    if unsafe { CMBlockBuffer::replace_data_bytes(source, &block, 0, len) } != 0 {
        return None;
    }
    // SAFETY: reading CoreMedia's constants.
    let invalid = unsafe { kCMTimeInvalid };
    let timing = CMSampleTimingInfo { duration: invalid, presentationTimeStamp: invalid, decodeTimeStamp: invalid };
    let mut sample: *mut CMSampleBuffer = ptr::null_mut();
    // SAFETY: one sample, one timing entry, one size entry, all valid for the call.
    let status = unsafe {
        CMSampleBuffer::create_ready(None, Some(&block), Some(desc), 1, 1, &timing, 1, &len, NonNull::from(&mut sample))
    };
    // SAFETY: as above.
    let sample = unsafe { CFRetained::from_raw(NonNull::new(sample).filter(|_| status == 0)?) };
    // With no timestamps, the layer is told to show each picture at once (CMSampleBuffer.h:
    // sample attachments go through this array, one mutable dictionary per sample).
    // SAFETY: valid sample; `true` creates the array.
    let attachments = unsafe { sample.sample_attachments_array(true) }?;
    // SAFETY: index 0 exists (one sample) and is a CFMutableDictionary by the call's contract.
    unsafe {
        let dict = attachments.value_at_index(0).cast::<CFMutableDictionary>().as_ref()?;
        let key: &CFString = kCMSampleAttachmentKey_DisplayImmediately;
        let value: &CFBoolean = kCFBooleanTrue?;
        CFMutableDictionary::set_value(Some(dict), ptr::from_ref(key).cast(), ptr::from_ref(value).cast());
    }
    Some(sample)
}
