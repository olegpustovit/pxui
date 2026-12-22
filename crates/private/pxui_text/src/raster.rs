//! Write cosmic-text's glyph keys into a retained Swash bitmap on atlas misses.
use cosmic_text::{CacheKey, CacheKeyFlags, FontSystem};
use swash::{
    Tag,
    scale::{Render, ScaleContext, Source, StrikeWith, image::Image},
    zeno::{Angle, Format, Transform, Vector},
};

/// Degrees a synthetic italic leans.
const ITALIC: f32 = 14.0;

pub(super) fn render(
    fonts: &mut FontSystem,
    context: &mut ScaleContext,
    image: &mut Image,
    key: CacheKey,
) -> bool {
    let Some(font) = fonts.get_font(key.font_id, key.font_weight) else {
        return false;
    };
    let font = font.as_swash();
    let (mut x, mut y) = (key.x_bin.as_float(), key.y_bin.as_float());
    if key.flags.contains(CacheKeyFlags::PIXEL_FONT) {
        (x, y) = (x.round(), y.round());
    }
    let size = f32::from_bits(key.font_size_bits);
    let slant = if key.flags.contains(CacheKeyFlags::FAKE_ITALIC) { ITALIC.to_radians().tan() } else { 0.0 };
    if crate::colr::render(font, key.glyph_id, size, f32::from(key.font_weight.0), (x, y), slant, image) {
        return true;
    }
    let weight = Tag::from_be_bytes(*b"wght");
    let mut scaler = context
        .builder(font)
        .size(size)
        .hint(!key.flags.contains(CacheKeyFlags::DISABLE_HINTING));
    if let Some(axis) = font.variations().find_by_tag(weight) {
        let value = f32::from(key.font_weight.0).clamp(axis.min_value(), axis.max_value());
        scaler = scaler.normalized_coords(font.variations().normalized_coords([(weight, value)]));
    }
    let italic = key
        .flags
        .contains(CacheKeyFlags::FAKE_ITALIC)
        .then(|| Transform::skew(Angle::from_degrees(ITALIC), Angle::from_degrees(0.0)));
    // Color outlines composite into the buffer. Clear its length while retaining the storage.
    image.clear();
    Render::new(&[
        Source::ColorOutline(0),
        Source::ColorBitmap(StrikeWith::BestFit),
        Source::Outline,
    ])
    .format(Format::Alpha)
    .offset(Vector::new(x, y))
    .transform(italic)
    .render_into(&mut scaler.build(), key.glyph_id, image)
}
