//! The Wayland client window host, pxui_sdl's Linux sibling: the same function names, so an app links one or the
//! other. An xdg-shell toplevel, seat input translated to `input` events, text-input-v3, the clipboard, fractional
//! or integer scale and the native layer token (`WaylandLayer`) a Vulkan backend presents to. Optional protocols
//! (fractional scale, viewporter, cursor shape, decorations, text input, data device) degrade to no-ops.
//! Empty on other targets.
//!
//! Many windows per process: each `Window` owns its own compositor connection, so its input, focus, text
//! input and clipboard (set and read through that window's seat) are its own; nothing is shared between
//! windows. Threading: a `Window` stays on the thread that opened it (it is not `Send`).
#![cfg(target_os = "linux")]
use native_layer_token_sys::WaylandLayer;
use std::ffi::{CStr, CString, c_char, c_void};
use std::io::ErrorKind;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd};
use std::os::unix::net::UnixDatagram;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;
use std::time::Instant;

mod portal;
pub use portal::dialogs::FileDialogs;
pub use portal::disks::{Disk, DiskNews, Disks};
pub use portal::awake::Awake;
pub use portal::notifications::{Notification, NotificationEnd, Notifications};
pub use portal::pairing::{FoundDevice, PairNumber, PairState, Pairing};
pub use portal::settings::Preferences;
pub use portal::tray::{Tray, TrayItem, TrayMenu, TrayRow};
pub mod translate;

pub use input::seat::{Axis, Input};
pub use native_layer_token_sys::portable::Token;

pub type Error = String;

/// Window size in logical points and drawable size in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extent {
    pub logical: (i64, i64),
    pub drawable: (i64, i64),
}

/// Frame pacing counters: wl_surface.frame callbacks and wp_presentation feedback.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameStats {
    /// Frame callbacks the compositor sent (each one invites the next frame).
    pub callbacks: u64,
    /// Frames requested with `request_frame`, i.e. presents (commits) paced by callbacks.
    pub requests: u64,
    /// Presents the compositor reported shown (wp_presentation `presented`).
    pub presented: u64,
    /// Presents it reported never shown (superseded or hidden: `discarded`).
    pub discarded: u64,
    /// When the last presented frame turned to light, in nanoseconds on the presentation clock.
    pub presented_ns: u64,
    /// The output's refresh period then, in nanoseconds (0: unknown or variable).
    pub refresh_ns: u64,
    /// wp_presentation_feedback kind flags of that frame (vsync, hw_clock, hw_completion, zero_copy).
    pub flags: u32,
    /// The presentation clock (a clockid_t, e.g. CLOCK_MONOTONIC = 1).
    pub clock: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    Default,
    HorizontalResize,
    VerticalResize,
    Text,
    /// Something here can be dragged (the open hand).
    Grab,
    /// It is being dragged (the closed hand).
    Grabbing,
    /// The top left or bottom right corner.
    NwseResize,
    /// The top right or bottom left corner.
    NeswResize,
    /// No cursor over this window.
    Hidden,
    /// Any `wp_cursor_shape_device_v1.shape` code, as a compositor's own client asked for it.
    Native(u32),
    /// The last `Window::set_cursor_picture`; the default arrow before the first.
    Picture,
}

/// Which optional protocols the compositor offered, for logs and tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Protocols(pub i32);
impl Protocols {
    pub const VIEWPORTER: i32 = 1;
    pub const FRACTIONAL_SCALE: i32 = 2;
    pub const CURSOR_SHAPE: i32 = 4;
    pub const DECORATION: i32 = 8;
    pub const TEXT_INPUT: i32 = 16;
    pub const DATA_DEVICE: i32 = 32;
    pub const SEAT: i32 = 64;
    pub const POINTER: i32 = 128;
    pub const KEYBOARD: i32 = 256;
    pub const SERVER_DECORATED: i32 = 512;
    /// No cursor-shape-v1, but an XCursor theme loaded: cursors come from it.
    pub const CURSOR_THEME: i32 = 1024;
    /// wp_presentation: `frame_stats` reports when frames reached the screen.
    pub const PRESENTATION: i32 = 2048;
    /// Pointer gestures v1 can supply trackpad pinches when a pointer is present.
    pub const GESTURES: i32 = 4096;
    pub fn has(self, bit: i32) -> bool {
        self.0 & bit != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogKind {
    OpenFile,
    OpenFiles,
    SaveFile,
    OpenFolder,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogFilter {
    pub name: String,
    pub pattern: String,
}

/// What `show_dialog` answers when no XDG desktop portal is on the session bus: Wayland has no file dialog of its own.
pub const NO_FILE_DIALOG: &str = "file dialogs need the XDG desktop portal (org.freedesktop.portal.FileChooser) on the session bus, and none answers";

/// Native binary startup policy: nothing to configure for a Wayland client.
pub fn configure_native_process() -> Result<(), Error> {
    Ok(())
}

/// Keeps graphics drivers from waiting for the system bus. For the first line of `main`.
///
/// NVIDIA's Vulkan driver asks the system bus for its laptop power service inside `vkCreateInstance`, and a bus that does not
/// answer holds up the first picture for 25 seconds. Nothing in this process finds that bus through libdbus after this call;
/// our own use of it names the address and has time limits, and programs we start get the environment as it was.
///
/// # Safety
/// No other thread may run yet: the environment changes for a moment.
pub unsafe fn keep_drivers_off_the_bus() {
    // SAFETY: the caller's promise.
    unsafe { portal::pd_no_system_bus() }
}

fn clipboard_set(raw: *mut c_void, bytes: &[u8], image: Option<&str>) -> Result<(), Error> {
    if image.is_none() && bytes.contains(&0) { return Err("clipboard text contains a NUL byte".to_owned()); }
    let image = image.map(CString::new).transpose().map_err(|_| "an image type contains a NUL byte".to_owned())?;
    // SAFETY: a live window; the shim copies the bytes and the type.
    match unsafe { rw_clipboard_set(raw, bytes.as_ptr().cast(), bytes.len(), image.as_ref().map_or(std::ptr::null(), |i| i.as_ptr())) } {
        0 => Ok(()),
        1 => Err("the compositor offers no wl_data_device_manager".to_owned()),
        _ => Err("out of memory".to_owned()),
    }
}

/// Where a requested paste reads from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteSource {
    /// The compositor's selection offer, read through a pipe.
    Selection,
    /// This window's own clipboard text or encoded image.
    Own,
    /// Nothing to paste: an empty Paste event follows.
    Empty,
}

#[repr(C)]
struct RawEvent {
    kind: i32,
    a: i32,
    b: i32,
    c: i32,
    d: i32,
    e: i32,
    time: u32,
    x: f64,
    y: f64,
    text: *mut c_char,
}

// Mirrors the enum at the top of shim.c.
const KEY: i32 = 1;
const MOTION: i32 = 2;
const BUTTON: i32 = 3;
const AXIS: i32 = 4;
const AXIS_DISCRETE: i32 = 5;
const AXIS_SOURCE: i32 = 6;
const AXIS_STOP: i32 = 7;
const FRAME: i32 = 8;
const FOCUS: i32 = 9;
const CLOSE: i32 = 10;
const PREEDIT: i32 = 11;
const COMMIT: i32 = 12;
const PASTE: i32 = 13;
const VISIBLE: i32 = 14;
const RELATIVE: i32 = 15;
const DRAG: i32 = 16;
const DRAG_END: i32 = 17;
const DROP: i32 = 18;
const DELETE: i32 = 19;
const PASTE_MEDIA: i32 = 20;
const MODIFIERS: i32 = 21;
const PINCH: i32 = 22;
const LEAVE: i32 = 23;

#[repr(C)]
struct ClipboardFormat {
    mime: *const c_char,
    bytes: *const u8,
    len: usize,
}

unsafe extern "C" {
    fn rw_open(title: *const c_char, width: i32, height: i32, fullscreen: i32, error: *mut i32) -> *mut c_void;
    fn rw_close(window: *mut c_void);
    fn rw_display(window: *mut c_void) -> *mut c_void;
    fn rw_surface(window: *mut c_void) -> *mut c_void;
    fn rw_protocols(window: *mut c_void) -> i32;
    fn rw_state(window: *mut c_void, width: *mut i32, height: *mut i32, scale120: *mut i32, rate: *mut i32, delay: *mut i32);
    fn rw_dispatch(window: *mut c_void, timeout_ms: i32, worker_fd: i32) -> i32;
    fn rw_set_wake_fd(window: *mut c_void, fd: i32);
    fn rw_set_watch_fd(window: *mut c_void, fd: i32);
    fn rw_take_keymap(window: *mut c_void, text: *mut *const c_char) -> usize;
    fn rw_set_title(window: *mut c_void, title: *const c_char);
    fn rw_min_size(window: *mut c_void, width: *mut i32, height: *mut i32);
    fn rw_set_min_size(window: *mut c_void, width: i32, height: i32);
    fn rw_resizable(window: *mut c_void) -> i32;
    fn rw_fullscreen(window: *mut c_void) -> i32;
    fn rw_set_fullscreen(window: *mut c_void, enabled: i32);
    fn rw_inhibit_shortcuts(window: *mut c_void, enabled: i32) -> i32;
    fn rw_buffer_scale(window: *mut c_void, scale: i32);
    fn rw_set_portal_fd(window: *mut c_void, fd: i32);
    fn rw_exported_handle(window: *mut c_void) -> *const c_char;
    fn rw_next(window: *mut c_void, out: *mut RawEvent) -> i32;
    fn rw_event_free(text: *mut c_char);
    fn rw_resize(window: *mut c_void, width: i32, height: i32);
    fn rw_set_resizable(window: *mut c_void, enabled: i32);
    fn rw_set_cursor(window: *mut c_void, shape: i32) -> i32;
    fn rw_set_cursor_picture(window: *mut c_void, pixels: *const u8, stride: usize, width: i32, height: i32, logical_w: i32, logical_h: i32, hot_x: i32, hot_y: i32) -> i32;
    fn rw_set_text_input(window: *mut c_void, enabled: i32, x: i32, y: i32, width: i32, height: i32, secure: i32) -> i32;
    fn rw_set_compose_preview(window: *mut c_void, enabled: i32);
    fn rw_reset_text_input(window: *mut c_void);
    fn rw_set_surrounding(window: *mut c_void, text: *const c_char, cursor: i32, anchor: i32) -> i32;
    fn rw_clipboard_set_formats(window: *mut c_void, formats: *const ClipboardFormat, count: usize) -> i32;
    fn rw_clipboard_set(window: *mut c_void, bytes: *const c_char, len: usize, mime: *const c_char) -> i32;
    fn rw_start_uri_drag(window: *mut c_void, bytes: *const c_char, len: usize) -> i32;
    fn rw_take_uri_drag_result(window: *mut c_void) -> i32;
    fn rw_forward_selection(window: *mut c_void, mimes: *const c_char) -> i32;
    fn rw_take_request(window: *mut c_void, mime: *mut *mut c_char) -> i32;
    fn rw_take_selection(window: *mut c_void, mimes: *mut *const c_char) -> i32;
    fn rw_receive_selection(window: *mut c_void, mime: *const c_char, fd: i32);
    fn rw_primary_set_text(window: *mut c_void, bytes: *const c_char, len: usize) -> i32;
    fn rw_receive_primary_text(window: *mut c_void, fd: i32);
    fn rw_clipboard_has_text(window: *mut c_void) -> i32;
    fn rw_set_image_drops(window: *mut c_void, enabled: i32);
    fn rw_request_paste(window: *mut c_void, media: i32) -> i32;
    fn rw_clipboard_get(window: *mut c_void, timeout_ms: i32) -> *mut c_char;
    fn rw_set_relative(window: *mut c_void, enabled: i32) -> i32;
    fn rw_request_frame(window: *mut c_void);
    fn rw_early(window: *mut c_void, width: i32, height: i32, slot: *mut i32) -> *mut u8;
    fn rw_present_early(window: *mut c_void, slot: i32);
    fn rw_early_over(window: *mut c_void);
    fn rw_minimize(window: *mut c_void);
    fn rw_frame_ready(window: *mut c_void) -> i32;
    fn rw_frame_stats(window: *mut c_void, out: *mut u64);
}

unsafe extern "C" fn keep(_: *mut c_void) {}
unsafe extern "C" fn free_layer(layer: *mut c_void) {
    // SAFETY: the token owns the box made in `open` and releases it exactly once.
    drop(unsafe { Box::from_raw(layer.cast::<WaylandLayer>()) })
}

static NEXT_OWNER: AtomicI64 = AtomicI64::new(1);

fn dimension(value: i64) -> Result<i32, Error> {
    i32::try_from(value).ok().filter(|v| *v > 0).ok_or_else(|| "dimensions must be positive".to_owned())
}

#[derive(Debug)]
struct WakeInner {
    sender: UnixDatagram,
    alive: AtomicBool,
    pending: AtomicBool,
}

/// A cloneable, thread-safe handle for waking the host's event loop.
/// Repeated requests coalesce and the accessibility wake descriptor remains independent.
#[derive(Clone, Debug)]
pub struct Waker {
    inner: Arc<WakeInner>,
}

impl Waker {
    /// Interrupts the host's wait so it can process work published by a worker.
    /// Calls after the window closes are harmless.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// fn notify(waker: &pxui_wayland::Waker) { waker.wake(); }
    /// let _: fn(&pxui_wayland::Waker) = notify;
    /// ```
    pub fn wake(&self) {
        if !self.inner.alive.load(Ordering::Acquire) || self.inner.pending.swap(true, Ordering::AcqRel) {
            return;
        }
        loop {
            match self.inner.sender.send(&[0]) {
                Ok(_) => return,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(_) => {
                    self.inner.pending.store(false, Ordering::Release);
                    return;
                }
            }
        }
    }
}

pub struct Window {
    raw: Option<NonNull<c_void>>,
    title: CString,
    waker: Waker,
    wake_receiver: UnixDatagram,
    token: Token,
    vsync: bool,
    high_density: bool,
    extent: Extent,
    /// The extent the last Resized/PixelSizeChanged events announced.
    reported: Extent,
    scale120: i32,
    pointer: (f64, f64),
    pinch_scale: f64,
    scroll: translate::Scroll,
    seat: translate::Seat,
    modifiers: input::Modifiers,
    repeat: translate::Repeat,
    text_input: bool,
    /// see `set_key_text`
    key_text: bool,
    pasted_media: Option<file_access_sys::ClipboardMedia>,
    dropped_image: Option<((f64, f64), file_access_sys::ClipboardMedia)>,
    cursor_shape: Option<CursorShape>,
    cursor_picture: bool,
    visible: bool,
    /// Opened hidden and not yet `show`n. A Wayland surface maps at its first present, so this is the caller's
    /// promise to present only after `show`, as Rays does.
    hidden: bool,
    /// Relative mode: `Some(true)` with relative-pointer-v1 deltas, `Some(false)` degraded to absolute motion.
    relative: Option<bool>,
    motion: (f64, f64),
    started: Instant,
    /// The desktop portal's bus, from the first file dialog on.
    portal: Option<portal::Portal>,
    system_preferences: Option<Option<Preferences>>,
    /// The surrounding text last sent to the input method and the cursor's byte offset in it.
    surrounding: Option<(String, usize)>,
}

impl Window {
    /// A resizable, vsynced, high-density window. Use `set_resizable(false)` to fix its size.
    pub fn open(title: &str, width: i64, height: i64) -> Result<Window, Error> {
        Window::open_with(title, width, height, true, false, true)
    }

    /// `high_density` false keeps the drawable at the logical size. A `hidden` window reports `visible() == false`
    /// until `show`; any Wayland window appears with its first present.
    pub fn open_with(title: &str, width: i64, height: i64, vsync: bool, hidden: bool, high_density: bool) -> Result<Window, Error> {
        Window::open_as(title, width, height, vsync, hidden, high_density, false)
    }

    /// `open`, but it covers an output of the compositor's choice from the first frame on, so nothing is drawn at
    /// another size first. `width` and `height` are for when it leaves full screen.
    pub fn open_fullscreen(title: &str, width: i64, height: i64) -> Result<Window, Error> {
        Window::open_as(title, width, height, true, false, true, true)
    }

    fn open_as(title: &str, width: i64, height: i64, vsync: bool, hidden: bool, high_density: bool, fullscreen: bool) -> Result<Window, Error> {
        let (w, h) = (dimension(width)?, dimension(height)?);
        let title = CString::new(title).map_err(|_| "title contains a NUL byte".to_owned())?;
        let mut error = 0;
        let (sender, wake_receiver) = UnixDatagram::pair().map_err(|error| error.to_string())?;
        sender.set_nonblocking(true).map_err(|error| error.to_string())?;
        wake_receiver.set_nonblocking(true).map_err(|error| error.to_string())?;
        let waker = Waker {
            inner: Arc::new(WakeInner { sender, alive: AtomicBool::new(true), pending: AtomicBool::new(false) }),
        };
        // SAFETY: plain values in; the shim returns an owned window or NULL with an error code.
        let raw = NonNull::new(unsafe { rw_open(title.as_ptr(), w, h, i32::from(fullscreen), &mut error) }).ok_or_else(|| {
            match error {
                1 => "no Wayland compositor (WAYLAND_DISPLAY / XDG_RUNTIME_DIR)",
                2 => "the compositor lacks wl_compositor or xdg_wm_base",
                3 => "the compositor sent no first configure",
                _ => "out of memory",
            }
            .to_owned()
        })?;
        // SAFETY: display and surface live until rw_close, which `destroy` runs only after invalidating the token.
        let layer = Box::into_raw(Box::new(unsafe { WaylandLayer { display: rw_display(raw.as_ptr()), surface: rw_surface(raw.as_ptr()) } }));
        let owner = NEXT_OWNER.fetch_add(1, Ordering::Relaxed);
        // SAFETY: the layer box stays valid until the paired release callback frees it.
        let token = match unsafe { native_layer_token_sys::Token::from_raw(layer.cast(), owner, 1, Some(keep), Some(free_layer)) } {
            Ok(token) => Token::from_sys(token),
            Err(e) => {
                // SAFETY: the box was not handed to a token; the window has no other owner yet.
                unsafe { drop(Box::from_raw(layer)); rw_close(raw.as_ptr()) };
                return Err(e.to_string());
            }
        };
        let extent = Extent { logical: (width, height), drawable: (width, height) };
        let mut window = Window {
            raw: Some(raw),
            title,
            waker,
            wake_receiver,
            token,
            vsync,
            high_density,
            extent,
            reported: extent,
            scale120: 120,
            pointer: (0.0, 0.0),
            pinch_scale: 1.0,
            scroll: translate::Scroll::default(),
            seat: translate::Seat::default(),
            modifiers: input::Modifiers::default(),
            repeat: translate::Repeat::new(),
            text_input: false,
            key_text: false,
            pasted_media: None,
            dropped_image: None,
            cursor_shape: None,
            cursor_picture: false,
            visible: true,
            hidden,
            relative: None,
            motion: (0.0, 0.0),
            started: Instant::now(),
            portal: None,
            system_preferences: None,
            surrounding: None,
        };
        window.read_state();
        // SAFETY: a live window; the first swapchain is made at this drawable size.
        unsafe { rw_buffer_scale(raw.as_ptr(), window.scale120 / 120) };
        window.reported = window.extent;
        Ok(window)
    }

    fn live(&self) -> Result<*mut c_void, Error> {
        self.raw.map(NonNull::as_ptr).ok_or_else(|| "window is destroyed".to_owned())
    }

    fn read_state(&mut self) {
        let Some(raw) = self.raw else { return };
        let (mut w, mut h, mut scale120, mut rate, mut delay) = (0, 0, 0, 0, 0);
        // SAFETY: a live window; plain out-parameters.
        unsafe { rw_state(raw.as_ptr(), &mut w, &mut h, &mut scale120, &mut rate, &mut delay) };
        self.scale120 = if self.high_density { scale120 } else { 120 };
        let logical = (i64::from(w.max(1)), i64::from(h.max(1)));
        self.extent = Extent { logical, drawable: translate::drawable(logical, self.scale120) };
        self.repeat.rate = rate;
        self.repeat.delay = delay;
    }

    /// Appends the events that arrived (positions in logical points) without blocking, and says whether the
    /// window is still open: false once the compositor asked to close it or the connection was lost.
    /// Pointer gestures v1 supplies incremental pinch factors. Drops retain the last drag position.
    /// URI lists over 1 MiB report a drop error. For encoded image drops see [`Self::set_image_drops`].
    pub fn pump(&mut self, events: &mut Vec<input::Event>) -> bool {
        self.pump_with(events, &mut |_, _| {})
    }

    /// As `pump`, also handing over each seat event as the compositor sent it, with the length `events` had once it was
    /// translated: the events past the previous length are its translation (none for a key or button PXUI does not name,
    /// or for relative motion). A key repeat this window makes has no seat event.
    pub fn pump_with(&mut self, events: &mut Vec<input::Event>, seat: &mut dyn FnMut(usize, Input)) -> bool {
        self.pasted_media = None;
        self.dropped_image = None;
        let Ok(raw) = self.live() else { return false };
        // SAFETY: a live window.
        let mut open = unsafe { rw_dispatch(raw, 0, -1) } == 0;
        if !open {
            events.push(input::Event::Closed);
        }
        let now = self.time();
        let mut event = RawEvent { kind: 0, a: 0, b: 0, c: 0, d: 0, e: 0, time: 0, x: 0.0, y: 0.0, text: std::ptr::null_mut() };
        // SAFETY: a live window; each popped event's text is copied, then released to the shim.
        while unsafe { rw_next(raw, &mut event) } != 0 {
            if matches!(event.kind, PASTE_MEDIA | DROP) {
                // The shim supplies an explicit byte count for binary data and -1 for a failed drop.
                let bytes = if event.text.is_null() || event.b <= 0 {
                    &[][..]
                } else {
                    // SAFETY: this event owns the buffer until rw_event_free below.
                    unsafe { std::slice::from_raw_parts(event.text.cast::<u8>(), event.b as usize) }
                };
                if event.kind == DROP {
                    let at = (event.x, event.y);
                    if let Some(image) = translate::dropped(event.a, bytes, at, events) {
                        self.dropped_image = Some((at, image));
                    }
                } else {
                    self.pasted_media = translate::clipboard_media(event.a, bytes);
                    if self.pasted_media.is_none() {
                        // A URI offer can name remote links. Retry as ordinary text in that case.
                        unsafe { rw_request_paste(raw, 0) };
                    }
                }
                unsafe { rw_event_free(event.text) };
                continue;
            }
            let text = if event.text.is_null() { "".into() } else { unsafe { CStr::from_ptr(event.text) }.to_string_lossy() };
            let native = self.seat.event(&event, self.pointer);
            open &= self.translate(&event, &text, now, events);
            drop(text);
            unsafe { rw_event_free(event.text) };
            if let Some(native) = native { seat(events.len(), native); }
        }
        if let Some(portal) = &mut self.portal {
            portal.pump(events);
        }
        if let Some((key, text)) = self.repeat.due(now) {
            events.push(input::Event::KeyPressed(key));
            if let Some(text) = text.filter(|_| self.text_input) {
                events.push(input::Event::TextInput(text));
            }
        }
        self.read_state();
        if self.extent.logical != self.reported.logical {
            events.push(input::Event::Resized(self.extent.logical));
        }
        if self.extent.drawable != self.reported.drawable {
            events.push(input::Event::PixelSizeChanged(self.extent.drawable));
            // SAFETY: a live window. Without a viewport the buffer scale goes with the drawable size it announces:
            // the caller resizes its swapchain before the next present, the commit that carries the scale.
            unsafe { rw_buffer_scale(raw, self.scale120 / 120) };
        }
        self.reported = self.extent;
        open
    }

    fn translate(&mut self, raw: &RawEvent, text: &str, now: f64, events: &mut Vec<input::Event>) -> bool {
        use input::Event;
        match raw.kind {
            // A Backspace that only took back a dead key is no Backspace to a field: it is told by its symbol alone, which a
            // web page, and a compositor for its programs, still has to hear. Programs compose for themselves.
            KEY if raw.y != 0. => events.push(Event::KeyPressed(input::Key::Unknown(0xff08))),
            KEY => {
                let key = translate::key(raw.b as u32, raw.c as u32, raw.x as u32);
                // Text is for a field that has the focus. What came just before may give it to one, which no frame has shown yet: a press
                // that is a shortcut, a click, the keyboard's return to the window.
                let wanted = self.text_input || events.iter().any(|event| matches!(event, Event::KeyPressed(_) | Event::PointerPressed(..) | Event::FocusGained));
                self.modifiers.key(key, raw.e as u8, raw.a != 0, events);
                if raw.a != 0 {
                    let typed = translate::typed(text, raw.e).filter(|_| wanted).map(input::EventText::from);
                    if let Some(typed) = &typed {
                        events.push(Event::TextInput(typed.clone()));
                    }
                    self.repeat.press(raw.b, key, typed, raw.d != 0, now);
                } else {
                    self.repeat.release(raw.b);
                }
            }
            MOTION => {
                if self.relative == Some(false) {
                    self.motion = (self.motion.0 + raw.x - self.pointer.0, self.motion.1 + raw.y - self.pointer.1);
                }
                self.pointer = (raw.x, raw.y);
                events.push(Event::PointerMoved(self.pointer));
            }
            BUTTON => {
                if let Some(button) = translate::button(raw.a) {
                    events.push(match raw.b {
                        0 => Event::PointerReleased(button, self.pointer),
                        1 => Event::PointerPressed(button, self.pointer),
                        _ => Event::PointerCancelled(button),
                    });
                }
            }
            PINCH => translate::pinch(&mut self.pinch_scale, raw.a != 0, raw.x, events),
            AXIS => self.scroll.axis(raw.a, raw.x, raw.time),
            AXIS_DISCRETE => self.scroll.steps(raw.a, raw.b),
            AXIS_SOURCE => self.scroll.source(raw.a),
            AXIS_STOP => self.scroll.stop(raw.time),
            FRAME => self.scroll.frame(events),
            LEAVE => self.scroll.leave(events),
            FOCUS if raw.a != 0 => events.push(Event::FocusGained),
            FOCUS => {
                self.repeat.clear();
                self.modifiers = Default::default();
                events.push(Event::FocusLost);
            }
            CLOSE => {
                events.push(Event::Closed);
                return false;
            }
            PREEDIT => {
                let (start, length) = translate::preedit(text, raw.a, raw.b);
                events.push(Event::TextEditing { text: text.into(), start, length });
            }
            COMMIT => events.push(Event::TextInput(text.into())),
            PASTE => events.push(Event::Paste(text.to_owned())),
            RELATIVE => self.motion = (self.motion.0 + raw.x, self.motion.1 + raw.y),
            DRAG => events.push(Event::FileDragMoved((raw.x, raw.y))),
            DRAG_END => events.push(Event::FileDragEnded),
            // the input method deletes around the caret in the surrounding text it was sent: as key presses
            DELETE => {
                let (back, forward) = self.surrounding.as_ref().map_or((0, 0), |(text, cursor)| translate::deletes(text, *cursor, raw.a as usize, raw.b as usize));
                for key in std::iter::repeat_n(input::Key::Backspace, back).chain(std::iter::repeat_n(input::Key::Delete, forward)) {
                    events.push(Event::KeyPressed(key));
                    events.push(Event::KeyReleased(key));
                }
            }
            VISIBLE => {
                self.visible = raw.a != 0;
                events.push(Event::VisibilityChanged(self.visible));
            }
            _ => {}
        }
        true
    }

    /// Returns a cloneable handle to send to workers that need to wake the host.
    /// Publish work before calling the handle. The host can process it after its wait returns.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// fn worker(window: &pxui_wayland::Window) -> std::thread::JoinHandle<()> {
    ///     let waker = window.waker();
    ///     std::thread::spawn(move || waker.wake())
    /// }
    /// let _: fn(&pxui_wayland::Window) -> std::thread::JoinHandle<()> = worker;
    /// ```
    pub fn waker(&self) -> Waker {
        self.waker.clone()
    }

    /// Also wake `wait` when `fd` (the accessibility bus connection) is readable; -1 stops, and so does the other end when it closes.
    pub fn set_wake_fd(&mut self, fd: i32) {
        if let Ok(raw) = self.live() {
            // SAFETY: a live window; the shim only polls the descriptor.
            unsafe { rw_set_wake_fd(raw, fd) };
        }
    }

    /// Also wake `wait` when `fd` is readable: the app's own descriptor, such as a compositor's client socket. -1 stops.
    /// `wait` does not read it, so the caller serves it before waiting again.
    /// Allocates: never.
    pub fn set_watch_fd(&mut self, fd: i32) {
        if let Ok(raw) = self.live() {
            // SAFETY: a live window; the shim only polls the descriptor.
            unsafe { rw_set_watch_fd(raw, fd) };
        }
    }

    /// The compositor's keymap (XKB text, without a terminating zero) when the last `pump` brought a new one: what a
    /// compositor hands its own clients so that the evdev codes of `pump_with` mean the same to them.
    /// Allocates: never.
    pub fn take_keymap(&mut self) -> Option<&[u8]> {
        let mut text = std::ptr::null();
        // SAFETY: a live window; the shim keeps the text until a later dispatch, which needs the window again.
        unsafe {
            let length = rw_take_keymap(self.live().ok()?, &mut text);
            (length > 0).then(|| std::slice::from_raw_parts(text.cast(), length))
        }
    }

    /// Asks the compositor to leave its own shortcuts (Super and Alt+Tab included) to this window while it has the
    /// keyboard. The user may still refuse. False when the compositor has no keyboard-shortcuts-inhibit protocol.
    pub fn inhibit_shortcuts(&mut self, enabled: bool) -> Result<bool, Error> {
        // SAFETY: a live window.
        Ok(unsafe { rw_inhibit_shortcuts(self.live()?, i32::from(enabled)) } != 0)
    }

    /// Changes the title without changing the app id. A NUL or a destroyed window is an error.
    /// Allocates: to copy the title or report an error.
    /// Panics: never.
    ///
    /// ```
    /// fn example(window: &mut pxui_wayland::Window) -> Result<(), pxui_wayland::Error> {
    ///     window.set_title("Document")?;
    ///     Ok(())
    /// }
    /// let _ = example;
    /// ```
    pub fn set_title(&mut self, title: &str) -> Result<(), Error> {
        let title = CString::new(title).map_err(|_| "title contains a NUL byte".to_owned())?;
        // SAFETY: Wayland copies the string before returning.
        unsafe { rw_set_title(self.live()?, title.as_ptr()) };
        self.title = title;
        Ok(())
    }

    /// Returns the last title supplied by the app. Fails after destruction.
    /// Allocates: only on error.
    /// Panics: never.
    ///
    /// ```
    /// fn example(window: &mut pxui_wayland::Window) -> Result<(), pxui_wayland::Error> {
    ///     let _title = window.title()?;
    ///     Ok(())
    /// }
    /// let _ = example;
    /// ```
    pub fn title(&self) -> Result<&str, Error> {
        self.live()?;
        self.title.to_str().map_err(|error| error.to_string())
    }

    /// Reports fullscreen as confirmed by the last compositor configure. Fails after destruction.
    /// Allocates: only on error.
    /// Panics: never.
    ///
    /// ```
    /// fn example(window: &mut pxui_wayland::Window) -> Result<(), pxui_wayland::Error> {
    ///     let _confirmed = window.fullscreen()?;
    ///     Ok(())
    /// }
    /// let _ = example;
    /// ```
    pub fn fullscreen(&self) -> Result<bool, Error> {
        // SAFETY: reads the live window's last acknowledged configure.
        Ok(unsafe { rw_fullscreen(self.live()?) } != 0)
    }

    /// Asks the compositor to cover the output with the window, or to restore it. A later `pump` announces the size.
    pub fn set_fullscreen(&mut self, enabled: bool) -> Result<(), Error> {
        // SAFETY: a live window.
        unsafe { rw_set_fullscreen(self.live()?, i32::from(enabled)) };
        Ok(())
    }

    /// Sleeps until an event arrives, a key repeat is due or `deadline` (seconds on the `time` clock) passes;
    /// `None` waits for an event. The events are then ready for the next `pump`.
    pub fn wait(&mut self, deadline: Option<f64>) {
        let Ok(raw) = self.live() else { return };
        let deadline = match (deadline, self.repeat.deadline()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let timeout = deadline.map_or(-1, |at| ((at - self.time()).max(0.0) * 1000.0).ceil().min(f64::from(i32::MAX)) as i32);
        // a portal answer already read off its descriptor would not wake the poll
        let timeout = if self.portal.as_ref().is_some_and(portal::Portal::buffered) { 0 } else { timeout };
        // SAFETY: a live window. A lost connection is reported by the next pump.
        unsafe { rw_dispatch(raw, timeout, self.wake_receiver.as_raw_fd()) };
        // Clear only once the notification arrives, even if another source ended the wait first.
        if self.waker.inner.pending.load(Ordering::Acquire) && self.wake_receiver.recv(&mut [0]).is_ok() {
            self.waker.inner.pending.swap(false, Ordering::AcqRel);
        }
    }

    /// Whether the compositor invites a frame: no wl_surface.frame callback is in flight. Frame-paced hosts draw only
    /// then, so a hidden, minimised or suspended surface (which gets no callbacks) draws and commits nothing. A
    /// callback arrives as an event, so `wait` wakes for it. False for a destroyed window.
    /// Allocates: never.
    pub fn frame_ready(&self) -> bool {
        // SAFETY: a live window.
        self.raw.is_some_and(|raw| unsafe { rw_frame_ready(raw.as_ptr()) } != 0)
    }

    /// Asks for the next frame callback, and wp_presentation feedback, with the surface's next commit. Call it right
    /// before the GPU present of a frame, which makes that commit; until the callback is done `frame_ready` is false.
    /// Allocates: never on the Rust side (libwayland allocates the callback and feedback proxies).
    pub fn request_frame(&mut self) {
        if let Ok(raw) = self.live() {
            // SAFETY: a live window.
            unsafe { rw_request_frame(raw) };
        }
    }

    /// A whole picture of the window painted by the processor, for the time the graphics driver takes to open. `paint` gets rows of
    /// the given number of bytes, four bytes a pixel, blue first, at `extent().drawable`; what they held before is undefined. Call
    /// it only while `frame_ready`; it asks for the next frame callback itself. Not once graphics are open on this window: a driver
    /// that synchronises the surface explicitly has made such a picture a protocol error, which ends the connection.
    /// False when it cannot show one now, or any more; the next frame of the GPU then shows everything.
    /// Allocates: the first time, and after a resize.
    pub fn present_pixels(&mut self, paint: &mut dyn FnMut(&mut [u8], usize)) -> Result<bool, Error> {
        let raw = self.live()?;
        let (width, height) = self.extent.drawable;
        let (Ok(width), Ok(height)) = (i32::try_from(width), i32::try_from(height)) else { return Ok(false) };
        let mut slot = 0;
        // SAFETY: a live window and an out-slot.
        let rows = unsafe { rw_early(raw, width, height, &mut slot) };
        if rows.is_null() { return Ok(false); }
        // SAFETY: the shim maps height rows of width pixels, which the compositor does not read until they are presented.
        paint(unsafe { std::slice::from_raw_parts_mut(rows, width as usize * height as usize * 4) }, width as usize * 4);
        // SAFETY: a live window and the slot it gave.
        unsafe { rw_request_frame(raw); rw_present_early(raw, slot) };
        Ok(true)
    }

    /// The GPU presents this window from now on (pxui_host says so at each present): the memory of `present_pixels` goes back as soon as the compositor has let go of it.
    /// Allocates: never.
    pub fn end_pixels(&mut self) {
        // SAFETY: a live window.
        if let Ok(raw) = self.live() { unsafe { rw_early_over(raw) }; }
    }

    /// Asks the compositor to minimise the window (xdg_toplevel.set_minimized; it may ignore the request). A
    /// minimised surface gets no frame callbacks, so a frame-paced host stops drawing until it is shown again.
    pub fn minimize(&mut self) -> Result<(), Error> {
        // SAFETY: a live window.
        unsafe { rw_minimize(self.live()?) };
        Ok(())
    }

    /// Frame callback and presentation feedback counters (all zero for a destroyed window).
    /// Allocates: never.
    pub fn frame_stats(&self) -> FrameStats {
        let Some(raw) = self.raw else { return FrameStats::default() };
        let mut out = [0u64; 8];
        // SAFETY: a live window; eight u64 out-slots.
        unsafe { rw_frame_stats(raw.as_ptr(), out.as_mut_ptr()) };
        FrameStats { callbacks: out[0], requests: out[1], presented: out[2], discarded: out[3], presented_ns: out[4],
            refresh_ns: out[5], flags: out[6] as u32, clock: out[7] as u32 }
    }

    /// Logical size in points.
    pub fn size(&self) -> (i64, i64) {
        self.extent.logical
    }

    pub fn extent(&self) -> Extent {
        self.extent
    }

    /// Drawable pixels per logical point: the compositor's fractional scale (e.g. 1.25), else the integer
    /// scale of the outputs the window is on.
    pub fn scale(&self) -> f64 {
        f64::from(self.scale120) / 120.0
    }

    /// Seconds since the window opened.
    pub fn time(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    pub fn vsync(&self) -> bool {
        self.vsync
    }

    /// Window coordinates per logical point: Wayland surface coordinates are logical points.
    pub fn unit(&self) -> f64 {
        1.0
    }

    /// Drawable pixels per logical point as the compositor reports it.
    pub fn pixel_density(&self) -> Result<f64, Error> {
        self.live()?;
        Ok(self.scale())
    }

    /// The `WaylandLayer` a Vulkan backend presents to. Destroy GPU surfaces made from it before the window.
    pub fn token(&mut self) -> Result<Token, Error> {
        self.live()?;
        Ok(self.token.clone())
    }

    /// The optional protocols the compositor offered.
    pub fn protocols(&self) -> Result<Protocols, Error> {
        // SAFETY: a live window.
        Ok(Protocols(unsafe { rw_protocols(self.live()?) }))
    }

    /// Sets the windowed size in logical points, respecting the minimum. The next pump announces
    /// size changes. While fullscreen, this sets the size to restore if the compositor leaves it open.
    pub fn resize(&mut self, width: i64, height: i64) -> Result<(), Error> {
        let raw = self.live()?;
        let (w, h) = (dimension(width)?, dimension(height)?);
        // SAFETY: a live window.
        unsafe { rw_resize(raw, w, h) };
        self.read_state();
        Ok(())
    }

    /// Sets the windowed minimum in logical points and grows a smaller window to fit.
    /// Zero clears that axis. Fails for a destroyed window or dimensions outside 0..=i32::MAX.
    /// Allocates: only on error.
    /// Panics: never.
    ///
    /// ```
    /// fn example(window: &mut pxui_wayland::Window) -> Result<(), pxui_wayland::Error> {
    ///     window.set_min_size(320, 200)?;
    ///     Ok(())
    /// }
    /// let _ = example;
    /// ```
    pub fn set_min_size(&mut self, width: i64, height: i64) -> Result<(), Error> {
        let minimum = |n| if n == 0 { Ok(0) } else { dimension(n) };
        let (w, h) = (minimum(width)?, minimum(height)?);
        // SAFETY: a live window and nonnegative dimensions.
        unsafe { rw_set_min_size(self.live()?, w, h) };
        self.read_state();
        Ok(())
    }

    /// Returns the requested minimum in logical points, zero on unrestricted axes.
    /// This survives toggling user resizing. Fails after destruction.
    /// Allocates: only on error.
    /// Panics: never.
    ///
    /// ```
    /// fn example(window: &mut pxui_wayland::Window) -> Result<(), pxui_wayland::Error> {
    ///     let _size = window.min_size()?;
    ///     Ok(())
    /// }
    /// let _ = example;
    /// ```
    pub fn min_size(&self) -> Result<(i64, i64), Error> {
        let (mut width, mut height) = (0, 0);
        // SAFETY: a live window and two writable dimensions.
        unsafe { rw_min_size(self.live()?, &mut width, &mut height) };
        Ok((i64::from(width), i64::from(height)))
    }

    /// Reports whether the window permits user resizing. Fails after destruction.
    /// Allocates: only on error.
    /// Panics: never.
    ///
    /// ```
    /// fn example(window: &mut pxui_wayland::Window) -> Result<(), pxui_wayland::Error> {
    ///     let _enabled = window.resizable()?;
    ///     Ok(())
    /// }
    /// let _ = example;
    /// ```
    pub fn resizable(&self) -> Result<bool, Error> {
        // SAFETY: reads the live window's sizing policy.
        Ok(unsafe { rw_resizable(self.live()?) } != 0)
    }

    /// Enables user resizing with the configured minimum or fixes the current windowed size.
    pub fn set_resizable(&mut self, enabled: bool) -> Result<(), Error> {
        // SAFETY: a live window.
        unsafe { rw_set_resizable(self.live()?, i32::from(enabled)) };
        Ok(())
    }

    /// Through cursor-shape-v1, else from the XCursor theme (`XCURSOR_THEME`, `XCURSOR_SIZE`); with neither the
    /// compositor keeps its own cursor.
    pub fn set_cursor(&mut self, shape: CursorShape) -> Result<(), Error> {
        let raw = self.live()?;
        if self.cursor_shape == Some(shape) {
            return Ok(());
        }
        // wp_cursor_shape_device_v1.shape: default, text, ew-resize, ns-resize
        let native = match shape {
            CursorShape::Default => 1,
            CursorShape::Text => 9,
            CursorShape::HorizontalResize => 26,
            CursorShape::VerticalResize => 27,
            CursorShape::Grab => 16,
            CursorShape::Grabbing => 17,
            CursorShape::NeswResize => 28,
            CursorShape::NwseResize => 29,
            CursorShape::Hidden => 0,
            CursorShape::Picture => if self.cursor_picture { -1 } else { 1 },
            CursorShape::Native(code) => i32::try_from(code).ok().filter(|code| (1..=34).contains(code)).unwrap_or(1),
        };
        // SAFETY: a live window.
        unsafe { rw_set_cursor(raw, native) };
        self.cursor_shape = Some(shape);
        Ok(())
    }

    /// The picture `CursorShape::Picture` shows, replacing the last one at once if it is on screen. `pixels` are
    /// premultiplied ARGB8888 rows `stride` bytes apart, `size` of them at most 256 each way; it covers `logical`
    /// points with the pointer at `hotspot` in them. The first picture makes the buffers; later ones allocate nothing.
    pub fn set_cursor_picture(&mut self, pixels: &[u8], stride: usize, size: (u32, u32), logical: (i32, i32), hotspot: (i32, i32)) -> Result<(), Error> {
        let raw = self.live()?;
        let row = size.0 as usize * 4;
        let bytes = (size.1 as usize).saturating_sub(1) * stride + row;
        if size.0 == 0 || size.1 == 0 || size.0 > 256 || size.1 > 256 || stride < row || pixels.len() < bytes || logical.0 < 1 || logical.1 < 1 {
            return Err("the cursor picture is empty, too large or short of pixels".into());
        }
        // SAFETY: a live window; the rows read lie inside `pixels`, checked above, and the call keeps no pointer.
        let failed = unsafe { rw_set_cursor_picture(raw, pixels.as_ptr(), stride, size.0 as i32, size.1 as i32, logical.0, logical.1, hotspot.0, hotspot.1) };
        if failed != 0 {
            return Err("the compositor offers no shared memory for a cursor".into());
        }
        if !self.cursor_picture && self.cursor_shape == Some(CursorShape::Picture) {
            self.cursor_shape = None; // the arrow stood in for it
        }
        self.cursor_picture = true;
        Ok(())
    }

    /// Reports the dead keys and compose sequences this window composes itself as an input method's composition:
    /// TextEditing with a mark while one is open, then its text, or an empty TextEditing where the last key does not fit,
    /// which then types nothing. For what is told of composing, a web page for one; off, only the keys and the text.
    pub fn set_compose_preview(&mut self, enabled: bool) {
        if let Ok(raw) = self.live() {
            // SAFETY: a live window.
            unsafe { rw_set_compose_preview(raw, i32::from(enabled)) };
        }
    }

    /// Text input runs only while a text field has focus: `Some((region, cursor))` (logical points, `cursor` an
    /// x offset into the region) starts it and places the input method's caret there, `None` stops it. Typed
    /// text arrives as TextInput, the input method's composition as TextEditing and its result as TextInput. A key read
    /// together with a press before it brings its text also without a text field: that press may focus one.
    pub fn set_text_input(&mut self, area: Option<((i64, i64, i64, i64), i64)>) -> Result<(), Error> {
        self.set_text_input_with_privacy(area, false)
    }

    /// Typed text without an input method: while on, the input method is off and the keys give their own characters as
    /// TextInput. For a secret field, and for a place that takes typing but must not be composed in, such as a web page
    /// with no field focused. Dead keys and compose sequences are composed by xkbcommon, as the locale spells them.
    /// `set_text_input` turns it off.
    pub fn set_key_text(&mut self, on: bool) -> Result<(), Error> {
        let raw = self.live()?;
        if on {
            self.text_input = true;
            self.key_text = true;
            // SAFETY: a live window.
            unsafe { rw_set_text_input(raw, 0, 0, 0, 1, 1, 0) };
        } else if std::mem::take(&mut self.key_text) {
            self.text_input = false;
        }
        Ok(())
    }

    /// Ends what the input method is composing, for a focus that moved where PXUI does not see it, another field of a web
    /// page for one. Text input stays as it is; the composition shown arrives as an empty TextEditing.
    pub fn reset_text_input(&mut self) -> Result<(), Error> {
        let raw = self.live()?;
        // SAFETY: a live window.
        unsafe { rw_reset_text_input(raw) };
        Ok(())
    }

    /// Password input requests sensitive, hidden text and withholds surrounding text.
    pub fn set_text_input_with_privacy(&mut self, area: Option<((i64, i64, i64, i64), i64)>, secure: bool) -> Result<(), Error> {
        let raw = self.live()?;
        let clamp = |v: i64| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        self.text_input = area.is_some();
        self.key_text = false;
        let ((x, y, _, height), cursor) = area.unwrap_or(((0, 0, 0, 0), 0));
        // SAFETY: a live window.
        unsafe { rw_set_text_input(raw, i32::from(area.is_some()), clamp(x.saturating_add(cursor)), clamp(y), 1, clamp(height), i32::from(secure)) };
        Ok(())
    }

    /// The focused text's content around the caret, `cursor` and `anchor` byte offsets into it (`None`: none): an
    /// input method reads it (text-input-v3 surrounding text) and may delete around the caret, which arrives as
    /// Backspace and Delete presses. Beyond the protocol's 4000 bytes only the part around the caret is sent.
    pub fn set_surrounding_text(&mut self, text: Option<(&str, usize, usize)>) -> Result<(), Error> {
        let raw = self.live()?;
        self.surrounding = None;
        let sent = match text {
            None => None,
            Some((text, cursor, anchor)) => {
                let (start, end) = translate::surrounding_range(text, cursor, anchor);
                let part = CString::new(&text[start..end]).map_err(|_| "surrounding text contains a NUL byte".to_owned())?;
                let at = |offset: usize| (offset.clamp(start, end) - start) as i32;
                Some((part, at(cursor), at(anchor)))
            }
        };
        let (pointer, cursor, anchor) = sent.as_ref().map_or((std::ptr::null(), 0, 0), |(p, c, a)| (p.as_ptr(), *c, *a));
        // SAFETY: a live window; the shim copies the text.
        if unsafe { rw_set_surrounding(raw, pointer, cursor, anchor) } != 0 {
            return Err("out of memory".to_owned());
        }
        self.surrounding = sent.map(|(part, cursor, _)| (part.into_string().unwrap_or_default(), cursor as usize));
        Ok(())
    }

    /// Accepts encoded PNG, JPEG and TIFF drops when no file list is offered.
    /// Off by default. Fails after destruction. Read the result with `take_dropped_image`.
    /// Allocates: only on error.
    /// Panics: never.
    ///
    /// ```
    /// fn example(window: &mut pxui_wayland::Window) -> Result<(), pxui_wayland::Error> {
    ///     window.set_image_drops(true)?;
    ///     Ok(())
    /// }
    /// let _ = example;
    /// ```
    pub fn set_image_drops(&mut self, enabled: bool) -> Result<(), Error> {
        // SAFETY: sets a flag on the live window.
        unsafe { rw_set_image_drops(self.live()?, i32::from(enabled)) };
        Ok(())
    }

    /// Takes the last encoded image dropped in this pump and its position in logical points.
    /// Read once on FileDragEnded, before the next pump. Images over 20 MiB are rejected.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// fn example(window: &mut pxui_wayland::Window) -> Result<(), pxui_wayland::Error> {
    ///     let _image = window.take_dropped_image();
    ///     Ok(())
    /// }
    /// let _ = example;
    /// ```
    pub fn take_dropped_image(&mut self) -> Option<((f64, f64), file_access_sys::ClipboardMedia)> {
        self.dropped_image.take()
    }

    /// Offers `text` as the clipboard selection. Fails without a data device.
    pub fn clipboard_set_text(&mut self, text: &str) -> Result<(), Error> {
        clipboard_set(self.live()?, text.as_bytes(), None)
    }

    /// Drags a link out of the window: `uri` goes to other programs as a URI list and as text, for them to copy. Call while the left
    /// button is held and the pointer has moved far enough. The drag takes the pointer, so the press ends with a
    /// `PointerCancelled` in the next `pump` and never as a click.
    ///
    /// False when no drag began: no button is held, a drag is under way, or `uri` is empty, over 8 KiB or has a line break.
    /// Allocates: a copy of `uri`.
    pub fn start_uri_drag(&mut self, uri: &str) -> bool {
        self.live().is_ok_and(|window| {
            // SAFETY: the live window copies these bytes before returning.
            unsafe { rw_start_uri_drag(window, uri.as_ptr().cast(), uri.len()) != 0 }
        })
    }

    /// Whether the last link dragged out was taken, once: true when a program took it, false when it was dropped where nothing takes
    /// it, was called off, or the system refused the drag. None until then. Ask after each `pump`.
    /// Allocates: never.
    pub fn take_uri_drag_result(&mut self) -> Option<bool> {
        let window = self.live().ok()?;
        // SAFETY: the window is live and confined to this event thread.
        let result = unsafe { rw_take_uri_drag_result(window) };
        (result != 0).then_some(result > 0)
    }

    /// Offers an encoded image as the clipboard selection, of the type `mime` ("image/png").
    pub fn clipboard_set_image(&mut self, mime: &str, bytes: &[u8]) -> Result<(), Error> {
        clipboard_set(self.live()?, bytes, Some(mime))
    }

    /// Claims the seat clipboard with several MIME representations of the same item.
    /// Copies up to eight distinct MIME types and 10 MiB in total. Needs a current input serial.
    pub fn set_clipboard_formats(&mut self, formats: &[(&str, &[u8])]) -> Result<(), Error> {
        if formats.is_empty() || formats.len() > 8 {
            return Err("invalid clipboard format count".to_owned());
        }
        let raw = self.live()?;
        let mut names: [Option<CString>; 8] = Default::default();
        for (i, (mime, _)) in formats.iter().enumerate() {
            names[i] = Some(CString::new(*mime).map_err(|_| "invalid clipboard MIME type".to_owned())?);
        }
        let data: [ClipboardFormat; 8] = std::array::from_fn(|i| {
            let mime = names[i].as_ref().map_or(std::ptr::null(), |name| name.as_ptr());
            let data = formats.get(i).map_or(&[][..], |(_, data)| *data);
            ClipboardFormat { mime, bytes: data.as_ptr(), len: data.len() }
        });
        // SAFETY: the live shim copies the MIME strings and their bounded byte slices synchronously.
        match unsafe { rw_clipboard_set_formats(raw, data.as_ptr(), formats.len()) } {
            0 => Ok(()),
            4 => Err("out of memory".to_owned()),
            _ => Err("cannot set clipboard formats".to_owned()),
        }
    }

    /// The clipboard's types when it changed since the last call: another client copied, or this window did. For a host of
    /// other programs, which passes them on; a selection it forwards itself is not reported.
    pub fn take_selection(&mut self) -> Option<Vec<String>> {
        let raw = self.live().ok()?;
        let mut mimes = std::ptr::null();
        // SAFETY: a live window; the types are copied before the next call into the shim.
        if unsafe { rw_take_selection(raw, &mut mimes) } == 0 { return None; }
        let mimes = unsafe { CStr::from_ptr(mimes) }.to_string_lossy();
        Some(mimes.lines().map(str::to_owned).collect())
    }

    /// Has the clipboard's owner write it as `mime` into `fd`, which closes at the end. Nothing is written when the
    /// clipboard is empty or is one this window forwards.
    pub fn receive_selection(&mut self, mime: &str, fd: OwnedFd) {
        let (Ok(raw), Ok(mime)) = (self.live(), CString::new(mime)) else { return };
        // SAFETY: a live window; the shim takes the descriptor.
        unsafe { rw_receive_selection(raw, mime.as_ptr(), fd.into_raw_fd()) }
    }

    /// Offers a hosted program's clipboard to the other clients. What they read arrives through
    /// `take_selection_request`. No types withdraw it.
    pub fn forward_selection(&mut self, mimes: &[String]) -> Result<(), Error> {
        let mimes = CString::new(mimes.join("\n")).map_err(|_| "a clipboard type contains a NUL byte".to_owned())?;
        // SAFETY: a live window; the shim copies the types.
        match unsafe { rw_forward_selection(self.live()?, mimes.as_ptr()) } {
            0 => Ok(()),
            _ => Err("the compositor offers no wl_data_device_manager".to_owned()),
        }
    }

    /// The oldest unanswered read of the forwarded selection: write it as that type into the descriptor.
    pub fn take_selection_request(&mut self) -> Option<(String, OwnedFd)> {
        let raw = self.live().ok()?;
        let mut mime = std::ptr::null_mut();
        // SAFETY: a live window; the shim hands over the descriptor and the type.
        let fd = unsafe { rw_take_request(raw, &mut mime) };
        if fd < 0 { return None; }
        let copied = unsafe { CStr::from_ptr(mime) }.to_string_lossy().into_owned();
        unsafe { rw_event_free(mime) };
        Some((copied, unsafe { OwnedFd::from_raw_fd(fd) }))
    }

    /// Claims the seat's primary selection with selected text and the latest input serial.
    /// Fails without the primary-selection protocol or for empty or oversized text. This leaves the clipboard unchanged.
    pub fn set_primary_selection(&mut self, text: &str) -> Result<(), Error> {
        let raw = self.live()?;
        // SAFETY: the live shim copies the bounded byte slice before this call returns.
        match unsafe { rw_primary_set_text(raw, text.as_ptr().cast(), text.len()) } {
            0 => Ok(()),
            4 => Err("out of memory".to_owned()),
            _ => Err("cannot set the primary selection".to_owned()),
        }
    }

    /// Asks the primary selection's owner to write text into the descriptor, which closes on completion.
    /// Call in response to a paste action. No data is written if there is no primary text offer.
    pub fn receive_primary_selection(&mut self, fd: OwnedFd) {
        let Ok(raw) = self.live() else { return };
        // SAFETY: the live shim takes the descriptor and closes it after use.
        unsafe { rw_receive_primary_text(raw, fd.into_raw_fd()) }
    }

    /// The clipboard's text read synchronously through this window's seat, waiting at most a second for the
    /// owning client; empty when the clipboard holds no text. `request_paste` is the non-blocking form.
    pub fn clipboard_get_text(&mut self) -> Result<String, Error> {
        // SAFETY: a live window; the returned text is copied, then released to the shim.
        let text = unsafe { rw_clipboard_get(self.live()?, 1000) };
        if text.is_null() {
            return Ok(String::new());
        }
        let copied = unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned();
        unsafe { rw_event_free(text) };
        Ok(copied)
    }

    /// Whether the clipboard holds text a paste would deliver, without reading it. A window without keyboard focus
    /// only knows its own text.
    /// Allocates: never.
    pub fn clipboard_has_text(&self) -> bool {
        // SAFETY: a live window.
        self.raw.is_some_and(|raw| unsafe { rw_clipboard_has_text(raw.as_ptr()) } != 0)
    }

    /// Asks for the clipboard's text: exactly one `Event::Paste` arrives with a later `pump` (empty when the
    /// clipboard holds no text). Wayland reads the selection through a pipe, so the paste cannot be synchronous.
    pub fn request_paste(&mut self) -> Result<PasteSource, Error> {
        self.request_paste_with_media(false)
    }

    /// Requests media (when enabled and offered) or falls back to the usual text paste.
    pub fn request_paste_with_media(&mut self, media: bool) -> Result<PasteSource, Error> {
        // SAFETY: a live window.
        Ok(match unsafe { rw_request_paste(self.live()?, i32::from(media)) } {
            0 => PasteSource::Selection,
            1 => PasteSource::Own,
            _ => PasteSource::Empty,
        })
    }

    /// Moves the rich paste from the most recent pump out of the window once.
    pub fn take_media_paste(&mut self) -> Option<file_access_sys::ClipboardMedia> {
        self.pasted_media.take()
    }

    /// Hide the cursor, lock the pointer and report relative motion (fly cameras) through `take_motion`. Without
    /// pointer-constraints-v1 and relative-pointer-v1 the deltas degrade to absolute motion, which stops at the edge.
    pub fn set_relative_mouse(&mut self, enabled: bool) -> Result<(), Error> {
        // SAFETY: a live window.
        let missing = unsafe { rw_set_relative(self.live()?, i32::from(enabled)) };
        self.relative = enabled.then_some(missing & 2 == 0);
        self.motion = (0.0, 0.0);
        Ok(())
    }

    /// The pointer motion (logical points) accumulated in relative mode since the last call.
    pub fn take_motion(&mut self) -> (f64, f64) {
        std::mem::take(&mut self.motion)
    }

    /// Accepted for pxui_sdl parity: a Wayland client draws its whole surface, so there is no native background.
    pub fn set_background(&mut self, color: (f64, f64, f64)) -> Result<(), Error> {
        let _ = color;
        self.live().map(drop)
    }

    /// Ends `hidden`: a Wayland window appears with its first present.
    pub fn show(&mut self) -> Result<(), Error> {
        self.live()?;
        self.hidden = false;
        Ok(())
    }

    /// Accepted for pxui_sdl parity: `pump` re-reads size and scale every time.
    pub fn announce_change(&mut self) {}

    /// Re-reads size and scale.
    pub fn sync(&mut self) -> Result<(), Error> {
        self.live()?;
        self.read_state();
        Ok(())
    }

    /// Starts the session portal monitor on first use and returns its cached appearance
    /// (0 unknown, 1 light, 2 dark) and reduced motion. Changes wake the window's event loop.
    /// Allocates: to start the monitor.
    /// Panics: never.
    ///
    /// ```
    /// fn current(window: &mut pxui_wayland::Window) -> (u32, bool) { window.system_preferences() }
    /// let _ = current;
    /// ```
    pub fn system_preferences(&mut self) -> (u32, bool) {
        if self.raw.is_none() { return (0, false); }
        if self.system_preferences.as_ref().is_none_or(|monitor| monitor.as_ref().is_some_and(Preferences::ended)) {
            let waker = self.waker();
            self.system_preferences = Some(Preferences::open(Box::new(move || waker.wake())).ok());
        }
        self.system_preferences.as_ref().and_then(Option::as_ref)
            .map_or((0, false), Preferences::snapshot)
    }

    /// Opens a file dialog through the XDG desktop portal and returns at once with its id, as pxui_sdl does; a later
    /// `pump` delivers `Event::FileDialog` with the same id: the chosen paths, none when cancelled, or an error.
    /// `pattern` lists extensions separated by semicolons ("png;jpg"), or "*". At most 8 dialogs are open at once.
    /// Fails with `NO_FILE_DIALOG` when no portal is on the session bus (WSL has none); the editor keeps working.
    pub fn show_dialog(&mut self, filters: &[DialogFilter], default_location: Option<&str>, kind: DialogKind) -> Result<i64, Error> {
        let raw = self.live()?;
        let portal = match &mut self.portal {
            Some(portal) => portal,
            None => self.portal.insert(portal::Portal::connect(None)?),
        };
        // SAFETY: a live window; the handle string is copied before anything else touches the window.
        let handle = unsafe { rw_exported_handle(raw) };
        let parent = if handle.is_null() { String::new() } else { format!("wayland:{}", unsafe { CStr::from_ptr(handle) }.to_string_lossy()) };
        let id = portal::next_dialog();
        portal.show(id, &parent, filters, default_location, kind)?;
        // SAFETY: a live window; the shim only polls the descriptor, which the portal keeps open with the window.
        unsafe { rw_set_portal_fd(raw, portal.fd()) };
        Ok(id)
    }

    /// False while opened hidden and not shown, or while the compositor has suspended the window (xdg_toplevel
    /// `suspended`, e.g. fully covered).
    pub fn visible(&mut self) -> Result<bool, Error> {
        self.live()?;
        Ok(self.visible && !self.hidden)
    }

    /// Invalidates the token and closes the window. GPU surfaces made from the token must be destroyed first.
    pub fn destroy(&mut self) -> Result<(), Error> {
        self.waker.inner.alive.store(false, Ordering::Release);
        drop(self.system_preferences.take());
        if let Some(raw) = self.raw.take() {
            self.token.invalidate();
            // SAFETY: the window is live and no longer reachable from self.
            unsafe { rw_close(raw.as_ptr()) };
        }
        Ok(())
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.destroy();
    }
}
