//! The pure half of the host: Wayland's raw input facts become `input` events with pxui_sdl's conventions
//! (logical points, SDL's key naming, wheel y positive away from the user, trackpad deltas in points).
use input::{Event, EventText, Key, MouseButton, ScrollPhase, seat::{Axis, Input}};

/// The key an xkb event names. `sym` is the key's unshifted keysym and `utf32` its character (0 if none), as SDL
/// names a key by its unshifted keycode; `evdev` is the scancode, the fallback for letters and digits on non-Latin
/// layouts.
pub fn key(evdev: u32, sym: u32, utf32: u32) -> Key {
    match sym {
        0xff52 => return Key::ArrowUp,
        0xff54 => return Key::ArrowDown,
        0xff51 => return Key::ArrowLeft,
        0xff53 => return Key::ArrowRight,
        0x0020 => return Key::Space,
        0xff0d | 0xff8d => return Key::Enter,
        0xff1b => return Key::Escape,
        0xff08 => return Key::Backspace,
        0xff09 | 0xfe20 => return Key::Tab,
        0xffe1 | 0xffe2 => return Key::Shift,
        0xffe3 | 0xffe4 => return Key::Ctrl,
        // AltGr is ISO_Level3_Shift on most layouts: SDL names the right Alt key Alt too.
        0xffe9 | 0xffea | 0xfe03 => return Key::Alt,
        0xffeb | 0xffec | 0xffe7 | 0xffe8 => return Key::Meta,
        0xffbe => return Key::F1,
        0xffbf => return Key::F2,
        0xffc0 => return Key::F3,
        0xffc1 => return Key::F4,
        0xffc2 => return Key::F5,
        0xffc3 => return Key::F6,
        0xffc4 => return Key::F7,
        0xffc5 => return Key::F8,
        0xffc6 => return Key::F9,
        0xffc7 => return Key::F10,
        0xffc8 => return Key::F11,
        0xffc9 => return Key::F12,
        0xff50 => return Key::Home,
        0xff57 => return Key::End,
        0xff55 => return Key::PageUp,
        0xff56 => return Key::PageDown,
        0xff63 => return Key::Insert,
        0xffff => return Key::Delete,
        _ => {}
    }
    if (33..=126).contains(&utf32) {
        return Key::KeyChar((utf32 as u8 as char).to_ascii_lowercase());
    }
    const ROWS: [(u32, &str); 4] = [(2, "1234567890"), (16, "qwertyuiop"), (30, "asdfghjkl"), (44, "zxcvbnm")];
    for (first, row) in ROWS {
        if let Some(c) = evdev.checked_sub(first).and_then(|i| row.as_bytes().get(i as usize)) {
            return Key::KeyChar(*c as char);
        }
    }
    Key::Unknown(i64::from(sym))
}

/// Linux input button codes (BTN_LEFT ...); others are dropped.
pub fn button(code: i32) -> Option<MouseButton> {
    Some(match code {
        0x110 => MouseButton::LeftButton,
        0x111 => MouseButton::RightButton,
        0x112 => MouseButton::MiddleButton,
        0x113 => MouseButton::MouseX1,
        0x114 => MouseButton::MouseX2,
        _ => return None,
    })
}

/// Modifier bits the shim reports with a key.
pub const CTRL: i32 = 2;
pub const ALT: i32 = 4;
pub const LOGO: i32 = 8;

/// The text a key press types: none with a command modifier held or for control characters (Ctrl+A is "\x01").
pub fn typed(text: &str, mods: i32) -> Option<&str> {
    let command = mods & (CTRL | ALT | LOGO) != 0;
    (!command && !text.is_empty() && !text.chars().any(char::is_control)).then_some(text)
}

/// text-input-v3 gives the preedit cursor as UTF-8 byte offsets (-1: hidden); TextEditing counts characters
/// from `start` for `length`, as SDL does. A hidden cursor sits after the text.
pub fn preedit(text: &str, begin: i32, end: i32) -> (i64, i64) {
    let chars = |range: Option<&str>| range.map_or(0, |s| s.chars().count() as i64);
    if begin < 0 || end < begin {
        return (chars(Some(text)), 0);
    }
    let (begin, end) = (begin as usize, end as usize);
    (chars(text.get(..begin)), chars(text.get(begin..end)))
}

/// Drawable pixels for a logical size at `scale120` (120ths, wp_fractional_scale's unit): rounded halfway away
/// from zero, as the protocol asks, and never below one pixel.
pub fn drawable(logical: (i64, i64), scale120: i32) -> (i64, i64) {
    let px = |v: i64| ((v as f64 * f64::from(scale120) / 120.0).round() as i64).max(1);
    (px(logical.0), px(logical.1))
}

// Wayland sends absolute scales since begin. PXUI multiplies consecutive factors.
pub(super) fn pinch(last: &mut f64, begin: bool, scale: f64, events: &mut Vec<Event>) {
    if begin {
        *last = 1.0;
    } else if scale > 0.0 && scale.is_finite() && scale != *last {
        events.push(Event::Pinched(scale / *last));
        *last = scale;
    }
}

/// A clipboard text/uri-list (RFC 2483: CRLF lines, `#` comments) as the local paths it names; other URIs, and
/// paths that are not UTF-8, are skipped.
pub fn uri_list(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).filter_map(|uri| crate::portal::uri_path(uri).ok()).collect()
}

/// The longest address taken from a dropped list, which is also the longest a window here gives away.
const MAX_LINK: usize = 8192;

/// The first address of a dropped list that is not a file's: a scheme, a colon and only the visible ASCII that an
/// address is made of. Any program can write the list, so nothing that could hide or reorder what is shown gets by.
fn link(list: &[u8]) -> Option<String> {
    list.split(|&b| b == b'\n')
        .map(|line| line.trim_ascii())
        .filter(|line| line.len() <= MAX_LINK && line.iter().all(u8::is_ascii_graphic))
        .filter_map(|line| std::str::from_utf8(line).ok())
        .find(|uri| {
            uri.split_once(':').is_some_and(|(scheme, rest)| {
                scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                    && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
                    && !scheme.eq_ignore_ascii_case("file")
                    && !rest.is_empty()
            })
        })
        .map(str::to_owned)
}

pub(super) fn dropped(
    format: i32,
    bytes: &[u8],
    position: (f64, f64),
    events: &mut Vec<Event>,
) -> Option<file_access_sys::ClipboardMedia> {
    if format != 1 {
        events.push(Event::FileDragEnded);
        return clipboard_media(format, bytes);
    }
    // The shim reports a failed or oversized transfer as an empty slice. Never deliver a partial list.
    let paths = if bytes.is_empty() || bytes.contains(&0) {
        Err("invalid transfer")
    } else {
        bytes.split(|&b| b == b'\n')
            .map(|line| line.strip_suffix(b"\r").unwrap_or(line).trim_ascii_start())
            .filter_map(|line| crate::portal::local_path(line).transpose())
            .collect::<Result<Vec<_>, _>>()
    };
    match paths {
        // A list that names no file is a link dragged out of a browser or another program.
        Ok(paths) if paths.is_empty() => events.extend(link(bytes).map(|uri| Event::LinkDropped { position, uri })),
        Ok(paths) => events.push(Event::files_dropped(position, paths)),
        Err(_) => events.push(Event::FilesDropped { position, paths: Err("The file drop was invalid or too large.".into()) }),
    }
    events.push(Event::FileDragEnded);
    None
}

/// Interprets an owned Wayland selection, preserving image bytes and local file paths.
pub fn clipboard_media(format: i32, bytes: &[u8]) -> Option<file_access_sys::ClipboardMedia> {
    use file_access_sys::{ClipboardMedia, FileSelection};
    if bytes.is_empty() || bytes.len() > file_access_sys::MAX_CLIPBOARD_IMAGE {
        return None;
    }
    let mime = match format {
        1 => {
            let paths = uri_list(std::str::from_utf8(bytes).ok()?);
            if paths.is_empty() || paths.len() > 32 { return None; }
            return Some(ClipboardMedia::Files(paths.into_iter().map(FileSelection::from).collect()));
        }
        2 => "image/png",
        3 => "image/jpeg",
        4 => "image/tiff",
        _ => return None,
    };
    Some(ClipboardMedia::Image { mime, bytes: bytes.to_vec() })
}

/// The protocol's 4000-byte bound on surrounding text: the byte range of `text` sent, around `cursor` and
/// `anchor` (byte offsets), on character boundaries.
pub const SURROUNDING_BYTES: usize = 4000;
pub fn surrounding_range(text: &str, cursor: usize, anchor: usize) -> (usize, usize) {
    let (lo, hi) = (cursor.min(anchor).min(text.len()), cursor.max(anchor).min(text.len()));
    let spare = SURROUNDING_BYTES.saturating_sub(hi - lo) / 2;
    let mut start = lo.saturating_sub(spare);
    let mut end = (hi + spare).min(text.len());
    while !text.is_char_boundary(start) {
        start += 1;
    }
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (start, end.max(start))
}

/// An input method's delete_surrounding_text (`before` and `after` bytes around `cursor` in the `text` sent) as
/// the Backspace and Delete presses that delete the same characters.
pub fn deletes(text: &str, cursor: usize, before: usize, after: usize) -> (usize, usize) {
    let cursor = cursor.min(text.len());
    let chars = |range: Option<&str>| range.map_or(0, |s| s.chars().count());
    (chars(text.get(cursor.saturating_sub(before)..cursor)), chars(text.get(cursor..(cursor + after).min(text.len()))))
}

pub const AXIS_VERTICAL: i32 = 0;
pub const SOURCE_FINGER: i32 = 1;
/// Continuous axis units a wheel notch moves when the compositor sends no discrete steps and none has been
/// learned yet (wl_pointer before version 5: weston's, mutter's and libinput's 15 degrees as 10 units).
pub const UNITS_PER_NOTCH: f64 = 10.0;

/// Collects one wl_pointer frame's axis events; `frame` turns them into at most a scroll and a lift.
#[derive(Default)]
pub struct Scroll {
    delta: [f64; 2],
    steps120: [i32; 2],
    has_steps: bool,
    source: Option<i32>,
    stopped: bool,
    time_ms: u32,
    touching: bool,
    /// when the fingers last moved
    moved_ms: u32,
    /// continuous units per notch, learned from frames that carried both (0: not yet)
    units: f64,
}

impl Scroll {
    pub fn axis(&mut self, axis: i32, value: f64, time_ms: u32) {
        self.delta[usize::from(axis == AXIS_VERTICAL)] += value;
        self.time_ms = time_ms;
    }
    pub fn steps(&mut self, axis: i32, value120: i32) {
        self.steps120[usize::from(axis == AXIS_VERTICAL)] += value120;
        self.has_steps = true;
    }
    pub fn source(&mut self, source: i32) {
        self.source = Some(source);
    }
    pub fn stop(&mut self, time_ms: u32) {
        self.stopped = true;
        self.time_ms = time_ms;
    }
    /// The pointer left the window: the fingers' axis_stop goes to another surface, so their gesture ends here.
    pub fn leave(&mut self, out: &mut Vec<Event>) {
        if std::mem::take(&mut self.touching) {
            out.push(Event::TrackpadScrolled { delta: (0.0, 0.0), phase: ScrollPhase::Lifted, time: f64::from(self.moved_ms) / 1000.0 });
        }
    }
    /// Fingers become TrackpadScrolled (Touched, Moved..., Lifted on axis_stop); wheels become Scrolled in
    /// notches. Wayland's axes grow rightwards and downwards; Rays' y grows away from the user.
    pub fn frame(&mut self, out: &mut Vec<Event>) {
        let (touching, moved_ms, units) = (self.touching, self.moved_ms, self.units);
        let frame = std::mem::replace(self, Scroll { touching, moved_ms, units, ..Scroll::default() });
        let [dx, dy] = frame.delta;
        let time = f64::from(frame.time_ms) / 1000.0;
        let finger = frame.source == Some(SOURCE_FINGER) || (frame.source.is_none() && touching);
        if finger {
            if dx != 0.0 || dy != 0.0 {
                let phase = if touching { ScrollPhase::Moved } else { ScrollPhase::Touched };
                out.push(Event::TrackpadScrolled { delta: (dx, -dy), phase, time });
                (self.touching, self.moved_ms) = (true, frame.time_ms);
            }
            if frame.stopped && self.touching {
                out.push(Event::TrackpadScrolled { delta: (0.0, 0.0), phase: ScrollPhase::Lifted, time });
                self.touching = false;
            }
        } else if frame.has_steps {
            let [sx, sy] = frame.steps120;
            // this wheel's notch size in continuous units, for its frames that come without steps
            for (d, s) in [(dx, sx), (dy, sy)] {
                if d != 0.0 && s != 0 {
                    self.units = (d / (f64::from(s) / 120.0)).abs();
                }
            }
            if sx != 0 || sy != 0 {
                out.push(Event::Scrolled((f64::from(sx) / 120.0, -f64::from(sy) / 120.0)));
            }
        } else if dx != 0.0 || dy != 0.0 {
            let units = if self.units > 0.0 { self.units } else { UNITS_PER_NOTCH };
            out.push(Event::Scrolled((dx / units, -dy / units)));
        }
    }
}

/// The seat events behind the translated ones. A wl_pointer frame's axis events become one `Scroll`.
#[derive(Default)]
pub(crate) struct Seat {
    modifiers: [u32; 4],
    scroll: [f64; 2],
    steps: [i32; 2],
    axis: Axis,
    stop: bool,
    scrolled: bool,
    time: u32,
}

impl Seat {
    /// `pointer` is the position before this event.
    pub(crate) fn event(&mut self, raw: &crate::RawEvent, pointer: (f64, f64)) -> Option<Input> {
        let time = raw.time;
        let vertical = usize::from(raw.a == AXIS_VERTICAL);
        match raw.kind {
            crate::KEY => return Some(Input::Key { time, key: raw.b as u32, pressed: raw.a != 0, modifiers: self.modifiers }),
            crate::MODIFIERS => {
                self.modifiers = [raw.a as u32, raw.b as u32, raw.c as u32, raw.d as u32];
                return Some(Input::Modifiers(self.modifiers));
            }
            crate::MOTION => {
                let delta = (raw.x - pointer.0, raw.y - pointer.1);
                return Some(Input::Motion { time_us: u64::from(time) * 1000, position: (raw.x, raw.y), delta, unaccelerated: delta });
            }
            crate::RELATIVE => {
                let delta = (raw.x, raw.y);
                return Some(Input::Motion { time_us: u64::from(time) * 1000, position: pointer, delta, unaccelerated: delta });
            }
            crate::BUTTON => return Some(Input::Button { time, button: raw.a as u32, pressed: raw.b > 0 }),
            crate::AXIS => { self.scroll[vertical] += raw.x; self.time = time; }
            crate::AXIS_DISCRETE => self.steps[vertical] += raw.b,
            crate::AXIS_SOURCE => {
                // wheel tilt (3) counts in steps as a wheel does
                self.axis = match raw.a { SOURCE_FINGER => Axis::Finger, 2 => Axis::Continuous, _ => Axis::Wheel };
                return None;
            }
            crate::AXIS_STOP => { self.stop = true; self.time = time; }
            crate::FRAME => {
                let [dx, dy] = std::mem::take(&mut self.scroll);
                let [sx, sy] = std::mem::take(&mut self.steps);
                let (axis, stop) = (std::mem::take(&mut self.axis), std::mem::take(&mut self.stop));
                return std::mem::take(&mut self.scrolled)
                    .then_some(Input::Scroll { time: self.time, dx, dy, discrete120: (sx, sy), axis, stop });
            }
            _ => return None,
        }
        self.scrolled = true;
        None
    }
}

/// Client-side key repeat (Wayland sends one press): `rate` repeats a second after `delay` milliseconds.
pub struct Repeat {
    pub rate: i32,
    pub delay: i32,
    held: Option<(i32, Key, Option<EventText>, f64)>,
}

impl Repeat {
    pub fn new() -> Repeat {
        Repeat { rate: 25, delay: 600, held: None }
    }
    pub fn press(&mut self, code: i32, key: Key, text: Option<EventText>, repeats: bool, now: f64) {
        self.held = (repeats && self.rate > 0).then(|| (code, key, text, now + f64::from(self.delay) / 1000.0));
    }
    pub fn release(&mut self, code: i32) {
        if self.held.as_ref().is_some_and(|held| held.0 == code) {
            self.held = None;
        }
    }
    pub fn clear(&mut self) {
        self.held = None;
    }
    /// When the next repeat is due, for a host that sleeps until then.
    pub fn deadline(&self) -> Option<f64> {
        self.held.as_ref().map(|held| held.3)
    }
    /// The key (and its text) to press again if a repeat is due. A host that fell behind gets one repeat,
    /// not a burst.
    pub fn due(&mut self, now: f64) -> Option<(Key, Option<EventText>)> {
        let interval = 1.0 / f64::from(self.rate.max(1));
        let held = self.held.as_mut().filter(|held| now >= held.3)?;
        held.3 = if held.3 + interval > now { held.3 + interval } else { now + interval };
        Some((held.1, held.2.clone()))
    }
}

impl Default for Repeat {
    fn default() -> Self {
        Repeat::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seat_events_keep_codes_clocks_and_one_scroll_a_frame() {
        let raw = |kind, a, b, time, x, y| crate::RawEvent { kind, a, b, c: 0, d: 0, e: 0, time, x, y, text: std::ptr::null_mut() };
        let mut seat = Seat::default();
        assert_eq!(seat.event(&raw(crate::MODIFIERS, 1, 0, 0, 0., 0.), (0., 0.)), Some(Input::Modifiers([1, 0, 0, 0])));
        assert_eq!(seat.event(&raw(crate::KEY, 1, 30, 7, 0., 0.), (0., 0.)),
            Some(Input::Key { time: 7, key: 30, pressed: true, modifiers: [1, 0, 0, 0] }));
        assert_eq!(seat.event(&raw(crate::MOTION, 0, 0, 8, 12.5, 4.), (10., 5.)),
            Some(Input::Motion { time_us: 8000, position: (12.5, 4.), delta: (2.5, -1.), unaccelerated: (2.5, -1.) }));
        assert_eq!(seat.event(&raw(crate::BUTTON, 0x113, 1, 9, 0., 0.), (0., 0.)), Some(Input::Button { time: 9, button: 0x113, pressed: true }));
        for part in [raw(crate::AXIS_SOURCE, SOURCE_FINGER, 0, 0, 0., 0.), raw(crate::AXIS, 0, 0, 10, 3., 0.), raw(crate::AXIS, 1, 0, 10, -2., 0.)] {
            assert_eq!(seat.event(&part, (0., 0.)), None);
        }
        let frame = raw(crate::FRAME, 0, 0, 0, 0., 0.);
        assert_eq!(seat.event(&frame, (0., 0.)),
            Some(Input::Scroll { time: 10, dx: -2., dy: 3., discrete120: (0, 0), axis: Axis::Finger, stop: false }));
        assert_eq!(seat.event(&frame, (0., 0.)), None, "a frame without axis events is no scroll");
    }

    #[test]
    fn keysyms_name_keys_as_sdl_does() {
        assert_eq!(key(30, 0x61, 'a' as u32), Key::KeyChar('a'));
        assert_eq!(key(30, 0x41, 'A' as u32), Key::KeyChar('a'));
        assert_eq!(key(2, 0x31, '1' as u32), Key::KeyChar('1'));
        // a Cyrillic layout's ф on the A key, and a dead key on a digit, fall back to the scancode
        assert_eq!(key(30, 0x6c6, 'ф' as u32), Key::KeyChar('a'));
        assert_eq!(key(11, 0xfe51, 0), Key::KeyChar('0'));
        assert_eq!(key(57, 0x20, ' ' as u32), Key::Space);
        assert_eq!(key(96, 0xff8d, '\r' as u32), Key::Enter);
        assert_eq!(key(42, 0xffe1, 0), Key::Shift);
        assert_eq!(key(29, 0xffe3, 0), Key::Ctrl);
        assert_eq!(key(100, 0xfe03, 0), Key::Alt);
        assert_eq!(key(125, 0xffeb, 0), Key::Meta);
        assert_eq!(key(68, 0xffc7, 0), Key::F10);
        assert_eq!(key(111, 0xffff, 0x7f), Key::Delete);
        assert_eq!(key(103, 0xff52, 0), Key::ArrowUp);
        assert_eq!(key(142, 0x1008ff2f, 0), Key::Unknown(0x1008ff2f));
        assert_eq!(button(0x111), Some(MouseButton::RightButton));
        assert_eq!(button(0x115), None);
    }

    #[test]
    fn text_and_preedit() {
        assert_eq!(typed("A", 0), Some("A"));
        assert_eq!(typed("a", CTRL), None);
        assert_eq!(typed("\u{1}", 0), None);
        assert_eq!(typed("\r", 0), None);
        assert_eq!(typed("", 0), None);
        // "日本語" is 9 bytes: the cursor after the first character, selecting the second
        assert_eq!(preedit("日本語", 3, 6), (1, 1));
        assert_eq!(preedit("日本語", -1, -1), (3, 0));
        assert_eq!(preedit("ab", 1, 1), (1, 0));
    }

    #[test]
    fn fractional_scale_rounds_halfway_away_from_zero() {
        assert_eq!(drawable((800, 600), 120), (800, 600));
        assert_eq!(drawable((800, 600), 240), (1600, 1200));
        // 1.25: 1366 * 1.25 = 1707.5
        assert_eq!(drawable((1366, 767), 150), (1708, 959));
        assert_eq!(drawable((3, 3), 180), (5, 5));
        assert_eq!(drawable((1, 1), 60), (1, 1));
    }

    #[test]
    fn drops_and_surrounding_text() {
        let list = "# from a file manager\r\nfile:///tmp/a%20b.png\r\nhttps://example.org/x\r\nfile:///caf%E9\r\n\r\nfile://localhost/home/u/c.rays\r\n";
        assert_eq!(uri_list(list), ["/tmp/a b.png", "/home/u/c.rays"]);
        let text = "héllo wörld";
        // é and ö are two bytes: 3 bytes before the cursor after "hé" is "hé"'s two chars
        assert_eq!(deletes(text, 3, 3, 0), (2, 0));
        assert_eq!(deletes(text, 3, 0, 3), (0, 3), "llo");
        assert_eq!(deletes(text, 3, 1, 0), (0, 0), "a request that splits a character deletes nothing");
        assert_eq!(surrounding_range(text, 3, 3), (0, text.len()));
        let long = "é".repeat(3000);
        let (s, e) = surrounding_range(&long, 3000, 3000);
        assert!(e - s <= SURROUNDING_BYTES && long.is_char_boundary(s) && long.is_char_boundary(e) && s < 3000 && e > 3000);
    }

    #[test]
    fn scroll_frames() {
        let mut scroll = Scroll::default();
        let mut out = Vec::new();
        // a wheel notch down with value120 and its continuous value: one notch, y towards the user
        scroll.source(0);
        scroll.axis(0, 15.0, 10);
        scroll.steps(0, 120);
        scroll.frame(&mut out);
        assert_eq!(out, [Event::Scrolled((0.0, -1.0))]);
        // a wheel without discrete steps: continuous units over the default notch size, before any was learned
        out.clear();
        let mut fresh = Scroll::default();
        fresh.axis(1, 5.0, 20);
        fresh.frame(&mut out);
        assert_eq!(out, [Event::Scrolled((0.5, 0.0))]);
        // two fingers: touch, move, then axis_stop lifts; the stop frame needs no source
        out.clear();
        scroll.source(SOURCE_FINGER);
        scroll.axis(0, -4.0, 1000);
        scroll.frame(&mut out);
        scroll.source(SOURCE_FINGER);
        scroll.axis(1, 2.0, 1016);
        scroll.frame(&mut out);
        scroll.stop(1032);
        scroll.frame(&mut out);
        assert_eq!(out, [
            Event::TrackpadScrolled { delta: (0.0, 4.0), phase: ScrollPhase::Touched, time: 1.0 },
            Event::TrackpadScrolled { delta: (2.0, -0.0), phase: ScrollPhase::Moved, time: 1.016 },
            Event::TrackpadScrolled { delta: (0.0, 0.0), phase: ScrollPhase::Lifted, time: 1.032 },
        ]);
        // the pointer leaves under the fingers: their gesture ends, once, and the next one begins anew
        out.clear();
        for time in [2000, 3000] {
            scroll.source(SOURCE_FINGER);
            scroll.axis(0, -4.0, time);
            scroll.frame(&mut out);
            scroll.leave(&mut out);
            scroll.leave(&mut out);
        }
        assert_eq!(out, [2.0, 3.0].map(|time| [
            Event::TrackpadScrolled { delta: (0.0, 4.0), phase: ScrollPhase::Touched, time },
            Event::TrackpadScrolled { delta: (0.0, 0.0), phase: ScrollPhase::Lifted, time },
        ]).concat());
        // a step-less wheel frame after one with steps uses the learned 15 units a notch
        out.clear();
        scroll.source(0);
        scroll.axis(0, 30.0, 40);
        scroll.frame(&mut out);
        assert_eq!(out, [Event::Scrolled((0.0, -2.0))]);
        // an empty frame (a button's) emits nothing
        out.clear();
        scroll.frame(&mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn drops_decode_local_bytes_once_and_reject_malformed_batches() {
        let at = (12.5, 28.25);
        let mut events = Vec::new();
        let list = b"# comment\r\nfile:///one\r\nfile://localhost/%FF%0A%25ff\r\nfile:///\xfe \nfile://localhost.example/x\nhttps://example.org/y";
        assert!(dropped(1, list, at, &mut events).is_none());
        assert_eq!(events, [Event::FilesDroppedBytes {
            position: at, paths: vec![b"/one".to_vec(), b"/\xff\n%ff".to_vec(), b"/\xfe ".to_vec()],
        }, Event::FileDragEnded]);
        assert!(clipboard_media(1, b"file:///%FF").is_none());
        events.clear();
        dropped(1, b"file://remote/x\nfile://localhost@remote/y\n", at, &mut events);
        assert_eq!(events, [Event::FileDragEnded]);
        for bad in [b"".as_slice(), b"file:///ok\nfile:///bad%00name", b"file:///bad%g0", b"file:///bad%2"] {
            events.clear();
            dropped(1, bad, at, &mut events);
            assert!(matches!(events.as_slice(), [Event::FilesDropped { position, paths: Err(_) }, Event::FileDragEnded] if *position == at));
        }
    }

    #[test]
    fn a_dropped_list_with_no_file_is_a_link() {
        let at = (12.5, 28.25);
        let mut events = Vec::new();
        dropped(1, b"# from a browser\r\nnot an address\r\nhttps://example.org/a%20b?q=1\r\nhttps://example.org/second\r\n", at, &mut events);
        assert_eq!(events, [Event::LinkDropped { position: at, uri: "https://example.org/a%20b?q=1".into() }, Event::FileDragEnded]);
        for none in [b"file://remote/x\n".as_slice(), b"just words", b"https:", b"http://two words", b"1http://x", b"https://\xff"] {
            events.clear();
            dropped(1, none, at, &mut events);
            assert_eq!(events, [Event::FileDragEnded], "{none:?}");
        }
        // Another program wrote it: too long, or with something that hides or reorders what is shown.
        let long = |len: usize| format!("https://x/{}", "a".repeat(len - 10));
        for (list, taken) in [
            (long(MAX_LINK), true), (long(MAX_LINK + 1), false), ("https://x/\u{202e}moc".into(), false),
            ("https://x/a\x1bb".into(), false), ("https://x/a\tb".into(), false), ("FILE:///etc/passwd".into(), false),
        ] {
            events.clear();
            dropped(1, list.as_bytes(), at, &mut events);
            assert_eq!(events.iter().any(|event| matches!(event, Event::LinkDropped { uri, .. } if *uri == list)), taken, "{list:.40}");
            assert_eq!(events.last(), Some(&Event::FileDragEnded));
        }
        // A file beside a link is a drop of files; a byte 0 or a failed transfer is no link.
        events.clear();
        dropped(1, b"https://x/\r\nfile:///tmp/a\r\n", at, &mut events);
        assert!(matches!(events[..], [Event::FilesDropped { .. } | Event::FilesDroppedBytes { .. }, Event::FileDragEnded]), "{events:?}");
        for bad in [b"https://x/\0".as_slice(), b""] {
            events.clear();
            dropped(1, bad, at, &mut events);
            assert!(!events.iter().any(|event| matches!(event, Event::LinkDropped { .. })));
        }
    }

    #[test]
    fn drops_preserve_position_and_binary_images_without_pasting() {
        let at = (12.5, 28.25);
        let mut events = Vec::new();
        dropped(1, b"file:///tmp/a%20b.png\r\n", at, &mut events);
        assert_eq!(
            events,
            [
                Event::FilesDropped {
                    position: at,
                    paths: Ok(vec!["/tmp/a b.png".into()]),
                },
                Event::FileDragEnded,
            ]
        );
        events.clear();
        dropped(1, b"file:///partial\0corrupt", at, &mut events);
        assert!(matches!(
            events[0],
            Event::FilesDropped { paths: Err(_), .. }
        ));
        events.clear();
        let image = dropped(2, b"png\0bytes", at, &mut events);
        assert!(
            matches!(image, Some(file_access_sys::ClipboardMedia::Image { mime: "image/png", bytes }) if bytes == b"png\0bytes")
        );
        assert_eq!(events, [Event::FileDragEnded]);
    }

    #[test]
    fn pinch_updates_are_multiplicative_and_restart_at_one() {
        let mut events = Vec::new();
        let mut scale = 1.0;
        for value in [1.5, 0.0, 1.5, 0.75] {
            pinch(&mut scale, false, value, &mut events);
        }
        pinch(&mut scale, true, 1.0, &mut events);
        pinch(&mut scale, false, 1.25, &mut events);
        assert_eq!(
            events,
            [
                Event::Pinched(1.5),
                Event::Pinched(0.5),
                Event::Pinched(1.25)
            ]
        );
    }

    #[test]
    fn clipboard_media_keeps_binary_zeroes_and_ignores_remote_file_urls() {
        use file_access_sys::ClipboardMedia;
        let image = clipboard_media(2, b"png\0bytes");
        assert!(matches!(image, Some(ClipboardMedia::Image { mime: "image/png", bytes }) if bytes == b"png\0bytes"));
        assert!(clipboard_media(1, b"https://example.test/remote").is_none());
        let files = clipboard_media(1, b"# header\r\nfile:///tmp/one%20file\r\n");
        assert!(matches!(files, Some(ClipboardMedia::Files(files)) if files.len() == 1 && files[0].path() == std::path::Path::new("/tmp/one file")));
    }

    #[test]
    fn key_repeat_waits_delay_then_rate() {
        let mut repeat = Repeat { rate: 10, delay: 500, ..Repeat::new() };
        repeat.press(30, Key::KeyChar('a'), Some("a".into()), true, 0.0);
        assert_eq!(repeat.deadline(), Some(0.5));
        assert_eq!(repeat.due(0.4), None);
        assert_eq!(repeat.due(0.5), Some((Key::KeyChar('a'), Some("a".into()))));
        assert_eq!(repeat.due(0.55), None);
        assert!(repeat.due(0.6).is_some());
        // a stalled host gets one repeat, then the rhythm restarts from now
        assert!(repeat.due(5.0).is_some());
        assert_eq!(repeat.deadline(), Some(5.1));
        repeat.release(31);
        assert!(repeat.deadline().is_some(), "another key's release keeps the repeat");
        repeat.release(30);
        assert_eq!(repeat.deadline(), None);
        repeat.press(42, Key::Shift, None, false, 0.0);
        assert_eq!(repeat.deadline(), None, "modifiers do not repeat");
        repeat.rate = 0;
        repeat.press(30, Key::KeyChar('a'), None, true, 0.0);
        assert_eq!(repeat.deadline(), None, "rate 0 disables repeat");
    }
}
