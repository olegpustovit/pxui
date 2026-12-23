use std::cell::Cell;

use pxui::{
    Event, KeyCode, ListState, Node, Overlay, Presentation, Role, Scrubber, Segment, Segmented,
    SelectionList, Slider, Ui, doc, testing,
    ui::{Look, SectionList, SectionPart, States},
};

#[test]
fn panel_controls_leave_the_keyboard_to_the_window() {
    let (value, chosen, scrubbed) = (Cell::new(1.0), Cell::new(Some(0)), Cell::new(None));
    let mut build = |ui: &mut Ui| {
        let slider = ui.slider(
            "level",
            "Level",
            value.get(),
            1.0..=8.0,
            &Slider::DEFAULT.caption(false).step(1.0).tab_stop(false),
        );
        assert!(!slider.response.focused);
        assert_eq!(slider.value.fract(), 0.0);
        if let Some(v) = slider.commit {
            value.set(v);
        }
        let pick = ui.segmented(
            "mode",
            &[Segment::new("A"), Segment::new("B")],
            chosen.get(),
            &Segmented::DEFAULT.focus_on_click(true).tab_stop(false),
        );
        assert!(!pick.response.focused);
        chosen.set(pick.chosen);
        let scrub = ui.scrub(
            "seek",
            0.,
            0.0..=1.0,
            &Scrubber::DEFAULT.name("Seek").tab_stop(false),
        );
        assert!(!scrub.response.focused);
        if let Some(v) = scrub.commit {
            scrubbed.set(Some(v));
        }
    };
    let mut ui = doc::frames(2, &mut build);
    let level = testing::find(&ui, Role::Slider, "Level").unwrap();
    assert!(level.w > 290.0);
    testing::click(&mut ui, 170.0, f64::from(level.y + 3.), &mut build);
    assert_eq!(value.get(), 5.0);
    for (role, name) in [(Role::Radio, "B"), (Role::Slider, "Seek")] {
        let r = testing::find(&ui, role, name).unwrap();
        testing::click(
            &mut ui,
            f64::from(r.x + r.w / 2.),
            f64::from(r.y + r.h / 2.),
            &mut build,
        );
    }
    assert_eq!(scrubbed.get(), Some(0.5));
    for key in [KeyCode::Tab, KeyCode::ArrowLeft, KeyCode::Tab] {
        testing::key(&mut ui, key, &mut build);
    }
    assert_eq!(
        (value.get(), chosen.get(), scrubbed.get()),
        (5.0, Some(1), Some(0.5))
    );
}

#[test]
fn stepped_slider_uses_its_lower_bound_and_keyboard_step() {
    let v = Cell::new(2.6);
    let mut build = |ui: &mut Ui| {
        let r = ui.slider(
            "level",
            "Level",
            v.get(),
            1.0..=8.0,
            &Slider::DEFAULT.step(2.0),
        );
        v.set(r.value);
    };
    let mut ui = doc::frames(1, &mut build);
    assert_eq!(v.get(), 3.0);
    testing::key(&mut ui, KeyCode::Tab, &mut build);
    testing::key(&mut ui, KeyCode::ArrowRight, &mut build);
    assert_eq!(v.get(), 5.0);
    testing::key(&mut ui, KeyCode::End, &mut build);
    assert_eq!(v.get(), 8.0);
    testing::key(&mut ui, KeyCode::ArrowLeft, &mut build);
    assert_eq!(v.get(), 7.0);
}

#[test]
fn modal_keeps_its_draft_until_escape() {
    let open = Cell::new(true);
    let mut build = |ui: &mut Ui| {
        if open.get() {
            let sheet = Overlay::DEFAULT
                .present(Presentation::Top)
                .w_px(160.)
                .dismiss_outside(false);
            open.set(
                ui.modal("draft", &sheet, |ui| {
                    ui.node("content", Node::DEFAULT.h_px(80.));
                })
                .open,
            );
        }
    };
    let mut ui = doc::frames(2, &mut build);
    testing::click(&mut ui, 10., 180., &mut build);
    testing::frame(&mut ui, &[Event::new(Event::FOCUS_LOST)], &mut build);
    assert!(open.get());
    testing::key(&mut ui, KeyCode::Escape, &mut build);
    assert!(!open.get());
}

#[test]
fn selection_row_hover_includes_a_child_and_skips_disabled_rows() {
    thread_local! { static BODY_HOVER: Cell<bool> = const { Cell::new(false) }; }
    fn row(ui: &mut Ui, config: &pxui::bodies::SelectionListConfig) {
        BODY_HOVER.set(config.state.hovered != 0);
        ui.slot(config.content);
    }
    const LOOK: States = States::of(Look::NONE);
    let mut state = ListState::new();
    state.rows = vec![0, ListState::DISABLED];
    let over = Cell::new(None);
    let mut build = |ui: &mut Ui| {
        over.set(None);
        ui.selection_list(
            "rows",
            2,
            &|i| i as i64,
            &mut state,
            &SelectionList::DEFAULT.look(&LOOK).tab_stop(false),
            &mut |ui, part, cell| {
                assert_eq!(BODY_HOVER.get(), cell.hovered);
                if cell.hovered {
                    over.set(Some(part));
                }
                assert!(!cell.focused);
                cell.look(ui, &LOOK);
                ui.pressable(
                    "inner",
                    Node::DEFAULT.w_px(100.).h_px(18.),
                    &pxui::Pressable::DEFAULT.tab_stop(false),
                    |_, _| {},
                );
            },
        );
    };
    let mut ui = doc::frames(0, &mut build);
    ui.register_selection_list_body("row", row).unwrap();
    ui.set_theme(&pxui::ThemeHandle::parse("selection_list.body = row").unwrap())
        .unwrap();
    testing::frame(&mut ui, &[], &mut build);
    testing::frame(&mut ui, &[], &mut build);
    testing::frame(
        &mut ui,
        &[Event::pointer(Event::POINTER_MOVED, 0, 20., 10.)],
        &mut build,
    );
    assert_eq!(over.get(), Some(SectionPart::Row(0)));
    testing::key(&mut ui, KeyCode::Tab, &mut build);
    testing::frame(
        &mut ui,
        &[Event::pointer(Event::POINTER_MOVED, 0, 20., 34.)],
        &mut build,
    );
    assert_eq!(over.get(), None);
}

#[test]
fn removing_a_list_tab_stop_ignores_keys_routed_before_the_build() {
    let mut state = ListState::new();
    let tab_stop = Cell::new(true);
    let focused = Cell::new(false);
    let mut build = |ui: &mut Ui| {
        focused.set(false);
        ui.selection_list(
            "rows",
            2,
            &|i| i as i64,
            &mut state,
            &SelectionList::DEFAULT.tab_stop(tab_stop.get()),
            &mut |_, _, cell| focused.set(focused.get() || cell.focused),
        );
    };
    let mut ui = doc::frames(2, &mut build);
    testing::key(&mut ui, KeyCode::Tab, &mut build);
    assert!(focused.get());
    tab_stop.set(false);
    testing::key(&mut ui, KeyCode::ArrowDown, &mut build);
    assert!(!focused.get());
    assert_eq!(state.rows, [0, 0]);
}

#[test]
fn wide_virtual_rows_scroll_on_both_axes_without_warm_allocations() {
    mem_sys::set_peer(pxui::library_counter);
    for measured in [false, true] {
        let (body, first, built) = (Cell::new(None), Cell::new(None), Cell::new(0));
        let width = Cell::new(900.);
        let mut build = |ui: &mut Ui| {
            built.set(0);
            let mut section = SectionList::new(10_000)
                .row_h(20.)
                .content_w_px(width.get())
                .trail(24.);
            if measured {
                section = section.measured();
            }
            body.set(Some(
                ui.section_list("code", &section, &|i| i as i64, &mut |ui, part, cell| {
                    if let SectionPart::Row(i) = part {
                        built.set(built.get() + 1);
                        if i == 0 {
                            first.set(Some(cell.handle));
                        }
                        ui.node("line", Node::DEFAULT.h_px(20.));
                    }
                })
                .handle,
            ));
        };
        let mut ui = doc::frames(3, &mut build);
        let list = body.get().unwrap();
        assert!(built.get() < 60);
        assert_eq!(ui.rect(&first.get().unwrap()).w, 900.);
        testing::frame(
            &mut ui,
            &[
                Event::pointer(Event::POINTER_MOVED, 0, 20., 10.),
                Event::pointer(Event::SCROLLED, 0, 2., 0.),
            ],
            &mut build,
        );
        assert!(ui.scroll_x(&list).settled > 0.0);
        assert!(ui.rect(&first.get().unwrap()).x < 0.0);
        ui.set_scroll_offset(&list, 1200.);
        testing::frame(&mut ui, &[], &mut build);
        assert_eq!(ui.scroll(&list).settled, 1200.);
        assert!(ui.scroll_x(&list).settled > 0.);
        for _ in 0..8 {
            testing::frame(&mut ui, &[], &mut build);
        }
        mem_sys::local_reset();
        for _ in 0..3 {
            testing::frame(&mut ui, &[], &mut build);
        }
        assert_eq!(mem_sys::local_alloc_count(), 0);
        width.set(100.);
        testing::frame(&mut ui, &[], &mut build);
        assert_eq!(ui.scroll_x(&list).settled, 0.);
    }
}
