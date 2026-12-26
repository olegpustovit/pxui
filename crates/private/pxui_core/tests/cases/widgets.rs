//! The desktop widget set (`ui_widgets.rs`): one interaction case per widget through synthetic
//! input, their accessibility roles and states, zero allocations warm, busy animations through
//! patches with no rebuild, and virtual list, tree and table building only visible rows of 100,000.
use crate::support::*;
use input::{Event, Key};
use pxui_core::a11y::{state, A11yAction, A11yNode, A11yTree, Action, Role, Value};
use pxui_core::geom::Rgba;
use pxui_core::ui::*;
use std::rc::Rc;

pub const W: i64 = 480;
pub const H: i64 = 760;
pub const NAMES: [&str; 8] = ["alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta"];
pub const MENUS: [(&str, &[&str]); 2] = [("File", &["New", "Open", "Quit"]), ("Edit", &["Undo", "Redo", "Cut", "Copy"])];
pub const BIG: usize = 100_000;
pub const TOAST_SECONDS: f64 = 5.0;

fn at_keys(keys: Vec<Key>, t: f64, events: Vec<Event>) -> input::frame::Frame {
    let mut f = frame_at(keys, 1.0, t, events);
    f.input.size = (W, H);
    f
}

fn at(t: f64, events: Vec<Event>) -> input::frame::Frame {
    at_keys(vec![], t, events)
}

fn find<'a>(t: &'a A11yTree, role: Role, name: &str) -> Option<&'a A11yNode> {
    t.nodes.iter().find(|n| n.role == role && t.str(n.name) == name)
}

fn node(ui: &Ui, role: Role, name: &str) -> A11yNode {
    let t = ui.output().a11y;
    *find(t, role, name).unwrap_or_else(|| panic!("no {role:?} {name:?} in {:?}", t.nodes.iter().map(|n| (n.role, t.str(n.name))).collect::<Vec<_>>()))
}

fn centre(n: &A11yNode) -> (i64, i64) {
    ((n.rect.x + n.rect.w / 2.0) as i64, (n.rect.y + n.rect.h / 2.0) as i64)
}

/// Everything the widgets hold between frames, as an app keeps it.
pub struct S {
    pub check: bool,
    pub radio: usize,
    pub slider: f32,
    pub tab: usize,
    pub seg: usize,
    pub drop: usize,
    pub picked: Option<(usize, usize)>,
    pub list: Vec<u8>,
    pub mode: pxui_core::ui::SelectMode,
    pub activated: Option<usize>,
    pub nodes: Vec<TreeNode>,
    pub open: Vec<u8>,
    pub tree_sel: Option<usize>,
    pub visible: Vec<u32>,
    /// the content revision of `nodes` and `open` the tree is told (`None`: rows re-derived every build)
    pub tree_revision: Option<u64>,
    pub shown: usize,
    pub list_anchor: Option<usize>,
    pub widths: [pxui_types::ffi::PxuiColumnWidth; 3],
    pub table_flags: Vec<u8>,
    pub table_anchor: Option<usize>,
    pub sort: Option<(i64, bool)>,
    pub search: String,
    pub icon: u32,
    pub toasts: usize,
    pub gone: Option<usize>,
    pub busy: Vec<Handle>,
    pub image: Option<Image>,
    pub add: Option<Handle>,
    pub scroll: Option<Handle>,
    pub list_frame: Option<Handle>,
}

impl S {
    pub fn new() -> S {
        let nodes = (0..BIG).map(|i| TreeNode { depth: if i % 10 == 0 { 0 } else { 1 }, children: (i % 10 == 0) as u8 }).collect();
        S {
            check: false, radio: 0, slider: 0.25, tab: 0, seg: 0, drop: 0, picked: None, list: vec![0; BIG], mode: pxui_core::ui::SelectMode::Single, activated: None,
            nodes, open: vec![0; BIG], tree_sel: None, visible: vec![0; BIG], tree_revision: None, shown: 0, list_anchor: None,
            widths: [0, 1, 2].map(|id| pxui_types::ffi::PxuiColumnWidth { id, w: 80.0, reserved: 0 }), table_flags: vec![0; BIG], table_anchor: None, sort: Some((0, true)),
            search: String::new(), icon: 0, toasts: 0, gone: None, busy: Vec::with_capacity(4), image: None, add: None, scroll: None, list_frame: None,
        }
    }
}

fn names(i: usize, put: &mut dyn FnMut(&str)) {
    put(NAMES[i % NAMES.len()]);
}

fn cells(i: usize, c: usize, put: &mut dyn FnMut(&str)) {
    put(NAMES[(i + c) % NAMES.len()]);
}

/// A fixed-height box for a widget that fills its parent.
fn sized(ui: &mut Ui, label: &str, h: f32, f: &mut dyn FnMut(&mut Ui)) {
    let b = ui.node_ref(label, &Node::DEFAULT.h(Size::Px(h)));
    ui.within(&b, f);
}

/// The menu bar at the root, then one panel of every new widget (two columns), then the toasts.
pub fn all(ui: &mut Ui, s: &mut S) {
    body(ui, s);
    toasts(ui, s);
}

/// The toasts, at the root (outside any cached view).
pub fn toasts(ui: &mut Ui, s: &mut S) {
    let toasts = [pxui_core::ui::Toast::new(1, "Saved"), pxui_core::ui::Toast::new(2, "Exported")];
    if let Some(i) = ui.toasts("toasts", &toasts[..s.toasts], TOAST_SECONDS).chosen {
        s.gone = Some(i);
    }
}

/// The menu bar and both columns of widgets.
pub fn body(ui: &mut Ui, s: &mut S) {
    if let Some(p) = ui.menu_bar_result("menus", MENUS.len(), &|m| (MENUS[m].0, MENUS[m].1.len()), &|m, i| MENUS[m].1[i]).0 {
        s.picked = Some(p);
    }
    s.busy.clear();
    let row = ui.node("columns".into(), Node::DEFAULT.w(Size::Px(W as f32)).h(Size::Fit).axis(Axis::Row).at(0.0, 24.0));
    ui.within(&row, &mut |ui| {
        let left = ui.node("left".into(), Node::DEFAULT.w(Size::Px(240.0)));
        ui.within(&left, &mut |ui| {
            s.check = s.check ^ ui.checkbox("Check", "Check", s.check, &pxui_core::ui::Checkbox::DEFAULT).clicked;
            s.radio = ui.pick_radio("Radio", "Radio", 3, &|i| pxui_core::ui::Segment::new(["One", "Two", "Three"][i]), Some(s.radio), 0).1.unwrap_or(0);
            s.slider = ui.slider_result("Level", "Level", s.slider, 0.0..=1.0, &pxui_core::ui::Slider::DEFAULT).1;
            ui.progress("Done", "Done", Some(0.5));
            let p = ui.progress("Busy", "Busy", None);
            s.busy.push(p);
            let sp = ui.spinner("Spin", "Spin");
            s.busy.push(sp);
            s.tab = ui.tabs("Tabs", "Tabs", 3, &|i| pxui_core::ui::Segment::new(["Alpha", "Beta", "Gamma"][i]), Some(s.tab), 0, false).1.unwrap_or(s.tab);
            s.seg = ui.segmented_opts("Mode", "Mode", &[Segment::new("A"), Segment::new("B"), Segment::new("C")], Some(s.seg), &SegmentedOpts::DEFAULT).1.unwrap_or(s.seg);
            s.drop = ui.pick_dropdown("Pick", "Pick", NAMES.len(), &|i| pxui_core::ui::Segment::new(NAMES[i]), Some(s.drop), 0).1.unwrap_or(0);
            let holder = ui.node("add-row".into(), Node::DEFAULT.h(Size::Px(24.0)).axis(Axis::Row).padding(Edges::ZERO.l(12.0).t(2.0)));
            ui.within(&holder, &mut |ui| {
                if ui.icon_button("Add", Icon::Glyph('+'), "Add", &IconButton::DEFAULT, None).clicked {
                    s.icon += 1;
                }
            });
            s.add = ui.box_of_key(key_of(holder.box_key, "Add"));
            ui.badge("count", "count", "12");
            if let Some(q) = ui.search_field("Search", "/", &s.search, "Search", pxui_types::TextTraits::SEARCH) {
                s.search = q.to_owned();
            }
            // the field's response is what its whole signal says (`input_response` reads only the parts it keeps)
            let r = ui.input_response(None).expect("the search field's response");
            let signal = ui.signal(&r.handle);
            assert_eq!((r.clicked, r.hovered, r.held, r.focused, r.activated, r.secondary),
                (signal.clicked, signal.hovered, signal.held, ui.focused(&r.handle), signal.clicked && !signal.released, signal.pressed && signal.button == Some(input::MouseButton::RightButton)));
            s.scroll = Some(ui.scroll_view("Scroll", Node::DEFAULT.h_px(60.0), &mut |ui| {
                for name in NAMES {
                    let n = ui.node_ref(name, &Node::DEFAULT.w(Size::Px(400.0)).h(Size::Px(24.0)));
                    ui.text(&n, name);
                }
            }));
            if let Some(scroll) = s.scroll { ui.a11y_name(&scroll, "Scroll"); }
            if let Some(image) = s.image.clone() {
                ui.image("Picture", &image, pxui_core::draw::Fit::Contain, Size::Px(48.0), Size::Px(32.0));
            }
        });
        let right = ui.node("right".into(), Node::DEFAULT.w(Size::Px(240.0)));
        ui.within(&right, &mut |ui| {
            let b = ui.node("list-box".into(), Node::DEFAULT.h(Size::Px(120.0)));
            ui.within(&b, &mut |ui| {
                if let Some(a) = ui.selection_rows("List", BIG, &|i| i as i64, &mut s.list, &mut s.list_anchor, None, &pxui_core::ui::SelectionList::DEFAULT.mode(s.mode), &mut |ui, i, _| if i < BIG { names(i, &mut |t| ui.item_text(t)) }).activated {
                    s.activated = Some(a);
                }
            });
            s.list_frame = ui.box_of_key(key_of(b.box_key, "List"));
            sized(ui, "tree-box", 120.0, &mut |ui| {
                s.shown = { let r = ui.tree("Tree", &s.nodes, &mut s.open, &mut s.tree_sel, &mut s.visible, s.tree_revision, &mut |ui, i| names(i, &mut |t| ui.item_text(t))); (r.activated, r.shown) }.1;
            });
            sized(ui, "table-box", 150.0, &mut |ui| {
                let columns = [0, 1, 2].map(|id| pxui_core::ui_lists::ColumnSpec { id, share: 0.0, w: 80.0, grip: true, sortable: true });
                ui.table("Table", &columns, &["Name", "Next", "More"], &mut s.widths, &mut s.sort, BIG, &|i| i as i64, &mut s.table_flags, &mut s.table_anchor, None, (pxui_types::ui::SelectMode::Single, false, false), 24.0, 24.0, 0, &mut |ui, r, c, _| cells(r, c, &mut |t| ui.item_text(t)));
            });
        });
    });
}

/// A UI with `s` built over two frames.
fn warm(s: &mut S) -> Ui {
    let mut ui = new_ui(None);
    ui.set_a11y(true); // these cases read roles and values from the tree
    for t in 0..2 {
        ui.frame(&at(t as f64 * 0.1, vec![]), &mut |ui| all(ui, s));
    }
    ui
}

/// Click the centre of `p` (move, press, release, then a quiet frame), from time `t`.
fn click(ui: &mut Ui, s: &mut S, t: f64, p: (i64, i64)) {
    click_with(ui, s, t, p, vec![]);
}

fn click_with(ui: &mut Ui, s: &mut S, t: f64, p: (i64, i64), keys: Vec<Key>) {
    for (i, e) in [vec![move_to(p)], vec![press(p)], vec![release(p)], vec![]].into_iter().enumerate() {
        ui.frame(&at_keys(keys.clone(), t + i as f64 * 0.1, e), &mut |ui| all(ui, s));
    }
}

/// Press keys (one frame each, then a quiet frame), from time `t`.
fn keys(ui: &mut Ui, s: &mut S, t: f64, ks: &[Key]) {
    for (i, k) in ks.iter().enumerate() {
        ui.frame(&at(t + i as f64 * 0.1, vec![Event::KeyPressed(*k)]), &mut |ui| all(ui, s));
    }
    ui.frame(&at(t + ks.len() as f64 * 0.1, vec![]), &mut |ui| all(ui, s));
}

/// Tab until the focused node is `role` `name`; panics after 60 stops.
fn tab_to(ui: &mut Ui, s: &mut S, t: f64, role: Role, name: &str) {
    for i in 0..60 {
        if node(ui, role, name).states & state::FOCUSED != 0 {
            return;
        }
        ui.frame(&at(t + i as f64 * 0.01, vec![Event::KeyPressed(Key::Tab)]), &mut |ui| all(ui, s));
    }
    panic!("Tab never reached {role:?} {name}");
}

fn widgets_checkbox() {
    let mut s = S::new();
    let mut ui = warm(&mut s);
    let n = node(&ui, Role::CheckBox, "Check");
    check(n.states & state::CHECKABLE != 0 && n.states & state::CHECKED == 0, "checkbox starts unchecked in the tree");
    click(&mut ui, &mut s, 1.0, centre(&n));
    check(s.check && node(&ui, Role::CheckBox, "Check").states & state::CHECKED != 0, "a click checks it");
    tab_to(&mut ui, &mut s, 2.0, Role::CheckBox, "Check");
    keys(&mut ui, &mut s, 3.0, &[Key::Space]);
    check(!s.check, "Space unchecks it");
    ui.destroy();
}

fn widgets_radio() {
    let mut s = S::new();
    let mut ui = warm(&mut s);
    { let p = centre(&node(&ui, Role::Radio, "Three")); click(&mut ui, &mut s, 1.0, p); }
    check(s.radio == 2 && node(&ui, Role::Radio, "Three").states & state::CHECKED != 0, "a click chooses Three");
    tab_to(&mut ui, &mut s, 2.0, Role::Group, "Radio");
    keys(&mut ui, &mut s, 3.0, &[Key::ArrowDown]);
    check(s.radio == 0, &format!("Down wraps to One: {}", s.radio));
    keys(&mut ui, &mut s, 4.0, &[Key::ArrowUp]);
    check(s.radio == 2, "Up wraps back to Three");
    ui.destroy();
}

fn widgets_slider() {
    let mut s = S::new();
    let mut ui = warm(&mut s);
    let n = node(&ui, Role::Slider, "Level");
    let y = (n.rect.y + n.rect.h / 2.0) as i64;
    let x = |f: f32| (n.rect.x + 4.0 + f * (n.rect.w - 8.0)).round() as i64;
    // press at a quarter, drag to three quarters, release
    for (t, e) in [(1.0, vec![move_to((x(0.1), y))]), (1.1, vec![press((x(0.1), y))]), (1.2, vec![move_to((x(0.75), y))]), (1.3, vec![release((x(0.75), y))])] {
        ui.frame(&at(t, e), &mut |ui| all(ui, &mut s));
    }
    check((s.slider - 0.75).abs() < 0.02, &format!("a drag to three quarters: {}", s.slider));
    tab_to(&mut ui, &mut s, 2.0, Role::Slider, "Level");
    keys(&mut ui, &mut s, 3.0, &[Key::Home, Key::ArrowRight, Key::ArrowRight]);
    check((s.slider - 0.02).abs() < 1e-4, &format!("Home then two steps: {}", s.slider));
    let n = node(&ui, Role::Slider, "Level");
    let Value::Number { now, min, max, step, .. } = n.value else { panic!("the slider's value is not a number: {:?}", n.value) };
    check((now - 0.02).abs() < 1e-6 && (min, max) == (0.0, 1.0) && (step - 0.01).abs() < 1e-6, &format!("the value in the tree: {:?}", n.value));
    ui.inject_a11y(&[A11yAction { id: n.id, action: Action::SetValue, payload: 0.5, end: 0.0 }]);
    ui.frame(&at(4.0, vec![]), &mut |ui| all(ui, &mut s));
    check(s.slider == 0.5, "SetValue moves it");
    check(matches!(node(&ui, Role::Slider, "Level").value, Value::Number { now: 0.5, .. }), "the number follows");
    // right to left: the end is at the left
    ui.set_dir(Direction::Rtl);
    for t in 0..2 {
        ui.frame(&at(5.0 + t as f64 * 0.1, vec![]), &mut |ui| all(ui, &mut s));
    }
    let n = node(&ui, Role::Slider, "Level");
    let p = ((n.rect.x + 5.0) as i64, y);
    click(&mut ui, &mut s, 6.0, p);
    check(s.slider > 0.97, &format!("a press at the left end under RTL is the top: {}", s.slider));
    ui.destroy();
}

/// The indeterminate bar and the spinner move through patches: no frame, no build, no allocation.
fn widgets_busy_patches() {
    let mut s = S::new();
    let mut ui = new_ui(None);
    ui.set_a11y(true);
    let build = |ui: &mut Ui, s: &mut S| {
        ui.view("busy", 1, Size::Px(240.0), Size::Px(100.0), &mut |ui| {
            s.busy.clear();
            let p = ui.progress("Busy", "Busy", None);
            s.busy.push(p);
            let sp = ui.spinner("Spin", "Spin");
            s.busy.push(sp);
            ui.progress("Done", "Done", Some(0.5));
        });
    };
    for t in 0..3 {
        ui.frame(&at(t as f64 * 0.1, vec![]), &mut |ui| build(ui, &mut s));
    }
    let tree = ui.output().a11y;
    let done = find(tree, Role::Progress, "Done").expect("determinate");
    check(done.value == Value::Number { now: 50.0, min: 0.0, max: 100.0, step: 1.0, text: Default::default() }, &format!("a half bar reads 50 of 100: {:?}", done.value));
    check(find(tree, Role::Progress, "Busy").unwrap().states & state::BUSY != 0, "the sweep is busy");
    let busy = s.busy.clone();
    let revision = ui.draw_revision();
    // a kept frame declares the root and its view box only
    ui.frame(&at(0.4, vec![]), &mut |ui| build(ui, &mut s));
    check(ui.built_nodes() <= 2, &format!("a kept frame built {} nodes", ui.built_nodes()));
    for i in 0..5 {
        for h in &busy {
            ui.busy_step(h, 1.0 + i as f64 / 60.0);
        }
    }
    mem_sys::local_reset();
    let before = mem_sys::local_alloc_count();
    let mut moved = 0;
    for i in 0..60 {
        for h in &busy {
            moved += ui.busy_step(h, 2.0 + i as f64 / 60.0) as u32;
        }
        check(!ui.wants_frame(&[], 2.0 + i as f64 / 60.0), "a patch asked for a frame");
    }
    let allocs = mem_sys::local_alloc_count() - before;
    check(allocs == 0, &format!("{allocs} allocations in 60 animated steps"));
    check(moved == 120 && ui.draw_revision() > revision, &format!("{moved} steps moved"));
    check(ui.built_nodes() <= 2, "a patch built nodes");
    // reduced motion: nothing moves
    let mut theme = *ui.theme();
    theme.tokens.reduced_motion = true;
    ui.set_theme(theme);
    check(!ui.busy_step(&busy[1], 3.0), "a spinner turns under reduced motion");
    ui.destroy();
}

fn widgets_tabs_segmented() {
    let mut s = S::new();
    let mut ui = warm(&mut s);
    { let p = centre(&node(&ui, Role::Tab, "Gamma")); click(&mut ui, &mut s, 1.0, p); }
    check(s.tab == 2 && node(&ui, Role::Tab, "Gamma").states & state::SELECTED != 0, "a click selects Gamma");
    tab_to(&mut ui, &mut s, 2.0, Role::TabList, "Tabs");
    keys(&mut ui, &mut s, 3.0, &[Key::ArrowRight]);
    check(s.tab == 0, "Right wraps to Alpha");
    // on the release frame itself only the clicked tab reads as selected (no stale Alpha)
    let p = centre(&node(&ui, Role::Tab, "Gamma"));
    for (i, e) in [vec![move_to(p)], vec![press(p)], vec![release(p)]].into_iter().enumerate() {
        ui.frame(&at(3.5 + i as f64 * 0.05, e), &mut |ui| all(ui, &mut s));
    }
    let selected: Vec<_> = ["Alpha", "Beta", "Gamma"].into_iter().filter(|t| node(&ui, Role::Tab, t).states & state::SELECTED != 0).collect();
    check(s.tab == 2 && selected == ["Gamma"], &format!("the release frame's selection: {selected:?}"));
    { let p = centre(&node(&ui, Role::Radio, "B")); click(&mut ui, &mut s, 4.0, p); }
    check(s.seg == 1, "a click picks segment B");
    tab_to(&mut ui, &mut s, 5.0, Role::Radio, "B");
    keys(&mut ui, &mut s, 6.0, &[Key::ArrowRight, Key::ArrowRight]);
    check(s.seg == 2, "Right moves to C and holds there");
    ui.destroy();
}

fn widgets_dropdown() {
    let mut s = S::new();
    let mut ui = warm(&mut s);
    let button = node(&ui, Role::ComboBox, "Pick");
    click(&mut ui, &mut s, 1.0, centre(&button));
    check(node(&ui, Role::ComboBox, "Pick").states & state::EXPANDED != 0, "a click opens it");
    { let p = centre(&node(&ui, Role::MenuItem, "delta")); click(&mut ui, &mut s, 2.0, p); }
    check(s.drop == 3 && find(ui.output().a11y, Role::MenuItem, "beta").is_none(), &format!("picking delta closes it: {}", s.drop));
    tab_to(&mut ui, &mut s, 3.0, Role::ComboBox, "Pick");
    keys(&mut ui, &mut s, 4.0, &[Key::ArrowDown, Key::ArrowDown, Key::Enter]);
    check(s.drop == 4, &format!("Down opens, Down moves, Enter picks: {}", s.drop));
    keys(&mut ui, &mut s, 5.0, &[Key::ArrowDown]);
    click(&mut ui, &mut s, 6.0, (470, 700));
    check(find(ui.output().a11y, Role::MenuItem, "beta").is_none(), "a press outside closes it");
    ui.destroy();
}

fn widgets_menu_bar() {
    let mut s = S::new();
    let mut ui = warm(&mut s);
    { let p = centre(&node(&ui, Role::MenuItem, "File")); click(&mut ui, &mut s, 1.0, p); }
    check(find(ui.output().a11y, Role::MenuItem, "Open").is_some(), "File opens");
    // hovering Edit while File is open switches to it
    let edit = centre(&node(&ui, Role::MenuItem, "Edit"));
    for t in [2.0, 2.1] {
        ui.frame(&at(t, vec![move_to(edit)]), &mut |ui| all(ui, &mut s));
    }
    check(find(ui.output().a11y, Role::MenuItem, "Redo").is_some() && find(ui.output().a11y, Role::MenuItem, "Open").is_none(), "hover switches to Edit");
    { let p = centre(&node(&ui, Role::MenuItem, "Cut")); click(&mut ui, &mut s, 3.0, p); }
    check(s.picked == Some((1, 2)) && find(ui.output().a11y, Role::MenuItem, "Cut").is_none(), &format!("Cut picked: {:?}", s.picked));
    tab_to(&mut ui, &mut s, 4.0, Role::MenuBar, "menus");
    keys(&mut ui, &mut s, 5.0, &[Key::ArrowRight, Key::ArrowDown, Key::ArrowDown, Key::Enter]);
    check(s.picked == Some((0, 1)), &format!("from Edit, Right, Down, Down, Enter picks File/Open: {:?}", s.picked));
    ui.destroy();
}

fn widgets_tip_and_icon() {
    let mut s = S::new();
    let mut ui = warm(&mut s);
    let add = node(&ui, Role::Button, "Add");
    click(&mut ui, &mut s, 1.0, centre(&add));
    check(s.icon == 1, "the icon button clicks");
    let tip = |ui: &mut Ui, s: &mut S| {
        let h = all_and_tip(ui, s);
        ui.tooltip(&h, "Add a row");
    };
    for t in 0..6 {
        ui.frame(&at(2.0 + t as f64 * 0.1, vec![move_to(centre(&add))]), &mut |ui| tip(ui, &mut s));
    }
    check(find(ui.output().a11y, Role::Tooltip, "Add a row").is_some(), "a resting pointer shows the tip");
    let badge = node(&ui, Role::Label, "count");
    check(ui.output().a11y.value_text(&badge) == "12", "the badge's count");
    ui.destroy();
}

/// `all` plus a handle on the icon button.
fn all_and_tip(ui: &mut Ui, s: &mut S) -> Handle {
    all(ui, s);
    s.add.expect("the icon button")
}

fn widgets_scroll_view() {
    let mut s = S::new();
    let mut ui = warm(&mut s);
    let n = node(&ui, Role::ScrollArea, "Scroll");
    let p = centre(&n);
    ui.frame(&at(1.0, vec![move_to(p)]), &mut |ui| all(ui, &mut s));
    for t in 0..20 {
        ui.frame(
            &at(1.1 + t as f64 * 0.05, vec![Event::Scrolled((3.0, -3.0))]),
            &mut |ui| all(ui, &mut s),
        );
    }
    for t in 0..40 {
        ui.frame(&at(2.5 + t as f64 * 0.05, vec![]), &mut |ui| all(ui, &mut s));
    }
    let scroll = s.scroll.expect("scroll view");
    check(ui.scroll_offset(&scroll) > 0.0, &format!("the wheel scrolls it down: {}", ui.scroll_offset(&scroll)));
    check(ui.scroll_offset_x(&scroll) > 0.0, &format!("and sideways: {}", ui.scroll_offset_x(&scroll)));
    ui.destroy();
}

/// Right to left, content wider than its scroll view starts at the right edge (the logical start)
/// and the sideways wheel brings its left part in; a node's text sits its start inset from the right.
fn widgets_scroll_view_rtl() {
    let mut ui = new_ui(None);
    ui.set_dir(Direction::Rtl);
    let (view, row) = (std::cell::Cell::new(None), std::cell::Cell::new(None));
    let mut build = |ui: &mut Ui| {
        view.set(Some(ui.scroll_view("Scroll", Node::DEFAULT.w_px(200.0).h_px(60.0), &mut |ui| {
            let n = ui.node("wide".into(), Node::DEFAULT.w(Size::Px(400.0)).h(Size::Px(24.0)).inset(Edges::ZERO.l(8.0)));
            ui.text(&n, "alpha");
            row.set(Some(n));
        })));
    };
    for t in 0..2 {
        ui.frame(&at(t as f64 * 0.1, vec![]), &mut build);
    }
    let (v, r) = (ui.rect(&view.get().unwrap()), ui.rect(&row.get().unwrap()));
    check((r.x + r.w - (v.x + v.w - 1.0)).abs() < 0.01, &format!("the content ends at the view's right edge: {r:?} in {v:?}"));
    // the text: the only mask instances, ending 8 points from the row's right edge
    let glyphs: Vec<_> = ui.output().draw.iter().flat_map(|l| l.instances.iter()).filter(|i| i.kind == pxui_core::draw::kind::MASK).map(|i| i.rect).collect();
    let right = glyphs.iter().map(|g| g[2]).fold(f32::MIN, f32::max);
    check(!glyphs.is_empty() && right <= v.x + v.w - 1.0 - 8.0 + 0.5 && right > v.x + v.w - 40.0, &format!("the text sits at the start inset from the right: {right} in {v:?}"));
    let p = ((v.x + 50.0) as i64, (v.y + 20.0) as i64);
    ui.frame(&at(1.0, vec![move_to(p)]), &mut build);
    for t in 0..10 {
        ui.frame(
            &at(1.1 + t as f64 * 0.05, vec![Event::Scrolled((-3.0, 0.0))]),
            &mut build,
        );
    }
    let h = view.get().unwrap();
    let moved = ui.rect(&row.get().unwrap());
    check(ui.scroll_offset_x(&h) > 0.0 && moved.x > r.x, &format!("a swipe to the right brings the left part in: {} {moved:?}", ui.scroll_offset_x(&h)));
    ui.destroy();
}

/// At a compact density the switch sits `space(2)` from its row's end and its hit shape follows it.
fn widgets_compact_toggle_hit() {
    let mut ui = new_ui(None);
    ui.set_a11y(true);
    let mut theme = Theme::default();
    theme.tokens.density = 0.84;
    ui.set_theme(theme);
    let on = std::cell::Cell::new(false);
    let mut build = |ui: &mut Ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| on.set(ui.toggle("Animate", on.get()))); };
    for t in 0..2 {
        ui.frame(&at(t as f64 * 0.1, vec![]), &mut build);
    }
    let row = node(&ui, Role::Toggle, "Animate");
    // inside the switch 10 points from the end (space(2) at 0.84), outside where a 12-point side put it
    let p = ((row.rect.x + row.rect.w - 11.0) as i64, (row.rect.y + row.rect.h / 2.0) as i64);
    for (i, e) in [vec![move_to(p)], vec![press(p)], vec![release(p)], vec![]].into_iter().enumerate() {
        ui.frame(&at(1.0 + i as f64 * 0.1, e), &mut build);
    }
    check(on.get(), "a click on the compact switch toggles it");
    ui.destroy();
}

/// At a compact density a text field's value control sits `space(2)` from its row's ends and its hit
/// shape follows it: a click at the drawn control's end focuses the field.
fn widgets_compact_field_hit() {
    let mut ui = new_ui(None);
    let mut theme = Theme::default();
    theme.tokens.density = 0.84;
    ui.set_theme(theme);
    let mut build = |ui: &mut Ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| {
        ui.text_field("Caption", "value");
    }); };
    for t in 0..2 {
        ui.frame(&at(t as f64 * 0.1, vec![]), &mut build);
    }
    let row_key = key_of(key_of(0x2c1b3c6d, "panel"), "Caption");
    let row = ui.rect(&ui.box_of_key(row_key).unwrap());
    let control = ui.rect(&ui.box_of_key(part_key(row_key, Part::EDITOR)).unwrap());
    let (cx, _, cw, _) = value_control_at(ints(row), 10);
    check(control.x == cx as f32 && control.w == cw as f32, &format!("control {control:?}, value_control_at x {cx} w {cw}"));
    // inside the control 10 points from the row's end, outside where a 12-point side put it
    let p = ((row.x + row.w - 11.0) as i64, (row.y + row.h / 2.0) as i64);
    for (i, e) in [vec![move_to(p)], vec![press(p)], vec![release(p)], vec![]].into_iter().enumerate() {
        ui.frame(&at(1.0 + i as f64 * 0.1, e), &mut build);
    }
    check(ui.text_input_focused(), "a click at the compact field's end focuses it");
    ui.destroy();
}

fn widgets_list() {
    let mut s = S::new();
    let mut ui = warm(&mut s);
    let rows = ui.output().a11y.nodes.iter().filter(|n| n.role == Role::ListItem).count();
    check(rows > 0 && rows < 30, &format!("100,000 rows built {rows}"));
    let third = *ui.output().a11y.nodes.iter().filter(|n| n.role == Role::ListItem).nth(2).unwrap();
    click(&mut ui, &mut s, 1.0, centre(&third));
    check(s.list[2] != 0 && s.list.iter().filter(|b| **b != 0).count() == 1, "a click selects row 2 alone");
    check(ui.output().a11y.nodes.iter().filter(|n| n.role == Role::ListItem && n.states & state::SELECTED != 0).count() == 1, "the tree shows it selected");
    // double click activates
    let p = centre(&third);
    for (t, e) in [(2.0, vec![press(p)]), (2.05, vec![release(p)]), (2.1, vec![press(p)]), (2.15, vec![release(p)])] {
        ui.frame(&at(t, e), &mut |ui| all(ui, &mut s));
    }
    check(s.activated == Some(2), "a double click activates row 2");
    ui.destroy();
}

fn widgets_list_keys_multi() {
    let mut s = S::new();
    s.mode = pxui_core::ui::SelectMode::Multi;
    let mut ui = warm(&mut s);
    let item = |ui: &Ui, i: usize| *ui.output().a11y.nodes.iter().filter(|n| n.role == Role::ListItem).nth(i).unwrap();
    { let p = centre(&item(&ui, 1)); click(&mut ui, &mut s, 1.0, p); }
    { let p = centre(&item(&ui, 3)); click_with(&mut ui, &mut s, 2.0, p, vec![Key::Meta]); }
    check(s.list[1] != 0 && s.list[3] != 0 && s.list[2] == 0, "Command-click adds row 3");
    { let p = centre(&item(&ui, 4)); click_with(&mut ui, &mut s, 3.0, p, vec![Key::Shift]); }
    check((3..=4).all(|i| s.list[i] != 0) && s.list[1] == 0, &format!("Shift-click selects the run 3..4: {:?}", &s.list[..8]));
    // Tab to the list (its frame holds the focus), then Down and Space
    for i in 0..40 {
        if s.list_frame.is_some_and(|b| ui.focused(&b)) {
            break;
        }
        ui.frame(&at(4.0 + i as f64 * 0.01, vec![Event::KeyPressed(Key::Tab)]), &mut |ui| all(ui, &mut s));
    }
    check(s.list_frame.is_some_and(|b| ui.focused(&b)), "Tab reaches the list");
    keys(&mut ui, &mut s, 5.0, &[Key::ArrowDown]);
    check(s.list[5] != 0 && s.list.iter().filter(|f| **f != 0).count() == 1, "Down selects row 5 alone");
    keys(&mut ui, &mut s, 6.0, &[Key::Space]);
    check(s.list[5] != 0, "on Apple Space is the app's: the keyboard's row stays selected");
    ui.destroy();
    // elsewhere Space toggles the keyboard's row
    let mut s = S::new();
    s.mode = pxui_core::ui::SelectMode::Multi;
    let mut ui = Ui::create(input::Platform::Other, None, golden_text());
    for t in 0..2 { ui.frame(&at(t as f64 * 0.1, vec![]), &mut |ui| all(ui, &mut s)); }
    for i in 0..40 {
        if s.list_frame.is_some_and(|b| ui.focused(&b)) { break; }
        ui.frame(&at(4.0 + i as f64 * 0.01, vec![Event::KeyPressed(Key::Tab)]), &mut |ui| all(ui, &mut s));
    }
    keys(&mut ui, &mut s, 5.0, &[Key::ArrowDown]);
    keys(&mut ui, &mut s, 6.0, &[Key::Space]);
    check(s.list.iter().all(|f| *f == 0), "Space toggles the keyboard's row off");
    keys(&mut ui, &mut s, 7.0, &[Key::Space]);
    check(s.list.iter().filter(|f| **f != 0).count() == 1, "and on again");
    ui.destroy();
}

fn widgets_tree() {
    let mut s = S::new();
    let mut ui = warm(&mut s);
    let items: Vec<A11yNode> = ui.output().a11y.nodes.iter().filter(|n| n.role == Role::TreeItem).copied().collect();
    check(!items.is_empty() && items.len() < 30, &format!("100,000 nodes built {} rows", items.len()));
    check(s.shown == BIG / 10, "collapsed: one row per top node");
    let first = items[0];
    check(first.states & state::EXPANDABLE != 0 && first.states & state::EXPANDED == 0, "a parent is expandable and closed");
    // the chevron sits at the row's start
    click(&mut ui, &mut s, 1.0, ((first.rect.x + 12.0 + 5.0) as i64, centre(&first).1));
    check(s.open[0] != 0 && s.shown == BIG / 10 + 9, "the chevron opens node 0");
    let first = *ui.output().a11y.nodes.iter().find(|n| n.role == Role::TreeItem).unwrap();
    check(first.states & state::EXPANDED != 0, "the tree shows it expanded");
    let child = *ui.output().a11y.nodes.iter().filter(|n| n.role == Role::TreeItem).nth(1).unwrap();
    check(child.rect.w > 0.0 && ui.output().a11y.str(child.name) == "beta", "its first child is beta, indented under it");
    click(&mut ui, &mut s, 2.0, centre(&child));
    check(s.tree_sel == Some(1), "a click selects node 1");
    ui.destroy();
}

/// What a tree shows: its rows, the expansions, the selection and its accessible rows (role, name, states, place).
fn tree_facts(ui: &Ui, s: &S) -> (Vec<u32>, Vec<u8>, Option<usize>, Vec<(Role, String, u32, [i32; 4])>) {
    let t = ui.output().a11y;
    let rows = t.nodes.iter().filter(|n| matches!(n.role, Role::Tree | Role::TreeItem))
        .map(|n| (n.role, t.str(n.name).to_owned(), n.states, [n.rect.x, n.rect.y, n.rect.w, n.rect.h].map(|v| v as i32))).collect();
    (s.visible[..s.shown].to_vec(), s.open.clone(), s.tree_sel, rows)
}

/// GAP U2b.4.17: a tree told a revision keeps its shown rows. A warm frame walks no node (the rows-free tree walks all 100,000 a
/// frame) and allocates nothing; clicks, keys, the tree's own expansions and the app's changes under a new revision leave it
/// showing, selecting and exposing exactly what the tree that re-derives its rows every build does.
fn widgets_tree_kept_rows() {
    let (mut kept, mut fresh) = (S::new(), S::new());
    kept.tree_revision = Some(1);
    let (mut a, mut b) = (warm(&mut kept), warm(&mut fresh));
    let same = |a: &Ui, kept: &S, b: &Ui, fresh: &S, what: &str| {
        check(kept.shown == fresh.shown && tree_facts(a, kept) == tree_facts(b, fresh), &format!("{what}: the kept rows match a rebuild"));
    };
    same(&a, &kept, &b, &fresh, "warm");
    let (wa, wb, ca) = (a.tree_nodes_walked(), b.tree_nodes_walked(), a.tree_rows_checked());
    mem_sys::local_reset();
    let before = mem_sys::local_alloc_count();
    for t in 0..10 {
        a.frame(&at(0.3 + t as f64 * 0.01, vec![]), &mut |ui| all(ui, &mut kept));
    }
    let allocs = mem_sys::local_alloc_count() - before;
    for t in 0..10 {
        b.frame(&at(0.3 + t as f64 * 0.01, vec![]), &mut |ui| all(ui, &mut fresh));
    }
    check(a.tree_nodes_walked() == wa, &format!("a warm frame of the kept tree walked {} nodes", a.tree_nodes_walked() - wa));
    // re-review R3: kept rows are bounds-checked where they are read (the keyboard's row and the rows in view), not all shown rows
    let checked = a.tree_rows_checked() - ca;
    check(checked > 0 && checked <= 10 * 64 && kept.shown >= 1000, &format!("10 warm frames checked {checked} kept rows of {} shown", kept.shown));
    check(b.tree_nodes_walked() - wb == 10 * BIG as u64, "the re-deriving tree walks every node every frame");
    check(allocs == 0, &format!("the kept tree: {allocs} allocations in 10 warm frames"));
    // the chevron of node 0, then a click on its child (selects and focuses), then the keys
    let first = *a.output().a11y.nodes.iter().find(|n| n.role == Role::TreeItem).unwrap();
    let chevron = ((first.rect.x + 12.0 + 5.0) as i64, centre(&first).1);
    click(&mut a, &mut kept, 1.0, chevron);
    click(&mut b, &mut fresh, 1.0, chevron);
    check(kept.open[0] != 0 && kept.shown == BIG / 10 + 9, "the chevron opens node 0");
    same(&a, &kept, &b, &fresh, "the chevron");
    let child = centre(a.output().a11y.nodes.iter().filter(|n| n.role == Role::TreeItem).nth(1).unwrap());
    click(&mut a, &mut kept, 2.0, child);
    click(&mut b, &mut fresh, 2.0, child);
    same(&a, &kept, &b, &fresh, "a click");
    for (i, k) in [Key::ArrowDown, Key::ArrowLeft, Key::ArrowLeft, Key::ArrowDown, Key::ArrowRight, Key::ArrowRight, Key::Space, Key::End, Key::ArrowUp, Key::Home, Key::Space].into_iter().enumerate() {
        keys(&mut a, &mut kept, 3.0 + i as f64, &[k]);
        keys(&mut b, &mut fresh, 3.0 + i as f64, &[k]);
        same(&a, &kept, &b, &fresh, &format!("{k:?}"));
    }
    // the app expands node 20 and makes node 30 a leaf: unseen while the revision holds (no walk), shown under a new one
    for s in [&mut kept, &mut fresh] {
        s.open[20] = 1;
        s.nodes[30].children = 0;
    }
    let shown = kept.shown;
    a.frame(&at(20.0, vec![]), &mut |ui| all(ui, &mut kept));
    check(kept.shown == shown, "the held revision keeps the rows");
    kept.tree_revision = Some(2);
    a.frame(&at(20.1, vec![]), &mut |ui| all(ui, &mut kept));
    b.frame(&at(20.1, vec![]), &mut |ui| all(ui, &mut fresh));
    check(kept.shown == shown + 18, &format!("a new revision shows node 20's and node 30's children: {} rows", kept.shown));
    same(&a, &kept, &b, &fresh, "the app's change");
    a.destroy();
    b.destroy();
}

fn widgets_table() {
    let mut s = S::new();
    let mut ui = warm(&mut s);
    let rows = ui.output().a11y.nodes.iter().filter(|n| n.role == Role::Row).count();
    check(rows > 0 && rows < 30, &format!("100,000 rows built {rows}"));
    let head = node(&ui, Role::ColumnHeader, "Sort by Next");
    click(&mut ui, &mut s, 1.0, centre(&head));
    check(s.sort == Some((1, true)), "a header click sorts by it, ascending");
    // drag the grip after the first column 30 points right
    let name = node(&ui, Role::ColumnHeader, "Sort by Name");
    let g = ((name.rect.x + name.rect.w) as i64, centre(&name).1);
    for (t, e) in [(2.0, vec![move_to(g)]), (2.1, vec![press(g)]), (2.2, vec![move_to((g.0 + 30, g.1))]), (2.3, vec![release((g.0 + 30, g.1))]), (2.4, vec![])] {
        ui.frame(&at(t, e), &mut |ui| all(ui, &mut s));
    }
    check((s.widths[0].w - 110.0).abs() < 0.5, &format!("the grip widens Name to 110: {:?}", s.widths));
    let row = *ui.output().a11y.nodes.iter().filter(|n| n.role == Role::Row).nth(1).unwrap();
    click(&mut ui, &mut s, 3.0, centre(&row));
    check(s.table_flags[1] != 0 && s.table_flags.iter().filter(|f| **f != 0).count() == 1, "a click selects row 1 alone");
    check(ui.output().a11y.nodes.iter().any(|n| n.role == Role::Cell), "cells are in the tree");
    ui.destroy();
}

const DIALOG_BUTTONS: [DialogButton; 2] = [DialogButton::new("Cancel").cancel(), DialogButton::new("Delete").primary().danger()];

fn widgets_dialog() {
    let mut ui = new_ui(None);
    ui.set_a11y(true);
    let mut out = Chosen::default();
    let mut run = |ui: &mut Ui, t: f64, events: Vec<Event>| {
        ui.frame(&at(t, events), &mut |ui| {
            out = ui.dialog("delete", "Delete file", &DIALOG_BUTTONS, &Dialog::DEFAULT, &mut |ui| ui.label("This cannot be undone", pxui_core::ui::Label::DEFAULT));
        });
        out
    };
    run(&mut ui, 0.0, vec![]);
    run(&mut ui, 0.1, vec![]);
    let tree = ui.output().a11y;
    check(find(tree, Role::Dialog, "Delete file").is_some_and(|n| n.states & state::MODAL != 0), "a modal dialog");
    check(find(tree, Role::Heading, "Delete file").is_some() && find(tree, Role::Button, "Delete").is_some(), "its title and buttons");
    let cancel = centre(&node(&ui, Role::Button, "Cancel"));
    run(&mut ui, 0.2, vec![move_to(cancel)]);
    run(&mut ui, 0.3, vec![press(cancel)]);
    check(run(&mut ui, 0.4, vec![release(cancel)]) == Chosen { chosen: Some(0), ..Chosen::default() }, "Cancel clicks");
    check(run(&mut ui, 0.5, vec![Event::KeyPressed(Key::Enter)]) == Chosen { chosen: Some(1), chosen_id: None, dismissed: false }, "Enter presses the default");
    check(run(&mut ui, 0.6, vec![Event::KeyPressed(Key::Escape)]) == Chosen { chosen: Some(0), chosen_id: None, dismissed: true }, "Escape chooses the cancel button");
    ui.destroy();
}

/// A button marked `danger` inks its label in the theme's invalid colour; a plain one does not.
fn widgets_dialog_danger() {
    let invalid = |danger: bool| {
        let mut ui = new_ui(None);
        let invalid = ui.theme().tokens.invalid;
        let buttons = [DialogButton::new("Delete").primary()];
        let buttons = if danger { [buttons[0].danger()] } else { buttons };
        for k in 0..3 {
            ui.frame(&at(f64::from(k) * 0.1, vec![]), &mut |ui| { ui.dialog("d", "Title", &buttons, &Dialog::DEFAULT, &mut |_| {}); });
        }
        let found = ui.output().draw.iter().flat_map(|d| d.instances.iter()).any(|i| i.color == [invalid.r, invalid.g, invalid.b, invalid.a]);
        ui.destroy();
        found
    };
    check(invalid(true) && !invalid(false), "the danger ink is the theme's invalid colour");
}

fn widgets_toast_and_search() {
    let mut s = S::new();
    s.toasts = 2;
    let mut ui = warm(&mut s);
    let saved = node(&ui, Role::StatusBar, "Saved");
    let exported = node(&ui, Role::StatusBar, "Exported");
    check(saved.rect.y < exported.rect.y && exported.rect.x + exported.rect.w <= W as f32 - 12.0 + 0.5, "stacked in the lower right, newest lowest");
    check(exported.rect.y + exported.rect.h <= H as f32 - 12.0 + 0.5, "12 points from the bottom");
    click(&mut ui, &mut s, 1.0, centre(&saved));
    check(s.gone == Some(0), "a click dismisses Saved");
    let field = node(&ui, Role::TextField, "Search");
    click(&mut ui, &mut s, 2.0, centre(&field));
    for (i, c) in "abc".chars().enumerate() {
        ui.frame(&at(3.0 + i as f64 * 0.1, vec![Event::TextInput(c.to_string().into())]), &mut |ui| all(ui, &mut s));
    }
    check(s.search == "abc", &format!("typing searches: {:?}", s.search));
    check(ui.output().a11y.value_text(&node(&ui, Role::TextField, "Search")) == "abc", "the query in the tree");
    { let p = centre(&node(&ui, Role::Button, "Clear")); click(&mut ui, &mut s, 4.0, p); }
    check(s.search.is_empty(), "Clear empties it");
    ui.destroy();
}

fn search_prompt_shows_on_focus_until_composition_starts() {
    let mut ui = new_ui(Some(11));
    let mut build = |ui: &mut Ui| {
        ui.search_field("Search", "", "", "Type here", pxui_types::TextTraits::SEARCH);
        ui.focus_box(&ui.input_box().unwrap());
    };
    ui.frame(&at(0.0, vec![]), &mut build);
    let glyphs = |ui: &Ui| ui.output().draw.iter().flat_map(|layer| layer.instances.iter())
        .filter(|instance| instance.kind == pxui_core::draw::kind::MASK).count();
    let prompt = glyphs(&ui);
    assert!(prompt > 1);
    ui.frame(&at(0.1, vec![]), &mut build);
    assert_eq!(glyphs(&ui), prompt, "focus preserves the empty search prompt");
    ui.frame(&at(0.2, vec![Event::TextEditing { text: "é".into(), start: 0, length: 1 }]), &mut build);
    assert_eq!(glyphs(&ui), 1, "marked input replaces the search prompt");
    ui.destroy();
}

/// A toast goes by itself: the UI asks for the frame at its expiry and reports it then.
fn widgets_toast_expires() {
    let mut s = S::new();
    s.toasts = 2;
    let mut ui = warm(&mut s); // frames at 0.0 and 0.1: both toasts showed at 0.0
    check(ui.repaint_at() == Some(TOAST_SECONDS), &format!("the expiry is the next frame: {:?}", ui.repaint_at()));
    check(!ui.wants_frame(&[], TOAST_SECONDS - 0.01) && s.gone.is_none(), "nothing before it");
    ui.frame(&at(TOAST_SECONDS, vec![]), &mut |ui| all(ui, &mut s));
    check(s.gone == Some(0), &format!("the first toast went at its time: {:?}", s.gone));
    // the app drops it; the other keeps its own time (keyed by text, not place)
    (s.toasts, s.gone) = (0, None);
    ui.frame(&at(TOAST_SECONDS + 0.1, vec![]), &mut |ui| all(ui, &mut s));
    check(ui.repaint_at().is_none(), &format!("no toast, no timer: {:?}", ui.repaint_at()));
    ui.destroy();
}

/// Keyboard focus asks for no frames, and a click focuses as on macOS: what edits or selects
/// (slider, list, search field) takes the focus, buttons and boxes do not.
fn widgets_focus_idle_and_click() {
    let mut s = S::new();
    let mut ui = warm(&mut s);
    let focused = |ui: &Ui, role: Role, name: &str| node(ui, role, name).states & state::FOCUSED != 0;
    tab_to(&mut ui, &mut s, 1.0, Role::CheckBox, "Check");
    ui.frame(&at(2.0, vec![]), &mut |ui| all(ui, &mut s));
    check(ui.repaint_at().is_none() && !ui.wants_frame(&[], 100.0), &format!("a focused checkbox asks for frames: {:?}", ui.repaint_at()));
    { let p = centre(&node(&ui, Role::TextField, "Search")); click(&mut ui, &mut s, 3.0, p); }
    check(focused(&ui, Role::TextField, "Search"), "a click focuses the search field");
    check(ui.repaint_at().is_none() && !ui.wants_frame(&[], 100.0), &format!("a focused text field asks for frames: {:?}", ui.repaint_at()));
    { let p = centre(&node(&ui, Role::CheckBox, "Check")); click(&mut ui, &mut s, 4.0, p); }
    check(!focused(&ui, Role::CheckBox, "Check") && !focused(&ui, Role::TextField, "Search"), "a click on a checkbox takes no focus and drops the field's");
    { let p = centre(&node(&ui, Role::Slider, "Level")); click(&mut ui, &mut s, 5.0, p); }
    check(focused(&ui, Role::Slider, "Level"), "a click focuses the slider");
    let row = *ui.output().a11y.nodes.iter().find(|n| n.role == Role::ListItem).expect("a list row");
    click(&mut ui, &mut s, 6.0, centre(&row));
    check(s.list_frame.is_some_and(|b| ui.focused(&b)), "a click on a row focuses its list");
    ui.destroy();
}

fn image_identity_change_damages_unchanged_geometry() {
    let mut ui = new_ui(None);
    let stable = Image { handle: Rc::new(()), width: 40, height: 20, alpha: 0 };
    let old = Image { handle: Rc::new(()), width: 40, height: 20, alpha: 0 };
    let new = Image { handle: Rc::new(()), width: 40, height: 20, alpha: 0 };
    let draw = |ui: &mut Ui, current: &Image| {
        let panel = ui.node_ref("panel", &Node::DEFAULT.w(Size::Px(160.0)).h(Size::Px(40.0)));
        let (current, stable) = (current.clone(), stable.clone());
        ui.canvas(&panel, move |paint, rect| {
            paint.image(rect.x, rect.y, 40.0, 20.0, &current);
            paint.image(rect.x + 100.0, rect.y, 40.0, 20.0, &stable);
        });
    };
    ui.frame(&at(0.0, vec![]), &mut |ui| draw(ui, &old));
    ui.frame(&at(0.1, vec![]), &mut |ui| draw(ui, &old));
    assert!(ui.output().damage.bounds().is_none());
    ui.frame(&at(0.2, vec![]), &mut |ui| draw(ui, &new));
    let damage = ui.output().damage.bounds().expect("a replaced texture must repaint");
    assert!(damage.w >= 40.0 && damage.w < 100.0, "{damage:?}");
    ui.frame(&at(0.3, vec![]), &mut |ui| draw(ui, &new));
    assert!(ui.output().damage.bounds().is_none());
    ui.destroy();
}

fn picture_one_short_covers_its_place() {
    use pxui_core::draw::{flags::image::{SHORT_H, SHORT_W}, kind};
    // 127x41 points at 150 % take 191x62 pixels, and programs round 190.5 and 61.5 down.
    let shown = |width: i64, height: i64, source: (f32, f32)| {
        let mut ui = new_ui(None);
        let image = Image { handle: Rc::new(()), width, height, alpha: 0 };
        ui.frame(&frame_at(vec![], 1.5, 0.0, vec![]), &mut |ui| {
            let panel = ui.node_ref("panel", &Node::DEFAULT.w(Size::Px(127.0)).h(Size::Px(41.0)));
            let image = image.clone();
            ui.canvas(&panel, move |paint, rect| paint.image_region(rect, &image, Rect::new(0.0, 0.0, source.0, source.1), [0.0; 4], Rgba::WHITE));
        });
        let picture = *ui.output().draw.iter().flat_map(|l| l.instances.iter()).find(|i| i.kind == kind::IMAGE).expect("the picture");
        let [x0, y0, x1, y1] = picture.rect;
        let pixels = (((x1 - x0) * 1.5).round() as i32, ((y1 - y0) * 1.5).round() as i32);
        ui.destroy();
        (pixels, picture.flags & (SHORT_W | SHORT_H))
    };
    for (found, expected) in [
        (shown(190, 61, (190.0, 61.0)), ((191, 62), SHORT_W | SHORT_H)),
        (shown(191, 62, (191.0, 62.0)), ((191, 62), 0)),
        // Short of its place too, but the image goes on below and beside: nothing there to draw again.
        (shown(200, 70, (190.0, 61.0)), ((190, 61), 0)),
    ] {
        check(found == expected, &format!("{found:?}, expected {expected:?}"));
    }
}

fn widgets_image() {
    let mut s = S::new();
    s.image = Some(Image { handle: Rc::new(()), width: 64, height: 32, alpha: 0 });
    let ui = warm(&mut s);
    let n = node(&ui, Role::Image, "Picture");
    check(n.rect.w == 48.0 && n.rect.h == 32.0, &format!("the image box: {:?}", n.rect));
    let images: usize = ui.output().draw.iter().map(|l| l.breaks.iter().filter(|b| b.image != pxui_core::draw::ATLAS).count()).sum();
    check(images == 1, &format!("one image break: {images}"));
    let picture = |ui: &Ui| *ui.output().draw.iter().flat_map(|l| l.instances.iter()).find(|i| i.kind == pxui_core::draw::kind::IMAGE).expect("the picture");
    check(picture(&ui).clip_radius == 0, "a square frame clips nothing");
    // a rounded frame rounds the picture: a clip of the radius inside the 1-point border
    let mut ui = ui;
    let mut theme = Theme::default();
    theme.image.idle.radius = [6.0; 4];
    ui.set_theme(theme);
    for t in 0..2 {
        ui.frame(&at(1.0 + t as f64 * 0.1, vec![]), &mut |ui| all(ui, &mut s));
    }
    let p = picture(&ui);
    check(p.clip_radius == pxui_core::draw::f16(5.0), &format!("the picture's clip radius: {}", p.clip_radius));
    ui.destroy();
}

/// Tab visits each widget's one stop in build order, and Shift-Tab goes back.
fn widgets_tab_order() {
    let mut s = S::new();
    let mut ui = warm(&mut s);
    let mut seen: Vec<(Role, String)> = Vec::new();
    for i in 0..18 {
        ui.frame(&at(1.0 + i as f64 * 0.01, vec![Event::KeyPressed(Key::Tab)]), &mut |ui| all(ui, &mut s));
        let t = ui.output().a11y;
        if let Some(n) = t.nodes.iter().find(|n| n.states & state::FOCUSED != 0) {
            seen.push((n.role, t.str(n.name).to_owned()));
        }
    }
    let order: Vec<&str> = seen.iter().map(|(_, n)| n.as_str()).collect();
    let want = ["menus", "Check", "Radio", "Level", "Tabs", "A", "Pick", "Add"]; // the segmented control's one Tab stop is its chosen option
    check(order.len() >= want.len() && order[..want.len()] == want, &format!("Tab order {order:?}"));
    let mut back = Vec::new();
    for i in 0..2 {
        let shift = Event::KeyPressed(Key::Tab);
        ui.frame(&at_keys(vec![Key::Shift], 2.0 + i as f64 * 0.01, vec![shift]), &mut |ui| all(ui, &mut s));
        let t = ui.output().a11y;
        if let Some(n) = t.nodes.iter().find(|n| n.states & state::FOCUSED != 0) {
            back.push(t.str(n.name).to_owned());
        }
    }
    check(back.len() == 2 && back[0] != back[1], &format!("Shift-Tab steps back: {back:?}"));
    ui.destroy();
}

/// A warm frame of every new widget allocates nothing, rebuilt every frame and kept in a view.
fn widgets_zero_alloc() {
    let mut s = S::new();
    s.toasts = 2;
    s.image = Some(Image { handle: Rc::new(()), width: 64, height: 32, alpha: 0 });
    let mut ui = new_ui(None);
    for (name, keep) in [("rebuilt", false), ("kept", true)] {
        let mut frame = 0u64;
        let mut run = |ui: &mut Ui, s: &mut S, t: f64| {
            frame += 1;
            let revision = if keep { 1 } else { frame };
            ui.frame(&at(t, vec![]), &mut |ui| {
                ui.view("all", revision, Size::Px(W as f32), Size::Px(H as f32), &mut |ui| body(ui, s));
                toasts(ui, s);
            });
        };
        for t in 0..10 {
            run(&mut ui, &mut s, t as f64 * 0.1);
        }
        mem_sys::local_reset();
        let before = mem_sys::local_alloc_count();
        for t in 10..40 {
            run(&mut ui, &mut s, t as f64 * 0.1);
        }
        let allocs = mem_sys::local_alloc_count() - before;
        println!("PXUI widgets {name}: {allocs} allocations in 30 warm frames, {} nodes built", ui.built_nodes());
        check(allocs == 0, &format!("{name}: {allocs} allocations in 30 warm frames"));
        check(!keep || ui.built_nodes() < 12, &format!("the kept view rebuilt: {} nodes", ui.built_nodes()));
    }
    ui.destroy();
    // the second frame of a fresh UI (a kept view, an image break) allocates nothing either: the
    // double-buffered lists (a view's nodes, the view table, the layer's breaks) got their room on
    // the first
    let mut ui = new_ui(None);
    for t in 0..2 {
        let frame = at(t as f64 * 0.1, vec![]);
        mem_sys::local_reset();
        ui.frame(&frame, &mut |ui| {
            ui.view("all", 1, Size::Px(W as f32), Size::Px(H as f32), &mut |ui| body(ui, &mut s));
            toasts(ui, &mut s);
        });
    }
    let allocs = mem_sys::local_alloc_count();
    check(allocs == 0, &format!("{allocs} allocations in a fresh UI's second frame"));
    ui.destroy();
}

pub const CASES: &[(&str, fn())] = &[
    ("widgets_checkbox", widgets_checkbox),
    ("widgets_radio", widgets_radio),
    ("widgets_slider", widgets_slider),
    ("widgets_busy_patches", widgets_busy_patches),
    ("widgets_tabs_segmented", widgets_tabs_segmented),
    ("widgets_dropdown", widgets_dropdown),
    ("widgets_menu_bar", widgets_menu_bar),
    ("widgets_tip_and_icon", widgets_tip_and_icon),
    ("widgets_scroll_view", widgets_scroll_view),
    ("widgets_scroll_view_rtl", widgets_scroll_view_rtl),
    ("widgets_compact_toggle_hit", widgets_compact_toggle_hit),
    ("widgets_compact_field_hit", widgets_compact_field_hit),
    ("widgets_list", widgets_list),
    ("widgets_list_keys_multi", widgets_list_keys_multi),
    ("widgets_tree", widgets_tree),
    ("widgets_tree_kept_rows", widgets_tree_kept_rows),
    ("widgets_table", widgets_table),
    ("widgets_dialog", widgets_dialog),
    ("widgets_dialog_danger", widgets_dialog_danger),
    ("widgets_toast_and_search", widgets_toast_and_search),
    ("search_prompt_shows_on_focus_until_composition_starts", search_prompt_shows_on_focus_until_composition_starts),
    ("widgets_toast_expires", widgets_toast_expires),
    ("widgets_focus_idle_and_click", widgets_focus_idle_and_click),
    ("widgets_image", widgets_image),
    ("picture_one_short_covers_its_place", picture_one_short_covers_its_place),
    ("image_identity_change_damages_unchanged_geometry", image_identity_change_damages_unchanged_geometry),
    ("widgets_tab_order", widgets_tab_order),
    ("widgets_zero_alloc", widgets_zero_alloc),
];
