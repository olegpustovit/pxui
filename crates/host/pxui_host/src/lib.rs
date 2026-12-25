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
/// What a host's own text area takes (`Platform::set_text_area`).
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextKind {
    /// Text for a field or a terminal, through the input method.
    #[default]
    Text,
    /// A password: no input method, and on macOS Secure Keyboard Entry while this window is the key window of the active app.
    Secret,
    /// No field, such as a web page with nothing focused: keys give their characters, with no input method to take the page's
    /// single-key shortcuts or to offer accents on a held key. Not `None`: what a click focuses may take the next letter before
    /// the host has heard of it.
    Keys,
}
/// macOS Secure Keyboard Entry for a window the host did not open, such as an app's own `NSWindow`: what `apply` does for
/// the windows of this crate while a secret field has the focus. See `secure_input_sys`.
#[cfg(target_os = "macos")]
pub use secure_input_sys::hold as hold_secure_input;
mod images;

/// What a refusal of the GPU's is to the app: running out of memory or other room is told apart, as the call may succeed later.
#[cfg(any(target_os = "macos", target_os = "ios", target_os = "linux", windows))]
pub(crate) fn refused(otherwise: pxui::Error) -> impl FnOnce(ogpu_core::error::Error) -> pxui::Error {
    move |error| if error.kind == ogpu_core::error::ErrorKind::Capacity { pxui::Error::OutOfMemory } else { otherwise }
}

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

#[cfg(any(target_os = "linux", all(feature = "sdl", any(target_os = "macos", target_os = "ios"))))]
mod preferences;
#[cfg(any(target_os = "linux", all(feature = "sdl", any(target_os = "macos", target_os = "ios"))))]
pub use preferences::Preferences;

#[cfg(target_os = "linux")]
pub use pxui_wayland::{Awake, CursorShape, DialogFilter, DialogKind, Disk, DiskNews, Disks, FileDialogs, FoundDevice, Notification, NotificationEnd, Notifications, PairNumber, PairState, Pairing, Tray, TrayItem, TrayMenu, TrayRow, Waker, Window, keep_drivers_off_the_bus};

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod graphics;
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub use graphics::Graphics;
#[cfg(target_os = "macos")]
pub use graphics::{MetalSurface, MetalWarmup};

#[cfg(target_os = "linux")]
mod graphics_vulkan;
#[cfg(target_os = "linux")]
pub use graphics_vulkan::{CaptureId, CaptureLayer, CaptureReader, Drawn, Graphics, TargetId, VulkanWarmup};
/// Where [`VulkanWarmup`] keeps the compiled shaders for the next start; [`kept_shaders`] makes one.
#[cfg(target_os = "linux")]
pub use ogpu_vulkan::backend::Cache as KeptShaders;

/// Keeps PXUI's compiled shaders in `file`, whose folder must exist. Every program with the same version of PXUI's shaders can read
/// it, so `other` may name the file of another program: it is only read, and only when `file` has nothing for this GPU and driver.
#[cfg(target_os = "linux")]
pub fn kept_shaders(file: std::ffi::CString, other: Option<std::ffi::CString>) -> KeptShaders {
    const ALL: [&[u8]; 10] = [
        include_bytes!("../../../private/pxui_render/shaders/ui.vert.spv"), include_bytes!("../../../private/pxui_render/shaders/ui.frag.spv"),
        include_bytes!("../../../private/pxui_render/shaders/blur.vert.spv"), include_bytes!("../../../private/pxui_render/shaders/blur.frag.spv"),
        include_bytes!("../../../private/pxui_render/shaders/solid.vert.spv"), include_bytes!("../../../private/pxui_render/shaders/solid.frag.spv"),
        include_bytes!("../shaders/nv12.vert.spv"), include_bytes!("../shaders/nv12.frag.spv"),
        include_bytes!("../shaders/share.vert.spv"), include_bytes!("../shaders/share.frag.spv"),
    ];
    let mut shaders = 0xcbf2_9ce4_8422_2325u64;
    for word in ALL.iter().flat_map(|code| code.chunks(8)) {
        let mut bytes = [0; 8];
        bytes[..word.len()].copy_from_slice(word);
        // The high half goes back into the low one, which the next product alone would never change.
        shaders = (shaders ^ u64::from_le_bytes(bytes)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        shaders ^= shaders >> 32;
    }
    KeptShaders { file, other, shaders: shaders.max(1) }
}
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
