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

struct Painters { job: Option<Job>, ended: bool, threads: Vec<JoinHandle<()>> }
static PAINTERS: Mutex<Painters> = Mutex::new(Painters { job: None, ended: false, threads: Vec::new() });
static WAKE: Condvar = Condvar::new();
static DONE: Condvar = Condvar::new();

fn painters() -> MutexGuard<'static, Painters> { PAINTERS.lock().unwrap_or_else(PoisonError::into_inner) }

fn paint() {
    let mut all = painters();
    while !all.ended {
        let Some(job) = all.job.as_mut().filter(|job| job.next < job.count) else {
            all = WAKE.wait(all).unwrap_or_else(PoisonError::into_inner);
            continue;
        };
        let (n, work) = (job.next, job.work);
        job.next += 1;
        drop(all);
        // A panic leaves its rows unpainted; the thread goes on.
        let _ = catch_unwind(AssertUnwindSafe(|| unsafe { (*work)(n) }));
        all = painters();
        if let Some(job) = &mut all.job { job.left -= 1; }
        DONE.notify_all();
    }
}

/// Takes the job back once every painter that began has finished, even when the caller's own part panicked.
struct Finish;
impl Drop for Finish {
    fn drop(&mut self) {
        let mut all = painters();
        while let Some(job) = &mut all.job {
            // Its own part, and those nobody has begun: all rows are taken by now.
            job.left -= job.count - job.next;
            job.next = job.count;
            if job.left == 1 { all.job = None; break; }
            all = DONE.wait(all).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

pub(crate) fn run(count: usize, work: &(dyn Fn(usize) + Sync)) {
    let mut all = painters();
    if all.threads.is_empty() || all.job.is_some() { drop(all); return pxui_render::cpu::threads(count, work); }
    let count = count.min(all.threads.len() + 1);
    // The lifetime ends with "Finish", before the borrow does.
    let work_ptr: *const Work = unsafe { core::mem::transmute::<&(dyn Fn(usize) + Sync), *const Work>(work) };
    all.job = Some(Job { work: work_ptr, next: 1, count, left: count });
    drop(all);
    WAKE.notify_all();
    let _finish = Finish;
    work(0);
}

// ABI 2.47: starts the threads that help pxui_ui_draw_pixels, or ends them. Without them each picture starts its own.
export!(bare pub unsafe fn pxui_paint_threads(on: u8) {
    let mut all = painters();
    if on == 0 {
        all.ended = true;
        let threads = std::mem::take(&mut all.threads);
        drop(all);
        WAKE.notify_all();
        for thread in threads { let _ = thread.join(); }
        painters().ended = false;
        return;
    }
    if !all.threads.is_empty() { return; }
    let count = std::thread::available_parallelism().map_or(1, |n| n.get()).min(16);
    for _ in 1..count {
        let Ok(thread) = std::thread::Builder::new().name("first-picture".into()).stack_size(256 << 10).spawn(paint) else { break };
        all.threads.push(thread);
    }
});

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Every row is taken once, with and without waiting painters, also after a panic, and none is left when they end.
    #[test]
    fn painters_share_each_picture_and_go() {
        for on in [0, 1, 1, 0] {
            unsafe { super::pxui_paint_threads(on) };
            assert_eq!(super::painters().threads.is_empty(), on == 0 || std::thread::available_parallelism().unwrap().get() == 1);
            for _ in 0..200 {
                let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
                super::run(16, &|_| while next.fetch_add(1, Ordering::Relaxed) < 100 { done.fetch_add(1, Ordering::Relaxed); });
                assert_eq!(done.into_inner(), 100);
            }
            assert!(std::panic::catch_unwind(|| super::run(4, &|n| assert!(n != 0, "the caller's part"))).is_err());
            assert!(super::painters().job.is_none());
        }
    }
}
