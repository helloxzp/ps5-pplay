//! The stream screen (performance monitor, stream bar, quick menu, popovers, notices), drawn
//! with egui into each frame's drawable after the picture: rp-media's sink calls it through
//! `rp_media::apple::overlay::Overlay` ([`install`]).
//!
//! The app sends what to show as JSON ([`ui::State`]), its pictures and the pointer through
//! [`link`]; every frame the presenter lays it out and paints it ([`paint`]), and a button
//! pressed goes back to the app as its id. Points are the layer's, mapped to the drawable
//! through its `contentsRect`, so a crop or zoom of the picture leaves the overlay where it was.

mod bar;
pub(crate) mod fonts;
pub mod link;
mod menu;
mod monitor;
pub(crate) mod paint;
mod popover;
mod quick;
mod switching;
mod toast;
pub(crate) mod ui;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_metal::{MTLCommandBuffer, MTLDevice, MTLTexture};
use objc2_quartz_core::CAMetalLayer;

use link::Input;
use rp_media::apple::overlay::Backdrop;

/// Makes every video sink from now on draw this overlay. Once is enough; again does nothing.
pub fn install() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        rp_media::apple::overlay::set_maker(Some(Box::new(|device| {
            Overlay::new(device).map(|o| Box::new(o) as Box<dyn rp_media::apple::overlay::Overlay>)
        })));
    });
}

struct Overlay {
    ctx: egui::Context,
    painter: paint::Painter,
    state: ui::State,
    started: Instant,
    /// The app's pictures as textures, and the link's count they are up to.
    images: HashMap<String, (Arc<link::Image>, egui::TextureHandle)>,
    icons: ui::Icons,
    images_seen: u64,
}

impl rp_media::apple::overlay::Overlay for Overlay {
    /// Draws the overlay the app asks for; nothing when it asks for nothing.
    fn draw(
        &mut self,
        commands: &ProtocolObject<dyn MTLCommandBuffer>,
        target: &ProtocolObject<dyn MTLTexture>,
        layer: &CAMetalLayer,
        hdr: bool,
        backdrop: Backdrop,
    ) {
        let link = link::link();
        let (json, inputs) = link.take();
        if let Some((seen, images)) = link.images_since(self.images_seen) {
            self.images_seen = seen;
            self.load(images);
        }
        let actions = self.draw_with(commands, target, layer, hdr, json, &inputs, backdrop);
        link.set_wants_pointer(self.ctx.is_pointer_over_egui() || bar::holds_pointer(&self.ctx));
        if self.ctx.has_requested_repaint() {
            rp_media::apple::overlay::redraw();
        }
        for (id, r) in actions {
            link.act(id, [r.min.x, r.min.y, r.width(), r.height()]);
        }
    }
}

impl Overlay {
    fn new(device: Retained<ProtocolObject<dyn MTLDevice>>) -> Option<Self> {
        let ctx = egui::Context::default();
        ctx.set_fonts(fonts::definitions());
        Some(Self {
            ctx,
            painter: paint::Painter::new(device)?,
            state: ui::State::default(),
            started: Instant::now(),
            images: HashMap::new(),
            icons: ui::Icons::new(),
            images_seen: 0,
        })
    }

    /// Makes textures of the app's pictures it doesn't have yet.
    fn load(&mut self, images: Vec<(String, Arc<link::Image>)>) {
        for (name, image) in images {
            if self.images.get(&name).is_some_and(|(had, _)| Arc::ptr_eq(had, &image)) {
                continue;
            }
            if image.rgba.len() != image.size[0] * image.size[1] * 4 || image.scale <= 0.0 {
                continue;
            }
            let color = egui::ColorImage::from_rgba_premultiplied(image.size, &image.rgba);
            let texture = self.ctx.load_texture(&name, color, egui::TextureOptions::LINEAR);
            let points = egui::vec2(image.size[0] as f32, image.size[1] as f32) / image.scale;
            self.icons.insert(name.clone(), (texture.id(), points));
            self.images.insert(name, (image, texture));
        }
    }

    /// As `draw`, from `json` (a new state, if any) and `inputs`; returns the buttons pressed.
    #[allow(clippy::too_many_arguments)]
    fn draw_with(
        &mut self,
        commands: &ProtocolObject<dyn MTLCommandBuffer>,
        target: &ProtocolObject<dyn MTLTexture>,
        layer: &CAMetalLayer,
        hdr: bool,
        json: Option<String>,
        inputs: &[Input],
        backdrop: Backdrop,
    ) -> Vec<(String, egui::Rect)> {
        if let Some(json) = json {
            // JSON it cannot read shows nothing, and says why.
            self.state = serde_json::from_str(&json).unwrap_or_else(|e| {
                if !json.is_empty() {
                    eprintln!("overlay: unreadable state ({e})");
                }
                ui::State::default()
            });
        }
        if self.state == ui::State::default() {
            return Vec::new();
        }
        let bounds = layer.bounds().size;
        let shown = layer.contentsRect();
        let (width, height) = (target.width() as f32, target.height() as f32);
        if bounds.width <= 0.0 || bounds.height <= 0.0 || shown.size.width <= 0.0 {
            return Vec::new();
        }
        // The part of the view the shown drawable covers: all of it, unless a fixed shape
        // narrower or wider than the view is fitted in it (`resizeAspect`), with bars beside.
        // The overlay is laid out in that part; the pointer, given in the view, moves with it.
        let shown_px = egui::vec2(shown.size.width as f32 * width, shown.size.height as f32 * height);
        let (size, offset, zoom, scale) = covered(egui::vec2(bounds.width as f32, bounds.height as f32), shown_px);
        // Where the covered part's top left is in the drawable.
        let origin = [shown.origin.x as f32 * width, shown.origin.y as f32 * height];
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            time: Some(self.started.elapsed().as_secs_f64()),
            events: inputs.iter().map(|i| egui_event(i, offset, zoom)).collect(),
            focused: true,
            ..Default::default()
        };
        input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(scale);
        let (state, icons) = (&self.state, &self.icons);
        let mut actions = Vec::new();
        let mut output = self.ctx.run_ui(input, |ui| actions = ui::draw(ui, size, state, icons));
        let primitives = self.ctx.tessellate(std::mem::take(&mut output.shapes), output.pixels_per_point);
        let place = paint::Place::new(origin, scale, [width, height], hdr);
        let glass = primitives.iter().any(|p| matches!(&p.primitive, egui::epaint::Primitive::Mesh(m) if m.texture_id == paint::BACKDROP));
        let backdrop = if glass { backdrop() } else { None };
        self.painter.paint(commands, target, place, &primitives, &output.textures_delta, backdrop.as_deref());
        // Applied above; egui checks that nothing was dropped unseen.
        output.textures_delta.clear();
        actions
    }
}

/// The overlay is laid out at this size at least, and a larger picture shows it larger: its
/// panels keep their place and size against the picture as the window grows (2026-12-13).
/// 1280 × 720 is the stream window's smallest; a smaller view (an iPad) keeps its points.
const LAYOUT: egui::Vec2 = egui::vec2(1280.0, 720.0);

/// Where the overlay goes over a `view` (points) showing `shown` drawable pixels fitted in it:
/// the size it is laid out at, the covered part's offset in the view (points), the view's
/// points a laid-out point, and the drawable pixels a laid-out point.
fn covered(view: egui::Vec2, shown: egui::Vec2) -> (egui::Vec2, egui::Vec2, f32, f32) {
    let fit = (view.x / shown.x).min(view.y / shown.y);
    let size = shown * fit;
    let zoom = (size.x / LAYOUT.x).min(size.y / LAYOUT.y).max(1.0);
    (size / zoom, (view - size) / 2.0, zoom, zoom / fit)
}

/// The app's pointer report (view points) as egui takes it: `offset` into the covered part,
/// `zoom` view points a laid-out point.
fn egui_event(input: &Input, offset: egui::Vec2, zoom: f32) -> egui::Event {
    let at = |x: f32, y: f32| (egui::pos2(x, y) - offset) / zoom;
    match *input {
        Input::Moved { x, y } => egui::Event::PointerMoved(at(x, y)),
        Input::Button { x, y, pressed } => egui::Event::PointerButton {
            pos: at(x, y),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        },
        Input::Scroll { dx, dy } => egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(dx, dy) / zoom,
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Unknown,
        },
        Input::Left => egui::Event::PointerGone,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_overlay_lies_over_the_picture_where_a_fixed_shape_leaves_bars_beside_it() {
        // Fit: the drawable is the view's, at 2 pixels a point; nothing moves.
        let (size, offset, zoom, scale) = covered(egui::vec2(1280.0, 720.0), egui::vec2(2560.0, 1440.0));
        assert_eq!((size, offset, zoom, scale), (egui::vec2(1280.0, 720.0), egui::Vec2::ZERO, 1.0, 2.0));
        // 16:9.5 in a 16:9 window: narrower, its height the view's, centred with bars beside.
        let (size, offset, zoom, scale) = covered(egui::vec2(1280.0, 720.0), egui::vec2(2425.0, 1440.0));
        assert!((size.y - 720.0).abs() < 1e-3 && (size.x - 1212.5).abs() < 1e-3, "{size:?}");
        assert!((offset.x - 33.75).abs() < 1e-3 && offset.y.abs() < 1e-3 && zoom == 1.0 && (scale - 2.0).abs() < 1e-6);
        // A click at the view's x of a button laid out at the overlay's x lands on it.
        let event = egui_event(&Input::Button { x: 33.75 + 100.0, y: 50.0, pressed: true }, offset, zoom);
        assert!(matches!(event, egui::Event::PointerButton { pos, .. } if (pos.x - 100.0).abs() < 1e-3));
    }

    #[test]
    fn a_larger_window_shows_the_overlay_larger_laid_out_the_same() {
        // 2560 × 1440 points at 2 pixels each: laid out at 1280 × 720, twice as large.
        let (size, offset, zoom, scale) = covered(egui::vec2(2560.0, 1440.0), egui::vec2(5120.0, 2880.0));
        assert_eq!((size, offset, zoom, scale), (egui::vec2(1280.0, 720.0), egui::Vec2::ZERO, 2.0, 4.0));
        let event = egui_event(&Input::Moved { x: 400.0, y: 200.0 }, offset, zoom);
        assert!(matches!(event, egui::Event::PointerMoved(p) if p == egui::pos2(200.0, 100.0)));
        // An iPad's 1180 × 820 points: as they are.
        let (size, _, zoom, _) = covered(egui::vec2(1180.0, 820.0), egui::vec2(2360.0, 1640.0));
        assert_eq!((size, zoom), (egui::vec2(1180.0, 820.0), 1.0));
    }

    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_metal::{
        MTLCommandQueue, MTLCreateSystemDefaultDevice, MTLOrigin, MTLPixelFormat, MTLRegion, MTLSize,
        MTLStorageMode, MTLTextureDescriptor, MTLTextureUsage,
    };
    use std::ptr::NonNull;

    /// A shared BGRA texture `w` × `h` filled with `pixel`.
    fn filled(device: &ProtocolObject<dyn MTLDevice>, (w, h): (usize, usize), pixel: [u8; 4]) -> Retained<ProtocolObject<dyn MTLTexture>> {
        // SAFETY: a 2D descriptor with a non-zero size.
        let descriptor = unsafe {
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(MTLPixelFormat::BGRA8Unorm, w, h, false)
        };
        descriptor.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
        descriptor.setStorageMode(MTLStorageMode::Shared);
        let texture = device.newTextureWithDescriptor(&descriptor).expect("a texture");
        let region = MTLRegion { origin: MTLOrigin { x: 0, y: 0, z: 0 }, size: MTLSize { width: w, height: h, depth: 1 } };
        let bytes = pixel.repeat(w * h);
        // SAFETY: `bytes` holds the whole region.
        unsafe { texture.replaceRegion_mipmapLevel_withBytes_bytesPerRow(region, 0, NonNull::from(&bytes[0]).cast(), w * 4) };
        texture
    }

    /// The BGRA pixel at (x, y) of a frame `json` was drawn over, a 500 × 300 point layer on
    /// a 1000 × 600 drawable filled grey first; glass over a backdrop all `backdrop`, if given.
    fn drawn(json: &str, at: &[(usize, usize)], backdrop: Option<[u8; 4]>) -> Vec<[u8; 4]> {
        let device = MTLCreateSystemDefaultDevice().expect("a Metal device");
        let layer = CAMetalLayer::new();
        layer.setBounds(CGRect::new(CGPoint::ZERO, CGSize::new(500.0, 300.0)));
        let (w, h) = (1000, 600);
        let target = filled(&device, (w, h), [128; 4]);
        let region = MTLRegion { origin: MTLOrigin { x: 0, y: 0, z: 0 }, size: MTLSize { width: w, height: h, depth: 1 } };
        let backdrop = backdrop.map(|pixel| filled(&device, (w / 4, h / 4), pixel));
        let queue = device.newCommandQueue().expect("a queue");
        let commands = queue.commandBuffer().expect("a command buffer");
        let scratch = filled(&device, (w, h), [0; 4]);
        let mut overlay = Overlay::new(device).expect("the overlay's shader compiles");
        // Not through the process-wide link, which tests running at once would share. Twice: egui
        // only measures an area the first time it shows.
        overlay.draw_with(&commands, &scratch, &layer, false, Some(json.into()), &[], &mut || backdrop.clone());
        // A second later, the bar's slide in has run.
        overlay.started -= std::time::Duration::from_secs(1);
        overlay.draw_with(&commands, &target, &layer, false, None, &[], &mut || backdrop.clone());
        commands.commit();
        commands.waitUntilCompleted();
        let mut out = vec![0u8; w * h * 4];
        // SAFETY: `out` holds the whole region.
        unsafe { target.getBytes_bytesPerRow_fromRegion_mipmapLevel(NonNull::from(&mut out[0]).cast(), w * 4, region, 0) };
        at.iter().map(|&(x, y)| out[(y * w + x) * 4..][..4].try_into().unwrap()).collect()
    }

    #[test]
    fn the_monitor_is_drawn_over_the_picture_at_the_top_right() {
        let json = r#"{"monitor":{"metal":{"top":20,"fps":60,"frame":"16.67 ms","graph":[],"rows":[]}}}"#;
        // Inside the panel (points 380, 70: 230 wide ending 12 from the right edge), and far from it.
        let [inside, outside] = drawn(json, &[(760, 140), (100, 500)], None)[..] else { unreachable!() };
        assert!(inside[0] < 70, "the panel darkens the picture: {inside:?}");
        assert_eq!(outside, [128, 128, 128, 128], "elsewhere the picture is left alone");
    }

    #[test]
    fn nothing_asked_draws_nothing() {
        assert_eq!(drawn("{}", &[(760, 140)], None), vec![[128, 128, 128, 128]]);
        assert_eq!(drawn("not json", &[(760, 140)], None), vec![[128, 128, 128, 128]]);
    }

    #[test]
    fn the_bars_glass_shows_the_picture_behind_it() {
        let json = r#"{"bar":{"shown":true,"status":{"icon":"","text":"","help":""},"buttons":[]}}"#;
        // The status pill's middle (points 250, 28), and the plate above it (250, 5).
        let at = [(500, 56), (500, 10)];
        let blue = drawn(json, &at, Some([255, 0, 0, 255]));
        let red = drawn(json, &at, Some([0, 0, 255, 255]));
        assert!(blue[0][0] > blue[0][2] + 20 && red[0][2] > red[0][0] + 20, "{blue:?} {red:?}");
        // The plate is the picture darkened, whatever the backdrop.
        assert_eq!(blue[1], red[1]);
        assert!(blue[1][0] < 60 && blue[1][0] == blue[1][2], "{blue:?}");
    }
}
