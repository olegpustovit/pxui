//! Modals that arrive and leave (`ui_core/modal_motion.rs`).
use crate::support::{frame_at, move_to, new_ui, press, release};
use input::{Event, Key, Touch, TouchPhase};
use pxui_core::{geom::Rgba, theme::Theme, ui::*};
use pxui_types::{ffi::PxuiPopupPlate, ui::Presentation};

const RED: Rgba = Rgba::rgb(200, 0, 0);
const PAPER: Rgba = Rgba::rgb(25, 100, 170);

struct Page { ui: Ui, frame: input::frame::Frame, time: f64, open: bool, present: Presentation, plate: bool, field: bool, under: usize, value: String, builds: usize, sheet: Option<Handle> }

impl Page {
    fn new(present: Presentation, moves: bool) -> Self {
        let mut ui = new_ui(None);
        let mut theme = Theme::default();
        (theme.tokens.motion.normal, theme.tokens.motion.slow, theme.tokens.reduced_motion) = (0.2, 0.4, !moves);
        theme.modal.idle.fill = PAPER;
        ui.set_theme(theme);
        ui.set_a11y(true);
        ui.modal_motion = Some(Rgba::rgba(0, 0, 0, 100));
        let mut page = Self { ui, frame: frame_at(vec![], 2.0, 0.0, Vec::with_capacity(8)), time: 0.0, open: false, present, plate: false, field: false, under: 0, value: "text".into(), builds: 0, sheet: None };
        page.step(0.0, &[]);
        page
    }
    fn step(&mut self, after: f64, events: &[Event]) {
        self.time += after;
        self.frame.input.t = self.time;
        self.frame.input.events.clear();
        self.frame.input.events.extend_from_slice(events);
        let Self { ui, open, present, plate, field, under, value, builds, sheet, .. } = self;
        ui.frame(&self.frame, &mut |ui| {
            if *open {
                if *plate { ui.popup_plate(PxuiPopupPlate::bottom_sheet()); }
                let overlay = Overlay::DEFAULT.present(*present).w_px(200.0).name("sheet");
                let root = ui.modal_root("sheet", &overlay, &mut |ui| {
                    *builds += 1;
                    let ink = ui.node_ref("ink", &Node::DEFAULT.w(Size::Px(100.0)).h(Size::Px(60.0)).flags(Flags::CLICKABLE).look(Look::NONE.fill(RED)));
                    if ui.signal(&ink).clicked { *open = false; }
                    if *field { let _ = ui.text_field_keyed("name", "Name", value, pxui_types::TextTraits::default(), 0, false); }
                });
                *open &= root.is_some();
                if let Some(root) = root { *sheet = Some(root); }
            }
            let page = ui.node_ref("page", &Node::DEFAULT.w(Size::Px(320.0)).h(Size::Px(240.0)).at(0.0, 0.0).flags(Flags::CLICKABLE));
            *under += usize::from(ui.signal(&page).clicked);
        });
    }
    fn shown(&self) -> bool { self.ui.output().draw.iter().any(|l| l.instances.iter().any(|i| i.color[..3] == [200, 0, 0])) }
    fn y(&self) -> f32 { self.ui.rect(&self.sheet.expect("built")).y }
    fn read(&self) -> bool { self.ui.output().a11y.nodes.iter().any(|n| n.role == Role::Dialog) }
    fn settle(&mut self) { for _ in 0..10 { self.step(0.1, &[]); } }
}

fn modal_motion_arrives_and_leaves_by_itself() {
    for (present, side) in [(Presentation::Centered, 1.0), (Presentation::Bottom, 1.0), (Presentation::Full, 1.0), (Presentation::Top, -1.0)] {
        let mut p = Page::new(present, true);
        p.open = true;
        p.step(0.1, &[]);
        p.step(0.05, &[]);
        let early = p.y();
        assert!(p.ui.wants_frame(&[], p.time + 0.01), "{present:?}: it moves");
        p.settle();
        let rest = p.y();
        assert!((early - rest) * side > 0.0, "{present:?}: from {early} to {rest}");
        assert!(p.shown() && p.read() && p.ui.transitions() == 0 && !p.ui.wants_frame(&[], p.time + 0.01));
        // the application stops declaring it, and that is all
        (p.open, p.builds) = (false, 0);
        p.step(0.1, &[]);
        p.step(0.1, &[]);
        assert!(p.shown() && p.builds == 0, "{present:?}: it is still there, unbuilt");
        assert!((p.y() - rest) * side > 0.0, "{present:?}: on its way out, at {}", p.y());
        assert!(!p.read(), "{present:?}: it is no longer read out");
        p.settle();
        assert!(!p.shown() && p.ui.transitions() == 0 && !p.ui.wants_frame(&[], p.time + 0.01), "{present:?}: gone");
    }
}

fn modal_motion_gives_input_to_the_page_at_once() {
    let mut p = Page::new(Presentation::Centered, true);
    (p.open, p.field) = (true, true);
    p.settle();
    let sheet = p.ui.rect(&p.sheet.unwrap());
    let field = ((sheet.x + 160.0) as i64, (sheet.y + 72.0) as i64);
    p.step(0.1, &[move_to(field), press(field), release(field)]);
    p.step(0.01, &[]);
    assert!(p.ui.text_input_focused());
    // a click on the sheet closes it: the press on its own node does not cut its way out short
    let ink = ((sheet.x + 20.0) as i64, (sheet.y + 20.0) as i64);
    p.step(0.1, &[move_to(ink), press(ink)]);
    p.step(0.1, &[release(ink)]);
    p.step(0.01, &[]);
    assert!(!p.open && p.shown(), "the click closed it and it leaves");
    assert!(!p.ui.text_input_focused(), "its field has let go of the keyboard");
    p.step(0.01, &[press(ink)]);
    p.step(0.01, &[release(ink)]);
    assert!(p.shown() && p.under == 1, "a click where it still shows reaches the page");
    p.settle();
    // Escape too
    p.open = true;
    p.settle();
    p.step(0.1, &[Event::KeyPressed(Key::Escape)]);
    assert!(!p.open && p.shown());
}

fn modal_motion_turns_back_when_it_opens_again() {
    let mut p = Page::new(Presentation::Bottom, true);
    p.open = true;
    p.settle();
    let rest = p.y();
    p.open = false;
    p.step(0.1, &[]);
    p.step(0.15, &[]);
    let gone = p.y() - rest;
    p.open = true;
    p.step(0.01, &[]);
    let turned = p.y() - rest;
    assert!(gone > 0.0 && turned < 200.0 && p.read(), "from where it was, not from the start: {gone}, {turned}");
    p.step(0.05, &[]);
    assert!(p.y() - rest < turned);
    p.settle();
    assert_eq!(p.y(), rest);
    assert!(p.shown());
}

fn modal_motion_is_still_when_reduced_and_absent_by_default() {
    let mut p = Page::new(Presentation::Bottom, false);
    p.open = true;
    p.step(0.1, &[]);
    p.step(0.1, &[]);
    assert!(p.shown() && p.ui.transitions() == 0);
    p.open = false;
    p.step(0.1, &[]);
    assert!(!p.shown(), "reduced motion: gone at once");
    p.ui.modal_motion = None;
    p.open = true;
    p.step(0.1, &[]);
    p.step(0.1, &[]);
    assert!(p.shown() && p.ui.transitions() == 0);
    assert_eq!(p.ui.output().draw.len(), 2, "no backdrop: the page and the sheet");
}

fn modal_motion_allocates_nothing_warm() {
    let mut p = Page::new(Presentation::Bottom, true);
    for round in 0..4 {
        mem_sys::local_reset();
        for step in 0..40 {
            p.open = step < 20;
            p.step(0.03, &[]);
        }
        assert!(round < 2 || mem_sys::local_alloc_count() == 0, "round {round}: {} allocations", mem_sys::local_alloc_count());
    }
}

fn modal_motion_slides_a_centred_sheet_that_the_keyboard_pushes() {
    let mut p = Page::new(Presentation::Centered, true);
    p.open = true;
    p.settle();
    let rest = p.y();
    p.ui.set_environment(pxui_types::Environment { safe_area: [0.0, 0.0, 100.0, 0.0], ..p.ui.environment() });
    p.step(0.1, &[]);
    p.step(0.05, &[]);
    let between = p.y();
    p.settle();
    assert!(p.y() < between && between < rest, "from {rest} through {between} to {}", p.y());
    // pushed while it still arrives, it arrives whole
    let mut q = Page::new(Presentation::Centered, true);
    q.open = true;
    q.step(0.1, &[]);
    q.step(0.05, &[]);
    q.ui.set_environment(p.ui.environment());
    q.settle();
    let faded = |p: &Page| p.ui.output().views.iter().any(|(_, v)| v.opacity < 1.0);
    assert!(!faded(&p) && !faded(&q) && q.shown());
}

fn modal_motion_moves_a_menu_without_a_backdrop() {
    let mut ui = new_ui(None);
    let mut theme = Theme::default();
    (theme.tokens.motion.normal, theme.popup.idle.fill) = (0.2, RED);
    ui.set_theme(theme);
    ui.set_a11y(true);
    ui.modal_motion = Some(Rgba::rgba(0, 0, 0, 100));
    let items = [MenuItem::new("One"), MenuItem::new("Two")];
    let mut step = |time: f64, open: bool, events: &[Event]| {
        let mut chosen = Chosen::default();
        ui.frame(&frame_at(vec![], 2.0, time, events.to_vec()), &mut |ui| {
            if open { chosen = ui.menu("menu".into(), pxui_types::geom::Point::new(20.0, 40.0), &items, &Menu::DEFAULT); }
        });
        let out = ui.output();
        let sheet = out.draw.iter().flat_map(|l| l.instances.iter()).find(|i| i.color[..3] == [200, 0, 0]).map(|i| i.rect);
        (sheet, out.a11y.nodes.iter().find(|n| n.role == Role::MenuItem).map(|n| n.rect), out.draw.iter().flat_map(|l| l.instances.iter()).any(|i| i.color == [0, 0, 0, 100]), chosen)
    };
    step(0.0, true, &[]);
    let early = step(0.05, true, &[]).1.expect("on its way in");
    for i in 1..6 { step(0.05 + 0.1 * i as f64, true, &[]); }
    let (rest, read, backdrop, _) = step(0.7, true, &[]);
    let row = read.expect("read out");
    assert!(early.y < row.y && rest.is_some() && !backdrop, "it drops from {early:?} to {row:?}");
    let first = ((row.x + 30.0) as i64, (row.y + 10.0) as i64);
    step(0.8, true, &[move_to(first), press(first)]);
    assert_eq!(step(0.9, true, &[release(first)]).3.chosen, Some(0));
    step(0.95, false, &[]);
    let (leaving, read, ..) = step(1.0, false, &[]);
    assert!(leaving.is_some() && read.is_none(), "it fades out by itself, no longer read");
    step(2.0, false, &[]);
    assert!(step(2.1, false, &[]).0.is_none(), "gone");
}

fn plate_sample(p: &Page, rest: f32, distance: f32) {
    let out = p.ui.output();
    let mut shapes = out.draw.iter().flat_map(|l| l.instances.iter());
    let paper = shapes.clone().find(|i| i.color[..3] == [25, 100, 170]).expect("sheet paper");
    let ink = shapes.clone().find(|i| i.color[..3] == [200, 0, 0]).expect("sheet ink");
    let stage = out.views.iter().find(|(i, _)| *i == ink.view).unwrap().1;
    assert_eq!(paper.view, ink.view);
    assert_eq!((paper.color[3], ink.color[3], stage.opacity), (255, 255, 1.0));
    let scrim = shapes.find(|i| i.color[..3] == [0, 0, 0] && i.view == 0).expect("scrim");
    let progress = (1.0 - (p.y() - rest) / distance).clamp(0.0, 1.0);
    assert!((f32::from(scrim.color[3]) - progress * 100.0).abs() <= 1.0, "scrim {scrim:?}, p={progress}");
}

fn bottom_plate_moves_full_ink_and_scrim_together() {
    let mut p = Page::new(Presentation::Bottom, true);
    p.plate = true;
    p.open = true;
    p.settle();
    let rest = p.y();
    let distance = 240.0 - rest + 8.0;
    p.open = false;
    p.step(0.01, &[]);
    p.step(0.10, &[]);
    plate_sample(&p, rest, distance);
    let s = 0.10_f32 / (0.56 * 0.8);
    let remaining = (1.0 - s).powi(3) * (1.0 + 15.0 * s) / (1.0 + 6.0 * s).powi(2);
    assert!((p.y() - (rest + distance * (1.0 - remaining))).abs() < 0.1);
    assert!(!p.read());
    p.step(0.35, &[]);
    assert!(!p.shown() && !p.ui.wants_frame(&[], p.time + 0.01));

    p.open = true;
    p.step(0.05, &[]);
    p.step(0.05, &[]);
    p.step(0.1, &[]);
    assert!(p.y() > rest && p.y() < 240.0, "sheet at {}", p.y());
    plate_sample(&p, rest, distance);
    p.settle();
    assert_eq!(p.y(), rest);
    p.ui.destroy();
}

fn touch_plate_to_dismiss(p: &mut Page) {
    let sheet = p.ui.rect(&p.sheet.unwrap());
    let point = (f64::from(sheet.x + 45.0), f64::from(sheet.y + 10.0));
    for (phase, offset) in [(TouchPhase::Began, 0.0), (TouchPhase::Moved, 13.0), (TouchPhase::Moved, 47.0), (TouchPhase::Ended, 47.0)] {
        let event = Event::Touch(Touch { device: 9, finger: 1, point: (point.0, point.1 + offset), time: p.time + 0.02, pressure: 1.0, phase });
        let previous = p.y();
        p.step(0.02, &[event]);
        if phase == TouchPhase::Ended {
            assert!(!p.open && !p.read());
            // No jump back to rest or to the start of the exit curve when the contact lifts.
            assert!((p.y() - previous).abs() < 0.1, "from {previous} to {}", p.y());
            plate_sample(p, sheet.y, 240.0 - sheet.y + 8.0);
        }
    }
}

fn bottom_plate_touch_dismiss_stays_warm() {
    let mut p = Page::new(Presentation::Bottom, true);
    p.plate = true;
    let cycle = |p: &mut Page| {
        p.open = true;
        p.settle();
        touch_plate_to_dismiss(p);
        p.settle();
        assert!(!p.shown());
    };
    cycle(&mut p);
    cycle(&mut p);
    mem_sys::local_reset();
    cycle(&mut p);
    assert_eq!(mem_sys::local_alloc_count(), 0);
    p.ui.destroy();
}

pub const CASES: &[(&str, fn())] = &[
    ("bottom_plate_moves_full_ink_and_scrim_together", bottom_plate_moves_full_ink_and_scrim_together),
    ("bottom_plate_touch_dismiss_stays_warm", bottom_plate_touch_dismiss_stays_warm),
    ("modal_motion_slides_a_centred_sheet_that_the_keyboard_pushes", modal_motion_slides_a_centred_sheet_that_the_keyboard_pushes),
    ("modal_motion_moves_a_menu_without_a_backdrop", modal_motion_moves_a_menu_without_a_backdrop),
    ("modal_motion_arrives_and_leaves_by_itself", modal_motion_arrives_and_leaves_by_itself),
    ("modal_motion_gives_input_to_the_page_at_once", modal_motion_gives_input_to_the_page_at_once),
    ("modal_motion_turns_back_when_it_opens_again", modal_motion_turns_back_when_it_opens_again),
    ("modal_motion_is_still_when_reduced_and_absent_by_default", modal_motion_is_still_when_reduced_and_absent_by_default),
    ("modal_motion_allocates_nothing_warm", modal_motion_allocates_nothing_warm),
];
