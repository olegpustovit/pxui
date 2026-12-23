//! Tab reaches every control in reading order, also one that is scrolled out of view, and brings it into view.
use crate::testing::{click_node, frame};
use crate::ui::{Flags, Node};
use crate::{Button, Event, Handle, KeyCode, Label, ListState, SelectionList, TextField, Ui};

/// The controls and the scroll boxes the builds declared; those of a kept view stay.
#[derive(Default)]
struct Seen { controls: Vec<(String, Handle)>, scrolls: Vec<Handle> }

fn id(name: &str) -> i64 { crate::hash_of(name) as i64 }

impl Seen {
    fn button(&mut self, ui: &mut Ui, name: &str) {
        let handle = ui.button(id(name), name, &Button::DEFAULT).handle;
        self.add(name, handle);
    }

    fn field(&mut self, ui: &mut Ui, name: &str) {
        let handle = ui.text_field(id(name), "", &TextField::DEFAULT).response.handle;
        self.add(name, handle);
    }

    fn add(&mut self, name: &str, handle: Handle) {
        self.controls.retain(|c| c.0 != name);
        self.controls.push((name.to_owned(), handle));
    }

    fn at(&self, name: &str) -> Handle { self.controls.iter().find(|c| c.0 == name).unwrap().1 }

    /// The control with the focus, which shows whole in every scroll view when it is in one.
    fn focused(&self, ui: &Ui) -> &str {
        let Some((name, handle)) = self.controls.iter().find(|c| ui.focused(&c.1)) else { return "" };
        let r = ui.rect(handle);
        for scroll in self.scrolls.iter().filter(|_| !name.starts_with("out")) {
            let v = ui.rect(scroll);
            assert!(r.h > 0.0 && r.y >= v.y - 0.1 && r.y + r.h <= v.y + v.h + 0.1 && r.x + r.w > v.x && r.x < v.x + v.w, "{name} at {r:?} in {v:?}");
        }
        name
    }
}

/// Presses `code` as often as `names` has names; the focus goes through them.
#[track_caller]
fn walk(ui: &mut Ui, seen: &mut Seen, back: bool, names: &[&str], build: &mut dyn FnMut(&mut Ui, &mut Seen)) {
    for name in names {
        let tab = |kind| Event::key(kind, KeyCode::Tab.wire());
        let mut events = vec![tab(Event::KEY_PRESSED), tab(Event::KEY_RELEASED)];
        if back {
            events.insert(0, Event::key(Event::KEY_PRESSED, KeyCode::Shift.wire()));
            events.push(Event::key(Event::KEY_RELEASED, KeyCode::Shift.wire()));
        }
        // the frame after shows what the last scroll box did
        for events in [&events[..], &[]] {
            frame(ui, events, &mut |ui| { seen.scrolls.clear(); build(ui, seen); });
        }
        assert_eq!(seen.focused(ui), *name);
        assert!(!ui.wants_frame(&[], 0.0), "nothing goes on after {name}");
    }
}

fn form(ui: &mut Ui, seen: &mut Seen, rows: std::ops::Range<usize>) {
    for i in rows {
        ui.label(&format!("Label {i}"), Label::DEFAULT);
        if i % 2 == 0 { seen.field(ui, &format!("f{i}")); } else { seen.button(ui, &format!("f{i}")); }
    }
}

/// A form longer than its scroll view, plain, in a kept view and in one within another.
#[test]
fn tab_goes_through_a_form_and_scrolls_to_each_control() {
    for kind in ["plain", "view", "nested", "nested view"] {
        let mut build = |ui: &mut Ui, seen: &mut Seen| {
            ui.column(Node::DEFAULT.w_px(300.0), |ui| {
                seen.button(ui, "out first");
                let scroll = ui.scroll_view("form", Node::column().w_px(300.0).h_px(120.0), |ui| match kind {
                    "plain" => form(ui, seen, 0..9),
                    "view" => { ui.column(Node::DEFAULT, |ui| { ui.view_of("all", &1, |ui| form(ui, seen, 0..9)); }); }
                    _ => {
                        form(ui, seen, 0..4);
                        ui.scroll_view("inner", Node::column().w_px(280.0).h_px(90.0), |ui| {
                            if kind == "nested" { form(ui, seen, 4..8) } else { ui.column(Node::DEFAULT, |ui| { ui.view_of("all", &1, |ui| form(ui, seen, 4..8)); }); }
                        });
                        form(ui, seen, 8..9);
                    }
                });
                seen.scrolls.push(scroll);
                seen.button(ui, "out last");
            });
        };
        let mut ui = Ui::new(&crate::UiDesc::DEFAULT).unwrap();
        ui.verify_views(false); // views stay kept
        let mut seen = Seen::default();
        for _ in 0..2 { frame(&mut ui, &[], &mut |ui| { seen.scrolls.clear(); build(ui, &mut seen); }); }
        let order = ["out first", "f0", "f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "out last"];
        let mut back = order;
        back.reverse();
        println!("{kind}");
        walk(&mut ui, &mut seen, false, &order, &mut build);
        walk(&mut ui, &mut seen, false, &order[..1], &mut build);
        walk(&mut ui, &mut seen, true, &back, &mut build);
        walk(&mut ui, &mut seen, false, &order[1..3], &mut build);
    }
}

/// What no scrolling can show is no stop: a control cut off by a box that does not scroll, also inside a scroll view, or beside one.
#[test]
fn tab_leaves_out_what_cannot_be_scrolled_to() {
    let mut build = |ui: &mut Ui, seen: &mut Seen| {
        ui.column(Node::DEFAULT.w_px(300.0), |ui| {
            let scroll = ui.scroll_view("form", Node::column().w_px(300.0).h_px(80.0), |ui| {
                form(ui, seen, 0..3);
                ui.column(Node::DEFAULT.w_px(200.0).h_px(0.0).flags(Flags::CLIP), |ui| seen.button(ui, "closed one"));
                ui.column(Node::DEFAULT.w_px(200.0).h_px(10.0).flags(Flags::CLIP), |ui| { ui.column(Node::DEFAULT.h_px(40.0), |_| {}); seen.button(ui, "cut off"); });
                form(ui, seen, 3..5);
            });
            seen.scrolls.push(scroll);
        });
    };
    let mut ui = Ui::new(&crate::UiDesc::DEFAULT).unwrap();
    let mut seen = Seen::default();
    frame(&mut ui, &[], &mut |ui| build(ui, &mut seen));
    walk(&mut ui, &mut seen, false, &["f0", "f1", "f2", "f3", "f4", "f0"], &mut build);
}

/// A plain list whose rows have buttons builds only the rows near its viewport; Tab goes through all of them, and back.
#[test]
fn tab_goes_through_the_buttons_of_a_long_list() {
    let mut build = |ui: &mut Ui, seen: &mut Seen| {
        ui.column(Node::DEFAULT.w_px(300.0), |ui| {
            // the handles of rows that are gone answer nothing
            seen.controls.clear();
            seen.button(ui, "out first");
            ui.column(Node::DEFAULT.w_px(300.0).h_px(100.0), |ui| {
                let list = ui.list("list", 40, 30.0, &|i| i as i64, |ui, i| seen.button(ui, &format!("r{i}")));
                seen.scrolls.push(list.handle);
            });
            seen.button(ui, "out last");
        });
    };
    let mut ui = Ui::new(&crate::UiDesc::DEFAULT).unwrap();
    let mut seen = Seen::default();
    for _ in 0..2 { frame(&mut ui, &[], &mut |ui| { seen.scrolls.clear(); build(ui, &mut seen); }); }
    let rows: Vec<String> = (0..40).map(|i| format!("r{i}")).collect();
    let mut order = vec!["out first"];
    order.extend(rows.iter().map(String::as_str));
    order.push("out last");
    walk(&mut ui, &mut seen, false, &order, &mut build);
    order.reverse();
    walk(&mut ui, &mut seen, true, &order[1..], &mut build);
}

/// A click scrolls nothing, and the pointer does not hit what is out of view.
#[test]
fn only_tab_scrolls_to_the_focus() {
    let mut build = |ui: &mut Ui, seen: &mut Seen| {
        let scroll = ui.scroll_view("form", Node::column().w_px(300.0).h_px(100.0), |ui| form(ui, seen, 0..9));
        seen.scrolls.push(scroll);
    };
    let mut ui = Ui::new(&crate::UiDesc::DEFAULT).unwrap();
    let mut seen = Seen::default();
    frame(&mut ui, &[], &mut |ui| build(ui, &mut seen));
    walk(&mut ui, &mut seen, false, &["f0", "f1", "f2", "f3"], &mut build);
    let (scroll, field) = (seen.scrolls[0], seen.at("f0"));
    ui.set_scroll_offset(&scroll, 0.0);
    // the focus stays on the button that is out of view now, and nothing scrolls back to it
    for _ in 0..3 { frame(&mut ui, &[], &mut |ui| { seen.scrolls.clear(); build(ui, &mut seen); }); }
    assert!(ui.focused(&seen.at("f3")) && ui.scroll(&scroll).settled == 0.0);
    // Tab goes on from it
    walk(&mut ui, &mut seen, false, &["f4"], &mut build);
    ui.set_scroll_offset(&scroll, 4.0);
    frame(&mut ui, &[], &mut |ui| { seen.scrolls.clear(); build(ui, &mut seen); });
    click_node(&mut ui, &field, &mut |ui| { seen.scrolls.clear(); build(ui, &mut seen); });
    assert!(ui.focused(&field) && ui.scroll(&scroll).settled == 4.0, "{}", ui.scroll(&scroll).settled);
}

/// A list that selects is one stop.
#[test]
fn a_selection_list_is_one_stop() {
    let mut state = ListState::new();
    let mut build = |ui: &mut Ui, seen: &mut Seen| {
        ui.column(Node::DEFAULT.w_px(300.0), |ui| {
            seen.button(ui, "out first");
            ui.column(Node::DEFAULT.w_px(300.0).h_px(100.0), |ui| {
                ui.selection_list("list", 40, &|i| i as i64, &mut state, &SelectionList::DEFAULT, &mut |ui, _, _| { ui.label("row", Label::DEFAULT); });
            });
            seen.button(ui, "out last");
        });
    };
    let mut ui = Ui::new(&crate::UiDesc::DEFAULT).unwrap();
    let mut seen = Seen::default();
    frame(&mut ui, &[], &mut |ui| build(ui, &mut seen));
    walk(&mut ui, &mut seen, false, &["out first", "", "out last"], &mut build);
}
