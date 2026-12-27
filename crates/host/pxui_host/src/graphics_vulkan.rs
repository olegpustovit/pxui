//! Vulkan presentation for a Wayland window: same public Graphics API as the Metal host.
use ogpu_core::backend as be;
use ogpu_core::backend::{AcquireResult, ColorAttachment, RenderEncoder, RenderTarget, Surface};
use ogpu_core::render_pass::{Load, Store};
use ogpu_core::surface::{Configuration, Format, PresentMode};
use ogpu_core::types::{TextureDescriptor, TextureFormat, TextureUsage};
use pxui::{Commands, DamageList, Error, Gpu, Image, Pass, PxuiTargetDesc, Rect, Renderer, Ui};
use pxui_wayland::{Extent, Window};
use std::os::fd::{AsFd, OwnedFd};
use crate::surfaces::Surfaces;
use crate::refused;
use ogpu_core::dmabuf::Dmabuf;

const TARGET_RGBA8: u32 = 1;
const TARGET_BGRA8: u32 = 2;

fn gpu(native: be::NativeDevice) -> Gpu {
    Gpu {
        size: native.size, backend: native.backend, instance: native.instance,
        physical_device: native.physical_device, device: native.device, queue: native.queue,
        queue_family: native.queue_family, api_version: native.api_version, features: native.features,
        get_instance_proc_addr: native.get_instance_proc_addr, pipeline_cache: native.pipeline_cache,
        mtl_device: native.mtl_device, wl_display: native.wl_display, wl_surface: native.wl_surface,
        metal_layer: native.metal_layer, hwnd: native.hwnd, owner_token: native.owner_token,
        release_owner: native.release_owner,
    }
}

/// Opens the Vulkan device while the app opens its window and UI, and compiles the UI's pipelines, which takes NVIDIA's driver 100 ms;
/// [`Graphics`] then takes the device. Keep this until after it: see [`ogpu_vulkan::backend::Warmup`], whose methods these are.
pub struct VulkanWarmup(ogpu_vulkan::backend::Warmup);

impl VulkanWarmup {
    pub fn start() -> Option<Self> { Self::start_with_cache(None) }
    pub fn start_with_cache(cache: Option<ogpu_vulkan::backend::Cache>) -> Option<Self> { Self::open(cache, false) }
    pub fn start_for_two(cache: Option<ogpu_vulkan::backend::Cache>) -> Option<Self> { Self::open(cache, true) }
    fn open(cache: Option<ogpu_vulkan::backend::Cache>, two: bool) -> Option<Self> { ogpu_vulkan::backend::Warmup::start_prepared(cache, two, compile).map(Self) }
    pub fn ready(&self) -> bool { self.0.ready() }
    pub fn opened(&self) -> bool { self.0.opened() }
    pub fn take_second(&self) -> Option<ogpu_vulkan::vulkan::Device> { self.0.take_second() }
    pub fn when_ready(&self, wake: Box<dyn FnOnce() + Send>) { self.0.when_ready(wake); }
    pub fn when_opened(&self, wake: Box<dyn FnOnce() + Send>) { self.0.when_opened(wake); }
}

/// Makes a renderer like the one a window or a screen gets and drops it: its pipelines stay in the device's cache. If this fails, that
/// one compiles them.
fn compile(native: be::NativeDevice) {
    let Ok(ui) = Ui::new(&pxui::UiDesc::DEFAULT) else { return };
    drop(Renderer::new_with_target_record(&ui, gpu(native), PxuiTargetDesc { format: TARGET_BGRA8, ..PxuiTargetDesc::default() }));
}

/// Frames the GPU may still be busy with when the next one is recorded; the renderer keeps one more copy of what it writes.
const IN_FLIGHT: usize = 2;

/// A submitted frame: the backend's epoch for the renderer's serial, and its sync_file when something shared was in it.
struct Flight { epoch: i64, serial: u64, fence: Option<OwnedFd> }

/// A dmabuf [`Graphics::render_to`] draws into: one of an output's scanout buffers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TargetId(u32);

#[path = "capture.rs"]
mod capture;
pub use capture::{CaptureLayer, CaptureReader, CaptureId};

/// A pointer to paint over the targets, see [`Graphics::set_pointer`].
#[derive(Clone, Copy, Debug)]
pub struct Pointer {
    /// Its pixels are `side` by `side`, at most 256 each way.
    pub side: u32,
    /// Its top left in the targets' pixels. It may lie partly off them.
    pub at: (i32, i32),
    /// Changes with the pixels.
    pub image: u64,
}

const POINTER_SIDE: u32 = 256;

struct PointerState {
    texture: be::Texture,
    /// what is in the texture
    image: Option<u64>,
    /// the part of it, from its top left, that shows anything
    size: (u32, u32),
    at: Option<(i32, i32)>,
    /// the frame drawn last does not have it so
    changed: bool,
    /// where that frame has it: empty for nowhere
    shown: Rect,
}

struct Target {
    /// Where its pointer is painted, in its pixels: empty for none.
    pointer: Rect,
    texture: be::Texture,
    /// what the canvas changed since this buffer was last written, in pixels
    stale: DamageList,
    used: u64,
    /// the passes that draw straight into it, when there is no canvas
    passes: Passes,
}

/// A frame drawn into a target.
#[derive(Debug)]
pub struct Drawn {
    /// Signals when the GPU has finished the frame: the plane's `IN_FENCE_FD`. `None` when the driver has no sync_file fences
    /// or was done before one was asked for; the frame is finished then.
    pub fence: Option<OwnedFd>,
    /// What differs from the frame before, in pixels: the plane's `FB_DAMAGE_CLIPS`.
    pub damage: DamageList,
}

pub struct Graphics {
    images: crate::images::ImageCache,
    pub(crate) surfaces: Surfaces,
    targets: Vec<Option<Target>>,
    captures: Vec<Option<capture::Destination>>,
    layered: Option<capture::Composite>,
    composed_last: bool,
    flights: [Option<Flight>; IN_FLIGHT],
    /// pixels per point of a windowless canvas
    scale: f32,
    /// what the last frame changed on the canvas, in pixels
    drawn_px: DamageList,
    pub(crate) renderer: Option<Renderer>,
    pub(crate) device: be::Device,
    pub(crate) queue: be::Queue,
    surface: Option<Surface>,
    frame: Option<be::Frame>,
    commands: Option<be::Commands>,
    passes: Passes,
    /// The picture of the last frame. None when frames are drawn straight into the targets: [`Graphics::scanout`].
    canvas: Option<be::Texture>,
    /// the canvas's, or the targets'
    format: TextureFormat,
    /// the target drawn last
    last: Option<usize>,
    composed: Option<be::Texture>,
    extent: Extent,
    submission: u64,
    completed: u64,
    acquire_wall: std::time::Duration,
    held: Option<DamageList>,
    pointer: Option<Box<PointerState>>,
    /// The place among the frames in flight of the one being recorded.
    recording: usize,
    full_damage: bool,
    no_cull: bool,
    no_layers: bool,
    present_debt: bool,
    /// a frame has taken the place of one that waited for this refresh
    overtook: bool,
    presented_revision: Option<u64>,
    canvas_pending: bool,
    hidden: bool,
    /// A frame the renderer recorded never ran: it believes the GPU holds what that frame would have brought, so another
    /// renderer takes its place before the next one.
    pub(crate) stale: bool,
    check: Option<be::Texture>,
    extras: Vec<be::Texture>,
}

/// One pass for each texture: whole and partial frames differ only in its load and clear.
#[derive(Default)]
struct Passes {
    target: RenderTarget,
    canvas: Option<be::PreparedRenderTarget>,
    composite: Option<be::PreparedRenderTarget>,
}

fn configuration(window: &mut Window) -> Configuration {
    let extent = window.extent();
    Configuration {
        logical_width: extent.logical.0,
        logical_height: extent.logical.1,
        physical_width: extent.drawable.0,
        physical_height: extent.drawable.1,
        format: Format::Bgra8Unorm,
        present_mode: if window.vsync() { PresentMode::Fifo } else { PresentMode::Immediate },
        max_acquired: 1,
        layer: window.token().ok(),
    }
}

fn offscreen(device: &be::Device, (w, h): (i64, i64), format: TextureFormat) -> Result<be::Texture, Error> {
    be::create_texture(device, TextureDescriptor {
        label: Some("pxui_host.canvas".into()), width: w, height: h, depth: 1, mip_levels: 1, sample_count: 1,
        format,
        usage: vec![TextureUsage::RenderAttachment, TextureUsage::TextureBinding, TextureUsage::TextureCopySrc],
    }).map_err(|failure| refused(Error::Gpu, failure))
}

impl Graphics {
    /// A hidden Wayland window still has a drawable offscreen canvas.
    pub fn can_draw(&self) -> bool {
        // Without one after a frame that failed: the next frame makes it.
        self.renderer.is_some() || self.stale
    }

    pub fn open(window: &mut Window, ui: &mut Ui) -> Result<Self, Error> {
        pxui_wayland::configure_native_process().map_err(|_| Error::Host("could not configure the Wayland process"))?;
        let extent = window.extent();
        let configuration = window.visible().unwrap_or(true).then(|| configuration(window));
        Self::create(ui, extent, window.scale() as f32, configuration, true)
    }

    /// Graphics without a window: a canvas of `size` pixels, `scale` of them to a point, that [`Graphics::render`] draws and
    /// [`Graphics::render_to`] also copies into dmabufs.
    pub fn headless(ui: &mut Ui, size: (u32, u32), scale: f32) -> Result<Self, Error> {
        Self::windowless_host(ui, size, scale, true)
    }

    /// Graphics for a screen's scanout buffers alone: [`Graphics::render_to`] draws straight into them, so no canvas is held and
    /// nothing is copied. Targets are XRGB8888 or ARGB8888. [`Graphics::render`] has nowhere to draw and fails;
    /// [`Graphics::read_canvas`] reads the target drawn last. Opening them and adding targets shows nothing, so the processor may go on
    /// painting (`Ui::draw_pixels`, the screen's `present_pixels`) until the first frame drawn here is presented; that one is whole.
    pub fn scanout(ui: &mut Ui, size: (u32, u32), scale: f32) -> Result<Self, Error> {
        Self::windowless_host(ui, size, scale, false)
    }

    fn windowless_host(ui: &mut Ui, size: (u32, u32), scale: f32, canvas: bool) -> Result<Self, Error> {
        let mut host = Self::create(ui, windowless(size, scale)?, scale, None, canvas)?;
        host.hidden = false;
        host.no_layers = true;
        ui.set_promotion(false);
        Ok(host)
    }

    fn create(ui: &mut Ui, extent: Extent, scale: f32, configuration: Option<Configuration>, canvas: bool) -> Result<Self, Error> {
        ogpu_core::impl_::select(ogpu_core::impl_::Impl {
            backend: ogpu_vulkan::impl_::BACKEND,
            create_driver: ogpu_vulkan::backend::create_for_ui,
            live_handles: ogpu_vulkan::impl_::live_handles,
        });
        let driver = ogpu_core::impl_::create_driver().map_err(|failure| refused(Error::Host("could not create graphics driver"), failure))?;
        let device = be::create_device(driver).map_err(|failure| refused(Error::Host("could not create graphics device"), failure))?;
        let queue = match be::create_queue(&device) {
            Ok(queue) => queue,
            Err(failure) => { let _ = be::destroy_device(&device); return Err(crate::refused(Error::Host("could not create graphics queue"), failure)); }
        };
        let hidden = configuration.is_none();
        let surface = match configuration {
            None => None,
            Some(configuration) => Some(be::create_surface(&device, configuration).map_err(|failure| refused(Error::Host("could not create surface"), failure))?),
        };
        let format = if canvas { TextureFormat::Rgba8Unorm } else { TextureFormat::Bgra8Unorm };
        let canvas = if canvas { Some(offscreen(&device, extent.drawable, format)?) } else { None };
        let native = be::native_leased(&device).map_err(|failure| refused(Error::Host("could not lease graphics device"), failure))?;
        let renderer = Renderer::new_with_target_record(
            ui,
            gpu(native),
            PxuiTargetDesc { format: if canvas.is_some() { TARGET_RGBA8 } else { TARGET_BGRA8 }, ..PxuiTargetDesc::default() },
        )?;
        let host = Self {
            images: crate::images::ImageCache::default(), surfaces: Surfaces::default(), targets: Vec::new(),
            captures: Vec::new(), layered: None, composed_last: false,
            flights: [const { None }; IN_FLIGHT], scale, drawn_px: DamageList::default(), renderer: Some(renderer), device, queue, surface,
            frame: None, commands: None, passes: Passes::default(),
            canvas, format, last: None, composed: None, extent, submission: 0, completed: 0, acquire_wall: std::time::Duration::ZERO,
            held: None,
            pointer: None,
            recording: 0,
            full_damage: std::env::var_os("PXUI_FULL_DAMAGE").as_deref() == Some(std::ffi::OsStr::new("1")),
            no_cull: std::env::var_os("PXUI_NO_CULL").as_deref() == Some(std::ffi::OsStr::new("1")),
            no_layers: std::env::var_os("PXUI_NO_LAYERS").as_deref() == Some(std::ffi::OsStr::new("1")),
            present_debt: false, overtook: false, presented_revision: None, canvas_pending: false, hidden, stale: false,
            check: None, extras: Vec::new(),
        };
        ui.set_promotion(!host.no_layers);
        Ok(host)
    }

    pub fn images(&self) -> &pxui::images::Images { &self.images.descriptors }
    #[cfg(test)]
    pub(crate) fn retired_images(&self) -> usize { self.images.retired() }
    /// Cached GPU image texel bytes, including mip levels and excluding pending retirements.
    pub fn resident_image_bytes(&self) -> usize { self.images.resident_bytes() }

    /// Reads the surface's texture counters without waiting for drawing or acquiring a drawable.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// fn sample(graphics: &pxui_host::Graphics) -> pxui_host::RendererMemory { graphics.renderer_memory() }
    /// let _ = sample;
    /// ```
    pub fn renderer_memory(&self) -> crate::RendererMemory {
        let retained_canvas_bytes = self.canvas.iter().chain(self.composed.as_ref()).map(|texture| {
            let desc = be::texture_descriptor(texture);
            (desc.width as u64).saturating_mul(desc.height as u64).saturating_mul(4)
        }).sum();
        crate::RendererMemory {
            atlas_texture_bytes: self.renderer.as_ref().map_or(0, Renderer::atlas_texture_bytes),
            retained_canvas_bytes,
            drawable_bytes: self.surface.as_ref().map_or(0, be::drawable_bytes),
        }
    }
    /// Sets the byte budget for cached GPU image texels, including mip levels.
    /// Call before requesting images to use a smaller budget. The default is 128 MiB.
    /// Accepts 4 bytes through the default and returns `Error::State` if the budget is
    /// below the active cache size. An image that exceeds the budget returns
    /// `Error::InvalidInput` on upload. Driver padding and textures awaiting a fence
    /// are outside this budget.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// fn configure(graphics: &mut pxui_host::Graphics) -> Result<(), pxui::Error> {
    ///     graphics.set_image_byte_limit(24 * 1024 * 1024)
    /// }
    /// let _ = configure;
    /// ```
    pub fn set_image_byte_limit(&mut self, bytes: usize) -> Result<(), pxui::Error> {
        self.images.set_byte_limit(bytes)
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn image_texture(&self, id: usize) -> Option<&be::Texture> { self.images.texture(id) }

    /// Whether the GPU has every frame there is a place for.
    #[cfg(test)]
    pub(crate) fn busy(&self) -> bool { self.flights.iter().all(Option::is_some) }

    pub fn configure_images(&mut self, density: f32, max_pixels: u32) -> Result<(), pxui::Error> {
        self.images.configure(density, max_pixels)
    }
    pub fn set_full_damage(&mut self, full: bool) { self.full_damage = full; }
    pub fn set_no_cull(&mut self, no_cull: bool) { self.no_cull = no_cull; }
    pub fn set_no_layers(&mut self, ui: &mut Ui, no_layers: bool) {
        if self.no_layers != no_layers {
            self.no_layers = no_layers;
            ui.set_promotion(!no_layers);
            self.held = Some(DamageList::full(Rect::default()));
        }
    }

    fn reconfigure(&mut self, window: &mut Window) -> Result<(), Error> {
        let scale = window.scale() as f32;
        if window.extent() == self.extent { self.scale = scale; return Ok(()); }
        if let Some(surface) = &self.surface {
            be::configure(surface, configuration(window)).map_err(|failure| refused(Error::Host("could not reconfigure surface"), failure))?;
        }
        self.set_extent(window.extent())?;
        self.scale = scale;
        Ok(())
    }

    /// Gives a windowless canvas another size: a mode change. Targets of the old size are removed first.
    /// After an error the size and scale are as before.
    pub fn resize(&mut self, size: (u32, u32), scale: f32) -> Result<(), Error> {
        let extent = windowless(size, scale)?;
        if self.targets.iter().any(Option::is_some) && extent.drawable != self.extent.drawable { return Err(Error::State); }
        if self.scale == scale && extent == self.extent { return Ok(()); }
        self.set_extent(extent)?;
        self.scale = scale;
        Ok(())
    }

    fn set_extent(&mut self, extent: Extent) -> Result<(), Error> {
        // The new canvas comes before anything goes: without room for it, all stays as it was.
        let canvas = match self.canvas { Some(_) => Some(offscreen(&self.device, extent.drawable, self.format)?), None => None };
        self.extent = extent;
        self.passes = Passes::default();
        if let Some(target) = self.composed.take() { let _ = be::destroy_texture(&target); }
        if let Some(old) = std::mem::replace(&mut self.canvas, canvas) { let _ = be::destroy_texture(&old); }
        self.held = Some(DamageList::full(Rect::new(0.0, 0.0, self.extent.logical.0 as f32, self.extent.logical.1 as f32)));
        Ok(())
    }

    fn pass(commands: &be::Commands, encoder: &RenderEncoder, size: [u32; 2], scale: f32) -> Result<Pass, Error> {
        let commands = be::native_commands(commands).map_err(|failure| refused(Error::Host("could not read command buffer"), failure))?;
        let native = be::native_pass(encoder).map_err(|failure| refused(Error::Host("could not read render pass"), failure))?;
        Ok(Pass {
            size: core::mem::size_of::<Pass>() as u32,
            vk_command_buffer: native.vk_command_buffer,
            mtl_render_encoder: native.mtl_render_encoder,
            width_px: size[0], height_px: size[1], scale,
            mtl_command_buffer: commands.mtl_command_buffer,
            ..Pass::default()
        })
    }

    pub fn draw(&mut self, window: &mut Window, ui: &Ui, trace: Option<&mut [u64; 4]>) -> Result<bool, Error> {
        self.draw_inner(window, ui, trace, false, false)
    }
    /// The same for a frame that shows what a key or a click just did. While the last frame waits for the next refresh, this one takes
    /// its place there instead of waiting for the refresh after it. That goes once in each refresh; then it waits like any other.
    /// Only a window opened without `vsync` replaces frames: with it they queue, and this is `draw`. Frame callbacks set the pace of both.
    pub fn draw_now(&mut self, window: &mut Window, ui: &Ui) -> Result<bool, Error> {
        // New pixels in a picture leave the revision as it was, and are only damage.
        let overtakes = !window.vsync() && !window.frame_ready() && !self.overtook
            && (self.presented_revision != Some(ui.draw_revision()) || self.wants_render(ui));
        let drawn = self.draw_inner(window, ui, None, false, overtakes)?;
        self.overtook |= overtakes && drawn;
        Ok(drawn)
    }
    /// Draws a full frame, offscreen while the window is hidden.
    pub fn draw_forced(&mut self, window: &mut Window, ui: &Ui, trace: Option<&mut [u64; 4]>) -> Result<bool, Error> {
        self.draw_inner(window, ui, trace, true, false)
    }

    /// Keeps what this build changed until a frame shows it. For a build that another follows before the next draw.
    /// Allocates: never.
    pub fn hold(&mut self, ui: &Ui) {
        let viewport = Rect::new(0.0, 0.0, self.extent.logical.0 as f32, self.extent.logical.1 as f32);
        let reported = ui.damage_list();
        let count_rects = usize::from(reported.count);
        if reported.full != 0 || count_rects > reported.rects.len() || (self.full_damage && count_rects != 0) {
            self.held = Some(DamageList::full(viewport));
        } else if count_rects != 0 {
            let held = self.held.get_or_insert_with(DamageList::default);
            for &[x, y, w, h] in &reported.rects[..count_rects] {
                held.add(Rect::new(x, y, w, h), viewport);
            }
        }
    }

    fn draw_inner(&mut self, window: &mut Window, ui: &Ui, trace: Option<&mut [u64; 4]>, force: bool, overtakes: bool) -> Result<bool, Error> {
        self.acquire_wall = std::time::Duration::ZERO;
        let count = || if trace.is_some() { mem_sys::local_alloc_count() } else { 0 };
        let before = count();
        if self.hidden {
            if window.visible().map_err(|_| Error::State)? {
                // The first present maps a window opened hidden, even if its canvas is unchanged.
                self.surface = Some(
                    be::create_surface(&self.device, configuration(window))
                        .map_err(|failure| refused(Error::Host("could not create surface"), failure))?,
                );
                self.hidden = false;
                self.present_debt = true;
            } else if !force {
                return Ok(false);
            }
        }
        let ready = window.frame_ready();
        if ready { self.overtook = false; }
        if self.surface.is_some() && !ready && !force && !overtakes {
            // Its damage is gone by the next build, and only `needs_present` brings the host back once the callback comes.
            self.hold(ui);
            self.present_debt |= self.presented_revision != Some(ui.draw_revision());
            return Ok(false);
        }
        self.reconfigure(window)?;
        let size = [self.extent.drawable.0 as u32, self.extent.drawable.1 as u32];
        let viewport = Rect::new(0.0, 0.0, self.extent.logical.0 as f32, self.extent.logical.1 as f32);
        if size[0] == 0 || size[1] == 0 { self.held = Some(DamageList::full(viewport)); return Ok(false); }
        self.hold(ui);
        let revision = ui.draw_revision();
        let promoted = ui.promoted();
        let has_layers = !self.no_layers && !promoted.is_empty();
        let wanted = revision != self.presented_revision.unwrap_or(u64::MAX)
            || force
            || self.held.is_some()
            || self.present_debt
            || self.canvas_pending;
        if !wanted { return Ok(false); }
        // A frame the damage list says nothing about: forced, the first one, or a present still owed.
        if force || self.held.is_none() || self.presented_revision.is_none() { self.held = Some(DamageList::full(viewport)); }

        let frame = match self.surface.as_ref() {
            Some(surface) => match be::acquire_sync_reusing(surface, &mut self.frame).map_err(|failure| refused(Error::Host("could not acquire swapchain image"), failure))? {
                AcquireResult::Acquired(frame) => Some(frame),
                _ => return Ok(false),
            },
            None => None,
        };

        let mut prepared_count = before;
        let present = frame.as_ref().map(|frame| (window, frame));
        if let Err(error) = self.submit(ui, None, present, has_layers, &mut || prepared_count = count()) {
            if let Some(frame) = &frame { let _ = be::discard(frame); }
            return Err(error);
        }
        self.presented_revision = Some(revision);
        self.present_debt = false;
        let after = count();
        if let Some(trace) = trace {
            *trace = [prepared_count - before, 0, after - prepared_count, 0];
        }
        Ok(true)
    }

    /// Draws what changed since the last frame into the canvas; false when nothing did, and nothing was submitted.
    /// Allocates: never on a warm frame.
    pub fn render(&mut self, ui: &Ui) -> Result<bool, Error> {
        self.windowless(ui, None)
    }

    /// Adds a scanout buffer the size of the canvas. Its format needs `Modifier::render` in [`Graphics::dmabuf_formats`].
    /// Allocates: the import.
    pub fn add_target(&mut self, dmabuf: &Dmabuf) -> Result<TargetId, Error> {
        if (i64::from(dmabuf.width), i64::from(dmabuf.height)) != self.extent.drawable { return Err(Error::InvalidInput); }
        let texture = be::import_dmabuf(&self.device, dmabuf, true).map_err(|failure| refused(Error::Gpu, failure))?;
        if self.canvas.is_none() && be::texture_descriptor(&texture).format != self.format { let _ = be::destroy_texture(&texture); return Err(Error::InvalidInput); }
        let target = Some(Target { texture, stale: DamageList::full(self.canvas_px()), used: 0, passes: Passes::default(), pointer: Rect::default() });
        let at = match self.targets.iter().position(Option::is_none) {
            Some(at) => { self.targets[at] = target; at }
            None => { self.targets.push(target); self.targets.len() - 1 }
        };
        Ok(TargetId(at as u32))
    }

    /// Drops a target once the GPU has finished writing it. The dmabuf's memory lives on with the caller's fds.
    pub fn remove_target(&mut self, id: TargetId) -> Result<(), Error> {
        let mut target = self.targets.get_mut(id.0 as usize).and_then(Option::take).ok_or(Error::InvalidInput)?;
        if self.last == Some(id.0 as usize) { self.last = None; }
        target.passes = Passes::default();
        be::destroy_texture(&target.texture).map_err(|failure| refused(Error::Gpu, failure))
    }

    /// Draws what changed and brings `target` up to date with it: only what changed since that buffer was last written is copied,
    /// so buffers may take turns in any order. `None` when nothing changed: the buffer on screen is still right. The caller must
    /// not pass a buffer that is being scanned out.
    /// Allocates: never on a warm frame.
    pub fn render_to(&mut self, ui: &Ui, target: TargetId) -> Result<Option<Drawn>, Error> {
        let at = target.0 as usize;
        if self.targets.get(at).is_none_or(Option::is_none) { return Err(Error::InvalidInput); }
        if !self.windowless(ui, Some(at))? { return Ok(None); }
        Ok(Some(Drawn { fence: self.fence_for(self.submission)?, damage: self.drawn_px }))
    }

    /// The pointer to paint over the targets from the next [`Graphics::render_to`] on, or none, for a screen with no cursor
    /// plane. A frame is drawn for a change of it alone too, and copies nothing but the two places. From the first call
    /// with one, frames are made in a canvas and copied to the targets: [`Graphics::read_canvas`] and
    /// [`Graphics::capture_to`] never have the pointer in them. Give it anew before every frame that is to move it.
    /// The bytes are its pixels: premultiplied ARGB8888, `side` to a row.
    /// Allocates: the canvas and the pointer's texture, the first time.
    pub fn set_pointer(&mut self, pointer: Option<(&[u8], Pointer)>) -> Result<(), Error> {
        if self.surface.is_some() { return Err(Error::State); }
        if let Some((pixels, p)) = pointer && (p.side == 0 || p.side > POINTER_SIDE || pixels.len() < (p.side * p.side * 4) as usize) { return Err(Error::InvalidInput); }
        if self.pointer.is_none() {
            if pointer.is_none() { return Ok(()); }
            if self.layered.is_none() { self.layered = Some(capture::Composite::new(&self.device).map_err(|failure| refused(Error::Gpu, failure))?); }
            let texture = be::create_texture(&self.device, TextureDescriptor {
                label: Some("pxui_host.pointer".into()), width: POINTER_SIDE.into(), height: POINTER_SIDE.into(), depth: 1,
                mip_levels: 1, sample_count: 1, format: TextureFormat::Bgra8Unorm,
                usage: vec![TextureUsage::TextureBinding, TextureUsage::TextureCopyDst],
            }).map_err(|failure| refused(Error::Gpu, failure))?;
            if self.canvas.is_none() {
                match offscreen(&self.device, self.extent.drawable, self.format) {
                    Ok(canvas) => self.canvas = Some(canvas),
                    Err(error) => { let _ = be::destroy_texture(&texture); return Err(error); }
                }
                self.passes = Passes::default();
                self.damage_all();
            }
            self.pointer = Some(Box::new(PointerState { texture, image: None, size: (0, 0), at: None, changed: false, shown: Rect::default() }));
        }
        let state = self.pointer.as_mut().expect("just made");
        let at = pointer.map(|(_, p)| p.at);
        if let Some((pixels, p)) = pointer && state.image != Some(p.image) {
            use ogpu_core::types::{Extent, Origin};
            let side = i64::from(p.side);
            be::write_texture(&state.texture, None, Origin { x: 0, y: 0, z: 0 }, Extent { width: side, height: side, depth: 1 }, side * 4,
                &pixels[..(p.side * p.side * 4) as usize]).map_err(|failure| refused(Error::Gpu, failure))?;
            // Only what shows anything is drawn, copied back and reported: a picture is mostly clear.
            let mut size = (0, 0);
            for (y, row) in pixels.chunks_exact(p.side as usize * 4).take(p.side as usize).enumerate() {
                if let Some(x) = row.chunks_exact(4).rposition(|pixel| pixel != [0; 4]) { size = (size.0.max(x as u32 + 1), y as u32 + 1); }
            }
            (state.image, state.size, state.changed) = (Some(p.image), size, true);
        }
        if state.at != at { (state.at, state.changed) = (at, true); }
        Ok(())
    }

    /// Draws the whole canvas again with the next frame, whatever changed.
    pub fn damage_all(&mut self) { self.held = Some(DamageList::full(Rect::new(0.0, 0.0, self.extent.logical.0 as f32, self.extent.logical.1 as f32))); }

    /// Gives back memory only frames in a row need. For a program that has drawn nothing for a while.
    pub fn trim(&mut self) -> Result<(), Error> {
        self.reap()?;
        be::trim(&self.device);
        Ok(())
    }

    /// Whether another [`Graphics::trim`] a moment later can give back more. One call cannot free what the GPU has not finished
    /// with, nor what waits behind an upload it has only just sent: a program that stays idle asks again until this is false.
    /// Allocates: never.
    pub fn wants_trim(&self) -> bool { be::wants_trim(&self.device) }

    /// Frees no large upload memory for `duration` from now. For a compositor whose client has just ended: the driver keeps a
    /// free waiting while it tears that program down, and a frame must not wait with it. Clients that end all the time hold neither
    /// much of it nor any for long, and `trim` frees it all the same.
    pub fn hold_reclaim(&mut self, duration: std::time::Duration) { be::hold_reclaim(&self.device, duration); }

    /// Frames no longer free what was destroyed before them, such as a client's buffers, which can keep the driver for
    /// milliseconds. Call [`Graphics::collect`] once each picture is on its way; with more than a dozen things waiting a frame
    /// frees them after all.
    /// Allocates: never.
    pub fn free_between_frames(&mut self) { be::free_between_frames(&self.device); }

    /// Frees what was destroyed and the GPU has finished with. Never waits for the GPU.
    /// Allocates: never.
    pub fn collect(&mut self) -> Result<(), Error> {
        self.reap()?;
        be::retire(&self.queue, be::completed_epoch(&self.queue) as u64).map_err(|failure| refused(Error::Host("could not free graphics memory"), failure))
    }

    /// Whether a frame would draw anything.
    pub fn wants_render(&mut self, ui: &Ui) -> bool {
        self.hold(ui);
        self.held.is_some() || self.pointer.as_ref().is_some_and(|pointer| pointer.changed)
    }

    /// Submits a frame; `false` when the canvas is up to date.
    fn windowless(&mut self, ui: &Ui, target: Option<usize>) -> Result<bool, Error> {
        if self.surface.is_some() || (self.canvas.is_none() && target.is_none()) { return Err(Error::State); }
        if self.presented_revision.is_none() { self.held = Some(DamageList::full(Rect::new(0.0, 0.0, self.extent.logical.0 as f32, self.extent.logical.1 as f32))); }
        if !self.wants_render(ui) { self.reap()?; return Ok(false); }
        self.submit(ui, target, None, false, &mut || {})?;
        self.presented_revision = Some(ui.draw_revision());
        Ok(true)
    }

    /// The canvas, or the target drawn last.
    fn drawn(&self) -> Result<&be::Texture, Error> {
        self.canvas.as_ref().or_else(|| self.targets[self.last?].as_ref().map(|t| &t.texture)).ok_or(Error::State)
    }

    fn last_frame(&self) -> Result<&be::Texture, Error> {
        if self.composed_last && self.canvas.is_some() {
            self.composed.as_ref().ok_or(Error::State)
        } else {
            self.drawn()
        }
    }

    /// The last frame including promoted layers as RGBA8 rows, once the GPU has drawn it.
    pub fn read_canvas(&mut self) -> Result<(u32, u32, Vec<u8>), Error> { self.read_canvas_every(1) }

    /// Every `every`th pixel of every `every`th row of what `read_canvas` gives, for a small part of its time: for a test that
    /// looks at each frame and must not hold up what makes the next.
    pub fn read_canvas_every(&mut self, every: u32) -> Result<(u32, u32, Vec<u8>), Error> { self.read(false, every) }

    /// The target drawn last as RGBA8 rows: what the screen is to show, a painted pointer and all.
    pub fn read_screen(&mut self) -> Result<(u32, u32, Vec<u8>), Error> { self.read_screen_every(1) }

    /// `read_screen` as `read_canvas_every` reads the canvas.
    pub fn read_screen_every(&mut self, every: u32) -> Result<(u32, u32, Vec<u8>), Error> { self.read(true, every) }

    fn read(&mut self, screen: bool, every: u32) -> Result<(u32, u32, Vec<u8>), Error> {
        self.finish()?;
        let (width, height) = self.extent.drawable;
        let step = every as usize;
        let from = match self.last.filter(|_| screen) {
            Some(last) => &self.targets[last].as_ref().ok_or(Error::State)?.texture,
            None => self.last_frame()?,
        };
        let mut pixels = be::read_texture_rows(from, width * 4, step).map_err(|failure| refused(Error::Host("could not read canvas"), failure))?;
        if step > 1 { pixels = pixels.chunks_exact(width as usize * 4).flat_map(|row| row.chunks_exact(4).step_by(step)).flatten().copied().collect(); }
        if self.format == TextureFormat::Bgra8Unorm { for pixel in pixels.chunks_exact_mut(4) { pixel.swap(0, 2); pixel[3] = 255; } }
        Ok(((width as u32).div_ceil(every), (height as u32).div_ceil(every), pixels))
    }

    /// GPU seconds of all frames completed so far, and their number.
    pub fn gpu_time(&mut self) -> Result<(f64, u64), Error> {
        self.reap()?;
        Ok((be::gpu_timing(&self.queue).gpu_seconds, be::completed_epoch(&self.queue) as u64))
    }

    fn canvas_px(&self) -> Rect { Rect::new(0.0, 0.0, self.extent.drawable.0 as f32, self.extent.drawable.1 as f32) }

    /// Takes note of finished frames and lets go of what they read. Never waits.
    fn reap(&mut self) -> Result<(), Error> {
        for at in 0..IN_FLIGHT {
            let Some(flight) = &self.flights[at] else { continue; };
            if !be::poll_through(&self.queue, flight.epoch).map_err(|failure| refused(Error::Host("could not poll GPU work"), failure))? { continue; }
            self.completed = self.completed.max(flight.serial);
            self.flights[at] = None;
        }
        self.retire_images(self.completed)
    }

    /// A free place among the frames in flight: waits for the oldest only when all are taken.
    fn flight(&mut self) -> Result<usize, Error> {
        self.reap()?;
        if let Some(at) = self.flights.iter().position(Option::is_none) { return Ok(at); }
        let oldest = self.flights.iter().flatten().map(|f| f.epoch).min().unwrap_or(0);
        be::complete_through(&self.queue, oldest).map_err(|failure| refused(Error::Host("could not complete GPU work"), failure))?;
        self.reap()?;
        self.flights.iter().position(Option::is_none).ok_or(Error::State)
    }

    /// Waits for every frame.
    fn finish(&mut self) -> Result<(), Error> {
        self.wait().map_err(|failure| refused(Error::Host("could not wait for graphics"), failure))?;
        self.flights = [const { None }; IN_FLIGHT];
        self.completed = self.submission;
        self.retire_images(self.completed)
    }

    /// The sync_file of the first frame in flight at or after `serial`; `None` when that frame is done.
    pub(crate) fn fence_for(&mut self, serial: u64) -> Result<Option<OwnedFd>, Error> {
        self.reap()?;
        if serial <= self.completed { return Ok(None); }
        let flight = self.flights.iter().flatten().filter(|f| f.serial >= serial).min_by_key(|f| f.serial);
        match flight.and_then(|f| f.fence.as_ref()) {
            Some(fence) => fence.as_fd().try_clone_to_owned().map(Some).map_err(|_| Error::Host("could not duplicate a fence")),
            // ponytail: without sync_file export the CPU waits here
            None => { self.finish()?; Ok(None) }
        }
    }

    /// Records and submits the held damage to the canvas, and from there to a target or a window's frame.
    fn submit(&mut self, ui: &Ui, target: Option<usize>, present: Option<(&mut Window, &be::Frame)>, has_layers: bool, prepared: &mut dyn FnMut()) -> Result<(), Error> {
        let at = self.flight()?;
        self.recording = at;
        self.renew(ui)?;
        let shared = (target.is_some() || self.surfaces.shares()) && be::external(&self.device).sync_file_export;
        let commands = match self.commands.take() {
            Some(commands) => be::rebegin_commands(&commands).map(|()| commands),
            None => be::begin_commands(&self.queue),
        }.map_err(|failure| refused(Error::Host("could not begin commands"), failure))?;
        if shared { be::fence_next_commit(&self.queue).map_err(|failure| refused(Error::Host("could not ask for a fence"), failure))?; }
        let serial = self.submission;
        let receipt = match self.record_frame(ui, &commands, target, present, has_layers, prepared) {
            Ok(receipt) => receipt,
            Err(error) => {
                let _ = be::abandon(&commands);
                // Nothing of it runs: its serial is free again, and what it was to draw is drawn by the next.
                if self.submission != serial {
                    self.submission = serial;
                    self.stale = true;
                    self.canvas_pending = true;
                }
                return Err(error);
            }
        };
        self.commands = Some(commands);
        self.flights[at] = Some(Flight { epoch: receipt.epoch, serial: self.submission, fence: if shared { be::take_fence(&self.queue) } else { None } });
        self.images.submitted(self.submission);
        self.surfaces.submitted(self.submission);
        self.held = None;
        if let Some(pointer) = &mut self.pointer { pointer.changed = false; }
        self.composed_last = has_layers;
        self.canvas_pending = has_layers || ui.damage_list().count != 0;
        Ok(())
    }

    /// Another renderer for one that recorded a frame which never ran. The old one goes first, once nothing runs that reads its
    /// memory: with it, and with the pictures no frame needs any more, goes what may be the only room for the next.
    fn renew(&mut self, ui: &Ui) -> Result<(), Error> {
        if !self.stale { return Ok(()); }
        self.finish()?;
        self.renderer = None;
        self.retire_images(self.completed)?;
        let native = be::native_leased(&self.device).map_err(|failure| refused(Error::Host("could not lease graphics device"), failure))?;
        let format = if self.format == TextureFormat::Rgba8Unorm { TARGET_RGBA8 } else { TARGET_BGRA8 };
        let mut renderer = Renderer::new_with_target_record(ui, gpu(native), PxuiTargetDesc { format, ..PxuiTargetDesc::default() })?;
        self.lend_pictures(&mut renderer)?;
        self.renderer = Some(renderer);
        self.stale = false;
        Ok(())
    }

    fn record_frame(
        &mut self, ui: &Ui, commands: &be::Commands, target: Option<usize>, present: Option<(&mut Window, &be::Frame)>, has_layers: bool, prepared: &mut dyn FnMut(),
    ) -> Result<be::Receipt, Error> {
        // The target is held apart, so a frame can draw into it while the others are marked stale.
        let Some(at) = target else { return self.record_into(ui, commands, None, present, has_layers, prepared); };
        let mut held = self.targets[at].take();
        let result = self.record_into(ui, commands, held.as_mut(), present, has_layers, prepared);
        self.targets[at] = held;
        if result.is_ok() { self.last = Some(at); }
        result
    }

    fn record_into(
        &mut self, ui: &Ui, commands: &be::Commands, mut target: Option<&mut Target>, present: Option<(&mut Window, &be::Frame)>, has_layers: bool, prepared: &mut dyn FnMut(),
    ) -> Result<be::Receipt, Error> {
        let size = [self.extent.drawable.0 as u32, self.extent.drawable.1 as u32];
        let whole = self.canvas_px();
        let renderer = self.renderer.as_mut().expect("Live graphics renderer");
        let ground = ui.theme().tokens.panel;
        let scale = self.scale;
        let animation_only = !self.canvas_pending && has_layers && self.composed.is_some();
        let damage = animation_only.then(|| layer_damage(ui, scale, size));
        renderer.exclude_promoted(has_layers)?;
        let native = be::native_commands(commands).map_err(|failure| refused(Error::Host("could not read command buffer"), failure))?;
        let ui_commands = Commands { size: core::mem::size_of::<Commands>() as u32, vk_command_buffer: native.vk_command_buffer, mtl_command_buffer: native.mtl_command_buffer };
        self.submission = self.submission.saturating_add(1);
        renderer.prepare(&ui_commands, self.submission, self.completed)?;
        prepared();
        self.surfaces.convert(&self.device, commands, &mut self.passes.target)?;

        let mut changed = DamageList::default();
        match self.held.as_ref() {
            Some(held) if !held.is_full() => for &r in held.rects() { changed.add(pixels(r, scale, size), whole); },
            None if self.pointer.is_some() => {} // the pointer alone moved
            _ => changed = DamageList::full(whole),
        }
        // Without a canvas the target is drawn itself, and with this frame's changes what it missed while others were shown.
        let direct = self.canvas.is_none();
        let (canvas, passes, paint) = match (&self.canvas, target.as_deref_mut()) {
            (Some(canvas), _) => (canvas, &mut self.passes, changed),
            (None, Some(target)) => {
                let mut paint = target.stale;
                for &r in changed.rects() { paint.add(r, whole); }
                (&target.texture, &mut target.passes, paint)
            }
            (None, None) => return Err(Error::State),
        };
        let clear = (ground.r as f64 / 255.0, ground.g as f64 / 255.0, ground.b as f64 / 255.0, 1.0);
        if !animation_only && (paint.is_full() || !paint.rects().is_empty()) {
            let mut partial = !paint.is_full();
            if partial {
                let mut rects = [[0u32; 4]; 8];
                let count = paint.rects().len();
                for (to, r) in rects.iter_mut().zip(paint.rects()) { *to = [r.x, r.y, r.w, r.h].map(|v| v as u32); }
                let color = color_attachment(canvas, Load::Load, clear);
                let encoder = open_pass(&self.device, commands, &mut passes.target, &mut passes.canvas, color)?;
                let pass = Self::pass(commands, &encoder, size, scale)?;
                for &rect in &rects[..count] {
                    be::clear_rect(&encoder, scissor(rect), [clear.0 as f32, clear.1 as f32, clear.2 as f32, 1.0]).map_err(|failure| refused(Error::Host("could not clear damage"), failure))?;
                }
                let mut blurred = false;
                let mut split = |_: pxui::Recorder| { blurred = true; Err(Error::Host("a backdrop blur needs the whole canvas")) };
                let drawn = if count == 1 {
                    be::set_scissor(&encoder, scissor(rects[0])).map_err(|failure| refused(Error::Host("could not limit drawing"), failure))?;
                    renderer.draw_damage(&pass, rects[0], &mut split)
                } else { renderer.draw_damage_rects(&pass, &rects[..count], &mut split) };
                be::end_render(&encoder).map_err(|failure| refused(Error::Host("could not end render pass"), failure))?;
                // ponytail: any blur the damage meets redraws the whole canvas; a cached backdrop would redraw only its own area.
                if blurred { (partial, changed) = (false, DamageList::full(whole)); } else { drawn?; }
            }
            if !partial {
                if !direct { changed = DamageList::full(whole); }
                let color = color_attachment(canvas, Load::Clear, clear);
                let encoder = open_pass(&self.device, commands, &mut passes.target, &mut passes.canvas, color)?;
                let pass = Self::pass(commands, &encoder, size, scale)?;
                draw_canvas(renderer, commands, canvas, encoder, pass, &mut || {
                    let color = color_attachment(canvas, Load::Load, (0.0, 0.0, 0.0, 1.0));
                    open_pass(&self.device, commands, &mut passes.target, &mut passes.canvas, color)
                })?;
            }
        }
        self.drawn_px = changed;
        if has_layers {
            if self.composed.is_none() { self.composed = Some(offscreen(&self.device, (size[0] as i64, size[1] as i64), self.format)?); }
            let target = self.composed.as_ref().ok_or(Error::Host("composed target missing"))?;
            let load = if animation_only { Load::Load } else { Load::DontCare };
            let color = color_attachment(target, load, (0.0, 0.0, 0.0, 1.0));
            let encoder = open_pass(&self.device, commands, &mut passes.target, &mut passes.composite, color)?;
            let pass = Self::pass(commands, &encoder, size, scale)?;
            let canvas = be::native_texture(canvas).map_err(|failure| refused(Error::Host("could not read canvas texture"), failure))?;
            let image = Image::rgba8(canvas.width, canvas.height, canvas.vk_image_view, canvas.mtl_texture);
            renderer.composite(&pass, Some(&image), damage)?;
            be::end_render(&encoder).map_err(|failure| refused(Error::Host("could not end composite pass"), failure))?;
        }

        let copy_from = if has_layers { self.composed.as_ref() } else { self.canvas.as_ref() };
        for target in self.targets.iter_mut().flatten() {
            for &r in changed.rects() { target.stale.add(r, whole); }
        }
        match (present, target) {
            (Some((window, frame)), _) => {
                window.request_frame();
                #[cfg(target_os = "linux")]
                window.end_pixels();
                let mut rects = [scissor([0; 4]); 8];
                let rects = match damage {
                    Some(rect) => { rects[0] = scissor(rect); Some(&rects[..1]) }
                    None if has_layers || changed.is_full() => None,
                    None => {
                        for (to, r) in rects.iter_mut().zip(changed.rects()) { *to = scissor([r.x, r.y, r.w, r.h].map(|v| v as u32)); }
                        Some(&rects[..changed.rects().len()])
                    }
                };
                be::commit_present_damage(commands, copy_from.ok_or(Error::State)?, frame, rects).map_err(|failure| refused(Error::Host("could not present"), failure))
            }
            (None, Some(target)) => {
                for &r in changed.rects() { target.stale.add(r, whole); }
                // The canvas goes back over where this buffer had the pointer.
                if target.pointer.w > 0.0 { target.stale.add(target.pointer, whole); }
                if let Some(canvas) = copy_from {
                    let mut rects = [scissor([0; 4]); 8];
                    for (to, r) in rects.iter_mut().zip(target.stale.rects()) { *to = scissor([r.x, r.y, r.w, r.h].map(|v| v as u32)); }
                    be::blit_texture(commands, canvas, &target.texture, Some(&rects[..target.stale.rects().len()])).map_err(|failure| refused(Error::Host("could not copy to the target"), failure))?;
                }
                if let Some(pointer) = &mut self.pointer {
                    let (w, h) = pointer.size;
                    let place = pointer.at.map_or(Rect::default(), |(x, y)| Rect::new(x as f32, y as f32, w as f32, h as f32).intersect(whole));
                    target.pointer = Rect::default();
                    if let (Some((x, y)), Some(painter), true) = (pointer.at, self.layered.as_ref(), place.w > 0.0 && place.h > 0.0) {
                        let color = color_attachment(&target.texture, Load::Load, clear);
                        let encoder = open_pass(&self.device, commands, &mut target.passes.target, &mut target.passes.canvas, color)?;
                        painter.over(&encoder, self.recording, &pointer.texture, (x, y), pointer.size, size).map_err(|failure| refused(Error::Gpu, failure))?;
                        be::end_render(&encoder).map_err(|failure| refused(Error::Host("could not end the pointer's pass"), failure))?;
                        target.pointer = place;
                    }
                    // What the screen has to read anew: the old place on it as well, which another buffer may have held.
                    for r in [pointer.shown, target.pointer] {
                        if r.w > 0.0 { self.drawn_px.add(r, whole); }
                    }
                    pointer.shown = target.pointer;
                }
                let receipt = be::commit(commands).map_err(|failure| refused(Error::Host("could not submit"), failure))?;
                (target.stale, target.used) = (DamageList::default(), self.submission);
                Ok(receipt)
            }
            (None, None) => be::commit(commands).map_err(|failure| refused(Error::Host("could not submit"), failure)),
        }
    }

    /// Draws and reads the current frame as top-down RGBA8 rows in drawable pixels.
    /// A hidden window stays offscreen. Returns an error if no frame could be drawn.
    pub fn screenshot(&mut self, window: &mut Window, ui: &Ui) -> Result<(u32, u32, Vec<u8>), Error> {
        if !self.draw_forced(window, ui, None)? {
            return Err(Error::Host("could not draw screenshot"));
        }
        self.read_canvas()
    }

    pub fn surface_changed(&self, window: &Window) -> bool {
        window.extent() != self.extent
    }

    pub fn needs_present(&self) -> bool { self.present_debt || self.held.is_some() || self.canvas_pending }
    pub fn acquire_wall(&self) -> std::time::Duration { self.acquire_wall }

    pub fn verify_canvas(&mut self, ui: &Ui, scale: f32) -> Result<bool, Error> {
        let size = [self.extent.drawable.0 as u32, self.extent.drawable.1 as u32];
        if size[0] == 0 || size[1] == 0 { return Ok(true); }
        self.finish()?;
        let stride = size[0] as i64 * 4;
        let canvas_pixels = be::read_texture(self.drawn()?, stride)
            .map_err(|failure| refused(Error::Host("could not read canvas"), failure))?;
        self.renew(ui)?;
        let resize = self.check.as_ref().map_or(true, |t| {
            be::native_texture(t).map(|n| n.width != size[0] || n.height != size[1]).unwrap_or(true)
        });
        if resize {
            if let Some(old) = self.check.take() { let _ = be::destroy_texture(&old); }
            self.check = Some(offscreen(&self.device, (size[0] as i64, size[1] as i64), self.format)?);
        }
        let check = self.check.as_ref().ok_or(Error::Host("canvas check target missing"))?;
        let renderer = self.renderer.as_mut().expect("Live graphics renderer");
        let ground = ui.theme().tokens.panel;
        let commands = be::begin_commands(&self.queue).map_err(|failure| refused(Error::Host("could not begin canvas check"), failure))?;
        renderer.exclude_promoted(!ui.promoted().is_empty())?;
        let native = be::native_commands(&commands).map_err(|failure| refused(Error::Host("could not read command buffer"), failure))?;
        let ui_commands = Commands {
            size: core::mem::size_of::<Commands>() as u32,
            vk_command_buffer: native.vk_command_buffer,
            mtl_command_buffer: native.mtl_command_buffer,
        };
        self.submission = self.submission.saturating_add(1);
        self.stale = true; // until the check is on its way
        renderer.prepare(&ui_commands, self.submission, self.completed)?;
        let open = |load, clear| {
            be::render_encoder(&commands, &RenderTarget {
                colors: vec![color_attachment(check, load, clear)],
                depth: None,
            }).map_err(|failure| refused(Error::Host("could not open canvas check pass"), failure))
        };
        let clear = (ground.r as f64 / 255.0, ground.g as f64 / 255.0, ground.b as f64 / 255.0, 1.0);
        let encoder = open(Load::Clear, clear)?;
        let pass = Self::pass(&commands, &encoder, size, scale)?;
        draw_canvas(renderer, &commands, check, encoder, pass, &mut || open(Load::Load, (0.0, 0.0, 0.0, 1.0)))?;
        let receipt = be::commit(&commands).map_err(|failure| refused(Error::Host("could not submit canvas check"), failure))?;
        self.stale = false;
        be::complete_through(&self.queue, receipt.epoch)
            .map_err(|failure| refused(Error::Host("could not finish canvas check"), failure))?;
        self.completed = self.submission;
        let check_pixels = be::read_texture(check, stride).map_err(|failure| refused(Error::Host("could not read canvas check"), failure))?;
        // The padding byte of an XRGB target means nothing.
        let bytes = if self.format == TextureFormat::Bgra8Unorm { 3 } else { 4 };
        Ok(canvas_pixels.chunks_exact(4).zip(check_pixels.chunks_exact(4)).all(|(a, b)| a[..bytes] == b[..bytes]))
    }

    /// RGBA8 pixels uploaded for gallery fixtures and kept alive with the graphics device.
    pub fn image_rgba8(&mut self, w: i32, h: i32, rgba: &[u8]) -> Result<Image, Error> {
        use ogpu_core::types::{Extent, Origin};
        let (w, h) = (w as i64, h as i64);
        let texture = be::create_texture(&self.device, TextureDescriptor {
            label: Some("pxui_host.image".into()), width: w, height: h, depth: 1, mip_levels: 1, sample_count: 1,
            format: TextureFormat::Rgba8Unorm,
            usage: vec![TextureUsage::TextureBinding, TextureUsage::TextureCopyDst],
        }).map_err(|failure| refused(Error::Gpu, failure))?;
        be::write_texture(
            &texture, None, Origin { x: 0, y: 0, z: 0 }, Extent { width: w, height: h, depth: 1 }, w * 4, rgba,
        ).map_err(|failure| refused(Error::Gpu, failure))?;
        let native = be::native_texture(&texture).map_err(|failure| refused(Error::Gpu, failure))?;
        let image = Image::rgba8(native.width, native.height, native.vk_image_view, native.mtl_texture);
        self.extras.push(texture);
        Ok(image)
    }

    pub fn close(self) -> Result<(), Error> {
        self.wait().map_err(|failure| refused(Error::Host("could not wait for graphics completion"), failure))
    }

    /// Waits for submitted work a draw did not already wait for: the backend refuses an epoch that is complete.
    fn wait(&self) -> Result<(), ogpu_core::error::Error> {
        let submitted = be::gpu_timing(&self.queue).submitted_epoch;
        if submitted > be::completed_epoch(&self.queue) { be::complete_through(&self.queue, submitted) } else { Ok(()) }
    }

    fn retire_images(&mut self, completed: u64) -> Result<(), pxui::Error> {
        // A renderer whose frame never ran still counts what that frame read as in use: it goes first, see `renew`.
        if self.stale && self.renderer.is_some() { return Ok(()); }
        let mut renderer = self.renderer.as_mut();
        self.surfaces.retire(completed, renderer.as_deref_mut())?;
        self.images.retire_completed(completed, renderer)
    }
    pub fn sync_images(&mut self, namespace: usize) -> Result<bool, pxui::Error> {
        self.retire_images(self.completed)?;
        self.images.sync_namespace(namespace)
    }
    pub fn upload_image(
        &mut self, key: pxui::images::Want, epoch: u64, revision: u64, pixels: Option<(u32, u32, &[u8])>,
    ) -> Result<bool, pxui::Error> {
        self.images.upload(&self.device, key, epoch, revision, pixels)
    }
}

impl Drop for Graphics {
    fn drop(&mut self) {
        let _ = self.wait();
        drop(self.renderer.take());
        self.passes = Passes::default();
        self.commands = None;
        self.frame = None;
        if let Some(pointer) = self.pointer.take() { let _ = be::destroy_texture(&pointer.texture); }
        let _ = self.images.destroy();
        self.surfaces.destroy();
        self.captures.clear();
        self.layered = None;
        for target in self.targets.drain(..).flatten() { let _ = be::destroy_texture(&target.texture); }
        if let Some(target) = self.composed.take() { let _ = be::destroy_texture(&target); }
        if let Some(target) = self.check.take() { let _ = be::destroy_texture(&target); }
        for extra in self.extras.drain(..) { let _ = be::destroy_texture(&extra); }
        if let Some(canvas) = self.canvas.take() { let _ = be::destroy_texture(&canvas); }
        if let Some(surface) = self.surface.take() { let _ = be::destroy_surface(&surface); }
        let _ = be::destroy_queue(&self.queue);
        let _ = be::destroy_device(&self.device);
    }
}

/// The extent of a windowless canvas; its size in points is rounded up to cover every pixel.
fn windowless((width, height): (u32, u32), scale: f32) -> Result<Extent, Error> {
    if width == 0 || height == 0 || !scale.is_finite() || scale <= 0.0 { return Err(Error::InvalidInput); }
    let points = |pixels: u32| (pixels as f32 / scale).ceil() as i64;
    Ok(Extent { logical: (points(width), points(height)), drawable: (width.into(), height.into()) })
}

fn scissor([x, y, w, h]: [u32; 4]) -> ogpu_core::render_pass::Rect {
    ogpu_core::render_pass::Rect { x: x.into(), y: y.into(), width: w.into(), height: h.into() }
}

/// Window points rounded out to device pixels, with one more for antialiasing.
fn pixels(r: Rect, scale: f32, [width, height]: [u32; 2]) -> Rect {
    let (x0, y0) = (((r.x * scale).floor() - 1.0).max(0.0), ((r.y * scale).floor() - 1.0).max(0.0));
    let (x1, y1) = ((((r.x + r.w) * scale).ceil() + 1.0).min(width as f32), (((r.y + r.h) * scale).ceil() + 1.0).min(height as f32));
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

pub(crate) fn color_attachment(texture: &be::Texture, load: Load, clear: (f64, f64, f64, f64)) -> ColorAttachment {
    ColorAttachment { texture: texture.clone(), resolve: None, load, store: Store::Store, clear }
}

pub(crate) fn open_pass(
    device: &be::Device, commands: &be::Commands, target: &mut RenderTarget,
    cached: &mut Option<be::PreparedRenderTarget>, color: ColorAttachment,
) -> Result<RenderEncoder, Error> {
    target.colors.clear();
    target.colors.push(color);
    if let Some(pass) = cached {
        if pass.reload(target).map_err(|failure| refused(Error::Host("could not change render pass"), failure))? {
            return be::render_prepared(commands, pass).map_err(|failure| refused(Error::Host("could not reopen render pass"), failure));
        }
    }
    let pass = be::prepare_render_target(device, target.clone()).map_err(|failure| refused(Error::Host("could not prepare render target"), failure))?;
    be::render_prepared(commands, cached.insert(pass)).map_err(|failure| refused(Error::Host("could not open render pass"), failure))
}

fn draw_canvas(
    renderer: &mut Renderer, commands: &be::Commands, canvas: &be::Texture, mut encoder: RenderEncoder,
    pass: Pass, resume: &mut dyn FnMut() -> Result<RenderEncoder, Error>,
) -> Result<(), Error> {
    renderer.draw_with_split(&pass, &mut |record| {
        be::end_render(&encoder).map_err(|failure| refused(Error::Host("could not end render pass for backdrop"), failure))?;
        let native = be::native_texture(canvas).map_err(|failure| refused(Error::Host("could not read canvas for backdrop"), failure))?;
        record(&Image::rgba8(native.width, native.height, native.vk_image_view, native.mtl_texture))?;
        encoder = resume()?;
        Graphics::pass(commands, &encoder, [pass.width_px, pass.height_px], pass.scale)
    })?;
    be::end_render(&encoder).map_err(|failure| refused(Error::Host("could not end render pass"), failure))
}

fn layer_damage(ui: &Ui, scale: f32, size: [u32; 2]) -> [u32; 4] {
    let viewport = Rect::new(0.0, 0.0, size[0] as f32, size[1] as f32);
    let mut damage = DamageList::default();
    for run in ui.promoted() {
        let [x, y, w, h] = run.swept;
        let left = (x * scale).floor();
        let top = (y * scale).floor();
        let right = ((x + w) * scale).ceil();
        let bottom = ((y + h) * scale).ceil();
        damage.add(Rect::new(left, top, right - left, bottom - top), viewport);
    }
    damage.bounds().map_or([0, 0, size[0], size[1]], |r| [r.x, r.y, r.w, r.h].map(|v| v as u32))
}
