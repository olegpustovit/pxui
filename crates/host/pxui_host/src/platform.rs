use crate::Window;
use pxui::Error;

/// One UI/window pair's platform output and pending clipboard input: one per surface.
#[derive(Default)]
pub struct Platform {
    applied: Option<(usize, u64)>,
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    menu_hash: Option<u64>,
    pending: Vec<input::Event>,
    environment: pxui::Environment,
    keyboard: pxui::Keyboard,
    #[cfg(target_os = "ios")]
    ios_clock: Option<f64>,
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn fnv_bytes(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x1000_0000_01b3);
    }
    hash ^ 0xff
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn hash_menu_items(mut hash: u64, items: &[pxui::MenuItem<'_>], flat_index: &mut i64) -> u64 {
    hash = fnv_bytes(hash, &(items.len() as u64).to_le_bytes());
    for item in items {
        let id = item.id.unwrap_or(*flat_index);
        *flat_index += 1;
        hash = fnv_bytes(hash, item.text.as_bytes());
        hash = fnv_bytes(hash, item.shortcut.as_bytes());
        hash = fnv_bytes(hash, &id.to_le_bytes());
        let checked = item.checked == Some(true) || item.selected;
        let flags = u8::from(item.enabled) | (u8::from(checked) << 1) | (u8::from(item.text.is_empty()) << 2);
        hash = fnv_bytes(hash, &[flags]);
        hash = hash_menu_items(hash, item.submenu, flat_index);
    }
    hash
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn hash_menu_bar(menus: &[pxui::MenuBarMenu<'_>]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut flat_index = 0i64;
    hash = fnv_bytes(hash, &(menus.len() as u64).to_le_bytes());
    for menu in menus {
        hash = fnv_bytes(hash, menu.title().as_bytes());
        hash = hash_menu_items(hash, menu.items(), &mut flat_index);
    }
    hash
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn convert_menu_items(items: &[pxui::MenuItem<'_>], flat_index: &mut i64) -> Vec<pxui_sdl::NativeMenuItem> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let id = item.id.unwrap_or(*flat_index);
        *flat_index += 1;
        let submenu = convert_menu_items(item.submenu, flat_index);
        out.push(pxui_sdl::NativeMenuItem {
            title: item.text.to_owned(),
            shortcut: item.shortcut.to_owned(),
            id,
            enabled: item.enabled,
            checked: item.checked == Some(true) || item.selected,
            separator: item.text.is_empty(),
            submenu,
        });
    }
    out
}

#[cfg(target_os = "linux")]
fn valid_url_scheme(url: &str) -> bool {
    if url.is_empty() || url.as_bytes().contains(&0) {
        return false;
    }
    let Some(colon) = url.find(':') else {
        return false;
    };
    let scheme = &url.as_bytes()[..colon];
    let Some((&first, rest)) = scheme.split_first() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && rest.iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

impl Platform {
    pub fn pump(
        &mut self,
        window: &mut Window,
        events: &mut Vec<input::Event>,
    ) -> Result<bool, Error> {
        events.append(&mut self.pending);
        let open = window.pump(events);
        #[cfg(target_os = "ios")]
        if open {
            let raw = pxui_sdl::ios::environment(window).map_err(|_| Error::Host("could not read native environment"))?;
            let offset = *self
                .ios_clock
                .get_or_insert_with(|| window.time() - raw.timestamp);
            let started = if raw.keyboard_started == 0.0 { 0.0 } else { raw.keyboard_started + offset };
            let mut value = pxui::Environment::new(raw.safe_area).keyboard_animation(
                raw.keyboard_frame, raw.keyboard_from, started, raw.keyboard_duration, raw.keyboard_curve, raw.keyboard_visible != 0,
            );
            value.keyboard_visible = raw.keyboard_visible;
            let mut keyboard = pxui::Keyboard::default();
            (keyboard.frame, keyboard.flags) = (raw.keyboard_current, raw.keyboard_flags);
            if keyboard.flags & pxui::Keyboard::ANIMATING != 0 && raw.keyboard_duration > 0.0 {
                let points = match raw.keyboard_curve {
                    1 => [0.42, 0.0, 1.0, 1.0],
                    2 => [0.0, 0.0, 0.58, 1.0],
                    3 => [0.0, 0.0, 1.0, 1.0],
                    _ => [0.42, 0.0, 0.58, 1.0],
                };
                let curve = pxui::ui::Curve::Bezier { duration: raw.keyboard_duration as f32, points };
                let t = curve.at((raw.timestamp - raw.keyboard_started) as f32);
                let bottom = window.extent().logical.1 as f32 - raw.safe_area[2];
                let mut start = raw.keyboard_from;
                let mut end = raw.keyboard_frame;
                start[1] = start[1].min(bottom);
                end[1] = end[1].min(bottom);
                keyboard.frame = std::array::from_fn(|i| start[i] + (end[i] - start[i]) * t);
            }
            if value != self.environment || keyboard != self.keyboard {
                self.keyboard = keyboard;
                self.environment = value;
                events.push(input::Event::EnvironmentChanged);
            }
        }
        Ok(open)
    }

    pub fn environment(&self) -> pxui::Environment { self.environment }
    pub fn keyboard(&self) -> pxui::Keyboard { self.keyboard }

    /// Installs or updates the native menu bar from the same MenuBarMenu description.
    ///
    /// Unchanged descriptions return immediately without allocating or calling AppKit.
    /// Activating an item delivers input::Event::MenuAction with its explicit MenuItem::id
    /// (or its flat 0-based index when omitted). No-op on iOS and Linux Wayland.
    pub fn set_menu_bar(&mut self, menus: &[pxui::MenuBarMenu<'_>]) -> Result<(), Error> {
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            let hash = hash_menu_bar(menus);
            if self.menu_hash == Some(hash) {
                return Ok(());
            }
            let mut flat_index = 0i64;
            let native: Vec<pxui_sdl::NativeMenu> = menus
                .iter()
                .map(|menu| pxui_sdl::NativeMenu {
                    title: menu.title().to_owned(),
                    items: convert_menu_items(menu.items(), &mut flat_index),
                })
                .collect();
            pxui_sdl::set_menu_bar(&native).map_err(|_| Error::Host("could not set native menu bar"))?;
            self.menu_hash = Some(hash);
            Ok(())
        }
        #[cfg(target_os = "linux")]
        {
            let _ = menus;
            Ok(())
        }
    }

    /// Opens url through the operating system default handler (NSWorkspace on macOS,
    /// UIApplication on iOS, xdg-open on Linux).
    pub fn open_url(&self, url: &str) -> Result<(), Error> {
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            pxui_sdl::open_url(url).map_err(|_| Error::Host("could not open URL"))
        }
        #[cfg(target_os = "linux")]
        {
            if !valid_url_scheme(url) {
                return Err(Error::Host("could not open URL"));
            }
            std::process::Command::new("xdg-open")
                .arg(url)
                .spawn()
                .map(|_| ())
                .map_err(|_| Error::Host("could not open URL"))
        }
    }

    /// Posts a local notification through the platform notification center.
    ///
    /// When tapped, a non-empty url is delivered as input::Event::OpenUrl.
    pub fn post_notification(
        &self,
        id: &str,
        title: &str,
        body: &str,
        url: Option<&str>,
    ) -> Result<(), Error> {
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            pxui_sdl::post_notification(id, title, body, url)
                .map_err(|_| Error::Host("could not post notification"))
        }
        #[cfg(target_os = "linux")]
        {
            let _ = (id, body, url);
            if title.is_empty() {
                return Err(Error::Host("could not post notification"));
            }
            // shortcut: Linux local notification delivery is a no-op until xdg-desktop-portal Notifications is wired.
            Ok(())
        }
    }

    /// Requests user authorization for notifications; delivers input::Event::NotificationPermission.
    pub fn request_notification_permission(&self) -> Result<(), Error> {
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            pxui_sdl::request_notification_permission()
                .map_err(|_| Error::Host("could not request notification permission"))
        }
        #[cfg(target_os = "linux")]
        {
            Ok(())
        }
    }

    /// Registers for iOS remote push notifications; delivers input::Event::RemoteNotificationToken
    /// or input::Event::RemoteNotificationError.
    pub fn register_remote_notifications(&self) -> Result<(), Error> {
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            pxui_sdl::register_remote_notifications()
                .map_err(|_| Error::Host("could not register for remote notifications"))
        }
        #[cfg(target_os = "linux")]
        {
            Err(Error::Host("could not register for remote notifications"))
        }
    }

    /// Applies the UI text input, cursor, background and clipboard output to its window.
    ///
    /// Call after every frame, including frames with unchanged draw output. Native
    /// failures return Error::Host with the operation that failed.
    pub fn apply(&mut self, window: &mut Window, ui: &pxui::Ui) -> Result<(), Error> {
        let out = ui.output().platform;
        let ime = (out.has_ime != 0).then(|| {
            ((out.ime_rect[0], out.ime_rect[1], out.ime_rect[2], out.ime_rect[3]), out.ime_caret)
        });
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            let options = if ime.is_some() { ui.text_traits() } else { pxui::TextTraits::default() };
            window.set_text_input_with_options(ime, pxui_sdl::TextInputOptions {
                autocorrect: options.autocorrects() as u32,
                capitalization: options.capitalizes() as u32,
                action: options.return_key() as u32,
                secure: ime.is_some() && ui.secure_text_input(),
            }).map_err(|_| Error::Host("could not set native text input"))?;
        }
        #[cfg(target_os = "linux")] {
            window.set_text_input_with_privacy(ime, ime.is_some() && ui.secure_text_input()).map_err(|_| Error::Host("could not set native text input"))?;
            // shortcut: pxui has no host-facing surrounding-text API yet; clear stale IME context when unfocused.
            window.set_surrounding_text(None).map_err(|_| Error::Host("could not clear surrounding text"))?;
        }

        let frame = (ui.instance_id(), ui.frame_index());
        if self.applied == Some(frame) { return Ok(()); }

        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            use pxui_sdl::CursorShape;
            let cursor = if out.has_cursor == 0 { CursorShape::Default } else {
                match out.cursor {
                    1 => CursorShape::HorizontalResize,
                    2 => CursorShape::VerticalResize,
                    3 => CursorShape::Text,
                    _ => CursorShape::Default,
                }
            };
            window.set_cursor(cursor).map_err(|_| Error::Host("could not set window cursor"))?;
        }
        #[cfg(target_os = "linux")]
        {
            use pxui_wayland::CursorShape;
            let cursor = if out.has_cursor == 0 { CursorShape::Default } else {
                match out.cursor {
                    1 => CursorShape::HorizontalResize,
                    2 => CursorShape::VerticalResize,
                    3 => CursorShape::Text,
                    _ => CursorShape::Default,
                }
            };
            window.set_cursor(cursor).map_err(|_| Error::Host("could not set window cursor"))?;
        }

        #[cfg(not(target_os = "linux"))]
        if out.has_background != 0 {
            let color = out.background;
            window.set_background((
                f64::from(color.r) / 255.0,
                f64::from(color.g) / 255.0,
                f64::from(color.b) / 255.0,
            )).map_err(|_| Error::Host("could not set window background"))?;
        }

        #[cfg(any(target_os = "macos", target_os = "ios"))]
        if out.has_clipboard != 0 && let Some(text) = ui.clipboard_request() {
            pxui_sdl::clipboard_set_text(text).map_err(|_| Error::Host("could not write the clipboard"))?;
        }
        #[cfg(target_os = "linux")]
        if out.has_clipboard != 0 && let Some(text) = ui.clipboard_request() {
            window.clipboard_set_text(text).map_err(|_| Error::Host("could not write the clipboard"))?;
        }

        #[cfg(any(target_os = "macos", target_os = "ios"))]
        if out.paste != 0 {
            self.pending.push(input::Event::Paste(pxui_sdl::clipboard_get_text().map_err(|_| Error::Host("could not read the clipboard"))?));
            pxui_sdl::wake();
        }
        #[cfg(target_os = "linux")]
        if out.paste != 0 {
            let _ = window.request_paste();
        }

        self.applied = Some(frame);
        Ok(())
    }
}
