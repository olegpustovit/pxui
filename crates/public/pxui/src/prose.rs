//! The proportional, wrapped mode of the multiline text area.
use crate::{Error, Key, Label, Node, Rect, Response, Rgba, TextStyle, Ui};

pub use pxui_types::ffi::PxuiProseMark as ProseMark;

/// The display-only text drawn inside a prose document, for example a deletion preview.
#[derive(Clone, Copy, Debug)]
pub struct ProsePreview<'a> {
    /// A UTF-8 byte boundary before which the preview is drawn.
    pub at: usize,
    /// The text shown, omitted from edits, selection, clipboard and accessibility.
    pub text: &'a str,
    /// The background of the preview.
    pub background: Rgba,
    /// The strike-through of the preview, or transparent.
    pub strike: Rgba,
}

/// A command invoked by the application's edit menu.
#[derive(Clone, Copy, Debug)]
pub enum ProseCommand {
    /// Select the document.
    SelectAll = 97,
    /// Copy the selection.
    Copy = 99,
    /// Ask the host for a paste event.
    Paste = 118,
    /// Copy and remove the selection.
    Cut = 120,
}

/// Appearance and optional host control of a prose text area, with borrowed text and ranges.
#[derive(Clone, Copy, Debug)]
pub struct ProseArea<'a> {
    /// The proportional text style, with unset fields inherited from the theme's label.
    pub body: Label,
    /// The style of the first logical line, including all its wraps. None uses the body style.
    pub heading: Option<Label>,
    /// The accessible name of the editor.
    pub name: &'a str,
    /// The single prompt shown in an empty document.
    pub placeholder: &'a str,
    /// The prompt's colour, or transparent for the theme's hint ink.
    pub placeholder_ink: Rgba,
    /// Maximum line measure in points; zero uses all the width inside the padding.
    pub measure: f32,
    /// The maximum UTF-8 bytes allowed after an edit; zero uses the library limit.
    pub max_bytes: u32,
    /// An optional controlled selection (anchor and caret as UTF-8 byte boundaries).
    pub selection: Option<[usize; 2]>,
    /// The host's desired focus when it owns window-level keyboard routing.
    pub focus: Option<bool>,
    /// Whether a host context menu consumed this frame's edit-area pointer and keyboard input.
    pub menu_input: bool,
    /// A one-shot command from a host context menu, applied while the area is focused.
    pub command: Option<ProseCommand>,
    /// Up to 256 painted ranges of the live document.
    pub marks: &'a [ProseMark],
    /// A visual-only inline insertion shown until the host removes it or the user edits.
    pub preview: Option<ProsePreview<'a>>,
    /// Active selection fill, inactive selection fill and active selection text. Transparent entries use theme defaults.
    pub selection_inks: [Rgba; 3],
    /// The caret colour, or transparent for the theme's caret.
    pub caret_ink: Rgba,
}

impl<'a> ProseArea<'a> {
    /// A plain, unnamed prose area styled by the current theme.
    pub const DEFAULT: ProseArea<'a> = ProseArea {
        body: Label::BODY,
        heading: None,
        name: "",
        placeholder: "",
        placeholder_ink: Rgba::CLEAR,
        measure: 0.0,
        max_bytes: 0,
        selection: None,
        focus: None,
        menu_input: false,
        command: None,
        marks: &[],
        preview: None,
        selection_inks: [Rgba::CLEAR; 3],
        caret_ink: Rgba::CLEAR,
    };
}

/// The edited value and selection of a prose text area.
#[derive(Clone, Copy, Debug)]
pub struct ProseAreaResponse<'a> {
    /// The area's handle and interaction state.
    pub response: Response,
    /// The edited value (valid until the next call on the Ui), when it changed this frame.
    pub changed: Option<&'a str>,
    /// Anchor and caret as byte offsets in the resulting document, preserving selection direction.
    pub selection: [usize; 2],
    /// The caret in points relative to the area's origin, already adjusted for scrolling.
    /// Add the origin of `ui.rect(&response.handle)` for a popup in window points.
    /// During a build that origin comes from the previous layout.
    pub caret: Rect,
    /// Command-Enter was pressed (Ctrl-Enter where the platform is not Apple's).
    pub submitted: bool,
}

impl Ui {
    /// Resolves the paragraph style from a prose area's body or heading label for a worker's
    /// `Text::prepare`. Prepare each displayed paragraph separately, with the first using the heading
    /// if set. Use the area's width minus horizontal padding, capped by its positive measure
    /// and floored at one point. Install the records between frames.
    /// Very long paragraphs split at the editor's internal size limit and may shape on the UI.
    /// Allocates: never.
    /// Identity: resolves a style without creating a node.
    /// Panics: when the label does not resolve or the UI has failed.
    ///
    /// ```
    /// let mut ui = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    /// let style = ui.resolve_prose(&pxui::ProseArea::DEFAULT.body);
    /// let mut worker = ui.text_service().fork().unwrap();
    /// let prepared = worker.prepare("A wrapped paragraph", &style, 120.0, &[]).unwrap();
    /// assert!(ui.text_service().install(prepared).is_ok());
    /// ```
    #[track_caller]
    pub fn resolve_prose(&self, label: &Label) -> TextStyle {
        let resolved = self.resolve(label);
        TextStyle(resolved.0.for_prose(), resolved.1)
    }

    /// Builds the prose mode of the multiline text area, with word wrap and vertical scrolling.
    ///
    /// The container's padding insets the text and scrolls with it. Pass the edited value back on
    /// the next frame to accept it. Controlled selections and marks address the input value.
    /// A column with Fit height grows with wrapped lines up to `max_h`, then scrolls.
    /// Tab moves focus by default. Give the node `Flags::KEEP_TAB` to leave Tab to
    /// the app without inserting text. Command-Enter (Ctrl-Enter elsewhere) submits without adding a newline.
    /// Check `ui.key_pressed` first and set `menu_input` to suppress the
    /// editor's pointer and keyboard handling for a frame when a popup handles the input.
    /// Invalid geometry, UTF-8 offsets and styles return an error.
    /// Allocates: on first use, shaping cache misses, edits, and growth of retained text and draw buffers.
    /// Identity: the key is unique under the current parent, independently of the value and name.
    /// Panics: when a string key exceeds 256 bytes.
    ///
    /// ```
    /// pxui::doc::frames(2, &mut |ui| {
    ///     let area = ui.text_area_prose("draft", "Hello", pxui::Node::column().w_px(200.0).h_px(120.0), &pxui::ProseArea::DEFAULT).unwrap();
    ///     assert_eq!(area.changed, None);
    /// });
    /// ```
    #[inline]
    pub fn text_area_prose<K: Into<Key>>(
        &mut self,
        key: K,
        value: &str,
        node: Node,
        prose: &ProseArea<'_>,
    ) -> Result<ProseAreaResponse<'_>, Error> {
        self.text_area_prose_keyed(key.into(), value, &node, prose, None)
    }

    /// Builds a prose area and replaces its focused selection as a single undo step.
    ///
    /// An empty selection inserts at the caret. Empty replacement text deletes the selection.
    /// The edit follows routed input, clears marked text and leaves the caret after the insertion.
    /// It is skipped without focus or if the result exceeds the area's byte limit. Set focus to
    /// `Some(true)` to resume editing after a toolbar press. Leave `command`
    /// unset. Invalid options and more than 16 MiB of value, preview and replacement together
    /// return an error. Issue the edit once, even if layout builds again in the same frame.
    /// Allocates: on first use, shaping cache misses, edits and growth of retained buffers.
    /// Identity: uses the same key under the same parent as `text_area_prose`.
    /// Panics: when a string key exceeds 256 bytes.
    ///
    /// ```
    /// use pxui::{Node, ProseArea};
    /// let mut insert = Some("world");
    /// let mut draft = String::from("Hello ");
    /// pxui::doc::frames(2, &mut |ui| {
    ///     let area = ProseArea { focus: Some(true), ..ProseArea::DEFAULT };
    ///     let node = Node::column().w_px(180.0).max_h(120.0);
    ///     let result = match insert.take() {
    ///         Some(text) => ui.text_area_prose_replace("draft", &draft, node, &area, text),
    ///         None => ui.text_area_prose("draft", &draft, node, &area),
    ///     }.unwrap();
    ///     if let Some(text) = result.changed { draft = text.to_owned(); }
    /// });
    /// assert_eq!(draft, "Hello world");
    /// ```
    #[inline]
    pub fn text_area_prose_replace<K: Into<Key>>(
        &mut self,
        key: K,
        value: &str,
        node: Node,
        prose: &ProseArea<'_>,
        replacement: &str,
    ) -> Result<ProseAreaResponse<'_>, Error> {
        self.text_area_prose_keyed(key.into(), value, &node, prose, Some(replacement))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Event, FrameIn, Handle, KeyCode, Role, UiDesc};

    #[test]
    fn prepared_heading_and_body_are_used_by_prose() {
        let mut ui = Ui::new(&UiDesc::DEFAULT).unwrap();
        let head = "A heading with enough words to wrap";
        let body = "A body with its own size and default prose line height";
        let text = format!("{head}\n{body}");
        let options = ProseArea {
            body: Label::BODY.size(14.0),
            heading: Some(Label::BODY.size(20.0).lines(1).ellipsis()),
            measure: 112.0,
            ..ProseArea::DEFAULT
        };
        let style = [ui.resolve_prose(&options.heading.unwrap()), ui.resolve_prose(&options.body)];
        assert_eq!(style[1].line_height(), 21.0);
        let mut worker = ui.text_service().fork().unwrap();
        let [head, body] = std::thread::spawn(move || {
            [
                worker.prepare(head, &style[0], 112.0, &[]).unwrap(),
                worker.prepare(body, &style[1], 112.0, &[]).unwrap(),
            ]
        }).join().unwrap();
        assert!(head.metrics().height > style[0].line_height());
        for paragraph in [head, body] {
            ui.text_service().install(paragraph).unwrap_or_else(|_| panic!("install failed"));
        }
        let before = ui.text_layout_count();
        ui.frame(&FrameIn::new(240.0, 240.0), &mut |ui| {
            ui.text_area_prose("draft", &text, Node::column().w_px(240.0).h_px(240.0), &options).unwrap();
        }).unwrap();
        assert_eq!(ui.text_layout_count(), before);
    }

    #[test]
    fn prose_wraps_at_the_measure_and_keeps_trackpad_motion() {
        let mut ui = Ui::new(&UiDesc::DEFAULT).unwrap();
        let font = ui
            .text_service()
            .add_static_font(include_bytes!("../../../../assets/fonts/Inter-Regular.ttf"))
            .unwrap() as u16;
        let value = "Wide words can wrap at the measure before the edge of the editor. ".repeat(12);
        let style = ProseArea {
            body: Label::BODY.font(font).size(15.0).line_height(24.0),
            heading: Some(Label::BODY.font(font).size(20.0).line_height(28.0)),
            measure: 112.0,
            selection: Some([0, 0]),
            focus: Some(true),
            ..ProseArea::DEFAULT
        };
        let handle = std::cell::Cell::new(Handle::default());
        let mut build = |ui: &mut Ui| {
            let response = ui
                .text_area_prose(
                    "prose",
                    &value,
                    Node::column().w_px(240.0).h_px(100.0),
                    &style,
                )
                .unwrap();
            assert_eq!(response.caret.h, 28.0);
            handle.set(response.response.handle);
        };
        let frame = FrameIn::new(240.0, 100.0);
        ui.frame(&frame, &mut build).unwrap();
        let pointer = Event::pointer(Event::POINTER_MOVED, 0, 12.0, 12.0);
        let trackpad = |code, y, value| {
            let mut event = Event::pointer(Event::TRACKPAD_SCROLLED, code, 0.0, y);
            event.value = value;
            event
        };
        ui.frame(
            &frame
                .time(0.1)
                .events(&[pointer, trackpad(0, 0.0, 0.1), trackpad(1, 120.0, 0.11)]),
            &mut build,
        )
        .unwrap();
        let stretched = ui.scroll(&handle.get());
        assert_eq!(stretched.settled, 0.0);
        assert!(
            stretched.painted < 0.0,
            "an upward drag at the top stretches the pane"
        );
        ui.frame(
            &frame.time(0.2).events(&[trackpad(2, 0.0, 0.2)]),
            &mut build,
        )
        .unwrap();
        ui.frame(&frame.time(1.0), &mut build).unwrap();
        assert_eq!(ui.scroll(&handle.get()).painted, 0.0);
        ui.frame(
            &frame.time(1.1).events(&[
                trackpad(0, 0.0, 1.1),
                trackpad(1, -64.0, 1.11),
                trackpad(2, 0.0, 1.12),
            ]),
            &mut build,
        )
        .unwrap();
        let released = ui.scroll(&handle.get()).settled;
        assert!(
            released > 0.0,
            "the measure made the document taller than the viewport"
        );
        ui.frame(
            &frame.time(1.2).events(&[trackpad(3, -18.0, 1.2)]),
            &mut build,
        )
        .unwrap();
        assert!(
            ui.scroll(&handle.get()).settled > released,
            "trackpad momentum keeps moving the editor"
        );
    }

    #[test]
    fn prose_edits_live_text_with_copy_ime_undo_and_warm_selection() {
        mem_sys::set_peer(crate::library_counter);
        let mut ui = Ui::new(&UiDesc::DEFAULT).unwrap();
        ui.set_a11y(true);
        let mut value = String::from("Title\nNew café\nBody");
        let mut selection = [15, 6];
        let mut result = String::new();
        let mut frame = |ui: &mut Ui,
                         value: &str,
                         selection: &mut [usize; 2],
                         events: &[Event],
                         command,
                         warm: bool| {
            let style = ProseArea {
                name: "Draft",
                focus: Some(true),
                selection: Some(*selection),
                command,
                preview: Some(ProsePreview {
                    at: 6,
                    text: "Old text ",
                    background: Rgba::rgb(120, 25, 30),
                    strike: Rgba::WHITE,
                }),
                ..ProseArea::DEFAULT
            };
            if warm {
                mem_sys::local_reset();
            }
            ui.frame(&FrameIn::new(240.0, 120.0).events(events), &mut |ui| {
                let a = ui
                    .text_area_prose(
                        "draft",
                        value,
                        Node::column().w_px(240.0).h_px(120.0),
                        &style,
                    )
                    .unwrap();
                *selection = a.selection;
                if let Some(changed) = a.changed {
                    result.clear();
                    result.push_str(changed);
                }
            })
            .unwrap();
            if warm {
                assert_eq!(
                    mem_sys::local_alloc_count(),
                    0,
                    "warm prose layout, selection and marked text"
                );
            }
            if result.is_empty() {
                None
            } else {
                Some(std::mem::take(&mut result))
            }
        };
        assert_eq!(
            frame(
                &mut ui,
                &value,
                &mut selection,
                &[],
                Some(ProseCommand::Copy),
                false
            ),
            None
        );
        assert_eq!(ui.clipboard_request(), Some("New café"));
        let node = ui
            .a11y_nodes()
            .iter()
            .find(|node| node.is_role(Role::TextArea))
            .unwrap();
        assert_eq!(ui.a11y_name_of(node), "Draft");
        assert_eq!(ui.a11y_value_of(node), Some(value.as_str()));
        assert_eq!(node.selection, [14, 6]);
        let ime = crate::as_text("片");
        let mut marked = Event::pointer(Event::TEXT_EDITING, 0, 0.0, 1.0);
        marked.text = ime;
        assert_eq!(
            frame(&mut ui, &value, &mut selection, &[marked], None, false),
            None
        );
        assert_eq!(ui.output().platform.has_ime, 1);
        for tick in 0..28 {
            assert_eq!(
                frame(&mut ui, &value, &mut selection, &[], None, tick >= 20),
                None
            );
        }
        let mut commit = Event::new(Event::TEXT_INPUT);
        commit.text = ime;
        value = frame(&mut ui, &value, &mut selection, &[commit], None, false).unwrap();
        assert_eq!(value, "Title\n片\nBody");
        assert_eq!(selection, [9, 9]);
        let primary = if ui.platform() == crate::Platform::Apple {
            KeyCode::Meta
        } else {
            KeyCode::Ctrl
        };
        let undo = [
            Event::key(Event::KEY_PRESSED, primary.wire()),
            Event::key(Event::KEY_PRESSED, u32::from('z')),
        ];
        value = frame(&mut ui, &value, &mut selection, &undo, None, false).unwrap();
        assert_eq!(value, "Title\nNew café\nBody");
        assert_eq!(selection, [15, 6]);
    }

    #[test]
    fn prose_replace_undo_restores_direction_and_keeps_insertions_separate() {
        let mut ui = Ui::new(&UiDesc::DEFAULT).unwrap();
        let command = if ui.platform() == crate::Platform::Apple { KeyCode::Meta } else { KeyCode::Ctrl };
        let node = Node::column().w_px(160.0).h_px(80.0);
        let mut value = String::from("a片b");
        let mut selection = Some([4, 1]);
        let mut step = |replacement: Option<&str>, events: &[Event], focus| {
            crate::testing::frame(&mut ui, events, &mut |ui| {
                let options = ProseArea {
                    focus: Some(focus),
                    selection,
                    max_bytes: 6,
                    ..ProseArea::DEFAULT
                };
                let area = match replacement {
                    Some(text) => ui.text_area_prose_replace("p", &value, node, &options, text),
                    None => ui.text_area_prose("p", &value, node, &options),
                }
                .unwrap();
                if let Some(changed) = area.changed {
                    value = changed.to_owned();
                }
                selection = Some(area.selection);
            });
            (value.clone(), selection.unwrap())
        };
        let undo = [
            Event::key(Event::KEY_PRESSED, command.wire()),
            Event::key(Event::KEY_PRESSED, u32::from('z')),
            Event::key(Event::KEY_RELEASED, u32::from('z')),
            Event::key(Event::KEY_RELEASED, command.wire()),
        ];
        assert_eq!(step(Some("x"), &[], false), ("a片b".into(), [4, 1]));
        assert_eq!(step(Some("é"), &[], true), ("aéb".into(), [3, 3]));
        assert_eq!(step(Some("!"), &[], true), ("aé!b".into(), [4, 4]));
        assert_eq!(step(Some("!!"), &[], true), ("aé!b".into(), [4, 4]));
        assert_eq!(step(None, &undo, true), ("aéb".into(), [3, 3]));
        assert_eq!(step(None, &undo, true), ("a片b".into(), [4, 1]));
        assert_eq!(step(Some(""), &[], true), ("ab".into(), [1, 1]));
        assert_eq!(step(None, &undo, true), ("a片b".into(), [4, 1]));
    }

    #[test]
    fn prose_grows_to_limit_and_reveals_caret_on_edit() {
        let mut ui = Ui::new(&UiDesc::DEFAULT).unwrap();
        let node = Node::column().w_px(100.0).min_h(24.0).max_h(60.0);
        let options = ProseArea {
            focus: Some(true),
            body: Label::BODY.line_height(20.0),
            ..ProseArea::DEFAULT
        };
        let mut value = String::from("a");
        let mut step = |events: &[Event]| {
            let mut handle = Handle::default();
            let mut caret = Rect::default();
            let mut builds = 0;
            crate::testing::frame(&mut ui, events, &mut |ui| {
                builds += 1;
                let area = ui.text_area_prose("p", &value, node, &options).unwrap();
                handle = area.response.handle;
                caret = area.caret;
                if let Some(text) = area.changed {
                    value = text.to_owned();
                }
            });
            (
                ui.rect(&handle).h,
                caret.y,
                ui.scroll(&handle).settled,
                builds,
            )
        };
        let enter = [
            Event::key(Event::KEY_PRESSED, KeyCode::Enter.wire()),
            Event::key(Event::KEY_RELEASED, KeyCode::Enter.wire()),
        ];
        assert_eq!(step(&[]).0, 24.0);
        assert_eq!(step(&enter), (40.0, 20.0, 0.0, 1));
        assert_eq!(step(&enter), (60.0, 40.0, 0.0, 1));
        assert_eq!(step(&enter), (60.0, 40.0, 20.0, 1));
        let up = [Event::key(Event::KEY_PRESSED, KeyCode::ArrowUp.wire())];
        assert_eq!(step(&up), (60.0, 20.0, 20.0, 1));
    }

    #[test]
    fn prose_keeps_the_caret_in_view_when_its_column_narrows() {
        let mut ui = Ui::new(&UiDesc::DEFAULT).unwrap();
        let options = ProseArea {
            focus: Some(true),
            body: Label::BODY.line_height(20.0),
            ..ProseArea::DEFAULT
        };
        let text = "one two three four five six seven eight nine ten";
        let mut caret = Rect::default();
        for width in [600.0, 80.0] {
            ui.frame(&FrameIn::new(width, 120.0), &mut |ui| {
                let node = Node::column().max_h(40.0);
                let area = ui.text_area_prose("draft", text, node, &options).unwrap();
                caret = area.caret;
            })
            .unwrap();
            assert!((0.0..=20.0).contains(&caret.y));
        }
        assert_eq!(caret.y, 20.0);
    }

    #[test]
    fn prose_tab_and_submit_can_be_left_to_the_app() {
        use crate::{Flags, Mods};
        let mut ui = Ui::new(&UiDesc::DEFAULT).unwrap();
        let (command, held) = if ui.platform() == crate::Platform::Apple { (KeyCode::Meta, Mods::META) } else { (KeyCode::Ctrl, Mods::CTRL) };
        let mut step = |events: &[Event], flags, focus, intercept| {
            let mut result = (false, false, false);
            crate::testing::frame(&mut ui, events, &mut |ui| {
                let chord = ui.key_pressed(KeyCode::Enter, held);
                let options = ProseArea {
                    focus,
                    menu_input: intercept && chord,
                    ..ProseArea::DEFAULT
                };
                let node = Node::column().w_px(160.0).h_px(80.0).flags(flags);
                let area = ui.text_area_prose("p", "draft", node, &options).unwrap();
                assert_eq!(area.changed, None);
                result = (
                    area.response.focused,
                    area.submitted,
                    chord || ui.key_pressed(KeyCode::Tab, Mods::NONE),
                );
                ui.button("next", "Next", &crate::Button::DEFAULT);
            });
            result
        };
        let submit = [
            Event::key(Event::KEY_PRESSED, command.wire()),
            Event::key(Event::KEY_PRESSED, KeyCode::Enter.wire()),
            Event::key(Event::KEY_RELEASED, KeyCode::Enter.wire()),
            Event::key(Event::KEY_RELEASED, command.wire()),
        ];
        let tab = [
            Event::key(Event::KEY_PRESSED, KeyCode::Tab.wire()),
            Event::key(Event::KEY_RELEASED, KeyCode::Tab.wire()),
        ];
        step(&[], Flags::KEEP_TAB, Some(true), false);
        assert_eq!(
            step(&tab, Flags::KEEP_TAB, None, false),
            (true, false, true)
        );
        assert_eq!(
            step(&submit, Flags::KEEP_TAB, None, true),
            (true, false, true)
        );
        assert_eq!(step(&submit, Flags::NONE, None, false), (true, true, true));
        assert!(!step(&tab, Flags::NONE, None, false).0);
    }
}
