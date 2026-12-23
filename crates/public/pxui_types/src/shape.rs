//! The shapes a painter draws without text: rectangles, strokes, lines, circles, dot grids, chevrons, brackets, dashes and
//! flags, built into 64-byte instances. One definition: the engine's `Paint` and the wrapper's span writer both implement
//! `Shapes` (a push, the display scale, the theme tokens and the clip) and get every shape from it, so the instances
//! they produce are the same bytes.
use crate::draw::Instance;
use crate::geom::{Rgba, Rect};
use crate::node::Dir;
use crate::theme::Tokens;

/// The instance clip of `rect` as `[left, top, right, bottom]` whole points that cover it (edges rounded outward, clamped to `i16`).
///
/// Allocates: never.
/// Panics: never.
///
/// ```
/// use pxui_types::{geom::Rect, shape::clip_of};
/// assert_eq!(clip_of(Rect::new(0.5, 1.2, 2.0, 2.0)), [0, 1, 3, 4]);
/// ```
pub fn clip_of(Rect { x, y, w, h }: Rect) -> [i16; 4] {
    let whole = |v: f32| v.clamp(i16::MIN as f32, i16::MAX as f32) as i16;
    [whole(x.floor()), whole(y.floor()), whole((x + w).ceil()), whole((y + h).ceil())]
}

fn rgba(c: Rgba) -> [u8; 4] {
    [c.r, c.g, c.b, c.a]
}

/// A window into a layer's instance storage that shapes are written into directly, one 64-byte store each, stamped with
/// the clip, clip radius and view table index the library gave. The writer advances `at`; when `at == end` it asks
/// the library for the next window (`pxui_paint_span`), which also commits what was written.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Span {
    /// `size_of::<Span>()`, so the library can tell which ABI version a caller was built with.
    pub size: u32,
    /// View table index stamped on every instance.
    pub view: u16,
    /// Clip corner radius stamped on every instance, as an `f16` bit pattern.
    pub clip_radius_f16: u16,
    /// Clip rectangle `[left, top, right, bottom]` stamped on every instance.
    pub clip: [i16; 4],
    /// The next instance slot to write.
    pub at: *mut Instance,
    /// One past the last writable slot.
    pub end: *mut Instance,
}

impl Span {
    /// A span with no room (null window): the first `write` reports full so the writer asks the library for a window.
    pub const EMPTY: Span = Span { size: core::mem::size_of::<Span>() as u32, view: 0, clip_radius_f16: 0, clip: [0; 4], at: core::ptr::null_mut(), end: core::ptr::null_mut() };

    /// How many more instances `write` can store before the span is full.
    ///
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// assert_eq!(pxui_types::shape::Span::EMPTY.room(), 0);
    /// ```
    #[inline]
    pub fn room(&self) -> usize {
        (self.end as usize - self.at as usize) / core::mem::size_of::<Instance>()
    }

    /// Stamps `instance` with the span's clip and view and stores it at `at`; false when the span is full.
    ///
    /// # Safety
    /// `at..end` must be the window the library handed out (`pxui_paint_span`): writable instance storage, `at <= end`, both in one
    /// allocation. The wrapper's `Paint` is the one caller; a `Span` is plain data a caller can fill with anything, so this cannot be safe.
    ///
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// use pxui_types::{draw::Instance, shape::Span};
    /// let mut storage = [Instance::rect([0.0; 4], [0; 4]); 1];
    /// let mut span = Span { clip: [1, 2, 3, 4], at: storage.as_mut_ptr(), end: unsafe { storage.as_mut_ptr().add(1) }, ..Span::EMPTY };
    /// assert_eq!(span.room(), 1);
    /// assert!(unsafe { span.write(Instance::rect([0.0, 0.0, 5.0, 5.0], [255; 4])) });
    /// assert!(!unsafe { span.write(Instance::rect([0.0; 4], [0; 4])) });
    /// assert_eq!(storage[0].clip, [1, 2, 3, 4]);
    /// ```
    #[inline]
    pub unsafe fn write(&mut self, instance: Instance) -> bool {
        if self.at == self.end {
            return false;
        }
        // SAFETY: by the contract above `at..end` is writable instance storage and `at < end` here.
        unsafe {
            self.at.write(Instance { clip: self.clip, clip_radius: self.clip_radius_f16, view: self.view, ..instance });
            self.at = self.at.add(1);
        }
        true
    }
}

/// The most dashes one dashed line draws (`Shapes::dashed_w`): about 28 000 points of line, so a huge or hostile coordinate costs bounded
/// work.
pub const MAX_DASHES: i64 = 4096;

/// The shape painter: implement the five primitives and every shape below is built from them as 64-byte instances.
pub trait Shapes {
    /// Appends `instance` under the current clip and view.
    fn push(&mut self, instance: Instance);
    /// Device pixels per point, rounded to a whole number.
    fn density(&self) -> i64;
    /// Device pixels per point, exactly: what edges snap with. Without a better answer, `density`.
    #[inline]
    fn scale(&self) -> f32 { self.density() as f32 }
    /// The theme tokens flags and other themed shapes read.
    fn theme(&self) -> Tokens;
    /// The clip rectangle shapes are cut to.
    fn clip_rect(&self) -> Rect;
    /// Replaces the clip rectangle (`grid` restores it after narrowing).
    fn set_clip_rect(&mut self, clip: Rect);

    /// An edge at `v` points as the rasteriser covers pixel centres (`a <= centre < b`): snapped
    /// to the pixel grid, so hard-edged fills keep the pixels a triangle rectangle covers.
    fn snap(&self, v: f32) -> f32 {
        let d = self.scale();
        (v * d - 0.5).ceil() / d
    }

    /// The whole pixels a line of `width` points gets at a fractional scale, in points: the same wherever the line lies, and at
    /// least one. None at a whole scale, where whole points need no such rule.
    fn even(&self, width: f32) -> Option<f32> {
        let d = self.scale();
        (d.fract() != 0.0 && width > 0.0).then(|| (width * d - 0.5).ceil().max(1.0) / d)
    }

    /// A snapped rectangle from corners `(x0, y0)` to `(x1, y1)`; drawn only when it keeps at least one pixel.
    fn hard(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: [u8; 4]) {
        let r = [self.snap(x0), self.snap(y0), self.snap(x1), self.snap(y1)];
        if r[2] > r[0] && r[3] > r[1] {
            self.push(Instance::rect(r, color));
        }
    }

    /// Bands `width` wide inside `r` on `sides` (0: all four, the stroke `frame_w` draws).
    fn bands(&mut self, Rect { x, y, w, h }: Rect, width: f32, sides: u8, color: Rgba) {
        use crate::draw::flags::rect::{BOTTOM, LEFT, RIGHT, TOP};
        if sides & 0xf0 == 0 || sides & 0xf0 == 0xf0 {
            self.frame_w(x, y, w, h, width, color);
            return;
        }
        let (x, y, w, h, width) = match self.even(width) {
            Some(even) => {
                let (left, top) = (self.snap(x), self.snap(y));
                (left, top, self.snap(x + w) - left, self.snap(y + h) - top, even)
            }
            None => (x, y, w, h, width),
        };
        if sides & TOP != 0 {
            self.fill(x, y, w, width, color);
        }
        if sides & RIGHT != 0 {
            self.fill(x + w - width, y, width, h, color);
        }
        if sides & BOTTOM != 0 {
            self.fill(x, y + h - width, w, width, color);
        }
        if sides & LEFT != 0 {
            self.fill(x, y, width, h, color);
        }
    }

    /// Square fills cover exactly the pixels of the equivalent triangle rectangle.
    fn fill(&mut self, x: f32, y: f32, w: f32, h: f32, color: Rgba) {
        if w > 0.0 && h > 0.0 {
            self.hard(x, y, x + w, y + h, rgba(color));
        }
    }

    /// An unsnapped fill with pixel-area coverage for axis-aligned rectangles.
    fn fill_fractional(&mut self, x: f32, y: f32, w: f32, h: f32, color: Rgba) {
        let rect = [x, y, x + w, y + h];
        if rect[2] > rect[0] && rect[3] > rect[1] && rect.iter().all(|v| v.is_finite()) {
            self.push(Instance { flags: crate::draw::flags::rect::AREA, ..Instance::rect(rect, rgba(color)) });
        }
    }

    /// A band of `width` centred on the rectangle's edges.
    fn stroke_w(&mut self, x: f32, y: f32, w: f32, h: f32, width: f32, color: Rgba) {
        if !(w > 0.0 && h > 0.0) {
            return;
        }
        let half = width / 2.0;
        let c = rgba(color);
        let o = [self.snap(x - half), self.snap(y - half), self.snap(x + w + half), self.snap(y + h + half)];
        let even = self.even(width);
        let i = match even {
            Some(even) => [o[0] + even, o[1] + even, o[2] - even, o[3] - even],
            None => [self.snap(x + half), self.snap(y + half), self.snap(x + w - half), self.snap(y + h - half)],
        };
        if o[2] <= o[0] || o[3] <= o[1] {
            return;
        }
        let sides = even.map_or([i[0] - o[0], i[1] - o[1], o[2] - i[2], o[3] - i[3]], |even| [even; 4]);
        if i[2] <= i[0] || i[3] <= i[1] {
            self.push(Instance::rect(o, c));
        } else if sides.iter().all(|side| *side == sides[0]) {
            self.push(Instance::rect(o, [0; 4]).border(sides[0], c));
        } else {
            self.hard(o[0], o[1], o[2], i[1], c);
            self.hard(o[0], i[3], o[2], o[3], c);
            self.hard(o[0], i[1], i[0], i[3], c);
            self.hard(i[2], i[1], o[2], i[3], c);
        }
    }

    /// A one-point `stroke_w`.
    fn stroke(&mut self, x: f32, y: f32, w: f32, h: f32, color: Rgba) {
        self.stroke_w(x, y, w, h, 1.0, color);
    }

    /// A border drawn inside its box, as CSS draws one: `stroke` centres its line on the
    /// rectangle's edge, so a box of whole points gets the line half a width in; the border then
    /// covers whole points.
    fn frame_w(&mut self, x: f32, y: f32, w: f32, h: f32, width: f32, color: Rgba) {
        let half = width / 2.0;
        self.stroke_w(x + half, y + half, w - width, h - width, width, color);
    }

    /// A one-point `frame_w`.
    fn frame(&mut self, x: f32, y: f32, w: f32, h: f32, color: Rgba) {
        self.frame_w(x, y, w, h, 1.0, color);
    }

    /// A filled and/or stroked rectangle; with neither colour it fills white.
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, fill: Option<Rgba>, stroke: Option<Rgba>) {
        let fill = match (fill, stroke) {
            (None, None) => Some(Rgba::WHITE),
            _ => fill,
        };
        if let Some(c) = fill {
            self.fill(x, y, w, h, c);
        }
        if let Some(c) = stroke {
            self.stroke(x, y, w, h, c);
        }
    }

    /// Butt-capped; axis-aligned lines are exact rectangles.
    fn line_w(&mut self, from: (f32, f32), to: (f32, f32), width: f32, color: Rgba) {
        let (x0, y0) = from;
        let (x1, y1) = to;
        let half = width / 2.0;
        let even = self.even(width);
        if x0 == x1 {
            let (x, width) = even.map_or((x0 - half, width), |even| (self.snap(x0 - half), even));
            self.fill(x, y0.min(y1), width, (y1 - y0).abs(), color);
        } else if y0 == y1 {
            let (y, width) = even.map_or((y0 - half, width), |even| (self.snap(y0 - half), even));
            self.fill(x0.min(x1), y, (x1 - x0).abs(), width, color);
        } else {
            self.push(Instance::line([x0, y0], [x1, y1], width, rgba(color)));
        }
    }

    /// A one-point `line_w`.
    fn line(&mut self, from: (f32, f32), to: (f32, f32), color: Rgba) {
        self.line_w(from, to, 1.0, color);
    }

    /// One analytic filled triangle; degenerate, nonfinite or overflowing edges draw nothing.
    fn triangle(&mut self,a:(f32,f32),b:(f32,f32),c:(f32,f32),color:Rgba) {
        if [a.0,a.1,b.0,b.1,c.0,c.1].iter().any(|v|!v.is_finite()) {return;}
        let edges=[(b.0-a.0,b.1-a.1),(c.0-b.0,c.1-b.1),(a.0-c.0,a.1-c.1)];
        let area=edges[0].0*edges[2].1-edges[0].1*edges[2].0;
        if !area.is_finite()||area==0.0||edges.iter().any(|e| {let squared=e.0*e.0+e.1*e.1;!squared.is_finite()||squared<f32::MIN_POSITIVE}) {return;}
        self.push(Instance::triangle([a.0,a.1],[b.0,b.1],[c.0,c.1],rgba(color)));
    }

    /// An unsnapped quadratic Bezier with round caps, written as one analytic instance.
    fn curve(&mut self, from:(f32,f32), control:(f32,f32), to:(f32,f32), width:f32, color:Rgba) {
        if width>0.0 && width<=65504.0 && [from.0,from.1,control.0,control.1,to.0,to.1].iter().all(|v|v.is_finite()) {
            self.push(Instance::curve([from.0,from.1],[control.0,control.1],[to.0,to.1],width,rgba(color)));
        }
    }

    /// Four midpoint-matched quadratics approximate a cubic, without a tessellation buffer.
    // shortcut: four segments suit small icons, use adaptive splitting for large paths.
    fn cubic(&mut self, points:[(f32,f32);4], width:f32, color:Rgba) {
        if !(width>0.0 && width<=65504.0) || points.iter().any(|p|!p.0.is_finite() || !p.1.is_finite()) {return;}
        let at=|t:f32| {
            let s=1.0-t;
            (points[0].0*s*s*s+3.0*points[1].0*s*s*t+3.0*points[2].0*s*t*t+points[3].0*t*t*t,
             points[0].1*s*s*s+3.0*points[1].1*s*s*t+3.0*points[2].1*s*t*t+points[3].1*t*t*t)
        };
        for index in 0..4 {
            let (a,b,m)=(at(index as f32/4.0),at((index+1) as f32/4.0),at((index as f32+0.5)/4.0));
            self.curve(a,(2.0*m.0-(a.0+b.0)/2.0,2.0*m.1-(a.1+b.1)/2.0),b,width,color);
        }
    }

    /// A disc of `radius` around `at` filled with `fill` and/or edged by `stroke` (its width and colour) centred on its edge, as one
    /// instance; with neither, or a radius that is not positive, it draws nothing.
    ///
    /// The caller checks the stroke width (the wrapper's `Stroke` rule); a radius past the instance range is clipped by the GPU.
    /// Allocates: never (the implementor's `push` may).
    /// Panics: never.
    ///
    /// ```
    /// use pxui_types::{draw::Instance, geom::{Rect, Rgba}, shape::Shapes, theme::Tokens};
    /// struct Count(usize);
    /// impl Shapes for Count {
    ///     fn push(&mut self, _: Instance) { self.0 += 1; }
    ///     fn density(&self) -> i64 { 1 }
    ///     fn theme(&self) -> Tokens { Tokens::default() }
    ///     fn clip_rect(&self) -> Rect { Rect::new(0.0, 0.0, 100.0, 100.0) }
    ///     fn set_clip_rect(&mut self, _: Rect) {}
    /// }
    /// let mut shapes = Count(0);
    /// shapes.circle((10.0, 10.0), 4.0, Some(Rgba::rgb(0, 0, 0)), Some((2.0, Rgba::rgb(9, 9, 9))));
    /// shapes.circle((10.0, 10.0), 4.0, None, None);
    /// assert_eq!(shapes.0, 1);
    /// ```
    fn circle(&mut self, at: (f32, f32), radius: f32, fill: Option<Rgba>, stroke: Option<(f32, Rgba)>) {
        if !(radius > 0.0) {
            return;
        }
        if fill.is_none() && stroke.is_none() {
            return;
        }
        let fill = fill.map(rgba).unwrap_or([0; 4]);
        let (cx, cy) = at;
        self.push(match stroke {
            None => Instance::rect([cx - radius, cy - radius, cx + radius, cy + radius], fill).radii([radius; 4]),
            Some((width, stroke)) => {
                let r = radius + width / 2.0;
                Instance::rect([cx - r, cy - r, cx + r, cy + r], fill).radii([r; 4]).border(width, rgba(stroke))
            }
        });
    }

    /// `dot`-point squares every `spacing` points from `origin`, inside the rectangle: one instance
    /// (`kind::GRID`) whatever the number of dots.
    fn grid(&mut self, x: f32, y: f32, w: f32, h: f32, origin: (f32, f32), spacing: f32, dot: f32, color: Rgba) {
        if !(w > 0.0 && h > 0.0 && spacing > 0.0) {
            return;
        }
        let saved = self.clip_rect();
        self.set_clip_rect(saved.intersect(Rect::new(x, y, w, h)));
        self.push(Instance::grid([x, y, x + w, y + h], [origin.0, origin.1], spacing, dot, rgba(color)));
        self.set_clip_rect(saved);
    }

    /// A chevron pointing `direction`, centred on `at`, drawn with `width`-point lines: its strokes span 7 x 3.5, which with a 1-point
    /// line is the sheet's 9 x 5.5 of ink.
    ///
    /// Allocates: never (the implementor's `push` may).
    /// Panics: never.
    ///
    /// ```
    /// use pxui_types::{draw::Instance, geom::{Rect, Rgba}, shape::Shapes, theme::Tokens};
    /// struct Count(usize);
    /// impl Shapes for Count {
    ///     fn push(&mut self, _: Instance) { self.0 += 1; }
    ///     fn density(&self) -> i64 { 1 }
    ///     fn theme(&self) -> Tokens { Tokens::default() }
    ///     fn clip_rect(&self) -> Rect { Rect::new(0.0, 0.0, 100.0, 100.0) }
    ///     fn set_clip_rect(&mut self, _: Rect) {}
    /// }
    /// let mut shapes = Count(0);
    /// shapes.chevron((10.0, 10.0), pxui_types::node::Dir::Down, 1.0, Rgba::rgb(0, 0, 0));
    /// assert_eq!(shapes.0, 2);
    /// ```
    fn chevron(&mut self, at: (f32, f32), direction: Dir, width: f32, color: Rgba) {
        let (a, b) = match direction {
            Dir::Down => ((-3.5, -1.75), (3.5, -1.75)),
            Dir::Up => ((-3.5, 1.75), (3.5, 1.75)),
            Dir::Right => ((-1.75, -3.5), (-1.75, 3.5)),
            Dir::Left => ((1.75, -3.5), (1.75, 3.5)),
        };
        let tip = match direction {
            Dir::Down => (0.0, 1.75),
            Dir::Up => (0.0, -1.75),
            Dir::Right => (1.75, 0.0),
            Dir::Left => (-1.75, 0.0),
        };
        let p = |d: (f32, f32)| (at.0 + d.0, at.1 + d.1);
        self.line_w(p(a), p(tip), width, color);
        self.line_w(p(tip), p(b), width, color);
    }

    /// Selection: four corner brackets `offset` outside the rectangle.
    fn brackets(&mut self, x: f32, y: f32, w: f32, h: f32, offset: f32, length: f32, width: f32, color: Rgba) {
        let x = x - offset;
        let y = y - offset;
        let w = w + 2.0 * offset;
        let h = h + 2.0 * offset;
        for (cx, cy, sx, sy) in [(x, y, 1.0, 1.0), (x + w, y, -1.0, 1.0), (x, y + h, 1.0, -1.0), (x + w, y + h, -1.0, -1.0)] {
            self.fill(
                if sx > 0.0 { cx } else { cx - length },
                if sy > 0.0 { cy } else { cy - width },
                length,
                width,
                color,
            );
            self.fill(
                if sx > 0.0 { cx } else { cx - width },
                if sy > 0.0 { cy } else { cy - length },
                width,
                length,
                color,
            );
        }
    }

    /// A line of 4-point dashes every 7 points along `from` to `to`, `width` thick: nothing for a zero-length or non-finite line, and
    /// at most `MAX_DASHES` dashes (the first ones from `from`), so the work per call is bounded whatever the coordinates.
    ///
    /// Allocates: never (the implementor's `push` may).
    /// Panics: never.
    ///
    /// ```
    /// use pxui_types::{draw::Instance, geom::{Rect, Rgba}, shape::{Shapes, MAX_DASHES}, theme::Tokens};
    /// struct Count(usize);
    /// impl Shapes for Count {
    ///     fn push(&mut self, _: Instance) { self.0 += 1; }
    ///     fn density(&self) -> i64 { 1 }
    ///     fn theme(&self) -> Tokens { Tokens::default() }
    ///     fn clip_rect(&self) -> Rect { Rect::new(0.0, 0.0, 100.0, 100.0) }
    ///     fn set_clip_rect(&mut self, _: Rect) {}
    /// }
    /// let mut shapes = Count(0);
    /// shapes.dashed_w((0.0, 0.0), (21.0, 0.0), 1.0, Rgba::rgb(0, 0, 0));
    /// assert_eq!(shapes.0, 3);
    /// shapes.dashed_w((0.0, 0.0), (1e30, 0.0), 1.0, Rgba::rgb(0, 0, 0));
    /// assert_eq!(shapes.0, 3 + MAX_DASHES as usize, "capped");
    /// shapes.dashed_w((0.0, 0.0), (f32::INFINITY, 0.0), 1.0, Rgba::rgb(0, 0, 0));
    /// shapes.dashed_w((f32::NAN, 0.0), (5.0, 0.0), 1.0, Rgba::rgb(0, 0, 0));
    /// assert_eq!(shapes.0, 3 + MAX_DASHES as usize, "a non-finite line draws nothing");
    /// ```
    fn dashed_w(&mut self, from: (f32, f32), to: (f32, f32), width: f32, color: Rgba) {
        let (x0, y0) = from;
        let (x1, y1) = to;
        let length = (x1 - x0).hypot(y1 - y0);
        if !length.is_finite() || !width.is_finite() {
            return;
        }
        let steps = ((length / 7.0).ceil() as i64).min(MAX_DASHES);
        for step in 0..steps {
            let a = step as f32 * 7.0 / length;
            let b = 1.0f32.min((step as f32 * 7.0 + 4.0) / length);
            self.line_w((x0 + (x1 - x0) * a, y0 + (y1 - y0) * a), (x0 + (x1 - x0) * b, y0 + (y1 - y0) * b), width, color);
        }
    }

    /// A one-point `dashed_w`.
    fn dashed(&mut self, from: (f32, f32), to: (f32, f32), color: Rgba) {
        self.dashed_w(from, to, 1.0, color);
    }

    /// The four edges of the rectangle `x`, `y`, `w`, `h` as dashes 4 on and 3 off, `width` thick (`dashed_w`'s rules per edge): a
    /// zone, a drop target.
    ///
    /// Allocates: never (the implementor's `push` may).
    /// Panics: never.
    ///
    /// ```
    /// use pxui_types::{draw::Instance, geom::{Rect, Rgba}, shape::Shapes, theme::Tokens};
    /// struct Count(usize);
    /// impl Shapes for Count {
    ///     fn push(&mut self, _: Instance) { self.0 += 1; }
    ///     fn density(&self) -> i64 { 1 }
    ///     fn theme(&self) -> Tokens { Tokens::default() }
    ///     fn clip_rect(&self) -> Rect { Rect::new(0.0, 0.0, 100.0, 100.0) }
    ///     fn set_clip_rect(&mut self, _: Rect) {}
    /// }
    /// let mut shapes = Count(0);
    /// shapes.dashed_rect(0.0, 0.0, 14.0, 7.0, 1.0, Rgba::rgb(0, 0, 0));
    /// assert_eq!(shapes.0, 2 + 2 + 1 + 1);
    /// shapes.dashed_rect(0.0, 0.0, 1e30, 7.0, 1.0, Rgba::rgb(0, 0, 0));
    /// assert!(shapes.0 <= 6 + 2 * pxui_types::shape::MAX_DASHES as usize + 2);
    /// ```
    fn dashed_rect(&mut self, x: f32, y: f32, w: f32, h: f32, width: f32, color: Rgba) {
        self.dashed_w((x, y), (x + w, y), width, color);
        self.dashed_w((x, y + h), (x + w, y + h), width, color);
        self.dashed_w((x, y), (x, y + h), width, color);
        self.dashed_w((x + w, y), (x + w, y + h), width, color);
    }

    /// An outline flag centred at `at`: 12 points, the input fill, a line-3 edge inside the box
    /// and, when on, a 6-point mark in ink-2; square, or `round` for the columns after the first.
    fn flag(&mut self, at: (f32, f32), round: bool, on: bool) {
        let theme = self.theme();
        let (cx, cy) = at;
        if round {
            self.circle((cx, cy), 5.5, Some(theme.input), Some((1.0, theme.border())));
            if on {
                self.circle((cx, cy), 3.0, Some(theme.ink_2()), None);
            }
        } else {
            self.fill(cx - 6.0, cy - 6.0, 12.0, 12.0, theme.input);
            self.frame(cx - 6.0, cy - 6.0, 12.0, 12.0, theme.border());
            if on {
                self.fill(cx - 3.0, cy - 3.0, 6.0, 6.0, theme.ink_2());
            }
        }
    }
}
