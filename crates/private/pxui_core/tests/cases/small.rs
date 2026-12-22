//! Ports of lib/pxui ,  and .
use crate::support::*;
use input::{Event, Key, MouseButton};
use pxui_core::ui::*;
use input::frame;
use std::cell::Cell;
use std::rc::Rc;

// ------------------------------------------------------------------ test_table

// ------------------------------------------------------------------ test_keyboard

fn keyboard_frame(keys: Vec<Key>, events: Vec<Event>) -> frame::Frame {
    let mut input = input::at_time(1.0);
    input.frame = 0;
    input.tick = 0;
    input.size = (500, 360);
    input.pointer = (-10.0, -10.0);
    input.keys = keys;
    input.events = events;
    frame::Frame { input, pixel_scale: (1.0, 1.0), fps: 60.0, mouse_delta: (0.0, 0.0) }
}

#[derive(Clone)]
struct Model {
    clicks: i64,
    enabled: bool,
    text: String,
}

fn controls(ui: &mut Ui, model: &mut Model) {
    let m = model.clone();
    let mut out = m.clone();
    ui.panel("controls", &pxui_core::ui::Overlay::DEFAULT.w_px(400.0).name("controls"), &mut |ui| {
        out.clicks = m.clicks + if ui.button("Run") { 1 } else { 0 };
        out.enabled = ui.toggle("Enabled", m.enabled);
        out.text = ui.text_field("Text", &m.text).unwrap_or_else(|| m.text.clone());
    });
    *model = out;
}

pub fn window_pxui_keyboard() {
    let mut ui = new_ui(Some(11));
    let mut model = Model { clicks: 0, enabled: false, text: "old".to_owned() };
    fn step(ui: &mut Ui, model: &mut Model, keys: Vec<Key>, events: Vec<Event>) {
        ui.frame(&keyboard_frame(keys, events), &mut |ui| controls(ui, model));
    }
    step(&mut ui, &mut model, vec![], vec![]);
    step(
        &mut ui,
        &mut model,
        vec![],
        vec![key_down(Key::Shift), key_down(Key::Tab), Event::KeyReleased(Key::Shift), Event::TextInput("!".into())],
    );
    check(model.text == "old!", "same-frame Shift release changed backwards Tab traversal");
    step(&mut ui, &mut model, vec![], vec![key_down(Key::Tab), key_down(Key::Enter)]);
    check(
        model.clicks == 1 && ui.input(None).input.events.is_empty(),
        "Tab/Enter did not activate the first control or leaked into the host",
    );
    step(&mut ui, &mut model, vec![], vec![key_down(Key::Tab), key_down(Key::Space)]);
    check(model.enabled, "Space did not toggle the focused control");
    // Rebuilding fewer controls prunes focus and keeps hidden controls inert.
    ui.frame(&keyboard_frame(vec![], vec![]), &mut |ui| { ui.panel("controls", &pxui_core::ui::Overlay::DEFAULT.w_px(400.0).name("controls"), &mut |_| {}); });
    check(!ui.text_input_focused(), "disappearing focused controls kept focus");
    step(&mut ui, &mut model, vec![], vec![key_down(Key::Space)]);
    check(model.enabled, "a control that had disappeared kept its keyboard activation");
    step(&mut ui, &mut model, vec![Key::Shift], vec![key_down(Key::Tab), Event::TextInput("!".into())]);
    check(model.text == "old!!", "Shift-Tab did not enter the last text field");
    step(
        &mut ui,
        &mut model,
        vec![],
        vec![key_down(Key::Meta), key_down(kc('a')), Event::KeyReleased(Key::Meta), Event::TextInput("new".into())],
    );
    check(model.text == "new", "same-frame Command release broke text select-all");
    step(
        &mut ui,
        &mut model,
        vec![],
        vec![key_down(Key::Shift), key_down(Key::ArrowLeft), Event::KeyReleased(Key::Shift), key_down(Key::Backspace)],
    );
    check(model.text == "ne", "same-frame Shift release broke text selection");
    step(&mut ui, &mut model, vec![], vec![key_down(Key::Tab), key_down(Key::Enter)]);
    check(model.clicks == 2, "Tab did not wrap to the first control");
    step(&mut ui, &mut model, vec![], vec![key_down(Key::Escape)]);
    check(!ui.text_input_focused(), "Escape did not return control keys to the host");
    step(&mut ui, &mut model, vec![], vec![key_down(Key::Tab)]);
    step(&mut ui, &mut model, vec![], vec![Event::FocusLost, key_down(Key::Enter)]);
    check(model.clicks == 2 && !ui.text_input_focused(), "focus loss did not cancel keyboard activation");
    step(&mut ui, &mut model, vec![], vec![Event::FocusGained, key_down(Key::Enter)]);
    check(model.clicks == 3, "the window came back without the focus it left with");
    const ITEMS: [MenuItem; 2] = [MenuItem::new("Disabled").disabled(true), MenuItem::new("Enabled")];
    let mut menu = Chosen::default();
    let mut background = false;
    let mut popup = |ui: &mut Ui| {
        menu = ui.menu("menu".into(), pxui_types::geom::Point::new(100.0, 100.0), &ITEMS, &Menu::DEFAULT);
        ui.panel("background", &pxui_core::ui::Overlay::DEFAULT.name("background"), &mut |ui| background = ui.button("Background"));
    };
    ui.frame(&keyboard_frame(vec![], vec![]), &mut popup);
    ui.frame(&keyboard_frame(vec![], vec![key_down(Key::Tab), key_down(Key::Enter)]), &mut popup);
    check(menu.chosen == Some(1) && !background, "modal traversal reached a disabled row or escaped to the background");
    ui.frame(&keyboard_frame(vec![], vec![Event::FocusLost]), &mut |_| {});
    let picked = std::cell::RefCell::new(None);
    let mut picker = |ui: &mut Ui| {
        ui.modal_root("picker", &pxui_core::ui::Overlay::DEFAULT.name("picker"), &mut |ui| {
            let rows = |_: &str| vec![("One".to_owned(), String::new()), ("Two".to_owned(), String::new())];
            *picked.borrow_mut() = Some({ let r = ui.picker("Search", "Search", "", &pxui_core::ui::PickerOpts::default(), (None, None, None), &mut |q: &str, out: &mut pxui_core::ui::PickRows| for (a, b) in rows(q) { out.push(pxui_types::ui::PickRow::new(&a).detail(&b)) }); (r.query.to_owned(), r.pick) });
        });
    };
    ui.frame(&keyboard_frame(vec![], vec![]), &mut picker);
    *picked.borrow_mut() = None;
    ui.frame(&keyboard_frame(vec![], vec![key_down(Key::Tab), key_down(Key::Enter)]), &mut picker);
    check(*picked.borrow() == Some((String::new(), Pick::Pick(0))), "picker stole focus from its keyboard-activated row");
    ui.destroy();
}

// ------------------------------------------------------------------ test_input

fn input_frame(buttons: Vec<MouseButton>, keys: Vec<Key>, events: Vec<Event>) -> frame::Frame {
    let mut input = input::at_time(0.0);
    input.frame = 0;
    input.tick = 0;
    input.size = (320, 240);
    input.pointer = (10.0, 10.0);
    input.keys = keys;
    input.buttons = buttons;
    input.events = events;
    frame::Frame { input, pixel_scale: (1.0, 1.0), fps: 60.0, mouse_delta: (0.0, 0.0) }
}

fn plain(events: Vec<Event>) -> frame::Frame {
    input_frame(vec![], vec![], events)
}

pub fn window_pxui_input() {
    let mut ui = new_ui(Some(11));
    let body = |ui: &mut Ui| -> (i64, Signal, Signal) {
        let view = ui.box_("view", BoxOpts::default().flags(Flags::CLICKABLE).at((0.0, 0.0)).w(Size::Px(160.0)).h(Size::Px(240.0)));
        let saved = ui.enter(&view);
        let control = ui.box_("control", BoxOpts::default().flags(Flags::CLICKABLE | Flags::FOCUSABLE).at((30.0, 30.0)).w(Size::Px(50.0)).h(Size::Px(50.0)));
        ui.leave(saved);
        let graph = ui.box_("graph", BoxOpts::default().flags(Flags::CLICKABLE | Flags::SCROLL).at((160.0, 0.0)).w(Size::Px(160.0)).h(Size::Px(240.0)));
        (key_of_box(&view), ui.signal_owned(&control), ui.signal_owned(&graph))
    };
    let step = |ui: &mut Ui, popup: bool, f: frame::Frame| -> (frame::Frame, Signal, Signal) {
        let mut out = None;
        ui.frame(&f, &mut |ui| {
            if popup {
                ui.modal_root("modal", &pxui_core::ui::Overlay::DEFAULT.name("modal"), &mut |ui| ui.label("Popup", pxui_core::ui::Label::DEFAULT));
            }
            out = Some(body(ui));
        });
        let (owner, control, graph) = out.unwrap();
        (ui.input(Some(owner)), control, graph)
    };
    step(&mut ui, false, plain(vec![]));
    let drag = vec![
        Event::PointerPressed(MouseButton::RightButton, (10.0, 10.0)),
        Event::PointerMoved((220.0, 20.0)),
        Event::PointerReleased(MouseButton::RightButton, (220.0, 20.0)),
    ];
    let (inp, _, graph) = step(&mut ui, false, plain(drag.clone()));
    check(inp.input.events == drag && !graph.pressed, "viewport capture did not survive a pane crossing/release");
    let drag = vec![
        Event::PointerPressed(MouseButton::MiddleButton, (200.0, 10.0)),
        Event::PointerMoved((10.0, 10.0)),
        Event::PointerReleased(MouseButton::MiddleButton, (10.0, 10.0)),
    ];
    let (inp, _, graph) = step(&mut ui, false, plain(drag));
    check(
        inp.input.events == vec![Event::PointerCancelled(MouseButton::MiddleButton)] && graph.pressed,
        "graph-owned drag reached the viewport",
    );
    let click = vec![press((40, 40)), release((40, 40)), key_down(Key::Enter)];
    let (inp, control, _) = step(&mut ui, false, input_frame(vec![], vec![Key::Shift], click.clone()));
    check(
        control.clicked && inp.input.events == vec![Event::PointerCancelled(MouseButton::LeftButton)] && inp.input.keys.is_empty(),
        "child widget input escaped to its viewport root",
    );
    let mut events = click.clone();
    events.push(Event::Scrolled((0.0, 1.0)));
    let (inp, control, _) = step(&mut ui, true, plain(events));
    check(
        !control.clicked
            && inp.input.buttons.is_empty()
            && inp.mouse_delta == (0.0, 0.0)
            && inp.input.events == vec![Event::PointerCancelled(MouseButton::LeftButton)],
        "new popup did not shield this frame's underlying controls",
    );
    let mut with_escape = vec![key_down(Key::Escape)];
    with_escape.extend(click.clone());
    let (inp, control, _) = step(&mut ui, true, plain(with_escape));
    check(
        !control.clicked && inp.input.events == vec![Event::PointerCancelled(MouseButton::LeftButton)],
        "popup dismissal leaked its remaining press/release events",
    );
    step(&mut ui, false, plain(vec![]));
    step(
        &mut ui,
        false,
        input_frame(vec![MouseButton::RightButton], vec![], vec![Event::PointerPressed(MouseButton::RightButton, (10.0, 10.0))]),
    );
    let (inp, _, _) = step(&mut ui, true, input_frame(vec![MouseButton::RightButton], vec![], vec![]));
    check(
        inp.input.events.contains(&Event::PointerCancelled(MouseButton::RightButton)),
        "popup opening did not cancel the viewport's captured gesture",
    );
    step(&mut ui, false, plain(vec![Event::FocusLost]));
    let (inp, _, _) = step(&mut ui, false, plain(vec![Event::FocusLost, Event::PointerCancelled(MouseButton::RightButton)]));
    check(
        inp.input.events == vec![Event::FocusLost, Event::PointerCancelled(MouseButton::RightButton)],
        "cancellation events were consumed",
    );
    let only_view = |ui: &mut Ui| -> i64 {
        let b = ui.box_("only-view", BoxOpts::default().flags(Flags::CLICKABLE).at((0.0, 0.0)).w(Size::Px(160.0)).h(Size::Px(240.0)));
        key_of_box(&b)
    };
    ui.frame(&plain(vec![]), &mut |ui| {
        only_view(ui);
    });
    let unowned_click = vec![press((200, 10)), release((200, 10))];
    let mut owner = 0;
    ui.frame(&plain(unowned_click.clone()), &mut |ui| owner = only_view(ui));
    check(
        ui.input(Some(owner)).input.events == vec![Event::PointerCancelled(MouseButton::LeftButton)],
        "unowned pointer events escaped to an explicit viewport owner",
    );
    check(ui.input(None).input.events == unowned_click, "default input lost unowned pointer events");
    let modal_y = |ui: &mut Ui, label: &str| -> f64 {
        let mut row = None;
        ui.frame(&plain(vec![]), &mut |ui| {
            ui.modal_root(label, &pxui_core::ui::Overlay::DEFAULT.name(label), &mut |ui| row = Some(ui.box_("row", BoxOpts::default().h(Size::Px(24.0)))));
        });
        f64::from(ui.rect(&row.expect("modal open")).y)
    };
    modal_y(&mut ui, "height-original");
    let centred = modal_y(&mut ui, "height-original");
    ui.frame(&plain(vec![]), &mut |_| {});
    ui.frame(&plain(vec![]), &mut |_| {});
    check(modal_y(&mut ui, "height-original") == centred, "closed modal lost its remembered height");
    for index in 0..64 {
        let label = format!("height-{}", index);
        modal_y(&mut ui, &label);
        modal_y(&mut ui, &label);
    }
    check(modal_y(&mut ui, "height-original") != centred, "dynamic modal keys did not evict old cached heights");
    let probe = |ui: &mut Ui| -> Vec<Key> {
        let b = ui.box_("press-keys", BoxOpts::default().flags(Flags::CLICKABLE).w(Size::Px(100.0)).h(Size::Px(100.0)));
        ui.press_keys(&b)
    };
    let mut seen = Vec::new();
    ui.frame(&plain(vec![]), &mut |ui| seen = probe(ui));
    let mut pressed = Vec::new();
    ui.frame(
        &input_frame(vec![MouseButton::LeftButton], vec![Key::Shift], vec![key_down(Key::Shift), press((10, 10))]),
        &mut |ui| pressed = probe(ui),
    );
    let mut held = Vec::new();
    ui.frame(
        &input_frame(vec![MouseButton::LeftButton], vec![], vec![Event::KeyReleased(Key::Shift), move_to((20, 10))]),
        &mut |ui| held = probe(ui),
    );
    let mut released = Vec::new();
    ui.frame(&plain(vec![release((20, 10))]), &mut |ui| released = probe(ui));
    check(pressed == vec![Key::Shift] && held == pressed && released == pressed, "captured press keys changed during motion or release");
    // capture_unclaimed: a blocking (non-clickable) child under the ancestor takes the press away
    // from it only where the child is clickable
    let unclaimed = |ui: &mut Ui| -> (Signal, Signal) {
        let outer = ui.box_("outer", BoxOpts::default().flags(Flags::CAPTURE_UNCLAIMED | Flags::BLOCKING).at((0.0, 0.0)).w(Size::Px(200.0)).h(Size::Px(200.0)));
        let saved = ui.enter(&outer);
        let taker = ui.box_("taker", BoxOpts::default().flags(Flags::CLICKABLE).at((100.0, 0.0)).w(Size::Px(50.0)).h(Size::Px(50.0)));
        ui.leave(saved);
        let saved = ui.enter(&outer);
        ui.box_("plain", BoxOpts::default().flags(Flags::SCROLL).at((0.0, 100.0)).w(Size::Px(50.0)).h(Size::Px(50.0)));
        ui.leave(saved);
        (ui.signal_owned(&outer), ui.signal_owned(&taker))
    };
    ui.frame(&plain(vec![]), &mut |ui| {
        unclaimed(ui);
    });
    let mut r = None;
    ui.frame(
        &input_frame(vec![MouseButton::LeftButton], vec![], vec![press((110, 10)), move_to((120, 10))]),
        &mut |ui| r = Some(unclaimed(ui)),
    );
    let (outer, taker) = r.take().unwrap();
    check(taker.pressed && !outer.pressed && !outer.held, "ancestor captured a consumed press");
    ui.frame(&plain(vec![release((120, 10))]), &mut |ui| {
        unclaimed(ui);
    });
    ui.frame(
        &input_frame(vec![MouseButton::LeftButton], vec![], vec![press((10, 110)), move_to((30, 90))]),
        &mut |ui| r = Some(unclaimed(ui)),
    );
    let (outer, _) = r.take().unwrap();
    check(
        outer.pressed && outer.held && outer.dragging && outer.drag == (20.0, -20.0) && outer.press_point == (10.0, 110.0),
        "ancestor did not capture an unclaimed press",
    );
    ui.frame(&plain(vec![release((60, 90))]), &mut |ui| r = Some(unclaimed(ui)));
    let (outer, _) = r.take().unwrap();
    check(outer.released && !outer.held && outer.release_point == (60.0, 90.0), "unclaimed capture did not release");
    let _ = seen;
    ui.destroy();
}

fn key_of_box(b: &UiBox) -> i64 {
    key(b)
}

/// Label typography through pxui_text: wrap, ellipsis with a line limit, alignment and a second
/// (icon) font addressed by code point.
pub fn window_pxui_typography() {
    use pxui_core::text::{Align, Style, Wrap};
    let mut ui = new_ui(None);
    let icons = ui.text_mut().add_font(include_bytes!("../../../../../assets/fonts/Pragmasevka-Regular.ttf")).unwrap() as u16;
    let body = Style { size: 13.0, ..Style::default() };
    let text = "one two three four five six";
    let mut metrics = Vec::new();
    ui.frame(&frame_at(vec![], 2.0, 0.0, vec![]), &mut |ui| {
        metrics.push(ui.text_metrics(&Style { wrap: Wrap::Word, ..body }, 60.0, text));
        metrics.push(ui.text_metrics(&Style { wrap: Wrap::Word, max_lines: 1, ellipsis: pxui_text::Ellipsis::End, ..body }, 60.0, text));
        let b = ui.box_("typography", BoxOpts::default().w(Size::Px(200.0)).h(Size::Px(40.0)).at((0.0, 0.0)));
        ui.draw(&b, move |paint, _| {
            paint.text_styled((0.0, 0.0), &Style { align: Align::Right, ..body }, 200.0, None, "end");
            paint.text_styled((0.0, 20.0), &Style { font: icons, ..body }, 0.0, None, "\u{2192}");
        });
    });
    let (wrapped, clipped) = (metrics[0], metrics[1]);
    assert!(wrapped.lines > 1 && wrapped.w <= 60.0, "wrap: {wrapped:?}");
    assert!(clipped.lines == 1 && clipped.w <= 60.0, "ellipsis on one line: {clipped:?}");
    let glyphs: Vec<_> = ui.output().draw[0].instances.iter().filter(|i| i.kind == pxui_core::draw::kind::MASK).collect();
    assert!(glyphs.len() == 4, "three right-aligned glyphs and one icon: {}", glyphs.len());
    assert!(glyphs[0].rect[0] > 150.0, "right alignment: first glyph at {}", glyphs[0].rect[0]);
    assert!(glyphs[3].rect[1] >= 20.0, "the icon sits on its own line");
    ui.destroy();
}

fn numeric_painter_prepares_unseen_digits() {
    let mut ui = new_ui(None);
    let style = pxui_core::text::Style { size: 12.0, ..Default::default() };
    for (index, text) in ["00", "00", "00", "89", "-2"].into_iter().enumerate() {
        mem_sys::local_reset();
        ui.frame(&frame_at(vec![], 2.0, index as f64 / 60.0, vec![]), &mut |ui| {
            let node = ui.box_("number", BoxOpts::default().w(Size::Px(100.0)).h(Size::Px(20.0)));
            ui.draw(&node, move |paint, rect| {
                paint.chars((rect.x, rect.y), &style, None, false, text);
            });
        });
        if index >= 3 {
            assert_eq!(mem_sys::local_alloc_count(), 0, "warm numeric paint {text}");
        }
    }
    ui.destroy();
}

/// Dirty ranges stay sorted and disjoint; past the cap the closest two merge, never all of them.
fn dirty_ranges_merge_closest() {
    let mut r = Vec::new();
    for (a, b) in [(10, 11), (0, 1), (11, 12), (100, 101), (50, 51), (1000, 1001), (52, 53)] {
        pxui_core::draw::add_range(&mut r, a, b, 4);
    }
    // (11, 12) touches (10, 11); past four ranges the closest pair merges: (0, 1) with (10, 12), then 50 with 52
    assert_eq!(r, [(0, 12), (50, 53), (100, 101), (1000, 1001)]);
}

/// Fuzzy ranking: word starts and runs beat scattered bytes; no allocation.
fn fuzzy_score_ranks() {
    mem_sys::local_reset();
    let a = fuzzy_score("tr", "Transform");
    let b = fuzzy_score("tr", "scatter");
    let c = fuzzy_score("sc", "point/scale");
    let d = fuzzy_score("sc", "describe");
    let e = fuzzy_score("ps", "PointScale");
    check(mem_sys::local_alloc_count() == 0, "fuzzy_score allocated");
    check(a > b && c > d && e > fuzzy_score("ps", "perhaps"), &format!("{a:?} {b:?} {c:?} {d:?} {e:?}"));
    check(fuzzy_score("xyz", "Transform").is_none() && fuzzy_match("TRF", "transform") && !fuzzy_match("ft", "transform"), "matching");
    // the later word start is taken only when the rest still matches after it
    check(fuzzy_score("ab", "xab_a").is_some(), "lookahead broke a match");
}

/// Text rows are kept least recently used first out, up to `set_text_panes`.
fn text_rows_lru() {
    let mut ui = new_ui(None);
    ui.set_text_panes(2);
    let texts = ["a\nb", "c\nd", "e\nf"];
    let first = ui.text_rows(None, texts[0]);
    ui.text_rows(None, texts[1]);
    // reading the first again keeps it over the second when a third arrives
    check(Rc::ptr_eq(&first, &ui.text_rows(None, texts[0])), "a kept text walked again");
    ui.text_rows(None, texts[2]);
    check(Rc::ptr_eq(&first, &ui.text_rows(None, texts[0])), "the most recently used text was dropped");
    ui.destroy();
}

fn window_pxui_focused_text_field_warm_ime() {
    let mut ui = new_ui(Some(11));
    let mut build = |ui: &mut Ui| {
        ui.panel("editor", &pxui_core::ui::Overlay::DEFAULT.w_px(400.0).name("editor"), &mut |ui| {
            assert!(ui.text_field("Text", "café track 10").is_none());
            // Force arena growth after the editor captures its text ranges.
            for i in 0..128 {
                let b = ui.node_keyed(100 + i, Node::DEFAULT);
                let payload = [i; 32];
                ui.canvas(&b, move |_, _| { std::hint::black_box(payload); });
            }
        });
    };
    ui.frame(&keyboard_frame(vec![], vec![]), &mut build);
    ui.frame(&keyboard_frame(vec![], vec![key_down(Key::Tab)]), &mut build);
    check(ui.text_input_focused(), "Tab did not focus the text field");
    ui.frame(&keyboard_frame(vec![], vec![
        key_down(Key::Shift), key_down(Key::ArrowLeft), Event::KeyReleased(Key::Shift),
        Event::TextEditing { text: "é".into(), start: 0, length: 1 },
    ]), &mut build);
    let mut frame = keyboard_frame(vec![], vec![]);
    mem_sys::local_reset();
    for tick in 0..80 {
        frame.input.t = 1.0 + tick as f64 / 60.0;
        frame.input.size.0 = 500 + tick % 2;
        let before = mem_sys::local_alloc_count();
        ui.frame(&frame, &mut build);
        let allocations = mem_sys::local_alloc_count() - before;
        if tick >= 10 { check(allocations == 0, "focused text field allocated on a warm frame"); }
        check(ui.text_input_focused(), "warm rebuild lost text focus");
        let ((_, _, w, h), caret) = ui.output().platform.ime.expect("focused field must publish IME geometry");
        check(w > 0 && h > 0 && caret >= 0 && caret <= w, "invalid IME caret geometry");
    }
    // Selection and composition must survive the borrowed paint path; committing replaces the selection.
    let mut committed = None;
    ui.frame(&keyboard_frame(vec![], vec![Event::TextInput("é".into())]), &mut |ui| {
        ui.panel("editor", &pxui_core::ui::Overlay::DEFAULT.w_px(400.0).name("editor"), &mut |ui| {
            committed = ui.text_field("Text", "café track 10");
        });
    });
    check(committed.as_deref() == Some("café track 1é"), "IME commit lost the selection");
    ui.destroy();
}

fn window_pxui_keyboard_signal_reuses_routing_storage() {
    let mut ui = new_ui(Some(11));
    let button = Cell::new(None);
    let clicks = Cell::new(0);
    let mut build = |ui: &mut Ui| {
        let node = ui.node("button".into(), Node::DEFAULT.flags(Flags::CLICKABLE | Flags::TAB_STOP).w(Size::Px(120.0)).h(Size::Px(32.0)));
        let state = ui.signal(&node);
        check(state.keys.is_empty(), "scalar signal copied key events");
        clicks.set(clicks.get() + i32::from(state.clicked));
        button.set(Some(node));
    };
    ui.frame(&keyboard_frame(vec![], vec![]), &mut build);
    ui.focus_box(&button.get().unwrap());
    let mut frame = keyboard_frame(vec![], vec![key_down(Key::Shift), key_down(Key::Space), Event::KeyReleased(Key::Space), Event::KeyReleased(Key::Shift)]);
    for tick in 0..60 {
        frame.input.t = 1.0 + tick as f64 / 60.0;
        mem_sys::local_reset();
        ui.frame(&frame, &mut build);
        if tick >= 5 { check(mem_sys::local_alloc_count() == 0, "warm numeric keyboard routing/state allocated"); }
        let events = ui.key_events_ref(&button.get().unwrap());
        check(events.len() == 4 && events[1].1.contains(&Key::Shift) && !events[2].1.contains(&Key::Space), "borrowed event modifiers changed");
    }
    check(clicks.get() == 60, "keyboard activation lost clicks");
    let owned = ui.signal_owned(&button.get().unwrap());
    check(owned.clicked && owned.keys.len() == 4, "legacy owned signal lost key events");
    let old = button.get().unwrap();
    ui.frame(&keyboard_frame(vec![], vec![]), &mut |_| {});
    check(ui.signal_owned(&old).keys.is_empty() && ui.key_events_ref(&old).is_empty(), "retired node retained routed input");
    ui.destroy();
}

/// U2b.8: `state`/`set_state` through a gone node's handle (the previous frame's) neither read nor write the slot: the node that takes
/// the slot keeps its own state.
fn state_on_gone_slot_is_ignored() {
    let mut ui = new_ui(None);
    let mut gone = None;
    ui.frame(&frame_at(vec![], 1.0, 0.0, vec![]), &mut |ui| { let a = ui.node_keyed(11, Node::DEFAULT); ui.set_state(&a, 5); gone = Some(a); });
    let gone = gone.unwrap();
    // the frame that stops declaring it still holds it while building; from the next one the handle is gone
    ui.frame(&frame_at(vec![], 1.0, 0.1, vec![]), &mut |_| {});
    let mut reused = false;
    for k in 2..6 {
        ui.frame(&frame_at(vec![], 1.0, k as f64 * 0.1, vec![]), &mut |ui| {
            let b = ui.node_keyed(22 + k, Node::DEFAULT);
            check(ui.state(&gone, -1) == -1, "a gone node's handle reads the default");
            ui.set_state(&gone, 9);
            check(ui.state(&b, 0) == 0, "the stale write reached the node that took the slot");
            reused |= b.box_slot == gone.box_slot;
        });
    }
    check(reused, "a later node took the gone node's slot (the case the stale write corrupted)");
    ui.destroy();
}

fn selectable_read_only_text_uses_wrapped_glyphs_and_editor_commands() {
    use pxui_core::a11y::{A11yAction, Action, state};
    const TEXT: &str = "alpha bravo charlie delta";
    for (platform, command) in [(input::Platform::Apple, Key::Meta), (input::Platform::Other, Key::Ctrl)] {
        let mut ui = Ui::create(platform, Some(12.0), golden_text());
        ui.set_a11y(true);
        let (handle, selected, row_context, text_context) = (Cell::new(None), Cell::new(None), Cell::new(false), Cell::new(false));
        let mut build = |ui: &mut Ui| {
            let row = ui.node("row".into(), Node::DEFAULT.flags(Flags::CAPTURE_UNCLAIMED));
            ui.within(&row, &mut |ui| {
                let style = Label::BODY.size(12.0).wrap().w_px(55.0).line_height(16.0);
                let label = ui.label_styled(TEXT, style.fields(), false).unwrap();
                selected.set(ui.selectable_text(&label));
                text_context.set(text_context.get() || pxui_core::ui_text::context_clicked(&ui.signal(&label)));
                handle.set(Some(label));
            });
            row_context.set(row_context.get() || pxui_core::ui_text::context_clicked(&ui.signal(&row)));
        };
        let mut step = |ui: &mut Ui, time, events| { ui.frame(&frame_at(vec![], 1.0, time, events), &mut build); };
        step(&mut ui, 0.0, vec![]);
        let r = ui.rect(&handle.get().unwrap());
        assert!(r.h >= 3.0 * 16.0, "{r:?}");
        let start = (r.x as i64 + 1, r.y as i64 + 8);
        let end = (r.x as i64 + 50, r.y as i64 + 24);
        let secondary = || vec![Event::PointerPressed(MouseButton::RightButton, pointer(start)), Event::PointerReleased(MouseButton::RightButton, pointer(start))];
        let visible = |ui: &Ui| ui.output().draw[0].instances.iter().filter(|i| i.kind == pxui_types::draw::kind::RECT).count();
        let before = visible(&ui);
        step(&mut ui, 0.5, secondary());
        assert!(row_context.get() && !text_context.get(), "unselected text let the row capture its context press");
        let mut lines = Vec::new();
        ui.label_range_rects(&handle.get().unwrap(), [2, 11], &mut |line| lines.push(line));
        assert!(matches!(&lines[..], [first, second] if first.x > 0.0 && second.x == 0.0 && second.y - first.y == 16.0), "{lines:?}");
        step(&mut ui, 1.0, vec![press(start)]);
        assert_eq!(ui.output().platform.cursor, Some(Cursor::Text));
        step(&mut ui, 1.1, vec![move_to(end), release(end)]);
        let [a, b] = selected.get().unwrap();
        assert!(TEXT[a..b].starts_with("alpha bravo"), "{a}..{b}");
        assert!(visible(&ui) >= before + 2, "selection must paint across the two visual rows");
        assert!(!ui.text_input_focused());

        step(&mut ui, 2.0, vec![press(start), release(start)]);
        step(&mut ui, 2.1, vec![press(start), release(start)]);
        assert_eq!(selected.get(), Some([0, 5]));
        step(&mut ui, 2.2, vec![key_down(Key::Shift), key_down(Key::ArrowRight), Event::KeyReleased(Key::Shift)]);
        assert_eq!(selected.get(), Some([0, 6]));
        step(&mut ui, 2.3, vec![Event::Paste("no".into()), Event::TextInput("no".into()), key_down(Key::Backspace)]);
        assert_eq!(selected.get(), Some([0, 6]));
        step(&mut ui, 2.4, vec![key_down(command), key_down(kc('c')), Event::KeyReleased(command)]);
        assert_eq!(ui.output().platform.clipboard.as_deref(), Some("alpha "));
        step(&mut ui, 2.5, secondary());
        assert!(text_context.get(), "selected text received its context press");

        let tree = ui.output().a11y;
        let node = tree.nodes.iter().find(|n| tree.str(n.name) == TEXT).unwrap();
        assert_eq!(tree.value_text(node), TEXT);
        assert_eq!(node.selection, (0, 6));
        assert_eq!(node.states & (state::SELECTABLE_TEXT | state::READ_ONLY | state::EDITABLE), state::SELECTABLE_TEXT | state::READ_ONLY);
        ui.inject_a11y(&[A11yAction { id: node.id, action: Action::Select, payload: 6.0, end: 11.0 }]);
        step(&mut ui, 2.6, vec![]);
        assert_eq!(selected.get(), Some([6, 11]));
        let idle = frame_at(vec![], 1.0, 3.0, vec![]);
        for i in 0..10 {
            mem_sys::local_reset();
            ui.frame(&idle, &mut build);
            if i > 1 { assert_eq!(mem_sys::local_alloc_count(), 0); }
        }
    }
}

fn virtual_read_only_text_selection_survives_scrolling_and_streaming() {
    let mut ui = Ui::create(input::Platform::Other, Some(12.0), golden_text());
    let labels = [const { Cell::new(None) }; 24];
    let second_label = Cell::new(None);
    let list = Cell::new(None);
    let last = Cell::new("stream");
    let revision = Cell::new(0);
    let row_text = |i| match i {
        0 => "alpha\nbravo",
        23 => last.get(),
        _ => "middle",
    };
    let mut build = |ui: &mut Ui| {
        let scroll = ui.list("rows", labels.len(), 40.0, &mut |ui, i| {
            let style = Label::BODY.size(12.0).w_px(100.0);
            let text = if i == 0 { "alpha" } else { row_text(i) };
            let label = ui.label_styled(text, style.fields(), false).unwrap();
            ui.selectable_row_text(&label, 0);
            labels[i].set(Some(label));
            if i == 0 {
                let other = ui.label_styled("bravo", style.fields(), false).unwrap();
                ui.selectable_row_text(&other, 6);
                second_label.set(Some(other));
            }
        });
        list.set(Some(scroll));
        ui.copy_selected_rows(&scroll, labels.len(), revision.get(), &mut |i, out| { out.push_str(row_text(i)); true }, None);
    };
    let frame = |time, events| {
        let mut frame = frame_at(vec![], 1.0, time, events);
        frame.input.size = (220, 160);
        frame
    };
    let mut step = |ui: &mut Ui, time, events| { ui.frame(&frame(time, events), &mut build); };
    let copy = || vec![key_down(Key::Ctrl), key_down(kc('c')), Event::KeyReleased(Key::Ctrl)];
    let point = |ui: &Ui, label: Handle, right: bool| {
        let rect = ui.rect(&label);
        assert!(rect.h > 0.0, "{rect:?}");
        ((rect.x + if right { rect.w - 1.0 } else { 1.0 }) as i64, (rect.y + rect.h / 2.0) as i64)
    };
    step(&mut ui, 0.0, vec![]);
    let start = point(&ui, labels[0].get().unwrap(), false);
    let end = point(&ui, labels[1].get().unwrap(), true);
    step(&mut ui, 1.0, vec![press(start), move_to(end), release(end)]);
    step(&mut ui, 1.1, copy());
    assert_eq!(ui.output().platform.clipboard.as_deref(), Some("alpha\nbravo\nmiddle"));
    let bravo = point(&ui, second_label.get().unwrap(), false);
    step(&mut ui, 2.0, vec![press(end), move_to(bravo), release(bravo)]);
    step(&mut ui, 2.1, copy());
    assert_eq!(ui.output().platform.clipboard.as_deref(), Some("bravo\nmiddle"));

    step(&mut ui, 3.0, vec![press(start)]);
    step(&mut ui, 3.05, vec![move_to((end.0, 192))]);
    let scroll = list.get().unwrap();
    assert!(ui.scroll_offset(&scroll) > 0.0, "dragging below the pane scrolls without a wheel");
    let first = labels[0].get().unwrap();
    ui.set_scroll_offset(&scroll, f32::MAX);
    step(&mut ui, 3.1, vec![]);
    assert_eq!(ui.rect(&first).h, 0.0, "the anchor's label retired");
    last.set("stream grows");
    step(&mut ui, 3.15, vec![]);
    let end = point(&ui, labels[23].get().unwrap(), true);
    step(&mut ui, 3.2, vec![move_to(end), release(end)]);
    last.set("stream grows again");
    step(&mut ui, 3.3, copy());
    let expected = ["alpha\nbravo", &["middle"; 22].join("\n"), "stream grows"].join("\n");
    assert_eq!(ui.output().platform.clipboard.as_deref(), Some(expected.as_str()));

    for _ in 0..10 {
        mem_sys::local_reset();
        step(&mut ui, 4.0, vec![]);
        assert_eq!(mem_sys::local_alloc_count(), 0);
    }
    revision.set(1);
    step(&mut ui, 5.0, copy());
    assert_eq!(ui.output().platform.clipboard.as_deref(), None, "reassigned row indices invalidate selection");
}

fn read_only_text_drag_can_scroll_back_from_the_following_tail() {
    let mut ui = Ui::create(input::Platform::Other, Some(12.0), golden_text());
    let tail = Cell::new(None);
    let list = Cell::new(None);
    let mut build = |ui: &mut Ui| {
        let section = pxui_types::ui::SectionList::new(50).row_h(40.0).measured().follow_end(true);
        list.set(Some(ui.section_list("rows", &section, None, false, &mut |ui, i, _| {
            let label = ui.label_styled("message", Label::BODY.fields(), false).unwrap();
            ui.selectable_row_text(&label, 0);
            if i == 49 { tail.set(Some(label)); }
        })));
    };
    let mut step = |time, events| {
        let mut frame = frame_at(vec![], 1.0, time, events);
        frame.input.size = (220, 160);
        ui.frame(&frame, &mut build);
        let rect = ui.rect(&tail.get().unwrap());
        (rect, ui.scroll_offset(&list.get().unwrap()))
    };
    let (tail, offset) = step(1.0, vec![]);
    let start = ((tail.x + 4.0) as i64, (tail.y + tail.h / 2.0) as i64);
    assert!(offset > 0.0 && tail.h > 0.0);
    step(1.01, vec![press(start)]);
    let (_, dragged) = step(1.06, vec![move_to((start.0, -40))]);
    assert!(dragged < offset, "edge scrolling must move away from the followed tail");
}

fn idle_focus_events_only_build_for_ui_changes() {
    let mut ui = new_ui(None);
    let mut build = |ui: &mut Ui| { ui.text_field("Name", ""); };
    ui.frame(&keyboard_frame(vec![], vec![]), &mut build);
    let loss = Event::FocusLost;
    let gain = Event::FocusGained;
    assert!(!ui.wants_frame(std::slice::from_ref(&loss), 2.0));
    assert!(!ui.wants_frame(std::slice::from_ref(&gain), 2.0));
    assert!(ui.wants_frame(&[gain.clone(), key_down(Key::Tab)], 2.0));

    ui.focus_box(&ui.input_box().unwrap());
    ui.frame(&keyboard_frame(vec![], vec![]), &mut build);
    assert!(ui.text_input_focused());
    assert!(ui.wants_frame(std::slice::from_ref(&loss), 2.0));
    let focused = ui.draw_revision();
    ui.frame(&keyboard_frame(vec![], vec![loss.clone()]), &mut build);
    assert!(!ui.text_input_focused());
    assert_ne!(ui.draw_revision(), focused);

    let field = ui.input_box().unwrap();
    let rect = ui.rect(&field);
    let point = (f64::from(rect.x + rect.w * 0.5), f64::from(rect.y + rect.h * 0.5));
    let mut hovered = keyboard_frame(vec![], vec![Event::PointerMoved(point)]);
    hovered.input.pointer = point;
    ui.frame(&hovered, &mut build);
    assert!(ui.wants_frame(std::slice::from_ref(&loss), 2.0));
    hovered.input.events = vec![loss];
    ui.frame(&hovered, &mut build);
    assert!(ui.wants_frame(&[gain], 2.0));
    ui.destroy();
}

pub const CASES: &[(&str, fn())] = &[
    ("idle_focus_events_only_build_for_ui_changes", idle_focus_events_only_build_for_ui_changes),
    ("read_only_text_drag_can_scroll_back_from_the_following_tail", read_only_text_drag_can_scroll_back_from_the_following_tail),
    ("virtual_read_only_text_selection_survives_scrolling_and_streaming", virtual_read_only_text_selection_survives_scrolling_and_streaming),
    ("selectable_read_only_text_uses_wrapped_glyphs_and_editor_commands", selectable_read_only_text_uses_wrapped_glyphs_and_editor_commands),
    ("state_on_gone_slot_is_ignored", state_on_gone_slot_is_ignored),
    ("menu_padding_name_and_the_current_choice", menu_padding_name_and_the_current_choice),
    ("line_box_glyphs_keep_their_half_leading", line_box_glyphs_keep_their_half_leading),
    ("paint_text_at_is_the_layout_top_and_measure_baseline_the_first_baseline", paint_text_at_is_the_layout_top_and_measure_baseline_the_first_baseline),
    ("line_box_fades_inherited_and_inline_colors", line_box_fades_inherited_and_inline_colors),
    ("window_pxui_keyboard_signal_reuses_routing_storage", window_pxui_keyboard_signal_reuses_routing_storage),
    ("window_pxui_focused_text_field_warm_ime", window_pxui_focused_text_field_warm_ime),
    ("text_rows_lru", text_rows_lru),
    ("fuzzy_score_ranks", fuzzy_score_ranks),
    ("dirty_ranges_merge_closest", dirty_ranges_merge_closest),
    ("window_pxui_typography", window_pxui_typography),
    ("numeric_painter_prepares_unseen_digits", numeric_painter_prepares_unseen_digits),
    ("window_pxui_keyboard", window_pxui_keyboard),
    ("window_pxui_input", window_pxui_input),
];

/// A line box places its first baseline its half-leading below its line's top: the glyphs of one line centred in a 30-point box sit
/// where they sit whatever the line height (a 12-point heading given its row's height as its line height no longer jumps up by half
/// the difference), and a box as tall as one 30-point line draws them there too.
fn line_box_glyphs_keep_their_half_leading() {
    let mut ui = new_ui(None);
    let frame = frame_at(vec![], 2.0, 0.0, vec![]);
    let glyphs = |ui: &mut Ui, line_height: f32, h: Size| {
        let mut rect = Rect::default();
        ui.frame(&frame, &mut |ui| {
            let node = ui.node("t".into(), Node::DEFAULT.w(Size::Px(200.0)).h(h));
            check(ui.text_line_box(&node, "Hgx", &pxui_text::Style { size: 12.0, line_height, ..Default::default() }, &[]), "a line box");
            rect = ui.rect(&node);
        });
        let rects: Vec<[f32; 4]> = ui.output().draw[0].instances.iter().filter(|i| i.kind == pxui_types::draw::kind::MASK).map(|i| i.rect).collect();
        (rect.h, rects)
    };
    let (_, natural) = glyphs(&mut ui, 30.0, Size::Px(30.0));
    check(natural.len() == 3, "three glyphs");
    let layouts = ui.text_layout_count();
    let (_, repeated) = glyphs(&mut ui, 30.0, Size::Px(30.0));
    check(repeated == natural && ui.text_layout_count() == layouts, "reusing the fixed line box changed its glyphs or reshaped it");
    // whole-point half-leadings land exactly; 16.8 floors 1.4 points of it, so it may sit up to a point higher
    for line_height in [12.0, 14.0, 20.0, 24.0, 16.8] {
        let (_, at) = glyphs(&mut ui, line_height, Size::Px(30.0));
        let close = at.len() == 3 && at.iter().zip(&natural).all(|(a, b)| a[0] == b[0] && (0.0..=1.0).contains(&(b[1] - a[1])) && a[3] - a[1] == b[3] - b[1]);
        check(close && (line_height == 16.8 || at == natural), &format!("line height {line_height} moved the glyphs: {at:?} vs {natural:?}"));
    }
    let (h, fit) = glyphs(&mut ui, 30.0, Size::Fit);
    check(h == 30.0 && fit == natural, &format!("a 30-point line's own box: {h} {fit:?} vs {natural:?}"));
    // the em box centred in the 30-point box: the cap height of the golden face around its middle
    let top = natural[0][1];
    check((9.0..=12.0).contains(&top), &format!("centred glyph top {top}"));
}

/// `Paint::text_styled`/`text_spans` (and so `label`, `chars`) take the layout's top: the first baseline sits `Metrics::baseline` below `at`, whatever the
/// line height, and a line box of the same style puts its glyphs on the same pixels as `text_spans` at the line's top.
fn paint_text_at_is_the_layout_top_and_measure_baseline_the_first_baseline() {
    let mut ui = new_ui(None);
    let frame = frame_at(vec![], 2.0, 0.0, vec![]);
    let mask = |ui: &Ui| -> Vec<[f32; 4]> { ui.output().draw[0].instances.iter().filter(|i| i.kind == pxui_types::draw::kind::MASK).map(|i| i.rect).collect() };
    let mut on_baseline = Vec::new();
    for line_height in [0.0, 12.0, 14.0, 20.0, 24.0, 16.8, 30.0] {
        let style = pxui_text::Style { size: 12.0, line_height, ..Default::default() };
        // `at = 40 - measure().baseline` puts the first baseline on y = 40 for every line height
        ui.frame(&frame, &mut |ui| {
            let b = ui.box_("measured", BoxOpts::default().w(Size::Px(200.0)).h(Size::Px(60.0)).at((0.0, 0.0)));
            ui.draw(&b, move |paint, _| {
                let baseline = paint.text_metrics(&style, 0.0, "Hgx").baseline;
                paint.text_styled((0.0, 40.0 - baseline), &style, 0.0, None, "Hgx");
            });
        });
        let glyphs = mask(&ui);
        check(glyphs.len() == 3, "three glyphs");
        on_baseline.push(glyphs);
    }
    for glyphs in &on_baseline[1..] {
        check(*glyphs == on_baseline[0], &format!("the first baseline moved with the line height: {glyphs:?} vs {:?}", on_baseline[0]));
    }
    // the same style in a line box as tall as its line, and drawn at that line's top, lands on the same pixels
    for line_height in [14.0, 20.0, 24.0, 30.0] {
        let style = pxui_text::Style { size: 12.0, line_height, ..Default::default() };
        let mut painted = Vec::new();
        for painter in 0..3 {
            ui.frame(&frame, &mut |ui| {
                let b = ui.box_("painted", BoxOpts::default().w(Size::Px(200.0)).h(Size::Px(line_height)).at((0.0, 0.0)));
                if painter == 0 {
                    ui.text_line_box(&b, "Hgx", &style, &[]);
                } else {
                    ui.draw(&b, move |paint, _| match painter {
                        1 => { paint.text_spans((0.0, 0.0), &style, 0.0, None, "Hgx", &[]); }
                        _ => { paint.text_styled((0.0, 0.0), &style, 0.0, None, "Hgx"); }
                    });
                }
            });
            painted.push(mask(&ui));
        }
        check(painted[0].len() == 3 && painted[0] == painted[1] && painted[0] == painted[2], &format!("line height {line_height}: line box {:?}, text_spans {:?}, text_styled {:?}", painted[0], painted[1], painted[2]));
    }
    ui.destroy();
}

fn line_box_fades_inherited_and_inline_colors() {
    use pxui_core::geom::Rgba;
    use pxui_text::TextSpan;
    use pxui_types::draw::kind;
    let mut ui = new_ui(None);
    let style = pxui_text::Style { size: 14.0, line_height: 20.0, ..Default::default() };
    let span = { let mut record = TextSpan::new(1, 2); record.flags = TextSpan::COLOR | TextSpan::BACKGROUND | TextSpan::UNDERLINE; record.color = Rgba::rgba(5, 6, 7, 201); record.background = Rgba::rgba(10, 20, 30, 100); record.underline = Rgba::rgba(50, 60, 70, 90); record };
    let mut build = |ui: &mut Ui| {
        let handle = ui.node_ref("line", &Node::DEFAULT.w(Size::Px(100.0)).h(Size::Px(20.0)).look(Look::NONE.text(Rgba::rgb(200, 10, 20)).opacity(0.5)));
        assert!(ui.text_line_box(&handle, "AB", &style, &[span]));
    };
    let frame = frame_at(vec![], 2.0, 0.0, vec![]);
    ui.frame(&frame, &mut build);
    ui.frame(&frame, &mut build);
    mem_sys::local_reset();
    ui.frame(&frame, &mut build);
    assert_eq!(mem_sys::local_alloc_count(), 0);
    let drawn: Vec<_> = ui.output().draw[0].instances.iter()
        .map(|i| (i.kind, i.color)).collect();
    assert_eq!(drawn, [
        (kind::RECT, [10, 20, 30, 50]),
        (kind::MASK, [200, 10, 20, 128]),
        (kind::MASK, [5, 6, 7, 101]),
        (kind::RECT, [50, 60, 70, 45]),
    ]);
    ui.destroy();
}

/// `Menu::padding` moves the first row down and grows the sheet by twice the change; `Menu::name` names the sheet (none without, never the
/// key); a `MenuItem::selected` row reads CHECKED and SELECTED and the built-in row shows the theme's `checked` menu look.
fn menu_padding_name_and_the_current_choice() {
    use pxui_core::a11y::state as st;
    const ITEMS: [MenuItem; 2] = [MenuItem::new("4 GB"), MenuItem::new("8 GB").selected(true)];
    let mut ui = new_ui(None);
    ui.set_a11y(true);
    let seen = |ui: &mut Ui, menu: Menu<'static>| {
        for _ in 0..2 { ui.frame(&frame_at(vec![], 1.0, 0.0, vec![]), &mut |ui| { ui.menu("sizes".into(), pxui_types::geom::Point::new(20.0, 20.0), &ITEMS, &menu); }); }
        let tree = ui.output().a11y;
        let sheet = *tree.nodes.iter().find(|n| n.role == Role::Menu).expect("the sheet");
        let row = |name: &str| *tree.nodes.iter().find(|n| n.role == Role::MenuItem && tree.str(n.name) == name).expect("a row");
        (tree.str(sheet.name).to_owned(), sheet.rect, row("4 GB"), row("8 GB"))
    };
    let (name, sheet, plain, current) = seen(&mut ui, Menu::DEFAULT);
    check(name.is_empty(), &format!("an unnamed menu is named {name:?}"));
    check(plain.states & (st::CHECKED | st::SELECTED) == 0 && current.states & (st::CHECKED | st::SELECTED) == st::CHECKED | st::SELECTED, "the current choice's states");
    let b = ui.box_of_a11y(current.id).expect("the current row's node");
    let checked = ui.theme().menu.checked;
    check(ui.node_mut(&b).look == checked, "the built-in row shows the theme's checked menu look");
    let (named, roomy, first, _) = seen(&mut ui, Menu::DEFAULT.padding(10.0).name("Cache size"));
    check(named == "Cache size", &format!("the named menu is {named:?}"));
    check(first.rect.y - plain.rect.y == 4.0 && roomy.h - sheet.h == 8.0, &format!("padding 10: rows {} -> {}, sheet {} -> {}", plain.rect.y, first.rect.y, sheet.h, roomy.h));
}
