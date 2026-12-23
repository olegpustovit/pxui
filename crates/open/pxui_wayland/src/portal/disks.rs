//! The disks a person can open and take out, through `org.freedesktop.UDisks2` on the system bus. All bus I/O stays on one
//! thread asleep in poll; it reads the whole list again when the service says something about a disk changed.
use super::{ANSWER_MS, Conn, DBUS, ERROR, METHOD_RETURN, Msg, SIGNAL, clean, sleep, valid_path};
use std::io::Write;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const UDISKS: &str = "org.freedesktop.UDisks2";
const ROOT: &str = "/org/freedesktop/UDisks2";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
const OBJECTS: &str = "org.freedesktop.DBus.ObjectManager";
const DISKS: usize = 64;
const NAME: usize = 40;
const REASON: usize = 160;
const BACKLOG: i64 = 16 << 20;

/// One file system on a disk. Those the system itself runs from are left out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Disk {
    /// The same as long as it is there.
    pub id: String,
    /// Its label, or what its maker calls it, in plain text.
    pub name: String,
    pub bytes: u64,
    /// Where its files are, once it is open.
    pub at: Option<PathBuf>,
    /// A person can pull it out: a stick, a card or a disk on a cable.
    pub removable: bool,
}

/// How a wish ended. `disk` has its id and name as they were.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiskNews {
    Opened { disk: Disk, at: PathBuf },
    /// Everything is written. A removable one can be pulled out.
    Ejected { disk: Disk },
    Failed { disk: Disk, ejecting: bool, busy: bool, reason: String },
}

enum Wish { Open(String), Eject(String) }

#[derive(Default)]
struct Shared { disks: Vec<Disk>, changed: bool, news: Vec<DiskNews>, wishes: Vec<Wish>, failure: Option<String> }

/// The disks of this computer.
pub struct Disks { shared: Arc<Mutex<Shared>>, signal: UnixStream }

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> { shared.lock().unwrap_or_else(PoisonError::into_inner) }

impl Disks {
    /// Follows the disks on the bus at `address` (`None`: the system bus). Returns at once; `wake` runs on the bus thread
    /// when one of the `take`s has something. Without the service there are no disks.
    pub fn watch(address: Option<&str>, wake: Box<dyn Fn() + Send>) -> std::io::Result<Disks> {
        let (signal, listen) = UnixStream::pair()?;
        signal.set_nonblocking(true)?;
        listen.set_nonblocking(true)?;
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (published, address) = (shared.clone(), address.map(str::to_owned));
        std::thread::Builder::new().name("disks".to_owned()).spawn(move || {
            if let Err(error) = run(address, &listen, &published, &*wake) {
                let mut shared = lock(&published);
                (shared.failure, shared.changed) = (Some(error), true);
                shared.disks.clear();
                drop(shared);
                wake();
            }
        })?;
        Ok(Disks { shared, signal })
    }

    /// All disks, when they changed since the last call.
    pub fn take(&self) -> Option<Vec<Disk>> {
        let mut shared = lock(&self.shared);
        std::mem::take(&mut shared.changed).then(|| shared.disks.clone())
    }
    /// The oldest wish that ended and was not taken yet.
    pub fn take_news(&self) -> Option<DiskNews> {
        let news = &mut lock(&self.shared).news;
        (!news.is_empty()).then(|| news.remove(0))
    }
    /// Why the disks are no longer followed, once.
    pub fn take_failure(&self) -> Option<String> { lock(&self.shared).failure.take() }

    fn wish(&self, wish: Wish) {
        lock(&self.shared).wishes.push(wish);
        // A full socket already wakes the thread.
        let _ = (&self.signal).write(&[1]);
    }
    /// Makes its files available. The service may ask the person for a password.
    pub fn open(&self, id: &str) { self.wish(Wish::Open(id.to_owned())); }
    /// Writes everything and closes it, with all else on the same drive, and lets go of a removable drive.
    pub fn eject(&self, id: &str) { self.wish(Wish::Eject(id.to_owned())); }
}

/// What the service says about a disk, and the drive it is on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Known { disk: Disk, drive: String, model: String, ejects: bool, powers_off: bool, held: bool }

enum Ask {
    List,
    Open(Known),
    /// The disk that was meant, and those on its drive that are still open.
    Close(Known, Vec<String>),
    LetGo(Known),
}

struct Service { conn: Conn, shared: Arc<Mutex<Shared>>, known: Vec<Known>, asked: Vec<(u32, Ask)>, stale: bool,
    /// When the list that was asked for has to be here. A person may take any time over the password for a disk.
    due: Option<Instant> }

fn run(address: Option<String>, listen: &UnixStream, shared: &Arc<Mutex<Shared>>, wake: &dyn Fn()) -> Result<(), String> {
    let address = address.or_else(|| std::env::var("DBUS_SYSTEM_BUS_ADDRESS").ok().filter(|address| !address.is_empty()))
        .unwrap_or_else(|| "unix:path=/run/dbus/system_bus_socket".to_owned());
    let conn = Conn::open(&address)?;
    conn.limit(BACKLOG);
    conn.add_match(&format!("type='signal',sender='{UDISKS}',path_namespace='{ROOT}'"))?;
    conn.add_match(&format!("type='signal',sender='{DBUS}',interface='{DBUS}',member='NameOwnerChanged',arg0='{UDISKS}'"))?;
    let mut service = Service { conn, shared: shared.clone(), known: Vec::new(), asked: Vec::new(), stale: true, due: None };
    loop {
        // Taken before the loop, which would hold the lock that an answer needs.
        let wishes = std::mem::take(&mut lock(shared).wishes);
        for wish in wishes { service.fulfil(wish, wake); }
        match service.conn.pop() {
            Ok(Some(message)) => { service.hear(message, wake); continue; }
            Ok(None) => {}
            Err(()) => return Err("the system bus closed".to_owned()),
        }
        // One read for all that was said since the last.
        if service.stale && !service.asked.iter().any(|(_, ask)| matches!(ask, Ask::List)) {
            service.stale = false;
            service.due = Some(Instant::now() + Duration::from_millis(ANSWER_MS as u64));
            service.ask(Msg::call(UDISKS, ROOT, OBJECTS, "GetManagedObjects"), Ask::List);
        }
        if !sleep(&service.conn, listen, service.due)? { return Ok(()); }
    }
}

impl Service {
    fn ask(&mut self, call: Msg, ask: Ask) { if let Some(serial) = self.conn.send(call) { self.asked.push((serial, ask)); } }

    fn act(&mut self, path: &str, interface: &str, member: &str, ask: Ask) {
        let mut call = Msg::call(UDISKS, path, interface, member);
        call.open(b'a', "{sv}").close();
        self.ask(call, ask);
    }

    fn news(&self, news: DiskNews, wake: &dyn Fn()) {
        lock(&self.shared).news.push(news);
        wake();
    }

    fn fulfil(&mut self, wish: Wish, wake: &dyn Fn()) {
        let (Wish::Open(id) | Wish::Eject(id)) = &wish;
        let Some(known) = self.known.iter().find(|known| known.disk.id == *id).cloned() else { return };
        // One thing at a time with one disk.
        if self.asked.iter().any(|(_, ask)| matches!(ask, Ask::Open(on) | Ask::Close(on, _) | Ask::LetGo(on) if on.disk.id == *id)) { return; }
        match wish {
            Wish::Open(_) => match known.disk.at.clone() {
                Some(at) => self.news(DiskNews::Opened { disk: known.disk, at }, wake),
                None => self.act(id, FILESYSTEM, "Mount", Ask::Open(known)),
            },
            Wish::Eject(_) => {
                let same = |other: &&Known| other.disk.at.is_some() && (other.disk.id == *id || known.drive != "/" && other.drive == known.drive);
                let open = self.known.iter().filter(same).map(|other| other.disk.id.clone()).collect();
                self.close(known, open, wake);
            }
        }
    }

    fn close(&mut self, known: Known, mut open: Vec<String>, wake: &dyn Fn()) {
        if let Some(next) = open.pop() { self.act(&next, FILESYSTEM, "Unmount", Ask::Close(known, open)); return; }
        let member = match (known.disk.removable, known.ejects, known.powers_off) {
            (true, _, true) => "PowerOff",
            (true, true, _) => "Eject",
            // Nothing asks the service whether such a drive is free.
            (true, ..) if known.held => {
                let reason = "Another part of it is in use.".to_owned();
                return self.news(DiskNews::Failed { disk: known.disk, ejecting: true, busy: true, reason }, wake);
            }
            _ => return self.news(DiskNews::Ejected { disk: known.disk }, wake),
        };
        let drive = known.drive.clone();
        self.act(&drive, DRIVE, member, Ask::LetGo(known));
    }

    fn hear(&mut self, mut m: Msg, wake: &dyn Fn()) {
        match m.kind() {
            METHOD_RETURN | ERROR => {
                let serial = m.reply_serial();
                let Some(at) = self.asked.iter().position(|(asked, _)| *asked == serial) else { return };
                let (_, ask) = self.asked.remove(at);
                self.answered(ask, &mut m, wake);
            }
            SIGNAL => self.stale = true,
            _ => {}
        }
    }

    fn answered(&mut self, ask: Ask, m: &mut Msg, wake: &dyn Fn()) {
        let failed = (m.kind() == ERROR).then(|| {
            let busy = m.error_name() == "org.freedesktop.UDisks2.Error.DeviceBusy";
            (busy, clean(m.read_str().unwrap_or(""), REASON, false))
        });
        let fail = |disk: Disk, ejecting: bool, (busy, reason): (bool, String)| DiskNews::Failed { disk, ejecting, busy, reason };
        match ask {
            Ask::List => {
                self.due = None;
                self.known = if failed.is_some() { Vec::new() } else { list(m) };
                let disks: Vec<_> = self.known.iter().map(|known| known.disk.clone()).collect();
                let mut shared = lock(&self.shared);
                if shared.disks == disks { return; }
                (shared.disks, shared.changed) = (disks, true);
                drop(shared);
                wake();
            }
            Ask::Open(known) => {
                let news = match failed {
                    Some(why) => fail(known.disk, false, why),
                    None => { let at = PathBuf::from(m.read_str().unwrap_or("/")); DiskNews::Opened { disk: known.disk, at } }
                };
                self.news(news, wake);
            }
            Ask::Close(known, open) => match failed {
                Some(why) => self.news(fail(known.disk, true, why), wake),
                None => self.close(known, open, wake),
            },
            // A drive in use has files open on a part the list may not show. Any other refusal leaves it closed, which is what
            // matters for the files on it.
            Ask::LetGo(known) => self.news(match failed {
                Some(why @ (true, _)) => fail(known.disk, true, why),
                _ => DiskNews::Ejected { disk: known.disk },
            }, wake),
        }
    }
}

/// Calls `each` with the key of every entry of an `a{sX}` or `a{oX}`, the cursor on its value.
fn entries(m: &mut Msg, each: &mut dyn FnMut(&str, &mut Msg)) {
    if m.arg() != b'a' || !m.enter() { return; }
    while m.arg() == b'e' && m.enter() {
        let key = m.read_str().unwrap_or("").to_owned();
        if m.arg() == b'v' {
            if m.enter() { each(&key, m); m.leave(); }
        } else {
            each(&key, m);
        }
        m.leave();
    }
    m.leave();
}

/// A path as the bytes and final zero of an `ay`.
fn bytes(m: &mut Msg) -> PathBuf {
    let mut path = Vec::new();
    if m.arg() == b'a' && m.enter() {
        while let Some(byte) = m.get(b'y') { if byte[0] != 0 { path.push(byte[0]); } }
        m.leave();
    }
    std::ffi::OsString::from_vec(path).into()
}

#[derive(Default)]
struct Drive { path: String, model: String, removable: bool, ejects: bool, powers_off: bool }

/// The disks in `a{oa{sa{sv}}}`, the answer to `GetManagedObjects`.
fn list(m: &mut Msg) -> Vec<Known> {
    let (mut disks, mut drives, mut held) = (Vec::new(), Vec::new(), Vec::new());
    entries(m, &mut |path, m| {
        if !valid_path(path) { return; }
        let (mut known, mut drive) = (Known::default(), Drive { path: path.to_owned(), ..Drive::default() });
        let (mut usable, mut ignored, mut system, mut open) = (false, false, false, Vec::new());
        let (mut label, mut hint) = (String::new(), String::new());
        entries(m, &mut |interface, m| match interface {
            BLOCK => entries(m, &mut |key, m| match key {
                "Drive" => known.drive = m.read_str().filter(|path| valid_path(path)).unwrap_or("/").to_owned(),
                "IdLabel" => label = clean(m.read_str().unwrap_or(""), NAME, false),
                "HintName" => hint = clean(m.read_str().unwrap_or(""), NAME, false),
                "Size" => known.disk.bytes = m.get(b't').map_or(0, u64::from_ne_bytes),
                "IdUsage" => usable = m.read_str() == Some("filesystem"),
                "HintIgnore" => ignored = m.read_bool() == Some(true),
                "HintSystem" => system = m.read_bool() == Some(true),
                _ => {}
            }),
            FILESYSTEM => entries(m, &mut |key, m| if key == "MountPoints" && m.arg() == b'a' && m.enter() {
                while m.arg() == b'a' { open.push(bytes(m)); }
                m.leave();
            }),
            DRIVE => entries(m, &mut |key, m| match key {
                "Model" => drive.model = clean(m.read_str().unwrap_or(""), NAME, false),
                "Removable" => drive.removable = m.read_bool() == Some(true),
                "Ejectable" => drive.ejects = m.read_bool() == Some(true),
                "CanPowerOff" => drive.powers_off = m.read_bool() == Some(true),
                _ => {}
            }),
            _ => {}
        });
        drives.push(drive);
        // What is mounted elsewhere belongs to the system or to whoever put it there.
        let theirs = |at: &PathBuf| ["/run/media", "/media", "/mnt"].iter().any(|top| at.starts_with(top));
        if !usable || ignored || !open.iter().all(theirs) || disks.len() >= DISKS {
            if !open.is_empty() { held.push(known.drive); }
            return;
        }
        known.disk.id = path.to_owned();
        known.disk.name = if label.is_empty() { hint } else { label };
        known.disk.at = open.into_iter().next();
        known.disk.removable = !system;
        disks.push(known);
    });
    for known in &mut disks {
        known.held = known.drive != "/" && held.contains(&known.drive);
        if let Some(drive) = drives.iter().find(|drive| drive.path == known.drive) {
            known.disk.removable |= drive.removable;
            (known.ejects, known.powers_off) = (drive.ejects, drive.powers_off);
            known.model.clone_from(&drive.model);
        }
        if known.disk.name.is_empty() { known.disk.name = if known.model.is_empty() { "Disk".to_owned() } else { known.model.clone() }; }
    }
    disks.sort_by(|a: &Known, b| a.disk.id.cmp(&b.disk.id));
    disks
}
