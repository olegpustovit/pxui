//! Subcurves stay analytic. Only the walk that locates dash ends measures chords.
use super::{Paint, Stroke};
use pxui_types::shape::{MAX_DASHES, Shapes};

type Point = (f32, f32);

#[derive(Clone, Copy)]
enum Path {
    Quad([Point; 3]),
    Cubic([Point; 4]),
}

fn mix(a: Point, b: Point, t: f32) -> Point {
    ((1.0 - t) * a.0 + t * b.0, (1.0 - t) * a.1 + t * b.1)
}

// De Casteljau with a separate parameter at each level. Repeating the start
// and end parameters gives the controls of the restricted polynomial directly.
fn quad([a, b, c]: [Point; 3], u: f32, v: f32) -> Point {
    mix(mix(a, b, u), mix(b, c, u), v)
}

fn cubic([a, b, c, d]: [Point; 4], u: f32, v: f32, w: f32) -> Point {
    mix(quad([a, b, c], u, v), quad([b, c, d], u, v), w)
}

impl Path {
    fn at(self, t: f32) -> Point {
        match self {
            Self::Quad(q) => quad(q, t, t),
            Self::Cubic(c) => cubic(c, t, t, t),
        }
    }

    fn trim(self, paint: &mut Paint<'_>, lo: f32, hi: f32, stroke: Stroke) {
        if !lo.is_finite() || !hi.is_finite() {
            return;
        }
        let (a, b) = (lo.max(0.0), hi.min(1.0));
        if a >= b {
            return;
        }
        match self {
            Self::Quad(q) => paint.curve(self.at(a), quad(q, a, b), self.at(b), stroke),
            Self::Cubic(c) => paint.cubic(
                [self.at(a), cubic(c, a, a, b), cubic(c, a, b, b), self.at(b)],
                stroke,
            ),
        }
    }

    fn dashed(self, paint: &mut Paint<'_>, stroke: Stroke) {
        let Some((width, ink)) = paint.line_of(stroke) else {
            return;
        };
        let controls: &[Point] = match &self {
            Self::Quad(q) => q,
            Self::Cubic(c) => c,
        };
        if controls
            .iter()
            .any(|p| !p.0.is_finite() || !p.1.is_finite())
        {
            return;
        }
        // Bound each chord's interpolation error by |P''| / (8 * steps²).
        // Aim for an eighth of a point and cap work even for offscreen geometry.
        let bend = controls
            .windows(3)
            .map(|p| (p[0].0 - 2.0 * p[1].0 + p[2].0).hypot(p[0].1 - 2.0 * p[1].1 + p[2].1))
            .fold(0.0, f32::max);
        let degree = (controls.len() - 1) as f32;
        let steps = ((bend * degree * (degree - 1.0)).sqrt().ceil() as usize).clamp(1, 512);
        let mut last = controls[0];
        let mut distance = 0.0;
        let mut start = 0.0;
        let mut edge = 0;
        for i in 0..steps {
            let next = self.at((i + 1) as f32 / steps as f32);
            let length = (next.0 - last.0).hypot(next.1 - last.1);
            if !length.is_finite() {
                return;
            }
            let end = distance + length;
            // Four points on, three off, with the phase carried over every chord.
            if length == 0.0 {
                continue;
            }
            loop {
                let mark = (edge / 2 * 7 + edge % 2 * 4) as f32;
                if mark > end {
                    break;
                }
                let t = (i as f32 + (mark - distance) / length) / steps as f32;
                if edge % 2 == 0 {
                    start = t;
                } else {
                    self.dash(paint, start, t, width, ink);
                }
                edge += 1;
                if edge == MAX_DASHES * 2 {
                    return;
                }
            }
            distance = end;
            last = next;
        }
        if edge % 2 == 1 && start < 1.0 {
            self.dash(paint, start, 1.0, width, ink);
        }
    }

    fn dash(self, paint: &mut Paint<'_>, start: f32, end: f32, width: f32, ink: super::Rgba) {
        let (a, b) = (self.at(start), self.at(end));
        // One midpoint-matched quadratic per short dash, so even translucent
        // dashes have no overlapping joins. Exact for a quadratic path.
        let m = self.at((start + end) * 0.5);
        let control = (2.0 * m.0 - (a.0 + b.0) * 0.5, 2.0 * m.1 - (a.1 + b.1) * 0.5);
        paint.w.curve(a, control, b, width, ink);
    }
}

impl Paint<'_> {
    /// Draws the part of a quadratic Bézier between parameters `t0` and `t1`.
    ///
    /// The range is clipped to 0 through 1. An empty, reversed or non-finite range draws nothing.
    /// Points and stroke width are in window points.
    /// Allocates: never when warm.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::{geom::Rgba, Node, Stroke};
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let node = ui.node("wire", Node::DEFAULT.w_px(40.0).h_px(40.0));
    ///     ui.canvas(&node, |p, _| {
    ///         p.curve_trim((0.,0.), (20.,40.), (40.,0.), 0.0, 0.5, Stroke::new(Rgba::BLACK));
    ///     });
    /// });
    /// ```
    pub fn curve_trim(
        &mut self,
        from: (f32, f32),
        control: (f32, f32),
        to: (f32, f32),
        t0: f32,
        t1: f32,
        stroke: Stroke,
    ) {
        Path::Quad([from, control, to]).trim(self, t0, t1, stroke);
    }

    /// Draws the part of a cubic Bézier between parameters `t0` and `t1`.
    ///
    /// The range is clipped to 0 through 1. An empty, reversed or non-finite range draws nothing.
    /// Points and stroke width are in window points.
    /// Allocates: never when warm.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::{geom::Rgba, Node, Stroke};
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let node = ui.node("wire", Node::DEFAULT.w_px(40.0).h_px(40.0));
    ///     ui.canvas(&node, |p, _| {
    ///         p.cubic_trim([(0.,0.), (10.,40.), (30.,40.), (40.,0.)], 0.0, 0.5, Stroke::new(Rgba::BLACK));
    ///     });
    /// });
    /// ```
    pub fn cubic_trim(&mut self, points: [(f32, f32); 4], t0: f32, t1: f32, stroke: Stroke) {
        Path::Cubic(points).trim(self, t0, t1, stroke);
    }

    /// Draws a quadratic Bézier with four-point dashes separated by three-point gaps.
    ///
    /// Distances follow the curve approximately, starting at its first point. At most
    /// `pxui_types::shape::MAX_DASHES` dashes are drawn, one quadratic per dash.
    /// Points and stroke width are in window points.
    /// Allocates: never when warm.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::{geom::Rgba, Node, Stroke};
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let node = ui.node("wire", Node::DEFAULT.w_px(40.0).h_px(40.0));
    ///     ui.canvas(&node, |p, _| {
    ///         p.dashed_curve((0.,0.), (20.,40.), (40.,0.), Stroke::new(Rgba::BLACK));
    ///     });
    /// });
    /// ```
    pub fn dashed_curve(
        &mut self,
        from: (f32, f32),
        control: (f32, f32),
        to: (f32, f32),
        stroke: Stroke,
    ) {
        Path::Quad([from, control, to]).dashed(self, stroke);
    }

    /// Draws a cubic Bézier with four-point dashes separated by three-point gaps.
    ///
    /// Distances follow the curve approximately, starting at its first point. At most
    /// `pxui_types::shape::MAX_DASHES` dashes are drawn, one quadratic per dash.
    /// Points and stroke width are in window points.
    /// Allocates: never when warm.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::{geom::Rgba, Node, Stroke};
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let node = ui.node("wire", Node::DEFAULT.w_px(40.0).h_px(40.0));
    ///     ui.canvas(&node, |p, _| {
    ///         p.dashed_cubic([(0.,0.), (10.,40.), (30.,40.), (40.,0.)], Stroke::new(Rgba::BLACK));
    ///     });
    /// });
    /// ```
    pub fn dashed_cubic(&mut self, points: [(f32, f32); 4], stroke: Stroke) {
        Path::Cubic(points).dashed(self, stroke);
    }
}
