//! Read-only selection lives at the scroll container, outside the lifetime of its rendered rows.
use super::*;
use crate::ui_text::{TextEdit, line_end, line_start, word_at};

#[derive(Clone, Copy)]
pub(super) struct Label {
    scope: i64,
    row: usize,
    start: usize,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Position {
    row: usize,
    byte: usize,
}

impl Position {
    fn before(self, other: Self) -> bool {
        (self.row, self.byte) < (other.row, other.byte)
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Selection {
    scope: i64,
    focus: i64,
    anchor: Position,
    caret: Position,
    press: Option<(f32, f32)>,
    moved: bool,
    unit: Option<(Position, Position, i64)>,
}

impl Label {
    fn at(self, byte: usize) -> Position {
        Position {
            row: self.row,
            byte: self.start + byte,
        }
    }
}

impl Selection {
    fn ordered(self) -> (Position, Position) {
        if self.caret.before(self.anchor) {
            (self.caret, self.anchor)
        } else {
            (self.anchor, self.caret)
        }
    }

    pub(super) fn range(self, label: Label, text: &str) -> [usize; 2] {
        let (start, end) = self.ordered();
        if self.scope != label.scope || label.row < start.row || label.row > end.row {
            return [0; 2];
        }
        let boundary = |p: Position| {
            text.floor_char_boundary(p.byte.saturating_sub(label.start).min(text.len()))
        };
        [
            if label.row == start.row {
                boundary(start)
            } else {
                0
            },
            if label.row == end.row {
                boundary(end)
            } else {
                text.len()
            },
        ]
    }

    pub(super) fn retired_focus(&mut self, key: i64) -> i64 {
        if self.focus != key {
            return 0;
        }
        self.focus = self.scope;
        self.scope
    }

    pub(super) fn retire_scope(&mut self, key: i64) {
        if self.scope == key {
            *self = Self::default();
        }
    }

    pub(super) fn stop_drag(&mut self) {
        self.press = None;
    }

    pub(super) fn dragging(self) -> bool {
        self.press.is_some() && self.moved
    }

    pub(super) fn dragging_in(self, scope: i64) -> bool {
        self.scope == scope && self.dragging()
    }
}

impl Ui {
    /// Register text within a virtual row, using its offset into the app's row text.
    pub fn selectable_row_text(&mut self, b: &Handle, start: usize) -> Option<[usize; 2]> {
        let s = &self.slots[b.box_slot];
        if s.node.a11y & (a11y_state::EDITABLE | a11y_state::SECURE) != 0
            || start.checked_add(s.text.len()).is_none()
        {
            return None;
        }
        let mut parent = s.parent_slot;
        while parent != NONE && self.slots[parent].row_of.0 == 0 {
            parent = self.slots[parent].parent_slot;
        }
        if parent == NONE {
            return None;
        }
        let (scope, row) = self.slots[parent].row_of;
        let label = Label {
            scope,
            row: row as usize,
            start,
        };
        let s = &mut self.slots[b.box_slot];
        s.read_row = Some(label);
        s.node.flags |= Flags::FOCUSABLE | SELECT_TEXT;
        s.node.a11y |= a11y_state::READ_ONLY | a11y_state::SELECTABLE_TEXT;
        if self.focus == b.box_key {
            self.read_row_keys(b, label);
        }
        let [a, b] = self.read_selection(&self.slots[b.box_slot]);
        (a != b).then_some([a, b])
    }

    fn read_row_keys(&mut self, b: &Handle, label: Label) {
        let Some(signal) = self.signals.get(&b.box_key) else {
            return;
        };
        let accessible = signal.a11y_select;
        if accessible.is_none() && signal.keys.is_empty() {
            return;
        }
        let s = &mut self.slots[b.box_slot];
        let mut range = self.read_rows.range(label, &s.text);
        if self.read_rows.caret.before(self.read_rows.anchor) {
            range.reverse();
        }
        let hit = s.text_hit.get();
        let mut changed = false;
        let mut edit = TextEdit {
            text: std::mem::take(&mut s.text),
            anchor: range[0],
            caret: range[1],
        };
        if let Some((a, b)) = accessible {
            let byte = |at| {
                edit.text
                    .char_indices()
                    .nth(at)
                    .map_or(edit.text.len(), |(i, _)| i)
            };
            (edit.anchor, edit.caret) = (byte(a as usize), byte(b as usize));
            changed = true;
        }
        self.with_key_events(b, &mut |ui, events| {
            for (event, mods) in events {
                let Event::KeyPressed(key) = *event else {
                    continue;
                };
                if ui.command_modifiers(mods) && matches!(key, Key::KeyChar('c' | 'C')) {
                    continue;
                }
                if ui.read_label_key(&mut edit, hit, mods, event, key) {
                    ui.take_key(key);
                    changed = true;
                }
            }
        });
        self.slots[b.box_slot].text = edit.text;
        if changed {
            self.set_read_rows(Selection {
                scope: label.scope,
                focus: self.focus,
                anchor: label.at(edit.anchor),
                caret: label.at(edit.caret),
                ..Selection::default()
            });
        }
    }

    pub(super) fn read_label_key(
        &mut self,
        edit: &mut TextEdit,
        hit: Option<TextHit>,
        mods: &[Key],
        event: &Event,
        key: Key,
    ) -> bool {
        let Some(hit) = hit.filter(|_| matches!(key, Key::ArrowUp | Key::ArrowDown)) else {
            return self.read_only_text_event(edit, mods, event);
        };
        let text = self.text_mut();
        let caret = text.caret(hit.key, edit.caret);
        let y = if key == Key::ArrowUp {
            caret.y - caret.h * 0.5
        } else {
            caret.y + caret.h * 1.5
        };
        edit.caret = edit
            .text
            .floor_char_boundary(text.hit(hit.key, caret.x, y).min(edit.text.len()));
        if !mods.contains(&Key::Shift) {
            edit.anchor = edit.caret;
        }
        true
    }

    pub(super) fn read_label_hit(&self, slot: &Slot, point: (f32, f32)) -> Option<usize> {
        let hit = slot.text_hit.get()?;
        let view = &self.views[self.views[slot.owner as usize].xf as usize];
        let (x, y) = view.unmap(point)?;
        let text = self.text.as_ref()?;
        text.has_layout(hit.key).then(|| {
            slot.text.floor_char_boundary(
                text.hit(
                    hit.key,
                    x - view.shift.0 - hit.origin.0,
                    y - view.shift.1 - hit.origin.1,
                )
                .min(slot.text.len()),
            )
        })
    }

    /// Where a selectable label drew the text between two of its bytes: one box per line, from the label's own corner.
    pub fn label_range_rects(&self, b: &UiBox, range: [usize; 2], f: &mut dyn FnMut(Rect)) {
        let Some(slot) = self.slots.get(b.box_slot).filter(|slot| slot.key == b.box_key) else { return };
        let (Some(hit), Some(text)) = (slot.text_hit.get(), self.text.as_ref()) else { return };
        let [a, b] = range.map(|byte| slot.text.floor_char_boundary(byte.min(slot.text.len())));
        if a >= b || !text.has_layout(hit.key) { return; }
        let (dx, dy) = (hit.origin.0 - slot.rx, hit.origin.1 - slot.ry);
        let mut line: Option<Rect> = None;
        text.selection(hit.key, a, b, &mut |r| {
            let r = Rect::new(r.x + dx, r.y + dy, r.w, r.h);
            match &mut line {
                Some(line) if line.y == r.y => line.w = line.w.max(r.x + r.w - line.x),
                _ => if let Some(done) = line.replace(r) { f(done) },
            }
        });
        if let Some(line) = line { f(line); }
    }

    pub(super) fn selected_read_row(&self, key: i64, button: MouseButton) -> bool {
        button == MouseButton::RightButton
            && self.table.find(key).is_some_and(|slot| {
                let [a, b] = self.read_selection(&self.slots[slot]);
                a != b
            })
    }

    pub(super) fn press_read_row(&mut self, key: i64, point: (f32, f32), clicks: i64, shift: bool) {
        let Some(slot) = self.table.find(key).map(|s| &self.slots[s]) else {
            return;
        };
        let (Some(label), Some(byte)) = (slot.read_row, self.read_label_hit(slot, point)) else {
            return;
        };
        let (a, b) = match clicks {
            2 => word_at(&slot.text, byte),
            3 => (line_start(&slot.text, byte), line_end(&slot.text, byte)),
            _ => (byte, byte),
        };
        let (anchor, caret) = (label.at(a), label.at(b));
        let next = Selection {
            scope: label.scope,
            focus: key,
            caret,
            anchor: if shift && clicks < 2 && self.read_rows.scope == label.scope {
                self.read_rows.anchor
            } else {
                anchor
            },
            press: Some(point),
            moved: false,
            unit: (clicks > 1).then_some((anchor, caret, clicks)),
        };
        self.set_read_rows(next);
    }

    pub(super) fn release_read_rows(&mut self) {
        self.extend_read_rows();
        self.read_rows.stop_drag();
    }

    pub(super) fn update_read_rows(&mut self) {
        if self.read_rows.scope == 0 {
            return;
        }
        if self.focus != self.read_rows.focus
            || self.modal_target(self.read_rows.scope) != self.read_rows.scope
        {
            self.set_read_rows(Selection::default());
        } else {
            self.extend_read_rows();
        }
    }

    fn clipped_read_rect(&self, hit: HitRec) -> Rect {
        let v = &self.views[hit.view as usize];
        v.cover(Rect::new(
            hit.x + v.shift.0,
            hit.y + v.shift.1,
            hit.w,
            hit.h,
        ))
        .intersect(v.outer)
    }

    fn extend_read_rows(&mut self) {
        let mut next = self.read_rows;
        let Some(press) = next.press else { return };
        next.moved |= self.pointer != press;
        if !next.moved {
            return;
        }
        let Some(index) = self.hit_index(next.scope) else {
            return;
        };
        let rect = self.clipped_read_rect(self.hits[index]);
        let point = (
            self.pointer.0,
            self.pointer.1.clamp(rect.y, rect.y + rect.h),
        );
        let distance = |p: f32, from: f32, len: f32| (from - p).max(p - (from + len)).max(0.0);
        let best = self.hits[..self.hit_count]
            .iter()
            .rev()
            .filter_map(|&hit| {
                if !hit.flags.any(SELECT_TEXT) {
                    return None;
                }
                let s = &self.slots[self.table.find(hit.key)?];
                let label = s.read_row.filter(|l| l.scope == next.scope)?;
                let rect = self.clipped_read_rect(hit).intersect(rect);
                if rect.w <= 0.0 || rect.h <= 0.0 {
                    return None;
                }
                let score = (
                    distance(point.1, rect.y, rect.h),
                    distance(point.0, rect.x, rect.w),
                );
                Some((score, s, label, rect))
            })
            .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        if let Some((_, slot, label, rect)) = best {
            let point = (
                point.0.clamp(rect.x, rect.x + rect.w),
                point.1.clamp(rect.y, rect.y + rect.h),
            );
            if let Some(byte) = self.read_label_hit(slot, point) {
                next.caret = label.at(byte);
                if let Some((start, end, clicks)) = next.unit {
                    let (a, b) = if clicks == 2 {
                        word_at(&slot.text, byte)
                    } else {
                        (line_start(&slot.text, byte), line_end(&slot.text, byte))
                    };
                    if label.at(a).before(start) {
                        (next.anchor, next.caret) = (end, label.at(a));
                    } else {
                        let hit = label.at(b);
                        (next.anchor, next.caret) =
                            (start, if hit.before(end) { end } else { hit });
                    }
                }
            }
        }
        self.set_read_rows(next);
    }

    fn set_read_rows(&mut self, next: Selection) {
        let old = std::mem::replace(&mut self.read_rows, next);
        if old.scope == next.scope && old.ordered() == next.ordered() {
            return;
        }
        self.a11y_dirty = true;
        for index in 0..self.slots.len() {
            let s = &self.slots[index];
            if let Some(label) = s.read_row
                && old.range(label, &s.text) != next.range(label, &s.text)
            {
                self.mark_view(s.owner);
            }
        }
    }

    pub(super) fn scroll_read_rows(&mut self, time: f64, index: usize, max: f64) {
        let b = &self.boxes[index];
        if !self.read_rows.dragging_in(b.key) {
            return;
        }
        let Some(hit) = self.hit_index(b.key) else {
            return;
        };
        let rect = self.clipped_read_rect(self.hits[hit]);
        let y = self.pointer.1;
        let outside = y - y.clamp(rect.y, rect.y + rect.h);
        let slot = b.slot;
        let dt = (time - self.glides[0][slot].frame_time).clamp(0.0, 0.05);
        let old = f64::from(self.scroll_y[slot]);
        let velocity = (outside * 18.0).clamp(-720.0, 720.0) as f64;
        if (velocity < 0.0 && old > 0.0) || (velocity > 0.0 && old < max) {
            self.scroll_y[slot] = (old + velocity * dt).clamp(0.0, max) as f32;
            self.glides[0][slot] = Glide {
                frame_time: time,
                ..Glide::REST
            };
            self.frame_requested = true;
        }
    }

    /// Copy on a platform copy keystroke. The provider writes into a reusable row buffer for this copy.
    pub fn copy_selected_rows(
        &mut self,
        scroll: &Handle,
        count: usize,
        revision: u64,
        provide: &mut dyn FnMut(usize, &mut String) -> bool,
        receive: Option<&mut dyn FnMut(&str)>,
    ) {
        let selected = self.read_rows;
        let old_revision = std::mem::replace(
            &mut self.slots[scroll.box_slot].read_rows_revision,
            revision,
        );
        if selected.scope != scroll.box_key {
            return;
        }
        let (start, end) = selected.ordered();
        if old_revision != revision || end.row >= count {
            self.set_read_rows(Selection::default());
            self.settle = true;
            return;
        }
        if start == end {
            return;
        }
        let copy = self
            .key_events_of(self.focus)
            .iter()
            .find_map(|(event, mods)| match event {
                Event::KeyPressed(key @ Key::KeyChar('c' | 'C'))
                    if self.command_modifiers(mods) =>
                {
                    Some(*key)
                }
                _ => None,
            });
        if copy.is_none() && receive.is_none() {
            return;
        }
        let mut value = String::new();
        let mut row = String::new();
        for i in start.row..=end.row {
            row.clear();
            if !provide(i, &mut row) {
                return;
            }
            let a = if i == start.row {
                row.floor_char_boundary(start.byte.min(row.len()))
            } else {
                0
            };
            let b = if i == end.row {
                row.floor_char_boundary(end.byte.min(row.len()))
            } else {
                row.len()
            };
            if i != start.row {
                value.push('\n');
            }
            value.push_str(&row[a..b]);
        }
        if let Some(receive) = receive {
            receive(&value);
        }
        if let Some(key) = copy {
            self.out.clipboard = Some(value);
            self.take_key(key);
        }
    }
}
