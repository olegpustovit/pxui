//! File dialogs for a program without a window, such as a desktop. The bus thread connects when a dialog is asked for and leaves
//! the bus with the last answer; between dialogs it sleeps until it is asked again.
use super::{MAX_OPEN, Portal, next_dialog, sleep_on, too_many};
use crate::{DialogFilter, DialogKind};
use input::Event;
use std::collections::VecDeque;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

struct Asked { id: i64, filters: Vec<DialogFilter>, location: Option<String>, kind: DialogKind }

#[derive(Default)]
struct Shared {
    asked: Vec<Asked>,
    answered: VecDeque<(i64, Result<Vec<String>, String>)>,
    /// Dialogs asked for whose answer nobody has taken yet.
    pending: usize,
    /// Why the thread is gone.
    failure: Option<String>,
}

/// File dialogs through the XDG desktop portal without a window to put them over. Dropping it closes the open ones.
pub struct FileDialogs {
    shared: Arc<Mutex<Shared>>,
    signal: UnixStream,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> { shared.lock().unwrap_or_else(PoisonError::into_inner) }

impl FileDialogs {
    /// Dialogs through the portal on the bus at `address` (`None`: the session bus). Returns at once and connects only for a
    /// dialog; `wake` runs on the bus thread when `take` has something.
    pub fn serve(address: Option<&str>, wake: Box<dyn Fn() + Send>) -> std::io::Result<FileDialogs> {
        let (signal, listen) = UnixStream::pair()?;
        signal.set_nonblocking(true)?;
        listen.set_nonblocking(true)?;
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (published, address) = (shared.clone(), address.map(str::to_owned));
        std::thread::Builder::new().name("file-dialogs".to_owned()).spawn(move || run(address.as_deref(), &listen, &published, &wake))?;
        Ok(FileDialogs { shared, signal })
    }

    /// Asks for a dialog as `Window::show_dialog` does and returns at once with its id, under which `take` answers, also when no
    /// portal is there. An error when 8 are open, or answered and not taken.
    pub fn show(&self, filters: &[DialogFilter], default_location: Option<&str>, kind: DialogKind) -> Result<i64, String> {
        let mut shared = lock(&self.shared);
        if let Some(failure) = &shared.failure { return Err(failure.clone()); }
        if shared.pending >= MAX_OPEN { return Err(too_many()); }
        let id = next_dialog();
        shared.pending += 1;
        shared.asked.push(Asked { id, filters: filters.to_vec(), location: default_location.map(str::to_owned), kind });
        drop(shared);
        // A full socket already wakes the thread.
        let _ = (&self.signal).write(&[1]);
        Ok(id)
    }

    /// The next answer: a dialog's id with the chosen paths, none when cancelled, or an error. One wake may stand for several.
    pub fn take(&self) -> Option<(i64, Result<Vec<String>, String>)> {
        let mut shared = lock(&self.shared);
        let answer = shared.answered.pop_front()?;
        shared.pending -= 1;
        Some(answer)
    }
}

fn run(address: Option<&str>, listen: &UnixStream, shared: &Mutex<Shared>, wake: &dyn Fn()) {
    let mut portal: Option<Portal> = None;
    let mut events = Vec::new();
    loop {
        let asked = std::mem::take(&mut lock(shared).asked);
        for Asked { id, filters, location, kind } in asked {
            if portal.is_none() {
                match Portal::connect(address) {
                    Ok(connected) => portal = Some(connected),
                    Err(error) => events.push(Event::FileDialog { id, result: Err(error) }),
                }
            }
            if let Some(portal) = &mut portal && let Err(error) = portal.show(id, "", &filters, location.as_deref(), kind) {
                events.push(Event::FileDialog { id, result: Err(error) });
            }
        }
        if let Some(portal) = &mut portal { portal.pump(&mut events); }
        portal = portal.filter(|portal| !portal.open.is_empty());
        publish(shared, &mut events, wake);
        if portal.as_ref().is_some_and(Portal::buffered) { continue; }
        match sleep_on(portal.as_ref().map_or(-1, Portal::fd), listen, None) {
            Ok(true) => {}
            // The portal closes the dialogs of a program that leaves the bus.
            Ok(false) => return,
            Err(error) => {
                let mut shared = lock(shared);
                let open = portal.iter().flat_map(|portal| &portal.open).map(|open| open.id);
                let lost: Vec<i64> = open.chain(shared.asked.iter().map(|asked| asked.id)).collect();
                shared.answered.extend(lost.into_iter().map(|id| (id, Err(error.clone()))));
                shared.failure = Some(error);
                drop(shared);
                return wake();
            }
        }
    }
}

fn publish(shared: &Mutex<Shared>, events: &mut Vec<Event>, wake: &dyn Fn()) {
    if events.is_empty() { return; }
    lock(shared).answered.extend(events.drain(..).filter_map(|event| match event { Event::FileDialog { id, result } => Some((id, result)), _ => None }));
    wake();
}
