use metal_sys::frames::{Frames, Token};
#[cfg(target_os = "macos")]
pub use metal_sys::frames::MetalWarmup;
use ogpu_core::backend as be;
use pxui::{Commands, DamageList, Error, Gpu, Pass, PxuiTargetDesc, Rect, Renderer, Ui};
#[cfg(feature = "sdl")]
use pxui_sdl::Window;

/// A window host's current Metal render extent and presentation generation.
#[derive(Clone, Copy, PartialEq)]
pub struct MetalSurface {
    /// Content size in logical points.
    pub logical: (i64, i64),
    /// Render extent in backing pixels.
    pub drawable: (u32, u32),
    /// Backing pixels per point.
    pub scale: f32,
    /// Visible surface identity. Change on exposure and on screen or backing changes.
    pub generation: Option<u64>,
    /// The caller configured and opened a synchronized presentation transaction for this draw.
    pub in_transaction: bool,
}

#[cfg(feature = "sdl")]
impl MetalSurface {
    fn from_window(window: &Window) -> Self {
        let extent = window.extent();
        Self {
            logical: extent.logical,
            drawable: (extent.drawable.0 as u32, extent.drawable.1 as u32),
            scale: window.scale() as f32,
            #[cfg(target_os = "macos")]
            generation: window.presentation(),
            #[cfg(target_os = "ios")]
            generation: None,
            in_transaction: false,
        }
    }
}

/// One surface's GPU state: its own device, queue, frame pacing (`Frames` on the window's layer),
/// renderer and bounded image cache (`images`: 1,024 entries, 128 MiB). Owned per surface, so N windows
/// hold N devices; sharing one device across surfaces is a later step. Main thread only.
///
/// The GPU backend choice (`ogpu_core::impl_::select`) is per thread by design, held by the main
/// thread: every `open` selects Metal, so all surfaces drive the same backend.
pub struct Graphics {
    images: crate::images::ImageCache,
    renderer: Option<Renderer>,
    frames: Option<Frames>,
    device: be::Device,
    extent: (u32, u32),
    acquire_wall: std::time::Duration,
    direct: bool,
    /// Damage of frames that could not start (no drawable, an inactive app, an empty surface), in window points: the next
    /// draw adds it. Forced frames without a damage report redraw the whole viewport.
    held: Option<DamageList>,
    full_damage: bool,
    no_cull: bool,
    #[cfg(target_os = "macos")]
    presentation: Option<u64>,
    no_layers: bool,
    present_debt: bool,
    presented_revision: Option<u64>,
    presenting_layers: bool,
    #[cfg(test)]
    last_partial_present: bool,
    present_history: ogpu_core::damage::History,
    present_damage: DamageList,
}

impl Graphics {
    /// iOS draws only while active; macOS keeps its existing visibility policy in the window host.
    pub fn can_draw(&self) -> bool {
        self.frames.as_ref().is_some_and(Frames::can_draw)
    }

    /// Reads the surface's texture counters without waiting for drawing or acquiring a drawable.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// fn sample(graphics: &pxui_host::Graphics) -> pxui_host::RendererMemory { graphics.renderer_memory() }
    /// let _ = sample;
    /// ```
    pub fn renderer_memory(&self) -> crate::RendererMemory {
        let (retained_canvas_bytes, drawable_bytes) = self.frames.as_ref().map_or((0, 0), Frames::texture_bytes);
        crate::RendererMemory {
            atlas_texture_bytes: self.renderer.as_ref().map_or(0, Renderer::atlas_texture_bytes),
            retained_canvas_bytes,
            drawable_bytes,
        }
    }
    /// Creates a device, queue, frame context and renderer for this surface on the main thread.
    ///
    /// A native startup failure returns `Error::Host` with the operation that failed.
    /// Renderer creation can return `Error::Gpu`. The compositor uses poses from the UI frame clock.
    #[cfg(feature = "sdl")]
    pub fn open(window: &mut Window, ui: &mut Ui) -> Result<Self, Error> {
        let layer = window.token().map_err(|_| Error::Host("could not get surface token"))?;
        Self::open_surface(layer, ui, None, false)
    }

    /// Opens an SDL window with two drawables and no retained color target.
    /// The next draw waits for the previous GPU pass before acquiring another drawable.
    /// Repaints on damage and draws transformed views in the same pass. The UI must not use
    /// backdrop blur. Call on the main thread.
    #[cfg(all(feature = "sdl", target_os = "macos"))]
    pub fn open_direct(window: &mut Window, ui: &mut Ui) -> Result<Self, Error> {
        let layer = window.token().map_err(|_| Error::Host("could not get surface token"))?;
        Self::open_surface(layer, ui, None, true)
    }

    /// Opens an AppKit CAMetalLayer with two synchronized drawables and no retained color target.
    /// The next draw waits for the previous GPU pass before acquiring another drawable.
    /// Repaints the whole drawable on damage and draws transformed views in the same pass. The UI
    /// must not use backdrop blur. Invalidate the layer token before releasing the window.
    /// Call on the main thread.
    #[cfg(target_os = "macos")]
    pub fn open_layer(layer: Token, ui: &mut Ui, warmup: Option<&MetalWarmup>) -> Result<Self, Error> {
        Self::open_surface(layer, ui, warmup, true)
    }

    fn open_surface(layer: Token, ui: &mut Ui, warmup: Option<&metal_sys::frames::MetalWarmup>, direct: bool) -> Result<Self, Error> {
        if let Some(warmup) = warmup { warmup.wait(); }
        ogpu_core::impl_::select(ogpu_metal::impl_::implementation());
        let driver = ogpu_core::impl_::create_driver().map_err(|_| Error::Host("could not create graphics driver"))?;
        let device = be::create_device(driver).map_err(|_| Error::Host("could not create graphics device"))?;
        let mut host = Self {
            images: crate::images::ImageCache::default(),
            renderer: None,
            frames: None,
            device,
            extent: (0, 0),
            acquire_wall: std::time::Duration::ZERO,
            direct,
            held: None,
            full_damage: std::env::var_os("PXUI_FULL_DAMAGE").as_deref() == Some(std::ffi::OsStr::new("1")),
            no_cull: std::env::var_os("PXUI_NO_CULL").as_deref() == Some(std::ffi::OsStr::new("1")),
            no_layers: direct || std::env::var_os("PXUI_NO_LAYERS").as_deref() == Some(std::ffi::OsStr::new("1")),
            present_debt: false,
            presented_revision: None,
            presenting_layers: false,
            #[cfg(test)]
            last_partial_present: false,
            present_history: ogpu_core::damage::History::new(),
            present_damage: DamageList::default(),
            #[cfg(target_os = "macos")]
            presentation: None,
        };
        host.frames = Some(Frames::with_direct_present(&host.device, layer, direct).map_err(|_| Error::Host("could not open native frame context"))?);
        let native = be::native_leased(&host.device).map_err(|_| Error::Host("could not lease graphics device"))?;
        let renderer = Renderer::new_with_target_record(
            ui,
            Gpu {
                size: native.size,
                backend: native.backend,
                instance: native.instance,
                physical_device: native.physical_device,
                device: native.device,
                queue: native.queue,
                queue_family: native.queue_family,
                api_version: native.api_version,
                features: native.features,
                get_instance_proc_addr: native.get_instance_proc_addr,
                pipeline_cache: native.pipeline_cache,
                mtl_device: native.mtl_device,
                wl_display: native.wl_display,
                wl_surface: native.wl_surface,
                metal_layer: native.metal_layer,
                hwnd: native.hwnd,
                owner_token: native.owner_token,
                release_owner: native.release_owner,
            },
            PxuiTargetDesc {
                format: 2,
                reserved_tail: if direct { 0 } else { PxuiTargetDesc::BACKDROP_UI_DAMAGE },
                ..PxuiTargetDesc::default()
            },
        )?;
        host.renderer = Some(renderer);
        ui.set_promotion(!host.no_layers);
        Ok(host)
    }

    /// Borrow image descriptors and coalesced decode requests; GPU ownership stays in the host.
    pub fn images(&self) -> &pxui::images::Images {
        &self.images.descriptors
    }
    /// Cached GPU image texel bytes, including mip levels and excluding pending retirements.
    pub fn resident_image_bytes(&self) -> usize {
        self.images.resident_bytes()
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
    pub(crate) fn image_texture(&self, id: usize) -> Option<&be::Texture> {
        self.images.texture(id)
    }

    #[cfg(test)]
    pub(crate) fn draw_calls(&self) -> u64 {
        self.renderer.as_ref().expect("Live graphics renderer").draw_calls()
    }

    /// Errors: `Error::Gpu` or `Error::State` when an image could not be retired (see `upload_image`).
    pub fn configure_images(&mut self, density: f32, max_pixels: u32) -> Result<(), pxui::Error> {
        self.images.configure(density, max_pixels)
    }

    /// Enables full-viewport redraws, or restores damage-limited rendering.
    pub fn set_full_damage(&mut self, full: bool) {
        self.full_damage = full;
    }

    /// Draw all geometry under each scissor. `PXUI_NO_CULL=1` also disables culling.
    pub fn set_no_cull(&mut self, no_cull: bool) {
        self.no_cull = no_cull;
    }

    /// Forces the whole scene into the canvas, or enables cached layer composition.
    pub fn set_no_layers(&mut self, ui: &mut Ui, no_layers: bool) {
        let no_layers = no_layers || self.direct;
        if self.no_layers != no_layers {
            self.no_layers = no_layers;
            ui.set_promotion(!no_layers);
            self.held = Some(DamageList::full(Rect::default()));
        }
    }

    /// Renders pending damage into the surface. Returns false if nothing needed presenting or no drawable was available.
    ///
    /// Native failures name the operation and renderer errors retain their library category.
    #[cfg(feature = "sdl")]
    pub fn draw(
        &mut self,
        window: &mut Window,
        ui: &Ui,
        trace: Option<&mut [u64; 4]>,
    ) -> Result<bool, Error> {
        self.draw_inner(MetalSurface::from_window(window), ui, trace, false, false)
    }

    /// The same for a frame that shows what a key or a click just did. No frame waits for a callback here, so this is `draw`; on
    /// Linux it may take the place of one that does.
    #[cfg(feature = "sdl")]
    pub fn draw_now(&mut self, window: &mut Window, ui: &Ui) -> Result<bool, Error> {
        self.draw(window, ui, None)
    }

    /// Presents even when the UI is clean, for workloads that measure a fixed number of GPU frames.
    #[cfg(feature = "sdl")]
    pub fn draw_forced(
        &mut self,
        window: &mut Window,
        ui: &Ui,
        trace: Option<&mut [u64; 4]>,
    ) -> Result<bool, Error> {
        self.draw_inner(MetalSurface::from_window(window), ui, trace, true, false)
    }

    /// Records and submits a frame for the caller's current AppKit surface.
    /// Returns false if there was no drawable or nothing needed presenting.
    #[cfg(target_os = "macos")]
    pub fn draw_surface(&mut self, surface: MetalSurface, ui: &Ui, force: bool, trace: Option<&mut [u64; 4]>) -> Result<bool, Error> {
        self.draw_inner(surface, ui, trace, force, false)
    }

    /// Releases the retained color target after the caller's window becomes occluded.
    /// The next visible generation redraws the whole surface, with glyphs and images still warm.
    #[cfg(target_os = "macos")]
    pub fn suspend_surface(&mut self) -> Result<(), Error> {
        self.frames.as_mut().expect("Live frame context").purge_surface()
            .map_err(|_| Error::Host("could not release occluded Metal surface"))?;
        self.presentation = None;
        self.held = None;
        self.present_debt = false;
        self.present_history.invalidate();
        self.present_damage = DamageList::default();
        Ok(())
    }

    fn draw_inner(
        &mut self,
        surface: MetalSurface,
        ui: &Ui,
        trace: Option<&mut [u64; 4]>,
        force: bool,
        capture: bool,
    ) -> Result<bool, Error> {
        self.acquire_wall = std::time::Duration::ZERO;
        let count = || {
            if trace.is_some() {
                mem_sys::local_alloc_count()
            } else {
                0
            }
        };
        let before = count();
        let size = surface.drawable;
        let viewport = Rect::new(0.0, 0.0, surface.logical.0 as f32, surface.logical.1 as f32);
        #[cfg(target_os = "macos")]
        let presentation = surface.generation;
        #[cfg(target_os = "macos")]
        {
            let Some(generation) = presentation else {
                self.presentation = None;
                return Ok(false);
            };
            if self.presentation != Some(generation) {
                self.held = Some(DamageList::full(viewport));
            }
        }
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
        #[cfg(target_os = "ios")]
        if !self.can_draw() { return Ok(false); }
        if size.0 == 0 || size.1 == 0 {
            self.extent = (0, 0);
            self.held = Some(DamageList::full(viewport));
            return Ok(false);
        }
        if self.extent != size {
            if !self.direct {
                self.renderer
                    .as_mut()
                    .expect("Live graphics renderer")
                    .resize(size.0, size.1)?;
            }
            self.extent = size;
            self.held = Some(DamageList::full(viewport));
        }
        if force && self.held.is_none() {
            self.held = Some(DamageList::full(viewport));
        }
        let composite = !capture && !self.no_layers && !ui.promoted().is_empty();
        let revision = ui.draw_revision();
        if self.held.is_none() && !self.present_debt && !(composite && self.presented_revision != Some(revision)) {
            return Ok(false);
        }
        if composite {
            if let Some(held) = self.held {
                if held.is_full() {
                    self.present_damage = DamageList::full(viewport);
                } else {
                    for &rect in held.rects() { self.present_damage.add(rect, viewport); }
                }
            }
            for run in ui.promoted() {
                let [x, y, w, h] = run.swept;
                self.present_damage.add(Rect::new(x, y, w, h), viewport);
            }
        } else if self.presenting_layers {
            self.present_history.invalidate();
            self.present_damage = DamageList::default();
        }
        self.presenting_layers = composite;
        let frames = self.frames.as_mut().expect("Live frame context");
        let acquiring = std::time::Instant::now();
        let began = frames.begin(size.0, size.1);
        self.acquire_wall = acquiring.elapsed();
        match began {
            Ok(true) => {}
            Ok(false) => return Ok(false),
            Err(_) => {
                self.extent = (0, 0);
                self.held = Some(DamageList::full(viewport));
                return Err(Error::Host("could not begin native frame"));
            }
        }
        let acquired = count();
        let mut prepared = acquired;
        let mut render = || -> Result<_, Error> {
            let renderer = self.renderer.as_mut().expect("Live graphics renderer");
            let commands = frames.commands();
            let scale = surface.scale;
            let mut pass = Pass {
                mtl_command_buffer: commands,
                width_px: size.0,
                height_px: size.1,
                scale,
                ..Pass::default()
            };
            if self.direct {
                let (available, waited) = frames.acquire().map_err(|_| Error::Host("could not acquire native drawable"))?;
                self.acquire_wall += waited;
                if !available {
                    frames.cancel();
                    return Ok((count(), false));
                }
                renderer.prepare(&Commands { mtl_command_buffer: commands, ..Commands::default() }, frames.serial(), frames.completed())?;
                prepared = count();
                let color = ui.theme().tokens.panel;
                pass.mtl_render_encoder = frames.pass([color.r, color.g, color.b], &[])
                    .map_err(|_| Error::Host("could not open drawable render pass"))?.0;
                renderer.draw_with_split(&pass, &mut |_| Err(Error::Host("direct presentation cannot read the drawable backdrop")))?;
                let drawn = count();
                let presented = frames.submit_present(surface.in_transaction).map_err(|_| Error::Host("could not submit native frame"))?;
                return Ok((drawn, presented));
            }
            if self.held.is_some() || composite {
                renderer.exclude_promoted(composite)?;
                renderer.prepare(
                    &Commands { mtl_command_buffer: commands, ..Commands::default() },
                    frames.serial(),
                    frames.completed(),
                )?;
                prepared = count();
            }
            if let Some(held) = self.held {
                let color = ui.theme().tokens.panel;
                let mut pixels = [[0; 4]; 8];
                let mut len = 0;
                if !held.is_full() {
                    for r in held.rects() {
                        pixels[len] = damage_px([r.x, r.y, r.w, r.h], scale, size);
                        len += 1;
                    }
                    if !self.no_cull && len > 1 {
                        len = merge_pixel_damage(&mut pixels[..len], size);
                    }
                }

                let (encoder, partial) = frames.pass([color.r, color.g, color.b], &pixels[..len])
                    .map_err(|_| Error::Host("could not open native render pass"))?;
                pass.mtl_render_encoder = encoder;
                let merged = partial > 1 && !self.no_cull;
                if merged {
                    for rect in &pixels[1..partial] { frames.scissor(rect); }
                }
                // A cache miss needs a full canvas to reconstruct its backdrop.
                let mut redraw = false;
                let mut split = |record: pxui::Recorder| {
                    if partial != 0 {
                        redraw = true;
                        return Err(Error::Host("backdrop blur needs a full canvas"));
                    }
                    split_backdrop(frames, pass, record)
                };
                let result = if merged {
                    renderer.draw_damage_rects(&pass, &pixels[..partial], &mut split)
                } else if partial == 1 && !self.no_cull {
                    renderer.draw_damage(&pass, pixels[0], &mut split)
                } else {
                    renderer.draw_with_split(&pass, &mut split)
                };
                if redraw {
                    frames.end_pass().ok_or(Error::Host("could not end native render pass"))?;
                    pass.mtl_render_encoder = frames.pass([color.r, color.g, color.b], &[])
                        .map_err(|_| Error::Host("could not open full native render pass"))?.0;
                    renderer.draw_with_split(&pass, &mut |record| split_backdrop(frames, pass, record))?;
                } else {
                    result?;
                    if self.no_cull {
                        for rect in pixels.iter().take(partial).skip(1) {
                            frames.scissor(rect);
                            renderer.draw(&pass)?;
                        }
                    }
                }
            }
            let (drawable, waited) = frames.acquire().map_err(|_| Error::Host("could not acquire native drawable"))?;
            self.acquire_wall += waited;
            if drawable {
                let mut pixels = [[0; 4]; 8];
                let mut len = 0;
                if composite && let Some((slot, reset)) = frames.present_slot() {
                    use ogpu_core::render_pass::Rect as PixelRect;
                    if reset { self.present_history.invalidate(); }
                    let mut dirty = [PixelRect { x: 0, y: 0, width: 0, height: 0 }; 8];
                    let damage = self.present_damage.rects();
                    for (out, rect) in dirty.iter_mut().zip(damage) {
                        let [x, y, width, height] = damage_px([rect.x, rect.y, rect.w, rect.h], scale, size).map(i64::from);
                        *out = PixelRect { x, y, width, height };
                    }
                    let dirty = (!self.present_damage.is_full()).then_some(&dirty[..damage.len()]);
                    if let Some(copy) = self.present_history.take(0, (i64::from(size.0), i64::from(size.1)), slot, dirty) {
                        for (out, rect) in pixels.iter_mut().zip(copy) {
                            *out = [rect.x, rect.y, rect.width, rect.height].map(|v| v as u32);
                        }
                        len = merge_pixel_damage(&mut pixels[..copy.len()], size);
                    }
                }
                #[cfg(test)]
                { self.last_partial_present = len != 0; }
                pass.mtl_render_encoder = frames.present_pass(composite && self.held.is_none(), &pixels[..len])
                    .ok_or(Error::Host("could not open present pass"))?.as_ptr();
                if composite { renderer.composite(&pass, None, None)?; }
            }
            let drawn = count();
            let presented = frames.submit().map_err(|_| Error::Host("could not submit native frame"))?;
            Ok((drawn, presented))
        };
        let (drawn, presented) = match render() {
            Ok(result) => result,
            Err(error) => {
                frames.cancel();
                self.extent = (0, 0);
                self.held = Some(DamageList::full(viewport));
                return Err(error);
            }
        };
        #[cfg(target_os = "macos")]
        if presented { self.presentation = presentation; }
        if presented {
            self.presented_revision = Some(revision);
            self.present_damage = DamageList::default();
        }
        self.present_debt = !presented;
        self.held = None;
        // Suspending iOS may discard the command buffer while waiting for a drawable.
        #[cfg(target_os = "ios")]
        if !frames.can_draw() {
            self.extent = (0, 0);
            self.held = Some(DamageList::full(viewport));
        }
        self.images.submitted(frames.serial());
        let completed = frames.completed();
        self.retire_images(completed)?;
        let submitted = count();
        if let Some(trace) = trace {
            *trace = [
                acquired - before,
                prepared - acquired,
                drawn - prepared,
                submitted - drawn,
            ];
        }
        Ok(presented)
    }

    /// Draws one frame like `draw` and returns what it presented: drawable-pixel width, height and
    /// RGBA rows, top row first, in the drawable's own color values (no display color matching).
    /// A display-linked surface captures the same canvas without presenting it.
    /// For development captures such as reference goldens; needs no screen-recording rights.
    ///
    /// Errors: `Error::Host` when no frame could be drawn (zero extent, hidden or inactive surface)
    /// or the GPU copy failed; renderer errors keep their library category.
    /// Allocates: the returned pixels and, on first use or growth, a retained shared GPU buffer.
    #[cfg(feature = "sdl")]
    pub fn screenshot(&mut self, window: &mut Window, ui: &Ui) -> Result<(u32, u32, Vec<u8>), Error> {
        self.capture_frame(window, ui, true)
    }

    #[cfg(feature = "sdl")]
    pub(crate) fn capture_frame(&mut self, window: &mut Window, ui: &Ui, full: bool) -> Result<(u32, u32, Vec<u8>), Error> {
        let restore_layers = !self.no_layers && !ui.promoted().is_empty();
        if full || restore_layers {
            self.extent = (0, 0);
            self.held = Some(DamageList::full(Rect::default()));
        }
        let frames = self.frames.as_mut().expect("Live frame context");
        frames.capture(true).map_err(|_| Error::Host("could not start frame capture"))?;
        let drawn = self.draw_inner(MetalSurface::from_window(window), ui, None, true, true);
        let frames = self.frames.as_mut().expect("Live frame context");
        let stopped = frames.capture(false);
        if restore_layers {
            self.held = Some(DamageList::full(Rect::default()));
        }
        let drawn = drawn?;
        stopped.map_err(|_| Error::Host("could not stop frame capture"))?;
        self.read_capture(drawn)
    }

    #[cfg(feature = "sdl")]
    fn read_capture(&mut self, drawn: bool) -> Result<(u32, u32, Vec<u8>), Error> {
        let frames = self.frames.as_mut().expect("Live frame context");
        let (width, height, mut pixels) = frames
            .read_capture()
            .map_err(|_| {
                self.extent = (0, 0);
                Error::Host("could not read the frame capture")
            })?
            .ok_or(Error::Host(if drawn { "no frame was captured" } else { "no frame was drawn to capture" }))?;
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2); // BGRA drawable to RGBA
        }
        Ok((width, height, pixels))
    }

    #[cfg(all(test, feature = "sdl", target_os = "macos"))]
    pub(crate) fn test_capture_drawables(&mut self, on: bool) -> Result<(), Error> {
        self.frames.as_mut().expect("Live frame context").capture(on)
            .map_err(|_| Error::Host("could not change frame capture"))
    }

    #[cfg(all(test, feature = "sdl", target_os = "macos"))]
    pub(crate) fn test_presented_pixels(&mut self) -> Result<(u32, u32, Vec<u8>, bool), Error> {
        let (w, h, pixels) = self.read_capture(true)?;
        Ok((w, h, pixels, self.last_partial_present))
    }

    /// A newly visible or moved surface needs a full redraw even with an unchanged UI revision.
    #[cfg(feature = "sdl")]
    pub fn surface_changed(&self, window: &Window) -> bool {
        #[cfg(target_os = "macos")]
        { window.presentation().is_some_and(|generation| Some(generation) != self.presentation) }
        #[cfg(target_os = "ios")]
        { let _ = window; false }
    }

    #[cfg(any(test, feature = "test-util"))]
    #[doc(hidden)]
    pub fn test_link_state(&self) -> (bool, bool) {
        self.frames.as_ref().expect("Live frame context").test_link_state()
    }

    /// Whether encoded canvas content or held damage still needs to reach the surface.
    pub fn needs_present(&self) -> bool {
        self.present_debt || self.held.is_some()
    }

    /// Wall time the last `draw` spent acquiring its drawable and frame slot: display pacing,
    /// not frame work, so callers can subtract it from a whole-frame wall span.
    pub fn acquire_wall(&self) -> std::time::Duration {
        self.acquire_wall
    }

    /// Compares the last rendered canvas with a full redraw of the same UI into a separate Metal texture.
    /// The reference uses the same promoted-layer exclusion as the last draw.
    /// Call after a successful in-app draw and before changing the UI or viewport. This waits for
    /// readback without acquiring or presenting another drawable. First use or an extent change
    /// can allocate scratch storage.
    pub fn verify_canvas(&mut self, ui: &Ui, scale: f32) -> Result<bool, Error> {
        let (width, height) = self.extent;
        let frames = self.frames.as_mut().expect("Live frame context");
        let renderer = self.renderer.as_mut().expect("Live graphics renderer");
        if !frames.begin_canvas_check() {
            return Err(Error::Host("could not begin offscreen canvas verification"));
        }
        let check = (|| {
            // Clear the backdrop cache so the reference also checks pixels from reused blur results.
            renderer.resize(width, height)?;
            renderer.exclude_promoted(self.presenting_layers)?;
            let commands = frames.commands();
            renderer.prepare(&Commands {
                size: core::mem::size_of::<Commands>() as u32,
                mtl_command_buffer: commands,
                ..Commands::default()
            }, frames.serial(), frames.completed())?;
            let color = ui.theme().tokens.panel;
            let (encoder, _) = frames.pass([color.r, color.g, color.b], &[])
                .map_err(|_| Error::Host("could not open the reference canvas pass"))?;
            let pass = Pass {
                size: core::mem::size_of::<Pass>() as u32,
                mtl_command_buffer: commands,
                mtl_render_encoder: encoder,
                width_px: width,
                height_px: height,
                scale,
                ..Pass::default()
            };
            renderer.draw_with_split(&pass, &mut |record| split_backdrop(frames, pass, record))?;
            let matches = frames.end_canvas_check().ok_or(Error::Host("could not compare canvas pixels"))?;
            renderer.resize(width, height)?;
            Ok(matches)
        })();
        if check.is_err() {
            frames.cancel();
            self.extent = (0, 0);
        }
        check
    }

    /// Waits for submitted work, then releases this surface's graphics resources.
    ///
    /// A failed wait returns `Error::Host`. Drop still runs the graphics cleanup path.
    pub fn close(mut self) -> Result<(), Error> {
        self.frames.as_mut().expect("Live frame context").wait()
            .map_err(|_| Error::Host("could not wait for graphics completion"))
    }
    fn retire_images(&mut self, completed: u64) -> Result<(), pxui::Error> {
        self.images.retire_completed(
            completed,
            Some(self.renderer.as_mut().expect("Live graphics renderer")),
        )
    }
    pub fn sync_images(&mut self, namespace: usize) -> Result<bool, pxui::Error> {
        let completed = self
            .frames
            .as_ref()
            .expect("Live frame context")
            .completed();
        self.retire_images(completed)?;
        self.images.sync_namespace(namespace)
    }
    /// Deliver decoded RGBA pixels (or a cached miss), with a globally increasing delivery revision.
    /// An obsolete epoch or replayed delivery is ignored; no worker record or pixels are retained.
    /// Errors: `Error::InvalidInput` for RGBA length or dimensions outside the supported range,
    /// or if the texture would exceed the image byte budget, `Error::Gpu` when the texture cannot be made,
    /// and `Error::State` when retirement passes its three-frame bound (or, on iOS, without an active host).
    pub fn upload_image(
        &mut self,
        key: pxui::images::Want,
        epoch: u64,
        revision: u64,
        pixels: Option<(u32, u32, &[u8])>,
    ) -> Result<bool, pxui::Error> {
        #[cfg(target_os = "ios")]
        if !self.can_draw() { return Err(pxui::Error::State); }
        self.images
            .upload(&self.device, key, epoch, revision, pixels)
    }
}

impl Drop for Graphics {
    fn drop(&mut self) {
        // Renderer resources must outlive all submitted GPU work, including early error exits.
        if let Some(frames) = &mut self.frames {
            let _ = frames.wait();
        }
        drop(self.renderer.take());
        let _ = self.images.destroy();
        drop(self.frames.take());
        let _ = be::destroy_device(&self.device);
    }
}

fn split_backdrop(frames: &mut Frames, mut pass: Pass, record: pxui::Recorder<'_>) -> Result<Pass, Error> {
    let canvas = frames.end_pass().ok_or(Error::Host("could not end native render pass"))?;
    record(&pxui::Image {
        mtl_texture: canvas.as_ptr(), width: pass.width_px, height: pass.height_px,
        format: pxui::Image::FORMAT_BGRA8, ..pxui::Image::default()
    })?;
    pass.mtl_render_encoder = frames.resume_pass()
        .ok_or(Error::Host("could not resume native render pass"))?.as_ptr();
    Ok(pass)
}

/// Rounds damage out to drawable pixels and pads one pixel for antialiasing.
fn damage_px([x, y, w, h]: [f32; 4], scale: f32, (width, height): (u32, u32)) -> [u32; 4] {
    let edge = |v: f32, limit: u32| v.clamp(0.0, limit as f32) as u32;
    let (x0, y0) = (edge((x * scale).floor() - 1.0, width), edge((y * scale).floor() - 1.0, height));
    let (x1, y1) = (edge(((x + w) * scale).ceil() + 1.0, width), edge(((y + h) * scale).ceil() + 1.0, height));
    [x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)]
}

// Rounding and AA padding can join damage that was disjoint in points, saving a replay.
fn merge_pixel_damage(pixels: &mut [[u32; 4]], (width, height): (u32, u32)) -> usize {
    let mut damage = DamageList::default();
    let viewport = Rect::new(0.0, 0.0, width as f32, height as f32);
    for &[x, y, w, h] in pixels.iter() {
        damage.add(Rect::new(x as f32, y as f32, w as f32, h as f32), viewport);
    }
    let rects = damage.rects();
    if damage.is_full() || rects.is_empty() || rects.len() == pixels.len() {
        return pixels.len();
    }
    for (pixel, rect) in pixels.iter_mut().zip(rects) {
        *pixel = [rect.x, rect.y, rect.w, rect.h].map(|v| v as u32);
    }
    rects.len()
}

#[cfg(all(test, target_os = "macos"))]
pub(crate) fn damage_rounds_out_pads_and_clamps_to_the_drawable() {
    // 10.25..24.25 points at 2x: 20.5..48.5 px, out to 20..49, padded to 19..50
    assert_eq!(damage_px([10.25, 5.0, 14.0, 3.0], 2.0, (100, 80)), [19, 9, 31, 8]);
    assert_eq!(damage_px([-5.0, 30.0, 100.0, 100.0], 2.0, (100, 80)), [0, 59, 100, 21]);
    assert_eq!(damage_px([200.0, 0.0, 5.0, 5.0], 2.0, (100, 80))[2], 0);

    let mut pixels = [[9, 9, 4, 14], [13, 14, 4, 8], [17, 10, 4, 13], [60, 20, 4, 4]];
    let len = merge_pixel_damage(&mut pixels, (100, 80));
    assert_eq!(&pixels[..len], &[[9, 9, 12, 14], [60, 20, 4, 4]]);
}
