//! Metal presenter: wraps the decoder's IOSurface planes as textures and draws them into a
//! `CAMetalLayer` drawable. See the parent module for the threading model.

use std::cell::Cell;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, TryLockError, Weak};
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, Message as _, define_class, msg_send};
use objc2_core_foundation::{CFRetained, CFString};
use objc2_core_graphics::{
    CGColorSpace, kCGColorSpaceAdobeRGB1998, kCGColorSpaceDisplayP3, kCGColorSpaceITUR_709,
    kCGColorSpaceITUR_2020_sRGBGamma, kCGColorSpaceITUR_2100_PQ, kCGColorSpaceSRGB,
};
use objc2_core_video::{
    CVImageBuffer, CVMetalTexture, CVMetalTextureCache, CVMetalTextureGetTexture,
    CVPixelBufferGetHeightOfPlane, CVPixelBufferGetWidthOfPlane,
};
use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSNumber, NSRunLoop, NSString, ns_string};
use objc2_metal::{
    MTLClearColor, MTLCommandBuffer, MTLCommandEncoder, MTLCommandQueue,
    MTLCreateSystemDefaultDevice, MTLDevice, MTLDrawable, MTLLibrary, MTLLoadAction,
    MTLPixelFormat, MTLPrimitiveType, MTLRenderCommandEncoder, MTLRenderPassDescriptor,
    MTLRenderPipelineDescriptor, MTLRenderPipelineState, MTLSharedEvent, MTLStorageMode,
    MTLStoreAction, MTLTexture, MTLTextureDescriptor, MTLTextureUsage, MTLViewport,
};
use objc2_metal_fx::{
    MTLFXSpatialScaler, MTLFXSpatialScalerBase, MTLFXSpatialScalerColorProcessingMode,
    MTLFXSpatialScalerDescriptor,
};
use objc2_quartz_core::{
    CACurrentMediaTime, CAEDRMetadata, CAFrameRateRange, CAMetalDisplayLink,
    CAMetalDisplayLinkDelegate, CAMetalDisplayLinkUpdate, CAMetalDrawable, CAMetalLayer,
    CATransaction,
};

use super::ledger::DrawableLedger;
use super::policy::{Decision, Event, FrameId, Kind, PresentPolicy, Snapshot, Step, Us};
use super::{Counters, Frame, FrameTimes, Shared, drop_trace, interactive_qos, lock};
use crate::skip::Skip;
use crate::color::{ColorChoice, Gamut, YuvToRgb};
use crate::{ColorSpace, Error, PixelFormat, Result, VideoFormat};

/// Diagnostic override for the swap-queue depth (`2` or `3`, see [`DrawableLedger::depth`]),
/// read once per sink.
const MAX_DRAWABLES_ENV: &str = "RP_MEDIA_MAX_DRAWABLES";

/// Present mode override, read once per sink; unset, or any other value, means
/// [`default_present`]. `direct`: the decode callback draws, and a frame that finds every
/// drawable claimed is held until a drawable is shown or a newer frame replaces it (see
/// `policy`). `link`: a `CAMetalDisplayLink`
/// (macOS 14 / iOS 17) hands out the drawables.
const PRESENT_ENV: &str = "RP_MEDIA_PRESENT";

/// `link` on iOS and iPadOS: measured on an iPad mini (A20 Pro, 1080p60 upscaled by
/// MetalFX), `direct` dropped 12.5% of frames for want of a drawable, in bursts and with the
/// filters off too, and `link` none, for about 15 ms more to the glass. Frame generation runs
/// only under `direct`, so a stream that starts with it asked for (the layer's `rpFrameGen`,
/// "Smoother motion") uses `direct` there too. The flag is read here once per sink, so
/// switching it mid-stream counts from the next stream. `direct` on the Mac, where it keeps up.
fn default_present(layer: &CAMetalLayer) -> &'static str {
    if cfg!(target_os = "ios") && !framegen_asked(layer) {
        "link"
    } else {
        "direct"
    }
}

/// Diagnostic: `0` / `1` forces the layer's `displaySyncEnabled` (macOS).
#[cfg(target_os = "macos")]
const DISPLAY_SYNC_ENV: &str = "RP_MEDIA_DISPLAY_SYNC";

/// Decoded frames are paced onto the refreshes of a screen at least this fast (`rpRefresh`,
/// set by the app); see [`Flight::pace`].
const PACE_MIN_REFRESH: f64 = 90.0;
/// Diagnostic: `0` / `1` turns that pacing off or on whatever the screen (rp play sets no
/// `rpRefresh`, and is then taken for 120 Hz).
const PACE_ENV: &str = "RP_MEDIA_PACE";
/// The deepest playback buffer `rpBuffer` may ask for, in milliseconds.
const PLAYOUT_MAX_MS: i64 = 250;
/// Diagnostic: an `rpBuffer` value (milliseconds, 0 none, -1 automatic) for rp play, which sets
/// none on its layer; it wins over the layer's.
const BUFFER_ENV: &str = "RP_MEDIA_BUFFER";

/// Separate closely spaced decodes without adding a standing playback delay.
/// At 60 Hz a 14 ms target drains about 2.7 ms per regular frame. The cap
/// applies to each decode independently, even after a long network stall.
#[derive(Default)]
pub(super) struct BurstPacer {
    last: Option<f64>,
}

impl BurstPacer {
    pub(super) fn turn(&mut self, ready: f64) -> f64 {
        let at = self.last.map_or(ready, |last| (last + 0.014).clamp(ready, ready + 0.008));
        self.last = Some(at);
        at
    }
}

/// What [`Flight::pace`] says to do with a decoded frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Pace {
    Now,
    /// At this time, in seconds on the `CACurrentMediaTime` clock.
    At(f64),
    /// Not at all: the playback buffer is full.
    Drop,
}

/// Frames of latency the display link aims for between its callback and the screen
/// (`CAMetalDisplayLink.preferredFrameLatency`). Diagnostic override: `RP_MEDIA_LINK_LATENCY`.
const LINK_FRAME_LATENCY: f32 = 1.0;
const LINK_LATENCY_ENV: &str = "RP_MEDIA_LINK_LATENCY";
/// Diagnostic: `0` draws no overlay at all.
const OVERLAY_ENV: &str = "RP_MEDIA_OVERLAY";

/// Callback rate asked of the display link as (minimum, maximum, preferred) Hz. The minimum
/// keeps an adaptive-refresh display from settling below a 60 fps stream; preferring the
/// display's top rate halves the wait for the next callback on a 120 Hz panel. The system clamps
/// to what the display can do. Diagnostic override: `RP_MEDIA_LINK_FPS=min:max:preferred`.
const LINK_FPS: (f32, f32, f32) = (60.0, 120.0, 120.0);
const LINK_FPS_ENV: &str = "RP_MEDIA_LINK_FPS";

/// How often the present thread looks up from its run loop to see whether the sink is gone.
const LINK_POLL: Duration = Duration::from_millis(50);

/// The longest the present thread sleeps without a kick: a safety net only, every state
/// change that gives it work wakes it.
const PRESENT_IDLE: Duration = Duration::from_millis(100);

/// How long a callback that draws may wait for the presenter lock (only `configure` and another
/// draw ever hold it) before it gives the frame up.
const LOCK_TRIES: u32 = 20;
const LOCK_PAUSE: Duration = Duration::from_micros(100);

/// Mastering range assumed for HDR10. The console sends none of its own: a PS5 Pro's 1080p60
/// HDR stream carried no SEI at all (NAL types 1, 20, 32, 33 and 34 only; dump of 2026-11-27).
const HDR_MIN_NITS: f32 = 0.005;
const HDR_MAX_NITS: f32 = 1000.0;

/// The nits a PQ picture's SDR white stands at on a layer with no EDR metadata: what the
/// display shows at its headroom is this times the headroom. 100 as Apple's EDR talks give it
/// for HDR10; not measured here. `RP_MEDIA_PQ_WHITE` tries another, to settle it by eye: too
/// low and highlights are eased down sooner than the display needs, too high and they clip.
/// `Uniforms.y.w`: the PQ code value of the shader's knee (three quarters of `peak` nits),
/// a thousandth under it so the shader's own float32 test decides everything near the knee.
/// -1 with no roll-off: nothing is skipped.
fn roll_off_floor(peak: f32) -> f32 {
    if peak <= 0.0 {
        return -1.0;
    }
    let y = (f64::from(0.75 * peak) / 10000.0).powf(0.1593017578125);
    (((0.8359375 + 18.8515625 * y) / (1.0 + 18.6875 * y)).powf(78.84375) * 0.999) as f32
}

fn pq_white_nits() -> f32 {
    static NITS: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *NITS.get_or_init(|| env_parse("RP_MEDIA_PQ_WHITE").filter(|n| *n > 0.0).unwrap_or(100.0))
}

/// The drawable's format for HDR. PQ values lie in 0...1 and the console sends 10 bits of them, so
/// a 10-bit target holds them all at half the memory of half floats (4K: 33 MB a drawable, not
/// 66), for the compositor to read too; drawing costs the same (`shader_cost`). iOS keeps half
/// floats: its layers' 10-bit PQ support is not known here.
#[cfg(target_os = "macos")]
const HDR_TARGET: MTLPixelFormat = MTLPixelFormat::BGR10A2Unorm;
#[cfg(not(target_os = "macos"))]
const HDR_TARGET: MTLPixelFormat = MTLPixelFormat::RGBA16Float;

/// Strengths of the luma unsharp mask for `rpSharpen` 1 to 4 (Low to Very High): ConsoleRemote's
/// four 3x3 kernels, centre 1 + 4k and -k on each side, k = 0.125, 0.2, 0.275 and 0.35, read from
/// its data segment (2026-12-12). The mask below is the same kernel with strength 4k. The 0.75 used
/// before, best PSNR and near the best VMAF NEG of 0.25...1.5 on 1080p SDR stills upscaled to
/// 3024x1701 (2026-11-26), lies between Low and Medium. Never applied to HDR: it was not measured
/// there, and on PQ-encoded luma the same step would not mean the same contrast.
const SHARPEN_LEVELS: [f32; 4] = [0.5, 0.8, 1.1, 1.4];

/// Debanding smooths the stepped gradients a low-bitrate encode leaves in skies and dark scenes,
/// then dithers so the target's own rounding does not draw them again. On when the layer's
/// owner sets the boolean `rpDeband` on the layer (read per frame, like `rpSharpen`), or when
/// `RP_MEDIA_DEBAND=1` forces it (read once per sink). Off by default: nobody has judged the
/// picture by eye yet. The value is the largest luma difference, as a fraction of the sample
/// range, that is taken for a band and not for detail: one and a half 8-bit steps.
const DEBAND: f32 = 1.5 / 255.0;
const DEBAND_ENV: &str = "RP_MEDIA_DEBAND";

/// Catmull-Rom instead of bilinear for the half-size colour planes: crisper edges on saturated
/// text and icons. On when the layer's owner sets the boolean `rpChroma` on the layer, or when
/// `RP_MEDIA_CHROMA=cubic` forces it (read once per sink). Off by default: see `shader_cost`
/// in the tests for what its taps cost.
const CHROMA_ENV: &str = "RP_MEDIA_CHROMA";

/// MetalFX's spatial scaler enlarges an SDR picture instead of the bilinear sampler when the
/// layer's owner sets the boolean `rpUpscale` on the layer (read per frame, like `rpSharpen`),
/// or when `RP_MEDIA_UPSCALE=metalfx` forces it (read once per sink). Probed on an M5 at about
/// 1 ms of GPU time for 1080p to 4K (tools/metalfx-probe, 2026-11-27). HDR enlarges only the Y
/// plane, as ConsoleRemote's `HDRSpatialScaler` does (R16Unorm in and out, Perceptual mode, read
/// from its binary 2026-12-12): PQ values are perceptually even, so the scaler's `hdr` mode, which
/// wants linear light, is not needed; the half-size colour planes stay bilinear.
/// Perceptual mode for SDR as well, not the Linear ConsoleRemote uses: on 1080p stills enlarged to
/// 4K Linear scored 0.4 dB lower PSNR for 0.2 more VMAF NEG, and took the same GPU time to within
/// 2% on an M4 Max (tmp/cj-eval, tmp/metalfx-probe, 2026-12-12).
const UPSCALE_ENV: &str = "RP_MEDIA_UPSCALE";

/// One full-screen triangle; the fragment stage samples the Y and CbCr planes and applies the
/// matrix in [`YuvToRgb`]. The output stays gamma- or PQ-encoded: the layer's colour space tells
/// the compositor how to read it.
const SHADER: &str = r#"
#include <metal_stdlib>
using namespace metal;

struct Uniforms {
    float4 y;
    float4 cb;
    float4 cr;
    float4 offset;
};

struct VertexOut {
    float4 position [[position]];
    float2 uv;
};

vertex VertexOut rp_vertex(uint vid [[vertex_id]]) {
    float2 p = float2((vid << 1) & 2, vid & 2);
    VertexOut out;
    out.position = float4(p * 2.0 - 1.0, 0.0, 1.0);
    out.uv = float2(p.x, 1.0 - p.y);
    return out;
}

struct Filters {
    float sharpen;  // unsharp mask strength, 0 = off
    float deband;   // largest luma difference smoothed away, 0 = off
    float grain;    // dither amplitude in output units, 0 = off
    float seed;     // moves the noise pattern from frame to frame
    float cubic;    // above 0: Catmull-Rom chroma; else bilinear
};

// Interleaved gradient noise in [0, 1) for a pixel position.
static float noise(float2 p) {
    return fract(52.9829189 * fract(dot(p, float2(0.06711056, 0.00583715))));
}

// A second noise, unrelated to the first: the dither must not follow the deband taps' angle.
static float grain_noise(float2 p) {
    return fract(sin(dot(p, float2(12.9898, 78.233))) * 43758.5453);
}

// The CbCr plane at `uv`. Chroma samples sit on the even luma columns (HEVC and H.264 default
// siting, which is what the console sends), a quarter of a chroma texel left of where a
// centre-sited texture puts them, hence the shift. `cubic` swaps the bilinear tap for
// Catmull-Rom through nine of them, clamped to the four texels around the point so the
// filter's negative lobes cannot ring past them. A plane `rp_chroma_up` already enlarged to the
// Y plane's size is centre-sited: no shift.
static float2 chroma_at(texture2d<float> chroma, float2 uv, bool cubic, bool half_size) {
    constexpr sampler s(filter::linear, address::clamp_to_edge);
    float2 size = float2(chroma.get_width(), chroma.get_height());
    float2 p = uv * size + float2(half_size ? 0.25 : 0.0, 0.0);
    if (!cubic) {
        return chroma.sample(s, p / size).rg;
    }
    float2 c = floor(p - 0.5) + 0.5;
    float2 f = p - c;
    float2 w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    float2 w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    float2 w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    float2 w3 = f * f * (-0.5 + 0.5 * f);
    float2 w12 = w1 + w2;
    float2 t0 = (c - 1.0) / size;
    float2 t12 = (c + w2 / w12) / size;
    float2 t3 = (c + 2.0) / size;
    float2 sum = chroma.sample(s, float2(t0.x, t0.y)).rg * (w0.x * w0.y)
               + chroma.sample(s, float2(t12.x, t0.y)).rg * (w12.x * w0.y)
               + chroma.sample(s, float2(t3.x, t0.y)).rg * (w3.x * w0.y)
               + chroma.sample(s, float2(t0.x, t12.y)).rg * (w0.x * w12.y)
               + chroma.sample(s, float2(t12.x, t12.y)).rg * (w12.x * w12.y)
               + chroma.sample(s, float2(t3.x, t12.y)).rg * (w3.x * w12.y)
               + chroma.sample(s, float2(t0.x, t3.y)).rg * (w0.x * w3.y)
               + chroma.sample(s, float2(t12.x, t3.y)).rg * (w12.x * w3.y)
               + chroma.sample(s, float2(t3.x, t3.y)).rg * (w3.x * w3.y);
    float2 corner = (c + 0.5) / size;
    float4 cb = chroma.gather(s, corner, int2(0), component::x);
    float4 cr = chroma.gather(s, corner, int2(0), component::y);
    float2 lo = float2(min(min(cb.x, cb.y), min(cb.z, cb.w)), min(min(cr.x, cr.y), min(cr.z, cr.w)));
    float2 hi = float2(max(max(cb.x, cb.y), max(cb.z, cb.w)), max(max(cr.x, cr.y), max(cr.z, cr.w)));
    return clamp(sum, lo, hi);
}

// Highlights past what the display can show now ease into its peak (`peak`, nits) instead of
// clipping there. The compositor does it when given EDR metadata, at 3 ms a frame; this is
// ConsoleRemote's way (its fragment's transfer mode 3): PQ to nits, untouched up to three
// quarters of the peak and eased into it above by the brightest channel, and back to PQ.
static float3 roll_off(float3 pq, float peak, float knee_pq) {
    // PQ rises with nits: a pixel whose brightest channel is under the knee's code value is
    // left alone without the six pow below (`knee_pq` sits a hair under it, so what is near
    // the knee still takes the full test). Offline on an M4 Max, full screen, paced at 120 Hz:
    // 0.40 ms of GPU a frame became 0.14 to 0.25 for a typical picture.
    if (max(pq.r, max(pq.g, pq.b)) <= knee_pq) {
        return pq;
    }
    // ST 2084 code value to nits.
    float3 p = pow(pq, float3(1.0 / 78.84375));
    float3 nits = 10000.0 * pow(max(p - 0.8359375, 0.0) / (18.8515625 - 18.6875 * p), float3(1.0 / 0.1593017578125));
    float top = max(nits.r, max(nits.g, nits.b));
    float knee = 0.75 * peak;
    if (top <= knee) {
        return pq;
    }
    float over = top - knee;
    float room = peak - knee;
    nits *= (knee + over * room / (over + room)) / top;
    float3 y = pow(nits / 10000.0, float3(0.1593017578125));
    return pow((0.8359375 + 18.8515625 * y) / (1.0 + 18.6875 * y), float3(78.84375));
}

fragment float4 rp_fragment(VertexOut in [[stage_in]],
                            texture2d<float> luma [[texture(0)]],
                            texture2d<float> chroma [[texture(1)]],
                            constant Uniforms &u [[buffer(0)]],
                            constant Filters &filters [[buffer(1)]]) {
    constexpr sampler s(filter::linear, address::clamp_to_edge);
    float raw = luma.sample(s, in.uv).r;
    bool half_size = chroma.get_width() < luma.get_width();
    if (filters.sharpen + filters.deband + filters.cubic <= 0.0) {
        // Nothing asked for: two taps and the matrix, as cheap as the picture gets.
        float3 yuv = float3(raw, chroma_at(chroma, in.uv, false, half_size)) - u.offset.xyz;
        float3 plain = saturate(u.y.xyz * yuv.x + u.cb.xyz * yuv.y + u.cr.xyz * yuv.z);
        // `offset.w`: the display's peak in nits for an HDR picture this shader rolls off;
        // `y.w`: the code value under which nothing is (see `roll_off`).
        return float4(u.offset.w > 0.0 ? roll_off(plain, u.offset.w, u.y.w) : plain, 1.0);
    }
    float2 t = 1.0 / float2(luma.get_width(), luma.get_height());
    float2 pixel = in.position.xy + filters.seed;
    float y = raw;
    bool flat = false;
    if (filters.deband > 0.0) {
        // Four taps at a random angle and distance (up to 16 source texels): where they
        // average to within a band step of this pixel it is a flat gradient, and takes the
        // average. A real edge differs by more and is left alone.
        float angle = 6.2831853 * noise(pixel);
        float2 o = (1.0 + 15.0 * noise(pixel.yx + 31.0)) * float2(cos(angle), sin(angle)) * t;
        float2 q = float2(-o.y, o.x);
        // Whole texels: a tap blended across an edge would read as nearly flat.
        constexpr sampler n(filter::nearest, address::clamp_to_edge);
        float around = 0.25 * (luma.sample(n, in.uv + o).r + luma.sample(n, in.uv - o).r
                             + luma.sample(n, in.uv + q).r + luma.sample(n, in.uv - q).r);
        flat = abs(around - raw) < filters.deband;
        if (flat) {
            y = around;
        }
    }
    // Not on a smoothed gradient: sharpening would put part of each band step back.
    if (filters.sharpen > 0.0 && !flat) {
        // Unsharp mask against the four neighbours one source texel away.
        float around = luma.sample(s, in.uv + float2(t.x, 0.0)).r
                     + luma.sample(s, in.uv - float2(t.x, 0.0)).r
                     + luma.sample(s, in.uv + float2(0.0, t.y)).r
                     + luma.sample(s, in.uv - float2(0.0, t.y)).r;
        y += filters.sharpen * (raw - 0.25 * around);
    }
    float3 yuv = float3(y, chroma_at(chroma, in.uv, filters.cubic > 0.0, half_size)) - u.offset.xyz;
    float3 rgb = u.y.xyz * yuv.x + u.cb.xyz * yuv.y + u.cr.xyz * yuv.z;
    // Dither: the smoothed gradient has steps finer than the target's, and plain rounding
    // would draw the bands again.
    rgb += (grain_noise(pixel) - 0.5) * filters.grain;
    rgb = saturate(rgb);
    return float4(u.offset.w > 0.0 ? roll_off(rgb, u.offset.w, u.y.w) : rgb, 1.0);
}

// The CbCr plane enlarged to the Y plane's size through Catmull-Rom, into a target of that size:
// the filter's nine taps once a Y texel, and `rp_fragment` then samples the result plainly,
// however large the picture is shown.
fragment float4 rp_chroma_up(VertexOut in [[stage_in]], texture2d<float> chroma [[texture(1)]]) {
    return float4(chroma_at(chroma, in.uv, true, true), 0.0, 1.0);
}

// Draws an RGB texture as is: the last step of the MetalFX path.
fragment float4 rp_copy(VertexOut in [[stage_in]], texture2d<float> image [[texture(0)]]) {
    constexpr sampler s(filter::linear, address::clamp_to_edge);
    return float4(image.sample(s, in.uv).rgb, 1.0);
}
"#;

type PresentedBlock = RcBlock<dyn Fn(NonNull<ProtocolObject<dyn MTLDrawable>>)>;

/// What a MetalFX scaler is built for: source size, output size and pixel format.
type UpscaleKey = ((usize, usize), (usize, usize), MTLPixelFormat);

/// A MetalFX spatial scaler with the textures it works between.
struct Upscaler {
    scaler: Retained<ProtocolObject<dyn MTLFXSpatialScaler>>,
    /// The picture at stream size, after YUV to RGB. None for the Y plane, which the scaler reads
    /// as the decoder left it.
    source: Option<Retained<ProtocolObject<dyn MTLTexture>>>,
    /// The picture at the size it is shown.
    scaled: Retained<ProtocolObject<dyn MTLTexture>>,
}

pub(super) struct Presenter {
    layer: Retained<CAMetalLayer>,
    device: Retained<ProtocolObject<dyn MTLDevice>>,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    /// Signalled when the GPU has finished a picture that was handed over unfinished
    /// (`FrameTimes::ready`); `None` when the device has no shared events.
    ready: Option<Retained<ProtocolObject<dyn MTLSharedEvent>>>,
    library: Retained<ProtocolObject<dyn MTLLibrary>>,
    cache: CFRetained<CVMetalTextureCache>,
    pass: Retained<MTLRenderPassDescriptor>,
    /// Built by `configure` for the layer's pixel format.
    pipeline: Option<(
        MTLPixelFormat,
        Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    )>,
    /// Texture formats of the Y and CbCr planes.
    planes: (MTLPixelFormat, MTLPixelFormat),
    uniforms: YuvToRgb,
    /// The configured stream's format and its own full-range flag, to apply a colour choice to.
    color_source: Option<(VideoFormat, bool)>,
    /// The layer's colour choice as last applied (see [`color_key`]).
    color_code: i64,
    /// An HDR stream shown without the compositor's tone mapping (Lowest Latency): the shader
    /// rolls its highlights off, see [`Self::peak_nits`].
    own_roll_off: bool,
    /// [`DEBAND_ENV`] forces debanding on, whatever the layer says.
    deband_forced: bool,
    /// [`CHROMA_ENV`] forces the Catmull-Rom chroma filter on, whatever the layer says.
    chroma_forced: bool,
    governor: Governor,
    /// Frames drawn through `rp_fragment`, for its noise.
    tick: Cell<u32>,
    /// The GPU supports MetalFX's spatial scaler.
    upscale: bool,
    /// [`UPSCALE_ENV`] forces the scaler on, whatever the layer says.
    upscale_forced: bool,
    /// Draws the scaler's output into the drawable; built by `configure` when `upscale` is set.
    copy_pipeline: Option<Retained<ProtocolObject<dyn MTLRenderPipelineState>>>,
    /// `rp_chroma_up` for the CbCr plane's format: the cubic chroma filter, once a frame at the Y
    /// plane's size instead of once a shown pixel.
    chroma_up: Option<(MTLPixelFormat, Retained<ProtocolObject<dyn MTLRenderPipelineState>>)>,
    /// Its output, kept from frame to frame while the sizes and format stay.
    chroma_enlarged: Option<Retained<ProtocolObject<dyn MTLTexture>>>,
    /// The scaler for the sizes last drawn, or `None` under its key when MetalFX refused them.
    upscaler: Option<(UpscaleKey, Option<Upscaler>)>,
    /// True when a `CAMetalDisplayLink` hands out the drawables (see [`run_display_link`]).
    display_link: bool,
    flight: Arc<Flight>,
    /// One block for every drawable, so registering it allocates nothing.
    on_presented: Option<PresentedBlock>,
    /// Drawn over each picture (see [`super::overlay`]); made at the first frame the app has
    /// given a maker by, `Err` if it could not be (its shader did not compile), and then never
    /// tried again.
    overlay: Option<std::result::Result<Box<dyn super::overlay::Overlay>, ()>>,
    /// The picture again at a quarter of the drawable's size, for the overlay's glass to blur;
    /// drawn only while glass is shown.
    backdrop: Option<Retained<ProtocolObject<dyn MTLTexture>>>,
}

/// The present policy, the frame it holds for a drawable and the one frame kept while the sink
/// is hidden, under one lock: a frame moves in or out of a slot under the same lock the policy
/// decides under, so the slots always hold what the policy thinks they hold, and no frame can
/// be left behind once presenting resumes. A frame taken out is dropped after the lock is
/// released.
pub(super) struct Presenting {
    policy: PresentPolicy,
    kept: Option<Frame>,
    held: Option<Slot>,
}

/// What a decoded frame does ([`Presenting::decoded`]).
pub(super) enum Decoded {
    /// On to the present path (`None` without a presenter).
    Show(Option<Frame>),
    /// The sink is hidden: the frame was kept, or passed over (`skipped_hidden`) if
    /// `passed_over`; `evicted` is a kept frame it replaced, to drop outside the lock.
    Hidden {
        passed_over: bool,
        evicted: Option<Frame>,
    },
}

/// A frame on its way to a drawable, as the policy knows it.
pub(super) struct Slot {
    id: FrameId,
    kind: Kind,
    frame: Frame,
}

/// What one event did to the frames the adapter holds. Every frame in it is the caller's, to
/// draw or drop once the lock is released.
pub(super) struct Applied {
    pub(super) step: Step,
    /// The frame to draw now ([`Decision::Draw`]).
    draw: Option<Slot>,
    /// The held frame the event ended, and why.
    evicted: Option<(Slot, Skip)>,
    /// The event's own frame when it was neither held nor drawn: given up, or not a frame
    /// event.
    hand: Option<Slot>,
    /// [`Decision::ShowKept`]: the frame kept while hidden.
    pub(super) show: Option<Frame>,
    /// [`Decision::KeepHeld`]: a kept frame the held one replaced; [`Decision::PassOver`] on
    /// `Visible`: the kept frame, older than the held one (`skipped_hidden` both).
    pub(super) passed_over: Option<Frame>,
}

impl Applied {
    /// Why the held frame this event ended was given up, if it ended one. The frame itself is
    /// dropped with `self`, outside the lock.
    pub(super) fn evicted_reason(&self) -> Option<Skip> {
        self.evicted.as_ref().map(|&(_, why)| why)
    }
}

impl Presenting {
    pub(super) fn new(depth: usize) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            policy: PresentPolicy::new(depth),
            kept: None,
            held: None,
        }))
    }

    /// Steps the policy with `event` and moves the frames it decided about: `hand` is the
    /// event's own frame, if it brings one.
    pub(super) fn apply(&mut self, now: Us, event: Event, hand: Option<Slot>) -> Applied {
        // The overlay sampled idle before taking the queue lock. Recheck under the
        // policy lock so a competing video frame cannot be evicted by a redraw.
        let step = if hand.as_ref().is_some_and(|s| s.frame.times.redraw) && !self.policy.snapshot().idle {
            Step { decision: Decision::Idle, evicted: None, kick: false }
        } else if hand.as_ref().is_some_and(|s| s.kind == Kind::Generated && s.frame.times.present_at == 0.0)
            && self.held.as_ref().is_some_and(|s| s.kind == Kind::Real)
        {
            // A low-latency midpoint cannot displace an original awaiting a drawable.
            Step { decision: Decision::Skip(Skip::GeneratedLate), evicted: None, kick: false }
        } else {
            self.policy.step(now, event)
        };
        let mut applied = Applied {
            step,
            draw: None,
            evicted: None,
            hand,
            show: None,
            passed_over: None,
        };
        if let Some((id, why)) = step.evicted {
            debug_assert_eq!(self.held_id(), Some(id), "evicted the held frame");
            applied.evicted = self.held.take().map(|slot| (slot, why));
        }
        match step.decision {
            Decision::Wait => {
                debug_assert!(self.held.is_none(), "one held frame");
                self.held = applied.hand.take();
            }
            // `Asked` answers `Draw` for the frame its thread is already drawing.
            Decision::Draw { id } if !matches!(event, Event::Asked { .. }) => {
                applied.draw = if applied.hand.as_ref().is_some_and(|s| s.id == id) {
                    applied.hand.take()
                } else {
                    debug_assert_eq!(self.held_id(), Some(id), "drew the held frame");
                    self.held.take()
                };
            }
            Decision::ShowKept => applied.show = self.kept.take(),
            Decision::HoldKept => {
                let Event::Visible {
                    hold_kept: Some(id),
                } = event
                else {
                    unreachable!("HoldKept answers Visible with an id");
                };
                debug_assert!(self.held.is_none() && self.kept.is_some(), "the policy's slots");
                self.held = self.kept.take().map(|mut frame| {
                    // Shown late on purpose: presented, but kept out of the latency sums, and
                    // its wait for a drawable counted from now. Once per `Visible`.
                    frame.times.timed = false;
                    frame.queued = Instant::now();
                    Slot {
                        id,
                        kind: Kind::Real,
                        frame,
                    }
                });
            }
            Decision::PassOver => applied.passed_over = self.kept.take(),
            Decision::KeepHeld => {
                if let Some(slot) = self.held.take() {
                    applied.passed_over = self.kept.replace(slot.frame);
                }
            }
            _ => {}
        }
        applied
    }

    /// A frame came out of the decoder at `now`: shown, or kept or passed over while hidden.
    /// Asked under the lock `Visible` is sent under, so no frame is left kept once presenting
    /// has resumed.
    pub(super) fn decoded(&mut self, now: Us, frame: Option<Frame>) -> Decoded {
        let keepable = frame.is_some();
        match self.policy.step(now, Event::Decoded { keepable }).decision {
            Decision::Keep { replaced } => {
                let evicted = self.kept.replace(frame.expect("a keepable frame"));
                debug_assert_eq!(replaced, evicted.is_some(), "the policy tracks the kept frame");
                Decoded::Hidden {
                    passed_over: replaced,
                    evicted,
                }
            }
            Decision::PassOver => Decoded::Hidden {
                passed_over: true,
                evicted: None,
            },
            _ => Decoded::Show(frame),
        }
    }

    pub(super) fn snapshot(&self) -> Snapshot {
        self.policy.snapshot()
    }

    /// [`PresentPolicy::wake_at`].
    fn wake_at(&self) -> Option<Us> {
        self.policy.wake_at()
    }

    fn held_id(&self) -> Option<FrameId> {
        self.held.as_ref().map(|slot| slot.id)
    }

    /// The frames in the slots, for the sink's teardown to drop outside the lock.
    pub(super) fn take_frames(&mut self) -> (Option<Frame>, Option<Frame>) {
        (self.kept.take(), self.held.take().map(|slot| slot.frame))
    }
}

/// Tracks drawables between "presented" and "on screen".
pub(super) struct Flight {
    /// The layer, for taking drawables without the presenter lock.
    layer: Retained<CAMetalLayer>,
    /// When frames draw, are held or are given up, and the frames held and kept. Shared with
    /// [`Shared`], which keeps its own for a headless sink.
    presenting: Arc<Mutex<Presenting>>,
    /// Wakes the present thread ([`run_present`]); waited on with `presenting`.
    wake: Condvar,
    /// Separate from `wake`: a drawable becoming available must wake the presenter first.
    slot_changed: Condvar,
    /// The next [`FrameId`].
    next_id: AtomicU64,
    /// Decode-complete time of the frame in each recent drawable, by `drawableID % 8`.
    decoded_at: [AtomicU64; 8],
    /// Overlay-only redraws must not inflate the measured video rate.
    redraw: [std::sync::atomic::AtomicBool; 8],
    /// When the drawable of each recent slot was claimed (µs since the epoch, at least 1; 0
    /// before the first), by `drawableID % 8`.
    claimed_at: [AtomicU64; 8],
    /// When a drawable last reached the screen: the bits of an `f64`, seconds on the
    /// `CACurrentMediaTime` clock; 0 before the first.
    shown_host: AtomicU64,
    /// Where decoded frames go on a fast screen's refreshes (see [`Flight::pace`]).
    pacer: Mutex<crate::pace::RefreshPacer>,
    /// Last target for the low-latency Mac path, independent of buffered playback.
    burst: Mutex<BurstPacer>,
    /// The playback buffer's turns (see [`Flight::pace`]).
    playout: Mutex<crate::pace::Playout>,
}

// SAFETY: the layer is only used for `nextDrawable`, which CAMetalLayer provides for render
// threads; everything else in `Flight` is atomics and mutex-guarded data that is `Send`.
unsafe impl Send for Flight {}
// SAFETY: as above.
unsafe impl Sync for Flight {}

impl Presenter {
    /// The event to signal for a picture handed over before the GPU has finished it.
    pub(super) fn ready_event(&self) -> Option<Retained<ProtocolObject<dyn MTLSharedEvent>>> {
        self.ready.clone()
    }

    /// # Safety
    ///
    /// `layer` must be null or point to a live Objective-C object.
    pub(super) unsafe fn new(layer: *mut c_void) -> Result<Self> {
        // SAFETY: caller contract; null is handled by `as_ref`.
        let object = unsafe { layer.cast::<AnyObject>().as_ref() };
        let Some(layer) = object.and_then(|o| o.downcast_ref::<CAMetalLayer>()) else {
            return Err(Error::Unsupported("surface handle is not a CAMetalLayer"));
        };
        let layer: Retained<CAMetalLayer> = layer.retain();

        let Some(device) = layer.device().or_else(|| MTLCreateSystemDefaultDevice()) else {
            return Err(Error::Unsupported("no Metal device"));
        };
        let Some(queue) = device.newCommandQueue() else {
            return Err(Error::Unsupported("could not create a Metal command queue"));
        };
        // Compiled from source at run time: no build-time metallib to ship.
        let library = device
            .newLibraryWithSource_options_error(&NSString::from_str(SHADER), None)
            .map_err(|_| Error::Unsupported("YUV shader failed to compile"))?;

        let mut cache: *mut CVMetalTextureCache = ptr::null_mut();
        // SAFETY: valid device; `cache` receives a +1 object.
        let status = unsafe {
            CVMetalTextureCache::create(None, None, &device, None, NonNull::from(&mut cache))
        };
        let Some(cache) = NonNull::new(cache).filter(|_| status == 0) else {
            return Err(Error::Os {
                call: "CVMetalTextureCacheCreate",
                status,
            });
        };
        // SAFETY: a Create function returned it, so we own one reference.
        let cache = unsafe { CFRetained::from_raw(cache) };

        let pass = MTLRenderPassDescriptor::renderPassDescriptor();
        // SAFETY: index 0 is always a valid colour attachment slot.
        let attachment = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
        attachment.setLoadAction(MTLLoadAction::Clear);
        attachment.setStoreAction(MTLStoreAction::Store);
        attachment.setClearColor(MTLClearColor {
            red: 0.0,
            green: 0.0,
            blue: 0.0,
            alpha: 1.0,
        });

        // CAMetalDisplayLink.h: macOS 14 / iOS 17. Looked up by name so older systems still load.
        let env = std::env::var(PRESENT_ENV).ok();
        let forced = env.as_deref().filter(|mode| matches!(*mode, "link" | "direct"));
        if let (Some(value), None) = (env.as_deref(), forced) {
            eprintln!("media: {PRESENT_ENV}={value} is not a present mode, using the default");
        }
        let mode = forced.unwrap_or_else(|| default_present(&layer));
        let display_link = mode == "link" && AnyClass::get(c"CAMetalDisplayLink").is_some();

        CATransaction::begin();
        CATransaction::setDisableActions(true);
        layer.setDevice(Some(&device));
        let max_drawables = DrawableLedger::depth(env_parse::<usize>(MAX_DRAWABLES_ENV), display_link);
        layer.setMaximumDrawableCount(max_drawables);
        layer.setFramebufferOnly(true);
        layer.setPresentsWithTransaction(false);
        // Belt and braces for the wait in `draw`: never block forever inside nextDrawable.
        layer.setAllowsNextDrawableTimeout(true);
        // Synced to the refresh (macOS; iOS always syncs). Measured with rp play on an M4 Max,
        // 1080p60, drawable to glass (2026-12-12, tmp/lat): full screen 6 ms and no frame
        // dropped in 30 s, where the drawable covers the screen and the compositor steps aside;
        // in a window 22 ms, against 28 ms and as many drops unsynced. Unsynced full screen
        // reports no presented time at all, and may tear. The layer's owner may choose
        // otherwise (PPLAY: unsynced in a window, where it measured ~19 against ~34 ms with the
        // refresh pacing off, 2026-12-14), so it is set here only when forced; a new layer syncs.
        #[cfg(target_os = "macos")]
        if let Some(sync) = env_parse::<u8>(DISPLAY_SYNC_ENV) {
            layer.setDisplaySyncEnabled(sync != 0);
        }
        CATransaction::commit();
        CATransaction::flush();

        let flight = Arc::new(Flight {
            layer: layer.clone(),
            presenting: Presenting::new(max_drawables),
            wake: Condvar::new(),
            slot_changed: Condvar::new(),
            next_id: AtomicU64::new(0),
            decoded_at: Default::default(),
            redraw: Default::default(),
            claimed_at: Default::default(),
            shown_host: AtomicU64::new(0),
            pacer: Mutex::default(),
            burst: Mutex::default(),
            playout: Mutex::default(),
        });
        // SAFETY: a class method that takes a valid device.
        let upscale = unsafe { MTLFXSpatialScalerDescriptor::supportsDevice(&device) };
        Ok(Self {
            layer,
            ready: device.newSharedEvent(),
            device,
            queue,
            library,
            cache,
            pass,
            pipeline: None,
            planes: (MTLPixelFormat::R8Unorm, MTLPixelFormat::RG8Unorm),
            uniforms: YuvToRgb::new(8, ColorSpace::Sdr709, false),
            color_source: None,
            color_code: 0,
            own_roll_off: false,
            deband_forced: std::env::var(DEBAND_ENV).as_deref() == Ok("1"),
            chroma_forced: std::env::var(CHROMA_ENV).as_deref() == Ok("cubic"),
            governor: Governor::new(),
            tick: Cell::new(0),
            upscale,
            upscale_forced: std::env::var(UPSCALE_ENV).as_deref() == Ok("metalfx"),
            copy_pipeline: None,
            upscaler: None,
            chroma_up: None,
            chroma_enlarged: None,
            display_link,
            flight,
            on_presented: None,
            overlay: None,
            backdrop: None,
        })
    }

    /// The policy's lock, which the sink shares.
    pub(super) fn presenting(&self) -> Arc<Mutex<Presenting>> {
        Arc::clone(&self.flight.presenting)
    }

    pub(super) fn flight(&self) -> Arc<Flight> {
        Arc::clone(&self.flight)
    }

    pub(super) fn uses_display_link(&self) -> bool {
        self.display_link
    }

    /// Points the layer and the pipeline at a (new) stream format.
    pub(super) fn configure(&mut self, format: &VideoFormat, full_range: bool) -> Result<()> {
        let hdr = format.color == ColorSpace::HdrPq2020;
        let target = if hdr { HDR_TARGET } else { MTLPixelFormat::BGRA8Unorm };
        self.color_code = layer_int(&self.layer, color_key(hdr));
        let choice = ColorChoice::from_code(self.color_code);
        let colorspace = CGColorSpace::with_name(Some(colorspace_name(hdr, choice.gamut)));
        self.color_source = Some((*format, full_range));

        if self.pipeline.as_ref().map(|(f, _)| *f) != Some(target) {
            let function = |name: &str| {
                self.library
                    .newFunctionWithName(&NSString::from_str(name))
                    .ok_or(Error::Unsupported("YUV shader entry point missing"))
            };
            let descriptor = MTLRenderPipelineDescriptor::new();
            descriptor.setVertexFunction(Some(&*function("rp_vertex")?));
            descriptor.setFragmentFunction(Some(&*function("rp_fragment")?));
            // SAFETY: index 0 is always a valid colour attachment slot.
            unsafe { descriptor.colorAttachments().objectAtIndexedSubscript(0) }
                .setPixelFormat(target);
            let state = self
                .device
                .newRenderPipelineStateWithDescriptor_error(&descriptor)
                .map_err(|_| Error::Unsupported("could not build the render pipeline"))?;
            self.pipeline = Some((target, state));
            self.copy_pipeline = None;
            if self.upscale {
                let descriptor = MTLRenderPipelineDescriptor::new();
                descriptor.setVertexFunction(Some(&*function("rp_vertex")?));
                descriptor.setFragmentFunction(Some(&*function("rp_copy")?));
                // SAFETY: index 0 is always a valid colour attachment slot.
                unsafe { descriptor.colorAttachments().objectAtIndexedSubscript(0) }
                    .setPixelFormat(target);
                self.copy_pipeline = self
                    .device
                    .newRenderPipelineStateWithDescriptor_error(&descriptor)
                    .ok();
            }
        }
        self.planes = match format.pixel_format() {
            PixelFormat::Nv12 => (MTLPixelFormat::R8Unorm, MTLPixelFormat::RG8Unorm),
            PixelFormat::P010 => (MTLPixelFormat::R16Unorm, MTLPixelFormat::RG16Unorm),
        };
        self.uniforms = YuvToRgb::new(format.bit_depth, format.color, choice.full_range(full_range));

        CATransaction::begin();
        CATransaction::setDisableActions(true);
        self.layer.setPixelFormat(target);
        self.layer.setColorspace(colorspace.as_deref());
        // HDR: the drawable holds PQ-encoded BT.2020 values as they came out of the decoder; the
        // PQ colour space plus EDR lets the compositor map them to the display.
        self.layer.setWantsExtendedDynamicRangeContent(hdr);
        // The metadata is what asks the compositor to tone-map (roll highlights off to what
        // the display can show), and that costs time: decode to glass in a window on the
        // MacBook's 120 Hz panel was 8.0 ms with it and 5.0 ms without, an SDR stream's 4.9
        // (2026-12-16, alternated). At Lowest Latency it is left out: highlights past the
        // display's headroom clip instead of rolling off. Read as the stream starts.
        let lowest_latency = env_parse::<i64>(BUFFER_ENV).unwrap_or_else(|| layer_int(&self.layer, ns_string!("rpBuffer"))) == 0;
        // In its place the shader eases highlights into the display's peak (`roll_off`).
        self.own_roll_off = hdr && lowest_latency;
        let metadata = (hdr && !lowest_latency).then(|| {
            // PQ-encoded (normalised) content: CAEDRMetadata.h says the scale is then taken as
            // 10 000 nits.
            CAEDRMetadata::HDR10MetadataWithMinLuminance_maxLuminance_opticalOutputScale(
                HDR_MIN_NITS,
                HDR_MAX_NITS,
                10_000.0,
            )
        });
        self.layer.setEDRMetadata(metadata.as_deref());
        CATransaction::commit();
        CATransaction::flush();
        Ok(())
    }

    /// The display's peak in nits now, for an HDR picture the shader rolls off itself
    /// (`roll_off`); 0 for one it leaves alone: SDR, or HDR with the compositor's tone mapping.
    /// `rpHeadroom` is the layer's key for how far the display goes past SDR white now, in
    /// hundredths (the app's `NSScreen.maximumExtendedDynamicRangeColorComponentValue`).
    fn peak_nits(&self) -> f32 {
        if !self.own_roll_off {
            return 0.0;
        }
        let headroom = layer_int(&self.layer, ns_string!("rpHeadroom")) as f32 / 100.0;
        // No key (rp play): nothing to roll off into, the display clips as it would.
        if headroom < 1.0 { 0.0 } else { headroom * pq_white_nits() }
    }

    /// The colour menu changed (`rpColor` or `rpColorHdr` on the layer, read per frame): the
    /// matrix and the layer's colour space follow from the next frame, with no restart.
    fn follow_color_choice(&mut self) {
        let Some((format, stream_full_range)) = self.color_source else { return };
        let hdr = format.color == ColorSpace::HdrPq2020;
        let code = layer_int(&self.layer, color_key(hdr));
        if code == self.color_code {
            return;
        }
        self.color_code = code;
        let choice = ColorChoice::from_code(code);
        self.uniforms = YuvToRgb::new(format.bit_depth, format.color, choice.full_range(stream_full_range));
        let colorspace = CGColorSpace::with_name(Some(colorspace_name(hdr, choice.gamut)));
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        self.layer.setColorspace(colorspace.as_deref());
        CATransaction::commit();
    }

    /// Draws `image` into `drawable` and presents it. `claimed_us`: when the drawable was
    /// claimed (µs since the sink's epoch), for the claim-to-shown time. `Err`: why nothing was
    /// presented. `transaction`: for [`draw_now`], the layer set to present with the main
    /// thread's transaction.
    fn render(
        &mut self,
        drawable: &ProtocolObject<dyn CAMetalDrawable>,
        image: &CVImageBuffer,
        times: FrameTimes,
        claimed_us: u64,
        shared: &Shared,
        transaction: bool,
    ) -> std::result::Result<(), Skip> {
        self.follow_color_choice();
        // After it: a new colour choice builds the constants again.
        self.uniforms.offset[3] = self.peak_nits();
        self.uniforms.y[3] = roll_off_floor(self.uniforms.offset[3]);
        let counters = &shared.counters;
        let drops = counters.skips.real_drops() + counters.dropped_superseded.load(Relaxed);
        // (deband, cubic chroma): what the layer asks for, unless the governor is resting them.
        let asked = (
            self.deband_forced || layer_flag(&self.layer, ns_string!("rpDeband")),
            self.chroma_forced || layer_flag(&self.layer, ns_string!("rpChroma")),
        );
        let allowed = self.governor.allow(drops, asked.0 || asked.1);
        let extras = (allowed && asked.0, allowed && asked.1);
        let Some((format, pipeline)) = self.pipeline.clone() else {
            return Err(Skip::NoPipeline);
        };
        let target = drawable.texture();
        if target.pixelFormat() != format {
            return Err(Skip::StaleDrawable); // handed out before the layer was reconfigured
        }

        // Zero-copy: each plane of the decoder's IOSurface becomes a texture.
        let Some(luma) = self.plane_texture(image, 0, self.planes.0) else {
            return Err(Skip::Texture);
        };
        let Some(chroma) = self.plane_texture(image, 1, self.planes.1) else {
            return Err(Skip::Texture);
        };
        let (Some(luma_tex), Some(chroma_tex)) = (
            CVMetalTextureGetTexture(&luma),
            CVMetalTextureGetTexture(&chroma),
        ) else {
            return Err(Skip::Texture);
        };
        let Some(commands) = self.queue.commandBuffer() else {
            return Err(Skip::Commands);
        };
        // A generated picture may still be on the GPU: nothing below runs before it is done.
        if times.ready > 0
            && let Some(ready) = &self.ready
        {
            commands.encodeWaitForEvent_value(ProtocolObject::from_ref(&**ready), times.ready);
        }
        // Cubic chroma: the plane enlarged once, then read plainly (see `rp_chroma_up`).
        let chroma_up = if extras.1 { self.enlarge_chroma(&commands, &luma_tex, &chroma_tex) } else { None };
        let extras = (extras.0, extras.1 && chroma_up.is_none());
        let chroma_tex = chroma_up.unwrap_or(chroma_tex);
        let viewport = letterbox(
            (luma_tex.width() as f64, luma_tex.height() as f64),
            (target.width() as f64, target.height() as f64),
        );
        let hdr = format == HDR_TARGET;
        let enlarged = viewport.width > luma_tex.width() as f64;
        let wanted = self.upscale
            && enlarged
            && (self.upscale_forced || layer_flag(&self.layer, ns_string!("rpUpscale")));
        let shown = (
            viewport.width.round() as usize,
            viewport.height.round() as usize,
        );
        // SDR: the whole picture, as RGB. HDR: the Y plane alone (see [`UPSCALE_ENV`]).
        let (scaled, scaled_luma) = match (wanted, hdr) {
            (true, false) => {
                let planes = (&*luma_tex, &*chroma_tex);
                (self.upscaled(&commands, &pipeline, format, planes, shown, extras), None)
            }
            (true, true) => (None, self.upscaled_luma(&commands, &luma_tex, shown)),
            (false, _) => (None, None),
        };

        // SAFETY: index 0 is always a valid colour attachment slot.
        unsafe { self.pass.colorAttachments().objectAtIndexedSubscript(0) }
            .setTexture(Some(&target));
        let Some(encoder) = commands.renderCommandEncoderWithDescriptor(&self.pass) else {
            return Err(Skip::Commands);
        };
        encoder.setViewport(viewport);
        match (&scaled, &self.copy_pipeline) {
            (Some(scaled), Some(copy)) => {
                encoder.setRenderPipelineState(copy);
                // SAFETY: texture slot 0 exists in `rp_copy`, which takes nothing else.
                unsafe {
                    encoder.setFragmentTexture_atIndex(Some(scaled), 0);
                    encoder.drawPrimitives_vertexStart_vertexCount(
                        MTLPrimitiveType::Triangle,
                        0,
                        3,
                    );
                }
            }
            _ => {
                encoder.setRenderPipelineState(&pipeline);
                let sharpen = sharpen_amount(
                    sharpen_asked(&self.layer),
                    hdr,
                    luma_tex.width() as f64,
                    viewport.width,
                );
                let luma = scaled_luma.as_deref().unwrap_or(&luma_tex);
                self.draw_yuv(&encoder, luma, &chroma_tex, sharpen, extras);
            }
        }
        encoder.endEncoding();
        // SAFETY: index 0 is always a valid colour attachment slot. The reused descriptor must not
        // keep the drawable's texture alive until the next frame.
        unsafe { self.pass.colorAttachments().objectAtIndexedSubscript(0) }.setTexture(None);
        let device = self.device.clone();
        // Diagnostic: `RP_MEDIA_OVERLAY=0` leaves the overlay out, to measure the picture alone.
        let overlay = match self.overlay.take() {
            Some(made) => Some(made),
            None if std::env::var(OVERLAY_ENV).is_ok_and(|v| v == "0") => Some(Err(())),
            // Not yet when the app has given no maker: it may give one later.
            None => super::overlay::make(device).map(Ok),
        };
        if let Some(Ok(mut drawn)) = overlay {
            super::overlay::take_dirty();
            let layer = self.layer.clone();
            let planes = (&*luma_tex, &*chroma_tex);
            drawn.draw(&commands, &target, &layer, hdr, &mut || {
                self.backdrop(&commands, &pipeline, planes, viewport, (target.width(), target.height()))
            });
            self.overlay = Some(Ok(drawn));
        } else {
            self.overlay = overlay;
        }

        // The decoder may reuse the IOSurface as soon as the pixel buffer is released, so the
        // buffer and its texture wrappers must live until the GPU has sampled them. The block
        // owns them and Metal drops the block after the command buffer completes. It owns the
        // texture cache too, dropped last: a texture going back to a cache already freed (the
        // session ending with a frame still on the GPU) crashed in CoreVideo.
        let keep_alive = (luma, chroma, objc2_core_foundation::Type::retain(image), self.cache.clone());
        let completed = RcBlock::new(move |_: NonNull<ProtocolObject<dyn MTLCommandBuffer>>| {
            let _ = &keep_alive;
        });
        // SAFETY: a valid block with the signature Metal expects; Metal copies it.
        unsafe { commands.addCompletedHandler(RcBlock::as_ptr(&completed)) };

        let drawable: &ProtocolObject<dyn MTLDrawable> = ProtocolObject::from_ref(drawable);
        if transaction {
            // The layer presents with the caller's transaction: scheduled first, then presented
            // (CAMetalLayer.h). Outside the policy: no claim to give back, nothing counted.
            commands.commit();
            commands.waitUntilScheduled();
            drawable.present();
            return Ok(());
        }
        let slot = drawable.drawableID() % self.flight.decoded_at.len();
        // 0 marks a frame that is not timed (see `FrameTimes::timed`).
        let decoded_us = if times.timed { times.decoded_us } else { 0 };
        self.flight.decoded_at[slot].store(decoded_us, Relaxed);
        self.flight.redraw[slot].store(times.redraw, Relaxed);
        self.flight.claimed_at[slot].store(claimed_us.max(1), Relaxed);
        let on_presented = self
            .on_presented
            .get_or_insert_with(|| presented_handler(&self.flight, shared));
        // SAFETY: a valid block with the signature Metal expects; Metal copies it.
        unsafe { drawable.addPresentedHandler(RcBlock::as_ptr(on_presented)) };

        // A scheduled frame is handed over now and shown at its time; its latency counts up to
        // that time, not up to this call.
        let wait = times.present_at - CACurrentMediaTime();
        if wait > 0.0 {
            commands.presentDrawable_atTime(drawable, times.present_at);
        } else {
            // Not `presentDrawable:afterMinimumDuration:`, the call for a variable-refresh
            // display: tried on the MacBook's ProMotion panel with 8.33 ms (2026-12-16). In a
            // window decode to glass went from 4.9 to 22.6 ms; full screen it was no faster,
            // with vertical sync off or on (11.7 against 10.7 and 11.5 ms the same hour). Again
            // once the compositor no longer tone-mapped HDR, full screen (34 s runs, decode to
            // glass p50/p95): plain 5.4/8.4 and 5.3/7.6 ms, 8.33 ms 8.4/13.3, 16.67 ms 40 to 44
            // with 230 to 270 frames dropped. The panel's refresh never followed the stream.
            commands.presentDrawable(drawable);
        }
        commands.commit();

        let presented_us = shared.us(Instant::now()) + (wait.max(0.0) * 1e6) as u64;
        if !times.redraw {
            counters.presented.fetch_add(1, Relaxed);
            if !times.timed {
                counters.untimed_presented.fetch_add(1, Relaxed);
            }
        }
        if times.timed {
            Counters::record(
                &counters.last_present_us,
                &counters.present_us_sum,
                presented_us.saturating_sub(times.decoded_us),
            );
            Counters::record(
                &counters.last_total_us,
                &counters.total_us_sum,
                presented_us.saturating_sub(times.arrival_us),
            );
        }
        Ok(())
    }

    /// Draws the Y and CbCr planes through `rp_fragment` into the encoder's target.
    fn draw_yuv(
        &self,
        encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
        luma: &ProtocolObject<dyn MTLTexture>,
        chroma: &ProtocolObject<dyn MTLTexture>,
        sharpen: f32,
        (deband, cubic): (bool, bool),
    ) {
        // Shown on a 10-bit panel, and on macOS drawn into a 10-bit target too: the dither's step.
        let hdr = self.pipeline.as_ref().map(|(f, _)| *f) == Some(HDR_TARGET);
        let tick = self.tick.get();
        self.tick.set(tick.wrapping_add(1));
        let filters = Filters::new(sharpen, deband, cubic, hdr, tick);
        draw_planes(encoder, &self.uniforms, &filters, luma, chroma);
    }

    /// The MetalFX path: converts the planes to RGB at stream size, has the scaler enlarge that
    /// to `shown`, and returns the enlarged texture for the caller to draw. `None` when MetalFX
    /// refuses these sizes, and the caller then draws the plain way.
    /// The picture drawn again, plainly, at a quarter of `drawable` (its pixels) with its
    /// letterbox, into `self.backdrop`: what the overlay's glass blurs.
    fn backdrop(
        &mut self,
        commands: &ProtocolObject<dyn MTLCommandBuffer>,
        pipeline: &ProtocolObject<dyn MTLRenderPipelineState>,
        (luma, chroma): (&ProtocolObject<dyn MTLTexture>, &ProtocolObject<dyn MTLTexture>),
        viewport: MTLViewport,
        drawable: (usize, usize),
    ) -> Option<Retained<ProtocolObject<dyn MTLTexture>>> {
        const SHRINK: usize = 4;
        let (width, height) = ((drawable.0 / SHRINK).max(1), (drawable.1 / SHRINK).max(1));
        let format = self.pipeline.as_ref()?.0;
        if !self.backdrop.as_ref().is_some_and(|t| t.width() == width && t.height() == height && t.pixelFormat() == format) {
            // SAFETY: a 2D descriptor with a non-zero size.
            let descriptor = unsafe { MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(format, width, height, false) };
            descriptor.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
            descriptor.setStorageMode(MTLStorageMode::Private);
            self.backdrop = Some(self.device.newTextureWithDescriptor(&descriptor)?);
        }
        let texture = self.backdrop.clone()?;
        let pass = MTLRenderPassDescriptor::renderPassDescriptor();
        // SAFETY: index 0 is always a valid colour attachment slot.
        let attachment = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
        attachment.setTexture(Some(&texture));
        // Black where the letterbox is, as on screen.
        attachment.setLoadAction(MTLLoadAction::Clear);
        attachment.setClearColor(MTLClearColor { red: 0.0, green: 0.0, blue: 0.0, alpha: 1.0 });
        attachment.setStoreAction(MTLStoreAction::Store);
        let encoder = commands.renderCommandEncoderWithDescriptor(&pass)?;
        let s = SHRINK as f64;
        encoder.setViewport(MTLViewport {
            originX: viewport.originX / s,
            originY: viewport.originY / s,
            width: viewport.width / s,
            height: viewport.height / s,
            ..viewport
        });
        encoder.setRenderPipelineState(pipeline);
        self.draw_yuv(&encoder, luma, chroma, 0.0, (false, false));
        encoder.endEncoding();
        Some(texture)
    }

    fn upscaled(
        &mut self,
        commands: &ProtocolObject<dyn MTLCommandBuffer>,
        pipeline: &ProtocolObject<dyn MTLRenderPipelineState>,
        format: MTLPixelFormat,
        (luma, chroma): (&ProtocolObject<dyn MTLTexture>, &ProtocolObject<dyn MTLTexture>),
        shown: (usize, usize),
        extras: (bool, bool),
    ) -> Option<Retained<ProtocolObject<dyn MTLTexture>>> {
        self.upscaler_for(((luma.width(), luma.height()), shown, format), true)?;
        let (_, Some(upscaler)) = self.upscaler.as_ref()? else {
            return None;
        };
        let source = upscaler.source.as_ref()?;

        // SAFETY: index 0 is always a valid colour attachment slot.
        let attachment = unsafe { self.pass.colorAttachments().objectAtIndexedSubscript(0) };
        attachment.setTexture(Some(source));
        let encoder = commands.renderCommandEncoderWithDescriptor(&self.pass)?;
        encoder.setRenderPipelineState(pipeline);
        // No sharpening here: the scaler does its own.
        self.draw_yuv(&encoder, luma, chroma, 0.0, extras);
        encoder.endEncoding();

        // SAFETY: both textures were made for this scaler's sizes, format and usages.
        unsafe {
            upscaler.scaler.setColorTexture(Some(source));
            upscaler.scaler.setOutputTexture(Some(&upscaler.scaled));
            upscaler.scaler.encodeToCommandBuffer(commands);
        }
        Some(upscaler.scaled.clone())
    }

    /// The cubic chroma filter's first half: the CbCr plane through `rp_chroma_up` into a texture
    /// of the Y plane's size. On 1080p shown at 4K it costs half what filtering each shown pixel
    /// did (see `shader_cost`). `None` when that can't be built; the caller then filters per pixel.
    fn enlarge_chroma(
        &mut self,
        commands: &ProtocolObject<dyn MTLCommandBuffer>,
        luma: &ProtocolObject<dyn MTLTexture>,
        chroma: &ProtocolObject<dyn MTLTexture>,
    ) -> Option<Retained<ProtocolObject<dyn MTLTexture>>> {
        let format = chroma.pixelFormat();
        if self.chroma_up.as_ref().map(|(f, _)| *f) != Some(format) {
            let descriptor = MTLRenderPipelineDescriptor::new();
            descriptor.setVertexFunction(self.library.newFunctionWithName(ns_string!("rp_vertex")).as_deref());
            descriptor.setFragmentFunction(self.library.newFunctionWithName(ns_string!("rp_chroma_up")).as_deref());
            // SAFETY: index 0 is always a valid colour attachment slot.
            unsafe { descriptor.colorAttachments().objectAtIndexedSubscript(0) }.setPixelFormat(format);
            let state = self.device.newRenderPipelineStateWithDescriptor_error(&descriptor).ok()?;
            self.chroma_up = Some((format, state));
        }
        let size = (luma.width(), luma.height());
        let fits = self
            .chroma_enlarged
            .as_ref()
            .is_some_and(|t| (t.width(), t.height()) == size && t.pixelFormat() == format);
        if !fits {
            // SAFETY: a 2D descriptor with a non-zero size and a renderable format.
            let descriptor = unsafe {
                MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                    format, size.0, size.1, false,
                )
            };
            descriptor.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
            descriptor.setStorageMode(MTLStorageMode::Private);
            self.chroma_enlarged = Some(self.device.newTextureWithDescriptor(&descriptor)?);
        }
        let (_, pipeline) = self.chroma_up.as_ref()?;
        let target = self.chroma_enlarged.clone()?;
        // SAFETY: index 0 is always a valid colour attachment slot.
        unsafe { self.pass.colorAttachments().objectAtIndexedSubscript(0) }.setTexture(Some(&target));
        let encoder = commands.renderCommandEncoderWithDescriptor(&self.pass)?;
        encoder.setRenderPipelineState(pipeline);
        // SAFETY: texture slot 1 is the one `rp_chroma_up` reads; it takes nothing else.
        unsafe {
            encoder.setFragmentTexture_atIndex(Some(chroma), 1);
            encoder.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3);
        }
        encoder.endEncoding();
        Some(target)
    }

    /// The HDR path: has the scaler enlarge the Y plane, PQ values as they are, to `shown`, and
    /// returns it for `rp_fragment` to read in place of the plane. `None` when MetalFX refuses.
    fn upscaled_luma(
        &mut self,
        commands: &ProtocolObject<dyn MTLCommandBuffer>,
        luma: &ProtocolObject<dyn MTLTexture>,
        shown: (usize, usize),
    ) -> Option<Retained<ProtocolObject<dyn MTLTexture>>> {
        let key = ((luma.width(), luma.height()), shown, luma.pixelFormat());
        let upscaler = self.upscaler_for(key, false)?;
        // SAFETY: the plane has this scaler's input size and format; the output was made for it.
        unsafe {
            upscaler.scaler.setColorTexture(Some(luma));
            upscaler.scaler.setOutputTexture(Some(&upscaler.scaled));
            upscaler.scaler.encodeToCommandBuffer(commands);
        }
        Some(upscaler.scaled.clone())
    }

    /// The scaler for `key`, built when the one kept is for other sizes or formats; `None` when
    /// MetalFX refuses them. `source`: with a texture to draw the RGB picture into.
    fn upscaler_for(&mut self, key: UpscaleKey, source: bool) -> Option<&Upscaler> {
        if self.upscaler.as_ref().map(|(k, _)| *k) != Some(key) {
            let built = Upscaler::new(&self.device, key, source);
            // Once per format: a window being resized builds one a frame.
            if self.upscaler.as_ref().map(|(k, _)| k.2) != Some(key.2) {
                let verdict = if built.is_some() { "on" } else { "refused" };
                eprintln!(
                    "media: MetalFX upscale {verdict}, {}x{} to {}x{}, {:?}",
                    key.0.0, key.0.1, key.1.0, key.1.1, key.2
                );
            }
            self.upscaler = Some((key, built));
        }
        self.upscaler.as_ref()?.1.as_ref()
    }

    fn plane_texture(
        &self,
        image: &CVImageBuffer,
        plane: usize,
        format: MTLPixelFormat,
    ) -> Option<CFRetained<CVMetalTexture>> {
        let mut texture: *mut CVMetalTexture = ptr::null_mut();
        // SAFETY: valid cache and pixel buffer; `plane` is 0 or 1 of a bi-planar buffer and the
        // size is that plane's own; `texture` receives a +1 object.
        let status = unsafe {
            CVMetalTextureCache::create_texture_from_image(
                None,
                &self.cache,
                image,
                None,
                format,
                CVPixelBufferGetWidthOfPlane(image, plane),
                CVPixelBufferGetHeightOfPlane(image, plane),
                plane,
                NonNull::from(&mut texture),
            )
        };
        let texture = NonNull::new(texture).filter(|_| status == 0)?;
        // SAFETY: a Create function returned it, so we own one reference.
        Some(unsafe { CFRetained::from_raw(texture) })
    }
}

impl Flight {
    /// The refresh rate of the display the layer is on, which its owner stores on the layer
    /// as the number `rpRefresh`; `None` when nobody did.
    pub(super) fn refresh_hz(&self) -> Option<f64> {
        // SAFETY: `valueForKey:` takes a string and returns an object or nil; CALayer answers
        // nil for a key nobody set.
        let value: Option<Retained<AnyObject>> =
            unsafe { msg_send![&*self.layer, valueForKey: ns_string!("rpRefresh")] };
        let hz = value?.downcast_ref::<NSNumber>()?.doubleValue();
        (hz.is_finite() && hz >= 1.0).then_some(hz)
    }

    /// When to present `frame`:
    /// - On a Mac at lowest latency, separate bursts by up to 8 ms ([`BurstPacer`]).
    /// - With a playback buffer asked for (`rpBuffer`, milliseconds,
    ///   [`crate::pace::Playout`]), its turn in the buffer, on any screen; [`Pace::Drop`] for a
    ///   frame the buffer has no room for.
    /// - With a buffer asked for, on a fast screen, that time moved onto the screen's refreshes
    ///   ([`crate::pace::RefreshPacer`]). A screen of under [`PACE_MIN_REFRESH`] keeps a 60 fps
    ///   stream's beat by its own refresh.
    ///
    /// Never waits: the caller is the decoder, and holding its thread backed the decoder up until
    /// a frame was dropped and the stream waited a second for an IDR (seen 2026-12-13).
    fn pace(&self, frame: &Frame, now_us: u64) -> Pace {
        let now = CACurrentMediaTime();
        let ready = now - now_us.saturating_sub(frame.times.decoded_us) as f64 / 1e6;
        // `rpBuffer`: milliseconds, 0 for none, negative for the automatic depth.
        let asked = env_parse(BUFFER_ENV).unwrap_or_else(|| layer_int(&self.layer, ns_string!("rpBuffer")));
        let depth = (asked >= 0).then(|| asked.min(PLAYOUT_MAX_MS) as f64 / 1e3);
        // When the frame is free to go: decoded, or its turn in the buffer.
        let mut at = now;
        let mut free = ready;
        if depth != Some(0.0) {
            match lock(&self.playout).turn(ready, depth) {
                Some(turn) => (at, free) = (turn.max(now), turn),
                None => return Pace::Drop,
            }
        }
        let override_pace = env_parse::<u8>(PACE_ENV);
        if cfg!(target_os = "macos") && depth == Some(0.0) && override_pace.is_none() {
            at = at.max(lock(&self.burst).turn(ready));
        }
        let refresh = self.refresh_hz();
        // Only with a buffer asked for: it holds each frame 10 ms on average (decode to glass
        // 35 against 25 ms in a window on a 120 Hz screen, PPLAY, 2026-12-14), and Lowest
        // Latency, the default, is for the picture straight out. Without it the picture goes 55
        // to 65 fps by turns (seen 2026-12-13); Balanced and Smoothest keep it even.
        let fast = depth != Some(0.0) && refresh.is_some_and(|hz| hz >= PACE_MIN_REFRESH);
        if override_pace.map_or(fast, |v| v != 0) {
            at = lock(&self.pacer).slot(free, at, self.last_shown(), refresh.unwrap_or(120.0));
        }
        // Less than half a millisecond ahead is not worth a wait.
        if at - now > 0.0005 { Pace::At(at) } else { Pace::Now }
    }

    /// Whether the layer's owner asks for generated frames right now.
    pub(super) fn high_rate(&self) -> bool {
        layer_flag(&self.layer, ns_string!("rpFrameGen120")) && self.refresh_hz().is_some_and(|hz| hz >= 120.0)
    }

    pub(super) fn framegen_asked(&self) -> bool {
        framegen_asked(&self.layer)
    }

    /// When a drawable last reached the screen, in seconds on the `CACurrentMediaTime` clock;
    /// 0 before the first.
    pub(super) fn last_shown(&self) -> f64 {
        f64::from_bits(self.shown_host.load(Relaxed))
    }

    /// Feeds `event`, which happened at `now` (µs since the sink's epoch), to the policy, with
    /// the event's own frame if it brings one, and wakes the present thread when the policy
    /// asks.
    pub(super) fn apply(&self, now: Us, event: Event, hand: Option<Slot>) -> Applied {
        let mut state = lock(&self.presenting);
        let applied = self.advance(&mut state, now, event, hand);
        drop(state);
        if applied.step.kick {
            self.wake.notify_one();
        }
        applied
    }

    fn advance(&self, state: &mut Presenting, now: Us, event: Event, hand: Option<Slot>) -> Applied {
        let before = state.policy.waiting_picture();
        let applied = state.apply(now, event, hand);
        if before.is_some() && before != state.policy.waiting_picture() {
            self.slot_changed.notify_one();
        }
        applied
    }

    /// A shown callback can beat the next frame while the present thread wakes too late.
    /// Let it take the held picture first. Only the pace thread waits, without the queue
    /// lock, and the budget starts when the incoming frame was decoded.
    pub(super) fn allow_handoff(&self, queued: Instant) {
        let budget = Duration::from_millis(2).saturating_sub(queued.elapsed());
        if budget.is_zero() {
            return;
        }
        let state = lock(&self.presenting);
        self.wait_for_slot(state, budget);
    }

    fn wait_for_slot(&self, state: MutexGuard<'_, Presenting>, budget: Duration) {
        let Some(id) = state.policy.waiting_picture() else { return };
        drop(
            self.slot_changed
                .wait_timeout_while(state, budget, |s| s.policy.waiting_picture() == Some(id))
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        );
    }

    /// [`Flight::apply`] for an event that brings no frame and hands none out (`Configure`,
    /// `Shown`, `Probed`, `Asked`).
    pub(super) fn step(&self, now: Us, event: Event) -> Step {
        let applied = self.apply(now, event, None);
        debug_assert!(
            applied.draw.is_none() && applied.evicted.is_none(),
            "{event:?} moved a frame"
        );
        applied.step
    }

    /// Wakes the present thread to see that the sink is going away.
    pub(super) fn wake_all(&self) {
        let _held = lock(&self.presenting);
        self.wake.notify_all();
    }

    pub(super) fn snapshot(&self) -> Snapshot {
        lock(&self.presenting).snapshot()
    }

    /// The next id the policy may know a frame by.
    pub(super) fn next_id(&self) -> FrameId {
        FrameId(self.next_id.fetch_add(1, Relaxed))
    }

    /// The recovery probe, on the present thread when the policy answers [`Decision::Probe`]:
    /// while the layer is closed as slow nothing is presented, so no presented handler may
    /// come to re-open it. Asks for a drawable and releases it unpresented. `nextDrawable` can
    /// block for a second; this thread draws nothing meanwhile, and the layer is closed anyway.
    fn probe(&self, shared: &Shared) {
        // A panic must not leave the policy waiting for a `Probed` that never comes.
        let got = catch_unwind(AssertUnwindSafe(|| {
            autoreleasepool(|_| self.layer.nextDrawable().is_some())
        }))
        .unwrap_or(false);
        self.step(shared.us(Instant::now()), Event::Probed { got });
    }

    /// Takes the layer's next drawable for frame `id`, which holds a claim. Called without the
    /// presenter lock, so a slow call holds up nobody else. `nextDrawable` can block for a
    /// second. `None`: the policy gave the frame up, and it is counted.
    fn next_drawable(
        &self,
        shared: &Shared,
        id: FrameId,
        queued: Instant,
    ) -> Option<Retained<ProtocolObject<dyn CAMetalDrawable>>> {
        let asked = Instant::now();
        let drawable = self.layer.nextDrawable();
        // Rounded up: `took_us` is over the slow limit exactly when the call was.
        let took_us = asked.elapsed().as_nanos().div_ceil(1_000) as u64;
        let got = drawable.is_some();
        let step = self.step(shared.us(Instant::now()), Event::Asked { id, took_us, got });
        // The whole wait of this frame: from the decode callback to here.
        shared
            .counters
            .max_drawable_wait_us
            .fetch_max(queued.elapsed().as_micros() as u64, Relaxed);
        if let Decision::Skip(why) = step.decision {
            shared.counters.skips.add(why);
        }
        drawable.filter(|_| step.decision == Decision::Draw { id })
    }
}

/// Decode callback, `direct` mode: hands `frame` to the pace thread with the time [`Flight::pace`]
/// gives it, or drops it when the playback buffer has no room. The callback never draws or
/// waits.
pub(super) fn on_frame(shared: &Shared, frame: Frame) {
    let Some(flight) = &shared.flight else {
        on_frame_within(shared, frame, true, Duration::ZERO, 0);
        return;
    };
    drop_trace::note(frame.times.decoded_us, drop_trace::Step::Decoded { arrival_us: frame.times.arrival_us });
    // Drawn on the pace thread, never here: this is the decoder's callback thread, and the
    // decoder delivers nothing more while it draws.
    match flight.pace(&frame, shared.us(Instant::now())) {
        Pace::Now => shared.paced.hold(0.0, frame, &shared.counters),
        Pace::At(at) => shared.paced.hold(at, frame, &shared.counters),
        Pace::Drop => {
            shared.counters.dropped_superseded.fetch_add(1, Relaxed);
        }
    }
}

/// [`on_frame`] for a caller that says how long a generated frame may be held and how many
/// drawables the frame may claim beyond the usual limit (see [`DrawableLedger::claim`]).
/// `real`: a decoded frame of the stream, not one made by frame generation; a generated frame
/// that is given up counts as [`Skip::GeneratedLate`], never as a drop, and a real one is
/// held without a deadline (`wait` is ignored). False when the frame was given up before this
/// returned; a held frame's end is counted where it happens.
pub(super) fn on_frame_within(
    shared: &Shared,
    frame: Frame,
    real: bool,
    wait: Duration,
    extra: u32,
) -> bool {
    let Some(flight) = &shared.flight else {
        return true;
    };
    let id = flight.next_id();
    let kind = if real { Kind::Real } else { Kind::Generated };
    let hold_us = u32::try_from(wait.as_micros()).unwrap_or(u32::MAX);
    let event = Event::Frame {
        id,
        kind,
        hold_us,
        extra,
    };
    let hand = Slot { id, kind, frame };
    let applied = flight.apply(shared.us(Instant::now()), event, Some(hand));
    // A held real frame this one replaced (newest wins): counted by its skip reason in
    // `settle`, and here by its path.
    if applied.evicted.as_ref().is_some_and(|(slot, _)| slot.kind == Kind::Real) {
        shared.counters.replaced_held.fetch_add(1, Relaxed);
    }
    settle(shared, flight, applied, Some(id))
}

/// [`super::overlay::draw_now`], on the main thread: the newest picture drawn into a drawable
/// of its own, outside the policy (it claims none and counts as no frame), and presented with
/// the main thread's transaction. Only under the presenter lock is the layer set to present
/// that way, and the present thread draws only under it too, so its frames never wait on a
/// transaction.
pub(super) fn draw_now(shared: &Shared) -> bool {
    let Some(image) = shared.newest.image() else { return false };
    let Some(mut presenter) = shared.presenter.as_ref().and_then(lock_briefly) else { return false };
    autoreleasepool(|_| {
        let layer = presenter.layer.clone();
        layer.setPresentsWithTransaction(true);
        let times = FrameTimes { arrival_us: 0, decoded_us: 0, timed: false, present_at: 0.0, ready: 0, redraw: true };
        let drawn = layer
            .nextDrawable()
            .is_some_and(|drawable| presenter.render(&drawable, &image, times, 0, shared, true).is_ok());
        layer.setPresentsWithTransaction(false);
        drawn
    })
}

/// Body of the present thread (`direct` mode): see [`Flight::run_present`].
pub(super) fn run_present(shared: &Weak<Shared>, flight: &Flight) {
    flight.run_present(shared);
}

impl Flight {
    /// Draws the frame the policy holds once a drawable is shown (the kept frame on `Visible`
    /// among them), gives it up when its time is out, and runs the recovery probe when the
    /// policy says so. Sleeps on [`Flight::wake`] until a kick or the policy's `wake_at`, and
    /// ends once the sink raises `present_stop`.
    fn run_present(&self, shared: &Weak<Shared>) {
        interactive_qos();
        let mut presenting = lock(&self.presenting);
        loop {
            let Some(strong) = shared.upgrade() else {
                return;
            };
            if strong.present_stop.load(Relaxed) {
                return;
            }
            let now = strong.us(Instant::now());
            let applied = self.advance(&mut presenting, now, Event::Poll, None);
            let probe = applied.step.decision == Decision::Probe;
            if probe || applied.draw.is_some() || applied.evicted.is_some() {
                drop(presenting);
                // A panic must not end the thread: held frames would never be drawn again. A
                // draw that unwound has already ended its frame (`Unwound`).
                let settled = catch_unwind(AssertUnwindSafe(|| {
                    settle(&strong, self, applied, None);
                    if probe {
                        self.probe(&strong);
                    }
                }));
                if settled.is_err() {
                    eprintln!("media: the present thread caught a panic and goes on");
                }
                drop(strong);
                presenting = lock(&self.presenting);
                continue;
            }
            let wait = presenting.wake_at().map_or(PRESENT_IDLE, |at| {
                Duration::from_micros(at.saturating_sub(now)).min(PRESENT_IDLE)
            });
            drop(strong);
            presenting = self
                .wake
                .wait_timeout(presenting, wait)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
    }
}

/// Does what `applied` leaves to this thread, outside the lock: counts the frames it gave up
/// and draws while the policy hands frames on. `own`: the event's frame, if it brought one.
/// False when `own` was given up here.
fn settle(shared: &Shared, flight: &Flight, applied: Applied, own: Option<FrameId>) -> bool {
    let Applied {
        step,
        draw,
        evicted,
        hand,
        ..
    } = applied;
    if let Some((slot, why)) = evicted {
        give_up(shared, &slot.frame, why);
    }
    let mut alive = true;
    if let (Decision::Skip(why), Some(slot)) = (step.decision, &hand) {
        give_up(shared, &slot.frame, why);
        alive = false;
    }
    drop(hand);
    let mut next = draw;
    while let Some(slot) = next {
        let mine = Some(slot.id) == own;
        let (drawn, then) = draw_slot(shared, flight, slot);
        alive &= drawn || !mine;
        next = then;
    }
    alive
}

/// Counts `frame` as given up for `why`.
fn give_up(shared: &Shared, frame: &Frame, why: Skip) {
    let waited = frame.queued.elapsed().as_micros() as u64;
    shared
        .counters
        .max_drawable_wait_us
        .fetch_max(waited, Relaxed);
    shared.counters.skips.add(why);
    drop_trace::note(shared.us(Instant::now()), drop_trace::Step::GivenUp);
}

/// Draws the frame in `slot`, which holds a drawable claim; the policy gives the claim back if
/// nothing was presented. The drawable is taken first and the presenter lock only for the draw
/// itself. Returns whether it was presented, and the held frame the policy hands on next.
fn draw_slot(shared: &Shared, flight: &Flight, slot: Slot) -> (bool, Option<Slot>) {
    let Slot { id, kind, frame } = slot;
    let redraw = frame.times.redraw;
    let unwound = Unwound {
        flight,
        epoch: shared.epoch,
        id,
    };
    let claimed_us = shared.us(Instant::now());
    // Callback threads have no autorelease pool of their own, and the drawable must be released
    // promptly: CAMetalLayer only recycles a drawable once it is deallocated.
    let rendered = autoreleasepool(|_| {
        let drawable = flight.next_drawable(shared, id, frame.queued)?;
        let now_us = shared.us(Instant::now());
        drop_trace::note(now_us, drop_trace::Step::Drawn { waited_us: now_us.saturating_sub(claimed_us) });
        Some((|| {
            let presenter = shared.presenter.as_ref().ok_or(Skip::NoPipeline)?;
            let mut presenter = lock_briefly(presenter).ok_or(Skip::PresenterBusy)?;
            presenter.render(&drawable, &frame.image, frame.times, claimed_us, shared, false)
        })())
    });
    std::mem::forget(unwound); // the frame ends below, or ended in `next_drawable`
    let Some(rendered) = rendered else {
        return (false, None); // given up and counted by `next_drawable`
    };
    let drawn = rendered.is_ok();
    let event = match rendered {
        Ok(()) => Event::Drawn { id },
        Err(why) => Event::Refused { id, why },
    };
    if drawn && kind == Kind::Generated && !redraw {
        shared.counters.generated.fetch_add(1, Relaxed);
    }
    let Applied {
        step,
        draw,
        evicted,
        ..
    } = flight.apply(shared.us(Instant::now()), event, None);
    if let Some((slot, why)) = evicted {
        give_up(shared, &slot.frame, why);
    }
    if let Decision::Skip(why) = step.decision {
        give_up(shared, &frame, why);
    }
    (drawn, draw)
}

/// Ends a claimed frame whose draw unwound (a panic in `nextDrawable` or `render`, which the
/// callers catch) before it was drawn or refused: without it the frame stays in the policy's
/// `drawing` latch, holds its drawable claim for good, and nothing is drawn again. Not counted
/// as a skip: the panic lost it. It knows only the flight (the policy's lock and the present
/// thread's wake) and the sink's epoch.
struct Unwound<'a> {
    flight: &'a Flight,
    epoch: Instant,
    id: FrameId,
}

impl Drop for Unwound<'_> {
    fn drop(&mut self) {
        let event = Event::Refused {
            id: self.id,
            why: Skip::Commands,
        };
        let now = Instant::now().saturating_duration_since(self.epoch);
        // `Refused` hands no frame out; a held frame is left to the present thread, which the
        // policy's kick wakes.
        drop(self.flight.apply(now.as_micros() as u64, event, None));
    }
}

/// Locks `m` without ever waiting long: a callback that draws gives its frame up instead.
fn lock_briefly<T>(m: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    for _ in 0..LOCK_TRIES {
        match m.try_lock() {
            Ok(guard) => return Some(guard),
            Err(TryLockError::Poisoned(poisoned)) => return Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => std::thread::sleep(LOCK_PAUSE),
        }
    }
    None
}

/// The block Metal calls (on its own thread) when a drawable has reached the screen or has been
/// skipped. It does the glass accounting and gives the drawable's claim back.
fn presented_handler(flight: &Arc<Flight>, shared: &Shared) -> PresentedBlock {
    let flight = Arc::clone(flight);
    let counters = Arc::clone(&shared.counters);
    let epoch = shared.epoch;
    RcBlock::new(move |drawable: NonNull<ProtocolObject<dyn MTLDrawable>>| {
        // A panic must not unwind into Metal's callback thread.
        let _ = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: Metal passes the live drawable the handler was registered on.
            let drawable = unsafe { drawable.as_ref() };
            let now_us = Instant::now().saturating_duration_since(epoch).as_micros() as u64;
            // `presentedTime` is on the CACurrentMediaTime clock. MTLDrawable.h: 0 when the
            // frame "has not been presented or has been skipped"; counted apart, never as on
            // glass.
            let shown_at = drawable.presentedTime();
            if shown_at > 0.0 {
                flight.shown_host.store(shown_at.to_bits(), Relaxed);
                let slot = drawable.drawableID() % flight.claimed_at.len();
                let claimed_us = flight.claimed_at[slot].load(Relaxed);
                // Claim to this callback, not to `presentedTime`: the callback is what frees the
                // ledger slot, so its latency is what starves the next claim.
                if claimed_us != 0 {
                    let took_us = now_us.saturating_sub(claimed_us);
                    counters.max_claim_to_shown_us.fetch_max(took_us, Relaxed);
                    counters.claim_to_shown.record(now_us, took_us);
                }
                // Map it onto our clock through "now" on both; it may lie slightly in the future.
                let ago_us = ((CACurrentMediaTime() - shown_at) * 1e6) as i64;
                let shown_us = now_us.saturating_add_signed(-ago_us);
                drop_trace::note(now_us, drop_trace::Step::Shown { shown_us: Some(shown_us) });
                let slot = drawable.drawableID() % flight.decoded_at.len();
                let decoded_us = flight.decoded_at[slot].load(Relaxed);
                if !flight.redraw[slot].load(Relaxed) {
                    lock(&counters.display_meter).shown(shown_at);
                }
                counters.on_glass.fetch_add(1, Relaxed);
                if decoded_us == 0 {
                    counters.untimed_on_glass.fetch_add(1, Relaxed);
                } else {
                    counters.glass_latency.record(now_us, shown_us.saturating_sub(decoded_us));
                    Counters::record(
                        &counters.last_glass_us,
                        &counters.glass_us_sum,
                        shown_us.saturating_sub(decoded_us),
                    );
                }
            } else {
                counters.glass_unreported.fetch_add(1, Relaxed);
                drop_trace::note(now_us, drop_trace::Step::Shown { shown_us: None });
            }
            let presented = shown_at > 0.0;
            flight.step(now_us, Event::Shown { presented });
        }));
    })
}

impl Upscaler {
    /// `with_source`: a texture at stream size for the RGB picture; without, the caller hands the
    /// scaler a texture of its own (the Y plane).
    fn new(
        device: &ProtocolObject<dyn MTLDevice>,
        (source, shown, format): UpscaleKey,
        with_source: bool,
    ) -> Option<Self> {
        // SAFETY: plain property setters on a new descriptor, then a constructor that answers
        // nil for sizes or formats it does not support.
        let scaler = unsafe {
            let descriptor = MTLFXSpatialScalerDescriptor::new();
            descriptor.setInputWidth(source.0);
            descriptor.setInputHeight(source.1);
            descriptor.setOutputWidth(shown.0);
            descriptor.setOutputHeight(shown.1);
            descriptor.setColorTextureFormat(format);
            descriptor.setOutputTextureFormat(format);
            // Gamma-encoded BT.709, or PQ for the HDR Y plane: both perceptually even.
            descriptor.setColorProcessingMode(MTLFXSpatialScalerColorProcessingMode::Perceptual);
            descriptor.newSpatialScalerWithDevice(device)?
        };
        let texture = |(width, height): (usize, usize), usage: MTLTextureUsage| {
            // SAFETY: a 2D descriptor with a non-zero size and a renderable format.
            let descriptor = unsafe {
                MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                    format, width, height, false,
                )
            };
            descriptor.setUsage(usage | MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
            descriptor.setStorageMode(MTLStorageMode::Private);
            device.newTextureWithDescriptor(&descriptor)
        };
        // SAFETY: getters on the scaler just created.
        let (source_usage, scaled_usage) =
            unsafe { (scaler.colorTextureUsage(), scaler.outputTextureUsage()) };
        Some(Self {
            source: if with_source { Some(texture(source, source_usage)?) } else { None },
            scaled: texture(shown, scaled_usage)?,
            scaler,
        })
    }
}

/// Dropped frames within [`GOVERNOR_WINDOW`] drawn frames that suspend deband and the cubic
/// chroma filter: the GPU is not keeping up with them on.
const GOVERNOR_DROPS: u64 = 3;
const GOVERNOR_WINDOW: u64 = 120;
/// Drawn frames the filters stay off after a suspension: 30 s at 60 fps, doubling each time
/// they are suspended again, up to 8 min. A clean stretch of the current length resets it.
const GOVERNOR_REST: u64 = 1_800;
const GOVERNOR_REST_MAX: u64 = 28_800;

/// Turns deband and the cubic chroma filter off while frames are being dropped, and tries them
/// again after a rest. Counts drawn frames, not time. Switching both filters off clears it, so
/// off-and-on in the menu tries again at once.
#[derive(Debug)]
struct Governor {
    frame: u64,
    /// Start of the current window: frame number and the drop total then.
    window: (u64, u64),
    /// Frame at which suspended filters come back.
    resume_at: Option<u64>,
    rest: u64,
    /// Frame since which the filters have run without a suspension.
    clean_since: u64,
}

impl Governor {
    fn new() -> Self {
        Self::new_at(0, 0)
    }

    /// A fresh start at `frame`, with `drops` counted so far.
    fn new_at(frame: u64, drops: u64) -> Self {
        Self {
            frame,
            window: (frame, drops),
            resume_at: None,
            rest: GOVERNOR_REST,
            clean_since: frame,
        }
    }

    /// Called once per drawn frame with the sink's total of dropped frames and whether either
    /// filter is asked for. True when they may run in this frame.
    fn allow(&mut self, drops: u64, asked: bool) -> bool {
        self.frame += 1;
        if !asked {
            *self = Self::new_at(self.frame, drops);
            return true;
        }
        if let Some(at) = self.resume_at {
            if self.frame < at {
                return false;
            }
            self.resume_at = None;
            self.window = (self.frame, drops);
            self.clean_since = self.frame;
            eprintln!("media: picture filters back on");
        }
        if drops.saturating_sub(self.window.1) >= GOVERNOR_DROPS {
            self.resume_at = Some(self.frame + self.rest);
            eprintln!(
                "media: frames dropped; picture filters off for {} frames",
                self.rest
            );
            self.rest = (self.rest * 2).min(GOVERNOR_REST_MAX);
            return false;
        }
        if self.frame - self.window.0 >= GOVERNOR_WINDOW {
            self.window = (self.frame, drops);
        }
        if self.frame - self.clean_since >= self.rest {
            self.rest = GOVERNOR_REST;
            self.clean_since = self.frame;
        }
        true
    }
}

/// What `rp_fragment` does beyond the colour matrix; the shader's `Filters`, field for field.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
struct Filters {
    sharpen: f32,
    deband: f32,
    grain: f32,
    seed: f32,
    cubic: f32,
}

impl Filters {
    /// `tick` counts drawn frames, so the noise does not sit still on the picture.
    fn new(sharpen: f32, deband: bool, cubic: bool, hdr: bool, tick: u32) -> Self {
        // One step of the panel the target is shown on: 8 bits for SDR, 10 for HDR.
        let step = if hdr { 1.0 / 1023.0 } else { 1.0 / 255.0 };
        Self {
            sharpen,
            deband: if deband { DEBAND } else { 0.0 },
            grain: if deband { step } else { 0.0 },
            seed: (tick % 64) as f32 * 5.588_238,
            cubic: if cubic { 1.0 } else { 0.0 },
        }
    }
}

/// Binds the planes and constants `rp_fragment` reads and draws the full-screen triangle.
fn draw_planes(
    encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
    uniforms: &YuvToRgb,
    filters: &Filters,
    luma: &ProtocolObject<dyn MTLTexture>,
    chroma: &ProtocolObject<dyn MTLTexture>,
) {
    // SAFETY: texture slots 0 and 1 and buffer slots 0 and 1 exist in `rp_fragment`; the bytes
    // are copied by Metal during each call, `YuvToRgb` matches the shader's `Uniforms` layout
    // (four float4) and `Filters` the shader's struct of that name (five float).
    unsafe {
        encoder.setFragmentTexture_atIndex(Some(luma), 0);
        encoder.setFragmentTexture_atIndex(Some(chroma), 1);
        encoder.setFragmentBytes_length_atIndex(
            NonNull::from(uniforms).cast(),
            size_of::<YuvToRgb>(),
            0,
        );
        encoder.setFragmentBytes_length_atIndex(
            NonNull::from(filters).cast(),
            size_of::<Filters>(),
            1,
        );
        encoder.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3);
    }
}

/// The layer's owner asks for the sharpen filter by setting `rpSharpen` on the layer: 0 off, 1 to
/// 4 for Low to Very High ([`SHARPEN_LEVELS`]). A boolean `true`, as older apps set it, is Low.
fn sharpen_asked(layer: &CAMetalLayer) -> i64 {
    layer_int(layer, ns_string!("rpSharpen"))
}

/// The layer's owner asks for generated frames by setting the boolean `rpFrameGen` on the
/// layer (see `framegen`). Read per frame by `framegen`, and once more when the sink is made,
/// by [`default_present`], to pick the present mode for the whole stream.
fn framegen_asked(layer: &CAMetalLayer) -> bool {
    layer_flag(layer, ns_string!("rpFrameGen"))
}

/// A boolean the layer's owner stored on the layer under `key` (Core Animation layers store any
/// key); false when nobody set it. Callers read it per frame, so it can change mid-stream.
fn layer_flag(layer: &CAMetalLayer, key: &NSString) -> bool {
    // SAFETY: `valueForKey:` takes a string and returns an object or nil; CALayer answers nil
    // for a key nobody set.
    let value: Option<Retained<AnyObject>> = unsafe { msg_send![layer, valueForKey: key] };
    value.is_some_and(|v| v.downcast_ref::<NSNumber>().is_some_and(|n| n.boolValue()))
}

/// An integer the layer's owner stored on the layer under `key`; 0 when nobody set it.
fn layer_int(layer: &CAMetalLayer, key: &NSString) -> i64 {
    // SAFETY: as in `layer_flag`.
    let value: Option<Retained<AnyObject>> = unsafe { msg_send![layer, valueForKey: key] };
    value.and_then(|v| v.downcast_ref::<NSNumber>().map(|n| n.integerValue() as i64)).unwrap_or(0)
}

/// The layer key holding the person's colour choice (see [`ColorChoice::from_code`]): one for
/// SDR streams, one for HDR, so each keeps its own.
fn color_key(hdr: bool) -> &'static NSString {
    if hdr { ns_string!("rpColorHdr") } else { ns_string!("rpColor") }
}

/// The colour space the layer is tagged with. HDR is always BT.2100 PQ; SDR is BT.709 unless the
/// person chose a wider gamut.
fn colorspace_name(hdr: bool, gamut: Gamut) -> &'static CFString {
    // SAFETY: reading CoreGraphics' constants.
    unsafe {
        if hdr {
            return kCGColorSpaceITUR_2100_PQ;
        }
        match gamut {
            Gamut::Standard => kCGColorSpaceITUR_709,
            Gamut::Srgb => kCGColorSpaceSRGB,
            Gamut::DisplayP3 => kCGColorSpaceDisplayP3,
            Gamut::AdobeRgb => kCGColorSpaceAdobeRGB1998,
            Gamut::Vivid => kCGColorSpaceITUR_2020_sRGBGamma,
        }
    }
}

/// Sharpening is for an SDR picture that is being enlarged; at 1:1 or smaller it only adds
/// halos, and HDR is left alone (see [`SHARPEN_LEVELS`]). Levels past the last are the last.
fn sharpen_amount(level: i64, hdr: bool, source_width: f64, shown_width: f64) -> f32 {
    if level <= 0 || hdr || shown_width <= source_width {
        return 0.0;
    }
    SHARPEN_LEVELS[(level as usize).min(SHARPEN_LEVELS.len()) - 1]
}

/// Largest viewport with the video's aspect ratio that fits the drawable, centred.
fn letterbox(video: (f64, f64), drawable: (f64, f64)) -> MTLViewport {
    let scale = (drawable.0 / video.0).min(drawable.1 / video.1);
    let (width, height) = (video.0 * scale, video.1 * scale);
    MTLViewport {
        originX: (drawable.0 - width) / 2.0,
        originY: (drawable.1 - height) / 2.0,
        width,
        height,
        znear: 0.0,
        zfar: 1.0,
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and `LinkDelegate` does not implement
    // `Drop`.
    #[unsafe(super(NSObject))]
    #[ivars = Arc<Shared>]
    struct LinkDelegate;

    // SAFETY: NSObjectProtocol asks nothing beyond what NSObject provides.
    unsafe impl NSObjectProtocol for LinkDelegate {}

    // SAFETY: the protocol's one method, with the signature from CAMetalDisplayLink.h:
    // `- (void)metalDisplayLink:(CAMetalDisplayLink *)link needsUpdate:(CAMetalDisplayLinkUpdate *)update`.
    unsafe impl CAMetalDisplayLinkDelegate for LinkDelegate {
        #[unsafe(method(metalDisplayLink:needsUpdate:))]
        fn needs_update(&self, _link: &CAMetalDisplayLink, update: &CAMetalDisplayLinkUpdate) {
            // A panic must not unwind into CoreAnimation.
            let _ = catch_unwind(AssertUnwindSafe(|| on_display_tick(self.ivars(), update)));
        }
    }
);

impl LinkDelegate {
    fn new(shared: Arc<Shared>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(shared);
        // SAFETY: `init` is NSObject's designated initialiser and takes no arguments.
        unsafe { msg_send![super(this), init] }
    }
}

/// One display refresh wants a picture: draw the newest decoded frame, if a new one arrived
/// since the last refresh. Runs on the present thread; must not panic (it is called from
/// Objective-C).
fn on_display_tick(shared: &Shared, update: &CAMetalDisplayLinkUpdate) {
    let counters = &shared.counters;
    counters.display_ticks.fetch_add(1, Relaxed);
    let Some(presenter) = &shared.presenter else {
        return;
    };
    let frame = {
        let mut mailbox = lock(&shared.mailbox);
        let queued = mailbox.frames.len();
        let step = mailbox.pacer.tick(update.targetPresentationTimestamp(), queued);
        mailbox.frames.drain(..step.drop);
        counters.dropped_superseded.fetch_add(step.drop as u64, Relaxed);
        step.show.then(|| mailbox.frames.pop_front()).flatten()
    };
    let Some(frame) = frame else {
        return; // nothing due: the previous picture stays up and the drawable is not taken
    };
    let drawable = update.drawable();
    counters
        .max_drawable_wait_us
        .fetch_max(frame.queued.elapsed().as_micros() as u64, Relaxed);
    let claimed_us = shared.us(Instant::now());
    if let Err(reason) =
        lock(presenter).render(&drawable, &frame.image, frame.times, claimed_us, shared, false)
    {
        counters.skips.add(reason);
    }
}

/// Body of the sink's present thread: attaches a `CAMetalDisplayLink` for the layer to this
/// thread's run loop and runs it until the sink raises `present_stop`.
pub(super) fn run_display_link(shared: &Arc<Shared>) {
    let Some(presenter) = &shared.presenter else {
        return;
    };
    autoreleasepool(|_| {
        let layer = lock(presenter).layer.clone();
        let delegate = LinkDelegate::new(Arc::clone(shared));
        let link = CAMetalDisplayLink::initWithMetalLayer(CAMetalDisplayLink::alloc(), &layer);
        // The link holds its delegate weakly; `delegate` lives until this function returns.
        link.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        link.setPreferredFrameLatency(env_parse(LINK_LATENCY_ENV).unwrap_or(LINK_FRAME_LATENCY));
        let (min, max, preferred) = link_fps();
        link.setPreferredFrameRateRange(CAFrameRateRange::new(min, max, preferred));

        let run_loop = NSRunLoop::currentRunLoop();
        // SAFETY: reading Foundation's constant.
        let mode = unsafe { NSDefaultRunLoopMode };
        // SAFETY: this thread's own run loop and a valid mode; the link is removed again by
        // `invalidate` below, on the same thread.
        unsafe { link.addToRunLoop_forMode(&run_loop, mode) };
        while !shared.present_stop.load(Relaxed) {
            let paused = shared.hidden();
            if link.isPaused() != paused {
                link.setPaused(paused); // hidden: no callbacks, no drawables
            }
            // A paused link supplies no callbacks. Visibility and shutdown wake us
            // without waiting for the 50 ms run-loop timeout.
            if paused {
                std::thread::park_timeout(LINK_POLL);
                continue;
            }
            // One pool per pass, so each drawable is released as soon as its frame is drawn.
            let ran = autoreleasepool(|_| {
                let until = NSDate::dateWithTimeIntervalSinceNow(LINK_POLL.as_secs_f64());
                run_loop.runMode_beforeDate(mode, &until)
            });
            if !ran {
                std::thread::sleep(LINK_POLL); // no source attached: do not spin
            }
        }
        link.invalidate();
    });
}

/// The frame rate range for the display link; a malformed override falls back to [`LINK_FPS`]
/// (CAFrameRateRange raises on a range that is not `0 < min <= preferred <= max`).
fn link_fps() -> (f32, f32, f32) {
    let parsed = std::env::var(LINK_FPS_ENV).ok().and_then(|v| {
        let mut parts = v.split(':').map(|p| p.trim().parse::<f32>().ok());
        Some((parts.next()??, parts.next()??, parts.next()??))
    });
    parsed
        .filter(|&(min, max, preferred)| min > 0.0 && min <= preferred && preferred <= max)
        .unwrap_or(LINK_FPS)
}

fn env_parse<T: std::str::FromStr>(name: &str) -> Option<T> {
    std::env::var(name).ok()?.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_metal::{MTLOrigin, MTLRegion, MTLSize};

    fn flight(drawables: usize) -> Flight {
        Flight {
            layer: CAMetalLayer::new(),
            presenting: Presenting::new(drawables),
            wake: Condvar::new(),
            slot_changed: Condvar::new(),
            next_id: AtomicU64::new(0),
            decoded_at: Default::default(),
            redraw: Default::default(),
            claimed_at: Default::default(),
            shown_host: AtomicU64::new(0),
            pacer: Mutex::default(),
            burst: Mutex::default(),
            playout: Mutex::default(),
        }
    }

    /// Two drawables in flight, picture 2 waiting. Simulate the same next arrival
    /// with and without time for the present thread to take picture 2.
    #[test]
    fn handoff_preserves_a_picture_only_when_the_presenter_catches_up() {
        let mut raw: *mut CVImageBuffer = ptr::null_mut();
        // SAFETY: the output receives a retained buffer on success.
        let status = unsafe {
            objc2_core_video::CVPixelBufferCreate(
                None, 8, 8, u32::from_be_bytes(*b"BGRA"), None, NonNull::from(&mut raw),
            )
        };
        assert_eq!(status, 0);
        // SAFETY: take ownership of the reference just created.
        let image = unsafe { CFRetained::from_raw(NonNull::new(raw).unwrap()) };
        for catch_up in [false, true] {
            let f = flight(3);
            let submit = |i| {
                let id = FrameId(i);
                let kind = Kind::Real;
                let times = FrameTimes {
                    arrival_us: 0, decoded_us: 0, timed: true, present_at: 0.0, ready: 0, redraw: false,
                };
                let frame = Frame { image: image.clone(), times, queued: Instant::now() };
                f.apply(i * 16_667, Event::Frame { id, kind, hold_us: 0, extra: 0 }, Some(Slot { id, kind, frame }))
            };
            for i in 0..2 {
                let id = FrameId(i);
                assert_eq!(submit(i).draw.unwrap().id, id);
                f.step(i * 16_667, Event::Asked { id, took_us: 10, got: true });
                f.apply(i * 16_667, Event::Drawn { id }, None);
            }
            assert_eq!(submit(2).step.decision, Decision::Wait);
            // A stale overlay wake must leave the waiting picture intact.
            let id = FrameId(99);
            let kind = Kind::Generated;
            let times = FrameTimes {
                arrival_us: 0, decoded_us: 0, timed: false, present_at: 0.0, ready: 0, redraw: true,
            };
            let frame = Frame { image: image.clone(), times, queued: Instant::now() };
            let redraw = f.apply(40_000, Event::Frame { id, kind, hold_us: 0, extra: 0 }, Some(Slot { id, kind, frame }));
            assert_eq!(redraw.step.decision, Decision::Idle);
            assert!(redraw.evicted.is_none());
            assert_eq!(lock(&f.presenting).held_id(), Some(FrameId(2)));
            let frame = Frame { image: image.clone(), times: FrameTimes { redraw: false, ..times }, queued: Instant::now() };
            let mid = f.apply(41_000, Event::Frame { id, kind, hold_us: 0, extra: 1 }, Some(Slot { id, kind, frame }));
            assert_eq!(mid.step.decision, Decision::Skip(Skip::GeneratedLate));
            assert_eq!(lock(&f.presenting).held_id(), Some(FrameId(2)));
            f.step(50_000, Event::Shown { presented: true });
            if catch_up {
                std::thread::scope(|scope| {
                    // Hold the lock until the waiter is in place. Use a long test
                    // timeout so scheduler jitter cannot turn this into the other case.
                    let state = lock(&f.presenting);
                    scope.spawn(|| {
                        assert_eq!(f.apply(50_000, Event::Poll, None).draw.unwrap().id, FrameId(2));
                    });
                    f.wait_for_slot(state, Duration::from_secs(1));
                });
                let next = submit(3);
                assert!(next.evicted.is_none());
                assert_eq!(next.step.decision, Decision::Wait);
                assert_eq!(lock(&f.presenting).held_id(), Some(FrameId(3)));
            } else {
                f.allow_handoff(Instant::now() - Duration::from_millis(3));
                let next = submit(3);
                assert_eq!(next.evicted.unwrap().0.id, FrameId(2));
                assert_eq!(next.draw.unwrap().id, FrameId(3));
            }
        }
    }

    /// Closes the layer the way a frame does at `now`: its `nextDrawable` call is slow.
    fn mark_slow(f: &Flight, now: Us) {
        let id = f.next_id();
        let frame = Event::Frame {
            id,
            kind: Kind::Real,
            hold_us: 0,
            extra: 0,
        };
        assert_eq!(lock(&f.presenting).policy.step(now, frame).decision, Decision::Draw { id });
        let asked = f.step(
            now,
            Event::Asked {
                id,
                took_us: 30_000,
                got: true,
            },
        );
        assert!(asked.kick, "a slow call wakes the present thread for the probe");
        f.step(now, Event::Drawn { id });
        assert!(f.snapshot().slow);
    }

    #[test]
    fn metalfx_takes_the_hdr_luma_plane_and_the_sdr_picture() {
        let device = MTLCreateSystemDefaultDevice().expect("a Metal device");
        // SAFETY: a class method that takes a valid device.
        if !unsafe { MTLFXSpatialScalerDescriptor::supportsDevice(&device) } {
            return;
        }
        let sizes = ((1920, 1080), (3840, 2160));
        let luma = Upscaler::new(&device, (sizes.0, sizes.1, MTLPixelFormat::R16Unorm), false)
            .expect("a scaler for a P010 Y plane");
        assert!(luma.source.is_none(), "reads the plane itself");
        assert_eq!(luma.scaled.pixelFormat(), MTLPixelFormat::R16Unorm);
        let rgb = Upscaler::new(&device, (sizes.0, sizes.1, MTLPixelFormat::BGRA8Unorm), true)
            .expect("a scaler for SDR");
        assert!(rgb.source.is_some());
    }

    #[test]
    fn sharpens_only_an_enlarged_picture_when_the_layer_asks() {
        let layer = CAMetalLayer::new();
        assert_eq!(sharpen_asked(&layer), 0, "unset");
        // SAFETY: CALayer accepts a value for any key.
        let set = |value: &NSNumber| {
            let () = unsafe { msg_send![&*layer, setValue: value, forKey: ns_string!("rpSharpen")] };
        };
        set(&NSNumber::new_bool(true));
        assert_eq!(sharpen_asked(&layer), 1, "an older app's switch is Low");
        set(&NSNumber::new_isize(3));
        assert_eq!(sharpen_asked(&layer), 3);
        // ConsoleRemote's k times four, level by level.
        for (level, k) in [(1, 0.125), (2, 0.2), (3, 0.275), (4, 0.35)] {
            assert!((sharpen_amount(level, false, 1920.0, 3024.0) - 4.0 * k).abs() < 1e-6, "level {level}");
        }
        assert_eq!(sharpen_amount(9, false, 1920.0, 3024.0), 1.4, "past the last");
        assert_eq!(sharpen_amount(2, false, 1920.0, 1920.0), 0.0);
        assert_eq!(sharpen_amount(0, false, 1920.0, 3024.0), 0.0);
        assert_eq!(sharpen_amount(2, true, 1920.0, 3024.0), 0.0, "HDR");
    }

    #[test]
    fn the_present_thread_probes_while_stuck_and_stops_once_the_layer_reopens() {
        // A layer with no size hands out nothing, so the probe never succeeds on its own.
        let layer = CAMetalLayer::new();
        // SAFETY: a live layer; the sink takes its own reference.
        let sink = unsafe { super::super::VtMetalSink::with_layer(Retained::as_ptr(&layer) as _) }
            .expect("a sink with a Metal device");
        let shared = Arc::clone(&sink.shared);
        let f = shared.flight.clone().expect("a presenter has a flight");
        let probe = Duration::from_micros(super::super::policy::RECOVERY_PROBE_US);
        mark_slow(&f, shared.us(Instant::now()));
        // Probes are due at 0.5, 1.0, 1.5 and 2.0 s: asking for two leaves a second of slack.
        std::thread::sleep(probe * 4);
        let stuck = f.snapshot();
        assert!(stuck.slow, "still stuck");
        assert!(stuck.probes >= 2, "the probe keeps running: {stuck:?}");
        f.step(shared.us(Instant::now()), Event::Visible { hold_kept: None });
        let reopened = f.snapshot().probes;
        // A probe already under way may still report; one that kept going would add two or
        // more in this time.
        std::thread::sleep(probe * 2);
        let after = f.snapshot().probes;
        assert!(after <= reopened + 1, "re-opened: no more probes ({reopened}, then {after})");
        assert_eq!(f.snapshot().recoveries, 0, "re-opened by Visible, not by the probe");
        drop((f, shared));
        drop(sink); // joins the present thread
    }

    /// The present thread's wake: from `notify_one` on the flight's condvar (as the presented
    /// handler's `Shown` does) to the waiting thread, at user-interactive QoS, running again with
    /// the policy's lock. The spec's bar: a median over about 1 ms would argue for drawing in
    /// the presented handler instead. Run it by name on an idle machine:
    /// `cargo test -p media --release present_wake_cost -- --ignored --nocapture`.
    #[test]
    #[ignore = "a benchmark: run it by name on an idle machine"]
    fn present_wake_cost() {
        let f = Arc::new(flight(3));
        let rounds = 2_000;
        let (tx, rx) = std::sync::mpsc::channel();
        let sent = Arc::new(Mutex::new(None::<Instant>));
        let (waiter, sent_w) = (Arc::clone(&f), Arc::clone(&sent));
        let thread = std::thread::spawn(move || {
            interactive_qos();
            let mut guard = lock(&waiter.presenting);
            for _ in 0..rounds {
                loop {
                    if let Some(at) = lock(&sent_w).take() {
                        tx.send(at.elapsed()).unwrap();
                        break;
                    }
                    guard = waiter.wake.wait(guard).unwrap();
                }
            }
        });
        let mut took = Vec::with_capacity(rounds);
        for _ in 0..rounds {
            std::thread::sleep(Duration::from_millis(2)); // let the waiter go back to sleep
            let _held = lock(&f.presenting);
            *lock(&sent) = Some(Instant::now());
            f.wake.notify_one();
            drop(_held);
            took.push(rx.recv().unwrap());
        }
        thread.join().unwrap();
        took.sort();
        let at = |q: usize| took[(took.len() - 1) * q / 100].as_micros();
        println!(
            "present thread wake: p50 {} us, p90 {} us, p99 {} us, max {} us over {rounds}",
            at(50),
            at(90),
            at(99),
            at(100)
        );
    }

    /// The policy's lock, uncontended: one frame's events (Frame, Asked, Drawn, Shown), each
    /// taking the mutex once as the adapter does. Run it by name:
    /// `cargo test -p media --release policy_lock_cost -- --ignored --nocapture`.
    #[test]
    #[ignore = "a benchmark: run it by name on an idle machine"]
    fn policy_lock_cost() {
        let f = flight(3);
        let frames: u64 = 1_000_000;
        let start = Instant::now();
        for _ in 0..frames {
            let id = f.next_id();
            let frame = Event::Frame {
                id,
                kind: Kind::Real,
                hold_us: 0,
                extra: 0,
            };
            let now = start.elapsed().as_micros() as u64;
            assert_eq!(lock(&f.presenting).policy.step(now, frame).decision, Decision::Draw { id });
            f.step(
                now,
                Event::Asked {
                    id,
                    took_us: 50,
                    got: true,
                },
            );
            f.step(now, Event::Drawn { id });
            f.step(now, Event::Shown { presented: true });
        }
        let per_event = start.elapsed().as_nanos() as f64 / (frames * 4) as f64;
        println!("policy step under its mutex: {per_event:.1} ns per event, 4 events per frame");
    }

    #[test]
    fn dropped_frames_suspend_the_filters_and_a_rest_brings_them_back() {
        let mut g = Governor::new();
        let mut drops = 0;
        for _ in 0..600 {
            assert!(g.allow(drops, true), "no drops: filters run");
        }
        // Two drops in a window are tolerated; a third suspends.
        drops += 2;
        assert!(g.allow(drops, true));
        drops += 1;
        assert!(!g.allow(drops, true));
        for _ in 0..GOVERNOR_REST - 1 {
            assert!(!g.allow(drops, true), "resting");
        }
        assert!(g.allow(drops, true), "back after the rest");

        // Dropping again straight away rests twice as long.
        drops += 3;
        assert!(!g.allow(drops, true));
        for _ in 0..2 * GOVERNOR_REST - 1 {
            assert!(!g.allow(drops, true));
        }
        assert!(g.allow(drops, true));

        // Drops spread thinner than the window never add up.
        for _ in 0..20 {
            drops += 2;
            for _ in 0..GOVERNOR_WINDOW {
                assert!(g.allow(drops, true));
            }
        }

        // Off and on in the menu tries again at once, from the short rest.
        drops += 3;
        assert!(!g.allow(drops, true));
        assert!(g.allow(drops, false), "nothing asked: nothing to hold back");
        assert!(g.allow(drops, true));
        assert_eq!(g.rest, GOVERNOR_REST);
        // Drops while the filters are off are not held against them.
        drops += 50;
        assert!(g.allow(drops, false));
        assert!(g.allow(drops, true));
    }

    /// The real shader on the real GPU, drawing into a texture the test can read back.
    struct Rig {
        device: Retained<ProtocolObject<dyn MTLDevice>>,
        queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
        pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
        /// What it draws into.
        format: MTLPixelFormat,
        /// `Uniforms.offset.w`: the display's peak in nits for the shader's roll-off, 0 for none.
        peak_nits: std::cell::Cell<f32>,
        /// `Uniforms.y.w` in place of `roll_off_floor`'s.
        floor: std::cell::Cell<Option<f32>>,
    }

    const FILTERS_OFF: Filters = Filters {
        sharpen: 0.0,
        deband: 0.0,
        grain: 0.0,
        seed: 0.0,
        cubic: 0.0,
    };
    const CUBIC: Filters = Filters {
        cubic: 1.0,
        ..FILTERS_OFF
    };

    impl Rig {
        /// `fragment` is an entry point of `source`, which also holds `rp_vertex`.
        fn new(source: &str, fragment: &str) -> Self {
            Self::with_format(source, fragment, MTLPixelFormat::BGRA8Unorm)
        }

        /// As `new`, drawing into `format`.
        fn with_format(source: &str, fragment: &str, format: MTLPixelFormat) -> Self {
            let device = MTLCreateSystemDefaultDevice().expect("a Metal device");
            let queue = device.newCommandQueue().expect("a command queue");
            let library = device
                .newLibraryWithSource_options_error(&NSString::from_str(source), None)
                .unwrap_or_else(|e| panic!("shader does not compile: {e}"));
            let function = |name: &str| library.newFunctionWithName(&NSString::from_str(name));
            let descriptor = MTLRenderPipelineDescriptor::new();
            descriptor.setVertexFunction(function("rp_vertex").as_deref());
            descriptor.setFragmentFunction(function(fragment).as_deref());
            // SAFETY: index 0 is always a valid colour attachment slot.
            unsafe { descriptor.colorAttachments().objectAtIndexedSubscript(0) }
                .setPixelFormat(format);
            let pipeline = device
                .newRenderPipelineStateWithDescriptor_error(&descriptor)
                .expect("a render pipeline");
            Self {
                device,
                queue,
                pipeline,
                format,
                peak_nits: std::cell::Cell::new(0.0),
                floor: std::cell::Cell::new(None),
            }
        }

        fn texture(
            &self,
            format: MTLPixelFormat,
            (width, height): (usize, usize),
        ) -> Retained<ProtocolObject<dyn MTLTexture>> {
            // SAFETY: a 2D descriptor with a non-zero size.
            let descriptor = unsafe {
                MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                    format, width, height, false,
                )
            };
            descriptor.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
            descriptor.setStorageMode(MTLStorageMode::Shared);
            self.device
                .newTextureWithDescriptor(&descriptor)
                .expect("a texture")
        }

        /// A plane of `channels` bytes per texel, filled from `texel(x, y)`.
        fn plane<const N: usize>(
            &self,
            format: MTLPixelFormat,
            size: (usize, usize),
            texel: impl Fn(usize, usize) -> [u8; N],
        ) -> Retained<ProtocolObject<dyn MTLTexture>> {
            let texture = self.texture(format, size);
            let bytes: Vec<u8> = (0..size.1)
                .flat_map(|y| (0..size.0).map(move |x| (x, y)))
                .flat_map(|(x, y)| texel(x, y))
                .collect();
            // SAFETY: `bytes` holds `size.1` rows of `size.0 * N` bytes, the region's size.
            unsafe {
                texture.replaceRegion_mipmapLevel_withBytes_bytesPerRow(
                    region(size),
                    0,
                    NonNull::from(&bytes[0]).cast(),
                    size.0 * N,
                );
            }
            texture
        }

        /// Draws the planes at `size`; returns BGRA rows and the GPU's time for the pass.
        fn draw(
            &self,
            luma: &ProtocolObject<dyn MTLTexture>,
            chroma: &ProtocolObject<dyn MTLTexture>,
            size: (usize, usize),
            filters: &Filters,
        ) -> (Vec<u8>, f64) {
            let (target, time) = self.render(luma, chroma, size, filters);
            if self.format != MTLPixelFormat::BGRA8Unorm {
                return (Vec::new(), time); // timed only
            }
            let mut out = vec![0u8; size.0 * size.1 * 4];
            // SAFETY: `out` holds `size.1` rows of `size.0 * 4` bytes, the region's size.
            unsafe {
                target.getBytes_bytesPerRow_fromRegion_mipmapLevel(
                    NonNull::from(&mut out[0]).cast(),
                    size.0 * 4,
                    region(size),
                    0,
                );
            }
            (out, time)
        }

        /// Draws into a new texture of `size` in the rig's format; that texture and the GPU time.
        fn render(
            &self,
            luma: &ProtocolObject<dyn MTLTexture>,
            chroma: &ProtocolObject<dyn MTLTexture>,
            size: (usize, usize),
            filters: &Filters,
        ) -> (Retained<ProtocolObject<dyn MTLTexture>>, f64) {
            let target = self.texture(self.format, size);
            let pass = MTLRenderPassDescriptor::renderPassDescriptor();
            // SAFETY: index 0 is always a valid colour attachment slot.
            let attachment = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
            attachment.setTexture(Some(&target));
            attachment.setLoadAction(MTLLoadAction::Clear);
            attachment.setStoreAction(MTLStoreAction::Store);
            let commands = self.queue.commandBuffer().expect("a command buffer");
            let encoder = commands
                .renderCommandEncoderWithDescriptor(&pass)
                .expect("an encoder");
            encoder.setRenderPipelineState(&self.pipeline);
            let mut uniforms = YuvToRgb::new(8, ColorSpace::Sdr709, false);
            uniforms.offset[3] = self.peak_nits.get();
            uniforms.y[3] = self.floor.get().unwrap_or(roll_off_floor(uniforms.offset[3]));
            draw_planes(&encoder, &uniforms, filters, luma, chroma);
            encoder.endEncoding();
            commands.commit();
            commands.waitUntilCompleted();
            (target, commands.GPUEndTime() - commands.GPUStartTime())
        }
    }

    fn region((width, height): (usize, usize)) -> MTLRegion {
        MTLRegion {
            origin: MTLOrigin { x: 0, y: 0, z: 0 },
            size: MTLSize {
                width,
                height,
                depth: 1,
            },
        }
    }

    /// What the colour matrix makes of one limited-range BT.709 sample, as B, G, R bytes.
    fn bgr(y: u8, cb: u8, cr: u8) -> [f32; 3] {
        let m = YuvToRgb::new(8, ColorSpace::Sdr709, false);
        let v = [y, cb, cr].map(|c| f32::from(c) / 255.0);
        let rgb: [f32; 3] = std::array::from_fn(|i| {
            let sum = m.y[i] * (v[0] - m.offset[0])
                + m.cb[i] * (v[1] - m.offset[1])
                + m.cr[i] * (v[2] - m.offset[2]);
            sum.clamp(0.0, 1.0) * 255.0
        });
        [rgb[2], rgb[1], rgb[0]]
    }

    /// Mean of channel `c` down column `x`: averages the dither away.
    fn column(out: &[u8], (width, height): (usize, usize), x: usize, c: usize) -> f32 {
        let sum: u32 = (0..height)
            .map(|y| u32::from(out[(y * width + x) * 4 + c]))
            .sum();
        sum as f32 / height as f32
    }

    /// The shader's own roll-off for an HDR picture, on a grey ramp read as PQ code values:
    /// with the display's peak at 1000 nits nothing under 750 nits changes, and what is
    /// brighter lands between 750 and 1000, still rising.
    #[test]
    fn highlights_past_the_display_ease_into_its_peak_and_the_rest_is_left_alone() {
        let rig = Rig::new(SHADER, "rp_fragment");
        let size = (64, 16);
        // Limited-range luma 16..=235 across the width, grey chroma: R = G = B, 0 to 1.
        let luma = rig.plane(MTLPixelFormat::R8Unorm, size, |x, _| [(16 + x * 219 / 63) as u8]);
        let chroma = rig.plane(MTLPixelFormat::RG8Unorm, (32, 8), |_, _| [128, 128]);
        let (plain, _) = rig.draw(&luma, &chroma, size, &FILTERS_OFF);
        rig.peak_nits.set(1000.0);
        let (rolled, _) = rig.draw(&luma, &chroma, size, &FILTERS_OFF);
        // ST 2084, nits to an 8-bit code value.
        let pq = |nits: f64| {
            let y = (nits / 10000.0).powf(0.1593017578125);
            ((0.8359375 + 18.8515625 * y) / (1.0 + 18.6875 * y)).powf(78.84375) * 255.0
        };
        let (knee, peak) = (pq(750.0) as f32, pq(1000.0) as f32);
        let mut last = 0.0;
        for x in 0..size.0 {
            let (was, now) = (column(&plain, size, x, 1), column(&rolled, size, x, 1));
            if was < knee - 1.0 {
                assert!((now - was).abs() <= 1.0, "column {x}, under the knee: {was} became {now}");
            } else if was > knee + 1.0 {
                assert!(now > knee - 1.0 && now < peak + 1.0, "column {x}, over the knee: {was} became {now}");
                // Just over the knee the easing is less than one 8-bit step.
                assert!(now <= was && (was < knee + 8.0 || now < was), "column {x}: eased down from {was}, got {now}");
            }
            assert!(now >= last - 0.5, "column {x}: the ramp still rises ({last} then {now})");
            last = now;
        }
        assert!(column(&plain, size, 63, 1) > 250.0 && last > knee + 3.0, "the brightest column was over the knee: {last}");
    }

    /// Skipping what is under the knee changes no pixel: a 10-bit ramp through the knee into a
    /// 10-bit target comes out the same, bit for bit, as with nothing skipped.
    #[test]
    fn the_roll_offs_shortcut_under_the_knee_changes_no_pixel() {
        let rig = Rig::with_format(SHADER, "rp_fragment", MTLPixelFormat::BGR10A2Unorm);
        let size = (1024, 4);
        let luma = rig.plane(MTLPixelFormat::R16Unorm, size, |x, _| ((x as u16) << 6).to_le_bytes());
        let chroma = rig.plane(MTLPixelFormat::RG16Unorm, (512, 2), |_, _| [0, 0x80, 0, 0x80]);
        // `draw` reads back 8-bit targets only: 4 bytes a pixel here too.
        let read = || {
            let (target, _) = rig.render(&luma, &chroma, size, &FILTERS_OFF);
            let mut out = vec![0u32; size.0 * size.1];
            // SAFETY: `out` holds `size.1` rows of `size.0 * 4` bytes, the region's size.
            unsafe {
                target.getBytes_bytesPerRow_fromRegion_mipmapLevel(NonNull::from(&mut out[0]).cast(), size.0 * 4, region(size), 0);
            }
            out
        };
        for peak in [400.0, 1000.0, 1600.0] {
            rig.peak_nits.set(peak);
            rig.floor.set(Some(-1.0));
            let full = read();
            rig.floor.set(None);
            let fast = read();
            let differ = full.iter().zip(&fast).filter(|(a, b)| a != b).count();
            assert_eq!(differ, 0, "peak {peak}: the shortcut changed pixels");
            // The ramp crosses the knee: some of it is eased, and some of it is skipped.
            rig.peak_nits.set(0.0);
            assert_ne!(read(), full, "peak {peak}: nothing was over the knee");
        }
    }

    #[test]
    fn chroma_lands_on_the_even_luma_columns() {
        let rig = Rig::new(SHADER, "rp_fragment");
        let size = (64, 32);
        // Every chroma sample its own colour, so a half-pixel slip shows.
        let cb = |x: usize| (60 + (x * 37) % 140) as u8;
        let cr = |x: usize| (200 - (x * 53) % 130) as u8;
        let luma = rig.plane(MTLPixelFormat::R8Unorm, size, |_, _| [128]);
        let chroma = rig.plane(MTLPixelFormat::RG8Unorm, (32, 16), |x, _| [cb(x), cr(x)]);
        for filters in [FILTERS_OFF, CUBIC] {
            let (out, _) = rig.draw(&luma, &chroma, size, &filters);
            for i in 0..32 {
                let want = bgr(128, cb(i), cr(i));
                for (c, want) in want.into_iter().enumerate() {
                    let got = column(&out, size, 2 * i, c);
                    assert!(
                        (got - want).abs() <= 1.0,
                        "luma column {} channel {c}: {got} for {want} ({filters:?})",
                        2 * i
                    );
                }
            }
        }
    }

    #[test]
    fn cubic_chroma_draws_a_straight_ramp_straight() {
        let rig = Rig::new(SHADER, "rp_fragment");
        // Catmull-Rom reproduces a linear ramp exactly, wherever between texels it is read:
        // wrong weights, a nearest-texel answer or a slipped clamp would all bend it.
        let (source, shown) = ((64, 64), (192, 192));
        let luma = rig.plane(MTLPixelFormat::R8Unorm, source, |_, _| [128]);
        let chroma = rig.plane(MTLPixelFormat::RG8Unorm, (32, 32), |x, y| {
            [(60 + 3 * x) as u8, (200 - 3 * y) as u8]
        });
        let (out, _) = rig.draw(&luma, &chroma, shown, &CUBIC);
        // Three chroma texels in from each side, clear of the clamped border.
        for py in 18..174 {
            for px in 18..174 {
                // Where the shader reads the plane, in texel indices (centres at whole numbers).
                let cx = (px as f32 + 0.5) / 6.0 + 0.25 - 0.5;
                let cy = (py as f32 + 0.5) / 6.0 - 0.5;
                let m = YuvToRgb::new(8, ColorSpace::Sdr709, false);
                let v = [128.0, 60.0 + 3.0 * cx, 200.0 - 3.0 * cy].map(|c| c / 255.0);
                for c in 0..3 {
                    let i = 2 - c; // BGRA bytes against the matrix's RGB rows
                    let want = (m.y[i] * (v[0] - m.offset[0])
                        + m.cb[i] * (v[1] - m.offset[1])
                        + m.cr[i] * (v[2] - m.offset[2]))
                        .clamp(0.0, 1.0)
                        * 255.0;
                    let got = f32::from(out[(py * shown.0 + px) * 4 + c]);
                    assert!(
                        (got - want).abs() <= 1.5,
                        "pixel {px},{py} channel {c}: {got} for {want}"
                    );
                }
            }
        }
    }

    #[test]
    fn chroma_enlarged_once_draws_the_ramp_as_the_per_pixel_filter_does() {
        // The same ramp as above through `rp_chroma_up` into an RG8 plane of the Y plane's size,
        // then the plain path: one more rounding to 8 bits, nothing else.
        let up = Rig::with_format(SHADER, "rp_chroma_up", MTLPixelFormat::RG8Unorm);
        let rig = Rig::new(SHADER, "rp_fragment");
        let (source, shown) = ((64, 64), (192, 192));
        let luma = rig.plane(MTLPixelFormat::R8Unorm, source, |_, _| [128]);
        let chroma = rig.plane(MTLPixelFormat::RG8Unorm, (32, 32), |x, y| {
            [(60 + 3 * x) as u8, (200 - 3 * y) as u8]
        });
        let (enlarged, _) = up.render(&luma, &chroma, source, &FILTERS_OFF);
        let (once, _) = rig.draw(&luma, &enlarged, shown, &FILTERS_OFF);
        let (each, _) = rig.draw(&luma, &chroma, shown, &CUBIC);
        for py in 18..174 {
            for px in 18..174 {
                for c in 0..3 {
                    let i = (py * shown.0 + px) * 4 + c;
                    let (a, b) = (f32::from(once[i]), f32::from(each[i]));
                    assert!((a - b).abs() <= 2.0, "pixel {px},{py} channel {c}: {a} against {b}");
                }
            }
        }
    }

    #[test]
    fn chroma_between_two_colours_never_rings_past_them() {
        let rig = Rig::new(SHADER, "rp_fragment");
        // A hard colour edge, enlarged three times: Catmull-Rom alone would overshoot it.
        let (source, shown) = ((64, 32), (192, 96));
        let luma = rig.plane(MTLPixelFormat::R8Unorm, source, |_, _| [128]);
        let chroma = rig.plane(MTLPixelFormat::RG8Unorm, (32, 16), |x, _| {
            if x < 16 { [90, 240] } else { [128, 128] }
        });
        let (out, _) = rig.draw(&luma, &chroma, shown, &CUBIC);
        let (red, grey) = (bgr(128, 90, 240), bgr(128, 128, 128));
        for x in 0..shown.0 {
            for c in 0..3 {
                let got = column(&out, shown, x, c);
                let (lo, hi) = (red[c].min(grey[c]), red[c].max(grey[c]));
                assert!(
                    got >= lo - 1.0 && got <= hi + 1.0,
                    "column {x} channel {c}: {got} outside {lo}..{hi}"
                );
            }
        }
    }

    #[test]
    fn deband_smooths_a_staircase_and_keeps_an_edge() {
        let rig = Rig::new(SHADER, "rp_fragment");
        let size = (512, 128);
        let grey = |_: usize, _: usize| [128u8, 128];
        let chroma = rig.plane(MTLPixelFormat::RG8Unorm, (256, 64), grey);
        let on = Filters::new(0.0, true, false, false, 3);

        // A ramp of one code every 64 texels, as a coarse encode leaves a sky.
        let stairs = |x: usize| 100 + (x / 64) as u8;
        let luma = rig.plane(MTLPixelFormat::R8Unorm, size, |x, _| [stairs(x)]);
        let ramp = |x: usize| bgr(100, 128, 128)[1] + (x as f32 - 31.5) / 64.0 * 255.0 / 219.0;
        let error = |out: &[u8]| {
            let sum: f32 = (64..448)
                .map(|x| (column(out, size, x, 1) - ramp(x)).powi(2))
                .sum();
            (sum / 384.0).sqrt()
        };
        let (plain, _) = rig.draw(&luma, &chroma, size, &FILTERS_OFF);
        let (smooth, _) = rig.draw(&luma, &chroma, size, &on);
        let (before, after) = (error(&plain), error(&smooth));
        assert!(
            after < before * 0.6,
            "distance from a true ramp: {before} plain, {after} debanded"
        );

        // A real edge is far over the threshold: nothing but dither may touch it.
        let luma = rig.plane(MTLPixelFormat::R8Unorm, size, |x, _| {
            [if x < 256 { 60 } else { 200 }]
        });
        let (plain, _) = rig.draw(&luma, &chroma, size, &FILTERS_OFF);
        let (edge, _) = rig.draw(&luma, &chroma, size, &on);
        for (i, (a, b)) in plain.iter().zip(&edge).enumerate() {
            assert!(a.abs_diff(*b) <= 1, "byte {i}: {a} became {b}");
        }
    }

    /// On a weak link the stream steps down to 720p and 540p (engine's ladder) and the picture
    /// is enlarged further: the filters must hold there too.
    #[test]
    fn filters_hold_on_a_small_picture_enlarged_four_times() {
        let rig = Rig::new(SHADER, "rp_fragment");
        let (source, shown) = ((240, 64), (960, 256));
        let on = Filters::new(0.0, true, true, false, 5);
        let ramp_chroma = rig.plane(MTLPixelFormat::RG8Unorm, (120, 32), |_, _| [128, 128]);

        // One code every 30 texels: on screen the bands are four times as wide.
        let luma = rig.plane(MTLPixelFormat::R8Unorm, source, |x, _| [100 + (x / 30) as u8]);
        let ramp = |x: usize| {
            bgr(100, 128, 128)[1] + (x as f32 / 4.0 - 14.5) / 30.0 * 255.0 / 219.0
        };
        let error = |out: &[u8]| {
            let sum: f32 = (120..840)
                .map(|x| (column(out, shown, x, 1) - ramp(x)).powi(2))
                .sum();
            (sum / 720.0).sqrt()
        };
        let (plain, _) = rig.draw(&luma, &ramp_chroma, shown, &FILTERS_OFF);
        let (smooth, _) = rig.draw(&luma, &ramp_chroma, shown, &on);
        let (before, after) = (error(&plain), error(&smooth));
        assert!(
            after < before * 0.6,
            "distance from a true ramp: {before} plain, {after} debanded"
        );

        // A hard luma edge: debanding may not bleed across it, beyond the dither.
        let luma = rig.plane(MTLPixelFormat::R8Unorm, source, |x, _| {
            [if x < 120 { 60 } else { 200 }]
        });
        let (plain, _) = rig.draw(&luma, &ramp_chroma, shown, &FILTERS_OFF);
        let (edge, _) = rig.draw(&luma, &ramp_chroma, shown, &on);
        for (i, (a, b)) in plain.iter().zip(&edge).enumerate() {
            assert!(a.abs_diff(*b) <= 1, "byte {i}: {a} became {b}");
        }

        // A hard colour edge: the chroma filter may not ring past the two colours.
        let luma = rig.plane(MTLPixelFormat::R8Unorm, source, |_, _| [128]);
        let chroma = rig.plane(MTLPixelFormat::RG8Unorm, (120, 32), |x, _| {
            if x < 60 { [90, 240] } else { [128, 128] }
        });
        let (out, _) = rig.draw(&luma, &chroma, shown, &on);
        let (left, right) = (bgr(128, 90, 240), bgr(128, 128, 128));
        for x in 0..shown.0 {
            for c in 0..3 {
                let got = column(&out, shown, x, c);
                let (lo, hi) = (left[c].min(right[c]), left[c].max(right[c]));
                assert!(
                    got >= lo - 1.5 && got <= hi + 1.5,
                    "column {x} channel {c}: {got} outside {lo}..{hi}"
                );
            }
        }
    }

    #[test]
    fn filters_off_changes_nothing_and_frames_get_their_own_noise() {
        // Against the shader as it was: with flat colour the siting shift moves nothing, so
        // every byte must match.
        let size = (256, 64);
        let source = format!("{SHADER}{PLAIN_FRAGMENT}");
        let (old, new) = (Rig::new(&source, "rp_plain"), Rig::new(SHADER, "rp_fragment"));
        let draw = |rig: &Rig, filters: &Filters| {
            let luma = rig.plane(MTLPixelFormat::R8Unorm, size, |x, y| {
                [((x * 7 + y * 13) % 200 + 20) as u8]
            });
            let chroma = rig.plane(MTLPixelFormat::RG8Unorm, (128, 32), |_, _| [110, 150]);
            rig.draw(&luma, &chroma, (512, 128), filters).0
        };
        assert!(draw(&old, &FILTERS_OFF) == draw(&new, &FILTERS_OFF), "off is the old picture");
        let frame = |tick| draw(&new, &Filters::new(0.0, true, false, false, tick));
        assert!(frame(1) != frame(2), "the noise moves between frames");

        assert_eq!(
            Filters::new(0.75, false, false, false, 9),
            Filters {
                sharpen: 0.75,
                seed: Filters::new(0.0, false, false, false, 9).seed,
                ..FILTERS_OFF
            }
        );
        assert_eq!(Filters::new(0.0, false, true, false, 0), CUBIC);
        let (sdr, hdr) = (
            Filters::new(0.0, true, false, false, 0),
            Filters::new(0.0, true, false, true, 0),
        );
        assert_eq!(sdr.deband, DEBAND);
        assert!(sdr.grain > hdr.grain && hdr.grain > 0.0, "one panel step");
        assert_ne!(
            Filters::new(0.0, true, false, false, 1).seed,
            Filters::new(0.0, true, false, false, 2).seed
        );
    }

    /// `rp_fragment` as it was before the filters and the chroma siting shift, to price them against.
    const PLAIN_FRAGMENT: &str = r#"
fragment float4 rp_plain(VertexOut in [[stage_in]],
                         texture2d<float> luma [[texture(0)]],
                         texture2d<float> chroma [[texture(1)]],
                         constant Uniforms &u [[buffer(0)]]) {
    constexpr sampler s(filter::linear, address::clamp_to_edge);
    float3 yuv = float3(luma.sample(s, in.uv).r, chroma.sample(s, in.uv).rg) - u.offset.xyz;
    float3 rgb = u.y.xyz * yuv.x + u.cb.xyz * yuv.y + u.cr.xyz * yuv.z;
    return float4(saturate(rgb), 1.0);
}
"#;

    /// Prints GPU time per frame for a 1080p picture at three shown sizes. Not a pass/fail
    /// test: `cargo test -p media --release shader_cost -- --ignored --nocapture`.
    #[test]
    #[ignore = "a benchmark: run it by name on an idle machine"]
    fn shader_cost() {
        let source = format!("{SHADER}{PLAIN_FRAGMENT}");
        let rigs = [
            ("before", Rig::new(&source, "rp_plain"), FILTERS_OFF),
            ("default", Rig::new(SHADER, "rp_fragment"), FILTERS_OFF),
            ("cubic chroma", Rig::new(SHADER, "rp_fragment"), CUBIC),
            (
                "sharpen medium",
                Rig::new(SHADER, "rp_fragment"),
                Filters::new(SHARPEN_LEVELS[1], false, false, false, 0),
            ),
            (
                "deband",
                Rig::new(SHADER, "rp_fragment"),
                Filters::new(0.0, true, false, false, 0),
            ),
            (
                "cubic chroma + deband",
                Rig::new(SHADER, "rp_fragment"),
                Filters::new(0.0, true, true, false, 0),
            ),
        ];
        for shown in [(1920, 1080), (3024, 1701), (3840, 2160)] {
            for (name, rig, filters) in &rigs {
                let noise = |x: usize, y: usize| ((x * 7 + y * 13) % 200 + 20) as u8;
                let luma = rig.plane(MTLPixelFormat::R8Unorm, (1920, 1080), |x, y| [noise(x, y)]);
                let chroma = rig.plane(MTLPixelFormat::RG8Unorm, (960, 540), |x, y| {
                    [noise(x, y), noise(y, x)]
                });
                let mut times: Vec<f64> = (0..130)
                    .map(|_| rig.draw(&luma, &chroma, shown, filters).1 * 1e3)
                    .skip(10)
                    .collect();
                times.sort_by(f64::total_cmp);
                println!(
                    "{}x{} {name}: median {:.2} ms, p95 {:.2} ms",
                    shown.0, shown.1, times[60], times[114]
                );
            }
            // The cubic chroma filter as the presenter runs it: the plane enlarged once to the Y
            // plane's size, then the plain path. And the plain path into each HDR target format.
            let up = Rig::with_format(SHADER, "rp_chroma_up", MTLPixelFormat::RG8Unorm);
            let plain = Rig::new(SHADER, "rp_fragment");
            let f16 = Rig::with_format(SHADER, "rp_fragment", MTLPixelFormat::RGBA16Float);
            let ten = Rig::with_format(SHADER, "rp_fragment", MTLPixelFormat::BGR10A2Unorm);
            let luma = plain.plane(MTLPixelFormat::R8Unorm, (1920, 1080), |x, y| [((x * 7 + y * 13) % 200 + 20) as u8]);
            let chroma = plain.plane(MTLPixelFormat::RG8Unorm, (960, 540), |x, y| {
                [((x * 7 + y * 13) % 200 + 20) as u8, ((y * 7 + x * 13) % 200 + 20) as u8]
            });
            // Each pair alternated frame by frame, so the GPU's clock treats both alike.
            let pair = |a: (&str, &dyn Fn() -> f64), b: (&str, &dyn Fn() -> f64)| {
                let (mut ta, mut tb) = (Vec::new(), Vec::new());
                for i in 0..260 {
                    let (x, y) = if i % 2 == 0 {
                        (a.1(), b.1())
                    } else {
                        let y = b.1();
                        (a.1(), y)
                    };
                    if i >= 20 {
                        ta.push(x * 1e3);
                        tb.push(y * 1e3);
                    }
                }
                for (name, mut t) in [(a.0, ta), (b.0, tb)] {
                    t.sort_by(f64::total_cmp);
                    let (m, p) = (t[t.len() / 2], t[t.len() * 95 / 100]);
                    println!("{}x{} {name}: median {m:.2} ms, p95 {p:.2} ms", shown.0, shown.1);
                }
            };
            pair(
                ("cubic chroma each pixel", &|| plain.render(&luma, &chroma, shown, &CUBIC).1),
                ("cubic chroma enlarged once", &|| {
                    let (enlarged, a) = up.render(&luma, &chroma, (1920, 1080), &FILTERS_OFF);
                    a + plain.render(&luma, &enlarged, shown, &FILTERS_OFF).1
                }),
            );
            pair(
                ("HDR target RGBA16Float", &|| f16.render(&luma, &chroma, shown, &FILTERS_OFF).1),
                ("HDR target BGR10A2Unorm", &|| ten.render(&luma, &chroma, shown, &FILTERS_OFF).1),
            );
        }
    }
}
