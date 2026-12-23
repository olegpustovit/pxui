//! Text shaping outside the widget tree. A `Text` is a shaper of its own for text laid out off the `Ui` (on any thread): it measures
//! and rasterizes to RGBA. `Ui::text_service` is the `Ui`'s own: the one font system and glyph atlas it draws with, whose glyph quads
//! sample the atlases `Renderer::atlas` hands out.
//!
//! One style input per side: the `Ui`'s service (`UiText`) and authoring take a `Label` and resolve it against the theme
//! (`Ui::resolve`); a worker's `Text` takes the resolved `TextStyle` that call returns, so worker-prepared text matches what the `Ui`
//! draws. `Wrap`, `Ellipsis` and `TextAlign` name the numbers the resolved record carries.
use crate::sys::{PxuiPreparedText, PxuiShaper, PxuiTextWorker};
#[cfg(not(feature = "static"))]
use crate::as_str;
use crate::{as_text, Error, Handle, Ui};
use core::ffi::c_void;
use core::ptr::NonNull;

type RowTextWrite = extern "C" fn(*mut c_void, Str) -> u8;
type RowTextReceive = extern "C" fn(*mut c_void, Str);
type RowText = extern "C" fn(*mut c_void, usize, RowTextWrite, *mut c_void) -> u8;
struct RowTextSource<'a> {
    provide: &'a mut dyn FnMut(usize, &mut dyn FnMut(&str)),
    selection: Option<String>,
}

extern "C" fn row_text(user: *mut c_void, row: usize, append: RowTextWrite, sink: *mut c_void) -> u8 {
    let source = unsafe { &mut *user.cast::<RowTextSource<'_>>() };
    let mut valid = true;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        (source.provide)(row, &mut |piece| valid &= append(sink, crate::as_text(piece)) != 0);
    }));
    if let Err(panic) = result {
        crate::composite::defer_callback_panic(panic);
        return 0;
    }
    valid as u8
}
use pxui_types::{ffi::{PxuiLabelStyle, PxuiTextStyle}, Label, Str, TextGlyph, TextMetrics, TextSpan, TextSpans};

extern "C" fn receive_row_text(user: *mut c_void, value: Str) {
    let source = unsafe { &mut *user.cast::<RowTextSource<'_>>() };
    let bytes = unsafe { core::slice::from_raw_parts(value.ptr, value.len) };
    source.selection = core::str::from_utf8(bytes).ok().map(str::to_owned);
}

/// The record of no spans, built once: the common call (a label's line box) has none, and builds nothing for it.
const NO_SPANS: TextSpans<'static> = TextSpans::new(&[]);

library!(lib {
    fn pxui_text_fork(ui:*mut PxuiUi)->*mut PxuiShaper;
    fn pxui_shaper_prepare(shaper:*mut PxuiShaper,value:Str,style:*const PxuiTextStyle,max_width:f32,spans:*const TextSpans,out:*mut *mut PxuiPreparedText,out_metrics:*mut TextMetrics)->i32;
    fn pxui_shaper_prepare_reusing(shaper:*mut PxuiShaper,value:Str,style:*const PxuiTextStyle,max_width:f32,spans:*const TextSpans,old:*mut PxuiPreparedText,out:*mut *mut PxuiPreparedText,out_metrics:*mut TextMetrics,replace_previous:u8)->i32;
    fn pxui_text_install(ui:*mut PxuiUi,record:*mut PxuiPreparedText)->i32;
    fn pxui_text_worker_create()->*mut PxuiTextWorker;
    fn pxui_text_worker_destroy(worker:*mut PxuiTextWorker);
    fn pxui_ui_set_text_worker(ui:*mut PxuiUi,worker:*const PxuiTextWorker)->i32;
    fn pxui_prepared_destroy(record:*mut PxuiPreparedText);
    fn pxui_shaper_system_fonts(shaper:*mut PxuiShaper)->i32;
    fn pxui_text_system_fonts(ui:*mut PxuiUi)->i32;
    fn pxui_text_weight(ui: *mut PxuiUi, weight: f32) -> i32;
    fn pxui_shaper_measure(shaper:*mut PxuiShaper,key:u64,value:Str,style:*const PxuiTextStyle,max_width:f32,spans:*const TextSpans,out:*mut TextMetrics)->i32;
    fn pxui_ui_label_at(ui: *mut PxuiUi, key: pxui_types::Str, rect: pxui_types::geom::Rect, text: pxui_types::Str, style: *const pxui_types::ffi::PxuiLabelStyle, out: *mut pxui_types::PxuiBox) -> i32;
    fn pxui_ui_label(ui:*mut PxuiUi,text:Str,style:*const pxui_types::ffi::PxuiLabelStyle,label_box:*const pxui_types::ffi::PxuiLabelBox,out:*mut crate::PxuiBox)->i32;
    fn pxui_ui_selectable_row_text(ui:*mut PxuiUi,box_:*const Handle,start:usize,out:*mut usize)->i32;
    fn pxui_ui_copy_selected_rows(ui:*mut PxuiUi,scroll:*const Handle,count:usize,revision:u64,provide:Option<RowText>,user:*mut c_void,receive:Option<RowTextReceive>)->i32;
    fn pxui_ui_selectable_text(ui:*mut PxuiUi,box_:*const Handle,out:*mut usize)->i32;
    fn pxui_ui_label_range_rects(ui:*mut PxuiUi,box_:*const Handle,start:usize,end:usize,out:*mut crate::geom::Rect,capacity:usize,count:*mut usize)->i32;
    fn pxui_ui_resolve_label(ui:*mut PxuiUi,style:*const pxui_types::ffi::PxuiLabelStyle,out:*mut PxuiTextStyle)->i32;
    fn pxui_ui_label_measure(ui:*mut PxuiUi,value:Str,style:*const PxuiLabelStyle,max_width:f32,spans:*const TextSpans,out:*mut TextMetrics)->i32;
    fn pxui_paint_label_measure(paint:*mut crate::sys::PxuiPaint,value:Str,style:*const PxuiLabelStyle,max_width:f32,spans:*const TextSpans,out:*mut TextMetrics)->i32;
    fn pxui_ui_label_quads(ui:*mut PxuiUi,value:Str,style:*const PxuiLabelStyle,max_width:f32,origin_x:f32,origin_y:f32,scale:f32,out:*mut TextGlyph,capacity:usize)->usize;
    fn pxui_ui_label_rasterize_rgba(ui:*mut PxuiUi,value:Str,style:*const PxuiLabelStyle,max_width:f32,scale:f32,color_r:u8,color_g:u8,color_b:u8,color_a:u8,width:*mut u32,height:*mut u32,out:*mut u8,capacity:usize)->usize;
    fn pxui_ui_label_prewarm(ui:*mut PxuiUi,value:Str,style:*const PxuiLabelStyle,max_width:f32)->i32;
    fn pxui_default_font() -> Str;
    fn pxui_shaper_create(fonts: *const Str, count: usize) -> *mut PxuiShaper;
    fn pxui_shaper_destroy(shaper: *mut PxuiShaper);
    fn pxui_shaper_add_font(shaper: *mut PxuiShaper, font: Str) -> u32;
    fn pxui_shaper_rasterize_rgba(shaper: *mut PxuiShaper, key: u64, value: Str, style: *const PxuiTextStyle, max_width: f32, scale: f32, color_r: u8, color_g: u8, color_b: u8, color_a: u8, width: *mut u32, height: *mut u32, out: *mut u8, capacity: usize) -> usize;
    fn pxui_text_add_font(ui: *mut PxuiUi, font: Str) -> u32;
    fn pxui_text_add_static_font(ui: *mut PxuiUi, font: Str) -> u32;
});

impl Ui {
    /// Makes a label or styled text node selectable during its build. Returns the selected UTF-8 byte range.
    /// Drag across lines, double-click a word, or extend the selection with Shift. Command+C on Apple
    /// and Ctrl+C elsewhere copy the selected text. The node stays read-only and exposes its selection
    /// to assistive technology. Call after setting the node's text and styles.
    /// A secondary press reaches the node while it has a selection, so the caller can offer a copy menu.
    /// Allocates: never in a warmed frame without a copy request.
    /// Identity: uses the label's existing identity. Its handle must come from this build.
    /// Panics: the handle was not declared in the current build.
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let label = ui.label("Select this sentence", pxui::Label::BODY.wrap());
    ///     assert_eq!(ui.selectable_text(&label), None);
    /// });
    /// ```
    pub fn selectable_text(&mut self, label: &Handle) -> Option<core::ops::Range<usize>> {
        let mut range = [0; 2];
        crate::check(self, unsafe { lib::pxui_ui_selectable_text(self.0.as_ptr(), label, range.as_mut_ptr()) });
        (range[0] != range[1]).then_some(range[0]..range[1])
    }

    /// Where a selectable label last drew the text between two of its byte offsets: one box per line, from the label's top left.
    /// Put a link's own pressable over them so it wraps with its paragraph. Returns how many boxes were written to `out`.
    /// Allocates: never.
    /// Identity: reads an existing label.
    /// Panics: when the handle has gone or the `Ui` has failed.
    ///
    /// ```
    /// let mut lines = [pxui::Rect::default(); 4];
    /// let mut count = 0;
    /// pxui::doc::frames(2, &mut |ui| {
    ///     let label = ui.label("Read the notes", pxui::Label::BODY);
    ///     ui.selectable_text(&label);
    ///     count = ui.label_range_rects(&label, 9..14, &mut lines);
    /// });
    /// assert!(count == 1 && lines[0].x > 0.0 && lines[0].w > 0.0);
    /// ```
    pub fn label_range_rects(&self, label: &Handle, range: core::ops::Range<usize>, out: &mut [crate::geom::Rect]) -> usize {
        let mut count = 0;
        crate::check(self, unsafe { lib::pxui_ui_label_range_rects(self.0.as_ptr(), label, range.start, range.end, out.as_mut_ptr(), out.len(), &mut count) });
        count.min(out.len())
    }

    /// Includes a label in the selection of its enclosing vertical list.
    /// Call inside a list row after declaring the label and its styles. Offset is the label's
    /// UTF-8 byte position in the full row text. Returns the selected bytes within the label.
    /// Allocates: never in a warmed frame without a copy request.
    /// Identity: uses the label's existing identity and its enclosing list's row index.
    /// Panics: the handle was not declared in the current build.
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     ui.list("rows", 1, 24.0, &|i| i as i64, |ui, _| {
    ///         let label = ui.label("Example", pxui::Label::BODY);
    ///         assert_eq!(ui.selectable_row_text(&label, 0), None);
    ///     });
    /// });
    /// ```
    pub fn selectable_row_text(&mut self, label: &Handle, offset: usize) -> Option<core::ops::Range<usize>> {
        let mut range = [0; 2];
        crate::check(self, unsafe { lib::pxui_ui_selectable_row_text(self.0.as_ptr(), label, offset, range.as_mut_ptr()) });
        (range[0] != range[1]).then_some(range[0]..range[1])
    }

    /// Supplies text for a list selection when the user presses the platform Copy shortcut.
    /// Call after building the list. The callback writes each requested row in display order,
    /// including rows outside the viewport. It can write multiple UTF-8 pieces per row. PXUI
    /// slices the endpoint rows, adds line breaks between rows, and requests clipboard output.
    /// A row or selection above 16 MiB, or a NUL in any piece, cancels the copy.
    /// Set capture for a context menu to receive the same text without writing the clipboard.
    /// Allocates: only when copying or capturing a nonempty selection.
    /// Identity: uses the current build's list handle. Row indices must match its list builder.
    /// Change revision when existing row indices are reassigned. Appends and text growth can keep it.
    /// Panics: the list handle was not declared in the current build, or the callback panics.
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let list = ui.list("rows", 1, 24.0, &|i| i as i64, |ui, _| {
    ///         let label = ui.label("Example", pxui::Label::BODY);
    ///         ui.selectable_row_text(&label, 0);
    ///     });
    ///     assert_eq!(ui.copy_selected_rows(&list.handle, 1, 0, false, &mut |_, write| write("Example")), None);
    /// });
    /// ```
    pub fn copy_selected_rows(&mut self, scroll: &Handle, count: usize, revision: u64, capture: bool, provide: &mut dyn FnMut(usize, &mut dyn FnMut(&str))) -> Option<String> {
        let mut source = RowTextSource { provide, selection: None };
        let rc = unsafe { lib::pxui_ui_copy_selected_rows(self.0.as_ptr(), scroll, count, revision, Some(row_text), (&mut source as *mut RowTextSource<'_>).cast(), capture.then_some(receive_row_text)) };
        crate::composite::resume_deferred();
        crate::check(self, rc);
        source.selection
    }

}

/// The font the library embeds (Pragmasevka), as bytes for `Text::new` or `UiText::add_font`; valid for the life of the process.
///
/// It is the bundled fallback: the face a `Ui` draws with until the app adds its own fonts, and the one tests and examples shape
/// with, so they run without font files. An app ships its own faces and passes their bytes instead.
/// Allocates: never.
/// Panics: never.
///
/// ```
/// assert!(!pxui::pragmasevka().is_empty());
/// ```
pub fn pragmasevka() -> &'static [u8] {
    let font = unsafe { lib::pxui_default_font() };
    unsafe { core::slice::from_raw_parts(font.ptr, font.len) }
}

/// A resolved text style: what a `Label` shapes with on this `Ui` (its unset fields the theme's, tracking in points), made only by
/// `Ui::resolve`. A worker's `Text` (`prepare`, `measure`, `width`, `rasterize_rgba`) and the painter's span calls take it, so text
/// prepared off the UI thread matches what the `Ui` draws. Opaque, `Copy` and `Send`: resolve on the UI thread (at setup and when
/// the theme changes), hand the value to the worker; C callers fill its record, `ffi::PxuiTextStyle`. It keeps the label's colour
/// token, which the painter resolves for its theme (`Paint::text_spans`); shaping ignores it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle(pub(crate) PxuiTextStyle, pub(crate) Option<pxui_types::theme::ColorToken>);

impl TextStyle {
    /// The height of one line in points: the label's line height, or 1.2 times its size when it left it 0.
    ///
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// let ui = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    /// assert_eq!(ui.resolve(&pxui::Label::BODY.line_height(19.6)).line_height(), 19.6);
    /// assert_eq!(ui.resolve(&pxui::Label::BODY.size(10.0)).line_height(), 12.0);
    /// ```
    pub fn line_height(&self) -> f32 { if self.0.line_height > 0.0 { self.0.line_height } else { self.0.size_points * 1.2 } }
    /// The size in points.
    ///
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// let ui = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    /// assert_eq!(ui.resolve(&pxui::Label::BODY.size(15.0)).size(), 15.0);
    /// ```
    pub fn size(&self) -> f32 { self.0.size_points }
    /// The extra space after every glyph in points: the label's tracking in ems times its size.
    ///
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// let ui = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    /// assert_eq!(ui.resolve(&pxui::Label::BODY.size(20.0).tracking(-0.05)).tracking(), -0.05 * 20.0);
    /// ```
    pub fn tracking(&self) -> f32 { self.0.tracking }
}

/// A shaper of its own, as the shaping calls of `Text` talk to it.
#[derive(Clone, Copy)]
struct Backing(*mut PxuiShaper);

impl Backing {
    fn add_font(self, bytes: &[u8]) -> Result<u32, Error> {
        let font = Str { ptr: bytes.as_ptr(), len: bytes.len() };
        let index = unsafe { lib::pxui_shaper_add_font(self.0, font) };
        if index == u32::MAX { Err(Error::InvalidInput) } else { Ok(index) }
    }

    fn measure(self, key: u64, value: &str, style: &PxuiTextStyle, max_width: f32) -> Result<TextMetrics, Error> {
        let mut out = TextMetrics::default();
        let rc = unsafe { lib::pxui_shaper_measure(self.0, key, as_text(value), style, max_width, core::ptr::null(), &mut out) };
        if rc == 0 { Ok(out) } else { Err(Error::from_code(rc)) }
    }

    fn measure_spans(self,key:u64,value:&str,style:&PxuiTextStyle,max_width:f32,spans:&[TextSpan])->Result<TextMetrics,Error> {
        let spans=TextSpans::new(spans);
        let mut out=TextMetrics::default();
        let rc=unsafe { lib::pxui_shaper_measure(self.0,key,as_text(value),style,max_width,&spans,&mut out) };
        if rc==0 { Ok(out) } else { Err(Error::from_code(rc)) }
    }

    fn rasterize_rgba(self, key: u64, value: &str, style: &PxuiTextStyle, max_width: f32, scale: f32, color: [u8; 4], pixels: &mut Vec<u8>) -> Result<(u32, u32), Error> {
        let (mut width, mut height) = (0, 0);
        let mut call = |out, capacity| unsafe { lib::pxui_shaper_rasterize_rgba(self.0, key, as_text(value), style, max_width, scale, color[0], color[1], color[2], color[3], &mut width, &mut height, out, capacity) };
        pixels.clear();
        let required = call(core::ptr::null_mut(), 0);
        if required == usize::MAX { return Err(Error::InvalidInput); }
        pixels.try_reserve_exact(required).map_err(|_| Error::Allocation)?;
        pixels.resize(required, 0);
        if call(pixels.as_mut_ptr(), pixels.len()) != required { pixels.clear(); return Err(Error::Engine); }
        Ok((width, height))
    }
}

/// A text shaper of its own, owned by the library; layouts are cached by content.
///
/// A shaper may move to another thread (a worker owns its own), but it is not `Sync`: one thread at a time uses one shaper, and its
/// calls never overlap (the library keeps no thread-local state for it). A fork shares immutable font sources with its `Ui`.
pub struct Text(NonNull<PxuiShaper>);

// SAFETY: a shaper is a plain object of the library (its own font system and caches, no thread-local state, no pointer into the
// caller), so moving it between threads is fine as long as one thread uses it at a time, which `&mut self` and no `Sync` guarantee.
unsafe impl Send for Text {}

/// A worker-owned layout. Move it to its originating UI for installation between frames.
pub struct PreparedText {
    raw: NonNull<PxuiPreparedText>,
    metrics: TextMetrics,
}

/// Replaced UI storage. Return it to the worker for destruction; it cannot be installed again.
pub struct RetiredText(NonNull<PxuiPreparedText>);

// SAFETY: both records uniquely own library storage and immutable font-generation tokens, with no UI pointer or thread-local state.
unsafe impl Send for PreparedText {}
unsafe impl Send for RetiredText {}

impl PreparedText {
    /// Returns measurements of text prepared by the worker.
    ///
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// fn width(text: &pxui::PreparedText) -> f32 { text.metrics().width }
    /// let _ = width;
    /// ```
    pub fn metrics(&self)->TextMetrics { self.metrics }
}
impl Drop for PreparedText { fn drop(&mut self) { unsafe { lib::pxui_prepared_destroy(self.raw.as_ptr()) } } }
impl Drop for RetiredText { fn drop(&mut self) { unsafe { lib::pxui_prepared_destroy(self.0.as_ptr()) } } }

impl Text {
    /// Shapes `value` in `style` within `max_width` points (0: unbounded) with up to eight `spans` on this shaper, ready to install into the `Ui` it was forked from; do the work on a worker, install between frames.
    /// Installation needs a shaper forked from that `Ui` (`UiText::fork`); adding fonts or discovering fallback fonts afterwards invalidates the delivery. At most 1 MiB of UTF-8 and 4 MiB of glyph-list storage per record; rasterization stays cold.
    /// Allocates: the record and its glyph-list storage, once per call.
    /// Panics: never.
    /// Errors: `Error::InvalidInput` for more than eight or overlapping spans or text over the limits; `Error::Engine` when shaping fails.
    ///
    /// ```
    /// let style = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap().resolve(&pxui::Label::BODY);
    /// let mut text = pxui::Text::new(&[pxui::pragmasevka()]).unwrap();
    /// let prepared = text.prepare("Song title", &style, 0.0, &[]).unwrap();
    /// assert!(prepared.metrics().width > 0.0);
    /// ```
    pub fn prepare(&mut self,value:&str,style:&TextStyle,max_width:f32,spans:&[TextSpan])->Result<PreparedText,Error> {
        let spans=TextSpans::new(spans);
        let mut raw=core::ptr::null_mut();
        let mut metrics=TextMetrics::default();
        let rc=unsafe { lib::pxui_shaper_prepare(self.0.as_ptr(),as_text(value),&style.0,max_width,&spans,&mut raw,&mut metrics) };
        if rc!=0 { return Err(Error::from_code(rc)); }
        Ok(PreparedText { raw:NonNull::new(raw).expect("pxui: preparation succeeded without storage"),metrics })
    }
    /// Prepares text on a worker, using storage returned by an earlier install when provided.
    /// Set `replace_previous` when only the new layout will be drawn. A matching append keeps the shaping of complete paragraphs.
    /// A changed style, width or prefix shapes afresh.
    /// Allocates: initially and as storage grows. Shaping a changed paragraph can also allocate.
    /// Panics: never.
    /// Errors: as in `Text::prepare`; a returned storage record remains safe to destroy on failure.
    ///
    /// ```
    /// let mut ui = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    /// let style = ui.resolve(&pxui::Label::BODY);
    /// let mut text = ui.text_service().fork().unwrap();
    /// let prepared = text.prepare_reusing("first", &style, 100.0, &[], &mut None, false).unwrap();
    /// let mut retired = ui.text_service().install(prepared).ok();
    /// assert!(text.prepare_reusing("first line", &style, 100.0, &[], &mut retired, true).is_ok());
    /// ```
    pub fn prepare_reusing(&mut self, value: &str, style: &TextStyle, max_width: f32, spans: &[TextSpan],
        retired: &mut Option<RetiredText>, replace_previous: bool,
    ) -> Result<PreparedText, Error> {
        let spans = TextSpans::new(spans);
        let old = retired.as_ref().map_or(core::ptr::null_mut(), |record| record.0.as_ptr());
        let mut raw = core::ptr::null_mut();
        let mut metrics = TextMetrics::default();
        let rc = unsafe { lib::pxui_shaper_prepare_reusing(self.0.as_ptr(), as_text(value), &style.0, max_width,
            &spans, old, &mut raw, &mut metrics, u8::from(replace_previous)) };
        if rc != 0 { return Err(Error::from_code(rc)); }
        core::mem::forget(retired.take());
        NonNull::new(raw).map(|raw| PreparedText { raw, metrics }).ok_or(Error::State)
    }
    /// Enables the platform's font fallback for this shaper (Apple); the first missing character can discover and map a font file.
    /// Call it before the first use. A shaper with explicit fonts only stays deterministic without it.
    /// Allocates: nothing until a fallback font is first needed.
    /// Panics: never.
    /// Errors: `Error::State` once the shaper has been used or when the platform has no system fonts.
    ///
    /// ```
    /// let style = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap().resolve(&pxui::Label::BODY);
    /// let mut text = pxui::Text::new(&[pxui::pragmasevka()]).unwrap();
    /// let _ = text.enable_system_fonts(); // `Err(State)` where the platform has none
    /// ```
    pub fn enable_system_fonts(&mut self)->Result<(),Error> {
        let rc=unsafe { lib::pxui_shaper_system_fonts(self.0.as_ptr()) };
        if rc==0 { Ok(()) } else { Err(Error::from_code(rc)) }
    }
    /// Creates a shaper of its own holding `fonts` (each the bytes of a font file, copied), the first being the default; `None` when a font cannot be read
    /// or `fonts` is empty (shaping needs a font).
    /// A `Text` may move to another thread, but one thread at a time uses it.
    /// Allocates: the font system and caches, once; the font bytes are copied.
    /// Panics: never.
    /// Errors: `Error::InvalidInput` when a font cannot be read or there are more fonts than the library holds.
    ///
    /// ```
    /// let text = pxui::Text::new(&[pxui::pragmasevka()]);
    /// assert!(text.is_ok());
    /// ```
    pub fn new(fonts: &[&[u8]]) -> Result<Self, Error> {
        let fonts: Vec<Str> = fonts.iter().map(|font| Str { ptr: font.as_ptr(), len: font.len() }).collect();
        NonNull::new(unsafe { lib::pxui_shaper_create(fonts.as_ptr(), fonts.len()) }).map(Self).ok_or(Error::InvalidInput)
    }
    /// Adds the font `bytes` (copied) to this shaper and returns its index (the `Label::font` family that names it).
    /// Refused (`Error::InvalidInput`): empty, over 32 MiB, not a parseable font, or past 64 fonts or 256 MiB of fonts on this shaper
    /// (system fonts are separate: memory-mapped, demand-paged, 128 files, 256 MiB each, 1 GiB mapped).
    /// Allocates: a copy of the font bytes and its tables.
    /// Panics: never.
    ///
    /// ```
    /// let style = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap().resolve(&pxui::Label::BODY);
    /// let mut text = pxui::Text::new(&[pxui::pragmasevka()]).unwrap();
    /// assert_eq!(text.add_font(pxui::pragmasevka()), Ok(1));
    /// assert!(text.add_font(b"not a font").is_err()); // not a parseable font
    /// ```
    pub fn add_font(&mut self, bytes: &[u8]) -> Result<u32, Error> { Backing(self.0.as_ptr()).add_font(bytes) }
    /// Lays `value` out in `style` within `max_width` points (0: unbounded) and returns its size and line count, without drawing.
    /// `style` is resolved (`Ui::resolve` of the label the `Ui` draws it with). Layouts are cached by content, so measuring the same
    /// text and style again shapes nothing.
    /// Allocates: the first measurement of a text and style shapes and caches it; never for a cached one.
    /// Panics: never.
    /// Errors: `Error::InvalidInput` for a non-finite `max_width` or oversized text.
    ///
    /// ```
    /// let style = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap().resolve(&pxui::Label::BODY);
    /// let mut text = pxui::Text::new(&[pxui::pragmasevka()]).unwrap();
    /// let m = text.measure("Song title", &style, 0.0).unwrap();
    /// assert!(m.width > 0.0 && m.height > 0.0);
    /// ```
    pub fn measure(&mut self, value: &str, style: &TextStyle, max_width: f32) -> Result<TextMetrics, Error> { Backing(self.0.as_ptr()).measure(0, value, &style.0, max_width) }
    /// `measure` for one layout with up to eight ordered, disjoint UTF-8 byte ranges `spans` (a bold word shapes wider than a plain one).
    /// Allocates: as `measure`.
    /// Panics: never.
    /// Errors: `Error::InvalidInput` for bad spans (more than eight, overlapping, or off a character boundary) or oversized text.
    ///
    /// ```
    /// let style = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap().resolve(&pxui::Label::BODY);
    /// let mut text = pxui::Text::new(&[pxui::pragmasevka()]).unwrap();
    /// let bold = { let mut record = pxui::TextSpan::new(0, 4); record.weight = 700; record };
    /// assert!(text.measure_spans("Song title", &style, 0.0, &[bold]).unwrap().width > 0.0);
    /// ```
    pub fn measure_spans(&mut self,value:&str,style:&TextStyle,max_width:f32,spans:&[TextSpan])->Result<TextMetrics,Error> { Backing(self.0.as_ptr()).measure_spans(0,value,&style.0,max_width,spans) }
    /// `measure` returning only the width in points.
    /// Allocates: as `measure`.
    /// Panics: never.
    /// Errors: as `measure`.
    ///
    /// ```
    /// let style = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap().resolve(&pxui::Label::BODY);
    /// let mut text = pxui::Text::new(&[pxui::pragmasevka()]).unwrap();
    /// assert!(text.width("Song title", &style, 0.0).unwrap() > 0.0);
    /// ```
    pub fn width(&mut self, value: &str, style: &TextStyle, max_width: f32) -> Result<f32, Error> { self.measure(value, style, max_width).map(|m| m.width) }
    /// The text as straight-alpha RGBA8 written into `out` (cleared first): width and height; `out` holds `width * height * 4` bytes.
    /// Reuses `out`'s capacity.
    ///
    /// Allocates: only when `out`'s capacity is too small.
    /// Panics: never.
    ///
    /// ```
    /// let style = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap().resolve(&pxui::Label::BODY);
    /// let mut text = pxui::Text::new(&[pxui::pragmasevka()]).unwrap();
    /// let mut pixels = Vec::new();
    /// let (w, h) = text.rasterize_rgba("abc", &style, 0.0, 1.0, [255; 4], &mut pixels).unwrap();
    /// assert_eq!(pixels.len(), (w * h * 4) as usize);
    /// ```
    ///
    /// Errors: InvalidInput for empty or oversized text or a non-finite size; Allocation when the pixels cannot be reserved; Engine when rendering fails.
    pub fn rasterize_rgba(&mut self, value: &str, style: &TextStyle, max_width: f32, scale: f32, color: [u8; 4], out: &mut Vec<u8>) -> Result<(u32, u32), Error> {
        Backing(self.0.as_ptr()).rasterize_rgba(0, value, &style.0, max_width, scale, color, out)
    }
}

impl Drop for Text { fn drop(&mut self) { unsafe { lib::pxui_shaper_destroy(self.0.as_ptr()) } } }

/// The prepare queue's worker: one thread, owned by the host, that shapes text ahead of need for every `Ui` attached to it
/// (`Ui::set_text_worker`). There is no hidden or per-`Ui` thread: a host with many windows attaches them all to one worker.
/// Cost: the thread, and per attached `Ui` a fork of its font database (font bytes shared) and fixed buffers (128 requests,
/// 16 KiB of text, 32 installs a frame); at most 64 `Ui`s at once. Dropping it waits for at most one shaping call; `Ui`s still
/// attached shape inline.
///
/// Threads: a `TextWorker` may be created, shared (`&TextWorker` from `Ui`s on several threads) and dropped on any thread; each
/// `Ui` attaches on its own thread. The borrow in `Ui::set_text_worker` keeps a drop from racing an attach.
pub struct TextWorker(NonNull<PxuiTextWorker>);

// SAFETY: the library's worker object is internally synchronized (its mailbox is behind a mutex; attaching clones a reference
// under it), and it holds no pointer into the caller or any `Ui`; dropping it needs `&mut`/ownership, which no attach can hold.
unsafe impl Send for TextWorker {}
unsafe impl Sync for TextWorker {}

impl TextWorker {
    /// Starts the worker's thread; `Error::Engine` when the platform cannot start one.
    /// Allocates: the thread and its mailbox, once.
    /// Panics: never.
    ///
    /// ```
    /// let worker = pxui::TextWorker::new();
    /// assert!(worker.is_ok());
    /// ```
    pub fn new()->Result<TextWorker,Error> {
        NonNull::new(unsafe { lib::pxui_text_worker_create() }).map(TextWorker).ok_or(Error::Engine)
    }
}

impl Drop for TextWorker { fn drop(&mut self) { unsafe { lib::pxui_text_worker_destroy(self.0.as_ptr()) } } }

/// The text service of a `Ui`: its one font system and glyph atlas, reached from the `Ui` while building or from a `Paint` while
/// painting (where the painter holds it: measuring works, the calls that change or copy the font system answer `Error::State`).
pub struct UiText<'ui>(Service<'ui>);

enum Service<'ui> {
    Ui(&'ui mut Ui),
    Paint(NonNull<crate::sys::PxuiPaint>, core::marker::PhantomData<&'ui mut ()>),
}

impl Ui {
    /// The text style `style` shapes with: its unset fields the theme label's, its tracking in points. What `ui.label` (line-box
    /// text) would shape, so text measured or prepared with the result (`UiText`, a worker's `Text`) matches what the `Ui` draws.
    ///
    /// `Label` is the authoring style (theme-relative); `TextStyle` is the opaque resolved style a worker's `Text` shapes with. `caps`, `color`, `width` and
    /// `pad` are the label's box and ink, not shaping, so they are not in the result.
    /// Allocates: never.
    /// Panics: when the style does not resolve (a size that is not positive and finite, a tracking or line height that is not finite),
    /// or when the `Ui` has failed.
    ///
    /// ```
    /// let ui = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    /// const TITLE: pxui::Label = pxui::Label::BODY.size(20.0).tracking(-0.05);
    /// let style = ui.resolve(&TITLE);
    /// assert_eq!((style.size(), style.tracking()), (20.0, -0.05 * 20.0));
    /// ```
    #[track_caller]
    pub fn resolve(&self,style:&Label)->TextStyle {
        let mut out=PxuiTextStyle::default();
        crate::check(self,unsafe { lib::pxui_ui_resolve_label(self.0.as_ptr(),&pxui_types::ffi::PxuiLabelStyle::from(style),&mut out) });
        TextStyle(out, style.fields().color)
    }
    /// Sets a frame's node text in `style` with inline spans, preserving the complete accessibility label.
    /// A Fit height follows the lines as in `label`. An explicit style colour sets the node's text colour;
    /// otherwise the node's look supplies it. Plain `text`/`patch_text` clears the spans.
    ///
    /// Allocates: never when warm; text it has not shaped before is shaped once.
    /// Panics: never (refusals are errors).
    ///
    /// ```
    /// const NAME: pxui::Label = pxui::Label::BODY.line_height(20.0).color(pxui::theme::ColorToken::ACCENT);
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let node = ui.node("name", pxui::Node::DEFAULT);
    ///     let bold = { let mut record = pxui::TextSpan::new(0, 4); record.weight = 700; record };
    ///     ui.text_spans(&node, "Song title", NAME, &[bold]).unwrap();
    /// });
    /// ```
    ///
    /// Errors: InvalidInput for more than 256 (`TextSpans::MAX`) or overlapping spans or a style that does not resolve; Stale for a gone box.
    pub fn text_spans(&mut self,box_:&crate::Handle,text:&str,style:Label,spans:&[TextSpan])->Result<(),Error> {
        let packed;
        let spans=if spans.is_empty() { &NO_SPANS } else { packed=TextSpans::new(spans); &packed };
        let rc={
            #[cfg(feature = "static")]
            let rc = unsafe { pxui_abi_link::trusted::label_text_spans(self.0.as_ptr(), box_, as_text(text), style.fields(), spans) };
            #[cfg(not(feature = "static"))]
            let rc = unsafe { crate::sys::pxui_ui_text(self.0.as_ptr(), box_, as_text(text), &PxuiLabelStyle::from(&style), spans, 0) };
            rc
        };
        if rc==0 { Ok(()) } else { Err(Error::from_code(rc)) }
    }
    /// Places a keyed label in a rectangle relative to its parent, in logical points.
    ///
    /// Sets the size from `rect` and uses a plain text line box with the style's typography and
    /// color. The accessible name is the text, clipped at a UTF-8 boundary if it passes 64 KiB.
    /// Build inside a frame. Invalid geometry, an unloaded font or a nonpositive line height
    /// return `Error::InvalidInput`.
    /// Allocates: never when warm.
    /// Identity: the key resolves under the parent, like `Ui::node`.
    /// Panics: for a reserved prefix in an authored key.
    ///
    /// ```
    /// use pxui::{Label, Rect};
    /// pxui::doc::frames(1, &mut |ui| {
    ///     ui.label_at("title".into(), Rect::new(2.0, 4.0, 80.0, 18.0), "Songs", Label::BODY.line_height(18.0)).unwrap();
    /// });
    /// ```
    #[track_caller]
    pub fn label_at(&mut self, key: crate::Key, rect: pxui_types::geom::Rect, text: &str, style: Label) -> Result<Handle, crate::Error> {
        if let crate::Key::Label(label) = key { crate::authored(label); }
        let mut label = [0; 17];
        let mut out = Handle::default();
        let rc = unsafe { lib::pxui_ui_label_at(self.0.as_ptr(), crate::as_str(key.label(&mut label)), rect, crate::as_text(text), &pxui_types::ffi::PxuiLabelStyle::from(&style), &mut out) };
        crate::status(rc)?;
        Ok(out)
    }

    /// CSS line boxes with primary-font baseline rounding for a frame's node text in `style` (resolved as `resolve`); requires a
    /// positive line height.
    ///
    /// Allocates: never when warm; text it has not shaped before is shaped once.
    /// Panics: never (refusals are errors).
    ///
    /// ```
    /// const NAME: pxui::Label = pxui::Label::BODY.size(15.0).line_height(21.0);
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let node = ui.node("name", pxui::Node::DEFAULT);
    ///     ui.text_line_box(&node, "Song title", NAME, &[]).unwrap();
    /// });
    /// ```
    ///
    /// Errors: InvalidInput for a non-positive line height, bad spans or a style that does not resolve; Stale for a gone box.
    pub fn text_line_box(&mut self,box_:&crate::Handle,text:&str,style:Label,spans:&[TextSpan])->Result<(),Error> {
        let packed;
        let spans=if spans.is_empty() { &NO_SPANS } else { packed=TextSpans::new(spans); &packed };
        let rc={
            #[cfg(feature = "static")]
            let rc = unsafe { pxui_abi_link::trusted::label_text_line_box(self.0.as_ptr(), box_, as_text(text), style.fields(), spans) };
            #[cfg(not(feature = "static"))]
            let rc = unsafe { crate::sys::pxui_ui_text(self.0.as_ptr(), box_, as_text(text), &PxuiLabelStyle::from(&style), spans, 1) };
            rc
        };
        if rc==0 {Ok(())} else {Err(Error::from_code(rc))}
    }
    /// Attaches this `Ui` to `worker`, the prepare queue's thread, which any number of `Ui`s share (`None` detaches). Attached,
    /// the `Ui`'s virtual lists (`list`, sectioned lists, grids; measured lists below the viewport only) request the unseen text
    /// of the rows they build past the viewport, and `prewarm_text` requests text: it is shaped on the worker and installed
    /// before a later frame builds, so scrolling does not shape on the UI thread. Without a worker the `Ui` shapes inline. The
    /// `Ui` keeps no reference to `worker`: dropping the worker first leaves the `Ui` shaping inline. A worker serves at most 64
    /// `Ui`s at once. Call it between frames, on this `Ui`'s thread (the worker may be shared with `Ui`s on other threads).
    /// Allocates: a fork of this `Ui`'s font database (font bytes shared) and its lane's fixed buffers (128 requests, 16 KiB of
    /// text), once per attach; detaching frees them on the worker without waiting.
    /// Panics: never.
    /// Errors: `Error::State` inside a frame, or when the worker serves 64 `Ui`s already (this `Ui` is left detached).
    ///
    /// ```
    /// let worker = pxui::TextWorker::new().unwrap();
    /// let mut ui = pxui::doc::frames(1, &mut |ui| { ui.label("x", pxui::Label::DEFAULT); });
    /// ui.set_text_worker(Some(&worker)).unwrap();
    /// ui.set_text_worker(None).unwrap();
    /// ```
    pub fn set_text_worker(&mut self,worker:Option<&TextWorker>)->Result<(),Error> {
        let worker=worker.map_or(core::ptr::null(),|worker|worker.0.as_ptr().cast_const());
        let rc=unsafe { lib::pxui_ui_set_text_worker(self.0.as_ptr(),worker) };
        if rc==0 { Ok(()) } else { Err(Error::from_code(rc)) }
    }
    /// Asks the attached worker (`set_text_worker`) for `text` in `style` (resolved as `resolve`) within `max_width` points
    /// (0: unbounded, as `UiText::width`), the layout a label draws when it shows that text, style and width: it is shaped on
    /// the worker and installed before a later frame builds, so that frame does not shape it. Call it for text a coming frame
    /// will show (rows ahead of a scroll). Without a worker, or for cached or already requested text, it does nothing and
    /// returns `Ok`; a full lane (128 requests in flight) drops the request. Text a fast fling shows before its delivery still
    /// shapes on the frame: the contract's one named exception.
    ///
    /// Natural width: a `max_width` of 0 prepares the unbounded layout, which a label drawn at any width of at least its natural
    /// one (the widest line the unbounded layout measures) shows, with no layout on the UI thread: no line is wider than the
    /// width, so no wrap or ellipsis can change it. Physically left-aligned text only (equal to the bounded layout up to float rounding); centred or
    /// right-aligned text (right-to-left text too) places its glyphs by the width, so the unbounded layout serves exactly the natural width (a drawn width less than the natural one, or any
    /// finite `max_width`, is its own layout, found only at that same width). Prewarm a cell drawn at its measured width with 0.
    /// Allocates: never (the worker's fork of the fonts is renewed once after a font change, at the end of that frame).
    /// Panics: never.
    /// Errors: `Error::InvalidInput` for a negative or non-finite `max_width`, text over 16 KiB, or a style that does not
    /// resolve.
    ///
    /// ```
    /// const TITLE: pxui::Label = pxui::Label::BODY.line_height(20.0).lines(1).ellipsis();
    /// let worker = pxui::TextWorker::new().unwrap();
    /// let mut ui = pxui::doc::frames(1, &mut |ui| { ui.label("Song title", TITLE); });
    /// ui.set_text_worker(Some(&worker)).unwrap();
    /// ui.prewarm_text("Next song title", &TITLE, 240.0).unwrap();
    /// assert!(ui.prewarm_text("x", &TITLE, -1.0).is_err());
    /// ```
    pub fn prewarm_text(&mut self,text:&str,style:&Label,max_width:f32)->Result<(),Error> {
        let rc={
            #[cfg(feature = "static")]
            let rc = unsafe { pxui_abi_link::trusted::label_prewarm(self.0.as_ptr(), as_text(text), style.fields(), max_width) };
            #[cfg(not(feature = "static"))]
            let rc = unsafe { lib::pxui_ui_label_prewarm(self.0.as_ptr(), as_text(text), &PxuiLabelStyle::from(style), max_width) };
            rc
        };
        if rc==0 { Ok(()) } else { Err(Error::from_code(rc)) }
    }
    /// The `Ui`'s own text service: its font system and glyph atlas, for measuring, preparing and rasterizing outside a frame's build.
    /// Measurements through it share the caches the frames draw with.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// let mut ui = pxui::doc::frames(1, &mut |ui| { ui.label("x", pxui::Label::DEFAULT); });
    /// assert!(ui.text_service().width("abc", pxui::Label::BODY, None).unwrap() > 0.0);
    /// ```
    pub fn text_service(&mut self) -> UiText<'_> { UiText(Service::Ui(self)) }

    /// The label call of `label`, `label_fmt` and `label_digits`, returning the label's node: linked statically, the library's trusted
    /// entry with the style as it is; else `pxui_ui_label` with no record for `Label::DEFAULT` (every field unset: the C label), or
    /// the style as its record and, when it sets one, its box as a `PxuiLabelBox`.
    #[track_caller]
    #[inline(always)]
    pub(crate) fn label_call(&mut self, text: &str, style: &pxui_types::Label, digits: bool) -> crate::Handle {
        let mut out = crate::Handle::default();
        let variant = style.body_variant();
        if variant != 0 { self.set_variant(pxui_types::theme::BodyKind::label, variant); }
        #[cfg(feature = "static")]
        let rc = unsafe { pxui_abi_link::trusted::label_str(self.0.as_ptr(), text, style.fields(), digits, &mut out) };
        #[cfg(not(feature = "static"))]
        let rc = {
            // plain (the theme label's style and box): read off the fields, so the records are built only for a styled label
            let f = style.fields();
            let plain = !digits && f.font.is_none() && f.size.is_none() && f.weight.is_none() && f.tracking.is_none() && f.caps.is_none() && f.color.is_none()
                && f.width.is_none() && f.line_height.is_none() && f.pad.is_none() && f.wrap as u32 == 0 && f.max_lines == 0 && f.ellipsis as u32 == 0
                && f.align as u32 == 0 && f.features == 0 && f.variant == 0 && f.height.is_none() && f.role == pxui_types::a11y::Role::Label && !f.whole_pixels;
            if plain { unsafe { lib::pxui_ui_label(self.0.as_ptr(), as_str(text), core::ptr::null(), core::ptr::null(), &mut out) } }
            else {
                let record = pxui_types::ffi::PxuiLabelStyle { digits: digits as u8, ..pxui_types::ffi::PxuiLabelStyle::from(style) };
                let label_box = pxui_types::ffi::PxuiLabelBox::from(style);
                let boxed = label_box.set != 0 || label_box.whole_pixels != 0 || label_box.variant != 0;
                let label_box = if boxed { &label_box as *const pxui_types::ffi::PxuiLabelBox } else { core::ptr::null() };
                unsafe { lib::pxui_ui_label(self.0.as_ptr(), as_str(text), &record, label_box, &mut out) }
            }
        };
        if variant != 0 { self.set_variant(pxui_types::theme::BodyKind::label, 0); }
        crate::check(self, rc);
        out
    }
}

impl<'ui> UiText<'ui> {
    pub(crate) fn from_paint(paint: &'ui mut crate::Paint<'_>) -> UiText<'ui> {
        // `raw` commits the painter's open span: the service's calls are library calls
        UiText(Service::Paint(NonNull::new(paint.raw()).expect("a live painter"), core::marker::PhantomData))
    }

    /// The `Ui` behind the service; `Error::State` while a painter holds the font system.
    fn ui(&mut self) -> Result<*mut crate::sys::PxuiUi, Error> {
        match &self.0 { Service::Ui(ui) => Ok(ui.0.as_ptr()), Service::Paint(..) => Err(Error::State) }
    }
}

impl UiText<'_> {
    /// Enables the platform's font fallback for this `Ui` (Apple) before its first frame; a `Ui` with explicit fonts stays deterministic without it.
    /// A first missing character can then discover and map a font file.
    /// Allocates: nothing until a fallback font is first needed.
    /// Panics: never.
    /// Errors: `Error::State` once a frame has run or when the platform has no system fonts.
    ///
    /// ```
    /// let mut ui = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    /// let _ = ui.text_service().enable_system_fonts(); // `Err(State)` where the platform has none
    /// ```
    pub fn enable_system_fonts(&mut self)->Result<(),Error> {
        let rc=unsafe { lib::pxui_text_system_fonts(self.ui()?) };
        if rc==0 { Ok(()) } else { Err(Error::from_code(rc)) }
    }
    /// How much of the stem weight that macOS gives text the glyphs get: 1 (the default) is all of it, 0 the bare outline.
    /// Light ink gets more of it than dark ink. Advances, line breaks and carets do not depend on it; pixel fonts and
    /// colour glyphs stay as they are. A change draws everything again in the next frame.
    /// Allocates: glyphs are drawn into the atlas again as they are next shown.
    /// Panics: never.
    /// Errors: `Error::State` inside a frame, `Error::InvalidInput` for a value outside 0 to 1.
    ///
    /// ```
    /// let mut ui = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    /// ui.text_service().set_weight(0.5).unwrap();
    /// assert!(ui.text_service().set_weight(2.0).is_err());
    /// ```
    pub fn set_weight(&mut self, weight: f32) -> Result<(), Error> {
        let rc = unsafe { lib::pxui_text_weight(self.ui()?, weight) };
        if rc == 0 { Ok(()) } else { Err(Error::from_code(rc)) }
    }
    /// Between frames, clones the `Ui`'s font database into a `Text` for a worker, with a bounded cache for delivering layouts back.
    /// The fork keeps this `Ui`'s font identities, so what it prepares installs here. Move it to the worker thread.
    /// Allocates: the cloned font sources and the receiving cache, once.
    /// Panics: never.
    /// Errors: `Error::State` inside a frame or on a failed `Ui`.
    ///
    /// ```
    /// let mut ui = pxui::doc::frames(1, &mut |ui| { ui.label("x", pxui::Label::DEFAULT); });
    /// let worker_text = ui.text_service().fork();
    /// assert!(worker_text.is_ok());
    /// ```
    pub fn fork(&mut self)->Result<Text,Error> { NonNull::new(unsafe { lib::pxui_text_fork(self.ui()?) }).map(Text).ok_or(Error::State) }
    /// Between frames, adopts a layout a forked shaper prepared, without shaping or allocating; ordinary text with the same content, style and width then uses it.
    /// Glyph rasterization and atlas growth may still allocate. Success returns storage to hand back to the worker to destroy; failure returns the record with the error.
    /// Allocates: never.
    /// Panics: never.
    /// Errors: `Error::State` when the record was prepared by a shaper not forked from this `Ui`, or the fonts changed since; the record comes back with it.
    ///
    /// ```
    /// let mut ui = pxui::doc::frames(1, &mut |ui| { ui.label("x", pxui::Label::DEFAULT); });
    /// let style = ui.resolve(&pxui::Label::BODY); // on the UI thread; the value moves to the worker
    /// let mut worker = ui.text_service().fork().unwrap();
    /// let prepared = worker.prepare("Song title", &style, 0.0, &[]).unwrap();
    /// let retired = ui.text_service().install(prepared);
    /// assert!(retired.is_ok()); // send the `RetiredText` back to the worker to drop
    /// ```
    pub fn install(&mut self,prepared:PreparedText)->Result<RetiredText,(Error,PreparedText)> {
        let ui=match self.ui() { Ok(ui) => ui, Err(error) => return Err((error,prepared)) };
        let rc=unsafe { lib::pxui_text_install(ui,prepared.raw.as_ptr()) };
        if rc!=0 { return Err((Error::from_code(rc),prepared)); }
        let raw=prepared.raw;
        core::mem::forget(prepared);
        Ok(RetiredText(raw))
    }
    /// Adds the font `bytes` (copied) to the `Ui`'s font system and returns its index (the `Label::font` family that names it).
    /// Refused (`Error::InvalidInput`): empty, over 32 MiB, not a parseable font, or past 64 fonts or 256 MiB of fonts on this `Ui`
    /// (system fonts are separate: memory-mapped, demand-paged, 128 files, 256 MiB each, 1 GiB mapped).
    /// Fonts that layouts prepared on a fork were shaped with are no longer valid afterwards.
    /// Allocates: a copy of the font bytes and its tables.
    /// Panics: never.
    ///
    /// ```
    /// let mut ui = pxui::doc::frames(1, &mut |ui| { ui.label("x", pxui::Label::DEFAULT); });
    /// assert!(ui.text_service().add_font(pxui::pragmasevka()).is_ok());
    /// ```
    pub fn add_font(&mut self, bytes: &[u8]) -> Result<u32, Error> {
        let index = unsafe { lib::pxui_text_add_font(self.ui()?, Str { ptr: bytes.as_ptr(), len: bytes.len() }) };
        if index == u32::MAX { Err(Error::InvalidInput) } else { Ok(index) }
    }
    /// Register an embedded font and return its family index. Its immutable bytes are shared with forked shapers.
    /// The same size and count limits as `add_font` apply.
    /// Allocates: font tables and cache metadata at registration.
    /// Panics: never.
    /// Errors: `Error::InvalidInput` for an invalid font or a font past the service limits.
    ///
    /// ```
    /// let mut ui = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    /// assert_eq!(ui.text_service().add_static_font(pxui::pragmasevka()), Ok(1));
    /// ```
    pub fn add_static_font(&mut self, bytes: &'static [u8]) -> Result<u32, Error> {
        let index = unsafe { lib::pxui_text_add_static_font(self.ui()?, Str { ptr: bytes.as_ptr(), len: bytes.len() }) };
        if index == u32::MAX { Err(Error::InvalidInput) } else { Ok(index) }
    }
    /// The size of `value` in `style` (resolved as `Ui::resolve` resolves it, so as `ui.label` would shape it) within `max_width`
    /// points (None: natural width), without drawing; a worker measures the resolved style with `Text::measure`.
    /// Allocates: the first measurement of a text and style shapes and caches it; never for a cached one.
    /// Panics: never.
    /// Errors: `Error::InvalidInput` for a style that does not resolve, a non-finite `max_width` or oversized text.
    ///
    /// ```
    /// let mut ui = pxui::doc::frames(1, &mut |ui| { ui.label("x", pxui::Label::DEFAULT); });
    /// let m = ui.text_service().measure("Song title", pxui::Label::BODY, None).unwrap();
    /// assert!(m.width > 0.0);
    /// ```
    pub fn measure(&mut self, value: &str, style: Label, max_width: Option<f32>) -> Result<TextMetrics, Error> {
        self.measured(value, &style, max_width.unwrap_or(0.0), core::ptr::null())
    }
    /// `measure` for one layout with up to eight ordered, disjoint UTF-8 byte ranges `spans` (a bold word shapes wider than a plain one).
    /// Allocates: as `measure`.
    /// Panics: never.
    /// Errors: `Error::InvalidInput` for a style that does not resolve, bad spans or oversized text.
    ///
    /// ```
    /// let mut ui = pxui::doc::frames(1, &mut |ui| { ui.label("x", pxui::Label::DEFAULT); });
    /// let bold = { let mut record = pxui::TextSpan::new(0, 4); record.weight = 700; record };
    /// assert!(ui.text_service().measure_spans("Song title", pxui::Label::BODY, None, &[bold]).unwrap().width > 0.0);
    /// ```
    pub fn measure_spans(&mut self,value:&str,style:Label,max_width:Option<f32>,spans:&[TextSpan])->Result<TextMetrics,Error> {
        let spans=TextSpans::new(spans);
        self.measured(value, &style, max_width.unwrap_or(0.0), &spans)
    }

    /// The one body of `measure` and `measure_spans` (`spans` null: none), through the `Ui` or the painter that holds the service.
    fn measured(&mut self, value: &str, style: &Label, max_width: f32, spans: *const TextSpans) -> Result<TextMetrics, Error> {
        let mut out = TextMetrics::default();
        let rc = match &self.0 {
            Service::Paint(paint, _) => unsafe { lib::pxui_paint_label_measure(paint.as_ptr(), as_text(value), &PxuiLabelStyle::from(style), max_width, spans, &mut out) },
            #[cfg(feature = "static")]
            Service::Ui(ui) => unsafe { pxui_abi_link::trusted::label_measure(ui.0.as_ptr(), as_text(value), style.fields(), max_width, spans, &mut out) },
            #[cfg(not(feature = "static"))]
            Service::Ui(ui) => unsafe { lib::pxui_ui_label_measure(ui.0.as_ptr(), as_text(value), &PxuiLabelStyle::from(style), max_width, spans, &mut out) },
        };
        if rc == 0 { Ok(out) } else { Err(Error::from_code(rc)) }
    }
    /// `measure` returning only the width in points.
    /// Allocates: as `measure`.
    /// Panics: never.
    /// Errors: as `measure`.
    ///
    /// ```
    /// let mut ui = pxui::doc::frames(1, &mut |ui| { ui.label("x", pxui::Label::DEFAULT); });
    /// assert!(ui.text_service().width("Song title", pxui::Label::BODY, None).unwrap() > 0.0);
    /// ```
    pub fn width(&mut self, value: &str, style: Label, max_width: Option<f32>) -> Result<f32, Error> { self.measure(value, style, max_width).map(|m| m.width) }
    /// The text in `style` (resolved as `measure` resolves it) as straight-alpha RGBA8 written into `out` (cleared first): width and
    /// height; `out` holds `width * height * 4` bytes. Reuses `out`'s capacity.
    ///
    /// Allocates: only when `out`'s capacity is too small.
    /// Panics: never.
    ///
    /// ```
    /// let mut ui = pxui::doc::frames(1, &mut |ui| { ui.label("x", pxui::Label::DEFAULT); });
    /// let mut text = ui.text_service();
    /// let mut pixels = Vec::new();
    /// let (w, h) = text.rasterize_rgba("abc", pxui::Label::BODY, None, 1.0, [255; 4], &mut pixels).unwrap();
    /// assert_eq!(pixels.len(), (w * h * 4) as usize);
    /// ```
    ///
    /// Errors: InvalidInput for a style that does not resolve, empty or oversized text or a non-finite size; Allocation when the pixels
    /// cannot be reserved; Engine when rendering fails.
    pub fn rasterize_rgba(&mut self, value: &str, style: Label, max_width: Option<f32>, scale: f32, color: [u8; 4], out: &mut Vec<u8>) -> Result<(u32, u32), Error> {
        let max_width = max_width.unwrap_or(0.0);
        let ui = self.ui()?;
        let (mut width, mut height) = (0, 0);
        let mut call = |pixels: *mut u8, capacity: usize| {
            #[cfg(feature = "static")]
            let rc = unsafe { pxui_abi_link::trusted::label_rasterize_rgba(ui, as_text(value), style.fields(), max_width, scale, color[0], color[1], color[2], color[3], &mut width, &mut height, pixels, capacity) };
            #[cfg(not(feature = "static"))]
            let rc = unsafe { lib::pxui_ui_label_rasterize_rgba(ui, as_text(value), &PxuiLabelStyle::from(&style), max_width, scale, color[0], color[1], color[2], color[3], &mut width, &mut height, pixels, capacity) };
            rc
        };
        out.clear();
        let required = call(core::ptr::null_mut(), 0);
        if required == usize::MAX { return Err(Error::InvalidInput); }
        out.try_reserve_exact(required).map_err(|_| Error::Allocation)?;
        out.resize(required, 0);
        if call(out.as_mut_ptr(), out.len()) != required { out.clear(); return Err(Error::Engine); }
        Ok((width, height))
    }

    /// The glyph quads of `value` in `style` (resolved as `measure` resolves it), positioned at `origin` and scaled by `scale`, written
    /// into `out` (cleared first); the count. Reuses `out`'s capacity.
    ///
    /// Allocates: only when `out`'s capacity is too small.
    /// Panics: never.
    ///
    /// ```
    /// let mut ui = pxui::doc::frames(1, &mut |ui| { ui.label("x", pxui::Label::DEFAULT); });
    /// let mut glyphs = Vec::new();
    /// let n = ui.text_service().quads("abc", pxui::Label::BODY, None, pxui::Point::new(0.0, 0.0), 1.0, &mut glyphs).unwrap();
    /// assert_eq!((n, glyphs.len()), (3, 3));
    /// ```
    ///
    /// Errors: InvalidInput for a style that does not resolve, empty or oversized text or a non-finite size; Allocation when `out`
    /// cannot grow; Engine when the quads cannot be written.
    pub fn quads(&mut self, value: &str, style: Label, max_width: Option<f32>, origin: crate::Point, scale: f32, out: &mut Vec<TextGlyph>) -> Result<usize, Error> {
        let max_width = max_width.unwrap_or(0.0);
        let ui = self.ui()?;
        let call = |out, capacity| {
            #[cfg(feature = "static")]
            let rc = unsafe { pxui_abi_link::trusted::label_quads(ui, as_text(value), style.fields(), max_width, origin.x, origin.y, scale, out, capacity) };
            #[cfg(not(feature = "static"))]
            let rc = unsafe { lib::pxui_ui_label_quads(ui, as_text(value), &PxuiLabelStyle::from(&style), max_width, origin.x, origin.y, scale, out, capacity) };
            rc
        };
        out.clear();
        let count = call(core::ptr::null_mut(), 0);
        if count == usize::MAX { return Err(Error::InvalidInput); }
        out.try_reserve_exact(count).map_err(|_| Error::Allocation)?;
        out.resize(count, TextGlyph::default());
        let written = call(out.as_mut_ptr(), out.len());
        if written == usize::MAX { out.clear(); return Err(Error::Engine); }
        out.truncate(written.min(out.len()));
        Ok(out.len())
    }
}
