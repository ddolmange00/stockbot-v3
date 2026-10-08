//! `stock-launch`: the scheduled-task wrapper's exit code is the launcher's
//! (`conhost --headless` returned 0 for every child, lead 2026-10-04), its
//! arguments arrive unchanged, and a launch that cannot start says so with 120.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;

struct Temp(PathBuf);
impl Temp {
    /// A directory of its own per test: the tests run in parallel threads of
    /// one process, and the clock's 100 ns grain can hand two of them the same
    /// instant — the first to finish would delete the other's wrapper (cmd:
    /// "the system cannot find the path specified", exit 1).
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stock-launch-{}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn launch(args: &[&std::ffi::OsStr]) -> Option<i32> {
    Command::new(env!("CARGO_BIN_EXE_stock-launch"))
        .args(args)
        .status()
        .expect("launcher ran")
        .code()
}

fn wrapper(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, format!("@echo off\r\n{body}\r\n")).unwrap();
    path
}

#[test]
fn the_wrappers_exit_code_is_the_launchers() {
    let temp = Temp::new();
    for (code, expected) in [("0", 0), ("3", 3), ("-1073741819", -1_073_741_819)] {
        let cmd = wrapper(
            &temp.0,
            &format!("exit{}.cmd", code.replace('-', "m")),
            &format!("exit /b {code}"),
        );
        assert_eq!(launch(&[cmd.as_os_str()]), Some(expected), "exit /b {code}");
    }
}

#[test]
fn arguments_reach_the_wrapper_unchanged() {
    let temp = Temp::new();
    let out = temp.0.join("args.txt");
    let cmd = wrapper(
        &temp.0,
        "args.cmd",
        &format!(
            "echo [%1] [%2] [%3]> \"{}\"\r\nexit /b %ERRORLEVEL%",
            out.display()
        ),
    );
    let code = launch(&[
        cmd.as_os_str(),
        "stockbot_io.jobs.ingest_acc_inputs".as_ref(),
        "--market".as_ref(),
        r"C:\stock\deploy\shadow_config.json".as_ref(),
    ]);
    assert_eq!(code, Some(0));
    assert_eq!(
        std::fs::read_to_string(&out).unwrap().trim_end(),
        r"[stockbot_io.jobs.ingest_acc_inputs] [--market] [C:\stock\deploy\shadow_config.json]"
    );
}

#[test]
fn a_launch_that_cannot_start_is_120() {
    let temp = Temp::new();
    assert_eq!(launch(&[]), Some(120));
    let missing = temp.0.join("no-such-program.exe");
    assert_eq!(launch(&[missing.as_os_str()]), Some(120));
}
