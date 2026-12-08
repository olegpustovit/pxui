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
    pub dx: f64,
    pub dy: f64,
    pub clicks: u32,
}

/// Record kinds, in the order used by the native bridge.
pub const WHEEL: u8 = 0;
pub const MAGNIFY: u8 = 1;
pub const MOVE: u8 = 2;
pub const LEFT_DOWN: u8 = 3;
pub const LEFT_UP: u8 = 4;
pub const RIGHT_DOWN: u8 = 5;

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
}
