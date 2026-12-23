//! Linux gallery main loop through pxui_host.
#[path = "../../t/png.rs"]
#[allow(dead_code)]
mod png;
use input::{Event as HostEvent, Key};
use pxui::Ui;
use pxui_gallery::gpu;
use pxui_gallery::*;
use pxui_gallery::bodies_page::{self, BodiesPage};
use pxui_host::{Accessibility, Events, Graphics, Platform, Window};
use std::time::Instant;

const WINDOW_W: i64 = 1280;
const WINDOW_H: i64 = 800;

fn env(name: &str) -> Option<String> { std::env::var(name).ok().filter(|v| !v.is_empty()) }

fn load_theme(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| { eprintln!("pxui_gallery: {path}: {e}"); String::new() })
}

fn modified(path: &str) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn apply_theme(ui: &mut Ui, s: &Gallery, dusk: &mut String, path: &str) {
    let mut install = |source: &str| {
        let mut theme = pxui::ThemeHandle::parse(source).map_err(|error| error.to_string())?;
        theme.density(if s.compact { 0.84 } else { 1.0 });
        theme.reduced_motion(s.reduced);
        ui.set_theme(&theme).map_err(|error| format!("{error}: {}", ui.last_error()))
    };
    if let Err(error) = install(if s.dusk { dusk } else { "" }) {
        eprintln!("pxui_gallery: {path}: {error}");
        dusk.clear();
        if let Err(error) = install("") {
            eprintln!("pxui_gallery: default theme failed ({error})");
        }
    }
}

pub fn run() {
    let entered = Instant::now();
    if env("PXUI_GALLERY_NOOP").is_some() { return; }
    let shot = env("PXUI_GALLERY_SHOT");
    let hidden = env("PXUI_GALLERY_HIDDEN").is_some();
    let exit_after = env("PXUI_GALLERY_EXIT_AFTER").and_then(|v| v.parse::<f64>().ok());
    let count = env("PXUI_GALLERY_COUNT").is_some();
    let label_only = env("PXUI_GALLERY_LABEL").is_some();
    let theme_path = env("PXUI_GALLERY_THEME").unwrap_or_else(|| format!("{}/../../assets/themes/dusk.theme", env!("CARGO_MANIFEST_DIR")));
    let mut dusk = load_theme(&theme_path);
    let mut theme_stamp = modified(&theme_path);
    let mut next_theme_poll = 0.0;
    let mut s = Gallery::new();
    let bodies_mode = env("PXUI_GALLERY_PAGE").as_deref() == Some("bodies");
    let mut bodies = BodiesPage::new(true);
    s.page = env("PXUI_GALLERY_PAGE").and_then(|v| v.parse().ok()).unwrap_or(0) % PAGES.len();
    s.dusk = env("PXUI_GALLERY_DUSK").is_some();
    (s.rtl, s.compact, s.host_dirty) = (env("PXUI_GALLERY_RTL").is_some(), env("PXUI_GALLERY_COMPACT").is_some(), true);
    let window_t = Instant::now();
    let mut win = match Window::open_with("PXUI gallery", WINDOW_W, WINDOW_H, true, hidden, true) {
        Ok(w) => w,
        Err(e) => { eprintln!("pxui_gallery: no window: {e}"); std::process::exit(1) }
    };
    let window_ms = window_t.elapsed().as_secs_f64() * 1e3;
    let mut ui = Ui::new(&pxui::UiDesc::new(pxui::Platform::Other)).expect("gallery Ui");
    let mut graphics = Graphics::open(&mut win, &mut ui).unwrap_or_else(|e| { eprintln!("pxui_gallery: no GPU: {e}"); std::process::exit(1) });
    if bodies_mode {
        bodies_page::register(&mut ui).unwrap_or_else(|e| { eprintln!("pxui_gallery: bodies: {e}"); std::process::exit(1) });
        s.dusk = true;
        let mut text = bodies.theme_text(&dusk);
        apply_theme(&mut ui, &s, &mut text, &theme_path);
    } else {
        apply_theme(&mut ui, &s, &mut dusk, &theme_path);
    }
    // A hidden window has no surface: its frames are drawn into the canvas, as on macOS, and the canvas is all there is to draw into.
    if hidden { graphics.set_no_layers(&mut ui, true); }
    ui.set_promotion(!hidden && std::env::var_os("PXUI_NO_LAYERS").as_deref() != Some(std::ffi::OsStr::new("1")));
    s.image = Some(graphics.image_rgba8(100, 60, &gpu::test_card(100, 60)).unwrap_or_else(|e| { eprintln!("pxui_gallery: {e}"); std::process::exit(1) }));
    bodies.art = s.image;
    let mut platform = Platform::default();
    let mut encoded = Events::default();
    let mut a11y = Accessibility::open(&mut win).ok();
    ui.set_a11y(a11y.is_some());
    let mut events: Vec<HostEvent> = Vec::with_capacity(256);
    let mut frame = input::frame::Frame { input: input::at_time(0.0), pixel_scale: (1.0, 1.0), fps: 60.0, mouse_delta: (0.0, 0.0) };
    frame.input.keys.reserve(8);
    frame.input.buttons.reserve(4);
    let (mut frames, mut draws, mut settled) = (0u64, 0u64, 0u64);
    let (mut calls_at_settle, mut calls_idle) = (None, 0u64);
    let mut drawn_revision = u64::MAX;
    let mut repaint: Option<f64> = None;
    let mut last = 0.0;
    let mut cost = Cost::default();
    let mut text = String::with_capacity(160);
    let mut force = true;
    let mut deferred = false;
    let started = Instant::now();
    mem_sys::local_reset();
    loop {
        events.clear();
        if !win.pump(&mut events) { break; }
        platform.pump(&mut win, &mut events).unwrap_or_else(|e| { eprintln!("pxui_gallery: {e}"); std::process::exit(1) });
        let now = win.time();
        if now > 0.5 { calls_at_settle.get_or_insert_with(|| ui.library_calls()); }
        if now >= next_theme_poll {
            next_theme_poll = now + 1.0;
            let stamp = modified(&theme_path);
            if stamp != theme_stamp {
                theme_stamp = stamp;
                s.reload = true;
            }
        }
        if s.reload {
            s.reload = false;
            dusk = load_theme(&theme_path);
            if s.dusk { s.host_dirty = true; }
            s.toast("Theme file reloaded");
            force = true;
        }
        if s.host_dirty {
            if bodies_mode {
                let mut text = bodies.theme_text(&dusk);
                apply_theme(&mut ui, &s, &mut text, &theme_path);
            } else {
                apply_theme(&mut ui, &s, &mut dusk, &theme_path);
            }
            ui.set_dir(s.rtl);
            (s.page_rev, s.chrome_rev, s.host_dirty, force) = (s.page_rev + 1, s.chrome_rev + 1, false, true);
        }
        if graphics.surface_changed(&win) { force = true; }
        if let Some(bridge) = a11y.as_mut() {
            bridge.frame(&mut ui, 1);
        }
        let raw = encoded.encode(&events);
        let invited = hidden || win.frame_ready();
        let due = (!deferred || invited) && repaint.is_some_and(|at| now >= at);
        let stepped = due && !force && raw.is_empty() && !ui.promoted().is_empty() && ui.step(now);
        if stepped {
            repaint = ui.repaint_at();
            frames += 1;
            if started.elapsed().as_secs_f64() > 0.5 { settled += 1; }
        }
        let built = !stepped && (force || !raw.is_empty() || due);
        if built {
            force = false;
            if ui.output().platform.paste != 0 { let _ = win.request_paste(); }
            let f = &mut frame.input;
            for e in &events {
                match e {
                    HostEvent::PointerMoved(p) => f.pointer = *p,
                    HostEvent::PointerPressed(b, _) if !f.buttons.contains(b) => f.buttons.push(*b),
                    HostEvent::PointerReleased(b, _) => f.buttons.retain(|x| x != b),
                    HostEvent::KeyPressed(k @ (Key::Shift | Key::Ctrl | Key::Alt | Key::Meta)) if !f.keys.contains(k) => f.keys.push(*k),
                    HostEvent::KeyReleased(k) => f.keys.retain(|x| x != k),
                    HostEvent::FocusLost => { f.keys.clear(); f.buttons.clear(); }
                    _ => {}
                }
            }
            (f.t, f.dt, f.frame, f.tick) = (now, now - last, frames as i64, frames as i64);
            f.size = win.extent().logical;
            f.events = std::mem::take(&mut events);
            frame.pixel_scale = (win.scale(), win.scale());
            last = now;
            let wire = encoded.encode(&f.events);
            let input = pxui::FrameIn::new(f.size.0 as f32, f.size.1 as f32).scale(frame.pixel_scale.0 as f32).time(f.t).events(wire);
            let a0 = mem_sys::local_alloc_count();
            let t0 = Instant::now();
            if let Err(code) = ui.frame(&input, &mut |ui: &mut Ui| if label_only { ui.label("PXUI", pxui::Label::DEFAULT); } else if bodies_mode { bodies_page::page(ui, &mut bodies) } else { app(ui, &mut s) }).map(|_| ()) {
                eprintln!("pxui_gallery: frame failed ({code}): {}", ui.last_error());
                std::process::exit(1);
            }
            cost.us = t0.elapsed().as_secs_f64() * 1e6;
            if std::mem::take(&mut bodies.dirty) { s.host_dirty = true; }
            cost.allocs = Some(mem_sys::local_alloc_count() - a0);
            events = std::mem::take(&mut frame.input.events);
            let output = ui.output();
            (cost.nodes, cost.views, cost.laid_out) = (output.built_nodes as usize, output.rebuilt_views as usize, output.arranged_nodes as usize);
            repaint = ui.repaint_at();
            frames += 1;
            cost.frames = frames;
            if started.elapsed().as_secs_f64() > 0.5 { settled += 1; }
            platform.apply(&mut win, &ui).unwrap_or_else(|e| { eprintln!("pxui_gallery: {e}"); std::process::exit(1) });
            readout(&mut text, &cost);
            if let Some(h) = s.readout { ui.patch_text(&h, &text); }
            if s.quit { break; }
        }
        let animating = s.page == 1 && !s.reduced;
        if animating {
            for h in &s.busy { ui.busy_step(h, now); }
        }
        let wanted = (built || stepped || animating || deferred) && ui.draw_revision() != drawn_revision;
        if wanted && (built || stepped || animating) && invited && if hidden { graphics.render(&ui) } else { graphics.draw(&mut win, &ui, None) }.unwrap_or(false) {
            drawn_revision = ui.draw_revision();
            deferred = false;
            draws += 1;
            if label_only && draws == 1 { println!("pxui_gallery: first-frame {:.3}", entered.elapsed().as_secs_f64() * 1e3 - window_ms); }
            if let Some(path) = shot.as_deref().filter(|_| draws >= 3) {
                let (w, h, pixels) = graphics.screenshot(&mut win, &ui).unwrap_or_else(|e| { eprintln!("pxui_gallery: {e}"); std::process::exit(1) });
                if let Err(e) = std::fs::write(path, png::encode(w, h, &pixels)) { eprintln!("pxui_gallery: {path}: {e}"); }
                break;
            }
        } else if wanted {
            deferred = true;
        }
        if exit_after.is_some_and(|secs| now >= secs) { break; }
        let mut wake = if deferred && !invited { next_theme_poll } else { repaint.unwrap_or(f64::INFINITY).min(next_theme_poll) };
        if animating || (deferred && invited) { wake = wake.min(now + 1.0 / 60.0); }
        if shot.is_some() && draws < 3 { (wake, force) = (now, true); }
        if let Some(secs) = exit_after { wake = wake.min(secs); }
        if wake > win.time() { win.wait(wake.is_finite().then_some(wake)); }
    }
    if let Some(at) = calls_at_settle { calls_idle = ui.library_calls() - at; }
    if count { println!("pxui_gallery: frames {frames} draws {draws} settled {settled} idle_calls {calls_idle}"); }
    (s.image, bodies.art) = (None, None);
    let _ = graphics.close();
}
