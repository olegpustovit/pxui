//! A link dragged out of a window, against a compositor that this test plays itself on the wire: no real one can be told to click.
#![cfg(target_os = "linux")]
use input::{Event, MouseButton};
use pxui_wayland::Window;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[repr(C)]
struct Bytes { at: *const u8, len: usize }
#[repr(C)]
struct Message { name: *const u8, name_len: u32, bytes: *const Bytes, count: usize, control: *const Descriptor, control_len: usize, flags: i32 }
#[repr(C, align(8))]
struct Descriptor { len: usize, level: i32, kind: i32, fd: i32 }
unsafe extern "C" { fn sendmsg(socket: i32, message: *const Message, flags: i32) -> isize; }

const GLOBALS: [(&str, u32); 4] = [("wl_compositor", 4), ("xdg_wm_base", 1), ("wl_seat", 5), ("wl_data_device_manager", 3)];
const PRESSED: u32 = 1;
const LEFT: u32 = 0x110;

#[derive(Default)]
struct Seen { of: HashMap<u32, &'static str>, ids: HashMap<&'static str, u32>, source: u32, offers: Vec<String>, drags: Vec<u32>, destroyed: Vec<u32>, let_go: usize, accepted: Vec<bool>, configured: bool }

#[derive(Clone)]
struct Compositor { socket: Arc<UnixStream>, seen: Arc<Mutex<Seen>> }

fn string(text: &str) -> Vec<u8> {
    let mut out = (text.len() as u32 + 1).to_ne_bytes().to_vec();
    out.extend(text.as_bytes());
    out.resize(out.len() + 4 - text.len() % 4, 0);
    out
}
fn words(values: &[u32]) -> Vec<u8> { values.iter().flat_map(|v| v.to_ne_bytes()).collect() }
fn word(bytes: &[u8], at: usize) -> u32 { u32::from_ne_bytes(bytes[at * 4..][..4].try_into().unwrap()) }
fn text(bytes: &[u8]) -> String { String::from_utf8(bytes[4..][..word(bytes, 0) as usize - 1].to_vec()).unwrap() }

impl Compositor {
    fn send(&self, object: u32, event: u32, body: &[u8]) {
        let mut message = words(&[object, (body.len() as u32 + 8) << 16 | event]);
        message.extend(body);
        (&*self.socket).write_all(&message).unwrap();
    }
    fn id(&self, interface: &str) -> u32 { self.seen.lock().unwrap().ids[interface] }
    fn button(&self, serial: u32, state: u32) {
        let pointer = self.id("wl_pointer");
        self.send(pointer, 3, &words(&[serial, 0, LEFT, state]));
        self.send(pointer, 5, &[]);
    }
    /// The target of the drag asks for its data as `mime`.
    fn ask(&self, mime: &str, pipe: std::io::PipeWriter) {
        let mut body = words(&[self.seen.lock().unwrap().source, 0]);
        body.extend(string(mime));
        let size = body.len() as u32;
        body[4..8].copy_from_slice(&(size << 16 | 1).to_ne_bytes());
        let descriptor = Descriptor { len: 20, level: 1, kind: 1, fd: pipe.as_raw_fd() };
        let message = Message { name: std::ptr::null(), name_len: 0, bytes: &Bytes { at: body.as_ptr(), len: body.len() }, count: 1, control: &descriptor, control_len: 24, flags: 0 };
        assert_eq!(unsafe { sendmsg(self.socket.as_raw_fd(), &message, 0) }, body.len() as isize);
    }
    fn source_event(&self, event: u32) { let source = self.seen.lock().unwrap().source; self.send(source, event, &[]); }

    fn serve(self) {
        let mut header = [0; 8];
        while (&*self.socket).read_exact(&mut header).is_ok() {
            let (object, request) = (word(&header, 0), word(&header, 1));
            let mut body = vec![0; (request >> 16) as usize - 8];
            (&*self.socket).read_exact(&mut body).unwrap();
            self.request(object, request & 0xffff, &body);
        }
    }
    fn request(&self, object: u32, request: u32, body: &[u8]) {
        let mut seen = self.seen.lock().unwrap();
        let interface = if object == 1 { "wl_display" } else { seen.of.get(&object).copied().unwrap_or("") };
        let made = match (interface, request) {
            ("wl_display", 0) => { drop(seen); return self.send(word(body, 0), 0, &words(&[0])); }
            ("wl_display", 1) => {
                for (name, (interface, version)) in GLOBALS.iter().enumerate() {
                    self.send(word(body, 0), 0, &[words(&[name as u32]), string(interface), words(&[*version])].concat());
                }
                "wl_registry"
            }
            ("wl_registry", 0) => {
                let (name, id) = (GLOBALS[word(body, 0) as usize].0, word(body, body.len() / 4 - 1));
                seen.of.insert(id, name);
                seen.ids.insert(name, id);
                if name == "wl_seat" { self.send(id, 0, &words(&[1])); }
                return;
            }
            ("wl_compositor", 0) => "wl_surface",
            ("wl_surface", 6) => {
                if let (false, Some(&surface), Some(&toplevel)) = (seen.configured, seen.ids.get("xdg_surface"), seen.ids.get("xdg_toplevel")) {
                    seen.configured = true;
                    self.send(toplevel, 0, &words(&[0, 0, 0]));
                    self.send(surface, 0, &words(&[1]));
                }
                return;
            }
            ("xdg_wm_base", 2) => "xdg_surface",
            ("xdg_surface", 1) => "xdg_toplevel",
            ("wl_seat", 0) => "wl_pointer",
            ("wl_data_device_manager", 0) => { seen.source = word(body, 0); seen.offers.clear(); "wl_data_source" }
            ("wl_data_device_manager", 1) => "wl_data_device",
            ("wl_data_source", 0) => { seen.offers.push(text(body)); return; }
            ("wl_data_source", 1) => { seen.destroyed.push(object); return; }
            ("wl_data_device", 0) => { assert_eq!((word(body, 0), word(body, 1)), (seen.source, seen.ids["wl_surface"])); seen.drags.push(word(body, 3)); return; }
            ("wl_data_offer", 0) => { seen.accepted.push(word(body, 1) != 0); return; }
            ("wl_data_offer", 2) => { seen.let_go += 1; return; }
            _ => return,
        };
        seen.of.insert(word(body, 0), made);
        seen.ids.entry(made).or_insert(word(body, 0));
    }
}

/// What the window tells of within a moment, enough for messages both ways.
fn pump(window: &mut Window) -> Vec<Event> {
    let mut events = Vec::new();
    for _ in 0..5 {
        assert!(window.pump(&mut events));
        std::thread::sleep(Duration::from_millis(4));
    }
    events
}
fn press(window: &mut Window, compositor: &Compositor, serial: u32) {
    compositor.button(serial, PRESSED);
    assert!(pump(window).iter().any(|e| matches!(e, Event::PointerPressed(MouseButton::LeftButton, _))));
}
const LINK: &str = "https://example.org/a?b=c";
const CANCELLED: Event = Event::PointerCancelled(MouseButton::LeftButton);

#[test]
fn a_link_is_dragged_out_of_a_window() {
    let path = std::env::temp_dir().join(format!("pxui-uri-drag-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).unwrap();
    // SAFETY: this program's only test, before it starts a thread.
    unsafe { std::env::set_var("WAYLAND_DISPLAY", &path) };
    let (hand, taken) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let compositor = Compositor { socket: Arc::new(listener.accept().unwrap().0), seen: Default::default() };
        hand.send(compositor.clone()).unwrap();
        compositor.serve();
    });
    let mut window = Window::open("drag", 100, 80).unwrap();
    std::fs::remove_file(&path).unwrap();
    let compositor = taken.recv().unwrap();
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

    // Over the window itself, a link is no file.
    let offer = 0xff00_0000;
    compositor.seen.lock().unwrap().of.insert(offer, "wl_data_offer");
    compositor.send(device, 0, &words(&[offer]));
    compositor.send(offer, 0, &string("text/uri-list"));
    compositor.send(device, 1, &words(&[8, surface, 0, 0, offer]));
    assert_eq!(pump(&mut window), []);
    // Its offer stays while the drag is over the window: wlroots ends a drag whose offer is destroyed.
    assert!(seen(&|s| s.accepted == [false] && s.let_go == 0));
    compositor.send(device, 2, &[]);
    assert_eq!(pump(&mut window), []);
    assert!(seen(&|s| s.let_go == 1));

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
