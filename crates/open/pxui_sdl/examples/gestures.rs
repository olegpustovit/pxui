//! Prints the native gestures of a window as they arrive: pinch with its phases and anchor, rotation,
//! smart zoom, swipe, pressure and click counts, next to the scroll phases the pump delivers.
//! Run it and use the trackpad over the window: `cargo run -p pxui_sdl --example gestures`.
//! This is also the manual check for what synthetic events cannot prove: real fingers on real hardware.
use pxui_sdl::Window;

fn main() {
    if let Err(error) = pxui_sdl::configure_native_process() {
        eprintln!("gestures: {error}");
        return;
    }
    let mut window = match Window::open("pxui gestures: pinch, rotate, double-tap with two fingers, scroll", 720, 480) {
        Ok(window) => window,
        Err(error) => {
            eprintln!("gestures: {error}");
            return;
        }
    };
    let (mut events, mut gestures) = (Vec::with_capacity(256), Vec::with_capacity(256));
    loop {
        events.clear();
        gestures.clear();
        if !window.pump(&mut events) {
            break;
        }
        window.gestures(&mut gestures);
        for event in &events {
            match event {
                input::Event::TrackpadScrolled { delta, phase, .. } => println!("scroll   {phase:?} {:.1} {:.1}", delta.0, delta.1),
                input::Event::Scrolled(delta) => println!("wheel    {:.1} {:.1}", delta.0, delta.1),
                input::Event::KeyPressed(key) => println!("key      {key:?}"),
                _ => {}
            }
        }
        for gesture in &gestures {
            println!("gesture  {gesture:?}");
        }
        window.wait(None);
    }
    let _ = window.destroy();
}
