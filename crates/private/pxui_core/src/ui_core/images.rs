//! Host images whose pixels change on their own (a compositor's windows): their damage, and what an opaque one hides.
use super::{Image, Instance, Rect, Ui, half};
use crate::draw::{flags, kind, NO_CLIP};
use pxui_types::View;

/// The window points `i` certainly hides everything below it in: an opaque image under a view that only moves it, rounded
/// inwards to device pixels and past its rounded corners. Empty for anything else.
pub fn opaque_cover(i: &Instance, view: &View, scale: f32) -> Rect {
    if i.kind != kind::IMAGE || i.flags & flags::image::OPAQUE == 0 || i.color[3] != 255
        || view.opacity < 1.0 || view.scale != 1.0 || view.transform != View::IDENTITY.transform { return Rect::default(); }
    let [x, y] = view.offset;
    let moved = |[x0, y0, x1, y1]: [f32; 4], radius: f32| {
        let r = radius * 0.3;
        [x0 + r + x, y0 + r + y, x1 - r + x, y1 - r + y]
    };
    let within = |a: [f32; 4], b: [f32; 4]| [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    let mut cover = within(moved(i.rect, i.radii.iter().fold(0.0, |r, &c| half(c).max(r))), view.clip);
    if i.clip != NO_CLIP { cover = within(cover, moved(i.clip.map(f32::from), half(i.clip_radius))); }
    let [x0, y0] = [cover[0], cover[1]].map(|v| (v * scale).ceil() / scale);
    let [x1, y1] = [cover[2], cover[3]].map(|v| (v * scale).floor() / scale);
    if x1 > x0 && y1 > y0 { Rect::new(x0, y0, x1 - x0, y1 - y0) } else { Rect::default() }
}

fn contains(a: Rect, b: Rect) -> bool {
    b.x >= a.x && b.y >= a.y && b.x + b.w <= a.x + a.w && b.y + b.h <= a.y + a.h
}

impl Ui {
    /// New pixels in `rects` (texels; none: all of it) of the images `matches` picks, with the Ui unchanged: damages where they
    /// show and says whether any of it can be seen. What an opaque image above hides is no damage.
    pub fn damage_image(&mut self, matches: &dyn Fn(&Image) -> bool, rects: &[Rect]) -> bool {
        let scale = self.density as f32;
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

    fn table_view(&self, index: u16) -> View {
        self.view_out.iter().find(|(at, _)| *at == index).map_or(View::IDENTITY, |(_, v)| View {
            offset: v.offset, opacity: v.opacity, clip: v.clip, scale: v.scale, transform: v.transform, pivot: v.pivot,
        })
    }

    /// Where `i` shows in the window; `None` when it does not.
    fn shown_rect(&self, i: &Instance) -> Option<Rect> {
        let window = Rect::new(0.0, 0.0, self.view_w, self.view_h);
        let r = super::bounds(i)?;
        let r = if i.view == 0 { r } else {
            let v = &self.views[self.index_owner[i.view as usize] as usize];
            if self.table_view(i.view).opacity <= 0.0 { return None; }
            v.cover(Rect::new(r.x + v.shift.0, r.y + v.shift.1, r.w, r.h)).intersect(v.outer)
        }.intersect(window);
        (r.w > 0.0 && r.h > 0.0).then_some(r)
    }

    /// Whether one opaque image painted after instance `at` of layer `l` hides all of `shown`.
    fn hidden_above(&self, l: usize, at: usize, shown: Rect, scale: f32) -> bool {
        self.draw[l..self.draw_len].iter().enumerate().any(|(above, layer)| {
            let after = if above == 0 { at + 1 } else { 0 };
            layer.breaks.iter().enumerate().any(|(b, start)| {
                let to = layer.breaks.get(b + 1).map_or(layer.instances.len(), |b| b.at_instance as usize).min(layer.instances.len());
                start.image != crate::draw::ATLAS && layer.instances.get((start.at_instance as usize).max(after)..to).is_some_and(|run| run.iter().any(|i| {
                    i.kind == kind::IMAGE && i.flags & flags::image::OPAQUE != 0 && contains(opaque_cover(i, &self.table_view(i.view), scale), shown)
                }))
            })
        })
    }
}
