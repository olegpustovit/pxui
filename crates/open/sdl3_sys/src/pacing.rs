//! Main-thread AppKit window visibility and one-shot Metal display-link callbacks.
use native_layer_token_sys::portable::Token;
use std::{cell::RefCell, ffi::c_void, ptr::NonNull, rc::Rc};

#[derive(Clone)]
pub struct Pacing(Rc<Native>);

struct Native(NonNull<c_void>);

/// Owns the update's drawable loan until the frame callback returns or unwinds.
pub struct Tick {
    pacing: Pacing,
    pub lead: f64,
}

impl Pacing {
    pub fn open(layer: &Token) -> Option<Self> {
        let layer = layer.borrow_raw(layer.owner_id(), layer.generation())?;
        NonNull::new(unsafe { pxui_sdl3_window_pacing_open(layer.as_ptr()) })
            .map(|raw| Self(Rc::new(Native(raw))))
    }

    pub fn pause(&self) {
        unsafe { pxui_sdl3_window_pause_link(self.0.0.as_ptr()); }
    }

    pub fn refresh_visibility(&self) {
        unsafe { pxui_sdl3_window_refresh_visibility(self.0.0.as_ptr()); }
    }

    pub fn presentation(&self) -> Option<u64> {
        let generation = unsafe { pxui_sdl3_window_presentation(self.0.0.as_ptr()) };
        (generation != 0).then_some(generation)
    }

    pub fn tick(&self, hz: u32) -> Option<Tick> {
        let mut lead = 0.0;
        if unsafe { pxui_sdl3_window_tick(self.0.0.as_ptr(), hz, &mut lead) } {
            Some(Tick { pacing: self.clone(), lead })
        } else {
            None
        }
    }

    /// Allows AppKit to draw while a border drag is tracking, until `run` returns.
    /// A panic in the draw callback cannot unwind through AppKit.
    pub fn with_live_resize(&self, linked: bool, draw: &mut dyn FnMut(f64), run: &mut dyn FnMut()) {
        extern "C" fn invoke(context: *mut c_void, lead: f64) {
            let draw = unsafe { &*context.cast::<RefCell<&mut dyn FnMut(f64)>>() };
            if let Ok(mut draw) = draw.try_borrow_mut() {
                draw(lead);
            }
        }
        struct Clear(*mut c_void);
        impl Drop for Clear {
            fn drop(&mut self) {
                unsafe { pxui_sdl3_window_resize_frame(self.0, None, std::ptr::null_mut(), false) };
            }
        }
        let raw = self.0.0.as_ptr();
        let mut draw = RefCell::new(draw);
        unsafe { pxui_sdl3_window_resize_frame(raw, Some(invoke), (&mut draw as *mut RefCell<&mut dyn FnMut(f64)>).cast(), linked) };
        let _clear = Clear(raw);
        run();
    }
}

impl Drop for Tick {
    fn drop(&mut self) {
        unsafe { pxui_sdl3_window_release_drawable(self.pacing.0.0.as_ptr()); }
    }
}

impl Drop for Native {
    fn drop(&mut self) {
        unsafe { pxui_sdl3_window_pacing_close(self.0.as_ptr()); }
    }
}

unsafe extern "C" {
    fn pxui_sdl3_window_pacing_open(layer: *mut c_void) -> *mut c_void;
    fn pxui_sdl3_window_pacing_close(pacing: *mut c_void);
    fn pxui_sdl3_window_pause_link(pacing: *mut c_void);
    fn pxui_sdl3_window_resize_frame(pacing: *mut c_void, callback: Option<extern "C" fn(*mut c_void, f64)>, context: *mut c_void, linked: bool);
    fn pxui_sdl3_window_refresh_visibility(pacing: *mut c_void);
    fn pxui_sdl3_window_presentation(pacing: *mut c_void) -> u64;
    fn pxui_sdl3_window_tick(pacing: *mut c_void, hz: u32, lead: *mut f64) -> bool;
    fn pxui_sdl3_window_release_drawable(pacing: *mut c_void);
}

#[cfg(feature = "test-util")]
pub fn test_schedule_live_resize(layer: &Token) {
    unsafe extern "C" { fn pxui_sdl3_test_schedule_live_resize(layer: *mut c_void); }
    if let Some(layer) = layer.borrow_raw(layer.owner_id(), layer.generation()) {
        unsafe { pxui_sdl3_test_schedule_live_resize(layer.as_ptr()); }
    }
}

#[cfg(feature = "test-util")]
pub fn test_resize_drawable_width(layer: &Token, width: u32, height: u32) -> u32 {
    unsafe extern "C" { fn pxui_sdl3_test_resize_drawable_width(layer: *mut c_void, width: u32, height: u32) -> u32; }
    layer.borrow_raw(layer.owner_id(), layer.generation()).map_or(0, |layer| {
        unsafe { pxui_sdl3_test_resize_drawable_width(layer.as_ptr(), width, height) }
    })
}

#[cfg(feature = "test-util")]
pub fn test_order_front(layer: &Token, cover: bool) {
    unsafe extern "C" { fn pxui_sdl3_test_order_front(layer: *mut c_void, cover: bool); }
    if let Some(layer) = layer.borrow_raw(layer.owner_id(), layer.generation()) {
        unsafe { pxui_sdl3_test_order_front(layer.as_ptr(), cover); }
    }
}
