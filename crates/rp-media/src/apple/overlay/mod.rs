//! The stream screen's overlay (performance monitor, and in time the stream bar and menus),
//! drawn with egui into each frame's drawable after the picture.
//!
//! The app writes what to show as JSON into the layer's `rpOverlay` key ([`ui::State`]); every
//! frame the presenter reads it, lays it out and paints it ([`paint`]). Points are the layer's,
//! mapped to the drawable through its `contentsRect`, so a crop or zoom of the picture leaves the
//! overlay where it was.

mod fonts;
mod paint;
mod ui;

use std::time::Instant;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::msg_send;
use objc2_foundation::{NSString, ns_string};
use objc2_metal::{MTLCommandBuffer, MTLDevice, MTLTexture};
use objc2_quartz_core::CAMetalLayer;

pub(super) struct Overlay {
    ctx: egui::Context,
    painter: paint::Painter,
    /// The JSON last read, and what it said.
    json: Option<Retained<NSString>>,
    state: ui::State,
    started: Instant,
}

impl Overlay {
    pub(super) fn new(device: Retained<ProtocolObject<dyn MTLDevice>>) -> Option<Self> {
        let ctx = egui::Context::default();
        ctx.set_fonts(fonts::definitions());
        Some(Self { ctx, painter: paint::Painter::new(device)?, json: None, state: ui::State::default(), started: Instant::now() })
    }

    /// Draws the overlay `layer` asks for into `target`, its drawable's texture, after the
    /// picture; nothing when it asks for nothing.
    pub(super) fn draw(
        &mut self,
        commands: &ProtocolObject<dyn MTLCommandBuffer>,
        target: &ProtocolObject<dyn MTLTexture>,
        layer: &CAMetalLayer,
        hdr: bool,
    ) {
        self.follow(layer);
        if self.state == ui::State::default() {
            return;
        }
        let bounds = layer.bounds().size;
        let shown = layer.contentsRect();
        let (width, height) = (target.width() as f32, target.height() as f32);
        if bounds.width <= 0.0 || bounds.height <= 0.0 || shown.size.width <= 0.0 {
            return;
        }
        // Drawable pixels a point, and where the view's top left is in the drawable.
        let scale = (shown.size.width as f32 * width) / bounds.width as f32;
        let origin = [shown.origin.x as f32 * width, shown.origin.y as f32 * height];
        let size = egui::vec2(bounds.width as f32, bounds.height as f32);
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            time: Some(self.started.elapsed().as_secs_f64()),
            ..Default::default()
        };
        input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(scale);
        let state = &self.state;
        let mut output = self.ctx.run_ui(input, |ui| ui::draw(ui.painter(), size, state));
        let primitives = self.ctx.tessellate(std::mem::take(&mut output.shapes), output.pixels_per_point);
        let place = paint::Place::new(origin, scale, [width, height], hdr);
        self.painter.paint(commands, target, place, &primitives, &output.textures_delta);
        // Applied above; egui checks that nothing was dropped unseen.
        output.textures_delta.clear();
    }

    /// Reads the layer's `rpOverlay` when it changed; JSON it cannot read shows nothing.
    fn follow(&mut self, layer: &CAMetalLayer) {
        // SAFETY: KVC on a CALayer returns nil or the object the app set.
        let value: Option<Retained<AnyObject>> = unsafe { msg_send![layer, valueForKey: ns_string!("rpOverlay")] };
        let json = value.and_then(|v| v.downcast::<NSString>().ok());
        if json.as_ref().map(Retained::as_ptr) == self.json.as_ref().map(Retained::as_ptr) {
            return;
        }
        self.state = json.as_ref().and_then(|j| serde_json::from_str(&j.to_string()).ok()).unwrap_or_default();
        self.json = json;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_metal::{
        MTLCommandQueue, MTLCreateSystemDefaultDevice, MTLOrigin, MTLPixelFormat, MTLRegion, MTLSize,
        MTLStorageMode, MTLTextureDescriptor, MTLTextureUsage,
    };
    use std::ptr::NonNull;

    /// The BGRA pixel at (x, y) of a frame `json` was drawn over, a 500 × 300 point layer on
    /// a 1000 × 600 drawable filled grey first.
    fn drawn(json: &str, at: &[(usize, usize)]) -> Vec<[u8; 4]> {
        let device = MTLCreateSystemDefaultDevice().expect("a Metal device");
        let layer = CAMetalLayer::new();
        layer.setBounds(CGRect::new(CGPoint::ZERO, CGSize::new(500.0, 300.0)));
        // SAFETY: KVC on a CALayer accepts any key.
        let _: () = unsafe { msg_send![&layer, setValue: &*NSString::from_str(json), forKey: ns_string!("rpOverlay")] };
        let (w, h) = (1000, 600);
        // SAFETY: a 2D descriptor with a non-zero size.
        let descriptor = unsafe {
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(MTLPixelFormat::BGRA8Unorm, w, h, false)
        };
        descriptor.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
        descriptor.setStorageMode(MTLStorageMode::Shared);
        let target = device.newTextureWithDescriptor(&descriptor).expect("a texture");
        let region = MTLRegion { origin: MTLOrigin { x: 0, y: 0, z: 0 }, size: MTLSize { width: w, height: h, depth: 1 } };
        let grey = vec![128u8; w * h * 4];
        // SAFETY: `grey` holds the whole region.
        unsafe { target.replaceRegion_mipmapLevel_withBytes_bytesPerRow(region, 0, NonNull::from(&grey[0]).cast(), w * 4) };
        let queue = device.newCommandQueue().expect("a queue");
        let commands = queue.commandBuffer().expect("a command buffer");
        let mut overlay = Overlay::new(device).expect("the overlay's shader compiles");
        overlay.draw(&commands, &target, &layer, false);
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
        let [inside, outside] = drawn(json, &[(760, 140), (100, 500)])[..] else { unreachable!() };
        assert!(inside[0] < 70, "the panel darkens the picture: {inside:?}");
        assert_eq!(outside, [128, 128, 128, 128], "elsewhere the picture is left alone");
    }

    #[test]
    fn nothing_asked_draws_nothing() {
        assert_eq!(drawn("{}", &[(760, 140)]), vec![[128, 128, 128, 128]]);
        assert_eq!(drawn("not json", &[(760, 140)]), vec![[128, 128, 128, 128]]);
    }
}
