//! Kit and text widgets beyond the first set, with the engine's names and shapes (see `ui_state` for failures).
use crate::Handle;
use crate::box_ops::Label;
use crate::composite::{call, defer_callback_panic, deferred};
use crate::interaction::decode_signal;
use crate::{Button, Icon, IconButton, Segment, PickResponse, Segmented, Toggle};
use crate::kit::{HintDesc, KeyframeDesc};
use crate::node::look;
use crate::{as_str, check, Signal, Ui};
use core::ffi::c_void;
use pxui_types::{geom::{Point, Rect, Rgba}, ffi::{PxuiButtonDesc, PxuiDialogDesc, PxuiDialogResult, PxuiIconButtonDesc, PxuiResponse, PxuiHeadActionDesc, PxuiHeadOut, PxuiHeaderDesc, PxuiSignal, Slice}, theme::{Curve, Look, State}, Axis, PxuiBox, Str};
#[cfg(not(feature = "static"))]
use pxui_types::Size;
use crate::Response;
use pxui_types::ui::{Dialog, DialogButton, Chosen, Head, HeadAction, Target};
use std::{fmt::Arguments, rc::Rc};

library!(lib {
    fn pxui_ui_animate(ui: *mut PxuiUi, box_: *const PxuiBox, key: *const KeyframeDesc, out: *mut u8) -> i32;
    fn pxui_ui_button_plain(ui: *mut PxuiUi, key: Str, text: Str, out: *mut PxuiResponse) -> i32;
    fn pxui_ui_dialog(ui: *mut PxuiUi, desc: *const PxuiDialogDesc, build: pxui_types::ffi::UiBuild, user: *mut c_void, out: *mut PxuiDialogResult) -> i32;
    fn pxui_ui_button(ui: *mut PxuiUi, desc: *const PxuiButtonDesc, build: pxui_types::ffi::PxuiButtonBuild, user: *mut c_void, out: *mut PxuiResponse) -> i32;
    fn pxui_ui_icon_button_plain(ui: *mut PxuiUi, key: Str, icon: Str, name: Str, out: *mut PxuiResponse) -> i32;
    fn pxui_ui_icon_button(ui: *mut PxuiUi, desc: *const PxuiIconButtonDesc, out: *mut PxuiResponse) -> i32;
    fn pxui_ui_icon_word(ui: *mut PxuiUi, word: u32) -> i32;
    fn pxui_ui_toggle_plain(ui: *mut PxuiUi, key: Str, text: Str, on: u8, out: *mut PxuiResponse) -> i32;
    fn pxui_ui_toggle(ui: *mut PxuiUi, desc: *const pxui_types::ffi::PxuiToggleDesc, out: *mut PxuiResponse) -> i32;
    fn pxui_ui_segmented(ui: *mut PxuiUi, desc: *const pxui_types::ffi::PxuiSegmentedDesc, items: Slice<pxui_types::ffi::PxuiPickItem>, out: *mut PxuiResponse, result: *mut pxui_types::ffi::PxuiSegmentedResult) -> i32;
    fn pxui_ui_disabled(ui: *mut PxuiUi, disabled: u8, build: pxui_types::ffi::UiBuild, user: *mut c_void) -> i32;
    fn pxui_ui_grip(ui: *mut PxuiUi, label: Str, axis: u32, has_rect: u8, rect: Rect, out: *mut PxuiBox, signal: *mut PxuiSignal) -> i32;
    fn pxui_ui_inspector_bar(ui: *mut PxuiUi, hints: Slice<HintDesc>, count: i64) -> i32;
    fn pxui_ui_inspector_body(ui: *mut PxuiUi, build: pxui_types::ffi::UiBuild, user: *mut c_void) -> i32;
    fn pxui_ui_inspector_header(ui: *mut PxuiUi, desc: *const PxuiHeaderDesc, rename: Option<extern "C" fn(*mut c_void, Str) -> u8>, user: *mut c_void, out: *mut PxuiHeadOut) -> i32;
    fn pxui_ui_field_drag(ui: *mut PxuiUi, box_: *const PxuiBox, present: *mut u8, out: *mut Point) -> i32;
});

/// The validator of an inspector head's name: called by the library during the head's call.
extern "C" fn rename_call(user: *mut c_void, name: Str) -> u8 {
    if user.is_null() || deferred() { return 0; }
    let valid = unsafe { &*user.cast::<Rc<dyn Fn(&str) -> bool>>() };
    let name = if name.len == 0 { "" } else { core::str::from_utf8(unsafe { core::slice::from_raw_parts(name.ptr, name.len) }).unwrap_or("") };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| valid(name))) {
        Ok(ok) => ok as u8,
        Err(panic) => { defer_callback_panic(panic); 0 }
    }
}

/// A button's content callback (`pxui_ui_button`): `user` is the wrapper's `Option<&mut dyn FnMut(&mut Ui, State)>`, called
/// with the button's state. A panic is deferred to the end of the call, as `composite::call` defers it.
#[cfg(not(feature = "static"))]
extern "C" fn button_build(user: *mut c_void, raw: *mut c_void, state: *const pxui_types::ffi::PxuiStateDesc) {
    if user.is_null() || raw.is_null() || state.is_null() || deferred() { return; }
    let s = unsafe { *state };
    let state = State { hovered: s.hovered != 0, pressed: s.pressed != 0, focused: s.focused != 0, disabled: s.disabled != 0, checked: s.checked != 0 };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut ui = core::mem::ManuallyDrop::new(Ui(core::ptr::NonNull::new(raw.cast()).unwrap()));
        if let Some(f) = unsafe { &mut *user.cast::<Option<&mut dyn FnMut(&mut Ui, State)>>() } { f(&mut ui, state) }
    }));
    if let Err(panic) = result { defer_callback_panic(panic); }
}

fn keyframe(target: Target, curve: Curve) -> KeyframeDesc {
    let (kind, values, shape) = match target {
        Target::Offset(x, y) => (0, [x, y, 0.0, 0.0], look(Look::NONE)),
        Target::OffsetX(x) => (5, [x, 0.0, 0.0, 0.0], look(Look::NONE)),
        Target::OffsetY(y) => (6, [y, 0.0, 0.0, 0.0], look(Look::NONE)),
        Target::Opacity(value) => (1, [value, 0.0, 0.0, 0.0], look(Look::NONE)),
        Target::Look(value) => (2, [0.0; 4], look(value)),
        Target::Scale { x, y, anchor } => (3, [x, y, anchor.0, anchor.1], look(Look::NONE)),
        Target::Reveal(cut) => (4, cut, look(Look::NONE)),
    };
    KeyframeDesc { size: core::mem::size_of::<KeyframeDesc>() as u32, time: 0.0, target: kind, reserved: 0, values, look: shape, curve: pxui_types::ffi::PxuiCurveDesc::from(curve) }
}

/// The six looks of `states` (idle, hover, pressed, focus, disabled, checked) as the descriptors carry them.
pub(crate) fn six(s: &pxui_types::theme::States) -> [pxui_types::ffi::PxuiLookDesc; 6] { [look(s.idle), look(s.hover), look(s.pressed), look(s.focus), look(s.disabled), look(s.checked)] }

/// A plain entry's engine record as a `Response` (statically linked: no flag word between them).
#[cfg(feature = "static")]
#[inline(always)]
pub(crate) fn engine_response(r: &pxui_abi_link::trusted::EngineResponse) -> Response {
    const { assert!(SAME_RESPONSE) };
    // the engine's record is `Response` byte for byte but `changed`, which sits in its padding: copied whole, then `changed` written
    let mut out = core::mem::MaybeUninit::<Response>::uninit();
    unsafe {
        core::ptr::copy_nonoverlapping((r as *const pxui_abi_link::trusted::EngineResponse).cast::<u8>(), out.as_mut_ptr().cast::<u8>(), core::mem::size_of::<Response>());
        core::ptr::addr_of_mut!((*out.as_mut_ptr()).changed).write(false);
        out.assume_init()
    }
}

/// Whether the engine's response record is `Response` with `changed` in its padding (both C layout).
#[cfg(feature = "static")]
const SAME_RESPONSE: bool = {
    use core::mem::{offset_of, size_of};
    use pxui_abi_link::trusted::EngineResponse as E;
    size_of::<E>() == size_of::<Response>() && offset_of!(E, clicked) == offset_of!(Response, clicked) && offset_of!(E, hovered) == offset_of!(Response, hovered)
        && offset_of!(E, held) == offset_of!(Response, held) && offset_of!(E, focused) == offset_of!(Response, focused) && offset_of!(E, activated) == offset_of!(Response, activated)
        && offset_of!(E, secondary) == offset_of!(Response, secondary) && offset_of!(E, handle) == offset_of!(Response, handle)
        && offset_of!(Response, changed) == offset_of!(E, secondary) + 1 && offset_of!(Response, changed) < offset_of!(E, handle)
        && size_of::<pxui_abi_link::trusted::EngineBox>() == size_of::<crate::Handle>() && offset_of!(pxui_abi_link::trusted::EngineBox, index) == offset_of!(crate::Handle, index)
        && offset_of!(pxui_abi_link::trusted::EngineBox, box_key) == offset_of!(crate::Handle, box_key) && offset_of!(pxui_abi_link::trusted::EngineBox, box_slot) == offset_of!(crate::Handle, box_slot)
        && offset_of!(pxui_abi_link::trusted::EngineBox, generation) == offset_of!(crate::Handle, generation) && offset_of!(pxui_abi_link::trusted::EngineBox, ui) == offset_of!(crate::Handle, ui)
};

/// The wrapper's `Response` of a button call's record.
// Inline: out of line, the button bodies cost the abi_bench Overlays page 0.9% more retired instructions (static release, U1c.1: 1.0189 inline, 1.0277 not).
#[inline]
pub(crate) fn response(out: &PxuiResponse) -> Response {
    let on = |bit: u32| out.flags & bit != 0;
    Response { clicked: on(PxuiResponse::CLICKED), hovered: on(PxuiResponse::HOVERED), held: on(PxuiResponse::HELD), focused: on(PxuiResponse::FOCUSED), activated: on(PxuiResponse::ACTIVATED), changed: false,
        secondary: on(PxuiResponse::SECONDARY), handle: out.node }
}

impl Ui {
    /// Moves the box `b` towards `target` along `curve`; true while it is still moving.
    /// Call it every build with the node's goal: a new goal starts a new segment from where the node is, an unchanged one keeps the running one. A stale handle returns false.
    /// A hidden box keeps its timeline without requesting frames while clipped out.
    /// Allocates: never on a warm frame; the first animation of a node takes its animation record.
    /// Panics: when the library refuses the call (an invalid curve, a non-finite target, or a target the node cannot take).
    ///
    /// ```
    /// use pxui::ui::{Curve, Target};
    /// pxui::doc::frames(2, &mut |ui| {
    ///     let b = ui.node("n", pxui::Node::DEFAULT);
    ///     ui.animate(&b, Target::Opacity(0.5), Curve::Spring { omega: 12.0 });
    /// });
    /// ```
    #[track_caller]
    pub fn animate(&mut self, b: &Handle, target: Target, curve: Curve) -> bool {
        let mut out = 0;
        let rc = unsafe { lib::pxui_ui_animate(self.0.as_ptr(), b, &keyframe(target, curve), &mut out) };
        crate::live(self, rc) && out != 0
    }
    /// A plain button keyed by an authored label (`Button::DEFAULT`'s options): the library's plain entry, which linked statically
    /// reports the engine's record as it is.
    #[track_caller]
    #[inline]
    pub(crate) fn button_plain_label(&mut self, label: &'static str, text: &str) -> Response {
        #[cfg(feature = "static")]
        {
            let mut r = pxui_abi_link::trusted::EngineResponse::default();
            check(self, unsafe { pxui_abi_link::trusted::button_plain(self.0.as_ptr(), label, text, &mut r) });
            engine_response(&r)
        }
        #[cfg(not(feature = "static"))]
        {
            let mut out = PxuiResponse::EMPTY;
            check(self, unsafe { lib::pxui_ui_button_plain(self.0.as_ptr(), as_str(label), as_str(text), &mut out) });
            response(&out)
        }
    }
    /// A plain icon button of `glyph` keyed by an authored label (as `button_plain_label`).
    #[track_caller]
    #[inline]
    pub(crate) fn icon_button_plain_label(&mut self, label: &'static str, glyph: char, name: &str) -> Response {
        let mut buf = [0u8; 4];
        let glyph = glyph.encode_utf8(&mut buf);
        #[cfg(feature = "static")]
        {
            let mut r = pxui_abi_link::trusted::EngineResponse::default();
            check(self, unsafe { pxui_abi_link::trusted::icon_button_plain(self.0.as_ptr(), label, glyph, name, &mut r) });
            engine_response(&r)
        }
        #[cfg(not(feature = "static"))]
        {
            let mut out = PxuiResponse::EMPTY;
            check(self, unsafe { lib::pxui_ui_icon_button_plain(self.0.as_ptr(), as_str(label), as_str(glyph), as_str(name), &mut out) });
            response(&out)
        }
    }
    /// The one body of `icon_button`: linked statically, the library's trusted entry with the options as they are; else the plain call
    /// for `IconButton::DEFAULT` with a glyph, or the options as a descriptor. One `PxuiResponse` comes back either way.
    #[track_caller]
    // Inline: out of line, the button bodies cost the abi_bench Overlays page 0.9% more retired instructions (static release, U1c.1: 1.0189 inline, 1.0277 not).
    #[inline]
    pub(crate) fn icon_button_keyed(&mut self, key: &str, icon: Icon, name: &str, button: &IconButton<'_>) -> Response {
        let mut buf = [0u8; 4];
        let (glyph, draw, user, word) = match icon {
            Icon::Glyph(ch) => (ch.encode_utf8(&mut buf) as &str, None, core::ptr::null_mut(), 0),
            // the app's function itself is the user pointer (`paint::icon_draw` casts it back), its word the icon's word
            Icon::Draw(f, word) => ("", Some(crate::paint::icon_draw as extern "C" fn(*mut c_void, *mut c_void, Rect, Rgba, *const pxui_types::ffi::PxuiPaintInfo)), f as *mut c_void, word),
        };
        let mut out = PxuiResponse::EMPTY;
        let plain = button.plain() && draw.is_none();
        #[cfg(feature = "static")]
        if plain {
            let mut r = pxui_abi_link::trusted::EngineResponse::default();
            check(self, unsafe { pxui_abi_link::trusted::icon_button_plain(self.0.as_ptr(), key, glyph, name, &mut r) });
            return engine_response(&r);
        }
        #[cfg(feature = "static")]
        let rc = {
            unsafe { pxui_abi_link::trusted::icon_button_with(self.0.as_ptr(), key, glyph, draw, user, word, name, button.look, button.w, button.h, button.enabled, button.press_scale, button.press, button.selected, &mut out, None) }
        };
        #[cfg(not(feature = "static"))]
        let rc = if plain && button.variant == 0 {
            unsafe { lib::pxui_ui_icon_button_plain(self.0.as_ptr(), as_str(key), as_str(glyph), as_str(name), &mut out) }
        } else {
            let dim = |size: Size| match size { Size::Fit => (0, 0.0), Size::Px(v) => (1, v), Size::Grow => (2, 0.0), _ => (3, 0.0) };
            let ((w_kind, w), (h_kind, h)) = (dim(button.w), dim(button.h));
            let looks = button.look.map(|s| [look(s.idle), look(s.hover), look(s.pressed), look(s.focus), look(s.disabled), look(s.checked)]);
            let desc = PxuiIconButtonDesc {
                size: core::mem::size_of::<PxuiIconButtonDesc>() as u32, enabled: button.enabled as u8, w_kind, h_kind, reserved: 0, w, h, press_scale: button.press_scale,
                states: looks.as_ref().map_or(core::ptr::null(), |l| l.as_ptr()), key: as_str(key), name: as_str(name), icon: as_str(glyph), draw, draw_user: user,
                press: button.press.map_or(core::ptr::null(), |p| p.as_ptr()),
                checkable: button.selected.is_some() as u8, checked: (button.selected == Some(true)) as u8, variant: button.variant, reserved2: [0; 4],
            };
            if draw.is_some() { unsafe { lib::pxui_ui_icon_word(self.0.as_ptr(), word) }; }
            unsafe { lib::pxui_ui_icon_button(self.0.as_ptr(), &desc, &mut out) }
        };
        check(self, rc);
        response(&out)
    }
    /// The one body of `button` and `button_content`: linked statically, the library's trusted entry with the options as
    /// they are; else the plain call for `Button::DEFAULT` without contents, or the options as a descriptor and the contents as a callback
    /// given the button's state. One `PxuiResponse` comes back either way.
    #[track_caller]
    // Inline: out of line, the button bodies cost the abi_bench Overlays page 0.9% more retired instructions (static release, U1c.1: 1.0189 inline, 1.0277 not).
    #[inline]
    pub(crate) fn button_keyed(&mut self, key: &str, text: &str, button: &Button<'_>, content: Option<&mut dyn FnMut(&mut Ui, State)>) -> Response {
        let mut out = PxuiResponse::EMPTY;
        let plain = content.is_none() && button.plain;
        // the leading icon as the icon button passes it: a glyph's text, or the app's function as the drawing's user pointer and its word
        let mut glyph = [0u8; 4];
        let (lead, lead_draw, lead_user, lead_word) = match button.icon {
            None => ("", None, core::ptr::null_mut(), 0),
            Some(Icon::Glyph(ch)) => (ch.encode_utf8(&mut glyph) as &str, None, core::ptr::null_mut(), 0),
            Some(Icon::Draw(f, word)) => ("", Some(crate::paint::icon_draw as extern "C" fn(*mut c_void, *mut c_void, Rect, Rgba, *const pxui_types::ffi::PxuiPaintInfo)), f as *mut c_void, word),
        };
        #[cfg(feature = "static")]
        if plain {
            let mut r = pxui_abi_link::trusted::EngineResponse::default();
            check(self, unsafe { pxui_abi_link::trusted::button_plain(self.0.as_ptr(), key, text, &mut r) });
            return engine_response(&r);
        }
        #[cfg(feature = "static")]
        let rc = {
            let has_content = content.is_some();
            let mut inner = content;
            let outer = self.0.as_ptr();
            let mut run = |engine: &mut pxui_abi_link::trusted::Engine, state: State| if let Some(f) = inner.as_mut() {
                let mut slot = None;
                let handle = unsafe { pxui_abi_link::trusted::Borrowed::handle(engine, outer, &mut slot) };
                let mut ui = core::mem::ManuallyDrop::new(Ui(unsafe { core::ptr::NonNull::new_unchecked(handle) }));
                f(&mut ui, state)
            };
            unsafe { pxui_abi_link::trusted::button_with(self.0.as_ptr(), key, text, button.name, button.look, button.w, button.h, button.align, button.pad,
                button.enabled, button.selected, button.danger, button.centered, button.label.as_ref().map(|l| l.fields()), button.axis, button.gap, button.content_align, button.focus_on_click,
                lead, lead_draw, lead_user, lead_word, button.icon_size, button.detail, button.accessory, button.detail_label.as_ref().map(|l| l.fields()), button.accessory_label.as_ref().map(|l| l.fields()),
                if has_content { Some(&mut run) } else { None }, &mut out, None) }
        };
        #[cfg(not(feature = "static"))]
        let rc = if plain && button.variant == 0 {
            unsafe { lib::pxui_ui_button_plain(self.0.as_ptr(), as_str(key), as_str(text), &mut out) }
        } else {
            let dim = |size: Size| match size { Size::Fit => (0, 0.0), Size::Px(v) => (1, v), Size::Grow => (2, 0.0), _ => (3, 0.0) };
            let ((w_kind, w), (h_kind, h)) = (dim(button.w), dim(button.h));
            let looks = button.look.map(|s| [look(s.idle), look(s.hover), look(s.pressed), look(s.focus), look(s.disabled), look(s.checked)]);
            let p = button.pad;
            let desc = PxuiButtonDesc {
                size: core::mem::size_of::<PxuiButtonDesc>() as u32, enabled: button.enabled as u8, selected: button.selected as u8, danger: button.danger as u8,
                justify: match button.align { pxui_types::layout::Justify::Center => 1, pxui_types::layout::Justify::End => 2, _ => 0 }, w_kind, h_kind, has_name: button.name.is_some() as u8, reserved: 0,
                w, h, padding: [p.l, p.t, p.r, p.b], states: looks.as_ref().map_or(core::ptr::null(), |l| l.as_ptr()),
                key: as_str(key), text: as_str(text), name: as_str(button.name.unwrap_or("")), centered: button.centered as u8, reserved2: 0, variant: button.variant, reserved5: [0; 4],
                has_label: button.label.is_some() as u8, axis: button.axis.map_or(0, |a| a as u8 + 1),
                content_align: match button.content_align { None => 0, Some(pxui_types::layout::Along::Start) => 1, Some(pxui_types::layout::Along::Center) => 2, Some(pxui_types::layout::Along::End) => 3 }, focus_on_click: button.focus_on_click as u8,
                gap: button.gap, label: button.label.as_ref().map(pxui_types::ffi::PxuiLabelStyle::from).unwrap_or_default(), label_box: button.label.as_ref().map(pxui_types::ffi::PxuiLabelBox::from).unwrap_or_default(),
                lead: as_str(lead), lead_draw, lead_user, detail: as_str(button.detail), accessory: as_str(button.accessory),
                has_detail_label: button.detail_label.is_some() as u8, has_accessory_label: button.accessory_label.is_some() as u8, reserved3: [0; 6],
                detail_label: button.detail_label.as_ref().map(pxui_types::ffi::PxuiLabelStyle::from).unwrap_or_default(), detail_box: button.detail_label.as_ref().map(pxui_types::ffi::PxuiLabelBox::from).unwrap_or_default(),
                accessory_label: button.accessory_label.as_ref().map(pxui_types::ffi::PxuiLabelStyle::from).unwrap_or_default(), accessory_box: button.accessory_label.as_ref().map(pxui_types::ffi::PxuiLabelBox::from).unwrap_or_default(),
                icon_size: button.icon_size,
            };
            if lead_draw.is_some() { unsafe { lib::pxui_ui_icon_word(self.0.as_ptr(), lead_word) }; }
            let build = if content.is_some() { Some(button_build as extern "C" fn(*mut c_void, *mut c_void, *const pxui_types::ffi::PxuiStateDesc)) } else { None };
            let mut inner = content;
            unsafe { lib::pxui_ui_button(self.0.as_ptr(), &desc, build, &mut inner as *mut _ as *mut c_void, &mut out) }
        };
        check(self, rc);
        response(&out)
    }
    /// The one body of `toggle`; a click is the flip of `on`. Linked statically, the library's trusted entry with the options
    /// as they are; else the plain call for `Toggle::DEFAULT`, or the options as a descriptor. One `PxuiResponse` comes back either way.
    #[track_caller]
    #[inline]
    pub(crate) fn toggle_keyed(&mut self, key: &str, text: &str, on: bool, toggle: &Toggle) -> Response {
        let mut out = PxuiResponse::EMPTY;
        let plain = toggle.row_h.is_none() && toggle.switch.is_none() && toggle.track.is_none() && toggle.knob.is_none() && toggle.enabled && toggle.detail.is_empty()
            && toggle.inset.is_none() && !toggle.press_row && toggle.label.is_none();
        let (switch_w, switch_h) = toggle.switch.unwrap_or((0.0, 0.0));
        #[cfg(feature = "static")]
        if plain {
            let mut r = pxui_abi_link::trusted::EngineResponse::default();
            check(self, unsafe { pxui_abi_link::trusted::toggle_plain(self.0.as_ptr(), key, text, on, &mut r) });
            return Response { changed: r.clicked, ..engine_response(&r) };
        }
        #[cfg(feature = "static")]
        let rc = {
            unsafe { pxui_abi_link::trusted::toggle_with(self.0.as_ptr(), key, text, on, toggle.track, toggle.knob, toggle.row_h.unwrap_or(0.0), switch_w, switch_h,
                toggle.inset.unwrap_or(0.0), toggle.press_row, toggle.detail, toggle.label.as_ref().map(|l| l.fields()), toggle.enabled, &mut out) }
        };
        #[cfg(not(feature = "static"))]
        let rc = if plain && toggle.variant == 0 {
            unsafe { lib::pxui_ui_toggle_plain(self.0.as_ptr(), as_str(key), as_str(text), on as u8, &mut out) }
        } else {
            let (track, knob) = (toggle.track.map(six), toggle.knob.map(six));
            let desc = pxui_types::ffi::PxuiToggleDesc {
                size: core::mem::size_of::<pxui_types::ffi::PxuiToggleDesc>() as u32, enabled: toggle.enabled as u8, on: on as u8, press_row: toggle.press_row as u8, reserved: 0,
                row_h: toggle.row_h.unwrap_or(0.0), switch_w, switch_h, inset: toggle.inset.unwrap_or(0.0),
                track: track.as_ref().map_or(core::ptr::null(), |l| l.as_ptr()), knob: knob.as_ref().map_or(core::ptr::null(), |l| l.as_ptr()),
                key: as_str(key), text: as_str(text), detail: as_str(toggle.detail),
                has_style: toggle.label.is_some() as u8, reserved2: 0, variant: toggle.variant, reserved3: [0; 4], style: toggle.label.as_ref().map_or_else(Default::default, pxui_types::ffi::PxuiLabelStyle::from),
            };
            unsafe { lib::pxui_ui_toggle(self.0.as_ptr(), &desc, &mut out) }
        };
        check(self, rc);
        let mut r = response(&out);
        r.changed = r.clicked;
        r
    }
    /// The one body of `segmented`, as `toggle_keyed`: the strip's response, the choice and the option a secondary press began on.
    #[track_caller]
    pub(crate) fn segmented_keyed(&mut self, key: &str, name: &str, options: &[Segment], selected: Option<usize>, segmented: &Segmented) -> PickResponse {
        #[cfg(feature = "static")]
        let (mut response, chosen, secondary) = {
            let (mut out, mut chosen, mut secondary) = (pxui_abi_link::trusted::EngineResponse::default(), None, None);
            let rc = unsafe { pxui_abi_link::trusted::segmented(self.0.as_ptr(), key, name, options, selected, segmented.enabled, segmented.h.unwrap_or(0.0), segmented.grow,
                segmented.look, segmented.w.unwrap_or(0.0), segmented.padding, segmented.min_segment, segmented.focus_on_click, segmented.tab_stop, &mut out, &mut chosen, &mut secondary) };
            check(self, rc);
            (engine_response(&out), chosen, secondary)
        };
        #[cfg(not(feature = "static"))]
        let (mut response, chosen, secondary) = {
            let mut out = PxuiResponse::EMPTY;
            let mut items = crate::PickItems::new();
            items.fill(options);
            let states = segmented.look.map(six);
            let desc = pxui_types::ffi::PxuiSegmentedDesc {
                size: core::mem::size_of::<pxui_types::ffi::PxuiSegmentedDesc>() as u32, enabled: segmented.enabled as u8, grow: segmented.grow as u8, reserved: [0; 2], h: segmented.h.unwrap_or(0.0),
                states: states.as_ref().map_or(core::ptr::null(), |l| l.as_ptr()), key: as_str(key), name: as_str(name), selected: selected.unwrap_or(0),
                w: segmented.w.unwrap_or(0.0), padding: segmented.padding, min_segment: segmented.min_segment, variant: segmented.variant, reserved2: 0,
                names: Slice { ptr: core::ptr::null(), len: 0 }, has_selected: selected.is_some() as u8, reserved3: [0; 7], focus_on_click: segmented.focus_on_click as u8, reserved4: [u8::from(!segmented.tab_stop), 0, 0, 0, 0, 0, 0],
            };
            let mut result = pxui_types::ffi::PxuiSegmentedResult::EMPTY;
            check(self, unsafe { lib::pxui_ui_segmented(self.0.as_ptr(), &desc, items.span(), &mut out, &mut result) });
            (response(&out), (result.has_chosen != 0).then_some(result.chosen as usize), (result.has_secondary != 0).then_some(result.secondary as usize))
        };
        response.changed = chosen != selected.filter(|_| !options.is_empty()).map(|i| i.min(options.len() - 1));
        PickResponse { response, chosen, chosen_id: chosen.and_then(|i| options.get(i)?.id), secondary }
    }
    /// The one body of `disabled`: `f` runs under the library's scope.
    #[track_caller]
    pub(crate) fn disabled_scope(&mut self, disabled: bool, mut f: &mut dyn FnMut(&mut Ui)) {
        check(self, unsafe { lib::pxui_ui_disabled(self.0.as_ptr(), disabled as u8, Some(call), &mut f as *mut _ as *mut c_void) })
    }
    /// The one body of `dialog`: linked statically, the library's trusted entry with the buttons as they are; else the buttons as a
    /// descriptor (their labels and flags) and the body as a callback.
    #[track_caller]
    pub(crate) fn dialog_keyed(&mut self, key: &str, title: &str, buttons: &[DialogButton], style: &Dialog, mut body: &mut dyn FnMut(&mut Ui)) -> Chosen {
        #[cfg(feature = "static")]
        {
            let mut out = Chosen::default();
            check(self, unsafe { let outer = self.0.as_ptr(); pxui_abi_link::trusted::dialog(outer, key, title, buttons, style, inner!(outer, |ui: &mut Ui| body(ui)), &mut out) });
            out
        }
        #[cfg(not(feature = "static"))]
        {
            let (mut texts, mut details) = ([Str::default(); 64], [Str::default(); 64]);
            let at = |pick: fn(&DialogButton) -> bool| buttons.iter().position(pick).map_or(-1, |i| i as i64);
            let mask = |pick: fn(&DialogButton) -> bool| buttons.iter().take(64).enumerate().fold(0u64, |m, (i, b)| m | (pick(b) as u64) << i);
            for ((text, detail), b) in texts.iter_mut().zip(details.iter_mut()).zip(buttons) { (*text, *detail) = (as_str(b.text), as_str(b.detail)); }
            let desc = PxuiDialogDesc {
                size: core::mem::size_of::<PxuiDialogDesc>() as u32, width: style.w, key: as_str(key), title: as_str(title),
                buttons: Slice { ptr: texts.as_ptr(), len: buttons.len() }, default_at: at(|b| b.primary), cancel_at: at(|b| b.cancel),
                danger: mask(|b| b.danger), disabled: mask(|b| !b.enabled),
                details: Slice { ptr: details.as_ptr(), len: buttons.len() }, variant: style.variant, reserved_variant: [0; 6],
            };
            let mut result = PxuiDialogResult::EMPTY;
            check(self, unsafe { lib::pxui_ui_dialog(self.0.as_ptr(), &desc, Some(call), &mut body as *mut _ as *mut c_void, &mut result) });
            Chosen { chosen: (result.has_chosen != 0).then_some(result.chosen as usize), chosen_id: None, dismissed: result.dismissed != 0 }
        }
    }
}

// The extension set (`pxui::ext`): free functions on a `Ui`, out of the prelude, with no stability promise.
/// Builds a splitter grip and returns its handle and input signal.
///
/// Allocates: when formatting the label or growing the frame storage.
/// Identity: the formatted `label` identifies the grip under its current parent.
/// Panics: when the library refuses the build.
///
/// ```
/// pxui::doc::frames(1, &mut |ui| { let _ = pxui::ext::grip(ui, format_args!("divider"), pxui::ui::Axis::Row, None); });
/// ```
#[track_caller]
pub fn grip(ui: &mut Ui, label: Arguments, axis: Axis, rect: Option<Rect>) -> (Handle, Signal) {
    let (mut out, mut raw) = (Handle::default(), PxuiSignal::default());
    let label = Label::new(label);
    let code = match axis { Axis::Row => 0, _ => 1 };
    check(ui, unsafe { lib::pxui_ui_grip(ui.0.as_ptr(), as_str(label.as_str()), code, rect.is_some() as u8, rect.unwrap_or_default(), &mut out, &mut raw) });
    (out, decode_signal(&raw))
}
/// Builds the inspector’s hint bar and item count.
///
/// Allocates: when the frame arena or retained storage first grows; never on a warm frame.
/// Panics: when the library refuses the call.
///
/// ```
/// pxui::doc::frames(1, &mut |ui| { pxui::ext::inspector_bar(ui, &[("?", "Help")], 1); });
/// ```
#[track_caller]
pub fn inspector_bar(ui: &mut Ui, hints: &[(&str, &str)], count: i64) {
    let hints = crate::kit::Hints::new(hints);
    check(ui, unsafe { lib::pxui_ui_inspector_bar(ui.0.as_ptr(), hints.span(), count) })
}
/// Builds the contents of the inspector body.
///
/// Allocates: when the frame arena or retained storage first grows; never on a warm frame.
/// Panics: when the library refuses the call.
///
/// ```
/// pxui::doc::frames(1, &mut |ui| { pxui::ext::inspector_body(ui, &mut |ui| { ui.label("Contents", pxui::Label::DEFAULT); }); });
/// ```
#[track_caller]
pub fn inspector_body(ui: &mut Ui, mut f: &mut dyn FnMut(&mut Ui)) {
    check(ui, unsafe { lib::pxui_ui_inspector_body(ui.0.as_ptr(), Some(call), &mut f as *mut _ as *mut c_void) })
}
/// Builds a single 32-point inspector header row and reports its title and any button press.
///
/// The title is borrowed from `ui`. Copy it if it must outlive the next mutable UI call.
/// Allocates: if retained storage must grow or a rename is being edited. An unchanged warm header does not allocate.
/// Identity: `key` identifies the header under its current parent.
/// Panics: if the library refuses the call or there are more than 256 actions.
///
/// ```
/// pxui::doc::frames(1, &mut |ui| {
///     let head = pxui::ext::inspector_header(ui, "details", None, None, None, None, &[], None, false, "Title", "");
///     assert_eq!(head.renamed, "Title");
/// });
/// ```
#[allow(clippy::too_many_arguments)]
#[track_caller]
pub fn inspector_header<'ui>(ui: &'ui mut Ui, key: &str, kind: Option<&str>, badge: Option<&str>, index: Option<&str>, rename: Option<Rc<dyn Fn(&str) -> bool>>,
    actions: &[HeadAction], reset: Option<&str>, reset_enabled: bool, title: &str, detail: &str) -> Head<'ui> {
    let text = |value: Option<&str>| value.map_or_else(Str::default, as_str);
    // The ABI accepts at most 256 actions.
    const MAX_ACTIONS: usize = 256;
    assert!(actions.len() <= MAX_ACTIONS, "too many inspector header actions");
    let mut descs = [const { std::mem::MaybeUninit::uninit() }; MAX_ACTIONS];
    for (slot, action) in descs.iter_mut().zip(actions) {
        slot.write(PxuiHeadActionDesc {
            size: core::mem::size_of::<PxuiHeadActionDesc>() as u32,
            active: action.active as u8, usable: action.usable as u8, reserved: [0; 2],
            caption: as_str(&action.caption), keycap: as_str(&action.keycap),
        });
    }
    let desc = PxuiHeaderDesc {
        size: core::mem::size_of::<PxuiHeaderDesc>() as u32, has_kind: kind.is_some() as u8, has_badge: badge.is_some() as u8, has_index: index.is_some() as u8,
        has_reset: reset.is_some() as u8, reset_enabled: reset_enabled as u8, reserved: [0; 3], key: as_str(key), kind: text(kind), badge: text(badge), index: text(index),
        reset: text(reset), title: as_str(title), detail: as_str(detail), actions: Slice { ptr: descs.as_ptr().cast(), len: actions.len() },
    };
    let mut out = PxuiHeadOut { size: core::mem::size_of::<PxuiHeadOut>() as u32, has_chosen: 0, reset_pressed: 0, reserved: [0; 2], renamed: Str::default(), chosen: 0 };
    let user = rename.as_ref().map_or(core::ptr::null_mut(), |rename| rename as *const Rc<dyn Fn(&str) -> bool> as *mut c_void);
    check(ui, unsafe { lib::pxui_ui_inspector_header(ui.0.as_ptr(), &desc, rename.is_some().then_some(rename_call as extern "C" fn(*mut c_void, Str) -> u8), user, &mut out) });
    let renamed = crate::lent_str(out.renamed);
    Head { renamed, chosen: (out.has_chosen != 0).then_some(out.chosen), reset_pressed: out.reset_pressed != 0 }
}
/// The fraction of a dragged `kept_drag` field's track under the pointer, and the pointer's points from the press.
/// A stale field or one that is not being dragged returns `None`.
/// Allocates: never.
/// Panics: for library errors other than a stale handle.
///
/// ```
/// pxui::doc::frames(1, &mut |ui| {
///     let field = ui.node("gain", pxui::Node::DEFAULT);
///     assert!(pxui::ext::field_drag(ui, &field).is_none());
/// });
/// ```
#[track_caller]
pub fn field_drag(ui: &Ui, field: &Handle) -> Option<(f32, f32)> {
    let (mut present, mut out) = (0, Point::default());
    let rc = unsafe { lib::pxui_ui_field_drag(ui.0.as_ptr(), field, &mut present, &mut out) };
    (crate::live(ui, rc) && present != 0).then_some((out.x, out.y))
}
