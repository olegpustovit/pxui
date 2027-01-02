//! Layout (P5): weights, min and max, aspect, gaps, edges, alignment, baselines, wrap, grid, stack,
//! anchored popups, both-axis scroll with sticky headers, right-to-left and the splitter.
use crate::support::*;
use input::Event;
use pxui_core::geom::Rgba;
use pxui_core::ui::*;
use std::cell::RefCell;

fn at(t: f64, events: Vec<Event>) -> input::frame::Frame {
    frame_at(vec![], 1.0, t, events)
}

fn px(w: f32, h: f32) -> Node {
    Node::DEFAULT.w(Size::Px(w)).h(Size::Px(h))
}

/// One frame of `build` in a 320 x 240 window: the rectangles of the handles it returns.
fn lay(ui: &mut Ui, t: f64, events: Vec<Event>, build: &mut dyn FnMut(&mut Ui) -> Vec<Handle>) -> Vec<Rect> {
    let handles = RefCell::new(Vec::new());
    ui.frame(&at(t, events), &mut |ui| *handles.borrow_mut() = build(ui));
    handles.borrow().iter().map(|h| ui.rect(h)).collect()
}

/// `parent` holding `kids` (built in order).
fn holder(ui: &mut Ui, parent: Node, kids: &[Node]) -> Vec<Handle> {
    let p = ui.node("p".into(), parent);
    let saved = ui.enter(&p);
    let mut out = vec![p];
    for (i, k) in kids.iter().enumerate() {
        out.push(ui.node_ref(&format!("k{i}"), &*k));
    }
    ui.leave(saved);
    out
}

fn once(parent: Node, kids: &[Node]) -> Vec<Rect> {
    let mut ui = new_ui(None);
    let r = lay(&mut ui, 0.0, vec![], &mut |ui| holder(ui, parent, kids));
    ui.destroy();
    r
}

fn eq(r: Rect, x: f32, y: f32, w: f32, h: f32, what: &str) {
    let close = |a: f32, b: f32| (a - b).abs() < 0.01;
    check(close(r.x, x) && close(r.y, y) && close(r.w, w) && close(r.h, h), &format!("{what}: {r:?}, expected ({x}, {y}, {w}, {h})"));
}

const ROW: Node = Node::DEFAULT.w(Size::Px(300.0)).h(Size::Px(40.0)).axis(Axis::Row);

pub fn layout_grow_shrink() {
    let grow = |g: f32| Node::DEFAULT.w(Size::Grow).h(Size::Px(10.0)).grow(g);
    let r = once(ROW, &[grow(1.0), grow(2.0), px(60.0, 10.0)]);
    eq(r[1], 0.0, 0.0, 80.0, 10.0, "grow 1");
    eq(r[2], 80.0, 0.0, 160.0, 10.0, "grow 2");
    eq(r[3], 240.0, 0.0, 60.0, 10.0, "fixed after the growers");
    let shrink = |w: f32, s: f32| px(w, 10.0).shrink(s);
    let r = once(ROW.w(Size::Px(100.0)), &[shrink(80.0, 1.0), shrink(40.0, 3.0)]);
    eq(r[1], 0.0, 0.0, 72.0, 10.0, "shrink 1 of 80");
    eq(r[2], 72.0, 0.0, 28.0, 10.0, "shrink 3 of 40");
}

fn layout_one_flow_child_matches_the_general_path() {
    let margin = Edges::new(3.0, 5.0, 7.0, 11.0);
    let overlay = px(15.0, 25.0).at(12.0, 19.0);
    for axis in [Axis::Row, Axis::Column] {
        let parent = ROW.axis(axis).pad(2.0).align(Align::Stretch);
        let child = Node::DEFAULT.w(Size::Grow).h(Size::Fit).max_w(40.0).margin(margin);
        let ordinary = once(parent, &[overlay, child]);
        assert_eq!(ordinary, once(parent, &[overlay, child.shrink(1.0)]));
        eq(ordinary[1], 12.0, 19.0, 15.0, 25.0, "positioned sibling");
        eq(ordinary[2], 5.0, 7.0, 40.0, if axis == Axis::Row { 20.0 } else { 0.0 }, "one flow child");
    }
}

pub fn layout_min_max_aspect() {
    let grow = Node::DEFAULT.w(Size::Grow).h(Size::Px(10.0));
    let r = once(ROW, &[grow.max_w(50.0), grow, px(10.0, 10.0).min_w(30.0)]);
    eq(r[1], 0.0, 0.0, 50.0, 10.0, "max_w holds a grower");
    eq(r[2], 50.0, 0.0, 220.0, 10.0, "the other grower takes the rest");
    eq(r[3], 270.0, 0.0, 30.0, 10.0, "min_w beats w");
    let r = once(Node::DEFAULT.w(Size::Px(300.0)).h(Size::Fit), &[Node::DEFAULT.w(Size::Px(160.0)).h(Size::Fit).aspect(2.0), Node::DEFAULT.w(Size::Grow).h(Size::Fit).aspect(3.0).max_h(50.0)]);
    eq(r[1], 0.0, 0.0, 160.0, 80.0, "aspect from a fixed width");
    eq(r[2], 0.0, 80.0, 300.0, 50.0, "aspect from the stretched width, held by max_h");
}

/// A line of 100 growers, one past the 64th held by its max: every other one still grows.
pub fn layout_grow_many_frozen() {
    let grow = Node::DEFAULT.w(Size::Grow).h(Size::Px(10.0));
    let mut kids = vec![grow; 100];
    kids[70].max_w = 1.0;
    let r = once(ROW.w(Size::Px(991.0)), &kids);
    eq(r[71], r[70].x + r[70].w, 0.0, 1.0, 10.0, "the 71st child is held by its max");
    for k in [1, 64, 65, 72, 100] {
        check((r[k].w - 10.0).abs() < 0.01, &format!("child {k} grew to {}, not 10", r[k].w));
    }
}

pub fn layout_gap_padding_margin() {
    let column = Node::DEFAULT.w(Size::Px(200.0)).h(Size::Fit).padding(Edges::new(5.0, 7.0, 9.0, 11.0)).gap(4.0);
    let r = once(column, &[px(20.0, 10.0), px(20.0, 10.0).margin(Edges::new(3.0, 2.0, 0.0, 6.0)), Node::DEFAULT.w(Size::Grow).h(Size::Px(10.0)).margin(Edges::ZERO.l(1.0).r(2.0))]);
    eq(r[1], 5.0, 7.0, 20.0, 10.0, "padding start");
    eq(r[2], 8.0, 23.0, 20.0, 10.0, "gap and margin");
    eq(r[3], 6.0, 43.0, 183.0, 10.0, "stretched inside padding and margins");
    eq(r[0], 0.0, 0.0, 200.0, 7.0 + 10.0 + 4.0 + 18.0 + 4.0 + 10.0 + 11.0, "fit height counts gaps, margins and padding");
}

pub fn layout_justify_align() {
    let kids = [px(20.0, 10.0), px(40.0, 20.0)];
    let x = |j: Justify| {
        let r = once(ROW.justify(j), &kids);
        (r[1].x, r[2].x)
    };
    check(x(Justify::Start) == (0.0, 20.0), "start");
    check(x(Justify::Center) == (120.0, 140.0), "center");
    check(x(Justify::End) == (240.0, 260.0), "end");
    check(x(Justify::SpaceBetween) == (0.0, 260.0), "space-between");
    check(x(Justify::SpaceAround) == (60.0, 200.0), "space-around");
    check(x(Justify::SpaceEvenly) == (80.0, 180.0), "space-evenly");
    let y = |a: Align, own: Option<Align>| {
        let r = once(ROW.align(a), &[{ let mut record = px(20.0, 0.0).h(Size::Fit); record.align_self = own.into(); record }, px(40.0, 20.0)]);
        (r[1].y, r[1].h, r[2].y)
    };
    check(y(Align::Start, None) == (0.0, 0.0, 0.0), "align start");
    check(y(Align::Center, None) == (20.0, 0.0, 10.0), "align center");
    check(y(Align::End, None) == (40.0, 0.0, 20.0), "align end");
    check(y(Align::Stretch, None) == (0.0, 40.0, 0.0), "align stretch fills a Fit height");
    check(y(Align::Start, Some(Align::End)) == (40.0, 0.0, 0.0), "align-self overrides");
}

/// Mixed font sizes in a row aligned on their baselines: one baseline.
pub fn layout_baseline() {
    let mut ui = new_ui(Some(13));
    let text = |size: i64| Node::DEFAULT.w(Size::Px(60.0)).h(Size::Px(size as f32 + 4.0)).look(Look::NONE.font({ let mut record = Font::BODY; record.size = size; record }).text(Rgba::BLACK));
    let r = lay(&mut ui, 0.0, vec![], &mut |ui| {
        let p = ui.node("p".into(), ROW.align(Align::Baseline));
        let saved = ui.enter(&p);
        let small = ui.node("s".into(), text(10));
        ui.text(&small, "small");
        let big = ui.node("b".into(), text(30));
        ui.text(&big, "Big");
        ui.leave(saved);
        vec![small, big]
    });
    let base = |ui: &mut Ui, size: i64, h: f32, t: &str| {
        let m = ui.text_metrics(&kit_style(size, 0.0), 0.0, t);
        text_top_for(13, Some(size), 0.0, h) + m.baseline
    };
    let (bs, bb) = (base(&mut ui, 10, 14.0, "small"), base(&mut ui, 30, 34.0, "Big"));
    check(r[1].y == 0.0 && r[0].y > 0.0, "the deeper baseline sets the line");
    check((r[0].y + bs - (r[1].y + bb)).abs() < 0.01, &format!("baselines differ: {} vs {}", r[0].y + bs, r[1].y + bb));
    // a padded box without text of its own takes its first child's baseline
    let r = lay(&mut ui, 0.1, vec![], &mut |ui| {
        let p = ui.node("p".into(), ROW.align(Align::Baseline));
        let saved = ui.enter(&p);
        let small = ui.node("s".into(), text(10));
        ui.text(&small, "small");
        let boxed = ui.node("box".into(), Node::DEFAULT.w(Size::Fit).h(Size::Fit).axis(Axis::Column).padding(Edges::all(6.0)));
        let inner = ui.enter(&boxed);
        let big = ui.node("b".into(), text(30));
        ui.text(&big, "Big");
        ui.leave(inner);
        ui.leave(saved);
        vec![small, big]
    });
    check((r[0].y + bs - (r[1].y + bb)).abs() < 0.01, &format!("a boxed child's baseline: {} vs {}", r[0].y + bs, r[1].y + bb));
    ui.destroy();
}

/// A Fit box around a Fit text child is as wide as the text plus its padding, in a plain and a wrapping row.
pub fn layout_fit_text_child() {
    let mut ui = new_ui(Some(13));
    let want = ui.text_width(Some(13), "Artist") ;
    let look = Look::NONE.font({ let mut record = Font::BODY; record.size = 13; record }).text(Rgba::BLACK);
    for (wrap, flags) in [(false, Flags::NONE), (true, Flags::NONE), (false, Flags::FIT_TEXT), (true, Flags::FIT_TEXT), (false, Flags::FIT_TEXT_PIXEL)] {
        let r = lay(&mut ui, 0.0, vec![], &mut |ui| {
            let row = ui.node("row".into(), { let mut record = Node::DEFAULT.axis(Axis::Row).w(Size::Px(300.0)).h(Size::Fit); record.wrap = wrap; record });
            let saved = ui.enter(&row);
            let chip = ui.node("chip".into(), Node::DEFAULT.axis(Axis::Row).w(Size::Fit).h(Size::Px(32.0)).padding(Edges::ZERO.l(12.0).r(12.0)));
            let inner = ui.enter(&chip);
            let label = ui.node("label".into(), Node::DEFAULT.flags(flags).w(Size::Fit).h(Size::Grow).look(look));
            ui.text(&label, "Artist");
            ui.leave(inner);
            ui.leave(saved);
            vec![chip, label]
        });
        check((r[1].w - want).abs() < 1.0 && (r[0].w - want - 24.0).abs() < 1.0, &format!("wrap {wrap} flags {flags:?}: label {} chip {} want {want}", r[1].w, r[0].w));
    }
    ui.destroy();
}

/// Baselines align per wrapped line: each line's deepest baseline sets that line, mixed sizes share it.
pub fn layout_baseline_wrapped() {
    let mut ui = new_ui(Some(13));
    let sizes = [10, 30, 20, 10];
    let r = lay(&mut ui, 0.0, vec![], &mut |ui| {
        let p = ui.node("p".into(), Node::DEFAULT.axis(Axis::Row).wrap().align(Align::Baseline).w(Size::Px(100.0)).h(Size::Fit).row_gap(3.0));
        let saved = ui.enter(&p);
        let mut out = vec![];
        for (i, size) in sizes.into_iter().enumerate() {
            let n = ui.node_ref(&format!("t{i}"), &Node::DEFAULT.w(Size::Px(45.0)).h(Size::Px(size as f32 + 4.0)).look(Look::NONE.font({ let mut record = Font::BODY; record.size = size; record }).text(Rgba::BLACK)));
            ui.text(&n, "Ag");
            out.push(n);
        }
        ui.leave(saved);
        out
    });
    let base = |ui: &mut Ui, i: usize| {
        let size = sizes[i];
        r[i].y + text_top_for(13, Some(size), 0.0, size as f32 + 4.0) + ui.text_metrics(&kit_style(size, 0.0), 0.0, "Ag").baseline
    };
    let b: Vec<f32> = (0..4).map(|i| base(&mut ui, i)).collect();
    check((b[0] - b[1]).abs() < 0.01, &format!("line 1 shares a baseline: {} vs {}", b[0], b[1]));
    check((b[2] - b[3]).abs() < 0.01, &format!("line 2 shares a baseline: {} vs {}", b[2], b[3]));
    check(r[2].y > r[1].y + r[1].h - 0.01 || r[3].y > r[1].y + r[1].h - 0.01, "line 2 starts below line 1");
    ui.destroy();
}

pub fn layout_wrap() {
    let kid = px(40.0, 10.0);
    let r = once(Node::DEFAULT.w(Size::Px(100.0)).h(Size::Fit).axis(Axis::Row).wrap().gap(10.0).row_gap(5.0), &[kid, kid, kid.h(Size::Px(12.0)), kid]);
    eq(r[1], 0.0, 0.0, 40.0, 10.0, "first");
    eq(r[2], 50.0, 0.0, 40.0, 10.0, "second on the first line");
    eq(r[3], 0.0, 15.0, 40.0, 12.0, "third wraps below the row gap");
    eq(r[4], 50.0, 15.0, 40.0, 10.0, "fourth beside it");
    eq(r[0], 0.0, 0.0, 100.0, 27.0, "fit height of two lines");
}

/// A wrapping Fit row whose width its parent gives (Grow, Pct) breaks its lines at that width.
pub fn layout_wrap_resolved() {
    let kid = px(40.0, 10.0);
    let column = Node::DEFAULT.w(Size::Px(100.0)).h(Size::Px(200.0));
    let wrapping = |w: Size| Node::DEFAULT.w(w).h(Size::Fit).axis(Axis::Row).wrap().padding(Edges::ZERO.t(1.0).b(2.0));
    let mut ui = new_ui(None);
    let r = lay(&mut ui, 0.0, vec![], &mut |ui| {
        let p = ui.node("p".into(), column);
        let saved = ui.enter(&p);
        let mut out = vec![];
        for (k, w) in [Size::Grow, Size::Pct(0.5)].into_iter().enumerate() {
            let row = ui.node_ref(&format!("row{k}"), &wrapping(w));
            let inner = ui.enter(&row);
            for i in 0..4 {
                ui.node_ref(&format!("k{i}"), &kid);
            }
            ui.leave(inner);
            out.push(row);
        }
        out.push(ui.node("after".into(), kid));
        ui.leave(saved);
        out
    });
    eq(r[0], 0.0, 0.0, 100.0, 23.0, "two lines at the stretched width");
    eq(r[1], 0.0, 23.0, 50.0, 43.0, "four lines at half the width");
    eq(r[2], 0.0, 66.0, 40.0, 10.0, "the next sibling below them");
    ui.destroy();
}

pub fn layout_grid() {
    const COLS: &[Track] = &[Track::Px(50.0), Track::Fr(1.0), Track::Fit];
    let grid = Node::DEFAULT.w(Size::Px(300.0)).h(Size::Fit).grid(Grid::new(COLS, &[])).gap(10.0).row_gap(4.0);
    let cell = Node::DEFAULT.w(Size::Grow).h(Size::Px(20.0));
    let r = once(grid, &[cell, cell, cell.w(Size::Px(70.0)), cell.cell(Cell::DEFAULT.span(2, 1)).h(Size::Px(30.0)), cell.cell(Cell::at(2, 2))]);
    eq(r[1], 0.0, 0.0, 50.0, 20.0, "fixed track");
    eq(r[2], 60.0, 0.0, 160.0, 20.0, "fractional track takes what is left");
    eq(r[3], 230.0, 0.0, 70.0, 20.0, "content track");
    eq(r[4], 0.0, 24.0, 220.0, 30.0, "a span covers two tracks and the gap");
    eq(r[5], 230.0, 58.0, 70.0, 20.0, "an explicit cell");
    eq(r[0], 0.0, 0.0, 300.0, 78.0, "fit height of three rows");
}

/// A grid of 100 items in 4 columns has 25 rows (rows are not capped).
pub fn layout_grid_many_rows() {
    const COLS: &[Track] = &[Track::Fr(1.0); 4];
    let grid = Node::DEFAULT.w(Size::Px(400.0)).h(Size::Fit).grid(Grid::new(COLS, &[])).row_gap(2.0);
    let kids = vec![Node::DEFAULT.w(Size::Grow).h(Size::Px(10.0)); 100];
    let mut ui = new_ui(None);
    let mut build = |ui: &mut Ui| holder(ui, grid, &kids);
    let r = lay(&mut ui, 0.0, vec![], &mut build);
    eq(r[100], 300.0, 24.0 * 12.0, 100.0, 10.0, "the last item sits in row 25");
    eq(r[0], 0.0, 0.0, 400.0, 25.0 * 12.0 - 2.0, "fit height of 25 rows");
    ui.destroy();
}

/// Spanning children size the content tracks they cross; fixed and fractional tracks keep theirs.
pub fn layout_grid_spans() {
    const COLS: &[Track] = &[Track::Fit, Track::Fit, Track::Px(30.0)];
    let grid = Node::DEFAULT.w(Size::Fit).h(Size::Fit).grid(Grid::new(COLS, &[])).gap(10.0).row_gap(4.0);
    let r = once(grid, &[
        px(20.0, 10.0).cell(Cell::at(0, 0)),
        px(120.0, 10.0).cell(Cell::at(0, 1).span(3, 1)),
        px(10.0, 50.0).cell(Cell::at(0, 2).span(1, 2)),
        px(5.0, 10.0).cell(Cell::at(1, 2)),
    ]);
    // columns: 75 of 120 there (20 + 5 + 30 + two gaps), 22.5 more to each Fit column
    eq(r[1], 0.0, 0.0, 20.0, 10.0, "single cell");
    eq(r[2], 0.0, 14.0, 120.0, 10.0, "column span");
    eq(r[4], 52.5, 28.0, 5.0, 10.0, "the second Fit column after the first's share");
    // rows: 10 + 0 + a gap of the 50 spanned, 18 more to each
    eq(r[0], 0.0, 0.0, 120.0, 10.0 + 10.0 + 28.0 + 18.0 + 12.0, "fit size of the grown tracks");
    const FR: &[Track] = &[Track::Fr(1.0), Track::Fit];
    let r = once(grid.w(Size::Px(300.0)).grid(Grid::new(FR, &[])), &[px(280.0, 10.0).cell(Cell::DEFAULT.span(2, 1)), px(10.0, 10.0), px(40.0, 10.0)]);
    eq(r[3], 300.0 - 40.0, 14.0, 40.0, 10.0, "a span over a fractional track leaves the Fit one at its content");
}

/// A stack overlaps its children and paints them in z order.
pub fn layout_stack_order() {
    let mut ui = new_ui(None);
    let (red, blue) = (Rgba::rgb(200, 0, 0), Rgba::rgb(0, 0, 200));
    let r = lay(&mut ui, 0.0, vec![], &mut |ui| {
        let p = ui.node("p".into(), Node::DEFAULT.w(Size::Px(100.0)).h(Size::Px(60.0)).axis(Axis::Stack).justify(Justify::Center).align(Align::End));
        let saved = ui.enter(&p);
        let top = ui.node("top".into(), px(40.0, 20.0).z(2).look(Look::NONE.fill(red)));
        let under = ui.node("under".into(), Node::DEFAULT.w(Size::Grow).h(Size::Grow).look(Look::NONE.fill(blue)));
        ui.leave(saved);
        vec![top, under]
    });
    eq(r[0], 30.0, 40.0, 40.0, 20.0, "centred across, at the end down");
    eq(r[1], 0.0, 0.0, 100.0, 60.0, "a Grow child fills the stack");
    let colors: Vec<[u8; 4]> = ui.output().draw[0].instances.iter().map(|i| i.color).collect();
    let first = |c: Rgba| colors.iter().position(|k| *k == [c.r as u8, c.g as u8, c.b as u8, 255]).unwrap();
    check(first(blue) < first(red), "the higher z painted first");
    ui.destroy();
}

/// A popup by an anchor flips at each window edge and stays inside it.
pub fn layout_anchored_flip() {
    let bounds = Rect::new(0.0, 0.0, 320.0, 240.0);
    let p = |side: Side| Placement { side, align: Along::Start, gap: 2.0, margin: 4.0, flip: true };
    let size = (100.0, 50.0);
    eq(place_anchored(Rect::new(10.0, 10.0, 30.0, 20.0), size, p(Side::Below), bounds), 10.0, 32.0, 100.0, 50.0, "below");
    eq(place_anchored(Rect::new(10.0, 200.0, 30.0, 20.0), size, p(Side::Below), bounds), 10.0, 148.0, 100.0, 50.0, "bottom edge flips above");
    eq(place_anchored(Rect::new(10.0, 10.0, 30.0, 20.0), size, p(Side::Above), bounds), 10.0, 32.0, 100.0, 50.0, "top edge flips below");
    eq(place_anchored(Rect::new(250.0, 100.0, 30.0, 20.0), size, p(Side::Right), bounds), 148.0, 100.0, 100.0, 50.0, "right edge flips left");
    eq(place_anchored(Rect::new(20.0, 100.0, 30.0, 20.0), size, p(Side::Left), bounds), 52.0, 100.0, 100.0, 50.0, "left edge flips right");
    eq(place_anchored(Rect::new(280.0, 10.0, 30.0, 20.0), size, p(Side::Below), bounds), 216.0, 32.0, 100.0, 50.0, "kept inside across");
    // the engine primitive places a Fit popup in layout, by its laid-out size
    let mut ui = new_ui(None);
    let r = lay(&mut ui, 0.0, vec![], &mut |ui| {
        let pop = ui.anchored("pop", Rect::new(10.0, 200.0, 30.0, 20.0), &pxui_core::ui::Overlay::DEFAULT.place(p(Side::Below)), &mut |ui| {
            ui.node("body".into(), px(100.0, 50.0));
        });
        vec![pop]
    });
    eq(r[0], 10.0, 148.0, 100.0, 50.0, "ui.anchored flips a Fit popup");
    ui.destroy();
}

/// A box scrolling both ways keeps its sticky header at the top.
pub fn layout_scroll_sticky() {
    let mut ui = new_ui(None);
    let mut build = |ui: &mut Ui| {
        let p = ui.node("p".into(), px(100.0, 100.0).flags(Flags::SCROLL | Flags::SCROLL_X | Flags::CLIP).scroll_step(10.0).at(0.0, 0.0));
        let saved = ui.enter(&p);
        let head = ui.node("head".into(), Node::DEFAULT.flags(Flags::STICKY).w(Size::Px(300.0)).h(Size::Px(20.0)));
        let body = ui.node("body".into(), px(300.0, 300.0));
        ui.leave(saved);
        vec![p, head, body]
    };
    lay(&mut ui, 0.0, vec![Event::PointerMoved((50.0, 50.0))], &mut build);
    let r = lay(&mut ui, 0.1, vec![Event::Scrolled((3.0, -4.0))], &mut build);
    eq(r[2], -30.0, 20.0 - 40.0, 300.0, 300.0, "content scrolled on both axes");
    eq(r[1], -30.0, 0.0, 300.0, 20.0, "the sticky header stays at the top, scrolled sideways");
    ui.destroy();
}

/// A sticky title inside a group of a scroll box stops `margin.t` under its top, and leaves with the group.
pub fn layout_scroll_sticky_nested() {
    let mut ui = new_ui(None);
    let mut build = |ui: &mut Ui| {
        let p = ui.node("p".into(), px(100.0, 100.0).flags(Flags::SCROLL | Flags::CLIP).scroll_step(10.0).at(0.0, 0.0));
        let saved = ui.enter(&p);
        let group = ui.node("group".into(), px(100.0, 80.0).axis(Axis::Row));
        let within = ui.enter(&group);
        let head = ui.node("head".into(), px(40.0, 20.0).flags(Flags::STICKY).margin(Edges::ZERO.t(5.0)));
        ui.leave(within);
        ui.node("rest".into(), px(100.0, 300.0));
        ui.leave(saved);
        vec![p, group, head]
    };
    let r = lay(&mut ui, 0.0, vec![Event::PointerMoved((50.0, 50.0))], &mut build);
    eq(r[2], 0.0, 5.0, 40.0, 20.0, "in place at rest");
    let r = lay(&mut ui, 0.1, vec![Event::Scrolled((0.0, -3.0))], &mut build);
    eq(r[2], 0.0, 5.0, 40.0, 20.0, "held under the top");
    let r = lay(&mut ui, 0.2, vec![Event::Scrolled((0.0, -4.0))], &mut build);
    eq(r[2], 0.0, r[1].y + 60.0, 40.0, 20.0, "carried out by its group's end");
    ui.destroy();
}

/// Overlay scrollers (`Environment::scrollers`, Apple's style): a scrolling box keeps no gutter, its thumb shows only once the offset
/// moves and for `SCROLLER_HOLD` after (the frame waking to hide it), then nothing more is drawn or asked for; legacy keeps both.
pub fn layout_overlay_scrollers_hide_at_rest() {
    const THUMB: Rgba = Rgba::rgb(250, 10, 20);
    let thumb = |ui: &Ui| ui.output().draw.iter().flat_map(|layer| layer.instances.iter()).any(|i| i.color == [250, 10, 20, 255]);
    for overlay in [false, true] {
        let mut ui = new_ui(None);
        ui.set_environment(pxui_types::Environment::new([0.0; 4]).overlay_scrollers(overlay));
        let mut build = |ui: &mut Ui| {
            // both axes, as a scroll view: each thumb keeps its own offset (a shared one saw the other's as a move every paint)
            let p = ui.node("p".into(), px(100.0, 100.0).flags(Flags::SCROLL | Flags::SCROLL_X | Flags::CLIP).scroll_step(10.0).bar(Bar::new(THUMB, 4.0)).at(0.0, 0.0));
            let saved = ui.enter(&p);
            let body = ui.node("body".into(), Node::DEFAULT.w(Size::Grow).h(Size::Px(300.0)));
            ui.leave(saved);
            vec![p, body]
        };
        let r = lay(&mut ui, 0.0, vec![Event::PointerMoved((50.0, 50.0))], &mut build);
        eq(r[1], 0.0, 0.0, if overlay { 100.0 } else { 90.0 }, 300.0, "the content takes the gutter only for legacy scrollers");
        check(thumb(&ui) != overlay, "a resting thumb shows only for legacy scrollers");
        lay(&mut ui, 0.5, vec![Event::Scrolled((0.0, -3.0))], &mut build);
        check(thumb(&ui), "a moving offset shows the thumb");
        if overlay {
            check(ui.repaint_at() == Some(1.5), &format!("the frame wakes to hide it: {:?}", ui.repaint_at()));
            lay(&mut ui, 1.0, vec![], &mut build);
            check(thumb(&ui), "the thumb holds");
            lay(&mut ui, 1.5, vec![], &mut build);
            check(!thumb(&ui), "the hold is over");
            check(ui.repaint_at().is_none(), &format!("nothing more is asked for: {:?}", ui.repaint_at()));
        }
        ui.destroy();
    }
}

/// The wheel and the fingers move the page around a row that scrolls only sideways, and move that row when they go sideways.
pub fn layout_scroll_picks_the_box_that_moves_that_way() {
    use input::ScrollPhase::*;
    let mut ui = new_ui(None);
    let mut build = |ui: &mut Ui| {
        let page = ui.node("page".into(), px(100.0, 100.0).flags(Flags::SCROLL | Flags::CLIP).at(0.0, 0.0));
        let saved = ui.enter(&page);
        let row = ui.node("row".into(), px(100.0, 400.0).flags(Flags::SCROLL_X | Flags::CLIP));
        let inner = ui.enter(&row);
        let body = ui.node("body".into(), px(300.0, 400.0));
        ui.leave(inner);
        ui.leave(saved);
        vec![body]
    };
    lay(&mut ui, 0.0, vec![Event::PointerMoved((50.0, 50.0))], &mut build);
    lay(&mut ui, 0.1, vec![Event::Scrolled((0.0, -1.0))], &mut build);
    let down = lay(&mut ui, 0.5, vec![], &mut build)[0];
    check(down.y < 0.0 && down.x == 0.0, &format!("the wheel moves the page: {down:?}"));
    lay(&mut ui, 1.0, vec![Event::Scrolled((1.0, 0.0))], &mut build);
    let side = lay(&mut ui, 1.5, vec![], &mut build)[0];
    check(side.x < 0.0, &format!("a sideways wheel moves the row: {side:?}"));
    let mut pad = |delta, phase, time| lay(&mut ui, time, vec![Event::TrackpadScrolled { delta, phase, time }], &mut build)[0];
    pad((0.0, 0.0), Touched, 2.0);
    let moved = pad((0.0, -20.0), Moved, 2.1);
    check(moved.y < side.y && moved.x == side.x, &format!("fingers that rested first move the page: {moved:?}"));
    pad((0.0, 0.0), Lifted, 2.5);
    ui.destroy();
}

/// Fingers move the page through a box under them that cannot go their way, whatever their first wobble was.
pub fn layout_scroll_passes_boxes_that_cannot_move() {
    use input::ScrollPhase::*;
    // what lies under the pointer, its flags and its content's size
    for (name, flags, body, wobble) in [
        ("a box with nothing to scroll", Flags::SCROLL, px(50.0, 50.0), (0.0, 1.0)),
        ("a box at its top", Flags::SCROLL, px(50.0, 400.0), (0.0, 1.0)),
        ("a sideways row, after a sideways wobble", Flags::SCROLL_X, px(400.0, 50.0), (1.0, 0.5)),
        ("a box at its top, after a wobble down", Flags::SCROLL, px(50.0, 400.0), (0.5, -1.0)),
    ] {
        let mut ui = new_ui(None);
        let page = RefCell::new(None);
        let mut build = |ui: &mut Ui| {
            let outer = ui.node("page".into(), px(100.0, 100.0).flags(Flags::SCROLL | Flags::CLIP).at(0.0, 0.0));
            let saved = ui.enter(&outer);
            ui.node("above".into(), px(100.0, 200.0));
            let inner = ui.node("inner".into(), px(100.0, 100.0).flags(flags | Flags::CLIP));
            let within = ui.enter(&inner);
            let body = ui.node("body".into(), body);
            ui.leave(within);
            ui.node("below".into(), px(100.0, 200.0));
            ui.leave(saved);
            *page.borrow_mut() = Some(outer);
            vec![body]
        };
        lay(&mut ui, 0.0, vec![Event::PointerMoved((50.0, 50.0))], &mut build);
        ui.set_scroll_offset(&page.borrow().unwrap(), 200.0);
        lay(&mut ui, 0.1, vec![], &mut build);
        let mut pad = |delta, phase, time| {
            lay(&mut ui, time, vec![Event::TrackpadScrolled { delta, phase, time }], &mut build);
            ui.scroll_offset(&page.borrow().unwrap())
        };
        pad(wobble, Touched, 1.0);
        pad((0.0, 6.0), Moved, 1.01);
        let at = pad((0.0, 20.0), Moved, 1.02);
        // the first few points may have gone to the box under the pointer
        check((173.0..=180.0).contains(&at), &format!("{name}: the page is at {at}"));
        ui.destroy();
    }
}

/// Sideways scrolling stretches past an edge and springs back, and coasts and bounces off the far
/// edge, as down does; right to left the fingers move the content as they move.
pub fn layout_scroll_x_elastic() {
    use input::ScrollPhase::*;
    // `delta` is how far the fingers travel to the right; the event's x is positive when the view scrolls right, so it is the negative
    let pad = |delta: f64, phase, time: f64| Event::TrackpadScrolled {
        delta: (-delta, 0.0),
        phase,
        time,
    };
    for rtl in [false, true] {
        let mut ui = new_ui(None);
        if rtl {
            ui.set_dir(Direction::Rtl);
        }
        let mut build = |ui: &mut Ui| {
            let p = ui.node("p".into(), px(100.0, 100.0).flags(Flags::SCROLL_X | Flags::CLIP).at(0.0, 0.0));
            let saved = ui.enter(&p);
            let body = ui.node("body".into(), px(300.0, 100.0));
            ui.leave(saved);
            vec![body]
        };
        // where the content's start edge is: its left (right to left: its right, from the box's)
        let start = |r: Rect| if rtl { 100.0 - (r.x + r.w) } else { r.x };
        let s = if rtl { -1.0 } else { 1.0 };
        lay(&mut ui, 0.0, vec![Event::PointerMoved((50.0, 50.0))], &mut build);
        lay(&mut ui, 0.1, vec![pad(0.0, Touched, 0.1)], &mut build);
        let r = lay(&mut ui, 0.12, vec![pad(40.0 * s, Moved, 0.12)], &mut build);
        let pulled = start(r[0]);
        check(pulled > 15.0 && pulled < 25.0, &format!("rtl {rtl}: 40 points past the start edge show as {pulled}"));
        lay(&mut ui, 0.2, vec![pad(0.0, Lifted, 0.2)], &mut build);
        let r = lay(&mut ui, 0.25, vec![], &mut build);
        check(start(r[0]) > 0.0 && start(r[0]) < pulled, &format!("rtl {rtl}: springing back, at {}", start(r[0])));
        let mut t = 0.25;
        while ui.wants_frame(&[], t) && t < 3.0 {
            t += 1.0 / 60.0;
            lay(&mut ui, t, vec![], &mut build);
        }
        let r = lay(&mut ui, t, vec![], &mut build);
        check(start(r[0]) == 0.0 && t < 1.5, &format!("rtl {rtl}: rests at the edge ({}) at {t}", start(r[0])));
        // a flick: the fingers lift in motion and the content coasts into the far edge
        let t0 = t + 1.0;
        lay(&mut ui, t0, vec![pad(0.0, Touched, t0)], &mut build);
        lay(&mut ui, t0 + 0.016, vec![pad(-20.0 * s, Moved, t0 + 0.016)], &mut build);
        lay(&mut ui, t0 + 0.032, vec![pad(-20.0 * s, Moved, t0 + 0.032)], &mut build);
        lay(&mut ui, t0 + 0.04, vec![pad(0.0, Lifted, t0 + 0.04)], &mut build);
        let r = lay(&mut ui, t0 + 0.1, vec![], &mut build);
        check(start(r[0]) < -60.0, &format!("rtl {rtl}: coasting, at {}", start(r[0])));
        let mut t = t0 + 0.1;
        while ui.wants_frame(&[], t) && t < t0 + 5.0 {
            t += 1.0 / 60.0;
            lay(&mut ui, t, vec![], &mut build);
        }
        let r = lay(&mut ui, t, vec![], &mut build);
        check(start(r[0]) == -200.0, &format!("rtl {rtl}: rests at the far edge, at {}", start(r[0])));
        ui.destroy();
    }
}

/// A sideways scroll event is positive to the right, as SDL's wheel, the macOS host's negated `scrollingDeltaX` and Wayland's axis
/// report it: the view moves right, so the content moves left. Fingers travelling right on a trackpad arrive negative and the content
/// follows them, as AppKit's own scroll view moves it for a positive `scrollingDeltaX`. The vertical axis is unchanged: positive is
/// away from the user and the content moves down.
pub fn layout_scroll_x_sign() {
    use input::ScrollPhase::*;
    let mut ui = new_ui(None);
    let mut build = |ui: &mut Ui| {
        let p = ui.node(
            "p".into(),
            px(100.0, 100.0)
                .flags(Flags::SCROLL | Flags::SCROLL_X | Flags::CLIP)
                .scroll_step(10.0)
                .at(0.0, 0.0),
        );
        let saved = ui.enter(&p);
        let body = ui.node("body".into(), px(300.0, 300.0));
        ui.leave(saved);
        vec![body]
    };
    lay(
        &mut ui,
        0.0,
        vec![Event::PointerMoved((50.0, 50.0))],
        &mut build,
    );
    let r = lay(&mut ui, 0.1, vec![Event::Scrolled((2.0, -2.0))], &mut build);
    eq(
        r[0],
        -20.0,
        -20.0,
        300.0,
        300.0,
        "two wheel steps right and toward the user: the content moves left and up",
    );
    let r = lay(&mut ui, 0.2, vec![Event::Scrolled((-1.0, 1.0))], &mut build);
    eq(
        r[0],
        -10.0,
        -10.0,
        300.0,
        300.0,
        "one step back on both axes",
    );
    let pad = |x: f64, y: f64, phase, time: f64| Event::TrackpadScrolled {
        delta: (x, y),
        phase,
        time,
    };
    lay(&mut ui, 0.3, vec![pad(0.0, 0.0, Touched, 0.3)], &mut build);
    // the fingers travel 6 points right and 4 down: AppKit's scrollingDelta is (6, 4), the host sends (-6, 4)
    let r = lay(&mut ui, 0.32, vec![pad(-6.0, 4.0, Moved, 0.32)], &mut build);
    eq(
        r[0],
        -4.0,
        -6.0,
        300.0,
        300.0,
        "the content follows the fingers right and down",
    );
    lay(&mut ui, 1.0, vec![pad(0.0, 0.0, Lifted, 1.0)], &mut build);
    let r = lay(&mut ui, 1.1, vec![], &mut build);
    eq(
        r[0],
        -4.0,
        -6.0,
        300.0,
        300.0,
        "fingers that rested before lifting leave it there",
    );
    ui.destroy();
}

/// A node flagged `GESTURES` (a canvas with its own camera) takes the wheel, the trackpad and the pinch over it without being a
/// scroll box: the scroll box around it stays put, the fingers' precise travel wins over the wheel copy of the same gesture, the
/// gesture stays with the node it began over, the system's momentum follows it after the lift, and a wheel's steps are scaled by
/// the node's scroll step. Travel is as the content moves: right and down positive.
pub fn layout_gestures_travel() {
    use input::ScrollPhase::*;
    let mut ui = new_ui(None);
    let handles = RefCell::new(Vec::new());
    let mut build = |ui: &mut Ui| {
        let page = ui.node(
            "page".into(),
            px(100.0, 100.0)
                .flags(Flags::SCROLL | Flags::CLIP)
                .scroll_step(10.0)
                .at(0.0, 0.0),
        );
        let saved = ui.enter(&page);
        let map = ui.node(
            "map".into(),
            px(100.0, 60.0).flags(Flags::GESTURES).scroll_step(10.0),
        );
        let rest = ui.node("rest".into(), px(100.0, 300.0));
        ui.leave(saved);
        *handles.borrow_mut() = vec![page, map, rest];
    };
    let mut step = |ui: &mut Ui, t: f64, events: Vec<Event>| {
        ui.frame(&at(t, events), &mut build);
        let h = handles.borrow();
        (
            ui.travel(&h[0]),
            ui.travel(&h[1]),
            ui.signal(&h[1]),
            ui.rect(&h[2]).y,
        )
    };
    let pad = |x: f64, y: f64, phase, time: f64| Event::TrackpadScrolled {
        delta: (x, y),
        phase,
        time,
    };
    let quiet = Travel::default();
    let (_, travel, signal, rest) = step(&mut ui, 0.0, vec![Event::PointerMoved((50.0, 30.0))]);
    check(
        travel == quiet && rest == 60.0,
        &format!("at rest: {travel:?}, the rest at {rest}"),
    );
    let (_, _, signal_now, _) = step(&mut ui, 0.05, vec![]);
    check(
        !signal.hovered && signal_now.hovered,
        "the node is hovered from the frame after the pointer reaches it",
    );
    // a mouse wheel: one step right, two toward the user; the content moves left and up by the node's scroll step
    let (page, travel, signal, rest) = step(&mut ui, 0.1, vec![Event::Scrolled((1.0, -2.0))]);
    check(
        travel
            == Travel {
                delta: (-10.0, -20.0),
                bits: 0,
            },
        &format!("wheel steps in points: {travel:?}"),
    );
    check(
        signal.scroll == (1.0, -2.0) && page == quiet && rest == 60.0,
        &format!("the page under it did not scroll: {page:?}, rest at {rest}"),
    );
    // a trackpad: the gesture's wheel copy is left out, the fingers' points are the travel (6 right, 4 down)
    let (page, travel, _, rest) = step(
        &mut ui,
        0.2,
        vec![
            pad(0.0, 0.0, Touched, 0.2),
            Event::Scrolled((0.5, -0.5)),
            pad(-6.0, 4.0, Moved, 0.21),
        ],
    );
    check(
        travel
            == Travel {
                delta: (6.0, 4.0),
                bits: Travel::PRECISE | Travel::TOUCHED,
            },
        &format!("fingers: {travel:?}"),
    );
    check(
        page == quiet && rest == 60.0,
        "the fingers did not scroll the page",
    );
    // the pointer leaves the node mid-gesture: the gesture stays where it began
    let (page, travel, _, _) = step(
        &mut ui,
        0.3,
        vec![Event::PointerMoved((50.0, 80.0)), pad(0.0, 3.0, Moved, 0.3)],
    );
    check(
        travel
            == Travel {
                delta: (0.0, 3.0),
                bits: Travel::PRECISE,
            }
            && page == quiet,
        &format!("held by the node: {travel:?}, page {page:?}"),
    );
    let (_, travel, _, _) = step(&mut ui, 0.4, vec![pad(0.0, 0.0, Lifted, 0.4)]);
    check(
        travel
            == Travel {
                delta: (0.0, 0.0),
                bits: Travel::PRECISE | Travel::LIFTED,
            },
        &format!("lifted: {travel:?}"),
    );
    let (page, travel, _, rest) = step(&mut ui, 0.45, vec![pad(-1.0, 2.0, Momentum, 0.45)]);
    check(
        travel
            == Travel {
                delta: (1.0, 2.0),
                bits: Travel::PRECISE | Travel::MOMENTUM,
            },
        &format!("the system's momentum: {travel:?}"),
    );
    check(
        page == quiet && rest == 60.0,
        "momentum over the page's rows still belongs to the node the fingers left",
    );
    // a pinch goes where the wheel goes
    step(&mut ui, 0.5, vec![Event::PointerMoved((50.0, 30.0))]);
    let (_, travel, signal, _) = step(
        &mut ui,
        0.55,
        vec![Event::Pinched(1.25), Event::Pinched(2.0)],
    );
    check(
        signal.pinch == 2.5 && signal.pointer == (50.0, 30.0) && travel == quiet,
        &format!("pinch {} about {:?}", signal.pinch, signal.pointer),
    );
    // a gesture that begins over the page's own rows is the page's: it scrolls, and the node hears nothing
    step(&mut ui, 0.6, vec![Event::PointerMoved((50.0, 80.0))]);
    let (page, travel, _, rest) = step(
        &mut ui,
        0.7,
        vec![pad(0.0, 0.0, Touched, 0.7), pad(0.0, -5.0, Moved, 0.71)],
    );
    check(
        page == Travel {
            delta: (0.0, -5.0),
            bits: Travel::PRECISE | Travel::TOUCHED,
        } && travel == quiet,
        &format!("the page's: {page:?}, node {travel:?}"),
    );
    check(
        rest == 55.0,
        &format!("the page scrolled by the fingers: rest at {rest}"),
    );
    ui.destroy();
}

/// A `Fit` column holding a wrapping `Grow` row hugs all its lines from the first frame (the row's
/// lines are measured at its resolved width; the frame settles when that changes).
pub fn layout_fit_hugs_wrapped_row() {
    let column = Node::DEFAULT.w(Size::Px(100.0)).h(Size::Fit).axis(Axis::Column);
    let mut ui = new_ui(None);
    let mut build = |ui: &mut Ui| {
        let col = ui.node("col".into(), column);
        let inner = ui.enter(&col);
        let row = ui.node("row".into(), Node::DEFAULT.w(Size::Grow).h(Size::Fit).axis(Axis::Row).wrap());
        let saved = ui.enter(&row);
        for k in 0..10 {
            ui.node_ref(&format!("b{k}"), &px(40.0, 10.0));
        }
        ui.leave(saved);
        ui.leave(inner);
        vec![col, row]
    };
    let r = lay(&mut ui, 0.0, vec![], &mut build);
    check(r[1].h == 50.0 && r[0].h == 50.0, &format!("five lines of two: row {:?}, column {:?}", r[1], r[0]));
    let r = lay(&mut ui, 0.1, vec![], &mut build);
    check(r[0].h == 50.0, "a second frame changed it");
    ui.destroy();
}

/// A list of rows of three heights: every built row sits right under the one before it from the
/// first frame (measured heights settle the frame); a warm frame allocates nothing.
pub fn layout_list_measured() {
    let mut ui = new_ui(None);
    let rows = RefCell::new(vec![None; 200]);
    let height = |i: usize| 10.0 + (i % 3) as f32 * 10.0;
    let mut build = |ui: &mut Ui| {
        let col = ui.node("col".into(), Node::DEFAULT.w(Size::Px(100.0)).h(Size::Px(200.0)));
        ui.within(&col, &mut |ui| {
            ui.list_measured("rows", 200, 12.0, &mut |ui, i| {
                let h = ui.node("r".into(), Node::DEFAULT.w(Size::Px(80.0)).h(Size::Px(height(i))));
                rows.borrow_mut()[i] = Some(h);
            });
        });
        vec![]
    };
    lay(&mut ui, 0.0, vec![], &mut build);
    let tops = |ui: &Ui, range: std::ops::Range<usize>| range.map(|i| ui.rect(&rows.borrow()[i].unwrap()).y).collect::<Vec<f32>>();
    check(tops(&ui, 0..6) == [0.0, 10.0, 30.0, 60.0, 70.0, 90.0], &format!("first frame tops {:?}", tops(&ui, 0..6)));
    lay(&mut ui, 0.1, vec![], &mut build);
    mem_sys::local_reset();
    lay(&mut ui, 0.2, vec![], &mut build);
    check(mem_sys::local_alloc_count() == 0, &format!("a warm measured list allocated {}", mem_sys::local_alloc_count()));
    ui.destroy();
}

/// A virtual grid whose width changes rewraps within the frame (the frame settles), not a frame late.
pub fn layout_grid_list_resize_settles() {
    let mut ui = new_ui(None);
    let (width, third) = (std::cell::Cell::new(200.0f32), std::cell::Cell::new(None));
    let fifth = std::cell::Cell::new(None);
    let build = |ui: &mut Ui| {
        let col = ui.node("col".into(), Node::DEFAULT.w(Size::Px(width.get())).h(Size::Px(200.0)));
        ui.within(&col, &mut |ui| {
            ui.view("outer", 1, Size::Grow, Size::Grow, &mut |ui| {
                ui.view("inner", 1, Size::Grow, Size::Grow, &mut |ui| {
                    ui.grid_list("cells", 10, 50.0, 20.0, &mut |ui, i| {
                        let h = ui.node("c".into(), Node::DEFAULT.w(Size::Grow).h(Size::Grow));
                        if i == 4 { fifth.set(Some(h)); }
                        if i == 2 { third.set(Some(h)); }
                    });
                });
            });
        });
    };
    lay(&mut ui, 0.0, vec![], &mut |ui| { build(ui); vec![] });
    check(ui.rect(&fifth.get().unwrap()).y == 20.0, "nested cached grids settle initial window estimates immediately");
    lay(&mut ui, 0.1, vec![], &mut |ui| { build(ui); vec![] });
    check(ui.rect(&third.get().unwrap()).y == 0.0, "four columns: the third cell is in the first row");
    width.set(100.0);
    lay(&mut ui, 0.2, vec![], &mut |ui| { build(ui); vec![] });
    let r = ui.rect(&third.get().unwrap());
    check(r.y == 20.0 && r.x == 0.0, &format!("two columns the same frame: the third cell at {r:?}"));
    ui.destroy();
}

fn layout_section_list_keeps_fitting_rows_on_resize() {
    let mut ui = new_ui(None);
    let height = std::cell::Cell::new(100.0);
    let builds = std::cell::Cell::new(0);
    let mut build = |ui: &mut Ui| {
        let bounds = ui.node("bounds".into(), Node::DEFAULT.w_px(60.0).h_px(height.get()));
        ui.within(&bounds, &mut |ui| {
            let section = pxui_types::ui::SectionList::new(4).row_h(20.0);
            ui.section_list("rows", &section, None, false, &mut |ui, i, _| {
                if i < 4 { builds.set(builds.get() + 1); }
                ui.node("row".into(), Node::DEFAULT.w(Size::Grow).h(Size::Grow));
            });
        });
        vec![]
    };
    lay(&mut ui, 0.0, vec![], &mut build);
    let before = builds.get();
    height.set(120.0);
    lay(&mut ui, 0.1, vec![], &mut build);
    assert_eq!(builds.get() - before, 4, "all rows still fit: one build");
    // fewer rows fit: the visible range changes, so the frame builds again (the last row leaves, the rest stay built)
    height.set(50.0);
    let before = builds.get();
    lay(&mut ui, 0.2, vec![], &mut build);
    assert!(builds.get() - before > 4, "rows that no longer fit rebuild the list: {}", builds.get() - before);
    height.set(400.0);
    lay(&mut ui, 0.3, vec![], &mut build);
    let before = builds.get();
    height.set(1000.0);
    lay(&mut ui, 0.4, vec![], &mut build);
    assert_eq!(builds.get() - before, 4);
    ui.destroy();
}

fn layout_section_list_uses_declared_pane_on_window_resize() {
    let mut ui = new_ui(None);
    let mut run = |height, footer| {
        let mut frame = at(height as f64, vec![]);
        frame.input.size = (320, height);
        let mut passes = 0;
        let mut list = None;
        let mut row = None;
        ui.frame(&frame, &mut |ui| {
            passes += 1;
            let bounds = ui.node("bounds".into(), px(100.0, height as f32 - 40.0));
            ui.within(&bounds, &mut |ui| {
                ui.node("fixed-sibling".into(), px(100.0, 10.0));
                let section = pxui_types::ui::SectionList::new(100).row_h(20.0);
                list = Some(ui.section_list("rows", &section, None, false, &mut |ui, index, _| {
                    if index == 8 {
                        row = Some(ui.node("row-8".into(), px(10.0, 20.0)));
                    }
                }));
                if footer {
                    ui.node("footer".into(), px(100.0, 60.0));
                }
            });
        });
        (passes, ui.rect(&list.unwrap()).h, row.map(|row| ui.rect(&row).y))
    };
    assert_eq!(run(180, false).0, 1);
    assert_eq!(run(240, false), (1, 190.0, Some(170.0)));
    assert_eq!(run(200, false).0, 1);
    // A sibling declared after the callback reduces the guessed room. The final layout still settles.
    let (passes, height, _) = run(280, true);
    assert_eq!((passes, height), (2, 170.0));
    ui.destroy();
}

fn layout_grid_keeps_fitting_cells_on_resize() {
    for sideways in [false, true] {
        let mut ui = new_ui(None);
        let size = std::cell::Cell::new(if sideways { (120.0, 50.0) } else { (70.0, 90.0) });
        let builds = std::cell::Cell::new(0);
        let third = std::cell::Cell::new(None);
        let mut build = |ui: &mut Ui| {
            let (w, h) = size.get();
            let bounds = ui.node("bounds".into(), Node::DEFAULT.w_px(w).h_px(h));
            ui.within(&bounds, &mut |ui| {
                let mut cell = |ui: &mut Ui, i| {
                    builds.set(builds.get() + 1);
                    let node = ui.node("cell".into(), Node::DEFAULT.w(Size::Grow).h(Size::Grow));
                    if i == 2 { third.set(Some(node)); }
                };
                if sideways { ui.grid_list_x("grid", 6, 30.0, 20.0, &mut cell); }
                else { ui.grid_list("grid", 6, 30.0, 20.0, &mut cell); }
            });
            vec![]
        };
        lay(&mut ui, 0.0, vec![], &mut build);
        let before = builds.get();
        let original = ui.rect(&third.get().unwrap());
        size.set(if sideways { (125.0, 50.0) } else { (70.0, 95.0) });
        mem_sys::local_reset();
        lay(&mut ui, 0.1, vec![], &mut build);
        assert_eq!(mem_sys::local_alloc_count(), 0);
        assert_eq!(builds.get() - before, 6, "all cells still fit in the same lines");
        assert_eq!(ui.rect(&third.get().unwrap()), original);

        size.set(if sideways { (125.0, 25.0) } else { (40.0, 95.0) });
        lay(&mut ui, 0.2, vec![], &mut build);
        let new = ui.rect(&third.get().unwrap());
        assert_eq!((new.x, new.y), if sideways { (60.0, 0.0) } else { (0.0, 40.0) });
        ui.destroy();
    }
}

/// A sideways grid whose offset changes after it chose the cells has to choose them again this frame.
pub fn layout_scroll_x_settles_grid() {
    let mut ui = new_ui(None);
    let mut visible = false;
    ui.frame(&at(0.0, vec![]), &mut |ui| {
        visible = false;
        let grid = ui.grid_list_x("g", 10_000, 30.0, 20.0, &mut |_, i| visible |= i == 1200);
        ui.set_scroll_offset_x_and_settle(&grid, 3000.0);
    });
    assert!(visible);
    ui.destroy();
}

/// A virtual grid of 100,000 cells builds only the lines in view and the overscan, wrapping either
/// way, mirrored right to left, and allocates nothing while it scrolls once warm.
pub fn layout_grid_list() {
    for (sideways, rtl) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut ui = new_ui(None);
        if rtl {
            ui.set_dir(Direction::Rtl);
        }
        let built = std::cell::Cell::new((0usize, usize::MAX));
        let probe = RefCell::new(None);
        let mut build = |ui: &mut Ui| {
            built.set((0, usize::MAX));
            let mut f = |ui: &mut Ui, i: usize| {
                let (n, first) = built.get();
                built.set((n + 1, first.min(i)));
                let h = ui.node("cell".into(), Node::DEFAULT.w(Size::Grow).h(Size::Grow));
                if i == if sideways { 12_003 } else { 10_003 } {
                    *probe.borrow_mut() = Some(h);
                }
            };
            if sideways { ui.grid_list_x("g", 100_000, 30.0, 20.0, &mut f) } else { ui.grid_list("g", 100_000, 30.0, 20.0, &mut f) };
        };
        ui.frame(&at(0.0, vec![Event::PointerMoved((100.0, 100.0))]), &mut build);
        // to line 1,000 (the wheel steps a line)
        let lines = if sideways { 100_000.0 / 12.0 } else { 100_000.0 / 10.0 };
        let step = if sideways { Event::Scrolled((1000.0 * if rtl { -1.0 } else { 1.0 }, 0.0)) } else { Event::Scrolled((0.0, -1000.0)) };
        ui.frame(&at(0.1, vec![step]), &mut build);
        *probe.borrow_mut() = None;
        ui.frame(&at(2.0, vec![]), &mut build);
        let (n, first) = built.get();
        let (per, in_view) = if sideways { (12, (320.0f32 / 30.0).ceil() as usize) } else { (10, 12) };
        check(n <= (in_view + 1 + 8) * per, &format!("sideways {sideways} rtl {rtl}: built {n} cells of 100,000 ({lines} lines)"));
        check(first == (1000 - 4) * per, &format!("sideways {sideways} rtl {rtl}: first built {first}"));
        // the fourth cell of line 1,000, now the first line in view
        let r = ui.rect(probe.borrow().as_ref().expect("the probed cell built"));
        let (x, y) = if sideways { (if rtl { 290.0 } else { 0.0 }, 60.0) } else { (if rtl { 320.0 - 4.0 * 30.0 } else { 90.0 }, 0.0) };
        eq(r, x, y, 30.0, 20.0, &format!("sideways {sideways} rtl {rtl}: line 1,000's fourth cell"));
        let mut t = 2.0;
        for _ in 0..60 {
            t += 0.1;
            ui.frame(&at(t, vec![Event::Scrolled(if sideways { (-1.0, 0.0) } else { (0.0, -1.0) })]), &mut build);
        }
        let frames: Vec<_> = (1..=100).map(|k| at(t + k as f64 * 0.1, vec![Event::Scrolled(if sideways { (-1.0, 0.0) } else { (0.0, -1.0) })])).collect();
        mem_sys::local_reset();
        let before = mem_sys::local_alloc_count();
        for f in &frames {
            ui.frame(f, &mut build);
        }
        let allocs = mem_sys::local_alloc_count() - before;
        check(allocs == 0, &format!("sideways {sideways} rtl {rtl}: {allocs} allocations scrolling 100 frames"));
        ui.destroy();
    }
}

/// Right to left mirrors a row's flow and its start padding.
pub fn layout_rtl() {
    let mut ui = new_ui(None);
    ui.set_dir(Direction::Rtl);
    let r = lay(&mut ui, 0.0, vec![], &mut |ui| holder(ui, ROW.padding(Edges::ZERO.l(10.0)).gap(5.0), &[px(20.0, 10.0), px(40.0, 10.0), px(5.0, 5.0).at(0.0, 0.0)]));
    // the root mirrors too: the row sits at the window's right
    eq(r[0], 20.0, 0.0, 300.0, 40.0, "the row at the window's start (right)");
    eq(r[1], 290.0, 0.0, 20.0, 10.0, "first child at the right, inside the start padding");
    eq(r[2], 245.0, 0.0, 40.0, 10.0, "second to its left");
    eq(r[3], 20.0, 0.0, 5.0, 5.0, "an at offset stays physical");
    ui.destroy();
}

/// Dragging the splitter's grip returns the ratio the pointer makes.
pub fn layout_split_drag() {
    let mut ui = new_ui(None);
    let ratio = std::cell::Cell::new(0.25);
    let panes = RefCell::new((Rect::default(), Rect::default()));
    let mut build = |ui: &mut Ui| {
        let host = ui.node("host".into(), px(201.0, 100.0).at(0.0, 0.0));
        let saved = ui.enter(&host);
        let (mut a, mut b) = (None, None);
        let (_, moved, held) = ui.split_result("split", Axis::Row, ratio.get(), 20.0, 30.0, &mut |ui| a = Some(ui.node("a".into(), Node::DEFAULT.h(Size::Grow))), &mut |ui| b = Some(ui.node("b".into(), Node::DEFAULT.h(Size::Grow))));
        let got = held.filter(|_| moved);
        if let Some(r) = got {
            ratio.set(r);
        }
        ui.leave(saved);
        *panes.borrow_mut() = (ui.rect(&a.unwrap()), ui.rect(&b.unwrap()));
    };
    for (t, events) in [(0.0, vec![]), (0.1, vec![Event::PointerMoved((50.0, 50.0))]), (0.2, vec![press((50, 50))]), (0.3, vec![Event::PointerMoved((120.0, 50.0))]), (0.4, vec![release((120, 50))]), (0.5, vec![])] {
        ui.frame(&at(t, events), &mut build);
    }
    check((ratio.get() - 0.6).abs() < 0.001, &format!("ratio {}", ratio.get()));
    let (a, b) = *panes.borrow();
    eq(a, 0.0, 0.0, 120.0, 100.0, "pane a takes the ratio");
    eq(b, 121.0, 0.0, 80.0, 100.0, "pane b the rest after the grip");
    // past b's minimum the ratio holds it
    for (t, events) in [(0.6, vec![press((120, 50))]), (0.7, vec![Event::PointerMoved((199.0, 50.0))]), (0.8, vec![release((199, 50))]), (0.9, vec![])] {
        ui.frame(&at(t, events), &mut build);
    }
    check((ratio.get() - 170.0 / 200.0).abs() < 0.001, &format!("min_b: ratio {}", ratio.get()));
    ui.destroy();
}

/// A kept view's nodes are not laid out again; a rebuilt one's are.
pub fn layout_cached_view_not_rerun() {
    let mut ui = new_ui(None);
    let rev = std::cell::Cell::new(1);
    let mut build = |ui: &mut Ui| {
        ui.view("v", rev.get(), Size::Px(200.0), Size::Px(100.0), &mut |ui| {
            for i in 0..20 {
                ui.node_ref(&format!("n{i}"), &px(10.0, 4.0));
            }
        });
    };
    for t in 0..3 {
        ui.frame(&at(t as f64 * 0.1, vec![]), &mut build);
    }
    let kept = ui.arranged_nodes();
    rev.set(2);
    ui.frame(&at(0.4, vec![]), &mut build);
    let rebuilt = ui.arranged_nodes();
    check(kept + 20 == rebuilt, &format!("kept view laid out {kept} nodes, rebuilt {rebuilt}"));
    ui.destroy();
}

/// Flex, wrap, grid, stack, baseline and sticky layout allocate nothing once warm.
pub fn layout_warm_zero_alloc() {
    const COLS: &[Track] = &[Track::Px(40.0), Track::Fr(1.0), Track::Fit];
    let mut ui = new_ui(None);
    let mut build = |ui: &mut Ui| {
        let kinds = [
            px(200.0, 60.0).axis(Axis::Row).wrap().gap(4.0).row_gap(2.0).justify(Justify::SpaceBetween).align(Align::Baseline),
            px(200.0, 60.0).grid(Grid::new(COLS, &[])).gap(3.0),
            px(200.0, 60.0).axis(Axis::Stack).justify(Justify::Center),
            px(200.0, 60.0).flags(Flags::SCROLL | Flags::SCROLL_X | Flags::CLIP),
        ];
        for (k, n) in kinds.iter().enumerate() {
            let p = ui.node_keyed(int_key(7, k as i64), *n);
            let saved = ui.enter(&p);
            for i in 0..12 {
                let c = ui.node_keyed(int_key(p.box_key, i), px(30.0, 10.0 + i as f32).flags(if i == 0 { Flags::STICKY } else { Flags::NONE }).z((i % 3) as i16).grow(1.0 + i as f32).shrink(1.0).margin(Edges::all(1.0)));
                ui.text(&c, "x");
            }
            ui.leave(saved);
        }
    };
    for t in 0..5 {
        ui.frame(&at(t as f64 * 0.1, vec![]), &mut build);
    }
    mem_sys::local_reset();
    let before = mem_sys::local_alloc_count();
    for t in 5..25 {
        ui.frame(&at(t as f64 * 0.1, vec![]), &mut build);
    }
    let allocs = mem_sys::local_alloc_count() - before;
    check(allocs == 0, &format!("{allocs} allocations in 20 warm layout frames"));
    ui.destroy();
}

/// A row's right-anchored control follows a width change on the frame of the change (the kit lays
/// it out from the row's end; no last-frame width).
pub fn layout_kit_resize_same_frame() {
    let mut ui = new_ui(None);
    let width = std::cell::Cell::new(280.0);
    let mut build = |ui: &mut Ui| { ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.w_px(width.get()).name("panel"), &mut |ui| {
        ui.text_field("Caption", "value");
        ui.toggle("Wire", true);
    }); };
    let control = |ui: &Ui, row: &str| {
        let panel = key_of(0x2c1b3c6d, "panel");
        ui.rect(&ui.box_of_key(part_key(key_of(panel, row), Part::EDITOR)).unwrap())
    };
    for (t, w) in [(0.0, 280.0), (0.1, 280.0), (0.2, 340.0)] {
        width.set(w);
        ui.frame(&at(t, vec![]), &mut build);
        let (cx, _, cw, _) = value_control((12, 0, w as i64, 24));
        let field = control(&ui, "Caption");
        check(field.x == cx as f32 && field.w == cw as f32, &format!("width {w}: field control {field:?}, expected x {cx} w {cw}"));
        let switch = ui.rect(&ui.box_of_key(part_key(key_of(key_of(0x2c1b3c6d, "panel"), "Wire"), Part::HIT)).unwrap());
        check(switch.x == 12.0 + w - 12.0 - 28.0, &format!("width {w}: switch {switch:?}"));
    }
    ui.destroy();
}

const WORDS: [&str; 4] = ["x", "Mid", "a longer label", "Wq"];
const STRESS_COLS: &[Track] = &[Track::Px(20.0), Track::Fr(1.0), Track::Fit, Track::Fr(2.0)];
const JUSTIFY: [Justify; 6] = [Justify::Start, Justify::Center, Justify::End, Justify::SpaceBetween, Justify::SpaceAround, Justify::SpaceEvenly];
const ALIGN: [Align; 5] = [Align::Start, Align::Center, Align::End, Align::Stretch, Align::Baseline];

/// `groups` groups of 20 nodes (a container and 19 children) cycling through every layout mode (grid
/// spans over content tracks, a wrapping row whose width a column gives it), in a wrapping row after
/// a virtual grid of 100,000 cells (48 nodes built): 20 x `groups` + 49 nodes.
pub fn stress(ui: &mut Ui, groups: usize) {
    let all = ui.node_keyed(int_key(9, 0), Node::DEFAULT.w(Size::Px(2400.0)).h(Size::Fit).axis(Axis::Row).wrap().gap(2.0).row_gap(2.0));
    let saved = ui.enter(&all);
    let cells = ui.node("stress-cells-box".into(), px(100.0, 40.0));
    let inner = ui.enter(&cells);
    ui.grid_list("stress-cells", 100_000, 20.0, 10.0, &mut |_, _| {});
    ui.leave(inner);
    for g in 0..groups {
        let mode = g % 6;
        let look = Look::NONE.fill(Rgba::rgb(40 + (g % 7) as u8 * 20, 90, 140)).text(Rgba::BLACK);
        let n = match mode {
            0 => px(110.0, 110.0).axis(Axis::Row).justify(JUSTIFY[g / 5 % 6]).align(ALIGN[g / 5 % 5]).gap(1.0).padding(Edges::new(1.0, 2.0, 3.0, 4.0)),
            1 => px(110.0, 110.0).axis(Axis::Row).wrap().gap(2.0).row_gap(1.0).align(Align::Baseline),
            2 => px(110.0, 110.0).grid(Grid::new(STRESS_COLS, &[])).gap(1.0).row_gap(1.0),
            3 => px(110.0, 110.0).axis(Axis::Stack).justify(Justify::Center).align(Align::End),
            4 => px(110.0, 110.0).flags(Flags::SCROLL | Flags::SCROLL_X | Flags::CLIP).axis(Axis::Column).justify(Justify::SpaceBetween),
            _ => px(110.0, 110.0).axis(Axis::Column).padding(Edges::all(2.0)),
        };
        let p = ui.node_keyed(int_key(all.box_key, g as i64), n.look(look));
        let inner = ui.enter(&p);
        let mut nest = None;
        for i in 0..19usize {
            // a column's first child: a wrapping row as wide as the column, holding the rest
            if mode == 5 && i == 0 {
                let w = ui.node_keyed(int_key(p.box_key, 0), Node::DEFAULT.axis(Axis::Row).wrap().w(Size::Grow).h(Size::Fit).gap(1.0).row_gap(1.0).align(Align::Baseline));
                nest = Some(ui.enter(&w));
                continue;
            }
            let f = i as f32;
            let mut c = { let mut record = Node::DEFAULT.w(if i % 3 == 0 { Size::Grow } else { Size::Px(4.0 + f) }).h(if i % 4 == 0 { Size::Fit } else { Size::Px(3.0 + f / 2.0) }).grow(1.0 + (i % 3) as f32).shrink((i % 2) as f32).min_w(if i % 5 == 0 { 2.0 } else { 0.0 }).max_w(if i % 7 == 0 { 30.0 } else { f32::INFINITY }).aspect(if i % 4 == 0 { 2.0 } else { 0.0 }).margin(Edges::new((i % 2) as f32, 1.0, 0.0, (i % 3) as f32)).z((i % 4) as i16).cell(match i {
                    5 => Cell::DEFAULT.span(2, 2),
                    9 => Cell::DEFAULT.span(1, 3),
                    _ => Cell::DEFAULT,
                }).flags(if mode == 4 && i == 0 { Flags::STICKY } else { Flags::NONE }).look(look.font({ let mut record = Font::BODY; record.size = 10 + (i % 3) as i64 * 4; record })); record.align_self = if i % 6 == 0 { Some(ALIGN[i % 5]).into() } else { None.into() }; record };
            if mode == 4 {
                c.h = Size::Px(12.0);
            }
            let h = ui.node_keyed(int_key(p.box_key, i as i64), c);
            ui.text(&h, WORDS[i % 4]);
        }
        if let Some(s) = nest {
            ui.leave(s);
        }
        ui.leave(inner);
    }
    ui.leave(saved);
}

/// An anchored popup at the window's bottom edge (built outside the cached views: a popup at the
/// root rebuilds the view that builds it).
pub fn stress_popup(ui: &mut Ui) {
    let popup = Placement { side: Side::Below, align: Along::Start, gap: 2.0, margin: 4.0, flip: true };
    ui.anchored("stress-pop", Rect::new(2300.0, 2390.0, 40.0, 20.0), &pxui_core::ui::Overlay::DEFAULT.place(popup), &mut |ui| {
        ui.node("pop-body".into(), px(120.0, 60.0).look(Look::NONE.fill(Rgba::WHITE)));
        ui.node("pop-line".into(), Node::DEFAULT.w(Size::Grow).h(Size::Px(1.0)));
    });
}

pub fn big_frame(t: f64) -> input::frame::Frame {
    let mut f = frame_at(vec![], 1.0, t, vec![]);
    f.input.size = (2400, 2400);
    f
}

/// Per frame of `build` over `n` warm frames: (allocations, us per frame, us of layout per frame).
fn costs(ui: &mut Ui, t: &mut f64, n: u32, build: &mut dyn FnMut(&mut Ui, u64)) -> (u64, f64, f64) {
    ui.set_timing(true);
    for _ in 0..5 {
        *t += 1.0 / 60.0;
        let tick = (*t * 60.0).round() as u64;
        ui.frame(&big_frame(*t), &mut |ui| build(ui, tick));
    }
    mem_sys::local_reset();
    let before = mem_sys::local_alloc_count();
    let (mut total, mut layout) = (0u128, 0u128);
    for _ in 0..n {
        *t += 1.0 / 60.0;
        let tick = (*t * 60.0).round() as u64;
        let start = std::time::Instant::now();
        ui.frame(&big_frame(*t), &mut |ui| build(ui, tick));
        total += start.elapsed().as_nanos();
        layout += ui.layout_time().as_nanos();
    }
    let allocs = mem_sys::local_alloc_count() - before;
    (allocs, total as f64 / n as f64 / 1e3, layout as f64 / n as f64 / 1e3)
}

/// Every layout mode in one 2,054-node tree, mirrored right to left: zero allocations for a full
/// rebuild + layout + paint and for a cached frame once warm; and the costs, printed.
pub fn layout_stress_zero_alloc() {
    let mut ui = new_ui(None);
    ui.set_dir(Direction::Rtl);
    let mut t = 0.0;
    // rebuilt every frame: the revision is the frame's tick
    let (allocs, us, layout_us) = costs(&mut ui, &mut t, 20, &mut |ui, tick| {
        ui.view("stress", tick, Size::Px(2400.0), Size::Px(2400.0), &mut |ui| stress(ui, 100));
        stress_popup(ui);
    });
    let nodes = ui.arranged_nodes();
    check(nodes > 2000, &format!("{nodes} nodes"));
    eprintln!("PXUI_LAYOUT full rebuild of {nodes} nodes: {us:.0} us per frame ({:.0} ns per node), layout {layout_us:.0} us ({:.0} ns per node), {allocs} allocations", us * 1e3 / nodes as f64, layout_us * 1e3 / nodes as f64);
    check(allocs == 0, &format!("{allocs} allocations in 20 warm full rebuilds"));
    // a warm rebuild replays every text's glyph list: no walk through cosmic-text's layout runs
    let walks = ui.text_mut().glyph_walks();
    costs(&mut ui, &mut t, 2, &mut |ui, tick| {
        ui.view("stress", tick, Size::Px(2400.0), Size::Px(2400.0), &mut |ui| stress(ui, 100));
        stress_popup(ui);
    });
    let walked = ui.text_mut().glyph_walks() - walks;
    check(walked == 0, &format!("a warm full rebuild walked {walked} text layouts"));
    let (allocs, us, _) = costs(&mut ui, &mut t, 50, &mut |ui, _| {
        ui.view("stress", 1, Size::Px(2400.0), Size::Px(2400.0), &mut |ui| stress(ui, 100));
        stress_popup(ui);
    });
    eprintln!("PXUI_LAYOUT cached 2,054-node view: {us:.1} us per frame, {allocs} allocations");
    check(allocs == 0, &format!("{allocs} allocations in 50 cached frames"));
    let (allocs, us, _) = costs(&mut ui, &mut t, 50, &mut |ui, tick| {
        ui.view("stress", 1, Size::Px(2400.0), Size::Px(2300.0), &mut |ui| stress(ui, 100));
        ui.view("small", tick, Size::Px(2400.0), Size::Px(100.0), &mut |ui| stress(ui, 2));
        stress_popup(ui);
    });
    eprintln!("PXUI_LAYOUT 2,054 nodes cached + one 90-node view rebuilt: {us:.1} us per frame, {allocs} allocations");
    check(allocs == 0, &format!("{allocs} allocations with one small view rebuilt"));
    ui.destroy();
}

/// Compare the same warm tree mix at 500, 2,000 and 8,000 nodes by each size's cheapest frame over alternating rounds:
/// in retired instructions, or in wall time where the system does not count them. Wall time also measures the other
/// programs on the machine: they take the shared cache, and only the large tree needs it.
pub fn layout_scaling() {
    const GROUPS: [usize; 3] = [25, 100, 400];
    const FRAMES: u32 = 6;
    let mut uis = GROUPS.map(|_| new_ui(None));
    let mut t = 0.0;
    let instruction_count = mem_sys::instructions().is_some();
    for ui in &mut uis {
        ui.set_timing(!instruction_count);
        if instruction_count {
            ui.set_phase_counter(Some(|| mem_sys::instructions().and_then(|n| u64::try_from(n).ok())));
        }
    }

    let mut round = |order: [usize; 3], best: &mut [[f64; 2]; 3]| {
        for k in order {
            let ui = &mut uis[k];
            for _ in 0..FRAMES {
                t += 1.0 / 60.0;
                let tick = (t * 60.0_f64).round() as u64;
                let frame = big_frame(t);
                let start = std::time::Instant::now();
                ui.frame(&frame, &mut |ui| {
                    ui.view("stress", tick, Size::Px(2400.0), Size::Px(2400.0), &mut |ui| stress(ui, GROUPS[k]));
                    stress_popup(ui);
                });
                let (frame_cost, layout_cost) = if instruction_count {
                    let phases = ui.phase_counts().expect("retired instructions for every phase");
                    (u128::from(phases.iter().sum::<u64>()), u128::from(phases[2] + phases[3]))
                } else {
                    (start.elapsed().as_nanos(), ui.layout_time().as_nanos())
                };
                let nodes = ui.arranged_nodes() as f64;
                for (best, cost) in best[k].iter_mut().zip([frame_cost, layout_cost]) {
                    *best = best.min(cost as f64 / nodes);
                }
            }
        }
    };
    round([0, 1, 2], &mut [[f64::INFINITY; 2]; 3]);
    let mut best = [[f64::INFINITY; 2]; 3];
    for order in [[0, 1, 2], [2, 1, 0], [0, 1, 2], [2, 1, 0], [0, 1, 2]] {
        round(order, &mut best);
    }
    for ui in &mut uis {
        ui.destroy();
    }
    let unit = if instruction_count { "instructions" } else { "wall ns" };
    for (metric, name) in ["rebuild", "layout"].into_iter().enumerate() {
        let [first, middle, last] = best.map(|row| row[metric]);
        eprintln!("PXUI_LAYOUT {name} scaling per node: {first:.1} / {middle:.1} / {last:.1} {unit} ({:.3}x)", last / first);
        check(last < first * 1.5, &format!("{name} per node grew from {first:.1} to {last:.1} {unit}"));
    }
}

pub fn layout_leaf_scroll_geometry_and_parent_transitions() {
    use std::cell::Cell;
    const COLS: &[Track] = &[Track::Px(250.0)];
    const TALL: &[Track] = &[Track::Px(200.0)];
    const SHORT: &[Track] = &[Track::Px(20.0)];
    let mut ui = new_ui(None);
    let (mode, scrolling, plain, child) = (Cell::new(0), Cell::new(None), Cell::new(None), Cell::new(None));
    let mut build = |ui: &mut Ui| {
        let parent = ui.node("parent".into(),px(200.0,160.0).axis(Axis::Stack).padding(Edges::all(7.0)));
        ui.within(&parent,&mut |ui| {
            let scroll = ui.node("scrolling-leaf".into(),{ let mut record = px(100.0,40.0).flags(Flags::SCROLL | Flags::SCROLL_X | Flags::CLIP).grid(Grid::new(COLS,if mode.get()==0 {TALL} else {SHORT})); record.at = Some((0.0,80.0)).into(); record });
            scrolling.set(Some(scroll));
            ui.set_scroll_offset(&scroll,500.0);
            ui.set_scroll_offset_x(&scroll,500.0);
            let node=ui.node("plain-leaf".into(),{ let mut record = Node::DEFAULT.w(Size::Pct(0.5)).h(Size::Px(40.0)); record.at = Some((11.0,13.0)).into(); record });
            plain.set(Some(node));
            child.set(None);
            if mode.get()==2 {
                ui.within(&node,&mut |ui| {
                    child.set(Some(ui.node("child".into(),{ let mut record = px(20.0,10.0); record.at = Some((3.0,4.0)).into(); record })));
                });
            }
        });
    };
    for round in 0..6 {
        mem_sys::local_reset();
        for step in [0,1,2,3] {
            mode.set(step);
            ui.frame(&at((round*4+step) as f64/60.0,vec![]),&mut build);
            let scroll=scrolling.get().unwrap();
            assert_eq!(ui.scroll_offset(&scroll),if step==0 {160.0} else {0.0},"a scrolling leaf must bound its vertical offset even without children");
            assert_eq!(ui.scroll_offset_x(&scroll),150.0,"a scrolling leaf must bound its horizontal offset");
            assert_eq!(ui.rect(&plain.get().unwrap()),Rect::new(11.0,13.0,93.0,40.0),"a plain leaf keeps its parent-resolved relative size and absolute position");
            if let Some(child)=child.get() {assert_eq!(ui.rect(&child),Rect::new(14.0,17.0,20.0,10.0),"a former leaf arranges new children immediately");}
        }
        if round>=2 {assert_eq!(mem_sys::local_alloc_count(),0,"warm leaf/parent transitions and empty scrolling grids");}
    }
    ui.destroy();
}

pub fn layout_carry_edge_scroll() {
    use std::cell::Cell;
    for (sideways, rtl) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut ui = new_ui(None);
        if rtl { ui.set_dir(Direction::Rtl); }
        let (source, list, dropped) = (Cell::new(None), Cell::new(None), Cell::new(false));
        let mut build = |ui: &mut Ui| {
            let mut row = |ui: &mut Ui, index: usize| {
                let grip = ui.node("grip".into(), Node::DEFAULT.flags(Flags::CLICKABLE).w(Size::Grow).h(Size::Grow));
                if index == 0 {
                    source.set(Some(grip));
                    if ui.signal(&grip).held { ui.carry(Some(&grip), "item", "track"); }
                }
                if let Some((true, payload)) = ui.drop_target_ref(&grip) {
                    check(payload.value == "track" && index != 0, "drop after cross-page scrolling keeps its payload");
                    dropped.set(true);
                }
            };
            let body = if sideways { ui.grid_list_x("items", 100_000, 40.0, 20.0, &mut row) }
                else { ui.grid_list("items", 100_000, 40.0, 20.0, &mut row) };
            ui.transfer_carry(&body);
            list.set(Some(body));
            check(!ui.signal(&body).clicked, "a carry must not click its ancestor");
        };
        let step = Cell::new(1.0 / 60.0);
        let mut frame = at(0.0, Vec::with_capacity(2));
        let mut tick = |ui: &mut Ui, events: &[Event]| {
            frame.input.t += step.get();
            frame.input.events.clear(); frame.input.events.extend_from_slice(events);
            ui.frame(&frame, &mut build);
        };
        tick(&mut ui, &[]);
        let (forward, back) = if sideways {
            if rtl { ((2, 100), (318, 100)) } else { ((318, 100), (2, 100)) }
        } else { ((100, 238), (100, 2)) };
        for round in 0..6 {
            let body = list.get().unwrap();
            if sideways { ui.set_scroll_offset_x(&body, 0.0); } else { ui.set_scroll_offset(&body, 0.0); }
            tick(&mut ui, &[]);
            let r = ui.rect(&source.get().unwrap());
            let press_at = ((r.x + 2.0) as i64, (r.y + 2.0) as i64);
            let press = Event::PointerPressed(input::MouseButton::LeftButton, (press_at.0 as f64, press_at.1 as f64));
            let motion = |(x, y): (i64, i64)| Event::PointerMoved((x as f64, y as f64));
            dropped.set(false);
            mem_sys::local_reset();
            tick(&mut ui, &[press]);
            tick(&mut ui, &[motion(forward)]);
            for _ in 0..90 { tick(&mut ui, &[]); }
            let offset = if sideways { ui.scroll_offset_x(&body) } else { ui.scroll_offset(&body) };
            if offset <= 500.0 { fail(&format!("sideways={sideways} rtl={rtl}: edge carry did not advance: {offset}")); }
            check(!ui.live(&source.get().unwrap()), "the source row must actually leave virtualization");
            check(!ui.transfer_carry(&source.get().unwrap()), "a stale child cannot take capture");
            if sideways { ui.set_scroll_offset_x(&body, 100_000.0); } else { ui.set_scroll_offset(&body, 100_000.0); }
            tick(&mut ui, &[]);
            let before = if sideways { ui.scroll_offset_x(&body) } else { ui.scroll_offset(&body) };
            step.set(0.000_001);
            for _ in 0..100 { tick(&mut ui, &[]); }
            let after = if sideways { ui.scroll_offset_x(&body) } else { ui.scroll_offset(&body) };
            check(after > before + 0.03, "subpixel carry travel must accumulate at large offsets and high input rates");
            step.set(1.0 / 60.0);
            if sideways { ui.set_scroll_offset_x(&body, 600.0); } else { ui.set_scroll_offset(&body, 600.0); }
            tick(&mut ui, &[motion(back)]);
            for _ in 0..100 { tick(&mut ui, &[]); }
            let offset = if sideways { ui.scroll_offset_x(&body) } else { ui.scroll_offset(&body) };
            check(offset == 0.0, "the opposite edge returns to zero without overscroll");
            tick(&mut ui, &[motion((160, 120))]);
            tick(&mut ui, &[Event::Scrolled(if sideways { (if rtl { 30.0 } else { -30.0 }, 0.0) } else { (0.0, -30.0) })]);
            tick(&mut ui, &[]);
            tick(&mut ui, &[Event::PointerReleased(input::MouseButton::LeftButton, (160.0, 120.0))]);
            tick(&mut ui, &[]);
            let allocations = mem_sys::local_alloc_count();
            check(dropped.get() && ui.carrying_ref().is_none(), "release must deliver once after edge and wheel scrolling");
            if round > 1 { check(allocations == 0, &format!("warm carried scroll allocated {allocations}")); }
        }
        ui.destroy();
    }
}

pub fn layout_node_identity_churn() {
    let mut ui = new_ui(None);
    let mut frame = at(0.0,vec![]);
    for round in 0..100 {
        frame.input.t += 0.02;
        mem_sys::local_reset();
        ui.frame(&frame,&mut |ui| {
            for key in 2..102 { ui.node_keyed(int_key(0x771,key),px(2.0,2.0)); }
            for key in 0..60 {
                let node=ui.node_keyed(int_key(0x772,round*100+key),px(2.0,2.0));
                ui.text(&node,["Short","A medium label","A longer recycled label"][(key as usize+round as usize)%3]);
            }
        });
        let allocations=mem_sys::local_alloc_count();
        if round>=3 && allocations!=0 { panic!("identity churn round {round}: {allocations} allocations"); }
    }
    ui.destroy();
}

fn layout_reveal_horizontal_grid() {
    use std::cell::Cell;
    for rtl in [false, true] {
        let mut ui = new_ui(None);
        if rtl { ui.set_dir(Direction::Rtl); }
        let list = Cell::new(None);
        let key = |index| int_key(1234, index as i64);
        let mut build = |ui: &mut Ui| {
            let body = ui.grid_list_x("rows", 10_000, 30.0, 20.0, &mut |ui, index| {
                ui.node_keyed(key(index), px(30.0, 20.0));
            });
            list.set(Some(body));
        };
        let frame = at(0.0, vec![]);
        ui.frame(&frame, &mut build);
        for round in 0..5 {
            mem_sys::local_reset();
            for index in [0, 9999, 5000, 10, 9999] {
                let list = list.get().unwrap();
                ui.reveal(&list, index);
                ui.frame(&frame, &mut build);
                let r = ui.rect(&ui.box_of_key(key(index)).unwrap());
                assert!(r.x >= -0.05 && r.x + r.w <= 320.05, "rtl {rtl}, index {index}: {r:?}");
                let offset = ui.scroll_offset_x(&list);
                ui.reveal(&list, index);
                assert_eq!(ui.scroll_offset_x(&list), offset);
            }
            if round >= 2 { assert_eq!(mem_sys::local_alloc_count(), 0); }
        }
        ui.destroy();
    }
}

pub const CASES: &[(&str, fn())] = &[
    ("layout_reveal_horizontal_grid", layout_reveal_horizontal_grid),
    ("layout_leaf_scroll_geometry_and_parent_transitions",layout_leaf_scroll_geometry_and_parent_transitions),
    ("layout_node_identity_churn",layout_node_identity_churn),
    ("layout_carry_edge_scroll", layout_carry_edge_scroll),
    ("layout_fit_hugs_wrapped_row", layout_fit_hugs_wrapped_row),
    ("layout_list_measured", layout_list_measured),
    ("layout_grid_list_resize_settles", layout_grid_list_resize_settles),
    ("layout_grid_keeps_fitting_cells_on_resize", layout_grid_keeps_fitting_cells_on_resize),
    ("layout_section_list_uses_declared_pane_on_window_resize", layout_section_list_uses_declared_pane_on_window_resize),
    ("layout_section_list_keeps_fitting_rows_on_resize", layout_section_list_keeps_fitting_rows_on_resize),
    ("layout_grid_many_rows", layout_grid_many_rows),
    ("layout_grow_many_frozen", layout_grow_many_frozen),
    ("layout_stress_zero_alloc", layout_stress_zero_alloc),
    ("layout_scaling", layout_scaling),
    ("layout_kit_resize_same_frame", layout_kit_resize_same_frame),
    ("layout_warm_zero_alloc", layout_warm_zero_alloc),
    ("layout_grow_shrink", layout_grow_shrink),
    ("layout_one_flow_child_matches_the_general_path", layout_one_flow_child_matches_the_general_path),
    ("layout_min_max_aspect", layout_min_max_aspect),
    ("layout_gap_padding_margin", layout_gap_padding_margin),
    ("layout_justify_align", layout_justify_align),
    ("layout_baseline", layout_baseline),
    ("layout_fit_text_child", layout_fit_text_child),
    ("layout_baseline_wrapped", layout_baseline_wrapped),
    ("layout_wrap", layout_wrap),
    ("layout_wrap_resolved", layout_wrap_resolved),
    ("layout_grid", layout_grid),
    ("layout_grid_spans", layout_grid_spans),
    ("layout_stack_order", layout_stack_order),
    ("layout_anchored_flip", layout_anchored_flip),
    ("layout_scroll_sticky", layout_scroll_sticky),
    ("layout_scroll_sticky_nested", layout_scroll_sticky_nested),
    ("layout_overlay_scrollers_hide_at_rest", layout_overlay_scrollers_hide_at_rest),
    ("layout_rtl", layout_rtl),
    ("layout_scroll_x_elastic", layout_scroll_x_elastic),
    ("layout_scroll_picks_the_box_that_moves_that_way", layout_scroll_picks_the_box_that_moves_that_way),
    ("layout_scroll_passes_boxes_that_cannot_move", layout_scroll_passes_boxes_that_cannot_move),
    ("layout_scroll_x_sign", layout_scroll_x_sign),
    ("layout_gestures_travel", layout_gestures_travel),
    ("layout_scroll_x_settles_grid", layout_scroll_x_settles_grid),
    ("layout_grid_list", layout_grid_list),
    ("layout_split_drag", layout_split_drag),
    ("layout_cached_view_not_rerun", layout_cached_view_not_rerun),
];
