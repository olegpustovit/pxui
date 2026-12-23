use pxui::{DropRef, Event, Flags, Node, PayloadRef, Ui, doc, testing};
use std::cell::Cell;

fn drop_at(x: f64, code: u32, text: &'static str) -> Event {
    let mut event = Event::pointer(Event::FILES_DROPPED, code, x, 20.);
    event.text = pxui::Str::from(text);
    event
}

fn raw_drops(ui: &mut Ui) -> usize {
    ui.routed_input(None)
        .unwrap()
        .events()
        .filter(|e| e.kind == Event::FILES_DROPPED)
        .count()
}

#[test]
fn a_system_drop_claims_only_its_own_event_and_only_on_an_exposed_target() {
    let count = Cell::new(0);
    let mut build = |ui: &mut Ui| {
        let target = ui.node("target", Node::DEFAULT.w_px(100.).h_px(60.).at(10., 10.));
        ui.node(
            "cover",
            Node::DEFAULT
                .w_px(40.)
                .h_px(60.)
                .at(70., 10.)
                .flags(Flags::BLOCKING),
        );
        if let Some(DropRef::Dropped(p)) = ui.drop_target(&target) {
            assert_eq!(p.kind, PayloadRef::FILES);
            let paths = p.files().unwrap();
            assert_eq!(paths[0].as_os_str().as_encoded_bytes(), b"/a b");
            assert_eq!(paths[1].as_os_str().as_encoded_bytes(), b"/c\n%ff");
            if paths.len() == 3 {
                assert_eq!(paths[2].as_os_str().as_encoded_bytes(), b"/\xff");
            }
            count.set(count.get() + paths.len());
        }
    };
    let mut ui = doc::frames(2, &mut build);
    let names = "/a b\0/c\n%ff";
    testing::frame(
        &mut ui,
        &[drop_at(25., 0, names), Event::new(Event::FILE_DRAG_ENDED)],
        &mut build,
    );
    assert_eq!(count.get(), 2);
    assert_eq!(raw_drops(&mut ui), 0);
    testing::frame(&mut ui, &[], &mut build);
    for event in [
        drop_at(80., 0, names),
        drop_at(200., 0, names),
        drop_at(20., 1, "failed"),
        drop_at(20., 0, ""),
    ] {
        testing::frame(&mut ui, &[event], &mut build);
        assert_eq!(count.get(), 2);
        assert_eq!(raw_drops(&mut ui), 1);
    }
    #[cfg(unix)]
    {
        testing::frame(
            &mut ui,
            &[
                drop_at(200., 0, names),
                drop_at(25., 2, "2f612062\x002f630a256666\x002fff"),
            ],
            &mut build,
        );
        assert_eq!(count.get(), 5);
        assert_eq!(raw_drops(&mut ui), 1);
    }
}

#[test]
fn system_hover_updates_a_kept_view_without_moving_the_mouse_or_allocating() {
    mem_sys::set_peer(pxui::library_counter);
    let hover = Cell::new(false);
    let mut build = |ui: &mut Ui| {
        ui.view_of("view", &0, |ui| {
            let parent = ui.node("parent", Node::column().w_px(100.).h_px(60.).at(80., 10.));
            ui.within(&parent, &mut |ui| {
                let child = ui.node(
                    "child",
                    Node::DEFAULT.w_px(60.).h_px(40.).flags(Flags::CLICKABLE),
                );
                assert!(!ui.signal(&child).hovered);
            });
            match ui.drop_target(&parent) {
                Some(DropRef::Hover(payload)) => {
                    assert_eq!(payload.kind, PayloadRef::FILES);
                    assert_eq!(payload.files(), None);
                    hover.set(true);
                }
                None => hover.set(false),
                _ => panic!("a cancelled drag dropped"),
            }
        });
    };
    let mut ui = doc::frames(2, &mut build);
    ui.verify_views(false);
    let over = Event::pointer(Event::FILE_DRAG_MOVED, 0, 100., 20.);
    let away = Event::pointer(Event::FILE_DRAG_MOVED, 0, 200., 20.);
    for round in 0..15 {
        mem_sys::local_reset();
        for (events, expected) in [
            (&[over][..], true),
            (&[], true),
            (&[away], false),
            (&[over], true),
            (&[Event::new(Event::FILE_DRAG_ENDED)], false),
        ] {
            testing::frame(&mut ui, events, &mut build);
            assert_eq!(hover.get(), expected);
        }
        if round > 3 {
            assert_eq!(mem_sys::local_alloc_count(), 0);
        }
    }
}

#[test]
fn malformed_file_batches_are_refused_whole() {
    let mut ui = doc::frames(1, &mut |_| {});
    for hex in ["", "2f0", "zz", "2f00", "2fff\0", "2fff\0\x00aa"] {
        let event = drop_at(1., 2, hex);
        assert!(
            ui.frame(
                &pxui::FrameIn::new(320., 240.).events(&[event]),
                &mut |_| {}
            )
            .is_err()
        );
    }
}
