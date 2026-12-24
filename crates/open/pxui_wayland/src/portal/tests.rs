//! The request encoding, the answer decoding, and the whole exchange against a fake portal: a second connection
//! on a private `dbus-daemon` that owns org.freedesktop.portal.Desktop, reads each FileChooser call and emits
//! the request's Response (open, several, save, a folder, cancel, a failed answer), and the portal-absent error.
use super::*;
use super::dialogs::FileDialogs;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn pd_wait(c: *mut RawConn, timeout_ms: c_int, connected: *mut c_int) -> *mut RawMsg;
}

#[test]
fn filters_locations_and_uris() {
    assert_eq!(globs("png; JPG;"), ["*.[pP][nN][gG]", "*.[jJ][pP][gG]"]);
    assert_eq!(globs("*"), ["*"]);
    assert_eq!(globs("tar.gz"), ["*.[tT][aA][rR].[gG][zZ]"]);
    assert_eq!(location(Some("/tmp/"), DialogKind::SaveFile), (Some("/tmp/"), None));
    assert_eq!(location(Some("/"), DialogKind::OpenFile), (Some("/"), None), "an existing folder");
    assert_eq!(location(Some("/nowhere/out.rays"), DialogKind::SaveFile), (Some("/nowhere"), Some("out.rays")));
    assert_eq!(location(Some("/nowhere/in.rays"), DialogKind::OpenFile), (Some("/nowhere"), None));
    assert_eq!(location(Some("out.rays"), DialogKind::SaveFile), (None, Some("out.rays")));
    assert_eq!(location(Some(""), DialogKind::SaveFile), (None, None));
    assert_eq!(uri_path("file:///tmp/a%20b%25.png"), Ok("/tmp/a b%.png".to_owned()));
    assert!(uri_path("file:///bad%00path").is_err());
    assert_eq!(uri_path("file://localhost/x"), Ok("/x".to_owned()));
    assert_eq!(uri_path("file:///caf%C3%A9/%e2%9c%93"), Ok("/café/\u{2713}".to_owned()));
    assert!(uri_path("file:///latin1/caf%E9").is_err_and(|e| e.contains("not UTF-8")), "a non-UTF-8 path is an error, not a lossy path");
    assert!(uri_path("file:///bad%2").is_err() && uri_path("file:///bad%zz").is_err());
    assert!(uri_path("https://example.org/x").is_err() && uri_path("file://other-host/x").is_err());
}

/// A spawned daemon, terminated on drop.
struct Daemon(Child);
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A bus without the installed services: `--session` would offer to start the machine's own portal.
fn private_bus() -> Option<(Daemon, String)> {
    let mut child = Command::new("dbus-daemon")
        .arg(concat!("--config-file=", env!("CARGO_MANIFEST_DIR"), "/src/portal/test-bus.conf"))
        .args(["--nofork", "--nopidfile", "--print-address=1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut line = String::new();
    BufReader::new(child.stdout.take()?).read_line(&mut line).ok()?;
    Some((Daemon(child), line.trim().to_owned()))
}

fn settings_changed(fake: &Conn, namespace: &str, key: &str, value: u32) {
    // SAFETY: NUL-terminated static names, with the wrapped message owned by Rust.
    let mut signal = Msg(NonNull::new(unsafe {
        pd_new_signal(c"/org/freedesktop/portal/desktop".as_ptr(), c"org.freedesktop.portal.Settings".as_ptr(), c"SettingChanged".as_ptr())
    }).unwrap());
    signal.s(namespace).s(key).open(b'v', "u").u(value).close();
    fake.send(signal).expect("setting change sent");
}

/// A socket in front of `bus` that passes everything on only after `wait`, or never without a bus.
fn slow_bus(name: &str, bus: Option<(&str, Duration)>) -> String {
    use std::os::linux::net::SocketAddrExt as _;
    use std::os::unix::net::{SocketAddr, UnixListener};
    let own = format!("pxui-bus-{name}-{}", std::process::id());
    let listener = UnixListener::bind_addr(&SocketAddr::from_abstract_name(&own).unwrap()).unwrap();
    let real = bus.map(|(address, wait)| {
        let of = |key| address.split([':', ',']).find_map(|part| part.strip_prefix(key));
        let to = of("path=").map(|path| SocketAddr::from_pathname(path).unwrap()).or_else(|| Some(SocketAddr::from_abstract_name(of("abstract=")?).unwrap()));
        (to.expect("a unix socket"), wait)
    });
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for client in listener.incoming().flatten() {
            let Some((real, wait)) = &real else { held.push(client); continue };
            std::thread::sleep(*wait);
            let server = UnixStream::connect_addr(real).unwrap();
            for (mut from, mut to) in [(client.try_clone().unwrap(), server.try_clone().unwrap()), (server, client)] {
                std::thread::spawn(move || { let _ = std::io::copy(&mut from, &mut to); let _ = to.shutdown(std::net::Shutdown::Both); });
            }
        }
    });
    format!("unix:abstract={own}")
}

#[test]
fn a_bus_that_says_nothing_has_a_time_limit_and_holds_up_no_other() {
    let silent = slow_bus("silent", None);
    let began = Instant::now();
    assert_eq!(Conn::open_within(&silent, 200).err().unwrap(), "the bus does not answer");
    assert!((200..5000).contains(&began.elapsed().as_millis()));
    let began = Instant::now();
    assert!(Conn::open("unix:path=/nonexistent/bus").is_err());
    assert!(began.elapsed() < Duration::from_secs(5));

    // Dropping a service that waits for a bus does not wait with it.
    let began = Instant::now();
    drop((super::tray::Tray::serve(Some(&silent), Box::new(|| {})).unwrap(), super::disks::Disks::watch(Some(&silent), Box::new(|| {})).unwrap(),
        super::notifications::Notifications::serve("test", "1", Some(&silent), Box::new(|| {})).unwrap()));
    let dialogs = FileDialogs::serve(Some(&silent), Box::new(|| {})).unwrap();
    dialogs.show(&[], None, DialogKind::OpenFile).unwrap();
    drop(dialogs);
    assert!(began.elapsed() < Duration::from_secs(5));
    let Some((_daemon, address)) = private_bus() else {
        println!("RAYS_TEST_SKIP: pxui_wayland bus limits: no dbus-daemon");
        return;
    };
    let waiting = std::thread::spawn(move || Conn::open_within(&silent, 2000).is_err());
    std::thread::sleep(Duration::from_millis(100));
    let conn = Conn::open(&address).unwrap();
    assert!(conn.unique_name().starts_with(':') && conn.add_match(OWNER_RULE).is_ok());
    assert!(!waiting.is_finished(), "a healthy bus answers while another does not");

    // One that answers late is only late.
    let late = Conn::open_within(&slow_bus("late", Some((&address, Duration::from_millis(400)))), 5000).unwrap();
    assert_ne!(late.unique_name(), conn.unique_name());
    late.add_match(OWNER_RULE).unwrap();
    assert!(waiting.join().unwrap());
}

#[test]
fn settings_portal_wakes_only_for_changes() {
    let Some((_daemon, address)) = private_bus() else {
        println!("RAYS_TEST_SKIP: pxui_wayland settings: no dbus-daemon to run a fake portal on");
        return;
    };
    let fake = Conn::open(&address).unwrap();
    let mut request = Msg::call(DBUS, "/org/freedesktop/DBus", DBUS, "RequestName");
    request.s(DESKTOP).u(4);
    assert_eq!(fake.call(request, 1000).unwrap().read_u32(), Some(1));

    let (sender, woken) = std::sync::mpsc::channel();
    let preferences = super::settings::Preferences::start(address, Box::new(move || { let _ = sender.send(()); })).unwrap();
    assert_eq!(preferences.snapshot(), (0, false));

    let mut call = next_call(&fake);
    assert_eq!(call.member(), "ReadAll");
    assert!(call.enter());
    let namespace = "org.freedesktop.appearance";
    assert_eq!(call.read_str(), Some(namespace));
    // SAFETY: a reply to the live call.
    let mut reply = Msg(NonNull::new(unsafe { pd_new_reply(call.0.as_ptr()) }).unwrap());
    reply.open(b'a', "{sa{sv}}").open(b'e', "").s(namespace).open(b'a', "{sv}");
    option(&mut reply, "color-scheme", "u", &mut |m| { m.u(1); });
    option(&mut reply, "reduced-motion", "u", &mut |m| { m.u(1); });
    reply.close().close().close();
    fake.send(reply).expect("initial settings sent");
    let wake = |appearance| {
        woken.recv_timeout(Duration::from_secs(2)).expect("a wake for a change");
        assert_eq!(preferences.snapshot(), appearance);
    };
    wake((2, true));
    settings_changed(&fake, namespace, "color-scheme", 2);
    wake((1, true));
    settings_changed(&fake, namespace, "reduced-motion", 0);
    wake((1, false));

    settings_changed(&fake, namespace, "color-scheme", 2);
    settings_changed(&fake, "org.freedesktop.unrelated", "color-scheme", 1);
    assert!(woken.recv_timeout(Duration::from_millis(100)).is_err(), "a wake without a change");
    assert_eq!(preferences.snapshot(), (1, false));

    drop(fake);
    wake((0, false));
}

/// What the fake portal read from one request.
#[derive(Debug, Default, PartialEq)]
struct Seen {
    member: String,
    parent: String,
    title: String,
    token: String,
    multiple: bool,
    directory: bool,
    filters: Vec<(String, Vec<(u32, String)>)>,
    folder: Vec<u8>,
    name: String,
}

fn owned(m: &mut Msg) -> String {
    m.read_str().unwrap_or("").to_owned()
}

fn flag(m: &mut Msg) -> bool {
    m.get(b'b').is_some_and(|v| v[..4] != [0; 4])
}

fn next_call(fake: &Conn) -> Msg {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        assert!(Instant::now() < deadline, "the fake portal got no call");
        let mut connected = 0;
        // SAFETY: a live connection; the popped message is ours.
        if let Some(m) = NonNull::new(unsafe { pd_wait(fake.raw.as_ptr(), 50, &mut connected) }).map(Msg)
            && m.kind() == 1
        {
            return m;
        }
    }
}

/// Reads the next FileChooser call on `fake`, replies with its request handle and answers on that request with
/// `code` and `uris`.
fn serve(fake: &Conn, code: u32, uris: &[&str]) -> Seen {
    let mut call = next_call(fake);
    let mut seen = Seen { member: call.member().to_owned(), ..Seen::default() };
    // SAFETY: the call is live; the sender string is copied at once.
    let sender = text(unsafe { pd_sender(call.0.as_ptr()) }).trim_start_matches(':').replace('.', "_");
    seen.parent = owned(&mut call);
    seen.title = owned(&mut call);
    assert!(call.enter(), "options");
    while call.arg() == b'e' {
        call.enter();
        let key = owned(&mut call);
        assert!(call.enter(), "{key} is a variant");
        match key.as_str() {
            "handle_token" => seen.token = owned(&mut call),
            "multiple" => seen.multiple = flag(&mut call),
            "directory" => seen.directory = flag(&mut call),
            "current_name" => seen.name = owned(&mut call),
            "current_folder" => {
                call.enter();
                while let Some(v) = call.get(b'y') {
                    seen.folder.push(v[0]);
                }
                call.leave();
            }
            "filters" => {
                call.enter();
                while call.arg() == b'r' {
                    call.enter();
                    let name = owned(&mut call);
                    let mut globs = Vec::new();
                    call.enter();
                    while call.arg() == b'r' {
                        call.enter();
                        let kind = call.read_u32().unwrap_or(9);
                        globs.push((kind, owned(&mut call)));
                        call.leave();
                    }
                    call.leave();
                    call.leave();
                    seen.filters.push((name, globs));
                }
                call.leave();
            }
            // SAFETY: a live message; steps past the value
            _ => unsafe { pd_next(call.0.as_ptr()); },
        }
        call.leave();
        call.leave();
    }
    let handle = format!("{DESKTOP_PATH}/request/{sender}/{}", seen.token);
    // SAFETY: a reply to the live call.
    let mut reply = Msg(NonNull::new(unsafe { pd_new_reply(call.0.as_ptr()) }).unwrap());
    reply.put(b'o', handle.as_ptr().cast(), handle.len());
    fake.send(reply).expect("reply sent");
    if code == u32::MAX {
        // accepted: the dialog stays open
        return seen;
    }
    let (p, i, m) = (cstr(&handle), cstr("org.freedesktop.portal.Request"), cstr("Response"));
    // SAFETY: NUL-terminated names.
    let mut signal = Msg(NonNull::new(unsafe { pd_new_signal(p.as_ptr(), i.as_ptr(), m.as_ptr()) }).unwrap());
    signal.u(code).open(b'a', "{sv}");
    if !uris.is_empty() {
        option(&mut signal, "uris", "as", &mut |m| {
            m.open(b'a', "s");
            for uri in uris {
                m.s(uri);
            }
            m.close();
        });
    }
    signal.close();
    fake.send(signal).expect("response sent");
    seen
}

fn ask(portal: &mut Portal, parent: &str, filters: &[DialogFilter], location: Option<&str>, kind: DialogKind) -> Result<i64, String> {
    let id = next_dialog();
    portal.show(id, parent, filters, location, kind).map(|()| id)
}

/// Pumps until the portal delivers a dialog's outcome.
fn answer(portal: &mut Portal) -> (i64, Result<Vec<String>, String>) {
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut events = Vec::new();
    loop {
        portal.pump(&mut events);
        if let Some(Event::FileDialog { id, result }) = events.pop() {
            assert!(events.is_empty(), "one event per answer");
            return (id, result);
        }
        assert!(Instant::now() < deadline, "no FileDialog event within 3 s");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn fake_portal() {
    let Some((_daemon, address)) = private_bus() else {
        println!("RAYS_TEST_SKIP: pxui_wayland portal: no dbus-daemon to run a fake portal on");
        return;
    };
    let absent = Some(NO_FILE_DIALOG.to_owned());
    assert_eq!(Portal::connect(Some(&address)).err(), absent, "no portal on the bus");
    assert_eq!(Portal::connect(Some("unix:path=/nonexistent/pxui-bus")).err(), absent, "no bus");

    let fake = Conn::open(&address).expect("fake portal connection");
    let mut request = Msg::call(DBUS, "/org/freedesktop/DBus", DBUS, "RequestName");
    request.s(DESKTOP).u(4);
    assert_eq!(fake.call(request, 1000).ok().and_then(|mut r| r.read_u32()), Some(1), "the fake owns the portal name");
    let mut portal = Portal::connect(Some(&address)).expect("the fake portal answers");
    let images = [DialogFilter { name: "Images".into(), pattern: "png;jpg".into() }, DialogFilter { name: "All".into(), pattern: "*".into() }];
    let image_globs = vec![
        ("Images".to_owned(), vec![(0, "*.[pP][nN][gG]".to_owned()), (0, "*.[jJ][pP][gG]".to_owned())]),
        ("All".to_owned(), vec![(0, "*".to_owned())]),
    ];

    let id = ask(&mut portal, "wayland:exported", &images, Some("/tmp/"), DialogKind::OpenFile).expect("open");
    let seen = serve(&fake, 0, &["file:///tmp/a%20b.png"]);
    assert_eq!((seen.member.as_str(), seen.parent.as_str(), seen.title.as_str()), ("OpenFile", "wayland:exported", "Open File"));
    assert_eq!(seen.token, format!("pxui_dialog{id}"));
    assert_eq!((seen.multiple, seen.directory, &seen.filters, seen.folder.as_slice()), (false, false, &image_globs, &b"/tmp/\0"[..]));
    assert_eq!(answer(&mut portal), (id, Ok(vec!["/tmp/a b.png".to_owned()])));

    let id = ask(&mut portal, "", &images, None, DialogKind::OpenFiles).expect("open several");
    let seen = serve(&fake, 0, &["file:///tmp/one.png", "file:///tmp/caf%C3%A9.jpg"]);
    assert!(seen.multiple && !seen.directory && seen.folder.is_empty() && seen.parent.is_empty());
    assert_eq!(answer(&mut portal), (id, Ok(vec!["/tmp/one.png".to_owned(), "/tmp/café.jpg".to_owned()])));

    let id = ask(&mut portal, "", &images[..1], Some("/nowhere/out.png"), DialogKind::SaveFile).expect("save");
    let seen = serve(&fake, 0, &["file:///nowhere/renamed.png"]);
    assert_eq!((seen.member.as_str(), seen.name.as_str(), seen.folder.as_slice()), ("SaveFile", "out.png", &b"/nowhere\0"[..]));
    assert_eq!(answer(&mut portal), (id, Ok(vec!["/nowhere/renamed.png".to_owned()])));

    let id = ask(&mut portal, "", &images, None, DialogKind::OpenFolder).expect("folder");
    let seen = serve(&fake, 0, &["file:///home"]);
    assert!(seen.directory && !seen.multiple && seen.filters.is_empty(), "a folder dialog has no file filters: {seen:?}");
    assert_eq!(answer(&mut portal), (id, Ok(vec!["/home".to_owned()])));

    let id = ask(&mut portal, "", &[], None, DialogKind::OpenFile).expect("cancelled");
    serve(&fake, 1, &[]);
    assert_eq!(answer(&mut portal), (id, Ok(Vec::new())), "a cancel chooses nothing");

    let id = ask(&mut portal, "", &[], None, DialogKind::OpenFile).expect("ended");
    serve(&fake, 2, &[]);
    assert!(matches!(answer(&mut portal), (got, Err(_)) if got == id), "a dialog that ended otherwise is an error");

    let id = ask(&mut portal, "", &[], None, DialogKind::OpenFile).expect("not UTF-8");
    serve(&fake, 0, &["file:///latin1/caf%E9"]);
    assert!(matches!(answer(&mut portal), (got, Err(e)) if got == id && e.contains("not UTF-8")));

    // one dialog the portal accepted (its call answered, no Response yet) and seven unanswered calls
    let accepted = ask(&mut portal, "", &[], None, DialogKind::OpenFile).expect("accepted");
    serve(&fake, u32::MAX, &[]);
    let mut events = Vec::new();
    portal.pump(&mut events);
    assert!(events.is_empty(), "an accepted dialog has no answer yet");
    let mut ids: Vec<i64> = (1..MAX_OPEN).map(|_| ask(&mut portal, "", &[], None, DialogKind::OpenFile).expect("eight at once")).collect();
    ids.push(accepted);
    ids.sort();
    assert!(ask(&mut portal, "", &[], None, DialogKind::OpenFile).is_err(), "a ninth open dialog is an error");
    drop(fake);
    let mut answered = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(3);
    while answered.len() < ids.len() && Instant::now() < deadline {
        let mut events = Vec::new();
        portal.pump(&mut events);
        answered.extend(events.into_iter().filter_map(|e| match e {
            Event::FileDialog { id, result: Err(_) } => Some(id),
            _ => None,
        }));
        std::thread::sleep(Duration::from_millis(5));
    }
    answered.sort();
    assert_eq!(answered, ids, "a portal that leaves the bus fails its open dialogs, the accepted one too (NameOwnerChanged)");
}

fn own_portal(fake: &Conn) {
    let mut request = Msg::call(DBUS, "/org/freedesktop/DBus", DBUS, "RequestName");
    request.s(DESKTOP).u(4);
    assert_eq!(fake.call(request, 1000).unwrap().read_u32(), Some(1));
}

/// Waits until this many programs are on the bus, `watcher` among them.
fn programs(watcher: &Conn, wanted: usize) {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let mut names = watcher.call(Msg::call(DBUS, "/org/freedesktop/DBus", DBUS, "ListNames"), 1000).unwrap();
        assert!(names.enter());
        let mut found = 0;
        while let Some(name) = names.read_str() { found += usize::from(name.starts_with(':')); }
        if found == wanted { return; }
        assert!(Instant::now() < deadline, "{found} programs on the bus instead of {wanted}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn file_dialogs_need_no_window() {
    let Some((_daemon, address)) = private_bus() else {
        println!("RAYS_TEST_SKIP: pxui_wayland file dialogs: no dbus-daemon to run a fake portal on");
        return;
    };
    let (sender, woken) = std::sync::mpsc::channel();
    let dialogs = FileDialogs::serve(Some(&address), Box::new(move || { let _ = sender.send(()); })).unwrap();
    let answer = || {
        woken.recv_timeout(Duration::from_secs(3)).expect("no wake for an answer");
        dialogs.take().expect("an answer after the wake")
    };
    let watcher = Conn::open(&address).unwrap();
    let id = dialogs.show(&[], None, DialogKind::OpenFile).unwrap();
    assert_eq!(answer(), (id, Err(NO_FILE_DIALOG.to_owned())), "no portal");
    programs(&watcher, 1);

    let fake = Conn::open(&address).unwrap();
    own_portal(&fake);
    let images = [DialogFilter { name: "Images".into(), pattern: "png".into() }];
    let id = dialogs.show(&images, Some("/nowhere/out.png"), DialogKind::SaveFile).unwrap();
    let seen = serve(&fake, 0, &["file:///nowhere/a%20b.png"]);
    assert_eq!((seen.member.as_str(), seen.parent.as_str(), seen.name.as_str(), seen.folder.as_slice()), ("SaveFile", "", "out.png", &b"/nowhere\0"[..]));
    assert_eq!(seen.filters, [("Images".to_owned(), vec![(0, "*.[pP][nN][gG]".to_owned())])]);
    assert_eq!(answer(), (id, Ok(vec!["/nowhere/a b.png".to_owned()])));
    let id = dialogs.show(&[], None, DialogKind::OpenFolder).unwrap();
    assert!(serve(&fake, 1, &[]).directory);
    assert_eq!(answer(), (id, Ok(Vec::new())), "a cancel chooses nothing");
    let id = dialogs.show(&[], Some("/a\0b/"), DialogKind::OpenFile).unwrap();
    serve(&fake, 0, &["https://example.test/x"]);
    assert!(matches!(answer(), (got, Err(_)) if got == id));

    // Between dialogs it is not on the bus, so nothing there wakes it.
    programs(&watcher, 2);
    drop(fake);
    programs(&watcher, 1);
    assert!(woken.recv_timeout(Duration::from_millis(100)).is_err() && dialogs.take().is_none());

    let fake = Conn::open(&address).unwrap();
    own_portal(&fake);
    let mut ids: Vec<i64> = (0..MAX_OPEN).map(|_| dialogs.show(&[], None, DialogKind::OpenFile).unwrap()).collect();
    assert!(dialogs.show(&[], None, DialogKind::OpenFile).is_err(), "a ninth open dialog is an error");
    ids.iter().for_each(|_| { serve(&fake, u32::MAX, &[]); });
    programs(&watcher, 3);
    drop(fake);
    while !ids.is_empty() {
        let (id, result) = dialogs.take().unwrap_or_else(|| answer());
        assert!(result.is_err_and(|error| error.contains("exited")));
        ids.retain(|open| *open != id);
    }
    programs(&watcher, 1);

    let fake = Conn::open(&address).unwrap();
    own_portal(&fake);
    dialogs.show(&[], None, DialogKind::OpenFile).unwrap();
    serve(&fake, u32::MAX, &[]);
    programs(&watcher, 3);
    drop(dialogs);
    programs(&watcher, 2);
}

fn notify(client: &Conn, app: &str, replaces: u32, summary: &str, body: &str, actions: &[&str], urgency: u8, timeout: i32) -> u32 {
    let mut call = Msg::call("org.freedesktop.Notifications", "/org/freedesktop/Notifications", "org.freedesktop.Notifications", "Notify");
    call.s(app).u(replaces).s("icon").s(summary).s(body).open(b'a', "s");
    for action in actions { call.s(action); }
    call.close().open(b'a', "{sv}");
    option(&mut call, "sound-name", "s", &mut |m| { m.s("bell"); });
    option(&mut call, "urgency", "y", &mut |m| { m.y(urgency); });
    call.close().put(b'i', (&timeout as *const i32).cast(), 0);
    client.call(call, 2000).unwrap().read_u32().unwrap()
}

/// The next signal to `client`: its member, the id, and the reason or the action's key.
fn heard(client: &Conn) -> (String, u32, String) {
    loop {
        let mut connected = 0;
        // SAFETY: a live connection; the message is ours.
        let mut m = Msg(NonNull::new(unsafe { pd_wait(client.raw.as_ptr(), 2000, &mut connected) }).expect("a signal"));
        if m.kind() != SIGNAL || m.path() != "/org/freedesktop/Notifications" { continue; }
        let (member, id) = (m.member().to_owned(), m.read_u32().unwrap());
        return (member, id, if m.arg() == b'u' { m.read_u32().unwrap().to_string() } else { m.read_str().unwrap().to_owned() });
    }
}

#[test]
fn notifications_are_bounded_cleaned_and_answered() {
    use super::notifications::{NotificationEnd, Notifications};
    let Some((daemon, address)) = private_bus() else {
        println!("RAYS_TEST_SKIP: pxui_wayland notifications: no dbus-daemon to serve on");
        return;
    };
    let (sender, woken) = std::sync::mpsc::channel();
    let wake = move || { let sender = sender.clone(); Box::new(move || { let _ = sender.send(()); }) as Box<dyn Fn() + Send> };
    let service = Notifications::serve("PxOS", "1", Some(&address), wake()).unwrap();
    let client = Conn::open(&address).unwrap();
    let ask = |member: &str| {
        let call = || Msg::call("org.freedesktop.Notifications", "/org/freedesktop/Notifications", "org.freedesktop.Notifications", member);
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            match client.call(call(), 2000) {
                Err(error) if error.contains("was not provided") && Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
                answer => return answer,
            }
        }
    };
    let mut capabilities = ask("GetCapabilities").unwrap();
    assert!(capabilities.enter());
    assert_eq!((capabilities.read_str().map(str::to_owned), capabilities.read_str().map(str::to_owned), capabilities.arg()), (Some("actions".into()), Some("body".into()), 0));
    assert_eq!(ask("GetServerInformation").unwrap().read_str(), Some("PxOS"));
    assert!(ask("Notify").is_err() && ask("Bogus").is_err());
    assert!(service.take().is_none());

    let first = notify(&client, "mail\n", 0, "\u{202e}New\tletter\u{7}", "From  <b>Ada</b>\n\n Hello", &["default", "Open", "later", "Later", "x", ""], 1, 2500);
    woken.recv_timeout(Duration::from_secs(2)).unwrap();
    let list = service.take().unwrap();
    assert_eq!((list.len(), list[0].id, list[0].app.as_str(), list[0].summary.as_str(), list[0].body.as_str()), (1, first, "mail", "New letter", "From <b>Ada</b>\nHello"));
    assert_eq!((list[0].default_action, list[0].actions.as_slice(), list[0].timeout, list[0].critical), (true, &["Later".to_owned()][..], Some(2500), false));

    assert_eq!(notify(&client, "mail", first, "Two letters", &"é".repeat(1000), &["later", "Later"], 2, -1), first);
    let list = service.take().unwrap();
    assert_eq!((list.len(), list[0].body.len(), list[0].timeout, list[0].critical), (1, 480, None, true));
    // Another program cannot write over it, and an unknown id is its own.
    let other = Conn::open(&address).unwrap();
    assert_ne!(notify(&other, "evil", first, "Not mail", "", &[], 0, 0), first);
    assert_eq!(notify(&other, "volume", 9991, "50 %", "", &[], 0, 0), 9991);
    assert_eq!(notify(&other, "volume", 9991, "60 %", "", &[], 0, 0), 9991);
    assert_eq!(service.take().unwrap().iter().map(|n| n.summary.as_str()).collect::<Vec<_>>(), ["Two letters", "Not mail", "60 %"]);

    service.end(first, NotificationEnd::Action(0));
    assert_eq!(heard(&client), ("ActionInvoked".into(), first, "later".into()));
    assert_eq!(heard(&client), ("NotificationClosed".into(), first, "2".into()));
    service.end(first, NotificationEnd::Expired);
    let last = notify(&client, "mail", 0, "Third", "", &[], 1, 0);
    service.end(last, NotificationEnd::Expired);
    assert_eq!(heard(&client), ("NotificationClosed".into(), last, "1".into()));
    let mut close = Msg::call("org.freedesktop.Notifications", "/org/freedesktop/Notifications", "org.freedesktop.Notifications", "CloseNotification");
    close.u(9991);
    client.call(close, 2000).unwrap();
    assert_eq!(service.take().unwrap().len(), 1);

    // One program's flood keeps its three newest and counts the rest; a critical one stays.
    let flood = Conn::open(&address).unwrap();
    let critical = notify(&flood, "flood", 0, "Disk full", "", &[], 2, 1);
    for index in 0..500 { notify(&flood, "flood", 0, &index.to_string(), "", &[], 1, 0); }
    let list = service.take().unwrap();
    assert_eq!(list.iter().map(|n| n.summary.as_str()).collect::<Vec<_>>(), ["Not mail", "Disk full", "498", "499"]);
    assert_eq!((list[1].id, list[2].collapsed, list[3].collapsed), (critical, 0, 498));
    // Many names together stay within the total, and never push a critical one out.
    for index in 0..50 { notify(&flood, &format!("app {index}"), 0, "x", "", &[], 1, 0); }
    let list = service.take().unwrap();
    assert!(list.len() == 8 && list.iter().any(|n| n.id == critical));

    let second = Notifications::serve("Other", "1", Some(&address), wake()).unwrap();
    while woken.recv_timeout(Duration::from_secs(2)).is_ok() { if let Some(why) = second.take_failure() { assert_eq!(why, "another program already shows them"); break; } }
    drop(second);
    drop(daemon);
    let end = Instant::now() + Duration::from_secs(5);
    while service.take_failure().is_none_or(|why| why != "the session bus closed") { assert!(Instant::now() < end); std::thread::sleep(Duration::from_millis(5)); }
}

/// The desktop of a session may start before the session's bus and outlive it; its tray and notifications then come by themselves.
#[test]
fn a_desktops_services_follow_the_bus() {
    use super::{notifications::Notifications, tray::Tray};
    let folder = std::env::temp_dir().join(format!("pxui-bus-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let address = format!("unix:path={}", folder.join("bus").display());
    let bus = || Command::new("dbus-daemon").arg(concat!("--config-file=", env!("CARGO_MANIFEST_DIR"), "/src/portal/test-bus.conf"))
        .args(["--nofork", "--nopidfile", &format!("--address={address}")]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map(Daemon);
    let notices = Notifications::serve_next("PxOS", "1", Some(&address), Box::new(|| {})).unwrap();
    let tray = Tray::serve_next(Some(&address), Box::new(|| {})).unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    let wait = |what: &mut dyn FnMut() -> bool| while !what() { assert!(Instant::now() < end); std::thread::sleep(Duration::from_millis(5)); };
    let mut ids = Vec::new();
    for round in 0..3 {
        wait(&mut || notices.take_failure().is_some());
        wait(&mut || tray.take_failure().is_some());
        let Ok(daemon) = bus() else {
            println!("RAYS_TEST_SKIP: pxui_wayland following the bus: no dbus-daemon");
            return;
        };
        for name in ["org.freedesktop.Notifications", "org.kde.StatusNotifierWatcher"] {
            wait(&mut || Conn::open(&address).is_ok_and(|conn| {
                let mut owned = Msg::call(DBUS, "/org/freedesktop/DBus", DBUS, "NameHasOwner");
                owned.s(name);
                conn.call(owned, 2000).is_ok_and(|mut m| m.read_bool() == Some(true))
            }));
        }
        let program = Conn::open(&address).unwrap();
        notify(&program, "mail", 0, &format!("Round {round}"), "", &[], 1, 0);
        assert_eq!(notices.take().unwrap().len(), 1);
        let mut register = Msg::call("org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher", "org.kde.StatusNotifierWatcher", "RegisterStatusNotifierItem");
        register.s("/Item");
        program.call(register, 2000).unwrap();
        tray_program(&program, "Mail", &mut |_| false);
        wait(&mut || tray.take().is_some_and(|items| { ids.extend(items.iter().map(|item| item.id)); !items.is_empty() }));
        // The first bus closes at once, and that is no reason to give up either.
        if round > 0 { std::thread::sleep(Duration::from_millis(1100)); }
        drop(daemon);
        wait(&mut || notices.take().is_some_and(|list| list.is_empty()));
        wait(&mut || tray.take().is_some_and(|items| items.is_empty()));
    }
    assert_eq!(ids, [1, 2, 3], "an item of one bus is never one of the next");
    // Dropping them while they wait ends their threads.
    drop((notices, tray));
    let _ = std::fs::remove_dir_all(&folder);
}

/// The first in line has the notifications as soon as the one before is gone.
#[test]
fn notifications_wait_in_line() {
    use super::notifications::Notifications;
    let Some((_daemon, address)) = private_bus() else {
        println!("RAYS_TEST_SKIP: pxui_wayland notifications in line: no dbus-daemon");
        return;
    };
    let first = Conn::open(&address).unwrap();
    let mut own = Msg::call(DBUS, "/org/freedesktop/DBus", DBUS, "RequestName");
    own.s("org.freedesktop.Notifications").u(4);
    first.call(own, 2000).unwrap();
    let service = Notifications::serve_next("PxOS", "1", Some(&address), Box::new(|| {})).unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    while service.take_failure().is_none_or(|why| why != "another program already shows them") { assert!(Instant::now() < end); std::thread::sleep(Duration::from_millis(5)); }
    drop(first);
    let client = Conn::open(&address).unwrap();
    notify(&client, "mail", 0, "Now ours", "", &[], 1, 0);
    assert_eq!(service.take().unwrap().len(), 1);
}

/// What a program with a tray item answers to one call, or to none.
fn tray_program(program: &Conn, title: &str, serve: &mut dyn FnMut(&mut Msg) -> bool) {
    let mut call = next_call(program);
    let mut reply = call.reply();
    match call.member() {
        "GetAll" => {
            reply.open(b'a', "{sv}");
            option(&mut reply, "Id", "s", &mut |m| { m.s("chrome_status_icon_1"); });
            option(&mut reply, "Title", "s", &mut |m| { m.s(title); });
            option(&mut reply, "Status", "s", &mut |m| { m.s("Active"); });
            option(&mut reply, "ItemIsMenu", "b", &mut |m| { m.b(false); });
            option(&mut reply, "Menu", "o", &mut |m| { m.put(b'o', "/Menu".as_ptr().cast(), 5); });
            option(&mut reply, "ToolTip", "(sa(iiay)ss)", &mut |m| {
                m.open(b'r', "").s("icon").open(b'a', "(iiay)").open(b'r', "").i(1).i(1).open(b'a', "y").y(9).close().close().close().s("Safe\n1").s("Locked").close();
            });
            reply.close();
        }
        "GetLayout" => {
            let parent = call.read_i32().unwrap();
            assert_eq!(call.read_i32(), Some(1));
            reply.u(7).open(b'r', "").i(parent).open(b'a', "{sv}").close().open(b'a', "v");
            let mut row = |id: i32, properties: &[(&str, &str)]| {
                reply.open(b'v', "(ia{sv}av)").open(b'r', "").i(id).open(b'a', "{sv}");
                for (key, value) in properties {
                    match *value {
                        "true" | "false" => option(&mut reply, key, "b", &mut |m| { m.b(*value == "true"); }),
                        "1" => option(&mut reply, key, "i", &mut |m| { m.i(1); }),
                        text => option(&mut reply, key, "s", &mut |m| { m.s(text); }),
                    }
                }
                reply.close().open(b'a', "v").close().close().close();
            };
            if parent == 0 {
                row(1, &[("type", "separator")]);
                row(2, &[("label", "_Lock a__b"), ("enabled", "true")]);
                row(3, &[("label", "Hidden"), ("visible", "false")]);
                row(4, &[("type", "separator")]);
                row(5, &[("label", "Off"), ("enabled", "false")]);
                row(6, &[("label", "On"), ("toggle-state", "1")]);
                row(7, &[("label", "More"), ("children-display", "submenu")]);
            } else {
                row(8, &[("label", "Quit")]);
            }
            reply.close().close();
        }
        "AboutToShow" => { reply.b(false); }
        _ => if !serve(&mut call) { return; },
    }
    program.send(reply).unwrap();
}

#[test]
fn the_tray_names_programs_and_reads_their_menus() {
    use super::tray::{Tray, TrayItem, TrayRow};
    let Some((daemon, address)) = private_bus() else {
        println!("RAYS_TEST_SKIP: pxui_wayland tray: no dbus-daemon to serve on");
        return;
    };
    let (sender, woken) = std::sync::mpsc::channel();
    let wake = move || { let sender = sender.clone(); Box::new(move || { let _ = sender.send(()); }) as Box<dyn Fn() + Send> };
    let tray = Tray::serve(Some(&address), wake()).unwrap();
    let watcher = |member: &str| Msg::call("org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher", "org.kde.StatusNotifierWatcher", member);
    let program = Conn::open(&address).unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    let get = |name: &str| {
        let mut call = Msg::call("org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher", "org.freedesktop.DBus.Properties", "Get");
        call.s("org.kde.StatusNotifierWatcher").s(name);
        call
    };
    let mut host = loop {
        match program.call(get("IsStatusNotifierHostRegistered"), 2000) {
            Ok(host) => break host,
            Err(error) => assert!(error.contains("was not provided") && Instant::now() < end, "{error}"),
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(host.enter() && host.read_bool() == Some(true));
    let mut register = watcher("RegisterStatusNotifierItem");
    register.s("/Item");
    program.call(register, 2000).unwrap();
    tray_program(&program, "", &mut |_| false);
    woken.recv_timeout(Duration::from_secs(2)).unwrap();
    let item = tray.take().unwrap().remove(0);
    assert_eq!(item, TrayItem { id: item.id, name: "Safe 1".into(), passive: false, opens: true });

    // A menu, one level at a time.
    let menu = |parent| {
        tray.open(item.id, parent);
        for _ in 0..2 { tray_program(&program, "", &mut |_| false); }
        woken.recv_timeout(Duration::from_secs(2)).unwrap();
        tray.take_menu().unwrap()
    };
    let row = |id, label: &str| TrayRow { id, label: label.into(), ..TrayRow::default() };
    assert_eq!(menu(0).rows, [row(2, "Lock a_b"), TrayRow { checked: true, gap: true, ..row(6, "On") }, TrayRow { submenu: true, ..row(7, "More") }]);
    assert_eq!((menu(7).parent, menu(7).rows), (7, vec![row(8, "Quit")]));
    let mut heard = Vec::new();
    tray.click(item.id, 8);
    tray.activate(item.id);
    for _ in 0..2 {
        tray_program(&program, "", &mut |call| { heard.push((call.path().to_owned(), call.member().to_owned(), call.read_i32())); true });
    }
    assert_eq!(heard, [("/Menu".into(), "Event".into(), Some(8)), ("/Item".into(), "Activate".into(), Some(0))]);

    // Pictures wake nobody; a new name does.
    let signal = |member: &str| program.send(Msg::signal("/Item", "org.kde.StatusNotifierItem", member)).unwrap();
    for _ in 0..100 { signal("NewIcon"); }
    signal("NewTitle");
    tray_program(&program, "Safe 2", &mut |_| false);
    woken.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(tray.take().unwrap()[0].name, "Safe 2");
    assert!(woken.recv_timeout(Duration::from_millis(100)).is_err() && tray.take().is_none());

    // Qt registers an item over one connection and has it on another, by its number or by a name.
    let (other, named) = (Conn::open(&address).unwrap(), Conn::open(&address).unwrap());
    let mut own = Msg::call(DBUS, "/org/freedesktop/DBus", DBUS, "RequestName");
    own.s("org.kde.StatusNotifierItem-1-1").u(0);
    named.call(own, 2000).unwrap();
    let mut owner = Msg::call(DBUS, "/org/freedesktop/DBus", DBUS, "GetNameOwner");
    owner.s("org.kde.StatusNotifierItem-1-1");
    let number = named.call(owner, 2000).unwrap().read_str().unwrap().to_owned();
    let mut register = watcher("RegisterStatusNotifierItem");
    register.s("org.kde.StatusNotifierItem-1-1");
    program.call(register, 2000).unwrap();
    tray_program(&named, "Named", &mut |_| false);
    woken.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(tray.take().unwrap().iter().map(|item| item.name.as_str()).collect::<Vec<_>>(), ["Safe 2", "Named"]);
    // The same one again is no second one, and nobody's name is none.
    for name in [number.as_str(), ":1.99999", "nobody"] {
        let mut register = watcher("RegisterStatusNotifierItem");
        register.s(name);
        other.call(register, 2000).unwrap();
    }
    tray_program(&named, "Named", &mut |_| false);
    drop(named);
    while tray.take().is_none_or(|items| items.len() != 1) { assert!(Instant::now() < end); std::thread::sleep(Duration::from_millis(5)); }
    while woken.try_recv().is_ok() {}

    // One program cannot fill it, and one that leaves is gone.
    for index in 0..20 {
        let mut register = watcher("RegisterStatusNotifierItem");
        register.s(&format!("/Item{index}"));
        assert_eq!(program.call(register, 2000).is_ok(), index < 7);
    }
    let second = Tray::serve(Some(&address), wake()).unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    while second.take_failure().is_none_or(|why| why != "another program already shows it") { assert!(Instant::now() < end); std::thread::sleep(Duration::from_millis(5)); }
    drop(program);
    while tray.take().is_none_or(|items| !items.is_empty()) { assert!(Instant::now() < end); std::thread::sleep(Duration::from_millis(5)); }

    // The next in line has the name as soon as the first is gone, and takes programs then.
    let third = Tray::serve_next(Some(&address), wake()).unwrap();
    while third.take_failure().is_none() { assert!(Instant::now() < end); std::thread::sleep(Duration::from_millis(5)); }
    let program = Conn::open(&address).unwrap();
    let owner = || {
        let mut owner = Msg::call(DBUS, "/org/freedesktop/DBus", DBUS, "GetNameOwner");
        owner.s("org.kde.StatusNotifierWatcher");
        program.call(owner, 2000).ok().and_then(|mut m| m.read_str().map(str::to_owned))
    };
    let first = owner().unwrap();
    drop(tray);
    while owner().is_none_or(|now| now == first) { assert!(Instant::now() < end); std::thread::sleep(Duration::from_millis(5)); }
    let mut register = watcher("RegisterStatusNotifierItem");
    register.s("/StatusNotifierItem");
    assert!(program.call(register, 2000).is_ok());
    drop(third);
    drop(daemon);
}

/// Paths come from programs: libdbus ends the process when a call is built with one that is not valid. A menu at such a
/// path is no menu, and opening it still answers.
#[test]
fn the_tray_refuses_paths_that_are_not_valid() {
    use super::tray::Tray;
    let Some((daemon, address)) = private_bus() else {
        println!("RAYS_TEST_SKIP: pxui_wayland tray: no dbus-daemon to serve on");
        return;
    };
    let (sender, woken) = std::sync::mpsc::channel();
    let tray = Tray::serve(Some(&address), Box::new(move || { let _ = sender.send(()); })).unwrap();
    let program = Conn::open(&address).unwrap();
    let register = |path: &str| {
        let mut call = Msg::call("org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher", "org.kde.StatusNotifierWatcher", "RegisterStatusNotifierItem");
        call.s(path);
        program.call(call, 2000)
    };
    let end = Instant::now() + Duration::from_secs(5);
    while let Err(error) = register("/bad path") {
        if !error.contains("was not provided") { assert!(error.contains("object path"), "{error}"); break; }
        assert!(Instant::now() < end, "{error}");
        std::thread::sleep(Duration::from_millis(5));
    }
    for path in ["/", "/a//b", "/a/", "/a',member='x"] { assert_eq!(register(path).is_ok(), path == "/", "{path}"); }

    // The path of a menu comes as any string too.
    let call = next_call(&program);
    assert_eq!((call.path(), call.member()), ("/", "GetAll"));
    let mut reply = call.reply();
    reply.open(b'a', "{sv}");
    option(&mut reply, "Title", "s", &mut |m| { m.s("Bad menu"); });
    option(&mut reply, "Menu", "s", &mut |m| { m.s("/bad menu"); });
    reply.close();
    program.send(reply).unwrap();
    woken.recv_timeout(Duration::from_secs(2)).unwrap();
    let item = tray.take().unwrap().remove(0);
    tray.open(item.id, 0);
    woken.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(tray.take_menu().unwrap().rows.is_empty());
    assert_eq!(tray.take_failure(), None);
    drop(daemon);
}

/// A disk service with one drive of two parts, the system's own disk and a loop image.
struct Udisks { conn: Conn, mounted: bool, held: bool, calls: Vec<(String, String)> }

impl Udisks {
    /// Answers calls until `stop` says so.
    fn serve(&mut self, stop: &mut dyn FnMut(&Udisks) -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !stop(self) {
            assert!(Instant::now() < end, "{:?}", self.calls);
            let Ok(Some(call)) = self.conn.pop() else { std::thread::sleep(Duration::from_millis(1)); continue };
            if call.kind() != 1 { continue; }
            let path = call.path().rsplit('/').next().unwrap().to_owned();
            let mut reply = call.reply();
            match (call.member(), path.as_str()) {
                ("GetManagedObjects", _) => self.objects(&mut reply),
                ("Mount", "sdb2") => reply = call.refuse("org.freedesktop.UDisks2.Error.Failed", "wrong fs type,\n bad option"),
                ("Mount", _) => { self.mounted = true; reply.s("/run/media/me/STICK"); }
                ("Unmount", _) if self.calls.iter().all(|(member, _)| member != "Unmount") => reply = call.refuse("org.freedesktop.UDisks2.Error.DeviceBusy", "target is busy"),
                ("Unmount", _) => self.mounted = false,
                ("PowerOff", _) if self.held => reply = call.refuse("org.freedesktop.UDisks2.Error.DeviceBusy", "/dev/sdb3 is mounted"),
                _ => {}
            }
            self.calls.push((call.member().to_owned(), path));
            self.conn.send(reply).unwrap();
            if matches!(call.member(), "Mount" | "Unmount") {
                self.conn.send(Msg::signal(&format!("{UDISKS_ROOT}/block_devices/sdb1"), "org.freedesktop.DBus.Properties", "PropertiesChanged")).unwrap();
            }
        }
    }

    fn objects(&self, m: &mut Msg) {
        m.open(b'a', "{oa{sa{sv}}}");
        for (name, drive, label, usage, system, at) in [("sda1", "ssd", "root", "filesystem", true, "/"), ("sda2", "ssd", "Old", "filesystem", true, ""),
            ("sdb", "stick", "", "", false, ""), ("sdb1", "stick", "STICK\n1", "filesystem", false, if self.mounted { "/run/media/me/STICK" } else { "" }), ("sdb2", "stick", "", "filesystem", false, ""),
            ("sdc1", "card", "CARD", "filesystem", false, ""), ("sdc2", "card", "Data", "filesystem", false, "/data")] {
            let path = format!("{UDISKS_ROOT}/block_devices/{name}");
            m.open(b'e', "").put(b'o', path.as_ptr().cast(), path.len()).open(b'a', "{sa{sv}}");
            m.open(b'e', "").s("org.freedesktop.UDisks2.Block").open(b'a', "{sv}");
            let drive = format!("{UDISKS_ROOT}/drives/{drive}");
            option(m, "Drive", "o", &mut |m| { m.put(b'o', drive.as_ptr().cast(), drive.len()); });
            option(m, "IdLabel", "s", &mut |m| { m.s(label); });
            option(m, "IdUsage", "s", &mut |m| { m.s(usage); });
            option(m, "Size", "t", &mut |m| { m.put(b't', (&16_000_000_000_u64 as *const u64).cast(), 0); });
            option(m, "HintSystem", "b", &mut |m| { m.b(system); });
            m.close().close();
            m.open(b'e', "").s("org.freedesktop.UDisks2.Filesystem").open(b'a', "{sv}");
            option(m, "MountPoints", "aay", &mut |m| {
                m.open(b'a', "ay");
                if !at.is_empty() { m.open(b'a', "y"); for byte in at.bytes().chain([0]) { m.y(byte); } m.close(); }
                m.close();
            });
            m.close().close().close().close();
        }
        for (name, model, off) in [("ssd", "Internal", false), ("stick", "Ultra Fit", true), ("card", "Reader", false)] {
            let path = format!("{UDISKS_ROOT}/drives/{name}");
            m.open(b'e', "").put(b'o', path.as_ptr().cast(), path.len()).open(b'a', "{sa{sv}}").open(b'e', "").s("org.freedesktop.UDisks2.Drive").open(b'a', "{sv}");
            option(m, "Model", "s", &mut |m| { m.s(model); });
            option(m, "CanPowerOff", "b", &mut |m| { m.b(off); });
            m.close().close().close().close();
        }
        m.close();
    }
}

const UDISKS_ROOT: &str = "/org/freedesktop/UDisks2";

#[test]
fn disks_are_listed_opened_and_ejected() {
    use super::disks::{DiskNews, Disks};
    let Some((daemon, address)) = private_bus() else {
        println!("RAYS_TEST_SKIP: pxui_wayland disks: no dbus-daemon to serve on");
        return;
    };
    let disks = Disks::watch(Some(&address), Box::new(|| {})).unwrap();
    // The service may start later than we do.
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(disks.take(), None);
    let start = || {
        let service = Udisks { conn: Conn::open(&address).unwrap(), mounted: false, held: false, calls: Vec::new() };
        let mut request = Msg::call(DBUS, "/org/freedesktop/DBus", DBUS, "RequestName");
        request.s("org.freedesktop.UDisks2").u(4);
        service.conn.call(request, 2000).unwrap();
        service
    };
    // One that leaves while it is asked, and one that comes after it.
    let hung = start();
    let end = Instant::now() + Duration::from_secs(5);
    while !matches!(hung.conn.pop(), Ok(Some(call)) if call.member() == "GetManagedObjects") { assert!(Instant::now() < end); std::thread::sleep(Duration::from_millis(1)); }
    drop(hung);
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!((disks.take(), disks.take_failure()), (None, None));
    let mut service = start();

    let mut list = Vec::new();
    service.serve(&mut |_| disks.take().map(|new| list = new).is_some());
    let shown: Vec<_> = list.iter().map(|disk| (disk.name.as_str(), disk.bytes, disk.at.is_some(), disk.removable)).collect();
    assert_eq!(shown, [("Old", 16_000_000_000, false, false), ("STICK 1", 16_000_000_000, false, true), ("Ultra Fit", 16_000_000_000, false, true), ("CARD", 16_000_000_000, false, true)]);
    let (stick, broken) = (list[1].clone(), list[2].clone());

    let news = |service: &mut Udisks| { let mut news = None; service.serve(&mut |_| { news = disks.take_news(); news.is_some() }); news.unwrap() };
    disks.open(&broken.id);
    assert_eq!(news(&mut service), DiskNews::Failed { disk: broken, ejecting: false, busy: false, reason: "wrong fs type, bad option".into() });
    disks.open(&stick.id);
    assert_eq!(news(&mut service), DiskNews::Opened { disk: stick.clone(), at: "/run/media/me/STICK".into() });
    service.serve(&mut |_| disks.take().map(|new| list = new).is_some());
    assert_eq!(list[1].at.as_deref(), Some(std::path::Path::new("/run/media/me/STICK")));

    // A program uses it the first time. Then the whole drive is let go, also when another part of it was meant.
    disks.eject(&list[1].id);
    let DiskNews::Failed { ejecting: true, busy: true, .. } = news(&mut service) else { panic!() };
    service.calls.clear();
    service.calls.push(("Unmount".into(), String::new()));
    disks.eject(&list[2].id);
    let DiskNews::Ejected { disk } = news(&mut service) else { panic!() };
    assert_eq!(disk.name, "Ultra Fit");
    service.calls.retain(|(member, _)| member != "GetManagedObjects");
    assert_eq!(service.calls[1..], [("Unmount".to_owned(), "sdb1".to_owned()), ("PowerOff".to_owned(), "stick".to_owned())]);

    // Another part of the drive is in use where the list does not show it: it cannot be pulled out.
    service.held = true;
    disks.eject(&list[1].id);
    let DiskNews::Failed { ejecting: true, busy: true, reason, .. } = news(&mut service) else { panic!("said to be safe to pull out") };
    assert_eq!(reason, "/dev/sdb3 is mounted");
    // Nor can one that has no way to be let go, where nothing else would say so.
    disks.eject(&list[3].id);
    let DiskNews::Failed { ejecting: true, busy: true, .. } = news(&mut service) else { panic!("said to be safe to pull out") };
    drop(service);
    drop(daemon);
    let end = Instant::now() + Duration::from_secs(5);
    while disks.take_failure().is_none() { assert!(Instant::now() < end); std::thread::sleep(Duration::from_millis(5)); }
}

/// A program holds the display on, by either of the two paths, until it lets go or leaves.
#[test]
fn the_display_stays_on_while_a_program_holds_it() {
    use super::awake::Awake;
    let Some((_daemon, address)) = private_bus() else {
        println!("RAYS_TEST_SKIP: pxui_wayland holding the display: no dbus-daemon");
        return;
    };
    let (send, woken) = std::sync::mpsc::channel();
    let awake = Awake::serve_next(Some(&address), Box::new(move || { let _ = send.send(()); })).unwrap();
    let (film, call) = (Conn::open(&address).unwrap(), Conn::open(&address).unwrap());
    let end = Instant::now() + Duration::from_secs(5);
    let hold = |conn: &Conn, path: &str| loop {
        let mut inhibit = Msg::call("org.freedesktop.ScreenSaver", path, "org.freedesktop.ScreenSaver", "Inhibit");
        inhibit.s("Player").s("Playing");
        match conn.call(inhibit, 2000) { Ok(mut m) => return m.read_u32().unwrap(), Err(why) => assert!(Instant::now() < end, "{why}") }
        std::thread::sleep(Duration::from_millis(5));
    };
    let release = |conn: &Conn, id: u32| {
        let mut release = Msg::call("org.freedesktop.ScreenSaver", "/ScreenSaver", "org.freedesktop.ScreenSaver", "UnInhibit");
        release.u(id);
        conn.call(release, 2000).unwrap();
    };
    assert!(!awake.held());
    let first = hold(&film, "/ScreenSaver");
    woken.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(awake.held());
    let second = hold(&call, "/org/freedesktop/ScreenSaver");
    assert_ne!(first, second);
    release(&call, first); // not its own
    release(&call, second);
    assert!(awake.held() && woken.try_recv().is_err());
    release(&film, first);
    woken.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(!awake.held());
    hold(&call, "/ScreenSaver");
    woken.recv_timeout(Duration::from_secs(2)).unwrap();
    drop(call); // it crashed
    woken.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(!awake.held());
}

/// A Bluetooth service with one adapter, a paired mouse, devices of another day and what is said around it. With `no_search` the
/// test itself answers the call for a search.
struct Bluez { conn: Conn, agent: Option<(String, String)>, calls: Vec<String>, no_search: bool }

const HCI: &str = "/org/bluez/hci0";
fn bluez_device(m: &mut Msg, name: &str, near: bool, paired: bool) {
    m.open(b'a', "{sa{sv}}").open(b'e', "").s("org.bluez.Device1").open(b'a', "{sv}");
    option(m, "Alias", "s", &mut |m| { m.s(if name.is_empty() { "AA-BB" } else { name }); });
    if !name.is_empty() { option(m, "Name", "s", &mut |m| { m.s(name); }); }
    if near { option(m, "RSSI", "n", &mut |m| { m.put(b'n', (&-60_i16 as *const i16).cast(), 0); }); }
    option(m, "Paired", "b", &mut |m| { m.b(paired); });
    m.close().close().close();
}

impl Bluez {
    fn new(address: &str) -> Self {
        let conn = Conn::open(address).unwrap();
        let mut request = Msg::call(DBUS, "/org/freedesktop/DBus", DBUS, "RequestName");
        request.s("org.bluez").u(4);
        conn.call(request, 2000).unwrap();
        Self { conn, agent: None, calls: Vec::new(), no_search: false }
    }
    fn finds(&self, id: &str, name: &str) {
        let mut m = Msg::signal("/", "org.freedesktop.DBus.ObjectManager", "InterfacesAdded");
        let path = format!("{HCI}/{id}");
        m.put(b'o', path.as_ptr().cast(), path.len());
        bluez_device(&mut m, name, true, false);
        self.conn.send(m).unwrap();
    }
    /// The next call of one of these names, answered except for `Pair`; the others are answered on the way.
    fn until(&mut self, member: &str) -> Msg {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            assert!(Instant::now() < end, "no {member}: {:?}", self.calls);
            let Ok(Some(mut call)) = self.conn.pop() else { std::thread::sleep(Duration::from_millis(1)); continue };
            if call.kind() != 1 { continue; }
            let name = call.member().to_owned();
            self.calls.push(name.clone());
            if name == member && (name == "Pair" || name == "StartDiscovery" && self.no_search) { return call; }
            let mut reply = call.reply();
            match name.as_str() {
                "GetManagedObjects" => {
                    reply.open(b'a', "{oa{sa{sv}}}");
                    reply.open(b'e', "").put(b'o', HCI.as_ptr().cast(), HCI.len()).open(b'a', "{sa{sv}}").open(b'e', "").s("org.bluez.Adapter1").open(b'a', "{sv}");
                    option(&mut reply, "Powered", "b", &mut |m| { m.b(true); });
                    reply.close().close().close().close();
                    for (id, name, near, paired) in [("dev_1", "Mouse", true, true), ("dev_2", "Of another day", false, false)] {
                        let path = format!("{HCI}/{id}");
                        reply.open(b'e', "").put(b'o', path.as_ptr().cast(), path.len());
                        bluez_device(&mut reply, name, near, paired);
                        reply.close();
                    }
                    reply.close();
                }
                "RegisterAgent" => { let path = call.read_str().unwrap().to_owned(); self.agent = Some((call.sender().to_owned(), path)); assert_eq!(call.read_str(), Some("KeyboardDisplay")); }
                _ => {}
            }
            self.conn.send(reply).unwrap();
            if name == member { return call; }
        }
    }
    fn agent(&self, member: &str, device: &str) -> Msg {
        let (bus, path) = self.agent.clone().unwrap();
        let mut call = Msg::call(&bus, &path, "org.bluez.Agent1", member);
        let device = format!("{HCI}/{device}");
        call.put(b'o', device.as_ptr().cast(), device.len());
        call
    }
}

#[test]
fn a_bluetooth_device_is_found_and_paired() {
    use super::pairing::{PairNumber, PairState, Pairing};
    let Some((_daemon, address)) = private_bus() else {
        println!("RAYS_TEST_SKIP: pxui_wayland pairing: no dbus-daemon to serve on");
        return;
    };
    let state = |pairing: &Pairing, wanted: &dyn Fn(&PairState) -> bool| {
        let end = Instant::now() + Duration::from_secs(5);
        let mut last = None;
        loop {
            if let Some(state) = pairing.take() { if wanted(&state) { return state; } last = Some(state); }
            assert!(Instant::now() < end, "{last:?}");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let names = |state: &PairState| state.found.iter().map(|found| found.name.clone()).collect::<Vec<_>>();
    // No service.
    let none = Pairing::start(Some(&address), Box::new(|| {})).unwrap();
    assert!(state(&none, &|state| state.end.is_some()).end.unwrap().is_err());

    let mut bluez = Bluez::new(&address);
    let pairing = Pairing::start(Some(&address), Box::new(|| {})).unwrap();
    bluez.until("StartDiscovery");
    bluez.finds("dev_3", "");
    bluez.finds("dev_4", "Keyboard\nK380");
    bluez.finds("dev_5", "Phone");
    // One found before without a signal is there again.
    let mut near = Msg::signal(&format!("{HCI}/dev_2"), "org.freedesktop.DBus.Properties", "PropertiesChanged");
    near.s("org.bluez.Device1").open(b'a', "{sv}");
    option(&mut near, "RSSI", "n", &mut |m| { m.put(b'n', (&-50_i16 as *const i16).cast(), 0); });
    near.close().open(b'a', "s").close();
    bluez.conn.send(near).unwrap();
    let found = state(&pairing, &|state| state.found.len() == 3);
    assert_eq!(names(&found), ["Keyboard K380", "Phone", "Of another day"], "no paired one, none without a name, in the order they came");

    // Nobody chose anything yet, and nobody but the service may ask.
    assert!(bluez.conn.call(bluez.agent("RequestAuthorization", "dev_5"), 2000).err().unwrap().contains("nobody asked"));
    let stranger = Conn::open(&address).unwrap();
    assert!(stranger.call(bluez.agent("RequestPinCode", "dev_4"), 2000).is_err());

    pairing.choose(&found.found[0].id);
    let pair = bluez.until("Pair");
    assert_eq!(pair.path(), format!("{HCI}/dev_4"));
    assert!(bluez.calls.contains(&"StopDiscovery".to_owned()));
    assert_eq!(state(&pairing, &|state| state.connecting.is_some()).connecting.unwrap().name, "Keyboard K380");
    assert_eq!(bluez.conn.call(bluez.agent("RequestPinCode", "dev_4"), 2000).unwrap().read_str(), Some("0000"));
    assert!(bluez.conn.call(bluez.agent("RequestPinCode", "dev_5"), 2000).is_err(), "another device in between");
    let mut shows = bluez.agent("DisplayPasskey", "dev_4");
    shows.u(4711).put(b'q', (&0_u16 as *const u16).cast(), 0);
    bluez.conn.call(shows, 2000).unwrap();
    assert_eq!(state(&pairing, &|state| state.number.is_some()).number, Some(PairNumber { text: "004711".into(), asks: false }));
    bluez.conn.send(pair.reply()).unwrap();
    let mut trust = bluez.until("Set");
    assert_eq!((trust.path().to_owned(), trust.read_str().map(str::to_owned), trust.read_str()), (format!("{HCI}/dev_4"), Some("org.bluez.Device1".into()), Some("Trusted")));
    bluez.until("Connect");
    let done = state(&pairing, &|state| state.end.is_some());
    assert_eq!((done.end, done.number), (Some(Ok(())), None));
    drop(pairing);

    // Two numbers to compare. Not the same.
    let pairing = Pairing::start(Some(&address), Box::new(|| {})).unwrap();
    bluez.until("StartDiscovery");
    bluez.finds("dev_5", "Phone");
    pairing.choose(&state(&pairing, &|state| !state.found.is_empty()).found[0].id);
    let pair = bluez.until("Pair");
    let mut asks = bluez.agent("RequestConfirmation", "dev_5");
    asks.u(123_456);
    let asked = bluez.conn.send(asks).unwrap();
    assert_eq!(state(&pairing, &|state| state.number.is_some()).number, Some(PairNumber { text: "123456".into(), asks: true }));
    pairing.answer("654321", true); // to a question that was there before
    pairing.answer("123456", false);
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        assert!(Instant::now() < end);
        if let Ok(Some(m)) = bluez.conn.pop() && m.reply_serial() == asked { assert_eq!(m.error_name(), "org.bluez.Error.Rejected"); break; }
        std::thread::sleep(Duration::from_millis(1));
    }
    bluez.conn.send(pair.refuse("org.bluez.Error.AuthenticationFailed", "Authentication Failed")).unwrap();
    assert_eq!(state(&pairing, &|state| state.end.is_some()).end, Some(Err("The number was not accepted.".into())));
    drop(pairing);

    // Refused before any number, and for a reason that is no use to anyone.
    for (error, why) in [("AuthenticationFailed", "Turn on pairing on the device and try again."), ("Failed", "It failed without saying why.")] {
        let pairing = Pairing::start(Some(&address), Box::new(|| {})).unwrap();
        bluez.until("StartDiscovery");
        bluez.finds("dev_5", "Phone");
        pairing.choose(&state(&pairing, &|state| !state.found.is_empty()).found[0].id);
        let pair = bluez.until("Pair");
        bluez.conn.send(pair.refuse(&format!("org.bluez.Error.{error}"), "br-connection-unknown")).unwrap();
        assert_eq!(state(&pairing, &|state| state.end.is_some()).end, Some(Err(why.into())));
    }

    // The search itself fails.
    bluez.no_search = true;
    for (error, why) in [("NotReady", "Bluetooth is off or not there."), ("Failed", "It failed without saying why.")] {
        let pairing = Pairing::start(Some(&address), Box::new(|| {})).unwrap();
        let search = bluez.until("StartDiscovery");
        bluez.conn.send(search.refuse(&format!("org.bluez.Error.{error}"), "Resource Not Ready")).unwrap();
        assert_eq!(state(&pairing, &|state| state.end.is_some()).end, Some(Err(why.into())));
    }
    bluez.no_search = false;

    // The person stops in the middle.
    let pairing = Pairing::start(Some(&address), Box::new(|| {})).unwrap();
    bluez.until("StartDiscovery");
    bluez.finds("dev_5", "Phone");
    pairing.choose(&state(&pairing, &|state| !state.found.is_empty()).found[0].id);
    bluez.until("Pair");
    drop(pairing);
    bluez.until("CancelPairing");
}
