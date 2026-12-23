//! The desktop's side of `org.freedesktop.Notifications`: what programs ask to show, kept small and clean, and what the
//! person did with it. All bus I/O stays on one thread asleep in poll; it needs a session bus and no window.
use super::{Conn, DBUS, ERROR, METHOD_RETURN, Msg, RawConn, RawMsg, cstr, session_address, text};
use std::ffi::{c_char, c_int};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::ptr::NonNull;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
/// Most notifications kept at once, from all programs and from one.
const LIVE: usize = 8;
const LIVE_PER_APP: usize = 3;
const ACTIONS: usize = 3;
/// Longest texts, in bytes.
const APP: usize = 64;
const SUMMARY: usize = 160;
const BODY: usize = 480;
const LABEL: usize = 32;
/// An action's key goes back to the program unchanged, so a longer one makes the action unusable.
const KEY: usize = 128;
/// Hints and actions read from one call.
const ENTRIES: usize = 64;
/// Bytes of unread calls libdbus may hold before it stops reading the bus.
const BACKLOG: i64 = 4 << 20;

const EXPIRED: u32 = 1;
const DISMISSED: u32 = 2;
const WITHDRAWN: u32 = 3;
const CROWDED_OUT: u32 = 4;

unsafe extern "C" {
    fn pd_interface(m: *mut RawMsg) -> *const c_char;
    fn pd_sender(m: *mut RawMsg) -> *const c_char;
    fn pd_new_reply(call: *mut RawMsg) -> *mut RawMsg;
    fn pd_new_error(call: *mut RawMsg, name: *const c_char, text: *const c_char) -> *mut RawMsg;
    fn pd_new_signal(path: *const c_char, iface: *const c_char, member: *const c_char) -> *mut RawMsg;
    fn pd_address_to(m: *mut RawMsg, name: *const c_char);
    fn pd_no_reply(m: *mut RawMsg) -> c_int;
    fn pd_limit(c: *mut RawConn, bytes: i64);
    fn pd_wait_either(bus: c_int, wake: c_int) -> c_int;
}

/// One notification, ready to show: plain text without control characters, within fixed lengths.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Notification {
    pub id: u32,
    /// Changes when the program replaces the content under the same id.
    pub revision: u32,
    /// What the program calls itself. Nothing checks it.
    pub app: String,
    pub summary: String,
    pub body: String,
    /// The labels of its buttons, at most three.
    pub actions: Vec<String>,
    /// Clicking the notification itself does something.
    pub default_action: bool,
    /// Stays until the person dismisses it.
    pub critical: bool,
    /// Milliseconds to show it, 0 for no end and `None` for the desktop's choice.
    pub timeout: Option<u32>,
    /// Earlier ones of the same program that made room, counted on its newest.
    pub collapsed: u32,
}

/// How a shown notification ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationEnd {
    Expired,
    Dismissed,
    /// Clicked, where `default_action` is set.
    Opened,
    /// The button at this index of `actions`.
    Action(usize),
}

struct Entry {
    shown: Notification,
    /// The bus name it came from, which alone hears what became of it.
    sender: String,
    /// The program's names for `shown.actions`.
    keys: Vec<String>,
}

#[derive(Default)]
struct Shared {
    /// Oldest first.
    live: Vec<Entry>,
    /// Ends the bus thread has yet to report. Each takes an entry off `live`, so there are never many.
    ended: Vec<(Entry, NotificationEnd)>,
    changed: bool,
    failure: Option<String>,
    last_id: u32,
    revision: u32,
}

type Wake = Box<dyn Fn() + Send>;

/// The notification service of a desktop. Dropping it gives the name back.
pub struct Notifications {
    shared: Arc<Mutex<Shared>>,
    signal: UnixStream,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> { shared.lock().unwrap_or_else(PoisonError::into_inner) }

impl Notifications {
    /// Serves notifications as `name` `version` on the bus at `address` (`None`: the session bus). Returns at once;
    /// `wake` runs on the bus thread when `take` or `take_failure` has something. It never takes the name from a
    /// service that is already there.
    pub fn serve(name: &str, version: &str, address: Option<&str>, wake: Box<dyn Fn() + Send>) -> std::io::Result<Notifications> {
        let (signal, listen) = UnixStream::pair()?;
        signal.set_nonblocking(true)?;
        listen.set_nonblocking(true)?;
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (published, server) = (shared.clone(), [name.to_owned(), version.to_owned()]);
        let address = address.map(str::to_owned);
        std::thread::Builder::new().name("notifications".to_owned()).spawn(move || {
            if let Err(error) = run(address, &server, listen, &published, &wake) {
                lock(&published).failure = Some(error);
                wake();
            }
        })?;
        Ok(Notifications { shared, signal })
    }

    /// All notifications to show, oldest first, when they changed since the last call.
    pub fn take(&self) -> Option<Vec<Notification>> {
        let mut shared = lock(&self.shared);
        std::mem::take(&mut shared.changed).then(|| shared.live.iter().map(|entry| entry.shown.clone()).collect())
    }

    /// Why there are no notifications, once.
    pub fn take_failure(&self) -> Option<String> { lock(&self.shared).failure.take() }

    /// Tells the program what became of notification `id` and forgets it.
    pub fn end(&self, id: u32, end: NotificationEnd) {
        let mut shared = lock(&self.shared);
        let Some(at) = shared.live.iter().position(|entry| entry.shown.id == id) else { return };
        let entry = shared.live.remove(at);
        shared.ended.push((entry, end));
        drop(shared);
        // A full socket already wakes the thread.
        let _ = (&self.signal).write(&[1]);
    }
}

fn run(address: Option<String>, server: &[String; 2], listen: UnixStream, shared: &Mutex<Shared>, wake: &Wake) -> Result<(), String> {
    let address = address.or_else(session_address).ok_or("no session bus")?;
    let conn = Conn::open(&address)?;
    // SAFETY: a live connection.
    unsafe { pd_limit(conn.0.as_ptr(), BACKLOG) };
    let mut request = Msg::call(DBUS, "/org/freedesktop/DBus", DBUS, "RequestName");
    request.s(NAME).u(4); // Fail rather than queue behind another owner.
    if conn.call(request, 5000)?.read_u32() != Some(1) { return Err("another program already shows them".to_owned()); }
    loop {
        for (entry, end) in std::mem::take(&mut lock(shared).ended) { report(&conn, &entry, end); }
        match conn.pop() {
            Ok(Some(mut call)) => {
                if call.kind() != METHOD_RETURN && call.kind() != ERROR && call.path() == PATH { serve(&conn, &mut call, server, shared, wake); }
                continue;
            }
            Ok(None) => {}
            Err(()) => return Err("the session bus closed".to_owned()),
        }
        // SAFETY: both descriptors stay open while this waits.
        if unsafe { pd_wait_either(conn.fd(), listen.as_raw_fd()) } == 0 { continue; }
        match (&listen).read(&mut [0; 64]) {
            Ok(0) => return Ok(()),
            Err(error) if !matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => return Err(error.to_string()),
            _ => {}
        }
    }
}

/// A signal only the program behind `entry` receives.
fn signal(entry: &Entry, member: &str) -> Msg {
    let (path, iface, member, to) = (cstr(PATH), cstr(NAME), cstr(member), cstr(&entry.sender));
    // SAFETY: NUL-terminated valid names; NULL only when libdbus is out of memory, as for Msg::call.
    let signal = Msg(NonNull::new(unsafe { pd_new_signal(path.as_ptr(), iface.as_ptr(), member.as_ptr()) }).expect("libdbus: out of memory"));
    unsafe { pd_address_to(signal.0.as_ptr(), to.as_ptr()) };
    signal
}

fn closed(conn: &Conn, entry: &Entry, reason: u32) {
    let mut signal = signal(entry, "NotificationClosed");
    signal.u(entry.shown.id).u(reason);
    conn.send(signal);
}

fn report(conn: &Conn, entry: &Entry, end: NotificationEnd) {
    let key = match end {
        NotificationEnd::Opened if entry.shown.default_action => Some("default"),
        NotificationEnd::Action(at) => entry.keys.get(at).map(String::as_str),
        _ => None,
    };
    if let Some(key) = key {
        let mut signal = signal(entry, "ActionInvoked");
        signal.u(entry.shown.id).s(key);
        conn.send(signal);
    }
    closed(conn, entry, if end == NotificationEnd::Expired { EXPIRED } else { DISMISSED });
}

fn serve(conn: &Conn, call: &mut Msg, server: &[String; 2], shared: &Mutex<Shared>, wake: &Wake) {
    let raw = call.0.as_ptr();
    // SAFETY: a live message, here and for the reply below.
    let iface = text(unsafe { pd_interface(raw) });
    let member = if iface.is_empty() || iface == NAME { call.member().to_owned() } else { String::new() };
    let reply = || Msg(NonNull::new(unsafe { pd_new_reply(raw) }).expect("libdbus: out of memory"));
    let refuse = |name: &str, why: &str| {
        let (name, why) = (cstr(name), cstr(why));
        Msg(NonNull::new(unsafe { pd_new_error(raw, name.as_ptr(), why.as_ptr()) }).expect("libdbus: out of memory"))
    };
    const INVALID: &str = "org.freedesktop.DBus.Error.InvalidArgs";
    let answer = match member.as_str() {
        "Notify" => match read(call) {
            Some((entry, replaces)) => {
                let (id, gone, notify) = lock(shared).admit(entry, replaces);
                if notify { wake(); }
                let mut answer = reply();
                answer.u(id);
                if let Some(gone) = gone {
                    // The program knows the id before it hears that it ended.
                    if gone.shown.id == id { conn.send(answer); return closed(conn, &gone, CROWDED_OUT); }
                    closed(conn, &gone, CROWDED_OUT);
                }
                answer
            }
            None => refuse(INVALID, "expected susssasa{sv}i"),
        },
        "CloseNotification" => match call.read_u32() {
            Some(id) => {
                let (gone, notify) = lock(shared).withdraw(id);
                if notify { wake(); }
                if let Some(gone) = gone { closed(conn, &gone, WITHDRAWN); }
                reply()
            }
            None => refuse(INVALID, "expected u"),
        },
        "GetCapabilities" => {
            let mut answer = reply();
            answer.open(b'a', "s").s("actions").s("body").close();
            answer
        }
        "GetServerInformation" => {
            let mut answer = reply();
            answer.s(&server[0]).s(&server[0]).s(&server[1]).s("1.2");
            answer
        }
        _ => refuse("org.freedesktop.DBus.Error.UnknownMethod", "no such method"),
    };
    // SAFETY: a live message.
    if unsafe { pd_no_reply(raw) } == 0 { conn.send(answer); }
}

/// Notify's arguments, cleaned and cut, and the id it replaces.
fn read(call: &mut Msg) -> Option<(Entry, u32)> {
    // SAFETY: a live message.
    let sender = text(unsafe { pd_sender(call.0.as_ptr()) }).to_owned();
    let mut shown = Notification { app: clean(call.read_str()?, APP, false), ..Notification::default() };
    let replaces = call.read_u32()?;
    let _icon = call.read_str()?;
    shown.summary = clean(call.read_str()?, SUMMARY, false);
    shown.body = clean(call.read_str()?, BODY, true);
    let mut keys = Vec::new();
    if call.arg() != b'a' || !call.enter() { return None; }
    for _ in 0..ENTRIES {
        let Some(key) = call.read_str().map(|key| (key.len() <= KEY).then(|| key.to_owned())) else { break };
        let Some(label) = call.read_str().map(|label| clean(label, LABEL, false)) else { break };
        match key {
            Some(key) if key == "default" => shown.default_action = true,
            Some(key) if keys.len() < ACTIONS && !label.is_empty() => {
                keys.push(key);
                shown.actions.push(label);
            }
            _ => {}
        }
    }
    call.leave();
    if call.arg() != b'a' || !call.enter() { return None; }
    for _ in 0..ENTRIES {
        if call.arg() != b'e' || !call.enter() { break; }
        if call.read_str() == Some("urgency") && call.arg() == b'v' && call.enter() {
            shown.critical = call.get(b'y').is_some_and(|value| value[0] == 2);
            call.leave();
        }
        call.leave();
    }
    call.leave();
    let timeout = i32::from_ne_bytes(call.get(b'i')?[..4].try_into().ok()?);
    shown.timeout = u32::try_from(timeout).ok();
    Some((Entry { shown, sender, keys }, replaces))
}

/// `text` without control characters or ones that reorder the text around them, in at most `limit` bytes. White space
/// becomes single spaces, or single line breaks with `lines`.
fn clean(text: &str, limit: usize, lines: bool) -> String {
    let mut out = String::new();
    let mut gap = None;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if lines && ch == '\n' { gap = Some('\n'); } else { gap = gap.or(Some(' ')); }
            continue;
        }
        if ch.is_control() || matches!(ch, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}') { continue; }
        let space = gap.take().filter(|_| !out.is_empty());
        if out.len() + space.map_or(0, char::len_utf8) + ch.len_utf8() > limit { break; }
        out.extend(space);
        out.push(ch);
    }
    out
}

impl Shared {
    /// Adds or replaces a notification: its id, the one that ended for it (perhaps the new one itself), and whether
    /// the desktop must be woken.
    fn admit(&mut self, mut new: Entry, replaces: u32) -> (u32, Option<Entry>, bool) {
        self.revision = self.revision.wrapping_add(1);
        new.shown.revision = self.revision;
        let old = self.live.iter().position(|old| replaces != 0 && old.shown.id == replaces);
        if let Some(at) = old && (self.live[at].sender == new.sender || self.live[at].shown.app == new.shown.app) {
            new.shown.id = replaces;
            new.shown.collapsed = self.live[at].shown.collapsed;
            self.live[at] = new;
            return (replaces, None, self.touch());
        }
        // An id that is not shown now may still name the program's own earlier notification; another program's may not.
        new.shown.id = if replaces != 0 && old.is_none() { replaces } else { self.fresh() };
        let id = new.shown.id;
        let own = self.live.iter().filter(|old| old.shown.app == new.shown.app).count() >= LIVE_PER_APP;
        let mut gone = None;
        if own || self.live.len() >= LIVE {
            let crowds = |old: &Entry, critical: bool| (!own || old.shown.app == new.shown.app) && old.shown.critical == critical;
            let at = self.live.iter().position(|old| crowds(old, false))
                .or_else(|| self.live.iter().position(|old| new.shown.critical && crowds(old, true)));
            let Some(at) = at else { return (id, Some(new), false) };
            let old = self.live.remove(at);
            if old.shown.app == new.shown.app {
                // The newest speaks for all that made room.
                new.shown.collapsed = old.shown.collapsed.saturating_add(1);
                for other in self.live.iter_mut().filter(|other| other.shown.app == new.shown.app) {
                    new.shown.collapsed = new.shown.collapsed.saturating_add(std::mem::take(&mut other.shown.collapsed));
                }
            }
            gone = Some(old);
        }
        self.live.push(new);
        (id, gone, self.touch())
    }

    fn withdraw(&mut self, id: u32) -> (Option<Entry>, bool) {
        let Some(at) = self.live.iter().position(|entry| entry.shown.id == id) else { return (None, false) };
        (Some(self.live.remove(at)), self.touch())
    }

    /// Marks the list changed; true when the desktop does not know yet.
    fn touch(&mut self) -> bool { !std::mem::replace(&mut self.changed, true) }

    fn fresh(&mut self) -> u32 {
        loop {
            self.last_id = self.last_id.wrapping_add(1);
            if self.last_id != 0 && self.live.iter().all(|entry| entry.shown.id != self.last_id) { return self.last_id; }
        }
    }
}
