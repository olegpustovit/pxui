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

    /// What a large cover hides of a changed area is an area of its own, drawn from that cover up; only the rest is drawn from the
    /// bottom. Puts those parts, topmost first, and then `areas` into `out` and says how many there are, or 0 for nothing to cut.
    pub(crate) fn cut(&self, areas: &[[u32; 4]], out: &mut [[u32; 4]; 8]) -> usize {
        let mut len = 0;
        for (o, &(_, cover)) in self.covers[..self.len].iter().enumerate() {
            for &[x, y, w, h] in areas {
                let (x0, y0) = (cover[0].max(x as i32), cover[1].max(y as i32));
                let (x1, y1) = (cover[2].min((x + w) as i32), cover[3].min((y + h) as i32));
                if x0 >= x1 || y0 >= y1 { continue; }
                // Each part costs draw calls: a small one is not worth them. `floor` sees to an area that is hidden whole.
                let part = [x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32];
                if part == [x, y, w, h] || u64::from(part[2]) * u64::from(part[3]) * 8 < u64::from(w) * u64::from(h) { continue; }
                if self.covers[..o].iter().any(|(_, c)| c[0] <= x0 && c[1] <= y0 && c[2] >= x1 && c[3] >= y1) { continue; }
                if len + areas.len() == out.len() { break; }
                out[len] = part;
                len += 1;
            }
        }
        if len == 0 { return 0; }
        out[len..len + areas.len()].copy_from_slice(areas);
        len + areas.len()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DamageClip;

    /// Covers from the top down, over a ground and what else lies below them: (instance, edges).
    fn of(covers: &[(u32, Pixels)]) -> Occluders {
        let mut o = Occluders { len: covers.len(), ..Default::default() };
        o.covers[..covers.len()].copy_from_slice(covers);
        o
    }

    /// Pixels painted for `areas` when every instance below `top` covers the screen, and for a sample of pixels the lowest one drawn.
    fn painted(o: &Occluders, areas: &[[u32; 4]], top: u32) -> (u64, Box<dyn Fn(u32, u32) -> Option<u32>>) {
        let mut cut = [[0; 4]; 8];
        let count = o.cut(areas, &mut cut);
        let rects = if count > 0 { cut[..count].to_vec() } else { areas.to_vec() };
        let clip = DamageClip::new(&rects);
        let pieces: Vec<_> = (0..rects.len()).flat_map(|at| clip.rect(at).iter().map(|&p| (p, o.floor(rects[at]))).collect::<Vec<_>>()).collect();
        let sum = pieces.iter().map(|&([_, _, w, h], floor)| u64::from(w) * u64::from(h) * u64::from(top - floor)).sum();
        (sum, Box::new(move |x, y| {
            let mut at = pieces.iter().filter(|&&([l, t, w, h], _)| (l..l + w).contains(&x) && (t..t + h).contains(&y));
            let floor = at.next().map(|p| p.1);
            assert!(at.next().is_none(), "({x}, {y}) is painted twice");
            floor
        }))
    }

    #[test]
    fn a_change_a_pixel_larger_than_its_window_paints_what_is_hidden_only_round_it() {
        // Wallpaper, shadow, ground, the program's lower picture, and its page: instance 4.
        let o = of(&[(4, [10, 42, 1610, 1042])]);
        let (sum, floor) = painted(&o, &[[9, 41, 1602, 1002]], 5);
        assert_eq!(sum, 1600 * 1000 + (1602 * 1002 - 1600 * 1000) * 5);
        assert_eq!([floor(9, 41), floor(10, 42), floor(1609, 1041), floor(1610, 500), floor(8, 41)], [Some(0), Some(4), Some(4), Some(0), None]);
    }

    #[test]
    fn overlapping_windows_are_each_drawn_from_the_topmost_that_hides_a_pixel() {
        // Two windows over a wallpaper, and changes in both at once, one of them only partly under the upper one.
        let (upper, lower) = ([50, 50, 90, 90], [10, 10, 70, 70]);
        let o = of(&[(7, upper), (3, lower), (0, [0, 0, 100, 100])]);
        let covers = |c: Pixels, x: u32, y: u32| (c[0]..c[2]).contains(&(x as i32)) && (c[1]..c[3]).contains(&(y as i32));
        for areas in [&[[9, 9, 62, 62]][..], &[[9, 9, 62, 62], [49, 49, 42, 42]], &[[0, 0, 100, 100]], &[[60, 60, 5, 5]], &[[0, 0, 5, 5], [20, 20, 60, 3]]] {
            let (_, floor) = painted(&o, areas, 9);
            for y in 0..100 {
                for x in 0..100 {
                    let inside = areas.iter().any(|&[l, t, w, h]| (l..l + w).contains(&x) && (t..t + h).contains(&y));
                    let Some(from) = floor(x, y) else { assert!(!inside); continue };
                    assert!(inside);
                    // Never above what is seen of a pixel.
                    let seen = if covers(upper, x, y) { 7 } else if covers(lower, x, y) { 3 } else { 0 };
                    assert!(from <= seen, "({x}, {y}) is drawn from {from}, but shows {seen}");
                }
            }
        }
    }

    #[test]
    fn small_covers_whole_areas_and_a_full_list_are_left_alone() {
        let mut out = [[0; 4]; 8];
        assert_eq!(of(&[(1, [0, 0, 10, 10])]).cut(&[[0, 0, 100, 100]], &mut out), 0);
        assert_eq!(of(&[(1, [0, 0, 100, 100])]).cut(&[[0, 0, 50, 50]], &mut out), 0);
        // A lower window that an upper one hides there adds nothing.
        assert_eq!(of(&[(2, [0, 0, 90, 90]), (1, [0, 0, 80, 80])]).cut(&[[0, 0, 100, 100]], &mut out), 2);
        let areas = [[0, 0, 100, 100]; 7];
        assert_eq!(of(&[(2, [0, 0, 90, 90]), (1, [0, 0, 95, 80])]).cut(&areas, &mut out), 8);
        assert_eq!(out[0], [0, 0, 90, 90]);
        assert_eq!(out[1..], areas);
    }
}
