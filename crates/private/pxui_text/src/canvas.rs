//! An unwrapped canvas line can zoom without shaping again. Cosmic's shape stores
//! advances in ems. Apply the requested size before each advance (before summing,
//! so quarter-pixel ties agree with a fresh layout), and raster at the real ppem.
use super::*;

impl Text {
    /// Paint one left-to-right run. Return None for the ordinary layout path, including
    /// decorations, multiple bidi spans and colours that split a glyph cluster.
    pub fn draw_canvas_line(
        &mut self,
        at: (f32, f32),
        scale: f32,
        style: &Style,
        text: &str,
        spans: &[TextSpan],
        paint: GlyphPaint,
        out: &mut Vec<Instance>,
        breaks: &mut Vec<Break>,
    ) -> Option<Metrics> {
        if style.wrap != Wrap::None
            || style.ellipsis != Ellipsis::None
            || style.tracking != 0.0
            || text.contains(['\n', '\r'])
            || !valid_spans(text, spans)
        {
            return None;
        }
        // Only changes of face belong in the shaping key. Colours and their alpha
        // come from the current draw, including when several draws share a line.
        let mut faces = [TextSpan::new(0, 0); TextSpans::MAX];
        let mut n = 0;
        for span in spans {
            if span.flags & !(TextSpan::COLOR | TextSpan::ITALIC | TextSpan::MONOSPACE) != 0 {
                return None;
            }
            let flags = span.flags & !TextSpan::COLOR;
            if flags != 0 || (span.weight != 0 && span.weight != style.weight) {
                faces[n] = TextSpan {
                    flags,
                    weight: span.weight,
                    ..TextSpan::new(span.start, span.end)
                };
                n += 1;
            }
        }
        let faces = &faces[..n];
        let unit = Style {
            size: 1.0,
            line_height: 0.0,
            ..*style
        };
        let key = content_key(&unit, 0.0, text, faces);
        self.layout_inner(key, text, &unit, 0.0, faces);
        let css = self.css_baseline(style);
        let entry = self.entries.get_mut(&key)?;
        let [line] = entry.buf.lines.as_slice() else {
            return None;
        };
        let [run] = line.shape_opt()?.spans.as_slice() else {
            return None;
        };
        if run.level.is_rtl() {
            return None;
        }
        let [layout] = line.layout_opt()?.as_slice() else {
            return None;
        };
        if self.owner != 0 {
            entry.view = self.owner;
        }
        let size = style.size;
        let h = if style.line_height > 0.0 {
            style.line_height
        } else {
            1.2 * size
        };
        let ascent = layout.max_ascent * size;
        let raw = (h - (ascent + layout.max_descent * size)) / 2.0 + ascent;
        let baseline = css.unwrap_or(raw);
        let snap = |p: f32| (p * scale).round() / scale;
        let ox = snap(at.0) * scale;
        let oy = (snap(at.1 + baseline) - raw + raw) * scale;
        let inverse =
            (scale.fract() == 0.0 && (scale as u64).is_power_of_two()).then(|| scale.recip());
        let mut colors = spans;
        let (mut x, mut y, mut w) = (0.0f32, 0.0f32, 0.0f32);
        let start = (out.len(), breaks.len());
        for word in &run.words {
            let mut width = 0.0;
            for glyph in &word.glyphs {
                while colors
                    .first()
                    .is_some_and(|s| s.end as usize <= glyph.start)
                {
                    colors = &colors[1..];
                }
                let mut color = None;
                if let Some(span) = colors.first().filter(|s| (s.start as usize) < glyph.end) {
                    if span.start as usize > glyph.start || (span.end as usize) < glyph.end {
                        out.truncate(start.0);
                        breaks.truncate(start.1);
                        return None;
                    }
                    if span.flags & TextSpan::COLOR != 0 {
                        color = Some(rgba(span.color));
                    }
                }
                let (px, x_bin) = glyph_x((x + size * glyph.x_offset).mul_add(scale, ox));
                let py = (y - size * glyph.y_offset).mul_add(scale, oy).round() as i32;
                let key = CacheKey {
                    font_id: glyph.font_id,
                    glyph_id: glyph.glyph_id,
                    font_size_bits: (size * scale).to_bits(),
                    x_bin,
                    y_bin: SubpixelBin::Zero,
                    font_weight: glyph.font_weight,
                    flags: glyph.cache_key_flags,
                };
                if let Some(item) = self.g.canvas_slot(key)
                    && let Some(g) =
                        self.g
                            .placed(item.slot, px, py, color, Some((item.uv, item.atlas_uv)))
                {
                    paint.push(g, scale, inverse, out, breaks);
                }
                let advance = glyph.width(size);
                x += advance;
                y += size * glyph.y_advance;
                width += advance;
            }
            w += width;
        }
        Some(Metrics {
            w,
            h,
            lines: 1,
            baseline,
        })
    }
}

// A canvas draws the same alphabet at the same scale across many different lines.
// Cache the atlas lookup and packed UV, independent of the line and its colours.
#[derive(Clone, Copy)]
pub(super) struct CanvasSlot {
    key: CacheKey,
    epoch: u64,
    slot: Slot,
    uv: Rect,
    atlas_uv: [u32; 2],
}

impl Glyphs {
    fn canvas_slot(&mut self, key: CacheKey) -> Option<CanvasSlot> {
        const COUNT: usize = 256;
        let index = (7 * key.glyph_id as usize + key.x_bin as usize) & (COUNT - 1);
        if self.canvas.is_empty() {
            self.canvas.resize(COUNT, None);
            // Reserve room for all four phases of the printable ASCII repertoire.
            self.slots.reserve(4 * 95);
        }
        if let Some(hit) = self.canvas[index]
            && hit.epoch == self.evictions
            && hit.key == key
        {
            return Some(hit);
        }
        let slot = self.slot(key)?;
        let uv = self.uv(&slot);
        let item = CanvasSlot {
            key,
            epoch: self.evictions,
            slot,
            uv,
            atlas_uv: packed_uv(uv),
        };
        self.canvas[index] = Some(item);
        Some(item)
    }
}

#[test]
fn canvas_slots_refresh_after_shelf_reuse() {
    let mut text = Text::new_sized(&[PRAGMASEVKA], (64, 32), (16, 16));
    let style = Style {
        size: 32.,
        ..Style::default()
    };
    let paint = GlyphPaint {
        clip: [0, 0, 500, 40],
        view: 0,
        color: [255; 4],
        opacity: 1.,
        growing: false,
    };
    let draw = |text: &mut Text, line: &str| {
        let mut out = Vec::new();
        text.draw_canvas_line(
            (0., 0.),
            1.,
            &style,
            line,
            &[],
            paint,
            &mut out,
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(out.len(), line.len());
        for _ in 0..FRAMES_IN_FLIGHT {
            text.end_frame();
        }
    };
    draw(&mut text, "A");
    let first = *text.g.slots.keys().next().unwrap();
    for line in ["EFHI", "KLMN", "TVXZ"] {
        draw(&mut text, line);
    }
    assert!(!text.g.slots.contains_key(&first));
    draw(&mut text, "A");
    assert!(
        text.g.slots.contains_key(&first),
        "a stale slot would sample another letter"
    );
}
