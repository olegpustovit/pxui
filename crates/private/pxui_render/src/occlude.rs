//! Opaque images (a compositor's windows) and the fills around them hide what is painted below them: it is not drawn.

use pxui_core::draw::{kind, Instance};
use pxui_core::ui_core::{image_pixels, opaque_cover, opaque_image, Pixels, Uncovered};

use crate::{Break, View};

/// How many of a batch's topmost covers count.
const LIMIT: usize = 64;

pub(crate) struct Occluders {
    /// From the top down.
    covers: [(u32, Pixels); LIMIT],
    len: usize,
    /// Backdrop blurs read what is below them, so an image hides nothing that a blur under it samples.
    lowest: [u32; LIMIT],
}

impl Default for Occluders {
    fn default() -> Self { Occluders { covers: [(0, [0; 4]); LIMIT], len: 0, lowest: [0; LIMIT] } }
}

type Part<'a> = (u32, &'a [Instance], &'a [(u32, u32)]);

fn instance<'a>(parts: &[Part<'a>], mut at: usize) -> Option<&'a Instance> {
    for part in parts {
        if at < part.1.len() { return Some(&part.1[at]); }
        at -= part.1.len();
    }
    None
}

impl Occluders {
    pub(crate) fn collect(&mut self, parts: &[Part], breaks: &[Break], splits: &[u32], excluded: &[u32], views: &[View], scale: f32) {
        self.len = 0;
        let len: usize = parts.iter().map(|p| p.1.len()).sum();
        // Only a batch with opaque images is worth the look at every fill.
        let windows = breaks.iter().enumerate().any(|(k, start)| start.texture.is_some()
            && (start.at_instance as usize..breaks.get(k + 1).map_or(len, |b| b.at_instance as usize)).any(|at| instance(parts, at).is_some_and(opaque_image)));
        if !windows { return; }
        let mut end = len;
        for part in parts.iter().rev() {
            let start = end - part.1.len();
            for (at, i) in (start..end).zip(part.1).rev().filter(|(_, i)| matches!(i.kind, kind::IMAGE | kind::RECT)) {
                let cover = opaque_cover(i, &views[i.view as usize], scale);
                if cover == [0; 4] { continue; }
                // A promoted image still covers what is below it; one without a texture shows nothing.
                if excluded.binary_search(&(at as u32)).is_ok()
                    && breaks[..breaks.partition_point(|b| b.at_instance as usize <= at)].last().is_none_or(|b| b.texture.is_none()) { continue; }
                if self.len == LIMIT { return; }
                self.covers[self.len] = (at as u32, cover);
                self.lowest[self.len] = splits.iter().copied().filter(|&split| split as usize <= at).max().unwrap_or(0);
                self.len += 1;
            }
            end = start;
        }
    }

    /// The first instance worth drawing in the target pixels `area`: the one that completes its cover, or 0.
    pub(crate) fn floor(&self, [x, y, w, h]: [u32; 4]) -> u32 {
        let area = [x as i32, y as i32, (x + w) as i32, (y + h) as i32];
        let mut left = Uncovered::new(area);
        // A blur painted below a cover may show elsewhere: keep everything then.
        (0..self.len).find(|&o| self.lowest[o] == 0 && left.hide(self.covers[o].1)).map_or(0, |o| self.covers[o].0)
    }

    /// Whether every instance of `from..to` is an image that the covers above together hide entirely.
    pub(crate) fn hides(&self, parts: &[Part], from: usize, to: usize, views: &[View], scale: f32) -> bool {
        if self.len == 0 || to - from > 8 { return false; }
        (from..to).all(|at| {
            let Some(i) = instance(parts, at).filter(|i| i.kind == kind::IMAGE) else { return false; };
            let Some(shown) = image_pixels(i, &views[i.view as usize], scale) else { return false; };
            let mut left = Uncovered::new(shown);
            (0..self.len).any(|o| self.covers[o].0 as usize > at && self.lowest[o] as usize <= at && left.hide(self.covers[o].1))
        })
    }
}
