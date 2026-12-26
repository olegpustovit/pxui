#![allow(unsafe_code)]

use ogpu_core::acceleration::{InstanceKind, GPU_USER_ID_INSTANCE_SIZE};
use std::ffi::{c_char, c_void, CString};
use std::alloc::{alloc_zeroed, dealloc, Layout};
use std::cell::RefCell;
use std::marker::PhantomData;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    NoDevice,
    MissingFeature,
    Unsupported(&'static str),
    VulkanResult(i32),
    InvalidInput(&'static str),
    InvalidHandle,
    WrongDevice,
}

impl Error {
    fn status(code: i32) -> Result<(), Self> {
        match code {
            0 => Ok(()),
            -100000 => Err(Self::NoDevice),
            -100001 => Err(Self::MissingFeature),
            -100002 => Err(Self::Unsupported("a borrowed device or image view never submits, waits or copies: the app owns them")),
            -100003 => Err(Self::InvalidInput("app frames recorded by this device have not been retired")),
            code => Err(Self::VulkanResult(code)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceFacts {
    pub max_buffer_bytes: u64,
    pub max_texture_dimension_1d: u64,
    pub max_texture_dimension_2d: u64,
    pub max_texture_dimension_3d: u64,
    pub max_texture_dimension_cube: u64,
    pub max_texture_array_layers: u64,
    pub sample_counts: u32,
    pub color_sample_counts: u32,
    pub depth_sample_counts: u32,
    pub max_invocations: u32,
    pub device_local_bytes: u64,
    pub api_version: u32,
    pub ray_tracing: bool,
    pub cpu_device: bool,
    pub standard_sample_positions: bool,
}

impl DeviceFacts {
    pub fn capabilities(self) -> ogpu_core::caps::Caps {
        ogpu_core::caps::Caps {
            limits: ogpu_core::caps::Limits {
                max_buffer_size: self.max_buffer_bytes as i64,
                max_texture_dimension_1d: self.max_texture_dimension_1d as i64,
                max_texture_dimension_2d: self.max_texture_dimension_2d as i64,
                max_texture_dimension_3d: self.max_texture_dimension_3d as i64,
                max_texture_dimension_cube: self.max_texture_dimension_cube as i64,
                max_texture_array_layers: self.max_texture_array_layers as i64,
                max_bind_groups: 4,
                sample_counts: self.sample_counts, color_sample_counts: self.color_sample_counts, depth_sample_counts: self.depth_sample_counts,
            },
            compute_pipeline: true,
            render_pipeline: true,
            render_requires_fragment: false,
            ray_tracing: self.ray_tracing,
            ray_tracing_curves: false,
            // only after device_create enables rayQuery and accelerationStructure
            ray_tracing_motion: self.ray_tracing,
            ray_tracing_refit: self.ray_tracing,
            memoryless_attachments: false,
            unified_memory: false,
            cpu_device: self.cpu_device,
            standard_sample_positions: self.standard_sample_positions,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceMemory {
    pub live_bytes: u64,
    pub device_local_budget: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BufferKind { Shared, DeviceLocal }

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding { pub binding: u32, pub kind: i32 }

/// Metadata for the created native allocation; construction accepts only Core admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextureDescriptor {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub mip_levels: u32,
    pub samples: u32,
    pub format: i32,
    pub storage: bool,
    pub attachment: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PipelineDescriptor {
    pub blend: i32,
    pub topology: i32,
    pub color_format: i32,
    pub has_depth: bool,
    pub samples: i32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SamplerDescriptor {
    pub min_filter: i32,
    pub mag_filter: i32,
    pub mip_filter: i32,
    pub address_u: i32,
    pub address_v: i32,
    pub anisotropy: i32,
    pub lod_min: f64,
    pub lod_max: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect { pub x: i32, pub y: i32, pub width: i32, pub height: i32 }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size { pub width: u32, pub height: u32 }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlitDescriptor {
    pub buffer_offset: u64,
    pub bytes_per_row: u32,
    pub texel_bytes: u32,
    pub mip_level: u32,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Acquire { Image(u32), TimedOut, Occluded }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccelerationSizes { pub structure_bytes: u64, pub build_scratch_bytes: u64, pub update_scratch_bytes: u64 }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeometryKind { Triangles, Boxes }

pub struct Geometry {
    pub kind: GeometryKind,
    pub buffer: Buffer,
    pub offset: u64,
    pub stride: u64,
    pub count: u32,
    pub opaque: bool,
    pub duplicate_any_hit: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct NativeFacts { max_buffer: u64, max_texture_1d: u64, max_texture_2d: u64, max_texture_3d: u64, max_texture_cube: u64, max_array_layers: u64, device_local_bytes: u64, sample_counts: u32, color_sample_counts: u32, depth_sample_counts: u32, max_invocations: u32, api_version: u32, ray_tracing: u32, cpu_device: u32, standard_sample_positions: u32 }
#[repr(C)]
#[derive(Default)]
pub struct NativeHandles { pub instance: *mut c_void, pub physical_device: *mut c_void, pub device: *mut c_void, pub queue: *mut c_void, pub queue_family: u32, pub api_version: u32, pub features: u64, pub get_instance_proc_addr: *mut c_void, pub pipeline_cache: *mut c_void }
#[repr(C)]
#[derive(Clone, Copy)]
struct NativePipelineDescriptor { blend: i32, topology: i32, color_format: i32, has_depth: u8, samples: i32 }
#[repr(C)]
#[derive(Clone, Copy)]
struct NativeTextureDescriptor { width:u32,height:u32,depth:u32,mips:u32,samples:u32,format:i32,storage:u8,attachment:u8,volume:u8 }
const _: () = assert!(std::mem::size_of::<NativeTextureDescriptor>() == 28);
#[repr(C)]
#[derive(Clone, Copy)]
struct NativeBlit { offset:u64,bytes_per_row:u32,texel:u32,mip:u32,x:i32,y:i32,z:i32,width:u32,height:u32,depth:u32 }
#[repr(C)]
#[derive(Clone, Copy)]
struct NativeSampler { min:i32,mag:i32,mip:i32,u:i32,v:i32,anisotropy:i32,lod_min:f64,lod_max:f64 }
#[repr(C)]
#[derive(Clone, Copy)]
struct NativeAttachment { texture:*mut c_void,resolve:*mut c_void,load:i32,store:i32,clear:[f64;4] }
#[repr(C)]
#[derive(Clone, Copy)]
struct NativeDepthAttachment { texture:*mut c_void,load:i32,store:i32,clear:f64 }
#[repr(C)]
#[derive(Clone, Copy)]
struct NativeRect { x:i32,y:i32,width:i32,height:i32 }
#[repr(C)]
#[derive(Clone, Copy)]
struct NativeSize { width:u32,height:u32 }
#[repr(C)]
#[derive(Clone, Copy)]
struct NativeGeometry { kind:i32,buffer:*mut c_void,offset:u64,stride:u64,count:u32,opaque:u8,duplicate:u8 }
#[repr(C)]
#[derive(Clone, Copy)]
struct NativeAccelSizes { structure:u64,build_scratch:u64,update_scratch:u64 }

unsafe extern "C" {
    fn rv_device_create(validation: bool, fatal: bool, rays: bool, cache: *const std::ffi::c_char, other: *const std::ffi::c_char, shaders: u64, out: *mut *mut c_void, second: *mut *mut c_void) -> i32;
    fn rv_device_adopt(native: *const NativeHandles, out: *mut *mut c_void) -> i32;
    fn rv_validation_messages() -> i32;
    fn rv_device_facts(device: *mut c_void, out: *mut NativeFacts) -> i32;
    fn rv_device_native(device: *mut c_void, out: *mut NativeHandles) -> i32;
    fn rv_texture_native_view(texture: *mut c_void) -> *mut c_void;
    fn rv_texture_adopt_view(device: *mut c_void, view: *mut c_void, descriptor: *const NativeTextureDescriptor, out: *mut *mut c_void) -> i32;
    fn rv_device_memory(device: *mut c_void, held: *mut u64, budget: *mut u64) -> i32;
    fn rv_device_destroy(device: *mut c_void);
    fn rv_trim(device: *mut c_void);
    fn rv_device_waiting(device: *mut c_void) -> u32;
    fn rv_device_spare(device: *mut c_void) -> u64;
    fn rv_device_wants_trim(device: *mut c_void) -> bool;
    fn rv_hold_reclaim(device: *mut c_void, ms: u32);
    fn rv_free_between_frames(device: *mut c_void);
    fn rv_device_retire(device: *mut c_void, completed: u64) -> i32;
    fn rv_device_release_check(device: *mut c_void) -> i32;
    fn rv_queue_create(device: *mut c_void, out: *mut *mut c_void) -> i32;
    fn rv_queue_completed(queue: *mut c_void, done: *mut u64) -> i32;
    fn rv_queue_wait(queue: *mut c_void, epoch: u64) -> i32;
    fn rv_queue_poll(queue: *mut c_void);
    fn rv_queue_pop_dispatch_timing(queue: *mut c_void, tag: *mut u64, epoch: *mut u64, seconds: *mut f64) -> bool;
    fn rv_queue_duration(queue: *mut c_void, epoch: u64) -> f64;
    fn rv_queue_total_seconds(queue: *mut c_void) -> f64;
    fn rv_queue_destroy(queue: *mut c_void);
    fn rv_queue_copy_texture(queue: *mut c_void, source: *mut c_void, target: *mut c_void, epoch: *mut u64) -> i32;
    fn rv_commands_begin(queue: *mut c_void, reusable: bool, out: *mut *mut c_void) -> i32;
    fn rv_commands_adopt(queue: *mut c_void, command_buffer: *mut c_void, serial: u64, inside_pass: bool, out: *mut *mut c_void) -> i32;
    fn rv_cmd_invalidate(commands: *mut c_void);
    fn rv_cmd_write_texture(commands: *mut c_void, texture: *mut c_void, bytes: *const c_void, args: *const NativeBlit) -> i32;
    fn rv_cmd_blit(commands: *mut c_void, source: *mut c_void, target: *mut c_void, rects: *const Rect, count: u32);
    fn rv_commands_native(commands: *mut c_void) -> *mut c_void;
    fn rv_commands_commit(commands: *mut c_void, epoch: *mut u64) -> i32;
    fn rv_commands_abandon(commands: *mut c_void);
    fn rv_buffer_create(device: *mut c_void, size: u64, kind: i32, out: *mut *mut c_void) -> i32;
    fn rv_buffer_zero(buffer: *mut c_void) -> i32;
    fn rv_buffer_destroy(buffer: *mut c_void);
    fn rv_buffer_write(buffer: *mut c_void, offset: u64, data: *const c_void, length: u64) -> i32;
    fn rv_buffer_read(buffer: *mut c_void, offset: u64, data: *mut c_void, length: u64) -> i32;
    fn rv_buffer_map(buffer: *mut c_void) -> *mut c_void;
    fn rv_buffer_flush_range(buffer: *mut c_void, offset: u64, length: u64) -> i32;
    fn rv_texture_write(texture:*mut c_void,bytes:*const c_void,args:*const NativeBlit)->i32;
    fn rv_buffer_flush(buffer: *mut c_void, data: *const c_void, length: u64) -> i32;
    fn rv_buffer_invalidate(buffer: *mut c_void, data: *mut c_void, length: u64) -> i32;
    fn rv_shader_create(device: *mut c_void, bytes: *const c_void, length: u64, out: *mut *mut c_void) -> i32;
    fn rv_shader_destroy(device: *mut c_void, module: *mut c_void);
    fn rv_compute_pipeline_create(device: *mut c_void,module:*mut c_void,entry:*const c_char,bindings:*const Binding,count:u32,out:*mut *mut c_void)->i32;
    fn rv_render_pipeline_create(device:*mut c_void,vertex:*mut c_void,fragment:*mut c_void,bindings:*const Binding,count:u32,options:*const NativePipelineDescriptor,out:*mut *mut c_void)->i32;
    fn rv_pipeline_destroy(pipeline:*mut c_void);
    fn rv_cmd_set_pipeline(commands:*mut c_void,pipeline:*mut c_void);
    fn rv_cmd_set_buffer_range(commands: *mut c_void, index: i32, offset: u64, size: u64, buffer: *mut c_void) -> i32;
    fn rv_cmd_set_buffer(commands:*mut c_void,index:i32,offset:u64,buffer:*mut c_void)->i32;
    fn rv_cmd_set_bytes(commands:*mut c_void,index:i32,bytes:*const c_void,length:u64)->i32;
    fn rv_cmd_set_texture(commands:*mut c_void,index:i32,texture:*mut c_void)->i32;
    fn rv_cmd_set_sampler(commands:*mut c_void,index:i32,sampler:*mut c_void)->i32;
    fn rv_compute_begin(commands:*mut c_void);
    fn rv_compute_profile_next_dispatch(commands: *mut c_void, tag: u64) -> bool;
    fn rv_compute_dispatch(commands:*mut c_void,x:u32,y:u32,z:u32);
    fn rv_compute_dispatch_indirect(commands:*mut c_void,buffer:*mut c_void,offset:u64);
    fn rv_encoder_end(commands:*mut c_void);
    fn rv_texture_create(device:*mut c_void,desc:*const NativeTextureDescriptor,out:*mut *mut c_void)->i32;
    fn rv_texture_destroy(texture:*mut c_void);
    fn rv_texture_read(texture:*mut c_void,bytes:*mut c_void,bytes_per_row:u64,texel_bytes:u32,every:u32)->i32;
    fn rv_blit_buffer_to_texture(commands:*mut c_void,buffer:*mut c_void,texture:*mut c_void,args:*const NativeBlit);
    fn rv_sampler_create(device:*mut c_void,args:*const NativeSampler,out:*mut *mut c_void)->i32;
    fn rv_sampler_destroy(device:*mut c_void,sampler:*mut c_void);
    fn rv_render_begin(commands:*mut c_void,colors:*const NativeAttachment,count:u32,depth:*const NativeDepthAttachment,size:*const NativeSize)->i32;
    fn rv_render_end(commands:*mut c_void);
    fn rv_render_viewport(commands:*mut c_void,rect:*const NativeRect);
    fn rv_render_scissor(commands:*mut c_void,rect:*const NativeRect);
    fn rv_render_clear(commands:*mut c_void,rects:*const NativeRect,count:u32,color:*const f32);
    fn rv_render_cull(commands:*mut c_void,mode:i32)->i32;
    fn rv_render_winding(commands:*mut c_void,clockwise:bool);
    fn rv_render_depth(commands:*mut c_void,compare:i32,write:bool)->i32;
    fn rv_render_draw(commands:*mut c_void,primitive:i32,first:u32,count:u32,instances:u32)->i32;
    fn rv_render_draw_indexed(commands:*mut c_void,buffer:*mut c_void,primitive:i32,kind:i32,offset:u64,count:u32,instances:u32)->i32;
    fn rv_render_draw_indexed_indirect(commands:*mut c_void,buffer:*mut c_void,arguments:*mut c_void,primitive:i32,kind:i32,offset:u64,args_offset:u64)->i32;
    fn rv_surface_create(device:*mut c_void,hwnd:*mut c_void,immediate:bool,out:*mut *mut c_void)->i32;
    fn rv_surface_set_extent(surface:*mut c_void,width:u32,height:u32);
    fn rv_surface_configure(surface:*mut c_void,immediate:bool)->i32;
    fn rv_surface_acquire(surface:*mut c_void,image:*mut i32)->i32;
    fn rv_surface_discard(surface:*mut c_void);
    fn rv_commit_present(commands:*mut c_void,surface:*mut c_void,source:*mut c_void,copy:*const Rect,copy_count:u32,full:bool,regions:*const Rect,region_count:u32,epoch:*mut u64,committed:*mut bool)->i32;
    fn rv_surface_state(surface:*mut c_void,image_count:*mut u32,width:*mut u32,height:*mut u32,incremental:*mut bool)->u64;
    fn rv_surface_stats(surface:*mut c_void,out:*mut u64);
    fn rv_surface_capture(surface:*mut c_void,bytes:u64)->i32;
    fn rv_surface_captured(surface:*mut c_void,out:*mut c_void,bytes:u64)->i32;
    fn rv_surface_destroy(surface:*mut c_void);
    fn rv_accel_create_blas(device:*mut c_void,geometries:*const NativeGeometry,count:u32,refit:bool,out:*mut *mut c_void)->i32;
    fn rv_accel_create_tlas(device:*mut c_void,instances:*mut c_void,offset:u64,count:u32,structures:*const *mut c_void,structure_count:u32,children:bool,gpu:bool,refit:bool,out:*mut *mut c_void)->i32;
    fn rv_accel_create_sized(device:*mut c_void,size:u64,template:*mut c_void,out:*mut *mut c_void)->i32;
    fn rv_accel_sizes(accel:*mut c_void,out:*mut NativeAccelSizes);
    fn rv_accel_destroy(accel:*mut c_void);
    fn rv_cmd_set_accel(commands:*mut c_void,index:i32,accel:*mut c_void)->i32;
    fn rv_accel_build(commands:*mut c_void,accel:*mut c_void,scratch:*mut c_void,offset:u64)->i32;
    fn rv_accel_refit(commands:*mut c_void,accel:*mut c_void,geometries:*const NativeGeometry,count:u32,scratch:*mut c_void,offset:u64)->i32;
    fn rv_accel_refit_tlas(commands:*mut c_void,accel:*mut c_void,instances:*mut c_void,instances_offset:u64,count:u32,gpu:bool,scratch:*mut c_void,offset:u64)->i32;
    fn rv_accel_compact(commands:*mut c_void,source:*mut c_void,destination:*mut c_void);
    fn rv_accel_write_compacted(commands:*mut c_void,accel:*mut c_void,buffer:*mut c_void,offset:u64,uint64:u8)->i32;
}

struct DeviceInner { raw: NonNull<c_void>, /* Vulkan externally synchronizes each VkPipelineCache. */ pipeline_cache: Mutex<()>, /* and whether this is the second */ pair: Option<(Pair, bool)> }
unsafe impl Send for DeviceInner {}
unsafe impl Sync for DeviceInner {}
impl Drop for DeviceInner {
    fn drop(&mut self) {
        if let Some((pair, second)) = &self.pair { pair.closing(*second); }
        unsafe { rv_device_destroy(self.raw.as_ptr()) }
        if let Some((pair, _)) = &self.pair { pair.state().closed += 1; }
    }
}

/// What is left of the two devices of [`Device::create_two`].
#[derive(Clone, Default)]
pub struct Pair(Arc<Mutex<PairState>>);
#[derive(Default)]
struct PairState { closed: u32, /* the one that closed the second device */ thread: Option<std::path::PathBuf> }
impl Pair {
    fn state(&self) -> std::sync::MutexGuard<'_, PairState> { self.0.lock().unwrap_or_else(|e| e.into_inner()) }
    /// Whether both have closed, and with them the driver's device.
    pub fn closed(&self) -> bool { self.state().closed == 2 }

    /// NVIDIA's driver may wait forever when a thread that used it ends while another closes the driver's device. So the first
    /// device waits here until the thread that closed the second has ended, which takes no time once it is joined.
    fn closing(&self, second: bool) {
        // Linux names each thread by a folder that is there until the thread has quite ended.
        let own = std::fs::read_link("/proc/thread-self").ok().map(|thread| std::path::Path::new("/proc").join(thread));
        if second { self.state().thread = own; return; }
        let Some(thread) = self.state().thread.take().filter(|thread| Some(thread) != own.as_ref()) else { return };
        let end = std::time::Instant::now() + std::time::Duration::from_millis(200);
        while thread.exists() {
            if std::time::Instant::now() > end {
                debug_assert!(std::thread::panicking(), "join the thread that used the second device before closing the first");
                return;
            }
            std::thread::sleep(std::time::Duration::from_micros(200));
        }
    }
}

/// Where a device keeps its compiled pipelines for the next process, on Linux.
pub struct Cache {
    /// Read when the device opens, and written when it is trimmed or dropped with pipelines the file lacks. Its folder must exist.
    pub file: std::ffi::CString,
    /// The file of another program, read when the first has nothing and never written. It counts only with the same shaders.
    pub other: Option<std::ffi::CString>,
    /// Which shaders the program has: any number that changes with them. With 0 the file counts only for the same build of the program.
    pub shaders: u64,
}

#[derive(Clone)]
pub struct Device { inner: Arc<DeviceInner> }
impl Device {
    /// Gives back what no submitted work uses: destroyed objects, also those no submit came after, and all but a little of the upload
    /// memory. Never waits: uploads not sent yet are sent, and what they use goes with the next call or submit. While commands
    /// are being recorded, what was destroyed since the last submit stays.
    pub fn trim(&self) { unsafe { rv_trim(self.raw()) } }
    /// How many destroyed objects still wait for the GPU, or for a submit or [`Device::trim`] to look.
    pub fn waiting(&self) -> u32 { unsafe { rv_device_waiting(self.raw()) } }
    /// Whether a later [`Device::trim`] can give back more: something destroyed still waits, or an upload is not done.
    pub fn wants_trim(&self) -> bool { unsafe { rv_device_wants_trim(self.raw()) } }
    /// The bytes of large upload memory that nothing uses now.
    pub fn spare(&self) -> u64 { unsafe { rv_device_spare(self.raw()) } }
    /// Keeps large spare upload memory for `duration` from now: frees wait in the driver while another program is torn down. Only so
    /// much of it, and none for more than about a thousand submits, however often this is called. [`Device::trim`] frees it all the same.
    pub fn hold_reclaim(&self, duration: std::time::Duration) {
        unsafe { rv_hold_reclaim(self.raw(), u32::try_from(duration.as_millis()).unwrap_or(u32::MAX)) }
    }
    /// From now on beginning commands leaves what was destroyed to [`Device::retire`], which the host calls between its frames:
    /// the driver can keep a free for milliseconds. With more than a dozen waiting, commands free them after all.
    pub fn free_between_frames(&self) { unsafe { rv_free_between_frames(self.raw()) } }
    pub fn create(validation: bool, fatal: bool, rays: bool) -> Result<Self, Error> { Self::create_with_cache(validation, fatal, rays, None) }
    /// With compiled pipelines kept in a file. One that is missing, damaged, another GPU's or another driver's counts as empty.
    pub fn create_with_cache(validation: bool, fatal: bool, rays: bool, cache: Option<&Cache>) -> Result<Self, Error> {
        let mut raw = std::ptr::null_mut();
        let (file, other, shaders) = Self::kept(cache);
        Error::status(unsafe { rv_device_create(validation, fatal, rays, file, other, shaders, &mut raw, std::ptr::null_mut()) })?;
        Self::created(raw, None)
    }
    /// The same, and a second device for another thread, which takes far less time and memory than opening the driver twice. The
    /// two share the driver's device and its queue, with a lock around each submit, and nothing else: each has memory and objects of its own,
    /// and objects of one do not work with the other. What makes the GPU give up on one (`VK_ERROR_DEVICE_LOST`) ends both. The
    /// second waits for imported fences on the CPU, so that another program's slow work does not hold up the first one's frames. The
    /// driver's device closes with the last of them. If that is the first, join the thread that used the second before: a debug build
    /// panics if it still runs. None if memory ran out for the second.
    pub fn create_two(validation: bool, fatal: bool, rays: bool, cache: Option<&Cache>) -> Result<(Self, Option<Self>), Error> {
        let (mut raw, mut second) = (std::ptr::null_mut(), std::ptr::null_mut());
        let (file, other, shaders) = Self::kept(cache);
        Error::status(unsafe { rv_device_create(validation, fatal, rays, file, other, shaders, &mut raw, &mut second) })?;
        let pair = (!second.is_null()).then(Pair::default);
        Ok((Self::created(raw, pair.clone().map(|pair| (pair, false)))?, Self::created(second, pair.map(|pair| (pair, true))).ok()))
    }
    fn kept(cache: Option<&Cache>) -> (*const std::ffi::c_char, *const std::ffi::c_char, u64) {
        let none = std::ptr::null();
        cache.map_or((none, none, 0), |c| (c.file.as_ptr(), c.other.as_ref().map_or(none, |o| o.as_ptr()), c.shaders))
    }
    fn created(raw: *mut c_void, pair: Option<(Pair, bool)>) -> Result<Self, Error> {
        let raw = NonNull::new(raw).ok_or(Error::InvalidHandle)?;
        Ok(Self { inner: Arc::new(DeviceInner { raw, pipeline_cache: Mutex::new(()), pair }) })
    }
    /// What tells when both devices of [`Device::create_two`] have closed; None for a device that is alone.
    pub fn pair(&self) -> Option<Pair> { self.inner.pair.as_ref().map(|(pair, _)| pair.clone()) }
    pub fn adopt(native: NativeHandles) -> Result<Self, Error> {
        let mut raw = std::ptr::null_mut();
        Error::status(unsafe { rv_device_adopt(&native, &mut raw) })?;
        Self::created(raw, None)
    }
    pub fn validation_messages() -> u32 { unsafe { rv_validation_messages().max(0) as u32 } }
    pub fn facts(&self) -> Result<DeviceFacts, Error> {
        let mut f = NativeFacts { max_buffer:0,max_texture_1d:0,max_texture_2d:0,max_texture_3d:0,max_texture_cube:0,max_array_layers:0,device_local_bytes:0,sample_counts:0,color_sample_counts:0,depth_sample_counts:0,max_invocations:0,api_version:0,ray_tracing:0,cpu_device:0,standard_sample_positions:0 };
        Error::status(unsafe { rv_device_facts(self.raw(),&mut f) })?;
        Ok(DeviceFacts { max_buffer_bytes:f.max_buffer,max_texture_dimension_1d:f.max_texture_1d,max_texture_dimension_2d:f.max_texture_2d,max_texture_dimension_3d:f.max_texture_3d,max_texture_dimension_cube:f.max_texture_cube,max_texture_array_layers:f.max_array_layers,sample_counts:f.sample_counts,color_sample_counts:f.color_sample_counts,depth_sample_counts:f.depth_sample_counts,max_invocations:f.max_invocations,device_local_bytes:f.device_local_bytes,api_version:f.api_version,ray_tracing:f.ray_tracing!=0,cpu_device:f.cpu_device!=0,standard_sample_positions:f.standard_sample_positions!=0 })
    }
    /// A borrowed device: the app finished every frame through `completed`.
    pub fn retire(&self, completed: u64) -> Result<(), Error> { Error::status(unsafe { rv_device_retire(self.raw(), completed) }) }
    /// Whether destroying this device now frees nothing an unfinished app frame may use.
    pub fn release_check(&self) -> Result<(), Error> { Error::status(unsafe { rv_device_release_check(self.raw()) }) }
    pub fn native_handles(&self) -> Result<NativeHandles, Error> {
        let mut handles = NativeHandles::default();
        Error::status(unsafe { rv_device_native(self.raw(), &mut handles) })?;
        Ok(handles)
    }
    pub fn memory(&self) -> Result<DeviceMemory, Error> {
        let (mut held,mut budget)=(0,0); Error::status(unsafe { rv_device_memory(self.raw(),&mut held,&mut budget) })?;
        Ok(DeviceMemory { live_bytes:held,device_local_budget:budget })
    }
    pub fn queue(&self) -> Result<Queue, Error> {
        let mut raw=std::ptr::null_mut();Error::status(unsafe{rv_queue_create(self.raw(),&mut raw)})?;
        let raw=NonNull::new(raw).ok_or(Error::InvalidHandle)?;
        Ok(Queue{inner:Arc::new(QueueInner{raw,device:self.inner.clone(),_not_sync:PhantomData})})
    }
    pub fn buffer(&self,size:u64,kind:BufferKind)->Result<Buffer,Error>{
        if size==0{return Err(Error::InvalidInput("buffer size must be nonzero"));}
        let mut raw=std::ptr::null_mut();Error::status(unsafe{rv_buffer_create(self.raw(),size,if kind==BufferKind::Shared{0}else{1},&mut raw)})?;
        let raw=nonnull(raw)?;let device=self.inner.clone();let inner=Arc::new(BufferInner{raw,_device:device.clone(),size});
        Ok(Buffer{raw,device,size,inner})
    }
    pub fn shader(&self,bytes:&[u8])->Result<ShaderModule,Error>{
        if bytes.is_empty()||bytes.len()%4!=0{return Err(Error::InvalidInput("SPIR-V must contain complete words"));}
        let mut raw=std::ptr::null_mut();Error::status(unsafe{rv_shader_create(self.raw(),bytes.as_ptr().cast(),bytes.len() as u64,&mut raw)})?;
        Ok(ShaderModule{raw:nonnull(raw)?,device:self.inner.clone()})
    }
    pub fn texture(&self, admitted: &ogpu_core::validation::AdmittedTexture) -> Result<Texture, Error> {
        use ogpu_core::types::{StorageMode, Swizzle, TextureKind, TextureUsage};
        if !admitted.admitted_for(&self.facts()?.capabilities()) { return Err(Error::WrongDevice); }
        if admitted.storage == StorageMode::Memoryless {
            return Err(Error::Unsupported("this device has no tile memory"));
        }
        let volume = match admitted.kind {
            TextureKind::Texture2d | TextureKind::Texture2dMultisample => false,
            TextureKind::Texture3d => true,
            _ => return Err(Error::Unsupported("Vulkan texture kind is unavailable")),
        };
        if admitted.swizzle != Swizzle::IDENTITY {
            return Err(Error::Unsupported("Vulkan texture swizzling is unavailable"));
        }
        let extent = |value| u32::try_from(value).map_err(|_| Error::InvalidInput("texture extent exceeds Vulkan ABI"));
        let descriptor = TextureDescriptor {
            width: extent(admitted.width)?, height: extent(admitted.height)?, depth: extent(admitted.depth)?,
            mip_levels: extent(admitted.mip_levels)?, samples: extent(admitted.sample_count)?,
            format: format_code(admitted.format),
            storage: admitted.usage.contains(&TextureUsage::StorageBinding),
            attachment: admitted.usage.contains(&TextureUsage::RenderAttachment),
        };
        let d=NativeTextureDescriptor{width:descriptor.width,height:descriptor.height,depth:descriptor.depth,mips:descriptor.mip_levels,samples:descriptor.samples,format:descriptor.format,storage:descriptor.storage as u8,attachment:descriptor.attachment as u8,volume:volume as u8};
        let mut raw=std::ptr::null_mut();Error::status(unsafe{rv_texture_create(self.raw(),&d,&mut raw)})?;
        let raw=nonnull(raw)?;Ok(Texture{raw,device:self.inner.clone(),descriptor,_owner:Arc::new(TextureOwner{raw})})
    }
    pub fn wrap_texture_view(&self, view:*mut c_void, descriptor:TextureDescriptor)->Result<Texture,Error>{
        let native=NativeTextureDescriptor{width:descriptor.width,height:descriptor.height,depth:1,mips:1,samples:1,format:descriptor.format,storage:0,attachment:0,volume:0};
        let mut raw=std::ptr::null_mut();Error::status(unsafe{rv_texture_adopt_view(self.raw(),view,&native,&mut raw)})?;
        let raw=nonnull(raw)?;let device=self.inner.clone();let inner=Arc::new(TextureOwner{raw});
        Ok(Texture{raw, _owner:inner,device,descriptor})
    }
    pub fn sampler(&self,descriptor:SamplerDescriptor)->Result<Sampler,Error>{
        if !(0..=1).contains(&descriptor.min_filter)||!(0..=1).contains(&descriptor.mag_filter)||!(0..=2).contains(&descriptor.mip_filter)||
            !(0..=2).contains(&descriptor.address_u)||!(0..=2).contains(&descriptor.address_v)||descriptor.anisotropy<1||
            !descriptor.lod_min.is_finite()||!descriptor.lod_max.is_finite()||descriptor.lod_max<descriptor.lod_min{return Err(Error::InvalidInput("invalid sampler settings"));}
        let d=NativeSampler{min:descriptor.min_filter,mag:descriptor.mag_filter,mip:descriptor.mip_filter,u:descriptor.address_u,v:descriptor.address_v,anisotropy:descriptor.anisotropy,lod_min:descriptor.lod_min,lod_max:descriptor.lod_max};
        let mut raw=std::ptr::null_mut();Error::status(unsafe{rv_sampler_create(self.raw(),&d,&mut raw)})?;
        Ok(Sampler{raw:nonnull(raw)?,device:self.inner.clone()})
    }
    pub fn surface(&self,hwnd:NonNull<c_void>,immediate:bool)->Result<Surface,Error>{
        let mut raw=std::ptr::null_mut();Error::status(unsafe{rv_surface_create(self.raw(),hwnd.as_ptr(),immediate,&mut raw)})?;
        Ok(Surface{raw:nonnull(raw)?,device:self.inner.clone(),acquired:false,_not_send:PhantomData})
    }
    pub fn acceleration_blas(&self,geometries:&[Geometry],allow_refit:bool)->Result<AccelerationStructure,Error>{
        let native=geometries.iter().map(|g|NativeGeometry{kind:if g.kind==GeometryKind::Triangles{0}else{1},buffer:g.buffer.raw(),offset:g.offset,stride:g.stride,count:g.count,opaque:g.opaque as u8,duplicate:g.duplicate_any_hit as u8}).collect::<Vec<_>>();
        validate_geometries(&self.inner,geometries)?;
        let mut raw=std::ptr::null_mut();Error::status(unsafe{rv_accel_create_blas(self.raw(),native.as_ptr(),native.len() as u32,allow_refit,&mut raw)})?;
        let raw=nonnull(raw)?;let buffers=geometries.iter().map(|g|g.buffer.inner.clone()).collect();
        Ok(acceleration(raw,self.inner.clone(),buffers,Vec::new()))
    }
    pub fn acceleration_tlas(&self,instances:&Buffer,offset:u64,count:u32,structures:&[&AccelerationStructure],kind:InstanceKind,allow_refit:bool)->Result<AccelerationStructure,Error>{
        self.check_device(&instances.device)?;for a in structures{self.check_device(&a.device)?;}
        check_instance_range(instances,offset,count,kind)?;
        let structure_count=u32::try_from(structures.len()).map_err(|_|Error::InvalidInput("too many BLAS references"))?;
        let raws=structures.iter().map(|a|a.raw()).collect::<Vec<_>>();let mut raw=std::ptr::null_mut();
        // The first GPU TLAS creates its translation pipeline using this device's pipeline cache.
        let gpu=kind==InstanceKind::GpuUserIdInstances;
        let _cache=if gpu { Some(self.inner.pipeline_cache.lock().map_err(|_|Error::InvalidHandle)?) } else { None };
        Error::status(unsafe{rv_accel_create_tlas(self.raw(),instances.raw(),offset,count,raws.as_ptr(),structure_count,kind==InstanceKind::MotionInstances,gpu,allow_refit,&mut raw)})?;
        let raw=nonnull(raw)?;let buffers=vec![instances.inner.clone()];
        let children=structures.iter().map(|a|a.inner.clone()).collect();
        Ok(acceleration(raw,self.inner.clone(),buffers,children))
    }
    pub fn acceleration_sized(&self,size:std::num::NonZeroU64,template:&AccelerationStructure)->Result<AccelerationStructure,Error>{
        self.check_device(&template.device)?;
        let mut raw=std::ptr::null_mut();Error::status(unsafe{rv_accel_create_sized(self.raw(),size.get(),template.raw(),&mut raw)})?;
        let raw=nonnull(raw)?;Ok(acceleration(raw,self.inner.clone(),Vec::new(),Vec::new()))
    }
    pub fn zeroed_view(&self,count:usize)->Result<ZeroedView,Error>{ZeroedView::new(count)}
    fn raw(&self)->*mut c_void{self.inner.raw.as_ptr()}
    fn check_device(&self,device:&Arc<DeviceInner>)->Result<(),Error>{if Arc::ptr_eq(&self.inner,device){Ok(())}else{Err(Error::WrongDevice)}}
}
fn format_code(format:ogpu_core::types::TextureFormat)->i32{
    use ogpu_core::types::TextureFormat;
    match format {
        TextureFormat::R8Unorm => 0, TextureFormat::Rgba8Unorm => 1, TextureFormat::Bgra8Unorm => 2,
        TextureFormat::Bgra8UnormSrgb => 3, TextureFormat::Rgba16Float => 4,
        TextureFormat::Rgba32Float => 5, TextureFormat::Depth32Float => 6,
        TextureFormat::R16Float => 7, TextureFormat::Rg16Float => 8, TextureFormat::R32Float => 9, TextureFormat::Rg8Unorm => 10,
        TextureFormat::Rgb10a2Unorm => 11, TextureFormat::Bgr10a2Unorm => 12, TextureFormat::R16Unorm => 13, TextureFormat::Rg16Unorm => 14,
    }
}
fn nonnull(raw:*mut c_void)->Result<NonNull<c_void>,Error>{NonNull::new(raw).ok_or(Error::InvalidHandle)}

struct QueueInner { raw:NonNull<c_void>,device:Arc<DeviceInner>,_not_sync:PhantomData<std::cell::Cell<()>> }
impl Drop for QueueInner{fn drop(&mut self){unsafe{rv_queue_destroy(self.raw.as_ptr())}}}
pub struct Queue{inner:Arc<QueueInner>}
impl Queue{
    /// Submit a full same-format 2D copy, with ownership barriers only for the two named images.
    pub fn copy_texture(&self, source: &Texture, target: &Texture) -> Result<u64, Error> {
        same(&self.inner.device, &source.device)?;
        same(&self.inner.device, &target.device)?;
        let a = source.descriptor;
        let b = target.descriptor;
        if source.raw == target.raw || a.format != b.format || a.width != b.width || a.height != b.height
            || a.depth != 1 || b.depth != 1 || a.samples != 1 || b.samples != 1 {
            return Err(Error::InvalidInput("copy requires distinct, matching 2D images"));
        }
        let mut epoch = 0;
        Error::status(unsafe { rv_queue_copy_texture(self.inner.raw.as_ptr(), source.raw.as_ptr(), target.raw.as_ptr(), &mut epoch) })?;
        Ok(epoch)
    }
    pub fn begin(&self) -> Result<Commands, Error> {
        self.begin_native(false)
    }

    /// Begin a compute-only recording for repeated submission on this queue.
    pub fn begin_compute_recording(&self) -> Result<ComputeRecording, Error> {
        let mut commands = self.begin_native(true)?;
        commands.compute_begin();
        Ok(ComputeRecording { commands, buffers: Vec::new(), pipelines: Vec::new() })
    }

    fn begin_native(&self,reusable:bool)->Result<Commands,Error>{let mut raw=std::ptr::null_mut();Error::status(unsafe{rv_commands_begin(self.inner.raw.as_ptr(),reusable,&mut raw)})?;
        Ok(Commands{raw:nonnull(raw)?,queue:self.inner.clone(),active:true,borrowed:false,instance_sources:Vec::new(),_not_send:PhantomData})}
    /// Record into the app's command buffer of frame `serial`; outside a pass, pending uploads run first in it.
    pub fn adopt_commands(&self, command_buffer:*mut c_void, serial:u64, inside_pass:bool)->Result<Commands,Error>{let mut raw=std::ptr::null_mut();Error::status(unsafe{rv_commands_adopt(self.inner.raw.as_ptr(),command_buffer,serial,inside_pass,&mut raw)})?;
        Ok(Commands{raw:nonnull(raw)?,queue:self.inner.clone(),active:true,borrowed:true,instance_sources:Vec::new(),_not_send:PhantomData})}
    pub fn completed(&self)->Result<u64,Error>{let mut done=0;Error::status(unsafe{rv_queue_completed(self.inner.raw.as_ptr(),&mut done)})?;Ok(done)}
    pub fn wait(&self,epoch:u64)->Result<(),Error>{Error::status(unsafe{rv_queue_wait(self.inner.raw.as_ptr(),epoch)})}
    pub fn poll(&self){unsafe{rv_queue_poll(self.inner.raw.as_ptr())}}
    pub fn take_dispatch_timings(&self) -> Vec<(u64, u64, f64)> {
        let mut timings = Vec::new();
        let (mut tag, mut epoch, mut seconds) = (0, 0, 0.0);
        while unsafe { rv_queue_pop_dispatch_timing(self.inner.raw.as_ptr(), &mut tag, &mut epoch, &mut seconds) } {
            timings.push((tag, epoch, seconds));
        }
        timings.reverse();
        timings
    }
    pub fn duration(&self,epoch:u64)->Option<f64>{let d=unsafe{rv_queue_duration(self.inner.raw.as_ptr(),epoch)};(d>=0.).then_some(d)}
    pub fn total_seconds(&self)->f64{unsafe{rv_queue_total_seconds(self.inner.raw.as_ptr())}}
}

/// Owns the Vulkan resources bound during recording. Drop retires an in-flight
/// recording through the queue, just as a one-shot command buffer retires.
pub struct ComputeRecording {
    commands: Commands,
    buffers: Vec<Buffer>,
    pipelines: Vec<Pipeline>,
}

impl ComputeRecording {
    pub fn set_pipeline(&mut self, pipeline: &Pipeline) -> Result<(), Error> {
        self.commands.set_pipeline(pipeline)?;
        if !self.pipelines.iter().any(|bound| Arc::ptr_eq(&bound.inner, &pipeline.inner)) {
            self.pipelines.push(pipeline.clone());
        }
        Ok(())
    }

    pub fn set_buffer(&mut self, index: u32, offset: u64, buffer: &Buffer) -> Result<(), Error> {
        self.commands.set_buffer(index, offset, buffer)?;
        self.retain_buffer(buffer);
        Ok(())
    }

    pub fn set_buffer_range(&mut self, index: u32, offset: u64, size: u64, buffer: &Buffer) -> Result<(), Error> {
        self.commands.set_buffer_range(index, offset, size, buffer)?;
        self.retain_buffer(buffer);
        Ok(())
    }

    pub fn set_bytes(&mut self, index: u32, bytes: &[u8]) -> Result<(), Error> {
        self.commands.set_bytes(index, bytes)
    }

    pub fn dispatch(&mut self, x: u32, y: u32, z: u32) {
        self.commands.dispatch(x, y, z);
    }

    pub fn dispatch_indirect(&mut self, buffer: &Buffer, offset: u64) -> Result<(), Error> {
        self.commands.dispatch_indirect(buffer, offset)?;
        self.retain_buffer(buffer);
        Ok(())
    }

    fn retain_buffer(&mut self, buffer: &Buffer) {
        if !self.buffers.iter().any(|bound| Arc::ptr_eq(&bound.inner, &buffer.inner)) {
            self.buffers.push(buffer.clone());
        }
    }

    pub fn finish(mut self) -> RecordedCompute {
        self.commands.encoder_end();
        RecordedCompute(self)
    }
}

/// A finished compute recording can be submitted again after its last epoch
/// completes. A still-pending submission returns Vulkan's `VK_NOT_READY`.
pub struct RecordedCompute(ComputeRecording);

impl RecordedCompute {
    pub fn submit(&self) -> Result<u64, Error> {
        self.0.commands.submit()
    }
}

pub struct Commands{raw:NonNull<c_void>,queue:Arc<QueueInner>,active:bool,borrowed:bool,instance_sources:Vec<Arc<BufferInner>>,_not_send:PhantomData<Rc<()>>}
impl Commands{
    pub fn commit(mut self) -> Result<u64, Error> {
        let epoch = self.submit()?;
        self.active = false;
        Ok(epoch)
    }

    fn submit(&self) -> Result<u64, Error> {
        if self.borrowed {
            return Err(Error::InvalidInput("borrowed command buffers cannot be submitted"));
        }
        let mut epoch = 0;
        Error::status(unsafe { rv_commands_commit(self.raw.as_ptr(), &mut epoch) })?;
        Ok(epoch)
    }
    pub fn native(&self)->*mut c_void{unsafe{rv_commands_native(self.raw.as_ptr())}}
    /// Forget cached pipeline, descriptor, index and dynamic state: another OGPU copy recorded into this pass.
    pub fn invalidate(&mut self){unsafe{rv_cmd_invalidate(self.raw.as_ptr())}}
    /// Stage `bytes` into `texture` inside this command buffer (outside a pass), as `Texture::write` does.
    pub fn write_texture(&mut self,texture:&Texture,bytes:&[u8],args:BlitDescriptor)->Result<(),Error>{
        same(&self.queue.device,&texture.device)?;let n=texture.write_layout(bytes,args)?;
        Error::status(unsafe{rv_cmd_write_texture(self.raw.as_ptr(),texture.raw.as_ptr(),bytes.as_ptr().cast(),&n)})
    }
    /// Copies the same-size `rects` (`None`: everything) of `source` into `target`, converting the format. Outside a pass.
    pub fn blit(&mut self,source:&Texture,target:&Texture,rects:Option<&[Rect]>)->Result<(),Error>{
        same(&self.queue.device,&source.device)?;same(&self.queue.device,&target.device)?;
        let (rects,count)=rects.map_or((std::ptr::null(),0),|r|(r.as_ptr(),r.len() as u32));
        if !rects.is_null()&&count==0{return Ok(());}
        unsafe{rv_cmd_blit(self.raw.as_ptr(),source.raw.as_ptr(),target.raw.as_ptr(),rects,count)};Ok(())
    }
    pub fn set_pipeline(&mut self,pipeline:&Pipeline)->Result<(),Error>{same(&self.queue.device,&pipeline.inner.device)?;unsafe{rv_cmd_set_pipeline(self.raw.as_ptr(),pipeline.inner.raw.as_ptr())};Ok(())}
    pub fn set_buffer_range(&mut self, index: u32, offset: u64, size: u64, buffer: &Buffer) -> Result<(), Error> {
        same(&self.queue.device, &buffer.device)?;
        Error::status(unsafe { rv_cmd_set_buffer_range(self.raw.as_ptr(), index as i32, offset, size, buffer.raw.as_ptr()) })
    }
    pub fn set_buffer(&mut self,index:u32,offset:u64,buffer:&Buffer)->Result<(),Error>{same(&self.queue.device,&buffer.device)?;if offset>buffer.size{return Err(Error::InvalidInput("buffer offset exceeds size"));}Error::status(unsafe{rv_cmd_set_buffer(self.raw.as_ptr(),index as i32,offset,buffer.raw.as_ptr())})}
    pub fn set_bytes(&mut self,index:u32,bytes:&[u8])->Result<(),Error>{Error::status(unsafe{rv_cmd_set_bytes(self.raw.as_ptr(),index as i32,bytes.as_ptr().cast(),bytes.len() as u64)})}
    pub fn set_texture(&mut self,index:u32,texture:&Texture)->Result<(),Error>{same(&self.queue.device,&texture.device)?;Error::status(unsafe{rv_cmd_set_texture(self.raw.as_ptr(),index as i32,texture.raw.as_ptr())})}
    pub fn set_sampler(&mut self,index:u32,sampler:&Sampler)->Result<(),Error>{same(&self.queue.device,&sampler.device)?;Error::status(unsafe{rv_cmd_set_sampler(self.raw.as_ptr(),index as i32,sampler.raw.as_ptr())})}
    pub fn set_acceleration(&mut self,index:u32,accel:&AccelerationStructure)->Result<(),Error>{same(&self.queue.device,&accel.device)?;Error::status(unsafe{rv_cmd_set_accel(self.raw.as_ptr(),index as i32,accel.raw.as_ptr())})}
    pub fn compute_begin(&mut self){unsafe{rv_compute_begin(self.raw.as_ptr())}}
    pub fn profile_next_dispatch(&mut self, tag: u64) -> bool {
        unsafe { rv_compute_profile_next_dispatch(self.raw.as_ptr(), tag) }
    }
    pub fn dispatch(&mut self,x:u32,y:u32,z:u32){unsafe{rv_compute_dispatch(self.raw.as_ptr(),x,y,z)}}
    pub fn dispatch_indirect(&mut self,buffer:&Buffer,offset:u64)->Result<(),Error>{same(&self.queue.device,&buffer.device)?;if offset.checked_add(12).is_none_or(|end|end>buffer.size){return Err(Error::InvalidInput("indirect dispatch range exceeds buffer"));}unsafe{rv_compute_dispatch_indirect(self.raw.as_ptr(),buffer.raw.as_ptr(),offset)};Ok(())}
    pub fn encoder_end(&mut self){unsafe{rv_encoder_end(self.raw.as_ptr())}}
    pub fn blit_buffer_to_texture(&mut self,buffer:&Buffer,texture:&Texture,args:BlitDescriptor)->Result<(),Error>{
        same(&self.queue.device,&buffer.device)?;same(&self.queue.device,&texture.device)?;
        if args.texel_bytes==0||args.mip_level>=texture.descriptor.mip_levels||args.bytes_per_row%args.texel_bytes!=0||
            args.x<0||args.y<0||args.z<0||args.width==0||args.height==0||args.depth==0||args.buffer_offset%args.texel_bytes as u64!=0{return Err(Error::InvalidInput("invalid texture blit layout"));}
        let mip=args.mip_level;
        let width=texture.descriptor.width.checked_shr(mip).unwrap_or(0).max(1);
        let height=texture.descriptor.height.checked_shr(mip).unwrap_or(0).max(1);
        let depth=texture.descriptor.depth.checked_shr(mip).unwrap_or(0).max(1);
        if (args.x as u32).checked_add(args.width).is_none_or(|end|end>width)||(args.y as u32).checked_add(args.height).is_none_or(|end|end>height)||
            (args.z as u32).checked_add(args.depth).is_none_or(|end|end>depth){return Err(Error::InvalidInput("texture blit exceeds destination"));}
        let row_texels=args.bytes_per_row/args.texel_bytes;
        let bytes=(args.bytes_per_row as u64).checked_mul(args.height as u64).and_then(|n|n.checked_mul(args.depth as u64)).ok_or(Error::InvalidInput("texture blit range overflow"))?;
        let end=args.buffer_offset.checked_add(bytes).ok_or(Error::InvalidInput("texture blit range overflow"))?;
        if end>buffer.size||row_texels<args.width{return Err(Error::InvalidInput("texture blit range exceeds source buffer"));}
        let d=NativeBlit{offset:args.buffer_offset,bytes_per_row:args.bytes_per_row,texel:args.texel_bytes,mip:args.mip_level,x:args.x,y:args.y,z:args.z,width:args.width,height:args.height,depth:args.depth};
        unsafe{rv_blit_buffer_to_texture(self.raw.as_ptr(),buffer.raw.as_ptr(),texture.raw.as_ptr(),&d)};Ok(())
    }
    pub fn render_begin(&mut self,colors:&[ColorAttachment],depth:Option<DepthAttachment>,size:Size)->Result<(),Error>{
        if colors.len()>8{return Err(Error::InvalidInput("at most eight color attachments are supported"));}
        let mut native=[NativeAttachment{texture:std::ptr::null_mut(),resolve:std::ptr::null_mut(),load:0,store:0,clear:[0.;4]};8];
        for (dst,src) in native.iter_mut().zip(colors){same(&self.queue.device,&src.texture.device)?;if let Some(resolve)=src.resolve.as_ref(){same(&self.queue.device,&resolve.device)?;}
            *dst=NativeAttachment{texture:src.texture.raw.as_ptr(),resolve:src.resolve.as_ref().map_or(std::ptr::null_mut(),|t|t.raw.as_ptr()),load:src.load,store:src.store,clear:src.clear};}
        let d=if let Some(d)=depth{same(&self.queue.device,&d.texture.device)?;Some(NativeDepthAttachment{texture:d.texture.raw.as_ptr(),load:d.load,store:d.store,clear:d.clear})}else{None};
        let native_size=NativeSize{width:size.width,height:size.height};Error::status(unsafe{rv_render_begin(self.raw.as_ptr(),native.as_ptr(),colors.len() as u32,d.as_ref().map_or(std::ptr::null(),|x|x),&native_size)})
    }
    pub fn render_end(&mut self){unsafe{rv_render_end(self.raw.as_ptr())}}
    pub fn viewport(&mut self,rect:Rect){let r=native_rect(rect);unsafe{rv_render_viewport(self.raw.as_ptr(),&r)}}
    pub fn scissor(&mut self,rect:Rect)->Result<(),Error>{if rect.width<0||rect.height<0{return Err(Error::InvalidInput("negative scissor extent"));}let r=native_rect(rect);unsafe{rv_render_scissor(self.raw.as_ptr(),&r)};Ok(())}
    /// Fills `rect` of the open pass's first colour attachment, blending nothing.
    pub fn clear(&mut self,rect:Rect,color:[f32;4])->Result<(),Error>{if rect.width<=0||rect.height<=0{return Err(Error::InvalidInput("empty clear"));}let r=native_rect(rect);unsafe{rv_render_clear(self.raw.as_ptr(),&r,1,color.as_ptr())};Ok(())}
    pub fn cull(&mut self,mode:i32)->Result<(),Error>{Error::status(unsafe{rv_render_cull(self.raw.as_ptr(),mode)})}
    pub fn winding(&mut self,clockwise:bool){unsafe{rv_render_winding(self.raw.as_ptr(),clockwise)}}
    pub fn depth(&mut self,compare:i32,write:bool)->Result<(),Error>{Error::status(unsafe{rv_render_depth(self.raw.as_ptr(),compare,write)})}
    pub fn draw(&mut self,primitive:i32,first:u32,count:u32,instances:u32)->Result<(),Error>{Error::status(unsafe{rv_render_draw(self.raw.as_ptr(),primitive,first,count,instances)})}
    pub fn draw_indexed(&mut self,buffer:&Buffer,primitive:i32,index_type:i32,offset:u64,count:u32,instances:u32)->Result<(),Error>{
        same(&self.queue.device,&buffer.device)?;let stride=if index_type==0{2}else{4};if index_type<0||index_type>1||offset.checked_add(count as u64*stride).is_none_or(|end|end>buffer.size){return Err(Error::InvalidInput("indexed draw range exceeds buffer"));}
        Error::status(unsafe{rv_render_draw_indexed(self.raw.as_ptr(),buffer.raw.as_ptr(),primitive,index_type,offset,count,instances)})
    }
    pub fn draw_indexed_indirect(&mut self,buffer:&Buffer,args:&Buffer,primitive:i32,index_type:i32,offset:u64,args_offset:u64)->Result<(),Error>{
        same(&self.queue.device,&buffer.device)?;same(&self.queue.device,&args.device)?;let stride=if index_type==0{2}else{4};
        if index_type<0||index_type>1||offset.checked_add(stride).is_none_or(|end|end>buffer.size)||args_offset.checked_add(20).is_none_or(|end|end>args.size){return Err(Error::InvalidInput("indirect indexed draw range exceeds buffer"));}
        Error::status(unsafe{rv_render_draw_indexed_indirect(self.raw.as_ptr(),buffer.raw.as_ptr(),args.raw.as_ptr(),primitive,index_type,offset,args_offset)})
    }
    pub fn build_acceleration(&mut self,accel:&AccelerationStructure,scratch:&Buffer,offset:u64)->Result<(),Error>{
        same(&self.queue.device,&accel.device)?;same(&self.queue.device,&scratch.device)?;
        let required=accel.sizes().build_scratch_bytes;
        if offset.checked_add(required).is_none_or(|end|end>scratch.size){return Err(Error::InvalidInput("acceleration build scratch exceeds buffer"));}
        Error::status(unsafe{rv_accel_build(self.raw.as_ptr(),accel.raw.as_ptr(),scratch.raw.as_ptr(),offset)})
    }
    pub fn refit_acceleration(&mut self,accel:&AccelerationStructure,geometries:&[Geometry],scratch:&Buffer,offset:u64)->Result<(),Error>{
        same(&self.queue.device,&accel.device)?;same(&self.queue.device,&scratch.device)?;validate_geometries(&self.queue.device,geometries)?;
        let required=accel.sizes().update_scratch_bytes;
        if offset.checked_add(required).is_none_or(|end|end>scratch.size){return Err(Error::InvalidInput("acceleration update scratch exceeds buffer"));}
        let native=geometries.iter().map(|g|NativeGeometry{kind:if g.kind==GeometryKind::Triangles{0}else{1},buffer:g.buffer.raw(),offset:g.offset,stride:g.stride,count:g.count,opaque:g.opaque as u8,duplicate:g.duplicate_any_hit as u8}).collect::<Vec<_>>();
        let mut retained=accel.inner._buffers.borrow_mut();
        retained.extend(geometries.iter().map(|g|g.buffer.inner.clone()));
        Error::status(unsafe{rv_accel_refit(self.raw.as_ptr(),accel.raw.as_ptr(),native.as_ptr(),native.len() as u32,scratch.raw.as_ptr(),offset)})
    }
    pub fn refit_tlas(&mut self,accel:&AccelerationStructure,instances:&Buffer,instances_offset:u64,count:u32,kind:InstanceKind,scratch:&Buffer,offset:u64)->Result<(),Error>{
        same(&self.queue.device,&accel.device)?;
        same(&self.queue.device,&instances.device)?;
        same(&self.queue.device,&scratch.device)?;
        check_instance_range(instances,instances_offset,count,kind)?;
        if offset.checked_add(accel.sizes().update_scratch_bytes).is_none_or(|end|end>scratch.size){return Err(Error::InvalidInput("acceleration update scratch exceeds buffer"));}
        let gpu=kind==InstanceKind::GpuUserIdInstances;
        Error::status(unsafe{rv_accel_refit_tlas(self.raw.as_ptr(),accel.raw(),instances.raw(),instances_offset,count,gpu,scratch.raw(),offset)})?;
        // A replaced GPU source may be released by the caller before submit. Once submitted,
        // BufferInner's normal native retirement defers destruction past the recorded work.
        if gpu { self.instance_sources.push(instances.inner.clone()); }
        Ok(())
    }
    pub fn compact_acceleration(&mut self,source:&AccelerationStructure,destination:&AccelerationStructure)->Result<(),Error>{same(&self.queue.device,&source.device)?;same(&self.queue.device,&destination.device)?;unsafe{rv_accel_compact(self.raw.as_ptr(),source.raw.as_ptr(),destination.raw.as_ptr())};Ok(())}
    pub fn write_compacted_size(&mut self,accel:&AccelerationStructure,buffer:&Buffer,output:ogpu_core::validation::AdmittedCompactedSize)->Result<(),Error>{let offset=output.offset();let uint64=output.size_type()==ogpu_core::validation::CompactedSizeType::Uint64;same(&self.queue.device,&accel.device)?;same(&self.queue.device,&buffer.device)?;if offset.checked_add(output.bytes()).is_none_or(|end|end>buffer.size){return Err(Error::InvalidInput("compacted-size write exceeds buffer"));}Error::status(unsafe{rv_accel_write_compacted(self.raw.as_ptr(),accel.raw.as_ptr(),buffer.raw.as_ptr(),offset,uint64.into())})}
}
impl Drop for Commands{fn drop(&mut self){if self.active{unsafe{rv_commands_abandon(self.raw.as_ptr())}}}}
fn native_rect(r:Rect)->NativeRect{NativeRect{x:r.x,y:r.y,width:r.width,height:r.height}}
fn same(a:&Arc<DeviceInner>,b:&Arc<DeviceInner>)->Result<(),Error>{if Arc::ptr_eq(a,b){Ok(())}else{Err(Error::WrongDevice)}}
fn validate_bindings(bindings:&[Binding])->Result<(),Error>{
    if bindings.len()>32{return Err(Error::InvalidInput("at most 32 pipeline bindings are supported"));}
    for (i,b) in bindings.iter().enumerate(){
        if b.binding>=64||!(0..=5).contains(&b.kind)||bindings[..i].iter().any(|prior|prior.binding==b.binding){return Err(Error::InvalidInput("invalid or duplicate pipeline binding"));}
    }
    Ok(())
}
fn validate_geometries(device:&Arc<DeviceInner>,geometries:&[Geometry])->Result<(),Error>{
    for g in geometries{
        same(device,&g.buffer.device)?;
        let (element,alignment)=if g.kind==GeometryKind::Triangles{(12,4)}else{(24,8)};
        if g.count>0{
            if g.stride<element||g.stride%alignment!=0||g.offset%alignment!=0{return Err(Error::InvalidInput("invalid acceleration geometry stride or alignment"));}
            let bytes=(g.count as u64-1).checked_mul(g.stride).and_then(|n|n.checked_add(element)).ok_or(Error::InvalidInput("acceleration geometry size overflow"))?;
            if g.offset.checked_add(bytes).is_none_or(|end|end>g.buffer.size){return Err(Error::InvalidInput("acceleration geometry exceeds buffer"));}
        }
    }
    Ok(())
}

pub struct ColorAttachment{pub texture:Texture,pub resolve:Option<Texture>,pub load:i32,pub store:i32,pub clear:[f64;4]}
pub struct DepthAttachment{pub texture:Texture,pub load:i32,pub store:i32,pub clear:f64}

#[derive(Clone)]
pub struct Buffer { raw: NonNull<c_void>, device: Arc<DeviceInner>, size: u64, inner: Arc<BufferInner> }
struct BufferInner { raw: NonNull<c_void>, _device: Arc<DeviceInner>, size: u64 }
unsafe impl Send for BufferInner {}
unsafe impl Sync for BufferInner {}
impl Drop for BufferInner { fn drop(&mut self) { unsafe { rv_buffer_destroy(self.raw.as_ptr()) } } }
unsafe impl Send for Buffer {}
unsafe impl Sync for Buffer {}
impl Buffer {
    pub fn size(&self) -> u64 { self.inner.size }
    pub fn zero(&self) -> Result<(), Error> { Error::status(unsafe { rv_buffer_zero(self.inner.raw.as_ptr()) }) }
    pub fn write(&mut self, offset:u64, bytes:&[u8]) -> Result<(),Error> {
        if offset.checked_add(bytes.len() as u64).is_none_or(|end|end>self.inner.size) { return Err(Error::InvalidInput("write range exceeds buffer")); }
        Error::status(unsafe { rv_buffer_write(self.inner.raw.as_ptr(),offset,bytes.as_ptr().cast(),bytes.len() as u64) })
    }
    pub fn read(&self, offset:u64, bytes:&mut[u8]) -> Result<(),Error> {
        if offset.checked_add(bytes.len() as u64).is_none_or(|end|end>self.inner.size) { return Err(Error::InvalidInput("read range exceeds buffer")); }
        Error::status(unsafe { rv_buffer_read(self.inner.raw.as_ptr(),offset,bytes.as_mut_ptr().cast(),bytes.len() as u64) })
    }
    /// Persistent host address of a `BufferKind::Shared` (host-visible, VMA-mapped) buffer; `None` for device-local buffers.
    pub fn host_ptr(&self) -> Option<NonNull<u8>> { NonNull::new(unsafe { rv_buffer_map(self.inner.raw.as_ptr()) }.cast()) }
    /// Flush host writes in `[offset, offset+length)` (vmaFlushAllocation; a no-op on coherent memory).
    pub fn flush_range(&self, offset:u64, length:u64) -> Result<(),Error> {
        if offset.checked_add(length).is_none_or(|end|end>self.inner.size) { return Err(Error::InvalidInput("flush range exceeds buffer")); }
        Error::status(unsafe { rv_buffer_flush_range(self.inner.raw.as_ptr(),offset,length) })
    }
    pub fn flush(&self, bytes:&[u8]) -> Result<(),Error> {
        if bytes.len() as u64>self.inner.size { return Err(Error::InvalidInput("flush range exceeds buffer")); }
        Error::status(unsafe { rv_buffer_flush(self.inner.raw.as_ptr(),bytes.as_ptr().cast(),bytes.len() as u64) })
    }
    pub fn invalidate(&self, bytes:&mut[u8]) -> Result<(),Error> {
        if bytes.len() as u64>self.inner.size { return Err(Error::InvalidInput("invalidate range exceeds buffer")); }
        Error::status(unsafe { rv_buffer_invalidate(self.inner.raw.as_ptr(),bytes.as_mut_ptr().cast(),bytes.len() as u64) })
    }
    pub fn flush_view(&self, view:&ZeroedView, byte_len:u64) -> Result<(),Error> {
        if byte_len>self.inner.size||byte_len>view.len as u64*4 { return Err(Error::InvalidInput("flush view exceeds buffer or view")); }
        Error::status(unsafe { rv_buffer_flush(self.inner.raw.as_ptr(),view.ptr.as_ptr().cast(),byte_len) })
    }
    pub fn invalidate_view(&self, view:&mut ZeroedView, byte_len:u64) -> Result<(),Error> {
        if byte_len>self.inner.size||byte_len>view.len as u64*4 { return Err(Error::InvalidInput("invalidate view exceeds buffer or view")); }
        Error::status(unsafe { rv_buffer_invalidate(self.inner.raw.as_ptr(),view.ptr.as_ptr().cast(),byte_len) })
    }
    fn raw(&self)->*mut c_void { self.inner.raw.as_ptr() }
}
pub struct ZeroedView { ptr:NonNull<f32>, len:usize, layout:Option<Layout> }
impl ZeroedView {
    pub fn new(count:usize)->Result<Self,Error>{
        let layout=Layout::array::<f32>(count).map_err(|_|Error::InvalidInput("view size overflow"))?;
        if count==0{return Ok(Self{ptr:NonNull::dangling(),len:0,layout:None});}
        let ptr=NonNull::new(unsafe{alloc_zeroed(layout)}.cast::<f32>()).ok_or(Error::VulkanResult(-1))?;
        Ok(Self{ptr,len:count,layout:Some(layout)})
    }
    pub fn len(&self)->usize{self.len}
    pub fn is_empty(&self)->bool{self.len==0}
    pub fn as_slice(&self)->&[f32]{unsafe{std::slice::from_raw_parts(self.ptr.as_ptr(),self.len)}}
    pub fn as_mut_slice(&mut self)->&mut[f32]{unsafe{std::slice::from_raw_parts_mut(self.ptr.as_ptr(),self.len)}}
}
impl Drop for ZeroedView { fn drop(&mut self){if let Some(layout)=self.layout{unsafe{dealloc(self.ptr.as_ptr().cast(),layout)}}} }

pub struct ShaderModule{raw:NonNull<c_void>,device:Arc<DeviceInner>}
impl Drop for ShaderModule{fn drop(&mut self){unsafe{rv_shader_destroy(self.device.raw.as_ptr(),self.raw.as_ptr())}}}

#[derive(Clone)]
pub struct Pipeline {
    inner: Arc<PipelineInner>,
}
struct PipelineInner {
    raw: NonNull<c_void>,
    device: Arc<DeviceInner>,
}
impl Pipeline{
    pub fn compute(device:&Device,module:&ShaderModule,entry:&str,bindings:&[Binding])->Result<Self,Error>{
        same(&device.inner,&module.device)?;
        validate_bindings(bindings)?;
        let entry=CString::new(entry).map_err(|_|Error::InvalidInput("entry point contains NUL"))?;
        let mut raw=std::ptr::null_mut();
        let cache=device.inner.pipeline_cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let result=unsafe{rv_compute_pipeline_create(device.raw(),module.raw.as_ptr(),entry.as_ptr(),bindings.as_ptr(),bindings.len() as u32,&mut raw)};
        drop(cache);
        Error::status(result)?;
        Ok(Self { inner: Arc::new(PipelineInner { raw: nonnull(raw)?, device: device.inner.clone() }) })
    }
    pub fn render(device:&Device,vertex:&ShaderModule,fragment:Option<&ShaderModule>,bindings:&[Binding],descriptor:PipelineDescriptor)->Result<Self,Error>{
        same(&device.inner,&vertex.device)?;if let Some(f)=fragment{same(&device.inner,&f.device)?;}
        if !(0..=6).contains(&descriptor.blend)||!(0..=2).contains(&descriptor.topology)||![1,2,4,8,16,32,64].contains(&descriptor.samples)||!(0..=6).contains(&descriptor.color_format){return Err(Error::InvalidInput("invalid render pipeline descriptor"));}
        validate_bindings(bindings)?;
        let d=NativePipelineDescriptor{blend:descriptor.blend,topology:descriptor.topology,color_format:descriptor.color_format,has_depth:descriptor.has_depth as u8,samples:descriptor.samples};let mut raw=std::ptr::null_mut();
        let cache=device.inner.pipeline_cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let result=unsafe{rv_render_pipeline_create(device.raw(),vertex.raw.as_ptr(),fragment.map_or(std::ptr::null_mut(),|f|f.raw.as_ptr()),bindings.as_ptr(),bindings.len() as u32,&d,&mut raw)};
        drop(cache);
        Error::status(result)?;
        Ok(Self { inner: Arc::new(PipelineInner { raw: nonnull(raw)?, device: device.inner.clone() }) })
    }
}
impl Drop for PipelineInner{fn drop(&mut self){unsafe{rv_pipeline_destroy(self.raw.as_ptr())}}}

#[derive(Clone)]
pub struct Texture {
    raw: NonNull<c_void>,
    // Queue native destruction while the device is still alive; fields drop in declaration order.
    _owner: Arc<TextureOwner>,
    device: Arc<DeviceInner>,
    descriptor: TextureDescriptor,
}
#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<Texture>() == 56);
struct TextureOwner{raw:NonNull<c_void>}
impl Texture{
    pub fn descriptor(&self)->TextureDescriptor{self.descriptor}
    pub fn native_view(&self)->*mut c_void{unsafe{rv_texture_native_view(self.raw.as_ptr())}}
    /// Write a 2D rectangle (`args.buffer_offset` is ignored; rows `bytes_per_row` apart, last row needs only its pixels).
    pub fn write(&self,bytes:&[u8],args:BlitDescriptor)->Result<(),Error>{
        let n=self.write_layout(bytes,args)?;
        Error::status(unsafe{rv_texture_write(self.raw.as_ptr(),bytes.as_ptr().cast(),&n)})
    }
    fn write_layout(&self,bytes:&[u8],args:BlitDescriptor)->Result<NativeBlit,Error>{
        let d=self.descriptor;let mip=args.mip_level;
        let width=d.width.checked_shr(mip).unwrap_or(0).max(1);let height=d.height.checked_shr(mip).unwrap_or(0).max(1);
        if args.texel_bytes==0||mip>=d.mip_levels||args.bytes_per_row%args.texel_bytes!=0||args.x<0||args.y<0||args.z!=0||args.depth!=1||args.width==0||args.height==0||
            (args.x as u32).checked_add(args.width).is_none_or(|end|end>width)||(args.y as u32).checked_add(args.height).is_none_or(|end|end>height)||
            args.bytes_per_row<args.width.saturating_mul(args.texel_bytes)||
            (args.bytes_per_row as u64*(args.height as u64-1)+args.width as u64*args.texel_bytes as u64)>bytes.len() as u64{return Err(Error::InvalidInput("invalid texture write layout"));}
        Ok(NativeBlit{offset:0,bytes_per_row:args.bytes_per_row,texel:args.texel_bytes,mip:mip,x:args.x,y:args.y,z:0,width:args.width,height:args.height,depth:1})
    }
    /// Reads every `every`th row, the first among them, into rows of `bytes` that follow each other.
    pub fn read(&self,bytes:&mut[u8],bytes_per_row:u64,texel_bytes:u32,every:u32)->Result<(),Error>{
        if texel_bytes==0||every==0||bytes_per_row%texel_bytes as u64!=0||bytes_per_row<self.descriptor.width as u64*texel_bytes as u64||
            bytes_per_row.checked_mul((self.descriptor.height as u64).div_ceil(every as u64)).is_none_or(|n|n>bytes.len() as u64){return Err(Error::InvalidInput("invalid texture read layout"));}
        Error::status(unsafe{rv_texture_read(self.raw.as_ptr(),bytes.as_mut_ptr().cast(),bytes_per_row,texel_bytes,every)})
    }
}
impl Drop for TextureOwner{fn drop(&mut self){unsafe{rv_texture_destroy(self.raw.as_ptr())}}}

pub struct Sampler{raw:NonNull<c_void>,device:Arc<DeviceInner>}
impl Drop for Sampler{fn drop(&mut self){unsafe{rv_sampler_destroy(self.device.raw.as_ptr(),self.raw.as_ptr())}}}

pub struct Surface{raw:NonNull<c_void>,device:Arc<DeviceInner>,acquired:bool,_not_send:PhantomData<Rc<()>>}
impl Surface{
    /// Wayland surfaces report no size: the host says how large the swapchain images are. Ignored where the OS reports one.
    pub fn set_extent(&mut self,width:u32,height:u32){self.acquired=false;unsafe{rv_surface_set_extent(self.raw.as_ptr(),width,height)}}
    pub fn configure(&mut self,immediate:bool)->Result<(),Error>{self.acquired=false;Error::status(unsafe{rv_surface_configure(self.raw.as_ptr(),immediate)})}
    pub fn acquire(&mut self)->Result<Acquire,Error>{
        if self.acquired{return Err(Error::InvalidInput("surface image is already acquired"));}
        let mut image=0;Error::status(unsafe{rv_surface_acquire(self.raw.as_ptr(),&mut image)})?;
        match image{-1=>Ok(Acquire::TimedOut),-2=>Ok(Acquire::Occluded),n if n>=0=>{self.acquired=true;Ok(Acquire::Image(n as u32))},_=>Err(Error::InvalidInput("invalid surface image result"))}
    }
    pub fn discard(&mut self){unsafe{rv_surface_discard(self.raw.as_ptr())};self.acquired=false}
    /// Copies `source` into the acquired image and presents it: `copy` None copies the whole image, else only those
    /// rects onto the image's previous contents (at most 16). `regions` (at most 16) become VkPresentRegionsKHR when
    /// the device has VK_KHR_incremental_present.
    pub fn present(&mut self,commands:&mut Commands,source:&Texture,copy:Option<&[Rect]>,regions:&[Rect])->Result<u64,Error>{
        if !self.acquired{return Err(Error::InvalidInput("surface image was not acquired"));}
        same(&self.device,&source.device)?;same(&self.device,&commands.queue.device)?;
        let rects=copy.unwrap_or(&[]);
        if rects.len()>16||regions.len()>16{return Err(Error::InvalidInput("more than 16 present rects"));}
        let mut epoch=0;let mut committed=false;
        // SAFETY: live handles of this device; the rect slices outlive the call.
        let result=unsafe{rv_commit_present(commands.raw.as_ptr(),self.raw.as_ptr(),source.raw.as_ptr(),rects.as_ptr(),rects.len() as u32,copy.is_none(),regions.as_ptr(),regions.len() as u32,&mut epoch,&mut committed)};
        if committed{commands.active=false;self.acquired=false;}
        Error::status(result)?;Ok(epoch)
    }
}
impl Surface{
    /// The swapchain generation (bumped by each rebuild), image count and extent, and whether presents carry regions.
    pub fn state(&self)->SurfaceState{
        let (mut images,mut width,mut height,mut incremental)=(0,0,0,false);
        let generation=unsafe{rv_surface_state(self.raw.as_ptr(),&mut images,&mut width,&mut height,&mut incremental)};
        SurfaceState{generation,images,width,height,incremental}
    }
    /// Presents so far: whole copies, damage-only copies, rects those copied, presents that carried regions.
    pub fn stats(&self)->[u64;4]{let mut out=[0;4];unsafe{rv_surface_stats(self.raw.as_ptr(),out.as_mut_ptr())};out}
    /// Test capture: each present also copies the presented image into a `bytes`-sized host buffer (0: off).
    pub fn capture(&mut self,bytes:u64)->Result<(),Error>{Error::status(unsafe{rv_surface_capture(self.raw.as_ptr(),bytes)})}
    /// The last captured present, BGRA8 rows of width*4 bytes; read after its commands completed.
    pub fn captured(&self,out:&mut [u8])->Result<(),Error>{Error::status(unsafe{rv_surface_captured(self.raw.as_ptr(),out.as_mut_ptr().cast(),out.len() as u64)})}
}
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub struct SurfaceState{pub generation:u64,pub images:u32,pub width:u32,pub height:u32,pub incremental:bool}
impl Drop for Surface{fn drop(&mut self){unsafe{rv_surface_destroy(self.raw.as_ptr())}}}

fn check_instance_range(instances:&Buffer,offset:u64,count:u32,kind:InstanceKind)->Result<(),Error>{
    let stride=if kind==InstanceKind::GpuUserIdInstances { GPU_USER_ID_INSTANCE_SIZE } else { 68 };
    let bytes=u64::from(count)*stride;
    if count==0||offset%4!=0||offset.checked_add(bytes).is_none_or(|end|end>instances.size){return Err(Error::InvalidInput("instance records exceed buffer"));}
    Ok(())
}

struct AccelInner { raw:NonNull<c_void>,_device:Arc<DeviceInner>,_buffers:RefCell<Vec<Arc<BufferInner>>>,_children:Vec<Arc<AccelInner>> }
impl Drop for AccelInner { fn drop(&mut self){unsafe{rv_accel_destroy(self.raw.as_ptr())}} }
#[derive(Clone)]
pub struct AccelerationStructure{raw:NonNull<c_void>,device:Arc<DeviceInner>,inner:Arc<AccelInner>}
fn acceleration(raw:NonNull<c_void>,device:Arc<DeviceInner>,buffers:Vec<Arc<BufferInner>>,children:Vec<Arc<AccelInner>>)->AccelerationStructure{
    let inner=Arc::new(AccelInner{raw,_device:device.clone(),_buffers:RefCell::new(buffers),_children:children});
    AccelerationStructure{raw,device,inner}
}
impl AccelerationStructure {
    pub fn sizes(&self)->AccelerationSizes{let mut s=NativeAccelSizes{structure:0,build_scratch:0,update_scratch:0};unsafe{rv_accel_sizes(self.raw.as_ptr(),&mut s)};AccelerationSizes{structure_bytes:s.structure,build_scratch_bytes:s.build_scratch,update_scratch_bytes:s.update_scratch}}
    fn raw(&self)->*mut c_void{self.raw.as_ptr()}
}

// Compositor hooks (Linux): dmabuf import and allocation, the DRM format query, sync_file fences.
#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(target_os = "linux")]
mod linux {
    use super::{nonnull, format_code, Device, Error, Texture, TextureDescriptor, TextureOwner};
    use ogpu_core::dmabuf;
    use std::ffi::c_void;
    use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, IntoRawFd, OwnedFd};
    use std::sync::Arc;
    use std::time::Duration;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct NativePlane { fd: i32, offset: u32, stride: u32 }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct NativeDmabuf { width: u32, height: u32, format: i32, plane_count: u32, modifier: u64, planes: [NativePlane; 4] }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct NativeModifier { modifier: u64, planes: u32, max_width: u32, max_height: u32, texture: u8, render: u8 }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct NativeExternal { dmabuf: u8, modifiers: u8, sync_export: u8, sync_import: u8, dmabuf_sync: u8 }

    unsafe extern "C" {
        fn rv_device_external(device: *mut c_void, out: *mut NativeExternal);
        fn rv_dmabuf_modifiers(device: *mut c_void, format: i32, out: *mut NativeModifier, capacity: u32, count: *mut u32) -> i32;
        fn rv_dmabuf_import(device: *mut c_void, dmabuf: *const NativeDmabuf, render: bool, out: *mut *mut c_void) -> i32;
        fn rv_sync_file_export(device: *mut c_void, fd: *mut i32) -> i32;
        fn rv_fence_request(device: *mut c_void) -> i32;
        fn rv_fence_take(device: *mut c_void) -> i32;
        fn rv_sync_file_import(device: *mut c_void, fd: i32) -> i32;
        fn rv_sync_file_wait(fd: i32, timeout_ms: i32, ready: *mut u8) -> i32;
        fn rv_dmabuf_sync_file_export(dmabuf: i32, write: bool, fd: *mut i32) -> i32;
        fn rv_dmabuf_sync_file_import(dmabuf: i32, sync: i32, write: bool) -> i32;
    }

    fn status(code: i32) -> Result<(), Error> {
        match code {
            -7 => Err(Error::Unsupported("the device lacks the Vulkan extension")),
            -11 => Err(Error::Unsupported("format, modifier or plane layout is not importable")),
            -1000011001 => Err(Error::InvalidInput("dmabuf does not match its format, modifier or size limits")),
            code => Error::status(code),
        }
    }

    impl Device {
        pub fn external(&self) -> dmabuf::External {
            let mut e = NativeExternal::default();
            unsafe { rv_device_external(self.raw(), &mut e) };
            dmabuf::External { dmabuf: e.dmabuf != 0, drm_modifiers: e.modifiers != 0, sync_file_export: e.sync_export != 0, sync_file_import: e.sync_import != 0, dmabuf_sync_file: e.dmabuf_sync != 0 }
        }
        /// Every format of the portable table with at least one importable modifier.
        pub fn dmabuf_formats(&self) -> Result<Vec<dmabuf::Format>, Error> {
            let mut formats = Vec::new();
            for (fourcc, format) in dmabuf::FORMATS {
                let mut native = [NativeModifier::default(); 64];
                let mut count = 0;
                status(unsafe { rv_dmabuf_modifiers(self.raw(), format_code(format), native.as_mut_ptr(), 64, &mut count) })?;
                let modifiers: Vec<_> = native[..count as usize].iter().map(|m| dmabuf::Modifier {
                    modifier: m.modifier, planes: m.planes, texture: m.texture != 0, render: m.render != 0, max_width: m.max_width, max_height: m.max_height,
                }).collect();
                if !modifiers.is_empty() { formats.push(dmabuf::Format { fourcc, modifiers }); }
            }
            Ok(formats)
        }
        /// Imports `buffer` with the shape `admitted` describes; the fds are duplicated, never taken.
        pub fn import_dmabuf(&self, admitted: &ogpu_core::validation::AdmittedTexture, buffer: &dmabuf::Dmabuf, render: bool) -> Result<Texture, Error> {
            if !admitted.admitted_for(&self.facts()?.capabilities()) { return Err(Error::WrongDevice); }
            if dmabuf::texture_format(buffer.fourcc) != Some(admitted.format) || admitted.width != i64::from(buffer.width) || admitted.height != i64::from(buffer.height) {
                return Err(Error::InvalidInput("admitted texture does not describe the dmabuf"));
            }
            if buffer.planes.is_empty() || buffer.planes.len() > 4 { return Err(Error::InvalidInput("a dmabuf has one to four planes")); }
            let format = format_code(admitted.format);
            let mut native = NativeDmabuf { width: buffer.width, height: buffer.height, format, plane_count: buffer.planes.len() as u32, modifier: buffer.modifier, ..Default::default() };
            for (dst, plane) in native.planes.iter_mut().zip(buffer.planes) {
                *dst = NativePlane { fd: plane.fd.as_raw_fd(), offset: plane.offset, stride: plane.stride };
            }
            let mut raw = std::ptr::null_mut();
            status(unsafe { rv_dmabuf_import(self.raw(), &native, render, &mut raw) })?;
            let raw = nonnull(raw)?;
            let descriptor = TextureDescriptor { width: buffer.width, height: buffer.height, depth: 1, mip_levels: 1, samples: 1, format, storage: false, attachment: render };
            Ok(Texture { raw, device: self.inner.clone(), descriptor, _owner: Arc::new(TextureOwner { raw }) })
        }
        /// A sync_file that signals once everything submitted to this device so far completes.
        pub fn export_sync_file(&self) -> Result<OwnedFd, Error> {
            let mut fd = -1;
            status(unsafe { rv_sync_file_export(self.raw(), &mut fd) })?;
            Ok(unsafe { OwnedFd::from_raw_fd(fd) })
        }
        /// The next commit also signals a sync_file; `take_fence` hands it out after that commit.
        pub fn fence_next_commit(&self) -> Result<(), Error> { status(unsafe { rv_fence_request(self.raw()) }) }
        pub fn take_fence(&self) -> Option<OwnedFd> {
            let fd = unsafe { rv_fence_take(self.raw()) };
            (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) })
        }
        /// The next submit waits for `fence` on the GPU; without SYNC_FD semaphore import, or on the second device of `create_two`,
        /// this waits on the CPU now.
        pub fn import_sync_file(&self, fence: OwnedFd) -> Result<(), Error> {
            status(unsafe { rv_sync_file_import(self.raw(), fence.into_raw_fd()) })
        }
    }

    /// Waits for a sync_file (any pollable fd) to signal; `None` waits forever. True when it signalled in time.
    pub fn wait_sync_file(fence: BorrowedFd<'_>, timeout: Option<Duration>) -> Result<bool, Error> {
        let ms = timeout.map_or(-1, |t| i32::try_from(t.as_nanos().div_ceil(1_000_000)).unwrap_or(i32::MAX));
        let mut ready = 0;
        status(unsafe { rv_sync_file_wait(fence.as_raw_fd(), ms, &mut ready) })?;
        Ok(ready != 0)
    }
    /// The dmabuf's implicit fences as a sync_file: its writers for a reader (`write == false`), all for a writer.
    pub fn dmabuf_export_sync_file(buffer: BorrowedFd<'_>, write: bool) -> Result<OwnedFd, Error> {
        let mut fd = -1;
        status(unsafe { rv_dmabuf_sync_file_export(buffer.as_raw_fd(), write, &mut fd) })?;
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }
    /// Adds `fence` to the dmabuf's implicit fences, as a reader or a writer.
    pub fn dmabuf_import_sync_file(buffer: BorrowedFd<'_>, fence: BorrowedFd<'_>, write: bool) -> Result<(), Error> {
        status(unsafe { rv_dmabuf_sync_file_import(buffer.as_raw_fd(), fence.as_raw_fd(), write) })
    }
}
