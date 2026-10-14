//! `stock-standalone`: one non-core child of `stockctl.toml` kept up without the stack — the
//! collector (`stock-stream`, the desk's live minute bars and order book) or the Toss account
//! reader (`stock-broker-view`) while the runner is down (대표님 2026-10-06 단독 기동 승인). It
//! replaces the resident Python supervisor `scripts/ops/collector_standalone.py` (lead 6e
//! 2026-10-14, 정민님 "파이썬 메모리 경로 → Rust"; inventory #16: two resident Python processes).
//!
//! ```text
//! stock-standalone <state-dir> --config <stockctl.toml> --child collector|broker_view
//!     --log-dir <dir>
//! ```
//!
//! The same rules as the Python supervisor, step for step:
//!
//! 1. The command is the `[collector]` / `[broker_view]` table of `stockctl.toml` as
//!    `stockctl deploy init` wrote it (exe, or the sibling of this `stockctl`, then the state
//!    directory, then its arguments) — for the collector without `--rest-tape` and the values
//!    that only run on the tape (`--ranks <list>`, `--tape-keys <n>`): the tape is the runner's.
//!    The env file is passed as a path; this process never opens it.
//! 2. The child ends when its stdin closes, so this process holds the pipe, sends
//!    `{"request":"HEALTH"}` every minute and logs the child's stdout and stderr with a time
//!    (a repeated line once per ten minutes; the collector's JSON snapshot only when its state
//!    changes or once a minute).
//! 3. While `stockctl start` owns the state directory (`stockctl.owner.json` names a live
//!    process, pid and start time — [`super::lock::LockRecord::is_live`]) it steps aside: `STOP`
//!    to the child (killed after two minutes) and a wait until the supervisor is gone. A second
//!    process of the child's image already running is never joined by a third.
//! 4. A child that ends is restarted after 10 s, doubling to 5 minutes; five ends in ten minutes
//!    rest it for 30 minutes.
//! 5. `<state-dir>/<name>-standalone.stop` stops it: `STOP` to the child, the file removed, exit 0.
//!
//! No order capability, no judgement, no scheduled task registered here.

use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child as Process, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Local;
use serde_json::Value;

use super::config::{Config, LogConfig};
use super::log_capture::RotatingLog;
use super::{Result, SupervisorError, lock, os, sibling_exe};
use crate::service::Request;

const HEALTH_EVERY: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_secs(5);
const STOP_GRACE: Duration = Duration::from_secs(120);
const BACKOFF_FIRST: Duration = Duration::from_secs(10);
const BACKOFF_MAX: Duration = Duration::from_secs(300);
const FLAP_WINDOW: Duration = Duration::from_secs(600);
const FLAP_COUNT: usize = 5;
const FLAP_REST: Duration = Duration::from_secs(1800);
const REPEAT_QUIET: Duration = Duration::from_secs(600);
const LOG_MAX_BYTES: u64 = 64 * 1024 * 1024;
const LOG_KEEP: usize = 3;

/// Which child this process keeps up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StandaloneChild {
    /// `stock-stream.exe`, `[collector]`.
    Collector,
    /// `stock-broker-view.exe`, `[broker_view]` (read-only, no argument dropped).
    BrokerView,
}

impl StandaloneChild {
    /// `--child` value.
    pub fn parse(value: &str) -> Option<StandaloneChild> {
        match value {
            "collector" => Some(StandaloneChild::Collector),
            "broker_view" => Some(StandaloneChild::BrokerView),
            _ => None,
        }
    }

    /// The log and stop-file name (`collector`, `broker-view`).
    pub const fn name(self) -> &'static str {
        match self {
            StandaloneChild::Collector => "collector",
            StandaloneChild::BrokerView => "broker-view",
        }
    }

    /// The process image.
    pub const fn image(self) -> &'static str {
        match self {
            StandaloneChild::Collector => "stock-stream.exe",
            StandaloneChild::BrokerView => "stock-broker-view.exe",
        }
    }

    const fn dropped(self) -> &'static [&'static str] {
        match self {
            StandaloneChild::Collector => &["--rest-tape"],
            StandaloneChild::BrokerView => &[],
        }
    }

    const fn dropped_with_value(self) -> &'static [&'static str] {
        match self {
            StandaloneChild::Collector => &["--ranks", "--tape-keys"],
            StandaloneChild::BrokerView => &[],
        }
    }

    /// `<state-dir>/<name>-standalone.stop`.
    pub fn stop_file(self, state_dir: &Path) -> PathBuf {
        state_dir.join(format!("{}-standalone.stop", self.name()))
    }
}

/// `args` without the child's dropped flags (and the value right after each flag of
/// `dropped_with_value`).
pub fn stripped_args(args: &[String], child: StandaloneChild) -> Vec<String> {
    let mut kept = Vec::new();
    let mut skip_value = false;
    for arg in args {
        if skip_value {
            skip_value = false;
            continue;
        }
        if child.dropped().contains(&arg.as_str()) {
            continue;
        }
        if child.dropped_with_value().contains(&arg.as_str()) {
            skip_value = true;
            continue;
        }
        kept.push(arg.clone());
    }
    kept
}

/// The child's executable and its arguments after the state directory (module doc, 1).
///
/// # Errors
///
/// `stockctl.toml` has no table for the child; the sibling executable cannot be named.
pub fn command(config: &Config, child: StandaloneChild) -> Result<(PathBuf, Vec<String>)> {
    let (exe, args) = match child {
        StandaloneChild::Collector => config
            .collector
            .as_ref()
            .map(|section| (section.exe.clone(), section.args.clone())),
        StandaloneChild::BrokerView => config
            .broker_view
            .as_ref()
            .map(|section| (section.exe.clone(), section.args.clone())),
    }
    .ok_or_else(|| {
        SupervisorError::Refused(format!(
            "stockctl.toml has no [{}] table",
            match child {
                StandaloneChild::Collector => "collector",
                StandaloneChild::BrokerView => "broker_view",
            }
        ))
    })?;
    let exe = match exe {
        Some(exe) => exe,
        None => sibling_exe(child.image())?,
    };
    Ok((exe, stripped_args(&args, child)))
}

/// The time-stamped, rotated log of this process (`<log-dir>/<name>-standalone.log`).
#[derive(Clone)]
struct Log(Arc<Mutex<RotatingLog>>);

impl Log {
    fn open(dir: &Path, child: StandaloneChild) -> std::io::Result<Log> {
        let config = LogConfig {
            dir: dir.to_path_buf(),
            stem: format!("{}-standalone", child.name()),
            max_bytes: LOG_MAX_BYTES,
            keep: LOG_KEEP,
        };
        Ok(Log(Arc::new(Mutex::new(RotatingLog::open(
            &config,
            Local::now().naive_local(),
        )?))))
    }

    fn write(&self, line: &str) {
        let now = Local::now();
        let text = format!("{} {}\n", now.format("%Y-%m-%d %H:%M:%S"), line.trim_end());
        let written = self
            .0
            .lock()
            .map_err(|_| std::io::Error::other("log lock poisoned"))
            .and_then(|mut log| log.write_line_at(text.as_bytes(), now.naive_local()));
        if let Err(error) = written {
            eprint!("log write failed: {error}: {text}");
        }
    }
}

/// Whether `stockctl start` owns `state_dir` now (module doc, 3).
fn stockctl_supervising(state_dir: &Path) -> bool {
    lock::read_record(state_dir)
        .ok()
        .and_then(|record| record.is_live().ok())
        .unwrap_or(false)
}

/// The pids of processes named `image`.
fn running(image: &str) -> Vec<u32> {
    os::enumerate()
        .map(|processes| {
            processes
                .into_iter()
                .filter(|process| process.image.eq_ignore_ascii_case(image))
                .map(|process| process.pid)
                .collect()
        })
        .unwrap_or_default()
}

/// Moves the child's lines to the log (module doc, 2).
fn pump(stream: impl Read + Send + 'static, log: Log, tag: &'static str) {
    std::thread::spawn(move || {
        let mut seen: BTreeMap<String, Instant> = BTreeMap::new();
        let mut last_snapshot: (Option<(Value, Value, String)>, Option<Instant>) = (None, None);
        for line in BufReader::new(stream).lines() {
            let Ok(line) = line else {
                break;
            };
            let now = Instant::now();
            if tag == "out" && line.starts_with('{') {
                let state = serde_json::from_str::<Value>(&line).ok().map(|doc| {
                    (
                        doc["lifecycle_state"].clone(),
                        doc["collector_state"].clone(),
                        doc["fault"].to_string(),
                    )
                });
                if state.is_some()
                    && state == last_snapshot.0
                    && last_snapshot
                        .1
                        .is_some_and(|at| now.duration_since(at) < HEALTH_EVERY)
                {
                    continue;
                }
                last_snapshot = (state, Some(now));
                log.write(&format!("[{tag}] {line}"));
                continue;
            }
            // A line that starts with its own time is keyed by the rest (module doc, 2).
            let key = match line.split_once(' ') {
                Some((head, rest)) if head.starts_with(|c: char| c.is_ascii_digit()) => {
                    rest.to_owned()
                }
                _ => line.clone(),
            };
            if seen
                .get(&key)
                .is_some_and(|at| now.duration_since(*at) < REPEAT_QUIET)
            {
                continue;
            }
            if seen.len() > 10_000 {
                seen.clear();
            }
            seen.insert(key, now);
            log.write(&format!("[{tag}] {line}"));
        }
    });
}

/// One control line, as the stack's supervisor writes it (`Managed::send`: the
/// [`Request`]'s serde form and a newline); false when it could not be written.
fn send(stdin: &mut ChildStdin, request: &Request) -> bool {
    let Ok(payload) = serde_json::to_string(request) else {
        return false;
    };
    stdin
        .write_all(format!("{payload}\n").as_bytes())
        .and_then(|()| stdin.flush())
        .is_ok()
}

fn stop(process: &mut Process, stdin: &mut ChildStdin, log: &Log, why: &str, name: &str) {
    log.write(&format!("stop {name} pid {}: {why}", process.id()));
    send(stdin, &Request::Stop);
    let deadline = Instant::now() + STOP_GRACE;
    loop {
        match process.try_wait() {
            Ok(Some(status)) => {
                log.write(&format!("{name} exited {status} after STOP"));
                return;
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(500)),
            _ => {
                let _ = process.kill();
                let _ = process.wait();
                log.write(&format!(
                    "{name} did not stop in {} s - killed",
                    STOP_GRACE.as_secs()
                ));
                return;
            }
        }
    }
}

/// Runs the supervisor until its stop file (module doc). Returns when stopped by the file.
///
/// # Errors
///
/// The log or the command cannot be set up (`stockctl` exits 1).
pub fn run(
    state_dir: &Path,
    config: &Config,
    child: StandaloneChild,
    log_dir: &Path,
) -> Result<()> {
    let log = Log::open(log_dir, child)
        .map_err(|error| SupervisorError::Refused(format!("log {}: {error}", log_dir.display())))?;
    let (exe, args) = command(config, child)?;
    let name = child.name();
    log.write(&format!(
        "supervisor pid {} up; {name} = {} (args from stockctl.toml, minus {:?} and {:?} with their values)",
        std::process::id(),
        exe.display(),
        child.dropped(),
        child.dropped_with_value()
    ));
    let stop_file = child.stop_file(state_dir);
    let stop_requested = || {
        if !stop_file.exists() {
            return false;
        }
        let _ = std::fs::remove_file(&stop_file);
        log.write(&format!("{} found - supervisor exits", stop_file.display()));
        true
    };
    // Rests `span`; true when the stop file appeared meanwhile.
    let rest = |span: Duration| {
        let end = Instant::now() + span;
        while Instant::now() < end {
            if stop_requested() {
                return true;
            }
            std::thread::sleep(POLL.min(end.saturating_duration_since(Instant::now())));
        }
        false
    };

    let mut exits: VecDeque<Instant> = VecDeque::new();
    let mut backoff = BACKOFF_FIRST;
    loop {
        if stop_requested() {
            return Ok(());
        }
        if stockctl_supervising(state_dir) {
            log.write(&format!(
                "stockctl is running - it owns the {name}; waiting"
            ));
            while stockctl_supervising(state_dir) {
                if rest(Duration::from_secs(30)) {
                    return Ok(());
                }
            }
            log.write("stockctl gone");
        }
        let others = running(child.image());
        if !others.is_empty() {
            log.write(&format!(
                "another {} is running ({others:?}) - not starting a second; retry in 60 s",
                child.image()
            ));
            if rest(Duration::from_secs(60)) {
                return Ok(());
            }
            continue;
        }

        let mut spawn = Command::new(&exe);
        spawn
            .arg(state_dir)
            .args(&args)
            .current_dir(state_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            spawn.creation_flags(CREATE_NO_WINDOW);
        }
        let mut process = match spawn.spawn() {
            Ok(process) => process,
            Err(error) => {
                log.write(&format!(
                    "{name} could not start: {error}; retry in {} s",
                    backoff.as_secs()
                ));
                if rest(backoff) {
                    return Ok(());
                }
                backoff = (backoff * 2).min(BACKOFF_MAX);
                continue;
            }
        };
        log.write(&format!("{name} started pid {}", process.id()));
        if let Some(stdout) = process.stdout.take() {
            pump(stdout, log.clone(), "out");
        }
        if let Some(stderr) = process.stderr.take() {
            pump(stderr, log.clone(), "err");
        }
        let Some(mut stdin) = process.stdin.take() else {
            let _ = process.kill();
            return Err(SupervisorError::Refused("child stdin was not piped".into()));
        };
        let started = Instant::now();
        let mut last_health: Option<Instant> = None;
        let code = loop {
            match process.try_wait() {
                Ok(Some(status)) => break status.to_string(),
                Ok(None) => {}
                Err(error) => break format!("wait failed: {error}"),
            }
            if stockctl_supervising(state_dir) {
                stop(&mut process, &mut stdin, &log, "stockctl started", name);
                break "stopped for stockctl".to_owned();
            }
            if stop_requested() {
                stop(&mut process, &mut stdin, &log, "stop file", name);
                return Ok(());
            }
            if last_health.is_none_or(|at| at.elapsed() >= HEALTH_EVERY) {
                send(&mut stdin, &Request::Health);
                last_health = Some(Instant::now());
            }
            std::thread::sleep(POLL);
        };
        drop(stdin);
        log.write(&format!("{name} pid {} ended with {code}", process.id()));
        if stockctl_supervising(state_dir) {
            continue;
        }

        let now = Instant::now();
        if now.duration_since(started) > BACKOFF_MAX {
            backoff = BACKOFF_FIRST;
        }
        exits.push_back(now);
        while exits
            .front()
            .is_some_and(|first| now.duration_since(*first) > FLAP_WINDOW)
        {
            exits.pop_front();
        }
        if exits.len() >= FLAP_COUNT {
            log.write(&format!(
                "{} exits in {} s - resting {} s",
                exits.len(),
                FLAP_WINDOW.as_secs(),
                FLAP_REST.as_secs()
            ));
            exits.clear();
            if rest(FLAP_REST) {
                return Ok(());
            }
            backoff = BACKOFF_FIRST;
            continue;
        }
        log.write(&format!("restart in {} s", backoff.as_secs()));
        if rest(backoff) {
            return Ok(());
        }
        backoff = (backoff * 2).min(BACKOFF_MAX);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    /// The collector loses the tape and the values that only run on it; the account reader
    /// keeps every argument (`collector_standalone.py` `stripped_args`).
    #[test]
    fn the_tape_arguments_are_dropped_for_the_collector_only() {
        let args = strings(&[
            "--env-file",
            "q.env",
            "--rest-tape",
            "--ranks",
            "KR,US",
            "--tape-keys",
            "2",
            "--token-cache-dir",
            "t",
        ]);
        assert_eq!(
            stripped_args(&args, StandaloneChild::Collector),
            strings(&["--env-file", "q.env", "--token-cache-dir", "t"])
        );
        assert_eq!(stripped_args(&args, StandaloneChild::BrokerView), args);
        assert_eq!(
            StandaloneChild::parse("broker_view"),
            Some(StandaloneChild::BrokerView)
        );
        assert_eq!(StandaloneChild::parse("runtime"), None);
        assert_eq!(
            StandaloneChild::Collector.stop_file(Path::new("s")),
            Path::new("s").join("collector-standalone.stop")
        );
    }

    /// The command is the stockctl.toml table as written; a missing table refuses.
    #[test]
    fn the_command_comes_from_the_stockctl_table() {
        let config = Config::parse(
            "[collector]\nexe = \"C:/stock/bin/stock-stream.exe\"\nargs = [\"--rest-tape\", \"--env-file\", \"q.env\"]\n",
        )
        .expect("config");
        let (exe, args) = command(&config, StandaloneChild::Collector).expect("command");
        assert_eq!(exe, PathBuf::from("C:/stock/bin/stock-stream.exe"));
        assert_eq!(args, strings(&["--env-file", "q.env"]));
        assert!(command(&config, StandaloneChild::BrokerView).is_err());
    }
}
