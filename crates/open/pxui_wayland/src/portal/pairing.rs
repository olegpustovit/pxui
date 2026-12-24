//! Finding a Bluetooth device and pairing with it, through `org.bluez` on the system bus. The computer searches from `start` until
//! it is dropped and is never made visible to others. All bus I/O stays on one thread asleep in poll.
use super::{Conn, DBUS, ERROR, METHOD_RETURN, Msg, SIGNAL, clean, disks::entries, sleep, valid_path};
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const AGENTS: &str = "org.bluez.AgentManager1";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const OBJECTS: &str = "org.freedesktop.DBus.ObjectManager";
const AGENT: &str = "/org/pxui/pairing";
const REFUSED: &str = "org.bluez.Error.Rejected";
/// Most devices listed. A busy place has more, and the person's own is among the first or near enough to be found next time.
const FOUND: usize = 64;
const KNOWN: usize = 512;
const NAME: usize = 64;
const REASON: usize = 160;
const OFF: &str = "Bluetooth is off or not there.";
const UNKNOWN: &str = "It failed without saying why.";
/// What old headphones and the like want.
const OLD_PIN: &str = "0000";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FoundDevice { pub id: String, pub name: String }

/// A number that both devices show or that is typed on the other one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairNumber {
    /// As the device writes it.
    pub text: String,
    /// The other shows it too, and `answer` says whether it is the same. Otherwise it is typed there.
    pub asks: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PairState {
    /// In the order they were found.
    pub found: Vec<FoundDevice>,
    /// The device that is being connected.
    pub connecting: Option<FoundDevice>,
    pub number: Option<PairNumber>,
    /// It is over: connected, or why not.
    pub end: Option<Result<(), String>>,
}

enum Wish { Choose(String), Answer(String, bool) }
#[derive(Default)]
struct Shared { state: PairState, changed: bool, wishes: Vec<Wish> }

/// The search for a device. Dropping it ends the search, and a pairing that is not done.
pub struct Pairing { shared: Arc<Mutex<Shared>>, signal: UnixStream }

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> { shared.lock().unwrap_or_else(PoisonError::into_inner) }

impl Pairing {
    /// Searches on the bus at `address` (`None`: the system bus). Returns at once; `wake` runs on the bus thread when `take` has
    /// something.
    pub fn start(address: Option<&str>, wake: Box<dyn Fn() + Send>) -> std::io::Result<Pairing> {
        let (signal, listen) = UnixStream::pair()?;
        signal.set_nonblocking(true)?;
        listen.set_nonblocking(true)?;
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (published, address) = (shared.clone(), address.map(str::to_owned));
        std::thread::Builder::new().name("pairing".to_owned()).spawn(move || {
            let wake: Rc<dyn Fn()> = Rc::new(wake);
            if let Err(error) = run(address, &listen, published.clone(), wake.clone()) {
                let mut shared = lock(&published);
                (shared.state.end, shared.changed) = (Some(Err(error)), true);
                drop(shared);
                wake();
            }
        })?;
        Ok(Pairing { shared, signal })
    }

    /// How it is, when that changed since the last call.
    pub fn take(&self) -> Option<PairState> {
        let mut shared = lock(&self.shared);
        std::mem::take(&mut shared.changed).then(|| shared.state.clone())
    }
    fn wish(&self, wish: Wish) {
        lock(&self.shared).wishes.push(wish);
        // A full socket already wakes the thread.
        let _ = (&self.signal).write(&[1]);
    }
    /// Pairs and connects. The first choice counts.
    pub fn choose(&self, id: &str) { self.wish(Wish::Choose(id.to_owned())); }
    /// Whether the other device shows `number`, the text the person saw. By now it may ask about another, which this does not answer.
    pub fn answer(&self, number: &str, same: bool) { self.wish(Wish::Answer(number.to_owned(), same)); }
}

#[derive(Default)]
struct Known { id: String, name: String, near: bool, paired: bool }

#[derive(Clone, Copy, PartialEq)]
enum Ask { Search, Pair, Trust, Connect }

struct Service {
    conn: Conn,
    /// The service's own name on the bus: nobody else is the agent's caller.
    owner: String,
    shared: Arc<Mutex<Shared>>,
    wake: Rc<dyn Fn()>,
    adapter: String,
    known: Vec<Known>,
    state: PairState,
    /// The call that waits for the person's answer.
    question: Option<Msg>,
    /// The device has shown a number, or wanted one typed.
    numbered: bool,
    asked: Vec<(u32, Ask)>,
}

fn run(address: Option<String>, listen: &UnixStream, shared: Arc<Mutex<Shared>>, wake: Rc<dyn Fn()>) -> Result<(), String> {
    let address = address.or_else(|| std::env::var("DBUS_SYSTEM_BUS_ADDRESS").ok().filter(|address| !address.is_empty()))
        .unwrap_or_else(|| "unix:path=/run/dbus/system_bus_socket".to_owned());
    let conn = Conn::open(&address)?;
    conn.limit(16 << 20);
    conn.add_match(&format!("type='signal',sender='{BLUEZ}'"))?;
    conn.add_match(&format!("type='signal',sender='{DBUS}',interface='{DBUS}',member='NameOwnerChanged',arg0='{BLUEZ}'"))?;
    let mut owner = Msg::call(DBUS, "/org/freedesktop/DBus", DBUS, "GetNameOwner");
    owner.s(BLUEZ);
    let owner = conn.call(owner, 5000).ok().and_then(|mut m| m.read_str().map(str::to_owned)).ok_or(OFF)?;
    let mut service = Service { conn, owner, shared, wake, adapter: String::new(), known: Vec::new(), state: PairState::default(), question: None, numbered: false, asked: Vec::new() };
    let mut objects = service.conn.call(Msg::call(BLUEZ, "/", OBJECTS, "GetManagedObjects"), 5000).map_err(|_| UNKNOWN)?;
    service.objects(&mut objects);
    if service.adapter.is_empty() { return Err(OFF.to_owned()); }
    let mut agent = Msg::call(BLUEZ, "/org/bluez", AGENTS, "RegisterAgent");
    agent.put(b'o', AGENT.as_ptr().cast(), AGENT.len()).s("KeyboardDisplay");
    service.conn.call(agent, 5000).map_err(|_| UNKNOWN)?;
    let search = Msg::call(BLUEZ, &service.adapter, ADAPTER, "StartDiscovery");
    service.ask(search, Ask::Search);
    service.publish();
    loop {
        // Taken before the loop, which would hold the lock that an answer needs.
        let wishes = std::mem::take(&mut lock(&service.shared).wishes);
        for wish in wishes { service.fulfil(wish); }
        match service.conn.pop() {
            Ok(Some(message)) => { service.hear(message)?; service.publish(); }
            Ok(None) => {
                service.publish();
                if !sleep(&service.conn, listen, None)? { break; }
            }
            Err(()) => return Err("the system bus closed".to_owned()),
        }
    }
    // The service itself ends the search and forgets the agent when the connection goes. A pairing would go on.
    if service.state.end.is_none() && let Some(device) = &service.state.connecting {
        let _ = service.conn.call(Msg::call(BLUEZ, &device.id, DEVICE, "CancelPairing"), 1000);
    }
    Ok(())
}

impl Service {
    fn ask(&mut self, call: Msg, ask: Ask) { if let Some(serial) = self.conn.send(call) { self.asked.push((serial, ask)); } }

    fn publish(&self) {
        let mut shared = lock(&self.shared);
        if shared.state == self.state { return; }
        shared.state.clone_from(&self.state);
        shared.changed = true;
        drop(shared);
        (self.wake)();
    }

    /// The search and all devices known from before, in `a{oa{sa{sv}}}`.
    fn objects(&mut self, m: &mut Msg) { entries(m, &mut |path, m| self.object(path, m)); }

    fn object(&mut self, path: &str, m: &mut Msg) {
        if !valid_path(path) { return; }
        entries(m, &mut |interface, m| match interface {
            ADAPTER => {
                let mut on = false;
                entries(m, &mut |key, m| if key == "Powered" { on = m.read_bool() == Some(true); });
                if on && self.adapter.is_empty() { self.adapter = path.to_owned(); }
            }
            DEVICE => self.device(path, m),
            _ => {}
        });
    }

    /// Its properties, or those that changed. One that only remembers a device from another day has no signal of it.
    fn device(&mut self, path: &str, m: &mut Msg) {
        let at = self.known.iter().position(|known| known.id == path).or_else(|| (self.known.len() < KNOWN).then(|| {
            self.known.push(Known { id: path.to_owned(), ..Known::default() });
            self.known.len() - 1
        }));
        let Some(known) = at.map(|at| &mut self.known[at]) else { return };
        entries(m, &mut |key, m| match key {
            "Name" => known.name = clean(m.read_str().unwrap_or(""), NAME, false),
            "RSSI" => known.near = true,
            "Paired" => known.paired = m.read_bool() == Some(true),
            _ => {}
        });
        if known.name.is_empty() || !known.near || known.paired { return; }
        // It keeps its place, and the name it was found with changes with it.
        let count = self.state.found.len();
        match self.state.found.iter_mut().find(|found| found.id == path) {
            Some(found) => found.name.clone_from(&known.name),
            None if count < FOUND => self.state.found.push(FoundDevice { id: path.to_owned(), name: known.name.clone() }),
            None => {}
        }
    }

    fn fulfil(&mut self, wish: Wish) {
        match wish {
            Wish::Choose(id) => {
                if self.state.connecting.is_some() || self.state.end.is_some() { return; }
                let Some(device) = self.state.found.iter().find(|found| found.id == id).cloned() else { return };
                // The search would slow it down.
                self.conn.send(Msg::call(BLUEZ, &self.adapter, ADAPTER, "StopDiscovery"));
                self.ask(Msg::call(BLUEZ, &id, DEVICE, "Pair"), Ask::Pair);
                self.state.connecting = Some(device);
            }
            Wish::Answer(number, same) => {
                if self.state.number.as_ref().is_none_or(|asked| !asked.asks || asked.text != number) { return; }
                let Some(call) = self.question.take() else { return };
                self.conn.send(if same { call.reply() } else { call.refuse(REFUSED, "not the same number") });
                self.state.number = None;
            }
        }
    }

    fn hear(&mut self, mut m: Msg) -> Result<(), String> {
        match m.kind() {
            METHOD_RETURN | ERROR => {
                let serial = m.reply_serial();
                let Some(at) = self.asked.iter().position(|(asked, _)| *asked == serial) else { return Ok(()) };
                let (_, ask) = self.asked.remove(at);
                self.answered(ask, &mut m);
            }
            // Any program on the bus can send a signal here directly.
            SIGNAL if m.sender() != self.owner && m.sender() != DBUS => {}
            SIGNAL if m.member() == "NameOwnerChanged" && m.interface() == DBUS => if self.state.end.is_none() { return Err("The Bluetooth service ended.".to_owned()); },
            SIGNAL if m.member() == "InterfacesAdded" && m.interface() == OBJECTS => if let Some(path) = m.read_str().map(str::to_owned) { self.object(&path, &mut m); },
            SIGNAL if m.member() == "PropertiesChanged" && m.interface() == PROPERTIES => {
                let path = m.path().to_owned();
                if m.read_str() == Some(DEVICE) { self.device(&path, &mut m); }
            }
            SIGNAL => {}
            _ => {
                let own = m.path() == AGENT && m.sender() == self.owner;
                let answer = if own { self.serve(&mut m) } else { Some(m.refuse(REFUSED, "not for you")) };
                match answer {
                    Some(answer) => if m.wants_reply() { self.conn.send(answer); },
                    None => self.question = Some(m),
                }
            }
        }
        Ok(())
    }

    /// What the service wants to know for a device. None: the person is asked.
    fn serve(&mut self, call: &mut Msg) -> Option<Msg> {
        let member = call.member().to_owned();
        if member == "Release" { return Some(call.reply()); }
        if member == "Cancel" { (self.question, self.state.number) = (None, None); return Some(call.reply()); }
        // Nobody here began anything with another device.
        let device = call.read_str().map(str::to_owned);
        if self.state.end.is_some() || self.state.connecting.is_none() || device.as_deref() != self.state.connecting.as_ref().map(|device| device.id.as_str()) {
            return Some(call.refuse(REFUSED, "nobody asked for this device"));
        }
        let number = |m: &mut Msg| m.read_u32().map(|number| format!("{number:06}"));
        match member.as_str() {
            "RequestPinCode" => { let mut answer = call.reply(); answer.s(OLD_PIN); return Some(answer); }
            "RequestAuthorization" | "AuthorizeService" => {}
            "DisplayPinCode" => self.state.number = call.read_str().map(|text| PairNumber { text: clean(text, 16, false), asks: false }),
            "DisplayPasskey" => self.state.number = number(call).map(|text| PairNumber { text, asks: false }),
            "RequestConfirmation" => if let Some(text) = number(call) {
                (self.state.number, self.numbered) = (Some(PairNumber { text, asks: true }), true);
                return None;
            },
            _ => return Some(call.refuse(REFUSED, "not possible here")),
        }
        self.numbered |= self.state.number.is_some();
        Some(call.reply())
    }

    fn answered(&mut self, ask: Ask, m: &mut Msg) {
        let failed = (m.kind() == ERROR).then(|| (m.error_name().to_owned(), clean(m.read_str().unwrap_or(""), REASON, false)));
        let Some(device) = self.state.connecting.as_ref().map(|device| device.id.clone()) else {
            // Another program may search already, and that finds it too.
            if let Some((name, _)) = failed && name != "org.bluez.Error.InProgress" { self.end(Err(if name == "org.bluez.Error.NotReady" { OFF } else { UNKNOWN }.to_owned())); }
            return;
        };
        match (ask, failed) {
            (Ask::Search, _) => {}
            (Ask::Pair, Some((name, why))) if name != "org.bluez.Error.AlreadyExists" => self.end(Err(reason(&name, &why, self.numbered))),
            // It may come back by itself, as it does after a pairing anywhere else.
            (Ask::Pair, _) => {
                self.state.number = None;
                let mut trust = Msg::call(BLUEZ, &device, PROPERTIES, "Set");
                trust.s(DEVICE).s("Trusted").open(b'v', "b").b(true).close();
                self.ask(trust, Ask::Trust);
            }
            (Ask::Trust, _) => self.ask(Msg::call(BLUEZ, &device, DEVICE, "Connect"), Ask::Connect),
            // A phone is paired and has nothing to be connected for.
            (Ask::Connect, Some((name, why))) if !why.contains("profile-unavailable") && name != "org.bluez.Error.AlreadyConnected" => self.end(Err(reason(&name, &why, self.numbered))),
            (Ask::Connect, _) => self.end(Ok(())),
        }
    }

    fn end(&mut self, end: Result<(), String>) {
        self.question = None;
        (self.state.number, self.state.end) = (None, Some(end));
    }
}

/// The service's reasons are names for programmers. `numbered`: a number was shown, which may be why the device refused.
fn reason(name: &str, why: &str, numbered: bool) -> String {
    match name.strip_prefix("org.bluez.Error.").unwrap_or("") {
        "AuthenticationFailed" | "AuthenticationRejected" | "AuthenticationCanceled" if numbered => "The number was not accepted.",
        "AuthenticationFailed" | "AuthenticationRejected" | "AuthenticationCanceled" => "Turn on pairing on the device and try again.",
        "AuthenticationTimeout" | "ConnectionAttemptFailed" => "It did not answer. Turn on pairing on the device and try again.",
        _ if why.contains("page-timeout") || why.contains("host is down") => "It did not answer. Turn on pairing on the device and try again.",
        _ => UNKNOWN,
    }.to_owned()
}
