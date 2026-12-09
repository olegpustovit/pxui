//! Framework-owned window/GPU integration. UI calls use the public pxui API; platform backends stay here.
//!
//! Ownership is per surface. An SDL window uses one UI, platform, graphics and accessibility
//! bridge. On macOS an AppKit host can instead supply its own CAMetalLayer and input, without SDL.
//!
//! The UI, windows and frame encoding belong to the initial thread. The optional Metal warmup
//! opens the default device concurrently with AppKit setup without accessing its windows.
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod events;
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub use events::Events;
#[cfg(all(feature = "sdl", any(target_os = "macos", target_os = "ios")))]
mod platform;
#[cfg(all(feature = "sdl", any(target_os = "macos", target_os = "ios")))]
pub use platform::Platform;
#[cfg(all(feature = "sdl", target_os = "macos"))]
pub use pxui_sdl::Chrome;
#[cfg(all(feature = "sdl", target_os = "macos"))]
mod accessibility;
#[cfg(all(feature = "sdl", target_os = "macos"))]
pub use accessibility::Accessibility;
#[cfg(all(feature = "sdl", any(target_os = "macos", target_os = "ios")))]
pub use pxui_sdl::Window;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod graphics;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod images;
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub use graphics::Graphics;
#[cfg(target_os = "macos")]
pub use graphics::{MetalSurface, MetalWarmup};

#[cfg(all(test, feature = "sdl"))]
mod window_tests;
#[cfg(all(test, feature = "sdl"))]
fn main() { window_tests::main(); }
#[cfg(all(test, not(feature = "sdl")))]
fn main() {}
