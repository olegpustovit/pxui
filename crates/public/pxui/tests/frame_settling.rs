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
