use std::rc::Rc;
use ogpu_core::backend::{self, Device, NativeTexture, Texture};
use pxui_core::ui::{Fit, Image as CoreImage};
use pxui_types::{ffi::PxuiSizeDesc, geom::Rgba, PxuiBox, Str};
use crate::{node::size, state::{checked, finite, to_abi_box}};

#[derive(Clone, Copy)]
struct ForeignImage(pxui_types::Image);

fn fit(value: u32) -> Option<Fit> {
    Some(match value { 0 => Fit::Fill, 1 => Fit::Contain, 2 => Fit::Cover, 3 => Fit::None, _ => return None })
}

/// The engine's image for a caller's descriptor (checked; `None` when invalid), one identity per native image.
pub(crate) fn core_image(raw: pxui_types::Image, handles: &mut Handles) -> Option<CoreImage> { image(raw, handles) }

/// The caller's descriptor behind an image `core_image` made.
pub(crate) fn raw_image(image: &CoreImage) -> Option<pxui_types::Image> { image.handle.downcast_ref::<ForeignImage>().map(|f| f.0) }

fn image(raw: pxui_types::Image, handles: &mut Handles) -> Option<CoreImage> {
    if !valid(raw) { return None; }
    Some(CoreImage { handle: handles.get(raw), width: i64::from(raw.width), height: i64::from(raw.height), alpha: alpha(raw.format) })
}

fn alpha(format: u32) -> u8 {
    use pxui_types::{draw::flags::image, Image};
    if format & Image::FORMAT_OPAQUE != 0 { image::OPAQUE } else if format & Image::FORMAT_PREMULTIPLIED != 0 { image::PREMULTIPLIED } else { 0 }
}

pub(crate) fn valid(raw: pxui_types::Image) -> bool { raw.valid() }

struct Handle { value: Rc<dyn std::any::Any>, used: u64 }
/// One `Ui`'s native-image identities (`Shared::images`): bounded to `HANDLES_KEPT` entries, whatever their size (they own no
/// pixels); a miss that overflows evicts the least recently used by a scan of at most `HANDLES_KEPT` entries.
pub(crate) struct Handles { entries: std::collections::HashMap<TextureKey, Handle>, clock: u64 }
const HANDLES_KEPT: usize = 1024;
impl Handles {
    pub(crate) fn new() -> Self { Self { entries: std::collections::HashMap::with_capacity(HANDLES_KEPT), clock:0 } }
    pub(crate) fn get(&mut self, raw: pxui_types::Image) -> Rc<dyn std::any::Any> {
        let key=image_key(&raw);
        self.clock=self.clock.wrapping_add(1);
        if let Some(handle)=self.entries.get_mut(&key) { handle.used=self.clock; return Rc::clone(&handle.value); }
        while self.entries.len()>=HANDLES_KEPT {
            let key=*self.entries.iter().min_by_key(|(_,handle)|handle.used).unwrap().0;
            self.remove(&key);
        }
        let value: Rc<dyn std::any::Any>=Rc::new(ForeignImage(raw));
        self.entries.insert(key,Handle { value:Rc::clone(&value), used:self.clock });
        value
    }
    pub(crate) fn remove(&mut self,key:&TextureKey) {
        self.entries.remove(key);
    }
}
// Stable identities avoid extra segments and wrappers when a warmed gallery scrolls back into view.

/// A native image's identity includes both handles, extent and format.
pub(crate) type TextureKey = (usize, usize, u32, u32, u32);

pub(crate) fn image_key(raw: &pxui_types::Image) -> TextureKey {
    (raw.vk_image_view as usize, raw.mtl_texture as usize, raw.width, raw.height, raw.format)
}

/// The host's handle of an image, whatever its size or format: what `pxui_renderer_redirect_image` keys on.
pub(crate) type HandleKey = (usize, usize);

pub(crate) fn handle_key(raw: &pxui_types::Image) -> HandleKey { (raw.vk_image_view as usize, raw.mtl_texture as usize) }

/// The texture of an image; `None` if that was another device's, such as one that has closed since the Ui drew.
pub(crate) fn adopt_texture(device: &Device, image: &CoreImage) -> Result<Option<Texture>, ()> {
    let raw = image.handle.downcast_ref::<ForeignImage>().ok_or(())?.0;
    match backend::wrap_texture(device, NativeTexture {
        size: core::mem::size_of::<NativeTexture>() as u32,
        vk_image_view: raw.vk_image_view,
        mtl_texture: raw.mtl_texture,
        width: raw.width,
        height: raw.height,
        format: raw.texel_format(),
    }) {
        Ok(texture) => Ok(Some(texture)),
        Err(error) if error.kind == ogpu_core::error::ErrorKind::CrossDevice => Ok(None),
        Err(_) => Err(()),
    }
}

#[cfg(test)]
mod tests {
    /// The image calls validate everything before they touch the native-image table. `pxui_ui_image`: a short record (read
    /// after its `size`), an invalid descriptor, an unknown fit or size kind and a NaN size are refused with PXUI_ERR_ARGUMENT and
    /// register nothing; a valid call is keyed by its key, not by its name (`##`/`###` in a name are ordinary text).
    /// `pxui_paint_image` under a live painter: a short record, an invalid descriptor, an unknown fit and a NaN rectangle are
    /// refused and register nothing, a valid call registers one native image; with a null painter it is refused.
    #[test]
    fn image_and_checked_paint_refuse_bad_input_before_registering_anything() {
        use pxui_types::{ffi::PxuiSizeDesc, PxuiBox, Str, PXUI_ERR_ARGUMENT};
        extern "C" fn build(_: *mut core::ffi::c_void, raw: *mut core::ffi::c_void) {
            let ui: *mut crate::PxuiUi = raw.cast();
            let name = |t: &'static str| { let mut record = Str::default(); record.ptr = t.as_ptr(); record.len = t.len(); record };
            let px = PxuiSizeDesc { kind: PxuiSizeDesc::PX, value: 20.0, relative: None };
            let good = { let mut record = pxui_types::Image::default(); record.mtl_texture = std::ptr::dangling_mut(); record.width = 8; record.height = 4; record.format = 1; record };
            let images = || unsafe { crate::get(ui) }.unwrap().shared().images.entries.len();
            let mut out = PxuiBox::default();
            for (image, fit, w) in [
                ({ let mut record = good; record.size = 8; record }, 1, px),
                ({ let mut record = good; record.width = 0; record }, 1, px),
                (good, 9, px),
                (good, 1, PxuiSizeDesc { kind: 99, ..px }),
                (good, 1, PxuiSizeDesc { value: f32::NAN, ..px }),
            ] {
                assert_eq!(unsafe { super::pxui_ui_image(ui, name("cover"), name("Cover"), &image, fit, w, px, &mut out) }, PXUI_ERR_ARGUMENT);
                assert_eq!(images(), 0, "a refused call registers no native image");
            }
            assert_eq!(unsafe { super::pxui_ui_image(ui, name("a"), name("a##b###c"), &good, 1, px, px, &mut out) }, 0);
            let first = out.box_key;
            assert_eq!(unsafe { super::pxui_ui_image(ui, name("c"), name("c"), &good, 1, px, px, &mut out) }, 0);
            assert_ne!(out.box_key, first, "each image is keyed by its key");
            assert_eq!(first, pxui_types::ui::key_of(pxui_types::ui::ROOT_KEY, "a"), "`###c` in a name is not a key");
            assert_eq!(images(), 1);
            // a painter callback on that node exercises the checked paint call under a live painter
            extern "C" fn paint(user: *mut core::ffi::c_void, raw: *mut crate::paint::PxuiPaint, rect: pxui_types::geom::Rect, _: *const pxui_types::ffi::PxuiPaintInfo) {
                let _ = user;
                // the painter's own `Ui` state (the build's borrowed handle is gone by paint time)
                let images = || unsafe { (*(*raw).shared).images.entries.len() };
                let white = pxui_types::geom::Rgba::rgb(255, 255, 255);
                let good = { let mut record = pxui_types::Image::default(); record.mtl_texture = 0x10 as *mut _; record.width = 8; record.height = 4; record.format = 1; record };
                let before = images();
                for (image, fit, x) in [({ let mut record = good; record.size = 8; record }, 1, rect.x), ({ let mut record = good; record.width = 0; record }, 1, rect.x), (good, 9, rect.x), (good, 1, f32::NAN)] {
                    let rc = unsafe { super::pxui_paint_image(raw, &image, x, rect.y, 4.0, 4.0, fit, white) };
                    PAINTED.with(|p| p.borrow_mut().push((rc, images() - before)));
                }
                let rc = unsafe { super::pxui_paint_image(raw, &good, rect.x, rect.y, 4.0, 4.0, 1, white) };
                PAINTED.with(|p| p.borrow_mut().push((rc, images() - before)));
            }
            assert_eq!(unsafe { crate::paint::pxui_ui_draw(ui, &out, 0, Some(paint), core::ptr::null_mut(), None) }, 0);
        }
        thread_local! { static PAINTED: std::cell::RefCell<Vec<(i32, usize)>> = const { std::cell::RefCell::new(Vec::new()) }; }
        let mut ui = unsafe { crate::ui::create_test_ui() };
        let mut frame = crate::FrameOut::default();
        assert_eq!(unsafe { crate::pxui_frame(ui, &crate::FrameIn::new(320.0, 240.0), Some(build), (&mut ui as *mut *mut crate::PxuiUi).cast(), &mut frame) }, 0);
        let painted = PAINTED.with(|p| p.borrow().clone());
        assert_eq!(painted, [(PXUI_ERR_ARGUMENT, 0), (PXUI_ERR_ARGUMENT, 0), (PXUI_ERR_ARGUMENT, 0), (PXUI_ERR_ARGUMENT, 0), (0, 1)],
            "a short record, an invalid descriptor, an unknown fit and a NaN rectangle are refused and register nothing; a valid call registers one");
        // the checked paint call outside a painter, and with bad input, is refused the same way
        let good = { let mut record = pxui_types::Image::default(); record.mtl_texture = std::ptr::dangling_mut(); record.width = 8; record.height = 4; record.format = 1; record };
        assert_eq!(unsafe { super::pxui_paint_image(core::ptr::null_mut(), &good, 0.0, 0.0, 4.0, 4.0, 1, pxui_types::geom::Rgba::rgb(255, 255, 255)) }, PXUI_ERR_ARGUMENT);
        assert_eq!(unsafe { crate::pxui_ui_destroy(ui) }, 0);
    }
    #[test]
    fn image_identities_reuse_large_working_sets_and_bound_metadata_residency() {
        let mut cache=super::Handles::new();
        let raw=|id|{ let mut record = pxui_types::Image::default(); record.mtl_texture = id as *mut _; record.width = 16; record.height = 16; record.format = 1; record };
        let handles:Vec<_>=(1..=768).map(|id|cache.get(raw(id))).collect();
        mem_sys::local_reset();
        for _ in 0..10 { for (index,handle) in handles.iter().enumerate() { assert!(std::rc::Rc::ptr_eq(handle,&cache.get(raw(index+1)))); } }
        assert_eq!(mem_sys::local_alloc_count(),0);
        for id in 769..=2048 { cache.get(raw(id)); }
        assert_eq!(cache.entries.len(),super::HANDLES_KEPT);
        // a compositor shows many full-screen images at once: their size does not evict them
        for id in 3000..4000 { cache.get({ let mut record = raw(id); record.width = 3840; record.height = 2160; record }); }
        assert_eq!(cache.entries.len(),super::HANDLES_KEPT);
        let image=raw(4000); let handle=cache.get(image); let weak=std::rc::Rc::downgrade(&handle); drop(handle);
        cache.remove(&super::image_key(&image));
        assert_eq!(weak.strong_count(),0);
    }
    #[test]
    fn texture_keys_include_both_native_handles_extent_and_format() {
        let base={ let mut record = pxui_types::Image::default(); record.width = 16; record.height = 32; record.format = 1; record };
        for changed in [
            { let mut record = base; record.width = 32; record },{ let mut record = base; record.height = 16; record },
            { let mut record = base; record.format = 2; record },
            { let mut record = base; record.mtl_texture = std::ptr::dangling_mut(); record },
            { let mut record = base; record.vk_image_view = std::ptr::dangling_mut(); record },
        ] { assert_ne!(super::image_key(&base),super::image_key(&changed)); }
    }
}

// ABI 1.77: an image keyed by `key` (a label or id label under the current parent, as `pxui_ui_node` keys it) and named `name` for
// accessibility only (never parsed for a key). The record is checked as `pxui_paint_image` checks it, the key as a node label.
export!(build pub unsafe fn pxui_ui_image(ui: *mut crate::PxuiUi, key: Str, name: Str, raw: *const pxui_types::Image, fit_code: u32, width: PxuiSizeDesc, height: PxuiSizeDesc, out: *mut PxuiBox) -> i32 {
    let Some(state) = (unsafe { crate::get(ui) }) else { return crate::PXUI_ERR_ARGUMENT; };
    if raw.is_null() || out.is_null() { return unsafe { crate::fail(ui, "invalid image descriptor") }; }
    let (Some(record), Some(key), Some(name), Some(fit), Some(width), Some(height)) = (read_desc!(raw, pxui_types::Image), unsafe { crate::state::checked_key(key) }, unsafe { checked(name) }, fit(fit_code), size(width), size(height))
        else { return unsafe { crate::fail(ui, "invalid image arguments") }; };
    let Some(image) = image(record, &mut state.shared().images) else { return unsafe { crate::fail(ui, "invalid image descriptor") }; };
    let handle = unsafe { &mut *state.engine }.image_keyed(key, name, &image, fit, width, height);
    unsafe { *out = to_abi_box(handle); }
    0
});

// ABI 1.70: an image painted into `rect` by `fit`, tinted `tint`, reporting a refusal: PXUI_ERR_ARGUMENT (nothing drawn, nothing
// registered) for a null painter or descriptor, a short or invalid descriptor (`Image::valid`, read after its `size`), an unknown fit or
// a non-finite rectangle; 0 when drawn.
export!(pub unsafe fn pxui_paint_image(paint: *mut crate::paint::PxuiPaint, raw: *const pxui_types::Image, x: f32, y: f32, width: f32, height: f32, fit_code: u32, tint: Rgba) -> i32 {
    if raw.is_null() || paint.is_null() || !finite(&[x, y, width, height]) { return crate::PXUI_ERR_ARGUMENT; }
    let (Some(record), Some(fit)) = (read_desc!(raw, pxui_types::Image), fit(fit_code)) else { return crate::PXUI_ERR_ARGUMENT; };
    if !valid(record) { return crate::PXUI_ERR_ARGUMENT; }
    // the painter is checked (no span open) before the image's native handle is registered
    let Some(engine) = (unsafe { crate::paint::value(paint) }) else { return crate::PXUI_ERR_ARGUMENT; };
    let Some(shared) = (unsafe { (*paint).shared.as_mut() }) else { return crate::PXUI_ERR_ARGUMENT; };
    let Some(image) = image(record, &mut shared.images) else { return crate::PXUI_ERR_ARGUMENT; };
    engine.image_fit(x, y, width, height, &image, fit, tint);
    0
});

// ABI 2.39: the `source` texels of an image stretched over `rect`, with corner `radii` (NULL: square), tinted `tint`. Refuses what
// `pxui_paint_image` refuses, and an empty `rect` or `source` or one not finite.
export!(pub unsafe fn pxui_paint_image_region(paint: *mut crate::paint::PxuiPaint, raw: *const pxui_types::Image, rect: *const pxui_types::geom::Rect, source: *const pxui_types::geom::Rect, radii: *const f32, tint: Rgba) -> i32 {
    if raw.is_null() || paint.is_null() || rect.is_null() || source.is_null() { return crate::PXUI_ERR_ARGUMENT; }
    let (rect, source) = unsafe { (*rect, *source) };
    let radii = if radii.is_null() { [0.0; 4] } else { unsafe { *radii.cast::<[f32; 4]>() } };
    if !finite(&[rect.x, rect.y, rect.w, rect.h]) || !finite(&[source.x, source.y, source.w, source.h]) || !finite(&radii)
        || rect.w <= 0.0 || rect.h <= 0.0 || source.w <= 0.0 || source.h <= 0.0 { return crate::PXUI_ERR_ARGUMENT; }
    let Some(record) = read_desc!(raw, pxui_types::Image).filter(|record| valid(*record)) else { return crate::PXUI_ERR_ARGUMENT; };
    let Some(engine) = (unsafe { crate::paint::value(paint) }) else { return crate::PXUI_ERR_ARGUMENT; };
    let Some(shared) = (unsafe { (*paint).shared.as_mut() }) else { return crate::PXUI_ERR_ARGUMENT; };
    let Some(image) = image(record, &mut shared.images) else { return crate::PXUI_ERR_ARGUMENT; };
    engine.image_region(rect, &image, source, radii, tint);
    0
});

// ABI 2.39: the pixels of an image changed while the Ui did not: adds where `rects` (texels; none: the whole image) show to the damage
// list, less what an opaque image above hides, and reports whether any of it can be seen. The image is matched by its handle.
export!(pub unsafe fn pxui_ui_damage_image(ui: *mut crate::PxuiUi, raw: *const pxui_types::Image, rects: *const pxui_types::geom::Rect, count: usize, visible: *mut u8) -> i32 {
    let Some(state) = (unsafe { crate::get(ui) }) else { return crate::PXUI_ERR_ARGUMENT; };
    if state.shared().in_frame { return unsafe { crate::state::fail_code(ui, "an image is damaged between frames", crate::PXUI_ERR_STATE) }; }
    let Some(record) = (if raw.is_null() { None } else { read_desc!(raw, pxui_types::Image).filter(|record| valid(*record)) }) else {
        return unsafe { crate::fail(ui, "invalid image descriptor") };
    };
    if (count != 0 && (rects.is_null() || !rects.is_aligned())) || count > 4096 { return unsafe { crate::fail(ui, "invalid image damage") }; }
    let rects = if count == 0 { &[][..] } else { unsafe { core::slice::from_raw_parts(rects, count) } };
    if rects.iter().any(|r| !finite(&[r.x, r.y, r.w, r.h])) { return unsafe { crate::fail(ui, "invalid image damage") }; }
    let key = handle_key(&record);
    let seen = unsafe { &mut *state.engine }.damage_image(&|image| raw_image(image).is_some_and(|raw| handle_key(&raw) == key), rects);
    if !visible.is_null() { unsafe { visible.write(seen.into()); } }
    0
});
// ABI 2.42: whether this image is all the window shows, pixel for pixel, so that a host may show the image itself instead of a frame.
export!(pub unsafe fn pxui_ui_image_alone(ui: *mut crate::PxuiUi, raw: *const pxui_types::Image, alone: *mut u8) -> i32 {
    let Some(state) = (unsafe { crate::get(ui) }) else { return crate::PXUI_ERR_ARGUMENT; };
    if state.shared().in_frame { return unsafe { crate::state::fail_code(ui, "what a frame shows is known after it", crate::PXUI_ERR_STATE) }; }
    let Some(record) = (if raw.is_null() || alone.is_null() { None } else { read_desc!(raw, pxui_types::Image).filter(|record| valid(*record)) }) else {
        return unsafe { crate::fail(ui, "invalid image descriptor") };
    };
    let key = handle_key(&record);
    let is = unsafe { &*state.engine }.image_alone(&|image| raw_image(image).is_some_and(|raw| handle_key(&raw) == key));
    unsafe { alone.write(is.into()); }
    0
});
