//! `PXUI_BENCH=1 RAYS_SLOW=1 cargo t [--release] -p pxui_core pxui_bench`: the engine's frame costs, min and
//! median of 7 rounds, with the per-phase breakdown (`Ui::phase_times`), for the kit baseline, ten
//! 50-widget views and the 2,054-node layout stress tree (docs/pxui-baseline.md). Off by default.
//! `PXUI_PROFILE=<case>` loops that case 8 s first: `sample <pid> 5 -file out.txt` while it runs.
//! The phase clocks cost about 0.15 us a frame; `PXUI_NO_TIMING=1` measures without them.
use crate::layout::{big_frame, stress, stress_popup};
use crate::support::*;
use pxui_core::ui::*;
use pxui_core::text::Style;
use std::cell::Cell;

const ROUNDS: usize = 7;

/// `ROUNDS` rounds of `n` frames (after 10 warm-up): prints min / median us per frame, the median
/// round's phases in us, and ns per node over `nodes()` (the frame's nodes; 0 skips it).
fn bench(name: &str, ui: &mut Ui, n: u32, frame: &mut dyn FnMut(&mut Ui, u64), nodes: usize) {
    ui.set_timing(std::env::var_os("PXUI_NO_TIMING").is_none());
    let mut tick = 1_000u64;
    for _ in 0..10 {
        tick += 1;
        frame(ui, tick);
    }
    // PXUI_PROFILE=<part of a name>: run that case for 8 s first, for `sample <pid>` to attach
    if std::env::var("PXUI_PROFILE").is_ok_and(|p| name.contains(p.as_str())) {
        let start = std::time::Instant::now();
        while start.elapsed().as_secs() < 8 {
            tick += 1;
            frame(ui, tick);
        }
    }
    let mut rounds: Vec<(f64, [f64; PHASES])> = Vec::new();
    let mut allocs = 0;
    mem_sys::local_reset();
    let layouts = ui.text_layout_count().unwrap_or(0);
    for _ in 0..ROUNDS {
        let (mut total, mut phases) = (0u128, [0u128; PHASES]);
        let before = mem_sys::local_alloc_count();
        for _ in 0..n {
            tick += 1;
            let start = std::time::Instant::now();
            frame(ui, tick);
            total += start.elapsed().as_nanos();
            for (p, d) in phases.iter_mut().zip(ui.phase_times()) {
                *p += d.as_nanos();
            }
        }
        allocs += mem_sys::local_alloc_count() - before;
        rounds.push((total as f64 / n as f64 / 1e3, phases.map(|p| p as f64 / n as f64 / 1e3)));
    }
    rounds.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (min, (median, phases)) = (rounds[0].0, rounds[ROUNDS / 2]);
    let per_node = if nodes > 0 { format!(" ({:.0} / {:.0} ns per node of {nodes})", min * 1e3 / nodes as f64, median * 1e3 / nodes as f64) } else { String::new() };
    let breakdown: Vec<String> = PHASE_NAMES.iter().zip(phases).map(|(name, us)| format!("{name} {us:.1}")).collect();
    let shaped = ui.text_layout_count().unwrap_or(0) - layouts;
    eprintln!("PXUI_BENCH {name}: min {min:.1} us, median {median:.1} us{per_node}; {}; {allocs} allocations; {shaped} layouts", breakdown.join(", "));
}

pub fn pxui_bench() {
    if std::env::var_os("PXUI_BENCH").is_none() {
        return;
    }
    eprintln!("PXUI_BENCH sizes: Node {} B, Look {} B, Instance {} B", size_of::<Node>(), size_of::<Look>(), size_of::<pxui_core::draw::Instance>());
    if std::env::var("PXUI_BENCH").as_deref() == Ok("dense") {
        dense_grid();
        return;
    }
    // the kit baseline (`window_pxui_baseline`)
    let mut ui = new_ui(Some(11));
    let t = Cell::new(0.0);
    let step = |ui: &mut Ui, f: &mut dyn FnMut(&mut Ui)| {
        t.set(t.get() + 1.0 / 60.0);
        ui.frame(&frame_at(vec![], 2.0, t.get(), vec![]), f);
    };
    bench("kit baseline", &mut ui, 200, &mut |ui, _| step(ui, &mut |ui| {
        ui.panel("panel", &pxui_core::ui::Overlay::DEFAULT.name("panel"), &mut |ui| {
            ui.label("PXUI", pxui_core::ui::Label::DEFAULT);
            ui.toggle("Animate", true);
            ui.text_field("Caption", "Functional UI");
            ui.button("Quit");
        });
    }), 0);
    ui.destroy();

    // ten views of 50 kit widgets (`window_pxui_view_costs`)
    const NAMES: [&str; 10] = ["v0", "v1", "v2", "v3", "v4", "v5", "v6", "v7", "v8", "v9"];
    let mut ui = new_ui(None);
    let cases = [("500 widgets, all kept", 0u64, false), ("500 widgets, one view rebuilt", 1, false), ("500 widgets, all rebuilt", 10, false), ("500 widgets, one view rebuilt, a11y on", 1, true)];
    for (name, bump, a11y) in cases {
        ui.set_a11y(a11y);
        bench(name, &mut ui, 100, &mut |ui, tick| step(ui, &mut |ui| {
            for (v, label) in NAMES.iter().enumerate() {
                let rev = if (v as u64) < bump { tick } else { 1 };
                ui.view(label, rev, Size::Px(300.0), Size::Px(25.0 * 24.0), &mut |ui| {
                    for w in 0..25 {
                        ui.label("LABEL", pxui_core::ui::Label::DEFAULT);
                        ui.button(if w % 2 == 0 { "Even" } else { "Odd" });
                    }
                });
            }
        }), 0);
    }
    ui.destroy();

    // the 2,054-node layout stress tree (`layout_stress_zero_alloc`), right to left, 1x
    let mut ui = new_ui(None);
    ui.set_dir(Direction::Rtl);
    let stress_step = |ui: &mut Ui, f: &mut dyn FnMut(&mut Ui)| {
        t.set(t.get() + 1.0 / 60.0);
        ui.frame(&big_frame(t.get()), f);
    };
    bench("stress, full rebuild", &mut ui, 20, &mut |ui, tick| stress_step(ui, &mut |ui| {
        ui.view("stress", tick, Size::Px(2400.0), Size::Px(2400.0), &mut |ui| stress(ui, 100));
        stress_popup(ui);
    }), 2054);
    bench("stress, cached", &mut ui, 100, &mut |ui, _| stress_step(ui, &mut |ui| {
        ui.view("stress", 1, Size::Px(2400.0), Size::Px(2400.0), &mut |ui| stress(ui, 100));
        stress_popup(ui);
    }), 0);
    bench("stress cached + one 90-node view rebuilt", &mut ui, 100, &mut |ui, tick| stress_step(ui, &mut |ui| {
        ui.view("stress", 1, Size::Px(2400.0), Size::Px(2300.0), &mut |ui| stress(ui, 100));
        ui.view("small", tick, Size::Px(2400.0), Size::Px(100.0), &mut |ui| stress(ui, 2));
        stress_popup(ui);
    }), 0);
    ui.destroy();
}

fn dense_grid() {
    let labels: Vec<_> = (0..10_000).map(|i| format!("{i:04}")).collect();
    for (name, with_text, distinct) in [
        ("dense shapes", false, false),
        ("dense repeated labels", true, false),
        ("dense distinct labels", true, true),
    ] {
        let mut ui = new_ui(None);
        let mut frame = frame_at(vec![], 2.0, 0.0, vec![]);
        frame.input.size = (1200, 800);
        frame.input.pointer = (-100.0, -100.0);
        let text_style = pxui_core::ui::Label::DEFAULT.size(5.0).line_height(7.0)
            .w(Size::Px(12.0)).h_px(8.0).pad(0.0).align(pxui_types::text::TextAlign::Center);
        let nodes = 10_000 * if with_text { 2 } else { 1 };
        bench(name, &mut ui, 8, &mut |ui, tick| {
            frame.input.t = tick as f64 / 60.0;
            ui.frame(&frame, &mut |ui| {
                for (i, label) in labels.iter().enumerate() {
                    let x = (i % 100 * 12) as f32;
                    let y = (i / 100 * 8) as f32;
                    let color = pxui_core::geom::Rgba::rgb(40 + ((i as u64 + tick) % 12) as u8 * 8, 95, 140);
                    let b = ui.node_keyed(pxui_types::ui::int_key(17, i as i64), Node::DEFAULT.w(Size::Px(12.0))
                        .h(Size::Px(8.0)).at(x, y).look(Look::NONE.fill(color)));
                    if with_text {
                        ui.within(&b, &mut |ui| {
                            ui.label(if distinct { label } else { "8888" }, text_style);
                        });
                    }
                }
            });
            ui.drawn(0);
        }, nodes);
        ui.destroy();
    }
}

fn cpu_phase_clock_counts_settling_and_rejects_failed_or_regressing_reads() {
    thread_local! { static CLOCK: Cell<u64> = const { Cell::new(0) }; }
    fn clock() -> Option<u64> {
        CLOCK.with(|value| {
            let now = value.get();
            value.set(now + 100);
            Some(now)
        })
    }
    let mut ui = new_ui(None);
    let frame = frame_at(vec![], 1.0, 0.0, vec![]);
    assert_eq!(ui.phase_counts(), None);
    ui.set_phase_counter(Some(clock));
    let mut calls = 0;
    ui.frame(&frame, &mut |ui| {
        calls += 1;
        CLOCK.with(|value| value.set(value.get() + 1000));
        let col=ui.node("col".into(),Node::DEFAULT.w(Size::Px(200.0)).h(Size::Px(200.0)));
        ui.within(&col,&mut |ui| {
            ui.view("outer",1,Size::Grow,Size::Grow,&mut |ui| {
                ui.view("inner",1,Size::Grow,Size::Grow,&mut |ui| {
                    ui.grid_list("cells",10,50.0,20.0,&mut |ui,_| {
                        ui.node("cell".into(),Node::DEFAULT.w(Size::Grow).h(Size::Grow));
                    });
                });
            });
        });
    });
    assert!(calls > 1, "exercise settling passes");
    assert_eq!(
        ui.phase_counts(),
        Some([
            100 * calls,
            1100 * calls,
            100 * calls,
            100 * calls,
            100 * calls,
            100 * calls,
            100 * calls
        ])
    );
    for _ in 0..8 {
        ui.frame(&frame, &mut |_| {});
    }
    mem_sys::local_reset();
    ui.frame(&frame, &mut |_| {});
    assert_eq!(
        ui.phase_counts(),
        Some([100; 7]),
        "reset at each outer frame"
    );
    assert_eq!(mem_sys::local_alloc_count(), 0);
    for bad in [None, Some(0)] {
        CLOCK.with(|value| value.set(0));
        fn bad_clock() -> Option<u64> {
            CLOCK.with(|value| {
                let before = value.replace(1);
                (before == 0).then_some(100)
            })
        }
        fn regressing_clock() -> Option<u64> {
            CLOCK.with(|value| Some(100 - value.replace(1)))
        }
        ui.set_phase_counter(Some(if bad.is_none() {
            bad_clock
        } else {
            regressing_clock
        }));
        ui.frame(&frame, &mut |_| {});
        assert_eq!(ui.phase_counts(), None);
    }
    ui.set_phase_counter(None);
    ui.frame(&frame, &mut |_| {});
    assert_eq!(ui.phase_counts(), None);
    ui.destroy();
}

fn cached_glyph_paint_keeps_instance_bytes_without_warm_allocations() {
    let mut ui = new_ui(None);
    #[cfg(target_os = "macos")]
    ui.set_phase_counter(Some(|| mem_sys::profile::thread_cpu_time_ns().ok()));
    let mut frame = frame_at(vec![], 2.0, 0.0, vec![]);
    frame.input.size = (1000, 1400);
    let mut expected = Vec::new();
    let mut paint_ns = 0;
    for tick in 0..24 {
        frame.input.t = tick as f64 / 60.0;
        mem_sys::local_reset();
        ui.frame(&frame, &mut |ui| {
            let node = ui.node("text".into(), Node::DEFAULT.w(Size::Px(1000.0)).h(Size::Px(1400.0)));
            ui.canvas(&node, |paint, _| {
                for row in 0..100 {
                    paint.text_styled((3.0, row as f32 * 14.0), &Style { size: 11.0, ..Style::default() }, 0.0, None,
                        "Cached glyphs ABCDEFG 0123456789");
                }
            });
        });
        if tick == 3 { expected.clone_from(&ui.output().draw[0].instances); }
        if tick >= 4 {
            assert_eq!(mem_sys::local_alloc_count(), 0);
            assert_eq!(ui.output().draw[0].instances, expected);
            assert!(expected.len() > 2500, "exercise a full page of glyph instances");
            if let Some(phases) = ui.phase_counts() { paint_ns += phases[4]; }
        }
    }
    #[cfg(target_os = "macos")]
    println!("cached glyph paint: rows=100 samples=20 mean_paint_cpu_us={:.2}", paint_ns as f64 / 20_000.0);
    std::hint::black_box(paint_ns);
    ui.destroy();
}

fn covered_glyph_damage_preserves_instances_and_uploads() {
    let mut ui = new_ui(None);
    #[cfg(target_os = "macos")]
    ui.set_phase_counter(Some(|| mem_sys::profile::thread_cpu_time_ns().ok()));
    let mut frame = frame_at(vec![], 2.0, 0.0, vec![]);
    frame.input.size = (1000, 1400);
    let mut expected = [Vec::new(), Vec::new()];
    let mut paint_ns = 0;
    for tick in 0..32 {
        let variant = tick % 2;
        frame.input.t = tick as f64 / 60.0;
        mem_sys::local_reset();
        ui.frame(&frame, &mut |ui| {
            ui.view("page", tick as u64, Size::Px(1000.0), Size::Px(1400.0), &mut |ui| {
                let fill = pxui_core::geom::Rgba::rgb(20 + variant as u8, 20, 20);
                let node = ui.node("text".into(), Node::DEFAULT.w(Size::Px(1000.0)).h(Size::Px(1400.0)).look(Look::NONE.fill(fill)));
                ui.canvas(&node, move |paint, _| {
                    for row in 0..100 {
                        paint.text_styled((3.0 + variant as f32, row as f32 * 14.0), &Style { size: 11.0, ..Style::default() }, 0.0, None,
                            "Cached glyphs ABCDEFG 0123456789");
                    }
                });
            });
        });
        if tick == 2 || tick == 3 { expected[variant].clone_from(&ui.output().draw[0].instances); }
        if tick >= 4 {
            assert_eq!(mem_sys::local_alloc_count(), 0);
            assert_eq!(ui.output().draw[0].instances, expected[variant]);
            assert_eq!(ui.output().damage.bounds(), Some(Rect::new(0.0, 0.0, 1000.0, 1400.0)));
            let layer = &ui.output().draw[0];
            assert_eq!(layer.dirty.as_slice(), &[(0, layer.instances.len() as u32)]);
            if let Some(phases) = ui.phase_counts() { paint_ns += phases[4]; }
        }
        ui.drawn(0);
    }
    #[cfg(target_os = "macos")]
    println!("covered glyph damage: rows=100 samples=28 mean_paint_cpu_us={:.2}", paint_ns as f64 / 28_000.0);
    std::hint::black_box(paint_ns);
    ui.destroy();
}

fn growing_wrapped_view_reserves_paint_storage() {
    let mut ui = new_ui(None);
    let mut frame = frame_at(vec![], 1.0, 0.0, vec![]);
    frame.input.size = (600, 300);
    let text = "a".repeat(1800);
    let style = Style { line_height: 18.0, wrap: pxui_core::text::Wrap::Word, ..Style::default() };
    let mut capacity = 0;
    for (tick, len) in [40, 60, 300, 400, 900, 1800].into_iter().enumerate() {
        frame.input.t = tick as f64 / 60.0;
        ui.frame(&frame, &mut |ui| {
            ui.view_of("transcript", &(tick as u64), &mut |ui| {
                let label = ui.node("reply".into(), Node::DEFAULT.w(Size::Px(580.0)).h(Size::Fit));
                assert!(ui.text_line_box(&label, &text[..len], &style, &[]));
            });
        });
        let layer = &ui.output().draw[0];
        assert_eq!(layer.instances.iter().filter(|i| i.kind == pxui_core::draw::kind::MASK).count(), len);
        if len <= 60 { assert_eq!(layer.stream_spare, 0); }
        if len == 400 {
            assert!(layer.stream_spare > 0);
            capacity = layer.instances.capacity();
        }
        if len > 400 { assert_eq!(layer.instances.capacity(), capacity); }
    }
    ui.destroy();
}

fn growing_measured_row_paints_its_settled_glyphs() {
    let mut ui = new_ui(None);
    let mut frame = frame_at(vec![], 2.0, 0.0, vec![]);
    frame.input.size = (1000, 1400);
    let text = "a".repeat(2000);
    let mut previous = Vec::new();
    let mut rail_builds = 0;
    for tick in 0..10 {
        let variant = tick % 2;
        let len = 1500 + variant * 500;
        frame.input.t = tick as f64 / 60.0;
        let mut builds = 0;
        mem_sys::local_reset();
        ui.frame(&frame, &mut |ui| {
            builds += 1;
            ui.view("rail", 0, Size::Px(30.0), Size::Px(24.0), &mut |ui| {
                rail_builds += 1;
                ui.node("marker".into(), Node::DEFAULT.w(Size::Px(16.0)).h(Size::Px(16.0))
                    .look(Look::NONE.fill(pxui_core::geom::Rgba::rgb(20, 20, 20))));
            });
            let pane = ui.node("pane".into(), Node::column().w(Size::Grow).h(Size::Px(1000.0)));
            let parent = ui.enter(&pane);
            ui.list_measured("transcript", 1, 24.0, &mut |ui, _| {
                ui.node("offset".into(), Node::DEFAULT.h(Size::Px(36.0 + variant as f32 * 4.0)));
                let label = ui.node("reply".into(), Node::DEFAULT.w(Size::Px(880.0)).h(Size::Fit));
                let style = Style { line_height: 18.0, wrap: pxui_core::text::Wrap::Word, ..Style::default() };
                assert!(ui.text_line_box(&label, &text[..len], &style, &[]));
            });
            ui.leave(parent);
            ui.node("marker-after-text".into(), Node::DEFAULT.at(900.0 + variant as f32 * 8.0, 1200.0).w(Size::Px(4.0)).h(Size::Px(4.0))
                .look(Look::NONE.fill(pxui_core::geom::Rgba::rgb(20, 20, 20))));
        });
        if tick >= 4 {
            assert_eq!(mem_sys::local_alloc_count(), 0);
            assert!(builds > 1, "the growing row should settle within the frame");
        }
        let out = ui.output();
        let glyphs: Vec<_> = out.draw[0].instances.iter().filter(|i| i.kind == pxui_core::draw::kind::MASK)
            .map(|i| pxui_core::geom::Rect::new(i.rect[0], i.rect[1], i.rect[2] - i.rect[0], i.rect[3] - i.rect[1])).collect();
        assert_eq!(glyphs.len(), len);
        for glyph in previous.iter().chain(&glyphs) {
            assert!(out.damage.covers(*glyph), "missed glyph {glyph:?}");
        }
        if tick > 0 {
            for x in [900.0, 908.0] {
                assert!(out.damage.covers(Rect::new(x, 1200.0, 4.0, 4.0)), "missed marker outside the text clip");
            }
        }
        previous = glyphs;
        ui.drawn(0);
    }
    assert_eq!(rail_builds, 1);
    ui.destroy();
}

pub const CASES: &[(&str, fn())] = &[
    ("growing_wrapped_view_reserves_paint_storage", growing_wrapped_view_reserves_paint_storage),
    ("growing_measured_row_paints_its_settled_glyphs", growing_measured_row_paints_its_settled_glyphs),
    ("covered_glyph_damage_preserves_instances_and_uploads", covered_glyph_damage_preserves_instances_and_uploads),
    ("pxui_bench", pxui_bench),
    ("cpu_phase_clock_counts_settling_and_rejects_failed_or_regressing_reads",cpu_phase_clock_counts_settling_and_rejects_failed_or_regressing_reads),
    ("cached_glyph_paint_keeps_instance_bytes_without_warm_allocations", cached_glyph_paint_keeps_instance_bytes_without_warm_allocations),
];
