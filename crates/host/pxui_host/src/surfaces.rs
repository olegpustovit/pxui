//! Images whose pixels other processes make: a compositor's windows. A [`BufferId`] is a client's dmabuf on the GPU; a
//! [`PictureId`] is the stable image the Ui paints, and shows one buffer, or pixels copied from shared memory, after another
//! without the Ui being rebuilt.
use crate::graphics_vulkan::Graphics;
use ogpu_core::backend as be;
use ogpu_core::dmabuf::{self, Dmabuf};
use ogpu_core::types::{Extent, Origin, TextureDescriptor, TextureFormat, TextureUsage};
use pxui::{Error, Image, Rect, Ui};
use std::os::fd::OwnedFd;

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

/// Pixels in host memory, such as a `wl_shm` buffer: rows `stride` bytes apart in a 32-bit DRM format, colours premultiplied.
#[derive(Clone, Copy, Debug)]
pub struct Pixels<'a> {
    pub width: u32,
    pub height: u32,
    pub fourcc: u32,
    pub stride: u32,
    pub bytes: &'a [u8],
}

struct Buffer {
    texture: be::Texture,
    image: Image,
    /// the last submission that may sample it
    used: u64,
    /// its owner is done with it: it goes once no picture shows it and no frame reads it
    forgotten: bool,
}

struct Picture {
    /// its address is the image's handle: unique while the picture's slot lives
    handle: Box<u8>,
    image: Image,
    buffer: Option<usize>,
    /// the buffer is the picture's own copy of shared memory
    copied: bool,
    /// the Ui's draw revision when it was removed: a Ui that has drawn since no longer paints it
    removed: Option<u64>,
}

#[derive(Default)]
pub(crate) struct Surfaces {
    buffers: Vec<Option<Buffer>>,
    pictures: Vec<Picture>,
    /// what a removed picture shows until the Ui stops painting it
    blank: Option<usize>,
}

/// The texture format of a DRM format, and its PXUI code with how the alpha channel is read.
fn format(fourcc: u32) -> Option<(TextureFormat, u32)> {
    let format = dmabuf::texture_format(fourcc)?;
    let code = match format {
        TextureFormat::Bgra8Unorm => Image::FORMAT_BGRA8,
        TextureFormat::Rgba8Unorm => Image::FORMAT_RGBA8,
        TextureFormat::Rgba16Float => Image::FORMAT_RGBA16F,
        _ => return None,
    };
    let opaque = matches!(fourcc, dmabuf::XRGB8888 | dmabuf::XBGR8888 | dmabuf::XBGR16161616F);
    Some((format, code | if opaque { Image::FORMAT_OPAQUE } else { Image::FORMAT_PREMULTIPLIED }))
}

fn image_of(texture: &be::Texture, format: u32) -> Result<Image, Error> {
    let native = be::native_texture(texture).map_err(|_| { let _ = be::destroy_texture(texture); Error::Gpu })?;
    Ok(Image { format, ..Image::rgba8(native.width, native.height, native.vk_image_view, native.mtl_texture) })
}

impl Surfaces {
    /// Every buffer on show may be read by the frame just submitted.
    pub(crate) fn submitted(&mut self, serial: u64) {
        for picture in &self.pictures {
            if let Some(buffer) = picture.buffer.and_then(|at| self.buffers[at].as_mut()) { buffer.used = serial; }
        }
    }

    /// Whether a frame should end in a fence for the buffers it reads.
    pub(crate) fn shares(&self) -> bool { self.pictures.iter().any(|p| p.buffer.is_some() && !p.copied) }

    fn add(&mut self, buffer: Buffer) -> usize {
        match self.buffers.iter().position(Option::is_none) {
            Some(at) => { self.buffers[at] = Some(buffer); at }
            None => { self.buffers.push(Some(buffer)); self.buffers.len() - 1 }
        }
    }

    pub(crate) fn retire(&mut self, completed: u64, renderer: &mut pxui::Renderer) -> Result<(), Error> {
        for at in 0..self.buffers.len() {
            let Some(buffer) = self.buffers[at].as_ref().filter(|b| b.forgotten && b.used <= completed) else { continue; };
            if self.pictures.iter().any(|p| p.buffer == Some(at)) { continue; }
            renderer.forget_image(&buffer.image, completed)?;
            let _ = be::destroy_texture(&buffer.texture);
            self.buffers[at] = None;
        }
        Ok(())
    }

    pub(crate) fn destroy(&mut self) {
        for buffer in self.buffers.drain(..).flatten() { let _ = be::destroy_texture(&buffer.texture); }
        self.pictures.clear();
    }
}

fn texture(device: &be::Device, format: TextureFormat, (width, height): (u32, u32)) -> Result<be::Texture, Error> {
    be::create_texture(device, TextureDescriptor {
        label: Some("pxui_host.picture".into()), width: width.into(), height: height.into(), depth: 1, mip_levels: 1, sample_count: 1,
        format, usage: vec![TextureUsage::TextureBinding, TextureUsage::TextureCopyDst],
    }).map_err(|_| Error::Gpu)
}

impl Graphics {
    /// The DRM formats and modifiers [`Graphics::import_buffer`] and [`Graphics::add_target`] accept (`Modifier::texture` and
    /// `Modifier::render`): what a compositor advertises to its clients and picks its own buffers from.
    /// Allocates: the list.
    pub fn dmabuf_formats(&self) -> Vec<dmabuf::Format> {
        let mut formats = be::dmabuf_formats(&self.device);
        formats.retain(|f| format(f.fourcc).is_some());
        formats
    }

    /// Imports a client's dmabuf to be shown in pictures. The fds stay the caller's; the import holds its own references.
    /// Formats without alpha are opaque, the others premultiplied, as Wayland has them.
    /// Allocates: the import. Attaching it later allocates nothing.
    pub fn import_buffer(&mut self, dmabuf: &Dmabuf) -> Result<BufferId, Error> {
        let (_, code) = format(dmabuf.fourcc).ok_or(Error::InvalidInput)?;
        let texture = be::import_dmabuf(&self.device, dmabuf, false).map_err(|_| Error::Gpu)?;
        let image = image_of(&texture, code)?;
        Ok(BufferId(self.surfaces.add(Buffer { texture, image, used: 0, forgotten: false }) as u32))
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
        be::import_sync_file(&self.queue, fence).map_err(|_| Error::Gpu)
    }

    /// A new picture. It has no image until something is shown in it.
    /// Allocates: the picture.
    pub fn add_picture(&mut self, ui: &Ui) -> Result<PictureId, Error> {
        let revision = ui.draw_revision();
        let pictures = &mut self.surfaces.pictures;
        // A slot whose image the Ui may still paint must not show another window.
        if let Some(at) = pictures.iter().position(|p| p.removed.is_some_and(|at| at != revision)) {
            let picture = &mut pictures[at];
            (picture.image, picture.buffer, picture.removed) = (Image::default(), None, None);
            return Ok(PictureId(at as u32));
        }
        pictures.push(Picture { handle: Box::new(0), image: Image::default(), buffer: None, copied: false, removed: None });
        Ok(PictureId(pictures.len() as u32 - 1))
    }

    /// The image to paint a picture with (`Paint::image_region`, `Ui::image`); `None` before anything was shown.
    /// Allocates: never.
    pub fn picture(&self, id: PictureId) -> Option<Image> {
        self.surfaces.pictures.get(id.0 as usize).filter(|p| p.removed.is_none() && p.buffer.is_some()).map(|p| p.image)
    }

    /// Shows `buffer` in a picture from the next frame on; `damage` is what differs from the buffer before it, in texels
    /// (`[x, y, width, height]`; none: all of it). The buffer it replaces is released: ask [`Graphics::release_fence`] for it.
    /// Allocates: only the first time it sees a buffer.
    pub fn show_buffer(&mut self, ui: &mut Ui, picture: PictureId, buffer: BufferId, damage: &[[i32; 4]]) -> Result<Shown, Error> {
        let at = buffer.0 as usize;
        if self.surfaces.buffers.get(at).and_then(Option::as_ref).is_none_or(|b| b.forgotten) { return Err(Error::InvalidInput); }
        self.show(ui, picture, at, false, damage)
    }

    /// Shows pixels of host memory in a picture: copies the damaged rows to the GPU, so the memory is free again on return.
    /// `damage` is in texels (none: all of it); a new size or format copies everything.
    /// Allocates: when the size or format changes.
    pub fn show_pixels(&mut self, ui: &mut Ui, picture: PictureId, pixels: &Pixels, damage: &[[i32; 4]]) -> Result<Shown, Error> {
        let (texels, code) = format(pixels.fourcc).filter(|(format, _)| *format != TextureFormat::Rgba16Float).ok_or(Error::InvalidInput)?;
        let (width, height, stride) = (pixels.width as usize, pixels.height as usize, pixels.stride as usize);
        if width == 0 || height == 0 || stride % 4 != 0 || stride < width * 4 || pixels.bytes.len() < stride * (height - 1) + width * 4 { return Err(Error::InvalidInput); }
        let own = self.surfaces.pictures.get(picture.0 as usize).filter(|p| p.removed.is_none()).ok_or(Error::InvalidInput)?;
        let kept = own.buffer.filter(|_| own.copied && own.image.width == pixels.width && own.image.height == pixels.height && own.image.format == code);
        let at = match kept {
            Some(at) => at,
            None => {
                let texture = texture(&self.device, texels, (pixels.width, pixels.height))?;
                let image = image_of(&texture, code)?;
                self.surfaces.add(Buffer { texture, image, used: 0, forgotten: true })
            }
        };
        let target = &self.surfaces.buffers[at].as_ref().ok_or(Error::State)?.texture;
        let whole = [[0, 0, pixels.width as i32, pixels.height as i32]];
        for &[x, y, w, h] in if damage.is_empty() || kept.is_none() { &whole[..] } else { damage } {
            let (x0, y0) = (x.clamp(0, width as i32), y.clamp(0, height as i32));
            let (x1, y1) = (x.saturating_add(w).clamp(x0, width as i32), y.saturating_add(h).clamp(y0, height as i32));
            if x0 == x1 || y0 == y1 { continue; }
            be::write_texture(target, None, Origin { x: x0.into(), y: y0.into(), z: 0 },
                Extent { width: (x1 - x0).into(), height: (y1 - y0).into(), depth: 1 }, stride as i64,
                &pixels.bytes[y0 as usize * stride + x0 as usize * 4..]).map_err(|_| Error::Gpu)?;
        }
        self.show(ui, picture, at, true, damage)
    }

    fn show(&mut self, ui: &mut Ui, id: PictureId, at: usize, copied: bool, damage: &[[i32; 4]]) -> Result<Shown, Error> {
        let picture = self.surfaces.pictures.get_mut(id.0 as usize).filter(|p| p.removed.is_none()).ok_or(Error::InvalidInput)?;
        let current = self.surfaces.buffers[at].as_ref().ok_or(Error::InvalidInput)?.image;
        let image = Image { vk_image_view: std::ptr::from_mut(&mut *picture.handle).cast(), ..current };
        self.renderer.as_mut().ok_or(Error::State)?.redirect_image(&image, &current)?;
        let rebuild = [image.width, image.height, image.format] != [picture.image.width, picture.image.height, picture.image.format];
        (picture.image, picture.buffer, picture.copied) = (image, Some(at), copied);
        let mut rects = [Rect::default(); 16];
        // More rectangles than that, or none: the whole picture.
        let rects = if rebuild || damage.len() > rects.len() { &[][..] } else {
            for (to, &[x, y, w, h]) in rects.iter_mut().zip(damage) { *to = Rect::new(x as f32, y as f32, w as f32, h as f32); }
            &rects[..damage.len()]
        };
        Ok(Shown { rebuild, visible: ui.damage_image(&image, rects)? })
    }

    /// The window is gone: the picture shows nothing (black where it was opaque) until the Ui is built without it, and its id is dead. Its buffer is released like a replaced one.
    /// Allocates: the first time, an empty texel.
    pub fn remove_picture(&mut self, ui: &mut Ui, id: PictureId) -> Result<(), Error> {
        let blank = match self.surfaces.blank {
            Some(at) => at,
            None => {
                let texture = texture(&self.device, TextureFormat::Rgba8Unorm, (1, 1))?;
                be::write_texture(&texture, None, Origin { x: 0, y: 0, z: 0 }, Extent { width: 1, height: 1, depth: 1 }, 4, &[0; 4]).map_err(|_| Error::Gpu)?;
                let image = image_of(&texture, Image::FORMAT_RGBA8 | Image::FORMAT_PREMULTIPLIED)?;
                let at = self.surfaces.add(Buffer { texture, image, used: 0, forgotten: false });
                self.surfaces.blank = Some(at);
                at
            }
        };
        let revision = ui.draw_revision();
        let shown = self.surfaces.pictures.get(id.0 as usize).filter(|p| p.removed.is_none()).ok_or(Error::InvalidInput)?.buffer.is_some();
        if shown { self.show(ui, id, blank, true, &[])?; }
        self.surfaces.pictures[id.0 as usize].removed = Some(revision);
        Ok(())
    }
}
