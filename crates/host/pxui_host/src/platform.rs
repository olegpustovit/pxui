use crate::{ClipboardMedia, Window};
#[cfg(any(target_os = "macos", target_os = "linux"))]
use crate::TextKind;
use pxui::Error;

/// Native input and platform output for one UI/window pair.
#[derive(Default)]
pub struct Platform {
    applied: Option<(usize, u64)>,
    #[cfg(target_os = "linux")]
    cursor: Option<crate::CursorShape>,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    text_area: Option<(((i64, i64, i64, i64), i64), TextKind)>,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    end_composition: bool,
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    menu_hash: Option<u64>,
    pending: Vec<input::Event>,
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pending_clipboard: Option<ClipboardMedia>,
    clipboard: Option<(u32, ClipboardMedia)>,
    clipboard_id: u32,
    environment: pxui::Environment,
    keyboard: pxui::Keyboard,
    appearance: u32,
    reduced_motion: bool,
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

/// The rectangle the system edit menu is shown around: the selection, or the caret, of the frame's text input area.
#[cfg(any(target_os = "ios", test))]
fn edit_menu_rect(out: &pxui::PlatformOut) -> [f32; 4] {
    let [x, y, w, h] = out.ime_rect;
    let (caret, anchor) = (out.ime_caret.clamp(0, w), i64::from(u16::from_le_bytes([out.reserved[3], out.reserved[4]])).min(w));
    [(x + caret.min(anchor)) as f32, y as f32, (caret - anchor).unsigned_abs().max(1) as f32, h as f32]
}

/// An edit menu command as the keys a hardware keyboard sends for it, so that the focused editor has one way to edit.
#[cfg(any(target_os = "ios", test))]
fn push_edit_keys(events: &mut Vec<input::Event>, chords: &[(&[input::Key], input::Key)]) {
    use input::Event::{KeyPressed, KeyReleased};
    for (modifiers, key) in chords {
        events.extend(modifiers.iter().map(|key| KeyPressed(*key)));
        events.extend([KeyPressed(*key), KeyReleased(*key)]);
        events.extend(modifiers.iter().map(|key| KeyReleased(*key)));
    }
}
#[cfg(any(target_os = "ios", test))]
mod chord {
    use input::Key::{self, *};
    pub(super) type Chords = &'static [(&'static [Key], Key)];
    pub(super) const CUT: Chords = &[(&[Meta], KeyChar('x'))];
    pub(super) const COPY: Chords = &[(&[Meta], KeyChar('c'))];
    pub(super) const SELECT_ALL: Chords = &[(&[Meta], KeyChar('a'))];
    /// To the end of the word at the caret, then back over it.
    pub(super) const SELECT: Chords = &[(&[Alt], ArrowRight), (&[Alt, Shift], ArrowLeft)];
}

pub(crate) fn appearance(system: u32) -> pxui::Appearance {
    match system {
        1 => pxui::Appearance::Light,
        2 => pxui::Appearance::Dark,
        _ => pxui::Appearance::Unknown,
    }
}

#[cfg(test)]
pub(crate) fn clipboard_media_is_taken_only_by_its_token() {
    let mut platform = Platform::default();
    let bytes = vec![0x89, b'P', 0];
    platform.clipboard = Some((4, ClipboardMedia::Image { mime: "image/png", bytes }));
    assert!(platform.take_clipboard_media(3).is_none());
    let media = platform.take_clipboard_media(4);
    assert!(matches!(media, Some(ClipboardMedia::Image { mime: "image/png", bytes }) if bytes == [0x89, b'P', 0]));
    assert!(platform.take_clipboard_media(4).is_none());
}

#[cfg(test)]
pub(crate) fn edit_menu_commands_reach_the_focused_field_as_keys() {
    let mut ui = pxui::Ui::new(&pxui::UiDesc::new(pxui::Platform::Apple)).unwrap();
    let (mut wire, mut events, mut value) = (crate::Events::default(), Vec::new(), String::from("hello world"));
    let mut send = |chords: chord::Chords| {
        events.clear();
        push_edit_keys(&mut events, chords);
        ui.frame(&pxui::FrameIn::new(200., 100.).events(wire.encode(&events)), &mut |ui| {
            let changed = ui.text_field("name", &value, &pxui::TextField::DEFAULT.grab(false)).changed.map(str::to_owned);
            if let Some(text) = changed { value = text; }
        }).unwrap();
        (value.clone(), ui.clipboard_request().map(str::to_owned))
    };
    send(&[]);
    send(chord::SELECT);
    assert_eq!(send(chord::COPY), ("hello world".into(), Some("world".into())), "Select takes the word at the caret");
    assert_eq!(send(chord::CUT), ("hello ".into(), Some("world".into())));
    send(chord::SELECT_ALL);
    assert_eq!(send(chord::COPY).1.as_deref(), Some("hello "));

    // the selection runs from the caret at 40 back to 12 (300 is past the area's end)
    let mut out = pxui::PlatformOut { ime_rect: [10, 20, 100, 18], ime_caret: 40, ..Default::default() };
    out.reserved[3] = 12;
    assert_eq!(edit_menu_rect(&out), [22., 20., 28., 18.]);
    [out.reserved[3], out.reserved[4]] = 300u16.to_le_bytes();
    assert_eq!(edit_menu_rect(&out), [50., 20., 60., 18.]);
}

#[cfg(test)]
pub(crate) fn preferences_wake_frames_without_warm_allocations() {
    let mut platform = Platform::default();
    let mut events = Vec::with_capacity(input::EVENT_RESERVE);
    let mut wire = crate::Events::default();
    let mut ui = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let frame = pxui::FrameIn::new(100., 100.);
    ui.frame(&platform.frame_input(frame), &mut |_| {}).unwrap();
    assert_eq!(ui.system_appearance(), pxui::Appearance::Unknown);
    assert!(!ui.wants_frame(&[], 1.));

    for (appearance, motion, expected) in [(2, true, pxui::Appearance::Dark), (1, false, pxui::Appearance::Light)] {
        platform.update_preferences(appearance, motion, &mut events);
        assert_eq!(platform.reduced_motion(), motion);
        assert_eq!(events, [input::Event::EnvironmentChanged]);
        assert!(ui.wants_frame(wire.encode(&events), 1.));
        let input = platform.frame_input(frame.events(wire.encode(&events)));
        assert_eq!(input.wire.reduced_motion, u32::from(motion));
        ui.frame(&input, &mut |ui| assert_eq!(ui.system_appearance(), expected)).unwrap();
        events.clear();
    }

    mem_sys::local_reset();
    for _ in 0..100 {
        platform.update_preferences(1, false, &mut events);
        assert!(!platform.reduced_motion());
        let input = platform.frame_input(frame.events(wire.encode(&events)));
        assert_eq!(input.wire.appearance, pxui::Appearance::Light as u32);
        assert!(events.is_empty());
    }
    assert_eq!(mem_sys::local_alloc_count(), 0);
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

#[cfg(all(test, target_os = "linux"))]
pub(crate) fn linux_url_scheme_validation() {
    for url in [
        "https://example.test/",
        "mailto:a@example.test",
        "a+b.c-1:foo",
    ] {
        assert!(valid_url_scheme(url));
    }
    for url in ["", "-option:arg", "bad path", "123bad:x", "https://a\0b"] {
        assert!(!valid_url_scheme(url));
    }
}

impl Platform {
    /// Starts monitoring the window's native preferences. Use this to choose a theme before its first pump.
    /// Allocates: to start the monitor.
    /// Panics: never.
    ///
    /// ```
    /// fn platform(window: &mut pxui_host::Window) -> pxui_host::Platform {
    ///     pxui_host::Platform::new(window)
    /// }
    /// let _ = platform;
    /// ```
    pub fn new(window: &mut Window) -> Self {
        let (appearance, reduced_motion) = window.system_preferences();
        Self { appearance, reduced_motion, ..Self::default() }
    }

    /// Pumps native events and caches system preferences. Preference changes append an
    /// `EnvironmentChanged` event so a waiting host can render the updated frame input.
    pub fn pump(
        &mut self,
        window: &mut Window,
        events: &mut Vec<input::Event>,
    ) -> Result<bool, Error> {
        self.pump_window(window, events, &mut |window, events| window.pump(events))
    }

    /// As `pump`, also handing each seat event to `seat` as the device sent it, with the length `events` had once it
    /// was translated. A compositor forwards these to its clients.
    /// Allocates: only when `events` grows.
    /// Panics: never.
    ///
    /// ```
    /// fn forward(platform: &mut pxui_host::Platform, window: &mut pxui_host::Window, events: &mut Vec<input::Event>) {
    ///     let _ = platform.pump_with(window, events, &mut |_translated, _seat| {});
    /// }
    /// let _ = forward;
    /// ```
    #[cfg(target_os = "linux")]
    pub fn pump_with(&mut self, window: &mut Window, events: &mut Vec<input::Event>, seat: &mut dyn FnMut(usize, input::seat::Input)) -> Result<bool, Error> {
        self.pump_window(window, events, &mut |window, events| window.pump_with(events, seat))
    }

    fn pump_window(&mut self, window: &mut Window, events: &mut Vec<input::Event>, pump: &mut dyn FnMut(&mut Window, &mut Vec<input::Event>) -> bool) -> Result<bool, Error> {
        self.clipboard = None;
        events.append(&mut self.pending);
        let open = pump(window, events);
        if open {
            let (appearance, reduced_motion) = window.system_preferences();
            self.update_preferences(appearance, reduced_motion, events);
        }
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        let media = self.pending_clipboard.take();
        #[cfg(target_os = "linux")]
        let media = window.take_media_paste();
        if open && let Some(media) = media {
            self.clipboard_id = self.clipboard_id.wrapping_add(1).max(1);
            self.clipboard = Some((self.clipboard_id, media));
            events.push(input::Event::ClipboardMedia(self.clipboard_id));
        }
        #[cfg(target_os = "ios")]
        if open {
            use pxui_sdl::ios::EditCommand;
            match pxui_sdl::ios::take_edit_command(window).map_err(|_| Error::Host("could not read the edit menu"))? {
                None => {}
                Some(EditCommand::Paste(text)) => events.push(input::Event::Paste(text)),
                Some(EditCommand::Cut) => push_edit_keys(events, chord::CUT),
                Some(EditCommand::Copy) => push_edit_keys(events, chord::COPY),
                Some(EditCommand::Select) => push_edit_keys(events, chord::SELECT),
                Some(EditCommand::SelectAll) => push_edit_keys(events, chord::SELECT_ALL),
            }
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

    fn update_preferences(&mut self, appearance: u32, reduced_motion: bool, events: &mut Vec<input::Event>) {
        if (appearance, reduced_motion) != (self.appearance, self.reduced_motion) {
            (self.appearance, self.reduced_motion) = (appearance, reduced_motion);
            events.push(input::Event::EnvironmentChanged);
        }
    }

    /// Appearance cached at construction or by the last pump. Linux can report Unknown until the portal replies.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// assert_eq!(pxui_host::Platform::default().appearance(), pxui::Appearance::Unknown);
    /// ```
    pub fn appearance(&self) -> pxui::Appearance {
        appearance(self.appearance)
    }

    /// Returns the reduced-motion preference cached at construction or by the last pump.
    /// False until the system reports a preference or when the setting is unavailable.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// assert!(!pxui_host::Platform::default().reduced_motion());
    /// ```
    pub fn reduced_motion(&self) -> bool {
        self.reduced_motion
    }

    /// Supplies the current appearance, reduced motion, safe area and keyboard to a frame.
    /// Call after `pump`, before building the UI.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// let platform = pxui_host::Platform::default();
    /// let frame = platform.frame_input(pxui::FrameIn::new(640.0, 480.0));
    /// assert_eq!(frame.wire.appearance, pxui::Appearance::Unknown as u32);
    /// ```
    pub fn frame_input<'a>(&self, frame: pxui::FrameIn<'a>) -> pxui::FrameIn<'a> {
        frame.appearance(self.appearance()).reduced_motion(self.reduced_motion())
            .environment(self.environment).keyboard(self.keyboard)
    }

    /// Moves the image or file capabilities announced by `input::Event::ClipboardMedia(id)`.
    /// A matching result can be taken once, before the next pump. Send it to the worker before
    /// decoding an image or opening a file.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// let mut platform = pxui_host::Platform::default();
    /// assert!(platform.take_clipboard_media(1).is_none());
    /// ```
    pub fn take_clipboard_media(&mut self, id: u32) -> Option<ClipboardMedia> {
        if self.clipboard.as_ref().is_some_and(|(available, _)| *available == id) {
            return self.clipboard.take().map(|(_, media)| media);
        }
        None
    }

    /// Takes the native capability for a successful file picker event before the next pump.
    /// On Linux the portal paths are the grants; Apple transfers the original URL objects.
    /// Allocates: for the paths reported by the Linux portal.
    /// Panics: never.
    ///
    /// ```
    /// fn take(platform: &mut pxui_host::Platform, window: &mut pxui_host::Window, id: i64, paths: &[String]) {
    ///     let _ = platform.take_dialog_files(window, id, paths);
    /// }
    /// let _ = take;
    /// ```
    pub fn take_dialog_files(&mut self, window: &mut Window, id: i64, paths: &[String]) -> Result<Vec<crate::FileSelection>, Error> {
        if paths.is_empty() { return Ok(Vec::new()); }
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        { window.take_dialog_selection(id).map_err(|_| Error::Host("could not take file picker selections")) }
        #[cfg(target_os = "linux")]
        {
            let _ = (window, id);
            Ok(paths.iter().map(|path| crate::FileSelection::from(path.as_str())).collect())
        }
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
    /// UIApplication on iOS, xdg-open on Linux). On Linux success means the launcher
    /// started. Its exit status is collected off the window thread.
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
            let mut child = std::process::Command::new("xdg-open")
                .arg(url)
                .spawn()
                .map_err(|_| Error::Host("could not open URL"))?;
            std::thread::Builder::new()
                .spawn(move || {
                    let _ = child.wait();
                })
                .map(|_| ())
                .map_err(|_| Error::Host("could not wait for URL launcher"))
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

    /// A cursor the host itself wants, shown by the next `apply` in place of the UI's; `None` follows the UI again.
    /// For chrome the UI does not know, or a compositor's client that set its own.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// pxui_host::Platform::default().set_cursor(Some(pxui_host::CursorShape::Grab));
    /// ```
    #[cfg(target_os = "linux")]
    pub fn set_cursor(&mut self, cursor: Option<crate::CursorShape>) { self.cursor = cursor; }

    /// Where the host itself takes typed text while no field of the UI does: a region and the caret's x offset in it,
    /// as in the frame's own IME output. For content PXUI does not edit, such as a terminal or a web page. `None` ends it.
    /// `kind` says what the content takes; a focused field of the UI goes first.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// pxui_host::Platform::default().set_text_area(Some(((0, 0, 640, 480), 0)), pxui_host::TextKind::Text);
    /// ```
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub fn set_text_area(&mut self, area: Option<((i64, i64, i64, i64), i64)>, kind: TextKind) {
        self.text_area = area.map(|area| (area, kind));
    }

    /// Ends what the input method is composing at the next `apply`: the focus moved where the UI does not see it, to
    /// another field of a web page for one, and what was begun must not go on there.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// pxui_host::Platform::default().end_composition();
    /// ```
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub fn end_composition(&mut self) {
        self.end_composition = true;
    }

    /// Applies the UI text input, cursor, background and clipboard output to its window.
    ///
    /// Call after every frame, including frames with unchanged draw output. Native
    /// failures return Error::Host with the operation that failed. iOS ignores cursor hints.
    pub fn apply(&mut self, window: &mut Window, ui: &pxui::Ui) -> Result<(), Error> {
        let out = ui.output().platform;
        let ime = (out.has_ime != 0).then(|| {
            ((out.ime_rect[0], out.ime_rect[1], out.ime_rect[2], out.ime_rect[3]), out.ime_caret)
        });
        // The host's own area, while no field of the UI takes text.
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        let own = self.text_area.filter(|_| ime.is_none());
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if std::mem::take(&mut self.end_composition) {
            window.reset_text_input().map_err(|_| Error::Host("could not end the composition"))?;
        }
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            let options = if ime.is_some() { ui.text_traits() } else { pxui::TextTraits::default() };
            #[cfg(target_os = "macos")]
            let (area, keys, secret) = (ime.or(own.map(|(area, _)| area)), matches!(own, Some((_, TextKind::Keys))), matches!(own, Some((_, TextKind::Secret))));
            #[cfg(target_os = "ios")]
            let (area, keys, secret) = (ime, false, false);
            if keys {
                window.set_key_text(true).map_err(|_| Error::Host("could not set native text input"))?;
            } else {
                window.set_key_text(false).map_err(|_| Error::Host("could not set native text input"))?;
                window.set_text_input_with_options(area, pxui_sdl::TextInputOptions {
                    autocorrect: (options.autocorrects() && !secret) as u32,
                    capitalization: if secret { 0 } else { options.capitalizes() as u32 },
                    action: options.return_key() as u32,
                    secure: secret || (ime.is_some() && ui.secure_text_input()),
                    email: cfg!(target_os = "ios") && ime.is_some() && ui.email_text_input(),
                }).map_err(|_| Error::Host("could not set native text input"))?;
            }
        }
        #[cfg(target_os = "linux")] {
            if matches!(own, Some((_, TextKind::Secret | TextKind::Keys))) {
                window.set_key_text(true).map_err(|_| Error::Host("could not set native text input"))?;
            } else {
                window.set_text_input_with_privacy(ime.or(own.map(|(area, _)| area)), ime.is_some() && ui.secure_text_input()).map_err(|_| Error::Host("could not set native text input"))?;
            }
            // shortcut: pxui has no host-facing surrounding-text API yet; clear stale IME context when unfocused.
            window.set_surrounding_text(None).map_err(|_| Error::Host("could not clear surrounding text"))?;
            use pxui_wayland::CursorShape;
            let cursor = self.cursor.unwrap_or(if out.has_cursor == 0 { CursorShape::Default } else {
                match out.cursor {
                    1 => CursorShape::HorizontalResize,
                    2 => CursorShape::VerticalResize,
                    3 => CursorShape::Text,
                    4 => CursorShape::Native(4),
                    _ => CursorShape::Default,
                }
            });
            window.set_cursor(cursor).map_err(|_| Error::Host("could not set window cursor"))?;
        }

        #[cfg(target_os = "ios")]
        {
            let flags = if ime.is_some() { out.reserved[1] } else { 0 };
            pxui_sdl::ios::set_edit_menu(window, flags, out.reserved[2], edit_menu_rect(&out)).map_err(|_| Error::Host("could not set the edit menu"))?;
        }

        let frame = (ui.instance_id(), ui.frame_index());
        if self.applied == Some(frame) { return Ok(()); }

        #[cfg(target_os = "macos")]
        {
            use pxui_sdl::CursorShape;
            let cursor = if out.has_cursor == 0 { CursorShape::Default } else {
                match out.cursor {
                    1 => CursorShape::HorizontalResize,
                    2 => CursorShape::VerticalResize,
                    3 => CursorShape::Text,
                    4 => CursorShape::Pointer,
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
            if ui.media_paste_requested() && !ui.secure_text_input() {
                self.pending_clipboard = pxui_sdl::clipboard_media().map_err(|_| Error::Host("could not read clipboard media"))?;
            }
            if self.pending_clipboard.is_none() {
                self.pending.push(input::Event::Paste(pxui_sdl::clipboard_get_text().map_err(|_| Error::Host("could not read the clipboard"))?));
            }
            window.waker().wake();
        }
        #[cfg(target_os = "linux")]
        if out.paste != 0 {
            window
                .request_paste_with_media(ui.media_paste_requested() && !ui.secure_text_input())
                .map_err(|_| Error::Host("could not read the clipboard"))?;
        }

        self.applied = Some(frame);
        Ok(())
    }
}
