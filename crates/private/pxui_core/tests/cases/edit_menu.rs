//! When a touch opens the edit menu of a text field, and what it offers (`ui_text/edit_menu.rs`).
use crate::support::{frame_at, new_ui};
use input::{Event, Key, Touch, TouchPhase};
use pxui_core::ui::*;

const OPEN: u8 = 1;
const COPY: u8 = 2;
const SELECT: u8 = 4;
const ALL: u8 = 8;

struct Field { ui: Ui, frame: input::frame::Frame, value: String, secure: bool, scroll: bool, time: f64 }

impl Field {
    fn new(value: &str, secure: bool, scroll: bool) -> Self {
        let frame = frame_at(vec![], 2.0, 0.0, Vec::with_capacity(32));
        let mut field = Self { ui: new_ui(None), frame, value: value.into(), secure, scroll, time: 0.0 };
        field.step(&[]);
        field
    }
    /// One frame; the menu it leaves (0: closed).
    fn step(&mut self, events: &[Event]) -> u8 {
        self.time += 0.01;
        self.frame.input.t = self.time;
        self.frame.input.events.clear();
        self.frame.input.events.extend_from_slice(events);
        let (value, secure, scroll) = (&mut self.value, self.secure, self.scroll);
        self.ui.frame(&self.frame, &mut |ui| {
            let root = ui.box_("page", BoxOpts::default().at((0.0, 0.0)).w(Size::Px(300.0)).h(Size::Px(120.0))
                .flags(Flags::CLIP | if scroll { Flags::SCROLL } else { Flags::NONE }));
            let saved = ui.enter(&root);
            let new = ui.text_field_keyed("name", "Name", value, pxui_types::TextTraits::default(), 0, secure).map(str::to_owned);
            ui.box_("rest", BoxOpts::default().w(Size::Px(300.0)).h(Size::Px(400.0)).flags(Flags::CLICKABLE));
            ui.leave(saved);
            if let Some(new) = new { *value = new; }
        });
        self.menu()
    }
    fn menu(&self) -> u8 { self.ui.output().platform.edit_menu.0 }
    fn serial(&self) -> u8 { self.ui.output().platform.edit_menu.1 }
    fn finger(&self, phase: TouchPhase, x: f64, y: f64) -> Event {
        Event::Touch(Touch { device: 9, finger: 1, point: (x, y), time: self.time + 0.01, pressure: 1.0, phase })
    }
    /// A finger down at `x` for `held` seconds.
    fn touch(&mut self, x: f64, y: f64, held: f64) -> u8 {
        let down = self.finger(TouchPhase::Began, x, y);
        assert_eq!(self.step(&[down]), 0, "a contact closes the menu");
        self.time += held;
        let up = self.finger(TouchPhase::Ended, x, y);
        self.step(&[up])
    }
    fn wait(&mut self) { self.time += 1.0; self.step(&[]); }
    /// The focused field's text: its left edge, the caret's offset and its middle.
    fn area(&self) -> (f64, f64, f64) {
        let ((x, y, _, h), caret) = self.ui.output().platform.ime.expect("the field is focused");
        (x as f64, caret as f64, (y + h / 2) as f64)
    }
    fn command(&mut self, key: char) -> u8 {
        self.step(&[Event::KeyPressed(Key::Meta), Event::KeyPressed(Key::KeyChar(key)), Event::KeyReleased(Key::KeyChar(key)), Event::KeyReleased(Key::Meta)])
    }
}

/// In a plain page the press is immediate; in a scrolling one it comes with the lift.
fn edit_menu_opens_by_long_press_double_tap_and_a_second_tap() {
    for scroll in [false, true] {
        let mut f = Field::new("hello world", false, scroll);
        assert_eq!(f.touch(240.0, 8.0, 0.05), 0, "the tap that focuses the field");
        let (x, end, y) = f.area();
        f.wait();
        assert_eq!(f.touch(x + end, y, 0.05), OPEN | SELECT | ALL, "a tap at the caret");
        f.wait();
        assert_eq!(f.menu(), OPEN | SELECT | ALL, "it stays until something ends it");
        assert_eq!(f.touch(x + end - 4.0, y, 0.05), 0, "and the next tap there puts it away");
        f.wait();
        assert_eq!(f.touch(x + 2.0, y, 0.05), 0, "a tap elsewhere only moves the caret");
        assert_eq!(f.area().1, 2.0, "to the start of the text, 2 points in");
        f.wait();
        assert_eq!(f.touch(x + end / 2.0, y, 0.6), OPEN | SELECT | ALL, "a long press, at the finger");
        assert!((f.area().1 - end / 2.0).abs() < 8.0);
        f.wait();
        f.touch(x + end - 8.0, y, 0.05);
        assert_eq!(f.touch(x + end - 14.0, y, 0.05), OPEN | COPY | ALL, "a double tap, the fingers 6 points apart");
        assert_eq!(f.area().1, end, "selects the word");
        let anchor = f64::from(f.ui.output().platform.edit_menu.2);
        assert!((anchor - 2.0 - (end - 2.0) * 6.0 / 11.0).abs() <= 1.0, "from {anchor} of {end}");
        f.wait();
        assert_eq!(f.touch(x + end - 14.0, y, 0.05), 0, "a tap on the selection puts the menu away");
        assert_eq!(f.command('c'), 0);
        assert_eq!(f.ui.output().platform.clipboard.as_deref(), Some("world"), "and leaves the selection");
        f.wait();
        let serial = f.serial();
        assert_eq!(f.touch(x + end - 14.0, y, 0.05), OPEN | COPY | ALL, "the next brings it back");
        assert_ne!(f.serial(), serial);
        f.ui.destroy();

        let mut f = Field::new("hello world", false, scroll);
        assert_eq!(f.touch(x + end / 2.0, y, 0.6), OPEN | SELECT | ALL, "a long press on a field without the focus");
        f.ui.destroy();
    }
}

fn edit_menu_offers_what_the_field_allows() {
    let mut f = Field::new("hello world", false, false);
    assert_eq!(f.touch(240.0, 8.0, 0.6), OPEN | SELECT | ALL);
    assert_eq!(f.command('a'), OPEN | COPY, "Select All keeps the menu, with everything selected");
    assert_eq!(f.command('c'), 0, "a command ends it");
    f.wait();
    assert_eq!(f.touch(240.0, 8.0, 0.6), OPEN | SELECT | ALL);
    let typed = f.step(&[Event::TextInput("!".into())]);
    assert_eq!((typed, f.value.as_str()), (0, "hello world!"), "typing ends it");
    f.wait();
    f.touch(240.0, 8.0, 0.6);
    assert_eq!(f.step(&[Event::Paste("?".into())]), 0, "a paste too");
    f.wait();
    f.touch(240.0, 8.0, 0.6);
    assert_eq!(f.touch(240.0, 80.0, 0.05), 0, "and a tap that takes the focus away");
    f.wait();
    assert_eq!(f.menu(), 0);
    f.ui.destroy();

    let mut empty = Field::new("", false, false);
    assert_eq!(empty.touch(240.0, 8.0, 0.6), OPEN, "an empty field has only Paste");
    empty.ui.destroy();

    let mut secret = Field::new("hello world", true, false);
    assert_eq!(secret.touch(240.0, 8.0, 0.6), OPEN | ALL, "no word of a secure field");
    assert_eq!(secret.command('a'), OPEN, "no Cut or Copy of a secure field");
    let (x, end, y) = secret.area();
    secret.wait();
    secret.touch(x + end / 2.0, y, 0.05);
    assert_eq!(secret.touch(x + end / 2.0, y, 0.05), OPEN, "a double tap selects it whole");
    secret.ui.destroy();
}

fn edit_menu_is_not_for_a_mouse_and_a_resting_finger_selects_nothing() {
    let mut f = Field::new("hello world", false, false);
    f.touch(240.0, 8.0, 0.05);
    let (x, end, y) = f.area();
    f.wait();
    let down = f.finger(TouchPhase::Began, x + end / 2.0, y);
    f.step(&[down]);
    let shaken = f.finger(TouchPhase::Moved, x + end / 2.0 + 7.0, y);
    f.step(&[shaken]);
    f.time += 0.6;
    let up = f.finger(TouchPhase::Ended, x + end / 2.0 + 7.0, y);
    assert_eq!(f.step(&[up]), OPEN | SELECT | ALL, "the caret, not a letter beside it");
    let click = (x + end, y);
    let button = input::MouseButton::LeftButton;
    for _ in 0..2 {
        assert_eq!(f.step(&[Event::PointerMoved(click), Event::PointerPressed(button, click)]), 0);
        assert_eq!(f.step(&[Event::PointerReleased(button, click)]), 0);
    }
    f.wait();
    // a drag of the finger selects as before, and offers the selection
    let down = f.finger(TouchPhase::Began, x, y);
    f.step(&[down]);
    let moved = f.finger(TouchPhase::Moved, x + end + 5.0, y);
    f.step(&[moved]);
    let up = f.finger(TouchPhase::Ended, x + end + 5.0, y);
    assert_eq!(f.step(&[up]), OPEN | COPY);
    f.step(&[]);
    mem_sys::local_reset();
    for _ in 0..20 { f.step(&[]); }
    assert_eq!(mem_sys::local_alloc_count(), 0, "an open menu costs a warm frame nothing");
    f.ui.destroy();
}

pub const CASES: &[(&str, fn())] = &[
    ("edit_menu_opens_by_long_press_double_tap_and_a_second_tap", edit_menu_opens_by_long_press_double_tap_and_a_second_tap),
    ("edit_menu_offers_what_the_field_allows", edit_menu_offers_what_the_field_allows),
    ("edit_menu_is_not_for_a_mouse_and_a_resting_finger_selects_nothing", edit_menu_is_not_for_a_mouse_and_a_resting_finger_selects_nothing),
];
