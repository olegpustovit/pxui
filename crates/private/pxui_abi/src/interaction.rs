//! Building blocks for widgets written outside the library: focus, per-box state and `signal`.
use crate::state::{KeyChunk, PxuiUi, fail, get, live_box};
use crate::ui::{button_code, key_code};
use crate::{PXUI_ERR_ARGUMENT, PxuiBox, PxuiSignal, Str};
use input::{Event, ScrollPhase};
use pxui_core::ui::Signal;
use pxui_types::Event as FfiEvent;
use pxui_types::ffi::PxuiTravel;

export!(pub unsafe fn pxui_ui_focus_box(ui: *mut PxuiUi, box_: *const PxuiBox) -> i32 {
    let Some(state) = (unsafe { get(ui) }) else { return PXUI_ERR_ARGUMENT; };
    if box_.is_null() { return unsafe { fail(ui, "null focus box") }; }
    let engine = unsafe { &mut *state.engine };
    let Some(box_) = live_box(engine, unsafe { *box_ }).filter(|box_| engine.live(box_)) else { return unsafe { crate::state::fail_code(ui, "stale focus box", crate::PXUI_ERR_STALE) }; };
    engine.focus_box(&box_);
    0
});

export!(build pub unsafe fn pxui_ui_request_text_input(ui: *mut PxuiUi, box_: *const PxuiBox, area: *const pxui_types::geom::Rect, caret: f32) -> i32 {
    let Some(state) = (unsafe { get(ui) }) else { return PXUI_ERR_ARGUMENT; };
    if box_.is_null() || area.is_null() { return unsafe { fail(ui, "null text input argument") }; }
    let area = unsafe { *area };
    if ![area.x, area.y, area.w, area.h, caret].iter().all(|value| value.is_finite())
        || area.w <= 0.0 || area.h <= 0.0 || caret < 0.0 || caret > area.w
    {
        return unsafe { fail(ui, "invalid text input geometry") };
    }
    let engine = unsafe { &mut *state.engine };
    let Some(box_) = live_box(engine, unsafe { *box_ }).filter(|box_| engine.is_current_build_box(box_)) else {
        return unsafe { crate::state::fail_code(ui, "stale text input box", crate::PXUI_ERR_STALE) };
    };
    engine.request_text_input(&box_, area, caret);
    0
});

export!(pub unsafe fn pxui_ui_focus_default(ui: *mut PxuiUi, box_: *const PxuiBox) -> i32 {
    let Some(state) = (unsafe { get(ui) }) else { return PXUI_ERR_ARGUMENT; };
    if box_.is_null() { return unsafe { fail(ui, "null default focus box") }; }
    let engine = unsafe { &mut *state.engine };
    let Some(box_) = live_box(engine, unsafe { *box_ }).filter(|box_| engine.live(box_)) else { return unsafe { crate::state::fail_code(ui, "stale default focus box", crate::PXUI_ERR_STALE) }; };
    engine.focus_default(&box_);
    0
});

export!(pub unsafe fn pxui_ui_focused(ui: *mut PxuiUi, box_: *const PxuiBox, out: *mut u8) -> i32 {
    let Some(state) = (unsafe { get(ui) }) else { return PXUI_ERR_ARGUMENT; };
    if box_.is_null() || out.is_null() { return unsafe { fail(ui, "null focused argument") }; }
    let engine = unsafe { &*state.engine };
    let Some(box_) = live_box(engine, unsafe { *box_ }) else { return unsafe { crate::state::fail_code(ui, "stale focused box", crate::PXUI_ERR_STALE) }; };
    unsafe { *out = engine.focused(&box_) as u8; }
    0
});

export!(pub unsafe fn pxui_ui_state(ui: *mut PxuiUi, box_: *const PxuiBox, default: i64, out: *mut i64) -> i32 {
    let Some(state) = (unsafe { get(ui) }) else { return PXUI_ERR_ARGUMENT; };
    if box_.is_null() || out.is_null() { return unsafe { fail(ui, "null state argument") }; }
    let engine = unsafe { &*state.engine };
    let Some(box_) = live_box(engine, unsafe { *box_ }) else { return unsafe { crate::state::fail_code(ui, "stale state box", crate::PXUI_ERR_STALE) }; };
    unsafe { *out = engine.state(&box_, default); }
    0
});

export!(pub unsafe fn pxui_ui_set_state(ui: *mut PxuiUi, box_: *const PxuiBox, value: i64) -> i32 {
    let Some(state) = (unsafe { get(ui) }) else { return PXUI_ERR_ARGUMENT; };
    if box_.is_null() { return unsafe { fail(ui, "null state box") }; }
    let engine = unsafe { &mut *state.engine };
    let Some(box_) = live_box(engine, unsafe { *box_ }) else { return unsafe { crate::state::fail_code(ui, "stale state box", crate::PXUI_ERR_STALE) }; };
    engine.set_state(&box_, value);
    0
});

/// The bytes of the text `event` carries; a file dialog's paths are joined by NUL.
fn text_len(event: &Event) -> usize {
    match event {
        Event::TextInput(s) | Event::TextEditing { text: s, .. } => s.len(),
        Event::Paste(s) | Event::OpenUrl(s) | Event::RemoteNotificationError(s) | Event::FileDialog { result: Err(s), .. } | Event::FilesDropped { paths: Err(s), .. } => s.len(),
        Event::FilesDroppedBytes { paths, .. } => paths.iter().map(Vec::len).sum::<usize>() * 2 + paths.len().saturating_sub(1),
        Event::RemoteNotificationToken(bytes) => bytes.len() * 2,
        Event::FileDialog { result: Ok(paths), .. } | Event::FilesDropped { paths: Ok(paths), .. } => paths.iter().map(String::len).sum::<usize>() + paths.len().saturating_sub(1),
        _ => 0,
    }
}

/// Encodes `value` and appends the text it carries to `text` (the caller reserved room, so pointers into it stay valid).
fn encode(value: &Event, text: &mut String, touches:&mut Vec<pxui_types::Touch>) -> FfiEvent {
    let mut out = FfiEvent::default();
    match value {
        Event::Touch(t)=> {
            touches.push(pxui_types::Touch::new(t.device,t.finger,[t.point.0,t.point.1],t.time,t.pressure,t.phase.code()));
            out.kind=FfiEvent::TOUCH;
            out.text=Str {ptr:touches.as_ptr().wrapping_add(touches.len()-1).cast(),len:core::mem::size_of::<pxui_types::Touch>()};
        }
        Event::KeyPressed(k) => { out.kind = FfiEvent::KEY_PRESSED; out.code = key_code(*k); }
        Event::KeyReleased(k) => { out.kind = FfiEvent::KEY_RELEASED; out.code = key_code(*k); }
        Event::PointerMoved(p) => { out.kind = FfiEvent::POINTER_MOVED; (out.x, out.y) = *p; }
        Event::PointerPressed(b, p) => { out.kind = FfiEvent::POINTER_PRESSED; out.code = button_code(*b); (out.x, out.y) = *p; }
        Event::PointerReleased(b, p) => { out.kind = FfiEvent::POINTER_RELEASED; out.code = button_code(*b); (out.x, out.y) = *p; }
        Event::PointerCancelled(b) => { out.kind = FfiEvent::POINTER_CANCELLED; out.code = button_code(*b); }
        Event::Scrolled(p) => { out.kind = FfiEvent::SCROLLED; (out.x, out.y) = *p; }
        Event::TextInput(s) => { out.kind = FfiEvent::TEXT_INPUT; text.push_str(s); }
        Event::Paste(s) => { out.kind = FfiEvent::PASTE; text.push_str(s); }
        Event::TextEditing { text: s, start, length } => { out.kind = FfiEvent::TEXT_EDITING; out.x = *start as f64; out.y = *length as f64; text.push_str(s); }
        Event::FilesDropped { position, paths } => {
            out.kind=FfiEvent::FILES_DROPPED; (out.x,out.y)=*position;
            match paths {
                Ok(paths)=>for (i,p) in paths.iter().enumerate() {if i!=0 {text.push('\0');} text.push_str(p);},
                Err(error)=>{out.code=1;text.push_str(error);}
            }
        }
        Event::FilesDroppedBytes { position, paths } => {
            out.kind = FfiEvent::FILES_DROPPED;
            out.code = 2;
            (out.x, out.y) = *position;
            input::wire::append_file_bytes(text, paths);
        }
        Event::FileDragMoved(p) => { out.kind = FfiEvent::FILE_DRAG_MOVED; (out.x, out.y) = *p; }
        Event::FileDragEnded => out.kind = FfiEvent::FILE_DRAG_ENDED,
        Event::Pinched(v) => { out.kind = FfiEvent::PINCHED; out.value = *v; }
        Event::FileDialog { id, result } => {
            out.kind = FfiEvent::FILE_DIALOG;
            out.value = *id as f64;
            match result {
                Ok(paths) => { out.code = 0; for (i, p) in paths.iter().enumerate() { if i != 0 { text.push('\0'); } text.push_str(p); } }
                Err(message) => { out.code = 1; text.push_str(message); }
            }
        }
        Event::DialogOpened(id) => { out.kind = FfiEvent::DIALOG_OPENED; out.code = *id as u32; }
        Event::Resized((w, h)) => { out.kind = FfiEvent::RESIZED; out.x = *w as f64; out.y = *h as f64; }
        Event::FocusLost => out.kind = FfiEvent::FOCUS_LOST,
        Event::FocusGained => out.kind = FfiEvent::FOCUS_GAINED,
        Event::Closed => out.kind = FfiEvent::CLOSED,
        Event::PixelSizeChanged((w, h)) => { out.kind = FfiEvent::PIXEL_SIZE_CHANGED; out.x = *w as f64; out.y = *h as f64; }
        Event::EnvironmentChanged => out.kind = FfiEvent::ENVIRONMENT_CHANGED,
        Event::VisibilityChanged(v) => { out.kind = FfiEvent::VISIBILITY_CHANGED; out.value = *v as u8 as f64; }
        Event::TrackpadScrolled { delta, phase, time } => {
            out.kind = FfiEvent::TRACKPAD_SCROLLED;
            (out.x, out.y) = *delta;
            out.code = match phase { ScrollPhase::Touched => 0, ScrollPhase::Moved => 1, ScrollPhase::Lifted => 2, ScrollPhase::Momentum => 3 };
            out.value = *time;
        }
        Event::OpenUrl(url) => { out.kind = FfiEvent::OPEN_URL; text.push_str(url); }
        Event::MenuAction(id) => { out.kind = FfiEvent::MENU_ACTION; out.value = *id as f64; }
        Event::NotificationPermission(granted) => { out.kind = FfiEvent::NOTIFICATION_PERMISSION; out.value = u8::from(*granted) as f64; }
        Event::RemoteNotificationToken(bytes) => {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            out.kind = FfiEvent::REMOTE_NOTIFICATION_TOKEN;
            for &b in bytes {
                text.push(HEX[(b >> 4) as usize] as char);
                text.push(HEX[(b & 0x0f) as usize] as char);
            }
        }
        Event::RemoteNotificationError(err) => { out.kind = FfiEvent::REMOTE_NOTIFICATION_ERROR; text.push_str(err); }
        Event::ClipboardMedia(id) => { out.kind = FfiEvent::CLIPBOARD_MEDIA; out.code = *id; }
        // Kind 0 is none: the app reads a dropped link from its window's events.
        Event::LinkDropped { .. } => {}
    }
    out
}

/// Encodes `keys` into `chunk`: its events, and their text in one buffer that the events point into.
fn fill(chunk: &mut KeyChunk, keys: &[Event], surface: u64) {
    chunk.events.clear();
    chunk.text.clear();
    chunk.touches.clear();
    chunk.touches.reserve(keys.iter().filter(|e|matches!(e,Event::Touch(_))).count());
    chunk.text.reserve(keys.iter().map(text_len).sum());
    for key in keys {
        let start = chunk.text.len();
        let mut event = encode(key, &mut chunk.text,&mut chunk.touches);
        event.surface = surface;
        let len = chunk.text.len() - start;
        if len != 0 { event.text = Str { ptr: chunk.text.as_ptr().wrapping_add(start), len }; }
        chunk.events.push(event);
    }
}

fn signal_record(signal: &Signal) -> PxuiSignal {
    let flags = signal.hovered as u32 | (signal.pressed as u32) << 1 | (signal.held as u32) << 2 | (signal.released as u32) << 3
        | (signal.clicked as u32) << 4 | (signal.double_clicked as u32) << 5 | (signal.dragging as u32) << 6;
    let selection = signal.a11y_select.unwrap_or((0, 0));
    PxuiSignal {
        size: core::mem::size_of::<PxuiSignal>() as u32, flags, reserved: [0; 4],
        has_subtree_press: signal.subtree_press.is_some() as u8, subtree_press: signal.subtree_press.unwrap_or(0),
        clicks: signal.clicks, drag: [signal.drag.0, signal.drag.1], pointer: [signal.pointer.0, signal.pointer.1],
        press_point: [signal.press_point.0, signal.press_point.1], release_point: [signal.release_point.0, signal.release_point.1],
        button: signal.button.map_or(u8::MAX, |b| button_code(b) as u8), scroll: [signal.scroll.0, signal.scroll.1], pinch: signal.pinch,
        has_a11y_value: signal.a11y_value.is_some() as u8, a11y_value: signal.a11y_value.unwrap_or(0.0),
        has_a11y_select: signal.a11y_select.is_some() as u8, a11y_select: [selection.0, selection.1], keys: Default::default(),
    }
}

/// Fills `output` from `signal`; its key events (and their text) are kept in the `Ui`'s chunk buffers until the next frame.
pub(crate) fn write_signal(state: &PxuiUi, signal: &Signal, output: &mut PxuiSignal) {
    *output = signal_record(signal);
    if !signal.keys.is_empty() {
        let shared = state.shared();
        if shared.chunks_used == shared.chunks.len() { shared.chunks.push(KeyChunk::default()); }
        let chunk = &mut shared.chunks[shared.chunks_used];
        shared.chunks_used += 1;
        fill(chunk, &signal.keys, shared.surface);
        output.keys = pxui_types::ffi::Strided::of(&chunk.events);
    }
}

// Borrow routed events rather than constructing an owned core Signal's event vector.
pub(crate) fn write_borrowed_signal(state: &PxuiUi, signal: &Signal, keys: &[(Event, Vec<input::Key>)], output: &mut PxuiSignal) {
    *output = signal_record(signal);
    if !keys.is_empty() {
        let shared = state.shared();
        if shared.chunks_used == shared.chunks.len() { shared.chunks.push(KeyChunk::default()); }
        let chunk = &mut shared.chunks[shared.chunks_used];
        shared.chunks_used += 1;
        chunk.events.clear();
        chunk.text.clear();
        chunk.touches.clear();
        chunk.touches.reserve(keys.iter().filter(|(e,_)|matches!(e,Event::Touch(_))).count());
        chunk.text.reserve(keys.iter().map(|(event, _)| text_len(event)).sum());
        for (event, _) in keys {
            let start = chunk.text.len();
            let mut event = encode(event, &mut chunk.text,&mut chunk.touches);
            event.surface = shared.surface;
            let len = chunk.text.len() - start;
            if len != 0 { event.text = Str { ptr: chunk.text.as_ptr().wrapping_add(start), len }; }
            chunk.events.push(event);
        }
        output.keys = pxui_types::ffi::Strided::of(&chunk.events);
    }
}

// One call, scalars in `out`; `out.keys` (and the text its events point at) is borrowed from the `Ui` until the next frame.
// A box with no key events costs no allocation.
export!(pub unsafe fn pxui_ui_signal(ui: *mut PxuiUi, box_: *const PxuiBox, out: *mut PxuiSignal) -> i32 {
    let Some(state) = (unsafe { get(ui) }) else { return PXUI_ERR_ARGUMENT; };
    if box_.is_null() || out.is_null() { return unsafe { fail(ui, "invalid signal arguments") }; }
    let engine = unsafe { &*state.engine };
    let Some(box_) = live_box(engine, unsafe { *box_ }) else { return unsafe { crate::state::fail_code(ui, "stale signal box", crate::PXUI_ERR_STALE) }; };
    let signal = engine.signal(&box_);
    unsafe { write_borrowed_signal(state, &signal, engine.key_events_ref(&box_), &mut *out); }
    0
});

// 2.43: the wheel's or the trackpad's travel routed to the box this frame, as its content moves; scalars only.
export!(
    pub unsafe fn pxui_ui_travel(
        ui: *mut PxuiUi,
        box_: *const PxuiBox,
        out: *mut PxuiTravel,
    ) -> i32 {
        let Some(state) = (unsafe { get(ui) }) else {
            return PXUI_ERR_ARGUMENT;
        };
        if box_.is_null() {
            return unsafe { fail(ui, "invalid travel box") };
        }
        let Some(out) = sized_mut!(out) else {
            return unsafe { fail(ui, "invalid travel output") };
        };
        let engine = unsafe { &*state.engine };
        let Some(box_) = live_box(engine, unsafe { *box_ }) else {
            return unsafe {
                crate::state::fail_code(ui, "stale travel box", crate::PXUI_ERR_STALE)
            };
        };
        let travel = engine.travel(&box_);
        // the core's bits are the record's flags
        *out = PxuiTravel {
            flags: u32::from(travel.bits),
            delta: [travel.delta.0, travel.delta.1],
            ..PxuiTravel::default()
        };
        0
    }
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn travel_flags_are_the_engine_bits() {
        use pxui_core::ui::Travel;
        assert_eq!(
            (
                u32::from(Travel::PRECISE),
                u32::from(Travel::TOUCHED),
                u32::from(Travel::LIFTED),
                u32::from(Travel::MOMENTUM)
            ),
            (
                PxuiTravel::PRECISE,
                PxuiTravel::TOUCHED,
                PxuiTravel::LIFTED,
                PxuiTravel::MOMENTUM
            )
        );
    }

    #[test]
    fn signal_event_encoding_preserves_edit_trackpad_and_file_dialog_fields() {
        let keys = [
            Event::TextEditing { text: "abc".into(), start: 2, length: 1 },
            Event::TrackpadScrolled { delta: (3.0, -4.0), phase: ScrollPhase::Momentum, time: 5.0 },
            Event::FileDialog { id: 7, result: Ok(vec!["a".into(), "bc".into()]) },
            Event::TextInput("é".into()),
        ];
        let mut chunk = KeyChunk::default();
        fill(&mut chunk, &keys, 1);
        let e = &chunk.events;
        assert_eq!((e[0].kind, e[0].x, e[0].y), (FfiEvent::TEXT_EDITING, 2.0, 1.0));
        assert_eq!((e[1].kind, e[1].code, e[1].x, e[1].y, e[1].value), (FfiEvent::TRACKPAD_SCROLLED, 3, 3.0, -4.0, 5.0));
        let text = |i: usize| unsafe { core::str::from_utf8(core::slice::from_raw_parts(e[i].text.ptr, e[i].text.len)).unwrap() };
        assert_eq!((text(0), text(2), text(3)), ("abc", "a\0bc", "é"));
        assert_eq!(e[1].text.len, 0);
    }
}
