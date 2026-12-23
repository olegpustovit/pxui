//! Process memory probes (footprint, pressure, CPU clocks) and, behind the `counting` feature, the counting global allocator the
//! zero-allocation tests and performance gates assert against.
//!
//! The library never chooses the process allocator: without `counting` nothing here is a `#[global_allocator]` and the allocation
//! counters stay 0. A test or performance build opts in by enabling `mem_sys/counting` (pxui's test dependencies, a counting `libpxui`
//! built with `pxui_dylib/counting`, an app's own perf build). A dynamic `libpxui` is its own copy of this crate with its own
//! allocator: the app registers its counter export with [`set_peer`], which refuses a library that does not count when the app does.
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub mod profile;

#[cfg(windows)]
pub mod windows_process;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

static LIVE: AtomicU64 = AtomicU64::new(0);
static ALLOCS: AtomicU64 = AtomicU64::new(0);
static TOTAL: AtomicU64 = AtomicU64::new(0);
static PEAK: AtomicU64 = AtomicU64::new(0);
static PRESSURE: AtomicI64 = AtomicI64::new(0);
static PRESSURE_LOCK: Mutex<bool> = Mutex::new(false);

/// The counting allocator: `System` with atomic counters around it. Installed as the process's global allocator only with the
/// `counting` feature.
pub struct CountingAllocator;

/// Whether this copy installed [`CountingAllocator`] as the global allocator (the `counting` feature); without it every count is 0.
pub const COUNTING: bool = cfg!(feature = "counting");

/// Another copy of this crate in the process (a dynamic `libpxui` carries its own allocator and counters): its counter export,
/// registered once by the app. The public counters below add its numbers to this copy's, so budgets and ledgers see the whole process.
pub const COUNT_ALLOCS: u32 = 1;
pub const COUNT_BYTES: u32 = 2;
pub const COUNT_LIVE: u32 = 3;
pub const COUNT_LOCAL_ALLOCS: u32 = 4;
pub const COUNT_LOCAL_PEAK: u32 = 5;
/// Resets the peer's per-thread counters (answers 0).
pub const COUNT_LOCAL_RESET: u32 = 6;
/// 1 when that copy counts ([`COUNTING`]); a copy older than this number answers 0, which reads as not counting.
pub const COUNT_COUNTING: u32 = 7;
/// Which copy answers: the address of its own state.
pub const COUNT_COPY: u32 = 8;
static PEER: OnceLock<fn(u32) -> u64> = OnceLock::new();
/// Registers the other copy's counter export (`pxui::library_counter`) once; later calls are ignored, and so is this copy's own export,
/// which a statically linked library gives: it would count everything twice.
/// Panics: when this copy counts and the peer does not (a counting app against a production `libpxui` would silently miss the
/// library's allocations: build it with `pxui_dylib/counting`).
pub fn set_peer(counter: fn(u32) -> u64) {
    assert!(!COUNTING || counter(COUNT_COUNTING) == 1, "mem_sys: this build counts allocations but the peer library does not; build libpxui with the `counting` feature");
    if counter(COUNT_COPY) != own(COUNT_COPY) { let _ = PEER.set(counter); }
}
fn peer(which: u32) -> u64 { PEER.get().map_or(0, |counter| counter(which)) }

/// This copy's own counter `which` (the numbers above), what a process's other copy reads through its export.
pub fn own(which: u32) -> u64 {
    match which {
        COUNT_ALLOCS => ALLOCS.load(Ordering::Relaxed),
        COUNT_BYTES => TOTAL.load(Ordering::Relaxed),
        COUNT_LIVE => LIVE.load(Ordering::Relaxed),
        COUNT_LOCAL_ALLOCS => LOCAL.with(|local| local.get().2),
        COUNT_LOCAL_PEAK => LOCAL.with(|local| local.get().1).max(0) as u64,
        COUNT_LOCAL_RESET => { local_reset_own(); 0 }
        COUNT_COUNTING => u64::from(COUNTING),
        COUNT_COPY => std::ptr::from_ref(&PEER) as u64,
        _ => 0,
    }
}

#[cfg(feature = "counting")]
#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator;

// Per-thread (live delta, peak delta, alloc count) since `local_reset`; const + no Drop, so safe inside the allocator.
thread_local! { static LOCAL: Cell<(i64, i64, u64)> = const { Cell::new((0, 0, 0)) }; }

// Off until the first `local_reset`: a thread-local access per allocation costs ~15 ns on
// windows-gnu (OS TLS slot, not a native `#[thread_local]`), which made allocation-heavy Lisp
// lowering ~2x slower there than on macOS.
static LOCAL_ON: AtomicBool = AtomicBool::new(false);

fn note_local(delta: i64, allocs: u64) {
    if !LOCAL_ON.load(Ordering::Relaxed) {
        return;
    }
    LOCAL.with(|local| {
        let (live, peak, count) = local.get();
        local.set((live + delta, peak.max(live + delta), count + allocs));
    });
}

fn local_reset_own() {
    LOCAL_ON.store(true, Ordering::Relaxed);
    LOCAL.with(|local| local.set((0, 0, 0)));
}
pub fn local_reset() {
    local_reset_own();
    peer(COUNT_LOCAL_RESET);
}
/// Peak bytes live above the `local_reset` baseline on this thread.
/// (With a peer: the sum of both copies' peaks, an upper bound of the process's.)
pub fn local_peak_bytes() -> i64 { LOCAL.with(|local| local.get().1) + peer(COUNT_LOCAL_PEAK) as i64 }
pub fn local_alloc_count() -> u64 { LOCAL.with(|local| local.get().2) + peer(COUNT_LOCAL_ALLOCS) }

// Warm-scope tripwire. `WARM_ON` counts live scopes process-wide (the only cost when none is active); per thread the state is
// 0 off, 1 recording, 2 capturing (the backtrace allocates: kept in the live byte totals so frees balance, never counted as an allocation or
// recorded, so it cannot recurse).
static WARM_ON: AtomicUsize = AtomicUsize::new(0);
static REPORTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Reports kept until [`take_reports`]; at the cap the oldest is dropped, so an unread store cannot grow with uptime.
pub const REPORT_CAP: usize = 1024;

fn store_report(reports: &mut Vec<String>, text: String) {
    if reports.len() >= REPORT_CAP {
        reports.remove(0);
    }
    reports.push(text);
}
thread_local! { static WARM: Cell<u8> = const { Cell::new(0) }; }

/// Ends its thread's warm scope on drop.
pub struct WarmScope(());

impl Drop for WarmScope {
    fn drop(&mut self) {
        if WARM.try_with(|state| state.replace(0)).is_ok_and(|was| was != 0) {
            WARM_ON.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

/// Starts recording a backtrace for every allocation this thread makes until the returned guard drops (counting builds only).
/// Read the result with [`take_reports`]; scopes do not nest (a second call on the same thread is a no-op).
/// Allocates: nothing on the calling thread; reports are stored apart from the counters.
/// Panics: never.
///
/// ```
/// let scope = mem_sys::warm_scope();
/// drop(scope);
/// assert!(mem_sys::take_reports().is_empty());
/// ```
pub fn warm_scope() -> WarmScope {
    if WARM.try_with(|state| state.replace(1)).is_ok_and(|was| was == 0) {
        WARM_ON.fetch_add(1, Ordering::Relaxed);
    }
    WarmScope(())
}

/// Returns and clears the backtraces recorded so far by any thread's warm scope, one string per allocation.
/// Allocates: only the returned vector. Reports are dropped, not stored, if the store is busy.
pub fn take_reports() -> Vec<String> {
    match REPORTS.lock() {
        Ok(mut reports) => std::mem::take(&mut *reports),
        Err(error) => std::mem::take(&mut *error.into_inner()),
    }
}

/// Adds one formatted message to the reports [`take_reports`] returns, from any thread (debug diagnostics, e.g. a style mismatch).
/// Allocates: the message; inside a warm scope that allocation is not itself reported. Reports are dropped if the store is busy;
/// past [`REPORT_CAP`] the oldest is dropped.
/// Panics: never.
///
/// ```
/// mem_sys::report(format_args!("misuse"));
/// assert_eq!(mem_sys::take_reports(), ["misuse"]);
/// ```
pub fn report(message: std::fmt::Arguments) {
    let before = WARM.try_with(|state| state.replace(2)).unwrap_or(0);
    let text = message.to_string();
    if let Ok(mut reports) = REPORTS.try_lock() {
        store_report(&mut reports, text);
    }
    let _ = WARM.try_with(|state| state.set(before));
}

fn note_alloc(size: usize) {
    if WARM_ON.load(Ordering::Relaxed) != 0 {
        match WARM.try_with(Cell::get) {
            // Capture allocations keep the live byte totals balanced (their frees subtract) but are not counted as allocations.
            Ok(2) => {
                note_local(size as i64, 0);
                LIVE.fetch_add(size as u64, Ordering::Relaxed);
                return;
            }
            Ok(1) => {
                add_live(size);
                let _ = WARM.try_with(|state| state.set(2));
                let report = std::backtrace::Backtrace::force_capture().to_string();
                if let Ok(mut reports) = REPORTS.try_lock() {
                    store_report(&mut reports, report);
                }
                let _ = WARM.try_with(|state| state.set(1));
                return;
            }
            _ => {}
        }
    }
    add_live(size);
}

fn add_live(size: usize) {
    note_local(size as i64, 1);
    let size = size as u64;
    ALLOCS.fetch_add(1, Ordering::Relaxed);
    TOTAL.fetch_add(size, Ordering::Relaxed);
    let now = LIVE.try_update(Ordering::Relaxed, Ordering::Relaxed, |live| {
        Some(live.saturating_add(size))
    }).unwrap().saturating_add(size);
    let mut peak = PEAK.load(Ordering::Relaxed);
    while now > peak {
        match PEAK.compare_exchange_weak(peak, now, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => break,
            Err(seen) => peak = seen,
        }
    }
}

fn subtract_live(size: usize) {
    note_local(-(size as i64), 0);
    let size = size as u64;
    let _ = LIVE.try_update(Ordering::Relaxed, Ordering::Relaxed, |live| {
        Some(live.saturating_sub(size))
    });
}

// `System` owns the pointers; this wrapper only updates atomics around those operations.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            note_alloc(layout.size());
        }
        pointer
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc_zeroed(layout) };
        if !pointer.is_null() {
            note_alloc(layout.size());
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) };
        subtract_live(layout.size());
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let replacement = unsafe { System.realloc(pointer, layout, new_size) };
        if !replacement.is_null() {
            if new_size >= layout.size() {
                note_alloc(new_size - layout.size());
            } else {
                subtract_live(layout.size() - new_size);
            }
        }
        replacement
    }
}

pub fn alloc_count() -> u64 { ALLOCS.load(Ordering::Relaxed) + peer(COUNT_ALLOCS) }
pub fn alloc_bytes_total() -> u64 { TOTAL.load(Ordering::Relaxed) + peer(COUNT_BYTES) }

pub fn allocated_bytes() -> u64 {
    LIVE.load(Ordering::Relaxed) + peer(COUNT_LIVE)
}

pub fn peak_allocated_bytes() -> u64 {
    PEAK.load(Ordering::Relaxed)
}

unsafe extern "C" {
    fn mem_sys_pressure_start(callback: extern "C" fn(i32)) -> i32;
    fn mem_sys_pressure_poll() -> i32;
    fn mem_sys_phys_footprint(out: *mut i64) -> i32;
    #[cfg(target_os = "macos")]
    fn mem_sys_resident_size(out: *mut i64) -> i32;
    fn mem_sys_peak_footprint(out: *mut i64) -> i32;
    fn mem_sys_instructions(out: *mut i64) -> i32;
    fn mem_sys_physical_ram() -> i64;
    fn mem_sys_pressure_relief();
}

extern "C" fn store_pressure(level: i32) {
    let level = i64::from(level & 3);
    let mut seen = PRESSURE.load(Ordering::Relaxed);
    loop {
        let count = (seen >> 2).wrapping_add(1);
        let next = (count << 2) | level;
        match PRESSURE.compare_exchange_weak(seen, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return,
            Err(now) => seen = now,
        }
    }
}

pub fn pressure_inject(level: i32) {
    store_pressure(level);
}

pub fn pressure_state() -> i64 {
    let _guard = PRESSURE_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let _ = unsafe { mem_sys_pressure_poll() };
    PRESSURE.load(Ordering::Relaxed)
}

pub fn pressure_start() -> bool {
    let mut started = PRESSURE_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    if !*started {
        *started = unsafe { mem_sys_pressure_start(store_pressure) != 0 };
    }
    *started
}

pub fn pressure_relief() {
    unsafe { mem_sys_pressure_relief() }
}

pub fn phys_footprint() -> Option<i64> {
    let mut value = 0;
    (unsafe { mem_sys_phys_footprint(&mut value) } != 0).then_some(value)
}

/// Current process RSS in bytes on macOS.
#[cfg(target_os = "macos")]
pub fn resident_size() -> Option<i64> {
    let mut value = 0;
    (unsafe { mem_sys_resident_size(&mut value) } != 0).then_some(value)
}

pub fn peak_footprint() -> Option<i64> {
    let mut value = 0;
    (unsafe { mem_sys_peak_footprint(&mut value) } != 0).then_some(value)
}

pub fn instructions() -> Option<i64> {
    let mut value = 0;
    (unsafe { mem_sys_instructions(&mut value) } != 0).then_some(value)
}

pub fn physical_ram() -> i64 {
    unsafe { mem_sys_physical_ram() }
}


/// Linux: raise the soft RLIMIT_STACK to `bytes` (capped by the hard limit) when it is below both;
/// true when it was raised, so the caller re-execs for the main thread's stack to take it.
#[cfg(target_os = "linux")]
pub fn raise_stack_limit(bytes: u64) -> bool {
    #[repr(C)]
    struct Rlimit {
        cur: u64,
        max: u64,
    }
    unsafe extern "C" {
        fn getrlimit(resource: i32, limit: *mut Rlimit) -> i32;
        fn setrlimit(resource: i32, limit: *const Rlimit) -> i32;
    }
    const RLIMIT_STACK: i32 = 3;
    let mut limit = Rlimit { cur: 0, max: 0 };
    // SAFETY: plain out-parameter.
    if unsafe { getrlimit(RLIMIT_STACK, &mut limit) } == 0 && limit.cur < bytes && limit.cur < limit.max {
        limit.cur = bytes.min(limit.max);
        // SAFETY: plain in-parameter.
        return unsafe { setrlimit(RLIMIT_STACK, &limit) } == 0;
    }
    false
}

/// Process-wide malloc stack capture. Present only with the `trace` feature on Apple; elsewhere use [`TRACE`].
#[cfg(all(feature = "trace", any(target_os = "macos", target_os = "ios")))]
pub mod trace;

/// Whether the `trace` feature is compiled in (Apple malloc logger). Always false in the default build.
pub const TRACE: bool = cfg!(all(feature = "trace", any(target_os = "macos", target_os = "ios")));
