//! The desktop's side of the tray: programs that register an `org.kde.StatusNotifierItem`, by name and not by picture, and
//! their `com.canonical.dbusmenu` menus, one level at a time. All bus I/O stays on one thread asleep in poll. It hears only
//! what may change a name, so a program that animates its icon wakes nobody.
use super::{CLOSED, Conn, DBUS, ERROR, METHOD_RETURN, Msg, SIGNAL, clean, session_address, sleep, stay, valid_path};
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM: &str = "org.kde.StatusNotifierItem";
const MENU: &str = "com.canonical.dbusmenu";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// Most items, from all programs and from one.
const ITEMS: usize = 32;
const ITEMS_PER_PROGRAM: usize = 8;
/// Rows read from one level of a menu.
const ROWS: usize = 64;
/// Longest texts, in bytes.
const NAME: usize = 40;
const LABEL: usize = 96;
const BACKLOG: i64 = 16 << 20;
const TAKEN: &str = "another program already shows it";

const INTROSPECTION: &str = r#"<!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
<node><interface name="org.kde.StatusNotifierWatcher">
<method name="RegisterStatusNotifierItem"><arg name="service" type="s" direction="in"/></method>
<method name="RegisterStatusNotifierHost"><arg name="service" type="s" direction="in"/></method>
<property name="RegisteredStatusNotifierItems" type="as" access="read"/>
<property name="IsStatusNotifierHostRegistered" type="b" access="read"/>
<property name="ProtocolVersion" type="i" access="read"/>
<signal name="StatusNotifierItemRegistered"><arg type="s"/></signal>
<signal name="StatusNotifierItemUnregistered"><arg type="s"/></signal>
<signal name="StatusNotifierHostRegistered"/>
</interface></node>"#;

/// A program in the tray.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrayItem {
    pub id: u32,
    /// What it calls itself, in plain text. Nothing checks it.
    pub name: String,
    /// It says there is nothing to see now.
    pub passive: bool,
    /// `activate` does something, such as showing its window.
    pub opens: bool,
}

/// One row of a menu. Rows a program hides or disables are left out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrayRow {
    pub id: i32,
    pub label: String,
    /// A setting that is on.
    pub checked: bool,
    /// It has a level of its own: `open` that rather than `click` it.
    pub submenu: bool,
    /// A separator came before it.
    pub gap: bool,
}

/// What `open` asked for. A program without a menu has no rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrayMenu {
    pub item: u32,
    /// The row it belongs to, 0 for the whole menu.
    pub parent: i32,
    pub rows: Vec<TrayRow>,
}

enum Wish { Open(u32, i32), Activate(u32), Click(u32, i32) }

#[derive(Default)]
struct Shared {
    items: Vec<TrayItem>,
    changed: bool,
    menu: Option<TrayMenu>,
    wishes: Vec<Wish>,
    failure: Option<String>,
    /// The newest item's id. The next bus goes on from it, so a late wish never means another program.
    last: u32,
}

/// The tray of a desktop. Dropping it gives the name back.
pub struct Tray {
    shared: Arc<Mutex<Shared>>,
    signal: UnixStream,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> { shared.lock().unwrap_or_else(PoisonError::into_inner) }

impl Tray {
    /// Keeps the tray of the bus at `address` (`None`: the session bus). Returns at once; `wake` runs on the bus thread when
    /// one of the `take`s has something. It never takes the name from a tray that is already there.
    pub fn serve(address: Option<&str>, wake: Box<dyn Fn() + Send>) -> std::io::Result<Tray> { Self::start(address, false, wake) }

    /// The same, but where there is a tray already, this one follows when that ends, and it has the bus when that comes, or
    /// comes back. Not for a program inside another desktop, which would lose its tray for good when that only starts again.
    pub fn serve_next(address: Option<&str>, wake: Box<dyn Fn() + Send>) -> std::io::Result<Tray> { Self::start(address, true, wake) }

    fn start(address: Option<&str>, next: bool, wake: Box<dyn Fn() + Send>) -> std::io::Result<Tray> {
        let (signal, listen) = UnixStream::pair()?;
        signal.set_nonblocking(true)?;
        listen.set_nonblocking(true)?;
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (published, address) = (shared.clone(), address.map(str::to_owned));
        std::thread::Builder::new().name("tray".to_owned()).spawn(move || {
            let wake: Rc<dyn Fn() + Send> = Rc::from(wake);
            let lost = |error| {
                let mut shared = lock(&published);
                (shared.failure, shared.changed, shared.menu) = (Some(error), true, None);
                shared.items.clear();
                drop(shared);
                wake();
            };
            let end = if next {
                stay(address.as_deref(), &listen, &mut |conn| run(conn, true, &listen, &published, &wake), &mut |why| lost(why))
            } else {
                address.or_else(session_address).ok_or("no session bus".to_owned()).and_then(|address| Conn::open(&address))
                    .and_then(|conn| run(conn, false, &listen, &published, &wake))
            };
            if let Err(error) = end { lost(error); }
        })?;
        Ok(Tray { shared, signal })
    }

    /// All items in the order they came, when they changed since the last call.
    pub fn take(&self) -> Option<Vec<TrayItem>> {
        let mut shared = lock(&self.shared);
        std::mem::take(&mut shared.changed).then(|| shared.items.clone())
    }

    /// The newest menu that arrived since the last call.
    pub fn take_menu(&self) -> Option<TrayMenu> { lock(&self.shared).menu.take() }

    /// Why there is no tray, or not yet, once.
    pub fn take_failure(&self) -> Option<String> { lock(&self.shared).failure.take() }

    fn wish(&self, wish: Wish) {
        lock(&self.shared).wishes.push(wish);
        // A full socket already wakes the thread.
        let _ = (&self.signal).write(&[1]);
    }

    /// Asks for one level of an item's menu: 0, or a row with `submenu`. `take_menu` has it once the program answers.
    pub fn open(&self, item: u32, parent: i32) { self.wish(Wish::Open(item, parent)); }
    pub fn activate(&self, item: u32) { self.wish(Wish::Activate(item)); }
    /// The person chose this row.
    pub fn click(&self, item: u32, row: i32) { self.wish(Wish::Click(item, row)); }
}

struct Item {
    shown: TrayItem,
    /// The program's unique name, and the item's object in it.
    bus: String,
    path: String,
    menu: Option<String>,
    /// Its name comes from its tooltip, so that may change it.
    tooltip: bool,
    /// Its properties have arrived.
    known: bool,
}

impl Item {
    fn registered(&self) -> String { format!("{}{}", self.bus, self.path) }
    fn rule(&self, member: &str) -> String {
        format!("type='signal',sender='{}',path='{}',interface='{ITEM}',member='{member}'", self.bus, self.path)
    }
}

enum Ask { Owner, Properties, Process, Shown(i32), Rows(i32) }

struct Service {
    conn: Conn,
    shared: Arc<Mutex<Shared>>,
    wake: Rc<dyn Fn() + Send>,
    items: Vec<Item>,
    /// Calls without an answer yet: the serial, the item and what was asked.
    asked: Vec<(u32, u32, Ask)>,
}

fn owner_rule(bus: &str) -> String {
    format!("type='signal',sender='{DBUS}',interface='{DBUS}',member='NameOwnerChanged',arg0='{bus}'")
}

fn run(conn: Conn, next: bool, listen: &UnixStream, shared: &Arc<Mutex<Shared>>, wake: &Rc<dyn Fn() + Send>) -> Result<(), String> {
    conn.limit(BACKLOG);
    let mut request = Msg::call(DBUS, "/org/freedesktop/DBus", DBUS, "RequestName");
    request.s(WATCHER).u(if next { 0 } else { 4 }); // The bus keeps us in line, or we fail rather than wait there.
    match conn.call(request, 5000)?.read_u32() {
        Some(1) => {}
        Some(2) => { lock(shared).failure = Some(TAKEN.to_owned()); wake(); }
        _ => return Err(TAKEN.to_owned()),
    }
    let mut service = Service { conn, shared: shared.clone(), wake: wake.clone(), items: Vec::new(), asked: Vec::new() };
    loop {
        // Taken before the loop, which would hold the lock that an answer needs.
        let wishes = std::mem::take(&mut lock(shared).wishes);
        for wish in wishes { service.fulfil(wish); }
        match service.conn.pop() {
            Ok(Some(message)) => { service.hear(message); continue; }
            Ok(None) => {}
            Err(()) => return Err(CLOSED.to_owned()),
        }
        if !sleep(&service.conn, listen, None)? { return Ok(()); }
    }
}

impl Service {
    fn hear(&mut self, mut m: Msg) {
        match m.kind() {
            METHOD_RETURN | ERROR => {
                let serial = m.reply_serial();
                let Some(at) = self.asked.iter().position(|(asked, ..)| *asked == serial) else { return };
                let (_, item, ask) = self.asked.remove(at);
                self.answered(item, ask, &mut m);
            }
            SIGNAL if m.member() == "NameOwnerChanged" && m.interface() == DBUS => {
                let gone = m.read_str().unwrap_or("").to_owned();
                self.remove(&gone);
            }
            SIGNAL if m.interface() == ITEM => {
                if let Some(id) = self.items.iter().find(|item| item.bus == m.sender() && item.path == m.path()).map(|item| item.shown.id) { self.read(id); }
            }
            SIGNAL => {}
            _ => {
                let answer = self.serve(&mut m);
                if m.wants_reply() { self.conn.send(answer); }
            }
        }
    }

    fn serve(&mut self, call: &mut Msg) -> Msg {
        const UNKNOWN: &str = "org.freedesktop.DBus.Error.UnknownMethod";
        const INVALID: &str = "org.freedesktop.DBus.Error.InvalidArgs";
        if call.path() != WATCHER_PATH { return call.refuse("org.freedesktop.DBus.Error.UnknownObject", "no such object"); }
        let (iface, member) = (call.interface().to_owned(), call.member().to_owned());
        match (iface.as_str(), member.as_str()) {
            (WATCHER | "", "RegisterStatusNotifierItem") => {
                let bus = call.sender().to_owned();
                let Some(service) = call.read_str() else { return call.refuse(INVALID, "expected s") };
                // Some programs name their object and some the connection it is on, which may be another than this one: Qt and KDE do that.
                if !service.starts_with('/') {
                    let mut owner = Msg::call(DBUS, "/org/freedesktop/DBus", DBUS, "GetNameOwner");
                    owner.s(service);
                    self.ask(0, owner, Ask::Owner);
                    return call.reply();
                }
                let path = service.to_owned();
                if !valid_path(&path) { return call.refuse(INVALID, "not an object path"); }
                match self.admit(bus, path) {
                    Ok(()) => call.reply(),
                    Err(why) => call.refuse("org.freedesktop.DBus.Error.LimitsExceeded", why),
                }
            }
            // We are the host.
            (WATCHER | "", "RegisterStatusNotifierHost") => call.reply(),
            (PROPERTIES, "Get") => {
                let _iface = call.read_str();
                let name = call.read_str().unwrap_or("").to_owned();
                let mut answer = call.reply();
                if self.property(&mut answer, &name) { answer } else { call.refuse("org.freedesktop.DBus.Error.UnknownProperty", "no such property") }
            }
            (PROPERTIES, "GetAll") => {
                let mut answer = call.reply();
                answer.open(b'a', "{sv}");
                for name in ["RegisteredStatusNotifierItems", "IsStatusNotifierHostRegistered", "ProtocolVersion"] {
                    answer.open(b'e', "").s(name);
                    self.property(&mut answer, name);
                    answer.close();
                }
                answer.close();
                answer
            }
            ("org.freedesktop.DBus.Introspectable", "Introspect") => {
                let mut answer = call.reply();
                answer.s(INTROSPECTION);
                answer
            }
            _ => call.refuse(UNKNOWN, "no such method"),
        }
    }

    /// Writes one of our properties as a variant.
    fn property(&self, m: &mut Msg, name: &str) -> bool {
        match name {
            "RegisteredStatusNotifierItems" => {
                m.open(b'v', "as").open(b'a', "s");
                for item in &self.items { m.s(&item.registered()); }
                m.close().close();
            }
            "IsStatusNotifierHostRegistered" => { m.open(b'v', "b").b(true).close(); }
            "ProtocolVersion" => { m.open(b'v', "i").i(0).close(); }
            _ => return false,
        }
        true
    }

    fn admit(&mut self, bus: String, path: String) -> Result<(), &'static str> {
        if let Some(id) = self.items.iter().find(|item| item.bus == bus && item.path == path).map(|item| item.shown.id) {
            self.read(id);
            return Ok(());
        }
        let own = self.items.iter().filter(|item| item.bus == bus).count();
        if self.items.len() >= ITEMS || own >= ITEMS_PER_PROGRAM { return Err("too many tray items"); }
        let id = {
            let mut shared = lock(&self.shared);
            shared.last = shared.last.wrapping_add(1).max(1);
            shared.last
        };
        let item = Item { shown: TrayItem { id, ..TrayItem::default() }, bus, path, menu: None, tooltip: false, known: false };
        if own == 0 && self.conn.add_match(&owner_rule(&item.bus)).is_err() { return Err("no such program"); }
        for member in ["NewTitle", "NewStatus", "NewMenu"] { let _ = self.conn.add_match(&item.rule(member)); }
        self.announce("StatusNotifierItemRegistered", &item);
        self.items.push(item);
        self.read(id);
        Ok(())
    }

    fn announce(&self, member: &str, item: &Item) {
        let mut signal = Msg::signal(WATCHER_PATH, WATCHER, member);
        signal.s(&item.registered());
        self.conn.send(signal);
    }

    /// A program left the bus.
    fn remove(&mut self, bus: &str) {
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.items).into_iter().partition(|item| item.bus == bus);
        self.items = kept;
        if gone.is_empty() { return; }
        let forget = |rule: &str| {
            let mut remove = Msg::call(DBUS, "/org/freedesktop/DBus", DBUS, "RemoveMatch");
            remove.s(rule);
            self.conn.send(remove);
        };
        forget(&owner_rule(bus));
        for item in &gone {
            for member in ["NewTitle", "NewStatus", "NewMenu"] { forget(&item.rule(member)); }
            if item.tooltip { forget(&item.rule("NewToolTip")); }
            self.announce("StatusNotifierItemUnregistered", item);
        }
        self.asked.retain(|(_, id, _)| gone.iter().all(|item| item.shown.id != *id));
        self.publish();
    }

    fn publish(&self) {
        let items: Vec<_> = self.items.iter().filter(|item| item.known).map(|item| item.shown.clone()).collect();
        let mut shared = lock(&self.shared);
        if shared.items == items { return; }
        shared.items = items;
        let told = std::mem::replace(&mut shared.changed, true);
        drop(shared);
        if !told { (self.wake)(); }
    }

    fn ask(&mut self, item: u32, call: Msg, ask: Ask) {
        if let Some(serial) = self.conn.send(call) { self.asked.push((serial, item, ask)); }
    }

    /// Asks for an item's properties, unless an answer that is still to come will do.
    fn read(&mut self, id: u32) {
        let Some(item) = self.items.iter().find(|item| item.shown.id == id) else { return };
        let mut call = Msg::call(&item.bus, &item.path, PROPERTIES, "GetAll");
        call.s(ITEM);
        self.asked.retain(|(_, item, ask)| *item != id || !matches!(ask, Ask::Properties));
        self.ask(id, call, Ask::Properties);
    }

    fn answered(&mut self, id: u32, ask: Ask, m: &mut Msg) {
        let error = m.kind() == ERROR;
        if let Ask::Owner = ask {
            if !error && let Some(bus) = m.read_str() { let _ = self.admit(bus.to_owned(), "/StatusNotifierItem".to_owned()); }
            return;
        }
        let Some(item) = self.items.iter_mut().find(|item| item.shown.id == id) else { return };
        match ask {
            Ask::Owner => {}
            Ask::Properties => {
                let read = if error { Properties::default() } else { properties(m) };
                (item.shown.passive, item.shown.opens) = (read.passive, read.opens);
                item.menu = read.menu;
                let tooltip = read.title.is_empty();
                if tooltip && !std::mem::replace(&mut item.tooltip, true) { let _ = self.conn.add_match(&item.rule("NewToolTip")); }
                // Chromium's programs have only a number to go by.
                let name = [read.title, read.tooltip, read.id].into_iter().find(|name| !name.is_empty() && !name.starts_with("chrome_status_icon"));
                if let Some(name) = name {
                    (item.shown.name, item.known) = (name, true);
                    self.publish();
                } else {
                    let mut call = Msg::call(DBUS, "/org/freedesktop/DBus", DBUS, "GetConnectionUnixProcessID");
                    call.s(&item.bus);
                    self.ask(id, call, Ask::Process);
                }
            }
            Ask::Process => {
                // It left before we could hear of that.
                if error { let bus = item.bus.clone(); return self.remove(&bus); }
                let process = m.read_u32().and_then(|pid| std::fs::read_to_string(format!("/proc/{pid}/comm")).ok());
                let name = clean(process.as_deref().unwrap_or(""), NAME, false);
                item.shown.name = if name.is_empty() { "Program".to_owned() } else { name };
                item.known = true;
                self.publish();
            }
            // Whatever it answers, it had its chance to fill the menu.
            Ask::Shown(parent) => {
                let Some(menu) = &item.menu else { return };
                let mut call = Msg::call(&item.bus, menu, MENU, "GetLayout");
                call.i(parent).i(1).open(b'a', "s");
                for property in ["type", "label", "enabled", "visible", "toggle-state", "children-display"] { call.s(property); }
                call.close();
                self.ask(id, call, Ask::Rows(parent));
            }
            Ask::Rows(parent) => {
                let rows = if error { Vec::new() } else { rows(m) };
                self.show(TrayMenu { item: id, parent, rows });
            }
        }
    }

    fn show(&self, menu: TrayMenu) {
        lock(&self.shared).menu = Some(menu);
        (self.wake)();
    }

    fn fulfil(&mut self, wish: Wish) {
        let (Wish::Open(id, _) | Wish::Activate(id) | Wish::Click(id, _)) = wish;
        let Some(item) = self.items.iter().find(|item| item.shown.id == id) else { return };
        match (wish, &item.menu) {
            (Wish::Open(_, parent), Some(menu)) => {
                let mut call = Msg::call(&item.bus, menu, MENU, "AboutToShow");
                call.i(parent);
                // The person asks for one menu at a time.
                self.asked.retain(|(.., ask)| !matches!(ask, Ask::Shown(_) | Ask::Rows(_)));
                self.ask(id, call, Ask::Shown(parent));
            }
            (Wish::Open(_, parent), None) => self.show(TrayMenu { item: id, parent, rows: Vec::new() }),
            (Wish::Activate(_), _) => {
                let mut call = Msg::call(&item.bus, &item.path, ITEM, "Activate");
                call.i(0).i(0);
                self.conn.send(call);
            }
            (Wish::Click(_, row), Some(menu)) => {
                let mut call = Msg::call(&item.bus, menu, MENU, "Event");
                call.i(row).s("clicked").open(b'v', "i").i(0).close().u(0);
                self.conn.send(call);
            }
            (Wish::Click(..), None) => {}
        }
    }
}

#[derive(Default)]
struct Properties { title: String, tooltip: String, id: String, passive: bool, opens: bool, menu: Option<String> }

/// Calls `each` with the key of every entry of an `a{sv}`, the cursor on its value.
fn entries(m: &mut Msg, each: &mut dyn FnMut(&str, &mut Msg)) {
    if m.arg() != b'a' || !m.enter() { return; }
    while m.arg() == b'e' && m.enter() {
        let key = m.read_str().unwrap_or("").to_owned();
        if m.arg() == b'v' && m.enter() {
            each(&key, m);
            m.leave();
        }
        m.leave();
    }
    m.leave();
}

fn properties(m: &mut Msg) -> Properties {
    let mut read = Properties::default();
    entries(m, &mut |key, m| match key {
        "Title" => read.title = clean(m.read_str().unwrap_or(""), NAME, false),
        "Id" => read.id = clean(m.read_str().unwrap_or(""), NAME, false),
        "Status" => read.passive = m.read_str() == Some("Passive"),
        // Without it, a program has nothing but its menu.
        "ItemIsMenu" => read.opens = m.read_bool() == Some(false),
        "Menu" => read.menu = m.read_str().filter(|path| path.len() > 1 && *path != "/NO_DBUSMENU" && valid_path(path)).map(str::to_owned),
        // An icon's name, its pictures, a title and a text.
        "ToolTip" => if m.arg() == b'r' && m.enter() {
            m.skip();
            m.skip();
            read.tooltip = clean(m.read_str().unwrap_or(""), NAME, false);
            m.leave();
        },
        _ => {}
    });
    read.opens |= read.menu.is_none();
    read
}

/// The rows of `(u revision, (i id, a{sv} properties, av rows))`.
fn rows(m: &mut Msg) -> Vec<TrayRow> {
    let (mut rows, mut gap) = (Vec::new(), false);
    m.skip();
    if m.arg() != b'r' || !m.enter() { return rows; }
    m.skip();
    m.skip();
    if m.arg() != b'a' || !m.enter() { return rows; }
    while rows.len() < ROWS && m.arg() == b'v' && m.enter() {
        if m.arg() == b'r' && m.enter() {
            let mut row = TrayRow { id: m.read_i32().unwrap_or(0), ..TrayRow::default() };
            let (mut usable, mut separator) = (true, false);
            entries(m, &mut |key, m| match key {
                "type" => separator = m.read_str() == Some("separator"),
                "label" => row.label = label(m.read_str().unwrap_or("")),
                "enabled" | "visible" => usable &= m.read_bool() != Some(false),
                "toggle-state" => row.checked = m.read_i32() == Some(1),
                "children-display" => row.submenu = m.read_str() == Some("submenu"),
                _ => {}
            });
            if usable && separator {
                gap = !rows.is_empty();
            } else if usable && !row.label.is_empty() {
                row.gap = std::mem::take(&mut gap);
                rows.push(row);
            }
            m.leave();
        }
        m.leave();
    }
    rows
}

/// A label without its mark for the access key: one underscore, where two stand for one.
fn label(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut letters = text.chars();
    while let Some(letter) = letters.next() {
        if letter != '_' { plain.push(letter); } else if let Some(next) = letters.next() { plain.push(next); }
    }
    clean(&plain, LABEL, false)
}
