# The weight of text

Text has the stem weight that macOS gives it, on every platform. CoreText's font smoothing is grey-scale: it
adds no colour fringes, but makes stems heavier than their outlines, and those of light ink heavier still.
Without it our glyphs equal CoreText's unsmoothed ones (ink within 2 %), which look thin beside macOS.

## The model

Measured on macOS 27 with CoreText itself: Source Sans 3 at 12 to 64 points in the weights 300, 400, 600 and
650, Pragmasevka at 12 to 15 points, at the scales 1, 1.65 and 2, in ten greys on black and on white.

- Each side of a stem grows by `0.0062 × ppem` pixels, at most 0.33. Upright edges grow to both sides. Level
  edges grow upwards only, so a baseline keeps its pixel edge. The mask in the atlas has this growth
  (`raster.rs`); an entry is at most one pixel wider and one higher.
- The ink's own luminance adds more, in CoreText in four steps, `round(4 × linear luminance)`; the ground behind it does not
  matter. CoreText grows the outline by a further `0.0025 × ppem` pixels per step, within the same 0.33. One
  mask serves all colours, and retained glyphs are recoloured in place, so the painters bend the coverage
  instead: `c + k·c·(1 − c)`, with `k = 0.06 × ppem × linear luminance`, at most `6 × (0.33 − 0.0062 × ppem)` and 1.
  `Instance::light_extra` packs both numbers; ui.vert, ui.metal and cpu.rs do the same sum.

Over 168 lines the mean difference from CoreText's coverage falls from 0.151 to 0.042 for dark ink (as small as
between two unsmoothed rasters) and from 0.236 to 0.076 for light ink. A line has CoreText's ink within 1 % when dark
and 3 % when light, a single light letter within 5 %; the edges of light ink are a little softer than CoreText's.

Advances, line breaks, carets and selections come from the shaped outlines and do not change. Colour glyphs and
glyphs with `PIXEL_FONT` get no growth.

## The setting

`ui.text_service().set_weight(w)` (`pxui_text_weight`) scales all of it: 1 is macOS and the default, 0 the bare
outline.
