use input::{Key, MouseButton};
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
    const ROWS: [(u32, &str); 4] = [
        (2, "1234567890"),
        (16, "qwertyuiop"),
        (30, "asdfghjkl"),
        (44, "zxcvbnm"),
    ];
    for (first, row) in ROWS {
        if let Some(c) = evdev
            .checked_sub(first)
            .and_then(|i| row.as_bytes().get(i as usize))
        {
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
