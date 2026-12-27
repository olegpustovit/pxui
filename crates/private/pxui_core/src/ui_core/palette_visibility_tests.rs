use super::*;

#[test]
fn palette_reuse_checks_flat_leaves_outside_the_view_table() {
    let mut input = input::at_time(0.0);
    input.size = (320, 240);
    let mut frame = rframe::Frame { input, pixel_scale: (1.0, 1.0), fps: 60.0, mouse_delta: (0.0, 0.0) };
    let mut ui = Ui::create(input::Platform::Apple, None, Text::new(&[pxui_text::PRAGMASEVKA]));
    let (mut indexed, mut flat) = (None, None);
    let mut build = |ui: &mut Ui| {
        let mut contents = |ui: &mut Ui| {
            ui.retain_palette_paint();
            ui.node_ref("content", &Node::DEFAULT.w_px(50.0).h_px(16.0));
        };
        ui.view("parent", 0, Size::Px(120.0), Size::Px(100.0), &mut |ui| {
            indexed = Some(ui.view("indexed", 0, Size::Px(80.0), Size::Px(32.0), &mut contents));
        });
        flat = Some(ui.view_flat("flat", 0, Size::Px(80.0), Size::Px(32.0), &mut contents));
    };
    ui.frame(&frame, &mut build);
    frame.input.t = 0.1;
    ui.frame(&frame, &mut build);
    let indexed = ui.slots[indexed.unwrap().box_slot].view as usize;
    let flat = ui.slots[flat.unwrap().box_slot].view as usize;
    assert_eq!(ui.views[indexed].stamp, ui.stamp);
    assert_ne!(ui.views[flat].stamp, ui.stamp);
    assert!(ui.views[indexed].composed_shown);
    let old = ui.epoch;
    ui.epoch += 1;
    ui.recolor_views(old);
    assert!([indexed, flat].into_iter().all(|v| ui.views[v].palette_paint && ui.views[v].epoch == ui.epoch));
    ui.destroy();
}
