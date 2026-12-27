use super::*;
use mem_sys as _;

fn fixture() -> (Ui, rframe::Frame) {
    let mut input = input::at_time(0.0);
    input.size = (320, 240);
    let frame = rframe::Frame { input, pixel_scale: (1.0, 1.0), fps: 60.0, mouse_delta: (0.0, 0.0) };
    (Ui::create(input::Platform::Apple, None, Text::new(&[pxui_text::PRAGMASEVKA])), frame)
}

const ROWS: usize = 40;

fn rows(ui: &mut Ui, rev: u64, flags: Flags) -> Handle {
    ui.view("rows", rev, Size::Px(120.0), Size::Px(180.0), &mut |ui| {
        for i in 0..ROWS {
            ui.node_keyed(int_key(1, i as i64), Node::DEFAULT.w(Size::Px(40.0)).h(Size::Px(4.0)).flags(flags));
        }
    })
}

#[test]
fn new_hit_areas_use_warm_frame_and_view_storage() {
    let (mut ui, mut frame) = fixture();
    let mut view = None;
    let nested = |ui: &mut Ui, rev, flags| {
        ui.view("outer", rev, Size::Px(120.0), Size::Px(180.0), &mut |ui| {
            rows(ui, rev, flags);
        })
    };
    for i in 0..3 {
        frame.input.t = f64::from(i) / 60.0;
        ui.frame(&frame, &mut |ui| view = Some(nested(ui, 0, Flags::NONE)));
    }
    let v = ui.slots[view.unwrap().box_slot].view as usize;
    frame.input.t = 3.0 / 60.0;
    ui.begin_frame(&frame);
    nested(&mut ui, 1, Flags::CLICKABLE);
    mem_sys::local_reset();
    ui.end_frame(&frame);
    let allocations = mem_sys::local_alloc_count();
    assert_eq!(ui.hit_count, ROWS);
    assert_eq!(ui.views[v].hits.len(), ROWS);
    assert_eq!(allocations, 0);
    ui.destroy();
}

#[test]
fn hover_reads_use_warm_recycled_view_storage() {
    let (mut ui, mut frame) = fixture();
    let mut view = None;
    ui.frame(&frame, &mut |ui| view = Some(rows(ui, 0, Flags::NONE)));
    let v = ui.slots[view.unwrap().box_slot].view;
    frame.input.t = 1.0 / 60.0;
    ui.frame(&frame, &mut |_| {});
    assert!(ui.free_views.contains(&v));
    let mut allocations = None;
    frame.input.t = 2.0 / 60.0;
    ui.frame(&frame, &mut |ui| {
        ui.view("rows", 1, Size::Px(120.0), Size::Px(180.0), &mut |ui| {
            assert_eq!(ui.view_cur, v);
            for i in 0..ROWS {
                let row = ui.node_keyed(int_key(1, i as i64), Node::DEFAULT.w(Size::Px(40.0)).h(Size::Px(4.0)));
                mem_sys::local_reset();
                ui.hovered_within(&row);
                allocations = Some(allocations.unwrap_or(0) + mem_sys::local_alloc_count());
            }
        });
    });
    assert_eq!(allocations, Some(0));
    assert_eq!(ui.views[v as usize].hover_reads.borrow().len(), ROWS);
    ui.destroy();
}
