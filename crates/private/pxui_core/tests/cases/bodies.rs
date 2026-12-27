//! Widget bodies: a theme names a body per widget kind, behaviour (value, input, accessibility) stays the engine's, and what
//! behaviour needs of the structure it reads from the body's parts. Proof bodies: a checkbox for the toggle, a round 24-point
//! thumb for the slider, a taller track for progress. The default bodies' bytes are `bodies_default_identical` (pxui_gallery).
use crate::support::*;
use input::{Event, Key};
use pxui_core::a11y::{state, Role};
use pxui_core::ui::*;
use std::cell::Cell;

/// A toggle as a checkbox: a 12-point box at the row's start is the hit area, the label after it.
fn checkbox_body(ui: &mut Ui, c: &ToggleConfig, _track: Option<&States>, _knob: Option<&States>, label: &str) {
    let t = ui.theme();
    let (look, boxes) = (*t.toggle.pick(c.state), t.checkbox);
    ui.set_look(&c.row, look, c.state);
    ui.node_mut(&c.row).inset = Edges::ZERO.l(24.0);
    ui.text(&c.row, shown(label));
    let b = ui.part(Part::HIT, Node::DEFAULT.at(6.0, 6.0).w(Size::Px(12.0)).h(Size::Px(12.0)));
    ui.style(&b, &boxes, State::default().hovered(c.state.hovered).checked(c.on));
}

/// A slider with a round 24-point thumb on a 4-point rail.
fn round_body(ui: &mut Ui, c: &SliderConfig, _label: &str) {
    let t = ui.theme();
    let (rail, fill, thumb) = (t.separator.idle, t.mark.idle, t.slider);
    ui.part(Part::RAIL, Node::DEFAULT.h(Size::Px(4.0)).look(rail));
    ui.node("fill".into(), Node::DEFAULT.w(Size::Pct(c.fraction)).h(Size::Px(4.0)).look(fill));
    let lane = ui.node("lane".into(), Node::DEFAULT.h(Size::Px(24.0)).axis(Axis::Row));
    let inside = ui.enter(&lane);
    ui.node("before".into(), Node::DEFAULT.h(Size::Px(1.0)).grow(c.fraction));
    let th = ui.part(Part::THUMB, Node::DEFAULT.w(Size::Px(24.0)).h(Size::Px(24.0)).look(Look::NONE.radii([12.0; 4])));
    ui.style(&th, &thumb, c.state);
    ui.node("after".into(), Node::DEFAULT.h(Size::Px(1.0)).grow(1.0 - c.fraction));
    ui.leave(inside);
}

/// A progress row with an 8-point track and a half-width bar.
fn tall_body(ui: &mut Ui, c: &ProgressConfig, label: &str) {
    let t = ui.theme();
    let (track, bar) = (t.progress.idle, t.mark.idle);
    ui.text(&c.row, shown(label));
    let tr = ui.part(Part::TRACK, Node::DEFAULT.flags(Flags::CLIP).h(Size::Px(8.0)).look(track));
    let inside = ui.enter(&tr);
    match c.value {
        Some(v) => {
            ui.node("fill".into(), Node::DEFAULT.w(Size::Pct(v)).h(Size::Grow).look(bar));
        }
        None => {
            ui.part(Part::BAR, Node::DEFAULT.w(Size::Pct(0.5)).h(Size::Grow).look(bar));
        }
    }
    ui.leave(inside);
}

fn frame(t: f64, events: Vec<Event>) -> input::frame::Frame {
    frame_at(vec![], 1.0, t, events)
}

fn tree_node(ui: &Ui, role: Role, name: &str) -> pxui_core::a11y::A11yNode {
    let tree = ui.output().a11y;
    *tree.nodes.iter().find(|n| n.role == role && tree.str(n.name) == name).unwrap_or_else(|| panic!("no {role:?} {name}"))
}

fn mid(r: pxui_core::geom::Rect, dx: f32) -> (i64, i64) {
    ((r.x + dx) as i64, (r.y + r.h / 2.0) as i64)
}

/// A UI whose toggle body is the checkbox when `checkbox` (registered by name, picked by the theme), the default otherwise.
fn toggle_ui(checkbox: bool) -> Ui {
    let mut ui = new_ui(None);
    ui.set_a11y(true);
    if checkbox {
        let id = ui.register_toggle_body("checkbox", checkbox_body);
        let mut theme = *ui.theme();
        theme.body.toggle = id;
        ui.set_theme(theme);
    }
    ui
}

/// The toggle's role, name, actions and the states a user can see: what a body must not change.
fn toggle_facts(ui: &Ui) -> (Role, u32, u32) {
    let n = tree_node(ui, Role::Toggle, "Animate");
    (n.role, n.actions, n.states & (state::CHECKABLE | state::CHECKED | state::FOCUSED))
}

/// Click, keyboard and accessibility state are the default body's; only the structure and where the press lands differ.
pub fn toggle_checkbox_body() {
    let mut runs = Vec::new();
    for checkbox in [false, true] {
        let mut ui = toggle_ui(checkbox);
        let on = Cell::new(false);
        let mut build = |ui: &mut Ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| on.set(ui.toggle("Animate", on.get()))); };
        let mut t = 0.0;
        let mut step = |ui: &mut Ui, e: Vec<Event>| {
            t += 0.1;
            ui.frame(&frame(t, e), &mut build);
        };
        for _ in 0..2 {
            step(&mut ui, vec![]);
        }
        let row = tree_node(&ui, Role::Toggle, "Animate").rect;
        let (switch, boxed) = (mid(row, row.w - 20.0), mid(row, 12.0));
        let (hit, miss) = if checkbox { (boxed, switch) } else { (switch, boxed) };
        let mut click = |ui: &mut Ui, p: (i64, i64)| {
            for e in [vec![move_to(p)], vec![press(p)], vec![release(p)], vec![]] {
                step(ui, e);
            }
        };
        click(&mut ui, miss);
        check(!on.get(), &format!("checkbox {checkbox}: a press outside the body's hit area toggled"));
        click(&mut ui, hit);
        check(on.get(), &format!("checkbox {checkbox}: a press on the body's hit area did not toggle"));
        let after_click = toggle_facts(&ui);
        check(after_click.2 & state::CHECKED != 0, "the tree does not show it checked");
        step(&mut ui, vec![Event::KeyPressed(Key::Tab)]);
        step(&mut ui, vec![Event::KeyPressed(Key::Space)]);
        step(&mut ui, vec![]);
        check(!on.get(), &format!("checkbox {checkbox}: Space did not toggle it back"));
        let after_key = toggle_facts(&ui);
        // warm frames allocate nothing, with the override too
        mem_sys::local_reset();
        let before = mem_sys::local_alloc_count();
        for _ in 0..20 {
            step(&mut ui, vec![]);
        }
        check(mem_sys::local_alloc_count() == before, &format!("checkbox {checkbox}: warm frames allocated"));
        let instances = ui.output().draw[0].instances.to_vec();
        runs.push((after_click, after_key, instances));
        ui.destroy();
    }
    check(runs[0].0 == runs[1].0 && runs[0].1 == runs[1].1, &format!("accessibility facts differ: {:?} {:?}", (runs[0].0, runs[0].1), (runs[1].0, runs[1].1)));
    check(runs[0].2 != runs[1].2, "the checkbox body drew the same as the switch");
}

/// A 24-point thumb: a press at the rail's left end is 0 and at its right end 1, and a drag lands where the thumb's centre goes.
pub fn slider_custom_thumb() {
    let mut ui = new_ui(None);
    ui.set_a11y(true);
    let id = ui.register_slider_body("round", round_body);
    let mut theme = *ui.theme();
    theme.body.slider = id;
    ui.set_theme(theme);
    let v = Cell::new(0.5f32);
    let mut build = |ui: &mut Ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| v.set(ui.slider_result("Level", "Level", v.get(), 0.0..=1.0, &pxui_core::ui::Slider::DEFAULT).1)); };
    let mut t = 0.0;
    let mut step = |ui: &mut Ui, e: Vec<Event>| {
        t += 0.1;
        ui.frame(&frame(t, e), &mut build);
    };
    for _ in 0..3 {
        step(&mut ui, vec![]);
    }
    let r = tree_node(&ui, Role::Slider, "Level").rect;
    let at = |f: f32| mid(r, 12.0 + f * (r.w - 24.0));
    let mut drag = |ui: &mut Ui, from: f32, to: f32| {
        for e in [vec![move_to(at(from))], vec![press(at(from))], vec![move_to(at(to))], vec![release(at(to))], vec![]] {
            step(ui, e);
        }
    };
    drag(&mut ui, 0.0, 0.0);
    check(v.get() < 0.002, &format!("a press at the left end of the rail: {}", v.get()));
    drag(&mut ui, 0.0, 1.0);
    check(v.get() > 0.998, &format!("a drag to the right end: {}", v.get()));
    drag(&mut ui, 1.0, 0.75);
    check((v.get() - 0.75).abs() < 0.002, &format!("a drag to three quarters: {}", v.get()));
    // the thumb is the body's: 24 points wide where the value puts it
    let thumb = ui.part_rect(key_of(key_of(0x2c1b3c6d, "panel"), "Level"), Part::THUMB).expect("the thumb part");
    check(thumb.w == 24.0 && thumb.h == 24.0, &format!("the thumb part is not the body's: {thumb:?}"));
    mem_sys::local_reset();
    let before = mem_sys::local_alloc_count();
    for _ in 0..20 {
        step(&mut ui, vec![]);
    }
    check(mem_sys::local_alloc_count() == before, "warm slider frames allocated");
    ui.destroy();
}

/// `busy_step` sweeps the bar a body built as `Part::BAR` along its `Part::TRACK`, and nothing else (the default body's too).
pub fn busy_step_custom_body() {
    busy_step_with(true);
    busy_step_with(false);
}

fn busy_step_with(custom: bool) {
    let mut ui = new_ui(None);
    ui.set_a11y(true);
    let id = ui.register_progress_body("tall", tall_body);
    let mut theme = *ui.theme();
    theme.body.progress = if custom { id } else { BodyId::DEFAULT };
    ui.set_theme(theme);
    let handles = std::cell::RefCell::new(Vec::new());
    let build = |ui: &mut Ui| {
        ui.view("busy", 1, Size::Px(240.0), Size::Px(100.0), &mut |ui| {
            let mut h = handles.borrow_mut();
            h.clear();
            h.push(ui.progress("Busy", "Busy", None));
            h.push(ui.progress("Done", "Done", Some(0.5)));
        });
    };
    for t in 0..3 {
        ui.frame(&frame(t as f64 * 0.1, vec![]), &mut |ui| build(ui));
    }
    let (busy, done) = (handles.borrow()[0], handles.borrow()[1]);
    let tree = ui.output().a11y;
    let find = |name: &str| *tree.nodes.iter().find(|n| n.role == Role::Progress && tree.str(n.name) == name).expect(name);
    check(find("Busy").states & state::BUSY != 0, "the custom track is not busy in the tree");
    check(find("Done").value == pxui_core::a11y::Value::Number { now: 50.0, min: 0.0, max: 100.0, step: 1.0, text: Default::default() }, "the custom track's number");
    let bar = |ui: &Ui| ui.part_rect(busy.box_key, Part::BAR).expect("the bar part");
    let track = ui.part_rect(busy.box_key, Part::TRACK).expect("the track part");
    check(track.h == if custom { 8.0 } else { 4.0 }, &format!("the track is the body's: {track:?}"));
    ui.frame(&frame(0.4, vec![]), &mut |ui| build(ui));
    check(ui.built_nodes() <= 2, "a kept frame built nodes");
    check(ui.busy_step(&busy, 1.0), "a custom body's bar did not move");
    let first = bar(&ui);
    check(ui.busy_step(&busy, 1.5), "the bar stopped");
    let second = bar(&ui);
    check(first.x != second.x && (first.w - track.w * 0.3).abs() < 0.01, &format!("the bar did not sweep: {first:?} {second:?}"));
    check(!ui.busy_step(&done, 1.0), "a determinate bar moved");
    mem_sys::local_reset();
    let before = mem_sys::local_alloc_count();
    for i in 0..60 {
        ui.busy_step(&busy, 2.0 + i as f64 / 60.0);
    }
    check(mem_sys::local_alloc_count() == before, "animated steps allocated");
    ui.destroy();
}

/// A theme file picks a registered body by name, and `default` the built-in one.
pub fn theme_file_selects_body() {
    let mut ui = new_ui(None);
    let (toggle, slider) = (ui.register_toggle_body("checkbox", checkbox_body), ui.register_slider_body("round", round_body));
    check(toggle == BodyId(1) && slider == BodyId(1), "ids are numbered from 1 per kind");
    check(ui.register_toggle_body("checkbox", checkbox_body) == toggle, "a name registered again keeps its id");
    check(ui.register_toggle_body("second", checkbox_body) == BodyId(2), "the next name is the next id");
    let base = Theme::default();
    let t = ui.parse_theme("toggle.body = checkbox # the box\nslider.body = round\nprogress.body = default\n", &base).expect("a theme with bodies");
    check(t.body == Bodies { toggle, slider, ..Bodies::default() }, &format!("{:?}", t.body));
    check(Theme::parse("toggle.body = default\n", &t).map(|t| t.body.toggle) == Ok(BodyId::DEFAULT), "default needs no registry");
    // keys the file leaves alone keep the base's body, and a token key keeps it too
    check(ui.parse_theme("tokens.density = 0.9\n", &t).map(|t| t.body) == Ok(t.body), "a token key dropped the bodies");
    // the body is a theme field: the theme differs, so a scope under it rebuilds and draws the body
    check(t != base, "a theme with a body equals the default");
    let draw = |theme: &Theme| {
        let mut ui = new_ui(None);
        ui.register_toggle_body("checkbox", checkbox_body);
        for k in 0..2 {
            ui.frame(&frame(k as f64 * 0.1, vec![]), &mut |ui| ui.themed(theme, &mut |ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| { ui.toggle("Animate", true); }); }));
        }
        let drawn = ui.output().draw[0].instances.to_vec();
        ui.destroy();
        drawn
    };
    check(draw(&t) != draw(&base), "a scoped theme's body did not draw");
    // the file's text is not written back: a written theme has no body keys, and parses to the base's bodies
    check(Theme::parse(&t.write(), &base).map(|t| t.body) == Ok(Bodies::default()), "a written theme names bodies");
    ui.destroy();
}

/// A name nobody registered, for the wrong kind or for a kind with no bodies, is a `ThemeError` with its line; nothing is applied.
pub fn unknown_body_is_error() {
    let mut ui = new_ui(None);
    ui.register_toggle_body("checkbox", checkbox_body);
    let base = Theme::default();
    let errors = ui.parse_theme("tokens.density = 0.9\ntoggle.body = nosuch\nprogress.body = checkbox\nslider.body = checkbox\nbutton.body = checkbox\n", &base).expect_err("unknown names parsed");
    let lines: Vec<usize> = errors.iter().map(|e| e.line).collect();
    check(lines == [2, 3, 4, 5], &format!("error lines {lines:?}: {errors:?}"));
    check(errors[0].message.contains("nosuch") && errors[0].message.contains("toggle"), &format!("{:?}", errors[0]));
    check(Theme::parse("toggle.body = checkbox\n", &base).is_err(), "Theme::parse knows no registry");
    check(ui.parse_theme("toggle.body = \n", &base).is_err(), "an empty name parsed");
    // an id from another Ui draws the default body, with no panic
    let mut theme = base;
    theme.body.toggle = BodyId(7);
    ui.set_theme(theme);
    ui.frame(&frame(0.0, vec![]), &mut |ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| { ui.toggle("Animate", true); }); });
    ui.destroy();
}

/// Body ids are per `Ui`: another `Ui` numbers its own names from 1, so a theme carried to it is resolved there by name
/// (`Ui::named_body`, what the library's theme handle does), never by the number: where it registered no such name the built-in body
/// builds, and where it did, its own body.
pub fn a_theme_from_another_ui_never_selects_another_body() {
    let mut a = new_ui(None);
    a.register_toggle_body("checkbox", checkbox_body);
    let second = a.register_toggle_body("second", checkbox_body);
    let mut theme = a.parse_theme("toggle.body = second\n", &Theme::default()).expect("a names its body");
    check(theme.body.toggle == second, "the parse picked the id of its name");
    let mut b = new_ui(None);
    let (other, extra) = (b.register_toggle_body("other", |_, _, _, _, _| panic!("a body of another name ran")), b.register_toggle_body("extra", |_, _, _, _, _| panic!("a body of another name ran")));
    check((other.0, extra.0, second.0) == (1, 2, 2), &format!("ids {other:?} {extra:?} {second:?}: each Ui numbers its own names"));
    check(b.parse_theme("toggle.body = second\n", &Theme::default()).is_err() && b.named_body("toggle", "second").is_none(), "b knows no body second");
    theme.body.toggle = b.named_body("toggle", "second").unwrap_or_default();
    b.set_theme(theme);
    for k in 0..2 {
        b.frame(&frame(k as f64 * 0.1, vec![]), &mut |ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| { ui.toggle("Animate", true); }); });
    }
    let own = b.register_toggle_body("second", checkbox_body);
    check(own.0 == 3 && b.named_body("toggle", "second") == Some(own), "the same name registered in b is b's own id");
    a.destroy();
    b.destroy();
}

/// Registering a name again keeps its id and uses up none: the next new name is the next number. Another `Ui` numbers from 1.
pub fn registering_a_name_again_consumes_no_id() {
    fn nothing(_: &mut Ui, _: &SpinnerConfig, _: &str) {}
    let (mut a, mut b) = (new_ui(None), new_ui(None));
    let kept = a.register_spinner_body("kept_name", nothing);
    check(b.register_spinner_body("other_name", nothing).0 == 1, "b numbers its own names");
    for _ in 0..50 {
        check(a.register_spinner_body("kept_name", nothing) == kept, "a name again in the same Ui keeps its id");
    }
    check(a.register_spinner_body("next_name", nothing).0 == kept.0 + 1, "the repeats used up no ids");
    check(a.register_spinner_body(&"n".repeat(64), nothing).0 == kept.0 + 2, "a 64-byte name registers");
    check(a.register_spinner_body(&"n".repeat(65), nothing) == BodyId::DEFAULT, "a longer name registers nothing");
    a.destroy();
    b.destroy();
}

/// A progress body that draws a ring and builds no track still has its accessible name, number and busy state (on the row).
fn ring_body(ui: &mut Ui, c: &ProgressConfig, label: &str) {
    ui.text(&c.row, shown(label));
    ui.node("ring".into(), Node::DEFAULT.w(Size::Px(16.0)).h(Size::Px(16.0)).look(Look::NONE.border(Look::NONE.fill, 2.0).radii([8.0; 4])));
}

pub fn progress_without_track_keeps_accessibility() {
    let mut ui = new_ui(None);
    ui.set_a11y(true);
    let mut theme = *ui.theme();
    theme.body.progress = ui.register_progress_body("ring", ring_body);
    ui.set_theme(theme);
    for t in 0..2 {
        ui.frame(&frame(t as f64 * 0.1, vec![]), &mut |ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| {
            ui.progress("Busy", "Busy", None);
            ui.progress("Done", "Done", Some(0.25));
        }); });
    }
    let tree = ui.output().a11y;
    let find = |name: &str| *tree.nodes.iter().find(|n| n.role == Role::Progress && tree.str(n.name) == name).unwrap_or_else(|| panic!("no progress {name}"));
    check(find("Busy").states & state::BUSY != 0, "no busy state without a track");
    check(find("Done").value == pxui_core::a11y::Value::Number { now: 25.0, min: 0.0, max: 100.0, step: 1.0, text: Default::default() }, "no number without a track");
    ui.destroy();
}

/// Click, keyboard, returned value and accessibility facts of the widget `(role, name)` with a theme's body installed and with the
/// built-in one; warm frames allocate nothing either way, and the two draw different bytes. `build` reads and writes the cell that
/// stands for the widget's value. Returns nothing: it fails a `check`.
fn swap(kind: &str, install: &dyn Fn(&mut Ui), role: Role, name: &str, key: Key, build: &dyn Fn(&mut Ui, &Cell<i64>)) {
    let mut runs = Vec::new();
    for custom in [false, true] {
        let mut ui = new_ui(None);
        ui.set_a11y(true);
        if custom {
            install(&mut ui);
        }
        let value = Cell::new(0);
        let mut b = |ui: &mut Ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| build(ui, &value)); };
        let mut t = 0.0;
        let mut step = |ui: &mut Ui, e: Vec<Event>| {
            t += 0.1;
            ui.frame(&frame(t, e), &mut b);
        };
        for _ in 0..3 {
            step(&mut ui, vec![]);
        }
        let facts = |ui: &Ui| {
            let n = tree_node(ui, role, name);
            (n.role, n.actions, n.states & (state::CHECKABLE | state::CHECKED))
        };
        let p = mid(tree_node(&ui, role, name).rect, 4.0);
        for e in [vec![move_to(p)], vec![press(p)], vec![release(p)], vec![]] {
            step(&mut ui, e);
        }
        let clicked = (value.get(), facts(&ui));
        step(&mut ui, vec![Event::KeyPressed(Key::Tab)]);
        step(&mut ui, vec![Event::KeyPressed(key)]);
        step(&mut ui, vec![]);
        let keyed = (value.get(), facts(&ui));
        mem_sys::local_reset();
        let before = mem_sys::local_alloc_count();
        for _ in 0..20 {
            step(&mut ui, vec![]);
        }
        check(mem_sys::local_alloc_count() == before, &format!("{kind} custom {custom}: warm frames allocated"));
        runs.push((clicked, keyed, ui.output().draw[0].instances.to_vec()));
        ui.destroy();
    }
    check(runs[0].0 .0 != 0, &format!("{kind}: the click did nothing"));
    check(runs[0].0 == runs[1].0 && runs[0].1 == runs[1].1, &format!("{kind}: behaviour differs: {:?} {:?}", (runs[0].0, runs[0].1), (runs[1].0, runs[1].1)));
    check(runs[0].2 != runs[1].2, &format!("{kind}: the body drew the same bytes"));
}

fn pick(ui: &mut Ui, f: &dyn Fn(&mut Theme, BodyId), register: &dyn Fn(&mut Ui) -> BodyId) {
    let id = register(ui);
    let mut theme = *ui.theme();
    f(&mut theme, id);
    ui.set_theme(theme);
}

/// A pill: a fixed 90 x 20 box with a dot inside, in the caller's look.
fn pill_button(ui: &mut Ui, c: &ButtonConfig, states: &States, _text: &str, _parts: [&str; 3]) {
    let look = *states.pick(c.state);
    let rh = ui.row_height() as f32;
    ui.node_mut(&c.line).h = Size::Px(rh);
    let n = ui.node_mut(&c.row);
    (n.w, n.h) = (Size::Px(90.0), Size::Px(20.0));
    ui.set_look(&c.row, look.radii([10.0; 4]), c.state);
    ui.node("dot".into(), Node::DEFAULT.w(Size::Px(8.0)).h(Size::Px(8.0)).margin(Edges::all(6.0)).look(Look::NONE.fill(look.text)));
}

/// Press, Space, the returned `true`, the role and the name are the default button's; the box is the body's.
pub fn button_pill_body() {
    let hits = |ui: &mut Ui, v: &Cell<i64>| {
        if ui.button("Go") {
            v.set(v.get() + 1);
        }
        if ui.button_opts("Bare", "Bare", None, &ButtonOpts { bare: true, justify: Justify::End, ..ButtonOpts::DEFAULT }, &[""; 3], None, None).clicked {
            v.set(v.get() + 100);
        }
    };
    swap("button", &|ui| pick(ui, &|t, id| t.body.button = id, &|ui| ui.register_button_body("pill", pill_button)), Role::Button, "Go", Key::Space, &hits);
    // the geometry is the body's: its box is 90 wide, not the text's
    let mut ui = new_ui(None);
    pick(&mut ui, &|t, id| t.body.button = id, &|ui| ui.register_button_body("pill", pill_button));
    for k in 0..2 {
        ui.frame(&frame(k as f64 * 0.1, vec![]), &mut |ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| { ui.button("Go"); }); });
    }
    let w = ui.box_of_key(key_of(key_of(0x2c1b3c6d, "panel"), "Go")).map(|b| ui.rect(&b).w);
    check(w == Some(90.0), &format!("the button's box is not the body's: {w:?}"));
    ui.destroy();
}

thread_local! { static SEEN: Cell<(f32, f32, u8, f32, bool)> = const { Cell::new((0.0, 0.0, 9, 0.0, false)) }; }

/// A body that records what the `Button` asked for and builds its own structure: one 33-point node named "mine".
fn recording_button(ui: &mut Ui, c: &ButtonConfig, _states: &States, _text: &str, _parts: [&str; 3]) {
    let px = |s: Size| if let Size::Px(v) = s { v } else { -1.0 };
    SEEN.with(|seen| seen.set((px(c.w), px(c.h), matches!(c.justify, Justify::Center) as u8, c.pad.l, c.centered)));
    ui.node_mut(&c.line).h = Size::Px(ui.row_height() as f32);
    ui.node_mut(&c.row).w = Size::Px(77.0);
    ui.node("mine".into(), Node::DEFAULT.w(Size::Px(33.0)).h(Size::Px(8.0)));
}

/// `button_opts` builds through the Button body: a registered body gets the options in its config and replaces the structure.
pub fn button_opts_uses_a_registered_body() {
    let mut ui = new_ui(None);
    pick(&mut ui, &|t, id| t.body.button = id, &|ui| ui.register_button_body("recording", recording_button));
    let opts = ButtonOpts { w: Size::Px(50.0), h: Size::Px(30.0), justify: Justify::Center, padding: Edges::ZERO.l(3.0), centered: true, ..ButtonOpts::DEFAULT };
    for k in 0..2 {
        ui.frame(&frame(k as f64 * 0.1, vec![]), &mut |ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| { ui.button_opts("Go", "Go", None, &opts, &[""; 3], None, None); }); });
    }
    check(SEEN.with(|s| s.get()) == (50.0, 30.0, 1, 3.0, true), &format!("the body's config is {:?}", SEEN.with(|s| s.get())));
    let row = key_of(key_of(0x2c1b3c6d, "panel"), "Go");
    let w = ui.box_of_key(row).map(|b| ui.rect(&b).w);
    check(w == Some(77.0), &format!("the box is not the body's: {w:?}"));
    check(ui.box_of_key(key_of(row, "mine")).is_some(), "the body's own node is missing");
    ui.destroy();
}

/// U2b.7: `icon_size` draws the leading icon in its own square, and with `axis(Column)` the icon stacks above the text, both centred
/// across the box.
pub fn button_icon_size_stacks_over_the_text() {
    let mut ui = new_ui(None);
    let opts = ButtonOpts { w: Size::Px(64.0), h: Size::Px(52.0), centered: true, axis: Some(pxui_core::ui::Axis::Column), content_align: Some(pxui_core::layout::Along::Center), icon_size: 24.0, ..ButtonOpts::DEFAULT };
    for k in 0..3 {
        ui.frame(&frame(k as f64 * 0.1, vec![]), &mut |ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| { ui.button_opts("Add", "Add", None, &opts, &["+", "", ""], None, None); }); });
    }
    let row = key_of(key_of(0x2c1b3c6d, "panel"), "Add");
    let (Some(b), Some(icon), Some(text)) = (ui.box_of_key(row), ui.box_of_key(int_key(row, 2)), ui.box_of_key(int_key(row, 1))) else { return check(false, "the button, its icon and its text") };
    let (b, icon, text) = (ui.rect(&b), ui.rect(&icon), ui.rect(&text));
    check((icon.w, icon.h) == (24.0, 24.0), &format!("the icon square is {icon:?}"));
    check(text.y >= icon.y + icon.h, &format!("the text {text:?} is not under the icon {icon:?}"));
    let centre = |r: pxui_core::ui::Rect| r.x + r.w / 2.0;
    check((centre(icon) - centre(b)).abs() <= 1.0 && (centre(text) - centre(b)).abs() <= 1.0, &format!("not centred across {b:?}: {icon:?} {text:?}"));
    ui.destroy();
}

/// A body that builds one `Part::HIT` node: its key is the part's of the button whose body is building.
fn part_button(ui: &mut Ui, _c: &ButtonConfig, _states: &States, _text: &str, _parts: [&str; 3]) {
    ui.part(Part::HIT, Node::DEFAULT.w(Size::Px(10.0)).h(Size::Px(8.0)));
}

/// Two buttons with one key (the positional `button(text)`) own their own parts: a registered body's part is found under each
/// button's de-duplicated key, not both under the first's.
pub fn duplicate_key_buttons_own_their_parts() {
    let mut ui = new_ui(None);
    pick(&mut ui, &|t, id| t.body.button = id, &|ui| ui.register_button_body("parts", part_button));
    let mut rows = [0i64; 2];
    for k in 0..2 {
        ui.frame(&frame(k as f64 * 0.1, vec![]), &mut |ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| {
            for (i, text) in ["One", "Two"].into_iter().enumerate() { rows[i] = ui.button_opts("button", text, None, &ButtonOpts::DEFAULT, &[""; 3], None, None).handle.box_key; }
        }); });
    }
    check(rows[0] != rows[1], "the two buttons share a key");
    let parts = rows.map(|row| ui.part_box(row, Part::HIT).map(|b| b.box_key));
    check(parts[0].is_some() && parts[1].is_some() && parts[0] != parts[1], &format!("each button owns its part: {parts:?}"));
    ui.destroy();
}

/// A button in a plain column, outside any panel, is a row of the theme's `row_h` high.
pub fn button_outside_panel_takes_theme_row_h() {
    let mut ui = new_ui(None);
    for row_h in [24.0, 40.0] {
        let mut theme = *ui.theme();
        theme.row_h = row_h;
        ui.set_theme(theme);
        for k in 0..2 {
            ui.frame(&frame(k as f64 * 0.1, vec![]), &mut |ui| {
                ui.col(0.0, "column", &mut |ui| { ui.button("Go"); });
            });
        }
        let line = ui.box_of_key(int_key(key_of(key_of(0x2c1b3c6d, "column"), "Go"), 0x6c69)).map(|b| ui.rect(&b).h);
        check(line == Some(row_h), &format!("row_h {row_h}: the button's row is {line:?}"));
    }
    ui.destroy();
}

fn round_icon(ui: &mut Ui, c: &IconButtonConfig, states: &States, _label: &str, _icon: &str) {
    let look = *states.pick(c.state);
    let n = ui.node_mut(&c.node);
    (n.w, n.h) = (Size::Px(32.0), Size::Px(32.0));
    ui.set_look(&c.node, look.radii([16.0; 4]), c.state);
    ui.node("dot".into(), Node::DEFAULT.w(Size::Px(8.0)).h(Size::Px(8.0)).margin(Edges::all(12.0)).look(Look::NONE.fill(look.text)));
}

pub fn icon_button_round_body() {
    let hits = |ui: &mut Ui, v: &Cell<i64>| {
        if ui.icon_button("Add", Icon::Glyph('+'), "Add", &IconButton::DEFAULT, None).clicked {
            v.set(v.get() + 1);
        }
    };
    swap("icon_button", &|ui| pick(ui, &|t, id| t.body.icon_button = id, &|ui| ui.register_icon_button_body("round", round_icon)), Role::Button, "Add", Key::Space, &hits);
}

thread_local! {
    static ICON_SEEN: Cell<(f32, f32, f32, u8)> = const { Cell::new((0.0, 0.0, 0.0, 9)) };
    static ICON_CURVES: Cell<Option<[Curve; 2]>> = const { Cell::new(None) };
}

fn recording_icon(ui: &mut Ui, c: &IconButtonConfig, states: &States, _label: &str, _icon: &str) {
    let px = |s: Size| if let Size::Px(v) = s { v } else { -1.0 };
    ICON_SEEN.with(|seen| seen.set((px(c.w), px(c.h), c.press_scale, c.state.disabled as u8)));
    ICON_CURVES.with(|seen| seen.set(c.press.copied()));
    let n = ui.node_mut(&c.node);
    (n.w, n.h) = (Size::Px(40.0), Size::Px(40.0));
    ui.set_look(&c.node, *states.pick(c.state), c.state);
    ui.node("mine".into(), Node::DEFAULT.w(Size::Px(8.0)).h(Size::Px(8.0)));
}

/// `icon_button` builds through the icon button body: a registered body gets the options in its config and replaces the structure.
pub fn icon_button_uses_a_registered_body() {
    let mut ui = new_ui(None);
    pick(&mut ui, &|t, id| t.body.icon_button = id, &|ui| ui.register_icon_button_body("recording", recording_icon));
    const PRESS: [Curve; 2] = [Curve::Bezier { duration: 0.08, points: [0.16, 1.0, 0.3, 1.0] }, Curve::Steps { duration: 0.24, count: 2 }];
    let press = PRESS;
    let opts = IconButton { w: Size::Px(36.0), h: Size::Px(36.0), press_scale: 0.96, enabled: false, press: Some(&PRESS), ..IconButton::DEFAULT };
    for k in 0..2 {
        ui.frame(&frame(k as f64 * 0.1, vec![]), &mut |ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| { ui.icon_button("Go", Icon::Glyph('+'), "Go", &opts, None); }); });
    }
    check(ICON_SEEN.with(|s| s.get()) == (36.0, 36.0, 0.96, 1), &format!("the body's config is {:?}", ICON_SEEN.with(|s| s.get())));
    check(ICON_CURVES.with(|s| s.get()) == Some(press), "the body is given the press curves");
    let node = key_of(key_of(0x2c1b3c6d, "panel"), "Go");
    check(ui.box_of_key(key_of(node, "mine")).is_some(), "the body's own node is missing");
    ui.destroy();
}

/// An app's transport key as an icon button: 36 points square, a plate per state, a 0.96 press scale that springs in and out,
/// the accessible name, and a disabled form that takes no press.
pub fn icon_button_is_the_transport_key() {
    use pxui_core::geom::Rgba;
    let fill = |r: u8| Look::NONE.fill(Rgba::rgb(r, 0, 0));
    let states = States::of(fill(10)).hover(fill(20)).pressed(fill(30)).focus(fill(40)).disabled(fill(50)).checked(fill(60));
    for enabled in [true, false] {
        let mut ui = new_ui(None);
        ui.set_a11y(true);
        let (clicks, mut t) = (Cell::new(0), 0.0);
        let opts = IconButton { w: Size::Px(36.0), h: Size::Px(36.0), press_scale: 0.96, enabled, ..IconButton::DEFAULT };
        let mut build = |ui: &mut Ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| { if ui.icon_button("play", Icon::Glyph('+'), "Play", &opts, Some(&states)).clicked { clicks.set(clicks.get() + 1); } }); };
        let mut step = |ui: &mut Ui, e: Vec<Event>| { t += 0.01; ui.frame(&frame(t, e), &mut build); };
        for _ in 0..3 { step(&mut ui, vec![]); }
        let n = tree_node(&ui, Role::Button, "Play");
        check((n.rect.w, n.rect.h) == (36.0, 36.0), &format!("the key is 36 square: {:?}", n.rect));
        check((n.states & state::ENABLED != 0) == enabled, "the accessible enabled state follows the option");
        let node = key_of(key_of(0x2c1b3c6d, "panel"), "play");
        let plate = |ui: &mut Ui| { let b = ui.box_of_key(key_of(key_of(node, "visual"), "surface")).expect("the plate"); (ui.node_mut(&b).look.fill.r, ui.rect(&b)) };
        check(plate(&mut ui).0 == if enabled { 10 } else { 50 }, &format!("idle plate {}", plate(&mut ui).0));
        let p = mid(n.rect, 18.0);
        step(&mut ui, vec![move_to(p)]);
        step(&mut ui, vec![]);
        check(plate(&mut ui).0 == if enabled { 20 } else { 50 }, &format!("hover plate {}", plate(&mut ui).0));
        step(&mut ui, vec![press(p)]);
        step(&mut ui, vec![]);
        let (held_fill, mid_rect) = (plate(&mut ui).0, plate(&mut ui).1);
        if enabled {
            check(held_fill == 30, &format!("pressed plate {held_fill}"));
            check(mid_rect.w < 36.0 && mid_rect.w > 34.56, &format!("the press spring is under way: {:?}", mid_rect));
            for _ in 0..60 { step(&mut ui, vec![]); }
            check((plate(&mut ui).1.w - 34.56).abs() < 0.05, &format!("pressed scale settles at 0.96: {:?}", plate(&mut ui).1));
            step(&mut ui, vec![release(p)]);
            for _ in 0..80 { step(&mut ui, vec![]); }
            check((plate(&mut ui).1.w - 36.0).abs() < 0.05, &format!("released scale returns to 1: {:?}", plate(&mut ui).1));
            check(clicks.get() == 1, "the key clicked once");
        } else {
            step(&mut ui, vec![release(p)]);
            check(clicks.get() == 0 && plate(&mut ui).1.w == 36.0, "a disabled key takes no press and does not scale");
        }
        ui.destroy();
    }
}

/// The built-in body runs the caller's press curves: an instant curve in puts the plate at the press scale on the first held frame
/// (the kit's spring would be under way), and one end step out keeps it there until the step's 0.2 seconds are over.
pub fn icon_button_press_runs_the_callers_curves() {
    let mut ui = new_ui(None);
    let mut t = 0.0;
    let opts = IconButton { w: Size::Px(36.0), h: Size::Px(36.0), press_scale: 0.96,
        press: Some(&[Curve::Bezier { duration: 0.0, points: [0.0, 0.0, 1.0, 1.0] }, Curve::Steps { duration: 0.2, count: 1 }]), ..IconButton::DEFAULT };
    let mut build = |ui: &mut Ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| { ui.icon_button("play", Icon::Glyph('+'), "Play", &opts, None); }); };
    let mut step = |ui: &mut Ui, e: Vec<Event>| { t += 0.01; ui.frame(&frame(t, e), &mut build); };
    for _ in 0..3 { step(&mut ui, vec![]); }
    let node = key_of(key_of(0x2c1b3c6d, "panel"), "play");
    let w = |ui: &mut Ui| { let b = ui.box_of_key(key_of(key_of(node, "visual"), "surface")).expect("the plate"); ui.rect(&b).w };
    let at = { let b = ui.box_of_key(node).expect("the key"); mid(ui.rect(&b), 18.0) };
    step(&mut ui, vec![move_to(at)]);
    step(&mut ui, vec![press(at)]);
    step(&mut ui, vec![]);
    check((w(&mut ui) - 34.56).abs() < 0.01, &format!("the instant curve in: {}", w(&mut ui)));
    step(&mut ui, vec![release(at)]);
    for _ in 0..5 { step(&mut ui, vec![]); }
    check((w(&mut ui) - 34.56).abs() < 0.01, &format!("the end step out holds until it ends: {}", w(&mut ui)));
    for _ in 0..25 { step(&mut ui, vec![]); }
    check(w(&mut ui) == 36.0, &format!("the end step out is over: {}", w(&mut ui)));
    ui.destroy();
}

/// An app's play icon: one triangle on a 24-unit grid scaled to the square it is given.
fn play_icon(paint: &mut Paint, rect: Rect, ink: pxui_core::geom::Rgba, _: [usize; 4]) {
    use pxui_types::shape::Shapes;
    let scale = rect.w.min(rect.h) / 24.0;
    let at = |(x, y): (f32, f32)| (rect.x + x * scale, rect.y + y * scale);
    paint.triangle(at((7.0, 4.6)), at((7.0, 19.4)), at((19.4, 12.0)), ink);
}

thread_local! { static PLAYED: Cell<(u32, f32, f32, u8)> = const { Cell::new((0, 0.0, 0.0, 0)) }; }

fn recorded_play(paint: &mut Paint, rect: Rect, ink: pxui_core::geom::Rgba, data: [usize; 4]) {
    PLAYED.with(|p| p.set((p.get().0 + 1, rect.w, rect.h, ink.r)));
    play_icon(paint, rect, ink, data);
}

/// The paint-drawn play key of `shell/kit.rs:274`: the icon button with a drawing paints exactly what the hand-built key does (a plate
/// view with a canvas of the same drawing in a 20-point square), the press spring scales the drawing with the plate, and a drawing gets
/// the look's ink for the state.
pub fn icon_button_draws_the_apps_icon_like_the_transport_key() {
    use pxui_core::geom::Rgba;
    let fill = |r: u8| Look::NONE.fill(Rgba::rgb(r, 0, 0)).text(Rgba::rgb(r, 9, 9));
    let states = States::of(fill(10)).hover(fill(20)).pressed(fill(30)).focus(fill(40)).disabled(fill(50)).checked(fill(60));
    let button = IconButton { w: Size::Px(36.0), h: Size::Px(36.0), press_scale: 0.96, ..IconButton::DEFAULT };
    let run = |hand: bool| {
        let mut ui = new_ui(None);
        ui.set_a11y(true);
        let mut t = 0.0;
        let mut build = |ui: &mut Ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| {
            if hand {
                let node = ui.node("play".into(), Node::DEFAULT.w(Size::Px(36.0)).h(Size::Px(36.0)).flags(Flags::CLICKABLE | Flags::FOCUSABLE | Flags::BLOCKING | Flags::TAB_ONLY).role(Role::Button));
                let signal = ui.signal(&node);
                ui.a11y_name(&node, "Play");
                let state = State::default().hovered(signal.hovered).pressed(signal.held);
                ui.within(&node, &mut |ui| {
                    ui.view("visual", 1 + u64::from(signal.hovered) + 2 * u64::from(signal.held), Size::Grow, Size::Grow, &mut |ui| {
                        let surface = ui.node("surface".into(), Node::DEFAULT.w(Size::Grow).h(Size::Grow));
                        ui.set_look(&surface, *states.pick(state), state);
                        let ink = states.pick(state).text;
                        ui.draw(&surface, move |paint, rect| play_icon(paint, Rect { x: rect.x + (rect.w - 20.0) / 2.0, y: rect.y + (rect.h - 20.0) / 2.0, w: 20.0, h: 20.0 }, ink, [0; 4]));
                    });
                });
            } else {
                ui.icon_button("play", Icon::Draw(play_icon, [0; 4]), "Play", &button, Some(&states));
            }
        }); };
        let mut step = |ui: &mut Ui, e: Vec<Event>| { t += 0.01; ui.frame(&frame(t, e), &mut build); };
        for _ in 0..3 { step(&mut ui, vec![]); }
        let rest = ui.output().draw[0].instances.to_vec();
        let p = mid(tree_node(&ui, Role::Button, "Play").rect, 18.0);
        step(&mut ui, vec![move_to(p)]);
        step(&mut ui, vec![]);
        let hover = ui.output().draw[0].instances.to_vec();
        step(&mut ui, vec![press(p)]);
        step(&mut ui, vec![]);
        let pressed = ui.output().draw[0].instances.to_vec();
        for _ in 0..60 { step(&mut ui, vec![]); }
        let settled = (ui.output().draw[0].instances.to_vec(), ui.output().views.iter().map(|(_, v)| v.scale * v.transform[0]).fold(1.0f32, f32::min));
        ui.destroy();
        (rest, hover, pressed, settled)
    };
    let (hand, ours) = (run(true), run(false));
    check(ours.0.len() >= 2 && ours.0 == hand.0, &format!("rest: {} instances against the hand-built {}", ours.0.len(), hand.0.len()));
    check(ours.1 == hand.1, "hover instances differ from the hand-built key");
    check(ours.2 == hand.2, "pressed instances differ from the hand-built key");
    check(ours.3 .0 == hand.3 .0, "settled instances differ from the hand-built key");
    check(ours.0 != ours.1 && ours.1 != ours.2, "the plate and ink follow the state");
    check((ours.3 .1 - 0.96).abs() < 0.01, &format!("the press spring scales the view the drawing is in: {}", ours.3 .1));
    // the drawing is told the 20-point square and the ink of the state
    let mut ui = new_ui(None);
    let b = IconButton { press_scale: 1.0, ..IconButton::DEFAULT };
    for k in 0..3 { ui.frame(&frame(k as f64 * 0.1, vec![]), &mut |ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| { ui.icon_button("play", Icon::Draw(recorded_play, [0; 4]), "Play", &b, Some(&states)); }); }); }
    check(PLAYED.with(|p| p.get()) == (PLAYED.with(|p| p.get()).0, 20.0, 20.0, 10) && PLAYED.with(|p| p.get()).0 > 0, &format!("the drawing's square and ink: {:?}", PLAYED.with(|p| p.get())));
    ui.destroy();
}

thread_local! { static ICON_ART: Cell<(bool, u8)> = const { Cell::new((false, 0)) }; }

fn art_icon(ui: &mut Ui, c: &IconButtonConfig, _states: &States, _label: &str, glyph: &str) {
    ICON_ART.with(|a| a.set((c.draw.is_some() && glyph.is_empty(), c.ink.r)));
    let n = ui.node_mut(&c.node);
    (n.w, n.h) = (Size::Px(40.0), Size::Px(40.0));
    ui.icon_draw(&c.node, c);
}

/// A registered icon button body is given the app's drawing and ink, and paints it where it wants with `icon_draw`.
pub fn icon_button_body_receives_the_drawing() {
    let mut ui = new_ui(None);
    pick(&mut ui, &|t, id| t.body.icon_button = id, &|ui| ui.register_icon_button_body("art", art_icon));
    PLAYED.with(|p| p.set((0, 0.0, 0.0, 0)));
    let states = States::of(Look::NONE.text(pxui_core::geom::Rgba::rgb(77, 0, 0)));
    for k in 0..3 { ui.frame(&frame(k as f64 * 0.1, vec![]), &mut |ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| { ui.icon_button("Go", Icon::Draw(recorded_play, [0; 4]), "Go", &IconButton::DEFAULT, Some(&states)); }); }); }
    check(ICON_ART.with(|a| a.get()) == (true, 77), &format!("the body's config: {:?}", ICON_ART.with(|a| a.get())));
    check(PLAYED.with(|p| p.get()).0 > 0, "the body's own node was not drawn on");
    ui.destroy();
}

/// A checkbox or radio row as a label and one 10-point mark that is filled when on.
fn mark_check(ui: &mut Ui, c: &CheckConfig, text: &str) {
    let look = ui.theme().toggle.idle;
    ui.set_look(&c.row, look, c.state);
    ui.node_mut(&c.row).inset = Edges::ZERO.l(20.0);
    ui.text(&c.row, shown(text));
    let fill = if c.on { ui.theme().tokens.accent } else { Look::NONE.fill };
    ui.node("mark".into(), Node::DEFAULT.w(Size::Px(10.0)).h(Size::Px(10.0)).margin(Edges::all(2.0)).look(Look::NONE.fill(fill)));
}

pub fn checkbox_mark_body() {
    let hits = |ui: &mut Ui, v: &Cell<i64>| v.set(((v.get() != 0) ^ ui.checkbox("Snap", "Snap", v.get() != 0, &pxui_core::ui::Checkbox::DEFAULT).clicked) as i64);
    swap("checkbox", &|ui| pick(ui, &|t, id| t.body.checkbox = id, &|ui| ui.register_checkbox_body("mark", mark_check)), Role::CheckBox, "Snap", Key::Space, &hits);
}

/// A focused checkbox toggled by Space on warm frames allocates nothing (before, the checkbox copied the frame's key events into a
/// fresh list on every key press).
pub fn checkbox_space_warm_zero_alloc() {
    let mut ui = new_ui(None);
    let on = Cell::new(false);
    let mut build = |ui: &mut Ui| on.set(on.get() ^ ui.checkbox("Snap", "Snap", on.get(), &pxui_core::ui::Checkbox::DEFAULT).clicked);
    let mut t = 0.0;
    let mut step = |ui: &mut Ui, e: Vec<Event>| {
        t += 0.1;
        ui.frame(&frame(t, e), &mut build);
    };
    for e in [vec![], vec![], vec![Event::KeyPressed(Key::Tab)], vec![]] {
        step(&mut ui, e);
    }
    let mut allocs = 0;
    for round in 0..8 {
        let presses = [vec![Event::KeyPressed(Key::Space)], vec![Event::KeyReleased(Key::Space)], vec![]];
        mem_sys::local_reset();
        let before = mem_sys::local_alloc_count();
        for e in presses {
            step(&mut ui, e);
        }
        if round >= 2 {
            allocs += mem_sys::local_alloc_count() - before;
        }
    }
    check(!on.get(), "eight Space presses leave it off");
    check(allocs == 0, &format!("{allocs} allocations toggling a focused checkbox with Space"));
    ui.destroy();
}

pub fn radio_mark_body() {
    let hits = |ui: &mut Ui, v: &Cell<i64>| v.set(ui.pick_radio("Mode", "Mode", 3, &|i| pxui_core::ui::Segment::new(["A", "B", "C"][i]), Some(v.get() as usize), 0).1.unwrap_or(0) as i64);
    // a click on "B" chooses 1; Tab then Down moves on to 2
    swap("radio", &|ui| pick(ui, &|t, id| t.body.radio = id, &|ui| ui.register_radio_body("mark", mark_check)), Role::Radio, "B", Key::ArrowDown, &hits);
}

type Facts = Vec<(Role, String, pxui_core::a11y::Value, u32, u32)>;

/// What the accessibility tree says of everything built, and the layer bytes, after `build` has settled; warm frames allocate nothing.
fn settled(kind: &str, custom: &str, ui: &mut Ui, build: &dyn Fn(&mut Ui)) -> (Facts, String) {
    let mut t = 0.0;
    let mut step = |ui: &mut Ui| {
        t += 0.1;
        ui.frame(&frame(t, vec![]), &mut |ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| build(ui)); });
    };
    for _ in 0..3 {
        step(ui);
    }
    mem_sys::local_reset();
    let before = mem_sys::local_alloc_count();
    for _ in 0..20 {
        step(ui);
    }
    check(mem_sys::local_alloc_count() == before, &format!("{kind} {custom}: warm frames allocated"));
    let tree = ui.output().a11y;
    let facts = tree.nodes.iter().map(|n| (n.role, tree.str(n.name).to_owned(), n.value, n.states, n.actions)).collect();
    (facts, format!("{:?}", ui.output().draw[0].instances))
}

/// `settled` with the built-in body and with the one `install` puts in the theme: the facts are the same, the bytes are not.
fn swap_static(kind: &str, install: &dyn Fn(&mut Ui), build: &dyn Fn(&mut Ui)) {
    let mut runs = Vec::new();
    for custom in [false, true] {
        let mut ui = new_ui(None);
        ui.set_a11y(true);
        if custom {
            install(&mut ui);
        }
        runs.push(settled(kind, if custom { "custom" } else { "default" }, &mut ui, build));
        ui.destroy();
    }
    check(runs[0].0 == runs[1].0, &format!("{kind}: accessibility facts differ: {:?} {:?}", runs[0].0, runs[1].0));
    check(runs[0].0.len() >= 1, &format!("{kind}: nothing in the tree"));
    check(runs[0].1 != runs[1].1, &format!("{kind}: the body drew the same bytes"));
}

/// Three big dots: `busy_step` turns the dots it finds and stops at the first missing one.
fn three_dots(ui: &mut Ui, c: &SpinnerConfig, _label: &str) {
    let n = ui.node_mut(&c.node);
    (n.w, n.h) = (Size::Px(24.0), Size::Px(8.0));
    n.axis = Axis::Row;
    for i in 0..3 {
        ui.part(Part::dot(i), Node::DEFAULT.w(Size::Px(6.0)).h(Size::Px(6.0)).margin(Edges::all(1.0)).look(Look::NONE.fill(ui_ink())));
    }
}

fn ui_ink() -> pxui_core::geom::Rgba {
    pxui_core::geom::Rgba::WHITE
}

pub fn spinner_three_dots_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.spinner = id, &|ui| ui.register_spinner_body("three", three_dots));
    swap_static("spinner", &install, &|ui| { ui.spinner("Loading", "Loading"); });
    let mut ui = new_ui(None);
    install(&mut ui);
    let h = std::cell::Cell::new(None);
    for k in 0..3 {
        ui.frame(&frame(k as f64 * 0.1, vec![]), &mut |ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| h.set(Some(ui.spinner("Loading", "Loading")))); });
    }
    let spinner = h.get().expect("the spinner");
    check(ui.part_rect(spinner.box_key, Part::dot(2)).is_some_and(|r| r.w == 6.0) && ui.part_rect(spinner.box_key, Part::dot(3)).is_none(), "the dots are the body's");
    check(ui.busy_step(&spinner, 0.5), "a custom spinner did not turn");
    mem_sys::local_reset();
    let before = mem_sys::local_alloc_count();
    for i in 0..60 {
        ui.busy_step(&spinner, 1.0 + i as f64 / 60.0);
    }
    check(mem_sys::local_alloc_count() == before, "animated steps allocated");
    ui.destroy();
}

/// A badge as an outlined box that is always 40 wide; the text is still on the node `patch_text` finds.
fn box_badge(ui: &mut Ui, c: &BadgeConfig, _label: &str, text: &str) {
    let n = ui.node_mut(&c.node);
    (n.w, n.h, n.look) = (Size::Px(40.0), Size::Px(20.0), Look::NONE.border(pxui_core::geom::Rgba::WHITE, 1.0));
    ui.text(&c.node, text);
}

pub fn badge_box_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.badge = id, &|ui| ui.register_badge_body("box", box_badge));
    swap_static("badge", &install, &|ui| { ui.badge("Unread", "Unread", "12"); });
    let mut ui = new_ui(None);
    install(&mut ui);
    let h = std::cell::Cell::new(None);
    for k in 0..3 {
        ui.frame(&frame(k as f64 * 0.1, vec![]), &mut |ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| h.set(Some(ui.badge("Unread", "Unread", "12")))); });
    }
    check(ui.patch_text(&h.get().expect("the badge"), "13"), "patch_text missed the badge's node");
    ui.destroy();
}

/// A caption with a rule under it: the label's node holds a child.
fn ruled_label(ui: &mut Ui, c: &LabelConfig, text: &str) {
    let n = ui.node_mut(&c.node);
    n.h = Size::Px(30.0);
    ui.text(&c.node, shown(text));
    ui.node("rule".into(), Node::DEFAULT.h(Size::Px(1.0)).margin(Edges::ZERO.t(20.0)).look(Look::NONE.fill(pxui_core::geom::Rgba::WHITE)));
}

pub fn label_rule_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.label = id, &|ui| ui.register_label_body("rule", ruled_label));
    swap_static("label", &install, &|ui| ui.label("Section", pxui_core::ui::Label::DEFAULT));
}

/// A footer that is just its end key, with no rule and no hints.
fn bare_footer(ui: &mut Ui, c: &FooterConfig, right: Option<&str>, _hints: &[(&str, &str)]) {
    ui.node_mut(&c.row).h = Size::Px(24.0);
    let end = ui.node("end".into(), Node::DEFAULT.w(Size::Px(60.0)).h(Size::Px(24.0)));
    ui.text(&end, right.unwrap_or(""));
}

pub fn footer_bare_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.footer = id, &|ui| ui.register_footer_body("bare", bare_footer));
    let hints = [("Esc", "close")];
    swap_static("footer", &install, &|ui| ui.footer(Some("3 items"), &hints));
}

/// A grip with a 21-point press band: 10 points either side of its line.
fn wide_grip(ui: &mut Ui, c: &GripConfig) {
    ui.node_mut(&c.grip).w = Size::Px(1.0);
    ui.set_look(&c.grip, Look::NONE.fill(pxui_core::geom::Rgba::WHITE), c.state);
    ui.hit_outset(&c.grip, Edges::ZERO.l(10.0).r(10.0));
}

/// Where a press takes the splitter's grip is the body's band (3 points either side by default, 10 in the custom body); the drag,
/// the cursor, the role and the returned ratio are the same.
pub fn grip_wide_band_body() {
    let mut runs = Vec::new();
    for custom in [false, true] {
        let mut ui = new_ui(None);
        ui.set_a11y(true);
        if custom {
            pick(&mut ui, &|t, id| t.body.grip = id, &|ui| ui.register_grip_body("wide", wide_grip));
        }
        let ratio = Cell::new(0.5f32);
        let mut build = |ui: &mut Ui| {
            let host = ui.node("host".into(), Node::DEFAULT.at(0.0, 0.0).w(Size::Px(201.0)).h(Size::Px(100.0)));
            let saved = ui.enter(&host);
            let (_, moved, held) = ui.split_result("split", Axis::Row, ratio.get(), 20.0, 30.0, &mut |ui| { ui.node("a".into(), Node::DEFAULT.h(Size::Grow)); }, &mut |ui| { ui.node("b".into(), Node::DEFAULT.h(Size::Grow)); });
            let got = held.filter(|_| moved);
            if let Some(r) = got {
                ratio.set(r);
            }
            ui.leave(saved);
        };
        let mut t = 0.0;
        let mut step = |ui: &mut Ui, e: Vec<Event>| {
            t += 0.1;
            ui.frame(&frame(t, e), &mut build);
        };
        for _ in 0..3 {
            step(&mut ui, vec![]);
        }
        // the line is at x = 100; a drag that starts `off` points from it moves the ratio, or does not
        let mut drag = |ui: &mut Ui, off: i64| {
            ratio.set(0.5);
            let (from, to) = ((100 - off, 50), (150, 50));
            for e in [vec![move_to(from)], vec![press(from)], vec![move_to(to)], vec![release(to)], vec![]] {
                step(ui, e);
            }
            ratio.get() != 0.5
        };
        let seen = [drag(&mut ui, 0), drag(&mut ui, 2), drag(&mut ui, 6), drag(&mut ui, 9), drag(&mut ui, 14)];
        check(seen == if custom { [true, true, true, true, false] } else { [true, true, false, false, false] }, &format!("custom {custom}: drags started from 0, 2, 6, 9 and 14 points off: {seen:?}"));
        mem_sys::local_reset();
        let before = mem_sys::local_alloc_count();
        for _ in 0..20 {
            step(&mut ui, vec![]);
        }
        check(mem_sys::local_alloc_count() == before, &format!("custom {custom}: warm frames allocated"));
        let tree = ui.output().a11y;
        let facts: Facts = tree.nodes.iter().map(|n| (n.role, tree.str(n.name).to_owned(), n.value, n.states, n.actions)).collect();
        runs.push(facts);
        ui.destroy();
    }
    check(runs[0] == runs[1] && runs[0].iter().any(|f| f.0 == Role::Splitter), &format!("accessibility facts differ: {:?} {:?}", runs[0], runs[1]));
}

// Containers: each kind's chrome body, with the caller's content as a slot. A swap test builds the same UI with the built-in body and
// with another structure, drives it, and compares what behaviour owns: the values and counts it hands back, the accessibility facts
// and the number of times the content was built (once a frame); the bytes differ, and warm frames allocate nothing.

/// Counters a container build writes: how often the content was built, and two values the test compares across the two runs.
#[derive(Default)]
struct Cells {
    content: Cell<u32>,
    a: Cell<i64>,
    b: Cell<i64>,
    /// a collection's state, kept across frames: selected and open bytes, the tree's visible rows, the column widths, a row
    sel: std::cell::RefCell<Vec<u8>>,
    open: std::cell::RefCell<Vec<u8>>,
    visible: std::cell::RefCell<Vec<u32>>,
    widths: std::cell::RefCell<Vec<pxui_types::ffi::PxuiColumnWidth>>,
    row: Cell<Option<usize>>,
}

impl Cells {
    fn built(&self) {
        self.content.set(self.content.get() + 1);
    }
}

fn click_on(ui: &Ui, role: Role, name: &str) -> Vec<Vec<Event>> {
    let p = mid(tree_node(ui, role, name).rect, 4.0);
    vec![vec![move_to(p)], vec![press(p)], vec![release(p)], vec![]]
}

fn ink_look() -> Look {
    Look::NONE.fill(ui_ink())
}

/// `build` at the frame's root with the built-in body and with the one `install` puts in the theme, after `script` (events from the
/// settled UI, one frame each): the same cells, facts and content count, different bytes, no allocation in warm frames
/// (`same_allocs`: the same number in both, for a widget that allocates while it shows, a tooltip). `per` is how many times the
/// content is built a frame while the widget is open (it must be built that often in both runs).
fn swap_root(kind: &str, install: &dyn Fn(&mut Ui), per: u32, same_allocs: bool, script: &dyn Fn(&Ui) -> Vec<Vec<Event>>, build: &dyn Fn(&mut Ui, &Cells)) -> (i64, i64) {
    let mut runs = Vec::new();
    for custom in [false, true] {
        let mut ui = new_ui(None);
        ui.set_a11y(true);
        if custom {
            install(&mut ui);
        }
        let cells = Cells::default();
        let mut t = 0.0;
        let mut frames = 0;
        let mut step = |ui: &mut Ui, e: Vec<Event>| {
            t += 0.1;
            frames += 1;
            ui.frame(&frame(t, e), &mut |ui| build(ui, &cells));
        };
        for _ in 0..3 {
            step(&mut ui, vec![]);
        }
        for e in script(&ui) {
            step(&mut ui, e);
        }
        mem_sys::local_reset();
        let before = mem_sys::local_alloc_count();
        for _ in 0..20 {
            step(&mut ui, vec![]);
        }
        let allocs = mem_sys::local_alloc_count() - before;
        if !same_allocs {
            check(allocs == 0, &format!("{kind} custom {custom}: warm frames allocated {allocs}"));
        }
        let tree = ui.output().a11y;
        let facts: Facts = tree.nodes.iter().map(|n| (n.role, tree.str(n.name).to_owned(), n.value, n.states, n.actions)).collect();
        check(cells.content.get() <= per * frames, &format!("{kind} custom {custom}: content built {} times in {frames} frames", cells.content.get()));
        runs.push((facts, cells.content.get(), cells.a.get(), cells.b.get(), allocs, ui.output().draw.iter().map(|l| format!("{:?}", l.instances)).collect::<String>()));
        ui.destroy();
    }
    check(runs[0].1 >= per && runs[0].1 == runs[1].1, &format!("{kind}: content built {} times, then {}", runs[0].1, runs[1].1));
    check(runs[0].2 == runs[1].2 && runs[0].3 == runs[1].3, &format!("{kind}: values differ: {:?} {:?}", (runs[0].2, runs[0].3), (runs[1].2, runs[1].3)));
    check(runs[0].0 == runs[1].0, &format!("{kind}: accessibility facts differ: {:?} {:?}", runs[0].0, runs[1].0));
    check(runs[0].4 == runs[1].4, &format!("{kind}: allocations differ: {} {}", runs[0].4, runs[1].4));
    check(runs[0].5 != runs[1].5, &format!("{kind}: the body drew the same bytes"));
    (runs[0].2, runs[0].3)
}

/// A sheet with a band across its top and the accent look: the content follows the band.
fn banded_sheet(ui: &mut Ui, c: &PanelConfig, _label: &str, content: &mut dyn FnMut(&mut Ui)) {
    ui.set_look(&c.node, ink_look(), State::default());
    ui.node("band".into(), Node::DEFAULT.w(Size::Grow).h(Size::Px(6.0)).look(ink_look()));
    content(ui);
}

fn go_button(ui: &mut Ui, c: &Cells) {
    c.built();
    if ui.button("Go") {
        c.a.set(c.a.get() + 1);
    }
}

pub fn panel_banded_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.panel = id, &|ui| ui.register_panel_body("banded", banded_sheet));
    let got = swap_root("panel", &install, 1, false, &|ui| click_on(ui, Role::Button, "Go"), &|ui, c| ui.panel("p", &pxui_core::ui::Overlay::DEFAULT.name("p"), &mut |ui| go_button(ui, c)));
    check(got.0 == 1, "panel: the click on a button in the content did nothing");
}

pub fn window_banded_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.window = id, &|ui| ui.register_window_body("banded", banded_sheet));
    let got = swap_root("window", &install, 1, false, &|ui| click_on(ui, Role::Button, "Go"), &|ui, c| ui.panel("w", &pxui_core::ui::Overlay::DEFAULT.window().name("w"), &mut |ui| go_button(ui, c)));
    check(got.0 == 1, "window: the click on a button in the content did nothing");
    // the window body is the window's alone: a panel with the same theme is built by the built-in body
    let mut ui = new_ui(None);
    pick(&mut ui, &|t, id| t.body.window = id, &|ui| ui.register_window_body("banded", |_, _, _, _| panic!("the window body ran for a panel")));
    ui.frame(&frame(0.1, vec![]), &mut |ui| { ui.panel("p", &pxui_core::ui::Overlay::DEFAULT.name("p"), &mut |_| {}); });
    ui.destroy();
}

/// Press outside the sheet (the corner of the 320 x 240 view) after the click on its button: the popup or modal answers that it is dismissed
/// on that frame (`b` counts them; the host would drop it, this build keeps asking so that it is on screen at the end).
fn open_then_dismiss(ui: &Ui) -> Vec<Vec<Event>> {
    let mut frames = click_on(ui, Role::Button, "Go");
    frames.extend([vec![move_to((312, 232))], vec![press((312, 232))], vec![release((312, 232))], vec![]]);
    frames
}

pub fn popup_banded_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.popup = id, &|ui| ui.register_popup_body("banded", banded_sheet));
    let got = swap_root("popup", &install, 1, false, &open_then_dismiss, &|ui, c| {
        if !ui.popup_root("pop", &pxui_core::ui::Overlay::DEFAULT.at(pxui_types::geom::Point::new(10.0, 10.0)).w_px(200.0).h_px(100.0).dismiss_initial().name("pop"), &mut |ui| go_button(ui, c)).is_some() {
            c.b.set(c.b.get() + 1);
        }
    });
    check(got.0 == 1 && got.1 > 0, &format!("popup: the click and the dismissal gave {got:?}"));
}

pub fn modal_banded_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.modal = id, &|ui| ui.register_modal_body("banded", banded_sheet));
    let got = swap_root("modal", &install, 1, false, &open_then_dismiss, &|ui, c| {
        if !ui.modal_root("mod", &pxui_core::ui::Overlay::DEFAULT.name("mod"), &mut |ui| go_button(ui, c)).is_some() {
            c.b.set(c.b.get() + 1);
        }
    });
    check(got.0 == 1 && got.1 > 0, &format!("modal: the click and the dismissal gave {got:?}"));
}

/// A dialog with a 30-point title bar and its buttons stacked in a column, each a full-width clickable part.
fn column_dialog(ui: &mut Ui, title: &str, buttons: &[DialogButton], content: &mut dyn FnMut(&mut Ui)) {
    let head = ui.part(Part::TITLE, Node::DEFAULT.h(Size::Px(30.0)).look(ink_look()));
    ui.text(&head, title);
    content(ui);
    for (i, b) in buttons.iter().enumerate() {
        let n = ui.part(Part::button(i as u8), Node::DEFAULT.flags(Flags::CLICKABLE | Flags::FOCUSABLE | Flags::BLOCKING | Flags::TAB_ONLY).w(Size::Grow).h(Size::Px(24.0)));
        ui.text(&n, b.text);
    }
}

/// Which button answered, the first frame it did (1 for the first button, -1 closed), and on how many frames the dialog answered:
/// a click on the second button, then Enter, which presses the last.
pub fn dialog_column_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.dialog = id, &|ui| ui.register_dialog_body("column", column_dialog));
    let script = |ui: &Ui| {
        let mut frames = click_on(ui, Role::Button, "OK");
        frames.push(vec![Event::KeyPressed(Key::Enter)]);
        frames
    };
    let got = swap_root("dialog", &install, 1, false, &script, &|ui, c| {
        let buttons = [DialogButton::new("Cancel").cancel(), DialogButton::new("OK").primary()];
        let out = ui.dialog("title", "Title", &buttons, &Dialog::DEFAULT, &mut |ui| {
            c.built();
            ui.node("text".into(), Node::DEFAULT.h(Size::Px(30.0)));
        });
        let code = match out.chosen {
            None if out.dismissed => -1,
            None => 0,
            Some(i) => i as i64 + 1,
        };
        if code != 0 {
            if c.a.get() == 0 {
                c.a.set(code);
            }
            c.b.set(c.b.get() + 1);
        }
    });
    check(got == (2, 2), &format!("dialog: the answers were {got:?}"));
}

/// A section header with no mark, a left inset of 30 and a rule between it and the content.
fn plain_section(ui: &mut Ui, c: &SectionConfig, label: &str, content: &mut dyn FnMut(&mut Ui)) {
    ui.set_look(&c.title, ink_look(), State::default());
    ui.node_mut(&c.title).inset = Edges::ZERO.l(30.0).t(c.gap);
    ui.text(&c.title, label);
    if c.open {
        ui.node("rule".into(), Node::DEFAULT.h(Size::Px(2.0)).look(ink_look()));
        content(ui);
    }
}

pub fn inspector_section_plain_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.inspector_section = id, &|ui| ui.register_inspector_section_body("plain", plain_section));
    let got = swap_root("inspector_section", &install, 1, false, &|ui| click_on(ui, Role::Heading, "Section"), &|ui, c| {
        ui.panel("p", &pxui_core::ui::Overlay::DEFAULT.window().name("p"), &mut |ui| {
            let open = ui.inspector_section("sec", true, None, "Section", &mut |ui| {
                c.built();
                ui.node("row".into(), Node::DEFAULT.h(Size::Px(20.0)));
            });
            c.a.set(open as i64);
        });
    });
    check(got.0 == 0, "inspector_section: the click on the header did not close it");
}

/// An inspector row with a dark fill under the pointer.
fn bullet_row(ui: &mut Ui, c: &InspectorRowConfig, label: &str) {
    ui.set_look(&c.row, if c.state.hovered { ink_look() } else { Look::NONE }, c.state);
    ui.text(&c.row, label);
}

pub fn inspector_row_bullet_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.inspector_row = id, &|ui| ui.register_inspector_row_body("bullet", bullet_row));
    let got = swap_root("inspector_row", &install, 0, true, &|ui| vec![vec![move_to(mid(tree_node(ui, Role::Label, "Label").rect, 4.0))], vec![]], &|ui, c| {
        ui.panel("p", &pxui_core::ui::Overlay::DEFAULT.name("p"), &mut |ui| {
            let (_, x, y, w) = ui.inspector_row(None, Some(true), "r", "Label");
            c.a.set(((x + y + w) * 1000.0) as i64);
        });
    });
    check(got.0 > 0, "inspector_row: no control place");
}

/// A split with a 6-point spacer before the first pane.
fn spaced_split(ui: &mut Ui, c: &SplitConfig, a: &mut dyn FnMut(&mut Ui), b: &mut dyn FnMut(&mut Ui)) {
    ui.node("space".into(), Node::DEFAULT.w(Size::Px(6.0)).h(Size::Px(6.0)).look(ink_look()));
    let first = ui.node("a".into(), Node::DEFAULT.w(Size::Grow).h(Size::Grow).grow(c.ratio).min_w(c.min_a).flags(Flags::CLIP));
    ui.within(&first, a);
    ui.grip(format_args!("grip"), c.axis, None);
    let second = ui.node("b".into(), Node::DEFAULT.w(Size::Grow).h(Size::Grow).grow(1.0 - c.ratio).min_w(c.min_b).flags(Flags::CLIP));
    ui.within(&second, b);
}

/// The ratio a drag across the grip returns (in thousandths) is the pointer's place in the split, whatever the panes' structure.
pub fn split_spacer_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.split = id, &|ui| ui.register_split_body("spaced", spaced_split));
    let script = |ui: &Ui| {
        let tree = ui.output().a11y;
        let grip = tree.nodes.iter().find(|n| n.role == Role::Splitter).expect("the grip").rect;
        let (from, to) = (mid(grip, 0.5), (150, 50));
        vec![vec![move_to(from)], vec![press(from)], vec![move_to(to)], vec![release(to)], vec![]]
    };
    let got = swap_root("split", &install, 2, false, &script, &|ui, c| {
        let host = ui.node("host".into(), Node::DEFAULT.at(0.0, 0.0).w(Size::Px(201.0)).h(Size::Px(100.0)));
        let saved = ui.enter(&host);
        let ratio = if c.b.get() == 0 { 500 } else { c.b.get() };
        let pane = |ui: &mut Ui| {
            c.built();
            ui.node("x".into(), Node::DEFAULT.h(Size::Grow));
        };
        if let (_, true, Some(r)) = ui.split_result("split", Axis::Row, ratio as f32 / 1000.0, 20.0, 30.0, &mut |ui| pane(ui), &mut |ui| pane(ui)) {
            c.b.set((r * 1000.0) as i64);
            c.a.set(c.a.get() + 1);
        }
        ui.leave(saved);
    });
    check(got.0 > 0 && got.1 == 750, &format!("split: the drag gave {got:?}"));
}

/// A split laid out as two panes with no grip.
fn gripless_split(ui: &mut Ui, c: &SplitConfig, a: &mut dyn FnMut(&mut Ui), b: &mut dyn FnMut(&mut Ui)) {
    let first = ui.node("a".into(), Node::DEFAULT.w(Size::Grow).h(Size::Grow).grow(c.ratio).flags(Flags::CLIP));
    ui.within(&first, a);
    let second = ui.node("b".into(), Node::DEFAULT.w(Size::Grow).h(Size::Grow).grow(1.0 - c.ratio).flags(Flags::CLIP));
    ui.within(&second, b);
}

/// A body without a grip never reports a ratio, whatever the pointer does over the split.
pub fn split_gripless_body() {
    let mut ui = new_ui(None);
    ui.set_a11y(true);
    pick(&mut ui, &|t, id| t.body.split = id, &|ui| ui.register_split_body("gripless", gripless_split));
    let ratios = Cell::new(0);
    let mut t = 0.0;
    let mid = (100, 50);
    for e in [vec![], vec![], vec![move_to(mid)], vec![press(mid)], vec![move_to((150, 50))], vec![release((150, 50))], vec![]] {
        t += 0.1;
        ui.frame(&frame(t, e), &mut |ui| {
            let host = ui.node("host".into(), Node::DEFAULT.at(0.0, 0.0).w(Size::Px(201.0)).h(Size::Px(100.0)));
            let saved = ui.enter(&host);
            let (_, _, ratio) = ui.split_result("split", Axis::Row, 0.5, 0.0, 0.0, &mut |ui| { ui.node("x".into(), Node::DEFAULT.h(Size::Grow)); }, &mut |ui| { ui.node("y".into(), Node::DEFAULT.h(Size::Grow)); });
            if ratio.is_some() { ratios.set(ratios.get() + 1); }
            ui.leave(saved);
        });
    }
    check(ratios.get() == 0, &format!("split: a body without a grip reported a ratio on {} frames", ratios.get()));
    ui.destroy();
}

/// A scroll view with a square dark look and a 3-point thumb.
fn square_scroll(ui: &mut Ui, c: &ScrollConfig, content: &mut dyn FnMut(&mut Ui)) {
    let n = ui.node_mut(&c.node);
    n.look = ink_look();
    n.bar = Some(Bar::new(ui_ink(), 3.0).gap(1.0).whole()).into();
    content(ui);
}

pub fn scroll_view_square_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.scroll_view = id, &|ui| ui.register_scroll_view_body("square", square_scroll));
    let script = |_: &Ui| vec![vec![move_to((50, 40))], vec![Event::Scrolled((0.0, -30.0))], vec![], vec![]];
    let got = swap_root("scroll_view", &install, 1, false, &script, &|ui, c| {
        let sv = ui.scroll_view("sv", Node::DEFAULT.w_px(100.0).h_px(50.0), &mut |ui| {
            c.built();
            for _ in 0..10 {
                ui.node("row".into(), Node::DEFAULT.h(Size::Px(24.0)));
            }
        });
        c.a.set((ui.scroll_offset(&sv) * 100.0) as i64);
    });
    check(got.0 > 0, "scroll_view: the wheel did not scroll it");
}

/// A toast as a 20-point chip.
fn chip_toast(ui: &mut Ui, c: &ToastConfig, text: &str) {
    ui.node_mut(&c.node).h = Size::Px(20.0);
    ui.set_look(&c.node, if c.state.hovered { ink_look() } else { Look::NONE.border(ui_ink(), 1.0) }, c.state);
    ui.text(&c.node, text);
}

pub fn toast_chip_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.toasts = id, &|ui| ui.register_toasts_body("chip", chip_toast));
    let got = swap_root("toast", &install, 0, false, &|ui| click_on(ui, Role::StatusBar, "one"), &|ui, c| {
        if let Some(i) = ui.toasts("t", &[pxui_core::ui::Toast::new(1, "one"), pxui_core::ui::Toast::new(2, "two")], 1000.0).chosen {
            c.a.set(c.a.get() * 10 + i as i64 + 1);
        }
    });
    check(got.0 == 1, &format!("toasts: the click on the first gave {got:?}"));
}

/// A tooltip as a dark box with one node for each line.
fn dark_tip(ui: &mut Ui, c: &TipConfig, text: &str, lines: &[core::ops::Range<usize>]) {
    ui.set_look(&c.tip, ink_look(), State::default());
    for line in lines {
        let n = ui.node("line".into(), Node::DEFAULT.w(Size::Px(c.width)).h(Size::Px(14.0)));
        ui.text(&n, &text[line.clone()]);
    }
}

pub fn tip_dark_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.tooltip = id, &|ui| ui.register_tooltip_body("dark", dark_tip));
    let text = "a tooltip long enough to wrap onto a second line of the sheet";
    let script = |_: &Ui| {
        let mut frames = vec![vec![move_to((30, 20))]];
        frames.extend((0..6).map(|_| vec![]));
        frames
    };
    swap_root("tip", &install, 0, true, &script, &|ui, _| {
        ui.panel("p", &pxui_core::ui::Overlay::DEFAULT.name("p"), &mut |ui| {
            let host = ui.node("host".into(), Node::DEFAULT.w(Size::Px(80.0)).h(Size::Px(20.0)).flags(Flags::CLICKABLE));
            ui.tooltip(&host, text);
        });
    });
    // it showed (the facts compare equal, so the check is on one run)
    let mut ui = new_ui(None);
    ui.set_a11y(true);
    for k in 0..12 {
        let events = if k == 0 { vec![move_to((30, 20))] } else { vec![] };
        ui.frame(&frame(k as f64 * 0.1, events), &mut |ui| {
            ui.panel("p", &pxui_core::ui::Overlay::DEFAULT.name("p"), &mut |ui| {
                let host = ui.node("host".into(), Node::DEFAULT.w(Size::Px(80.0)).h(Size::Px(20.0)).flags(Flags::CLICKABLE));
                ui.tooltip(&host, text);
            })
        });
    }
    tree_node(&ui, Role::Tooltip, text);
    ui.destroy();
}

thread_local! { static SECTION_RUNS: Cell<u32> = const { Cell::new(0) }; }

fn counting_section(ui: &mut Ui, c: &SectionConfig, label: &str, content: &mut dyn FnMut(&mut Ui)) {
    SECTION_RUNS.with(|r| r.set(r.get() + 1));
    plain_section(ui, c, label, content);
}

/// A section inside a kept view runs no body while the view is kept.
pub fn kept_view_runs_no_container_body() {
    let mut ui = new_ui(None);
    pick(&mut ui, &|t, id| t.body.inspector_section = id, &|ui| ui.register_inspector_section_body("counting", counting_section));
    let mut counts = Vec::new();
    for k in 0..12 {
        ui.frame(&frame(k as f64 * 0.1, vec![]), &mut |ui| {
            ui.panel("p", &pxui_core::ui::Overlay::DEFAULT.window().name("p"), &mut |ui| {
                ui.view("v", 1, Size::Grow, Size::Fit, &mut |ui| {
                    ui.inspector_section("sec", true, None, "Section", &mut |ui| {
                        ui.node("row".into(), Node::DEFAULT.h(Size::Px(20.0)));
                    });
                });
            })
        });
        counts.push(SECTION_RUNS.with(|r| r.get()));
    }
    check(counts[11] > 0 && counts[11] == counts[5], &format!("the section's body ran in a kept view: {counts:?}"));
    ui.destroy();
}

// Collections: each kind's item body. A swap test builds the collection with the built-in body and with another structure, drives it
// with the pointer and the keys, and compares what behaviour owns (the values handed back, the accessibility facts); warm frames
// allocate nothing in either.

/// `swap` and `swap_static`: the click, the keys and one node's facts, then the whole accessibility tree and that the bytes differ.
fn swap_all(kind: &str, install: &dyn Fn(&mut Ui), role: Role, name: &str, key: Key, build: &dyn Fn(&mut Ui, &Cell<i64>)) {
    swap(kind, install, role, name, key, build);
    swap_static(kind, install, &|ui| build(ui, &Cell::new(0)));
}

fn keys_then(keys: &[Key]) -> Vec<Vec<Event>> {
    keys.iter().flat_map(|k| [vec![Event::KeyPressed(*k)], vec![]]).collect()
}

fn fixed_tab(ui: &mut Ui, c: &TabConfig, text: &str, _detail: &str) {
    ui.node_mut(&c.node).w = Size::Px(60.0);
    ui.set_look(&c.node, if c.state.checked { ink_look() } else { Look::NONE }, c.state);
    ui.text(&c.node, text);
}

pub fn tab_fixed_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.tabs = id, &|ui| ui.register_tabs_body("fixed", fixed_tab));
    // a click on "B" chooses 1; Tab then Right moves on to 2
    swap_all("tab", &install, Role::Tab, "B", Key::ArrowRight, &|ui, v| v.set(ui.tabs("Tabs", "Tabs", 3, &|i| pxui_core::ui::Segment::new(["A", "B", "C"][i]), Some(v.get() as usize), 0, false).1.map_or(-1, |i| i as i64)));
}

thread_local! { static STRIP: Cell<i64> = const { Cell::new(0) }; }

/// The marker's key in the strip: one node, so it slides between segments.
const MARKER: i64 = 0x4d4b;

/// Segments with no outline of their own and, the sliding proof, one node (keyed from `group`, built by the chosen segment into the
/// strip) that is placed over whichever segment is chosen, from that segment's rectangle last frame.
fn sliding_segment(ui: &mut Ui, c: &SegmentConfig, _states: Option<&States>, text: &str) {
    ui.node_mut(&c.node).w = Size::Px(70.0);
    ui.set_look(&c.node, Look::NONE, c.state);
    ui.text(&c.node, text);
    ui.part(Part::HIT, Node::DEFAULT.w(Size::Grow).h(Size::Grow));
    STRIP.with(|f| f.set(c.group));
    if c.state.checked {
        let (own, strip) = (ui.rect(&c.node), ui.rect(&c.strip));
        let at = if own.w > 0.0 { (own.x - strip.x, 0.0) } else { (0.0, 0.0) };
        ui.within(&c.strip, &mut |ui| { ui.node_keyed(int_key(c.group, MARKER), Node::DEFAULT.at(at.0, at.1).w(Size::Px(70.0)).h(Size::Px(4.0)).look(ink_look())); });
    }
}

pub fn segment_sliding_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.segmented = id, &|ui| ui.register_segmented_body("sliding", sliding_segment));
    // id-keyed items: the chosen segment is found by its state, not by its place
    let build = |ui: &mut Ui, v: &Cell<i64>| v.set(ui.segmented_opts("Align", "Align", &[Segment::new("Left").id(30), Segment::new("Centre").id(10), Segment::new("Right").id(20)], Some(v.get() as usize), &SegmentedOpts::DEFAULT).1.map_or(v.get(), |i| i as i64));
    swap_all("segment", &install, Role::Radio, "Centre", Key::ArrowRight, &build);
    // the marker is one node and follows the choice: after a click on "Right" it sits over "Right"
    let mut ui = new_ui(None);
    ui.set_a11y(true);
    install(&mut ui);
    let v = Cell::new(0);
    let mut t = 0.0;
    let mut step = |ui: &mut Ui, e: Vec<Event>| {
        t += 0.1;
        ui.frame(&frame(t, e), &mut |ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| build(ui, &v)); });
    };
    for _ in 0..3 {
        step(&mut ui, vec![]);
    }
    let thumb_x = |ui: &Ui| ui.box_of_key(int_key(STRIP.with(|f| f.get()), MARKER)).map(|b| ui.rect(&b)).expect("the marker was built").x;
    let left = tree_node(&ui, Role::Radio, "Left").rect;
    check((thumb_x(&ui) - left.x).abs() < 0.5, "segment: the marker is not over the first segment at rest");
    let p = mid(tree_node(&ui, Role::Radio, "Right").rect, 4.0);
    for e in [vec![move_to(p)], vec![press(p)], vec![release(p)], vec![], vec![], vec![]] {
        step(&mut ui, e);
    }
    check(v.get() == 2, &format!("segment: the click on the third chose {}", v.get()));
    let right = tree_node(&ui, Role::Radio, "Right").rect;
    check(right.x > left.x + 100.0 && (thumb_x(&ui) - right.x).abs() < 0.5, &format!("segment: the marker is at {}, the third segment at {}", thumb_x(&ui), right.x));
    ui.destroy();
}

/// A dropdown button as one ink-lit pill with the chosen text and no chevron.
fn pill_dropdown(ui: &mut Ui, c: &DropdownConfig, text: &str) {
    ui.set_look(&c.button, if c.open { ink_look() } else { Look::NONE.border(ui_ink(), 1.0).radii([10.0; 4]) }, c.state);
    ui.text(&c.button, text);
}

fn dropdown_build(ui: &mut Ui, c: &Cells) {
    let v = ui.pick_dropdown("Pick", "Pick", 3, &|i| pxui_core::ui::Segment::new(["A", "B", "C"][i]), Some(c.a.get() as usize), 0).1.unwrap_or(0);
    c.a.set(v as i64);
}

pub fn dropdown_pill_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.dropdown = id, &|ui| ui.register_dropdown_body("pill", pill_dropdown));
    // Tab, Down opens the menu on the choice, Down moves to "B", Enter picks it
    let got = swap_root("dropdown", &install, 0, false, &|_| keys_then(&[Key::Tab, Key::ArrowDown, Key::ArrowDown, Key::Enter]), &dropdown_build);
    check(got.0 == 1, &format!("dropdown: the keys chose {}", got.0));
}

/// A menu row with a dot before the lit row and the text 24 points in.
fn dotted_item(ui: &mut Ui, c: &MenuItemConfig, text: &str) {
    ui.node_mut(&c.node).inset = Edges::ZERO.l(24.0);
    ui.set_look(&c.node, Look::NONE, c.state);
    ui.text(&c.node, text);
    if c.state.checked {
        ui.node("dot".into(), Node::DEFAULT.w(Size::Px(6.0)).h(Size::Px(6.0)).at(8.0, 9.0).look(ink_look()));
    }
}

pub fn menu_item_dotted_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.menu_item = id, &|ui| ui.register_menu_item_body("dotted", dotted_item));
    // ends with the menu open on "B": its rows are on screen, built by the body
    let got = swap_root("menu_item", &install, 0, false, &|_| keys_then(&[Key::Tab, Key::ArrowDown, Key::ArrowDown]), &dropdown_build);
    check(got.0 == 0, "menu_item: a row was picked by opening the menu");
}

/// A menu bar title as an 80-point fixed cell, lit when its menu is open.
fn cell_title(ui: &mut Ui, c: &MenuItemConfig, text: &str) {
    ui.node_mut(&c.node).w = Size::Px(80.0);
    ui.set_look(&c.node, if c.state.checked { ink_look() } else { Look::NONE }, c.state);
    ui.text(&c.node, text);
}

pub fn menu_bar_cell_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.menu_bar = id, &|ui| ui.register_menu_bar_body("cell", cell_title));
    // Tab, Down opens "File", Down moves to "Open", Enter picks (0, 1): reported as 0 * 10 + 1 + 1
    let got = swap_root("menu_bar", &install, 0, false, &|_| keys_then(&[Key::Tab, Key::ArrowDown, Key::ArrowDown, Key::Enter]), &|ui, c| {
        const BAR: [(&str, &[&str]); 2] = [("File", &["New", "Open"]), ("Edit", &["Cut"])];
        if let Some((m, i)) = ui.menu_bar_result("Bar", BAR.len(), &|m| (BAR[m].0, BAR[m].1.len()), &|m, i| BAR[m].1[i]).0 {
            c.a.set((m * 10 + i + 1) as i64);
        }
    });
    check(got.0 == 2, &format!("menu_bar: the keys picked {}", got.0));
}

/// A context menu row as plain text with a bar in front of the current choice and no shortcut.
fn bar_row(ui: &mut Ui, c: &MenuRowConfig, text: &str, _key: Option<&str>) {
    ui.set_look(&c.row, *ui.theme().menu.pick(c.state), c.state);
    ui.node_mut(&c.row).inset = Edges::ZERO.l(20.0);
    ui.text(&c.row, text);
    if c.selected {
        ui.node("bar".into(), Node::DEFAULT.w(Size::Px(3.0)).h(Size::Px(16.0)).at(8.0, 4.0).look(ink_look()));
    }
}

pub fn context_menu_bar_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.menu_row = id, &|ui| ui.register_menu_row_body("bar", bar_row));
    const ITEMS: [MenuItem; 3] = [MenuItem::new("Alpha").checked(true), MenuItem::new("Beta").checked(false).shortcut("Ctrl B"), MenuItem::new("Gamma").disabled(true).danger()];
    let got = swap_root("context_menu", &install, 0, true, &|ui| click_on(ui, Role::MenuItem, "Beta"), &|ui, c| {
        if let Some(i) = ui.menu("menu".into(), pxui_types::geom::Point::new(20.0, 20.0), &ITEMS, &Menu::DEFAULT).chosen {
            c.a.set(i as i64 + 1);
        }
    });
    check(got.0 == 2, &format!("context_menu: the click on the second row picked {}", got.0));
}

fn list_build(ui: &mut Ui, c: &Cells) {
    let mut sel = c.sel.borrow_mut();
    if sel.is_empty() {
        sel.resize(4, 0);
    }
    let mut anchor = c.row.get();
    let got = ui.selection_rows("List", 4, &|i| i as i64, &mut sel, &mut anchor, None, &SelectionList::DEFAULT, &mut |ui, i, _| if i < 4 { ui.item_text(["one", "two", "three", "four"][i]) }).activated;
    c.row.set(anchor);
    if got.is_some() {
        c.b.set(c.b.get() + 1);
    }
    c.a.set(sel.iter().position(|b| *b != 0).map_or(0, |i| i as i64 + 1));
}

/// A list row with a bullet before its content, lit in ink when selected.
fn bullet_list_row(ui: &mut Ui, c: &RowConfig, content: &mut dyn FnMut(&mut Ui)) {
    ui.set_look(&c.row, if c.state.checked { ink_look() } else { Look::NONE }, c.state);
    ui.node("bullet".into(), Node::DEFAULT.w(Size::Px(4.0)).h(Size::Px(4.0)).margin(Edges::all(8.0)).look(ink_look()));
    content(ui);
}

pub fn selection_list_bullet_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.selection_list = id, &|ui| ui.register_selection_list_body("bullet", bullet_list_row));
    // a click on the second row selects it; Down moves the selection to the third; Enter activates it
    let script = |_: &Ui| {
        let p = (60, 1 + 24 + 12);
        let mut frames = vec![vec![move_to(p)], vec![press(p)], vec![release(p)], vec![]];
        frames.extend(keys_then(&[Key::ArrowDown, Key::Enter]));
        frames
    };
    let got = swap_root("selection_list", &install, 0, false, &script, &list_build);
    check(got == (3, 1), &format!("selection_list: the click, Down and Enter gave {got:?}"));
}

fn tree_build(ui: &mut Ui, c: &Cells) {
    const NODES: [TreeNode; 4] = [TreeNode { depth: 0, children: 2 }, TreeNode { depth: 1, children: 0 }, TreeNode { depth: 1, children: 0 }, TreeNode { depth: 0, children: 0 }];
    let (mut open, mut visible) = (c.open.borrow_mut(), c.visible.borrow_mut());
    if open.is_empty() {
        (*open, *visible) = (vec![1, 0, 0, 0], vec![0; 4]);
    }
    let mut selected = c.row.get();
    { let r = ui.tree("Tree", &NODES, &mut open, &mut selected, &mut visible, None, &mut |ui, node| ui.item_text(["root", "a", "b", "last"][node])); (r.activated, r.shown) };
    c.row.set(selected);
    c.a.set(selected.map_or(0, |n| n as i64 + 1));
    c.b.set(open[0] as i64);
}

/// A tree row with its own 16-point disclosure (a `Part::DISCLOSURE` press target) and a dark look when selected.
fn boxed_tree_row(ui: &mut Ui, c: &TreeRowConfig, content: &mut dyn FnMut(&mut Ui)) {
    ui.set_look(&c.row, if c.state.checked { ink_look() } else { Look::NONE }, c.state);
    ui.part(Part::DISCLOSURE, Node::DEFAULT.flags(if c.has { Flags::CLICKABLE } else { Flags::NONE }).w(Size::Px(16.0)).h(Size::Grow).look(if c.has { ink_look() } else { Look::NONE }));
    content(ui);
}

pub fn tree_boxed_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.tree = id, &|ui| ui.register_tree_body("boxed", boxed_tree_row));
    // a click on "b" selects node 2; a click on the root's disclosure collapses it
    let script = |_: &Ui| {
        let mut frames = Vec::new();
        for p in [(100, 1 + 48 + 12), (14, 1 + 12)] {
            frames.extend([vec![move_to(p)], vec![press(p)], vec![release(p)], vec![]]);
        }
        frames
    };
    let got = swap_root("tree", &install, 0, false, &script, &tree_build);
    check(got == (3, 0), &format!("tree: the clicks gave {got:?}"));
}

const NAMES: [[&str; 2]; 3] = [["r0a", "r0b"], ["r1a", "r1b"], ["r2a", "r2b"]];

/// Two 120-point gripped, sortable columns (ids 0 and 1) with their widths.
const TWO: [pxui_core::ui_lists::ColumnSpec; 2] = [pxui_core::ui_lists::ColumnSpec { id: 0, share: 0.0, w: 120.0, grip: true, sortable: true }, pxui_core::ui_lists::ColumnSpec { id: 1, share: 0.0, w: 120.0, grip: true, sortable: true }];

fn two_widths(c: &Cells) -> std::cell::RefMut<'_, Vec<pxui_types::ffi::PxuiColumnWidth>> {
    let mut widths = c.widths.borrow_mut();
    if widths.is_empty() {
        widths.extend([0, 1].map(|id| pxui_types::ffi::PxuiColumnWidth { id, w: 120.0, reserved: 0 }));
    }
    widths
}

fn table_build(ui: &mut Ui, c: &Cells) {
    let mut widths = two_widths(c);
    let mut sel = c.sel.borrow_mut();
    if sel.is_empty() {
        sel.resize(3, 0);
    }
    let (mut anchor, mut sort) = (c.row.get(), Some((0, true)));
    let (_, head) = ui.table("Table", &TWO, &["Name", "Size"], &mut widths, &mut sort, 3, &|i| i as i64, &mut sel, &mut anchor, None, (pxui_types::ui::SelectMode::Single, false, false), 24.0, 24.0, 0, &mut |ui, r, col, _| ui.item_text(NAMES[r][col]));
    c.row.set(anchor);
    c.a.set(sel.iter().position(|b| *b != 0).map_or(0, |i| i as i64 + 1));
    if head.sorted {
        c.b.set(sort.map_or(0, |(id, _)| id + 1));
    }
}

/// A table row that is dark when selected and has a rule under it.
fn ruled_table_row(ui: &mut Ui, c: &RowConfig, content: &mut dyn FnMut(&mut Ui)) {
    ui.set_look(&c.row, if c.state.checked { ink_look() } else { Look::NONE.border(ui_ink(), 1.0) }, c.state);
    content(ui);
}

/// A table header cell with the title on the node and a bar for the sort.
fn flat_head(ui: &mut Ui, c: &TableHeadConfig, title: &str) {
    ui.set_look(&c.node, if c.ascending.is_some() { ink_look() } else { Look::NONE }, c.state);
    ui.text(&c.node, title);
}

fn table_script(ui: &Ui) -> Vec<Vec<Event>> {
    let mut frames = click_on(ui, Role::Cell, "r1a");
    frames.extend(click_on(ui, Role::ColumnHeader, "Sort by Size"));
    frames
}

pub fn table_row_ruled_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.table_row = id, &|ui| ui.register_table_row_body("ruled", ruled_table_row));
    let got = swap_root("table_row", &install, 0, false, &table_script, &table_build);
    check(got == (2, 2), &format!("table_row: the clicks gave {got:?}"));
}

pub fn table_head_flat_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.table_head = id, &|ui| ui.register_table_head_body("flat", flat_head));
    let got = swap_root("table_head", &install, 0, false, &table_script, &table_build);
    check(got == (2, 2), &format!("table_head: the clicks gave {got:?}"));
}

pub fn shared_table_columns_fill_the_remaining_width() {
    use pxui_core::ui_lists::ColumnSpec;
    let columns = [
        ColumnSpec { id: 0, share: 1.0, ..ColumnSpec::default() },
        ColumnSpec { id: 1, w: 18.5, ..ColumnSpec::default() },
        ColumnSpec { id: 2, share: 3.0, ..ColumnSpec::default() },
        ColumnSpec { id: 3, ..ColumnSpec::default() },
        ColumnSpec { id: 4, share: 2.0, ..ColumnSpec::default() },
    ];
    let mut ui = new_ui(None);
    let mut widths = [pxui_types::ffi::PxuiColumnWidth::default(); 5];
    ui.frame(&frame(0.0, vec![]), &mut |ui| {
        let pane = ui.node("pane".into(), Node::column().w_px(105.25).h_px(48.0));
        let save = ui.enter(&pane);
        ui.table_head("Table", &columns, &["A", "B", "C", "D", "E"], &mut widths, &mut None, 24.0);
        ui.leave(save);
    });
    assert_eq!(widths.map(|column| column.w), [14.0, 18.5, 41.0, 0.0, 27.75]);
}

/// The caller's own cells: a label and a button in a row of a table, and that the button works.
pub fn table_with_widget_cell() {
    let mut runs = Vec::new();
    for custom in [false, true] {
        let mut ui = new_ui(None);
        ui.set_a11y(true);
        if custom {
            pick(&mut ui, &|t, id| t.body.table_row = id, &|ui| ui.register_table_row_body("ruled", ruled_table_row));
        }
        let (goes, cells) = (Cell::new(0), Cells::default());
        let mut flags = [0u8; 3];
        let mut t = 0.0;
        let mut step = |ui: &mut Ui, e: Vec<Event>| {
            t += 0.1;
            ui.frame(&frame(t, e), &mut |ui| {
                let (mut anchor, mut sort) = (None, None);
                ui.table("Table", &TWO, &["Name", "Action"], &mut two_widths(&cells), &mut sort, 3, &|i| i as i64, &mut flags, &mut anchor, None, (pxui_types::ui::SelectMode::Single, false, false), 24.0, 24.0, 0, &mut |ui, row, col, _| {
                    if col == 0 {
                        ui.label(["row 0", "row 1", "row 2"][row], pxui_core::ui::Label::DEFAULT);
                    } else if ui.button("Go") {
                        goes.set(goes.get() * 10 + row as i64 + 1);
                    }
                });
            });
        };
        for _ in 0..3 {
            step(&mut ui, vec![]);
        }
        let p = mid(tree_node(&ui, Role::Button, "Go").rect, 4.0);
        for e in [vec![move_to(p)], vec![press(p)], vec![release(p)], vec![]] {
            step(&mut ui, e);
        }
        mem_sys::local_reset();
        let before = mem_sys::local_alloc_count();
        for _ in 0..20 {
            step(&mut ui, vec![]);
        }
        check(mem_sys::local_alloc_count() == before, &format!("table_with custom {custom}: warm frames allocated"));
        let tree = ui.output().a11y;
        let facts: Facts = tree.nodes.iter().map(|n| (n.role, tree.str(n.name).to_owned(), n.value, n.states, n.actions)).collect();
        runs.push((goes.get(), flags, facts));
        ui.destroy();
    }
    check(runs[0].0 == 1, &format!("table_with: the button in the first row's cell was pressed as {}", runs[0].0));
    check(runs[0].0 == runs[1].0 && runs[0].2 == runs[1].2, "table_with: a row body changed what behaviour reports");
}

fn click_on_at(p: (i64, i64)) -> Vec<Vec<Event>> {
    vec![vec![move_to(p)], vec![press(p)], vec![release(p)], vec![]]
}

/// A picker row with the label alone, dark when it is the keyboard's.
fn label_pick_row(ui: &mut Ui, c: &PickerRowConfig, text: &str, _detail: &str, _query: &str) {
    ui.set_look(&c.row, if c.current { ink_look() } else { Look::NONE }, c.state);
    ui.text(&c.row, text);
}

pub fn picker_label_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.picker = id, &|ui| ui.register_picker_body("label", label_pick_row));
    // Down moves to "Beta", Enter picks it
    let got = swap_root("picker", &install, 0, true, &|_| keys_then(&[Key::ArrowDown, Key::Enter]), &|ui, c| {
        ui.panel("p", &pxui_core::ui::Overlay::DEFAULT.name("p"), &mut |ui| {
            let mut fill = |_: &str, rows: &mut pxui_core::ui::PickRows| {
                for (a, b) in [("Alpha", "one"), ("Beta", "two"), ("Gamma", "three")] { rows.push(pxui_types::ui::PickRow::new(a).detail(b)); }
            };
            if let (_, Pick::Pick(i)) = { let r = ui.picker("Find", "Find", "", &pxui_core::ui::PickerOpts::default(), (None, None, None), &mut fill); (r.query.to_owned(), r.pick) } {
                c.a.set(i + 1);
            }
        });
    });
    check(got.0 == 2, &format!("picker: Down and Enter picked {}", got.0));
}

// Text chrome: the frame, the icon and the clear button of the text widgets are a body; the editing (caret, selection, undo,
// clipboard) and what is returned stay the engine's. A swap test types, selects all, replaces and undoes with both bodies and
// compares the text handed back and the accessibility facts (text and selection included).

fn text_of(c: &Cells) -> String {
    String::from_utf8(c.sel.borrow().clone()).unwrap()
}

fn keep_text(c: &Cells, text: &str) {
    *c.sel.borrow_mut() = text.as_bytes().to_vec();
    c.a.set(text.len() as i64);
    c.b.set(text.bytes().map(|b| b as i64 * 31 + 7).sum());
}

fn command(k: char) -> Vec<Event> {
    vec![key_down(Key::Meta), key_down(kc(k)), Event::KeyReleased(Key::Meta)]
}

/// Type, select all, replace, undo: the frames after the click that focused the field at `p`.
fn edit_script(p: (i64, i64), tail: Vec<Vec<Event>>) -> Vec<Vec<Event>> {
    let mut frames = click_on_at(p);
    frames.extend([vec![Event::TextInput("hello".into())], vec![], command('a'), vec![Event::TextInput("X".into())], vec![], command('z'), vec![]]);
    frames.extend(tail);
    frames
}

/// The same UI idle (never clicked: unfocused) with the override allocates nothing in warm frames (a widget that returns its text
/// each frame allocates by nature: its swap test compares counts with the built-in body's instead).
fn idle_allocs(kind: &str, install: &dyn Fn(&mut Ui), build: &dyn Fn(&mut Ui, &Cells)) {
    let mut ui = new_ui(None);
    install(&mut ui);
    let cells = Cells::default();
    keep_text(&cells, "text");
    for k in 0..3 {
        ui.frame(&frame(k as f64 * 0.1, vec![]), &mut |ui| build(ui, &cells));
    }
    mem_sys::local_reset();
    let before = mem_sys::local_alloc_count();
    for k in 3..23 {
        ui.frame(&frame(k as f64 * 0.1, vec![]), &mut |ui| build(ui, &cells));
    }
    check(mem_sys::local_alloc_count() == before, &format!("{kind}: warm frames with the override allocated"));
    ui.destroy();
}

/// A search field as a 28-point ink well: a 14-point square for the icon, the editor, a 20-point square clear button.
fn boxed_search(ui: &mut Ui, c: &SearchFieldConfig, _icon: &str, editor: &mut dyn FnMut(&mut Ui) -> bool) {
    let n = ui.node_mut(&c.well);
    (n.h, n.axis, n.align, n.gap) = (Size::Px(28.0), Axis::Row, Align::Center, 6.0);
    ui.set_look(&c.well, ink_look(), c.state);
    ui.node("icon".into(), Node::DEFAULT.w(Size::Px(14.0)).h(Size::Px(14.0)).look(Look::NONE.fill(ui_ink()).radii([7.0; 4])));
    if editor(ui) {
        let clear = ui.part(Part::CLEAR, Node::DEFAULT.flags(Flags::CLICKABLE | Flags::BLOCKING).w(Size::Px(20.0)).h(Size::Px(20.0)).look(ink_look()));
        ui.text(&clear, "x");
    }
}

fn search_build(ui: &mut Ui, c: &Cells) {
    ui.panel("p", &pxui_core::ui::Overlay::DEFAULT.name("p"), &mut |ui| {
        let changed = ui.search_field("Find", "?", std::str::from_utf8(&c.sel.borrow()).unwrap(), "search", pxui_types::TextTraits::SEARCH);
        if let Some(v) = changed {
            keep_text(c, &v);
        }
    });
}

pub fn search_field_icon_clear_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.search_field = id, &|ui| ui.register_search_field_body("boxed", boxed_search));
    let script = |ui: &Ui| {
        let p = mid(tree_node(ui, Role::TextField, "Find").rect, 4.0);
        edit_script(p, vec![])
    };
    let got = swap_root("search_field", &install, 0, true, &script, &search_build);
    check(got.0 == 5, &format!("search_field: type, replace, undo left {} bytes, not hello", got.0));
    // the clear button is the body's part: a press on it clears, in both
    let clear_script = |ui: &Ui| {
        let p = mid(tree_node(ui, Role::TextField, "Find").rect, 4.0);
        let mut frames = click_on_at(p);
        frames.extend([vec![Event::TextInput("hello".into())], vec![], vec![], vec![]]);
        frames
    };
    let tail = |ui: &Ui| click_on(ui, Role::Button, "Clear");
    for custom in [false, true] {
        let mut ui = new_ui(None);
        ui.set_a11y(true);
        if custom {
            install(&mut ui);
        }
        let cells = Cells::default();
        let mut t = 0.0;
        let mut step = |ui: &mut Ui, e: Vec<Event>| {
            t += 0.1;
            ui.frame(&frame(t, e), &mut |ui| search_build(ui, &cells));
        };
        for _ in 0..3 {
            step(&mut ui, vec![]);
        }
        for e in clear_script(&ui) {
            step(&mut ui, e);
        }
        check(text_of(&cells) == "hello", &format!("search_field custom {custom}: typed {:?}", text_of(&cells)));
        for e in tail(&ui) {
            step(&mut ui, e);
        }
        check(text_of(&cells).is_empty(), &format!("search_field custom {custom}: the clear button left {:?}", text_of(&cells)));
        // Escape clears through the edit's undo stack: Command-Z brings the text back (it panicked)
        for e in click_on_at(mid(tree_node(&ui, Role::TextField, "Find").rect, 4.0)).into_iter().chain([vec![Event::TextInput("abc".into())], vec![], vec![key_down(Key::Escape)], vec![], command('z'), vec![]]) {
            step(&mut ui, e);
        }
        check(text_of(&cells) == "abc", &format!("search_field custom {custom}: undo after Escape left {:?}", text_of(&cells)));
        ui.destroy();
    }
    idle_allocs("search_field", &install, &search_build);
}

const SEARCH_EDITOR_FONT: pxui_types::Font = pxui_types::Font::BODY.family(1).size(26.0).weight(700).tracking(-0.02);
const SEARCH_EDITOR_INK: pxui_core::geom::Rgba = pxui_core::geom::Rgba::rgb(28, 102, 207);

fn styled_search(ui: &mut Ui, c: &SearchFieldConfig, _: &str, editor: &mut dyn FnMut(&mut Ui) -> bool) {
    ui.node_mut(&c.well).h = Size::Px(40.0);
    ui.part(Part::EDITOR, Node::DEFAULT.w(Size::Grow).h(Size::Grow).inset(Edges::ZERO.l(2.0))
        .look(Look::NONE.font(SEARCH_EDITOR_FONT).text(SEARCH_EDITOR_INK)));
    editor(ui);
}

fn unstyled_search_editor(ui: &mut Ui, c: &SearchFieldConfig, _: &str, editor: &mut dyn FnMut(&mut Ui) -> bool) {
    ui.node_mut(&c.well).h = Size::Px(40.0);
    ui.part(Part::EDITOR, Node::DEFAULT.w(Size::Grow).h(Size::Grow).inset(Edges::ZERO.l(2.0)));
    editor(ui);
}

fn search_editor_default_ink_stays_visible_on_focus() {
    use pxui_core::text::{PRAGMASEVKA, Text};
    let mut ui = Ui::create(input::Platform::Apple, Some(13.0), Text::new(&[DEPARTURE_MONO, PRAGMASEVKA]));
    ui.client_minor = 51;
    ui.set_a11y(true);
    pick(&mut ui, &|t, id| t.body.search_field = id, &|ui| ui.register_search_field_body("unstyled-search", unstyled_search_editor));
    let mut build = |ui: &mut Ui| { ui.search_field("Find", "", "Remix", "", pxui_types::TextTraits::SEARCH); };
    ui.frame(&frame(0.0, vec![]), &mut build);
    ui.frame(&frame(0.1, vec![]), &mut build);
    let point = mid(tree_node(&ui, Role::TextField, "Find").rect, 4.0);
    ui.frame(&frame(1.0, vec![move_to(point), press(point), release(point)]), &mut build);
    assert!(ui.text_input_focused());
    let visible = ui.output().draw.iter().flat_map(|list| list.instances.iter())
        .filter(|i| i.kind == pxui_types::draw::kind::MASK && i.color[3] != 0).count();
    assert_eq!(visible, 5, "focusing a custom editor with default ink erased the query");
    ui.destroy();
}

fn search_editor_paints_and_hits_with_its_body_style() {
    use pxui_core::text::{PRAGMASEVKA, Style, Text};
    const QUERY: &str = "remix";
    for custom in [true, false] {
        let mut ui = Ui::create(input::Platform::Apple, Some(13.0), Text::new(&[DEPARTURE_MONO, PRAGMASEVKA]));
        ui.set_a11y(true);
        if custom {
            pick(&mut ui, &|t, id| t.body.search_field = id, &|ui| ui.register_search_field_body("styled-search", styled_search));
        }
        let value = std::cell::RefCell::new(QUERY.to_owned());
        let step = |ui: &mut Ui, t, events| {
            ui.frame(&frame(t, events), &mut |ui| {
                let changed = ui.search_field("Find", "", &value.borrow(), "", pxui_types::TextTraits::SEARCH).map(str::to_owned);
                if let Some(changed) = changed { *value.borrow_mut() = changed; }
            });
        };
        let style = if custom { Style { font: 1, size: 26.0, weight: 700, tracking: -0.02 * 26.0, ..Style::default() } }
            else { Style { size: 13.0, ..Style::default() } };
        let key = pxui_text::content_key(&style, 0.0, QUERY, &[]);
        let metrics = ui.text_metrics(&style, 0.0, QUERY);
        let end = ui.text_mut().caret(key, QUERY.len()).x;
        for t in [0.0, 0.1] { step(&mut ui, t, vec![]); }
        let rect = tree_node(&ui, Role::TextField, "Find").rect;
        let query_glyphs = |ui: &Ui| {
            ui.output().draw.iter().flat_map(|l| l.instances.iter()).filter(|i| {
                let x = (i.rect[0] + i.rect[2]) * 0.5;
                i.kind == pxui_types::draw::kind::MASK && x >= rect.x && x < rect.x + rect.w
            }).copied().collect::<Vec<_>>()
        };
        let unfocused = query_glyphs(&ui);
        let (x, y) = mid(rect, 4.0);
        step(&mut ui, 1.0, vec![move_to((x, y)), press((x, y)), release((x, y))]);
        step(&mut ui, 1.1, vec![key_down(Key::End)]);
        assert_eq!(tree_node(&ui, Role::TextField, "Find").rect, rect);
        let ink = if custom { SEARCH_EDITOR_INK } else { ui.theme().tokens.foreground };
        let glyphs = query_glyphs(&ui);
        assert_eq!(glyphs.len(), QUERY.len(), "custom={custom}: query glyph count");
        assert!(glyphs.iter().all(|i| i.color == [ink.r, ink.g, ink.b, ink.a]), "custom={custom}: query ink");
        if custom {
            assert_eq!(glyphs.iter().map(|i| (i.rect, i.aux)).collect::<Vec<_>>(), unfocused.iter().map(|i| (i.rect, i.aux)).collect::<Vec<_>>(), "focus changed the body's glyphs");
        }
        assert_eq!(ui.output().platform.ime.unwrap().1, (2.0 + end).round() as i64, "custom={custom}: caret at end");

        // The first key signal returns its storage on the next frame.
        step(&mut ui, 1.2, vec![]);
        mem_sys::local_reset();
        step(&mut ui, 1.3, vec![]);
        assert_eq!(mem_sys::local_alloc_count(), 0, "custom={custom}: warm focused field");

        let plain = Style { size: style.size, ..Style::default() };
        let plain_key = pxui_text::content_key(&plain, 0.0, QUERY, &[]);
        let plain_metrics = ui.text_metrics(&plain, 0.0, QUERY);
        let text = ui.text_mut();
        let hit = |dx| text.hit(key, dx as f32, metrics.h / 2.0);
        let dx = if custom {
            (1..end as i64).find(|&dx| hit(dx) != text.hit(plain_key, dx as f32, plain_metrics.h / 2.0))
                .expect("the probe must distinguish the body font from the kit font")
        } else { 12 };
        let at = hit(dx);
        let point = (rect.x as i64 + 2 + dx, y);
        step(&mut ui, 2.0, vec![move_to(point), press(point), release(point)]);
        step(&mut ui, 2.1, vec![Event::TextInput("X".into())]);
        assert_eq!(*value.borrow(), format!("{}X{}", &QUERY[..at], &QUERY[at..]), "custom={custom}: click insertion");
        ui.destroy();
    }
}

pub fn focused_search_keeps_its_paint_text_after_another_editor() {
    let mut ui = new_ui(None);
    ui.set_a11y(true);
    let mut build = |ui: &mut Ui| {
        ui.panel("p", &Overlay::DEFAULT.name("p"), &mut |ui| {
            ui.search_field("Find", "?", "café", "search", pxui_types::TextTraits::SEARCH);
            ui.picker("Other", "Other", "", &PickerOpts::default(), (None, None, None), &mut |_, _| {});
        });
    };
    ui.frame(&frame(0.0, vec![]), &mut build);
    let point = mid(tree_node(&ui, Role::TextField, "Find").rect, 4.0);
    for e in click_on_at(point) {
        ui.frame(&frame(0.1, e), &mut build);
    }
    ui.frame(&frame(0.2, vec![key_down(Key::End)]), &mut build);
    let ime = ui.output().platform.ime;
    let search = tree_node(&ui, Role::TextField, "Find").rect;
    let ((_, y, _, _), caret) = ime.expect("search field has the keyboard");
    assert_eq!(y, search.y as i64);
    assert!(caret > 2, "the caret is at the end of café");
    ui.frame(&frame(0.3, vec![]), &mut build);
    assert_eq!(ui.output().platform.ime, ime);
    ui.destroy();
}

/// A text field whose editor is a 100-point ink box at the row's start, the label after it.
fn leading_field(ui: &mut Ui, c: &TextFieldConfig, text: &str, value: &str) {
    ui.set_look(&c.row, Look::NONE, c.state);
    ui.node_mut(&c.row).inset = Edges::ZERO.l(108.0);
    ui.text(&c.row, shown(text));
    let e = ui.part(Part::EDITOR, Node::DEFAULT.at(4.0, 2.0).w(Size::Px(100.0)).h(Size::Px(20.0)).look(Look::NONE.fill(ui_ink())));
    if !c.state.focused {
        ui.text(&e, value);
    }
}

fn text_field_build(ui: &mut Ui, c: &Cells) {
    ui.panel("p", &pxui_core::ui::Overlay::DEFAULT.name("p"), &mut |ui| {
        let changed = ui.text_field("Caption", std::str::from_utf8(&c.sel.borrow()).unwrap());
        if let Some(v) = changed {
            keep_text(c, &v);
        }
    });
}

pub fn text_field_leading_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.text_field = id, &|ui| ui.register_text_field_body("leading", leading_field));
    let script = |ui: &Ui| {
        let row = key_of(key_of(0x2c1b3c6d, "p"), "Caption");
        let p = mid(ui.part_rect(row, Part::EDITOR).unwrap(), 6.0);
        edit_script(p, vec![])
    };
    let got = swap_root("text_field", &install, 0, true, &script, &text_field_build);
    check(got.0 == 5, &format!("text_field: type, replace, undo left {} bytes, not hello", got.0));
    idle_allocs("text_field", &install, &text_field_build);
}

/// A line field with a 6-point inset and the ink look when idle.
fn inked_line(ui: &mut Ui, c: &LineFieldConfig, shown: &str) {
    ui.set_look(&c.field, if c.state.focused { Look::NONE } else { ink_look() }, c.state);
    ui.node_mut(&c.field).inset = Edges::ZERO.l(2.0);
    if !c.state.focused {
        ui.text(&c.field, shown);
    }
}

fn line_build(ui: &mut Ui, c: &Cells) {
    let now = text_of(c);
    let (text, _) = ui.line_field((10.0, 10.0), 200.0, 20.0, false, "type here", "Find", &now);
    keep_text(c, &text);
}

pub fn line_field_inked_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.line_field = id, &|ui| ui.register_line_field_body("inked", inked_line));
    let got = swap_root("line_field", &install, 0, true, &|_| edit_script((50, 20), vec![]), &line_build);
    check(got.0 == 5, &format!("line_field: type, replace, undo left {} bytes, not hello", got.0));
}

/// A value field with its fraction line on top and the value at the start.
fn topped_value(ui: &mut Ui, c: &ValueFieldConfig, o: &ValueFieldOpts, shown: &str) {
    ui.set_look(&c.field, if c.state.focused { Look::NONE } else { ink_look() }, c.state);
    if !c.state.focused {
        let n = ui.node("top".into(), Node::DEFAULT.at(0.0, 0.0).w(Size::Px(c.w * o.fraction.unwrap_or(0.0))).h(Size::Px(2.0)).look(ink_look()));
        let _ = n;
        let t = ui.node("shown".into(), Node::DEFAULT.at(2.0, 3.0).w(Size::Px(c.w)).h(Size::Px(14.0)));
        ui.text(&t, shown);
    }
}

fn value_build(ui: &mut Ui, c: &Cells) {
    let now = text_of(c);
    let o = ValueFieldOpts { fraction: Some(0.5), ..ValueFieldOpts::default() };
    let (text, _) = ui.value_field((10.0, 10.0), 120.0, 20.0, &o, &|_| true, None, None, "Amount", &now);
    keep_text(c, text.unwrap_or(&now));
}

pub fn value_field_topped_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.value_field = id, &|ui| ui.register_value_field_body("topped", topped_value));
    // a click opens the editor; Enter commits what the undo left
    let got = swap_root("value_field", &install, 0, true, &|_| edit_script((50, 20), vec![vec![key_down(Key::Enter)], vec![]]), &value_build);
    check(got.0 == 5, &format!("value_field: type, replace, undo left {} bytes, not hello", got.0));
}

/// A picker field with an ink look and no placeholder.
fn inked_picker_field(ui: &mut Ui, c: &PickerFieldConfig, _placeholder: &str) {
    ui.set_look(&c.search, ink_look(), c.state);
}

fn picker_build(ui: &mut Ui, c: &Cells) {
    ui.panel("p", &pxui_core::ui::Overlay::DEFAULT.name("p"), &mut |ui| {
        let now = text_of(c);
        let mut fill = |q: &str, rows: &mut pxui_core::ui::PickRows| {
            for r in ["Alpha", "Beta", "Gamma"].iter().filter(|r| r.to_lowercase().contains(q)) { rows.push(pxui_types::ui::PickRow::new(r)); }
        };
        let (q, pick) = { let r = ui.picker("Find", "Find", &now, &pxui_core::ui::PickerOpts::default(), (None, None, None), &mut fill); (r.query.to_owned(), r.pick) };
        keep_text(c, &q);
        if let Pick::Pick(i) = pick {
            c.row.set(Some(i as usize));
        }
    });
}

pub fn picker_field_inked_body() {
    let install = |ui: &mut Ui| pick(ui, &|t, id| t.body.picker_field = id, &|ui| ui.register_picker_field_body("inked", inked_picker_field));
    // the picker takes the keyboard itself: type, select all, replace, undo, then Enter picks the first row left
    let script = |_: &Ui| {
        let mut frames = vec![vec![Event::TextInput("be".into())], vec![], command('a'), vec![Event::TextInput("ga".into())], vec![], command('z'), vec![]];
        frames.extend([vec![key_down(Key::Enter)], vec![]]);
        frames
    };
    let got = swap_root("picker_field", &install, 0, true, &script, &picker_build);
    check(got.0 > 0, "picker_field: the typing gave no query");
}

thread_local! { static TAB_RUNS: Cell<u32> = const { Cell::new(0) }; }

fn counting_tab(ui: &mut Ui, c: &TabConfig, text: &str, detail: &str) {
    TAB_RUNS.with(|r| r.set(r.get() + 1));
    fixed_tab(ui, c, text, detail);
}

/// A tab inside a kept view runs no body while the view is kept.
pub fn kept_view_runs_no_item_body() {
    let mut ui = new_ui(None);
    pick(&mut ui, &|t, id| t.body.tabs = id, &|ui| ui.register_tabs_body("counting", counting_tab));
    let mut counts = Vec::new();
    for k in 0..12 {
        ui.frame(&frame(k as f64 * 0.1, vec![]), &mut |ui| {
            ui.panel("p", &pxui_core::ui::Overlay::DEFAULT.window().name("p"), &mut |ui| {
                ui.view("v", 1, Size::Grow, Size::Fit, &mut |ui| {
                    ui.tabs("tabs", "tabs", 2, &|i| pxui_core::ui::Segment::new(["A", "B"][i]), Some(0), 0, false);
                });
            })
        });
        counts.push(TAB_RUNS.with(|r| r.get()));
    }
    check(counts[11] > 0 && counts[11] == counts[5], &format!("a tab's body ran in a kept view: {counts:?}"));
    ui.destroy();
}

pub const CASES: &[(&str, fn())] = &[
    ("toggle_checkbox_body", toggle_checkbox_body),
    ("slider_custom_thumb", slider_custom_thumb),
    ("busy_step_custom_body", busy_step_custom_body),
    ("progress_without_track_keeps_accessibility", progress_without_track_keeps_accessibility),
    ("theme_file_selects_body", theme_file_selects_body),
    ("unknown_body_is_error", unknown_body_is_error),
    ("a_theme_from_another_ui_never_selects_another_body", a_theme_from_another_ui_never_selects_another_body),
    ("registering_a_name_again_consumes_no_id", registering_a_name_again_consumes_no_id),
    ("button_pill_body", button_pill_body),
    ("button_outside_panel_takes_theme_row_h", button_outside_panel_takes_theme_row_h),
    ("button_opts_uses_a_registered_body", button_opts_uses_a_registered_body),
    ("button_icon_size_stacks_over_the_text", button_icon_size_stacks_over_the_text),
    ("duplicate_key_buttons_own_their_parts", duplicate_key_buttons_own_their_parts),
    ("icon_button_round_body", icon_button_round_body),
    ("icon_button_uses_a_registered_body", icon_button_uses_a_registered_body),
    ("icon_button_press_runs_the_callers_curves", icon_button_press_runs_the_callers_curves),
    ("icon_button_is_the_transport_key", icon_button_is_the_transport_key),
    ("icon_button_draws_the_apps_icon_like_the_transport_key", icon_button_draws_the_apps_icon_like_the_transport_key),
    ("icon_button_body_receives_the_drawing", icon_button_body_receives_the_drawing),
    ("checkbox_mark_body", checkbox_mark_body),
    ("checkbox_space_warm_zero_alloc", checkbox_space_warm_zero_alloc),
    ("radio_mark_body", radio_mark_body),
    ("spinner_three_dots_body", spinner_three_dots_body),
    ("badge_box_body", badge_box_body),
    ("label_rule_body", label_rule_body),
    ("footer_bare_body", footer_bare_body),
    ("grip_wide_band_body", grip_wide_band_body),
    ("panel_banded_body", panel_banded_body),
    ("window_banded_body", window_banded_body),
    ("popup_banded_body", popup_banded_body),
    ("modal_banded_body", modal_banded_body),
    ("dialog_column_body", dialog_column_body),
    ("inspector_section_plain_body", inspector_section_plain_body),
    ("inspector_row_bullet_body", inspector_row_bullet_body),
    ("split_spacer_body", split_spacer_body),
    ("split_gripless_body", split_gripless_body),
    ("scroll_view_square_body", scroll_view_square_body),
    ("toast_chip_body", toast_chip_body),
    ("tip_dark_body", tip_dark_body),
    ("kept_view_runs_no_container_body", kept_view_runs_no_container_body),
    ("tab_fixed_body", tab_fixed_body),
    ("segment_sliding_body", segment_sliding_body),
    ("dropdown_pill_body", dropdown_pill_body),
    ("menu_item_dotted_body", menu_item_dotted_body),
    ("menu_bar_cell_body", menu_bar_cell_body),
    ("context_menu_bar_body", context_menu_bar_body),
    ("selection_list_bullet_body", selection_list_bullet_body),
    ("tree_boxed_body", tree_boxed_body),
    ("table_row_ruled_body", table_row_ruled_body),
    ("table_head_flat_body", table_head_flat_body),
    ("shared_table_columns_fill_the_remaining_width", shared_table_columns_fill_the_remaining_width),
    ("table_with_widget_cell", table_with_widget_cell),
    ("picker_label_body", picker_label_body),
    ("kept_view_runs_no_item_body", kept_view_runs_no_item_body),
    ("search_field_icon_clear_body", search_field_icon_clear_body),
    ("search_editor_default_ink_stays_visible_on_focus", search_editor_default_ink_stays_visible_on_focus),
    ("search_editor_paints_and_hits_with_its_body_style", search_editor_paints_and_hits_with_its_body_style),
    ("focused_search_keeps_its_paint_text_after_another_editor", focused_search_keeps_its_paint_text_after_another_editor),
    ("text_field_leading_body", text_field_leading_body),
    ("line_field_inked_body", line_field_inked_body),
    ("value_field_topped_body", value_field_topped_body),
    ("picker_field_inked_body", picker_field_inked_body),
];
