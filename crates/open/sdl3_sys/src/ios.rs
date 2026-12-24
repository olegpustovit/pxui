//! Scoped UIKit loop callbacks. Native calls stop before the borrowed callback can leave scope.
use native_layer_token_sys::portable::Token;
use std::{ffi::c_void, ptr};

#[cfg(feature = "test-util")]
pub fn test_nested_wake() -> bool {
    unsafe extern "C" {
        fn pxui_sdl3_ios_test_nested_wake() -> i32;
    }
    unsafe { pxui_sdl3_ios_test_nested_wake() != 0 }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Signal {
    Initialize,
    Frame,
    Paused,
    Resumed,
    LowMemory,
    Finish,
    /// An inactive app may service controls and workers here; drawing must stay paused.
    Control,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Step {
    window: u32,
    action: i32,
    delay: f64,
    surface: *mut c_void,
    hz: u32,
}
impl Step {
    pub fn initialize(window: u32, layer: &Token) -> Self {
        Self {
            window,
            surface: layer.borrow_raw(layer.owner_id(), layer.generation()).map_or(ptr::null_mut(), |pointer| pointer.as_ptr()),
            ..Self::next()
        }
    }
    pub fn next() -> Self {
        Self {
            window: 0,
            action: 0,
            delay: 0.0,
            surface: ptr::null_mut(),
            hz: 0,
        }
    }
    pub fn wait(delay: f64) -> Self {
        Self {
            action: 1,
            delay,
            ..Self::next()
        }
    }
    pub fn rate(mut self, hz: u32) -> Self {
        self.hz = hz;
        self
    }
    pub fn exit(success: bool) -> Self {
        Self {
            action: if success { 2 } else { 3 },
            ..Self::next()
        }
    }
}

unsafe extern "C" {
    fn pxui_sdl3_run_ios(
        callback: extern "C" fn(*mut c_void, i32, f64) -> Step,
        user: *mut c_void,
    ) -> i32;
    fn pxui_sdl3_ios_set_navigation(enabled: u32);
    fn pxui_sdl3_ios_take_navigation() -> u32;
    fn pxui_sdl3_ios_set_edit_menu(window: u32, flags: u32, serial: u32, x: f32, y: f32, w: f32, h: f32);
    fn pxui_sdl3_ios_take_edit_command(window: u32, text: *mut *mut std::ffi::c_char) -> u32;
}

/// Pending UIKit navigation requests for the active iOS loop.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Navigation {
    pub scroll_to_top: bool,
    pub edge_back: bool,
}

/// Enables the status bar tap and left-edge back swipe for the current page.
/// Call on the iOS loop thread after the app displays the page.
pub fn set_navigation(enabled: Navigation) {
    unsafe { pxui_sdl3_ios_set_navigation(u32::from(enabled.scroll_to_top) | (u32::from(enabled.edge_back) << 1)) }
}

/// Drains the UIKit navigation requests. Each enabled gesture wakes the iOS loop.
/// Call on the iOS loop thread.
pub fn take_navigation() -> Navigation {
    let pending = unsafe { pxui_sdl3_ios_take_navigation() };
    Navigation { scroll_to_top: pending & 1 != 0, edge_back: pending & 2 != 0 }
}

/// A command the user chose in the system edit menu. Paste carries the pasteboard's text, read inside the user's action.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EditCommand { Cut, Copy, Paste(String), Select, SelectAll }

/// Shows the system edit menu around `rect` (SDL window coordinates) with the entries of `flags`, or dismisses it when they are 0.
/// It is shown again when the flags or the serial change and follows the rectangle otherwise. Call after every frame on the iOS loop thread.
pub fn set_edit_menu(window: u32, flags: u8, serial: u8, [x, y, w, h]: [f32; 4]) {
    unsafe { pxui_sdl3_ios_set_edit_menu(window, flags.into(), serial.into(), x, y, w, h) }
}

/// Drains the chosen edit command. Choosing one wakes the iOS loop. Call on the iOS loop thread.
pub fn take_edit_command(window: u32) -> Option<EditCommand> {
    let mut text = ptr::null_mut();
    match unsafe { pxui_sdl3_ios_take_edit_command(window, &mut text) } {
        1 => Some(EditCommand::Cut),
        2 => Some(EditCommand::Copy),
        // SAFETY: the bridge hands over an SDL_free allocation, copied and freed here.
        3 => unsafe { super::owned_string(text) }.map(EditCommand::Paste),
        4 => Some(EditCommand::Select),
        5 => Some(EditCommand::SelectAll),
        _ => None,
    }
}

/// A callback panic aborts at the C boundary; it cannot unwind through UIKit.
pub fn run(callback: &mut dyn FnMut(Signal, f64) -> Step) -> i32 {
    extern "C" fn invoke(user: *mut c_void, signal: i32, lead: f64) -> Step {
        let signal = match signal {
            0 => Signal::Initialize,
            1 => Signal::Frame,
            2 => Signal::Paused,
            3 => Signal::Resumed,
            4 => Signal::LowMemory,
            5 => Signal::Finish,
            6 => Signal::Control,
            _ => return Step::exit(false),
        };
        // The native loop calls only on main and unregisters all sources before returning.
        let callback = unsafe { &mut *user.cast::<&mut dyn FnMut(Signal, f64) -> Step>() };
        callback(signal, lead)
    }
    let mut callback = callback;
    // UIKit owns the nested run loop; this stack slot stays live until SDL_RunApp returns.
    unsafe {
        pxui_sdl3_run_ios(
            invoke,
            (&mut callback as *mut &mut dyn FnMut(Signal, f64) -> Step).cast(),
        )
    }
}

/// Geometry is in SDL window coordinates; timestamps use the native monotonic clock.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Environment {
    pub safe_area: [f32; 4],
    pub keyboard_frame: [f32; 4],
    pub keyboard_from: [f32; 4],
    pub keyboard_started: f64,
    pub keyboard_duration: f64,
    pub timestamp: f64,
    pub keyboard_curve: u32,
    pub keyboard_visible: u32,
    pub keyboard_current: [f32; 4],
    pub keyboard_flags: u32,
}
unsafe extern "C" {
    fn pxui_sdl3_ios_environment(window: u32, out: *mut Environment) -> i32;
}
pub fn environment(window: u32) -> Result<Environment, super::Error> {
    let mut out = Environment::default();
    if unsafe { pxui_sdl3_ios_environment(window, &mut out) } != 1 {
        return Err(super::sdl_error(
            super::ErrorKind::Sdl,
            "could not read the iOS environment",
        ));
    }
    Ok(out)
}
