//! The system's preferences for a program without a window, such as a full-screen session: a window's come from `Platform`.
use std::io;

/// The system's reduced motion and appearance, followed without a window. Dropping it stops that.
pub struct Preferences(#[cfg(target_os = "linux")] pxui_wayland::Preferences, #[cfg(not(target_os = "linux"))] std::convert::Infallible);

#[cfg(target_os = "linux")]
impl Preferences {
    /// Follows the desktop portal on the session bus, which this may start: a program that sets the session's environment does so
    /// first. Returns at once; `wake` runs on another thread for each change, the portal's first answer included when it is not
    /// the default, and nothing runs in between. An error without a session bus. A portal that comes later is noticed, a closed
    /// session bus ends it.
    /// Allocates: to start the thread.
    /// Panics: never.
    ///
    /// ```
    /// if let Ok(preferences) = pxui_host::Preferences::open(Box::new(|| {})) { let _still = preferences.reduced_motion(); }
    /// ```
    pub fn open(wake: Box<dyn Fn() + Send>) -> io::Result<Preferences> { pxui_wayland::Preferences::open(wake).map(Preferences) }

    /// Whether the system asks for less motion: false until the portal answers and when it has no such setting.
    /// Allocates: never.
    /// Panics: never.
    pub fn reduced_motion(&self) -> bool { self.0.snapshot().1 }

    /// Light or dark: unknown until the portal answers and when the system has no preference.
    /// Allocates: never.
    /// Panics: never.
    pub fn appearance(&self) -> pxui::Appearance { crate::platform::appearance(self.0.snapshot().0) }
}

#[cfg(not(target_os = "linux"))]
impl Preferences {
    /// Not supported here, always an error of kind `Unsupported`: a window's `Platform` has the preferences.
    pub fn open(_wake: Box<dyn Fn() + Send>) -> io::Result<Preferences> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "preferences without a window are not supported on this system: use Platform"))
    }
    pub fn reduced_motion(&self) -> bool { match self.0 {} }
    pub fn appearance(&self) -> pxui::Appearance { match self.0 {} }
}
