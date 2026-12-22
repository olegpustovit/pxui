//! Real GPU buffers for the dmabuf tests, from the system's libgbm on the first render node. NVIDIA renders only to its own
//! block-linear layouts, so no file or udmabuf can stand in for one.
use std::ffi::{c_char, c_int, c_void};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
}

pub struct Buffer { pub fd: OwnedFd, pub width: u32, pub height: u32, pub fourcc: u32, pub stride: u32, pub offset: u32, pub modifier: u64 }

/// A buffer in one of `modifiers`; None without libgbm, a render node or a layout the driver can allocate.
pub fn allocate(width: u32, height: u32, fourcc: u32, modifiers: &[u64]) -> Option<Buffer> {
    type Ptr = *mut c_void;
    let node = std::fs::OpenOptions::new().read(true).write(true).open("/dev/dri/renderD128").ok()?;
    // SAFETY: the signatures are gbm.h's; the device and buffer object are destroyed once, and the exported fd is ours.
    unsafe {
        let library = dlopen(c"libgbm.so.1".as_ptr(), 2);
        if library.is_null() { return None; }
        let symbol = |name: &std::ffi::CStr| { let at = dlsym(library, name.as_ptr()); (!at.is_null()).then_some(at) };
        let create: extern "C" fn(c_int) -> Ptr = std::mem::transmute(symbol(c"gbm_create_device")?);
        let destroy: extern "C" fn(Ptr) = std::mem::transmute(symbol(c"gbm_device_destroy")?);
        let bo_create: extern "C" fn(Ptr, u32, u32, u32, *const u64, u32, u32) -> Ptr = std::mem::transmute(symbol(c"gbm_bo_create_with_modifiers2")?);
        let bo_destroy: extern "C" fn(Ptr) = std::mem::transmute(symbol(c"gbm_bo_destroy")?);
        let bo_fd: extern "C" fn(Ptr) -> c_int = std::mem::transmute(symbol(c"gbm_bo_get_fd")?);
        let bo_stride: extern "C" fn(Ptr) -> u32 = std::mem::transmute(symbol(c"gbm_bo_get_stride")?);
        let bo_offset: extern "C" fn(Ptr, c_int) -> u32 = std::mem::transmute(symbol(c"gbm_bo_get_offset")?);
        let bo_modifier: extern "C" fn(Ptr) -> u64 = std::mem::transmute(symbol(c"gbm_bo_get_modifier")?);
        let device = create(node.as_raw_fd());
        if device.is_null() { return None; }
        const RENDERING: u32 = 1 << 2;
        let bo = bo_create(device, width, height, fourcc, modifiers.as_ptr(), modifiers.len() as u32, RENDERING);
        let mut buffer = None;
        if !bo.is_null() {
            let fd = bo_fd(bo);
            if fd >= 0 { buffer = Some(Buffer { fd: OwnedFd::from_raw_fd(fd), width, height, fourcc, stride: bo_stride(bo), offset: bo_offset(bo, 0), modifier: bo_modifier(bo) }); }
            bo_destroy(bo);
        }
        destroy(device);
        buffer
    }
}
