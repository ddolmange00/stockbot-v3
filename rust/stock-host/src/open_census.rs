//! The once-a-minute `OPEN_CENSUS` line of the desk and the runner (DESK-1101-RUN P3-6).
//!
//! The kernel's nonpaged pool grows while the stack runs (~21 MB/h on 2026-11-01, ~80 MB/h in
//! market hours, plan DESK-1101 S10) and only a reboot gives it back. Measured that day: the
//! stack's own handle counts stayed flat, and the pool grew with the machine's process creations
//! (mostly agent shells), not with file opens — but the desk alone made ~4.5 k file-system calls a
//! second besides its 30 k reads, and nothing said which datasets or databases they were. This
//! line keeps, for the next live session, what this process opened in the last minute beside the
//! machine's kernel pool sizes:
//!
//! - lake files per dataset (`stock_lake::opens`: `CURRENT`, manifests, data files, whole-file
//!   digests);
//! - SQLite connections per database file — every connection this process opens, counted by an
//!   SQLite auto-extension ([`start`] registers it), so no open site has to remember to count;
//! - this process's handle count and its read / other I/O operation counts of the minute;
//! - the kernel's nonpaged and paged pool bytes, handle, process and thread counts
//!   (`K32GetPerformanceInfo`, the same numbers as `\Memory\Pool Nonpaged Bytes`).
//!
//! A reading that fails is `{"unavailable": <why>}`, never a zero. Observation only: the line is
//! built and written by its own thread, and nothing here can fail, delay or change a read — the
//! auto-extension only counts and always answers `SQLITE_OK`.
//!
//! Memory (DESK-1101-RUN P3-3): beside the process's private bytes, the line says how much of it
//! is live allocations — the Rust heap ([`CountingAlloc`], installed by the `stock-surface` binary
//! only: the runner's allocator is untouched) and SQLite's own heap (`sqlite3_memory_used`) — so
//! what the holders in `held` say they keep can be laid against what is allocated, and private
//! bytes beyond both are the allocator keeping freed memory, not a holder.

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// How often the line is written.
pub const PERIOD: Duration = Duration::from_secs(60);
/// The event name (one greppable word: the runner's log is mostly tick lines).
pub const EVENT: &str = "OPEN_CENSUS";
/// Datasets / databases listed by name in one line; the rest are summed into `*_other`.
const LISTED: usize = 12;

/// Starts the census of this process once: registers the SQLite counter and spawns the thread
/// that hands one [`EVENT`] line to `sink` every [`PERIOD`]. A second call does nothing; a thread
/// that cannot be spawned leaves the process uncounted, never refused.
pub fn start(service: &'static str, sink: fn(Value)) {
    start_with(service, sink, nothing_held);
}

/// [`start`] with what the process holds in memory beside its opens (`held`, called once a line —
/// the desk: its D1 month index, DESK-1101-RUN P3-3), as the line's `held`.
pub fn start_with(service: &'static str, sink: fn(Value), held: fn() -> Value) {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    count_sqlite_opens();
    let _ = std::thread::Builder::new()
        .name("open-census".to_string())
        .spawn(move || {
            let mut census = Census::new(service, held);
            loop {
                std::thread::sleep(PERIOD);
                sink(census.line());
            }
        });
}

fn nothing_held() -> Value {
    Value::Null
}

/// A sink for a process whose log is its standard error (the runner: `stockctl`'s rotated log).
pub fn to_stderr(line: Value) {
    eprintln!("{line}");
}

/// Bytes allocated through [`CountingAlloc`] and not freed.
static HEAP_LIVE: AtomicUsize = AtomicUsize::new(0);

/// The bytes [`CountingAlloc`] holds now — 0 in a binary that does not install it (the desk's
/// first tick says its heap after each part with it).
pub fn heap_live_bytes() -> usize {
    HEAP_LIVE.load(Ordering::Relaxed)
}
/// The most [`HEAP_LIVE`] reached since the last line ([`heap_line`] starts the next window).
static HEAP_PEAK: AtomicUsize = AtomicUsize::new(0);

/// The system allocator, counting the bytes it holds for this process (DESK-1101-RUN P3-3): one
/// relaxed add per allocation and one per free, nothing else — every call is forwarded unchanged.
/// A binary installs it with `#[global_allocator]` (the desk's `stock-surface` only); in a binary
/// that does not, nothing is counted and the line says so.
#[derive(Clone, Copy, Debug, Default)]
pub struct CountingAlloc;

fn heap_grew(by: usize) {
    let now = HEAP_LIVE
        .fetch_add(by, Ordering::Relaxed)
        .saturating_add(by);
    if now > HEAP_PEAK.load(Ordering::Relaxed) {
        HEAP_PEAK.fetch_max(now, Ordering::Relaxed);
    }
}

fn heap_shrank(by: usize) {
    HEAP_LIVE.fetch_sub(by, Ordering::Relaxed);
}

// SAFETY: every call is forwarded unchanged to `System`, which upholds `GlobalAlloc`'s contract;
// the counters are plain atomics that never allocate.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: forwarded unchanged (the caller's layout).
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            heap_grew(layout.size());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: forwarded unchanged (the caller's layout).
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            heap_grew(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from this allocator (so from `System`) with `layout`.
        unsafe { System.dealloc(ptr, layout) };
        heap_shrank(layout.size());
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: forwarded unchanged.
        let moved = unsafe { System.realloc(ptr, layout, new_size) };
        if !moved.is_null() {
            if new_size >= layout.size() {
                heap_grew(new_size - layout.size());
            } else {
                heap_shrank(layout.size() - new_size);
            }
        }
        moved
    }
}

/// The counted heap now and its peak since the previous call (which starts the next window); a
/// binary without [`CountingAlloc`] has counted nothing — a process allocates before its first
/// line, so zero means not counted, never an empty heap.
fn heap_line() -> Value {
    let live = HEAP_LIVE.load(Ordering::Relaxed);
    if live == 0 {
        return json!({ "unavailable": "the allocator is not counted in this binary" });
    }
    let peak = HEAP_PEAK.swap(live, Ordering::Relaxed).max(live);
    json!({ "live_bytes": live, "window_peak_bytes": peak })
}

/// SQLite's own heap (its page caches, statements and schemas — allocated outside the Rust
/// allocator): bytes held now and the most since the process started (read without resetting:
/// the line changes nothing in SQLite, in the desk or the runner).
fn sqlite_heap_line() -> Value {
    // SAFETY: both are thread-safe reads of SQLite's memory statistics (the bundled build keeps
    // `SQLITE_DEFAULT_MEMSTATUS` on); `0` = the highwater is not reset.
    let (used, highwater) = unsafe {
        (
            rusqlite::ffi::sqlite3_memory_used(),
            rusqlite::ffi::sqlite3_memory_highwater(0),
        )
    };
    json!({ "used_bytes": used, "highwater_bytes": highwater })
}

/// The state between two lines.
struct Census {
    service: &'static str,
    lake: stock_lake::opens::OpenWindow,
    sqlite: HashMap<String, u64>,
    io: Option<Io>,
    at: Instant,
    held: fn() -> Value,
}

impl Census {
    fn new(service: &'static str, held: fn() -> Value) -> Census {
        Census {
            service,
            held,
            lake: stock_lake::opens::OpenWindow::new(),
            sqlite: sqlite_totals(),
            io: probe::io().ok(),
            at: Instant::now(),
        }
    }

    /// The line of the window since the previous one.
    fn line(&mut self) -> Value {
        let now = Instant::now();
        let window_s = now.saturating_duration_since(self.at).as_secs_f64();
        self.at = now;

        let lake = self.lake.take();
        let lake_files: u64 = lake
            .iter()
            .map(stock_lake::opens::DatasetOpens::files)
            .sum();
        let lake_listed: Vec<Value> = lake
            .iter()
            .take(LISTED)
            .map(|row| {
                json!({
                    "dataset": row.dataset, "current": row.current, "manifest": row.manifest,
                    "data": row.data, "digest": row.digest,
                })
            })
            .collect();
        let lake_other: u64 = lake
            .iter()
            .skip(LISTED)
            .map(stock_lake::opens::DatasetOpens::files)
            .sum();

        let totals = sqlite_totals();
        let mut sqlite: Vec<(String, u64)> = totals
            .iter()
            .filter_map(|(db, total)| {
                let opened = total.saturating_sub(self.sqlite.get(db).copied().unwrap_or(0));
                (opened > 0).then(|| (db.clone(), opened))
            })
            .collect();
        sqlite.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        self.sqlite = totals;
        let sqlite_opens: u64 = sqlite.iter().map(|(_, n)| n).sum();
        let sqlite_listed: Vec<Value> = sqlite
            .iter()
            .take(LISTED)
            .map(|(db, opens)| json!({ "db": db, "opens": opens }))
            .collect();
        let sqlite_other: u64 = sqlite.iter().skip(LISTED).map(|(_, n)| n).sum();

        let io = match probe::io() {
            Ok(now) => {
                let line = match self.io {
                    Some(before) => json!({
                        "handles": now.handles,
                        "reads": now.reads.saturating_sub(before.reads),
                        "writes": now.writes.saturating_sub(before.writes),
                        "other_ops": now.other.saturating_sub(before.other),
                        "read_bytes": now.read_bytes.saturating_sub(before.read_bytes),
                    }),
                    None => json!({ "handles": now.handles, "unavailable": "no earlier reading" }),
                };
                self.io = Some(now);
                line
            }
            Err(why) => {
                self.io = None;
                json!({ "unavailable": why })
            }
        };
        let kernel = match probe::kernel() {
            Ok(kernel) => json!({
                "nonpaged_bytes": kernel.nonpaged_bytes, "paged_bytes": kernel.paged_bytes,
                "handles": kernel.handles, "processes": kernel.processes,
                "threads": kernel.threads,
            }),
            Err(why) => json!({ "unavailable": why }),
        };
        // The process's own memory (DESK-1101-RUN P3-3: the desk's private bytes, the runner's
        // budget) and what it says it holds.
        let memory = match probe::memory() {
            Ok(memory) => json!({
                "private_bytes": memory.private_bytes, "working_set_bytes": memory.working_set_bytes,
                "peak_working_set_bytes": memory.peak_working_set_bytes,
                "heap": heap_line(),
                "sqlite_heap": sqlite_heap_line(),
            }),
            Err(why) => json!({
                "unavailable": why, "heap": heap_line(), "sqlite_heap": sqlite_heap_line(),
            }),
        };

        json!({
            "event": EVENT,
            "service": self.service,
            "at": chrono::Utc::now().to_rfc3339(),
            "window_s": (window_s * 10.0).round() / 10.0,
            "lake_files": lake_files,
            "lake": lake_listed,
            "lake_other_files": lake_other,
            "sqlite_opens": sqlite_opens,
            "sqlite": sqlite_listed,
            "sqlite_other_opens": sqlite_other,
            "io": io,
            "kernel": kernel,
            "memory": memory,
            "held": (self.held)(),
        })
    }
}

fn sqlite_counts() -> &'static Mutex<HashMap<String, u64>> {
    static COUNTS: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
    COUNTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn sqlite_totals() -> HashMap<String, u64> {
    sqlite_counts()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// The label of a database file: its directory's name and its own (`state/runtime.sqlite`,
/// `live-execd/execution.sqlite`); `:memory:` for an in-memory or temporary database.
fn sqlite_label(path: Option<&str>) -> String {
    let Some(path) = path.filter(|path| !path.is_empty()) else {
        return ":memory:".to_string();
    };
    let path = std::path::Path::new(path);
    let file = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    match path
        .parent()
        .and_then(std::path::Path::file_name)
        .map(|dir| dir.to_string_lossy().into_owned())
    {
        Some(dir) => format!("{dir}/{file}"),
        None => file,
    }
}

fn note_sqlite_open(path: Option<&str>) {
    let label = sqlite_label(path);
    let mut counts = sqlite_counts()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let count = counts.entry(label).or_insert(0);
    *count = count.saturating_add(1);
}

/// The auto-extension: counts the connection and changes nothing on it.
fn on_open(conn: rusqlite::Connection) -> rusqlite::Result<()> {
    note_sqlite_open(conn.path());
    Ok(())
}

unsafe extern "C" fn on_open_raw(
    db: *mut rusqlite::ffi::sqlite3,
    pz_err_msg: *mut *mut std::ffi::c_char,
    _: *const rusqlite::ffi::sqlite3_api_routines,
) -> std::ffi::c_int {
    // SAFETY: SQLite calls this with the connection it is opening, which stays open for the whole
    // call; `init_auto_extension` wraps it in a non-owning `Connection` (never closed here) and
    // turns a panic into an error instead of unwinding into C. `on_open` opens no database and
    // touches no extension list.
    unsafe { rusqlite::auto_extension::init_auto_extension(db, pz_err_msg, on_open) }
}

/// Registers [`on_open`] for every connection this process opens from now on (a second
/// registration of the same entry point is a no-op in SQLite).
fn count_sqlite_opens() {
    // SAFETY: `on_open_raw` is a plain `extern "C"` entry point that opens no database, does not
    // close the one it is given and does not touch the auto-extension list.
    let _ = unsafe { rusqlite::auto_extension::register_auto_extension(on_open_raw) };
}

/// One reading of this process's handle and I/O operation counts (made on Windows only).
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug)]
struct Io {
    handles: u64,
    reads: u64,
    writes: u64,
    other: u64,
    read_bytes: u64,
}

/// The machine's kernel numbers (made on Windows only).
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug)]
struct Kernel {
    nonpaged_bytes: u64,
    paged_bytes: u64,
    handles: u64,
    processes: u64,
    threads: u64,
}

/// The process's memory (`K32GetProcessMemoryInfo`).
#[derive(Clone, Copy, Debug)]
struct Memory {
    private_bytes: u64,
    working_set_bytes: u64,
    peak_working_set_bytes: u64,
}

#[cfg(windows)]
mod probe {
    use super::{Io, Kernel, Memory};
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetPerformanceInfo, K32GetProcessMemoryInfo, PERFORMANCE_INFORMATION,
        PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetProcessHandleCount, GetProcessIoCounters, IO_COUNTERS,
    };

    pub(super) fn io() -> Result<Io, &'static str> {
        let mut counters = IO_COUNTERS::default();
        // SAFETY: a pseudo-handle to this process and a pointer to a live local.
        if unsafe { GetProcessIoCounters(GetCurrentProcess(), &raw mut counters) } == 0 {
            return Err("GetProcessIoCounters failed");
        }
        let mut handles = 0u32;
        // SAFETY: a pseudo-handle to this process and a pointer to a live local u32.
        if unsafe { GetProcessHandleCount(GetCurrentProcess(), &raw mut handles) } == 0 {
            return Err("GetProcessHandleCount failed");
        }
        Ok(Io {
            handles: u64::from(handles),
            reads: counters.ReadOperationCount,
            writes: counters.WriteOperationCount,
            other: counters.OtherOperationCount,
            read_bytes: counters.ReadTransferCount,
        })
    }

    pub(super) fn kernel() -> Result<Kernel, &'static str> {
        let mut info = PERFORMANCE_INFORMATION {
            cb: u32::try_from(size_of::<PERFORMANCE_INFORMATION>()).unwrap_or(0),
            ..Default::default()
        };
        // SAFETY: a pointer to a live local whose size `cb` names.
        if unsafe { K32GetPerformanceInfo(&raw mut info, info.cb) } == 0 {
            return Err("K32GetPerformanceInfo failed");
        }
        let page = info.PageSize as u64;
        Ok(Kernel {
            nonpaged_bytes: (info.KernelNonpaged as u64).saturating_mul(page),
            paged_bytes: (info.KernelPaged as u64).saturating_mul(page),
            handles: u64::from(info.HandleCount),
            processes: u64::from(info.ProcessCount),
            threads: u64::from(info.ThreadCount),
        })
    }

    pub(super) fn memory() -> Result<Memory, &'static str> {
        let mut counters = PROCESS_MEMORY_COUNTERS_EX {
            cb: u32::try_from(size_of::<PROCESS_MEMORY_COUNTERS_EX>()).unwrap_or(0),
            ..Default::default()
        };
        // SAFETY: a pseudo-handle to this process and a pointer to a live local whose size `cb`
        // names; the _EX form starts with the plain one's fields, as the API documents.
        if unsafe {
            K32GetProcessMemoryInfo(
                GetCurrentProcess(),
                (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
                counters.cb,
            )
        } == 0
        {
            return Err("K32GetProcessMemoryInfo failed");
        }
        Ok(Memory {
            private_bytes: counters.PrivateUsage as u64,
            working_set_bytes: counters.WorkingSetSize as u64,
            peak_working_set_bytes: counters.PeakWorkingSetSize as u64,
        })
    }
}

#[cfg(not(windows))]
mod probe {
    use super::{Io, Kernel, Memory};

    pub(super) fn io() -> Result<Io, &'static str> {
        Err("not measured off Windows")
    }

    pub(super) fn memory() -> Result<Memory, &'static str> {
        Err("not measured off Windows")
    }

    pub(super) fn kernel() -> Result<Kernel, &'static str> {
        Err("not measured off Windows")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_census_sqlite_label_is_directory_and_file() {
        let path = std::path::Path::new("data")
            .join("state")
            .join("runtime.sqlite");
        assert_eq!(sqlite_label(path.to_str()), "state/runtime.sqlite");
        assert_eq!(sqlite_label(Some("")), ":memory:");
        assert_eq!(sqlite_label(None), ":memory:");
        assert_eq!(sqlite_label(Some("runtime.sqlite")), "runtime.sqlite");
    }

    /// The counting allocator adds what it hands out and takes back what is freed or shrunk, and
    /// the line's window peak is the most held since the previous line. (The test binary's own
    /// allocator is not the counting one: only these calls move the counters, though another test
    /// thread calling `heap_line` may restart the window — so the peak is read once, here.)
    #[test]
    fn open_census_counting_allocator_counts_live_bytes_and_the_window_peak() {
        let alloc = CountingAlloc;
        let before = HEAP_LIVE.load(Ordering::Relaxed);
        let layout = Layout::from_size_align(1 << 20, 8).expect("layout");
        // SAFETY: a non-zero layout, freed below with the same layout.
        let ptr = unsafe { alloc.alloc(layout) };
        assert!(!ptr.is_null());
        assert_eq!(HEAP_LIVE.load(Ordering::Relaxed) - before, 1 << 20);
        // SAFETY: `ptr` came from `alloc` with `layout`; grown to 3 MiB.
        let ptr = unsafe { alloc.realloc(ptr, layout, 3 << 20) };
        assert!(!ptr.is_null());
        assert_eq!(HEAP_LIVE.load(Ordering::Relaxed) - before, 3 << 20);
        assert!(HEAP_PEAK.load(Ordering::Relaxed) >= before + (3 << 20));
        let grown = Layout::from_size_align(3 << 20, 8).expect("layout");
        // SAFETY: shrunk back to 2 MiB.
        let ptr = unsafe { alloc.realloc(ptr, grown, 2 << 20) };
        assert!(!ptr.is_null());
        assert_eq!(HEAP_LIVE.load(Ordering::Relaxed) - before, 2 << 20);
        let line = heap_line();
        let live = line["live_bytes"].as_u64().expect("counted");
        assert!(live >= 2 << 20, "{line}");
        assert!(
            line["window_peak_bytes"]
                .as_u64()
                .is_some_and(|peak| peak >= live),
            "{line}"
        );
        let shrunk = Layout::from_size_align(2 << 20, 8).expect("layout");
        // SAFETY: `ptr` came from `realloc` above with `shrunk`'s size.
        unsafe { alloc.dealloc(ptr, shrunk) };
        assert_eq!(HEAP_LIVE.load(Ordering::Relaxed), before);
        // A zeroed allocation counts the same and is zeroed.
        let small = Layout::from_size_align(64, 8).expect("layout");
        // SAFETY: a non-zero layout, freed right after.
        let zeroed = unsafe { alloc.alloc_zeroed(small) };
        assert!(!zeroed.is_null());
        // SAFETY: 64 readable bytes just allocated.
        assert!(
            unsafe { std::slice::from_raw_parts(zeroed, 64) }
                .iter()
                .all(|b| *b == 0)
        );
        assert_eq!(HEAP_LIVE.load(Ordering::Relaxed) - before, 64);
        // SAFETY: `zeroed` came from `alloc_zeroed` with `small`.
        unsafe { alloc.dealloc(zeroed, small) };
        assert_eq!(HEAP_LIVE.load(Ordering::Relaxed), before);
    }

    /// SQLite's heap is read from its own statistics: an open connection holds some.
    #[test]
    fn open_census_reads_sqlite_heap() {
        let conn = rusqlite::Connection::open_in_memory().expect("open");
        conn.execute_batch("CREATE TABLE t(x); INSERT INTO t VALUES (1);")
            .expect("write");
        let line = sqlite_heap_line();
        assert!(line["used_bytes"].as_i64().is_some_and(|b| b > 0), "{line}");
        assert!(line["highwater_bytes"].as_i64().is_some_and(|b| b > 0));
        drop(conn);
    }

    #[test]
    fn open_census_counts_every_sqlite_connection_and_lists_the_window() {
        count_sqlite_opens();
        let dir = std::env::temp_dir().join(format!(
            "open-census-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let db = dir.join("census-test.sqlite");
        let label = sqlite_label(db.to_str());
        drop(rusqlite::Connection::open(&db).expect("create"));
        let mut census = Census::new("test", nothing_held);
        let before = sqlite_totals().get(&label).copied().unwrap_or(0);
        for _ in 0..3 {
            let conn = rusqlite::Connection::open_with_flags(
                &db,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .expect("open");
            let one: i64 = conn
                .query_row("SELECT 1", [], |row| row.get(0))
                .expect("query");
            assert_eq!(one, 1, "the counter changes nothing on the connection");
        }
        assert_eq!(
            sqlite_totals().get(&label).copied().unwrap_or(0) - before,
            3
        );
        let line = census.line();
        assert_eq!(line["event"], EVENT);
        let listed = line["sqlite"]
            .as_array()
            .expect("list")
            .iter()
            .find(|row| row["db"] == label.as_str())
            .cloned()
            .expect("this test's database in the window");
        assert_eq!(listed["opens"], 3);
        // The next window starts after this one: nothing of this test is in it.
        let next = census.line();
        assert!(
            next["sqlite"]
                .as_array()
                .expect("list")
                .iter()
                .all(|row| row["db"] != label.as_str())
        );
        // A reading that is not taken is a reason, never a zero.
        if cfg!(windows) {
            assert!(
                line["kernel"]["nonpaged_bytes"]
                    .as_u64()
                    .is_some_and(|b| b > 0)
            );
            assert!(line["io"]["handles"].as_u64().is_some_and(|h| h > 0));
        } else {
            assert!(line["kernel"]["unavailable"].is_string());
            assert!(line["io"]["unavailable"].is_string());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
