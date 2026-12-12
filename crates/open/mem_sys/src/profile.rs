//! Apple thread CPU time, initial-thread QoS and optional Instruments build intervals.
//! Scopes always close their signpost; warm Rust counters do not qualify native allocations.
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub fn thread_cpu_time_ns() -> std::io::Result<u64> {
    unsafe extern "C" {
        fn mem_sys_thread_cpu_ns() -> u64;
    }
    let value = unsafe { mem_sys_thread_cpu_ns() };
    if value == u64::MAX {
        Err(std::io::Error::other("Thread CPU clock is unavailable"))
    } else {
        Ok(value)
    }
}

#[cfg(windows)]
pub fn thread_cpu_time_ns() -> std::io::Result<u64> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> isize;
        fn GetThreadTimes(thread: isize, created: *mut [u32; 2], exited: *mut [u32; 2],
            kernel: *mut [u32; 2], user: *mut [u32; 2]) -> i32;
    }
    let (mut created, mut exited, mut kernel, mut user) = ([0; 2], [0; 2], [0; 2], [0; 2]);
    // FILETIME is two aligned DWORDs in low-to-high order, in units of 100 ns.
    let ok = unsafe { GetThreadTimes(GetCurrentThread(), &mut created, &mut exited, &mut kernel, &mut user) };
    let ticks = |[low, high]: [u32; 2]| (u64::from(high) << 32) | u64::from(low);
    if ok == 0 { Err(std::io::Error::last_os_error()) } else { Ok((ticks(kernel) + ticks(user)) * 100) }
}

#[cfg(not(any(windows, target_os = "macos", target_os = "ios")))]
pub fn thread_cpu_time_ns() -> std::io::Result<u64> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "Thread CPU clock is unavailable"))
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
pub fn ui_thread_priority() -> std::io::Result<()> {
    unsafe extern "C" {
        fn mem_sys_ui_thread_priority() -> i32;
    }
    match unsafe { mem_sys_ui_thread_priority() } {
        0 => Ok(()),
        code => Err(std::io::Error::from_raw_os_error(code)),
    }
}

unsafe extern "C" {
    fn mem_sys_frame_interval_begin(frame: u64) -> u64;
    fn mem_sys_frame_interval_end(interval: u64, wall: u64, cpu: u64);
}

pub struct FrameInterval {
    id: u64,
    wall: u64,
    cpu: u64,
}
impl FrameInterval {
    pub fn begin(frame: u64) -> Self {
        Self {
            id: unsafe { mem_sys_frame_interval_begin(frame) },
            wall: 0,
            cpu: 0,
        }
    }
    pub fn finish(mut self, wall_us: u64, cpu_us: u64) {
        self.wall = wall_us;
        self.cpu = cpu_us;
    }
}
impl Drop for FrameInterval {
    fn drop(&mut self) {
        unsafe { mem_sys_frame_interval_end(self.id, self.wall, self.cpu) };
    }
}
