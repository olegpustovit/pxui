#[cfg(target_os = "macos")]
#[path = "../../../../tools/t/window_harness.rs"]
#[allow(clippy::type_complexity)]
mod harness;

#[cfg(target_os = "macos")]
#[path = "../../../../tools/t/render_edits.rs"]
mod render_edits;

#[cfg(target_os = "macos")]
use crate::Graphics;
#[cfg(target_os = "macos")]
#[path = "../../../../tools/t/link_promotion.rs"]
mod link_promotion;

#[cfg(target_os = "macos")]
fn window_direct_draw_matches_canvas_and_reuses_warm_frames() {
    use crate::{MetalSurface, MetalWarmup, Window};
    use pxui::{Fill, FrameIn, Node, Rect, Rgba, Ui, ui::ViewTransform};

    let warmup = MetalWarmup::start_device();
    let mut window = Window::open_with("PXUI direct drawable", 160, 100, true, true, false).unwrap();
    let theme = pxui::ThemeHandle::parse("tokens.panel = #284557").unwrap();
    let mut build = |ui: &mut Ui| {
        let view = ui.view_of("moved", &0, |ui| {
            let node = ui.node("fill", Node::stack().w_px(40.).h_px(30.));
            ui.canvas(&node, |paint, _| paint.fill(Rect::new(0., 0., 40., 30.), Fill::new(Rgba::rgb(81, 110, 31))));
        });
        ui.set_view(&view, &ViewTransform::DEFAULT.opacity(0.65));
        ui.label("Direct canvas", pxui::Label::BODY);
    };
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let mut canvas = Graphics::open(&mut window, &mut ui).unwrap();
    ui.set_theme(&theme).unwrap();
    ui.frame(&FrameIn::new(160., 100.), &mut build).unwrap();
    let (width, height, expected) = canvas.screenshot(&mut window, &ui).unwrap();
    let memory = canvas.renderer_memory();
    assert!(memory.atlas_texture_bytes >= 1024 * 2048);
    assert!(memory.retained_canvas_bytes >= u64::from(width) * u64::from(height) * 4);
    canvas.close().unwrap();

    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let mut direct = Graphics::open_direct(&mut window, &mut ui).unwrap();
    drop(warmup);
    ui.set_theme(&theme).unwrap();
    ui.frame(&FrameIn::new(160., 100.), &mut build).unwrap();
    let mut surface = MetalSurface { logical: (160, 100), drawable: (160, 100), scale: 1.0, generation: Some(1), in_transaction: false };
    direct.test_capture_drawables(true).unwrap();
    assert!(direct.draw_surface(surface, &ui, true, None).unwrap());
    assert_eq!(direct.test_presented_pixels().unwrap().2, expected);
    mem_sys::local_reset();
    let memory = direct.renderer_memory();
    assert_eq!(memory.retained_canvas_bytes, 0);
    assert_eq!(memory.drawable_bytes, 160 * 100 * 4 * 2);
    assert_eq!(mem_sys::local_alloc_count(), 0);
    direct.test_capture_drawables(false).unwrap();
    for _ in 0..12 {
        assert!(direct.draw_surface(surface, &ui, true, None).unwrap());
    }
    for _ in 0..12 {
        let mut counts = [0; 4];
        assert!(direct.draw_surface(surface, &ui, true, Some(&mut counts)).unwrap());
        assert_eq!(counts, [0; 4]);
    }

    direct.suspend_surface().unwrap();
    surface.generation = None;
    assert!(!direct.draw_surface(surface, &ui, true, None).unwrap());
    surface.generation = Some(2);
    direct.test_capture_drawables(true).unwrap();
    assert!(direct.draw_surface(surface, &ui, false, None).unwrap());
    assert_eq!(direct.test_presented_pixels().unwrap().2, expected);
    direct.test_capture_drawables(false).unwrap();
    surface.drawable = (320, 200);
    surface.scale = 2.0;
    surface.generation = Some(3);
    assert!(direct.draw_surface(surface, &ui, false, None).unwrap());
    let memory = direct.renderer_memory();
    assert_eq!(memory.retained_canvas_bytes, 0);
    assert_eq!(memory.drawable_bytes, 320 * 200 * 4 * 2);

    let extent = window.extent();
    assert_eq!(window.presentation(), Some(0));
    window.show_prepared(&mut |window| {
        assert_eq!(window.presentation(), Some(0));
        assert_eq!(window.extent().logical, extent.logical);
        assert_eq!(window.extent().drawable, extent.drawable);
        assert!(direct.draw(window, &ui, None).unwrap());
        Ok(())
    }).unwrap();
    pxui_sdl::test_order_front(&window.token().unwrap(), false);
    let mut events = Vec::new();
    let deadline = window.time() + 0.5;
    loop {
        assert!(window.pump(&mut events));
        if window.presentation().is_some() { break; }
        assert!(window.time() < deadline, "prepared window must become exposed");
        events.clear();
        window.wait(Some(deadline));
    }
    assert_ne!(window.presentation(), Some(0));
    assert_eq!(window.extent().logical, extent.logical);
    assert_eq!(window.extent().drawable, extent.drawable);
    assert!(direct.draw(&mut window, &ui, None).unwrap());
    direct.close().unwrap();
    window.destroy().unwrap();
}

#[cfg(target_os = "macos")]
fn window_display_link_presents_promoted_layers() {
    use crate::Window;

    let mut window = Window::open_with("PXUI display-link promotion", 160, 100, true, false, false).unwrap();
    pxui_sdl::test_order_front(&window.token().unwrap(), false);
    let (mut ui, mut graphics) = link_promotion::open(&mut window).unwrap();
    let mut events = Vec::new();
    let deadline = window.time() + 0.35;
    loop {
        assert!(window.pump(&mut events));
        if window.presentation().is_some() { break; }
        assert!(window.time() < deadline, "promotion probe window must be exposed");
        events.clear();
        window.wait(Some(deadline));
    }

    let linked = link_promotion::expects_display_link();
    {
        let _tick = linked.then(|| window.test_display_link_tick().expect("first display-link drawable"));
        link_promotion::present_first(&mut window, &mut ui, &mut graphics, linked).unwrap();
    }
    if linked {
        let _tick = window.test_display_link_tick().expect("display-link drawable for the deferred present");
        link_promotion::present_deferred(&mut window, &ui, &mut graphics).unwrap();
    }
    graphics.close().unwrap();
    window.destroy().unwrap();
}

#[cfg(target_os = "macos")]
fn partial_equals_full() {
    use crate::{Graphics, Window};
    use render_edits::{HEIGHT, STAGES, diff, edit, width};

    let mut window = Window::open_with("PXUI render oracle", i64::from(width(0)), i64::from(HEIGHT), false, true, false).unwrap();
    let mut ui = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let mut graphics = Graphics::open(&mut window, &mut ui).unwrap();
    let theme = pxui::ThemeHandle::parse("tokens.panel = #284557").unwrap();
    let mut previous = Vec::new();
    let mut saw_partial = false;
    let mut canvas_checks = 0;
    for stage in 0..STAGES {
        if stage > 0 && width(stage) != width(stage - 1) {
            window.set_resizable(true).unwrap();
            window.resize(i64::from(width(stage)), i64::from(HEIGHT)).unwrap();
        }
        edit(&mut ui, stage, window.scale() as f32, &theme);
        let damage = ui.output().damage;
        saw_partial |= ui.damage_list().full == 0 && damage.has_damage != 0
            && damage.rect.w < width(stage) as f32 && damage.rect.h < HEIGHT as f32;
        let capture = graphics.capture_frame(&mut window, &ui, false);
        assert!(capture.is_ok(), "{capture:?}: {}", ui.last_error());
        let (w, h, partial) = capture.unwrap();
        assert_eq!((w, h), (width(stage), HEIGHT));
        if ui.promoted().is_empty() {
            assert!(graphics.verify_canvas(&ui, window.scale() as f32).unwrap(), "offscreen reference at edit {stage}");
            canvas_checks += 1;
        }
        let (_, _, full) = graphics.screenshot(&mut window, &ui).unwrap();
        diff(&partial, &full, 0, stage);
        for index in 0..ui.layers().count() { ui.drawn(index); }
        assert!(partial != previous, "edit {stage} made no pixel change");
        previous = partial;
    }
    assert!(saw_partial);
    assert!(canvas_checks > 0);
    let scale = window.scale() as f32;
    ui.frame(
        &pxui::FrameIn::new(width(STAGES - 1) as f32, HEIGHT as f32).scale(scale),
        &mut |_| {},
    ).unwrap();
    assert!(!graphics.verify_canvas(&ui, scale).unwrap(), "the previous canvas must differ from the now-empty UI");
    graphics.close().unwrap();
    window.destroy().unwrap();
}


#[cfg(target_os = "macos")]
fn promotion_yields_to_a_popover_and_captures_in_app() {
    use crate::{Graphics, Window};
    use pxui::{Fill, FrameIn, Keyframes, Node, Repeat, Rgba, ThemeHandle, Ui, ui::{Curve, Keyframe}};
    use pxui::ui::Overlay;
    use pxui::geom::Point;
    let mut window = Window::open_with("PXUI promoted view", 160, 100, false, true, false).unwrap();
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    ui.set_theme(&ThemeHandle::parse("tokens.panel = #000000").unwrap()).unwrap();
    let mut graphics = Graphics::open(&mut window, &mut ui).unwrap();
    graphics.set_no_layers(&mut ui, false);
    let build = |ui: &mut Ui, time, start, popup| {
        ui.frame(&FrameIn::new(160.0, 100.0).time(time), &mut |ui| {
            if popup {
                let overlay = Overlay::DEFAULT.at(Point::new(0.0, 0.0)).w_px(40.0).h_px(40.0);
                assert!(ui.popup("overlap", &overlay, |ui| {
                    let target = ui.node("opaque", Node::column().w_px(30.0).h_px(30.0));
                    ui.canvas(&target, |paint, rect| paint.fill(rect, Fill::new(Rgba::rgb(240, 0, 0))));
                }).open);
            }
            ui.column(Node::column().w_px(2.0).h_px(11.0).at(8.0, 8.0), |ui| {
                let view = ui.view_of("bar", &0, |ui| {
                    let shape = ui.node("fill", Node::column().w_px(2.0).h_px(11.0));
                    ui.canvas(&shape, |paint, rect| {
                        paint.fill(rect, Fill::new(Rgba::rgb(255, 255, 255)).fractional());
                    });
                });
                if start {
                    let curve = Curve::Bezier { duration: 0.45, points: [0.42, 0.0, 0.58, 1.0] };
                    let keys = [
                        Keyframe::scale(0.0, 1.0, 0.4).anchor(0.0, 1.0).curve(curve),
                        Keyframe::scale(0.45, 1.0, 1.0).anchor(0.0, 1.0).curve(curve),
                    ];
                    ui.animate_keys(&view, &keys, &Keyframes::DEFAULT.repeat(Repeat::Forever).autoreverse());
                }
            });

        }).unwrap();
    };
    build(&mut ui, 0.0, true, false);
    assert_eq!(ui.promoted().len(), 1);
    assert_eq!(ui.promoted()[0].swept, [8.0, 8.0, 2.0, 11.0]);
    assert!(ui.repaint_at().is_some(), "promoted animation requests a repaint");
    assert!(graphics.draw(&mut window, &ui, None).unwrap());
    assert!(ui.step(0.2));
    assert_eq!(ui.damage_list().count, 0, "an animation pose alone leaves the canvas clean");
    assert!(graphics.draw(&mut window, &ui, None).unwrap());
    assert!(!graphics.draw(&mut window, &ui, None).unwrap(), "an already presented pose is clean");
    let (_, _, captured) = graphics.screenshot(&mut window, &ui).unwrap();
    assert_eq!(captured[(17*160+8)*4], 255, "capture encodes the indicator in-app");
    assert!(graphics.draw(&mut window, &ui, None).unwrap(), "restore normal composition after capture");
    build(&mut ui, 0.21, false, true);
    assert!(ui.promoted().is_empty(), "later popup content demotes the indicator immediately: {:?}",
        ui.layers().map(|layer| (layer.key, layer.instances)).collect::<Vec<_>>());
    assert!(ui.damage_list().count != 0);
    assert!(ui.repaint_at().is_some(), "the demoted loop resumes in-app scheduling");
    let (_, _, partial) = graphics.capture_frame(&mut window, &ui, false).unwrap();
    let (_, _, full) = graphics.screenshot(&mut window, &ui).unwrap();
    assert_eq!(partial, full, "demotion and popover compose the same pixels as a full draw");
    graphics.set_no_layers(&mut ui, true);
    build(&mut ui, 0.4, false, false);
    assert!(ui.promoted().is_empty());
    assert!(ui.repaint_at().is_some());
    graphics.close().unwrap();
    window.destroy().unwrap();
}

#[cfg(target_os = "macos")]
fn window_promoted_drawable_damage_keeps_canvas_and_clears_old_poses() {
    use crate::Window;
    use pxui::{Fill, FrameIn, Node, Rgba, ThemeHandle, Ui};

    let mut window = Window::open_with("PXUI layer damage", 160, 100, false, true, false).unwrap();
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    ui.set_theme(&ThemeHandle::parse("tokens.panel = #000000").unwrap()).unwrap();
    let mut graphics = Graphics::open(&mut window, &mut ui).unwrap();
    graphics.set_no_layers(&mut ui, false);
    graphics.test_capture_drawables(true).unwrap();
    let mut partials = 0;
    for frame in 0..12 {
        let x = 8 + (frame % 5) * 8;
        let marker = if frame % 2 == 0 { Rgba::rgb(20, 90, 170) } else { Rgba::rgb(170, 20, 90) };
        ui.frame(&FrameIn::new(160.0, 100.0).time(frame as f64 / 20.0), &mut |ui| {
            let canvas = ui.node("canvas patch", Node::column().w_px(8.0).h_px(8.0).at(100.0, 32.0));
            ui.canvas(&canvas, move |p, r| p.fill(r, Fill::new(marker)));
            ui.column(Node::column().w_px(4.0).h_px(8.0).at(x as f32, 8.0), |ui| {
                let view = ui.view_of("composited bar", &0, |ui| {
                    let ink = ui.node("ink", Node::column().w_px(4.0).h_px(8.0));
                    ui.canvas(&ink, |p, r| p.fill(r, Fill::new(Rgba::WHITE).fractional()));
                });
                ui.promote(&view).unwrap();
            });
        }).unwrap();
        assert_eq!(ui.promoted().len(), 1);
        let drawn = graphics.draw(&mut window, &ui, None);
        assert_eq!(drawn, Ok(true), "{}", ui.last_error());
        let (width, height, pixels, partial) = graphics.test_presented_pixels().unwrap();
        assert_eq!((width, height), (160, 100));
        partials += usize::from(partial);
        let pixel = |x, y| &pixels[(y * width as usize + x) * 4..][..4];
        assert_eq!(pixel(102, 34), &[marker.r, marker.g, marker.b, 255]);
        for left in [8, 16, 24, 32, 40] {
            let expected = if left == x { [255; 4] } else { [0, 0, 0, 255] };
            assert_eq!(pixel(left + 1, 9), &expected, "frame {frame}, x={left}, partial={partial}");
        }
    }
    if std::env::var_os("PXUI_FULL_DAMAGE").is_some_and(|value| value == "1") {
        assert_eq!(partials, 0, "full damage must present the whole drawable");
    } else {
        assert!(partials > 2, "drawable reuse must exercise scissored presentation");
    }
    assert!(graphics.verify_canvas(&ui, window.scale() as f32).unwrap(), "full redraw of the composited base canvas");
    graphics.test_capture_drawables(false).unwrap();
    graphics.close().unwrap();
    window.destroy().unwrap();
}

#[cfg(target_os = "macos")]
fn explicit_promotion_rejects_overlapping_fills() {
    use pxui::{Fill, FrameIn, Node, Rgba, Ui, ui::ViewTransform};
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    ui.set_promotion(true);
    for copies in [1, 2] {
        ui.frame(&FrameIn::new(32.0, 24.0).time(f64::from(copies)), &mut |ui| {
            ui.column(Node::column().w_px(8.0).h_px(8.0), |ui| {
                let view = ui.view_of("hint", &copies, |ui| {
                    let shape = ui.node("fill", Node::column().w_px(8.0).h_px(8.0));
                    ui.canvas(&shape, move |paint, rect| {
                        for _ in 0..copies {
                            paint.fill(rect, Fill::new(Rgba::rgb(255, 255, 255)).fractional());
                        }
                    });
                });
                ui.set_view(&view, &ViewTransform::DEFAULT.opacity(0.5));
                ui.promote(&view).unwrap();
            });
        }).unwrap();
        assert_eq!(ui.promoted().len(), usize::from(copies == 1));
    }
}

#[cfg(target_os = "macos")]
fn occluded_window_skips_gpu_and_redraws_on_exposure() {
    use crate::{Graphics, Window};
    use pxui::{FrameIn, Ui};

    let mut window = Window::open("PXUI occlusion", 200, 140).unwrap();
    pxui_sdl::test_order_front(&window.token().unwrap(), false);
    let mut events = Vec::new();
    let wait_for = |window: &mut Window, events: &mut Vec<input::Event>, visible: bool| {
        let deadline = window.time() + 0.45;
        while window.visible().unwrap() != visible && window.time() < deadline {
            window.wait(Some(deadline));
            assert!(window.pump(events));
            events.clear();
        }
        assert_eq!(window.visible().unwrap(), visible, "native window visibility");
    };
    wait_for(&mut window, &mut events, true);
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    ui.frame(&FrameIn::new(200.0, 140.0).scale(window.scale() as f32), &mut |_| {}).unwrap();
    let mut graphics = Graphics::open(&mut window, &mut ui).unwrap();
    assert!(graphics.draw(&mut window, &ui, None).unwrap());
    for index in 0..ui.layers().count() { ui.drawn(index); }
    assert!(!graphics.draw(&mut window, &ui, None).unwrap());

    let mut cover = Window::open("PXUI cover", 600, 440).unwrap();
    pxui_sdl::test_order_front(&cover.token().unwrap(), true);
    wait_for(&mut window, &mut events, false);
    let calls = graphics.draw_calls();
    for _ in 0..10 {
        assert!(!graphics.draw_forced(&mut window, &ui, None).unwrap());
    }
    assert_eq!(graphics.draw_calls(), calls);

    cover.destroy().unwrap();
    wait_for(&mut window, &mut events, true);
    assert!(graphics.surface_changed(&window));
    assert!(graphics.draw(&mut window, &ui, None).unwrap());
    assert!(!graphics.surface_changed(&window));
    assert!(!graphics.draw(&mut window, &ui, None).unwrap());
    graphics.close().unwrap();
    window.destroy().unwrap();
}

/// New graphics draw a Ui that still shows an image of closed ones: it shows nothing, and what is below it is there.
#[cfg(target_os = "macos")]
fn window_images_of_closed_graphics_show_nothing() {
    use crate::Window;
    use pxui::images::Want;
    use pxui::{FrameIn, Image, Node, Rect, Rgba, Ui};
    let mut window = Window::open_with("PXUI closed graphics", 64, 32, false, true, false).unwrap();
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let upload = |graphics: &mut Graphics, color: [u8; 4]| {
        let epoch = graphics.images().epoch();
        assert!(graphics.upload_image(Want::new(1, 64).unwrap(), epoch, 1, Some((4, 4, &color.repeat(16)))).unwrap());
        graphics.images().get(1, "", 64., None).unwrap()
    };
    let show = |ui: &mut Ui, images: &[(Image, Rect)]| {
        ui.frame(&FrameIn::new(64., 32.), &mut |ui: &mut Ui| {
            for (at, (image, rect)) in images.iter().enumerate() {
                let image = *image;
                let node = ui.node(at as u64, Node::stack().at(rect.x, rect.y).w_px(rect.w).h_px(rect.h));
                ui.canvas(&node, move |paint, rect| paint.image_region(rect, &image, Rect::new(0., 0., 4., 4.), [0.; 4], Rgba::rgb(255, 255, 255)).unwrap());
            }
        }).unwrap();
    };
    // The middle of the left and of the right half.
    let halves = |graphics: &mut Graphics, window: &mut Window, ui: &Ui| {
        let (width, height, pixels) = graphics.screenshot(window, ui).unwrap();
        [1, 3].map(|quarter| <[u8; 4]>::try_from(&pixels[((height / 2 * width + quarter * width / 4) * 4) as usize..][..4]).unwrap())
    };
    let (left, right, all) = (Rect::new(0., 0., 32., 32.), Rect::new(32., 0., 32., 32.), Rect::new(0., 0., 64., 32.));

    let mut graphics = Graphics::open(&mut window, &mut ui).unwrap();
    show(&mut ui, &[]);
    let [empty, _] = halves(&mut graphics, &mut window, &ui);
    let old = upload(&mut graphics, [255, 0, 0, 255]);
    show(&mut ui, &[(old, left)]);
    assert_eq!(halves(&mut graphics, &mut window, &ui), [[255, 0, 0, 255], empty]);
    graphics.close().unwrap();

    let mut graphics = Graphics::open(&mut window, &mut ui).unwrap();
    // The frame the closed graphics drew last.
    assert_eq!(halves(&mut graphics, &mut window, &ui), [empty; 2]);
    let new = upload(&mut graphics, [0, 0, 255, 255]);
    for _ in 0..3 {
        show(&mut ui, &[(new, all), (old, left)]);
        assert_eq!(halves(&mut graphics, &mut window, &ui), [[0, 0, 255, 255]; 2]);
        show(&mut ui, &[(old, left), (new, right)]);
        assert_eq!(halves(&mut graphics, &mut window, &ui), [empty, [0, 0, 255, 255]]);
    }
    graphics.close().unwrap();
    window.destroy().unwrap();
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn release_keepalive() {}

fn assert_image_cache_budget(graphics: &mut crate::Graphics, revision: u64) {
    use pxui::images::Want;
    let mip_bytes = 16 + 4;
    assert!(matches!(graphics.set_image_byte_limit(3), Err(pxui::Error::InvalidInput)));
    graphics.set_image_byte_limit(mip_bytes * 2).unwrap();
    let epoch = graphics.images().epoch();
    for id in 1..=2 {
        assert!(graphics.upload_image(Want::new(id, 32).unwrap(), epoch, revision + id as u64, Some((2, 2, &[255; 16]))).unwrap());
    }
    assert!(matches!(graphics.set_image_byte_limit(mip_bytes), Err(pxui::Error::State)));
    assert!(matches!(graphics.upload_image(Want::new(3, 32).unwrap(), epoch, revision + 3, Some((4, 4, &[255; 64]))), Err(pxui::Error::InvalidInput)));
    assert_eq!(graphics.resident_image_bytes(), 2 * mip_bytes);
    assert!(graphics.images().get(1, "", 32.0, None).is_some());
    assert!(graphics.upload_image(Want::new(3, 32).unwrap(), epoch, revision + 3, Some((2, 2, &[255; 16]))).unwrap());
    assert_eq!(graphics.resident_image_bytes(), 2 * mip_bytes);
    assert_eq!(graphics.images().quality(2), None);
    assert_eq!(graphics.images().quality(1), Some(32));
    assert_eq!(graphics.images().quality(3), Some(32));
}

#[cfg(target_os = "macos")]
fn framework_host_uploads_exact_rgba_reuses_warm_frames_and_fences_texture_release() {
    use pxui::images::Want;
    use pxui::ui::{Fit, Node, Size};
    use pxui::{FrameIn, Ui};
    use crate::{Graphics, Window};
    mem_sys::set_peer(pxui::library_counter);
    let mut window =
        Window::open_with("PXUI resource lifecycle", 320, 240, false, true, true).unwrap();
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let mut graphics = Graphics::open(&mut window, &mut ui).unwrap();
    graphics.configure_images(1.0, 64).unwrap();
    graphics.sync_images(1).unwrap();
    let epoch = graphics.images().epoch();
    let key = Want::new(1, 64).unwrap();
    let mut pixels: [u8; 8*4*4] = std::array::from_fn(|index| index as u8);
    pixels[3] = 255;
    for (width, height, bytes) in [
        (0, 1, &pixels[..]),
        (1025, 1, &pixels[..]),
        (2, 1, &pixels[..4]),
    ] {
        assert!(
            graphics
                .upload_image(key, epoch, 1, Some((width, height, bytes)))
                .is_err()
        );
        assert_eq!(graphics.resident_image_bytes(), 0);
    }
    assert!(
        graphics
            .upload_image(key, epoch, 1, Some((8, 4, &pixels)))
            .unwrap()
    );
    let texture = graphics.image_texture(1).unwrap().clone();
    for id in 2..=8 {
        let mut delivered = pixels;
        delivered[0] = id as u8;
        assert!(graphics.upload_image(Want::new(id, key.max_pixels()).unwrap(),epoch,id as u64,Some((8,4,&delivered))).unwrap());
    }
    // Read the entire batch after every upload, so aliasing the last source cannot pass.
    for id in 1..=8 {
        let mut expected = pixels;
        if id > 1 {expected[0] = id as u8;}
        let texture = graphics.image_texture(id).unwrap();
        assert_eq!(ogpu_core::backend::read_texture(texture,8*4).unwrap(),expected);
    }
    // each 8x4 image carries its 4x2, 2x1 and 1x1 mip levels
    assert_eq!(graphics.resident_image_bytes(),8*(pixels.len()+(4*2+2+1)*4));
    let draw_changed_marker = |ui: &mut Ui, frame: usize| {
        let marker = ui.node("frame-marker", Node::DEFAULT.w(Size::Px(2.0)).h(Size::Px(2.0)).at(70.0, 0.0));
        let red = if frame % 2 == 0 { 255 } else { 0 };
        ui.canvas(&marker, move |paint, r| paint.fill(r, pxui::Fill::new(pxui::Rgba::rgb(red, 0, 0))));
    };
    for frame in 0..32 {
        mem_sys::local_reset();
        assert!(
            !graphics
                .upload_image(key, epoch, 1, Some((8, 4, &pixels)))
                .unwrap()
        );
        ui.frame(
            &FrameIn::new(320.0, 240.0).time(frame as f64 / 60.0),
            &mut |ui| {
                let node = ui.node(
                    "image",
                    Node::DEFAULT.w(Size::Px(64.0)).h(Size::Px(32.0)),
                );
                let image = graphics
                    .images()
                    .get(1, "memory:rgba", 32.0, Some(&node))
                    .unwrap();
                draw_changed_marker(ui, frame);
                ui.canvas(&node, move |paint, r| {
                    paint.image(r, &image, &pxui::ImageStyle::DEFAULT.fit(Fit::Cover)).unwrap();
                });
            },
        )
        .unwrap();
        assert!(graphics.draw(&mut window, &ui, None).unwrap());
        if frame >= 8 {
            assert_eq!(
                mem_sys::local_alloc_count(),
                0,
                "framework input/build/draw with warm image wrappers"
            );
        }
    }
    assert!(graphics.sync_images(2).unwrap());
    assert!(
        !ogpu_core::backend::texture_destroyed(&texture),
        "in-flight images must survive namespace changes"
    );
    for id in 1..=8 {
        assert!(!graphics.upload_image(Want::new(id, key.max_pixels()).unwrap(),epoch,id as u64,Some((8,4,&pixels))).unwrap(),"old epochs cannot resurrect images");
        assert!(graphics.images().quality(id).is_none());
    }
    for frame in 0..3 {
        ui.frame(
            &FrameIn::new(320.0, 240.0).time(1.0 + frame as f64 / 60.0),
            &mut |ui| draw_changed_marker(ui, frame),
        )
        .unwrap();
        assert!(graphics.draw(&mut window, &ui, None).unwrap());
    }
    assert!(
        ogpu_core::backend::texture_destroyed(&texture),
        "the host releases textures only after GPU completion"
    );
    assert_image_cache_budget(&mut graphics, 8);
    graphics.close().unwrap();
    window.destroy().unwrap();
}

#[cfg(target_os = "macos")]
fn framework_host_screenshot_returns_presented_rgba_and_keeps_warm_draws_allocation_free() {
    use pxui::ui::{Node, Size};
    use pxui::{Fill, FrameIn, Rgba, Ui};
    use crate::{Graphics, Window};
    mem_sys::set_peer(pxui::library_counter);
    let mut window = Window::open_with("PXUI screenshot", 320, 240, false, true, true).unwrap();
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let mut graphics = Graphics::open(&mut window, &mut ui).unwrap();
    let scale = window.scale();
    let build = |ui: &mut Ui, time: f64, green: u8| {
        ui.frame(&FrameIn::new(320.0, 240.0).scale(scale as f32).time(time), &mut |ui| {
            let node = ui.node("swatch", Node::DEFAULT.w(Size::Px(40.0)).h(Size::Px(20.0)));
            ui.canvas(&node, move |paint, r| paint.fill(r, Fill::new(Rgba::rgb(255, green, 0))));
        }).unwrap();
    };
    build(&mut ui, 0.0, 0);
    let (width, height, pixels) = graphics.screenshot(&mut window, &ui).unwrap();
    assert_eq!((width, height), ((320.0 * scale) as u32, (240.0 * scale) as u32));
    assert_eq!(pixels.len(), width as usize * height as usize * 4);
    let at = |x: f64, y: f64| { let i = ((y * scale) as usize * width as usize + (x * scale) as usize) * 4; [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]] };
    assert_eq!(at(10.0, 10.0), [255, 0, 0, 255], "the swatch reads back as RGBA");
    let panel = ui.theme().tokens.panel;
    assert_eq!(at(200.0, 200.0), [panel.r, panel.g, panel.b, 255], "the cleared panel outside it");
    assert!(!graphics.draw(&mut window, &ui, None).unwrap(), "a clean canvas needs no present");
    assert!(graphics.acquire_wall().is_zero(), "a clean canvas never acquires a drawable");
    for frame in 0..16 {
        mem_sys::local_reset();
        build(&mut ui, 1.0 + frame as f64 / 60.0, u8::from(frame % 2 == 0) * 255);
        assert!(graphics.draw(&mut window, &ui, None).unwrap());
        if frame >= 4 {
            assert_eq!(mem_sys::local_alloc_count(), 0, "draws after a screenshot stay allocation-free");
        }
    }
    graphics.close().unwrap();
    window.destroy().unwrap();
}

/// A small change redraws only its damage over the retained canvas: the presented frame matches what a full redraw shows.
#[cfg(target_os = "macos")]
fn framework_host_damage_redraws_only_the_change_and_keeps_the_rest() {
    use pxui::ui::{Node, Size};
    use pxui::{Fill, FrameIn, Rgba, Ui};
    use crate::{Graphics, Window};
    let mut window = Window::open_with("PXUI damage", 320, 240, false, true, true).unwrap();
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let mut graphics = Graphics::open(&mut window, &mut ui).unwrap();
    let scale = window.scale();
    let build = |ui: &mut Ui, time: f64, left: Rgba, right: Option<Rgba>| {
        ui.frame(&FrameIn::new(320.0, 240.0).scale(scale as f32).time(time), &mut |ui| {
            ui.row(Node::row().w(Size::Grow).h(Size::Px(20.0)).gap(200.0), |ui| {
                let a = ui.node("left", Node::DEFAULT.w(Size::Px(40.0)).h(Size::Px(20.0)));
                ui.canvas(&a, move |paint, r| paint.fill(r, Fill::new(left)));
                let b = ui.node("right", Node::DEFAULT.w(Size::Px(40.0)).h(Size::Px(20.0)));
                if let Some(right) = right { ui.canvas(&b, move |paint, r| paint.fill(r, Fill::new(right))); }
            });
        }).unwrap();
    };
    let (red, green, blue) = (Rgba::rgb(255, 0, 0), Rgba::rgb(0, 255, 0), Rgba::rgb(0, 0, 255));
    let panel = ui.theme().tokens.panel;
    let panel = [panel.r, panel.g, panel.b, 255];
    let read = |graphics: &mut Graphics, window: &mut Window, ui: &Ui| graphics.capture_frame(window, ui, false).unwrap().2;
    let width = (320.0 * scale) as usize;
    let at = |pixels: &[u8], x: f64, y: f64| { let i = ((y * scale) as usize * width + (x * scale) as usize) * 4; [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]] };
    build(&mut ui, 0.0, red, Some(blue));
    let first = read(&mut graphics, &mut window, &ui);
    assert_eq!((at(&first, 10.0, 10.0), at(&first, 250.0, 10.0)), ([255, 0, 0, 255], [0, 0, 255, 255]));
    // only the left swatch changes: its damage is small, the right one and the panel come from the retained canvas
    build(&mut ui, 0.1, green, Some(blue));
    let damage = ui.output().damage;
    assert!(damage.has_damage != 0 && damage.rect.w <= 60.0 && damage.rect.h <= 40.0, "a swatch's change damages only it: {damage:?}");
    let second = read(&mut graphics, &mut window, &ui);
    assert_eq!(at(&second, 10.0, 10.0), [0, 255, 0, 255], "the damaged swatch is redrawn");
    assert_eq!(at(&second, 250.0, 10.0), [0, 0, 255, 255], "the undamaged swatch is kept");
    assert_eq!(at(&second, 200.0, 200.0), panel, "the panel is kept");
    // the right swatch disappears: its damage is cleared back to the panel colour
    build(&mut ui, 0.2, green, None);
    let third = read(&mut graphics, &mut window, &ui);
    assert_eq!((at(&third, 10.0, 10.0), at(&third, 250.0, 10.0)), ([0, 255, 0, 255], panel), "a removed swatch's damage is cleared");
    // and every pixel matches a full redraw of the same frame
    let mut full_ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let mut fresh = Graphics::open(&mut window, &mut full_ui).unwrap();
    build(&mut full_ui, 0.2, green, None);
    assert!(fresh.screenshot(&mut window, &full_ui).unwrap().2 == third, "a damage-limited frame differs from a full redraw");
    // Seeded translucent edits and removals on both sides exercise two scissors on one encoder.
    let full_damage = std::env::var_os("PXUI_FULL_DAMAGE").is_some_and(|value| value == "1");
    let no_cull = std::env::var_os("PXUI_NO_CULL").is_some_and(|value| value == "1");
    let mut seed = 13u32;
    for frame in 0..12 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let [r, g, b, _] = seed.to_le_bytes();
        let left = Rgba::rgba(r, g, b, 100);
        let right = (frame % 4 != 3).then_some(Rgba::rgba(b, r, g, 175));
        let time = 0.3 + frame as f64 * 0.1;
        build(&mut ui, time, left, right);
        build(&mut full_ui, time, left, right);
        assert_eq!(ui.damage_list().count, 2);
        let calls = graphics.draw_calls();
        let partial = read(&mut graphics, &mut window, &ui);
        let two_draws = !full_damage && (no_cull || right.is_some());
        assert_eq!(graphics.draw_calls() - calls, 1 + u64::from(two_draws));
        assert_eq!(partial, fresh.screenshot(&mut window, &full_ui).unwrap().2, "seed {seed}");
    }
    // Build, query damage, encode two scissors and submit with both allocation counters on.
    mem_sys::local_reset();
    build(&mut ui, 2.0, red, Some(green));
    assert_eq!(ui.damage_list().count, 2);
    let mut allocs = [0; 4];
    assert!(graphics.draw(&mut window, &ui, Some(&mut allocs)).unwrap());
    assert_eq!(allocs, [0; 4]);
    assert_eq!(mem_sys::local_alloc_count(), 0);
    fresh.close().unwrap();
    graphics.close().unwrap();
    window.destroy().unwrap();
}

#[cfg(target_os = "macos")]
fn backdrop_blur_reads_the_canvas_and_preserves_undamaged_pixels() {
    use crate::{Graphics, Window};
    use pxui::ui::{Look, Node};
    use pxui::{Fill, FrameIn, Rgba, Ui, ViewTransform};

    let mut window = Window::open_with("PXUI backdrop blur", 320, 240, false, true, false).unwrap();
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let mut graphics = Graphics::open(&mut window, &mut ui).unwrap();
    let view = std::cell::Cell::new(None);
    let build = |ui: &mut Ui, time, left| {
        ui.frame(&FrameIn::new(320.0, 240.0).time(time), &mut |ui| {
            let backdrop = ui.node("edge", Node::DEFAULT.w_px(160.0).h_px(80.0));
            ui.canvas(&backdrop, move |paint, rect| {
                paint.fill(rect, Fill::new(Rgba::WHITE));
                paint.fill(pxui::Rect::new(rect.x, rect.y, 80.0, rect.h), Fill::new(left));
            });
            let glass = ui.view_of("glass", &1, |ui| {
                ui.node("pane", Node::DEFAULT.w_px(160.0).h_px(80.0)
                    .look(Look::NONE.fill(Rgba::rgba(0, 0, 0, 1))));
            });
            view.set(Some(glass));
        }).unwrap();
    };
    build(&mut ui, 0.0, Rgba::BLACK);
    ui.set_view(&view.get().unwrap(), &ViewTransform::DEFAULT.offset(0.0, -80.0).blur(8.0));
    build(&mut ui, 0.1, Rgba::BLACK);
    let capture = graphics.capture_frame(&mut window, &ui, false);
    assert!(capture.is_ok(), "{capture:?}: {}", ui.last_error());
    let pixels = capture.unwrap().2;
    let red = |pixels: &[u8], x: usize| pixels[(40 * 320 + x) * 4];
    assert!(red(&pixels, 76) > 40 && red(&pixels, 76) < 150, "the black side receives blurred white");
    assert!(red(&pixels, 84) > 150 && red(&pixels, 84) < 230, "the white side receives blurred black");
    build(&mut ui, 0.2, Rgba::rgb(160, 0, 0));
    let updated = graphics.capture_frame(&mut window, &ui, false).unwrap().2;
    let mut fresh = Graphics::open(&mut window, &mut ui).unwrap();
    assert!(fresh.screenshot(&mut window, &ui).unwrap().2 == updated);
    assert_ne!(red(&pixels, 76), red(&updated, 76));
    drop(fresh);
    drop(graphics);
    window.destroy().unwrap();
}

#[cfg(target_os = "macos")]
fn framework_window_chrome_preserves_resize_zoom_and_rejects_dead_layers_and_invalid_minimums() {
    use crate::{Chrome, Window};
    let mut window = Window::open_with("PXUI window chrome", 800, 600, false, true, true).unwrap();
    window.set_resizable(true).unwrap();
    for minimum in [
        (f64::NAN, 480.0),
        (640.0, f64::INFINITY),
        (0.0, 480.0),
        (-1.0, 480.0),
    ] {
        assert!(Chrome::open(window.token().unwrap(), minimum).is_err());
    }
    let chrome = Chrome::open(window.token().unwrap(), (640.0, 480.0)).unwrap();
    for (width, height) in [(800, 600), (1024, 700), (640, 480)] {
        window.resize(width, height).unwrap();
        let state = chrome.snapshot().unwrap();
        assert_eq!(
            (
                state.resizable,
                state.zoom_enabled,
                state.full_size_content,
                state.full_screen_primary
            ),
            (1, 1, 1, 1)
        );
        assert!(state.top_inset > 0.0 && state.top_inset < 80.0);
        assert_eq!(
            (state.content_width, state.content_height),
            (width as f64, height as f64)
        );
    }
    window.destroy().unwrap();
    assert!(chrome.snapshot().is_err());
}

#[cfg(target_os = "macos")]
fn framework_host_constructor_refusals_release_devices_and_queues() {
    let mut window =
        crate::Window::open_with("PXUI refused host", 320, 240, false, true, true).unwrap();
    window.destroy().unwrap();
    let mut ui = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let before = ogpu_metal::impl_::live_handles();
    for _ in 0..3 {
        assert!(crate::Graphics::open(&mut window, &mut ui).is_err());
    }
    assert_eq!(
        ogpu_metal::impl_::live_handles(),
        before,
        "failed construction must release devices/queues"
    );
}

#[cfg(target_os = "macos")]
fn framework_platform_applies_focused_ime_reuses_warm_frames_and_rejects_dead_windows() {
    use pxui::{Event, FrameIn, Ui};
    mem_sys::set_peer(pxui::library_counter);
    let mut window = crate::Window::open_with("PXUI platform output", 320, 240, false, true, true).unwrap();
    let mut platform = crate::Platform::default();
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let mut build = |ui: &mut Ui| { assert!(ui.text_field("Caption", "café track 10", &pxui::TextField::DEFAULT).changed.is_none()); };
    let input = FrameIn::new(320.0, 240.0);
    ui.frame(&input, &mut build).unwrap();
    let focus = Event::key(Event::KEY_PRESSED, input::Key::Tab.code());
    ui.frame(&input.events(core::slice::from_ref(&focus)), &mut build).unwrap();
    assert!(ui.ime().is_some());
    for frame in 0..100 {
        mem_sys::local_reset();
        ui.frame(&input.time(0.2 + frame as f64 / 60.0), &mut build).unwrap();
        platform.apply(&mut window, &ui).unwrap();
        platform.apply(&mut window, &ui).unwrap();
        if frame >= 10 { assert_eq!(mem_sys::local_alloc_count(), 0, "warm platform output allocated"); }
    }
    ui.frame(&input, &mut |_| {}).unwrap();
    assert!(ui.ime().is_none());
    platform.apply(&mut window, &ui).unwrap();
    window.destroy().unwrap();
    assert!(platform.apply(&mut window, &ui).is_err());
}

/// Tab and a letter read at once, as after a slow frame: the letter is typed in the field that Tab reaches.
#[cfg(target_os = "macos")]
fn window_a_letter_read_with_the_key_before_it_reaches_the_field() {
    use pxui::{FrameIn, Ui};
    use pxui_sdl::test_util::{key_window, post_input};
    let mut window = crate::Window::open_with("PXUI late letter", 160, 60, false, true, true).unwrap();
    pxui_sdl::test_order_front(&window.token().unwrap(), false);
    let mut platform = crate::Platform::default();
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let (mut events, mut encoded, mut value) = (Vec::new(), crate::Events::default(), String::new());
    let mut frame = |window: &mut crate::Window| {
        events.clear();
        assert!(platform.pump(window, &mut events).unwrap());
        let input = FrameIn::new(160., 60.).time(window.time()).events(encoded.encode(&events));
        ui.frame(&input, &mut |ui: &mut Ui| {
            let typed = ui.text_field("Name", &value, &pxui::TextField::DEFAULT).changed.map(str::to_owned);
            if let Some(typed) = typed { value = typed; }
        }).unwrap();
        platform.apply(window, &ui).unwrap();
        value.clone()
    };
    key_window(window.id(), true);
    assert_eq!(frame(&mut window), "");
    for (code, text) in [(48, c"\t"), (0, c"a"), (11, c"b")] {
        post_input(window.id(), 2, code, text);
        post_input(window.id(), 4, code, text);
    }
    assert_eq!([frame(&mut window), frame(&mut window)], ["", "ab"]);
    key_window(window.id(), false);
    window.destroy().unwrap();
}

/// Content that PXUI does not edit, such as a web page, gets typed text through the host's own region, and only then; a secret
/// one also holds Secure Keyboard Entry.
#[cfg(target_os = "macos")]
fn window_a_text_area_of_the_host_takes_typed_text() {
    use crate::TextKind;
    use pxui::{FrameIn, Ui};
    use pxui_sdl::test_util::{app_active, key_window, post_input, secure_keyboard};
    let mut window = crate::Window::open_with("PXUI text area", 160, 60, false, true, true).unwrap();
    secure_keyboard();
    pxui_sdl::test_order_front(&window.token().unwrap(), false);
    let mut platform = crate::Platform::default();
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let (mut events, mut encoded) = (Vec::new(), crate::Events::default());
    let mut frame = |window: &mut crate::Window, platform: &mut crate::Platform| {
        events.clear();
        assert!(platform.pump(window, &mut events).unwrap());
        let typed: String = events.iter().filter_map(|event| match event {
            input::Event::TextInput(text) => Some(text.as_str().to_owned()),
            _ => None,
        }).collect();
        let input = FrameIn::new(160., 60.).time(window.time()).events(encoded.encode(&events));
        ui.frame(&input, &mut |_: &mut Ui| {}).unwrap();
        platform.apply(window, &ui).unwrap();
        typed
    };
    key_window(window.id(), true);
    // A frame applies the region to the window; a letter typed after it may take one more pump to come back.
    let mut typed_after = |window: &mut crate::Window, platform: &mut crate::Platform| {
        frame(window, platform);
        post_input(window.id(), 2, 0, c"a");
        post_input(window.id(), 4, 0, c"a");
        let first = frame(window, platform);
        first + &frame(window, platform)
    };
    assert_eq!(typed_after(&mut window, &mut platform), "");
    let area = Some(((0, 0, 160, 60), 0));
    app_active(true);
    for (kind, secret) in [(TextKind::Text, false), (TextKind::Secret, true), (TextKind::Keys, false), (TextKind::Text, false), (TextKind::Secret, true)] {
        platform.set_text_area(area, kind);
        assert_eq!(typed_after(&mut window, &mut platform), "a", "{kind:?}");
        assert_eq!(secure_keyboard().0, secret, "{kind:?}");
    }
    platform.set_text_area(None, TextKind::Text);
    assert_eq!(typed_after(&mut window, &mut platform), "");
    assert!(!secure_keyboard().0);
    app_active(false);
    key_window(window.id(), false);
    window.destroy().unwrap();
}

#[cfg(target_os = "macos")]
fn voiceover_bridge_maps_nodes_round_trips_actions_and_stays_quiet_when_unchanged() {
    use pxui::{FrameIn, Ui};
    use pxui_sdl::ax::test::{self as query, find};
    use std::cell::Cell;
    mem_sys::set_peer(pxui::library_counter);
    let mut window = crate::Window::open_with("PXUI accessibility", 320, 240, false, true, true).unwrap();
    let mut ax = crate::Accessibility::open(&mut window).unwrap();
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    ui.remove_surface(FrameIn::new(320.0, 240.0).wire.surface).unwrap();
    ui.add_surface(7).unwrap();
    let (seek, shuffle, pressed, hidden) = (Cell::new(25.0f32), Cell::new(false), Cell::new(0), Cell::new(false));
    let mut build = |ui: &mut Ui| {
        ui.label("Now playing", pxui::Label::DEFAULT);
        if ui.button("play", "Play", &pxui::Button::DEFAULT).clicked { pressed.set(pressed.get() + 1); }
        seek.set(ui.slider("seek", "Seek", seek.get(), 0.0..=100.0, &pxui::Slider::DEFAULT).value);
        if !hidden.get() { shuffle.set(shuffle.get() != ui.checkbox("shuffle", "Shuffle", shuffle.get(), &pxui::Checkbox::DEFAULT).clicked); }
    };
    let time = Cell::new(0.0);
    let step = |ui: &mut Ui, ax: &mut crate::Accessibility, build: &mut dyn FnMut(&mut Ui)| {
        ax.frame(ui, 7);
        time.set(time.get() + 1.0 / 60.0);
        ui.frame(&FrameIn::new(320.0, 240.0).surface(7).time(time.get()), build).unwrap();
    };
    // Off by default: no tree, no elements (skipped when VoiceOver really is running here).
    if !pxui_sdl::ax::Bridge::voiceover() {
        for _ in 0..3 { step(&mut ui, &mut ax, &mut build); }
        assert!(ui.a11y_nodes().is_empty());
        assert_eq!(query::top_level(ax.bridge()), 0);
    }
    ax.force(true);
    for _ in 0..4 { step(&mut ui, &mut ax, &mut build); }
    ax.frame(&mut ui, 7);

    let bridge = ax.bridge();
    let label = find(bridge, "Now playing").expect("label element");
    let play = find(bridge, "Play").expect("button element");
    assert_eq!((label.role(), label.value()), ("AXStaticText", "Now playing"));
    assert_eq!(play.role(), "AXButton");
    assert!(play.enabled != 0 && play.actionable != 0 && label.actionable == 0);
    assert!(play.frame[2] > 8.0 && play.frame[3] > 8.0, "frame {:?}", play.frame);
    assert!(label.frame[1] > play.frame[1], "screen y grows upward: the label sits above the button");
    let slider = find(bridge, "Seek").expect("slider element");
    assert_eq!(slider.role(), "AXSlider");
    assert_eq!((slider.has_number, slider.number, slider.min, slider.max), (1, 25.0, 0.0, 100.0));
    let check = find(bridge, "Shuffle").expect("checkbox element");
    assert_eq!((check.role(), check.has_number, check.number), ("AXCheckBox", 1, 0.0));
    assert!(query::top_level(bridge) > 0);

    // Press and increment queue actions that the next frame consumes as input.
    assert_eq!(query::perform(bridge, "Play", query::PRESS, 0.0), Some(true));
    assert_eq!(query::perform(bridge, "Now playing", query::PRESS, 0.0), Some(false), "labels have no press");
    step(&mut ui, &mut ax, &mut build);
    step(&mut ui, &mut ax, &mut build);
    assert_eq!(pressed.get(), 1, "a press reaches the next frame's intent exactly once");
    assert_eq!(query::perform(ax.bridge(), "Seek", query::INCREMENT, 0.0), Some(true));
    for _ in 0..2 { step(&mut ui, &mut ax, &mut build); }
    assert!(seek.get() > 25.0, "increment moved the slider to {}", seek.get());
    assert_eq!(query::perform(ax.bridge(), "Seek", query::SET_VALUE, 60.0), Some(true));
    for _ in 0..2 { step(&mut ui, &mut ax, &mut build); }
    assert_eq!(seek.get(), 60.0);

    // Settled and unchanged: no notifications, the same element objects, no Rust allocations.
    for _ in 0..4 { step(&mut ui, &mut ax, &mut build); }
    let (posted, identity) = (ax.notifications(), find(ax.bridge(), "Seek").unwrap().identity);
    assert_eq!(find(ax.bridge(), "Seek").unwrap().number, 60.0);
    for frame in 0..60 {
        mem_sys::local_reset();
        step(&mut ui, &mut ax, &mut build);
        if frame >= 5 { assert_eq!(mem_sys::local_alloc_count(), 0, "warm frame with the bridge on allocated"); }
    }
    assert_eq!(ax.notifications(), posted, "an unchanged tree posts nothing");
    // A change posts, and keeps the element.
    shuffle.set(true);
    seek.set(80.0);
    for _ in 0..3 { step(&mut ui, &mut ax, &mut build); }
    assert!(ax.notifications() > posted, "value changes post notifications");
    let seek_now = find(ax.bridge(), "Seek").unwrap();
    assert_eq!((seek_now.identity, seek_now.number), (identity, 80.0));
    assert_eq!(find(ax.bridge(), "Shuffle").unwrap().number, 1.0);
    // An element that leaves the UI leaves the tree (with a notification); a malformed tree is refused.
    let posted = ax.notifications();
    hidden.set(true);
    for _ in 0..3 { step(&mut ui, &mut ax, &mut build); }
    assert!(find(ax.bridge(), "Shuffle").is_none() && ax.notifications() > posted);
    assert!(find(ax.bridge(), "Seek").is_some());
    let mut bad = [pxui_sdl::ax::Node { id: 1, parent: 7, role: 9, name: [0, 99], description: [0, 0], value: Default::default(), rect: [0.0; 4],
        states: 0, actions: 0, selection: [0; 2], child_count: 0, first_child: u32::MAX, next_sibling: u32::MAX, last_child: u32::MAX }];
    assert!(ax.bridge_mut().sync(&bad, b"", 0).is_err(), "out-of-range parent and string");
    bad[0].parent = u32::MAX;
    assert!(ax.bridge_mut().sync(&bad, b"", 0).is_err(), "string range past the text");
    assert!(find(ax.bridge(), "Seek").is_some(), "a refused tree leaves the last good one");
    // Turning it off empties the window and the tree.
    ax.force(false);
    for _ in 0..40 { step(&mut ui, &mut ax, &mut build); }
    if !pxui_sdl::ax::Bridge::voiceover() { assert_eq!(query::top_level(ax.bridge()), 0); }
    drop(ax);
    window.destroy().unwrap();
}

#[cfg(target_os = "macos")]
fn native_app_chrome_menu_url_and_notifications() {
    let mut window = crate::Window::open_with("chrome-app", 240, 160, false, true, false).unwrap();
    let mut platform = crate::Platform::default();
    let mut events = Vec::with_capacity(16);
    pxui_sdl::test_util::clear_app_events();

    const SUB_ITEMS: [pxui::MenuItem<'static>; 1] = [pxui::MenuItem::new("Nested").id(30)];
    const APP_ITEMS: [pxui::MenuItem<'static>; 2] = [
        pxui::MenuItem::new("About Agentpack").id(10),
        pxui::MenuItem::new("Quit").shortcut("Cmd+Q").id(11),
    ];
    const GW_ITEMS: [pxui::MenuItem<'static>; 4] = [
        pxui::MenuItem::new("Reconnect").shortcut("Cmd+R").id(20),
        pxui::MenuItem::new("Start Gateway").disabled(true).id(21),
        pxui::MenuItem::new(""),
        pxui::MenuItem::new("More").submenu(&SUB_ITEMS),
    ];
    const MENUS: [pxui::MenuBarMenu<'static>; 2] = [
        pxui::MenuBarMenu::new("Agentpack", &APP_ITEMS),
        pxui::MenuBarMenu::new("Gateway", &GW_ITEMS),
    ];
    platform.set_menu_bar(&MENUS).unwrap();
    // Unchanged menu bar must allocate zero Rust heap objects.
    for _ in 0..8 {
        mem_sys::local_reset();
        platform.set_menu_bar(&MENUS).unwrap();
        assert_eq!(mem_sys::local_alloc_count(), 0, "unchanged set_menu_bar allocated");
    }

    let (enabled, checked, title, key, mods) = pxui_sdl::test_util::menu_item_state(20).unwrap();
    assert!(enabled && !checked && title == "Reconnect" && key == "r" && mods != 0);
    let (enabled21, _, title21, _, _) = pxui_sdl::test_util::menu_item_state(21).unwrap();
    assert!(!enabled21 && title21 == "Start Gateway");
    assert!(!pxui_sdl::test_util::trigger_menu_action(21), "disabled item must not trigger");
    assert!(pxui_sdl::test_util::trigger_menu_action(20));
    assert!(pxui_sdl::test_util::trigger_menu_action(30));

    // URL-scheme open via NSApplicationDelegate hook and notification tap.
    assert!(pxui_sdl::test_util::deliver_url("agentpack://sessions/mac/1"));
    assert!(pxui_sdl::test_util::deliver_notification_tap("agentpack://sessions/mac/2"));
    events.clear();
    assert!(platform.pump(&mut window, &mut events).unwrap());
    assert!(events.contains(&input::Event::MenuAction(20)));
    assert!(events.contains(&input::Event::MenuAction(30)));
    assert!(events.contains(&input::Event::OpenUrl("agentpack://sessions/mac/1".into())));
    assert!(events.contains(&input::Event::OpenUrl("agentpack://sessions/mac/2".into())));

    // Warm empty pumps allocate zero Rust heap objects with hooks installed.
    for round in 0..16 {
        events.clear();
        mem_sys::local_reset();
        assert!(platform.pump(&mut window, &mut events).unwrap());
        if round > 2 {
            assert_eq!(mem_sys::local_alloc_count(), 0, "warm pump allocated with app chrome hooks");
        }
    }

    // Invalid URLs and unbundled notifications fail cleanly without panicking or throwing ObjC exceptions.
    assert!(platform.open_url("").is_err());
    assert!(platform.open_url("not-a-url").is_err());
    assert!(platform.open_url("123bad://x").is_err());
    assert!(platform.open_url("https://a b").is_err());
    assert!(platform.post_notification("id", "", "body", None).is_err());
    assert!(platform.post_notification("id", "Title", "Body", Some("agentpack://sessions/mac/1")).is_err());
    assert!(platform.request_notification_permission().is_err());
    assert!(platform.register_remote_notifications().is_err());

    // Notification permission, binary remote token (including 0x00) and remote error events pump cleanly.
    assert!(pxui_sdl::test_util::deliver_notification_permission(true));
    assert!(pxui_sdl::test_util::deliver_remote_token(&[0x00, 0x12, 0xab, 0xff]));
    assert!(pxui_sdl::test_util::deliver_remote_error("registration failed"));
    events.clear();
    assert!(platform.pump(&mut window, &mut events).unwrap());
    assert!(events.contains(&input::Event::NotificationPermission(true)));
    assert!(events.contains(&input::Event::RemoteNotificationToken(vec![0x00, 0x12, 0xab, 0xff])));
    assert!(events.contains(&input::Event::RemoteNotificationError("registration failed".into())));

    window.destroy().unwrap();
}


#[cfg(target_os = "macos")]
fn worker_waker_wakes_idle_window_with_zero_warm_allocations() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Barrier};
    use std::time::{Duration, Instant};

    mem_sys::set_peer(pxui::library_counter);
    let mut window = crate::Window::open_with("PXUI waker test", 320, 200, false, true, true).unwrap();
    let mut ui = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let mut graphics = crate::Graphics::open(&mut window, &mut ui).unwrap();
    let mut platform = crate::Platform::default();
    let mut encoded = crate::Events::default();
    let mut events = Vec::with_capacity(input::EVENT_RESERVE);

    let waker: crate::Waker = window.waker();
    let waker_clone = waker.clone();
    let _: &(dyn Send + Sync) = &waker_clone;

    for round in 0..12 {
        events.clear();
        assert!(platform.pump(&mut window, &mut events).unwrap());
        let wire = encoded.encode(&events);
        let t = window.time() + round as f64 * 0.016;
        let frame = pxui::FrameIn::new(320., 200.).scale(window.scale() as f32).time(t).events(wire);
        ui.frame(&frame, &mut |ui| { ui.label("idle", pxui::Label::DEFAULT); }).unwrap();
        graphics.draw_forced(&mut window, &ui, None).unwrap();
        platform.apply(&mut window, &ui).unwrap();
    }

    events.clear();
    assert!(platform.pump(&mut window, &mut events).unwrap());
    let wire = encoded.encode(&events);
    let idle_now = window.time() + 1.0;
    assert!(!ui.wants_frame(wire, idle_now), "idle window without wakes should want 0 frames");

    let ready = Arc::new(AtomicBool::new(false));
    let worker_ready = ready.clone();
    let start = Arc::new(Barrier::new(2));
    let worker_start = start.clone();
    let worker = std::thread::spawn(move || {
        worker_start.wait();
        worker_ready.store(true, Ordering::Release);
        for _ in 0..32 {
            waker_clone.wake();
        }
    });

    let wait_started = Instant::now();
    let deadline = window.time() + 2.0;
    start.wait();
    loop {
        window.wait(Some(deadline));
        events.clear();
        assert!(platform.pump(&mut window, &mut events).unwrap());
        if ready.load(Ordering::Acquire) || wait_started.elapsed() >= Duration::from_secs(2) { break; }
    }
    let wake_elapsed = wait_started.elapsed();
    worker.join().unwrap();
    assert!(ready.load(Ordering::Acquire), "worker did not finish");
    assert!(wake_elapsed < Duration::from_millis(750), "worker wake took too long: {wake_elapsed:?}");

    // Warm up the "woken" label once so its text cache is populated, then assert 0 allocs on woken frames.
    for round in 0..8 {
        mem_sys::local_reset();
        waker.wake();
        events.clear();
        assert!(platform.pump(&mut window, &mut events).unwrap());
        let wire = encoded.encode(&events);
        let frame = pxui::FrameIn::new(320., 200.).scale(window.scale() as f32).time(window.time()).events(wire);
        ui.frame(&frame, &mut |ui| { ui.label("woken", pxui::Label::DEFAULT); }).unwrap();
        graphics.draw_forced(&mut window, &ui, None).unwrap();
        platform.apply(&mut window, &ui).unwrap();
        if round >= 3 {
            assert_eq!(mem_sys::local_alloc_count(), 0, "warm woken frame allocated");
        }
    }

    drop(graphics);
    window.destroy().unwrap();
    waker.wake();
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn window_canvas_span_alpha_reaches_the_frame() {
    use crate::{Graphics, Window};
    use pxui::{Fill, FrameIn, Node, Rgba, Ui};
    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        println!("RAYS_TEST_SKIP: pxui_host linux: no compositor");
        return;
    }
    let mut window = Window::open_with("PXUI ink", 96, 64, false, true, false).unwrap();
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let mut graphics = Graphics::open(&mut window, &mut ui).unwrap();
    // Two draws of the same shaped line, with and without a fade, on black.
    ui.frame(&FrameIn::new(96., 64.), &mut |ui| {
        let node = ui.node("ink", Node::DEFAULT.w_px(96.).h_px(64.));
        ui.canvas(&node, |paint, rect| {
            paint.fill(rect, Fill::new(Rgba::BLACK));
            for (x, alpha) in [(0., 255), (48., 96)] {
                let span = pxui::TextSpan::new(0, 1).color(Rgba::rgba(255, 255, 255, alpha));
                paint
                    .text_spans(pxui::Point::new(x, 0.), pxui::Label::MONO.size(28.5), 0., "H", &[span])
                    .unwrap();
            }
        });
    })
    .unwrap();
    let (width, height, rgba) = graphics.screenshot(&mut window, &ui).unwrap();
    assert_eq!((width, height), (96, 64));
    let (rows, rest) = rgba.as_chunks::<{ 96 * 4 }>();
    assert!(rest.is_empty());
    let brightest = |start| {
        rows.iter()
            .flat_map(|row| row[start..start + 48 * 4].iter().step_by(4).copied())
            .max()
            .unwrap()
    };
    assert_eq!(brightest(0), 255);
    assert_eq!(brightest(48 * 4), 96);
    graphics.close().unwrap();
    window.destroy().unwrap();
}

#[cfg(target_os = "macos")]
pub(crate) fn main() {
    harness::run(&[
        ("window_canvas_span_alpha_reaches_the_frame", window_canvas_span_alpha_reaches_the_frame),
        ("clipboard_media_is_taken_only_by_its_token", crate::platform::clipboard_media_is_taken_only_by_its_token),
        ("edit_menu_commands_reach_the_focused_field_as_keys", crate::platform::edit_menu_commands_reach_the_focused_field_as_keys),
        ("preferences_wake_frames_without_warm_allocations", crate::platform::preferences_wake_frames_without_warm_allocations),
        ("encoded_input_owns_text_and_reuses_dialog_and_numeric_storage",crate::events::tests::encoded_input_owns_text_and_reuses_dialog_and_numeric_storage),
        ("mip_chain_halves_by_alpha_weight_down_to_one_texel",crate::images::tests::mip_chain_halves_by_alpha_weight_down_to_one_texel),
        ("first_resume_batch_reuses_the_cold_event_reserve",crate::events::tests::first_resume_batch_reuses_the_cold_event_reserve),
        ("touch_payload_growth_owns_full_identities_and_reuses_warm_storage",crate::events::tests::touch_payload_growth_owns_full_identities_and_reuses_warm_storage),
        ("window_framework_platform_applies_focused_ime_reuses_warm_frames_and_rejects_dead_windows",framework_platform_applies_focused_ime_reuses_warm_frames_and_rejects_dead_windows),
        ("window_framework_host_uploads_exact_rgba_reuses_warm_frames_and_fences_texture_release",framework_host_uploads_exact_rgba_reuses_warm_frames_and_fences_texture_release),
        ("window_framework_host_screenshot_returns_presented_rgba_and_keeps_warm_draws_allocation_free",framework_host_screenshot_returns_presented_rgba_and_keeps_warm_draws_allocation_free),
        ("window_direct_draw_matches_canvas_and_reuses_warm_frames",window_direct_draw_matches_canvas_and_reuses_warm_frames),
        ("window_framework_window_chrome_preserves_resize_zoom_and_rejects_dead_layers_and_invalid_minimums",framework_window_chrome_preserves_resize_zoom_and_rejects_dead_layers_and_invalid_minimums),
        ("window_voiceover_bridge_maps_nodes_round_trips_actions_and_stays_quiet_when_unchanged",voiceover_bridge_maps_nodes_round_trips_actions_and_stays_quiet_when_unchanged),
        ("window_framework_host_constructor_refusals_release_devices_and_queues",framework_host_constructor_refusals_release_devices_and_queues),
        ("window_framework_host_damage_redraws_only_the_change_and_keeps_the_rest",framework_host_damage_redraws_only_the_change_and_keeps_the_rest),
        ("window_a_letter_read_with_the_key_before_it_reaches_the_field",window_a_letter_read_with_the_key_before_it_reaches_the_field),
        ("window_a_text_area_of_the_host_takes_typed_text",window_a_text_area_of_the_host_takes_typed_text),
        ("window_images_of_closed_graphics_show_nothing",window_images_of_closed_graphics_show_nothing),
        ("window_partial_equals_full",partial_equals_full),
        ("window_display_link_presents_promoted_layers",window_display_link_presents_promoted_layers),
        ("window_occluded_window_skips_gpu_and_redraws_on_exposure",occluded_window_skips_gpu_and_redraws_on_exposure),
        ("explicit_promotion_rejects_overlapping_fills",explicit_promotion_rejects_overlapping_fills),
        ("window_promotion_yields_to_a_popover_and_captures_in_app",promotion_yields_to_a_popover_and_captures_in_app),
        ("window_promoted_drawable_damage_keeps_canvas_and_clears_old_poses",window_promoted_drawable_damage_keeps_canvas_and_clears_old_poses),
        ("window_backdrop_blur_reads_the_canvas_and_preserves_undamaged_pixels",backdrop_blur_reads_the_canvas_and_preserves_undamaged_pixels),
        ("damage_rounds_out_pads_and_clamps_to_the_drawable",crate::graphics::damage_rounds_out_pads_and_clamps_to_the_drawable),
        ("window_native_app_chrome_menu_url_and_notifications",native_app_chrome_menu_url_and_notifications),
        ("window_worker_waker_wakes_idle_window_with_zero_warm_allocations",worker_waker_wakes_idle_window_with_zero_warm_allocations),
    ]);
}

#[cfg(target_os = "linux")]
#[path = "../../../../tools/t/window_harness.rs"]
#[allow(clippy::type_complexity)]
mod harness;

#[cfg(target_os = "linux")]
fn window_hidden_screenshot_draws_new_pixels_and_show_presents() {
    use crate::{Graphics, Window};
    use pxui::{Fill, FrameIn, Node, Rgba, Ui};
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        println!("RAYS_TEST_SKIP: pxui_host linux: no compositor");
        return;
    }
    let mut window = Window::open_with("PXUI capture", 96, 64, false, true, false).unwrap();
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let mut graphics = Graphics::open(&mut window, &mut ui).unwrap();
    assert!(graphics.can_draw());
    graphics.set_no_layers(&mut ui, false);
    for green in [20, 180] {
        ui.frame(&FrameIn::new(96., 64.), &mut |ui| {
            let sample = ui.view_of("sample", &green, |ui| {
                let node = ui.node("fill", Node::DEFAULT.w_px(24.).h_px(16.));
                ui.canvas(&node, move |paint, r| {
                    paint.fill(r, Fill::new(Rgba::rgb(245, green, 10)).fractional());
                });
            });
            if green == 180 {
                ui.promote(&sample).unwrap();
            }
        })
        .unwrap();
        assert_eq!(ui.promoted().len(), usize::from(green == 180));
        let (w, h, rgba) = graphics.screenshot(&mut window, &ui).unwrap();
        assert_eq!((w, h, rgba.len()), (96, 64, 96 * 64 * 4));
        assert_eq!(&rgba[..4], &[245, green, 10, 255]);
        let panel = ui.theme().tokens.panel;
        assert_eq!(&rgba[rgba.len() - 4..], &[panel.r, panel.g, panel.b, 255]);
        assert_eq!(graphics.renderer_memory().drawable_bytes, 0);
        assert_eq!(window.frame_stats().requests, 0);
    }
    window.show().unwrap();
    assert!(graphics.draw(&mut window, &ui, None).unwrap());
    assert_eq!(window.frame_stats().requests, 1);
    graphics.close().unwrap();
    window.destroy().unwrap();
}

#[cfg(target_os = "linux")]
fn linux_host_uploads_exact_rgba_reuses_warm_frames() {
    use crate::{Graphics, Window};
    use pxui::{FrameIn, Ui};
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        println!("RAYS_TEST_SKIP: pxui_host linux: no compositor");
        return;
    }
    mem_sys::set_peer(pxui::library_counter);
    let mut window = Window::open_with("PXUI host upload", 160, 100, false, true, true).unwrap();
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let mut graphics = Graphics::open(&mut window, &mut ui).unwrap();
    assert_image_cache_budget(&mut graphics, 0);
    for round in 0..20 {
        mem_sys::local_reset();
        ui.frame(&FrameIn::new(160., 100.), &mut |ui| { ui.label("warm", pxui::Label::DEFAULT); }).unwrap();
        assert!(graphics.draw_forced(&mut window, &ui, None).unwrap());
        let memory = graphics.renderer_memory();
        assert!(memory.atlas_texture_bytes >= 1024 * 2048);
        assert_eq!(memory.drawable_bytes, 0);
        assert_eq!(memory.retained_canvas_bytes, 160 * 100 * 4);
        if round >= 3 { assert_eq!(mem_sys::local_alloc_count(), 0, "warm hidden draw allocated"); }
    }
    drop(graphics);
    window.destroy().unwrap();
}


#[cfg(target_os = "linux")]
fn window_graphics_opened_late_draw_everything() {
    use crate::{Graphics, Window};
    use pxui::{Fill, FrameIn, Node, Rgba, Ui};
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        println!("RAYS_TEST_SKIP: pxui_host linux: no compositor");
        return;
    }
    let mut window = Window::open_with("PXUI late graphics", 160, 100, false, false, false).unwrap();
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let build = |ui: &mut Ui, size: (i64, i64), x: f32| {
        ui.frame(&FrameIn::new(size.0 as f32, size.1 as f32), &mut |ui| {
            for (at, x) in [0., x].into_iter().enumerate() {
                let node = ui.node(at as u64, Node::stack().at(x, at as f32 * 32.).w_px(16.).h_px(16.));
                ui.canvas(&node, |paint, rect| paint.fill(rect, Fill::new(Rgba::rgb(200, 90, 40))));
            }
        }).unwrap();
    };
    let mut events = Vec::with_capacity(input::EVENT_RESERVE);
    while !window.frame_ready() { assert!(window.pump(&mut events)); window.wait(Some(window.time() + 0.01)); }
    let extent = window.extent();
    build(&mut ui, extent.logical, 0.);
    let (size, scale) = ((extent.drawable.0 as u32, extent.drawable.1 as u32), window.scale() as f32);
    assert!(window.present_pixels(&mut |pixels, stride| ui.draw_pixels(pixels, stride, size, scale).unwrap()).unwrap());
    build(&mut ui, extent.logical, 32.);
    assert_eq!(ui.damage_list().full, 0, "the second frame changes a part");
    let mut graphics = Graphics::open(&mut window, &mut ui).unwrap();
    while !window.frame_ready() { assert!(window.pump(&mut events)); window.wait(Some(window.time() + 0.01)); }
    assert!(graphics.draw(&mut window, &ui, None).unwrap());
    assert!(graphics.verify_canvas(&ui, scale).unwrap(), "the first frame lacks what the painted picture showed");
    let mut again = false;
    assert!(!window.present_pixels(&mut |_, _| again = true).unwrap() && !again, "the graphics have the window now");
    graphics.close().unwrap();
    window.destroy().unwrap();
}

#[cfg(target_os = "linux")]
fn window_answer_to_input_takes_the_waiting_frames_place_once() {
    use crate::{Graphics, Window};
    use pxui::{Fill, FrameIn, Node, Rgba, Ui};
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        println!("RAYS_TEST_SKIP: pxui_host linux: no compositor");
        return;
    }
    mem_sys::set_peer(pxui::library_counter);
    let mut window = Window::open_with("PXUI answers input", 160, 100, false, false, false).unwrap();
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let mut graphics = Graphics::open(&mut window, &mut ui).unwrap();
    let mut events = Vec::with_capacity(input::EVENT_RESERVE);
    let build = |ui: &mut Ui, size: (i64, i64), x: usize| {
        ui.frame(&FrameIn::new(size.0 as f32, size.1 as f32), &mut |ui| {
            let node = ui.node("box", Node::stack().at(x as f32, 0.).w_px(16.).h_px(16.));
            ui.canvas(&node, |paint, rect| paint.fill(rect, Fill::new(Rgba::rgb(200, 90, 40))));
        }).unwrap();
    };
    for round in 0..8 {
        let until = window.time() + 2.;
        while !window.frame_ready() {
            assert!(window.time() < until, "no frame callback in round {round}");
            assert!(window.pump(&mut events));
            window.wait(Some(window.time() + 0.01));
        }
        let size = window.extent().logical;
        build(&mut ui, size, round * 4);
        assert!(graphics.draw(&mut window, &ui, None).unwrap());
        assert!(!window.frame_ready(), "the frame waits for its callback");
        build(&mut ui, size, round * 4 + 1);
        assert!(!graphics.draw(&mut window, &ui, None).unwrap(), "an ordinary frame waits");
        mem_sys::local_reset();
        assert!(graphics.draw_now(&mut window, &ui).unwrap(), "the answer does not");
        if round > 4 { assert_eq!(mem_sys::local_alloc_count(), 0, "a warm answer allocated"); }
        assert!(graphics.verify_canvas(&ui, window.scale() as f32).unwrap(), "the answer lacks what the held frame changed");
        assert!(!graphics.draw_now(&mut window, &ui).unwrap(), "nothing new to show");
        build(&mut ui, size, round * 4 + 2);
        assert!(!graphics.draw_now(&mut window, &ui).unwrap(), "a second answer waits for the refresh");
    }
    // New pixels in a picture already on the window leave the layers and their revision as they were: an answer all the same.
    let picture = graphics.add_picture(&ui).unwrap();
    let colors = [[40u8, 40, 200, 255], [40, 200, 40, 255]].map(|color| color.repeat(16 * 16));
    let show = |graphics: &mut Graphics, ui: &mut Ui, at: usize| {
        let pixels = crate::Pixels { width: 16, height: 16, fourcc: crate::dmabuf::ARGB8888, stride: 64, bytes: &colors[at] };
        graphics.show_pixels(ui, picture, &pixels, &[]).unwrap();
        graphics.wants_render(ui);
    };
    show(&mut graphics, &mut ui, 0);
    let image = graphics.picture(picture).unwrap();
    while !window.frame_ready() { assert!(window.pump(&mut events)); window.wait(Some(window.time() + 0.01)); }
    let size = window.extent().logical;
    ui.frame(&FrameIn::new(size.0 as f32, size.1 as f32), &mut |ui| {
        ui.image("art", "Art", &image, &pxui::ImageStyle::DEFAULT.w_px(16.).h_px(16.)).unwrap();
    }).unwrap();
    assert!(graphics.draw(&mut window, &ui, None).unwrap());
    let revision = ui.draw_revision();
    show(&mut graphics, &mut ui, 1);
    assert_eq!(ui.draw_revision(), revision, "only the pixels changed");
    assert!(!graphics.draw(&mut window, &ui, None).unwrap(), "an ordinary frame waits");
    assert!(graphics.draw_now(&mut window, &ui).unwrap(), "new pixels do not");
    assert!(graphics.verify_canvas(&ui, window.scale() as f32).unwrap(), "the answer lacks the new pixels");
    graphics.close().unwrap();
    window.destroy().unwrap();
}

#[cfg(target_os = "linux")]
fn window_vulkan_presents_without_warm_allocations() {
    use crate::{Graphics, Window};
    use pxui::{FrameIn, Ui};
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        println!("RAYS_TEST_SKIP: pxui_host linux: no compositor");
        return;
    }
    mem_sys::set_peer(pxui::library_counter);
    let mut window = Window::open_with("PXUI Vulkan present", 160, 100, false, false, true).unwrap();
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    Graphics::open(&mut window, &mut ui).unwrap().close().expect("closing before any draw");
    let mut graphics = Graphics::open(&mut window, &mut ui).unwrap();
    ui.frame(&FrameIn::new(160., 100.), &mut |ui| { ui.label("warm", pxui::Label::DEFAULT); }).unwrap();
    for _ in 0..3 {
        assert!(graphics.draw_forced(&mut window, &ui, None).unwrap());
    }
    mem_sys::local_reset();
    assert!(graphics.draw_forced(&mut window, &ui, None).unwrap());
    assert_eq!(mem_sys::local_alloc_count(), 0, "warm Vulkan present allocated");
    assert!(graphics.verify_canvas(&ui, window.scale() as f32).unwrap());
    graphics.close().expect("closing after every draw completed");
    window.destroy().unwrap();
}

#[cfg(target_os = "linux")]
fn linux_worker_waker_wakes_idle_window_with_zero_warm_allocations() {
    use crate::{Accessibility, Events, Graphics, Platform, Waker, Window};
    use pxui::{FrameIn, Ui};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Barrier};
    use std::time::{Duration, Instant};

    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        println!("RAYS_TEST_SKIP: pxui_host linux: no compositor");
        return;
    }
    mem_sys::set_peer(pxui::library_counter);
    let mut window = Window::open_with("PXUI linux waker", 160, 100, false, true, true).unwrap();
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let mut graphics = Graphics::open(&mut window, &mut ui).unwrap();
    let mut platform = Platform::default();
    let mut encoded = Events::default();
    let mut events = Vec::with_capacity(input::EVENT_RESERVE);
    let _a11y = Accessibility::open(&mut window).ok();

    let waker: Waker = window.waker();
    let waker_clone = waker.clone();
    let _: &(dyn Send + Sync) = &waker_clone;

    for round in 0..10 {
        events.clear();
        assert!(platform.pump(&mut window, &mut events).unwrap());
        let wire = encoded.encode(&events);
        let t = window.time() + round as f64 * 0.016;
        let frame = FrameIn::new(160., 100.).time(t).events(wire);
        ui.frame(&frame, &mut |ui| { ui.label("idle", pxui::Label::DEFAULT); }).unwrap();
        graphics.draw_forced(&mut window, &ui, None).unwrap();
        platform.apply(&mut window, &ui).unwrap();
    }

    events.clear();
    assert!(platform.pump(&mut window, &mut events).unwrap());
    let wire = encoded.encode(&events);
    assert!(!ui.wants_frame(wire, window.time() + 1.0), "idle window without wakes should want 0 frames");

    let ready = Arc::new(AtomicBool::new(false));
    let worker_ready = ready.clone();
    let start = Arc::new(Barrier::new(2));
    let worker_start = start.clone();
    let worker = std::thread::spawn(move || {
        worker_start.wait();
        worker_ready.store(true, Ordering::Release);
        for _ in 0..32 {
            waker_clone.wake();
        }
    });

    let wait_started = Instant::now();
    let deadline = window.time() + 2.0;
    start.wait();
    loop {
        window.wait(Some(deadline));
        events.clear();
        assert!(platform.pump(&mut window, &mut events).unwrap());
        if ready.load(Ordering::Acquire) || wait_started.elapsed() >= Duration::from_secs(2) { break; }
    }
    let wake_elapsed = wait_started.elapsed();
    worker.join().unwrap();
    assert!(ready.load(Ordering::Acquire), "worker did not finish");
    assert!(wake_elapsed < Duration::from_millis(750), "worker wake took too long: {wake_elapsed:?}");

    for round in 0..8 {
        mem_sys::local_reset();
        waker.wake();
        window.wait(Some(window.time() + 0.05));
        events.clear();
        assert!(platform.pump(&mut window, &mut events).unwrap());
        let wire = encoded.encode(&events);
        let frame = FrameIn::new(160., 100.).time(window.time()).events(wire);
        ui.frame(&frame, &mut |ui| { ui.label("woken", pxui::Label::DEFAULT); }).unwrap();
        graphics.draw_forced(&mut window, &ui, None).unwrap();
        platform.apply(&mut window, &ui).unwrap();
        if round >= 3 {
            assert_eq!(mem_sys::local_alloc_count(), 0, "warm woken frame allocated");
        }
    }

    drop(_a11y);
    drop(graphics);
    window.destroy().unwrap();
    waker.wake();
}

#[cfg(target_os = "linux")]
pub(crate) fn main() {
    harness::run(&[
        ("window_canvas_span_alpha_reaches_the_frame", window_canvas_span_alpha_reaches_the_frame),
        ("clipboard_media_is_taken_only_by_its_token", crate::platform::clipboard_media_is_taken_only_by_its_token),
        ("edit_menu_commands_reach_the_focused_field_as_keys", crate::platform::edit_menu_commands_reach_the_focused_field_as_keys),
        ("preferences_wake_frames_without_warm_allocations", crate::platform::preferences_wake_frames_without_warm_allocations),
        ("encoded_input_owns_text_and_reuses_dialog_and_numeric_storage", crate::events::tests::encoded_input_owns_text_and_reuses_dialog_and_numeric_storage),
        ("mip_chain_halves_by_alpha_weight_down_to_one_texel", crate::images::tests::mip_chain_halves_by_alpha_weight_down_to_one_texel),
        ("first_resume_batch_reuses_the_cold_event_reserve", crate::events::tests::first_resume_batch_reuses_the_cold_event_reserve),
        ("touch_payload_growth_owns_full_identities_and_reuses_warm_storage", crate::events::tests::touch_payload_growth_owns_full_identities_and_reuses_warm_storage),
        (
            "linux_url_scheme_validation",
            crate::platform::linux_url_scheme_validation,
        ),
        ("gpu_shared_memory_shows_opaque_and_premultiplied_pixels", crate::headless_tests::gpu_shared_memory_shows_opaque_and_premultiplied_pixels),
        ("gpu_covered_windows_cost_no_frame", crate::headless_tests::gpu_covered_windows_cost_no_frame),
        ("gpu_resized_pictures_reuse_their_texture", crate::headless_tests::gpu_resized_pictures_reuse_their_texture),
        ("gpu_processor_shows_the_same_windows", crate::headless_tests::gpu_processor_shows_the_same_windows),
        ("gpu_processor_paints_on_until_the_first_frame", crate::headless_tests::gpu_processor_paints_on_until_the_first_frame),
        ("gpu_device_opened_ahead_is_used", crate::headless_tests::gpu_device_opened_ahead_is_used),
        #[cfg(target_os = "linux")]
        ("gpu_the_second_device_does_not_wait_for_the_first", crate::headless_tests::gpu_the_second_device_does_not_wait_for_the_first),
        #[cfg(target_os = "linux")]
        ("gpu_a_failed_preparation_leaves_the_ui_its_own_device", crate::headless_tests::gpu_a_failed_preparation_leaves_the_ui_its_own_device),
        #[cfg(target_os = "linux")]
        ("gpu_a_device_opened_ahead_is_prepared_first", crate::headless_tests::gpu_a_device_opened_ahead_is_prepared_first),
        ("gpu_a_paint_only_view_keeps_a_replaced_image", crate::headless_tests::gpu_a_paint_only_view_keeps_a_replaced_image),
        ("gpu_images_of_closed_graphics_show_nothing", crate::headless_tests::gpu_images_of_closed_graphics_show_nothing),
        #[cfg(target_os = "linux")]
        ("gpu_device_opened_ahead_for_two_threads", crate::headless_tests::gpu_device_opened_ahead_for_two_threads),
        #[cfg(target_os = "linux")]
        ("gpu_images_of_closed_graphics_show_nothing_with_two_devices", crate::headless_tests::gpu_images_of_closed_graphics_show_nothing_with_two_devices),
        #[cfg(target_os = "linux")]
        ("gpu_pipelines_are_kept_in_a_file", crate::headless_tests::gpu_pipelines_are_kept_in_a_file),
        #[cfg(target_os = "linux")]
        ("gpu_damaged_pipeline_file_is_replaced", crate::headless_tests::gpu_damaged_pipeline_file_is_replaced),
        #[cfg(target_os = "linux")]
        ("gpu_pipelines_of_another_program_are_copied", crate::headless_tests::gpu_pipelines_of_another_program_are_copied),
        ("gpu_windows_hide_others_together", crate::headless_tests::gpu_windows_hide_others_together),
        ("gpu_fractional_scales_copy_every_pixel", crate::headless_tests::gpu_fractional_scales_copy_every_pixel),
        ("gpu_client_dmabufs_show_and_release_by_fence", crate::headless_tests::gpu_client_dmabufs_show_and_release_by_fence),
        ("gpu_private_capture", crate::headless_tests::gpu_private_capture),
        ("gpu_private_capture_of_scanout", crate::headless_tests::gpu_private_capture_of_scanout),
        ("gpu_scanout_buffers_take_turns", crate::headless_tests::gpu_scanout_buffers_take_turns),
        ("gpu_painted_pointer_is_in_the_screen_alone", crate::headless_tests::gpu_painted_pointer_is_in_the_screen_alone),
        ("gpu_a_refused_call_costs_a_frame_and_no_more", crate::headless_tests::refusal::gpu_a_refused_call_costs_a_frame_and_no_more),
        ("gpu_a_window_alone_is_known", crate::headless_tests::gpu_a_window_alone_is_known),
        ("gpu_scanout_draws_what_a_canvas_would", crate::headless_tests::gpu_scanout_draws_what_a_canvas_would),
        ("gpu_nv12_video_shows_in_rgb", crate::headless_tests::gpu_nv12_video_shows_in_rgb),
        ("gpu_fractional_scales_draw_whole_pixels", crate::headless_tests::gpu_fractional_scales_draw_whole_pixels),
        ("gpu_p010_video_shows_in_rgb", crate::headless_tests::gpu_p010_video_shows_in_rgb),
        ("gpu_ten_bit_dmabufs_show", crate::headless_tests::gpu_ten_bit_dmabufs_show),
        ("gpu_first_partial_frames_and_a_busy_gpu_allocate_nothing", crate::headless_tests::gpu_first_partial_frames_and_a_busy_gpu_allocate_nothing),
        ("gpu_twenty_windows_draw_without_warm_allocations", crate::headless_tests::gpu_twenty_windows_draw_without_warm_allocations),
        (
            "window_hidden_screenshot_draws_new_pixels_and_show_presents",
            window_hidden_screenshot_draws_new_pixels_and_show_presents,
        ),
        ("linux_host_uploads_exact_rgba_reuses_warm_frames", linux_host_uploads_exact_rgba_reuses_warm_frames),
        ("window_graphics_opened_late_draw_everything", window_graphics_opened_late_draw_everything),
        ("window_answer_to_input_takes_the_waiting_frames_place_once", window_answer_to_input_takes_the_waiting_frames_place_once),
        ("window_vulkan_presents_without_warm_allocations", window_vulkan_presents_without_warm_allocations),
        ("linux_worker_waker_wakes_idle_window_with_zero_warm_allocations", linux_worker_waker_wakes_idle_window_with_zero_warm_allocations),
    ]);
}
