//! Host-owned GPU images in the widget tree and in a painter.
//!
//! One rule for a descriptor PXUI cannot sample (`Image::valid` is false: a zero size, no native handle, a depth format, a short
//! `size`): the call draws nothing and returns `Error::InvalidInput`, in `Ui::image` and `Paint::image` alike. An `Image` is host data
//! that can go bad between frames, so it is never a panic. The check is the library's (`pxui_ui_image`,
//! `pxui_paint_image`).
use crate::sys::PxuiPaint as RawPaint;
use crate::node::size;
use crate::{as_str, Error, Handle, Key, Paint, Ui};
use pxui_types::{draw::Fit, ffi::PxuiSizeDesc, geom::{Rect, Rgba}, Image, PxuiBox, Size, Str};

library!(lib {
    fn pxui_paint_threads(on: u8);
    fn pxui_ui_image(ui: *mut PxuiUi, key: Str, name: Str, image: *const Image, fit: u32, width: PxuiSizeDesc, height: PxuiSizeDesc, out: *mut PxuiBox) -> i32;
    fn pxui_paint_image(paint: *mut RawPaint, image: *const Image, x: f32, y: f32, width: f32, height: f32, fit: u32, tint: Rgba) -> i32;
    fn pxui_paint_image_region(paint: *mut RawPaint, image: *const Image, rect: *const Rect, source: *const Rect, radii: *const f32, tint: Rgba) -> i32;
    fn pxui_ui_damage_image(ui: *mut PxuiUi, image: *const Image, rects: *const Rect, count: usize, visible: *mut u8) -> i32;
    fn pxui_ui_image_alone(ui: *mut PxuiUi, image: *const Image, alone: *mut u8) -> i32;
    fn pxui_ui_draw_pixels(ui: *mut PxuiUi, pixels: *mut u8, stride: usize, width: u32, height: u32, scale: f32) -> i32;
    fn pxui_ui_draw_pixels_images(ui: *mut PxuiUi, pixels: *mut u8, stride: usize, width: u32, height: u32, scale: f32, images: *const Image, texels: *mut *const u8, count: usize) -> i32;
});

#[inline]
fn fit(value: Fit) -> u32 {
    match value { Fit::Fill => 0, Fit::Contain => 1, Fit::Cover => 2, Fit::None => 3 }
}

/// How `Ui::image` places a picture: its box's width and height and how the image fits inside it.
///
/// A `Copy` value made with const builders: `const COVER: ImageStyle = ImageStyle::DEFAULT.fit(Fit::Cover).w_px(40.0).h_px(40.0);`.
#[derive(Clone, Copy, Debug)]
pub struct ImageStyle {
    pub(crate) fit: Fit,
    pub(crate) w: Size,
    pub(crate) h: Size,
    pub(crate) tint: Rgba,
}

impl ImageStyle {
    /// The image contained (aspect kept, letterboxed) in a box that grows into its parent's free space on both axes.
    pub const DEFAULT: ImageStyle = ImageStyle { fit: Fit::Contain, w: Size::Grow, h: Size::Grow, tint: Rgba::WHITE };

    /// The same style with the image placed as CSS `object-fit` places it: `Fill` stretches, `Contain` and `Cover` keep the aspect
    /// ratio, `None` keeps the pixel size.
    ///
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::{draw::Fit, ImageStyle};
    /// const COVER: ImageStyle = ImageStyle::DEFAULT.fit(Fit::Cover);
    /// # let _ = COVER;
    /// ```
    #[inline] pub const fn fit(mut self, fit: Fit) -> ImageStyle { self.fit = fit; self }
    /// Sets the colour multiplied into the image's texels by Paint::image.
    ///
    /// Opaque white preserves the original texels.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const TINT: pxui::ImageStyle = pxui::ImageStyle::DEFAULT.tint(pxui::Rgba::gray(128));
    /// ```
    pub const fn tint(self, tint: Rgba) -> ImageStyle { ImageStyle { tint, ..self } }

    /// The same style with the box `size` wide.
    ///
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::{ui::Size, ImageStyle};
    /// const WIDE: ImageStyle = ImageStyle::DEFAULT.w(Size::Pct(50.0));
    /// # let _ = WIDE;
    /// ```
    #[inline] pub const fn w(mut self, size: Size) -> ImageStyle { self.w = size; self }
    /// The same style with the box `size` tall.
    ///
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::{ui::Size, ImageStyle};
    /// const TALL: ImageStyle = ImageStyle::DEFAULT.h(Size::Pct(50.0));
    /// # let _ = TALL;
    /// ```
    #[inline] pub const fn h(mut self, size: Size) -> ImageStyle { self.h = size; self }
    /// The same style with the box `points` wide: `w(Size::Px(points))`.
    ///
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const THUMB: pxui::ImageStyle = pxui::ImageStyle::DEFAULT.w_px(40.0).h_px(40.0);
    /// # let _ = THUMB;
    /// ```
    #[inline] pub const fn w_px(self, points: f32) -> ImageStyle { self.w(Size::Px(points)) }
    /// The same style with the box `points` tall: `h(Size::Px(points))`.
    ///
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const BANNER: pxui::ImageStyle = pxui::ImageStyle::DEFAULT.h_px(120.0);
    /// # let _ = BANNER;
    /// ```
    #[inline] pub const fn h_px(self, points: f32) -> ImageStyle { self.h(Size::Px(points)) }
}

/// Starts the threads that help `Ui::draw_pixels`, or ends them.
///
/// Without them each picture starts its own, which the C library holds up while another thread loads a library. An app that paints
/// while its graphics driver loads starts them before the driver, and ends them once the GPU draws.
/// Allocates: the threads.
/// Panics: never.
///
/// ```
/// pxui::paint_threads(true);
/// pxui::paint_threads(false);
/// ```
pub fn paint_threads(on: bool) { unsafe { lib::pxui_paint_threads(on as u8) } }

impl Ui {
    pub(crate) fn image_key(&mut self, key: Key, name: &str, image: &Image, style: &ImageStyle) -> Result<Handle, Error> {
        if let Key::Label(label) = key { crate::authored(label); }
        let mut id_label = [0u8; 17];
        let mut out = Handle::default();
        let rc = unsafe { lib::pxui_ui_image(self.0.as_ptr(), crate::as_text(key.label(&mut id_label)), as_str(name), image, fit(style.fit), size(style.w), size(style.h), &mut out) };
        if rc == 0 { Ok(out) } else { Err(Error::from_code(rc)) }
    }

    /// Reports new pixels in an image while the Ui stays as it is: only where they show is redrawn, and nothing is built.
    ///
    /// `rects` are the changed texels; an empty slice means the whole image. The image is matched by its handle, wherever it is
    /// painted. Returns whether any of it can be seen: what an opaque image painted above hides (`Image::FORMAT_OPAQUE`) costs no
    /// redraw. Call between frames.
    /// Allocates: never.
    /// Panics: never; refusals are the errors below.
    /// Errors: `Error::InvalidInput` for an invalid image or a rect that is not finite, `Error::State` inside a frame.
    ///
    /// ```
    /// use pxui::{Image, ImageStyle, Rect};
    /// let image = { let mut record = Image::default(); record.mtl_texture = std::ptr::dangling_mut(); record.width = 8; record.height = 8; record.format = Image::FORMAT_RGBA8; record };
    /// let mut ui = pxui::doc::frames(1, &mut |ui| { ui.image("art", "Art", &image, &ImageStyle::DEFAULT.w_px(80.0).h_px(80.0)).unwrap(); });
    /// assert_eq!(ui.damage_image(&image, &[Rect::new(0.0, 0.0, 1.0, 1.0)]), Ok(true));
    /// ```
    pub fn damage_image(&mut self, image: &Image, rects: &[Rect]) -> Result<bool, Error> {
        let mut visible = 0;
        let rc = unsafe { lib::pxui_ui_damage_image(self.0.as_ptr(), image, rects.as_ptr(), rects.len(), &mut visible) };
        if rc == 0 { Ok(visible != 0) } else { Err(Error::from_code(rc)) }
    }

    /// Whether this opaque image is all the window shows, texel for pixel from corner to corner with nothing over it. A compositor
    /// can then put a program's buffer on the screen itself and draw no frame. Call between frames.
    /// Allocates: never.
    /// Panics: never; refusals are the errors below.
    /// Errors: `Error::InvalidInput` for an invalid image, `Error::State` inside a frame.
    ///
    /// ```
    /// use pxui::{Image, ImageStyle};
    /// let image = { let mut record = Image::default(); record.mtl_texture = std::ptr::dangling_mut(); record.width = 8; record.height = 8; record.format = Image::FORMAT_RGBA8; record };
    /// let mut ui = pxui::doc::frames(1, &mut |ui| { ui.image("art", "Art", &image, &ImageStyle::DEFAULT.w_px(80.0).h_px(80.0)).unwrap(); });
    /// assert_eq!(ui.image_alone(&image), Ok(false));
    /// ```
    pub fn image_alone(&mut self, image: &Image) -> Result<bool, Error> {
        let mut alone = 0;
        let rc = unsafe { lib::pxui_ui_image_alone(self.0.as_ptr(), image, &mut alone) };
        if rc == 0 { Ok(alone != 0) } else { Err(Error::from_code(rc)) }
    }

    /// Paints the last frame with the processor, before the GPU is ready or has shown its first frame. The rows of pixels are "stride" bytes long with four bytes a
    /// pixel, blue first, and may be write-combined memory. The frame still counts as undrawn: a renderer's first frame shows it all.
    /// Pictures that only the GPU has are left out.
    /// Allocates: working memory while it paints.
    /// Panics: never; refusals are the errors below.
    /// Errors: Error::InvalidInput when the pixels do not hold width by height, Error::State inside a frame.
    ///
    /// ```
    /// let mut ui = pxui::doc::frames(1, &mut |ui| { ui.label("Ready", pxui::Label::DEFAULT); });
    /// let mut pixels = vec![0; 64 * 32 * 4];
    /// assert_eq!(ui.draw_pixels(&mut pixels, 64 * 4, (64, 32), 1.0), Ok(()));
    /// assert_eq!(pixels[3], 255);
    /// ```
    pub fn draw_pixels(&mut self, pixels: &mut [u8], stride: usize, size: (u32, u32), scale: f32) -> Result<(), Error> {
        if stride.checked_mul(size.1 as usize).is_none_or(|bytes| bytes > pixels.len()) { return Err(Error::InvalidInput); }
        let rc = unsafe { lib::pxui_ui_draw_pixels(self.0.as_ptr(), pixels.as_mut_ptr(), stride, size.0, size.1, scale) };
        if rc == 0 { Ok(()) } else { Err(Error::from_code(rc)) }
    }

    /// Paints the last frame with the processor like `draw_pixels`, and with it the images whose texels the app has in ordinary
    /// memory: rows of four bytes a texel in the image's format ("RGBA8" or "BGRA8"), without gaps. A compositor shows its programs'
    /// windows with it before its GPU is ready. The handle only names such an image; every other image is left out.
    /// Allocates: working memory while it paints.
    /// Panics: never; refusals are the errors below.
    /// Errors: `Error::InvalidInput` when the pixels or some texels are too few or an image is invalid, `Error::State` inside a frame.
    ///
    /// ```
    /// use pxui::{Image, ImageStyle};
    /// let image = { let mut record = Image::default(); record.mtl_texture = std::ptr::dangling_mut(); record.width = 1; record.height = 1; record.format = Image::FORMAT_BGRA8; record };
    /// let mut ui = pxui::doc::frames(1, &mut |ui| { ui.image("art", "Art", &image, &ImageStyle::DEFAULT.w_px(64.0).h_px(32.0)).unwrap(); });
    /// let mut pixels = vec![0; 64 * 32 * 4];
    /// ui.draw_pixels_images(&mut pixels, 64 * 4, (64, 32), 1.0, &[image], &[&[255, 0, 0, 255]]).unwrap();
    /// ```
    pub fn draw_pixels_images(&mut self, pixels: &mut [u8], stride: usize, size: (u32, u32), scale: f32, images: &[Image], texels: &[&[u8]]) -> Result<(), Error> {
        let short = |(image, texels): (&Image, &&[u8])| texels.len() as u64 != u64::from(image.width) * u64::from(image.height) * 4;
        if stride.checked_mul(size.1 as usize).is_none_or(|bytes| bytes > pixels.len()) || images.len() != texels.len() || images.iter().zip(texels).any(short) { return Err(Error::InvalidInput); }
        let mut texels: Vec<*const u8> = texels.iter().map(|texels| texels.as_ptr()).collect();
        let rc = unsafe { lib::pxui_ui_draw_pixels_images(self.0.as_ptr(), pixels.as_mut_ptr(), stride, size.0, size.1, scale, images.as_ptr(), texels.as_mut_ptr(), images.len()) };
        if rc == 0 { Ok(()) } else { Err(Error::from_code(rc)) }
    }
}

impl Paint<'_> {
    /// Paints the `source` texels of an image over `rect` (logical points) with corner `radii` (top left, top right, bottom right,
    /// bottom left), multiplied by `tint`: a window showing part of its buffer.
    ///
    /// Texels that land one to one on device pixels are copied exactly; any other size filters linearly.
    /// Allocates: never on a warm frame.
    /// Panics: never; refusals are the errors below.
    /// Errors: `Error::InvalidInput` (nothing drawn) for an invalid image, or a `rect` or `source` that is empty or not finite.
    ///
    /// ```
    /// use pxui::{Image, Rect, Rgba};
    /// let image = { let mut record = Image::default(); record.mtl_texture = std::ptr::dangling_mut(); record.width = 8; record.height = 4; record.format = Image::FORMAT_BGRA8 | Image::FORMAT_PREMULTIPLIED; record };
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let node = ui.node("window", pxui::Node::DEFAULT.w_px(40.0).h_px(40.0));
    ///     ui.canvas(&node, move |paint, rect| {
    ///         paint.image_region(rect, &image, Rect::new(2.0, 1.0, 4.0, 2.0), [8.0; 4], Rgba::rgb(255, 255, 255)).unwrap();
    ///         assert!(paint.image_region(rect, &image, Rect::default(), [0.0; 4], Rgba::rgb(255, 255, 255)).is_err());
    ///     });
    /// });
    /// ```
    #[inline]
    pub fn image_region(&mut self, rect: Rect, image: &Image, source: Rect, radii: [f32; 4], tint: Rgba) -> Result<(), Error> {
        let rc = unsafe { lib::pxui_paint_image_region(self.raw(), image, &rect, &source, radii.as_ptr(), tint) };
        if rc == 0 { Ok(()) } else { Err(Error::from_code(rc)) }
    }

    /// Paints a host-owned GPU image into `rect` (logical points) as CSS `object-fit` places it, its texels multiplied by the style's tint.
    ///
    /// `Fit::Cover` and `Fit::Contain` keep the aspect ratio; `Fit::None` keeps the pixel size; opaque white leaves the texels
    /// unchanged. A scaled image samples linearly.
    /// Allocates: never on a warm frame.
    /// Panics: never; refusals are the errors below.
    /// Errors: `Error::InvalidInput` (nothing drawn) for an invalid image (`Image::valid`) or a `rect` that is not finite.
    ///
    /// ```
    /// use pxui::{draw::Fit, Image, ImageStyle};
    /// let image = { let mut record = Image::default(); record.mtl_texture = std::ptr::dangling_mut(); record.width = 8; record.height = 4; record.format = Image::FORMAT_RGBA8; record };
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let node = ui.node("art", pxui::Node::DEFAULT.w_px(40.0).h_px(40.0));
    ///     ui.canvas(&node, move |paint, rect| {
    ///         paint.image(rect, &image, &ImageStyle::DEFAULT.fit(Fit::Cover)).unwrap();
    ///         assert!(paint.image(rect, &Image::default(), &ImageStyle::DEFAULT.fit(Fit::Cover)).is_err());
    ///     });
    /// });
    /// ```
    #[inline]
    pub fn image(&mut self, rect: Rect, image: &Image, style: &ImageStyle) -> Result<(), Error> {
        let rc = unsafe { lib::pxui_paint_image(self.raw(), image, rect.x, rect.y, rect.w, rect.h, fit(style.fit), style.tint) };
        if rc == 0 { Ok(()) } else { Err(Error::from_code(rc)) }
    }
}

#[cfg(test)]
mod tests {
    use crate::{draw::Fit, geom::{Rect, Rgba}, Fill, FrameIn, Image, ImageStyle, Stroke, Ui};

    /// An image's name is its accessible name verbatim (`##` and `###` are ordinary text) and never its identity: renaming an image
    /// keeps its node; images are keyed by their key, and a different key is a different node.
    #[test]
    fn an_image_name_is_verbatim_accessibility_and_not_identity() {
        let image = { let mut record = Image::default(); record.mtl_texture = std::ptr::dangling_mut(); record.width = 8; record.height = 4; record.format = Image::FORMAT_RGBA8; record };
        let mut ui = Ui::new(&crate::UiDesc::DEFAULT).unwrap();
        ui.set_a11y(true);
        let mut keys = [(0i64, 0i64); 2];
        for (frame, name) in ["a##b###c", "renamed"].into_iter().enumerate() {
            ui.frame(&FrameIn::new(320.0, 240.0).time(frame as f64), &mut |ui| {
                let style = ImageStyle::DEFAULT.w_px(20.0).h_px(20.0);
                keys[frame] = (ui.image("cover", name, &image, &style).unwrap().box_key, ui.image(7i64, name, &image, &style).unwrap().box_key);
            }).unwrap();
            assert!(ui.a11y_nodes().iter().any(|n| ui.a11y_name_of(n) == name), "{name} is the accessible name");
        }
        assert_eq!(keys[0], keys[1], "renaming keeps the node");
        assert_ne!(keys[0].0, keys[0].1, "two keys, two nodes");
    }

    /// Warm frames that add image widgets and paint images and every shape with `Fill`/`Stroke` values allocate nothing, in the
    /// wrapper or the library; a refused image is an error, not an allocation.
    #[test]
    fn warm_image_widgets_painted_images_and_shapes_allocate_nothing() {
        mem_sys::set_peer(crate::library_counter);
        const THUMB: ImageStyle = ImageStyle::DEFAULT.fit(Fit::Cover).w_px(40.0).h_px(40.0);
        let image = { let mut record = Image::default(); record.mtl_texture = std::ptr::dangling_mut(); record.width = 8; record.height = 4; record.format = Image::FORMAT_RGBA8; record };
        let ink = Rgba::rgb(10, 20, 30);
        let mut ui = Ui::new(&crate::UiDesc::DEFAULT).unwrap();
        for frame in 0..12 {
            if frame == 8 { mem_sys::local_reset(); }
            ui.frame(&FrameIn::new(320.0, 240.0).time(frame as f64 / 60.0), &mut |ui| {
                for (key, name) in [(1i64, "One"), (2, "Two"), (3, "Three")] { ui.image(key, name, &image, &THUMB).unwrap(); }
                assert!(ui.image("bad", "Bad", &Image::default(), &THUMB).is_err());
                let node = ui.node("canvas", crate::Node::DEFAULT.w_px(200.0).h_px(100.0));
                ui.canvas(&node, move |p, r| {
                    p.image(r, &image, &ImageStyle::DEFAULT.fit(Fit::Contain)).unwrap();
                    assert!(p.image(r, &Image::default(), &ImageStyle::DEFAULT.fit(Fit::Contain).tint(ink)).is_err());
                    p.fill(Rect::new(r.x, r.y, 10.0, 10.0), Fill::new(ink));
                    p.fill(Rect::new(r.x + 0.25, r.y, 10.0, 0.5), Fill::new(ink).fractional());
                    p.stroke(r, Stroke::new(ink).width(2.0));
                    p.frame(r, Stroke::new(ink));
                    p.brackets(r, 2.0, 6.0, Stroke::new(ink));
                    p.dashed_rect(r, Stroke::new(ink).width(1.5));
                    p.line((r.x, r.y), (r.x + 20.0, r.y + 9.0), Stroke::new(ink).width(1.5));
                    p.dashed((r.x, r.y + 50.0), (r.x + 80.0, r.y + 50.0), Stroke::new(ink));
                    p.triangle((r.x, r.y), (r.x, r.y + 10.0), (r.x + 9.0, r.y + 5.0), Fill::new(ink));
                    p.curve((r.x, r.y), (r.x + 5.0, r.y + 10.0), (r.x + 10.0, r.y), Stroke::new(ink).width(1.5));
                    p.cubic([(r.x, r.y), (r.x + 4.0, r.y + 8.0), (r.x + 8.0, r.y - 8.0), (r.x + 12.0, r.y)], Stroke::new(ink));
                    p.circle((r.x + 30.0, r.y + 30.0), 6.0, Some(Fill::new(ink)), Some(Stroke::new(ink).width(2.0)));
                    p.grid(r, (r.x, r.y), 8.0, 1.0, Fill::new(ink));
                    p.chevron((r.x + 60.0, r.y + 10.0), crate::ui::Dir::Down, Stroke::new(ink));
                    p.flag((r.x + 80.0, r.y + 10.0), true, true);
                });
            }).unwrap();
        }
        assert_eq!(mem_sys::local_alloc_count(), 0, "warm image and shape frames allocate nothing");
    }
}
