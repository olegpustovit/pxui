use super::{
    Event, Key, MouseButton, Rc, TextEdit, Ui, line_end, line_start, move_caret, next_utf8,
    text_selection,
};
use crate::geom::{Edges, Rect, Rgba};
use crate::ui_core::{Cursor, Paint, int_key};
use pxui_text::{Metrics, Style, Text, content_key};
use pxui_types::{Flags, Node, Size, a11y::Role, ffi::PxuiProseMark, shape::Shapes};
use std::{ops::Range, sync::Arc};

pub struct ProseArea<'a> {
    pub styles: [Style; 2],
    pub inks: [Rgba; 2],
    pub selection: Option<[usize; 2]>,
    pub focus: Option<bool>,
    pub command: Option<char>,
    pub replacement: Option<&'a str>,
    pub menu_input: bool,
    pub measure: f32,
    pub max_bytes: usize,
    pub placeholder: &'a str,
    pub placeholder_ink: Rgba,
    pub marks: &'a [PxuiProseMark],
    pub preview: Option<ProsePreview<'a>>,
    pub selection_inks: [Rgba; 3],
    pub caret_ink: Rgba,
}

pub struct ProsePreview<'a> {
    pub at: usize,
    pub text: &'a str,
    pub background: Rgba,
    pub strike: Rgba,
}

#[derive(Clone, Copy, Default, PartialEq)]
struct InsetText {
    start: usize,
    end: usize,
    len: usize,
}

impl InsetText {
    fn live(self, displayed: usize) -> usize {
        if displayed <= self.start {
            displayed
        } else if displayed < self.start + self.len {
            self.start
        } else {
            displayed - self.len + self.end - self.start
        }
    }

    fn displayed(self, live: usize) -> usize {
        if live <= self.start {
            live
        } else if live < self.end {
            self.start
        } else {
            live - (self.end - self.start) + self.len
        }
    }

    fn ranges(self, range: Range<usize>) -> [Range<usize>; 2] {
        let shift = |at| at + self.len - (self.end - self.start);
        let start = range.start.max(self.end);
        [
            range.start..range.end.min(self.start),
            shift(start)..shift(range.end.max(start)),
        ]
    }
}

#[derive(Clone, Copy)]
struct Paragraph {
    start: usize,
    end: usize,
    top: f32,
    height: f32,
    newline: bool,
    face: usize,
    key: u64,
    metrics: Metrics,
}

#[derive(Default)]
pub(crate) struct Layout {
    text: String,
    inset: InsetText,
    paragraphs: Vec<Paragraph>,
    height: f32,
    width: f32,
    styles: [Style; 2],
    fonts: Option<Arc<()>>,
}

#[derive(Default)]
pub(crate) struct ProseState {
    layout: Option<Rc<Layout>>,
    marks: Rc<Vec<PxuiProseMark>>,
    selection: Option<[usize; 2]>,
    row_hint: Option<(usize, f32)>,
}

impl Layout {
    fn reuse(
        &self,
        value: &str,
        inset: InsetText,
        additional: &str,
        width: f32,
        styles: [Style; 2],
        text: &Text,
    ) -> bool {
        self.width == width
            && self.styles == styles
            && self.inset == inset
            && self
                .fonts
                .as_ref()
                .is_some_and(|fonts| Arc::ptr_eq(fonts, text.font_generation()))
            && self.text.get(..inset.start) == Some(&value[..inset.start])
            && self.text.get(inset.start..inset.start + inset.len) == Some(additional)
            && self.text.get(inset.start + inset.len..) == Some(&value[inset.end..])
    }

    fn reflow(
        &mut self,
        value: &str,
        inset: InsetText,
        additional: &str,
        width: f32,
        styles: [Style; 2],
        text: &mut Text,
        caret: Option<usize>,
    ) {
        self.inset = inset;
        self.width = width;
        self.styles = styles;
        self.text.clear();
        self.text.push_str(&value[..inset.start]);
        self.text.push_str(additional);
        self.text.push_str(&value[inset.end..]);
        self.paragraphs.clear();
        self.height = 0.0;
        let mut start = 0;
        let mut lines = self.text.split('\n').peekable();
        let mut face = 1;
        while let Some(line) = lines.next() {
            let style = styles[face];
            let mut rest = line;
            loop {
                // ponytail: bound the work of reflowing a very long paragraph. Use a retained paragraph shaper if these breaks matter.
                let mut end = rest.floor_char_boundary(8192);
                if end < rest.len() {
                    end = rest[..end]
                        .rfind(char::is_whitespace)
                        .filter(|at| *at >= 4096)
                        .map_or(end, |at| next_utf8(rest, at));
                }
                let value = &rest[..end];
                let key = content_key(&style, width, value, &[]);
                if caret.is_some_and(|at| (start..=start + end).contains(&at)) {
                    text.rekey_edited(key);
                }
                let metrics = text.layout(key, value, &style, width);
                let height = metrics.h.max(style.line_height);
                let newline = end == rest.len() && lines.peek().is_some();
                self.paragraphs.push(Paragraph {
                    start,
                    end: start + end,
                    top: self.height,
                    height,
                    newline,
                    face,
                    key,
                    metrics,
                });
                self.height += height;
                start += end;
                rest = &rest[end..];
                if rest.is_empty() {
                    break;
                }
            }
            start += 1;
            face = 0;
        }
        self.fonts = Some(Arc::clone(text.font_generation()));
    }

    fn shape(&self, text: &mut Text, paragraph: &Paragraph) {
        text.layout(
            paragraph.key,
            &self.text[paragraph.start..paragraph.end],
            &self.styles[paragraph.face],
            self.width,
        );
    }

    fn hit(&self, text: &mut Text, x: f32, y: f32) -> usize {
        if y < 0.0 {
            return 0;
        }
        if y >= self.height {
            return self.text.len();
        }
        let line = &self.paragraphs[self.paragraphs.partition_point(|p| p.top + p.height <= y)];
        self.shape(text, line);
        let start = line.start;
        let hit = text.hit(line.key, x, y - line.top).min(line.end - start);
        self.text.floor_char_boundary(start + hit)
    }

    fn paragraph(&self, position: usize) -> &Paragraph {
        let after = self.paragraphs.partition_point(|p| p.start <= position);
        &self.paragraphs[after.saturating_sub(1)]
    }

    fn caret(&self, text: &mut Text, position: usize, row: Option<f32>) -> Rect {
        let line = self.paragraph(position);
        self.shape(text, line);
        let position = position.min(line.end) - line.start;
        let r = row
            .and_then(|y| text.caret_on_row(line.key, position, y - line.top))
            .unwrap_or_else(|| text.caret(line.key, position));
        Rect::new(r.x, line.top + r.y, 0.0, self.styles[line.face].line_height)
    }
}

/// `caret` is where the focused area's caret is: the next letter reshapes that paragraph in place.
fn reflow(
    ui: &mut Ui,
    layout: &mut Rc<Layout>,
    value: &str,
    inset: InsetText,
    additional: &str,
    width: f32,
    styles: [Style; 2],
    caret: Option<usize>,
) {
    if !layout.reuse(value, inset, additional, width, styles, ui.text_mut()) {
        // The last frame's drawing still holds its layout: the one from before it is free again.
        if Rc::get_mut(layout).is_none() {
            let mut spare = ui.prose_spare.take().unwrap_or_default();
            if Rc::get_mut(&mut spare).is_none() {
                spare = Rc::default();
            }
            ui.prose_spare = Some(std::mem::replace(layout, spare));
        }
        if let Some(layout) = Rc::get_mut(layout) {
            layout.reflow(value, inset, additional, width, styles, ui.text_mut(), caret);
        }
    }
    if let Some(caret) = caret {
        ui.text_mut().rekey_edited(layout.paragraph(caret).key);
    }
}

fn line_of(edit: &TextEdit, at: usize) -> (usize, usize) {
    let end = line_end(&edit.text, at);
    (
        line_start(&edit.text, at),
        end + usize::from(end < edit.text.len()),
    )
}

fn hint_at(hint: Option<(usize, f32)>, caret: usize) -> Option<f32> {
    hint.filter(|(byte, _)| *byte == caret).map(|(_, y)| y)
}

impl Ui {
    pub fn prose_text_area(
        &mut self,
        label: &str,
        value: &str,
        place: Node,
        o: &ProseArea<'_>,
    ) -> (Option<&str>, [usize; 2], Rect, bool) {
        let styles = o.styles;
        let pad = place.padding;
        let flags = place.flags
            | Flags::CLICKABLE
            | Flags::FOCUSABLE
            | Flags::BLOCKING
            | Flags::SCROLL
            | Flags::CLIP;
        let area = self.node_ref(
            label,
            &Node {
                flags,
                padding: Edges::ZERO,
                scroll_step: styles[0].line_height,
                ..place
            },
        );
        self.input_box = Some(area);
        let key = area.box_key;
        let previous = self.rect(&area);
        let w = match place.w {
            Size::Px(w) => w,
            _ => previous.w,
        };
        let h = match place.h {
            Size::Px(h) => h,
            _ => previous.h,
        };
        let width = (w - pad.l - pad.r).min(o.measure).max(1.0);
        match o.focus {
            Some(true)
                if !self
                    .frame_events()
                    .iter()
                    .any(|e| matches!(e, Event::FocusLost)) =>
            {
                self.focus_box(&area)
            }
            Some(false) if self.focused(&area) => self.unfocus(),
            _ => {}
        }
        let focused = self.focused(&area);
        let signal = self.signal(&area);
        if signal.hovered {
            self.request_cursor(Cursor::Text);
        }
        let cache = self.prose_state(&area);
        let supplied = o.selection.or(cache.selection).unwrap_or([value.len(); 2]);
        let externally_moved =
            o.selection.is_some() && cache.selection.is_some_and(|last| last != supplied);
        let mut row_hint = cache.row_hint;
        let [anchor, caret] = supplied.map(|byte| value.floor_char_boundary(byte.min(value.len())));
        let mut edit = if focused {
            let buffer = std::mem::take(&mut self.edit_work);
            self.load_text_edit_into(key, value, buffer)
        } else {
            TextEdit {
                text: String::new(),
                anchor,
                caret,
            }
        };
        let mut reveal = externally_moved || focused && (w != previous.w || h != previous.h);
        if o.selection.is_some()
            && self.a11y_select_of(key).is_none()
            && (edit.anchor, edit.caret) != (anchor, caret)
        {
            edit.anchor = anchor;
            edit.caret = caret;
            self.edit_column = -1.0;
            self.end_group_on_move(&edit);
            row_hint = None;
            reveal = true;
        }
        // A newly focused area reveals its selection. A warm stationary caret lets the wheel and trackpad move freely.
        reveal |= focused && self.state(&area, 0) == 0 || self.a11y_select_of(key).is_some();
        self.set_state(&area, i64::from(focused));
        let start = (edit.anchor, edit.caret);
        let (inset, additional) = o.preview.as_ref().map_or((InsetText::default(), ""), |p| {
            (
                InsetText {
                    start: p.at,
                    end: p.at,
                    len: p.text.len(),
                },
                p.text,
            )
        });
        let cache = self.prose_state(&area);
        let mut layout = cache.layout.take().unwrap_or_default();
        // Grow widths resolve during layout, so the settling build already sees the
        // new width in previous.w. Compare against what the document used to wrap.
        if layout.width != width {
            row_hint = None;
            reveal |= focused;
        }
        // Fit normally follows the document. A stretched or constrained area instead
        // uses the last arranged height, with expect below checking both predictions.
        let fit = |height: f32| (height + pad.t + pad.b).min(place.max_h).max(place.min_h);
        let follows_text = matches!(place.h, Size::Fit)
            && (layout.paragraphs.is_empty() || previous.h == fit(layout.height));
        if cache.marks.as_slice() != o.marks {
            let marks = Rc::make_mut(&mut cache.marks);
            marks.clear();
            marks.extend_from_slice(o.marks);
        }
        let marks = Rc::clone(&cache.marks);
        let mut submitted = false;
        let mut offset = self.scroll_offset(&area);
        if focused {
            let display_offset = self.scroll_position(&area);
            let pressed = signal.pressed && signal.button == Some(MouseButton::LeftButton);
            let dragging = signal.button == Some(MouseButton::LeftButton)
                && (signal.dragging || signal.held && signal.pointer != signal.press_point);
            if !o.menu_input && (pressed || dragging) {
                reflow(self, &mut layout, value, inset, additional, width, styles, None);
                let (x, y) = if pressed {
                    signal.press_point
                } else {
                    signal.pointer
                };
                let local_y = y - previous.y;
                if dragging && !(0.0..h).contains(&local_y) {
                    let delta = local_y - local_y.clamp(0.0, h);
                    offset += delta.clamp(-48.0, 48.0);
                    if signal.held {
                        self.repaint_after(1.0 / 60.0);
                    }
                }
                let y = local_y.clamp(0.0, h) + display_offset - pad.t;
                let hit = layout.hit(self.text_mut(), x - previous.x - pad.l, y);
                let at = inset.live(hit);
                self.edit_column = -1.0;
                if pressed {
                    self.press_select(
                        &mut edit,
                        self.press_mods(&area).0,
                        signal.clicks,
                        &line_of,
                        at,
                    );
                } else {
                    self.drag_select(&mut edit, &line_of, at);
                }
                row_hint = (hit == inset.displayed(edit.caret)).then_some((edit.caret, y));
                reveal = true;
            }
            self.with_key_events(&area, &mut |ui, keys| {
                let keys = if o.menu_input { &[] } else { keys };
                for (event, mods) in keys {
                    let command = ui.command_modifiers(mods);
                    let shift = mods.contains(&Key::Shift);
                    let (a, b) = text_selection(&edit);
                    let room = o.max_bytes.saturating_sub(edit.text.len() - (b - a));
                    match event {
                        Event::KeyPressed(Key::Enter) if command => {
                            submitted = true;
                        }
                        Event::KeyPressed(Key::Enter) => {
                            if room >= 1 {
                                ui.edit_replacement(&mut edit, a, b, "\n", None);
                            }
                            ui.edit_column = -1.0;
                        }
                        Event::KeyPressed(k @ (Key::ArrowUp | Key::ArrowDown)) if command => {
                            let at = if *k == Key::ArrowUp {
                                0
                            } else {
                                edit.text.len()
                            };
                            move_caret(&mut edit, at, shift);
                            ui.edit_column = -1.0;
                        }
                        Event::KeyPressed(k @ (Key::ArrowUp | Key::ArrowDown)) => {
                            let (inset, additional) = if edit.text == value {
                                (inset, additional)
                            } else {
                                (InsetText::default(), "")
                            };
                            reflow(
                                ui,
                                &mut layout,
                                &edit.text,
                                inset,
                                additional,
                                width,
                                styles,
                                Some(inset.displayed(edit.caret)),
                            );
                            let caret = layout.caret(
                                ui.text_mut(),
                                inset.displayed(edit.caret),
                                hint_at(row_hint, edit.caret),
                            );
                            if ui.edit_column < 0.0 {
                                ui.edit_column = caret.x;
                            }
                            let y = if *k == Key::ArrowUp {
                                caret.y - 0.5
                            } else {
                                caret.y + caret.h + 0.5
                            };
                            let column = ui.edit_column;
                            let at = inset.live(layout.hit(ui.text_mut(), column, y));
                            move_caret(&mut edit, at, shift);
                            row_hint = Some((edit.caret, y));
                        }
                        Event::KeyPressed(k @ (Key::PageUp | Key::PageDown)) => {
                            let page = (h - styles[0].line_height).max(styles[0].line_height);
                            offset += if *k == Key::PageUp { -page } else { page };
                        }
                        Event::KeyPressed(Key::Home | Key::End) if command => {
                            let at = if matches!(event, Event::KeyPressed(Key::Home)) {
                                0
                            } else {
                                edit.text.len()
                            };
                            move_caret(&mut edit, at, shift);
                            ui.edit_column = -1.0;
                        }
                        Event::KeyReleased(_)
                        | Event::KeyPressed(Key::Meta | Key::Alt | Key::Ctrl | Key::Shift) => {}
                        _ => {
                            ui.edit_text_event(true, &mut edit, &|t| t.len() <= room, mods, event);
                            if !matches!(event, Event::TextEditing { .. }) {
                                ui.edit_column = -1.0;
                                row_hint = None;
                            }
                        }
                    }
                }
            });
            if let Some(text) = o.replacement {
                let (a, b) = text_selection(&edit);
                if edit.text.len() - (b - a) + text.len() <= o.max_bytes {
                    self.clear_composition();
                    self.edit_replacement(&mut edit, a, b, text, None);
                    self.edit_column = -1.0;
                    row_hint = None;
                }
            } else if let Some(letter) = o.command {
                let command = if self.platform() == input::Platform::Apple {
                    Key::Meta
                } else {
                    Key::Ctrl
                };
                self.edit_text_event(
                    true,
                    &mut edit,
                    &|_| true,
                    &[command],
                    &Event::KeyPressed(Key::KeyChar(letter)),
                );
            }
            self.end_group_on_move(&edit);
            self.save_text_edit(&edit);
        }
        let changed = focused && edit.text != value;
        let value = if changed { edit.text.as_str() } else { value };
        let composition = if focused { self.composition() } else { "" };
        let composing = !composition.is_empty();
        let (mut caret_byte, mut marked, mut preview) = (edit.caret, 0..0, None);
        let mut overlay = inset;
        if composing {
            let (start, end) = text_selection(&edit);
            let byte = |index: i64| {
                composition
                    .char_indices()
                    .nth(index as usize)
                    .map_or(composition.len(), |(byte, _)| byte)
            };
            let (first, length) = self.marked_selection();
            caret_byte = start + byte(first.saturating_add(length));
            marked = start + byte(first)..caret_byte;
            overlay = InsetText {
                start,
                end,
                len: composition.len(),
            };
            let composed = self.take_composition();
            reflow(self, &mut layout, value, overlay, &composed, width, styles, Some(caret_byte));
            self.restore_composition(composed);
            reveal |= self
                .frame_events()
                .iter()
                .any(|e| matches!(e, Event::TextEditing { .. }));
        } else if changed {
            overlay = InsetText::default();
            reflow(self, &mut layout, value, overlay, "", width, styles, Some(caret_byte));
        } else {
            caret_byte = overlay.displayed(edit.caret);
            preview = o.preview.as_ref().map(|p| (p.background, p.strike));
            let caret = focused.then_some(caret_byte);
            reflow(self, &mut layout, value, inset, additional, width, styles, caret);
        }
        let row = if changed || composing {
            None
        } else {
            hint_at(row_hint, edit.caret)
        };
        let caret_rect = layout.caret(self.text_mut(), caret_byte, row);
        let extent = layout.height + pad.t + pad.b;
        let h = if follows_text { fit(layout.height) } else { h };
        if !matches!(place.w, Size::Px(_)) || !matches!(place.h, Size::Px(_)) {
            self.expect(area.box_slot, w, h);
        }
        if reveal || changed || start != (edit.anchor, edit.caret) {
            let y = caret_rect.y + pad.t;
            if y < offset {
                offset = y;
            } else if y + caret_rect.h > offset + h {
                offset = y + caret_rect.h - h;
            }
        }
        offset = offset.clamp(0.0, (extent - h).max(0.0));
        if offset != self.scroll_offset(&area) {
            self.set_scroll_offset(&area, offset);
        }
        let offset = self.scroll_position(&area);
        let saved = self.enter(&area);
        self.node_keyed(int_key(key, 1), Node::DEFAULT.w_px(1.0).h_px(extent));
        self.leave(saved);
        self.set_role(
            &area,
            Role::TextArea,
            crate::a11y::state::EDITABLE | crate::a11y::state::MULTILINE,
        );
        let accessible = &value[..value.floor_char_boundary(64 << 10)];
        let chars = |byte: usize| accessible[..byte.min(accessible.len())].chars().count() as u32;
        self.a11y_value(&area, accessible, (chars(edit.anchor), chars(edit.caret)));
        let cache = self.prose_state(&area);
        cache.layout = Some(Rc::clone(&layout));
        cache.selection = Some([edit.anchor, edit.caret]);
        cache.row_hint = row_hint;
        let placeholder = self.stage_edit_paint(o.placeholder);
        let caret = Rect::new(
            pad.l + caret_rect.x,
            pad.t + caret_rect.y - offset,
            1.0,
            caret_rect.h,
        );
        let drawing = Drawing {
            layout,
            marks,
            preview,
            marked,
            inks: o.inks,
            selection_inks: o.selection_inks,
            caret_ink: o.caret_ink,
            placeholder,
            placeholder_ink: o.placeholder_ink,
            focused,
            caret,
            changed,
            composing,
            selection: overlay.ranges(edit.anchor.min(edit.caret)..edit.anchor.max(edit.caret)),
            x: pad.l,
            y: pad.t - offset,
        };
        self.canvas(&area, move |paint, rect| drawing.paint(paint, rect));
        let selection = [edit.anchor, edit.caret];
        if changed {
            std::mem::swap(&mut self.returned, &mut edit.text);
        }
        if focused {
            self.edit_work = edit.text;
        }
        (
            changed.then_some(self.returned.as_str()),
            selection,
            caret,
            submitted,
        )
    }
}

struct Drawing {
    layout: Rc<Layout>,
    marks: Rc<Vec<PxuiProseMark>>,
    preview: Option<(Rgba, Rgba)>,
    marked: Range<usize>,
    inks: [Rgba; 2],
    selection_inks: [Rgba; 3],
    caret_ink: Rgba,
    placeholder: Range<usize>,
    placeholder_ink: Rgba,
    focused: bool,
    caret: Rect,
    changed: bool,
    composing: bool,
    selection: [Range<usize>; 2],
    x: f32,
    y: f32,
}

fn decorations(
    text: &Text,
    line: &Paragraph,
    range: &Range<usize>,
    x: f32,
    y: f32,
    f: &mut dyn FnMut(Rect),
) {
    let (a, b) = (range.start.max(line.start), range.end.min(line.end));
    if a < b {
        text.selection(line.key, a - line.start, b - line.start, &mut |r| {
            f(Rect::new(x + r.x, y + r.y, r.w, r.h))
        });
    }
    if line.newline && range.contains(&line.end) {
        let r = text.caret(line.key, line.end - line.start);
        f(Rect::new(x + r.x, y + r.y, 4.0, r.h));
    }
}

impl Drawing {
    fn paint(&self, paint: &mut Paint, bounds: Rect) {
        let clip = paint.clip_rect;
        paint.clip_rect = clip.intersect(bounds);
        let x = bounds.x + self.x;
        let y = bounds.y + self.y;
        let doc = &self.layout;
        let first = doc
            .paragraphs
            .partition_point(|p| y + p.top + p.height <= paint.clip_rect.y);
        for line in &doc.paragraphs[first..] {
            let y = y + line.top;
            if y >= paint.clip_rect.y + paint.clip_rect.h {
                break;
            }
            doc.shape(&mut paint.text, line);
            if !self.changed && !self.composing {
                for mark in self.marks.iter() {
                    for range in doc.inset.ranges(mark.start as usize..mark.end as usize) {
                        Self::highlight(
                            paint,
                            line,
                            &range,
                            (x, y),
                            (mark.background, Rgba::CLEAR),
                            false,
                        );
                    }
                }
                if let Some((background, _)) = self.preview {
                    let range = doc.inset.start..doc.inset.start + doc.inset.len;
                    Self::highlight(
                        paint,
                        line,
                        &range,
                        (x, y),
                        (background, Rgba::CLEAR),
                        false,
                    );
                }
            }
            let ink = self.inks[line.face];
            paint.text_laid(
                (x, y),
                line.metrics.baseline,
                Some(ink),
                line.key,
                line.metrics,
                1.0,
                false,
            );
            if !self.changed && !self.composing {
                for mark in self.marks.iter().filter(|m| m.strike != Rgba::CLEAR) {
                    for range in doc.inset.ranges(mark.start as usize..mark.end as usize) {
                        Self::highlight(
                            paint,
                            line,
                            &range,
                            (x, y),
                            (Rgba::CLEAR, mark.strike),
                            false,
                        );
                    }
                }
                if let Some((_, strike)) = self.preview {
                    let range = doc.inset.start..doc.inset.start + doc.inset.len;
                    Self::highlight(paint, line, &range, (x, y), (Rgba::CLEAR, strike), false);
                }
            }
            let [selection, inactive, selected_ink] = self.selection_inks;
            let (background, foreground) = if self.focused {
                (selection, selected_ink)
            } else {
                (inactive, ink)
            };
            for range in self.selection.iter().chain(std::iter::once(&self.marked)) {
                // Collect visible rectangles only, then repaint the glyph mask through each selection clip.
                let mut strips = std::mem::take(&mut paint.prose_strips);
                decorations(&paint.text, line, range, x, y, &mut |r| {
                    let r = paint.clip_rect.intersect(r);
                    if r.w > 0.0 && r.h > 0.0 {
                        strips.push(r);
                    }
                });
                for r in strips.drain(..) {
                    paint.fill(r.x, r.y, r.w, r.h, background);
                    let before = paint.clip_rect;
                    paint.clip_rect = r;
                    paint.text_laid(
                        (x, y),
                        line.metrics.baseline,
                        Some(foreground),
                        line.key,
                        line.metrics,
                        1.0,
                        false,
                    );
                    paint.clip_rect = before;
                }
                paint.prose_strips = strips;
            }
            if self.composing {
                let range = doc.inset.start..doc.inset.start + doc.inset.len;
                Self::highlight(
                    paint,
                    line,
                    &range,
                    (x, y),
                    (Rgba::CLEAR, self.caret_ink),
                    true,
                );
            }
        }
        if doc.text.is_empty() && !self.placeholder.is_empty() {
            // Borrowing the arena while shaping would alias the painter, so draw via the underlying text cache.
            let text = &paint.edit_text[self.placeholder.clone()];
            let style = &doc.styles[1];
            let key = content_key(style, doc.width, text, &[]);
            let metrics = paint.text.layout(key, text, style, doc.width);
            paint.text_laid(
                (x, y),
                metrics.baseline,
                Some(self.placeholder_ink),
                key,
                metrics,
                1.0,
                false,
            );
        }
        if self.focused {
            let x = bounds.x + self.caret.x;
            let y = bounds.y + self.caret.y;
            paint.input_region(
                0.0,
                x.clamp(bounds.x, bounds.x + bounds.w),
                y.clamp(bounds.y, (bounds.y + bounds.h - self.caret.h).max(bounds.y)),
                1.0,
                self.caret.h,
            );
            if self.composing || self.selection.iter().all(Range::is_empty) {
                paint.fill(
                    x.round(),
                    y + 2.0,
                    2.0,
                    (self.caret.h - 4.0).max(1.0),
                    self.caret_ink,
                );
            }
        }
        paint.clip_rect = clip;
    }

    fn highlight(
        paint: &mut Paint,
        line: &Paragraph,
        range: &Range<usize>,
        (x, y): (f32, f32),
        (background, strike): (Rgba, Rgba),
        underline: bool,
    ) {
        let background = paint.resolve_color(background);
        let strike = paint.resolve_color(strike);
        let mut strips = std::mem::take(&mut paint.prose_strips);
        decorations(&paint.text, line, range, x, y, &mut |r| {
            if r.y + r.h > paint.clip_rect.y && r.y < paint.clip_rect.y + paint.clip_rect.h {
                strips.push(r);
            }
        });
        for r in strips.drain(..) {
            if background != Rgba::CLEAR {
                paint.fill(r.x, r.y, r.w, r.h, background);
            }
            if strike != Rgba::CLEAR {
                let top = if underline { r.h - 2.0 } else { r.h * 0.53 };
                paint.fill(r.x, r.y + top, r.w, 2.0, strike);
            }
        }
        paint.prose_strips = strips;
    }
}
