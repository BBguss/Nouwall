//! What the process uses, and whether Windows runs out of memory.

use windows::core::BOOL;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Memory::{CreateMemoryResourceNotification, LowMemoryResourceNotification, QueryMemoryResourceNotification};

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
