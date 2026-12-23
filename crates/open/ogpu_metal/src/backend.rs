//! Ogpu_metal.Backend: OGPU's driver traits over the Metal modules. Tokens name native objects;
//! the checks live in `ogpu_core::backend`, as for Vulkan.
use ogpu_core::validation::{AdmittedBuffer, AdmittedTexture, TextureRead, TextureReadInto};
use crate::native;
use crate::{
    acceleration::{self, Acceleration},
    blit_encoder, buffer,
    buffer::Buffer,
    command_control::{CommandContext, IcbEntry, OpenEncoder, Tables},
    compute_encoder,
    device::{fail, Device},
    library::{self, Library},
    pipeline::{self, Native, Pipeline},
    queue::{self, Queue},
    render_encoder, sampler,
    surface::{self, Acquire, Frame, PendingPresentation, Surface},
    texture::{self, Texture},
};
use ogpu_core::{
    backend::{
        AccelSizes, Driver, DriverAccel, DriverAccelDescriptor, DriverAccelEncoder, DriverAcquire, DriverArgument,
        DriverBlitEncoder, DriverCommands, DriverComputeCommand, DriverComputeEncoder, DriverComputeRecording, DriverDevice, DriverFrame, DriverIcb,
        DriverLibrary, DriverMapped, DriverMapping, DriverPipeline, DriverQueue, DriverRenderEncoder, DriverRenderTarget,
        DriverResource, DriverSampler, DriverSurface, InstanceKind, OwnedReadback, Receipt,
        RenderPipelineOptions, ShaderStage, Token,
    },
    caps::Caps,
    error::{Error, ErrorKind},
    handle,
    pipeline::RenderDescriptor,
    render_pass::Primitive,
    shader::{Binding, Shader},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

const PENDING_PRESENTATION_CAPACITY: usize = 3;

/// One device's driver state: the token tables and everything the driver objects share.
struct Dev {
    device: Device,
    /// The device's number in its handles (`NativeTexture`); null when an app's own device came without one.
    number: *mut std::ffi::c_void,
    t: Rc<Tables>,
    /// Queues made and not yet destroyed.
    queues: Cell<i64>,
    cleanup_error: RefCell<Option<Error>>,
    device_live: Rc<Cell<bool>>,
    adopted_queue: RefCell<Option<Queue>>,
    /// CommandContext shells with native=None; recycled after MetalCommands drops.
    ctx_spare: RefCell<Vec<Rc<CommandContext>>>,
    _owner: Option<OwnerLease>,
}

impl Dev {
    fn take_cleanup_error(&self) -> Option<Error> {
        self.cleanup_error.borrow_mut().take()
    }
    fn record_cleanup(&self, failure: Option<native::Error>) {
        if let Some(e) = failure {
            let mut slot = self.cleanup_error.borrow_mut();
            if slot.is_none() {
                *slot = Some(e);
            }
        }
    }
    /// A completion result, or else the cleanup error recorded since.
    fn commit_completed(&self, completion: Result<(), Error>) -> Result<(), Error> {
        let cleanup = self.take_cleanup_error();
        match (completion, cleanup) {
            (Err(e), _) => Err(e),
            (Ok(()), Some(e)) => Err(e),
            (Ok(()), None) => Ok(()),
        }
    }
}

/// The host view a mapped buffer made on first ask; its buffer clears it on destroy.

struct MetalBuffer {
    dev: Rc<Dev>,
    value: Buffer,
    id: i64,
}

impl DriverResource for MetalBuffer {
    fn token(&self) -> Token {
        self.id
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn write(&self, offset: i64, bytes: &[u8]) -> Result<(), Error> {
        self.value.write_bytes(&self.dev.device, offset, bytes)
    }
    fn read(&self, offset: i64, length: usize) -> Result<Vec<u8>, Error> {
        self.value.read_bytes(&self.dev.device, offset, length as i64)
    }
    fn host_ptr(&self) -> Result<std::ptr::NonNull<u8>, Error> { self.value.metal().host_ptr() }
    fn read_into(&self, offset: i64, destination: &mut [u8], destination_offset: usize, length: usize) -> Result<(), Error> {
        let bytes = self.value.read_bytes(&self.dev.device, offset, length as i64)?;
        if length > destination.len().saturating_sub(destination_offset) || destination_offset > destination.len() {
            return Err(fail("Ogpu_metal.Backend.buffer.read_into", ErrorKind::InvalidArgument, "destination range is invalid"));
        }
        destination[destination_offset..destination_offset + length].copy_from_slice(&bytes);
        Ok(())
    }
    fn destroy(&self) -> Result<(), Error> {
        self.value.destroy()
    }
}

/// The Metal buffer behind a portable resource.
pub(crate) fn metal_buffer(resource: &dyn DriverResource) -> Option<&Buffer> {
    resource.as_any().downcast_ref::<MetalBuffer>().map(|b| &b.value)
}

/// The Metal texture behind a portable resource.
pub(crate) fn metal_texture(resource: &dyn DriverResource) -> Option<&Texture> {
    resource.as_any().downcast_ref::<MetalTexture>().map(|t| &t.value)
}

fn register_buffer(dev: &Rc<Dev>, created: Result<Buffer, Error>) -> Result<MetalBuffer, Error> {
    let value = created?;
    let id = dev.t.token();
    Ok(MetalBuffer { dev: dev.clone(), value, id })
}

fn create_buffer(dev: &Rc<Dev>, descriptor: &AdmittedBuffer) -> Result<Box<dyn DriverResource>, Error> {
    Ok(Box::new(register_buffer(dev, buffer::create(&dev.device, descriptor))?))
}


struct MetalMapping {
    readback: OwnedReadback,
}

impl DriverMapping for MetalMapping {
    fn readback(&self) -> OwnedReadback {
        self.readback.clone()
    }
}

fn create_mapped_buffer(dev: &Rc<Dev>, descriptor: &AdmittedBuffer) -> Result<DriverMapped, Error> {
    let value = buffer::create(&dev.device, descriptor)?;
    let resource = register_buffer(dev, Ok(value.clone()))?;
    let native_readback = value.metal().owned_readback()?;
    let readback: OwnedReadback = std::sync::Arc::new(move |offset, length| {
        native_readback(offset, length)
    });
    Ok(DriverMapped {
        mapped_resource: Box::new(resource),
        mapping: Box::new(MetalMapping { readback }),
    })
}

struct MetalTexture { number: *mut std::ffi::c_void, value: Texture, id: i64 }
impl DriverResource for MetalTexture {
    fn token(&self) -> Token { self.id }
    fn as_any(&self) -> &dyn std::any::Any { self }
    fn write(&self, _: i64, _: &[u8]) -> Result<(), Error> {
        Err(fail("Ogpu_metal.Backend.texture.write", ErrorKind::Unsupported, "use a transfer pass for textures"))
    }
    fn read(&self, _: i64, _: usize) -> Result<Vec<u8>, Error> {
        Err(fail("Ogpu_metal.Backend.texture.read", ErrorKind::InvalidArgument, "texture reads require an admitted layout"))
    }
    fn read_into(&self, _: i64, _: &mut [u8], _: usize, _: usize) -> Result<(), Error> {
        Err(fail("Ogpu_metal.Backend.texture.read_into", ErrorKind::InvalidArgument, "texture reads require an admitted layout"))
    }
    fn write_texture(&self, write: &TextureRead, bytes: &[u8]) -> Result<(), Error> { self.value.write_bytes(write, bytes) }
    fn read_texture(&self, read: &TextureRead) -> Result<Vec<u8>, Error> { self.value.read_bytes(read) }
    fn read_texture_into(&self, read: &TextureReadInto, destination: &mut [u8]) -> Result<(), Error> {
        self.value.read_bytes_into(read, destination)
    }
    fn native_texture(&self) -> Result<ogpu_core::backend::NativeTexture, Error> {
        let descriptor = self.value.metal().descriptor();
        let format = match descriptor.format {
            ogpu_core::types::TextureFormat::R8Unorm => 0,
            ogpu_core::types::TextureFormat::Rgba8Unorm => 1,
            ogpu_core::types::TextureFormat::Bgra8Unorm => 2,
            ogpu_core::types::TextureFormat::Bgra8UnormSrgb => 3,
            ogpu_core::types::TextureFormat::Rgba16Float => 4,
            ogpu_core::types::TextureFormat::Rgba32Float => 5,
            ogpu_core::types::TextureFormat::Depth32Float => 6,
            ogpu_core::types::TextureFormat::R16Float => 7, ogpu_core::types::TextureFormat::Rg16Float => 8, ogpu_core::types::TextureFormat::R32Float => 9,
            ogpu_core::types::TextureFormat::Rg8Unorm => 10,
            ogpu_core::types::TextureFormat::Rgb10a2Unorm => 11, ogpu_core::types::TextureFormat::Bgr10a2Unorm => 12, ogpu_core::types::TextureFormat::R16Unorm => 13, ogpu_core::types::TextureFormat::Rg16Unorm => 14,
        };
        Ok(ogpu_core::backend::NativeTexture { size: std::mem::size_of::<ogpu_core::backend::NativeTexture>() as u32,
            vk_image_view: self.number, mtl_texture: self.value.metal().native_ptr()?, width: descriptor.width as u32, height: descriptor.height as u32, format })
    }
    fn destroy(&self) -> Result<(), Error> {
        self.value.destroy()
    }
}
fn create_texture(dev: &Rc<Dev>, descriptor: &AdmittedTexture) -> Result<Box<dyn DriverResource>, Error> {
    let value = texture::create(&dev.device, descriptor)?;
    let id = dev.t.token();
    Ok(Box::new(MetalTexture { number: dev.number, value, id }))
}

fn max_threads(pipeline: &Pipeline) -> i64 {
    match pipeline.native() {
        Native::Compute(native) => native.max_total_threads() as i64,
        Native::Render(_) => 0,
    }
}

pub(crate) struct MetalPipeline {
    pub(crate) pipeline: Pipeline,
    max: i64,
}

impl DriverPipeline for MetalPipeline {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn max_threads(&self) -> i64 {
        self.max
    }
    fn destroy_pipeline(&self) -> Result<(), Error> {
        self.pipeline.destroy()
    }
}

fn own_pipeline(pipeline: Pipeline) -> Result<Box<dyn DriverPipeline>, Error> {
    let max = max_threads(&pipeline);
    Ok(Box::new(MetalPipeline { pipeline, max }))
}

struct MetalLibrary {
    dev: Rc<Dev>,
    value: Library,
}

impl DriverLibrary for MetalLibrary {
    fn create_compute_pipeline_in(&self, function: &ogpu_core::shader::AdmittedFunction, interface: &[Binding]) -> Result<Box<dyn DriverPipeline>, Error> {
        let pipeline = pipeline::create_compute_from_library(&self.dev.device, &self.value, function, interface)?;
        own_pipeline(pipeline)
    }
    fn destroy_library(&self) -> Result<(), Error> {
        self.value.destroy()
    }
}

fn create_library(dev: &Rc<Dev>, shader: &Shader) -> Result<Box<dyn DriverLibrary>, Error> {
    let value = library::create(&dev.device, shader)?;
    Ok(Box::new(MetalLibrary { dev: dev.clone(), value }))
}

fn warm_library(dev: &Rc<Dev>, shader: &Shader) -> Option<ogpu_core::backend::Warm> {
    let warm = native::Library::warm(dev.device.metal(), shader).ok()?;
    Some(Box::new(move || warm.state()))
}

struct MetalAccel {
    structure: Acceleration,
    sizes: AccelSizes,
}

/// The Metal structure behind a portable one.
pub(crate) fn metal_accel(accel: &dyn DriverAccel) -> Option<&Acceleration> {
    accel.as_any().downcast_ref::<MetalAccel>().map(|a| &a.structure)
}

impl DriverAccel for MetalAccel {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn accel_sizes(&self) -> AccelSizes {
        self.sizes
    }
    fn destroy_accel(&self) -> Result<(), Error> {
        self.structure.destroy()
    }
}

fn create_accel(dev: &Rc<Dev>, descriptor: &DriverAccelDescriptor) -> Result<Box<dyn DriverAccel>, Error> {
    const OP: &str = "Ogpu_metal.Backend.create_accel";
    let resolve_buffer = |resource: &dyn DriverResource| -> Result<Buffer, Error> {
        metal_buffer(resource).cloned().ok_or_else(|| fail(OP, ErrorKind::InvalidArgument, "acceleration buffer graph is incomplete"))
    };
    let resolve_structure = |accel: &dyn DriverAccel| -> Result<Acceleration, Error> {
        metal_accel(accel).cloned().ok_or_else(|| fail(OP, ErrorKind::InvalidArgument, "acceleration structure graph is incomplete"))
    };
    let structure = acceleration::create(&dev.device, descriptor, &resolve_buffer, &resolve_structure)?;
    let sizes = structure.sizes();
    Ok(Box::new(MetalAccel {
        structure,
        sizes: AccelSizes {
            structure_size: sizes.acceleration_structure_size as i64,
            build_scratch_size: sizes.build_scratch_buffer_size as i64,
            refit_scratch_size: sizes.refit_scratch_buffer_size as i64,
        },
    }))
}

fn instance_layout(kind: InstanceKind) -> Vec<i64> {
    let kind = match kind {
        InstanceKind::UserIdInstances => 1,
        InstanceKind::MotionInstances => 2,
        InstanceKind::GpuUserIdInstances => return Vec::new(),
    };
    metal_sys::native::acceleration::instance_layout(kind).expect("Metal instance layout").to_vec()
}

pub(crate) struct MetalSampler {
    pub(crate) value: sampler::Sampler,
}

impl DriverSampler for MetalSampler {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn destroy_sampler(&self) -> Result<(), Error> {
        self.value.destroy()?;
        Ok(())
    }
}

fn create_sampler(dev: &Rc<Dev>, descriptor: &ogpu_core::validation::AdmittedSampler) -> Result<Box<dyn DriverSampler>, Error> {
    let value = sampler::create(&dev.device, descriptor)?;
    Ok(Box::new(MetalSampler { value }))
}

fn create_render_pipeline(dev: &Rc<Dev>, _options: RenderPipelineOptions, descriptor: &RenderDescriptor, admitted: &ogpu_core::pipeline::AdmittedRenderPipeline) -> Result<Box<dyn DriverPipeline>, Error> {
    let pipeline = pipeline::create_render_owned(&dev.device, descriptor, admitted)?;
    own_pipeline(pipeline)
}

const ICB_OP: &str = "Ogpu_metal.Backend.create_icb";

pub(crate) struct MetalIcb {
    pub(crate) entry: Rc<IcbEntry>,
}

impl MetalIcb {
    fn command(&self, index: ogpu_core::validation::AdmittedIcbIndex) -> Result<native::RenderCommand, Error> {
        let at = index.index();
        if let Some(Some(c)) = self.entry.commands.borrow().get(at) {
            return Ok(c.clone());
        }
        let c = native::RenderCommand::at(&self.entry.icb, index)?;
        self.entry.commands.borrow_mut()[at] = Some(c.clone());
        Ok(c)
    }

    fn find_buffer<'a>(&self, resource: &'a dyn DriverResource) -> Result<&'a Buffer, Error> {
        metal_buffer(resource).ok_or_else(|| fail(ICB_OP, ErrorKind::InvalidArgument, "buffer graph is incomplete"))
    }
}

impl DriverIcb for MetalIcb {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn icb_set_pipeline(&self, index: ogpu_core::validation::AdmittedIcbIndex, pipeline: &dyn DriverPipeline) -> Result<(), Error> {
        let Some(pipeline) = metal_pipeline(pipeline) else {
            return Err(fail(ICB_OP, ErrorKind::InvalidArgument, "pipeline graph is incomplete"));
        };
        match pipeline.native() {
            Native::Compute(_) => Err(fail(ICB_OP, ErrorKind::InvalidArgument, "compute pipeline cannot draw")),
            Native::Render(native) => self.command(index)?.set_pipeline(native),
        }
    }
    fn icb_set_buffer(&self, index: ogpu_core::validation::AdmittedIcbIndex, stage: ShaderStage, slot: i64, offset: i64, resource: &dyn DriverResource) -> Result<(), Error> {
        let command = self.command(index)?;
        let buffer = self.find_buffer(resource)?;
        match stage {
            ShaderStage::Vertex => command.set_vertex_buffer(slot as usize, offset as u64, buffer.metal()),
            ShaderStage::Fragment => command.set_fragment_buffer(slot as usize, offset as u64, buffer.metal()),
        }
    }
    fn icb_draw(&self, index: ogpu_core::validation::AdmittedIcbIndex, primitive: Primitive, first: i64, count: i64, instances: i64) -> Result<(), Error> {
        self.command(index)?.draw_primitives(primitive, first as usize, count as usize, Some(instances as usize))
    }
    fn icb_draw_indexed(&self, index: ogpu_core::validation::AdmittedIcbIndex, primitive: Primitive, resource: &dyn DriverResource, range:&ogpu_core::validation::AdmittedIndexRange) -> Result<(), Error> {
        let command = self.command(index)?;
        let index_buffer = self.find_buffer(resource)?;
        command.draw_indexed(primitive,index_buffer.metal(),range)
    }
    fn destroy_icb(&self) -> Result<(), Error> {
        for slot in self.entry.commands.borrow_mut().iter_mut() {
            if let Some(command) = slot.take() {
                let _ = command.destroy();
            }
        }
        self.entry.icb.destroy()
    }
}

fn create_icb(dev: &Rc<Dev>, profile: &ogpu_core::validation::AdmittedIcb) -> Result<Box<dyn DriverIcb>, Error> {
    let max_commands = profile.capacity();
    let icb = native::IndirectCommandBuffer::create(dev.device.metal(), profile)?;
    let entry = Rc::new(IcbEntry { icb, commands: RefCell::new(vec![None; max_commands as usize]) });
    Ok(Box::new(MetalIcb { entry }))
}

const ARGUMENT_OP: &str = "Ogpu_metal.Backend.create_argument";

struct MetalArgument {
    pipeline: Pipeline,
    index: ogpu_core::validation::AdmittedSlot,
    encoder: RefCell<native::ShaderArgumentEncoder>,
    length: i64,
    alignment: i64,
}

impl MetalArgument {
    /// A Metal argument encoder keeps its last-set resources alive; encode each slice through a
    /// short-lived encoder so evicted textures can be released.
    fn encode(&self, buffer: &dyn DriverResource, offset: i64, resource: native::ShaderArgumentResource, slot: i64) -> Result<(), Error> {
        let Some(buffer) = metal_buffer(buffer) else {
            return Err(fail(ARGUMENT_OP, ErrorKind::InvalidArgument, "buffer graph is incomplete"));
        };
        let mut scratch = self.pipeline.argument_encoder(self.index)?;
        let done = scratch
            .set_argument_buffer(buffer.metal(), offset as u64)
            .and_then(|()| scratch.set(slot as u64, resource));
        let _ = scratch.destroy();
        done
    }
}

impl DriverArgument for MetalArgument {
    fn argument_length(&self) -> i64 {
        self.length
    }
    fn argument_alignment(&self) -> i64 {
        self.alignment
    }
    fn argument_texture(&self, buffer: &dyn DriverResource, offset: i64, slot: i64, texture: &dyn DriverResource) -> Result<(), Error> {
        match metal_texture(texture) {
            Some(texture) => self.encode(buffer, offset, native::ShaderArgumentResource::Texture(texture.metal().clone()), slot),
            _ => Err(fail(ARGUMENT_OP, ErrorKind::InvalidArgument, "texture graph is incomplete")),
        }
    }
    fn argument_sampler(&self, buffer: &dyn DriverResource, offset: i64, slot: i64, sampler: &dyn DriverSampler) -> Result<(), Error> {
        match sampler.as_any().downcast_ref::<MetalSampler>() {
            Some(sampler) => self.encode(buffer, offset, native::ShaderArgumentResource::Sampler(sampler.value.metal().clone()), slot),
            None => Err(fail(ARGUMENT_OP, ErrorKind::InvalidArgument, "sampler graph is incomplete")),
        }
    }
    fn destroy_argument(&self) -> Result<(), Error> {
        self.encoder.borrow_mut().destroy()
    }
}

/// The Metal pipeline behind a portable one.
pub(crate) fn metal_pipeline(pipeline: &dyn DriverPipeline) -> Option<&Pipeline> {
    pipeline.as_any().downcast_ref::<MetalPipeline>().map(|p| &p.pipeline)
}

fn create_argument(pipeline: &dyn DriverPipeline, stage: ShaderStage, index: ogpu_core::validation::AdmittedSlot) -> Result<Box<dyn DriverArgument>, Error> {
    let Some(pipeline) = metal_pipeline(pipeline).cloned() else {
        return Err(fail(ARGUMENT_OP, ErrorKind::InvalidArgument, "pipeline graph is incomplete"));
    };
    if stage == ShaderStage::Vertex {
        return Err(fail(ARGUMENT_OP, ErrorKind::Unsupported, "argument encoders are exposed for fragment functions"));
    }
    let encoder = RefCell::new(pipeline.argument_encoder(index)?);
    let (length, alignment) = (encoder.borrow().encoded_length() as i64, encoder.borrow().alignment() as i64);
    Ok(Box::new(MetalArgument { pipeline, index, encoder, length, alignment }))
}

struct AccelRecorder {
    context: Rc<CommandContext>,
    encoder: native::AccelerationEncoder,
}

fn accel_encoder(context: &Rc<CommandContext>) -> Result<Box<dyn DriverAccelEncoder>, Error> {
    let encoder = native::AccelerationEncoder::create(&context.cb())?;
    *context.open_encoder.borrow_mut() = Some(OpenEncoder::Accel(encoder.clone()));
    Ok(Box::new(AccelRecorder { context: context.clone(), encoder }))
}

impl DriverAccelEncoder for AccelRecorder {
    fn build(&self, accel: &dyn DriverAccel, scratch: &dyn DriverResource, scratch_offset: i64) -> Result<(), Error> {
        let c = &self.context;
        let structure = c.find_accel(accel)?;
        let scratch = c.find_buffer(scratch)?;
        c.keep_accel(structure)?;
        c.keep_buffer(scratch)?;
        structure.encode_build(&self.encoder, scratch, scratch_offset)
    }
    fn compact(&self, src: &dyn DriverAccel, dst: &dyn DriverAccel) -> Result<(), Error> {
        let c = &self.context;
        let (src, dst) = (c.find_accel(src)?, c.find_accel(dst)?);
        c.keep_accel(src)?;
        c.keep_accel(dst)?;
        Acceleration::encode_compact(&self.encoder, src, dst)
    }
    fn write_compacted_size(&self, accel: &dyn DriverAccel, dst: &dyn DriverResource, output: ogpu_core::validation::AdmittedCompactedSize) -> Result<(), Error> {
        let c = &self.context;
        let structure = c.find_accel(accel)?;
        let destination = c.find_buffer(dst)?;
        c.keep_accel(structure)?;
        c.keep_buffer(destination)?;
        structure.encode_compacted_size(&self.encoder, destination, output)
    }
    fn refit(&self, accel: &dyn DriverAccel, descriptor: &DriverAccelDescriptor, scratch: &dyn DriverResource, scratch_offset: i64) -> Result<(), Error> {
        let c = &self.context;
        let structure = c.find_accel(accel)?;
        let scratch = c.find_buffer(scratch)?;
        c.keep_accel(structure)?;
        c.keep_buffer(scratch)?;
        let resolve = |resource: &dyn DriverResource| -> Result<Buffer, Error> {
            let b = c.find_buffer(resource)?;
            c.keep_buffer(b)?;
            Ok(b.clone())
        };
        structure.encode_refit(&self.encoder, descriptor, &resolve, scratch, scratch_offset)
    }
    fn end_accel(&self) -> Result<(), Error> {
        *self.context.open_encoder.borrow_mut() = None;
        self.encoder.end_encoding()
    }
}

struct MetalCommands {
    queue: Queue,
    active: Rc<Vec<PendingPresentation>>,
    context: Option<Rc<CommandContext>>,
    spare: Rc<Dev>,
    frame_serial: u64,
}

impl Drop for MetalCommands {
    fn drop(&mut self) {
        let Some(ctx) = self.context.take() else { return };
        // Always drop the CB Arc (RefCell): a reusable Render may still hold this Rc.
        *ctx.native.borrow_mut() = None;
        *ctx.open_encoder.borrow_mut() = None;
        {
            let mut retained = ctx.retained.borrow_mut();
            retained.clear();
            retained.reserve(16);
        }
        if Rc::strong_count(&ctx) != 1 { return; }
        if self.spare.ctx_spare.borrow().len() < 2 {
            self.spare.ctx_spare.borrow_mut().push(ctx);
        }
    }
}

impl MetalCommands {
    fn ctx(&self) -> &Rc<CommandContext> { self.context.as_ref().expect("commands context") }
    fn release_native(&mut self) {
        let Some(ctx) = self.context.as_ref() else { return };
        *ctx.native.borrow_mut() = None;
        *ctx.open_encoder.borrow_mut() = None;
        let mut retained = ctx.retained.borrow_mut();
        retained.clear();
        retained.reserve(16);
    }
}

impl DriverCommands for MetalCommands {
    /// The app's next command buffer, in this adopted one's objects: rebound, its retained resources let go, a new token.
    fn readopt(&mut self, native: ogpu_core::backend::NativeCommands) -> Result<bool, Error> {
        let context = self.ctx();
        if native.mtl_command_buffer.is_null() || context.open_encoder.borrow().is_some() { return Ok(false); }
        context.cb().readopt(native.mtl_command_buffer)?;
        {
            let mut retained = context.retained.borrow_mut();
            retained.clear();
            retained.reserve(16);
        }
        context.commands_token.set(context.tables.token());
        self.frame_serial = native.frame_serial;
        Ok(true)
    }
    fn compute_encoder(&self) -> Result<Box<dyn DriverComputeEncoder>, Error> {
        let context = self.ctx();
        context.cb().end_texture_uploads();
        compute_encoder::create(context)
    }
    fn accel_encoder(&self) -> Result<Box<dyn DriverAccelEncoder>, Error> {
        let context = self.ctx();
        context.cb().end_texture_uploads();
        accel_encoder(context)
    }
    fn blit_encoder(&self) -> Result<Box<dyn DriverBlitEncoder>, Error> {
        let context = self.ctx();
        context.cb().end_texture_uploads();
        blit_encoder::create(context)
    }
    fn render_encoder(&self, target: &DriverRenderTarget) -> Result<Box<dyn DriverRenderEncoder>, Error> {
        let context = self.ctx();
        context.cb().end_texture_uploads();
        render_encoder::create(context, &self.queue, target)
    }
    fn settle(&mut self) { self.ctx().cb().end_texture_uploads(); }
    fn write_texture(&self, texture: &dyn DriverResource, write: &TextureRead, bytes: &[u8]) -> Result<(), Error> {
        let context = self.ctx();
        if context.open_encoder.borrow().is_some() {
            return Err(fail(context.operation, ErrorKind::InvalidState, "texture uploads require commands outside an encoder"));
        }
        context.cb().write_texture(context.find_texture(texture)?.metal(), write, bytes)
    }
    fn commit(&self) -> Result<Receipt, Error> {
        let context = self.ctx();
        // `submit_native` appends out of this Vec and leaves its capacity for the next encode.
        let mut retained = context.retained.borrow_mut();
        self.queue.submit_native(&context.cb(), &mut retained).map(|receipt| Receipt { epoch: receipt.epoch })
    }
    fn commit_present(&self, source: &dyn DriverResource, frame: DriverFrame) -> Result<Receipt, Error> {
        let context = self.ctx();
        let source = context.find_texture(source)?;
        let Some(AcquiredFrame { surface, frame: native_frame }) = frame.0.downcast_ref::<AcquiredFrame>() else {
            return Err(fail(context.operation, ErrorKind::InvalidState, "frame is not this driver's"));
        };
        let Some(pending) = self.active.iter().find(|p| p.available()) else {
            return Err(fail(context.operation, ErrorKind::Capacity, "bounded presentation slots are all in flight"));
        };
        pending.prepare_present(surface, native_frame, source)?;
        if let Err(e) = pending.presentation_encoder(&context.cb()) {
            pending.rollback_present();
            return Err(e);
        }
        let mut retained = context.retained.borrow_mut();
        match self.queue.submit_native(&context.cb(), &mut retained) {
            Err(e) => {
                drop(retained);
                pending.rollback_present();
                Err(e)
            }
            Ok(receipt) => {
                drop(retained);
                pending.commit_present(receipt.epoch);
                Ok(Receipt { epoch: receipt.epoch })
            }
        }
    }
    fn abandon(&self) -> Result<(), Error> {
        let context = self.ctx();
        let open = context.open_encoder.borrow_mut().take();
        if let Some(open) = open {
            open.end();
        }
        context.retained.borrow_mut().clear();
        // Destroyed buffers are not returned to ctx_spare (Drop sees native already taken).
        let Some(native) = context.native.borrow_mut().take() else {
            return Ok(());
        };
        native.destroy()
    }
    fn native_commands(&self) -> Result<ogpu_core::backend::NativeCommands, Error> {
        Ok(ogpu_core::backend::NativeCommands { size: std::mem::size_of::<ogpu_core::backend::NativeCommands>() as u32,
            mtl_command_buffer: self.ctx().cb().native_ptr()?, frame_serial: self.frame_serial, ..Default::default() })
    }
    fn adopt_render_encoder(&self, native: ogpu_core::backend::NativePass, _target: &DriverRenderTarget) -> Result<Box<dyn DriverRenderEncoder>, Error> {
        let context = self.ctx();
        context.cb().end_texture_uploads();
        render_encoder::adopt(context, &self.queue, native)
    }
    fn rebegin(&mut self) -> Result<(), Error> {
        let native = self.queue.obtain_command_buffer()?;
        let ctx = self.ctx();
        // Shared with a reusable Render: RefCell renews the CB in place (no fresh context).
        *ctx.native.borrow_mut() = Some(native);
        ctx.commands_token.set(self.spare.t.token());
        *ctx.open_encoder.borrow_mut() = None;
        {
            let mut retained = ctx.retained.borrow_mut();
            retained.clear();
            retained.reserve(16);
        }
        self.frame_serial = 0;
        Ok(())
    }
    fn spent(&mut self) {
        self.release_native();
    }
}

fn begin_commands(dev: &Rc<Dev>, queue: &Queue, active: &Rc<Vec<PendingPresentation>>) -> Result<Box<dyn DriverCommands>, Error> {
    let operation = "Ogpu_metal.Backend.begin_commands";
    let native = queue.obtain_command_buffer()?;
    let context = match dev.ctx_spare.borrow_mut().pop() {
        Some(mut ctx) if Rc::strong_count(&ctx) == 1 => {
            {
                let c = Rc::get_mut(&mut ctx).expect("unique spare context");
                c.operation = operation;
                *c.native.get_mut() = Some(native);
                c.commands_token.set(dev.t.token());
                *c.open_encoder.get_mut() = None;
                let retained = c.retained.get_mut();
                retained.clear();
                retained.reserve(16);
            }
            ctx
        }
        Some(_) | None => Rc::new(CommandContext {
            operation,
            device: dev.device.clone(),
            native: RefCell::new(Some(native)),
            tables: dev.t.clone(),
            commands_token: std::cell::Cell::new(dev.t.token()),
            open_encoder: RefCell::new(None),
            // Sized up front (here and in the native command buffer) so binding a pass's resources does not
            // reallocate mid-encode; pxui_render asserts an allocation-free draw.
            retained: RefCell::new(Vec::with_capacity(16)),
        }),
    };
    Ok(Box::new(MetalCommands {
        queue: queue.clone(),
        active: active.clone(),
        context: Some(context),
        spare: dev.clone(),
        frame_serial: 0,
    }))
}

/// What a compute recording keeps alive. Field order: the indirect command buffer lets go of its native
/// objects before the wrappers below release them.
pub struct RecordingParts {
    native: native::indirect::ComputeRecording,
    _constants: Option<native::Buffer>,
    _buffers: Vec<Buffer>,
    _pipelines: Vec<Pipeline>,
}

/// A compute pass recorded once into an indirect command buffer and submitted again each frame.
struct MetalComputeRecording {
    parts: Rc<RecordingParts>,
    queue: Queue,
    /// Hands `parts` to each submission; keeps its capacity, so a replay allocates nothing.
    retained: RefCell<Vec<queue::Retained>>,
}

impl DriverComputeRecording for MetalComputeRecording {
    fn submit(&self) -> Result<Receipt, Error> {
        let command = self.queue.obtain_command_buffer()?;
        if let Err(failure) = command.replay_compute(&self.parts.native) {
            let _ = command.destroy();
            return Err(failure);
        }
        let mut retained = self.retained.borrow_mut();
        retained.push(queue::Retained::Recording(self.parts.clone()));
        match self.queue.submit_native(&command, &mut retained) {
            Ok(receipt) => Ok(Receipt { epoch: receipt.epoch }),
            Err(failure) => {
                retained.clear();
                let _ = command.destroy();
                Err(failure)
            }
        }
    }
}

fn record_compute(dev: &Dev, queue: &Queue, commands: &[DriverComputeCommand]) -> Result<Box<dyn DriverComputeRecording>, Error> {
    const OP: &str = "Ogpu_metal.Backend.record_compute";
    use native::indirect::{ComputeBinding, ComputeRecordingBuilder};
    let size = |t: &(i64, i64, i64)| [t.0 as u64, t.1 as u64, t.2 as u64];
    // Indirect compute commands bind buffers only: constants go into one shared buffer, 256-byte aligned.
    let (mut slots, mut dispatches, mut constants) = (0, 0, 0u64);
    for command in commands {
        match command {
            DriverComputeCommand::Buffer { slot, .. } => slots = slots.max(*slot as usize + 1),
            DriverComputeCommand::Bytes(slot, bytes) => {
                slots = slots.max(*slot as usize + 1);
                constants += (bytes.len() as u64).next_multiple_of(256);
            }
            DriverComputeCommand::Dispatch(..) => dispatches += 1,
            DriverComputeCommand::Pipeline(_) | DriverComputeCommand::Indirect { .. } => {}
        }
    }
    if slots > 31 { return Err(fail(OP, ErrorKind::Unsupported, "indirect compute commands bind at most 31 buffers")); }
    let constant_buffer = if constants == 0 { None } else {
        let profile = buffer::Memory::Shared.profile(ogpu_core::types::BufferDescriptor {
            label: Some("ogpu-metal-recorded-constants".to_owned()), size: constants as i64, usage: vec![ogpu_core::types::BufferUsage::Storage],
        });
        Some(native::Buffer::create(dev.device.metal(), &ogpu_core::validation::admit_buffer(&dev.device.capabilities(), profile)?)?)
    };
    let mut builder = ComputeRecordingBuilder::new(dev.device.metal(), dispatches.max(1), slots.max(1))?;
    let mut bound: Vec<Option<(native::Buffer, u64)>> = vec![None; slots];
    let bindings = |bound: &[Option<(native::Buffer, u64)>]| -> Vec<ComputeBinding> {
        bound.iter().enumerate().filter_map(|(slot, binding)| {
            binding.as_ref().map(|(buffer, offset)| ComputeBinding { slot, offset: *offset, buffer: buffer.clone() })
        }).collect()
    };
    let (mut pipeline, mut written) = (None, 0u64);
    let (mut buffers, mut pipelines) = (Vec::new(), Vec::new());
    let incomplete = || fail(OP, ErrorKind::InvalidArgument, "compute recording names a resource of another driver");
    for command in commands {
        match command {
            DriverComputeCommand::Pipeline(driver) => {
                let value = metal_pipeline(&**driver).ok_or_else(incomplete)?;
                let Native::Compute(compute) = value.native() else { return Err(incomplete()) };
                pipeline = Some(compute.clone());
                pipelines.push(value.clone());
            }
            DriverComputeCommand::Buffer { slot, resource, offset, .. } => {
                let value = metal_buffer(&**resource).ok_or_else(incomplete)?;
                bound[*slot as usize] = Some((value.metal().clone(), *offset as u64));
                buffers.push(value.clone());
            }
            DriverComputeCommand::Bytes(slot, bytes) => {
                let constants = constant_buffer.as_ref().expect("constants were counted");
                constants.write_bytes(written, bytes)?;
                bound[*slot as usize] = Some((constants.clone(), written));
                written += (bytes.len() as u64).next_multiple_of(256);
            }
            DriverComputeCommand::Dispatch(threads, group) => {
                builder.dispatch(pipeline.as_ref().ok_or_else(incomplete)?, &bindings(&bound), size(threads), size(group))?;
            }
            DriverComputeCommand::Indirect { arguments, offset, group } => {
                let value = metal_buffer(&**arguments).ok_or_else(incomplete)?;
                builder.dispatch_indirect(pipeline.as_ref().ok_or_else(incomplete)?, &bindings(&bound), value.metal(), *offset as u64, size(group))?;
                buffers.push(value.clone());
            }
        }
    }
    let parts = RecordingParts { native: builder.finish()?, _constants: constant_buffer, _buffers: buffers, _pipelines: pipelines };
    Ok(Box::new(MetalComputeRecording { parts: Rc::new(parts), queue: queue.clone(), retained: RefCell::new(Vec::with_capacity(1)) }))
}

struct MetalQueue {
    dev: Rc<Dev>,
    queue: Queue,
    active: Rc<Vec<PendingPresentation>>,
}

impl DriverQueue for MetalQueue {
    fn complete_through(&self, epoch: i64) -> Result<(), Error> {
        let waited = self.queue.wait_through(epoch);
        surface::complete_presentations_through(&self.active, epoch);
        self.dev.commit_completed(waited)
    }
    fn poll_through(&self, epoch: i64) -> Result<bool, Error> {
        if self.queue.poll_through(epoch)? {
            surface::complete_presentations_through(&self.active, epoch);
            self.dev.commit_completed(Ok(())).map(|()| true)
        } else {
            Ok(false)
        }
    }
    fn begin_commands(&self) -> Result<Box<dyn DriverCommands>, Error> {
        begin_commands(&self.dev, &self.queue, &self.active)
    }
    fn record_compute(&self, commands: &[DriverComputeCommand]) -> Result<Box<dyn DriverComputeRecording>, Error> {
        record_compute(&self.dev, &self.queue, commands)
    }
    fn adopt_commands(&self, native: ogpu_core::backend::NativeCommands) -> Result<Box<dyn DriverCommands>, Error> {
        if native.size < std::mem::size_of::<ogpu_core::backend::NativeCommands>() as u32 || native.mtl_command_buffer.is_null() {
            return Err(fail("Ogpu_metal.Backend.adopt_commands", ErrorKind::InvalidArgument, "invalid native command buffer descriptor"));
        }
        let command = native::CommandBuffer::adopt_raw(self.queue.metal(), native.mtl_command_buffer)?;
        let context = Rc::new(CommandContext { operation: "Ogpu_metal.Backend.adopt_commands", device: self.dev.device.clone(), native: RefCell::new(Some(command)),
            tables: self.dev.t.clone(), commands_token: std::cell::Cell::new(self.dev.t.token()), open_encoder: RefCell::new(None), retained: RefCell::new(Vec::with_capacity(16)) });
        Ok(Box::new(MetalCommands { queue: self.queue.clone(), active: self.active.clone(), context: Some(context), spare: self.dev.clone(), frame_serial: native.frame_serial }))
    }
    fn retire(&self, _completed: u64) -> Result<(), Error> { Ok(()) }
    fn gpu_duration(&self, epoch: i64) -> Option<f64> {
        self.queue.gpu_duration(epoch)
    }
    fn destroy_queue(&self) -> Result<(), Error> {
        if !self.active.iter().all(|p| p.available()) {
            return Err(fail("Ogpu_metal.Backend.destroy_queue", ErrorKind::InvalidState, "queue has presentations in flight"));
        }
        self.dev.ctx_spare.borrow_mut().clear();
        self.queue.destroy()?;
        surface::clear_pending_presentations(&self.active);
        self.dev.queues.set(self.dev.queues.get() - 1);
        match self.dev.take_cleanup_error() {
            None => Ok(()),
            Some(e) => Err(e),
        }
    }
}

fn create_queue(dev: &Rc<Dev>) -> Result<Box<dyn DriverQueue>, Error> {
    let queue = queue::create(&dev.device)?;
    let active: Rc<Vec<PendingPresentation>> = Rc::new((0..PENDING_PRESENTATION_CAPACITY).map(|_| surface::create_pending_presentation()).collect());
    dev.queues.set(dev.queues.get() + 1);
    Ok(Box::new(MetalQueue { dev: dev.clone(), queue, active }))
}

/// What a frame carries from acquire to present or discard.
struct AcquiredFrame {
    surface: Surface,
    frame: Frame,
}

struct MetalSurface {
    value: Surface,
}

impl DriverSurface for MetalSurface {
    fn configure(&self, configuration: &ogpu_core::surface::AdmittedConfiguration) -> Result<(), Error> {
        self.value.configure(configuration)
    }
    fn acquire_sync(&self) -> Result<DriverAcquire, Error> {
        match self.value.acquire()? {
            Acquire::Timeout => Ok(DriverAcquire::Timeout),
            Acquire::Occluded => Ok(DriverAcquire::Occluded),
            Acquire::DeviceLost => Ok(DriverAcquire::DeviceLost),
            Acquire::Acquired(frame) => {
                Ok(DriverAcquire::Acquired(DriverFrame(Rc::new(AcquiredFrame { surface: self.value.clone(), frame }))))
            }
        }
    }
    fn discard(&self, frame: DriverFrame) -> Result<(), Error> {
        let Some(acquired) = frame.0.downcast_ref::<AcquiredFrame>() else {
            return Err(fail("Ogpu_metal.Backend.surface", ErrorKind::InvalidState, "frame is not this driver's"));
        };
        self.value.discard(&acquired.frame)
    }
    fn destroy_surface(&self) -> Result<(), Error> {
        if self.value.in_flight_presentations() != 0 {
            Err(fail("Ogpu_metal.Backend.destroy_surface", ErrorKind::InvalidState, "surface has presentations in flight"))
        } else {
            self.value.destroy();
            self.value.release_layer();
            Ok(())
        }
    }
}

fn create_surface(dev: &Rc<Dev>, configuration: &ogpu_core::surface::AdmittedConfiguration) -> Result<Box<dyn DriverSurface>, Error> {
    const OP: &str = "Ogpu_metal.Backend.create_surface";
    let Some(token) = &configuration.layer else {
        return Err(fail(OP, ErrorKind::Unsupported, "surface needs a native layer token"));
    };
    let layer = native::Surface::adopt_borrowed(
            dev.device.metal(),
            token,
            token.owner_id(),
            token.generation(),
            configuration.layer_profile(true)?,
        )?;
    let value = surface::create(&dev.device, layer)?;
    Ok(Box::new(MetalSurface { value }))
}

fn destroy_device(dev: &Rc<Dev>) -> Result<(), Error> {
    if dev.queues.get() != 0 {
        return Err(fail("Ogpu_metal.Backend.destroy_device", ErrorKind::InvalidState, "device has active queues"));
    }
    dev.ctx_spare.borrow_mut().clear();
    if let Some(queue) = dev.adopted_queue.borrow_mut().take() { queue.destroy()?; }
    for (_, state) in std::mem::take(&mut *dev.t.depth_states.borrow_mut()) {
        dev.record_cleanup(state.destroy().err());
    }
    let destroyed = if dev.device_live.get() { dev.device.destroy() } else { Ok(()) };
    if destroyed.is_ok() {
        dev.device_live.set(false);
    }
    let cleanup = dev.take_cleanup_error();
    match (destroyed, cleanup) {
        (Err(e), _) => Err(e),
        (Ok(()), Some(e)) => Err(e),
        (Ok(()), None) => Ok(()),
    }
}

fn metal_allocated(device: &Device) -> i64 {
    device.metal().current_allocated_size().map(|n| n as i64).unwrap_or(0)
}
fn metal_working_set(device: &Device) -> i64 {
    device.metal().recommended_max_working_set_size().map(|n| n as i64).unwrap_or(0)
}

struct MetalDevice {
    dev: Rc<Dev>,
    handle: handle::Device,
    caps: Caps,
    mtl_device: *mut std::ffi::c_void,
}

impl DriverDevice for MetalDevice {
    fn device_handle(&self) -> handle::Device {
        self.handle.clone()
    }
    fn capabilities(&self) -> Caps {
        self.caps
    }
    fn native(&self) -> Result<ogpu_core::backend::NativeDevice, Error> {
        if self.dev.adopted_queue.borrow().is_none() {
            *self.dev.adopted_queue.borrow_mut() = Some(queue::create(&self.dev.device)?);
        }
        let mut native = ogpu_core::backend::NativeDevice::default();
        native.size = std::mem::size_of::<ogpu_core::backend::NativeDevice>() as u32;
        native.backend = ogpu_core::backend::NATIVE_METAL;
        native.device = self.dev.number;
        native.mtl_device = self.mtl_device;
        if let Some(queue) = self.dev.adopted_queue.borrow().as_ref() {
            native.queue = queue.metal().native_ptr()?;
        }
        Ok(native)
    }
    fn wrap_texture(&self, native: ogpu_core::backend::NativeTexture) -> Result<Box<dyn DriverResource>, Error> {
        if native.size < std::mem::size_of::<ogpu_core::backend::NativeTexture>() as u32 || native.mtl_texture.is_null() || native.width == 0 || native.height == 0 {
            return Err(fail("Ogpu_metal.Backend.wrap_texture", ErrorKind::InvalidArgument, "invalid native Metal texture descriptor"));
        }
        let (from, own) = (native.vk_image_view, self.dev.number);
        if from == ogpu_core::backend::NO_DEVICE || !from.is_null() && !own.is_null() && from != own {
            return Err(fail("Ogpu_metal.Backend.wrap_texture", ErrorKind::CrossDevice, "native texture belongs to another device"));
        }
        let format = match native.format {
            0 => ogpu_core::types::TextureFormat::R8Unorm, 1 => ogpu_core::types::TextureFormat::Rgba8Unorm,
            2 => ogpu_core::types::TextureFormat::Bgra8Unorm, 3 => ogpu_core::types::TextureFormat::Bgra8UnormSrgb,
            4 => ogpu_core::types::TextureFormat::Rgba16Float, 5 => ogpu_core::types::TextureFormat::Rgba32Float,
            7 => ogpu_core::types::TextureFormat::R16Float, 8 => ogpu_core::types::TextureFormat::Rg16Float, 9 => ogpu_core::types::TextureFormat::R32Float,
            10 => ogpu_core::types::TextureFormat::Rg8Unorm,
            11 => ogpu_core::types::TextureFormat::Rgb10a2Unorm, 12 => ogpu_core::types::TextureFormat::Bgr10a2Unorm, 13 => ogpu_core::types::TextureFormat::R16Unorm, 14 => ogpu_core::types::TextureFormat::Rg16Unorm,
            _ => return Err(fail("Ogpu_metal.Backend.wrap_texture", ErrorKind::InvalidArgument, "unsupported native texture format")),
        };
        let descriptor = ogpu_core::types::TextureDescriptor { label: None, width: native.width as i64, height: native.height as i64, depth: 1,
            mip_levels: 1, sample_count: 1, format, usage: vec![ogpu_core::types::TextureUsage::TextureBinding] };
        let admitted = ogpu_core::validation::admit_texture(&self.caps,ogpu_core::validation::TextureProfile::ordinary(&self.caps,descriptor,false,false))?;
        let value = native::Texture::adopt_raw(self.dev.device.metal(), native.mtl_texture, admitted)?;
        let id = self.dev.t.token();
        Ok(Box::new(MetalTexture { number: self.dev.number, value: Texture::from_native(self.dev.device.clone(), value), id }))
    }
    fn allocated_size(&self) -> i64 {
        metal_allocated(&self.dev.device)
    }
    fn recommended_working_set(&self) -> i64 {
        metal_working_set(&self.dev.device)
    }
    fn create_buffer(&self, descriptor: &AdmittedBuffer) -> Result<Box<dyn DriverResource>, Error> {
        create_buffer(&self.dev, descriptor)
    }
    fn create_mapped_buffer(&self, descriptor: &AdmittedBuffer) -> Result<DriverMapped, Error> {
        create_mapped_buffer(&self.dev, descriptor)
    }
    fn create_texture(&self, descriptor: &AdmittedTexture) -> Result<Box<dyn DriverResource>, Error> {
        create_texture(&self.dev, descriptor)
    }
    fn create_library(&self, shader: &Shader) -> Result<Box<dyn DriverLibrary>, Error> {
        create_library(&self.dev, shader)
    }
    fn warm_library(&self, shader: &Shader) -> Option<ogpu_core::backend::Warm> {
        warm_library(&self.dev, shader)
    }
    fn create_accel(&self, descriptor: &DriverAccelDescriptor) -> Result<Box<dyn DriverAccel>, Error> {
        create_accel(&self.dev, descriptor)
    }
    fn instance_layout(&self, kind: InstanceKind) -> Vec<i64> {
        instance_layout(kind)
    }
    fn create_sampler(&self, descriptor: &ogpu_core::validation::AdmittedSampler) -> Result<Box<dyn DriverSampler>, Error> {
        create_sampler(&self.dev, descriptor)
    }
    fn create_render_pipeline(&self, options: RenderPipelineOptions, descriptor: &RenderDescriptor, admitted: &ogpu_core::pipeline::AdmittedRenderPipeline) -> Result<Box<dyn DriverPipeline>, Error> {
        create_render_pipeline(&self.dev, options, descriptor, admitted)
    }
    fn create_icb(&self, profile: &ogpu_core::validation::AdmittedIcb) -> Result<Box<dyn DriverIcb>, Error> {
        create_icb(&self.dev, profile)
    }
    fn create_argument(&self, pipeline: &dyn DriverPipeline, stage: ShaderStage, index: ogpu_core::validation::AdmittedSlot) -> Result<Box<dyn DriverArgument>, Error> {
        create_argument(pipeline, stage, index)
    }
    fn create_queue(&self) -> Result<Box<dyn DriverQueue>, Error> {
        if let Some(queue) = self.dev.adopted_queue.borrow_mut().take() {
            let active: Rc<Vec<PendingPresentation>> = Rc::new((0..PENDING_PRESENTATION_CAPACITY).map(|_| surface::create_pending_presentation()).collect());
            self.dev.queues.set(self.dev.queues.get() + 1);
            Ok(Box::new(MetalQueue { dev: self.dev.clone(), queue, active }))
        } else { create_queue(&self.dev) }
    }
    fn create_surface(&self, configuration: &ogpu_core::surface::AdmittedConfiguration) -> Result<Box<dyn DriverSurface>, Error> {
        create_surface(&self.dev, configuration)
    }
    fn destroy_device(&self) -> Result<(), Error> {
        destroy_device(&self.dev)
    }
}

struct MetalDriver {
    device_live: Rc<Cell<bool>>,
    adopted: RefCell<Option<AdoptedDevice>>,
}

struct OwnerLease { token: *mut std::ffi::c_void, release: extern "C" fn(*mut std::ffi::c_void) }
impl Drop for OwnerLease { fn drop(&mut self) { if !self.token.is_null() { (self.release)(std::mem::replace(&mut self.token, std::ptr::null_mut())); } } }
struct AdoptedDevice { descriptor: ogpu_core::backend::NativeDevice, owner: OwnerLease }

impl Driver for MetalDriver {
    fn create_device(&self) -> Result<Box<dyn DriverDevice>, Error> {
        let device_live = &self.device_live;
        if device_live.get() {
            return Err(fail("Ogpu_metal.Backend.create_device", ErrorKind::InvalidState, "adapter already owns a live device"));
        }
        if let Some(adopted) = self.adopted.borrow_mut().take() {
            let native_device = Device::adopt_raw(adopted.descriptor.mtl_device)?;
            let queue = queue::adopt_raw(&native_device, adopted.descriptor.queue)?;
            let handle = native_device.handle().clone();
            let caps = native_device.capabilities();
            device_live.set(true);
            let dev = Rc::new(Dev { device: native_device, number: adopted.descriptor.device, t: Rc::new(Tables::new()), queues: Cell::new(0), cleanup_error: RefCell::new(None), device_live: device_live.clone(), adopted_queue: RefCell::new(Some(queue)), ctx_spare: RefCell::new(Vec::with_capacity(2)), _owner: Some(adopted.owner) });
            if let Err(e) = dev.t.create_depth_states(&dev.device) { let _ = destroy_device(&dev); return Err(e); }
            return Ok(Box::new(MetalDevice { dev, handle, caps, mtl_device: adopted.descriptor.mtl_device }));
        }
        let device = Device::system_default()?;
        device_live.set(true);
        let handle = device.handle().clone();
        let caps = device.capabilities();
        let dev = Rc::new(Dev {
            device,
            number: std::ptr::without_provenance_mut(handle::device_id(&handle) as usize),
            t: Rc::new(Tables::new()),
            queues: Cell::new(0),
            cleanup_error: RefCell::new(None),
            device_live: device_live.clone(),
            adopted_queue: RefCell::new(None),
            ctx_spare: RefCell::new(Vec::with_capacity(2)),
            _owner: None,
        });
        if let Err(e) = dev.t.create_depth_states(&dev.device) {
            let _ = destroy_device(&dev);
            return Err(e);
        }
        let mtl_device = dev.device.metal().native_ptr()?;
        Ok(Box::new(MetalDevice { dev, handle, caps, mtl_device }))
    }
}

pub fn create() -> Box<dyn Driver> {
    Box::new(MetalDriver { device_live: Rc::new(Cell::new(false)), adopted: RefCell::new(None) })
}

pub fn adopt(mut descriptor: ogpu_core::backend::NativeDevice) -> Result<Box<dyn Driver>, Error> {
    let token = std::mem::replace(&mut descriptor.owner_token, std::ptr::null_mut());
    let release = descriptor.release_owner.take();
    let Some(release) = release else { return Err(fail("Ogpu_metal.Backend.adopt", ErrorKind::InvalidArgument, "native owner release callback is missing")); };
    let owner = OwnerLease { token, release };
    if descriptor.size < std::mem::size_of::<ogpu_core::backend::NativeDevice>() as u32
        || descriptor.backend != ogpu_core::backend::NATIVE_METAL || descriptor.mtl_device.is_null() || descriptor.queue.is_null() || owner.token.is_null() {
        return Err(fail("Ogpu_metal.Backend.adopt", ErrorKind::InvalidArgument, "invalid native Metal device descriptor"));
    }
    Ok(Box::new(MetalDriver { device_live: Rc::new(Cell::new(false)), adopted: RefCell::new(Some(AdoptedDevice { descriptor, owner })) }))
}

/// Native handles still alive on this thread (the release queue drained first).
pub fn live_handles() -> i64 {
    match (native::release_queue::drain(), native::release_queue::stats()) {
        (Ok(_), Ok(stats)) => stats.live_handles as i64,
        _ => unreachable!("the release queue answers on the thread that owns the Metal handles"),
    }
}
