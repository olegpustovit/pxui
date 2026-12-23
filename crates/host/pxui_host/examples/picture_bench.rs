//! What a compositor's frame costs: 20 overlapping 1600x1000 windows on a 3840x2160 scanout buffer.
//! `cargo run --release -p pxui_host --example picture_bench`
#[cfg(target_os = "linux")]
#[path = "../../../../tools/t/gbm.rs"]
mod gbm;

#[cfg(not(target_os = "linux"))]
fn main() {}

#[cfg(target_os = "linux")]
fn main() {
    use pxui::{FrameIn, Image, Node, Rect, Rgba, Ui};
    use pxui_host::dmabuf::{self, Dmabuf, Plane};
    use pxui_host::{Graphics, PictureId, Pixels};
    use std::os::fd::AsFd;
    use std::time::{Duration, Instant};
    const SCREEN: (u32, u32) = (3840, 2160);
    const WINDOW: (u32, u32) = (1600, 1000);

    fn desk(ui: &mut Ui, windows: &[(Image, Rect)]) {
        ui.frame(&FrameIn::new(SCREEN.0 as f32, SCREEN.1 as f32), &mut |ui| {
            for (at, (image, rect)) in windows.iter().enumerate() {
                let image = *image;
                let node = ui.node(at as u64, Node::stack().at(rect.x, rect.y).w_px(rect.w).h_px(rect.h));
                ui.canvas(&node, move |paint, rect| {
                    let source = Rect::new(0., 0., image.width as f32, image.height as f32);
                    paint.image_region(rect, &image, source, [12.; 4], Rgba::rgb(255, 255, 255)).unwrap();
                });
            }
        }).unwrap();
    }
    let allocate = |graphics: &Graphics, size: (u32, u32), fourcc: u32| {
        let formats = graphics.dmabuf_formats();
        let modifiers: Vec<u64> = formats.iter().filter(|f| f.fourcc == fourcc).flat_map(|f| &f.modifiers)
            .filter(|m| m.render && m.texture && m.planes == 1).map(|m| m.modifier).collect();
        gbm::allocate(size.0, size.1, fourcc, &modifiers).expect("a GBM buffer")
    };
    let with = |b: &gbm::Buffer, then: &mut dyn FnMut(&Dmabuf)| {
        let planes = [Plane { fd: b.fd.as_fd(), offset: b.offset, stride: b.stride }];
        then(&Dmabuf { width: b.width, height: b.height, fourcc: b.fourcc, modifier: b.modifier, planes: &planes });
    };

    mem_sys::set_peer(pxui::library_counter);
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let mut graphics = Graphics::headless(&mut ui, SCREEN, 1.0).unwrap();
    let mut screens = Vec::new();
    for _ in 0..2 { let b = allocate(&graphics, SCREEN, dmabuf::XRGB8888); with(&b, &mut |d| screens.push(graphics.add_target(d).unwrap())); }
    for (name, fourcc) in [("opaque", dmabuf::XRGB8888), ("translucent", dmabuf::ARGB8888)] {
        // Two buffers a window, as clients swap them.
        let mut buffers = Vec::new();
        for _ in 0..40 { let b = allocate(&graphics, WINDOW, fourcc); with(&b, &mut |d| buffers.push(graphics.import_buffer(d).unwrap())); }
        let ids: Vec<PictureId> = (0..20).map(|_| graphics.add_picture(&mut ui).unwrap()).collect();
        for (i, id) in ids.iter().enumerate() { graphics.show_buffer(&mut ui, *id, buffers[i * 2], &[]).unwrap(); }
        let shared = graphics.add_picture(&mut ui).unwrap();
        let bytes = vec![128u8; (WINDOW.0 * WINDOW.1 * 4) as usize];
        let pixels = Pixels { width: WINDOW.0, height: WINDOW.1, fourcc, stride: WINDOW.0 * 4, bytes: &bytes };
        graphics.show_pixels(&mut ui, shared, &pixels, &[]).unwrap();
        let mut windows: Vec<(Image, Rect)> = ids[..19].iter().chain([&shared]).enumerate()
            .map(|(i, id)| (graphics.picture(*id).unwrap(), Rect::new(i as f32 * 117., i as f32 * 61., 1600., 1000.))).collect();
        desk(&mut ui, &windows);
        for (case, label) in ["full redraw", "one 64x64 change, dmabuf", "one 64x64 change, shared memory", "covered window, 64x64 change", "all 20 swap buffers", "top window moves"].iter().enumerate() {
            let (mut cpu, mut worst, mut frames, mut before) = (Duration::ZERO, Duration::ZERO, 0, (0.0, 0));
            for round in 0..400usize {
                if round == 100 { mem_sys::local_reset(); (cpu, worst, frames, before) = (Duration::ZERO, Duration::ZERO, 0, graphics.gpu_time().unwrap()); }
                let start = Instant::now();
                match case {
                    0 => graphics.damage_all(),
                    1 => { graphics.show_buffer(&mut ui, ids[18], buffers[36 + round % 2], &[[8, 8, 64, 48]]).unwrap(); }
                    2 => { graphics.show_pixels(&mut ui, shared, &pixels, &[[300, 300, 64, 64]]).unwrap(); }
                    3 => { graphics.show_buffer(&mut ui, ids[10], buffers[20 + round % 2], &[[800, 500, 64, 64]]).unwrap(); }
                    4 => for i in 0..19 { graphics.show_buffer(&mut ui, ids[i], buffers[i * 2 + round % 2], &[]).unwrap(); },
                    _ => { windows[19].1.x = 2000. + (round % 200) as f32; desk(&mut ui, &windows); }
                }
                if let Some(drawn) = graphics.render_to(&ui, screens[round % 2]).unwrap() { frames += 1; drop(drawn); }
                let took = start.elapsed();
                (cpu, worst) = (cpu + took, worst.max(took));
                while start.elapsed() < Duration::from_millis(5) { std::hint::spin_loop(); }
            }
            let allocations = mem_sys::local_alloc_count();
            let after = graphics.gpu_time().unwrap();
            println!("{name:11} {label:32} {:7.1} us CPU ({:.1} worst)  {:7.1} us GPU  {frames} frames of 300  {allocations} allocations",
                cpu.as_secs_f64() * 1e6 / 300.0, worst.as_secs_f64() * 1e6, (after.0 - before.0) * 1e6 / 300.0);
        }
        for id in ids.into_iter().chain([shared]) { graphics.remove_picture(&mut ui, id).unwrap(); }
        for id in buffers { graphics.forget_buffer(id); }
        desk(&mut ui, &[]);
        graphics.render(&ui).unwrap();
    }
}
