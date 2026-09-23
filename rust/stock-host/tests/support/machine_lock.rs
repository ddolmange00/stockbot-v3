//! Machine-wide serialisation for goldens that start real service processes.
//!
//! The cold-boot inventory observes the operating system, not the test binary:
//! two supervised platforms of this installation alive at once is a genuine
//! duplicate-authority condition and refuses the boot. A `static Mutex` only
//! serialises tests inside one binary, so `process_service`, `stockctl` and
//! `cutover` — and the same binaries run from another worktree at the same
//! time — still raced each other and failed with reasons that had nothing to
//! do with the code under test. This guard holds the in-process mutex *and* a
//! session-scoped named mutex, so every process golden on the machine runs one
//! platform at a time. A holder that dies leaves the mutex abandoned, which the
//! kernel hands to the next waiter (`WAIT_ABANDONED_0`); nothing is left to
//! clean up.
#![allow(dead_code)]

use std::sync::{Mutex, MutexGuard};

#[cfg(windows)]
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED_0, WAIT_OBJECT_0};
#[cfg(windows)]
use windows_sys::Win32::System::Threading::{
    CreateMutexW, INFINITE, ReleaseMutex, WaitForSingleObject,
};

/// One name per installation of these goldens; `Local\` scopes it to the
/// interactive session that runs the tests, which is where every worktree's
/// test binary lives.
const NAME: &str = r"Local\stockbot-v3-process-golden";

/// Held for the whole life of one test that starts services.
pub struct MachineGuard {
    _local: MutexGuard<'static, ()>,
    #[cfg(windows)]
    handle: HANDLE,
}

#[cfg(windows)]
impl Drop for MachineGuard {
    fn drop(&mut self) {
        // SAFETY: `handle` is the mutex this guard acquired in `serial`; it is
        // released exactly once and closed after that.
        unsafe {
            ReleaseMutex(self.handle);
            CloseHandle(self.handle);
        }
    }
}

fn local() -> MutexGuard<'static, ()> {
    static LOCAL: Mutex<()> = Mutex::new(());
    LOCAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Serialises across every test binary and worktree on this machine.
#[cfg(windows)]
pub fn serial() -> MachineGuard {
    let local = local();
    let name: Vec<u16> = NAME.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `name` is NUL-terminated UTF-16 and outlives the call; a null
    // security descriptor gives the default DACL of this session.
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    assert!(
        !handle.is_null(),
        "named mutex {NAME} could not be created: os error {}",
        std::io::Error::last_os_error()
    );
    // SAFETY: `handle` is a valid mutex handle owned by this process.
    let waited = unsafe { WaitForSingleObject(handle, INFINITE) };
    assert!(
        waited == WAIT_OBJECT_0 || waited == WAIT_ABANDONED_0,
        "named mutex {NAME} wait returned {waited:#x}: os error {}",
        std::io::Error::last_os_error()
    );
    MachineGuard {
        _local: local,
        handle,
    }
}

/// The process goldens run on Windows only (named pipes, Task Scheduler
/// store, process inventory). Elsewhere the guard is the in-process mutex
/// alone, so the test binaries still compile for `cargo check --workspace
/// --all-targets` on the Mac regression runner; their tests are not expected
/// to pass there.
#[cfg(not(windows))]
pub fn serial() -> MachineGuard {
    MachineGuard { _local: local() }
}
