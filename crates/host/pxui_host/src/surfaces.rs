//! Images whose pixels other processes make: a compositor's windows. A [`BufferId`] is a client's dmabuf on the GPU; a
//! [`PictureId`] is the stable image the Ui paints, and shows one buffer, or pixels copied from shared memory, after another
//! without the Ui being rebuilt.
use crate::graphics_vulkan::Graphics;
use ogpu_core::backend as be;
use ogpu_core::dmabuf::{self, Dmabuf, Pixels};
use ogpu_core::types::{Extent, Origin, TextureDescriptor, TextureFormat, TextureUsage};
use pxui::{Error, Image, Rect, Ui};
use std::os::fd::OwnedFd;
use crate::video::Converter;
use crate::refused;

/// A dmabuf imported by [`Graphics::import_buffer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BufferId(u32);

/// An image the Ui paints whose buffer changes on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PictureId(u32);

/// What showing new content in a picture needs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    /// The picture's size or format changed: build the Ui again with [`Graphics::picture`]. Until then the old place shows the
    /// new content.
    pub rebuild: bool,
    /// Some of the change can be seen, so there is something to draw.
    pub visible: bool,
}

struct Buffer {
    /// the pixels, or the brightness plane of a video buffer
    texture: be::Texture,
    /// the colour plane of a video buffer
    chroma: Option<be::Texture>,
    /// the planes of a video buffer have sixteen bits a sample
    deep: bool,
    image: Image,
    /// the last submission that may sample it
    used: u64,
    /// its owner is done with it: it goes once no picture shows it and no frame reads it
    forgotten: bool,
}

/// Textures of pictures that change their size come in multiples of this, in texels.
const STEP: u32 = 256;

static NAMES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);

struct Picture {
    /// the image's handle, which no other picture of this process ever had: a Ui may still show one of closed graphics
    name: usize,
    image: Image,
    buffer: Option<usize>,
    /// the buffer is the picture's own copy of shared memory or video
    copied: bool,
    /// the size of the shared memory last copied; its texture may be larger
    shown: (u32, u32),
    /// a video buffer to convert into that copy with the next frame
    video: Option<usize>,
    /// the pass that converts into it
    pass: Option<be::PreparedRenderTarget>,
    /// the Ui's draw revision when it was removed: a Ui that has drawn since no longer paints it
    removed: Option<u64>,
}

impl Buffer {
    fn new(texture: be::Texture, code: u32, forgotten: bool) -> Result<Self, Error> {
        let image = image_of(&texture, code)?;
        Ok(Self { texture, chroma: None, deep: false, image, used: 0, forgotten })
    }

    fn destroy(&self) {
        let _ = be::destroy_texture(&self.texture);
        if let Some(chroma) = &self.chroma { let _ = be::destroy_texture(chroma); }
    }
}

#[derive(Default)]
pub(crate) struct Surfaces {
    buffers: Vec<Option<Buffer>>,
    pictures: Vec<Picture>,
    /// what a removed picture shows until the Ui stops painting it
    blank: Option<usize>,
    converter: Option<Converter>,
}

/// The texture format of a DRM format, and its PXUI code with how the alpha channel is read.
fn format(fourcc: u32) -> Option<(TextureFormat, u32)> {
    let format = dmabuf::texture_format(fourcc)?;
    let code = match format {
        TextureFormat::Bgra8Unorm => Image::FORMAT_BGRA8,
        TextureFormat::Rgba8Unorm => Image::FORMAT_RGBA8,
        TextureFormat::Rgb10a2Unorm => Image::FORMAT_RGB10A2,
        TextureFormat::Bgr10a2Unorm => Image::FORMAT_BGR10A2,
        TextureFormat::Rgba16Float => Image::FORMAT_RGBA16F,
        _ => return None,
    };
    let opaque = matches!(fourcc, dmabuf::XRGB8888 | dmabuf::XBGR8888 | dmabuf::XRGB2101010 | dmabuf::XBGR2101010 | dmabuf::XBGR16161616F);
    Some((format, code | if opaque { Image::FORMAT_OPAQUE } else { Image::FORMAT_PREMULTIPLIED }))
}

/// Video formats with those of their two planes, and whether a sample has sixteen bits.
const VIDEO: [(u32, [u32; 2], bool); 2] = [(dmabuf::NV12, [dmabuf::R8, dmabuf::GR88], false), (dmabuf::P010, [dmabuf::R16, dmabuf::GR1616], true)];

fn image_of(texture: &be::Texture, format: u32) -> Result<Image, Error> {
    let native = be::native_texture(texture).map_err(|failure| { let _ = be::destroy_texture(texture); refused(Error::Gpu, failure) })?;
    Ok(Image { format, ..Image::rgba8(native.width, native.height, native.vk_image_view, native.mtl_texture) })
}

impl Surfaces {
    pub(crate) fn sample(&self, id: PictureId) -> Option<(&be::Texture, bool)> {
        let p = self.pictures.get(id.0 as usize).filter(|p| p.removed.is_none())?;
        let b = self.buffers[p.buffer?].as_ref()?;
        Some((&b.texture, b.image.format & Image::FORMAT_OPAQUE != 0))
    }

    /// Draws the video buffers shown since the last frame into their pictures.
    pub(crate) fn convert(&mut self, device: &be::Device, commands: &be::Commands, scratch: &mut be::RenderTarget) -> Result<(), Error> {
        for picture in &mut self.pictures {
            let (Some(from), Some(to)) = (picture.video, picture.buffer) else { continue; };
            let (Some(from), Some(to), Some(converter)) = (&self.buffers[from], &self.buffers[to], &self.converter) else { return Err(Error::State); };
            let chroma = from.chroma.as_ref().ok_or(Error::State)?;
            converter.convert(device, commands, scratch, &mut picture.pass, [&from.texture, chroma], from.deep, &to.texture)?;
        }
        Ok(())
    }

    /// Every buffer on show may be read by the frame just submitted.
    pub(crate) fn submitted(&mut self, serial: u64) {
        for picture in &mut self.pictures {
            if let Some(video) = picture.video.take().and_then(|at| self.buffers[at].as_mut()) { video.used = serial; }
            if let Some(buffer) = picture.buffer.and_then(|at| self.buffers[at].as_mut()) { buffer.used = serial; }
        }
    }

    /// Whether a frame should end in a fence for the buffers it reads.
    pub(crate) fn shares(&self) -> bool { self.pictures.iter().any(|p| p.video.is_some() || p.buffer.is_some() && !p.copied) }

    /// Each picture's image with that of the buffer it shows.
    fn shown(&self) -> Vec<(Image, Image)> {
        self.pictures.iter().filter_map(|p| Some((p.image, self.buffers[p.buffer?].as_ref()?.image))).collect()
    }

    fn add(&mut self, buffer: Buffer) -> usize {
        match self.buffers.iter().position(Option::is_none) {
            Some(at) => { self.buffers[at] = Some(buffer); at }
            None => { self.buffers.push(Some(buffer)); self.buffers.len() - 1 }
        }
    }

    /// `renderer`: none where it is gone, and with it all it knew of the buffers.
    pub(crate) fn retire(&mut self, completed: u64, mut renderer: Option<&mut pxui::Renderer>) -> Result<(), Error> {
        for at in 0..self.buffers.len() {
            let Some(buffer) = self.buffers[at].as_ref().filter(|b| b.forgotten && b.used <= completed) else { continue; };
            if self.pictures.iter().any(|p| p.buffer == Some(at) || p.video == Some(at)) { continue; }
            if let Some(renderer) = renderer.as_deref_mut() { renderer.forget_image(&buffer.image, completed)?; }
            buffer.destroy();
            self.buffers[at] = None;
        }
        Ok(())
    }

    pub(crate) fn destroy(&mut self) {
        self.pictures.clear();
        for buffer in self.buffers.drain(..).flatten() { buffer.destroy(); }
        if let Some(converter) = self.converter.take() { converter.destroy(); }
    }
}

fn texture(device: &be::Device, format: TextureFormat, (width, height): (u32, u32)) -> Result<be::Texture, Error> {
    be::create_texture(device, TextureDescriptor {
        label: Some("pxui_host.picture".into()), width: width.into(), height: height.into(), depth: 1, mip_levels: 1, sample_count: 1,
        format, usage: if format == TextureFormat::Rgba8Unorm { vec![TextureUsage::TextureBinding, TextureUsage::TextureCopyDst, TextureUsage::RenderAttachment] }
            else { vec![TextureUsage::TextureBinding, TextureUsage::TextureCopyDst] },
    }).map_err(|failure| refused(Error::Gpu, failure))
}

impl Graphics {
    /// The device this draws with, for a second renderer that draws another Ui, such as a capture of part of the screen. That
    /// renderer paints pictures too once they are lent to it. Close it before these graphics.
    /// Allocates: never.
    pub fn device(&self) -> be::Device { self.device.clone() }

    /// Lets `renderer`, on this same device, paint what the pictures show now. Call before it prepares a frame, and
    /// [`Graphics::return_pictures`] when the GPU has finished that frame.
    /// Allocates: a list of the pictures.
    pub fn lend_pictures(&self, renderer: &mut pxui::Renderer) -> Result<(), Error> {
        for (image, current) in self.surfaces.shown() { renderer.redirect_image(&image, &current)?; }
        Ok(())
    }

    /// Takes the pictures back, so that buffers may go. `completed` is the last serial that `renderer` has finished. After an
    /// error that renderer must not be used again.
    /// Allocates: a list of the pictures.
    pub fn return_pictures(&self, renderer: &mut pxui::Renderer, completed: u64) -> Result<(), Error> {
        let shown = self.surfaces.shown();
        for (image, _) in &shown { renderer.forget_image(image, completed)?; }
        for (at, (_, current)) in shown.iter().enumerate() {
            // Two pictures may show one buffer.
            if shown[..at].iter().any(|(_, earlier)| earlier.vk_image_view == current.vk_image_view) { continue; }
            renderer.forget_image(current, completed)?;
        }
        Ok(())
    }

    /// The DRM formats and modifiers [`Graphics::import_buffer`] and [`Graphics::add_target`] accept (`Modifier::texture` and
    /// `Modifier::render`): what a compositor advertises to its clients and picks its own buffers from.
    /// [`dmabuf::NV12`] and [`dmabuf::P010`] have two planes (`Modifier::planes`) and only show.
    /// Allocates: the list.
    pub fn dmabuf_formats(&self) -> Vec<dmabuf::Format> {
        let mut formats = be::dmabuf_formats(&self.device);
        let plain = |fourcc: u32| formats.iter().filter(move |f| f.fourcc == fourcc).flat_map(|f| &f.modifiers).filter(|m| m.texture && m.planes == 1);
        let video = VIDEO.map(|(fourcc, [luma, chroma], _)| dmabuf::Format { fourcc, modifiers: plain(luma)
            .filter(|m| plain(chroma).any(|c| c.modifier == m.modifier)).map(|m| dmabuf::Modifier { planes: 2, render: false, ..*m }).collect() });
        formats.retain(|f| format(f.fourcc).is_some());
        formats.extend(video.into_iter().filter(|f| !f.modifiers.is_empty()));
        formats
    }

    /// Imports a client's dmabuf to be shown in pictures. The fds stay the caller's; the import holds its own references.
    /// Formats without alpha are opaque, the others premultiplied, as Wayland has them.
    /// Allocates: the import. Attaching it later allocates nothing.
    pub fn import_buffer(&mut self, dmabuf: &Dmabuf) -> Result<BufferId, Error> {
        if let Some(&(_, planes, deep)) = VIDEO.iter().find(|v| v.0 == dmabuf.fourcc) { return self.import_video(dmabuf, planes, deep); }
        let (_, code) = format(dmabuf.fourcc).ok_or(Error::InvalidInput)?;
        let texture = be::import_dmabuf(&self.device, dmabuf, false).map_err(|failure| refused(Error::Gpu, failure))?;
        Ok(BufferId(self.surfaces.add(Buffer::new(texture, code, false)?) as u32))
    }

    fn import_video(&mut self, dmabuf: &Dmabuf, codes: [u32; 2], deep: bool) -> Result<BufferId, Error> {
        let [luma, chroma] = dmabuf.planes else { return Err(Error::InvalidInput); };
        if self.surfaces.converter.is_none() { self.surfaces.converter = Some(Converter::new(&self.device).map_err(|failure| refused(Error::Gpu, failure))?); }
        let texture = be::import_dmabuf(&self.device, &Dmabuf { fourcc: codes[0], planes: std::slice::from_ref(luma), ..*dmabuf }, false).map_err(|failure| refused(Error::Gpu, failure))?;
        let mut buffer = Buffer::new(texture, Image::FORMAT_RGBA8 | Image::FORMAT_OPAQUE, false)?;
        let half = Dmabuf { width: dmabuf.width.div_ceil(2), height: dmabuf.height.div_ceil(2), fourcc: codes[1], planes: std::slice::from_ref(chroma), ..*dmabuf };
        match be::import_dmabuf(&self.device, &half, false) {
            Ok(chroma) => (buffer.chroma, buffer.deep) = (Some(chroma), deep),
            Err(failure) => { buffer.destroy(); return Err(refused(Error::Gpu, failure)); }
        }
        Ok(BufferId(self.surfaces.add(buffer) as u32))
    }

    /// The client destroyed the buffer: it goes once no picture shows it and the GPU has finished reading it. The id is dead now.
    /// Allocates: never.
    pub fn forget_buffer(&mut self, id: BufferId) {
        if let Some(buffer) = self.surfaces.buffers.get_mut(id.0 as usize).and_then(Option::as_mut) { buffer.forgotten = true; }
    }

    /// When a buffer no picture shows any more has been read for the last time: `None`, it already has, so the client may write to
    /// it now; else a sync_file that signals then. One dup, no wait (but for a driver without sync_file fences, which waits here).
    /// Allocates: never.
    pub fn release_fence(&mut self, id: BufferId) -> Result<Option<OwnedFd>, Error> {
        let used = self.surfaces.buffers.get(id.0 as usize).and_then(Option::as_ref).ok_or(Error::InvalidInput)?.used;
        self.fence_for(used)
    }

    /// The next frame waits on the GPU for `fence`, a client's acquire sync_file, before it reads anything. A fence that never
    /// signals would stall every later frame: attach a buffer only once its fence is at least known to come from a live job.
    /// Allocates: never.
    pub fn wait_fence(&mut self, fence: OwnedFd) -> Result<(), Error> {
        be::import_sync_file(&self.queue, fence).map_err(|failure| refused(Error::Gpu, failure))
    }

    /// A new picture. It has no image until something is shown in it.
    /// Allocates: the picture.
    pub fn add_picture(&mut self, ui: &Ui) -> Result<PictureId, Error> {
        let revision = ui.draw_revision();
        let pictures = &mut self.surfaces.pictures;
        // A slot whose image the Ui may still paint must not show another window.
        if let Some(at) = pictures.iter().position(|p| p.removed.is_some_and(|at| at != revision)) {
            let picture = &mut pictures[at];
            (picture.image, picture.buffer, picture.shown, picture.video, picture.removed) = (Image::default(), None, (0, 0), None, None);
            return Ok(PictureId(at as u32));
        }
        let name = NAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        pictures.push(Picture { name, image: Image::default(), buffer: None, copied: false, shown: (0, 0), video: None, pass: None, removed: None });
        Ok(PictureId(pictures.len() as u32 - 1))
    }

    /// The image to paint a picture with; `None` before anything was shown. Once [`Graphics::show_pixels`] has shown other sizes in
    /// it, it may be larger than what was shown last, which is at its top left: paint that part with `Paint::image_region`.
    /// Allocates: never.
    pub fn picture(&self, id: PictureId) -> Option<Image> {
        self.surfaces.pictures.get(id.0 as usize).filter(|p| p.removed.is_none() && p.buffer.is_some()).map(|p| p.image)
    }

    /// Shows `buffer` in a picture from the next frame on; `damage` is what differs from the buffer before it, in texels
    /// (`[x, y, width, height]`; none: all of it). The buffer it replaces is released: ask [`Graphics::release_fence`] for it.
    /// Video is converted with the next frame, and may be written to again after that frame.
    /// Allocates: only the first time it sees a buffer, and video when its size changes.
    pub fn show_buffer(&mut self, ui: &mut Ui, picture: PictureId, buffer: BufferId, damage: &[[i32; 4]]) -> Result<Shown, Error> {
        let at = buffer.0 as usize;
        if self.surfaces.buffers.get(at).and_then(Option::as_ref).is_none_or(|b| b.forgotten) { return Err(Error::InvalidInput); }
        let Some(video) = self.surfaces.buffers[at].as_ref().filter(|b| b.chroma.is_some()).map(|b| b.image) else { return self.show(ui, picture, at, false, damage); };
        let (own, _) = self.own(picture, TextureFormat::Rgba8Unorm, video.format, (video.width, video.height), false)?;
        let shown = self.show(ui, picture, own, true, damage)?;
        self.surfaces.pictures[picture.0 as usize].video = Some(at);
        Ok(shown)
    }

    /// The picture's own texture for a size and format, and whether it is the one on show already. With `steps` a picture that
    /// changes its size gets one with room to spare: a window being resized needs a new texture every `STEP` texels, not every frame.
    fn own(&mut self, picture: PictureId, texels: TextureFormat, code: u32, (mut width, mut height): (u32, u32), steps: bool) -> Result<(usize, bool), Error> {
        let own = self.surfaces.pictures.get_mut(picture.0 as usize).filter(|p| p.removed.is_none()).ok_or(Error::InvalidInput)?;
        let step = |n: u32| n.next_multiple_of(STEP);
        let fits = |has: u32, n: u32| has == n || steps && has == step(n);
        if let Some(at) = own.buffer.filter(|_| own.copied && own.image.format == code && fits(own.image.width, width) && fits(own.image.height, height)) { return Ok((at, true)); }
        if steps && own.copied && own.buffer.is_some() { (width, height) = (step(width), step(height)); }
        own.pass = None;
        let buffer = Buffer::new(texture(&self.device, texels, (width, height))?, code, true)?;
        Ok((self.surfaces.add(buffer), false))
    }

    /// Shows pixels of host memory in a picture: copies the damaged rows to the GPU, so the memory is free again on return.
    /// `damage` is in texels (none: all of it); a new size or format copies everything.
    /// Allocates: when the format changes, and when the size does, in steps.
    pub fn show_pixels(&mut self, ui: &mut Ui, picture: PictureId, pixels: &Pixels, damage: &[[i32; 4]]) -> Result<Shown, Error> {
        let (texels, code) = format(pixels.fourcc).filter(|(format, _)| matches!(format, TextureFormat::Bgra8Unorm | TextureFormat::Rgba8Unorm)).ok_or(Error::InvalidInput)?;
        let (width, height, stride) = (pixels.width as usize, pixels.height as usize, pixels.stride as usize);
        if width == 0 || height == 0 || stride % 4 != 0 || stride < width * 4 || pixels.bytes.len() < stride * (height - 1) + width * 4 { return Err(Error::InvalidInput); }
        let (at, kept) = self.own(picture, texels, code, (pixels.width, pixels.height), true)?;
        // Not known until all of it is there: a call that fails on the way leaves the next one to copy everything.
        let known = std::mem::take(&mut self.surfaces.pictures[picture.0 as usize].shown) == (pixels.width, pixels.height);
        let damage = if kept && known { damage } else { &[] };
        let target = self.surfaces.buffers[at].as_ref().ok_or(Error::State)?;
        // A filtered sample at the edge reaches one texel further, which must not show what an earlier size left there.
        let spare = (target.image.width as usize > width, target.image.height as usize > height);
        let target = &target.texture;
        let whole = [[0, 0, pixels.width as i32, pixels.height as i32]];
        let write = |x: usize, y: usize, w: usize, h: usize, from: (usize, usize)| be::write_texture(target, None, Origin { x: x as i64, y: y as i64, z: 0 },
            Extent { width: w as i64, height: h as i64, depth: 1 }, stride as i64, &pixels.bytes[from.1 * stride + from.0 * 4..]).map_err(|failure| refused(Error::Gpu, failure));
        for &[x, y, w, h] in if damage.is_empty() { &whole[..] } else { damage } {
            let (x0, y0) = (x.clamp(0, width as i32), y.clamp(0, height as i32));
            let (x1, y1) = (x.saturating_add(w).clamp(x0, width as i32), y.saturating_add(h).clamp(y0, height as i32));
            if x0 == x1 || y0 == y1 { continue; }
            let (x, y, w, h) = (x0 as usize, y0 as usize, (x1 - x0) as usize, (y1 - y0) as usize);
            write(x, y, w, h, (x, y))?;
            let (right, below) = (spare.0 && x + w == width, spare.1 && y + h == height);
            if right { write(width, y, 1, h, (width - 1, y))?; }
            if below { write(x, height, w, 1, (x, height - 1))?; }
            if right && below { write(width, height, 1, 1, (width - 1, height - 1))?; }
        }
        let shown = self.show(ui, picture, at, true, damage)?;
        self.surfaces.pictures[picture.0 as usize].shown = (pixels.width, pixels.height);
        Ok(shown)
    }

    /// Whether new content in `damage` (texels; none: all of it) of a picture could be seen, without showing any yet: a compositor
    /// asks for a frame with it, and calls [`Graphics::show_pixels`] once, with the newest content, right before drawing that frame.
    /// The place counts as damaged from now on.
    /// Allocates: never.
    pub fn damage_picture(&mut self, ui: &mut Ui, id: PictureId, damage: &[[i32; 4]]) -> Result<bool, Error> {
        let picture = self.surfaces.pictures.get(id.0 as usize).filter(|p| p.removed.is_none()).ok_or(Error::InvalidInput)?;
        let (mut rects, damage) = ([Rect::default(); 16], if damage.len() > 16 { &[][..] } else { damage });
        for (to, &[x, y, w, h]) in rects.iter_mut().zip(damage) { *to = Rect::new(x as f32, y as f32, w as f32, h as f32); }
        ui.damage_image(&picture.image, &rects[..damage.len()])
    }

    fn show(&mut self, ui: &mut Ui, id: PictureId, at: usize, copied: bool, damage: &[[i32; 4]]) -> Result<Shown, Error> {
        let picture = self.surfaces.pictures.get_mut(id.0 as usize).filter(|p| p.removed.is_none()).ok_or(Error::InvalidInput)?;
        let current = self.surfaces.buffers[at].as_ref().ok_or(Error::InvalidInput)?.image;
        let image = Image { vk_image_view: std::ptr::without_provenance_mut(picture.name), mtl_texture: be::NO_DEVICE, ..current };
        // After a frame that failed the renderer goes, or has gone: `renew` lends the next one every picture as it is then.
        if !self.stale { self.renderer.as_mut().ok_or(Error::State)?.redirect_image(&image, &current)?; }
        let rebuild = [image.width, image.height, image.format] != [picture.image.width, picture.image.height, picture.image.format];
        if picture.buffer != Some(at) { picture.pass = None; }
        (picture.image, picture.buffer, picture.copied, picture.video) = (image, Some(at), copied, None);
        let mut rects = [Rect::default(); 16];
        // More rectangles than that, or none: the whole picture.
        let rects = if rebuild || damage.len() > rects.len() { &[][..] } else {
            for (to, &[x, y, w, h]) in rects.iter_mut().zip(damage) { *to = Rect::new(x as f32, y as f32, w as f32, h as f32); }
            &rects[..damage.len()]
        };
        Ok(Shown { rebuild, visible: ui.damage_image(&image, rects)? })
    }

    /// The window is gone: the picture shows nothing (black where it was opaque) until the Ui is built without it, and its id is dead.
    /// Its buffer is released like a replaced one. After an error the id is dead too, and the buffer goes when the picture's place is
    /// taken again.
    /// Allocates: the first time, an empty texel.
    pub fn remove_picture(&mut self, ui: &mut Ui, id: PictureId) -> Result<(), Error> {
        let revision = ui.draw_revision();
        let shown = self.surfaces.pictures.get(id.0 as usize).filter(|p| p.removed.is_none()).ok_or(Error::InvalidInput)?.buffer.is_some();
        let emptied = if shown { self.blank().and_then(|blank| self.show(ui, id, blank, true, &[]).map(drop)) } else { Ok(()) };
        self.surfaces.pictures[id.0 as usize].removed = Some(revision);
        emptied
    }

    /// The texel a removed picture shows.
    fn blank(&mut self) -> Result<usize, Error> {
        if let Some(at) = self.surfaces.blank { return Ok(at); }
        let texture = texture(&self.device, TextureFormat::Rgba8Unorm, (1, 1))?;
        be::write_texture(&texture, None, Origin { x: 0, y: 0, z: 0 }, Extent { width: 1, height: 1, depth: 1 }, 4, &[0; 4]).map_err(|failure| refused(Error::Gpu, failure))?;
        let at = self.surfaces.add(Buffer::new(texture, Image::FORMAT_RGBA8 | Image::FORMAT_PREMULTIPLIED, false)?);
        self.surfaces.blank = Some(at);
        Ok(at)
    }
}
