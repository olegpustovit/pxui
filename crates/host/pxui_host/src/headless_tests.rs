//! A compositor's drawing without a screen: client buffers in, scanout buffers out.
#[path = "../../../../tools/t/gbm.rs"]
mod gbm;
#[path = "refusal_tests.rs"]
pub(crate) mod refusal;

use crate::dmabuf::{self, Dmabuf, Plane};
use crate::{BufferId, Graphics, PictureId, Pixels, TargetId};
use pxui::{Fill, FrameIn, Image, Node, Rect, Rgba, Ui};
use std::os::fd::AsFd;

const WHITE: Rgba = Rgba::rgb(255, 255, 255);

fn ui() -> Ui {
    mem_sys::set_peer(pxui::library_counter);
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    ui.set_theme(&pxui::ThemeHandle::parse("tokens.panel = #204060").unwrap()).unwrap();
    ui
}

/// One view per window, the last on top, as a compositor's Ui has them.
fn desk(ui: &mut Ui, size: (f32, f32), windows: &[(Image, Rect)]) {
    ui.frame(&FrameIn::new(size.0, size.1), &mut |ui| {
        for (at, (image, rect)) in windows.iter().enumerate() {
            let image = *image;
            let node = ui.node(at as u64, Node::stack().at(rect.x, rect.y).w_px(rect.w).h_px(rect.h));
            ui.canvas(&node, move |paint, rect| paint.image_region(rect, &image, Rect::new(0., 0., image.width as f32, image.height as f32), [0.; 4], WHITE).unwrap());
        }
    }).unwrap();
}

fn pixel(graphics: &mut Graphics, x: usize, y: usize) -> [u8; 4] {
    let (width, _, pixels) = graphics.read_canvas().unwrap();
    pixels[(y * width as usize + x) * 4..][..4].try_into().unwrap()
}

fn solid(size: u32, color: [u8; 4]) -> Vec<u8> { color.repeat((size * size) as usize) }

fn pixels(size: u32, fourcc: u32, bytes: &[u8]) -> Pixels<'_> { Pixels { width: size, height: size, fourcc, stride: size * 4, bytes } }

fn picture(graphics: &mut Graphics, ui: &mut Ui, size: u32, fourcc: u32, color: [u8; 4]) -> PictureId {
    let id = graphics.add_picture(ui).unwrap();
    assert!(graphics.show_pixels(ui, id, &pixels(size, fourcc, &solid(size, color)), &[]).unwrap().rebuild);
    id
}

pub(crate) fn gpu_shared_memory_shows_opaque_and_premultiplied_pixels() {
    let mut ui = ui();
    let mut graphics = Graphics::headless(&mut ui, (64, 64), 1.0).unwrap();
    // Memory order B G R A. XRGB has a zero alpha byte that must not matter; ARGB is half covered, premultiplied.
    let opaque = picture(&mut graphics, &mut ui, 16, dmabuf::XRGB8888, [10, 20, 200, 0]);
    let half = picture(&mut graphics, &mut ui, 16, dmabuf::ARGB8888, [0, 0, 128, 128]);
    let windows = [(graphics.picture(opaque).unwrap(), Rect::new(0., 0., 16., 16.)), (graphics.picture(half).unwrap(), Rect::new(32., 0., 16., 16.))];
    desk(&mut ui, (64., 64.), &windows);
    assert!(graphics.render(&ui).unwrap());
    assert_eq!(pixel(&mut graphics, 8, 8), [200, 20, 10, 255]);
    let blended = pixel(&mut graphics, 40, 8);
    // red 128 over #204060 at half
    for (is, want) in blended.iter().zip([144u8, 32, 48, 255]) { assert!(is.abs_diff(want) <= 2, "{blended:?}"); }
    assert_eq!(pixel(&mut graphics, 60, 60), [0x20, 0x40, 0x60, 255]);
    assert!(!graphics.render(&ui).unwrap(), "nothing changed, nothing drawn");

    // Every seventh pixel of every seventh row, read alone, is what the whole canvas has there.
    let (width, height, all) = graphics.read_canvas().unwrap();
    let thinned: Vec<u8> = all.chunks_exact(width as usize * 4).step_by(7).flat_map(|row| row.chunks_exact(4).step_by(7)).flatten().copied().collect();
    assert_eq!(graphics.read_canvas_every(7).unwrap(), (width.div_ceil(7), height.div_ceil(7), thinned));

    // Preserve the small image update across an otherwise unchanged UI rebuild.
    let red = solid(16, [0, 0, 255, 0]);
    let shown = graphics.show_pixels(&mut ui, opaque, &pixels(16, dmabuf::XRGB8888, &red), &[[4, 4, 4, 4]]).unwrap();
    assert!(shown.visible && !shown.rebuild);
    desk(&mut ui, (64., 64.), &windows);
    assert!(graphics.render(&ui).unwrap());
    assert_eq!(pixel(&mut graphics, 5, 5), [255, 0, 0, 255]);
    assert_eq!(pixel(&mut graphics, 12, 12), [200, 20, 10, 255]);
    assert!(graphics.verify_canvas(&ui, 1.0).unwrap(), "a partial repaint equals a full one");

    // The same place changes again and again, each time with a rebuild before the draw: its damage equals the last frame's.
    for color in [[0, 255, 0, 0], [0, 0, 255, 0], [255, 0, 0, 0]] {
        graphics.show_pixels(&mut ui, opaque, &pixels(16, dmabuf::XRGB8888, &solid(16, color)), &[[4, 4, 4, 4]]).unwrap();
        desk(&mut ui, (64., 64.), &windows);
        assert!(graphics.render(&ui).unwrap(), "new pixels were taken for drawn");
        assert_eq!(pixel(&mut graphics, 5, 5), [color[2], color[1], color[0], 255]);
        desk(&mut ui, (64., 64.), &windows);
        assert!(!graphics.render(&ui).unwrap(), "nothing changed, nothing drawn");
    }

    // A removed window's pixels are gone even before the Ui is built without it; an opaque one leaves black.
    graphics.remove_picture(&mut ui, opaque).unwrap();
    assert!(graphics.picture(opaque).is_none());
    assert!(graphics.render(&ui).unwrap());
    assert_eq!(pixel(&mut graphics, 8, 8), [0, 0, 0, 255]);
    let next = graphics.add_picture(&mut ui).unwrap();
    assert_ne!(next, opaque, "the Ui still paints the old slot");
}

/// Before the GPU is ready the processor shows programs' windows from ordinary memory as the GPU does later.
pub(crate) fn gpu_processor_shows_the_same_windows() {
    let mut ui = ui();
    let (size, scale) = ((160, 120), 1.25);
    let mut graphics = Graphics::headless(&mut ui, size, scale).unwrap();
    let texels = |alpha: bool| -> Vec<u8> { (0..64 * 48u32).flat_map(|i| {
        let a = if alpha { i % 64 * 4 } else { 0 };
        let most = if alpha { a } else { 255 };
        [(i % 7 * 36).min(most) as u8, (i / 64 * 5).min(most) as u8, (i % 64 * 3).min(most) as u8, a as u8]
    }).collect() };
    let (front, back) = (texels(true), texels(false));
    let own: Vec<Image> = [(&back, dmabuf::XRGB8888), (&front, dmabuf::ABGR8888)].map(|(bytes, fourcc)| {
        let id = graphics.add_picture(&ui).unwrap();
        graphics.show_pixels(&mut ui, id, &Pixels { width: 64, height: 48, fourcc, stride: 256, bytes }, &[]).unwrap();
        graphics.picture(id).unwrap()
    }).to_vec();
    // One texel a pixel, enlarged between pixels, and reduced.
    let places = [Rect::new(4., 4., 64. / scale, 48. / scale), Rect::new(30.3, 20.2, 90., 70.), Rect::new(70., 2., 40., 30.)];
    let windows = [(own[0], places[0]), (own[1], places[1]), (own[1], places[0]), (own[0], places[2])];
    desk(&mut ui, (128., 96.), &windows);
    assert!(graphics.render(&ui).unwrap());
    let (_, _, painted) = graphics.read_canvas().unwrap();
    let mut pixels = vec![0u8; 160 * 120 * 4];
    ui.draw_pixels_images(&mut pixels, 640, size, scale, &own, &[&back, &front]).unwrap();
    let (mut most, mut off) = (0, 0);
    for (a, b) in painted.chunks_exact(4).zip(pixels.chunks_exact(4)) {
        let step = (0..3).map(|n| a[n].abs_diff(b[2 - n])).max().unwrap();
        (most, off) = (most.max(step), off + usize::from(step > 2));
    }
    // The reduced one has smaller levels on the GPU, which windows' pictures do not.
    assert!(most <= 2, "{off} pixels differ by up to {most}");
    assert!(ui.draw_pixels_images(&mut pixels, 640, size, scale, &own, &[&back, &front[4..]]).is_err());
    ui.draw_pixels(&mut pixels, 640, size, scale).unwrap();
    assert_eq!(pixels[(60 * 160 + 80) * 4..][..4], [0x60, 0x40, 0x20, 255], "without its texels a picture is left out");
}

/// The processor goes on painting while the graphics of a screen open, and their first frame is whole and the same as without that.
pub(crate) fn gpu_processor_paints_on_until_the_first_frame() {
    const SIZE: (u32, u32) = (160, 120);
    let show = |ui: &mut Ui, text: &str, x: f32| {
        ui.frame(&FrameIn::new(160., 120.), &mut |ui| {
            let bar = ui.node("bar", Node::stack().at(x, 60.).w_px(40.).h_px(20.));
            ui.canvas(&bar, |paint, rect| paint.fill(rect, Fill::new(WHITE)));
            ui.label(text, pxui::Label::DEFAULT);
        }).unwrap();
    };
    let paint = |ui: &mut Ui| {
        let mut pixels = vec![0u8; 160 * 120 * 4];
        ui.draw_pixels(&mut pixels, 640, SIZE, 1.0).unwrap();
        pixels
    };
    let mut first = Vec::new();
    for early in [false, true] {
        let mut ui = ui();
        let mut before = Vec::new();
        if early { show(&mut ui, "Starting", 0.); before = paint(&mut ui); }
        let mut graphics = Graphics::scanout(&mut ui, SIZE, 1.0).unwrap();
        let Some(screen) = buffer(&graphics, SIZE, dmabuf::XRGB8888) else { return };
        if early {
            assert!(paint(&mut ui) == before, "opening the graphics changed the picture");
            show(&mut ui, "Graphics", 20.);
            assert!(paint(&mut ui) != before);
        }
        let screen = target(&mut graphics, &screen);
        if early { show(&mut ui, "Targets", 40.); paint(&mut ui); }
        show(&mut ui, "Ready", 60.);
        assert!(graphics.render_to(&ui, screen).unwrap().is_some());
        first.push(graphics.read_canvas().unwrap().2);
        assert!(graphics.verify_canvas(&ui, 1.0).unwrap());
    }
    assert!(first[0] == first[1], "the first frame differs after pictures of the processor");
}

/// A window being resized keeps its texture for many sizes, and what an earlier size left in it never shows.
pub(crate) fn gpu_resized_pictures_reuse_their_texture() {
    let mut ui = ui();
    let mut graphics = Graphics::headless(&mut ui, (96, 96), 1.0).unwrap();
    let window = picture(&mut graphics, &mut ui, 64, dmabuf::XRGB8888, [0, 0, 255, 0]);
    assert_eq!(graphics.picture(window).unwrap().width, 64, "a window that keeps its size wastes nothing");
    let mut rebuilds = 0;
    for size in [66, 80, 70, 33] {
        let green = solid(size, [0, 200, 0, 0]);
        rebuilds += u32::from(graphics.show_pixels(&mut ui, window, &pixels(size, dmabuf::XRGB8888, &green), &[]).unwrap().rebuild);
        let image = graphics.picture(window).unwrap();
        // Drawn half as large again: every edge pixel is filtered with what lies beyond the window's own texels.
        let to = size as f32 * 1.5;
        ui.frame(&FrameIn::new(96., 96.), &mut |ui| {
            let node = ui.node("window", Node::stack().at(0., 0.).w_px(to).h_px(to));
            ui.canvas(&node, move |paint, rect| paint.image_region(rect, &image, Rect::new(0., 0., size as f32, size as f32), [0.; 4], WHITE).unwrap());
        }).unwrap();
        graphics.render(&ui).unwrap();
        let edge = (to as usize - 1).min(95);
        for at in [(0, 0), (edge, 0), (0, edge), (edge, edge)] { assert_eq!(pixel(&mut graphics, at.0, at.1), [0, 200, 0, 255], "size {size} at {at:?}"); }
        // The next size meets another colour beyond its edge.
        graphics.show_pixels(&mut ui, window, &pixels(size, dmabuf::XRGB8888, &solid(size, [0, 0, 255, 0])), &[]).unwrap();
    }
    assert_eq!(rebuilds, 1);
}

/// A device opened ahead draws like any other; one that nobody takes closes with its guard.
pub(crate) fn gpu_device_opened_ahead_is_used() {
    drop(crate::VulkanWarmup::start().unwrap());
    let warmup = crate::VulkanWarmup::start().expect("the unused one is gone");
    assert!(crate::VulkanWarmup::start().is_none(), "one at a time");
    let mut ui = ui();
    let mut graphics = Graphics::headless(&mut ui, (64, 64), 1.0).unwrap();
    let another = crate::VulkanWarmup::start().expect("the graphics took the first");
    drop(warmup);
    assert!(crate::VulkanWarmup::start().is_none(), "the first one's end leaves the second alone");
    drop(another);
    drop(crate::VulkanWarmup::start().expect("the second one took its device along"));
    let window = picture(&mut graphics, &mut ui, 64, dmabuf::XRGB8888, [0, 0, 255, 0]);
    let image = graphics.picture(window).unwrap();
    desk(&mut ui, (64., 64.), &[(image, Rect::new(0., 0., 64., 64.))]);
    assert!(graphics.render(&ui).unwrap());
    assert_eq!(pixel(&mut graphics, 32, 32), [255, 0, 0, 255]);
}

/// What is to be made ahead is made on the opening thread, before the device is there for anybody else, which then works.
#[cfg(target_os = "linux")]
pub(crate) fn gpu_a_device_opened_ahead_is_prepared_first() {
    use ogpu_core::{backend as be, types::{TextureDescriptor, TextureFormat, TextureUsage}};
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
    static PREPARED: AtomicU32 = AtomicU32::new(0);
    fn prepare(native: be::NativeDevice) {
        assert_eq!(std::thread::current().name(), Some("vulkan-open"));
        let device = be::create_device(ogpu_vulkan::adopt(native).unwrap()).unwrap();
        let queue = be::create_queue(&device).unwrap();
        let texture = be::create_texture(&device, TextureDescriptor { label: None, width: 4, height: 4, depth: 1, mip_levels: 1, sample_count: 1,
            format: TextureFormat::Rgba8Unorm, usage: vec![TextureUsage::TextureBinding] }).unwrap();
        be::destroy_texture(&texture).unwrap();
        be::destroy_queue(&queue).unwrap();
        be::destroy_device(&device).unwrap();
        PREPARED.fetch_add(1, SeqCst);
    }
    for (round, two) in [(1, false), (2, true)] {
        let warmup = ogpu_vulkan::backend::Warmup::start_prepared(None, two, prepare).unwrap();
        let (send, ready) = std::sync::mpsc::channel();
        warmup.when_ready(Box::new(move || send.send(PREPARED.load(SeqCst)).unwrap()));
        assert_eq!(ready.recv().unwrap(), round);
        let device = be::create_device(ogpu_vulkan::backend::create_for_ui()).unwrap();
        be::destroy_queue(&be::create_queue(&device).unwrap()).unwrap();
        be::destroy_device(&device).unwrap();
        assert!(two || warmup.take_second().is_none());
    }
    drop(ogpu_vulkan::backend::Warmup::start_prepared(None, true, prepare).unwrap());
    assert_eq!(PREPARED.load(SeqCst), 3, "dropping it waits for what still runs");
    drop(crate::VulkanWarmup::start().expect("the dropped one is gone"));
}

/// The second device is there while the first is still being prepared, and works meanwhile.
#[cfg(target_os = "linux")]
pub(crate) fn gpu_the_second_device_does_not_wait_for_the_first() {
    static HELD: std::sync::Barrier = std::sync::Barrier::new(2);
    fn prepare(_: ogpu_core::backend::NativeDevice) { HELD.wait(); }
    let warmup = ogpu_vulkan::backend::Warmup::start_prepared(None, true, prepare).unwrap();
    let (send, opened) = std::sync::mpsc::channel();
    let ready = send.clone();
    warmup.when_opened(Box::new(move || send.send("opened").unwrap()));
    warmup.when_ready(Box::new(move || ready.send("ready").unwrap()));
    assert_eq!(opened.recv().unwrap(), "opened");
    assert!(warmup.opened() && !warmup.ready());
    let second = warmup.take_second();
    if let Some(second) = &second {
        let mut buffer = second.buffer(4, ogpu_vulkan::vulkan::BufferKind::DeviceLocal).unwrap();
        buffer.write(0, &[7; 4]).unwrap();
        let mut read = [0; 4];
        buffer.read(0, &mut read).unwrap();
        assert_eq!(read, [7; 4]);
    }
    assert!(!warmup.ready());
    HELD.wait();
    assert_eq!(opened.recv().unwrap(), "ready");
    images_of_closed_graphics_show_nothing();
    drop(second);
}

/// When preparing panics, nobody waits forever and the UI opens a device of its own.
#[cfg(target_os = "linux")]
pub(crate) fn gpu_a_failed_preparation_leaves_the_ui_its_own_device() {
    fn prepare(native: ogpu_core::backend::NativeDevice) { assert!(native.device.is_null(), "fails on purpose"); }
    let warmup = ogpu_vulkan::backend::Warmup::start_prepared(None, false, prepare).unwrap();
    let (send, ready) = std::sync::mpsc::channel();
    warmup.when_ready(Box::new(move || send.send(()).unwrap()));
    ready.recv().unwrap();
    images_of_closed_graphics_show_nothing();
}

/// Another thread copies on the second device while the UI draws on the first.
#[cfg(target_os = "linux")]
pub(crate) fn gpu_device_opened_ahead_for_two_threads() {
    let warmup = crate::VulkanWarmup::start_for_two(None).unwrap();
    let (send, opened) = std::sync::mpsc::channel();
    warmup.when_ready(Box::new(move || send.send(()).unwrap()));
    opened.recv().unwrap();
    let second = warmup.take_second().unwrap();
    assert!(warmup.take_second().is_none());
    let mut ui = ui();
    let mut graphics = Graphics::headless(&mut ui, (64, 64), 1.0).unwrap();
    let thread = std::thread::spawn(move || {
        for round in 0..100u8 {
            let mut buffer = second.buffer(4096, ogpu_vulkan::vulkan::BufferKind::DeviceLocal).unwrap();
            buffer.write(0, &[round; 4096]).unwrap();
            let mut read = [0; 4096];
            buffer.read(0, &mut read).unwrap();
            assert_eq!(read, [round; 4096]);
        }
    });
    let window = picture(&mut graphics, &mut ui, 64, dmabuf::XRGB8888, [0, 0, 255, 0]);
    let image = graphics.picture(window).unwrap();
    for size in 32..96 {
        desk(&mut ui, (64., 64.), &[(image.clone(), Rect::new(0., 0., size as f32, size as f32))]);
        graphics.render(&ui).unwrap();
    }
    assert_eq!(pixel(&mut graphics, 16, 16), [255, 0, 0, 255]);
    thread.join().unwrap();
    drop(graphics);
    drop(warmup);
    // Nobody takes this one's second device.
    drop(crate::VulkanWarmup::start_for_two(None).expect("the first pair is gone"));

    // This one's outlives the UI and the warm-up, and closes the driver's device itself.
    let warmup = crate::VulkanWarmup::start_for_two(None).unwrap();
    let (send, opened) = std::sync::mpsc::channel();
    warmup.when_ready(Box::new(move || send.send(()).unwrap()));
    opened.recv().unwrap();
    let second = warmup.take_second().unwrap();
    let pair = second.pair().unwrap();
    let mut ui = self::ui(); // the last one still shows a picture that is gone
    let mut graphics = Graphics::headless(&mut ui, (64, 64), 1.0).unwrap();
    desk(&mut ui, (64., 64.), &[]);
    graphics.render(&ui).unwrap();
    drop(graphics);
    drop(warmup);
    assert!(!pair.closed());
    std::thread::spawn(move || {
        let mut buffer = second.buffer(4096, ogpu_vulkan::vulkan::BufferKind::DeviceLocal).unwrap();
        buffer.write(0, &[7; 4096]).unwrap();
        let mut read = [0; 4096];
        buffer.read(0, &mut read).unwrap();
        assert_eq!(read, [7; 4096]);
    }).join().unwrap();
    assert!(pair.closed());
}

/// New graphics draw a Ui that still shows the images of closed ones: those show nothing, and what is below them is there.
fn images_of_closed_graphics_show_nothing() {
    let (left, right, all) = (Rect::new(0., 0., 32., 64.), Rect::new(32., 0., 32., 64.), Rect::new(0., 0., 64., 64.));
    let mut ui = ui();
    let mut graphics = Graphics::headless(&mut ui, (64, 64), 1.0).unwrap();
    desk(&mut ui, (64., 64.), &[]);
    graphics.render(&ui).unwrap();
    let empty = pixel(&mut graphics, 16, 32);
    let window = picture(&mut graphics, &mut ui, 64, dmabuf::XRGB8888, [0, 0, 255, 0]);
    let old = [(graphics.picture(window).unwrap(), left), (graphics.image_rgba8(64, 64, &solid(64, [0, 255, 0, 255])).unwrap(), right)];
    desk(&mut ui, (64., 64.), &old);
    graphics.render(&ui).unwrap();
    assert_eq!([16, 48].map(|x| pixel(&mut graphics, x, 32)), [[255, 0, 0, 255], [0, 255, 0, 255]]);
    drop(graphics);

    // The frame the closed graphics drew last.
    let mut graphics = Graphics::headless(&mut ui, (64, 64), 1.0).unwrap();
    graphics.render(&ui).unwrap();
    assert_eq!([16, 48].map(|x| pixel(&mut graphics, x, 32)), [empty; 2]);
    // New frames with the old images over and under new ones, which get the places the old ones had.
    let window = picture(&mut graphics, &mut ui, 64, dmabuf::XRGB8888, [255, 0, 0, 0]);
    let (blue, white) = (graphics.picture(window).unwrap(), graphics.image_rgba8(64, 64, &solid(64, [255; 4])).unwrap());
    for _ in 0..3 {
        desk(&mut ui, (64., 64.), &[(blue, all), old[0], old[1]]);
        graphics.render(&ui).unwrap();
        assert_eq!([16, 48].map(|x| pixel(&mut graphics, x, 32)), [[0, 0, 255, 255]; 2]);
        // An opaque one over everything hides nothing either.
        desk(&mut ui, (64., 64.), &[(white, all), (old[0].0, all)]);
        graphics.render(&ui).unwrap();
        assert_eq!([16, 48].map(|x| pixel(&mut graphics, x, 32)), [[255; 4]; 2]);
        desk(&mut ui, (64., 64.), &[(blue, all), (old[0].0, all)]);
        graphics.render(&ui).unwrap();
        assert_eq!([16, 48].map(|x| pixel(&mut graphics, x, 32)), [[0, 0, 255, 255]; 2]);
        desk(&mut ui, (64., 64.), &[old[0], (white, right), (old[1].0, left)]);
        graphics.render(&ui).unwrap();
        assert_eq!([16, 48].map(|x| pixel(&mut graphics, x, 32)), [empty, [255; 4]]);
    }
}

/// A better cover replaces the one a page shows, first in the frame that turns the page paint-only: the page keeps its old pixels
/// until it is gone, and only then does the old texture go.
pub(crate) fn gpu_a_paint_only_view_keeps_a_replaced_image() {
    use pxui::images::Want;
    let mut ui = ui();
    let mut graphics = Graphics::headless(&mut ui, (64, 64), 1.0).unwrap();
    let epoch = graphics.images().epoch();
    let red = solid(16, [255, 0, 0, 255]);
    assert!(graphics.upload_image(Want::new(1, 16).unwrap(), epoch, 1, Some((16, 16, &red))).unwrap());
    let old = graphics.images().get(1, "cover", 16., None).unwrap();
    let page = std::cell::Cell::new(None);
    ui.frame(&FrameIn::new(64., 64.), &mut |ui| {
        page.set(Some(ui.view_of("page", &0, |ui| {
            // the image belongs to a view inside the page
            ui.view_of("cover", &0, |ui| {
                let node = ui.node("image", Node::stack().w_px(64.).h_px(64.));
                ui.canvas(&node, move |paint, rect| paint.image(rect, &old, &pxui::ImageStyle::DEFAULT).unwrap());
            });
        })));
    }).unwrap();
    assert!(graphics.render(&ui).unwrap());
    assert_eq!(pixel(&mut graphics, 32, 32), [255, 0, 0, 255]);
    for frame in 0..6u32 {
        graphics.sync_images(0).unwrap();
        // two sizes better, each with a sync before the build as a host may have
        if frame < 2 {
            let side = 32 << frame;
            assert!(graphics.upload_image(Want::new(1, side).unwrap(), epoch, u64::from(frame) + 2, Some((side, side, &solid(side, [0, 0, 255, 255])))).unwrap());
            graphics.sync_images(0).unwrap();
        }
        ui.frame(&FrameIn::new(64., 64.).time(f64::from(frame + 1) / 60.), &mut |ui| {
            let view = ui.paint_only_view(&page.get().unwrap()).unwrap();
            ui.set_view(&view, &pxui::ViewTransform::DEFAULT.offset(frame as f32 + 1., 0.));
        }).unwrap();
        assert!(graphics.render(&ui).unwrap());
        assert_eq!(pixel(&mut graphics, 32, 32), [255, 0, 0, 255], "frame {frame}");
        assert!(graphics.retired_images() > 0, "the page's texture is kept");
    }
    for frame in 0..3 {
        graphics.sync_images(0).unwrap();
        ui.frame(&FrameIn::new(64., 64.).time(1. + f64::from(frame) / 60.), &mut |ui| {
            let node = ui.node("next", Node::stack().at(frame as f32, 0.).w_px(8.).h_px(8.));
            ui.canvas(&node, |paint, rect| paint.fill(rect, Fill::new(WHITE)));
        }).unwrap();
        graphics.render(&ui).unwrap();
        pixel(&mut graphics, 0, 0);
    }
    graphics.sync_images(0).unwrap();
    assert_eq!(graphics.retired_images(), 0, "and goes with the page");
}

pub(crate) fn gpu_images_of_closed_graphics_show_nothing() { images_of_closed_graphics_show_nothing(); }

/// The same when the second device of a pair keeps the driver's device open.
#[cfg(target_os = "linux")]
pub(crate) fn gpu_images_of_closed_graphics_show_nothing_with_two_devices() {
    let warmup = crate::VulkanWarmup::start_for_two(None).unwrap();
    let (send, opened) = std::sync::mpsc::channel();
    warmup.when_ready(Box::new(move || send.send(()).unwrap()));
    opened.recv().unwrap();
    let second = warmup.take_second().unwrap();
    images_of_closed_graphics_show_nothing();
    let buffer = second.buffer(4, ogpu_vulkan::vulkan::BufferKind::DeviceLocal).unwrap();
    buffer.read(0, &mut [0; 4]).unwrap();
    drop(buffer);
    drop(second);
    drop(warmup);
}

/// Draws once on a device that keeps its pipelines in `file`; the file's bytes afterwards.
#[cfg(target_os = "linux")]
fn draw_with_pipelines(file: &std::path::Path) -> Vec<u8> { draw_with_pipelines_of(file, None, false, |_| ()) }
#[cfg(target_os = "linux")]
fn draw_with_pipelines_of(file: &std::path::Path, other: Option<&std::path::Path>, more: bool, change: fn(&mut crate::KeptShaders)) -> Vec<u8> {
    let name = |path: &std::path::Path| std::ffi::CString::new(path.to_str().unwrap()).unwrap();
    let mut kept = crate::kept_shaders(name(file), other.map(name));
    change(&mut kept);
    let _warmup = crate::VulkanWarmup::start_with_cache(Some(kept)).unwrap();
    let mut ui = ui();
    let mut graphics = Graphics::headless(&mut ui, (64, 64), 1.0).unwrap();
    let window = picture(&mut graphics, &mut ui, 64, dmabuf::XRGB8888, [0, 0, 255, 0]);
    let image = graphics.picture(window).unwrap();
    desk(&mut ui, (64., 64.), &[(image, Rect::new(0., 0., 64., 64.))]);
    assert!(graphics.render(&ui).unwrap());
    assert_eq!(pixel(&mut graphics, 32, 32), [255, 0, 0, 255]);
    if more {
        let Some(copy) = buffer(&graphics, (32, 32), dmabuf::XRGB8888) else { return Vec::new() };
        let plane = Plane { fd: copy.fd.as_fd(), offset: copy.offset, stride: copy.stride };
        let copy = graphics.add_capture(&Dmabuf { width: copy.width, height: copy.height, fourcc: copy.fourcc, modifier: copy.modifier, planes: &[plane] }).unwrap();
        graphics.capture_to(copy, Some(&[crate::CaptureLayer { picture: window, dest: [0., 0., 32., 32.], source: [0., 0., 64., 64.] }])).unwrap();
    }
    graphics.trim().unwrap();
    std::fs::read(file).unwrap()
}

/// Pipelines go to the file once drawing pauses. The next device reads them and has none to add.
#[cfg(target_os = "linux")]
pub(crate) fn gpu_pipelines_are_kept_in_a_file() {
    let file = std::env::temp_dir().join(format!("pxui-pipelines-{}", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let first = draw_with_pipelines(&file);
    assert!(first.len() > 1000, "{} bytes", first.len());
    let written = || std::fs::metadata(&file).unwrap().modified().unwrap();
    let before = written();
    assert!(draw_with_pipelines(&file) == first && written() == before, "nothing to add, so nothing is written");
    std::fs::remove_file(&file).unwrap();
}

/// A damaged file of pipelines counts as none: the device compiles its own and writes them.
#[cfg(target_os = "linux")]
pub(crate) fn gpu_damaged_pipeline_file_is_replaced() {
    let file = std::env::temp_dir().join(format!("pxui-pipelines-damaged-{}", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let first = draw_with_pipelines(&file);
    for damaged in [&first[..first.len() / 2], &[&first[..first.len() - 1], &[first[first.len() - 1] ^ 1]].concat()] {
        std::fs::write(&file, damaged).unwrap();
        assert_eq!(draw_with_pipelines(&file).len(), first.len());
    }
    std::fs::remove_file(&file).unwrap();
}

/// The first start of a program takes over what another one with the same shaders has compiled, and leaves that file alone.
#[cfg(target_os = "linux")]
pub(crate) fn gpu_pipelines_of_another_program_are_copied() {
    let folder = std::env::temp_dir().join(format!("pxui-pipelines-other-{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    let [desktop, own, foreign] = ["desktop", "own", "foreign"].map(|name| folder.join(name));
    let plain = draw_with_pipelines(&own).len();
    // With a pipeline that this program does not use, so the length tells whose pipelines a file has.
    let theirs = draw_with_pipelines_of(&desktop, None, true, |_| ());
    if theirs.is_empty() { return std::fs::remove_dir_all(&folder).unwrap(); }
    assert!(theirs.len() > plain);
    let written = |path: &std::path::Path| std::fs::metadata(path).unwrap().modified().unwrap();
    let before = written(&desktop);
    assert_eq!(draw_with_pipelines_of(&own, Some(&desktop), false, |_| ()).len(), plain, "its own file comes first");
    std::fs::remove_file(&own).unwrap();
    assert_eq!(draw_with_pipelines_of(&own, Some(&desktop), false, |_| ()).len(), theirs.len());
    assert!(std::fs::read(&desktop).unwrap() == theirs && written(&desktop) == before, "only read");
    // Other shaders, only one build's shaders, a damaged file, or none: the program compiles its own.
    let mut damaged = theirs.clone();
    *damaged.last_mut().unwrap() ^= 1;
    std::fs::write(&foreign, &damaged).unwrap();
    for (other, change) in [(&desktop, (|kept| kept.shaders ^= 1) as fn(&mut crate::KeptShaders)), (&desktop, |kept| kept.shaders = 0), (&foreign, |_| ()), (&folder, |_| ())] {
        std::fs::remove_file(&own).unwrap();
        assert_eq!(draw_with_pipelines_of(&own, Some(other), false, change).len(), plain);
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

pub(crate) fn gpu_covered_windows_cost_no_frame() {
    let mut ui = ui();
    let mut graphics = Graphics::headless(&mut ui, (64, 64), 1.0).unwrap();
    let below = picture(&mut graphics, &mut ui, 32, dmabuf::XRGB8888, [0, 0, 255, 0]);
    let above = picture(&mut graphics, &mut ui, 48, dmabuf::XRGB8888, [0, 255, 0, 0]);
    let windows = [(graphics.picture(below).unwrap(), Rect::new(8., 8., 32., 32.)), (graphics.picture(above).unwrap(), Rect::new(0., 0., 48., 48.))];
    desk(&mut ui, (64., 64.), &windows);
    assert!(graphics.render(&ui).unwrap());
    let blue = solid(32, [255, 0, 0, 0]);
    let shown = graphics.show_pixels(&mut ui, below, &pixels(32, dmabuf::XRGB8888, &blue), &[]).unwrap();
    assert!(!shown.visible && !shown.rebuild);
    assert!(!graphics.render(&ui).unwrap(), "a covered window needs no frame");
    assert_eq!(pixel(&mut graphics, 16, 16), [0, 255, 0, 255]);
    // Uncovered, it shows what it was given meanwhile.
    desk(&mut ui, (64., 64.), &windows[..1]);
    assert!(graphics.render(&ui).unwrap());
    assert_eq!(pixel(&mut graphics, 16, 16), [0, 0, 255, 255]);
    assert!(graphics.verify_canvas(&ui, 1.0).unwrap());
}

/// A window that is all the screen shows can go to the screen itself, and only then.
pub(crate) fn gpu_a_window_alone_is_known() {
    let mut ui = ui();
    let mut graphics = Graphics::headless(&mut ui, (128, 128), 2.0).unwrap();
    let full = picture(&mut graphics, &mut ui, 128, dmabuf::XRGB8888, [0, 0, 255, 0]);
    let clear = picture(&mut graphics, &mut ui, 128, dmabuf::ARGB8888, [0, 0, 128, 128]);
    let small = picture(&mut graphics, &mut ui, 64, dmabuf::XRGB8888, [0, 255, 0, 0]);
    let [full, clear, small] = [full, clear, small].map(|id| graphics.picture(id).unwrap());
    let screen = Rect::new(0., 0., 64., 64.);
    assert!(!ui.image_alone(&full).unwrap(), "nothing drawn yet");
    let cases: [(&[(Image, Rect)], bool); 7] = [
        (&[(full, screen)], true),
        (&[(small, screen), (full, screen)], true),
        (&[(full, screen), (small, Rect::new(200., 0., 32., 32.))], true),
        (&[(full, screen), (small, Rect::new(8., 8., 4., 4.))], false),
        (&[(full, Rect::new(0., 1., 64., 64.))], false),
        (&[(clear, screen)], false),
        (&[(small, screen)], false),
    ];
    mem_sys::local_reset();
    for (at, (windows, alone)) in cases.iter().enumerate() {
        ui.frame(&FrameIn::new(64., 64.).scale(2.), &mut |ui| for (key, &(image, rect)) in windows.iter().enumerate() {
            let node = ui.node(key as u64, Node::stack().at(rect.x, rect.y).w_px(rect.w).h_px(rect.h));
            ui.canvas(&node, move |paint, rect| paint.image_region(rect, &image, Rect::new(0., 0., image.width as f32, image.height as f32), [0.; 4], WHITE).unwrap());
        }).unwrap();
        let image = if at == 5 { clear } else if at == 6 { small } else { full };
        let before = mem_sys::local_alloc_count();
        assert_eq!(ui.image_alone(&image), Ok(*alone), "case {at}");
        assert_eq!(mem_sys::local_alloc_count(), before);
        if at < 5 { assert_eq!(ui.image_alone(&small), Ok(false), "case {at}"); }
    }
}

/// Two windows side by side and the title bar over them hide a third together; a gap of a pixel shows it again.
pub(crate) fn gpu_windows_hide_others_together() {
    let mut ui = ui();
    let mut graphics = Graphics::headless(&mut ui, (128, 128), 1.0).unwrap();
    let below = picture(&mut graphics, &mut ui, 96, dmabuf::XRGB8888, [0, 0, 255, 0]);
    let [left, right] = [[0, 255, 0, 0], [0, 128, 0, 0]].map(|color| picture(&mut graphics, &mut ui, 64, dmabuf::XRGB8888, color));
    let build = |ui: &mut Ui, graphics: &Graphics, gap: f32| {
        let windows = [(below, 8., 40., 48.), (left, 0., 40., 64.), (right, 64. + gap, 40., 64.)].map(|(id, x, y, size)| (graphics.picture(id).unwrap(), Rect::new(x, y, size, size)));
        ui.frame(&FrameIn::new(128., 128.), &mut |ui| {
            for (at, (image, rect)) in windows.iter().enumerate() {
                let (image, rect) = (*image, if at == 0 { Rect::new(16., 20., 96., 80.) } else { *rect });
                let node = ui.node(at as u64, Node::stack().at(rect.x, rect.y).w_px(rect.w).h_px(rect.h));
                ui.canvas(&node, move |paint, rect| paint.image_region(rect, &image, Rect::new(0., 0., rect.w.min(96.), rect.h.min(96.)), [0.; 4], WHITE).unwrap());
            }
            let title = ui.node("title", Node::stack().at(0., 16.).w_px(128.).h_px(24.));
            ui.canvas(&title, |paint, rect| paint.fill(rect, Fill::new(Rgba::rgb(9, 9, 9))));
        }).unwrap();
    };
    build(&mut ui, &graphics, 0.);
    graphics.render(&ui).unwrap();
    let blue = solid(96, [255, 0, 0, 0]);
    let before = mem_sys::local_alloc_count();
    let shown = graphics.show_pixels(&mut ui, below, &pixels(96, dmabuf::XRGB8888, &blue), &[]).unwrap();
    assert!(!shown.visible && !shown.rebuild);
    assert!(!graphics.render(&ui).unwrap(), "a window hidden by several needs no frame");
    assert_eq!(mem_sys::local_alloc_count(), before);
    build(&mut ui, &graphics, 1.);
    graphics.render(&ui).unwrap();
    assert_eq!(pixel(&mut graphics, 64, 60), [0, 0, 255, 255], "the gap shows what it was given meanwhile");
    assert!(graphics.show_pixels(&mut ui, below, &pixels(96, dmabuf::XRGB8888, &solid(96, [255; 4])), &[]).unwrap().visible);
    assert!(graphics.render(&ui).unwrap());
    assert_eq!(pixel(&mut graphics, 64, 60), [255; 4]);
    assert!(graphics.verify_canvas(&ui, 1.0).unwrap());
}

/// Programs draw `points * scale` pixels, rounded. Wherever the window stands, each lands on one pixel of the screen.
pub(crate) fn gpu_fractional_scales_copy_every_pixel() {
    let mut ui = ui();
    let mut graphics = Graphics::headless(&mut ui, (105, 105), 1.0).unwrap();
    // Firefox rounds down, foot and Qt to the nearest.
    for (scale, down) in [(1.0f32, false), (1.25, false), (1.5, false), (1.5, true), (1.75, false), (1.75, true), (2.0, false)] {
        graphics.resize((105, 105), scale).unwrap();
        let size = |points: f32| (points * scale + 0.5).floor() as u32;
        let (points, n) = (33., if down { (33. * scale) as u32 } else { size(33.) });
        let noise = |seed: u32| -> Vec<u8> { (0..n * n).flat_map(|i| (i * 7919 + seed).wrapping_mul(2654435761).to_le_bytes()).collect() };
        let below = picture(&mut graphics, &mut ui, n, dmabuf::XRGB8888, [255; 4]);
        let above = picture(&mut graphics, &mut ui, n, dmabuf::XRGB8888, [255; 4]);
        let mut first = noise(1);
        for (at, seed) in [(5., 11.), (6., 7.), (7., 7.)].into_iter().zip(2..) {
            let windows = [(graphics.picture(below).unwrap(), Rect::new(at.0, at.1, points, points)), (graphics.picture(above).unwrap(), Rect::new(at.0, at.1, points, points))];
            let build = |ui: &mut Ui, windows: &[(Image, Rect)]| {
                ui.frame(&FrameIn::new(105. / scale, 105. / scale).scale(scale), &mut |ui| {
                    for (at, (image, rect)) in windows.iter().enumerate() {
                        let image = *image;
                        let node = ui.node(at as u64, Node::stack().at(rect.x, rect.y).w_px(rect.w).h_px(rect.h));
                        ui.set_view(&node, &pxui::ui::ViewTransform::DEFAULT.clip(Some(*rect)));
                        ui.canvas(&node, move |paint, rect| paint.image_region(rect, &image, Rect::new(0., 0., image.width as f32, image.height as f32), [0.; 4], WHITE).unwrap());
                    }
                }).unwrap();
            };
            build(&mut ui, &windows[..1]);
            graphics.show_pixels(&mut ui, below, &pixels(n, dmabuf::XRGB8888, &first), &[]).unwrap();
            graphics.render(&ui).unwrap();
            let shown = |graphics: &mut Graphics, texels: &[u8]| {
                let (width, _, canvas) = graphics.read_canvas().unwrap();
                let start = |from: f32| size(from).min((from * scale + n as f32).ceil() as u32 - n) as usize;
                let (x0, y0) = (start(at.0), start(at.1));
                for (i, texel) in texels.chunks_exact(4).enumerate() {
                    let (x, y) = (x0 + i % n as usize, y0 + i / n as usize);
                    let is = &canvas[(y * width as usize + x) * 4..][..3];
                    assert_eq!(is, [texel[2], texel[1], texel[0]], "scale {scale} at {at:?}: pixel {x},{y}");
                }
            };
            shown(&mut graphics, &first);
            // A change of the last corner repaints it whole, though the window may stand up to half a pixel off its points.
            let last = first.len() - 4;
            first[last..].copy_from_slice(&[9, 99, 199, 0]);
            let corner = [n as i32 - 1, n as i32 - 1, 1, 1];
            assert!(graphics.show_pixels(&mut ui, below, &pixels(n, dmabuf::XRGB8888, &first), &[corner]).unwrap().visible);
            assert!(graphics.render(&ui).unwrap());
            shown(&mut graphics, &first);
            assert!(graphics.verify_canvas(&ui, scale).unwrap());
            // A window of the same place and size hides it.
            build(&mut ui, &windows);
            graphics.render(&ui).unwrap();
            assert!(!graphics.show_pixels(&mut ui, below, &pixels(n, dmabuf::XRGB8888, &noise(seed)), &[]).unwrap().visible, "scale {scale} at {at:?}");
            first = noise(seed);
        }
        for id in [below, above] { graphics.remove_picture(&mut ui, id).unwrap(); }
    }
}

/// A GBM buffer this device can render to and sample, or None after a printed skip.
fn buffer(graphics: &Graphics, size: (u32, u32), fourcc: u32) -> Option<gbm::Buffer> {
    let formats = graphics.dmabuf_formats();
    let modifiers: Vec<u64> = formats.iter().filter(|f| f.fourcc == fourcc).flat_map(|f| &f.modifiers)
        .filter(|m| m.render && m.texture && m.planes == 1).map(|m| m.modifier).collect();
    let buffer = gbm::allocate(size.0, size.1, fourcc, &modifiers);
    if buffer.is_none() { println!("RAYS_TEST_SKIP: pxui_host dmabuf: no GBM buffer in a layout of this device"); }
    buffer
}

fn target(graphics: &mut Graphics, buffer: &gbm::Buffer) -> TargetId {
    let planes = [Plane { fd: buffer.fd.as_fd(), offset: buffer.offset, stride: buffer.stride }];
    graphics.add_target(&Dmabuf { width: buffer.width, height: buffer.height, fourcc: buffer.fourcc, modifier: buffer.modifier, planes: &planes }).unwrap()
}

fn import(graphics: &mut Graphics, buffer: &gbm::Buffer) -> BufferId {
    let planes = [Plane { fd: buffer.fd.as_fd(), offset: buffer.offset, stride: buffer.stride }];
    graphics.import_buffer(&Dmabuf { width: buffer.width, height: buffer.height, fourcc: buffer.fourcc, modifier: buffer.modifier, planes: &planes }).unwrap()
}

/// Fills, borders and lines at fractional scales have no half-covered pixels, a line is as thick on every side of a box, and a glyph
/// is the one a whole scale draws at the same size in pixels.
pub(crate) fn gpu_fractional_scales_draw_whole_pixels() {
    use pxui::{ui::Look, Label, Point, Stroke};
    const POINTS: f32 = 160.; // whole pixels at every scale below
    const PAPER: Rgba = Rgba::rgb(0, 0, 255);
    const INK: Rgba = Rgba::rgb(255, 0, 0);
    let side = |scale: f32| (POINTS * scale).round() as usize;
    // Opening a device costs far more than drawing: one takes every scale, one draws the glyphs to compare with.
    let open = || {
        let mut ui = ui();
        let graphics = Graphics::headless(&mut ui, (side(1.) as u32, side(1.) as u32), 1.).unwrap();
        (ui, graphics)
    };
    let draw = |(ui, graphics): &mut (Ui, Graphics), scale: f32, build: &mut dyn FnMut(&mut Ui)| {
        graphics.resize((side(scale) as u32, side(scale) as u32), scale).unwrap();
        ui.frame(&FrameIn::new(POINTS, POINTS).scale(scale), build).unwrap();
        assert!(graphics.render(ui).unwrap());
        graphics.read_canvas().unwrap().2
    };
    let (mut screen, mut plain) = (open(), open());
    for scale in [1.25f32, 1.5, 1.65, 2.] {
        for (at, width) in [(7., 1.), (10.3, 1.), (8., 2.), (9.55, 2.)] {
            let pixels = draw(&mut screen, scale, &mut |ui| {
                let root = ui.node("paper", Node::stack().w_px(POINTS).h_px(POINTS));
                ui.canvas(&root, move |paint, rect| { assert_eq!(paint.scale(), scale); paint.fill(rect, Fill::new(PAPER)) });
                ui.node("box", Node::stack().at(at, at).w_px(41.).h_px(50.).look(Look::NONE.border(INK, width)));
                let lines = ui.node("lines", Node::stack().at(at + 60., at).w_px(30.).h_px(60.));
                ui.canvas(&lines, move |paint, r| for i in 0..6 {
                    let y = r.y + 3.3 + i as f32 * 7.;
                    paint.line((r.x, y), (r.x + r.w, y), Stroke::new(INK).width(width));
                });
            });
            let mixed = pixels.chunks_exact(4).position(|p| [[255u8, 0, 0], [0, 0, 255]].iter().all(|c| (0..3).any(|i| p[i].abs_diff(c[i]) > 2)));
            assert!(mixed.is_none(), "{:?} at {:?}, scale {scale}, {at}, {width}", mixed.map(|i| &pixels[i * 4..][..4]), mixed.map(|i| (i % side(scale), i / side(scale))));
            // The lengths of the red runs across the box, down the box and down the lines.
            let runs = |start: usize, step: usize| {
                let mut runs = Vec::new();
                let mut red = 0;
                for at in 0..side(scale) {
                    if pixels[(start + at * step) * 4] > 250 { red += 1; } else if red > 0 { runs.push(std::mem::take(&mut red)); }
                }
                runs
            };
            let (row, down) = (((at + 25.) * scale) as usize * side(scale), side(scale));
            let whole = (width * scale - 0.5).ceil() as usize;
            assert_eq!(runs(row, 1)[..2], [whole; 2], "{scale}, {at}, {width}");
            assert_eq!(runs(((at + 20.) * scale) as usize, down), [whole; 2], "{scale}, {at}, {width}");
            assert_eq!(runs(((at + 75.) * scale) as usize, down), [whole; 6], "{scale}, {at}, {width}");
        }
        let glyph = |screen: &mut (Ui, Graphics), scale: f32, size: f32| draw(screen, scale, &mut |ui| {
            let node = ui.node("text", Node::stack().at(20. / scale, 20. / scale).w_px(100.).h_px(100.));
            ui.canvas(&node, move |paint, r| { paint.text(Point::new(r.x, r.y), Label::BODY.size(size), 0., "R"); });
        });
        let (scaled, whole) = (glyph(&mut screen, scale, 24.), glyph(&mut plain, 1., 24. * scale));
        assert!(scaled.chunks_exact(4).any(|p| p[..3] != scaled[..3]), "a glyph");
        // The baseline may round to the next pixel; the shape is the same.
        let ink = |pixels: &[u8], side: usize| {
            let paper = &pixels[..4];
            let rows = pixels.chunks_exact(side * 4).filter(|row| row.chunks_exact(4).any(|p| p != paper));
            rows.flat_map(|row| row[..100 * 4].to_vec()).collect::<Vec<u8>>()
        };
        assert!(ink(&scaled, side(scale)) == ink(&whole, side(1.)), "another glyph at {scale}");
    }
}

/// A client (its own device, headless Graphics drawing into GBM buffers) and the compositor that shows those buffers.
pub(crate) fn gpu_client_dmabufs_show_and_release_by_fence() {
    let mut client_ui = ui();
    let mut client = Graphics::headless(&mut client_ui, (32, 32), 1.0).unwrap();
    let Some(first) = buffer(&client, (32, 32), dmabuf::XRGB8888) else { return };
    let second = buffer(&client, (32, 32), dmabuf::XRGB8888).unwrap();
    let targets: Vec<TargetId> = [&first, &second].map(|b| target(&mut client, b)).to_vec();
    let mut paint = |target: TargetId, color: Rgba| {
        client_ui.frame(&FrameIn::new(32., 32.), &mut |ui| {
            let node = ui.node("fill", Node::stack().w_px(32.).h_px(32.));
            ui.canvas(&node, move |paint, rect| paint.fill(rect, Fill::new(color)));
        }).unwrap();
        client.render_to(&client_ui, target).unwrap().expect("a change").fence
    };
    let red = paint(targets[0], Rgba::rgb(255, 0, 0));
    let green = paint(targets[1], Rgba::rgb(0, 255, 0));

    let mut ui = ui();
    let mut graphics = Graphics::headless(&mut ui, (64, 64), 1.0).unwrap();
    let buffers = [&first, &second].map(|b| import(&mut graphics, b));
    let window = graphics.add_picture(&mut ui).unwrap();
    if let Some(red) = red { graphics.wait_fence(red).unwrap(); }
    assert!(graphics.show_buffer(&mut ui, window, buffers[0], &[]).unwrap().rebuild);
    desk(&mut ui, (64., 64.), &[(graphics.picture(window).unwrap(), Rect::new(16., 16., 32., 32.))]);
    assert!(graphics.render(&ui).unwrap());
    assert_eq!(pixel(&mut graphics, 20, 20), [255, 0, 0, 255]);

    // The next buffer, without building the Ui; the first one is released by the frame that read it last.
    if let Some(green) = green { graphics.wait_fence(green).unwrap(); }
    let shown = graphics.show_buffer(&mut ui, window, buffers[1], &[[0, 0, 32, 32]]).unwrap();
    assert!(shown.visible && !shown.rebuild);
    assert!(graphics.release_fence(buffers[0]).unwrap().is_none(), "read_canvas has waited for its frame");
    assert!(graphics.render(&ui).unwrap());
    if let Some(fence) = graphics.release_fence(buffers[1]).unwrap() { drop(fence); }
    assert_eq!(pixel(&mut graphics, 20, 20), [0, 255, 0, 255]);
    assert!(graphics.verify_canvas(&ui, 1.0).unwrap());
    graphics.forget_buffer(buffers[0]);
    assert!(graphics.show_buffer(&mut ui, window, buffers[0], &[]).is_err());
}

/// Two scanout buffers that take turns each hold the whole picture, whatever changed while the other was on screen.
pub(crate) fn gpu_scanout_buffers_take_turns() {
    let mut desk_ui = ui();
    let mut graphics = Graphics::headless(&mut desk_ui, (64, 64), 1.0).unwrap();
    let Some(first) = buffer(&graphics, (64, 64), dmabuf::XRGB8888) else { return };
    let second = buffer(&graphics, (64, 64), dmabuf::XRGB8888).unwrap();
    let screens = [&first, &second].map(|b| target(&mut graphics, b));
    let window = picture(&mut graphics, &mut desk_ui, 32, dmabuf::XRGB8888, [0, 0, 255, 0]);
    desk(&mut desk_ui, (64., 64.), &[(graphics.picture(window).unwrap(), Rect::new(16., 16., 32., 32.))]);
    assert!(graphics.render_to(&desk_ui, screens[0]).unwrap().unwrap().damage.is_full());
    let blue = solid(32, [255, 0, 0, 0]);
    let mut last = None;
    for (screen, at) in [(1, 0), (0, 8), (1, 16), (0, 24)] {
        graphics.show_pixels(&mut desk_ui, window, &pixels(32, dmabuf::XRGB8888, &blue), &[[at, at, 4, 4]]).unwrap();
        let drawn = graphics.render_to(&desk_ui, screens[screen]).unwrap().unwrap();
        let damage = drawn.damage.rects();
        assert!(damage.len() == 1 && damage[0].w <= 8.0 && damage[0].h <= 8.0, "{damage:?}");
        last = drawn.fence;
    }
    assert!(graphics.render_to(&desk_ui, screens[1]).unwrap().is_none(), "nothing changed");
    // Look at the last buffer as a screen would: the canvas and it are the same picture.
    let mut screen_ui = ui();
    let mut screen = Graphics::headless(&mut screen_ui, (64, 64), 1.0).unwrap();
    let import = import(&mut screen, &first);
    let view = screen.add_picture(&mut screen_ui).unwrap();
    // No fence: the GPU was done before anyone asked.
    if let Some(fence) = last { screen.wait_fence(fence).unwrap(); }
    screen.show_buffer(&mut screen_ui, view, import, &[]).unwrap();
    desk(&mut screen_ui, (64., 64.), &[(screen.picture(view).unwrap(), Rect::new(0., 0., 64., 64.))]);
    assert!(screen.render(&screen_ui).unwrap());
    assert_eq!(screen.read_canvas().unwrap(), graphics.read_canvas().unwrap());
    graphics.remove_target(screens[0]).unwrap();
    assert!(graphics.render_to(&desk_ui, screens[0]).is_err());
}

/// A painted pointer is in the screen's buffers alone, blended over the frame where it was put: at the edges, over a picture
/// that changes, and when only its own picture does. A move alone reads two small places, and captures never have it.
pub(crate) fn gpu_painted_pointer_is_in_the_screen_alone() {
    use crate::Pointer;
    const SIZE: u32 = 96;
    let mut desk_ui = ui();
    let mut graphics = Graphics::scanout(&mut desk_ui, (SIZE, SIZE), 1.0).unwrap();
    let Some(first) = buffer(&graphics, (SIZE, SIZE), dmabuf::XRGB8888) else { return };
    let second = buffer(&graphics, (SIZE, SIZE), dmabuf::XRGB8888).unwrap();
    let screens = [&first, &second].map(|b| target(&mut graphics, b));
    let output = buffer(&graphics, (SIZE, SIZE), dmabuf::XRGB8888).unwrap();
    let planes = [Plane { fd: output.fd.as_fd(), offset: output.offset, stride: output.stride }];
    let capture = graphics.add_capture(&Dmabuf { width: SIZE, height: SIZE, fourcc: output.fourcc, modifier: output.modifier, planes: &planes }).unwrap();
    let mut reader = crate::CaptureReader::new(&Dmabuf { width: SIZE, height: SIZE, fourcc: output.fourcc, modifier: output.modifier, planes: &planes }).unwrap();
    let window = picture(&mut graphics, &mut desk_ui, 48, dmabuf::XRGB8888, [0, 0, 255, 0]);
    desk(&mut desk_ui, (96., 96.), &[(graphics.picture(window).unwrap(), Rect::new(24., 24., 48., 48.))]);
    // Memory order B G R A, premultiplied: an arrow with a solid edge and a half covered middle, and a small green square.
    let arrow: Vec<u8> = (0..16 * 16).flat_map(|i| { let (x, y) = (i % 16, i / 16); if x > y { [0; 4] } else if x == 0 || x == y { [0, 0, 0, 255] } else { [100, 90, 80, 128] } }).collect();
    let square = solid(8, [0, 200, 0, 255]);
    let images = [(&arrow, 16u32), (&square, 8)];
    assert!(graphics.render_to(&desk_ui, screens[0]).unwrap().is_some());
    graphics.set_pointer(None).unwrap();
    assert!(graphics.render_to(&desk_ui, screens[1]).unwrap().is_none(), "no pointer changes nothing");
    let (mut back, mut shown): (usize, Option<((i32, i32), u32)>) = (1, None);
    // where, which picture, whether the window's picture changes too
    let steps: [(Option<(i32, i32)>, usize, bool); 17] = [
        (Some((10, 10)), 0, false), (Some((12, 11)), 0, false), (Some((60, 50)), 0, false), (Some((60, 50)), 0, false),
        (Some((-5, -3)), 0, false), (Some((90, -2)), 0, false), (Some((95, 95)), 0, false), (Some((-7, 88)), 0, false),
        (Some((40, 40)), 0, true), (Some((40, 40)), 0, true), (Some((44, 40)), 0, true), (Some((44, 40)), 1, false),
        (None, 1, false), (None, 1, false), (None, 1, true), (Some((30, 30)), 1, true), (Some((30, 30)), 0, false),
    ];
    let mut before: (Option<(i32, i32)>, usize) = (None, 0);
    for (step, (at, which, changes)) in steps.into_iter().enumerate() {
        if changes {
            let color = [step as u8 * 12, 40, 200 - step as u8 * 9, 0];
            graphics.show_pixels(&mut desk_ui, window, &pixels(48, dmabuf::XRGB8888, &solid(48, color)), &[[0, 0, 48, 48]]).unwrap();
        }
        let (image, side) = images[which];
        graphics.set_pointer(at.map(|at| (&image[..], Pointer { side, at, image: which as u64 }))).unwrap();
        let drawn = graphics.render_to(&desk_ui, screens[back]).unwrap();
        let same = at == before.0 && (at.is_none() || which == before.1);
        assert_eq!(drawn.is_none(), same && !changes, "step {step}");
        before = (at, which);
        let now = at.map(|at| (at, side));
        if let Some(drawn) = drawn {
            // The first pointer makes the canvas, so that frame is whole.
            if !changes && step > 0 {
                let inside = |r: &pxui::Rect, place: Option<((i32, i32), u32)>| place.is_some_and(|((x, y), side)| r.x >= x.max(0) as f32 && r.y >= y.max(0) as f32 && r.x + r.w <= (x + side as i32) as f32 && r.y + r.h <= (y + side as i32) as f32);
                let union = |r: &pxui::Rect| [shown, now].into_iter().flatten().fold(None::<[i32; 4]>, |all, ((x, y), side)| {
                    let one = [x.max(0), y.max(0), x + side as i32, y + side as i32];
                    Some(all.map_or(one, |a| [a[0].min(one[0]), a[1].min(one[1]), a[2].max(one[2]), a[3].max(one[3])]))
                }).is_some_and(|a| r.x >= a[0] as f32 && r.y >= a[1] as f32 && r.x + r.w <= a[2] as f32 && r.y + r.h <= a[3] as f32);
                let rects = drawn.damage.rects();
                assert!(!rects.is_empty() && rects.len() <= 2 && rects.iter().all(|r| inside(r, shown) || inside(r, now) || union(r)), "step {step}: {rects:?} from {shown:?} to {now:?}");
            }
            back = 1 - back;
            shown = now;
        }
        let canvas = graphics.read_canvas().unwrap().2;
        let screen = graphics.read_screen().unwrap().2;
        assert!(graphics.verify_canvas(&desk_ui, 1.0).unwrap(), "step {step}: the canvas is not the frame without a pointer");
        for (i, (is, under)) in screen.chunks_exact(4).zip(canvas.chunks_exact(4)).enumerate() {
            let (x, y) = ((i as u32 % SIZE) as i32, (i as u32 / SIZE) as i32);
            let over = shown.filter(|&((px, py), side)| x >= px && y >= py && x < px + side as i32 && y < py + side as i32);
            let Some(((px, py), side)) = over else { assert_eq!(is, under, "step {step} at {x},{y}"); continue };
            let from = &image[(((y - py) * side as i32 + x - px) * 4) as usize..][..4];
            for (channel, source) in [(0, from[2]), (1, from[1]), (2, from[0])] {
                let want = u32::from(source) + (u32::from(under[channel]) * (255 - u32::from(from[3])) + 127) / 255;
                assert!(u32::from(is[channel]).abs_diff(want.min(255)) <= 1, "step {step} at {x},{y}: {is:?} over {under:?} from {from:?}");
            }
        }
        if at.is_some() {
            graphics.capture_to(capture, None).unwrap();
            graphics.read_canvas().unwrap(); // waits for the copy
            let mut copy = vec![0; (SIZE * SIZE * 4) as usize];
            reader.read(&mut copy).unwrap();
            assert!(copy.chunks_exact(4).zip(canvas.chunks_exact(4)).all(|(a, b)| [a[2], a[1], a[0]] == [b[0], b[1], b[2]]), "step {step}: a capture has the pointer, or another picture");
        }
    }
    // Once warm, a move of the pointer alone allocates nothing.
    let mut before = 0;
    for step in 0..12 {
        if step == 6 { mem_sys::local_reset(); before = mem_sys::local_alloc_count(); }
        graphics.set_pointer(Some((&arrow, Pointer { side: 16, at: (20 + step, 30), image: 9 }))).unwrap();
        assert!(graphics.render_to(&desk_ui, screens[back]).unwrap().is_some());
        back = 1 - back;
    }
    assert_eq!(mem_sys::local_alloc_count(), before, "a frame for the pointer allocates");
}

/// Drawn straight into the scanout buffers, with no canvas, every buffer is the picture a canvas would hold.
pub(crate) fn gpu_scanout_draws_what_a_canvas_would() {
    let (mut uis, mut hosts) = ([ui(), ui()], Vec::new());
    hosts.push(Graphics::headless(&mut uis[0], (64, 64), 1.0).unwrap());
    hosts.push(Graphics::scanout(&mut uis[1], (64, 64), 1.0).unwrap());
    let buffers: Vec<gbm::Buffer> = (0..2).filter_map(|_| buffer(&hosts[1], (64, 64), dmabuf::XRGB8888)).collect();
    if buffers.len() < 2 { return; }
    assert!(hosts[1].render(&uis[1]).is_err(), "nowhere to draw");
    let screens: Vec<TargetId> = buffers.iter().map(|b| target(&mut hosts[1], b)).collect();
    let windows: Vec<PictureId> = hosts.iter_mut().zip(&mut uis).map(|(host, ui)| picture(host, ui, 32, dmabuf::ARGB8888, [0, 0, 128, 128])).collect();
    for step in 0..12usize {
        for ((host, ui), window) in hosts.iter_mut().zip(&mut uis).zip(&windows) {
            let color = [step as u8 * 20, 0, 90, 255];
            host.show_pixels(ui, *window, &pixels(32, dmabuf::ARGB8888, &solid(32, color)), &[[step as i32, step as i32, 6, 6]]).unwrap();
            if step % 4 == 0 {
                let image = host.picture(*window).unwrap();
                ui.frame(&FrameIn::new(64., 64.), &mut |ui| {
                    let node = ui.node("window", Node::stack().at(16., 16.).w_px(32.).h_px(32.));
                    ui.canvas(&node, move |paint, rect| paint.image_region(rect, &image, Rect::new(0., 0., 32., 32.), [0.; 4], WHITE).unwrap());
                }).unwrap();
            }
        }
        assert!(hosts[0].render(&uis[0]).unwrap());
        let drawn = hosts[1].render_to(&uis[1], screens[step % 2]).unwrap().unwrap();
        assert!(step % 4 == 0 || !drawn.damage.is_full(), "a small change stays small, step {step}");
        let (canvas, straight) = (hosts[0].read_canvas().unwrap(), hosts[1].read_canvas().unwrap());
        let off = canvas.2.iter().zip(&straight.2).position(|(a, b)| a.abs_diff(*b) > 1);
        assert_eq!(off, None, "step {step}");
        assert!(hosts[1].verify_canvas(&uis[1], 1.0).unwrap(), "step {step}");
    }
}

/// After its first frames a host has what it needs: whole and partial frames, a new ground colour and a GPU that is still busy with
/// both frames in flight find it there, whenever they come first.
pub(crate) fn gpu_first_partial_frames_and_a_busy_gpu_allocate_nothing() {
    for (size, layers) in [((320, 200), 1), ((2560, 1440), 300)] {
        let mut ui = ui();
        let mut graphics = Graphics::headless(&mut ui, size, 1.0).unwrap();
        let mut grounds = ["tokens.panel = #405060", "tokens.panel = #604020"].map(|text| pxui::ThemeHandle::parse(text).unwrap()).into_iter();
        let mut busy = false;
        for frame in 0..40 {
            if matches!(frame, 20 | 30) { ui.set_theme(&grounds.next().unwrap()).unwrap(); }
            ui.frame(&FrameIn::new(size.0 as f32, size.1 as f32), &mut |ui| {
                let node = ui.node("ground", Node::stack().at(0., 0.).w_px(size.0 as f32).h_px(size.1 as f32));
                ui.canvas(&node, move |paint, rect| for _ in 0..layers { paint.fill(rect, Fill::new(Rgba::rgba(90, 40, 128, 3))); });
                let node = ui.node("spot", Node::stack().at(8., 8.).w_px(16.).h_px(16.));
                ui.canvas(&node, move |paint, rect| paint.fill(rect, Fill::new(Rgba::rgb(frame * 6, 40, 128))));
            }).unwrap();
            // The slow frames are whole ones, but for one in five.
            if frame < 13 || (layers > 1 && frame % 5 != 0) { graphics.damage_all(); }
            let scope = mem_sys::warm_scope();
            mem_sys::local_reset();
            assert!(graphics.render(&ui).unwrap());
            let count = mem_sys::local_alloc_count();
            drop(scope);
            let reports = mem_sys::take_reports();
            busy |= graphics.busy();
            assert!(frame < 3 || count == 0, "frame {frame} at {size:?} allocated {count}:\n{}", reports.join("\n\n"));
        }
        assert!(layers == 1 || busy, "the GPU was never busy with all frames in flight");
        assert!(graphics.verify_canvas(&ui, 1.0).unwrap());
    }
}

pub(crate) fn gpu_twenty_windows_draw_without_warm_allocations() { for scanout in [false, true] { twenty_windows(scanout); } }

fn twenty_windows(scanout: bool) {
    let mut ui = ui();
    const SIZE: (u32, u32) = (640, 360);
    let mut graphics = if scanout { Graphics::scanout(&mut ui, SIZE, 1.0) } else { Graphics::headless(&mut ui, SIZE, 1.0) }.unwrap();
    let screens: Vec<gbm::Buffer> = (0..2).filter_map(|_| buffer(&graphics, SIZE, dmabuf::XRGB8888)).collect();
    if scanout && screens.is_empty() { return; }
    let screens: Vec<TargetId> = screens.iter().map(|b| target(&mut graphics, b)).collect();
    let ids: Vec<PictureId> = (0..20).map(|i| picture(&mut graphics, &mut ui, 100, dmabuf::ARGB8888, [i * 10, 0, 128, 128])).collect();
    let windows: Vec<(Image, Rect)> = ids.iter().enumerate()
        .map(|(i, id)| (graphics.picture(*id).unwrap(), Rect::new(i as f32 * 25., i as f32 * 12., 100., 100.))).collect();
    let bytes = solid(100, [90, 40, 128, 200]);
    let frame = |round: usize, graphics: &mut Graphics, ui: &mut Ui| {
        if round % 5 == 4 { desk(ui, (SIZE.0 as f32, SIZE.1 as f32), &windows); }
        let at = (round % 20) as i32;
        graphics.show_pixels(ui, ids[round % 20], &pixels(100, dmabuf::ARGB8888, &bytes), &[[at, at, 30, 10], [60, 60, 8, 8]]).unwrap();
        if screens.is_empty() { graphics.render(ui).unwrap(); } else { graphics.render_to(ui, screens[round % 2]).unwrap(); }
    };
    desk(&mut ui, (SIZE.0 as f32, SIZE.1 as f32), &windows);
    for round in 0..60 { frame(round, &mut graphics, &mut ui); }
    mem_sys::local_reset();
    for round in 0..60 { frame(round, &mut graphics, &mut ui); }
    assert_eq!(mem_sys::local_alloc_count(), 0, "warm frames allocated");
    assert!(graphics.verify_canvas(&ui, 1.0).unwrap());
    // Spare memory given back while idle costs the next frames nothing they can see.
    mem_sys::local_reset();
    graphics.trim().unwrap();
    for round in 0..4 { frame(round, &mut graphics, &mut ui); }
    assert_eq!(mem_sys::local_alloc_count(), 0, "frames after a trim allocated");
    assert!(graphics.verify_canvas(&ui, 1.0).unwrap());
}

pub(crate) fn gpu_nv12_video_shows_in_rgb() { video_shows_in_rgb(dmabuf::NV12, [dmabuf::R8, dmabuf::GR88], [dmabuf::R8, dmabuf::GR88]); }
pub(crate) fn gpu_p010_video_shows_in_rgb() { video_shows_in_rgb(dmabuf::P010, [dmabuf::R16, dmabuf::GR1616], [dmabuf::GR88, dmabuf::ARGB8888]); }

/// Ten bits a colour: the steps between eight-bit ones survive, and red and blue keep their places.
pub(crate) fn gpu_ten_bit_dmabufs_show() {
    let mut ui = ui();
    let mut graphics = Graphics::headless(&mut ui, (64, 64), 1.0).unwrap();
    let mut shared = Vec::new();
    for (at, fourcc) in [dmabuf::XRGB2101010, dmabuf::ARGB2101010, dmabuf::XBGR2101010, dmabuf::ABGR2101010].into_iter().enumerate() {
        // GBM names few of these formats; the memory of another one of 32 bits is the same.
        let Some(memory) = buffer(&graphics, (32, 32), dmabuf::ARGB8888) else { return };
        shared.push((gbm::Buffer { fourcc, ..memory }, [200 - at as u8, 100, 50 + at as u8, 255]));
    }
    fill(&shared.iter().map(|(b, color)| (b, *color, *color)).collect::<Vec<_>>());
    for (shared, color) in &shared {
        let fourcc = shared.fourcc;
        let buffer = import(&mut graphics, shared);
        let window = graphics.add_picture(&ui).unwrap();
        graphics.show_buffer(&mut ui, window, buffer, &[]).unwrap();
        desk(&mut ui, (64., 64.), &[(graphics.picture(window).unwrap(), Rect::new(16., 16., 32., 32.))]);
        assert!(graphics.render(&ui).unwrap());
        assert_eq!(pixel(&mut graphics, 20, 20), *color, "{fourcc:x}");
        graphics.remove_picture(&mut ui, window).unwrap();
        graphics.forget_buffer(buffer);
    }
}

/// Fills the left and right half of each buffer with an RGBA colour through a device of their own, which converts it to the
/// buffer's format.
fn fill(buffers: &[(&gbm::Buffer, [u8; 4], [u8; 4])]) {
    use ogpu_core::backend as be;
    use ogpu_core::types::{Extent, Origin, TextureDescriptor, TextureFormat, TextureUsage};
    let device = be::create_device(ogpu_vulkan::backend::create()).unwrap();
    let queue = be::create_queue(&device).unwrap();
    for (buffer, left, right) in buffers {
        let size = buffer.width as usize;
        let source = be::create_texture(&device, TextureDescriptor { label: None, width: size as i64, height: size as i64, depth: 1, mip_levels: 1, sample_count: 1,
            format: TextureFormat::Rgba8Unorm, usage: vec![TextureUsage::TextureCopyDst, TextureUsage::TextureCopySrc] }).unwrap();
        let bytes: Vec<u8> = (0..size * size).flat_map(|i| if i % size < size / 2 { *left } else { *right }).collect();
        be::write_texture(&source, None, Origin { x: 0, y: 0, z: 0 }, Extent { width: size as i64, height: size as i64, depth: 1 }, size as i64 * 4, &bytes).unwrap();
        let plane = [Plane { fd: buffer.fd.as_fd(), offset: buffer.offset, stride: buffer.stride }];
        let target = be::import_dmabuf(&device, &Dmabuf { width: buffer.width, height: buffer.height, fourcc: buffer.fourcc, modifier: buffer.modifier, planes: &plane }, true).unwrap();
        let commands = be::begin_commands(&queue).unwrap();
        be::blit_texture(&commands, &source, &target, None).unwrap();
        let receipt = be::commit(&commands).unwrap();
        be::complete_through(&queue, receipt.epoch).unwrap();
        for texture in [&source, &target] { be::destroy_texture(texture).unwrap(); }
    }
    be::destroy_queue(&queue).unwrap();
    be::destroy_device(&device).unwrap();
}

/// A video frame as a decoder leaves it: brightness and colour in two block-linear planes. `memory` are formats of the planes' sizes that
/// GBM knows.
fn video_shows_in_rgb(fourcc: u32, codes: [u32; 2], memory: [u32; 2]) {
    let mut ui = ui();
    let mut graphics = Graphics::headless(&mut ui, (64, 64), 1.0).unwrap();
    let formats = graphics.dmabuf_formats();
    let Some(video) = formats.iter().find(|f| f.fourcc == fourcc) else { println!("RAYS_TEST_SKIP: pxui_host video: no layout for both planes"); return };
    assert!(video.modifiers.iter().all(|m| m.planes == 2 && m.texture));
    let planes = video.modifiers.iter().find_map(|m| {
        let luma = gbm::allocate(32, 32, memory[0], &[m.modifier])?;
        let chroma = gbm::allocate(16, 16, memory[1], &[m.modifier])?;
        Some((gbm::Buffer { fourcc: codes[0], ..luma }, gbm::Buffer { fourcc: codes[1], ..chroma }))
    });
    let Some((luma, chroma)) = planes else { println!("RAYS_TEST_SKIP: pxui_host video: GBM allocates no plane in a common layout"); return };

    // Red in limited BT.601, the matrix of a small picture; the right half is black.
    fill(&[(&luma, [81, 0, 0, 255], [16, 0, 0, 255]), (&chroma, [90, 240, 0, 255], [128, 128, 0, 255])]);

    let planes = [&luma, &chroma].map(|b| Plane { fd: b.fd.as_fd(), offset: b.offset, stride: b.stride });
    let buffer = graphics.import_buffer(&Dmabuf { width: 32, height: 32, fourcc, modifier: luma.modifier, planes: &planes }).unwrap();
    let window = graphics.add_picture(&ui).unwrap();
    assert!(graphics.show_buffer(&mut ui, window, buffer, &[]).unwrap().rebuild);
    desk(&mut ui, (64., 64.), &[(graphics.picture(window).unwrap(), Rect::new(16., 16., 32., 32.))]);
    assert!(graphics.render(&ui).unwrap());
    let red = pixel(&mut graphics, 20, 20);
    assert!(red[0] >= 250 && red[1] <= 4 && red[2] <= 4 && red[3] == 255, "{red:?}");
    // Filling sixteen bits from eight leaves black a sixteenth of a step too bright.
    let black = pixel(&mut graphics, 44, 44);
    assert!(black[..3].iter().all(|v| *v <= u8::from(fourcc == dmabuf::P010)) && black[3] == 255, "{black:?}");
    for round in 0..12 {
        if round == 6 { mem_sys::local_reset(); }
        assert!(graphics.show_buffer(&mut ui, window, buffer, &[]).unwrap().visible);
        assert!(graphics.render(&ui).unwrap());
    }
    assert_eq!(mem_sys::local_alloc_count(), 0, "warm video allocated");
    graphics.remove_picture(&mut ui, window).unwrap();
    graphics.forget_buffer(buffer);
    assert!(graphics.render(&ui).unwrap());
}

/// The chosen window is hidden by blue. Copying that window must still show red and its green child.
pub(crate) fn gpu_private_capture() { private_capture(false); }
pub(crate) fn gpu_private_capture_of_scanout() { private_capture(true); }

fn private_capture(scanout: bool) {
    let mut scene = ui();
    let mut host = if scanout { Graphics::scanout(&mut scene, (64, 64), 1.0) } else { Graphics::headless(&mut scene, (64, 64), 1.0) }.unwrap();
    let screens: Vec<gbm::Buffer> = (0..2).filter_map(|_| buffer(&host, (64, 64), dmabuf::XRGB8888)).collect();
    if screens.len() < 2 { return; }
    let screens: Vec<TargetId> = screens.iter().map(|b| target(&mut host, b)).collect();
    let Some(output) = buffer(&host, (64,64), dmabuf::XRGB8888) else {return};
    let window = buffer(&host, (32,32), dmabuf::XRGB8888).unwrap();
    let mut add = |b: &gbm::Buffer| host.add_capture(&Dmabuf { width:b.width,height:b.height,fourcc:b.fourcc,modifier:b.modifier,
        planes:&[Plane{fd:b.fd.as_fd(),offset:b.offset,stride:b.stride}] }).unwrap();
    let (screen, chosen) = (add(&output),add(&window));
    let [red,green,blue] = [[0,0,255,0],[0,255,0,0],[255,0,0,0]].map(|color|picture(&mut host,&mut scene,16,dmabuf::XRGB8888,color));
    desk(&mut scene,(64.,64.),&[(host.picture(blue).unwrap(), Rect::new(0.,0.,64.,64.))]);
    if scanout {
        // The picture is of the target drawn last, whichever that is.
        host.render_to(&scene, screens[0]).unwrap();
        desk(&mut scene,(64.,64.),&[(host.picture(red).unwrap(), Rect::new(0.,0.,64.,64.))]);
        host.render_to(&scene, screens[1]).unwrap();
        desk(&mut scene,(64.,64.),&[(host.picture(blue).unwrap(), Rect::new(0.,0.,64.,64.))]);
        host.render_to(&scene, screens[0]).unwrap();
    } else { host.render(&scene).unwrap(); }
    let layers = [(red,[0.,0.,32.,32.]),(green,[-8.,0.,16.,12.])].map(|(picture,dest)|crate::CaptureLayer{picture,dest,source:[0.,0.,16.,16.]});
    for _ in 0..20 { host.capture_to(screen,None).unwrap(); host.capture_to(chosen,Some(&layers)).unwrap(); }
    let start = std::time::Instant::now();
    mem_sys::local_reset();
    for _ in 0..100 { host.capture_to(screen,None).unwrap(); host.capture_to(chosen,Some(&layers)).unwrap(); }
    assert_eq!(mem_sys::local_alloc_count(),0);
    println!("200 GPU captures {} ns/capture, zero warm allocations",start.elapsed().as_nanos()/200);
    let mut view=ui();
    let mut reader=Graphics::headless(&mut view,(64,64),1.).unwrap();
    let mut check = |target, buffer: &gbm::Buffer, layers| {
        let fence = host.capture_to(target,layers).unwrap();
        reader.resize((buffer.width,buffer.height),1.).unwrap();
        let image=import(&mut reader,buffer);
        if let Some(fd)=fence{reader.wait_fence(fd).unwrap();}
        let picture=reader.add_picture(&view).unwrap();
        reader.show_buffer(&mut view,picture,image,&[]).unwrap();
        let side=buffer.width as f32;
        desk(&mut view,(side,side),&[(reader.picture(picture).unwrap(),Rect::new(0.,0.,side,side))]);
        reader.render(&view).unwrap();
        [pixel(&mut reader,4,4),pixel(&mut reader,4,24)]
    };
    assert_eq!(check(screen,&output,None),[[0,0,255,255];2]);
    assert_eq!(check(chosen,&window,Some(&layers)),[[0,255,0,255],[255,0,0,255]]);
    let mut reader = crate::CaptureReader::new(&Dmabuf { width:32, height:32, fourcc:window.fourcc, modifier:window.modifier,
        planes:&[Plane{fd:window.fd.as_fd(),offset:window.offset,stride:window.stride}] }).unwrap();
    let mut pixels = [0; 32*32*4];
    assert!(reader.read(&mut pixels[..20]).is_err());
    reader.read(&mut pixels).unwrap();
    mem_sys::local_reset();
    for _ in 0..50 {
        reader.read(&mut pixels).unwrap();
        assert_eq!(&pixels[..3], &[0,255,0]);
        assert_eq!(&pixels[24*128..24*128+3], &[0,0,255]);
    }
    assert_eq!(mem_sys::local_alloc_count(),0);
    host.remove_capture(screen);
    host.remove_capture(chosen);
}
