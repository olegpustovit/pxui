//! Opaque images (a compositor's windows) hide what is painted below them: it is not drawn.

use pxui_core::draw::{flags, kind, Instance};
use pxui_core::geom::Rect;
use pxui_core::ui_core::opaque_cover;

use crate::{Break, View};

/// The topmost opaque images of a batch, from the top down.
const LIMIT: usize = 32;

#[derive(Default)]
pub(crate) struct Occluders {
    covers: [(u32, Rect); LIMIT],
    len: usize,
    /// Backdrop blurs read what is below them, so an image hides nothing that a blur under it samples.
    lowest: [u32; LIMIT],
}

type Part<'a> = (u32, &'a [Instance], &'a [(u32, u32)]);

fn instance<'a>(parts: &[Part<'a>], mut at: usize) -> Option<&'a Instance> {
    for part in parts {
        if at < part.1.len() { return Some(&part.1[at]); }
        at -= part.1.len();
    }
    None
}

fn contains(a: Rect, b: Rect) -> bool {
    b.x >= a.x && b.y >= a.y && b.x + b.w <= a.x + a.w && b.y + b.h <= a.y + a.h
}

impl Occluders {
    pub(crate) fn collect(&mut self, parts: &[Part], breaks: &[Break], splits: &[u32], views: &[View], scale: f32) {
        self.len = 0;
        let len: usize = parts.iter().map(|p| p.1.len()).sum();
        for (k, start) in breaks.iter().enumerate().rev() {
            if start.texture.is_none() { continue; }
            let end = breaks.get(k + 1).map_or(len, |b| b.at_instance as usize);
            for at in (start.at_instance as usize..end).rev() {
                let Some(i) = instance(parts, at).filter(|i| i.kind == kind::IMAGE && i.flags & flags::image::OPAQUE != 0) else { continue; };
                let cover = opaque_cover(i, &views[i.view as usize], scale);
                if cover.w <= 0.0 { continue; }
                if self.len == LIMIT { return; }
                self.covers[self.len] = (at as u32, cover);
                self.lowest[self.len] = splits.iter().copied().filter(|&split| split as usize <= at).max().unwrap_or(0);
                self.len += 1;
            }
        }
    }

    /// The first instance worth drawing in the target pixels `area`: the topmost image that covers all of it, or 0.
    pub(crate) fn floor(&self, [x, y, w, h]: [u32; 4], scale: f32) -> u32 {
        let [x, y, w, h] = [x, y, w, h].map(|v| v as f32 / scale);
        let area = Rect::new(x, y, w, h);
        // A blur painted below that image may show elsewhere: keep everything then.
        (0..self.len).find(|&o| self.lowest[o] == 0 && contains(self.covers[o].1, area)).map_or(0, |o| self.covers[o].0)
    }

    /// Whether every instance of `from..to` is an image that one opaque image above hides entirely.
    pub(crate) fn hides(&self, parts: &[Part], from: usize, to: usize, views: &[View], scale: f32) -> bool {
        if self.len == 0 || to - from > 8 { return false; }
        (from..to).all(|at| {
            let Some(i) = instance(parts, at).filter(|i| i.kind == kind::IMAGE) else { return false; };
            let view = &views[i.view as usize];
            if view.scale != 1.0 || view.transform != View::IDENTITY.transform { return false; }
            let [x0, y0] = [i.rect[0] + view.offset[0], i.rect[1] + view.offset[1]].map(|v| (v * scale).floor() / scale);
            let [x1, y1] = [i.rect[2] + view.offset[0], i.rect[3] + view.offset[1]].map(|v| (v * scale).ceil() / scale);
            let shown = Rect::new(x0, y0, x1 - x0, y1 - y0);
            (0..self.len).any(|o| self.covers[o].0 as usize > at && self.lowest[o] as usize <= at && contains(self.covers[o].1, shown))
        })
    }
}
