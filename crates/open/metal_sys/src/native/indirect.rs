use super::{Error, Handle, NativeHandle};

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct IndirectCommandBufferDescriptor {
    pub command_types: i64,
    pub inherit_buffers: u8,
    pub inherit_pipeline_state: u8,
    pub max_vertex_buffer_bind_count: i64,
    pub max_fragment_buffer_bind_count: i64,
    pub max_kernel_buffer_bind_count: i64,
    pub support_ray_tracing: u8,
    pub support_dynamic_attribute_stride: u8,
    pub max_kernel_threadgroup_memory_bind_count: i64,
    pub max_object_buffer_bind_count: i64,
    pub max_mesh_buffer_bind_count: i64,
    pub max_object_threadgroup_memory_bind_count: i64,
    pub inherit_depth_stencil_state: u8,
    pub inherit_depth_bias: u8,
    pub inherit_depth_clip_mode: u8,
    pub inherit_cull_mode: u8,
    pub inherit_front_facing_winding: u8,
    pub inherit_triangle_fill_mode: u8,
    pub support_color_attachment_mapping: u8,
}

pub fn create_indirect_command_buffer(device: &Handle, profile: &ogpu_core::validation::AdmittedIcb) -> Result<Handle, Error> {
    #[cfg(target_vendor = "apple")]
    {
        let d = profile.descriptor();
        let descriptor = IndirectCommandBufferDescriptor {
            command_types: profile.command_types_bits(),
            inherit_buffers: u8::from(d.inherit_buffers),
            inherit_pipeline_state: u8::from(d.inherit_pipeline_state),
            max_vertex_buffer_bind_count: d.max_vertex_buffer_bind_count as i64,
            max_fragment_buffer_bind_count: d.max_fragment_buffer_bind_count as i64,
            max_kernel_buffer_bind_count: d.max_kernel_buffer_bind_count as i64,
            support_ray_tracing: u8::from(d.support_ray_tracing),
            support_dynamic_attribute_stride: u8::from(d.support_dynamic_attribute_stride),
            max_kernel_threadgroup_memory_bind_count: d.max_kernel_threadgroup_memory_bind_count as i64,
            max_object_buffer_bind_count: d.max_object_buffer_bind_count as i64,
            max_mesh_buffer_bind_count: d.max_mesh_buffer_bind_count as i64,
            max_object_threadgroup_memory_bind_count: d.max_object_threadgroup_memory_bind_count as i64,
            inherit_depth_stencil_state: u8::from(d.inherit_depth_stencil_state),
            inherit_depth_bias: u8::from(d.inherit_depth_bias),
            inherit_depth_clip_mode: u8::from(d.inherit_depth_clip_mode),
            inherit_cull_mode: u8::from(d.inherit_cull_mode),
            inherit_front_facing_winding: u8::from(d.inherit_front_facing_winding),
            inherit_triangle_fill_mode: u8::from(d.inherit_triangle_fill_mode),
            support_color_attachment_mapping: u8::from(d.support_color_attachment_mapping),
        };
        let max_command_count = profile.capacity() as u64;
        // shared storage, hazard tracked: commands are encoded from the CPU (`indirectRenderCommandAtIndex:`), which Metal refuses on a
        // private-storage buffer (the debug layer asserts)
        let options = 2 << 8;
        use std::ffi::c_char;
        let mut output = std::ptr::null_mut();
        let mut message: *const c_char = std::ptr::null();
        let status = unsafe {
            rays_metal_indirect_command_buffer_create(
                device.as_native_ptr()?, &descriptor, max_command_count, options, &mut output, &mut message,
            )
        };
        if status != 0 { return Err(unsafe { Error::from_native(status, message) }); }
        unsafe { Handle::from_native(output) }
    }
    #[cfg(not(target_vendor = "apple"))]
    { let _ = (device, profile); Err(Error::Unavailable) }
}

pub fn draw_indexed(
    command:&crate::registry::BoundRenderCommand,primitive:ogpu_core::render_pass::Primitive,index_buffer:&Handle,
    range:&ogpu_core::validation::AdmittedIndexRange,base_vertex:i64,base_instance:u64,
)->Result<(),Error>{
    ogpu_core::validation::validate_base_vertex("Metal.Indirect_command_buffer.draw_indexed",base_vertex)
        .map_err(|failure|Error::InvalidArgument(failure.message.into()))?;
    #[cfg(target_vendor="apple")] {
        use ogpu_core::render_pass::{Primitive,IndexType};
        let primitive=match primitive {Primitive::PointList=>0,Primitive::LineList=>1,Primitive::LineStrip=>2,Primitive::TriangleList=>3,Primitive::TriangleStrip=>4};
        let index_type=match range.index_type(){IndexType::Uint16=>0,IndexType::Uint32=>1};
        let mut message=std::ptr::null();
        let status=unsafe{rays_metal_indirect_render_draw_indexed(command.raw().as_native_ptr()?,command.parent().as_native_ptr()?,command.device_id(),primitive,range.count(),index_type,
            index_buffer.as_native_ptr()?,range.offset(),range.instances(),base_vertex,base_instance,&mut message)};
        if status==0 {Ok(())}else{Err(unsafe{Error::from_native(status,message)})}
    }
    #[cfg(not(target_vendor="apple"))] {let _=(command,primitive,index_buffer,range,base_vertex,base_instance);Err(Error::Unavailable)}
}

#[cfg(target_vendor = "apple")]
unsafe extern "C" {
    fn rays_metal_indirect_command_buffer_create(
        device: *mut NativeHandle,
        descriptor: *const IndirectCommandBufferDescriptor,
        max_command_count: u64,
        options: i64,
        output: *mut *mut NativeHandle,
        message: *mut *const std::ffi::c_char,
    ) -> i32;
    fn rays_metal_indirect_render_draw_indexed(
        command: *mut NativeHandle, icb: *mut NativeHandle, device_id:u64, primitive: i32, index_count: u64, index_type: i32,
        index_buffer: *mut NativeHandle, index_offset: u64, instance_count: u64,
        base_vertex: i64, base_instance: u64, message: *mut *const std::ffi::c_char,
    ) -> i32;
}

// ogpu_metal: execute a range of an indirect command buffer on a render encoder.
#[cfg(target_vendor = "apple")]
unsafe extern "C" {
    fn rays_metal_render_encoder_execute_icb_range(encoder: *mut NativeHandle, icb: *mut NativeHandle, location: u64, length: u64, message: *mut *const std::ffi::c_char) -> i32;
}
pub fn execute_icb_range(encoder: &Handle, icb: &Handle, location: u64, length: u64) -> Result<(), Error> {
    #[cfg(target_vendor = "apple")]
    {
        let mut message: *const std::ffi::c_char = std::ptr::null();
        let status = unsafe { rays_metal_render_encoder_execute_icb_range(encoder.as_native_ptr()?, icb.as_native_ptr()?, location, length, &mut message) };
        if status == 0 { Ok(()) } else { Err(unsafe { Error::from_native(status, message) }) }
    }
    #[cfg(not(target_vendor = "apple"))]
    { let _ = (encoder, icb, location, length); Err(Error::Unavailable) }
}

#[derive(Clone)]
pub struct ComputeBufferBinding {
    pub buffer: Handle,
    pub slot: u64,
    pub offset: u64,
}

#[repr(C)]
struct NativeComputeBufferBinding {
    buffer: *mut NativeHandle,
    slot: u64,
    offset: u64,
}

pub fn record_compute(
    icb: &Handle, index: u64, pipeline: &Handle, bindings: &[ComputeBufferBinding],
    threads: [u64; 3], group: [u64; 3],
) -> Result<(), Error> {
    #[cfg(target_vendor = "apple")]
    {
        let native = native_bindings(bindings)?;
        let mut message = std::ptr::null();
        let status = unsafe {
            rays_metal_icb_record_compute(
                icb.as_native_ptr()?, index, pipeline.as_native_ptr()?, native.as_ptr(), native.len(),
                threads.as_ptr(), group.as_ptr(), &mut message,
            )
        };
        if status == 0 { Ok(()) } else { Err(unsafe { Error::from_native(status, message) }) }
    }
    #[cfg(not(target_vendor = "apple"))]
    { let _ = (icb, index, pipeline, bindings, threads, group); Err(Error::Unavailable) }
}

fn native_bindings(bindings: &[ComputeBufferBinding]) -> Result<Vec<NativeComputeBufferBinding>, Error> {
    bindings.iter().map(|binding| Ok(NativeComputeBufferBinding { buffer: binding.buffer.as_native_ptr()?, slot: binding.slot, offset: binding.offset })).collect()
}

/// One step of a compute replay: a range of the recording's indirect command buffer, or an indirect
/// dispatch encoded directly (indirect compute commands cannot read their size from a buffer).
pub enum ReplayStep {
    Commands { first: u64, count: u64 },
    Indirect { pipeline: Handle, bindings: Vec<ComputeBufferBinding>, arguments: Handle, offset: u64, group: [u64; 3] },
}

#[repr(C)]
struct NativeReplayStep {
    first: u64,
    count: u64,
    /// Null for a command range.
    pipeline: *mut NativeHandle,
    arguments: *mut NativeHandle,
    offset: u64,
    group: [u64; 3],
    binding_first: usize,
    binding_count: usize,
}

/// A compute pass resolved to native pointers once, so each replay is one allocation-free native call.
pub struct ComputeReplay {
    icb: Option<Handle>,
    /// Owns every object the pointers below name.
    _handles: Vec<Handle>,
    resources: Vec<*mut NativeHandle>,
    bindings: Vec<NativeComputeBufferBinding>,
    steps: Vec<NativeReplayStep>,
}

impl ComputeReplay {
    /// `resources` are every buffer the indirect command buffer's commands read or write.
    pub fn new(icb: Option<&Handle>, resources: &[Handle], steps: Vec<ReplayStep>) -> Result<Self, Error> {
        let mut replay = Self { icb: icb.cloned(), _handles: resources.to_vec(), resources: Vec::with_capacity(resources.len()), bindings: Vec::new(), steps: Vec::with_capacity(steps.len()) };
        for resource in resources { replay.resources.push(resource.as_native_ptr()?); }
        for step in steps {
            replay.steps.push(match step {
                ReplayStep::Commands { first, count } => NativeReplayStep {
                    first, count, pipeline: std::ptr::null_mut(), arguments: std::ptr::null_mut(), offset: 0, group: [0; 3], binding_first: 0, binding_count: 0,
                },
                ReplayStep::Indirect { pipeline, bindings, arguments, offset, group } => {
                    let binding_first = replay.bindings.len();
                    replay.bindings.extend(native_bindings(&bindings)?);
                    let step = NativeReplayStep {
                        first: 0, count: 0, pipeline: pipeline.as_native_ptr()?, arguments: arguments.as_native_ptr()?, offset, group, binding_first, binding_count: bindings.len(),
                    };
                    replay._handles.extend([pipeline, arguments]);
                    replay._handles.extend(bindings.into_iter().map(|binding| binding.buffer));
                    step
                }
            });
        }
        Ok(replay)
    }

    /// Encodes the replay in one compute encoder of `command_buffer`.
    pub fn encode(&self, command_buffer: &Handle) -> Result<(), Error> {
        #[cfg(target_vendor = "apple")]
        {
            let icb = match &self.icb { Some(icb) => icb.as_native_ptr()?, None => std::ptr::null_mut() };
            let mut message = std::ptr::null();
            let status = unsafe {
                rays_metal_compute_replay(
                    command_buffer.as_native_ptr()?, icb, self.resources.as_ptr(), self.resources.len(),
                    self.bindings.as_ptr(), self.steps.as_ptr(), self.steps.len(), &mut message,
                )
            };
            if status == 0 { Ok(()) } else { Err(unsafe { Error::from_native(status, message) }) }
        }
        #[cfg(not(target_vendor = "apple"))]
        { let _ = command_buffer; Err(Error::Unavailable) }
    }
}

#[cfg(target_vendor = "apple")]
unsafe extern "C" {
    fn rays_metal_icb_record_compute(
        icb: *mut NativeHandle, index: u64, pipeline: *mut NativeHandle,
        bindings: *const NativeComputeBufferBinding, count: usize, threads: *const u64,
        group: *const u64, message: *mut *const std::ffi::c_char,
    ) -> i32;
    fn rays_metal_compute_replay(
        command_buffer: *mut NativeHandle, icb: *mut NativeHandle, resources: *const *mut NativeHandle, resource_count: usize,
        bindings: *const NativeComputeBufferBinding, steps: *const NativeReplayStep, step_count: usize,
        message: *mut *const std::ffi::c_char,
    ) -> i32;
}
