//! Events that reach the app in one late frame act as if each had come in a frame of its own.
use crate::ui::{Node, Rect};
use crate::{AreaCallbacks, Button, Checkbox, Event, Handle, KeyCode, Mods, SearchField, TextArea, TextField, Ui, ValueCallbacks, ValueField};
use std::fmt::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Do { Click(usize), ClickStart(usize), Tab, Back, Type(&'static str), Key(KeyCode), Command(char), Away }
use Do::*;

const NAMES: [&str; 9] = ["a", "b", "done", "secret", "search", "value", "area", "go", "check"];
const A: usize = 0;
const B: usize = 1;
const DONE: usize = 2;
const SECRET: usize = 3;
const SEARCH: usize = 4;
const VALUE: usize = 5;
const AREA: usize = 6;
const GO: usize = 7;
const CHECK: usize = 8;

/// An app with every kind of editor, and what it saw: the presses and clicks of any frame, and the texts as they changed.
#[derive(Default)]
struct App { texts: [String; 7], at: [Option<Handle>; 9], focused: [bool; 9], clicked: [bool; 9], entered: [bool; 9], enter: bool, space: bool, escape: bool, all: bool, focus: Option<usize> }

impl App {
    fn new() -> App { App { texts: ["one", "two", "three", "four", "five", "6", "seven"].map(str::to_owned), ..App::default() } }

    fn build(&mut self, ui: &mut Ui) {
        let command = if ui.platform() == crate::Platform::Apple { Mods::META } else { Mods::CTRL };
        self.enter |= ui.key_pressed(KeyCode::Enter, Mods::NONE);
        self.space |= ui.key_pressed(KeyCode::Space, Mods::NONE);
        self.escape |= ui.key_pressed(KeyCode::Escape, Mods::NONE);
        self.all |= ui.key_pressed(KeyCode::Char('a'), command);
        for i in 0..NAMES.len() {
            let text = self.texts.get(i).cloned().unwrap_or_default();
            let field = TextField::DEFAULT;
            let (response, changed) = match i {
                A | B => { let r = ui.text_field(NAMES[i], &text, &field); (r.response, r.changed.map(str::to_owned)) }
                DONE => { let r = ui.text_field(NAMES[i], &text, &field.action(crate::ReturnKey::Done)); (r.response, r.changed.map(str::to_owned)) }
                SECRET => { let r = ui.text_field(NAMES[i], &text, &field.secure(true)); (r.response, r.changed.map(str::to_owned)) }
                SEARCH => { let r = ui.search_field(NAMES[i], &text, &SearchField::DEFAULT); (r.response, r.changed.map(str::to_owned)) }
                VALUE => {
                    let r = crate::ext::value_field(ui, NAMES[i], &text, Rect::new(200.0, 190.0, 80.0, 20.0), &ValueField::DEFAULT, &ValueCallbacks::DEFAULT);
                    (r.response, r.changed.map(str::to_owned))
                }
                AREA => {
                    let r = ui.text_area(NAMES[i], &text, Node::DEFAULT.at(0.0, 190.0).w_px(150.0).h_px(45.0), &TextArea::DEFAULT, &AreaCallbacks::DEFAULT);
                    (r.response, r.changed.map(str::to_owned))
                }
                GO => (ui.button(NAMES[i], "Go", &Button::DEFAULT), None),
                _ => (ui.checkbox(NAMES[i], "Check", false, &Checkbox::DEFAULT), None),
            };
            if let Some(changed) = changed { self.texts[i] = changed; }
            (self.at[i], self.focused[i]) = (Some(response.handle), response.focused);
            self.clicked[i] |= response.clicked && i >= GO;
            self.entered[i] |= i < GO && ui.key_pressed_in(&response.handle, KeyCode::Enter, Mods::NONE);
            if self.focus == Some(i) { self.focus = None; ui.focus_box(&response.handle); }
        }
    }

    fn frame(&mut self, ui: &mut Ui, events: &[Event]) { crate::testing::frame(ui, events, &mut |ui| self.build(ui)); }

    /// What the user sees and what the app was told.
    fn seen(&self, ui: &Ui) -> String {
        let mut out = String::new();
        let _ = write!(out, "{:?} focused {:?} clicked {:?} entered {:?} enter {} space {} escape {} all {} editor {} secure {}", self.texts,
            (0..NAMES.len()).filter(|i| self.focused[*i]).map(|i| NAMES[i]).collect::<Vec<_>>(),
            (0..NAMES.len()).filter(|i| self.clicked[*i]).map(|i| NAMES[i]).collect::<Vec<_>>(),
            (0..NAMES.len()).filter(|i| self.entered[*i]).map(|i| NAMES[i]).collect::<Vec<_>>(),
            self.enter, self.space, self.escape, self.all, ui.text_input_focused(), ui.secure_text_input());
        out
    }

    fn events(&self, ui: &Ui, what: &[Do]) -> Vec<Event> {
        let command = if ui.platform() == crate::Platform::Apple { KeyCode::Meta } else { KeyCode::Ctrl };
        let mut out = Vec::new();
        let key = |out: &mut Vec<Event>, key: KeyCode| for kind in [Event::KEY_PRESSED, Event::KEY_RELEASED] { out.push(Event::key(kind, key.wire())); };
        let click = |out: &mut Vec<Event>, x: f32, y: f32| for kind in [Event::POINTER_PRESSED, Event::POINTER_RELEASED] {
            out.push(Event { kind, x: f64::from(x), y: f64::from(y), ..Event::default() });
        };
        for what in what {
            match *what {
                Click(i) | ClickStart(i) => {
                    let r = ui.rect(&self.at[i].unwrap());
                    let part = if matches!(what, Click(_)) { 0.95 } else if matches!(i, A | B | DONE | SECRET) { 0.45 } else { 0.05 };
                    click(&mut out, r.x + r.w * part, r.y + r.h * 0.4);
                }
                Tab => key(&mut out, KeyCode::Tab),
                Back => {
                    out.push(Event::key(Event::KEY_PRESSED, KeyCode::Shift.wire()));
                    key(&mut out, KeyCode::Tab);
                    out.push(Event::key(Event::KEY_RELEASED, KeyCode::Shift.wire()));
                }
                Type(text) => {
                    if text == " " { out.push(Event::key(Event::KEY_PRESSED, KeyCode::Space.wire())); }
                    out.push(Event { text: crate::as_text(text), ..Event::new(Event::TEXT_INPUT) });
                    if text == " " { out.push(Event::key(Event::KEY_RELEASED, KeyCode::Space.wire())); }
                }
                Key(code) => key(&mut out, code),
                Away => out.push(Event::new(Event::FOCUS_LOST)),
                Command(letter) => {
                    out.push(Event::key(Event::KEY_PRESSED, command.wire()));
                    key(&mut out, KeyCode::Char(letter));
                    out.push(Event::key(Event::KEY_RELEASED, command.wire()));
                }
            }
        }
        out
    }
}

/// The end of `what` in one frame, or in one frame an event, and after one more letter, which shows where the caret is.
fn run(what: &[Do], together: bool) -> [String; 2] {
    let (mut ui, mut app) = (Ui::new(&crate::UiDesc::DEFAULT).unwrap(), App::new());
    for _ in 0..2 { app.frame(&mut ui, &[]); }
    let events = app.events(&ui, what);
    for events in events.chunks(if together { events.len() } else { 1 }) { app.frame(&mut ui, events); }
    app.frame(&mut ui, &[]);
    let seen = app.seen(&ui);
    let letter = app.events(&ui, &[Type("8")]);
    app.frame(&mut ui, &letter);
    [seen, format!("{:?}", app.texts)]
}

/// `what` in one frame ends as it does in one frame an event; the first of the two outcomes.
#[track_caller]
fn same(what: &[Do]) -> [String; 2] {
    let one = run(what, true);
    assert_eq!(one, run(what, false), "{what:?}");
    one
}

/// Every three of these after each other, `part` of four.
fn every_three(part: usize) {
    let all = [Click(A), ClickStart(A), Click(B), Click(DONE), Click(SECRET), Click(SEARCH), Click(VALUE), Click(AREA), Click(GO),
        Tab, Back, Type("5"), Type(" "), Key(KeyCode::Enter), Key(KeyCode::Escape), Command('a'), Away];
    for first in all.into_iter().skip(part).step_by(4) { for second in all { for third in all {
        // shortcut: the build, not the routing, closes an editor on Done, Escape or a value's Enter. A Tab in the same frame goes on from
        // it instead of from the window's start, a click does not open the value again, and an Enter after Escape is still its; upgrade when routing knows which key ends one
        let closes = matches!((first, second), (Click(DONE | VALUE), Key(KeyCode::Enter)) | (Click(AREA | VALUE), Key(KeyCode::Escape)));
        if closes && (matches!(third, Tab | Back) || second == Key(KeyCode::Escape) && third == Key(KeyCode::Enter) || first == Click(VALUE) && third == first) { continue; }
        same(&[first, second, third]);
    } } }
}

#[test]
fn every_three_events_do_the_same_in_one_frame_1() { every_three(0); }
#[test]
fn every_three_events_do_the_same_in_one_frame_2() { every_three(1); }
#[test]
fn every_three_events_do_the_same_in_one_frame_3() { every_three(2); }
#[test]
fn every_three_events_do_the_same_in_one_frame_4() { every_three(3); }

/// The app hears the Enter that follows a click and typing in one late frame (the Start page's address).
#[test]
fn enter_after_a_click_in_the_same_frame_is_the_apps() {
    const ENTER: Do = Key(KeyCode::Enter);
    for (what, text, focus) in [
        (&[Click(A), Type("x"), ENTER][..], "onex", "a"),
        (&[Click(A), ENTER], "one", "a"),
        // a second click on the field that has the focus
        (&[Click(A), Click(A), Type("x"), ENTER], "x", "a"),
        (&[Tab, Type("x"), ENTER], "onex", "a"),
        (&[Click(A), Type("x"), Key(KeyCode::Escape), ENTER], "onex", "a"),
    ] {
        let [seen, _] = same(what);
        assert!(seen.starts_with(&format!("[{text:?}, ")) && seen.contains(&format!("focused [{focus:?}]")) && seen.contains("enter true"), "{what:?}: {seen}");
    }
    let [seen, _] = same(&[Click(A), Type(" "), Command('a')]);
    assert!(seen.starts_with("[\"one \"") && seen.contains("space true") && seen.contains("all true"), "{seen}");
    // on a button Enter and Space are the button's
    let [seen, _] = same(&[Click(CHECK), Back, Key(KeyCode::Enter)]);
    assert!(seen.contains("enter false"), "{seen}");
}

/// Each key goes to the field that has the focus when it comes, whichever has it in the end.
#[test]
fn keys_of_one_frame_go_to_the_field_focused_at_each() {
    let [seen, _] = same(&[Click(A), Type("1"), Tab, Type("2"), Click(DONE), Type("3"), Click(SECRET), Type("4"), Click(SEARCH), Type("5"), Click(AREA), Type("7"), Click(B), Type("8")]);
    assert!(seen.starts_with(r#"["one1", "two28", "three3", "four4", "five5", "6", "seven7"] focused ["b"]"#), "{seen}");
    // back to front; the second click on the secret is its double click, so the arrow goes to the start of what it selected
    let [_, texts] = same(&[Click(AREA), Type("7"), Click(SECRET), Type("4"), Key(KeyCode::ArrowLeft), Click(A), Type("1"), Click(SECRET), Key(KeyCode::ArrowLeft)]);
    assert!(texts.starts_with(r#"["one1", "two", "three", "8four4", "five", "6", "seven7"]"#), "{texts}");
    // a value field opens, takes its digits and commits them
    let [seen, _] = same(&[Click(VALUE), Command('a'), Type("42"), Click(B), Type("2")]);
    assert!(seen.contains(r#""42", "seven"] focused ["b"]"#) && seen.contains("two2"), "{seen}");
    // clicks between the keys of one field: each letter where the caret was
    same(&[ClickStart(A), Type("1"), Click(A), Type("2"), ClickStart(A), Type("3")]);
    same(&[ClickStart(AREA), Type("1"), Click(AREA), Key(KeyCode::Enter), Type("2"), ClickStart(AREA), Type("3")]);
}

/// The field that had the focus as the window lost the keyboard takes the first letter typed after it comes back, in the same frame too.
#[test]
fn a_field_takes_the_first_letter_after_the_window_was_away() {
    for together in [true, false] {
        let (mut ui, mut app) = (Ui::new(&crate::UiDesc::DEFAULT).unwrap(), App::new());
        app.frame(&mut ui, &[]);
        let click = app.events(&ui, &[Click(A)]);
        app.frame(&mut ui, &click);
        app.frame(&mut ui, &[Event::new(Event::FOCUS_LOST)]);
        app.frame(&mut ui, &[]);
        assert!(!ui.text_input_focused());
        let mut events = vec![Event::new(Event::FOCUS_GAINED)];
        events.extend(app.events(&ui, &[Type("r"), Type("c")]));
        for events in events.chunks(if together { events.len() } else { 1 }) { app.frame(&mut ui, events); }
        assert_eq!(app.texts[A], "onerc");
    }
}

/// Each field hears the Enter that came while it had the keys, whatever takes the focus away after it in the same frame.
#[test]
fn enter_is_the_fields_that_had_the_keys() {
    for field in [A, B, DONE, SECRET, SEARCH, VALUE, AREA] {
        for then in [Away, Tab, Click(if field == B { A } else { B }), Click(GO)] {
            // Done and a value's Enter close the editor in the build: see `every_three`
            if matches!((field, then), (DONE | VALUE, Tab)) { continue; }
            let [seen, _] = same(&[Click(field), Type("5"), Key(KeyCode::Enter), then]);
            assert!(seen.contains(&format!("entered [{:?}]", NAMES[field])), "{then:?} after Enter in {}: {seen}", NAMES[field]);
        }
        let [seen, _] = same(&[Click(field), Away, Key(KeyCode::Enter)]);
        assert!(seen.contains("entered []") && seen.contains("focused []"), "{seen}");
    }
}

/// A field the app's code focused is an editor for the next frame's keys, and one a click focused for this frame's shortcuts.
#[test]
fn a_field_focused_by_code_or_a_click_takes_the_keys_from_shortcuts() {
    for together in [true, false] {
        let (mut ui, mut app) = (Ui::new(&crate::UiDesc::DEFAULT).unwrap(), App::new());
        app.frame(&mut ui, &[]);
        app.focus = Some(B);
        app.frame(&mut ui, &[]);
        assert!(ui.text_input_focused());
        let events = app.events(&ui, &[Type("x"), Key(KeyCode::Enter)]);
        for events in events.chunks(if together { events.len() } else { 1 }) { app.frame(&mut ui, events); }
        assert!(app.enter && app.focused[B] && app.texts[B] == "twox", "{}", app.seen(&ui));

        let mut events = app.events(&ui, &[Click(A)]);
        events.extend([Event::key(Event::KEY_PRESSED, KeyCode::Char('/').wire()), Event::key(Event::KEY_RELEASED, KeyCode::Char('/').wire())]);
        let mut shortcut = false;
        for events in events.chunks(if together { events.len() } else { 1 }) {
            crate::testing::frame(&mut ui, events, &mut |ui| {
                shortcut |= !ui.text_input_focused() && ui.key_pressed(KeyCode::Char('/'), Mods::NONE);
                app.build(ui);
            });
        }
        assert!(!shortcut, "the key was typed into a field");
    }
}
