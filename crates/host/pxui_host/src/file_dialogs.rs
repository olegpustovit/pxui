//! The Apple side of the file dialogs without a window, which only Linux has.
use crate::{DialogFilter, DialogKind};
use std::convert::Infallible;
use std::io;

/// File dialogs without a window. Not supported here: a dialog belongs to a window, `Window::show_dialog`.
pub struct FileDialogs(Infallible);

impl FileDialogs {
    /// Always an error of kind `Unsupported`.
    pub fn serve(_address: Option<&str>, _wake: Box<dyn Fn() + Send>) -> io::Result<FileDialogs> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "file dialogs without a window are not supported on this system: use Window::show_dialog"))
    }
    pub fn show(&self, _filters: &[DialogFilter], _default_location: Option<&str>, _kind: DialogKind) -> Result<i64, String> { match self.0 {} }
    pub fn take(&self) -> Option<(i64, Result<Vec<String>, String>)> { match self.0 {} }
}
