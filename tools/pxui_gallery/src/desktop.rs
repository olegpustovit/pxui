//! macOS/Windows gallery window loop.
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


#[cfg(target_os = "linux")]
mod host {
    pub use pxui_wayland::{Extent, Window};
}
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

    use pxui_types::ffi::{A11yAction, A11yTree};
    pub struct A11y;
    pub fn a11y(_: &mut Window) -> Option<A11y> { None }
    pub fn a11y_gone(_: &mut Window) {}
    pub fn a11y_update(_: &mut A11y, _: &A11yTree) {}
    pub fn a11y_pump(_: &mut A11y, _: &mut Vec<A11yAction>) -> bool { true }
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

