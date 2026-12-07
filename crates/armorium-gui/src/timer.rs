//! Sleeping to a precise moment without spinning: Windows' high-resolution
//! waitable timer (Windows 10 1803+), so the 30 fps lighting frames don't
//! burn a core waiting for the next frame.

use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Threading::{
    CreateWaitableTimerExW, SetWaitableTimer, WaitForSingleObject,
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, INFINITE, TIMER_ALL_ACCESS,
};

/// A high-resolution timer for one thread.
pub struct Precise(HANDLE);

impl Precise {
    /// `None` on Windows versions without high-resolution timers.
    #[allow(unsafe_code)]
    pub fn new() -> Option<Self> {
        // SAFETY: no attributes, no name; we own the handle.
        let h = unsafe {
            CreateWaitableTimerExW(
                std::ptr::null(),
                std::ptr::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            )
        };
        (!h.is_null()).then_some(Self(h))
    }

    /// Sleeps for `d` (to within ~0.5 ms).
    #[allow(unsafe_code)]
    pub fn sleep(&self, d: Duration) {
        // Relative time in 100 ns units is negative.
        let due = -(i64::try_from(d.as_nanos() / 100).unwrap_or(i64::MAX)).max(1);
        // SAFETY: a live timer handle; no completion routine.
        unsafe {
            if SetWaitableTimer(self.0, &due, 0, None, std::ptr::null(), 0) != 0 {
                WaitForSingleObject(self.0, INFINITE);
            } else {
                std::thread::sleep(d);
            }
        }
    }
}

impl Drop for Precise {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: our own handle.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

#[allow(unsafe_code)]
// SAFETY: the timer handle is only ever used by the thread that owns the
// `Precise`; moving it to another thread before use is fine for Win32.
unsafe impl Send for Precise {}
