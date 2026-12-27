//! Atomic KMS screen host. Linux only.
#![cfg(target_os = "linux")]
use input::{Event, ScrollPhase};
use ogpu_core::damage::{self, DrmClip};
pub use ogpu_core::render_pass::Rect;
use std::{
    ffi::c_void,
    os::{
        fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd},
        unix::net::UnixDatagram,
    },
    sync::Arc,
    time::Instant,
};
mod key;
mod theme;

pub type Error = &'static str;
/// Presentation interrupted by seat loss. Pump again to receive focus and output changes.
pub const SESSION_CHANGED: Error = "DRM session changed";
/// The card had no memory for this frame. The picture before is still on the screen; present again later, not at once.
pub const OUT_OF_MEMORY: Error = "no memory to show this frame";
/// Window size in logical points and drawable size in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extent {
    pub logical: (i64, i64),
    pub drawable: (i64, i64),
}
/// The pointer to paint over a frame where the screen has no cursor plane, see [`Screen::paint_pointer`]: `side` by
/// `side` pixels with their top left at `at` in the screen's pixels, some of them off it at its edges. `image` changes
/// with the pixels.
#[derive(Clone, Copy, Debug)]
pub struct PaintedPointer {
    pub side: u32,
    pub at: (i32, i32),
    pub image: u64,
}
/// What the screen did with the pointer: commits of its own thread, those of them that took 4 ms or more, the longest,
/// and frames that carried it. `slow_ahead` of the slow moves were sent while a frame was on its way. The ages are of the
/// position on the screen at a refresh, from its newest motion, at `ages` refreshes where the pointer changed or motion
/// waited. `held` moves waited for a refresh, `held_late` of them past it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PointerStats {
    pub moves: u64,
    pub pictures: u64,
    pub slow_moves: u64,
    pub slow_pictures: u64,
    pub longest_ns: u64,
    pub carried: u64,
    pub slow_ahead: u64,
    pub ages: u64,
    pub age_median_ns: u64,
    pub age_p95_ns: u64,
    pub age_worst_ns: u64,
    pub held: u64,
    pub held_late: u64,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameStats {
    pub callbacks: u64,
    pub requests: u64,
    pub presented: u64,
    pub discarded: u64,
    pub presented_ns: u64,
    pub refresh_ns: u64,
    pub flags: u32,
    pub clock: u32,
    /// Flips to a client's own buffer: frames that nobody composited.
    pub direct: u64,
    /// When the GPU had the last frame shown done. 0: nobody knows. 1: it was a client's own buffer.
    pub done_ns: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    Default,
    HorizontalResize,
    VerticalResize,
    Text,
    Grab,
    Grabbing,
    NwseResize,
    NeswResize,
    Hidden,
    /// The last `Window::set_cursor_picture`; the default arrow before the first.
    Picture,
    /// A shape by its wp_cursor_shape_device_v1 code, 1 to 34; others are the arrow. Without a cursor theme the
    /// nearest of the shapes above.
    Native(u32),
}
impl CursorShape {
    // The wp_cursor_shape_device_v1 code of a theme's shape.
    fn code(self) -> u32 {
        match self {
            Self::HorizontalResize => 26,
            Self::VerticalResize => 27,
            Self::Text => 9,
            Self::Grab => 16,
            Self::Grabbing => 17,
            Self::NwseResize => 29,
            Self::NeswResize => 28,
            Self::Native(code) if (1..=34).contains(&code) => code,
            _ => 1,
        }
    }
}
// The plane's own numbers: our glyphs for the eight shapes above, in their order, then these.
const HIDDEN: u32 = 8;
const PICTURE: u32 = 9;
const THEMED: u32 = 10;
// Without a theme: the nearest glyph to a shape.
fn glyph(code: u32) -> u32 {
    match code {
        18 | 25 | 26 | 30 => 1,
        19 | 22 | 27 | 31 => 2,
        9 | 10 => 3,
        16 => 4,
        17 => 5,
        21 | 23 | 29 => 6,
        20 | 24 | 28 => 7,
        _ => 0,
    }
}
fn upload(host: *mut c_void, image: &theme::Image) -> bool {
    // SAFETY: a live host and width x height pixels, read during the call.
    unsafe { pxui_drm_themed(host, image.pixels.as_ptr(), image.width as i32, image.height as i32, image.hot.0, image.hot.1) == 0 }
}
/// The fd is a new reference. Import each index once per output generation.
#[derive(Debug)]
pub struct Dmabuf {
    pub fd: OwnedFd,
    pub width: u32,
    pub height: u32,
    pub fourcc: u32,
    pub stride: u32,
    pub offset: u32,
    pub modifier: u64,
}
#[repr(C)]
#[derive(Default, Copy, Clone)]
struct Snapshot {
    flips: u64,
    stamp: u64,
    period: u64,
    done: u64,
    generation: u32,
    width: u32,
    height: u32,
    active: u32,
    unplugged: u32,
}
#[repr(C)]
#[derive(Default, Copy, Clone)]
struct Raw {
    us: u64,
    x: f64,
    y: f64,
    dx: f64,
    dy: f64,
    kind: u32,
    code: u32,
    down: u32,
    sym: u32,
    utf32: u32,
    mods: [u32; 4],
    steps: [i32; 2],
    text: u32,
    board: u32,
    preview: u32,
    composed: u32,
    repeats: u32,
}

pub use input::seat::{Axis, Input, Keyboard};

// The window owns the opaque pointer. Native calls borrow it synchronously on the opening thread.
unsafe extern "C" {
    fn pxui_drm_switch(host: *mut c_void, vt: i32) -> i32;
    fn pxui_drm_now() -> u64;
    fn pxui_drm_vrr(host: *mut c_void, on: i32) -> i32;
    fn pxui_drm_open() -> *mut c_void;
    fn pxui_drm_set_compose_preview(host: *mut c_void, enabled: i32);
    fn pxui_drm_suspend(host: *mut c_void, suspend: i32);
    fn pxui_drm_close(host: *mut c_void);
    fn pxui_drm_pump(host: *mut c_void, state: *mut Snapshot) -> i32;
    fn pxui_drm_next(host: *mut c_void, event: *mut Raw) -> i32;
    fn pxui_drm_wait(host: *mut c_void, wake: i32, extra: i32, watch: i32, ns: i64) -> i32;
    fn pxui_drm_cursor(host: *mut c_void, shape: u32, x: i32, y: i32) -> i32;
    fn pxui_drm_track(host: *mut c_void, x: f64, y: f64, max_x: f64, max_y: f64, scale: f64, relative: i32, carry: i32);
    fn pxui_drm_pointer_stats(host: *mut c_void, out: *mut PointerStats);
    fn pxui_drm_themed(host: *mut c_void, pixels: *const u32, width: i32, height: i32, hot_x: i32, hot_y: i32) -> i32;
    fn pxui_drm_cursor_side(host: *mut c_void) -> i32;
    fn pxui_drm_picture(host: *mut c_void, pixels: *const u8, stride: usize, width: i32, height: i32, w: i32, h: i32, hot_x: i32, hot_y: i32) -> i32;
    fn pxui_drm_export(
        host: *mut c_void,
        index: u32,
        pitch: *mut u32,
        offset: *mut u32,
        modifier: *mut u64,
    ) -> i32;
    fn pxui_drm_present(
        host: *mut c_void,
        index: u32,
        fence: i32,
        damage: *const DrmClip,
        count: u32,
        out: *mut i32,
        client: *const Client,
    ) -> i32;
}

#[derive(Default)]
struct Seat {
    keyboard: Keyboard,
    modifiers: [u32; 4],
    pos: (f64, f64),
    motion: (f64, f64),
    touching: bool,
    relative: bool,
}
impl Seat {
    fn dispatch(
        &mut self,
        r: Raw,
        limit: (f64, f64),
        events: &mut Vec<Event>,
        raw: &mut dyn FnMut(usize, Input, Option<char>),
    ) {
        let keyboard = match r.board { 1 => Keyboard::Apple, 2 => Keyboard::Remapped, _ => Keyboard::Pc };
        if r.kind == 1 && self.keyboard != keyboard {
            self.keyboard = keyboard;
            raw(events.len(), Input::Keyboard(keyboard), None);
        }
        // A click ends a composition before it lands; a key shows its mark after it.
        let preview = (r.preview != 0).then(|| {
            // What is no character, the end of one, shows nothing. It may be a part of a password: no copy of it is left on
            // the heap.
            let mut bytes = [0; 4];
            let text = char::from_u32(r.preview).map_or("", |mark| mark.encode_utf8(&mut bytes));
            Event::TextEditing { start: i64::from(!text.is_empty()), length: 0, text: text.into() }
        });
        let preview = match preview {
            Some(preview) if r.kind != 1 => {
                events.push(preview);
                None
            }
            preview => preview,
        };
        let event = self.event(r, limit, events);
        events.extend(preview);
        raw(
            events.len(),
            event,
            char::from_u32(r.text).filter(|c| !c.is_control()),
        );
        // Forward the key with its previous state, then any change to the modifiers or group.
        if r.kind == 1 && self.modifiers != r.mods {
            self.modifiers = r.mods;
            raw(events.len(), Input::Modifiers(r.mods), None);
        }
    }
    fn event(&mut self, r: Raw, limit: (f64, f64), events: &mut Vec<Event>) -> Input {
        let time = (r.us / 1000) as u32;
        let pressed = r.down != 0;
        match r.kind {
            1 => {
                let k = key::key(r.code, r.sym, r.utf32);
                // A Backspace that only took back a dead key is no Backspace to a field: it is told by its symbol alone, which
                // a web page, and a compositor for its programs, still has to hear. Programs compose for themselves.
                let k = if r.composed == 1 { input::Key::Unknown(0xff08) } else { k };
                events.push(if pressed { Event::KeyPressed(k) } else { Event::KeyReleased(k) });
                Input::Key {
                    time,
                    key: r.code,
                    pressed,
                    modifiers: self.modifiers,
                }
            }
            2 | 3 => {
                let (x, y) = self.pos;
                let (delta, unaccelerated) = if r.kind == 2 {
                    ((r.x, r.y), (r.dx, r.dy))
                } else {
                    ((r.x - x, r.y - y), (r.x - x, r.y - y))
                };
                if self.relative {
                    self.motion.0 += unaccelerated.0;
                    self.motion.1 += unaccelerated.1;
                } else {
                    self.pos = (
                        (x + delta.0).clamp(0., limit.0),
                        (y + delta.1).clamp(0., limit.1),
                    );
                    events.push(Event::PointerMoved(self.pos));
                }
                Input::Motion {
                    time_us: r.us,
                    position: self.pos,
                    delta,
                    unaccelerated,
                }
            }
            4 => {
                if let Some(b) = key::button(r.code as i32) {
                    events.push(if pressed {
                        Event::PointerPressed(b, self.pos)
                    } else {
                        Event::PointerReleased(b, self.pos)
                    });
                }
                Input::Button {
                    time,
                    button: r.code,
                    pressed,
                }
            }
            _ => {
                let [sx, sy] = r.steps;
                let axis = match r.kind {
                    5 => Axis::Wheel,
                    6 => Axis::Finger,
                    _ => Axis::Continuous,
                };
                let stop = r.x == 0. && r.y == 0. && axis != Axis::Wheel;
                match axis {
                    Axis::Finger => {
                        let phase = if stop {
                            ScrollPhase::Lifted
                        } else if self.touching {
                            ScrollPhase::Moved
                        } else {
                            ScrollPhase::Touched
                        };
                        self.touching = !stop;
                        events.push(Event::TrackpadScrolled {
                            delta: (r.x, -r.y),
                            phase,
                            time: r.us as f64 / 1e6,
                        });
                    }
                    Axis::Wheel => {
                        events.push(Event::Scrolled((sx as f64 / 120., -(sy as f64) / 120.)))
                    }
                    Axis::Continuous => events.push(Event::Scrolled((r.x / 10., -r.y / 10.))),
                }
                Input::Scroll {
                    time,
                    dx: r.x,
                    dy: r.y,
                    discrete120: (sx, sy),
                    axis,
                    stop,
                }
            }
        }
    }
}
/// How `Window::blank_for_sleep` took our picture off the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blank {
    /// The screen is off.
    Off,
    /// The screen is on and black: a small black picture by itself, or no plane.
    Black,
    /// Our framebuffers are gone.
    Removed,
}
/// The press a held key made once more, in the last pump. The seat has no event for it: programs of a compositor repeat keys
/// themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Repeated {
    /// Which of the pump's events is its KeyPressed.
    pub at: usize,
    /// The evdev code.
    pub key: u32,
    /// When it was due, in milliseconds on the clock of the seat's events.
    pub time: u32,
    /// What it types, as pump_with_text lends it for a press.
    pub text: Option<char>,
}
/// The key that is down and repeats, the last one pressed: libinput sends one press. `wait` sleeps until it is due, so nothing
/// runs without one.
struct Repeat {
    period: u64,
    delay: u64,
    held: Raw,
    due: u64,
}
impl Default for Repeat {
    fn default() -> Self {
        Repeat { period: 1_000_000_000 / 25, delay: 600_000_000, held: Raw::default(), due: 0 }
    }
}
impl Repeat {
    /// It may be a letter of a password, which does not stay behind.
    fn stop(&mut self) {
        // SAFETY: an exclusive reference to a plain value.
        unsafe { std::ptr::write_volatile(&mut self.held, Raw::default()) };
    }
    fn deadline(&self) -> Option<u64> {
        (self.held.kind != 0).then_some(self.due)
    }
    /// A key as the seat had it. Another press takes over, and Control, Alt or Super let go would make another key of it.
    fn hear(&mut self, r: &Raw) {
        const SHIFT_AND_CAPS: u32 = 3;
        if r.down != 0 {
            self.stop();
            if r.repeats != 0 && self.period != 0 {
                self.held = *r;
                self.due = r.us * 1000 + self.delay;
            }
        } else if self.held.kind != 0 {
            let (then, now) = (self.held.mods, r.mods);
            if r.code == self.held.code || (then[0] ^ now[0]) & !SHIFT_AND_CAPS != 0 || then[3] != now[3] {
                self.stop();
            }
        }
    }
    /// The held key once it is due. The times are even, whenever the caller comes; one that fell behind gets one, not a burst.
    fn due(&mut self, now: u64) -> Option<Raw> {
        let due = self.deadline().filter(|due| now >= *due)?;
        self.due = if due + self.period > now { due + self.period } else { now + self.period };
        Some(Raw { us: due / 1000, ..self.held })
    }
}
/// Peak render time with gradual decay. Margin tracks deviations from the previous estimate.
#[derive(Default)]
struct Pacing {
    cost: u64,
    jitter: u64,
}
impl Pacing {
    fn sample(&mut self, ns: u64) {
        let ns = ns.min(100_000_000);
        if self.cost != 0 {
            self.jitter = (7 * self.jitter + self.cost.abs_diff(ns)) / 8;
        }
        self.cost = ns.max((self.cost * 15 + ns) / 16);
    }
    fn delay(&self, last: u64, period: u64, now: u64) -> u64 {
        if last == 0 || period == 0 || self.cost == 0 || last > now {
            return 0;
        }
        let lead = self.cost + 250_000 + self.jitter.min(period / 4);
        let remaining = period - (now - last) % period;
        remaining.saturating_sub(lead)
    }
}
#[derive(Default)]
struct Frames {
    direct: bool,
    state: Snapshot,
    stats: FrameStats,
    back: u32,
    requested: bool,
    pending: bool,
    blanked: bool,
    pacing: Pacing,
    vrr: bool,
}
impl Frames {
    fn update(&mut self, next: Snapshot) {
        if next.active == 0 || next.generation != self.state.generation {
            self.stats.discarded += u64::from(self.pending);
            self.pending = false;
            self.requested = false;
            self.blanked = false;
            self.back = 0;
            self.pacing = Pacing::default();
            self.vrr = false;
            self.stats.presented_ns = 0;
        } else if next.flips != self.state.flips && self.pending {
            self.pending = false;
            if !self.direct {
                self.back ^= 1;
            }
            self.stats.presented += 1;
            self.stats.callbacks += 1;
            self.stats.presented_ns = next.stamp;
            self.stats.done_ns = if self.direct { 1 } else { next.done };
            self.stats.flags = if self.direct { 15 } else { 7 };
        }
        self.stats.clock = 1;
        self.stats.refresh_ns = if self.vrr { 0 } else { next.period };
        self.state = next;
    }
    fn ready(&self) -> bool {
        self.state.active != 0 && !self.blanked && !self.requested && !self.pending
    }
}

#[derive(Clone)]
pub struct Waker(Arc<UnixDatagram>);
impl Waker {
    pub fn wake(&self) {
        let _ = self.0.send(&[1]);
    }
}

#[repr(C)]
struct Client {
    modifier: u64,
    fd: i32,
    fence: i32,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    stride: u32,
    offset: u32,
    format: u32,
    overlay: u32,
}

/// Called on connector acquisition with the mode in pixels, physical dimensions in mm
/// (zero if unavailable) and the raw EDID, or an empty slice when unknown.
pub type ScaleSelector = fn((u32, u32), (u32, u32), &[u8]) -> f64;

pub struct Window {
    scale120: u32,
    select_scale: Option<ScaleSelector>,
    host: *mut c_void,
    started: Instant,
    wake: Waker,
    receiver: UnixDatagram,
    extra: i32,
    watch: i32,
    frames: Frames,
    pointer: Seat,
    cursor: CursorShape,
    lost_focus: bool,
    cursor_picture: bool,
    theme: Option<theme::Pointer>,
    /// The pointer rides each frame: the caller drags something with it.
    carry: bool,
    repeat: Repeat,
    repeated: Option<Repeated>,
}
impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.destroy();
    }
}
impl Window {
    /// Acquire the seat and preferred mode. The connector determines both dimensions.
    pub fn open(title: &str, width: i64, height: i64) -> Result<Self, Error> {
        Self::open_with(title, width, height, true, false, false)
    }
    pub fn open_with(
        _title: &str,
        _width: i64,
        _height: i64,
        _vsync: bool,
        _hidden: bool,
        _high_density: bool,
    ) -> Result<Self, Error> {
        Self::create(pxui_drm_open)
    }
    /// A synthetic 4K connector backed by renderD128. No seat, VT or primary node is opened.
    #[cfg(feature = "test-device")]
    pub fn test_device() -> Result<Self, Error> {
        unsafe extern "C" {
            fn pxui_drm_test_device() -> *mut c_void;
        }
        Self::create(pxui_drm_test_device)
    }
    fn create(open: unsafe extern "C" fn() -> *mut c_void) -> Result<Self, Error> {
        let (sender, receiver) = UnixDatagram::pair().map_err(|_| "wake pair")?;
        sender.set_nonblocking(true).map_err(|_| "wake sender")?;
        receiver
            .set_nonblocking(true)
            .map_err(|_| "wake receiver")?;
        let host = unsafe { open() };
        if host.is_null() {
            return Err("open seat, input or atomic output");
        }
        let mut window = Self {
            host,
            started: Instant::now(),
            scale120: 120,
            select_scale: None,
            wake: Waker(Arc::new(sender)),
            receiver,
            extra: -1,
            watch: -1,
            frames: Frames::default(),
            pointer: Seat::default(),
            cursor: CursorShape::Default,
            lost_focus: false,
            cursor_picture: false,
            carry: false,
            repeat: Repeat::default(),
            repeated: None,
            theme: None,
        };
        window.refresh()?;
        Ok(window)
    }
    fn live(&self) -> Result<*mut c_void, Error> {
        if self.host.is_null() {
            Err("closed window")
        } else {
            Ok(self.host)
        }
    }
    pub fn destroy(&mut self) -> Result<(), Error> {
        if !self.host.is_null() {
            unsafe { pxui_drm_close(self.host) };
            self.host = std::ptr::null_mut();
            self.frames.state.active = 0;
        }
        Ok(())
    }
    fn refresh(&mut self) -> Result<(), Error> {
        let mut next = Snapshot::default();
        if unsafe { pxui_drm_pump(self.live()?, &mut next) } != 0 {
            return Err("seat dispatch");
        }
        let acquired = next.active != 0 && next.generation != self.frames.state.generation;
        self.frames.update(next);
        if acquired && let Some(select) = self.select_scale {
            self.reselect_scale(&mut { select })?;
        }
        Ok(())
    }
    pub fn pump(&mut self, events: &mut Vec<Event>) -> bool {
        self.pump_with(events, &mut |_, _| {})
    }
    /// Deliver the translated event count and seat packet in libinput order. Clear events between pumps.
    /// A burst beyond the caller's capacity remains queued. Reserve at least four slots to avoid startup growth.
    pub fn pump_with(
        &mut self,
        events: &mut Vec<Event>,
        raw: &mut dyn FnMut(usize, Input),
    ) -> bool {
        self.pump_with_text(events, &mut |end, event, _| raw(end, event))
    }
    /// As pump_with, also lending the printable xkb character for each key press without an owned string.
    /// A held key's own press again comes last, with no seat packet: `repeated` has the rest of it.
    pub fn pump_with_text(
        &mut self,
        events: &mut Vec<Event>,
        raw: &mut dyn FnMut(usize, Input, Option<char>),
    ) -> bool {
        if events.capacity() - events.len() < 4 {
            events.reserve(256);
        }
        let old = self.frames.state;
        if self.refresh().is_err() {
            events.push(Event::Closed);
            return false;
        }
        let next = self.frames.state;
        self.repeated = None;
        if old.unplugged != next.unplugged { self.repeat.stop(); }
        let lost = std::mem::take(&mut self.lost_focus);
        if lost || old.active != next.active || old.generation != next.generation {
            if lost || old.active != 0 {
                events.push(Event::FocusLost);
            }
            if next.active != 0 {
                events.push(Event::FocusGained);
                events.push(Event::Resized(self.size()));
                events.push(Event::PixelSizeChanged(self.extent().drawable));
            }
            self.pointer.touching = false;
            self.repeat.stop();
            // Keys held elsewhere are gone. The layout stays.
            self.pointer.modifiers = [0, 0, 0, self.pointer.modifiers[3]];
        }
        let mut r = Raw::default();
        let pos = self.pointer.pos;
        // At most one portable event per raw packet, and the text of a sequence that names several characters after its key. Leave a burst in libinput until the next pump.
        // Untranslated packets also consume a slot in the caller's seat queue.
        let mut drained = false;
        for _ in events.len()..events.capacity() {
            // A key may bring its text along.
            if events.capacity() - events.len() < 2 { break; }
            drained = unsafe { pxui_drm_next(self.host, &mut r) } == 0;
            if drained { break; }
            self.pointer.dispatch(self.logical_input(r), self.limit(), events, raw);
            if r.kind == 1 { self.repeat.hear(&r); }
            if r.composed == 2 && let Some(text) = self.composed() { events.push(Event::TextInput(text)); }
        }
        // Once all that was pressed and let go until now is known.
        if drained && let Some(held) = self.repeat.due(unsafe { pxui_drm_now() }) {
            r = held;
            let text = char::from_u32(r.text).filter(|c| !c.is_control());
            self.repeated = Some(Repeated { at: events.len(), key: r.code, time: (r.us / 1000) as u32, text });
            events.push(Event::KeyPressed(key::key(r.code, r.sym, r.utf32)));
        }
        // It may be a letter of a password. SAFETY: an exclusive reference to a plain value.
        unsafe { std::ptr::write_volatile(&mut r, Raw::default()) };
        self.track();
        let first = self.frames.stats.presented > 0 && self.theme.as_mut().is_some_and(|theme| std::mem::take(&mut theme.waits));
        if first || pos != self.pointer.pos || old.generation != next.generation {
            let _ = self.set_cursor(self.cursor);
        }
        self.animate();
        true
    }
    fn composed(&mut self) -> Option<input::EventText> {
        unsafe extern "C" {
            fn pxui_drm_composed(host: *mut c_void, text: *mut u8) -> i32;
        }
        let mut bytes = [0u8; 256];
        // SAFETY: a live host, and room for all it holds.
        let length = unsafe { pxui_drm_composed(self.host, bytes.as_mut_ptr()) } as usize;
        let text = std::str::from_utf8(&bytes[..length]).ok().filter(|text| !text.contains(char::is_control)).map(Into::into);
        // It may be a part of a password. SAFETY: an exclusive reference to plain bytes.
        unsafe { std::ptr::write_volatile(&mut bytes, [0; 256]) };
        text
    }
    /// Replace the seat's comma-separated XKB layouts and options. Empty options disable layout shortcuts.
    /// A held key returns Ok(false): retry after processing its release. On success take_keymap has new text.
    /// Map compilation and serialization allocate only on a settings change.
    pub fn set_keymap(&mut self, layouts: &str, options: &str) -> Result<bool, Error> {
        unsafe extern "C" {
            fn pxui_drm_keymap(host: *mut c_void, layouts: *const u8, options: *const u8, mods: *mut u32) -> i32;
        }
        let mut names = [0; 256];
        let mut opts = [0; 1024];
        if layouts.is_empty() || layouts.len() >= names.len() || layouts.contains('\0')
            || options.len() >= opts.len() || options.contains('\0') {
            return Err("invalid XKB names");
        }
        names[..layouts.len()].copy_from_slice(layouts.as_bytes());
        opts[..options.len()].copy_from_slice(options.as_bytes());
        // Both arrays are terminated and live through the synchronous xkbcommon call.
        match unsafe { pxui_drm_keymap(self.live()?, names.as_ptr(), opts.as_ptr(), self.pointer.modifiers.as_mut_ptr()) } {
            0 => {
                self.repeat.stop();
                Ok(true)
            }
            1 => Ok(false),
            _ => Err("could not compile XKB map"),
        }
    }
    /// Set libinput speed (-1 to 1) and natural scrolling for current and future pointers.
    /// Devices without a given option keep their defaults. The settings survive seat suspension.
    pub fn set_pointer(&mut self, speed: f64, natural: bool) -> Result<(), Error> {
        unsafe extern "C" {
            fn pxui_drm_pointer(host: *mut c_void, speed: f64, natural: i32) -> i32;
        }
        if unsafe { pxui_drm_pointer(self.live()?, speed, natural.into()) } != 0 {
            return Err("libinput pointer settings rejected");
        }
        Ok(())
    }
    /// The seat's XKB text, once per map, excluding the terminating zero. Layout changes travel as modifiers.
    pub fn take_keymap(&mut self) -> Option<&[u8]> {
        unsafe extern "C" {
            fn pxui_drm_take_keymap(host: *mut c_void) -> *const std::ffi::c_char;
        }
        let map = unsafe { pxui_drm_take_keymap(self.live().ok()?) };
        // The borrow prevents replacement or close while the serialized text is in use.
        if map.is_null() {
            None
        } else {
            Some(unsafe { std::ffi::CStr::from_ptr(map) }.to_bytes())
        }
    }
    /// The seat's modifiers and layout group as of the last pump.
    pub fn modifiers(&self) -> input::seat::Modifiers {
        self.pointer.modifiers
    }
    /// Switches the keyboard to a layout of the keymap.
    pub fn set_layout(&mut self, group: u32) {
        unsafe extern "C" {
            fn pxui_drm_set_layout(host: *mut c_void, group: u32, mods: *mut u32);
        }
        self.repeat.stop();
        if let Ok(host) = self.live() {
            unsafe { pxui_drm_set_layout(host, group, self.pointer.modifiers.as_mut_ptr()) };
        }
    }
    /// Ask the seat manager to change VT. Keep pumping until it reports the session disabled.
    pub fn switch_session(&mut self, vt: u8) -> Result<(), Error> {
        if unsafe { pxui_drm_switch(self.live()?, vt.into()) } != 0 {
            return Err("seat switch failed");
        }
        Ok(())
    }
    /// True for an internal laptop or tablet panel, independent of lid position.
    pub fn internal_panel(&self) -> bool {
        unsafe extern "C" {
            fn pxui_drm_internal(host: *mut c_void) -> i32;
        }
        !self.host.is_null() && unsafe { pxui_drm_internal(self.host) != 0 }
    }
    /// Keep receiving input while blanked. A false result defers the change until a
    /// modeset or pending flip completes. Pump and retry on the next ready frame.
    pub fn set_monitor_power(&mut self, on: bool) -> Result<bool, Error> {
        unsafe extern "C" {
            fn pxui_drm_power(host: *mut c_void, on: i32) -> i32;
        }
        let host = self.live()?;
        if self.frames.blanked != on {
            return Ok(true);
        }
        if self.frames.requested || self.frames.pending || self.frames.state.active == 0 {
            return Ok(false);
        }
        match unsafe { pxui_drm_power(host, i32::from(on)) } {
            0 => {
                self.frames.blanked = !on;
                Ok(true)
            }
            1 => Ok(false),
            _ => Err("atomic monitor power change failed"),
        }
    }
    /// Before a sleep, when nothing drawn so far may be seen again: a driver that restores the screen on waking puts back what
    /// was on it at the sleep, before this program runs. Turns the screen off, or else makes it black, or else with `last`
    /// takes our framebuffers from it, and asks the card after each step. `None`: a picture of ours is still shown, or the card
    /// cannot be asked; it may come back on waking. Call it again while there is time. After `Some`, and after `last`, the
    /// screen is for `set_suspended(true)` next.
    pub fn blank_for_sleep(&mut self, last: bool) -> Result<Option<Blank>, Error> {
        unsafe extern "C" {
            fn pxui_drm_blank(host: *mut c_void, last: i32) -> i32;
        }
        let host = self.live()?;
        Ok(match unsafe { pxui_drm_blank(host, i32::from(last)) } {
            1 => Some(Blank::Off),
            2 => Some(Blank::Black),
            3 => Some(Blank::Removed),
            _ => None,
        })
    }
    /// `set_monitor_power(true)`, but the display stays dark until the next frame: what it had when it went off is never shown.
    pub fn wake_with_next_frame(&mut self) -> Result<bool, Error> {
        unsafe extern "C" {
            fn pxui_drm_wake_drawn(host: *mut c_void) -> i32;
        }
        let host = self.live()?;
        if !self.frames.blanked { return Ok(true); }
        match unsafe { pxui_drm_wake_drawn(host) } {
            0 => {
                self.frames.blanked = false;
                Ok(true)
            }
            1 => Ok(false),
            _ => Err("could not wake the display"),
        }
    }
    /// Forward PrepareForSleep notifications. Pump after waking and reimport on generation change.
    pub fn set_suspended(&mut self, suspended: bool) -> Result<(), Error> {
        unsafe { pxui_drm_suspend(self.live()?, i32::from(suspended)) };
        self.repeat.stop();
        if suspended {
            self.lost_focus |= self.frames.state.active != 0;
            self.frames.update(Snapshot {
                generation: self.generation(),
                ..Default::default()
            });
        }
        Ok(())
    }
    pub fn set_relative_mouse(&mut self, enabled: bool) -> Result<(), Error> {
        self.live()?;
        self.pointer.relative = enabled;
        self.pointer.motion = (0., 0.);
        self.track();
        Ok(())
    }
    pub fn take_motion(&mut self) -> (f64, f64) {
        std::mem::take(&mut self.pointer.motion)
    }
    pub fn set_cursor(&mut self, shape: CursorShape) -> Result<(), Error> {
        self.cursor = shape;
        let shown = if shape == CursorShape::Picture && !self.cursor_picture { CursorShape::Default } else { shape };
        let plane = match shown {
            CursorShape::Hidden => HIDDEN,
            CursorShape::Picture => PICTURE,
            shape => self.themed(shape.code())?,
        };
        let (x, y) = self.cursor_pixels();
        if unsafe { pxui_drm_cursor(self.live()?, plane, x, y) } != 0 {
            return Err("cursor plane unavailable");
        }
        Ok(())
    }
    /// Draw the pointer's shapes from the Xcursor theme `name` and the themes it inherits, `size` points (KDE's
    /// cursorSize; 24 is usual), at the output's own pixels: exactly that where the theme ships scalable drawings
    /// and librsvg is installed, else from its nearest bitmap. Themes are looked for in `XCURSOR_PATH`, else in
    /// ~/.local/share/icons, ~/.icons and /usr/share/icons. A shape is read when first shown; the first one waits
    /// for the first frame on screen, so the theme never delays it. An error, keeping the built-in shapes, if there
    /// is no such theme.
    pub fn set_cursor_theme(&mut self, name: &str, size: u32) -> Result<(), Error> {
        self.live()?;
        self.theme = Some(theme::Pointer::find(name, size, &theme::search_path()).ok_or("no such cursor theme")?);
        // Without a cursor plane the next set_cursor says so.
        let _ = self.set_cursor(self.cursor);
        Ok(())
    }
    // What the plane is to show for a theme's shape, having put its picture there if need be.
    fn themed(&mut self, code: u32) -> Result<u32, Error> {
        let host = self.live()?;
        let (scale, now) = (self.scale(), self.time());
        let Some(theme) = &mut self.theme else { return Ok(glyph(code)) };
        theme.waits = self.frames.stats.presented == 0;
        if theme.waits {
            return Ok(HIDDEN);
        }
        // SAFETY: a live host.
        let side = unsafe { pxui_drm_cursor_side(host) }.max(0) as u32;
        if side == 0 {
            return Ok(glyph(code));
        }
        Ok(match theme.show(code, scale, side, now) {
            Ok(None) => THEMED,
            Ok(Some(image)) if upload(host, image) => THEMED,
            _ => {
                theme.forget();
                glyph(code)
            }
        })
    }
    // When the next frame of an animated shape is due: only while it is the one being looked at.
    fn animation_due(&self) -> Option<f64> {
        let theme = self.theme.as_ref()?;
        let seen = self.frames.state.active != 0 && !self.frames.blanked
            && !matches!(self.cursor, CursorShape::Hidden | CursorShape::Picture) && theme.shown == self.cursor.code();
        theme.due.filter(|_| seen)
    }
    fn animate(&mut self) {
        let now = self.time();
        if self.host.is_null() || self.animation_due().is_none_or(|due| due > now) {
            return;
        }
        let (x, y) = self.cursor_pixels();
        if let Some(image) = self.theme.as_mut().and_then(|theme| theme.advance(now))
            && upload(self.host, image)
        {
            // SAFETY: a live host.
            unsafe { pxui_drm_cursor(self.host, THEMED, x, y) };
        }
    }
    /// The picture `CursorShape::Picture` shows, replacing the last one at once if it is on screen. `pixels` are
    /// premultiplied ARGB8888 rows `stride` bytes apart, `size` of them at most 256 each way; it covers `logical`
    /// points with the pointer at `hotspot` in them. Fails when that is more than the cursor plane holds. Allocates
    /// nothing: the plane's buffers come with the output.
    pub fn set_cursor_picture(&mut self, pixels: &[u8], stride: usize, size: (u32, u32), logical: (i32, i32), hotspot: (i32, i32)) -> Result<(), Error> {
        let host = self.live()?;
        let row = size.0 as usize * 4;
        let bytes = (size.1 as usize).saturating_sub(1) * stride + row;
        if size.0 == 0 || size.1 == 0 || size.0 > 256 || size.1 > 256 || stride < row || pixels.len() < bytes || logical.0 < 1 || logical.1 < 1 {
            return Err("the cursor picture is empty, too large or short of pixels");
        }
        let device = |points: i32| (f64::from(points) * self.scale()).round() as i32;
        // SAFETY: a live host; the rows read lie inside `pixels`, checked above, and the call keeps no pointer.
        let failed = unsafe { pxui_drm_picture(host, pixels.as_ptr(), stride, size.0 as i32, size.1 as i32, device(logical.0), device(logical.1), device(hotspot.0), device(hotspot.1)) };
        if failed != 0 {
            return Err("the cursor plane cannot hold the picture");
        }
        self.cursor_picture = true;
        if self.cursor == CursorShape::Picture { self.set_cursor(CursorShape::Picture) } else { Ok(()) }
    }
    /// How often a held key is pressed again in a second, and after how many milliseconds: 25 and 600 unless set. A rate of 0
    /// is never. A compositor tells its programs the same.
    pub fn set_key_repeat(&mut self, rate: u32, delay: u32) {
        self.repeat.stop();
        self.repeat.period = 1_000_000_000u64.checked_div(rate.into()).unwrap_or(0);
        self.repeat.delay = u64::from(delay) * 1_000_000;
    }
    /// The evdev code of the key that is down and going to repeat.
    pub fn repeating(&self) -> Option<u32> {
        self.repeat.deadline().map(|_| self.repeat.held.code)
    }
    /// The held key repeats no more: what it was for is gone, or has it now and repeats it itself.
    pub fn stop_repeat(&mut self) {
        self.repeat.stop();
    }
    /// Which event of the last pump a held key made.
    pub fn repeated(&self) -> Option<Repeated> {
        self.repeated
    }
    pub fn waker(&self) -> Waker {
        self.wake.clone()
    }
    /// Reports dead keys and compose sequences as an input method's composition: TextEditing with a mark while one is
    /// open, then its character, or an empty TextEditing where the last key does not fit, which then types nothing. For
    /// what is told of composing, a web page for one; off, only the keys and the text.
    pub fn set_compose_preview(&mut self, enabled: bool) {
        if let Ok(host) = self.live() {
            // SAFETY: a live window.
            unsafe { pxui_drm_set_compose_preview(host, i32::from(enabled)) };
        }
    }
    pub fn set_wake_fd(&mut self, fd: i32) {
        self.extra = fd;
    }
    /// Also watch the compositor's server fd without reading it. Pass -1 to stop.
    pub fn set_watch_fd(&mut self, fd: i32) {
        self.watch = fd;
    }
    pub fn wait(&mut self, deadline: Option<f64>) {
        let deadline = match self.animation_due() {
            Some(due) => Some(deadline.map_or(due, |deadline| deadline.min(due))),
            None => deadline,
        };
        let Ok(host) = self.live() else { return };
        let mut ns = deadline.map_or(-1, |d| ((d - self.time()).max(0.) * 1e9) as i64);
        if let Some(due) = self.repeat.deadline() {
            let left = due.saturating_sub(unsafe { pxui_drm_now() }) as i64;
            if ns < 0 || left < ns { ns = left; }
        }
        if unsafe { pxui_drm_wait(host, self.receiver.as_raw_fd(), self.extra, self.watch, ns) } != 0 { self.extra = -1; }
        while self.receiver.recv(&mut [0]).is_ok() {}
    }
    /// Enable variable refresh on the next flip if connector and driver accept it.
    pub fn set_vrr(&mut self, enabled: bool) -> Result<(), Error> {
        if unsafe { pxui_drm_vrr(self.live()?, i32::from(enabled)) } != 0 {
            return Err("VRR unavailable or flip pending");
        }
        self.frames.vrr = enabled;
        Ok(())
    }
    /// Record elapsed time through GPU completion including submission, in nanoseconds.
    pub fn record_render_time(&mut self, ns: u64) {
        self.frames.pacing.sample(ns);
    }
    /// Pass to wait only with work queued. None means a flip or output is pending.
    pub fn frame_deadline(&self) -> Option<f64> {
        if !self.frame_ready() {
            return None;
        }
        let f = &self.frames;
        let delay = if f.vrr {
            0
        } else {
            f.pacing
                .delay(f.stats.presented_ns, f.state.period, unsafe {
                    pxui_drm_now()
                })
        };
        Some(self.time() + delay as f64 / 1e9)
    }
    pub fn frame_ready(&self) -> bool {
        self.frames.ready()
    }
    pub fn request_frame(&mut self) {
        if self.frame_ready() {
            self.frames.requested = true;
        }
    }
    pub fn frame_stats(&self) -> FrameStats {
        self.frames.stats
    }
    /// Changes when the seat or connector acquires new scanout buffers, even at the same extent.
    pub fn generation(&self) -> u32 {
        self.frames.state.generation
    }
    /// Render to this index only while frame_ready. Each completed composited flip advances it.
    pub fn back_index(&self) -> u32 {
        self.frames.back
    }
    /// Select logical density before presenting. Re-evaluated on hotplug and resume.
    pub fn set_scale_selector(&mut self, select: ScaleSelector) -> Result<(), Error> {
        self.live()?;
        if self.frames.stats.requests != 0 {
            return Err("select output scale before the first frame");
        }
        self.select_scale = Some(select);
        self.reselect_scale(&mut { select })?;
        Ok(())
    }
    /// Re-evaluate the current output using its physical pixels, millimetres and EDID.
    /// Call between flips on a live output. Returns whether to resize graphics and rebuild the UI.
    /// The selector is borrowed only for this call. No Rust allocation.
    pub fn reselect_scale(&mut self, select: &mut dyn FnMut((u32, u32), (u32, u32), &[u8]) -> f64) -> Result<bool, Error> {
        unsafe extern "C" {
            fn pxui_drm_monitor(host: *mut c_void, mm: *mut u32, edid: *mut u8, capacity: u32) -> u32;
            fn pxui_drm_rescale(host: *mut c_void, scale120: u32) -> i32;
        }
        self.live()?;
        if !self.frame_ready() { return Err("scale change requires an active output between flips"); }
        let mut mm = [0; 2];
        let mut edid = [0; 4096];
        let n = unsafe { pxui_drm_monitor(self.host, mm.as_mut_ptr(), edid.as_mut_ptr(), edid.len() as u32) };
        let s = self.frames.state;
        let scale = select((s.width, s.height), (mm[0], mm[1]), &edid[..n as usize]);
        let next = ((scale * 120.).round() as u32).clamp(120, 480);
        let old = self.scale120;
        // New outputs need the cursor rasters even at an unchanged scale.
        if unsafe { pxui_drm_rescale(self.host, next) } != 0 { return Err("could not resize cursor plane"); }
        self.scale120 = next;
        let ratio = f64::from(old) / f64::from(next);
        let (w, h) = self.limit();
        self.pointer.pos.0 = (self.pointer.pos.0 * ratio).min(w);
        self.pointer.pos.1 = (self.pointer.pos.1 * ratio).min(h);
        self.track();
        let _ = self.set_cursor(self.cursor);
        Ok(old != next)
    }
    /// The furthest the pointer goes: the last pixel of the screen, in points.
    fn limit(&self) -> (f64, f64) {
        let s = self.frames.state;
        let last = |pixels: u32| f64::from(pixels.saturating_sub(1)) / self.scale();
        (last(s.width), last(s.height))
    }
    /// The input thread moves the cursor plane itself: tell it where the pointer is and how far it goes.
    fn track(&self) {
        let Ok(host) = self.live() else { return };
        let (x, y) = self.pointer.pos;
        let (max_x, max_y) = self.limit();
        unsafe { pxui_drm_track(host, x, y, max_x, max_y, self.scale(), i32::from(self.pointer.relative), i32::from(self.carry)) }
    }
    /// While `on`, the pointer goes out with each frame, where the events taken last put it, so it moves as one with what
    /// it drags; without it the screen moves the pointer on its own, ahead of the frames. With no frame for 25 ms or one and a
    /// half refreshes (a drag held against an edge) it moves alone anyway, and so it does while frames take longer than that
    /// to reach the screen or the card refuses them with the pointer. Relative motion is never carried.
    pub fn carry_pointer(&mut self, on: bool) {
        if std::mem::replace(&mut self.carry, on) != on {
            self.track();
        }
    }
    /// Says that this program paints the pointer into its frames where the screen has no cursor plane, as
    /// [`Screen::painted_pointer`] gives it; `set_cursor`, the theme and pictures then work there as on a plane. True
    /// where it is to: no cursor plane, and there was memory for the pictures. With a plane it changes nothing.
    pub fn paint_pointer(&mut self) -> bool {
        unsafe extern "C" {
            fn pxui_drm_paint_pointer(host: *mut c_void) -> i32;
        }
        // SAFETY: a live host.
        let painting = self.live().is_ok_and(|host| unsafe { pxui_drm_paint_pointer(host) } != 0);
        if painting { let _ = self.set_cursor(self.cursor); }
        painting
    }
    /// None where a cursor plane shows the pointer, or nothing does; else this program paints it, and whether it shows.
    pub fn painted_shows(&mut self) -> Option<bool> {
        unsafe extern "C" {
            fn pxui_drm_painting(host: *mut c_void) -> i32;
        }
        // SAFETY: a live host.
        let painting = self.live().map_or(0, |host| unsafe { pxui_drm_painting(host) });
        (painting != 0).then_some(painting > 1)
    }
    /// The pointer for the frame about to be drawn, as it is now. None where a cursor plane shows it, or it is hidden.
    /// The bytes are its pixels: premultiplied ARGB8888, `side` to a row.
    /// Call it for every frame this program draws; if nothing was then drawn, say [`Screen::keep_pointer`].
    pub fn painted_pointer(&mut self) -> Option<(&[u8], PaintedPointer)> {
        #[repr(C)]
        struct Painted { pixels: *const u8, x: i32, y: i32, side: u32, image: u64 }
        unsafe extern "C" {
            fn pxui_drm_painted(host: *mut c_void, out: *mut Painted) -> i32;
        }
        let host = self.live().ok()?;
        let mut out = Painted { pixels: std::ptr::null(), x: 0, y: 0, side: 0, image: 0 };
        // SAFETY: a live host, and a struct of the layout the host fills.
        if unsafe { pxui_drm_painted(host, &mut out) } == 0 { return None; }
        // SAFETY: side rows of side pixels, which only a call on this screen changes, and it is borrowed for as long.
        let pixels = unsafe { std::slice::from_raw_parts(out.pixels, (out.side * out.side * 4) as usize) };
        Some((pixels, PaintedPointer { side: out.side, at: (out.x, out.y), image: out.image }))
    }
    /// Nothing was drawn for the last [`Screen::painted_pointer`]: the frame on screen has the pointer so.
    pub fn keep_pointer(&mut self) {
        unsafe extern "C" {
            fn pxui_drm_painted_kept(host: *mut c_void);
        }
        // SAFETY: a live host.
        if let Ok(host) = self.live() { unsafe { pxui_drm_painted_kept(host) } }
    }
    /// When to begin a frame for the painted pointer alone, as a [`Screen::time`], while the screen shows it elsewhere or
    /// as another picture; None while it shows it as it is. That is a quarter of a refresh before the one it is for,
    /// and a move that comes later than that is for the next. A frame drawn for anything else takes the pointer along.
    pub fn pointer_due(&mut self) -> Option<f64> {
        unsafe extern "C" {
            fn pxui_drm_pointer_due(host: *mut c_void) -> u64;
        }
        let host = self.live().ok()?;
        // SAFETY: a live host.
        let (due, now) = unsafe { (pxui_drm_pointer_due(host), pxui_drm_now()) };
        (due != 0).then(|| self.time() + (due as i64 - now as i64) as f64 / 1e9)
    }
    /// What the screen did with the pointer since it was opened: for a log that finds a driver holding commits up.
    pub fn pointer_stats(&self) -> PointerStats {
        let mut stats = PointerStats::default();
        if let Ok(host) = self.live() {
            // SAFETY: a live host, and a struct of the layout the host fills.
            unsafe { pxui_drm_pointer_stats(host, &mut stats) }
        }
        stats
    }
    fn logical_input(&self, mut r: Raw) -> Raw {
        // libinput accelerated deltas are in logical units. Absolute devices report mode
        // pixels. Never rescale unaccelerated deltas sent to a relative-pointer client.
        if r.kind == 3 {
            r.x /= self.scale();
            r.y /= self.scale();
        }
        r
    }
    fn cursor_pixels(&self) -> (i32, i32) {
        let (x, y) = self.pointer.pos;
        ((x * self.scale()).round() as i32, (y * self.scale()).round() as i32)
    }
    pub fn size(&self) -> (i64, i64) {
        let s = self.frames.state;
        let points = |px| (f64::from(px) / self.scale()).round() as i64;
        (points(s.width), points(s.height))
    }
    pub fn extent(&self) -> Extent {
        let s = self.frames.state;
        Extent { logical: self.size(), drawable: (s.width.into(), s.height.into()) }
    }
    pub fn scale(&self) -> f64 {
        f64::from(self.scale120) / 120.
    }
    pub fn unit(&self) -> f64 {
        1.
    }
    pub fn vsync(&self) -> bool {
        true
    }
    pub fn pixel_density(&self) -> Result<f64, Error> {
        self.live()?;
        Ok(self.scale())
    }
    pub fn time(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }
    pub fn visible(&mut self) -> Result<bool, Error> {
        self.live()?;
        Ok(self.frames.state.active != 0 && !self.frames.blanked)
    }
    pub fn export(&self, index: u32) -> Result<Dmabuf, Error> {
        let (mut stride, mut offset, mut modifier) = (0, 0, 0);
        let fd = unsafe {
            pxui_drm_export(self.live()?, index, &mut stride, &mut offset, &mut modifier)
        };
        if fd < 0 {
            return Err("export GBM buffer");
        }
        let s = self.frames.state;
        Ok(Dmabuf {
            fd: unsafe { OwnedFd::from_raw_fd(fd) },
            width: s.width,
            height: s.height,
            fourcc: u32::from_le_bytes(*b"XR24"),
            stride,
            offset,
            modifier,
        })
    }
    /// A whole picture painted by the processor, for the time the graphics driver takes to open. `paint` gets rows of the given number
    /// of bytes, four bytes a pixel, blue first, in memory that is slow to read; what it held before is undefined. Call it only
    /// while `frame_ready`. The first `present` replaces the pictures and gives their memory back. Until then it works also beside
    /// graphics that are open (Graphics::scanout, add_target): those do not touch the screen.
    /// False when the output cannot show one, and after that frame: go on with the GPU.
    pub fn present_pixels(&mut self, paint: &mut dyn FnMut(&mut [u8], usize)) -> Result<bool, Error> {
        unsafe extern "C" {
            fn pxui_drm_early(host: *mut c_void, pitch: *mut u32) -> *mut u8;
            fn pxui_drm_present_early(host: *mut c_void) -> i32;
        }
        self.frames.requested = false;
        let host = self.live()?;
        if !self.frame_ready() { return Err("output busy"); }
        let mut pitch = 0;
        let map = unsafe { pxui_drm_early(host, &mut pitch) };
        if map.is_null() { return Ok(false); }
        let pitch = pitch as usize;
        // SAFETY: the host maps a whole screen of rows and keeps them past pxui_drm_present_early.
        paint(unsafe { std::slice::from_raw_parts_mut(map, pitch * self.frames.state.height as usize) }, pitch);
        if unsafe { pxui_drm_present_early(host) } != 0 { return Ok(false); }
        self.frames.direct = true; // not one of the two frames
        self.frames.pending = true;
        self.frames.stats.requests += 1;
        Ok(true)
    }
    /// Submit back_index after rendering. The optional returned sync_file retires the previous front buffer.
    pub fn present(
        &mut self,
        fence: Option<BorrowedFd<'_>>,
        damage: Option<&[Rect]>,
    ) -> Result<Option<OwnedFd>, Error> {
        self.submit(fence, damage, None)
    }
    /// Present Graphics::render_to output. Pass drawn.fence and an iterator of [x,y,w,h] pixels
    /// over drawn.damage.rects(). The open host cannot depend on the public DamageList type.
    pub fn present_drawn(
        &mut self,
        fence: Option<OwnedFd>,
        pixels: &mut dyn Iterator<Item = [f32; 4]>,
    ) -> Result<Option<OwnedFd>, Error> {
        use std::os::fd::AsFd;
        let mut rects = [Rect {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        }; damage::MAX_RECTS];
        let count = pixel_rects(pixels, &mut rects);
        self.present(fence.as_ref().map(AsFd::as_fd), count.map(|n| &rects[..n]))
    }
    /// Try a fullscreen opaque client directly. On rejection render normally and call present.
    /// Retain the client until a subsequent commit replaces it and that flip or its out-fence completes.
    pub fn try_scanout(
        &mut self,
        buffer: &ogpu_core::dmabuf::Dmabuf<'_>,
        acquire: Option<BorrowedFd<'_>>,
    ) -> Result<Option<OwnedFd>, Error> {
        self.client(buffer, acquire, None, None)
    }
    /// Place one unscaled client above the rendered back buffer. On rejection composite it and present again.
    pub fn try_overlay(
        &mut self,
        buffer: &ogpu_core::dmabuf::Dmabuf<'_>,
        position: (i32, i32),
        acquire: Option<BorrowedFd<'_>>,
        rendered: Option<BorrowedFd<'_>>,
    ) -> Result<Option<OwnedFd>, Error> {
        self.client(buffer, acquire, Some(position), rendered)
    }
    fn client(
        &mut self,
        b: &ogpu_core::dmabuf::Dmabuf<'_>,
        acquire: Option<BorrowedFd<'_>>,
        position: Option<(i32, i32)>,
        rendered: Option<BorrowedFd<'_>>,
    ) -> Result<Option<OwnedFd>, Error> {
        self.frames.requested = false;
        let [p] = b.planes else {
            return Err("requires one RGB plane");
        };
        let (x, y) = position.unwrap_or_default();
        let client = Client {
            modifier: b.modifier,
            fd: p.fd.as_raw_fd(),
            fence: acquire.map_or(-1, |f| f.as_raw_fd()),
            x,
            y,
            width: b.width,
            height: b.height,
            stride: p.stride,
            offset: p.offset,
            format: b.fourcc,
            overlay: u32::from(position.is_some()),
        };
        self.submit(rendered, None, Some(&client))
    }
    fn submit(
        &mut self,
        fence: Option<BorrowedFd<'_>>,
        damage: Option<&[Rect]>,
        client: Option<&Client>,
    ) -> Result<Option<OwnedFd>, Error> {
        self.frames.requested = false;
        if !self.frame_ready() {
            return Err("output busy");
        }
        let mut clips = [DrmClip::default(); damage::MAX_RECTS];
        let count = damage::drm_clips(
            damage.filter(|d| d.len() <= damage::MAX_RECTS),
            self.extent().drawable,
            &mut clips,
        );
        let mut out = -1;
        let rc = unsafe {
            pxui_drm_present(
                self.live()?,
                self.frames.back,
                fence.map_or(-1, |f| f.as_raw_fd()),
                clips.as_ptr(),
                count as u32,
                &mut out,
                client.map_or(std::ptr::null(), std::ptr::from_ref),
            )
        };
        let fd = (out >= 0).then(|| unsafe { OwnedFd::from_raw_fd(out) });
        if rc == 1 {
            self.frames.requested = true;
            return Err(SESSION_CHANGED);
        }
        if rc == 2 {
            return Err(OUT_OF_MEMORY);
        }
        if rc != 0 {
            return Err("atomic commit");
        }
        self.frames.direct = client.is_some_and(|c| c.overlay == 0);
        self.frames.pending = true;
        self.frames.stats.requests += 1;
        self.frames.stats.direct += u64::from(self.frames.direct);
        Ok(fd)
    }
}
#[cfg(test)]
mod tests {
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn pxui_drm_choices() -> i32;
    }
    // Retain both native shims in this binary without opening a display or a seat. The portal and KMS
    // both used to define pd_open, pd_wait, pd_next and pd_close.
    #[test]
    fn window_both_hosts_link() {
        type Pump = fn(&mut pxui_wayland::Window, &mut Vec<Event>) -> bool;
        std::hint::black_box(pxui_wayland::Window::pump as Pump);
        std::hint::black_box(Window::pump as fn(&mut Window, &mut Vec<Event>) -> bool);
    }
    #[cfg(feature = "test-device")]
    #[test]
    fn runtime_seat_and_scale() {
        let mut screen = Window::test_device().unwrap();
        let mut events = Vec::with_capacity(16);
        assert!(screen.take_keymap().is_some());
        assert!(screen.set_keymap("us,ru", "grp:alt_shift_toggle").unwrap());
        assert!(std::str::from_utf8(screen.take_keymap().unwrap()).unwrap().contains("Russian"));
        assert!(screen.take_keymap().is_none());
        screen.set_layout(1);
        assert_eq!(screen.modifiers()[3], 1);
        assert!(screen.set_keymap("us", "").unwrap());
        assert_eq!(screen.modifiers()[3], 0);
        assert!(screen.set_keymap("bad\0map", "").is_err());
        screen.pointer.pos = (1920., 1080.);
        screen.request_frame();
        screen.present(None, None).unwrap();
        mem_sys::local_reset();
        assert!(screen.reselect_scale(&mut |_, _, _| 2.).is_err());
        assert!(screen.pump(&mut events));
        for scale in [1.5, 2., 1.] {
            assert!(screen.reselect_scale(&mut |_, _, _| scale).unwrap());
            assert_eq!(screen.scale(), scale);
            assert_eq!(screen.cursor_pixels(), (1920, 1080));
        }
        assert!(screen.set_pointer(-1., true).is_ok());
        assert!(screen.set_pointer(1., false).is_ok());
        assert!(screen.set_pointer(1.1, false).is_err());
        assert!(screen.set_pointer(f64::NAN, true).is_err());
        assert_eq!(mem_sys::local_alloc_count(), 0);
    }
    /// A theme's shapes on a simulated cursor plane: the first after the first frame, a moving one only while it is looked at, and the
    /// pump of a still one asks for nothing.
    #[cfg(feature = "test-device")]
    #[test]
    fn theme_shapes_take_the_plane_and_rest() {
        let base = std::env::temp_dir().join(format!("pxui-cursor-window-{}", std::process::id()));
        let shape = |name: &str, delays: &[u32]| {
            let mut words = vec![u32::from_le_bytes(*b"Xcur"), 16, 0x1_0000, delays.len() as u32];
            let at = |i: usize| (16 + delays.len() * 12 + i * (36 + 16)) as u32;
            (0..delays.len()).for_each(|i| words.extend([0xfffd_0002, 24, at(i)]));
            delays.iter().for_each(|&delay| words.extend([36, 0xfffd_0002, 24, 1, 2, 2, 1, 1, delay, !0, !0, !0, !0]));
            let path = base.join("moving/cursors").join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
        };
        shape("default", &[0]);
        shape("wait", &[20, 20]);
        // SAFETY: every test runs in a process of its own, with no other thread.
        unsafe { std::env::set_var("PXUI_DRM_TEST_CURSOR", "256"); std::env::set_var("XCURSOR_PATH", &base); }
        let mut screen = Window::test_device().unwrap();
        let mut events = Vec::with_capacity(16);
        assert!(screen.set_cursor_theme("absent", 24).is_err() && screen.theme.is_none());
        screen.set_cursor_theme("moving", 24).unwrap();
        // The program shows its own picture before the first frame is up: the theme is asked for nothing, once.
        screen.set_cursor_picture(&[255; 16], 8, (2, 2), (2, 2), (0, 0)).unwrap();
        screen.set_cursor(CursorShape::Picture).unwrap();
        screen.request_frame();
        screen.present(None, None).unwrap();
        while screen.frame_stats().presented < 1 { assert!(screen.pump(&mut events)); }
        assert!(screen.pump(&mut events) && screen.theme.as_ref().is_some_and(|t| !t.waits && t.shown == 0));
        screen.set_cursor(CursorShape::Default).unwrap();
        assert!(screen.theme.as_ref().is_some_and(|t| t.shown == 1) && screen.animation_due().is_none());
        screen.set_cursor(CursorShape::Native(6)).unwrap();
        let due = screen.animation_due().unwrap();
        mem_sys::local_reset();
        screen.wait(None);
        assert!(screen.time() >= due - 0.002);
        while screen.animation_due() == Some(due) { assert!(screen.pump(&mut events)); }
        assert!(screen.animation_due().unwrap() > due);
        for shape in [CursorShape::Hidden, CursorShape::Picture, CursorShape::Native(4)] {
            screen.set_cursor(shape).unwrap();
            assert!(screen.animation_due().is_none(), "{shape:?} does not move");
            if shape == CursorShape::Picture { assert_eq!(mem_sys::local_alloc_count(), 0); }
        }
        std::fs::remove_dir_all(&base).unwrap();
    }
    /// The simulated screen reports the pace PXUI_DRM_TEST_HZ gives it, and shows its frames at that pace.
    #[cfg(feature = "test-device")]
    #[test]
    fn simulated_refresh_is_the_pace() {
        for (rate, period) in [(None, 16_666_667), (Some("144"), 6_944_444), (Some("60"), 16_666_666)] {
            // SAFETY: every test runs in a process of its own, with no other thread.
            unsafe {
                match rate { Some(rate) => std::env::set_var("PXUI_DRM_TEST_HZ", rate), None => std::env::remove_var("PXUI_DRM_TEST_HZ") }
            }
            let mut screen = Window::test_device().unwrap();
            assert_eq!(screen.frame_stats().refresh_ns, period, "{rate:?}");
            let (mut events, mut shown) = (Vec::with_capacity(16), Vec::new());
            for frame in 1..=3 {
                screen.request_frame();
                screen.present(None, None).unwrap();
                while screen.frame_stats().presented < frame {
                    assert!(screen.pump(&mut events));
                    std::thread::sleep(std::time::Duration::from_micros(200));
                }
                shown.push(screen.frame_stats().presented_ns);
            }
            assert_eq!(screen.frame_stats().refresh_ns, period, "{rate:?}");
            assert!(rate.is_none() || shown.iter().all(|at| at % period == 0), "{rate:?}: {shown:?}");
        }
    }
    /// A descriptor whose other end is gone ends one wait, and then the screen sleeps again.
    #[cfg(feature = "test-device")]
    #[test]
    fn a_dead_wake_descriptor_does_not_keep_the_screen_awake() {
        let mut screen = Window::test_device().unwrap();
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        screen.set_wake_fd(ours.as_raw_fd());
        drop(theirs);
        let slept = |screen: &mut Window| { let start = screen.time(); screen.wait(Some(start + 0.05)); screen.time() - start >= 0.05 };
        assert_eq!([slept(&mut screen), slept(&mut screen)], [false, true]);
    }
    /// Painted pictures alternate between two buffers, the first frame replaces them, and then there are none.
    #[cfg(feature = "test-device")]
    #[test]
    fn painted_pictures_until_the_first_frame() {
        let mut screen = Window::test_device().unwrap();
        let mut events = Vec::with_capacity(16);
        let mut places = Vec::new();
        for shade in 1..=4u8 {
            assert!(screen.frame_ready());
            let shown = screen.present_pixels(&mut |pixels, stride| {
                assert_eq!((pixels.len(), stride), (3840 * 2160 * 4, 3840 * 4));
                pixels[0] = shade;
                places.push(pixels.as_ptr() as usize);
            });
            assert_eq!(shown, Ok(true));
            assert!(!screen.frame_ready() && screen.present_pixels(&mut |_, _| panic!("busy")).is_err());
            assert!(screen.pump(&mut events));
        }
        assert!(places[0] == places[2] && places[1] == places[3] && places[0] != places[1]);
        assert_eq!(screen.back_index(), 0);
        screen.request_frame();
        screen.present(None, None).unwrap();
        assert!(screen.pump(&mut events));
        assert_eq!(screen.present_pixels(&mut |_, _| panic!("over")), Ok(false));
        // The memory went back: nothing is mapped there any more.
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
        let mapped = |at: usize| maps.lines().any(|line| {
            let (a, b) = line.split_once(' ').unwrap().0.split_once('-').unwrap();
            (usize::from_str_radix(a, 16).unwrap()..usize::from_str_radix(b, 16).unwrap()).contains(&at)
        });
        assert!(!mapped(places[0]) && !mapped(places[1]));
        screen.request_frame();
        screen.present(None, None).unwrap();
        assert!(screen.pump(&mut events));
        assert_eq!(screen.frame_stats().presented, 6);
    }
    #[cfg(feature = "test-device")]
    #[test]
    fn scaled_output_input_and_hotplug() {
        for (select, size) in [
            ((|_, _, _| 1.5) as ScaleSelector, (2560, 1440)),
            ((|_, _, _| 2.) as ScaleSelector, (1920, 1080)),
        ] {
            let mut screen = Window::test_device().unwrap();
            screen.set_scale_selector(select).unwrap();
            let mut events = Vec::with_capacity(16);
            mem_sys::local_reset();
            assert_eq!(screen.extent(), Extent { logical: size, drawable: (3840, 2160) });
            let raw = screen.logical_input(Raw { kind: 3, x: 1920., y: 1080., ..Default::default() });
            screen.pointer.event(raw, screen.limit(), &mut events);
            assert_eq!(screen.pointer.pos, (size.0 as f64 / 2., size.1 as f64 / 2.));
            assert_eq!(screen.cursor_pixels(), (1920, 1080));
            let raw = screen.logical_input(Raw { kind: 2, x: 20., y: 20., dx: 9., dy: 8., ..Default::default() });
            let event = screen.pointer.event(raw, screen.limit(), &mut events);
            assert!(matches!(event, Input::Motion { unaccelerated: (9., 8.), .. }));
            assert_eq!(screen.cursor_pixels().0, 1920 + (20. * screen.scale()) as i32);
            screen.set_suspended(true).unwrap();
            screen.set_suspended(false).unwrap();
            assert!(screen.pump(&mut events));
            assert_eq!(screen.size(), size);
            assert!(events.iter().any(|e| matches!(e, Event::PixelSizeChanged((3840, 2160)))));
            assert_eq!(mem_sys::local_alloc_count(), 0);
        }
    }
    #[cfg(feature = "test-device")]
    #[test]
    fn idle_power_preserves_scanout_and_suspend_releases_focus() {
        unsafe extern "C" {
            fn pxui_drm_allocations() -> u64;
        }
        let mut screen = Window::test_device().unwrap();
        let mut events = Vec::with_capacity(16);
        let generation = screen.generation();
        assert!(!screen.set_monitor_power(false).unwrap());
        screen.request_frame();
        screen.present(None, None).unwrap();
        assert!(!screen.set_monitor_power(false).unwrap());
        assert!(screen.pump(&mut events));
        let back = screen.back_index();
        let before = unsafe { pxui_drm_allocations() };
        mem_sys::local_reset();
        for _ in 0..1000 {
            assert!(screen.set_monitor_power(false).unwrap());
            assert!(screen.pump(&mut events));
            assert!(!screen.visible().unwrap() && !screen.frame_ready());
            assert!(screen.present(None, None).is_err());
            assert!(screen.set_monitor_power(true).unwrap());
            assert!(screen.visible().unwrap() && screen.frame_ready());
            assert_eq!(screen.back_index(), back);
        }
        assert!(events.is_empty());
        assert_eq!(screen.frame_stats().presented, 1);
        // With the next frame: nothing is committed before it, and that one sets the mode.
        assert!(screen.set_monitor_power(false).unwrap());
        assert!(screen.wake_with_next_frame().unwrap() && screen.wake_with_next_frame().unwrap());
        assert!(screen.visible().unwrap() && screen.frame_ready() && !screen.set_monitor_power(false).unwrap());
        screen.request_frame();
        screen.present(None, None).unwrap();
        assert!(screen.pump(&mut events));
        assert_eq!(screen.frame_stats().presented, 2);
        assert!(screen.set_monitor_power(false).unwrap() && screen.set_monitor_power(true).unwrap());
        assert_eq!(screen.generation(), generation);
        assert_eq!(unsafe { pxui_drm_allocations() }, before);
        assert_eq!(mem_sys::local_alloc_count(), 0);
        screen.set_suspended(true).unwrap();
        assert!(screen.pump(&mut events));
        assert!(matches!(events.as_slice(), [Event::FocusLost]));
        screen.set_suspended(false).unwrap();
        assert!(screen.pump(&mut events));
        assert!(matches!(events[1], Event::FocusGained));
        assert_ne!(screen.generation(), generation);
    }
    #[cfg(feature = "test-device")]
    unsafe extern "C" {
        fn pxui_drm_test_plug(host: *mut c_void, refusals: i32);
        fn pxui_drm_test_refuse_flips(host: *mut c_void, no_memory: i32, count: i32);
        fn pxui_drm_test_refuse_power(host: *mut c_void, no_memory: i32, count: i32);
        fn pxui_drm_test_refuse_takedown(host: *mut c_void, step: i32, count: i32);
        fn pxui_drm_test_screen(host: *const c_void) -> u32;
        fn pxui_drm_test_retry_wait(host: *mut c_void) -> u32;
    }
    /// A simulated screen with one picture shown.
    #[cfg(feature = "test-device")]
    fn lit() -> (Window, Vec<Event>) {
        let mut screen = Window::test_device().unwrap();
        let mut events = Vec::with_capacity(64);
        screen.present(None, None).unwrap();
        assert!(screen.pump(&mut events) && screen.frame_ready());
        events.clear();
        (screen, events)
    }
    #[cfg(feature = "test-device")]
    #[test]
    fn a_flip_without_memory_keeps_the_screen_and_can_be_tried_again() {
        let (mut screen, mut events) = lit();
        let generation = screen.generation();
        mem_sys::local_reset();
        for refusals in [1, 40] {
            unsafe { pxui_drm_test_refuse_flips(screen.host, 1, refusals) };
            for _ in 0..refusals {
                assert_eq!(screen.present(None, None).unwrap_err(), OUT_OF_MEMORY);
                assert!(screen.pump(&mut events) && screen.frame_ready());
            }
            screen.present(None, None).unwrap();
            assert!(screen.pump(&mut events) && screen.frame_ready());
        }
        assert!(events.is_empty());
        assert_eq!(screen.generation(), generation);
        assert!(screen.visible().unwrap());
        assert_eq!(mem_sys::local_alloc_count(), 0);
    }
    /// Pump and sleep until the screen is back. The number of sleeps that took, and how long.
    #[cfg(feature = "test-device")]
    fn until_back(screen: &mut Window, events: &mut Vec<Event>) -> (u32, f64) {
        let (start, mut sleeps) = (screen.time(), 0);
        while !screen.visible().unwrap() {
            screen.wait(Some(screen.time() + 2.));
            sleeps += 1;
            assert!(sleeps < 20, "the wait for the next try does not sleep");
            events.clear();
            assert!(screen.pump(events));
        }
        (sleeps, screen.time() - start)
    }
    #[cfg(feature = "test-device")]
    #[test]
    fn a_screen_that_refuses_its_setup_is_tried_again_ever_later() {
        let (mut screen, mut events) = lit();
        let generation = screen.generation();
        unsafe { pxui_drm_test_plug(screen.host, 3) };
        assert!(screen.pump(&mut events) && !screen.visible().unwrap() && !screen.frame_ready());
        assert!(matches!(events[..], [Event::FocusLost]));
        assert_eq!(unsafe { pxui_drm_test_retry_wait(screen.host) }, 250);
        // 250 ms, 500 ms and 1 s: nothing else wakes the caller.
        let (sleeps, took) = until_back(&mut screen, &mut events);
        assert!((1.7..2.6).contains(&took) && sleeps <= 4, "{sleeps} sleeps, {took} s");
        assert_eq!(screen.generation(), generation + 1);
        assert!(events.iter().any(|e| matches!(e, Event::FocusGained)));
        assert!(screen.frame_ready());
        screen.present(None, None).unwrap();
    }
    #[cfg(feature = "test-device")]
    #[test]
    fn a_pulled_screen_is_not_tried_until_it_is_back() {
        let (mut screen, mut events) = lit();
        unsafe { pxui_drm_test_plug(screen.host, -1) };
        assert!(screen.pump(&mut events) && !screen.visible().unwrap());
        assert_eq!(unsafe { pxui_drm_test_retry_wait(screen.host) }, 0);
        let start = screen.time();
        screen.wait(Some(start + 0.4));
        assert!(screen.time() - start >= 0.39);
        unsafe { pxui_drm_test_plug(screen.host, 0) };
        assert!(screen.pump(&mut events) && screen.visible().unwrap() && screen.frame_ready());
        // A sleep of the session's ends the tries, and its end begins them again.
        unsafe { pxui_drm_test_plug(screen.host, 2) };
        screen.set_suspended(true).unwrap();
        assert_eq!(unsafe { pxui_drm_test_retry_wait(screen.host) }, 0);
        screen.set_suspended(false).unwrap();
        assert!(screen.pump(&mut events) && !screen.visible().unwrap());
        assert_eq!(unsafe { pxui_drm_test_retry_wait(screen.host) }, 250);
        until_back(&mut screen, &mut events);
    }
    /// Before a sleep each step is tried only when the one before it was refused, and the screen is asked after each: what the
    /// sleep leaves, and so what a kernel would put back on waking, is a picture of ours only when every step was refused.
    #[cfg(feature = "test-device")]
    #[test]
    fn a_takedown_for_a_sleep_says_whether_a_picture_of_ours_can_come_back() {
        const OFF: u32 = 0;
        const BLACK: u32 = 1;
        const CONSOLE: u32 = 2;
        const PICTURE: u32 = 3;
        // Refusals: of the power-off, the black screen, the removal, the restore.
        let case = |refused: [i32; 4], last: bool| {
            let (mut screen, _) = lit();
            let host = screen.host;
            unsafe {
                assert_eq!(pxui_drm_test_screen(host), PICTURE);
                pxui_drm_test_refuse_power(host, 1, refused[0]);
                for step in 2..=4 { pxui_drm_test_refuse_takedown(host, step, refused[step as usize - 1]); }
            }
            let how = screen.blank_for_sleep(last).unwrap();
            screen.set_suspended(true).unwrap();
            let slept = unsafe { pxui_drm_test_screen(host) };
            screen.set_suspended(false).unwrap();
            (how, slept)
        };
        assert_eq!(case([0; 4], false), (Some(Blank::Off), OFF));
        assert_eq!(case([1, 0, 0, 0], false), (Some(Blank::Black), BLACK));
        // Not the last try: nothing is removed yet, and the sleep's own restore and removal are what is left.
        assert_eq!(case([1, 1, 0, 0], false), (None, CONSOLE));
        assert_eq!(case([1, 1, 0, 1], false), (None, BLACK));
        assert_eq!(case([1, 1, 1, 1], false), (None, PICTURE));
        assert_eq!(case([1, 1, 0, 1], true), (Some(Blank::Removed), BLACK));
        assert_eq!(case([1, 1, 2, 1], true), (None, PICTURE));
        // The card takes each step and cannot be asked: the screen may be off, so the next frame sets the mode again.
        let (mut screen, mut events) = lit();
        unsafe { pxui_drm_test_refuse_takedown(screen.host, 5, 2) };
        assert_eq!(screen.blank_for_sleep(false).unwrap(), None);
        screen.present(None, None).unwrap();
        assert!(screen.pump(&mut events) && screen.frame_ready());
        assert_eq!(unsafe { pxui_drm_test_screen(screen.host) }, PICTURE + 1);
    }
    #[cfg(feature = "test-device")]
    #[test]
    fn a_refused_power_off_leaves_the_screen_lit_and_says_so() {
        let (mut screen, _) = lit();
        unsafe { pxui_drm_test_refuse_power(screen.host, 1, 2) };
        for _ in 0..2 { assert!(!screen.set_monitor_power(false).unwrap() && screen.visible().unwrap() && screen.frame_ready()); }
        unsafe { pxui_drm_test_refuse_power(screen.host, 0, 1) };
        assert!(screen.set_monitor_power(false).is_err() && screen.visible().unwrap());
        assert!(screen.set_monitor_power(false).unwrap() && !screen.visible().unwrap());
        // Woken for the next picture it shows nothing yet, and says "not turned off" to who asks: it has nothing to turn off.
        assert!(screen.wake_with_next_frame().unwrap() && !screen.set_monitor_power(false).unwrap());
    }
    #[cfg(feature = "test-device")]
    #[test]
    fn a_refused_mode_sets_a_shown_screen_up_again_and_fails_the_first_one() {
        // At the start there is no screen to go back to.
        let mut screen = Window::test_device().unwrap();
        unsafe { pxui_drm_test_refuse_flips(screen.host, 0, 1) };
        assert_eq!(screen.present(None, None).unwrap_err(), "atomic commit");
        // A flip refused as not valid is a fault, as before: only a mode is set up again.
        let (mut screen, mut events) = lit();
        unsafe { pxui_drm_test_refuse_flips(screen.host, 0, 1) };
        assert_eq!(screen.present(None, None).unwrap_err(), "atomic commit");
        // The first flip after a return sets the mode.
        screen.set_suspended(true).unwrap();
        screen.set_suspended(false).unwrap();
        assert!(screen.pump(&mut events) && screen.frame_ready());
        unsafe { pxui_drm_test_refuse_flips(screen.host, 0, 1) };
        assert_eq!(screen.present(None, None).unwrap_err(), SESSION_CHANGED);
        events.clear();
        assert!(screen.pump(&mut events) && !screen.visible().unwrap());
        until_back(&mut screen, &mut events);
        screen.present(None, None).unwrap();
    }
    #[cfg(feature = "test-device")]
    #[test]
    fn session_loss_between_render_and_submit() {
        let mut screen = Window::test_device().unwrap();
        let mut events = Vec::with_capacity(16);
        let generation = screen.generation();
        screen.request_frame();
        // Inject a pause below Window, as if it arrived from libseat while rendering.
        unsafe { pxui_drm_suspend(screen.host, 1) };
        assert_eq!(screen.present(None, None).unwrap_err(), SESSION_CHANGED);
        assert!(!screen.frame_ready());
        assert!(screen.pump(&mut events));
        assert!(matches!(events.first(), Some(Event::FocusLost)));
        events.clear();
        screen.set_suspended(false).unwrap();
        assert!(screen.pump(&mut events));
        assert!(matches!(events.first(), Some(Event::FocusGained)));
        assert_ne!(screen.generation(), generation);
        assert_eq!(screen.frame_stats().requests, 0);
        assert!(screen.frame_ready());
    }
    #[test]
    fn deadline_tracks_render_and_jitter() {
        let mut p = Pacing::default();
        mem_sys::local_reset();
        p.sample(2_000_000);
        assert_eq!(p.delay(1, 10_000_000, 1), 7_750_000);
        assert_eq!(p.delay(1, 10_000_000, 38_000_001), 0);
        p.sample(6_000_000);
        assert_eq!(p.delay(1, 10_000_000, 1), 3_250_000);
        for _ in 0..100 {
            p.sample(2_000_000);
        }
        assert!(p.delay(1, 10_000_000, 1) > 7_000_000);
        assert_eq!(p.delay(1, 0, 1), 0);
        assert_eq!(mem_sys::local_alloc_count(), 0);
    }
    #[cfg(feature = "test-device")]
    #[test]
    fn the_simulated_screen_waits_for_the_picture() {
        let script = std::env::temp_dir().join(format!("pxui-slow-{}", std::process::id()));
        let _ = std::fs::remove_file(&script);
        assert!(std::process::Command::new("mkfifo").arg(&script).status().unwrap().success());
        // SAFETY: every test runs in a process of its own, with no other thread.
        unsafe { std::env::set_var("PXUI_DRM_TEST_HZ", "60"); std::env::set_var("PXUI_DRM_TEST_INPUT", &script); }
        let mut screen = Window::test_device().unwrap();
        let mut events = Vec::with_capacity(16);
        for (slow, refreshes) in [(0u64, 1), (20_000, 2), (40_000, 3), (0, 1)] {
            std::fs::write(&script, format!("g {slow} 0\n")).unwrap();
            // The input thread takes it; a busy machine may be slow to run that.
            std::thread::sleep(std::time::Duration::from_millis(300));
            let period = screen.frame_stats().refresh_ns;
            while unsafe { pxui_drm_now() } % period > period / 8 { std::thread::sleep(std::time::Duration::from_micros(100)); }
            let (from, shown) = (unsafe { pxui_drm_now() }, screen.frame_stats().presented);
            screen.present(None, None).unwrap();
            while screen.frame_stats().presented == shown { screen.wait(None); assert!(screen.pump(&mut events)); }
            assert_eq!(screen.frame_stats().presented_ns / period - from / period, refreshes, "{slow}");
            let done = screen.frame_stats().done_ns;
            assert!(done >= from + slow * 1000 && done <= screen.frame_stats().presented_ns, "{slow}");
        }
        std::fs::remove_file(&script).unwrap();
    }
    #[test]
    fn drawn_damage_rounds_out_and_never_truncates() {
        let mut rects = [Rect {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        }; 8];
        mem_sys::local_reset();
        assert_eq!(
            pixel_rects(&mut [[0.5, 1.25, 4., 5.]].into_iter(), &mut rects),
            Some(1)
        );
        assert_eq!(
            rects[0],
            Rect {
                x: 0,
                y: 1,
                width: 5,
                height: 6
            }
        );
        assert_eq!(pixel_rects(&mut [[1.; 4]; 9].into_iter(), &mut rects), None);
        assert_eq!(mem_sys::local_alloc_count(), 0);
    }
    #[test]
    fn modifiers_follow_the_key_at_the_same_translation_boundary() {
        let mut seat = Seat::default();
        let mut events = Vec::with_capacity(2);
        let mut packets = [None; 3];
        let mut n = 0;
        mem_sys::local_reset();
        for code in [42, 30] {
            seat.dispatch(
                Raw {
                    kind: 1,
                    code,
                    down: 1,
                    mods: [1, 0, 0, 0],
                    ..Raw::default()
                },
                (0., 0.),
                &mut events,
                &mut |end, event, _| {
                    packets[n] = Some((end, event));
                    n += 1;
                },
            );
        }
        assert!(matches!(
            packets[0],
            Some((
                1,
                Input::Key {
                    key: 42,
                    modifiers: [0, 0, 0, 0],
                    ..
                }
            ))
        ));
        assert_eq!(packets[1], Some((1, Input::Modifiers([1, 0, 0, 0]))));
        assert!(matches!(
            packets[2],
            Some((
                2,
                Input::Key {
                    key: 30,
                    modifiers: [1, 0, 0, 0],
                    ..
                }
            ))
        ));
        assert_eq!(mem_sys::local_alloc_count(), 0);
    }
    #[test]
    fn the_kind_of_keyboard_comes_before_its_first_key() {
        let mut seat = Seat::default();
        let mut events = Vec::with_capacity(4);
        let mut kinds = Vec::new();
        for (board, code) in [(0, 30), (1, 31), (1, 32), (2, 33), (0, 34)] {
            seat.dispatch(Raw { kind: 1, code, down: 1, board, ..Raw::default() }, (0., 0.), &mut events, &mut |end, event, _| match event {
                Input::Keyboard(kind) => kinds.push((end, kind)),
                Input::Key { key, .. } => assert_eq!(key, code),
                _ => {}
            });
        }
        assert_eq!(kinds, [(1, Keyboard::Apple), (3, Keyboard::Remapped), (4, Keyboard::Pc)]);
    }
    #[test]
    fn keyboard_group_and_shift() {
        unsafe extern "C" {
            fn pxui_drm_test_layout() -> i32;
        }
        assert_eq!(unsafe { pxui_drm_test_layout() }, 1);
    }
    #[test]
    fn cursor_pictures() {
        unsafe extern "C" {
            fn pxui_drm_test_picture() -> i32;
        }
        assert_eq!(unsafe { pxui_drm_test_picture() }, 1);
    }
    /// A session of its own has no input method: dead keys are composed here, or a password with one cannot be typed.
    #[cfg(feature = "test-device")]
    #[test]
    fn dead_keys_are_composed() {
        unsafe extern "C" {
            fn pxui_drm_test_compose() -> i32;
        }
        assert_eq!(unsafe { pxui_drm_test_compose() }, 1);
    }
    #[cfg(feature = "test-device")]
    #[test]
    fn the_lights_follow_the_locks() {
        unsafe extern "C" {
            fn pxui_drm_test_lights() -> i32;
        }
        assert_eq!(unsafe { pxui_drm_test_lights() }, 1);
    }
    #[test]
    fn a_held_key_repeats_at_even_times() {
        const MS: u64 = 1_000_000;
        let press = |code, us| Raw { kind: 1, code, down: 1, repeats: 1, us, ..Raw::default() };
        let mut repeat = Repeat::default();
        assert_eq!(repeat.deadline(), None);
        repeat.hear(&press(30, 1000));
        assert!(repeat.deadline() == Some(601 * MS) && repeat.due(601 * MS - 1).is_none());
        // Asked late, as between two frames, the next time does not move.
        for (now, us) in [(601, 601_000), (655, 641_000), (681, 681_000), (737, 721_000), (761, 761_000)] {
            assert_eq!(repeat.due(now * MS).map(|r| (r.code, r.us)), Some((30, us)));
            assert!(repeat.due(now * MS).is_none(), "one at a time");
        }
        // A caller that was held up gets one, and the rhythm begins again from there.
        assert!(repeat.due(5000 * MS).is_some());
        assert_eq!(repeat.deadline(), Some(5040 * MS));
        // Another key let go changes nothing, Shift neither; Control does, the key itself, and any other press.
        let up = |code, mods| Raw { kind: 1, code, mods, ..Raw::default() };
        repeat.hear(&up(31, [0; 4]));
        assert!(repeat.deadline().is_some());
        repeat.hear(&up(30, [0; 4]));
        assert!(repeat.deadline().is_none() && repeat.held.code == 0);
        for (mods, after, goes_on) in [([1, 0, 0, 0], [0; 4], true), ([4, 0, 0, 0], [0; 4], false), ([0; 4], [0, 0, 0, 1], false)] {
            repeat.hear(&Raw { mods, ..press(14, 0) });
            repeat.hear(&up(29, after));
            assert_eq!(repeat.deadline().is_some(), goes_on, "{mods:?}");
        }
        repeat.hear(&press(30, 0));
        repeat.hear(&Raw { repeats: 0, ..press(42, 0) });
        assert!(repeat.deadline().is_none(), "Shift does not repeat, and ends what did");
    }
    #[cfg(feature = "test-device")]
    #[test]
    fn a_key_held_on_the_screen_s_own_keyboard_repeats_until_something_ends_it() {
        unsafe extern "C" {
            fn pxui_drm_test_key(host: *mut c_void, code: u32, down: u32);
        }
        let mut screen = Window::test_device().unwrap();
        screen.set_keymap("us,ru", "").unwrap();
        screen.set_key_repeat(100, 50);
        let mut events = Vec::with_capacity(16);
        assert!(screen.pump(&mut events));
        // SAFETY: a live test device; key 0 pulls out a keyboard.
        let key = |screen: &Window, code: u32, down: bool| unsafe { pxui_drm_test_key(screen.host, code, down.into()) };
        let turn = |screen: &mut Window, events: &mut Vec<Event>| {
            events.clear();
            let mut seat = 0;
            assert!(screen.pump_with_text(events, &mut |_, _, _| seat += 1));
            seat
        };
        let a = Event::KeyPressed(input::Key::KeyChar('a'));
        key(&screen, 30, true);
        assert_eq!(turn(&mut screen, &mut events), 1);
        assert_eq!((events.as_slice(), screen.repeating(), screen.repeated()), ([a.clone()].as_slice(), Some(30), None));
        mem_sys::local_reset();
        let mut times = [0; 12];
        for time in &mut times {
            loop {
                screen.wait(None);
                assert_eq!(turn(&mut screen, &mut events), 0, "programs hear of none");
                if let Some(repeated) = screen.repeated() {
                    assert_eq!((events.as_slice(), repeated.at, repeated.key, repeated.text), ([a.clone()].as_slice(), 0, 30, Some('a')));
                    *time = repeated.time;
                    break;
                }
            }
        }
        assert_eq!(mem_sys::local_alloc_count(), 0);
        assert!(times.windows(2).all(|pair| pair[1] - pair[0] >= 9), "{times:?}");
        key(&screen, 30, false);
        turn(&mut screen, &mut events);
        assert_eq!(screen.repeating(), None);
        // With nothing held the wait is the caller's own.
        let start = screen.time();
        screen.wait(Some(start + 0.12));
        assert!(screen.time() - start >= 0.12);
        assert!(turn(&mut screen, &mut events) == 0 && events.is_empty());
        type End = fn(&mut Window);
        let ends: [(&str, End); 5] = [
            ("another layout", |screen| screen.set_layout(1)),
            ("sleep", |screen| screen.set_suspended(true).unwrap()),
            ("a keyboard pulled out", |screen| {
                // SAFETY: as above.
                unsafe { pxui_drm_test_key(screen.host, 0, 0) }
            }),
            ("its caller", |screen| screen.stop_repeat()),
            ("no repeat", |screen| screen.set_key_repeat(0, 0)),
        ];
        for (what, end) in ends {
            key(&screen, 30, true);
            turn(&mut screen, &mut events);
            assert_eq!(screen.repeating(), Some(30), "{what}");
            end(&mut screen);
            std::thread::sleep(std::time::Duration::from_millis(60));
            turn(&mut screen, &mut events);
            assert!(screen.repeating().is_none() && screen.repeated().is_none(), "{what}");
            screen.set_suspended(false).unwrap();
            key(&screen, 30, false);
            turn(&mut screen, &mut events);
        }
        key(&screen, 30, true);
        turn(&mut screen, &mut events);
        assert_eq!(screen.repeating(), None);
    }
    #[test]
    fn a_backspace_that_took_back_a_dead_key_is_told_by_its_symbol_alone() {
        let (mut seat, mut events, mut keys) = (Seat::default(), Vec::with_capacity(4), Vec::new());
        for (down, composed) in [(1, 1), (0, 0), (1, 0)] {
            seat.dispatch(Raw { kind: 1, code: 14, down, composed, ..Raw::default() }, (0., 0.), &mut events, &mut |end, event, _| keys.push((end, matches!(event, Input::Key { key: 14, .. }))));
        }
        assert_eq!(keys, [(1, true), (2, true), (3, true)]);
        let symbol = input::Key::Unknown(0xff08);
        assert!(matches!(events[..], [Event::KeyPressed(first), Event::KeyReleased(_), Event::KeyPressed(next)] if first == symbol && next != symbol));
    }
    /// Keys spell passwords: the input queue keeps nothing of one taken or dropped.
    #[cfg(feature = "test-device")]
    #[test]
    fn typed_keys_do_not_stay_queued() {
        unsafe extern "C" {
            fn pxui_drm_test_wipe() -> i32;
        }
        assert_eq!(unsafe { pxui_drm_test_wipe() }, 1);
    }
    /// The plane follows the input while the caller takes none of it.
    #[cfg(feature = "test-device")]
    #[test]
    fn cursor_moves_on_its_own_thread() {
        unsafe extern "C" {
            fn pxui_drm_test_movement() -> i32;
        }
        assert_eq!(unsafe { pxui_drm_test_movement() }, 1);
    }
    #[cfg(feature = "test-device")]
    #[test]
    fn moves_that_keep_missing_their_refresh_are_held_no_more() {
        unsafe extern "C" {
            fn pxui_drm_test_missed() -> i32;
        }
        assert_eq!(unsafe { pxui_drm_test_missed() }, 1);
    }
    #[cfg(feature = "test-device")]
    #[test]
    fn a_move_behind_a_frame_is_slow_and_shows_an_old_position() {
        unsafe extern "C" {
            fn pxui_drm_test_age(hz: i32, late: i32, out: *mut super::PointerStats) -> i32;
        }
        for hz in [60, 144] {
            let [mut now, mut late] = [super::PointerStats::default(); 2];
            assert_eq!(unsafe { pxui_drm_test_age(hz, 0, &mut now) }, 1, "{hz} Hz: {now:?}");
            assert_eq!(unsafe { pxui_drm_test_age(hz, 1, &mut late) }, 1, "{hz} Hz: {late:?}");
            let period = 1_000_000_000 / hz as u64;
            // Moves sent behind a frame come back with it, and the refresh shows where the first of them was.
            assert!(now.ages >= 20 && now.age_p95_ns >= period / 2 && now.age_median_ns <= now.age_p95_ns
                && now.age_p95_ns <= now.age_worst_ns && now.held == 0, "{hz} Hz: {now:?}");
            assert!(period < 8_000_000 || (now.slow_ahead >= 20 && now.slow_ahead * 2 >= now.slow_moves), "{hz} Hz: {now:?}");
            // Waiting until shortly before the refresh it shows where the pointer was then.
            assert!(late.held >= 20 && late.held_late * 4 <= late.held && late.age_median_ns <= 5_000_000
                && late.age_median_ns < now.age_median_ns && late.age_p95_ns < now.age_p95_ns && late.slow_moves < now.slow_moves / 4 + 3,
                "{hz} Hz: {late:?}");
        }
    }

    #[cfg(feature = "test-device")]
    #[test]
    fn a_dragged_pointer_is_never_lost_nor_pulled_back() {
        unsafe extern "C" {
            fn pxui_drm_test_drag() -> i32;
        }
        assert_eq!(unsafe { pxui_drm_test_drag() }, 1);
    }
    #[test]
    fn mode_and_plane_selection() {
        assert_eq!(unsafe { pxui_drm_choices() }, 1);
    }
    #[test]
    fn window_render_node() {
        if std::env::var_os("PXUI_DRM_PROBE").is_none() {
            return;
        }
        let card = std::env::var_os("PXUI_DRM_CARD").map(|path| std::fs::File::open(path).unwrap());
        let buffer = probe(card.as_ref().map(std::os::fd::AsFd::as_fd)).unwrap();
        assert!(buffer.stride >= buffer.width * 4);
    }
    use super::*;
    #[test]
    fn fake_flip_suspend_resume_and_input_allocate_nothing() {
        unsafe extern "C" {
            fn pxui_drm_fake(fd: i32) -> i32;
            fn pxui_drm_fake_client(fd: i32) -> i32;
            fn pxui_drm_allocations() -> u64;
        }
        let (writer, reader) = UnixDatagram::pair().unwrap();
        let mut events = Vec::with_capacity(8);
        let mut ptr = Seat::default();
        let mut frames = Frames::default();
        let mut snapshot = Snapshot {
            active: 1,
            generation: 1,
            width: 640,
            height: 480,
            ..Default::default()
        };
        frames.update(snapshot);
        let mut bytes = [0u8; 64];
        for (i, word) in [2u32, 32, 8, 0, 0, 0, 0, 0, 2, 32, 9, 0, 1, 2, 7, 0]
            .into_iter()
            .enumerate()
        {
            bytes[i * 4..i * 4 + 4].copy_from_slice(&word.to_ne_bytes());
        }
        mem_sys::local_reset();
        let before = unsafe { pxui_drm_allocations() };
        for _ in 0..1000 {
            assert_eq!(unsafe { pxui_drm_fake_client(reader.as_raw_fd()) }, 1);
            events.clear();
            for kind in 1..=7 {
                let r = Raw {
                    kind,
                    x: 2.,
                    y: 3.,
                    dx: 1.,
                    dy: 2.,
                    code: if kind == 1 { 30 } else { 0x110 },
                    down: 1,
                    steps: [0, 120],
                    ..Default::default()
                };
                let event = ptr.event(r, (639., 479.), &mut events);
                if kind == 2 {
                    assert!(matches!(
                        event,
                        Input::Motion {
                            unaccelerated: (1., 2.),
                            ..
                        }
                    ));
                }
            }
            assert_eq!(events[0], Event::KeyPressed(input::Key::KeyChar('a')));
            assert_eq!(events[4], Event::Scrolled((0., -1.)));
            assert!(frames.ready());
            frames.pending = true;
            assert!(!frames.ready());
            writer.send(&bytes).unwrap();
            assert_eq!(unsafe { pxui_drm_fake(reader.as_raw_fd()) }, 1);
            let front = frames.back;
            snapshot.flips += 1;
            snapshot.stamp = 1000002000;
            frames.update(snapshot);
            assert_ne!(frames.back, front);
        }
        frames.pending = true;
        snapshot.active = 0;
        frames.update(snapshot);
        assert!(!frames.ready());
        assert_eq!(frames.stats.discarded, 1);
        snapshot.active = 1;
        snapshot.generation += 1;
        frames.update(snapshot);
        assert!(frames.ready());
        assert_eq!(frames.stats.presented, 1000);
        assert_eq!(unsafe { pxui_drm_allocations() }, before);
        assert_eq!(mem_sys::local_alloc_count(), 0);
    }
}

fn pixel_rects(pixels: &mut dyn Iterator<Item = [f32; 4]>, rects: &mut [Rect]) -> Option<usize> {
    let mut count = 0;
    for [x, y, w, h] in pixels {
        if ![x, y, w, h].into_iter().all(f32::is_finite) {
            return None;
        }
        let left = x.floor() as i64;
        let top = y.floor() as i64;
        *rects.get_mut(count)? = Rect {
            x: left,
            y: top,
            width: ((x + w).ceil() as i64).saturating_sub(left),
            height: ((y + h).ceil() as i64).saturating_sub(top),
        };
        count += 1;
    }
    Some(count)
}

impl Dmabuf {
    /// Import once per generation with graphics.add_target(&buffer.descriptor(&buffer.plane())).
    pub fn descriptor<'a>(
        &self,
        plane: &'a ogpu_core::dmabuf::Plane<'a>,
    ) -> ogpu_core::dmabuf::Dmabuf<'a> {
        ogpu_core::dmabuf::Dmabuf {
            width: self.width,
            height: self.height,
            fourcc: self.fourcc,
            modifier: self.modifier,
            planes: std::slice::from_ref(plane),
        }
    }
    pub fn plane(&self) -> ogpu_core::dmabuf::Plane<'_> {
        use std::os::fd::AsFd;
        ogpu_core::dmabuf::Plane {
            fd: self.fd.as_fd(),
            stride: self.stride,
            offset: self.offset,
        }
    }
}
/// Allocate on renderD128 without acquiring a seat. Optional read-only card supplies mode and modifiers.
pub fn probe(card: Option<BorrowedFd<'_>>) -> Result<Dmabuf, Error> {
    unsafe extern "C" {
        fn pxui_drm_probe(card: i32, render: i32, info: *mut u32, modifier: *mut u64) -> i32;
    }
    let render = std::fs::File::options()
        .read(true)
        .write(true)
        .open("/dev/dri/renderD128")
        .map_err(|_| "open render node")?;
    let mut info = [0; 4];
    let mut modifier = 0;
    let fd = unsafe {
        pxui_drm_probe(
            card.map_or(-1, |f| f.as_raw_fd()),
            render.as_raw_fd(),
            info.as_mut_ptr(),
            &mut modifier,
        )
    };
    if fd < 0 {
        return Err("probe DRM mode or GBM export");
    }
    let [width, height, stride, offset] = info;
    Ok(Dmabuf {
        fd: unsafe { OwnedFd::from_raw_fd(fd) },
        width,
        height,
        stride,
        offset,
        modifier,
        fourcc: ogpu_core::dmabuf::XRGB8888,
    })
}
/// Restores a foreground text VT when the guard drops.
pub struct Console(*mut c_void);
unsafe extern "C" {
    fn pxui_drm_console(supervised: i32) -> *mut c_void;
    fn pxui_drm_restore(guard: *mut c_void);
}
impl Console {
    /// Guard a direct text-console launch without masking signals. Display-manager sessions
    /// without a foreground text VT rely on the seat manager for VT modes.
    pub fn session() -> Option<Self> {
        let mode = unsafe { pxui_drm_console(0) };
        (!mode.is_null()).then(|| Self(mode))
    }
    /// A diagnostic supervisor holds the guard and blocks termination signals until restoration.
    pub fn acquire() -> Result<Self, Error> {
        let mode = unsafe { pxui_drm_console(1) };
        if mode.is_null() {
            Err("requires a foreground Linux text console")
        } else {
            Ok(Self(mode))
        }
    }
}
impl Drop for Console {
    fn drop(&mut self) {
        unsafe {
            pxui_drm_restore(self.0);
        }
    }
}
