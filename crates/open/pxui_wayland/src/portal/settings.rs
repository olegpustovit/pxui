//! A session portal Settings stream. All bus I/O stays off the window's thread.
use super::{Conn, DBUS, DESKTOP, DESKTOP_PATH, METHOD_RETURN, Msg, OWNER_RULE, SIGNAL, session_address};
use crate::Waker;
use std::net::Shutdown;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const SETTINGS: &str = "org.freedesktop.portal.Settings";
const APPEARANCE: &str = "org.freedesktop.appearance";
const SETTINGS_RULE: &str = "type='signal',sender='org.freedesktop.portal.Desktop',interface='org.freedesktop.portal.Settings',member='SettingChanged',path='/org/freedesktop/portal/desktop',arg0='org.freedesktop.appearance'";
const MOTION: u32 = 4;
const RETRY: Duration = Duration::from_secs(30);

unsafe extern "C" {
    fn pd_interface(m: *mut super::RawMsg) -> *const super::c_char;
    fn pd_sender(m: *mut super::RawMsg) -> *const super::c_char;
    fn pd_wait_settings(bus: i32, stop: i32) -> i32;
}

/// The session portal appearance monitor for one window. Dropping it closes the subscription.
pub(crate) struct Preferences {
    value: Arc<AtomicU32>,
    stop: UnixStream,
    worker: JoinHandle<()>,
    started: Instant,
}

impl Preferences {
    pub(crate) fn open(waker: Waker) -> Option<Preferences> {
        Preferences::start(session_address()?, waker)
    }

    pub(super) fn start(address: String, waker: Waker) -> Option<Preferences> {
        let (stop, listen) = UnixStream::pair().ok()?;
        let value = Arc::new(AtomicU32::new(0));
        let published = value.clone();
        let worker = std::thread::Builder::new().name("pxui-settings".to_owned()).spawn(move || {
            run(&address, &listen, &published, &waker);
        }).ok()?;
        Some(Preferences { value, stop, worker, started: Instant::now() })
    }

    /// The bus failed or went away, long enough ago to ask it again.
    pub(crate) fn ended(&self) -> bool { self.worker.is_finished() && self.started.elapsed() >= RETRY }

    pub(crate) fn snapshot(&self) -> (u32, bool) {
        let value = self.value.load(Ordering::Acquire);
        (value & 3, value & MOTION != 0)
    }
}

impl Drop for Preferences {
    fn drop(&mut self) {
        // Not joined: a bus that does not answer may hold it a while yet, and the window need not wait for that.
        let _ = self.stop.shutdown(Shutdown::Both);
    }
}

fn publish(value: &AtomicU32, waker: &Waker, next: u32) {
    if value.swap(next, Ordering::AcqRel) != next {
        waker.wake();
    }
}

fn read_all(conn: &Conn) -> Option<u32> {
    let mut call = Msg::call(DESKTOP, DESKTOP_PATH, SETTINGS, "ReadAll");
    call.open(b'a', "s").s(APPEARANCE).close();
    conn.send(call)
}

fn run(address: &str, stop: &UnixStream, value: &AtomicU32, waker: &Waker) {
    let Ok(conn) = Conn::open(address) else { return };
    let fd = conn.fd();
    if fd < 0 || conn.add_match(OWNER_RULE).is_err() || conn.add_match(SETTINGS_RULE).is_err() {
        return;
    }
    let mut pending = read_all(&conn);
    let mut current = 0;
    loop {
        match conn.pop() {
            Ok(Some(mut msg)) => {
                // SAFETY: libdbus owns these strings for the lifetime of the live message.
                let iface = super::text(unsafe { pd_interface(msg.0.as_ptr()) });
                let sender = super::text(unsafe { pd_sender(msg.0.as_ptr()) });
                if pending == Some(msg.reply_serial()) {
                    pending = None;
                    if msg.kind() == METHOD_RETURN {
                        current = snapshot(&mut msg);
                    }
                } else if msg.kind() == SIGNAL && iface == DBUS && sender == DBUS
                    && msg.member() == "NameOwnerChanged" && msg.read_str() == Some(DESKTOP)
                {
                    if msg.read_str().is_some_and(|s| !s.is_empty()) {
                        current = 0;
                        pending = None;
                    }
                    pending = if msg.read_str().is_some_and(|s| !s.is_empty()) {
                        pending.or_else(|| read_all(&conn))
                    } else { None };
                } else if msg.kind() == SIGNAL && iface == SETTINGS && msg.path() == DESKTOP_PATH
                    && msg.member() == "SettingChanged" && msg.read_str() == Some(APPEARANCE)
                {
                    current = setting(&mut msg, current);
                }
                publish(value, waker, current);
            }
            // SAFETY: both descriptors remain open until the worker returns; this waits without a timer.
            Ok(None) if unsafe { pd_wait_settings(fd, stop.as_raw_fd()) } != 0 => {}
            Ok(None) => return,
            Err(()) => {
                publish(value, waker, 0);
                return;
            }
        }
    }
}

fn snapshot(msg: &mut Msg) -> u32 {
    if msg.arg() != b'a' || !msg.enter() { return 0; }
    while msg.arg() == b'e' && msg.enter() {
        if msg.read_str() == Some(APPEARANCE) && msg.arg() == b'a' && msg.enter() {
            let mut value = 0;
            while msg.arg() == b'e' && msg.enter() {
                value = setting(msg, value);
                msg.leave();
            }
            return value;
        }
        msg.leave();
    }
    0
}

fn setting(msg: &mut Msg, value: u32) -> u32 {
    let scheme = match msg.read_str() {
        Some("color-scheme") => true,
        Some("reduced-motion") => false,
        _ => return value,
    };
    if msg.arg() != b'v' || !msg.enter() { return value; }
    let raw = msg.read_u32();
    msg.leave();
    match (scheme, raw) {
        (true, Some(1)) => (value & MOTION) | 2,
        (true, Some(2)) => (value & MOTION) | 1,
        (true, Some(_)) => value & MOTION,
        (false, Some(1)) => value | MOTION,
        (false, Some(_)) => value & !MOTION,
        _ => value,
    }
}
