//! The desktop's side of `org.freedesktop.ScreenSaver`: programs that keep the display on by the bus, as browsers do for a film or
//! a call and the portal does for programs in a sandbox. All bus I/O stays on one thread asleep in poll.
use super::{CLOSED, Conn, DBUS, Msg, SIGNAL, METHOD_RETURN, ERROR, sleep, stay};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};

const NAME: &str = "org.freedesktop.ScreenSaver";
const PATHS: [&str; 2] = ["/org/freedesktop/ScreenSaver", "/ScreenSaver"];
const HELD: usize = 64;
const HELD_PER_PROGRAM: usize = 16;

/// Whether a program asks for the display to stay on. Dropping it gives the name back.
pub struct Awake { held: Arc<AtomicBool>, _signal: UnixStream }

impl Awake {
    /// Serves the session's own desktop on the bus at `address` (`None`: the session bus), as soon as there is one and once a
    /// service that is already there ends. Returns at once; `wake` runs on the bus thread when `held` changed.
    pub fn serve_next(address: Option<&str>, wake: Box<dyn Fn() + Send>) -> std::io::Result<Awake> {
        let (signal, listen) = UnixStream::pair()?;
        listen.set_nonblocking(true)?;
        let held = Arc::new(AtomicBool::new(false));
        let (told, address) = (held.clone(), address.map(str::to_owned));
        std::thread::Builder::new().name("awake".to_owned()).spawn(move || {
            let tell = |now: bool| if told.swap(now, Ordering::AcqRel) != now { wake() };
            // A program that was there when the bus went is not there any more.
            let _ = stay(address.as_deref(), &listen, &mut |conn| run(conn, &listen, &tell), &mut |_| tell(false));
        })?;
        Ok(Awake { held, _signal: signal })
    }

    pub fn held(&self) -> bool { self.held.load(Ordering::Acquire) }
}

fn rule(program: &str) -> String { format!("type='signal',sender='{DBUS}',interface='{DBUS}',member='NameOwnerChanged',arg0='{program}'") }

fn run(conn: Conn, listen: &UnixStream, tell: &dyn Fn(bool)) -> Result<(), String> {
    conn.limit(1 << 20);
    let mut request = Msg::call(DBUS, "/org/freedesktop/DBus", DBUS, "RequestName");
    request.s(NAME).u(0);
    conn.call(request, 5000)?;
    // Each hold's number and the program it is of.
    let mut holds: Vec<(u32, String)> = Vec::new();
    let mut last = 0u32;
    loop {
        match conn.pop() {
            Ok(Some(mut m)) => {
                match m.kind() {
                    METHOD_RETURN | ERROR => {}
                    SIGNAL => if m.member() == "NameOwnerChanged" && m.interface() == DBUS && let Some(gone) = m.read_str().map(str::to_owned) {
                        let before = holds.len();
                        holds.retain(|(_, program)| *program != gone);
                        if holds.len() != before { forget(&conn, &gone); }
                    },
                    _ => {
                        let answer = serve(&conn, &mut m, &mut holds, &mut last);
                        if m.wants_reply() { conn.send(answer); }
                    }
                }
                tell(!holds.is_empty());
                continue;
            }
            Ok(None) => {}
            Err(()) => return Err(CLOSED.to_owned()),
        }
        if !sleep(&conn, listen, None)? { return Ok(()); }
    }
}

/// Hears when it leaves. It may have left already.
fn follow(conn: &Conn, program: &str) -> bool {
    let mut there = Msg::call(DBUS, "/org/freedesktop/DBus", DBUS, "NameHasOwner");
    there.s(program);
    conn.add_match(&rule(program)).is_ok() && conn.call(there, 2000).is_ok_and(|mut m| m.read_bool() == Some(true))
}

fn forget(conn: &Conn, program: &str) {
    let mut remove = Msg::call(DBUS, "/org/freedesktop/DBus", DBUS, "RemoveMatch");
    remove.s(&rule(program));
    conn.send(remove);
}

fn serve(conn: &Conn, call: &mut Msg, holds: &mut Vec<(u32, String)>, last: &mut u32) -> Msg {
    const INVALID: &str = "org.freedesktop.DBus.Error.InvalidArgs";
    if !PATHS.contains(&call.path()) { return call.refuse("org.freedesktop.DBus.Error.UnknownObject", "no such object"); }
    let (iface, member, sender) = (call.interface().to_owned(), call.member().to_owned(), call.sender().to_owned());
    match (iface.as_str(), member.as_str()) {
        (NAME | "", "Inhibit") => {
            if call.read_str().is_none() || call.read_str().is_none() { return call.refuse(INVALID, "expected ss"); }
            let own = holds.iter().filter(|(_, program)| *program == sender).count();
            if holds.len() >= HELD || own >= HELD_PER_PROGRAM || own == 0 && !follow(conn, &sender) {
                return call.refuse("org.freedesktop.DBus.Error.LimitsExceeded", "too many");
            }
            loop {
                *last = last.wrapping_add(1);
                if *last != 0 && holds.iter().all(|(id, _)| id != last) { break; }
            }
            holds.push((*last, sender));
            let mut answer = call.reply();
            answer.u(*last);
            answer
        }
        (NAME | "", "UnInhibit") => {
            let Some(id) = call.read_u32() else { return call.refuse(INVALID, "expected u") };
            // Only its own.
            let Some(at) = holds.iter().position(|(held, program)| *held == id && *program == sender) else { return call.reply() };
            holds.swap_remove(at);
            if holds.iter().all(|(_, program)| *program != sender) { forget(conn, &sender); }
            call.reply()
        }
        (NAME | "", "GetActive") => { let mut answer = call.reply(); answer.b(false); answer }
        _ => call.refuse("org.freedesktop.DBus.Error.UnknownMethod", "no such method"),
    }
}
