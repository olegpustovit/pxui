//! Write cosmic-text's glyph keys into a retained Swash bitmap on atlas misses.
use cosmic_text::{CacheKey, CacheKeyFlags, FontSystem};
use swash::{
    Tag,
    scale::{Render, ScaleContext, Source, StrikeWith, image::{Content, Image}, outline::Outline},
    zeno::{Angle, Format, Mask, Origin, Point, Scratch, Transform, Vector, Verb},
};

/// Degrees a synthetic italic leans.
const ITALIC: f32 = 14.0;

/// Pixels each side of a stem grows by, as CoreText's font smoothing grows it (docs/text-weight.md).
fn growth(ppem: f32) -> f32 {
    (0.0062 * ppem).min(0.33)
}

/// What a raster needs again and again; `image` is the last one.
#[derive(Default)]
pub(super) struct Raster {
    context: ScaleContext,
    outline: Outline,
    scratch: Scratch,
    pub image: Image,
    system: System,
    /// Glyphs `decode` has had drawn.
    decoded: std::collections::HashSet<u16>,
}

/// The system's own drawing of emoji images that Swash cannot read; opened for the first, `Some(None)` where there is none.
#[derive(Default)]
struct System(Option<Option<font_sys::ColorFont>>);

impl System {
    fn draw(&mut self, font: swash::FontRef, glyph: u16, size: f32, image: &mut Image) -> bool {
        let Some(face) = self.0.get_or_insert_with(|| font_sys::ColorFont::open(u32::from(font.metrics(&[]).glyph_count))) else { return false };
        let Some(at) = face.draw(glyph, size, &mut image.data) else { return false };
        image.content = Content::Color;
        (image.placement.left, image.placement.top) = (at.left, at.top);
        (image.placement.width, image.placement.height) = (at.width, at.height);
        true
    }
}

impl Raster {
    /// On a worker: has the system decode an emoji once, at any size, so that the UI thread finds it decoded.
    pub(super) fn decode(&mut self, fonts: &mut FontSystem, id: cosmic_text::fontdb::ID, glyph: u16) {
        if self.decoded.insert(glyph) {
            if let Some(font) = fonts.get_font(id, cosmic_text::Weight::NORMAL) { self.system.draw(font.as_swash(), glyph, 32.0, &mut self.image); }
        }
    }
}

/// Grows every stem by `by` pixels a side: upright edges to both sides, level ones upwards, so the baseline keeps its pixel edge.
fn grow(outline: &mut Outline, by: f32) {
    let area = |points: &[Point]| {
        let (mut sum, mut from) = (0.0, points.last().copied().unwrap_or_default());
        for to in points { (sum, from) = (sum + (to.y - from.y) * (to.x + from.x), *to); }
        sum
    };
    let (points, mut start, mut end, mut sum) = (outline.points(), 0, 0, 0.0);
    for verb in outline.verbs() {
        if *verb == Verb::MoveTo {
            sum += area(&points[start..end]);
            start = end;
        }
        end += match verb { Verb::MoveTo | Verb::LineTo => 1, Verb::QuadTo => 2, Verb::CurveTo => 3, Verb::Close => 0 };
    }
    sum += area(&points[start..end]);
    // Swash finds which side is out by reading all contours as one, which the dot of an i can turn round.
    // It then moves every edge the wrong way: a growth of the other sign is the right one, about another origin.
    let by = if (sum > 0.0) == (area(points) > 0.0) { by } else { -by };
    outline.embolden(by, by);
    let (x, y) = (-by, by.abs() - by);
    for point in outline.points_mut() { (point.x, point.y) = (settle(point.x + x), settle(point.y + y)); }
}

/// Moving an edge out and back leaves a float's last bits, and an edge that just misses its pixel adds an empty row or column to the
/// mask. Pixels start at quarters of a pixel here, one for each phase. Ink thinner than 1/255 of a pixel is under one step of coverage and
/// shows nothing, so none is lost.
fn settle(at: f32) -> f32 {
    let edge = (at * 4.0).round() * 0.25;
    if (at - edge).abs() < 1.0 / 255.0 { edge } else { at }
}

pub(super) fn render(fonts: &mut FontSystem, raster: &mut Raster, key: CacheKey, weight: f32) -> bool {
    let Raster { context, outline, scratch, image, system, .. } = raster;
    let Some(font) = fonts.get_font(key.font_id, key.font_weight) else {
        return false;
    };
    let font = font.as_swash();
    let (mut x, mut y) = (key.x_bin.as_float(), key.y_bin.as_float());
    let size = f32::from_bits(key.font_size_bits);
    let mut by = weight * growth(size);
    if key.flags.contains(CacheKeyFlags::PIXEL_FONT) {
        (x, y, by) = (x.round(), y.round(), 0.0);
    }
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
    let mut scaler = scaler.build();
    if Render::new(&[Source::ColorOutline(0), Source::ColorBitmap(StrikeWith::BestFit)])
        .format(Format::Alpha)
        .offset(Vector::new(x, y))
        .transform(italic)
        .render_into(&mut scaler, key.glyph_id, image)
    {
        return true;
    }
    // An image in an encoding of Apple's own, which Swash cannot read.
    if font.table(Tag::from_be_bytes(*b"sbix")).is_some() && system.draw(font, key.glyph_id, size, image) { return true; }
    if !scaler.scale_outline_into(key.glyph_id, outline) { return false; }
    if by > 0.0 { grow(outline, by); }
    if let Some(italic) = &italic { outline.transform(italic); }
    image.placement = Mask::with_scratch(outline.path(), scratch)
        .origin(Origin::BottomLeft)
        .offset(Vector::new(x, y))
        .render_offset(Vector::new(x, y))
        .inspect(|format, w, h| image.data.resize(format.buffer_size(w, h), 0))
        .render_into(&mut image.data, None);
    image.content = Content::Mask;
    true
}
