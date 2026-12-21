//! The PXUI kit gallery as a native window app. `PXUI_GALLERY_PAGE=n` and
//! `PXUI_GALLERY_DUSK=1` choose the starting page and theme; the other switches and headless
//! screenshot controls are listed in the gallery README.
#[path = "../../t/png.rs"]
#[allow(dead_code)]
mod png;

use input::{Event as HostEvent, Key};
use ogpu_core::backend::{self as be, AcquireResult, ColorAttachment, RenderTarget, Surface};
use ogpu_core::render_pass::{Load, Store};
use ogpu_core::surface::{Configuration, Format, PresentMode};
use pxui::{Renderer, Ui};
use pxui_gallery::gpu::{self, fail, Gpu};
use pxui_gallery::*;
use pxui_gallery::bodies_page::{self, BodiesPage};
use pxui_types::{Event, Str};
use std::time::Instant;

const PRAGMASEVKA: &[u8] = include_bytes!("../../../assets/fonts/Pragmasevka-Regular.ttf");

#[cfg(any(target_os = "macos", windows))]
mod host {
    pub use pxui_sdl::{Extent, Window};
    use pxui_sdl::CursorShape;

    pub fn open(w: i64, h: i64, hidden: bool) -> Result<Window, String> {
        Window::open_with("PXUI gallery", w, h, true, hidden, true)
    }
    pub fn wait(win: &mut Window, deadline: Option<f64>) { win.wait(deadline); }
    /// SDL paces through the swapchain: every frame is invited.
    pub fn frame_ready(_: &Window) -> bool { true }
    pub fn request_frame(_: &mut Window) {}
    pub fn cursor(win: &mut Window, c: Option<u32>) {
        let shape = match c { Some(1) => CursorShape::HorizontalResize, Some(2) => CursorShape::VerticalResize, Some(3) => CursorShape::Text, _ => CursorShape::Default };
        let _ = win.set_cursor(shape);
    }
    pub fn clipboard(_: &mut Window, text: &str) { let _ = pxui_sdl::clipboard_set_text(text); }
    pub fn paste(_: &mut Window, events: &mut Vec<input::Event>) {
        events.insert(0, input::Event::Paste(pxui_sdl::clipboard_get_text().unwrap_or_default()));
    }
    pub fn background(win: &mut Window, c: (f64, f64, f64)) { let _ = win.set_background(c); }
    pub fn set_menu_bar(menus: &[pxui::MenuBarMenu<'_>]) {
        let mut flat = 0i64;
        let native: Vec<pxui_sdl::NativeMenu> = menus.iter().map(|menu| pxui_sdl::NativeMenu {
            title: menu.title().to_owned(),
            items: menu.items().iter().map(|item| {
                let id = item.id.unwrap_or(flat);
                flat += 1;
                pxui_sdl::NativeMenuItem {
                    title: item.text.to_owned(),
                    shortcut: item.shortcut.to_owned(),
                    id,
                    enabled: item.enabled,
                    checked: item.checked == Some(true) || item.selected,
                    separator: item.text.is_empty(),
                    submenu: Vec::new(),
                }
            }).collect(),
        }).collect();
        let _ = pxui_sdl::set_menu_bar(&native);
    }
    pub fn open_url(url: &str) -> Result<(), String> { pxui_sdl::open_url(url) }
    pub fn post_notification(id: &str, title: &str, body: &str, url: Option<&str>) -> Result<(), String> {
        pxui_sdl::post_notification(id, title, body, url)
    }

    use pxui_types::ffi::{A11yAction, A11yTree};
    pub struct A11y;
    pub fn a11y(_: &mut Window) -> Option<A11y> { None }
    pub fn a11y_gone(_: &mut Window) {}
    pub fn a11y_update(_: &mut A11y, _: &A11yTree) {}
    pub fn a11y_pump(_: &mut A11y, _: &mut Vec<A11yAction>) -> bool { true }
}

#[cfg(target_os = "linux")]
mod host {
    pub use pxui_wayland::{Extent, Window};
    use pxui_wayland::CursorShape;

    pub fn open(w: i64, h: i64, hidden: bool) -> Result<Window, String> {
        Window::open_with("PXUI gallery", w, h, true, hidden, true)
    }
    pub fn wait(win: &mut Window, deadline: Option<f64>) { win.wait(deadline); }
    /// Wayland paces by frame callbacks: draw only when the compositor invites a frame (a hidden window never does).
    pub fn frame_ready(win: &Window) -> bool { win.frame_ready() }
    pub fn request_frame(win: &mut Window) { win.request_frame(); }
    pub fn cursor(win: &mut Window, c: Option<u32>) {
        let shape = match c { Some(1) => CursorShape::HorizontalResize, Some(2) => CursorShape::VerticalResize, Some(3) => CursorShape::Text, _ => CursorShape::Default };
        let _ = win.set_cursor(shape);
    }
    pub fn clipboard(win: &mut Window, text: &str) { let _ = win.clipboard_set_text(text); }
    pub fn paste(win: &mut Window, _: &mut Vec<input::Event>) { let _ = win.request_paste(); }
    pub fn background(_: &mut Window, _: (f64, f64, f64)) {}
    pub fn set_menu_bar(_: &[pxui::MenuBarMenu<'_>]) {}
    pub fn open_url(_: &str) -> Result<(), String> { Err("open_url not wired on Wayland gallery".into()) }
    pub fn post_notification(_: &str, _: &str, _: &str, _: Option<&str>) -> Result<(), String> {
        Err("notifications not wired on Wayland gallery".into())
    }

    use pxui_types::ffi::{A11yAction, A11yTree};
    pub use pxui::A11yBridge as A11y;
    pub fn a11y(win: &mut Window) -> Option<A11y> {
        let bridge = A11y::connect("PXUI gallery")?;
        win.set_wake_fd(bridge.fd());
        Some(bridge)
    }
    pub fn a11y_gone(win: &mut Window) { win.set_wake_fd(-1); }
    pub fn a11y_update(b: &mut A11y, tree: &A11yTree) {
        if !b.update(pxui_types::FrameIn::MAIN, tree) { eprintln!("pxui_gallery: accessibility tree refused"); }
    }
    pub fn a11y_pump(b: &mut A11y, out: &mut Vec<A11yAction>) -> bool { b.pump(&mut |a| out.push(a)) }
}

fn env(name: &str) -> Option<String> { std::env::var(name).ok().filter(|v| !v.is_empty()) }

fn load_theme(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| {
        eprintln!("pxui_gallery: {path}: {e}");
        String::new()
    })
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

fn encode_events(events: &[HostEvent], raw: &mut Vec<Event>, scratch: &mut Vec<String>,touches:&mut Vec<pxui::Touch>) {
    raw.clear();
    if scratch.len()<events.len() {scratch.resize_with(events.len(),String::new);}
    touches.clear();
    touches.reserve(events.iter().filter(|e|matches!(e,HostEvent::Touch(_))).count());
    for (event, scratch) in events.iter().zip(scratch.iter_mut()) {
        scratch.clear();
        if let HostEvent::Touch(t)=event {
            touches.push(pxui::Touch::new(t.device, t.finger, [t.point.0, t.point.1], t.time, t.pressure, t.phase.code()));
            raw.push({ let mut record = Event::default(); record.kind = Event::TOUCH; record.text = { let mut record = Str::default(); record.ptr = touches.as_ptr().wrapping_add(touches.len()-1).cast(); record.len = core::mem::size_of::<pxui::Touch>(); record }; record });
            continue;
        }
        let r = event.raw(scratch);
        let text = r.text.unwrap_or("");
        raw.push({ let mut record = Event::default(); record.kind = r.kind; record.code = r.code; record.x = r.x; record.y = r.y; record.value = r.value; record.text = { let mut record = Str::default(); record.ptr = text.as_ptr(); record.len = text.len(); record }; record });
    }
}

fn configuration(win: &mut host::Window) -> Configuration {
    let extent: host::Extent = win.extent();
    Configuration {
        logical_width: extent.logical.0, logical_height: extent.logical.1,
        physical_width: extent.drawable.0, physical_height: extent.drawable.1,
        format: Format::Bgra8Unorm,
        present_mode: if win.vsync() { PresentMode::Fifo } else { PresentMode::Immediate },
        max_acquired: 1, layer: win.token().ok(),
    }
}

fn output_text(value: Str) -> String {
    if value.len == 0 || value.ptr.is_null() { return String::new(); }
    let bytes = unsafe { std::slice::from_raw_parts(value.ptr, value.len) };
    std::str::from_utf8(bytes).unwrap_or_default().to_owned()
}

fn main() {
    let entered = Instant::now();
    // the A7 start-up gate times exec plus dynamic loading alone with this
    if env("PXUI_GALLERY_NOOP").is_some() { return; }
    let shot = env("PXUI_GALLERY_SHOT");
    let hidden = env("PXUI_GALLERY_HIDDEN").is_some();
    let exit_after = env("PXUI_GALLERY_EXIT_AFTER").and_then(|v| v.parse::<f64>().ok());
    let count = env("PXUI_GALLERY_COUNT").is_some();
    // the one-window, one-label app of the A7 memory and start-up gate: it prints a line when its first frame is drawn
    let label_only = env("PXUI_GALLERY_LABEL").is_some();
    let theme_path = env("PXUI_GALLERY_THEME").unwrap_or_else(|| format!("{}/../../assets/themes/dusk.theme", env!("CARGO_MANIFEST_DIR")));
    let mut dusk = load_theme(&theme_path);
    let mut theme_stamp = modified(&theme_path);
    let mut next_theme_poll = 0.0;
    let mut s = Gallery::new();
    // `PXUI_GALLERY_PAGE=bodies`: the Bodies page alone (its proof bodies registered through the wrapper, selected by the theme text), in the dusk theme
    let bodies_mode = env("PXUI_GALLERY_PAGE").as_deref() == Some("bodies");
    let mut bodies = BodiesPage::new(true);
    s.page = env("PXUI_GALLERY_PAGE").and_then(|v| v.parse().ok()).unwrap_or(0) % PAGES.len();
    s.dusk = env("PXUI_GALLERY_DUSK").is_some();
    (s.rtl, s.compact, s.host_dirty) = (env("PXUI_GALLERY_RTL").is_some(), env("PXUI_GALLERY_COMPACT").is_some(), true);
    let window_t = Instant::now();
    let mut win = match host::open(WINDOW_W, WINDOW_H, hidden) {
        Ok(w) => w,
        Err(e) => { eprintln!("pxui_gallery: no window: {e}"); std::process::exit(1) }
    };
    if !hidden && !label_only {
        const APP_ITEMS: [pxui::MenuItem; 1] = [pxui::MenuItem::new("Quit PXUI Gallery").shortcut("Cmd+Q").id(MENU_QUIT)];
        const NATIVE_MENUS: [pxui::MenuBarMenu; 3] = [
            pxui::MenuBarMenu::new("PXUI Gallery", &APP_ITEMS),
            MENUS[0],
            MENUS[1],
        ];
        host::set_menu_bar(&NATIVE_MENUS);
    }
    let mut gpu = Gpu::open().unwrap_or_else(|e| { eprintln!("pxui_gallery: no GPU: {e}"); std::process::exit(1) });
    let surface: Option<Surface> = if hidden { None } else { Some(be::create_surface(&gpu.device, configuration(&mut win)).unwrap_or_else(|e| fail(e))) };
    // the window system's share of the start (identical in both link modes): the A7 start-up gate subtracts it from main's span
    let window_ms = window_t.elapsed().as_secs_f64() * 1e3;
    let platform = if cfg!(target_os = "macos") { pxui::Platform::Apple } else { pxui::Platform::Other };
    let mut ui = Ui::new(&pxui::UiDesc::new(platform).fonts(&[pxui::FontData(PRAGMASEVKA)])).expect("gallery Ui");
    if bodies_mode {
        bodies_page::register(&mut ui).unwrap_or_else(|e| { eprintln!("pxui_gallery: bodies: {e}"); std::process::exit(1) });
        s.dusk = true;
        let mut text = bodies.theme_text(&dusk);
        apply_theme(&mut ui, &s, &mut text, &theme_path);
    } else {
        apply_theme(&mut ui, &s, &mut dusk, &theme_path);
    }
    ui.set_promotion(std::env::var_os("PXUI_NO_LAYERS").as_deref() != Some(std::ffi::OsStr::new("1")));
    let mut renderer = gpu.renderer(&ui).unwrap_or_else(|e| { eprintln!("pxui_gallery: {e}"); std::process::exit(1) });
    s.image = Some(gpu.image(100, 60, &gpu::test_card(100, 60)));
    bodies.art = s.image;
    let mut extent = win.extent();
    let mut target = gpu.target(extent.drawable.0 as u32, extent.drawable.1 as u32);
    let mut composed = None;
    let mut a11y = host::a11y(&mut win);
    ui.set_a11y(a11y.is_some());
    let mut actions = Vec::with_capacity(16);
    let mut a11y_seen = 0;
    let mut events: Vec<HostEvent> = Vec::with_capacity(256);
    let mut raw_events = Vec::with_capacity(256);
    let mut event_text = Vec::new();
    let mut event_touches=Vec::new();
    let mut frame = input::frame::Frame { input: input::at_time(0.0), pixel_scale: (1.0, 1.0), fps: 60.0, mouse_delta: (0.0, 0.0) };
    frame.input.keys.reserve(8);
    frame.input.buttons.reserve(4);
    let (mut frames, mut draws, mut settled) = (0u64, 0u64, 0u64);
    // library calls made since the gallery settled: an idle gallery makes none
    let (mut calls_at_settle, mut calls_idle) = (None, 0u64);
    let mut drawn_revision = u64::MAX;
    // when the last frame asked to be repainted: the frame gate is decided here, from this and the input, so an idle loop makes no library call
    let mut repaint: Option<f64> = None;
    let mut last = 0.0;
    let mut cost = Cost::default();
    let mut text = String::with_capacity(160);
    let mut force = true;
    // a changed frame not drawn yet because no frame callback had arrived
    let mut deferred = false;
    let mut canvas_pending = false;
    let started = Instant::now();
    mem_sys::local_reset();
    loop {
        events.clear();
        if !win.pump(&mut events) { break; }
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
        if let Some(bridge) = a11y.as_mut() {
            actions.clear();
            if !host::a11y_pump(bridge, &mut actions) {
                host::a11y_gone(&mut win);
                (a11y, a11y_seen) = (None, 0);
                ui.set_a11y(false);
            } else if !actions.is_empty() {
                ui.inject_a11y(&actions);
                force = true;
            }
        }
        if win.extent() != extent {
            extent = win.extent();
            if let Some(surface) = &surface { be::configure(surface, configuration(&mut win)).unwrap_or_else(|e| fail(e)); }
            if let Some(final_target) = composed.take() {
                gpu.forget_canvas(&mut renderer, &target).unwrap_or_else(|e| { eprintln!("pxui_gallery: {e}"); std::process::exit(1) });
                be::destroy_texture(&final_target).unwrap_or_else(|e| fail(e));
            }
            be::destroy_texture(&target).unwrap_or_else(|e| fail(e));
            target = gpu.target(extent.drawable.0 as u32, extent.drawable.1 as u32);
            force = true;
        }
        encode_events(&events, &mut raw_events, &mut event_text,&mut event_touches);
        let invited = surface.is_none() || host::frame_ready(&win);
        let due = (!deferred || invited) && repaint.is_some_and(|at| now >= at);
        let stepped = due && !force && raw_events.is_empty() && !ui.promoted().is_empty() && ui.step(now);
        if stepped {
            repaint = ui.repaint_at();
            frames += 1;
            if started.elapsed().as_secs_f64() > 0.5 { settled += 1; }
        }
        let built = !stepped && (force || !raw_events.is_empty() || due);
        if built {
            force = false;
            if ui.output().platform.paste != 0 { host::paste(&mut win, &mut events); }
            let f = &mut frame.input;
            for e in &events {
                match e {
                    HostEvent::PointerMoved(p) => f.pointer = *p,
                    HostEvent::PointerPressed(b, _) if !f.buttons.contains(b) => f.buttons.push(*b),
                    HostEvent::PointerReleased(b, _) => f.buttons.retain(|x| x != b),
                    HostEvent::KeyPressed(k @ (Key::Shift | Key::Ctrl | Key::Alt | Key::Meta)) if !f.keys.contains(k) => f.keys.push(*k),
                    HostEvent::KeyReleased(k) => f.keys.retain(|x| x != k),
                    HostEvent::FocusLost => { f.keys.clear(); f.buttons.clear(); }
                    HostEvent::MenuAction(id) => s.handle_menu_action(*id),
                    HostEvent::OpenUrl(url) => s.handle_open_url(url),
                    _ => {}
                }
            }
            (f.t, f.dt, f.frame, f.tick) = (now, now - last, frames as i64, frames as i64);
            f.size = extent.logical;
            f.events = std::mem::take(&mut events);
            frame.pixel_scale = (win.scale(), win.scale());
            last = now;
            encode_events(&f.events, &mut raw_events, &mut event_text,&mut event_touches);
            let input = pxui::FrameIn::new(f.size.0 as f32, f.size.1 as f32).scale(frame.pixel_scale.0 as f32).time(f.t).events(&raw_events);
            let a0 = mem_sys::local_alloc_count();
            let t0 = Instant::now();
            // the frame borrows the Ui until it is dropped, so the error text is read after it
            if let Err(code) = ui.frame(&input, &mut |ui: &mut Ui| if label_only { ui.label("PXUI", pxui::Label::DEFAULT); } else if bodies_mode { bodies_page::page(ui, &mut bodies) } else { app(ui, &mut s) }).map(|_| ()) { eprintln!("pxui_gallery: frame failed ({code}): {}", ui.last_error()); std::process::exit(1) }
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
            let out = ui.output().platform;
            host::cursor(&mut win, (out.has_cursor != 0).then_some(out.cursor));
            if out.has_clipboard != 0 { host::clipboard(&mut win, &output_text(out.clipboard)); }
            if out.has_background != 0 {
                let c = out.background;
                host::background(&mut win, (c.r as f64 / 255.0, c.g as f64 / 255.0, c.b as f64 / 255.0));
            }
            if let Some(bridge) = a11y.as_mut() {
                let tree = ui.output().a11y;
                if tree.revision != a11y_seen {
                    a11y_seen = tree.revision;
                    host::a11y_update(bridge, &tree);
                }
            }
            readout(&mut text, &cost);
            if let Some(h) = s.readout { ui.patch_text(&h, &text); }
            if let Some(url) = s.open_url_request.take() {
                if let Err(err) = host::open_url(url) {
                    eprintln!("pxui_gallery: open_url: {err}");
                    s.toast("Open URL failed");
                }
            }
            if std::mem::take(&mut s.notify_request) {
                if let Err(err) = host::post_notification("pxui-gallery-demo", "PXUI Gallery", "Local notification from gallery", Some("pxui-gallery://page/1")) {
                    eprintln!("pxui_gallery: notification: {err}");
                    s.toast("Notification unavailable");
                } else {
                    s.toast("Notification posted");
                }
            }
            if s.quit { break; }
        }
        let animating = s.page == 1 && !s.reduced;
        if animating {
            for h in &s.busy { ui.busy_step(h, now); }
        }
        // A changed frame waits for the compositor's invitation (Wayland frame callback) when it presents to a window.
        let wanted = ui.draw_revision() != drawn_revision && (built || stepped || animating || deferred);
        if wanted && (built || stepped || animating) {
            let damage = ui.damage_list();
            canvas_pending |= !stepped || damage.count != 0 || damage.full != 0;
        }
        deferred = wanted;
        if wanted && invited && draw(&mut gpu, &ui, &mut renderer, &target, &mut composed, surface.as_ref(), &mut win, canvas_pending) {
            drawn_revision = ui.draw_revision();
            deferred = false;
            canvas_pending = false;
            draws += 1;
            if label_only && draws == 1 { println!("pxui_gallery: first-frame {:.3}", entered.elapsed().as_secs_f64() * 1e3 - window_ms); }
            if let Some(path) = shot.as_deref().filter(|_| draws >= 3) {
                let (w, h) = (extent.drawable.0 as u32, extent.drawable.1 as u32);
                let frame = composed.as_ref().filter(|_| !ui.promoted().is_empty()).unwrap_or(&target);
                let pixels = be::read_texture(frame, (w * 4) as i64).unwrap_or_else(|e| fail(e));
                if let Err(e) = std::fs::write(path, png::encode(w, h, &pixels)) { eprintln!("pxui_gallery: {path}: {e}"); }
                break;
            }
        }
        if exit_after.is_some_and(|secs| now >= secs) { break; }
        let mut wake = if deferred && !invited { next_theme_poll } else { repaint.unwrap_or(f64::INFINITY).min(next_theme_poll) };
        if animating || (deferred && invited) { wake = wake.min(now + 1.0 / 60.0); }
        if shot.is_some() && draws < 3 { (wake, force) = (now, true); }
        if let Some(secs) = exit_after { wake = wake.min(secs); }
        // a deferred frame's callback is an event: it wakes the wait
        if wake > win.time() { host::wait(&mut win, wake.is_finite().then_some(wake)); }
    }
    if let Some(at) = calls_at_settle { calls_idle = ui.library_calls() - at; }
    if count { println!("pxui_gallery: frames {frames} draws {draws} settled {settled} idle_calls {calls_idle}"); }
    (s.image, bodies.art) = (None, None);
    drop(renderer);
    if let Some(final_target) = composed { be::destroy_texture(&final_target).unwrap_or_else(|e| fail(e)); }
    be::destroy_texture(&target).unwrap_or_else(|e| fail(e));
    if let Some(surface) = surface { be::destroy_surface(&surface).unwrap_or_else(|e| fail(e)); }
    drop(ui);
    gpu.close();
}

fn draw(gpu: &mut Gpu, ui: &Ui, renderer: &mut Renderer, canvas: &be::Texture, composed: &mut Option<be::Texture>, surface: Option<&Surface>, window: &mut host::Window, canvas_pending: bool) -> bool {
    let extent = window.extent();
    let scale = window.scale() as f32;
    let ground = ui.theme().tokens.panel;
    let frame = match surface {
        Some(surface) => match be::acquire_sync(surface).unwrap_or_else(|e| fail(e)) { AcquireResult::Acquired(frame) => Some(frame), _ => return false },
        None => None,
    };
    let size = [extent.drawable.0 as u32, extent.drawable.1 as u32];
    let promoted = ui.promoted();
    let has_layers = !promoted.is_empty();
    let animation_only = !canvas_pending && has_layers && composed.is_some();
    let damage = animation_only.then(|| {
        let viewport = pxui::Rect::new(0.0, 0.0, size[0] as f32, size[1] as f32);
        let mut damage = pxui::DamageList::default();
        for run in promoted {
            let [x, y, w, h] = run.swept;
            let (left, top, right, bottom) = ((x * scale).floor(), (y * scale).floor(), ((x + w) * scale).ceil(), ((y + h) * scale).ceil());
            damage.add(pxui::Rect::new(left, top, right - left, bottom - top), viewport);
        }
        damage.bounds().map_or([0, 0, size[0], size[1]], |r| [r.x, r.y, r.w, r.h].map(|v| v as u32))
    });
    let commands = be::begin_commands(&gpu.queue).unwrap_or_else(|e| fail(e));
    renderer.exclude_promoted(has_layers).unwrap();
    gpu.prepare(renderer, &commands).unwrap_or_else(|e| { eprintln!("pxui_gallery: {e}"); std::process::exit(1) });
    let open = |target: &be::Texture, load| {
        be::render_encoder(&commands, &RenderTarget {
            colors: vec![ColorAttachment {
                texture: target.clone(), resolve: None, load, store: Store::Store,
                clear: (ground.r as f64 / 255.0, ground.g as f64 / 255.0, ground.b as f64 / 255.0, 1.0),
            }],
            depth: None,
        }).unwrap_or_else(|e| fail(e))
    };
    if !animation_only {
        let encoder = open(canvas, Load::Clear);
        gpu.draw(renderer, &commands, &encoder, size, scale).unwrap_or_else(|e| { eprintln!("pxui_gallery: {e}"); std::process::exit(1) });
        be::end_render(&encoder).unwrap_or_else(|e| fail(e));
    }
    let target = if has_layers {
        let target = composed.get_or_insert_with(|| gpu.target(size[0], size[1]));
        let encoder = open(target, if animation_only { Load::Load } else { Load::DontCare });
        gpu.composite(renderer, &commands, &encoder, size, scale, canvas, damage)
            .unwrap_or_else(|e| { eprintln!("pxui_gallery: {e}: {}", ui.last_error()); std::process::exit(1) });
        be::end_render(&encoder).unwrap_or_else(|e| fail(e));
        target
    } else { canvas };
    let damage = damage.map(|r| {
        let [x, y, width, height] = r.map(i64::from);
        ogpu_core::render_pass::Rect { x, y, width, height }
    });
    let receipt = match frame {
        Some(frame) => {
            host::request_frame(window);
            be::commit_present_damage(&commands, target, &frame, damage.as_ref().map(std::slice::from_ref)).unwrap_or_else(|e| fail(e))
        }
        None => be::commit(&commands).unwrap_or_else(|e| fail(e)),
    };
    gpu.complete(&receipt);
    true
}
