//! Capture has its own destinations: adding one never changes scanout damage or prevents resize.
use super::*;
use crate::PictureId;
use crate::refused;
use be::ShaderStage;
use ogpu_core::{
    binding::{self, Kind, LayoutEntry},
    pipeline::{Blend, ColorFormat, DepthFormat, RenderDescriptor},
    render_pass::Primitive,
    shader::{BindingKind, Stage},
    types::{AddressMode, BufferDescriptor, BufferUsage, MipFilter, SamplerDescriptor, SamplerFilter},
};

/// A writable, imported XRGB8888 destination. Its owner may read only after the returned fence signals.
#[derive(Clone, Copy, Debug)]
pub struct CaptureId(usize);
/// One surface of a window in back-to-front order. Source texels and destination pixels.
#[derive(Clone, Copy, Debug)]
pub struct CaptureLayer {
    pub picture: PictureId,
    pub source: [f32; 4],
    pub dest: [f32; 4],
}

pub(super) struct Destination {
    texture: be::Texture,
    size: (u32, u32),
    pass: Option<be::PreparedRenderTarget>,
}
impl Drop for Destination {
    fn drop(&mut self) {
        self.pass = None;
        let _ = be::destroy_texture(&self.texture);
    }
}
const MAX: usize = 128;
const STRIDE: usize = 48;
pub(super) struct Composite {
    pipeline: be::Pipeline,
    sampler: be::Sampler,
    geometry: Vec<be::Buffer>,
}
impl Drop for Composite {
    fn drop(&mut self) {
        for b in &self.geometry {
            let _ = be::destroy_buffer(b);
        }
        let _ = be::destroy_pipeline(&self.pipeline);
        let _ = be::destroy_sampler(&self.sampler);
    }
}
impl Composite {
    pub(super) fn new(device: &be::Device) -> Result<Self, ogpu_core::error::Error> {
        use crate::video::stage;
        let vertex = stage(Stage::Vertex, "share_vertex", include_bytes!("../shaders/share.vert.spv"), &[(0, BindingKind::UniformBuffer)])?;
        let fragment = stage(
            Stage::Fragment,
            "share_fragment",
            include_bytes!("../shaders/share.frag.spv"),
            &[(1, BindingKind::SampledTexture), (2, BindingKind::Sampler)],
        )?;
        let entries = [
            (0, Kind::Buffer, binding::Stage::Vertex),
            (1, Kind::Texture, binding::Stage::Fragment),
            (2, Kind::Sampler, binding::Stage::Fragment),
        ]
        .map(|(binding, kind, stage)| LayoutEntry { binding, kind, visibility: vec![stage] });
        let layout = binding::create_pipeline_layout(
            be::device_handle(device),
            &be::capabilities(device),
            &[(0, binding::create_layout(&entries)?)],
        )?;
        let pipeline = be::create_render_pipeline(
            device,
            &RenderDescriptor {
                backend: "vulkan".into(),
                label: Some("pxui_host.share".into()),
                layout,
                vertex,
                vertex_entry: "share_vertex".into(),
                fragment: Some(fragment),
                fragment_entry: Some("share_fragment".into()),
                color_format: ColorFormat::Bgra8Unorm,
                depth_format: DepthFormat::NoDepth,
                sample_count: 1,
            },
            Some(Blend::Premultiplied),
            Some(Primitive::TriangleList),
            Some(false),
        )?;
        let sampler = match be::create_sampler(
            device,
            SamplerDescriptor {
                label: None,
                min_filter: SamplerFilter::Linear,
                mag_filter: SamplerFilter::Linear,
                mip_filter: MipFilter::NoMip,
                address_u: AddressMode::ClampToEdge,
                address_v: AddressMode::ClampToEdge,
                lod_min: 0.,
                lod_max: 0.,
                max_anisotropy: 1,
            },
        ) {
            Ok(s) => s,
            Err(e) => {
                let _ = be::destroy_pipeline(&pipeline);
                return Err(e);
            }
        };
        let mut this = Self { pipeline, sampler, geometry: Vec::with_capacity(IN_FLIGHT) };
        for _ in 0..IN_FLIGHT {
            this.geometry.push(be::create_host_buffer(
                device,
                BufferDescriptor { label: None, size: (MAX * STRIDE) as i64, usage: vec![BufferUsage::Uniform] },
            )?);
        }
        Ok(this)
    }
}
impl Composite {
    /// Draws the top left `part` texels of `picture`, premultiplied, over a `size` target with their top left at `at`.
    /// `slot` is the frame's place among those in flight.
    pub(super) fn over(&self, pass: &RenderEncoder, slot: usize, picture: &be::Texture, at: (i32, i32), part: (u32, u32), size: [u32; 2]) -> Result<(), ogpu_core::error::Error> {
        let (w, h, width, height) = (size[0] as f32, size[1] as f32, part.0 as f32, part.1 as f32);
        let data = [2. * at.0 as f32 / w - 1., 1. - 2. * at.1 as f32 / h, 2. * width / w, -2. * height / h, 0., 0., width, height, 0., 0., 0., 0.];
        let mut bytes = [0u8; STRIDE];
        for (to, n) in bytes.chunks_exact_mut(4).zip(data) { to.copy_from_slice(&n.to_ne_bytes()); }
        let uniform = &self.geometry[slot];
        be::write_buffer(uniform, 0, &bytes)?;
        be::set_render_pipeline(pass, &self.pipeline)?;
        be::set_stage_buffer(pass, ShaderStage::Vertex, 0, None, uniform)?;
        be::set_stage_sampler(pass, ShaderStage::Fragment, 2, &self.sampler)?;
        be::set_stage_texture(pass, ShaderStage::Fragment, 1, picture)?;
        be::draw(pass, Primitive::TriangleList, 0, 6, None)
    }
}
impl Graphics {
    /// Register a writable destination, independent of the window and of scanout targets.
    /// Allocates: once per buffer.
    pub fn add_capture(&mut self, dmabuf: &Dmabuf) -> Result<CaptureId, Error> {
        if dmabuf.fourcc != ogpu_core::dmabuf::XRGB8888 {
            return Err(Error::InvalidInput);
        }
        let texture = be::import_dmabuf(&self.device, dmabuf, true).map_err(|failure| refused(Error::Gpu, failure))?;
        let at = self.captures.iter().position(Option::is_none).unwrap_or(self.captures.len());
        if at == self.captures.len() {
            self.captures.push(None);
        }
        self.captures[at] = Some(Destination { texture, size: (dmabuf.width, dmabuf.height), pass: None });
        Ok(CaptureId(at))
    }
    /// Retire the destination when the capture client drops the buffer. Its id cannot be used again.
    pub fn remove_capture(&mut self, id: CaptureId) {
        if let Some(slot) = self.captures.get_mut(id.0) {
            *slot = None;
        }
    }
    /// Copy the last complete screen (None) or composite only the listed window surfaces over opaque black.
    /// Returns a sync_file or None for a completed write. No CPU readback. Allocates on first use.
    pub fn capture_to(&mut self, id: CaptureId, layers: Option<&[CaptureLayer]>) -> Result<Option<OwnedFd>, Error> {
        let dest = self.captures.get(id.0).and_then(Option::as_ref).ok_or(Error::InvalidInput)?;
        if let Some(layers) = layers {
            if layers.len() > MAX || layers.is_empty() {
                return Err(Error::InvalidInput);
            }
            if self.layered.is_none() {
                self.layered = Some(Composite::new(&self.device).map_err(|failure| refused(Error::Gpu, failure))?);
            }
        } else if self.presented_revision.is_none() || self.extent.drawable != (dest.size.0.into(), dest.size.1.into()) {
            return Err(Error::State);
        }
        let at = self.flight()?;
        let commands = match self.commands.take() {
            Some(cmd) => be::rebegin_commands(&cmd).map(|()| cmd),
            None => be::begin_commands(&self.queue),
        }
        .map_err(|failure| refused(Error::Gpu, failure))?;
        let shared = be::external(&self.device).sync_file_export;
        let mut record = || -> Result<be::Receipt, Error> {
            if shared {
                be::fence_next_commit(&self.queue).map_err(|failure| refused(Error::Gpu, failure))?;
            }
            let dest = self.captures[id.0].as_mut().ok_or(Error::State)?;
            if let Some(layers) = layers {
                let painter = self.layered.as_ref().ok_or(Error::State)?;
                let (w, h) = (dest.size.0 as f32, dest.size.1 as f32);
                let mut bytes = [0u8; MAX * STRIDE];
                for (layer, row) in layers.iter().zip(bytes.chunks_exact_mut(STRIDE)) {
                    let (_, opaque) = self.surfaces.sample(layer.picture).ok_or(Error::InvalidInput)?;
                    let [x, y, width, height] = layer.dest;
                    let data = [2. * x / w - 1., 1. - 2. * y / h, 2. * width / w, -2. * height / h];
                    for (dst, n) in
                        row.chunks_exact_mut(4).zip(data.into_iter().chain(layer.source).chain([if opaque { 1.0 } else { 0.0 }]))
                    {
                        dst.copy_from_slice(&n.to_ne_bytes());
                    }
                }
                let uniform = &painter.geometry[at];
                be::write_buffer(uniform, 0, &bytes[..layers.len() * STRIDE]).map_err(|failure| refused(Error::Gpu, failure))?;
                self.surfaces.convert(&self.device, &commands, &mut self.passes.target)?;
                let pass = open_pass(
                    &self.device,
                    &commands,
                    &mut self.passes.target,
                    &mut dest.pass,
                    color_attachment(&dest.texture, Load::Clear, (0., 0., 0., 1.)),
                )?;
                be::set_render_pipeline(&pass, &painter.pipeline)
                    .and_then(|()| be::set_stage_buffer(&pass, ShaderStage::Vertex, 0, None, uniform))
                    .and_then(|()| be::set_stage_sampler(&pass, ShaderStage::Fragment, 2, &painter.sampler))
                    .map_err(|failure| refused(Error::Gpu, failure))?;
                for (i, layer) in layers.iter().enumerate() {
                    let (tex, _) = self.surfaces.sample(layer.picture).ok_or(Error::InvalidInput)?;
                    be::set_stage_texture(&pass, ShaderStage::Fragment, 1, tex)
                        .and_then(|()| be::draw(&pass, Primitive::TriangleList, i as i64 * 6, 6, None))
                        .map_err(|failure| refused(Error::Gpu, failure))?;
                }
                be::end_render(&pass).map_err(|failure| refused(Error::Gpu, failure))?;
            } else {
                // Scanout targets hold whole frames, animated layers included.
                let src = self.last_frame()?;
                let dest = self.captures[id.0].as_ref().ok_or(Error::State)?;
                be::blit_texture(&commands, src, &dest.texture, None).map_err(|failure| refused(Error::Gpu, failure))?;
            }
            be::commit(&commands).map_err(|failure| refused(Error::Gpu, failure))
        };
        let receipt = match record() {
            Ok(r) => r,
            Err(e) => {
                let _ = be::abandon(&commands);
                return Err(e);
            }
        };
        self.commands = Some(commands);
        self.submission += 1;
        self.flights[at] =
            Some(Flight { epoch: receipt.epoch, serial: self.submission, fence: if shared { be::take_fence(&self.queue) } else { None } });
        if layers.is_some() {
            self.surfaces.submitted(self.submission);
        }
        self.fence_for(self.submission)
    }
}

/// A private Vulkan reader for a capture peer that needs packed XRGB8888 rows.
/// Its queue is independent of the desktop's. The peer must wait for the producer's fence before reading.
pub struct CaptureReader {
    device: be::Device,
    texture: be::Texture,
    pitch: i64,
}
impl CaptureReader {
    /// Import once per stream size. The plane fds stay with the caller.
    pub fn new(buffer: &Dmabuf) -> Result<Self, Error> {
        if buffer.fourcc != ogpu_core::dmabuf::XRGB8888 { return Err(Error::InvalidInput); }
        let device = be::create_device(ogpu_vulkan::backend::create_for_ui()).map_err(|failure| refused(Error::Gpu, failure))?;
        let texture = match be::import_dmabuf(&device, buffer, false) {
            Ok(texture) => texture,
            Err(failure) => { let _ = be::destroy_device(&device); return Err(refused(Error::Gpu, failure)); }
        };
        Ok(Self { device, texture, pitch: i64::from(buffer.width) * 4 })
    }
    /// Copy into exactly width * height * 4 bytes. Waits for the transfer. Reuses staging up to 128 MiB.
    pub fn read(&mut self, pixels: &mut [u8]) -> Result<(), Error> {
        be::read_texture_into(&self.texture, self.pitch, pixels).map_err(|failure| refused(Error::Gpu, failure))
    }
}
impl Drop for CaptureReader {
    fn drop(&mut self) {
        let _ = be::destroy_texture(&self.texture);
        let _ = be::destroy_device(&self.device);
    }
}
