//! COLR version 1 glyphs: the paint graph skrifa walks, composited into the straight-alpha RGBA image the colour atlas takes.
//! Runs on atlas misses only, so its layers and masks are allocated per glyph.
use skrifa::{
    FontRef, GlyphId, MetadataProvider,
    color::{Brush, Color, ColorGlyphFormat, ColorPainter, ColorStop, CompositeMode, Extend, Transform},
    instance::{Location, Size},
    outline::{DrawSettings, OutlinePen},
    raw::types::BoundingBox,
};
use swash::{scale::image::{Content, Image}, zeno::{Command, Format, Mask, Vector}};

/// Larger glyphs than this fit no atlas.
const MAX_SIDE: f32 = 2048.0;
/// What the "text colour" palette entry paints, as Swash does: the atlas is shared by every text colour.
const FOREGROUND: Color = Color { blue: 128, green: 128, red: 128, alpha: 255 };

type Pixel = [f32; 4];

/// Draws the glyph into `image` when the font has a version 1 paint graph for it. `offset` is the subpixel pen position (y up) and
/// `slant` the horizontal shear of a synthetic italic.
pub(super) fn render(font: swash::FontRef, glyph: u16, size: f32, weight: f32, offset: (f32, f32), slant: f32, image: &mut Image) -> bool {
    // A face inside a collection starts past 0; no known collection carries a paint graph.
    if font.offset != 0 { return false; }
    let Ok(font) = FontRef::new(font.data) else { return false };
    let glyph = GlyphId::from(glyph);
    let Some(paint) = font.color_glyphs().get_with_format(glyph, ColorGlyphFormat::ColrV1) else { return false };
    let Ok(units) = skrifa::raw::TableProvider::head(&font).map(|h| f32::from(h.units_per_em())) else { return false };
    let location = font.axes().location([("wght", weight)]);
    let scale = size / units;
    let mut base = Transform { xx: scale, yx: 0.0, xy: scale * slant, yy: -scale, dx: offset.0, dy: -offset.1 };
    let palettes = font.color_palettes();
    let palette = palettes.get(0);
    let colors = palette.as_ref().map_or(&[][..], |p| p.colors());

    let mut steps = Steps::default();
    if paint.paint(&location, &mut steps).is_err() { return false; }
    let mut bounds = Bounds::default();
    if let Some(clip) = paint.bounding_box(&location, Size::unscaled()) {
        bounds.add_box(&base, &clip);
    } else {
        measure(&steps.0, &font, &location, base, &mut bounds);
    }
    let (left, top) = (bounds.min.0.floor(), bounds.min.1.floor());
    let (w, h) = (bounds.max.0.ceil() - left, bounds.max.1.ceil() - top);
    if !(w > 0.0 && h > 0.0 && w <= MAX_SIDE && h <= MAX_SIDE) { return false; }
    base.dx -= left;
    base.dy -= top;
    let (width, height) = (w as usize, h as usize);
    let mut canvas = Canvas { width, height, transforms: vec![base], clips: Vec::new(), layers: vec![vec![[0.0; 4]; width * height]] };
    for step in &steps.0 { canvas.step(step, &font, &location, colors); }

    image.clear();
    image.content = Content::Color;
    image.placement.left = left as i32;
    image.placement.top = -top as i32;
    image.placement.width = width as u32;
    image.placement.height = height as u32;
    image.data.extend(canvas.layers[0].iter().flat_map(|p| {
        let byte = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
        let straight = |v: f32| if p[3] > 0.0 { byte(v / p[3]) } else { 0 };
        [straight(p[0]), straight(p[1]), straight(p[2]), byte(p[3])]
    }));
    true
}

fn apply(t: &Transform, x: f32, y: f32) -> (f32, f32) { (t.xx * x + t.xy * y + t.dx, t.yx * x + t.yy * y + t.dy) }

fn invert(t: &Transform) -> Option<Transform> {
    let det = t.xx * t.yy - t.xy * t.yx;
    if det == 0.0 || !det.is_finite() { return None; }
    Some(Transform {
        xx: t.yy / det, xy: -t.xy / det, yx: -t.yx / det, yy: t.xx / det,
        dx: (t.xy * t.dy - t.yy * t.dx) / det, dy: (t.yx * t.dx - t.xx * t.dy) / det,
    })
}

struct Bounds { min: (f32, f32), max: (f32, f32) }
impl Default for Bounds {
    fn default() -> Self { Self { min: (f32::MAX, f32::MAX), max: (f32::MIN, f32::MIN) } }
}
impl Bounds {
    fn add(&mut self, (x, y): (f32, f32)) {
        self.min = (self.min.0.min(x), self.min.1.min(y));
        self.max = (self.max.0.max(x), self.max.1.max(y));
    }
    fn add_box(&mut self, t: &Transform, b: &BoundingBox<f32>) {
        for (x, y) in corners(b) { self.add(apply(t, x, y)); }
    }
}

fn corners(b: &BoundingBox<f32>) -> [(f32, f32); 4] { [(b.x_min, b.y_min), (b.x_max, b.y_min), (b.x_max, b.y_max), (b.x_min, b.y_max)] }

/// An outline in device pixels.
struct Pen { transform: Transform, path: Vec<Command> }
impl Pen {
    fn at(&self, x: f32, y: f32) -> Vector { let (x, y) = apply(&self.transform, x, y); Vector::new(x, y) }
}
impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) { self.path.push(Command::MoveTo(self.at(x, y))); }
    fn line_to(&mut self, x: f32, y: f32) { self.path.push(Command::LineTo(self.at(x, y))); }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) { self.path.push(Command::QuadTo(self.at(cx, cy), self.at(x, y))); }
    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        self.path.push(Command::CurveTo(self.at(ax, ay), self.at(bx, by), self.at(x, y)));
    }
    fn close(&mut self) { self.path.push(Command::Close); }
}

fn outline(font: &FontRef, location: &Location, transform: Transform, glyph: GlyphId) -> Vec<Command> {
    let mut pen = Pen { transform, path: Vec::new() };
    if let Some(outline) = font.outline_glyphs().get(glyph) {
        // a broken outline clips to what was read of it
        let _ = outline.draw(DrawSettings::unhinted(Size::unscaled(), location), &mut pen);
    }
    pen.path
}

/// One call of skrifa's walk, kept so that nothing has to borrow the font.
enum Step {
    Transform(Transform),
    PopTransform,
    ClipGlyph(GlyphId),
    ClipBox(BoundingBox<f32>),
    PopClip,
    Solid(ColorStop),
    Linear { p0: (f32, f32), p1: (f32, f32), stops: Vec<ColorStop>, extend: Extend },
    Radial { c0: (f32, f32), r0: f32, c1: (f32, f32), r1: f32, stops: Vec<ColorStop>, extend: Extend },
    Sweep { c0: (f32, f32), start: f32, end: f32, stops: Vec<ColorStop>, extend: Extend },
    Layer,
    PopLayer(CompositeMode),
}

#[derive(Default)]
struct Steps(Vec<Step>);
impl ColorPainter for Steps {
    fn push_transform(&mut self, t: Transform) { self.0.push(Step::Transform(t)); }
    fn pop_transform(&mut self) { self.0.push(Step::PopTransform); }
    fn push_clip_glyph(&mut self, glyph: GlyphId) { self.0.push(Step::ClipGlyph(glyph)); }
    fn push_clip_box(&mut self, clip: BoundingBox<f32>) { self.0.push(Step::ClipBox(clip)); }
    fn pop_clip(&mut self) { self.0.push(Step::PopClip); }
    fn push_layer(&mut self, _: CompositeMode) { self.0.push(Step::Layer); }
    fn pop_layer_with_mode(&mut self, mode: CompositeMode) { self.0.push(Step::PopLayer(mode)); }
    fn fill(&mut self, brush: Brush<'_>) {
        self.0.push(match brush {
            Brush::Solid { palette_index, alpha } => Step::Solid(ColorStop { offset: 0.0, palette_index, alpha }),
            Brush::LinearGradient { p0, p1, color_stops, extend } => Step::Linear { p0: (p0.x, p0.y), p1: (p1.x, p1.y), stops: color_stops.to_vec(), extend },
            Brush::RadialGradient { c0, r0, c1, r1, color_stops, extend } => {
                Step::Radial { c0: (c0.x, c0.y), r0, c1: (c1.x, c1.y), r1, stops: color_stops.to_vec(), extend }
            }
            Brush::SweepGradient { c0, start_angle, end_angle, color_stops, extend } => {
                Step::Sweep { c0: (c0.x, c0.y), start: start_angle, end: end_angle, stops: color_stops.to_vec(), extend }
            }
        });
    }
}

/// The extent of the glyphs the steps clip to, for a glyph without a clip box.
fn measure(steps: &[Step], font: &FontRef, location: &Location, base: Transform, bounds: &mut Bounds) {
    let mut transforms = vec![base];
    for step in steps {
        let last = transforms[transforms.len() - 1];
        match step {
            Step::Transform(t) => transforms.push(last * *t),
            Step::PopTransform => { transforms.pop(); }
            Step::ClipGlyph(glyph) => for command in outline(font, location, last, *glyph) {
                let points = match command {
                    Command::MoveTo(a) | Command::LineTo(a) => [a, a, a],
                    Command::QuadTo(a, b) => [a, b, b],
                    Command::CurveTo(a, b, c) => [a, b, c],
                    Command::Close => continue,
                };
                for p in points { bounds.add((p.x, p.y)); }
            },
            _ => {}
        }
    }
}

struct Canvas {
    width: usize,
    height: usize,
    transforms: Vec<Transform>,
    /// Coverage of each open clip, already multiplied by the ones around it in the same layer. A layer starts over with `None`:
    /// the clips outside it apply once, when it is merged.
    clips: Vec<Option<Vec<u8>>>,
    /// Premultiplied pixels.
    layers: Vec<Vec<Pixel>>,
}

impl Canvas {
    fn transform(&self) -> Transform { self.transforms[self.transforms.len() - 1] }

    fn clip(&mut self, path: &[Command]) {
        let mut mask = vec![0; self.width * self.height];
        if !path.is_empty() {
            Mask::new(path).format(Format::Alpha).size(self.width as u32, self.height as u32).render_into(&mut mask, None);
        }
        if let Some(Some(outer)) = self.clips.last() {
            for (m, o) in mask.iter_mut().zip(outer) { *m = (u32::from(*m) * u32::from(*o) / 255) as u8; }
        }
        self.clips.push(Some(mask));
    }

    /// Paints what `shade` returns for each pixel centre, given in the brush's own coordinates, through the current clip.
    fn paint(&mut self, shade: &dyn Fn(f32, f32) -> Option<Pixel>) {
        let Some(inverse) = invert(&self.transform()) else { return };
        let clip = self.clips.last().and_then(Option::as_ref);
        let last = self.layers.len() - 1;
        for (i, pixel) in self.layers[last].iter_mut().enumerate() {
            let cover = clip.map_or(1.0, |c| f32::from(c[i]) / 255.0);
            if cover == 0.0 { continue; }
            let (x, y) = apply(&inverse, (i % self.width) as f32 + 0.5, (i / self.width) as f32 + 0.5);
            let Some(source) = shade(x, y) else { continue };
            let source = source.map(|v| v * cover);
            *pixel = std::array::from_fn(|c| source[c] + pixel[c] * (1.0 - source[3]));
        }
    }

    fn step(&mut self, step: &Step, font: &FontRef, location: &Location, colors: &[Color]) {
        match *step {
            Step::Transform(t) => self.transforms.push(self.transform() * t),
            Step::PopTransform => { self.transforms.pop(); }
            Step::ClipGlyph(glyph) => {
                let path = outline(font, location, self.transform(), glyph);
                self.clip(&path);
            }
            Step::ClipBox(clip) => {
                let t = self.transform();
                let [a, b, c, d] = corners(&clip).map(|(x, y)| { let (x, y) = apply(&t, x, y); Vector::new(x, y) });
                self.clip(&[Command::MoveTo(a), Command::LineTo(b), Command::LineTo(c), Command::LineTo(d), Command::Close]);
            }
            Step::PopClip => { self.clips.pop(); }
            Step::Solid(ref stop) => {
                let color = color(colors, stop);
                self.paint(&|_, _| Some(color));
            }
            Step::Linear { p0, p1, ref stops, extend } => {
                let stops = line(colors, stops);
                let (dx, dy) = (p1.0 - p0.0, p1.1 - p0.1);
                let length = dx * dx + dy * dy;
                if length == 0.0 { return; }
                self.paint(&|x, y| along(&stops, extend, ((x - p0.0) * dx + (y - p0.1) * dy) / length));
            }
            Step::Radial { c0, r0, c1, r1, ref stops, extend } => {
                let stops = line(colors, stops);
                self.paint(&|x, y| radial(c0, r0, c1, r1, x, y).and_then(|t| along(&stops, extend, t)));
            }
            Step::Sweep { c0, start, end, ref stops, extend } => {
                let stops = line(colors, stops);
                let sector = end - start;
                self.paint(&|x, y| {
                    // skrifa's angles run clockwise; the brush's y axis points up
                    let angle = (c0.1 - y).atan2(x - c0.0).to_degrees().rem_euclid(360.0);
                    let t = if sector == 0.0 { if angle < start { 0.0 } else { 1.0 } } else { (angle - start) / sector };
                    along(&stops, extend, t)
                });
            }
            Step::Layer => {
                self.layers.push(vec![[0.0; 4]; self.width * self.height]);
                self.clips.push(None);
            }
            Step::PopLayer(mode) => self.merge(mode),
        }
    }

    fn merge(&mut self, mode: CompositeMode) {
        self.clips.pop();
        if self.layers.len() < 2 { return; }
        let Some(source) = self.layers.pop() else { return };
        let clip = self.clips.last().and_then(Option::as_ref);
        let last = self.layers.len() - 1;
        for (i, (under, over)) in self.layers[last].iter_mut().zip(source).enumerate() {
            let cover = clip.map_or(1.0, |c| f32::from(c[i]) / 255.0);
            let merged = composite(mode, over, *under);
            *under = std::array::from_fn(|c| under[c] + (merged[c] - under[c]) * cover);
        }
    }
}

fn color(colors: &[Color], stop: &ColorStop) -> Pixel {
    let index = stop.palette_index;
    let c = if index == 0xffff { FOREGROUND } else { colors.get(usize::from(index)).copied().unwrap_or(FOREGROUND) };
    let a = f32::from(c.alpha) / 255.0 * stop.alpha.clamp(0.0, 1.0);
    [f32::from(c.red) / 255.0 * a, f32::from(c.green) / 255.0 * a, f32::from(c.blue) / 255.0 * a, a]
}

fn line(colors: &[Color], stops: &[ColorStop]) -> Vec<(f32, Pixel)> { stops.iter().map(|s| (s.offset, color(colors, s))).collect() }

fn along(stops: &[(f32, Pixel)], extend: Extend, t: f32) -> Option<Pixel> {
    let t = match extend {
        Extend::Repeat => t.rem_euclid(1.0),
        Extend::Reflect => 1.0 - (t.rem_euclid(2.0) - 1.0).abs(),
        _ => t,
    };
    let after = stops.partition_point(|s| s.0 <= t);
    let Some(&(end, b)) = stops.get(after) else { return stops.last().map(|s| s.1) };
    if after == 0 { return Some(b); }
    let (start, a) = stops[after - 1];
    let mix = (t - start) / (end - start);
    Some(std::array::from_fn(|c| a[c] + (b[c] - a[c]) * mix))
}

/// The gradient position of a point between two circles: the largest one whose circle has a radius that is not negative.
fn radial(c0: (f32, f32), r0: f32, c1: (f32, f32), r1: f32, x: f32, y: f32) -> Option<f32> {
    let (cx, cy, dr) = (c1.0 - c0.0, c1.1 - c0.1, r1 - r0);
    let (px, py) = (x - c0.0, y - c0.1);
    let a = cx * cx + cy * cy - dr * dr;
    let b = px * cx + py * cy + r0 * dr;
    let c = px * px + py * py - r0 * r0;
    let valid = |t: &f32| t.is_finite() && r0 + t * dr >= 0.0;
    if a.abs() < 1e-3 { return Some(c / (2.0 * b)).filter(valid); }
    let root = b * b - a * c;
    if root < 0.0 { return None; }
    let (one, two) = ((b + root.sqrt()) / a, (b - root.sqrt()) / a);
    Some(one.max(two)).filter(valid).or_else(|| Some(one.min(two)).filter(valid))
}

/// W3C compositing of premultiplied pixels. The four HSL modes, which need all channels at once, draw as source over.
fn composite(mode: CompositeMode, s: Pixel, d: Pixel) -> Pixel {
    use CompositeMode as M;
    let (sa, da) = (s[3], d[3]);
    let porter = |fs: f32, fd: f32| std::array::from_fn(|c| (s[c] * fs + d[c] * fd).min(1.0));
    // B(backdrop, source) on straight colours
    let blend = |f: fn(f32, f32) -> f32| -> Pixel {
        std::array::from_fn(|c| {
            if c == 3 { return sa + da - sa * da; }
            let both = if sa > 0.0 && da > 0.0 { sa * da * f(d[c] / da, s[c] / sa) } else { 0.0 };
            s[c] * (1.0 - da) + d[c] * (1.0 - sa) + both
        })
    };
    fn hard(b: f32, s: f32) -> f32 { if s <= 0.5 { 2.0 * b * s } else { 1.0 - 2.0 * (1.0 - b) * (1.0 - s) } }
    match mode {
        M::Clear => [0.0; 4],
        M::Src => s,
        M::Dest => d,
        M::DestOver => porter(1.0 - da, 1.0),
        M::SrcIn => porter(da, 0.0),
        M::DestIn => porter(0.0, sa),
        M::SrcOut => porter(1.0 - da, 0.0),
        M::DestOut => porter(0.0, 1.0 - sa),
        M::SrcAtop => porter(da, 1.0 - sa),
        M::DestAtop => porter(1.0 - da, sa),
        M::Xor => porter(1.0 - da, 1.0 - sa),
        M::Plus => porter(1.0, 1.0),
        M::Screen => blend(|b, s| b + s - b * s),
        M::Overlay => blend(|b, s| hard(s, b)),
        M::Darken => blend(f32::min),
        M::Lighten => blend(f32::max),
        M::ColorDodge => blend(|b, s| if b == 0.0 { 0.0 } else if s >= 1.0 { 1.0 } else { (b / (1.0 - s)).min(1.0) }),
        M::ColorBurn => blend(|b, s| if b >= 1.0 { 1.0 } else if s <= 0.0 { 0.0 } else { 1.0 - ((1.0 - b) / s).min(1.0) }),
        M::HardLight => blend(hard),
        M::SoftLight => blend(|b, s| {
            if s <= 0.5 { return b - (1.0 - 2.0 * s) * b * (1.0 - b); }
            let g = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.sqrt() };
            b + (2.0 * s - 1.0) * (g - b)
        }),
        M::Difference => blend(|b, s| (b - s).abs()),
        M::Exclusion => blend(|b, s| b + s - 2.0 * b * s),
        M::Multiply => blend(|b, s| b * s),
        _ => porter(1.0, 1.0 - sa),
    }
}
