use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::io::{self, Seek, SeekFrom, Write};

mod ffi {
    use super::{c_char, c_int, c_void};
    unsafe extern "C" {
        pub fn pxui_img_get_error() -> *const c_char;
        pub fn pxui_img_free(pointer: *mut c_void);
        pub fn pxui_image_version() -> c_int;
        pub fn pxui_image_compiled_version() -> c_int;
        pub fn pxui_image_encode_jpeg(
            rgba: *mut u8, width: c_int, height: c_int, quality: c_int, context: *mut c_void,
            write: unsafe extern "C" fn(*mut c_void, *const c_void, usize) -> bool,
            seek: unsafe extern "C" fn(*mut c_void, i64, c_int) -> i64,
        ) -> bool;
        pub fn pxui_image_decode(
            data: *const c_void, length: usize, kind: *const c_char,
            width: *mut c_int, height: *mut c_int, pixels: *mut *mut u8,
        ) -> bool;
    }
}

fn last_error(fallback: &str) -> String {
    // SAFETY: SDL_GetError returns a borrowed, NUL-terminated thread-local string.
    let pointer = unsafe { ffi::pxui_img_get_error() };
    if pointer.is_null() {
        return fallback.to_owned();
    }
    // SAFETY: non-null SDL error text is NUL-terminated and valid until the next SDL call.
    let message = unsafe { CStr::from_ptr(pointer) }.to_string_lossy().into_owned();
    if message.is_empty() { fallback.to_owned() } else { message }
}

pub fn linked_version() -> i32 {
    // SAFETY: pure version query.
    unsafe { ffi::pxui_image_version() }
}

pub fn compiled_version() -> i32 {
    // SAFETY: returns the header version macro.
    unsafe { ffi::pxui_image_compiled_version() }
}

/// Decodes `bytes` to tightly packed RGBA8 `(width, height, pixels)`; `kind` forces a decoder.
pub fn decode(bytes: &[u8], kind: Option<&str>) -> Result<(i32, i32, Vec<u8>), String> {
    let kind = match kind {
        Some(kind) => Some(CString::new(kind).map_err(|_| "image kind contains a NUL byte".to_owned())?),
        None => None,
    };
    let (mut width, mut height, mut pixels): (c_int, c_int, *mut u8) = (0, 0, std::ptr::null_mut());
    // SAFETY: `bytes` and `kind` outlive the call; the bridge copies the decoded surface into an
    // SDL_malloc allocation of exactly width * height * 4 bytes, which is copied out and freed below.
    let ok = unsafe {
        ffi::pxui_image_decode(
            bytes.as_ptr().cast(),
            bytes.len(),
            kind.as_ref().map_or(std::ptr::null(), |kind| kind.as_ptr()),
            &mut width,
            &mut height,
            &mut pixels,
        )
    };
    if !ok {
        return Err(last_error("image decode failed"));
    }
    let length = width as usize * height as usize * 4;
    // SAFETY: success guarantees `pixels` points at `length` initialized bytes.
    let copy = unsafe { std::slice::from_raw_parts(pixels, length) }.to_vec();
    // SAFETY: the buffer was allocated with SDL_malloc by the bridge.
    unsafe { ffi::pxui_img_free(pixels.cast()) };
    Ok((width, height, copy))
}

struct JpegFile {
    file: std::fs::File,
    error: Option<io::Error>,
}

unsafe extern "C" fn jpeg_write(context: *mut c_void, bytes: *const c_void, length: usize) -> bool {
    // SAFETY: the encoder invokes this synchronously with a live JpegFile and a readable SDL buffer.
    let output = unsafe { &mut *context.cast::<JpegFile>() };
    let bytes = unsafe { std::slice::from_raw_parts(bytes.cast::<u8>(), length) };
    match output.file.write_all(bytes) {
        Ok(()) => true,
        Err(error) => { output.error = Some(error); false }
    }
}

unsafe extern "C" fn jpeg_seek(context: *mut c_void, offset: i64, mode: c_int) -> i64 {
    // SAFETY: the encoder invokes this synchronously with a live JpegFile.
    let output = unsafe { &mut *context.cast::<JpegFile>() };
    let from = match mode {
        0 if offset >= 0 => SeekFrom::Start(offset as u64),
        1 => SeekFrom::Current(offset),
        2 => SeekFrom::End(offset),
        _ => return -1,
    };
    match output.file.seek(from) {
        Ok(position) => i64::try_from(position).unwrap_or(-1),
        Err(error) => { output.error = Some(error); -1 }
    }
}

/// Encode tightly packed RGBA8 into a checked JPEG file stream. SDL consumes the pixels during the call.
pub fn save_jpeg(path: &str, rgba: &mut [u8], width: i32, height: i32, quality: i32) -> Result<(), String> {
    let extent = usize::try_from(width).ok().zip(usize::try_from(height).ok());
    if extent.and_then(|(w,h)| w.checked_mul(h)).and_then(|pixels| pixels.checked_mul(4)) != Some(rgba.len())
        || width <= 0 || height <= 0 || !(1..=100).contains(&quality) {
        return Err("Invalid JPEG dimensions, pixel count or quality".into());
    }
    let file = std::fs::File::create(path).map_err(|error| error.to_string())?;
    let mut output = JpegFile { file, error: None };
    // SAFETY: the RGBA buffer and output live through the synchronous encode and its callbacks.
    let saved = unsafe { ffi::pxui_image_encode_jpeg(
        rgba.as_mut_ptr(), width, height, quality, (&mut output as *mut JpegFile).cast(), jpeg_write, jpeg_seek,
    ) };
    if let Some(error) = output.error { return Err(error.to_string()); }
    if !saved { return Err(last_error("JPEG encode failed")); }
    // A fallback codec can rewind and write a shorter image.
    let end = output.file.stream_position().map_err(|error| error.to_string())?;
    output.file.set_len(end).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn jpeg_rejects_output_stream_failure() {
        use super::{c_int, c_void, ffi};
        unsafe extern "C" fn reject(_: *mut c_void, _: *const c_void, _: usize) -> bool { false }
        unsafe extern "C" fn position(_: *mut c_void, _: i64, _: c_int) -> i64 { 0 }
        let mut pixels = [0; 8 * 8 * 4];
        // SAFETY: the callbacks ignore their context, and the surface borrows a full RGBA8 buffer.
        let saved = unsafe { ffi::pxui_image_encode_jpeg(
            pixels.as_mut_ptr(), 8, 8, 95, std::ptr::null_mut(), reject, position,
        ) };
        assert!(!saved, "a JPEG with no successful writes cannot be published");
    }
}
