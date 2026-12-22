//! From a foreground text VT, run with --console. Without arguments only exercise the render node.
#[cfg(target_os = "linux")]
#[path = "modetest/linux.rs"]
mod linux;
#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    linux::run()
}
#[cfg(not(target_os = "linux"))]
fn main() {}
