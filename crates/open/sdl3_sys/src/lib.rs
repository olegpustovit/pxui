#[cfg(target_os = "macos")]
pub mod pacing;
#[cfg(target_os = "macos")]
pub mod pointing;
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub mod preferences;
#[cfg(target_os = "macos")]
pub mod chrome;
#[cfg(target_os = "macos")]
pub mod ax;
#[cfg(target_os = "ios")]
pub mod ios;
pub mod app_chrome;
pub use app_chrome::{NativeMenu, NativeMenuItem};

pub use file_access_sys::FileSelection;
/// Native single-line keyboard traits; capitalization none/sentences/words/letters, action Return/Done/Search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextInputOptions { pub autocorrect: u32, pub capitalization: u32, pub action: u32, pub secure: bool, pub email: bool }
impl Default for TextInputOptions { fn default()->Self {Self {autocorrect:1,capitalization:1,action:0,secure:false,email:false}} }
use std::cell::Cell;
use std::ffi::{CStr, CString, c_char, c_void};
use std::rc::Rc;
use std::marker::PhantomData;
use std::ptr::NonNull;

use native_layer_token_sys::{Release, Retain, Token as LayerToken};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Sdl,
    Unsupported,
    InvalidArgument,
    Destroyed,
    ParentHasDependents,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
}


fn invalid(message: &str) -> Error {
    Error { kind: ErrorKind::InvalidArgument, message: message.to_string() }
}

fn input(value: &str, what: &str) -> std::result::Result<CString, Error> {
    CString::new(value).map_err(|_| invalid(&format!("{what} contains a NUL byte")))
}

unsafe fn string(pointer: *const c_char) -> String {
    if pointer.is_null() {
        String::new()
    } else {
        // SAFETY: SDL-owned strings are NUL-terminated and remain valid until the next SDL call.
        unsafe { CStr::from_ptr(pointer) }.to_string_lossy().into_owned()
    }
}

unsafe fn owned_string(pointer: *mut c_char) -> Option<String> {
    if pointer.is_null() {
        None
    } else {
        // SAFETY: this pointer is returned by an SDL allocation function and is freed below.
        let value = unsafe { string(pointer) };
        // SAFETY: SDL allocated the text; the C bridge frees it with SDL_free.
        unsafe { ffi::pxui_sdl3_free(pointer.cast()) };
        Some(value)
    }
}

fn sdl_error(kind: ErrorKind, fallback: &str) -> Error {
    // SAFETY: SDL_GetError returns a borrowed, NUL-terminated thread-local string.
    let message = unsafe { string(ffi::pxui_sdl3_get_error()) };
    Error { kind, message: if message.is_empty() { fallback.to_owned() } else { message } }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Version {
    pub major: i32,
    pub minor: i32,
    pub patch: i32,
}

fn version(number: i32) -> Version {
    Version { major: number / 1_000_000, minor: number / 1_000 % 1_000, patch: number % 1_000 }
}

pub fn linked_version() -> Version {
    // SAFETY: this is a pure SDL version query.
    version(unsafe { ffi::pxui_sdl3_linked_version() })
}

pub fn compiled_version() -> Version {
    // SAFETY: this returns the version macro from the checked SDL headers.
    version(unsafe { ffi::pxui_sdl3_compiled_version() })
}

pub fn platform_name() -> String {
    // SAFETY: SDL_GetPlatform returns a borrowed, NUL-terminated string.
    unsafe { string(ffi::pxui_sdl3_platform_name()) }
}

pub fn pref_path(org: &str, app: &str) -> std::result::Result<Option<String>, Error> {
    let org = input(org, "organization")?;
    let app = input(app, "application")?;
    // SAFETY: both CString arguments stay alive for the call; SDL returns an SDL_free allocation.
    Ok(unsafe { owned_string(ffi::pxui_sdl3_pref_path(org.as_ptr(), app.as_ptr())) })
}

pub fn is_main_thread() -> bool {
    // SAFETY: the platform bridge compares the current thread to the process main thread.
    unsafe { ffi::pxui_sdl3_is_main_thread() }
}

/// Sets the native binary's fatal-error policy without initializing or owning SDL.
pub fn configure_fatal_errors() {
    // SAFETY: the bridge only sets process error-reporting flags; the safe SDL layer
    // requires the initial thread before exposing this process-wide startup operation.
    unsafe { ffi::pxui_sdl3_configure_fatal_errors() }
}

/// Enters UIKit through SDL on the process main thread, once for the app's lifetime.
#[cfg(target_os = "ios")]
pub fn run_app(main: extern "C" fn() -> i32) -> i32 {
    // SAFETY: the native bridge retains this static function pointer until process termination.
    unsafe { ffi::pxui_sdl3_run_app(main) }
}

pub fn clear_error() {
    // SAFETY: clears SDL's thread-local error text.
    unsafe { ffi::pxui_sdl3_clear_error() }
}

pub fn init_subsystems(bits: u32) -> std::result::Result<(), Error> {
    // SAFETY: subsystem bits are translated to SDL flags in the C bridge.
    if unsafe { ffi::pxui_sdl3_init_subsystem(bits) } {
        Ok(())
    } else {
        Err(sdl_error(ErrorKind::Sdl, "SDL initialization failed without an error"))
    }
}

pub fn quit_subsystems(bits: u32) {
    // SAFETY: subsystem bits are translated to SDL flags in the C bridge.
    unsafe { ffi::pxui_sdl3_quit_subsystem(bits) }
}

pub fn set_control_click_right_click(enabled: bool) -> std::result::Result<(), Error> {
    // SAFETY: passes a boolean to SDL's named hint.
    if unsafe { ffi::pxui_sdl3_set_control_click_right_click(enabled) } {
        Ok(())
    } else {
        Err(sdl_error(ErrorKind::Sdl, "SDL rejected the Control-click hint"))
    }
}

pub fn set_mouse_relative_system_scale(enabled: bool) -> std::result::Result<(), Error> {
    // SAFETY: passes a boolean to SDL's named hint.
    if unsafe { ffi::pxui_sdl3_set_mouse_relative_system_scale(enabled) } {
        Ok(())
    } else {
        Err(sdl_error(ErrorKind::Sdl, "SDL rejected the relative-mouse scaling hint"))
    }
}

pub fn set_hint(name: &str, value: &str) -> std::result::Result<(), Error> {
    let name = input(name, "hint name")?;
    let value = input(value, "hint value")?;
    // SAFETY: both CStrings live through SDL's copying call.
    if unsafe { ffi::pxui_sdl3_set_hint(name.as_ptr(), value.as_ptr()) } {
        Ok(())
    } else {
        Err(sdl_error(ErrorKind::Sdl, "SDL rejected the hint"))
    }
}

/// The character the keyboard layout gives a key with these `KeyModifier` bits, for typed text that goes to no input method.
pub fn key_character(scancode: u32, modifiers: u8) -> Option<char> {
    // SAFETY: reads SDL's keymap.
    let code = unsafe { ffi::pxui_sdl3_key_character(scancode, modifiers.into()) };
    char::from_u32(code).filter(|character| *character != '\0' && !character.is_control())
}

pub fn clipboard_set_text(text: &str) -> std::result::Result<(), Error> {
    let text = input(text, "clipboard text")?;
    // SAFETY: the CString lives through SDL's copying call.
    if unsafe { ffi::pxui_sdl3_clipboard_set_text(text.as_ptr()) } {
        Ok(())
    } else {
        Err(sdl_error(ErrorKind::Sdl, "SDL clipboard write failed"))
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
pub fn clipboard_media() -> std::io::Result<Option<file_access_sys::ClipboardMedia>> {
    use file_access_sys::{ClipboardMedia, MAX_CLIPBOARD_IMAGE};
    if !is_main_thread() { return Err(std::io::Error::other("clipboard reads require the main thread")); }
    let files = unsafe { ffi::pxui_sdl3_clipboard_file_urls() };
    if !files.is_null() {
        return unsafe { file_access_sys::take_apple_selection(files) }.map(|files| Some(ClipboardMedia::Files(files)));
    }
    for (format, mime) in ["image/png", "image/jpeg", "image/tiff"].into_iter().enumerate() {
        let mut len = 0;
        let bytes = unsafe { ffi::pxui_sdl3_clipboard_image(format as u32, MAX_CLIPBOARD_IMAGE, &mut len) };
        if !bytes.is_null() {
            let out = unsafe { std::slice::from_raw_parts(bytes, len) }.to_vec();
            unsafe { ffi::pxui_sdl3_free(bytes.cast()) };
            return Ok(Some(ClipboardMedia::Image { mime, bytes: out }));
        }
    }
    Ok(None)
}

pub fn clipboard_get_text() -> std::result::Result<String, Error> {
    // SAFETY: SDL returns an SDL_free allocation, copied and freed immediately.
    unsafe { owned_string(ffi::pxui_sdl3_clipboard_get_text()) }
        .ok_or_else(|| sdl_error(ErrorKind::Sdl, "SDL clipboard read failed"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    Default,
    Text,
    EwResize,
    NsResize,
    Pointer,
}

impl CursorShape {
    fn code(self) -> i32 {
        match self { Self::Default => 0, Self::Text => 1, Self::EwResize => 2, Self::NsResize => 3, Self::Pointer => 4 }
    }
}

pub struct Cursor {
    raw: Option<NonNull<ffi::SDLCursor>>,
    _main_thread_only: PhantomData<Rc<()>>,
}

impl Cursor {
    pub fn create(shape: CursorShape) -> std::result::Result<Self, Error> {
        clear_error();
        // SAFETY: shape is mapped to a checked native cursor enum in the bridge.
        let raw = unsafe { ffi::pxui_sdl3_create_cursor(shape.code()) };
        let raw = NonNull::new(raw)
            .ok_or_else(|| sdl_error(ErrorKind::Unsupported, "system cursors are unavailable"))?;
        Ok(Self { raw: Some(raw), _main_thread_only: PhantomData })
    }

    pub fn set(&self) -> std::result::Result<(), Error> {
        let raw = self.raw.ok_or_else(|| destroyed("cursor is destroyed"))?;
        clear_error();
        // SAFETY: this owned cursor remains live through the call.
        if unsafe { ffi::pxui_sdl3_set_cursor(raw.as_ptr()) } {
            Ok(())
        } else {
            Err(sdl_error(ErrorKind::Sdl, "SDL could not set the cursor"))
        }
    }

    pub fn destroy(&mut self) {
        if let Some(raw) = self.raw.take() {
            // SAFETY: this cursor is uniquely owned and destroyed exactly once.
            unsafe { ffi::pxui_sdl3_destroy_cursor(raw.as_ptr()) }
        }
    }
}

impl Drop for Cursor {
    fn drop(&mut self) {
        if let Some(raw) = self.raw.take() {
            // SAFETY: this cursor is uniquely owned and destroyed exactly once.
            unsafe { ffi::pxui_sdl3_destroy_cursor(raw.as_ptr()) }
        }
    }
}

fn destroyed(message: &str) -> Error {
    Error { kind: ErrorKind::Destroyed, message: message.to_owned() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowFlag {
    Hidden,
    HighPixelDensity,
    Metal,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowState {
    pub hidden: bool,
    pub minimized: bool,
    pub occluded: bool,
}

/// How the window is sized by the person and the system right now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowMode {
    /// The person can resize it (and the system offers zoom and full screen).
    pub resizable: bool,
    /// It fills a screen: the system's full screen, entered by the app or the person.
    pub fullscreen: bool,
    /// It is zoomed to the screen's usable area.
    pub maximized: bool,
}

struct WindowHandle {
    raw: Cell<Option<NonNull<ffi::SDLWindow>>>,
}

impl WindowHandle {
    fn raw(&self) -> std::result::Result<NonNull<ffi::SDLWindow>, Error> {
        self.raw.get().ok_or_else(|| destroyed("window is destroyed"))
    }

    fn destroy(&self) {
        if let Some(raw) = self.raw.take() {
            // SAFETY: this shared handle stores one SDL window and clears it before destruction.
            unsafe { ffi::pxui_sdl3_destroy_window(raw.as_ptr()) }
        }
    }
}

impl Drop for WindowHandle {
    fn drop(&mut self) { self.destroy(); }
}

pub struct Window {
    handle: Rc<WindowHandle>,
    _main_thread_only: PhantomData<Rc<()>>,
}

impl Window {
    pub fn create(title: &str, width: i32, height: i32, flags: &[WindowFlag]) -> std::result::Result<Self, Error> {
        if width <= 0 || height <= 0 {
            return Err(invalid("window dimensions must be positive"));
        }
        let title = input(title, "window title")?;
        let bits = flags.iter().fold(0, |bits, flag| bits | match flag {
            WindowFlag::Hidden => 1,
            WindowFlag::HighPixelDensity => 2,
            WindowFlag::Metal => 4,
        });
        clear_error();
        // SAFETY: the title is a live CString and dimensions/flags are valid for SDL.
        let raw = unsafe { ffi::pxui_sdl3_create_window(title.as_ptr(), width, height, bits) };
        let raw = NonNull::new(raw)
            .ok_or_else(|| sdl_error(ErrorKind::Sdl, "SDL window creation failed without an error"))?;
        Ok(Self {
            handle: Rc::new(WindowHandle { raw: Cell::new(Some(raw)) }),
            _main_thread_only: PhantomData,
        })
    }

    fn raw(&self) -> std::result::Result<NonNull<ffi::SDLWindow>, Error> { self.handle.raw() }

    fn clone_handle(&self) -> Self {
        Self { handle: Rc::clone(&self.handle), _main_thread_only: PhantomData }
    }

    pub fn destroy(&mut self) -> std::result::Result<(), Error> {
        if Rc::strong_count(&self.handle) != 1 {
            return Err(Error {
                kind: ErrorKind::ParentHasDependents,
                message: "window still owns native presentation views".to_owned(),
            });
        }
        self.handle.destroy();
        Ok(())
    }

    pub fn size(&self) -> std::result::Result<(i32, i32), Error> {
        let raw = self.raw()?;
        let (mut width, mut height) = (0, 0);
        clear_error();
        // SAFETY: valid output pointers are supplied for the live window.
        if unsafe { ffi::pxui_sdl3_window_size(raw.as_ptr(), &mut width, &mut height) } {
            Ok((width, height))
        } else {
            Err(sdl_error(ErrorKind::Sdl, "SDL could not read the window size"))
        }
    }

    pub fn size_in_pixels(&self) -> std::result::Result<(i32, i32), Error> {
        let raw = self.raw()?;
        let (mut width, mut height) = (0, 0);
        clear_error();
        // SAFETY: valid output pointers are supplied for the live window.
        if unsafe { ffi::pxui_sdl3_window_size_in_pixels(raw.as_ptr(), &mut width, &mut height) } {
            Ok((width, height))
        } else {
            Err(sdl_error(ErrorKind::Sdl, "SDL could not read drawable size"))
        }
    }

    pub fn state(&self) -> std::result::Result<WindowState, Error> {
        let raw = self.raw()?;
        // SAFETY: the window handle is live.
        let bits = unsafe { ffi::pxui_sdl3_window_state(raw.as_ptr()) };
        Ok(WindowState { hidden: bits & 1 != 0, minimized: bits & 2 != 0, occluded: bits & 4 != 0 })
    }

    pub fn id(&self) -> std::result::Result<u32, Error> {
        let raw = self.raw()?;
        Ok(unsafe { ffi::pxui_sdl3_window_id(raw.as_ptr()) })
    }


    pub fn pixel_density(&self) -> std::result::Result<f32, Error> {
        let raw = self.raw()?;
        clear_error();
        // SAFETY: the window handle is live.
        Ok(unsafe { ffi::pxui_sdl3_window_pixel_density(raw.as_ptr()) })
    }

    pub fn display_scale(&self) -> std::result::Result<f32, Error> {
        let raw = self.raw()?;
        clear_error();
        // SAFETY: the window handle is live.
        Ok(unsafe { ffi::pxui_sdl3_window_display_scale(raw.as_ptr()) })
    }

    pub fn position(&self) -> std::result::Result<(i32, i32), Error> {
        let raw = self.raw()?;
        let (mut x, mut y) = (0, 0);
        clear_error();
        // SAFETY: valid output pointers are supplied for the live window.
        if unsafe { ffi::pxui_sdl3_window_position(raw.as_ptr(), &mut x, &mut y) } {
            Ok((x, y))
        } else {
            Err(sdl_error(ErrorKind::Sdl, "SDL could not read the window position"))
        }
    }

    pub fn title(&self) -> std::result::Result<String, Error> {
        let raw = self.raw()?;
        clear_error();
        // SAFETY: SDL returns a borrowed, NUL-terminated title for a live window.
        Ok(unsafe { string(ffi::pxui_sdl3_window_title(raw.as_ptr())) })
    }

    fn boolean(&self, operation: unsafe extern "C" fn(*mut ffi::SDLWindow) -> bool, fallback: &str) -> std::result::Result<(), Error> {
        let raw = self.raw()?;
        clear_error();
        // SAFETY: the window handle remains live for this call.
        if unsafe { operation(raw.as_ptr()) } { Ok(()) } else { Err(sdl_error(ErrorKind::Sdl, fallback)) }
    }

    pub fn center(&self) -> std::result::Result<(), Error> {
        self.boolean(ffi::pxui_sdl3_center_window, "SDL could not center the window")
    }

    pub fn show(&self) -> std::result::Result<(), Error> {
        self.boolean(ffi::pxui_sdl3_show_window, "SDL could not show the window")
    }

    pub fn raise(&self) -> std::result::Result<(), Error> {
        self.boolean(ffi::pxui_sdl3_raise_window, "SDL could not raise the window")
    }

    pub fn hide(&self) -> std::result::Result<(), Error> {
        self.boolean(ffi::pxui_sdl3_hide_window, "SDL could not hide the window")
    }

    pub fn restore(&self) -> std::result::Result<(), Error> {
        self.boolean(ffi::pxui_sdl3_restore_window, "SDL could not restore the window")
    }

    pub fn sync(&self) -> std::result::Result<(), Error> {
        self.boolean(ffi::pxui_sdl3_sync_window, "SDL could not synchronize the window")
    }

    pub fn set_size(&self, width: i32, height: i32) -> std::result::Result<(), Error> {
        if width <= 0 || height <= 0 { return Err(invalid("window dimensions must be positive")); }
        let raw = self.raw()?;
        clear_error();
        // SAFETY: the window is live and dimensions are positive.
        if unsafe { ffi::pxui_sdl3_set_window_size(raw.as_ptr(), width, height) } {
            Ok(())
        } else {
            Err(sdl_error(ErrorKind::Sdl, "SDL could not resize the window"))
        }
    }

    pub fn mode(&self) -> std::result::Result<WindowMode, Error> {
        let raw = self.raw()?;
        // SAFETY: the window handle is live.
        let bits = unsafe { ffi::pxui_sdl3_window_mode(raw.as_ptr()) };
        Ok(WindowMode {
            resizable: bits & 1 != 0,
            fullscreen: bits & 2 != 0,
            maximized: bits & 4 != 0,
        })
    }

    pub fn set_title(&self, title: &str) -> std::result::Result<(), Error> {
        let raw = self.raw()?;
        let title = input(title, "window title")?;
        clear_error();
        // SAFETY: the window is live and SDL copies the title during the call.
        if unsafe { ffi::pxui_sdl3_set_window_title(raw.as_ptr(), title.as_ptr()) } {
            Ok(())
        } else {
            Err(sdl_error(ErrorKind::Sdl, "SDL could not set the window title"))
        }
    }

    pub fn minimum_size(&self) -> std::result::Result<(i32, i32), Error> {
        let raw = self.raw()?;
        let (mut width, mut height) = (0, 0);
        clear_error();
        // SAFETY: the window is live and both output integers are writable.
        if unsafe { ffi::pxui_sdl3_window_minimum_size(raw.as_ptr(), &mut width, &mut height) } {
            Ok((width, height))
        } else {
            Err(sdl_error(ErrorKind::Sdl, "SDL could not read the window's minimum size"))
        }
    }

    /// The smallest content size a resize can reach, in window coordinates; (0, 0) lifts it.
    pub fn set_minimum_size(&self, width: i32, height: i32) -> std::result::Result<(), Error> {
        let raw = self.raw()?;
        clear_error();
        // SAFETY: the window handle is live.
        if unsafe { ffi::pxui_sdl3_set_window_minimum_size(raw.as_ptr(), width, height) } {
            Ok(())
        } else {
            Err(sdl_error(
                ErrorKind::Sdl,
                "SDL could not set the window's minimum size",
            ))
        }
    }

    pub fn set_fullscreen(&self, enabled: bool) -> std::result::Result<(), Error> {
        let raw = self.raw()?;
        clear_error();
        // SAFETY: the window handle is live.
        if unsafe { ffi::pxui_sdl3_set_window_fullscreen(raw.as_ptr(), enabled) } {
            Ok(())
        } else {
            Err(sdl_error(
                ErrorKind::Sdl,
                "SDL could not change full screen",
            ))
        }
    }

    pub fn set_resizable(&self, enabled: bool) -> std::result::Result<(), Error> {
        let raw = self.raw()?;
        clear_error();
        // SAFETY: the window handle is live.
        if unsafe { ffi::pxui_sdl3_set_window_resizable(raw.as_ptr(), enabled) } {
            Ok(())
        } else {
            Err(sdl_error(ErrorKind::Sdl, "SDL could not change window resizability"))
        }
    }

    pub fn set_relative_mouse(&self, enabled: bool) -> std::result::Result<(), Error> {
        let raw = self.raw()?;
        clear_error();
        // SAFETY: the window handle is live.
        if unsafe { ffi::pxui_sdl3_set_window_relative_mouse(raw.as_ptr(), enabled) } {
            Ok(())
        } else {
            Err(sdl_error(ErrorKind::Unsupported, "relative mouse mode is unavailable"))
        }
    }

    pub fn set_background(&self, red: f32, green: f32, blue: f32) -> std::result::Result<(), Error> {
        let raw = self.raw()?;
        // SAFETY: the window handle is live; this platform operation is a no-op off Cocoa.
        unsafe { ffi::pxui_sdl3_set_window_background(raw.as_ptr(), red.into(), green.into(), blue.into()) };
        Ok(())
    }

    pub fn start_text_input(&self) -> std::result::Result<(), Error> {
        let raw = self.raw()?;
        clear_error();
        // SAFETY: the window handle is live.
        if unsafe { ffi::pxui_sdl3_start_text_input(raw.as_ptr()) } { Ok(()) }
        else { Err(sdl_error(ErrorKind::Sdl, "SDL could not start text input")) }
    }
    pub fn start_text_input_with_options(&self, options: TextInputOptions) -> std::result::Result<(), Error> {
        let raw=self.raw()?;
        if options.autocorrect>1 || options.capitalization>3 || options.action>2 {
            return Err(Error {kind:ErrorKind::InvalidArgument,message:"invalid text input options".into()});
        }
        clear_error();
        if unsafe {ffi::pxui_sdl3_start_text_input_with_options(raw.as_ptr(),options.autocorrect,options.capitalization,options.action,options.secure,options.email)} {Ok(())}
        else {Err(sdl_error(ErrorKind::Sdl,"SDL could not configure text input"))}
    }

    /// Says whether this window's focused field is a secret one. On macOS, Secure Keyboard Entry is then on while the window is the key
    /// window of the active app; elsewhere this does nothing.
    pub fn set_secure_keyboard(&self, secure: bool) -> std::result::Result<(), Error> {
        let raw = self.raw()?;
        #[cfg(target_os = "macos")]
        // SAFETY: the window handle is live, so its NSWindow is, or is null.
        unsafe { secure_input_sys::hold(ffi::pxui_sdl3_cocoa_window(raw.as_ptr()).cast(), secure) };
        #[cfg(not(target_os = "macos"))]
        let _ = (raw, secure);
        Ok(())
    }

    pub fn stop_text_input(&self) -> std::result::Result<(), Error> {
        let raw = self.raw()?;
        clear_error();
        // SAFETY: the window handle is live.
        if unsafe { ffi::pxui_sdl3_stop_text_input(raw.as_ptr()) } { Ok(()) }
        else { Err(sdl_error(ErrorKind::Sdl, "SDL could not stop text input")) }
    }

    /// Ends what the input method is composing; text input stays on.
    pub fn clear_composition(&self) -> std::result::Result<(), Error> {
        let raw = self.raw()?;
        clear_error();
        // SAFETY: the window handle is live.
        if unsafe { ffi::pxui_sdl3_clear_composition(raw.as_ptr()) } { Ok(()) }
        else { Err(sdl_error(ErrorKind::Sdl, "SDL could not end the composition")) }
    }

    pub fn clear_text_input_area(&self)->std::result::Result<(),Error> {
        let raw=self.raw()?;
        clear_error();
        // SAFETY: the live window is validated; SDL explicitly accepts a null area.
        if unsafe {ffi::pxui_sdl3_clear_text_input_area(raw.as_ptr())} {Ok(())}
        else {Err(sdl_error(ErrorKind::Sdl,"could not clear text-input area"))}
    }

    pub fn set_text_input_area(&self, area: Rect, cursor: i32) -> std::result::Result<(), Error> {
        if cursor < 0 { return Err(invalid("text-input cursor offset must be non-negative")); }
        if area.width <= 0 || area.height <= 0 { return Err(invalid("text-input area dimensions must be positive")); }
        let raw = self.raw()?;
        clear_error();
        // SAFETY: the window is live and the rectangle/cursor have been validated.
        if unsafe { ffi::pxui_sdl3_set_text_input_area(raw.as_ptr(), area.x, area.y, area.width, area.height, cursor) } {
            Ok(())
        } else {
            Err(sdl_error(ErrorKind::Sdl, "SDL could not set the text-input area"))
        }
    }

    pub fn show_dialog(&self, kind: DialogKind, filters: &[DialogFilter], default_location: Option<&str>) -> std::result::Result<i32, Error> {
        if filters.len() > 32 { return Err(invalid("too many dialog filters")); }
        if filters.iter().any(|filter| filter.name.is_empty() || filter.pattern.is_empty()) {
            return Err(invalid("a dialog filter needs a name and a pattern"));
        }
        let mut names = Vec::with_capacity(filters.len());
        let mut patterns = Vec::with_capacity(filters.len());
        for filter in filters {
            names.push(input(&filter.name, "dialog filter name")?);
            patterns.push(input(&filter.pattern, "dialog filter pattern")?);
        }
        let names: Vec<_> = names.iter().map(|text| text.as_ptr()).collect();
        let patterns: Vec<_> = patterns.iter().map(|text| text.as_ptr()).collect();
        let location = default_location.map(|text| input(text, "default dialog location")).transpose()?;
        let raw = self.raw()?;
        clear_error();
        // SAFETY: arrays and C strings stay live through the native call; SDL copies them into its slots.
        let id = unsafe {
            ffi::pxui_sdl3_show_dialog(raw.as_ptr(), kind.code(), names.as_ptr(), patterns.as_ptr(),
                filters.len() as i32, location.as_ref().map_or(std::ptr::null(), |text| text.as_ptr()))
        };
        if id == 0 { Err(sdl_error(ErrorKind::Sdl, "SDL could not open the file dialog")) }
        else { Ok(id) }
    }
}


#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogKind { OpenFile, OpenFiles, SaveFile, OpenFolder }

impl DialogKind {
    fn code(self) -> i32 {
        match self { Self::OpenFile => 0, Self::OpenFiles => 1, Self::SaveFile => 2, Self::OpenFolder => 3 }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogFilter {
    pub name: String,
    pub pattern: String,
}

pub struct MetalView {
    raw: Option<NonNull<c_void>>,
    parent: Option<Window>,
    tokens: Vec<LayerToken>,
    _main_thread_only: PhantomData<Rc<()>>,
}

impl MetalView {
    pub fn create(window: &Window) -> std::result::Result<Self, Error> {
        let parent = window.clone_handle();
        let window = parent.raw()?;
        clear_error();
        // SAFETY: the retained parent window remains live through this view's destruction.
        let raw = unsafe { ffi::pxui_sdl3_create_metal_view(window.as_ptr()) };
        let raw = NonNull::new(raw)
            .ok_or_else(|| sdl_error(ErrorKind::Sdl, "SDL could not create a native presentation view"))?;
        Ok(Self { raw: Some(raw), parent: Some(parent), tokens: Vec::new(), _main_thread_only: PhantomData })
    }

    pub fn layer_token(&mut self, generation: i64) -> std::result::Result<LayerToken, Error> {
        let view = self.raw.ok_or_else(|| destroyed("Metal view is destroyed"))?;
        let parent = self.parent.as_ref().ok_or_else(|| destroyed("Metal view is destroyed"))?;
        let window = parent.raw()?;
        // SAFETY: both native handles are live; the ID is used only for token identity.
        let owner_id = unsafe { ffi::pxui_sdl3_window_id(window.as_ptr()) as i64 };
        // SAFETY: this view is live and the returned native layer remains retained by the view.
        let layer = unsafe { ffi::pxui_sdl3_metal_layer(view.as_ptr()) };
        if layer.is_null() { return Err(sdl_error(ErrorKind::Sdl, "SDL could not read the native layer")); }
        let (retain, release): (Option<Retain>, Option<Release>) = if cfg!(any(target_os = "macos", target_os = "ios")) {
            (Some(ffi::pxui_sdl3_retain_layer), Some(ffi::pxui_sdl3_release_layer))
        } else {
            (None, None)
        };
        // SAFETY: layer is valid while the view lives; platform retain/release callbacks match the
        // borrowed layer's ownership model and are callable on token invalidation/drop threads.
        let token = unsafe { LayerToken::from_raw(layer, owner_id, generation, retain, release) }
            .map_err(|error| Error { kind: ErrorKind::Sdl, message: error.to_string() })?;
        self.tokens.push(token.clone());
        Ok(token)
    }

    pub fn destroy(&mut self) {
        for token in &self.tokens { token.invalidate(); }
        self.tokens.clear();
        if let Some(raw) = self.raw.take() {
            // SAFETY: this view is uniquely owned and destroyed exactly once.
            unsafe { ffi::pxui_sdl3_destroy_metal_view(raw.as_ptr()) }
        }
        drop(self.parent.take());
    }
}

impl Drop for MetalView {
    fn drop(&mut self) { self.destroy(); }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char), ArrowUp, ArrowDown, ArrowLeft, ArrowRight, Space, Enter, Escape, Backspace,
    Tab, Shift, Control, Alt, Meta, F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12,
    Home, End, PageUp, PageDown, Insert, Delete, Unknown(i32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum KeyModifier { Shift = 1, Control = 2, Alt = 4, Meta = 8, NumLock = 16, CapsLock = 32, ScrollLock = 64 }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton { Left, Middle, Right, X1, X2 }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WheelDirection { Normal, Flipped }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinchPhase { Began, Updated, Ended }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollPhase { Began, Changed, Ended, Momentum }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowChange {
    Shown, Hidden, Minimized, Restored, Occluded, FocusGained, FocusLost, CloseRequested,
    Resized(i32, i32), PixelSizeChanged(i32, i32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropChange { Begin, Position, Complete, File(String), FileBytes(Vec<u8>) }
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogOutcome { Chosen(Vec<FileSelection>), Cancelled, Failed(String) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchPhase {Began,Moved,Ended,Cancelled}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Touch {device:u64,finger:u64,phase:TouchPhase,x:f64,y:f64,pressure:f32,seconds:f64},
    Quit,
    Window(WindowChange),
    /// `modifiers` is a bitmask of `KeyModifier` values; zero means no modifiers.
    /// `scancode` is SDL's, the key's place on the keyboard.
    Key { key: Key, scancode: u32, modifiers: u8, down: bool, repeat: bool },
    TextInput(String),
    TextEditing { text: String, start: i32, length: i32 },
    MouseMotion { x: f64, y: f64, dx: f64, dy: f64 },
    MouseButton { button: MouseButton, down: bool, x: f64, y: f64 },
    MouseWheel { x: f64, y: f64, direction: WheelDirection, mouse_x: f64, mouse_y: f64, integer_x: i32, integer_y: i32 },
    Pinch { phase: PinchPhase, scale: f64 },
    Drop { change: DropChange, x: f64, y: f64 },
    Dialog { id: i32, outcome: DialogOutcome },
    Scroll { x: f64, y: f64, phase: ScrollPhase, seconds: f64 },
    OpenUrl(String),
    MenuAction(i64),
    NotificationPermission(bool),
    RemoteNotificationToken(Vec<u8>),
    RemoteNotificationError(String),
}

#[repr(C)]
struct RawEvent {
    tag: i32,
    a: i32, b: i32, c: i32, d: i32, e: i32,
    /// the SDL window the event names; 0: none
    window: u32,
    /// a key event's scancode
    g: i32, _h: i32,
    integer_x: i32,
    integer_y: i32,
    id: i32,
    x: f64,
    y: f64,
    z: f64,
    w: f64,
    text: *mut c_char,
    text_len: usize,
    touch_id:u64,
    finger_id:u64,
    dialog_urls: *mut c_void,
}

struct EventBuffer(*mut RawEvent);
impl Drop for EventBuffer {
    fn drop(&mut self) {
        // SAFETY: the buffer was filled by pxui_sdl3_poll_event and its payload is malloc-owned.
        unsafe { ffi::pxui_sdl3_event_free(self.0) }
    }
}

unsafe fn event_text(event: &RawEvent) -> String {
    if event.text.is_null() { String::new() }
    else {
        // SAFETY: the bridge returns a malloc-owned NUL-terminated UTF-8 SDL string.
        unsafe { CStr::from_ptr(event.text) }.to_string_lossy().into_owned()
    }
}

unsafe fn event_bytes(event: &RawEvent) -> &[u8] {
    if event.text.is_null() { return &[]; }
    // SAFETY: text_len is set by the native bridge for this malloc-owned payload.
    unsafe { std::slice::from_raw_parts(event.text.cast::<u8>(), event.text_len) }
}

unsafe fn chosen_paths(event: &RawEvent) -> Vec<String> {
    let bytes = unsafe { event_bytes(event) };
    bytes.split(|byte| *byte == 0).filter(|path| !path.is_empty())
        .map(|path| String::from_utf8_lossy(path).into_owned()).collect()
}

fn key(raw: i32, value: i32) -> Key {
    if raw == 0 { return char::from_u32(value as u32).map_or(Key::Unknown(value), Key::Char); }
    match raw {
        1 => Key::Unknown(value), 2 => Key::ArrowUp, 3 => Key::ArrowDown, 4 => Key::ArrowLeft,
        5 => Key::ArrowRight, 6 => Key::Space, 7 => Key::Enter, 8 => Key::Escape,
        9 => Key::Backspace, 10 => Key::Tab, 11 => Key::Shift, 12 => Key::Control,
        13 => Key::Alt, 14 => Key::Meta, 15 => Key::F1, 16 => Key::F2, 17 => Key::F3,
        18 => Key::F4, 19 => Key::F5, 20 => Key::F6, 21 => Key::F7, 22 => Key::F8,
        23 => Key::F9, 24 => Key::F10, 25 => Key::F11, 26 => Key::F12, 27 => Key::Home,
        28 => Key::End, 29 => Key::PageUp, 30 => Key::PageDown, 31 => Key::Insert,
        32 => Key::Delete, _ => Key::Unknown(value),
    }
}

fn modifiers(bits: i32) -> u8 { (bits as u8) & 0x7f }

unsafe fn decode(event: &mut RawEvent) -> Option<Event> {
    Some(match event.tag {
        0 => Event::Quit,
        1 => Event::Window(match event.a {
            0 => WindowChange::Shown, 1 => WindowChange::Hidden, 2 => WindowChange::Minimized,
            3 => WindowChange::Restored, 4 => WindowChange::Occluded, 5 => WindowChange::FocusGained,
            6 => WindowChange::FocusLost, 7 => WindowChange::CloseRequested,
            8 => WindowChange::Resized(event.b, event.c),
            9 => WindowChange::PixelSizeChanged(event.b, event.c), _ => return None,
        }),
        2 => Event::Key { key: key(event.a, event.b), scancode: event.g as u32, modifiers: modifiers(event.c), down: event.d != 0, repeat: event.e != 0 },
        3 => Event::TextInput(unsafe { event_text(event) }),
        4 => Event::TextEditing { text: unsafe { event_text(event) }, start: event.a, length: event.b },
        5 => Event::MouseMotion { x: event.x, y: event.y, dx: event.z, dy: event.w },
        6 => Event::MouseButton {
            button: match event.a { 0 => MouseButton::Left, 1 => MouseButton::Middle,
                2 => MouseButton::Right, 3 => MouseButton::X1, 4 => MouseButton::X2, _ => return None },
            down: event.b != 0, x: event.x, y: event.y,
        },
        7 => Event::MouseWheel { x: event.x, y: event.y,
            direction: if event.a == 1 { WheelDirection::Flipped } else { WheelDirection::Normal },
            mouse_x: event.z, mouse_y: event.w, integer_x: event.integer_x, integer_y: event.integer_y },
        8 => Event::Pinch { phase: match event.a { 0 => PinchPhase::Began, 1 => PinchPhase::Updated,
            2 => PinchPhase::Ended, _ => return None }, scale: event.x },
        9 => Event::Drop { change: match event.a { 0 => DropChange::Begin, 1 => DropChange::Position,
            2 => DropChange::Complete, 3 => match String::from_utf8(unsafe { event_bytes(event) }.to_vec()) {
                Ok(path) => DropChange::File(path),
                Err(error) => DropChange::FileBytes(error.into_bytes()),
            }, _ => return None },
            x: event.x, y: event.y },
        10 => Event::Dialog { id: event.id, outcome: match event.a {
            0 => {
                let paths = unsafe { chosen_paths(event) };
                #[cfg(any(target_os="ios",target_os="macos"))]
                if !event.dialog_urls.is_null() {
                    let urls = std::mem::replace(&mut event.dialog_urls, std::ptr::null_mut());
                    match unsafe { file_access_sys::take_apple_selection(urls) } {
                        Ok(files) if files.len() == paths.len() && files.iter().zip(&paths).all(|(file,path)| file.path() == std::path::Path::new(path)) => DialogOutcome::Chosen(files),
                        Ok(_) => DialogOutcome::Failed("Picker URLs do not match their paths".into()),
                        Err(error) => DialogOutcome::Failed(error.to_string()),
                    }
                } else {
                    #[cfg(target_os="ios")]
                    { DialogOutcome::Failed("Picker lost its original document URLs".into()) }
                    #[cfg(target_os="macos")]
                    { DialogOutcome::Chosen(paths.into_iter().map(FileSelection::from).collect()) }
                }
                #[cfg(not(any(target_os="ios",target_os="macos")))]
                { DialogOutcome::Chosen(paths.into_iter().map(FileSelection::from).collect()) }
            }, 1 => DialogOutcome::Cancelled,
            2 => DialogOutcome::Failed(unsafe { event_text(event) }), _ => return None,
        } },
        11 => Event::Scroll { x: event.x, y: event.y,
            phase: match event.a { 0 => ScrollPhase::Began, 1 => ScrollPhase::Changed,
                2 => ScrollPhase::Ended, 3 => ScrollPhase::Momentum, _ => return None }, seconds: event.z },
        12=>Event::Touch {device:event.touch_id,finger:event.finger_id,phase:match event.a {0=>TouchPhase::Began,1=>TouchPhase::Moved,2=>TouchPhase::Ended,3=>TouchPhase::Cancelled,_=>return None},x:event.x,y:event.y,pressure:event.w as f32,seconds:event.z},
        13 => Event::OpenUrl(unsafe { event_text(event) }),
        14 => Event::MenuAction(event.touch_id as i64),
        15 => Event::NotificationPermission(event.a != 0),
        16 => {
            let bytes = if event.text.is_null() || event.text_len == 0 {
                Vec::new()
            } else {
                // SAFETY: text points to text_len malloc-owned token bytes freed by EventBuffer.
                unsafe { std::slice::from_raw_parts(event.text.cast::<u8>(), event.text_len) }.to_vec()
            };
            Event::RemoteNotificationToken(bytes)
        }
        17 => Event::RemoteNotificationError(unsafe { event_text(event) }),
        _ => return None,
    })
}

/// One process callback, run inside the event pump on the initial thread with the id of the SDL
/// window being resized (0: a synthetic event naming none); the caller dispatches by that id.
pub fn set_live_resize_callback(callback: Option<extern "C" fn(u32)>) {
    // SAFETY: SDL invokes this callback only while polling events on the main thread.
    unsafe { ffi::pxui_sdl3_set_live_resize_callback(callback) }
}
/// The next translated event of the process queue with the id of the SDL window it names (0: none, as
/// for quit, synthetic events and dialogs without a parent window).
pub fn poll_event() -> Option<(u32, Event)> {
    // SAFETY: every zeroed field is valid in the C-compatible event buffer; SDL fills it on success.
    let mut raw: RawEvent = unsafe { std::mem::zeroed() };
    // SAFETY: a writable, correctly laid out event buffer is supplied.
    if !unsafe { ffi::pxui_sdl3_poll_event(&mut raw) } { return None; }
    let window = raw.window;
    let guard = EventBuffer(&mut raw);
    // SAFETY: string pointers and payload lengths are owned and initialized by the bridge.
    let event = unsafe { decode(&mut raw) };
    drop(guard);
    event.map(|event| (window, event))
}


pub fn wait_event_timeout(timeout_ms: i32) -> bool {
    // SAFETY: negative timeouts are normalized before SDL is called.
    unsafe { ffi::pxui_sdl3_wait_event_timeout(timeout_ms.max(0)) }
}

/// Tells the bridge that everything polled so far has reached the app. A key that follows a press the app has not seen waits in
/// AppKit's queue, because the press may open a text field, and SDL makes a key's text only with text input on.
#[cfg(target_os = "macos")]
pub fn presses_seen() {
    // SAFETY: sets flags of the main thread, on which every host pumps events.
    unsafe { ffi::pxui_sdl3_presses_seen() }
}

/// Thread-safe while the caller retains the SDL events subsystem.
pub fn wake() -> bool {
    // SAFETY: the bridge supplies its own initialized event; SDL_PushEvent is thread-safe.
    unsafe { ffi::pxui_sdl3_wake() }
}

/// Raw bridges to the SDL3_image and SDL3_mixer satellites (built and linked with SDL3).
#[cfg(feature = "image")]
pub mod image;
#[cfg(feature = "mixer")]
pub mod mixer;

#[cfg(feature = "test-util")]
pub mod test_util;

mod ffi {
    use super::{c_char, c_void};
    use std::ffi::c_int;

    #[repr(C)]
    pub struct SDLWindow { _private: [u8; 0] }
    #[repr(C)]
    pub struct SDLCursor { _private: [u8; 0] }

    unsafe extern "C" {
        #[cfg(target_os = "ios")]
        pub fn pxui_sdl3_run_app(main: extern "C" fn() -> i32) -> i32;
        pub fn pxui_sdl3_linked_version() -> i32;
        pub fn pxui_sdl3_compiled_version() -> i32;
        pub fn pxui_sdl3_get_error() -> *const c_char;
        pub fn pxui_sdl3_clear_error();
        pub fn pxui_sdl3_platform_name() -> *const c_char;
        pub fn pxui_sdl3_pref_path(org: *const c_char, app: *const c_char) -> *mut c_char;
        pub fn pxui_sdl3_free(value: *mut c_void);
        pub fn pxui_sdl3_is_main_thread() -> bool;
        pub fn pxui_sdl3_configure_fatal_errors();
        pub fn pxui_sdl3_init_subsystem(bits: u32) -> bool;
        pub fn pxui_sdl3_quit_subsystem(bits: u32);
        pub fn pxui_sdl3_set_control_click_right_click(enabled: bool) -> bool;
        pub fn pxui_sdl3_set_mouse_relative_system_scale(enabled: bool) -> bool;
        pub fn pxui_sdl3_set_hint(name: *const c_char, value: *const c_char) -> bool;
        pub fn pxui_sdl3_clipboard_set_text(text: *const c_char) -> bool;
        pub fn pxui_sdl3_clipboard_get_text() -> *mut c_char;
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        pub fn pxui_sdl3_clipboard_file_urls() -> *mut c_void;
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        pub fn pxui_sdl3_clipboard_image(format: u32, limit: usize, len: *mut usize) -> *mut u8;
        pub fn pxui_sdl3_create_cursor(shape: c_int) -> *mut SDLCursor;
        pub fn pxui_sdl3_set_cursor(cursor: *mut SDLCursor) -> bool;
        pub fn pxui_sdl3_destroy_cursor(cursor: *mut SDLCursor);
        pub fn pxui_sdl3_create_window(title: *const c_char, width: c_int, height: c_int, flags: u32) -> *mut SDLWindow;
        pub fn pxui_sdl3_destroy_window(window: *mut SDLWindow);
        pub fn pxui_sdl3_window_size(window: *mut SDLWindow, width: *mut c_int, height: *mut c_int) -> bool;
        pub fn pxui_sdl3_window_size_in_pixels(window: *mut SDLWindow, width: *mut c_int, height: *mut c_int) -> bool;
        pub fn pxui_sdl3_window_state(window: *mut SDLWindow) -> u32;
        pub fn pxui_sdl3_window_id(window: *mut SDLWindow) -> u32;
        pub fn pxui_sdl3_window_pixel_density(window: *mut SDLWindow) -> f32;
        pub fn pxui_sdl3_window_display_scale(window: *mut SDLWindow) -> f32;
        pub fn pxui_sdl3_window_position(window: *mut SDLWindow, x: *mut c_int, y: *mut c_int) -> bool;
        pub fn pxui_sdl3_window_title(window: *mut SDLWindow) -> *const c_char;
        pub fn pxui_sdl3_center_window(window: *mut SDLWindow) -> bool;
        pub fn pxui_sdl3_set_window_size(window: *mut SDLWindow, width: c_int, height: c_int) -> bool;
        pub fn pxui_sdl3_set_window_title(window: *mut SDLWindow, title: *const c_char) -> bool;
        pub fn pxui_sdl3_window_minimum_size(
            window: *mut SDLWindow,
            width: *mut c_int,
            height: *mut c_int,
        ) -> bool;
        pub fn pxui_sdl3_set_window_resizable(window: *mut SDLWindow, enabled: bool) -> bool;
        pub fn pxui_sdl3_set_window_minimum_size(
            window: *mut SDLWindow,
            width: c_int,
            height: c_int,
        ) -> bool;
        pub fn pxui_sdl3_set_window_fullscreen(window: *mut SDLWindow, enabled: bool) -> bool;
        pub fn pxui_sdl3_window_mode(window: *mut SDLWindow) -> u32;
        pub fn pxui_sdl3_set_window_relative_mouse(window: *mut SDLWindow, enabled: bool) -> bool;
        pub fn pxui_sdl3_show_window(window: *mut SDLWindow) -> bool;
        pub fn pxui_sdl3_raise_window(window: *mut SDLWindow) -> bool;
        pub fn pxui_sdl3_hide_window(window: *mut SDLWindow) -> bool;
        pub fn pxui_sdl3_restore_window(window: *mut SDLWindow) -> bool;
        pub fn pxui_sdl3_sync_window(window: *mut SDLWindow) -> bool;
        pub fn pxui_sdl3_set_window_background(window: *mut SDLWindow, red: f64, green: f64, blue: f64);
        pub fn pxui_sdl3_start_text_input(window: *mut SDLWindow) -> bool;
        #[cfg(target_os = "macos")]
        pub fn pxui_sdl3_cocoa_window(window: *mut SDLWindow) -> *mut c_void;
        pub fn pxui_sdl3_key_character(scancode: u32, modifiers: u32) -> u32;
        pub fn pxui_sdl3_start_text_input_with_options(window:*mut SDLWindow,autocorrect:u32,capitalization:u32,action:u32,secure:bool,email:bool)->bool;
        pub fn pxui_sdl3_stop_text_input(window: *mut SDLWindow) -> bool;
        pub fn pxui_sdl3_clear_composition(window: *mut SDLWindow) -> bool;
        pub fn pxui_sdl3_clear_text_input_area(window:*mut SDLWindow)->bool;
        pub fn pxui_sdl3_set_text_input_area(window: *mut SDLWindow, x: c_int, y: c_int, width: c_int, height: c_int, cursor: c_int) -> bool;
        pub fn pxui_sdl3_show_dialog(window: *mut SDLWindow, kind: c_int, names: *const *const c_char,
            patterns: *const *const c_char, count: c_int, default_location: *const c_char) -> c_int;
        pub fn pxui_sdl3_create_metal_view(window: *mut SDLWindow) -> *mut c_void;
        pub fn pxui_sdl3_destroy_metal_view(view: *mut c_void);
        pub fn pxui_sdl3_metal_layer(view: *mut c_void) -> *mut c_void;
        pub fn pxui_sdl3_retain_layer(layer: *mut c_void);
        pub fn pxui_sdl3_release_layer(layer: *mut c_void);
        pub fn pxui_sdl3_poll_event(event: *mut super::RawEvent) -> bool;
        pub fn pxui_sdl3_event_free(event: *mut super::RawEvent);
        pub fn pxui_sdl3_wait_event_timeout(timeout_ms: c_int) -> bool;
        pub fn pxui_sdl3_wake() -> bool;
        #[cfg(target_os = "macos")]
        pub fn pxui_sdl3_presses_seen();
        #[cfg(all(target_os = "macos", feature = "test-util"))]
        pub fn pxui_sdl3_test_key_window(window: u32, key: bool);
        #[cfg(all(target_os = "macos", feature = "test-util"))]
        pub fn pxui_sdl3_test_post_input(window: u32, kind: c_int, code: u16, text: *const c_char);
        pub fn pxui_sdl3_set_live_resize_callback(callback: Option<extern "C" fn(u32)>);
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_polling_event_queue() -> bool;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_queue_resize_during_poll();
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_push_event_trace() -> bool;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_push_drop(phase: c_int) -> bool;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_mutate_event_sources();
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_push_resize_burst() -> bool;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_push_numeric_trace() -> bool;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_push_window_event(window: u32, kind: c_int) -> bool;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_text_input_active(window: u32) -> bool;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_touch_mouse_emulation_disabled() -> bool;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_push_finger(phase: c_int, x: f64, y: f64) -> bool;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_push_touch_trace(window:u32)->bool;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_dialog_reserve() -> c_int;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_dialog_reserve_for(window: u32) -> c_int;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_dialog_abandon(id: c_int);
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_dialog_finish(id: c_int, paths: *const *const c_char,
            count: c_int, failed: bool) -> bool;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_dialog_finish_huge(id: c_int) -> bool;
        #[cfg(all(feature = "test-util", target_os = "ios"))]
        pub fn pxui_dialog_ios_test_ready() -> bool;
        #[cfg(all(feature = "test-util", target_os = "ios"))]
        pub fn pxui_dialog_ios_test_idle() -> bool;
        #[cfg(all(feature = "test-util", target_os = "ios"))]
        pub fn pxui_dialog_ios_test_finish(mode: c_int, path: *const c_char) -> usize;
        #[cfg(all(feature = "test-util", target_os = "ios"))]
        pub fn pxui_dialog_ios_test_close() -> bool;
        #[cfg(all(target_os="ios",feature="test-util"))]
        pub fn pxui_sdl3_ios_test_text_step(step:c_int)->bool;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_post_scroll(points: c_int, phase: c_int);
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_clear_app_events();
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_deliver_url(url: *const c_char) -> bool;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_deliver_notification_tap(url: *const c_char) -> bool;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_deliver_notification_permission(granted: bool) -> bool;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_deliver_remote_token(bytes: *const u8, len: usize) -> bool;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_deliver_remote_error(message: *const c_char) -> bool;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_notification_delegate_active() -> bool;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_foreground_banners() -> u32;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_tap_last_presented_notification() -> bool;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_trigger_menu_action(id: i64) -> bool;
        #[cfg(feature = "test-util")]
        pub fn pxui_sdl3_test_menu_item_state(
            id: i64,
            enabled: *mut c_int,
            checked: *mut c_int,
            title_buf: *mut c_char,
            title_cap: usize,
            key_buf: *mut c_char,
            key_cap: usize,
            mods: *mut u64,
        ) -> bool;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_number_matches_sdl_encoding() {
        assert_eq!(version(3_004_018), Version { major: 3, minor: 4, patch: 18 });
    }

    #[test]
    fn key_unknown_and_modifier_wire_values_are_typed() {
        assert_eq!(key(0, b'q' as i32), Key::Char('q'));
        assert_eq!(key(1, 0x444), Key::Unknown(0x444));
        assert_eq!(modifiers(1 | 8 | 32), KeyModifier::Shift as u8 | KeyModifier::Meta as u8 | KeyModifier::CapsLock as u8);
        for bits in 0..=255 { assert_eq!(modifiers(bits), (bits & 127) as u8); }
    }

    #[test]
    fn event_wire_record_decodes_without_exposing_native_tags() {
        let mut raw = RawEvent {
            tag: 2, a: 0, b: b'a' as i32, c: 1 | 8, d: 1, e: 0, window: 0, g: 4, _h: 0,
            integer_x: 0, integer_y: 0, id: 0, x: 0.0, y: 0.0, z: 0.0, w: 0.0,
            text: std::ptr::null_mut(), text_len: 0,touch_id:0,finger_id:0, dialog_urls: std::ptr::null_mut(),
        };
        // SAFETY: this synthetic record contains no borrowed string pointers.
        assert_eq!(unsafe { decode(&mut raw) }, Some(Event::Key {
            key: Key::Char('a'), scancode: 4, modifiers: KeyModifier::Shift as u8 | KeyModifier::Meta as u8,
            down: true, repeat: false,
        }));
    }
}
