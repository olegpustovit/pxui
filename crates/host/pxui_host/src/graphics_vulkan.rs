//! Vulkan presentation for a Wayland window: same public Graphics API as the Metal host.
use ogpu_core::backend as be;
use ogpu_core::backend::{AcquireResult, ColorAttachment, RenderEncoder, RenderTarget, Surface};
use ogpu_core::render_pass::{Load, Store};
use ogpu_core::surface::{Configuration, Format, PresentMode};
use ogpu_core::types::{TextureDescriptor, TextureFormat, TextureUsage};
use pxui::{Commands, DamageList, Error, Gpu, Image, Pass, PxuiTargetDesc, Rect, Renderer, Ui};
use pxui_wayland::{Extent, Window};

const TARGET_RGBA8: u32 = 1;

pub struct Graphics {
    images: crate::images::ImageCache,
    renderer: Option<Renderer>,
    device: be::Device,
    queue: be::Queue,
    surface: Option<Surface>,
    frame: Option<be::Frame>,
    commands: Option<be::Commands>,
    passes: Passes,
    canvas: be::Texture,
    composed: Option<be::Texture>,
    extent: Extent,
    submission: u64,
    completed: u64,
    acquire_wall: std::time::Duration,
    held: Option<DamageList>,
    full_damage: bool,
    no_cull: bool,
    no_layers: bool,
    present_debt: bool,
    presented_revision: Option<u64>,
    canvas_pending: bool,
    hidden: bool,
    check: Option<be::Texture>,
    extras: Vec<be::Texture>,
}

#[derive(Default)]
struct Passes {
    target: RenderTarget,
    canvas: Option<be::PreparedRenderTarget>,
    backdrop: Option<be::PreparedRenderTarget>,
    composite: Option<be::PreparedRenderTarget>,
    composite_load: Option<be::PreparedRenderTarget>,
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

fn offscreen(device: &be::Device, (w, h): (i64, i64)) -> Result<be::Texture, Error> {
    be::create_texture(device, TextureDescriptor {
        label: Some("pxui_host.canvas".into()), width: w, height: h, depth: 1, mip_levels: 1, sample_count: 1,
        format: TextureFormat::Rgba8Unorm,
        usage: vec![TextureUsage::RenderAttachment, TextureUsage::TextureBinding, TextureUsage::TextureCopySrc],
    }).map_err(|_| Error::Gpu)
}

impl Graphics {
    pub fn can_draw(&self) -> bool { !self.hidden }

    pub fn open(window: &mut Window, ui: &mut Ui) -> Result<Self, Error> {
        pxui_wayland::configure_native_process().map_err(|_| Error::Host("could not configure the Wayland process"))?;
        ogpu_core::impl_::select(ogpu_core::impl_::Impl {
            backend: ogpu_vulkan::impl_::BACKEND,
            create_driver: ogpu_vulkan::backend::create,
            live_handles: ogpu_vulkan::impl_::live_handles,
        });
        let driver = ogpu_core::impl_::create_driver().map_err(|_| Error::Host("could not create graphics driver"))?;
        let device = be::create_device(driver).map_err(|_| Error::Host("could not create graphics device"))?;
        let queue = match be::create_queue(&device) {
            Ok(queue) => queue,
            Err(_) => { let _ = be::destroy_device(&device); return Err(Error::Host("could not create graphics queue")); }
        };
        let hidden = !window.visible().unwrap_or(true);
        let surface = if hidden { None } else {
            Some(be::create_surface(&device, configuration(window)).map_err(|_| Error::Host("could not create surface"))?)
        };
        let extent = window.extent();
        let canvas = offscreen(&device, extent.drawable)?;
        let native = be::native_leased(&device).map_err(|_| Error::Host("could not lease graphics device"))?;
        let renderer = Renderer::new_with_target_record(
            ui,
            Gpu {
                size: native.size, backend: native.backend, instance: native.instance,
                physical_device: native.physical_device, device: native.device, queue: native.queue,
                queue_family: native.queue_family, api_version: native.api_version, features: native.features,
                get_instance_proc_addr: native.get_instance_proc_addr, pipeline_cache: native.pipeline_cache,
                mtl_device: native.mtl_device, wl_display: native.wl_display, wl_surface: native.wl_surface,
                metal_layer: native.metal_layer, hwnd: native.hwnd, owner_token: native.owner_token,
                release_owner: native.release_owner,
            },
            PxuiTargetDesc { format: TARGET_RGBA8, ..PxuiTargetDesc::default() },
        )?;
        let host = Self {
            images: crate::images::ImageCache::default(), renderer: Some(renderer), device, queue, surface,
            frame: None, commands: None, passes: Passes::default(),
            canvas, composed: None, extent, submission: 0, completed: 0, acquire_wall: std::time::Duration::ZERO,
            held: None,
            full_damage: std::env::var_os("PXUI_FULL_DAMAGE").as_deref() == Some(std::ffi::OsStr::new("1")),
            no_cull: std::env::var_os("PXUI_NO_CULL").as_deref() == Some(std::ffi::OsStr::new("1")),
            no_layers: std::env::var_os("PXUI_NO_LAYERS").as_deref() == Some(std::ffi::OsStr::new("1")),
            present_debt: false, presented_revision: None, canvas_pending: false, hidden,
            check: None, extras: Vec::new(),
        };
        ui.set_promotion(!host.no_layers);
        Ok(host)
    }

    pub fn images(&self) -> &pxui::images::Images { &self.images.descriptors }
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
        let retained_canvas_bytes = std::iter::once(&self.canvas).chain(self.composed.as_ref()).map(|texture| {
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
        if window.extent() == self.extent { return Ok(()); }
        self.extent = window.extent();
        if let Some(surface) = &self.surface {
            be::configure(surface, configuration(window)).map_err(|_| Error::Host("could not reconfigure surface"))?;
        }
        self.passes = Passes::default();
        if let Some(target) = self.composed.take() { let _ = be::destroy_texture(&target); }
        let _ = be::destroy_texture(&self.canvas);
        self.canvas = offscreen(&self.device, self.extent.drawable)?;
        self.held = Some(DamageList::full(Rect::new(0.0, 0.0, self.extent.logical.0 as f32, self.extent.logical.1 as f32)));
        Ok(())
    }

    fn pass(commands: &be::Commands, encoder: &RenderEncoder, size: [u32; 2], scale: f32) -> Result<Pass, Error> {
        let commands = be::native_commands(commands).map_err(|_| Error::Host("could not read command buffer"))?;
        let native = be::native_pass(encoder).map_err(|_| Error::Host("could not read render pass"))?;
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
        self.draw_inner(window, ui, trace, false)
    }
    pub fn draw_forced(&mut self, window: &mut Window, ui: &Ui, trace: Option<&mut [u64; 4]>) -> Result<bool, Error> {
        self.draw_inner(window, ui, trace, true)
    }

    /// Keeps what this build changed until a frame shows it.
    fn hold(&mut self, ui: &Ui) {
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

    fn draw_inner(&mut self, window: &mut Window, ui: &Ui, trace: Option<&mut [u64; 4]>, force: bool) -> Result<bool, Error> {
        self.acquire_wall = std::time::Duration::ZERO;
        let count = || if trace.is_some() { mem_sys::local_alloc_count() } else { 0 };
        let before = count();
        if !self.can_draw() { return Ok(false); }
        if self.surface.is_some() && !window.frame_ready() && !force {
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

        let frame = match self.surface.as_ref() {
            Some(surface) => match be::acquire_sync_reusing(surface, &mut self.frame).map_err(|_| Error::Host("could not acquire swapchain image"))? {
                AcquireResult::Acquired(frame) => Some(frame),
                _ => return Ok(false),
            },
            None => None,
        };

        let mut prepared_count = before;
        let commands = match self.commands.take() {
            Some(commands) => be::rebegin_commands(&commands).map(|()| commands),
            None => be::begin_commands(&self.queue),
        }.map_err(|_| Error::Host("could not begin commands"));
        let submitted = commands.and_then(|commands| {
            let result = self.record_frame(window, ui, &commands, frame.as_ref(), size, has_layers, &mut || {
                prepared_count = count();
            });
            if result.is_err() { let _ = be::abandon(&commands); }
            result.map(|receipt| (commands, receipt))
        });
        let (commands, receipt) = match submitted {
            Ok(submitted) => submitted,
            Err(error) => {
                if let Some(frame) = &frame { let _ = be::discard(frame); }
                return Err(error);
            }
        };
        be::complete_through(&self.queue, receipt.epoch).map_err(|_| Error::Host("could not complete GPU work"))?;
        self.commands = Some(commands);
        self.completed = self.submission;
        self.images.submitted(self.submission);
        self.retire_images(self.completed)?;
        self.presented_revision = Some(revision);
        self.present_debt = false;
        self.held = None;
        self.canvas_pending = ui.damage_list().count != 0 || has_layers;
        let after = count();
        if let Some(trace) = trace {
            *trace = [prepared_count - before, 0, after - prepared_count, 0];
        }
        Ok(true)
    }

    fn record_frame(
        &mut self, window: &mut Window, ui: &Ui, commands: &be::Commands, frame: Option<&be::Frame>,
        size: [u32; 2], has_layers: bool, prepared: &mut dyn FnMut(),
    ) -> Result<be::Receipt, Error> {
        let renderer = self.renderer.as_mut().expect("Live graphics renderer");
        let ground = ui.theme().tokens.panel;
        let scale = window.scale() as f32;
        let animation_only = !self.canvas_pending && has_layers && self.composed.is_some();
        let damage = animation_only.then(|| layer_damage(ui, scale, size));
        renderer.exclude_promoted(has_layers)?;
        let native = be::native_commands(commands).map_err(|_| Error::Host("could not read command buffer"))?;
        let ui_commands = Commands { size: core::mem::size_of::<Commands>() as u32, vk_command_buffer: native.vk_command_buffer, mtl_command_buffer: native.mtl_command_buffer };
        self.submission = self.submission.saturating_add(1);
        renderer.prepare(&ui_commands, self.submission, self.completed)?;
        prepared();

        let passes = &mut self.passes;
        let clear = (ground.r as f64 / 255.0, ground.g as f64 / 255.0, ground.b as f64 / 255.0, 1.0);
        if !animation_only {
            let color = color_attachment(&self.canvas, Load::Clear, clear);
            let encoder = open_pass(&self.device, commands, &mut passes.target, &mut passes.canvas, color)?;
            let pass = Self::pass(commands, &encoder, size, scale)?;
            draw_canvas(renderer, commands, &self.canvas, encoder, pass, &mut || {
                let color = color_attachment(&self.canvas, Load::Load, (0.0, 0.0, 0.0, 1.0));
                open_pass(&self.device, commands, &mut passes.target, &mut passes.backdrop, color)
            })?;
        }
        let present_from = if has_layers {
            if self.composed.is_none() { self.composed = Some(offscreen(&self.device, (size[0] as i64, size[1] as i64))?); }
            let target = self.composed.as_ref().ok_or(Error::Host("composed target missing"))?;
            let (cached, load) = if animation_only { (&mut passes.composite_load, Load::Load) } else { (&mut passes.composite, Load::DontCare) };
            let color = color_attachment(target, load, (0.0, 0.0, 0.0, 1.0));
            let encoder = open_pass(&self.device, commands, &mut passes.target, cached, color)?;
            let pass = Self::pass(commands, &encoder, size, scale)?;
            let canvas = be::native_texture(&self.canvas).map_err(|_| Error::Host("could not read canvas texture"))?;
            let image = Image::rgba8(canvas.width, canvas.height, canvas.vk_image_view, canvas.mtl_texture);
            renderer.composite(&pass, Some(&image), damage)?;
            be::end_render(&encoder).map_err(|_| Error::Host("could not end composite pass"))?;
            target
        } else { &self.canvas };

        match frame {
            Some(frame) => {
                window.request_frame();
                let scissor = damage.map(|[x, y, w, h]| ogpu_core::render_pass::Rect { x: x as i64, y: y as i64, width: w as i64, height: h as i64 });
                be::commit_present_damage(commands, present_from, frame, scissor.as_ref().map(std::slice::from_ref))
                    .map_err(|_| Error::Host("could not present"))
            }
            None => be::commit(commands).map_err(|_| Error::Host("could not submit")),
        }
    }

    pub fn screenshot(&mut self, window: &mut Window, ui: &Ui) -> Result<(u32, u32, Vec<u8>), Error> {
        self.draw_forced(window, ui, None)?;
        let stride = self.extent.drawable.0 * 4;
        let pixels = be::read_texture(&self.canvas, stride).map_err(|_| Error::Host("could not read canvas"))?;
        Ok((self.extent.drawable.0 as u32, self.extent.drawable.1 as u32, pixels))
    }

    pub fn surface_changed(&self, window: &Window) -> bool {
        window.extent() != self.extent
    }

    pub fn needs_present(&self) -> bool { self.present_debt || self.held.is_some() || self.canvas_pending }
    pub fn acquire_wall(&self) -> std::time::Duration { self.acquire_wall }

    pub fn verify_canvas(&mut self, ui: &Ui, scale: f32) -> Result<bool, Error> {
        let size = [self.extent.drawable.0 as u32, self.extent.drawable.1 as u32];
        if size[0] == 0 || size[1] == 0 { return Ok(true); }
        self.wait().map_err(|_| Error::Host("could not wait for graphics before canvas check"))?;
        let stride = size[0] as i64 * 4;
        let canvas_pixels = be::read_texture(&self.canvas, stride)
            .map_err(|_| Error::Host("could not read canvas"))?;
        let resize = self.check.as_ref().map_or(true, |t| {
            be::native_texture(t).map(|n| n.width != size[0] || n.height != size[1]).unwrap_or(true)
        });
        if resize {
            if let Some(old) = self.check.take() { let _ = be::destroy_texture(&old); }
            self.check = Some(offscreen(&self.device, (size[0] as i64, size[1] as i64))?);
        }
        let check = self.check.as_ref().ok_or(Error::Host("canvas check target missing"))?;
        let renderer = self.renderer.as_mut().expect("Live graphics renderer");
        let ground = ui.theme().tokens.panel;
        let commands = be::begin_commands(&self.queue).map_err(|_| Error::Host("could not begin canvas check"))?;
        renderer.exclude_promoted(!ui.promoted().is_empty())?;
        let native = be::native_commands(&commands).map_err(|_| Error::Host("could not read command buffer"))?;
        let ui_commands = Commands {
            size: core::mem::size_of::<Commands>() as u32,
            vk_command_buffer: native.vk_command_buffer,
            mtl_command_buffer: native.mtl_command_buffer,
        };
        self.submission = self.submission.saturating_add(1);
        renderer.prepare(&ui_commands, self.submission, self.completed)?;
        let open = |load, clear| {
            be::render_encoder(&commands, &RenderTarget {
                colors: vec![color_attachment(check, load, clear)],
                depth: None,
            }).map_err(|_| Error::Host("could not open canvas check pass"))
        };
        let clear = (ground.r as f64 / 255.0, ground.g as f64 / 255.0, ground.b as f64 / 255.0, 1.0);
        let encoder = open(Load::Clear, clear)?;
        let pass = Self::pass(&commands, &encoder, size, scale)?;
        draw_canvas(renderer, &commands, check, encoder, pass, &mut || open(Load::Load, (0.0, 0.0, 0.0, 1.0)))?;
        let receipt = be::commit(&commands).map_err(|_| Error::Host("could not submit canvas check"))?;
        be::complete_through(&self.queue, receipt.epoch)
            .map_err(|_| Error::Host("could not finish canvas check"))?;
        let check_pixels = be::read_texture(check, stride).map_err(|_| Error::Host("could not read canvas check"))?;
        Ok(canvas_pixels == check_pixels)
    }

    /// RGBA8 pixels uploaded for gallery fixtures and kept alive with the graphics device.
    pub fn image_rgba8(&mut self, w: i32, h: i32, rgba: &[u8]) -> Result<Image, Error> {
        use ogpu_core::types::{Extent, Origin};
        let (w, h) = (w as i64, h as i64);
        let texture = be::create_texture(&self.device, TextureDescriptor {
            label: Some("pxui_host.image".into()), width: w, height: h, depth: 1, mip_levels: 1, sample_count: 1,
            format: TextureFormat::Rgba8Unorm,
            usage: vec![TextureUsage::TextureBinding, TextureUsage::TextureCopyDst],
        }).map_err(|_| Error::Gpu)?;
        be::write_texture(
            &texture, None, Origin { x: 0, y: 0, z: 0 }, Extent { width: w, height: h, depth: 1 }, w * 4, rgba,
        ).map_err(|_| Error::Gpu)?;
        let native = be::native_texture(&texture).map_err(|_| Error::Gpu)?;
        let image = Image::rgba8(native.width, native.height, native.vk_image_view, native.mtl_texture);
        self.extras.push(texture);
        Ok(image)
    }

    pub fn close(self) -> Result<(), Error> {
        self.wait().map_err(|_| Error::Host("could not wait for graphics completion"))
    }

    /// Waits for submitted work a draw did not already wait for: the backend refuses an epoch that is complete.
    fn wait(&self) -> Result<(), ogpu_core::error::Error> {
        let submitted = be::gpu_timing(&self.queue).submitted_epoch;
        if submitted > be::completed_epoch(&self.queue) { be::complete_through(&self.queue, submitted) } else { Ok(()) }
    }

    fn retire_images(&mut self, completed: u64) -> Result<(), pxui::Error> {
        self.images.retire_completed(completed, self.renderer.as_mut().expect("Live graphics renderer"))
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
        let _ = self.images.destroy();
        if let Some(target) = self.composed.take() { let _ = be::destroy_texture(&target); }
        if let Some(target) = self.check.take() { let _ = be::destroy_texture(&target); }
        for extra in self.extras.drain(..) { let _ = be::destroy_texture(&extra); }
        let _ = be::destroy_texture(&self.canvas);
        if let Some(surface) = self.surface.take() { let _ = be::destroy_surface(&surface); }
        let _ = be::destroy_queue(&self.queue);
        let _ = be::destroy_device(&self.device);
    }
}

fn color_attachment(texture: &be::Texture, load: Load, clear: (f64, f64, f64, f64)) -> ColorAttachment {
    ColorAttachment { texture: texture.clone(), resolve: None, load, store: Store::Store, clear }
}

fn open_pass(
    device: &be::Device, commands: &be::Commands, target: &mut RenderTarget,
    cached: &mut Option<be::PreparedRenderTarget>, color: ColorAttachment,
) -> Result<RenderEncoder, Error> {
    target.colors.clear();
    target.colors.push(color);
    if let Some(pass) = cached.as_mut().filter(|pass| pass.compatible(target)) {
        return be::render_prepared(commands, pass).map_err(|_| Error::Host("could not reopen render pass"));
    }
    let pass = be::prepare_render_target(device, target.clone()).map_err(|_| Error::Host("could not prepare render target"))?;
    be::render_prepared(commands, cached.insert(pass)).map_err(|_| Error::Host("could not open render pass"))
}

fn draw_canvas(
    renderer: &mut Renderer, commands: &be::Commands, canvas: &be::Texture, mut encoder: RenderEncoder,
    pass: Pass, resume: &mut dyn FnMut() -> Result<RenderEncoder, Error>,
) -> Result<(), Error> {
    renderer.draw_with_split(&pass, &mut |record| {
        be::end_render(&encoder).map_err(|_| Error::Host("could not end render pass for backdrop"))?;
        let native = be::native_texture(canvas).map_err(|_| Error::Host("could not read canvas for backdrop"))?;
        record(&Image::rgba8(native.width, native.height, native.vk_image_view, native.mtl_texture))?;
        encoder = resume()?;
        Graphics::pass(commands, &encoder, [pass.width_px, pass.height_px], pass.scale)
    })?;
    be::end_render(&encoder).map_err(|_| Error::Host("could not end render pass"))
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
