//! Text widgets with options: the text field, line field, value field (slide, scrub and validity callbacks), the text area, and the text edit the `Ui` keeps.
//! The non-generic bodies of the key-first calls in `author/fields.rs`.
use core::mem::MaybeUninit;
use crate::{Handle, ProseArea, ProseAreaResponse};
use pxui_types::ffi::{PxuiProseAreaDesc, PxuiProseAreaResult};
use crate::composite::{defer_callback_panic, deferred};
use crate::{as_str, as_text, check, lent_str, lent_string, live, AreaCallbacks, Key, LineField, LineFieldResponse, Response, TextArea, TextAreaResponse, TextField, TextFieldResponse, Ui, ValueCallbacks, ValueField, ValueFieldResponse};
use core::ffi::c_void;
use pxui_types::{geom::Rect, ffi::{AreaColorRange, AreaBracketsRange, AreaNotify, PxuiAreaCallbacks, PxuiResponse, PxuiColorSpan, PxuiCompletion, PxuiDescription, PxuiMaybeRange, PxuiNote, PxuiRange, PxuiRewrite, PxuiSplice, PxuiTextAreaDesc, PxuiTextFieldDesc, PxuiValueFieldDesc, Slice}, ui::{CodeContext, LineStep, TextEdit}, PxuiBox, Str};

pub use pxui_types::ui::ScrubPhase;

/// The most errors, notes, spans, splices and chips one `text_area` call takes (and half as many bracket pairs): they cross in stack buffers.
pub const AREA_DATA: usize = 64;

library!(lib {
    fn pxui_ui_text_area_prose(ui: *mut PxuiUi, desc: *const PxuiProseAreaDesc, node: *const pxui_types::Node, out: *mut PxuiProseAreaResult) -> i32;
    fn pxui_ui_text_area_prose_replace(ui: *mut PxuiUi, desc: *const PxuiProseAreaDesc, node: *const pxui_types::Node, replacement: Str, out: *mut PxuiProseAreaResult) -> i32;
    fn pxui_ui_text_area(ui: *mut PxuiUi, desc: *const PxuiTextAreaDesc, node: *const pxui_types::Node, cbs: *const PxuiAreaCallbacks, name: Str, out_text: *mut Str, out_changed: *mut u8, out_submitted: *mut u8, response: *mut PxuiResponse) -> i32;
    fn pxui_ui_text_area_ranges(ui: *mut PxuiUi, desc: *const PxuiTextAreaDesc, node: *const pxui_types::Node, cbs: *const PxuiAreaCallbacks, colors: AreaColorRange, brackets: AreaBracketsRange, name: Str, out_text: *mut Str, out_changed: *mut u8, out_submitted: *mut u8, response: *mut PxuiResponse) -> i32;
    fn pxui_ui_value_field(ui: *mut PxuiUi, desc: *const PxuiValueFieldDesc, valid: Option<extern "C" fn(*mut c_void, Str) -> u8>, slide: Option<extern "C" fn(*mut c_void, f32, *mut Str)>, scrub: Option<extern "C" fn(*mut c_void, Str, f32, u8, *mut Str)>, user: *mut c_void, name: Str, out_text: *mut Str, out_changed: *mut u8, out_editing: *mut u8, response: *mut PxuiResponse) -> i32;
    fn pxui_ui_patch_field(ui: *mut PxuiUi, box_: *const PxuiBox, desc: *const PxuiValueFieldDesc, text: Str, out: *mut u8) -> i32;
    fn pxui_ui_line_field(ui: *mut PxuiUi, x: f32, y: f32, w: f32, h: f32, grab: u8, placeholder: Str, label: Str, value: Str, name: Str, text: *mut Str, step: *mut u32, response: *mut PxuiResponse) -> i32;
    fn pxui_ui_text_field(ui: *mut PxuiUi, desc: *const PxuiTextFieldDesc, changed: *mut Str, out_changed: *mut u8, response: *mut PxuiResponse) -> i32;
    fn pxui_ui_text_field_styled(ui: *mut PxuiUi, desc: *const PxuiTextFieldDesc, style: *const pxui_types::ffi::PxuiLabelStyle, placeholder: Str, placeholder_color: u16, changed: *mut Str, out_changed: *mut u8, response: *mut PxuiResponse) -> i32;
    fn pxui_ui_load_text_edit(ui: *mut PxuiUi, key: i64, text: Str, out_text: *mut Str, caret: *mut u64, anchor: *mut u64) -> i32;
    fn pxui_ui_remember(ui: *mut PxuiUi, key: i64, text: Str, caret: u64, anchor: u64, typing: u8) -> i32;
});

// What the library's callbacks reach during one `value_field` call: the app's closures and the text a callback produced
// (lent to the library until the next callback).
struct Field<'a> {
    valid: &'a dyn Fn(&str) -> bool,
    slide: Option<&'a crate::SlideFn<'a>>,
    scrub: Option<&'a crate::ScrubFn<'a>>,
    produced: String,
}

fn text<'a>(value: Str) -> Option<&'a str> {
    if value.len != 0 && value.ptr.is_null() { return None; }
    core::str::from_utf8(if value.len == 0 { &[] } else { unsafe { core::slice::from_raw_parts(value.ptr, value.len) } }).ok()
}

/// Runs an app closure for a library callback: nothing once a panic is waiting, and a panic is kept to resume at the call.
/// The callback stores its result through its captures; on a skip or a panic the caller's fallback stays.
fn guarded(f: &mut dyn FnMut()) {
    if deferred() { return; }
    if let Err(panic) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) { defer_callback_panic(panic); }
}

extern "C" fn valid_call(user: *mut c_void, value: Str) -> u8 {
    let field = unsafe { &*user.cast::<Field>() };
    let Some(value) = text(value) else { return 0 };
    { let mut out = 0; guarded(&mut || out = (field.valid)(value) as u8); out }
}

extern "C" fn slide_call(user: *mut c_void, fraction: f32, out: *mut Str) {
    let field = unsafe { &mut *user.cast::<Field>() };
    let Some(slide) = field.slide else { return };
    field.produced = { let mut out = String::new(); guarded(&mut || out = slide(fraction)); out };
    unsafe { *out = as_str(&field.produced); }
}

extern "C" fn scrub_call(user: *mut c_void, origin: Str, dx: f32, coarse: u8, out: *mut Str) {
    let field = unsafe { &mut *user.cast::<Field>() };
    let (Some(scrub), Some(origin)) = (field.scrub, text(origin)) else { return };
    field.produced = { let mut out = String::new(); guarded(&mut || out = scrub(origin, dx, coarse != 0)); out };
    unsafe { *out = as_str(&field.produced); }
}

fn value_desc<'a>(rect: Rect, o: &ValueField<'a>, label: &'a str, value: &'a str) -> PxuiValueFieldDesc {
        let has = |present: bool, flag: u32| if present { flag } else { 0 };
        let (lead, lead_color) = o.lead.unwrap_or(("", Default::default()));
        let (trail, trail_color) = o.trail.unwrap_or(("", Default::default()));
    PxuiValueFieldDesc {
            size: core::mem::size_of::<PxuiValueFieldDesc>() as u32,
            flags: has(o.left, PxuiValueFieldDesc::LEFT) | has(o.edit, PxuiValueFieldDesc::EDIT) | has(o.bare, PxuiValueFieldDesc::BARE) | has(o.kept_drag, PxuiValueFieldDesc::KEPT_DRAG)
                | has(o.size.is_some(), PxuiValueFieldDesc::HAS_SIZE) | has(o.fraction.is_some(), PxuiValueFieldDesc::HAS_FRACTION) | has(o.tracking.is_some(), PxuiValueFieldDesc::HAS_TRACKING)
                | has(o.line.is_some(), PxuiValueFieldDesc::HAS_LINE) | has(o.lead.is_some(), PxuiValueFieldDesc::HAS_LEAD) | has(o.trail.is_some(), PxuiValueFieldDesc::HAS_TRAIL)
                | has(o.display.is_some(), PxuiValueFieldDesc::HAS_DISPLAY) | has(o.placeholder.is_some(), PxuiValueFieldDesc::HAS_PLACEHOLDER),
            font_size: o.size.map_or(0, engine), fraction: o.fraction.unwrap_or_default(), tracking: o.tracking.unwrap_or_default(),
            line: o.line.unwrap_or_default(), lead_color, trail_color, reserved: [0; 4], x: rect.x, y: rect.y, width: rect.w, height: rect.h,
            display: as_str(o.display.unwrap_or("")), placeholder: as_str(o.placeholder.unwrap_or("")),
            lead: as_str(lead), trail: as_str(trail), label: as_str(label), value: as_str(value),
        }
}

/// What the library's text area callbacks reach: the app's closures, and the data a callback produced (lent to the library
/// until its next callback).
struct Area<'a> {
    cb: &'a AreaCallbacks<'a>,
    colors: Vec<PxuiColorSpan>, ranges: Vec<PxuiRange>, completions: Vec<PxuiCompletion>, completion_texts: Vec<pxui_types::ui::Completion>, produced: String, description: Option<String>,
}

thread_local! { static DESCRIPTION: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) }; }

impl Drop for Area<'_> {
    fn drop(&mut self) {
        if let Some(mut doc) = self.description.take() {
            // Oversized callback output is clipped for display. Keep only display-sized scratch.
            if doc.capacity() <= crate::MAX_LABEL_BYTES * 2 {
                doc.clear();
                let _ = DESCRIPTION.try_with(|pool| pool.borrow_mut().push(doc));
            }
        }
    }
}

fn area<'a>(user: *mut c_void) -> &'a mut Area<'a> { unsafe { &mut *user.cast::<Area>() } }
fn lend(value: &str) -> Str { as_str(value) }
/// A byte offset the library reports as the engine counts it (`i64`, never negative) as the wrapper's `usize`.
fn offset(at: i64) -> usize { at.max(0) as usize }
/// A byte offset of the wrapper's values as the library counts it.
///
/// Panics: when `at` is over `i64::MAX` (documented on the calls that take offsets; in a callback it surfaces at the widget call).
fn engine(at: usize) -> i64 { i64::try_from(at).expect("pxui: a byte offset over i64::MAX") }
fn utf8<'a>(value: Str) -> &'a str {
    text(value).unwrap_or_else(|| { defer_callback_panic(Box::new("pxui: the library lent text that is not UTF-8")); "" })
}

extern "C" fn on_context(user: *mut c_void, x: f32, y: f32) { let a = area(user); if let Some(f) = &a.cb.on_context { guarded(&mut || f((x, y))) } }
extern "C" fn on_scrub(user: *mut c_void, phase: u32) { let a = area(user); if let Some(f) = &a.cb.on_scrub { guarded(&mut || f(if phase == 0 { ScrubPhase::Live } else { ScrubPhase::Done })) } }
extern "C" fn on_scrub_edit(user: *mut c_void, start: i64, end: i64, value: Str) { let a = area(user); if let Some(f) = &a.cb.on_scrub_edit { guarded(&mut || f((offset(start), offset(end)), utf8(value))) } }
extern "C" fn on_click(user: *mut c_void, at: i64, flag: u8) { let a = area(user); if let Some(f) = &a.cb.on_click { guarded(&mut || f(offset(at), flag != 0)) } }
extern "C" fn on_caret(user: *mut c_void, at: i64) { let a = area(user); if let Some(f) = &a.cb.on_caret { guarded(&mut || f(offset(at))) } }
extern "C" fn on_caret_move(user: *mut c_void, at: i64) { let a = area(user); if let Some(f) = &a.cb.on_caret_move { guarded(&mut || f(offset(at))) } }
extern "C" fn on_select(user: *mut c_void, start: i64, end: i64) { let a = area(user); if let Some(f) = &a.cb.on_select { guarded(&mut || f((offset(start), offset(end)))) } }
extern "C" fn on_drop(user: *mut c_void, at: i64, dropped: u8, kind: Str, value: Str) {
    let a = area(user);
    if let Some(f) = &a.cb.on_drop {
        let payload = crate::PayloadRef { kind: utf8(kind), value: utf8(value) };
        guarded(&mut || f(offset(at), if dropped == 0 { crate::DropRef::Hover(payload) } else { crate::DropRef::Dropped(payload) }))
    }
}
extern "C" fn colorize(user: *mut c_void, value: Str, out: *mut Slice<PxuiColorSpan>) {
    colorize_range(user, value, 0, value.len as i64, out);
}
extern "C" fn colorize_range(user: *mut c_void, value: Str, start: i64, end: i64, out: *mut Slice<PxuiColorSpan>) {
    let a = area(user);
    if a.cb.language.is_none() { return; }
    let value = utf8(value);
    // Scratch spans reuse capacity; mapped into `a.colors` which also keeps capacity.
    thread_local!(static SPANS: std::cell::RefCell<Vec<(usize, usize, pxui_types::geom::Rgba)>> =
        const { std::cell::RefCell::new(Vec::new()) });
    let mut spans = SPANS.with(|cell| std::mem::take(&mut *cell.borrow_mut()));
    spans.clear();
    guarded(&mut || {
        if let Some(l) = &a.cb.language {
            if let Some(f) = l.colorize_range { f(value, offset(start)..offset(end), &mut spans); } else { (l.colorize)(value, &mut spans); }
        }
    });
    a.colors.clear();
    a.colors.extend(spans.iter().map(|&(start, end, color)| PxuiColorSpan { start: engine(start), end: engine(end), color, reserved: 0 }));
    SPANS.with(|cell| *cell.borrow_mut() = spans);
    unsafe { *out = Slice { ptr: a.colors.as_ptr(), len: a.colors.len() }; }
}
extern "C" fn brackets(user: *mut c_void, value: Str, out: *mut Slice<PxuiRange>) {
    brackets_range(user, value, 0, value.len as i64, out);
}
extern "C" fn brackets_range(user: *mut c_void, value: Str, start: i64, end: i64, out: *mut Slice<PxuiRange>) {
    let a = area(user);
    let Some(l) = &a.cb.language else { return };
    let value = utf8(value);
    thread_local!(static PAIRS: std::cell::RefCell<Vec<(usize, usize)>> = const { std::cell::RefCell::new(Vec::new()) });
    let mut pairs = PAIRS.with(|buf| std::mem::take(&mut *buf.borrow_mut()));
    pairs.clear();
    guarded(&mut || match l.brackets_range {
        Some(f) => f(value, offset(start)..offset(end), &mut pairs),
        None => pairs = (l.brackets)(value),
    });
    a.ranges.clear();
    a.ranges.extend(pairs.iter().map(|&(start, end)| PxuiRange { start: engine(start), end: engine(end) }));
    PAIRS.with(|buf| *buf.borrow_mut() = pairs);
    unsafe { *out = Slice { ptr: a.ranges.as_ptr(), len: a.ranges.len() }; }
}
extern "C" fn indent(user: *mut c_void, value: Str, caret: i64, out: *mut Str) {
    let a = area(user);
    let Some(l) = &a.cb.language else { return };
    a.produced = { let mut out = String::new(); guarded(&mut || out = (l.indent)(utf8(value), offset(caret))); out };
    unsafe { *out = lend(&a.produced); }
}
extern "C" fn complete(user: *mut c_void, value: Str, caret: i64, out: *mut Slice<PxuiCompletion>) {
    let a = area(user);
    let Some(l) = &a.cb.language else { return };
    let value = utf8(value);
    a.completion_texts = { let mut out = Vec::new(); guarded(&mut || out = (l.complete)(value, offset(caret))); out };
    a.completions = a.completion_texts.iter().map(|c| PxuiCompletion { start: { let mut out = 0; guarded(&mut || out = engine(c.replace.0)); out }, end: { let mut out = 0; guarded(&mut || out = engine(c.replace.1)); out }, insert: lend(&c.insert), label: lend(&c.label), detail: lend(&c.detail), doc: lend(&c.doc) }).collect();
    unsafe { *out = Slice { ptr: a.completions.as_ptr(), len: a.completions.len() }; }
}
extern "C" fn describe(user: *mut c_void, value: Str, at: i64, out: *mut PxuiDescription) {
    let a = area(user);
    let Some(l) = &a.cb.language else { return };
    let value = utf8(value);
    let doc = a.description.get_or_insert_with(|| DESCRIPTION.try_with(|pool| pool.borrow_mut().pop()).ok().flatten().unwrap_or_default());
    doc.clear();
    match { let mut out = None; guarded(&mut || out = (l.describe)(value, offset(at), doc).map(|(start, end)| (engine(start), engine(end)))); out } {
        Some((start, end)) => { unsafe { *out = PxuiDescription { has: 1, reserved: [0; 7], start, end, text: lend(doc) }; } }
        None => unsafe { (*out).has = 0 },
    }
}
extern "C" fn number_at(user: *mut c_void, value: Str, at: i64, out: *mut PxuiMaybeRange) {
    let a = area(user);
    let Some(l) = &a.cb.language else { return };
    let value = utf8(value);
    unsafe { *out = match { let mut out = None; guarded(&mut || out = (l.number_at)(value, offset(at)).map(|(start, end)| (engine(start), engine(end)))); out } { Some((start, end)) => PxuiMaybeRange { has: 1, reserved: [0; 7], start, end }, None => PxuiMaybeRange::default() }; }
}
extern "C" fn context_at(user: *mut c_void, value: Str, caret: i64) -> u32 {
    let a = area(user);
    let Some(l) = &a.cb.language else { return 0 };
    match { let mut out = CodeContext::Code; guarded(&mut || out = (l.context_at)(utf8(value), offset(caret))); out } { CodeContext::Code => 0, CodeContext::String => 1, CodeContext::Comment => 2 }
}
extern "C" fn rewrite(user: *mut c_void, value: Str, caret: i64, out: *mut PxuiRewrite) {
    let a = area(user);
    let Some(f) = a.cb.language.as_ref().and_then(|l| l.rewrite) else { return };
    let input = value;
    let value = utf8(value);
    let (text, caret) = {
        let mut out: (Option<String>, i64) = (None, caret);
        guarded(&mut || out = { let (text, at) = f(value, offset(caret)); (text, engine(at)) });
        out
    };
    match text {
        Some(text) => {
            a.produced = text;
            unsafe { *out = PxuiRewrite { text: lend(&a.produced), caret }; }
        }
        // Unchanged: lend the caller's own bytes so the engine skips a copy.
        None => unsafe { *out = PxuiRewrite { text: input, caret }; },
    }
}

/// A text input's response as its call reported it, `changed` as the call's text said.
pub(crate) fn input_response(out: &PxuiResponse, changed: bool) -> Response { Response { changed, ..crate::kit_ext::response(out) } }

impl Ui {
    pub(crate) fn text_area_prose_keyed(
        &mut self,
        key: Key,
        value: &str,
        node: &crate::Node,
        o: &ProseArea<'_>,
        replacement: Option<&str>,
    ) -> Result<ProseAreaResponse<'_>, crate::Error> {
        use crate::{Error, Rgba};
        use pxui_types::ffi::{PxuiProseAreaDesc as Desc, Strided};
        let mut label = [0; 17];
        let (preview, preview_at, preview_inks) = match o.preview {
            Some(p) => (
                p.text,
                u32::try_from(p.at).map_err(|_| Error::InvalidInput)?,
                [p.background, p.strike],
            ),
            None => ("", 0, [Rgba::CLEAR; 2]),
        };
        let selection = match o.selection {
            Some([a, b]) => [
                u32::try_from(a).map_err(|_| Error::InvalidInput)?,
                u32::try_from(b).map_err(|_| Error::InvalidInput)?,
            ],
            None => [0; 2],
        };
        let has = |condition, flag| if condition { flag } else { 0 };
        let desc = Desc {
            size: core::mem::size_of::<Desc>() as u32,
            flags: has(o.heading.is_some(), Desc::HEADING)
                | has(o.selection.is_some(), Desc::SELECTION)
                | has(o.focus == Some(true), Desc::FOCUS)
                | has(o.focus == Some(false), Desc::BLUR)
                | has(o.menu_input, Desc::MENU_INPUT),
            key: as_text(key.label(&mut label)),
            name: as_str(o.name),
            value: as_text(value),
            placeholder: as_str(o.placeholder),
            body: (&o.body).into(),
            heading: (&o.heading.unwrap_or(o.body)).into(),
            preview: as_text(preview),
            marks: Strided::of(o.marks),
            measure: o.measure,
            max_bytes: o.max_bytes,
            preview_at,
            selection,
            command: o.command.map_or(0, |command| command as u32),
            preview_inks,
            selection_inks: o.selection_inks,
            caret_ink: o.caret_ink,
            placeholder_ink: o.placeholder_ink,
        };
        let mut out = PxuiProseAreaResult {
            size: core::mem::size_of::<PxuiProseAreaResult>() as u32,
            response: PxuiResponse::EMPTY,
            text: Str::default(),
            selection: [0; 2],
            caret: Rect::default(),
            changed: 0,
            submitted: 0,
            reserved: [0; 6],
        };
        let rc = unsafe {
            match replacement {
                Some(text) => lib::pxui_ui_text_area_prose_replace(
                    self.0.as_ptr(),
                    &desc,
                    node,
                    as_text(text),
                    &mut out,
                ),
                None => lib::pxui_ui_text_area_prose(self.0.as_ptr(), &desc, node, &mut out),
            }
        };
        if rc != 0 {
            return Err(Error::from_code(rc));
        }
        Ok(ProseAreaResponse {
            response: input_response(&out.response, out.changed != 0),
            changed: (out.changed != 0).then(|| lent_str(out.text)),
            selection: out.selection.map(|n| n as usize),
            caret: out.caret,
            submitted: out.submitted != 0,
        })
    }

    /// The one body of `text_field`: the key's label, the body variant around the engine call.
    #[track_caller]
    pub(crate) fn text_field_key(&mut self, key: Key, value: &str, field: &TextField<'_>, bare: Option<(&crate::Label, &str, u16)>) -> TextFieldResponse<'_> {
        let mut id_label = [0u8; 17];
        let label = key.label(&mut id_label);
        let mut out = PxuiResponse::EMPTY;
        let variant = if bare.is_some() { 0 } else { field.body_variant() };
        let traits = field.traits();
        if variant != 0 { self.set_variant(pxui_types::theme::BodyKind::text_field, variant); }
        // static: a Rust key and value are UTF-8 by their types, so the trusted entry checks only their lengths
        #[cfg(feature = "static")]
        let changed = { let mut changed = None; check(self, unsafe { pxui_abi_link::trusted::text_field(self.0.as_ptr(), label, field.accessible_name(), value, traits, field.focus, field.secure, bare.map(|(label, prompt, color)| (label.fields(), prompt, color)), &mut changed, &mut out) }); changed };
        #[cfg(not(feature = "static"))]
        let changed = {
            let (mut changed, mut did_change) = (Str::default(), 0);
            let desc = PxuiTextFieldDesc {
                size: core::mem::size_of::<PxuiTextFieldDesc>() as u32, autocorrect: traits.autocorrects() as u8, capitalization: traits.capitalizes() as u8, action: traits.return_key() as u8, reserved: 0,
                key: as_text(label), name: as_str(field.accessible_name()), value: as_text(value), variant, reserved_variant: [field.focus, field.secure as u8, traits.uses_email_keyboard() as u8, 0, 0, 0],
            };
            let rc = if let Some((style, prompt, color)) = bare {
                let style = pxui_types::ffi::PxuiLabelStyle::from(style);
                unsafe { lib::pxui_ui_text_field_styled(self.0.as_ptr(), &desc, &style, as_str(prompt), color, &mut changed, &mut did_change, &mut out) }
            } else {
                unsafe { lib::pxui_ui_text_field(self.0.as_ptr(), &desc, &mut changed, &mut did_change, &mut out) }
            };
            check(self, rc);
            (did_change != 0).then_some(changed)
        };
        if variant != 0 { self.set_variant(pxui_types::theme::BodyKind::text_field, 0); }
        TextFieldResponse { response: input_response(&out, changed.is_some()), changed: changed.map(lent_str) }
    }

    /// The one body of `line_field`.
    #[track_caller]
    pub(crate) fn line_field_key(&mut self, key: Key, value: &str, rect: Rect, field: &LineField<'_>) -> LineFieldResponse<'_> {
        let mut id_label = [0u8; 17];
        let label = key.label(&mut id_label);
        let (mut text, mut step, mut out) = (Str::default(), 0, PxuiResponse::EMPTY);
        check(self, unsafe { lib::pxui_ui_line_field(self.0.as_ptr(), rect.x, rect.y, rect.w, rect.h, field.grab as u8, as_str(field.placeholder), as_str(label), as_text(value), as_str(field.name), &mut text, &mut step, &mut out) });
        let edited = lent_str(text);
        let changed = (edited != value).then_some(edited);
        LineFieldResponse { response: input_response(&out, changed.is_some()), changed, step: match step { 1 => LineStep::Next, 2 => LineStep::Previous, 3 => LineStep::Close, _ => LineStep::None } }
    }

    /// The one body of `text_area`.
    #[track_caller]
    pub(crate) fn text_area_node(&mut self, key: Key, value: &str, node: pxui_types::Node, o: &TextArea<'_>, cb: &AreaCallbacks<'_>) -> TextAreaResponse<'_> {
        let mut id_label = [0u8; 17];
        let label = key.label(&mut id_label);
        let lang = cb.language.as_ref();
        #[cfg(feature = "static")]
        if !o.wrap && o.reveal.is_none() && o.select.is_none()
            && o.errors.is_empty() && o.notes.is_empty() && o.spans.is_empty()
            && o.splices.is_empty() && o.chips.is_empty()
            && lang.is_none() && cb.on_context.is_none() && cb.on_scrub.is_none()
            && cb.on_scrub_edit.is_none() && cb.on_click.is_none() && cb.on_caret.is_none()
            && cb.on_caret_move.is_none() && cb.on_select.is_none() && cb.on_drop.is_none()
        {
            return self.text_area_static(label, value, &node, o.name, None);
        }
        // the data crosses in fixed stack buffers (no heap per call): at most `AREA_DATA` of each kind, `AREA_DATA / 2` bracket pairs
        assert!(o.errors.len() <= AREA_DATA && o.notes.len() <= AREA_DATA && o.spans.len() <= AREA_DATA && o.splices.len() <= AREA_DATA && o.chips.len() <= AREA_DATA
            && lang.is_none_or(|l| l.pairs.len() <= AREA_DATA / 2), "pxui: a text area takes at most {AREA_DATA} errors, notes, spans, splices and chips and {} bracket pairs", AREA_DATA / 2);
        // only the slots the call's data fills are written (and only they cross): zeroing all of them, about 7 KiB, cost each frame more
        // than the rest of the call
        let mut errors = [const { MaybeUninit::<i64>::uninit() }; AREA_DATA];
        let mut messages = [const { MaybeUninit::<PxuiNote>::uninit() }; AREA_DATA];
        let mut spans = [const { MaybeUninit::<PxuiRange>::uninit() }; AREA_DATA];
        let mut splice = [const { MaybeUninit::<PxuiSplice>::uninit() }; AREA_DATA];
        let mut chips = [const { MaybeUninit::<PxuiColorSpan>::uninit() }; AREA_DATA];
        let mut pairs = [const { MaybeUninit::<u32>::uninit() }; AREA_DATA];
        for (slot, line) in errors.iter_mut().zip(o.errors) { slot.write(engine(*line)); }
        for (slot, n) in messages.iter_mut().zip(o.notes) { slot.write(PxuiNote { line: engine(n.line), start: n.range.map_or(0, |r| engine(r.0)), end: n.range.map_or(0, |r| engine(r.1)), has_range: n.range.is_some() as u8, reserved: [0; 7], text: as_str(n.text) }); }
        for (slot, (start, end)) in spans.iter_mut().zip(o.spans) { slot.write(PxuiRange { start: engine(*start), end: engine(*end) }); }
        for (slot, s) in splice.iter_mut().zip(o.splices) { slot.write(PxuiSplice { start: engine(s.start), end: engine(s.end), text: as_text(s.text) }); }
        for (slot, (start, end, color)) in chips.iter_mut().zip(o.chips) { slot.write(PxuiColorSpan { start: engine(*start), end: engine(*end), color: *color, reserved: 0 }); }
        let pair_count = lang.map_or(0, |l| l.pairs.len());
        if let Some(l) = lang { for (slot, (open, close)) in pairs.chunks_exact_mut(2).zip(l.pairs) { slot[0].write(*open as u32); slot[1].write(*close as u32); } }
        let has = |on: bool, flag: u32| if on { flag } else { 0 };
        let desc = PxuiTextAreaDesc {
            size: core::mem::size_of::<PxuiTextAreaDesc>() as u32,
            flags: has(o.wrap, PxuiTextAreaDesc::WRAP) | has(o.reveal.is_some(), PxuiTextAreaDesc::HAS_REVEAL) | has(o.select.is_some(), PxuiTextAreaDesc::HAS_SELECT)
                | has(lang.is_some(), PxuiTextAreaDesc::HAS_LANGUAGE) | has(lang.is_some_and(|l| l.rewrite.is_some()), PxuiTextAreaDesc::HAS_REWRITE),
            // ignored: `node` lays the area out
            x: 0.0, y: 0.0, width: 0.0, height: 0.0, reveal: o.reveal.map_or(0, |r| engine(r.at)), reveal_nonce: o.reveal.map_or(0, |r| r.request as i64),
            select: o.select.map_or(PxuiRange::default(), |(start, end)| PxuiRange { start: engine(start), end: engine(end) }), label: as_str(label), value: as_text(value),
            errors: Slice { ptr: errors.as_ptr().cast(), len: o.errors.len() }, messages: Slice { ptr: messages.as_ptr().cast(), len: o.notes.len() },
            spans: Slice { ptr: spans.as_ptr().cast(), len: o.spans.len() }, splice: Slice { ptr: splice.as_ptr().cast(), len: o.splices.len() }, chips: Slice { ptr: chips.as_ptr().cast(), len: o.chips.len() },
            comment: as_str(lang.map_or("", |l| l.comment)), pairs: Slice { ptr: pairs.as_ptr().cast(), len: pair_count * 2 },
        };
        // ponytail: keep Area callback buffers across text_area calls (warm typing).
        thread_local!(static AREA_BUF: std::cell::RefCell<(Vec<PxuiColorSpan>, Vec<PxuiRange>, Vec<PxuiCompletion>, Vec<pxui_types::ui::Completion>, String)> =
            const { std::cell::RefCell::new((Vec::new(), Vec::new(), Vec::new(), Vec::new(), String::new())) });
        let (colors, ranges, completions, completion_texts, produced) = AREA_BUF.with(|b| {
            let mut b = b.borrow_mut();
            b.0.clear();
            b.1.clear();
            b.2.clear();
            b.3.clear();
            b.4.clear();
            (std::mem::take(&mut b.0), std::mem::take(&mut b.1), std::mem::take(&mut b.2), std::mem::take(&mut b.3), std::mem::take(&mut b.4))
        });
        let mut ctx = Area { cb, colors, ranges, completions, completion_texts, produced, description: None };

        let ranges: (AreaColorRange, AreaBracketsRange) = (
            lang.and_then(|l| l.colorize_range).map(|_| colorize_range as _),
            lang.and_then(|l| l.brackets_range).map(|_| brackets_range as _),
        );
        let cbs = PxuiAreaCallbacks {
            size: core::mem::size_of::<PxuiAreaCallbacks>() as u32, reserved: 0, user: &mut ctx as *mut Area as *mut c_void,
            on_context: cb.on_context.is_some().then_some(on_context as extern "C" fn(*mut c_void, f32, f32)),
            on_scrub: cb.on_scrub.is_some().then_some(on_scrub as extern "C" fn(*mut c_void, u32)),
            on_scrub_edit: cb.on_scrub_edit.is_some().then_some(on_scrub_edit as extern "C" fn(*mut c_void, i64, i64, Str)),
            on_click: cb.on_click.is_some().then_some(on_click as extern "C" fn(*mut c_void, i64, u8)),
            on_caret: cb.on_caret.is_some().then_some(on_caret as extern "C" fn(*mut c_void, i64)),
            on_caret_move: cb.on_caret_move.is_some().then_some(on_caret_move as extern "C" fn(*mut c_void, i64)),
            on_select: cb.on_select.is_some().then_some(on_select as extern "C" fn(*mut c_void, i64, i64)) as AreaNotify,
            on_drop: cb.on_drop.is_some().then_some(on_drop as extern "C" fn(*mut c_void, i64, u8, Str, Str)),
            colorize: lang.map(|_| colorize as extern "C" fn(*mut c_void, Str, *mut Slice<PxuiColorSpan>)),
            brackets: lang.map(|_| brackets as extern "C" fn(*mut c_void, Str, *mut Slice<PxuiRange>)),
            indent: lang.map(|_| indent as extern "C" fn(*mut c_void, Str, i64, *mut Str)),
            complete: lang.map(|_| complete as extern "C" fn(*mut c_void, Str, i64, *mut Slice<PxuiCompletion>)),
            describe: lang.map(|_| describe as extern "C" fn(*mut c_void, Str, i64, *mut PxuiDescription)),
            number_at: lang.map(|_| number_at as extern "C" fn(*mut c_void, Str, i64, *mut PxuiMaybeRange)),
            context_at: lang.map(|_| context_at as extern "C" fn(*mut c_void, Str, i64) -> u32),
            rewrite: lang.and_then(|l| l.rewrite).map(|_| rewrite as extern "C" fn(*mut c_void, Str, i64, *mut PxuiRewrite)),
        };
        // linked statically, the library's trusted entry takes the descriptor as Rust values
        #[cfg(feature = "static")]
        let response = self.text_area_static(label, value, &node, o.name, Some((&desc, &cbs, ranges)));
        #[cfg(not(feature = "static"))]
        let response = {
            let (mut out, mut changed, mut submitted, mut response) = (Str::default(), 0, 0, PxuiResponse::EMPTY);
            check(self, unsafe { if ranges.0.is_none() && ranges.1.is_none() {
                lib::pxui_ui_text_area(self.0.as_ptr(), &desc, &node, &cbs, as_str(o.name), &mut out, &mut changed, &mut submitted, &mut response)
            } else {
                lib::pxui_ui_text_area_ranges(self.0.as_ptr(), &desc, &node, &cbs, ranges.0, ranges.1, as_str(o.name), &mut out, &mut changed, &mut submitted, &mut response)
            } });
            TextAreaResponse { response: input_response(&response, changed != 0), changed: (changed != 0).then(|| lent_str(out)), submitted: submitted != 0 }
        };
        AREA_BUF.with(|b| {
            let mut b = b.borrow_mut();
            b.0 = std::mem::take(&mut ctx.colors);
            b.1 = std::mem::take(&mut ctx.ranges);
            b.2 = std::mem::take(&mut ctx.completions);
            b.3 = std::mem::take(&mut ctx.completion_texts);
            b.4 = std::mem::take(&mut ctx.produced);
        });
        response
    }

    #[cfg(feature = "static")]
    #[track_caller]
    fn text_area_static(&mut self, label: &str, value: &str, node: &pxui_types::Node, name: &str,
        opts: Option<(&PxuiTextAreaDesc, &PxuiAreaCallbacks, (AreaColorRange, AreaBracketsRange))>,
    ) -> TextAreaResponse<'_> {
        let (mut changed, mut submitted, mut response) = (None, false, PxuiResponse::EMPTY);
        check(self, unsafe { pxui_abi_link::trusted::text_area(self.0.as_ptr(), label, value, node, opts, name, &mut changed, &mut submitted, &mut response) });
        TextAreaResponse { response: input_response(&response, changed.is_some()), changed: changed.map(lent_str), submitted }
    }

    /// The one body of `value_field`.
    #[track_caller]
    pub(crate) fn value_field_key(&mut self, key: Key, value: &str, rect: Rect, o: &ValueField<'_>, cb: &ValueCallbacks<'_>) -> ValueFieldResponse<'_> {
        let mut id_label = [0u8; 17];
        let label = key.label(&mut id_label);
        let desc = value_desc(rect, o, label, value);
        let accept = |_: &str| true;
        // linked statically, the library's trusted entry calls the closures directly
        #[cfg(feature = "static")]
        {
            let (mut changed, mut editing, mut response) = (None, false, PxuiResponse::EMPTY);
            let (slide, scrub) = (cb.slide.map(|f| f as &dyn Fn(f32) -> String), cb.scrub.map(|f| f as &dyn Fn(&str, f32, bool) -> String));
            check(self, unsafe { pxui_abi_link::trusted::value_field(self.0.as_ptr(), &desc, cb.valid.unwrap_or(&accept), slide, scrub, o.name, &mut changed, &mut editing, &mut response) });
            return ValueFieldResponse { response: input_response(&response, changed.is_some()), changed: changed.map(lent_str), editing };
        }
        #[cfg(not(feature = "static"))]
        let mut field = Field { valid: cb.valid.unwrap_or(&accept), slide: cb.slide, scrub: cb.scrub, produced: String::new() };
        #[cfg(not(feature = "static"))]
        let (mut out, mut changed, mut editing, mut response) = (Str::default(), 0, 0, PxuiResponse::EMPTY);
        #[cfg(not(feature = "static"))]
        check(self, unsafe { lib::pxui_ui_value_field(self.0.as_ptr(), &desc, Some(valid_call), cb.slide.map(|_| slide_call as extern "C" fn(*mut c_void, f32, *mut Str)), cb.scrub.map(|_| scrub_call as extern "C" fn(*mut c_void, Str, f32, u8, *mut Str)), &mut field as *mut Field as *mut c_void, as_str(o.name), &mut out, &mut changed, &mut editing, &mut response) });
        #[cfg(not(feature = "static"))]
        ValueFieldResponse { response: input_response(&response, changed != 0), changed: (changed != 0).then(|| lent_str(out)), editing: editing != 0 }
    }

    /// Between builds, rewrites the value text and the soft-range line of the value field `field` to `value_text`, as its build lays them out without a lead; true when the patch shows it.
    /// False when a patch cannot show it: a `lead` in `o`, a value too wide beside its trail, a line that had no width when built, or `field` not being a built value field (or gone). Then build the field's view instead. `o` must be the style the field was built with.
    /// Allocates: never when the text fits what the field's nodes held; a longer text grows them.
    /// Panics: when the library refuses the call (a null `Ui`, or `value_text` over the limit), or a size is over `i64::MAX`.
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let plain = ui.node("n", pxui::Node::DEFAULT); // not a value field
    ///     assert!(!ui.patch_field(&plain, &pxui::ValueField::DEFAULT, "1.0"));
    /// });
    /// ```
    #[track_caller]
    pub fn patch_field(&mut self, field: &Handle, o: &ValueField<'_>, value_text: &str) -> bool {
        let desc = value_desc(Rect::new(0.0, 0.0, 0.0, 0.0), o, "", value_text);
        let mut out = 0;
        let rc = unsafe { lib::pxui_ui_patch_field(self.0.as_ptr(), field, &desc, as_str(value_text), &mut out) };
        live(self, rc) && out != 0
    }

    pub(crate) fn load_edit_key(&mut self, key: Key, text: &str) -> TextEdit {
        let key = self.resolve_lookup_key(key);
        let (mut out, mut caret, mut anchor) = (Str::default(), 0, 0);
        check(self, unsafe { lib::pxui_ui_load_text_edit(self.0.as_ptr(), key, as_text(text), &mut out, &mut caret, &mut anchor) });
        TextEdit { text: lent_string(out), caret: caret as usize, anchor: anchor as usize }
    }

    pub(crate) fn remember_key(&mut self, key: Key, edit: &TextEdit, typing: bool) {
        let key = self.resolve_lookup_key(key);
        check(self, unsafe { lib::pxui_ui_remember(self.0.as_ptr(), key, as_text(&edit.text), edit.caret as u64, edit.anchor as u64, typing as u8) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bodies::BodyConfig;
    use std::cell::RefCell;

    thread_local! { static LABELS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) }; }
    /// A registered text field body that records the label its config carries.
    fn label_probe(_: &mut Ui, c: &crate::bodies::TextFieldConfig) { LABELS.with(|l| l.borrow_mut().push(c.text_of(&c.label).to_owned())); }

    /// A text field is identified by its key, named by `TextField::name` (unnamed without one: never by its key) in the tree and in a registered
    /// body's config, and reports what happened to its row; two fields of one name under different keys do not collide.
    #[test]
    fn a_text_field_is_keyed_by_its_key_named_by_its_name_and_a_registered_body_builds_it() {
        use crate::{FrameIn, TextField, ui::Role};
        let mut ui = Ui::new(&crate::UiDesc::DEFAULT).expect("library");
        ui.set_a11y(true);
        ui.register_text_field_body("probe", label_probe).expect("field body");
        let themed = crate::ThemeHandle::parse("text_field.body = probe").expect("theme");
        const NAMED: TextField = TextField::DEFAULT.name("Find songs");
        let mut handles = Vec::new();
        let mut build = |ui: &mut Ui| {
            handles.clear();
            ui.themed(&themed, &mut |ui: &mut Ui| {
                for key in ["a", "b"] {
                    let field = ui.text_field(key, "abc", &NAMED);
                    assert!(field.changed.is_none() && !field.response.changed && !field.response.focused);
                    handles.push(field.response.handle);
                }
                ui.text_field("plain", "abc", &TextField::DEFAULT);
            });
        };
        let input = |time: f64| FrameIn::new(320.0, 240.0).time(time);
        for n in 0..2 { LABELS.with(|l| l.borrow_mut().clear()); ui.frame(&input(n as f64), &mut build).expect("frame"); }
        assert_eq!(LABELS.with(|l| l.borrow().clone()), ["Find songs", "Find songs", ""], "the body's config carries the name; an unnamed field is unnamed, never named by its key");
        assert_ne!(handles[0].box_key, handles[1].box_key, "one name under two keys is two fields");
        let names: Vec<&str> = ui.a11y_nodes().iter().filter(|n| n.is_role(Role::TextField)).map(|n| ui.a11y_name_of(n)).collect();
        assert_eq!(names, ["Find songs", "Find songs", ""]);
    }

    #[test]
    fn secure_text_field_masks_unicode_and_refuses_copy_cut_and_undo() {
        use crate::{A11yStates, Event, FrameIn, Role, TextField};
        let style = TextField::DEFAULT.name("Token").secure(true);
        let field = |ui: &mut Ui, text: &str, grab| {
            let style = if grab { style.grab(true) } else { style };
            ui.text_field("token", text, &style).changed.map(str::to_owned)
        };
        let mut ui = Ui::new(&crate::UiDesc::DEFAULT).unwrap();
        ui.set_a11y(true);
        let frame = FrameIn::new(340.0, 200.0);
        for _ in 0..8 { ui.frame(&frame, &mut |ui| { field(ui, "é文", true); }).unwrap(); }
        assert!(ui.secure_text_input());
        assert!(!ui.text_traits().autocorrects());
        assert_eq!(ui.text_traits().capitalizes(), crate::Capitalize::None);
        let row = ui.a11y_nodes().iter().find(|node| node.is_role(Role::TextField)).unwrap();
        assert_ne!(row.states & A11yStates::SECURE.bits(), 0);
        assert_eq!(ui.a11y_value_of(row), None);
        let drawing = ui.draw_revision();
        mem_sys::local_reset();
        ui.frame(&frame, &mut |ui| { field(ui, "☃q", false); }).unwrap();
        assert_eq!(mem_sys::local_alloc_count(), 0);
        assert_eq!(ui.draw_revision(), drawing, "the same number of characters shows the same mask");
        let modifier = if ui.platform() == crate::Platform::Apple { crate::KeyCode::Meta } else { crate::KeyCode::Ctrl }.wire();
        let press = |key| Event::key(Event::KEY_PRESSED, key);
        let keys = [press(modifier), press('c' as u32), press('x' as u32), Event::key(Event::KEY_RELEASED, modifier)];
        ui.frame(&frame.events(&keys), &mut |ui| { assert!(field(ui, "☃q", true).is_none()); }).unwrap();
        assert_eq!(ui.clipboard_request(), None);
        let mut marked = Event::new(Event::TEXT_EDITING);
        marked.text = crate::as_text("suggestion");
        let mut commit = Event::new(Event::TEXT_INPUT);
        commit.text = crate::as_text("λ");
        let events = [marked, commit];
        ui.frame(&frame.events(&events), &mut |ui| { assert_eq!(field(ui, "☃q", false).as_deref(), Some("λ")); }).unwrap();
        assert_eq!(ui.text_undo_bytes(), 0);
        let keys = [press(modifier), press('z' as u32), Event::key(Event::KEY_RELEASED, modifier)];
        ui.frame(&frame.events(&keys), &mut |ui| { assert!(field(ui, "λ", false).is_none()); }).unwrap();
        assert_eq!(ui.passed_undo(), None);
    }

    #[test]
    fn text_field_grab_selects_the_value_through_the_first_edit() {
        use crate::{Event, FrameIn, Role, TextField};
        let mut ui = Ui::new(&crate::UiDesc::DEFAULT).unwrap();
        ui.set_a11y(true);
        let style = TextField::DEFAULT.name("Address");
        ui.frame(&FrameIn::new(300., 200.), &mut |ui| {
            let response = ui.text_field("address", "café", &style.grab(true));
            assert!(response.response.focused);
        }).unwrap();
        let field = ui.a11y_nodes().iter().find(|node| node.is_role(Role::TextField)).unwrap();
        assert_eq!(field.selection, [0, 4]);
        assert_eq!(ui.a11y_value_of(field), Some("café"));
        let text = "新";
        let mut event = Event::new(Event::TEXT_INPUT);
        event.text = crate::as_text(text);
        let events = [event];
        ui.frame(&FrameIn::new(300., 200.).events(&events), &mut |ui| {
            assert_eq!(ui.text_field("address", "café", &style).changed, Some(text));
        }).unwrap();
    }

    #[test]
    fn range_and_legacy_languages_paint_identical_rows_and_caret_pair() {
        let text = "(word)\n".repeat(40);
        let draw = |ranged| {
            let mut ui = Ui::new(&crate::UiDesc::DEFAULT).unwrap();
            let ink = crate::Rgba::rgb(160, 40, 70);
            let colors = |_: &str, out: &mut Vec<_>| out.extend((0..40).map(|i| (7*i, 7*i+6, ink)));
            let pairs = |_: &str| (0..40).map(|i| (7*i, 7*i+5)).collect();
            let colors_subset = |_: &str, r: std::ops::Range<usize>, out: &mut Vec<_>| {
                assert!(r.end-r.start < text.len());
                out.extend((0..40).filter(|i| 7*i < r.end && 7*i+6 > r.start).map(|i| (7*i, 7*i+6, ink)));
            };
            let pairs_subset = |_: &str, r: std::ops::Range<usize>, out: &mut Vec<_>| {
                assert!(r.len() <= 2);
                out.extend((0..40).map(|i| (7*i, 7*i+5)).filter(|(a,b)| r.contains(a) || r.contains(b)))
            };
            let mut lang = crate::Language::DEFAULT.colorize(&colors).brackets(&pairs);
            if ranged { lang = lang.colorize_range(&colors_subset).brackets_range(&pairs_subset); }
            for t in 0..3 {
                ui.frame(&crate::FrameIn::new(180., 140.).time(t as f64), &mut |ui| {
                    ui.text_area("area", &text, crate::Node::DEFAULT.w_px(160.).h_px(64.),
                        &TextArea::DEFAULT.select(140, 140), &AreaCallbacks::DEFAULT.language(lang));
                }).unwrap();
            }
            ui.layers().next().unwrap().instances.to_vec()
        };
        assert_eq!(draw(true), draw(false));
    }

    /// The five field calls report a `Response` whose `changed` agrees with `changed.is_some()`, name their row only when the style does, and refuse
    /// an offset over `i64::MAX` loudly.
    #[test]
    fn field_responses_agree_with_their_text_name_their_row_only_by_style_and_refuse_huge_offsets() {
        use crate::{ui::{Rect, Role}, AreaCallbacks, LineField, SearchField, TextArea, ValueCallbacks, ValueField};
        let mut ui = Ui::new(&crate::UiDesc::DEFAULT).expect("library");
        ui.set_a11y(true);
        let rect = Rect::new(0.0, 0.0, 100.0, 20.0);
        let (mut search, mut line, mut value, mut area) = (None, None, None, None);
        for n in 0..2 {
            let input = crate::FrameIn::new(320.0, 240.0).time(n as f64);
            ui.frame(&input, &mut |ui: &mut Ui| {
                search = Some(ui.search_field("s", "x", &SearchField::DEFAULT.name("Find")).response);
                line = Some(crate::ext::line_field(ui, "l", "x", rect, &LineField::DEFAULT).response);
                value = Some(crate::ext::value_field(ui, "v", "1", Rect::new(0.0, 30.0, 100.0, 20.0), &ValueField::DEFAULT.name("Scale"), &ValueCallbacks::DEFAULT).response);
                area = Some(ui.text_area("a", "x", pxui_types::Node::DEFAULT.at(0.0, 60.0).w_px(100.0).h_px(40.0), &TextArea::DEFAULT, &AreaCallbacks::DEFAULT).response);
            }).expect("frame");
        }
        for r in [search, line, value, area].into_iter().flatten() { assert!(!r.changed && !r.clicked); }
        let names = |ui: &Ui, role| ui.a11y_nodes().iter().filter(|n| n.is_role(role)).map(|n| ui.a11y_name_of(n).to_owned()).collect::<Vec<_>>();
        assert!(names(&ui, Role::TextField).iter().any(|n| n == "Find"), "a named search field is named");
        assert!(names(&ui, Role::TextArea).iter().all(|n| n.is_empty()), "an unnamed area is unnamed");
        let huge = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine(usize::MAX)));
        assert!(huge.is_err(), "an offset over i64::MAX is refused");
    }

    #[test]
    fn validator_panics_are_deferred_across_the_c_callback() {
        let valid = |_: &str| -> bool { panic!("validator failed") };
        let mut field = Field { valid: &valid, slide: None, scrub: None, produced: String::new() };
        let value = b"x";
        assert_eq!(valid_call(&mut field as *mut Field as *mut c_void, { let mut record = Str::default(); record.ptr = value.as_ptr(); record.len = value.len(); record }), 0);
        assert!(crate::composite::take_callback_panic().is_some());
    }
}
