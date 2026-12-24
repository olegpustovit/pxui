#[cfg(target_os = "macos")]
pub use sdl3_sys::pacing;
#[cfg(target_os = "macos")]
pub use sdl3_sys::pointing;
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub use sdl3_sys::preferences;
#[cfg(target_os = "macos")]
pub use sdl3_sys::chrome;
#[cfg(target_os = "macos")]
pub use sdl3_sys::ax;
#[cfg(target_os = "ios")]
pub mod ios {
    pub use sdl3_sys::ios::{run, Signal, Step, Environment, Navigation, set_navigation, take_navigation, EditCommand, set_edit_menu, take_edit_command};
    pub fn environment(window:u32)->Result<Environment,super::Error> {
        super::before_main("SDL3.iOS.environment")?;
        sdl3_sys::ios::environment(window).map_err(|e|super::native_error("SDL3.iOS.environment",e))
    }
}

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::fmt;

use native_layer_token_sys::portable::Token as NativeLayerToken;
use sdl3_sys as sys;

pub use sdl3_sys::key_character;

pub use sdl3_sys::{
    TextInputOptions, NativeMenu, NativeMenuItem,
    DialogFilter, DialogKind, DialogOutcome, FileSelection, DropChange, Event, Key, KeyModifier, MouseButton,
    PinchPhase, Rect, ScrollPhase, TouchPhase, Version, WheelDirection, WindowChange, WindowMode, WindowState,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    SdlError,
    WrongDomain,
    Destroyed,
    ParentHasDependents,
    IncompatibleVersion,
    InvalidArgument,
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    operation: &'static str,
    kind: ErrorKind,
    message: String,
}

impl Error {
    pub fn operation(&self) -> &'static str { self.operation }
    pub fn kind(&self) -> ErrorKind { self.kind }
    pub fn message(&self) -> &str { &self.message }
}


impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.operation, self.message)
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rgba {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u8>,
}

fn error(operation: &'static str, kind: ErrorKind, message: &str) -> Error {
    Error { operation, kind, message: message.to_string() }
}

fn native_error(operation: &'static str, failure: sys::Error) -> Error {
    let kind = match failure.kind {
        sys::ErrorKind::Sdl => ErrorKind::SdlError,
        sys::ErrorKind::Unsupported => ErrorKind::Unsupported,
        sys::ErrorKind::InvalidArgument => ErrorKind::InvalidArgument,
        sys::ErrorKind::Destroyed => ErrorKind::Destroyed,
        sys::ErrorKind::ParentHasDependents => ErrorKind::ParentHasDependents,
    };
    error(operation, kind, &failure.message)
}

fn before_main(operation: &'static str) -> std::result::Result<(), Error> {
    if !thread::is_initial_domain() {
        Err(error(operation, ErrorKind::WrongDomain, "SDL operation must run on the initial thread"))
    } else if !thread::is_sdl_main_thread() {
        Err(error(operation, ErrorKind::WrongDomain, "SDL operation must run on the platform main thread"))
    } else {
        Ok(())
    }
}

pub fn compiled_version() -> Version {
    sys::compiled_version()
}

pub fn linked_version() -> Version {
    sys::linked_version()
}

pub fn platform_name() -> String {
    sys::platform_name()
}

pub fn pref_path(org: &str, app: &str) -> std::result::Result<Option<String>, Error> {
    sys::pref_path(org, app)
        .map(|path| path.filter(|path| !path.is_empty()))
        .map_err(|failure| native_error("SDL3.pref_path", failure))
}

/// Replaces the native application menu bar (macOS NSMenu; no-op on other platforms).
pub fn set_menu_bar(menus: &[NativeMenu]) -> std::result::Result<(), Error> {
    const OPERATION: &str = "SDL3.set_menu_bar";
    before_main(OPERATION)?;
    sys::app_chrome::set_menu_bar(menus).map_err(|failure| native_error(OPERATION, failure))
}

/// Opens a URL through the operating system's default handler.
pub fn open_url(url: &str) -> std::result::Result<(), Error> {
    const OPERATION: &str = "SDL3.open_url";
    before_main(OPERATION)?;
    sys::app_chrome::open_url(url).map_err(|failure| native_error(OPERATION, failure))
}

/// Posts a local notification through the platform notification center.
pub fn post_notification(id: &str, title: &str, body: &str, url: Option<&str>) -> std::result::Result<(), Error> {
    const OPERATION: &str = "SDL3.post_notification";
    before_main(OPERATION)?;
    sys::app_chrome::post_notification(id, title, body, url).map_err(|failure| native_error(OPERATION, failure))
}

/// Requests user authorization for notifications; delivers `Event::NotificationPermission`.
pub fn request_notification_permission() -> std::result::Result<(), Error> {
    const OPERATION: &str = "SDL3.request_notification_permission";
    before_main(OPERATION)?;
    sys::app_chrome::request_notification_permission().map_err(|failure| native_error(OPERATION, failure))
}

/// Registers for remote notifications on iOS; delivers `Event::RemoteNotificationToken` or `Event::RemoteNotificationError`.
pub fn register_remote_notifications() -> std::result::Result<(), Error> {
    const OPERATION: &str = "SDL3.register_remote_notifications";
    before_main(OPERATION)?;
    sys::app_chrome::register_remote_notifications().map_err(|failure| native_error(OPERATION, failure))
}

pub fn validate_version_for(
    library: &str,
    compiled: Version,
    release: bool,
    linked: Version,
) -> std::result::Result<(), Error> {
    let compatible_minor = linked.major == compiled.major && linked.minor == compiled.minor;
    let stable = |value: Version| value.minor % 2 == 0 && value.patch % 2 == 0;
    let version_string = |value: Version| format!("{}.{}.{}", value.major, value.minor, value.patch);
    if release && !stable(compiled) {
        Err(error(
            "SDL3.validate_version",
            ErrorKind::IncompatibleVersion,
            &format!("compiled against prerelease {library} headers {}", version_string(compiled)),
        ))
    } else if !compatible_minor || linked.patch < compiled.patch {
        Err(error(
            "SDL3.validate_version",
            ErrorKind::IncompatibleVersion,
            &format!("linked {library} {} does not match the compiled ABI floor {}", version_string(linked), version_string(compiled)),
        ))
    } else if release && !stable(linked) {
        Err(error(
            "SDL3.validate_version",
            ErrorKind::IncompatibleVersion,
            &format!("linked {library} is a development release: {}", version_string(linked)),
        ))
    } else {
        Ok(())
    }
}

pub fn validate_version(release: bool, linked: Version) -> std::result::Result<(), Error> {
    validate_version_for("SDL", compiled_version(), release, linked)
}

pub fn check_version(release: bool) -> std::result::Result<(), Error> {
    validate_version(release, linked_version())
}

pub mod thread {
    pub fn is_initial_domain() -> bool {
        super::main_thread()
    }

    pub fn is_sdl_main_thread() -> bool {
        super::main_thread()
    }
}

// Dummy-driver unit tests simulate the guard; real native tests use the production guard
// from the process initial thread in the harness-free window_sdl3 target.
#[cfg(not(test))]
fn main_thread() -> bool {
    sys::is_main_thread()
}

#[cfg(test)]
fn main_thread() -> bool {
    tests::is_main()
}

pub mod init {
    use super::{Error, before_main, check_version, native_error, sys};

    /// Enters UIKit through SDL; call once from the native executable's main thread.
    #[cfg(target_os = "ios")]
    pub use sys::run_app;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Subsystem { Video, Events }

    fn bits(subsystems: &[Subsystem]) -> u32 {
        subsystems.iter().fold(0, |mask, subsystem| mask | match subsystem {
            Subsystem::Video => 1,
            Subsystem::Events => 2,
        })
    }

    /// Call once at native binary startup, before creating threads or SDL resources.
    /// Unrecoverable native faults still terminate the process; they are not diagnostics.
    pub fn configure_native_process() -> std::result::Result<(), Error> {
        const OPERATION: &str = "SDL3.Init.configure_native_process";
        before_main(OPERATION)?;
        sys::configure_fatal_errors();
        Ok(())
    }

    pub fn init(subsystems: &[Subsystem]) -> std::result::Result<(), Error> {
        const OPERATION: &str = "SDL3.Init.init";
        before_main(OPERATION)?;
        check_version(true)?;
        sys::clear_error();
        sys::init_subsystems(bits(subsystems)).map_err(|failure| native_error(OPERATION, failure))
    }

    pub fn quit_subsystems(subsystems: &[Subsystem]) -> std::result::Result<(), Error> {
        const OPERATION: &str = "SDL3.Init.quit_subsystems";
        before_main(OPERATION)?;
        sys::quit_subsystems(bits(subsystems));
        Ok(())
    }

}

pub mod hint {
    use super::{Error, before_main, native_error, sys};

    pub fn control_click_is_right_click(enabled: bool) -> std::result::Result<(), Error> {
        const OPERATION: &str = "SDL3.Hint.control_click_is_right_click";
        before_main(OPERATION)?;
        sys::clear_error();
        sys::set_control_click_right_click(enabled).map_err(|failure| native_error(OPERATION, failure))
    }

    /// Name of SDL's video-driver hint; setting it before `init` selects the driver (`"dummy"` is headless).
    pub const VIDEO_DRIVER: &str = "SDL_VIDEO_DRIVER";

    pub fn set(name: &str, value: &str) -> std::result::Result<(), Error> {
        const OPERATION: &str = "SDL3.Hint.set";
        before_main(OPERATION)?;
        sys::clear_error();
        sys::set_hint(name, value).map_err(|failure| native_error(OPERATION, failure))
    }

    pub fn mouse_relative_system_scale(enabled: bool) -> std::result::Result<(), Error> {
        const OPERATION: &str = "SDL3.Hint.mouse_relative_system_scale";
        before_main(OPERATION)?;
        sys::clear_error();
        sys::set_mouse_relative_system_scale(enabled).map_err(|failure| native_error(OPERATION, failure))
    }
}

pub mod window {
    use super::{Error, ErrorKind, Rc, RefCell, before_main, error, native_error, sys};
    use super::{DialogFilter, DialogKind};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Flag { Hidden, HighPixelDensity, Metal, NativeView }

    pub(super) struct State {
        pub(super) native: RefCell<Option<sys::Window>>,
    }

    pub struct Window {
        state: Rc<State>,
    }

    impl Window {
        pub fn create(title: &str, width: i32, height: i32, flags: &[Flag]) -> std::result::Result<Self, Error> {
            const OPERATION: &str = "SDL3.Window.create";
            if title.contains('\0') {
                return Err(error(OPERATION, ErrorKind::InvalidArgument, "window title contains a NUL byte"));
            }
            if width <= 0 || height <= 0 {
                return Err(error(OPERATION, ErrorKind::InvalidArgument, "window dimensions must be positive"));
            }
            before_main(OPERATION)?;
                sys::clear_error();
                let flags = flags.iter().map(|flag| match flag {
                    Flag::Hidden => sys::WindowFlag::Hidden,
                    Flag::HighPixelDensity => sys::WindowFlag::HighPixelDensity,
                    Flag::Metal | Flag::NativeView => sys::WindowFlag::Metal,
                }).collect::<Vec<_>>();
                let native = sys::Window::create(title, width, height, &flags)
                    .map_err(|failure| native_error(OPERATION, failure))?;
                Ok(Self { state: Rc::new(State { native: RefCell::new(Some(native)) }) })
        }

        fn native(&self, operation: &'static str) -> std::result::Result<std::cell::Ref<'_, sys::Window>, Error> {
            before_main(operation)?;
            std::cell::Ref::filter_map(self.state.native.borrow(), |native| native.as_ref())
                .map_err(|_| error(operation, ErrorKind::Destroyed, "window is destroyed"))
        }

        pub fn size(&self) -> std::result::Result<(i32, i32), Error> { self.native("SDL3.Window.size")?.size().map_err(|failure| native_error("SDL3.Window.size", failure)) }
        pub fn size_in_pixels(&self) -> std::result::Result<(i32, i32), Error> { self.native("SDL3.Window.size_in_pixels")?.size_in_pixels().map_err(|failure| native_error("SDL3.Window.size_in_pixels", failure)) }

        pub fn pixel_density(&self) -> std::result::Result<f32, Error> {
            let scale = self.native("SDL3.Window.pixel_density")?.pixel_density().map_err(|failure| native_error("SDL3.Window.pixel_density", failure))?;
            if scale.is_finite() && scale > 0.0 { Ok(scale) }
            else { Err(error("SDL3.Window.pixel_density", ErrorKind::SdlError, "SDL returned an invalid pixel density")) }
        }

        pub fn display_scale(&self) -> std::result::Result<f32, Error> {
            let scale = self.native("SDL3.Window.display_scale")?.display_scale().map_err(|failure| native_error("SDL3.Window.display_scale", failure))?;
            if scale.is_finite() && scale > 0.0 { Ok(scale) }
            else { Err(error("SDL3.Window.display_scale", ErrorKind::SdlError, "SDL returned an invalid display scale")) }
        }

        pub fn position(&self) -> std::result::Result<(i32, i32), Error> { self.native("SDL3.Window.position")?.position().map_err(|failure| native_error("SDL3.Window.position", failure)) }
        pub fn title(&self) -> std::result::Result<String, Error> { self.native("SDL3.Window.title")?.title().map_err(|failure| native_error("SDL3.Window.title", failure)) }
        pub fn center(&self) -> std::result::Result<(), Error> { self.native("SDL3.Window.center")?.center().map_err(|failure| native_error("SDL3.Window.center", failure)) }
        pub fn set_size(&self, width: i32, height: i32) -> std::result::Result<(), Error> {
            if width <= 0 || height <= 0 {
                return Err(error("SDL3.Window.set_size", ErrorKind::InvalidArgument,
                    "window dimensions must be positive"));
            }
            self.native("SDL3.Window.set_size")?.set_size(width, height).map_err(|failure| native_error("SDL3.Window.set_size", failure))
        }
        pub fn set_title(&self, title: &str) -> std::result::Result<(), Error> {
            self.native("SDL3.Window.set_title")?
                .set_title(title)
                .map_err(|failure| native_error("SDL3.Window.set_title", failure))
        }
        pub fn minimum_size(&self) -> std::result::Result<(i32, i32), Error> {
            self.native("SDL3.Window.minimum_size")?
                .minimum_size()
                .map_err(|failure| native_error("SDL3.Window.minimum_size", failure))
        }
        pub fn set_resizable(&self, enabled: bool) -> std::result::Result<(), Error> {
            self.native("SDL3.Window.set_resizable")?.set_resizable(enabled).map_err(|failure| native_error("SDL3.Window.set_resizable", failure))
        }
        /// The smallest content size a resize can reach, in window coordinates; (0, 0) lifts it.
        pub fn set_minimum_size(&self, width: i32, height: i32) -> std::result::Result<(), Error> {
            if width < 0 || height < 0 {
                return Err(error(
                    "SDL3.Window.set_minimum_size",
                    ErrorKind::InvalidArgument,
                    "a minimum window dimension cannot be negative",
                ));
            }
            self.native("SDL3.Window.set_minimum_size")?
                .set_minimum_size(width, height)
                .map_err(|failure| native_error("SDL3.Window.set_minimum_size", failure))
        }
        pub fn set_fullscreen(&self, enabled: bool) -> std::result::Result<(), Error> {
            self.native("SDL3.Window.set_fullscreen")?
                .set_fullscreen(enabled)
                .map_err(|failure| native_error("SDL3.Window.set_fullscreen", failure))
        }
        /// Whether the window is resizable, full screen or zoomed right now.
        pub fn mode(&self) -> std::result::Result<super::WindowMode, Error> { self.native("SDL3.Window.mode")?.mode().map_err(|failure| native_error("SDL3.Window.mode", failure)) }
        pub fn set_background(&self, red: f32, green: f32, blue: f32) -> std::result::Result<(), Error> {
            self.native("SDL3.Window.set_background")?.set_background(red, green, blue).map_err(|failure| native_error("SDL3.Window.set_background", failure))
        }
        pub fn set_relative_mouse(&self, enabled: bool) -> std::result::Result<(), Error> {
            self.native("SDL3.Window.set_relative_mouse")?.set_relative_mouse(enabled).map_err(|failure| native_error("SDL3.Window.set_relative_mouse", failure))
        }
        pub fn show(&self) -> std::result::Result<(), Error> { self.native("SDL3.Window.show")?.show().map_err(|failure| native_error("SDL3.Window.show", failure)) }
        pub fn raise_window(&self) -> std::result::Result<(), Error> { self.native("SDL3.Window.raise")?.raise().map_err(|failure| native_error("SDL3.Window.raise", failure)) }
        pub fn hide(&self) -> std::result::Result<(), Error> { self.native("SDL3.Window.hide")?.hide().map_err(|failure| native_error("SDL3.Window.hide", failure)) }
        pub fn restore(&self) -> std::result::Result<(), Error> { self.native("SDL3.Window.restore")?.restore().map_err(|failure| native_error("SDL3.Window.restore", failure)) }
        pub fn state(&self) -> std::result::Result<super::WindowState, Error> { self.native("SDL3.Window.state")?.state().map_err(|failure| native_error("SDL3.Window.state", failure)) }
        pub fn id(&self) -> std::result::Result<u32, Error> { self.native("SDL3.Window.id")?.id().map_err(|failure| native_error("SDL3.Window.id", failure)) }
        pub fn sync(&self) -> std::result::Result<(), Error> { self.native("SDL3.Window.sync")?.sync().map_err(|failure| native_error("SDL3.Window.sync", failure)) }
        pub fn start_text_input(&self) -> std::result::Result<(), Error> {
            self.native("SDL3.Text_input.start")?.start_text_input().map_err(|failure| native_error("SDL3.Text_input.start", failure))
        }
        pub fn start_text_input_with_options(&self, options: super::TextInputOptions) -> std::result::Result<(), Error> {
            self.native("SDL3.Text_input.start_with_options")?.start_text_input_with_options(options)
                .map_err(|failure|native_error("SDL3.Text_input.start_with_options",failure))
        }
        pub fn set_secure_keyboard(&self, secure: bool) -> std::result::Result<(), Error> {
            self.native("SDL3.Window.set_secure_keyboard")?.set_secure_keyboard(secure).map_err(|failure| native_error("SDL3.Window.set_secure_keyboard", failure))
        }
        pub fn stop_text_input(&self) -> std::result::Result<(), Error> {
            self.native("SDL3.Text_input.stop")?.stop_text_input().map_err(|failure| native_error("SDL3.Text_input.stop", failure))
        }
        pub fn clear_composition(&self) -> std::result::Result<(), Error> {
            self.native("SDL3.Text_input.clear_composition")?.clear_composition().map_err(|failure| native_error("SDL3.Text_input.clear_composition", failure))
        }
        pub fn clear_text_input_area(&self)->std::result::Result<(),Error> {
            self.native("SDL3.Text_input.clear_area")?.clear_text_input_area().map_err(|failure|native_error("SDL3.Text_input.clear_area",failure))
        }
        pub fn set_text_input_area(&self, area: super::Rect, cursor: i32) -> std::result::Result<(), Error> {
            if cursor < 0 {
                return Err(error("SDL3.Text_input.set_area", ErrorKind::InvalidArgument,
                    "text-input cursor offset must be non-negative"));
            }
            if area.width <= 0 || area.height <= 0 {
                return Err(error("SDL3.Text_input.set_area", ErrorKind::InvalidArgument,
                    "text-input area dimensions must be positive"));
            }
            self.native("SDL3.Text_input.set_area")?.set_text_input_area(area, cursor).map_err(|failure| native_error("SDL3.Text_input.set_area", failure))
        }

        pub fn destroy(&mut self) -> std::result::Result<(), Error> {
            const OPERATION: &str = "SDL3.Window.destroy";
            before_main(OPERATION)?;
                let mut native = self.state.native.borrow_mut();
                let Some(window) = native.as_mut() else { return Ok(()); };
                window.destroy().map_err(|failure| native_error(OPERATION, failure))?;
                drop(native.take());
                Ok(())
        }

        pub fn dialog_show(&self, kind: DialogKind, filters: &[DialogFilter], default_location: Option<&str>) -> std::result::Result<i32, Error> {
            const OPERATION: &str = "SDL3.Dialog.show";
            if filters.iter().any(|filter| filter.name.contains('\0') || filter.pattern.contains('\0'))
                || default_location.is_some_and(|location| location.contains('\0')) {
                return Err(error(OPERATION, ErrorKind::InvalidArgument, "a dialog filter or location contains a NUL byte"));
            }
            if filters.len() > 32 {
                return Err(error(OPERATION, ErrorKind::InvalidArgument, "too many dialog filters"));
            }
            if filters.iter().any(|filter| filter.name.is_empty() || filter.pattern.is_empty()) {
                return Err(error(OPERATION, ErrorKind::InvalidArgument, "a dialog filter needs a name and a pattern"));
            }
            self.native(OPERATION)?.show_dialog(kind, filters, default_location).map_err(|failure| native_error(OPERATION, failure))
        }

        pub(super) fn ownership_state(&self) -> Rc<State> { Rc::clone(&self.state) }
    }
}

pub use window::{Flag as WindowFlag, Window};

/// Safe wrappers over the SDL3_image and SDL3_mixer satellites.
#[cfg(feature = "image")]
pub mod image;
#[cfg(feature = "mixer")]
pub mod mixer;
#[cfg(feature = "test-util")]
#[doc(hidden)]
pub use sdl3_sys::test_util;

pub mod cursor {
    use super::{Error, ErrorKind, before_main, error, native_error, sys};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Shape { Default, Text, EwResize, NsResize, Pointer }

    pub struct Cursor { native: Option<sys::Cursor> }

    impl Cursor {
        pub fn create(shape: Shape) -> std::result::Result<Self, Error> {
            const OPERATION: &str = "SDL3.Cursor.create";
            before_main(OPERATION)?;
            let shape = match shape {
                Shape::Default => sys::CursorShape::Default,
                Shape::Text => sys::CursorShape::Text,
                Shape::EwResize => sys::CursorShape::EwResize,
                Shape::NsResize => sys::CursorShape::NsResize,
                Shape::Pointer => sys::CursorShape::Pointer,
            };
            sys::Cursor::create(shape).map(|native| Self { native: Some(native) })
                .map_err(|failure| native_error(OPERATION, failure))
        }

        pub fn set(&self) -> std::result::Result<(), Error> {
            const OPERATION: &str = "SDL3.Cursor.set";
            before_main(OPERATION)?;
            self.native.as_ref().ok_or_else(|| error(OPERATION, ErrorKind::Destroyed, "cursor is destroyed"))?
                .set().map_err(|failure| native_error(OPERATION, failure))
        }

        pub fn destroy(&mut self) -> std::result::Result<(), Error> {
            before_main("SDL3.Cursor.destroy")?;
            drop(self.native.take());
            Ok(())
        }
    }
}

pub use cursor::{Cursor, Shape as CursorShape};

pub mod metal_view {
    use super::{Error, AtomicU64, ErrorKind, NativeLayerToken, Ordering, Rc, before_main, error, native_error, sys};
    use super::window::Window;

    static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

    pub struct MetalView {
        native: Option<sys::MetalView>,
        parent: Rc<super::window::State>,
        generation: i64,
        layer: Option<NativeLayerToken>,
    }

    impl MetalView {
        pub fn create(window: &Window) -> std::result::Result<Self, Error> {
            const OPERATION: &str = "SDL3.Metal_view.create";
            before_main(OPERATION)?;
            let state = window.ownership_state();
            let native = {
                let parent = state.native.borrow();
                let parent = parent.as_ref().ok_or_else(|| error(OPERATION, ErrorKind::Destroyed, "parent window is destroyed"))?;
                sys::MetalView::create(parent).map_err(|failure| native_error(OPERATION, failure))?
            };
            Ok(Self {
                native: Some(native), parent: state,
                generation: NEXT_GENERATION.fetch_add(1, Ordering::Relaxed) as i64,
                layer: None,
            })
        }

        pub fn layer(&mut self) -> std::result::Result<NativeLayerToken, Error> {
            const OPERATION: &str = "SDL3.Metal_view.layer";
            before_main(OPERATION)?;
            if self.native.is_none() { return Err(error(OPERATION, ErrorKind::Destroyed, "Metal view is destroyed")); }
            if self.parent.native.borrow().is_none() {
                return Err(error(OPERATION, ErrorKind::Destroyed, "parent window is destroyed"));
            }
            if let Some(token) = &self.layer {
                if token.alive() { return Ok(token.clone()); }
            }
            let native = self.native.as_mut().ok_or_else(|| error(OPERATION, ErrorKind::Destroyed, "Metal view is destroyed"))?;
            let token = native.layer_token(self.generation).map_err(|failure| native_error(OPERATION, failure))?;
            let token = NativeLayerToken::from_sys(token);
            self.layer = Some(token.clone());
            Ok(token)
        }

        pub fn destroy(&mut self) -> std::result::Result<(), Error> {
            const OPERATION: &str = "SDL3.Metal_view.destroy";
            before_main(OPERATION)?;
            self.destroy_native();
            Ok(())
        }

        fn destroy_native(&mut self) {
            if self.native.is_none() { return; }
            if let Some(token) = self.layer.take() { token.invalidate(); }
            drop(self.native.take());
        }
    }

    impl Drop for MetalView {
        fn drop(&mut self) { self.destroy_native(); }
    }
}

pub use metal_view::MetalView;
pub type NativeView = MetalView;

pub mod clipboard {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub use sdl3_sys::clipboard_media as media;
    use super::{Error, ErrorKind, before_main, error, native_error, sys};

    pub fn set_text(text: &str) -> std::result::Result<(), Error> {
        const OPERATION: &str = "SDL3.Clipboard.set_text";
        if text.contains('\0') {
            return Err(error(OPERATION, ErrorKind::InvalidArgument, "clipboard text contains a NUL byte"));
        }
        before_main(OPERATION)?;
        sys::clear_error();
        sys::clipboard_set_text(text).map_err(|failure| native_error(OPERATION, failure))
    }

    pub fn get_text() -> std::result::Result<String, Error> {
        const OPERATION: &str = "SDL3.Clipboard.get_text";
        before_main(OPERATION)?;
        sys::clear_error();
        sys::clipboard_get_text().map_err(|failure| native_error(OPERATION, failure))
    }
}

pub mod text_input {
    use super::{Error, Rect, Window};

    pub fn start(window: &Window) -> std::result::Result<(), Error> { window.start_text_input() }
    pub fn start_with_options(window:&Window,options:super::TextInputOptions)->std::result::Result<(),Error> {window.start_text_input_with_options(options)}
    pub fn stop(window: &Window) -> std::result::Result<(), Error> { window.stop_text_input() }
    pub fn clear_composition(window: &Window) -> std::result::Result<(), Error> { window.clear_composition() }
    pub fn clear_area(window:&Window)->std::result::Result<(),Error> {window.clear_text_input_area()}
    pub fn set_area(window: &Window, area: Rect, cursor: i32) -> std::result::Result<(), Error> {
        window.set_text_input_area(area, cursor)
    }
}

pub mod dialog {
    use super::{DialogFilter, DialogKind, Error, Window};

    pub fn show(window: &Window, kind: DialogKind, filters: &[DialogFilter], default_location: Option<&str>) -> std::result::Result<i32, Error> {
        window.dialog_show(kind, filters, default_location)
    }
}

pub mod event {
    use super::{Error, Cell, Event, Rc, RefCell, before_main, sys};

    /// Wake a waiting host from any thread while its SDL events subsystem is alive.
    pub fn wake() -> bool { sys::wake() }

    thread_local! {
        static LIVE_RESIZE_CALLBACK: RefCell<Option<Rc<RefCell<Box<dyn FnMut(u32) -> std::result::Result<(), Error>>>>>> = const { RefCell::new(None) };
        static LIVE_RESIZE_FAILURE: RefCell<Option<Error>> = const { RefCell::new(None) };
        static IN_LIVE_RESIZE_CALLBACK: Cell<bool> = const { Cell::new(false) };
    }

    struct LiveResizeGuard;

    impl Drop for LiveResizeGuard {
        fn drop(&mut self) { IN_LIVE_RESIZE_CALLBACK.with(|active| active.set(false)); }
    }

    fn notify_live_resize(window: u32) {
        if IN_LIVE_RESIZE_CALLBACK.with(|active| active.replace(true)) { return; }
        let _guard = LiveResizeGuard;
        let callback = LIVE_RESIZE_CALLBACK.with(|handler| handler.borrow().clone());
        if let Some(callback) = callback {
            if let Ok(mut callback) = callback.try_borrow_mut() {
                if let Err(failure) = callback(window) {
                    LIVE_RESIZE_FAILURE.with(|slot| {
                        let mut slot = slot.borrow_mut();
                        if slot.is_none() { *slot = Some(failure); }
                    });
                }
            }
        }
    }

    extern "C" fn live_resize_trampoline(window: u32) { notify_live_resize(window); }

    fn take_live_resize_failure() -> std::result::Result<(), Error> {
        match LIVE_RESIZE_FAILURE.with(|failure| failure.borrow_mut().take()) {
            Some(failure) => Err(failure),
            None => Ok(()),
        }
    }

    /// One process callback (SDL's queue is per process), run inside the event pump on the initial thread
    /// with the SDL window id being resized (0: a synthetic event naming none); dispatch by that id.
    /// Redraw on the main thread while SDL pumps a window during a poll or wait.
    /// The callback receives SDL's window ID and can query the current window size.
    pub fn set_live_resize_callback(callback: Option<Box<dyn FnMut(u32) -> std::result::Result<(), Error>>>) -> std::result::Result<(), Error> {
        const OPERATION: &str = "SDL3.Event.set_live_resize_callback";
        before_main(OPERATION)?;
        let installed = callback.is_some();
        LIVE_RESIZE_CALLBACK.with(|current| {
            *current.borrow_mut() = callback.map(|callback| Rc::new(RefCell::new(callback)));
        });
        LIVE_RESIZE_FAILURE.with(|failure| drop(failure.borrow_mut().take()));
        let native_callback: Option<extern "C" fn(u32)> = if installed { Some(live_resize_trampoline) } else { None };
        sys::set_live_resize_callback(native_callback);
        Ok(())
    }
    fn is_size(event: &Event) -> bool {
        matches!(event, Event::Window(super::WindowChange::Resized(..) | super::WindowChange::PixelSizeChanged(..)))
    }

    fn same_size_kind(left: &Event, right: &Event) -> bool {
        matches!((left, right),
            (Event::Window(super::WindowChange::Resized(..)), Event::Window(super::WindowChange::Resized(..)))
            | (Event::Window(super::WindowChange::PixelSizeChanged(..)), Event::Window(super::WindowChange::PixelSizeChanged(..))))
    }

    /// An event with the SDL window id it names (0: none).
    pub type Routed = (u32, Event);

    fn flush(output: &mut Vec<Routed>, motion: &mut Option<Routed>, sizes: &mut [Option<Routed>; 2]) {
        if let Some(event) = motion.take() { output.push(event); }
        for size in sizes { if let Some(event) = size.take() { output.push(event); } }
    }

    // Samples merge only within one window: an event naming another window flushes them first.
    fn coalesce_event(routed: Routed, output: &mut Vec<Routed>, motion: &mut Option<Routed>, sizes: &mut [Option<Routed>; 2]) {
        let window = routed.0;
        let pending = motion.iter().chain(sizes.iter().flatten()).next().map(|(id, _)| *id);
        if pending.is_some_and(|id| id != window) {
            flush(output, motion, sizes);
        }
        match routed.1 {
            Event::MouseMotion { x, y, dx, dy } => {
                *motion = Some((window, match motion.take() {
                    Some((_, Event::MouseMotion { dx: old_dx, dy: old_dy, .. })) => Event::MouseMotion { x, y, dx: dx + old_dx, dy: dy + old_dy },
                    _ => Event::MouseMotion { x, y, dx, dy },
                }));
            }
            event if is_size(&event) => {
                let index = if sizes[0].as_ref().is_none_or(|old| same_size_kind(&old.1, &event)) { 0 } else { 1 };
                sizes[index] = Some((window, event));
            }
            event => {
                flush(output, motion, sizes);
                if let Event::Touch {device,finger,phase:super::TouchPhase::Moved,..}=&event
                    && matches!(output.last(),Some((w, Event::Touch {device:a,finger:b,phase:super::TouchPhase::Moved,..})) if *w==window && a==device && b==finger) {
                    *output.last_mut().unwrap()=(window, event);
                    return;
                }
                output.push((window, event));
            }
        }
    }

    pub fn poll_coalesced() -> std::result::Result<Vec<Routed>, Error> {
        const OPERATION: &str = "SDL3.Event.poll_coalesced";
        before_main(OPERATION)?;
        let mut events = Vec::new();
        poll_coalesced_into(&mut events)?;
        Ok(events)
    }

    /// Drains the process event queue: clears and reuses `events`, each with the SDL window id it names
    /// (0: none); pointer/key/resize/scroll events need no allocations once warm. Text, file-drop and
    /// dialog events still own their variable-length payloads. Discard output on error.
    pub fn poll_coalesced_into(events: &mut Vec<Routed>) -> std::result::Result<(), Error> {
        before_main("SDL3.Event.poll_coalesced_into")?;
        events.clear();
        let mut motion = None;
        let mut sizes = [None, None];
        loop {
            let event = sys::poll_event();
            take_live_resize_failure()?;
            match event {
                Some(event) => coalesce_event(event, events, &mut motion, &mut sizes),
                None => break,
            }
        }
        flush(events, &mut motion, &mut sizes);
        Ok(())
    }

    /// Call it before a poll or a wait, once the app has everything polled before. On macOS a key right after a press the app has not
    /// seen then stays with the system until the next call: the press may open a text field, and a key has text only with text input on.
    #[cfg(target_os = "macos")]
    pub fn presses_seen() -> std::result::Result<(), Error> {
        before_main("SDL3.Event.presses_seen")?;
        sys::presses_seen();
        Ok(())
    }

    pub fn wait(timeout_ms: i32) -> std::result::Result<bool, Error> {
        const OPERATION: &str = "SDL3.Event.wait";
        before_main(OPERATION)?;
        let ready = sys::wait_event_timeout(timeout_ms.max(0));
        take_live_resize_failure()?;
        Ok(ready)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use super::super::WindowChange;

        fn coalesce_routed(events: Vec<Routed>) -> Vec<Routed> {
            let mut output = Vec::new();
            let mut motion = None;
            let mut sizes = [None, None];
            for event in events { coalesce_event(event, &mut output, &mut motion, &mut sizes); }
            flush(&mut output, &mut motion, &mut sizes);
            output
        }

        fn coalesce(events: Vec<Event>) -> Vec<Event> {
            coalesce_routed(events.into_iter().map(|event| (1, event)).collect()).into_iter().map(|(_, event)| event).collect()
        }

        #[test]
        fn samples_coalesce_only_within_one_window() {
            let motion = |x: f64| Event::MouseMotion { x, y: 0.0, dx: 1.0, dy: 0.0 };
            let size = |w: i32| Event::Window(WindowChange::Resized(w, 1));
            let touch = |window: u32, x: f64| (window, Event::Touch { device: 1, finger: 1, phase: super::super::TouchPhase::Moved, x, y: 0.0, pressure: 1.0, seconds: 0.0 });
            let events = vec![(1, motion(1.0)), (1, motion(2.0)), (2, motion(3.0)), (2, size(4)), (1, size(5)), (1, size(6)), touch(1, 7.0), touch(2, 8.0), touch(2, 9.0)];
            assert_eq!(coalesce_routed(events), vec![
                (1, Event::MouseMotion { x: 2.0, y: 0.0, dx: 2.0, dy: 0.0 }),
                (2, motion(3.0)), (2, size(4)), (1, size(6)), touch(1, 7.0), touch(2, 9.0),
            ]);
        }

        #[test]
        fn only_adjacent_motion_for_the_same_finger_coalesces() {
            use super::super::TouchPhase::*;
            let touch=|device,finger,phase,x|Event::Touch {device,finger,phase,x,y:2.,pressure:0.375,seconds:x/120.};
            let events=vec![touch(u64::MAX,1,Began,0.),touch(u64::MAX,1,Moved,1.),
                touch(u64::MAX,1,Moved,2.),touch(u64::MAX,2,Moved,3.),
                touch(0,2,Moved,4.),touch(u64::MAX,1,Ended,5.),touch(u64::MAX,1,Cancelled,6.)];
            assert_eq!(coalesce(events.clone()),vec![events[0].clone(),events[2].clone(),
                events[3].clone(),events[4].clone(),events[5].clone(),events[6].clone()]);
        }

        #[test]
        fn motion_and_size_events_coalesce_without_reordering_other_events() {
            let events = [
                Event::MouseMotion { x: 1.0, y: 2.0, dx: 3.0, dy: 4.0 },
                Event::Window(WindowChange::Resized(10, 20)),
                Event::MouseMotion { x: 5.0, y: 6.0, dx: 7.0, dy: 8.0 },
                Event::Window(WindowChange::PixelSizeChanged(30, 40)),
                Event::Window(WindowChange::Resized(50, 60)),
                Event::Quit,
            ];
            assert_eq!(coalesce(events.to_vec()), vec![
                Event::MouseMotion { x: 5.0, y: 6.0, dx: 10.0, dy: 12.0 },
                Event::Window(WindowChange::Resized(50, 60)),
                Event::Window(WindowChange::PixelSizeChanged(30, 40)),
                Event::Quit,
            ]);
        }

        #[test]
        fn stable_event_flushes_pending_samples_before_it() {
            let events = [
                Event::MouseMotion { x: 1.0, y: 2.0, dx: 1.0, dy: 1.0 },
                Event::Quit,
                Event::MouseMotion { x: 3.0, y: 4.0, dx: 2.0, dy: 3.0 },
            ];
            assert_eq!(coalesce(events.to_vec()), vec![
                Event::MouseMotion { x: 1.0, y: 2.0, dx: 1.0, dy: 1.0 },
                Event::Quit,
                Event::MouseMotion { x: 3.0, y: 4.0, dx: 2.0, dy: 3.0 },
            ]);
        }

        #[test]
        fn reversed_resize_order_and_stable_boundaries_keep_every_event() {
            let events = vec![
                Event::Window(WindowChange::PixelSizeChanged(1, 2)),
                Event::Window(WindowChange::Resized(3, 4)),
                Event::Window(WindowChange::PixelSizeChanged(5, 6)),
                Event::Key { key: super::super::Key::Enter, scancode: 40, modifiers: 0, down: true, repeat: false },
                Event::Window(WindowChange::Resized(7, 8)),
                Event::MouseMotion { x: 1.0, y: 2.0, dx: 3.0, dy: 4.0 },
            ];
            let output = coalesce(events.clone());
            assert_eq!(output, vec![events[2].clone(), events[1].clone(), events[3].clone(), events[5].clone(), events[4].clone()]);
        }
    }
}

#[cfg(test)]
mod tests;
