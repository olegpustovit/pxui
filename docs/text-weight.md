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
- The ink's own luminance adds more, in CoreText in four steps, `round(4 × linear luminance)`; the ground behind it
  does not matter. CoreText grows the outline by a further `0.0025 × ppem` pixels per step, within the same 0.33. One
  mask serves all colours, and retained glyphs are recoloured in place, so the painters bend the coverage
  instead: `c + k·c·(1 − c)`, with `k = 0.06 × ppem × linear luminance`, at most `6 × (0.33 − 0.0062 × ppem)` and 1.
  `Instance::light_extra` packs both numbers; ui.vert, ui.metal and cpu.rs do the same sum.

Over 168 lines the mean difference from CoreText's coverage falls from 0.151 to 0.042 for dark ink (as small as
between two unsmoothed rasters) and from 0.236 to 0.076 for light ink. A line has CoreText's ink within 1 % when dark
and 3 % when light, a single light letter within 5 %; the edges of light ink are a little softer than CoreText's.

Advances, line breaks, carets and selections come from the shaped outlines and do not change. Colour glyphs and
glyphs with `PIXEL_FONT` get no growth.

## It stays

There is nothing for an app to switch on, and no setting: this is how PXUI draws text. The owner requires it as the default on
all platforms.

PXUI had it before. CoreText drew the text from 15 November 2026, and 583d8de9 (23 November) gave our own raster the same stems on every
platform. 7e9338aa (9 December, "Render grayscale text without stem darkening") took that out by mistake, together with the rule in
AGENTS.md, and every app that pinned a later PXUI got thin text. It came back on 23 December, measured anew and with the extra weight
of light ink. So it is neither a leftover nor an experiment, and grey-scale smoothing without it is a fault.

Two tests compare the summed coverage with CoreText's recorded one: `text_has_the_ink_that_coretext_gives_it` in `pxui` (a line of
Inter and Pragmasevka from 12 to 64 pixels an em, black and white) and `gpu_grayscale_glyph_coverage` in `pxui_core` (a letter as the
graphics card draws it). `gpu_light_text_does_not_jump_while_its_colour_fades` in `pxui_render` holds the processor and the graphics
card to one sum, without a jump in a fade. The bare outline can still be drawn inside `pxui_text`, for these tests only.

Chromium and other text that PXUI does not draw have settings of their own.
