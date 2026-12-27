use super::*;
use mem_sys as _;

#[test]
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn gpu_warm_view_headers_fit_all_alignment_offsets() {
    #[cfg(any(windows, target_os = "linux"))]
    ogpu_core::impl_::select(ogpu_core::impl_::Impl {
        backend: ogpu_vulkan::impl_::BACKEND,
        create_driver: || ogpu_vulkan::backend::create_with_validation((true, true)),
        live_handles: ogpu_vulkan::impl_::live_handles,
    });
    #[cfg(target_os = "macos")]
    ogpu_core::impl_::select(ogpu_metal::impl_::implementation());
    let device = backend::create_device(ogpu_core::impl_::create_driver().unwrap()).unwrap();
    let mut painter = Painter::new(&device, ColorFormat::Rgba8Unorm, DepthFormat::NoDepth, 1, (64, 64), (64, 64)).unwrap();
    for _ in 0..FRAMES {
        painter.begin_frame();
        painter.set_view(300, View::IDENTITY).unwrap();
        painter.header([640, 480], 1.0, 0).unwrap();
    }
    painter.begin_frame();
    mem_sys::local_reset();
    for first in 0..4 {
        painter.header([640, 480], 1.0, first).unwrap();
    }
    let allocations = mem_sys::local_alloc_count();
    drop(painter);
    backend::destroy_device(&device).unwrap();
    assert_eq!(allocations, 0, "the already warm view table needed a new upload ring");
}
