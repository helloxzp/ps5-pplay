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
    MTLBlendFactor, MTLCommandBuffer, MTLCommandEncoder, MTLDevice, MTLLibrary, MTLLoadAction,
    MTLOrigin, MTLPixelFormat, MTLPrimitiveType, MTLRegion, MTLRenderCommandEncoder,
    MTLRenderPassDescriptor, MTLRenderPipelineDescriptor, MTLRenderPipelineState,
    MTLResourceOptions, MTLScissorRect, MTLSize, MTLStoreAction, MTLTexture, MTLTextureDescriptor,
    MTLTextureUsage,
};

/// Nits an overlay white is drawn at in an HDR picture: BT.2408's reference white.
const HDR_WHITE_NITS: f32 = 203.0;

const SHADER: &str = r#"
#include <metal_stdlib>
using namespace metal;

struct Vtx { packed_float2 pos; packed_float2 uv; uchar4 color; };
struct Place { float2 origin; float2 target; float scale; uint hdr; float white; float pad; };
struct Out { float4 pos [[position]]; float2 uv; float4 color; };

vertex Out ov_vertex(uint id [[vertex_id]], const device Vtx* v [[buffer(0)]],
                     constant Place& p [[buffer(1)]]) {
    Vtx x = v[id];
    float2 px = p.origin + float2(x.pos) * p.scale;
    Out o;
    o.pos = float4(px.x / p.target.x * 2.0 - 1.0, 1.0 - px.y / p.target.y * 2.0, 0.0, 1.0);
    o.uv = float2(x.uv);
    o.color = float4(x.color) / 255.0;
    return o;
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
    if (p.hdr == 0 || c.a <= 0.0) { return c; }
    // BT.709 to BT.2020 primaries (ITU-R BT.2087).
    const float3x3 to2020 = float3x3(float3(0.6274, 0.0691, 0.0164),
                                     float3(0.3293, 0.9195, 0.0880),
                                     float3(0.0433, 0.0114, 0.8956));
    float3 rgb = to2020 * linear_from_srgb(c.rgb / c.a);
    return float4(pq_from_linear(rgb * p.white) * c.a, c.a);
}
"#;

/// Where the overlay's points land in the drawable: `origin` in pixels, `scale` pixels a point.
/// Laid out as the shader's struct, whose `float2`s sit on 8 bytes.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Place {
    origin: [f32; 2],
    target: [f32; 2],
    scale: f32,
    hdr: u32,
    white: f32,
    pad: f32,
}

impl Place {
    pub(super) fn new(origin: [f32; 2], scale: f32, target: [f32; 2], hdr: bool) -> Self {
        Self { origin, target, scale, hdr: u32::from(hdr), white: HDR_WHITE_NITS, pad: 0.0 }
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

pub(super) struct Painter {
    device: Retained<ProtocolObject<dyn MTLDevice>>,
    library: Retained<ProtocolObject<dyn MTLLibrary>>,
    /// One per drawable format.
    pipelines: Vec<(MTLPixelFormat, Pipeline)>,
    textures: HashMap<TextureId, Texture>,
    pass: Retained<MTLRenderPassDescriptor>,
}

impl Painter {
    pub(super) fn new(device: Retained<ProtocolObject<dyn MTLDevice>>) -> Option<Self> {
        let library = device.newLibraryWithSource_options_error(&NSString::from_str(SHADER), None).ok()?;
        let pass = MTLRenderPassDescriptor::renderPassDescriptor();
        // SAFETY: index 0 is always a valid colour attachment slot.
        let attachment = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
        // Over the picture already drawn.
        attachment.setLoadAction(MTLLoadAction::Load);
        attachment.setStoreAction(MTLStoreAction::Store);
        Some(Self { device, library, pipelines: Vec::new(), textures: HashMap::new(), pass })
    }

    /// Applies egui's texture changes, then draws `primitives` into `target` at `place`.
    pub(super) fn paint(
        &mut self,
        commands: &ProtocolObject<dyn MTLCommandBuffer>,
        target: &ProtocolObject<dyn MTLTexture>,
        place: Place,
        primitives: &[ClippedPrimitive],
        delta: &TexturesDelta,
    ) {
        for (id, deltas) in &delta.set {
            for d in deltas {
                self.set_texture(*id, d);
            }
        }
        self.draw(commands, target, place, primitives);
        for id in &delta.free {
            self.textures.remove(id);
        }
    }

    fn draw(
        &mut self,
        commands: &ProtocolObject<dyn MTLCommandBuffer>,
        target: &ProtocolObject<dyn MTLTexture>,
        place: Place,
        primitives: &[ClippedPrimitive],
    ) {
        // Every mesh's triangles, indices spelled out: a few thousand vertices a frame at most.
        let mut vertices: Vec<Vertex> = Vec::new();
        let mut draws = Vec::new();
        for p in primitives {
            let Primitive::Mesh(mesh) = &p.primitive else { continue };
            let (Some(scissor), Some(texture)) = (place.scissor(p.clip_rect), self.textures.get(&mesh.texture_id)) else {
                continue;
            };
            let start = vertices.len();
            vertices.extend(mesh.indices.iter().filter_map(|&i| mesh.vertices.get(i as usize).copied()));
            draws.push((scissor, texture.clone(), start, vertices.len() - start));
        }
        if vertices.is_empty() {
            return;
        }
        let Some(pipeline) = self.pipeline(target.pixelFormat()) else { return };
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
        let place_ptr = NonNull::from(&place).cast();
        let place_len = std::mem::size_of::<Place>();
        // SAFETY: buffer 0 holds `Vtx`s laid out as `Vertex` (two float2 and four bytes, packed);
        // `Place` matches the shader's struct; texture slot 0 exists in the fragment function.
        unsafe {
            encoder.setVertexBuffer_offset_atIndex(Some(&buffer), 0, 0);
            encoder.setVertexBytes_length_atIndex(place_ptr, place_len, 1);
            encoder.setFragmentBytes_length_atIndex(place_ptr, place_len, 0);
            for (scissor, texture, start, count) in draws {
                encoder.setScissorRect(scissor);
                encoder.setFragmentTexture_atIndex(Some(&texture), 0);
                encoder.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, start, count);
            }
        }
        encoder.endEncoding();
    }

    /// A pipeline drawing premultiplied colour over `format`.
    fn pipeline(&mut self, format: MTLPixelFormat) -> Option<Pipeline> {
        if let Some((_, p)) = self.pipelines.iter().find(|(f, _)| *f == format) {
            return Some(p.clone());
        }
        let function = |name: &str| self.library.newFunctionWithName(&NSString::from_str(name));
        let descriptor = MTLRenderPipelineDescriptor::new();
        descriptor.setVertexFunction(function("ov_vertex").as_deref());
        descriptor.setFragmentFunction(function("ov_fragment").as_deref());
        // SAFETY: index 0 is always a valid colour attachment slot.
        let attachment = unsafe { descriptor.colorAttachments().objectAtIndexedSubscript(0) };
        attachment.setPixelFormat(format);
        attachment.setBlendingEnabled(true);
        attachment.setSourceRGBBlendFactor(MTLBlendFactor::One);
        attachment.setSourceAlphaBlendFactor(MTLBlendFactor::One);
        attachment.setDestinationRGBBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
        attachment.setDestinationAlphaBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
        let pipeline = self.device.newRenderPipelineStateWithDescriptor_error(&descriptor).ok()?;
        self.pipelines.push((format, pipeline.clone()));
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
