//! What a seat reports before translation to `Event`: evdev codes, millisecond clocks and exact deltas. A window host's
//! `pump_with` hands these over beside the events, for a compositor that forwards them to its own clients.

/// The keyboard's xkb state: depressed, latched and locked modifiers, then the layout group.
pub type Modifiers = [u32; 4];

/// How a keyboard means its modifier keys, where the host can tell.
#[derive(Debug, Copy, Clone, Default, PartialEq, Eq)]
pub enum Keyboard {
    /// As a PC keyboard prints them: Ctrl, the logo key, Alt, Space.
    #[default]
    Pc,
    /// Control, Option, Command, Space. Command sends the logo key's code.
    Apple,
    /// The virtual keyboard of a program that has already given the keys of the others Mac roles.
    Remapped,
}

/// One seat event.
#[derive(Debug, Copy, Clone, PartialEq)]
pub enum Input {
    /// `modifiers` are those in force when the key arrived. A host that learns them separately sends `Modifiers` after it.
    Key { time: u32, key: u32, pressed: bool, modifiers: Modifiers },
    Modifiers(Modifiers),
    /// The keys after this one come from a keyboard of this kind. The first is `Pc` until it says otherwise.
    Keyboard(Keyboard),
    /// Accelerated and unaccelerated deltas and the resulting position in logical points.
    Motion { time_us: u64, position: (f64, f64), delta: (f64, f64), unaccelerated: (f64, f64) },
    Button { time: u32, button: u32, pressed: bool },
    /// Positive is right and down, as the device reports it. `discrete120` counts wheel steps in 120ths.
    Scroll { time: u32, dx: f64, dy: f64, discrete120: (i32, i32), axis: Axis, stop: bool },
}

#[derive(Debug, Copy, Clone, Default, PartialEq, Eq)]
pub enum Axis {
    #[default]
    Wheel,
    Finger,
    Continuous,
}
