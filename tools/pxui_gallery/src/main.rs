//! The PXUI kit gallery as a native window app.
#[path = "../../t/png.rs"]
#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
mod png;

#[cfg(target_os = "linux")]
mod run_linux;

#[cfg(not(target_os = "linux"))]
mod desktop;

#[cfg(target_os = "linux")]
fn main() { run_linux::run(); }

#[cfg(not(target_os = "linux"))]
fn main() { desktop::run(); }
