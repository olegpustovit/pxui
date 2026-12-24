//! macOS Secure Keyboard Entry, held for the window with a secret field: it keeps other programs from reading what is typed, and while
//! it is on their global shortcuts stop working, so it is on only while that window is the key window of the active app. It goes off as
//! the window loses the keyboard, the app stops being active, the window closes or the app quits; macOS drops it when the process ends.
//! For `pxui_sdl`'s windows and for a window that a host makes itself. Empty on other systems.

#[cfg(target_os = "macos")]
use std::ffi::c_void;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn pxui_secure_input_hold(window: *mut c_void, secret: bool);
}

/// Says whether `window`'s focused field is a secret one. Say false before the window goes. A call off the main thread does nothing.
///
/// # Safety
/// `window` is null or a live `NSWindow`.
#[cfg(target_os = "macos")]
pub unsafe fn hold(window: *mut c_void, secret: bool) {
    // SAFETY: the caller says the window is live; the module keeps a weak reference to it.
    unsafe { pxui_secure_input_hold(window, secret) }
}

/// For tests: the login's switch is counted rather than turned.
#[cfg(all(target_os = "macos", feature = "test-util"))]
pub mod test_util {
    unsafe extern "C" {
        fn pxui_secure_input_test_state(ons: *mut i32, offs: *mut i32) -> bool;
        fn pxui_secure_input_test_app_active(active: bool);
        fn pxui_secure_input_test_refuse(times: i32);
    }

    /// Whether Secure Keyboard Entry would be on, and how often it has been turned on and off. From the first call on it is only
    /// counted; call it on the main thread, after the app has its `NSApplication` and before the first secret field of a test.
    pub fn keyboard() -> (bool, i32, i32) {
        let (mut ons, mut offs) = (0, 0);
        // SAFETY: both pointers are live for the call.
        let on = unsafe { pxui_secure_input_test_state(&mut ons, &mut offs) };
        (on, ons, offs)
    }

    /// The next `times` calls that would turn it on fail.
    pub fn refuse(times: i32) {
        // SAFETY: sets one counter.
        unsafe { pxui_secure_input_test_refuse(times) }
    }

    /// Says that the app became active, or stopped being it, without touching the desktop's.
    pub fn app_active(active: bool) {
        // SAFETY: posts one AppKit notification.
        unsafe { pxui_secure_input_test_app_active(active) }
    }
}
