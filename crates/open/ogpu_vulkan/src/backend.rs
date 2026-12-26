//! OGPU's driver records over the Vulkan bridge. Tokens name native objects; the checks live in
//! `ogpu_core::backend`, as for Metal.
use ogpu_core::acceleration::{AdmittedBuild,BuildGeometry,BuildLayout};
use ogpu_core::validation::{AdmittedBuffer, AdmittedTexture, TextureRead, TextureReadInto, StorageMode, TextureProfile};
// NaN-propagating, signed-zero-aware min/max (the extent maths must not depend on operand order).
fn omin(x: f64, y: f64) -> f64 {
    if x.is_nan() || y.is_nan() { return f64::NAN; }
    if x == 0.0 && y == 0.0 { return if x.is_sign_negative() { x } else { y }; }
    if x < y { x } else { y }
}
fn omax(x: f64, y: f64) -> f64 {
    if x.is_nan() || y.is_nan() { return f64::NAN; }
    if x == 0.0 && y == 0.0 { return if x.is_sign_negative() { y } else { x }; }
    if x > y { x } else { y }
}
use ogpu_core::{
    backend::{
        DepthState, Driver, DriverAccel, DriverAccelDescriptor, DriverAccelEncoder, DriverAcquire, DriverArgument,
        DriverBatchDraw, DriverBlitEncoder, DriverCommands, DriverComputeCommand, DriverComputeEncoder, DriverComputeRecording, DriverDevice, DriverFrame,
        DriverIcb, DriverLibrary, DriverMapped, DriverMapping, DriverPipeline, DriverQueue,
        DriverRenderEncoder, DriverRenderTarget, DriverResource, DriverSampler, DriverSurface,
        InstanceKind, NativeCommands, NativeDevice, NativePass, NativeTexture, NATIVE_VULKAN, Receipt, RenderPipelineOptions, ShaderStage, Token, Warm, Winding,
    },
    caps::Caps,
    error::{self, Error, ErrorKind},
    handle,
    pipeline::{Blend, ColorFormat, DepthFormat, RenderDescriptor},
    render_pass::{Comparison, Cull, IndexType, Load, Primitive, Rect, Store},
    shader::{self, Binding as ShaderBinding, BindingKind, Shader},
    surface::{Configuration, PresentMode},
    types::{
        self, AddressMode, BufferDescriptor, BufferUsage, Memory, MipFilter, SamplerFilter,
    },
};
use std::{
    cell::{Cell, Ref, RefCell},
    collections::HashMap,
    ffi::c_void,
    rc::Rc,
};
use crate::vulkan as vk;
pub use vk::Cache;

thread_local! {
    static LIVE: Cell<i64> = const { Cell::new(0) };
}

fn live_add(n: i64) {
    LIVE.with(|live| live.set(live.get() + n));
}

pub fn live_handles() -> i64 {
    LIVE.with(Cell::get)
}

fn fail(op: &str, kind: ErrorKind, text: &str) -> Error {
    error::make(op, kind, text)
}

/// Every Vulkan failure becomes an Ogpu error here, and nowhere else.
pub(crate) fn of_vk(op: &str, failure: vk::Error) -> Error {
    match failure.kind {
        vk::ErrorKind::NoAdapter => error::make(op, ErrorKind::NoAdapter, "no Vulkan 1.3 device"),
        vk::ErrorKind::Unsupported(message) => error::make(op, ErrorKind::Unsupported, message),
        vk::ErrorKind::DeviceLost => error::make(op, ErrorKind::DeviceLost, "VK_ERROR_DEVICE_LOST"),
        vk::ErrorKind::OutOfDeviceMemory => error::make(op, ErrorKind::Capacity, "VK_ERROR_OUT_OF_DEVICE_MEMORY"),
        vk::ErrorKind::OutOfHostMemory => error::make(op, ErrorKind::Capacity, "VK_ERROR_OUT_OF_HOST_MEMORY"),
        vk::ErrorKind::InvalidInput(text) => error::make(op, ErrorKind::InvalidArgument, text),
        vk::ErrorKind::InvalidHandle => error::make(op, ErrorKind::InvalidState, "invalid Vulkan handle"),
        vk::ErrorKind::WrongDevice => error::make(op, ErrorKind::CrossDevice, "resource belongs to another device"),
        vk::ErrorKind::Vulkan(code) => error::make(op, ErrorKind::Io, &format!("VkResult {code}")),
    }
}

struct BufferEntry {
    buffer: RefCell<vk::Buffer>,
    size: i64,
    /// Argument slices bound through this buffer, by offset.
    arguments: RefCell<HashMap<i64, ArgumentCell>>,
}

struct TextureEntry {
    texture: vk::Texture,
    descriptor: AdmittedTexture,
}

struct PipelineEntry {
    pipeline: vk::Pipeline,
    local: (i64, i64, i64),
}

/// designed limit (specification/pxui.md): an indirect command buffer is its recorded calls, replayed into the encoder; secondary
/// command buffers if replay shows in a frame's CPU time.
enum IcbDraw {
    Draw { primitive: Primitive, first: i64, count: i64, instances: i64 },
    Indexed { primitive: Primitive, index_type: IndexType, buffer: Rc<BufferEntry>, offset: i64, count: i64, instances: i64 },
}

#[derive(Default)]
struct IcbCommand {
    pipeline: Option<Rc<PipelineEntry>>,
    /// One binding per (stage, slot): re-encoding a retained command replaces it, as Metal's ICB does.
    buffers: Vec<(ShaderStage, i64, i64, Rc<BufferEntry>)>,
    draw: Option<IcbDraw>,
}

/// One acceleration geometry as the bridge takes it.
#[derive(Clone)]
struct GeomRecord {
    kind: vk::GeometryKind,
    buffer: Rc<BufferEntry>,
    offset: u64,
    stride: u64,
    count: u32,
    opaque: bool,
    duplicate: bool,
}

/// An argument slice is a (texture, sampler) pair: binding the buffer at its offset binds those at
/// the slot and the next one, the shape SPIR-V's fragments declare.
type ArgumentCell = (Option<Rc<TextureEntry>>, Option<Rc<vk::Sampler>>);

fn primitive_index(primitive: Primitive) -> i32 {
    match primitive {
        Primitive::PointList => 0,
        Primitive::LineList => 1,
        Primitive::LineStrip => 4,
        Primitive::TriangleList => 2,
        Primitive::TriangleStrip => 3,
    }
}

fn index_kind(index_type: IndexType) -> i32 {
    match index_type {
        IndexType::Uint16 => 0,
        IndexType::Uint32 => 1,
    }
}

fn load_index(load: Load) -> i32 {
    match load {
        Load::Load => 0,
        Load::Clear => 1,
        Load::DontCare => 2,
    }
}

fn store_index(store: Store) -> i32 {
    match store {
        Store::Store => 0,
        Store::Discard => 1,
        Store::Resolve => 2,
    }
}

fn compare_index(comparison: Comparison) -> i32 {
    match comparison {
        Comparison::Never => 0,
        Comparison::Less => 1,
        Comparison::Equal => 2,
        Comparison::LessEqual => 3,
        Comparison::Greater => 4,
        Comparison::NotEqual => 5,
        Comparison::GreaterEqual => 6,
        Comparison::Always => 7,
    }
}

fn blend_index(blend: Blend) -> i32 {
    match blend {
        Blend::Replace => 0,
        Blend::Alpha => 1,
        Blend::Add => 2,
        Blend::Multiply => 3,
        Blend::Screen => 4,
        Blend::Subtract => 5,
        Blend::Premultiplied => 6,
    }
}

fn validation_mode() -> (bool, bool) {
    match std::env::var("RAYS_VULKAN_VALIDATION").as_deref() {
        Ok("fatal") => (true, true),
        Ok("on") => (true, false),
        _ => (false, false),
    }
}

struct Dev {
    device: RefCell<Option<Rc<vk::Device>>>,
    next: Cell<i64>,
    queues: Cell<i64>,
    max_invocations: i64,
    /// What `NativeTexture::mtl_texture` says on this device; null if the app that opened it gave none.
    number: *mut c_void,
}

impl Dev {
    fn token(&self) -> i64 {
        let x = self.next.get();
        self.next.set(x + 1);
        x
    }
    fn device(&self, op: &str) -> Result<Rc<vk::Device>, Error> {
        match self.device.borrow().as_ref() {
            Some(device) => Ok(device.clone()),
            None => Err(fail(op, ErrorKind::StaleHandle, "device is destroyed")),
        }
    }
}

fn in_range(size: i64, offset: i64, length: usize) -> bool {
    offset >= 0 && i64::try_from(length).is_ok_and(|length| offset.checked_add(length).is_some_and(|end| end <= size))
}

fn buffer_read_into(op: &str, entry: &BufferEntry, offset: i64, destination: &mut [u8], at: usize, length: usize) -> Result<(), Error> {
    if at > destination.len() || length > destination.len() - at || !in_range(entry.size, offset, length) {
        return Err(fail(op, ErrorKind::InvalidArgument, "read range is invalid"));
    }
    entry.buffer.borrow().read(offset as u64, &mut destination[at..at + length]).map_err(|failure| of_vk(op, failure))
}

struct BufferResource {
    id: Token,
    op: &'static str,
    entry: Rc<BufferEntry>,
}

/// The native buffer behind a portable resource, or the graph-incomplete error.
fn buffer_entry<'a>(op: &str, resource: &'a dyn DriverResource) -> Result<&'a Rc<BufferEntry>, Error> {
    match resource.as_any().downcast_ref::<BufferResource>() {
        Some(buffer) => Ok(&buffer.entry),
        None => Err(fail(op, ErrorKind::InvalidArgument, "buffer graph is incomplete")),
    }
}

/// The native texture behind a portable resource, or the graph-incomplete error.
fn texture_entry<'a>(op: &str, resource: &'a dyn DriverResource) -> Result<&'a Rc<TextureEntry>, Error> {
    match resource.as_any().downcast_ref::<TextureResource>() {
        Some(texture) => Ok(&texture.entry),
        None => Err(fail(op, ErrorKind::InvalidArgument, "texture graph is incomplete")),
    }
}

impl DriverResource for BufferResource {
    fn token(&self) -> Token {
        self.id
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn write(&self, offset: i64, bytes: &[u8]) -> Result<(), Error> {
        let entry = &self.entry;
        if !in_range(entry.size, offset, bytes.len()) {
            return Err(fail(self.op, ErrorKind::InvalidArgument, "write range is invalid"));
        }
        entry.buffer.borrow_mut().write(offset as u64, bytes).map_err(|failure| of_vk(self.op, failure))
    }
    fn read(&self, offset: i64, length: usize) -> Result<Vec<u8>, Error> {
        let mut bytes = vec![0u8; length];
        buffer_read_into(self.op, &self.entry, offset, &mut bytes, 0, length)?;
        Ok(bytes)
    }
    fn read_into(&self, offset: i64, destination: &mut [u8], at: usize, length: usize) -> Result<(), Error> {
        buffer_read_into(self.op, &self.entry, offset, destination, at, length)
    }
    fn host_ptr(&self) -> Result<std::ptr::NonNull<u8>, Error> {
        self.entry.buffer.borrow().host_ptr().ok_or_else(|| fail(self.op, ErrorKind::Unsupported, "buffer is device-local; create it with create_host_buffer"))
    }
    fn flush_host(&self, offset: i64, length: usize) -> Result<(), Error> {
        if !in_range(self.entry.size, offset, length) {
            return Err(fail(self.op, ErrorKind::InvalidArgument, "flush range is invalid"));
        }
        self.entry.buffer.borrow().flush_range(offset as u64, length as u64).map_err(|failure| of_vk(self.op, failure))
    }
    fn destroy(&self) -> Result<(), Error> {
        live_add(-1);
        Ok(())
    }
}

fn register_buffer(dev: &Rc<Dev>, op: &'static str, created: Result<vk::Buffer, vk::Error>, size: i64) -> Result<BufferResource, Error> {
    let native = created.map_err(|failure| of_vk(op, failure))?;
    live_add(1);
    let id = dev.token();
    Ok(BufferResource { id, op, entry: Rc::new(BufferEntry { buffer: RefCell::new(native), size, arguments: RefCell::default() }) })
}

/// Both kinds are device-local: a Shared buffer in host memory is read by kernels over PCIe, 100x
/// slower than VRAM (isogrid_city's triangle kernel: 160 ms to 4 ms). Host writes stage into the next
/// submit and reads go through the transfer queue; Shared reads as zeros, so it is filled like a mapped
/// buffer is. ponytail: a host-visible tier for a buffer the host rewrites every frame and the GPU reads
/// once, if a measurement ever shows the staging copy.
fn create_buffer(dev: &Rc<Dev>, memory: Memory, host: bool, descriptor: &BufferDescriptor) -> Result<Box<dyn DriverResource>, Error> {
    const OP: &str = "Ogpu_vulkan.create_buffer";
    let device = dev.device(OP)?;
    // `host` (BufferKind::Host): host-visible memory persistently mapped by VMA, zeroed at creation, written in place.
    // ponytail: HOST_ACCESS_RANDOM (read-back capable); a write-combined sequential-write tier if instance-ring throughput needs it.
    let kind = if host { vk::BufferKind::Shared } else { vk::BufferKind::DeviceLocal };
    let resource = register_buffer(dev, OP, device.buffer(descriptor.size as u64, kind), descriptor.size)?;
    if memory == Memory::Shared && !host {
        let zeroed = resource.entry.buffer.borrow().zero().map_err(|failure| of_vk(OP, failure));
        if let Err(failure) = zeroed {
            let _ = resource.destroy();
            return Err(failure);
        }
    }
    Ok(Box::new(resource))
}

const MAPPED_OP: &str = "Ogpu_vulkan.create_mapped_buffer";

struct Mapping {
    readback: ogpu_core::backend::OwnedReadback,
}

impl DriverMapping for Mapping {
    fn readback(&self) -> ogpu_core::backend::OwnedReadback {
        self.readback.clone()
    }
}

fn create_mapped_buffer(dev: &Rc<Dev>, descriptor: &BufferDescriptor) -> Result<DriverMapped, Error> {
    let device = dev.device(MAPPED_OP)?;
    let size = descriptor.size;
    let resource = register_buffer(dev, MAPPED_OP, device.buffer(size as u64, vk::BufferKind::DeviceLocal), size)?;
    if let Err(failure) = resource.entry.buffer.borrow().zero().map_err(|failure| of_vk(MAPPED_OP, failure)) {
        let _ = resource.destroy();
        return Err(failure);
    }
  // Native staged reads serialize under the device qlock; readback retains the allocation only.
    let readback_buffer = resource.entry.buffer.borrow().clone();
    let readback: ogpu_core::backend::OwnedReadback = std::sync::Arc::new(move |offset, length| {
        let offset = u64::try_from(offset).map_err(|_| fail(MAPPED_OP, ErrorKind::InvalidArgument, "negative read offset"))?;
        if offset > readback_buffer.size() || length as u64 > readback_buffer.size() - offset {
            return Err(fail(MAPPED_OP, ErrorKind::InvalidArgument, "range exceeds the buffer"));
        }
        let mut bytes = vec![0; length];
        readback_buffer.read(offset, &mut bytes).map_err(|failure| of_vk(MAPPED_OP, failure))?;
        Ok(bytes)
    });
    Ok(DriverMapped {
        mapped_resource: Box::new(resource),
        mapping: Box::new(Mapping { readback }),
    })
}

const TEXTURE_OP: &str = "Ogpu_vulkan.create_texture";

struct TextureResource {
    number: *mut c_void,
    id: Token,
    profile: AdmittedTexture,
    entry: Rc<TextureEntry>,
}

impl DriverResource for TextureResource {
    fn token(&self) -> Token {
        self.id
    }
    fn native_texture(&self) -> Result<NativeTexture, Error> {
        let format = match self.profile.format {
            types::TextureFormat::R8Unorm => 0, types::TextureFormat::Rgba8Unorm => 1,
            types::TextureFormat::Bgra8Unorm => 2, types::TextureFormat::Bgra8UnormSrgb => 3,
            types::TextureFormat::Rgba16Float => 4, types::TextureFormat::Rgba32Float => 5,
            types::TextureFormat::Depth32Float => 6,
            types::TextureFormat::R16Float => 7, types::TextureFormat::Rg16Float => 8, types::TextureFormat::R32Float => 9, types::TextureFormat::Rg8Unorm => 10,
            types::TextureFormat::Rgb10a2Unorm => 11, types::TextureFormat::Bgr10a2Unorm => 12, types::TextureFormat::R16Unorm => 13, types::TextureFormat::Rg16Unorm => 14,
        };
        Ok(NativeTexture { size: std::mem::size_of::<NativeTexture>() as u32,
            vk_image_view: self.entry.texture.native_view(), width: self.profile.descriptor.width as u32,
            height: self.profile.descriptor.height as u32, format, mtl_texture: self.number })
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn write(&self, _offset: i64, _bytes: &[u8]) -> Result<(), Error> {
        Err(fail(TEXTURE_OP, ErrorKind::Unsupported, "use a transfer pass for textures"))
    }
    fn read(&self, _: i64, _: usize) -> Result<Vec<u8>, Error> {
        Err(fail(TEXTURE_OP, ErrorKind::InvalidArgument, "texture reads require an admitted layout"))
    }
    fn read_into(&self, _: i64, _: &mut [u8], _: usize, _: usize) -> Result<(), Error> {
        Err(fail(TEXTURE_OP, ErrorKind::InvalidArgument, "texture reads require an admitted layout"))
    }
    fn write_texture(&self, write: &TextureRead, bytes: &[u8]) -> Result<(), Error> {
        if !write.belongs_to(&self.profile) { return Err(fail(TEXTURE_OP, ErrorKind::InvalidArgument, "transfer belongs to another admitted texture")); }
        let (region, texel) = (write.region(), types::texel_bytes(self.profile.format) as u32);
        let args = vk::BlitDescriptor {
            buffer_offset: 0, bytes_per_row: write.bytes_per_row() as u32, texel_bytes: texel, mip_level: write.mip_level() as u32,
            x: region.x as i32, y: region.y as i32, z: region.z as i32, width: region.width as u32, height: region.height as u32, depth: region.depth as u32,
        };
        self.entry.texture.write(bytes, args).map_err(|failure| of_vk(TEXTURE_OP, failure))
    }
    fn read_texture(&self, read: &TextureRead) -> Result<Vec<u8>, Error> { self.read_texture_rows(read, 1) }
    fn read_texture_rows(&self, read: &TextureRead, every: usize) -> Result<Vec<u8>, Error> {
        let mut bytes = vec![0; read.length().div_ceil(read.bytes_per_row()).div_ceil(every) * read.bytes_per_row()];
        if !read.belongs_to(&self.profile) { return Err(fail(TEXTURE_OP, ErrorKind::InvalidArgument, "transfer belongs to another admitted texture")); }
        self.entry.texture.read(&mut bytes, read.bytes_per_row() as u64, types::texel_bytes(self.profile.format) as u32, every as u32)
            .map_err(|failure| of_vk(TEXTURE_OP, failure))?;
        Ok(bytes)
    }
    fn read_texture_into(&self, read: &TextureReadInto, destination: &mut [u8]) -> Result<(), Error> {
        read.bind_destination(destination.len())?;
        let read = read.layout();
        if !read.belongs_to(&self.profile) {
            return Err(fail(TEXTURE_OP, ErrorKind::InvalidArgument, "transfer belongs to another admitted texture"));
        }
        self.entry.texture.read(destination, read.bytes_per_row() as u64, types::texel_bytes(self.profile.format) as u32, 1)
            .map_err(|failure| of_vk(TEXTURE_OP, failure))
    }
    fn destroy(&self) -> Result<(), Error> {
        live_add(-1);
        Ok(())
    }
}

fn register_texture(dev: &Rc<Dev>, descriptor: &AdmittedTexture) -> Result<Box<dyn DriverResource>, Error> {
    let device = dev.device(TEXTURE_OP)?;
    let created = device.texture(descriptor);
    let native = created.map_err(|failure| {
        if matches!(&failure.kind, vk::ErrorKind::WrongDevice) {
            return fail(TEXTURE_OP, ErrorKind::CrossDevice, "descriptor was admitted for different device capabilities");
        }
        let operation = if descriptor.storage == StorageMode::Memoryless && matches!(&failure.kind, vk::ErrorKind::Unsupported(_)) {
            "Ogpu_vulkan.create_memoryless_texture"
        } else { TEXTURE_OP };
        of_vk(operation, failure)
    })?;
    live_add(1);
    let id = dev.token();
    Ok(Box::new(TextureResource { id, number: dev.number, profile: descriptor.clone(), entry: Rc::new(TextureEntry { texture: native, descriptor: descriptor.clone() }) }))
}

struct OwnedPipeline {
    entry: Rc<PipelineEntry>,
    max_threads: i64,
}

/// The native pipeline behind a portable one, or the graph-incomplete error.
fn pipeline_entry(op: &str, pipeline: &dyn DriverPipeline) -> Result<Rc<PipelineEntry>, Error> {
    match pipeline.as_any().downcast_ref::<OwnedPipeline>() {
        Some(pipeline) => Ok(pipeline.entry.clone()),
        None => Err(fail(op, ErrorKind::InvalidArgument, "pipeline graph is incomplete")),
    }
}

impl DriverPipeline for OwnedPipeline {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn max_threads(&self) -> i64 {
        self.max_threads
    }
    fn destroy_pipeline(&self) -> Result<(), Error> {
        live_add(-1);
        Ok(())
    }
}

fn own_pipeline(pipeline: vk::Pipeline, local: (i64, i64, i64), max_threads: i64) -> Box<dyn DriverPipeline> {
    live_add(1);
    Box::new(OwnedPipeline { entry: Rc::new(PipelineEntry { pipeline, local }), max_threads })
}

fn kernel_space(kind: BindingKind) -> u32 {
    match kind {
        BindingKind::UniformBuffer | BindingKind::StorageBuffer => 0,
        BindingKind::SampledTexture | BindingKind::StorageTexture => 1,
        BindingKind::Sampler => 2,
        BindingKind::AccelerationStructure => 3,
    }
}

fn reflected_space(kind: u32) -> u32 {
    match kind {
        0 | 1 => 0,
        2 | 3 => 1,
        4 => 2,
        _ => 3,
    }
}

const LIBRARY_OP: &str = "Ogpu_vulkan.create_library";

struct ShaderLibrary {
    dev: Rc<Dev>,
    bytes: Vec<u8>,
    module: RefCell<Option<vk::ShaderModule>>,
}

impl DriverLibrary for ShaderLibrary {
    fn create_compute_pipeline_in(&self, function: &ogpu_core::shader::AdmittedFunction, declared: &[ShaderBinding]) -> Result<Box<dyn DriverPipeline>, Error> {
        let entry = function.name();
        let constants = function.constants();
        if !constants.is_empty() {
            return Err(fail(LIBRARY_OP, ErrorKind::Unsupported, "SPIR-V kernels take no named function constants"));
        }
        let reflected = match crate::reflect::reflect_entry(&self.bytes, entry) {
            Ok(Some(reflected)) => reflected,
            Ok(None) | Err(_) => return Err(fail(LIBRARY_OP, ErrorKind::InvalidArgument, "the module has no such entry point")),
        };
        let mut want: Vec<(u32, u32)> = declared.iter().map(|b| (b.binding as u32, kernel_space(b.kind))).collect();
        let mut have: Vec<(u32, u32)> = reflected.bindings.iter().map(|&(b, k)| (b, reflected_space(k))).collect();
        want.sort_unstable();
        have.sort_unstable();
        if want != have {
            return Err(fail(LIBRARY_OP, ErrorKind::InvalidArgument, "SPIR-V reflection does not match the interface"));
        }
        let device = self.dev.device(LIBRARY_OP)?;
        let natives: Vec<vk::Binding> =
            reflected.bindings.iter().map(|&(binding, kind)| vk::Binding { binding, kind: kind as i32 }).collect();
        let module = self.module.borrow();
        let Some(module) = module.as_ref() else {
            return Err(fail(LIBRARY_OP, ErrorKind::StaleHandle, "library is destroyed"));
        };
        let pipeline = vk::Pipeline::compute(&device, module, entry, &natives).map_err(|failure| of_vk(LIBRARY_OP, failure))?;
        let local = (reflected.local_size.0 as i64, reflected.local_size.1 as i64, reflected.local_size.2 as i64);
        Ok(own_pipeline(pipeline, local, self.dev.max_invocations))
    }
    fn destroy_library(&self) -> Result<(), Error> {
        *self.module.borrow_mut() = None;
        live_add(-1);
        Ok(())
    }
}

fn create_library(dev: &Rc<Dev>, shader: &Shader) -> Result<Box<dyn DriverLibrary>, Error> {
    let bytes = shader::bytes(shader).to_vec();
    let device = dev.device(LIBRARY_OP)?;
    let module = device.shader(&bytes).map_err(|failure| of_vk(LIBRARY_OP, failure))?;
    live_add(1);
    Ok(Box::new(ShaderLibrary { dev: dev.clone(), bytes, module: RefCell::new(Some(module)) }))
}

fn create_render_pipeline(dev: &Rc<Dev>, options: RenderPipelineOptions, descriptor: &RenderDescriptor) -> Result<Box<dyn DriverPipeline>, Error> {
    const OP: &str = "Ogpu_vulkan.create_render_pipeline";
    let device = dev.device(OP)?;
    let vertex_bytes = shader::bytes(&descriptor.vertex);
    let vertex = device.shader(vertex_bytes).map_err(|failure| of_vk(OP, failure))?;
    let fragment = match &descriptor.fragment {
        None => None,
        Some(shader) => Some(device.shader(shader::bytes(shader)).map_err(|failure| of_vk(OP, failure))?),
    };
    let reflect = |bytes: &[u8]| -> Result<Vec<(u32, u32)>, Error> {
        crate::reflect::reflect(bytes).or_else(|_| Err(fail(OP, ErrorKind::InvalidArgument, "invalid SPIR-V module")))
    };
    let mut interface = reflect(vertex_bytes)?;
    if let Some(shader) = &descriptor.fragment {
        interface.extend(reflect(shader::bytes(shader))?);
    }
    interface.sort_unstable();
    interface.dedup();
    let bindings: Vec<vk::Binding> = interface.iter().map(|&(binding, kind)| vk::Binding { binding, kind: kind as i32 }).collect();
    let topology = match options.topology {
        Primitive::PointList => 0,
        Primitive::LineList | Primitive::LineStrip => 1,
        Primitive::TriangleList | Primitive::TriangleStrip => 2,
    };
    let color_format = match descriptor.color_format {
        ColorFormat::Rgba8Unorm => 1,
        ColorFormat::Bgra8Unorm => 2,
    };
    let has_depth = descriptor.depth_format != DepthFormat::NoDepth;
    let pipeline = vk::Pipeline::render(
            &device,
            &vertex,
            fragment.as_ref(),
            &bindings,
            vk::PipelineDescriptor {
                blend: blend_index(options.blend),
                topology,
                color_format,
                has_depth,
                samples: descriptor.sample_count.max(1) as i32,
            },
        )
    .map_err(|failure| of_vk(OP, failure))?;
    Ok(own_pipeline(pipeline, (1, 1, 1), 0))
}

fn create_sampler(dev: &Rc<Dev>, descriptor: &ogpu_core::validation::AdmittedSampler) -> Result<Box<dyn DriverSampler>, Error> {
    const OP: &str = "Ogpu_vulkan.create_sampler";
    if !descriptor.normalized_coordinates || descriptor.address_r != AddressMode::ClampToEdge
        || descriptor.lod_average || descriptor.lod_bias != 0. || descriptor.compare_function != Comparison::Never
        || descriptor.reduction_mode != ogpu_core::validation::ReductionMode::WeightedAverage
        || descriptor.border_color != ogpu_core::validation::BorderColor::TransparentBlack {
        return Err(fail(OP, ErrorKind::Unsupported, "advanced sampler profile is unavailable in Vulkan"));
    }

    let filter = |filter: SamplerFilter| match filter {
        SamplerFilter::Nearest => 0,
        SamplerFilter::Linear => 1,
    };
    let address = |mode: AddressMode| match mode {
        AddressMode::ClampToEdge => Ok(0), AddressMode::Repeat => Ok(1), AddressMode::MirrorRepeat => Ok(2),
        _ => Err(fail(OP, ErrorKind::Unsupported, "advanced sampler addressing is unavailable in Vulkan")),
    };
    let mip = match descriptor.mip_filter {
        MipFilter::NoMip => 0,
        MipFilter::NearestMip => 1,
        MipFilter::LinearMip => 2,
    };
    let device = dev.device(OP)?;
    let native = device.sampler(vk::SamplerDescriptor {
            min_filter: filter(descriptor.min_filter),
            mag_filter: filter(descriptor.mag_filter),
            mip_filter: mip,
            address_u: address(descriptor.address_s)?,
            address_v: address(descriptor.address_t)?,
            anisotropy: descriptor.max_anisotropy as i32,
            lod_min: descriptor.lod_min,
            lod_max: descriptor.lod_max,
        })
    .map_err(|failure| of_vk(OP, failure))?;
    live_add(1);
    Ok(Box::new(OwnedSampler { native: Rc::new(native) }))
}

struct OwnedSampler {
    native: Rc<vk::Sampler>,
}

/// The native sampler behind a portable one, or the graph-incomplete error.
fn native_sampler(op: &str, sampler: &dyn DriverSampler) -> Result<Rc<vk::Sampler>, Error> {
    match sampler.as_any().downcast_ref::<OwnedSampler>() {
        Some(sampler) => Ok(sampler.native.clone()),
        None => Err(fail(op, ErrorKind::InvalidArgument, "sampler graph is incomplete")),
    }
}

impl DriverSampler for OwnedSampler {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn destroy_sampler(&self) -> Result<(), Error> {
        live_add(-1);
        Ok(())
    }
}

const ICB_OP: &str = "Ogpu_vulkan.icb";

struct IndirectCommands {
    commands: Rc<RefCell<Vec<IcbCommand>>>,
}

impl IndirectCommands {
    fn at(&self, index: ogpu_core::validation::AdmittedIcbIndex, edit: &mut dyn FnMut(&mut IcbCommand)) -> Result<(), Error> {
        let mut commands = self.commands.borrow_mut();
        if !index.belongs_to_capacity(commands.len()) {
            return Err(fail(ICB_OP, ErrorKind::InvalidArgument, "index was admitted for another indirect command capacity"));
        }
        edit(&mut commands[index.index()]);
        Ok(())
    }
}

impl DriverIcb for IndirectCommands {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn icb_set_pipeline(&self, index: ogpu_core::validation::AdmittedIcbIndex, pipeline: &dyn DriverPipeline) -> Result<(), Error> {
        let entry = pipeline_entry(ICB_OP, pipeline)?;
        self.at(index, &mut |c| c.pipeline = Some(entry.clone()))
    }
    fn icb_set_buffer(&self, index: ogpu_core::validation::AdmittedIcbIndex, stage: ShaderStage, slot: i64, offset: i64, buffer: &dyn DriverResource) -> Result<(), Error> {
        let entry = buffer_entry(ICB_OP, buffer)?;
        self.at(index, &mut |c| match c.buffers.iter_mut().find(|(s, i, ..)| *s == stage && *i == slot) {
            Some(binding) => *binding = (stage, slot, offset, entry.clone()),
            None => c.buffers.insert(0, (stage, slot, offset, entry.clone())),
        })
    }
    fn icb_draw(&self, index: ogpu_core::validation::AdmittedIcbIndex, primitive: Primitive, first: i64, count: i64, instances: i64) -> Result<(), Error> {
        self.at(index, &mut |c| c.draw = Some(IcbDraw::Draw { primitive, first, count, instances }))
    }
    fn icb_draw_indexed(&self, index: ogpu_core::validation::AdmittedIcbIndex, primitive: Primitive, buffer: &dyn DriverResource, range:&ogpu_core::validation::AdmittedIndexRange) -> Result<(), Error> {
        let buffer = buffer_entry(ICB_OP, buffer)?;
        let (Ok(offset),Ok(count),Ok(instances))=(i64::try_from(range.offset()),i64::try_from(range.count()),i64::try_from(range.instances())) else {
            return Err(fail(ICB_OP,ErrorKind::InvalidArgument,"indexed command exceeds the native cache integer bounds"));
        };
        self.at(index, &mut |c| c.draw = Some(IcbDraw::Indexed { primitive,index_type:range.index_type(),buffer:buffer.clone(),offset,count,instances }))
    }
    fn destroy_icb(&self) -> Result<(), Error> {
        live_add(-1);
        Ok(())
    }
}

fn create_icb(profile: &ogpu_core::validation::AdmittedIcb) -> Result<Box<dyn DriverIcb>, Error> {
    live_add(1);
    let commands = Rc::new(RefCell::new(std::iter::repeat_with(IcbCommand::default).take(profile.capacity()).collect()));
    Ok(Box::new(IndirectCommands { commands }))
}

const ARGUMENT_OP: &str = "Ogpu_vulkan.argument";

struct ArgumentSlices;

impl DriverArgument for ArgumentSlices {
    fn argument_length(&self) -> i64 {
        16
    }
    fn argument_alignment(&self) -> i64 {
        16
    }
    fn argument_texture(&self, buffer: &dyn DriverResource, offset: i64, _slot: i64, texture: &dyn DriverResource) -> Result<(), Error> {
        let texture = texture_entry(ARGUMENT_OP, texture)?.clone();
        buffer_entry(ARGUMENT_OP, buffer)?.arguments.borrow_mut().entry(offset).or_default().0 = Some(texture);
        Ok(())
    }
    fn argument_sampler(&self, buffer: &dyn DriverResource, offset: i64, _slot: i64, sampler: &dyn DriverSampler) -> Result<(), Error> {
        let sampler = native_sampler(ARGUMENT_OP, sampler)?;
        buffer_entry(ARGUMENT_OP, buffer)?.arguments.borrow_mut().entry(offset).or_default().1 = Some(sampler);
        Ok(())
    }
    fn destroy_argument(&self) -> Result<(), Error> {
        Ok(())
    }
}

fn create_argument() -> Result<Box<dyn DriverArgument>, Error> {
    Ok(Box::new(ArgumentSlices))
}

fn read_bytes(op: &str, buffer: &BufferEntry, offset: i64, length: i64) -> Result<Vec<u8>, Error> {
    if offset < 0 || length < 0 || offset > buffer.size || length > buffer.size - offset {
        return Err(fail(op, ErrorKind::InvalidArgument, "read range is invalid"));
    }
    let mut bytes = vec![0u8; length as usize];
    buffer_read_into(op, buffer, offset, &mut bytes, 0, length as usize)?;
    Ok(bytes)
}

fn generated_buffer(dev: &Rc<Dev>, generated: &mut Vec<Box<dyn DriverResource>>, bytes: &[u8]) -> Result<Rc<BufferEntry>, Error> {
    let resource = create_buffer(
        dev,
        Memory::DeviceLocal,
        false,
        &BufferDescriptor {
            label: Some("Vulkan ray bounds".to_owned()),
            size: bytes.len() as i64,
            usage: vec![BufferUsage::Storage, BufferUsage::CopyDst],
        },
    )?;
    match resource.write(0, bytes) {
        Ok(()) => {
            let entry = buffer_entry("Ogpu_vulkan.accel", &*resource)?.clone();
            generated.push(resource);
            Ok(entry)
        }
        Err(failure) => {
            let _ = resource.destroy();
            Err(failure)
        }
    }
}

fn put_float(bytes: &mut [u8], at: usize, value: f64) {
    bytes[at..at + 4].copy_from_slice(&(value as f32).to_le_bytes());
}

fn put_i32(bytes: &mut [u8], at: usize, value: i64) {
    bytes[at..at + 4].copy_from_slice(&(value as i32).to_le_bytes());
}

fn read_float(bytes: &[u8], at: usize) -> f64 {
    f32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]) as f64
}

fn read_u32(bytes: &[u8], at: usize) -> i64 {
    i32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]) as i64
}

fn padded_bounds(minimum: &[f64; 3], maximum: &[f64; 3]) -> [(f64, f64); 3] {
    std::array::from_fn(|axis| {
        let epsilon = 1e-5 * omax(1., omax(minimum[axis].abs(), maximum[axis].abs()));
        (minimum[axis] - epsilon, maximum[axis] + epsilon)
    })
}

fn box_geometry(entry: Rc<BufferEntry>, count: i64) -> GeomRecord {
    GeomRecord {
        kind: vk::GeometryKind::Boxes,
        buffer: entry,
        offset: 0,
        stride: 24,
        count: count as u32,
        opaque: false,
        duplicate: false,
    }
}

fn motion_triangle_boxes(
    dev: &Rc<Dev>,
    op: &str,
    generated: &mut Vec<Box<dyn DriverResource>>,
    keyframes: &[(Rc<BufferEntry>, i64)],
    stride: i64,
    vertices: i64,
) -> Result<GeomRecord, Error> {
    let length = (vertices - 1) * stride + 12;
    let mut frames = Vec::new();
    for (entry, offset) in keyframes {
        frames.push(read_bytes(op, entry, *offset, length)?);
    }
    let triangles = (vertices / 3).max(0) as usize;
    let mut boxes = vec![0u8; triangles * 24];
    for triangle in 0..triangles {
        let mut minimum = [f64::INFINITY; 3];
        let mut maximum = [f64::NEG_INFINITY; 3];
        for frame in &frames {
            for vertex in 0..3 {
                for axis in 0..3 {
                    let at = (triangle * 3 + vertex) * stride as usize + axis * 4;
                    let value = read_float(frame, at);
                    minimum[axis] = omin(minimum[axis], value);
                    maximum[axis] = omax(maximum[axis], value);
                }
            }
        }
        let padded = padded_bounds(&minimum, &maximum);
        for (axis, (low, high)) in padded.iter().enumerate() {
            put_float(&mut boxes, triangle * 24 + axis * 4, *low);
            put_float(&mut boxes, triangle * 24 + 12 + axis * 4, *high);
        }
    }
    let entry = generated_buffer(dev, generated, &boxes)?;
    Ok(box_geometry(entry, vertices / 3))
}

fn accel_i64(value:u64) -> Result<i64,Error> {
    i64::try_from(value).map_err(|_|fail("Ogpu_vulkan.accel",ErrorKind::InvalidArgument,"acceleration value exceeds native signed bounds"))
}
fn accel_u32(value:u64) -> Result<u32,Error> {
    u32::try_from(value).map_err(|_|fail("Ogpu_vulkan.accel",ErrorKind::InvalidArgument,"acceleration count exceeds Vulkan uint32 bounds"))
}
fn geometry_records(dev:&Rc<Dev>, generated:&mut Vec<Box<dyn DriverResource>>, profile:&AdmittedBuild, buffers:&[Rc<dyn DriverResource>]) -> Result<Vec<GeomRecord>,Error> {
    const OP:&str="Ogpu_vulkan.accel";
    let BuildLayout::Primitive { geometries,fast_build,.. }=profile.layout() else {
        return Err(fail(OP,ErrorKind::InvalidArgument,"Vulkan BLAS requires a primitive descriptor"));
    };
    if *fast_build { return Err(fail(OP,ErrorKind::Unsupported,"Vulkan backend does not expose fast-build selection")); }
    let mut records=Vec::new();
    for geometry in geometries {
        records.push(match geometry {
            BuildGeometry::Triangles { vertices,vertex_stride,triangle_count,index,common } => {
                if index.is_some() { return Err(fail(OP,ErrorKind::Unsupported,"Vulkan backend does not expose indexed BLAS geometry")); }
                let vertex_count=triangle_count.checked_mul(3).ok_or_else(||fail(OP,ErrorKind::InvalidArgument,"Vulkan vertex count overflows"))?;
                let count=accel_u32(vertex_count)?;
                if vertices.len()==1 {
                    GeomRecord { kind:vk::GeometryKind::Triangles,buffer:buffer_entry(OP,&*buffers[vertices[0].binding])?.clone(),
                        offset:vertices[0].offset,stride:*vertex_stride,count,opaque:common.opaque,duplicate:common.duplicate_intersection }
                } else {
                    let keyframes=vertices.iter().map(|r|Ok((buffer_entry(OP,&*buffers[r.binding])?.clone(),accel_i64(r.offset)?))).collect::<Result<Vec<_>,Error>>()?;
                    motion_triangle_boxes(dev,OP,generated,&keyframes,accel_i64(*vertex_stride)?,i64::from(count))?
                }
            }
            BuildGeometry::BoundingBoxes { boxes,stride,count,common } if boxes.len()==1 => GeomRecord {
                kind:vk::GeometryKind::Boxes,buffer:buffer_entry(OP,&*buffers[boxes[0].binding])?.clone(),offset:boxes[0].offset,
                stride:*stride,count:accel_u32(*count)?,opaque:common.opaque,duplicate:common.duplicate_intersection,
            },
            BuildGeometry::BoundingBoxes { .. } | BuildGeometry::Curves { .. } =>
                return Err(fail(OP,ErrorKind::Unsupported,"Vulkan ray queries do not expose native curves or multi-keyframe boxes")),
        });
    }
    Ok(records)
}

/// The bridge's geometries over records (each buffer handle is a cheap shared clone).
fn native_geometries(records: &[GeomRecord]) -> Vec<vk::Geometry> {
    records
        .iter()
        .map(|record| vk::Geometry {
            kind: record.kind,
            buffer: record.buffer.buffer.borrow().clone(),
            offset: record.offset,
            stride: record.stride,
            count: record.count,
            opaque: record.opaque,
            duplicate_any_hit: record.duplicate,
        })
        .collect()
}

fn local_bounds(op: &str, geometry: &GeomRecord) -> Result<([f64; 3], [f64; 3]), Error> {
    if geometry.kind != vk::GeometryKind::Triangles {
        return Err(fail(op, ErrorKind::Unsupported, "motion instances require triangle prototypes"));
    }
    if geometry.count == 0 {
        return Err(fail(op, ErrorKind::InvalidArgument, "motion instance prototype has no vertices"));
    }
    let (stride, vertices) = (geometry.stride as usize, geometry.count as usize);
    let mut bytes = vec![0u8; (vertices - 1) * stride + 12];
    geometry.buffer.buffer.borrow().read(geometry.offset, &mut bytes).map_err(|failure| of_vk(op, failure))?;
    let mut minimum = [f64::INFINITY; 3];
    let mut maximum = [f64::NEG_INFINITY; 3];
    for vertex in 0..vertices {
        for axis in 0..3 {
            let value = read_float(&bytes, vertex * stride + axis * 4);
            minimum[axis] = omin(minimum[axis], value);
            maximum[axis] = omax(maximum[axis], value);
        }
    }
    Ok((minimum, maximum))
}

fn transform_point(data: &[u8], key: i64, point: &[f64; 3]) -> [f64; 3] {
    let at = key as usize * 48;
    std::array::from_fn(|row| {
        read_float(data, at + row * 4) * point[0]
            + read_float(data, at + (3 + row) * 4) * point[1]
            + read_float(data, at + (6 + row) * 4) * point[2]
            + read_float(data, at + (9 + row) * 4)
    })
}

/// One proxy box geometry for each motion instance: the prototype's local bounds swept through
/// its transform keyframes, and the 68-byte native instance records that name them.
fn motion_instance_geometries(
    dev: &Rc<Dev>,
    op: &str,
    generated: &mut Vec<Box<dyn DriverResource>>,
    instances: &BufferEntry,
    offset: i64,
    count: i64,
    structures: &[Rc<dyn DriverAccel>],
    transforms: (&BufferEntry, i64, i64),
) -> Result<(Vec<GeomRecord>, Vec<u8>), Error> {
    let records = read_bytes(op, instances, offset, count * 44)?;
    let (transform_buffer, transform_offset, transform_count) = transforms;
    let transform_data = read_bytes(op, transform_buffer, transform_offset, transform_count * 48)?;
    let mut built = Vec::new();
    for index in 0..count {
        let base = index as usize * 44;
        let mask = read_u32(&records, base);
        let structure = read_u32(&records, base + 4);
        let user_id = read_u32(&records, base + 8);
        let start = read_u32(&records, base + 12);
        let keys = read_u32(&records, base + 16);
        if structure < 0 || structure as usize >= structures.len() {
            return Err(fail(op, ErrorKind::InvalidArgument, "motion instance structure index is out of range"));
        }
        if keys < 2 || start < 0 || keys > transform_count || start > transform_count - keys {
            return Err(fail(op, ErrorKind::InvalidArgument, "motion instance transform range is invalid"));
        }
        let prototype = owned_accel(op, &*structures[structure as usize])?.geometries.borrow().clone();
        let triangle = match prototype {
            None => return Err(fail(op, ErrorKind::InvalidArgument, "motion instance prototype is not a triangle BLAS")),
            Some(geometries) if geometries.len() == 1 => geometries[0].clone(),
            Some(_) => return Err(fail(op, ErrorKind::Unsupported, "motion instances require one triangle geometry per prototype")),
        };
        let (minimum, maximum) = local_bounds(op, &triangle)?;
        let mut bytes = vec![0u8; (keys as usize - 1) * 24];
        for interval in 0..keys - 1 {
            let mut world_min = [f64::INFINITY; 3];
            let mut world_max = [f64::NEG_INFINITY; 3];
            for key in 0..2 {
                for corner in 0..8 {
                    let point: [f64; 3] =
                        std::array::from_fn(|axis| if corner & (1 << axis) == 0 { minimum[axis] } else { maximum[axis] });
                    let world = transform_point(&transform_data, start + interval + key, &point);
                    for axis in 0..3 {
                        world_min[axis] = omin(world_min[axis], world[axis]);
                        world_max[axis] = omax(world_max[axis], world[axis]);
                    }
                }
            }
            let padded = padded_bounds(&world_min, &world_max);
            let box_at = interval as usize * 24;
            for (axis, (low, high)) in padded.iter().enumerate() {
                put_float(&mut bytes, box_at + axis * 4, *low);
                put_float(&mut bytes, box_at + 12 + axis * 4, *high);
            }
        }
        let entry = generated_buffer(dev, generated, &bytes)?;
        built.push((box_geometry(entry, keys - 1), structure, mask, user_id));
    }
    let mut native = vec![0u8; count as usize * 68];
    for (index, (_, structure, mask, user_id)) in built.iter().enumerate() {
        let base = index * 68;
        for at in [0, 16, 32] {
            put_float(&mut native, base + at, 1.);
        }
        put_i32(&mut native, base + 48, *user_id);
        put_i32(&mut native, base + 52, *mask);
        put_i32(&mut native, base + 56, index as i64);
        put_i32(&mut native, base + 60, *structure);
    }
    Ok((built.into_iter().map(|(geometry, ..)| geometry).collect(), native))
}

fn destroy_all(resources: Vec<Box<dyn DriverResource>>) {
    for resource in resources {
        let _ = resource.destroy();
    }
}

fn build_accel(dev:&Rc<Dev>,op:&str,descriptor:&DriverAccelDescriptor,generated:&mut Vec<Box<dyn DriverResource>>,
    stored:&mut Option<Vec<GeomRecord>>) -> Result<vk::AccelerationStructure,Error> {
    let device=dev.device(op)?;
    match descriptor {
        DriverAccelDescriptor::Build { profile,buffers,structures } => match profile.layout() {
            BuildLayout::Primitive { refit,.. } => {
                let records=geometry_records(dev,generated,profile,buffers)?;
                let created=device.acceleration_blas(&native_geometries(&records),*refit);
                *stored=Some(records);
                created.map_err(|failure|of_vk(op,failure))
            }
            BuildLayout::Instances { instances,count,kind,motion_transforms,refit,.. } => {
                let count32=accel_u32(*count)?;
                let instance_source=buffer_entry(op,&*buffers[instances.binding])?;
                if matches!(kind,InstanceKind::MotionInstances) {
                    let (transforms,transform_count)=motion_transforms.as_ref().ok_or_else(||fail(op,ErrorKind::InvalidArgument,"motion instances require transform keyframes"))?;
                    let (proxies,instance_records)=motion_instance_geometries(dev,op,generated,instance_source,accel_i64(instances.offset)?,
                        i64::from(count32),structures,(buffer_entry(op,&*buffers[transforms.binding])?,accel_i64(transforms.offset)?,accel_i64(*transform_count)?))?;
                    let instance_buffer=generated_buffer(dev,generated,&instance_records)?;
                    let mut children=Vec::new();
                    for proxy in &proxies {
                        children.push(device.acceleration_blas(&native_geometries(std::slice::from_ref(proxy)),false).map_err(|failure|of_vk(op,failure))?);
                    }
                    let buffer=instance_buffer.buffer.borrow();
                    device.acceleration_tlas(&buffer,0,count32,&children,*kind,false).map_err(|failure|of_vk(op,failure))
                } else {
                    let buffer=instance_source;
                    let handles=structures.iter().map(|a|owned_accel(op,&**a).map(|a|a.native.clone())).collect::<Result<Vec<_>,_>>()?;
                    let refs=handles.iter().map(|h|(**h).clone()).collect::<Vec<_>>();
                    let buffer=buffer.buffer.borrow();
                    device.acceleration_tlas(&buffer,instances.offset,count32,&refs,*kind,*refit).map_err(|failure|of_vk(op,failure))
                }
            }
        },
        DriverAccelDescriptor::Sized { size,template } => {
            let template=owned_accel(op,&**template)?;
            device.acceleration_sized(*size,&template.native).map_err(|failure|of_vk(op,failure))
        }
    }
}

struct OwnedAccel {
    native: Rc<vk::AccelerationStructure>,
    /// The BLAS geometries, kept for motion instances that name this structure as a prototype.
    geometries: RefCell<Option<Vec<GeomRecord>>>,
    /// Buffers generated for the build (motion proxies), released with the structure.
    resources: RefCell<Vec<Box<dyn DriverResource>>>,
    sizes: ogpu_core::backend::AccelSizes,
}

/// The native structure behind a portable one, or the graph-incomplete error.
fn owned_accel<'a>(op: &str, accel: &'a dyn DriverAccel) -> Result<&'a OwnedAccel, Error> {
    match accel.as_any().downcast_ref::<OwnedAccel>() {
        Some(accel) => Ok(accel),
        None => Err(fail(op, ErrorKind::InvalidArgument, "acceleration structure graph is incomplete")),
    }
}

impl DriverAccel for OwnedAccel {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn accel_sizes(&self) -> ogpu_core::backend::AccelSizes {
        self.sizes
    }
    fn destroy_accel(&self) -> Result<(), Error> {
        self.geometries.borrow_mut().take();
        destroy_all(self.resources.take());
        live_add(-1);
        Ok(())
    }
}

fn create_accel(dev: &Rc<Dev>, descriptor: &DriverAccelDescriptor) -> Result<Box<dyn DriverAccel>, Error> {
    const OP: &str = "Ogpu_vulkan.create_accel";
    let mut generated = Vec::new();
    let mut stored = None;
    let native = match build_accel(dev, OP, descriptor, &mut generated, &mut stored) {
        Ok(native) => native,
        Err(failure) => {
            destroy_all(generated);
            return Err(failure);
        }
    };
    live_add(1);
    let sizes = native.sizes();
    Ok(Box::new(OwnedAccel {
        native: Rc::new(native),
        geometries: RefCell::new(stored),
        resources: RefCell::new(generated),
        sizes: ogpu_core::backend::AccelSizes {
            structure_size: sizes.structure_bytes as i64,
            build_scratch_size: sizes.build_scratch_bytes as i64,
            refit_scratch_size: sizes.update_scratch_bytes as i64,
        },
    }))
}

/// The native queue and the last epoch submitted to it.
struct QueueState {
    queue: RefCell<Option<vk::Queue>>,
    submitted: Cell<i64>,
}

impl QueueState {
    fn native(&self, op: &str) -> Result<Ref<'_, vk::Queue>, Error> {
        Ref::filter_map(self.queue.borrow(), Option::as_ref)
            .or_else(|_| Err(fail(op, ErrorKind::StaleHandle, "queue is destroyed")))
    }
}

/// One recording command buffer, shared by its encoders.
struct Cmds {
    dev: Rc<Dev>,
    queue: Rc<QueueState>,
    commands: RefCell<Option<vk::Commands>>,
}

impl Cmds {
    fn run(&self, op: &str, call: &mut dyn FnMut(&mut vk::Commands) -> Result<(), vk::Error>) -> Result<(), Error> {
        match self.commands.borrow_mut().as_mut() {
            Some(commands) => call(commands).map_err(|failure| of_vk(op, failure)),
            None => Err(fail(op, ErrorKind::InvalidState, "commands are finished")),
        }
    }

    fn commit_with(&self, op: &str, submit: &mut dyn FnMut(&mut Option<vk::Commands>) -> Result<u64, vk::Error>) -> Result<Receipt, Error> {
        let epoch = submit(&mut self.commands.borrow_mut()).map_err(|failure| of_vk(op, failure))? as i64;
        self.queue.submitted.set(epoch);
        Ok(Receipt { epoch })
    }
}

const QUEUE_OP: &str = "Ogpu_vulkan.queue";

/// A kernel runs in groups of its own local size: the threadgroup a caller names is Metal's, and
/// SPIR-V cannot change it.
struct ComputePass {
    cmds: Rc<Cmds>,
    local: Cell<(i64, i64, i64)>,
}

impl DriverComputeEncoder for ComputePass {
    fn set_pipeline(&self, pipeline: &dyn DriverPipeline) -> Result<(), Error> {
        let entry = pipeline_entry(QUEUE_OP, pipeline)?;
        self.local.set(entry.local);
        self.cmds.run(QUEUE_OP, &mut |c| c.set_pipeline(&entry.pipeline))
    }
    fn set_buffer(&self, index: i64, offset: i64, buffer: &dyn DriverResource) -> Result<(), Error> {
        let entry = buffer_entry(QUEUE_OP, buffer)?;
        self.cmds.run(QUEUE_OP, &mut |c| c.set_buffer(index as u32, offset as u64, &entry.buffer.borrow()))
    }
    fn set_buffer_range(&self, index: i64, offset: i64, size: i64, buffer: &dyn DriverResource) -> Result<(), Error> {
        let entry = buffer_entry(QUEUE_OP, buffer)?;
        self.cmds.run(QUEUE_OP, &mut |c| c.set_buffer_range(index as u32, offset as u64, size as u64, &entry.buffer.borrow()))
    }
    fn set_bytes(&self, index: i64, admitted: ogpu_core::validation::AdmittedBytes, bytes: &[u8]) -> Result<(), Error> {
        admitted.bind(bytes.len())?;
        self.cmds.run(QUEUE_OP, &mut |c| c.set_bytes(index as u32, bytes))
    }
    fn set_texture(&self, index: i64, texture: &dyn DriverResource) -> Result<(), Error> {
        let entry = texture_entry(QUEUE_OP, texture)?;
        self.cmds.run(QUEUE_OP, &mut |c| c.set_texture(index as u32, &entry.texture))
    }
    fn set_sampler(&self, index: i64, sampler: &dyn DriverSampler) -> Result<(), Error> {
        let sampler = native_sampler(QUEUE_OP, sampler)?;
        self.cmds.run(QUEUE_OP, &mut |c| c.set_sampler(index as u32, &sampler))
    }
    fn set_accel(&self, index: i64, accel: &dyn DriverAccel) -> Result<(), Error> {
        let accel = owned_accel(QUEUE_OP, accel)?;
        self.cmds.run(QUEUE_OP, &mut |c| c.set_acceleration(index as u32, &accel.native))
    }
    fn profile_next_dispatch(&self, tag: u64) -> bool {
        let mut profiled = false;
        self.cmds.run(QUEUE_OP, &mut |c| {
            profiled = c.profile_next_dispatch(tag);
            Ok(())
        }).is_ok() && profiled
    }
    fn dispatch_threads(&self, (x, y, z): (i64, i64, i64), _threadgroup: (i64, i64, i64)) -> Result<(), Error> {
        let (x, y, z) = compute_groups((x, y, z), self.local.get());
        self.cmds.run(QUEUE_OP, &mut |c| {
            c.dispatch(x, y, z);
            Ok(())
        })
    }
    fn dispatch_indirect(&self, buffer: &dyn DriverResource, offset: i64, _threadgroup: (i64, i64, i64)) -> Result<(), Error> {
        let entry = buffer_entry(QUEUE_OP, buffer)?;
        self.cmds.run(QUEUE_OP, &mut |c| c.dispatch_indirect(&entry.buffer.borrow(), offset as u64))
    }
    fn compute_use_accels(&self, _accels: &[Rc<dyn DriverAccel>]) -> Result<(), Error> {
        Ok(())
    }
    fn end_compute(&self) -> Result<(), Error> {
        self.cmds.run(QUEUE_OP, &mut |c| {
            c.encoder_end();
            Ok(())
        })
    }
}

fn compute_encoder(cmds: &Rc<Cmds>) -> Result<Box<dyn DriverComputeEncoder>, Error> {
    cmds.run(QUEUE_OP, &mut |c| {
        c.compute_begin();
        Ok(())
    })?;
    Ok(Box::new(ComputePass { cmds: cmds.clone(), local: Cell::new((1, 1, 1)) }))
}

struct AccelPass {
    cmds: Rc<Cmds>,
}

impl DriverAccelEncoder for AccelPass {
    fn build(&self, accel: &dyn DriverAccel, scratch: &dyn DriverResource, scratch_offset: i64) -> Result<(), Error> {
        let accel = owned_accel(QUEUE_OP, accel)?;
        let scratch = buffer_entry(QUEUE_OP, scratch)?;
        self.cmds.run(QUEUE_OP, &mut |c| c.build_acceleration(&accel.native, &scratch.buffer.borrow(), scratch_offset as u64))
    }
    fn compact(&self, src: &dyn DriverAccel, dst: &dyn DriverAccel) -> Result<(), Error> {
        let source = owned_accel(QUEUE_OP, src)?;
        let destination = owned_accel(QUEUE_OP, dst)?;
        self.cmds.run(QUEUE_OP, &mut |c| c.compact_acceleration(&source.native, &destination.native))?;
        // Motion proxies need the prototype's vertices even after its original BLAS is released.
        let records = source.geometries.borrow().clone();
        *destination.geometries.borrow_mut() = records;
        Ok(())
    }
    fn write_compacted_size(&self, accel: &dyn DriverAccel, dst: &dyn DriverResource, output: ogpu_core::validation::AdmittedCompactedSize) -> Result<(), Error> {
        let accel = owned_accel(QUEUE_OP, accel)?;
        let buffer = buffer_entry(QUEUE_OP, dst)?;
        self.cmds.run(QUEUE_OP, &mut |c| c.write_compacted_size(&accel.native, &buffer.buffer.borrow(), output))
    }
    fn refit(&self, accel: &dyn DriverAccel, descriptor: &DriverAccelDescriptor, scratch: &dyn DriverResource, scratch_offset: i64) -> Result<(), Error> {
        let accel = owned_accel(QUEUE_OP, accel)?;
        let scratch = buffer_entry(QUEUE_OP, scratch)?;
        let DriverAccelDescriptor::Build { profile,buffers,.. } = descriptor else {
            return Err(fail(QUEUE_OP, ErrorKind::InvalidArgument, "Vulkan refit requires a build descriptor"));
        };
        if let BuildLayout::Instances { instances,count,kind,.. } = profile.layout() {
            let source = buffer_entry(QUEUE_OP, &*buffers[instances.binding])?;
            let count = accel_u32(*count)?;
            return self.cmds.run(QUEUE_OP, &mut |c| c.refit_tlas(&accel.native, &source.buffer.borrow(),
                instances.offset, count, *kind, &scratch.buffer.borrow(), scratch_offset as u64));
        }
        let mut generated = Vec::new();
        let records = match geometry_records(&self.cmds.dev, &mut generated, profile, buffers) {
            Ok(records) => records,
            Err(failure) => {
                destroy_all(generated);
                return Err(failure);
            }
        };
        let refit = self.cmds.run(QUEUE_OP, &mut |c| {
            c.refit_acceleration(&accel.native, &native_geometries(&records), &scratch.buffer.borrow(), scratch_offset as u64)
        });
        if let Err(failure) = refit {
            destroy_all(generated);
            return Err(failure);
        }
        let old = std::mem::replace(&mut *accel.resources.borrow_mut(), generated);
        destroy_all(old);
        *accel.geometries.borrow_mut() = Some(records);
        Ok(())
    }
    fn end_accel(&self) -> Result<(), Error> {
        self.cmds.run(QUEUE_OP, &mut |c| {
            c.encoder_end();
            Ok(())
        })
    }
}

fn accel_encoder(cmds: &Rc<Cmds>) -> Result<Box<dyn DriverAccelEncoder>, Error> {
    Ok(Box::new(AccelPass { cmds: cmds.clone() }))
}

struct BlitPass {
    cmds: Rc<Cmds>,
}

impl DriverBlitEncoder for BlitPass {
    fn supports_tight_texture_rows(&self) -> bool { true }
    fn buffer_to_texture(
        &self,
        src: &dyn DriverResource,
        offset: i64,
        bytes_per_row: i64,
        _bytes_per_image: i64,
        dst: &dyn DriverResource,
        mip: i64,
        origin: types::Origin,
        extent: types::Extent,
    ) -> Result<(), Error> {
        let buffer = buffer_entry(QUEUE_OP, src)?;
        let texture = texture_entry(QUEUE_OP, dst)?;
        let texel = types::texel_bytes(texture.descriptor.format);
        let args = vk::BlitDescriptor {
            buffer_offset: offset as u64,
            bytes_per_row: bytes_per_row as u32,
            texel_bytes: texel as u32,
            mip_level: mip as u32,
            x: origin.x as i32,
            y: origin.y as i32,
            z: origin.z as i32,
            width: extent.width as u32,
            height: extent.height as u32,
            depth: extent.depth as u32,
        };
        self.cmds.run(QUEUE_OP, &mut |c| c.blit_buffer_to_texture(&buffer.buffer.borrow(), &texture.texture, args))
    }
    fn end_blit(&self) -> Result<(), Error> {
        self.cmds.run(QUEUE_OP, &mut |c| {
            c.encoder_end();
            Ok(())
        })
    }
}

fn blit_encoder(cmds: &Rc<Cmds>) -> Result<Box<dyn DriverBlitEncoder>, Error> {
    Ok(Box::new(BlitPass { cmds: cmds.clone() }))
}

/// A render pass's recording state; a draw batch and an indirect replay re-enter its own methods.
struct Render {
    cmds: Rc<Cmds>,
    borrowed: bool,
    width: u32,
    height: u32,
    scale: f32,
    attachments: Vec<vk::ColorAttachment>,
    depth: Option<vk::DepthAttachment>,
}

impl Render {
    fn bind_pipeline(&self, entry: &PipelineEntry) -> Result<(), Error> {
        self.cmds.run(QUEUE_OP, &mut |c| c.set_pipeline(&entry.pipeline))
    }
    fn bind_buffer(&self, index: i64, offset: i64, entry: &BufferEntry) -> Result<(), Error> {
        let argument = entry.arguments.borrow().get(&offset).cloned();
        match argument {
            Some((texture, sampler)) => {
                let (Some(texture), Some(sampler)) = (texture, sampler) else {
                    return Err(fail(QUEUE_OP, ErrorKind::InvalidArgument, "argument slice is incomplete"));
                };
                self.cmds.run(QUEUE_OP, &mut |c| c.set_texture(index as u32, &texture.texture))?;
                self.cmds.run(QUEUE_OP, &mut |c| c.set_sampler(index as u32 + 1, &sampler))
            }
            None => self.cmds.run(QUEUE_OP, &mut |c| c.set_buffer(index as u32, offset as u64, &entry.buffer.borrow())),
        }
    }
    fn draw_indexed_entry(&self, primitive: Primitive, index_type: IndexType, entry: &BufferEntry, offset: i64, count: i64, instances: i64) -> Result<(), Error> {
        self.cmds.run(QUEUE_OP, &mut |c| {
            c.draw_indexed(
                &entry.buffer.borrow(),
                primitive_index(primitive),
                index_kind(index_type),
                offset as u64,
                count as u32,
                instances as u32,
            )
        })
    }
}

impl DriverRenderEncoder for Render {
    fn native_pass(&self) -> Result<NativePass, Error> {
        let commands = self.cmds.commands.borrow();
        let Some(commands) = commands.as_ref() else { return Err(fail(QUEUE_OP, ErrorKind::InvalidState, "commands are finished")); };
        Ok(NativePass { size: std::mem::size_of::<NativePass>() as u32,
            vk_command_buffer: commands.native(), width_px: self.width, height_px: self.height, scale: self.scale,
            ..Default::default() })
    }
    fn invalidate_state(&self) -> Result<(), Error> {
        self.cmds.run(QUEUE_OP, &mut |c| { c.invalidate(); Ok(()) })
    }
    fn render_set_pipeline(&self, pipeline: &dyn DriverPipeline) -> Result<(), Error> {
        let entry = pipeline_entry(QUEUE_OP, pipeline)?;
        self.bind_pipeline(&entry)
    }
    fn set_stage_buffer(&self, _stage: ShaderStage, index: i64, offset: i64, buffer: &dyn DriverResource) -> Result<(), Error> {
        self.bind_buffer(index, offset, buffer_entry(QUEUE_OP, buffer)?)
    }
    fn set_stage_texture(&self, _stage: ShaderStage, index: i64, texture: &dyn DriverResource) -> Result<(), Error> {
        let entry = texture_entry(QUEUE_OP, texture)?;
        self.cmds.run(QUEUE_OP, &mut |c| c.set_texture(index as u32, &entry.texture))
    }
    fn set_stage_sampler(&self, _stage: ShaderStage, index: i64, sampler: &dyn DriverSampler) -> Result<(), Error> {
        let sampler = native_sampler(QUEUE_OP, sampler)?;
        self.cmds.run(QUEUE_OP, &mut |c| c.set_sampler(index as u32, &sampler))
    }
    fn set_viewport(&self, rect: ogpu_core::render_pass::AdmittedViewport) -> Result<(), Error> {
        let rect=rect.points().ok_or_else(||fail(QUEUE_OP,ErrorKind::Unsupported,"fractional native viewport is unavailable in Vulkan"))?;
        self.cmds.run(QUEUE_OP, &mut |c| {
            c.viewport(vk::Rect { x: rect.x as i32, y: rect.y as i32, width: rect.width as i32, height: rect.height as i32 });
            Ok(())
        })
    }
    fn set_scissor(&self, rect: Rect) -> Result<(), Error> {
        self.cmds.run(QUEUE_OP, &mut |c| {
            c.scissor(vk::Rect { x: rect.x as i32, y: rect.y as i32, width: rect.width as i32, height: rect.height as i32 })
        })
    }
    fn clear_rect(&self, rect: Rect, color: [f32; 4]) -> Result<(), Error> {
        self.cmds.run(QUEUE_OP, &mut |c| {
            c.clear(vk::Rect { x: rect.x as i32, y: rect.y as i32, width: rect.width as i32, height: rect.height as i32 }, color)
        })
    }
    fn set_cull(&self, cull: Cull) -> Result<(), Error> {
        let mode = match cull {
            Cull::CullNone => 0,
            Cull::CullFront => 1,
            Cull::CullBack => 2,
        };
        self.cmds.run(QUEUE_OP, &mut |c| c.cull(mode))
    }
    fn set_winding(&self, winding: Winding) -> Result<(), Error> {
        self.cmds.run(QUEUE_OP, &mut |c| {
            c.winding(winding == Winding::Clockwise);
            Ok(())
        })
    }
    fn set_depth_state(&self, state: Option<DepthState>) -> Result<(), Error> {
        self.cmds.run(QUEUE_OP, &mut |c| match state {
            None => c.depth(-1, false),
            Some(state) => c.depth(compare_index(state.depth_compare), state.depth_write),
        })
    }
    fn draw(&self, primitive: Primitive, first: i64, count: i64, instances: i64) -> Result<(), Error> {
        self.cmds.run(QUEUE_OP, &mut |c| c.draw(primitive_index(primitive), first as u32, count as u32, instances as u32))
    }
    fn draw_indexed(&self, primitive: Primitive, index_type: IndexType, buffer: &dyn DriverResource, offset: i64, count: i64, instances: i64) -> Result<(), Error> {
        self.draw_indexed_entry(primitive, index_type, buffer_entry(QUEUE_OP, buffer)?, offset, count, instances)
    }
    fn draw_indexed_indirect(
        &self,
        primitive: Primitive,
        index_type: IndexType,
        buffer: &dyn DriverResource,
        offset: i64,
        arguments_buffer: &dyn DriverResource,
        arguments_offset: i64,
    ) -> Result<(), Error> {
        let entry = buffer_entry(QUEUE_OP, buffer)?;
        let arguments = buffer_entry(QUEUE_OP, arguments_buffer)?;
        self.cmds.run(QUEUE_OP, &mut |c| {
            c.draw_indexed_indirect(
                &entry.buffer.borrow(),
                &arguments.buffer.borrow(),
                primitive_index(primitive),
                index_kind(index_type),
                offset as u64,
                arguments_offset as u64,
            )
        })
    }
    fn draw_batch(&self, draws: &[DriverBatchDraw]) -> Result<(), Error> {
        for draw in draws {
            self.render_set_pipeline(&*draw.batch_pipeline)?;
            for (stage, index, buffer, offset) in &draw.batch_buffers {
                self.set_stage_buffer(*stage, *index, *offset, &**buffer)?;
            }
            match &draw.batch_index {
                Some((index_type, buffer, offset, count)) => {
                    self.draw_indexed(draw.batch_primitive, *index_type, &**buffer, *offset, *count, draw.batch_instances)?
                }
                None => self.draw(draw.batch_primitive, draw.batch_vertex_start, draw.batch_vertex_count, draw.batch_instances)?,
            }
        }
        Ok(())
    }
    fn use_resources(&self, _resources: &[Rc<dyn DriverResource>]) -> Result<(), Error> {
        Ok(())
    }
    fn execute_icb(&self, icb: &dyn DriverIcb, location: i64, length: i64) -> Result<(), Error> {
        let Some(IndirectCommands { commands: recorded }) = icb.as_any().downcast_ref::<IndirectCommands>() else {
            return Err(fail(QUEUE_OP, ErrorKind::InvalidArgument, "indirect commands are unknown"));
        };
        // Replaying a retained command only reads its bindings. Cloning the command
        // allocated a new binding vector for each draw on every frame.
        let recorded = recorded.borrow();
        for i in location..location + length {
            let command = usize::try_from(i).ok().and_then(|i| recorded.get(i));
            let Some(command) = command else {
                return Err(fail(QUEUE_OP, ErrorKind::InvalidArgument, "indirect command index is out of range"));
            };
            if let Some(entry) = &command.pipeline {
                self.bind_pipeline(entry)?;
            }
            for (_, slot, offset, buffer) in &command.buffers {
                self.bind_buffer(*slot, *offset, buffer)?;
            }
            match &command.draw {
                Some(IcbDraw::Draw { primitive, first, count, instances }) => self.draw(*primitive, *first, *count, *instances)?,
                Some(IcbDraw::Indexed { primitive, index_type, buffer, offset, count, instances }) => {
                    self.draw_indexed_entry(*primitive, *index_type, buffer, *offset, *count, *instances)?
                }
                None => (),
            }
        }
        Ok(())
    }
    /// The app's next pass on the same (readopted) command buffer: an adopted pass is the buffer and its size, nothing allocated.
    fn readopt(&mut self, native: NativePass) -> Result<bool, Error> {
        if !self.borrowed { return Ok(false); }
        let same = self.cmds.commands.borrow().as_ref().is_some_and(|commands| !native.vk_command_buffer.is_null() && native.vk_command_buffer == commands.native());
        if !same { return Ok(false); }
        (self.width, self.height, self.scale) = (native.width_px, native.height_px, native.scale);
        Ok(true)
    }
    fn end_render(&self) -> Result<(), Error> {
        if self.borrowed { return Ok(()); }
        self.cmds.run(QUEUE_OP, &mut |c| {
            c.render_end();
            Ok(())
        })
    }
    fn retain_for_reuse(&mut self) -> bool { !self.borrowed }
    fn reload(&mut self, load: Load, (r, g, b, a): (f64, f64, f64, f64)) -> bool {
        for color in &mut self.attachments { (color.load, color.clear) = (load_index(load), [r, g, b, a]); }
        !self.borrowed
    }
    fn restart(&mut self) -> Result<bool, Error> {
        if self.borrowed { return Ok(false); }
        let mut depth=self.depth.clone();
        self.cmds.run(QUEUE_OP,&mut |c| c.render_begin(&self.attachments,depth.take(),vk::Size { width:self.width,height:self.height }))?;
        Ok(true)
    }
}

fn render_encoder(cmds: &Rc<Cmds>, target: &DriverRenderTarget) -> Result<Box<dyn DriverRenderEncoder>, Error> {
    const OP: &str = QUEUE_OP;
    let mut attachments = Vec::with_capacity(target.target_colors.len());
    for color in &target.target_colors {
        let texture = texture_entry(OP, &*color.color)?.texture.clone();
        let resolve = match &color.color_resolve {
            None => None,
            Some(resolve) => Some(texture_entry(OP, &**resolve)?.texture.clone()),
        };
        let (r, g, b, a) = color.color_clear;
        attachments.push(vk::ColorAttachment {
            texture, resolve, load: load_index(color.color_load), store: store_index(color.color_store),
            clear: [r, g, b, a],
        });
    }
    let depth_attachment = match &target.target_depth {
        None => None,
        Some(depth) => Some(vk::DepthAttachment {
            texture: texture_entry(OP, &*depth.depth)?.texture.clone(),
            load: load_index(depth.depth_load), store: store_index(depth.depth_store), clear: depth.depth_clear,
        }),
    };
    let size = vk::Size { width: target.target_width as u32, height: target.target_height as u32 };
    cmds.run(OP, &mut |c| c.render_begin(&attachments, depth_attachment.clone(), size))?;
    Ok(Box::new(Render { cmds: cmds.clone(), borrowed: false, width: size.width, height: size.height, scale: 1.0, attachments, depth:depth_attachment }))
}

struct CommandsHandle {
    cmds: Rc<Cmds>,
}

impl DriverCommands for CommandsHandle {
    /// Dropping the native wrapper records its closing barrier in the app's command buffer, which must still be recording: so it
    /// goes now, and `readopt` makes the next one.
    fn settle(&mut self) { self.cmds.commands.borrow_mut().take(); }
    /// The app's next command buffer in these adopted commands' objects: a native wrapper is made anew, the Rust objects stay.
    fn readopt(&mut self, native: NativeCommands) -> Result<bool, Error> {
        if native.vk_command_buffer.is_null() || native.frame_serial == 0 { return Ok(false); }
        let commands = {
            let queue = self.cmds.queue.native(QUEUE_OP)?;
            queue.adopt_commands(native.vk_command_buffer, native.frame_serial, native.inside_pass != 0).map_err(|failure| of_vk(QUEUE_OP, failure))?
        };
        *self.cmds.commands.borrow_mut() = Some(commands);
        Ok(true)
    }
    /// Staged in this command buffer's own arena, released with it (adopted: when the app retires the frame).
    fn write_texture(&self, resource: &dyn DriverResource, write: &TextureRead, bytes: &[u8]) -> Result<(), Error> {
        const OP: &str = "Ogpu_vulkan.write_texture_on";
        let texture = texture_entry(OP, resource)?;
        if !write.belongs_to(&texture.descriptor) { return Err(fail(OP, ErrorKind::InvalidArgument, "upload belongs to another texture")); }
        let region = write.region();
        let args = vk::BlitDescriptor { buffer_offset: 0, bytes_per_row: write.bytes_per_row() as u32,
            texel_bytes: types::texel_bytes(texture.descriptor.format) as u32, mip_level: write.mip_level() as u32, x: region.x as i32, y: region.y as i32,
            z: region.z as i32, width: region.width as u32, height: region.height as u32, depth: region.depth as u32 };
        self.cmds.run(OP, &mut |commands| commands.write_texture(&texture.texture, bytes, args))
    }
    fn blit_texture(&self, source: &dyn DriverResource, target: &dyn DriverResource, rects: Option<&[ogpu_core::render_pass::Rect]>) -> Result<(), Error> {
        const OP: &str = "Ogpu_vulkan.blit_texture";
        let (source, target) = (texture_entry(OP, source)?, texture_entry(OP, target)?);
        self.cmds.run(OP, &mut |commands| {
            let Some(rects) = rects else { return commands.blit(&source.texture, &target.texture, None); };
            for rects in rects.chunks(16) {
                let mut native = [vk::Rect { x: 0, y: 0, width: 0, height: 0 }; 16];
                for (to, r) in native.iter_mut().zip(rects) {
                    *to = vk::Rect { x: r.x as i32, y: r.y as i32, width: r.width as i32, height: r.height as i32 };
                }
                commands.blit(&source.texture, &target.texture, Some(&native[..rects.len()]))?;
            }
            Ok(())
        })
    }
    fn native_commands(&self) -> Result<NativeCommands, Error> {
        let commands = self.cmds.commands.borrow();
        let Some(commands) = commands.as_ref() else { return Err(fail(QUEUE_OP, ErrorKind::InvalidState, "commands are finished")); };
        Ok(NativeCommands { size: std::mem::size_of::<NativeCommands>() as u32, vk_command_buffer: commands.native(), ..Default::default() })
    }
    fn adopt_render_encoder(&self, native: NativePass, _target: &DriverRenderTarget) -> Result<Box<dyn DriverRenderEncoder>, Error> {
        let commands = self.cmds.commands.borrow();
        let Some(commands) = commands.as_ref() else { return Err(fail(QUEUE_OP, ErrorKind::InvalidState, "commands are finished")); };
        if native.vk_command_buffer.is_null() || native.vk_command_buffer != commands.native() {
            return Err(fail(QUEUE_OP, ErrorKind::InvalidArgument, "pass command buffer does not match adopted commands"));
        }
        Ok(Box::new(Render { cmds: self.cmds.clone(), borrowed: true, width: native.width_px, height: native.height_px, scale: native.scale, attachments:Vec::new(), depth:None }))
    }
    fn compute_encoder(&self) -> Result<Box<dyn DriverComputeEncoder>, Error> {
        compute_encoder(&self.cmds)
    }
    fn accel_encoder(&self) -> Result<Box<dyn DriverAccelEncoder>, Error> {
        accel_encoder(&self.cmds)
    }
    fn blit_encoder(&self) -> Result<Box<dyn DriverBlitEncoder>, Error> {
        blit_encoder(&self.cmds)
    }
    fn render_encoder(&self, target: &DriverRenderTarget) -> Result<Box<dyn DriverRenderEncoder>, Error> {
        render_encoder(&self.cmds, target)
    }
    fn commit(&self) -> Result<Receipt, Error> {
        self.cmds.commit_with(QUEUE_OP, &mut |slot| match slot.take() {
            Some(commands) => commands.commit(),
            None => Err(vk::Error { operation: "commands_commit", kind: vk::ErrorKind::InvalidHandle }),
        })
    }
    fn commit_present(&self, source: &dyn DriverResource, frame: DriverFrame) -> Result<Receipt, Error> {
        self.commit_present_damage(source, frame, None)
    }
    fn commit_present_damage(&self, source: &dyn DriverResource, frame: DriverFrame, damage: Option<&[ogpu_core::render_pass::Rect]>) -> Result<Receipt, Error> {
        let source = texture_entry(QUEUE_OP, source)?;
        let Some(surface) = frame.0.downcast_ref::<RefCell<Option<vk::Surface>>>() else {
            return Err(fail(QUEUE_OP, ErrorKind::InvalidState, "frame is not this driver's"));
        };
        self.cmds.commit_with(QUEUE_OP, &mut |slot| {
            let handle_error = || vk::Error { operation: "commit_present", kind: vk::ErrorKind::InvalidHandle };
            let commands = slot.as_mut().ok_or_else(handle_error)?;
            let mut surface = surface.borrow_mut();
            let epoch = surface.as_mut().ok_or_else(handle_error)?.present(commands, &source.texture, damage)?;
            *slot = None;
            Ok(epoch)
        })
    }
    fn abandon(&self) -> Result<(), Error> {
        *self.cmds.commands.borrow_mut() = None;
        Ok(())
    }
    fn rebegin(&mut self) -> Result<(), Error> {
        let native = self.cmds.queue.native(QUEUE_OP)?.begin().map_err(|failure| of_vk(QUEUE_OP, failure))?;
        *self.cmds.commands.borrow_mut() = Some(native);
        Ok(())
    }
    fn spent(&mut self) {
        // commit already took the native slot; shell (Cmds Rc) stays for rebegin.
        *self.cmds.commands.borrow_mut() = None;
    }
}

fn begin_commands(dev: &Rc<Dev>, queue: &Rc<QueueState>) -> Result<Box<dyn DriverCommands>, Error> {
    let native = queue.native(QUEUE_OP)?.begin().map_err(|failure| of_vk(QUEUE_OP, failure))?;
    let cmds = Rc::new(Cmds { dev: dev.clone(), queue: queue.clone(), commands: RefCell::new(Some(native)) });
    Ok(Box::new(CommandsHandle { cmds }))
}

struct NativeQueue {
    dev: Rc<Dev>,
    state: Rc<QueueState>,
}

struct NativeComputeRecording {
    commands: vk::RecordedCompute,
    queue: Rc<QueueState>,
}

impl DriverComputeRecording for NativeComputeRecording {
    fn submit(&self) -> Result<Receipt, Error> {
        let epoch = self.commands.submit().map_err(|failure| of_vk(QUEUE_OP, failure))? as i64;
        self.queue.submitted.set(epoch);
        Ok(Receipt { epoch })
    }
}

fn compute_groups(threads: (i64, i64, i64), local: (i64, i64, i64)) -> (u32, u32, u32) {
    let groups = |threads: i64, group: i64| ((threads + group - 1) / group).max(0) as u32;
    (groups(threads.0, local.0), groups(threads.1, local.1), groups(threads.2, local.2))
}

impl DriverQueue for NativeQueue {
    fn complete_through(&self, epoch: i64) -> Result<(), Error> {
        self.state.native(QUEUE_OP)?.wait(epoch as u64).map_err(|failure| of_vk(QUEUE_OP, failure))
    }
    fn poll_through(&self, epoch: i64) -> Result<bool, Error> {
        let queue = self.state.native(QUEUE_OP)?;
        let done = queue.completed().map_err(|failure| of_vk(QUEUE_OP, failure))? as i64;
        if done >= epoch {
            queue.poll();
        }
        Ok(done >= epoch)
    }
    fn begin_commands(&self) -> Result<Box<dyn DriverCommands>, Error> {
        begin_commands(&self.dev, &self.state)
    }
    fn record_compute(&self, commands: &[DriverComputeCommand]) -> Result<Box<dyn DriverComputeRecording>, Error> {
        let queue = self.state.native(QUEUE_OP)?;
        let mut recording = queue.begin_compute_recording().map_err(|failure| of_vk(QUEUE_OP, failure))?;
        let mut local = (1, 1, 1);
        for command in commands {
            let result = match command {
                DriverComputeCommand::Pipeline(pipeline) => {
                    let entry = pipeline_entry(QUEUE_OP, &**pipeline)?;
                    local = entry.local;
                    recording.set_pipeline(&entry.pipeline)
                }
                DriverComputeCommand::Buffer { slot, resource, offset, size } => {
                    let entry = buffer_entry(QUEUE_OP, &**resource)?;
                    recording.set_buffer_range(*slot as u32, *offset as u64, *size as u64, &entry.buffer.borrow())
                }
                DriverComputeCommand::Bytes(slot, bytes) => recording.set_bytes(*slot as u32, bytes),
                DriverComputeCommand::Dispatch(threads, _) => {
                    let (x, y, z) = compute_groups(*threads, local);
                    recording.dispatch(x, y, z);
                    Ok(())
                }
                DriverComputeCommand::Indirect { arguments, offset, .. } => {
                    let entry = buffer_entry(QUEUE_OP, &**arguments)?;
                    recording.dispatch_indirect(&entry.buffer.borrow(), *offset as u64)
                }
            };
            result.map_err(|failure| of_vk(QUEUE_OP, failure))?;
        }
        Ok(Box::new(NativeComputeRecording { commands: recording.finish(), queue: self.state.clone() }))
    }
    fn adopt_commands(&self, native: NativeCommands) -> Result<Box<dyn DriverCommands>, Error> {
        if native.vk_command_buffer.is_null() || native.frame_serial == 0 {
            return Err(fail(QUEUE_OP, ErrorKind::InvalidArgument, "an adopted Vulkan command buffer needs a handle and a nonzero frame serial"));
        }
        let queue = self.state.native(QUEUE_OP)?;
        let commands = queue.adopt_commands(native.vk_command_buffer, native.frame_serial, native.inside_pass != 0).map_err(|failure| of_vk(QUEUE_OP, failure))?;
        let cmds = Rc::new(Cmds { dev: self.dev.clone(), queue: self.state.clone(), commands: RefCell::new(Some(commands)) });
        Ok(Box::new(CommandsHandle { cmds }))
    }
    fn retire(&self, completed: u64) -> Result<(), Error> {
        self.dev.device(QUEUE_OP)?.retire(completed).map_err(|failure| of_vk(QUEUE_OP, failure))
    }
    fn take_dispatch_timings(&self) -> Vec<ogpu_core::backend::DispatchTiming> {
        self.state.native(QUEUE_OP).ok().map_or_else(Vec::new, |queue| {
            queue.take_dispatch_timings().into_iter().map(|(tag, epoch, seconds)| {
                ogpu_core::backend::DispatchTiming { tag, epoch, seconds }
            }).collect()
        })
    }
    fn gpu_duration(&self, epoch: i64) -> Option<f64> {
        self.state.native(QUEUE_OP).ok().and_then(|queue| queue.duration(epoch as u64))
    }
    #[cfg(target_os = "linux")]
    fn export_sync_file(&self) -> Result<std::os::fd::OwnedFd, Error> {
        const OP: &str = "Ogpu_vulkan.export_sync_file";
        self.dev.device(OP)?.export_sync_file().map_err(|failure| of_vk(OP, failure))
    }
    #[cfg(target_os = "linux")]
    fn fence_next_commit(&self) -> Result<(), Error> {
        const OP: &str = "Ogpu_vulkan.fence_next_commit";
        self.dev.device(OP)?.fence_next_commit().map_err(|failure| of_vk(OP, failure))
    }
    #[cfg(target_os = "linux")]
    fn take_fence(&self) -> Option<std::os::fd::OwnedFd> {
        self.dev.device("Ogpu_vulkan.take_fence").ok()?.take_fence()
    }
    #[cfg(target_os = "linux")]
    fn import_sync_file(&self, fence: std::os::fd::OwnedFd) -> Result<(), Error> {
        const OP: &str = "Ogpu_vulkan.import_sync_file";
        self.dev.device(OP)?.import_sync_file(fence).map_err(|failure| of_vk(OP, failure))
    }
    fn destroy_queue(&self) -> Result<(), Error> {
        let completed = self.state.native(QUEUE_OP)?.completed().map_or(-1, |done| done as i64);
        if completed < self.state.submitted.get() {
            Err(fail(QUEUE_OP, ErrorKind::InvalidState, "queue has commands in flight"))
        } else {
            self.dev.queues.set(self.dev.queues.get() - 1);
            live_add(-1);
            *self.state.queue.borrow_mut() = None;
            Ok(())
        }
    }
}

fn create_queue(dev: &Rc<Dev>) -> Result<Box<dyn DriverQueue>, Error> {
    let device = dev.device(QUEUE_OP)?;
    let native = device.queue().map_err(|failure| of_vk(QUEUE_OP, failure))?;
    live_add(1);
    dev.queues.set(dev.queues.get() + 1);
    let state = Rc::new(QueueState { queue: RefCell::new(Some(native)), submitted: Cell::new(0) });
    Ok(Box::new(NativeQueue { dev: dev.clone(), state }))
}

const SURFACE_OP: &str = "Ogpu_vulkan.surface";

fn immediate(configuration: &Configuration) -> bool {
    configuration.present_mode == PresentMode::Immediate
}

/// A Wayland surface reports no size: the swapchain takes the configuration's drawable size. Windows reports one.
fn wayland_extent(surface: &mut vk::Surface, configuration: &Configuration) {
    if cfg!(target_os = "linux") {
        surface.set_extent(configuration.physical_width as u32, configuration.physical_height as u32);
    }
}

fn surface_stale() -> Error {
    error::make(SURFACE_OP, ErrorKind::StaleHandle, "surface is destroyed")
}

struct SurfaceHandle {
    cell: Rc<RefCell<Option<vk::Surface>>>,
}

impl DriverSurface for SurfaceHandle {
    fn configure(&self, configuration: &ogpu_core::surface::AdmittedConfiguration) -> Result<(), Error> {
        match self.cell.borrow_mut().as_mut() {
            Some(surface) => {
                wayland_extent(surface, configuration);
                surface.configure(immediate(configuration)).map_err(|failure| of_vk(SURFACE_OP, failure))
            }
            None => Err(surface_stale()),
        }
    }
    fn acquire_sync(&self) -> Result<DriverAcquire, Error> {
        let acquired = match self.cell.borrow_mut().as_mut() {
            Some(surface) => surface.acquire(),
            None => return Err(surface_stale()),
        };
        match acquired {
            Ok(vk::Acquire::Image(_)) => {
                Ok(DriverAcquire::Acquired(DriverFrame(self.cell.clone())))
            }
            Ok(vk::Acquire::TimedOut) => Ok(DriverAcquire::Timeout),
            Ok(vk::Acquire::Occluded) => Ok(DriverAcquire::Occluded),
            Err(failure) if failure.kind == vk::ErrorKind::DeviceLost => Ok(DriverAcquire::DeviceLost),
            Err(failure) => Err(of_vk(SURFACE_OP, failure)),
        }
    }
    fn discard(&self, frame: DriverFrame) -> Result<(), Error> {
        if frame.0.downcast_ref::<RefCell<Option<vk::Surface>>>().is_none() {
            return Err(fail(SURFACE_OP, ErrorKind::InvalidState, "frame is not this driver's"));
        }
        if let Some(surface) = self.cell.borrow_mut().as_mut() {
            surface.discard();
        }
        Ok(())
    }
    fn destroy_surface(&self) -> Result<(), Error> {
        live_add(-1);
        *self.cell.borrow_mut() = None;
        Ok(())
    }
    fn set_full_present(&self, on: bool) -> Result<(), Error> {
        self.cell.borrow_mut().as_mut().ok_or_else(surface_stale)?.set_full_present(on);
        Ok(())
    }
    fn drawable_bytes(&self) -> u64 {
        self.cell.borrow().as_ref().map_or(0, vk::Surface::drawable_bytes)
    }
    fn present_stats(&self) -> Result<ogpu_core::backend::PresentStats, Error> {
        Ok(self.cell.borrow().as_ref().ok_or_else(surface_stale)?.present_stats())
    }
    fn capture_presents(&self, bytes: u64) -> Result<(), Error> {
        self.cell.borrow_mut().as_mut().ok_or_else(surface_stale)?.capture(bytes).map_err(|failure| of_vk(SURFACE_OP, failure))
    }
    fn read_capture(&self, out: &mut [u8]) -> Result<(), Error> {
        self.cell.borrow().as_ref().ok_or_else(surface_stale)?.captured(out).map_err(|failure| of_vk(SURFACE_OP, failure))
    }
}

fn create_surface(dev: &Rc<Dev>, configuration: &ogpu_core::surface::AdmittedConfiguration) -> Result<Box<dyn DriverSurface>, Error> {
    let Some(layer) = &configuration.layer else {
        return Err(fail(SURFACE_OP, ErrorKind::Unsupported, "surface needs a native layer token"));
    };
    let device = dev.device(SURFACE_OP)?;
    let mut native = device.surface(layer, layer.owner_id(), layer.generation(), immediate(configuration)).map_err(|failure| of_vk(SURFACE_OP, failure))?;
    wayland_extent(&mut native, configuration);
    live_add(1);
    Ok(Box::new(SurfaceHandle { cell: Rc::new(RefCell::new(Some(native))) }))
}

struct VulkanDevice {
    dev: Rc<Dev>,
    handle: handle::Device,
    capabilities: Caps,
    device_live: Rc<Cell<bool>>,
    owner_lease: RefCell<Option<(*mut c_void, extern "C" fn(*mut c_void))>>,
}

impl Drop for VulkanDevice {
    fn drop(&mut self) {
        if let Some((token, release)) = self.owner_lease.get_mut().take() { release(token); }
    }
}

impl DriverDevice for VulkanDevice {
    fn device_handle(&self) -> handle::Device {
        self.handle.clone()
    }
    fn capabilities(&self) -> Caps {
        self.capabilities
    }
    fn native(&self) -> Result<NativeDevice, Error> {
        describe(&*self.dev.device("Ogpu_vulkan.native")?, self.dev.number)
    }
    fn wrap_texture(&self, native: NativeTexture) -> Result<Box<dyn DriverResource>, Error> {
        const OP: &str = "Ogpu_vulkan.wrap_texture";
        let format = match native.format { 0 => types::TextureFormat::R8Unorm, 1 => types::TextureFormat::Rgba8Unorm,
            2 => types::TextureFormat::Bgra8Unorm, 3 => types::TextureFormat::Bgra8UnormSrgb,
            4 => types::TextureFormat::Rgba16Float, 5 => types::TextureFormat::Rgba32Float,
            7 => types::TextureFormat::R16Float, 8 => types::TextureFormat::Rg16Float, 9 => types::TextureFormat::R32Float, 10 => types::TextureFormat::Rg8Unorm,
            11 => types::TextureFormat::Rgb10a2Unorm, 12 => types::TextureFormat::Bgr10a2Unorm, 13 => types::TextureFormat::R16Unorm, 14 => types::TextureFormat::Rg16Unorm,
            _ => return Err(fail(OP, ErrorKind::InvalidArgument, "unsupported shared texture format")) };
        if native.vk_image_view.is_null() || native.width == 0 || native.height == 0 {
            return Err(fail(OP, ErrorKind::InvalidArgument, "shared image view or dimensions are invalid"));
        }
        let (from, own) = (native.mtl_texture, self.dev.number);
        if from == ogpu_core::backend::NO_DEVICE || !from.is_null() && !own.is_null() && from != own {
            return Err(fail(OP, ErrorKind::CrossDevice, "shared image view belongs to another device"));
        }
        let descriptor = types::TextureDescriptor { label: None, width: native.width as i64, height: native.height as i64,
            depth: 1, mip_levels: 1, sample_count: 1, format, usage: vec![types::TextureUsage::TextureBinding] };
        let profile = ogpu_core::validation::admit_texture(&self.capabilities, TextureProfile { descriptor, kind: types::TextureKind::Texture2d,
            array_length: 1, storage: StorageMode::Private, cpu_cache: types::CpuCacheMode::DefaultCache,
            hazard_tracking: types::HazardTrackingMode::Default, allow_gpu_optimized_contents: false,
            compression: types::CompressionType::Lossless, swizzle: types::Swizzle::IDENTITY })?;
        let native_desc = vk::TextureDescriptor { width: native.width, height: native.height, depth: 1, mip_levels: 1, samples: 1,
            format: native.format as i32, storage: false, attachment: false };
        let texture = self.dev.device(OP)?.wrap_texture_view(native.vk_image_view, native_desc).map_err(|failure| of_vk(OP, failure))?;
        live_add(1);
        Ok(Box::new(TextureResource { id: self.dev.token(), number: self.dev.number, profile: profile.clone(), entry: Rc::new(TextureEntry { texture, descriptor: profile }) }))
    }
    fn allocated_size(&self) -> i64 {
        let memory = self.dev.device("Ogpu_vulkan.memory").ok().and_then(|device| device.memory().ok());
        memory.map_or(0, |m| m.live_bytes as i64)
    }
    fn recommended_working_set(&self) -> i64 {
        let memory = self.dev.device("Ogpu_vulkan.memory").ok().and_then(|device| device.memory().ok());
        memory.map_or(0, |m| m.device_local_budget as i64)
    }
    fn create_buffer(&self, descriptor: &AdmittedBuffer) -> Result<Box<dyn DriverResource>, Error> {
        if !descriptor.admitted_for(&self.capabilities) {
            return Err(fail("Ogpu_vulkan.create_buffer", ErrorKind::CrossDevice, "descriptor was admitted for different device capabilities"));
        }
        let memory = match descriptor.storage { StorageMode::Shared => Memory::Shared, StorageMode::Private => Memory::DeviceLocal,
            _ => return Err(fail("Ogpu_vulkan.create_buffer", ErrorKind::Unsupported, "native storage mode is unavailable in Vulkan")) };
        create_buffer(&self.dev, memory, descriptor.kind == ogpu_core::validation::BufferKind::Host, &descriptor.descriptor)
    }
    fn create_mapped_buffer(&self, descriptor: &AdmittedBuffer) -> Result<DriverMapped, Error> {
        if !descriptor.admitted_for(&self.capabilities) {
            return Err(fail("Ogpu_vulkan.create_mapped_buffer", ErrorKind::CrossDevice, "descriptor was admitted for different device capabilities"));
        }
        create_mapped_buffer(&self.dev, &descriptor.descriptor)
    }
    fn create_texture(&self, descriptor: &AdmittedTexture) -> Result<Box<dyn DriverResource>, Error> {
        register_texture(&self.dev, descriptor)
    }
    fn create_library(&self, shader: &Shader) -> Result<Box<dyn DriverLibrary>, Error> {
        create_library(&self.dev, shader)
    }
    fn warm_library(&self, _shader: &Shader) -> Option<Warm> {
        None
    }
    fn create_accel(&self, descriptor: &DriverAccelDescriptor) -> Result<Box<dyn DriverAccel>, Error> {
        create_accel(&self.dev, descriptor)
    }
    // Vulkan stores a 24-bit user id and 8-bit mask together; motion records are the portable
    // 44-byte keyframe layout consumed when swept instance AABBs are built.
    fn instance_layout(&self, kind: InstanceKind) -> Vec<i64> {
        match kind {
            InstanceKind::UserIdInstances => vec![68, 0, -1, 52, 56, 48, -1, -1, -1, -1, -1, -1],
            InstanceKind::GpuUserIdInstances => vec![64, 0, 48, 52, 60, 56, -1, -1, -1, -1, -1, -1],
            InstanceKind::MotionInstances => vec![44, -1, -1, 0, 4, 8, 12, 16, 20, 24, 28, 32],
        }
    }
    fn create_sampler(&self, descriptor: &ogpu_core::validation::AdmittedSampler) -> Result<Box<dyn DriverSampler>, Error> {
        create_sampler(&self.dev, descriptor)
    }
    fn create_render_pipeline(&self, options: RenderPipelineOptions, descriptor: &RenderDescriptor, _admitted: &ogpu_core::pipeline::AdmittedRenderPipeline) -> Result<Box<dyn DriverPipeline>, Error> {
        if !_admitted.admitted_for(&self.capabilities) {
            return Err(fail("Ogpu_vulkan.create_render_pipeline", ErrorKind::CrossDevice, "descriptor was admitted for different device capabilities"));
        }
        create_render_pipeline(&self.dev, options, descriptor)
    }
    fn create_icb(&self, profile: &ogpu_core::validation::AdmittedIcb) -> Result<Box<dyn DriverIcb>, Error> {
        create_icb(profile)
    }
    fn create_argument(&self, _pipeline: &dyn DriverPipeline, _stage: ShaderStage, _index: ogpu_core::validation::AdmittedSlot) -> Result<Box<dyn DriverArgument>, Error> {
        create_argument()
    }
    fn create_queue(&self) -> Result<Box<dyn DriverQueue>, Error> {
        create_queue(&self.dev)
    }
    fn create_surface(&self, configuration: &ogpu_core::surface::AdmittedConfiguration) -> Result<Box<dyn DriverSurface>, Error> {
        create_surface(&self.dev, configuration)
    }
    #[cfg(target_os = "linux")]
    fn external(&self) -> ogpu_core::dmabuf::External {
        self.dev.device("Ogpu_vulkan.external").map_or_else(|_| Default::default(), |device| device.external())
    }
    fn trim(&self) { if let Ok(device) = self.dev.device("Ogpu_vulkan.trim") { device.trim(); } }
    fn wants_trim(&self) -> bool { self.dev.device("Ogpu_vulkan.wants_trim").is_ok_and(|device| device.wants_trim()) }
    fn hold_reclaim(&self, duration: std::time::Duration) {
        if let Ok(device) = self.dev.device("Ogpu_vulkan.hold_reclaim") { device.hold_reclaim(duration); }
    }
    fn free_between_frames(&self) { if let Ok(device) = self.dev.device("Ogpu_vulkan.free_between_frames") { device.free_between_frames(); } }
    #[cfg(target_os = "linux")]
    fn dmabuf_formats(&self) -> Vec<ogpu_core::dmabuf::Format> {
        self.dev.device("Ogpu_vulkan.dmabuf_formats").ok().and_then(|device| device.dmabuf_formats().ok()).unwrap_or_default()
    }
    #[cfg(target_os = "linux")]
    fn import_dmabuf(&self, descriptor: &AdmittedTexture, dmabuf: &ogpu_core::dmabuf::Dmabuf, render: bool) -> Result<Box<dyn DriverResource>, Error> {
        const OP: &str = "Ogpu_vulkan.import_dmabuf";
        if !descriptor.admitted_for(&self.capabilities) {
            return Err(fail(OP, ErrorKind::CrossDevice, "descriptor was admitted for different device capabilities"));
        }
        let texture = self.dev.device(OP)?.import_dmabuf(descriptor, dmabuf, render).map_err(|failure| of_vk(OP, failure))?;
        live_add(1);
        Ok(Box::new(TextureResource { id: self.dev.token(), number: self.dev.number, profile: descriptor.clone(), entry: Rc::new(TextureEntry { texture, descriptor: descriptor.clone() }) }))
    }
    fn destroy_device(&self) -> Result<(), Error> {
        if self.dev.queues.get() != 0 {
            return Err(fail("Ogpu_vulkan.destroy_device", ErrorKind::InvalidState, "device has active queues"));
        }
        // An adopted device frees its garbage now: the app must have retired every frame it recorded into.
        if self.dev.device("Ogpu_vulkan.destroy_device")?.release_check().is_err() {
            return Err(fail("Ogpu_vulkan.destroy_device", ErrorKind::InvalidState, "app frames this adopted device recorded into are not retired"));
        }
        self.device_live.set(false);
        // Natives leaked past their owners go with the device.
        *self.dev.device.borrow_mut() = None;
        handle::destroy_device(&self.handle);
        if let Some((token, release)) = self.owner_lease.borrow_mut().take() { release(token); }
        Ok(())
    }
}

fn create_device(device_live: &Rc<Cell<bool>>, validation: (bool, bool), rays: bool) -> Result<Box<dyn DriverDevice>, Error> {
    const OP: &str = "Ogpu_vulkan.create_device";
    if device_live.get() {
        return Err(fail(OP, ErrorKind::InvalidState, "adapter already owns a live device"));
    }
    let warm = if rays { None } else { take_warm(None) };
    let device = match warm {
        Some(device) => device,
        None => vk::Device::create(validation.0, validation.1, rays).map_err(|failure| of_vk(OP, failure))?,
    };
    device_live.set(true);
    let facts = match device.facts().map_err(|failure| of_vk(OP, failure)) {
        Ok(facts) => facts,
        Err(failure) => {
            device_live.set(false);
            return Err(failure);
        }
    };
    let handle = handle::create_device();
    let dev = Rc::new(Dev {
        number: std::ptr::without_provenance_mut(handle::device_id(&handle) as usize),
        device: RefCell::new(Some(Rc::new(device))),
        next: Cell::new(1),
        queues: Cell::new(0),
        max_invocations: facts.max_invocations as i64,
    });
    let capabilities = facts.capabilities();
    Ok(Box::new(VulkanDevice { dev, handle, capabilities, device_live: device_live.clone(), owner_lease: RefCell::new(None) }))
}

fn adopt_device(native: &NativeDevice, lease: (*mut c_void, extern "C" fn(*mut c_void))) -> Result<Box<dyn DriverDevice>, Error> {
    const OP: &str = "Ogpu_vulkan.adopt";
    let handles = vk::NativeHandles { instance: native.instance, physical_device: native.physical_device, device: native.device,
        queue: native.queue, queue_family: native.queue_family, api_version: native.api_version, features: native.features,
        get_instance_proc_addr: native.get_instance_proc_addr, pipeline_cache: native.pipeline_cache };
    let device = vk::Device::adopt(handles).map_err(|failure| of_vk(OP, failure))?;
    let facts = device.facts().map_err(|failure| of_vk(OP, failure))?;
    let dev = Rc::new(Dev { number: native.mtl_device, device: RefCell::new(Some(Rc::new(device))), next: Cell::new(1), queues: Cell::new(0), max_invocations: facts.max_invocations as i64 });
    Ok(Box::new(VulkanDevice { dev, handle: handle::create_device(), capabilities: facts.capabilities(), device_live: Rc::new(Cell::new(true)), owner_lease: RefCell::new(Some(lease)) }))
}

struct VulkanDriver {
    device_live: Rc<Cell<bool>>,
    validation: (bool, bool),
    rays: bool,
    adopted: RefCell<Option<Box<dyn DriverDevice>>>,
}

impl Driver for VulkanDriver {
    fn create_device(&self) -> Result<Box<dyn DriverDevice>, Error> {
        if let Some(device) = self.adopted.borrow_mut().take() { return Ok(device); }
        create_device(&self.device_live, self.validation, self.rays)
    }
}

/// The driver: one live device at a time, validation as `RAYS_VULKAN_VALIDATION` says (`fatal`, `on`).
pub fn create() -> Box<dyn Driver> {
    create_with_validation(validation_mode())
}

/// The driver for an app that only draws UI: its device has no ray tracing, so NVIDIA's driver leaves its ray tracing and CUDA
/// libraries out of the process.
pub fn create_for_ui() -> Box<dyn Driver> {
    driver(validation_mode(), false)
}

/// The device's description for [`adopt`], with a lease that keeps nothing.
fn lent(device: &vk::Device) -> Result<NativeDevice, Error> {
    extern "C" fn keep(_: *mut c_void) {}
    let native = describe(device, std::ptr::null_mut())?;
    Ok(NativeDevice { owner_token: std::ptr::NonNull::dangling().as_ptr(), release_owner: Some(keep), ..native })
}

fn describe(device: &vk::Device, number: *mut c_void) -> Result<NativeDevice, Error> {
    let native = device.native_handles().map_err(|failure| of_vk("Ogpu_vulkan.native", failure))?;
    Ok(NativeDevice { size: std::mem::size_of::<NativeDevice>() as u32, backend: NATIVE_VULKAN,
        instance: native.instance, physical_device: native.physical_device, device: native.device, queue: native.queue,
        queue_family: native.queue_family, api_version: native.api_version, features: native.features,
        get_instance_proc_addr: native.get_instance_proc_addr, pipeline_cache: native.pipeline_cache,
        mtl_device: number, ..Default::default() })
}

type Opening = std::sync::mpsc::Receiver<Result<vk::Device, vk::Error>>;
/// The device being opened and the thread that opens it: a [`Warmup`] closes only its own.
static WARM: std::sync::Mutex<Option<(std::thread::ThreadId, Opening)>> = std::sync::Mutex::new(None);

/// The device a [`Warmup`] opened, once it is open. None if there is none or it failed: the caller opens its own and reports why.
/// With `of`, only the one that thread opens.
fn take_warm(of: Option<std::thread::ThreadId>) -> Option<vk::Device> {
    let (_, opening) = WARM.lock().unwrap_or_else(|e| e.into_inner()).take_if(|(thread, _)| of.is_none_or(|of| of == *thread))?;
    opening.recv().ok()?.ok()
}

/// A device for [`create_for_ui`] being opened on another thread, which loading the driver makes slow. The next UI device on any
/// thread takes it. Drop this after that device: the thread lives until then. NVIDIA's driver takes 10 ms to forget a thread, and when one
/// that used it ends while another is in vkDestroyDevice, both can wait for each other forever (620.85.02). Dropping it closes a device
/// nobody took, so the process never ends inside the driver; it waits for an opening that still runs.
pub struct Warmup { thread: Option<(std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>)>, opened: std::sync::Arc<Opened> }

#[derive(Default)]
struct Opened(std::sync::Mutex<OpenedState>);
#[derive(Default)]
struct OpenedState { opened: Moment, ready: Moment, /* the device for another thread */ second: Option<vk::Device>, pair: Option<vk::Pair> }
#[derive(Default)]
struct Moment { come: bool, waiting: Option<Box<dyn FnOnce() + Send>> }

impl Opened {
    fn state(&self) -> std::sync::MutexGuard<'_, OpenedState> { self.0.lock().unwrap_or_else(|e| e.into_inner()) }
    fn come(&self, moment: fn(&mut OpenedState) -> &mut Moment) {
        let waiting = { let mut state = self.state(); let moment = moment(&mut state); moment.come = true; moment.waiting.take() };
        if let Some(wake) = waiting { wake(); }
    }
    fn when(&self, moment: fn(&mut OpenedState) -> &mut Moment, wake: Box<dyn FnOnce() + Send>) {
        let mut state = self.state();
        let moment = moment(&mut state);
        if !moment.come { moment.waiting = Some(wake); return; }
        drop(state);
        wake();
    }
}

/// The opening is over, also when it panicked: nobody waits for it forever.
struct Over(std::sync::Arc<Opened>);
impl Drop for Over { fn drop(&mut self) { self.0.come(|state| &mut state.opened); self.0.come(|state| &mut state.ready); } }

impl Warmup {
    /// None when one is already open or the thread cannot start; the device is then opened when it is needed.
    pub fn start() -> Option<Self> { Self::start_with_cache(None) }

    /// The same with a file that keeps the compiled pipelines for the next process. `Graphics::trim` writes it when it lacks some.
    pub fn start_with_cache(cache: Option<Cache>) -> Option<Self> { Self::open(cache, false, None) }

    /// The same with a second device for another thread, which [`Warmup::take_second`] gives. Opening it here costs next to nothing;
    /// NVIDIA's driver would take 100 ms for one of its own, and hold up the UI's thread meanwhile.
    pub fn start_for_two(cache: Option<Cache>) -> Option<Self> { Self::open(cache, true, None) }

    /// The same as [`Warmup::start_with_cache`], or with `two` as [`Warmup::start_for_two`], and calls `prepare` on the opening thread
    /// with the UI's device before the UI has it. What compiles pipelines there leaves them in the device's cache, so the UI's thread
    /// need not wait for the compiler. The device is only lent: `prepare` must have destroyed all it made when it returns. The second
    /// device does not wait for it: [`Warmup::when_opened`].
    pub fn start_prepared(cache: Option<Cache>, two: bool, prepare: fn(NativeDevice)) -> Option<Self> { Self::open(cache, two, Some(prepare)) }

    fn open(cache: Option<Cache>, two: bool, prepare: Option<fn(NativeDevice)>) -> Option<Self> {
        let mut warm = WARM.lock().unwrap_or_else(|e| e.into_inner());
        if warm.is_some() { return None; }
        let (validation, fatal) = validation_mode();
        let (opened, opening) = std::sync::mpsc::sync_channel(1);
        let (end, ended) = std::sync::mpsc::channel();
        let ready = std::sync::Arc::new(Opened::default());
        let tell = ready.clone();
        let thread = std::thread::Builder::new().name("vulkan-open".into()).spawn(move || {
            let over = Over(tell);
            let (first, second) = if two {
                match vk::Device::create_two(validation, fatal, false, cache.as_ref()) { Ok((first, second)) => (Ok(first), second), Err(error) => (Err(error), None) }
            } else {
                (vk::Device::create_with_cache(validation, fatal, false, cache.as_ref()), None)
            };
            { let mut state = over.0.state(); state.pair = second.as_ref().and_then(vk::Device::pair); state.second = second; }
            over.0.come(|state| &mut state.opened);
            if let (Some(prepare), Ok(Ok(native))) = (prepare, first.as_ref().map(lent)) { prepare(native); }
            let _ = opened.send(first);
            drop(over);
            let _ = ended.recv();
        }).ok()?;
        *warm = Some((thread.thread().id(), opening));
        Some(Self { thread: Some((end, thread)), opened: ready })
    }

    /// Whether the next UI device can be had without waiting for the driver, or the opening failed.
    pub fn ready(&self) -> bool { self.opened.state().ready.come }

    /// Whether [`Warmup::take_second`] has its answer: the driver is open, or that failed. The UI's device may still be prepared.
    pub fn opened(&self) -> bool { self.opened.state().opened.come }

    /// The device for another thread, once `opened` is true. It shares the UI's driver device and queue and has memory and objects of
    /// its own (see [`vk::Device::create_two`]). None without [`Warmup::start_for_two`], or if it could not be made: open one
    /// with [`vk::Device::create`] then. Drop it on the other thread and join that before the UI's device closes: a debug build
    /// panics if the thread still runs then, and a release build gives it a moment to end.
    pub fn take_second(&self) -> Option<vk::Device> { self.opened.state().second.take() }

    /// Calls `wake` once, on the opening thread, when `ready` turns true; at once if it is.
    pub fn when_ready(&self, wake: Box<dyn FnOnce() + Send>) { self.opened.when(|state| &mut state.ready, wake); }

    /// The same for `opened`.
    pub fn when_opened(&self, wake: Box<dyn FnOnce() + Send>) { self.opened.when(|state| &mut state.opened, wake); }
}

impl Drop for Warmup {
    fn drop(&mut self) {
        let Some((end, thread)) = self.thread.take() else { return };
        drop(take_warm(Some(thread.thread().id())));
        drop(self.take_second());
        // The other thread closes the driver's device when it likes, and no thread that used that may end meanwhile: this one stays.
        if self.opened.state().pair.as_ref().is_some_and(|pair| !pair.closed()) { std::mem::forget(end); return; }
        drop(end);
        let _ = thread.join();
    }
}

/// The same as [`create`] with validation named: (enabled, fatal).
pub fn create_with_validation(validation: (bool, bool)) -> Box<dyn Driver> { driver(validation, true) }

fn driver(validation: (bool, bool), rays: bool) -> Box<dyn Driver> {
    Box::new(VulkanDriver { device_live: Rc::new(Cell::new(false)), validation, rays, adopted: RefCell::new(None) })
}

pub fn adopt(mut native: NativeDevice) -> Result<Box<dyn Driver>, Error> {
    const OP: &str = "Ogpu_vulkan.adopt";
    let token = native.owner_token;
    let release = native.release_owner;
    native.owner_token = std::ptr::null_mut();
    native.release_owner = None;
    let Some(release) = release.filter(|_| !token.is_null()) else {
        return Err(fail(OP, ErrorKind::InvalidArgument, "native device owner lease is missing"));
    };
    let result = if native.backend != NATIVE_VULKAN || native.size < std::mem::size_of::<NativeDevice>() as u32
        || native.features & crate::REQUIRED_FOR_UI != crate::REQUIRED_FOR_UI {
        Err(fail(OP, ErrorKind::InvalidArgument, "native device descriptor is invalid"))
    } else {
        adopt_device(&native, (token, release))
    };
    match result {
        Ok(device) => Ok(Box::new(VulkanDriver { device_live: Rc::new(Cell::new(true)), validation: (false, false), rays: false, adopted: RefCell::new(Some(device)) })),
        Err(error) => { release(token); Err(error) }
    }
}
