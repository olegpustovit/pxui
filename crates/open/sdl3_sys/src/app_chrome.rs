//! Native app chrome: menu bar, open URL and local notifications.
use std::ffi::{CString, c_char};
use crate::{Error, ErrorKind, clear_error, input, invalid, sdl_error};

/// One item in a native menu bar menu or submenu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeMenuItem {
    /// Display text; empty text is a separator.
    pub title: String,
    /// Shortcut string (for example `"Cmd+Q"` or `"⌘⇧J"`); empty for none.
    pub shortcut: String,
    /// Explicit action identifier delivered via `Event::MenuAction`.
    pub id: i64,
    /// Whether the item can be activated.
    pub enabled: bool,
    /// Whether the item displays a checkmark state.
    pub checked: bool,
    /// Whether this entry is a visual separator.
    pub separator: bool,
    /// Nested submenu items (empty for a leaf action).
    pub submenu: Vec<NativeMenuItem>,
}

/// One top-level menu in a native menu bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeMenu {
    /// Top-level menu title.
    pub title: String,
    /// Ordered items in the menu.
    pub items: Vec<NativeMenuItem>,
}

#[repr(C)]
struct RawMenuItem {
    title: *const c_char,
    shortcut: *const c_char,
    id: i64,
    enabled: u8,
    checked: u8,
    separator: u8,
    submenu_start: u32,
    submenu_len: u32,
}

#[repr(C)]
struct RawMenuBarMenu {
    title: *const c_char,
    item_start: u32,
    item_len: u32,
}

unsafe extern "C" {
    fn pxui_sdl3_open_url(url: *const c_char) -> bool;
    fn pxui_sdl3_post_notification(
        id: *const c_char,
        title: *const c_char,
        body: *const c_char,
        url: *const c_char,
    ) -> bool;
    fn pxui_sdl3_request_notification_permission() -> bool;
    fn pxui_sdl3_register_remote_notifications() -> bool;
    fn pxui_sdl3_set_menu_bar(
        menus: *const RawMenuBarMenu,
        menu_count: usize,
        items: *const RawMenuItem,
        item_count: usize,
    ) -> bool;
}

const MAX_MENUS: usize = 32;
const MAX_ITEMS: usize = 1024;
const MAX_DEPTH: usize = 4;
const MAX_TEXT_LEN: usize = 65536;

fn flatten_items(
    items: &[NativeMenuItem],
    depth: usize,
    strings: &mut Vec<CString>,
    flat: &mut Vec<(usize, usize, i64, u8, u8, u8, u32, u32)>,
) -> Result<(u32, u32), Error> {
    if depth > MAX_DEPTH {
        return Err(invalid("menu bar nesting exceeds maximum depth"));
    }
    let start = flat.len();
    let count = items.len();
    if start.saturating_add(count) > MAX_ITEMS {
        return Err(invalid("menu bar exceeds maximum item count"));
    }
    for item in items {
        let title_idx = strings.len();
        strings.push(input(&item.title, "menu item title")?);
        let shortcut_idx = strings.len();
        strings.push(input(&item.shortcut, "menu item shortcut")?);
        flat.push((
            title_idx,
            shortcut_idx,
            item.id,
            u8::from(item.enabled),
            u8::from(item.checked),
            u8::from(item.separator || item.title.is_empty()),
            0,
            0,
        ));
    }
    for (offset, item) in items.iter().enumerate() {
        if !item.submenu.is_empty() {
            let (sub_start, sub_len) = flatten_items(&item.submenu, depth + 1, strings, flat)?;
            let slot = &mut flat[start + offset];
            slot.6 = sub_start;
            slot.7 = sub_len;
        }
    }
    Ok((start as u32, count as u32))
}

/// Replaces the native application menu bar (macOS NSMenu; no-op on other platforms).
pub fn set_menu_bar(menus: &[NativeMenu]) -> Result<(), Error> {
    if menus.len() > MAX_MENUS {
        return Err(invalid("menu bar exceeds maximum menu count"));
    }
    let mut strings: Vec<CString> = Vec::new();
    let mut flat_items = Vec::new();
    let mut menu_indices: Vec<(usize, u32, u32)> = Vec::with_capacity(menus.len());
    for menu in menus {
        let title_idx = strings.len();
        strings.push(input(&menu.title, "menu title")?);
        let (start, len) = flatten_items(&menu.items, 0, &mut strings, &mut flat_items)?;
        menu_indices.push((title_idx, start, len));
    }
    let raw_menus: Vec<RawMenuBarMenu> = menu_indices
        .iter()
        .map(|&(title_idx, item_start, item_len)| RawMenuBarMenu {
            title: strings[title_idx].as_ptr(),
            item_start,
            item_len,
        })
        .collect();
    let raw_items: Vec<RawMenuItem> = flat_items
        .iter()
        .map(|&(t, s, id, enabled, checked, sep, sub_start, sub_len)| RawMenuItem {
            title: strings[t].as_ptr(),
            shortcut: strings[s].as_ptr(),
            id,
            enabled,
            checked,
            separator: sep,
            submenu_start: sub_start,
            submenu_len: sub_len,
        })
        .collect();
    clear_error();
    // SAFETY: all CString pointers in strings outlive this synchronous FFI call.
    if unsafe {
        pxui_sdl3_set_menu_bar(
            raw_menus.as_ptr(),
            raw_menus.len(),
            raw_items.as_ptr(),
            raw_items.len(),
        )
    } {
        Ok(())
    } else {
        Err(sdl_error(ErrorKind::Sdl, "could not set native menu bar"))
    }
}

/// Opens a URL through the operating system's default handler.
pub fn open_url(url: &str) -> Result<(), Error> {
    if url.is_empty() || url.len() > MAX_TEXT_LEN {
        return Err(invalid("URL must be non-empty and at most 64 KiB"));
    }
    let Some((scheme, _)) = url.split_once(':') else {
        return Err(invalid("URL must contain a scheme"));
    };
    if scheme.is_empty()
        || !scheme.bytes().enumerate().all(|(i, b)| {
            if i == 0 {
                b.is_ascii_alphabetic()
            } else {
                b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')
            }
        })
    {
        return Err(invalid("URL scheme is invalid"));
    }
    let c_url = input(url, "URL")?;
    clear_error();
    // SAFETY: c_url stays alive for the duration of the native call.
    if unsafe { pxui_sdl3_open_url(c_url.as_ptr()) } {
        Ok(())
    } else {
        Err(sdl_error(ErrorKind::Sdl, "could not open URL"))
    }
}

/// Posts a local notification through the platform notification center.
pub fn post_notification(id: &str, title: &str, body: &str, url: Option<&str>) -> Result<(), Error> {
    if title.is_empty() || title.len() > MAX_TEXT_LEN {
        return Err(invalid("notification title must be non-empty and at most 64 KiB"));
    }
    if id.len() > MAX_TEXT_LEN || body.len() > MAX_TEXT_LEN || url.is_some_and(|u| u.len() > MAX_TEXT_LEN) {
        return Err(invalid("notification field exceeds 64 KiB"));
    }
    let c_id = input(id, "notification id")?;
    let c_title = input(title, "notification title")?;
    let c_body = input(body, "notification body")?;
    let c_url = match url {
        Some(u) => Some(input(u, "notification url")?),
        None => None,
    };
    clear_error();
    // SAFETY: all CStrings stay alive across the native call.
    if unsafe {
        pxui_sdl3_post_notification(
            c_id.as_ptr(),
            c_title.as_ptr(),
            c_body.as_ptr(),
            c_url.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()),
        )
    } {
        Ok(())
    } else {
        Err(sdl_error(ErrorKind::Sdl, "could not post notification"))
    }
}

/// Requests user authorization for notifications; delivers `Event::NotificationPermission`.
pub fn request_notification_permission() -> Result<(), Error> {
    clear_error();
    // SAFETY: calls into the platform notification center on the main thread.
    if unsafe { pxui_sdl3_request_notification_permission() } {
        Ok(())
    } else {
        Err(sdl_error(ErrorKind::Sdl, "could not request notification permission"))
    }
}

/// Registers for remote push notifications on iOS; delivers `Event::RemoteNotificationToken` or `Event::RemoteNotificationError`.
pub fn register_remote_notifications() -> Result<(), Error> {
    clear_error();
    // SAFETY: calls UIApplication registerForRemoteNotifications on the main thread.
    if unsafe { pxui_sdl3_register_remote_notifications() } {
        Ok(())
    } else {
        Err(sdl_error(ErrorKind::Unsupported, "could not register for remote notifications"))
    }
}
