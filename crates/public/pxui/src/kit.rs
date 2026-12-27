use crate::Handle;
use crate::{check, Ui};
#[cfg(not(feature = "static"))]
use {crate::composite::{defer_callback_panic, deferred}, core::panic::AssertUnwindSafe};
use core::{ffi::c_void, mem::ManuallyDrop};
#[cfg(not(feature = "static"))]
use core::ptr::NonNull;
use pxui_types::{ui::Target, Axis, Look, Str, ffi::{PxuiCurveDesc, PxuiLookDesc, Slice}};
use pxui_types::ui::{Key, SectionList, SectionPart};

#[cfg_attr(feature = "static", allow(unused_imports))]
pub(crate) use pxui_types::ffi::{PxuiFooterDesc as FooterDesc, PxuiGridListDesc as GridListDesc, PxuiHintDesc as HintDesc, PxuiInspectorRowDesc as InspectorRowDesc, PxuiInspectorSectionDesc as InspectorSectionDesc, PxuiInspectorTextDesc as InspectorTextDesc, PxuiInspectorValueDesc as InspectorValueDesc, PxuiKeyframeDesc as KeyframeDesc, PxuiMenuBarDesc as MenuBarDesc, PxuiMenuDesc as MenuDesc, PxuiMenuOut as MenuOut, PxuiSplitDesc as SplitDesc};

#[cfg(feature = "static")]
mod sys {
    pub use pxui_abi_link::{pxui_ui_animate_keys_at_rate, pxui_ui_menu_bar, pxui_ui_wants_frame};
}
#[cfg(not(feature = "static"))]
mod sys {
    use super::{FooterDesc, GridListDesc, InspectorRowDesc, InspectorSectionDesc, InspectorTextDesc, InspectorValueDesc, KeyframeDesc, MenuBarDesc, MenuOut, SplitDesc};
    pub use crate::sys::PxuiUi;
    use pxui_types::{PxuiBox, Str, ffi::Slice};
    #[link(name = "pxui")]
    unsafe extern "C" {
    pub fn pxui_ui_grid_list(ui: *mut PxuiUi, desc: *const GridListDesc, out: *mut PxuiBox) -> i32;
    pub fn pxui_ui_split(ui: *mut PxuiUi, desc: *const SplitDesc, out: *mut pxui_types::ffi::PxuiResponse, has_ratio: *mut u8, ratio: *mut f32) -> i32;
    pub fn pxui_ui_menu_bar(ui: *mut PxuiUi, desc: *const MenuBarDesc, out: *mut MenuOut, dismissed: *mut u8) -> i32;
    pub fn pxui_ui_inspector_row(ui: *mut PxuiUi, desc: *mut InspectorRowDesc) -> i32;
    pub fn pxui_ui_inspector_section(ui: *mut PxuiUi, desc: *mut InspectorSectionDesc) -> i32;
    pub fn pxui_ui_inspector_toggle(ui: *mut PxuiUi, key: Str, label: Str, value: u8, out: *mut u8) -> i32;
    pub fn pxui_ui_inspector_button(ui: *mut PxuiUi, key: Str, label: Str, out: *mut u8) -> i32;
    pub fn pxui_ui_inspector_readout(ui: *mut PxuiUi, desc: *const InspectorValueDesc) -> i32;
    pub fn pxui_ui_inspector_message(ui: *mut PxuiUi, desc: *const InspectorTextDesc) -> i32;
    pub fn pxui_ui_wants_frame(ui: *mut PxuiUi, events: pxui_types::ffi::Strided<pxui_types::Event>, now: f64, out: *mut u8) -> i32;
    pub fn pxui_ui_footer(ui: *mut PxuiUi, desc: *const FooterDesc) -> i32;
    /// The C entry `Ui::animate_keys` calls: plays `keys` (1 to 8) on `box_` `repeat` times (1 is once, 0 forever; a count includes the reverse leg), reversing every other cycle when `autoreverse` is non-zero, starting `start_offset` seconds in; writes 1 to `out` while it runs.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// use pxui::ui::{Curve, Keyframe};
    /// pxui::doc::frames(2, &mut |ui| {
    ///     let b = ui.node("n", pxui::Node::DEFAULT);
    ///     let curve = Curve::Bezier { duration: 0.4, points: [0.0, 0.0, 1.0, 1.0] };
    ///     let keys = [Keyframe::opacity(0.0, 1.0).curve(curve), Keyframe::opacity(0.4, 0.5).curve(curve)];
    ///     ui.animate_keys(&b, &keys, &pxui::Keyframes::DEFAULT.repeat(pxui::Repeat::Count(2)));
    /// });
    /// ```
    pub fn pxui_ui_animate_keys_at_rate(ui: *mut PxuiUi, box_: *const PxuiBox, keys: Slice<KeyframeDesc>, repeat: u32, autoreverse: u8, start_offset: f32, rate_hz: u8, out: *mut u8) -> i32;
    }
}

#[inline]
fn as_str(value: &str) -> Str { crate::as_str(value) }

type Build = pxui_types::ffi::UiBuild;
type GridBuild = Option<extern "C" fn(*mut c_void, *mut c_void, usize)>;

/// The C callback of a grid cell builder: `user` points at the caller's `&mut dyn FnMut(&mut Ui, usize)`.
#[cfg(not(feature = "static"))]
extern "C" fn call_grid(user: *mut c_void, raw: *mut c_void, index: usize) {
    if raw.is_null() || deferred() { return; }
    let build = unsafe { &mut *user.cast::<&mut dyn FnMut(&mut Ui, usize)>() };
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let mut ui = ManuallyDrop::new(Ui(unsafe { NonNull::new_unchecked(raw.cast()) }));
        build(&mut ui, index);
    }));
    if let Err(panic) = result { defer_callback_panic(panic); }
}
fn encode_look(value: Look) -> PxuiLookDesc { value.into() }

use pxui_types::ui::{Keyframe, Keyframes, Repeat};

const HINT_NONE: HintDesc = HintDesc { size: core::mem::size_of::<HintDesc>() as u32, reserved: 0, key: Str { ptr: core::ptr::null(), len: 0 }, value: Str { ptr: core::ptr::null(), len: 0 } };

// Larger hint lists keep their descriptor buffers between calls. Nested calls take separate buffers.
thread_local! { static HINTS: std::cell::RefCell<Vec<Vec<HintDesc>>> = const { std::cell::RefCell::new(Vec::new()) }; }

/// Hint rows as descriptors for one call: up to 16 on the stack, more in retained storage.
pub(crate) struct Hints {
    stack: [HintDesc; 16],
    heap: Vec<HintDesc>,
    len: usize,
}
impl Hints {
    pub(crate) fn new(hints: &[(&str, &str)]) -> Hints {
        assert!(hints.len() <= 4096, "too many hint rows");
        let mut out = Hints { stack: [HINT_NONE; 16], heap: Vec::new(), len: hints.len() };
        let values: &mut [HintDesc] = if hints.len() <= 16 { &mut out.stack[..hints.len()] } else {
            out.heap = HINTS.with(|pool| pool.borrow_mut().pop()).unwrap_or_default();
            out.heap.resize(hints.len(), HINT_NONE);
            &mut out.heap
        };
        for (out, (key, value)) in values.iter_mut().zip(hints) { *out = HintDesc { size: core::mem::size_of::<HintDesc>() as u32, reserved: 0, key: as_str(key), value: as_str(value) }; }
        out
    }
    pub(crate) fn span(&self) -> Slice<HintDesc> { Slice { ptr: if self.len <= 16 { self.stack.as_ptr() } else { self.heap.as_ptr() }, len: self.len } }
}


impl Drop for Hints {
    fn drop(&mut self) {
        if self.heap.capacity() == 0 { return; }
        self.heap.clear();
        let buffer = std::mem::take(&mut self.heap);
        let _ = HINTS.try_with(|pool| pool.borrow_mut().push(buffer));
    }
}

/// The layout and minimum pane sizes used by [Ui::split].
#[derive(Clone, Copy, Debug)]
pub struct Split {
    axis: Axis,
    min_a: f32,
    min_b: f32,
}

impl Split {
    /// Side-by-side panes with no minimum size.
    pub const DEFAULT: Split = Split { axis: Axis::Row, min_a: 0.0, min_b: 0.0 };

    /// Chooses side-by-side or vertically stacked panes.
    ///
    /// The split validates its layout before either pane is built.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const STYLE: pxui::Split = pxui::Split::DEFAULT.axis(pxui::ui::Axis::Column);
    /// ```
    pub const fn axis(mut self, axis: Axis) -> Split { self.axis = axis; self }

    /// Sets the first pane's minimum length in logical points.
    ///
    /// The split validates its layout before either pane is built.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const STYLE: pxui::Split = pxui::Split::DEFAULT.min_a(120.0);
    /// ```
    pub const fn min_a(mut self, points: f32) -> Split { self.min_a = points; self }

    /// Sets the second pane's minimum length in logical points.
    ///
    /// The split validates its layout before either pane is built.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const STYLE: pxui::Split = pxui::Split::DEFAULT.min_b(200.0);
    /// ```
    pub const fn min_b(mut self, points: f32) -> Split { self.min_b = points; self }
}

/// Visual options for the registered menu-bar body.
#[derive(Clone, Copy, Debug)]
pub struct MenuBar {
    variant: u16,
}

impl MenuBar {
    /// The theme's default body variant.
    pub const DEFAULT: MenuBar = MenuBar { variant: 0 };

    /// Selects the variant the menu-bar body receives.
    ///
    /// Zero uses the theme's variant.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const BAR: pxui::MenuBar = pxui::MenuBar::DEFAULT.variant(2);
    /// ```
    pub const fn variant(mut self, variant: u16) -> MenuBar { self.variant = variant; self }
}

/// One named menu and its ordered items in a menu bar.
#[derive(Clone, Copy, Debug)]
pub struct MenuBarMenu<'a> {
    title: &'a str,
    items: &'a [crate::MenuItem<'a>],
}

impl<'a> MenuBarMenu<'a> {
    /// Gives one menu its title and borrowed items.
    ///
    /// Use explicit item ids to identify actions across menus.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const FILE: pxui::MenuBarMenu = pxui::MenuBarMenu::new("File", &[pxui::MenuItem::new("Open").id(1)]);
    /// ```
    pub const fn new(title: &'a str, items: &'a [crate::MenuItem<'a>]) -> MenuBarMenu<'a> { MenuBarMenu { title, items } }

    /// Returns the menu's title.
    ///
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const FILE: pxui::MenuBarMenu = pxui::MenuBarMenu::new("File", &[pxui::MenuItem::new("Open").id(1)]);
    /// assert_eq!(FILE.title(), "File");
    /// ```
    pub const fn title(&self) -> &'a str { self.title }

    /// Returns the menu's borrowed items in display order.
    ///
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const FILE: pxui::MenuBarMenu = pxui::MenuBarMenu::new("File", &[pxui::MenuItem::new("Open").id(1)]);
    /// assert_eq!(FILE.items().len(), 1);
    /// ```
    pub const fn items(&self) -> &'a [crate::MenuItem<'a>] { self.items }
}

impl Ui {
    /// The one body of `section_list` (and of `list`): keyed by `key`, measured or fixed rows as `section` says, through the one route
    /// that builds the trailer (`pxui_ui_section_list`); `build` is given the part and its cell (a row's box, the part's content Y).
    #[track_caller]
    pub(crate) fn section_list_key(&mut self, key: Key, section: &SectionList, id: &dyn Fn(usize) -> i64, build: &mut dyn FnMut(&mut Ui, SectionPart, crate::CellState)) -> pxui_types::ui::ListResponse {
        let mut id_label = [0u8; 17];
        let label = key.label(&mut id_label);
        let desc = pxui_types::ffi::PxuiSectionListDesc { size: core::mem::size_of::<pxui_types::ffi::PxuiSectionListDesc>() as u32, overlay_scrollbar: section.overlay_scrollbar as u8, measured: section.measured as u8, reorder: section.reorder as u8, reserved: if section.follow_end { pxui_types::ffi::SECTION_LIST_FOLLOW_END } else { 0 },
            count: section.count, row_height: section.row_height, leading_height: section.leading_height, header_height: section.header_height, trailing_height: section.trailing_height };
        let mut out = pxui_types::ffi::PxuiListResult::EMPTY;
        #[cfg(feature = "static")]
        {
            // Structural section rows call the builder directly on the current engine.
            let outer = self.0;
            let mut invoke = |_: &mut pxui_abi_link::trusted::Engine, index, c: &pxui_abi_link::trusted::ListCell| {
                build(&mut ManuallyDrop::new(Ui(outer)), crate::collections::part_of(index), crate::collections::cell_from(c))
            };
            check(self, unsafe { pxui_abi_link::trusted::section_list(outer.as_ptr(), label, &desc, section.content_w, Some(id), &mut invoke, &mut out) });
        }
        #[cfg(not(feature = "static"))]
        self.section_list_c(label, &desc, section.content_w, id, build, &mut out);
        crate::collections::list_response(&out)
    }

    /// The one body of `grid_list`: keyed by `key`.
    #[track_caller]
    pub(crate) fn grid_list_key(&mut self, key: Key, count: usize, cell_w: f32, cell_h: f32, build: &mut dyn FnMut(&mut Ui, usize)) -> Handle {
        let mut id_label = [0u8; 17];
        let label = key.label(&mut id_label);
        let mut out = Handle::default();
        #[cfg(feature = "static")]
        {
            let outer = self.0;
            check(self, unsafe { pxui_abi_link::trusted::grid_list(outer.as_ptr(), label, count, cell_w, cell_h,
                &mut |_, index| build(&mut ManuallyDrop::new(Ui(outer)), index), &mut out) });
        }
        #[cfg(not(feature = "static"))]
        {
            let mut build = build;
            let (build, user): (GridBuild, _) = (Some(call_grid), &mut build as *mut _ as *mut c_void);
            let desc = GridListDesc { size: core::mem::size_of::<GridListDesc>() as u32, reserved: 0, label: as_str(label), count, cell_w, cell_h, build, user };
            check(self, unsafe { sys::pxui_ui_grid_list(self.0.as_ptr(), &desc, &mut out) });
        }
        out
    }

    /// The one body of `split`: linked statically, the library's trusted entry with the panes as they are; else the split as a
    /// descriptor with the panes as callbacks.
    #[track_caller]
    pub(crate) fn split_key(&mut self, key: crate::Key, ratio: f32, split: &Split, a: &mut dyn FnMut(&mut Ui), b: &mut dyn FnMut(&mut Ui)) -> crate::SplitResponse {
        let Split { axis, min_a, min_b } = *split;
        if axis == Axis::Stack { panic!("pxui: a split is a row or a column") }
        let mut id_label = [0u8; 17];
        let label = key.label(&mut id_label);
        let mut out = pxui_types::ffi::PxuiResponse::EMPTY;
        #[cfg(feature = "static")]
        let at = {
            let mut at = None;
            check(self, unsafe { let outer = self.0.as_ptr(); pxui_abi_link::trusted::split(outer, label, axis, ratio, min_a, min_b, inner!(outer, |ui: &mut Ui| a(ui)), inner!(outer, |ui: &mut Ui| b(ui)), &mut out, &mut at) });
            at
        };
        #[cfg(not(feature = "static"))]
        let at = {
            let (mut a, mut b) = (a, b);
            let (build_a, user_a): (Build, _) = (Some(crate::composite::call), &mut a as *mut _ as *mut c_void);
            let (build_b, user_b): (Build, _) = (Some(crate::composite::call), &mut b as *mut _ as *mut c_void);
            let desc = SplitDesc { size: core::mem::size_of::<SplitDesc>() as u32, reserved: 0, label: as_str(label), axis: match axis { Axis::Row => 0, _ => 1 }, ratio, min_a, min_b, build_a, user_a, build_b, user_b };
            let (mut has, mut at) = (0u8, 0.0f32);
            check(self, unsafe { sys::pxui_ui_split(self.0.as_ptr(), &desc, &mut out, &mut has, &mut at) });
            (has != 0).then_some(at)
        };
        crate::SplitResponse { response: crate::kit_ext::response(&out), ratio: at }
    }

    /// The one body of `menu_bar`: the titles and item texts as the descriptor's spans (a bar of up to 8 menus and 64 items on the
    /// stack, a larger one on the heap); the pick comes back as the flat item index and that item's id.
    #[track_caller]
    pub(crate) fn menu_bar_key(&mut self, key: crate::Key, menus: &[MenuBarMenu<'_>], bar: &MenuBar) -> crate::Chosen {
        let mut id_label = [0u8; 17];
        let label = key.label(&mut id_label);
        let total: usize = menus.iter().map(|menu| menu.items.len()).sum();
        let none = MenuDesc { size: core::mem::size_of::<MenuDesc>() as u32, reserved: 0, title: Str::default(), items: Slice { ptr: core::ptr::null(), len: 0 } };
        let (mut flat_stack, mut menus_stack) = ([Str::default(); 64], [none; 8]);
        let (mut flat_heap, mut menus_heap): (Vec<Str>, Vec<MenuDesc>);
        let (flat, descs): (&mut [Str], &mut [MenuDesc]) = if total <= 64 && menus.len() <= 8 {
            (&mut flat_stack[..total], &mut menus_stack[..menus.len()])
        } else {
            flat_heap = vec![Str::default(); total];
            menus_heap = vec![none; menus.len()];
            (&mut flat_heap[..], &mut menus_heap[..])
        };
        let mut at = 0;
        for (menu, desc) in menus.iter().zip(descs.iter_mut()) {
            for (out, item) in flat[at..at + menu.items.len()].iter_mut().zip(menu.items) { *out = as_str(item.text); }
            *desc = MenuDesc { size: core::mem::size_of::<MenuDesc>() as u32, reserved: 0, title: as_str(menu.title), items: Slice { ptr: flat[at..].as_ptr(), len: menu.items.len() } };
            at += menu.items.len();
        }
        let desc = MenuBarDesc { size: core::mem::size_of::<MenuBarDesc>() as u32, variant: bar.variant, reserved: 0, label: as_str(label), menus: Slice { ptr: descs.as_ptr(), len: descs.len() } };
        let mut out = MenuOut { size: core::mem::size_of::<MenuOut>() as u32, reserved: 0, menu: usize::MAX, item: usize::MAX };
        let mut dismissed = 0u8;
        self.variant_on(pxui_types::theme::BodyKind::menu_bar, bar.variant);
        check(self, unsafe { sys::pxui_ui_menu_bar(self.0.as_ptr(), &desc, &mut out, &mut dismissed) });
        self.variant_off(pxui_types::theme::BodyKind::menu_bar, bar.variant);
        let picked = menus.get(out.menu).and_then(|menu| Some((menu.items.get(out.item)?, out.item)));
        let chosen = picked.map(|(_, item)| menus[..out.menu].iter().map(|menu| menu.items.len()).sum::<usize>() + item);
        crate::Chosen { chosen, chosen_id: picked.and_then(|(item, _)| item.id), dismissed: dismissed != 0 }
    }

    /// Reports whether input or a pending repaint requires another frame.
    /// Focus notifications can leave the UI unchanged. A host with its own focus styling can
    /// still request a frame for that styling.
    ///
    /// Allocates: never.
    /// Panics: when the library refuses the call.
    ///
    /// ```
    /// let ui = pxui::doc::frames(1, &mut |_| {});
    /// let _ = ui.wants_frame(&[], ui.now());
    /// ```
    #[inline]
    #[track_caller] pub fn wants_frame(&self, events: &[pxui_types::Event], now: f64) -> bool {
        let mut out = 0;
        check(self, unsafe { sys::pxui_ui_wants_frame(self.0.as_ptr(), pxui_types::ffi::Strided::of(events), now, &mut out) });
        out != 0
    }
    /// Runs the keyframes `keys` (1 to 8, times ascending from 0) on the box `box_` as `play` says: how often they repeat (a count includes the reverse legs), whether each cycle plays back, and how far into the first cycle they start.
    /// When a stop uses offset_x or offset_y, X, Y and opacity have separate clocks. That run accepts only offset and opacity stops.
    /// A `Repeat::Forever` run declared again with the same keys goes on; any other call starts its run.
    /// The run uses the repaint cadence in `play`. Hidden runs request no frames. Call `animate_keys` with another run, or `animate`, to stop it. True while it runs; false for a stale handle.
    /// Allocates: never.
    /// Panics: when `keys` is empty or over 8, the count is `Repeat::Count(0)`, or the library refuses the run.
    ///
    /// ```
    /// use pxui::ui::{Curve, Keyframe};
    /// use pxui::{Keyframes, Repeat};
    /// pxui::doc::frames(2, &mut |ui| {
    ///     let b = ui.node("pulse", pxui::Node::DEFAULT);
    ///     let spring = Curve::Spring { omega: 8.0 };
    ///     let keys = [Keyframe::opacity(0.0, 1.0).curve(spring), Keyframe::opacity(0.5, 0.4).curve(spring)];
    ///     ui.animate_keys(&b, &keys, &Keyframes::DEFAULT.repeat(Repeat::Forever).autoreverse());
    ///     ui.animate_keys(&b, &keys[..1], &Keyframes::DEFAULT);
    /// });
    /// ```
    #[track_caller]
    pub fn animate_keys(&mut self, box_: &Handle, keys: &[Keyframe], play: &Keyframes) -> bool {
        assert!(play.cycles() != Repeat::Count(0), "pxui: repeat count must be positive");
        assert!(!keys.is_empty() && keys.len() <= 8, "pxui: animate_keys accepts 1..=8 keyframes");
        let mut descriptors = [KeyframeDesc::default(); 8];
        for (out, key) in descriptors.iter_mut().zip(keys) {
            let (target, values, look) = match key.target() {
                Target::Offset(x, y) => (0, [x, y, 0.0, 0.0], encode_look(Look::NONE)),
                Target::OffsetX(x) => (5, [x, 0.0, 0.0, 0.0], encode_look(Look::NONE)),
                Target::OffsetY(y) => (6, [y, 0.0, 0.0, 0.0], encode_look(Look::NONE)),
                Target::Opacity(value) => (1, [value, 0.0, 0.0, 0.0], encode_look(Look::NONE)),
                Target::Look(value) => (2, [0.0; 4], encode_look(value)),
                Target::Scale { x, y, anchor } => (3, [x, y, anchor.0, anchor.1], encode_look(Look::NONE)),
                Target::Reveal(cut) => (4, cut, encode_look(Look::NONE)),
            };
            *out = KeyframeDesc { size: core::mem::size_of::<KeyframeDesc>() as u32, time: key.time(), target, reserved: 0, values, look, curve: PxuiCurveDesc::from(key.segment()) };
        }
        let mut out = 0;
        let span = Slice { ptr: descriptors.as_ptr(), len: keys.len() };
        let count = match play.cycles() { Repeat::Count(n) => n.into(), Repeat::Forever => 0 };
        let rate_hz = match play.repaint_rate() { crate::Rate::Display => 0, crate::Rate::Ambient(hz) => hz };
        let rc = unsafe { sys::pxui_ui_animate_keys_at_rate(self.0.as_ptr(), box_, span, count, play.reverses() as u8, play.start(), rate_hz, &mut out) };
        crate::live(self, rc) && out != 0
    }

}

// The extension set (`pxui::ext`): free functions on a `Ui`, out of the prelude, with no stability promise.
/// Builds an inspector row and returns the handle and control bounds.
///
/// Allocates: when the frame arena or retained storage first grows; never on a warm frame.
/// Identity: `key` identifies the widget within its parent; the display text does not change it.
/// Panics: when the library refuses the call.
///
/// ```
/// pxui::doc::frames(1, &mut |ui| { let _ = pxui::ext::inspector_row(ui, None, None, "track", "Track"); });
/// ```
#[inline]
#[track_caller] pub fn inspector_row(ui: &mut Ui, width: Option<f32>, pin: Option<bool>, key: &str, label: &str) -> (Handle, f32, f32, f32) {
    #[cfg(feature = "static")]
    { let mut out = (Handle::default(), 0.0, 0.0, 0.0); check(ui, unsafe { pxui_abi_link::trusted::inspector_row(ui.0.as_ptr(), width, pin, key, label, &mut out) }); out }
    #[cfg(not(feature = "static"))]
    {
        let mut desc = InspectorRowDesc { size: core::mem::size_of::<InspectorRowDesc>() as u32, has_width: width.is_some() as u8, has_pin: pin.is_some() as u8, pin: pin.unwrap_or(false) as u8, reserved: 0, key: as_str(key), label: as_str(label), width: width.unwrap_or_default(), reserved_tail: 0, row: Handle::default(), control_x: 0.0, control_y: 0.0, control_w: 0.0 };
        check(ui, unsafe { sys::pxui_ui_inspector_row(ui.0.as_ptr(), &mut desc) });
        (desc.row, desc.control_x, desc.control_y, desc.control_w)
    }
}
/// Builds a collapsible inspector section and reports whether it is open.
///
/// Allocates: when the frame arena or retained storage first grows; never on a warm frame.
/// Identity: `key` identifies the widget within its parent; the display text does not change it.
/// Panics: when the library refuses the call.
///
/// ```
/// pxui::doc::frames(1, &mut |ui| { let _ = pxui::ext::inspector_section(ui, "info", true, None, "Info", &mut |_| {}); });
/// ```
#[inline]
#[track_caller] pub fn inspector_section(ui: &mut Ui, key: &str, expanded: bool, set_expanded: Option<bool>, label: &str, build: &mut dyn FnMut(&mut Ui)) -> bool {
    #[cfg(feature = "static")]
    { let mut out = false; check(ui, unsafe { let outer = ui.0.as_ptr(); pxui_abi_link::trusted::inspector_section(outer, key, expanded, set_expanded, label, inner!(outer, |ui: &mut Ui| build(ui)), &mut out) }); out }
    #[cfg(not(feature = "static"))]
    {
        let mut build = build;
        let (build, user): (Build, _) = (Some(crate::composite::call), &mut build as *mut _ as *mut c_void);
        let mut desc = InspectorSectionDesc { size: core::mem::size_of::<InspectorSectionDesc>() as u32, expanded: expanded as u8, has_set: set_expanded.is_some() as u8, set_expanded: set_expanded.unwrap_or(false) as u8, reserved: 0, key: as_str(key), label: as_str(label), build, user, out_open: 0 };
        check(ui, unsafe { sys::pxui_ui_inspector_section(ui.0.as_ptr(), &mut desc) });
        desc.out_open != 0
    }
}
/// Builds a labeled inspector switch and returns its current value.
///
/// Allocates: when the frame arena or retained storage first grows; never on a warm frame.
/// Identity: `key` identifies the widget within its parent; the display text does not change it.
/// Panics: when the library refuses the call.
///
/// ```
/// pxui::doc::frames(1, &mut |ui| { let _ = pxui::ext::inspector_toggle(ui, "repeat", "Repeat", false); });
/// ```
#[inline]
#[track_caller] pub fn inspector_toggle(ui: &mut Ui, key: &str, label: &str, value: bool) -> bool {
    #[cfg(feature = "static")]
    { let mut out = false; check(ui, unsafe { pxui_abi_link::trusted::inspector_toggle(ui.0.as_ptr(), key, label, value, &mut out) }); out }
    #[cfg(not(feature = "static"))]
    { let mut out = 0; check(ui, unsafe { sys::pxui_ui_inspector_toggle(ui.0.as_ptr(), as_str(key), as_str(label), value as u8, &mut out) }); out != 0 }
}
/// Builds an inspector button and reports its activation.
///
/// Allocates: when the frame arena or retained storage first grows; never on a warm frame.
/// Identity: `key` identifies the widget within its parent; the display text does not change it.
/// Panics: when the library refuses the call.
///
/// ```
/// pxui::doc::frames(1, &mut |ui| { let _ = pxui::ext::inspector_button(ui, "reset", "Reset"); });
/// ```
#[inline]
#[track_caller] pub fn inspector_button(ui: &mut Ui, key: &str, label: &str) -> bool {
    #[cfg(feature = "static")]
    { let mut out = false; check(ui, unsafe { pxui_abi_link::trusted::inspector_button(ui.0.as_ptr(), key, label, &mut out) }); out }
    #[cfg(not(feature = "static"))]
    { let mut out = 0; check(ui, unsafe { sys::pxui_ui_inspector_button(ui.0.as_ptr(), as_str(key), as_str(label), &mut out) }); out != 0 }
}
/// Builds a read-only value and its caption.
///
/// Allocates: when the frame arena or retained storage first grows; never on a warm frame.
/// Identity: `key` identifies the widget within its parent; the display text does not change it.
/// Panics: when the library refuses the call.
///
/// ```
/// pxui::doc::frames(1, &mut |ui| { pxui::ext::inspector_readout(ui, None, "length", "Length", "3:20"); });
/// ```
#[inline]
#[track_caller] pub fn inspector_readout(ui: &mut Ui, width: Option<f32>, key: &str, label: &str, value: &str)  {
    #[cfg(feature = "static")]
    check(ui, unsafe { pxui_abi_link::trusted::inspector_readout(ui.0.as_ptr(), width, key, label, value) });
    #[cfg(not(feature = "static"))]
    {
        let desc = InspectorValueDesc { size: core::mem::size_of::<InspectorValueDesc>() as u32, has_width: width.is_some() as u8, reserved: [0; 3], key: as_str(key), label: as_str(label), value: as_str(value), width: width.unwrap_or_default() };
        check(ui, unsafe { sys::pxui_ui_inspector_readout(ui.0.as_ptr(), &desc) })
    }
}
/// Builds a message in the inspector.
///
/// Allocates: when the frame arena or retained storage first grows; never on a warm frame.
/// Identity: `key` identifies the widget within its parent; the display text does not change it.
/// Panics: when the library refuses the call.
///
/// ```
/// pxui::doc::frames(1, &mut |ui| { pxui::ext::inspector_message(ui, "status", "Ready"); });
/// ```
#[inline]
#[track_caller] pub fn inspector_message(ui: &mut Ui, key: &str, message: &str)  {
    #[cfg(feature = "static")]
    check(ui, unsafe { pxui_abi_link::trusted::inspector_message(ui.0.as_ptr(), key, message) });
    #[cfg(not(feature = "static"))]
    {
        let desc = InspectorTextDesc { size: core::mem::size_of::<InspectorTextDesc>() as u32, reserved: 0, key: as_str(key), text: as_str(message) };
        check(ui, unsafe { sys::pxui_ui_inspector_message(ui.0.as_ptr(), &desc) })
    }
}
/// Builds footer hints and optional trailing text.
///
/// Allocates: when the frame arena or retained storage first grows; never on a warm frame.
/// Panics: when the library refuses the call.
///
/// ```
/// pxui::doc::frames(1, &mut |ui| { pxui::ext::footer(ui, Some("Ready"), &[("?", "Help")]); });
/// ```
#[inline]
#[track_caller] pub fn footer(ui: &mut Ui, right: Option<&str>, hints: &[(&str, &str)])  {
    #[cfg(feature = "static")]
    check(ui, unsafe { pxui_abi_link::trusted::footer(ui.0.as_ptr(), right, hints) });
    #[cfg(not(feature = "static"))]
    {
        let hints = Hints::new(hints);
        let desc = FooterDesc { size: core::mem::size_of::<FooterDesc>() as u32, has_right: right.is_some() as u8, reserved: [0; 3], right: right.map_or_else(Str::default, as_str), hints: hints.span() };
        check(ui, unsafe { sys::pxui_ui_footer(ui.0.as_ptr(), &desc) })
    }
}
