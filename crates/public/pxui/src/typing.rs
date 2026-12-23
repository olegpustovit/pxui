//! What a typed letter costs: the storage of the letters before it is used again.
use crate::ui::Node;
use crate::{AreaCallbacks, Event, FrameIn, ProseArea, TextArea, TextField, Ui};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind { Area, Field, Prose }

fn letter(text: &'static str) -> Event { Event { text: crate::as_text(text), ..Event::new(Event::TEXT_INPUT) } }

/// Types a letter a frame into an editor of `kind` and returns the allocations of each of the `measured` frames after `before_that`.
fn typed(kind: Kind, step: f64, before_that: usize, measured: usize) -> Vec<u64> {
    mem_sys::set_peer(crate::library_counter);
    let mut ui = Ui::new(&crate::UiDesc::DEFAULT).unwrap();
    let (mut before, mut text) = (String::with_capacity(4096), String::with_capacity(4096));
    let mut build = |ui: &mut Ui, focus: bool| {
        before.clear();
        before.push_str(&text);
        let node = Node::DEFAULT.at(0.0, 0.0).w_px(300.0).h_px(200.0);
        let (handle, changed) = match kind {
            Kind::Area => { let r = ui.text_area("text", &before, node, &TextArea::DEFAULT, &AreaCallbacks::DEFAULT); (r.response.handle, r.changed) }
            Kind::Field => { let r = ui.text_field("text", &before, &TextField::DEFAULT); (r.response.handle, r.changed) }
            Kind::Prose => {
                let r = ui.text_area_prose("text", &before, node, &ProseArea { focus: Some(true), ..ProseArea::DEFAULT }).unwrap();
                (r.response.handle, r.changed)
            }
        };
        if let Some(changed) = changed { text.clear(); text.push_str(changed); }
        if focus { ui.focus_box(&handle); }
    };
    ui.frame(&FrameIn::new(320.0, 240.0), &mut |ui| build(ui, true)).unwrap();
    let events = [letter("a"), letter("b"), letter(" "), letter("é")];
    let mut allocated = Vec::with_capacity(measured);
    for tick in 0..before_that + measured {
        let mut frame = FrameIn::new(320.0, 240.0).time(1.0 + tick as f64 * step);
        frame.events = std::slice::from_ref(&events[tick % 4]);
        mem_sys::local_reset();
        ui.frame(&frame, &mut |ui| build(ui, false)).unwrap();
        let count = mem_sys::local_alloc_count();
        if tick >= before_that { allocated.push(count); }
    }
    assert_eq!(text.chars().count(), before_that + measured);
    allocated
}

/// A text area's letters allocate nothing but the undo step that a pause begins, and the storage that doubles as the text grows. A field's
/// line and a prose paragraph are shaped again by cosmic-text: its paragraph analysis allocates a dozen small lists whatever the length of
/// the text, and the order of the runs two more for each row the paragraph wraps to.
#[test]
fn a_letter_typed_uses_the_storage_of_the_last() {
    for (kind, step, before, each, growth) in [(Kind::Area, 0.05, 120, 0, 4), (Kind::Area, 1.5, 120, 2, 4), (Kind::Field, 0.05, 120, 13, 8),
        (Kind::Prose, 0.05, 120, 17, 12), (Kind::Prose, 0.05, 700, 47, 12)] {
        let allocated = typed(kind, step, before, 40);
        let more: u64 = allocated.iter().map(|n| n.saturating_sub(each)).sum();
        assert!(more <= growth, "{kind:?}, a letter every {step} s after {before}: {allocated:?}");
    }
}
