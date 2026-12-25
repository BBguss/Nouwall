//! What the process uses, and whether Windows runs out of memory.

use std::time::Duration;

use nouwall_core::stats::Stats;
use windows::core::BOOL;
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::System::Memory::{CreateMemoryResourceNotification, LowMemoryResourceNotification, QueryMemoryResourceNotification};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetGuiResources, GetProcessHandleCount, GetProcessTimes, GR_GDIOBJECTS, GR_USEROBJECTS,
};

/// Fill in what Windows knows about this process.
pub fn measure(stats: &mut Stats) {
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = std::mem::size_of_val(&memory) as u32;
    // SAFETY: the pseudo handle needs no closing; the structure and its size
    // belong together, and the extended one starts like the basic one.
    unsafe {
        let me = GetCurrentProcess();
        if GetProcessMemoryInfo(me, (&raw mut memory).cast(), size).is_ok() {
            stats.private_bytes = memory.PrivateUsage as u64;
        }
        let mut times = [FILETIME::default(); 4];
        let [created, ended, kernel, user] = &mut times;
        if GetProcessTimes(me, created, ended, kernel, user).is_ok() {
            let ticks = |t: &FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
            // In units of 100 ns.
            stats.cpu_ms = (ticks(kernel) + ticks(user)) / 10_000;
        }
        let _ = GetProcessHandleCount(me, &mut stats.handles);
        stats.gdi_objects = GetGuiResources(me, GR_GDIOBJECTS);
        stats.user_objects = GetGuiResources(me, GR_USEROBJECTS);
    }
}

/// Processor time this process used since it started.
pub fn processor_time() -> Duration {
    let mut t = [FILETIME::default(); 4];
    let [created, ended, kernel, user] = &mut t;
    // SAFETY: the pseudo handle needs no closing; four times to write to.
    if unsafe { GetProcessTimes(GetCurrentProcess(), created, ended, kernel, user) }.is_err() {
        return Duration::ZERO;
    }
    let ticks = |t: &FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    // In units of 100 ns.
    Duration::from_nanos((ticks(&t[2]) + ticks(&t[3])) * 100)
}

/// Windows' own opinion on whether main memory is short.
pub struct LowMemory(Option<HANDLE>);

impl LowMemory {
    pub fn new() -> Self {
        let handle = unsafe { CreateMemoryResourceNotification(LowMemoryResourceNotification) };
        Self(handle.inspect_err(|e| log::warn!("low memory notification: {e}")).ok())
    }

    pub fn is_low(&self) -> bool {
        let mut low = BOOL(0);
        // SAFETY: the handle is ours until Drop.
        self.0.is_some_and(|h| unsafe { QueryMemoryResourceNotification(h, &mut low) }.is_ok()) && low.as_bool()
    }
}

impl Default for LowMemory {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for LowMemory {
    fn drop(&mut self) {
        if let Some(h) = self.0.take() {
            unsafe {
                let _ = CloseHandle(h);
            }
        }
    }
}
