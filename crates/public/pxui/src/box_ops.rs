//! Boxes and what hangs off them, with the engine's names and shapes (see `ui_state` for how failures surface).
use pxui_types::ui::DismissOpts;
use crate::Handle;
use crate::node::{look, mark};
use crate::{as_str, as_text, check, Ui};
use pxui_types::{geom::{Point, Rect}, ffi::{PxuiLookDesc, PxuiMarkDesc, Slice}, theme::Look, Dir, Mark, PxuiBox, Str};
use std::fmt::{Arguments, Write};

library!(lib {
    fn pxui_ui_reveal(ui: *mut PxuiUi, list: *const PxuiBox, index: usize) -> i32;
    fn pxui_ui_reveal_descendant(ui: *mut PxuiUi, scroll: *const PxuiBox, child: *const PxuiBox) -> i32;
    fn pxui_ui_keep_scroll_on_prepend(ui: *mut PxuiUi, list: *const PxuiBox, count: usize) -> i32;
    fn pxui_ui_dismiss(ui: *mut PxuiUi, box_: *const PxuiBox, request: *const pxui_types::ffi::PxuiDismissIn, out: *mut pxui_types::ffi::PxuiDismissOut) -> i32;
    fn pxui_ui_swipe_actions(ui: *mut PxuiUi, box_: *const PxuiBox, request: *const pxui_types::ffi::PxuiSwipeIn) -> i32;
    fn pxui_ui_modal_surfaces(ui: *mut PxuiUi, set: u32, scrim: pxui_types::geom::Rgba, ground: pxui_types::geom::Rgba) -> i32;
    fn pxui_ui_popup_plate(ui: *mut PxuiUi, request: *const pxui_types::ffi::PxuiPopupPlate) -> i32;
    fn pxui_ui_popup_plate_with_paper_inset(ui: *mut PxuiUi, request: *const pxui_types::ffi::PxuiPopupPlate, top_inset: f32) -> i32;
    fn pxui_ui_popup_plate_step(ui: *mut PxuiUi, request: *const pxui_types::ffi::PxuiPopupPlate, step: u64, pressed_y: f32) -> i32;
    fn pxui_ui_edge_back_travel(ui: *mut PxuiUi, box_: *const PxuiBox, out: *mut pxui_types::ffi::PxuiVerticalTravelOut) -> i32;
    fn pxui_ui_vertical_travel(ui: *mut PxuiUi, box_: *const PxuiBox, distance: f32, threshold: f32, exclude: *const PxuiBox, out: *mut pxui_types::ffi::PxuiVerticalTravelOut) -> i32;
    fn pxui_ui_gesture(ui: *mut PxuiUi, box_: *const PxuiBox, request: *const pxui_types::ffi::PxuiGestureIn, commands: u32, out: *mut pxui_types::ffi::PxuiGestureOut) -> i32;
    fn pxui_ui_set_at(ui: *mut PxuiUi, box_: *const PxuiBox, x: f32, y: f32) -> i32;
    fn pxui_ui_node_fields(ui: *mut PxuiUi, box_: *const PxuiBox, out: *mut pxui_types::ffi::PxuiNodeFields) -> i32;
    fn pxui_ui_node_layout(ui: *mut PxuiUi, box_: *const PxuiBox, out: *mut pxui_types::Node) -> i32;
    fn pxui_ui_set_node_layout(ui: *mut PxuiUi, box_: *const PxuiBox, node: *const pxui_types::Node) -> i32;
    fn pxui_ui_set_node_fields(ui: *mut PxuiUi, box_: *const PxuiBox, fields: *const pxui_types::ffi::PxuiNodeFields) -> i32;
    fn pxui_ui_patch_look(ui: *mut PxuiUi, box_: *const PxuiBox, value: *const PxuiLookDesc, out: *mut u8) -> i32;
    fn pxui_ui_patch_rect(ui: *mut PxuiUi, box_: *const PxuiBox, value: Rect, out: *mut u8) -> i32;
    fn pxui_ui_patch_mark(ui: *mut PxuiUi, box_: *const PxuiBox, value: *const PxuiMarkDesc, out: *mut u8) -> i32;
    fn pxui_ui_local_rect(ui: *mut PxuiUi, box_: *const PxuiBox, out: *mut Rect) -> i32;
    fn pxui_ui_scroll_offset(ui: *mut PxuiUi, box_: *const PxuiBox, which: u32, out: *mut f32) -> i32;
    fn pxui_ui_set_scroll_offset(ui: *mut PxuiUi, box_: *const PxuiBox, value: f32) -> i32;
    fn pxui_ui_scroll_offset_x(ui: *mut PxuiUi, box_: *const PxuiBox, which: u32, out: *mut f32) -> i32;
    fn pxui_ui_set_scroll_offset_x(ui: *mut PxuiUi, box_: *const PxuiBox, value: f32) -> i32;
    fn pxui_ui_text_state(ui: *mut PxuiUi, box_: *const PxuiBox, present: *mut u8, out: *mut Str) -> i32;
    fn pxui_ui_set_text_state(ui: *mut PxuiUi, box_: *const PxuiBox, present: u8, value: Str) -> i32;
    fn pxui_ui_cached_label(ui: *mut PxuiUi, box_: *const PxuiBox, index: u64, text: Str, out: *mut Str) -> i32;
    fn pxui_ui_to_front(ui: *mut PxuiUi, order: i64, box_: *const PxuiBox) -> i32;
    fn pxui_ui_carrying(ui: *mut PxuiUi, present: *mut u8, kind: *mut Str, value: *mut Str) -> i32;
    fn pxui_ui_carry(ui: *mut PxuiUi, has_from: u8, from: *const PxuiBox, kind: Str, value: Str) -> i32;
    fn pxui_ui_transfer_carry(ui: *mut PxuiUi, to: *const PxuiBox, out: *mut u8) -> i32;
    fn pxui_ui_cancel_carry(ui: *mut PxuiUi) -> i32;
    fn pxui_ui_drop_target(ui: *mut PxuiUi, box_: *const PxuiBox, tag: *mut u32, kind: *mut Str, value: *mut Str) -> i32;
    fn pxui_ui_context_at(ui: *mut PxuiUi, box_: *const PxuiBox, present: *mut u8, out: *mut Point) -> i32;
    fn pxui_ui_hovered(ui: *mut PxuiUi, box_: *const PxuiBox, within: u8, out: *mut u8) -> i32;
    fn pxui_ui_press_keys(ui: *mut PxuiUi, box_: *const PxuiBox, ptr: *mut *const u32, len: *mut usize) -> i32;
    fn pxui_ui_root_at(ui: *mut PxuiUi, x: f32, y: f32, roots: Slice<i64>, present: *mut u8, out: *mut i64) -> i32;
    fn pxui_ui_paint_only_view(ui: *mut PxuiUi, box_: *const PxuiBox, out: *mut PxuiBox) -> i32;
    fn pxui_ui_view_offset(ui: *mut PxuiUi, box_: *const PxuiBox, dx: f32, dy: f32) -> i32;
    fn pxui_ui_view_opacity(ui:*mut PxuiUi,box_:*const PxuiBox,opacity:f32)->i32;
    fn pxui_ui_view_scale(ui:*mut PxuiUi,box_:*const PxuiBox,scale:f32)->i32;
    fn pxui_ui_view_clip(ui:*mut PxuiUi,box_:*const PxuiBox,clip:*const Rect)->i32;
    fn pxui_ui_view_transform_about(ui: *mut PxuiUi, box_: *const PxuiBox, scale: f32, transform: *const f32, px: f32, py: f32) -> i32;
    fn pxui_ui_view_backdrop_blur(ui: *mut PxuiUi, box_: *const PxuiBox, sigma: f32) -> i32;
    fn pxui_ui_view_backdrop_saturation(ui: *mut PxuiUi, box_: *const PxuiBox, saturation: f32) -> i32;
});

/// A label written from `format_args!`: up to 128 bytes on the stack, longer ones on the heap.
pub(crate) struct Label {
    stack: [u8; 128],
    len: usize,
    heap: String,
}

impl Label {
    pub(crate) fn new(args: Arguments) -> Label {
        let mut label = Label { stack: [0; 128], len: 0, heap: String::new() };
        let _ = label.write_fmt(args);
        label
    }
    pub(crate) fn as_str(&self) -> &str {
        if self.heap.is_empty() { core::str::from_utf8(&self.stack[..self.len]).unwrap_or("") } else { &self.heap }
    }
}

impl Write for Label {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        if self.heap.is_empty() && self.len + s.len() <= self.stack.len() {
            self.stack[self.len..self.len + s.len()].copy_from_slice(s.as_bytes());
            self.len += s.len();
        } else {
            if self.heap.is_empty() { self.heap.push_str(core::str::from_utf8(&self.stack[..self.len]).unwrap_or("")); }
            self.heap.push_str(s);
        }
        Ok(())
    }
}

/// The payload a drag or key carry holds, borrowed from the library until the next mutable call on the `Ui`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PayloadRef<'a> {
    /// What the payload is, as the carrier named it (`"song"`, `"row"`).
    pub kind: &'a str,
    /// Which one it is, as the carrier named it (an id).
    pub value: &'a str,
}
impl PayloadRef<'_> {
    /// A system file drag. The window learns the paths only on delivery.
    pub const FILES: &'static str = "files";

    /// Copies a completed system file drop into paths in delivery order.
    ///
    /// Hover, another kind and malformed batches return `None`. On Unix all path bytes
    /// survive, including newlines and invalid UTF-8. Other systems require UTF-8.
    /// Allocates: the returned vector and paths on delivery.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::PayloadRef;
    /// let batch = PayloadRef { kind: PayloadRef::FILES, value: "/a b\0/c\nd" };
    /// assert_eq!(batch.files().unwrap().len(), 2);
    /// ```
    pub fn files(self) -> Option<Vec<std::path::PathBuf>> {
        if self.kind != Self::FILES || self.value.is_empty() { return None; }
        let hex = self.value.starts_with('\0');
        let paths = self.value.strip_prefix('\0').unwrap_or(self.value);
        paths.split('\0').map(|path| {
            if path.is_empty() { return None; }
            if !hex { return Some(std::path::PathBuf::from(path)); }
            if !path.len().is_multiple_of(2) { return None; }
            let mut bytes = Vec::with_capacity(path.len() / 2);
            for pair in path.as_bytes().chunks_exact(2) {
                if !pair.iter().all(u8::is_ascii_hexdigit) { return None; }
                let byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
                if byte == 0 { return None; }
                bytes.push(byte);
            }
            #[cfg(unix)]
            {
                use std::os::unix::ffi::OsStringExt;
                Some(std::ffi::OsString::from_vec(bytes).into())
            }
            #[cfg(not(unix))]
            Some(String::from_utf8(bytes).ok()?.into())
        }).collect()
    }
}
/// What a drag looks like to a drop target, with the payload borrowed as for `PayloadRef`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropRef<'a> {
    /// A payload is held over the target or one of its descendants.
    Hover(PayloadRef<'a>),
    /// The payload was released on the target in this frame.
    Dropped(PayloadRef<'a>),
}

/// Touch gestures a node takes (touch only: a mouse or trackpad never starts one).
///
/// A `Copy` value built from `GestureOpts::DEFAULT` (no gesture) with const builders.
///
/// ```
/// use pxui::{DismissOpts, GestureOpts};
/// const ROW: GestureOpts = GestureOpts::DEFAULT.long_press().row_swipe(72.0).dismiss(DismissOpts::DEFAULT.fraction(0.25));
/// assert_ne!(ROW, GestureOpts::DEFAULT);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GestureOpts {
    long_press: bool,
    row_swipe: Option<f32>,
    edge_back: bool,
    gliding_back: bool,
    refresh: Option<f32>,
    swipe_actions: Option<SwipeActions>,
    dismiss: Option<DismissOpts>,
    touch_drag: bool,
}

impl GestureOpts {
    /// No gesture.
    pub const DEFAULT: GestureOpts = GestureOpts { long_press: false, row_swipe: None, edge_back: false, gliding_back: false, refresh: None, swipe_actions: None, dismiss: None, touch_drag: false };
    /// A delayed highlight after 0.1 s and a long press after 0.5 s, within 10 pt of the touch-down.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::{DismissOpts, GestureOpts, SwipeActions};
    /// let _ = GestureOpts::DEFAULT.long_press();
    /// ```
    pub const fn long_press(self) -> GestureOpts { GestureOpts { long_press: true, ..self } }
    /// A horizontal row swipe revealing actions `width` points wide (8 pt axis lock; vertical goes to scroll).
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::{DismissOpts, GestureOpts, SwipeActions};
    /// let _ = GestureOpts::DEFAULT.row_swipe(72.0);
    /// ```
    pub const fn row_swipe(self, width: f32) -> GestureOpts { GestureOpts { row_swipe: Some(width), ..self } }
    /// An interactive back from the leading 20 pt of the node.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::{DismissOpts, GestureOpts, SwipeActions};
    /// let _ = GestureOpts::DEFAULT.edge_back();
    /// ```
    pub const fn edge_back(self) -> GestureOpts { GestureOpts { edge_back: true, ..self } }
    /// A back gesture in the leading 26 points with a finite, catchable release glide.
    /// The page follows the finger. Release commits if projected progress at 160 ms exceeds one half.
    /// Travel starts at the move that claims the drag. Catching a settle starts at its displayed offset.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// let _ = pxui::GestureOpts::DEFAULT.gliding_back();
    /// ```
    pub const fn gliding_back(self) -> GestureOpts { GestureOpts { edge_back: true, gliding_back: true, ..self } }
    /// Pull to refresh on a scroll node at UIKit's pull distance (60 points).
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::GestureOpts;
    /// let _ = GestureOpts::DEFAULT.pull_to_refresh();
    /// ```
    pub const fn pull_to_refresh(self) -> GestureOpts { GestureOpts { refresh: Some(0.0), ..self } }
    /// Pull to refresh on a scroll node: the pull distance in `points` that fires it.
    /// Allocates: never.
    /// Panics: when `points` is not finite and above 0 (`pull_to_refresh` is the default distance).
    ///
    /// ```
    /// use pxui::GestureOpts;
    /// let _ = GestureOpts::DEFAULT.refresh(48.0);
    /// ```
    pub const fn refresh(self, points: f32) -> GestureOpts {
        assert!(points > 0.0 && points < f32::INFINITY, "pxui: the refresh distance must be finite and above 0");
        GestureOpts { refresh: Some(points), ..self }
    }
    /// A row swipe with actions on both sides and a full swipe (UIKit swipeActions); replaces `row_swipe`.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::{DismissOpts, GestureOpts, SwipeActions};
    /// let _ = GestureOpts::DEFAULT.swipe_actions(SwipeActions::DEFAULT.trailing(80.0));
    /// ```
    pub const fn swipe_actions(self, actions: SwipeActions) -> GestureOpts { GestureOpts { swipe_actions: Some(actions), ..self } }
    /// A vertical drag-to-dismiss for a full-screen player or bottom sheet.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::{DismissOpts, GestureOpts, SwipeActions};
    /// let _ = GestureOpts::DEFAULT.dismiss(DismissOpts::DEFAULT);
    /// ```
    pub const fn dismiss(self, dismiss: DismissOpts) -> GestureOpts { GestureOpts { dismiss: Some(dismiss), ..self } }
    /// Takes the touch at once as a held press and drag (an index strip, a scrubber): reported like a held mouse button, never scrolling an enclosing scroll view.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::{DismissOpts, GestureOpts, SwipeActions};
    /// let _ = GestureOpts::DEFAULT.touch_drag();
    /// ```
    pub const fn touch_drag(self) -> GestureOpts { GestureOpts { touch_drag: true, ..self } }
}
impl Default for GestureOpts {
    fn default() -> GestureOpts { GestureOpts::DEFAULT }
}

/// Row-swipe actions in points; a side left unset has no actions, and leading and trailing follow the layout direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwipeActions {
    leading: Option<f32>,
    trailing: Option<f32>,
    full: Option<f32>,
}

impl SwipeActions {
    /// No actions on either side and no full swipe.
    pub const DEFAULT: SwipeActions = SwipeActions { leading: None, trailing: None, full: None };
    /// Actions `width` points wide on the leading side.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::{DismissOpts, GestureOpts, SwipeActions};
    /// let _ = SwipeActions::DEFAULT.leading(60.0);
    /// ```
    pub const fn leading(self, width: f32) -> SwipeActions { SwipeActions { leading: Some(width), ..self } }
    /// Actions `width` points wide on the trailing side.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::{DismissOpts, GestureOpts, SwipeActions};
    /// let _ = SwipeActions::DEFAULT.trailing(80.0);
    /// ```
    pub const fn trailing(self, width: f32) -> SwipeActions { SwipeActions { trailing: Some(width), ..self } }
    /// The finger travel in points that commits the edge action on release; unset: no full swipe.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::{DismissOpts, GestureOpts, SwipeActions};
    /// let _ = SwipeActions::DEFAULT.full(120.0);
    /// ```
    pub const fn full(self, travel: f32) -> SwipeActions { SwipeActions { full: Some(travel), ..self } }
}
impl Default for SwipeActions {
    fn default() -> SwipeActions { SwipeActions::DEFAULT }
}

/// What the gestures did to a node. The `*_fired`/`long_pressed`/`back_*` bits last one frame; read
/// before layout, scroll-derived `pull` is the previous frame's painted value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GestureState {
    /// contact held past the highlight delay, or a quick tap's one-frame flash
    pub highlighted: bool,
    /// the contact held past 0.5 s without moving (one frame)
    pub long_pressed: bool,
    /// a row swipe is under the finger or settling
    pub swiping: bool,
    /// the row rests open
    pub swipe_open: bool,
    /// the leading side's actions rest open (with `swipe_open`)
    pub swipe_open_leading: bool,
    /// the trailing side's actions rest open (with `swipe_open`)
    pub swipe_open_trailing: bool,
    /// a full swipe committed the leading edge action on release (one frame; the row settles closed)
    pub swipe_commit_leading: bool,
    /// a full swipe committed the trailing edge action on release (one frame; the row settles closed)
    pub swipe_commit_trailing: bool,
    /// signed shift for the swiped row's content: positive reveals the actions on its left, negative on its right (the physical side; leading is left in left-to-right)
    pub swipe: f32,
    /// an edge back is under the finger or settling
    pub back_active: bool,
    /// the back finished committing: pop the screen now (`back` is already 0)
    pub back_committed: bool,
    /// the back was cancelled and sprang back (one frame)
    pub back_cancelled: bool,
    /// back progress 0..1 while the finger drags or the commit/cancel settles
    pub back: f32,
    /// the pull crossed the threshold and was released: start loading, `refreshing` holds until `end_refresh`
    pub refresh_fired: bool,
    /// a pull to refresh is held, from the release until `end_refresh`
    pub refreshing: bool,
    /// points the content is pulled down past the top
    pub pull: f32,
    /// a drag-to-dismiss is under the finger or settling
    pub dismissing: bool,
    /// the release dismissed (this frame): close now; `dismiss` settles to the node height
    pub dismiss_committed: bool,
    /// the release sprang back (this frame)
    pub dismiss_cancelled: bool,
    /// points to translate the node down by (negative while rubber-banding upward)
    pub dismiss: f32,
}

/// The finger and settle state of a gliding edge back or a nominated vertical region.
#[derive(Clone, Copy, Debug, Default)]
pub struct GlideTravel {
    /// A captured contact is directly driving the surface.
    pub held: bool,
    /// The surface is settling to either endpoint and can be caught again.
    pub settling: bool,
    /// The contact lifted on this frame.
    pub released: bool,
    /// A release chose the far endpoint. Check this alongside the release pulse.
    pub release_commits: bool,
    /// The contact was cancelled on this frame.
    pub cancelled: bool,
    /// The surface reached the far endpoint on this frame.
    pub committed: bool,
    /// The surface settled back at its starting endpoint on this frame.
    pub returned: bool,
    /// The surface's signed offset in points, including its settle.
    pub offset: f32,
    /// The latest contact's signed movement from touch-down in points.
    pub displacement: f32,
    /// Signed points per second on release, positive inward for edge back and down for vertical travel.
    pub velocity: f32,
}

/// The finger and settle state returned by vertical travel.
pub type VerticalTravel = GlideTravel;

impl GlideTravel {
    fn from_wire(out: pxui_types::ffi::PxuiVerticalTravelOut) -> Self {
        Self {
            held: out.flags & 1 != 0, settling: out.flags & 2 != 0, released: out.flags & 4 != 0,
            cancelled: out.flags & 8 != 0, committed: out.flags & 16 != 0, returned: out.flags & 32 != 0,
            release_commits: out.flags & 64 != 0,
            offset: out.offset, displacement: out.displacement, velocity: out.velocity,
        }
    }
}

impl Ui {
    /// Replace the scrim and safe-area ground of the next modal or dialog in this build.
    /// A transparent colour omits that surface. None uses the theme scrim or the sheet's own fill.
    /// The ground only applies to bottom and full-screen presentations. Input and focus are unchanged.
    /// Allocates: never.
    /// Panics: outside a build.
    ///
    /// ```
    /// use pxui::{Overlay, Rgba};
    /// pxui::doc::frames(1, &mut |ui| {
    ///     ui.modal_surfaces(Some(Rgba::default()), Some(Rgba::default()));
    ///     ui.modal("player", &Overlay::DEFAULT, |_| {});
    /// });
    /// ```
    #[track_caller]
    pub fn modal_surfaces(&mut self, scrim: Option<pxui_types::geom::Rgba>, ground: Option<pxui_types::geom::Rgba>) {
        let set = u32::from(scrim.is_some()) | (u32::from(ground.is_some()) << 1);
        check(self, unsafe { lib::pxui_ui_modal_surfaces(self.0.as_ptr(), set, scrim.unwrap_or_default(), ground.unwrap_or_default()) });
    }

    /// Gives the next popup, modal, dialog or ordinary menu its own origin and motion.
    /// Menus using MenuContext already specify their own presentation and ignore this setting.
    /// Call immediately before declaring that surface, every build while it is open. The old paper
    /// and ink depart after the declaration stops. If it returns during that time, it resumes from
    /// its current place and speed. The origin rectangle is in window points.
    /// A printed dialog or card can opt in to `plate.instant_scrim()` to show its entire scrim on opening.
    /// A bottom sheet uses `PopupPlate::bottom_sheet()` with `Presentation::Bottom`. The whole sheet slides together.
    /// Allocates: never on a warm frame.
    /// Panics: outside a build or if the library refuses invalid geometry or motion.
    ///
    /// ```
    /// use pxui::{Menu, MenuItem, Point, PopupPlate, Rect};
    /// pxui::doc::frames(2, &mut |ui| {
    ///     ui.popup_plate(&PopupPlate::menu(Rect::new(104.0, 16.0, 26.0, 26.0)));
    ///     ui.menu("actions", Point::new(40.0, 42.0), &[MenuItem::new("Play")], &Menu::DEFAULT);
    /// });
    /// ```
    ///
    /// ```
    /// use pxui::{Overlay, PopupPlate, Presentation};
    /// pxui::doc::frames(2, &mut |ui| {
    ///     ui.popup_plate(&PopupPlate::bottom_sheet());
    ///     assert!(ui.modal("up-next", &Overlay::DEFAULT.present(Presentation::Bottom), |ui| {
    ///         ui.label("Up next", pxui::Label::BODY);
    ///     }).open);
    /// });
    /// ```
    #[inline]
    #[track_caller]
    pub fn popup_plate(&mut self, plate: &crate::PopupPlate) {
        check(self, unsafe { lib::pxui_ui_popup_plate(self.0.as_ptr(), plate) });
    }

    /// Sets the next centered modal's plate and insets the top of its paper during arrival.
    /// The inset is measured in points before scaling. The paper's bottom, the form,
    /// the scrim and the modal's input stay in their usual positions. At rest and with
    /// reduced motion the paper uses its usual bounds. Closing during arrival starts
    /// at the displayed inset and eases it to zero. A menu ignores the inset.
    /// Allocates: never on a warm frame.
    /// Panics: outside a build, for insets outside 0..=65536, or for invalid plate options.
    ///
    /// ```
    /// use pxui::{Overlay, PopupPlate, Rect};
    /// pxui::doc::frames(2, &mut |ui| {
    ///     let trigger = Rect::new(12.0, 16.0, 30.0, 20.0);
    ///     ui.popup_plate_with_paper_inset(&PopupPlate::dialog(trigger), 12.0);
    ///     ui.modal("confirm", &Overlay::DEFAULT, |ui| { ui.label("Confirm", pxui::Label::BODY); });
    /// });
    /// ```
    #[track_caller]
    pub fn popup_plate_with_paper_inset(&mut self, plate: &crate::PopupPlate, top_inset: f32) {
        check(self, unsafe { lib::pxui_ui_popup_plate_with_paper_inset(self.0.as_ptr(), plate, top_inset) });
    }

    /// Gives an ordinary menu a retained paper plate that resizes when its explicit step changes.
    /// Call immediately before the menu on every build. Keep the same menu key and original
    /// trigger rectangle. On a step change, give the pressed row's top in window points. The menu
    /// position and width determine which corner stays fixed. A choice returns its index as usual
    /// and keeps the menu mounted so the app can change step. Stop declaring the menu to close it.
    /// Uses an ordinary printed menu plate. Menus with MenuContext keep their own presentation.
    /// Turning on reduced motion settles any moving paper immediately and fades in its new rows.
    /// Allocates: never on a warm frame.
    /// Identity: step identifies the row set within this menu key, including when stepping back.
    /// Panics: outside a build or if the library refuses invalid geometry or motion.
    ///
    /// ```
    /// use pxui::{Menu, MenuItem, Point, PopupPlate, Rect};
    /// let mut step = 0;
    /// pxui::doc::frames(2, &mut |ui| {
    ///     let trigger = Rect::new(104.0, 16.0, 26.0, 26.0);
    ///     ui.popup_plate_step(&PopupPlate::menu(trigger), step, 55.0);
    ///     let text = if step == 0 { "Add to list" } else { "New list…" };
    ///     ui.menu("actions", Point::new(40.0, 44.0), &[MenuItem::new(text)], &Menu::DEFAULT);
    ///     step = 1;
    /// });
    /// ```
    #[inline]
    #[track_caller]
    pub fn popup_plate_step(&mut self, plate: &crate::PopupPlate, step: u64, pressed_y: f32) {
        check(self, unsafe { lib::pxui_ui_popup_plate_step(self.0.as_ptr(), plate, step, pressed_y) });
    }

    /// Read travel after declaring a region with GestureOpts::gliding_back.
    /// Offset and displacement are logical points, positive inward in either layout direction.
    /// On release, offset and velocity describe the moment of lift. A catch starts a fresh contact.
    /// Allocates: never.
    /// Panics: outside a build or if the region is stale.
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let page = ui.node("page", pxui::Node::row().w_px(120.0).h_px(90.0));
    ///     ui.gesture(&page, &pxui::GestureOpts::DEFAULT.gliding_back());
    ///     assert!(!ui.edge_back_travel(&page).released);
    /// });
    /// ```
    #[inline]
    #[track_caller]
    pub fn edge_back_travel(&mut self, region: &Handle) -> GlideTravel {
        let mut out = pxui_types::ffi::PxuiVerticalTravelOut::default();
        check(self, unsafe { lib::pxui_ui_edge_back_travel(self.0.as_ptr(), region, &mut out) });
        GlideTravel::from_wire(out)
    }

    /// Captures a vertical drag starting inside `region` and settles to an endpoint on release.
    /// Declare the region every build while the surface is being driven, keeping any new modal out
    /// of the touch path until it commits. Negative distance opens upward, positive moves downward.
    /// Distance is in logical points. The projected release must cross `threshold` of the full
    /// distance to commit. A tap stays a tap, and a touch-drag child or excluded subtree keeps its
    /// own contact. Call after any other gesture declaration on this same region.
    /// Allocates: never on a warm frame.
    /// Panics: outside a build, when the handles are stale, distance magnitude falls outside
    /// 1 to 65536 points, or threshold falls outside 0 to 1.
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let bar = ui.node("mini", pxui::Node::row().w_px(100.0).h_px(40.0));
    ///     let lift = ui.vertical_travel(&bar, -180.0, 0.4, None);
    ///     assert!(!lift.held);
    /// });
    /// ```
    #[inline]
    #[track_caller]
    pub fn vertical_travel(&mut self, region: &Handle, distance: f32, threshold: f32, exclude: Option<&Handle>) -> VerticalTravel {
        let mut out = pxui_types::ffi::PxuiVerticalTravelOut::default();
        let exclude = exclude.map_or(core::ptr::null(), |b| b);
        check(self, unsafe { lib::pxui_ui_vertical_travel(self.0.as_ptr(), region, distance, threshold, exclude, &mut out) });
        GlideTravel::from_wire(out)
    }
}

impl Ui {
    fn gesture_call(&mut self, node: &Handle, request: Option<pxui_types::ffi::PxuiGestureIn>, commands: u32) -> GestureState {
        let mut out = pxui_types::ffi::PxuiGestureOut::default();
        let request_ptr = request.as_ref().map_or(core::ptr::null(), |r| r as *const _);
        crate::live(self, unsafe { lib::pxui_ui_gesture(self.0.as_ptr(), node, request_ptr, commands, &mut out) });
        let f = out.flags;
        GestureState {
            highlighted: f & 1 != 0, long_pressed: f & 2 != 0, swiping: f & 4 != 0, swipe_open: f & 8 != 0, swipe: out.swipe,
            back_active: f & 16 != 0, back_committed: f & 32 != 0, back_cancelled: f & 64 != 0, back: out.back,
            refresh_fired: f & 128 != 0, refreshing: f & 256 != 0, pull: out.pull,
            dismissing: false, dismiss_committed: false, dismiss_cancelled: false, dismiss: 0.0,
            swipe_commit_leading: f & 512 != 0, swipe_commit_trailing: f & 1024 != 0, swipe_open_leading: f & 2048 != 0, swipe_open_trailing: f & 4096 != 0,
        }
    }
    /// Takes the touch gestures `opts` on `node` (long press, row swipe, edge back, pull to refresh, swipe actions, drag to dismiss) and returns what they did to it.
    /// Call it every build; what `opts` leaves out is not taken. Gestures are touch only: a mouse or trackpad never starts one. The one-frame bits of `GestureState` (`long_pressed`, `*_committed`, `refresh_fired`, `*_cancelled`) read true only in the frame they happen. A stale handle reads as rest (every field zero or false).
    /// Allocates: never.
    /// Panics: when the library refuses the call (a null `Ui`, or a non-finite width or threshold in `opts`).
    ///
    /// ```
    /// use pxui::{ui::Size, GestureOpts, Node};
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let row = ui.node("row", Node::DEFAULT.h(Size::Px(44.0)));
    ///     let state = ui.gesture(&row, &GestureOpts::DEFAULT.long_press().row_swipe(80.0));
    ///     assert!(!state.long_pressed && !state.swiping);
    /// });
    /// ```
    #[track_caller]
    pub fn gesture(&mut self, node: &Handle, opts: &GestureOpts) -> GestureState {
        let kinds = u32::from(opts.long_press) | u32::from(opts.row_swipe.is_some()) << 1 | u32::from(opts.edge_back) << 2 | u32::from(opts.refresh.is_some()) << 3 | u32::from(opts.touch_drag) << 5 | u32::from(opts.gliding_back) << 6;
        // the C record reads a 0 threshold as the default (UIKit's 60 points)
        let request = pxui_types::ffi::PxuiGestureIn { kinds, reveal: opts.row_swipe.unwrap_or(0.0), threshold: opts.refresh.unwrap_or(0.0), ..Default::default() };
        let state = self.gesture_call(node, Some(request), 0);
        if let Some(a) = opts.swipe_actions {
            let swipe = pxui_types::ffi::PxuiSwipeIn { leading: a.leading.unwrap_or(0.0), trailing: a.trailing.unwrap_or(0.0), full: a.full.unwrap_or(0.0), ..Default::default() };
            crate::live(self, unsafe { lib::pxui_ui_swipe_actions(self.0.as_ptr(), node, &swipe) });
        }
        let Some(d) = opts.dismiss else { return state };
        let (request, mut out) = (pxui_types::ffi::PxuiDismissIn { fraction: d.fraction.unwrap_or(0.0), velocity: d.velocity.unwrap_or(0.0), ..Default::default() }, pxui_types::ffi::PxuiDismissOut::default());
        crate::live(self, unsafe { lib::pxui_ui_dismiss(self.0.as_ptr(), node, &request, &mut out) });
        GestureState { dismissing: out.flags & 8192 != 0, dismiss_committed: out.flags & 16384 != 0, dismiss_cancelled: out.flags & 32768 != 0, dismiss: out.offset, ..state }
    }
    /// Reads `node`'s gesture state without changing which gestures it takes; for code that runs before or apart from the `gesture` call.
    /// A stale handle reads as rest.
    /// Allocates: never.
    /// Panics: when the library refuses the call (a null `Ui`).
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let row = ui.node("row", pxui::Node::DEFAULT);
    ///     assert!(!ui.gesture_state(&row).swipe_open);
    /// });
    /// ```
    #[track_caller]
    pub fn gesture_state(&mut self, node: &Handle) -> GestureState { self.gesture_call(node, None, 0) }
    /// Closes a swiped-open row `node`: the content slides back to rest.
    /// A row that is not open, or a stale handle, does nothing.
    /// Allocates: never.
    /// Panics: when the library refuses the call (a null `Ui`).
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let row = ui.node("row", pxui::Node::DEFAULT);
    ///     ui.close_swipe(&row);
    /// });
    /// ```
    #[track_caller]
    pub fn close_swipe(&mut self, node: &Handle) { self.gesture_call(node, None, 1); }
    /// Ends a held pull to refresh on the scroll node `node`: `refreshing` drops and the content returns to the top.
    /// Call it when the load that `refresh_fired` started has finished. A node that is not refreshing, or a stale handle, does nothing.
    /// Allocates: never.
    /// Panics: when the library refuses the call (a null `Ui`).
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let list = ui.node("list", pxui::Node::DEFAULT);
    ///     ui.end_refresh(&list);
    /// });
    /// ```
    #[track_caller]
    pub fn end_refresh(&mut self, node: &Handle) { self.gesture_call(node, None, 2); }
}

impl Ui {
    /// Sets the box’s position in logical points.
    ///
    /// Allocates: never.
    /// Panics: when the library refuses the call.
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| { let b = ui.node("sample", pxui::Node::DEFAULT.w_px(20.0).h_px(20.0)); ui.set_at(&b, (10.0, 20.0)); });
    /// ```
    #[inline] #[track_caller] pub fn set_at(&mut self, b: &Handle, at: (f32, f32)) { check(self, unsafe { lib::pxui_ui_set_at(self.0.as_ptr(), b, at.0, at.1) }) }
    /// Between builds, gives `b` the look `value` and repaints only its instances; true when the change is applied or held for the next paint, false for a stale handle or when it must wait for the next frame.
    ///
    /// Inside a build the look is recorded and the frame paints it; the owner's next declaration of the node wins over a patch.
    /// Allocates: never when the node's instance count is unchanged; the draw layer may grow when it changes.
    /// Panics: when the library refuses the call (a null `Ui` or a look with a non-finite number).
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let b = ui.node("n", pxui::Node::DEFAULT);
    ///     assert!(ui.patch_look(&b, &pxui::ui::Look::NONE));
    /// });
    /// ```
    #[track_caller]
    pub fn patch_look(&mut self, b: &Handle, value: &Look) -> bool {
        let mut out = 0;
        let rc = unsafe { lib::pxui_ui_patch_look(self.0.as_ptr(), b, &look(*value), &mut out) };
        crate::live(self, rc) && out != 0
    }
    /// Between builds, moves and resizes `b`'s look and text to `value`, a rectangle in the space `local_rect` reports; true as for `patch_look`.
    ///
    /// Children, canvases and the hit area stay where the last frame put them until the next frame.
    /// Allocates: as `patch_look`.
    /// Panics: when the library refuses the call (a null `Ui` or a non-finite rectangle).
    ///
    /// ```
    /// use pxui::ui::Rect;
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let b = ui.node("n", pxui::Node::DEFAULT);
    ///     assert!(ui.patch_rect(&b, Rect::new(0.0, 0.0, 10.0, 10.0)));
    /// });
    /// ```
    #[inline]
    #[track_caller]
    pub fn patch_rect(&mut self, b: &Handle, value: Rect) -> bool {
        let mut out = 0;
        let rc = unsafe { lib::pxui_ui_patch_rect(self.0.as_ptr(), b, value, &mut out) };
        crate::live(self, rc) && out != 0
    }
    /// Between builds, gives `b` the mark `value` (a chevron's direction, a line's rising edge) and repaints it; true as for `patch_look`.
    /// Allocates: as `patch_look`.
    /// Panics: when the library refuses the call (a null `Ui` or a non-finite line width).
    ///
    /// ```
    /// use pxui::ui::{Dir, Mark};
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let b = ui.node("n", pxui::Node::DEFAULT);
    ///     assert!(ui.patch_mark(&b, Mark::Chevron(Dir::Down)));
    /// });
    /// ```
    #[track_caller]
    pub fn patch_mark(&mut self, b: &Handle, value: Mark) -> bool {
        let mut out = 0;
        let rc = unsafe { lib::pxui_ui_patch_mark(self.0.as_ptr(), b, &mark(value), &mut out) };
        crate::live(self, rc) && out != 0
    }
    /// Returns the node's local layout rectangle before its retained view transform.
    /// The result uses the same coordinates as [Ui::patch_rect]. [Ui::rect] reports its surface rectangle. A stale handle is empty.
    /// Allocates: never.
    /// Panics: when the library refuses the call (a null `Ui`).
    ///
    /// ```
    /// let mut b = None;
    /// let ui = pxui::doc::frames(2, &mut |ui| b = Some(ui.node("n", pxui::Node::DEFAULT.w(pxui::ui::Size::Px(30.0)).h(pxui::ui::Size::Px(10.0)))));
    /// let r = ui.local_rect(&b.unwrap());
    /// assert_eq!((r.w, r.h), (30.0, 10.0));
    /// ```
    #[inline]
    #[track_caller]
    pub fn local_rect(&self, b: &Handle) -> Rect {
        let mut out = Rect::default();
        let rc = unsafe { lib::pxui_ui_local_rect(self.0.as_ptr(), b, &mut out) };
        if !crate::live(self, rc) { return Rect::default(); }
        out
    }
    /// The cumulative number of text layouts the cache had to compute, for warm-up checks; an unchanged layout does not advance it.
    /// Read between frames. It counts layout work, not native allocations or glyph rasterization.
    /// Allocates: never.
    /// Panics: when the library refuses the call (a null `Ui`).
    ///
    /// ```
    /// let mut ui = pxui::doc::frames(1, &mut |ui| { ui.label("warm", pxui::Label::DEFAULT); });
    /// let warm = ui.text_layout_count();
    /// pxui::testing::frame(&mut ui, &[], &mut |ui| { ui.label("warm", pxui::Label::DEFAULT); });
    /// assert_eq!(ui.text_layout_count(), warm);
    /// ```
    #[track_caller]
    pub fn text_layout_count(&self) -> u64 {
        let d = self.diagnostics("");
        if d.has_text_layouts == 1 { d.text_layouts } else { check(self, pxui_types::PXUI_ERR_STATE); 0 }
    }
    /// Scrolls the list `list` by the least amount that shows item (or grid cell) `index`.
    /// A request made in the build updates the visible rows before the frame is returned. Unvisited measured rows use the list's
    /// estimates and settle once measured. A stale handle or an index out of range does nothing.
    /// Allocates: never.
    /// Panics: when the library refuses the call (a null `Ui`).
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let b = ui.node("n", pxui::Node::DEFAULT);
    ///     ui.reveal(&b, 7); // not a list: nothing to scroll
    /// });
    /// ```
    #[track_caller]
    pub fn reveal(&mut self, list: &Handle, index: usize) {
        crate::live(self, unsafe { lib::pxui_ui_reveal(self.0.as_ptr(), list, index) });
    }
    /// Scrolls a view the least amount needed to show a descendant's layout bounds.
    /// Both handles must be declared in this build. The last request for a view takes effect after layout,
    /// before the frame is returned. A missing or unrelated node does nothing. Only the given view scrolls.
    /// Allocates: when growing the retained buffer beyond four views with reveal requests in one build.
    /// Panics: when the library refuses the call.
    ///
    /// ```
    /// use pxui::{Label, Node};
    /// let mut heading = None;
    /// let ui = pxui::doc::frames(1, &mut |ui| {
    ///     let view = ui.scroll_view("settings", Node::column().h_px(40.0), |ui| {
    ///         ui.node("space", Node::DEFAULT.h_px(80.0));
    ///         heading = Some(ui.label("Sharing", Label::BODY));
    ///     });
    ///     ui.reveal_descendant(&view, &heading.unwrap());
    /// });
    /// assert!(ui.rect(&heading.unwrap()).y < 40.0);
    /// ```
    #[track_caller]
    pub fn reveal_descendant(&mut self, scroll: &Handle, child: &Handle) {
        crate::live(self, unsafe { lib::pxui_ui_reveal_descendant(self.0.as_ptr(), scroll, child) });
    }
    /// Keeps the first visible row and the offset within it when a measured list prepends rows.
    /// Call once with the preceding frame's list handle before building the list with its new rows.
    /// The next measured build shifts the cached heights by `count`, keeping the old rows in their order.
    /// New rows use estimates until measured. The offset is clamped to the new scrollable extent.
    /// A zero count, stale handle or fixed list does nothing. User scrolling in the same frame takes priority.
    /// Allocates: never for the request. The measured list's caches can grow with the row count.
    /// Panics: when the library refuses the call, including a count over one million.
    ///
    /// ```
    /// use std::cell::Cell;
    /// use pxui::Node;
    /// use pxui::ui::{SectionList, SectionPart};
    /// let first = Cell::new(2);
    /// let list = Cell::new(None);
    /// let build = &mut |ui: &mut pxui::Ui| {
    ///     let rows = SectionList::new(50 - first.get()).row_h(24.0).measured();
    ///     list.set(Some(ui.section_list("log", &rows, &|i| (i + first.get()) as i64,
    ///         &mut |ui, part, _| if let SectionPart::Row(_) = part { ui.node("line", Node::DEFAULT.h_px(24.0)); }).handle));
    /// };
    /// let mut ui = pxui::doc::frames(2, build);
    /// ui.set_scroll_offset(&list.get().unwrap(), 10.0);
    /// pxui::testing::frame(&mut ui, &[], build);
    /// ui.keep_scroll_on_prepend(&list.get().unwrap(), 2);
    /// first.set(0);
    /// pxui::testing::frame(&mut ui, &[], build);
    /// assert_eq!(ui.scroll(&list.get().unwrap()).settled, 58.0);
    /// ```
    #[track_caller]
    pub fn keep_scroll_on_prepend(&mut self, list: &Handle, count: usize) {
        crate::live(self, unsafe { lib::pxui_ui_keep_scroll_on_prepend(self.0.as_ptr(), list, count) });
    }
    /// The scroll offset of `b` in points: where it has settled and where it is painted now.
    /// Allocates: never.
    /// Panics: when the library refuses the call (a null `Ui` or a stale handle).
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let b = ui.scroll_view("s", pxui::Node::DEFAULT.w_px(100.0).h_px(100.0), |_| {});
    ///     assert_eq!(ui.scroll(&b), pxui::ui::Scroll { settled: 0.0, painted: 0.0 });
    /// });
    /// ```
    #[inline]
    #[track_caller]
    pub fn scroll(&self, b: &Handle) -> Scroll {
        let (mut settled, mut painted) = (0.0, 0.0);
        check(self, unsafe { lib::pxui_ui_scroll_offset(self.0.as_ptr(), b, 0, &mut settled) });
        check(self, unsafe { lib::pxui_ui_scroll_offset(self.0.as_ptr(), b, 1, &mut painted) });
        Scroll { settled, painted }
    }
    /// Sets the settled vertical scroll offset in logical points.
    ///
    /// Between frames, changing the position invalidates the box's retained view for the next frame.
    /// If this changes the position after a virtual list has built its rows, the current frame rebuilds them before drawing.
    /// Allocates: never.
    /// Panics: when the library refuses the call.
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| { let b = ui.scroll_view("items", pxui::Node::DEFAULT.h_px(40.0), |_| {}); ui.set_scroll_offset(&b, 0.0); });
    /// ```
    #[inline] #[track_caller] pub fn set_scroll_offset(&mut self, b: &Handle, value: f32) { check(self, unsafe { lib::pxui_ui_set_scroll_offset(self.0.as_ptr(), b, value) }) }
    /// The horizontal scroll offset of `b` in points: where it has settled and where it is painted now.
    ///
    /// Zero for a box that does not scroll sideways (a section list can with `SectionList::content_w_px`).
    /// Allocates: never.
    /// Panics: when the library refuses the call (a null `Ui` or a stale handle).
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let b = ui.scroll_view("s", pxui::Node::DEFAULT.w_px(100.0).h_px(100.0), |_| {});
    ///     assert_eq!(ui.scroll_x(&b), pxui::ui::Scroll { settled: 0.0, painted: 0.0 });
    /// });
    /// ```
    #[inline]
    #[track_caller]
    pub fn scroll_x(&self, b: &Handle) -> Scroll {
        let (mut settled, mut painted) = (0.0, 0.0);
        check(self, unsafe {
            lib::pxui_ui_scroll_offset_x(self.0.as_ptr(), b, 0, &mut settled)
        });
        check(self, unsafe {
            lib::pxui_ui_scroll_offset_x(self.0.as_ptr(), b, 1, &mut painted)
        });
        Scroll { settled, painted }
    }
    /// Sets the settled horizontal scroll offset in logical points.
    ///
    /// The layout bounds it to the content, as it does the vertical one; between frames, a changed offset asks for a frame.
    /// Allocates: never.
    /// Panics: when the library refuses the call.
    ///
    /// ```
    /// let mut ui = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    /// let mut view = None;
    /// for _ in 0..2 {
    ///     ui.frame(&pxui::FrameIn::default(), &mut |ui| {
    ///         let b = ui.scroll_view("wide", pxui::Node::DEFAULT.w_px(100.0).h_px(40.0), |ui| { ui.node("sheet", pxui::Node::DEFAULT.w_px(500.0).h_px(20.0)); });
    ///         if view.is_none() { ui.set_scroll_offset_x(&b, 120.0); }
    ///         view = Some(b);
    ///     }).unwrap();
    /// }
    /// assert_eq!(ui.scroll_x(&view.unwrap()).settled, 120.0);
    /// ```
    #[inline]
    #[track_caller]
    pub fn set_scroll_offset_x(&mut self, b: &Handle, value: f32) {
        check(self, unsafe {
            lib::pxui_ui_set_scroll_offset_x(self.0.as_ptr(), b, value)
        })
    }
    /// The text kept in the box's slot, or none when it holds none; borrowed from the library, valid until the
    /// next call on `ui`.
    ///
    /// The text counterpart of `state`: a handle of a node that has gone reads none (no panic).
    /// Allocates: nothing in the wrapper.
    /// Panics: when the `Ui` has failed, like every `Ui` call.
    ///
    /// ```
    /// let mut ui = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    /// ui.frame(&pxui::FrameIn::default(), &mut |ui| {
    ///     let b = ui.node("n", pxui::Node::DEFAULT);
    ///     assert_eq!(ui.text_state(&b), None);
    ///     ui.set_text_state(&b, Some("kept".into()));
    ///     assert_eq!(ui.text_state(&b), Some("kept"));
    /// }).unwrap();
    /// ```
    #[track_caller]
    pub fn text_state(&self, b: &Handle) -> Option<&str> {
        let (mut present, mut out) = (0, Str::default());
        if !crate::live(self, unsafe { lib::pxui_ui_text_state(self.0.as_ptr(), b, &mut present, &mut out) }) { return None; }
        (present != 0).then(|| crate::lent_str(out))
    }
    /// Keeps `value` in `b`'s text slot (`None` clears it); it lives as long as the node and shows through `text_state`.
    /// Allocates: the library copies `value` into the slot when it is longer than what the slot held.
    /// A handle of a node that has gone stores nothing (no panic), as `set_state`.
    /// Panics: when the library refuses the call (text over the limit).
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let b = ui.node("n", pxui::Node::DEFAULT);
    ///     ui.set_text_state(&b, Some("draft"));
    ///     assert_eq!(ui.text_state(&b), Some("draft"));
    ///     ui.set_text_state(&b, None);
    ///     assert_eq!(ui.text_state(&b), None);
    /// });
    /// ```
    #[track_caller]
    pub fn set_text_state(&mut self, b: &Handle, value: Option<&str>) {
        let text = value.unwrap_or("");
        let _ = crate::live(self, unsafe { lib::pxui_ui_set_text_state(self.0.as_ptr(), b, value.is_some() as u8, as_text(text)) });
    }
    /// The text kept in `b`'s slot number `index`, replaced by `text` when it differs: stable text for paint callbacks without a per-frame `String`.
    ///
    /// Borrowed from the library until the next call on this box or the next frame. The slots follow the node and go with it.
    /// Allocates: when `text` differs from the kept text (a new string); never for an unchanged one.
    /// Panics: when the library refuses the call (a stale handle or text over the limit). Display text past 64 KiB is clipped at a character boundary, never refused.
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let b = ui.node("n", pxui::Node::DEFAULT);
    ///     assert_eq!(ui.cached_label(&b, 0, "12 songs"), "12 songs");
    /// });
    /// ```
    #[track_caller]
    pub fn cached_label(&mut self, b: &Handle, index: usize, text: &str) -> &str {
        let mut out = Str::default();
        check(self, unsafe { lib::pxui_ui_cached_label(self.0.as_ptr(), b, index as u64, as_str(text), &mut out) });
        if out.len == 0 { return ""; }
        unsafe { core::str::from_utf8_unchecked(core::slice::from_raw_parts(out.ptr, out.len)) }
    }
    /// Sets the stacking order of a floating box.
    ///
    /// Allocates: never.
    /// Panics: when the library refuses the call.
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| { let b = ui.node("sample", pxui::Node::DEFAULT.w_px(20.0).h_px(20.0)); ui.to_front(1, &b); });
    /// ```
    #[inline] #[track_caller] pub fn to_front(&mut self, order: i64, b: &Handle) { check(self, unsafe { lib::pxui_ui_to_front(self.0.as_ptr(), order, b) }) }

    /// The payload a drag or key carry is holding, borrowed from the library until the next mutable call on the `Ui`, or `None` when nothing is carried.
    /// Allocates: never.
    /// Panics: when the library refuses the call (a null `Ui`).
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     assert!(ui.carrying().is_none());
    ///     ui.carry(None, "song", "42");
    ///     let held = ui.carrying().unwrap();
    ///     assert_eq!((held.kind, held.value), ("song", "42"));
    /// });
    /// ```
    #[track_caller]
    pub fn carrying(&self) -> Option<PayloadRef<'_>> {
        let (mut present, mut kind, mut value) = (0, Str::default(), Str::default());
        check(self, unsafe { lib::pxui_ui_carrying(self.0.as_ptr(), &mut present, &mut kind, &mut value) });
        (present != 0).then(|| PayloadRef { kind: crate::lent_str(kind), value: crate::lent_str(value) })
    }
    /// Holds a payload of `kind` and `value` for a drag or a key-driven move; drop targets read it with `drop_target` and everyone with `carrying`.
    /// With `from` (the box that owns the pressed left button) the payload is held once the pointer has moved 4 points from the press, so a widget calls it every frame while pressed. With `None` (a key) it is held at once, with no capture, and `cancel_carry` ends it. A new payload replaces the one held.
    /// Allocates: copies `kind` and `value` into storage the `Ui` reuses between carries; allocates only when a string outgrows it.
    /// Panics: when the library refuses the call (a stale `from`, or text over the limit). A key or identity label over 256 bytes panics (a programmer error). Display text past 64 KiB is clipped at a character boundary, never refused.
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     ui.carry(None, "row", "7");
    ///     assert!(ui.carrying().is_some());
    ///     ui.cancel_carry();
    ///     assert!(ui.carrying().is_none());
    /// });
    /// ```
    #[track_caller]
    pub fn carry(&mut self, from: Option<&Handle>, kind: &str, value: &str) {
        let raw = from.map_or(core::ptr::null(), |b| b as *const Handle);
        check(self, unsafe { lib::pxui_ui_carry(self.0.as_ptr(), from.is_some() as u8, raw, as_str(kind), as_str(value)) })
    }
    /// Moves an active pointer carry's capture to `to`, a live hit ancestor of the box that started it, so a virtualized source row can scroll away without ending the drag.
    /// Scroll containers follow the pointer at their edges. Removing `to`, losing the capture or cancelling still ends the carry. False for a key carry, a stale or unrelated `to`, or no pointer carry.
    /// Allocates: never.
    /// Panics: when the library refuses the call (a null `Ui`).
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let list = ui.node("list", pxui::Node::DEFAULT);
    ///     assert!(!ui.transfer_carry(&list)); // nothing is being carried
    /// });
    /// ```
    #[track_caller]
    pub fn transfer_carry(&mut self, to: &Handle) -> bool {
        let mut out = 0;
        check(self, unsafe { lib::pxui_ui_transfer_carry(self.0.as_ptr(), to, &mut out) });
        out != 0
    }
    /// Ends a held carry: `carrying` reads `None` from now on and the drop targets see no hover. The frame's Escape press that
    /// cancels a carry is the carry's: `key_pressed` no longer reports it (a focused list does not also clear its selection).
    /// Allocates: never.
    /// Panics: when the library refuses the call (a null `Ui`).
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     ui.carry(None, "row", "7");
    ///     ui.cancel_carry();
    ///     assert!(ui.carrying().is_none());
    /// });
    /// ```
    #[inline] #[track_caller] pub fn cancel_carry(&mut self) { check(self, unsafe { lib::pxui_ui_cancel_carry(self.0.as_ptr()) }) }
    /// What a drag looks like to the drop target `b`: `Hover` while a payload is held over it or one of its descendants, `Dropped` in the frame the payload was released there, `None` otherwise.
    /// Ask on every build, including before a drag. A plain node takes file drops without taking mouse presses.
    /// For system files, match `PayloadRef::FILES`, then read `payload.files()` on delivery. A claimed drop
    /// is omitted from `routed_input`. A cancelled drag or failed transfer delivers nothing.
    /// A drop stays readable by the target and its ancestors for the whole frame it happened in; the payload is borrowed from the library until the next mutable call on the `Ui`, so no string is copied.
    /// Allocates: never.
    /// Panics: when the library refuses the call (a null `Ui`).
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let slot = ui.node("slot", pxui::Node::DEFAULT);
    ///     assert!(ui.drop_target(&slot).is_none());
    /// });
    /// ```
    #[track_caller]
    pub fn drop_target(&mut self, b: &Handle) -> Option<DropRef<'_>> {
        let (mut tag, mut kind, mut value) = (0, Str::default(), Str::default());
        check(self, unsafe { lib::pxui_ui_drop_target(self.0.as_ptr(), b, &mut tag, &mut kind, &mut value) });
        let payload = || PayloadRef { kind: crate::lent_str(kind), value: crate::lent_str(value) };
        match tag { 1 => Some(DropRef::Hover(payload())), 2 => Some(DropRef::Dropped(payload())), _ => None }
    }
    /// Where the right button was released in `b` or a descendant this frame, in window points, or `None`.
    /// Reads through the shared capture, so a press that began in `b` and was released over it counts. It reports the release, not the press; `context_clicked` also checks that the pointer did not travel between them.
    /// Allocates: never.
    /// A returned point claims the gesture, so PXUI does not also open its default editor menu.
    /// Panics: when the library refuses the call (a null `Ui`).
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let b = ui.node("b", pxui::Node::DEFAULT);
    ///     assert_eq!(ui.context_at(&b), None);
    /// });
    /// ```
    #[track_caller]
    pub fn context_at(&mut self, b: &Handle) -> Option<Point> {
        let (mut present, mut out) = (0, Point::default());
        check(self, unsafe { lib::pxui_ui_context_at(self.0.as_ptr(), b, &mut present, &mut out) });
        (present != 0).then_some(out)
    }
    /// Reports whether the node owns hover for this frame.
    ///
    /// Pass within to include descendants in the shared hit tree. Otherwise only the pointer's topmost node counts.
    /// Allocates: never once the hover chain is warm.
    /// Panics: when the library refuses the query.
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let node = ui.node("target", pxui::Node::DEFAULT);
    ///     assert!(!ui.hovered(&node, false));
    /// });
    /// ```
    #[inline]
    #[track_caller]
    pub fn hovered(&self, b: &Handle, within: bool) -> bool {
        let mut out = 0;
        check(self, unsafe { lib::pxui_ui_hovered(self.0.as_ptr(), b, within as u8, &mut out) });
        out != 0
    }
    /// The key codes held at the box's captured press, retained through release; borrowed from the
    /// library, valid until the next call on `ui`.
    ///
    /// Allocates: nothing.
    /// Panics: when the `Ui` has failed, like every `Ui` call.
    ///
    /// ```
    /// let mut ui = pxui::Ui::new(&pxui::UiDesc::DEFAULT).unwrap();
    /// ui.frame(&pxui::FrameIn::default(), &mut |ui| {
    ///     let b = ui.node("n", pxui::Node::DEFAULT);
    ///     assert!(ui.press_keys(&b).is_empty());
    /// }).unwrap();
    /// ```
    #[track_caller]
    pub fn press_keys(&self, b: &Handle) -> &[u32] {
        let (mut ptr, mut len) = (core::ptr::null(), 0);
        check(self, unsafe { lib::pxui_ui_press_keys(self.0.as_ptr(), b, &mut ptr, &mut len) });
        if len == 0 || ptr.is_null() { &[] } else { unsafe { core::slice::from_raw_parts(ptr, len) } }
    }
    /// Finds the innermost candidate root hit at the given surface point.
    ///
    /// Uses the previous frame's hit tree. The root may be the top hit or one of its ancestors; of several matching candidates the one
    /// nearest the top hit wins, whatever order `roots` lists them in. Returns the matching candidate as the caller wrote it.
    /// Allocates: never; candidates resolve into fixed storage.
    /// Identity: Authored labels and ids resolve under the active scope seed during a build and under the root seed outside one.
    /// `Key::Resolved` passes an existing box key unchanged and is never hashed again.
    /// Panics: more than 65,536 candidates, a non-finite point, or when the library refuses the query.
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     assert!(ui.root_at(pxui::Point { x: 5.0, y: 5.0 }, &[pxui::Key::Label("pane")]).is_none());
    /// });
    /// ```
    #[track_caller]
    pub fn root_at(&self, point: Point, roots: &[crate::Key]) -> Option<crate::Key> {
        assert!(roots.len() <= 1 << 16, "pxui: root_at takes at most 65,536 candidates");
        let seed = self.lookup_seed();
        let query = |keys: &[i64]| {
            let (mut present, mut out) = (0, 0);
            check(self, unsafe { lib::pxui_ui_root_at(self.0.as_ptr(), point.x, point.y, Slice { ptr: keys.as_ptr(), len: keys.len() }, &mut present, &mut out) });
            (present != 0).then_some(out)
        };
        // candidates resolve 32 at a time into the stack; a chunk's winner and the best so far meet in one more query, which keeps
        // the innermost of the two
        let mut best: Option<(i64, crate::Key)> = None;
        let mut keys = [0i64; 32];
        for chunk in roots.chunks(32) {
            for (slot, key) in keys.iter_mut().zip(chunk) { *slot = self.resolve_under(seed, *key); }
            let Some(hit) = query(&keys[..chunk.len()]) else { continue };
            let found = chunk[keys[..chunk.len()].iter().position(|k| *k == hit).unwrap_or(0)];
            best = match best {
                Some((key, root)) if query(&[key, hit]) == Some(key) => Some((key, root)),
                _ => Some((hit, found)),
            };
        }
        best.map(|(_, root)| root)
    }
    /// The last of `roots` that a pointer press among `events` landed on or under, by the previous frame's hit tree; `None` when no press hit one.
    /// Window points; call it before the frame that takes `events` replaces the tree, to see which panel a press belongs to.
    /// Allocates: never.
    /// Identity: keys resolve as in [Ui::root_at].
    /// Panics: when the library refuses the call (a null `Ui`).
    ///
    /// ```
    /// use pxui::{ui::Size, Event, Node};
    /// let mut key = 0;
    /// let ui = pxui::doc::frames(2, &mut |ui| key = ui.node("n", Node::DEFAULT.flags(pxui::ui::Flags::CLICKABLE).w(Size::Px(50.0)).h(Size::Px(50.0))).box_key);
    /// let press = |x| [Event::pointer(Event::POINTER_PRESSED, 0, x, 10.0)];
    /// let key = pxui::Key::Resolved(key);
    /// assert_eq!(ui.last_press_within(&press(10.0), &[key]), Some(key));
    /// assert_eq!(ui.last_press_within(&press(200.0), &[key]), None);
    /// ```
    #[track_caller]
    pub fn last_press_within(&self, events: &[pxui_types::Event], roots: &[crate::Key]) -> Option<crate::Key> {
        let mut last = None;
        for event in events.iter().filter(|event| event.kind == pxui_types::Event::POINTER_PRESSED) {
            if let Some(root) = self.root_at(Point { x: event.x as f32, y: event.y as f32 }, roots) { last = Some(root); }
        }
        last
    }
    /// Paints a retained view without its input or accessibility nodes.
    /// Call in a build. A handle from this build makes the view inert. A handle from a previous
    /// build declares the still-cached view again under the same parent without running its body.
    /// A discarded or invalidated view returns None. A normal view declaration restores input.
    /// Allocates: never on a warm frame.
    /// Panics: outside a build or when the handle is from another UI.
    ///
    /// ```
    /// let mut kept = None;
    /// pxui::doc::frames(2, &mut |ui| {
    ///     if let Some(handle) = kept {
    ///         ui.paint_only_view(&handle);
    ///     } else {
    ///         kept = Some(ui.view_of("old page", &0, |ui| { ui.label("Songs", pxui::Label::BODY); }));
    ///     }
    /// });
    /// ```
    #[inline]
    #[track_caller]
    pub fn paint_only_view(&mut self, b: &Handle) -> Option<Handle> {
        let mut out = Handle::default();
        check(self, unsafe { lib::pxui_ui_paint_only_view(self.0.as_ptr(), b, &mut out) });
        (out.box_key != 0).then_some(out)
    }

    /// Sets the view `b`'s table entry to `view`: the fields it sets take effect, the ones it leaves unset keep the entry's current value.
    /// One table entry, no rebuild; unchanged values change nothing, and a scale of 1 leaves every point exact.
    /// Every field is checked before any is applied, so a refused call changes nothing.
    /// Allocates: never.
    /// Panics: when an offset, scale or matrix is not finite, opacity is outside 0 to 1, a clip is invalid, blur or saturation is not finite and nonnegative, or the library refuses the handle.
    ///
    /// ```
    /// use pxui::ui::ViewTransform;
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let mut v = None;
    ///     ui.column(pxui::Node::column().w_px(40.0).h_px(40.0), |ui| v = Some(ui.view_of("v", &1, |_| {})));
    ///     let v = v.unwrap();
    ///     ui.set_view(&v, &ViewTransform::DEFAULT.offset(4.0, 0.0).opacity(0.5).about(1.5, [1.0, 0.0, 0.0, 1.0], (20.0, 20.0)));
    /// });
    /// ```
    #[inline]
    #[track_caller]
    pub fn set_view(&mut self, b: &Handle, view: &ViewTransform) {
        let finite = |values: &[f32]| values.iter().all(|v| v.is_finite());
        assert!(view.offset.is_none_or(|(x, y)| finite(&[x, y])), "pxui: the view offset must be finite");
        assert!(view.opacity.is_none_or(|o| (0.0..=1.0).contains(&o)), "pxui: the view opacity must be in 0 to 1");
        assert!(view.scale.is_none_or(|s| finite(&[s])), "pxui: the view scale must be finite");
        assert!(view.about.is_none_or(|a| finite(&[a.scale, a.matrix[0], a.matrix[1], a.matrix[2], a.matrix[3], a.pivot.0, a.pivot.1])), "pxui: the view transform must be finite");
        let ui = self.0.as_ptr();
        if let Some((dx, dy)) = view.offset { check(self, unsafe { lib::pxui_ui_view_offset(ui, b, dx, dy) }) }
        if let Some(opacity) = view.opacity { check(self, unsafe { lib::pxui_ui_view_opacity(ui, b, opacity) }) }
        if let Some(scale) = view.scale { check(self, unsafe { lib::pxui_ui_view_scale(ui, b, scale) }) }
        if let Some(about) = view.about { check(self, unsafe { lib::pxui_ui_view_transform_about(ui, b, about.scale, about.matrix.as_ptr(), about.pivot.0, about.pivot.1) }) }
        if let Some(clip) = view.clip { check(self, unsafe { lib::pxui_ui_view_clip(ui, b, clip.as_ref().map_or(core::ptr::null(), |r| r)) }) }
        if let Some(blur) = view.blur { check(self, unsafe { lib::pxui_ui_view_backdrop_blur(ui, b, blur) }) }
        if let Some(saturation) = view.saturation { check(self, unsafe { lib::pxui_ui_view_backdrop_saturation(ui, b, saturation) }) }
    }
    /// Edits what a widget finishes of a node it declared this frame: `edit` gets the node's look, mark and inset, and what it leaves there is written back.
    /// To read a field out, assign it to a local inside `edit`.
    /// `edit` must not call the `Ui`. For a stale handle the library refuses.
    /// Allocates: never.
    /// Panics: when the library refuses the call (a stale handle, or a look or inset with a non-finite number).
    ///
    /// ```
    /// use pxui::ui::Mark;
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let b = ui.node("n", pxui::Node::DEFAULT);
    ///     let mut had_mark = true;
    ///     ui.node_mut(&b, &mut |fields| { had_mark = fields.mark != Mark::None; fields.mark = Mark::None; });
    ///     assert!(!had_mark);
    /// });
    /// ```
    #[track_caller]
    pub fn node_mut(&mut self, b: &Handle, edit: &mut dyn FnMut(&mut NodeFields)) {
        let mut raw = pxui_types::ffi::PxuiNodeFields { size: core::mem::size_of::<pxui_types::ffi::PxuiNodeFields>() as u32, reserved: 0, look: Default::default(), mark: Default::default(), inset: Default::default() };
        check(self, unsafe { lib::pxui_ui_node_fields(self.0.as_ptr(), b, &mut raw) });
        let direction = |d: u32| match d { 0 => Dir::Down, 1 => Dir::Up, 2 => Dir::Left, _ => Dir::Right };
        let mut fields = NodeFields {
            look: raw.look.into(), inset: raw.inset,
            mark: match raw.mark.kind { 1 => Mark::Chevron(direction(raw.mark.direction)), 2 => Mark::Line { width: raw.mark.width, rising: raw.mark.rising != 0 }, _ => Mark::None },
        };
        edit(&mut fields);
        raw.look = fields.look.into();
        raw.mark = mark(fields.mark);
        raw.inset = fields.inset;
        check(self, unsafe { lib::pxui_ui_set_node_fields(self.0.as_ptr(), b, &raw) });
    }
    /// The node `b` as the engine holds it this frame: change its layout fields and give it back to `set_node_layout`.
    /// Allocates: never.
    /// Panics: when the library refuses the call (a stale handle or outside a frame).
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let b = ui.node("n", pxui::Node::DEFAULT.w(pxui::ui::Size::Px(5.0)));
    ///     assert!(matches!(ui.node_layout(&b).w, pxui::ui::Size::Px(5.0)));
    /// });
    /// ```
    #[track_caller]
    pub fn node_layout(&self, b: &Handle) -> pxui_types::Node {
        let mut out = pxui_types::Node::DEFAULT;
        check(self, unsafe { lib::pxui_ui_node_layout(self.0.as_ptr(), b, &mut out) });
        out
    }
    /// Sets the layout of a node its widget declared this frame, as a body sizes the node it was given.
    ///
    /// Only `node`'s axis, justify, align, wrap, size, minimum and maximum, grow, shrink, aspect, padding, margin, gaps, own alignment and offset are taken,
    /// and its transition when it has one (the node's own, as `Node::transition` declares it, so a body fades the node it was given; U2b.4.5); its
    /// other fields are ignored (behaviour keeps the flags and role, the look is `node_mut`'s).
    /// Allocates: never.
    /// Panics: when the library refuses the call (a stale handle, or a layout field that is not finite).
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let b = ui.node("n", pxui::Node::DEFAULT);
    ///     let wide = ui.node_layout(&b).w(pxui::ui::Size::Px(80.0));
    ///     ui.set_node_layout(&b, &wide);
    ///     assert!(matches!(ui.node_layout(&b).w, pxui::ui::Size::Px(80.0)));
    /// });
    /// ```
    #[track_caller]
    pub fn set_node_layout(&mut self, b: &Handle, node: &pxui_types::Node) {
        check(self, unsafe { lib::pxui_ui_set_node_layout(self.0.as_ptr(), b, node) });
    }

}

/// A string the library lent: copied, since it only lives until the next frame.

/// The scroll offset of a box in points, as `Ui::scroll` reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scroll {
    /// Where the scroll has settled, without elastic overscroll.
    pub settled: f32,
    /// Where the content is painted now, elastic overscroll included.
    pub painted: f32,
}

/// What a retained view's table entry applies to its output, for `Ui::set_view`: a `Copy` value built from `ViewTransform::DEFAULT` (nothing set) with const builders.
///
/// A field left unset keeps the entry's current value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewTransform {
    offset: Option<(f32, f32)>,
    opacity: Option<f32>,
    scale: Option<f32>,
    about: Option<About>,
    clip: Option<Option<Rect>>,
    blur: Option<f32>,
    saturation: Option<f32>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct About {
    scale: f32,
    matrix: [f32; 4],
    pivot: (f32, f32),
}

impl ViewTransform {
    /// Nothing set.
    pub const DEFAULT: ViewTransform = ViewTransform { offset: None, opacity: None, scale: None, about: None, clip: None, blur: None, saturation: None };
    /// Shifts the view by `(dx, dy)` points.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::ui::ViewTransform;
    /// let _ = ViewTransform::DEFAULT.offset(4.0, 0.0);
    /// ```
    pub const fn offset(self, dx: f32, dy: f32) -> ViewTransform { ViewTransform { offset: Some((dx, dy)), ..self } }
    /// Multiplies each instance's alpha by a finite 0..1 value; overlaps remain per-instance, not group opacity.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::ui::ViewTransform;
    /// let _ = ViewTransform::DEFAULT.opacity(0.5);
    /// ```
    pub const fn opacity(self, opacity: f32) -> ViewTransform { ViewTransform { opacity: Some(opacity), ..self } }
    /// A uniform scale about the view box's centre. Zero hides it; negative values reflect both axes.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::ui::ViewTransform;
    /// let _ = ViewTransform::DEFAULT.scale(2.0);
    /// ```
    pub const fn scale(self, scale: f32) -> ViewTransform { ViewTransform { scale: Some(scale), ..self } }
    /// Maps the output through `pivot + scale * matrix * (p - pivot)` about the window point `pivot`, which stays put when the view moves.
    /// `matrix` is a row-major 2x2 (`[1.0, 0.0, 0.0, 1.0]` is the identity; rotation, skew and flips go here).
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::ui::ViewTransform;
    /// let _ = ViewTransform::DEFAULT.about(1.5, [1.0, 0.0, 0.0, 1.0], (20.0, 20.0));
    /// ```
    pub const fn about(self, scale: f32, matrix: [f32; 4], pivot: (f32, f32)) -> ViewTransform { ViewTransform { about: Some(About { scale, matrix, pivot }), ..self } }

    /// Clips painting and hit testing to a surface rectangle.
    ///
    /// Passing None removes the clip. Leaving the builder unused preserves the previous clip.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const VIEW: pxui::ViewTransform = pxui::ViewTransform::DEFAULT.clip(None);
    /// ```
    pub const fn clip(self, clip: Option<Rect>) -> ViewTransform { ViewTransform { clip: Some(clip), ..self } }

    /// Sets the backdrop blur sigma in logical points.
    ///
    /// Zero disables blur. The set_view call checks that the value is finite and nonnegative.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const VIEW: pxui::ViewTransform = pxui::ViewTransform::DEFAULT.blur(14.0);
    /// ```
    pub const fn blur(self, blur: f32) -> ViewTransform { ViewTransform { blur: Some(blur), ..self } }

    /// Sets the blurred backdrop's saturation.
    ///
    /// Zero is grayscale and one preserves colour. The set_view call checks that the value is finite and nonnegative.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const VIEW: pxui::ViewTransform = pxui::ViewTransform::DEFAULT.saturation(0.8);
    /// ```
    pub const fn saturation(self, saturation: f32) -> ViewTransform { ViewTransform { saturation: Some(saturation), ..self } }
}
impl Default for ViewTransform {
    fn default() -> ViewTransform { ViewTransform::DEFAULT }
}

/// What `Ui::node_mut` edits of a node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NodeFields {
    /// Visual appearance of the element.
    pub look: Look,
    /// Procedural mark drawn in the box.
    pub mark: Mark,
    /// Inner offsets in logical points.
    pub inset: pxui_types::geom::Edges,
}
