//! Keys that arrive with the keyboard's return to the window, which a busy app reads together, against a compositor that this test plays.
#![cfg(target_os = "linux")]
#[path = "common/stand_in.rs"]
mod stand_in;
use input::{Event, Key};
use pxui_wayland::Window;
use stand_in::{Compositor, KEYBOARD, POINTER, PRESSED, open, pump, words};
use std::io::{Seek, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::time::Duration;

const LEFT_SHIFT: u32 = 42;
const E: u32 = 18;
const DEAD_ACUTE: u32 = 40;
const APOSTROPHE: u32 = 41;
const COMPOSE: u32 = 127;
const BACKSPACE: u32 = 14;
/// The evdev codes of the letters.
const LETTERS: [(char, u32); 6] = [('o', 24), ('r', 19), ('c', 46), ('h', 35), ('i', 23), ('d', 32)];

/// A keymap of these letters, whose O types `latin`, and щ in its second layout.
fn keymap(latin: char) -> String {
    let mut codes = String::new();
    let mut symbols = String::new();
    for (letter, code) in LETTERS {
        let types = if letter == 'o' { latin } else { letter };
        codes += &format!("<L{letter}> = {}; ", code + 8);
        let second = if letter == 'o' { ", [Cyrillic_shcha, Cyrillic_SHCHA]" } else { "" };
        symbols += &format!("key <L{letter}> {{ type = \"ALPHABETIC\", [{types}, {}]{second} }}; ", types.to_ascii_uppercase());
    }
    codes += &format!("<DEAD> = {}; <LE> = {}; <APOS> = {}; <COMP> = {}; <BKSP> = {}; ", DEAD_ACUTE + 8, E + 8, APOSTROPHE + 8, COMPOSE + 8, BACKSPACE + 8);
    symbols += "key <DEAD> { type = \"ONE_LEVEL\", [dead_acute] }; key <LE> { type = \"ALPHABETIC\", [e, E] }; \
        key <APOS> { type = \"ONE_LEVEL\", [apostrophe] }; key <COMP> { type = \"ONE_LEVEL\", [Multi_key] }; key <BKSP> { type = \"ONE_LEVEL\", [BackSpace] }; ";
    format!("xkb_keymap {{
        xkb_keycodes \"t\" {{ minimum = 8; maximum = 255; {codes} <LFSH> = {}; }};
        xkb_types \"t\" {{
            type \"ONE_LEVEL\" {{ modifiers = none; level_name[Level1] = \"Any\"; }};
            type \"ALPHABETIC\" {{ modifiers = Shift + Lock; map[Shift] = Level2; map[Lock] = Level2; level_name[Level1] = \"Base\"; level_name[Level2] = \"Caps\"; }};
        }};
        xkb_compat \"t\" {{ interpret Shift_L {{ action = SetMods(modifiers = Shift); }}; }};
        xkb_symbols \"t\" {{ {symbols} key <LFSH> {{ type = \"ONE_LEVEL\", [Shift_L] }}; modifier_map Shift {{ <LFSH> }}; }};
    }};", LEFT_SHIFT + 8)
}

fn code(letter: char) -> u32 { LETTERS.iter().find(|known| known.0 == letter).unwrap().1 }

impl Compositor {
    fn keymap(&self, latin: char) {
        let path = std::env::temp_dir().join(format!("pxui-keymap-{}", std::process::id()));
        let mut file = std::fs::File::create_new(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        file.write_all(keymap(latin).as_bytes()).unwrap();
        file.write_all(&[0]).unwrap();
        let size = file.stream_position().unwrap() as u32;
        // Opened for reading: the window maps it.
        let file = std::fs::File::open(format!("/proc/self/fd/{}", file.as_raw_fd())).unwrap();
        self.send_with(self.id("wl_keyboard"), 0, &words(&[1, size]), file.as_fd());
    }
    fn enter(&self, held: &[u32]) {
        let mut body = words(&[1, self.id("wl_surface"), held.len() as u32 * 4]);
        body.extend(words(held));
        self.send(self.id("wl_keyboard"), 1, &body);
        self.modifiers(u32::from(held.contains(&LEFT_SHIFT)), 0);
    }
    fn leave(&self) { self.send(self.id("wl_keyboard"), 2, &words(&[2, self.id("wl_surface")])); }
    fn key(&self, code: u32, state: u32) { self.send(self.id("wl_keyboard"), 3, &words(&[3, 0, code, state])); }
    fn modifiers(&self, held: u32, layout: u32) { self.send(self.id("wl_keyboard"), 4, &words(&[4, held, 0, 0, layout])); }
    fn types(&self, word: &str) { for letter in word.chars() { self.key(code(letter), PRESSED); self.key(code(letter), 0); } }
    fn plugged(&self, devices: u32) { self.send(self.id("wl_seat"), 0, &words(&[devices])); }
}

/// One read of all that waits, as an app has after it was busy.
fn read(window: &mut Window) -> Vec<Event> {
    let mut events = Vec::new();
    assert!(window.pump(&mut events));
    events
}
fn text(events: &[Event]) -> String { events.iter().filter_map(|e| if let Event::TextInput(text) = e { Some(text.as_str()) } else { None }).collect() }

#[test]
fn the_first_letter_has_its_text_when_a_field_may_take_it() {
    let (mut window, compositor, server) = open("first-letter");
    compositor.keymap('o');
    compositor.send(compositor.id("wl_pointer"), 0, &words(&[1, compositor.id("wl_surface"), 10 << 8, 20 << 8]));
    compositor.enter(&[]);
    read(&mut window);

    // No field has the focus, and nothing says that one could.
    compositor.types("o");
    assert_eq!(text(&read(&mut window)), "");
    // The app has shown that no field has it: its text input is off. The window comes back, and the user types on.
    window.set_text_input(Some(((0, 0, 10, 10), 0))).unwrap();
    compositor.leave();
    assert_eq!(read(&mut window), [Event::FocusLost]);
    window.set_text_input(None).unwrap();
    compositor.enter(&[]);
    compositor.types("orchid");
    assert_eq!(text(&read(&mut window)), "orchid");
    // A click may focus a field too, and so may a shortcut.
    compositor.button(5, PRESSED);
    compositor.button(6, 0);
    compositor.types("orchid");
    assert_eq!(text(&read(&mut window)), "orchid");
    compositor.types("orchid");
    assert_eq!(text(&read(&mut window)), "rchid", "the shortcut itself is no text");

    // Another layout with the return: the first letter is of that one.
    for (layout, latin, typed) in [(1, 'o', "щr"), (0, 'x', "xr")] {
        compositor.leave();
        read(&mut window);
        compositor.keymap(latin);
        compositor.enter(&[]);
        compositor.modifiers(0, layout);
        compositor.types("or");
        assert_eq!(text(&read(&mut window)), typed);
    }
    drop(window);
    server.join().unwrap();
}

/// What a dead accessibility bus leaves behind ends one wait, and then the window sleeps again.
#[test]
fn a_dead_wake_descriptor_does_not_keep_the_window_awake() {
    let (mut window, _compositor, server) = open("dead-wake");
    pump(&mut window);
    let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
    window.set_wake_fd(ours.as_raw_fd());
    drop(theirs);
    let slept = |window: &mut Window| { let start = window.time(); window.wait(Some(start + 0.05)); window.time() - start >= 0.05 };
    assert_eq!([slept(&mut window), slept(&mut window)], [false, true]);
    drop(window);
    server.join().unwrap();
}

#[test]
fn keys_give_their_text_without_an_input_method() {
    let (mut window, compositor, server) = open("key-text");
    compositor.keymap('o');
    compositor.enter(&[]);
    read(&mut window);
    window.set_text_input(None).unwrap();
    compositor.types("o");
    assert_eq!(text(&read(&mut window)), "", "no field has the focus");
    window.set_key_text(true).unwrap();
    compositor.types("o");
    assert_eq!(text(&read(&mut window)), "o");
    compositor.types("orchid");
    assert_eq!(text(&read(&mut window)), "orchid");
    window.set_key_text(false).unwrap();
    compositor.types("o");
    assert_eq!(text(&read(&mut window)), "");
    // A field takes over, and what turns it off turns off the plain keys too.
    window.set_key_text(true).unwrap();
    window.set_text_input(Some(((0, 0, 10, 10), 0))).unwrap();
    window.set_text_input(None).unwrap();
    compositor.types("o");
    assert_eq!(text(&read(&mut window)), "");
    drop(window);
    server.join().unwrap();
}

/// A password field takes no input method, and an ordinary one may have none running: dead keys and compose sequences type in
/// both all the same.
#[test]
fn dead_keys_and_compose_type_without_an_input_method() {
    for ordinary in [false, true] { dead_keys_and_compose_type(ordinary); }
}

fn dead_keys_and_compose_type(ordinary: bool) {
    let (mut window, compositor, server) = open(if ordinary { "compose-text" } else { "compose-keys" });
    compositor.keymap('o');
    compositor.enter(&[]);
    read(&mut window);
    if ordinary { window.set_text_input(Some(((0, 0, 10, 10), 0))).unwrap() } else { window.set_key_text(true).unwrap() }
    let press = |codes: &[u32]| for code in codes { compositor.key(*code, PRESSED); compositor.key(*code, 0); };
    let mut typed = |codes: &[u32]| {
        press(codes);
        text(&read(&mut window))
    };
    assert_eq!(typed(&[DEAD_ACUTE]), "");
    assert_eq!(typed(&[E]), "é");
    assert_eq!(typed(&[E]), "e");
    assert_eq!(typed(&[COMPOSE, APOSTROPHE, E]), "é");
    assert_eq!(typed(&[DEAD_ACUTE, code('o'), DEAD_ACUTE, code('c')]), "óć");
    assert_eq!(typed(&[DEAD_ACUTE, code('d')]), "", "a sequence there is not types nothing");
    assert_eq!(typed(&[code('d')]), "d");
    assert_eq!(typed(&[DEAD_ACUTE, BACKSPACE, E]), "e");
    // It took back the dead key and nothing else.
    typed(&[DEAD_ACUTE]);
    for deletes in [false, true] {
        press(&[BACKSPACE]);
        assert_eq!(read(&mut window).contains(&Event::KeyPressed(Key::Backspace)), deletes);
    }
    let mut typed = |codes: &[u32]| {
        press(codes);
        text(&read(&mut window))
    };
    // What was begun elsewhere does not end here.
    typed(&[DEAD_ACUTE]);
    compositor.button(1, PRESSED);
    compositor.button(2, 0);
    assert_eq!(typed(&[E]), "e");
    typed(&[DEAD_ACUTE]);
    compositor.leave();
    read(&mut window);
    compositor.enter(&[]);
    press(&[E]);
    assert_eq!(text(&read(&mut window)), "e");
    drop(window);
    server.join().unwrap();
}

/// A web page is told of composing, so it gets what an input method would say.
#[test]
fn a_compose_preview_shows_what_the_window_composes() {
    let (mut window, compositor, server) = open("preview");
    compositor.keymap('o');
    compositor.enter(&[]);
    read(&mut window);
    window.set_key_text(true).unwrap();
    window.set_compose_preview(true);
    let told = |window: &mut Window, codes: &[u32]| {
        for code in codes {
            compositor.key(*code, PRESSED);
            compositor.key(*code, 0);
        }
        let heard = read(window).into_iter().filter_map(|event| match event {
            Event::TextEditing { text, start, .. } => Some(format!("{}@{start}", text.as_str())),
            Event::TextInput(text) => Some(text.as_str().to_owned()),
            _ => None,
        });
        heard.collect::<Vec<_>>()
    };
    let mut typed = |codes: &[u32]| told(&mut window, codes);
    assert_eq!(typed(&[DEAD_ACUTE]), ["´@1"]);
    assert_eq!(typed(&[E]), ["é"]);
    assert_eq!(typed(&[COMPOSE, APOSTROPHE]), ["·@1", "'@1"]);
    assert_eq!(typed(&[E]), ["é"]);
    assert_eq!(typed(&[DEAD_ACUTE, code('d')]), ["´@1", "@0"], "the key that does not fit only ends it");
    assert_eq!(typed(&[code('d')]), ["d"]);
    assert_eq!(typed(&[DEAD_ACUTE, BACKSPACE]), ["´@1", "@0"], "Backspace takes it back and ends it");
    assert_eq!(typed(&[E]), ["e"]);
    assert_eq!(typed(&[DEAD_ACUTE]), ["´@1"]);
    compositor.button(1, PRESSED);
    compositor.button(2, 0);
    assert_eq!(typed(&[E]), ["@0", "e"]);
    // Turned off with a sequence shown, as for a lock, the sequence is gone and nothing more is told of composing.
    assert_eq!(typed(&[DEAD_ACUTE]), ["´@1"]);
    window.set_compose_preview(false);
    assert_eq!(told(&mut window, &[E]), ["e"]);
    assert!(told(&mut window, &[DEAD_ACUTE]).is_empty());
    drop(window);
    server.join().unwrap();
}

#[test]
fn a_key_held_as_the_keyboard_comes_is_not_typed_here() {
    let (mut window, compositor, server) = open("held-key");
    compositor.keymap('o');
    compositor.send(compositor.id("wl_keyboard"), 5, &words(&[100, 10]));
    let o = Key::KeyChar('o');
    compositor.enter(&[code('o')]);
    assert_eq!(read(&mut window), [Event::FocusGained]);
    window.set_text_input(Some(((0, 0, 10, 10), 0))).unwrap();
    std::thread::sleep(Duration::from_millis(40));
    compositor.key(code('o'), 0);
    assert_eq!(read(&mut window), [Event::KeyReleased(o)], "it was pressed in another window: neither text nor repeats");

    // A Shift held along counts for the key pressed with it.
    compositor.leave();
    compositor.enter(&[LEFT_SHIFT]);
    compositor.key(code('o'), PRESSED);
    compositor.key(code('o'), 0);
    let typed = [Event::KeyPressed(Key::Shift), Event::KeyPressed(o), Event::TextInput("O".into()), Event::KeyReleased(o), Event::KeyReleased(Key::Shift)];
    assert_eq!(read(&mut window), [&[Event::FocusLost, Event::FocusGained][..], &typed].concat());

    // A keyboard pulled out with a key held: no release comes, and the key does not repeat for ever.
    compositor.modifiers(0, 0);
    compositor.key(code('o'), PRESSED);
    let old = compositor.id("wl_keyboard");
    compositor.plugged(POINTER);
    assert_eq!(read(&mut window), [Event::KeyPressed(o), Event::TextInput("o".into()), Event::FocusLost]);
    window.set_text_input(None).unwrap();
    std::thread::sleep(Duration::from_millis(40));
    assert_eq!(read(&mut window), []);
    // The next one, whose first letter comes with it.
    compositor.plugged(POINTER | KEYBOARD);
    pump(&mut window);
    while compositor.id("wl_keyboard") == old { std::thread::sleep(Duration::from_millis(1)); }
    compositor.keymap('o');
    compositor.enter(&[]);
    compositor.types("orchid");
    assert_eq!(text(&read(&mut window)), "orchid");
    // Pulled out while another window has the keyboard, it takes nothing from this one.
    compositor.leave();
    compositor.plugged(POINTER);
    assert_eq!(read(&mut window), [Event::FocusLost]);
    drop(window);
    server.join().unwrap();
}
