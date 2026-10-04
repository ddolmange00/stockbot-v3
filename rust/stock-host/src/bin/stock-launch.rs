//! `stock-launch` — run one scheduled-task wrapper without a window and hand
//! its exit code back to Task Scheduler.
//!
//! ```text
//! stock-launch.exe <program> [arguments…]
//! e.g. Execute  C:\stock\bin\stock-launch.exe
//!      Argument C:\stock\bin\py-module.cmd stockbot_io.jobs.ingest_acc_inputs --market KR
//! ```
//!
//! The `\STOCK\` tasks ran `conhost.exe --headless cmd.exe /c <wrapper>` so no
//! console window opened, but `conhost --headless` exits 0 whatever its child
//! returned — a job that failed with 3 was recorded as `LastTaskResult 0`
//! (measured by the stock-analysis worker, lead 2026-10-04). This launcher is a
//! GUI-subsystem program (no console of its own, so nothing flashes), starts
//! `<program>` with `CREATE_NO_WINDOW` (its console exists but is never shown),
//! waits, and exits with the program's exit code unchanged — the full 32-bit
//! value, so a crash status such as `0xC0000005` reaches the task result too.
//!
//! A `.cmd`/`.bat` program is run by the standard library through `cmd.exe /c`
//! with its arguments escaped for the batch parser (an argument it cannot
//! escape safely is refused, never passed half-quoted); the wrapper's own
//! `exit /b %ERRORLEVEL%` is what comes back. The program's stdin is empty and
//! its output goes to its hidden console, as under `conhost --headless` — a job
//! keeps writing its own log file.
//!
//! Exit [`LAUNCH_FAILED`] (120) when no program is named or it cannot be
//! started; nothing else is ever reported as the launcher's own code.

#![windows_subsystem = "windows"]

use std::process::{Command, Stdio};

/// The launcher's own failure: no program named, or it could not be started.
const LAUNCH_FAILED: i32 = 120;

/// `CREATE_NO_WINDOW` (`winbase.h`): the child's console is created hidden.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn main() {
    let mut args = std::env::args_os().skip(1);
    let Some(program) = args.next() else {
        std::process::exit(LAUNCH_FAILED);
    };
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let code = match command.status() {
        // On Windows every exit has a code (the full u32, as i32 bits).
        Ok(status) => status.code().unwrap_or(LAUNCH_FAILED),
        Err(_) => LAUNCH_FAILED,
    };
    std::process::exit(code);
}
