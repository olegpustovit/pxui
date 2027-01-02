//! Reveal uses retained list geometry, including estimates for unvisited measured rows. Keep the
//! request until measurement/layout settles. Warm requests use cached prefixes without allocating;
//! new measurements rebuild those prefixes in their retained storage.
use super::*;

#[derive(Clone, Copy, Default)]
pub(super) struct Geometry {
    slot: usize,
    generation: u32,
    count: usize,
    stride: f32,
    pub(super) across: f32,
    before: f32,
    header: f32,
    after: f32,
    pub(super) horizontal: bool,
    padding: Edges,
}
impl Geometry {
    pub(super) fn top_inset(self) -> f32 { self.padding.t + self.header }

    pub(super) fn rows(body: &Handle, count: usize, stride: f32, before: f32, header: f32, after: f32, padding: Edges) -> Self {
        Self { slot: body.box_slot, generation: body.generation, count, stride, across: 0.0, before, header, after, horizontal: false, padding }
    }
}

#[derive(Clone, Copy)]
pub(super) struct PrependAnchor {
    first_build: i64,
    row: usize,
    within_row: f32,
}

impl RowHeights {
    pub(super) fn invalidate_from(&mut self, row: usize) {
        self.dirty_from = Some(self.dirty_from.map_or(row, |first| first.min(row)));
    }

    fn update_tops(&mut self) {
        if self.tops.is_empty() { self.tops.push(0.0); }
        let Some(first) = self.dirty_from.take() else { return };
        let first = first.min(self.heights.len()).min(self.tops.len() - 1);
        self.tops.truncate(first + 1);
        let mut top = self.tops[first];
        for &height in &self.heights[first..] {
            top += height;
            self.tops.push(top);
        }
    }
}

impl Ui {
    pub(super) fn list_padding(&self, key: i64) -> Edges {
        self.table.find(key).map_or(Edges::ZERO, |slot| self.slots[slot].node.padding)
    }

    pub(super) fn remember_list(&mut self, body: &Handle, geometry: Geometry) {
        let cache = self.list_heights.entry(body.box_key).or_default();
        cache.geometry = geometry;
        cache.frame = self.frame_number;
        cache.end = None;
        cache.all_rows_visible = false;
    }

    /// Applies the public scroll setter and rebuilds a virtual window already chosen this build.
    pub fn set_scroll_offset_and_settle(&mut self, body: &Handle, value: f32) {
        let changed = self.scroll_position(body) != value;
        self.set_scroll_offset(body, value);
        self.settle_scroll_offset(body, changed, false);
    }

    fn settle_scroll_offset(&mut self, body: &Handle, changed: bool, horizontal: bool) {
        if changed && !self.building && self.live(body) {
            self.mark_key(body.box_key);
            self.request_frame();
        }
        if changed && self.building && self.list_heights.get(&body.box_key).is_some_and(|cache| {
            cache.frame == self.frame_number && cache.geometry.slot == body.box_slot
                && cache.geometry.generation == body.generation && cache.geometry.horizontal == horizontal && !cache.all_rows_visible
        }) {
            self.build_again(body);
        }
    }

    /// Current painted horizontal scroll position, including elastic edge movement.
    pub fn scroll_position_x(&self, b: &Handle) -> f32 {
        self.scroll_offset_x(b) + self.glides[1][b.box_slot].visual as f32
    }

    /// The horizontal counterpart of `set_scroll_offset_and_settle`: between frames a changed offset invalidates the box's view.
    pub fn set_scroll_offset_x_and_settle(&mut self, body: &Handle, value: f32) {
        let changed = self.scroll_position_x(body) != value;
        self.set_scroll_offset_x(body, value);
        self.settle_scroll_offset(body, changed, true);
    }

    /// Queue a layout-relative reveal of a descendant declared in this build.
    pub fn reveal_descendant(&mut self, scroll: &Handle, child: &Handle) {
        if !self.is_current_build_box(scroll) || !self.is_current_build_box(child)
            || !self.is_build_record(scroll) || !self.is_build_record(child)
            || !self.nd(scroll.index).flags.any(Flags::SCROLL | Flags::SCROLL_X)
        {
            return;
        }
        let mut branch = child.index;
        while branch != scroll.index && self.boxes[branch].parent != NONE {
            let parent = self.boxes[branch].parent;
            if parent == scroll.index {
                // Positioned overlays do not move with their parent's scroll.
                if self.flow(branch) {
                    if let Some((_, target)) = self.descendant_reveals.iter_mut().find(|(index, _)| *index == scroll.index) {
                        *target = child.index;
                    } else {
                        self.descendant_reveals.push((scroll.index, child.index));
                    }
                }
                break;
            }
            branch = parent;
        }
    }

    pub(super) fn finish_descendant_reveals(&mut self) {
        let mut pending = std::mem::take(&mut self.descendant_reveals);
        for (index, child) in pending.drain(..) { self.show_in(index, child); }
        self.descendant_reveals = pending;
    }

    /// Shows the box Tab moved the focus to in each scroll box around it, from the inside out: one is moved a build, as its content is
    /// laid out again before the next one can tell what is missing.
    pub(super) fn reveal_focus(&mut self) {
        let (key, left) = self.focus_reveal;
        if left == 0 { return; }
        self.focus_reveal.1 = if key == self.focus { left - 1 } else { 0 };
        if self.focus_reveal.1 == 0 { return; }
        let Some(child) = (0..self.count).find(|index| self.boxes[*index].key == key) else {
            self.mark_key(key);
            self.settle = true;
            self.frame_requested = true;
            return;
        };
        let mut branch = child;
        while self.boxes[branch].parent != NONE {
            let parent = self.boxes[branch].parent;
            // Positioned overlays do not move with their parent's scroll.
            if self.nd(parent).flags.any(Flags::SCROLL | Flags::SCROLL_X) && self.flow(branch) && self.show_in(parent, child) { return; }
            branch = parent;
        }
        self.focus_reveal.1 = 0;
    }

    /// Scrolls box `index` as little as shows box `child` in it; whether it moved.
    fn show_in(&mut self, index: usize, child: usize) -> bool {
        let record = &self.boxes[index];
        let slot = record.slot;
        let scroll = Handle { index, box_key: record.key, box_slot: slot, generation: self.slots[slot].generation, ui: self.ui_serial };
        let (flags, pad) = (self.nd(index).flags, self.nd(index).padding);
        let (bake_x, bake_y) = self.baked(index);
        let (x, y, w, h) = (self.l_x[index] + bake_x, self.l_y[index] + bake_y, self.l_w[index], self.l_h[index]);
        let (max_x, max_y) = ((self.l_content_w[index] - w).max(0.0), (self.l_content[index] - h).max(0.0));
        let mut changed = false;
        if flags.any(Flags::SCROLL_X) {
            let gutter = if flags.any(Flags::SCROLL) && max_y > 0.0 && !flags.any(Flags::OVER_THUMB)
                && self.environment.scrollers != pxui_types::Environment::OVERLAY_SCROLLERS { 10.0 } else { 0.0 };
            let right_to_left = self.dir == Direction::Rtl;
            let (left, right) = if right_to_left { (pad.r + gutter, pad.l) } else { (pad.l, pad.r + gutter) };
            let shift = reveal_shift(x + left, x + w - right, self.l_x[child], self.l_w[child]);
            let offset = self.scroll_xs[slot];
            let delta = if right_to_left { -shift } else { shift };
            let target = (offset + self.glides[1][slot].visual as f32 + delta).clamp(0.0, max_x);
            if shift != 0.0 && target.is_finite() && target != offset {
                self.set_scroll_offset_x(&scroll, target);
                changed = true;
            }
        }
        if flags.any(Flags::SCROLL) {
            let shift = reveal_shift(y + pad.t, y + h - pad.b, self.l_y[child], self.l_h[child]);
            let offset = self.scroll_y[slot];
            let target = (self.scroll_position(&scroll) + shift).clamp(0.0, max_y);
            if shift != 0.0 && target.is_finite() && target != offset {
                self.set_scroll_offset(&scroll, target);
                changed = true;
            }
        }
        if changed {
            self.mark_key(scroll.box_key);
            self.settle = true;
            self.frame_requested = true;
        }
        changed
    }

    /// Keep a measured list's visible row and the point inside it when its next build prepends rows.
    pub fn keep_scroll_on_prepend(&mut self, list: &Handle, count: usize) {
        if count == 0 || !self.live(list) { return; }
        let Some(cache) = self.list_heights.get_mut(&list.box_key) else { return; };
        let g = cache.geometry;
        if g.stride != 0.0 || g.slot != list.box_slot || g.generation != list.generation
            || cache.heights.is_empty() || (self.building && cache.frame >= self.first_build)
        {
            return;
        }
        cache.prepended = count;
        self.mark_key(list.box_key);
        if !self.building { self.request_frame(); }
    }

    pub(super) fn prepare_measured_rows(&mut self, key: i64, cache: &mut RowHeights, count: usize, estimate: f32) {
        if cache.anchor.is_some_and(|anchor| anchor.first_build != self.first_build) {
            cache.anchor = None;
        }
        let prepended = std::mem::take(&mut cache.prepended);
        let old_count = cache.heights.len();
        let g = cache.geometry;
        if prepended > 0 && old_count > 0 && prepended <= count.saturating_sub(old_count)
            && self.slots.get(g.slot).is_some_and(|slot| slot.key == key && slot.generation == g.generation)
        {
            cache.update_tops();
            // Measure from below a sticky heading. A lead-in can give row zero a negative offset.
            let offset = self.scroll_y[g.slot] + self.glides[0][g.slot].visual as f32 + g.header - g.before;
            let row = cache.tops.partition_point(|top| *top <= offset).saturating_sub(1).min(old_count - 1);
            cache.anchor = Some(PrependAnchor { first_build: self.first_build, row: row + prepended, within_row: offset - cache.tops[row] });
            cache.heights.resize(count, estimate);
            cache.heights.copy_within(..old_count, prepended);
            cache.heights[..prepended].fill(estimate);
            cache.invalidate_from(0);
        } else {
            if old_count != count {
                cache.heights.resize(count, estimate);
                cache.invalidate_from(old_count.min(count));
            }
            // A row above the reader got its real height: what is in view stays where it is. The tops are still the old ones here.
            // Rows laid out from the end (`cache.end`) already show at their new places.
            if cache.dirty_from.is_some_and(|first| first < cache.tops.len()) && cache.end.is_none() && old_count > 0
                && self.slots.get(g.slot).is_some_and(|slot| slot.key == key && slot.generation == g.generation)
            {
                let offset = self.scroll_y[g.slot] + self.glides[0][g.slot].visual as f32 + g.header - g.before;
                let row = cache.tops.partition_point(|top| *top <= offset).saturating_sub(1).min(old_count.min(count));
                let old = cache.tops[row];
                cache.update_tops();
                let shift = cache.tops[row] - old;
                self.scroll_y[g.slot] += shift;
                // A coast runs on from where it started.
                self.glides[0][g.slot].from += f64::from(shift);
            }
        }
        cache.update_tops();
    }

    pub(super) fn follow_measured_end(&mut self, body: &Handle, cache: &mut RowHeights, follow: bool) -> bool {
        if !follow || cache.end_cancelled_at == Some(self.first_build) { return false; }
        let slot = body.box_slot;
        let same_box = cache.geometry.slot == slot && cache.geometry.generation == body.generation;
        if self.gesture_key == body.box_key || self.read_rows.dragging_in(body.box_key) || cache.anchor.is_some() || self.slots[slot].reveal != usize::MAX || self.glides[0][slot].moving()
            || (same_box && cache.end.as_ref().is_some_and(|end| end.offset != self.scroll_y[slot]))
            || self.signals.get(&body.box_key).is_some_and(|s| s.scroll_wheel != 0.0 || s.scroll_drag != 0.0 || s.scroll_touch || s.scroll_lift)
        {
            cache.end_cancelled_at = Some(self.first_build);
            return false;
        }
        self.set_scroll_offset(body, (self.l_content[body.index] - self.l_h[body.index]).max(0.0));
        true
    }

    pub(super) fn scroll_measured_rows(&mut self, body: &Handle, cache: &mut RowHeights, before: f32, header: f32) {
        let target = cache.anchor.and_then(|anchor| {
            let room = self.l_h[body.index];
            let limit = (self.l_content[body.index] - room).max(0.0);
            let target = before + cache.tops.get(anchor.row)? + anchor.within_row - header;
            target.is_finite().then(|| target.clamp(0.0, limit))
        });
        if let Some(target) = target { self.set_scroll_offset(body, target); }
        if let Some(time) = self.input_frame_time() { self.apply_scroll(true, time, body.index); }
        if target.is_some_and(|target| target != self.scroll_position(body)) {
            // Input in the prepend frame wins over the layout's anchor, even on a settling build.
            cache.anchor = None;
        }
    }

    /// Scroll the minimum needed to show an item in a fixed/measured list or grid. Measured rows
    /// use their cached heights, settling new measurements without replaying input. Stale handles
    /// and out-of-range indices do nothing. A request never allocates.
    pub fn reveal(&mut self, list: &Handle, index: usize) {
        if !self.live(list) || index == usize::MAX || !self.slots[list.box_slot].node.flags.any(Flags::SCROLL | Flags::SCROLL_X) { return; }
        self.slots[list.box_slot].reveal = index;
        if self.building { return; }
        if let Some(mut cache) = self.list_heights.remove(&list.box_key) {
            if cache.geometry.slot == list.box_slot && cache.geometry.generation == list.generation {
                self.position_reveal(&mut cache, false);
            }
            self.list_heights.insert(list.box_key, cache);
        } else {
            self.slots[list.box_slot].reveal = usize::MAX;
        }
    }

    pub(super) fn finish_reveals(&mut self) {
        let mut caches = std::mem::take(&mut self.list_heights);
        for cache in caches.values_mut() {
            let g = cache.geometry;
            if self.slots.get(g.slot).is_some_and(|s| s.generation == g.generation && s.key != 0
                && (s.touched == self.frame_number || self.kept_now(s.owner))) {
                if self.slots[g.slot].node.padding != g.padding {
                    self.mark_view(self.slots[g.slot].owner);
                    self.settle = true;
                    self.frame_requested = true;
                }
                self.position_reveal(cache, true);
            }
        }
        self.list_heights = caches;
    }

    fn position_reveal(&mut self, cache: &mut RowHeights, settle_frame: bool) {
        let g = cache.geometry;
        let index = self.slots[g.slot].reveal;
        if index == usize::MAX { return; }
        if index >= g.count { self.slots[g.slot].reveal = usize::MAX; return; }
        let slot = &self.slots[g.slot];
        let p = slot.node.padding;
        let room = if g.horizontal { slot.rw - p.l - p.r } else { slot.rh - p.t - p.b };
        let across = if g.horizontal { slot.rh - p.t - p.b } else { slot.rw - p.l - p.r };
        let per = if g.across > 0.0 { ((across / g.across).floor() as usize).max(1) } else { 1 };
        let measured = g.stride == 0.0;
        let dirty = measured && cache.dirty_from.is_some();
        if dirty { cache.update_tops(); }
        let (top, bottom, total) = if measured {
            let Some(pair) = cache.tops.get(index..=index + 1) else { return; };
            (g.before + pair[0], g.before + pair[1], g.before + cache.tops.last().unwrap() + g.after)
        } else {
            let top = g.before + (index / per) as f32 * g.stride;
            (top, top + g.stride, g.before + g.count.div_ceil(per) as f32 * g.stride + g.after)
        };
        if room <= 0.0 || !total.is_finite() { self.slots[g.slot].reveal = usize::MAX; return; }
        let header = g.header.min(room);
        let offset = if g.horizontal { self.scroll_xs[g.slot] } else { self.scroll_y[g.slot] };
        let target = if top < offset + header || bottom - top > room - header { top - header }
            else if bottom > offset + room { bottom - room } else { offset };
        let target = target.clamp(0.0, (total - room).max(0.0));
        let axis = usize::from(g.horizontal);
        let changed = target != offset || self.glides[axis][g.slot].visual != 0.0;
        let body = Handle { index: NONE, box_key: slot.key, box_slot: g.slot, generation: g.generation, ui: self.ui_serial };
        if g.horizontal { self.set_scroll_offset_x(&body, target); } else { self.set_scroll_offset(&body, target); }
        if !self.glides[0][g.slot].moving() && !self.glides[1][g.slot].moving() { self.moving.retain(|slot| *slot != g.slot); }
        if changed || dirty {
            self.mark_view(self.slots[g.slot].owner);
            // A reveal queued by the builder is applied after paint, when building is already false.
            self.settle |= settle_frame;
            self.frame_requested = true;
        } else {
            self.slots[g.slot].reveal = usize::MAX;
        }
    }
}

fn reveal_shift(min: f32, max: f32, start: f32, length: f32) -> f32 {
    if max <= min || length <= 0.0 { return 0.0; }
    if start < min || length > max - min { start - min }
    else if start + length > max { start + length - max }
    else { 0.0 }
}
