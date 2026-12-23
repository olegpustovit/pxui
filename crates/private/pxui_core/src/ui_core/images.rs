//! Host images whose pixels change on their own (a compositor's windows): their damage, and what an opaque one hides.
use super::{Image, Instance, Rect, Ui, half};
use crate::draw::{flags, kind, NO_CLIP};
use pxui_types::View;

/// A box in device pixels: left, top, right, bottom.
pub type Pixels = [i32; 4];

/// Coverage of a pixel too small to see, and more than `points * scale` is off by.
const SLIVER: f32 = 1.0 / 256.0;

fn inwards(edges: [f32; 4]) -> Pixels {
    let [x0, y0, x1, y1] = edges;
    [(x0 - SLIVER).ceil() as i32, (y0 - SLIVER).ceil() as i32, (x1 + SLIVER).floor() as i32, (y1 + SLIVER).floor() as i32]
}

fn outwards(edges: [f32; 4]) -> Pixels {
    let [x0, y0, x1, y1] = edges;
    [(x0 + SLIVER).floor() as i32, (y0 + SLIVER).floor() as i32, (x1 - SLIVER).ceil() as i32, (y1 - SLIVER).ceil() as i32]
}

fn within(a: [f32; 4], b: [f32; 4]) -> [f32; 4] { [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])] }

/// The image's edges in device pixels at `offset`, where the vertex stage puts them: `flags::image::PIXELS` on whole ones.
fn edges(i: &Instance, offset: [f32; 2], scale: f32) -> [f32; 4] {
    let [x0, y0, x1, y1] = i.rect;
    if i.flags & flags::image::PIXELS == 0 {
        return [(x0 + offset[0]) * scale, (y0 + offset[1]) * scale, (x1 + offset[0]) * scale, (y1 + offset[1]) * scale];
    }
    let whole = |v: f32| (v * scale + 0.5).floor();
    let start = |from: f32, to: f32, size: f32| whole(from).min((to * scale - SLIVER).ceil() - size);
    let (w, h) = (whole(x1 - x0), whole(y1 - y0));
    let (x, y) = (start(x0 + offset[0], x1 + offset[0], w), start(y0 + offset[1], y1 + offset[1], h));
    [x, y, x + w, y + h]
}

fn only_moves(view: &View) -> bool { view.scale == 1.0 && view.transform == View::IDENTITY.transform }

/// The device pixels an image may touch, before clipping. None under a view that scales or turns it.
pub fn image_pixels(i: &Instance, view: &View, scale: f32) -> Option<Pixels> {
    only_moves(view).then(|| outwards(edges(i, view.offset, scale)))
}

/// Whether an image's opaque texels hide what is below it.
pub fn opaque_image(i: &Instance) -> bool { i.kind == kind::IMAGE && i.flags & flags::image::OPAQUE != 0 && i.color[3] == 255 }

/// The device pixels `i` certainly hides everything below it in: an opaque image or a plain opaque fill of some size (a
/// window's title bar) under a view that only moves it, inside its border and rounded corners. Empty for anything else.
pub fn opaque_cover(i: &Instance, view: &View, scale: f32) -> Pixels {
    let image = opaque_image(i);
    // Smaller fills are rows and buttons: they hide no window and would crowd out what does.
    let fill = i.kind == kind::RECT && i.color[3] == 255 && i.flags & 7 == 0 && i.rect[2] - i.rect[0] >= 64.0 && i.rect[3] - i.rect[1] >= 16.0;
    if !(image || fill) || view.opacity < 1.0 || !only_moves(view) { return [0; 4]; }
    let inset = |[x0, y0, x1, y1]: [f32; 4], points: f32| { let r = points * scale; [x0 + r, y0 + r, x1 - r, y1 - r] };
    let pixels = image && i.flags & flags::image::PIXELS != 0;
    let border = if fill { half(i.width).max(0.0) } else { 0.0 };
    let edges = if fill { edges(&Instance { flags: 0, ..*i }, view.offset, scale) } else { edges(i, view.offset, scale) };
    let mut cover = inset(edges, border + i.radii.iter().fold(0.0, |r, &c| half(c).max(r)) * 0.3);
    let clip = |edges: [f32; 4]| if pixels { outwards(edges).map(|v| v as f32) } else { edges };
    cover = within(cover, clip(view.clip.map(|v| v * scale)));
    if i.clip != NO_CLIP {
        let [x0, y0, x1, y1] = i.clip.map(f32::from);
        let [x, y] = view.offset;
        cover = within(cover, inset(clip([x0 + x, y0 + y, x1 + x, y1 + y].map(|v| v * scale)), half(i.clip_radius) * 0.3));
    }
    let cover = inwards(cover);
    if cover[2] > cover[0] && cover[3] > cover[1] { cover } else { [0; 4] }
}

/// What is left to see of a box as covers are laid over it.
pub struct Uncovered {
    parts: [Pixels; 32],
    len: usize,
}

impl Uncovered {
    /// All of `area`.
    pub fn new(area: Pixels) -> Uncovered {
        let mut parts = [[0; 4]; 32];
        parts[0] = area;
        Uncovered { parts, len: usize::from(area[2] > area[0] && area[3] > area[1]) }
    }

    /// Takes away what `cover` hides and says whether nothing is left. A shape too intricate to keep counts as visible.
    pub fn hide(&mut self, cover: Pixels) -> bool {
        let (parts, len) = (self.parts, self.len);
        self.len = 0;
        for (at, &[x0, y0, x1, y1]) in parts[..len].iter().enumerate() {
            let [cx0, cy0, cx1, cy1] = [cover[0].max(x0), cover[1].max(y0), cover[2].min(x1), cover[3].min(y1)];
            let mut rest = [[x0, y0, x1, y1], [0; 4], [0; 4], [0; 4]];
            if cx0 < cx1 && cy0 < cy1 {
                let around = [[x0, y0, x1, cy0], [x0, cy1, x1, y1], [x0, cy0, cx0, cy1], [cx1, cy0, x1, cy1]];
                let pieces = around.iter().filter(|p| p[0] < p[2] && p[1] < p[3]).count();
                // Every part still to come needs its place.
                if self.len + pieces + (len - at - 1) <= self.parts.len() { rest = around; }
            }
            for part in rest.into_iter().filter(|p| p[0] < p[2] && p[1] < p[3]) {
                self.parts[self.len] = part;
                self.len += 1;
            }
        }
        self.len == 0
    }
}

impl Ui {
    /// New pixels in `rects` (texels; none: all of it) of the images `matches` picks, with the Ui unchanged: damages where they
    /// show and says whether any of it can be seen. What an opaque image above hides is no damage.
    pub fn damage_image(&mut self, matches: &dyn Fn(&Image) -> bool, rects: &[Rect]) -> bool {
        let scale = self.pixel_scale;
        let mut seen = false;
        for l in 0..self.draw_len {
            for b in 0..self.draw[l].breaks.len() {
                let layer = &self.draw[l];
                let from = layer.breaks[b].at_instance as usize;
                let to = layer.breaks.get(b + 1).map_or(layer.instances.len(), |b| b.at_instance as usize).min(layer.instances.len());
                let Some(image) = layer.images.get(layer.breaks[b].image as usize).filter(|image| matches(image)) else { continue; };
                let texels = [image.width as f32, image.height as f32];
                let whole = [Rect::new(0.0, 0.0, texels[0], texels[1])];
                for at in from..to {
                    let i = self.draw[l].instances[at];
                    if i.kind != kind::IMAGE || i.flags & flags::image::GLYPH_PAGE_2 != 0 { continue; }
                    let i = self.settled(&i);
                    let [u0, v0, u1, v1] = [i.aux[0] & 0xffff, i.aux[0] >> 16, i.aux[1] & 0xffff, i.aux[1] >> 16].map(|v| v as f32 / 65535.0);
                    if u1 <= u0 || v1 <= v0 { continue; }
                    let (sx, sy) = ((i.rect[2] - i.rect[0]) / ((u1 - u0) * texels[0]), (i.rect[3] - i.rect[1]) / ((v1 - v0) * texels[1]));
                    for r in if rects.is_empty() { &whole[..] } else { rects } {
                        // A linear sample reaches one texel past the changed ones.
                        let part = Instance { rect: [
                            i.rect[0].max(i.rect[0] + (r.x - 1.0 - u0 * texels[0]) * sx), i.rect[1].max(i.rect[1] + (r.y - 1.0 - v0 * texels[1]) * sy),
                            i.rect[2].min(i.rect[0] + (r.x + r.w + 1.0 - u0 * texels[0]) * sx), i.rect[3].min(i.rect[1] + (r.y + r.h + 1.0 - v0 * texels[1]) * sy),
                        ], radii: [0; 4], ..i };
                        if part.rect[0] >= part.rect[2] || part.rect[1] >= part.rect[3] { continue; }
                        let Some(shown) = self.shown_rect(&part) else { continue; };
                        if self.hidden_above(l, at, shown, scale) { continue; }
                        self.damage_instance(&part);
                        seen = true;
                    }
                }
            }
        }
        seen
    }

    /// Whether one of the images `matches` picks is all the window shows: opaque, its texels the window's own pixels from corner to
    /// corner, and nothing over it. A host may then show the image itself instead of a frame.
    pub fn image_alone(&self, matches: &dyn Fn(&Image) -> bool) -> bool {
        let scale = self.pixel_scale;
        if !self.blur_out.is_empty() || !self.promotion.current.is_empty() { return false; }
        for layer in self.draw[..self.draw_len].iter().rev() {
            for (at, i) in layer.instances.iter().enumerate().rev() {
                if self.shown_rect(i).is_none() { continue; }
                if !opaque_image(i) || i.color != [255; 4] || i.flags & flags::image::GLYPH_PAGE_2 != 0 { return false; }
                let Some(image) = layer.breaks.iter().rev().find(|b| b.at_instance as usize <= at).and_then(|b| layer.images.get(b.image as usize)).filter(|image| matches(image)) else { return false; };
                let (width, height) = (image.width as i32, image.height as i32);
                let shown = [self.view_w, self.view_h].map(|v| v * scale);
                return (shown[0] - width as f32).abs() < 1.0 && (shown[1] - height as f32).abs() < 1.0
                    && [i.aux[0], i.aux[1]] == [0, 0xffff_ffff]
                    && edges(i, self.table_view(i.view).offset, scale).map(|v| v.round() as i32) == [0, 0, width, height]
                    && Uncovered::new([0, 0, width, height]).hide(opaque_cover(i, &self.table_view(i.view), scale));
            }
        }
        false
    }

    fn table_view(&self, index: u16) -> View {
        self.view_out.iter().find(|(at, _)| *at == index).map_or(View::IDENTITY, |(_, v)| View {
            offset: v.offset, opacity: v.opacity, clip: v.clip, scale: v.scale, transform: v.transform, pivot: v.pivot,
        })
    }

    /// `i` with the rect it draws at, instead of the one it may move from.
    fn settled(&self, i: &Instance) -> Instance {
        let view = self.table_view(i.view);
        if i.flags & flags::image::PIXELS == 0 || !only_moves(&view) { return *i; }
        let [x, y] = view.offset;
        let [x0, y0, x1, y1] = edges(i, view.offset, self.pixel_scale).map(|v| v / self.pixel_scale);
        Instance { rect: [x0 - x, y0 - y, x1 - x, y1 - y], flags: i.flags & !flags::image::PIXELS, ..*i }
    }

    /// Where `i` shows in the window; `None` when it does not.
    fn shown_rect(&self, i: &Instance) -> Option<Rect> {
        let window = Rect::new(0.0, 0.0, self.view_w, self.view_h);
        let r = super::bounds(&self.settled(i))?;
        let r = if i.view == 0 { r } else {
            let v = &self.views[self.index_owner[i.view as usize] as usize];
            if self.table_view(i.view).opacity <= 0.0 { return None; }
            v.cover(Rect::new(r.x + v.shift.0, r.y + v.shift.1, r.w, r.h)).intersect(v.outer)
        }.intersect(window);
        (r.w > 0.0 && r.h > 0.0).then_some(r)
    }

    /// Whether the opaque images and fills painted after instance `at` of layer `l` together hide all of `shown`.
    fn hidden_above(&self, l: usize, at: usize, shown: Rect, scale: f32) -> bool {
        let shown = outwards([shown.x, shown.y, shown.x + shown.w, shown.y + shown.h].map(|v| v * scale));
        let mut left = Uncovered::new(shown);
        self.draw[l..self.draw_len].iter().enumerate().any(|(above, layer)| {
            let after = if above == 0 { at + 1 } else { 0 };
            layer.instances.get(after..).is_some_and(|run| run.iter()
                .any(|i| matches!(i.kind, kind::IMAGE | kind::RECT) && left.hide(opaque_cover(i, &self.table_view(i.view), scale))))
        })
    }
}
