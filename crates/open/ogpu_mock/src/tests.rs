use crate::impl_;
use ogpu_core::{
    backend,
    error::ErrorKind,
    impl_ as virtual_impl,
    types::{BufferDescriptor, BufferUsage, Extent, Memory, Origin, TextureDescriptor, TextureFormat, TextureUsage},
};

static OWNER_RELEASES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
extern "C" fn release_test_owner(token: *mut std::ffi::c_void) {
    if !token.is_null() {
        OWNER_RELEASES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

fn select() {
    virtual_impl::select(impl_::implementation());
}

fn buffer(size: i64) -> BufferDescriptor {
    BufferDescriptor { label: None, size, usage: vec![BufferUsage::CopySrc, BufferUsage::CopyDst] }
}

#[test]
fn mock_implementation_tag_and_live_handles() {
    select();
    assert_eq!(virtual_impl::backend().unwrap(), "mock", "mock implementation tag changed");
    assert_eq!(virtual_impl::live_handles().unwrap(), 0);
    let device = backend::create_device(virtual_impl::create_driver().unwrap()).unwrap();
    let b = backend::create_buffer(&device, buffer(16), Some(Memory::Shared)).unwrap();
    assert_eq!(virtual_impl::live_handles().unwrap(), 1);
    backend::write_buffer(&b, 4, &[1, 2, 3, 4]).unwrap();
    assert_eq!(backend::read_buffer(&b, 4, 4).unwrap(), vec![1, 2, 3, 4]);
    assert_eq!(backend::allocated_size(&device), 16);
    assert!(backend::write_buffer(&b, 14, &[0; 4]).is_err());
    backend::destroy_buffer(&b).unwrap();
    assert_eq!(virtual_impl::live_handles().unwrap(), 0);
}

#[test]
fn adopted_mock_commands_end_pass_without_submitting_and_release_owner_once() {
    use std::ffi::c_void;
    let (driver, control) = crate::backend_mock::create();
    let device = backend::create_device(driver).unwrap();
    let queue = backend::create_queue(&device).unwrap();
    let source_commands = backend::begin_commands(&queue).unwrap();
    let exported = backend::native_commands(&source_commands).unwrap();
    let commands = backend::adopt_commands(&queue, exported).unwrap();
    let pass = backend::adopt_render_encoder(&commands, backend::NativePass {
        size: std::mem::size_of::<backend::NativePass>() as u32,
        vk_command_buffer: exported.vk_command_buffer,
        width_px: 32,
        height_px: 24,
        scale: 1.0,
        ..Default::default()
    }, TextureFormat::Rgba8Unorm, 1).unwrap();
    backend::end_render(&pass).unwrap();
    assert!(backend::commit(&commands).is_err());
    assert!(!crate::backend_mock::trace(&control).iter().any(|entry| entry.starts_with("commit:")));
    backend::abandon(&commands).unwrap();
    drop(commands);
    drop(pass);
    backend::abandon(&source_commands).unwrap();
    backend::destroy_queue(&queue).unwrap();
    backend::destroy_device(&device).unwrap();

    OWNER_RELEASES.store(0, std::sync::atomic::Ordering::SeqCst);
    let native = backend::NativeDevice {
        size: std::mem::size_of::<backend::NativeDevice>() as u32,
        backend: backend::NATIVE_MOCK,
        owner_token: 1usize as *mut c_void,
        release_owner: Some(release_test_owner),
        ..Default::default()
    };
    let adopted = crate::impl_::adopt(native).unwrap();
    let adopted_device = backend::create_device(adopted).unwrap();
    backend::destroy_device(&adopted_device).unwrap();
    drop(adopted_device);
    assert_eq!(OWNER_RELEASES.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn owned_rebegin_prepared_pass_follows_current_driver_generation() {
    use ogpu_core::render_pass::{Load, Store};

    let (driver, _) = crate::backend_mock::create_recording_render();
    let device = backend::create_device(driver).unwrap();
    let queue = backend::create_queue(&device).unwrap();
    let texture = backend::create_texture(&device, TextureDescriptor {
        label: None, width: 4, height: 4, depth: 1, mip_levels: 1, sample_count: 1,
        format: TextureFormat::Rgba8Unorm, usage: vec![TextureUsage::RenderAttachment],
    }).unwrap();
    let mut target = backend::prepare_render_target(&device, backend::RenderTarget {
        colors: vec![backend::ColorAttachment {
            texture: texture.clone(), resolve: None, load: Load::Clear, store: Store::Store,
            clear: (1., 0., 0., 1.),
        }],
        depth: None,
    }).unwrap();
    let commands = backend::begin_commands(&queue).unwrap();
    let cycle = |target: &mut backend::PreparedRenderTarget| {
        let recording = backend::native_commands(&commands).unwrap().vk_command_buffer;
        let pass = backend::render_prepared(&commands, target).unwrap();
        let recorded = backend::native_pass(&pass).unwrap().vk_command_buffer;
        backend::end_render(&pass).unwrap();
        let receipt = backend::commit(&commands).unwrap();
        backend::complete_through(&queue, receipt.epoch).unwrap();
        (recording, recorded, receipt.epoch)
    };
    let first = cycle(&mut target);
    backend::rebegin_commands(&commands).unwrap();
    let second = cycle(&mut target);
    assert_eq!(backend::completed_epoch(&queue), 2);

    drop(target);
    drop(commands);
    backend::destroy_texture(&texture).unwrap();
    backend::destroy_queue(&queue).unwrap();
    backend::destroy_device(&device).unwrap();

    assert_eq!(first.0, first.1, "first pass belongs to its recording");
    assert_ne!(first.0, second.0, "two different driver command buffers");
    assert_eq!(second.0, second.1, "epoch {} pass remained on epoch {}'s driver buffer", second.2, first.2);
}

#[test]
fn mock_refuses_what_it_cannot_run() {
    select();
    let device = backend::create_device(virtual_impl::create_driver().unwrap()).unwrap();
    let caps = backend::capabilities(&device);
    assert!(!caps.compute_pipeline && !caps.render_pipeline && !caps.ray_tracing);
    let queue = backend::create_queue(&device).unwrap();
    let commands = backend::begin_commands(&queue).unwrap();
    match backend::compute_encoder(&commands) {
        Err(error) => assert_eq!(error.kind, ErrorKind::Unsupported),
        Ok(_) => panic!("mock executed compute"),
    }
}

#[test]
fn queue_epochs_and_blit_replay() {
    select();
    let device = backend::create_device(virtual_impl::create_driver().unwrap()).unwrap();
    let queue = backend::create_queue(&device).unwrap();
    let source = backend::create_buffer(&device, buffer(512), Some(Memory::Shared)).unwrap();
    let pixels: Vec<u8> = (0..16).collect();
    backend::write_buffer(&source, 0, &pixels[..8]).unwrap();
    backend::write_buffer(&source, 256, &pixels[8..]).unwrap();
    let texture = backend::create_texture(
        &device,
        TextureDescriptor {
            label: None,
            width: 2,
            height: 2,
            depth: 1,
            mip_levels: 1,
            sample_count: 1,
            format: TextureFormat::Rgba8Unorm,
            usage: vec![TextureUsage::TextureCopyDst, TextureUsage::TextureBinding],
        },
    )
    .unwrap();
    let commands = backend::begin_commands(&queue).unwrap();
    let blit = backend::blit_encoder(&commands).unwrap();
    backend::buffer_to_texture(
        &blit,
        &source,
        None,
        256,
        512,
        &texture,
        None,
        Some(Origin { x: 0, y: 0, z: 0 }),
        Extent { width: 2, height: 2, depth: 1 },
    )
    .unwrap();
    backend::end_blit(&blit).unwrap();
    let receipt = backend::commit(&commands).unwrap();
    assert_eq!(receipt.epoch, 1);
    assert_eq!(backend::completed_epoch(&queue), 0);
    assert!(backend::poll_through(&queue, 1).unwrap());
    assert_eq!(backend::completed_epoch(&queue), 1);
    assert_eq!(backend::read_texture(&texture, 8).unwrap(), pixels);
    assert!(backend::complete_through(&queue, 1).is_err(), "epoch 1 is already complete");
}

#[test]
fn core_caps_frames_in_flight_and_times_completed_epochs() {
    select();
    let device = backend::create_device(virtual_impl::create_driver().unwrap()).unwrap();
    let queue = backend::create_queue(&device).unwrap();
    let submit = || backend::commit(&backend::begin_commands(&queue).unwrap());
    let receipts: Vec<_> = (0..3).map(|_| submit().unwrap()).collect();
    assert_eq!(submit().unwrap_err().kind, ErrorKind::Capacity, "a fourth frame in flight");
    assert!(backend::complete_through(&queue, 9).is_err(), "epoch was never submitted");
    backend::complete_through(&queue, receipts[1].epoch).unwrap();
    assert_eq!(backend::completed_epoch(&queue), 2);
    let timing = backend::gpu_timing(&queue);
    assert_eq!(timing.host_waits, 1, "an invalid epoch does not wait");
    assert_eq!(timing.submitted_epoch, receipts[2].epoch);
    assert!(backend::poll_through(&queue, receipts[2].epoch).unwrap());
    assert_eq!(backend::gpu_timing(&queue).host_waits, 1, "polling does not wait");
    assert_eq!(backend::gpu_duration(&queue, receipts[0]), None, "the mock reports no GPU time");
    submit().unwrap();
}

#[test]
fn mapped_view_is_a_host_copy_synchronised_by_flush_and_invalidate() {
    select();
    let device = backend::create_device(virtual_impl::create_driver().unwrap()).unwrap();
    let mapped = backend::create_mapped_buffer(&device, buffer(8)).unwrap();
    assert!(backend::flush_mapped(&mapped, 8).is_err(), "no host view was written");
    let view = backend::mapped_view(&mapped).unwrap();
    view.borrow_mut()[0] = 1.5;
    backend::flush_mapped(&mapped, 8).unwrap();
    assert_eq!(backend::read_buffer(&mapped, 0, 4).unwrap(), 1.5f32.to_le_bytes());
    backend::release_mapped_view(&mapped).unwrap();
    assert!(view.borrow()[0].is_nan(), "a kept view turns NaN");
    let successor = backend::mapped_view(&mapped).unwrap();
    assert!(!std::rc::Rc::ptr_eq(&view, &successor), "release drops the cached view");
    assert!(successor.borrow().iter().all(|value| value.is_nan()), "the successor starts NaN");
    backend::invalidate_mapped(&mapped, 8).unwrap();
    let again = backend::mapped_view(&mapped).unwrap();
    assert!(std::rc::Rc::ptr_eq(&again, &successor), "invalidate fills the cached successor");
    assert_eq!(again.borrow()[0], 1.5);
    assert_eq!(again.borrow()[1], 0.0);
}

#[test]
fn owned_readback_is_lazy_cross_thread_and_retains_the_allocation() {
    let (driver, _) = crate::backend_mock::create();
    let device = backend::create_device(driver).unwrap();
    let plain = backend::create_buffer(&device, buffer(8), None).unwrap();
    assert!(matches!(backend::owned_readback(&plain), Err(error) if error.kind == ErrorKind::InvalidArgument));
    backend::destroy_buffer(&plain).unwrap();

    let mapped = backend::create_mapped_buffer(&device, buffer(8)).unwrap();
    backend::write_buffer(&mapped, 0, &[1; 8]).unwrap();
    let readback = backend::owned_readback(&mapped).unwrap();
    backend::write_buffer(&mapped, 0, &[2, 3, 4, 5, 6, 7, 8, 9]).unwrap();
    // No GPU work is pending; the owner does not write while the foreign reader runs.
    let foreign = readback.clone();
    assert_eq!(std::thread::spawn(move || foreign(2, 4).unwrap()).join().unwrap(), [4, 5, 6, 7]);
    for (offset, length) in [(-1, 1), (9, 0), (7, 2), (i64::MAX, 1), (1, usize::MAX)] {
        assert_eq!(readback(offset, length).unwrap_err().kind, ErrorKind::InvalidArgument);
    }
    assert!(readback(8, 0).unwrap().is_empty());

    backend::destroy_buffer(&mapped).unwrap();
    assert!(matches!(backend::owned_readback(&mapped), Err(error) if error.kind == ErrorKind::StaleHandle));
    drop(mapped);
    backend::destroy_device(&device).unwrap();
    drop(device);
    // Allocation-lifetime conformance only: normal callers stop using readers at semantic free.
    assert_eq!(std::thread::spawn(move || readback(0, 8).unwrap()).join().unwrap(), [2, 3, 4, 5, 6, 7, 8, 9]);
}

#[test]
fn half_float_texture_round_trip() {
    select();
    let device = backend::create_device(virtual_impl::create_driver().unwrap()).unwrap();
    for (format, bytes_per_texel) in [(TextureFormat::R16Float, 2), (TextureFormat::Rg16Float, 4)] {
        let texture = backend::create_texture(&device, TextureDescriptor {
            label: None, width: 3, height: 2, depth: 1, mip_levels: 1, sample_count: 1, format,
            usage: vec![TextureUsage::TextureCopyDst, TextureUsage::TextureBinding],
        }).unwrap();
        let stride = 3 * bytes_per_texel;
        let pixels: Vec<u8> = (0..2 * stride as u8).collect();
        backend::write_texture(&texture, None, Origin { x: 0, y: 0, z: 0 },
            Extent { width: 3, height: 2, depth: 1 }, stride, &pixels).unwrap();
        assert_eq!(backend::read_texture(&texture, stride).unwrap(), pixels);
        backend::destroy_texture(&texture).unwrap();
    }
}

#[test]
fn texture_rect_write_and_stable_host_ring() {
    select();
    let device = backend::create_device(virtual_impl::create_driver().unwrap()).unwrap();
    let atlas = backend::create_texture(&device, TextureDescriptor {
        label: None, width: 4, height: 4, depth: 1, mip_levels: 1, sample_count: 1, format: TextureFormat::R8Unorm,
        usage: vec![TextureUsage::TextureCopyDst, TextureUsage::TextureBinding],
    }).unwrap();
    let extent = Extent { width: 2, height: 2, depth: 1 };
    backend::write_texture(&atlas, None, Origin { x: 1, y: 1, z: 0 }, extent, 4, &[1, 2, 0, 0, 3, 4]).unwrap();
    let mut expected = vec![0u8; 16];
    expected[5..7].copy_from_slice(&[1, 2]);
    expected[9..11].copy_from_slice(&[3, 4]);
    assert_eq!(backend::read_texture(&atlas, 4).unwrap(), expected);
    let outside = backend::write_texture(&atlas, None, Origin { x: 3, y: 3, z: 0 }, extent, 4, &[0; 6]);
    assert_eq!(outside.unwrap_err().kind, ErrorKind::InvalidArgument);
    let short = backend::write_texture(&atlas, None, Origin { x: 0, y: 0, z: 0 }, extent, 4, &[0; 5]);
    assert_eq!(short.unwrap_err().kind, ErrorKind::InvalidArgument);

    let ring = backend::create_host_buffer(&device, buffer(64)).unwrap();
    let (pointer, length) = backend::host_ptr(&ring).unwrap();
    assert_eq!((length, backend::host_ptr(&ring).unwrap().0), (64, pointer));
    unsafe { std::slice::from_raw_parts_mut(pointer.as_ptr().add(8), 3) }.copy_from_slice(&[7, 8, 9]);
    backend::flush_host_range(&ring, 8, 3).unwrap();
    assert_eq!(backend::read_buffer(&ring, 8, 3).unwrap(), vec![7, 8, 9]);
    assert!(backend::flush_host_range(&ring, 63, 2).is_err());
    let local = backend::create_buffer(&device, buffer(64), Some(Memory::DeviceLocal)).unwrap();
    assert_eq!(backend::host_ptr(&local).unwrap_err().kind, ErrorKind::Unsupported);
}

/// A backend without compositor hooks reports none and refuses each one as Unsupported.
#[cfg(unix)]
#[test]
fn mock_has_no_compositor_hooks() {
    use ogpu_core::dmabuf::{self, Dmabuf, Plane};
    use std::os::fd::AsFd;
    select();
    let device = backend::create_device(virtual_impl::create_driver().unwrap()).unwrap();
    assert_eq!(backend::external(&device), dmabuf::External::default());
    assert!(backend::dmabuf_formats(&device).is_empty());
    let (reader, _writer) = std::io::pipe().unwrap();
    let planes = [Plane { fd: reader.as_fd(), offset: 0, stride: 16 }];
    let buffer = Dmabuf { width: 4, height: 4, fourcc: dmabuf::ABGR8888, modifier: dmabuf::MOD_LINEAR, planes: &planes };
    assert_eq!(backend::import_dmabuf(&device, &buffer, true).err().unwrap().kind, ErrorKind::Unsupported);
    assert_eq!(backend::import_dmabuf(&device, &Dmabuf { planes: &[], ..buffer }, false).err().unwrap().kind, ErrorKind::InvalidArgument);
    assert_eq!(backend::import_dmabuf(&device, &Dmabuf { fourcc: dmabuf::fourcc(b"NV12"), ..buffer }, false).err().unwrap().kind, ErrorKind::Unsupported);
    let queue = backend::create_queue(&device).unwrap();
    assert_eq!(backend::export_sync_file(&queue).unwrap_err().kind, ErrorKind::Unsupported);
    assert_eq!(backend::import_sync_file(&queue, reader.into()).unwrap_err().kind, ErrorKind::Unsupported);
}
