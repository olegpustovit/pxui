mod modifiers;
pub use modifiers::Modifiers;
pub mod frame;
pub mod seat;
mod text;
pub use text::EventText;
pub mod wire;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    KeyChar(char),
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Space,
    Enter,
    Escape,
    Backspace,
    Tab,
    Shift,
    Ctrl,
    Alt,
    Meta,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    Unknown(i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseButton {
    LeftButton,
    RightButton,
    MiddleButton,
    MouseX1,
    MouseX2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScrollPhase {
    Touched,
    Moved,
    Lifted,
    Momentum,
}


#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchPhase { Began, Moved, Ended, Cancelled }
impl TouchPhase {
    pub fn code(self)->u32 {match self {Self::Began=>0,Self::Moved=>1,Self::Ended=>2,Self::Cancelled=>3}}
    pub fn from_code(code:u32)->Option<Self> {Some(match code {0=>Self::Began,1=>Self::Moved,2=>Self::Ended,3=>Self::Cancelled,_=>return None})}
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    pub device:u64, pub finger:u64, pub point:(f64,f64), pub time:f64, pub pressure:f32, pub phase:TouchPhase,
}
impl Touch {
    pub fn valid(&self)->bool {self.point.0.is_finite() && self.point.1.is_finite() && self.time.is_finite() && self.pressure.is_finite() && (0.0..=1.0).contains(&self.pressure)}
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Touch(Touch),
    KeyPressed(Key),
    KeyReleased(Key),
    PointerMoved((f64, f64)),
    PointerPressed(MouseButton, (f64, f64)),
    PointerReleased(MouseButton, (f64, f64)),
    PointerCancelled(MouseButton),
    /// Wheel steps (x, y): x positive to the right, y positive away from the user. The content of what scrolls moves by
    /// (-x, y) steps, so a scroll offset changes by (x, -y). A trackpad's two-finger gesture arrives as these steps too, next to
    /// its `TrackpadScrolled` events: the two describe one motion, and a frame that has the precise form ignores this copy.
    Scrolled((f64, f64)),
    TextInput(EventText),
    /// The clipboard's text, sent by the host with the frame after the UI asked for it.
    Paste(String),
    TextEditing { text: EventText, start: i64, length: i64 },
    /// A completed host drop; transport failures reject the whole set.
    FilesDropped { position: (f64, f64), paths: Result<Vec<String>, String> },
    /// A completed drop with at least one path outside UTF-8. Bytes exclude the terminating NUL.
    FilesDroppedBytes { position: (f64, f64), paths: Vec<Vec<u8>> },
    FileDragMoved((f64, f64)),
    FileDragEnded,
    Pinched(f64),
    FileDialog { id: i64, result: Result<Vec<String>, String> },
    DialogOpened(i64),
    Resized((i64, i64)),
    FocusLost,
    FocusGained,
    Closed,
    PixelSizeChanged((i64, i64)),
    VisibilityChanged(bool),
    /// Host safe-area or keyboard geometry changed.
    EnvironmentChanged,
    /// The fingers' travel on a trackpad, in points, with `Scrolled`'s signs: x positive when the view scrolls right, y positive
    /// when it scrolls up, so the content moves by (-x, y) and follows the fingers (on macOS the delta is
    /// (-scrollingDeltaX, scrollingDeltaY) with the system's scroll direction already applied). `Touched` begins a gesture,
    /// `Moved` carries it, `Lifted` ends it, and `Momentum` is the system's coasting after the lift. The same motion also
    /// arrives as `Scrolled` steps; use one of the two. `time` is the event's own clock in seconds, for velocities.
    TrackpadScrolled { delta: (f64, f64), phase: ScrollPhase, time: f64 },
    /// The host opened a URL scheme or notification link for this application.
    OpenUrl(String),
    /// A link let go on the window, from a browser or another program: the address it names, which is not a file. It is
    /// for the app, which reads it from the window's events; the UI is not told and it has no wire kind. Any program can
    /// send any scheme (`javascript:` and `data:` too), so an app checks the address before it opens it. The host has
    /// seen to it that it is visible ASCII and at most 8 KiB, and of several addresses this is the first.
    LinkDropped { position: (f64, f64), uri: String },
    /// The user chose an item in the native menu bar (its explicit id or flat index).
    MenuAction(i64),
    /// Result of a platform notification permission request (`true` when granted).
    NotificationPermission(bool),
    /// APNs/platform remote notification device token bytes.
    RemoteNotificationToken(Vec<u8>),
    /// Error returned when remote notification registration fails.
    RemoteNotificationError(String),
    /// One ownership token for a clipboard image or file batch retained by the window host.
    ClipboardMedia(u32),
}

/// Initial capacity for retained focus/visibility/environment batches; larger batches still grow.
pub const EVENT_RESERVE: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub t: f64,
    pub dt: f64,
    pub frame: i64,
    pub tick: i64,
    pub size: (i64, i64),
    pub pointer: (f64, f64),
    pub buttons: Vec<MouseButton>,
    pub keys: Vec<Key>,
    pub events: Vec<Event>,
}


pub fn at_time(time: f64) -> Frame {
    Frame {
        t: time,
        dt: 0.0,
        frame: 0,
        tick: 0,
        size: (0, 0),
        pointer: (0.0, 0.0),
        buttons: Vec::new(),
        keys: Vec::new(),
        events: Vec::new(),
    }
}

pub fn key_name(key: Key) -> String {
    match key {
        Key::KeyChar(c) => c.to_ascii_lowercase().to_string(),
        Key::ArrowUp => "up".into(),
        Key::ArrowDown => "down".into(),
        Key::ArrowLeft => "left".into(),
        Key::ArrowRight => "right".into(),
        Key::Space => "space".into(),
        Key::Enter => "enter".into(),
        Key::Escape => "escape".into(),
        Key::Backspace => "backspace".into(),
        Key::Tab => "tab".into(),
        Key::Shift => "shift".into(),
        Key::Ctrl => "ctrl".into(),
        Key::Alt => "alt".into(),
        Key::Meta => "meta".into(),
        Key::F1 => "f1".into(),
        Key::F2 => "f2".into(),
        Key::F3 => "f3".into(),
        Key::F4 => "f4".into(),
        Key::F5 => "f5".into(),
        Key::F6 => "f6".into(),
        Key::F7 => "f7".into(),
        Key::F8 => "f8".into(),
        Key::F9 => "f9".into(),
        Key::F10 => "f10".into(),
        Key::F11 => "f11".into(),
        Key::F12 => "f12".into(),
        Key::Home => "home".into(),
        Key::End => "end".into(),
        Key::PageUp => "pageup".into(),
        Key::PageDown => "pagedown".into(),
        Key::Insert => "insert".into(),
        Key::Delete => "delete".into(),
        Key::Unknown(n) => format!("unknown:{n}"),
    }
}

pub fn button_name(button: MouseButton) -> &'static str {
    match button {
        MouseButton::LeftButton => "left",
        MouseButton::RightButton => "right",
        MouseButton::MiddleButton => "middle",
        MouseButton::MouseX1 => "x1",
        MouseButton::MouseX2 => "x2",
    }
}

pub fn scroll_phase_name(phase: ScrollPhase) -> &'static str {
    match phase {
        ScrollPhase::Touched => "touched",
        ScrollPhase::Moved => "moved",
        ScrollPhase::Lifted => "lifted",
        ScrollPhase::Momentum => "momentum",
    }
}

fn add(key: Key, keys: &mut Vec<Key>) {
    if !keys.contains(&key) {
        keys.insert(0, key);
    }
}

pub fn keys_after(keys: &[Key], event: &Event) -> Vec<Key> {
    let mut keys = keys.to_vec();
    update_keys(&mut keys, event);
    keys
}

/// Applies one event without replacing the held-key buffer.
pub fn update_keys(keys: &mut Vec<Key>, event: &Event) {
    match event {
        Event::KeyPressed(key) => add(*key, keys),
        Event::KeyReleased(key) => keys.retain(|held| held != key),
        Event::FocusLost => keys.clear(),
        _ => {}
    }
}

pub fn keys_before(previous: &[Key], held: &[Key], events: &[Event]) -> Vec<Key> {
    let mut keys = Vec::new();
    keys_before_into(previous, held, events, &mut keys);
    keys
}

/// Reconstructs the keys before the frame's events, retaining the output's capacity.
pub fn keys_before_into(previous: &[Key], held: &[Key], events: &[Event], keys: &mut Vec<Key>) {
    keys.clear();
    keys.extend_from_slice(held);
    for event in events {
        match event {
            Event::KeyPressed(key) | Event::KeyReleased(key) => {
                if previous.contains(key) {
                    add(*key, keys);
                } else {
                    keys.retain(|held| held != key);
                }
            }
            Event::FocusLost => {
                keys.clear();
                keys.extend_from_slice(previous);
            }
            _ => {}
        }
    }
}

pub fn validate(v: &Frame) -> Result<(), String> {
    let event_valid = |event: &Event| match event {
        Event::PointerMoved(p) | Event::Scrolled(p) | Event::FileDragMoved(p) | Event::FilesDropped { position: p, .. } | Event::FilesDroppedBytes { position: p, .. } | Event::LinkDropped { position: p, .. } => finite_pair(*p),
        Event::PointerPressed(_, p) | Event::PointerReleased(_, p) => finite_pair(*p),
        Event::Pinched(f) => f.is_finite(),
        Event::TrackpadScrolled { delta, time, .. } => finite_pair(*delta) && time.is_finite(),
        Event::TextEditing { start, length, .. } => *start >= 0 && *length >= 0,
        Event::Resized((w, h)) => *w >= 0 && *h >= 0,
        _ => true,
    };
    if !(v.t.is_finite() && v.dt.is_finite() && finite_pair(v.pointer))
        || !v.events.iter().all(event_valid)
    {
        Err("Frame facts must be finite; event dimensions and text ranges must be non-negative.".into())
    } else if v.dt < 0.0 || v.frame < 0 || v.tick < 0 || v.size.0 < 0 || v.size.1 < 0 {
        Err("Frame step, index and dimensions must be non-negative.".into())
    } else {
        Ok(())
    }
}

fn finite_pair((x, y): (f64, f64)) -> bool {
    x.is_finite() && y.is_finite()
}

pub fn identity(v: &Frame) -> String {
    let mut out = String::new();
    put_f64(&mut out, v.t);
    put_f64(&mut out, v.dt);
    put_int(&mut out, v.frame);
    put_int(&mut out, v.tick);
    put_int(&mut out, v.size.0);
    put_int(&mut out, v.size.1);
    put_f64(&mut out, v.pointer.0);
    put_f64(&mut out, v.pointer.1);
    put_len(&mut out, v.buttons.len());
    for button in &v.buttons {
        put_button(&mut out, *button);
    }
    put_len(&mut out, v.keys.len());
    for key in &v.keys {
        put_key(&mut out, *key);
    }
    put_len(&mut out, v.events.len());
    for event in &v.events {
        put_event(&mut out, event);
    }
    out
}

const HEX: &[u8; 16] = b"0123456789abcdef";
fn put_byte(out: &mut String, byte: u8) {
    out.push(HEX[(byte >> 4) as usize] as char);
    out.push(HEX[(byte & 15) as usize] as char);
}
fn put_u64(out: &mut String, value: u64) {
    for byte in value.to_le_bytes() {
        put_byte(out, byte);
    }
}
fn put_int(out: &mut String, value: i64) {
    put_u64(out, value as u64);
}
fn put_f64(out: &mut String, value: f64) {
    put_u64(out, value.to_bits());
}
fn put_len(out: &mut String, len: usize) {
    put_u64(out, len as u64);
}
fn put_str(out: &mut String, value: &str) {
    put_len(out, value.len());
    for byte in value.bytes() {
        put_byte(out, byte);
    }
}
fn put_key(out: &mut String, key: Key) {
    let (tag, value) = match key {
        Key::KeyChar(c) => (0, c as u32 as u64),
        Key::ArrowUp => (1, 0),
        Key::ArrowDown => (2, 0),
        Key::ArrowLeft => (3, 0),
        Key::ArrowRight => (4, 0),
        Key::Space => (5, 0),
        Key::Enter => (6, 0),
        Key::Escape => (7, 0),
        Key::Backspace => (8, 0),
        Key::Tab => (9, 0),
        Key::Shift => (10, 0),
        Key::Ctrl => (11, 0),
        Key::Alt => (12, 0),
        Key::Meta => (13, 0),
        Key::F1 => (14, 0),
        Key::F2 => (15, 0),
        Key::F3 => (16, 0),
        Key::F4 => (17, 0),
        Key::F5 => (18, 0),
        Key::F6 => (19, 0),
        Key::F7 => (20, 0),
        Key::F8 => (21, 0),
        Key::F9 => (22, 0),
        Key::F10 => (23, 0),
        Key::F11 => (24, 0),
        Key::F12 => (25, 0),
        Key::Home => (26, 0),
        Key::End => (27, 0),
        Key::PageUp => (28, 0),
        Key::PageDown => (29, 0),
        Key::Insert => (30, 0),
        Key::Delete => (31, 0),
        Key::Unknown(n) => (32, n as u64),
    };
    put_byte(out, tag);
    put_u64(out, value);
}
fn put_button(out: &mut String, button: MouseButton) {
    put_byte(out, match button {
        MouseButton::LeftButton => 0,
        MouseButton::RightButton => 1,
        MouseButton::MiddleButton => 2,
        MouseButton::MouseX1 => 3,
        MouseButton::MouseX2 => 4,
    });
}
fn put_pair(out: &mut String, pair: (f64, f64)) {
    put_f64(out, pair.0);
    put_f64(out, pair.1);
}
fn put_event(out: &mut String, event: &Event) {
    match event {
        Event::KeyPressed(key) => { put_byte(out, 0); put_key(out, *key); }
        Event::KeyReleased(key) => { put_byte(out, 1); put_key(out, *key); }
        Event::PointerMoved(p) => { put_byte(out, 2); put_pair(out, *p); }
        Event::PointerPressed(button, p) => { put_byte(out, 3); put_button(out, *button); put_pair(out, *p); }
        Event::PointerReleased(button, p) => { put_byte(out, 4); put_button(out, *button); put_pair(out, *p); }
        Event::PointerCancelled(button) => { put_byte(out, 5); put_button(out, *button); }
        Event::Scrolled(p) => { put_byte(out, 6); put_pair(out, *p); }
        Event::TextInput(text) => { put_byte(out, 7); put_str(out, text); }
        Event::Paste(text) => { put_byte(out, 22); put_str(out, text); }
        Event::TextEditing { text, start, length } => { put_byte(out, 8); put_str(out, text); put_int(out, *start); put_int(out, *length); }
        Event::FilesDropped { position, paths } => {
            put_byte(out, 25); put_pair(out, *position);
            match paths {
                Ok(paths) => { put_byte(out, 0); put_len(out, paths.len()); for path in paths { put_str(out, path); } }
                Err(error) => { put_byte(out, 1); put_str(out, error); }
            }
        }
        Event::FilesDroppedBytes { position, paths } => {
            put_byte(out, 32); put_pair(out, *position); put_len(out, paths.len());
            for path in paths {
                put_len(out, path.len());
                for &byte in path { put_byte(out, byte); }
            }
        }
        Event::FileDragMoved(p) => { put_byte(out, 10); put_pair(out, *p); }
        Event::FileDragEnded => put_byte(out, 11),
        Event::Pinched(f) => { put_byte(out, 12); put_f64(out, *f); }
        Event::FileDialog { id, result } => {
            put_byte(out, 13); put_int(out, *id);
            match result {
                Ok(paths) => { put_byte(out, 0); put_len(out, paths.len()); for path in paths { put_str(out, path); } }
                Err(error) => { put_byte(out, 1); put_str(out, error); }
            }
        }
        Event::DialogOpened(id) => { put_byte(out, 14); put_int(out, *id); }
        Event::Resized((w, h)) => { put_byte(out, 15); put_int(out, *w); put_int(out, *h); }
        Event::Touch(t)=> {put_byte(out,24);put_int(out,t.device as i64);put_int(out,t.finger as i64);put_pair(out,t.point);put_f64(out,t.time);put_int(out,i64::from(t.pressure.to_bits()));put_byte(out,t.phase.code() as u8);}
        Event::EnvironmentChanged => put_byte(out, 23),
        Event::FocusLost => put_byte(out, 16),
        Event::FocusGained => put_byte(out, 17),
        Event::Closed => put_byte(out, 18),
        Event::PixelSizeChanged((w, h)) => { put_byte(out, 19); put_int(out, *w); put_int(out, *h); }
        Event::VisibilityChanged(visible) => { put_byte(out, 20); put_byte(out, u8::from(*visible)); }
        Event::TrackpadScrolled { delta, phase, time } => {
            put_byte(out, 21); put_pair(out, *delta);
            put_byte(out, match phase { ScrollPhase::Touched => 0, ScrollPhase::Moved => 1, ScrollPhase::Lifted => 2, ScrollPhase::Momentum => 3 });
            put_f64(out, *time);
        }
        Event::OpenUrl(url) => { put_byte(out, 26); put_str(out, url); }
        Event::LinkDropped { position, uri } => { put_byte(out, 33); put_pair(out, *position); put_str(out, uri); }
        Event::MenuAction(id) => { put_byte(out, 27); put_int(out, *id); }
        Event::NotificationPermission(granted) => { put_byte(out, 28); put_byte(out, u8::from(*granted)); }
        Event::RemoteNotificationToken(bytes) => {
            put_byte(out, 29); put_len(out, bytes.len());
            for &b in bytes { put_byte(out, b); }
        }
        Event::RemoteNotificationError(err) => { put_byte(out, 30); put_str(out, err); }
        Event::ClipboardMedia(id) => { put_byte(out, 31); put_int(out, i64::from(*id)); }
    }
}

fn float_eq(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits()
}
fn pair_eq(a: (f64, f64), b: (f64, f64)) -> bool {
    float_eq(a.0, b.0) && float_eq(a.1, b.1)
}
fn event_eq(a: &Event, b: &Event) -> bool {
    use Event::*;
    match (a, b) {
        (Touch(a),Touch(b))=>a.device==b.device && a.finger==b.finger && a.phase==b.phase && pair_eq(a.point,b.point) && float_eq(a.time,b.time) && a.pressure.to_bits()==b.pressure.to_bits(),
        (KeyPressed(a), KeyPressed(b)) | (KeyReleased(a), KeyReleased(b)) => a == b,
        (PointerMoved(a), PointerMoved(b)) | (Scrolled(a), Scrolled(b)) | (FileDragMoved(a), FileDragMoved(b)) => pair_eq(*a, *b),
        (PointerPressed(ab, ap), PointerPressed(bb, bp)) | (PointerReleased(ab, ap), PointerReleased(bb, bp)) => ab == bb && pair_eq(*ap, *bp),
        (PointerCancelled(a), PointerCancelled(b)) => a == b,
        (TextInput(a), TextInput(b)) => a == b,
        (Paste(a), Paste(b)) | (OpenUrl(a), OpenUrl(b)) | (RemoteNotificationError(a), RemoteNotificationError(b)) => a == b,
        (RemoteNotificationToken(a), RemoteNotificationToken(b)) => a == b,
        (ClipboardMedia(a), ClipboardMedia(b)) => a == b,
        (TextEditing { text: at, start: as_, length: al }, TextEditing { text: bt, start: bs, length: bl }) => at == bt && as_ == bs && al == bl,
        (EnvironmentChanged, EnvironmentChanged) | (FileDragEnded, FileDragEnded) | (FocusLost, FocusLost) | (FocusGained, FocusGained) | (Closed, Closed) => true,
        (Pinched(a), Pinched(b)) => float_eq(*a, *b),
        (FileDialog { id: ai, result: ar }, FileDialog { id: bi, result: br }) => ai == bi && ar == br,
        (FilesDroppedBytes { position: a, paths: ap }, FilesDroppedBytes { position: b, paths: bp }) => pair_eq(*a, *b) && ap == bp,
        (FilesDropped { position: a, paths: ap }, FilesDropped { position: b, paths: bp }) => pair_eq(*a, *b) && ap == bp,
        (LinkDropped { position: a, uri: au }, LinkDropped { position: b, uri: bu }) => pair_eq(*a, *b) && au == bu,
        (DialogOpened(a), DialogOpened(b)) | (MenuAction(a), MenuAction(b)) => a == b,
        (Resized(a), Resized(b)) | (PixelSizeChanged(a), PixelSizeChanged(b)) => a == b,
        (VisibilityChanged(a), VisibilityChanged(b)) | (NotificationPermission(a), NotificationPermission(b)) => a == b,
        (TrackpadScrolled { delta: ad, phase: ap, time: at }, TrackpadScrolled { delta: bd, phase: bp, time: bt }) => pair_eq(*ad, *bd) && ap == bp && float_eq(*at, *bt),
        _ => false,
    }
}

pub fn equal(a: &Frame, b: &Frame) -> bool {
    float_eq(a.t, b.t)
        && float_eq(a.dt, b.dt)
        && a.frame == b.frame
        && a.tick == b.tick
        && a.size == b.size
        && pair_eq(a.pointer, b.pointer)
        && a.buttons == b.buttons
        && a.keys == b.keys
        && a.events.len() == b.events.len()
        && a.events.iter().zip(&b.events).all(|(a, b)| event_eq(a, b))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Apple,
    Other,
}

pub fn platform_of_name(name: &str) -> Platform {
    match name {
        "macOS" | "Mac OS X" => Platform::Apple,
        _ => Platform::Other,
    }
}
pub fn primary(platform: Platform) -> Key {
    match platform {
        Platform::Apple => Key::Meta,
        Platform::Other => Key::Ctrl,
    }
}
/// Whether the key that commands is held: Command on Apple, Control elsewhere. A Mac's Control is not a second Command:
/// it copies, pastes, selects and undoes nothing.
pub fn command_held(platform: Platform, keys: &[Key]) -> bool {
    keys.contains(&primary(platform))
}
/// Whether a key pressed now is part of a shortcut, so that Tab does not move the focus and Enter does not commit. On
/// Apple that is Control's as well as Command's.
pub fn chord_held(platform: Platform, keys: &[Key]) -> bool {
    keys.contains(&Key::Ctrl) || command_held(platform, keys)
}
pub fn word_held(platform: Platform, keys: &[Key]) -> bool {
    keys.contains(&match platform { Platform::Apple => Key::Alt, Platform::Other => Key::Ctrl })
}


pub mod gate {
    use super::{Event, Key};
    pub use super::Frame;

    #[derive(Clone, Debug)]
    pub struct Gate {
        pub prompt: bool,
        pub menu: bool,
        pub leader: bool,
        pub text_focus: bool,
        pub focus_on_picture: bool,
        pub pointer_on_picture: bool,
        pub window_key: bool,
        pub pressed: bool,
        /// Prior frame pointer; only this and `previous_held` are read (avoids cloning a Frame).
        pub previous_pointer: (f64, f64),
        pub previous_held: bool,
        pub blocked: Vec<Key>,
    }

    fn pointer_event(event: &Event) -> bool {
        matches!(event,
            Event::PointerMoved(_) | Event::PointerPressed(_, _) | Event::PointerReleased(_, _)
            | Event::PointerCancelled(_) | Event::Scrolled(_) | Event::Pinched(_)
            | Event::TrackpadScrolled { .. } | Event::Touch(_))
    }
    fn key_event(event: &Event) -> bool {
        matches!(event, Event::KeyPressed(_) | Event::KeyReleased(_) | Event::TextInput(_) | Event::TextEditing { .. } | Event::Paste(_))
    }

    pub fn gate(g: &Gate, mut live: Frame) -> (Frame, Vec<Key>) {
        let on_picture = !g.prompt && !g.menu && g.pointer_on_picture && g.window_key;
        if !( g.previous_held || ((live.buttons.is_empty() || g.pressed) && on_picture) ) {
            live.pointer = g.previous_pointer;
            live.buttons.clear();
            live.events.retain(|event| !pointer_event(event));
        }
        if g.prompt || g.menu || g.leader || g.text_focus || !g.focus_on_picture {
            let blocked = std::mem::take(&mut live.keys);
            live.events.retain(|event| !key_event(event));
            (live, blocked)
        } else {
            let blocked: Vec<Key> = live.keys.iter().copied().filter(|key| g.blocked.contains(key)).collect();
            live.keys.retain(|key| !blocked.contains(key));
            live.events.retain(|event| match event {
                Event::KeyPressed(key) | Event::KeyReleased(key) => !blocked.contains(key),
                _ => true,
            });
            (live, blocked)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(keys: Vec<Key>, buttons: Vec<MouseButton>, pointer: (f64, f64), events: Vec<Event>) -> Frame {
        Frame { t: 0.0, dt: 1.0 / 60.0, frame: 0, tick: 0, size: (100, 100), pointer, buttons, keys, events }
    }
    fn open() -> gate::Gate {
        gate::Gate {
            prompt: false, menu: false, leader: false, text_focus: false,
            focus_on_picture: true, pointer_on_picture: true, window_key: true,
            pressed: false, previous_pointer: (10.0, 10.0), previous_held: false, blocked: vec![],
        }
    }
    fn presses(key: Key) -> Frame {
        input(vec![key], vec![], (10.0, 10.0), vec![Event::KeyPressed(key), Event::TextInput(key_name(key).into())])
    }
    fn sees(frame: &Frame, key: Key) -> bool {
        frame.keys.contains(&key) || frame.events.contains(&Event::KeyPressed(key))
    }

    #[test]
    fn gate_behavior() {
        let open = open();
        for (what, gate, reaches) in [
            ("a viewer or canvas in focus", open.clone(), true),
            ("the graph pane in focus", gate::Gate { focus_on_picture: false, ..open.clone() }, false),
            ("the text pane in focus", gate::Gate { focus_on_picture: false, text_focus: true, ..open.clone() }, false),
            ("a leader half typed", gate::Gate { leader: true, ..open.clone() }, false),
            ("a prompt", gate::Gate { prompt: true, ..open.clone() }, false),
            ("a menu", gate::Gate { menu: true, ..open.clone() }, false),
            ("a text field in a canvas in focus", gate::Gate { text_focus: true, ..open.clone() }, false),
        ] {
            for key in [Key::Escape, Key::KeyChar('q')] {
                let (seen, _) = gate::gate(&gate, presses(key));
                assert_eq!(sees(&seen, key), reaches, "{}: {} {} the sketch", what, key_name(key), if reaches { "did not reach" } else { "reached" });
                assert_eq!(seen.events.iter().any(|event| matches!(event, Event::TextInput(_))), reaches, "{}: typed text and the key disagree", what);
            }
        }

        let closing = gate::Gate { leader: true, ..open.clone() };
        let (seen, blocked) = gate::gate(&closing, presses(Key::Escape));
        assert!(!sees(&seen, Key::Escape) && blocked == vec![Key::Escape], "the leader's Esc reached the sketch or was not remembered");
        let held = input(vec![Key::Escape], vec![], (10.0, 10.0), vec![]);
        let (seen, blocked) = gate::gate(&gate::Gate { blocked: blocked, ..open.clone() }, held.clone());
        assert!(!sees(&seen, Key::Escape) && blocked == vec![Key::Escape], "a held Esc leaked when the keyboard came back");
        let (seen, blocked) = gate::gate(
            &gate::Gate { blocked: blocked, ..open.clone() },
            input(vec![Key::Escape, Key::KeyChar('q')], vec![], (10.0, 10.0), vec![Event::KeyPressed(Key::KeyChar('q'))]),
        );
        assert!(!sees(&seen, Key::Escape) && sees(&seen, Key::KeyChar('q')) && blocked == vec![Key::Escape], "another key was hidden with the held one");
        let (seen, blocked) = gate::gate(&gate::Gate { blocked: blocked, ..open.clone() }, input(vec![], vec![], (10.0, 10.0), vec![Event::KeyReleased(Key::Escape)]));
        assert!(blocked.is_empty() && seen.keys.is_empty(), "a released key stayed hidden");
        let (seen, _) = gate::gate(&gate::Gate { blocked, ..open.clone() }, presses(Key::Escape));
        assert!(sees(&seen, Key::Escape), "a fresh press after the release did not reach the sketch");

        let moved = input(vec![], vec![], (50.0, 50.0), vec![Event::PointerMoved((50.0, 50.0))]);
        let away = gate::Gate { pointer_on_picture: false, previous_pointer: (5.0, 5.0), previous_held: false, ..open };
        let (seen, _) = gate::gate(&away, moved.clone());
        assert!(seen.pointer == (5.0, 5.0) && seen.events.is_empty(), "the pointer left the picture and the sketch followed");
        let (seen, _) = gate::gate(&gate::Gate { pointer_on_picture: true, ..away.clone() }, moved.clone());
        assert!(seen.pointer == (50.0, 50.0) && !seen.events.is_empty(), "the pointer over the picture was hidden");
        let (seen, _) = gate::gate(&gate::Gate { window_key: false, pointer_on_picture: true, ..away.clone() }, moved.clone());
        assert!(seen.pointer == (5.0, 5.0) && seen.events.is_empty(), "a pointer over an unfocused window reached the sketch");
        let (seen, _) = gate::gate(&gate::Gate { prompt: true, pointer_on_picture: true, ..away.clone() }, moved);
        assert!(seen.pointer == (5.0, 5.0), "a prompt did not hold the pointer");
        let drag = input(vec![], vec![MouseButton::LeftButton], (50.0, 50.0), vec![Event::PointerMoved((50.0, 50.0))]);
        let (seen, _) = gate::gate(&gate::Gate { previous_pointer: (5.0, 5.0), previous_held: true, ..away.clone() }, drag.clone());
        assert!(seen.pointer == (50.0, 50.0), "a drag that began on the picture was cut off");
        let (seen, _) = gate::gate(&away, drag.clone());
        assert!(seen.buttons.is_empty() && seen.pointer == (5.0, 5.0), "a drag that began elsewhere became the sketch's");
        let (seen, _) = gate::gate(&gate::Gate { pointer_on_picture: true, pressed: true, ..away }, drag);
        assert!(!seen.buttons.is_empty(), "a press on the picture was hidden");
    }
    
    #[test]
    fn time_only_frame_has_empty_input_facts() {
        let frame = at_time(12.5);
        assert_eq!(frame.t, 12.5);
        assert_eq!(frame.dt, 0.0);
        assert_eq!((frame.frame, frame.tick, frame.size.0, frame.size.1), (0, 0, 0, 0));
        assert_eq!(frame.pointer, (0.0, 0.0));
        assert!(frame.buttons.is_empty() && frame.keys.is_empty() && frame.events.is_empty());
    }

    #[test]
    fn key_snapshots_reconstruct_ordered_frame_transitions() {
        let a = Key::KeyChar('a');
        let b = Key::KeyChar('b');
        let previous = [a];
        let held = [b];
        let events = [Event::KeyReleased(a), Event::KeyPressed(b)];
        let before = keys_before(&previous, &held, &events);
        assert_eq!(before, vec![a]);
        let after = events.iter().fold(before, |keys, event| keys_after(&keys, event));
        assert_eq!(after, held.to_vec());
        let mut retained = Vec::with_capacity(8);
        let pointer = retained.as_ptr();
        for _ in 0..100 {
            keys_before_into(&previous, &held, &events, &mut retained);
            assert_eq!(retained, previous);
            for event in &events { update_keys(&mut retained, event); }
            assert_eq!(retained, held);
            update_keys(&mut retained, &Event::FocusLost);
            assert!(retained.is_empty());
            assert_eq!(retained.as_ptr(), pointer);
        }
    }

    #[test]
    fn key_state_reconstruction() {
        let a = Key::KeyChar('a');
        let b = Key::KeyChar('b');
        let c = Key::KeyChar('c');
        assert_eq!(keys_after(&[a, b], &Event::KeyPressed(b)), vec![a, b]);
        assert_eq!(keys_after(&[a, b], &Event::KeyPressed(c)), vec![c, a, b]);
        assert_eq!(keys_after(&[a, b], &Event::KeyReleased(a)), vec![b]);
        assert!(keys_after(&[a, b], &Event::FocusLost).is_empty());

        assert_eq!(keys_before(&[a], &[b], &[Event::KeyPressed(a)]), vec![a, b]);
        assert_eq!(keys_before(&[], &[a, b], &[Event::KeyReleased(a)]), vec![b]);
        assert_eq!(keys_before(&[a], &[b], &[Event::FocusLost]), vec![a]);
    }

    #[test]
    fn canonical_names_and_platform_modifiers() {
        let names = [
            (Key::KeyChar('Q'), "q"),
            (Key::ArrowUp, "up"), (Key::ArrowDown, "down"),
            (Key::ArrowLeft, "left"), (Key::ArrowRight, "right"),
            (Key::Space, "space"), (Key::Enter, "enter"), (Key::Escape, "escape"),
            (Key::Backspace, "backspace"), (Key::Tab, "tab"), (Key::Shift, "shift"),
            (Key::Ctrl, "ctrl"), (Key::Alt, "alt"), (Key::Meta, "meta"),
            (Key::F1, "f1"), (Key::F2, "f2"), (Key::F3, "f3"), (Key::F4, "f4"),
            (Key::F5, "f5"), (Key::F6, "f6"), (Key::F7, "f7"), (Key::F8, "f8"),
            (Key::F9, "f9"), (Key::F10, "f10"), (Key::F11, "f11"), (Key::F12, "f12"),
            (Key::Home, "home"), (Key::End, "end"), (Key::PageUp, "pageup"),
            (Key::PageDown, "pagedown"), (Key::Insert, "insert"), (Key::Delete, "delete"),
            (Key::Unknown(-7), "unknown:-7"),
        ];
        for (key, name) in names {
            assert_eq!(key_name(key), name);
        }
        assert_eq!(
            [MouseButton::LeftButton, MouseButton::RightButton, MouseButton::MiddleButton, MouseButton::MouseX1, MouseButton::MouseX2]
                .map(button_name),
            ["left", "right", "middle", "x1", "x2"]
        );
        assert_eq!(
            [ScrollPhase::Touched, ScrollPhase::Moved, ScrollPhase::Lifted, ScrollPhase::Momentum]
                .map(scroll_phase_name),
            ["touched", "moved", "lifted", "momentum"]
        );

        let apple = platform_of_name("macOS");
        assert_eq!(apple, Platform::Apple);
        assert_eq!(platform_of_name("Mac OS X"), Platform::Apple);
        assert_eq!(platform_of_name("macos"), Platform::Other);
        assert_eq!(primary(apple), Key::Meta);
        assert_eq!(primary(Platform::Other), Key::Ctrl);
        assert!(command_held(apple, &[Key::Meta]));
        assert!(!command_held(apple, &[Key::Ctrl]));
        assert!(!command_held(apple, &[Key::Alt]));
        assert!(chord_held(apple, &[Key::Ctrl]) && chord_held(apple, &[Key::Meta]) && !chord_held(apple, &[Key::Shift]));
        assert!(chord_held(Platform::Other, &[Key::Ctrl]) && !chord_held(Platform::Other, &[Key::Meta]));
        assert!(command_held(Platform::Other, &[Key::Ctrl]));
        assert!(!command_held(Platform::Other, &[Key::Meta]));
        assert!(word_held(apple, &[Key::Alt]));
        assert!(!word_held(apple, &[Key::Ctrl]));
        assert!(word_held(Platform::Other, &[Key::Ctrl]));
    }

    #[test]
    fn frame_validation_boundaries() {
        let mut frame = at_time(0.0);
        assert_eq!(validate(&frame), Ok(()));
        frame.size = (0, 0);
        frame.events = vec![
            Event::Resized((0, 0)),
            Event::TextEditing { text: "".into(), start: 0, length: 0 },
            Event::PixelSizeChanged((-1, -1)),
        ];
        assert_eq!(validate(&frame), Ok(()));

        let facts_error = "Frame facts must be finite; event dimensions and text ranges must be non-negative.";
        let bounds_error = "Frame step, index and dimensions must be non-negative.";
        let mut invalid = at_time(0.0);
        invalid.t = f64::NAN;
        assert_eq!(validate(&invalid), Err(facts_error.into()));
        invalid = at_time(0.0);
        invalid.dt = f64::INFINITY;
        assert_eq!(validate(&invalid), Err(facts_error.into()));
        invalid = at_time(0.0);
        invalid.pointer = (0.0, f64::NEG_INFINITY);
        assert_eq!(validate(&invalid), Err(facts_error.into()));
        invalid = at_time(0.0);
        invalid.events = vec![Event::PointerMoved((f64::NAN, 0.0))];
        assert_eq!(validate(&invalid), Err(facts_error.into()));
        invalid.events = vec![Event::TextEditing { text: "".into(), start: -1, length: 0 }];
        assert_eq!(validate(&invalid), Err(facts_error.into()));
        invalid.events = vec![Event::Resized((0, -1))];
        assert_eq!(validate(&invalid), Err(facts_error.into()));

        invalid = at_time(0.0);
        invalid.dt = -0.1;
        assert_eq!(validate(&invalid), Err(bounds_error.into()));
        invalid = at_time(0.0);
        invalid.frame = -1;
        assert_eq!(validate(&invalid), Err(bounds_error.into()));
        invalid = at_time(0.0);
        invalid.tick = -1;
        assert_eq!(validate(&invalid), Err(bounds_error.into()));
        invalid = at_time(0.0);
        invalid.size = (-1, 0);
        assert_eq!(validate(&invalid), Err(bounds_error.into()));
    }

    #[test]
    fn exact_frame_identity_and_event_payloads() {
        let mut positive_zero = at_time(0.0);
        let mut negative_zero = positive_zero.clone();
        negative_zero.pointer.0 = -0.0;
        assert!(!equal(&positive_zero, &negative_zero));
        assert_ne!(identity(&positive_zero), identity(&negative_zero));

        let nan_a = f64::from_bits(0x7ff8_0000_0000_0001);
        let nan_b = f64::from_bits(0x7ff8_0000_0000_0002);
        positive_zero.t = nan_a;
        negative_zero = positive_zero.clone();
        assert!(equal(&positive_zero, &negative_zero));
        assert_eq!(identity(&positive_zero), identity(&negative_zero));
        negative_zero.t = nan_b;
        assert!(!equal(&positive_zero, &negative_zero));
        assert_ne!(identity(&positive_zero), identity(&negative_zero));

        let mut event_a = at_time(0.0);
        event_a.events = vec![Event::Pinched(-0.0)];
        let mut event_b = event_a.clone();
        event_b.events[0] = Event::Pinched(0.0);
        assert!(!equal(&event_a, &event_b));
        assert_ne!(identity(&event_a), identity(&event_b));
        event_a.events[0] = Event::Pinched(nan_a);
        event_b.events[0] = Event::Pinched(nan_a);
        assert!(equal(&event_a, &event_b));
        assert_eq!(identity(&event_a), identity(&event_b));
        event_b.events[0] = Event::Pinched(nan_b);
        assert!(!equal(&event_a, &event_b));
        assert_ne!(identity(&event_a), identity(&event_b));

        let payload_changes = [
            (Event::KeyPressed(Key::KeyChar('a')), Event::KeyPressed(Key::KeyChar('b'))),
            (Event::PointerMoved((1.0, 2.0)), Event::PointerMoved((1.0, 3.0))),
            (Event::PointerPressed(MouseButton::LeftButton, (1.0, 2.0)), Event::PointerPressed(MouseButton::RightButton, (1.0, 2.0))),
            (Event::TextInput("first".into()), Event::TextInput("other".into())),
            (Event::TextEditing { text: "x".into(), start: 1, length: 2 }, Event::TextEditing { text: "x".into(), start: 2, length: 2 }),
            (Event::FilesDropped {position:(1.0,2.0),paths:Ok(vec!["a".into()])}, Event::FilesDropped {position:(1.0,2.0),paths:Ok(vec!["b".into()])}),
            (Event::FilesDropped {position:(0.0,2.0),paths:Err("limit".into())}, Event::FilesDropped {position:(-0.0,2.0),paths:Err("limit".into())}),
            (Event::Pinched(1.0), Event::Pinched(2.0)),
            (Event::FileDialog { id: 4, result: Ok(vec!["a".into()]) }, Event::FileDialog { id: 4, result: Ok(vec!["b".into()]) }),
            (Event::DialogOpened(4), Event::DialogOpened(5)),
            (Event::Resized((10, 20)), Event::Resized((10, 21))),
            (Event::VisibilityChanged(false), Event::VisibilityChanged(true)),
            (Event::TrackpadScrolled { delta: (1.0, 2.0), phase: ScrollPhase::Moved, time: 3.0 }, Event::TrackpadScrolled { delta: (1.0, 2.0), phase: ScrollPhase::Lifted, time: 3.0 }),
            (Event::OpenUrl("agentpack://a".into()), Event::OpenUrl("agentpack://b".into())),
            (Event::MenuAction(1), Event::MenuAction(2)),
            (Event::NotificationPermission(false), Event::NotificationPermission(true)),
            (Event::RemoteNotificationToken(vec![0x00, 0xab]), Event::RemoteNotificationToken(vec![0x00, 0xac])),
            (Event::RemoteNotificationError("a".into()), Event::RemoteNotificationError("b".into())),
        ];
        for (before, after) in payload_changes {
            let mut a = at_time(0.0);
            a.events = vec![before];
            let mut b = at_time(0.0);
            b.events = vec![after];
            assert!(!equal(&a, &b));
            assert_ne!(identity(&a), identity(&b));
        }

        let mut ordered = at_time(0.0);
        ordered.events = vec![Event::KeyPressed(Key::Escape), Event::TextInput("x".into())];
        let mut reversed = ordered.clone();
        reversed.events.reverse();
        assert!(!equal(&ordered, &reversed));
        assert_ne!(identity(&ordered), identity(&reversed));
    }
}
