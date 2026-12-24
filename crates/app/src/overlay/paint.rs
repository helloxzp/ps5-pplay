//! Draws egui's triangles into the frame's own drawable, after the picture: the overlay is part
//! of the one image the layer shows, so nothing sits above the layer and a full screen window
//! keeps going straight to the display (a layer above it, the stream bar, cost 12 ms: 21 against
//! 9 ms commit to glass, measured 2026-12-13).
//!
//! egui hands out premultiplied sRGB colours and textures. Into an SDR drawable they go as they
//! are; into an HDR one (BT.2100 PQ) each is linearised, moved to BT.2020 and encoded at SDR
//! reference white, so the overlay looks as it does on an SDR picture.

use std::collections::HashMap;
use std::ptr::NonNull;

use egui::epaint::textures::TexturesDelta;
use egui::epaint::{ClippedPrimitive, ImageDelta, Primitive, TextureId, Vertex};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::NSString;
use objc2_metal::{
    MTLBlendFactor, MTLClearColor, MTLCommandBuffer, MTLCommandEncoder, MTLDevice, MTLLibrary, MTLLoadAction,
    MTLOrigin, MTLPixelFormat, MTLPrimitiveType, MTLRegion, MTLRenderCommandEncoder,
    MTLRenderPassDescriptor, MTLRenderPipelineDescriptor, MTLRenderPipelineState,
    MTLResourceOptions, MTLScissorRect, MTLSize, MTLStorageMode, MTLStoreAction, MTLTexture,
    MTLTextureDescriptor, MTLTextureUsage,
};

/// Nits an overlay white is drawn at in an HDR picture: BT.2408's reference white.
const HDR_WHITE_NITS: f32 = 203.0;

const SHADER: &str = r#"
#include <metal_stdlib>
using namespace metal;

struct Vtx { packed_float2 pos; packed_float2 uv; uchar4 color; };
struct Place { float2 origin; float2 target; float scale; uint hdr; float white; uint backdrop; };
struct Out { float4 pos [[position]]; float2 uv; float4 color; };

vertex Out ov_vertex(uint id [[vertex_id]], const device Vtx* v [[buffer(0)]],
                     constant Place& p [[buffer(1)]]) {
    Vtx x = v[id];
    float2 px = p.origin + float2(x.pos) * p.scale;
    Out o;
    o.pos = float4(px.x / p.target.x * 2.0 - 1.0, 1.0 - px.y / p.target.y * 2.0, 0.0, 1.0);
    // The backdrop covers the drawable: read where the pixel is.
    o.uv = p.backdrop != 0 ? px / p.target : float2(x.uv);
    o.color = float4(x.color) / 255.0;
    return o;
}

struct Full { float4 pos [[position]]; float2 uv; };

vertex Full ov_full(uint id [[vertex_id]]) {
    float2 uv = float2((id << 1) & 2, id & 2);
    Full o;
    o.pos = float4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    o.uv = uv;
    return o;
}

// One direction of a Gaussian, sigma 4 texels.
fragment float4 ov_blur(Full i [[stage_in]], texture2d<float> t [[texture(0)]],
                        constant float2& step [[buffer(0)]]) {
    constexpr sampler s(filter::linear, address::clamp_to_edge);
    float4 sum = 0.0;
    float total = 0.0;
    for (int k = -8; k <= 8; k++) {
        float w = exp(-float(k * k) / 32.0);
        sum += w * t.sample(s, i.uv + step * float(k));
        total += w;
    }
    return sum / total;
}

// A group's picture, as solid as it is to be.
fragment float4 ov_group(Full i [[stage_in]], texture2d<float> t [[texture(0)]],
                         constant float& alpha [[buffer(0)]]) {
    return t.read(uint2(i.pos.xy)) * alpha;
}

static float3 linear_from_srgb(float3 c) {
    return select(pow((c + 0.055) / 1.055, 2.4), c / 12.92, c <= 0.04045);
}

static float3 pq_from_linear(float3 nits) {
    float3 y = pow(clamp(nits / 10000.0, 0.0, 1.0), 0.1593017578125);
    return pow((0.8359375 + 18.8515625 * y) / (1.0 + 18.6875 * y), 78.84375);
}

fragment float4 ov_fragment(Out i [[stage_in]], texture2d<float> t [[texture(0)]],
                            constant Place& p [[buffer(0)]]) {
    constexpr sampler s(filter::linear, address::clamp_to_edge);
    float4 c = i.color * t.sample(s, i.uv);
    // The backdrop is the picture, already in the drawable's encoding.
    if (p.hdr == 0 || p.backdrop != 0 || c.a <= 0.0) { return c; }
    // BT.709 to BT.2020 primaries (ITU-R BT.2087).
    const float3x3 to2020 = float3x3(float3(0.6274, 0.0691, 0.0164),
                                     float3(0.3293, 0.9195, 0.0880),
                                     float3(0.0433, 0.0114, 0.8956));
    float3 rgb = to2020 * linear_from_srgb(c.rgb / c.a);
    return float4(pq_from_linear(rgb * p.white) * c.a, c.a);
}
"#;

/// Everything painted after this shape, up to the next one, as one picture `alpha` solid: a card
/// fades as a whole, where egui's own opacity fades each shape of it, and the shadow and the
/// fills under the words show through them.
pub(crate) fn group(alpha: f32) -> egui::Shape {
    let callback = std::sync::Arc::new(Group(alpha));
    egui::Shape::Callback(egui::PaintCallback { rect: egui::Rect::EVERYTHING, callback })
}

struct Group(f32);

/// `p` begins a group: how solid it is.
fn group_alpha(p: &ClippedPrimitive) -> Option<f32> {
    let Primitive::Callback(c) = &p.primitive else { return None };
    c.callback.downcast_ref::<Group>().map(|g| g.0)
}

/// The texture standing for the picture behind the overlay, blurred: glass is drawn with it.
pub(super) const BACKDROP: TextureId = TextureId::User(1);
/// Blur passes, each across and then down.
const BLUR_PASSES: usize = 2;

/// Where the overlay's points land in the drawable: `origin` in pixels, `scale` pixels a point.
/// Laid out as the shader's struct, whose `float2`s sit on 8 bytes.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Place {
    origin: [f32; 2],
    target: [f32; 2],
    scale: f32,
    hdr: u32,
    white: f32,
    /// 1 while drawing with the backdrop.
    backdrop: u32,
}

impl Place {
    pub(crate) fn new(origin: [f32; 2], scale: f32, target: [f32; 2], hdr: bool) -> Self {
        Self { origin, target, scale, hdr: u32::from(hdr), white: HDR_WHITE_NITS, backdrop: 0 }
    }

    /// `rect` (points) as a scissor in the drawable's pixels, clipped to it; `None` when empty.
    fn scissor(&self, rect: egui::Rect) -> Option<MTLScissorRect> {
        let px = |v: f32, axis: usize| (self.origin[axis] + v * self.scale).clamp(0.0, self.target[axis]);
        let (x0, y0) = (px(rect.min.x, 0).floor(), px(rect.min.y, 1).floor());
        let (x1, y1) = (px(rect.max.x, 0).ceil(), px(rect.max.y, 1).ceil());
        (x1 > x0 && y1 > y0).then_some(MTLScissorRect {
            x: x0 as usize,
            y: y0 as usize,
            width: (x1 - x0) as usize,
            height: (y1 - y0) as usize,
        })
    }
}

type Texture = Retained<ProtocolObject<dyn MTLTexture>>;
type Pipeline = Retained<ProtocolObject<dyn MTLRenderPipelineState>>;

pub(crate) struct Painter {
    device: Retained<ProtocolObject<dyn MTLDevice>>,
    library: Retained<ProtocolObject<dyn MTLLibrary>>,
    /// One per fragment function and format.
    pipelines: Vec<((&'static str, MTLPixelFormat), Pipeline)>,
    textures: HashMap<TextureId, Texture>,
    pass: Retained<MTLRenderPassDescriptor>,
    /// The blur's two textures, at the backdrop's size and format.
    blur: Option<(Texture, Texture)>,
    blur_pass: Retained<MTLRenderPassDescriptor>,
    /// What a see-through [`group`] is drawn in first, the target's size; none while there is none.
    group: Option<Texture>,
}

impl Painter {
    pub(crate) fn new(device: Retained<ProtocolObject<dyn MTLDevice>>) -> Option<Self> {
        let library = device.newLibraryWithSource_options_error(&NSString::from_str(SHADER), None).ok()?;
        let pass = MTLRenderPassDescriptor::renderPassDescriptor();
        // SAFETY: index 0 is always a valid colour attachment slot.
        let attachment = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
        // Over the picture already drawn.
        attachment.setLoadAction(MTLLoadAction::Load);
        attachment.setStoreAction(MTLStoreAction::Store);
        let blur_pass = MTLRenderPassDescriptor::renderPassDescriptor();
        // SAFETY: as above.
        let attachment = unsafe { blur_pass.colorAttachments().objectAtIndexedSubscript(0) };
        // Every pixel is written.
        attachment.setLoadAction(MTLLoadAction::DontCare);
        attachment.setStoreAction(MTLStoreAction::Store);
        Some(Self { device, library, pipelines: Vec::new(), textures: HashMap::new(), pass, blur: None, blur_pass, group: None })
    }

    /// Applies egui's texture changes, then draws `primitives` into `target` at `place`; glass
    /// with `backdrop` blurred, or not at all without it.
    pub(crate) fn paint(
        &mut self,
        commands: &ProtocolObject<dyn MTLCommandBuffer>,
        target: &ProtocolObject<dyn MTLTexture>,
        place: Place,
        primitives: &[ClippedPrimitive],
        delta: &TexturesDelta,
        backdrop: Option<&ProtocolObject<dyn MTLTexture>>,
    ) {
        for (id, deltas) in &delta.set {
            for d in deltas {
                self.set_texture(*id, d);
            }
        }
        let blurred = backdrop.and_then(|b| self.blurred(commands, b));
        let faded = |p: &ClippedPrimitive| group_alpha(p).is_some_and(|a| a < 1.0);
        if !primitives.iter().any(faded) {
            self.group = None;
        }
        // The first run is what comes before any group.
        let mut rest = primitives;
        while !rest.is_empty() {
            let end = rest.iter().skip(1).position(|p| group_alpha(p).is_some()).map_or(rest.len(), |i| i + 1);
            let (run, after) = rest.split_at(end);
            rest = after;
            match group_alpha(&run[0]) {
                Some(alpha) if alpha < 1.0 => self.draw_group(commands, target, place, run, alpha),
                _ => self.draw(commands, target, place, run, blurred.clone()),
            }
        }
        for id in &delta.free {
            self.textures.remove(id);
        }
    }

    /// Draws `primitives` on nothing, then that picture over `target`, `alpha` solid.
    fn draw_group(
        &mut self,
        commands: &ProtocolObject<dyn MTLCommandBuffer>,
        target: &ProtocolObject<dyn MTLTexture>,
        place: Place,
        primitives: &[ClippedPrimitive],
        alpha: f32,
    ) {
        let (width, height, format) = (target.width(), target.height(), target.pixelFormat());
        if !self.group.as_ref().is_some_and(|t| t.width() == width && t.height() == height && t.pixelFormat() == format) {
            // SAFETY: a 2D descriptor with the target's non-zero size.
            let descriptor = unsafe { MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(format, width, height, false) };
            descriptor.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
            descriptor.setStorageMode(MTLStorageMode::Private);
            self.group = self.device.newTextureWithDescriptor(&descriptor);
        }
        let Some(picture) = self.group.clone() else { return };
        let clear = MTLRenderPassDescriptor::renderPassDescriptor();
        // SAFETY: index 0 is always a valid colour attachment slot.
        let attachment = unsafe { clear.colorAttachments().objectAtIndexedSubscript(0) };
        attachment.setTexture(Some(&picture));
        attachment.setLoadAction(MTLLoadAction::Clear);
        attachment.setClearColor(MTLClearColor { red: 0.0, green: 0.0, blue: 0.0, alpha: 0.0 });
        attachment.setStoreAction(MTLStoreAction::Store);
        let Some(encoder) = commands.renderCommandEncoderWithDescriptor(&clear) else { return };
        encoder.endEncoding();
        self.draw(commands, &picture, place, primitives, None);

        let Some(pipeline) = self.pipeline("ov_full", "ov_group", format, true) else { return };
        // SAFETY: index 0 is always a valid colour attachment slot.
        unsafe { self.pass.colorAttachments().objectAtIndexedSubscript(0) }.setTexture(Some(target));
        let encoder = commands.renderCommandEncoderWithDescriptor(&self.pass);
        // SAFETY: as above; the reused descriptor must not keep the drawable alive.
        unsafe { self.pass.colorAttachments().objectAtIndexedSubscript(0) }.setTexture(None);
        let Some(encoder) = encoder else { return };
        encoder.setRenderPipelineState(&pipeline);
        // SAFETY: `ov_group` takes a texture at 0 and a float at buffer 0; three vertices make the
        // full-screen triangle `ov_full` spells out.
        unsafe {
            encoder.setFragmentTexture_atIndex(Some(&picture), 0);
            encoder.setFragmentBytes_length_atIndex(NonNull::from(&alpha.max(0.0)).cast(), 4, 0);
            encoder.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3);
        }
        encoder.endEncoding();
    }

    /// `source` blurred, in a texture of the painter's.
    fn blurred(&mut self, commands: &ProtocolObject<dyn MTLCommandBuffer>, source: &ProtocolObject<dyn MTLTexture>) -> Option<Texture> {
        let (width, height, format) = (source.width(), source.height(), source.pixelFormat());
        if !self.blur.as_ref().is_some_and(|(a, _)| a.width() == width && a.height() == height && a.pixelFormat() == format) {
            // SAFETY: a 2D descriptor with the source's non-zero size.
            let descriptor = unsafe { MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(format, width, height, false) };
            descriptor.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
            descriptor.setStorageMode(MTLStorageMode::Private);
            self.blur = Some((self.device.newTextureWithDescriptor(&descriptor)?, self.device.newTextureWithDescriptor(&descriptor)?));
        }
        let (across, down) = self.blur.clone()?;
        let pipeline = self.pipeline("ov_full", "ov_blur", format, false)?;
        let mut from: &ProtocolObject<dyn MTLTexture> = source;
        for _ in 0..BLUR_PASSES {
            for (to, step) in [(&across, [1.0 / width as f32, 0.0]), (&down, [0.0, 1.0 / height as f32])] {
                // SAFETY: index 0 is always a valid colour attachment slot.
                unsafe { self.blur_pass.colorAttachments().objectAtIndexedSubscript(0) }.setTexture(Some(to));
                let encoder = commands.renderCommandEncoderWithDescriptor(&self.blur_pass)?;
                encoder.setRenderPipelineState(&pipeline);
                // SAFETY: `ov_blur` takes a texture at 0 and a float2 at buffer 0; three
                // vertices make the full-screen triangle `ov_full` spells out.
                unsafe {
                    encoder.setFragmentTexture_atIndex(Some(from), 0);
                    encoder.setFragmentBytes_length_atIndex(NonNull::from(&step).cast(), 8, 0);
                    encoder.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3);
                }
                encoder.endEncoding();
                from = to;
            }
        }
        // SAFETY: as above; the descriptor must not keep the texture alive.
        unsafe { self.blur_pass.colorAttachments().objectAtIndexedSubscript(0) }.setTexture(None);
        Some(down)
    }

    fn draw(
        &mut self,
        commands: &ProtocolObject<dyn MTLCommandBuffer>,
        target: &ProtocolObject<dyn MTLTexture>,
        place: Place,
        primitives: &[ClippedPrimitive],
        backdrop: Option<Texture>,
    ) {
        // Every mesh's triangles, indices spelled out: a few thousand vertices a frame at most.
        let mut vertices: Vec<Vertex> = Vec::new();
        let mut draws = Vec::new();
        for p in primitives {
            let Primitive::Mesh(mesh) = &p.primitive else { continue };
            let is_backdrop = mesh.texture_id == BACKDROP;
            let texture = if is_backdrop { backdrop.as_ref() } else { self.textures.get(&mesh.texture_id) };
            let (Some(scissor), Some(texture)) = (place.scissor(p.clip_rect), texture) else {
                continue;
            };
            let start = vertices.len();
            vertices.extend(mesh.indices.iter().filter_map(|&i| mesh.vertices.get(i as usize).copied()));
            let place = Place { backdrop: u32::from(is_backdrop), ..place };
            draws.push((scissor, texture.clone(), place, start, vertices.len() - start));
        }
        if vertices.is_empty() {
            return;
        }
        let Some(pipeline) = self.pipeline("ov_vertex", "ov_fragment", target.pixelFormat(), true) else { return };
        // SAFETY: `vertices` is plain data of the given length, copied by Metal.
        let Some(buffer) = (unsafe {
            self.device.newBufferWithBytes_length_options(
                NonNull::from(&vertices[0]).cast(),
                std::mem::size_of_val(vertices.as_slice()),
                MTLResourceOptions::StorageModeShared,
            )
        }) else {
            return;
        };
        // SAFETY: index 0 is always a valid colour attachment slot.
        unsafe { self.pass.colorAttachments().objectAtIndexedSubscript(0) }.setTexture(Some(target));
        let encoder = commands.renderCommandEncoderWithDescriptor(&self.pass);
        // SAFETY: as above; the reused descriptor must not keep the drawable alive.
        unsafe { self.pass.colorAttachments().objectAtIndexedSubscript(0) }.setTexture(None);
        let Some(encoder) = encoder else { return };
        encoder.setRenderPipelineState(&pipeline);
        let place_len = std::mem::size_of::<Place>();
        // SAFETY: buffer 0 holds `Vtx`s laid out as `Vertex` (two float2 and four bytes, packed);
        // `Place` matches the shader's struct; texture slot 0 exists in the fragment function.
        unsafe {
            encoder.setVertexBuffer_offset_atIndex(Some(&buffer), 0, 0);
            for (scissor, texture, place, start, count) in draws {
                let place_ptr = NonNull::from(&place).cast();
                encoder.setVertexBytes_length_atIndex(place_ptr, place_len, 1);
                encoder.setFragmentBytes_length_atIndex(place_ptr, place_len, 0);
                encoder.setScissorRect(scissor);
                encoder.setFragmentTexture_atIndex(Some(&texture), 0);
                encoder.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, start, count);
            }
        }
        encoder.endEncoding();
    }

    /// A pipeline of `vertex` and `fragment` into `format`, drawing premultiplied colour over
    /// what is there when `blend`.
    fn pipeline(&mut self, vertex: &'static str, fragment: &'static str, format: MTLPixelFormat, blend: bool) -> Option<Pipeline> {
        if let Some((_, p)) = self.pipelines.iter().find(|(k, _)| *k == (fragment, format)) {
            return Some(p.clone());
        }
        let function = |name: &str| self.library.newFunctionWithName(&NSString::from_str(name));
        let descriptor = MTLRenderPipelineDescriptor::new();
        descriptor.setVertexFunction(function(vertex).as_deref());
        descriptor.setFragmentFunction(function(fragment).as_deref());
        // SAFETY: index 0 is always a valid colour attachment slot.
        let attachment = unsafe { descriptor.colorAttachments().objectAtIndexedSubscript(0) };
        attachment.setPixelFormat(format);
        if blend {
            attachment.setBlendingEnabled(true);
            attachment.setSourceRGBBlendFactor(MTLBlendFactor::One);
            attachment.setSourceAlphaBlendFactor(MTLBlendFactor::One);
            attachment.setDestinationRGBBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
            attachment.setDestinationAlphaBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
        }
        let pipeline = self.device.newRenderPipelineStateWithDescriptor_error(&descriptor).ok()?;
        self.pipelines.push(((fragment, format), pipeline.clone()));
        Some(pipeline)
    }

    /// Creates or patches texture `id` from one of egui's deltas.
    fn set_texture(&mut self, id: TextureId, delta: &ImageDelta) {
        let egui::ImageData::Color(image) = &delta.image;
        let [width, height] = image.resolution();
        if width == 0 || height == 0 {
            return;
        }
        let origin = match delta.pos {
            Some([x, y]) => [x, y],
            None => {
                // SAFETY: a 2D descriptor with a non-zero size.
                let descriptor = unsafe {
                    MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                        MTLPixelFormat::RGBA8Unorm,
                        width,
                        height,
                        false,
                    )
                };
                descriptor.setUsage(MTLTextureUsage::ShaderRead);
                let Some(texture) = self.device.newTextureWithDescriptor(&descriptor) else { return };
                self.textures.insert(id, texture);
                [0, 0]
            }
        };
        let Some(texture) = self.textures.get(&id) else { return };
        let region = MTLRegion {
            origin: MTLOrigin { x: origin[0], y: origin[1], z: 0 },
            size: MTLSize { width, height, depth: 1 },
        };
        // SAFETY: `pixels` holds `height` rows of `width` RGBA texels, the region's size, inside
        // the texture egui sized for it.
        unsafe {
            texture.replaceRegion_mipmapLevel_withBytes_bytesPerRow(
                region,
                0,
                NonNull::from(&image.pixels()[0]).cast(),
                width * 4,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_vertex_layout_is_the_shaders() {
        // packed_float2 pos, packed_float2 uv, uchar4 color.
        assert_eq!(std::mem::size_of::<Vertex>(), 20);
        let v = Vertex { pos: egui::pos2(1.0, 2.0), uv: egui::pos2(3.0, 4.0), color: egui::Color32::from_rgba_premultiplied(5, 6, 7, 8) };
        // SAFETY: reading the bytes of a plain 20-byte struct.
        let bytes: [u8; 20] = unsafe { std::mem::transmute(v) };
        assert_eq!(&bytes[16..], &[5, 6, 7, 8]);
        assert_eq!(f32::from_ne_bytes(bytes[8..12].try_into().unwrap()), 3.0);
    }

    #[test]
    fn a_scissor_is_in_drawable_pixels_and_clipped_to_it() {
        let place = Place::new([100.0, 0.0], 2.0, [1000.0, 500.0], false);
        let s = place.scissor(egui::Rect::from_min_max(egui::pos2(-100.0, 10.0), egui::pos2(50.5, 400.0))).unwrap();
        assert_eq!((s.x, s.y, s.width, s.height), (0, 20, 201, 480));
        assert!(place.scissor(egui::Rect::from_min_max(egui::pos2(600.0, 0.0), egui::pos2(700.0, 10.0))).is_none());
    }
}
