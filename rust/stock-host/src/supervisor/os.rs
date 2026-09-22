//! Operating-system process facts the supervisor needs, and nothing else.
//!
//! Three questions only:
//!
//! * is the process with this pid the one I recorded (pid **and** start time,
//!   because pids are reused — `stock_runtime::reaper::ChildRecord::matches_observed`);
//! * which processes are running, under which image name;
//! * what command line was one of them started with.
//!
//! All three come from documented Win32/NT entry points linked through
//! `windows-sys`. No PowerShell, `wmic` or `cmd` child process is spawned: a
//! supervisor that shells out to read process state inherits that shell's
//! failure modes and its execution policy.

use std::io;

/// One running process as the OS reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessInfo {
    /// Operating-system process id.
    pub pid: u32,
    /// Base image name, e.g. `python.exe`.
    pub image: String,
}

/// What the supervisor could establish about a pid.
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
pub use windows::{command_line, enumerate, identity, terminate};

#[cfg(not(windows))]
pub use elsewhere::{command_line, enumerate, identity, terminate};

#[cfg(not(windows))]
mod elsewhere {
    use super::{Identity, ProcessInfo, io};

    fn unsupported() -> io::Error {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "process supervision requires Windows",
        )
    }

    /// Always fails: this platform has no supported inspection path.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::Unsupported`].
    pub fn identity(_pid: u32) -> io::Result<Identity> {
        Err(unsupported())
    }

    /// Always fails: this platform has no supported inspection path.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::Unsupported`].
    pub fn enumerate() -> io::Result<Vec<ProcessInfo>> {
        Err(unsupported())
    }

    /// Always fails: this platform has no supported inspection path.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::Unsupported`].
    pub fn command_line(_pid: u32) -> io::Result<String> {
        Err(unsupported())
    }

    /// Always fails: this platform has no supported inspection path.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::Unsupported`].
    pub fn terminate(_pid: u32, _start_time_ns: i64) -> io::Result<bool> {
        Err(unsupported())
    }
}

#[cfg(windows)]
mod windows {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::ptr::null_mut;

    use windows_sys::Wdk::System::Threading::{
        NtQueryInformationProcess, ProcessCommandLineInformation,
    };
    use windows_sys::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, FILETIME, INVALID_HANDLE_VALUE, STILL_ACTIVE,
        UNICODE_STRING,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_TERMINATE, TerminateProcess,
    };

    use super::{Identity, ProcessInfo, io};

    /// `STATUS_INFO_LENGTH_MISMATCH`: the documented answer to a zero-length probe.
    const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
    /// `STATUS_BUFFER_TOO_SMALL`: the same answer on some builds.
    const STATUS_BUFFER_TOO_SMALL: i32 = 0xC000_0023_u32 as i32;
    /// 100ns ticks between 1601-01-01 and 1970-01-01.
    const FILETIME_EPOCH_TICKS: i64 = 116_444_736_000_000_000;
    /// A command line longer than this is truncated rather than allocated for.
    const COMMAND_LINE_LIMIT: u32 = 64 * 1024;

    fn open(pid: u32, access: u32) -> io::Result<Option<OwnedHandle>> {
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

    fn unix_ns(time: FILETIME) -> Option<i64> {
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
            // A start time before the Unix epoch cannot be compared against the
            // supervisor's records, so the pid stays opaque instead of matching.
            Some(start_time_ns) if start_time_ns >= 0 => Ok(Identity::Alive { start_time_ns }),
            _ => Ok(Identity::Opaque),
        }
    }

    /// Lists every visible process with its base image name.
    ///
    /// # Errors
    ///
    /// The OS error from `CreateToolhelp32Snapshot` or the first walk step.
    pub fn enumerate() -> io::Result<Vec<ProcessInfo>> {
        // SAFETY: the flags are documented constants and 0 means "all processes".
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot.is_null() || snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a successful snapshot transfers one owned handle.
        let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
        let mut entry = PROCESSENTRY32W {
            dwSize: u32::try_from(size_of::<PROCESSENTRY32W>())
                .map_err(|error| io::Error::other(format!("PROCESSENTRY32W size: {error}")))?,
            ..Default::default()
        };
        // SAFETY: `entry` is a correctly sized, writable PROCESSENTRY32W and the
        // snapshot handle is live for the call.
        if unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut processes = Vec::new();
        loop {
            let name = entry.szExeFile;
            let len = name.iter().position(|c| *c == 0).unwrap_or(name.len());
            processes.push(ProcessInfo {
                pid: entry.th32ProcessID,
                image: String::from_utf16_lossy(&name[..len]),
            });
            // SAFETY: same contract as Process32FirstW; a zero return ends the walk.
            if unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) } == 0 {
                break;
            }
        }
        Ok(processes)
    }

    /// Reads a process command line through `ProcessCommandLineInformation`.
    ///
    /// Available since Windows 8.1 and satisfied by
    /// `PROCESS_QUERY_LIMITED_INFORMATION`, so no debug privilege and no
    /// `ReadProcessMemory` walk of another process's PEB is involved.
    ///
    /// # Errors
    ///
    /// The OS/NT error when the process cannot be opened or queried — including
    /// the access denial a higher-integrity process answers with. Callers must
    /// surface that as "unknown", never as "does not match".
    pub fn command_line(pid: u32) -> io::Result<String> {
        let handle = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "process exited"))?;
        let mut needed = 0_u32;
        // SAFETY: a null buffer with length 0 is the documented size probe; the
        // handle is live and `needed` is a writable u32.
        let status = unsafe {
            NtQueryInformationProcess(
                handle.as_raw_handle(),
                ProcessCommandLineInformation,
                null_mut(),
                0,
                &mut needed,
            )
        };
        if status != STATUS_INFO_LENGTH_MISMATCH && status != STATUS_BUFFER_TOO_SMALL {
            return Err(io::Error::other(format!(
                "NtQueryInformationProcess size probe: NTSTATUS {status:#010x}"
            )));
        }
        if needed == 0 || needed > COMMAND_LINE_LIMIT {
            return Err(io::Error::other(format!(
                "command line length {needed} outside 1..={COMMAND_LINE_LIMIT}"
            )));
        }
        // usize-aligned storage, because the reply starts with a UNICODE_STRING
        // holding a pointer. A Vec<u8> cast to that struct would be misaligned.
        let mut storage = vec![0_usize; (needed as usize).div_ceil(size_of::<usize>())];
        // SAFETY: the buffer has at least `needed` bytes and pointer alignment.
        let status = unsafe {
            NtQueryInformationProcess(
                handle.as_raw_handle(),
                ProcessCommandLineInformation,
                storage.as_mut_ptr().cast(),
                needed,
                &mut needed,
            )
        };
        if status < 0 {
            return Err(io::Error::other(format!(
                "NtQueryInformationProcess: NTSTATUS {status:#010x}"
            )));
        }
        // SAFETY: a successful query initialized a UNICODE_STRING at the head of
        // the buffer, and its Buffer points into the same allocation.
        let text = unsafe { &*storage.as_ptr().cast::<UNICODE_STRING>() };
        if text.Buffer.is_null() {
            return Ok(String::new());
        }
        let units = usize::from(text.Length / 2);
        // SAFETY: Length counts initialized bytes of the UTF-16 string the kernel
        // wrote into this buffer.
        let wide = unsafe { std::slice::from_raw_parts(text.Buffer, units) };
        Ok(String::from_utf16_lossy(wide))
    }

    /// Terminates `pid` only when it is still the process that started at
    /// `start_time_ns`.
    ///
    /// Returns whether a signal was sent. A pid that has already gone, or that
    /// now belongs to a different process, is left alone and reported `false`.
    ///
    /// # Errors
    ///
    /// The OS error from `OpenProcess`/`TerminateProcess`.
    pub fn terminate(pid: u32, start_time_ns: i64) -> io::Result<bool> {
        if identity(pid)?.start_time_ns() != Some(start_time_ns) {
            return Ok(false);
        }
        let Some(handle) = open(pid, PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION)? else {
            return Ok(false);
        };
        // Re-check after acquiring the terminate handle: between the first check
        // and now the pid could have been recycled, and the handle would then
        // name the new process.
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // SAFETY: live handle, four writable outputs.
        if unsafe {
            GetProcessTimes(
                handle.as_raw_handle(),
                &mut creation,
                &mut exit,
                &mut kernel,
                &mut user,
            )
        } == 0
            || unix_ns(creation) != Some(start_time_ns)
        {
            return Ok(false);
        }
        // SAFETY: the handle carries PROCESS_TERMINATE and names the recorded process.
        if unsafe { TerminateProcess(handle.as_raw_handle(), 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(true)
    }
}
