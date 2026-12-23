//! A system bus that accepts and says nothing must not hold up a driver that asks it, and stays in the environment for others.
//! One test, alone in its process: it changes the environment.
#![cfg(target_os = "linux")]
use std::{ffi::c_void, os::unix::net::UnixListener, time::{Duration, Instant}};

unsafe extern "C" {
    fn dbus_bus_get_private(kind: i32, error: *mut c_void) -> *mut c_void;
}

#[test]
fn a_silent_system_bus_does_not_hold_up_a_driver() {
    let path = std::env::temp_dir().join(format!("pxui-quiet-bus-{}", std::process::id()));
    let _silent = UnixListener::bind(&path).unwrap();
    let address = format!("unix:path={}", path.display());
    // SAFETY: the only test of this process.
    unsafe {
        std::env::set_var("DBUS_SYSTEM_BUS_ADDRESS", &address);
        pxui_wayland::keep_drivers_off_the_bus();
    }
    let began = Instant::now();
    // SAFETY: 1 is DBUS_BUS_SYSTEM; no error is wanted.
    assert!(unsafe { dbus_bus_get_private(1, std::ptr::null_mut()) }.is_null());
    assert!(began.elapsed() < Duration::from_secs(5));
    assert_eq!(std::env::var("DBUS_SYSTEM_BUS_ADDRESS").unwrap(), address);
    std::fs::remove_file(path).unwrap();
}
