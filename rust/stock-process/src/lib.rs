//! Whether a pid is still the process that was recorded under it.
//!
//! Pids are reused, so "a process with this pid exists" says nothing on its own:
//! identity is pid **and** creation time (`stock_runtime::reaper::ChildRecord::matches_observed`).
//! Two crates need that answer and sit on different sides of `stock-stream`: the
//! supervisor (`stock-host::supervisor::os`, which re-exports this) and the lake
//! lock breaker the collector installs (`stock_lake::recover::install_liveness_probe`,
//! 2026-10-23: a collector killed mid-commit left a `_lock` that stopped every
//! restart). Hence its own crate below both.
//!
//! Documented Win32 entry points through `windows-sys` only; no `tasklist` or
//! PowerShell child process. Other platforms answer
//! [`std::io::ErrorKind::Unsupported`].

#![deny(missing_docs, unsafe_op_in_unsafe_fn)]

use std::io;

/// What could be established about a pid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Identity {
    /// No process holds this pid.
    Gone,
    /// The process exists and reported its start time.
    Alive {
        /// Process creation time, Unix nanoseconds.
        start_time_ns: i64,
    },
    /// The process exists but its identity could not be read. Fail closed:
    /// callers must treat this as *alive* and never reclaim its resources.
    Opaque,
}

impl Identity {
    /// The start time, when it could be read.
    pub const fn start_time_ns(self) -> Option<i64> {
        match self {
            Identity::Alive { start_time_ns } => Some(start_time_ns),
            _ => None,
        }
    }
}

#[cfg(windows)]
pub use windows::identity;

#[cfg(not(windows))]
pub use elsewhere::identity;

#[cfg(not(windows))]
mod elsewhere {
    use super::{Identity, io};

    /// Always fails: this platform has no supported inspection path.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::Unsupported`].
    pub fn identity(_pid: u32) -> io::Result<Identity> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "process identity requires Windows",
        ))
    }
}

/// The Win32 handle helpers the identity read is built on, shared with the
/// supervisor's command-line read and its start-time-checked terminate.
#[cfg(windows)]
pub mod windows {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

    use windows_sys::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, FILETIME, STILL_ACTIVE,
    };
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    use super::{Identity, io};

    /// 100ns ticks between 1601-01-01 and 1970-01-01.
    const FILETIME_EPOCH_TICKS: i64 = 116_444_736_000_000_000;

    /// Opens `pid` with `access`. `Ok(None)` is "no such pid".
    ///
    /// # Errors
    ///
    /// The OS error of any other refusal, the access denial included.
    pub fn open(pid: u32, access: u32) -> io::Result<Option<OwnedHandle>> {
        // SAFETY: OpenProcess takes no pointers; a failure is reported by a
        // null return and GetLastError.
        let handle = unsafe { OpenProcess(access, 0, pid) };
        if handle.is_null() {
            let error = io::Error::last_os_error();
            // ERROR_INVALID_PARAMETER is how Windows reports "no such pid".
            return match error.raw_os_error() {
                Some(code) if code == ERROR_INVALID_PARAMETER as i32 => Ok(None),
                _ => Err(error),
            };
        }
        // SAFETY: a successful OpenProcess transfers one owned handle.
        Ok(Some(unsafe { OwnedHandle::from_raw_handle(handle) }))
    }

    /// A `FILETIME` as Unix nanoseconds; `None` before the epoch or on overflow.
    pub fn unix_ns(time: FILETIME) -> Option<i64> {
        let ticks = (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
        i64::try_from(ticks)
            .ok()?
            .checked_sub(FILETIME_EPOCH_TICKS)?
            .checked_mul(100)
    }

    /// Resolves pid identity, failing closed on an unreadable process.
    ///
    /// `OpenProcess` succeeding is **not** evidence that a process is running.
    /// Windows keeps the process object alive for as long as any handle to it is
    /// open, so a parent that has not yet reaped its child — or any tool holding
    /// a handle — keeps the pid openable after the process has terminated. Two
    /// independent exit signals are therefore checked: a non-`STILL_ACTIVE` exit
    /// code, and a non-zero exit time from `GetProcessTimes`. Either one means
    /// [`Identity::Gone`]; only a process that shows neither is `Alive`.
    ///
    /// # Errors
    ///
    /// The OS error when the process could not be opened for a reason other than
    /// its absence or an access denial. A process that exists but refuses
    /// inspection is [`Identity::Opaque`], never `Gone`.
    pub fn identity(pid: u32) -> io::Result<Identity> {
        if pid == 0 {
            return Ok(Identity::Gone);
        }
        let handle = match open(pid, PROCESS_QUERY_LIMITED_INFORMATION) {
            Ok(Some(handle)) => handle,
            Ok(None) => return Ok(Identity::Gone),
            Err(error) if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => {
                return Ok(Identity::Opaque);
            }
            Err(error) => return Err(error),
        };
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // SAFETY: the handle is live for the call and all four outputs are
        // writable, correctly typed locals.
        let ok = unsafe {
            GetProcessTimes(
                handle.as_raw_handle(),
                &mut creation,
                &mut exit,
                &mut kernel,
                &mut user,
            )
        };
        if ok == 0 {
            return Ok(Identity::Opaque);
        }
        // The exit time is only defined once the process has exited, so it is
        // read as "non-zero proves exited", never as "zero proves running".
        if exit.dwLowDateTime != 0 || exit.dwHighDateTime != 0 {
            return Ok(Identity::Gone);
        }
        let mut code = 0_u32;
        // SAFETY: live handle and a writable u32.
        if unsafe { GetExitCodeProcess(handle.as_raw_handle(), &mut code) } == 0 {
            return Ok(Identity::Opaque);
        }
        if code != STILL_ACTIVE as u32 {
            return Ok(Identity::Gone);
        }
        match unix_ns(creation) {
            // A start time before the Unix epoch cannot be compared against
            // recorded times, so the pid stays opaque instead of matching.
            Some(start_time_ns) if start_time_ns >= 0 => Ok(Identity::Alive { start_time_ns }),
            _ => Ok(Identity::Opaque),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Identity, identity};

    /// This process is alive under its own pid (Windows); elsewhere the read is
    /// refused as unsupported, never answered as `Gone`.
    #[test]
    fn this_process_is_alive_or_unsupported() {
        match identity(std::process::id()) {
            Ok(Identity::Alive { start_time_ns }) => assert!(start_time_ns > 0),
            Ok(other) => panic!("own pid read as {other:?}"),
            Err(error) => assert_eq!(error.kind(), std::io::ErrorKind::Unsupported),
        }
    }

    /// Pid 0 is never a recorded process.
    #[test]
    #[cfg(windows)]
    fn pid_zero_is_gone() {
        assert_eq!(identity(0).expect("identity"), Identity::Gone);
    }
}
