//! A compositor that a test plays itself on the wire: no real one can be told to click, or to send what it sends at a given moment.
#![allow(dead_code)]
use input::Event;
use pxui_wayland::Window;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

#[repr(C)]
struct Bytes { at: *const u8, len: usize }
#[repr(C)]
struct Message { name: *const u8, name_len: u32, bytes: *const Bytes, count: usize, control: *const Descriptor, control_len: usize, flags: i32 }
#[repr(C, align(8))]
struct Descriptor { len: usize, level: i32, kind: i32, fd: i32 }
unsafe extern "C" { fn sendmsg(socket: i32, message: *const Message, flags: i32) -> isize; }

const GLOBALS: [(&str, u32); 4] = [("wl_compositor", 4), ("xdg_wm_base", 1), ("wl_seat", 5), ("wl_data_device_manager", 3)];
pub const PRESSED: u32 = 1;
pub const POINTER: u32 = 1;
pub const KEYBOARD: u32 = 2;
const LEFT: u32 = 0x110;

#[derive(Default)]
pub struct Seen { pub of: HashMap<u32, &'static str>, pub ids: HashMap<&'static str, u32>, source: u32, pub offers: Vec<String>, pub drags: Vec<u32>, pub destroyed: Vec<u32>, pub let_go: usize, pub accepted: Vec<bool>, configured: bool }

#[derive(Clone)]
pub struct Compositor { socket: Arc<UnixStream>, pub seen: Arc<Mutex<Seen>> }

pub fn string(text: &str) -> Vec<u8> {
    let mut out = (text.len() as u32 + 1).to_ne_bytes().to_vec();
    out.extend(text.as_bytes());
    out.resize(out.len() + 4 - text.len() % 4, 0);
    out
}
pub fn words(values: &[u32]) -> Vec<u8> { values.iter().flat_map(|v| v.to_ne_bytes()).collect() }
fn word(bytes: &[u8], at: usize) -> u32 { u32::from_ne_bytes(bytes[at * 4..][..4].try_into().unwrap()) }
fn text(bytes: &[u8]) -> String { String::from_utf8(bytes[4..][..word(bytes, 0) as usize - 1].to_vec()).unwrap() }

impl Compositor {
    pub fn send(&self, object: u32, event: u32, body: &[u8]) {
        let mut message = words(&[object, (body.len() as u32 + 8) << 16 | event]);
        message.extend(body);
        (&*self.socket).write_all(&message).unwrap();
    }
    pub fn id(&self, interface: &str) -> u32 { self.seen.lock().unwrap().ids[interface] }
    pub fn button(&self, serial: u32, state: u32) {
        let pointer = self.id("wl_pointer");
        self.send(pointer, 3, &words(&[serial, 0, LEFT, state]));
        self.send(pointer, 5, &[]);
    }
    pub fn send_with(&self, object: u32, event: u32, body: &[u8], fd: BorrowedFd<'_>) {
        let mut bytes = words(&[object, (body.len() as u32 + 8) << 16 | event]);
        bytes.extend(body);
        let descriptor = Descriptor { len: 20, level: 1, kind: 1, fd: fd.as_raw_fd() };
        let message = Message { name: std::ptr::null(), name_len: 0, bytes: &Bytes { at: bytes.as_ptr(), len: bytes.len() }, count: 1, control: &descriptor, control_len: 24, flags: 0 };
        assert_eq!(unsafe { sendmsg(self.socket.as_raw_fd(), &message, 0) }, bytes.len() as isize);
    }
    /// The target of the drag asks for its data as `mime`.
    pub fn ask(&self, mime: &str, pipe: std::io::PipeWriter) {
        let source = self.seen.lock().unwrap().source;
        self.send_with(source, 1, &string(mime), pipe.as_fd());
    }
    pub fn source_event(&self, event: u32) { let source = self.seen.lock().unwrap().source; self.send(source, event, &[]); }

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
                if name == "wl_seat" { self.send(id, 0, &words(&[POINTER | KEYBOARD])); }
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
            ("wl_seat", 1) => "wl_keyboard",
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
        // The first of its kind, but the keyboard plugged in last.
        if made == "wl_keyboard" { seen.ids.insert(made, word(body, 0)); } else { seen.ids.entry(made).or_insert(word(body, 0)); }
    }
}

/// A window reaches its compositor by `WAYLAND_DISPLAY`, which is the whole process's: two tests at once would connect to
/// each other's, and both wait for ever. So the test that first opens one keeps the others out until its thread ends. A
/// runner with one thread runs every test on the same one, which already has the turn.
fn take_turns() {
    static TURN: Mutex<()> = Mutex::new(());
    thread_local!(static HELD: std::cell::OnceCell<MutexGuard<'static, ()>> = const { std::cell::OnceCell::new() });
    HELD.with(|held| {
        held.get_or_init(|| TURN.lock().unwrap_or_else(PoisonError::into_inner));
    });
}

/// A window on a compositor of its own, whose thread ends with the window.
pub fn open(title: &str) -> (Window, Compositor, std::thread::JoinHandle<()>) {
    take_turns();
    let path = std::env::temp_dir().join(format!("pxui-{title}-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).unwrap();
    // SAFETY: the tests that open a window take turns, and nothing else of theirs changes the environment.
    unsafe { std::env::set_var("WAYLAND_DISPLAY", &path) };
    let (hand, taken) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let compositor = Compositor { socket: Arc::new(listener.accept().unwrap().0), seen: Default::default() };
        hand.send(compositor.clone()).unwrap();
        compositor.serve();
    });
    let window = Window::open(title, 100, 80).unwrap();
    std::fs::remove_file(&path).unwrap();
    (window, taken.recv().unwrap(), server)
}

/// What the window tells of within a moment, enough for messages both ways.
pub fn pump(window: &mut Window) -> Vec<Event> {
    let mut events = Vec::new();
    for _ in 0..5 {
        assert!(window.pump(&mut events));
        std::thread::sleep(Duration::from_millis(4));
    }
    events
}
