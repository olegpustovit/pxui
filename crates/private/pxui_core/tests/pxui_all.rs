//! Kit interaction, text and retained-state cases: headless, no SDL, no window.
use mem_sys as _; // the counting global allocator
#[path = "cases/a11y.rs"]
mod a11y;
#[path = "cases/bench.rs"]
mod bench;
#[path = "cases/bodies.rs"]
mod bodies;
#[path = "cases/edit_menu.rs"]
mod edit_menu;
#[path = "cases/gesture.rs"]
mod gesture;
#[path = "cases/layout.rs"]
mod layout;
#[path = "cases/modal_motion.rs"]
mod modal_motion;
#[path = "cases/nodes.rs"]
mod nodes;
#[path = "../../../../tools/t/run.rs"]
mod run;
#[path = "cases/small.rs"]
mod small;
#[path = "cases/styling.rs"]
mod styling;
#[path = "cases/steps.rs"]
mod steps;
#[path = "cases/support.rs"]
mod support;
#[path = "cases/ui_a.rs"]
mod ui_a;
#[path = "cases/ui_b.rs"]
mod ui_b;
#[path = "cases/ui_c.rs"]
mod ui_c;
#[path = "cases/views.rs"]
mod views;
#[path = "cases/widgets.rs"]
mod widgets;
#[path = "cases/touch.rs"]
mod touch;

fn main() {
    let mut cases: Vec<(&str, fn())> = Vec::new();
    cases.extend_from_slice(small::CASES);
    cases.extend_from_slice(ui_a::CASES);
    cases.extend_from_slice(ui_b::CASES);
    cases.extend_from_slice(ui_c::CASES);
    cases.extend_from_slice(nodes::CASES);
    cases.extend_from_slice(views::CASES);
    cases.extend_from_slice(styling::CASES);
    cases.extend_from_slice(layout::CASES);
    cases.extend_from_slice(a11y::CASES);
    cases.extend_from_slice(bench::CASES);
    cases.extend_from_slice(widgets::CASES);
    cases.extend_from_slice(touch::CASES);
    cases.extend_from_slice(edit_menu::CASES);
    cases.extend_from_slice(modal_motion::CASES);
    cases.extend_from_slice(gesture::CASES);
    cases.extend_from_slice(bodies::CASES);
    run::run(&cases);
}
