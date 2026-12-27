//! Pixel goldens pin kit widgets and overlays at 1x and 2x, rendered headless: the UI's layers drawn
//! by pxui_render's painter into an offscreen texture, whatever the display. Every channel is
//! checked; `RAYS_UPDATE_FIXTURES=1` rewrites the goldens.
use crate::gpu;
use crate::png;
use input::{frame, Event, Platform};
use pxui_core::geom::Rgba;
use pxui_core::ui::*;

const WIDTH: i64 = 320;
const DENSITIES: [i64; 2] = [1, 2];

fn golden_path(name: &str) -> String {
    format!("{}/../../../fixtures/pxui_core/{}", env!("CARGO_MANIFEST_DIR"), name)
}

fn frame_at(count: i64, height: i64, density: i64) -> frame::Frame {
    let mut input = input::at_time(count as f64 / 60.0);
    input.dt = 1.0 / 60.0;
    input.frame = count;
    input.tick = count;
    input.size = (WIDTH, height);
    input.pointer = (-100.0, -100.0);
    input.events = vec![Event::PointerMoved((-100.0, -100.0))];
    frame::Frame { input, pixel_scale: (density as f64, density as f64), fps: 60.0, mouse_delta: (0.0, 0.0) }
}

/// The second frame of a fresh UI with the pointer parked away from every widget, rendered at
/// `density`, and the painter's draw calls for it.
fn render(density: i64, height: i64, build: &mut dyn FnMut(&mut Ui)) -> (Vec<u8>, u64) {
    let mut ui = Ui::create(Platform::Apple, None, crate::support::golden_text());
    for count in 0..2 {
        ui.frame(&frame_at(count, height, density), build);
    }
    let rendered = gpu::render(&mut ui, (WIDTH as u32, height as u32), density as u32, [228, 139, 161, 255]);
    ui.destroy();
    rendered
}

/// Compare `pixels` with the golden at `density`; a drift names the pixels that differ.
fn check(name: &str, golden: &str, density: i64, height: i64, pixels: &[u8]) {
    let path = golden_path(&golden.replace("_2x.png", &format!("_{density}x.png")));
    let (w, h) = ((WIDTH * density) as u32, (height * density) as u32);
    if std::env::var("RAYS_UPDATE_FIXTURES").as_deref() == Ok("1") {
        std::fs::write(&path, png::encode(w, h, pixels)).expect("refresh parity golden");
    }
    let (gw, gh, g) = png::decode(&std::fs::read(&path).expect("golden"));
    assert!((gw, gh) == (w, h), "PXUI {name} parity: golden is {gw}x{gh}, render is {w}x{h}");
    // drivers round blends differently by a level (lavapipe): 2 per channel, as pxui_render's golden
    const TOLERANCE: i32 = 2;
    let mut different = 0usize;
    let mut worst = 0i32;
    let mut first = None;
    for (index, (p, q)) in g.chunks(4).zip(pixels.chunks(4)).enumerate() {
        let most = (0..4).map(|k| (p[k] as i32 - q[k] as i32).abs()).max().unwrap_or(0);
        worst = worst.max(most);
        if most > TOLERANCE {
            different += 1;
            first.get_or_insert((index as u32 % w, index as u32 / w));
        }
    }
    assert!(
        different == 0,
        "PXUI {name} drifted from its golden: {different} of {} pixels differ by more than {TOLERANCE} (largest channel difference {worst}), first at {:?}",
        g.len() / 4,
        first
    );
    println!("PXUI {name} parity at {density}x: max channel difference {worst}");
}

/// The second theme, from its file alone.
fn dusk() -> Theme {
    Theme::parse(include_str!("../../../../../assets/themes/dusk.theme"), &Theme::default()).expect("dusk.theme")
}

/// The kit panel under the dusk theme.
fn dusk_panel(ui: &mut Ui) {
    let theme = dusk();
    ui.themed(&theme, &mut |ui| new_panel(ui));
}

fn new_panel(ui: &mut Ui) {
    ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| {
        ui.label("PXUI", pxui_core::ui::Label::DEFAULT);
        ui.toggle("Animate", true);
        ui.toggle("Wire", false);
        ui.text_field("Caption", "Functional UI");
        ui.button("Quit");
    });
}

/// The floating widgets: a modal with a picker, and a context menu.
fn overlays(ui: &mut Ui) {
    ui.modal_root("modal", &pxui_core::ui::Overlay::DEFAULT.w_px(220.0).name("modal"), &mut |ui| {
        ui.label("Presets", pxui_core::ui::Label::DEFAULT);
        let rows = |_: &str| {
            vec![
                ("wall".to_owned(), "09-24".to_owned()),
                ("tower".to_owned(), "09-23".to_owned()),
                ("arch".to_owned(), "09-20".to_owned()),
                ("dome".to_owned(), "09-19".to_owned()),
            ]
        };
        { let r = ui.picker("Search presets", "Search presets", "", &pxui_core::ui::PickerOpts { limit: 3, ..pxui_core::ui::PickerOpts::default() }, (None, None, None), &mut |q: &str, out: &mut pxui_core::ui::PickRows| for (a, b) in rows(q) { out.push(pxui_types::ui::PickRow::new(&a).detail(&b)) }); (r.query.to_owned(), r.pick) };
    });
    const ITEMS: [MenuItem; 3] = [MenuItem::new("View"), MenuItem::new("Set active camera").disabled(true), MenuItem::new("Delete")];
    ui.menu("context".into(), pxui_types::geom::Point::new(12.0, 200.0), &ITEMS, &Menu::DEFAULT);
}

fn table(ui: &mut Ui) {
    let headers = ["index", "P.x", "weight", "group"];
    let cell = |row: i64, column: i64| -> String {
        if column == 0 {
            row.to_string()
        } else if column == 3 {
            if row % 2 == 0 { "1".to_owned() } else { "0".to_owned() }
        } else {
            cfmt::g((row + column) as f64 * 0.125, 6)
        }
    };
    let columns = [0, 1, 2, 3].map(|id| pxui_core::ui_lists::ColumnSpec { id, share: 0.0, w: 70.0, grip: true, sortable: false });
    let mut widths = [0, 1, 2, 3].map(|id| pxui_types::ffi::PxuiColumnWidth { id, w: 70.0, reserved: 0 });
    let (mut flags, mut anchor, mut sort) = (vec![0u8; 1_000_000], None, None);
    let at = ui.node("table-at".into(), Node::DEFAULT.at(8.0, 8.0).w(Size::Px(304.0)).h(Size::Px(280.0)));
    ui.within(&at, &mut |ui| { ui.table("table", &columns, &headers, &mut widths, &mut sort, 1_000_000, &|i| i as i64, &mut flags, &mut anchor, None, (pxui_types::ui::SelectMode::Single, false, false), 24.0, 24.0, 0, &mut |ui, r, c, _| ui.item_text(&cell(r as i64, c as i64))); });
}

fn parity(name: &str, golden: &str, height: i64, build: fn(&mut Ui)) {
    if !gpu::available() {
        return;
    }
    for density in DENSITIES {
        let (pixels, _) = render(density, height, &mut |ui| build(ui));
        check(name, golden, density, height, &pixels);
    }
}

fn gpu_parity_overlays() {
    parity("overlays", "kit_overlays_2x.png", 300, overlays);
}

fn gpu_parity_inspector_header() {
    parity("inspector header", "kit_inspector_header_2x.png", 32, |ui| {
        let actions = [HeadAction { caption: "View".into(), keycap: "V".into(), active: true, usable: true }];
        ui.inspector_header("head", Some("sop/box"), None, None, None, &actions, Some("Reset"), true,
            "Box", "8 pts · 6 prims");
    });
}

fn gpu_parity_table() {
    parity("table", "kit_table_2x.png", 300, table);
}

fn gpu_parity_panel() {
    parity("kit panel", "kit_panel_2x.png", 300, new_panel);
}

/// Restyling from data alone: the kit panel under `themes/dusk.theme` has its golden, rounded corners
/// that show the ground, a lifted shadow and a gradient button.
fn gpu_parity_dusk() {
    if !gpu::available() {
        return;
    }
    parity("dusk panel", "kit_dusk_2x.png", 300, dusk_panel);
    let (pixels, calls) = render(2, 300, &mut |ui| dusk_panel(ui));
    assert_eq!(calls, 1, "the dusk panel drew in {calls} draw calls");
    let px = |x: f32, y: f32| {
        let i = (((y * 2.0) as usize) * (WIDTH as usize * 2) + (x * 2.0) as usize) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2]]
    };
    let ground = [228, 139, 161];
    let panel = [0x1d, 0x22, 0x30];
    assert_eq!(px(120.0, 76.0), panel, "the panel's inside is not its fill");
    // the panel spans (12, 12) to (292, 136); its corner is cut by the 10-point radius
    assert!(px(12.5, 12.5) != panel, "the panel's corner is not rounded");
    assert_eq!(px(300.0, 290.0), ground, "far from the panel is not the ground");
    let shade = px(150.0, 140.0);
    assert!(shade.iter().zip(ground).all(|(s, g)| *s < g), "no shadow under the panel: {shade:?}");
    // the button's ground runs 114 to 134: a gradient from #3b82f6 down to #1d4ed8
    let (top, bottom) = (px(24.0, 115.0), px(24.0, 133.0));
    assert!(top[1] > bottom[1] + 30 && top[0] > bottom[0], "the button is not a top-to-bottom gradient: {top:?} {bottom:?}");
    println!("PXUI dusk: rounded corner, shadow and gradient endpoints {top:?} {bottom:?}");
}

/// Every fixture paints nonempty layers at 1x and 2x, without a device.
fn gpu_parity_commands() {
    let fixtures: [(&str, i64, fn(&mut Ui)); 3] = [("overlays", 300, overlays), ("table", 300, table), ("panel", 300, new_panel)];
    for density in DENSITIES {
        for (name, height, build) in fixtures.iter() {
            let mut ui = Ui::create(Platform::Apple, None, crate::support::golden_text());
            for count in 0..2 {
                ui.frame(&frame_at(count, *height, density), &mut |ui| build(ui));
            }
            let draw = ui.output().draw;
            assert!(!draw.is_empty() && draw.iter().any(|l| !l.instances.is_empty()), "{name}: no UI instances at {density}x");
            ui.destroy();
        }
    }
    println!("PXUI layers: three parity fixtures at 1x/2x");
}

/// Cached glyph lists emit the instances a walk through cosmic-text emits, byte for byte, for the
/// parity fixtures at 1x, 2x and 1.5x; a warm rebuild walks no layout.
fn glyph_lists_match_walks() {
    let fixtures: [(&str, fn(&mut Ui)); 3] = [("overlays", overlays), ("table", table), ("panel", new_panel)];
    for density in [1.0, 2.0, 1.5] {
        for (name, build) in fixtures.iter() {
            let frames = |cache: bool| {
                let mut ui = Ui::create(Platform::Apple, None, crate::support::golden_text());
                ui.text_mut().set_glyph_cache(cache);
                let mut walks = 0;
                for count in 0..3 {
                    let mut f = frame_at(count, 300, 1);
                    f.pixel_scale = (density, density);
                    walks = ui.text_mut().glyph_walks();
                    ui.frame(&f, &mut |ui| build(ui));
                }
                let walks = ui.text_mut().glyph_walks() - walks;
                let draw: Vec<Vec<pxui_core::draw::Instance>> = ui.output().draw.iter().map(|l| l.instances.clone()).collect();
                ui.destroy();
                (draw, walks)
            };
            let ((cached, warm), (walked, _)) = (frames(true), frames(false));
            assert!(cached == walked, "{name} at {density}x: cached glyph instances differ from a walk");
            assert_eq!(warm, 0, "{name} at {density}x: a warm frame walked {warm} layouts");
        }
    }
    println!("PXUI glyph lists: three fixtures at 1x, 2x and 1.5x equal a walk");
}

/// One draw call per UI layer: the kit panel, and the table, a clipped scroll list whose clips
/// ride in the instances.
fn gpu_parity_draw_calls() {
    if !gpu::available() {
        return;
    }
    for (name, build) in [("kit panel", new_panel as fn(&mut Ui)), ("table", table)] {
        let (_, calls) = render(2, 300, &mut |ui| build(ui));
        assert_eq!(calls, 1, "{name}: one layer drew in {calls} draw calls");
    }
}

/// A node patched between builds renders as a fresh build with the patched values would.
fn gpu_patch() {
    if !gpu::available() {
        return;
    }
    let chip = |text: &'static str, fill: (u8, u8, u8)| {
        move |ui: &mut Ui| -> Handle {
            let look = Look::NONE.fill(pxui_core::geom::Rgba::rgb(fill.0, fill.1, fill.2)).text(pxui_core::geom::Rgba::BLACK);
            let h = ui.node("clock".into(), Node::DEFAULT.w(Size::Px(120.0)).h(Size::Px(24.0)).at(10.0, 10.0).look(look).inset(Edges::default().l(6.0)));
            ui.text(&h, text);
            h
        }
    };
    let shot = |ui: &mut Ui| gpu::render(ui, (WIDTH as u32, 60), 2, [228, 139, 161, 255]).0;
    let built = |text: &'static str, fill| {
        let mut ui = Ui::create(Platform::Apple, None, crate::support::golden_text());
        let mut handle = None;
        for count in 0..2 {
            ui.frame(&frame_at(count, 60, 2), &mut |ui| handle = Some(chip(text, fill)(ui)));
        }
        (ui, handle.unwrap())
    };
    let (mut ui, clock) = built("12:00", (200, 40, 40));
    let before = shot(&mut ui);
    assert!(ui.patch_fill(&clock, pxui_core::geom::Rgba::rgb(40, 40, 200)) && ui.patch_text(&clock, "12:00:01"), "patch refused");
    let patched = shot(&mut ui);
    ui.destroy();
    let (mut fresh, _) = built("12:00:01", (40, 40, 200));
    let expected = shot(&mut fresh);
    fresh.destroy();
    assert!(patched != before && patched == expected, "a patched node renders unlike its fresh build");
    println!("PXUI patch: renders as its fresh build");
}

/// A kit panel in a view, kept: the same pixels as rebuilding it every frame.
fn gpu_view_kept_pixels() {
    if !gpu::available() {
        return;
    }
    let shoot = |rebuild: bool| {
        let mut ui = Ui::create(Platform::Apple, None, crate::support::golden_text());
        for count in 0..3 {
            let revision = if rebuild { count as u64 } else { 1 };
            ui.frame(&frame_at(count, 240, 2), &mut |ui| {
                ui.view("kit", revision, Size::Px(WIDTH as f32), Size::Px(240.0), &mut |ui| new_panel(ui));
            });
        }
        let pixels = gpu::render(&mut ui, (WIDTH as u32, 240), 2, [228, 139, 161, 255]).0;
        ui.destroy();
        pixels
    };
    assert!(shoot(false) == shoot(true), "a kept view renders unlike its rebuild");
    println!("PXUI view: kept renders as rebuilt");
}

/// `view_offset` moves a kept view with its table entry: the pixels of the view rebuilt at that
/// offset.
fn gpu_view_offset_pixels() {
    if !gpu::available() {
        return;
    }
    let shoot = |offset: bool| {
        let mut ui = Ui::create(Platform::Apple, None, crate::support::golden_text());
        let mut view = None;
        for count in 0..2 {
            ui.frame(&frame_at(count, 240, 2), &mut |ui| {
                let at = if offset { (0.0, 0.0) } else { (24.0, 16.0) };
                let holder = ui.node("holder".into(), Node::DEFAULT.w(Size::Px(300.0)).h(Size::Px(200.0)).at(at.0, at.1));
                let saved = ui.enter(&holder);
                view = Some(ui.view("kit", 1, Size::Px(300.0), Size::Px(200.0), &mut |ui| new_panel(ui)));
                ui.leave(saved);
            });
        }
        if offset {
            ui.view_offset(&view.unwrap(), 24.0, 16.0);
        }
        let pixels = gpu::render(&mut ui, (WIDTH as u32, 240), 2, [228, 139, 161, 255]).0;
        ui.destroy();
        pixels
    };
    assert!(shoot(true) == shoot(false), "an offset view renders unlike the view rebuilt at that offset");
    println!("PXUI view: offset renders as rebuilt there");
}

/// The painter writes what changed: nothing for an all-kept frame, one node's instances for a
/// patch (in each of its three frame copies).
fn gpu_retained_bytes() {
    if !gpu::available() {
        return;
    }
    let mut ui = Ui::create(Platform::Apple, None, crate::support::golden_text());
    let mut chip = None;
    let mut build = |ui: &mut Ui| {
        ui.view("kit", 1, Size::Px(WIDTH as f32), Size::Px(200.0), &mut |ui| new_panel(ui));
        ui.view("chip", 1, Size::Px(100.0), Size::Px(30.0), &mut |ui| {
            let look = Look::NONE.fill(pxui_core::geom::Rgba::rgb(200, 40, 40));
            chip = Some(ui.node("chip".into(), Node::DEFAULT.w(Size::Px(80.0)).h(Size::Px(20.0)).look(look)));
        });
    };
    let mut painter = gpu::painter(&mut ui);
    let size = (WIDTH as u32, 240);
    for count in 0..4 {
        ui.frame(&frame_at(count, 240, 2), &mut build);
        gpu::render_with(&mut painter, &mut ui, size, 2, [228, 139, 161, 255]);
    }
    ui.frame(&frame_at(4, 240, 2), &mut build);
    gpu::render_with(&mut painter, &mut ui, size, 2, [228, 139, 161, 255]);
    assert_eq!(painter.retained_bytes(), 0, "an all-kept frame wrote instances");
    assert!(ui.patch_fill(&chip.unwrap(), pxui_core::geom::Rgba::rgb(40, 40, 200)), "patch refused");
    for frame in 0..4 {
        gpu::render_with(&mut painter, &mut ui, size, 2, [228, 139, 161, 255]);
        let expected = if frame < 3 { 64 } else { 0 };
        assert_eq!(painter.retained_bytes(), expected, "frame {frame} after a one-instance patch");
    }
    ui.destroy();
    println!("PXUI retained: 0 bytes kept, 64 bytes per copy for a one-instance patch");
}

/// `ROUND_CLIP`: a child filling a rounded clipping node is cut at the node's corners.
fn gpu_round_clip() {
    if !gpu::available() {
        return;
    }
    let red = pxui_core::geom::Rgba::rgb(220, 20, 20);
    let (pixels, _) = render(1, 80, &mut |ui| {
        let clip = ui.node("clip".into(), Node::DEFAULT.flags(Flags::CLIP | Flags::ROUND_CLIP).w(Size::Px(100.0)).h(Size::Px(60.0)).at(10.0, 10.0).look(Look::NONE.radii([16.0; 4])));
        ui.within(&clip, &mut |ui| {
            ui.node("fill".into(), Node::DEFAULT.w(Size::Grow).h(Size::Grow).look(Look::NONE.fill(red)));
        });
    });
    let at = |x: usize, y: usize| &pixels[(y * WIDTH as usize + x) * 4..][..3];
    assert_eq!(at(60, 40), &[220, 20, 20], "the middle is the child's");
    assert_eq!(at(11, 11), &[228, 139, 161], "the corner is cut");
    assert_eq!(at(108, 68), &[228, 139, 161], "the far corner is cut");
    assert_eq!(at(60, 11), &[220, 20, 20], "the straight edge is not");
    println!("PXUI round clip: corners cut");
}

/// One draw call per layer for a frame of every new widget (the menu bar open and the toasts up:
/// overlays in the base layer, clips in the instances).
fn gpu_widgets_draw_calls() {
    if !gpu::available() {
        return;
    }
    use crate::widgets::{all, S, H, W};
    let mut s = S::new();
    s.toasts = 2;
    let mut ui = Ui::create(Platform::Apple, None, crate::support::golden_text());
    let at = |count: i64, events: Vec<Event>| {
        let mut f = frame_at(count, H, 2);
        f.input.size = (W, H);
        f.input.events = events;
        f
    };
    let file = (20.0, 12.0);
    for (count, events) in [(0, vec![]), (1, vec![]), (2, vec![Event::PointerMoved(file)]), (3, vec![Event::PointerPressed(input::MouseButton::LeftButton, file)]), (4, vec![Event::PointerReleased(input::MouseButton::LeftButton, file)]), (5, vec![])] {
        ui.frame(&at(count, events), &mut |ui| all(ui, &mut s));
    }
    let layers = ui.output().draw.len() as u64;
    let (pixels, calls) = gpu::render(&mut ui, (W as u32, H as u32), 2, [228, 139, 161, 255]);
    assert!(calls == layers, "{layers} layers drew in {calls} draw calls");
    assert!(pixels.chunks(4).any(|p| p[..3] != [228, 139, 161]), "nothing drawn");
    ui.destroy();
    println!("PXUI widgets: {layers} layers, {calls} draw calls");
}

fn gpu_focused_text_field_ime_pixels() {
    if !gpu::available() { return; }
    for density in DENSITIES {
        let mut ui = crate::support::new_ui(Some(11));
        let mut build = |ui: &mut Ui| {
            ui.panel("editor", &pxui_core::ui::Overlay::DEFAULT.name("editor"), &mut |ui| {
                assert!(ui.text_field("Caption", "café track 10").is_none());
            });
        };
        ui.frame(&frame_at(0, 80, density), &mut build);
        let mut frame = frame_at(1, 80, density);
        frame.input.events = vec![Event::KeyPressed(input::Key::Tab)];
        ui.frame(&frame, &mut build);
        assert!(ui.text_input_focused());
        let (plain, plain_calls) = gpu::render(&mut ui, (WIDTH as u32, 80), density as u32, [228, 139, 161, 255]);
        assert_eq!(plain_calls, ui.output().draw.len() as u64);
        frame.input.events = vec![Event::KeyPressed(input::Key::Shift), Event::KeyPressed(input::Key::ArrowLeft),
            Event::KeyReleased(input::Key::Shift), Event::TextEditing { text: "é".into(), start: 0, length: 1 }];
        ui.frame(&frame, &mut build);
        let (composing, calls) = gpu::render(&mut ui, (WIDTH as u32, 80), density as u32, [228, 139, 161, 255]);
        assert_eq!(calls, plain_calls);
        assert_ne!(composing, plain, "selection and IME composition must change actual pixels");
        frame.input.events.clear();
        frame.input.t += 1.0 / 60.0;
        ui.frame(&frame, &mut build);
        let (warm, calls) = gpu::render(&mut ui, (WIDTH as u32, 80), density as u32, [228, 139, 161, 255]);
        assert_eq!(calls, plain_calls);
        assert_eq!(warm, composing, "borrowed text and composition must survive the next frame");
        assert!(ui.output().platform.ime.is_some());
        ui.destroy();
    }
}

/// Plain-node loops follow their kept owner, including clipping and opacity, without rebuilding.
fn gpu_plain_keyframe_cached_owner_visibility() {
    if !gpu::available() { return; }
    for density in [1, 2] {
        let mut ui = Ui::create(Platform::Apple, None, crate::support::golden_text());
        let mut painter = gpu::painter(&mut ui);
        let builds = std::cell::Cell::new(0);
        for tick in 0..18 {
            let (offset, opacity) = [(-30.0, 1.0), (0.0, 1.0), (30.0, 1.0), (60.0, 1.0), (0.0, 0.0), (0.0, 1.0)][tick % 6];
            let frame = frame_at(tick as i64, 80, density);
            mem_sys::local_reset();
            ui.frame(&frame, &mut |ui| {
                let clip = ui.node("clip".into(), Node::DEFAULT.flags(Flags::CLIP).w(Size::Px(100.0)).h(Size::Px(40.0)).at(10.0, 10.0));
                ui.within(&clip, &mut |ui| {
                    let cached = ui.view("cached", 1, Size::Grow, Size::Px(20.0), &mut |ui| {
                        builds.set(builds.get() + 1);
                        let fill = ui.node("fill".into(), Node::DEFAULT.w(Size::Grow).h(Size::Grow).look(Look::NONE.fill(pxui_core::geom::Rgba::rgb(220, 20, 20))));
                        let curve = Curve::Bezier { duration: 1.0, points: [0.0, 0.0, 1.0, 1.0] };
                        ui.animate_keys(&fill, &[Keyframe::opacity(0.0, 1.0).curve(curve), Keyframe::opacity(1.0, 1.0).curve(curve)], &Keyframes::DEFAULT.repeat(Repeat::Forever));
                    });
                    ui.node_mut(&cached).at = Some((0.0, offset)).into();
                    ui.view_opacity(&cached, opacity);
                });
            });
            if tick >= 6 { assert_eq!(mem_sys::local_alloc_count(), 0, "warm loop visibility at {density}x, tick {tick}"); }
            let scheduled = ui.repaint_at();
            let visible = opacity > 0.0 && offset > -20.0 && offset < 40.0;
            assert_eq!(scheduled.is_some(), visible, "cached child loop visibility at tick {tick}");
            if let Some(deadline) = scheduled {
                assert!(deadline <= frame.input.t + 1.0 / 30.0 + 1e-9, "a visible cached loop has a tick in the next 30 Hz interval");
                assert!(ui.wants_frame(&[], deadline));
            }
            let pixels = gpu::render_with(&mut painter, &mut ui, (WIDTH as u32, 80), density as u32, [228, 139, 161, 255]);
            for y in 0..80 * density as usize {
                for x in 0..WIDTH as usize * density as usize {
                    let (lx, ly) = ((x as f32 + 0.5) / density as f32, (y as f32 + 0.5) / density as f32);
                    let inside = opacity > 0.0 && (10.0..110.0).contains(&lx) && (10.0..50.0).contains(&ly) && (10.0 + offset..30.0 + offset).contains(&ly);
                    let at = (y * WIDTH as usize * density as usize + x) * 4;
                    assert_eq!(&pixels[at..at + 4], if inside { &[220, 20, 20, 255] } else { &[228, 139, 161, 255] }, "density={density}, tick={tick}, pixel=({x},{y})");
                }
            }
        }
        assert_eq!(builds.get(), 1, "cached child animation must not rebuild its body");
        ui.destroy();
    }
}

fn gpu_grayscale_glyph_coverage() {
    if !gpu::available() { return; }
    use pxui_core::{geom::Rgba, text::{PRAGMASEVKA, Style, Text}};

    let mut ui = Ui::create(Platform::Apple, None, Text::new(&[PRAGMASEVKA]));
    // Coverage of the Pragmasevka Regular H at 2x: the bare outline (Chrome's specimen), and CoreText's black and white ink on macOS 27.
    let mut tick = 0;
    for (size, bare, black, white) in [(12.0, 19_720_u32, 22_773_u32, 26_267_u32), (14.0, 26_854, 30_935, 34_473)] {
        for weight in [1.0, 0.0] {
            ui.set_text_weight(weight);
            let style = Style { size, ..Style::default() };
            let mut render = |ink, background| {
                ui.frame(&frame_at(tick, 32, 2), &mut |ui| {
                    let canvas = ui.node("specimen".into(), Node::DEFAULT.w(Size::Px(32.0)).h(Size::Px(32.0)));
                    ui.draw(&canvas, move |paint, _| {
                        paint.text_styled((4.0, 4.0), &style, 0.0, Some(ink), "H");
                    });
                });
                tick += 1;
                gpu::render(&mut ui, (WIDTH as u32, 32), 2, [background, background, background, 255]).0
            };
            let white_on_black = render(Rgba::WHITE, 0);
            let black_on_white = render(Rgba::BLACK, 255);
            let light: u32 = white_on_black.chunks_exact(4).map(|p| u32::from(p[1])).sum();
            let dark: u32 = black_on_white.chunks_exact(4).map(|p| 255 - u32::from(p[1])).sum();
            // A single light letter is up to 5 % off; a line is within 3 % (docs/text-weight.md).
            let (black, white, within) = if weight == 0.0 { (bare, bare, 100) } else { (black, white, 18) };
            assert!(dark.abs_diff(black) <= black / within, "black Pragmasevka {size}pt at weight {weight}: {dark}, not {black}");
            assert!(light.abs_diff(white) <= white / within, "white Pragmasevka {size}pt at weight {weight}: {light}, not {white}");
        }
    }
    ui.destroy();
}

/// `PXUI_BENCH=1 RAYS_SLOW=1 cargo t -p pxui_core gpu_text_cost` measures the time to draw and read
/// back a screen of grayscale text (minimum and median of 200 frames). Off by default.
fn gpu_text_cost() {
    if std::env::var_os("PXUI_BENCH").is_none() {
        return;
    }
    let mut ui = Ui::create(Platform::Apple, None, crate::support::golden_text());
    let mut build = |ui: &mut Ui| {
        for _ in 0..12 {
            ui.label("The quick brown fox jumps over the lazy dog 0123456789 -- pack my box", pxui_core::ui::Label::DEFAULT);
        }
    };
    for count in 0..2 {
        ui.frame(&frame_at(count, 240, 2), &mut build);
    }
    let quads = ui.output().draw.iter().flat_map(|l| l.instances.iter()).filter(|i| i.kind == pxui_core::draw::kind::MASK).count();
    let mut painter = gpu::painter(&mut ui);
    let mut times = Vec::new();
    for _ in 0..210 {
        let start = std::time::Instant::now();
        gpu::render_with(&mut painter, &mut ui, (WIDTH as u32, 240), 2, [0, 0, 0, 255]);
        times.push(start.elapsed().as_secs_f64() * 1e3);
    }
    times.drain(..10);
    times.sort_by(f64::total_cmp);
    eprintln!("PXUI_BENCH gpu text: {quads} glyph quads, min {:.3} ms, median {:.3} ms", times[0], times[times.len() / 2]);
    ui.destroy();
}

/// Recolouring retains a row while the fresh strips on either side change size.
fn gpu_rebuilt_view_preserves_spare_on_both_sides() {
    retained_gap_replay(false);
}

/// An ordinary scroll still packs a newly visible row and its fresh lead-in.
fn gpu_newly_visible_view_preserves_leading_room() {
    retained_gap_replay(true);
}

fn retained_gap_replay(scroll: bool) {
    if !gpu::available() { return; }
    let mut ui = crate::support::new_ui(None);
    let mut reference = crate::support::new_ui(None);
    let mut painter = gpu::painter(&mut ui);
    let mut full = gpu::painter(&mut reference);
    let mut settled = 0;
    let mut previous = Vec::new();
    for tick in 0..16 {
        let frame = frame_at(tick, 80, 1);
        let dark = (tick + 1) / 2 % 2 != 0;
        let fresh = tick % 2 == 0;
        let mut theme = Theme::default();
        theme.tokens.accent = if dark && !scroll { Rgba::rgb(20, 90, 160) } else { Rgba::rgb(160, 90, 20) };
        let build = |ui: &mut Ui, force| {
            let ink = ui.tokens().accent;
            let paint = |ui: &mut Ui, key, count, y, color| {
                let tile = ui.node_ref(key, &Node::DEFAULT.at(0.0, y).w(Size::Px(120.0)).h(Size::Px(20.0)));
                ui.canvas(&tile, move |p, r| {
                    for i in 0..count {
                        p.fill(r.x + 2.0 * i as f32, r.y, 6.0, r.h, color);
                    }
                });
            };
            let static_rev = if force { tick as u64 } else { 0 };
            ui.view("left", static_rev, Size::Px(120.0), Size::Px(16.0), &mut |ui| {
                ui.retain_palette_paint();
                paint(ui, "left-ink", 2, 0.0, Rgba::WHITE);
            });
            let wider_before = if scroll { tick >= 2 } else { !fresh && !dark };
            paint(ui, "before", if wider_before { 35 } else { 1 }, 16.0, ink);
            if !scroll || tick != 0 {
                ui.view("row", if scroll { static_rev } else { (tick / 2) as u64 + static_rev }, Size::Px(120.0), Size::Px(20.0), &mut |ui| {
                    ui.retain_palette_paint();
                    paint(ui, "row-ink", 34, 0.0, Rgba::WHITE);
                });
            }
            let wider_after = !scroll && !fresh && dark;
            paint(ui, "after", if wider_after { 35 } else { 1 }, 30.0, Rgba::rgb(20, 30, 200));
            ui.view("right", static_rev, Size::Px(120.0), Size::Px(16.0), &mut |ui| {
                ui.retain_palette_paint();
                paint(ui, "right-ink", 2, 0.0, Rgba::WHITE);
            });
        };
        mem_sys::local_reset();
        ui.set_theme_with_palette(&theme, false, None, false);
        ui.frame(&frame, &mut |ui| build(ui, false));
        if tick >= if scroll { 3 } else { 4 } {
            assert_eq!(mem_sys::local_alloc_count(), 0, "tick {tick}");
            assert_eq!(ui.layer_rewrites().1, settled, "tick {tick}");
        } else {
            settled = ui.layer_rewrites().1;
        }
        reference.set_theme_with_palette(&theme, false, None, false);
        reference.frame(&frame, &mut |ui| build(ui, true));
        let damage = *ui.output().damage;
        let ground = [0, 0, 0, 255];
        let pixels = gpu::render_with(&mut painter, &mut ui, (WIDTH as u32, 80), 1, ground);
        let rebuilt = gpu::render_with(&mut full, &mut reference, (WIDTH as u32, 80), 1, ground);
        assert!(pixels == rebuilt, "tick {tick}: retained paint differs from full rebuild");
        for (i, (old, new)) in previous.chunks_exact(4).zip(pixels.chunks_exact(4)).enumerate() {
            if old != new {
                let (x, y) = (i % WIDTH as usize, i / WIDTH as usize);
                assert!(damage.covers(Rect::new(x as f32, y as f32, 1.0, 1.0)), "tick {tick}: no damage at ({x}, {y})");
            }
        }
        previous = pixels;
    }
    ui.destroy();
    reference.destroy();
}

/// Exercise retained painter storage when a wider release frame follows gap changes.
fn gpu_retained_release_uses_buffer_reserved_at_growth() {
    if !gpu::available() { return; }
    let mut ui = crate::support::new_ui(None);
    let mut painter = gpu::painter(&mut ui);
    for (tick, (gap, tail)) in [(0, 30), (10, 30), (53, 0), (53, 0), (140, 0), (140, 0)].into_iter().enumerate() {
        let frame = frame_at(tick as i64, 80, 1);
        let paint = |ui: &mut Ui, key, count, y| {
            let node = ui.node_ref(key, &Node::DEFAULT.at(0.0, y).w(Size::Px(300.0)).h(Size::Px(10.0)));
            ui.canvas(&node, move |p, r| {
                for i in 0..count {
                    p.fill(r.x + 2.0 * i as f32, r.y, 3.0, r.h, Rgba::WHITE);
                }
            });
        };
        ui.frame(&frame, &mut |ui| {
            ui.view("left", 0, Size::Px(300.0), Size::Px(16.0), &mut |ui| paint(ui, "left", 40, 0.0));
            paint(ui, "gap", gap, 14.0);
            ui.view("middle", 0, Size::Px(300.0), Size::Px(16.0), &mut |ui| paint(ui, "middle", 40, 0.0));
            ui.view("right", 0, Size::Px(300.0), Size::Px(16.0), &mut |ui| paint(ui, "right", 1, 0.0));
            paint(ui, "tail", tail, 32.0);
        });
        let (_, allocs) = gpu::render_with_count(&mut painter, &mut ui, (WIDTH as u32, 80), 1, [0, 0, 0, 255]);
        if tick >= 4 {
            assert_eq!(allocs, 0, "release frame {tick}: retained draw grew storage");
        }
    }
    ui.destroy();
}

pub const CASES: &[(&str, fn())] = &[
    ("gpu_retained_release_uses_buffer_reserved_at_growth", gpu_retained_release_uses_buffer_reserved_at_growth),
    ("gpu_rebuilt_view_preserves_spare_on_both_sides", gpu_rebuilt_view_preserves_spare_on_both_sides),
    ("gpu_newly_visible_view_preserves_leading_room", gpu_newly_visible_view_preserves_leading_room),
    ("gpu_grayscale_glyph_coverage", gpu_grayscale_glyph_coverage),
    ("gpu_text_cost", gpu_text_cost),
    ("gpu_plain_keyframe_cached_owner_visibility", gpu_plain_keyframe_cached_owner_visibility),
    ("gpu_focused_text_field_ime_pixels", gpu_focused_text_field_ime_pixels),
    ("gpu_widgets_draw_calls", gpu_widgets_draw_calls),
    ("gpu_round_clip", gpu_round_clip),
    ("gpu_patch", gpu_patch),
    ("gpu_view_kept_pixels", gpu_view_kept_pixels),
    ("gpu_view_offset_pixels", gpu_view_offset_pixels),
    ("gpu_retained_bytes", gpu_retained_bytes),
    ("gpu_parity_commands", gpu_parity_commands),
    ("glyph_lists_match_walks", glyph_lists_match_walks),
    ("gpu_parity_draw_calls", gpu_parity_draw_calls),
    ("gpu_parity_overlays", gpu_parity_overlays),
    ("gpu_parity_inspector_header", gpu_parity_inspector_header),
    ("gpu_parity_table", gpu_parity_table),
    ("gpu_parity_panel", gpu_parity_panel),
    ("gpu_parity_dusk", gpu_parity_dusk),
];
