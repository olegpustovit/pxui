//! The numbering of keys, buttons and events at the `libpxui` C ABI (`pxui.h`, `pxui_types::Event`), so a Rust host
//! encodes `Event` to the wire and the library decodes it from one definition. The numbers are the ABI contract:
//! `pxui_abi` asserts they equal `pxui_types`.
use crate::{Event, Key, MouseButton, ScrollPhase};

pub const KEY_SPECIAL: u32 = 0x11_0000;
pub const KEY_UNKNOWN: u32 = 0x8000_0000;

/// The special keys in `pxui.h` order: key code `KEY_SPECIAL + n` is `SPECIAL_KEYS[n]`.
pub const SPECIAL_KEYS: [Key; 31] = [
    Key::ArrowUp, Key::ArrowDown, Key::ArrowLeft, Key::ArrowRight, Key::Space, Key::Enter, Key::Escape, Key::Backspace,
    Key::Tab, Key::Shift, Key::Ctrl, Key::Alt, Key::Meta,
    Key::F1, Key::F2, Key::F3, Key::F4, Key::F5, Key::F6, Key::F7, Key::F8, Key::F9, Key::F10, Key::F11, Key::F12,
    Key::Home, Key::End, Key::PageUp, Key::PageDown, Key::Insert, Key::Delete,
];

impl Key {
    /// The key's code on the wire: a character is its scalar value, a special key `KEY_SPECIAL + n`.
    pub fn code(self) -> u32 {
        match self {
            Key::KeyChar(c) => c as u32,
            // ponytail: platform codes outside 0..2^31 are truncated; widen the event if one ever matters
            Key::Unknown(code) => KEY_UNKNOWN | (code as u32 & !KEY_UNKNOWN),
            special => SPECIAL_KEYS.iter().position(|k| *k == special).map_or(KEY_UNKNOWN, |n| KEY_SPECIAL + n as u32),
        }
    }

    pub fn from_code(code: u32) -> Option<Key> {
        if code >= KEY_UNKNOWN { return Some(Key::Unknown(i64::from(code - KEY_UNKNOWN))); }
        if code >= KEY_SPECIAL { return SPECIAL_KEYS.get((code - KEY_SPECIAL) as usize).copied(); }
        char::from_u32(code).filter(|c| *c != '\0').map(Key::KeyChar)
    }
}

impl MouseButton {
    pub fn code(self) -> u32 {
        match self { MouseButton::LeftButton => 0, MouseButton::RightButton => 1, MouseButton::MiddleButton => 2, MouseButton::MouseX1 => 3, MouseButton::MouseX2 => 4 }
    }

    pub fn from_code(code: u32) -> Option<MouseButton> {
        Some(match code { 0 => MouseButton::LeftButton, 1 => MouseButton::RightButton, 2 => MouseButton::MiddleButton, 3 => MouseButton::MouseX1, 4 => MouseButton::MouseX2, _ => return None })
    }
}

impl From<Key> for u32 { fn from(key: Key) -> u32 { key.code() } }
impl From<MouseButton> for u32 { fn from(button: MouseButton) -> u32 { button.code() } }

pub const KEY_PRESSED: u32 = 1;
pub const KEY_RELEASED: u32 = 2;
pub const POINTER_MOVED: u32 = 3;
pub const POINTER_PRESSED: u32 = 4;
pub const POINTER_RELEASED: u32 = 5;
pub const POINTER_CANCELLED: u32 = 6;
pub const SCROLLED: u32 = 7;
pub const TEXT_INPUT: u32 = 8;
pub const PASTE: u32 = 9;
pub const TEXT_EDITING: u32 = 10;
// 11 (FILE_DROPPED, one path) is reserved and never reused: FILES_DROPPED carries any number of paths.
pub const FILE_DRAG_MOVED: u32 = 12;
pub const FILE_DRAG_ENDED: u32 = 13;
pub const PINCHED: u32 = 14;
pub const FILE_DIALOG: u32 = 15;
pub const DIALOG_OPENED: u32 = 16;
pub const RESIZED: u32 = 17;
pub const FOCUS_LOST: u32 = 18;
pub const FOCUS_GAINED: u32 = 19;
pub const CLOSED: u32 = 20;
pub const PIXEL_SIZE_CHANGED: u32 = 21;
pub const VISIBILITY_CHANGED: u32 = 22;
pub const TRACKPAD_SCROLLED: u32 = 23;
pub const ENVIRONMENT_CHANGED: u32 = 24;
pub const TOUCH: u32 = 25;
pub const FILES_DROPPED: u32 = 26;
pub const OPEN_URL: u32 = 27;
pub const MENU_ACTION: u32 = 28;
pub const NOTIFICATION_PERMISSION: u32 = 29;
pub const REMOTE_NOTIFICATION_TOKEN: u32 = 30;
pub const REMOTE_NOTIFICATION_ERROR: u32 = 31;
pub const CLIPBOARD_MEDIA: u32 = 32;

const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_hex_token(s: &str) -> Option<Vec<u8>> {
    if s.len() > 4096 { return None; }
    decode_hex(s)
}

fn decode_hex(s: &str) -> Option<Vec<u8>> {
    let bytes = s.as_bytes();
    if !bytes.len().is_multiple_of(2) { return None; }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        out.push((hex_nibble(pair[0])? << 4) | hex_nibble(pair[1])?);
    }
    Some(out)
}

/// Append a NUL-separated list of hex paths to UTF-8 event or carry storage.
pub fn append_file_bytes(text: &mut String, paths: &[Vec<u8>]) {
    for (i, path) in paths.iter().enumerate() {
        if i != 0 { text.push('\0'); }
        for &byte in path {
            text.push(HEX_DIGITS[(byte >> 4) as usize] as char);
            text.push(HEX_DIGITS[(byte & 15) as usize] as char);
        }
    }
}

/// Semantic wire fields. Touch carries a typed borrow; other payloads use UTF-8 text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Raw<'a> { pub kind: u32, pub code: u32, pub x: f64, pub y: f64, pub value: f64, pub text: Option<&'a str>, pub touch:Option<&'a crate::Touch> }

impl Event {
    /// Keep the ordinary UTF-8 event whenever possible. Refuse a whole batch that cannot fit one wire event.
    pub fn files_dropped(position: (f64, f64), paths: Vec<Vec<u8>>) -> Event {
        let utf8 = paths.iter().all(|p| std::str::from_utf8(p).is_ok());
        let bytes = paths.iter().map(Vec::len).sum::<usize>();
        if paths.len() > 1_000_000 || bytes.saturating_mul(if utf8 { 1 } else { 2 }).saturating_add(paths.len().saturating_sub(1)) > 16 * 1024 * 1024
            || paths.iter().any(|p| p.is_empty() || p.contains(&0))
        {
            return Event::FilesDropped { position, paths: Err("The file drop was invalid or too large.".into()) };
        }
        if utf8 {
            let paths = paths.into_iter().map(String::from_utf8).collect::<Result<_, _>>().map_err(|e| e.to_string());
            Event::FilesDropped { position, paths }
        } else {
            Event::FilesDroppedBytes { position, paths }
        }
    }

    /// The event as the wire carries it. `scratch` holds the text a dialog result joins; it must outlive the `Raw`.
    pub fn raw<'a>(&'a self, scratch: &'a mut String) -> Raw<'a> {
        let raw = |kind, code, x, y, value, text| Raw { kind, code, x, y, value, text: Some(text), touch:None };
        match self {
            Event::Touch(t)=>Raw {kind:TOUCH,code:t.phase.code(),x:t.point.0,y:t.point.1,value:t.time,text:None,touch:Some(t)},
            Event::KeyPressed(k) => raw(KEY_PRESSED, k.code(), 0.0, 0.0, 0.0, ""),
            Event::KeyReleased(k) => raw(KEY_RELEASED, k.code(), 0.0, 0.0, 0.0, ""),
            Event::PointerMoved((x, y)) => raw(POINTER_MOVED, 0, *x, *y, 0.0, ""),
            Event::PointerPressed(b, (x, y)) => raw(POINTER_PRESSED, b.code(), *x, *y, 0.0, ""),
            Event::PointerReleased(b, (x, y)) => raw(POINTER_RELEASED, b.code(), *x, *y, 0.0, ""),
            Event::PointerCancelled(b) => raw(POINTER_CANCELLED, b.code(), 0.0, 0.0, 0.0, ""),
            Event::Scrolled((x, y)) => raw(SCROLLED, 0, *x, *y, 0.0, ""),
            Event::TextInput(s) => raw(TEXT_INPUT, 0, 0.0, 0.0, 0.0, s),
            Event::Paste(s) => raw(PASTE, 0, 0.0, 0.0, 0.0, s),
            Event::TextEditing { text, start, length } => raw(TEXT_EDITING, 0, *start as f64, *length as f64, 0.0, text),
            Event::FilesDropped { position: (x,y), paths } => match paths {
                Ok(paths) => {
                    scratch.clear();
                    for (index,path) in paths.iter().enumerate() {if index!=0 {scratch.push('\0');} scratch.push_str(path);}
                    raw(FILES_DROPPED,0,*x,*y,0.0,scratch)
                }
                Err(error) => raw(FILES_DROPPED,1,*x,*y,0.0,error),
            },
            Event::FilesDroppedBytes { position: (x, y), paths } => {
                scratch.clear();
                append_file_bytes(scratch, paths);
                raw(FILES_DROPPED, 2, *x, *y, 0.0, scratch)
            }
            Event::FileDragMoved((x, y)) => raw(FILE_DRAG_MOVED, 0, *x, *y, 0.0, ""),
            Event::FileDragEnded => raw(FILE_DRAG_ENDED, 0, 0.0, 0.0, 0.0, ""),
            Event::Pinched(v) => raw(PINCHED, 0, 0.0, 0.0, *v, ""),
            Event::FileDialog { id, result } => match result {
                Ok(paths) => {
                    scratch.clear();
                    for (index, path) in paths.iter().enumerate() {
                        if index != 0 { scratch.push('\0'); }
                        scratch.push_str(path);
                    }
                    raw(FILE_DIALOG, 0, 0.0, 0.0, *id as f64, scratch)
                }
                Err(error) => raw(FILE_DIALOG, 1, 0.0, 0.0, *id as f64, error),
            },
            Event::DialogOpened(id) => raw(DIALOG_OPENED, *id as u32, 0.0, 0.0, 0.0, ""),
            Event::Resized((w, h)) => raw(RESIZED, 0, *w as f64, *h as f64, 0.0, ""),
            Event::FocusLost => raw(FOCUS_LOST, 0, 0.0, 0.0, 0.0, ""),
            Event::FocusGained => raw(FOCUS_GAINED, 0, 0.0, 0.0, 0.0, ""),
            Event::Closed => raw(CLOSED, 0, 0.0, 0.0, 0.0, ""),
            Event::PixelSizeChanged((w, h)) => raw(PIXEL_SIZE_CHANGED, 0, *w as f64, *h as f64, 0.0, ""),
            Event::EnvironmentChanged => raw(ENVIRONMENT_CHANGED, 0, 0.0, 0.0, 0.0, ""),
            Event::VisibilityChanged(v) => raw(VISIBILITY_CHANGED, 0, 0.0, 0.0, *v as u8 as f64, ""),
            Event::TrackpadScrolled { delta: (x, y), phase, time } => {
                let code = match phase { ScrollPhase::Touched => 0, ScrollPhase::Moved => 1, ScrollPhase::Lifted => 2, ScrollPhase::Momentum => 3 };
                raw(TRACKPAD_SCROLLED, code, *x, *y, *time, "")
            }
            Event::OpenUrl(url) => raw(OPEN_URL, 0, 0.0, 0.0, 0.0, url),
            // The C ABI has no kind for it: no record, which every reader drops.
            Event::LinkDropped { .. } => raw(0, 0, 0.0, 0.0, 0.0, ""),
            // shortcut: MenuAction id crosses as f64 (exact to 2^53), matching FILE_DIALOG.
            Event::MenuAction(id) => raw(MENU_ACTION, 0, 0.0, 0.0, *id as f64, ""),
            Event::NotificationPermission(granted) => raw(NOTIFICATION_PERMISSION, 0, 0.0, 0.0, u8::from(*granted) as f64, ""),
            Event::RemoteNotificationToken(bytes) => {
                scratch.clear();
                for &b in bytes {
                    scratch.push(HEX_DIGITS[(b >> 4) as usize] as char);
                    scratch.push(HEX_DIGITS[(b & 0x0f) as usize] as char);
                }
                raw(REMOTE_NOTIFICATION_TOKEN, 0, 0.0, 0.0, 0.0, scratch)
            }
            Event::RemoteNotificationError(err) => raw(REMOTE_NOTIFICATION_ERROR, 0, 0.0, 0.0, 0.0, err),
            Event::ClipboardMedia(id) => raw(CLIPBOARD_MEDIA, *id, 0.0, 0.0, 0.0, ""),
        }
    }

    /// The event a wire record encodes, or `None` for an unknown kind, code or a missing payload.
    pub fn from_raw(e: &Raw) -> Option<Event> {
        let s = e.text;
        Some(match e.kind {
            TOUCH=> {let t=*e.touch?;if !t.valid() {return None;} Event::Touch(t)},
            KEY_PRESSED => Event::KeyPressed(Key::from_code(e.code)?),
            KEY_RELEASED => Event::KeyReleased(Key::from_code(e.code)?),
            POINTER_MOVED => Event::PointerMoved((e.x, e.y)),
            POINTER_PRESSED => Event::PointerPressed(MouseButton::from_code(e.code)?, (e.x, e.y)),
            POINTER_RELEASED => Event::PointerReleased(MouseButton::from_code(e.code)?, (e.x, e.y)),
            POINTER_CANCELLED => Event::PointerCancelled(MouseButton::from_code(e.code)?),
            SCROLLED => Event::Scrolled((e.x, e.y)),
            TEXT_INPUT => Event::TextInput(s?.into()),
            PASTE => Event::Paste(s?.to_owned()),
            TEXT_EDITING => Event::TextEditing { text: s?.into(), start: e.x as i64, length: e.y as i64 },
            FILES_DROPPED => {
                if !e.x.is_finite() || !e.y.is_finite() {return None;}
                if e.code == 2 {
                    let mut paths = Vec::new();
                    for hex in s?.split('\0') {
                        if hex.is_empty() || paths.len() == 1_000_000 { return None; }
                        let path = decode_hex(hex)?;
                        if path.contains(&0) { return None; }
                        paths.push(path);
                    }
                    return Some(Event::FilesDroppedBytes { position: (e.x, e.y), paths });
                }
                Event::FilesDropped {position:(e.x,e.y),paths:match e.code {
                    0=>Ok(if s?.is_empty() {Vec::new()} else {s?.split('\0').map(str::to_owned).collect()}),
                    1=>Err(s?.to_owned()),
                    _=>return None,
                }}
            },
            FILE_DRAG_MOVED => Event::FileDragMoved((e.x, e.y)),
            FILE_DRAG_ENDED => Event::FileDragEnded,
            PINCHED => Event::Pinched(e.value),
            FILE_DIALOG => match e.code {
                0 => Event::FileDialog { id: e.value as i64, result: Ok(if s?.is_empty() { Vec::new() } else { s?.split('\0').map(str::to_owned).collect() }) },
                1 => Event::FileDialog { id: e.value as i64, result: Err(s?.to_owned()) },
                _ => return None,
            },
            DIALOG_OPENED => Event::DialogOpened(e.code as i64),
            RESIZED => Event::Resized((e.x as i64, e.y as i64)),
            FOCUS_LOST => Event::FocusLost,
            FOCUS_GAINED => Event::FocusGained,
            CLOSED => Event::Closed,
            PIXEL_SIZE_CHANGED => Event::PixelSizeChanged((e.x as i64, e.y as i64)),
            ENVIRONMENT_CHANGED => Event::EnvironmentChanged,
            VISIBILITY_CHANGED => Event::VisibilityChanged(e.value != 0.0),
            TRACKPAD_SCROLLED => Event::TrackpadScrolled {
                delta: (e.x, e.y), time: e.value,
                phase: match e.code { 0 => ScrollPhase::Touched, 1 => ScrollPhase::Moved, 2 => ScrollPhase::Lifted, 3 => ScrollPhase::Momentum, _ => return None },
            },
            OPEN_URL => {
                if e.code != 0 { return None; }
                Event::OpenUrl(s?.to_owned())
            }
            MENU_ACTION => {
                if e.code != 0 || !e.value.is_finite() { return None; }
                Event::MenuAction(e.value as i64)
            }
            NOTIFICATION_PERMISSION => {
                if e.code != 0 || !matches!(e.value, 0.0 | 1.0) { return None; }
                Event::NotificationPermission(e.value != 0.0)
            }
            REMOTE_NOTIFICATION_TOKEN => {
                if e.code != 0 { return None; }
                Event::RemoteNotificationToken(decode_hex_token(s?)?)
            }
            REMOTE_NOTIFICATION_ERROR => {
                if e.code != 0 { return None; }
                Event::RemoteNotificationError(s?.to_owned())
            }
            CLIPBOARD_MEDIA if e.code != 0 && s.is_none_or(str::is_empty) => Event::ClipboardMedia(e.code),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_codes_round_trip_and_never_collide() {
        let mut keys = vec![Key::KeyChar('a'), Key::KeyChar('\u{100}'), Key::KeyChar('\u{10ffff}'), Key::Unknown(7), Key::Unknown(0x7fff_ffff)];
        keys.extend(SPECIAL_KEYS);
        let mut codes = std::collections::HashSet::new();
        for k in keys {
            let code = k.code();
            assert_eq!(Key::from_code(code), Some(k), "{k:?} -> {code:#x}");
            assert!(codes.insert(code), "{k:?} collides");
        }
        assert_eq!(Key::from_code(0), None);
        assert_eq!(Key::from_code(0xd800), None);
        assert_eq!(Key::from_code(KEY_SPECIAL + SPECIAL_KEYS.len() as u32), None);
        assert_ne!(Key::KeyChar('\u{100}').code(), Key::ArrowUp.code());
    }

    #[test]
    fn events_round_trip() {
        let events = [
            Event::KeyPressed(Key::Enter), Event::KeyReleased(Key::KeyChar('x')), Event::PointerMoved((1.5, 2.5)),
            Event::PointerPressed(MouseButton::RightButton, (3.0, 4.0)), Event::PointerReleased(MouseButton::MouseX2, (5.0, 6.0)),
            Event::PointerCancelled(MouseButton::LeftButton), Event::Scrolled((0.0, -1.0)), Event::TextInput("hé".into()), Event::Paste("p".into()),
            Event::TextEditing { text: "ime".into(), start: 1, length: 2 }, Event::FileDragMoved((1.0, 2.0)),
            Event::FilesDropped {position:(-1.25,123.5),paths:Ok(vec!["/Music/名前.flac".into(),"/Björk.m4a".into()])},
            Event::files_dropped((2.5, 1.0), vec![b"/a\xff".to_vec(), b"/b\n%ff".to_vec()]),
            Event::FilesDropped {position:(0.0,0.0),paths:Ok(Vec::new())},
            Event::FilesDropped {position:(0.0,0.0),paths:Err("limit exceeded".into())},
            Event::FileDragEnded, Event::Pinched(1.25), Event::FileDialog { id: 7, result: Ok(vec!["/a".into(), "/b".into()]) },
            Event::FileDialog { id: 8, result: Err("no".into()) }, Event::DialogOpened(9), Event::Resized((10, 20)), Event::FocusLost,
            Event::FileDialog { id: 10, result: Ok(Vec::new()) },
            Event::Touch(crate::Touch {device:u64::MAX,finger:0xfedcba9876543210,point:(-1.0,900.0),time:4.0,pressure:1.0,phase:crate::TouchPhase::Cancelled}),
            Event::EnvironmentChanged, Event::FocusGained, Event::Closed, Event::PixelSizeChanged((30, 40)), Event::VisibilityChanged(true),
            Event::TrackpadScrolled { delta: (1.0, 2.0), phase: ScrollPhase::Momentum, time: 3.0 },
            Event::OpenUrl("agentpack://sessions/mac/1".into()),
            Event::MenuAction(42),
            Event::MenuAction(-7),
            Event::NotificationPermission(true),
            Event::NotificationPermission(false),
            Event::RemoteNotificationToken(vec![0x00, 0xde, 0xad, 0xbe, 0xef]),
            Event::RemoteNotificationError("remote notifications denied".into()),
            Event::ClipboardMedia(33),
        ];
        for event in events {
            let mut scratch = String::new();
            assert_eq!(Event::from_raw(&event.raw(&mut scratch)), Some(event.clone()), "{event:?}");
        }
    }
}
