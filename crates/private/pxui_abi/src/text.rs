//! Read the leading TextStyle size before copying: one size, a shorter record is refused.
//! Reject unknown features/ellipsis, invalid UTF-8 span boundaries, unordered/overlapping/empty
//! ranges and invalid flags/lengths before mutation. Validate packet count before records; read
//! only active records and flagged colours. UI system-
//! font discovery must precede the first frame; standalone enabling invalidates old layouts once
//! and repeated enabling is idempotent.
//!
use pxui_text::{Align, AtlasKind, Ellipsis, Style, Text, Wrap};
use crate::state::{PxuiUi, engine};
use crate::PXUI_ERR_ARGUMENT;
use pxui_types::{ffi::PxuiTextStyle as TextStyle, text as T, Str, TextGlyph, TextMetrics, TextSpans};

unsafe fn bytes<'a>(value: Str) -> Option<&'a [u8]> {
    if value.len == 0 { return Some(&[]); }
    if value.ptr.is_null() { return None; }
    Some(unsafe { std::slice::from_raw_parts(value.ptr, value.len) })
}

/// A font's bytes: refused when longer than `MAX_FONT_BYTES`, before any read of the caller's memory.
unsafe fn font_slice<'a>(value: Str) -> Option<&'a [u8]> {
    if value.len > pxui_text::MAX_FONT_BYTES { return None; }
    unsafe { bytes(value) }
}

/// Text to measure or shape: every shaper, text-service and spans entry takes its text here, editor text (`state::checked_text`): over
/// `MAX_TEXT_BYTES` is refused (`PXUI_ERR_ARGUMENT`) before any read.
unsafe fn utf8<'a>(value: Str) -> Option<&'a str> { unsafe { crate::state::checked_text(value) } }

pub(crate) fn style(value: TextStyle) -> Option<Style> {
    if value.size < core::mem::size_of::<TextStyle>() as u32 || value.features & !TextStyle::FEATURES_ALL != 0
        || value.italic > 1
        || !value.size_points.is_finite() || value.size_points <= 0.0
        || !value.line_height.is_finite() || !value.tracking.is_finite()
    { return None; }
    Some(Style {
        font: value.font,
        size: value.size_points,
        weight: value.weight,
        italic: value.italic != 0,
        line_height: value.line_height,
        wrap: match crate::ui::wrap_of(value.wrap)? { T::Wrap::None => Wrap::None, T::Wrap::Word => Wrap::Word, T::Wrap::Glyph => Wrap::Glyph, T::Wrap::WordSpaces => Wrap::WordSpaces },
        align: match crate::ui::align_of(value.align)? { T::TextAlign::Start => Align::Left, T::TextAlign::Center => Align::Center, T::TextAlign::End => Align::Right },
        max_lines: value.max_lines,
        ellipsis: match crate::ui::ellipsis_of(value.ellipsis)? { T::Ellipsis::None=>Ellipsis::None, T::Ellipsis::End=>Ellipsis::End, T::Ellipsis::Middle=>Ellipsis::Middle, T::Ellipsis::Head=>Ellipsis::Head },
        tracking: value.tracking,
        features: value.features,
    })
}

pub(crate) unsafe fn read_style(value:*const TextStyle)->Option<Style> {
    if value.is_null() { return None; }
    style(read_desc!(value,TextStyle)?)
}

/// The spans a call borrows from the caller's record, read where they lie (no copy): the record's `size` covers `TextSpans`, at most
/// `TextSpans::MAX` of them, a dense stride (the span size), an aligned pointer when there are any, every flag in range; none for a null
/// record or any of those failing. The slice lives as long as the caller keeps the record, which is the call.
pub(crate) unsafe fn span_packet<'a>(value:*const TextSpans) -> Option<&'a [pxui_types::TextSpan]> {
    if value.is_null() { return None; }
    let record = read_desc!(value, TextSpans)?;
    let spans = record.spans;
    if spans.len > TextSpans::MAX || !spans.is_valid() || spans.stride != core::mem::size_of::<pxui_types::TextSpan>() { return None; }
    let spans = unsafe { spans.as_slice() }?;
    let known = pxui_types::TextSpan::KNOWN_FLAGS;
    spans.iter().all(|span| span.flags & !known == 0).then_some(spans)
}

unsafe fn measure_spans(text:&mut Text,key:u64,value:Str,style_:*const TextStyle,max_width:f32,spans:*const TextSpans,out:*mut TextMetrics)->i32 {
    if style_.is_null() || !metrics_out(out) || !max_width.is_finite() { return PXUI_ERR_ARGUMENT; }
    let (Some(value),Some(style),Some(spans))=(unsafe { utf8(value) },unsafe { read_style(style_) },unsafe { span_packet(spans) }) else { return PXUI_ERR_ARGUMENT };
    let key=if key==0 {pxui_text::content_key(&style,max_width,value,spans)} else {key};
    let Some(value)=text.layout_spans(key,value,&style,max_width,spans) else { return PXUI_ERR_ARGUMENT };
    unsafe { out.write(metrics(value)); }
    0
}

// The size of `value` in `style` laid out in `max_width` (0: unbounded) by the shaper's own text service; `spans` is null for none.
export!(object pub unsafe fn pxui_shaper_measure(shaper:*mut PxuiShaper,key:u64,value:Str,style_:*const TextStyle,max_width:f32,spans:*const TextSpans,out:*mut TextMetrics)->i32 {
    let Some(shaper)=(unsafe { shaper.as_mut() }) else { return PXUI_ERR_ARGUMENT };
    if spans.is_null() { unsafe { measure(&mut shaper.text,key,value,style_,max_width,out) } } else { unsafe { measure_spans(&mut shaper.text,key,value,style_,max_width,spans,out) } }
});

pub(crate) unsafe fn text_width_spans(ui:*mut PxuiUi,key:u64,value:Str,style_:*const TextStyle,max_width:f32,spans:*const TextSpans,out:*mut TextMetrics)->i32 { if let Some(code) = unsafe { entered(ui) } { return code; }
    let Some(engine)=(unsafe { engine(ui) }) else { return PXUI_ERR_ARGUMENT };
    unsafe { measure_spans(engine.text_mut(),key,value,style_,max_width,spans,out) }
}

pub(crate) unsafe fn ui_text_spans(ui:*mut PxuiUi,box_:*const crate::PxuiBox,value:Str,style_:*const TextStyle,spans:*const TextSpans,color:Option<pxui_types::theme::ColorToken>)->i32 { if let Some(code) = unsafe { entered(ui) } { return code; }
    let Some(state)=(unsafe { crate::state::get(ui) }) else { return PXUI_ERR_ARGUMENT };
    if !state.shared().in_frame || box_.is_null() || style_.is_null() { return unsafe { crate::fail(ui,"text spans need a frame, a node and a style") }; }
    let Some(box_)=(unsafe { crate::state::core_box_of(ui, *box_) }) else { return unsafe { crate::state::fail_code(ui,"stale text box",crate::PXUI_ERR_STALE) } };
    let (Some(value),Some(style),Some(spans))=(unsafe { crate::state::checked(value) },unsafe { read_style(style_) },unsafe { span_packet(spans) }) else { return unsafe { crate::fail(ui,"invalid text spans") } };
    let engine = unsafe { &mut *state.engine };
    if !engine.text_spans(&box_,value,&style,spans) { return unsafe { crate::fail(ui,"invalid text span ranges or node") }; }
    if engine.client_minor >= 46 && let Some(token) = color { engine.node_mut(&box_).look.text = engine.color(token.0); }
    0
}

pub(crate) unsafe fn ui_text_line_box(ui:*mut PxuiUi,box_:*const crate::PxuiBox,value:Str,style_:*const TextStyle,spans:*const TextSpans)->i32 { if let Some(code) = unsafe { entered(ui) } { return code; }
    let Some(state)=(unsafe { crate::state::get(ui) }) else { return PXUI_ERR_ARGUMENT };
    if !state.shared().in_frame || box_.is_null() || style_.is_null() { return unsafe { crate::fail(ui,"line-box text needs a frame, a node and a style") }; }
    unsafe { write_line_box(ui, state, box_, value, read_style(style_), spans) }
}

unsafe fn write_line_box(ui:*mut PxuiUi,state:&mut PxuiUi,box_:*const crate::PxuiBox,value:Str,style:Option<Style>,spans:*const TextSpans)->i32 {
    let Some(box_)=(unsafe { crate::state::core_box_of(ui, *box_) }) else { return unsafe { crate::state::fail_code(ui,"stale line-box text box",crate::PXUI_ERR_STALE) } };
    let (Some(value),Some(style),Some(spans))=(unsafe { crate::state::checked(value) },style,unsafe { span_packet(spans) }) else { return unsafe { crate::fail(ui,"invalid line-box text") } };
    if !unsafe { &mut *state.engine }.text_line_box(&box_, value, &style, spans) { return unsafe { crate::fail(ui,"invalid line-box font, height, spans or node") }; }
    0
}

/// A caller's metrics out record: not null and its `size` covers the record (the call writes it whole).
pub(crate) fn metrics_out(out: *mut TextMetrics) -> bool { !out.is_null() && unsafe { out.cast::<u32>().read_unaligned() } as usize >= core::mem::size_of::<TextMetrics>() }

pub(crate) fn metrics(value: pxui_text::Metrics) -> TextMetrics {
    TextMetrics { width: value.w, height: value.h, baseline: value.baseline, lines: value.lines, ..TextMetrics::default() }
}

/// A text shaper of its own, for text laid out off the `Ui` (on any thread): its own font system and no GPU atlas.
pub struct PxuiShaper { text: Text, last_prepared: Option<u64>, raster_glyphs: Vec<pxui_text::Glyph>, pub(crate) poisoned: bool }

/// Owned entirely by the library. Installation replaces its contents with retired UI storage.
pub struct PxuiPreparedText { prepared: Option<pxui_text::Prepared> }

export!(pub unsafe fn pxui_text_fork(ui:*mut PxuiUi)->*mut PxuiShaper {
    let Some(state)=(unsafe { crate::state::get(ui) }) else { return core::ptr::null_mut() };
    if state.shared().in_frame { return core::ptr::null_mut(); }
    let text=unsafe { &mut *state.engine }.text_mut().preparer();
    Box::into_raw(Box::new(PxuiShaper { text, last_prepared: None, raster_glyphs: Vec::new(), poisoned: false }))
});

export!(object pub unsafe fn pxui_shaper_prepare(shaper:*mut PxuiShaper,value:Str,style_:*const TextStyle,max_width:f32,spans:*const TextSpans,out:*mut *mut PxuiPreparedText,out_metrics:*mut TextMetrics)->i32 {
    if out.is_null() || !metrics_out(out_metrics) { return PXUI_ERR_ARGUMENT; }
    let (Some(shaper),Some(value),Some(style),Some(spans))=(unsafe { shaper.as_mut() },unsafe { utf8(value) },unsafe { read_style(style_) },unsafe { span_packet(spans) }) else { return PXUI_ERR_ARGUMENT };
    let Some(prepared)=shaper.text.prepare(value,&style,max_width,spans) else { return PXUI_ERR_ARGUMENT };
    let measured=metrics(prepared.metrics());
    let record=Box::into_raw(Box::new(PxuiPreparedText { prepared: Some(prepared) }));
    unsafe { out.write(record); out_metrics.write(measured); }
    0
});

export!(object pub unsafe fn pxui_shaper_prepare_reusing(shaper:*mut PxuiShaper,value:Str,style_:*const TextStyle,max_width:f32,spans:*const TextSpans,old:*mut PxuiPreparedText,out:*mut *mut PxuiPreparedText,out_metrics:*mut TextMetrics,replace_previous:u8)->i32 {
    if out.is_null() || !metrics_out(out_metrics) || replace_previous > 1 { return PXUI_ERR_ARGUMENT; }
    let (Some(shaper),Some(value),Some(style),Some(spans))=(unsafe { shaper.as_mut() },unsafe { utf8(value) },unsafe { read_style(style_) },unsafe { span_packet(spans) }) else { return PXUI_ERR_ARGUMENT };
    let mut empty = None;
    let slot = unsafe { old.as_mut() }.map_or(&mut empty, |old| &mut old.prepared);
    if slot.as_ref().is_some_and(pxui_text::Prepared::is_ready) { return crate::PXUI_ERR_STATE; }
    let Some(prepared) = shaper.text.prepare_reusing(value, &style, max_width, spans, slot, &mut shaper.last_prepared, replace_previous != 0) else { return PXUI_ERR_ARGUMENT };
    let measured = metrics(prepared.metrics());
    *slot = Some(prepared);
    let prepared = if old.is_null() { Box::into_raw(Box::new(PxuiPreparedText { prepared: empty })) } else { old };
    unsafe { out.write(prepared); out_metrics.write(measured); }
    0
});

export!(pub unsafe fn pxui_text_install(ui:*mut PxuiUi,record:*mut PxuiPreparedText)->i32 {
    let Some(state)=(unsafe { crate::state::get(ui) }) else { return PXUI_ERR_ARGUMENT };
    if state.shared().in_frame { return crate::PXUI_ERR_STATE; }
    let Some(record)=(unsafe { record.as_mut() }) else { return PXUI_ERR_ARGUMENT };
    if record.prepared.as_mut().is_some_and(|prepared| unsafe { &mut *state.engine }.text_mut().install(prepared)) { 0 } else { crate::PXUI_ERR_STATE }
});

export!(bare pub unsafe fn pxui_prepared_destroy(record:*mut PxuiPreparedText) {
    if !record.is_null() { drop(unsafe { Box::from_raw(record) }); }
});

#[cfg(test)]
mod prepared_tests {
    use super::*;

    fn value(text:&str)->Str { { let mut record = Str::default(); record.ptr = text.as_ptr(); record.len = text.len(); record } }

    #[test]
    fn prepared_text_validation_preserves_outputs_and_reads_only_descriptor_prefixes() {
        unsafe {
            let shaper=pxui_shaper_create(core::ptr::null(),0);
            let style=TextStyle::default();
            let spans=TextSpans::default();
            let short=4u32;
            let mut oversized_count=TextSpans::default();
            oversized_count.spans.len=TextSpans::MAX+1;
            let one=[pxui_types::TextSpan::new(1, 2)];
            let mid_utf8=TextSpans::new(&one);
            let bad_utf8=[255u8];
            let mut out=core::ptr::dangling_mut();
            let sentinel=out;
            let mut measured=TextMetrics {width:-99.0,height:-99.0,baseline:-99.0,lines:777,..TextMetrics::default()};
            for (text,style,width,spans) in [
                (value("valid"),(&short as *const u32).cast(),200.0,&spans as *const TextSpans),
                (value("valid"),&style,200.0,(&short as *const u32).cast()),
                (value("valid"),&style,200.0,&oversized_count),
                (value("é"),&style,200.0,&mid_utf8),
                (value("valid"),&style,f32::NAN,&spans),
                ({ let mut record = Str::default(); record.ptr = bad_utf8.as_ptr(); record.len = 1; record },&style,200.0,&spans),
            ] {
                assert_eq!(pxui_shaper_prepare(shaper,text,style,width,spans,&mut out,&mut measured),PXUI_ERR_ARGUMENT);
                assert_eq!(out,sentinel);
                assert_eq!((measured.width,measured.height,measured.baseline,measured.lines),(-99.0,-99.0,-99.0,777));
            }
            assert_eq!(pxui_shaper_prepare(shaper,value("valid"),&style,200.0,&spans,core::ptr::null_mut(),&mut measured),PXUI_ERR_ARGUMENT);
            assert_eq!(pxui_shaper_prepare(shaper,value("valid"),&style,200.0,&spans,&mut out,core::ptr::null_mut()),PXUI_ERR_ARGUMENT);
            pxui_shaper_destroy(shaper);
            pxui_prepared_destroy(core::ptr::null_mut());
        }
    }

    #[test]
    fn prepared_text_refuses_foreign_retired_and_callback_handles_without_losing_ownership() {
        struct Context {owner:*mut PxuiUi,record:*mut PxuiPreparedText}
        extern "C" fn build(context:*mut core::ffi::c_void,borrowed:*mut core::ffi::c_void) {
            let context=unsafe { &mut *context.cast::<Context>() };
            for ui in [context.owner,borrowed.cast()] {
                assert!(unsafe { pxui_text_fork(ui) }.is_null());
                assert_eq!(unsafe { pxui_text_install(ui,context.record) },crate::PXUI_ERR_STATE);
            }
        }
        unsafe {
            let ui=crate::ui::create_test_ui();
            let other=crate::ui::create_test_ui();
            let shaper=pxui_text_fork(ui);
            let other_shaper=pxui_text_fork(other);
            assert!(!shaper.is_null() && !other_shaper.is_null());
            let mut record=core::ptr::null_mut();
            let mut measured=TextMetrics::default();
            let style=TextStyle::default();
            let spans=TextSpans::default();
            assert_eq!(pxui_shaper_prepare(shaper,value("prepared"),&style,200.0,&spans,&mut record,&mut measured),0);
            pxui_shaper_destroy(shaper);
            pxui_shaper_destroy(other_shaper);
            assert_eq!(pxui_text_install(core::ptr::null_mut(),record),PXUI_ERR_ARGUMENT);
            assert_eq!(pxui_text_install(ui,core::ptr::null_mut()),PXUI_ERR_ARGUMENT);
            assert_eq!(pxui_text_install(other,record),crate::PXUI_ERR_STATE);
            let mut context=Context {owner:ui,record};
            let mut output=crate::FrameOut::default();
            assert_eq!(crate::pxui_frame(ui,&crate::FrameIn::new(320.0, 240.0),Some(build),(&mut context as *mut Context).cast(),&mut output),0);
            // A split renderer callback owns the engine even though no UI frame is active.
            (*(*ui).shared).current=core::ptr::null_mut();
            assert!(pxui_text_fork(ui).is_null());
            assert_eq!(pxui_text_install(ui,record),crate::PXUI_ERR_STATE);
            (*(*ui).shared).current=ui;
            let layouts=engine(ui).unwrap().text_mut().layout_count();
            assert_eq!(pxui_text_install(ui,record),0);
            let mut actual=TextMetrics::default();
            assert_eq!(crate::text::text_width_spans(ui,0,value("prepared"),&style,200.0,&spans,&mut actual),0);
            assert_eq!((actual.width,actual.height,actual.baseline,actual.lines),(measured.width,measured.height,measured.baseline,measured.lines));
            assert_eq!(engine(ui).unwrap().text_mut().layout_count(),layouts);
            assert_eq!(pxui_text_install(ui,record),crate::PXUI_ERR_STATE);
            pxui_prepared_destroy(record);
            assert_eq!(crate::pxui_ui_destroy(ui)|crate::pxui_ui_destroy(other),0);
        }
    }
}


// A shaper over `fonts` (copied; the first is the default); null when there is none (shaping needs a font: one without any would fail
// at its first text), when one is refused, or past the font limits.
export!(bare pub unsafe fn pxui_shaper_create(fonts: *const Str, count: usize) -> *mut PxuiShaper {
    if count == 0 || count > pxui_text::MAX_FONTS || fonts.is_null() { return core::ptr::null_mut(); }
    let mut font_bytes = Vec::with_capacity(count);
    for font in unsafe { std::slice::from_raw_parts(fonts, count) } {
        let Some(font) = (unsafe { font_slice(*font) }) else { return core::ptr::null_mut(); };
        font_bytes.push(font);
    }
    // each font within the per-font and total caps and parseable: a refused font refuses the shaper
    if font_bytes.iter().map(|font| font.len()).sum::<usize>() > pxui_text::MAX_FONT_TOTAL_BYTES { return core::ptr::null_mut(); }
    let text = Text::new(&font_bytes);
    if text.font_count() != font_bytes.len() { return core::ptr::null_mut(); }
    Box::into_raw(Box::new(PxuiShaper { text, last_prepared: None, raster_glyphs: Vec::new(), poisoned: false }))
});

export!(bare pub unsafe fn pxui_shaper_destroy(shaper: *mut PxuiShaper) { if !shaper.is_null() { drop(unsafe { Box::from_raw(shaper) }); } });

export!(object pub unsafe fn pxui_shaper_system_fonts(shaper:*mut PxuiShaper)->i32 {
    let Some(shaper)=(unsafe { shaper.as_mut() }) else { return PXUI_ERR_ARGUMENT };
    if shaper.text.enable_system_fonts() { 0 } else { crate::PXUI_ERR_STATE }
});

export!(pub unsafe fn pxui_text_system_fonts(ui:*mut PxuiUi)->i32 {
    let Some(engine)=(unsafe { engine(ui) }) else { return PXUI_ERR_ARGUMENT };
    if engine.frame_index()!=0 { return unsafe { crate::state::fail_code(ui,"enable system fonts before the first frame",crate::PXUI_ERR_STATE) }; }
    if !engine.text_mut().enable_system_fonts() { return unsafe { crate::state::fail_code(ui,"no system font provider for this platform",crate::PXUI_ERR_STATE) }; }
    0
});

// ABI 2.49: how much of CoreText's stem weight text gets, 0 to 1.
export!(pub unsafe fn pxui_text_weight(ui: *mut PxuiUi, weight: f32) -> i32 {
    let Some(state) = (unsafe { crate::state::get(ui) }) else { return PXUI_ERR_ARGUMENT };
    if state.shared().in_frame { return unsafe { crate::state::fail_code(ui, "a text weight is set between frames", crate::PXUI_ERR_STATE) }; }
    if !(0.0..=1.0).contains(&weight) { return unsafe { crate::state::fail_code(ui, "a text weight is 0 to 1", PXUI_ERR_ARGUMENT) }; }
    unsafe { &mut *state.engine }.set_text_weight(weight);
    0
});

export!(object failing(u32::MAX) pub unsafe fn pxui_shaper_add_font(shaper: *mut PxuiShaper, font: Str) -> u32 {
    let (Some(shaper), Some(font)) = (unsafe { shaper.as_mut() }, unsafe { font_slice(font) }) else { return u32::MAX; };
    shaper.text.add_font(font).and_then(|index| u32::try_from(index).ok()).unwrap_or(u32::MAX)
});

export!(object failing(usize::MAX) pub unsafe fn pxui_shaper_rasterize_rgba(
    shaper: *mut PxuiShaper, key: u64, value: Str, style_: *const TextStyle, max_width: f32, scale: f32,
    color_r: u8, color_g: u8, color_b: u8, color_a: u8, width: *mut u32, height: *mut u32, out: *mut u8, capacity: usize,
) -> usize {
    let Some(shaper) = (unsafe { shaper.as_mut() }) else { return usize::MAX; };
    unsafe { rasterize(&mut shaper.text, &mut shaper.raster_glyphs, true, key, value, style_, max_width, scale, color_r, color_g, color_b, color_a, width, height, out, capacity) }
});

// The default font (Pragmasevka) the library embeds: its bytes live as long as the library.
export!(bare pub unsafe fn pxui_default_font() -> Str { Str { ptr: pxui_text::PRAGMASEVKA.as_ptr(), len: pxui_text::PRAGMASEVKA.len() } });

// Adds a font (its bytes are copied) to the Ui's text service; its index, or `u32::MAX` when refused.
export!(failing(u32::MAX) pub unsafe fn pxui_text_add_font(ui: *mut PxuiUi, font: Str) -> u32 {
    let Some(engine) = (unsafe { engine(ui) }) else { return u32::MAX; };
    let Some(font) = (unsafe { font_slice(font) }) else { return u32::MAX; };
    engine.text_mut().add_font(font).and_then(|index| u32::try_from(index).ok()).unwrap_or(u32::MAX)
});

// The caller guarantees that the font bytes are immutable and live for the process lifetime,
// including when a forked shaper outlives the registering Ui.
export!(failing(u32::MAX) pub unsafe fn pxui_text_add_static_font(ui: *mut PxuiUi, font: Str) -> u32 {
    let Some(engine) = (unsafe { engine(ui) }) else { return u32::MAX; };
    let Some(font) = (unsafe { font_slice(font) }) else { return u32::MAX; };
    engine.text_mut().add_static_font(font).and_then(|index| u32::try_from(index).ok()).unwrap_or(u32::MAX)
});

unsafe fn measure(text: &mut Text, key: u64, value: Str, style_: *const TextStyle, max_width: f32, out: *mut TextMetrics) -> i32 {
    if style_.is_null() || !metrics_out(out) || !max_width.is_finite() { return PXUI_ERR_ARGUMENT; }
    let Some(value) = (unsafe { utf8(value) }) else { return PXUI_ERR_ARGUMENT; };
    let Some(style) = (unsafe { read_style(style_) }) else { return PXUI_ERR_ARGUMENT; };
    let key = if key == 0 { pxui_text::content_key(&style, max_width, value, &[]) } else { key };
    let measured = text.layout(key, value, &style, max_width);
    unsafe { out.write(metrics(measured)); }
    0
}

// A text's glyph quads (see `pxui_ui_label_quads`).
unsafe fn quads(
    text: &mut Text,
    key: u64,
    value: Str,
    style_: *const TextStyle,
    max_width: f32,
    origin_x: f32,
    origin_y: f32,
    scale: f32,
    out: *mut TextGlyph,
    capacity: usize,
) -> usize {
    if style_.is_null() || (capacity != 0 && out.is_null())
        || !origin_x.is_finite() || !origin_y.is_finite() || !scale.is_finite() || scale <= 0.0
    { return usize::MAX; }
    let Some(value) = (unsafe { utf8(value) }) else { return usize::MAX; };
    let Some(style) = (unsafe { read_style(style_) }) else { return usize::MAX; };
    {
        let key = if key == 0 { pxui_text::content_key(&style, max_width, value, &[]) } else { key };
        text.layout(key, value, &style, max_width);
        let mut count = 0;
        text.glyphs(key, (origin_x, origin_y), scale, &mut |glyph| {
            if count < capacity {
                let atlas = glyph.atlas as u32;
                let value = TextGlyph {
                    rect: [glyph.rect.x, glyph.rect.y, glyph.rect.w, glyph.rect.h],
                    uv: [glyph.uv.x, glyph.uv.y, glyph.uv.w, glyph.uv.h],
                    atlas,
                    reserved: 0,
                };
                unsafe { out.add(count).write(value); }
            }
            count += 1;
        });
        count
    }
}

// Renders shaped text to straight-alpha RGBA8. A null/short output buffer is a size query; the
// dimensions and required byte count are still returned. The caller retries with that capacity.
unsafe fn rasterize(
    text: &mut Text,
    scratch: &mut Vec<pxui_text::Glyph>,
    standalone: bool,
    key: u64,
    value: Str,
    style_: *const TextStyle,
    max_width: f32,
    scale: f32,
    color_r: u8,
    color_g: u8,
    color_b: u8,
    color_a: u8,
    width: *mut u32,
    height: *mut u32,
    out: *mut u8,
    capacity: usize,
) -> usize {
    if style_.is_null() || width.is_null() || height.is_null()
        || !max_width.is_finite() || !scale.is_finite() || scale <= 0.0
        || (capacity != 0 && out.is_null())
    { return usize::MAX; }
    let Some(value) = (unsafe { utf8(value) }) else { return usize::MAX; };
    let Some(style) = (unsafe { read_style(style_) }) else { return usize::MAX; };
    {
        let key = if key == 0 { pxui_text::content_key(&style, max_width, value, &[]) } else { key };
        let metrics = text.layout(key, value, &style, max_width);
        let (w, h) = if value.is_empty() {
            (1u32, 1u32)
        } else {
            let w = if max_width > 0.0 { (max_width * scale).ceil() } else { (metrics.w * scale).ceil() };
            let h = (metrics.h * scale).ceil();
            if !w.is_finite() || !h.is_finite() || w < 1.0 || h < 1.0 || w > u32::MAX as f32 || h > u32::MAX as f32 {
                return usize::MAX;
            }
            (w as u32, h as u32)
        };
        let Some(required) = (w as usize).checked_mul(h as usize).and_then(|n| n.checked_mul(4)) else { return usize::MAX; };
        unsafe { width.write(w); height.write(h); }
        if capacity < required { return required; }
        unsafe { core::ptr::write_bytes(out, 0, required); }
        if value.is_empty() { return required; }

        let (ink, alpha) = ([color_r, color_g, color_b], color_a as u32);
        let mut glyphs = core::mem::take(scratch);
        glyphs.clear();
        text.glyphs(key, (0.0, 0.0), scale, &mut |glyph| glyphs.push(glyph));
        for &glyph in &glyphs {
            let (atlas_w, atlas_h) = text.atlas_size(glyph.atlas);
            let (_, atlas) = text.atlas_rows(glyph.atlas);
            let (u, v) = ((glyph.uv.x * atlas_w as f32).round() as i64, (glyph.uv.y * atlas_h as f32).round() as i64);
            let light = pxui_render::cpu::light_extra(ink, glyph.light);
            let (gw, gh, gx, gy) = (glyph.rect.w as i64, glyph.rect.h as i64, glyph.rect.x as i64, glyph.rect.y as i64);
            for row in 0..gh {
                let y = gy + row;
                if y < 0 || y >= h as i64 { continue; }
                for col in 0..gw {
                    let x = gx + col;
                    if x < 0 || x >= w as i64 { continue; }
                    let at = (v + row) * atlas_w as i64 + u + col;
                    let src = match glyph.atlas {
                        AtlasKind::Mask|AtlasKind::Mask2 => {
                            let c = f32::from(atlas[at as usize]) / 255.0;
                            [ink[0], ink[1], ink[2], ((c + light * c * (1.0 - c)) * alpha as f32).round() as u8]
                        }
                        AtlasKind::Color|AtlasKind::Color2 => {
                            let i = at as usize * 4;
                            [atlas[i], atlas[i + 1], atlas[i + 2], ((atlas[i + 3] as u32 * alpha + 127) / 255) as u8]
                        }
                    };
                    let offset = ((y as usize * w as usize + x as usize) * 4) as usize;
                    let dst = unsafe { core::slice::from_raw_parts_mut(out.add(offset), 4) };
                    over(dst, src);
                }
            }
        }
        // a shaper nothing draws from keeps no uploads pending; the Ui's text leaves them to its renderer
        if standalone { text.drain_uploads(&mut |_, _, _, _, _, _, _| {}); }
        *scratch = glyphs;
        required
    }
}

fn over(dst: &mut [u8], src: [u8; 4]) {
    let (sa, da) = (src[3] as u32, dst[3] as u32);
    let oa = sa * 255 + da * (255 - sa);
    if oa == 0 { return; }
    for i in 0..3 {
        dst[i] = ((src[i] as u32 * sa * 255 + dst[i] as u32 * da * (255 - sa)) / oa) as u8;
    }
    dst[3] = ((oa + 127) / 255) as u8;
}


// Measures `value` in the Ui's text service: the one font system and glyph atlas the Ui itself draws with. `key` names the
// layout in the service's cache.
pub(crate) unsafe fn text_width(ui: *mut PxuiUi, key: u64, value: Str, style_: *const TextStyle, max_width: f32, out: *mut TextMetrics) -> i32 { if let Some(code) = unsafe { entered(ui) } { return code; }
    let Some(engine) = (unsafe { engine(ui) }) else { return PXUI_ERR_ARGUMENT; };
    unsafe { measure(engine.text_mut(), key, value, style_, max_width, out) }
}

/// The prepare queue's worker: one thread the host owns, shaping for every `Ui` attached to it.
pub struct PxuiTextWorker { worker: pxui_text::Worker }

// Starts a prepare-queue worker (one thread); null when the platform cannot start one.
export!(bare pub unsafe fn pxui_text_worker_create() -> *mut PxuiTextWorker {
    pxui_text::Worker::start().map_or(core::ptr::null_mut(), |worker| Box::into_raw(Box::new(PxuiTextWorker { worker })))
});

// Stops a worker (waiting for at most one shaping call); the Uis still attached shape inline from then on. Null is allowed.
export!(bare pub unsafe fn pxui_text_worker_destroy(worker: *mut PxuiTextWorker) {
    if !worker.is_null() { drop(unsafe { Box::from_raw(worker) }); }
});

// Between frames, on the Ui's thread, attaches the Ui to `worker` (null: detaches); a Ui keeps no pointer to the worker object.
// PXUI_ERR_STATE inside a frame or when the worker serves MAX_LANES Uis (the Ui is left detached). The worker pointer is unchecked:
// one pxui_text_worker_create returned and not destroyed (destroy is serialized against this call by the host).
export!(pub unsafe fn pxui_ui_set_text_worker(ui: *mut PxuiUi, worker: *const PxuiTextWorker) -> i32 {
    let Some(state) = (unsafe { crate::state::get(ui) }) else { return PXUI_ERR_ARGUMENT; };
    if state.shared().in_frame { return crate::PXUI_ERR_STATE; }
    let worker = unsafe { worker.as_ref() }.map(|worker| &worker.worker);
    if unsafe { &mut *state.engine }.set_text_worker(worker) { 0 } else { crate::PXUI_ERR_STATE }
});

// Requests `value` in `style` within `max_width` points (0: unbounded) from the attached worker: shaped there and installed
// before a later frame builds. Nothing without a worker, or when cached or already requested.
pub(crate) unsafe fn text_prewarm(ui: *mut PxuiUi, value: Str, style_: *const TextStyle, max_width: f32) -> i32 { if let Some(code) = unsafe { entered(ui) } { return code; }
    if style_.is_null() { return PXUI_ERR_ARGUMENT; }
    let Some(engine) = (unsafe { engine(ui) }) else { return PXUI_ERR_ARGUMENT; };
    let (Some(value), Some(style)) = (unsafe { utf8(value) }, unsafe { read_style(style_) }) else { return PXUI_ERR_ARGUMENT; };
    if engine.prewarm_text(value, &style, max_width) { 0 } else { PXUI_ERR_ARGUMENT }
}

// The glyph quads of `value` in the Ui's text service, for an app pass that samples the atlases of `pxui_renderer_atlas`. Returns
// the total glyph count, or `usize::MAX` for invalid arguments; when `capacity` is smaller only the first `capacity` are written.
pub(crate) unsafe fn text_quads(
    ui: *mut PxuiUi, key: u64, value: Str, style_: *const TextStyle, max_width: f32, origin_x: f32, origin_y: f32, scale: f32, out: *mut TextGlyph, capacity: usize,
) -> usize { if unsafe { entered(ui) }.is_some() { return usize::MAX; }
    let Some(engine) = (unsafe { engine(ui) }) else { return usize::MAX; };
    unsafe { quads(engine.text_mut(), key, value, style_, max_width, origin_x, origin_y, scale, out, capacity) }
}

pub(crate) unsafe fn text_rasterize_rgba(
    ui: *mut PxuiUi, key: u64, value: Str, style_: *const TextStyle, max_width: f32, scale: f32,
    color_r: u8, color_g: u8, color_b: u8, color_a: u8, width: *mut u32, height: *mut u32, out: *mut u8, capacity: usize,
) -> usize { if unsafe { entered(ui) }.is_some() { return usize::MAX; }
    let Some(state) = (unsafe { crate::state::get(ui) }) else { return usize::MAX; };
    let (engine, shared) = (unsafe { &mut *state.engine }, state.shared());
    unsafe { rasterize(engine.text_mut(), &mut shared.raster_glyphs, false, key, value, style_, max_width, scale, color_r, color_g, color_b, color_a, width, height, out, capacity) }
}

#[cfg(test)]
mod tests {
    use super::{over, style};
    use pxui_types::ffi::PxuiTextStyle as TextStyle;

    #[test]
    fn text_style_validates_codes_and_numbers() {
        assert!(style(TextStyle::default()).is_some());
        let enabled=style(TextStyle { features:TextStyle::FEATURE_TABULAR_NUMBERS,..Default::default() }).unwrap();
        assert_eq!(enabled.features,pxui_text::Style::FEATURE_TABULAR_NUMBERS);
        for features in [2,3] { assert_eq!(style(TextStyle { features,..Default::default() }).unwrap().features,features); }
        for features in [4,5,u32::MAX] { assert!(style(TextStyle { features,..Default::default() }).is_none()); }
        let mut invalid = TextStyle::default();
        invalid.wrap = u32::MAX;
        assert!(style(invalid).is_none());
        invalid = TextStyle::default();
        invalid.size_points = f32::NAN;
        assert!(style(invalid).is_none());
    }

    #[test]
    fn ellipsis_modes_preserve_existing_codes_and_refuse_unknown_values() {
        use pxui_types::text::Ellipsis as E;
        for (ellipsis,expected) in [(E::None,pxui_text::Ellipsis::None),
            (E::End,pxui_text::Ellipsis::End),
            (E::Middle,pxui_text::Ellipsis::Middle),
            (E::Head,pxui_text::Ellipsis::Head)] {
            assert_eq!(style(TextStyle { ellipsis:ellipsis as u8,..Default::default() }).unwrap().ellipsis,expected);
        }
        for ellipsis in 4..=u8::MAX {
            assert!(style(TextStyle { ellipsis,..Default::default() }).is_none());
        }
    }

    #[test]
    fn span_packets_refuse_null_short_records_and_excess_counts() {
        use pxui_types::{TextSpan, TextSpans, ffi::Strided};
        assert!(unsafe { super::span_packet(core::ptr::null()) }.is_none());
        let short=[8u32,0];
        assert!(unsafe { super::span_packet(short.as_ptr().cast()) }.is_none());
        assert_eq!(unsafe { super::span_packet(&TextSpans::default()) }.map(<[TextSpan]>::len),Some(0));
        let bold={ let mut record = TextSpan::new(0, 2); record.weight = 700; record };
        let many=[bold;TextSpans::MAX+1];
        assert_eq!(unsafe { super::span_packet(&TextSpans::new(&many[..TextSpans::MAX])) }.map(<[TextSpan]>::len),Some(TextSpans::MAX));
        assert!(unsafe { super::span_packet(&TextSpans::new(&many)) }.is_none(),"257 spans");
        let one=[bold];
        let record=|spans:Strided<TextSpan>| { let mut record=TextSpans::new(&one); record.spans=spans; record };
        let dense=Strided::of(&one);
        assert_eq!(unsafe { super::span_packet(&record(dense)) }.map(|s|s[0].weight),Some(700));
        assert!(unsafe { super::span_packet(&record(Strided { ptr:core::ptr::null(),len:1,..dense })) }.is_none(),"a null pointer with a length");
        assert!(unsafe { super::span_packet(&record(Strided { stride:dense.stride-1,..dense })) }.is_none(),"a stride below the span");
        assert!(unsafe { super::span_packet(&record(Strided { stride:dense.stride*2,..dense })) }.is_none(),"a wider stride is not read (spans carry no size)");
        assert!(unsafe { super::span_packet(&record(Strided { ptr:dense.ptr.cast::<u8>().wrapping_add(1).cast(),..dense })) }.is_none(),"a misaligned pointer");
        let bad_flags=[{ let mut record = bold; record.flags = 1 << 6; record }];
        assert!(unsafe { super::span_packet(&TextSpans::new(&bad_flags)) }.is_none(),"an unknown flag");
        let mut grown=TextSpans::new(&one);
        grown.size-=1;
        assert!(unsafe { super::span_packet(&grown) }.is_none(),"a record whose size is short");
    }

    #[test]
    fn text_style_reader_refuses_null_and_short_records() {
        assert!(unsafe { super::read_style(core::ptr::null()) }.is_none());
        let short=[8u32,0];
        assert!(unsafe { super::read_style(short.as_ptr().cast()) }.is_none());
        assert!(unsafe { super::read_style(&TextStyle::default()) }.is_some());
    }

    #[test]
    fn straight_alpha_compositing_keeps_source_color() {
        let mut pixel = [0, 0, 0, 0];
        over(&mut pixel, [220, 40, 10, 128]);
        assert_eq!(pixel, [220, 40, 10, 128]);
    }
}

// `spans` may be null: the plain measurement.
export!(pub unsafe fn pxui_ui_label_measure(ui:*mut PxuiUi,value:Str,style:*const pxui_types::ffi::PxuiLabelStyle,max_width:f32,spans:*const TextSpans,out:*mut TextMetrics)->i32 {
    let Some((style,_))=crate::ui::label_style(style) else { return PXUI_ERR_ARGUMENT };
    unsafe { crate::trusted::label_measure(ui,value,&style,max_width,spans,out) }
});

export!(failing(usize::MAX) pub unsafe fn pxui_ui_label_quads(
    ui: *mut PxuiUi, value: Str, style: *const pxui_types::ffi::PxuiLabelStyle, max_width: f32, origin_x: f32, origin_y: f32, scale: f32, out: *mut TextGlyph, capacity: usize,
) -> usize {
    let Some((style, _)) = crate::ui::label_style(style) else { return usize::MAX };
    unsafe { crate::trusted::label_quads(ui, value, &style, max_width, origin_x, origin_y, scale, out, capacity) }
});

export!(failing(usize::MAX) pub unsafe fn pxui_ui_label_rasterize_rgba(
    ui: *mut PxuiUi, value: Str, style: *const pxui_types::ffi::PxuiLabelStyle, max_width: f32, scale: f32,
    color_r: u8, color_g: u8, color_b: u8, color_a: u8, width: *mut u32, height: *mut u32, out: *mut u8, capacity: usize,
) -> usize {
    let Some((style, _)) = crate::ui::label_style(style) else { return usize::MAX };
    unsafe { crate::trusted::label_rasterize_rgba(ui, value, &style, max_width, scale, color_r, color_g, color_b, color_a, width, height, out, capacity) }
});

export!(pub unsafe fn pxui_ui_label_prewarm(ui: *mut PxuiUi, value: Str, style: *const pxui_types::ffi::PxuiLabelStyle, max_width: f32) -> i32 {
    let Some((style, _)) = crate::ui::label_style(style) else { return PXUI_ERR_ARGUMENT };
    unsafe { crate::trusted::label_prewarm(ui, value, &style, max_width) }
});

/// What these bodies' export entry did before they ran (they were exports until U2c): count the call and refuse a handle that is not
/// the current one (a poisoned `Ui` among them), so the static wrapper's trusted label calls refuse as the C ones do.
#[inline(always)]
unsafe fn entered(ui: *mut PxuiUi) -> Option<i32> {
    let shared = <*mut PxuiUi as crate::state::Handle>::shared(ui);
    unsafe { crate::state::note_call(shared) };
    if <*mut PxuiUi as crate::state::Handle>::usable(ui, shared) { None } else { Some(unsafe { crate::state::refuse(shared) }) }
}
