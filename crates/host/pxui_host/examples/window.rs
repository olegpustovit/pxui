//! The whole loop of a desktop app on PXUI: a resizable window, the system's light or dark appearance, input, one
//! frame of widgets, the platform's requests, drawing, and sleeping until there is something to do.
//! Run it with `cargo run -p pxui_host --example window`. The app-authoring guide
//! (`crates/public/pxui/src/guide/SKILL.md`, "Windows and the frame loop") names these steps.

#[cfg(target_os = "macos")]
extern "C" fn wake() {
    // called by the system when a preference changes, on any thread: only wake the loop
    pxui_sdl::wake();
}

/// The app's theme for an appearance: the kit's tokens, with the panel and text colours of the mode.
#[cfg(target_os = "macos")]
fn theme(dark: bool) -> pxui::ThemeHandle {
    let mut tokens = pxui::theme::Tokens::DEFAULT;
    tokens.dark = dark;
    if dark {
        tokens.panel = pxui::Rgba::rgb(28, 28, 30);
        tokens.foreground = pxui::Rgba::rgb(235, 235, 240);
    }
    pxui::ThemeHandle::from_tokens(tokens)
}

#[cfg(target_os = "macos")]
fn run() -> Result<(), String> {
    use pxui::{FrameIn, Label, Node, Size, Ui, UiDesc};
    use pxui_host::{Events, Graphics, Platform, Window};
    let failed = |error: pxui::Error| format!("{error:?}");

    // A window opens at a fixed size; a document window is resizable, which also gives it zoom and full screen.
    let mut window = Window::open("PXUI window", 960, 640)?;
    window.set_resizable(true)?;
    let mut ui = Ui::new(&UiDesc::DEFAULT).map_err(failed)?;
    let mut graphics = Graphics::open(&mut window, &mut ui).map_err(failed)?;
    let preferences = window.preferences(wake).ok();
    let system_dark = |preferences: &Option<pxui_sdl::Preferences>| preferences.as_ref().is_some_and(|p| p.snapshot().appearance == 2);
    let mut dark = system_dark(&preferences);
    ui.set_theme(&theme(dark)).map_err(failed)?;

    let (mut platform, mut encoded, mut events) = (Platform::default(), Events::default(), Vec::new());
    let (mut ratio, mut count, mut note) = (0.3f32, 0u32, String::new());
    loop {
        // 1. input: this window's events since the last pump; false once it closed
        events.clear();
        if !platform.pump(&mut window, &mut events).map_err(failed)? {
            break;
        }
        if system_dark(&preferences) != dark {
            dark = !dark;
            ui.set_theme(&theme(dark)).map_err(failed)?;
        }
        // 2. one frame: the size in points, the pixels per point and the time, every frame (a resize needs no more)
        let (width, height) = window.size();
        let input = FrameIn::new(width as f32, height as f32).scale(window.scale() as f32).time(window.time()).events(encoded.encode(&events));
        ui.frame(&input, &mut |ui: &mut Ui| {
            let split = ui.split("shell", ratio, &pxui::Split::DEFAULT.min_a(160.0).min_b(240.0), &mut |ui| {
                if ui.button("count", "Count", &pxui::Button::DEFAULT).clicked {
                    count += 1;
                }
                ui.label_fmt(format_args!("{count} clicks"), Label::BODY);
            }, &mut |ui| {
                if let Some(text) = ui.text_field("note", &note, &pxui::TextField::DEFAULT.name("Note")).changed {
                    note = text.to_owned();
                }
                ui.scroll_view("page", Node::column().h(Size::Grow), |ui| {
                    ui.label("Drag the divider, resize the window, type in the field.", Label::BODY.wrap());
                });
            });
            if let Some(dragged) = split.ratio {
                ratio = dragged;
            }
        }).map_err(failed)?;
        // 3. what the frame asked of the system: cursor, clipboard, the text input area of a focused field
        platform.apply(&mut window, &ui).map_err(failed)?;
        // 4. draw, then sleep until input arrives or pxui wants its next frame (an animation, the caret)
        graphics.draw(&mut window, &ui, None).map_err(failed)?;
        window.wait(ui.repaint_at());
    }
    drop(preferences);
    graphics.close().map_err(failed)?;
    window.destroy()
}

#[cfg(target_os = "macos")]
fn main() {
    if let Err(error) = run() {
        eprintln!("window: {error}");
    }
}

#[cfg(not(target_os = "macos"))]
fn main() {}
