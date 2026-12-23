//! A session portal Settings stream. All bus I/O stays off the owner's thread.
use super::{Conn, DBUS, DESKTOP, DESKTOP_PATH, METHOD_RETURN, Msg, OWNER_RULE, SIGNAL, session_address};
use std::io;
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

/// The system's appearance and reduced motion from the desktop portal's settings, for a window or for a program without one.
/// Dropping it leaves the bus.
pub struct Preferences {
    value: Arc<AtomicU32>,
    stop: UnixStream,
    worker: JoinHandle<()>,
    started: Instant,
}

impl Preferences {
    /// Watches the portal on the session bus, starting it if need be. Returns at once; `wake` runs on the bus thread for each
    /// change, the first answer included when it is not the default, and nothing runs in between. An error without a session bus.
    /// Allocates: to start the thread.
    /// Panics: never.
    ///
    /// ```
    /// if let Ok(preferences) = pxui_wayland::Preferences::open(Box::new(|| {})) { let (_appearance, _reduced_motion) = preferences.snapshot(); }
    /// ```
    pub fn open(wake: Box<dyn Fn() + Send>) -> io::Result<Preferences> {
        let address = session_address().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "there is no session bus"))?;
        Preferences::start(address, wake)
    }

    pub(super) fn start(address: String, wake: Box<dyn Fn() + Send>) -> io::Result<Preferences> {
        let (stop, listen) = UnixStream::pair()?;
        let value = Arc::new(AtomicU32::new(0));
        let published = value.clone();
        let worker = std::thread::Builder::new().name("pxui-settings".to_owned()).spawn(move || {
            run(&address, &listen, &published, &wake);
        })?;
        Ok(Preferences { value, stop, worker, started: Instant::now() })
    }

    /// The bus failed or went away, long enough ago to ask it again.
    pub(crate) fn ended(&self) -> bool { self.worker.is_finished() && self.started.elapsed() >= RETRY }

    /// The appearance (0 unknown, 1 light, 2 dark) and reduced motion: unknown and false until the portal answers, without one,
    /// and once the session bus closed.
    /// Allocates: never.
    /// Panics: never.
    pub fn snapshot(&self) -> (u32, bool) {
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

fn publish(value: &AtomicU32, wake: &dyn Fn(), next: u32) {
    if value.swap(next, Ordering::AcqRel) != next {
        wake();
    }
}

fn read_all(conn: &Conn) -> Option<u32> {
    let mut call = Msg::call(DESKTOP, DESKTOP_PATH, SETTINGS, "ReadAll");
    call.open(b'a', "s").s(APPEARANCE).close();
    conn.send(call)
}

fn run(address: &str, stop: &UnixStream, value: &AtomicU32, wake: &dyn Fn()) {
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
                publish(value, wake, current);
            }
            // SAFETY: both descriptors remain open until the worker returns; this waits without a timer.
            Ok(None) if unsafe { pd_wait_settings(fd, stop.as_raw_fd()) } != 0 => {}
            Ok(None) => return,
            Err(()) => {
                publish(value, wake, 0);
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
