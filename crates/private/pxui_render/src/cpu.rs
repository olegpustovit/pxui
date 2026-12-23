//! The same scene painted by the processor, for the frames an app shows before its GPU is ready. A line-for-line port of ui.vert and
//! ui.frag: change them together. Every blend rounds to 8 bits as the GPU's target does.
//!
//! The target may be write-combined or shared memory, which is slow to read: bands are painted in ordinary memory and copied once.
use std::f32::consts::TAU;
use std::sync::{Mutex, PoisonError};

use pxui_core::draw::{flags, kind, Break, Instance, ATLAS, NO_CLIP};
use pxui_core::ui::BlurOut;
use pxui_types::View;

/// Straight-alpha texels in ordinary memory: one byte each for a mask, else RGBA, or BGRA when "blue" comes first.
#[derive(Clone, Copy, Default)]
pub struct Texels<'a> { pub bytes: &'a [u8], pub width: u32, pub height: u32, pub blue: bool }

/// One layer: its instances, the texture breaks and the texels of its images (an empty one is not drawn).
#[derive(Clone, Copy, Default)]
pub struct Layer<'a> { pub instances: &'a [Instance], pub breaks: &'a [Break], pub images: &'a [Texels<'a>] }

pub struct Scene<'a> {
    pub layers: &'a [Layer<'a>],
    pub views: &'a [View],
    pub blurs: &'a [BlurOut],
    /// Mask, colour, second mask and second colour page.
    pub atlases: [Texels<'a>; 4],
    pub ground: [u8; 3],
    pub scale: f32,
}

type V2 = [f32; 2];
type V4 = [f32; 4];

fn half(bits: u16) -> f32 {
    let (sign, exponent, mantissa) = (u32::from(bits >> 15) << 31, u32::from(bits >> 10 & 31), u32::from(bits & 1023));
    match exponent {
        0 => f32::from_bits(sign | (mantissa as f32 / 16_777_216.0).to_bits()),
        31 => f32::from_bits(sign | 0x7f80_0000 | mantissa << 13),
        _ => f32::from_bits(sign | (exponent + 112) << 23 | mantissa << 13),
    }
}
fn halves(word: u32) -> V2 { [half(word as u16), half((word >> 16) as u16)] }
fn unorm(color: [u8; 4]) -> V4 { color.map(|v| f32::from(v) / 255.0) }
fn unorm16(word: u32) -> V2 { [(word & 0xffff) as f32 / 65535.0, (word >> 16) as f32 / 65535.0] }

/// An instance after the vertex stage.
struct Prim<'a> {
    /// Pixels it can touch, [left, top, right, bottom].
    bounds: [i32; 4],
    kind: u8, flags: u8, ramp: u32,
    /// Local point of pixel (0, 0)'s centre and the step per pixel in x and y.
    at: V2, dx: V2, dy: V2,
    /// Local points per pixel.
    px: f32,
    straight: bool, scale: f32,
    quad: V4,
    rect: V4, radii: V4, clip: Option<V4>, clip_radius: f32, view_clip: Option<V4>,
    color: V4, color2: V4, p0: V4, p2: V4, left: V4,
    width: f32, opacity: f32, light: f32,
    uv: V4,
    texels: Texels<'a>,
}

fn light_extra(rgb: V4, ppem: f32) -> f32 {
    let linear = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let level = (4.0 * (0.2126 * linear(rgb[0]) + 0.7152 * linear(rgb[1]) + 0.0722 * linear(rgb[2])) + 0.5).floor();
    (0.0025 * ppem * level).min((0.33 - 0.006 * ppem).max(0.0))
}

impl<'a> Prim<'a> {
    fn new(i: &Instance, view: &View, scale: f32, size: [i32; 2], texels: Texels<'a>, atlases: &[Texels<'a>; 4]) -> Option<Self> {
        const SLIVER: f32 = 1.0 / 256.0;
        let (k, mut flags) = (i.kind, i.flags);
        let m = view.transform;
        let det = m[0] * m[3] - m[1] * m[2];
        let zoom = view.scale;
        if view.opacity <= 0.0 || det == 0.0 || zoom == 0.0 { return None; }
        let still = zoom == 1.0 && m == [1.0, 0.0, 0.0, 1.0];
        let pad = (1.0 / (zoom * det.abs().sqrt()).max(1e-3)).max(1.0);
        let off = view.offset;
        let width = half(i.width);
        let mut r = if k == kind::ARC { [i.rect[0] + off[0], i.rect[1] + off[1], i.rect[2], i.rect[3]] }
            else { [i.rect[0] + off[0], i.rect[1] + off[1], i.rect[2] + off[0], i.rect[3] + off[1]] };
        let mut clip = [0, 1, 2, 3].map(|n| f32::from(i.clip[n]) + off[n & 1]);
        let mut view_clip = view.clip;
        if k == kind::IMAGE && flags & flags::image::PIXELS != 0 {
            if still {
                for n in 0..2 {
                    let size = ((i.rect[n + 2] - i.rect[n]) * scale + 0.5).floor();
                    r[n] = (r[n] * scale + 0.5).floor().min((r[n + 2] * scale - SLIVER).ceil() - size) / scale;
                    r[n + 2] = r[n] + size / scale;
                    for c in [&mut clip, &mut view_clip] {
                        c[n] = (c[n] * scale + SLIVER).floor() / scale;
                        c[n + 2] = (c[n + 2] * scale - SLIVER).ceil() / scale;
                    }
                }
            } else { flags |= flags::image::SMOOTH; }
        }
        let point = matches!(k, kind::ARC | kind::CURVE | kind::TRIANGLE | kind::GRID);
        let mut p0 = if point { [f32::from_bits(i.extra[0]), f32::from_bits(i.extra[1]), 0.0, 0.0] }
            else { let ([a, b], [c, d]) = (halves(i.extra[0]), halves(i.extra[1])); [a, b, c, d] };
        if point && k != kind::ARC { p0[0] += off[0]; p0[1] += off[1]; }
        let p2 = match k {
            kind::GRID => [f32::from_bits(i.aux[0]), f32::from_bits(i.aux[1]), 0.0, 0.0],
            kind::RECT | kind::BORDER => unorm(i.aux[0].to_le_bytes()),
            _ => { let ([a, b], [c, d]) = (halves(i.aux[0]), halves(i.aux[1])); [a, b, c, d] }
        };
        let grow = |b: V4, by: f32| [b[0] - by, b[1] - by, b[2] + by, b[3] + by];
        let h = width * 0.5 + pad;
        let light = k == kind::MASK && flags & flags::mask::LIGHT != 0;
        let quad = match k {
            kind::LINE => grow([r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3])], h),
            kind::ARC => grow([r[0], r[1], r[0], r[1]], r[2] + h),
            kind::CURVE | kind::TRIANGLE => grow([r[0].min(r[2]).min(p0[0]), r[1].min(r[3]).min(p0[1]), r[0].max(r[2]).max(p0[0]), r[1].max(r[3]).max(p0[1])], h),
            kind::SHADOW if flags & flags::shadow::INNER == 0 =>
                grow([r[0] + p0[0], r[1] + p0[1], r[2] + p0[0], r[3] + p0[1]], p0[3] + 3.0 * p0[2] + pad),
            kind::RECT | kind::SHADOW | kind::GRID | kind::BORDER => grow(r, pad),
            kind::MASK if light => grow(r, 1.0 / p0[1].max(1.0)),
            _ => r,
        };
        if k == kind::GRID { r = quad; }
        let pivot = view.pivot;
        let shown = |p: V2| {
            let t = [p[0] - pivot[0], p[1] - pivot[1]];
            [pivot[0] + zoom * (m[0] * t[0] + m[1] * t[1]), pivot[1] + zoom * (m[2] * t[0] + m[3] * t[1])]
        };
        let mut outer = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for corner in [[quad[0], quad[1]], [quad[2], quad[1]], [quad[0], quad[3]], [quad[2], quad[3]]] {
            let p = shown(corner);
            for n in 0..2 { outer[n] = outer[n].min(p[n]); outer[n + 2] = outer[n + 2].max(p[n]); }
        }
        let clipped = i.clip != NO_CLIP || i.clip_radius & 0x7fff != 0;
        let view_clipped = view.clip != View::IDENTITY.clip;
        for n in 0..2 {
            if clipped && still { outer[n] = outer[n].max(clip[n] - 1.0 / scale); outer[n + 2] = outer[n + 2].min(clip[n + 2] + 1.0 / scale); }
            if view_clipped { outer[n] = outer[n].max(view_clip[n] - 1.0 / scale); outer[n + 2] = outer[n + 2].min(view_clip[n + 2] + 1.0 / scale); }
        }
        // Pixels whose centre is inside, with the rasterizer's 1/256 steps.
        let edge = |v: f32| ((v * scale * 256.0).round() / 256.0 - 0.5).ceil();
        let bounds = [0, 1, 2, 3].map(|n| edge(outer[n]).clamp(0.0, size[n & 1] as f32) as i32);
        if bounds[0] >= bounds[2] || bounds[1] >= bounds[3] { return None; }
        let back = 1.0 / (zoom * det);
        let inverse = [m[3] * back, -m[1] * back, -m[2] * back, m[0] * back];
        let t = [0.5 / scale - pivot[0], 0.5 / scale - pivot[1]];
        let at = [pivot[0] + inverse[0] * t[0] + inverse[1] * t[1], pivot[1] + inverse[2] * t[0] + inverse[3] * t[1]];
        let (dx, dy) = ([inverse[0] / scale, inverse[2] / scale], [inverse[1] / scale, inverse[3] / scale]);
        let px = (0.5 * (dx[0] * dx[0] + dx[1] * dx[1] + dy[0] * dy[0] + dy[1] * dy[1])).sqrt().max(1e-4);
        let (uv0, uv1) = (unorm16(i.aux[0]), unorm16(i.aux[1]));
        let color = unorm(i.color);
        let radii = i.radii.map(half);
        Some(Self {
            bounds, kind: k, flags, ramp: i.aux[1], at, dx, dy, px, straight: m[1] == 0.0 && m[2] == 0.0, scale, quad, rect: r, radii,
            clip: clipped.then_some(clip), clip_radius: half(i.clip_radius), view_clip: view_clipped.then_some(view_clip),
            color, color2: unorm(i.color2), p0, p2, left: unorm(i.aux[1].to_le_bytes()), width, opacity: view.opacity,
            light: if light { light_extra(color, p0[0]) } else { 0.0 }, uv: [uv0[0], uv0[1], uv1[0], uv1[1]],
            texels: match k {
                kind::MASK => atlases[if flags & 2 != 0 { 2 } else { 0 }],
                kind::IMAGE if flags & 2 != 0 => atlases[3],
                kind::RECT => atlases[1],
                _ => texels,
            },
        })
    }

    fn point(&self, x: i32, y: i32) -> V2 {
        let (x, y) = (x as f32, y as f32);
        [self.at[0] + x * self.dx[0] + y * self.dy[0], self.at[1] + x * self.dx[1] + y * self.dy[1]]
    }

    /// The pixels of row y between left and right that this wholly covers and no clip cuts, so that only the fill is left to find.
    fn inside(&self, y: i32, left: i32, right: i32) -> (i32, i32) {
        let (mut first, mut last) = (left as f32, right as f32);
        // One axis-aligned box, with the first pixel centre and the step between centres in its own points.
        let mut open = |b: V4, radius: f32, border: f32, from: V2, step: f32| {
            let radius = radius.min((b[2] - b[0]).min(b[3] - b[1]) * 0.5).max(0.0);
            let edge = step * 0.501 + 1e-3 + border;
            let reach = if from[1] < b[1] + radius || from[1] > b[3] - radius { radius.max(border) + step * 0.501 + 1e-3 } else { edge };
            first = first.max(((b[0] + reach - from[0]) / step).ceil());
            last = last.min(((b[2] - reach - from[0]) / step).floor() + 1.0);
            from[1] >= b[1] + edge && from[1] <= b[3] - edge
        };
        let from = self.point(0, y);
        let plain = self.straight && self.dx[0] > 0.0 && (self.dx[0] - self.dy[1]).abs() < 1e-6;
        let most = |r: V4| r[0].max(r[1]).max(r[2]).max(r[3]);
        let whole = plain && open(self.rect, most(self.radii), self.width.max(0.0), from, self.dx[0])
            && self.clip.is_none_or(|clip| open(clip, self.clip_radius, 0.0, from, self.dx[0]))
            && self.view_clip.is_none_or(|clip| open(clip, 0.0, 0.0, [0.5 / self.scale, (y as f32 + 0.5) / self.scale], 1.0 / self.scale));
        let (first, last) = (first as i32, last as i32);
        if whole && first < last { (first, last) } else { (right, right) }
    }

    /// The part of the clips that covers the point.
    fn clipped(&self, p: V2, x: i32, y: i32) -> f32 {
        let own = self.clip.map_or(1.0, |clip| cover(sd_rect(p, clip, [self.clip_radius; 4]), self.px));
        own * self.view_clip.map_or(1.0, |clip| {
            cover(sd_rect([(x as f32 + 0.5) / self.scale, (y as f32 + 0.5) / self.scale], clip, [0.0; 4]), 1.0 / self.scale)
        })
    }

    /// The colour of a rectangle's fill at p.
    fn fill(&self, p: V2) -> V4 {
        let gradient = self.flags & 3;
        if gradient == 0 { return self.color; }
        let size = [(self.rect[2] - self.rect[0]).max(1e-6), (self.rect[3] - self.rect[1]).max(1e-6)];
        let q = [(p[0] - self.rect[0]) / size[0] - self.p0[0], (p[1] - self.rect[1]) / size[1] - self.p0[1]];
        let t = match gradient {
            1 => {
                let e = [self.p0[2] - self.p0[0], self.p0[3] - self.p0[1]];
                (q[0] * e[0] + q[1] * e[1]) / (e[0] * e[0] + e[1] * e[1]).max(1e-12)
            }
            2 => length([q[0] / self.p0[2].max(1e-6), q[1] / self.p0[3].max(1e-6)]),
            _ => wrap((q[1] * size[1]).atan2(q[0] * size[0]) / TAU - self.p0[2], 1.0),
        }.clamp(0.0, 1.0);
        if self.ramp != 0 { return self.texels.color([(t * 255.0 + 0.5) as i32, self.ramp as i32 - 1]); }
        let (a, b) = (self.color, self.p2);
        let alpha = a[3] + (b[3] - a[3]) * t;
        if alpha <= 0.0 { return [0.0; 4]; }
        let mix = |n: usize| (a[n] * a[3] * (1.0 - t) + b[n] * b[3] * t) / alpha;
        [mix(0), mix(1), mix(2), alpha]
    }

    /// ui.frag without the clips and the view's opacity.
    fn shade(&self, p: V2) -> V4 {
        let (r, px, c) = (self.rect, self.px, self.color);
        let faded = |alpha: f32| [c[0], c[1], c[2], c[3] * alpha];
        match self.kind {
            kind::MASK => faded(self.mask(self.uv_at(p))),
            kind::IMAGE => {
                let uv = self.uv_at(p);
                let mut t = if self.flags & 3 == flags::image::SMOOTH { self.texels.smooth(uv) }
                    else { self.texels.color([(uv[0] * self.texels.width as f32).floor() as i32, (uv[1] * self.texels.height as f32).floor() as i32]) };
                if self.flags & flags::image::PREMULTIPLIED != 0 { for n in 0..3 { t[n] = (t[n] / t[3].max(1e-4)).min(1.0); } }
                if self.flags & flags::image::OPAQUE != 0 { t[3] = 1.0; }
                let rounded = if self.radii.iter().sum::<f32>() > 0.0 { cover(sd_rect(p, r, self.radii), px) } else { 1.0 };
                [c[0] * t[0], c[1] * t[1], c[2] * t[2], c[3] * t[3] * rounded]
            }
            kind::TRIANGLE => faded(cover(sd_triangle(p, [[r[0], r[1]], [r[2], r[3]], [self.p0[0], self.p0[1]]]), px)),
            kind::RECT => {
                let d = sd_rect(p, r, self.radii);
                let mut fill = self.fill(p);
                let square = self.radii.iter().sum::<f32>() == 0.0;
                if self.width > 0.0 {
                    let mut inner = d + self.width;
                    let sides = self.flags >> 4;
                    if sides != 0 && sides != 15 {
                        let on = |bit: u8| if sides & bit != 0 { self.width } else { 0.0 };
                        inner = sd_rect(p, [r[0] + on(8), r[1] + on(1), r[2] - on(2), r[3] - on(4)], self.radii.map(|v| (v - self.width).max(0.0)));
                    }
                    let b = self.color2;
                    let top = b[3] * (1.0 - cover(inner, px));
                    let alpha = top + fill[3] * (1.0 - top);
                    fill = if alpha <= 0.0 { [0.0; 4] } else {
                        let mix = |n: usize| (b[n] * top + fill[n] * fill[3] * (1.0 - top)) / alpha;
                        [mix(0), mix(1), mix(2), alpha]
                    };
                }
                let coverage = if self.flags & flags::rect::AREA != 0 && square && self.width == 0.0 {
                    (0..2).map(|n| {
                        let pixel = (self.dx[n].abs() + self.dy[n].abs()).max(1e-4);
                        ((p[n] + pixel * 0.5).min(r[n + 2]) - (p[n] - pixel * 0.5).max(r[n])).clamp(0.0, pixel) / pixel
                    }).product()
                } else { cover(d, px) };
                [fill[0], fill[1], fill[2], fill[3] * coverage]
            }
            kind::BORDER => {
                let w = self.p0;
                let d = sd_rect(p, r, self.radii);
                let corner = [w[0].max(w[3]), w[0].max(w[1]), w[2].max(w[1]), w[2].max(w[3])];
                let inner = sd_rect(p, [r[0] + w[3], r[1] + w[0], r[2] - w[1], r[3] - w[2]], [0, 1, 2, 3].map(|n| (self.radii[n] - corner[n]).max(0.0)));
                let e = [p[1] - r[1], r[2] - p[0], r[3] - p[1], p[0] - r[0]];
                let mut best = (f32::MAX, c);
                for (n, color) in [c, self.color2, self.p2, self.left].into_iter().enumerate() {
                    let near = if w[n] > 0.0 { e[n] / w[n] } else { 1e9 };
                    if near < best.0 { best = (near, color); }
                }
                let c = best.1;
                [c[0], c[1], c[2], c[3] * cover(d, px) * (1.0 - cover(inner, px))]
            }
            kind::GRID => {
                if p[0] < r[0] || p[1] < r[1] || p[0] >= r[2] || p[1] >= r[3] { return [0.0; 4]; }
                let cell = [((p[0] - self.p0[0]) / self.p2[0]).floor(), ((p[1] - self.p0[1]) / self.p2[0]).floor()];
                let d = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]].into_iter().fold(1e6f32, |d, k| {
                    let at = [self.p0[0] + (cell[0] + k[0]) * self.p2[0], self.p0[1] + (cell[1] + k[1]) * self.p2[0]];
                    d.min(sd_rect(p, [at[0], at[1], at[0] + self.p2[1], at[1] + self.p2[1]], [0.0; 4]))
                });
                faded(cover(d, px))
            }
            kind::SHADOW => {
                let [x, y, blur, spread] = self.p0;
                let sigma = (blur * blur + 0.25 * px * px).sqrt();
                let shape = [r[0] + x, r[1] + y, r[2] + x, r[3] + y];
                let by = if self.flags & flags::shadow::INNER == 0 { spread } else { -spread };
                let d = sd_rect(p, [shape[0] - by, shape[1] - by, shape[2] + by, shape[3] + by], self.radii.map(|v| (v + by).max(0.0)));
                let soft = blurred(d, sigma);
                faded(if self.flags & flags::shadow::INNER == 0 { soft } else { cover(sd_rect(p, r, self.radii), px) * (1.0 - soft) })
            }
            _ => {
                let round = self.flags & flags::stroke::ROUND != 0;
                let q = [p[0] - r[0], p[1] - r[1]];
                let d = match self.kind {
                    kind::LINE => {
                        let e = [r[2] - r[0], r[3] - r[1]];
                        let len = length(e);
                        let dir = if len > 1e-6 { [e[0] / len, e[1] / len] } else { [1.0, 0.0] };
                        stroke(dot(q, dir), dot(q, [-dir[1], dir[0]]), len, self.width, self.p2, round)
                    }
                    kind::ARC => {
                        let sweep = self.p0[1].abs();
                        let mut angle = q[1].atan2(q[0]) - self.p0[0];
                        if self.p0[1] < 0.0 { angle = -angle; }
                        angle = wrap(angle, TAU);
                        if angle > sweep + (TAU - sweep) * 0.5 { angle -= TAU; }
                        stroke(angle * r[2], length(q) - r[2], sweep * r[2], self.width, self.p2, round)
                    }
                    _ => sd_bezier(p, [r[0], r[1]], [self.p0[0], self.p0[1]], [r[2], r[3]]) - self.width * 0.5,
                };
                faded(cover(d, px))
            }
        }
    }

    fn uv_at(&self, p: V2) -> V2 {
        [0, 1].map(|n| self.uv[n] + (p[n] - self.rect[n]) / (self.rect[n + 2] - self.rect[n]).max(1e-6) * (self.uv[n + 2] - self.uv[n]))
    }

    fn mask(&self, uv: V2) -> f32 {
        let at = |uv: V2| self.texels.mask([(uv[0] * self.texels.width as f32).floor() as i32, (uv[1] * self.texels.height as f32).floor() as i32]);
        if self.flags & flags::mask::LIGHT == 0 { return at(uv); }
        let own = |uv: V2| if uv[0] >= self.uv[0] && uv[1] >= self.uv[1] && uv[0] < self.uv[2] && uv[1] < self.uv[3] { at(uv) } else { 0.0 };
        let (tx, ty) = (1.0 / self.texels.width as f32, 1.0 / self.texels.height as f32);
        let across = own([uv[0] - tx, uv[1]]).max(own([uv[0] + tx, uv[1]]));
        let down = own([uv[0], uv[1] - ty]).max(own([uv[0], uv[1] + ty]));
        (own(uv) + self.light * (across + ((self.p0[0] - 16.0) * 0.25).clamp(0.0, 1.0) * down)).min(1.0)
    }

    /// Row y of this over a target row that starts at pixel 0.
    fn row(&self, y: i32, left: i32, right: i32, row: &mut [u32], origin: i32) {
        let (left, right) = (left.max(self.bounds[0]), right.min(self.bounds[2]));
        if left >= right { return; }
        let (first, last) = if self.kind == kind::RECT { self.inside(y, left, right) } else { (right, right) };
        for x in (left..first).chain(last..right) {
            let p = self.point(x, y);
            if !self.straight && (p[0] < self.quad[0] || p[1] < self.quad[1] || p[0] >= self.quad[2] || p[1] >= self.quad[3]) { continue; }
            let clip = self.clipped(p, x, y);
            if clip <= 0.0 { continue; }
            let c = self.shade(p);
            blend(&mut row[(x - origin) as usize], c, c[3] * clip * self.opacity);
        }
        if first >= last { return; }
        let row = &mut row[(first - origin) as usize..(last - origin) as usize];
        // The colour is one along the row unless a gradient has a part across it.
        if self.flags & 3 == 0 || self.flags & 3 == 1 && self.p0[2] == self.p0[0] {
            let c = self.fill(self.point(first, y));
            let alpha = c[3] * self.opacity;
            if alpha >= 1.0 { row.fill(pack(c)); } else { for d in row { blend(d, c, alpha); } }
        } else {
            for (n, d) in row.iter_mut().enumerate() {
                let c = self.fill(self.point(first + n as i32, y));
                blend(d, c, c[3] * self.opacity);
            }
        }
    }
}

impl Texels<'_> {
    fn index(&self, at: [i32; 2]) -> usize {
        at[1].clamp(0, self.height as i32 - 1) as usize * self.width as usize + at[0].clamp(0, self.width as i32 - 1) as usize
    }
    fn mask(&self, at: [i32; 2]) -> f32 { self.bytes.get(self.index(at)).map_or(0.0, |v| f32::from(*v) / 255.0) }
    fn color(&self, at: [i32; 2]) -> V4 {
        let n = self.index(at) * 4;
        self.bytes.get(n..n + 4).map_or([0.0; 4], |t| unorm(if self.blue { [t[2], t[1], t[0], t[3]] } else { [t[0], t[1], t[2], t[3]] }))
    }
    /// Linear, without the smaller levels a minified picture has on the GPU.
    fn smooth(&self, uv: V2) -> V4 {
        let at = [uv[0] * self.width as f32 - 0.5, uv[1] * self.height as f32 - 0.5];
        let base = [at[0].floor(), at[1].floor()];
        let part = [at[0] - base[0], at[1] - base[1]];
        let (x, y) = (base[0] as i32, base[1] as i32);
        let [a, b, c, d] = [[x, y], [x + 1, y], [x, y + 1], [x + 1, y + 1]].map(|at| self.color(at));
        [0, 1, 2, 3].map(|n| {
            let (top, bottom) = (a[n] + (b[n] - a[n]) * part[0], c[n] + (d[n] - c[n]) * part[0]);
            top + (bottom - top) * part[1]
        })
    }
}

fn pack(c: V4) -> u32 {
    let byte = |v: f32| (v * 255.0 + 0.5) as u32;
    0xff00_0000 | byte(c[0]) << 16 | byte(c[1]) << 8 | byte(c[2])
}
#[inline(always)]
fn blend(d: &mut u32, c: V4, alpha: f32) {
    if alpha <= 0.0 { return; }
    let keep = 1.0 - alpha;
    let mix = |v: f32, shift: u32| (v * alpha * 255.0 + (*d >> shift & 255) as f32 * keep + 0.5) as u32;
    *d = 0xff00_0000 | mix(c[0], 16) << 16 | mix(c[1], 8) << 8 | mix(c[2], 0);
}

fn dot(a: V2, b: V2) -> f32 { a[0] * b[0] + a[1] * b[1] }
fn length(a: V2) -> f32 { dot(a, a).sqrt() }
fn wrap(x: f32, y: f32) -> f32 { x - y * (x / y).floor() }
fn cover(d: f32, px: f32) -> f32 { (0.5 - d / px).clamp(0.0, 1.0) }
fn sd_rect(p: V2, r: V4, radii: V4) -> f32 {
    let size = [(r[2] - r[0]) * 0.5, (r[3] - r[1]) * 0.5];
    let q = [p[0] - (r[0] + r[2]) * 0.5, p[1] - (r[1] + r[3]) * 0.5];
    let radius = match (q[0] < 0.0, q[1] < 0.0) { (true, true) => radii[0], (true, false) => radii[3], (false, true) => radii[1], (false, false) => radii[2] };
    let radius = radius.min(size[0].min(size[1]));
    let d = [q[0].abs() - size[0] + radius, q[1].abs() - size[1] + radius];
    length([d[0].max(0.0), d[1].max(0.0)]) + d[0].max(d[1]).min(0.0) - radius
}
fn sd_triangle(p: V2, corners: [V2; 3]) -> f32 {
    let sub = |a: V2, b: V2| [a[0] - b[0], a[1] - b[1]];
    let [a, b, c] = corners;
    let edges = [sub(b, a), sub(c, b), sub(a, c)];
    let side = (edges[0][0] * edges[2][1] - edges[0][1] * edges[2][0]).signum();
    let mut d = [f32::MAX; 2];
    for (e, corner) in edges.into_iter().zip(corners) {
        let v = sub(p, corner);
        let along = (dot(v, e) / dot(e, e)).clamp(0.0, 1.0);
        let q = [v[0] - e[0] * along, v[1] - e[1] * along];
        d = [d[0].min(dot(q, q)), d[1].min(side * (v[0] * e[1] - v[1] * e[0]))];
    }
    -d[0].sqrt() * d[1].signum()
}
fn blurred(d: f32, sigma: f32) -> f32 {
    let x = d / (sigma * 1.4142136);
    let a = x.abs();
    let mut t = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    t *= t;
    0.5 - 0.5 * x.signum() * (1.0 - 1.0 / (t * t))
}
fn stroke(s: f32, t: f32, len: f32, w: f32, dash: V4, round: bool) -> f32 {
    let (mut lo, mut hi) = (0.0f32, len);
    let period = dash[0] + dash[1];
    if dash[0] > 0.0 && period > 0.0 {
        let mut m = wrap(s + dash[2], period);
        if m > dash[0] + dash[1] * 0.5 { m -= period; }
        lo = (s - m).max(0.0);
        hi = (s - m + dash[0]).min(len);
    }
    if hi < lo { return 1e6; }
    let along = (lo - s).max(s - hi);
    if round { length([along.max(0.0), t]) - w * 0.5 } else { along.max(t.abs() - w * 0.5) }
}
/// Distance to the quadratic bezier a-b-c (Inigo Quilez, MIT).
fn sd_bezier(p: V2, from: V2, by: V2, to: V2) -> f32 {
    let a = [by[0] - from[0], by[1] - from[1]];
    let b = [from[0] - 2.0 * by[0] + to[0], from[1] - 2.0 * by[1] + to[1]];
    let d = [from[0] - p[0], from[1] - p[1]];
    if dot(b, b) < 1e-6 {
        let e = [to[0] - from[0], to[1] - from[1]];
        let t = (-dot(d, e) / dot(e, e).max(1e-12)).clamp(0.0, 1.0);
        return length([d[0] + e[0] * t, d[1] + e[1] * t]);
    }
    let away = |t: f32| {
        let t = t.clamp(0.0, 1.0);
        let e = [d[0] + (a[0] * 2.0 + b[0] * t) * t, d[1] + (a[1] * 2.0 + b[1] * t) * t];
        dot(e, e)
    };
    let k = 1.0 / dot(b, b);
    let (kx, ky, kz) = (k * dot(a, b), k * (2.0 * dot(a, a) + dot(d, b)) / 3.0, k * dot(d, a));
    let e = ky - kx * kx;
    let q = kx * (2.0 * kx * kx - 3.0 * ky) + kz;
    let h = q * q + 4.0 * e * e * e;
    if h >= 0.0 {
        let h = h.sqrt();
        away(((h - q) * 0.5).cbrt() + ((-h - q) * 0.5).cbrt() - kx).sqrt()
    } else {
        let z = (-e).sqrt();
        let v = (q / (e * z * 2.0)).acos() / 3.0;
        let (m, n) = (v.cos(), v.sin() * 1.7320508);
        away((m + m) * z - kx).min(away((-n - m) * z - kx)).sqrt()
    }
}

/// A backdrop blur's result, straight from the pixels under it.
struct Backdrop { layer: usize, at: usize, instance: Instance, size: [u32; 2], bytes: Vec<u8> }

/// Calls "work" with every number below a count, each at once with the others if it can, and returns when all calls have. Work left
/// undone by a call is done by the others, so some may be left out, but never the first.
pub type Crew = dyn Fn(usize, &(dyn Fn(usize) + Sync));

/// A crew of threads that live for one picture.
pub fn threads(count: usize, work: &(dyn Fn(usize) + Sync)) {
    std::thread::scope(|scope| {
        for n in 1..count {
            // The others do its part when a thread cannot start.
            let _ = std::thread::Builder::new().name("first-picture".into()).spawn_scoped(scope, move || work(n));
        }
        work(0);
    });
}

/// Paints the whole scene into a target of 32-bit pixels with blue in the lowest byte, "stride" bytes a row.
pub fn paint(scene: &Scene<'_>, size: [u32; 2], stride: usize, target: &mut [u8], crew: &Crew) {
    let [width, height] = size.map(|v| v as usize);
    if width == 0 || height == 0 { return; }
    assert!(stride >= width * 4 && target.len() >= stride * (height - 1) + width * 4, "the target is smaller than its size");
    let extent = [width as i32, height as i32];
    let count = scene.layers.iter().map(|l| l.instances.len()).sum::<usize>() + scene.blurs.len();
    let mut prims: Vec<Prim<'_>> = Vec::with_capacity(count);
    let mut backdrops: Vec<Backdrop> = Vec::with_capacity(scene.blurs.len());
    // The blurs come first, each from what is painted under it; the bands then only draw their results.
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(16).min(1 + width * height / 100_000);
    for blur in scene.blurs {
        if let Some(b) = backdrop(scene, blur, extent, &backdrops, crew, threads) { backdrops.push(b); }
    }
    gather(scene, extent, &backdrops, usize::MAX, usize::MAX, &mut prims);
    const ROWS: usize = 16;
    let bands = Mutex::new(target.chunks_mut(stride * ROWS).take(height.div_ceil(ROWS)).enumerate());
    each(crew, threads, width * ROWS, &|pixels| {
        loop {
            let Some((band, out)) = bands.lock().unwrap_or_else(PoisonError::into_inner).next() else { break };
            let top = band * ROWS;
            let rows = ROWS.min(height - top);
            region(&prims, scene.ground, [0, top as i32, extent[0], (top + rows) as i32], pixels);
            for (row, out) in pixels.chunks_exact(width).take(rows).zip(out.chunks_mut(stride)) {
                for (pixel, out) in row.iter().zip(out.chunks_exact_mut(4)) { out.copy_from_slice(&pixel.to_le_bytes()); }
            }
        }
    });
}

/// Runs "work" on so many threads at once; each takes its share itself and gets "room" zeros to work in. They are allocated here
/// and at once: what a thread allocates stays in a heap of its own that glibc keeps after the thread, 4 MB for a 4K picture.
fn each(crew: &Crew, threads: usize, room: usize, work: &(dyn Fn(&mut [u32]) + Sync)) {
    let mut rooms = vec![0u32; threads * room];
    let rooms: Vec<Mutex<&mut [u32]>> = rooms.chunks_exact_mut(room.max(1)).map(Mutex::new).collect();
    crew(threads, &|n| if let Some(room) = rooms.get(n) { work(&mut room.lock().unwrap_or_else(PoisonError::into_inner)) });
}

/// The instances below (layer, at) after the vertex stage, in drawing order.
fn gather<'a>(scene: &Scene<'a>, extent: [i32; 2], backdrops: &'a [Backdrop], layer: usize, at: usize, out: &mut Vec<Prim<'a>>) {
    let still = View::IDENTITY;
    for (index, l) in scene.layers.iter().enumerate().take(layer.saturating_add(1)) {
        let mut breaks = l.breaks.iter().peekable();
        let mut texels = scene.atlases[1];
        let end = if index == layer { at.min(l.instances.len()) } else { l.instances.len() };
        for (n, i) in l.instances[..end].iter().enumerate() {
            for b in backdrops.iter().filter(|b| b.layer == index && b.at == n) {
                out.extend(Prim::new(&b.instance, &still, scene.scale, extent, Texels { bytes: &b.bytes, width: b.size[0], height: b.size[1], blue: false }, &scene.atlases));
            }
            while let Some(b) = breaks.next_if(|b| b.at_instance as usize <= n) {
                texels = if b.image == ATLAS { scene.atlases[1] } else { l.images.get(b.image as usize).copied().unwrap_or_default() };
            }
            if i.kind == kind::IMAGE && i.flags & 2 == 0 && texels.bytes.is_empty() { continue; }
            let view = scene.views.get(usize::from(i.view)).unwrap_or(&still);
            out.extend(Prim::new(i, view, scene.scale, extent, texels, &scene.atlases));
        }
    }
}

/// Paints [left, top, right, bottom] of the scene into rows of exactly its width.
fn region(prims: &[Prim<'_>], ground: [u8; 3], area: [i32; 4], pixels: &mut [u32]) {
    let [left, top, right, bottom] = area;
    let width = (right - left) as usize;
    let ground = u32::from_be_bytes([255, ground[0], ground[1], ground[2]]);
    pixels[..width * (bottom - top) as usize].fill(ground);
    for prim in prims {
        for y in top.max(prim.bounds[1])..bottom.min(prim.bounds[3]) {
            let row = (y - top) as usize * width;
            prim.row(y, left, right, &mut pixels[row..row + width], left);
        }
    }
}

/// blur.frag: blocks of 2 or 4 pixels averaged, then a gaussian across and one down.
fn backdrop(scene: &Scene<'_>, blur: &BlurOut, extent: [i32; 2], below: &[Backdrop], crew: &Crew, threads: usize) -> Option<Backdrop> {
    let (scale, r) = (scene.scale, blur.rect);
    if !(blur.sigma > 0.0) || (blur.at_instance as usize) >= scene.layers.get(blur.layer)?.instances.len() { return None; }
    let low = |v: f32, most: i32| (v * scale).floor().clamp(0.0, most as f32) as i32;
    let high = |v: f32, most: i32| (v * scale).ceil().clamp(0.0, most as f32) as i32;
    let [x0, y0, x1, y1] = [low(r.x, extent[0]), low(r.y, extent[1]), high(r.x + r.w, extent[0]), high(r.y + r.h, extent[1])];
    if x0 >= x1 || y0 >= y1 { return None; }
    let sigma = blur.sigma * scale;
    let down = if sigma < 6.0 { 2 } else { 4 };
    let (w, h) = (((x1 - x0) / down).max(1), ((y1 - y0) / down).max(1));
    let sigma = sigma / down as f32;
    let radius = (sigma * 3.0).ceil().clamp(1.0, 32.0) as i32;
    let weights: Vec<f32> = (0..=radius).map(|k| (-0.5 * (k * k) as f32 / (sigma * sigma)).exp()).collect();
    let total = weights[0] + 2.0 * weights[1..].iter().sum::<f32>();
    let halo = radius * down + down;
    let (left, right) = ((x0 - halo).max(0), (x1 + halo).min(extent[0]));
    let mut prims = Vec::new();
    gather(scene, extent, below, blur.layer, blur.at_instance as usize, &mut prims);
    let across = (right - left) as usize;
    // The first pixel of block n of an area. In the middle of an odd length it falls between two pixels, where the
    // shader's rounding decides; the GPUs tested take the lower one.
    let block = |n: i32, count: i32, from: i32, to: i32| {
        let at = from as f32 + (n as f32 + 0.5) * (to - from) as f32 / count as f32;
        (at - 0.5 * down as f32 + 0.499).floor() as i32
    };
    let cells = w as usize * h as usize;
    let mut first = vec![[0.0f32; 3]; cells];
    let rows = Mutex::new(first.chunks_exact_mut(w as usize).enumerate());
    let block_rows = across * down as usize;
    each(crew, threads.min(1 + cells / 4_000), block_rows + 3 * (across + 1), &|room| {
        let (pixels, sums) = room.split_at_mut(block_rows);
        let sums = sums.as_chunks_mut::<3>().0;
        loop {
            let Some((j, out)) = rows.lock().unwrap_or_else(PoisonError::into_inner).next() else { break };
            let y = block(j as i32, h, y0, y1).clamp(0, (extent[1] - down).max(0));
            region(&prims, scene.ground, [left, y, right, (y + down).min(extent[1])], pixels);
            // Running sums along the row of columns, so that a block at any place is one subtraction.
            for x in 0..across {
                let mut sum = sums[x];
                for row in 0..down as usize {
                    let p = pixels[row * across + x];
                    sum = [sum[0] + (p >> 16 & 255), sum[1] + (p >> 8 & 255), sum[2] + (p & 255)];
                }
                sums[x + 1] = sum;
            }
            for i in 0..w {
                let center = block(i, w, x0, x1) - left;
                let mut color = [0.0f32; 3];
                for k in -radius..=radius {
                    let at = (center + k * down).clamp(0, across as i32 - down) as usize;
                    let (a, b) = (sums[at], sums[at + down as usize]);
                    let weight = weights[k.unsigned_abs() as usize];
                    for n in 0..3 { color[n] += weight * (b[n] - a[n]) as f32; }
                }
                let share = 1.0 / (total * (down * down) as f32 * 255.0);
                out[i as usize] = color.map(|v| v * share);
            }
        }
    });
    let mut bytes = vec![255u8; cells * 4];
    let rows = Mutex::new(bytes.chunks_exact_mut(w as usize * 4).enumerate());
    each(crew, threads.min(1 + cells / 16_000), 3 * w as usize, &|room| {
        let sums = room.as_chunks_mut::<3>().0;
        loop {
            let Some((j, out)) = rows.lock().unwrap_or_else(PoisonError::into_inner).next() else { break };
            sums.fill([0; 3]);
            for k in -radius..=radius {
                let row = (j as i32 + k).clamp(0, h - 1) as usize * w as usize;
                let weight = weights[k.unsigned_abs() as usize] / total;
                for (sum, c) in sums.iter_mut().zip(&first[row..row + w as usize]) { for n in 0..3 { sum[n] = (f32::from_bits(sum[n]) + weight * c[n]).to_bits(); } }
            }
            for (c, out) in sums.iter().zip(out.chunks_exact_mut(4)) {
                let c = c.map(f32::from_bits);
                let gray = c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722;
                let c = c.map(|v| ((gray + (v - gray) * blur.saturation).clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
                out[..3].copy_from_slice(&c);
            }
        }
    });
    let alpha = (255.0 * blur.opacity.clamp(0.0, 1.0)).round() as u8;
    let clip = [r.x.floor(), r.y.floor(), (r.x + r.w).ceil(), (r.y + r.h).ceil()].map(|v| v as i16);
    let instance = Instance::image([x0, y0, x1, y1].map(|v| v as f32 / scale), [0.0, 0.0, 1.0, 1.0], [alpha; 4])
        .clip(clip, blur.radii.iter().fold(0.0, |a: f32, r| a.max(*r)));
    Some(Backdrop { layer: blur.layer, at: blur.at_instance as usize, instance, size: [w as u32, h as u32], bytes })
}
