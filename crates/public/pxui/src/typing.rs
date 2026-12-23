//! What a typed letter costs: the storage of the letters before it is used again.
use crate::ui::Node;
use crate::{AreaCallbacks, Event, FrameIn, TextArea, TextField, Ui};

fn letter(text: &'static str) -> Event { Event { text: crate::as_text(text), ..Event::new(Event::TEXT_INPUT) } }

/// Types a letter a frame, into a text area if `area`, and returns the allocations of each of the last `measured` frames.
fn typed(area: bool, step: f64, measured: usize) -> Vec<u64> {
    mem_sys::set_peer(crate::library_counter);
    let mut ui = Ui::new(&crate::UiDesc::DEFAULT).unwrap();
    let (mut before, mut text) = (String::with_capacity(4096), String::with_capacity(4096));
    let mut build = |ui: &mut Ui, focus: bool| {
        before.clear();
        before.push_str(&text);
        let (response, changed) = if area {
            let r = ui.text_area("text", &before, Node::DEFAULT.at(0.0, 0.0).w_px(300.0).h_px(200.0), &TextArea::DEFAULT, &AreaCallbacks::DEFAULT);
            (r.response, r.changed)
        } else {
            let r = ui.text_field("text", &before, &TextField::DEFAULT);
            (r.response, r.changed)
        };
        if let Some(changed) = changed { text.clear(); text.push_str(changed); }
        if focus { ui.focus_box(&response.handle); }
    };
    ui.frame(&FrameIn::new(320.0, 240.0), &mut |ui| build(ui, true)).unwrap();
    let events = [letter("a"), letter("b"), letter(" "), letter("é")];
    let mut allocated = Vec::with_capacity(measured);
    for tick in 0..120 + measured {
        let mut frame = FrameIn::new(320.0, 240.0).time(1.0 + tick as f64 * step);
        frame.events = std::slice::from_ref(&events[tick % 4]);
        mem_sys::local_reset();
        ui.frame(&frame, &mut |ui| build(ui, false)).unwrap();
        let count = mem_sys::local_alloc_count();
        if tick >= 120 { allocated.push(count); }
    }
    assert_eq!(text.chars().count(), 120 + measured);
    allocated
}

/// A text area's letters allocate nothing but the undo step that a pause begins, and the storage that doubles as the text grows. A field's
/// line is shaped again by cosmic-text, whose paragraph analysis allocates a dozen small lists whatever the length of the text.
#[test]
fn a_letter_typed_uses_the_storage_of_the_last() {
    for (area, step, each, growth) in [(true, 0.05, 0, 4), (true, 1.5, 2, 4), (false, 0.05, 13, 8)] {
        let allocated = typed(area, step, 40);
        let more: u64 = allocated.iter().map(|n| n.saturating_sub(each)).sum();
        assert!(more <= growth, "area {area}, a letter every {step} s: {allocated:?}");
    }
}
