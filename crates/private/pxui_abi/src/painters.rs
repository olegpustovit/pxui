//! Threads that wait to help the processor paint. The C library starts no thread while another loads a library, and a graphics driver
//! loads for most of a start: threads that begin with the picture would hold it up for as long as that takes.
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

type Work = dyn Fn(usize) + Sync;
/// "next" is the first number nobody took, "left" how many are not done.
struct Job { work: *const Work, next: usize, count: usize, left: usize }
// The work outlives the job: "run" takes the job back before it returns.
unsafe impl Send for Job {}

/// "round" goes up when the threads end, and each ends once it is no longer its own: others may start before the last have gone.
struct State { job: Option<Job>, round: u32, threads: Vec<JoinHandle<()>> }
struct Painters { state: Mutex<State>, wake: Condvar, done: Condvar }
static PAINTERS: Painters = Painters::new();

/// Takes the job back once every painter that began has finished, even when the caller's own part panicked.
struct Finish(&'static Painters);
impl Drop for Finish {
    fn drop(&mut self) {
        let mut all = self.0.lock();
        while let Some(job) = &mut all.job {
            // Its own part, and those nobody has begun: all rows are taken by now.
            job.left -= job.count - job.next;
            job.next = job.count;
            if job.left == 1 { all.job = None; break; }
            all = self.0.done.wait(all).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

impl Painters {
    const fn new() -> Self { Self { state: Mutex::new(State { job: None, round: 0, threads: Vec::new() }), wake: Condvar::new(), done: Condvar::new() } }
    fn lock(&self) -> MutexGuard<'_, State> { self.state.lock().unwrap_or_else(PoisonError::into_inner) }

    fn paint(&self, round: u32) {
        let mut all = self.lock();
        while all.round == round {
            let Some(job) = all.job.as_mut().filter(|job| job.next < job.count) else {
                all = self.wake.wait(all).unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            let (n, work) = (job.next, job.work);
            job.next += 1;
            drop(all);
            // A panic leaves its rows unpainted; the thread goes on.
            let _ = catch_unwind(AssertUnwindSafe(|| unsafe { (*work)(n) }));
            all = self.lock();
            if let Some(job) = &mut all.job { job.left -= 1; }
            self.done.notify_all();
        }
    }

    fn run(&'static self, count: usize, work: &(dyn Fn(usize) + Sync)) {
        let mut all = self.lock();
        if all.threads.is_empty() || all.job.is_some() { drop(all); return pxui_render::cpu::threads(count, work); }
        let count = count.min(all.threads.len() + 1);
        // The lifetime ends with "Finish", before the borrow does.
        let work_ptr: *const Work = unsafe { core::mem::transmute::<&(dyn Fn(usize) + Sync), *const Work>(work) };
        all.job = Some(Job { work: work_ptr, next: 1, count, left: count });
        drop(all);
        self.wake.notify_all();
        let _finish = Finish(self);
        work(0);
    }

    fn start(&'static self, count: usize) {
        let mut all = self.lock();
        if !all.threads.is_empty() { return; }
        let round = all.round;
        for _ in 1..count {
            let Ok(thread) = std::thread::Builder::new().name("first-picture".into()).stack_size(256 << 10).spawn(move || self.paint(round)) else { break };
            all.threads.push(thread);
        }
    }

    fn end(&self) {
        let mut all = self.lock();
        all.round = all.round.wrapping_add(1);
        let threads = std::mem::take(&mut all.threads);
        drop(all);
        self.wake.notify_all();
        for thread in threads { let _ = thread.join(); }
    }
}

pub(crate) fn run(count: usize, work: &(dyn Fn(usize) + Sync)) { PAINTERS.run(count, work) }

// ABI 2.47: starts the threads that help pxui_ui_draw_pixels, or ends them. Without them each picture starts its own.
export!(bare pub unsafe fn pxui_paint_threads(on: u8) {
    if on == 0 { return PAINTERS.end(); }
    PAINTERS.start(std::thread::available_parallelism().map_or(1, |n| n.get()).min(16))
});

#[cfg(test)]
mod tests {
    use super::Painters;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Every row is taken once, with and without waiting painters, also after a panic, and none is left when they end.
    #[test]
    fn painters_share_each_picture_and_go() {
        // Its own: other tests start and end the library's at the same time.
        static OWN: Painters = Painters::new();
        for on in [false, true, true, false] {
            if on { OWN.start(8) } else { OWN.end() }
            assert_eq!(OWN.lock().threads.len(), if on { 7 } else { 0 });
            for _ in 0..200 {
                let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
                OWN.run(16, &|_| while next.fetch_add(1, Ordering::Relaxed) < 100 { done.fetch_add(1, Ordering::Relaxed); });
                assert_eq!(done.into_inner(), 100);
            }
            assert!(std::thread::spawn(|| OWN.run(4, &|n| assert!(n != 0, "the caller's part"))).join().is_err());
            assert!(OWN.lock().job.is_none());
        }
    }

    /// Threads started while others still end stay, and pictures painted meanwhile are whole.
    #[test]
    fn painters_start_while_the_last_ones_end() {
        static OWN: Painters = Painters::new();
        let paint = || {
            let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
            OWN.run(4, &|_| while next.fetch_add(1, Ordering::Relaxed) < 20 { done.fetch_add(1, Ordering::Relaxed); });
            assert_eq!(done.into_inner(), 20);
        };
        for _ in 0..50 {
            std::thread::scope(|scope| {
                scope.spawn(|| for _ in 0..4 { OWN.end(); });
                scope.spawn(|| for _ in 0..4 { OWN.start(4); });
                for _ in 0..4 { paint(); }
            });
            OWN.start(4);
            // Four parts that wait for one another need every painter.
            let met = std::sync::Barrier::new(4);
            OWN.run(4, &|_| { met.wait(); });
        }
        OWN.end();
        assert!(OWN.lock().threads.is_empty());
    }
}
