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

fn reuse_tripwire(ui: &mut Ui, mut frame: rframe::Frame, heavy: &mut dyn FnMut(&mut Ui) -> Handle) -> (usize, u64) {
    let mut warmed = NO_VIEW;
    ui.frame(&frame, &mut |ui| {
        let view = heavy(ui);
        warmed = ui.slots[view.box_slot].view;
        ui.view("spare", 0, Size::Px(120.0), Size::Px(40.0), &mut |ui| {
            for i in 0..ROWS {
                ui.node_keyed(int_key(2, i as i64), Node::DEFAULT.w_px(1.0).h_px(1.0));
            }
        });
    });
    frame.input.t += 0.1;
    ui.frame(&frame, &mut |_| {});
    assert!(ui.free_views.contains(&warmed));
    let small = |ui: &mut Ui| {
        ui.view("new", 0, Size::Px(8.0), Size::Px(8.0), &mut |_| {});
    };
    frame.input.t += 0.1;
    ui.frame(&frame, &mut |ui| small(ui));
    frame.input.t += 0.1;
    let mut reopened = NO_VIEW;
    mem_sys::local_reset();
    ui.frame(&frame, &mut |ui| {
        let view = heavy(ui);
        reopened = ui.slots[view.box_slot].view;
        small(ui);
    });
    (reopened as usize, mem_sys::local_alloc_count())
}

#[test]
fn nested_hits_use_warm_storage_when_a_view_returns() {
    let (mut ui, frame) = fixture();
    let (view, allocations) = reuse_tripwire(&mut ui, frame, &mut |ui| {
        ui.view("hit-heavy", 0, Size::Px(120.0), Size::Px(180.0), &mut |ui| {
            ui.view("nested-rows", 0, Size::Px(120.0), Size::Px(180.0), &mut |ui| {
                for i in 0..ROWS * 2 {
                    ui.node_keyed(int_key(1, i as i64), Node::row().w_px(40.0).h_px(2.0).flags(Flags::CLICKABLE));
                }
            });
        })
    });
    assert_eq!(ui.views[view].hits.len(), ROWS * 2);
    assert_eq!(allocations, 0);
    ui.destroy();
}

#[test]
fn texture_breaks_use_warm_storage_when_a_view_returns() {
    let (mut ui, frame) = fixture();
    let a = Image { handle: Rc::new(1), width: 4, height: 4, alpha: 0 };
    let b = Image { handle: Rc::new(2), ..a.clone() };
    let (view, allocations) = reuse_tripwire(&mut ui, frame, &mut |ui| {
        ui.view("texture-heavy", 0, Size::Px(120.0), Size::Px(180.0), &mut |ui| {
            let canvas = ui.node("tiles".into(), Node::row().w_px(120.0).h_px(180.0));
            let (a, b) = (a.clone(), b.clone());
            ui.canvas(&canvas, move |paint, rect| {
                for i in 0..ROWS * 2 {
                    let image = if i % 2 == 0 { &a } else { &b };
                    paint.image(rect.x + (i % 20) as f32 * 4.0, rect.y + (i / 20) as f32 * 4.0, 4.0, 4.0, image);
                }
            });
        })
    });
    assert_eq!(ui.views[view].breaks.len(), ROWS * 2 - 1);
    assert_eq!(allocations, 0);
    ui.destroy();
}
