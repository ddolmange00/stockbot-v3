//! Synthetic `data/observe` trees for the golden tests.
//!
//! Nothing here touches the repository's real `data/` directory: every test
//! builds its own tree under the system temp directory and removes it on drop.
//! Modification times are **set explicitly**, because two of the three rules
//! under test are age rules and a test that depends on when it ran is not a
//! test.

// Each golden uses a subset of these helpers; the module is compiled once per
// test binary, so the unused half is genuinely unused there.
#![allow(dead_code)]

use std::fs::{self, File, FileTimes};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, UNIX_EPOCH};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// A self-cleaning temp directory.
pub struct TempRoot {
    path: PathBuf,
}

impl TempRoot {
    /// Creates `<temp>/stock-migrate-tests/<tag>-<pid>-<n>`.
    pub fn new(tag: &str) -> TempRoot {
        let seq = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir()
            .join("stock-migrate-tests")
            .join(format!("{tag}-{}-{seq}", std::process::id()));
        fs::create_dir_all(&path).expect("create temp root");
        TempRoot { path }
    }

    /// Root of the tree.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `<root>/<rel>`, with `/` accepted as the separator.
    pub fn join(&self, rel: &str) -> PathBuf {
        let mut path = self.path.clone();
        for part in rel.split('/') {
            path.push(part);
        }
        path
    }

    /// Writes `contents` at `rel`, creating parents.
    pub fn write(&self, rel: &str, contents: &str) -> PathBuf {
        let path = self.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(&path, contents).expect("write file");
        path
    }

    /// Writes `contents` at `rel` and stamps it at `mtime_ns`.
    pub fn write_at(&self, rel: &str, contents: &str, mtime_ns: i64) -> PathBuf {
        let path = self.write(rel, contents);
        set_mtime(&path, mtime_ns);
        path
    }

    /// Creates the directory `rel`.
    pub fn mkdir(&self, rel: &str) -> PathBuf {
        let path = self.join(rel);
        fs::create_dir_all(&path).expect("create dir");
        path
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        if let Err(err) = fs::remove_dir_all(&self.path)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("temp cleanup failed for {}: {err}", self.path.display());
        }
    }
}

/// Stamps a file's modification time at `ns` since the Unix epoch.
pub fn set_mtime(path: &Path, ns: i64) {
    let stamp = UNIX_EPOCH + Duration::from_nanos(u64::try_from(ns).expect("non-negative stamp"));
    let file = File::options()
        .write(true)
        .open(path)
        .expect("open for set_times");
    file.set_times(FileTimes::new().set_modified(stamp))
        .expect("set modification time");
}

/// One bar of a synthetic `chart_series.v1` document.
pub struct Bar {
    /// `YYYY-MM-DD`.
    pub date: &'static str,
    /// Open, as it will appear in the JSON.
    pub open: f64,
    /// High.
    pub high: f64,
    /// Low.
    pub low: f64,
    /// Close.
    pub close: f64,
    /// Volume.
    pub volume: f64,
}

/// Builds a `chart_series.v1` document.
///
/// Written by hand rather than with `serde_json::to_string`, so the decimal
/// text in the fixture is exactly what the converter has to recover a scale
/// from — a round trip through `f64` formatting would hide the very thing under
/// test.
pub fn chart_series(
    bar_set_id: &str,
    market: &str,
    symbol: &str,
    source: &str,
    as_of: &str,
    gap_count: Option<i64>,
    bars: &[Bar],
) -> String {
    let (timezone, session) = match market {
        "KR" => ("Asia/Seoul", "KRX_REGULAR"),
        "US" => ("America/New_York", "US_AS_OF"),
        other => panic!("unsupported market {other}"),
    };
    let gap = gap_count.map_or_else(|| "null".to_string(), |count| count.to_string());
    let rows: Vec<String> = bars
        .iter()
        .map(|bar| {
            format!(
                "    {{\n      \"date\": \"{}\",\n      \"open\": {},\n      \"high\": {},\n      \
                 \"low\": {},\n      \"close\": {},\n      \"volume\": {}\n    }}",
                bar.date, bar.open, bar.high, bar.low, bar.close, bar.volume
            )
        })
        .collect();
    format!(
        "{{\n  \"schema_version\": \"chart_series.v1\",\n  \"bar_set_id\": \"{bar_set_id}\",\n  \
         \"symbol\": \"{symbol}\",\n  \"market\": \"{market}\",\n  \"interval\": \"1d\",\n  \
         \"adjusted\": true,\n  \"timezone\": \"{timezone}\",\n  \"session\": \"{session}\",\n  \
         \"source\": \"{source}\",\n  \"as_of\": \"{as_of}\",\n  \"gap_count\": {gap},\n  \
         \"bars\": [\n{}\n  ]\n}}\n",
        rows.join(",\n")
    )
}

/// Every file below `root`, relative and `/` separated, sorted.
pub fn list_files(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    collect(root, root, &mut found);
    found.sort();
    found
}

fn collect(root: &Path, dir: &Path, into: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let entry = entry.expect("read entry");
        let path = entry.path();
        if path.is_dir() {
            collect(root, &path, into);
        } else {
            let rel = path.strip_prefix(root).expect("below root");
            into.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}
