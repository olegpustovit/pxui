//! Text widgets: single-line fields, numeric editing, the multiline text area with its language hooks
//! and the context menu (the line and value fields, the inspector head and the picker are the
//! extension's, `kit_ext`). Every text widget edits as the
//! host's conventions say (Apple: Command and Option; elsewhere Ctrl): a click places the caret and
//! Shift-click or a drag extends the selection, a double click selects the word (a triple the line),
//! the word keys move and delete by words, Command-arrows (Apple) and Home/End move by lines,
//! Command-A/C/X/V select all, copy, cut and paste, and Command-Z, Shift-Command-Z (or Command-Y)
//! undo and redo the focused text.
use crate::bodies::{body_of, in_body, in_item, MenuRowConfig, TextFieldConfig};
use crate::ui_core::*;
use crate::ui_kit::*;
pub use crate::opts::{Language, PickerOpts, TextAreaOpts, ValueFieldOpts};
pub use pxui_types::ui::{ScrubPhase, Menu, MenuItem, Chosen, TextEdit, LineStep, CodeContext, Completion, Pick};
pub use pxui_types::text_edit::{scrubbed, fuzzy_match, fuzzy_score, line_end, line_start};
pub use pxui_types::ui::PickRows;
use pxui_types::ui::{Key as NodeKey, MenuContext, MenuPlacement};
use input::{Event, Key, MouseButton};
use crate::geom::Rgba;
use std::collections::VecDeque;
use std::rc::Rc;

mod edit_menu;
mod prose;
mod undo_bytes;
use undo_bytes::UndoBytes;
#[cfg(test)]
mod undo_alloc_tests;
pub(crate) use edit_menu::EditMenu;
pub use prose::{ProseArea, ProsePreview};
pub(crate) use prose::{Layout, ProseState};

pub fn previous_utf8(text: &str, index: usize) -> usize {
    if index == 0 {
        return 0;
    }
    let bytes = text.as_bytes();
    let mut i = index - 1;
    loop {
        if i == 0 {
            return 0;
        }
        if bytes[i] & 0xc0 != 0x80 {
            return i;
        }
        i -= 1;
    }
}

pub fn next_utf8(text: &str, index: usize) -> usize {
    let length = text.len();
    if index >= length {
        return length;
    }
    let bytes = text.as_bytes();
    let mut i = index + 1;
    loop {
        if i >= length {
            return length;
        }
        if bytes[i] & 0xc0 != 0x80 {
            return i;
        }
        i += 1;
    }
}

fn numeric_character(c: char) -> bool {
    matches!(c, '0'..='9' | '+' | '-' | '.' | 'e' | 'E')
}

fn clipboard_command(command: bool, event: &Event) -> Option<char> {
    match event {
        Event::KeyPressed(Key::KeyChar(key)) if command => Some(key.to_ascii_lowercase()),
        _ => None,
    }
}

/// Shared by the active history and histories of text panes out of focus.
pub const TEXT_UNDO_BYTE_CAP: usize = 8 * 1024 * 1024;
const TEXT_UNDO_STEPS: usize = 200;
/// How far beside a point a finger that means it may land, in points: half the 44 of a touch target.
pub(crate) const TOUCH_REACH: f32 = 22.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EditRun { Insert, Backspace, Delete }

#[derive(Clone)]
pub(crate) struct EditDelta {
    start: usize,
    removed: UndoBytes,
    inserted: UndoBytes,
    before: (usize, usize),
    after: (usize, usize),
    group: u64,
}

impl EditDelta {
    fn replay(&self, edit: &mut TextEdit, redo: bool) -> bool {
        let (from, to, (caret, anchor)) = if redo {
            (&self.removed, &self.inserted, self.after)
        } else {
            (&self.inserted, &self.removed, self.before)
        };
        let range = self.start..self.start.saturating_add(from.len());
        if edit.text.get(range.clone()) != Some(from.as_str()) {
            return false;
        }
        edit.text.replace_range(range, to.as_str());
        (edit.caret, edit.anchor) = (edit.text.floor_char_boundary(caret), edit.text.floor_char_boundary(anchor));
        true
    }
}

#[derive(Default)]
pub(crate) struct ShelfEntry {
    key: i64,
    value: String,
    selection: (usize, usize),
    undo: VecDeque<EditDelta>,
    redo: VecDeque<EditDelta>,
    pending: Option<(TextEdit, bool)>,
}

#[derive(Clone, Copy)]
pub(crate) struct TextDiff {
    start: usize,
    end: usize,
    inserted: usize,
}

impl TextDiff {
    fn between(old: &str, new: &str) -> Self {
        let start = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
        let start = old.floor_char_boundary(start);
        let suffix = old[start..].bytes().rev().zip(new[start..].bytes().rev()).take_while(|(a, b)| a == b).count();
        let end = old.ceil_char_boundary(old.len() - suffix);
        Self { start, end, inserted: new.len() - (old.len() - end) - start }
    }

    fn map(self, at: usize) -> usize {
        if at < self.start {
            at
        } else if at < self.end {
            self.start
        } else {
            at - self.end + self.start + self.inserted
        }
    }

    fn selection(self, (caret, anchor): (usize, usize)) -> (usize, usize) {
        (self.map(caret), self.map(anchor))
    }
}

fn stack_bytes(stack: &VecDeque<EditDelta>) -> usize {
    stack.iter().map(|d| d.removed.heap_bytes() + d.inserted.heap_bytes() + std::mem::size_of::<EditDelta>()).sum()
}

/// Carry the external change through this step into the next historical state.
fn rebase_edit_step(d: &EditDelta, external: &mut TextDiff, redo: bool) -> Option<(usize, (usize, usize), (usize, usize))> {
    let (from, to, before, after) = if redo {
        (d.removed.len(), d.inserted.len(), d.before, d.after)
    } else {
        (d.inserted.len(), d.removed.len(), d.after, d.before)
    };
    let before = external.selection(before);
    let stop = d.start + from;
    let mut at = d.start;
    if stop <= external.start && (d.start < external.start || external.start < external.end) {
        external.start = external.start - from + to;
        external.end = external.end - from + to;
    } else if external.end <= d.start {
        at = external.map(at);
    } else {
        // The step overlaps the replacement, but still happened in the original history.
        let start = d.start.min(external.start);
        let end = stop.max(external.end);
        *external = TextDiff {
            start,
            end: end - from + to,
            inserted: end - start - (external.end - external.start) + external.inserted,
        };
        return None;
    }
    let after = external.selection(after);
    Some(if redo { (at, before, after) } else { (at, after, before) })
}

fn history_conflicts(stack: &VecDeque<EditDelta>, mut change: TextDiff, redo: bool) -> bool {
    stack.iter().rev().any(|d| rebase_edit_step(d, &mut change, redo).is_none())
}

fn rebase_text_history(stack: &mut VecDeque<EditDelta>, mut change: TextDiff, redo: bool) {
    for d in stack.iter_mut().rev() {
        if let Some(positions) = rebase_edit_step(d, &mut change, redo) {
            (d.start, d.before, d.after) = positions;
        }
    }
}

fn branch_text_history(source: &VecDeque<EditDelta>, out: &mut VecDeque<EditDelta>, mut change: TextDiff, redo: bool) {
    for d in source.iter().rev() {
        if let Some((start, before, after)) = rebase_edit_step(d, &mut change, redo) {
            out.push_front(EditDelta { start, before, after, ..d.clone() });
        }
    }
}

pub fn text_selection(edit: &TextEdit) -> (usize, usize) {
    (edit.caret.min(edit.anchor), edit.caret.max(edit.anchor))
}

pub fn replace_text(edit: &mut TextEdit, inserted: &str) {
    let (start, stop) = text_selection(edit);
    edit.text.replace_range(start..stop, inserted);
    edit.caret = start + inserted.len();
    edit.anchor = edit.caret;
}

/// Words as macOS counts them: letters, digits, underscores and every non-ASCII byte.
fn word_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 128
}

/// Option-Left: back over the separators, then over the word
pub fn word_left(text: &str, i: usize) -> usize {
    let b = text.as_bytes();
    let mut i = i;
    while i > 0 && !word_char(b[i - 1]) {
        i -= 1;
    }
    while i > 0 && word_char(b[i - 1]) {
        i -= 1;
    }
    i
}

/// Option-Right: over the separators, then to the end of the word
pub fn word_right(text: &str, i: usize) -> usize {
    let b = text.as_bytes();
    let n = b.len();
    let mut i = i;
    while i < n && !word_char(b[i]) {
        i += 1;
    }
    while i < n && word_char(b[i]) {
        i += 1;
    }
    i
}

// ---- line and form edits of the text area ----

/// the lines a selection touches, as the byte range `[first, stop)` without the last break
fn line_block(text: &str, a: usize, b: usize) -> (usize, usize) {
    let end = if b > a && text.as_bytes()[b - 1] == b'\n' { b - 1 } else { b };
    (line_start(text, a), line_end(text, end))
}

/// the bytes `[first, stop)` of the edit's text replaced by `replacement`
fn replace_block(edit: &mut TextEdit, first: usize, stop: usize, replacement: &str) {
    edit.text.replace_range(first..stop, replacement);
}

/// a selection over the replacement afterwards keeps its direction
fn keep_selection(edit: &mut TextEdit, first: usize, last: usize) {
    if edit.caret >= edit.anchor {
        edit.anchor = first;
        edit.caret = last;
    } else {
        edit.anchor = last;
        edit.caret = first;
    }
}

/// `block` with every line commented by `prefix`, or with it taken off when each non-blank line
/// has it (and the space after it); a comment goes in at the block's smallest indent
fn toggle_comment(prefix: &str, block: &str) -> String {
    let lines: Vec<&str> = block.split('\n').collect();
    let blank = |l: &str| l.trim().is_empty();
    let indent = |l: &str| l.bytes().take_while(|c| *c == b' ' || *c == b'\t').count();
    let body: Vec<&str> = lines.iter().copied().filter(|l| !blank(l)).collect();
    let n = prefix.len();
    let commented = |l: &str| l[indent(l)..].starts_with(prefix);
    let all_commented = !body.is_empty() && body.iter().all(|l| commented(l));
    let col = body.iter().map(|l| indent(l)).min().unwrap_or(usize::MAX);
    lines
        .iter()
        .map(|l| {
            if blank(l) {
                l.to_string()
            } else {
                let i = indent(l);
                if all_commented {
                    let n = if i + n < l.len() && l.as_bytes()[i + n] == b' ' { n + 1 } else { n };
                    format!("{}{}", &l[..i], &l[i + n..])
                } else {
                    format!("{}{} {}", &l[..col], prefix, &l[col..])
                }
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// the innermost bracket pair that holds `[a, b)` and is larger than it, as (open, past the close)
fn enclosing_pair(pairs: &[(i64, i64)], a: usize, b: usize) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    for (o, c) in pairs {
        let (o, c) = (clamp_pos(*o), clamp_pos(*c));
        if o <= a && b <= c + 1 && (o, c + 1) != (a, b) {
            match best {
                Some((bo, bc)) if bc - bo <= c + 1 - o => {}
                _ => best = Some((o, c + 1)),
            }
        }
    }
    best
}

/// the caret across the bracket beside it, else out to the opener of the pair around it
fn bracket_jump(pairs: &[(i64, i64)], caret: usize) -> Option<usize> {
    for (o, c) in pairs {
        let (o, c) = (clamp_pos(*o), clamp_pos(*c));
        if o == caret {
            return Some(c + 1);
        } else if c + 1 == caret {
            return Some(o);
        }
    }
    enclosing_pair(pairs, caret, caret).map(|(o, _)| o)
}

/// what a double click selects at `i`: the word there, else the run of blanks, else the one
/// punctuation character; nothing on a line break
pub fn word_at(text: &str, i: usize) -> (usize, usize) {
    let b = text.as_bytes();
    let n = b.len();
    let class_of = |c: u8| -> i32 {
        if word_char(c) {
            1
        } else if c == b' ' || c == b'\t' {
            2
        } else if c == b'\n' || c == b'\r' {
            0
        } else {
            3
        }
    };
    let pick = if i < n && class_of(b[i]) != 0 {
        Some(i)
    } else if i > 0 && class_of(b[i - 1]) != 0 {
        Some(i - 1)
    } else {
        None
    };
    match pick {
        None => (i, i),
        Some(p) if class_of(b[p]) == 3 => (p, p + 1),
        Some(p) => {
            let k = class_of(b[p]);
            let mut a = p;
            let mut e = p + 1;
            while a > 0 && class_of(b[a - 1]) == k {
                a -= 1;
            }
            while e < n && class_of(b[e]) == k {
                e += 1;
            }
            (a, e)
        }
    }
}


// ---- the retained edit state ----

impl Ui {
    /// The byte of kit text whose caret is nearest `x` points from its start (pxui_text's hit test).
    pub(crate) fn text_caret_at(&mut self, size: Option<i64>, text: &str, x: f32) -> usize {
        self.styled_caret_at(&kit_style(size.unwrap_or(self.font_px()), 0.0), text, x)
    }

    fn styled_caret_at(&mut self, style: &pxui_text::Style, text: &str, x: f32) -> usize {
        let t = self.text_mut();
        let (key, m) = lay_out(t, style, 0.0, text);
        t.hit(key, x, m.h / 2.0).min(text.len())
    }

    pub fn text_undo_bytes(&self) -> usize {
        self.text_undo_held as usize
    }

    fn enforce_text_undo(&mut self) {
        let bytes = |ui: &Ui| {
            stack_bytes(&ui.edit_undo) + stack_bytes(&ui.edit_redo)
                + ui.edit_shelf.iter().map(|entry| {
                    entry.value.capacity() + stack_bytes(&entry.undo) + stack_bytes(&entry.redo)
                        + entry.pending.as_ref().map_or(0, |(edit, _)| edit.text.capacity())
                }).sum::<usize>()
                + ui.edit_pending.as_ref().map_or(0, |(edit, _)| edit.text.capacity())
        };
        let mut held = bytes(self);
        while held > TEXT_UNDO_BYTE_CAP || self.edit_undo.len() > TEXT_UNDO_STEPS {
            if held > TEXT_UNDO_BYTE_CAP && self.edit_shelf.pop().is_some() {
                held = bytes(self);
                continue;
            }
            let stack = if self.edit_undo.len() >= self.edit_redo.len() { &mut self.edit_undo } else { &mut self.edit_redo };
            let Some(oldest) = stack.front() else { break };
            let group = oldest.group;
            // Keep one operation available even when the operation itself exceeds the cap.
            if stack.back().is_some_and(|d| d.group == group) {
                break;
            }
            while stack.front().is_some_and(|d| d.group == group) {
                stack.pop_front();
            }
            held = bytes(self);
        }
        self.text_undo_held = held as i64;
    }

    fn shelve_text_edit(&mut self) {
        let end = self.edit_value.len();
        if self.edit_owner == 0 || self.edit_secure || (self.edit_undo.is_empty() && self.edit_redo.is_empty() && self.edit_pending.is_none()
            && (self.edit_caret, self.edit_anchor) == (end, end)) {
            return;
        }
        const SLOTS: usize = 4;
        // Reserve the small working buffers together when the first non-secure history is shelved.
        if self.edit_shelf.capacity() == 0 {
            self.edit_shelf.reserve_exact(SLOTS);
            self.edit_shelf_spares = (0..SLOTS).map(|_| ShelfEntry {
                value: String::with_capacity(64),
                undo: VecDeque::with_capacity(4),
                ..ShelfEntry::default()
            }).collect();
        }
        let mut entry = if self.edit_shelf.len() == SLOTS {
            self.edit_shelf.pop().unwrap_or_default()
        } else {
            self.edit_shelf_spares.pop().unwrap_or_default()
        };
        entry.value.clear();
        entry.undo.clear();
        entry.redo.clear();
        entry.key = self.edit_owner;
        entry.selection = (self.edit_caret, self.edit_anchor);
        std::mem::swap(&mut self.edit_value, &mut entry.value);
        std::mem::swap(&mut self.edit_undo, &mut entry.undo);
        std::mem::swap(&mut self.edit_redo, &mut entry.redo);
        entry.pending = self.edit_pending.take();
        self.edit_shelf.insert(0, entry);
    }

    /// Start a fresh edit, with the requested selection and empty local history.
    pub(crate) fn reset_edit(&mut self, key: i64, text: &str, anchor: usize) {
        if self.edit_owner != key {
            if self.edit_secure && self.focus_key() == self.edit_owner { self.secure_selection = (self.edit_owner, self.edit_caret, self.edit_anchor); }
            self.shelve_text_edit();
        }
        if self.focus_key() == key { self.edit_focus = key; }
        self.edit_owner = key;
        self.edit_secure = false;
        self.edit_value.clear();
        self.edit_value.push_str(text);
        self.edit_caret = text.len();
        self.edit_anchor = text.floor_char_boundary(anchor);
        self.edit_scroll_x = 0.0;
        self.edit_undo.clear();
        self.edit_redo.clear();
        self.edit_group = None;
        self.edit_pending = None;
        self.edit_unit = None;
        self.edit_column = -1.0;
        self.enforce_text_undo();
    }

    pub fn load_text_edit(&mut self, key: i64, text: &str) -> TextEdit {
        self.load_text_edit_into(key, text, String::new())
    }

    pub(crate)     fn load_text_edit_into(&mut self, key: i64, text: &str, mut buffer: String) -> TextEdit {
        self.edit_menu.was_focused = self.edit_focus == key;
        // Headroom so a typed character does not realloc the recycled edit_work buffer; 1 KiB holds most messages.
        let room = (text.len() + 64).max(1024);
        if buffer.capacity() < room {
            buffer.reserve(room - buffer.len());
        }
        if self.edit_owner == key && self.edit_secure { self.reset_edit(key, text, text.len()); }
        if self.edit_owner != key || self.edit_value != text {
            let matching = self.edit_shelf.iter().position(|entry| entry.key == key && entry.value == text);
            let restored = matching.or_else(|| {
                if self.edit_owner == key { None } else { self.edit_shelf.iter().position(|entry| entry.key == key) }
            }).map(|i| self.edit_shelf.remove(i));
            if self.edit_owner != key || restored.is_some() {
                // reset_edit shelves on owner changes. Only a restore within the same field needs to shelve here.
                if self.edit_owner == key { self.shelve_text_edit(); }
                let initial = if restored.is_some() { "" } else { text };
                self.reset_edit(key, initial, initial.len());
                if let Some(entry) = restored {
                    self.edit_value = entry.value;
                    (self.edit_caret, self.edit_anchor) = entry.selection;
                    self.edit_undo = entry.undo;
                    self.edit_redo = entry.redo;
                    self.edit_pending = entry.pending;
                }
            }
            if self.edit_value != text {
                self.edit_menu.close();
                let change = TextDiff::between(&self.edit_value, text);
                let selection = change.selection((self.edit_caret, self.edit_anchor));
                if self.edit_pending.is_some() {
                    self.finish_text_change_to(text, selection);
                } else if history_conflicts(&self.edit_undo, change, false) || history_conflicts(&self.edit_redo, change, true) {
                    self.shelve_text_edit();
                    if let Some(entry) = self.edit_shelf.first() {
                        branch_text_history(&entry.undo, &mut self.edit_undo, change, false);
                        branch_text_history(&entry.redo, &mut self.edit_redo, change, true);
                    }
                } else {
                    rebase_text_history(&mut self.edit_undo, change, false);
                    rebase_text_history(&mut self.edit_redo, change, true);
                }
                self.edit_value.clear();
                self.edit_value.push_str(text);
                (self.edit_caret, self.edit_anchor) = selection;
                self.edit_group = None;
                self.edit_unit = None;
                self.edit_column = -1.0;
            }
            self.enforce_text_undo();
        }
        // Keep room for the next typed change as well as today's value.
        self.reserve_text_edit_value(text.len());
        if self.focus_key() == key { self.edit_focus = key; }
        // A screen reader's Select lands in whichever field loads its edit.
        if let Some((anchor, caret)) = self.a11y_select_of(key) {
            let byte = |chars: u32| text.char_indices().nth(chars as usize).map_or(text.len(), |(b, _)| b);
            (self.edit_anchor, self.edit_caret) = (byte(anchor), byte(caret));
            self.edit_group = None;
        }
        buffer.clear();
        buffer.push_str(text);
        TextEdit { text: buffer, caret: self.edit_caret, anchor: self.edit_anchor }
    }

    fn load_secure_edit(&mut self, key: i64, text: &str, mut buffer: String) -> TextEdit {
        self.edit_menu.was_focused = self.edit_focus == key;
        if self.edit_owner != key || !self.edit_secure {
            self.reset_edit(key, "", 0);
            self.edit_shelf.retain(|entry| entry.key != key);
            self.enforce_text_undo();
            self.edit_secure = true;
            let (owner, caret, anchor) = std::mem::take(&mut self.secure_selection);
            (self.edit_caret, self.edit_anchor) = if owner == key { (caret.min(text.len()), anchor.min(text.len())) } else { (text.len(), text.len()) };
        }
        if self.focus_key() == key {
            self.edit_focus = key;
            self.clear_composition();
        }
        buffer.clear();
        buffer.push_str(text);
        TextEdit {
            text: buffer,
            caret: text.floor_char_boundary(self.edit_caret),
            anchor: text.floor_char_boundary(self.edit_anchor),
        }
    }

    fn reserve_text_edit_value(&mut self, len: usize) {
        if self.edit_value.capacity() < len + 4 {
            self.edit_value.reserve((len + 64).saturating_sub(self.edit_value.len()));
        }
    }

    pub(crate) fn save_text_edit(&mut self, edit: &TextEdit) {
        self.finish_text_change(edit);
        self.update_edit_menu(edit);
        if !self.edit_secure && self.edit_value != edit.text {
            // Grow with the edit so that loading its saved value needs no more room.
            self.reserve_text_edit_value(edit.text.len());
            self.edit_value.clone_from(&edit.text);
        }
        self.edit_caret = edit.caret;
        self.edit_anchor = edit.anchor;
    }

    /// Stages the before-state for commands that may make several replacements.
    pub fn remember(&mut self, edit: &TextEdit, typing: bool) {
        if self.edit_secure { return; }
        self.finish_text_change(edit);
        self.edit_pending = Some((edit.clone(), typing));
        self.enforce_text_undo();
    }

    /// Stage a replacement for a resolved key, without changing the active editor.
    pub fn remember_key(&mut self, key: i64, edit: TextEdit, typing: bool) {
        if key == self.edit_owner {
            if self.edit_secure { return; }
            self.finish_text_change(&edit);
            self.edit_pending = Some((edit, typing));
        } else if let Some(entry) = self.edit_shelf.iter_mut().find(|entry| entry.key == key) {
            if let Some((before, _)) = entry.pending.take() {
                if before.text != edit.text {
                    let diff = TextDiff::between(&before.text, &edit.text);
                    self.edit_serial += 1;
                    entry.undo.push_back(EditDelta {
                        start: diff.start,
                        removed: UndoBytes::from_str(&before.text[diff.start..diff.end]),
                        inserted: UndoBytes::from_str(&edit.text[diff.start..diff.start + diff.inserted]),
                        before: (before.caret, before.anchor),
                        after: (edit.caret, edit.anchor),
                        group: self.edit_serial,
                    });
                    entry.redo.clear();
                }
            }
            entry.value.clone_from(&edit.text);
            entry.selection = (edit.caret, edit.anchor);
            entry.pending = Some((edit, typing));
        } else {
            return;
        }
        self.enforce_text_undo();
    }

    fn finish_text_change(&mut self, edit: &TextEdit) {
        self.finish_text_change_to(&edit.text, (edit.caret, edit.anchor));
    }

    fn finish_text_change_to(&mut self, text: &str, selection: (usize, usize)) {
        if let Some((before, typing)) = self.edit_pending.take() {
            let diff = TextDiff::between(&before.text, text);
            self.record_text_change(
                diff.start, &before.text[diff.start..diff.end], &text[diff.start..diff.start + diff.inserted],
                (before.caret, before.anchor), selection, typing.then_some(EditRun::Insert), false,
            );
        }
    }

    fn record_text_change(&mut self, start: usize, removed: &str, inserted: &str, before: (usize, usize), after: (usize, usize), run: Option<EditRun>, join: bool) {
        if self.edit_secure { return; }
        if removed == inserted {
            self.enforce_text_undo();
            return;
        }
        self.edit_revision = self.edit_revision.wrapping_add(1);
        self.edit_diff = Some(TextDiff { start, end: start + removed.len(), inserted: inserted.len() });
        let time = self.input_frame_time().unwrap_or(0.0);
        let join = join || self.edit_group.is_some_and(|(kind, caret, last)| {
            Some(kind) == run && before == (caret, caret) && time >= last && time - last < 1.0
        });
        if !join {
            self.edit_serial += 1;
        }
        let merged = join && self.edit_undo.back_mut().is_some_and(|last| {
            if last.group != self.edit_serial {
                return false;
            }
            if removed.is_empty() && last.start + last.inserted.len() == start {
                last.inserted.push_str(inserted);
            } else if inserted.is_empty() && last.inserted.is_empty() && last.start == start {
                last.removed.push_str(removed);
            } else {
                return false;
            }
            last.after = after;
            true
        });
        if !merged {
            self.edit_undo.push_back(EditDelta {
                start, removed: UndoBytes::from_str(removed), inserted: UndoBytes::from_str(inserted),
                before, after, group: self.edit_serial,
            });
        }
        self.edit_group = run.map(|kind| (kind, after.0, time));
        self.edit_redo.clear();
        self.enforce_text_undo();
    }

    pub(crate) fn edit_replacement(&mut self, edit: &mut TextEdit, start: usize, stop: usize, inserted: &str, run: Option<EditRun>) -> bool {
        self.finish_text_change(edit);
        self.edit_menu.close();
        let caret = start + inserted.len();
        let changed = edit.text[start..stop] != *inserted;
        self.record_text_change(start, &edit.text[start..stop], inserted, (edit.caret, edit.anchor), (caret, caret), run, false);
        edit.text.replace_range(start..stop, inserted);
        (edit.caret, edit.anchor) = (caret, caret);
        changed
    }

    fn undo_text(&mut self, edit: &mut TextEdit, redo: bool) -> bool {
        self.finish_text_change(edit);
        self.edit_menu.close();
        self.edit_group = None;
        let (stack, other) = if redo { (&mut self.edit_redo, &mut self.edit_undo) } else { (&mut self.edit_undo, &mut self.edit_redo) };
        let Some(group) = stack.back().map(|d| d.group) else { return false };
        self.edit_revision = self.edit_revision.wrapping_add(1);
        self.edit_diff = None;
        let before = (edit.caret, edit.anchor);
        let already_replayed = other.len();
        while stack.back().is_some_and(|d| d.group == group) {
            let delta = stack.pop_back().unwrap();
            if !delta.replay(edit, redo) {
                // If a stale range breaks a group, unwind the earlier deltas before dropping history.
                while other.len() > already_replayed {
                    let delta = other.pop_back().unwrap();
                    delta.replay(edit, !redo);
                }
                (edit.caret, edit.anchor) = before;
                stack.clear();
                other.clear();
                self.enforce_text_undo();
                return false;
            }
            other.push_back(delta);
        }
        self.enforce_text_undo();
        true
    }

    /// An exhausted stack reports the key. The host decides whether document undo applies.
    fn pass_undo(&mut self, edit: &mut TextEdit, redo: bool) -> bool {
        if self.undo_text(edit, redo) {
            return true;
        }
        self.set_passed_undo(if redo { UndoKind::Redo } else { UndoKind::Undo });
        false
    }

    fn end_group_on_move(&mut self, edit: &TextEdit) {
        if self.edit_group.is_some_and(|(_, caret, _)| (edit.caret, edit.anchor) != (caret, caret)) {
            self.edit_group = None;
        }
    }

    fn copy_text_selection(&mut self, edit: &TextEdit) {
        let (start, stop) = text_selection(edit);
        if start != stop {
            self.copy(&edit.text[start..stop]);
            self.edit_menu.close();
        }
    }

    pub(crate) fn read_only_text_event(&mut self, edit: &mut TextEdit, modifiers: &[Key], event: &Event) -> bool {
        match clipboard_command(self.command_modifiers(modifiers), event) {
            Some('c') => self.copy_text_selection(edit),
            Some('a') => { self.edit_text_event(true, edit, &|_| false, modifiers, event); }
            _ if matches!(event, Event::KeyPressed(Key::ArrowLeft | Key::ArrowRight | Key::Home | Key::End)) => {
                self.edit_text_event(true, edit, &|_| false, modifiers, event);
            }
            _ => return false,
        }
        true
    }

    /// A press places the caret (Shift extends the selection), a double click selects the word
    /// there, a triple click the `line_of` range; the drag that follows extends by the same unit.
    pub(crate) fn press_select(&mut self, edit: &mut TextEdit, shift: bool, clicks: i64, line_of: &dyn Fn(&TextEdit, usize) -> (usize, usize), at: usize) {
        self.edit_group = None;
        if clicks < 2 {
            edit.caret = at;
            if !shift {
                edit.anchor = at;
            }
            self.edit_unit = None;
        } else {
            let (a, b) = if clicks == 2 { word_at(&edit.text, at) } else { line_of(edit, at) };
            edit.anchor = a;
            edit.caret = b;
            self.edit_unit = Some((a, b, clicks));
        }
    }

    pub(crate) fn drag_select(&mut self, edit: &mut TextEdit, line_of: &dyn Fn(&TextEdit, usize) -> (usize, usize), at: usize) {
        self.edit_group = None;
        match self.edit_unit {
            None => edit.caret = at,
            Some((a, b, clicks)) => {
                let (c, d) = if clicks == 2 { word_at(&edit.text, at) } else { line_of(edit, at) };
                if c < a {
                    edit.anchor = b;
                    edit.caret = c;
                } else {
                    edit.anchor = a;
                    edit.caret = b.max(d);
                }
            }
        }
    }

    pub(crate) fn point_text_caret(&mut self, size: Option<i64>, edit: &mut TextEdit, signal: &Signal, shift: bool, x: f32, right: f32) {
        self.point_styled_caret(&kit_style(size.unwrap_or(self.font_px()), 0.0), edit, signal, shift, x, right);
    }

    pub(crate) fn point_styled_caret(&mut self, style: &pxui_text::Style, edit: &mut TextEdit, signal: &Signal, shift: bool, x: f32, right: f32) {
        if self.earlier_press.is_none() && signal.button != Some(MouseButton::LeftButton) { return; }
        let scroll = self.edit_scroll_x;
        let at = |ui: &mut Ui, px: f32, text: &str| ui.styled_caret_at(style, text, 0.0f32.max(right.min(px) - x + scroll));
        let line_of = |e: &TextEdit, _: usize| (0, e.text.len());
        let touch = self.using_touch();
        let press = |ui: &mut Ui, edit: &mut TextEdit, px: f32, clicks, shift| {
            let a = at(ui, px, &edit.text);
            let near = if touch { (at(ui, px - TOUCH_REACH, &edit.text), at(ui, px + TOUCH_REACH, &edit.text)) } else { (a, a) };
            if !touch || !ui.edit_menu_press(edit, clicks, a, near) { ui.press_select(edit, shift, clicks, &line_of, a); }
        };
        if let Some(earlier) = self.earlier_press {
            press(self, edit, earlier.point.0, earlier.clicks, earlier.shift);
            return;
        }
        if signal.pressed { press(self, edit, signal.press_point.0, signal.clicks, shift); }
        // a finger is never quite still: it selects once it has left the point it pressed
        let away = (signal.pointer.0 - signal.press_point.0).hypot(signal.pointer.1 - signal.press_point.1);
        if (signal.dragging || (signal.held && signal.pointer != signal.press_point)) && (!touch || away >= 10.0) {
            if self.edit_menu_drag() {
                let a = at(self, signal.press_point.0, &edit.text);
                self.press_select(edit, shift, signal.clicks, &line_of, a);
            }
            let px = signal.pointer.0;
            if px < x {
                self.edit_scroll_x = 0.0f32.max(self.edit_scroll_x - 1.0f32.max(24.0f32.min((x - px) * 0.25)));
            } else if px > right {
                self.edit_scroll_x += 1.0f32.max(24.0f32.min((px - right) * 0.25));
            }
            let scroll = self.edit_scroll_x;
            let a = self.styled_caret_at(style, &edit.text, 0.0f32.max(right.min(px) - x + scroll));
            self.drag_select(edit, &line_of, a);
        }
    }

    /// The keys every text widget shares, as the host binds them. On Apple: Command-A/C/X/V,
    /// Command-Z and Shift-Command-Z (or Command-Y) undo and redo, Option-arrows move by words,
    /// Command-arrows and Home/End by lines, Option-Backspace/Delete take a word,
    /// Command-Backspace/Delete the line to the caret. Elsewhere Ctrl replaces Command and Option
    /// (Ctrl-arrows and Ctrl-Backspace move and delete by words; Home and End are the lines).
    /// Returns whether the text changed.
    pub(crate) fn edit_text_event(&mut self, multiline: bool, edit: &mut TextEdit, accept: &dyn Fn(&str) -> bool, modifiers: &[Key], event: &Event) -> bool {
        let command = self.command_modifiers(modifiers);
        let shift = modifiers.contains(&Key::Shift);
        // Command moves and deletes by lines on Apple only; elsewhere Ctrl moves by words
        let line = self.line_modifiers(modifiers);
        let word = input::word_held(self.platform(), modifiers);
        let selected = |e: &TextEdit| e.caret != e.anchor;
        let clip = clipboard_command(command, event);
        match clip {
            Some('c' | 'x' | 'z' | 'y') if self.edit_secure => {
                if let Event::KeyPressed(key) = event { self.take_key(*key); }
                return false;
            }
            Some('a') => {
                self.edit_group = None;
                edit.anchor = 0;
                edit.caret = edit.text.len();
                return false;
            }
            Some(key @ ('c' | 'x')) => {
                let (start, stop) = text_selection(edit);
                if start == stop {
                    return false;
                }
                self.copy_text_selection(edit);
                if key == 'x' {
                    return self.edit_replacement(edit, start, stop, "", None);
                }
                return false;
            }
            Some('v') => {
                self.edit_group = None;
                self.request_paste();
                return false;
            }
            Some('z') => return self.pass_undo(edit, shift),
            Some('y') => return self.pass_undo(edit, true),
            _ => {}
        }
        match event {
            // A single-line field discards the pasted line breaks.
            Event::Paste(text) => {
                let filtered;
                let text = if multiline || !text.contains(['\n', '\r']) {
                    text.as_str()
                } else {
                    filtered = text.chars().filter(|c| *c != '\n' && *c != '\r').collect::<String>();
                    &filtered
                };
                self.edit_group = None;
                let (start, stop) = text_selection(edit);
                accept(text) && self.edit_replacement(edit, start, stop, text, None)
            }
            Event::TextInput(text) if accept(text) => {
                let (start, stop) = text_selection(edit);
                self.edit_replacement(edit, start, stop, text, Some(EditRun::Insert))
            }
            Event::KeyPressed(Key::Backspace) => {
                let target = if line {
                    line_start(&edit.text, edit.caret)
                } else if word {
                    word_left(&edit.text, edit.caret)
                } else {
                    previous_utf8(&edit.text, edit.caret)
                };
                self.delete_to(edit, target, EditRun::Backspace)
            }
            Event::KeyPressed(Key::Delete) => {
                let target = if line {
                    line_end(&edit.text, edit.caret)
                } else if word {
                    word_right(&edit.text, edit.caret)
                } else {
                    next_utf8(&edit.text, edit.caret)
                };
                self.delete_to(edit, target, EditRun::Delete)
            }
            Event::KeyPressed(Key::ArrowLeft) => {
                let target = if line {
                    line_start(&edit.text, edit.caret)
                } else if word {
                    word_left(&edit.text, edit.caret)
                } else if selected(edit) && !shift {
                    text_selection(edit).0
                } else {
                    previous_utf8(&edit.text, edit.caret)
                };
                move_caret(edit, target, shift);
                self.end_group_on_move(edit);
                false
            }
            Event::KeyPressed(Key::ArrowRight) => {
                let target = if line {
                    line_end(&edit.text, edit.caret)
                } else if word {
                    word_right(&edit.text, edit.caret)
                } else if selected(edit) && !shift {
                    text_selection(edit).1
                } else {
                    next_utf8(&edit.text, edit.caret)
                };
                move_caret(edit, target, shift);
                self.end_group_on_move(edit);
                false
            }
            Event::KeyPressed(Key::Home) => {
                let t = line_start(&edit.text, edit.caret);
                move_caret(edit, t, shift);
                self.end_group_on_move(edit);
                false
            }
            Event::KeyPressed(Key::End) => {
                let t = line_end(&edit.text, edit.caret);
                move_caret(edit, t, shift);
                self.end_group_on_move(edit);
                false
            }
            _ => false,
        }
    }

    /// the selection, else from the caret to `target`
    fn delete_to(&mut self, edit: &mut TextEdit, target: usize, kind: EditRun) -> bool {
        let (start, stop) = if edit.caret == edit.anchor {
            (edit.caret.min(target), edit.caret.max(target))
        } else {
            text_selection(edit)
        };
        self.edit_replacement(edit, start, stop, "", Some(kind))
    }
}

pub(crate) fn move_caret(edit: &mut TextEdit, target: usize, shift: bool) {
    edit.caret = target;
    if !shift {
        edit.anchor = target;
    }
}

#[allow(clippy::too_many_arguments)]
pub fn paint_text_edit(
    paint: &mut Paint,
    size: Option<i64>,
    right: bool,
    inset: f32,
    marks: Option<(Rgba, Rgba)>,
    control: IRect,
    y: i64,
    composition: &str,
    edit: &TextEdit,
) {
    paint_text_edit_ref(paint,size,right,inset,marks,control,y,composition,&edit.text,edit.caret,edit.anchor,None);
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_staged_edit(
    paint: &mut Paint, key: i64, range: std::ops::Range<usize>, size: Option<i64>, inset: f32,
    marks: Option<(Rgba, Rgba)>, control: IRect, y: i64, caret: usize, anchor: usize, custom: Option<(pxui_text::Style, Rgba, Option<Rgba>)>,
) {
    let text = std::mem::take(&mut paint.edit_text);
    if paint.edit_focus == key {
        let composition = std::mem::take(&mut paint.composition);
        paint_text_edit_ref(paint, size, false, inset, marks, control, y, &composition, &text[range], caret, anchor, custom);
        paint.composition = composition;
    } else {
        let (ime, scroll) = (paint.ime, paint.edit_scroll_x);
        paint_text_edit_ref(paint, size, false, inset, marks, control, y, "", &text[range], caret, anchor, custom);
        (paint.ime, paint.edit_scroll_x) = (ime, scroll);
    }
    paint.edit_text = text;
}

#[allow(clippy::too_many_arguments)]
fn paint_text_edit_ref(paint:&mut Paint,size:Option<i64>,right:bool,inset:f32,marks:Option<(Rgba,Rgba)>,control:IRect,y:i64,composition:&str,text:&str,caret:usize,anchor:usize,custom:Option<(pxui_text::Style,Rgba,Option<Rgba>)>) {
    let (style, ink, selected_ink) = custom.map_or_else(
        || (kit_style(size.unwrap_or(paint.font_size), 0.0), None, None),
        |(style, ink, selected_ink)| (style, Some(ink), selected_ink));
    let (cx, cy, cw, ch) = control;
    // the selection and caret colours (the field look's); `None` hides the caret
    let (tint, caret_color) = match marks {
        Some((selection, caret)) => (selection, Some(caret)),
        None => (paint.theme.tint(), None),
    };
    let composing = !composition.is_empty();
    if !composing { paint.text.rekey_edited(pxui_text::content_key(&style, 0.0, text, &[])); }
    let (start,end) = if composing {(caret.min(anchor),caret.max(anchor))} else {(caret,caret)};
    let before = &text[..start];
    let after = &text[end..];
    let byte = |at:i64|composition.char_indices().nth(at.max(0) as usize).map_or(composition.len(),|(byte,_)|byte);
    let (selected,count) = paint.composition_selection;
    let marked = (byte(selected),byte(selected.max(0).saturating_add(count.max(0))));
    // A styled single-line field uses the label baseline and reserves only its caret at the end.
    let line_box = style.line_height > 0.0;
    let visible = 1.max(cw - if line_box { 1 } else { 4 }) as f32;
    let preedit_width = if composing {paint.text_metrics(&style, 0.0, composition).w} else {0.0};
    let full = if composing {paint.text_metrics(&style, 0.0, before).w+preedit_width+paint.text_metrics(&style, 0.0, after).w} else {paint.text_metrics(&style, 0.0, text).w};
    let scroll = 0.0f32.max(paint.edit_scroll_x.min(0.0f32.max(full - visible)));
    let insertion_width = paint.styled_caret_x(&style, &text, start);
    let caret_width = insertion_width + if composing {paint.styled_caret_x(&style,composition,marked.1)} else {0.0};
    let scroll = if caret_width < scroll {
        caret_width
    } else if caret_width - scroll > visible {
        caret_width - visible
    } else {
        scroll
    };
    paint.edit_scroll_x = scroll;
    // a number keeps its right edge while it is edited, until it outgrows the field
    let origin = if right && full <= visible { (cx + cw - 2) as f32 - full } else { cx as f32 + inset };
    let text_x = origin - scroll;
    let insertion_x = text_x + insertion_width;
    let caret_x = text_x + caret_width;
    if paint.ime.is_none() {
        let anchor_x = if composing || caret == anchor { caret_x } else { text_x + paint.styled_caret_x(&style, text, anchor) };
        paint.edit_anchor_x = (anchor_x - cx as f32).clamp(0.0, cw.clamp(0, i64::from(u16::MAX)) as f32) as u16;
    }
    paint.input_region(caret_x - cx as f32, cx as f32, cy as f32, cw as f32, ch as f32);
    let previous_clip = paint.clip_rect;
    paint.clip_rect = previous_clip.intersect(Rect::new(cx as f32, cy as f32, cw as f32, ch as f32));
    if !composing && caret != anchor {
        let (start, stop) = (caret.min(anchor),caret.max(anchor));
        paint.styled_selection_fill(&style,&text,(start,stop),(text_x,cy as f32+0.5),1.max(ch-2) as f32,tint);
    }
    let draw = |paint: &mut Paint, x, text: &str| {
        if line_box { paint.text_styled((x, y as f32), &style, 0.0, ink, text); }
        else { paint.text_em((x, y as f32), &style, 0.0, ink, text); }
    };
    if composition.is_empty() {
        if let Some(selected_ink) = selected_ink.filter(|_| caret != anchor) {
            let (start, stop) = (caret.min(anchor), caret.max(anchor));
            let span = pxui_types::TextSpan::new(start as u32, stop as u32).color(selected_ink);
            paint.text_em_spans((text_x, y as f32), &style, ink, text, &[span]);
        } else if !text.is_empty() {
            draw(paint, text_x, text);
        }
    } else {
        if !before.is_empty() { draw(paint, text_x, before); }
        paint.styled_selection_fill(&style,composition,marked,(insertion_x,cy as f32+0.5),1.max(ch-2) as f32,tint);
        if !composition.is_empty() { draw(paint, insertion_x, composition); }
        if !after.is_empty() { draw(paint, insertion_x + preedit_width, after); }
        paint.fill(insertion_x,(cy+ch-2) as f32,preedit_width,1.0,caret_color.unwrap_or(paint.theme.foreground));
    }
    // the caret is the line of the text it sits in: 14 at body size, 2.5 into a 20-point field and as centred in a taller one
    let (caret_y, caret_h) = match size {
        None => (cy as f32 + (ch as f32 - 15.0) / 2.0, 14.0),
        Some(size) => {
            let h = size as f32 * 1.1;
            (cy as f32 + (ch as f32 - h) / 2.0, h)
        }
    };
    if let Some(color) = caret_color {
        paint.fill(caret_x, caret_y, 1.0, caret_h, color);
    }
    paint.clip_rect = previous_clip;
}

pub struct NumParams {
    pub size: Option<i64>,
    pub control: Option<IRect>,
    pub click_to_edit: bool,
    pub edit_request: bool,
    pub alt_to_edit: bool,
    pub align_right: bool,
}

impl Default for NumParams {
    fn default() -> NumParams {
        NumParams { size: None, control: None, click_to_edit: false, edit_request: false, alt_to_edit: false, align_right: false }
    }
}

impl Ui {
    /// Numeric label editing shared by float and integer sliders. The retained state records
    /// validity; `parse` validates the edit buffer. Returns the committed value and whether an
    /// editor is open.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn numeric_editor(
        &mut self,
        p: &NumParams,
        accept: &dyn Fn(&str) -> bool,
        row: &UiBox,
        signal: &Signal,
        keys: &[(Event, Vec<Key>)],
        current: &dyn Fn() -> String,
        parse: &dyn Fn(&str) -> Option<String>,
    ) -> (Option<String>, bool) {
        numeric_editor_body(self, p, accept, row, signal, keys, current, parse)
    }
}

impl Ui {
    /// A single-line field. A click places the caret and Shift-click or a drag extends the
    /// selection, a double click selects the word (a triple the line), the word keys move and
    /// delete by words, Command-arrows (Apple) and Home/End move by lines, Command-A/C/X/V select
    /// all, copy, cut and paste, and Command-Z, Shift-Command-Z (or Command-Y) undo and redo the
    /// focused text. The result is the new value on the frames that change it.
    /// A text field keyed and named `text` with the default traits: the new text when it changed.
    pub fn text_field(&mut self, text: &str, value: &str) -> Option<String> {
        text_field_body(self, text, text, value, pxui_types::TextTraits::default(), 0, false, None).then(|| self.returned.clone())
    }

    /// A text field keyed by `key` and named `name` to a screen reader (unnamed when `name` is empty) with the traits `options`: the new text
    /// when it changed, borrowed until the next call on the Ui.
    pub fn text_field_keyed(&mut self, key: &str, name: &str, value: &str, options: pxui_types::TextTraits, focus: u8, secure: bool) -> Option<&str> {
        text_field_body(self, key, name, value, options, focus, secure, None).then_some(self.returned.as_str())
    }

    /// A borderless single-line field. Reject an invalid font or line before building the row.
    #[allow(clippy::too_many_arguments)]
    pub fn text_field_styled(&mut self, key: &str, name: &str, value: &str, options: pxui_types::TextTraits, focus: u8, secure: bool,
        label: &pxui_types::text::LabelFields, placeholder: &str, placeholder_color: u16) -> Result<Option<&str>, &'static str> {
        let ink = label.color.map(|token| self.color(token.0));
        let mut line = resolve_label(label, &self.theme().label.idle, self.font_size(), self.row_height(), ink).ok_or("invalid text field typography")?;
        let style = &mut line.style;
        if style.line_height == 0.0 { style.line_height = 1.2 * style.size; }
        if !style.line_height.is_finite() || !style.tracking.is_finite() || self.text_mut().font_metrics(style.font).is_none() {
            return Err("text field needs a loaded font and finite metrics");
        }
        style.wrap = pxui_text::Wrap::None;
        style.align = pxui_text::Align::Left;
        style.ellipsis = pxui_text::Ellipsis::None;
        style.max_lines = 1;
        let bare = (line, placeholder, self.color(placeholder_color));
        Ok(text_field_body(self, key, name, value, options, focus, secure, Some(bare)).then_some(self.returned.as_str()))
    }
}

pub fn context_clicked(signal: &Signal) -> bool {
    let ((px, py), (rx, ry)) = (signal.press_point, signal.release_point);
    signal.released && signal.button == Some(MouseButton::RightButton) && (px - rx) * (px - rx) + (py - ry) * (py - ry) < 16.0
}

// ------------------------------------------------------------------ text area

type Rows = Rc<Vec<(usize, usize, usize)>>;
type Notes = Vec<(usize, Option<(i64, i64)>, String)>;
type AreaMessage = (i64, Option<(i64, i64)>, String);

type PaintedRows = Rc<std::cell::RefCell<Vec<[MonoRun; 2]>>>;

/// What one text area keeps between frames so a warm frame with the same data copies nothing: the data as shared lists, and the note rows for
/// the last text rows. Bounded: `AREA_CACHE` areas, the oldest slot replaced.
pub(crate) struct AreaCacheEntry {
    painted: PaintedRows,
    pairs: Vec<(i64, i64)>,
    key: i64,
    messages: Rc<Vec<AreaMessage>>,
    chips: Rc<Vec<(i64, i64, Rgba)>>,
    spans: Rc<Vec<(i64, i64)>>,
    errors: Rc<Vec<i64>>,
    rows: Option<Rows>,
    notes: Rc<Notes>,
}
const AREA_CACHE: usize = 16;

/// A text area's painted data, shared with its cache entry.
struct AreaData {
    messages: Rc<Vec<AreaMessage>>,
    chips: Rc<Vec<(i64, i64, Rgba)>>,
    spans: Rc<Vec<(i64, i64)>>,
    errors: Rc<Vec<i64>>,
}

impl Ui {
    fn area_entry(&mut self, key: i64) -> &mut AreaCacheEntry {
        let at = match self.area_cache.iter().position(|e| e.key == key) {
            Some(at) => at,
            None => {
                let fresh = AreaCacheEntry { painted: Rc::default(), pairs: Vec::new(), key, messages: Rc::default(), chips: Rc::default(), spans: Rc::default(), errors: Rc::default(), rows: None, notes: Rc::default() };
                if self.area_cache.len() < AREA_CACHE { self.area_cache.push(fresh); self.area_cache.len() - 1 } else { let at = key.unsigned_abs() as usize % AREA_CACHE; self.area_cache[at] = fresh; at }
            }
        };
        &mut self.area_cache[at]
    }

    /// Caret x for a text-area row: the kit face is monospace, so one `char_w` per character (no reshape).
    fn caret_x_mono(char_w: f32, text: &str, index: usize) -> f32 {
        text.get(..index.min(text.len())).map_or(0.0, |s| s.chars().count() as f32 * char_w)
    }

    /// The area's data as shared lists: the lists of the last frame when `o` holds the same data, else new ones.
    fn area_data(&mut self, key: i64, o: &TextAreaOpts) -> AreaData {
        let e = self.area_entry(key);
        if *e.messages != o.messages { e.messages = Rc::new(o.messages.clone()); e.rows = None; }
        if *e.chips != o.chips { e.chips = Rc::new(o.chips.clone()); }
        if *e.spans != o.spans { e.spans = Rc::new(o.spans.clone()); }
        if *e.errors != o.errors { e.errors = Rc::new(o.errors.clone()); }
        AreaData { messages: Rc::clone(&e.messages), chips: Rc::clone(&e.chips), spans: Rc::clone(&e.spans), errors: Rc::clone(&e.errors) }
    }

    /// The note rows of `messages` under `rows`: one per message whose line has a row, after that line's last row, in row order; kept while
    /// the messages and rows are the same.
    fn area_notes(&mut self, key: i64, messages: &[AreaMessage], rows: &Rows) -> Rc<Notes> {
        let e = self.area_entry(key);
        if e.messages.as_slice() != messages { e.messages = Rc::new(messages.to_vec()); e.rows = None; }
        if e.rows.as_ref().is_some_and(|r| Rc::ptr_eq(r, rows) || **r == **rows) { return Rc::clone(&e.notes); }
        if messages.is_empty() && e.notes.is_empty() {
            e.rows = Some(Rc::clone(rows));
            return Rc::clone(&e.notes);
        }
        let mut found: Notes = Vec::new();
        for (line, span, message) in messages {
            let mut last: Option<usize> = None;
            for (i, (_, _, logical)) in rows.iter().enumerate() {
                if *logical as i64 == line - 1 {
                    last = Some(i);
                }
            }
            if let Some(l) = last {
                found.push((l, *span, message.clone()));
            }
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        e.notes = Rc::new(found);
        e.rows = Some(Rc::clone(rows));
        Rc::clone(&e.notes)
    }
}

fn start_of(rows: &Rows, i: usize) -> usize {
    rows[i].0
}

fn stop_of(rows: &Rows, i: usize) -> usize {
    rows[i].1
}

fn row_text<'a>(text: &'a str, rows: &Rows, i: usize) -> &'a str {
    &text[start_of(rows, i)..stop_of(rows, i)]
}

/// the row holding byte `index`
pub fn row_at(rows: &[(usize, usize, usize)], index: usize) -> usize {
    let (mut low, mut high) = (0usize, rows.len() - 1);
    while low < high {
        let middle = (low + high + 1) / 2;
        if rows[middle].0 <= index {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    low
}

fn slot_of(notes: &Notes, i: usize) -> usize {
    i + notes.iter().filter(|(after, _, _)| *after < i).count()
}

fn row_at_slot(notes: &Notes, count: usize, k: i64) -> usize {
    if notes.is_empty() {
        0.max((count as i64 - 1).min(k)) as usize
    } else {
        let mut i = 0usize;
        while i + 1 < count && (slot_of(notes, i + 1) as i64) <= k {
            i += 1;
        }
        i
    }
}

fn gutter_of(char_w: f32, lines: usize) -> f32 {
    36.0 + char_w * 0.max(lines.checked_ilog10().map_or(1, |d| d + 1) as i64 - 3) as f32
}

fn clamp_pos(v: i64) -> usize {
    v.max(0) as usize
}

/// How a text area wraps: the gutter width follows the number of logical lines, the wrap width
/// follows the gutter.
#[derive(Clone, Copy)]
struct Wrap {
    wrap: bool,
    w: f32,
    char_w: f32,
}

fn area_cols(cfg: Wrap, lines: usize) -> Option<usize> {
    cfg.wrap.then(|| {
        let gutter = gutter_of(cfg.char_w, lines);
        ((cfg.w - gutter - 16.0).max(1.0) / cfg.char_w.max(1.0)).floor() as usize
    })
}

fn newlines(text: &str) -> usize {
    text.bytes().filter(|&byte| byte == b'\n').count()
}

fn push_text_rows(rows: &mut Vec<(usize, usize, usize)>, cols: Option<usize>, text: &str, base: usize, first_line: usize) {
    let n = text.len();
    let mut start = 0usize;
    let mut logical = first_line;
    loop {
        let stop = text[start..].find('\n').map(|i| start + i).unwrap_or(n);
        let mut from = start;
        loop {
            match cols {
                None => {
                    rows.push((base + from, base + stop, logical));
                    break;
                }
                Some(cols) => {
                    let mut i = from;
                    let mut k = 1.max(cols);
                    while k > 0 && i < stop {
                        i += text[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
                        k -= 1;
                    }
                    if i >= stop {
                        rows.push((base + from, base + stop, logical));
                        break;
                    }
                    rows.push((base + from, base + i, logical));
                    from = i;
                }
            }
        }
        if stop < n {
            start = stop + 1;
            logical += 1;
        } else {
            break;
        }
    }
}

#[derive(Default)]
struct AreaState {
    selected: usize,
    chosen: bool,
    closed: bool,
    submitted: bool,
    changed: bool,
    typed: bool,
    pasted: bool,
}

type Scrubbing = Option<(usize, String, f32, bool)>;

impl Ui {
    /// The rows of a text: (start, stop, logical line) with `stop` exclusive and before the
    /// newline. Without `cols` a row is a line; with it a line continues every `cols` characters.
    /// An unchanged text costs no walk: the handle keeps the rows of the last few texts it laid
    /// out, least recently used first out past `set_text_panes` (8 by default: the panes on screen).
    pub fn text_rows(&mut self, cols: Option<usize>, text: &str) -> Rows {
        if let Some(k) = self.text_rows_seen.iter().position(|(c, t, _)| *c == cols && t.as_str() == text) {
            self.text_rows_seen[..=k].rotate_right(1);
            return self.text_rows_seen[0].2.clone();
        }
        self.build_text_rows(cols, text)
    }

    fn build_text_rows(&mut self, cols: Option<usize>, text: &str) -> Rows {
        let (known, mut rows) = self.spare_text_rows();
        push_text_rows(Rc::make_mut(&mut rows), cols, text, 0, 0);
        self.cache_text_rows(cols, text, known, rows)
    }

    /// Empty storage for a text and its rows: that of the text used longest ago, which leaves the full cache, when nothing else holds it.
    fn spare_text_rows(&mut self) -> (Rc<String>, Rows) {
        let old = if self.text_rows_seen.len() >= self.text_panes { self.text_rows_seen.pop() } else { None };
        let (_, mut text, mut rows) = old.unwrap_or_default();
        match (Rc::get_mut(&mut text), Rc::get_mut(&mut rows)) {
            (Some(text), Some(rows)) => { text.clear(); rows.clear(); }
            _ => return Default::default(),
        }
        (text, rows)
    }

    fn cache_text_rows(&mut self, cols: Option<usize>, text: &str, mut known: Rc<String>, rows: Rows) -> Rows {
        Rc::make_mut(&mut known).push_str(text);
        self.text_rows_seen.insert(0, (cols, known, rows.clone()));
        self.text_rows_seen.truncate(self.text_panes);
        rows
    }

    /// How many texts `text_rows` and `text_colors` keep (at least 1): the text panes a UI shows at
    /// once. Each keeps a copy of its text.
    pub fn set_text_panes(&mut self, n: usize) {
        self.text_panes = n.max(1);
        self.text_rows_seen.truncate(self.text_panes);
        self.text_colors_seen.truncate(self.text_panes);
    }

    fn area_rows(&mut self, cfg: Wrap, text: &str) -> Rows {
        if !cfg.wrap {
            return self.text_rows(None, text);
        }
        let mut lines = None;
        if let Some(k) = self.text_rows_seen.iter().position(|(cols, known, rows)| {
            if known.as_str() != text { return false; }
            let count = rows[rows.len() - 1].2 + 1;
            lines = Some(count);
            *cols == area_cols(cfg, count)
        }) {
            self.text_rows_seen[..=k].rotate_right(1);
            return self.text_rows_seen[0].2.clone();
        }
        self.build_text_rows(area_cols(cfg, lines.unwrap_or_else(|| 1 + newlines(text))), text)
    }

    fn update_area_rows(&mut self, cfg: Wrap, old: &str, rows: Rows, text: &str, diff: TextDiff) -> Rows {
        let old_lines = rows[rows.len() - 1].2 + 1;
        let lines = old_lines - newlines(&old[diff.start..diff.end]) + newlines(&text[diff.start..diff.start + diff.inserted]);
        let cols = area_cols(cfg, lines);
        if cols != area_cols(cfg, old_lines) {
            return self.text_rows(cols, text);
        }
        if let Some(k) = self.text_rows_seen.iter().position(|(c, t, _)| *c == cols && t.as_str() == text) {
            self.text_rows_seen[..=k].rotate_right(1);
            return self.text_rows_seen[0].2.clone();
        }

        let first_line = rows[row_at(&rows, diff.start)].2;
        let last_line = rows[row_at(&rows, diff.end)].2;
        let first = rows.partition_point(|&(_, _, line)| line < first_line);
        let last = rows.partition_point(|&(_, _, line)| line <= last_line);
        let shift = |byte: usize| byte - (diff.end - diff.start) + diff.inserted;
        let start = rows[first].0;
        let end = shift(rows[last - 1].1);
        let (known, mut updated) = self.spare_text_rows();
        let next = Rc::make_mut(&mut updated);
        next.reserve(rows.len() + lines.saturating_sub(old_lines));
        next.extend_from_slice(&rows[..first]);
        push_text_rows(next, cols, &text[start..end], start, first_line);
        // ponytail: stored absolute offsets still shift each following row. Use a segmented
        // index if copying its entries dominates real large-document edits.
        next.extend(rows[last..].iter().map(|&(a, b, line)| {
            (shift(a), shift(b), line + lines - old_lines)
        }));
        self.cache_text_rows(cols, text, known, updated)
    }

    /// A language's colours for a text, kept like its rows: one list a pane on screen. A theme is
    /// part of the colours. Least recently used first out past `set_text_panes`.
    pub fn text_colors(&mut self, language: &Language, text: &Rc<String>, range: std::ops::Range<usize>) -> Rc<Vec<(i64, i64, Rgba)>> {
        let theme = self.tokens();
        let range = language.colorize_range.as_ref().map(|_| range);
        if let Some(k) = self.text_colors_seen.iter().position(|(seen, known, r, _)| *seen == theme && *r == range && (Rc::ptr_eq(known, text) || known == text)) {
            self.text_colors_seen[..=k].rotate_right(1);
            return self.text_colors_seen[0].3.clone();
        }
        let colors = Rc::new(match (&language.colorize_range, &range) {
            (Some(f), Some(r)) => f(text, r.clone()),
            _ => (language.colorize)(text),
        });
        self.text_colors_seen.insert(0, (theme, text.clone(), range, colors.clone()));
        self.text_colors_seen.truncate(self.text_panes);
        colors
    }

    /// A box at the root, laid out and painted after every pane (like a tooltip), so a popup under
    /// a caret is never clipped by its pane.
    fn overlay_box(&mut self, flags: Flags, at: (f32, f32), w: f32, h: f32, label: &str) -> UiBox {
        let saved = self.enter_root();
        let overlay = self.box_(label, BoxOpts::default().flags(flags).w(Size::Px(w)).h(Size::Px(h)).at(at));
        self.push_overlay(overlay.index, LayerRole::Popup);
        self.leave(saved);
        overlay
    }

    fn accept_completion(&mut self, edit: &mut TextEdit, suggest: &UiBox, st: &mut AreaState, c: &Completion) {
        self.remember(edit, false);
        let (a, b) = c.replace;
        let a = (a.max(0) as usize).min(edit.text.len());
        let b = (b.max(0) as usize).min(edit.text.len());
        edit.text = format!("{}{}{}", &edit.text[..a], c.insert, &edit.text[b..]);
        edit.caret = a + c.insert.len();
        edit.anchor = edit.caret;
        self.set_state(suggest, 0);
        st.closed = true;
    }

    /// a dragged number: the literal at the press follows the pointer
    fn apply_scrub(&mut self, scrubbing: &Scrubbing, on_scrub: &Option<Rc<dyn Fn(ScrubPhase)>>, suggest: &UiBox, on_scrub_edit: &Option<Rc<dyn Fn((i64, i64), &str)>>, edit: &mut TextEdit) {
        if let Some((start, literal, dx, first)) = scrubbing {
            let start = *start;
            if edit.text.is_char_boundary(start) && !literal.is_empty() {
                let mut stop = start;
                let bytes = edit.text.as_bytes();
                while stop < bytes.len() && numeric_character(bytes[stop] as char) {
                    stop += 1;
                }
                let coarse = match self.input_frame() {
                    Some(frame) => frame.input.keys.contains(&Key::Shift),
                    None => false,
                };
                let next = scrubbed(literal, *dx, coarse);
                if let Some(f) = on_scrub_edit {
                    f((start as i64, stop as i64), &next);
                }
                self.finish_text_change(edit);
                if *first {
                    self.edit_serial += 1;
                }
                let caret = start + next.len();
                self.record_text_change(start, &edit.text[start..stop], &next, (edit.caret, edit.anchor), (caret, caret), None, true);
                edit.text.replace_range(start..stop, &next);
                (edit.caret, edit.anchor) = (caret, caret);
                self.set_state(suggest, 0);
                if let Some(f) = on_scrub {
                    f(ScrubPhase::Live);
                }
            }
        }
    }

    /// the keys of a focused text area: completion, pairs, indent, line edits, movement, typing
    #[allow(clippy::too_many_arguments)]
    fn handle_keys(
        &mut self,
        body: &UiBox,
        keys: &[(Event, Vec<Key>)],
        pressed: bool,
        cfg: Wrap,
        page: i64,
        language: &Option<Language>,
        suggest: &UiBox,
        open: i64,
        items: &[Completion],
        shown: usize,
        st: &mut AreaState,
        edit: &mut TextEdit,
    ) {
        handle_keys_body(self, body, keys, pressed, cfg, page, language, suggest, open, items, shown, st, edit)
    }

    fn change(&mut self, edit: &TextEdit, st: &mut AreaState) {
        st.changed = true;
        self.remember(edit, false);
    }

    fn vertical(&mut self, edit: &mut TextEdit, rows: &Rows, count: usize, line: usize, step: i64, shift: bool) {
        let target = line as i64 + step;
        let x = if self.edit_column >= 0.0 {
            self.edit_column
        } else {
            let s = start_of(rows, line);
            self.caret_x(None, row_text(&edit.text, rows, line), edit.caret - s)
        };
        self.edit_column = x;
        if target < 0 {
            move_caret(edit, 0, shift);
        } else if target as usize >= count {
            move_caret(edit, edit.text.len(), shift);
        } else {
            let t = target as usize;
            let rt = row_text(&edit.text, rows, t);
            let at = start_of(rows, t) + self.text_caret_at(None, rt, x);
            move_caret(edit, at, shift);
        }
    }

    /// A text area that also reports Command- or Ctrl-Enter pressed in it this frame (the host's
    /// "apply"). Tab inserts two spaces and Shift-Tab takes up to two leading spaces off the line
    /// (the editor keeps Tab instead of moving the focus). With `wrap` a long line continues on the
    /// next row, so nothing scrolls sideways; the gutter numbers logical lines and `errors` are
    /// logical lines. A `messages` entry (1-based line, the wrong byte span, the text) is a row of
    /// its own in the error colour under that line, with the span underlined. `language` colours
    /// the text, lights the bracket pair at the caret, indents after Enter, pairs brackets,
    /// completes the token at the caret and describes the token under the pointer. A numeric
    /// literal of the language dragged sideways follows the pointer (a float by a tenth of its last
    /// decimal place per point, an integer by one per six points, Shift ten times faster): `on_scrub
    /// Live` is called on each frame the returned text changed that way and `Done` when the drag
    /// ends. `reveal` scrolls the offset into view once per (offset, text length, `reveal_nonce`);
    /// `select` (anchor, caret) takes the keyboard for the area and places the selection; `splice`
    /// is a list of (start, stop, replacement) byte ranges of the given text applied together as
    /// one undo step before `select`. Returns the new text on the frames it changed (borrowed until
    /// the next call on the Ui) and the submit.
    #[allow(clippy::too_many_arguments)]
    /// `place` lays the area out under the current parent (any size, padding or `at`); the wrap width is `place.w` when it is
    /// `Px`, else the area's width from the last layout.
    pub fn text_area_submit(&mut self, place: Node, o: &TextAreaOpts, label: &str, text: &str) -> (Option<&str>, bool) {
        let (changed, submitted) = text_area_submit_body(self, place, o, label, text);
        (changed.then_some(self.returned.as_str()), submitted)
    }
}

struct AreaPaint {
    painted: PaintedRows,
    colors: Option<Rc<Vec<(i64, i64, Rgba)>>>,
    composition: String,
    messages: Rc<Vec<AreaMessage>>,
    chips: Rc<Vec<(i64, i64, Rgba)>>,
    hovered_number: Option<(usize, usize)>,
    scrubbing: bool,
    matched: Option<(usize, usize)>,
    spans: Rc<Vec<(i64, i64)>>,
    errors: Rc<Vec<i64>>,
    notes: Rc<Notes>,
    char_w: f32,
    final_text: Rc<String>,
    rows: Rows,
    count: usize,
    focused: bool,
    edit: TextEdit,
    row: f32,
    pad: f32,
    offset: f32,
    horizontal: f32,
    gutter: f32,
    theme: Tokens,
    /// the area's ground, gutter rule (`border`), text, selection and caret
    look: Look,
}

/// `n` in decimal, written into `buf` (a line number painted per frame without allocating).
fn decimal(buf: &mut [u8; 20], mut n: usize) -> &str {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 { break; }
    }
    core::str::from_utf8(&buf[i..]).unwrap_or_default()
}

impl AreaPaint {
    fn paint(&self, paint: &mut Paint, Rect { x: bx, y: by, w: bw, h: bh }: Rect) {
        let theme = self.theme;
        let final_text = self.final_text.as_str();
        let rows = &self.rows;
        let row = self.row;
        let char_w = self.char_w;
        let (gutter, offset, pad) = (self.gutter, self.offset, self.pad);
        let edit = &self.edit;
        let look = self.look;
        paint.fill(bx, by, bw, bh, look.fill);
        let previous = paint.clip_rect;
        let text_x = bx + gutter - self.horizontal;
        paint.fill(bx + gutter, by, 1.0, bh, look.border);
        let small = paint.label_size();
        let first = 0.max(((offset - pad) / row).floor() as i64 - self.notes.len() as i64);
        let last = (self.count as i64 - 1).min(((offset + bh) / row).floor() as i64);
        let caret_line = row_at(rows, edit.caret);
        let selected = self.focused && edit.caret != edit.anchor;
        let (s0, s1) = text_selection(edit);
        let width = |paint: &mut Paint, t: &str| paint.text_width(None, t);
        // Kit face is monospace: caret x is character count × char_w (no per-keystroke reshape).
        let at = |_paint: &mut Paint, ls: usize, le: usize, i: usize| {
            Ui::caret_x_mono(char_w, &final_text[ls..le], i.min(le) - ls)
        };
        let clip = |paint: &mut Paint, x: f32, w: f32| paint.clip_rect = previous.intersect(Rect::new(x, by, w, bh));
        let band = |paint: &mut Paint, line: usize, start: usize, stop: usize, color: Rgba, y: f32| {
            let ls = start_of(rows, line);
            let le = stop_of(rows, line);
            // a selection runs on past the end of a row that ends a line
            let newline = le < final_text.len() && final_text.as_bytes()[le] == b'\n';
            let start = start.max(ls);
            let stop = stop.min(if newline { le + 1 } else { le });
            if start < stop || (start <= le && stop > le) {
                let x0 = at(paint, ls, le, start);
                let x1 = if stop > le { at(paint, ls, le, le) + char_w } else { at(paint, ls, le, stop) };
                paint.fill(text_x + x0, y, 1.0f32.max(x1 - x0), row, color);
            }
        };
        // the colours are sorted and the rows come in order: one walk of them, whatever the rows
        let mut colors_ahead = 0usize;
        let colors: &[(i64, i64, Rgba)] = self.colors.as_deref().map_or(&[], |colors| colors.as_slice());
        let mut saved = self.painted.borrow_mut();
        let visible = (last + 1 - first).clamp(0, 128) as usize;
        if saved.len() < visible { saved.resize_with(visible, Default::default); }
        let mut line = first;
        while line <= last {
            let mut draw_run = |paint: &mut Paint, part: usize, at, char_w, text: &str, ink, runs: &[_]| {
                if let Some(row) = saved.get_mut((line - first) as usize) {
                    paint.retained_mono_run(&mut row[part], at, char_w, text, ink, runs);
                } else {
                    paint.text_mono_runs(at, char_w, text, ink, runs);
                }
            };
            let lu = line as usize;
            let y = by - offset + pad + slot_of(&self.notes, lu) as f32 * row;
            let text_y = y + 0.max((paint.font_size + (paint.font_size + 1) / 2 - paint.font_size) / 2) as f32;
            let logical = rows[lu].2;
            let starts_line = lu == 0 || rows[lu - 1].2 != logical;
            clip(paint, bx, bw);
            let wrong = self.errors.contains(&(logical as i64 + 1));
            let current = self.focused && lu == caret_line;
            if wrong {
                paint.fill(bx, y, bw, row, theme.invalid.with_alpha(18));
            } else if current {
                paint.fill(bx, y, bw, row, theme.faint_border());
            }
            if starts_line {
                let mut digits = [0u8; 20];
                let number = decimal(&mut digits, logical + 1);
                let number_x = bx + gutter - 10.0 - paint.text_width(Some(small), number);
                if wrong {
                    paint.fill(number_x - 10.0, y + row / 2.0 - 3.0, 6.0, 6.0, theme.invalid);
                }
                // Digits are kit mono: cached per-codepoint (no reshape of the gutter each frame).
                let digit_w = paint.text_width(Some(small), "0");
                let ink = if wrong {
                    theme.invalid
                } else if current {
                    theme.foreground
                } else {
                    theme.ink_3()
                };
                let saved_size = paint.font_size;
                paint.font_size = small;
                draw_run(paint, 0, (number_x, text_y + 1.0), digit_w, number, ink, &[]);
                paint.font_size = saved_size;
            }
            clip(paint, bx + gutter, bw - gutter);
            for (a, b) in self.spans.iter() {
                band(paint, lu, clamp_pos(*a), clamp_pos(*b), look.selection, y);
            }
            if selected {
                band(paint, lu, s0, s1, look.selection, y);
            }
            // the bracket pair at the caret: an accent outline
            if let Some((o, k)) = self.matched {
                for b in [o, k] {
                    let ls = start_of(rows, lu);
                    let le = stop_of(rows, lu);
                    if b >= ls && b < le {
                        // the glyph's box (6.5 x 14) with a 1-point outline outside it: 8.5 x 16
                        let x = text_x + at(paint, ls, le, b) - 1.0;
                        paint.frame(x, y + 2.0, char_w + 2.0, 16.0, theme.accent);
                    }
                }
            }
            // a number under the pointer (or being dragged) wears an accent underline
            if let Some((a, b)) = self.hovered_number {
                let ls = start_of(rows, lu);
                let le = stop_of(rows, lu);
                if a >= ls && a < le {
                    let x0 = at(paint, ls, le, a);
                    let x1 = at(paint, ls, le, b);
                    paint.fill(
                        text_x + x0,
                        y + row - 4.0,
                        1.0f32.max(x1 - x0),
                        2.0,
                        if self.scrubbing { theme.accent } else { theme.accent.with_alpha(160) },
                    );
                }
            }
            let ls = start_of(rows, lu);
            let le = stop_of(rows, lu);
            // a colour literal wears its colour as a bar under it
            for (a, b, c) in self.chips.iter() {
                let (a, b) = (clamp_pos(*a), clamp_pos(*b));
                if a >= ls && a < le && b <= final_text.len() {
                    let x0 = at(paint, ls, le, a);
                    let w1 = at(paint, ls, le, b) - x0;
                    paint.fill(text_x + x0, y + row - 5.0, w1, 4.0, *c);
                }
            }
            // the wrong span of a diagnostic is underlined in the error colour
            for (_, span, _) in self.messages.iter() {
                if let Some((a, b)) = span {
                    let (a, b) = (clamp_pos(*a), clamp_pos(*b));
                    if a < le && b > ls && b > a && b <= final_text.len() {
                        let a = a.max(ls);
                        let b = b.min(le);
                        let x0 = at(paint, ls, le, a);
                        let w1 = 1.0f32.max(at(paint, ls, le, b) - x0);
                        paint.fill(text_x + x0, y + row - 3.0, w1, 1.0, theme.invalid);
                    }
                }
            }
            let line_str = &final_text[ls..le];
            if self.focused && lu == caret_line && !self.composition.is_empty() {
                let before = &final_text[ls..edit.caret];
                let caret_x = text_x + at(paint, ls, le, edit.caret);
                paint.text_mono_runs((text_x, text_y), char_w, before, theme.foreground, &[]);
                paint.text_c((caret_x, text_y), theme.foreground, &self.composition);
                let cw = width(paint, &self.composition);
                paint.text_mono_runs((caret_x + cw, text_y), char_w, &line_str[before.len()..], theme.foreground, &[]);
            } else if colors.is_empty() {
                // Kit face is monospace: cached per-codepoint glyphs (no cosmic reshape per key).
                draw_run(paint, 1, (text_x, text_y), char_w, line_str, theme.foreground, &[]);
            } else {
                while colors_ahead < colors.len() && (colors[colors_ahead].1 as usize) <= ls {
                    colors_ahead += 1;
                }
                thread_local!(static LINE_RUNS: std::cell::RefCell<Vec<(usize, usize, Rgba)>> =
                    const { std::cell::RefCell::new(Vec::new()) });
                LINE_RUNS.with(|cell| {
                    let mut runs = cell.borrow_mut();
                    runs.clear();
                    let mut k = colors_ahead;
                    while k < colors.len() && (colors[k].0 as usize) < le {
                        let (a, b, c) = colors[k];
                        let a = (a as usize).max(ls);
                        let b = (b as usize).min(le);
                        if a < b {
                            runs.push((a - ls, b - ls, c));
                        }
                        k += 1;
                    }
                    draw_run(paint, 1, (text_x, text_y), char_w, line_str, theme.foreground, &runs);
                });
            }
            line += 1;
        }
        // the message rows: the diagnostic at the label size, under the indent of its line
        clip(paint, bx + gutter, bw - gutter);
        for (k, (after, _, message)) in self.notes.iter().enumerate() {
            let y = by - offset + pad + (*after + 1 + k) as f32 * row;
            if y + row > by && y < by + bh {
                let ls = start_of(rows, *after);
                let mut indent = 0;
                while ls + indent < final_text.len() && final_text.as_bytes()[ls + indent] == b' ' {
                    indent += 1;
                }
                let iw = width(paint, &" ".repeat(indent));
                let ty = paint.text_top(Some(small), y, row);
                paint.text_s((text_x + iw, ty), small, theme.invalid, message);
            }
        }
        clip(paint, bx + gutter, bw - gutter);
        if self.focused {
            let y = by - offset + pad + slot_of(&self.notes, caret_line) as f32 * row;
            let (ls, le) = (start_of(rows, caret_line), stop_of(rows, caret_line));
            let caret_x = text_x + at(paint, ls, le, edit.caret);
            paint.input_region(caret_x - bx, bx, y, bw, row);
            paint.fill(caret_x.round(), y + 2.0, 1.0, row - 4.0, look.caret);
        }
        paint.clip_rect = previous;
    }
}

// ------------------------------------------------------------------ context menu

/// The measures of one menu's rows, as `menu_rows_body` builds them.
struct MenuLook {
    /// the row whose submenu is open
    opened: Option<i64>,
    /// the menu itself, not a submenu: its rows with submenus have a chevron
    top: bool,
    swatch_pad: f32,
    gap: f32,
    row_h: f32,
    /// a press focuses its row (`Menu::focus_on_click`)
    focus_on_click: bool,
    contextual: bool,
    highlighted: Option<usize>,
    focus_highlight: bool,
}

fn menu_row_key(seed: i64, item: &MenuItem, top: bool, index: i64) -> i64 {
    match item.id.filter(|_| top) {
        Some(id) => key_of(seed, NodeKey::Id(id).label(&mut [0u8; 17])),
        None => int_key(seed, index),
    }
}

/// The mark slot of a row that keeps one: the accent square sits in it before the label.
const MENU_LEAD: f32 = 14.0;

// Rust menu rows reach the engine directly in the static build; keep its display cap equal to the ABI wrapper's.
fn menu_text(text: &str) -> &str { &text[..text.floor_char_boundary(64 << 10)] }

impl Ui {
    /// the rows of one menu: the row picked, and the row the pointer is on
    fn menu_rows(&mut self, items: &[MenuItem], m: &MenuLook) -> (Option<i64>, Option<i64>) {
        menu_rows_body(self, items, m)
    }

    fn menu_measure(&mut self, base: f32, items: &[MenuItem], top: bool, swatch_pad: f32, key_size: i64) -> f32 {
        // the 1-point edge, 12 points of padding, then the label, 24 points and the key or chevron; every row counts the mark slot
        // when any row keeps one
        let lead = if items.iter().any(|i| i.checked.is_some()) { MENU_LEAD } else { 0.0 };
        let mut w = base;
        for item in items {
            let extra = if !item.shortcut.is_empty() {
                24.0 + self.text_width(Some(key_size), menu_text(item.shortcut))
            } else if top && !item.submenu.is_empty() {
                32.5
            } else {
                0.0
            };
            w = w.max(self.text_width(None, menu_text(item.text)) + 26.0 + lead + swatch_pad + extra);
        }
        w
    }

    /// A floating menu of `items` at `at`, as wide as its longest row and at least `menu.w` (150) wide, capped to the safe content bounds.
    /// Empty text is a separator line (never chosen). `key` names it (identity, and its accessible name). The host keeps it open
    /// while `dismissed` is false; a row commits on press and release inside it (or Enter on the focused row) and `chosen` is its
    /// index, the menu then closed; Escape, focus loss, or a press outside set `dismissed`. Build it before content it shields; it
    /// floats at the root regardless of its parent. A row with a submenu has a chevron and, while the pointer is on it, opens a
    /// second menu overlapping the first by a point, level with the row; the rows of the submenus are numbered after those of the
    /// menu, in the order of the rows that open them. A press outside the menu in the frame that first builds it dismisses it. A row is
    /// keyed by its `id` (a submenu's rows by place), else by its place, never by its text; past `max_rows` or `max_h` the sheet itself scrolls.
    pub fn menu(&mut self, key: NodeKey, at: pxui_types::geom::Point, items: &[MenuItem], menu: &Menu) -> Chosen {
        menu_body(self, key, (at.x, at.y), items, menu)
    }
}

// Method bodies outside `impl` blocks: each module is its own codegen unit, so the big bodies
// compile in parallel with the rest of the crate (rustc places methods with their type).
/// Whether the text changed (the new one is in `returned`) and whether it was submitted.
fn text_area_submit_body(this: &mut Ui, place: Node, o: &TextAreaOpts, label: &str, text: &str) -> (bool, bool) {
    // a line of code is one and a half times its text, as code editors set it (17 points at
    // 11, 20 at 13): the 24-point row is a control's, twice the text
    let row = this.text_line_height() as f32;
    let flags = place.flags | Flags::CLICKABLE | Flags::FOCUSABLE | Flags::BLOCKING | Flags::SCROLL | Flags::CLIP | Flags::KEEP_TAB;
    let body = this.node_ref(label, &Node { flags, scroll_step: row, ..place });
    // a flow width is known from the last layout (the area's geometry is retained across frames)
    let w = match place.w { Size::Px(w) => w, _ => this.rect(&body).w };
    this.input_box = Some(body);
    // a `select` request takes the keyboard for the area
    if o.select.is_some() {
        this.focus_box(&body);
    }
    this.set_role(&body, Role::TextArea, crate::a11y::state::EDITABLE | crate::a11y::state::MULTILINE);
    let char_w = this.text_width(None, "0");
    // the sheet's code area: a 36-point gutter (wider only past 999 lines), the text at its
    // edge, 6 points of padding above the first row
    let pad = 6.0;
    let cfg = Wrap { wrap: o.wrap, w, char_w };
    let rows = this.area_rows(cfg, text);
    let count = rows.len();
    let language = &o.language;
    // a diagnostic's message is a row of its own under the last row of its line (`Ui::area_notes`)
    let area_key = body.box_key;
    let logical_count = |rows: &Rows| rows[rows.len() - 1].2 + 1;
    // the content box scrolls; two empty boxes keep the completion popup's and the number
    // scrub's state between frames
    let saved = this.enter(&body);
    let note_count = this.area_notes(area_key, &o.messages, &rows).len();
    let content = this.box_fmt(
        format_args!("{}-content", label),
        BoxOpts::default().w(Size::Px(w)).h(Size::Px((count + note_count) as f32 * row + pad)),
    );
    let suggest = this.box_fmt(format_args!("{}-suggest", label), BoxOpts::default().w(Size::Px(0.0)).h(Size::Px(0.0)).at((0.0, 0.0)));
    let scrub = this.box_fmt(format_args!("{}-scrub", label), BoxOpts::default().w(Size::Px(0.0)).h(Size::Px(0.0)).at((0.0, 0.0)));
    this.leave(saved);
    let signal = this.signal(&body);
    // the I-beam over text; a number under the pointer asks for the scrub cursor further down,
    // and the last request wins
    if signal.hovered {
        this.request_cursor(Cursor::Text);
    }
    let focused = this.focused(&body);
    let gutter = gutter_of(char_w, logical_count(&rows));
    let Rect { x: bx, y: by, w: bw, h: bh } = this.rect(&body);
    let horizontal0 = f32::from_bits(this.state(&body, 0) as u32);
    let scroll_pos = this.scroll_position(&body);
    // the byte at a point; `strict` answers only over the row's glyphs
    let point_in = |ui: &mut Ui, strict: bool, text: &str, rows: &Rows, (px, py): (f32, f32)| -> Option<usize> {
        let count = rows.len();
        let notes = ui.area_notes(area_key, &o.messages, rows);
        let line = row_at_slot(&notes, count, ((py - by + scroll_pos - pad) / row).floor() as i64);
        let x = px - bx - gutter + horizontal0;
        let line_text = row_text(text, rows, line);
        if strict && (x < 0.0 || py < by || py > by + bh) { return None; }
        let width = char_w * line_text.len() as f32;
        // With the bundled face each printable ASCII byte occupies one painted cell,
        // including contextual operator glyphs. Keep half-cell boundaries exact in f32.
        let (width, caret) = if ui.text_mut().kit_ascii_cells() && char_w > 0.0 && width < (1 << 22) as f32
            && line_text.bytes().all(|b| (b' '..=b'~').contains(&b)) {
            let cell = ((x / char_w) as usize).min(line_text.len());
            let right_half = x >= cell as f32 * char_w + char_w * 0.5;
            (width, (cell + usize::from(right_half)).min(line_text.len()))
        } else {
            let style = kit_style(ui.font_px(), 0.0);
            let t = ui.text_mut();
            let (key, metrics) = lay_out(t, &style, 0.0, line_text);
            (metrics.w, t.hit(key, x.max(0.0), metrics.h / 2.0).min(line_text.len()))
        };
        if strict && x > width { None } else { Some(start_of(rows, line) + caret) }
    };
    // a number is dragged by its underline: the lowest 9 points of its row, so a drag that
    // selects text from a number does not rewrite it
    let on_handle = |(_, py): (f32, f32)| {
        let y = py - by + scroll_pos - pad;
        y - row * (y / row).floor() >= row - 9.0
    };
    let editing = this.editing(&body);
    let mut edit = if editing {
        let buffer = std::mem::take(&mut this.edit_work);
        this.load_text_edit_into(body.box_key, text, buffer)
    } else {
        // nothing reads an unfocused area's edit text: the painted text is `final_text`
        TextEdit { text: String::new(), caret: text.len(), anchor: text.len() }
    };
    let revision = this.edit_revision;
    let (mut moved, mut changed) = (false, false);
    let mut st = AreaState::default();
    if let Some(f) = &o.on_context {
        if let Some(point) = this.context_at(&body) {
            f(point);
        }
    }
    let scrub_state = this.state(&scrub, 0);
    let mut scrubbing: Scrubbing = None;
    // arm_scrub: a press on a number arms a scrub (its state is the start + 1, negated once
    // dragging); three points sideways make it one, three points down a selection as before
    if let Some(l) = &language {
        if signal.pressed && signal.button == Some(MouseButton::LeftButton) {
            let number = if on_handle(signal.press_point) {
                let byte = point_in(this, false, text, &rows, signal.press_point).unwrap();
                (l.number_at)(text, byte as i64)
            } else {
                None
            };
            match number {
                Some((a, b)) => {
                    this.set_state(&scrub, a + 1);
                    this.set_text_state(&scrub, Some(text[clamp_pos(a)..clamp_pos(b)].to_owned()));
                }
                None => this.set_state(&scrub, 0),
            }
        } else if scrub_state != 0 && signal.held {
            let dx = signal.pointer.0 - signal.press_point.0;
            let dy = signal.pointer.1 - signal.press_point.1;
            if scrub_state < 0 || (dx.abs() >= 3.0 && dx.abs() >= dy.abs()) {
                let start = scrub_state.abs() - 1;
                this.set_state(&scrub, -(start + 1));
                scrubbing = Some((start as usize, this.text_state(&scrub).unwrap_or_default(), dx, scrub_state > 0));
            } else if dy.abs() >= 3.0 {
                this.set_state(&scrub, 0);
            }
        } else if scrub_state != 0 && !signal.held {
            this.set_state(&scrub, 0);
            if scrub_state < 0 {
                if let Some(f) = &o.on_scrub {
                    f(ScrubPhase::Done);
                }
            }
        }
    } else if scrub_state != 0 && !signal.held {
        this.set_state(&scrub, 0);
        if scrub_state < 0 {
            if let Some(f) = &o.on_scrub {
                f(ScrubPhase::Done);
            }
        }
    }
    // the completion popup: its state is (token start + 1) * 512 + 256 once an arrow has moved
    // the selection + the selected row; the rows are built before the keys so a click on one
    // is seen this frame
    let open = if focused {
        this.state(&suggest, 0)
    } else {
        this.set_state(&suggest, 0);
        0
    };
    let items: Vec<Completion> = match &language {
        Some(l) if open != 0 => (l.complete)(&edit.text, edit.caret as i64),
        _ => Vec::new(),
    };
    let shown = 8.min(items.len());
    st.selected = ((open & 255) as usize).min(items.len().saturating_sub(1));
    // Enter takes the row only after Up or Down chose it; Tab takes it always
    st.chosen = open & 256 != 0;
    let first = (st.selected + 1).saturating_sub(shown);
    let popup: Option<(UiBox, Vec<UiBox>, f32, f32)> = if shown == 0 {
        None
    } else {
        let doc_empty = items[st.selected].doc.is_empty();
        let mut width: f32 = 220.0;
        for c in &items {
            width = width.max(this.text_width(None, &c.label) + this.text_width(None, &c.detail) + 44.0);
        }
        let (view_w, _) = this.view_size();
        let width = width.min(120.0f32.max(view_w - 16.0));
        let height = (shown as i64 * this.row_px()) as f32 + if doc_empty { 4.0 } else { 22.0 };
        let container = this.overlay_box(Flags::BLOCKING, (0.0, 0.0), width, height, &format!("{}-completions", label));
        let saved = this.enter(&container);
        let mut boxes = Vec::new();
        for i in 0..shown {
            boxes.push(this.kit_row(Some(Flags::CLICKABLE | Flags::BLOCKING | Flags::KEEP_FOCUS), None, &format!("row-{}", i)));
        }
        this.leave(saved);
        for (i, r) in boxes.iter().enumerate() {
            if this.signal_owned(r).clicked {
                let c = items[first + i].clone();
                this.accept_completion(&mut edit, &suggest, &mut st, &c);
            }
        }
        Some((container, boxes, width, height))
    };
    if editing {
        let caret0 = edit.caret;
        let keys = this.take_key_events(&body);
        let mut after = &keys[..];
        let page = 1.max((bh / row) as i64 - 1);
        let mut typed = None;
        // a triple click takes the logical line with its break
        let line_of = |e: &TextEdit, at: usize| {
            let s = line_start(&e.text, at);
            let en = line_end(&e.text, at);
            (s, if en < e.text.len() { en + 1 } else { en })
        };
        // The keys that came before a press edit the text it lands in.
        let (presses, count) = this.edit_presses(&body);
        let mut done = 0;
        for (i, press) in presses[..count].iter().enumerate() {
            let (before, rest) = after.split_at((press.keys - done).min(after.len()));
            if !before.is_empty() {
                this.handle_keys(&body, before, true, cfg, page, &language, &suggest, open, &items, shown, &mut st, &mut edit);
                typed = Some(this.area_rows(cfg, &edit.text));
            }
            (done, after) = (press.keys, rest);
            if i + 1 < count {
                let at = point_in(this, false, &edit.text, typed.as_ref().unwrap_or(&rows), press.point).unwrap();
                this.press_select(&mut edit, press.shift, press.clicks, &line_of, at);
            }
        }
        let rows = typed.as_ref().unwrap_or(&rows);
        if signal.pressed && signal.button == Some(MouseButton::LeftButton) {
            this.edit_column = -1.0;
            let shift = this.press_shift(&body);
            let at = point_in(this, false, &edit.text, rows, signal.press_point).unwrap();
            this.press_select(&mut edit, shift, signal.clicks, &line_of, at);
            // a double click on true / false flips it, as dragging flips a number
            if signal.clicks == 2 && language.is_some() {
                let (a, b) = text_selection(&edit);
                let flipped = match &edit.text[a..b] {
                    "true" => Some("false"),
                    "false" => Some("true"),
                    _ => None,
                };
                if let Some(word) = flipped {
                    this.remember(&edit, false);
                    replace_text(&mut edit, word);
                    edit.anchor = a;
                    edit.caret = a + word.len();
                }
            }
        } else if scrubbing.is_none() && scrub_state == 0 && (signal.dragging || (signal.held && signal.pointer != signal.press_point)) {
            let at = point_in(this, false, &edit.text, rows, signal.pointer).unwrap();
            this.drag_select(&mut edit, &line_of, at);
        }
        // the host's replacements (one undo step, last first so the offsets hold), then its selection
        if !o.splice.is_empty() {
            this.remember(&edit, false);
            let mut splice = o.splice.clone();
            splice.sort_by(|a, b| b.0.cmp(&a.0));
            for (a, b, by_) in &splice {
                if 0 <= *a && a <= b && edit.text.get(*a as usize..*b as usize).is_some() {
                    edit.text.replace_range(*a as usize..*b as usize, by_);
                }
            }
            st.changed = true;
        }
        if let Some((a, b)) = o.select {
            let n = edit.text.len() as i64;
            edit.anchor = edit.text.floor_char_boundary(a.clamp(0, n) as usize);
            edit.caret = edit.text.floor_char_boundary(b.clamp(0, n) as usize);
        }
        edit.caret = edit.text.floor_char_boundary(edit.caret);
        edit.anchor = edit.text.floor_char_boundary(edit.anchor);
        this.end_group_on_move(&edit);
        this.finish_text_change(&edit);
        this.handle_keys(&body, after, false, cfg, page, &language, &suggest, open, &items, shown, &mut st, &mut edit);
        this.keep_key_events(&body, keys);
        // a dragged number: the literal at the press follows the pointer (the caret sits after it)
        this.apply_scrub(&scrubbing, &o.on_scrub, &suggest, &o.on_scrub_edit, &mut edit);
        // typing opens the popup on the token at the caret (the selection starts over); a popup
        // left open follows the caret and closes when the caret leaves its token
        if let Some(l) = &language {
            if st.typed || (open != 0 && !st.closed) {
                let found = (l.complete)(&edit.text, edit.caret as i64);
                match found.first() {
                    Some(c) if st.typed => this.set_state(&suggest, (c.replace.0 as i64 + 1) * 512),
                    Some(c) if c.replace.0 as i64 == (((open as u64 >> 9) as i64)) - 1 => {
                        this.set_state(&suggest, (((open as u64 >> 9) as i64)) * 512 + if st.chosen { 256 } else { 0 } + st.selected as i64)
                    }
                    _ => this.set_state(&suggest, 0),
                }
            }
        }
        // the language's rewrite (parinfer) after this frame's edits; the anchor maps like the caret
        if let Some(l) = &language {
            if let Some(rewrite) = &l.rewrite {
                if st.changed {
                    let (text2, caret2) = rewrite(&edit.text, edit.caret as i64);
                    if let Some(text2) = text2 {
                        let anchor2 = if edit.anchor == edit.caret {
                            caret2
                        } else {
                            rewrite(&edit.text, edit.anchor as i64).1
                        };
                        let at = |byte| text2.floor_char_boundary(clamp_pos(byte));
                        let (caret2, anchor2) = (at(caret2), at(anchor2));
                        let diff = TextDiff::between(&edit.text, &text2);
                        let run = this.edit_group.map(|(run, _, _)| run);
                        this.record_text_change(diff.start, &edit.text[diff.start..diff.end], &text2[diff.start..diff.start + diff.inserted],
                            (edit.caret, edit.anchor), (caret2, anchor2), run, true);
                        edit.text = text2;
                        edit.caret = caret2;
                        edit.anchor = anchor2;
                    }
                }
            }
        }
        this.save_text_edit(&edit);
        changed = edit.text != text;
        moved = edit.caret != caret0 || changed || signal.pressed;
    }
    // scrolling: the wheel, then whatever keeps the caret (or `reveal`) in view
    if focused {
        if let Some(f) = &o.on_caret {
            f(edit.caret as i64);
        }
        if let Some(f) = &o.on_select {
            let (a, b) = text_selection(&edit);
            f((a as i64, b as i64));
        }
    }
    if focused && moved && (signal.pressed || signal.dragging || !this.key_events_ref(&body).is_empty()) {
        if let Some(f) = &o.on_caret_move {
            f(edit.caret as i64);
        }
    }
    if let Some(f) = &o.on_click {
        if signal.clicked && signal.button == Some(MouseButton::LeftButton) && scrub_state >= 0 {
            if let Some(byte) = point_in(this, true, text, &rows, signal.release_point) {
                let c = this.command_modifiers(&this.press_keys(&body));
                f(byte as i64, c);
            }
        }
    }
    // a payload in flight over the area: the byte under the pointer, hovering or released
    if let Some(f) = &o.on_drop {
        if let Some(drop) = this.drop_target(&body) {
            if let Some(byte) = point_in(this, false, text, &rows, signal.pointer) {
                f(byte as i64, drop);
            }
        }
    }
    let displayed = if changed { edit.text.as_str() } else { text };
    let rows = if !changed {
        rows
    } else if st.pasted {
        this.area_rows(cfg, displayed)
    } else {
        let diff = this.edit_diff.filter(|_| this.edit_revision == revision.wrapping_add(1))
            .unwrap_or_else(|| TextDiff::between(text, displayed));
        this.update_area_rows(cfg, text, rows, displayed, diff)
    };
    let final_text = this.text_rows_seen.iter().find(|(_, _, cached)| Rc::ptr_eq(cached, &rows))
        .map_or_else(|| Rc::new(displayed.to_owned()), |(_, text, _)| Rc::clone(text));
    let count = rows.len();
    this.a11y_value(&body, &final_text, (0, 0));
    let notes = this.area_notes(area_key, &o.messages, &rows);
    this.node_mut(&content).h = Size::Px((count + notes.len()) as f32 * row + pad);
    // `reveal` scrolls once per (offset, length, nonce): the content box remembers it, and
    // forgets it while there is nothing to reveal
    let revealed = match o.reveal {
        Some(index)
            if bw > 0.0
                && this.state(&content, 0)
                    != index.wrapping_mul(1_000_003) + final_text.len() as i64 + 1 + o.reveal_nonce.wrapping_mul(1_000_000_007) =>
        {
            this.set_state(&content, index.wrapping_mul(1_000_003) + final_text.len() as i64 + 1 + o.reveal_nonce.wrapping_mul(1_000_000_007));
            Some(index)
        }
        None => {
            this.set_state(&content, 0);
            None
        }
        _ => None,
    };
    let target = if moved { Some(edit.caret) } else { revealed.map(|index| final_text.len().min(clamp_pos(index))) };
    let longest = rows.iter().map(|(s, e, _)| e - s).max().unwrap_or(0);
    let visible = 1.0f32.max(bw - gutter - 16.0);
    let max_x = if o.wrap { 0.0 } else { 0.0f32.max(longest as f32 * char_w - visible) };
    let mut horizontal = 0.0f32.max(max_x.min(horizontal0 + signal.scroll.0 * row));
    let mut vertical = 0.0f32.max((0.0f32.max((count + notes.len()) as f32 * row + pad - bh)).min(this.scroll_offset(&body)));
    if let Some(index) = target {
        let line = row_at(&rows, index);
        let top = pad + slot_of(&notes, line) as f32 * row;
        if top < vertical {
            vertical = top;
        } else if top + row > vertical + bh {
            vertical = top + row - bh;
        }
        let (ls, le) = (start_of(&rows, line), stop_of(&rows, line));
        let x = Ui::caret_x_mono(char_w, &final_text[ls..le], index.min(le) - ls);
        if x < horizontal {
            horizontal = x;
        } else if x - horizontal > visible {
            horizontal = x - visible;
        }
    }
    this.set_state(&body, i64::from(horizontal.to_bits()));
    if vertical != this.scroll_offset(&body) {
        this.set_scroll_offset(&body, vertical);
    }
    // painted where the shared elastic scroll puts the content, overshoot included
    let offset = this.scroll_position(&body);
    let theme = this.tokens();
    let area_look = this.theme().text_area.idle;
    let composition = this.composition().to_owned();
    // the language's colours and the bracket pair at the caret, once per frame
    let colors: Option<Rc<Vec<(i64, i64, Rgba)>>> = match &language {
        Some(l) => {
            let height = match place.h { Size::Px(h) => h, _ => this.view_size().1.max(bh) };
            let first = row_at_slot(&notes, count, ((offset - pad) / row).floor() as i64);
            let last = row_at_slot(&notes, count, ((offset + height) / row).floor() as i64);
            Some(this.text_colors(l, &final_text, rows[first].0..rows[last].1))
        }
        None => None,
    };
    let matched: Option<(usize, usize)> = match &language {
        Some(l) if focused => {
            let c = edit.caret as i64;
            let pairs = &mut this.area_entry(area_key).pairs;
            l.pairs_in(&final_text, edit.caret.saturating_sub(1)..(edit.caret + 1).min(final_text.len()), pairs);
            pairs.iter().copied().find(|(o, k)| *o == c - 1 || *k == c - 1 || *o == c || *k == c).map(|(a, b)| (clamp_pos(a), clamp_pos(b)))
        }
        _ => None,
    };
    // the pointer over a number invites a drag; over any other token it describes it after a rest
    let under_pointer = match &language {
        Some(_) if signal.hovered && this.active().is_none() => point_in(this, true, &final_text, &rows, signal.pointer),
        _ => None,
    };
    let hovered_number: Option<(usize, usize)> = match (&language, under_pointer, &scrubbing) {
        (_, _, Some((start, _, _, _))) => {
            let mut stop = *start;
            let b = final_text.as_bytes();
            while stop < b.len() && numeric_character(b[stop] as char) {
                stop += 1;
            }
            Some((*start, stop))
        }
        (Some(l), Some(byte), None) if on_handle(signal.pointer) => (l.number_at)(&final_text, byte as i64).map(|(a, b)| (clamp_pos(a), clamp_pos(b))),
        _ => None,
    };
    if hovered_number.is_some() {
        this.request_cursor(Cursor::HorizontalResize);
    }
    if let (Some(l), Some(byte)) = (&language, under_pointer) {
        if hovered_number.is_none() && open == 0 {
            let mut doc = std::mem::take(&mut this.tooltip_description);
            doc.clear();
            if let Some((start, _)) = (l.describe)(&final_text, byte as i64, &mut doc) {
                if !doc.is_empty() {
                    use std::fmt::Write;
                    let mut wait = std::mem::take(&mut this.tooltip_wait_key);
                    wait.clear();
                    write!(&mut wait, "{label}#{start}").expect("formatting into a String");
                    this.tooltip_sheet(Some(&wait), 0, &doc);
                    if wait.capacity() > this.tooltip_wait_key.capacity() { this.tooltip_wait_key = wait; }
                }
            }
            if doc.capacity() > this.tooltip_description.capacity() { this.tooltip_description = doc; }
        }
    }
    // the completion popup sits under the caret's row (above it near the bottom of the view)
    let text_x0 = bx + gutter - horizontal;
    if let Some((container, boxes, width, height)) = &popup {
        let caret_line = row_at(&rows, edit.caret);
        let index = clamp_pos(items[st.selected].replace.0 as i64);
        let line = row_at(&rows, index);
        let (ls, le) = (start_of(&rows, line), stop_of(&rows, line));
        let anchor = text_x0 + Ui::caret_x_mono(char_w, &final_text[ls..le], index.min(le) - ls);
        let (view_w, view_h) = this.view_size();
        let line_top = by - offset + pad + slot_of(&notes, caret_line) as f32 * row;
        let placement = Placement { side: Side::Below, align: Along::Start, gap: 0.0, margin: 8.0, flip: true };
        let r = place_anchored(Rect::new(anchor - 8.0, line_top, 0.0, row), (*width, *height), placement, Rect::new(0.0, 0.0, view_w, view_h));
        this.set_at(container, (r.x, r.y));
        let selected = st.selected;
        let t = this.theme();
        let (sheet, list, hint) = (t.popup.idle, t.list, t.hint.idle);
        this.set_look(container, sheet, State::default());
        this.set_role(container, Role::List, 0);
        let doc = &items[selected].doc;
        if !doc.is_empty() {
            let saved = this.enter(container);
            let size = this.font_px() as f32;
            let n = this.node_keyed(int_key(container.box_key, -1), Node { w: Size::Px((width - 8.0).max(1.0)), h: Size::Px(size), at: Some((8.0, height - 18.0)).into(), look: hint, ..Node::DEFAULT });
            this.text(&n, &display(doc));
            this.leave(saved);
        }
        for (i, r) in boxes.iter().enumerate() {
            let c = &items[first + i];
            let state = State { hovered: this.signal_owned(r).hovered, checked: first + i == selected, ..State::default() };
            this.style(r, &list, state);
            this.set_role(r, Role::ListItem, if first + i == selected { crate::a11y::state::SELECTED } else { 0 });
            this.node_mut(r).inset = Edges { l: this.space(2), ..Edges::default() };
            this.text(r, &c.label);
            let dw = this.text_width(None, &c.detail) as i64 as f32;
            let rh = this.row_px() as f32;
            this.end_row(r, this.space(2));
            let saved = this.enter(r);
            this.flow_part(int_key(r.box_key, 0), dw, rh, Edges::ZERO, hint, &c.detail);
            this.leave(saved);
        }
    }
    // the text area's painting: gutter, selection, runs, diagnostics, caret
    let data = this.area_data(area_key, o);
    let painted = AreaPaint {
        painted: this.area_entry(area_key).painted.clone(),
        colors,
        composition,
        messages: data.messages,
        chips: data.chips,
        hovered_number,
        scrubbing: scrubbing.is_some(),
        matched,
        spans: data.spans,
        errors: data.errors,
        notes,
        char_w,
        final_text,
        rows,
        count,
        focused,
        edit: TextEdit { text: String::new(), caret: edit.caret, anchor: edit.anchor },
        row,
        pad,
        offset,
        horizontal,
        gutter,
        theme,
        look: area_look,
    };
    this.draw(&body, move |paint, rect| painted.paint(paint, rect));
    if changed {
        std::mem::swap(&mut this.returned, &mut edit.text);
        // The returned buffer becomes the edit scratch on the next frame.
        edit.text.reserve(this.returned.len().saturating_add(64).saturating_sub(edit.text.len()));
    }
    if editing {
        this.edit_work = edit.text;
    }
    (changed, st.submitted)
}

/// Edits by `keys`; with `pressed`, a press on the area follows them, which keeps the focus Escape gives up.
#[allow(clippy::too_many_arguments)]
fn handle_keys_body(this: &mut Ui, body: &UiBox, keys: &[(Event, Vec<Key>)], pressed: bool, cfg: Wrap, page: i64, language: &Option<Language>, suggest: &UiBox, open: i64, items: &[Completion], shown: usize, st: &mut AreaState, edit: &mut TextEdit) {
    for (event, modifiers) in keys {
        let (command, chord) = (this.command_modifiers(modifiers), this.chord_modifiers(modifiers));
        let shift = modifiers.contains(&Key::Shift);
        st.pasted |= matches!(event, Event::Paste(_));
        // Up and Down keep the column they started from across shorter rows
        match event {
            Event::KeyPressed(Key::ArrowUp) | Event::KeyPressed(Key::ArrowDown) if !command => {}
            Event::KeyPressed(Key::PageUp | Key::PageDown | Key::Shift | Key::Ctrl | Key::Alt | Key::Meta) => {}
            _ => this.edit_column = -1.0,
        }
        let listing = shown > 0 && !st.closed;
        match event {
            Event::KeyPressed(Key::Enter) if command => st.submitted = true,
            // the completion popup takes Up, Down, Tab, Enter and Escape while it is open
            Event::KeyPressed(key @ (Key::ArrowUp | Key::ArrowDown)) if listing => {
                let n = items.len();
                st.chosen = true;
                st.selected = (st.selected + if *key == Key::ArrowUp { n - 1 } else { 1 }) % n;
            }
            Event::KeyPressed(Key::Tab) if listing && !chord => {
                let c = items[st.selected].clone();
                this.accept_completion(edit, suggest, st, &c);
            }
            Event::KeyPressed(Key::Enter) if listing && st.chosen => {
                let c = items[st.selected].clone();
                this.accept_completion(edit, suggest, st, &c);
            }
            Event::KeyPressed(Key::Escape) if open != 0 && !st.closed => {
                this.set_state(suggest, 0);
                st.closed = true;
            }
            Event::KeyPressed(Key::Escape) => {
                if !pressed && this.focused(body) { this.unfocus(); }
                // The keys after it are not the area's.
                return;
            }
            Event::KeyPressed(Key::Enter) => {
                let indent = match language {
                    Some(l) => (l.indent)(&edit.text, text_selection(edit).0 as i64),
                    None => String::new(),
                };
                let (start, stop) = text_selection(edit);
                st.changed |= this.edit_replacement(edit, start, stop, &format!("\n{}", indent), Some(EditRun::Insert));
                if open != 0 {
                    this.set_state(suggest, 0);
                    st.closed = true;
                }
            }
            // brackets come in pairs: an opener wraps the selection or inserts both, a closer
            // typed before itself steps over it, Backspace between an empty pair takes both
            Event::TextInput(s) if language.is_some() && s.len() == 1 && !command => {
                let language_ref = language.as_ref().unwrap();
                let c = s.chars().next().unwrap();
                let pairs = &language_ref.pairs;
                let (start, stop) = text_selection(edit);
                let next = if edit.caret < edit.text.len() { Some(edit.text.as_bytes()[edit.caret] as char) } else { None };
                // a bracket is a bracket only in code: in a string only a quote steps over its
                // closing quote, and a comment takes every character as typed; in code a quote
                // before a quote is the next string's opening one
                let context = (language_ref.context_at)(&edit.text, edit.caret as i64);
                let quote = pairs.contains(&(c, c));
                let step_over = next == Some(c)
                    && match context {
                        CodeContext::Code => pairs.iter().any(|(_, close)| *close == c) && !quote,
                        CodeContext::String => quote,
                        CodeContext::Comment => false,
                    };
                let close = pairs.iter().find(|(o, _)| *o == c).map(|(_, k)| *k);
                match (context, close) {
                    (CodeContext::Code, Some(close)) if start != stop => {
                        this.change(edit, st);
                        let inner = edit.text[start..stop].to_owned();
                        replace_text(edit, &format!("{}{}{}", c, inner, close));
                        edit.anchor = start + 1;
                        edit.caret = stop + 1;
                    }
                    _ if step_over => {
                        edit.caret += 1;
                        edit.anchor = edit.caret;
                    }
                    (CodeContext::Code, Some(close)) => {
                        this.change(edit, st);
                        replace_text(edit, &format!("{}{}", c, close));
                        edit.caret -= 1;
                        edit.anchor = edit.caret;
                    }
                    _ => {
                        let changed = this.edit_text_event(true, edit, &|_| true, modifiers, event);
                        st.changed = changed || st.changed;
                    }
                }
                st.typed = true;
            }
            Event::KeyPressed(Key::Backspace)
                if language.is_some()
                    && !command
                    && edit.caret == edit.anchor
                    && edit.caret > 0
                    && edit.caret < edit.text.len()
                    && language
                        .as_ref()
                        .unwrap()
                        .pairs
                        .contains(&(edit.text.as_bytes()[edit.caret - 1] as char, edit.text.as_bytes()[edit.caret] as char)) =>
            {
                this.change(edit, st);
                edit.anchor = edit.caret - 1;
                edit.caret += 1;
                replace_text(edit, "");
                st.typed = true;
            }
            Event::KeyPressed(Key::Tab) if !chord && edit.caret != edit.anchor => {
                // Tab and Shift-Tab with a selection indent and dedent every line it touches
                let (a, b) = text_selection(edit);
                let (first, stop) = line_block(&edit.text, a, b);
                let block = edit.text[first..stop].to_owned();
                let shifted = block
                    .split('\n')
                    .map(|l| {
                        if !shift {
                            if l.is_empty() { l.to_owned() } else { format!("  {}", l) }
                        } else if let Some(rest) = l.strip_prefix("  ") {
                            rest.to_owned()
                        } else if let Some(rest) = l.strip_prefix(' ') {
                            rest.to_owned()
                        } else {
                            l.to_owned()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                if shifted != block {
                    this.change(edit, st);
                    replace_block(edit, first, stop, &shifted);
                    keep_selection(edit, first, first + shifted.len());
                }
            }
            Event::KeyPressed(Key::Tab) if !chord => {
                if !shift {
                    this.change(edit, st);
                    replace_text(edit, "  ");
                } else {
                    // Shift-Tab: up to two spaces leave the start of the line
                    let ls = line_start(&edit.text, edit.caret);
                    let b = edit.text.as_bytes();
                    let spaces = if ls < b.len() && b[ls] == b' ' {
                        if ls + 1 < b.len() && b[ls + 1] == b' ' { 2 } else { 1 }
                    } else {
                        0
                    };
                    if spaces > 0 {
                        this.change(edit, st);
                        edit.text = format!("{}{}", &edit.text[..ls], &edit.text[ls + spaces..]);
                        edit.caret = ls.max(edit.caret.saturating_sub(spaces));
                        edit.anchor = edit.caret;
                    }
                }
            }
            // line and form edits: Command-/ toggles comments, Option-Up and Down move the
            // lines, with Shift duplicate them, Command-Option-Up selects the enclosing form,
            // Command-Shift-\ jumps to the matching bracket
            Event::KeyPressed(Key::KeyChar('/')) if command && language.is_some() => {
                let (a, b) = text_selection(edit);
                let (first, stop) = line_block(&edit.text, a, b);
                let block = edit.text[first..stop].to_owned();
                let toggled = toggle_comment(&language.as_ref().unwrap().comment, &block);
                if toggled != block {
                    this.change(edit, st);
                    replace_block(edit, first, stop, &toggled);
                    let last = first + toggled.len();
                    if a == b {
                        edit.caret = first.max((a + last).saturating_sub(stop));
                        edit.anchor = edit.caret;
                    } else {
                        keep_selection(edit, first, last);
                    }
                }
            }
            Event::KeyPressed(key @ (Key::ArrowUp | Key::ArrowDown)) if modifiers.contains(&Key::Alt) && !command => {
                let (a, b) = text_selection(edit);
                let (first, stop) = line_block(&edit.text, a, b);
                let n = edit.text.len();
                let block = edit.text[first..stop].to_owned();
                let up = *key == Key::ArrowUp;
                let shift_by = |edit: &mut TextEdit, d: i64| {
                    edit.anchor = (edit.anchor as i64 + d) as usize;
                    edit.caret = (edit.caret as i64 + d) as usize;
                };
                if shift {
                    // a copy below keeps the selection on the copy, a copy above on the original
                    this.change(edit, st);
                    replace_block(edit, stop, stop, &format!("\n{}", block));
                    if !up {
                        shift_by(edit, block.len() as i64 + 1);
                    }
                } else if up && first > 0 {
                    let before = line_start(&edit.text, first - 1);
                    this.change(edit, st);
                    let above = edit.text[before..first - 1].to_owned();
                    replace_block(edit, before, stop, &format!("{}\n{}", block, above));
                    shift_by(edit, before as i64 - first as i64);
                } else if !up && stop < n {
                    let after = line_end(&edit.text, stop + 1);
                    this.change(edit, st);
                    let below = edit.text[stop + 1..after].to_owned();
                    replace_block(edit, first, after, &format!("{}\n{}", below, block));
                    shift_by(edit, after as i64 - stop as i64);
                }
            }
            Event::KeyPressed(Key::ArrowUp) if command && modifiers.contains(&Key::Alt) => {
                let (a, b) = text_selection(edit);
                if let Some(l) = language {
                    let pairs = &mut this.area_entry(body.box_key).pairs;
                    l.pairs_in(&edit.text, 0..edit.text.len(), pairs);
                    if let Some((o, c)) = enclosing_pair(pairs, a, b) {
                        edit.anchor = o;
                        edit.caret = c;
                    }
                }
            }
            Event::KeyPressed(Key::KeyChar('\\')) if command && shift && language.is_some() => {
                let l = language.as_ref().unwrap();
                let pairs = &mut this.area_entry(body.box_key).pairs;
                l.pairs_in(&edit.text, 0..edit.text.len(), pairs);
                if let Some(at) = bracket_jump(pairs, edit.caret) {
                    edit.caret = at;
                    edit.anchor = at;
                }
            }
            Event::KeyPressed(Key::ArrowUp) if command => move_caret(edit, 0, shift),
            Event::KeyPressed(Key::ArrowDown) if command => move_caret(edit, edit.text.len(), shift),
            Event::KeyPressed(key @ (Key::ArrowUp | Key::ArrowDown | Key::PageUp | Key::PageDown)) => {
                let rows = this.area_rows(cfg, &edit.text);
                let step = match key {
                    Key::ArrowUp => -1,
                    Key::ArrowDown => 1,
                    Key::PageUp => -page,
                    _ => page,
                };
                this.vertical(edit, &rows, rows.len(), row_at(&rows, edit.caret), step, shift);
            }
            Event::KeyPressed(key @ (Key::Home | Key::End | Key::ArrowLeft | Key::ArrowRight))
                if this.line_modifiers(modifiers) || matches!(key, Key::Home | Key::End) =>
            {
                let rows = this.area_rows(cfg, &edit.text);
                let line = row_at(&rows, edit.caret);
                let target = if matches!(key, Key::Home | Key::ArrowLeft) { start_of(&rows, line) } else { stop_of(&rows, line) };
                move_caret(edit, target, shift);
            }
            event => {
                if this.edit_text_event(true, edit, &|_| true, modifiers, event) {
                    st.changed = !matches!(clipboard_command(command, event), Some('z' | 'y'));
                    if matches!(event, Event::TextInput(_) | Event::KeyPressed(Key::Backspace | Key::Delete)) {
                        st.typed = true;
                    }
                }
            }
        }
        this.end_group_on_move(edit);
        this.finish_text_change(edit);
    }
}

fn numeric_editor_body(this: &mut Ui, p: &NumParams, accept: &dyn Fn(&str) -> bool, row: &UiBox, signal: &Signal, keys: &[(Event, Vec<Key>)], current: &dyn Fn() -> String, parse: &dyn Fn(&str) -> Option<String>) -> (Option<String>, bool) {
    let bounds = ints(this.rect(row));
    let control = p.control.unwrap_or_else(|| value_control_at(bounds, this.space(2) as i64));
    let inside_control = |point: (f32, f32)| floats(control).contains(point);
    // Take the slot's buffer: idle frames put it back unchanged (no String clone).
    let editing = this.take_text_state(row);
    let state = this.state(row, 1);
    let losing_focus = !this.focused(row) || (signal.pressed && !inside_control(signal.press_point));
    match editing {
        Some(text) if losing_focus && keys.is_empty() => {
            // Focus moved away: commit a valid value, drop an invalid one.
            this.set_state(row, 1);
            if this.focused(row) {
                this.unfocus();
            }
            (parse(&text), false)
        }
        Some(text) => {
            let edit_focus = this.edit_focus;
            let buffer = std::mem::take(&mut this.edit_work);
            let mut edit = this.load_text_edit_into(row.box_key, &text, buffer);
            let mut committed: Option<String> = None;
            let mut state = state;
            let mut cancelled = false;
            let (cx, _, cw, _) = control;
            let left = if p.align_right {
                ((cx + 2) as f32).max((cx + cw - 2) as f32 - this.text_width(p.size, &edit.text))
            } else {
                (cx + 2) as f32
            };
            let shift = this.press_shift(row);
            let press = this.edit_presses(row);
            let press = if press.1 == 0 { 0 } else { press.0[press.1 - 1].keys.min(keys.len()) };
            for at in 0..=keys.len() {
                if at == press { this.point_text_caret(p.size, &mut edit, signal, shift, left, (cx + cw - 2) as f32); }
                let Some((event, modifiers)) = keys.get(at) else { break };
                match event {
                    Event::KeyPressed(Key::Enter) if !this.chord_modifiers(modifiers) => match parse(&edit.text) {
                        Some(value) => committed = Some(value),
                        None => state = 0,
                    },
                    Event::KeyPressed(Key::Escape) => cancelled = true,
                    event => {
                        if this.edit_text_event(false, &mut edit, accept, modifiers, event) {
                            state = if parse(&edit.text).is_some() { 1 } else { 0 };
                        }
                    }
                }
                // The editor is closed: later keys are not its own.
                if cancelled || committed.is_some() { break; }
            }
            if losing_focus && !cancelled && committed.is_none() {
                committed = parse(&edit.text);
            }
            if cancelled || losing_focus || committed.is_some() {
                this.set_state(row, 1);
                if this.focused(row) {
                    this.unfocus();
                } else {
                    this.save_text_edit(&edit);
                    this.edit_focus = edit_focus;
                }
                this.edit_work = edit.text;
                (if cancelled { None } else { committed }, false)
            } else {
                this.save_text_edit(&edit);
                // Unchanged edit: move the original slot String back. Changed: store edit.text, recycle the old buffer into edit_work.
                if text == edit.text {
                    this.set_text_state(row, Some(text));
                    this.edit_work = edit.text;
                } else {
                    this.set_text_state(row, Some(edit.text));
                    this.edit_work = text;
                }
                this.set_state(row, if state & 1 != 0 { 1 } else { 0 });
                (None, true)
            }
        }
        None => {
            let click = p.click_to_edit
                && signal.clicked
                && (signal.release_point.0 - signal.press_point.0).abs() < 4.0
                && (signal.release_point.1 - signal.press_point.1).abs() < 4.0;
            let platform = this.platform();
            let enter = move |(event, modifiers): &(Event, Vec<Key>)| {
                matches!(event, Event::KeyPressed(Key::Enter)) && !input::chord_held(platform, modifiers)
            };
            let enter_pressed = keys.iter().position(enter);
            // Its editor also opens for the keys that came after Tab or a click, when the focus has moved on since.
            let left = this.edit_opened(row) && !this.focused(row);
            let opened = this.edit_opened(row) && !keys.is_empty();
            let tabbed = this.focused_by_tab(row) || opened;
            if p.edit_request
                || (p.alt_to_edit && signal.clicked && this.press_keys(row).contains(&Key::Alt))
                || (click && !left)
                || (signal.double_clicked && !inside_control(signal.press_point))
                || tabbed
                || (this.focused(row) && enter_pressed.is_some())
            {
                let text = current();
                this.set_text_state(row, Some(text.clone()));
                this.set_state(row, 1);
                if !left { this.focus_box(row); }
                this.reset_edit(row.box_key, &text, 0);
                let keys = if signal.double_clicked || signal.clicked || tabbed {
                    keys
                } else {
                    enter_pressed.map_or(&keys[..0], |at| &keys[at + 1..])
                };
                let mut again = signal.clone();
                again.keys = keys.iter().map(|(e, _)| e.clone()).collect();
                again.pressed = false;
                again.clicked = false;
                again.double_clicked = false;
                let np = NumParams { size: p.size, control: Some(control), click_to_edit: p.click_to_edit, edit_request: false, alt_to_edit: false, align_right: p.align_right };
                this.numeric_editor(&np, accept, row, &again, keys, current, parse)
            } else {
                (None, false)
            }
        }
    }
}

fn menu_rows_body(this: &mut Ui, items: &[MenuItem], m: &MenuLook) -> (Option<i64>, Option<i64>) {
    let mut hovered = None;
    let mut picked = None;
    let body = body_of!(this, menu_row);
    let seed = this.current_seed();
    let height = |index: usize| if items[index].text.is_empty() { m.gap } else { m.row_h };
    this.popup_plate_rows(items.len(), &height, &mut |this, index| {
        let item = &items[index];
        let index = index as i64;
        let (text, enabled) = (menu_text(item.text), item.enabled);
        let t = this.theme();
        if text.is_empty() {
            let look = t.separator.idle;
            // Centre the hairline in the separator's allocated space.
            let line_h = m.gap.min(1.0);
            let line = this.box_fmt(format_args!("separator-{}", index), BoxOpts::default().flags(Flags::BLOCKING).w(Size::Grow).h(Size::Px(line_h)));
            this.set_look(&line, look, State::default());
            this.set_role(&line, Role::Separator, 0);
            let space = (m.gap - line_h) * 0.5;
            this.node_mut(&line).margin = Edges { t: space, b: space, ..Edges::ZERO };
        } else {
            // a row is keyed by its id, else by its place: never by its text, so rows of one text are distinct (a submenu's by place)
            let key = menu_row_key(seed, item, m.top, index);
            let tab = if m.focus_on_click { Flags::NONE } else { Flags::TAB_ONLY };
            let mark = if m.contextual { Flags::FOCUS_MARK } else { Flags::NONE };
            let flags = if enabled { Flags::CLICKABLE | Flags::FOCUSABLE | Flags::BLOCKING | tab | mark } else { Flags::BLOCKING };
            let row = this.box_keyed(key, BoxOpts::default().flags(flags).w(Size::Grow).h(Size::Px(m.row_h)));
            let signal = this.signal(&row);
            if enabled && signal.hovered {
                hovered = Some(index);
            }
            let chevron = m.top && !item.submenu.is_empty();
            // `checked` on the state is the current choice of a settings menu (`MenuItem::selected`, a row of the menu itself, not of a
            // submenu, whose rows cross the C ABI without it), its look the menu's `checked`
            let current = item.selected && m.top;
            let highlight = m.highlighted == Some(index as usize);
            if highlight && m.focus_highlight { this.focus_box(&row); }
            let state = State { hovered: if m.contextual { highlight } else { signal.hovered || m.opened == Some(index) }, disabled: !enabled, checked: current, ..State::default() };
            let selected = item.checked == Some(true);
            let current = if current { crate::a11y::state::CHECKED | crate::a11y::state::SELECTED } else { 0 };
            let states = current | if selected { crate::a11y::state::CHECKED } else { 0 } | if chevron { crate::a11y::state::EXPANDABLE } else { 0 };
            this.set_role(&row, Role::MenuItem, states | if highlight { crate::a11y::state::SELECTED } else { 0 });
            this.a11y_name(&row, shown(text));
            let config = MenuRowConfig {
                state, index, row, selected, chevron, danger: item.danger, lead: if item.checked.is_some() { MENU_LEAD } else { 0.0 },
                swatch_pad: m.swatch_pad, swatch: item.swatch.map(|c| this.resolve_color(c)), row_h: m.row_h,
            };
            let key = Some(menu_text(item.shortcut)).filter(|k| !k.is_empty());
            in_item!(this, body, row.box_key, row, default_menu_row(&config, text, key));
            let clicked = if m.contextual { this.a11y_pressed(&row) } else { signal.clicked };
            if enabled && clicked && !chevron && picked.is_none() {
                picked = Some(index);
            }
        }
    });
    (picked, hovered)
}

/// The built-in context menu row: the menu look (the error one for `danger`) for its state, the label `lead` and `swatch_pad` in from the
/// start, then the choice's mark, the swatch, the submenu chevron and the shortcut.
pub(crate) fn default_menu_row(this: &mut Ui, c: &MenuRowConfig, text: &str, key: Option<&str>) {
    let t = this.theme();
    let look = *(if c.danger { t.menu_danger } else { t.menu }).pick(c.state);
    let (mark, swatch_look, chevron_look, key_look) = (t.mark.idle, t.swatch.idle, t.hint.idle, t.menu_key.idle);
    let (font_size, rh) = (this.font_px(), c.row_h);
    this.set_look(&c.row, look, c.state);
    this.node_mut(&c.row).inset = Edges { l: this.space(2) + c.lead + c.swatch_pad, ..Edges::default() };
    this.text(&c.row, shown(text));
    let k = |n: i64| int_key(c.row.box_key, n);
    this.end_row(&c.row, 0.0);
    // the current choice: a 6-point accent square before the label
    if c.selected {
        this.placed(k(0), (this.space(2), rh / 2.0 - 3.0), Size::Px(6.0), 6.0, mark, Edges::default(), "");
    }
    if let Some(color) = c.swatch {
        this.placed(k(1), (this.space(2) + c.lead, rh / 2.0 - 4.0), Size::Px(8.0), 8.0, Look { fill: color, ..swatch_look }, Edges::default(), "");
    }
    if c.chevron {
        let n = this.flow_part(k(2), 6.0, rh, Edges { r: 15.25 - 3.0, ..Edges::ZERO }, chevron_look, "");
        this.node_mut(&n).mark = Mark::Chevron(Dir::Right);
    }
    if let Some(key) = key {
        let kw = this.text_width(Some(crate::ui_core::font_px(&key_look.font, font_size)), key);
        this.flow_part(k(3), kw, rh, Edges { r: this.space(2), ..Edges::ZERO }, key_look, key);
    }
}

// Mask by character, keeping every byte offset used by the shaper on a UTF-8 boundary.
const MASK: char = '•';

fn mask_into(mask: &mut String, text: &str) {
    mask.clear();
    mask.extend(std::iter::repeat_n(MASK, text.chars().count()));
}

#[allow(clippy::too_many_arguments)]
/// Whether the text changed (the new one is in `returned`).
fn text_field_body(this: &mut Ui, key: &str, text: &str, value: &str, options: pxui_types::TextTraits, focus: u8, secure: bool,
    bare: Option<(LabelText, &str, Rgba)>) -> bool {
    // the control, its hit shape and its text sit `space(2)` in from the row's ends at any density (until the body's own editor part has
    // been laid out)
    let side = this.space(2) as i64;
    let flags = Flags::CLICKABLE | Flags::FOCUSABLE | Flags::BLOCKING;
    let row = if let Some((line, ..)) = &bare {
        this.box_(key, BoxOpts::default().flags(flags | Flags::CLIP).w(Size::Grow).h(Size::Px(line.style.line_height)))
    } else {
        let row = this.kit_row(Some(flags | Flags::FOCUS_MARK), None, key);
        this.hit_part(&row, Part::EDITOR);
        row
    };
    this.input_box = Some(row);
    if focus != 0 { this.focus_box(&row); }
    let signal = this.signal(&row);
    let mut focused = this.focused(&row);
    if focused {
        this.text_input_options = if secure { options.autocorrect(false).capitalization(pxui_types::Capitalize::None).email_keyboard(false) } else { options };
    }
    let control_at = |ui: &Ui| ui.part_rect(row.box_key, Part::EDITOR).map_or_else(|| value_control_at(ints(ui.rect(&row)), side), |r| ints(r));
    // Pointer geometry and its font describe the editor the user saw last frame.
    let body_size = this.font_px();
    let style_for = |font: pxui_types::Font| pxui_text::Style {
        font: font.family, size: font.points(body_size as f32), weight: font.weight,
        tracking: font.tracking * font.points(body_size as f32), ..pxui_text::Style::default()
    };
    let previous = this.part_box(row.box_key, Part::EDITOR);
    let previous_line = previous.as_ref().filter(|_| bare.is_some()).and_then(|part| this.editor_line_style(part));
    let inset = if bare.is_some() { 0 } else { 2 };
    let pointer_style = previous_line.unwrap_or_else(|| previous.map_or_else(
        || kit_style(body_size, 0.0), |part| style_for(this.node_mut(&part).look.font)));
    let mut mask = secure.then(|| std::mem::take(&mut this.edit_mask));
    // an unfocused field paints the displayed value from its slot; only editing copies the input
    let edit = if this.editing(&row) {
        let buffer = std::mem::take(&mut this.edit_work);
        let mut edit = if secure { this.load_secure_edit(row.box_key, value, buffer) } else { this.load_text_edit_into(row.box_key, value, buffer) };
        let (cx, _, cw, _) = control_at(this);
        let shift = this.press_shift(&row);
        this.edit_in_order(&row, &mut |ui, key| {
            let Some((event, modifiers)) = key else {
                if focus == 2 {
                    edit.anchor = 0;
                    edit.caret = edit.text.len();
                    ui.edit_group = None;
                } else if let Some(mask) = &mut mask {
                    if signal.pressed || signal.held || signal.dragging {
                        mask_into(mask, &edit.text);
                        let offset = |byte| edit.text[..byte].chars().count() * MASK.len_utf8();
                        let mut masked = TextEdit { caret: offset(edit.caret), anchor: offset(edit.anchor), text: std::mem::take(mask) };
                        ui.point_styled_caret(&pointer_style, &mut masked, &signal, shift, (cx + inset) as f32, (cx + cw - inset) as f32);
                        let byte = |at| edit.text.char_indices().nth(at / MASK.len_utf8()).map_or(edit.text.len(), |(byte, _)| byte);
                        (edit.caret, edit.anchor) = (byte(masked.caret), byte(masked.anchor));
                        *mask = masked.text;
                    }
                } else {
                    ui.point_styled_caret(&pointer_style, &mut edit, &signal, shift, (cx + inset) as f32, (cx + cw - inset) as f32);
                }
                return;
            };
            ui.edit_text_event(false, &mut edit, &|_| true, modifiers, event);
            if options.return_key() == pxui_types::ReturnKey::Done && matches!(event, Event::KeyPressed(Key::Enter))
                && !ui.chord_modifiers(modifiers) && ui.composition().is_empty() {
                ui.unfocus();
            }
        });
        focused = this.focused(&row);
        this.save_text_edit(&edit);
        Some(edit)
    } else {
        None
    };
    let mut new = std::mem::take(&mut this.returned);
    let changed = signal.a11y_value.is_some() && !secure || edit.as_ref().is_some_and(|e| e.text != value);
    if changed {
        new.clear();
        match signal.a11y_value.filter(|_| !secure) {
            Some(v) => new.push_str(&cfmt::g(v, 6)),
            None => new.push_str(edit.as_ref().map_or("", |e| &e.text)),
        }
    }
    let value = if changed { new.as_str() } else { value };
    let chars = |at: usize| value[..value.floor_char_boundary(at)].chars().count() as u32;
    use crate::a11y::state::{EDITABLE, SECURE};
    this.set_role(&row, Role::TextField, EDITABLE | if secure { SECURE } else { 0 });
    this.a11y_name(&row, text);
    if let Some(mask) = &mut mask {
        mask_into(mask, value);
        this.a11y_value(&row, "", (0, 0));
    } else {
        let selection = edit.as_ref().map_or((0, 0), |e| (chars(e.anchor), chars(e.caret)));
        this.a11y_value(&row, value, selection);
    }
    let hovered = signal.hovered;
    // the I-beam over the value, as in any text field
    {
        let (px, py) = this.pointer();
        let (cx, cy, cw, ch) = control_at(this);
        if hovered && px >= cx as f32 && px < (cx + cw) as f32 && py >= cy as f32 && py < (cy + ch) as f32 {
            this.request_cursor(Cursor::Text);
        }
    }
    let displayed = mask.as_deref().unwrap_or(value);
    let control = if let Some((line, placeholder, prompt_ink)) = &bare {
        let prompt = displayed.is_empty() && (!focused || this.composition().is_empty());
        let ink = if prompt { *prompt_ink } else { line.color };
        let saved = this.enter(&row);
        let part = this.node_keyed(part_key(row.box_key, Part::EDITOR), Node {
            w: Size::Grow, h: Size::Grow, look: Look::NONE.text(ink), ..Node::DEFAULT
        });
        // Keep the style even while the focused canvas owns the glyphs, for next frame's hits.
        this.text_line_box(&part, if prompt { placeholder } else if focused { "" } else { displayed }, &line.style, &[]);
        this.leave(saved);
        part
    } else {
        let config = TextFieldConfig { state: State { hovered, focused, ..State::default() }, row };
        in_body!(this, row.box_key, row, text_field, default_text_field(&config, text, displayed));
        this.part_built(row.box_key, Part::EDITOR).unwrap_or(row)
    };
    if this.node_at(control.index).flags.any(Flags::KEEP_TAB) {
        this.node_new(&row).flags |= Flags::KEEP_TAB;
    }
    if let Some(edit) = edit {
        if focused {
            let field = *this.theme().field.pick(State { focused, ..State::default() });
            let look = this.node_at(control.index).look;
            let (size, custom) = if let Some((line, ..)) = bare {
                (Some(line.style.size.round() as i64), Some((line.style, line.color, None)))
            } else {
                let font = look.font;
                let size = (font.size != 0).then(|| crate::ui_core::font_px(&font, this.font_px()));
                let selected_ink = (look.selection != Rgba::CLEAR).then(|| this.resolve_color(this.theme().field.checked.text));
                let custom = (font != pxui_types::Font::BODY || look.text != Rgba::CLEAR && look.text != field.text || selected_ink.is_some())
                    .then(|| (style_for(font), this.resolve_color(if look.text == Rgba::CLEAR { field.text } else { look.text }), selected_ink));
                (size, custom)
            };
            let font_size = size.unwrap_or(this.font_px());
            let marks = Some((
                if look.selection == Rgba::CLEAR { field.selection } else { this.resolve_color(look.selection) },
                if look.caret == Rgba::CLEAR { field.caret } else { this.resolve_color(look.caret) },
            ));
            let (displayed, caret, anchor) = match &mask {
                Some(mask) => (mask.as_str(), chars(edit.caret) as usize * MASK.len_utf8(), chars(edit.anchor) as usize * MASK.len_utf8()),
                None => (edit.text.as_str(), edit.caret, edit.anchor),
            };
            let key = row.box_key;
            let range = this.stage_edit_paint(displayed);
            this.canvas(&control, move |paint, rect| {
                let (x, y, w, h) = ints(rect);
                let top = if inset == 0 { y } else { label_y(font_size, y - 2, h + 4) };
                paint_staged_edit(paint, key, range.clone(), size, inset as f32, marks, (x, y, w, h), top, caret, anchor, custom);
            });
        }
        this.edit_work = edit.text;
        if secure { this.edit_work.clear(); }
    }
    if let Some(mask) = mask { this.edit_mask = mask; }
    this.returned = new;
    changed
}

/// The built-in text field: the row in the row look with its label, and the control (the field look, a hairline, the value) in the
/// value column from the row's end, built as `Part::EDITOR`.
pub(crate) fn default_text_field(this: &mut Ui, c: &TextFieldConfig, text: &str, value: &str) {
    let side = this.space(2) as i64;
    let t = this.theme();
    let hover = State { hovered: c.state.hovered, ..State::default() };
    let (look, field) = (*t.row.pick(hover), *t.field.pick(State { focused: c.state.focused, ..State::default() }));
    this.set_look(&c.row, look, hover);
    this.node_mut(&c.row).inset = Edges { l: side as f32, ..Edges::default() };
    this.text(&c.row, shown(text));
    // the value on its hairline in the control column (`value_control_at` of the row, from its
    // end; the start padding only narrows the room `value_control_w` sees)
    let rh = this.row_px() as f32;
    let pad = (rh - this.control_h()) / 2.0;
    this.end_row(&c.row, side as f32);
    this.node_mut(&c.row).padding.l = side as f32;
    let control = this.part(Part::EDITOR, Node { w: Size::Rel(value_control_w), h: Size::Px(rh - 2.0 * pad), margin: Edges { t: pad, ..Edges::ZERO }, look: field, inset: Edges { l: 2.0, ..Edges::ZERO }, ..Node::DEFAULT });
    this.node_mut(&control).state = State { focused: c.state.focused, ..State::default() };
    if !c.state.focused {
        this.text(&control, value);
    }
}

fn menu_body(this: &mut Ui, key: NodeKey, at: (f32, f32), items: &[MenuItem], menu: &Menu) -> Chosen {
    if let Some(context) = menu.context {
        this.take_popup_plate();
        return contextual_menu(this, key, at, items, menu, context);
    }
    let (plate, step) = this.take_popup_plate().map_or((None, None), |plate| (Some(plate.opts), plate.step));
    let mut label_buf = [0u8; 17];
    let label = key.label(&mut label_buf);
    let (x, y) = at;
    // the width follows the longest row; an empty text is a separator line; shortcuts are at the right of the rows, in ink-2 at the
    // label size
    let row_height = menu.row_h.unwrap_or(this.row_px() as f32);
    // `pad` above the first row and below the last, inside the sheet's 1-point edge
    let pad = menu.padding;
    let gap = 9.0;
    let key_size = 8.max(this.font_px() - 2);
    let has_submenus = items.iter().any(|i| !i.submenu.is_empty());
    let swatch_pad = if items.iter().chain(items.iter().flat_map(|i| i.submenu)).any(|i| i.swatch.is_some()) { 14.0 } else { 0.0 };
    let bounds = this.content_rect();
    // Keep the usual panel minimum unless the visible width is narrower.
    let width = this.menu_measure(menu.w.unwrap_or(150.0), items, true, swatch_pad, key_size).max(180.0).min(bounds.w);
    let height_of = |items: &[MenuItem]| items.iter().fold(2.0 * pad + 2.0, |h, i| h + if i.text.is_empty() { gap } else { row_height });
    // past `max_rows` rows or `max_h` points (the smaller) the sheet scrolls, as tall as the first `max_rows` rows or `max_h`
    let shown_rows = menu.max_rows.map_or(items.len(), |rows| rows.min(items.len()));
    let rows_h = height_of(&items[..shown_rows]);
    let height = menu.max_h.filter(|h| *h > 0.0).map_or(rows_h, |h| rows_h.min(h)).min(bounds.h);
    let scrolls = shown_rows < items.len() || height < rows_h;
    let Rect { x, y, .. } = place_anchored(Rect::new(x, y, 0.0, 0.0), (width, height), Placement { flip: false, ..Placement::BELOW }, bounds);
    // the submenu of a row: a second menu overlapping this one by a point, level with its row
    let row_top = |index: usize| y + pad + 1.0 + items.iter().take(index).fold(0.0, |top, i| top + if i.text.is_empty() { gap } else { row_height });
    let sub_geometry = |ui: &mut Ui, row: usize| -> Rect {
        let sub = items[row].submenu;
        let sub_width = ui.menu_measure(0.0, sub, false, swatch_pad, key_size).max(180.0).min(bounds.w);
        let sub_height = height_of(sub).min(bounds.h);
        // Beside the sheet, overlapping it by a point, level with its row. Use the left when there's no room on the right.
        let beside = Placement { side: Side::Right, align: Along::Start, gap: -1.0, margin: 0.0, flip: true };
        place_anchored(Rect::new(x, row_top(row) - pad - 1.0, width, 0.0), (sub_width, sub_height), beside, bounds)
    };
    // the rows of the submenus are numbered after those of this menu, in order
    let base_of = |row: usize| items.len() + items[..row].iter().map(|i| i.submenu.len()).sum::<usize>();
    let mut keep = [Rect::default(); 64];
    let mut keep_len = 0;
    for (row, _) in items.iter().enumerate().filter(|(_, i)| !i.submenu.is_empty()) {
        assert!(keep_len < keep.len(), "a menu takes at most 64 submenus");
        keep[keep_len] = sub_geometry(this, row);
        keep_len += 1;
    }
    let sheet = this.theme().popup.idle;
    let mut sub_label_buf = [0u8; 260];
    let sub_label = if has_submenus {
        assert!(label.len() <= 256, "a menu key takes at most 256 bytes");
        sub_label_buf[..label.len()].copy_from_slice(label.as_bytes());
        sub_label_buf[label.len()..label.len() + 4].copy_from_slice(b"-sub");
        core::str::from_utf8(&sub_label_buf[..label.len() + 4]).expect("a UTF-8 label and ASCII suffix")
    } else { "" };
    let related = [if has_submenus { key_of(this.current_seed(), sub_label) } else { 0 }];
    // the sheet is named by `Menu::name` (none without), never by its key
    let name = Some(menu.name.unwrap_or(""));
    // past `max_rows` or `max_h` the sheet itself scrolls (its spacers with the rows): no scroll view of its own inside it
    let popts = PopupOpts { look: Some(sheet), role: Role::Menu, max_height: Some(if scrolls { height } else { bounds.h }), ..PopupOpts::default() };
    let mut opened: Option<i64> = None;
    let mut picked: Option<i64> = None;
    let modal_key = key_of(this.current_seed(), label);
    let changed = step.is_some_and(|step| this.menu_step_changed(modal_key, step.id));
    if let Some(plate) = plate {
        if let Some(step) = step { this.popup_plate_step(plate, step.id, step.pressed_y); }
        else { this.popup_plate(plate); }
    }
    let shown = this.popup_with_related(popts, (x, y), width, height, label, name, &keep[..keep_len], &related[..usize::from(has_submenus)], &mut |ui: &mut Ui| {
        let mut build_rows = |ui: &mut Ui| {
            let top = ui.box_("menu-top", BoxOpts::default().flags(Flags::BLOCKING).w(Size::Grow).h(Size::Px(pad)));
            let open_row = ui.state(&top, -1);
            opened = if open_row >= 0 { Some(open_row) } else { None };
            let highlighted = changed.then(|| items.iter().position(|row| row.enabled && !row.text.is_empty())).flatten();
            let m = MenuLook { opened, top: true, swatch_pad, gap, row_h: row_height, focus_on_click: menu.focus_on_click, contextual: false, highlighted, focus_highlight: changed };
            let (p, hovered) = ui.menu_rows(items, &m);
            picked = p;
            // the pointer opens the submenu of a row, or closes it on any other
            if let Some(index) = hovered {
                let now = if items.get(index as usize).is_some_and(|i| !i.submenu.is_empty()) { index } else { -1 };
                if now != open_row {
                    ui.set_state(&top, now);
                }
                opened = if now >= 0 { Some(now) } else { None };
            }
            ui.box_("menu-bottom", BoxOpts::default().flags(Flags::BLOCKING).w(Size::Grow).h(Size::Px(pad)));
        };
        if let Some(step) = step {
            // Old pointer and keyboard signals cannot match a row in the new step.
            ui.scope(NodeKey::Id(step.id as i64).label(&mut [0u8; 17]), &mut build_rows);
        } else {
            build_rows(ui);
        }
    }).is_some();
    if !shown {
        this.dismiss_popup();
        return Chosen { dismissed: true, ..Chosen::default() };
    }
    if let Some(index) = picked {
        if step.is_none() { this.dismiss_popup(); }
        return Chosen { chosen: Some(index as usize), ..Chosen::default() };
    }
    let open = Chosen::default();
    let Some(row) = opened.map(|row| row as usize).filter(|row| items.get(*row).is_some_and(|i| !i.submenu.is_empty())) else { return open };
    let sub = items[row].submenu;
    let Rect { x: sx, y: sy, w: sw, h: sh } = sub_geometry(this, row);
    let mut sub_picked: Option<i64> = None;
    let sub_opts = PopupOpts { look: Some(sheet), attached: true, role: Role::Menu, max_height: Some(bounds.h), ..PopupOpts::default() };
    if let Some(mut plate) = plate {
        plate.origin = Rect::new(x, row_top(row), width, row_height);
        plate.beat = 0.0;
        plate.rise = ((plate.origin.y - sy).clamp(-80.0, 80.0)) * 0.35;
        plate.ink_start = 0.1;
        plate.ink_end = 0.6;
        plate.flags &= !pxui_types::ffi::PxuiPopupPlate::FROM_REST;
        this.popup_plate(plate);
    }
    this.popup_with_related(sub_opts, (sx, sy), sw, sh, sub_label, Some(""), &[], &[], &mut |ui: &mut Ui| {
        ui.box_("menu-top", BoxOpts::default().flags(Flags::BLOCKING).w(Size::Grow).h(Size::Px(pad)));
        let m = MenuLook { opened: None, top: false, swatch_pad, gap, row_h: row_height, focus_on_click: menu.focus_on_click, contextual: false, highlighted: None, focus_highlight: false };
        let (p, _) = ui.menu_rows(sub, &m);
        sub_picked = p;
        ui.box_("menu-bottom", BoxOpts::default().flags(Flags::BLOCKING).w(Size::Grow).h(Size::Px(pad)));
    });
    match sub_picked {
        Some(index) => {
            if step.is_none() { this.dismiss_popup(); }
            Chosen { chosen: Some(base_of(row) + index as usize), ..Chosen::default() }
        }
        None => open,
    }
}

/// Placement, row layout and initial hit geometry agree, even before a newly opened sheet has a hit tree.
struct ContextLayout {
    bounds: Rect,
    padding: f32,
    gap: f32,
    row_h: f32,
    scroll: f32,
    scrolls: bool,
    above: bool,
}

impl ContextLayout {
    fn height(&self, item: &MenuItem) -> f32 {
        if item.text.is_empty() { self.gap } else { self.row_h }
    }

    fn row_at(&self, point: (f64, f64), items: &[MenuItem]) -> Option<usize> {
        let (x, y) = p32(point);
        let r = self.bounds;
        let p = self.padding;
        if !Rect::new(r.x + p, r.y + p, (r.w - 2.0 * p).max(0.0), (r.h - 2.0 * p).max(0.0)).contains((x, y)) {
            return None;
        }
        let mut y = y - r.y - p + self.scroll;
        for (index, item) in items.iter().enumerate() {
            let height = self.height(item);
            if y < height { return (y >= 0.0 && context_enabled(item)).then_some(index); }
            y -= height;
        }
        None
    }
}

fn context_enabled(item: &MenuItem) -> bool { item.enabled && !item.text.is_empty() }

/// The two retained row indices fit in a box's scalar state (the ABI caps menus at 4096 rows).
struct ContextInput {
    selected: Option<usize>,
    pressed: Option<usize>,
    response: Chosen,
    reveal: bool,
}

fn contextual_input(ui: &Ui, root: &Handle, ctx: MenuContext, layout: &ContextLayout, items: &[MenuItem]) -> ContextInput {
    let first = || items.iter().position(context_enabled);
    let initial = if ctx.by_key { first().map_or(0, |row| row as i64 + 1) } else { 0 };
    let packed = if ctx.closed_at.is_some() || ctx.input_from == 0 { ui.state(root, initial) } else { initial };
    let decode = |row: i64| (row as usize).checked_sub(1).filter(|&i| items.get(i).is_some_and(context_enabled));
    let mut result = ContextInput { selected: decode(packed & 0xffff), pressed: decode(packed >> 16), response: Chosen::default(), reveal: false };
    if ctx.closed_at.is_some() { return result; }
    // Tab is handled below, in order with the other keys. A screen reader can also focus a row.
    if ui.focus_key() != 0 && !ui.frame_events().iter().any(|e| *e == Event::KeyPressed(Key::Tab)) {
        result.selected = items.iter().enumerate().position(|(i, item)| context_enabled(item)
            && menu_row_key(ui.current_seed(), item, true, i as i64) == ui.focus_key()).or(result.selected);
    }
    let mut modifiers = ui.context_modifiers();
    for (index, event) in ui.frame_events().iter().enumerate() {
        match event {
            Event::KeyPressed(key) => modifiers |= modifier_bit(*key),
            Event::KeyReleased(key) => modifiers &= !modifier_bit(*key),
            Event::FocusLost => modifiers = 0,
            _ => {}
        }
        if index < ctx.input_from { continue; }
        let dismiss = match *event {
            Event::PointerMoved(point) => { result.selected = layout.row_at(point, items); false }
            Event::PointerPressed(MouseButton::LeftButton, point) => {
                result.selected = layout.row_at(point, items);
                result.pressed = result.selected;
                !layout.bounds.contains(p32(point))
            }
            Event::PointerReleased(MouseButton::LeftButton, point) if result.pressed.is_some() => {
                if result.pressed == layout.row_at(point, items) { result.response.chosen = result.pressed; }
                result.response.chosen.is_none()
            }
            Event::PointerPressed(_, point) => !layout.bounds.contains(p32(point)) || matches!(event, Event::PointerPressed(MouseButton::RightButton, _)),
            Event::Scrolled(delta) | Event::TrackpadScrolled { delta, .. } => !layout.scrolls && delta != (0.0, 0.0),
            Event::FocusLost | Event::VisibilityChanged(false) | Event::PointerCancelled(_) | Event::Pinched(_) | Event::TextInput(_) => true,
            Event::KeyPressed(key) if modifier_bit(key) != 0 => false,
            Event::KeyPressed(key) if modifiers & !modifier_bit(Key::Shift) == 0 => {
                let last = || items.iter().rposition(context_enabled);
                match key {
                    Key::Home => { result.selected = first(); result.reveal = true; }
                    Key::End => { result.selected = last(); result.reveal = true; }
                    Key::ArrowUp | Key::ArrowDown | Key::Tab => {
                        let up = key == Key::ArrowUp || key == Key::Tab && modifiers != 0;
                        let at = result.selected.map_or(if up { 0 } else { items.len().saturating_sub(1) }, |row| row);
                        result.selected = (1..=items.len()).map(|step| {
                            (if up { at + items.len() - step } else { at + step }) % items.len()
                        }).find(|&row| context_enabled(&items[row]));
                        result.reveal = true;
                    }
                    Key::Enter | Key::Space | Key::KeyChar(' ') => {
                        result.response.chosen = result.selected.or_else(|| items.iter().position(|i| context_enabled(i) && !i.danger));
                        result.selected = result.response.chosen;
                        if result.response.chosen.is_none() { return ContextInput { response: Chosen { dismissed: true, ..Chosen::default() }, ..result }; }
                    }
                    _ => return ContextInput { response: Chosen { dismissed: true, ..Chosen::default() }, ..result },
                }
                false
            }
            Event::KeyPressed(_) => true,
            _ => false,
        };
        if dismiss { result.response.dismissed = true; break; }
        if result.response.chosen.is_some() { break; }
    }
    result
}

fn contextual_pose(ui: &mut Ui, ctx: MenuContext, layout: &ContextLayout) -> Option<PopupPose> {
    let reduced = ui.theme().tokens.reduced_motion;
    let rest = PopupPose { opacity: 1.0, dy: 0.0, clip: None };
    let closing = ctx.closed_at.is_some();
    let Some(start) = ctx.closed_at.or(ctx.opened_at) else { return Some(rest); };
    let duration = if reduced || closing { ctx.leave } else { ctx.enter };
    let elapsed = (ui.now() - start).max(0.0);
    if elapsed >= duration { return (!closing).then_some(rest); }
    ui.repaint_at_time((start + duration).min(ui.now() + 1.0 / 60.0));
    let progress = (elapsed / duration) as f32;
    let direction = if layout.above { 1.0 } else { -1.0 };
    if reduced { return Some(PopupPose { opacity: if closing { 1.0 - progress } else { progress }, ..rest }); }
    if closing {
        let t = Curve::Bezier { duration: 1.0, points: [0.4, 0.0, 1.0, 1.0] }.at(progress);
        return Some(PopupPose { opacity: 1.0 - t, dy: ctx.shift * t, clip: None });
    }
    let t = Curve::Bezier { duration: 1.0, points: ui.theme().tokens.motion.ease }.at(progress);
    let dy = direction * ctx.shift * (1.0 - t);
    let r = layout.bounds;
    let height = r.h * t;
    let top = if layout.above { r.y + r.h - height } else { r.y };
    Some(PopupPose { opacity: 1.0, dy, clip: Some(Rect::new(r.x, top + dy, r.w, height)) })
}

fn contextual_menu(ui: &mut Ui, key: NodeKey, at: (f32, f32), items: &[MenuItem], menu: &Menu, ctx: MenuContext) -> Chosen {
    let (view_w, view_h) = ui.view_size();
    let view = Rect::new(0.0, 0.0, view_w, view_h);
    let bounds = ctx.bounds.map_or(view, |bounds| bounds.intersect(view));
    let row_h = menu.row_h.unwrap_or(ui.row_px() as f32);
    let edge = ui.theme().popup.idle.border_w;
    let padding = (menu.padding + edge).min(bounds.w * 0.5).min(bounds.h * 0.5);
    let swatch_pad = if items.iter().any(|i| i.swatch.is_some()) { 14.0 } else { 0.0 };
    let width = menu.w.unwrap_or_else(|| ui.menu_measure(150.0, items, true, swatch_pad, 8.max(ui.font_px() - 2)));
    let w = width.min((bounds.w - 2.0 * ctx.clearance).max(0.0));
    let height = |items: &[MenuItem]| items.iter().fold(2.0 * padding, |h, item| h + if item.text.is_empty() { ctx.group_gap } else { row_h });
    let rows = menu.max_rows.unwrap_or(items.len()).min(items.len());
    let h = height(&items[..rows]).min(menu.max_h.unwrap_or(f32::INFINITY)).min((bounds.h - 2.0 * ctx.clearance).max(0.0));
    let closed = Chosen { dismissed: true, ..Chosen::default() };
    if w <= 0.0 || h <= 0.0 || items.is_empty() { return closed; }
    let above = ctx.placement != MenuPlacement::Below || at.1 + h > bounds.y + bounds.h - ctx.clearance;
    let left = ctx.placement == MenuPlacement::AboveEnd || at.0 + w > bounds.x + bounds.w - ctx.clearance;
    let placement = Placement {
        side: if above { Side::Above } else { Side::Below },
        align: if left { Along::End } else { Along::Start },
        margin: ctx.margin, flip: false, ..Placement::BELOW
    };
    let rect = place_anchored(Rect::new(at.0, at.1, 0.0, 0.0), (w, h), placement, bounds);
    let mut label_buf = [0u8; 17];
    let label = key.label(&mut label_buf);
    let seed = key_of(ui.current_seed(), label);
    let scroll = ui.popup_scroll(key_of(seed, "sheet"));
    let layout = ContextLayout { bounds: rect, padding, gap: ctx.group_gap, row_h, scroll, scrolls: height(items) > h, above };
    let Some(pose) = contextual_pose(ui, ctx, &layout) else { return closed; };
    let mut response = Chosen::default();
    let passive = ctx.closed_at.is_some();
    if !passive { ui.consume_popup_keys(ctx.input_from); }
    let mut reveal = None;
    let (index, sheet) = ui.contextual_popup(label, menu.name.unwrap_or(""), rect, padding, pose, passive, &mut |ui, root| {
        let input = contextual_input(ui, &root, ctx, &layout, items);
        let encode = |row: Option<usize>| row.map_or(0, |row| row as i64 + 1);
        ui.set_state(&root, encode(input.selected) | (encode(input.pressed) << 16));
        let look = MenuLook { opened: None, top: true, swatch_pad, gap: layout.gap, row_h, focus_on_click: menu.focus_on_click, contextual: true, highlighted: input.selected, focus_highlight: !passive };
        if !passive && input.selected.is_none() { ui.unfocus(); }
        let (picked, _) = ui.menu_rows(items, &look);
        if input.reveal { reveal = input.selected; }
        response = input.response;
        if !passive && !response.dismissed && response.chosen.is_none() { response.chosen = picked.map(|row| row as usize); }
    });
    if response.dismissed || response.chosen.is_some() {
        ui.popup_passive(index, true);
        ui.dismiss_popup();
        if ctx.leave > 0.0 { ui.repaint_after(1.0 / 60.0); }
    } else if layout.scrolls && let Some(row) = reveal {
        let top = items[..row].iter().map(|item| layout.height(item)).sum::<f32>();
        let available = (rect.h - 2.0 * padding).max(0.0);
        let offset = ui.scroll_offset(&sheet);
        let visible = top.min(offset.max(top + row_h - available));
        if visible != offset { ui.set_scroll_offset(&sheet, visible); }
    }
    response
}
