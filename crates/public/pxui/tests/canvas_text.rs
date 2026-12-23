use pxui::{FrameIn, Label, Node, Point, Rgba, TextSpan, Ui, UiDesc};
use std::{rc::Rc, time::Instant};

#[test]
fn canvas_code_pan_zoom_and_fade() {
    // 16 columns of 125 distinct source lines. Change the alpha even when
    // returning to a previous size, so caching the first ink cannot pass.
    mem_sys::set_peer(pxui::library_counter);
    let mut ui = Ui::new(&UiDesc::DEFAULT).unwrap();
    let lines = Rc::new(
        (0..2000)
            .map(|i| format!("let value_{i:04} = some_fn(item);"))
            .collect::<Vec<_>>(),
    );
    let input = FrameIn::new(1920., 1080.).scale(1.25);
    for (frame, (size, alpha)) in [
        (6.25, 255),
        (6.25, 255),
        (6.25, 255),
        (6.25, 64),
        (6.375, 77),
        (6.5, 95),
        (6.25, 33),
    ]
    .into_iter()
    .enumerate()
    {
        let before = ui.text_layout_count();
        let start = Instant::now();
        mem_sys::local_reset();
        let color = Rgba::rgba(40, 90, 150, alpha);
        ui.frame(&input, &mut |ui| {
            let node = ui.node("code", Node::DEFAULT.w_px(1920.).h_px(1080.));
            let lines = lines.clone();
            ui.canvas(&node, move |p, _| {
                let spans = [
                    TextSpan::new(0, 3).weight(700).color(color),
                    TextSpan::new(3, 17).color(Rgba::rgba(120, 45, 50, alpha)),
                    TextSpan::new(17, 31).color(color),
                ];
                for (i, line) in lines.iter().enumerate() {
                    let at = Point::new(
                        (i / 125) as f32 * 120. + frame as f32 * 0.8,
                        (i % 125) as f32 * 8. + frame as f32 * 0.3,
                    );
                    p.text_spans(at, Label::MONO.size(size), 0.0, line, &spans)
                        .unwrap();
                }
            });
        })
        .unwrap();
        let elapsed = start.elapsed();
        let count = mem_sys::local_alloc_count();
        let layouts = ui.text_layout_count() - before;
        if frame > 0 {
            assert_eq!(layouts, 0, "frame {frame} reshaped the code");
            assert_eq!(count, 0, "frame {frame} allocated");
        }
        let mut glyphs = 0;
        let mut highlighted = 0;
        for glyph in ui.layers().flat_map(|l| l.instances.iter()) {
            assert_eq!(glyph.color[3], alpha);
            highlighted += usize::from(glyph.color == [40, 90, 150, alpha]);
            glyphs += 1;
        }
        assert_eq!(glyphs, 2000 * 28);
        assert_eq!(highlighted, 2000 * 17);
        eprintln!(
            "canvas frame {frame}: {elapsed:?}, {count} allocs, {layouts} layouts, {glyphs} glyphs"
        );
    }
}

#[test]
fn canvas_fractional_masks_match_full_layout() {
    let mut ui = Ui::new(&UiDesc::DEFAULT).unwrap();
    let text = "let café = some_fn(item);";
    for scale in [1.0, 1.25, 2.0] {
        for size in [4.125, 6.25, 9.37, 16.75, 23.875] {
            for height in [0.0, size * 1.35] {
                ui.frame(&FrameIn::new(700., 120.).scale(scale), &mut |ui| {
                    let node = ui.node("code", Node::DEFAULT.w_px(700.).h_px(120.));
                    ui.canvas(&node, move |p, _| {
                        let spans = [
                            TextSpan::new(0, 3)
                                .weight(700)
                                .color(Rgba::rgba(30, 60, 90, 127)),
                            TextSpan::new(4, 9).color(Rgba::rgba(90, 60, 30, 55)),
                        ];
                        let label = Label::BODY.size(size).line_height(height);
                        let at = Point::new(17.37, 13.23);
                        let a = p.text_spans(at, label, 0., text, &spans).unwrap();
                        // A bounded line forces the general layout, with room for all the glyphs.
                        let b = p.text_spans(at, label, 600., text, &spans).unwrap();
                        assert_eq!(a, b);
                    });
                })
                .unwrap();
                let glyphs: Vec<_> = ui.layers().flat_map(|l| l.instances.iter()).collect();
                assert!(!glyphs.is_empty());
                let (canvas, full) = glyphs.split_at(glyphs.len() / 2);
                assert_eq!(canvas.len(), full.len());
                for (a, b) in canvas.iter().zip(full) {
                    assert_eq!(a, b, "{size} pt at {scale}x");
                    for p in a.rect {
                        assert!((p * scale - (p * scale).round()).abs() < 0.0001);
                    }
                }
            }
        }
    }
}
