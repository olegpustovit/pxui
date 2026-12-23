//! A link dragged out of a window, against a compositor that this test plays itself.
#![cfg(target_os = "linux")]
#[path = "common/stand_in.rs"]
mod stand_in;
use input::{Event, MouseButton};
use pxui_wayland::Window;
use stand_in::{Compositor, PRESSED, Seen, open, pump, string, words};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;

fn press(window: &mut Window, compositor: &Compositor, serial: u32) {
    compositor.button(serial, PRESSED);
    assert!(pump(window).iter().any(|e| matches!(e, Event::PointerPressed(MouseButton::LeftButton, _))));
}
const LINK: &str = "https://example.org/a?b=c";
const CANCELLED: Event = Event::PointerCancelled(MouseButton::LeftButton);

#[test]
fn a_link_is_dragged_out_of_a_window() {
    let (mut window, compositor, server) = open("drag");
    let (surface, device) = (compositor.id("wl_surface"), compositor.id("wl_data_device"));
    compositor.send(compositor.id("wl_pointer"), 0, &words(&[1, surface, 10 << 8, 20 << 8]));
    pump(&mut window);

    assert!(!window.start_uri_drag(LINK), "no button is held");
    press(&mut window, &compositor, 7);
    for wrong in ["", "https://a\r\nhttps://b", &"x".repeat(8193)] { assert!(!window.start_uri_drag(wrong)); }
    assert!(window.start_uri_drag(LINK));
    assert!(!window.start_uri_drag(LINK), "one at a time");
    assert_eq!(pump(&mut window), [CANCELLED], "the compositor keeps the release");
    let seen = |look: &dyn Fn(&Seen) -> bool| look(&compositor.seen.lock().unwrap());
    assert!(seen(&|s| s.drags == [7] && s.offers.iter().any(|m| m == "text/uri-list") && s.offers.iter().any(|m| m == "text/plain")));

    // Over the window itself, a link is no file. Its offer stays until the drag leaves or drops: wlroots ends a drag whose offer is destroyed.
    for (offer, end) in [(0xff00_0000, 2), (0xff00_0001, 4)] {
        compositor.seen.lock().unwrap().of.insert(offer, "wl_data_offer");
        compositor.send(device, 0, &words(&[offer]));
        compositor.send(offer, 0, &string("text/uri-list"));
        compositor.send(device, 1, &words(&[8, surface, 0, 0, offer]));
        assert_eq!(pump(&mut window), []);
        assert!(seen(&|s| s.accepted.len() == s.let_go + 1));
        compositor.send(device, end, &[]);
        assert_eq!(pump(&mut window), []);
        assert!(seen(&|s| s.accepted.len() == s.let_go && !s.accepted.contains(&true)));
    }

    // The target reads late, from a pipe that is still full, and the next press comes before it is done.
    compositor.source_event(3);
    let (mut reader, writer) = std::io::pipe().unwrap();
    // The same pipe opened again without blocking (O_NONBLOCK), so as to fill it whatever its size.
    let mut filling = std::fs::OpenOptions::new().write(true).custom_flags(0o4000).open(format!("/proc/self/fd/{}", writer.as_raw_fd())).unwrap();
    let mut full = 0;
    while let Ok(more) = filling.write(&[b'.'; 512]) { full += more; }
    drop(filling);
    compositor.ask("text/uri-list", writer);
    let (mut plain, writer) = std::io::pipe().unwrap();
    compositor.ask("text/plain", writer);
    compositor.button(9, PRESSED);
    compositor.button(10, 0);
    assert_eq!(pump(&mut window).len(), 2);
    assert_eq!(window.take_uri_drag_result(), None, "its target is not done");
    let mut got = String::new();
    plain.read_to_string(&mut got).unwrap();
    assert_eq!(got, LINK);
    compositor.source_event(4);
    pump(&mut window);
    assert_eq!((window.take_uri_drag_result(), window.take_uri_drag_result()), (Some(true), None));
    // What it asked for still arrives.
    reader.read_exact(&mut vec![0; full]).unwrap();
    pump(&mut window);
    got.clear();
    reader.read_to_string(&mut got).unwrap();
    assert_eq!(got, format!("{LINK}\r\n"));

    // Called off; the target is gone before it reads.
    press(&mut window, &compositor, 11);
    assert!(window.start_uri_drag(LINK));
    pump(&mut window);
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    compositor.ask("text/uri-list", writer);
    compositor.source_event(2);
    pump(&mut window);
    assert_eq!(window.take_uri_drag_result(), Some(false));

    // Refused without a word, which shows when the button goes on.
    press(&mut window, &compositor, 12);
    assert!(window.start_uri_drag(LINK));
    pump(&mut window);
    assert_eq!(window.take_uri_drag_result(), None);
    compositor.button(13, 0);
    pump(&mut window);
    assert_eq!(window.take_uri_drag_result(), Some(false));
    assert!(!window.start_uri_drag(LINK), "the button is up");

    // Dropped, and the target never says that it is done: the next drag goes ahead.
    for serial in [14, 15] {
        press(&mut window, &compositor, serial);
        assert!(window.start_uri_drag(LINK));
        pump(&mut window);
        compositor.source_event(3);
        pump(&mut window);
    }
    assert!(seen(&|s| s.drags == [7, 11, 12, 14, 15] && s.destroyed.len() == 4));

    // The window closes under a drag.
    press(&mut window, &compositor, 16);
    assert!(window.start_uri_drag(LINK));
    drop(window);
    server.join().unwrap();
    assert!(seen(&|s| s.drags.len() == 6 && s.destroyed.len() == 6));
}
