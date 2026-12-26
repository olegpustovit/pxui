//! Offscreen painter cases on Metal (macOS) or fatal-validation Vulkan (Windows): one golden scene
//! with every instance kind, analytic spot checks, the one-draw-per-layer rule and a zero-allocation
//! warm frame. `RAYS_UPDATE_FIXTURES=1` rewrites the golden.
use mem_sys as _; // the counting global allocator
use ogpu_core::backend::{self as be, ColorAttachment, Device, Queue, RenderEncoder, RenderTarget, Texture};
use ogpu_core::error::{self, Error};
use ogpu_core::pipeline::{ColorFormat, DepthFormat};
use ogpu_core::render_pass::{Load, Store};
use ogpu_core::types::{Extent, Origin, TextureDescriptor, TextureFormat, TextureUsage};
use pxui_core::draw::{borders, fit, kind, nine_slice, Fit};
use pxui_core::ui_core::{cull_bounds, CullRun, Layer};
use pxui_render::{flags, ramp, AtlasKind, Blurred, Break, Instance, Painter, View};

#[path = "../../../../tools/t/png.rs"]
mod png;
#[path = "partial_equals_full.rs"]
mod partial_equals_full;

const W: u32 = 128;
const H: u32 = 96;
const SCALE: u32 = 2;
const BG: [u8; 4] = [204, 204, 204, 255];

fn ok<T>(result: Result<T, Error>) -> T { result.unwrap_or_else(|e| panic!("{}", error::to_string(&e))) }

/// A device on the platform backend, or None (reported as a skip) where neither exists.
fn open() -> Option<Device> {
    #[cfg(any(windows, target_os = "linux"))]
    ogpu_core::impl_::select(ogpu_core::impl_::Impl {
        backend: ogpu_vulkan::impl_::BACKEND,
        create_driver: || ogpu_vulkan::backend::create_with_validation((true, true)),
        live_handles: ogpu_vulkan::impl_::live_handles,
    });
    #[cfg(target_os = "macos")]
    ogpu_core::impl_::select(ogpu_metal::impl_::implementation());
    if !cfg!(any(windows, target_os = "linux", target_os = "macos")) {
        println!("RAYS_TEST_SKIP: no native OGPU implementation on this platform");
        assert!(std::env::var("RAYS_ALLOW_SKIP").as_deref() == Ok("1"), "RAYS_ALLOW_SKIP=1 explicitly permits skipping");
        return None;
    }
    Some(ok(be::create_device(ok(ogpu_core::impl_::create_driver()))))
}

fn texture(device: &Device, width: u32, height: u32, usage: &[TextureUsage]) -> Texture {
    ok(be::create_texture(device, TextureDescriptor {
        label: Some("pxui_render.test".into()), width: width as i64, height: height as i64, depth: 1, mip_levels: 1,
        sample_count: 1, format: TextureFormat::Rgba8Unorm, usage: usage.to_vec(),
    }))
}

fn target(device: &Device) -> Texture {
    texture(device, W * SCALE, H * SCALE, &[TextureUsage::RenderAttachment, TextureUsage::TextureCopySrc, TextureUsage::TextureBinding])
}

/// Open a clearing pass on `target`, run `body`, submit and wait.
fn pass(queue: &Queue, target: &Texture, body: &mut dyn FnMut(&RenderEncoder)) { pass_with(queue, target, Load::Clear, body) }

fn pass_with(queue: &Queue, target: &Texture, load: Load, body: &mut dyn FnMut(&RenderEncoder)) {
    let commands = ok(be::begin_commands(queue));
    let clear = (BG[0] as f64 / 255.0, BG[1] as f64 / 255.0, BG[2] as f64 / 255.0, 1.0);
    let encoder = ok(be::render_encoder(&commands, &RenderTarget {
        colors: vec![ColorAttachment { texture: target.clone(), resolve: None, load, store: Store::Store, clear }],
        depth: None,
    }));
    body(&encoder);
    ok(be::end_render(&encoder));
    let receipt = ok(be::commit(&commands));
    ok(be::complete_through(queue, receipt.epoch));
}

fn painter(device: &Device) -> Painter {
    ok(Painter::new(device, ColorFormat::Rgba8Unorm, DepthFormat::NoDepth, 1, (64, 64), (256, 32)))
}

#[cfg(target_os = "macos")]
fn gpu_shared_atlas_initialization_bounds_scratch() {
    let Some(device) = open() else { return };
    if be::capabilities(&device).unified_memory {
        mem_sys::local_reset();
        let mut painter = ok(Painter::new(&device, ColorFormat::Rgba8Unorm, DepthFormat::NoDepth, 1, (1024, 2049), (1024, 257)));
        let mask_peak = mem_sys::local_peak_bytes();
        mem_sys::local_reset();
        ok(painter.prepare_color());
        let color_peak = mem_sys::local_peak_bytes();
        assert!(mask_peak < 512 * 1024 && color_peak < 512 * 1024, "peak atlas setup bytes: {mask_peak} mask, {color_peak} color");
        for (page, stride) in [(AtlasKind::Mask, 1024), (AtlasKind::Color, 4096)] {
            let pixels = ok(be::read_texture(painter.atlas(page).unwrap(), stride));
            assert!(pixels.iter().all(|&pixel| pixel == 0));
        }
        println!("ATLAS_SETUP_PEAK mask_bytes={mask_peak} color_bytes={color_peak}");
    }
    ok(be::destroy_device(&device));
}

/// Synthetic atlas content: an 8x8 ring glyph in the mask atlas at (16, 16), a 4x4 checker at (0, 0)
/// of the colour atlas.
fn upload_atlases(painter: &mut Painter, glyph: &[u8], checker: &[u8]) {
    ok(painter.upload(AtlasKind::Mask, 16, 16, 8, 8, glyph, 8));
    ok(painter.upload(AtlasKind::Color, 0, 0, 4, 4, checker, 16));
    let mut row = [0u8; 1024];
    ramp(&[(0.0, RED), (0.5, GREEN), (1.0, BLUE)], &mut row);
    ok(painter.upload(AtlasKind::Color, 0, 8, 256, 1, &row, 1024));
}

/// Views the scene names: 1 fades and shifts, 2 turns a little about its rect's centre.
fn set_scene_views(painter: &mut Painter) {
    let faded = View { offset: [8.0, 0.0], opacity: 0.5, ..View::IDENTITY };
    ok(painter.set_view(1, faded));
    ok(painter.set_view(2, View::rotation(0.3, [117.0, 88.0])));
}

fn atlas_bytes() -> (Vec<u8>, Vec<u8>) {
    let glyph = (0..64).map(|i| {
        let (x, y) = ((i % 8) as f32 - 3.5, (i / 8) as f32 - 3.5);
        let d = (x * x + y * y).sqrt();
        if (1.5..3.5).contains(&d) { 255 } else { 0 }
    }).collect();
    let checker = (0..16).flat_map(|i| if (i % 4 + i / 4) % 2 == 0 { [255, 255, 255, 255] } else { [20, 40, 160, 255] }).collect();
    (glyph, checker)
}

const RED: [u8; 4] = [220, 40, 40, 255];
const BLUE: [u8; 4] = [40, 80, 220, 255];
const GREEN: [u8; 4] = [30, 170, 70, 255];
const INK: [u8; 4] = [30, 30, 40, 255];

/// Every kind in a 128x96-point scene.
fn scene() -> Vec<Instance> {
    let tau = std::f32::consts::TAU;
    vec![
        Instance::rect([4.0, 4.0, 28.0, 20.0], RED),
        Instance::rect([32.0, 4.0, 60.0, 20.0], BLUE).radii([0.0, 4.0, 8.0, 2.0]),
        Instance::rect([64.0, 4.0, 92.0, 20.0], [250, 210, 60, 255]).radii([4.0; 4]).border(2.0, INK),
        Instance::rect([96.0, 4.0, 124.0, 20.0], RED).linear([0.0, 0.5], [1.0, 0.5], BLUE),
        Instance::rect([4.0, 24.0, 28.0, 48.0], GREEN).radial([0.5, 0.5], [0.5, 0.5], [200, 40, 200, 255]),
        Instance::rect([32.0, 24.0, 56.0, 48.0], RED).radii([12.0; 4]).conic([0.5, 0.5], 0.0, BLUE),
        Instance::shadow([64.0, 26.0, 84.0, 42.0], [4.0; 4], [0, 0, 0, 160], [2.0, 2.0], 3.0, 0.0, false),
        Instance::rect([64.0, 26.0, 84.0, 42.0], [255, 255, 255, 255]).radii([4.0; 4]),
        Instance::rect([96.0, 26.0, 120.0, 44.0], [255, 255, 255, 255]).radii([6.0; 4]),
        Instance::shadow([96.0, 26.0, 120.0, 44.0], [6.0; 4], [0, 0, 0, 200], [2.0, 2.0], 2.0, 1.0, true),
        Instance::line([4.0, 54.0], [40.0, 60.0], 2.0, INK),
        Instance::line([4.0, 64.0], [40.0, 64.0], 2.0, BLUE).dash(4.0, 2.0, 0.0).round_caps(),
        Instance::arc([56.0, 62.0], 8.0, 0.0, 0.7 * tau, 2.0, RED),
        Instance::arc([56.0, 62.0], 4.0, 0.0, -0.5 * tau, 1.0, BLUE).dash(2.0, 1.5, 0.0),
        Instance::curve([72.0, 68.0], [82.0, 48.0], [92.0, 68.0], 1.5, GREEN),
        Instance::mask([100.0, 52.0, 116.0, 68.0], [16.0 / 64.0, 16.0 / 64.0, 24.0 / 64.0, 24.0 / 64.0], INK),
        Instance::image([4.0, 72.0, 20.0, 88.0], [0.0, 0.0, 4.0 / 256.0, 4.0 / 32.0], [255, 255, 255, 255]),
        Instance::rect([24.0, 72.0, 56.0, 92.0], GREEN).clip([30, 76, 50, 88], 4.0),
        Instance::rect([60.0, 72.0, 80.0, 92.0], BLUE).view(1),
        Instance::rect([92.0, 72.0, 106.0, 92.0], [255, 255, 255, 255]).border(3.0, INK).sides(flags::rect::BOTTOM),
        Instance::rect([108.0, 72.0, 126.0, 80.0], [0; 4]).linear([0.0, 0.5], [1.0, 0.5], [0; 4]).ramp(8),
        Instance::rect([108.0, 84.0, 126.0, 92.0], BLUE).view(2),
    ]
}

fn render_scene(device: &Device, queue: &Queue) -> Vec<u8> {
    let mut painter = painter(device);
    let (glyph, checker) = atlas_bytes();
    upload_atlases(&mut painter, &glyph, &checker);
    set_scene_views(&mut painter);
    let target = target(device);
    let instances = scene();
    painter.begin_frame();
    pass(queue, &target, &mut |encoder| ok(painter.draw(encoder, [W * SCALE, H * SCALE], SCALE as f32, &instances, &[])));
    assert_eq!(painter.draw_calls(), 1, "a layer without breaks is one draw call");
    let pixels = ok(be::read_texture(&target, (W * SCALE * 4) as i64));
    ok(be::destroy_texture(&target));
    pixels
}

fn finish(device: Device, queue: Queue) {
    ok(be::destroy_queue(&queue));
    ok(be::destroy_device(&device));
}

/// The pixel under logical point (x, y).
fn at(pixels: &[u8], x: f32, y: f32) -> [u8; 4] {
    let (px, py) = ((x * SCALE as f32) as usize, (y * SCALE as f32) as usize);
    let i = (py * (W * SCALE) as usize + px) * 4;
    pixels[i..i + 4].try_into().unwrap()
}

fn near(a: [u8; 4], b: [u8; 4], tolerance: i32) -> bool { a.iter().zip(b).all(|(x, y)| (*x as i32 - y as i32).abs() <= tolerance) }

/// Metal handles live on the process main thread, which libtest never gives a test: this target is
/// `harness = false` and speaks just enough of libtest's protocol (`--list`, names to filter).
fn main() {
    let cases: &[(&str, fn())] = &[
        ("partial_equals_full_mock", partial_equals_full::mock),
        ("gpu_partial_equals_full", partial_equals_full::native),
        ("promoted_surface_mock", partial_equals_full::promoted_mock),
        ("gpu_promoted_parity_1x", partial_equals_full::promoted_parity_1x),
        ("gpu_promoted_parity_2x", partial_equals_full::promoted_parity_2x),
        ("cull_runs_select_in_paint_order", runs_select_in_paint_order_with_transforms_merging_and_layer_fallback),
        ("gpu_instance_bounds_contain_coverage", gpu_instance_bounds_contain_coverage),
        ("gpu_cull_preserves_texture_breaks", gpu_cull_preserves_texture_breaks),
        ("gpu_a_change_cut_along_its_covers_paints_the_same_picture", gpu_a_change_cut_along_its_covers_paints_the_same_picture),
        ("gpu_backdrop_reuse_requires_damage_contract", partial_equals_full::backdrop_reuse),
        ("gpu_scene_golden_and_spot_checks", gpu_scene_golden_and_spot_checks),
        ("gpu_processor_paints_the_same_picture", gpu_processor_paints_the_same_picture),
        ("gpu_light_text_does_not_jump_while_its_colour_fades", gpu_light_text_does_not_jump_while_its_colour_fades),
        #[cfg(target_os = "macos")]
        ("gpu_shared_atlas_initialization_bounds_scratch", gpu_shared_atlas_initialization_bounds_scratch),
        ("gpu_second_atlas_pages_sample_in_one_draw", gpu_second_atlas_pages_sample_in_one_draw),
        ("shared_second_atlas_activates_after_prepare_without_replacing_first_page", shared_second_atlas_activates_after_prepare_without_replacing_first_page),
        ("shared_second_atlas_keeps_visible_glyphs_after_activation", shared_second_atlas_keeps_visible_glyphs_after_activation),
        ("shared_system_preferences_change_native_pixels_without_warm_allocations", shared_system_preferences_change_native_pixels_without_warm_allocations),
        ("shared_public_view_controls_keep_native_draws_and_instances", shared_public_view_controls_keep_native_draws_and_instances),
        ("shared_view_changes_between_scissored_draws", shared_view_changes_between_scissored_draws),
        ("shared_damage_scissors_preserve_overlap_and_gaps", shared_damage_scissors_preserve_overlap_and_gaps),
        ("shared_public_measured_rows_render_settled_clipped_heights", shared_public_measured_rows_render_settled_clipped_heights),
        ("gpu_one_draw_per_layer", gpu_one_draw_per_layer),
        ("gpu_redundant_rect_clip_preserves_coverage", gpu_redundant_rect_clip_preserves_coverage),
        ("gpu_solid_batch_matches_analytic_fallback", gpu_solid_batch_matches_analytic_fallback),
        ("gpu_warm_frame_allocates_nothing", gpu_warm_frame_allocates_nothing),
        ("gpu_prepared_target_validation", gpu_prepared_target_validation),
        ("gpu_view_scale_and_rotation", gpu_view_scale_and_rotation),
        ("gpu_per_side_borders", gpu_per_side_borders),
        ("gpu_ramp_gradient", gpu_ramp_gradient),
        ("gpu_retained_layer_writes_only_dirty_ranges", gpu_retained_layer_writes_only_dirty_ranges),
        ("gpu_retained_layer_growth_by_a_few_instances_allocates_nothing", gpu_retained_layer_growth_by_a_few_instances_allocates_nothing),
        ("gpu_view_table_past_255", gpu_view_table_past_255),
        ("gpu_grid_instance_equals_dots", gpu_grid_instance_equals_dots),
        ("gpu_blur_translucent_source", gpu_blur_translucent_source),
        ("gpu_blur_saturation", gpu_blur_saturation),
        ("gpu_blur_prepared_targets", gpu_blur_prepared_targets),
        ("gpu_backdrop_blur", gpu_backdrop_blur),
        ("gpu_smooth_image", gpu_smooth_image),
        ("gpu_pixels_image", gpu_pixels_image),
        ("gpu_backdrop_blur_panel", gpu_backdrop_blur_panel),
        ("fit_modes_place_and_crop", fit_modes_place_and_crop),
        ("nine_slice_corners_stay_and_centre_stretches", nine_slice_corners_stay_and_centre_stretches),
        ("shared_device_matches_kit_panel", shared_device_matches_kit_panel),
        ("shared_no_submit", shared_no_submit),
        ("shared_teardown", shared_teardown),
        ("shared_frame_serials", shared_frame_serials),
        ("shared_backdrop_blur", shared_backdrop_blur),
        ("shared_large_blurred_layer_allocates_nothing", shared_large_blurred_layer_allocates_nothing),
        #[cfg(target_os="macos")]
        ("shared_backdrop_blur_bgra", shared_backdrop_blur_bgra),
        ("shared_backdrop_blur_requires_resize_without_leaking", shared_backdrop_blur_requires_resize_without_leaking),
        ("shared_draw_callback_refuses_nested_renderer_resize", shared_draw_callback_refuses_nested_renderer_resize),
        ("shared_resize_validation", shared_resize_validation),
        ("shared_foreign_image_wrappers_retire_without_leaking_or_destroying_the_source", shared_foreign_image_wrappers_retire_without_leaking_or_destroying_the_source),
        ("shared_skipped_draws", shared_skipped_draws),
        ("shared_in_order_draw_batches_a_popup_layer_with_the_base", shared_in_order_draw_batches_a_popup_layer_with_the_base),
        ("shared_layer_borrows_survive_acknowledgment_and_publish_patches", shared_layer_borrows_survive_acknowledgment_and_publish_patches),
        ("shared_inline_spans_render_colors_background_and_rule", shared_inline_spans_render_colors_background_and_rule),
        ("shared_pixel_fit_text_matches_explicit_width_pixels", shared_pixel_fit_text_matches_explicit_width_pixels),
        ("shared_ellipsis_modes_native_pixels_and_warm_draw", shared_ellipsis_modes_native_pixels_and_warm_draw),
        #[cfg(target_os="macos")]
        ("shared_system_fonts_render_scripts_emoji_and_zero_warm_allocations", shared_system_fonts_render_scripts_emoji_and_zero_warm_allocations),
        ("shared_inline_ligature_color_preserves_native_coverage", shared_inline_ligature_color_preserves_native_coverage),
        ("shared_large_image_layer_allocates_nothing", shared_large_image_layer_allocates_nothing),
        ("shared_foreign_image_gallery_reuses_wrappers_and_releases_only_completed_images", shared_foreign_image_gallery_reuses_wrappers_and_releases_only_completed_images),
        ("shared_filled_triangle_pixels_cover_both_windings_in_one_warm_draw",shared_filled_triangle_pixels_cover_both_windings_in_one_warm_draw),
        ("shared_fractional_fills_render_thin_bars_in_one_warm_draw", shared_fractional_fills_render_thin_bars_in_one_warm_draw),
        ("shared_section_list_pins_native_pixels_without_gutters_or_warm_allocations",shared_section_list_pins_native_pixels_without_gutters_or_warm_allocations),
    ];
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--ignored") { return; }
    if args.iter().any(|a| a == "--list") {
        for &(name, _) in cases { println!("{name}: test"); }
        return;
    }
    let filters: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    for &(name, case) in cases {
        if !filters.is_empty() && !filters.iter().any(|f| *f == name) { continue; }
        if std::panic::catch_unwind(case).is_err() { std::process::exit(101); }
        println!("test {name} ... ok");
    }
}

fn gpu_scene_golden_and_spot_checks() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let pixels = render_scene(&device, &queue);
    finish(device, queue);

    assert_eq!(at(&pixels, 16.0, 12.0), RED, "solid fill centre");
    assert_eq!(at(&pixels, 46.0, 12.0), BLUE, "rounded rect centre");
    assert_eq!(at(&pixels, 59.6, 4.4), BG, "pixel inside the 4-point top-right corner is outside the shape");
    assert_eq!(at(&pixels, 32.2, 4.2), BLUE, "square top-left corner is filled");
    assert_eq!(at(&pixels, 78.0, 12.0), [250, 210, 60, 255], "bordered rect fill");
    assert_eq!(at(&pixels, 78.0, 4.6), INK, "inside border");
    assert_eq!(at(&pixels, 29.5, 80.0), BG, "clip excludes the rect left of it");
    assert_eq!(at(&pixels, 40.0, 82.0), GREEN, "inside the clip");
    assert_eq!(at(&pixels, 30.6, 76.4), BG, "rounded clip corner excludes");
    assert_eq!(at(&pixels, 64.0, 82.0), BG, "view offset moved the rect right");
    assert!(near(at(&pixels, 86.0, 82.0), [122, 142, 212, 255], 2), "view opacity halves the rect: {:?}", at(&pixels, 86.0, 82.0));
    assert!(near(at(&pixels, 108.0, 60.0), BG, 0) && near(at(&pixels, 101.0, 60.0), BG, 0), "glyph hole and margin are background");
    assert_eq!(at(&pixels, 104.6, 60.0), INK, "glyph ring is ink");
    assert_eq!(at(&pixels, 99.0, 90.0), INK, "bottom-only border band");
    assert_eq!(at(&pixels, 99.0, 80.0), [255, 255, 255, 255], "no border above the band");
    assert!(near(at(&pixels, 117.0, 76.0), GREEN, 6), "3-stop ramp middle is the middle stop: {:?}", at(&pixels, 117.0, 76.0));
    assert_eq!(at(&pixels, 117.0, 88.0), BLUE, "rotated view keeps its centre");
    assert_eq!(at(&pixels, 5.0, 73.0), [255, 255, 255, 255], "checker texel 0");
    assert_eq!(at(&pixels, 9.0, 73.0), [20, 40, 160, 255], "checker texel 1");

    let golden = format!("{}/../../../fixtures/pxui_render/scene_{SCALE}x.png", env!("CARGO_MANIFEST_DIR"));
    if std::env::var("RAYS_UPDATE_FIXTURES").as_deref() == Ok("1") {
        std::fs::create_dir_all(std::path::Path::new(&golden).parent().unwrap()).unwrap();
        std::fs::write(&golden, png::encode(W * SCALE, H * SCALE, &pixels)).unwrap();
    }
    let (w, h, expected) = png::decode(&std::fs::read(&golden).expect("golden; refresh with RAYS_UPDATE_FIXTURES=1"));
    assert_eq!((w, h), (W * SCALE, H * SCALE), "golden size");
    let (mut different, mut first, mut max) = (0, None, 0);
    for (i, (a, b)) in pixels.chunks(4).zip(expected.chunks(4)).enumerate() {
        max = max.max(a.iter().zip(b).map(|(x, y)| (*x as i32 - *y as i32).abs()).max().unwrap());
        // designed limit (specification/pxui.md): 2 levels (measured max: Metal 0, Vulkan 1) absorb transcendental differences on edges.
        if !near(a.try_into().unwrap(), b.try_into().unwrap(), 2) {
            different += 1;
            first.get_or_insert((i as u32 % w, i as u32 / w));
        }
    }
    println!("pxui_render golden max per-channel difference: {max}");
    assert_eq!(different, 0, "{different} pixels differ from {golden}, first at {first:?}");
}

fn gpu_one_draw_per_layer() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let mut painter = painter(&device);
    let target = target(&device);
    let external = texture(&device, 4, 4, &[TextureUsage::TextureBinding, TextureUsage::TextureCopyDst]);
    ok(be::write_texture(&external, None, Origin { x: 0, y: 0, z: 0 }, Extent { width: 4, height: 4, depth: 1 }, 16, &[255; 64]));
    // A scroll list: every row clipped differently, rows of three kinds.
    let rows: Vec<Instance> = (0..300).map(|i| {
        let y = (i % 40) as f32 * 2.0;
        let clip = [0, (i % 7) as i16 * 4, 128, 96 - (i % 5) as i16 * 4];
        match i % 3 {
            0 => Instance::rect([2.0, y, 60.0, y + 2.0], RED).clip(clip, 2.0),
            1 => Instance::mask([62.0, y, 70.0, y + 2.0], [0.0, 0.0, 0.1, 0.1], INK).clip(clip, 0.0),
            _ => Instance::line([72.0, y], [120.0, y + 1.0], 1.0, BLUE).clip(clip, 0.0),
        }
    }).collect();
    painter.begin_frame();
    pass(&queue, &target, &mut |encoder| ok(painter.draw(encoder, [W * SCALE, H * SCALE], SCALE as f32, &rows, &[])));
    assert_eq!(painter.draw_calls(), 1, "clips do not split a layer");
    let breaks = [Break { at_instance: 100, texture: Some(external.clone()) }, Break { at_instance: 200, texture: None }];
    painter.begin_frame();
    pass(&queue, &target, &mut |encoder| ok(painter.draw(encoder, [W * SCALE, H * SCALE], SCALE as f32, &rows, &breaks)));
    assert_eq!(painter.draw_calls(), 4, "two breaks make three draws");
    let bad = [Break { at_instance: 200, texture: None }, Break { at_instance: 100, texture: None }];
    pass(&queue, &target, &mut |encoder| assert!(painter.draw(encoder, [W * SCALE, H * SCALE], SCALE as f32, &rows, &bad).is_err(), "unordered breaks are refused"));
    assert!(painter.set_view(0, View::IDENTITY).is_err(), "view 0 stays the identity");
    for texture in [&target, &external] { ok(be::destroy_texture(texture)); }
    drop(painter);
    finish(device, queue);
}

fn gpu_redundant_rect_clip_preserves_coverage() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let mut painter = painter(&device);
    ok(painter.set_view(1, View {
        offset: [0.125, -0.25],
        clip: [8.25, 4.5, 65.0, 40.25],
        ..View::IDENTITY
    }));
    ok(painter.set_view(2, View::rotation(0.25, [22.0, 42.0])));
    let square = Instance::rect([3.0, 4.0, 32.0, 28.0], RED).clip([1, 2, 34, 30], 0.0);
    let thin = Instance::rect([10.25, 3.125, 10.875, 34.0], BLUE);
    let both_clips = Instance::rect([0.0, 0.0, 80.25, 46.5], GREEN).clip([4, 8, 34, 37], 0.0).view(1);
    let rows = [
        square,
        both_clips,
        thin.clip([0, 0, 20, 40], 0.0).view(1),
        thin,
        square.clip([5, 5, 18, 19], 4.0),
        Instance::rect([19.75, 12.25, 54.25, 45.0], [255, 0, 200, 125]),
        Instance::rect([11.25, 30.0, 25.25, 52.125], BLUE).view(2),
    ];
    let mut reference = rows;
    for row in &mut reference {
        // A border-side flag without a border keeps the instance clip with the same paint.
        row.flags |= flags::rect::TOP;
    }
    for scale in [1.0, 1.5, 2.0] {
        let size = [(127.0 * scale) as u32, (95.0 * scale) as u32];
        let target = texture(&device, size[0], size[1], &[TextureUsage::RenderAttachment, TextureUsage::TextureCopySrc]);
        for _ in 0..3 {
            painter.begin_frame();
            pass(&queue, &target, &mut |encoder| ok(painter.draw(encoder, size, scale, &rows, &[])));
        }
        let mut render = |instances: &[Instance]| {
            painter.begin_frame();
            let before = painter.draw_calls();
            pass(&queue, &target, &mut |encoder| {
                mem_sys::local_reset();
                ok(painter.draw(encoder, size, scale, instances, &[]));
                assert_eq!(mem_sys::local_alloc_count(), 0, "warm rectangle draw");
            });
            assert_eq!(painter.draw_calls() - before, 1);
            ok(be::read_texture(&target, i64::from(size[0]) * 4))
        };
        let actual = render(&rows);
        let expected = render(&reference);
        let first = actual.iter().zip(&expected).position(|(a, b)| a != b);
        assert_eq!(first, None, "coverage differs at {scale}x");
        assert_eq!(&actual[0..4], &BG, "clear pixel");
        assert!(actual.chunks_exact(4).any(|p| p == RED), "opaque rect was drawn");
        ok(be::destroy_texture(&target));
    }
    drop(painter);
    finish(device, queue);
}

fn gpu_solid_batch_matches_analytic_fallback() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let mut painter = painter(&device);
    for scale in [1.0, 2.0] {
        let size = [(127.0 * scale) as u32, (95.0 * scale) as u32];
        let target = texture(&device, size[0], size[1],
            &[TextureUsage::RenderAttachment, TextureUsage::TextureCopySrc]);
        let mut rows = vec![Instance::rect([0.0, 0.0, 127.0, 95.0], INK).clip([0, 0, 127, 95], 0.0)];
        for i in 0..512 {
            let x = (i % 32 * 4) as f32;
            let y = (i / 32 * 5) as f32;
            rows.push(Instance::rect([x, y, (x + 5.0).min(127.0), y + 1.0 / scale], [RED, GREEN, BLUE][i % 3]));
        }
        let mut reference = rows.clone();
        let last = reference.last_mut().unwrap();
        // A border side on a zero-width border preserves paint and selects the analytic path.
        last.flags |= flags::rect::TOP;
        let mut draw = |rows: &[Instance], warmed: bool| {
            painter.begin_frame();
            let draws = painter.draw_calls();
            pass(&queue, &target, &mut |encoder| {
                mem_sys::local_reset();
                ok(painter.draw_retained(encoder, size, scale, 0, rows, &[(0, rows.len() as u32)], &[]));
                if warmed { assert_eq!(mem_sys::local_alloc_count(), 0); }
            });
            assert_eq!(painter.draw_calls() - draws, 1);
            ok(be::read_texture(&target, i64::from(size[0]) * 4))
        };
        for _ in 0..3 {
            draw(&rows, false);
            draw(&reference, false);
        }
        let fast = draw(&rows, true);
        let analytic = draw(&reference, true);
        let first = fast.iter().zip(&analytic).position(|(a, b)| a != b);
        assert_eq!(first, None, "solid batch coverage at {scale}x");
        assert_eq!(&fast[..4], &RED);
        ok(be::destroy_texture(&target));
    }
    drop(painter);
    finish(device, queue);
}

fn runs_select_in_paint_order_with_transforms_merging_and_layer_fallback() {
    let near = [10.0, 10.0, 12.0, 12.0];
    let far = [90.0, 90.0, 95.0, 95.0];
    let mut base = [far; 128];
    for index in [1, 17, 34, 100] {
        base[index] = near;
    }
    let base_runs = [CullRun { from: 0, to: 128, view: 0, bounds: [10.0, 10.0, 95.0, 95.0] }];
    let popup = [far; 24];
    let popup_runs = [CullRun { from: 4, to: 24, view: 1, bounds: far }];
    let mut layers = [Layer::default(), Layer::default()];
    layers[0].runs.extend(base_runs);
    layers[0].bounds.extend(base);
    layers[1].runs.extend(popup_runs);
    layers[1].bounds.extend(popup);
    let scissor = [10, 10, 2, 2];
    let views = [
        View::IDENTITY,
        View { offset: [-78.0, -78.0], scale: 0.5, transform: [0.0, -1.0, 1.0, 0.0], pivot: [12.0, 12.0], ..View::IDENTITY },
    ];
    let mut out = Vec::new();
    pxui_render::cull::ranges(&[scissor], &layers, &views, 1.0, &mut out);
    assert_eq!(out, [(1, 18, 1), (34, 35, 1), (100, 101, 1), (128, 152, u8::MAX)]);
    let clipped = [View::IDENTITY, View { clip: [80.0, 80.0, 100.0, 100.0], ..views[1] }];
    pxui_render::cull::ranges(&[scissor], &layers, &clipped, 1.0, &mut out);
    assert_eq!(out, [(1, 18, 1), (34, 35, 1), (100, 101, 1)]);
    pxui_render::cull::ranges(&[scissor, scissor], &layers, &clipped, 1.0, &mut out);
    assert_eq!(out, [(1, 2, 3), (17, 18, 3), (34, 35, 3), (100, 101, 3)]);

    let mut split = Layer::default();
    split.bounds.extend([[0.0, 0.0, 10.0, 10.0], [0.0, 0.0, 40.0, 10.0], [30.0, 0.0, 40.0, 10.0]]);
    split.runs.push(CullRun { from: 0, to: 3, view: 0, bounds: [0.0, 0.0, 40.0, 10.0] });
    pxui_render::cull::ranges(&[[0, 0, 12, 12], [28, 0, 14, 12]], &[split], &views, 1.0, &mut out);
    assert_eq!(out, [(0, 1, 1), (1, 2, 3), (2, 3, 2)]);

    let rects = [[2, 4, 7, 11], [4, 2, 12, 4], [3, 3, 8, 8], [6, 9, 8, 7],
        [1, 5, 7, 8], [3, 8, 10, 4], [0, 0, 16, 16], [2, 3, 5, 6]];
    let clips = pxui_render::DamageClip::new(&rects);
    for y in 0..17 {
        for x in 0..17 {
            let covers = |&&[l, t, w, h]: &&[u32; 4]| (l..l + w).contains(&x) && (t..t + h).contains(&y);
            let owner = rects.iter().position(|r| covers(&r));
            for i in 0..rects.len() {
                assert_eq!(clips.rect(i).iter().filter(covers).count(), usize::from(owner == Some(i)));
            }
        }
    }
}

fn gpu_instance_bounds_contain_coverage() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let mut painter = painter(&device);
    let (_, checker) = atlas_bytes();
    // Put coverage at the shelf edges to exercise all four neighbouring taps.
    upload_atlases(&mut painter, &[255; 64], &checker);
    let rect = [32.2, 28.3, 40.2, 36.3];
    let uv = [16.0 / 64.0, 16.0 / 64.0, 24.0 / 64.0, 24.0 / 64.0];
    let cases = [
        Instance::rect(rect, RED).radii([2.3; 4]).border(1.7, BLUE),
        Instance::mask(rect, uv, INK),
        Instance::mask(rect, uv, [255; 4]).light(Instance::light_extra(24.0, 1.0)),
        Instance::image(rect, [0.0, 0.0, 4.0 / 256.0, 4.0 / 32.0], [255; 4]),
        Instance::shadow(rect, [3.0; 4], [255; 4], [2.3, -1.5], 4.0, 1.4, false),
        Instance::shadow(rect, [3.0; 4], [255; 4], [2.3, -1.5], 1.5, 1.4, true),
        Instance::line([32.2, 48.1], [57.8, 61.3], 2.3, INK).round_caps(),
        Instance::arc([32.2, 48.1], 8.1, 0.1, 4.3, 2.3, RED).round_caps(),
        Instance::curve([31.5, 55.3], [46.4, 25.6], [52.4, 56.2], 2.3, GREEN),
        Instance::grid(rect, [32.0, 28.0], 2.0, 1.0, BLUE),
        borders(rect, [2.0; 4], [1.5, 2.1, 3.0, 1.7], [RED, BLUE, GREEN, INK]).0[0],
        Instance::triangle([32.2, 28.4], [40.7, 28.4], [37.4, 40.8], GREEN),
    ];
    for scale in [1, 2] {
        let size = [96 * scale, 80 * scale];
        let target = texture(&device, size[0], size[1], &[TextureUsage::RenderAttachment, TextureUsage::TextureCopySrc]);
        for instance in cases {
            painter.begin_frame();
            let commands = ok(be::begin_commands(&queue));
            let encoder = ok(be::render_encoder(&commands, &RenderTarget {
                colors: vec![ColorAttachment { texture: target.clone(), resolve: None, load: Load::Clear, store: Store::Store, clear: (0.0, 0.0, 0.0, 0.0) }],
                depth: None,
            }));
            ok(painter.draw(&encoder, size, scale as f32, &[instance], &[]));
            ok(be::end_render(&encoder));
            ok(be::complete_through(&queue, ok(be::commit(&commands)).epoch));
            let pixels = ok(be::read_texture(&target, i64::from(size[0]) * 4));
            let bounds = cull_bounds(&instance).map(|n| n * scale as f32);
            let mut seen = false;
            for (at, rgba) in pixels.chunks_exact(4).enumerate() {
                if rgba == [0; 4] { continue; }
                seen = true;
                let x = (at % size[0] as usize) as f32 + 0.5;
                let y = (at / size[0] as usize) as f32 + 0.5;
                assert!(x >= bounds[0] - 1.0 && x <= bounds[2] + 1.0 && y >= bounds[1] - 1.0 && y <= bounds[3] + 1.0,
                    "kind {} at {scale}x: pixel ({x}, {y}) exceeds {bounds:?}", instance.kind);
            }
            assert!(seen, "kind {} drew no coverage at {scale}x", instance.kind);
        }
        ok(be::destroy_texture(&target));
    }
    drop(painter);
    finish(device, queue);
}

fn gpu_cull_preserves_texture_breaks() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let mut painter = painter(&device);
    let (_, checker) = atlas_bytes();
    upload_atlases(&mut painter, &[255; 64], &checker);
    let texture = texture(&device, 1, 1, &[TextureUsage::TextureBinding, TextureUsage::TextureCopyDst]);
    ok(be::write_texture(&texture, None, Origin { x: 0, y: 0, z: 0 }, Extent { width: 1, height: 1, depth: 1 }, 4, &BLUE));
    let mut instances = [Instance::rect([100.0, 60.0, 110.0, 70.0], GREEN); 128];
    instances[1] = Instance::rect([10.0, 10.0, 20.0, 20.0], RED);
    instances[4] = Instance::image([12.0, 12.0, 19.0, 19.0], [0.0, 0.0, 1.0, 1.0], [200; 4]);
    instances[80] = Instance::rect([15.0, 15.0, 18.0, 18.0], GREEN);
    let bounds = instances.map(|i| cull_bounds(&i));
    let runs = [CullRun { from: 0, to: 128, view: 0, bounds: [10.0, 10.0, 110.0, 70.0] }];
    let mut layer = Layer::default();
    layer.runs.extend(runs);
    layer.bounds.extend(bounds);
    let input = (&[[10 * SCALE; 4]][..], std::slice::from_ref(&layer));
    let breaks = [Break { at_instance: 3, texture: Some(texture.clone()) }, Break { at_instance: 5, texture: None }];
    let target = target(&device);
    let size = [W * SCALE, H * SCALE];
    let draw = |painter: &mut Painter, clip| {
        painter.begin_frame();
        let before = painter.draw_calls();
        pass(&queue, &target, &mut |encoder| {
            ok(be::set_scissor(encoder, ogpu_core::render_pass::Rect { x: i64::from(10 * SCALE), y: i64::from(10 * SCALE), width: i64::from(10 * SCALE), height: i64::from(10 * SCALE) }));
            ok(painter.draw_retained_split(encoder, size, SCALE as f32, &[(0, &instances, &[])], 0, &breaks, &[], &[], clip, None, &mut |_, _| Ok(None)));
        });
        assert_eq!(painter.draw_calls() - before, 3);
        ok(be::read_texture(&target, i64::from(size[0]) * 4))
    };
    let without_exclusions = draw(&mut painter, None);
    assert_eq!(without_exclusions, draw(&mut painter, Some(input)));

    // The excluded run is selected by culling and followed by ordinary canvas content.
    let excluded_breaks = [
        Break { at_instance: 1, texture: None },
        Break { at_instance: 2, texture: None },
        breaks[0].clone(), breaks[1].clone(),
    ];
    let scissors = [[10 * SCALE; 4], [30 * SCALE, 30 * SCALE, SCALE, SCALE]];
    let damage = pxui_render::DamageClip::new(&scissors);
    painter.begin_frame();
    let before = painter.draw_calls();
    pass(&queue, &target, &mut |encoder| {
        ok(painter.draw_retained_split(encoder, size, SCALE as f32, &[(0, &instances, &[])], 0,
            &excluded_breaks, &[], &[1], Some((&scissors, std::slice::from_ref(&layer))), Some(&damage),
            &mut |_, _| Ok(None)));
    });
    assert_eq!(painter.draw_calls() - before, 2, "only the selected canvas instances draw");
    let pixels = ok(be::read_texture(&target, i64::from(size[0]) * 4));
    let red = ((11 * SCALE * size[0] + 11 * SCALE) * 4) as usize;
    assert_ne!(without_exclusions[red..red + 4], BG);
    assert_eq!(pixels[red..red + 4], BG);
    let green = ((16 * SCALE * size[0] + 16 * SCALE) * 4) as usize;
    assert_eq!(pixels[green..green + 4], without_exclusions[green..green + 4]);
    ok(be::destroy_texture(&target));
    ok(be::destroy_texture(&texture));
    drop(painter);
    finish(device, queue);
}

/// Two windows with shadows over a wallpaper, each a picture with see-through corners and once more, clipped, where it is opaque;
/// one fades, one is scaled, and a half-transparent menu lies over both.
fn gpu_a_change_cut_along_its_covers_paints_the_same_picture() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let mut painter = painter(&device);
    let (glyph, checker) = atlas_bytes();
    upload_atlases(&mut painter, &glyph, &checker);
    let picture = |seed: u32, corner: u8| {
        let picture = texture(&device, 16, 16, &[TextureUsage::TextureBinding, TextureUsage::TextureCopyDst]);
        let texels: Vec<u8> = (0..256u32).flat_map(|at| {
            let (x, y) = (at % 16, at / 16);
            let alpha = if y == 0 && (x == 0 || x == 15) { corner } else { 255 };
            [(at * seed % 251) as u8, (at * 7 % 239) as u8, (at * 13 % 229) as u8].map(|c| (u32::from(c) * u32::from(alpha) / 255) as u8).into_iter().chain([alpha])
        }).collect();
        ok(be::write_texture(&picture, None, Origin { x: 0, y: 0, z: 0 }, Extent { width: 16, height: 16, depth: 1 }, 64, &texels));
        picture
    };
    let (paper, lower, upper) = (picture(3, 255), picture(5, 0), picture(11, 90));
    let whole = [0.0, 0.0, 1.0, 1.0];
    let image = |rect, view, opaque: Option<[i16; 4]>| {
        let mut i = Instance::image(rect, whole, [255; 4]);
        i.view = view;
        if let Some(clip) = opaque { i.flags |= pxui_core::draw::flags::image::OPAQUE; i.clip = clip; }
        i
    };
    let window = |rect: [f32; 4], view, inner| {
        let mut shadow = Instance::shadow(rect, [3.0; 4], [0, 0, 0, 90], [0.0, 2.0], 4.0, 1.0, false);
        let mut ground = Instance::rect(rect, INK).radii([3.0; 4]);
        (shadow.view, ground.view) = (view, view);
        [shadow, ground, image(rect, view, None), image(rect, view, Some(inner))]
    };
    let mut instances = vec![image([0.0, 0.0, W as f32, H as f32], 0, Some([0, 0, W as i16, H as i16]))];
    instances.extend(window([8.0, 8.0, 88.0, 72.0], 1, [8, 12, 88, 72]));
    instances.extend(window([48.0, 32.0, 120.0, 88.0], 2, [48, 36, 120, 88]));
    instances.push(Instance::rect([30.0, 20.0, 70.0, 50.0], [200, 40, 40, 128]));
    let mut layer = Layer::default();
    layer.bounds = instances.iter().map(cull_bounds).collect();
    layer.runs = instances.iter().enumerate().map(|(at, i)| CullRun { from: at as u32, to: at as u32 + 1, view: i.view, bounds: layer.bounds[at] }).collect();
    let breaks = [(0, Some(&paper)), (1, None), (3, Some(&lower)), (5, None), (7, Some(&upper)), (9, None)]
        .map(|(at_instance, texture)| Break { at_instance, texture: texture.cloned() });
    let still = [View::IDENTITY; 2];
    let faded = [View { opacity: 0.6, ..View::IDENTITY }, View::IDENTITY];
    let scaled = [View::IDENTITY, View { scale: 0.9, pivot: [84.0, 60.0], ..View::IDENTITY }];
    let moved = [View { offset: [2.5, 1.25], ..View::IDENTITY }, View::IDENTITY];
    for scale in [1.0, 1.65, 2.0] {
        let size = [(W as f32 * scale) as u32, (H as f32 * scale) as u32];
        let target = texture(&device, size[0], size[1], &[TextureUsage::RenderAttachment, TextureUsage::TextureCopySrc]);
        for (views, name) in [(still, "still"), (faded, "faded"), (scaled, "scaled"), (moved, "moved")] {
            for (at, view) in views.into_iter().enumerate() { ok(painter.set_view(at as u16 + 1, view)); }
            let mut draw = |areas: &[[u32; 4]]| {
                let clip = (areas.len() > 1).then(|| pxui_render::DamageClip::new(areas));
                let cull = (!areas.is_empty()).then(|| (areas, std::slice::from_ref(&layer)));
                painter.begin_frame();
                pass(&queue, &target, &mut |encoder| {
                    if let &[[x, y, width, height]] = areas {
                        ok(be::set_scissor(encoder, ogpu_core::render_pass::Rect { x: x.into(), y: y.into(), width: width.into(), height: height.into() }));
                    }
                    ok(painter.draw_retained_split(encoder, size, scale, &[(0, &instances, &[])], 0, &breaks, &[], &[], cull, clip.as_ref(), &mut |_, _| Ok(None)));
                });
                ok(be::read_texture(&target, i64::from(size[0]) * 4))
            };
            let full = draw(&[]);
            let px = |[x, y, w, h]: [f32; 4]| [x * scale, y * scale, w * scale, h * scale].map(|v| v as u32);
            for areas in [&[[7.0, 7.0, 82.0, 66.0]][..], &[[47.0, 31.0, 74.0, 58.0]], &[[7.0, 7.0, 82.0, 66.0], [47.0, 31.0, 74.0, 58.0]], &[[20.0, 20.0, 12.0, 9.0]], &[[1.0, 1.0, 126.0, 94.0]]] {
                let areas: Vec<_> = areas.iter().map(|&a| px(a)).collect();
                let part = draw(&areas);
                for (at, (new, old)) in part.chunks_exact(4).zip(full.chunks_exact(4)).enumerate() {
                    let (x, y) = (at as u32 % size[0], at as u32 / size[0]);
                    let inside = areas.iter().any(|&[l, t, w, h]| (l..l + w).contains(&x) && (t..t + h).contains(&y));
                    assert_eq!(new, if inside { old } else { &BG }, "({x}, {y}) of {areas:?}, {name} at {scale}x");
                }
            }
        }
        ok(be::destroy_texture(&target));
    }
    for picture in [&paper, &lower, &upper] { ok(be::destroy_texture(picture)); }
    drop(painter);
    finish(device, queue);
}

fn gpu_warm_frame_allocates_nothing() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let mut painter = painter(&device);
    set_scene_views(&mut painter);
    let (glyph, checker) = atlas_bytes();
    let target = target(&device);
    let instances = scene();
    let bounds: Vec<_> = instances.iter().map(cull_bounds).collect();
    let runs: Vec<_> = instances.iter().enumerate().map(|(at, instance)| CullRun {
        from: at as u32, to: at as u32 + 1, view: instance.view, bounds: bounds[at],
    }).collect();
    let mut layer = Layer::default();
    layer.runs = runs;
    layer.bounds = bounds;
    let scissors = [[0, 0, 32, 32], [56, 32, 16, 16]];
    let input = (&scissors[..], std::slice::from_ref(&layer));
    let mut allocations = u64::MAX;
    for frame in 0..4 {
        painter.begin_frame();
        let commands = ok(be::begin_commands(&queue));
        let encoder = ok(be::render_encoder(&commands, &RenderTarget {
            colors: vec![ColorAttachment { texture: target.clone(), resolve: None, load: Load::Clear, store: Store::Store, clear: (0.0, 0.0, 0.0, 1.0) }],
            depth: None,
        }));
        ok(be::set_scissor(&encoder, ogpu_core::render_pass::Rect { x: 0, y: 0, width: 32, height: 32 }));
        mem_sys::local_reset();
        upload_atlases(&mut painter, &glyph, &checker);
        ok(painter.draw(&encoder, [W * SCALE, H * SCALE], SCALE as f32, &instances, &[]));
        let damage = pxui_render::DamageClip::new(&scissors);
        ok(painter.draw_retained_split(&encoder, [W * SCALE, H * SCALE], SCALE as f32,
            &[(0, &instances, &[])], 0, &[], &[], &[], Some(input), Some(&damage), &mut |_, _| Ok(None)));
        if frame == 3 { allocations = mem_sys::local_alloc_count(); }
        ok(be::end_render(&encoder));
        ok(be::complete_through(&queue, ok(be::commit(&commands)).epoch));
    }
    assert_eq!(allocations, 0, "a warm upload + draw allocates nothing");
    ok(be::destroy_texture(&target));
    drop(painter);
    finish(device, queue);
}

fn gpu_prepared_target_validation() {
    let Some(device)=open() else { return };
    let queue=ok(be::create_queue(&device));
    let texture=target(&device);
    let target_of=|texture: &Texture| RenderTarget { colors:vec![ColorAttachment { texture:texture.clone(), resolve:None, load:Load::Clear, store:Store::Store, clear:(0.0,0.0,0.0,1.0) }], depth:None };
    assert!(be::prepare_render_target(&device,RenderTarget::default()).is_err());
    let mut prepared=ok(be::prepare_render_target(&device,target_of(&texture)));
    let commands=ok(be::begin_commands(&queue));
    let encoder=ok(be::render_prepared(&commands,&mut prepared));
    assert_eq!(be::render_prepared(&commands,&mut prepared).err().unwrap().kind,error::ErrorKind::InvalidState);
    let other_commands=ok(be::begin_commands(&queue));
    assert_eq!(be::render_prepared(&other_commands,&mut prepared).err().unwrap().kind,error::ErrorKind::InvalidState);
    ok(be::abandon(&other_commands));
    ok(be::end_render(&encoder));
    ok(be::abandon(&commands));
    let Some(other)=open() else { return };
    let other_queue=ok(be::create_queue(&other));
    let other_commands=ok(be::begin_commands(&other_queue));
    assert_eq!(be::render_prepared(&other_commands,&mut prepared).err().unwrap().kind,error::ErrorKind::CrossDevice);
    ok(be::abandon(&other_commands));
    finish(other,other_queue);
    let stale=target(&device);
    let mut stale_target=ok(be::prepare_render_target(&device,target_of(&stale)));
    ok(be::destroy_texture(&stale));
    let commands=ok(be::begin_commands(&queue));
    assert_eq!(be::render_prepared(&commands,&mut stale_target).err().unwrap().kind,error::ErrorKind::StaleHandle);
    ok(be::abandon(&commands));
    drop((prepared,stale_target));
    ok(be::destroy_texture(&texture));
    assert_eq!(be::draw(&encoder,ogpu_core::render_pass::Primitive::TriangleList,0,3,None).err().unwrap().kind,error::ErrorKind::InvalidState);
    drop(encoder);
    finish(device,queue);
}

fn gpu_view_scale_and_rotation() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let mut painter = painter(&device);
    // View 1: halved about its centre (40, 30). View 2: turned a quarter about the centre (100, 54).
    ok(painter.set_view(1, View { scale: 0.5, pivot: [40.0, 30.0], ..View::IDENTITY }));
    ok(painter.set_view(2, View::rotation(std::f32::consts::FRAC_PI_2, [100.0, 54.0])));
    let target = target(&device);
    // The scaled rect's left edge lands at 30.125, a quarter pixel inside the pixel centre at 30.25:
    // coverage 0.75 only if the anti-aliasing width follows the scale.
    let instances = [Instance::rect([20.25, 20.0, 59.75, 40.0], BLUE).view(1), Instance::rect([80.0, 50.0, 120.0, 58.0], RED).view(2)];
    painter.begin_frame();
    pass(&queue, &target, &mut |encoder| ok(painter.draw(encoder, [W * SCALE, H * SCALE], SCALE as f32, &instances, &[])));
    let pixels = ok(be::read_texture(&target, (W * SCALE * 4) as i64));
    ok(be::destroy_texture(&target));
    drop(painter);
    finish(device, queue);
    assert_eq!(at(&pixels, 40.0, 30.0), BLUE, "scaled rect centre");
    assert_eq!(at(&pixels, 32.0, 30.0), BLUE, "inside the halved rect");
    assert_eq!(at(&pixels, 28.0, 30.0), BG, "left of the halved rect (inside the unscaled one)");
    assert_eq!(at(&pixels, 40.0, 23.0), BG, "above the halved rect");
    let edge = at(&pixels, 30.3, 30.0);
    assert!(near(edge, [81, 111, 216, 255], 6), "scaled edge coverage 0.75, not 1: {edge:?}");
    assert_eq!(at(&pixels, 100.0, 40.0), RED, "rotated rect is now tall");
    assert_eq!(at(&pixels, 100.0, 70.0), RED, "rotated rect's far end");
    assert_eq!(at(&pixels, 85.0, 54.0), BG, "the old horizontal arm is gone");
    assert_eq!(at(&pixels, 107.0, 54.0), BG, "right of the rotated rect (width 8, half-width 4)");
}

fn gpu_per_side_borders() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let mut painter = painter(&device);
    let target = target(&device);
    let white = [255, 255, 255, 255];
    let (sides, n) = pxui_core::draw::borders([60.0, 8.0, 92.0, 32.0], [0.0; 4], [0.0, 4.0, 0.0, 2.0], [[0; 4], RED, [0; 4], BLUE]);
    assert_eq!(n, 1, "one instance for every side");
    // four widths and four colours: the corners split on the mitre, no seam
    let (green, gold) = ([0, 160, 0, 255], [230, 180, 0, 255]);
    let (four, m) = pxui_core::draw::borders([8.0, 48.0, 48.0, 80.0], [0.0; 4], [1.0, 2.0, 3.0, 4.0], [RED, green, BLUE, gold]);
    let mut instances = vec![
        Instance::rect([8.0, 8.0, 40.0, 32.0], white).border(4.0, INK).sides(flags::rect::BOTTOM),
        Instance::rect([60.0, 8.0, 92.0, 32.0], white),
        Instance::rect([8.0, 48.0, 48.0, 80.0], white),
    ];
    instances.extend_from_slice(&sides[..n]);
    instances.extend_from_slice(&four[..m]);
    painter.begin_frame();
    pass(&queue, &target, &mut |encoder| ok(painter.draw(encoder, [W * SCALE, H * SCALE], SCALE as f32, &instances, &[])));
    let pixels = ok(be::read_texture(&target, (W * SCALE * 4) as i64));
    ok(be::destroy_texture(&target));
    drop(painter);
    finish(device, queue);
    assert_eq!(at(&pixels, 24.0, 30.0), INK, "bottom border band");
    assert_eq!(at(&pixels, 24.0, 26.0), white, "above the band is fill");
    assert_eq!(at(&pixels, 24.0, 9.0), white, "no top border");
    assert_eq!(at(&pixels, 9.0, 20.0), white, "no left border");
    assert_eq!(at(&pixels, 39.0, 20.0), white, "no right border");
    assert_eq!(at(&pixels, 61.0, 20.0), BLUE, "left side 2 wide, own colour");
    assert_eq!(at(&pixels, 63.0, 20.0), white, "left side is only 2 wide");
    assert_eq!(at(&pixels, 90.0, 20.0), RED, "right side 4 wide, own colour");
    assert_eq!(at(&pixels, 76.0, 9.0), white, "no top border from the helper either");
    for (x, y, colour, what) in [(28.0, 48.25, RED, "top"), (47.0, 64.0, green, "right"), (28.0, 79.0, BLUE, "bottom"), (9.0, 64.0, gold, "left"),
        (8.25, 48.25, gold, "top-left corner: the wider left side's"), (11.75, 48.25, RED, "top-left past the mitre: top"), (47.75, 79.75, BLUE, "bottom-right corner: the wider bottom's")] {
        assert_eq!(at(&pixels, x, y), colour, "four borders: {what}");
    }
    // no seam: every pixel centre well inside the band shows a border colour
    for y in 0..32 {
        for x in 0..40 {
            let (px, py) = (8.25 + x as f32, 48.25 + y as f32);
            let band = py < 49.0 || px > 46.0 || py > 77.0 || px < 12.0;
            if band {
                let c = at(&pixels, px, py);
                assert!([RED, green, BLUE, gold].contains(&c), "a seam at ({px}, {py}): {c:?}");
            }
        }
    }
}

fn gpu_ramp_gradient() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let mut painter = ok(Painter::new(&device, ColorFormat::Rgba8Unorm, DepthFormat::NoDepth, 1, (64, 64), (256, 4)));
    let target = target(&device);
    let external = texture(&device, 4, 4, &[TextureUsage::TextureBinding, TextureUsage::TextureCopyDst]);
    ok(be::write_texture(&external, None, Origin { x: 0, y: 0, z: 0 }, Extent { width: 4, height: 4, depth: 1 }, 16, &[255; 64]));
    let mut row = [0u8; 1024];
    ramp(&[(0.0, RED), (0.5, GREEN), (1.0, BLUE)], &mut row);
    assert_eq!((&row[..4], &row[1020..]), (&RED[..], &BLUE[..]), "ends are the end stops");
    ok(painter.upload(AtlasKind::Color, 0, 2, 256, 1, &row, 1024));
    let bar = |y: f32| Instance::rect([0.0, y, 100.0, y + 20.0], [0; 4]).linear([0.0, 0.5], [1.0, 0.5], [0; 4]).ramp(2);
    let instances = [bar(0.0), bar(40.0)];
    painter.begin_frame();
    // Row 40 is drawn after a break onto an external texture: ramps still read the atlas.
    let breaks = [Break { at_instance: 1, texture: Some(external.clone()) }];
    pass(&queue, &target, &mut |encoder| ok(painter.draw(encoder, [W * SCALE, H * SCALE], SCALE as f32, &instances, &breaks)));
    let pixels = ok(be::read_texture(&target, (W * SCALE * 4) as i64));
    for texture in [&target, &external] { ok(be::destroy_texture(texture)); }
    drop(painter);
    finish(device, queue);
    for y in [10.0, 50.0] {
        assert!(near(at(&pixels, 50.0, y), GREEN, 2), "middle pixel is the middle stop: {:?}", at(&pixels, 50.0, y));
        assert!(near(at(&pixels, 0.5, y), RED, 8) && near(at(&pixels, 99.5, y), BLUE, 8), "ends");
    }
    assert_eq!(at(&pixels, 110.0, 10.0), BG, "outside the rect");
}

/// View 2,000's entry (offset, opacity, clip) applies exactly as view 1's would: the table is not
/// capped at 256 entries.
fn gpu_view_table_past_255() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let mut painter = painter(&device);
    let target = target(&device);
    let size = [W * SCALE, H * SCALE];
    let entry = View { offset: [9.0, 4.0], opacity: 0.5, clip: [0.0, 0.0, 30.0, 40.0], ..View::IDENTITY };
    let shoot = |painter: &mut Painter, view: u16| {
        let rect = [Instance::rect([4.0, 4.0, 60.0, 50.0], RED).view(view)];
        painter.begin_frame();
        pass(&queue, &target, &mut |encoder| ok(painter.draw_retained(encoder, size, SCALE as f32, view as u32 % 3, &rect, &[], &[])));
        ok(be::read_texture(&target, (W * SCALE * 4) as i64))
    };
    ok(painter.set_view(1, entry));
    ok(painter.set_view(2000, entry));
    let (low, high) = (shoot(&mut painter, 1), shoot(&mut painter, 2000));
    assert!(low == high, "view 2000 drew differently from view 1");
    assert!(low != shoot(&mut painter, 0), "the entry changed nothing");
}

/// One `kind::GRID` instance draws the pixels of one rect instance per dot (fractional origin and
/// spacing, a clip cutting dots, view 1's offset), to one level on a few edge texels.
fn gpu_grid_instance_equals_dots() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let mut painter = painter(&device);
    ok(painter.set_view(1, View { offset: [0.5, 0.25], ..View::IDENTITY }));
    let target = target(&device);
    let size = [W * SCALE, H * SCALE];
    for (view, origin, spacing, dot) in [(0u16, [3.37f32, 5.11], 7.3f32, 2.0f32), (0, [0.0, 0.0], 24.0, 3.0), (1, [1.5, 2.25], 9.0, 1.5)] {
        let (region, clip) = ([10.0f32, 8.0, 150.0, 110.0], [12i16, 9, 140, 100]);
        let first = |lo: f32, o: f32| ((lo - o - dot) / spacing).floor() as i64 + 1;
        let last = |hi: f32, o: f32| ((hi - o) / spacing).ceil() as i64 - 1;
        let mut dots = Vec::new();
        for j in first(region[1], origin[1])..=last(region[3], origin[1]) {
            let dy = origin[1] + j as f32 * spacing;
            for i in first(region[0], origin[0])..=last(region[2], origin[0]) {
                let dx = origin[0] + i as f32 * spacing;
                dots.push(Instance { clip, ..Instance::rect([dx, dy, dx + dot, dy + dot], RED).view(view) });
            }
        }
        let grid = [Instance { clip, ..Instance::grid(region, origin, spacing, dot, RED).view(view) }];
        let shoot = |painter: &mut Painter, instances: &[Instance]| {
            painter.begin_frame();
            pass(&queue, &target, &mut |encoder| ok(painter.draw(encoder, size, SCALE as f32, instances, &[])));
            ok(be::read_texture(&target, (W * SCALE * 4) as i64))
        };
        let (a, b) = (shoot(&mut painter, &dots), shoot(&mut painter, &grid));
        // the quads differ (one per dot or one for all), so a pixel centre's interpolated position differs
        // in its last bits (about 1e-3 px): an anti-aliased edge texel near a rounding boundary lands one
        // level apart; inner and outer texels are equal
        let worst = a.iter().zip(&b).map(|(x, y)| (*x as i32 - *y as i32).abs()).max().unwrap_or(0);
        let apart = a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x != y).count();
        println!("grid spacing {spacing}: {} dots, {apart} pixels a level apart (largest difference {worst})", dots.len());
        assert!(dots.len() > 20 && worst <= 1, "spacing {spacing}: largest channel difference {worst}, {apart} pixels differ");
    }
}

fn gpu_retained_layer_writes_only_dirty_ranges() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let mut painter = painter(&device);
    set_scene_views(&mut painter);
    let (glyph, checker) = atlas_bytes();
    upload_atlases(&mut painter, &glyph, &checker);
    let target = target(&device);
    let external = texture(&device, 4, 4, &[TextureUsage::TextureBinding, TextureUsage::TextureCopyDst]);
    ok(be::write_texture(&external, None, Origin { x: 0, y: 0, z: 0 }, Extent { width: 4, height: 4, depth: 1 }, 16, &[255; 64]));
    // Exercise all four header offsets; only the segment at 14 samples the external image.
    let breaks = [1, 2, 3, 4, 8, 14, 17].map(|at_instance| Break {
        at_instance, texture: (at_instance == 14).then(|| external.clone()),
    });
    let size = [W * SCALE, H * SCALE];
    let mut instances = scene();
    let count = instances.len() as u64;
    let plain = |painter: &mut Painter, instances: &[Instance]| {
        pass(&queue, &target, &mut |encoder| ok(painter.draw(encoder, size, SCALE as f32, instances, &breaks)));
        ok(be::read_texture(&target, (W * SCALE * 4) as i64))
    };
    // (change, expected bytes written): frame 0 fills all three copies, the edit is replayed into the
    // next two frames' copies, then the layer is quiet again. Two far-apart edits copy only themselves
    // (each copy keeps a list of ranges), not the span between them.
    let frames: [(&[usize], u64); 11] = [(&[], 3 * count * 64), (&[], 0), (&[3], 64), (&[], 64), (&[], 64), (&[], 0), (&[7], 64), (&[], 64), (&[], 64), (&[1, 17], 128), (&[], 128)];
    for (frame, (change, expected)) in frames.into_iter().enumerate() {
        for &i in change { instances[i] = Instance::rect([4.0 + frame as f32, 76.0, 12.0 + frame as f32, 90.0], [frame as u8 * 20, 90, 10, 255]).view(1); }
        let dirty: Vec<(u32, u32)> = change.iter().map(|&i| (i as u32, i as u32 + 1)).collect();
        painter.begin_frame();
        let mut allocations = 0;
        let mut splits = 0;
        pass(&queue, &target, &mut |encoder| {
            mem_sys::local_reset();
            ok(painter.draw_retained_split(encoder, size, SCALE as f32, &[(0, &instances[..], &dirty[..])], 0, &breaks, &[2, 14], &[], None, None, &mut |_, _| {
                splits += 1;
                ok(be::invalidate_state(encoder));
                Ok(None)
            }));
            allocations = mem_sys::local_alloc_count();
        });
        assert_eq!(splits, 2, "a callback keeping the pass still requires state restoration");
        assert_eq!(painter.retained_bytes(), expected, "frame {frame}: bytes written");
        if frame >= 2 { assert_eq!(allocations, 0, "frame {frame}: warm retained draw allocates nothing"); }
        let retained = ok(be::read_texture(&target, (W * SCALE * 4) as i64));
        painter.begin_frame();
        assert!(retained == plain(&mut painter, &instances), "frame {frame}: pixels equal plain draw");
    }
    // Growth past capacity and a shrink (a shrink after an in-place change leaves the copies not yet
    // written a pending range past the new length; it is clamped, not read past the instances): pixels still equal plain draw.
    let rows = |n: usize| (0..n).map(|i| Instance::rect([(i % 60) as f32, (i / 60) as f32 * 2.0, (i % 60) as f32 + 1.5, (i / 60) as f32 * 2.0 + 1.0], [(i * 7) as u8, 100, 200, 255])).collect::<Vec<_>>();
    for (frame, n) in [300, 700, 650, 90, 90, 90, 90].into_iter().enumerate() {
        let list = rows(n);
        painter.begin_frame();
        pass(&queue, &target, &mut |encoder| ok(painter.draw_retained(encoder, size, SCALE as f32, 1, &list, &[], &[])));
        let retained = ok(be::read_texture(&target, (W * SCALE * 4) as i64));
        painter.begin_frame();
        assert!(retained == plain(&mut painter, &list), "layer resize {frame}: pixels equal plain draw");
    }
    pass(&queue, &target, &mut |encoder| assert!(painter.draw_retained(encoder, size, SCALE as f32, 0, &instances, &[(0, 99)], &[]).is_err(), "dirty range past the end is refused"));
    for texture in [&target, &external] { ok(be::destroy_texture(texture)); }
    drop(painter);
    finish(device, queue);
}

/// Red channel along the middle row of a `w`-texel-wide RGBA texture readback.
fn gpu_retained_layer_growth_by_a_few_instances_allocates_nothing() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let mut painter = painter(&device);
    set_scene_views(&mut painter);
    let target = target(&device);
    let size = [W * SCALE, H * SCALE];
    let rows = |n: usize| (0..n).map(|i| Instance::rect([(i % 60) as f32, (i / 60) as f32 * 2.0, (i % 60) as f32 + 1.5, (i / 60) as f32 * 2.0 + 1.0], [(i * 7) as u8, 100, 200, 255])).collect::<Vec<_>>();
    // A warm 1000-instance layer, then a hover adds 100 instances (and removes them again).
    for (frame, n) in [1000, 1000, 1100, 1000, 1100].into_iter().enumerate() {
        let list = rows(n);
        painter.begin_frame();
        let mut allocations = 0;
        pass(&queue, &target, &mut |encoder| {
            mem_sys::local_reset();
            ok(painter.draw_retained(encoder, size, SCALE as f32, 0, &list, &[], &[]));
            allocations = mem_sys::local_alloc_count();
        });
        if frame > 0 { assert_eq!(allocations, 0, "frame {frame}: {n} instances grow within headroom"); }
        let retained = ok(be::read_texture(&target, (W * SCALE * 4) as i64));
        painter.begin_frame();
        pass(&queue, &target, &mut |encoder| ok(painter.draw(encoder, size, SCALE as f32, &list, &[])));
        assert!(retained == ok(be::read_texture(&target, (W * SCALE * 4) as i64)), "frame {frame}: pixels equal plain draw");
    }
    ok(be::destroy_texture(&target));
    drop(painter);
    finish(device, queue);
}

fn middle_row(pixels: &[u8], w: usize) -> Vec<i32> {
    let y = pixels.len() / 4 / w / 2;
    (0..w).map(|x| pixels[(y * w + x) * 4] as i32).collect()
}

/// A black/white edge at texel `edge` blurred with `sigma` texels: monotonic, 10-90% width 2.56 sigma, far field untouched.
fn assert_ramp(row: &[i32], edge: usize, sigma: f32, what: &str) {
    assert!(row.windows(2).all(|p| p[0] <= p[1]), "{what}: monotonic {row:?}");
    assert_eq!((row[0], row[row.len() - 1]), (0, 255), "{what}: far field unchanged");
    let first = |level: i32| row.iter().position(|v| *v >= level).unwrap() as f32;
    let width = first(230) - first(26);
    assert!((width - 2.56 * sigma).abs() <= 1.5, "{what}: 10-90% width {width}, expected {}", 2.56 * sigma);
    assert!((row[edge - 1] - 102).abs() <= 14 && (row[edge] - 153).abs() <= 14, "{what}: the two texels at the edge straddle 50%: {} {}", row[edge - 1], row[edge]);
}

/// A picture with a hard texel edge (black | white, 2x1 texels) scaled across the target: with
/// `flags::image::SMOOTH` the edge is a smooth monotonic ramp (no texel tie for a GPU to break), without
/// it a hard step; drawn 1:1 on whole pixels (a 4x4 checker into 4x4 pixels) SMOOTH returns the
/// texels exactly.
fn gpu_smooth_image() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let mut painter = painter(&device);
    let edge = texture(&device, 2, 1, &[TextureUsage::TextureBinding, TextureUsage::TextureCopyDst]);
    ok(be::write_texture(&edge, None, Origin { x: 0, y: 0, z: 0 }, Extent { width: 2, height: 1, depth: 1 }, 8, &[0, 0, 0, 255, 255, 255, 255, 255]));
    let shown = target(&device);
    let size = [W * SCALE, H * SCALE];
    let row = |painter: &mut Painter, flags: u8| {
        let image = [Instance { flags, ..Instance::image([0.0, 0.0, W as f32, H as f32], [0.0, 0.0, 1.0, 1.0], [255; 4]) }];
        painter.begin_frame();
        pass(&queue, &shown, &mut |encoder| ok(painter.draw(encoder, size, SCALE as f32, &image, &[Break { at_instance: 0, texture: Some(edge.clone()) }])));
        middle_row(&ok(be::read_texture(&shown, (size[0] * 4) as i64)), size[0] as usize)
    };
    let (w, smooth, hard) = (size[0] as usize, row(&mut painter, flags::image::SMOOTH), row(&mut painter, 0));
    assert!(smooth.windows(2).all(|p| p[0] <= p[1]), "smooth: monotonic {smooth:?}");
    // texel centres at a quarter and three quarters: clamped outside, linear between
    assert!(smooth[..w / 4 - 1].iter().all(|v| *v <= 2) && smooth[3 * w / 4 + 1..].iter().all(|v| *v >= 253), "smooth: flat beyond the texel centres {smooth:?}");
    for x in (w / 4 + 2..3 * w / 4 - 2).step_by(7) {
        let expected = 255.0 * ((x as f32 + 0.5) / w as f32 * 2.0 - 0.5);
        assert!((smooth[x] as f32 - expected).abs() <= 2.0, "smooth: pixel {x} is {} not {expected}", smooth[x]);
    }
    assert!(hard[..w / 2].iter().all(|v| *v == 0) && hard[w / 2..].iter().all(|v| *v == 255), "nearest: a hard step {hard:?}");
    // 1:1 on whole pixels: the checker's texels exactly, either filter
    let checker = texture(&device, 4, 4, &[TextureUsage::TextureBinding, TextureUsage::TextureCopyDst]);
    let texels: Vec<u8> = (0..16).flat_map(|i| if (i % 4 + i / 4) % 2 == 0 { [255, 0, 0, 255] } else { [0, 0, 255, 255] }).collect();
    ok(be::write_texture(&checker, None, Origin { x: 0, y: 0, z: 0 }, Extent { width: 4, height: 4, depth: 1 }, 16, &texels));
    let one = |painter: &mut Painter, flags: u8| {
        let s = SCALE as f32;
        let image = [Instance { flags, ..Instance::image([10.0, 10.0, 10.0 + 4.0 / s, 10.0 + 4.0 / s], [0.0, 0.0, 1.0, 1.0], [255; 4]) }];
        painter.begin_frame();
        pass(&queue, &shown, &mut |encoder| ok(painter.draw(encoder, size, s, &image, &[Break { at_instance: 0, texture: Some(checker.clone()) }])));
        let px = ok(be::read_texture(&shown, (size[0] * 4) as i64));
        (0..16).map(|i| at(&px, 10.0 + ((i % 4) as f32 + 0.5) / s, 10.0 + ((i / 4) as f32 + 0.5) / s)).collect::<Vec<_>>()
    };
    let (a, b) = (one(&mut painter, flags::image::SMOOTH), one(&mut painter, 0));
    assert_eq!(a, b, "1:1 on whole pixels, linear equals nearest");
    assert!(a.iter().zip(texels.chunks(4)).all(|(p, t)| p[..] == *t), "1:1 shows the texels: {a:?}");
    for texture in [&edge, &checker, &shown] { ok(be::destroy_texture(texture)); }
    drop(painter);
    finish(device, queue);
}

/// `flags::image::PIXELS`: a picture of one texel per device pixel at a place between pixels shows its texels
/// exactly on the nearest whole ones, and touches none beside them.
fn gpu_pixels_image() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let mut painter = painter(&device);
    let checker = texture(&device, 4, 4, &[TextureUsage::TextureBinding, TextureUsage::TextureCopyDst]);
    let texels: Vec<u8> = (0..16).flat_map(|i| if (i % 4 + i / 4) % 2 == 0 { [255, 0, 0, 255] } else { [0, 0, 255, 255] }).collect();
    ok(be::write_texture(&checker, None, Origin { x: 0, y: 0, z: 0 }, Extent { width: 4, height: 4, depth: 1 }, 16, &texels));
    let shown = target(&device);
    let (size, s) = ([W * SCALE, H * SCALE], SCALE as f32);
    let mut draw = |list: &[Instance]| {
        painter.begin_frame();
        pass(&queue, &shown, &mut |encoder| ok(painter.draw(encoder, size, s, list, &[Break { at_instance: 0, texture: Some(checker.clone()) }])));
        ok(be::read_texture(&shown, (size[0] * 4) as i64))
    };
    let empty = draw(&[]);
    // device pixels: the place asked for, and the whole pixel it is shown from
    for (place, first) in [(20.0, 20), (20.25, 20), (20.75, 21), (21.375, 21)] {
        let (a, b) = (place / s, (place + 4.0) / s);
        let image = Instance { flags: flags::image::PIXELS, ..Instance::image([a, a, b, b], [0.0, 0.0, 1.0, 1.0], [255; 4]) };
        let mut expected = empty.clone();
        for y in 0..4 {
            let to = ((first + y) * size[0] as usize + first) * 4;
            expected[to..to + 16].copy_from_slice(&texels[y * 16..y * 16 + 16]);
        }
        let pixels = draw(&[image]);
        let wrong = pixels.chunks(4).zip(expected.chunks(4)).position(|(p, e)| p != e);
        assert!(wrong.is_none(), "at device pixel {place}: pixel {wrong:?} differs");
    }
    // A column and a row short of its place: the last ones are drawn again, by the GPU and the processor alike.
    use pxui_render::cpu;
    let (a, b) = (20.0 / s, 25.0 / s);
    let flags = flags::image::PIXELS | flags::image::SHORT_W | flags::image::SHORT_H;
    let image = Instance { flags, ..Instance::image([a, a, b, b], [0.0, 0.0, 1.0, 1.0], [255; 4]) };
    let mut expected = empty.clone();
    for (x, y) in (0..5).flat_map(|y| (0..5).map(move |x: usize| (x, y))) {
        let to = ((20 + y) * size[0] as usize + 20 + x) * 4;
        let from = (usize::min(y, 3) * 4 + x.min(3)) * 4;
        expected[to..to + 4].copy_from_slice(&texels[from..from + 4]);
    }
    assert!(draw(&[image]) == expected, "a short picture on the GPU");
    let atlas = |bytes, width, height| cpu::Texels { bytes, width, height, blue: false };
    let mut pixels = vec![0u8; (size[0] * size[1] * 4) as usize];
    let breaks = [pxui_core::draw::Break { at_instance: 0, image: 0 }];
    let layer = cpu::Layer { instances: &[image], breaks: &breaks, images: &[atlas(&texels, 4, 4)] };
    let scene = cpu::Scene { layers: &[layer], views: &[View::IDENTITY], blurs: &[], ground: [BG[0], BG[1], BG[2]], scale: s,
        atlases: [atlas(&[], 0, 0), atlas(&[], 0, 0), atlas(&[], 0, 0), atlas(&[], 0, 0)] };
    cpu::paint(&scene, size, size[0] as usize * 4, &mut pixels, &cpu::threads);
    // The processor paints BGRA.
    assert_eq!(picture_difference(&pixels, &expected), (0, 0), "a short picture on the processor");
    for texture in [&checker, &shown] { ok(be::destroy_texture(texture)); }
    drop(painter);
    finish(device, queue);
}

/// A translucent source blurs premultiplied: opaque red beside clear keeps its red where it fades
/// (straight-alpha averaging darkened it towards the clear texels' black), at both downsamples.
fn gpu_blur_translucent_source() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let mut painter = painter(&device);
    ok(painter.prepare_blur([W * SCALE, H * SCALE]));
    let (w, h) = (64u32, 16u32);
    let source = texture(&device, w, h, &[TextureUsage::TextureBinding, TextureUsage::TextureCopyDst, TextureUsage::TextureCopySrc]);
    let pixels: Vec<u8> = (0..w * h).flat_map(|i| if i % w < w / 2 { [255, 0, 0, 255] } else { [0, 0, 0, 0] }).collect();
    ok(be::write_texture(&source, None, Origin { x: 0, y: 0, z: 0 }, Extent { width: w as i64, height: h as i64, depth: 1 }, (w * 4) as i64, &pixels));
    let sink = target(&device);
    let back = ok(be::read_texture(&source, (w * 4) as i64));
    assert_eq!((&back[..4], &back[(w as usize - 1) * 4..][..4]), (&[255u8, 0, 0, 255][..], &[0u8; 4][..]), "the source");
    for sigma in [3.0, 8.0] {
        painter.begin_frame();
        let blurred = ok(painter.blur(&queue, &source, [0, 0, w, h], sigma)).clone();
        pass(&queue, &sink, &mut |_| {}); // a pass after the blur's on the queue: its work is done
        let bw = blurred_width(&blurred);
        let out = read_blurred(&blurred);
        let row = &out[(bw as usize * (out.len() / 4 / bw as usize / 2)) * 4..][..bw as usize * 4];
        let fading: Vec<&[u8]> = row.chunks(4).filter(|t| t[3] > 20 && t[3] < 235).collect();
        assert!(!fading.is_empty(), "sigma {sigma}: no texel fades: {:?}", row.chunks(4).collect::<Vec<_>>());
        assert!(fading.iter().all(|t| t[0] >= 250 && t[1] <= 2 && t[2] <= 2), "sigma {sigma}: a fading texel is not red: {fading:?}");
    }
    for texture in [&source, &sink] { ok(be::destroy_texture(texture)); }
    drop(painter);
    finish(device, queue);
}

/// Saturation runs once on straight RGB after filtering; it preserves alpha at both downsamples.
fn gpu_blur_saturation() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let mut painter = painter(&device);
    ok(painter.prepare_blur([W * SCALE, H * SCALE]));
    let source = target(&device);
    let size = [W * SCALE, H * SCALE];
    let commands = ok(be::begin_commands(&queue));
    let encoder = ok(be::render_encoder(&commands, &RenderTarget {
        colors: vec![ColorAttachment { texture: source.clone(), resolve: None, load: Load::Clear, store: Store::Store, clear: (200.0 / 255.0, 80.0 / 255.0, 40.0 / 255.0, 128.0 / 255.0) }], depth: None,
    }));
    ok(be::end_render(&encoder));
    ok(be::complete_through(&queue, ok(be::commit(&commands)).epoch));
    let gray = 0.2126 * 200.0 + 0.7152 * 80.0 + 0.0722 * 40.0;
    for sigma in [3.0, 8.0] {
        for saturation in [0.0, 0.9, 1.0, 1.5] {
            painter.begin_frame();
            let commands = ok(be::begin_commands(&queue));
            let blurred = ok(painter.blur_in_with_saturation(&commands, &source, [0, 0, size[0], size[1]], sigma, saturation)).clone();
            ok(be::complete_through(&queue, ok(be::commit(&commands)).epoch));
            let pixels = read_blurred(&blurred);
            let expected = [200.0, 80.0, 40.0].map(|c| (gray + (c - gray) * saturation).clamp(0.0, 255.0).round() as u8);
            assert!(pixels.chunks_exact(4).all(|p| near(p.try_into().unwrap(), [expected[0], expected[1], expected[2], 128], 3)), "sigma {sigma}, saturation {saturation}: {:?}, expected {expected:?}", &pixels[..4]);
        }
    }
    let commands = ok(be::begin_commands(&queue));
    for saturation in [-1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(painter.blur_in_with_saturation(&commands, &source, [0, 0, size[0], size[1]], 8.0, saturation).is_err());
    }
    ok(be::abandon(&commands));
    ok(be::destroy_texture(&source));
    drop(painter);
    finish(device, queue);
}

fn gpu_blur_prepared_targets() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let mut painter = painter(&device);
    let source = target(&device);
    let commands = ok(be::begin_commands(&queue));
    assert!(painter.blur_in(&commands, &source, [0, 0, 64, 64], 8.0).is_err(), "draw cannot allocate missing targets");
    ok(be::abandon(&commands));
    assert!(painter.prepare_blur([0, 192]).is_err());
    assert!(painter.prepare_blur([256, 0]).is_err());
    ok(painter.prepare_blur([256, 192]));
    mem_sys::local_reset();
    ok(painter.prepare_blur([256, 192]));
    assert_eq!(mem_sys::local_alloc_count(), 0, "unchanged capacity needs no preparation");
    let mut identity = None;
    let mut previous = None;
    for (step, (region, sigma)) in [([0, 0, 256, 192], 3.0), ([32, 16, 223, 175], 8.0), ([8, 8, 71, 45], 3.0), ([0, 0, 1, 1], 8.0)].into_iter().enumerate() {
        painter.begin_frame();
        let color = [RED, BLUE, GREEN, BG][step];
        pass(&queue, &source, &mut |encoder| ok(painter.draw(encoder, [256, 192], SCALE as f32, &[Instance::rect([0.0, 0.0, 128.0, 96.0], color)], &[])));
        let commands = ok(be::begin_commands(&queue));
        let blurred = ok(painter.blur_in(&commands, &source, region, sigma));
        ok(be::complete_through(&queue, ok(be::commit(&commands)).epoch));
        let native = ok(be::native_texture(&blurred.texture));
        let key = (native.mtl_texture, native.vk_image_view);
        if let Some(identity) = identity { assert_eq!(key, identity, "region/sigma changes must reuse the texture"); }
        identity = Some(key);
        assert_eq!((native.width, native.height), (128, 96));
        let down = if sigma < 6.0 { 2 } else { 4 };
        assert_eq!(blurred.size, [((region[2]-region[0])/down).max(1), ((region[3]-region[1])/down).max(1)]);
        assert_eq!(blurred.uv, [0.0, 0.0, blurred.size[0] as f32/128.0, blurred.size[1] as f32/96.0]);
        let pixels = read_blurred(&blurred);
        assert!(pixels.chunks_exact(4).all(|p| near(p.try_into().unwrap(), color, 1)), "unoccupied stale texels cannot enter the filter");
        previous = Some(blurred.texture);
    }
    let previous = previous.unwrap();
    ok(painter.prepare_blur([512, 384]));
    for frame in 0..pxui_render::FRAMES {
        assert!(be::native_texture(&previous).is_ok(), "old target retired before frame {frame}");
        painter.begin_frame();
    }
    assert!(be::native_texture(&previous).is_err(), "old targets retire after the flight window");
    let next = ok(painter.blur(&queue, &source, [0, 0, 256, 192], 3.0));
    pass(&queue, &source, &mut |_| {});
    let native = ok(be::native_texture(&next.texture));
    assert_eq!((native.width, native.height), (256, 192));
    assert_ne!(Some((native.mtl_texture, native.vk_image_view)), identity, "resize replaces the targets");
    mem_sys::local_reset();
    for extent in [[128, 384], [512, 192], [512, 384], [16, 16]] {
        ok(painter.prepare_blur(extent));
        assert_eq!(mem_sys::local_alloc_count(), 0, "revisiting extent {extent:?} retains blur capacity");
    }
    let commands = ok(be::begin_commands(&queue));
    assert!(painter.blur_in(&commands, &source, [0, 0, 256, 192], 3.0).is_err(), "oversized regions require a resize");
    ok(be::abandon(&commands));
    ok(be::destroy_texture(&source));
    drop(painter);
    finish(device, queue);
}

fn gpu_backdrop_blur() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let mut painter = painter(&device);
    ok(painter.prepare_blur([W * SCALE, H * SCALE]));
    let source = target(&device);
    let size = [W * SCALE, H * SCALE];
    let edge = [Instance::rect([0.0, 0.0, 64.0, 96.0], [0, 0, 0, 255]), Instance::rect([64.0, 0.0, 128.0, 96.0], [255, 255, 255, 255])];
    painter.begin_frame();
    pass(&queue, &source, &mut |encoder| ok(painter.draw(encoder, size, SCALE as f32, &edge, &[])));
    // Whole source, sigma 4 px: halved (sigma 2 texels), edge at texel 64 of 128.
    let blurred = ok(painter.blur(&queue, &source, [0, 0, size[0], size[1]], 4.0)).clone();
    // The blurred texture drawn as an image through a break, tinted white, into a fresh target.
    let shown = target(&device);
    let image = [Instance::image([0.0, 0.0, 128.0, 96.0], blurred.uv, [255, 255, 255, 255])];
    pass(&queue, &shown, &mut |encoder| ok(painter.draw(encoder, size, SCALE as f32, &image, &[Break { at_instance: 0, texture: Some(blurred.texture.clone()) }])));
    let direct = read_blurred(&blurred);
    let shown_pixels = ok(be::read_texture(&shown, (size[0] * 4) as i64));
    assert_eq!(blurred_width(&blurred), 128);
    let row = middle_row(&direct, 128);
    assert_ramp(&row, 64, 2.0, "x2 downsample");
    let (top, bottom) = (&direct[(10 * 128 + 60) * 4..][..32], &direct[(80 * 128 + 60) * 4..][..32]);
    assert!(top.iter().zip(bottom).all(|(a, b)| a.abs_diff(*b) <= 1), "an edge blurred horizontally is the same on every row");
    assert_eq!(at(&shown_pixels, 20.0, 20.0)[0] as i32, row[20], "drawn image shows the blurred texel");
    assert_eq!(at(&shown_pixels, 65.5, 48.0)[..3], [row[65] as u8; 3], "drawn image shows the blurred texel next to the edge");

    // Right three quarters, sigma 8 px: reuse the same targets (x4 downsample, 48 occupied texels, edge at 16).
    let blurred = ok(painter.blur(&queue, &source, [64, 0, size[0], size[1]], 8.0)).clone();
    painter.begin_frame();
    pass(&queue, &shown, &mut |_| {});
    assert_eq!(blurred_width(&blurred), 48);
    let row = middle_row(&read_blurred(&blurred), 48);
    assert_ramp(&row, 16, 2.0, "x4 downsample");
    assert!(painter.blur(&queue, &source, [0, 0, size[0] + 1, size[1]], 4.0).is_err(), "region outside the source is refused");
    for texture in [&source, &shown] { ok(be::destroy_texture(texture)); }
    drop(painter);
    finish(device, queue);
}

/// The host's backdrop-blur sequence for one view: draw the backdrop, end the pass, blur the region
/// under the view, reopen the pass on the same target (`Load::Load`), draw the blur as an image
/// clipped to the view's rounded rect. The tint halves the blurred colour so it differs from the backdrop.
fn gpu_backdrop_blur_panel() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let mut painter = painter(&device);
    ok(painter.prepare_blur([W * SCALE, H * SCALE]));
    let target = target(&device);
    let size = [W * SCALE, H * SCALE];
    let panel = [40.0, 24.0, 88.0, 72.0];
    let region = panel.map(|v| (v * SCALE as f32) as u32);
    let edge = [Instance::rect([0.0, 0.0, 64.0, 96.0], [0, 0, 0, 255]), Instance::rect([64.0, 0.0, 128.0, 96.0], [255, 255, 255, 255])];
    painter.begin_frame();
    pass(&queue, &target, &mut |encoder| ok(painter.draw(encoder, size, SCALE as f32, &edge, &[])));
    let blurred = ok(painter.blur(&queue, &target, region, 8.0)).clone();
    let glass = [Instance::image(panel, blurred.uv, [128, 128, 128, 255]).radii([12.0; 4])];
    pass_with(&queue, &target, Load::Load, &mut |encoder| ok(painter.draw(encoder, size, SCALE as f32, &glass, &[Break { at_instance: 0, texture: Some(blurred.texture.clone()) }])));
    let pixels = ok(be::read_texture(&target, (size[0] * 4) as i64));
    let red = |x: f32, y: f32| at(&pixels, x, y)[0] as i32;
    assert_eq!((red(20.0, 48.0), red(110.0, 48.0)), (0, 255), "outside the view the backdrop is untouched");
    assert_eq!((red(87.0, 25.0), red(41.0, 25.0)), (255, 0), "outside the rounded corner the backdrop shows");
    assert!(red(45.0, 48.0) <= 4 && (red(82.0, 48.0) - 128).abs() <= 4, "far from the edge the blur is the tinted backdrop: {} {}", red(45.0, 48.0), red(82.0, 48.0));
    let (left, right) = (red(63.5, 48.0), red(64.5, 48.0));
    assert!((50..=78).contains(&left) && (50..=78).contains(&right), "the hard edge is a soft ramp through half tint: {left} {right}");
    assert!(red(58.0, 48.0) > 4 && red(70.0, 48.0) < 124, "the ramp spreads across the edge");
    ok(be::destroy_texture(&target));
    drop(painter);
    finish(device, queue);
}

/// The largest difference of a colour channel between the processor's picture (blue first) and the GPU's, and how many pixels differ by
/// more than one step.
fn picture_difference(processor: &[u8], gpu: &[u8]) -> (u8, usize) {
    processor.chunks_exact(4).zip(gpu.chunks_exact(4)).fold((0, 0), |(most, count), (a, b)| {
        let d = (0..3).map(|n| a[2 - n].abs_diff(b[n])).max().unwrap_or(0);
        (most.max(d), count + usize::from(d > 2))
    })
}

/// `cpu::paint` stands in for the painter until the GPU is ready: every kind, picture filter and backdrop blur at the scales screens have.
fn gpu_processor_paints_the_same_picture() {
    use pxui_core::ui::BlurOut;
    use pxui_render::cpu;
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let (glyph, checker) = atlas_bytes();
    let (mut mask, mut color) = (vec![0u8; 64 * 64], vec![0u8; 256 * 32 * 4]);
    for y in 0..8 { mask[(16 + y) * 64 + 16..][..8].copy_from_slice(&glyph[y * 8..][..8]); }
    for y in 0..4 { color[y * 1024..][..16].copy_from_slice(&checker[y * 16..][..16]); }
    let mut row = [0u8; 1024];
    ramp(&[(0.0, RED), (0.5, GREEN), (1.0, BLUE)], &mut row);
    color[8 * 1024..][..1024].copy_from_slice(&row);
    let photo: Vec<u8> = (0..32 * 24).flat_map(|i| [(i % 32 * 8) as u8, (i / 32 * 10) as u8, 90, if i % 5 == 0 { 120 } else { 255 }]).collect();
    let source = texture(&device, 32, 24, &[TextureUsage::TextureBinding, TextureUsage::TextureCopyDst]);
    ok(be::write_texture(&source, None, Origin { x: 0, y: 0, z: 0 }, Extent { width: 32, height: 24, depth: 1 }, 128, &photo));
    let views = [View::IDENTITY, View { offset: [8.0, 0.0], opacity: 0.5, ..View::IDENTITY }, View::rotation(0.3, [117.0, 88.0]),
        View { clip: [10.0, 10.0, 100.0, 60.5], ..View::IDENTITY }];
    let mut shapes = scene();
    shapes.extend([
        Instance::rect([5.3, 40.2, 60.7, 58.9], [10, 120, 200, 140]).radii([7.5; 4]).border(1.0, [255, 255, 255, 90]).view(3),
        Instance { flags: flags::rect::AREA, ..Instance::rect([4.0, 95.2, 124.0, 95.5], RED) },
        Instance::mask([100.0, 70.0, 116.0, 86.0], [16.0 / 64.0, 16.0 / 64.0, 24.0 / 64.0, 24.0 / 64.0], [255; 4]).light(Instance::light_extra(24.0, 1.0)),
        Instance::mask([82.0, 52.0, 98.0, 68.0], [16.0 / 64.0, 16.0 / 64.0, 24.0 / 64.0, 24.0 / 64.0], [170, 200, 190, 220]).light(Instance::light_extra(30.0, 1.0)),
        Instance::rect([0.0, 0.0, 128.0, 96.0], [20, 20, 20, 60]),
        borders([70.0, 74.0, 90.0, 92.0], [5.0, 0.0, 5.0, 0.0], [1.0, 2.0, 3.0, 0.5], [RED, GREEN, BLUE, INK]).0[0],
        Instance::grid([30.0, 50.0, 62.0, 70.0], [31.0, 51.0], 6.0, 1.5, INK),
    ]);
    use flags::image::{OPAQUE, PIXELS, PREMULTIPLIED, SMOOTH};
    let atlas = |bytes, width, height| cpu::Texels { bytes, width, height, blue: false };
    for scale in [1.0f32, 1.25, 1.65, 2.0] {
        let size = [(W as f32 * scale) as u32, (H as f32 * scale) as u32];
        let picture = |flags, rect| Instance { flags, ..Instance::image(rect, [0.0, 0.0, 1.0, 1.0], [255; 4]) };
        // One of them has a texel for each pixel, as its flag promises, from a place between pixels.
        let pictures = [picture(SMOOTH, [3.3, 4.1, 60.2, 44.7]), picture(PIXELS, [64.3, 4.4, 64.3 + 32.0 / scale, 4.4 + 24.0 / scale]),
            picture(SMOOTH | OPAQUE, [64.0, 40.0, 120.0, 82.0]).radii([6.0; 4]), picture(SMOOTH | PREMULTIPLIED, [4.0, 50.0, 44.0, 80.0])];
        let target = texture(&device, size[0], size[1], &[TextureUsage::RenderAttachment, TextureUsage::TextureCopySrc, TextureUsage::TextureBinding]);
        let read = || ok(be::read_texture(&target, (size[0] * 4) as i64));
        let mut painter = painter(&device);
        upload_atlases(&mut painter, &glyph, &checker);
        for (n, view) in views.iter().enumerate().skip(1) { ok(painter.set_view(n as u16, *view)); }
        ok(painter.prepare_blur(size));
        let paint = |layer: cpu::Layer<'_>, blurs: &[BlurOut]| {
            let mut pixels = vec![0u8; (size[0] * size[1] * 4) as usize];
            let scene = cpu::Scene { layers: &[layer], views: &views, blurs, ground: [BG[0], BG[1], BG[2]], scale,
                atlases: [atlas(&mask, 64, 64), atlas(&color, 256, 32), atlas(&[], 0, 0), atlas(&[], 0, 0)] };
            cpu::paint(&scene, size, size[0] as usize * 4, &mut pixels, &cpu::threads);
            pixels
        };

        // Two steps of 255; a pixel or two on the line between two colours of a border may take either.
        let same = |what: &str, found: (u8, usize)| {
            println!("{what} at {scale}: {found:?}");
            assert!(found.0 <= 2 || found.1 <= 2, "{what} at {scale}: {found:?}");
        };
        for (n, shape) in shapes.iter().enumerate() {
            painter.begin_frame();
            pass(&queue, &target, &mut |encoder| ok(painter.draw(encoder, size, scale, &[*shape], &[])));
            let found = picture_difference(&paint(cpu::Layer { instances: &[*shape], ..Default::default() }, &[]), &read());
            same(&format!("shape {n} of kind {}", shape.kind), found);
        }
        painter.begin_frame();
        pass(&queue, &target, &mut |encoder| ok(painter.draw(encoder, size, scale, &shapes, &[])));
        same("all shapes", picture_difference(&paint(cpu::Layer { instances: &shapes, ..Default::default() }, &[]), &read()));

        painter.begin_frame();
        pass(&queue, &target, &mut |encoder| ok(painter.draw(encoder, size, scale, &pictures, &[Break { at_instance: 0, texture: Some(source.clone()) }])));
        let breaks = [pxui_core::draw::Break { at_instance: 0, image: 0 }];
        let layer = cpu::Layer { instances: &pictures, breaks: &breaks, images: &[atlas(&photo, 32, 24)] };
        same("pictures", picture_difference(&paint(layer, &[]), &read()));

        for sigma in [2.0f32, 9.0] {
            let rect = [20.0f32, 14.0, 100.0, 70.0];
            let px = [(rect[0] * scale).floor() as u32, (rect[1] * scale).floor() as u32, (rect[2] * scale).ceil() as u32, (rect[3] * scale).ceil() as u32];
            painter.begin_frame();
            pass(&queue, &target, &mut |encoder| ok(painter.draw(encoder, size, scale, &shapes, &[])));
            let commands = ok(be::begin_commands(&queue));
            let blurred = ok(painter.blur_in_with_saturation(&commands, &target, px, sigma * scale, 1.4)).clone();
            let receipt = ok(be::commit(&commands));
            ok(be::complete_through(&queue, receipt.epoch));
            let glass = Instance::image(px.map(|v| v as f32 / scale), blurred.uv, [255; 4]).clip(rect.map(|v| v as i16), 8.0);
            pass_with(&queue, &target, Load::Load, &mut |encoder| ok(painter.draw(encoder, size, scale, &[glass], &[Break { at_instance: 0, texture: Some(blurred.texture.clone()) }])));
            let mut instances = shapes.clone();
            instances.push(Instance::rect([0.0, 0.0, 0.0, 0.0], [0; 4])); // what the blur comes before
            let blur = BlurOut { layer: 0, at_instance: shapes.len() as u32, rect: pxui_types::geom::Rect::new(20.0, 14.0, 80.0, 56.0), sigma, saturation: 1.4, radii: [8.0; 4], opacity: 1.0 };
            same(&format!("blur {sigma}"), picture_difference(&paint(cpu::Layer { instances: &instances, ..Default::default() }, &[blur]), &read()));
        }
        ok(be::destroy_texture(&target));
        drop(painter);
    }
    ok(be::destroy_texture(&source));
    finish(device, queue);
}

/// The weight light ink adds follows its colour without a threshold: no step of 1/255 in a fade changes a coverage visibly, and every
/// grey is the same from the graphics card as from the processor, whose sum the first half looks at.
fn gpu_light_text_does_not_jump_while_its_colour_fades() {
    use pxui_render::cpu;
    for ppem in [12.0, 14.0 * 1.65, 28.0, 64.0] {
        let extra = Instance::light_extra(ppem, 1.0)[0];
        for (from, to) in [([0u8; 3], [255u8; 3]), ([24, 26, 33], [244, 241, 234]), ([20, 60, 200], [255, 220, 90]), ([0, 0, 0], [0, 255, 0])] {
            let ink = |t: u32| [0, 1, 2].map(|n| (from[n] as f32 + (f32::from(to[n]) - f32::from(from[n])) * t as f32 / 255.0).round() as u8);
            let mut last = cpu::light_extra(ink(0), extra);
            for t in 1..=255 {
                let now = cpu::light_extra(ink(t), extra);
                // A coverage changes by a quarter of this at most: less than one of its 255 levels for every step up to 28 pixels an em.
                assert!((now - last).abs() <= 0.02 * (ppem / 28.0).max(1.0), "{ppem} px, {:?}: {last} to {now}", ink(t));
                last = now;
            }
            assert!(last > 0.0 || ppem > 53.0, "{ppem} px: light ink gets no more");
        }
    }
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    // Every coverage: only partly covered pixels get more.
    let (glyph, checker) = ((0..64u8).map(|n| n * 4).collect::<Vec<u8>>(), atlas_bytes().1);
    let mut mask = vec![0u8; 64 * 64];
    for y in 0..8 { mask[(16 + y) * 64 + 16..][..8].copy_from_slice(&glyph[y * 8..][..8]); }
    let size = [256u32, 64];
    let target = texture(&device, size[0], size[1], &[TextureUsage::RenderAttachment, TextureUsage::TextureCopySrc]);
    let mut painter = painter(&device);
    upload_atlases(&mut painter, &glyph, &checker);
    for ground in [0u8, 255] {
        let mut shapes = vec![Instance::rect([0.0, 0.0, 256.0, 64.0], [ground, ground, ground, 255])];
        shapes.extend((0..=255u8).map(|grey| {
            let (x, y) = (f32::from(grey % 32) * 8.0, f32::from(grey / 32) * 8.0);
            Instance::mask([x, y, x + 8.0, y + 8.0], [0.25, 0.25, 0.375, 0.375], [grey, grey, grey, 255]).light(Instance::light_extra(20.0, 1.0))
        }));
        painter.begin_frame();
        pass(&queue, &target, &mut |encoder| ok(painter.draw(encoder, size, 1.0, &shapes, &[])));
        let mut pixels = vec![0u8; 256 * 64 * 4];
        let atlas = |bytes, width, height| cpu::Texels { bytes, width, height, blue: false };
        let layer = cpu::Layer { instances: &shapes, ..Default::default() };
        let scene = cpu::Scene { layers: &[layer], views: &[View::IDENTITY], blurs: &[], ground: [BG[0], BG[1], BG[2]], scale: 1.0,
            atlases: [atlas(&mask, 64, 64), atlas(&[], 0, 0), atlas(&[], 0, 0), atlas(&[], 0, 0)] };
        cpu::paint(&scene, size, 256 * 4, &mut pixels, &cpu::threads);
        let found = picture_difference(&pixels, &ok(be::read_texture(&target, 256 * 4)));
        assert_eq!(found.1, 0, "greys on {ground}: {found:?}");
    }
    ok(be::destroy_texture(&target));
    drop(painter);
    finish(device, queue);
}

fn blurred_width(blurred: &Blurred) -> u32 { blurred.size[0] }

fn read_blurred(blurred: &Blurred) -> Vec<u8> {
    let width = be::texture_descriptor(&blurred.texture).width as usize;
    let pixels = ok(be::read_texture(&blurred.texture, (width * 4) as i64));
    pixels.chunks_exact(width * 4).take(blurred.size[1] as usize)
        .flat_map(|row| row[..blurred.size[0] as usize * 4].iter().copied()).collect()
}

// Pure image-placement maths (no GPU).

fn close(a: [f32; 4], b: [f32; 4]) -> bool { a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5) }

fn fit_modes_place_and_crop() {
    let (image, bounds, full) = ([200.0, 100.0], [0.0, 0.0, 100.0, 100.0], [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(fit(Fit::Fill, image, bounds, full), (bounds, full));
    let (rect, uv) = fit(Fit::Contain, image, bounds, full);
    assert!(close(rect, [0.0, 25.0, 100.0, 75.0]) && close(uv, full), "{rect:?} {uv:?}");
    let (rect, uv) = fit(Fit::Cover, image, bounds, full);
    assert!(close(rect, bounds) && close(uv, [0.25, 0.0, 0.75, 1.0]), "{rect:?} {uv:?}");
    let (rect, uv) = fit(Fit::None, image, bounds, full);
    assert!(close(rect, bounds) && close(uv, [0.25, 0.0, 0.75, 1.0]), "{rect:?} {uv:?}");
    let (rect, uv) = fit(Fit::None, [20.0, 10.0], bounds, full);
    assert!(close(rect, [40.0, 45.0, 60.0, 55.0]) && close(uv, full), "{rect:?} {uv:?}");
    // An atlas slot keeps its offset: the cover crop is taken inside the slot.
    let (_, uv) = fit(Fit::Cover, image, bounds, [0.5, 0.0, 1.0, 0.5]);
    assert!(close(uv, [0.625, 0.0, 0.875, 0.5]), "{uv:?}");
}

fn nine_slice_corners_stay_and_centre_stretches() {
    let tiles = nine_slice([0.0, 0.0, 100.0, 60.0], [0.0, 0.0, 1.0, 1.0], [30.0, 30.0], [10.0, 10.0, 10.0, 10.0], [255; 4]);
    let third = 1.0 / 3.0;
    assert!(close(tiles[0].rect, [0.0, 0.0, 10.0, 10.0]) && tiles[0].kind == pxui_core::draw::kind::IMAGE);
    assert!(close(tiles[4].rect, [10.0, 10.0, 90.0, 50.0]));
    assert!(close(tiles[8].rect, [90.0, 50.0, 100.0, 60.0]));
    let uv = |i: usize| [0, 1, 2, 3].map(|k| { let w = tiles[i].aux[k / 2]; (w >> (16 * (k % 2)) & 0xffff) as f32 / 65535.0 });
    assert!(close(uv(0), [0.0, 0.0, third, third]) && close(uv(4), [third, third, 2.0 * third, 2.0 * third]) && close(uv(8), [2.0 * third, 2.0 * third, 1.0, 1.0]));
    // Too small for its corners: they squeeze together instead of overlapping.
    let small = nine_slice([0.0, 0.0, 10.0, 60.0], [0.0, 0.0, 1.0, 1.0], [30.0, 30.0], [10.0, 10.0, 10.0, 10.0], [255; 4]);
    assert!(close(small[0].rect, [0.0, 0.0, 5.0, 10.0]) && close(small[2].rect, [5.0, 0.0, 10.0, 10.0]));
}

/// The kit panel built through the public ABI, with a label that changes between frames (new glyphs:
/// a staged atlas upload in each frame).
fn shared_ui(caption: &str) -> pxui::Ui {
    const GOLDEN_FONT: &[u8] = include_bytes!("../../../../assets/fonts/DepartureMono-Regular.otf");
    let mut ui = pxui::Ui::new(&pxui::UiDesc::new(pxui::Platform::Apple).fonts(&[pxui::FontData(GOLDEN_FONT)])).expect("pxui Ui");
    shared_frame_ui(&mut ui, caption);
    ui
}

fn shared_frame_ui(ui: &mut pxui::Ui, caption: &str) {
    let input = pxui::FrameIn::new(320.0, 300.0).scale(2.0).time(1.0 / 60.0);
    ui.frame(&input, &mut |ui: &mut pxui::Ui| { ui.panel("panel", &pxui::Overlay::DEFAULT, &mut |ui: &mut pxui::Ui| {
        ui.label("PXUI", pxui_core::ui::Label::DEFAULT);
        ui.toggle("toggle", "Animate", true, &pxui::Toggle::DEFAULT);
        ui.toggle("toggle", "Wire", false, &pxui::Toggle::DEFAULT);
        ui.text_field("caption", caption, &pxui::TextField::DEFAULT.name("Caption"));
        ui.button("button", "Quit", &pxui::Button::DEFAULT).clicked;
    }); }).expect("build shared-device panel");
}

/// A renderer adopting `device` through one native lease, as an app hands its GPU to libpxui.
fn shared_renderer(device: &Device, ui: &pxui::Ui) -> pxui::Renderer {
    shared_renderer_with_flags(device, ui, 0)
}

fn shared_renderer_with_flags(device: &Device, ui: &pxui::Ui, flags: u32) -> pxui::Renderer {
    let native = ok(be::native_leased(device));
    let gpu = pxui_types::Gpu { size: native.size, backend: native.backend, instance: native.instance,
        physical_device: native.physical_device, device: native.device, queue: native.queue,
        queue_family: native.queue_family, api_version: native.api_version, features: native.features,
        get_instance_proc_addr: native.get_instance_proc_addr, pipeline_cache: native.pipeline_cache,
        mtl_device: native.mtl_device, wl_display: native.wl_display, wl_surface: native.wl_surface,
        metal_layer: native.metal_layer, hwnd: native.hwnd, owner_token: native.owner_token,
        release_owner: native.release_owner };
    pxui::Renderer::new_with_target_record(ui, gpu, pxui::PxuiTargetDesc {
        format: 1, reserved_tail: flags, ..pxui::PxuiTargetDesc::default()
    }).expect("adopt app GPU")
}

fn public_commands(commands: &be::Commands) -> pxui_types::Commands {
    let native = ok(be::native_commands(commands));
    pxui_types::Commands { size: std::mem::size_of::<pxui_types::Commands>() as u32,
        vk_command_buffer: native.vk_command_buffer, mtl_command_buffer: native.mtl_command_buffer }
}

/// One app frame: PXUI prepares into the app's command buffer, draws into the app's pass, the app forgets
/// its cached pass state, ends the pass, submits once and waits.
fn shared_app_frame(queue: &Queue, target: &Texture, renderer: &mut pxui::Renderer, frame: u64, completed: u64) -> u64 {
    shared_app_frame_at_scale(queue,target,renderer,frame,completed,2.0)
}

fn shared_app_frame_at_scale(queue: &Queue, target: &Texture, renderer: &mut pxui::Renderer, frame: u64, completed: u64, scale:f32) -> u64 {
    let commands = ok(be::begin_commands(queue));
    renderer.prepare(&public_commands(&commands), frame, completed).expect("prepare shared frame");
    let clear = (228.0 / 255.0, 139.0 / 255.0, 161.0 / 255.0, 1.0);
    let encoder = ok(be::render_encoder(&commands, &RenderTarget { colors: vec![ColorAttachment {
        texture: target.clone(), resolve: None, load: Load::Clear, store: Store::Store, clear,
    }], depth: None }));
    let native_pass = ok(be::native_pass(&encoder));
    let public_pass = pxui_types::Pass { size: std::mem::size_of::<pxui_types::Pass>() as u32,
        vk_command_buffer: native_pass.vk_command_buffer, mtl_render_encoder: native_pass.mtl_render_encoder,
        width_px: native_pass.width_px, height_px: native_pass.height_px, scale, // the app's density; a pass does not know it
        mtl_command_buffer: public_commands(&commands).mtl_command_buffer, ..pxui_types::Pass::default() };
    mem_sys::local_reset();
    renderer.draw(&public_pass).expect("draw into app pass");
    let allocations=mem_sys::local_alloc_count();
    ok(be::invalidate_state(&encoder));
    ok(be::end_render(&encoder));
    let submitted = ok(be::commit(&commands));
    ok(be::complete_through(queue, submitted.epoch));
    allocations
}

fn gpu_second_atlas_pages_sample_in_one_draw() {
    let Some(device)=open() else { return };
    let queue=ok(be::create_queue(&device));
    let mut painter=painter(&device);
    assert!(painter.atlas(AtlasKind::Color).is_none(), "unused primary color page must stay unallocated");
    assert!(painter.atlas(AtlasKind::Mask2).is_none() && painter.atlas(AtlasKind::Color2).is_none());
    ok(painter.prepare_atlas(AtlasKind::Mask2,(2,2)));
    ok(painter.prepare_atlas(AtlasKind::Color2,(2,2)));
    ok(painter.upload(AtlasKind::Mask,0,0,1,1,&[255],1));
    ok(painter.upload(AtlasKind::Color,0,0,1,1,&[255,0,0,255],4));
    ok(painter.upload(AtlasKind::Mask2,0,0,2,2,&[255;4],2));
    ok(painter.upload(AtlasKind::Color2,0,0,2,2,&[0,255,0,255].repeat(4),8));
    let extra=texture(&device,1,1,&[TextureUsage::TextureBinding,TextureUsage::TextureCopyDst]);
    ok(be::write_texture(&extra,None,Origin { x:0,y:0,z:0 },Extent { width:1,height:1,depth:1 },4,&[0,0,255,255]));
    let shown=target(&device);
    let instances=[Instance::mask([10.0,10.0,30.0,30.0],[0.0,0.0,1.0/64.0,1.0/64.0],[0,0,0,255]),
        Instance { flags:flags::mask::GLYPH_PAGE_2,..Instance::mask([40.0,10.0,60.0,30.0],[0.0,0.0,1.0,1.0],[0,0,255,255]) },
        Instance::image([10.0,40.0,30.0,60.0],[0.0,0.0,1.0/256.0,1.0/32.0],[255;4]),
        Instance { flags:flags::image::GLYPH_PAGE_2,..Instance::image([40.0,40.0,60.0,60.0],[0.0,0.0,1.0,1.0],[255;4]) }];
    for frame in 0..8 {
        let breaks=[Break { at_instance:2,texture:Some(extra.clone()) }];
        let has_image=frame%2!=0;
        let draws=painter.draw_calls();
        painter.begin_frame();
        pass(&queue,&shown,&mut |encoder| {
            mem_sys::local_reset();
            ok(painter.prepare_atlas(AtlasKind::Mask2,(2,2)));
            ok(painter.prepare_atlas(AtlasKind::Color2,(2,2)));
            ok(painter.draw_retained(encoder,[W*SCALE,H*SCALE],SCALE as f32,0,&instances,&[],if has_image { &breaks } else { &[] }));
            if frame>=4 { assert_eq!(mem_sys::local_alloc_count(),0,"prepared second pages reuse warm bindings and storage"); }
        });
        assert_eq!(painter.draw_calls()-draws,if has_image { 2 } else { 1 });
        let pixels=ok(be::read_texture(&shown,(W*SCALE*4) as i64));
        assert_eq!(at(&pixels,20.0,20.0),[0,0,0,255]);
        assert_eq!(at(&pixels,50.0,20.0),[0,0,255,255]);
        assert_eq!(at(&pixels,20.0,50.0),if has_image { [0,0,255,255] } else { [255,0,0,255] });
        assert_eq!(at(&pixels,50.0,50.0),[0,255,0,255],"second-page colour glyphs ignore an unrelated image break");
    }
    assert!(painter.prepare_atlas(AtlasKind::Mask2,(3,3)).is_err());
    for texture in [&shown,&extra] { ok(be::destroy_texture(texture)); }
    drop(painter);
    finish(device,queue);
}

fn shared_second_atlas_activates_after_prepare_without_replacing_first_page() {
    let Some(device)=open() else { return };
    let queue=ok(be::create_queue(&device));
    let target=texture(&device,640,600,&[TextureUsage::RenderAttachment,TextureUsage::TextureCopySrc]);
    let mut ui=pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let mut renderer=shared_renderer(&device,&ui);
    assert!(matches!(renderer.atlas(pxui::AtlasKind::Mask2),Err(pxui::Error::State)));
    let first=renderer.atlas(pxui::AtlasKind::Mask).unwrap();
    let color=renderer.atlas(pxui::AtlasKind::Color).unwrap();
    assert_eq!((color.width,color.height,color.format),(1024,1024,pxui::Image::FORMAT_RGBA8));
    mem_sys::local_reset();
    let same=renderer.atlas(pxui::AtlasKind::Color).unwrap();
    assert_eq!(mem_sys::local_alloc_count(),0);
    assert_eq!((color.mtl_texture,color.vk_image_view),(same.mtl_texture,same.vk_image_view));
    let black=pxui::geom::Rgba::rgba(0,0,0,255);
    let mut theme = pxui::ThemeHandle::default();
    theme.set_color(pxui::theme::ColorToken(0), black);
    ui.set_theme(&theme).unwrap();
    let style=pxui::Label::BODY.size(600.0).color(pxui::theme::ColorToken(0));
    let mut first_pixels:Option<Vec<u8>>=None;
    let mut first_glyph=None;
    for frame in 1..=7 {
        mem_sys::local_reset();
        ui.frame(&pxui::FrameIn::new(320.0, 300.0).scale(2.0).time(frame as f64/60.0),&mut |ui| {
            let b=ui.node("page-growth",pxui::Node::DEFAULT.w(pxui::ui::Size::Px(320.0)).h(pxui::ui::Size::Px(300.0)));
            ui.canvas(&b,move |paint,_| { paint.text(pxui::Point::new(0.0, 0.0), style, 0.0, if frame==1 { "A" } else { "ABCDEF" }); });
        }).unwrap();
        let allocations=mem_sys::local_alloc_count();
        let glyphs:Vec<_>=ui.layers().flat_map(|l|l.instances.iter().copied()).collect();
        assert_eq!(glyphs.len(),if frame==1 { 1 } else { 6 });
        if frame==1 { first_glyph=Some(glyphs[0]); }
        let old=first_glyph.unwrap();
        assert_eq!((glyphs[0].rect,glyphs[0].aux,glyphs[0].flags),(old.rect,old.aux,old.flags),"page growth preserves retained UVs");
        assert_eq!(glyphs.iter().any(|g|g.flags & flags::mask::GLYPH_PAGE_2!=0),frame>1,"page-growth glyphs: {glyphs:?}");
        let draws=renderer.draw_calls();
        let mirror_bytes = ui.bytes().atlas;
        let draw_allocations=shared_app_frame(&queue,&target,&mut renderer,frame,frame-1);
        assert_eq!(ui.bytes().atlas, mirror_bytes, "upload must leave unused CPU atlas rows unallocated");
        assert_eq!(renderer.draw_calls()-draws,1);
        if frame>=4 { assert_eq!((allocations,draw_allocations),(0,0),"warm page-backed UI builds and draws allocate nothing"); }
        let native=renderer.atlas(pxui::AtlasKind::Mask).unwrap();
        assert_eq!((native.mtl_texture,native.vk_image_view),(first.mtl_texture,first.vk_image_view));
        if frame>1 {
            let second=renderer.atlas(pxui::AtlasKind::Mask2).unwrap();
            assert_eq!((second.width,second.height,second.format),(first.width,first.height,first.format));
            assert_ne!((second.mtl_texture,second.vk_image_view),(first.mtl_texture,first.vk_image_view));
        }
        let pixels=ok(be::read_texture(&target,640*4));
        if let Some(old)=&first_pixels {
            for (row,old) in pixels.chunks_exact(640*4).zip(old.chunks_exact(640*4)) {
                assert_eq!(&row[..500*4],&old[..500*4],"existing native glyph coverage is unchanged");
            }
        } else { first_pixels=Some(pixels); }
    }
    drop(renderer);
    ok(be::destroy_texture(&target));
    finish(device,queue);
}

fn shared_second_atlas_keeps_visible_glyphs_after_activation() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let target = texture(&device, 640, 600, &[TextureUsage::RenderAttachment, TextureUsage::TextureCopySrc]);
    let mut ui = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let mut renderer = shared_renderer(&device, &ui);
    let mut theme = pxui::ThemeHandle::default();
    let ink = pxui::theme::ColorToken(0);
    theme.set_color(ink, pxui::geom::Rgba::rgb(0, 0, 0));
    ui.set_theme(&theme).unwrap();
    let style = pxui::Label::BODY.size(600.0).color(ink);
    let mut second_pixel_count = None;
    for frame in 1..=6 {
        let text = if frame == 1 { "A" } else { "ABCDEF" };
        let input = pxui::FrameIn::new(320.0, 300.0).scale(2.0).time(frame as f64 / 60.0);
        mem_sys::local_reset();
        ui.frame(&input, &mut |ui| {
            let view = ui.view_of("title", &text, |ui| {
                let canvas = ui.node("text", pxui::Node::DEFAULT.w_px(320.0).h_px(300.0));
                ui.canvas(&canvas, move |paint, _| {
                    paint.text(pxui::Point::new(0.0, 0.0), style, 0.0, text);
                });
            });
            // Rasterize at full density so the second page is needed, then fit the text on screen.
            ui.set_view(&view, &pxui::ViewTransform::DEFAULT.about(0.125, [1.0, 0.0, 0.0, 1.0], (0.0, 0.0)));
        }).unwrap();
        let allocations = mem_sys::local_alloc_count();
        let second = ui.layers().flat_map(|layer| layer.instances.iter())
            .find(|glyph| glyph.kind == kind::MASK && glyph.flags & flags::mask::GLYPH_PAGE_2 != 0).copied();
        assert_eq!(second.is_some(), frame > 1);
        let draw_allocations = shared_app_frame(&queue, &target, &mut renderer, frame, frame - 1);
        if frame >= 4 {
            assert_eq!((allocations, draw_allocations), (0, 0));
            assert!(ui.repaint_at().is_none());
        }
        if let Some(glyph) = second {
            let pixels = ok(be::read_texture(&target, 640 * 4));
            let [x0, y0, x1, y1] = glyph.rect.map(|coord| (coord * 0.25).round() as usize);
            assert!(x0 < x1 && x1 <= 640 && y0 < y1 && y1 <= 600);
            let ink = pixels.chunks_exact(640 * 4).skip(y0).take(y1 - y0)
                .map(|row| row[x0 * 4..x1 * 4].chunks_exact(4).filter(|pixel| pixel[0] < 100).count())
                .sum::<usize>();
            assert!(ink > 0, "second-page glyph disappeared on frame {frame}");
            assert_eq!(ink, *second_pixel_count.get_or_insert(ink));
        }
    }
    drop(renderer);
    ok(be::destroy_texture(&target));
    finish(device, queue);
}

fn shared_system_preferences_change_native_pixels_without_warm_allocations() {
    let Some(device)=open() else { return };
    let queue=ok(be::create_queue(&device));
    let target=texture(&device,640,600,&[TextureUsage::RenderAttachment,TextureUsage::TextureCopySrc]);
    let mut ui=pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let light = pxui::ThemeHandle::parse("tokens.foreground = #ff0000").unwrap();
    let dark = pxui::ThemeHandle::parse("tokens.foreground = #0000ff").unwrap();
    let mut renderer=shared_renderer(&device,&ui);
    for frame in 1..=8 {
        let is_dark=frame%2==0;
        let appearance = if is_dark { pxui::Appearance::Dark } else { pxui::Appearance::Light };
        mem_sys::local_reset();
        ui.set_theme(if is_dark { &dark } else { &light }).unwrap();
        ui.frame(&pxui::FrameIn::new(320.0, 300.0).scale(2.0).time(frame as f64/60.0).reduced_motion(true).appearance(appearance),&mut |ui| {
            ui.id("appearance", |ui| { ui.column(pxui::Node::column().w_px(100.0).h_px(40.0), |ui| { ui.view_of("appearance", &1, |ui| {
                assert_eq!(ui.system_appearance(),appearance);
                assert!(ui.tokens().reduced_motion);
                ui.node("block",pxui::Node::DEFAULT.w(pxui::ui::Size::Px(80.0)).h(pxui::ui::Size::Px(24.0)).look(pxui::ui::Look::NONE.fill(ui.tokens().foreground)));
            }); }); });
        }).unwrap();
        if frame>=4 { assert_eq!(mem_sys::local_alloc_count(),0,"warm parsed theme selection and frame preferences allocate nothing"); }
        assert!(ui.repaint_at().is_none());
        let draws=renderer.draw_calls();
        let allocations=shared_app_frame(&queue,&target,&mut renderer,frame,frame-1);
        if frame>=4 { assert_eq!(allocations,0); }
        assert_eq!(renderer.draw_calls()-draws,1);
        let pixels=ok(be::read_texture(&target,640*4));
        let at=(24*640+40)*4;
        assert_eq!(&pixels[at..at+4],if is_dark { &[0,0,255,255] } else { &[255,0,0,255] },"appearance changes reach the native target immediately with reduced motion");
    }
    drop(renderer);
    ok(be::destroy_texture(&target));
    finish(device,queue);
}

fn shared_inline_spans_render_colors_background_and_rule() {
    let Some(device)=open() else { return };
    let queue=ok(be::create_queue(&device));
    let target=texture(&device,640,600,&[TextureUsage::RenderAttachment,TextureUsage::TextureCopySrc]);
    let mut ui=pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let style=pxui::Label::BODY.size(20.0).line_height(24.0);
    let span={ let mut record = pxui::TextSpan::new(3, 5); record.weight = 700; record.flags = pxui::TextSpan::COLOR|pxui::TextSpan::BACKGROUND|pxui::TextSpan::UNDERLINE; record.color = pxui::geom::Rgba::rgba(255,0,0,255); record.background = pxui::geom::Rgba::rgba(0,0,255,64); record.underline = pxui::geom::Rgba::rgba(0,255,0,255); record };
    let mut renderer=shared_renderer(&device,&ui);
    for frame in 1..=6 {
        ui.frame(&pxui::FrameIn::new(320.0, 300.0).scale(2.0).time(frame as f64/60.0),&mut |ui| {
            let b=ui.node("label",pxui::ui::Node::DEFAULT.w(pxui::ui::Size::Px(200.0)).h(pxui::ui::Size::Px(40.0)).look(pxui::ui::Look::NONE.text(pxui::geom::Rgba::rgba(0,0,0,255))));
            ui.text_spans(&b,"ab CD ef",style,&[span]).unwrap();
        }).unwrap();
        let rect=|color|ui.layers().find_map(|layer|layer.instances.iter().find(|i|i.kind==pxui_types::draw::kind::RECT && i.color==color).map(|i|i.rect)).expect("decoration instance");
        let background=rect([0,0,255,64]);
        let rule=rect([0,255,0,255]);
        let draws=renderer.draw_calls();
        let allocations=shared_app_frame(&queue,&target,&mut renderer,frame,frame-1);
        assert_eq!(renderer.draw_calls()-draws,1,"inline spans keep one instanced draw per layer");
        if frame>3 { assert_eq!(allocations,0,"warm inline span draws allocate nothing"); }
        let pixels=ok(be::read_texture(&target,640*4));
        let sample=|x:f32,y:f32|-> [u8;4] { let at=((y*2.0) as usize*640+(x*2.0) as usize)*4; pixels[at..at+4].try_into().unwrap() };
        let background_pixel=sample((background[0]+background[2])*0.5,background[1]+1.25);
        assert!(near(background_pixel,[171,104,185,255],2),"span background {background:?}: {background_pixel:?}");
        assert_eq!(sample((rule[0]+rule[2])*0.5,(rule[1]+rule[3])*0.5),[0,255,0,255],"rule colour is independent of glyph colour");
        assert!(pixels.chunks_exact(4).any(|p|p[0]>240 && p[1]<15 && p[2]<15),"native mask samples the span's red foreground");
    }
    drop(renderer);
    assert_eq!(ui.last_error(),"");
    ok(be::destroy_texture(&target));
    finish(device,queue);
}

fn shared_ellipsis_modes_native_pixels_and_warm_draw() {
    let Some(device)=open() else { return };
    let queue=ok(be::create_queue(&device));
    let target=texture(&device,640,320,&[TextureUsage::RenderAttachment,TextureUsage::TextureCopySrc]);
    let mut ui=pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let source="ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let spans=[{ let mut record = pxui::TextSpan::new(0, 1); record.flags = pxui::TextSpan::COLOR; record.color = pxui::geom::Rgba::rgba(255,0,0,255); record },
        { let mut record = pxui::TextSpan::new(25, 26); record.flags = pxui::TextSpan::COLOR; record.color = pxui::geom::Rgba::rgba(0,0,255,255); record }];
    let mut theme = pxui::ThemeHandle::default();
    theme.set_color(pxui::theme::ColorToken(0), pxui::geom::Rgba::rgba(0, 0, 0, 255));
    ui.set_theme(&theme).unwrap();
    let body=pxui::Label::BODY.size(20.0).color(pxui::theme::ColorToken(0));
    let modes=[body.ellipsis(),body.ellipsis_middle(),body.ellipsis_head()];
    let mut renderer=shared_renderer(&device,&ui);
    for frame in 1..=6 {
        ui.frame(&pxui::FrameIn::new(320.0, 160.0).scale(2.0).time(frame as f64/60.0),&mut |ui| {
            let b=ui.node("truncation",pxui::Node::DEFAULT.w(pxui::ui::Size::Px(320.0)).h(pxui::ui::Size::Px(160.0)));
            ui.canvas(&b,move |paint,_| {
                for (i,style) in modes.into_iter().enumerate() {
                    paint.text_spans(pxui::Point::new(10.0,10.0+i as f32*40.0),style,100.0,source,&spans).unwrap();
                }
            });
        }).unwrap();
        let draws=renderer.draw_calls();
        let allocations=shared_app_frame(&queue,&target,&mut renderer,frame,frame-1);
        assert_eq!(renderer.draw_calls()-draws,1,"mixed ellipsis modes stay in one instanced layer");
        if frame>3 { assert_eq!(allocations,0,"warm truncated glyph draws allocate nothing"); }
        let pixels=ok(be::read_texture(&target,640*4));
        for (i,expected) in [(true,false),(true,true),(false,true)].into_iter().enumerate() {
            let row=&pixels[i*80*640*4..(i+1)*80*640*4];
            let red=row.chunks_exact(4).any(|p|p[0]>240 && p[1]<15 && p[2]<15);
            let blue=row.chunks_exact(4).any(|p|p[2]>240 && p[0]<15 && p[1]<15);
            assert_eq!((red,blue),expected,"end/middle/head retain the correct original endpoints");
        }
        if frame==6 {
            let path=format!("{}/../../../fixtures/pxui_render/ellipsis_2x.png",env!("CARGO_MANIFEST_DIR"));
            if std::env::var("RAYS_UPDATE_FIXTURES").as_deref()==Ok("1") { std::fs::write(&path,png::encode(640,320,&pixels)).unwrap(); }
            let (w,h,expected)=png::decode(&std::fs::read(&path).expect("ellipsis golden"));
            assert_eq!((w,h),(640,320));
            assert!(pixels.iter().zip(&expected).all(|(a,b)|a.abs_diff(*b)<=2),"ellipsis native golden changed");
        }
    }
    drop(renderer);
    assert_eq!(ui.last_error(),"");
    ok(be::destroy_texture(&target));
    finish(device,queue);
}

#[cfg(target_os="macos")]
fn shared_system_fonts_render_scripts_emoji_and_zero_warm_allocations() {
    let Some(device)=open() else { return };
    let queue=ok(be::create_queue(&device));
    let target=texture(&device,640,300,&[TextureUsage::RenderAttachment,TextureUsage::TextureCopySrc]);
    let mut ui=pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    ui.text_service().enable_system_fonts().unwrap();
    let style=pxui::Label::BODY.size(24.0);
    let emoji=pxui::Label::BODY.size(24.0);
    let mut renderer=shared_renderer(&device,&ui);
    for frame in 1..=6 {
        mem_sys::local_reset();
        ui.frame(&pxui::FrameIn::new(320.0, 150.0).scale(2.0).time(frame as f64/60.0),&mut |ui| {
            let b=ui.node("native-fonts",pxui::Node::DEFAULT.w(pxui::ui::Size::Px(300.0)).h(pxui::ui::Size::Px(80.0)).look(pxui::ui::Look::NONE.text(pxui::geom::Rgba::rgba(0,0,0,255))));
            ui.text_spans(&b,"漢字 العربية",style,&[]).unwrap();
            ui.canvas(&b,move |paint,_| { paint.text(pxui::Point::new(10.0, 100.0), emoji, 100.0, "😀"); });
        }).unwrap();
        let build_allocations=mem_sys::local_alloc_count();
        let draws=renderer.draw_calls();
        let draw_allocations=shared_app_frame(&queue,&target,&mut renderer,frame,frame-1);
        assert_eq!(renderer.draw_calls()-draws,1,"native fallback keeps glyphs in the existing instanced layer");
        if frame>3 { assert_eq!((build_allocations,draw_allocations),(0,0),"warm fallback builds and draws allocate no Rust storage"); }
        let pixels=ok(be::read_texture(&target,640*4));
        assert!(pixels[..160*640*4].chunks_exact(4).any(|p|p[0]<20 && p[1]<20 && p[2]<20),"native script glyphs have actual mask coverage");
        assert!(pixels[200*640*4..].chunks_exact(4).any(|p|p[0]>180 && p[1]>120 && p[2]<80),"native emoji retains its yellow colour pixels");
    }
    drop(renderer);
    assert_eq!(ui.last_error(),"");
    ok(be::destroy_texture(&target));
    finish(device,queue);
}

fn shared_inline_ligature_color_preserves_native_coverage() {
    const FONT:&[u8]=include_bytes!("../../../../assets/fonts/NotoSansArabic.ttf");
    let Some(device)=open() else { return };
    let queue=ok(be::create_queue(&device));
    let target=texture(&device,640,600,&[TextureUsage::RenderAttachment,TextureUsage::TextureCopySrc]);
    let mut ui=pxui::Ui::new(&pxui::UiDesc::new(pxui::Platform::Apple).fonts(&[pxui::FontData(FONT)])).expect("pxui Ui");
    let style=pxui::Label::BODY.size(30.0).line_height(36.0);
    let span={ let mut record = pxui::TextSpan::new(2, 4); record.flags = pxui::TextSpan::COLOR; record.color = pxui::geom::Rgba::rgba(255,0,0,255); record };
    let mut renderer=shared_renderer(&device,&ui);
    let mut original:Option<Vec<u8>>=None;
    for frame in 1..=6 {
        let colored=frame%2==0;
        ui.frame(&pxui::FrameIn::new(320.0, 300.0).scale(2.0).time(frame as f64/60.0),&mut |ui| {
            let b=ui.node("ligature",pxui::ui::Node::DEFAULT.w(pxui::ui::Size::Px(200.0)).h(pxui::ui::Size::Px(60.0)).look(pxui::ui::Look::NONE.text(pxui::geom::Rgba::rgba(0,0,0,255))));
            ui.text_spans(&b,"لا",style,if colored { std::slice::from_ref(&span) } else { &[] }).unwrap();
        }).unwrap();
        let draws=renderer.draw_calls();
        let allocations=shared_app_frame(&queue,&target,&mut renderer,frame,frame-1);
        assert_eq!(renderer.draw_calls()-draws,1,"inline spans keep one instanced draw per layer");
        if frame>3 { assert_eq!(allocations,0,"warm clipped ligature draws allocate nothing"); }
        let pixels=ok(be::read_texture(&target,640*4));
        if let Some(original)=&original {
            assert!(pixels.chunks_exact(4).zip(original.chunks_exact(4)).all(|(a,b)|a[1].abs_diff(b[1])<=2 && a[2].abs_diff(b[2])<=2),"colour clipping must preserve the original native glyph coverage");
        }
        if colored { assert!(pixels.chunks_exact(4).any(|p|p[0]>240 && p[1]<15 && p[2]<15)); }
        if original.is_none() { original=Some(pixels); }
    }
    drop(renderer);
    assert_eq!(ui.last_error(),"");
    ok(be::destroy_texture(&target));
    finish(device,queue);
}

/// Two shared frames (the second retires the first and stages new glyphs), the readback of the first
/// frame's pixels, the submits the whole run made, and teardown in the given order with the second
/// frame's upload never retired by a later prepare.
fn shared_panel(owner_first: bool) -> Option<(Vec<u8>, u64)> {
    let device = open()?;
    let queue = ok(be::create_queue(&device));
    let target = texture(&device, 640, 600, &[TextureUsage::RenderAttachment, TextureUsage::TextureCopySrc]);
    let mut ui = shared_ui("Functional UI");
    let submits = be::submits();
    let mut renderer = shared_renderer(&device, &mut ui);
    shared_app_frame(&queue, &target, &mut renderer, 1, 0);
    let submits = be::submits() - submits;
    let pixels = ok(be::read_texture(&target, 640 * 4));
    shared_frame_ui(&mut ui, "Shared device");
    shared_app_frame(&queue, &target, &mut renderer, 2, 1);

    ok(be::destroy_texture(&target));
    ok(be::destroy_queue(&queue));
    if owner_first {
        ok(be::destroy_device(&device)); // the lease keeps the native owner alive until the renderer goes
        drop(renderer);
    } else {
        drop(renderer);
        ok(be::destroy_device(&device));
    }
    assert_eq!(ui.last_error(), "", "renderer teardown reported an error");
    Some((pixels, submits))
}

fn shared_device_matches_kit_panel() {
    let Some((pixels, _)) = shared_panel(false) else { return };
    let golden = format!("{}/../../../fixtures/pxui_core/kit_panel_2x.png", env!("CARGO_MANIFEST_DIR"));
    let (w, h, expected) = png::decode(&std::fs::read(&golden).expect("kit panel golden"));
    assert_eq!((w, h), (640, 600));
    assert_eq!(pixels.len(), expected.len());
    assert!(pixels.chunks_exact(4).zip(expected.chunks_exact(4)).all(|(a, b)| near(a.try_into().unwrap(), b.try_into().unwrap(), 2)),
        "shared-device rendering diverged from {golden}");
}

fn shared_no_submit() {
    // Renderer creation, prepare and draw add no submit: the one in the frame is the app's own commit.
    let Some((_, submits)) = shared_panel(false) else { return };
    assert_eq!(submits, 1, "the library copy submitted work of its own");
}

fn shared_teardown() {
    let Some((first, _)) = shared_panel(true) else { return };
    let Some((second, _)) = shared_panel(false) else { return };
    assert_eq!(first, second, "both device teardown orders render identically");
}

/// A shared frame whose layer asks for a backdrop blur: targets are prepared before recording;
/// the app ends its pass, the library records the blur and the app reopens the pass.
/// Those targets must be in the layout the frame reads them in when the app's buffer runs: the fatal
/// validation device fails the submit otherwise (UNASSIGNED-CoreValidation-DrawState-InvalidImageLayout).
fn shared_backdrop_blur() { shared_backdrop_blur_case(true, false, false); }
fn shared_large_blurred_layer_allocates_nothing() { shared_backdrop_blur_case(true, false, true); }
fn shared_backdrop_blur_requires_resize_without_leaking() { shared_backdrop_blur_case(false, false, false); }
fn shared_draw_callback_refuses_nested_renderer_resize() { shared_backdrop_blur_case(true, true, false); }

fn shared_backdrop_blur_case(prepared: bool, reenter: bool, large: bool) {
    use pxui::ui::{Look, Node, Size};
    let Some(device) = open() else { return };
    if be::capabilities(&device).cpu_device {
        eprintln!("RAYS_TEST_SKIP: backdrop blur (Vulkan): adopted render targets fail validation on CPU Vulkan (lavapipe)");
        return;
    }
    let queue = ok(be::create_queue(&device));
    let targets: [Texture; 3] = std::array::from_fn(|_| texture(&device,640,600,&[TextureUsage::RenderAttachment,TextureUsage::TextureCopySrc]));
    let mut host_targets: [be::PreparedRenderTarget; 3] = std::array::from_fn(|i| ok(be::prepare_render_target(&device, RenderTarget {
        colors: vec![ColorAttachment { texture:targets[i].clone(), resolve:None, load:Load::Load, store:Store::Store, clear:(0.0,0.0,0.0,0.0) }], depth:None,
    })));
    let sources: Vec<Texture>=(0..if large { 2 } else { 0 }).map(|_| texture(&device,1,1,&[TextureUsage::TextureBinding,TextureUsage::TextureCopyDst])).collect();
    let images: Vec<pxui_types::Image>=sources.iter().map(|source| {
        ok(be::write_texture(source,None,Origin { x:0,y:0,z:0 },Extent { width:1,height:1,depth:1 },4,&[0;4]));
        let native=ok(be::native_texture(source));
        { let mut record = pxui_types::Image::default(); record.vk_image_view = native.vk_image_view; record.mtl_texture = native.mtl_texture; record.width = 1; record.height = 1; record.format = native.format; record }
    }).collect();
    let mut host_commands: Option<be::Commands> = None;
    let mut ui = pxui::Ui::new(&pxui::UiDesc::new(pxui::Platform::Apple).fonts(&[pxui::FontData(include_bytes!("../../../../assets/fonts/DepartureMono-Regular.otf"))])).expect("pxui Ui");
    let glass = std::cell::Cell::new(None);
    let second = std::cell::Cell::new(None);
    let input = pxui::FrameIn::new(320.0, 300.0).scale(2.0).time(1.0 / 60.0);
    let build = |ui: &mut pxui::Ui| {
        ui.frame(&input, &mut |ui: &mut pxui::Ui| {
            glass.set(Some({ let enclosing = ui.node("glass", pxui::Node::column().w_px(160.0).h_px(80.0)); let mut view = enclosing; ui.within(&enclosing, &mut |ui| view = ui.view_of("glass", &1, |ui: &mut pxui::Ui| {
                let pane=ui.node("pane", Node::DEFAULT.w(Size::Px(160.0)).h(Size::Px(80.0)).look(Look::NONE.fill(pxui::geom::Rgba::rgba(0, 0, 0, 1))));
                if large {
                    let images=[images[0],images[1]];
                    ui.canvas(&pane,move |paint,rect| {
                        for i in 0..96 { paint.image(pxui::geom::Rect::new(rect.x+(i%16) as f32, rect.y+(i/16) as f32, 1.0, 1.0), &images[i%2], &pxui::ImageStyle::DEFAULT.fit(Fit::Fill)).unwrap(); }
                    });
                }
            })); view }));
            second.set(Some({ let enclosing = ui.node("second glass", pxui::Node::column().w_px(60.0).h_px(30.0)); let mut view = enclosing; ui.within(&enclosing, &mut |ui| view = ui.view_of("second glass", &1, |ui: &mut pxui::Ui| {
                ui.node("pane", Node::DEFAULT.w(Size::Px(60.0)).h(Size::Px(30.0)).look(Look::NONE.fill(pxui::geom::Rgba::rgba(0,0,0,1))));
            })); view }));
        }).expect("build blur view");
    };
    build(&mut ui);
    let mut renderer = shared_renderer(&device, &ui);
    let mut nested = reenter.then(|| shared_renderer(&device, &ui));
    if prepared { renderer.resize(640, 600).expect("prepare blur targets before recording"); }
    ui.set_view(&glass.get().unwrap(), &pxui::ViewTransform::DEFAULT.offset(80.0, 40.0));
    ui.set_view(&glass.get().unwrap(), &pxui::ViewTransform::DEFAULT.blur(8.0));
    ui.set_view(&glass.get().unwrap(), &pxui::ViewTransform::DEFAULT.saturation(0.9));
    ui.set_view(&second.get().unwrap(), &pxui::ViewTransform::DEFAULT.offset(220.0, 60.0));
    ui.set_view(&second.get().unwrap(), &pxui::ViewTransform::DEFAULT.blur(1.5));
    ui.set_view(&second.get().unwrap(), &pxui::ViewTransform::DEFAULT.saturation(0.9));
    build(&mut ui);
    ui.set_view(&glass.get().unwrap(), &pxui::ViewTransform::DEFAULT.offset(40.0, 20.0));
    build(&mut ui);
    build(&mut ui);
    if large { assert!(ui.layers().any(|layer|layer.breaks>64),"large blurred layer crosses the old stack limit"); }
    for frame in 1..=6 {
        let index=(frame as usize-1)%targets.len();
        let target=&targets[index];
        let clear=[[0.8,0.3,0.1],[0.1,0.7,0.3],[0.3,0.1,0.8]][index];
        // A Metal host reopens its pass through adopted commands. A Vulkan host that owns its queue records on with its own.
        let commands = match host_commands.take() {
            Some(kept) if cfg!(not(target_os="macos")) => { ok(be::rebegin_commands(&kept)); kept }
            kept => { host_commands=kept; ok(be::begin_commands(&queue)) }
        };
        let native=ok(be::native_commands(&commands));
        let native=be::NativeCommands { frame_serial:frame, ..native };
        ok(be::retire(&queue,frame-1));
        let adopted=match host_commands.take() {
            _ if cfg!(not(target_os="macos"))=>commands.clone(),
            Some(kept) if ok(be::readopt_commands(&kept,native))=>kept,
            _=>ok(be::adopt_commands(&queue,native)),
        };
        renderer.prepare(&public_commands(&commands), frame, frame - 1).expect("prepare blur frame");
        let colors = |load| RenderTarget { colors: vec![ColorAttachment { texture: target.clone(), resolve: None, load, store: Store::Store, clear: (clear[0], clear[1], clear[2], 1.0) }], depth: None };
        let first = ok(be::render_encoder(&commands, &colors(Load::Clear)));
        let pass_of = |encoder: &RenderEncoder| {
            let native = ok(be::native_pass(encoder));
            pxui_types::Pass { size: std::mem::size_of::<pxui_types::Pass>() as u32, vk_command_buffer: native.vk_command_buffer, mtl_render_encoder: native.mtl_render_encoder,
                width_px: native.width_px, height_px: native.height_px, scale: 2.0, mtl_command_buffer: public_commands(&commands).mtl_command_buffer, ..pxui_types::Pass::default() }
        };
        let mut open_pass = first.clone();
        let mut splits = 0;
        mem_sys::local_reset();
        ui.set_view(&glass.get().unwrap(), &pxui::ViewTransform::DEFAULT.about(if frame%2==0 { 1.0 } else { 0.8 }, [1.0,0.0,0.0,1.0], (80.0,40.0)));
        ui.set_view(&glass.get().unwrap(),&pxui::ViewTransform::DEFAULT.blur(if frame%2==0 { 8.0 } else { 0.5 }));
        let layers = ui.layers().count();
        for layer in 0..layers as u32 {
            let pass = pass_of(&open_pass);
            let mut reopened = None;
            let result = renderer.draw_layer(&pass, layer, &mut |record| {
                splits += 1;
                if let Some(nested) = &mut nested {
                    assert_eq!(nested.resize(640, 600), Err(pxui::Error::State), "a draw callback cannot enter another renderer on the same UI");
                }
                ok(be::end_render(reopened.as_ref().unwrap_or(&open_pass)));
                let native = ok(be::native_texture(&target));
                record(&{ let mut record = pxui_types::Image::default(); record.vk_image_view = native.vk_image_view; record.mtl_texture = native.mtl_texture; record.width = native.width; record.height = native.height; record.format = native.format; record })?;
                let next = ok(be::render_prepared(&adopted, &mut host_targets[index]));
                let next_pass = pass_of(&next);
                reopened = Some(next);
                Ok(next_pass)
            });
            if !prepared && result.is_err() {
                assert_eq!(result, Err(pxui::Error::Gpu));
                assert!(ui.last_error().contains("prepare blur targets before recording"));
                ok(be::abandon(&commands));
                drop(renderer);
                assert!(ui.last_error().contains("prepare blur targets before recording"), "renderer teardown must not report leaked GPU children: {}", ui.last_error());
                drop(host_targets);
                drop(adopted);
                drop(host_commands);
                for target in &targets { ok(be::destroy_texture(target)); }
                ok(be::destroy_queue(&queue));
                ok(be::destroy_device(&device));
                return;
            }
            result.unwrap_or_else(|code| panic!("draw the blurred layer: {code}: {}", ui.last_error()));
            if let Some(next) = reopened { open_pass = next; }
            ok(be::invalidate_state(&open_pass));
        }
        let total = mem_sys::local_alloc_count();
        if frame > 3 && !reenter { assert_eq!(total, 0, "warm blurred layers, including the host split, must allocate nothing"); }
        assert!(prepared, "an unprepared blur must fail before recording its passes");
        assert_eq!(splits, 2, "each blurred view splits the app pass once");
        ok(be::end_render(&open_pass));
        if cfg!(target_os="macos") { be::settle_commands(&adopted); }
        host_commands=Some(adopted);
        let submitted = ok(be::commit(&commands));
        ok(be::complete_through(&queue, submitted.epoch));
        let pixels = ok(be::read_texture(&target, 640 * 4));
        let gray=clear[0]*0.2126+clear[1]*0.7152+clear[2]*0.0722;
        let expected=clear.map(|c| ((gray+(c-gray)*0.9)*254.0).round() as u8);
        for (x,y) in [(160,100),(500,320)] {
            let inside: [u8;4]=pixels[(y*640+x)*4..][..4].try_into().unwrap();
            assert!(near(inside,[expected[0],expected[1],expected[2],255],2), "rotating target {index}: {inside:?}, expected {expected:?}");
        }
        if reenter {
            assert!(ui.last_error().contains("owner only outside a frame"));
            build(&mut ui);
        }
    }
    drop(host_targets);
    drop(host_commands);
    for target in &targets { ok(be::destroy_texture(target)); }
    ok(be::destroy_queue(&queue));
    drop(renderer);
    drop(nested);
    for source in &sources { ok(be::destroy_texture(source)); }
    ok(be::destroy_device(&device));
    assert_eq!(ui.last_error(), "", "renderer teardown reported an error");
}

fn shared_resize_validation() {
    let Some(device) = open() else { return };
    let mut ui = shared_ui("Resize");
    let mut renderer = shared_renderer(&device, &ui);
    assert_eq!(renderer.resize(0, 600), Err(pxui::Error::InvalidInput));
    assert_eq!(renderer.resize(640, 0), Err(pxui::Error::InvalidInput));
    assert!(ui.last_error().contains("nonzero"));
    assert_eq!(renderer.resize(u32::MAX, 600), Err(pxui::Error::InvalidInput), "above the device texture limit");
    assert_eq!(renderer.resize(640, 1 << 20), Err(pxui::Error::InvalidInput), "above the device texture limit");
    assert!(ui.last_error().contains("maximum texture"));
    renderer.resize(640, 600).expect("valid resize");
    mem_sys::local_reset();
    renderer.resize(640, 600).expect("unchanged resize");
    assert_eq!(mem_sys::local_alloc_count(), 0, "same dimensions reuse prepared targets");
    ui.frame(&pxui::FrameIn::new(320.0, 300.0), &mut |ui| {
        assert_eq!(renderer.resize(800, 600), Err(pxui::Error::State), "resizing in a UI frame is refused");
        assert!(ui.last_error().contains("owner only outside a frame"));
    }).expect("frame after resize");
    drop(renderer);
    ok(be::destroy_device(&device));
}

/// The macOS host supplies a BGRA target; ordinary OGPU texture creation intentionally stays RGBA.
#[cfg(target_os="macos")]
fn shared_backdrop_blur_bgra() {
    use metal_sys::{native as m,registry as r};
    let Some(device)=open() else { return };
    let queue=ok(be::create_queue(&device));
    let raw_device=m::default_device().unwrap();
    assert_eq!(raw_device.object_ptr(m::KIND_DEVICE).unwrap(),ok(be::native(&device)).mtl_device);
    let raw_queue=r::command_queue_create(&raw_device).unwrap();
    let caps=be::capabilities(&device);
    let profile=ogpu_core::validation::TextureProfile::descriptor_2d(TextureFormat::Bgra8Unorm,640,600,
        ogpu_core::validation::StorageMode::Shared,vec![TextureUsage::RenderAttachment,TextureUsage::TextureBinding,TextureUsage::TextureCopySrc],None);
    let admitted=ok(ogpu_core::validation::admit_texture(&caps,profile));
    let texture=m::create_texture(&raw_device,&admitted).unwrap();
    let descriptor=m::descriptors::create_render_pass().unwrap();
    m::descriptors::set_render_pass_sizes(&descriptor,&admitted).unwrap();
    let clear=ok(ogpu_core::render_pass::admit_clear_color([0.8,0.3,0.1,1.0]));
    m::descriptors::set_render_pass_attachments(&descriptor,&texture,None,None,&clear).unwrap();
    let actions=|load| ok(ogpu_core::render_pass::admit_actions(ogpu_core::render_pass::Actions {
        color_load:load,color_store:ogpu_core::render_pass::AttachmentStore::Store,
        depth_load:Load::Clear,depth_store:ogpu_core::render_pass::AttachmentStore::Store,clear_depth:1.0,
        stencil_load:Load::Clear,stencil_store:ogpu_core::render_pass::AttachmentStore::Store,clear_stencil:0,
    }));
    let mut ui=pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let glass=std::cell::Cell::new(None);
    let mut build=|ui: &mut pxui::Ui| {
        glass.set(Some({ let enclosing = ui.node("BGRA glass", pxui::Node::column().w_px(160.0).h_px(80.0)); let mut view = enclosing; ui.within(&enclosing, &mut |ui| view = ui.view_of("BGRA glass", &1, |ui| {
            ui.node("pane",pxui::ui::Node::DEFAULT.w(pxui::ui::Size::Px(160.0)).h(pxui::ui::Size::Px(80.0)).look(pxui::ui::Look::NONE.fill(pxui::geom::Rgba::rgba(0,0,0,1))));
        })); view }));
    };
    let input=pxui::FrameIn::new(320.0, 300.0).scale(2.0);
    ui.frame(&input,&mut build).unwrap();
    ui.set_view(&glass.get().unwrap(),&pxui::ViewTransform::DEFAULT.blur(8.0));
    ui.set_view(&glass.get().unwrap(),&pxui::ViewTransform::DEFAULT.saturation(0.9));
    ui.frame(&input,&mut build).unwrap();
    let native=ok(be::native_leased(&device));
    let mut renderer=pxui::Renderer::new(&ui,pxui_types::Gpu { backend:native.backend,mtl_device:native.mtl_device,
        queue:raw_queue.object_ptr(m::KIND_COMMAND_QUEUE).unwrap(),owner_token:native.owner_token,release_owner:native.release_owner,..Default::default() },pxui::TargetDesc { format:2,samples:1 }).unwrap();
    renderer.resize(640,600).unwrap();
    let mut encoder=None;
    for frame in 1..=4 {
        let commands=r::command_buffer_create(&raw_queue).unwrap();
        let pointer=commands.object_ptr(m::KIND_COMMAND_BUFFER).unwrap();
        renderer.prepare(&pxui_types::Commands { mtl_command_buffer:pointer,..Default::default() },frame,frame-1).unwrap();
        m::descriptors::set_render_pass_actions(&descriptor,&actions(Load::Clear)).unwrap();
        if let Some(encoder)=&encoder { m::pipeline::restart_render_encoder(&commands,&descriptor,encoder).unwrap(); }
        else { encoder=Some(r::command_buffer_render_encoder_from_pass(&commands,&descriptor).unwrap()); }
        let encoder=encoder.as_ref().unwrap();
        let pass=|| pxui_types::Pass { mtl_command_buffer:pointer,mtl_render_encoder:encoder.object_ptr(m::KIND_RENDER_ENCODER).unwrap(),width_px:640,height_px:600,scale:2.0,..Default::default() };
        mem_sys::local_reset();
        for layer in 0..ui.layers().count() as u32 {
            renderer.draw_layer(&pass(),layer,&mut |record| {
                r::render_encoder_end(encoder).unwrap();
                record(&{ let mut record = pxui_types::Image::default(); record.mtl_texture = texture.object_ptr(m::KIND_TEXTURE).unwrap(); record.width = 640; record.height = 600; record.format = 2; record })?;
                m::descriptors::set_render_pass_actions(&descriptor,&actions(Load::Load)).unwrap();
                m::pipeline::restart_render_encoder(&commands,&descriptor,encoder).unwrap();
                Ok(pass())
            }).unwrap_or_else(|code| panic!("native BGRA draw: {code}: {}",ui.last_error()));
        }
        if frame>1 { assert_eq!(mem_sys::local_alloc_count(),0,"native BGRA blur draw allocates nothing when warm"); }
        r::render_encoder_end(encoder).unwrap();
        r::command_buffer_commit(&commands).unwrap();
        m::wait_command_buffer(&commands).unwrap();
        assert!(m::command_buffer_error(&commands).unwrap().is_none(),"native BGRA frame failed on the GPU");
    }
    let pixels=m::read_texture_bytes(&texture,640*600*4,640*4,640*600*4,(0,0,0,640,600,1),0,0).unwrap();
    let pixel=&pixels[(40*640+40)*4..][..4];
    assert!(near([pixel[2],pixel[1],pixel[0],pixel[3]],[194,79,33,255],2),"BGRA saturation/composite: {pixel:?}");
    drop(renderer);
    assert_eq!(ui.last_error(),"");
    drop((encoder,descriptor,texture,raw_queue,raw_device));
    metal_sys::drain_releases().unwrap();
    finish(device,queue);
}

fn shared_foreign_image_wrappers_retire_without_leaking_or_destroying_the_source() {
    let Some(device)=open() else { return };
    let queue=ok(be::create_queue(&device));
    let target=texture(&device,640,600,&[TextureUsage::RenderAttachment,TextureUsage::TextureCopySrc]);
    let source=texture(&device,16,16,&[TextureUsage::TextureBinding,TextureUsage::TextureCopySrc,TextureUsage::TextureCopyDst]);
    let red=RED.repeat(16*16);
    ok(be::write_texture(&source,None,Origin { x:0,y:0,z:0 },Extent { width:16,height:16,depth:1 },64,&red));
    let native=ok(be::native_texture(&source));
    let image={ let mut record = pxui_types::Image::default(); record.vk_image_view = native.vk_image_view; record.mtl_texture = native.mtl_texture; record.width = native.width; record.height = native.height; record.format = native.format; record };
    let mut ui=pxui::Ui::new(&pxui::UiDesc::DEFAULT).expect("UI");
    let mut renderer=shared_renderer(&device,&ui);
    for frame in 1..=9 {
        ui.frame(&pxui::FrameIn::new(320.0, 300.0).scale(2.0).time(frame as f64/60.0),&mut |ui| {
            if frame<=4 { ui.image("photo","photo",&image,&pxui::ImageStyle::DEFAULT.fit(Fit::Fill).w_px(64.0).h_px(48.0)).unwrap(); }
        }).expect("image frame");
        shared_app_frame(&queue,&target,&mut renderer,frame,frame-1);
        if frame<=4 {
            let pixels=ok(be::read_texture(&target,640*4));
            assert_eq!(&pixels[(20*640+20)*4..][..4],RED);
        }
    }
    drop(renderer);
    assert_eq!(ui.last_error(),"","cached wrappers must retire without leaked device children");
    assert_eq!(ok(be::read_texture(&source,64)),red,"destroying wrappers must leave the host texture alive");
    for texture in [&source,&target] { ok(be::destroy_texture(texture)); }
    finish(device,queue);
}

fn shared_large_image_layer_allocates_nothing() {
    let Some(device)=open() else { return };
    let queue=ok(be::create_queue(&device));
    let target=texture(&device,640,600,&[TextureUsage::RenderAttachment,TextureUsage::TextureCopySrc]);
    let sources: [Texture;2]=std::array::from_fn(|_| texture(&device,1,1,&[TextureUsage::TextureBinding,TextureUsage::TextureCopyDst]));
    let images: [pxui_types::Image;2]=std::array::from_fn(|i| {
        ok(be::write_texture(&sources[i],None,Origin { x:0,y:0,z:0 },Extent { width:1,height:1,depth:1 },4,&[RED,BLUE][i]));
        let native=ok(be::native_texture(&sources[i]));
        { let mut record = pxui_types::Image::default(); record.vk_image_view = native.vk_image_view; record.mtl_texture = native.mtl_texture; record.width = 1; record.height = 1; record.format = native.format; record }
    });
    let mut ui=pxui::Ui::new(&pxui::UiDesc::DEFAULT).expect("UI");
    let mut renderer=shared_renderer(&device,&ui);
    #[cfg(target_os="macos")]
    let mut cpu_ns=0;
    for (index,count) in [65,128,96,128,65,64,96].into_iter().chain([128;20]).enumerate() {
        let frame=index as u64+1;
        ui.frame(&pxui::FrameIn::new(320.0, 300.0).scale(2.0).time(frame as f64/60.0),&mut |ui| {
            let bounds=ui.node("images",pxui::ui::Node::DEFAULT.w(pxui::ui::Size::Px(64.0)).h(pxui::ui::Size::Px(256.0)));
            ui.canvas(&bounds,move |paint,rect| {
                for i in 0..count { paint.image(pxui::geom::Rect::new(rect.x, rect.y+i as f32*2.0, 64.0, 2.0), &images[i%2], &pxui::ImageStyle::DEFAULT.fit(Fit::Fill)).unwrap(); }
            });
        }).expect("image layer");
        assert!(ui.layers().any(|layer|layer.breaks==count),"exercise every boundary across growth/shrink and the old stack limit");
        let commands=ok(be::begin_commands(&queue));
        renderer.prepare(&public_commands(&commands),frame,frame-1).expect("prepare");
        let encoder=ok(be::render_encoder(&commands,&RenderTarget { colors:vec![ColorAttachment {
            texture:target.clone(),resolve:None,load:Load::Clear,store:Store::Store,clear:(0.0,0.0,0.0,1.0),
        }],depth:None }));
        let native=ok(be::native_pass(&encoder));
        let pass=pxui_types::Pass { vk_command_buffer:native.vk_command_buffer,mtl_render_encoder:native.mtl_render_encoder,
            mtl_command_buffer:public_commands(&commands).mtl_command_buffer,width_px:640,height_px:600,scale:2.0,..Default::default() };
        let before=renderer.draw_calls();
        #[cfg(target_os="macos")]
        let started=mem_sys::profile::thread_cpu_time_ns().expect("thread clock");
        mem_sys::local_reset();
        renderer.draw(&pass).expect("draw large image layer");
        let allocations=mem_sys::local_alloc_count();
        #[cfg(target_os="macos")]
        if index>=7 { cpu_ns+=mem_sys::profile::thread_cpu_time_ns().expect("thread clock")-started; }
        if frame>3 { assert_eq!(allocations,0,"warm large image layers must allocate nothing"); }
        assert_eq!(renderer.draw_calls()-before,count as u64,"one draw for each alternating texture segment");
        ok(be::invalidate_state(&encoder));
        ok(be::end_render(&encoder));
        let submitted=ok(be::commit(&commands));
        ok(be::complete_through(&queue,submitted.epoch));
        let pixels=ok(be::read_texture(&target,640*4));
        for i in 0..count {
            assert_eq!(&pixels[((i*4+1)*640+20)*4..][..4],[RED,BLUE][i%2],"image {i} keeps its texture");
        }
    }
    #[cfg(target_os="macos")]
    println!("retained image segments: count=128 samples=20 mean_draw_cpu_us={:.2}",cpu_ns as f64/20_000.0);
    drop(renderer);
    assert_eq!(ui.last_error(),"","scratch storage must not retain device children");
    for source in &sources { ok(be::destroy_texture(source)); }
    ok(be::destroy_texture(&target));
    finish(device,queue);
}

/// `prepare` refuses serials that do not increase and more frames in flight than the painter's ring holds,
/// before it records anything; the frames it accepted still render and tear down.
fn shared_frame_serials() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let target = texture(&device, 640, 600, &[TextureUsage::RenderAttachment, TextureUsage::TextureCopySrc]);
    let mut ui = shared_ui("Functional UI");
    let mut renderer = shared_renderer(&device, &mut ui);
    let frames = pxui_render::FRAMES as u64;
    shared_app_frame(&queue, &target, &mut renderer, 1, 0);
    let commands = ok(be::begin_commands(&queue));
    let native = public_commands(&commands);
    assert_eq!(renderer.prepare(&native, 1, 0), Err(pxui::Error::InvalidInput), "a repeated frame serial");
    assert_eq!(renderer.prepare(&native, 2 + frames, 1), Err(pxui::Error::InvalidInput), "frame - completed > FRAMES");
    assert_eq!(renderer.prepare(&native, 2, 2), Err(pxui::Error::InvalidInput), "completed must precede the frame");
    ok(be::abandon(&commands));
    // the ring's limit itself: frame n with frame n - FRAMES the last one done
    shared_app_frame(&queue, &target, &mut renderer, 1 + frames, 1);
    let commands = ok(be::begin_commands(&queue));
    assert_eq!(renderer.prepare(&public_commands(&commands), 2 + frames, 0), Err(pxui::Error::InvalidInput), "completed went back");
    ok(be::abandon(&commands));
    drop(renderer);
    assert!(ui.last_error().contains("completed"), "the refusal is the last error: {}", ui.last_error());
    ok(be::destroy_texture(&target));
    ok(be::destroy_queue(&queue));
    ok(be::destroy_device(&device));
}

/// A panel of `rows` labels and a caption: frames of different sizes, so each build moves the layer's instance count.
fn rows_ui(ui: &mut pxui::Ui, rows: usize, caption: &str) {
    let input = pxui::FrameIn::new(320.0, 300.0).scale(2.0).time(1.0 / 60.0);
    ui.frame(&input, &mut |ui: &mut pxui::Ui| { ui.panel("panel", &pxui::Overlay::DEFAULT, &mut |ui: &mut pxui::Ui| {
        for row in 0..rows { ui.label(&format!("row {row} {caption}"), pxui_core::ui::Label::DEFAULT); }
        ui.button("button", "Quit", &pxui::Button::DEFAULT).clicked;
    }); }).expect("build a frame of rows");
}

/// Views of `rows` labels each, kept by revision: frames that move kept runs inside a layer.
fn views_ui(ui: &mut pxui::Ui, views: usize, rows: usize, revision: u64) {
    let input = pxui::FrameIn::new(320.0, 300.0).scale(2.0).time(1.0 / 60.0);
    ui.frame(&input, &mut |ui: &mut pxui::Ui| {
        for v in 0..views {
            let name = format!("view {v}");
            ui.id(v as i64, |ui| { ui.column(pxui::Node::column().w_px(300.0).h_px(20.0 * rows as f32), |ui| { ui.view_of(v as i64, &(revision + v as u64 % 2), |ui: &mut pxui::Ui| for row in 0..rows { ui.label(&format!("row {row} of {name}"), pxui_core::ui::Label::DEFAULT); }); }); });
        }
    }).expect("build a frame of views");
}

/// A host that skips a draw (an occluded or minimized window) builds several frames between two draws: the layers' dirty ranges
/// are those of every skipped frame, and they must still fit the instances the next draw uploads. Two or three builds before the
/// first draw, and a draw, two builds and a draw, each over frames that grow and shrink the layer.
fn shared_skipped_draws() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let target = texture(&device, 640, 600, &[TextureUsage::RenderAttachment, TextureUsage::TextureCopySrc]);
    let mut ui = pxui::Ui::new(&pxui::UiDesc::new(pxui::Platform::Apple).fonts(&[pxui::FontData(include_bytes!("../../../../assets/fonts/DepartureMono-Regular.otf"))])).expect("pxui Ui");
    // three builds, then the first draw
    rows_ui(&mut ui, 12, "a");
    rows_ui(&mut ui, 2, "b");
    rows_ui(&mut ui, 7, "c");
    let mut renderer = shared_renderer(&device, &ui);
    shared_app_frame(&queue, &target, &mut renderer, 1, 0);
    let first = ok(be::read_texture(&target, 640 * 4));
    // a draw, two builds that shrink then grow, a draw
    rows_ui(&mut ui, 1, "d");
    rows_ui(&mut ui, 14, "e");
    shared_app_frame(&queue, &target, &mut renderer, 2, 1);
    // the skipped frames' result is the last build's: the same build drawn at once looks the same
    let skipped = ok(be::read_texture(&target, 640 * 4));
    let mut fresh = pxui::Ui::new(&pxui::UiDesc::new(pxui::Platform::Apple).fonts(&[pxui::FontData(include_bytes!("../../../../assets/fonts/DepartureMono-Regular.otf"))])).expect("pxui Ui");
    rows_ui(&mut fresh, 14, "e");
    let mut fresh_renderer = shared_renderer(&device, &fresh);
    shared_app_frame(&queue, &target, &mut fresh_renderer, 1, 0);
    assert_eq!(skipped, ok(be::read_texture(&target, 640 * 4)), "frames built between two draws draw as the last one alone does");
    assert_ne!(first, skipped, "the frames differ");
    drop(fresh_renderer);
    drop(renderer);
    // kept views that come, go and move between draws
    let mut ui = pxui::Ui::new(&pxui::UiDesc::new(pxui::Platform::Apple).fonts(&[pxui::FontData(include_bytes!("../../../../assets/fonts/DepartureMono-Regular.otf"))])).expect("pxui Ui");
    views_ui(&mut ui, 4, 3, 1);
    views_ui(&mut ui, 1, 3, 1);
    views_ui(&mut ui, 5, 2, 2);
    let mut renderer = shared_renderer(&device, &ui);
    shared_app_frame(&queue, &target, &mut renderer, 1, 0);
    views_ui(&mut ui, 2, 6, 3);
    views_ui(&mut ui, 6, 1, 3);
    views_ui(&mut ui, 3, 4, 4);
    shared_app_frame(&queue, &target, &mut renderer, 2, 1);
    // a run of frames in which a seeded sequence builds one to three frames between draws
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = |n: u64| { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (seed >> 33) % n };
    let (mut serial, mut completed) = (2u64, 1u64);
    for _ in 0..300 {
        for _ in 0..1 + next(3) {
            if next(2) == 0 { views_ui(&mut ui, 1 + next(12) as usize, 1 + next(40) as usize, 1 + next(5)); } else { rows_ui(&mut ui, next(30) as usize, ["a", "b", "c"][next(3) as usize]); }
        }
        serial += 1;
        completed += 1;
        shared_app_frame(&queue, &target, &mut renderer, serial, completed);
    }
    drop(renderer);
    ok(be::destroy_texture(&target));
    ok(be::destroy_queue(&queue));
    ok(be::destroy_device(&device));
}

/// `popup`: none, or the popup's caption. The base is a label and a filled block, the popup an anchored node with text.
fn popup_ui(ui: &mut pxui::Ui, popup: Option<&str>, base: &str) {
    use pxui::{Node, Rgba, theme::Look, ui::Size};
    let input = pxui::FrameIn::new(320.0, 300.0).scale(2.0).time(1.0 / 60.0);
    ui.frame(&input, &mut |ui: &mut pxui::Ui| {
        ui.label(base, pxui_core::ui::Label::DEFAULT);
        let _ = ui.node("block", Node::DEFAULT.w(Size::Px(80.0)).h(Size::Px(40.0)).look(Look::NONE.fill(Rgba::rgba(30, 90, 200, 255).into())));
        if let Some(caption) = popup {
            let _ = ui.anchored("popup", pxui::Rect::new(20.0, 20.0, 40.0, 20.0), &pxui::Overlay::DEFAULT.w_px(120.0).h_px(30.0), &mut |ui: &mut pxui::Ui| {
                let n = ui.node("popup-body", Node::DEFAULT.w(Size::Px(120.0)).h(Size::Px(30.0)).look(Look::NONE.fill(Rgba::rgba(200, 40, 40, 255).into()).text(Rgba::rgba(255, 255, 255, 255).into())));
                let _ = ui.text(&n, caption);
            });
        }
    }).expect("build popup frame");
}

/// A host drawing every layer in order (`Renderer::draw`) draws a popup layer and the base in one call, and the pixels match a
/// host drawing each layer on its own (`Renderer::draw_layer`) through the popup opening, changing, closing and reopening, and
/// through a switch between the two ways of drawing on one renderer (the batch took the popup layer's content).
fn shared_in_order_draw_batches_a_popup_layer_with_the_base() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let target = texture(&device, 640, 600, &[TextureUsage::RenderAttachment, TextureUsage::TextureCopySrc]);
    let font = pxui::FontData(include_bytes!("../../../../assets/fonts/DepartureMono-Regular.otf"));
    let (mut batched, mut layered) = [0, 1].map(|_| pxui::Ui::new(&pxui::UiDesc::new(pxui::Platform::Apple).fonts(&[font])).expect("pxui Ui")).into();
    // (popup, base, drawn in order): "one" drawn alone, then "two" in a batch, then drawn alone again unchanged must not show "one"
    let steps: [(Option<&str>, &str, bool); 8] = [(None, "a", true), (Some("one"), "a", false), (Some("two"), "a", true), (Some("two"), "b", false),
        (None, "b", true), (Some("six"), "b", true), (Some("six"), "c", false), (Some("ten"), "c", true)];
    for (popup, base, _) in steps.iter().take(1) { popup_ui(&mut batched, *popup, base); popup_ui(&mut layered, *popup, base); }
    let (mut a, mut b) = (shared_renderer(&device, &batched), shared_renderer(&device, &layered));
    for (serial, &(popup, base, in_order)) in steps.iter().enumerate() {
        let serial = serial as u64 + 1;
        // anchored roots place against the last frame: build twice
        for _ in 0..2 { popup_ui(&mut batched, popup, base); popup_ui(&mut layered, popup, base); }
        let layers = batched.layer_count();
        assert_eq!(layers, if popup.is_some() { 2 } else { 1 }, "the popup is a layer of its own");
        let draws = a.draw_calls();
        if in_order { shared_app_frame(&queue, &target, &mut a, serial, serial - 1); } else { layered_app_frame(&queue, &target, &mut a, layers, serial); }
        if in_order { assert_eq!(a.draw_calls() - draws, 1, "the base and the popup are one draw call"); }
        let got = ok(be::read_texture(&target, 640 * 4));
        layered_app_frame(&queue, &target, &mut b, layers, serial);
        assert_eq!(got, ok(be::read_texture(&target, 640 * 4)), "step {serial}: batched layers draw as each layer drawn alone does");
    }
    drop((a, b));
    ok(be::destroy_texture(&target));
    ok(be::destroy_queue(&queue));
    ok(be::destroy_device(&device));
}

/// [`shared_app_frame`] drawing each of `layers` layers with its own `Renderer::draw_layer` call.
fn layered_app_frame(queue: &Queue, target: &Texture, renderer: &mut pxui::Renderer, layers: usize, frame: u64) {
    let commands = ok(be::begin_commands(queue));
    renderer.prepare(&public_commands(&commands), frame, frame - 1).expect("prepare layered frame");
    let encoder = ok(be::render_encoder(&commands, &RenderTarget { colors: vec![ColorAttachment {
        texture: target.clone(), resolve: None, load: Load::Clear, store: Store::Store, clear: (228.0 / 255.0, 139.0 / 255.0, 161.0 / 255.0, 1.0),
    }], depth: None }));
    let native_pass = ok(be::native_pass(&encoder));
    let pass = pxui_types::Pass { size: std::mem::size_of::<pxui_types::Pass>() as u32, vk_command_buffer: native_pass.vk_command_buffer,
        mtl_render_encoder: native_pass.mtl_render_encoder, width_px: native_pass.width_px, height_px: native_pass.height_px, scale: 2.0,
        mtl_command_buffer: public_commands(&commands).mtl_command_buffer, ..pxui_types::Pass::default() };
    for layer in 0..layers as u32 { renderer.draw_layer(&pass, layer, &mut |_| panic!("no blur")).expect("draw layer"); }
    ok(be::invalidate_state(&encoder));
    ok(be::end_render(&encoder));
    let submitted = ok(be::commit(&commands));
    ok(be::complete_through(queue, submitted.epoch));
}

fn shared_layer_borrows_survive_acknowledgment_and_publish_patches() {
    use pxui::{Node, Rgba, theme::Look};
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let target = texture(&device, 640, 600, &[TextureUsage::RenderAttachment, TextureUsage::TextureCopySrc]);
    let mut ui = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let mut node = None;
    let look = |red| Look::NONE.fill(Rgba::rgb(red, 60, 90));
    ui.frame(&pxui::FrameIn::new(320.0, 300.0).scale(2.0), &mut |ui| {
        node = Some(ui.node("block", Node::DEFAULT.w_px(80.0).h_px(24.0).look(look(1))));
    }).unwrap();
    let mut renderer = shared_renderer(&device, &ui);
    for serial in 1..=6 {
        if serial > 1 {
            let revision = ui.output().draw_revision;
            assert!(ui.patch_look(&node.unwrap(), &look(serial as u8)));
            assert_ne!(ui.output().draw_revision, revision);
        }
        let before = ui.output();
        let mut layers = ui.layers();
        let layer = ui.layer(0).expect("base layer");
        let dirty = (layer.dirty[0].start, layer.dirty[0].end);
        let instance = layer.instances[dirty.0 as usize];
        assert!(layer.instances.iter().any(|i| i.color == [serial as u8, 60, 90, 255]));
        assert_eq!(ui.layer(0).unwrap().dirty.as_ptr(), layer.dirty.as_ptr());
        assert_ne!(before.damage.has_damage, 0);
        shared_app_frame(&queue, &target, &mut renderer, serial, serial - 1);
        mem_sys::local_reset();
        assert_eq!(ui.output().damage.has_damage, 0);
        assert_eq!(ui.output().draw_revision, before.draw_revision);
        assert!(layers.next().unwrap().dirty.is_empty());
        assert!(ui.layer(0).unwrap().dirty.is_empty());
        assert_eq!((layer.dirty[0].start, layer.dirty[0].end), dirty);
        assert_eq!(layer.instances[dirty.0 as usize], instance);
        assert_eq!(mem_sys::local_alloc_count(), 0);
    }
    drop(renderer);
    ok(be::destroy_texture(&target));
    finish(device, queue);
}

fn shared_public_view_controls_keep_native_draws_and_instances() {
    use std::cell::Cell;
    use pxui_types::geom::{Rect, Rgba};
    let Some(device)=open() else { return };
    let queue=ok(be::create_queue(&device));
    let target=texture(&device,640,600,&[TextureUsage::RenderAttachment,TextureUsage::TextureCopySrc]);
    let mut ui=pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    ui.verify_views(false); // the test counts kept views' rebuilds; verification rebuilds them
    let mut renderer=shared_renderer(&device,&ui);
    let (outer,inner)=(Cell::new(None),Cell::new(None));
    let builds=Cell::new(0);
    let mut original=None;
    let background=[228,139,161,255];
    let faded=[235,104,121,255];
    let overlap=[240,78,91,255];
    for frame in 1..=12 {
        let scale=[1.0,2.0,0.0,-1.0][(frame as usize-1)%4];
        let clip=(frame%3==0).then_some(Rect::new(60.0,40.0,60.0,60.0));
        mem_sys::local_reset();
        ui.frame(&pxui::FrameIn::new(320.0, 300.0).scale(2.0).time(frame as f64/60.0),&mut |ui| {
            let outer_box = ui.node("outer", pxui::Node::column().w_px(100.0).h_px(80.0));
            ui.set_at(&outer_box,(40.0,30.0));
            let view={ let enclosing = outer_box; let mut view = enclosing; ui.within(&enclosing, &mut |ui| view = ui.view_of("outer", &1, |ui| {
                builds.set(builds.get()+1);
                inner.set(Some({ let enclosing = ui.node("inner", pxui::Node::column().w_px(100.0).h_px(80.0)); let mut view = enclosing; ui.within(&enclosing, &mut |ui| view = ui.view_of("inner", &1, |ui| {
                    for (key,rect) in [("base",Rect::new(0.0,0.0,100.0,80.0)),("overlap",Rect::new(20.0,20.0,40.0,20.0))] {
                        ui.node(key,{ let mut record = pxui::Node::DEFAULT.w(pxui::ui::Size::Px(rect.w)).h(pxui::ui::Size::Px(rect.h)).look(pxui::ui::Look::NONE.fill(Rgba::rgb(255,0,0))); record.at = Some((rect.x,rect.y)).into(); record });
                    }
                })); view }));
            })); view };
            outer.set(Some(view));
        }).unwrap();
        let view=outer.get().unwrap();
        ui.set_view(&view, &pxui::ViewTransform::DEFAULT.opacity(0.5));
        ui.set_view(&inner.get().unwrap(), &pxui::ViewTransform::DEFAULT.opacity(0.5));
        ui.set_view(&view, &pxui::ViewTransform::DEFAULT.scale(scale));
        ui.set_view(&view,&pxui::ViewTransform::DEFAULT.clip(clip));
        if frame>=5 { assert_eq!(mem_sys::local_alloc_count(),0,"warm public view updates keep their table storage"); }
        let instances=ui.layer(0).expect("base layer").instances;
        if let Some(original)=&original { assert_eq!(instances,original,"view controls preserve retained instances"); }
        else { original=Some(instances.to_vec()); }
        let draws=renderer.draw_calls();
        let allocations=shared_app_frame(&queue,&target,&mut renderer,frame,frame-1);
        assert_eq!(renderer.draw_calls()-draws,1);
        if frame>=5 { assert_eq!(allocations,0); }
        let pixels=ok(be::read_texture(&target,640*4));
        for p in [(70.0,60.0),(50.0,40.0),(20.0,20.0),(100.0,80.0),(150.0,100.0)] {
            let expected=if scale==0.0 || clip.is_some_and(|c|!c.contains(p)) { background } else {
                let local=((p.0-90.0)/scale+50.0,(p.1-70.0)/scale+40.0);
                if !Rect::new(0.0,0.0,100.0,80.0).contains(local) { background }
                else if Rect::new(20.0,20.0,40.0,20.0).contains(local) { overlap } else { faded }
            };
            let at=((p.1*2.0) as usize*640+(p.0*2.0) as usize)*4;
            let actual:[u8;4]=pixels[at..at+4].try_into().unwrap();
            assert!(near(actual,expected,1),"scale {scale}, clip {clip:?}, point {p:?}: {actual:?} != {expected:?}");
        }
    }
    assert_eq!(builds.get(),1,"table updates never rebuild retained views");
    drop(renderer);
    ok(be::destroy_texture(&target));
    finish(device,queue);
}

fn shared_view_changes_between_scissored_draws() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let target = target(&device);
    let mut ui = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let mut view = None;
    ui.frame(&pxui::FrameIn::new(W as f32, H as f32).scale(SCALE as f32), &mut |ui| {
        view = Some(ui.view_of("move", &1, |ui| {
            ui.node("red", pxui::Node::DEFAULT.w_px(16.0).h_px(16.0).look(
                pxui::theme::Look::NONE.fill(pxui::Rgba::rgb(RED[0], RED[1], RED[2])),
            ));
        }));
    }).unwrap();
    let view = view.unwrap();
    let mut renderer = shared_renderer(&device, &ui);
    let commands = ok(be::begin_commands(&queue));
    let native_commands = public_commands(&commands);
    renderer.prepare(&native_commands, 1, 0).unwrap();
    let encoder = ok(be::render_encoder(&commands, &RenderTarget { colors: vec![ColorAttachment {
        texture: target.clone(), resolve: None, load: Load::Clear, store: Store::Store,
        clear: (0.0, 0.0, 0.0, 1.0),
    }], depth: None }));
    let native = ok(be::native_pass(&encoder));
    let pass = pxui_types::Pass {
        mtl_command_buffer: native_commands.mtl_command_buffer, mtl_render_encoder: native.mtl_render_encoder,
        vk_command_buffer: native.vk_command_buffer, width_px: native.width_px, height_px: native.height_px,
        scale: SCALE as f32, ..pxui_types::Pass::default()
    };
    for x in [0, 24, 48] {
        if x == 48 { ui.set_view(&view, &pxui::ViewTransform::DEFAULT.offset(48.0, 0.0)); }
        let [x, y, w, h] = [x, 0, 24, 24].map(|v| v * SCALE);
        ok(be::set_scissor(&encoder, ogpu_core::render_pass::Rect {
            x: i64::from(x), y: i64::from(y), width: i64::from(w), height: i64::from(h),
        }));
        renderer.draw_damage(&pass, [x, y, w, h], &mut |_| panic!("no blur")).unwrap();
        ok(be::invalidate_state(&encoder));
    }
    ok(be::end_render(&encoder));
    let receipt = ok(be::commit(&commands));
    ok(be::complete_through(&queue, receipt.epoch));
    let pixels = ok(be::read_texture(&target, i64::from(W * SCALE * 4)));
    assert_eq!(at(&pixels, 4.0, 4.0), RED);
    assert_eq!(at(&pixels, 28.0, 4.0), [0, 0, 0, 255]);
    assert_eq!(at(&pixels, 52.0, 4.0), RED);
    drop(renderer);
    ok(be::destroy_texture(&target));
    finish(device, queue);
}

fn shared_damage_scissors_preserve_overlap_and_gaps() {
    let Some(device) = open() else { return };
    let queue = ok(be::create_queue(&device));
    let target = target(&device);
    let mut ui = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    ui.frame(&pxui::FrameIn::new(W as f32, H as f32).scale(SCALE as f32), &mut |ui| {
        ui.node("translucent", pxui::Node::DEFAULT.w_px(96.0).h_px(48.0).look(
            pxui::theme::Look::NONE.fill(pxui::Rgba::rgba(20, 60, 220, 128)).radius(8.0),
        ));
        let filler = ui.node("filler", pxui::Node::DEFAULT.w_px(1.0).h_px(1.0).at(0.0, 0.0));
        ui.canvas(&filler, |paint, _| {
            for x in 0..80 {
                paint.fill(pxui::Rect::new(x as f32, 72.0, 1.0, 1.0), pxui::Fill::new(pxui::Rgba::WHITE));
            }
        });
        ui.node("foreground", pxui::Node::DEFAULT.w_px(32.0).h_px(16.0).at(24.0, 8.0).look(
            pxui::theme::Look::NONE.fill(pxui::Rgba::rgba(20, 210, 60, 190)),
        ));
    }).unwrap();
    assert!(ui.layer(0).unwrap().instances.len() >= 82, "the two visible instances are separated by an off-damage run");
    let mut renderer = shared_renderer(&device, &ui);
    let stride = i64::from(W * SCALE * 4);
    shared_app_frame(&queue, &target, &mut renderer, 1, 0);
    let full = ok(be::read_texture(&target, stride));
    let rects = [[2, 2, 28, 24], [20, 10, 24, 16], [60, 4, 24, 24]]
        .map(|rect| rect.map(|value| value * SCALE));
    let clear = (228.0 / 255.0, 139.0 / 255.0, 161.0 / 255.0, 1.0);
    for frame in 2..=5 {
        let commands = ok(be::begin_commands(&queue));
        let handles = public_commands(&commands);
        renderer.prepare(&handles, frame, frame - 1).unwrap();
        let encoder = ok(be::render_encoder(&commands, &RenderTarget { colors: vec![ColorAttachment {
            texture: target.clone(), resolve: None, load: Load::Clear, store: Store::Store, clear,
        }], depth: None }));
        let native = ok(be::native_pass(&encoder));
        let pass = pxui_types::Pass {
            mtl_command_buffer: handles.mtl_command_buffer, mtl_render_encoder: native.mtl_render_encoder,
            vk_command_buffer: native.vk_command_buffer, width_px: native.width_px, height_px: native.height_px,
            scale: SCALE as f32, ..pxui_types::Pass::default()
        };
        let draws = renderer.draw_calls();
        mem_sys::local_reset();
        renderer.draw_damage_rects(&pass, &rects, &mut |_| panic!("no blur")).unwrap();
        if frame == 5 { assert_eq!(mem_sys::local_alloc_count(), 0); }
        assert_eq!(renderer.draw_calls() - draws, 3);
        ok(be::invalidate_state(&encoder));
        ok(be::end_render(&encoder));
        let receipt = ok(be::commit(&commands));
        ok(be::complete_through(&queue, receipt.epoch));
    }
    let partial = ok(be::read_texture(&target, stride));
    let mut differs_from_clear = false;
    for (i, pixel) in partial.chunks_exact(4).enumerate() {
        let (x, y) = (i as u32 % (W * SCALE), i as u32 / (W * SCALE));
        let damaged = rects.iter().any(|&[left, top, w, h]| x >= left && x < left+w && y >= top && y < top+h);
        let expected = if damaged { &full[i*4..i*4+4] } else { &[228, 139, 161, 255] };
        assert_eq!(pixel, expected, "pixel {x},{y}");
        differs_from_clear |= damaged && pixel != [228, 139, 161, 255];
    }
    assert!(differs_from_clear);
    drop(renderer);
    ok(be::destroy_texture(&target));
    finish(device, queue);
}

fn shared_public_measured_rows_render_settled_clipped_heights() {
    use std::cell::Cell;
    use pxui_types::geom::Rgba;
    let Some(device)=open() else { return };
    let queue=ok(be::create_queue(&device));
    let target=texture(&device,640,600,&[TextureUsage::RenderAttachment,TextureUsage::TextureCopySrc]);
    let mut ui=pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    let mut renderer=shared_renderer(&device,&ui);
    let list=Cell::new(None);
    let colors=[Rgba::rgb(255,0,0),Rgba::rgb(0,255,0),Rgba::rgb(0,0,255)];
    for frame in 1..=8 {
        let offset=if frame%2==0 { 100.0 } else { 0.0 };
        if let Some(list)=list.get() { ui.set_scroll_offset(&list,offset); }
        mem_sys::local_reset();
        let calls=Cell::new(0);
        ui.frame(&pxui::FrameIn::new(320.0, 300.0).scale(2.0).time(frame as f64/60.0),&mut |ui| {
            let bounds=ui.node("bounds",pxui::Node::DEFAULT.w(pxui::ui::Size::Px(100.0)).h(pxui::ui::Size::Px(200.0)));
            ui.within(&bounds,&mut |ui| {
                list.set(Some(ui.section_list("rows",&pxui::ui::SectionList::new(200).row_h(12.0).measured(),&|i| i as i64,&mut |ui,part,_| {
                    let pxui::ui::SectionPart::Row(i)=part else { return };
                    calls.set(calls.get()+1);
                    ui.node("row",pxui::Node::DEFAULT.w(pxui::ui::Size::Px(80.0)).h(pxui::ui::Size::Px(10.0+(i%3) as f32*10.0)).look(pxui::ui::Look::NONE.fill(colors[i%3])));
                }).handle));
            });
        }).unwrap();
        if frame>=5 { assert_eq!(mem_sys::local_alloc_count(),0,"warm measured row layout allocates nothing"); }
        assert!(calls.get()>0 && calls.get()<100,"only visible rows and overscan are built, including settle passes");
        let draws=renderer.draw_calls();
        let allocations=shared_app_frame(&queue,&target,&mut renderer,frame,frame-1);
        assert_eq!(renderer.draw_calls()-draws,1);
        if frame>=5 { assert_eq!(allocations,0); }
        let pixels=ok(be::read_texture(&target,640*4));
        for y in [5,15,25,35,55,65,95,125,155,195,205] {
            let expected=if y>=200 { [228,139,161,255] } else {
                let position=(y+offset as usize)%60;
                if position<10 { [255,0,0,255] } else if position<30 { [0,255,0,255] } else { [0,0,255,255] }
            };
            let at=(y*2*640+40)*4;
            assert_eq!(&pixels[at..at+4],&expected,"measured row at y={y}, offset={offset}");
        }
    }
    drop(renderer);
    ok(be::destroy_texture(&target));
    finish(device,queue);
}


fn shared_foreign_image_gallery_reuses_wrappers_and_releases_only_completed_images() {
    let Some(device)=open() else { return };
    let queue=ok(be::create_queue(&device));
    let target=texture(&device,128,64,&[TextureUsage::RenderAttachment,TextureUsage::TextureCopySrc]);
    let sources:Vec<_>=(0..128).map(|index| {
        let source=texture(&device,1,1,&[TextureUsage::TextureBinding,TextureUsage::TextureCopyDst]);
        ok(be::write_texture(&source,None,Origin{x:0,y:0,z:0},Extent{width:1,height:1,depth:1},4,&[RED,BLUE][index%2]));
        source
    }).collect();
    let images:[pxui_types::Image;128]=std::array::from_fn(|index| {
        let native=ok(be::native_texture(&sources[index]));
        { let mut record = pxui_types::Image::default(); record.vk_image_view = native.vk_image_view; record.mtl_texture = native.mtl_texture; record.width = 1; record.height = 1; record.format = native.format; record }
    });
    let mut ui=pxui::Ui::new(&pxui::UiDesc::DEFAULT).expect("UI");
    let mut renderer=shared_renderer(&device,&ui);
    assert_eq!(renderer.forget_image(&pxui_types::Image::default(),0),Err(pxui::Error::InvalidInput));
    for frame in 1..=24u64 {
        let start=((frame-1)%4) as usize*32;
        mem_sys::local_reset();
        ui.frame(&pxui::FrameIn::new(128.0, 64.0).time(frame as f64/60.0),&mut |ui| {
            let bounds=ui.node("gallery",pxui::ui::Node::DEFAULT.w(pxui::ui::Size::Px(128.0)).h(pxui::ui::Size::Px(64.0)));
            ui.canvas(&bounds,move |paint,rect| {
                for index in 0..32 { paint.image(pxui::geom::Rect::new(rect.x+(index%8) as f32*16.0, rect.y+(index/8) as f32*16.0, 16.0, 16.0), &images[start+index], &pxui::ImageStyle::DEFAULT.fit(Fit::Fill)).unwrap(); }
            });
        }).expect("gallery frame");
        let build_allocations=mem_sys::local_alloc_count();
        let commands=ok(be::begin_commands(&queue));
        renderer.prepare(&public_commands(&commands),frame,frame-1).expect("prepare");
        let encoder=ok(be::render_encoder(&commands,&RenderTarget{colors:vec![ColorAttachment{texture:target.clone(),resolve:None,load:Load::Clear,store:Store::Store,clear:(0.0,0.0,0.0,1.0)}],depth:None}));
        let native=ok(be::native_pass(&encoder));
        let pass=pxui_types::Pass{vk_command_buffer:native.vk_command_buffer,mtl_render_encoder:native.mtl_render_encoder,mtl_command_buffer:public_commands(&commands).mtl_command_buffer,width_px:128,height_px:64,scale:1.0,..Default::default()};
        let before=renderer.draw_calls();
        mem_sys::local_reset();
        renderer.draw(&pass).expect("draw gallery");
        if frame>8 { assert_eq!(build_allocations+mem_sys::local_alloc_count(),0,"revisiting 128 warmed images after more than three unused frames"); }
        assert_eq!(renderer.draw_calls()-before,32);
        ok(be::invalidate_state(&encoder)); ok(be::end_render(&encoder));
        let submitted=ok(be::commit(&commands)); ok(be::complete_through(&queue,submitted.epoch));
        let pixels=ok(be::read_texture(&target,128*4));
        for index in 0..32 {
            let pixel=((index/8*16+8)*128+(index%8*16+8))*4;
            assert_eq!(&pixels[pixel..pixel+4],[RED,BLUE][index%2],"image {index} of page {start}");
        }
    }
    assert_eq!(renderer.forget_image(&images[96],23),Err(pxui::Error::State),"an incomplete serial cannot release the last draw");
    for image in &images { renderer.forget_image(image,24).expect("release completed image without recording another frame"); renderer.forget_image(image,24).expect("idempotent release"); }
    assert_eq!(renderer.forget_image(&images[96],23),Err(pxui::Error::InvalidInput),"completion cannot regress");
    drop(renderer);
    for source in &sources { ok(be::destroy_texture(source)); }
    ok(be::destroy_texture(&target));
    finish(device,queue);
}

fn shared_fractional_fills_render_thin_bars_in_one_warm_draw() {
    let Some(device)=open() else { return };
    let queue=ok(be::create_queue(&device));
    for scale in [1u32,2] {
        let target=texture(&device,640*scale,32*scale,&[TextureUsage::RenderAttachment,TextureUsage::TextureCopySrc]);
        let mut ui=pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
        let mut renderer=shared_renderer(&device,&ui);
        for frame in 1..=12u64 {
            mem_sys::local_reset();
            ui.frame(&pxui::FrameIn::new(640.0, 32.0).scale(scale as f32).time(frame as f64/60.0),&mut |ui| {
                let node=ui.node("bars",pxui::ui::Node::DEFAULT.w(pxui::ui::Size::Px(640.0)).h(pxui::ui::Size::Px(32.0)));
                ui.canvas(&node,|paint,rect| {
                    for i in 0..200 { paint.fill(pxui::geom::Rect::new(rect.x+1.25+i as f32*3.0, rect.y+1.25, 0.5, 12.0), pxui::Fill::new(pxui::geom::Rgba::rgb(0, 255, 0)).fractional()); }
                });
            }).unwrap();
            let build_allocations=mem_sys::local_alloc_count();
            assert_eq!(ui.layers().map(|layer| layer.instances.len()).sum::<usize>(),200);
            let commands=ok(be::begin_commands(&queue));
            renderer.prepare(&public_commands(&commands),frame,frame-1).unwrap();
            let encoder=ok(be::render_encoder(&commands,&RenderTarget{colors:vec![ColorAttachment{texture:target.clone(),resolve:None,load:Load::Clear,store:Store::Store,clear:(0.0,0.0,0.0,1.0)}],depth:None}));
            let native=ok(be::native_pass(&encoder));
            let pass=pxui_types::Pass{vk_command_buffer:native.vk_command_buffer,mtl_render_encoder:native.mtl_render_encoder,mtl_command_buffer:public_commands(&commands).mtl_command_buffer,width_px:640*scale,height_px:32*scale,scale:scale as f32,..Default::default()};
            let before=renderer.draw_calls();
            mem_sys::local_reset();
            renderer.draw(&pass).unwrap();
            if frame>3 { assert_eq!(build_allocations+mem_sys::local_alloc_count(),0,"warm fractional bars at {scale}x"); }
            assert_eq!(renderer.draw_calls()-before,1);
            ok(be::invalidate_state(&encoder)); ok(be::end_render(&encoder));
            let submitted=ok(be::commit(&commands)); ok(be::complete_through(&queue,submitted.epoch));
        }
        let pixels=ok(be::read_texture(&target,(640*scale*4).into()));
        for i in 0..200 {
            let x=(1+i*3)*scale;
            let at=((8*scale)*(640*scale)+x) as usize*4;
            assert_eq!([pixels[at],pixels[at+2],pixels[at+3]],[0,0,255]);
            let expected=128;
            assert!((pixels[at+1] as i32-expected).abs()<=1,"bar {i} at {scale}x: {}",pixels[at+1]);
            let energy:i32=(0..scale).map(|dx| pixels[at+dx as usize*4+1] as i32).sum();
            assert!((energy-(127.5*scale as f32).round() as i32).abs()<=2,"subpixel fill weight at {scale}x");
        }
        drop(renderer);
        ok(be::destroy_texture(&target));
    }
    finish(device,queue);
}

fn shared_section_list_pins_native_pixels_without_gutters_or_warm_allocations() {
    let Some(device)=open() else {return};
    let queue=ok(be::create_queue(&device));
    mem_sys::set_peer(pxui::library_counter);
    for (scale,measured) in [(1u32,false),(2,false),(1,true),(2,true)] {
        let target=texture(&device,320*scale,240*scale,&[TextureUsage::RenderAttachment,TextureUsage::TextureCopySrc]);
        let mut ui=pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
        let mut renderer=shared_renderer(&device,&ui);
        let mut body=None;
        let mut frame=0;
        for round in 0..6 {
            for offset in [90.0,105.0] {
                if let Some(body)=body {ui.set_scroll_offset(&body,offset);}
                frame+=1;
                mem_sys::local_reset();
                ui.frame(&pxui::FrameIn::new(320.0, 240.0).scale(scale as f32).time(frame as f64/60.0),&mut |ui| {
                    let section=pxui::ui::SectionList::new(10_000).row_h(20.0).lead(100.0).header(30.0).trail(40.0).overlay_scrollbar();
                    let build=|ui:&mut pxui::Ui,part| {
                        // the trailer stays empty, as before it reached the builder
                        let (r,g,b)=match part {pxui::ui::SectionPart::Trailing=>return,pxui::ui::SectionPart::Leading=>(255,0,0),pxui::ui::SectionPart::Header=>(255,255,255),pxui::ui::SectionPart::Row(_)=>(0,0,255)};
                        let mut paint=|ui:&mut pxui::Ui| {ui.node("paint",pxui::ui::Node::DEFAULT.w(pxui::ui::Size::Grow).h(pxui::ui::Size::Px(if part==pxui::ui::SectionPart::Leading {100.0} else if part==pxui::ui::SectionPart::Header {30.0} else if measured && matches!(part,pxui::ui::SectionPart::Row(index) if index%2==0) {40.0} else {20.0})).look(pxui::ui::Look::NONE.fill(pxui::geom::Rgba::rgb(r, g, b))));};
                        if part==pxui::ui::SectionPart::Leading {{ let enclosing = ui.node("heading-cache", pxui::Node::column()); let mut view = enclosing; ui.within(&enclosing, &mut |ui| view = ui.view_of("heading-cache", &0, &mut paint)); view };} else {paint(ui);}
                    };
                    body=Some(if measured {ui.section_list("section",&section.measured(),&|i| i as i64,&mut |ui,part,_| build(ui,part)).handle} else {ui.section_list("section",&section,&|i| i as i64,&mut |ui,part,_| build(ui,part)).handle});
                }).unwrap();
                let build_allocations=mem_sys::local_alloc_count();
                let commands=ok(be::begin_commands(&queue));
                renderer.prepare(&public_commands(&commands),frame,frame-1).unwrap();
                let encoder=ok(be::render_encoder(&commands,&RenderTarget {colors:vec![ColorAttachment {texture:target.clone(),resolve:None,load:Load::Clear,store:Store::Store,clear:(0.0,0.0,0.0,1.0)}],depth:None}));
                let native=ok(be::native_pass(&encoder));
                let pass=pxui_types::Pass {vk_command_buffer:native.vk_command_buffer,mtl_render_encoder:native.mtl_render_encoder,mtl_command_buffer:public_commands(&commands).mtl_command_buffer,width_px:320*scale,height_px:240*scale,scale:scale as f32,..Default::default()};
                let before=renderer.draw_calls();
                mem_sys::local_reset();
                renderer.draw(&pass).unwrap();
                if round>=3 {assert_eq!(build_allocations+mem_sys::local_alloc_count(),0,"warm section build/draw at {scale}x");}
                assert_eq!(renderer.draw_calls()-before,1,"one analytic layer");
                ok(be::invalidate_state(&encoder));ok(be::end_render(&encoder));
                let submitted=ok(be::commit(&commands));ok(be::complete_through(&queue,submitted.epoch));
                if round>=1 {
                    let pixels=ok(be::read_texture(&target,(320*scale*4).into()));
                    let sample=|x:u32,y:u32| {let at=((y*scale)*(320*scale)+x*scale) as usize*4;[pixels[at],pixels[at+1],pixels[at+2],pixels[at+3]]};
                    assert_eq!(sample(100,27),[255,255,255,255],"opaque pinned header covers the row below");
                    assert_eq!(sample(100,50),[0,0,255,255]);
                    assert_eq!(sample(319,120),[0,0,255,255],"no reserved scrollbar gutter");
                    if offset==90.0 {assert_eq!(sample(100,5),[255,0,0,255],"lead-in scrolls naturally");}
                    else {assert_eq!(sample(100,5),[255,255,255,255],"heading pins after the lead-in exits");}
                }
            }
        }
        drop(renderer);ok(be::destroy_texture(&target));
    }
    finish(device,queue);
}

// Independent area oracle: clip a triangle against the four edges of one physical pixel.
fn triangle_pixel_area(points:[(f64,f64);3],x:f64,y:f64)->f64 {
    let mut polygon=[(0.0,0.0);8];polygon[..3].copy_from_slice(&points);let mut count=3;
    for (axis,bound,greater) in [(0,x,true),(0,x+1.0,false),(1,y,true),(1,y+1.0,false)] {
        let mut clipped=[(0.0,0.0);8];let mut next=0;
        let coordinate=|p:(f64,f64)|if axis==0 {p.0} else {p.1};
        for index in 0..count {
            let (a,b)=(polygon[index],polygon[(index+1)%count]);
            let inside=|p|if greater {coordinate(p)>=bound} else {coordinate(p)<=bound};
            let (ain,bin)=(inside(a),inside(b));
            if ain {clipped[next]=a;next+=1;}
            if ain!=bin {
                let t=(bound-coordinate(a))/(coordinate(b)-coordinate(a));
                clipped[next]=(a.0+t*(b.0-a.0),a.1+t*(b.1-a.1));next+=1;
            }
        }
        polygon=clipped;count=next;
    }
    if count<3 {return 0.0;}
    let mut area=0.0;for index in 0..count {let (a,b)=(polygon[index],polygon[(index+1)%count]);area+=a.0*b.1-b.0*a.1;}
    (area.abs()*0.5).clamp(0.0,1.0)
}
fn shared_filled_triangle_pixels_cover_both_windings_in_one_warm_draw() {
    let Some(device)=open() else {return};let queue=ok(be::create_queue(&device));
    mem_sys::set_peer(pxui::library_counter);
    for scale in [1u32,2] {
        let target=texture(&device,64*scale,32*scale,&[TextureUsage::RenderAttachment,TextureUsage::TextureCopySrc]);
        let mut ui=pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();let mut renderer=shared_renderer(&device,&ui);
        for frame in 1..=8u64 {
            mem_sys::local_reset();
            ui.frame(&pxui::FrameIn::new(64.0, 32.0).scale(scale as f32).time(frame as f64/60.0),&mut |ui| {
                let node=ui.node("triangles",pxui::Node::DEFAULT.w(pxui::ui::Size::Px(64.0)).h(pxui::ui::Size::Px(32.0)));
                ui.canvas(&node,|paint,_| {
                    for index in 0..3 {
                        let points=[(7.0,4.6),(7.0,19.4),(19.4,12.0)].map(|p|(4.25+index as f32*20.0+p.0*(2.0/3.0),4.5+p.1*(2.0/3.0)));
                        let color=pxui::geom::Rgba::rgba(0, 255, 0, if index==2 {128} else {255});
                        paint.triangle(points[0], points[if index==1 {2} else {1}], points[if index==1 {1} else {2}], pxui::Fill::new(color));
                    }
                });
            }).unwrap();
            let allocations=mem_sys::local_alloc_count();assert_eq!(ui.layers().map(|layer|layer.instances.len()).sum::<usize>(),3);
            let commands=ok(be::begin_commands(&queue));renderer.prepare(&public_commands(&commands),frame,frame-1).unwrap();
            let encoder=ok(be::render_encoder(&commands,&RenderTarget {colors:vec![ColorAttachment {texture:target.clone(),resolve:None,load:Load::Clear,store:Store::Store,clear:(0.0,0.0,0.0,1.0)}],depth:None}));
            let native=ok(be::native_pass(&encoder));let pass=pxui_types::Pass {vk_command_buffer:native.vk_command_buffer,mtl_render_encoder:native.mtl_render_encoder,mtl_command_buffer:public_commands(&commands).mtl_command_buffer,width_px:64*scale,height_px:32*scale,scale:scale as f32,..Default::default()};
            let before=renderer.draw_calls();mem_sys::local_reset();renderer.draw(&pass).unwrap();
            if frame>=4 {assert_eq!(allocations+mem_sys::local_alloc_count(),0,"warm triangle build/draw at {scale}x");}
            assert_eq!(renderer.draw_calls()-before,1);
            ok(be::invalidate_state(&encoder));ok(be::end_render(&encoder));let submitted=ok(be::commit(&commands));ok(be::complete_through(&queue,submitted.epoch));
        }
        let pixels=ok(be::read_texture(&target,(64*scale*4).into()));
        let (mut error,mut area,mut energy)=(0.0,0.0,0.0);
        for index in 0..3u32 {
            let points=[(7.0,4.6),(7.0,19.4),(19.4,12.0)].map(|p|((4.25+f64::from(index)*20.0+p.0*(2.0/3.0))*f64::from(scale),(4.5+p.1*(2.0/3.0))*f64::from(scale)));
            let opacity=if index==2 {128.0/255.0} else {1.0};
            for y in 0..32*scale {for x in index*20*scale..(index+1)*20*scale {
                let at=(y*64*scale+x) as usize*4;let expected=triangle_pixel_area(points,x.into(),y.into())*opacity;let actual=f64::from(pixels[at+1])/255.0;
                assert_eq!([pixels[at],pixels[at+2],pixels[at+3]],[0,0,255]);
                assert!((expected-actual).abs()<=0.17,"triangle coverage {index} {scale}x at {x},{y}: {actual}, expected {expected}");
                error+=(expected-actual).abs();area+=expected;energy+=actual;
                if index==1 {let prior=at-(20*scale) as usize*4;assert_eq!(&pixels[at..at+4],&pixels[prior..prior+4],"winding does not change pixels");}
            }}
        }
        assert!(error/area<0.04,"analytic edge coverage mean error at {scale}x: {}",error/area);
        assert!((energy-area).abs()/area<0.015,"triangle fill weight at {scale}x: {energy} vs {area}");
        drop(renderer);ok(be::destroy_texture(&target));
    }
    finish(device,queue);
}

fn shared_pixel_fit_text_matches_explicit_width_pixels() {
    let Some(device)=open() else {return};
    let queue=ok(be::create_queue(&device));
    for density in [1u32,2] {
        let target=texture(&device,320*density,100*density,&[TextureUsage::RenderAttachment,TextureUsage::TextureCopySrc]);
        let mut ui=pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
        let mut renderer=shared_renderer(&device,&ui);
        let style=pxui::Label::BODY.size(14.25).line_height(20.0).lines(1);
        let value="ab CD café";
        let span=[{ let mut record = pxui::TextSpan::new(3, 5); record.weight = 700; record }];
        let mut text=pxui::Text::new(&[pxui::pragmasevka()]).unwrap();
        let width=(text.measure_spans(value,&ui.resolve(&style),0.0,&span).unwrap().width*density as f32).ceil()/density as f32;
        let plain_width=((text.width("AB CD",&ui.resolve(&pxui::Label::BODY.size(14.0)),0.0).unwrap()+4.75)*density as f32).ceil()/density as f32;
        for rtl in [false,true] {
            ui.set_dir(rtl);
            let mut reference=None;
            for frame in 1..=8 {
                let fitted=frame%2==0;
                let look=pxui::ui::Look::NONE.text(pxui::geom::Rgba::rgba(0,0,0,255));
                mem_sys::local_reset();
                ui.frame(&pxui::FrameIn::new(320.0, 100.0).scale(density as f32).time(frame as f64/60.0),&mut |ui| {
                    let label=ui.node("rich",{ let mut record = pxui::Node::DEFAULT.flags(pxui_types::Flags::FIT_TEXT|if fitted {pxui_types::Flags::FIT_TEXT_PIXEL} else {pxui_types::Flags::NONE}).w(if fitted {pxui::ui::Size::Fit} else {pxui::ui::Size::Px(width)}).h(pxui::ui::Size::Px(24.0)).look(look); record.at = Some((10.0,10.0)).into(); record });
                    ui.text_line_box(&label,value,style,&span).unwrap();
                    let label=ui.node("plain",{ let mut record = pxui::Node::DEFAULT.flags(if fitted {pxui_types::Flags::FIT_TEXT_PIXEL} else {pxui_types::Flags::NONE}).w(if fitted {pxui::ui::Size::Fit} else {pxui::ui::Size::Px(plain_width)}).h(pxui::ui::Size::Px(24.0)).inset(pxui::ui::Edges::default().l(1.25).r(3.5)).look(look.font({ let mut record = pxui::ui::Font::BODY; record.size = 14; record.caps = true; record })); record.at = Some((10.0,40.0)).into(); record });
                    ui.text(&label,"ab cd");
                }).unwrap();
                if frame>=4 {assert_eq!(mem_sys::local_alloc_count(),0,"warm pixel-fit UI build");}
                let before=renderer.draw_calls();
                let serial=frame+u64::from(rtl)*8;
                let allocations=shared_app_frame_at_scale(&queue,&target,&mut renderer,serial,serial-1,density as f32);
                assert_eq!(renderer.draw_calls()-before,1);
                if frame>=4 {assert_eq!(allocations,0,"warm native pixel-fit draw");}
                let pixels=ok(be::read_texture(&target,i64::from(320*density*4)));
                assert!(pixels.chunks_exact(4).any(|p|p!=[228,139,161,255]),"pixel fixture must contain rendered ink");
                if let Some(reference)=&reference {assert!(&pixels==reference,"Fit and explicit width must draw identical pixels at {density}x, RTL={rtl}; first differing byte {:?}",pixels.iter().zip(reference).position(|(a,b)|a!=b));}
                else {reference=Some(pixels);}
            }
        }
        drop(renderer);ok(be::destroy_texture(&target));
    }
    finish(device,queue);
}
