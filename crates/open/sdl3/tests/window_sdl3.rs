//! Real native layer ownership runs on the process initial thread, outside libtest workers.
#[path = "../../../../tools/t/window_harness.rs"]
mod window;

fn release_keepalive() {}

fn main() {
    sdl3::init::configure_native_process().expect("SDL window tests require the process initial thread");
    window::run(&[
        #[cfg(target_os = "macos")]
        ("cocoa_layer_ownership_and_trackpad_phases", cocoa_layer_ownership_and_trackpad_phases),
        #[cfg(target_os = "windows")]
        ("windows_sys_layer_token_dies_before_parent_hwnd", windows_sys_layer_token_dies_before_parent_hwnd),
    ]);
}

#[cfg(target_os = "macos")]
fn cocoa_layer_ownership_and_trackpad_phases() {
    // Trackpad phases need a real Cocoa window; the dummy driver cannot cover this case.
    if std::env::var("SDL_VIDEODRIVER").ok().as_deref() == Some("dummy") {
        eprintln!("RAYS_TEST_SKIP: trackpad phases require a real Cocoa window");
        assert!(std::env::var("RAYS_ALLOW_SKIP").as_deref() == Ok("1"), "RAYS_ALLOW_SKIP=1 explicitly permits skipping Cocoa coverage");
        return;
    }
    // Native startup reports whether this process can reach a window server.
    if let Err(e) = sdl3::init::init(&[sdl3::init::Subsystem::Video, sdl3::init::Subsystem::Events]) {
        assert!(e.message().contains("not available") || e.message().contains("No available video device"), "{e:?}");
        eprintln!("RAYS_TEST_SKIP: skipped: no window server ({})", e.message());
        assert!(std::env::var("RAYS_ALLOW_SKIP").as_deref() == Ok("1"), "missing required GPU/display/audio support; RAYS_ALLOW_SKIP=1 explicitly permits skipping");
        return;
    }
    let mut window = sdl3::Window::create(
        "SDL3 Rust Metal test", 64, 48,
        &[sdl3::WindowFlag::Hidden, sdl3::WindowFlag::HighPixelDensity, sdl3::WindowFlag::Metal],
    ).unwrap();
    let (logical_width, logical_height) = window.size().unwrap();
    let (pixel_width, pixel_height) = window.size_in_pixels().unwrap();
    let density = window.pixel_density().unwrap();
    assert!(density > 0.0 && density.is_finite());
    assert!((pixel_width as f32 / logical_width as f32 - density).abs() < 0.01);
    assert!((pixel_height as f32 / logical_height as f32 - density).abs() < 0.01);
    window.set_size(80, 60).unwrap();
    window.sync().unwrap();
    assert_eq!(window.size().unwrap(), (80, 60));
    let (resized_width, resized_height) = window.size_in_pixels().unwrap();
    assert!((resized_width as f32 / 80.0 - density).abs() < 0.01);
    assert!((resized_height as f32 / 60.0 - density).abs() < 0.01);
    window.set_resizable(false).unwrap();
    window.set_resizable(true).unwrap();
    window.center().unwrap();
    window.set_background(0.95, 0.95, 0.93).unwrap();
    sdl3::text_input::clear_area(&window).unwrap();
    mem_sys::local_reset();
    for _ in 0..100 { sdl3::text_input::clear_area(&window).unwrap(); }
    assert_eq!(mem_sys::local_alloc_count(),0,"clearing native IME geometry must not allocate Rust objects");

    let _ = sdl3::event::poll_coalesced().unwrap();
    let mut touches=Vec::with_capacity(8);
    for round in 0..100 {
        mem_sys::local_reset();
        assert!(sdl3_sys::test_util::push_touch_trace(window.id().unwrap()));
        touches.clear();
        sdl3::event::poll_coalesced_into(&mut touches).unwrap();
        assert_eq!(touches.len(),4);
        for (index,(id,event)) in touches.iter().enumerate() {
            assert_eq!(*id,window.id().unwrap(),"a touch names its window");
            let sdl3::Event::Touch {device,finger,phase,x,y,pressure,seconds}=event else {panic!("expected touch, got {event:?}");};
            assert_eq!((*device,*finger),(u64::MAX,0xfedcba9876543210));
            assert_eq!((*x,*y,*pressure),(-20.0,75.0,0.375));
            assert!((*seconds-(1.0+index as f64*0.01)).abs()<1e-9);
            assert_eq!(*phase,[sdl3::TouchPhase::Began,sdl3::TouchPhase::Moved,sdl3::TouchPhase::Ended,sdl3::TouchPhase::Cancelled][index]);
        }
        if round>=2 {assert_eq!(mem_sys::local_alloc_count(),0,"native touch decoding allocated when warm");}
    }
    for (points, phase) in [(0, 1), (-7, 2), (0, 4)] {
        sdl3_sys::test_util::post_scroll(points, phase);
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut phases = Vec::new();
    while phases.len() < 3 && std::time::Instant::now() < deadline {
        phases.extend(sdl3::event::poll_coalesced().unwrap().into_iter().filter_map(|(_, event)| {
            if let sdl3::Event::Scroll { phase, y, .. } = event { Some((phase, y)) } else { None }
        }));
        if phases.len() < 3 { std::thread::sleep(std::time::Duration::from_millis(10)); }
    }
    assert!(matches!(phases.as_slice(), [
        (sdl3::ScrollPhase::Began, _),
        (sdl3::ScrollPhase::Changed, y),
        (sdl3::ScrollPhase::Ended, _),
    ] if y.abs() == 7.0));

    let mut view = sdl3::MetalView::create(&window).unwrap();
    let token = view.layer().unwrap();
    {
        // AppKit gestures decoded by the window's native sample source: each event is a real NSEvent.
        use sdl3_sys::pointing::{self, Pointing};
        let mut source = Pointing::open(&token).expect("a Cocoa window has a pointing source");
        while source.take().is_some() {}
        for round in 0..20 {
            mem_sys::local_reset();
            assert!(source.test_gesture(8, 0.0, 1, (10.0, 20.0)));
            assert!(source.test_gesture(8, 0.25, 2, (10.0, 20.0)));
            assert!(source.test_gesture(8, 0.0, 4, (10.0, 20.0)));
            assert!(source.test_gesture(5, 12.5, 2, (30.0, 5.0)));
            assert!(source.test_gesture(22, 0.0, 0, (40.0, 8.0)));
            assert!(source.test_gesture(16, 0.0, 0, (1.0, 2.0)));
            let mut seen = [pointing::Sample::default(); 6];
            for slot in &mut seen { *slot = source.take().expect("six samples queued"); }
            assert!(source.take().is_none());
            assert_eq!(seen.map(|s| s.kind), [pointing::MAGNIFY, pointing::MAGNIFY, pointing::MAGNIFY, pointing::ROTATE, pointing::SMART_MAGNIFY, pointing::SWIPE]);
            assert_eq!([seen[0].phase, seen[1].phase, seen[2].phase, seen[3].phase], [pointing::PHASE_BEGAN, pointing::PHASE_CHANGED, pointing::PHASE_ENDED, pointing::PHASE_CHANGED]);
            assert!((seen[1].dx - 0.25).abs() < 1e-9 && seen[0].dx == 0.0, "magnification step: {:?}", seen[1]);
            assert!((seen[3].dx - 12.5).abs() < 1e-6, "rotation in degrees: {:?}", seen[3]);
            assert_eq!((seen[1].x, seen[1].y, seen[4].x, seen[4].y), (10.0, 20.0, 40.0, 8.0), "the point travels with the sample");
            if round >= 2 { assert_eq!(mem_sys::local_alloc_count(), 0, "native gesture decoding allocated Rust objects when warm"); }
        }
    }
    let second = view.layer().unwrap();
    assert!(token.alive());
    assert_eq!(token.owner_id(), second.owner_id());
    assert_eq!(token.generation(), second.generation());
    assert_eq!(window.destroy().unwrap_err().kind(), sdl3::ErrorKind::ParentHasDependents);
    view.destroy().unwrap();
    view.destroy().unwrap();
    assert!(!token.alive());
    match view.layer() {
        Err(error) => assert_eq!(error.kind(), sdl3::ErrorKind::Destroyed),
        Ok(_) => panic!("destroyed Metal view remained usable"),
    }
    window.destroy().unwrap();
    assert_eq!(sdl3::text_input::clear_area(&window).unwrap_err().kind(),sdl3::ErrorKind::Destroyed);
    let mut native_window = sdl3_sys::Window::create(
        "SDL3 sys parent-retention test", 32, 24,
        &[sdl3_sys::WindowFlag::Hidden, sdl3_sys::WindowFlag::Metal],
    ).unwrap_or_else(|error| panic!("{}", error.message));
    let mut native_view = sdl3_sys::MetalView::create(&native_window)
        .unwrap_or_else(|error| panic!("{}", error.message));
    let token = native_view.layer_token(99).unwrap_or_else(|error| panic!("{}", error.message));
    let (owner, generation) = (token.owner_id(), token.generation());
    assert!(token.borrow(owner, generation).is_some());
    assert_eq!(
        native_window.destroy().unwrap_err().kind,
        sdl3_sys::ErrorKind::ParentHasDependents,
    );
    drop(native_window);
    native_view.destroy();
    assert!(token.borrow(owner, generation).is_none());
    sdl3::init::quit_subsystems(&[sdl3::init::Subsystem::Video, sdl3::init::Subsystem::Events]).unwrap();
}


#[cfg(target_os = "windows")]
fn windows_sys_layer_token_dies_before_parent_hwnd() {
    assert!(sdl3::thread::is_initial_domain());
    assert!(!std::thread::spawn(sdl3::thread::is_initial_domain).join().unwrap());
    sdl3::hint::set(sdl3::hint::VIDEO_DRIVER, "windows").unwrap();
    sdl3::init::init(&[sdl3::init::Subsystem::Video, sdl3::init::Subsystem::Events]).unwrap();
    let mut window = sdl3_sys::Window::create(
        "SDL3 HWND token lifetime test", 32, 24,
        &[sdl3_sys::WindowFlag::Hidden, sdl3_sys::WindowFlag::Metal],
    ).unwrap_or_else(|error| panic!("{}", error.message));
    let mut view = sdl3_sys::MetalView::create(&window)
        .unwrap_or_else(|error| panic!("{}", error.message));
    let token = view.layer_token(101).unwrap_or_else(|error| panic!("{}", error.message));
    let second_token = view.layer_token(102).unwrap_or_else(|error| panic!("{}", error.message));
    let (owner, generation) = (token.owner_id(), token.generation());
    let second_generation = second_token.generation();
    assert!(token.borrow(owner, generation).is_some());
    assert!(second_token.borrow(owner, second_generation).is_some());
    assert_eq!(window.destroy().unwrap_err().kind, sdl3_sys::ErrorKind::ParentHasDependents);
    drop(window);
    assert!(token.borrow(owner, generation).is_some());
    view.destroy();
    assert!(token.borrow(owner, generation).is_none());
    assert!(second_token.borrow(owner, second_generation).is_none());
    drop(view);
    sdl3::init::quit_subsystems(&[sdl3::init::Subsystem::Video, sdl3::init::Subsystem::Events]).unwrap();
}
