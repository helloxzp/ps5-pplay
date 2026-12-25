//! `Backdrop` and its moving part `Gloss` (Backdrop.swift, Gloss.swift): a glossy PlayStation-blue
//! surface drawn by the same shader, different for every console and launch, always slowly
//! moving; its highlights warm toward the console's state colour and it dims when the console
//! can't be reached. Its own view and Metal layer under a window's egui, drawn 30 times a second
//! (60 with a picture or film) while the app is in front and the window shows. The light follows the pointer over the window
//! and a click sends a ring through it; a new scene fades in over the old one. Three looks
//! (Settings › Background): liquid, blades, and aurora, curtains of light over stars; or the
//! person's own picture, under an effect they choose, or film. The pad's four symbols drift over
//! the looks.
//!
//! The Mac's `Grain` overlay (grey noise, overlay blend at 14%) is folded into the shader.

use std::cell::RefCell;
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::Instant;

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSApplication, NSEvent, NSView, NSWindowOcclusionState};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSString, NSTimer};
use objc2_metal::{
    MTLBlendFactor, MTLCommandBuffer, MTLCommandEncoder, MTLCommandQueue, MTLCreateSystemDefaultDevice, MTLDevice, MTLDrawable,
    MTLLibrary, MTLLoadAction, MTLPixelFormat, MTLPrimitiveType, MTLRenderCommandEncoder, MTLRenderPassDescriptor,
    MTLRenderPipelineDescriptor, MTLRenderPipelineState, MTLStoreAction, MTLOrigin, MTLRegion, MTLSize, MTLTexture, MTLTextureDescriptor, MTLTextureUsage,
};
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};

use super::movie::Movie;
use crate::mac::data::backdrop::Backdrop;
use super::ui::Palette;
use crate::mac::view::{every, ground, host_layer};

/// Gloss.swift's `Uniforms`, laid out as Metal's struct (`float4` on 16, `float2` on 8).
#[repr(C, align(16))]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Uniforms {
    size: [f32; 2],
    time: f32,
    lit: f32,
    tint: [f32; 4],
    seed: [f32; 4],
    /// Where the light is, in drawable pixels, and how much of it the pointer holds (0...1).
    pointer: [f32; 2],
    hold: f32,
    scale: f32,
    /// The last press, in drawable pixels, and seconds since it.
    press: [f32; 2],
    press_age: f32,
    /// Which look: 0 liquid, 1 blades, 2 aurora (`look`), 3 the person's picture.
    look: f32,
    /// Which way is down across the screen; zero on the Mac.
    tilt: [f32; 2],
    /// 1 on a light page, else 0.
    day: f32,
    /// The person's picture's width over its height.
    picture: f32,
    /// What moves over it: its place in `options::effects`.
    effect: f32,
    /// The part of it shown (left, top, width, height), when it wasn't cut out beforehand.
    part: Part,
    /// Where the pointer lately touched the water: x and y in drawable pixels, seconds since.
    drops: [Drop4; DROPS],
}

/// How many touches ripple at once.
const DROPS: usize = 12;
/// The pointer touches the water again after this far, in points.
const DROP_EVERY: f32 = 22.0;

/// A touch, on 16 as Metal's `float4`: x, y, seconds since, and nothing.
#[repr(C, align(16))]
#[derive(Debug, Clone, Copy, PartialEq)]
struct Drop4([f32; 4]);

impl Default for Drop4 {
    fn default() -> Self {
        Self([0.0, 0.0, 9.0, 0.0])
    }
}

/// On 16, as Metal's `float4`.
#[repr(C, align(16))]
#[derive(Debug, Clone, Copy, PartialEq)]
struct Part([f32; 4]);

impl Default for Part {
    fn default() -> Self {
        Self([0.0, 0.0, 1.0, 1.0])
    }
}

/// What a scene draws from: the palette's tint and warmth, the room's light, the console's seed.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Scene {
    tint: [f32; 4],
    lit: f32,
    seed: [f32; 4],
    look: f32,
    day: f32,
    /// Which of the person's pictures (`State::picture`) and its shape; 0 without one.
    picture: u64,
    shape: f32,
    /// What moves over it (`Uniforms::effect`).
    effect: f32,
    part: Part,
}

impl Scene {
    fn new(palette: Palette, key: &str, quiet: bool, b: &Backdrop, picture: Option<(u64, f32, Part)>) -> Self {
        let light = palette.light;
        let warm = palette != Palette::STANDBY && palette != Palette::OFFLINE;
        let tint = [f32::from(light.r()) / 255.0, f32::from(light.g()) / 255.0, f32::from(light.b()) / 255.0, if warm { 0.45 } else { 0.0 }];
        // Lit when the console is on, low at rest, almost out when it can't be reached.
        let room = if palette == Palette::OFFLINE {
            0.2
        } else if palette == Palette::REST {
            0.8
        } else {
            1.0
        };
        let seed = seed(key);
        let day = if crate::overlay::theme::light() { 1.0 } else { 0.0 };
        Self { tint, lit: if quiet { room * 0.5 } else { room }, seed, look: if picture.is_some() { PICTURE_LOOK } else { look(&b.look(), seed[0]) }, day, picture: picture.map_or(0, |p| p.0), shape: picture.map_or(1.0, |p| p.1), effect: if picture.is_some() { b.effect() as f32 } else { 0.0 }, part: picture.map_or_else(Part::default, |p| p.2) }
    }

    fn apply(self, u: &mut Uniforms) {
        u.tint = self.tint;
        u.lit = self.lit;
        u.seed = self.seed;
        u.look = self.look;
        u.day = self.day;
        u.picture = self.shape;
        u.effect = self.effect;
        u.part = self.part;
    }
}

/// The shader's look for the person's own picture (`Backdrop::look` is `picture`).
const PICTURE_LOOK: f32 = 3.0;

/// The whole of a picture, as a part of it.
pub(in crate::mac) const ALL: egui::Rect = crate::overlay::parts::WHOLE;

/// What shows of the person's own in `b`, small, as a texture of `ctx`'s, and its size. Made once
/// for each.
pub(in crate::mac) fn thumbnail(ctx: &egui::Context, b: &Backdrop) -> Option<(egui::TextureId, egui::Vec2)> {
    let id = egui::Id::unique(("backdrop.thumbnail", b.stamp()));
    let texture = ctx.data(|d| d.get_temp::<Option<egui::TextureHandle>>(id)).unwrap_or_else(|| {
        let small = b.path().and_then(|p| if b.movie { super::movie::still(&p, 160.0) } else { crate::mac::symbols::picture(&p, 160.0, b.part()) });
        let made = small.map(|p| ctx.load_texture("backdrop", egui::ColorImage::from_rgba_premultiplied(p.size, &p.rgba), egui::TextureOptions::LINEAR));
        ctx.data_mut(|d| d.insert_temp(id, made.clone()));
        made
    })?;
    Some((texture.id(), texture.resolution_vec2()))
}

/// Which look the shader draws: the one chosen, or, on Automatic, one picked by the seed's first
/// number (under 0.45 liquid, under 0.75 aurora, then blades).
fn look(chosen: &str, pick: f32) -> f32 {
    match chosen {
        "liquid" => 0.0,
        "blades" => 1.0,
        "aurora" => 2.0,
        _ if pick < 0.45 => 0.0,
        _ if pick < 0.75 => 2.0,
        _ => 1.0,
    }
}

/// `Gloss.seed(for:)`: how the look is shaped, and which one on Automatic, from `key`, new each
/// launch (the hasher's keys are drawn once a process). `COUCHJET_BACKDROP` (0...1) pins the
/// first number, so the look (`look`).
fn seed(key: &str) -> [f32; 4] {
    use std::hash::BuildHasher;
    thread_local! {
        static KEYS: std::collections::hash_map::RandomState = std::collections::hash_map::RandomState::new();
    }
    let mut seed = [0.0; 4];
    KEYS.with(|keys| {
        for (i, s) in seed.iter_mut().enumerate() {
            *s = (keys.hash_one((key, i)) as u32) as f32 / u32::MAX as f32;
        }
    });
    if let Some(pinned) = std::env::var("COUCHJET_BACKDROP").ok().and_then(|v| v.parse().ok()) {
        seed[0] = pinned;
    }
    seed
}

struct State {
    view: Retained<NSView>,
    layer: Retained<CAMetalLayer>,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    pass: Retained<MTLRenderPassDescriptor>,
    uniforms: Uniforms,
    scene: Option<Scene>,
    /// The scene fading out under the new one, and when the fade began.
    fading: Option<(Scene, Instant)>,
    last: Instant,
    still: bool,
    /// The left button was down at the last frame; the last press began then.
    down: bool,
    /// The window is being dragged or resized ([`dragged`]), and where it was at the last frame.
    dragged: bool,
    frame: CGRect,
    /// Where the pointer last touched the water, in drawable pixels.
    touched: Option<[f32; 2]>,
    press_start: Option<Instant>,
    /// What the frame on screen was drawn from; none when the next must be drawn regardless.
    shown: Option<Uniforms>,
    /// The person's pictures and films, the last two (one fades into the other), by `Backdrop::stamp`; none for one
    /// that couldn't be read.
    pictures: Vec<(u64, Option<Kept>)>,
    /// What the scene was chosen from, to read its picture again after a rest.
    backdrop: Backdrop,
    /// The window is away (a game is on) and the memory given back.
    resting: bool,
    /// Stands in the shader's picture slot while there is none.
    blank: Texture,
}

type Texture = Retained<ProtocolObject<dyn MTLTexture>>;

/// What the person chose, ready to draw.
enum Kept {
    /// The part of a picture, cut out, and its shape.
    Picture(Texture, f32),
    /// A film, all of it, and the part to show.
    Movie(Box<Movie>, egui::Rect),
}

impl Kept {
    fn read(b: &Backdrop, device: &ProtocolObject<dyn MTLDevice>, mtm: MainThreadMarker) -> Option<Kept> {
        let (path, part) = (b.path()?, b.part());
        if b.movie {
            return Some(Kept::Movie(Box::new(Movie::open(&path, device, mtm)?), part));
        }
        let p = crate::mac::symbols::picture(&path, crate::mac::data::backdrop::MOST, part)?;
        Some(Kept::Picture(texture(device, p.size, &p.rgba)?, p.size[0] as f32 / p.size[1] as f32))
    }

    /// The shape of what shows, and the part of the texture that is.
    fn shown(&self) -> (f32, Part) {
        match self {
            Kept::Picture(_, shape) => (*shape, Part::default()),
            Kept::Movie(m, p) => (m.shape * p.width() / p.height(), Part([p.left(), p.top(), p.width(), p.height()])),
        }
    }
}

/// `rgba`, `width` by `height`, as a texture.
pub(super) fn texture(device: &ProtocolObject<dyn MTLDevice>, [width, height]: [usize; 2], rgba: &[u8]) -> Option<Texture> {
    if width == 0 || height == 0 || rgba.len() < width * height * 4 {
        return None;
    }
    // SAFETY: a 2D descriptor with a non-zero size.
    let descriptor = unsafe { MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(MTLPixelFormat::RGBA8Unorm, width, height, false) };
    descriptor.setUsage(MTLTextureUsage::ShaderRead);
    let texture = device.newTextureWithDescriptor(&descriptor)?;
    let region = MTLRegion { origin: MTLOrigin { x: 0, y: 0, z: 0 }, size: MTLSize { width, height, depth: 1 } };
    // SAFETY: `rgba` holds `height` rows of `width` pixels, checked above.
    unsafe { texture.replaceRegion_mipmapLevel_withBytes_bytesPerRow(region, 0, NonNull::from(&rgba[0]).cast(), width * 4) };
    Some(texture)
}

/// The backdrop's view.
pub struct Gloss {
    state: Rc<RefCell<State>>,
    timer: Retained<NSTimer>,
}

impl Gloss {
    pub fn new(mtm: MainThreadMarker) -> Option<Self> {
        let device = MTLCreateSystemDefaultDevice()?;
        let library = device.newLibraryWithSource_options_error(&NSString::from_str(SOURCE), None).ok()?;
        let function = |name: &str| library.newFunctionWithName(&NSString::from_str(name));
        let descriptor = MTLRenderPipelineDescriptor::new();
        descriptor.setVertexFunction(function("corner").as_deref());
        descriptor.setFragmentFunction(function("backdrop").as_deref());
        // SAFETY: index 0 is always a valid colour attachment slot.
        let attachment = unsafe { descriptor.colorAttachments().objectAtIndexedSubscript(0) };
        attachment.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        // The blend colour's alpha is how far a scene has faded in over the one before.
        attachment.setBlendingEnabled(true);
        attachment.setSourceRGBBlendFactor(MTLBlendFactor::BlendAlpha);
        attachment.setDestinationRGBBlendFactor(MTLBlendFactor::OneMinusBlendAlpha);
        attachment.setSourceAlphaBlendFactor(MTLBlendFactor::One);
        attachment.setDestinationAlphaBlendFactor(MTLBlendFactor::Zero);
        let pipeline = device.newRenderPipelineStateWithDescriptor_error(&descriptor).ok()?;
        let pass = MTLRenderPassDescriptor::renderPassDescriptor();
        // SAFETY: as above.
        let target = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
        target.setLoadAction(MTLLoadAction::DontCare);
        target.setStoreAction(MTLStoreAction::Store);

        let layer = CAMetalLayer::new();
        layer.setDevice(Some(&device));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setOpaque(true);
        // A plain ground until its first frame is drawn: before that the layer has no contents and
        // would show what is under it, the window's see-through sidebar material (the desktop).
        layer.setBackgroundColor(Some(&ground(mtm).CGColor()));
        let view = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(1.0, 1.0)));
        host_layer(&view, &layer);
        let state = Rc::new(RefCell::new(State {
            view,
            layer,
            queue: device.newCommandQueue()?,
            pipeline,
            pass,
            uniforms: Uniforms { lit: 1.0, scale: 2.0, press_age: 9.0, ..Default::default() },
            scene: None,
            fading: None,
            last: Instant::now(),
            still: false,
            down: false,
            dragged: false,
            frame: CGRect::default(),
            touched: None,
            press_start: None,
            shown: None,
            pictures: Vec::new(),
            backdrop: Backdrop::default(),
            resting: false,
            blank: texture(&device, [1, 1], &[0; 4])?,
        }));
        let ticking = state.clone();
        // The looks move slowly, and every other tick is plenty; water under the pointer and a film
        // take them all.
        let odd = std::cell::Cell::new(false);
        let timer = every(1.0 / 60.0, move || {
            odd.set(!odd.get());
            let mut state = ticking.borrow_mut();
            if odd.get() || state.scene.is_some_and(|s| s.picture != 0) {
                state.draw();
            }
        });
        Some(Self { state, timer })
    }

    pub fn view(&self) -> Retained<NSView> {
        self.state.borrow().view.clone()
    }

    /// Fills `rect` (points from the top left of its superview) with `palette`'s scene for `key`, over what `b` chooses;
    /// `quiet` holds it low enough for words in the middle of the window; `still` stops it, as
    /// under a menu or a sheet, where the light sliding after the pointer read as a flicker.
    pub fn show(&self, rect: egui::Rect, palette: Palette, key: &str, b: &Backdrop, quiet: bool, still: bool) {
        let mut state = self.state.borrow_mut();
        state.still = still;
        // SAFETY: read on the main thread; the window's content view holds it.
        let height = unsafe { state.view.superview() }.map_or(0.0, |s| s.bounds().size.height);
        let frame = CGRect::new(
            CGPoint::new(rect.left().into(), height - f64::from(rect.bottom())),
            CGSize::new(rect.width().into(), rect.height().into()),
        );
        let moved = state.view.frame() != frame;
        if moved {
            // At once, not eased by Core Animation's implicit move, which leaves a gap under the
            // egui's sidebar as it slides.
            objc2_quartz_core::CATransaction::begin();
            objc2_quartz_core::CATransaction::setDisableActions(true);
            state.view.setFrame(frame);
            objc2_quartz_core::CATransaction::commit();
            state.shown = None;
        }
        if state.backdrop != *b {
            state.backdrop = b.clone();
        }
        let picture = state.picture(b);
        let scene = Scene::new(palette, key, quiet, b, picture);
        match state.scene {
            Some(old) if old == scene => {}
            // The first scene is there at once; each after fades in over the last.
            Some(old) => {
                state.fading = Some((old, Instant::now()));
                state.scene = Some(scene);
            }
            None => state.scene = Some(scene),
        }
        // A new size is drawn in the same frame as the egui over it, not at the next tick.
        if moved {
            state.draw();
        }
    }
}

impl Drop for Gloss {
    fn drop(&mut self) {
        // The timer's block holds the state: stopped, both go.
        self.timer.invalidate();
    }
}

impl State {
    /// The person's picture, if it is what they chose and can be read: which, and its shape.
    // ponytail: read on the main thread, once a picture (some tens of milliseconds for a photo).
    fn picture(&mut self, b: &Backdrop) -> Option<(u64, f32, Part)> {
        if b.look != "picture" {
            return None;
        }
        let chosen = b.stamp();
        if !self.pictures.iter().any(|(n, _)| *n == chosen) {
            let read = Kept::read(b, &self.queue.device(), MainThreadMarker::from(&*self.view));
            let now = self.scene.map_or(0, |s| s.picture);
            self.pictures.retain(|(n, _)| *n == now);
            self.pictures.push((chosen, read));
        }
        let (n, read) = self.pictures.iter().find(|(n, _)| *n == chosen)?;
        let (shape, part) = read.as_ref()?.shown();
        Some((*n, shape, part))
    }

    /// Films play while they show (`on`: which picture shows, and the one it fades from) and rest
    /// otherwise.
    fn play(&mut self, on: &[u64]) {
        for (n, kept) in &mut self.pictures {
            if let Some(Kept::Movie(movie, _)) = kept {
                movie.play(on.contains(n));
            }
        }
    }

    fn draw(&mut self) {
        let Some(window) = self.view.window() else { return };
        let Some(scene) = self.scene else { return };
        // Out of sight it rests; but a size not yet drawn is drawn anyway, so a window growing
        // into view (not yet counted visible) shows its backdrop from its first frame.
        if self.shown.is_some() && !window.occlusionState().contains(NSWindowOcclusionState::Visible) {
            self.play(&[]);
            // Away altogether, not just covered: a game is on, and can have the memory.
            // Again if it was read meanwhile (the page is laid out unseen too).
            if !window.isVisible() && !(self.resting && self.pictures.is_empty()) {
                self.resting = true;
                self.fading = None;
                self.pictures.clear();
                self.layer.setDrawableSize(CGSize::new(1.0, 1.0));
            }
            return;
        }
        // Back from a rest: its picture again, before the first frame.
        if std::mem::take(&mut self.resting) {
            let b = self.backdrop.clone();
            self.picture(&b);
        }
        let mtm = MainThreadMarker::from(&*self.view);
        let scale = window.backingScaleFactor();
        let size = self.view.bounds().size;
        let pixels = CGSize::new((size.width * scale).round().max(1.0), (size.height * scale).round().max(1.0));
        if self.layer.drawableSize() != pixels {
            self.layer.setContentsScale(scale);
            self.layer.setDrawableSize(pixels);
        }
        let u = &mut self.uniforms;
        u.size = [pixels.width as f32, pixels.height as f32];
        u.scale = scale as f32;
        scene.apply(u);
        // Moves while the app is in front; Reduce Motion holds it still.
        let paused = self.still || super::motion::reduced() || !NSApplication::sharedApplication(mtm).isActive();
        let now = Instant::now();
        let down = NSEvent::pressedMouseButtons() & 1 != 0;
        // The window lags the pointer that drags it, which is no stroke through the water; and a
        // press on its title bar no touch of it.
        let pointer = window.mouseLocationOutsideOfEventStream();
        let bar = window.contentLayoutRect();
        let moved = window.inLiveResize() || std::mem::replace(&mut self.frame, window.frame()) != window.frame();
        self.dragged = dragged(self.dragged, moved, down, !self.down && pointer.y >= bar.origin.y + bar.size.height);
        if self.dragged {
            self.press_start = None;
        }
        if !paused {
            // Time advances only while drawing, so the picture resumes where it paused.
            u.time += (now - self.last).as_secs_f32().min(1.0 / 15.0) * 0.7;
            // The water is touched where the pointer is, not where the light has got to.
            let passed = (now - self.last).as_secs_f32().min(0.1);
            for drop in &mut u.drops {
                drop.0[2] = (drop.0[2] + passed).min(9.0);
            }
            // The light eases after the pointer while it is over the window, and lets go when it leaves.
            let at = self.view.convertPoint_fromView(pointer, None);
            let inside = point_in(self.view.bounds(), at) && window.isKeyWindow();
            let target = [at.x as f32 * u.scale, (size.height - at.y) as f32 * u.scale];
            if inside && !self.dragged {
                let k = if u.hold < 0.02 { 1.0 } else { 0.10 };
                u.pointer = [u.pointer[0] + (target[0] - u.pointer[0]) * k, u.pointer[1] + (target[1] - u.pointer[1]) * k];
            }
            if self.dragged {
                // Touched anew from where it is let go.
                self.touched = None;
            } else if inside && self.touched.is_none_or(|[x, y]| (target[0] - x).hypot(target[1] - y) > DROP_EVERY * u.scale) {
                // Only where it was moved to: not where it happened to be as the window came up.
                if self.touched.is_some() {
                    u.drops.rotate_right(1);
                    u.drops[0] = Drop4([target[0], target[1], 0.0, 0.0]);
                }
                self.touched = Some(target);
            } else if !inside {
                self.touched = None;
            }
            u.hold += (if inside { 1.0 } else { 0.0 } - u.hold) * 0.05;
            // A click on the window starts a ring there.
            if down && !self.down && inside && !self.dragged {
                u.press = target;
                self.press_start = Some(now);
            }
        }
        // Kept while paused too: the click that closes a sheet starts no ring.
        self.down = down;
        // None runs on under what the click opened.
        if self.still {
            self.press_start = None;
            u.drops = Default::default();
        }
        // The ring is gone by 1.6 s; holding the age past it lets a resting frame compare equal.
        u.press_age = self.press_start.map_or(9.0, |s| (now - s).as_secs_f32().min(9.0));
        self.last = now;
        let fade = self.fading.map(|(old, start)| (old, ((now - start).as_secs_f32() / 0.5).min(1.0)));
        if fade.is_some_and(|(_, t)| t >= 1.0) {
            self.fading = None;
        }
        // What no longer shows is let go of (one that couldn't be read stays, not to be read again).
        if fade.is_none() {
            self.pictures.retain(|(n, kept)| *n == scene.picture || kept.is_none());
        }
        let on = [scene.picture, fade.map_or(0, |(old, _)| old.picture)];
        self.play(if paused { &[] } else { &on });
        // A held frame is drawn once.
        if paused && fade.is_none() && self.shown == Some(self.uniforms) {
            return;
        }
        self.shown = Some(self.uniforms);
        let uniforms = self.uniforms;
        let device = self.queue.device();
        let mut now_of = |n: u64| match self.pictures.iter_mut().find(|(m, _)| *m == n).and_then(|(_, k)| k.as_mut()) {
            Some(Kept::Picture(t, _)) => t.clone(),
            Some(Kept::Movie(m, _)) => m.frame(&device).clone(),
            None => self.blank.clone(),
        };
        let (over, under_it) = (now_of(on[0]), now_of(on[1]));
        autoreleasepool(|_| {
            let (Some(drawable), Some(commands)) = (self.layer.nextDrawable(), self.queue.commandBuffer()) else { return };
            // SAFETY: index 0 is always a valid colour attachment slot.
            let target = unsafe { self.pass.colorAttachments().objectAtIndexedSubscript(0) };
            target.setTexture(Some(&drawable.texture()));
            if let Some(encoder) = commands.renderCommandEncoderWithDescriptor(&self.pass) {
                encoder.setRenderPipelineState(&self.pipeline);
                let pass = |u: &Uniforms, picture: &Texture, alpha: f32| {
                    // SAFETY: `backdrop` takes a texture at 0.
                    unsafe { encoder.setFragmentTexture_atIndex(Some(picture), 0) };
                    encoder.setBlendColorRed_green_blue_alpha(0.0, 0.0, 0.0, alpha);
                    // SAFETY: the bytes of a plain `repr(C)` struct, copied by Metal before this returns.
                    unsafe { encoder.setFragmentBytes_length_atIndex(NonNull::from(u).cast(), size_of::<Uniforms>(), 0) };
                    // SAFETY: one triangle the vertex function makes from its ids.
                    unsafe { encoder.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3) };
                };
                match fade {
                    Some((old, t)) => {
                        let mut under = uniforms;
                        old.apply(&mut under);
                        pass(&under, &under_it, 1.0);
                        // `.smooth`: eased in and out.
                        pass(&uniforms, &over, t * t * (3.0 - 2.0 * t));
                    }
                    None => pass(&uniforms, &over, 1.0),
                }
                encoder.endEncoding();
            }
            target.setTexture(None);
            let drawable: &ProtocolObject<dyn MTLDrawable> = ProtocolObject::from_ref(&*drawable);
            commands.presentDrawable(drawable);
            commands.commit();
        });
    }
}

/// Whether the window is being dragged: it moved since the last frame, or the button went down on
/// its title bar (`on_bar`); and then until the button is let go.
fn dragged(was: bool, moved: bool, down: bool, on_bar: bool) -> bool {
    moved || down && (was || on_bar)
}

#[cfg(test)]
#[test]
fn a_drag_lasts_until_the_button_is_let_go() {
    assert!(!dragged(false, false, true, false), "a press on the page");
    assert!(dragged(false, false, true, true), "a press on the title bar");
    assert!(dragged(false, true, true, false), "the window follows the pointer");
    assert!(dragged(true, false, true, false), "held still halfway");
    assert!(!dragged(true, false, false, false), "let go");
}

fn point_in(rect: CGRect, p: CGPoint) -> bool {
    p.x >= rect.origin.x && p.y >= rect.origin.y && p.x < rect.origin.x + rect.size.width && p.y < rect.origin.y + rect.size.height
}

/// Gloss.swift's shader, as it was there, with the pad's symbols adrift over it (`symbols`) and,
/// in `backdrop`, the Mac's grain.
const SOURCE: &str = r#"
#include <metal_stdlib>
using namespace metal;

struct Uniforms {
    float2 size;
    float time;
    float lit;
    float4 tint;
    float4 seed;
    float2 pointer;
    float hold;
    float scale;
    float2 press;
    float pressAge;
    float look;
    float2 tilt;
    float day;
    float picture;
    float effect;
    float4 part;
    float4 drops[12];
};

// One triangle that covers the view.
vertex float4 corner(uint id [[vertex_id]]) {
    return float4(float2((id << 1) & 2, id & 2) * 2.0 - 1.0, 0.0, 1.0);
}

static float hash(float n) { return fract(sin(n * 127.1) * 43758.5453); }

// Two clocks for everything that moves. On the Mac both are the slow drift. On a device that
// is being tilted the drift stands still and each axis of lean winds its own clock, so the
// picture travels the same paths, steered by hand. Kept faint, so it is felt more than seen:
// a quarter turn is worth 6 s of drift.
static float2 clocks(constant Uniforms &u) { return u.time + 6.0 * u.tilt; }
// The lamp slides toward the raised edge, as a reflection does on a tilted pane.
static float2 slide(constant Uniforms &u) { return u.tilt * float2(0.05, 0.035); }

// A fan of glossy blades opening from a right-hand corner, just outside the window, so the
// folds run out toward the left, where the text is, already in shadow.
static float pleats(float2 p, float aspect, constant Uniforms &u) {
    bool top = fract(u.seed.x * 7.3) > 0.5;
    float2 origin = float2(aspect + 0.05 + 0.12 * u.seed.y, top ? -0.06 - 0.12 * u.seed.z : 1.06 + 0.12 * u.seed.z);
    float2 q = p - origin;
    float r = length(q);
    float a = atan2(q.y, q.x);
    float s = top ? (a - M_PI_2_F) / M_PI_2_F : (a + M_PI_F) / M_PI_2_F;
    float2 t = clocks(u);
    // Blades bow a little, like cloth under its own weight.
    s += (u.seed.w - 0.5) * 0.45 * (r - 0.8) + 0.07 * sin(r * 2.6 + u.seed.z * 30.0 + t.x * 0.05);

    float count = floor(4.0 + 3.0 * u.seed.y);
    float w = s * count
        + 0.34 * sin(s * 5.0 + u.seed.z * 40.0)
        + 0.17 * sin(s * 11.0 + u.seed.w * 70.0 + t.y * 0.07)
        + 0.07 * sin(s * 3.0 + t.x * 0.11);
    float blade = floor(w);
    float f = fract(w);

    // Under the pointer the bands gather at its distance and the lamp comes to it.
    float2 hand = u.pointer / u.size.y;
    float reach = 0.78 + 0.36 * sin(blade * 1.9 + u.seed.z * 20.0 + t.y * 0.13);
    reach = mix(reach, length(hand - origin), 0.75 * u.hold);
    float band = exp(-pow((r - reach) / mix(0.50, 0.30, u.hold), 2.0));
    float2 lamp = float2(aspect * (0.62 + 0.12 * u.seed.w) + 0.06 * sin(t.x * 0.05), 0.36 + 0.10 * cos(t.y * 0.04)) - slide(u);
    lamp = mix(lamp, hand, u.hold);
    float pool = exp(-dot(p - lamp, p - lamp) / 0.42);

    // Each blade climbs from the shadow of the fold before it to a lit lip at its own edge.
    // Out of focus everywhere, a little less so near the light: folds melt into each other.
    float soft = 0.45 + 0.45 * (1.0 - pool);
    float face = smoothstep(0.0, 0.75, f) * smoothstep(1.0, 1.0 - soft, f);
    float lip = (1.0 - f - soft * 0.5) * r * u.size.y / u.scale * M_PI_2_F / count;
    float rim = exp(-lip * lip / mix(6000.0, 1200.0, pool));

    return face * (0.05 + 0.80 * band) * (0.10 + 0.90 * pool) * (0.70 + 0.30 * hash(blade + u.seed.x * 9.0)) * 0.85
        + rim * 0.10 * (0.12 + band) * (0.12 + pool);
}

// Thick liquid: the plane folded through itself a few times, lit along one contour.
static float liquid(float2 p, constant Uniforms &u) {
    // Turned and stretched by the seed, so no two fields share a grain.
    float turn = u.seed.w * 6.2832;
    float2 q = float2(p.x * cos(turn) - p.y * sin(turn), p.x * sin(turn) + p.y * cos(turn));
    q = q * float2(1.25 + 0.6 * u.seed.y, 1.45 + 0.5 * u.seed.z) + u.seed.zw * 9.0;
    float2 t = clocks(u);
    // Folded through itself four times: long tongues of light curling round pools of dark.
    q += 1.10 * float2(sin(q.y * 1.25 + t.x * 0.090), cos(q.x * 1.05 - t.y * 0.075));
    q += 0.70 * float2(sin(q.y * 1.90 - t.x * 0.060 + 1.7), cos(q.x * 1.70 + t.y * 0.050 + 4.1));
    q += 0.42 * float2(sin(q.y * 2.80 + t.x * 0.040 + 0.6), cos(q.x * 2.60 - t.y * 0.045 + 2.9));
    q += 0.20 * float2(sin(q.y * 4.30 - t.x * 0.030 + 3.3), cos(q.x * 4.10 + t.y * 0.035 + 5.2));
    float v = 0.5 + 0.5 * sin(q.x * 1.10 + q.y * 0.80);
    // Black hollows, a wide blue body, and white where a fold crests.
    float body = pow(smoothstep(0.16, 0.88, v), 1.15);
    float gloss = exp(-pow((v - 0.93) / 0.06, 2.0));
    // A lamp high on the right keeps a seed that lands in a hollow from drawing nothing.
    float2 lamp = p - float2(u.size.x / u.size.y * 0.64, 0.30) + slide(u);
    return body * 0.95 + gloss * 0.22 + 0.42 * exp(-dot(lamp, lamp) / 0.30) * (0.40 + 0.60 * v);
}

// Smooth noise along a line, and four octaves of it.
static float noise1(float x) {
    float i = floor(x);
    float f = fract(x);
    f = f * f * (3.0 - 2.0 * f);
    return mix(hash(i), hash(i + 1.0), f);
}
static float fbm1(float x) {
    float v = 0.0;
    float a = 0.5;
    for (int k = 0; k < 4; k++) {
        v += a * noise1(x);
        x = x * 2.03 + 17.0;
        a *= 0.5;
    }
    return v;
}

// Aurora: three curtains of light hung across the window, swaying and breathing, each
// brightest along its lower hem with thin rays rising from it, which the reeded glass breaks
// into its ribs. Stars twinkle in the dark between. The pointer draws the hems up to it.
static float aurora(float2 p, float aspect, constant Uniforms &u) {
    float2 t = clocks(u);
    float2 hand = u.pointer / u.size.y;
    float light = 0.0;
    for (int k = 0; k < 3; k++) {
        float fk = float(k);
        float s = u.seed.y * 13.0 + u.seed.z * 7.0 + fk * 3.7;
        // The hem: a long slow swell with a quicker wander on it.
        float hem = 0.30 + 0.13 * fk + 0.05 * sin(s)
            + 0.09 * sin(p.x * (1.1 + 0.3 * fk) + t.x * (0.07 + 0.02 * fk) + s)
            + 0.07 * (fbm1(p.x * 2.4 + t.y * 0.05 + s * 5.0) - 0.47);
        float near = exp(-pow((p.x - hand.x) / 0.35, 2.0));
        hem = mix(hem, hand.y + 0.06, 0.55 * u.hold * near);
        // Above the hem the curtain fades upward; below it, a soft glow, so no hard edge
        // reads as a skyline.
        float h = hem - p.y;
        float tall = 0.20 + 0.10 * fk + 0.08 * fbm1(p.x * 1.3 + s);
        float body = h > 0.0 ? exp(-h / tall) : exp(-h * h / 0.006);
        // Rays: thin, uneven, drifting along the hem.
        float rays = 0.45 + 0.55 * pow(noise1(p.x * 46.0 + s * 9.0 + t.x * 0.35 + 3.0 * fbm1(p.x * 3.0 + t.y * 0.04)), 1.6);
        // Each curtain fades out toward its ends, the near one over the right two thirds.
        float span = smoothstep(-0.2 + 0.25 * fk, 0.45 + 0.2 * fk, p.x) * smoothstep(aspect + 0.4, aspect - 0.2, p.x);
        float breathe = 0.80 + 0.20 * sin(t.x * (0.21 + 0.05 * fk) + s * 2.0);
        light += body * rays * span * breathe * (0.62 - 0.14 * fk);
    }
    // Stars, one in some cells of a grid, each twinkling at its own pace.
    float cell = 0.045;
    float2 c = floor(p / cell);
    float r = hash(c.x * 57.0 + c.y * 113.0 + u.seed.x * 91.0);
    float stars = 0.0;
    if (r > 0.86) {
        float2 at = (c + 0.5 + 0.6 * (float2(hash(r * 31.0), hash(r * 47.0)) - 0.5)) * cell;
        float2 d = (p - at) * u.size.y / u.scale;
        float twinkle = 0.55 + 0.45 * sin(u.time * (0.8 + 1.6 * hash(r * 13.0)) + r * 60.0);
        stars = exp(-dot(d, d) / 3.0) * twinkle * (0.6 + 0.4 * hash(r * 7.0));
    }
    // A low glow behind the curtains, so the sky is never flat black.
    float2 lamp = p - float2(aspect * 0.66, 0.42) + slide(u);
    float glow = 0.22 * exp(-dot(lamp, lamp) / 0.35);
    return light + glow + stars * 0.9 * (1.0 - min(light, 1.0));
}

// The lower left stays dark for the title and the status rows.
static float shade(float2 uv) {
    return 1.0 - 0.88 * smoothstep(0.34, 0.70, uv.y) * smoothstep(0.90, 0.38, uv.x);
}

// On a light page the same light is ink on paper: none leaves the paper, more a deeper blue.
static float3 day(float lum, constant Uniforms &u) {
    const float3 paper = float3(0.957, 0.969, 0.984);
    const float3 sky = float3(0.690, 0.840, 0.985);
    const float3 blue = float3(0.360, 0.660, 0.965);
    float3 crest = mix(float3(0.140, 0.460, 0.900), u.tint.rgb, u.tint.a);
    float3 color = mix(paper, sky, smoothstep(0.0, 0.40, lum));
    color = mix(color, blue, smoothstep(0.26, 0.72, lum));
    return mix(color, crest, smoothstep(0.62, 1.15, lum));
}

static float3 ramp(float lum, constant Uniforms &u) {
    if (u.day > 0.5) {
        return day(lum, u);
    }
    const float3 navy = float3(0.008, 0.016, 0.045);
    const float3 deep = float3(0.000, 0.216, 0.569);
    const float3 blue = float3(0.000, 0.439, 0.820);
    float3 ice = mix(float3(0.84, 0.92, 1.00), u.tint.rgb, u.tint.a);
    float3 color = mix(navy, deep, smoothstep(0.0, 0.40, lum));
    color = mix(color, blue, smoothstep(0.26, 0.72, lum));
    return mix(color, ice, smoothstep(0.62, 1.15, lum));
}

// Film grain, fixed to the pixels: it gives the gloss a tooth and hides banding in the dark.
static float3 grain(float2 pixel) {
    float n = fract(sin(dot(floor(pixel), float2(12.9898, 78.233))) * 43758.5453);
    return float3((n - 0.5) * 0.075);
}

// How far `q` is from the line of a pad's symbol about 1 across from its middle: triangle,
// circle, cross, square.
static float symbol(float2 q, int kind) {
    if (kind == 0) {
        const float k = 1.7320508;
        q = float2(abs(q.x) - 0.95, 0.95 / k - q.y - 0.12);
        if (q.x + k * q.y > 0.0) { q = float2(q.x - k * q.y, -k * q.x - q.y) / 2.0; }
        q.x -= clamp(q.x, -1.9, 0.0);
        return length(q);
    }
    if (kind == 1) { return abs(length(q) - 0.86); }
    if (kind == 2) {
        q = abs(q);
        return length(q - clamp((q.x + q.y) * 0.5, 0.0, 0.74));
    }
    float2 d = abs(q) - 0.74;
    return abs(length(max(d, 0.0)) + min(max(d.x, d.y), 0.0));
}

// The pad's four symbols adrift in front of the glass, thin lines of light in their own colours:
// they rise slowly, swaying and turning, the far ones small, faint and out of focus. The
// pointer draws the near ones along a little. They keep clear of the page's words (`shade`).
static float3 symbols(float3 color, float2 p, float2 uv, float aspect, constant Uniforms &u) {
    const int count = 12;
    const float3 lights[4] = { float3(0.30, 0.90, 0.74), float3(1.00, 0.42, 0.46), float3(0.52, 0.72, 1.00), float3(0.96, 0.56, 0.86) };
    const float3 inks[4] = { float3(0.05, 0.66, 0.54), float3(0.92, 0.28, 0.34), float3(0.20, 0.46, 0.94), float3(0.84, 0.36, 0.72) };
    float clear = shade(uv) * u.lit;
    float2 hand = u.pointer / u.size.y - float2(aspect, 1.0) * 0.5;
    for (int i = 0; i < count; i++) {
        float k = float(i);
        float s = k * 3.17 + u.seed.y * 41.0 + u.seed.w * 17.0;
        float depth = hash(s + 0.3);
        float size = mix(0.018, 0.050, depth * depth);
        // Spread by the golden ratio, so no two rise together, then across.
        float life = fract(k * 0.618034 + u.seed.z + u.time * mix(0.007, 0.014, depth));
        float2 at = float2(
            aspect * (0.26 + 0.72 * fract(k * 0.381966 + hash(s + 1.1) * 0.25)) + 0.018 * sin(u.time * 0.23 + s),
            1.10 - 1.20 * life);
        at += hand * 0.05 * depth * u.hold;
        float2 q = p - at;
        if (dot(q, q) > size * size * 7.0) { continue; }
        // Never far: a cross on its side is a plus, a triangle a play button.
        float turn = (hash(s + 2.7) - 0.5) * 0.36 + 0.14 * sin(u.time * 0.17 + s * 1.9);
        q = float2(q.x * cos(turn) - q.y * sin(turn), q.x * sin(turn) + q.y * cos(turn));
        int kind = i % 4;
        // In points from the line.
        float d = symbol(q / size, kind) * size * u.size.y / u.scale;
        float blur = mix(2.6, 0.7, depth);
        float line = 1.0 - smoothstep(max(mix(0.9, 1.7, depth) - blur * 0.5, 0.0), mix(0.9, 1.7, depth) + blur, d);
        float halo = 0.30 * exp(-d * d / 40.0);
        float fade = smoothstep(0.0, 0.12, life) * smoothstep(1.0, 0.86, life);
        float a = (0.85 * line + halo) * mix(0.30, 0.80, depth) * fade * clear;
        color = u.day > 0.5 ? mix(color, inks[kind], a * 0.75) : color + lights[kind] * a * (1.0 - color);
    }
    return color;
}

// A press sends one slow ring out from it: how far it pushes what is at `at` (in pixels) aside,
// and in `crest` how high the wave stands there, -1 to 1.
static float2 ring(float2 at, constant Uniforms &u, thread float &crest) {
    crest = 0.0;
    if (u.pressAge >= 1.6) { return 0.0; }
    float2 d = at - u.press;
    float dist = length(d);
    float pt = u.scale;
    float front = 300.0 * pt * (1.0 - exp(-u.pressAge * 2.4));
    float fade = 1.0 - u.pressAge / 1.6;
    crest = sin((dist - front) / (26.0 * pt)) * exp(-pow((dist - front) / (60.0 * pt), 2.0)) * fade * fade;
    return d / max(dist, 1.0) * crest * 14.0 * pt;
}

// The pointer drawn through water: each place it lately touched sends out a small ring, and
// together they are its wake.
static float2 ripples(float2 at, constant Uniforms &u, thread float &crest) {
    float2 push = 0.0;
    crest = 0.0;
    for (int i = 0; i < 12; i++) {
        float age = u.drops[i].z;
        if (age >= 1.3) { continue; }
        float2 d = at - u.drops[i].xy;
        float dist = length(d) / u.scale;
        float from = dist - 105.0 * age - 4.0;
        if (abs(from) > 48.0) { continue; }
        float left = 1.0 - age / 1.3;
        float wave = sin(from / 5.5) * exp(-from * from / 340.0) * left * left * smoothstep(0.0, 0.05, age);
        crest += wave;
        push += d / max(length(d), 1.0) * wave;
    }
    crest = clamp(crest, -1.5, 1.5);
    return clamp(push, -1.5, 1.5) * 4.5 * u.scale;
}

// Flakes at every depth, the near ones large, quick and soft, swaying as they fall; the pointer
// leans them its way.
static float snow(float2 p, constant Uniforms &u) {
    float sum = 0.0;
    float lean = u.hold * (u.pointer.x / u.size.x - 0.5);
    for (int k = 0; k < 6; k++) {
        float near = float(k) / 5.0;
        float2 q = p * mix(26.0, 7.0, near);
        q.y -= u.time * mix(0.9, 1.15, near);
        q.x += 0.5 * sin(u.time * 0.35 + float(k) * 2.1 + q.y * 0.35) - lean * p.y * 4.0 + float(k) * 7.3;
        float2 cell = floor(q);
        float r = hash(cell.x * 57.0 + cell.y * 113.0 + float(k) * 19.0);
        if (r < 0.66) { continue; }
        r = fract(r * 97.0);
        float2 off = 0.55 * (float2(hash(r * 31.0), hash(r * 47.0)) - 0.5);
        float size = mix(0.05, 0.20, pow(hash(r * 13.0), 2.0));
        sum += smoothstep(size, size * mix(0.45, 0.05, near), length(fract(q) - 0.5 - off)) * mix(0.35, 0.80, hash(r * 7.0));
    }
    return min(sum, 1.0);
}

// Thin slanting streaks, three depths of them.
static float rain(float2 p, constant Uniforms &u) {
    float sum = 0.0;
    for (int k = 0; k < 3; k++) {
        float near = float(k) / 2.0;
        float2 q = float2(p.x + p.y * 0.10, p.y) * float2(mix(70.0, 34.0, near), mix(4.5, 2.2, near));
        q.y -= u.time * mix(4.2, 5.6, near) + hash(floor(q.x) + float(k) * 31.0) * 17.0;
        float r = hash(floor(q.x) * 57.0 + floor(q.y) * 113.0 + float(k) * 19.0);
        if (r < 0.55) { continue; }
        float2 f = fract(q);
        float streak = smoothstep(0.10, 0.0, abs(f.x - 0.5)) * smoothstep(0.05, 0.75, f.y) * smoothstep(1.0, 0.92, f.y);
        sum += streak * mix(0.20, 0.45, near) * r;
    }
    return min(sum, 1.0);
}

// The person's picture, filling the page, and over it the effect they chose (`options::effects`):
// 0 none, and it lies still; 1 water, which the pointer and a press ripple, the waves catching a
// little light; 2 snow; 3 rain; 4 curtains of aurora; 5 the pad's symbols. Under all but none it
// drifts a little, as the looks do. It falls away under the page's words, to the dark or to paper,
// and with the console's light.
static float3 photo(float2 at, float2 uv, float aspect, texture2d<float> picture, constant Uniforms &u) {
    constexpr sampler s(filter::linear, address::clamp_to_edge);
    int effect = int(u.effect + 0.5);
    float ringCrest = 0.0, rippleCrest = 0.0;
    if (effect == 1) { at += ring(at, u, ringCrest) + ripples(at, u, rippleCrest); }
    float2 c = (at / u.size - 0.5) * (effect == 0 ? 1.0 : 0.95);
    c *= aspect > u.picture ? float2(1.0, u.picture / aspect) : float2(aspect / u.picture, 1.0);
    if (effect != 0) {
        c += 0.012 * float2(sin(u.time * 0.07), cos(u.time * 0.05)) - 0.010 * u.hold * (u.pointer / u.size - 0.5);
    }
    float3 color = picture.sample(s, u.part.xy + clamp(c + 0.5, 0.0, 1.0) * u.part.zw).rgb;
    color = clamp(color + 0.10 * ringCrest + 0.055 * rippleCrest, 0.0, 1.0);
    float2 p = uv * float2(aspect, 1.0);
    if (effect == 4) {
        // Green at the hems, violet above, as light added to the picture.
        float lum = min(aurora(p, aspect, u), 1.2);
        float3 glow = mix(float3(0.62, 0.36, 1.00), float3(0.18, 0.98, 0.66), smoothstep(0.05, 0.50, p.y));
        color = 1.0 - (1.0 - color) * (1.0 - 0.75 * clamp(lum * glow, 0.0, 1.0));
    }
    float keep = mix(1.0, shade(uv), 0.85) * mix(0.55, 1.0, u.lit);
    color = u.day > 0.5 ? mix(float3(0.957, 0.969, 0.984), color, keep) : color * keep;
    // In front of it all, thinner over the words.
    float thin = mix(0.35, 1.0, shade(uv));
    if (effect == 2) { color = mix(color, float3(1.0), snow(p, u) * thin); }
    if (effect == 3) { color = mix(color, float3(0.86, 0.92, 1.0), rain(p, u) * thin); }
    return effect == 5 ? symbols(color, p, uv, aspect, u) : color;
}

static float3 surface(float4 position, texture2d<float> picture, constant Uniforms &u) {
    float aspect = u.size.x / u.size.y;
    float2 p = position.xy / u.size.y;
    float2 uv = position.xy / u.size;
    if (u.look > 2.5) {
        return photo(position.xy, uv, aspect, picture, u);
    }

    // A pane of reeded glass over the surface: each rib is a lens that squeezes a wider
    // slice of what is behind it into its own width, so shapes break and stretch from rib
    // to rib.
    float rib = 30.0 * u.scale;
    float f = fract(position.x / rib);
    float2 behind = float2((floor(position.x / rib) + 0.5 + (f - 0.5) * 3.2) * rib, position.y);
    // A press sends one slow ring through the surface under the glass. It bends the picture
    // that is already there and adds no light, so it reads as touch, not as a highlight.
    float crest;
    behind += ring(behind, u, crest);
    float lum;
    if (u.look < 0.5) {
        float2 off = (behind - u.pointer) / u.size.y;
        lum = liquid(behind / u.size.y, u) * (0.50 + 0.20 * u.hold * exp(-dot(off, off) / 0.06));
    } else if (u.look < 1.5) {
        lum = pleats(behind / u.size.y, aspect, u);
    } else {
        lum = aurora(behind / u.size.y, aspect, u);
    }
    // Light runs down one side of each rib and the seam between two stays dark.
    float seam = exp(-pow(f * rib / u.scale / 1.1, 2.0));
    lum = lum * (0.88 + 0.20 * f) + 0.012 * f;
    float3 color = ramp(lum * shade(uv) * u.lit, u) * (1.0 - (u.day > 0.5 ? 0.04 : 0.30) * seam);
    return symbols(color, p, uv, aspect, u) + grain(position.xy) * (u.day > 0.5 ? 0.35 : 1.0);
}

// `Grain`: grey noise from 96 to 160, one value a point, laid over at 14% in overlay blend.
fragment float4 backdrop(float4 position [[position]], texture2d<float> picture [[texture(0)]],
                         constant Uniforms &u [[buffer(0)]]) {
    float3 b = clamp(surface(position, picture, u), 0.0, 1.0);
    if (u.look > 2.5) { return float4(b, 1.0); }
    float2 point = floor(position.xy / u.scale);
    float g = (96.0 + 64.0 * fract(sin(dot(point, float2(41.31, 289.97))) * 24634.6345)) / 255.0;
    float3 over = select(1.0 - 2.0 * (1.0 - b) * (1.0 - g), 2.0 * b * g, b < 0.5);
    // Less of it on a light page, where the eye picks out dark specks sooner.
    return float4(mix(b, over, u.day > 0.5 ? 0.05 : 0.14), 1.0);
}
"#;
