//! A chosen path with its original platform access capability. File I/O stays on the caller's worker.
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileSelection {
    path: PathBuf,
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    url: Option<std::sync::Arc<apple::Url>>,
}
/// Rich clipboard data admitted by a native host. It can move to a file or image worker.
pub enum ClipboardMedia {
    /// Original picker or clipboard URLs on Apple, or portal-exported paths on Wayland.
    Files(Vec<FileSelection>),
    /// The encoded image and its MIME type. Decoding belongs on the worker.
    Image { mime: &'static str, bytes: Vec<u8> },
}

/// Maximum encoded clipboard image size, in bytes.
pub const MAX_CLIPBOARD_IMAGE: usize = 20 * 1024 * 1024;

impl FileSelection {
    pub fn path(&self) -> &Path {
        &self.path
    }
    /// Reads a regular file using the original URL's access scope, up to `limit` bytes.
    /// Call on the file worker. A file larger than the limit fails without returning partial data.
    pub fn read_bytes(&self, limit: u64) -> std::io::Result<Vec<u8>> {
        use std::io::{Error, ErrorKind, Read};
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        let _scope = self.url.as_ref().and_then(apple::Url::access);
        let file = std::fs::File::open(&self.path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() { return Err(Error::new(ErrorKind::InvalidInput, "expected a regular file")); }
        if metadata.len() > limit { return Err(Error::new(ErrorKind::FileTooLarge, "selected file exceeds its limit")); }
        let mut bytes = Vec::new();
        file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > limit { return Err(Error::new(ErrorKind::FileTooLarge, "selected file exceeds its limit")); }
        Ok(bytes)
    }

    /// None for a plain path; Some creates a bookmark from the exact URL delivered by the picker.
    /// May contact the file provider. Call on the file worker, never while building a UI frame.
    pub fn bookmark(&self) -> std::io::Result<Option<Vec<u8>>> {
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        if let Some(url) = &self.url {
            return url.bookmark().map(Some);
        }
        Ok(None)
    }
}
impl From<PathBuf> for FileSelection {
    fn from(path: PathBuf) -> Self {
        Self {
            path,
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            url: None,
        }
    }
}
impl From<String> for FileSelection {
    fn from(path: String) -> Self {
        PathBuf::from(path).into()
    }
}
impl From<&str> for FileSelection {
    fn from(path: &str) -> Self {
        PathBuf::from(path).into()
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod apple;

/// Takes one retained NSArray<NSURL *> from a native picker, including ownership on failure.
/// # Safety
/// `raw` must be a live +1 retained NSArray containing the original picker NSURL objects.
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub unsafe fn take_apple_selection(
    raw: *mut std::ffi::c_void,
) -> std::io::Result<Vec<FileSelection>> {
    unsafe { apple::take(raw) }
}

#[cfg(all(feature = "test-util", any(target_os = "ios", target_os = "macos")))]
pub mod test_util {
    use super::FileSelection;
    use std::{
        ffi::{CString, c_char, c_void},
        io,
        path::Path,
    };
    unsafe extern "C" {
        fn pxui_selection_test_batch(path: *const c_char, identity: *mut usize) -> *mut c_void;
        fn pxui_selection_test_status(calls: *mut u32, starts: *mut u32, stops: *mut u32) -> usize;
    }
    pub fn selection(path: &Path) -> io::Result<(FileSelection, usize)> {
        let path = CString::new(path.as_os_str().as_encoded_bytes()).map_err(io::Error::other)?;
        let mut identity = 0;
        let raw = unsafe { pxui_selection_test_batch(path.as_ptr(), &mut identity) };
        let mut files = unsafe { super::take_apple_selection(raw) }?;
        Ok((files.remove(0), identity))
    }
    pub fn status() -> (usize, u32, u32, u32) {
        let (mut calls, mut starts, mut stops) = (0, 0, 0);
        let identity = unsafe { pxui_selection_test_status(&mut calls, &mut starts, &mut stops) };
        (identity, calls, starts, stops)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(all(feature = "test-util", any(target_os = "ios", target_os = "macos")))]
    #[test]
    fn original_url_survives_callback_batch_and_creates_bookmarks_on_the_worker() {
        let path = std::env::temp_dir().join(format!("pxui-selection-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        let (selected, identity) = test_util::selection(&path).unwrap();
        assert_eq!(selected.path(), path);
        let clone = selected.clone();
        let data = std::thread::spawn(move || selected.bookmark().unwrap().unwrap())
            .join()
            .unwrap();
        assert!(!data.is_empty());
        let (seen, calls, starts, stops) = test_util::status();
        assert_eq!(
            seen, identity,
            "bookmark creation must use the original selected NSURL"
        );
        assert_eq!(calls, 1);
        assert_eq!(starts, stops);
        assert_eq!(clone.path(), path);
        drop(clone);
        std::fs::remove_dir_all(path).unwrap();
    }
    #[test]
    fn file_reads_obey_the_byte_limit() {
        let path = std::env::temp_dir().join(format!("pxui-file-limit-{}", std::process::id()));
        std::fs::write(&path, b"sample").unwrap();
        let selected = FileSelection::from(path.clone());
        assert_eq!(selected.read_bytes(6).unwrap(), b"sample");
        assert_eq!(selected.read_bytes(5).unwrap_err().kind(), std::io::ErrorKind::FileTooLarge);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn plain_paths_do_not_claim_native_permissions_and_cloning_keeps_both_paths() {
        let selected = FileSelection::from("/tmp/music");
        assert!(selected.bookmark().unwrap().is_none());
        let clone = selected.clone();
        drop(selected);
        assert_eq!(clone.path(), Path::new("/tmp/music"));
    }
}
