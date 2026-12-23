//! Gallery through pxui_host on Linux: 182 frames, zero allocations from frame 82.
#[path = "../../t/run.rs"]
mod run;

#[cfg(target_os = "linux")]
fn linux_gallery_host_spike() {
    use pxui_host::{Events, Graphics, Platform, Window};
    use pxui::{FrameIn, Ui};
    use pxui_gallery::{app, Gallery};
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        println!("RAYS_TEST_SKIP: pxui_gallery linux host spike: no compositor");
        return;
    }
    mem_sys::set_peer(pxui::library_counter);
    const FONT: &[u8] = include_bytes!("../../../assets/fonts/Pragmasevka-Regular.ttf");
    let mut window = Window::open_with("PXUI gallery host spike", 640, 480, true, true, true).unwrap();
    let mut platform = Platform::default();
    let mut encoded = Events::default();
    let mut events = Vec::with_capacity(64);
    let mut ui = Ui::new(&pxui::UiDesc::new(pxui::Platform::Other).static_fonts(&[pxui::FontData(FONT)])).unwrap();
    let mut graphics = Graphics::open(&mut window, &mut ui).unwrap();
    let mut gallery = Gallery::new();
    gallery.dusk = true;
    let theme_path = format!("{}/../../assets/themes/dusk.theme", env!("CARGO_MANIFEST_DIR"));
    let theme = std::fs::read_to_string(&theme_path).unwrap_or_default();
    ui.set_theme(&pxui::ThemeHandle::parse(&theme).unwrap()).unwrap();
    let card = pxui_gallery::gpu::test_card(100, 60);
    gallery.image = Some(graphics.image_rgba8(100, 60, &card).unwrap());
    for frames in 0..182usize {
        events.clear();
        assert!(window.pump(&mut events));
        platform.pump(&mut window, &mut events).unwrap();
        let raw = encoded.encode(&events);
        mem_sys::local_reset();
        let time = frames as f64 / 60.0;
        let extent = window.extent();
        ui.frame(
            &FrameIn::new(extent.logical.0 as f32, extent.logical.1 as f32)
                .scale(window.scale() as f32)
                .time(time)
                .events(raw),
            &mut |ui: &mut Ui| app(ui, &mut gallery),
        ).unwrap();
        let built = mem_sys::local_alloc_count();
        platform.apply(&mut window, &ui).unwrap();
        let output = mem_sys::local_alloc_count();
        graphics.draw_forced(&mut window, &ui, None).unwrap();
        let allocations = mem_sys::local_alloc_count();
        if frames >= 82 && allocations != 0 {
            panic!("frame {frames} allocated {allocations} (build={built} output={output})");
        }
        if frames == 82 { println!("PXUI_LINUX_MEASURED_BEGIN frames=82"); }
        if window.time() < time { window.wait(Some(time)); }
    }
    drop(graphics);
    window.destroy().unwrap();
    println!("PXUI_LINUX_SPIKE_OK frames=182 measured=100 warm_rust_allocs=0");
}

fn main() {
    run::run(&[
        #[cfg(target_os = "linux")]
        ("linux_gallery_host_spike", linux_gallery_host_spike),
    ]);
}
