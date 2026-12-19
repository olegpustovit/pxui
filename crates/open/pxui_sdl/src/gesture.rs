//! Native gestures of a window that `input::Event` has no shape for: pinch with its phases and the point
//! under the fingers, rotation, smart zoom (the two-finger double tap), swipe, Force Touch pressure and
//! the click count of a press. macOS delivers them through AppKit; elsewhere the list stays empty.
//!
//! Positions are logical points from the window's top left, like the pump's. Scrolling (with its phases
//! and the system's momentum) stays in `Window::pump` as `input::Event::TrackpadScrolled`, and a plain
//! pinch step is still delivered there as `input::Event::Pinched`: an app handles a pinch from one of
//! the two, not both.

/// Where a continuous gesture is in its life. `None` for a device that reports no phases.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase { None, Began, Changed, Ended, Cancelled }

/// Modifier keys held when the event was made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers { pub shift: bool, pub control: bool, pub option: bool, pub command: bool }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gesture {
    /// A pinch step: multiply the content's scale by `scale` about `at`. `Began` and `Ended` carry 1.0.
    Magnify { at: (f64, f64), scale: f64, phase: Phase },
    /// A two-finger rotation step in degrees, counterclockwise positive.
    Rotate { at: (f64, f64), degrees: f64, phase: Phase },
    /// The system's smart zoom: zoom to what is under `at`, or back out.
    SmartMagnify { at: (f64, f64) },
    /// A discrete swipe; each of the two is -1, 0 or 1 (x: 1 is leftward, y: 1 is upward, as AppKit reports).
    Swipe { at: (f64, f64), direction: (f64, f64) },
    /// Force Touch pressure, 0..=1, while a button is down; `stage` is 1 for a click, 2 for a force click.
    Pressure { at: (f64, f64), pressure: f64, stage: u8 },
    /// A left press with its click count (1 single, 2 double, 3 triple) as the system's double-click
    /// time and distance define it. The press itself also arrives through the pump.
    Click { at: (f64, f64), count: u8, modifiers: Modifiers },
}

#[cfg(target_os = "macos")]
fn phase(bits: u8) -> Phase {
    use sdl3::pointing::{PHASE_BEGAN, PHASE_CANCELLED, PHASE_CHANGED, PHASE_ENDED};
    if bits & PHASE_BEGAN != 0 { Phase::Began }
    else if bits & PHASE_CHANGED != 0 { Phase::Changed }
    else if bits & PHASE_ENDED != 0 { Phase::Ended }
    else if bits & PHASE_CANCELLED != 0 { Phase::Cancelled }
    else { Phase::None }
}

/// One native sample as a gesture, positions divided by `unit` (window coordinates per logical point).
/// Scroll and pointer motion are not gestures here: the pump delivers them.
#[cfg(target_os = "macos")]
pub(crate) fn of(sample: &sdl3::pointing::Sample, unit: f64) -> Option<Gesture> {
    use sdl3::pointing as native;
    let at = (sample.x / unit, sample.y / unit);
    Some(match sample.kind {
        native::MAGNIFY => Gesture::Magnify { at, scale: 1.0 + sample.dx, phase: phase(sample.phase) },
        native::ROTATE => Gesture::Rotate { at, degrees: sample.dx, phase: phase(sample.phase) },
        native::SMART_MAGNIFY => Gesture::SmartMagnify { at },
        native::SWIPE => Gesture::Swipe { at, direction: (sample.dx, sample.dy) },
        native::PRESSURE => Gesture::Pressure { at, pressure: sample.dx, stage: sample.clicks.min(2) as u8 },
        native::LEFT_DOWN => Gesture::Click {
            at,
            count: sample.clicks.clamp(1, 3) as u8,
            modifiers: Modifiers {
                shift: sample.modifiers & 2 != 0,
                control: sample.modifiers & 4 != 0,
                option: sample.modifiers & 8 != 0,
                command: sample.modifiers & 16 != 0,
            },
        },
        _ => return None,
    })
}
