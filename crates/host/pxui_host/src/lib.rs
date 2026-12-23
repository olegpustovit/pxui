//! Framework-owned window/GPU integration. UI calls use the public pxui API; platform backends stay here.
//!
//! Ownership is per surface. An SDL window uses one UI, platform, graphics and accessibility
//! bridge. On macOS an AppKit host can instead supply its own CAMetalLayer and input, without SDL.
//! On Linux a Wayland window owns Vulkan presentation and AT-SPI through the same public types.
//!
//! The UI, windows and frame encoding belong to the initial thread. The optional Metal warmup
//! opens the default device concurrently with AppKit setup without accessing its windows.
//!
//! File pickers use the types from this crate on all three platforms:
//! ```
//! # #[cfg(any(target_os = "linux", all(feature = "sdl", any(target_os = "macos", target_os = "ios"))))]
//! # {
//! use pxui_host::{DialogFilter, DialogKind};
//! let filter = DialogFilter { name: "Images".into(), pattern: "png;jpg".into() };
//! let kind = DialogKind::OpenFiles;
//! assert_eq!(filter.name, "Images");
//! assert_ne!(kind, DialogKind::OpenFolder);
//! # }
//! ```
mod events;
pub use events::Events;
pub use file_access_sys::{ClipboardMedia, FileSelection};
mod images;

/// GPU texture bytes attributable to one window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RendererMemory {
    /// Texel bytes in the allocated glyph atlas textures, excluding CPU copies.
    pub atlas_texture_bytes: u64,
    /// Retained offscreen colour targets. Metal reports allocated bytes and Vulkan reports texel bytes.
    pub retained_canvas_bytes: u64,
    /// Presentation texel bytes. Metal reports the configured pool capacity and Vulkan the current swapchain.
    pub drawable_bytes: u64,
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
#[cfg(feature = "sdl")]
mod platform;
#[cfg(any(target_os = "macos", target_os = "ios"))]
#[cfg(feature = "sdl")]
pub use platform::Platform;

#[cfg(target_os = "linux")]
mod platform;
#[cfg(target_os = "linux")]
pub use platform::Platform;

#[cfg(all(feature = "sdl", target_os = "macos"))]
mod accessibility;
#[cfg(all(feature = "sdl", target_os = "macos"))]
pub use accessibility::Accessibility;

#[cfg(target_os = "linux")]
#[path = "accessibility_linux.rs"]
mod accessibility;
#[cfg(target_os = "linux")]
pub use accessibility::Accessibility;

#[cfg(all(feature = "sdl", any(target_os = "macos", target_os = "ios")))]
pub use pxui_sdl::{DialogFilter, DialogKind, Waker, Window};
#[cfg(all(feature = "sdl", target_os = "macos"))]
pub use pxui_sdl::Chrome;
#[cfg(all(feature = "sdl", any(target_os = "macos", target_os = "ios")))]
mod file_dialogs;
#[cfg(all(feature = "sdl", any(target_os = "macos", target_os = "ios")))]
pub use file_dialogs::FileDialogs;

#[cfg(target_os = "linux")]
pub use pxui_wayland::{CursorShape, DialogFilter, DialogKind, Disk, DiskNews, Disks, FileDialogs, Notification, NotificationEnd, Notifications, Tray, TrayItem, TrayMenu, TrayRow, Waker, Window, keep_drivers_off_the_bus};

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod graphics;
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub use graphics::Graphics;
#[cfg(target_os = "macos")]
pub use graphics::{MetalSurface, MetalWarmup};

#[cfg(target_os = "linux")]
mod graphics_vulkan;
#[cfg(target_os = "linux")]
pub use graphics_vulkan::{CaptureId, CaptureLayer, CaptureReader, Drawn, Graphics, TargetId};
/// Opens the Vulkan device while the app opens its window and UI; [`Graphics`] then takes it. Keep it until then.
#[cfg(target_os = "linux")]
pub use ogpu_vulkan::backend::Warmup as VulkanWarmup;
#[cfg(target_os = "linux")]
mod surfaces;
#[cfg(target_os = "linux")]
mod video;
#[cfg(target_os = "linux")]
pub use surfaces::{BufferId, PictureId, Shown};
/// DRM formats, modifiers and buffer descriptions.
#[cfg(target_os = "linux")]
pub use ogpu_core::dmabuf::{self, Pixels};

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod window_tests;
#[cfg(all(test, target_os = "linux"))]
mod headless_tests;
#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
fn main() { window_tests::main(); }
#[cfg(all(test, not(any(target_os = "macos", target_os = "linux"))))]
fn main() {}
