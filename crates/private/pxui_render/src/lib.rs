//! Backdrop saturation defaults to 1. Apply finite, nonnegative saturation once after vertical blur
//! unpremultiplies RGB, before tint/opacity. Keep Metal/GLSL and checked-in validated SPIR-V
//! synchronized, including fractional thin-bar coverage at 1x/2x.
//!
//! Prepare the blur scratch targets at startup/resize before recording commands. Both downsample
//! factors share half-window capacity; limit viewport/scissor to occupied pixels and clamp the
//! second pass to texel centers. Composite the returned texture together with its occupied UVs.
//! Retire replacements through the flight window. Retained targets keep immutable attachments;
//! restart passes only on the same command wrapper. Drop closed cached passes before texture
//! retirement even if ended metadata clones survive. Boundary texture-handle storage retains peak
//! layer capacity but clears handles after each layer.
//!
//! pxui_render: the PXUI painter. One instanced pipeline draws a whole UI layer: a unit quad drawn
//! N times, one 64-byte [`Instance`] each, into a render pass the caller opened. Nothing is
//! tessellated on the CPU; the fragment shader evaluates distance fields and samples two atlases.
//!
//! ```text
//! let mut painter = Painter::new(&device, ColorFormat::Rgba8Unorm, DepthFormat::NoDepth, 1, (1024, 2048), (1024, 1024))?;
//! text.drain_uploads(&mut |kind, x, y, w, h, bytes, stride| painter.upload(map(kind), x, y, w, h, bytes, stride).expect("atlas"));
//! painter.begin_frame();                                  // once per frame, before its first draw
//! painter.set_view(1, View { offset: [0.0, -scroll], ..View::IDENTITY })?;
//! /* open the pass (or reuse the scene pass) */
//! painter.draw(&encoder, [w_px, h_px], scale, &instances, &[])?;   // one draw call when no breaks
//! // a cached layer: only the instances that changed since its last frame are written
//! painter.draw_retained(&encoder, [w_px, h_px], scale, layer, &instances, &dirty_ranges, &[])?;
//! // backdrop blur: end the pass that drew the backdrop, blur, then draw the result as an image
//! painter.prepare_blur([w_px, h_px])?; // at startup/resize, before recording a frame
//! let blurred = painter.blur(&queue, &backdrop, [x0, y0, x1, y1], sigma_px)?;
//! painter.draw(&encoder, .., &[Instance::image(rect, blurred.uv, tint)], &[Break { at_instance: 0, texture: Some(blurred.texture.clone()) }])?;
//! ```
//!
//! # Conventions (same as the Lisp `ui` shader this replaces)
//! - Coordinates are logical points, origin top-left, y down. `draw` takes the target size in pixels
//!   and the points-to-pixels `scale`; the pass viewport must cover the target. No pixel snapping
//!   happens here: an edge on a whole pixel is exactly hard, anything else is anti-aliased.
//! - Colours are `[r, g, b, a]` bytes, straight (non-premultiplied) alpha, no sRGB conversion. The
//!   shader outputs straight alpha blended with `Blend::Alpha` (src·a + dst·(1−a)). Today's packed
//!   `0xRRGGBBAA` words convert with `u32::to_be_bytes`.
//! - Borders are inside the rect (CSS `box-sizing: border-box`) and composite over the fill. Today's
//!   kit strokes centre a border of width w on the edge: emit the rect grown by w/2 (radius + w/2).
//! - Mask glyphs: colour with alpha × R8 coverage. Images: colour (tint) × RGBA texel, straight alpha.
//!   uv are normalised (0..1) for both atlases. Sampling is nearest/clamp; an image with
//!   [`flags::image::SMOOTH`] samples linear/clamp (a scaled picture: no texel ties between GPUs, no blocks).
//!   At 1:1 on whole pixels a sample lands on a texel centre, where linear returns the texel.
//!
//! # Instance layout (64 bytes, little-endian; f16 = IEEE half bits, see [`f16`])
//! | bytes | field         | Rect (0)                  | Mask (1) / Image (2) | Shadow (3)                   | Line (4)              | Arc (5)                   | Curve (6)          |
//! |-------|---------------|---------------------------|----------------------|------------------------------|-----------------------|---------------------------|--------------------|
//! | 0–15  | `rect` f32×4  | x0 y0 x1 y1               | x0 y0 x1 y1          | caster x0 y0 x1 y1           | ax ay bx by           | cx cy radius –            | ax ay bx by (ends) |
//! | 16–23 | `clip` i16×4  | clip x0 y0 x1 y1, whole points in view space; [`NO_CLIP`] = none                                                                           |||||||
//! | 24–27 | `color` rgba8 | fill (gradient stop 0)    | colour / tint        | shadow colour                | stroke                | stroke                    | stroke             |
//! | 28–31 | `color2` rgba8| border colour             | –                    | –                            | –                     | –                         | –                  |
//! | 32–39 | `aux` u32×2   | [0] gradient stop 1 rgba8, [1] ramp row + 1 (0 = none) | uv u0v0, u1v1 unorm16×2 each | –                    | dash on, off, phase f16 | dash on, off, phase f16 | –                  |
//! | 40–47 | `radii` f16×4 | corners tl tr br bl       | image corners        | caster corners               | –                     | –                         | –                  |
//! | 48–49 | `width` f16   | border width              | –                    | –                            | stroke width          | stroke width              | stroke width       |
//! | 50    | `kind` u8     | see [`kind`]                                                                                                                              |||||||
//! | 51    | `flags` u8    | bits 0–1 gradient (1 linear, 2 radial, 3 conic); bits 4–7 border sides [`flags::rect::TOP`]… | image: [`flags::image::SMOOTH`] | [`flags::shadow::INNER`]           | [`flags::stroke::ROUND`] caps | [`flags::stroke::ROUND`] caps     | (always round)     |
//! | 52–53 | `view` u16    | index into the view table; 0 = identity                                                                                                   |||||||
//! | 54–55 | `clip_radius` f16 | corner radius of `clip`                                                                                                               |||||||
//! | 56–63 | `extra`       | gradient geometry f16×4   | –                    | offset x y, sigma, spread f16 | –                    | start, sweep f32 (radians, + = clockwise) | control x y f32 |
//!
//! Triangle (kind 9) stores A/B in `rect` and C as f32 bits in `extra`; it has no stroke.
//! Gradient geometry is in rect-normalised units (0..1 across the rect): linear = from xy, to xy;
//! radial = centre xy, radius xy; conic = centre xy, start angle in turns (0 = +x, clockwise).
//! Stops interpolate premultiplied. Gradients with more than two stops sample a ramp: a 256×1 row of the
//! colour atlas at x = 0 (the caller fills it with [`ramp`] and [`Painter::upload`], then names it with
//! `Instance::ramp(row)`; the atlas must be ≥ 256 wide). `t` picks texel `round(t·255)`; the inline stops are ignored.
//! Shadow sigma is the gaussian deviation (CSS blur radius / 2);
//! an outer shadow is not cut out under its caster (draw the caster on top).
//!
//! # View table
//! Every instance names a [`View`]: an offset added to its rect, clip and control points, an opacity
//! that scales its alpha, a 2D affine (uniform `scale`, 2x2 `transform`, `pivot`) applied after the
//! offset, and a clip in target points (after the transform). Scrolling, fading, scaling or rotating a
//! cached view is one `set_view`; index 0 is the identity and cannot be changed. Shapes stay in view
//! space and the fragment shader measures pixel size from derivatives, so distance-field anti-aliasing
//! is correct at any scale or rotation; quads are padded by one target pixel when a view shrinks.
//! Instance clips live in view space and are transformed with the instances.
//!
//! # Batching
//! A layer is one draw call. [`Break`]s are the only splits: from `at_instance` on, image instances
//! sample the given external texture instead of the colour atlas. Gradient ramps always read the atlas.
//!
//! # Retained layers, blur, and what is left out
//! [`Painter::draw_retained`] keeps a layer's instances in persistent GPU storage and writes only the
//! dirty ranges (its doc states the frames-in-flight rule); [`Painter::draw_retained_split`] draws consecutive layers from one storage,
//! so a host drawing a frame's layers in order draws a popup over the base in one call. [`Painter::blur`] is the only extra pass: a
//! second small pipeline (`blur.*` shaders) runs a downsampling separable gaussian into scratch targets.
//! Pure helpers in `pxui_core::draw` place images (`fit`, `nine_slice`) and emit per-side borders.
//! Not built, opt-in later and only if measured: group opacity (render a view to a texture and composite
//! it once), texture-cached views and content filters on them, dashed curves.

use ogpu_core::backend::{self, Buffer, ColorAttachment, Commands, Device, Pipeline, Queue, RenderEncoder, RenderTarget, Sampler, ShaderStage, Texture};
use ogpu_core::binding::{self, Kind as LayoutKind, LayoutEntry, Stage as LayoutStage};
use ogpu_core::error::{self, Error, ErrorKind};
use ogpu_core::pipeline::{Blend, ColorFormat, DepthFormat, RenderDescriptor};
use ogpu_core::render_pass::{Cull, Load, Primitive, Store};
use ogpu_core::shader::{self, BindingKind, EntryPoint, Stage};
use ogpu_core::types::{AddressMode, BufferDescriptor, BufferUsage, Extent, MipFilter, Origin, SamplerDescriptor, SamplerFilter, TextureDescriptor, TextureFormat, TextureUsage};

const MSL: &str = include_str!("../shaders/ui.metal");
// Regenerated by shaders/build.sh from ui.vert / ui.frag.
const VERT_SPV: &[u8] = include_bytes!("../shaders/ui.vert.spv");
const FRAG_SPV: &[u8] = include_bytes!("../shaders/ui.frag.spv");
const BLEND_LAYER_SHADERS: (&str, &[u8], &[u8]) = (MSL, VERT_SPV, FRAG_SPV);
const BLUR_MSL: &str = include_str!("../shaders/blur.metal");
const BLUR_VERT_SPV: &[u8] = include_bytes!("../shaders/blur.vert.spv");
const BLUR_FRAG_SPV: &[u8] = include_bytes!("../shaders/blur.frag.spv");

pub use pxui_core::draw::{f16, flags, kind, Instance, NO_CLIP};
pub use pxui_types::{View, MAX_LAYERS};
/// View indices fit the instance's 16-bit `view`; the table grows to the highest index set.
pub const MAX_VIEWS: usize = 65536;
/// Bytes of one view record in the globals buffer: four float4s (see the vertex shader).
const VIEW_BYTES: usize = 64;

/// Texels in a gradient ramp row.
pub const RAMP_TEXELS: usize = 256;

/// Rasterise gradient `stops` (`(position 0..=1, straight rgba)`, ascending) into `row`: texel `i` holds
/// the colour at `t = i / 255`, interpolated premultiplied like the inline two-stop gradient, clamped
/// outside the first and last stop. Upload it with `painter.upload(AtlasKind::Color, 0, y, 256, 1, row, 1024)`.
pub fn ramp(stops: &[(f32, [u8; 4])], row: &mut [u8; RAMP_TEXELS * 4]) {
    let premul = |c: [u8; 4]| { let a = c[3] as f32 / 255.0; [c[0] as f32 * a, c[1] as f32 * a, c[2] as f32 * a, c[3] as f32] };
    for (i, texel) in row.chunks_exact_mut(4).enumerate() {
        let t = i as f32 / 255.0;
        let next = stops.iter().position(|s| s.0 >= t).unwrap_or(stops.len());
        let c = match (next.checked_sub(1).map(|k| stops[k]), stops.get(next)) {
            (None, Some(s)) => premul(s.1),
            (Some(s), None) => premul(s.1),
            (Some(a), Some(b)) => {
                let f = if b.0 > a.0 { (t - a.0) / (b.0 - a.0) } else { 1.0 };
                let (p, q) = (premul(a.1), premul(b.1));
                std::array::from_fn(|k| p[k] + (q[k] - p[k]) * f)
            }
            (None, None) => [0.0; 4],
        };
        let un = if c[3] > 0.0 { 255.0 / c[3] } else { 0.0 };
        texel.copy_from_slice(&[(c[0] * un).round() as u8, (c[1] * un).round() as u8, (c[2] * un).round() as u8, c[3].round() as u8]);
    }
}

/// From `at_instance` on, [`kind::IMAGE`] instances sample `texture` (`None`: the colour atlas).
/// Texture handles clone without allocating, so callers can retain boundary storage between draws.
#[derive(Clone)]
pub struct Break { pub at_instance: u32, pub texture: Option<Texture> }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtlasKind { Mask, Color, Mask2, Color2 }

/// Frames whose ring regions stay untouched: at most `FRAMES - 1` frames may be in flight on the GPU.
pub const FRAMES: usize = 3;
// the text atlas waits as many frames before it rewrites texels a frame drew
const _: () = assert!(pxui_core::text::FRAMES_IN_FLIGHT as usize == FRAMES);
/// Storage-buffer offset alignment that every Vulkan device satisfies.
const ALIGN: usize = 256;
const HEADER_SLOTS: usize = 4;
const MAX_PACKED_INSTANCES: usize = 512;
const MIN_RING_REGION: usize = 64 * 1024;
fn align(n: usize) -> usize { (n + ALIGN - 1) & !(ALIGN - 1) }
fn invalid(operation: &str, message: &str) -> Error { error::make(operation, ErrorKind::InvalidArgument, message) }

pub mod cull;
mod occlude;
mod damage;
#[cfg(test)]
mod ring_tests;
mod compositor;
pub mod cpu;
pub use damage::DamageClip;
use pxui_core::ui_core::Layer;

pub struct Painter {
    device: Device,
    pipeline: Pipeline,
    sampler: Sampler,
    /// linear, for `flags::image::SMOOTH` images (scaled pictures); glyphs and the atlas stay nearest
    smooth: Sampler,
    mask: Texture,
    color: Option<Texture>,
    color_size: (u32, u32),
    empty_color: Texture,
    extra_atlases:[Option<Texture>;2],
    depth: bool,
    ring: Buffer,
    ring_ptr: *mut u8,
    region_size: usize,
    region: usize,
    cursor: usize,
    /// Rings replaced by growth, kept alive until the frames that used them are done.
    retired: Vec<(Buffer, usize)>,
    views: Vec<View>,
    views_len: usize,
    /// This frame's globals in the ring for (target size, scale) and each first-instance offset
    /// 0..4 (`usize::MAX`: not written): retained draws share them, so the view table is written at
    /// most four times a frame whatever the layers and breaks.
    headers: [usize; HEADER_SLOTS],
    header_key: ([u32; 2], u32),
    solid_format: Option<ColorFormat>,
    solid: Option<Pipeline>,
    legacy_clip: bool,
    no_opaque_fast: bool,
    legacy_blur: bool,
    draw_calls: u64,
    cull_ranges: Vec<(u32, u32, u8)>,
    occluders: occlude::Occluders,
    layers: Vec<Option<Retained>>,
    retained_bytes: u64,
    blur: Option<Blur>,
    /// Scratch textures replaced by a resize, kept alive until the frames that used them are done.
    retired_textures: Vec<(Texture, usize)>,
    layer_surfaces: [Option<compositor::Surface>; compositor::LIMIT],
    layer_pipeline: Option<Pipeline>,
}

struct PackedRanges {
    offset: usize,
    instances: usize,
}

/// Maximum number of backdrop results retained by one painter.
// shortcut: further backdrops use shared scratch until a larger cache has a measured memory budget.
pub const BLUR_CACHE_SLOTS: usize = 4;

/// Scratch targets prepared outside frame recording, in box, horizontal and vertical pass order.
struct Blur {
    pipeline: Pipeline,
    sampler: Sampler,
    textures: [Texture; 3],
    targets: [backend::PreparedRenderTarget; 3],
    size: (u32, u32),
    limit: (u32, u32),
    box_size: (u32, u32),
    cached: [Option<(Texture, backend::PreparedRenderTarget)>; BLUR_CACHE_SLOTS],
}

/// The occupied region of a reusable scratch texture; sample only `uv`, not the whole allocation.
/// Its pixels remain valid until the next blur on this painter.
#[derive(Clone)]
pub struct Blurred { pub texture: Texture, pub uv: [f32; 4], pub size: [u32; 2] }

/// Highest retained layer index + 1.

/// Persistent instance storage of one layer: `FRAMES` copies of `cap` instances in one host buffer.
struct Retained {
    buffer: Buffer,
    ptr: *mut u8,
    cap: usize,
    /// Bytes between copies (256-aligned, so a copy can be bound at an offset).
    stride: usize,
    len: usize,
    /// Per copy: the `[start, end)` ranges of instances that differ from the layer's current content
    /// (`PENDING_RANGES` at most, the closest merged past that).
    pending: [Vec<(u32, u32)>; FRAMES],
    /// The (layer, instance count) runs the storage holds, in order: one for a layer drawn alone, more for
    /// layers drawn as one batch ([`Painter::draw_retained_split`]); empty when another batch took this layer's content.
    parts: Vec<(u32, u32)>,
}

/// Ranges a copy keeps pending before the closest two merge: a few far-apart edits each frame copy
/// only themselves.
const PENDING_RANGES: usize = 16;

fn pending() -> [Vec<(u32, u32)>; FRAMES] {
    std::array::from_fn(|_| Vec::with_capacity(PENDING_RANGES + 1))
}

/// Packed instance bytes written to the GPU upload ring.
#[doc(hidden)]
pub fn instance_bytes(instances: &[Instance]) -> &[u8] {
    // SAFETY: Instance is repr(C) plain data with no padding (64 bytes, asserted in pxui_core::draw).
    unsafe { std::slice::from_raw_parts(instances.as_ptr().cast::<u8>(), instances.len() * 64) }
}

fn host_ring(device: &Device, region_size: usize) -> Result<(Buffer, *mut u8), Error> {
    let descriptor = BufferDescriptor { label: Some("pxui_render.instances".into()), size: (region_size * FRAMES) as i64, usage: vec![BufferUsage::Storage] };
    let ring = backend::create_host_buffer(device, descriptor)?;
    let pointer = backend::host_ptr(&ring)?.0.as_ptr();
    Ok((ring, pointer))
}

fn atlas(device: &Device, label: &str, format: TextureFormat, (width, height): (u32, u32)) -> Result<Texture, Error> {
    let texture = backend::create_texture(device, TextureDescriptor {
        label: Some(label.into()), width: width as i64, height: height as i64, depth: 1, mip_levels: 1, sample_count: 1,
        format, usage: vec![TextureUsage::TextureBinding, TextureUsage::TextureCopyDst],
    })?;
    let texel = if format == TextureFormat::R8Unorm { 1 } else { 4 };
    let row_bytes = width as usize * texel;
    let height = height as usize;
    // Unified Metal admits these atlases as shared textures and writes them without a GPU transfer per chunk.
    let chunk_rows = if cfg!(target_vendor = "apple") && backend::capabilities(device).unified_memory {
        (128 * 1024 / row_bytes).clamp(1, height)
    } else {
        height
    };
    let zeros = vec![0u8; row_bytes * chunk_rows];
    for y in (0..height).step_by(chunk_rows) {
        let rows = chunk_rows.min(height - y);
        if let Err(error) = backend::write_texture(&texture, None, Origin { x: 0, y: y as i64, z: 0 },
            Extent { width: width as i64, height: rows as i64, depth: 1 }, row_bytes as i64, &zeros[..row_bytes * rows]) {
            let _ = backend::destroy_texture(&texture);
            return Err(error);
        }
    }
    Ok(texture)
}

/// (binding, shader kind, layout kind, stage).
type Slot = (i64, BindingKind, LayoutKind, Stage);
fn blur_texture(device: &Device, label: &str, size: (u32, u32)) -> Result<Texture, Error> {
    backend::create_texture(device, TextureDescriptor {
            label: Some(label.into()), width: size.0 as i64, height: size.1 as i64, depth: 1, mip_levels: 1, sample_count: 1,
            format: TextureFormat::Rgba8Unorm, usage: vec![TextureUsage::RenderAttachment, TextureUsage::TextureBinding, TextureUsage::TextureCopySrc],
    })

}

fn blur_target(device: &Device, texture: &Texture) -> Result<backend::PreparedRenderTarget, Error> {
    backend::prepare_render_target(device, RenderTarget {
        colors: vec![ColorAttachment { texture: texture.clone(), resolve: None, load: Load::DontCare, store: Store::Store, clear: (0.0, 0.0, 0.0, 0.0) }], depth: None,
    })
}

/// The painter: two vertex storage buffers, four atlas pages, the current image, and nearest/linear samplers.
/// The first colour page stays bound separately for gradient ramps, even inside an image break.
const UI_SLOTS: [Slot; 9] = [
    (0, BindingKind::StorageBuffer, LayoutKind::Buffer, Stage::Vertex),
    (1, BindingKind::StorageBuffer, LayoutKind::Buffer, Stage::Vertex),
    (2, BindingKind::SampledTexture, LayoutKind::Texture, Stage::Fragment),
    (3, BindingKind::SampledTexture, LayoutKind::Texture, Stage::Fragment),
    (4, BindingKind::Sampler, LayoutKind::Sampler, Stage::Fragment),
    (5, BindingKind::SampledTexture, LayoutKind::Texture, Stage::Fragment),
    (6, BindingKind::Sampler, LayoutKind::Sampler, Stage::Fragment),
    (7, BindingKind::SampledTexture, LayoutKind::Texture, Stage::Fragment),
    (8, BindingKind::SampledTexture, LayoutKind::Texture, Stage::Fragment),
];
/// The blur: one vertex storage buffer (params), the source texture and a sampler.
const BLUR_SLOTS: [Slot; 3] = [
    (0, BindingKind::StorageBuffer, LayoutKind::Buffer, Stage::Vertex),
    (1, BindingKind::SampledTexture, LayoutKind::Texture, Stage::Fragment),
    (2, BindingKind::Sampler, LayoutKind::Sampler, Stage::Fragment),
];

/// A pipeline from hand-written MSL or checked-in SPIR-V; `names` are the vertex and fragment entry points.
fn pipeline(device: &Device, format: ColorFormat, depth: DepthFormat, samples: i64, sources: (&str, &[u8], &[u8]), names: [&str; 2], slots: &[Slot], blend: Blend, primitive: Primitive) -> Result<Pipeline, Error> {
    let name = ogpu_core::impl_::backend()?;
    let artifact = |stage: Stage| shader::create(shader::Descriptor {
        backend: name.clone(),
        label: Some("pxui_render".into()),
        bytes: if name == "metal" { sources.0.as_bytes().to_vec() } else if stage == Stage::Vertex { sources.1.to_vec() } else { sources.2.to_vec() },
        entry_points: vec![EntryPoint { name: names[0].into(), stage: Stage::Vertex }, EntryPoint { name: names[1].into(), stage: Stage::Fragment }],
        bindings: slots.iter().filter(|s| s.3 == stage).map(|s| shader::Binding { group: 0, binding: s.0, kind: s.1, visibility: vec![s.3] }).collect(),
    });
    let entries: Vec<LayoutEntry> = slots.iter().map(|s| LayoutEntry {
        binding: s.0, kind: s.2, visibility: vec![if s.3 == Stage::Vertex { LayoutStage::Vertex } else { LayoutStage::Fragment }],
    }).collect();
    let layout = binding::create_pipeline_layout(backend::device_handle(device), &backend::capabilities(device), &[(0, binding::create_layout(&entries)?)])?;
    backend::create_render_pipeline(device, &RenderDescriptor {
        backend: name.clone(), label: Some("pxui_render".into()), layout,
        vertex: artifact(Stage::Vertex)?, vertex_entry: names[0].into(),
        fragment: Some(artifact(Stage::Fragment)?), fragment_entry: Some(names[1].into()),
        color_format: format, depth_format: depth, sample_count: samples,
    }, Some(blend), Some(primitive), Some(false))
}

impl Painter {
    /// A painter for passes of `format`/`depth`/`samples`, owning a `mask_size` R8 atlas and a
    /// lazily allocated, zeroed `color_size` RGBA8 atlas.
    pub fn new(device: &Device, format: ColorFormat, depth: DepthFormat, samples: i64, mask_size: (u32, u32), color_size: (u32, u32)) -> Result<Painter, Error> {
        let general = pipeline(device, format, depth, samples, BLEND_LAYER_SHADERS, ["ui_vertex", "ui_fragment"], &UI_SLOTS, Blend::Alpha, Primitive::TriangleList)?;
        // the smooth sampler filters between an image's mip levels (`ui.metal` picks the level); atlases have one level
        let filtered = |filter: SamplerFilter, mip: MipFilter| backend::create_sampler(device, SamplerDescriptor {
            label: Some("pxui_render".into()), min_filter: filter, mag_filter: filter,
            mip_filter: mip, address_u: AddressMode::ClampToEdge, address_v: AddressMode::ClampToEdge,
            lod_min: 0.0, lod_max: if mip == MipFilter::NoMip { 0.0 } else { 16.0 }, max_anisotropy: 1,
        });
        let (sampler, smooth) = (filtered(SamplerFilter::Nearest, MipFilter::NoMip)?, filtered(SamplerFilter::Linear, MipFilter::LinearMip)?);
        let mask = atlas(device, "pxui_render.mask", TextureFormat::R8Unorm, mask_size)?;
        let empty_color = atlas(device, "pxui_render.empty_color", TextureFormat::Rgba8Unorm, (1, 1))?;
        // Room for the 512-instance damage pack plus its view header. Larger draws grow the ring.
        let region_size = MIN_RING_REGION;
        let (ring, ring_ptr) = host_ring(device, region_size)?;
        let legacy_clip = std::env::var_os("PXUI_LEGACY_CLIP").as_deref() == Some(std::ffi::OsStr::new("1"));
        let no_opaque_fast = std::env::var_os("PXUI_NO_OPAQUE_FAST").as_deref() == Some(std::ffi::OsStr::new("1"));
        let solid_format = (samples == 1 && depth == DepthFormat::NoDepth && !legacy_clip && !no_opaque_fast
            && backend::capabilities(device).standard_sample_positions).then_some(format);
        Ok(Painter {
            device: device.clone(), pipeline: general, sampler, smooth, mask, color: None, color_size, empty_color, extra_atlases:[None,None], depth: depth != DepthFormat::NoDepth,
            ring, ring_ptr, region_size, region: 0, cursor: 0, retired: Vec::new(),
            solid_format, solid: None, legacy_clip, no_opaque_fast,
            legacy_blur: std::env::var_os("PXUI_LEGACY_BLUR").as_deref() == Some(std::ffi::OsStr::new("1")),
            views: vec![View::IDENTITY], views_len: 1, headers: [usize::MAX; HEADER_SLOTS], header_key: ([0, 0], 0), draw_calls: 0, cull_ranges: Vec::new(), occluders: Default::default(), layers: Vec::new(), retained_bytes: 0, blur: None, retired_textures: Vec::new(), layer_surfaces: Default::default(), layer_pipeline: None,
        })
    }

    /// Copy a `w`×`h` rectangle (rows `stride` bytes apart) into an atlas at `x`,`y`. Takes effect
    /// immediately: do not overwrite texels a frame still in flight samples (`pxui_text` never does:
    /// its atlas rewrites a shelf only `FRAMES_IN_FLIGHT` = `FRAMES` frames after its last draw).
    pub fn upload(&mut self, atlas: AtlasKind, x: u32, y: u32, w: u32, h: u32, bytes: &[u8], stride: usize) -> Result<(), Error> {
        if atlas == AtlasKind::Color { self.prepare_color()?; }
        let texture = self.atlas(atlas).ok_or_else(||invalid("Painter.upload","atlas page is not prepared"))?;
        backend::write_texture(texture, None, Origin { x: x as i64, y: y as i64, z: 0 }, Extent { width: w as i64, height: h as i64, depth: 1 }, stride as i64, bytes)
    }

    /// Set view `index` (1..MAX_VIEWS) for the following draws.
    pub fn set_view(&mut self, index: u16, view: View) -> Result<(), Error> {
        let index = index as usize;
        if index == 0 || index >= MAX_VIEWS { return Err(invalid("Painter.set_view", "view index must be in 1..MAX_VIEWS")); }
        if index >= self.views.len() {
            // Prepare scratch when the view table grows. The four alignment offsets can all be
            // needed on the first complex damage frame, even when warm frames only wrote one.
            // Per region the scratch payload is at most four 16-bit view tables and one
            // 512-instance pack. Ring growth keeps the existing geometric headroom.
            let needed = align(16 + (index + 1) * VIEW_BYTES) * HEADER_SLOTS + MAX_PACKED_INSTANCES * 64;
            if needed > self.region_size { self.grow_ring(needed)?; }
            self.views.resize(index + 1, View::IDENTITY);
        }
        self.views[index] = view;
        self.views_len = self.views_len.max(index + 1);
        self.headers = [usize::MAX; HEADER_SLOTS];
        Ok(())
    }

    /// Start a frame: rotate to the ring region the GPU finished `FRAMES - 1` frames ago.
    pub fn begin_frame(&mut self) {
        self.region = (self.region + 1) % FRAMES;
        self.cursor = self.region * self.region_size;
        self.retained_bytes = 0;
        self.headers = [usize::MAX; HEADER_SLOTS];
        for (buffer, frames) in &mut self.retired {
            *frames -= 1;
            if *frames == 0 { let _ = backend::destroy_buffer(buffer); }
        }
        self.retired.retain(|(_, frames)| *frames > 0);
        for (texture, frames) in &mut self.retired_textures {
            *frames -= 1;
            if *frames == 0 { let _ = backend::destroy_texture(texture); }
        }
        self.retired_textures.retain(|(_, frames)| *frames > 0);
    }

    /// Draw calls issued since the painter was made.
    pub fn draw_calls(&self) -> u64 { self.draw_calls }
    /// Instance bytes [`Painter::draw_retained`] wrote into layer storage since [`Painter::begin_frame`].
    pub fn retained_bytes(&self) -> u64 { self.retained_bytes }
    pub fn atlas(&self, atlas: AtlasKind) -> Option<&Texture> {
        match atlas { AtlasKind::Mask=>Some(&self.mask),AtlasKind::Color=>self.color.as_ref(),AtlasKind::Mask2=>self.extra_atlases[0].as_ref(),AtlasKind::Color2=>self.extra_atlases[1].as_ref() }
    }

    /// Unpadded bytes in the allocated atlas pages and the one-texel fallback.
    pub fn atlas_texture_bytes(&self) -> u64 {
        [&self.mask, &self.empty_color].into_iter().chain(self.color.iter())
            .chain(self.extra_atlases.iter().flatten()).map(|texture| {
                let desc = backend::texture_descriptor(texture);
                (desc.width as u64) * (desc.height as u64) * ogpu_core::types::texel_bytes(desc.format) as u64
            }).sum()
    }

    fn color_texture(&self) -> &Texture {
        self.color.as_ref().unwrap_or(&self.empty_color)
    }

    /// Materialize the primary color page on upload or when a caller requests its native handle.
    pub fn prepare_color(&mut self) -> Result<(), Error> {
        if self.color.is_none() {
            self.color = Some(atlas(&self.device, "pxui_render.color", TextureFormat::Rgba8Unorm, self.color_size)?);
        }
        Ok(())
    }

    /// Allocate and zero an atlas page once, outside a render pass.
    pub fn prepare_atlas(&mut self,kind:AtlasKind,size:(u32,u32))->Result<(),Error> {
        let index=match kind {
            AtlasKind::Color => return self.prepare_color(),
            AtlasKind::Mask2 => 0,
            AtlasKind::Color2 => 1,
            AtlasKind::Mask => return Ok(()),
        };
        if let Some(texture)=&self.extra_atlases[index] {
            let extent=backend::texture_descriptor(texture);
            if (extent.width,extent.height)!=(size.0 as i64,size.1 as i64) { return Err(invalid("Painter.prepare_atlas","atlas extent changed")); }
            return Ok(());
        }
        let format = if index == 0 { TextureFormat::R8Unorm } else { TextureFormat::Rgba8Unorm };
        let texture = atlas(&self.device, "pxui_render.second_atlas", format, size)?;
        self.extra_atlases[index]=Some(texture);
        Ok(())
    }

    fn grow_ring(&mut self, needed: usize) -> Result<(), Error> {
        let region_size = align(needed.max(self.region_size * 2));
        let (ring, pointer) = host_ring(&self.device, region_size)?;
        self.retired.push((std::mem::replace(&mut self.ring, ring), FRAMES));
        self.ring_ptr = pointer;
        self.headers = [usize::MAX; HEADER_SLOTS];
        self.region_size = region_size;
        self.cursor = self.region * region_size;
        Ok(())
    }

    /// Reserve bytes in this frame's region. Large caller-owned instance uploads may still grow it.
    fn reserve(&mut self, need: usize) -> Result<usize, Error> {
        let end = (self.region + 1) * self.region_size;
        if self.cursor + need > end {
            let used = self.cursor - self.region * self.region_size;
            self.grow_ring(used + need)?;
        }
        let at = self.cursor;
        self.cursor += need;
        Ok(at)
    }

    /// Globals: target size in points, first-instance offset, signed pixel scale (zero for legacy clips), and the view table.
    fn write_header(&self, start: usize, size_px: [u32; 2], scale: f32, first: u32) {
        let opaque_scale = if self.legacy_clip { 0.0 } else if self.no_opaque_fast { -scale } else { scale };
        let globals = [size_px[0] as f32 / scale, size_px[1] as f32 / scale, f32::from_bits(first), opaque_scale];
        self.write_floats(start, &globals);
        for (i, v) in self.views[..self.views_len].iter().enumerate() {
            let record = [
                v.offset[0], v.offset[1], v.opacity, v.scale, v.clip[0], v.clip[1], v.clip[2], v.clip[3],
                v.transform[0], v.transform[1], v.transform[2], v.transform[3], v.pivot[0], v.pivot[1], 0.0, 0.0,
            ];
            self.write_floats(start + 16 + i * VIEW_BYTES, &record);
        }
    }

    /// This frame's globals for `first`, written on first use (see `headers`).
    fn header(&mut self, size_px: [u32; 2], scale: f32, first: u32) -> Result<usize, Error> {
        let key = (size_px, scale.to_bits());
        if self.header_key != key { (self.header_key, self.headers) = (key, [usize::MAX; HEADER_SLOTS]); }
        if self.headers[first as usize] == usize::MAX {
            let header = align(16 + self.views_len * VIEW_BYTES);
            let start = self.reserve(header)?;
            self.write_header(start, size_px, scale, first);
            backend::flush_host_range(&self.ring, start as i64, header)?;
            // (`reserve` may have grown the ring and dropped the others)
            self.headers[first as usize] = start;
        }
        Ok(self.headers[first as usize])
    }

    /// Pipeline, state, the globals at `start` and the fixed textures.
    fn bind(&self, pass: &RenderEncoder, start: usize) -> Result<(), Error> {
        self.bind_pipeline(pass, start, &self.pipeline)
    }

    fn bind_pipeline(&self, pass: &RenderEncoder, start: usize, pipeline: &Pipeline) -> Result<(), Error> {
        backend::set_render_pipeline(pass, pipeline)?;
        backend::set_cull(pass, Cull::CullNone)?;
        if self.depth { backend::set_depth_state(pass, None)?; }
        backend::set_stage_buffer(pass, ShaderStage::Vertex, 1, Some(start as i64), &self.ring)?;
        backend::set_stage_texture(&pass, ShaderStage::Fragment, 2, &self.mask)?;
        backend::set_stage_sampler(pass, ShaderStage::Fragment, 4, &self.sampler)?;
        backend::set_stage_sampler(pass, ShaderStage::Fragment, 6, &self.smooth)?;
        backend::set_stage_texture(&pass, ShaderStage::Fragment, 5, self.color_texture())?;
        backend::set_stage_texture(&pass,ShaderStage::Fragment,7,self.extra_atlases[0].as_ref().unwrap_or(&self.mask))?;
        backend::set_stage_texture(&pass,ShaderStage::Fragment,8,self.extra_atlases[1].as_ref().unwrap_or(self.color_texture()))
    }

    /// Coalesce small ranges for the same texture and scissor into one GPU draw.
    fn pack_ranges(&mut self, layer: usize, segment: [usize; 2], ranges: std::ops::Range<usize>, mask: u8, size: [u32; 2], scale: f32) -> Result<Option<PackedRanges>, Error> {
        let [from, to] = segment;
        let mut instances = 0;
        let mut nonempty = 0;
        for &(lo, hi, bits) in &self.cull_ranges[ranges.clone()] {
            if bits & mask == 0 { continue; }
            let len = (hi as usize).min(to).saturating_sub((lo as usize).max(from));
            if len != 0 {
                instances += len;
                nonempty += 1;
            }
        }
        if nonempty < 2 || instances > MAX_PACKED_INSTANCES { return Ok(None); }
        let bytes = instances * 64;
        // An optional pack must leave room for every unwritten alignment offset, including
        // those first needed by a later segment. Otherwise draw retained ranges directly.
        let headers = if self.header_key != (size, scale.to_bits()) { HEADER_SLOTS }
            else { self.headers.iter().filter(|&&start| start == usize::MAX).count() };
        let header = headers * align(16 + self.views_len * VIEW_BYTES);
        if self.cursor + align(bytes) + header > (self.region + 1) * self.region_size { return Ok(None); }
        let offset = self.reserve(align(bytes))?;
        let store = self.layers[layer].as_ref().expect("layer was just stored");
        let mut at = offset;
        for &(lo, hi, bits) in &self.cull_ranges[ranges] {
            if bits & mask == 0 { continue; }
            let (lo, hi) = ((lo as usize).max(from), (hi as usize).min(to));
            if lo >= hi { continue; }
            let len = (hi - lo) * 64;
            // The published range is inside the current retained copy and the ring allocation
            // has space for all selected instances. These buffers are distinct.
            unsafe {
                std::ptr::copy_nonoverlapping(store.ptr.add(self.region * store.stride + lo * 64), self.ring_ptr.add(at), len);
            }
            at += len;
        }
        backend::flush_host_range(&self.ring, offset as i64, bytes)?;
        Ok(Some(PackedRanges { offset, instances }))
    }

    fn emit_draw(&mut self, pass: &RenderEncoder, count: usize, clips: Option<&[[u32; 4]]>, bound_scissor: &mut Option<[u32; 4]>) -> Result<(), Error> {
        if let Some(clips) = clips {
            for &rect in clips {
                if *bound_scissor != Some(rect) {
                    damage::set_scissor(pass, rect)?;
                    *bound_scissor = Some(rect);
                }
                backend::draw(pass, Primitive::TriangleList, 0, 6, Some(count as i64))?;
                self.draw_calls += 1;
            }
        } else {
            backend::draw(pass, Primitive::TriangleList, 0, 6, Some(count as i64))?;
            self.draw_calls += 1;
        }
        Ok(())
    }

    fn write_floats(&self, at: usize, floats: &[f32]) {
        for (i, f) in floats.iter().enumerate() { self.write(at + 4 * i, &f.to_le_bytes()); }
    }

    fn write(&self, at: usize, bytes: &[u8]) {
        // SAFETY: `reserve` returned `at` with room for these bytes in the live, host-mapped ring.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.ring_ptr.add(at), bytes.len()) }
    }

    /// Draw `instances` into `pass` (opened by the caller on a `size_px` target, `scale` pixels per
    /// point). One draw call, plus one per non-empty segment after each [`Break`]. Leaves the pass
    /// with this painter's pipeline and bindings, cull off and (with depth) the depth test off.
    /// Call [`Painter::begin_frame`] once per frame: without it every frame appends and the ring grows.
    pub fn draw(&mut self, pass: &RenderEncoder, size_px: [u32; 2], scale: f32, instances: &[Instance], breaks: &[Break]) -> Result<(), Error> {
        self.draw_clipped(pass, size_px, scale, instances, breaks, None)
    }

    pub fn draw_clipped(&mut self, pass: &RenderEncoder, size_px: [u32; 2], scale: f32, instances: &[Instance], breaks: &[Break], damage: Option<&DamageClip>) -> Result<(), Error> {
        self.draw_segments(pass, size_px, scale, instances, breaks, damage, &[], false)
    }

    fn draw_segments(&mut self, pass: &RenderEncoder, size_px: [u32; 2], scale: f32, instances: &[Instance], breaks: &[Break], damage: Option<&DamageClip>, layer_scissors: &[[u32; 4]], layer_content: bool) -> Result<(), Error> {
        const OP: &str = "Painter.draw";
        if !(scale > 0.0) || size_px[0] == 0 || size_px[1] == 0 { return Err(invalid(OP, "target size and scale must be positive")); }
        let mut previous = 0;
        for at in breaks.iter().map(|b| b.at_instance as usize) {
            if at < previous || at > instances.len() { return Err(invalid(OP, "breaks must be ascending and within the instances")); }
            previous = at;
        }
        if let Some(bad) = instances.iter().find(|i| i.kind > kind::TRIANGLE || i.view as usize >= self.views_len) {
            return Err(invalid(OP, if bad.kind > kind::TRIANGLE { "unknown instance kind" } else { "instance names an unset view" }));
        }
        if instances.is_empty() { return Ok(()); }
        let segment = |k: usize| {
            let from = if k == 0 { 0 } else { breaks[k - 1].at_instance as usize };
            let to = breaks.get(k).map_or(instances.len(), |b| b.at_instance as usize);
            (&instances[from..to], if k == 0 { None } else { breaks[k - 1].texture.as_ref() })
        };
        let header = align(16 + self.views_len * VIEW_BYTES);
        let need = header + (0..=breaks.len()).map(|k| align(segment(k).0.len() * 64)).sum::<usize>();
        let start = self.reserve(need)?;
        self.write_header(start, size_px, scale, 0);
        let pipeline = if layer_content { self.layer_pipeline.as_ref().unwrap_or(&self.pipeline) } else { &self.pipeline };
        self.bind_pipeline(pass, start, pipeline)?;
        let mut at = start + header;
        let mut bound: Option<*const Texture> = None;
        let mut bound_scissor = None;
        for k in 0..=breaks.len() {
            let (slice, texture) = segment(k);
            if slice.is_empty() { continue; }
            let bytes = instance_bytes(slice);
            self.write(at, bytes);
            let texture = texture.unwrap_or(self.color_texture());
            if bound != Some(texture as *const Texture) {
                backend::set_stage_texture(&pass, ShaderStage::Fragment, 3, texture)?;
                bound = Some(texture);
            }
            backend::set_stage_buffer(pass, ShaderStage::Vertex, 0, Some(at as i64), &self.ring)?;
            let clips = if layer_scissors.is_empty() { damage.map(DamageClip::all) } else { Some(&layer_scissors[k - 1..k]) };
            self.emit_draw(pass, slice.len(), clips, &mut bound_scissor)?;
            at += align(bytes.len());
        }
        backend::flush_host_range(&self.ring, start as i64, at - start)
    }

    /// Prepare the scratch textures for any blur region within `max_region_px` at startup/resize.
    /// Call outside frame recording; drawing never creates or resizes textures. Old textures retire
    /// after the existing frames-in-flight window. Smaller requests keep the storage and update
    /// the limit for later blur calls.
    pub fn prepare_blur(&mut self, max_region_px: [u32; 2]) -> Result<(), Error> {
        if max_region_px.contains(&0) { return Err(invalid("Painter.prepare_blur", "blur extent must be nonzero")); }
        let maximum = backend::capabilities(&self.device).limits.max_texture_dimension_2d;
        if max_region_px.iter().any(|&extent| i64::from(extent) > maximum) { return Err(invalid("Painter.prepare_blur", "blur extent exceeds the device's maximum texture dimension")); }
        let size = ((max_region_px[0] / 2).max(1), (max_region_px[1] / 2).max(1));
        // At sigma >= 6 the blur has at most 32 four-pixel taps to either side.
        let box_size = ((max_region_px[0] + 2 * 32 * 4 + 3).min(maximum as u32), (max_region_px[1] / 4).max(1));
        if let Some(blur) = &mut self.blur
            && size.0 <= blur.size.0 && size.1 <= blur.size.1
            && box_size.0 <= blur.box_size.0 && box_size.1 <= blur.box_size.1
        {
            blur.limit = size;
            return Ok(());
        }
        let mut created = Vec::with_capacity(3);
        for (label, size) in [("pxui_render.blur.box", box_size), ("pxui_render.blur.a", size), ("pxui_render.blur.b", size)] {
            match blur_texture(&self.device, label, size) {
                Ok(texture) => created.push(texture),
                Err(e) => {
                    for texture in &created { let _ = backend::destroy_texture(texture); }
                    return Err(e);
                }
            }
        }
        let textures: [Texture; 3] = created.try_into().unwrap_or_else(|_| unreachable!("three blur textures were created"));
        let prepared = (|| {
            Ok([blur_target(&self.device, &textures[0])?, blur_target(&self.device, &textures[1])?, blur_target(&self.device, &textures[2])?])
        })();
        let targets = match prepared {
            Ok(targets) => targets,
            Err(e) => {
                for texture in &textures { let _ = backend::destroy_texture(texture); }
                return Err(e);
            }
        };
        if let Some(blur) = &mut self.blur {
            drop(std::mem::replace(&mut blur.targets,targets));
            self.retired_textures.extend(std::mem::replace(&mut blur.textures, textures).map(|texture| (texture, FRAMES)));
            blur.size = size;
            blur.limit = size;
            blur.box_size = box_size;
            for entry in &mut blur.cached {
                if let Some((texture, target)) = entry.take() {
                    drop(target);
                    self.retired_textures.push((texture, FRAMES));
                }
            }
        } else {
            let pipeline = match pipeline(&self.device, ColorFormat::Rgba8Unorm, DepthFormat::NoDepth, 1, (BLUR_MSL, BLUR_VERT_SPV, BLUR_FRAG_SPV), ["blur_vertex", "blur_fragment"], &BLUR_SLOTS, Blend::Replace, Primitive::TriangleList) {
                Ok(p) => p,
                Err(e) => {
                    for texture in &textures { let _ = backend::destroy_texture(texture); }
                    return Err(e);
                }
            };
            let sampler = match backend::create_sampler(&self.device, SamplerDescriptor {
                label: Some("pxui_render.blur".into()), min_filter: SamplerFilter::Linear, mag_filter: SamplerFilter::Linear,
                mip_filter: MipFilter::NoMip, address_u: AddressMode::ClampToEdge, address_v: AddressMode::ClampToEdge,
                lod_min: 0.0, lod_max: 0.0, max_anisotropy: 1,
            }) {
                Ok(s) => s,
                Err(e) => {
                    for texture in &textures { let _ = backend::destroy_texture(texture); }
                    let _ = backend::destroy_pipeline(&pipeline);
                    return Err(e);
                }
            };
            self.blur = Some(Blur { pipeline, sampler, textures, targets, size, limit: size, box_size, cached: Default::default() });
        }
        Ok(())
    }

    /// Tries to prepare bounded destinations for visible backdrops, outside the draw pass.
    pub fn prepare_blur_cache(&mut self, visible: usize) -> usize {
        let Some(blur) = self.blur.as_mut() else { return 0 };
        let count = visible.min(blur.cached.len());
        for (index, entry) in blur.cached[..count].iter_mut().enumerate() {
            if entry.is_some() { continue; }
            let Ok(texture) = blur_texture(&self.device, "pxui_render.blur.cached", blur.size) else { return index };
            let target = match blur_target(&self.device, &texture) {
                Ok(target) => target,
                Err(_) => {
                    let _ = backend::destroy_texture(&texture);
                    return index;
                }
            };
            *entry = Some((texture, target));
        }
        count
    }

    /// Backdrop blur of `src_rect_px` (`[x0, y0, x1, y1]`), with deviation `sigma_px` source pixels.
    /// Requires [`Painter::prepare_blur`] before recording. The first pass downsamples by 2 (sigma < 6)
    /// or 4. The large blur prefilters the source blocks once before the Gaussian passes. Composite
    /// using the returned texture **and UV rectangle**. Its pixels remain valid until the next blur.
    /// `source` must have ended its passes, never be the target of a pass still open.
    // Both paths average the whole premultiplied source block, so translucent sources keep their hue.
    // The vertical pass applies saturation and returns straight alpha.
    pub fn blur_in(&mut self, commands: &Commands, source: &Texture, src_rect_px: [u32; 4], sigma_px: f32) -> Result<Blurred, Error> {
        self.blur_in_with_saturation(commands, source, src_rect_px, sigma_px, 1.0)
    }

    /// [`Painter::blur_in`] with CSS saturation applied once after unpremultiplying the filtered colour.
    pub fn blur_in_with_saturation(&mut self, commands: &Commands, source: &Texture, src_rect_px: [u32; 4], sigma_px: f32, saturation: f32) -> Result<Blurred, Error> {
        self.blur_in_slot(commands, source, src_rect_px, sigma_px, saturation, None)
    }

    /// Records into a dedicated prepared result slot, or the shared scratch destination.
    pub fn blur_in_slot(&mut self, commands: &Commands, source: &Texture, src_rect_px: [u32; 4], sigma_px: f32, saturation: f32, slot: Option<usize>) -> Result<Blurred, Error> {
        const OP: &str = "Painter.blur";
        let d = backend::texture_descriptor(source);
        let (sw, sh) = (d.width as u32, d.height as u32);
        let [x0, y0, x1, y1] = src_rect_px;
        if x0 >= x1 || y0 >= y1 || x1 > sw || y1 > sh { return Err(invalid(OP, "region must be non-empty and inside the source")); }
        if !(sigma_px > 0.0) || !sigma_px.is_finite() { return Err(invalid(OP, "sigma must be positive")); }
        if !saturation.is_finite() || saturation < 0.0 { return Err(invalid(OP, "saturation must be finite and nonnegative")); }
        let down = if sigma_px < 6.0 { 2 } else { 4 };
        let size = (((x1 - x0) / down).max(1), ((y1 - y0) / down).max(1));
        let (sigma, radius) = (sigma_px / down as f32, (sigma_px / down as f32 * 3.0).ceil().clamp(1.0, 32.0));
        let Some(blur) = &self.blur else { return Err(error::make(OP, ErrorKind::InvalidState, "prepare blur targets before recording")); };
        if size.0 > blur.limit.0 || size.1 > blur.limit.1 { return Err(invalid(OP, "blur region exceeds prepared capacity")); }
        let (cw, ch) = (blur.size.0 as f32, blur.size.1 as f32);
        let uv = [0.0, 0.0, size.0 as f32 / cw, size.1 as f32 / ch];
        // The halo includes every clamped source block the horizontal taps can sample.
        let halo = radius as i32 * down as i32 + down as i32;
        let left = (x0 as i32 - halo).max(1 - down as i32);
        let right = (x1 as i32 + halo).min(sw as i32);
        let box_width = (right - left) as u32;
        let prefilter = down == 4 && !self.legacy_blur && box_width <= blur.box_size.0 && size.1 <= blur.box_size.1;
        let first = usize::from(!prefilter);
        let (sw, sh) = (sw as f32, sh as f32);
        let start = self.reserve((3 - first) * ALIGN)?;
        let y = y0 as f32 / sh;
        let h = (y1 - y0) as f32 / sh;
        let pass_one = [x0 as f32 / sw, y, (x1 - x0) as f32 / sw, h, down as f32 / sw, 0.0, sigma, radius,
            if prefilter { 1.0 } else { down as f32 }, sw, if prefilter { box_width as f32 } else { sh }, left as f32];
        let pass_two = [0.0, 0.0, uv[2], uv[3], 0.0, 1.0 / ch, sigma, radius, 0.0, 0.5 / cw, 0.5 / ch, saturation];
        if prefilter {
            self.write_floats(start, &[left as f32, y, 0.0, h, 0.0, 0.0, 0.0, 0.0, -4.0, sw, sh, 0.0]);
        }
        self.write_floats(start + (1 - first) * ALIGN, &pass_one);
        self.write_floats(start + (2 - first) * ALIGN, &pass_two);
        backend::flush_host_range(&self.ring, start as i64, (3 - first) * ALIGN)?;
        let blur = self.blur.as_mut().expect("prepared above");
        let cached = slot.and_then(|slot| blur.cached.get_mut(slot)).and_then(Option::as_mut);
        let [prefilter_target, horizontal_target, vertical_target] = &mut blur.targets;
        let (result, vertical_target) = match cached {
            Some((texture, target)) => (&*texture, target),
            None => (&blur.textures[2], vertical_target),
        };
        let targets = [prefilter_target, horizontal_target, vertical_target];
        for (i, target) in targets.into_iter().enumerate().skip(first) {
            let src = if i == first { source } else { &blur.textures[i - 1] };
            let encoder = backend::render_prepared(commands, target)?;
            let width = if i == 0 { box_width } else { size.0 };
            let viewport = ogpu_core::render_pass::Rect { x: 0, y: 0, width: width as i64, height: size.1 as i64 };
            backend::set_viewport(&encoder, viewport)?;
            backend::set_scissor(&encoder, viewport)?;
            backend::set_render_pipeline(&encoder, &blur.pipeline)?;
            backend::set_cull(&encoder, Cull::CullNone)?;
            backend::set_stage_buffer(&encoder, ShaderStage::Vertex, 0, Some((start + (i - first) * ALIGN) as i64), &self.ring)?;
            backend::set_stage_texture(&encoder, ShaderStage::Fragment, 1, src)?;
            backend::set_stage_sampler(&encoder, ShaderStage::Fragment, 2, &blur.sampler)?;
            backend::draw(&encoder, Primitive::TriangleList, 0, 3, Some(1))?;
            backend::end_render(&encoder)?;
        }
        Ok(Blurred { texture: result.clone(), uv, size: [size.0, size.1] })
    }

    /// [`Painter::blur_in`] in commands of its own, committed at once.
    pub fn blur(&mut self, queue: &Queue, source: &Texture, src_rect_px: [u32; 4], sigma_px: f32) -> Result<Blurred, Error> {
        let commands = backend::begin_commands(queue)?;
        let blurred = self.blur_in(&commands, source, src_rect_px, sigma_px)?;
        backend::commit(&commands)?;
        Ok(blurred)
    }

    /// Like [`Painter::draw`] for a layer whose instances mostly stay the same between frames. The
    /// painter keeps `instances` in persistent per-`layer` GPU storage (`layer < MAX_LAYERS`) and writes
    /// only `dirty` (`[start, end)` instance ranges changed since this layer's previous call). A first use,
    /// a length change or growth beyond capacity makes everything dirty; an unchanged layer writes nothing.
    /// Call it once per layer per frame, after [`Painter::begin_frame`]; `dirty` must be truthful, the
    /// painter does not compare instances.
    ///
    /// Frames in flight: storage has `FRAMES` (3) copies and frame `n` writes and draws copy `n % 3`, which
    /// the GPU finished with at least 3 frames ago. Every copy keeps the bounding range of the dirty ranges
    /// it missed while another copy was written; its next frame writes that range (ranges the previous 2
    /// frames dirtied are replayed), so a one-instance edit costs 64 bytes in each of 3 consecutive frames.
    /// A fresh or grown allocation is not yet in flight: all copies are filled at once and the old buffer is
    /// retired until its frames finish. Each segment after a [`Break`] gets its own globals record in the
    /// ring because storage bindings need 256-byte offsets (see [`Painter::retained_bytes`]).
    pub fn draw_retained(&mut self, pass: &RenderEncoder, size_px: [u32; 2], scale: f32, layer: u32, instances: &[Instance], dirty: &[(u32, u32)], breaks: &[Break]) -> Result<(), Error> {
        self.draw_retained_split(pass, size_px, scale, &[(layer, instances, dirty)], 0, breaks, &[], &[], None, None, &mut |_, _| Ok(None))
    }

    /// [`Painter::draw_retained`] for consecutive layers (`parts`: each one's index, instances and dirty ranges) drawn in order as one batch from the first part's storage, with
    /// `breaks` and `splits` indexing their instances end to end: layers of one draw state cost one draw call between them. A
    /// change in the batch's layers or their lengths rewrites the batch; a layer a batch took in is rewritten when it is next
    /// drawn from its own storage. Before the segment that starts at each instance in `splits` (each must also be some break's
    /// `at_instance`; one at the end is ignored) it stops where the caller must end the pass and calls `split(self, at)`. The
    /// callback may record other passes and returns the pass the rest draws into, or `None` to go on in the same one.
    /// `cull` supplies the damage scissors in target pixels and the same layers as `parts`, in order.
    /// `stream_spare` reserves space for the projected visible instances of growing text.
    pub fn draw_retained_split(&mut self, pass: &RenderEncoder, size_px: [u32; 2], scale: f32, parts: &[(u32, &[Instance], &[(u32, u32)])], stream_spare: usize, breaks: &[Break], splits: &[u32], excluded: &[u32], cull: Option<(&[[u32; 4]], &[Layer])>, damage: Option<&DamageClip>, split: &mut dyn FnMut(&mut Painter, u32) -> Result<Option<RenderEncoder>, Error>) -> Result<(), Error> {
        const OP: &str = "Painter.draw_retained";
        let mut pass = pass.clone();
        if !(scale > 0.0) || size_px[0] == 0 || size_px[1] == 0 { return Err(invalid(OP, "target size and scale must be positive")); }
        let Some(first) = parts.first() else { return Err(invalid(OP, "a batch needs a layer")) };
        if parts.len() > MAX_LAYERS || parts.iter().any(|p| p.0 as usize >= MAX_LAYERS) { return Err(invalid(OP, "layer must be below MAX_LAYERS")); }
        if parts.iter().enumerate().any(|(i, p)| parts[..i].iter().any(|q| q.0 == p.0)) { return Err(invalid(OP, "a batch names each layer once")); }
        let len: usize = parts.iter().map(|p| p.1.len()).sum();
        let mut previous = 0;
        for at in breaks.iter().map(|b| b.at_instance as usize) {
            if at < previous || at > len { return Err(invalid(OP, "breaks must be ascending and within the instances")); }
            previous = at;
        }
        if parts.iter().any(|p| p.2.iter().any(|d| d.0 > d.1 || d.1 as usize > p.1.len())) { return Err(invalid(OP, "dirty ranges must be start <= end <= instance count")); }
        let layer = first.0 as usize;
        if self.layers.len() <= layer { self.layers.resize_with(layer + 1, || None); }
        let wanted = len.saturating_add(stream_spare);
        let fresh = self.layers[layer].as_ref().map_or(true, |s| wanted > s.cap);
        let same = |s: &Retained| s.len == len && s.parts.len() == parts.len() && s.parts.iter().zip(parts).all(|(&(l, n), p)| l == p.0 && n as usize == p.1.len());
        let changed = fresh || !self.layers[layer].as_ref().is_some_and(same);
        let check = |slice: &[Instance], views_len: usize| match slice.iter().find(|i| i.kind > kind::TRIANGLE || i.view as usize >= views_len) {
            Some(bad) => Err(invalid(OP, if bad.kind > kind::TRIANGLE { "unknown instance kind" } else { "instance names an unset view" })),
            None => Ok(()),
        };
        for p in parts {
            if changed { check(p.1, self.views_len)?; } else { for d in p.2 { check(&p.1[d.0 as usize..d.1 as usize], self.views_len)?; } }
        }
        if fresh && len > 0 {
            // Headroom: hover, focus and selection add a few instances to a warm layer, and a compaction pads every kept view run
            // (pxui_core `SLACK`), so a scrolled layer of many row views settles well past its first length; growing a buffer
            // then would allocate in a warm frame.
            let cap = (2 * len).max(256).max(if stream_spare != 0 {
                wanted.next_multiple_of(256)
            } else {
                self.layers[layer].as_ref().map_or(0, |s| s.cap * 2)
            });
            let stride = align(cap * 64);
            let descriptor = BufferDescriptor { label: Some("pxui_render.retained".into()), size: (stride * FRAMES) as i64, usage: vec![BufferUsage::Storage] };
            let buffer = backend::create_host_buffer(&self.device, descriptor)?;
            let ptr = backend::host_ptr(&buffer)?.0.as_ptr();
            if let Some(old) = self.layers[layer].replace(Retained { buffer, ptr, cap, stride, len: 0, pending: pending(), parts: Vec::with_capacity(MAX_LAYERS) }) { self.retired.push((old.buffer, FRAMES)); }
        }
        // the batch now holds these layers' content: their own storage is stale until rewritten whole
        for p in &parts[1..] { if let Some(Some(s)) = self.layers.get_mut(p.0 as usize) { s.parts.clear(); } }
        let Some(store) = self.layers[layer].as_mut() else { return Ok(()) };
        let copy = self.region;
        // copies instances `[lo, hi)` of the batch (end to end over its parts) into copy `c`
        let write = |store: &Retained, c: usize, lo: usize, hi: usize| -> Result<(), Error> {
            let mut at = 0;
            for p in parts {
                let (from, to) = (lo.max(at), hi.min(at + p.1.len()));
                if from < to {
                    let src = &instance_bytes(p.1)[(from - at) * 64..(to - at) * 64];
                    // SAFETY: `to <= len <= cap`, so the range lies inside copy `c` of the live host-mapped buffer.
                    unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), store.ptr.add(c * store.stride + from * 64), src.len()) }
                }
                at += p.1.len();
            }
            backend::flush_host_range(&store.buffer, (c * store.stride + lo * 64) as i64, (hi - lo) * 64)
        };
        if fresh {
            // New storage is not in flight: fill every copy now.
            for c in 0..FRAMES { write(store, c, 0, len)?; }
            self.retained_bytes += (len * 64 * FRAMES) as u64;
        } else {
            if changed {
                for q in &mut store.pending { pxui_core::draw::add_range(q, 0, len as u32, PENDING_RANGES); }
            } else {
                let mut at = 0;
                for p in parts {
                    for d in p.2 { for q in &mut store.pending { pxui_core::draw::add_range(q, d.0 + at, d.1 + at, PENDING_RANGES); } }
                    at += p.1.len() as u32;
                }
            }
            for k in 0..store.pending[copy].len() {
                // (a range pending from a longer layer ends at the layer now)
                let (lo, hi) = store.pending[copy][k];
                let hi = hi.min(len as u32);
                if lo >= hi { continue; }
                write(store, copy, lo as usize, hi as usize)?;
                self.retained_bytes += (hi - lo) as u64 * 64;
            }
            store.pending[copy].clear();
        }
        store.parts.clear();
        store.parts.extend(parts.iter().map(|p| (p.0, p.1.len() as u32)));
        store.len = len;
        if len == 0 { return Ok(()); }
        // Adjacent instances may have different damage masks.
        let capacity = store.cap;
        self.cull_ranges.reserve(capacity.saturating_sub(self.cull_ranges.len()));
        // ponytail: classify full batches of at least 256 fills. Cache eligibility
        // alongside dirty ranges if unchanged dense redraws make this scan visible.
        let solid = self.solid_format.is_some() && (scale == 1.0 || scale == 2.0)
            && size_px[0] <= 4096 && size_px[1] <= 4096 && len >= 256
            && cull.is_none() && damage.is_none() && breaks.is_empty() && splits.is_empty() && excluded.is_empty()
            && parts.iter().all(|p| p.1.iter().all(|i| solid_rect(i, scale)));
        if let Some(format) = self.solid_format.filter(|_| solid) {
            if self.solid.is_none() {
                self.solid = Some(pipeline(&self.device, format, DepthFormat::NoDepth, 1, (
                    include_str!("../shaders/solid.metal"),
                    include_bytes!("../shaders/solid.vert.spv"),
                    include_bytes!("../shaders/solid.frag.spv"),
                ), ["solid_vertex", "solid_fragment"], &UI_SLOTS[..2], Blend::Replace, Primitive::TriangleStrip)?);
            }
            let buffer = store.buffer.clone();
            let offset = (store.stride * copy) as i64;
            let start = self.header(size_px, scale, 0)?;
            backend::set_render_pipeline(&pass, self.solid.as_ref().expect("solid pipeline checked"))?;
            backend::set_cull(&pass, Cull::CullNone)?;
            backend::set_stage_buffer(&pass, ShaderStage::Vertex, 1, Some(start as i64), &self.ring)?;
            backend::set_stage_buffer(&pass, ShaderStage::Vertex, 0, Some(offset), &buffer)?;
            backend::draw(&pass, Primitive::TriangleStrip, 0, 4, Some(len as i64))?;
            self.draw_calls += 1;
            return Ok(());
        }
        self.occluders.collect(parts, breaks, splits, excluded, &self.views, scale);
        let mut cut = [[0; 4]; 8];
        let count = cull.filter(|(areas, _)| splits.is_empty() && areas.len() < cut.len()).map_or(0, |(areas, _)| self.occluders.cut(areas, &mut cut));
        // A single area has no clip of its own: the caller has set its scissor, and finds it again.
        let scissor = cull.filter(|_| count > 0 && damage.is_none()).map(|(areas, _)| areas[0]);
        let clip;
        let (cull, damage) = if count > 0 {
            clip = DamageClip::new(&cut[..count]);
            (cull.map(|(_, layers)| (&cut[..count], layers)), Some(&clip))
        } else { (cull, damage) };
        let culled = if let Some((scissor, layers)) = cull.filter(|_| splits.is_empty()) {
            cull::ranges(scissor, layers, &self.views, scale, &mut self.cull_ranges);
            true
        } else {
            false
        };
        let whole = [[0, 0, size_px[0], size_px[1]]];
        // What each clip's area hides below its topmost cover; unknown when a clip comes without its rectangle.
        let areas: &[[u32; 4]] = match (cull, damage) { (Some((scissors, _)), _) => scissors, (None, None) => &whole, _ => &[] };
        let mut floors = [0; 8];
        for (floor, &area) in floors.iter_mut().zip(areas) { *floor = self.occluders.floor(area) as usize; }
        let mut bound = None;
        let mut bound_header = None;
        let mut bound_scissor = None;
        let mut next = 0;
        for k in 0..=breaks.len() {
            let segment_from = if k == 0 { 0 } else { breaks[k - 1].at_instance as usize };
            let segment_to = breaks.get(k).map_or(len, |b| b.at_instance as usize);
            if k > 0 && splits.contains(&(segment_from as u32)) && segment_to != segment_from {
                if let Some(next) = split(self, segment_from as u32)? { pass = next; }
                bound = None;
                bound_header = None;
                bound_scissor = None;
            }
            if segment_from == segment_to { continue; }
            let first_range = next;
            let end_range = if culled {
                next + self.cull_ranges[next..].partition_point(|&(from, _, _)| (from as usize) < segment_to)
            } else { next };
            next = end_range;
            if end_range > first_range && self.cull_ranges[end_range - 1].1 as usize > segment_to {
                next -= 1;
            }
            if segment_to == segment_from + 1 && excluded.binary_search(&(segment_from as u32)).is_ok() { continue; }
            if k > 0 && breaks[k - 1].texture.is_some() && self.occluders.hides(parts, segment_from, segment_to, &self.views, scale) { continue; }
            for rect in 0..damage.map_or(1, DamageClip::len) {
                let clips = damage.map(|damage| damage.rect(rect));
                if clips.is_some_and(|clips| clips.is_empty()) { continue; }
                let mask = if damage.is_some() { 1 << rect } else { u8::MAX };
                let segment_from = segment_from.max(floors[rect]);
                if segment_from >= segment_to { continue; }
                let mut index = first_range;
                let packed = if culled && damage.is_some() {
                    self.pack_ranges(layer, [segment_from, segment_to], first_range..end_range, mask, size_px, scale)?
                } else { None };
                loop {
                    let (from, to) = if let Some(packed) = &packed {
                        (0, packed.instances)
                    } else if culled {
                        if index == end_range { break; }
                        let (from, to, bits) = self.cull_ranges[index];
                        index += 1;
                        if bits & mask == 0 { continue; }
                        let (from, to) = (segment_from.max(from as usize), segment_to.min(to as usize));
                        if from >= to { continue; }
                        (from, to)
                    } else {
                        (segment_from, segment_to)
                    };
                    // Bind 4-instance (256-byte) aligned and skip the remainder in the globals.
                    let first = from % 4;
                    let cached = self.headers[first] != usize::MAX;
                    let start = self.header(size_px, scale, first as u32)?;
                    match bound_header {
                        None => self.bind(&pass, start)?,
                        Some(old) if !cached || old != start => {
                            backend::set_stage_buffer(&pass, ShaderStage::Vertex, 1, Some(start as i64), &self.ring)?;
                        }
                        Some(_) => {}
                    }
                    bound_header = Some(start);
                    let texture = if k == 0 { None } else { breaks[k - 1].texture.as_ref() }.unwrap_or(self.color_texture());
                    if bound != Some(texture as *const Texture) {
                        backend::set_stage_texture(&pass, ShaderStage::Fragment, 3, texture)?;
                        bound = Some(texture);
                    }
                    if let Some(packed) = &packed {
                        backend::set_stage_buffer(&pass, ShaderStage::Vertex, 0, Some(packed.offset as i64), &self.ring)?;
                    } else {
                        let store = self.layers[layer].as_ref().expect("layer was just stored");
                        backend::set_stage_buffer(&pass, ShaderStage::Vertex, 0, Some((store.stride * copy + from / 4 * 256) as i64), &store.buffer)?;
                    }
                    self.emit_draw(&pass, to - from, clips, &mut bound_scissor)?;
                    if packed.is_some() || !culled { break; }
                }
            }
        }
        if let Some(scissor) = scissor { damage::set_scissor(&pass, scissor)?; }
        Ok(())
    }
}

/// A solid fill with binary coverage at one center sample per pixel.
fn solid_rect(i: &Instance, scale: f32) -> bool {
    if i.kind != kind::RECT || i.view != 0 || i.flags != 0 || i.width != 0 || i.color[3] != 255
        || i.radii != [0; 4] || i.clip_radius & 0x7fff != 0
    { return false; }
    let [x0, y0, x1, y1] = i.rect;
    x0 < x1 && y0 < y1
        && x0 >= i.clip[0] as f32 && y0 >= i.clip[1] as f32
        && x1 <= i.clip[2] as f32 && y1 <= i.clip[3] as f32
        && i.rect.iter().all(|v| {
            let pixel = v * scale;
            pixel.abs() <= 4096.0 && pixel == pixel.trunc()
        })
}

impl Drop for Painter {
    fn drop(&mut self) {
        if let Some(pipeline) = self.solid.take() { let _ = backend::destroy_pipeline(&pipeline); }
        for surface in &mut self.layer_surfaces { drop(surface.take()); }
        if let Some(pipeline) = self.layer_pipeline.take() { let _ = backend::destroy_pipeline(&pipeline); }
        if let Some(blur) = self.blur.take() {
            drop(blur.targets);
            let _ = backend::destroy_pipeline(&blur.pipeline);
            let _ = backend::destroy_sampler(&blur.sampler);
            for texture in &blur.textures { let _ = backend::destroy_texture(texture); }
            for (texture, target) in blur.cached.into_iter().flatten() {
                drop(target);
                let _ = backend::destroy_texture(&texture);
            }
        }
        let _ = backend::destroy_pipeline(&self.pipeline);
        let _ = backend::destroy_sampler(&self.sampler);
        let _ = backend::destroy_sampler(&self.smooth);
        let _ = backend::destroy_texture(&self.mask);
        if let Some(color) = &self.color { let _ = backend::destroy_texture(color); }
        let _ = backend::destroy_texture(&self.empty_color);
        for texture in self.extra_atlases.iter().flatten() { let _=backend::destroy_texture(texture); }
        let _ = backend::destroy_buffer(&self.ring);
        for (buffer, _) in &self.retired { let _ = backend::destroy_buffer(buffer); }
        for store in self.layers.iter().flatten() { let _ = backend::destroy_buffer(&store.buffer); }
        for (texture, _) in &self.retired_textures { let _ = backend::destroy_texture(texture); }

    }
}
