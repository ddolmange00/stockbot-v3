//! The stack's stderr into rotated files (`stockctl.toml` `[log]`).
//!
//! Every child inherits `stockctl`'s stderr (`supervisor.rs` `Managed::spawn`),
//! and the launcher (`C:\stock\bin\runner-start.cmd`) redirected it into one
//! `stack.err.log` that nothing rotated: 67 MB over 2026-09-27..10-01, mostly
//! the collector's per-commit `INFO` lines. With `[log]`, `stockctl start`
//! points its own standard-error handle at a pipe before any child starts
//! ([`install`]); children inherit that pipe like they inherited the file, and
//! one thread drains it line by line into a [`RotatingLog`]. When `start`
//! returns, the original handle is put back, so the launcher's file still gets
//! the final error and its own start/exit markers.
//!
//! # What is never lost
//!
//! * The live file is only ever appended to and renamed — never truncated or
//!   rewritten. A file left by the previous run is appended to.
//! * A line is written whole into one file (rotation happens between lines).
//! * A line the log cannot take (disk full, a rename that left no live file)
//!   goes to the original stderr instead.
//! * The drain thread never stops reading while the process lives: a child
//!   blocked on a full pipe would be a stalled service.
//!
//! The rotated files (`<stem>.<YYYYMMDD-HHMMSS>[-N].log`, local time of the
//! rotation) beyond the newest `keep` are deleted — only names of that exact
//! shape; nothing else in the directory is touched.
//!
//! # The error stream
//!
//! Rotation by bytes keeps hours, not days, when the stack is loud: on
//! 2026-10-26 the 64 MiB files turned over every 20–60 minutes (the runner's
//! `SHADOW_RUNNER_TICK` lines were ~99 % of the bytes), so the 14 kept reached
//! back to 12:51 and the stock-runtime exit of 07:57 had no text left
//! anywhere. A line of the error stream ([`Mirror`]: a panic's header and the
//! lines after it, a fatal runtime error, an `ERROR` event, a child's refusal,
//! [`CHILD_EXITED`]) is also written to the original stderr — the launcher's
//! `stack.err.log`, which this module never rotates or prunes — so a death's
//! words outlive the rotation. The rotated log keeps every line as before.
//!
//! Windows only (the one platform the supervisor runs on): [`install`] refuses
//! elsewhere.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use chrono::{Local, NaiveDate, NaiveDateTime};

use super::config::LogConfig;

/// The live file plus its rotation rule.
#[derive(Debug)]
pub struct RotatingLog {
    dir: PathBuf,
    stem: String,
    max_bytes: u64,
    keep: usize,
    file: Option<File>,
    size: u64,
    day: NaiveDate,
    /// After a failed rename, size rotation waits until the file reaches this.
    retry_at: u64,
}

impl RotatingLog {
    /// Opens (appends to) `<dir>/<stem>.log`, creating the directory.
    ///
    /// # Errors
    ///
    /// The directory or the file cannot be created or opened.
    pub fn open(config: &LogConfig, now: NaiveDateTime) -> io::Result<RotatingLog> {
        fs::create_dir_all(&config.dir)?;
        let mut log = RotatingLog {
            dir: config.dir.clone(),
            stem: config.stem.clone(),
            max_bytes: config.max_bytes.max(1),
            keep: config.keep.max(1),
            file: None,
            size: 0,
            day: now.date(),
            retry_at: 0,
        };
        let file = log.open_live()?;
        let meta = file.metadata()?;
        log.size = meta.len();
        if log.size > 0 {
            // A file left by an earlier run belongs to the day it was last written.
            if let Ok(modified) = meta.modified() {
                log.day = chrono::DateTime::<Local>::from(modified).date_naive();
            }
        }
        log.file = Some(file);
        Ok(log)
    }

    /// The live file's path.
    #[must_use]
    pub fn live_path(&self) -> PathBuf {
        self.dir.join(format!("{}.log", self.stem))
    }

    fn open_live(&self) -> io::Result<File> {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.live_path())
    }

    /// Writes one line (its bytes as given, newline included) at the local
    /// time `now`, rotating first when the line would take the file past
    /// `max_bytes` or `now` is on a later day than the file.
    ///
    /// # Errors
    ///
    /// The line could not be written (the caller sends it elsewhere).
    pub fn write_line_at(&mut self, line: &[u8], now: NaiveDateTime) -> io::Result<()> {
        let incoming = u64::try_from(line.len()).unwrap_or(u64::MAX);
        let over = self.size > 0
            && self.size.saturating_add(incoming) > self.max_bytes
            && self.size >= self.retry_at;
        let new_day = self.size > 0 && now.date() != self.day;
        if (over || new_day)
            && let Err(error) = self.rotate(now)
        {
            self.retry_at = self.size.saturating_add(self.max_bytes / 4);
            self.day = now.date();
            let note = format!("[log] rotation of {} failed: {error}\n", self.stem);
            self.append(note.as_bytes())?;
        }
        self.append(line)
    }

    /// [`RotatingLog::write_line_at`] at the local wall clock.
    ///
    /// # Errors
    ///
    /// See [`RotatingLog::write_line_at`].
    pub fn write_line(&mut self, line: &[u8]) -> io::Result<()> {
        self.write_line_at(line, Local::now().naive_local())
    }

    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.file.is_none() {
            self.file = Some(self.open_live()?);
        }
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| io::Error::other("no live file"))?;
        file.write_all(bytes)?;
        self.size = self
            .size
            .saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        Ok(())
    }

    /// Renames the live file to its rotated name and starts a new one. On a
    /// failed rename the live file is reopened as it was (nothing moved).
    fn rotate(&mut self, now: NaiveDateTime) -> io::Result<()> {
        if let Some(mut file) = self.file.take() {
            file.flush()?;
        }
        let stamp = now.format("%Y%m%d-%H%M%S").to_string();
        let mut target = self.dir.join(format!("{}.{stamp}.log", self.stem));
        let mut n = 1;
        while target.exists() {
            target = self.dir.join(format!("{}.{stamp}-{n}.log", self.stem));
            n += 1;
        }
        if let Err(error) = fs::rename(self.live_path(), &target) {
            self.file = Some(self.open_live()?);
            return Err(error);
        }
        self.file = Some(self.open_live()?);
        self.size = 0;
        self.retry_at = 0;
        self.day = now.date();
        self.prune()
    }

    /// Deletes the rotated files of this stem beyond the newest `keep`.
    fn prune(&self) -> io::Result<()> {
        let rotated = rotated_files(&self.dir, &self.stem)?;
        let excess = rotated.len().saturating_sub(self.keep);
        for name in rotated.into_iter().take(excess) {
            fs::remove_file(self.dir.join(name))?;
        }
        Ok(())
    }
}

/// File names in `dir` of the shape `<stem>.<YYYYMMDD-HHMMSS>[-N].log`, oldest
/// first (by stamp, then `N`; the unsuffixed name of a second is its first).
///
/// # Errors
///
/// The directory cannot be listed.
pub fn rotated_files(dir: &Path, stem: &str) -> io::Result<Vec<String>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if is_rotated_name(&name, stem) {
            out.push(name);
        }
    }
    let order = |name: &String| -> (String, u64) {
        let rest = &name[stem.len() + 1..name.len() - ".log".len()];
        let (stamp, suffix) = rest.split_at(15);
        let n = suffix
            .strip_prefix('-')
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        (stamp.to_string(), n)
    };
    out.sort_by_cached_key(order);
    Ok(out)
}

fn is_rotated_name(name: &str, stem: &str) -> bool {
    let Some(rest) = name
        .strip_prefix(stem)
        .and_then(|r| r.strip_prefix('.'))
        .and_then(|r| r.strip_suffix(".log"))
    else {
        return false;
    };
    let (stamp, suffix) = rest.split_at(rest.len().min(15));
    let stamp_ok = stamp.len() == 15
        && stamp
            .char_indices()
            .all(|(i, c)| if i == 8 { c == '-' } else { c.is_ascii_digit() });
    let suffix_ok = suffix.is_empty()
        || suffix
            .strip_prefix('-')
            .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
    stamp_ok && suffix_ok
}

/// The supervisor's line for a child's exit (`supervisor.rs` `Managed::poll`).
pub const CHILD_EXITED: &str = "STOCKCTL_CHILD_EXITED";

/// Lines after a panic's header that still belong to it, at most (its message,
/// the backtrace note, a short backtrace).
const PANIC_TAIL: usize = 40;

/// Which captured lines are the error stream (module doc, "The error stream"),
/// line by line in the order the pipe gives them.
#[derive(Debug, Default)]
pub struct Mirror {
    /// Lines still owed to the panic whose header was seen last.
    panic_tail: usize,
}

impl Mirror {
    /// Whether `line` (its bytes as captured, newline included) is of the
    /// error stream:
    ///
    /// * a panic's header (`thread '…' panicked at …`) and the lines after it,
    ///   up to the backtrace note (`note: run with …`) or [`PANIC_TAIL`] lines;
    ///   a structured line (`{…}`) or a timestamped event ends it first — every
    ///   child writes into one pipe, and those are another writer's;
    /// * the runtime's last words: `fatal runtime error`, `memory allocation of`,
    ///   `has overflowed its stack`;
    /// * a child's refusal (`host startup/runtime refused`), an `ERROR` event of
    ///   the services' `tracing` output;
    /// * the structured lines of an exit or a refusal: [`CHILD_EXITED`],
    ///   `HOST_COMPOSITION_REFUSED`, `SHADOW_BOOT_REFUSED`.
    pub fn wants(&mut self, line: &[u8]) -> bool {
        let structured = line.first() == Some(&b'{');
        let event = stamped(line);
        if find(line, b"' panicked at ").is_some() && line.starts_with(b"thread '") {
            self.panic_tail = PANIC_TAIL;
            return true;
        }
        if self.panic_tail > 0 {
            if structured || event.is_some() {
                self.panic_tail = 0;
            } else {
                self.panic_tail -= 1;
                if line.starts_with(b"note: run with `RUST_BACKTRACE") {
                    self.panic_tail = 0;
                }
                return true;
            }
        }
        if structured {
            return [
                CHILD_EXITED,
                "HOST_COMPOSITION_REFUSED",
                "SHADOW_BOOT_REFUSED",
            ]
            .iter()
            .any(|name| find(line, format!("\"event\":\"{name}\"").as_bytes()).is_some());
        }
        if let Some(rest) = event {
            return rest.trim_ascii_start().starts_with(b"ERROR ");
        }
        line.starts_with(b"host startup/runtime refused")
            || line.starts_with(b"fatal runtime error")
            || line.starts_with(b"memory allocation of ")
            || find(line, b"has overflowed its stack").is_some()
    }
}

/// The rest of a `tracing` line after its RFC 3339 instant
/// (`2026-10-27T00:49:10.542271Z  WARN …`), `None` for any other line.
fn stamped(line: &[u8]) -> Option<&[u8]> {
    let digits = |range: std::ops::Range<usize>| {
        line.get(range)
            .is_some_and(|b| b.iter().all(u8::is_ascii_digit))
    };
    if !(digits(0..4) && line.get(4) == Some(&b'-') && line.get(10) == Some(&b'T')) {
        return None;
    }
    let end = find(&line[..line.len().min(40)], b"Z ")?;
    line.get(end + 1..)
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[cfg(windows)]
pub use windows::{Capture, install};

#[cfg(not(windows))]
/// Refused off Windows.
///
/// # Errors
///
/// Always [`io::ErrorKind::Unsupported`].
pub fn install(_config: &LogConfig) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "[log] stderr capture runs on Windows only",
    ))
}

#[cfg(windows)]
mod windows {
    use std::fs::File;
    use std::io::{self, BufRead, BufReader, Write};
    use std::mem::ManuallyDrop;
    use std::os::windows::io::{FromRawHandle, OwnedHandle, RawHandle};
    use std::sync::mpsc;
    use std::time::Duration;

    use chrono::Local;
    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, SetStdHandle};
    use windows_sys::Win32::System::Pipes::CreatePipe;

    use super::{LogConfig, Mirror, RotatingLog};

    /// Pipe buffer: a burst of child output fits before a writer waits on the drain.
    const PIPE_BYTES: u32 = 1 << 20;
    /// How long [`Capture`]'s drop waits for the drain to reach the pipe's end.
    const DRAIN_WAIT: Duration = Duration::from_secs(5);

    /// The installed capture; dropping it puts the original stderr back.
    #[derive(Debug)]
    pub struct Capture {
        /// The original standard-error handle (not owned: never closed here).
        original: usize,
        /// This process's write end; children hold their own duplicates.
        writer: Option<OwnedHandle>,
        done: mpsc::Receiver<()>,
    }

    /// Points this process's standard error at a pipe drained into
    /// `<dir>/<stem>.log` (module doc). Call before any child is spawned.
    ///
    /// # Errors
    ///
    /// The log cannot be opened, or the pipe cannot be created or installed
    /// (stderr is then left as it was).
    pub fn install(config: &LogConfig) -> io::Result<Capture> {
        let mut log = RotatingLog::open(config, Local::now().naive_local())?;
        let mut read: HANDLE = std::ptr::null_mut();
        let mut write: HANDLE = std::ptr::null_mut();
        // SAFETY: both out-pointers are valid locals; no security attributes
        // (the handles are not inheritable — a child gets a duplicate made
        // inheritable by `Command`'s `Stdio::inherit`).
        if unsafe { CreatePipe(&mut read, &mut write, std::ptr::null(), PIPE_BYTES) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: CreatePipe succeeded and transferred both handles to us.
        let reader = unsafe { File::from_raw_handle(read as RawHandle) };
        // SAFETY: as above.
        let writer = unsafe { OwnedHandle::from_raw_handle(write as RawHandle) };
        // SAFETY: GetStdHandle takes no pointers.
        let original = unsafe { GetStdHandle(STD_ERROR_HANDLE) };
        // SAFETY: `write` is a live handle owned by `writer` for the capture's life.
        if unsafe { SetStdHandle(STD_ERROR_HANDLE, write) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let original_raw = original as usize;
        let (send, done) = mpsc::channel();
        std::thread::Builder::new()
            .name("stack-log".to_string())
            .spawn(move || {
                drain(reader, &mut log, original_raw);
                let _ = send.send(());
            })
            .inspect_err(|_| {
                // SAFETY: restoring the handle we read above.
                unsafe { SetStdHandle(STD_ERROR_HANDLE, original) };
            })?;
        Ok(Capture {
            original: original_raw,
            writer: Some(writer),
            done,
        })
    }

    /// Reads lines until every write end is closed; a line the log refuses, and
    /// every line of the error stream ([`Mirror`]), goes to the original stderr.
    fn drain(reader: File, log: &mut RotatingLog, original: usize) {
        let mut reader = BufReader::with_capacity(64 * 1024, reader);
        let mut line = Vec::with_capacity(1024);
        let mut mirror = Mirror::default();
        loop {
            line.clear();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    // Asked of every line: a panic's header opens its tail either way.
                    let error_stream = mirror.wants(&line);
                    if log.write_line(&line).is_err() || error_stream {
                        fallback(original, &line);
                    }
                }
            }
        }
    }

    fn fallback(original: usize, bytes: &[u8]) {
        let handle = original as HANDLE;
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return;
        }
        // SAFETY: the original stderr handle stays open for the process's
        // life; ManuallyDrop keeps this File from closing it.
        let mut file = ManuallyDrop::new(unsafe { File::from_raw_handle(handle as RawHandle) });
        let _ = file.write_all(bytes);
    }

    impl Drop for Capture {
        fn drop(&mut self) {
            // SAFETY: restoring the handle read at install.
            unsafe { SetStdHandle(STD_ERROR_HANDLE, self.original as HANDLE) };
            self.writer.take();
            // Children still holding the pipe keep it open; do not wait for them.
            let _ = self.done.recv_timeout(DRAIN_WAIT);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use chrono::NaiveDate;

    use super::*;

    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn temp() -> Temp {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "stock-log-capture-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        Temp(dir)
    }
    fn config(dir: &Path, max_bytes: u64, keep: usize) -> LogConfig {
        LogConfig {
            dir: dir.to_path_buf(),
            stem: "stack".to_string(),
            max_bytes,
            keep,
        }
    }
    fn at(day: u32, hour: u32, minute: u32, second: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 10, day)
            .and_then(|d| d.and_hms_opt(hour, minute, second))
            .expect("instant")
    }
    fn all_lines(dir: &Path) -> Vec<String> {
        let mut names = rotated_files(dir, "stack").expect("listed");
        names.push("stack.log".to_string());
        names
            .iter()
            .flat_map(|name| {
                fs::read_to_string(dir.join(name))
                    .expect("read")
                    .lines()
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    #[test]
    fn size_rotation_keeps_whole_lines_in_order_and_the_newest_files() {
        let dir = temp();
        let mut log = RotatingLog::open(&config(&dir.0, 100, 3), at(5, 9, 0, 0)).expect("open");
        // 30 lines of 25 bytes: four lines per 100-byte file.
        for i in 0..30 {
            let line = format!("line {i:02} ................\n");
            assert_eq!(line.len(), 25);
            log.write_line_at(line.as_bytes(), at(5, 9, i / 60, i % 60))
                .expect("written");
        }
        let rotated = rotated_files(&dir.0, "stack").expect("listed");
        assert_eq!(rotated.len(), 3, "{rotated:?}");
        for name in &rotated {
            let text = fs::read_to_string(dir.0.join(name)).expect("read");
            assert!(
                text.len() <= 100 && text.ends_with('\n'),
                "{name}: {text:?}"
            );
        }
        // Kept = the newest three rotated files + the live one, contiguous and in order.
        let lines = all_lines(&dir.0);
        let numbers: Vec<u32> = lines
            .iter()
            .map(|l| l[5..7].parse().expect("number"))
            .collect();
        assert_eq!(*numbers.last().expect("one"), 29);
        assert!(numbers.windows(2).all(|w| w[1] == w[0] + 1), "{numbers:?}");
        assert_eq!(numbers.len(), 3 * 4 + 2);
    }

    #[test]
    fn a_new_day_rotates_and_an_earlier_runs_file_is_appended_to() {
        let dir = temp();
        fs::write(dir.0.join("stack.log"), b"from the last run\n").expect("seed");
        fs::write(dir.0.join("stack.err.log"), b"the launcher's file\n").expect("seed");
        fs::write(dir.0.join("stack.notes.log"), b"not a rotated name\n").expect("seed");
        let today = Local::now().naive_local();
        let mut log = RotatingLog::open(&config(&dir.0, 1 << 20, 1), today).expect("open");
        log.write_line_at(b"same day\n", today).expect("written");
        assert_eq!(
            fs::read_to_string(dir.0.join("stack.log")).expect("read"),
            "from the last run\nsame day\n"
        );
        let tomorrow = today + chrono::Days::new(1);
        log.write_line_at(b"next day\n", tomorrow).expect("written");
        log.write_line_at(b"day after\n", tomorrow + chrono::Days::new(1))
            .expect("written");
        assert_eq!(
            fs::read_to_string(dir.0.join("stack.log")).expect("read"),
            "day after\n"
        );
        // keep = 1: only the newest rotated file; the other names are untouched.
        let rotated = rotated_files(&dir.0, "stack").expect("listed");
        assert_eq!(rotated.len(), 1, "{rotated:?}");
        assert_eq!(
            fs::read_to_string(dir.0.join(&rotated[0])).expect("read"),
            "next day\n"
        );
        assert!(dir.0.join("stack.err.log").exists() && dir.0.join("stack.notes.log").exists());
    }

    #[test]
    fn rotated_names_are_recognised_exactly() {
        assert!(is_rotated_name("stack.20261004-235959.log", "stack"));
        assert!(is_rotated_name("stack.20261004-235959-2.log", "stack"));
        for name in [
            "stack.log",
            "stack.err.log",
            "stack.20261004-2359.log",
            "stack.20261004_235959.log",
            "stack.20261004-235959-.log",
            "stack.20261004-235959.log.bak",
            "other.20261004-235959.log",
        ] {
            assert!(!is_rotated_name(name, "stack"), "{name}");
        }
    }

    /// The error stream out of interleaved children: a panic and its tail (cut by
    /// another writer's line or the backtrace note), the runtime's last words, an
    /// `ERROR` event, a refusal and the exit lines — and nothing of the bulk.
    #[test]
    fn the_mirror_takes_the_error_stream_and_leaves_the_bulk() {
        // `+` = of the error stream, `-` = not; in pipe order (the panic tail is state).
        let lines = [
            "-2026-10-26T22:57:54.100000Z  INFO stock_stream::pipeline: bars committed\n",
            "-{\"event\":\"SHADOW_RUNNER_TICK\",\"universe_excluded\":[{\"code\":\"X\"}]}\n",
            "+thread 'main' panicked at stock-host/src/composition/runner.rs:120:9:\n",
            "+index out of bounds: the len is 0 but the index is 0\n",
            "+note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n",
            "-plain line after the panic\n",
            "+thread 'tokio-runtime-worker' panicked at src/x.rs:1:1:\n",
            "+first message line\n",
            "-2026-10-26T22:57:55.000000Z  WARN stock_stream::collector: HOT demand\n",
            "-second writer's plain line\n",
            "+2026-10-26T22:57:56.000000Z ERROR stock_stream::lake: commit failed\n",
            "+fatal runtime error: stack overflow\n",
            "+memory allocation of 1073741824 bytes failed\n",
            "+thread 'main' has overflowed its stack\n",
            "+host startup/runtime refused; no Python fallback: HOST_WRITER_FENCED\n",
            "+{\"code\":1,\"event\":\"STOCKCTL_CHILD_EXITED\",\"service\":\"STOCK_RUNTIME\"}\n",
            "+{\"detail\":\"x\",\"event\":\"HOST_COMPOSITION_REFUSED\"}\n",
            "-{\"event\":\"SHADOW_BOOT_STAGE\",\"stage\":\"accounts\"}\n",
            "-short\n",
            "-2026-1\n",
        ];
        let mut mirror = Mirror::default();
        for marked in lines {
            let (mark, line) = marked.split_at(1);
            assert_eq!(mirror.wants(line.as_bytes()), mark == "+", "{line:?}");
        }
        // A panic tail ends after PANIC_TAIL lines with no note.
        let mut mirror = Mirror::default();
        assert!(mirror.wants(b"thread 'a' panicked at f.rs:1:1:\n"));
        for _ in 0..PANIC_TAIL {
            assert!(mirror.wants(b"   3: frame\n"));
        }
        assert!(!mirror.wants(b"   4: frame\n"));
    }

    /// Run only as the child of the next test (it replaces this process's stderr).
    #[cfg(windows)]
    #[test]
    fn capture_child_scenario() {
        let Some(dir) = std::env::var_os("STOCK_LOG_CAPTURE_SCENARIO") else {
            return;
        };
        let keep = std::env::var("STOCK_LOG_CAPTURE_KEEP")
            .ok()
            .and_then(|k| k.parse().ok())
            .unwrap_or(2);
        let capture = install(&config(Path::new(&dir), 4096, keep)).expect("installed");
        eprintln!("parent line");
        let status = std::process::Command::new("cmd")
            .args(["/C", "echo child line 1>&2"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::inherit())
            .status()
            .expect("child ran");
        assert!(status.success());
        for i in 0..400 {
            eprintln!("bulk {i:04} ..................................");
        }
        drop(capture);
        eprintln!("after restore");
    }

    /// The process's stderr and an inheriting child's both land in the log,
    /// rotated and pruned; after the capture is dropped stderr is the
    /// original one again.
    #[cfg(windows)]
    #[test]
    fn stderr_of_the_process_and_its_children_lands_in_the_rotated_log() {
        let scenario = |dir: &Path, keep: usize| {
            let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
                .args([
                    "--exact",
                    "supervisor::log_capture::tests::capture_child_scenario",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env("STOCK_LOG_CAPTURE_SCENARIO", dir)
                .env("STOCK_LOG_CAPTURE_KEEP", keep.to_string())
                .output()
                .expect("scenario ran");
            let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
            assert!(output.status.success(), "{stderr}");
            // After the drop stderr is the original handle again; before it, nothing reached it.
            assert!(stderr.contains("after restore"), "{stderr}");
            assert!(
                !stderr.contains("parent line") && !stderr.contains("bulk 0399"),
                "{stderr}"
            );
        };
        let bulk = |i: usize| format!("bulk {i:04} ..................................");

        // Every line, in order, the inheriting child's included.
        let full = temp();
        scenario(&full.0, 1000);
        let lines = all_lines(&full.0);
        let expected: Vec<String> = ["parent line".to_string(), "child line ".to_string()]
            .into_iter()
            .chain((0..400).map(bulk))
            .collect();
        assert_eq!(lines, expected);
        assert!(rotated_files(&full.0, "stack").expect("listed").len() >= 4);

        // Pruned to the newest two rotated files; the latest lines all kept.
        let pruned = temp();
        scenario(&pruned.0, 2);
        assert_eq!(rotated_files(&pruned.0, "stack").expect("listed").len(), 2);
        let lines = all_lines(&pruned.0);
        assert_eq!(lines.last(), Some(&bulk(399)));
        assert!(!lines.iter().any(|l| l.contains("after restore")));
    }
}
