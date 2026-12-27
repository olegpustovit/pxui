use std::cell::Cell;

use pxui::{FrameIn, KeyCode, Label, Mods, Node, Ui, testing};

#[test]
fn input_action_survives_a_second_build_when_the_host_keeps_it() {
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    ui.verify_views(false);
    let width = Cell::new(100.0);
    let passes = Cell::new(0);
    let actions = Cell::new(0);
    let key = KeyCode::Char('n');
    let mut build = |ui: &mut Ui| {
        passes.set(passes.get() + 1);
        if ui.key_pressed(key, Mods::NONE) {
            actions.set(actions.get() + 1);
        }
        let parent = ui.node("parent", Node::stack().w_px(width.get()).h_px(60.0));
        ui.within(&parent, &mut |ui| {
            ui.view_of("cached", &(), |ui| {
                ui.label("Kept content", Label::BODY);
            });
        });
    };
    for _ in 0..2 {
        ui.frame(&FrameIn::new(320.0, 240.0), &mut build).unwrap();
    }
    passes.set(0);
    width.set(140.0);
    testing::key(&mut ui, key, &mut build);
    assert!(
        passes.get() > 1,
        "resizing the kept view must settle the frame"
    );
    assert_eq!(
        actions.get(),
        1,
        "a settling build must neither lose nor repeat input"
    );
}

#[test]
fn a_build_request_survives_settling_and_the_hosts_step_gate() {
    let mut ui = Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    ui.verify_views(false);
    let width = Cell::new(100.0);
    let passes = Cell::new(0);
    let request = Cell::new(false);
    let mut build = |ui: &mut Ui| {
        passes.set(passes.get() + 1);
        let parent = ui.node("parent", Node::stack().w_px(width.get()).h_px(60.0));
        ui.within(&parent, &mut |ui| {
            ui.view_of("cached", &(), |ui| {
                ui.label("Kept content", Label::BODY);
            });
        });
        if request.replace(false) {
            ui.request_frame();
        }
    };
    let frame = FrameIn::new(320.0, 240.0);
    ui.frame(&frame.time(1.0), &mut build).unwrap();
    ui.frame(&frame.time(1.1), &mut build).unwrap();
    width.set(140.0);
    passes.set(0);
    request.set(true);
    ui.frame(&frame.time(1.2), &mut build).unwrap();
    assert!(passes.get() > 1, "the layout must settle after the request");
    assert_eq!(ui.repaint_at(), Some(1.2));
    assert!(!ui.step(1.3), "the request needs another build");
    ui.frame(&frame.time(1.3), &mut build).unwrap();
    assert!(ui.repaint_at().is_none(), "the build consumes the request");
}
