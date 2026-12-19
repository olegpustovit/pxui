//! Main-thread pointer and gesture samples from the AppKit window hosting a layer.
use native_layer_token_sys::portable::Token;
use std::{ffi::c_void, marker::PhantomData, ptr::NonNull, rc::Rc};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    pub kind: u8,
    pub precise: u8,
    pub phase: u8,
    pub momentum: u8,
    pub modifiers: u32,
    pub x: f64,
    pub y: f64,
    /// Scroll: the delta, x negated to match content motion. Magnify: the magnification step in `dx`
    /// (add 1 for a scale factor). Rotate: degrees in `dx`, counterclockwise positive. Swipe: the
    /// direction, each of `dx`/`dy` -1, 0 or 1. Pressure: 0..=1 in `dx`.
    pub dx: f64,
    pub dy: f64,
    /// Presses: the click count, 1..=3. Pressure: the stage, 0 (none), 1 (click) or 2 (force click).
    pub clicks: u32,
}

/// Record kinds, in the order used by the native bridge.
pub const WHEEL: u8 = 0;
pub const MAGNIFY: u8 = 1;
pub const MOVE: u8 = 2;
pub const LEFT_DOWN: u8 = 3;
pub const LEFT_UP: u8 = 4;
pub const RIGHT_DOWN: u8 = 5;
/// A two-finger double tap (trackpad) or one-finger double tap (Magic Mouse): no phase and no amount.
pub const SMART_MAGNIFY: u8 = 6;
pub const ROTATE: u8 = 7;
/// A three-finger swipe, when the system's "swipe between pages" setting sends one: no phase.
pub const SWIPE: u8 = 8;
/// Force Touch pressure while a button is down; `clicks` holds the stage.
pub const PRESSURE: u8 = 9;

/// `Sample::phase` and `Sample::momentum` bits, as AppKit's NSEventPhase: zero for a device with no phases.
pub const PHASE_BEGAN: u8 = 1;
pub const PHASE_STATIONARY: u8 = 2;
pub const PHASE_CHANGED: u8 = 4;
pub const PHASE_ENDED: u8 = 8;
pub const PHASE_CANCELLED: u8 = 16;
pub const PHASE_MAY_BEGIN: u8 = 32;

/// Observes one AppKit window without consuming its SDL or AppKit events.
/// The application should use one source for each kind of event it handles.
pub struct Pointing {
    raw: NonNull<c_void>,
    _main: PhantomData<Rc<()>>,
}

impl Pointing {
    pub fn open(layer: &Token) -> Option<Self> {
        let raw = layer.borrow_raw(layer.owner_id(), layer.generation())?;
        let raw = NonNull::new(unsafe { pxui_sdl3_pointing_open(raw.as_ptr()) })?;
        Some(Self { raw, _main: PhantomData })
    }

    /// Removes the next native sample, in content points from the top left.
    pub fn take(&mut self) -> Option<Sample> {
        let mut sample = Sample::default();
        unsafe { pxui_sdl3_pointing_take(self.raw.as_ptr(), &mut sample) }.then_some(sample)
    }

    /// Queues one AppKit gesture event (window-server subtype 8 magnify, 5 rotate, 16 swipe, 22 smart
    /// magnify; `phase` 1 began, 2 changed, 4 ended, 8 cancelled) as if it arrived at a content point.
    #[cfg(feature = "test-util")]
    pub fn test_gesture(&mut self, subtype: i32, value: f64, phase: i32, at: (f64, f64)) -> bool {
        unsafe { pxui_sdl3_pointing_test_gesture(self.raw.as_ptr(), subtype, value, phase, at.0, at.1) }
    }
}

impl Drop for Pointing {
    fn drop(&mut self) {
        unsafe { pxui_sdl3_pointing_close(self.raw.as_ptr()) };
    }
}

unsafe extern "C" {
    fn pxui_sdl3_pointing_open(layer: *mut c_void) -> *mut c_void;
    fn pxui_sdl3_pointing_take(raw: *mut c_void, sample: *mut Sample) -> bool;
    fn pxui_sdl3_pointing_close(raw: *mut c_void);
    #[cfg(feature = "test-util")]
    fn pxui_sdl3_pointing_test_gesture(raw: *mut c_void, subtype: i32, value: f64, phase: i32, x: f64, y: f64) -> bool;
}
