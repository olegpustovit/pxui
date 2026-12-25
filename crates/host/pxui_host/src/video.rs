//! NV12 and P010 video buffers: the two planes are drawn into a picture's own RGBA texture, on the GPU, when a new one is shown.
use crate::graphics_vulkan::{color_attachment, open_pass};
use ogpu_core::backend::{self as be, ShaderStage};
use ogpu_core::binding::{self, Kind, LayoutEntry};
use ogpu_core::error::Error;
use ogpu_core::pipeline::{Blend, ColorFormat, DepthFormat, RenderDescriptor};
use ogpu_core::render_pass::{Load, Primitive};
use ogpu_core::shader::{self, BindingKind, EntryPoint, Stage};
use ogpu_core::types::{AddressMode, MipFilter, SamplerDescriptor, SamplerFilter};

pub(crate) struct Converter { pipeline: be::Pipeline, sampler: be::Sampler }

pub(crate) fn stage(stage: Stage, name: &str, bytes: &[u8], slots: &[(i64, BindingKind)]) -> Result<shader::Shader, Error> {
    shader::create(shader::Descriptor {
        backend: "vulkan".into(), label: Some(name.into()), bytes: bytes.to_vec(),
        entry_points: vec![EntryPoint { name: name.into(), stage }],
        bindings: slots.iter().map(|&(binding, kind)| shader::Binding { group: 0, binding, kind, visibility: vec![stage] }).collect(),
    })
}

impl Converter {
    pub(crate) fn new(device: &be::Device) -> Result<Self, Error> {
        let vertex = stage(Stage::Vertex, "nv12_vertex", include_bytes!("../shaders/nv12.vert.spv"), &[])?;
        let fragment = stage(Stage::Fragment, "nv12_fragment", include_bytes!("../shaders/nv12.frag.spv"),
            &[(1, BindingKind::SampledTexture), (2, BindingKind::SampledTexture), (3, BindingKind::Sampler)])?;
        let entries = [(1, Kind::Texture), (2, Kind::Texture), (3, Kind::Sampler)].map(|(binding, kind)| LayoutEntry { binding, kind, visibility: vec![binding::Stage::Fragment] });
        let layout = binding::create_pipeline_layout(be::device_handle(device), &be::capabilities(device), &[(0, binding::create_layout(&entries)?)])?;
        let pipeline = be::create_render_pipeline(device, &RenderDescriptor {
            backend: "vulkan".into(), label: Some("pxui_host.nv12".into()), layout, vertex, vertex_entry: "nv12_vertex".into(),
            fragment: Some(fragment), fragment_entry: Some("nv12_fragment".into()),
            color_format: ColorFormat::Rgba8Unorm, depth_format: DepthFormat::NoDepth, sample_count: 1,
        }, Some(Blend::Replace), Some(Primitive::TriangleList), Some(false))?;
        let sampler = be::create_sampler(device, SamplerDescriptor {
            label: None, min_filter: SamplerFilter::Linear, mag_filter: SamplerFilter::Linear, mip_filter: MipFilter::NoMip,
            address_u: AddressMode::ClampToEdge, address_v: AddressMode::ClampToEdge, lod_min: 0., lod_max: 0., max_anisotropy: 1,
        })?;
        Ok(Self { pipeline, sampler })
    }

    /// Records the conversion outside a pass. `pass` is kept with `target` so the next one allocates nothing.
    pub(crate) fn convert(&self, device: &be::Device, commands: &be::Commands, scratch: &mut be::RenderTarget, pass: &mut Option<be::PreparedRenderTarget>,
        [luma, chroma]: [&be::Texture; 2], deep: bool, target: &be::Texture) -> Result<(), pxui::Error> {
        let encoder = open_pass(device, commands, scratch, pass, color_attachment(target, Load::DontCare, (0., 0., 0., 1.)))?;
        be::set_render_pipeline(&encoder, &self.pipeline)
            .and_then(|()| be::set_stage_texture(&encoder, ShaderStage::Fragment, 1, luma))
            .and_then(|()| be::set_stage_texture(&encoder, ShaderStage::Fragment, 2, chroma))
            .and_then(|()| be::set_stage_sampler(&encoder, ShaderStage::Fragment, 3, &self.sampler))
            .and_then(|()| be::draw(&encoder, Primitive::TriangleList, if deep { 3 } else { 0 }, 3, None))
            .and_then(|()| be::end_render(&encoder)).map_err(|failure| crate::refused(pxui::Error::Host("could not convert video"), failure))
    }

    pub(crate) fn destroy(&self) {
        let _ = be::destroy_pipeline(&self.pipeline);
        let _ = be::destroy_sampler(&self.sampler);
    }
}
