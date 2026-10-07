//! `stock-migrate` — the `data/observe` JSON retirement tools (S8 E-4b,
//! `plan/S8.md` §E · `ARCHITECTURE.md` §6 · `plan/OPS.md` OPS-16 ·
//! `plan/impl/IMP-50-DATA.md` §4·§13).
//!
//! # Why this crate exists
//!
//! `ARCHITECTURE.md` §6 fixes the order of the retirement: **converter →
//! verification → replay sample → read-only archive → deletion**, and it puts
//! the *deletion policy* ahead of the format change, because the measured 12.4 GB
//! under `data/observe` is not caused by JSON — it is caused by never dropping a
//! superseded generation and by a cache with no TTL. This crate is the first two
//! steps of that order plus the plan for the last two, and it is deliberately
//! incapable of doing anything else:
//!
//! | command | question it answers | writes |
//! |---|---|---|
//! | [`inventory`] | what is under `data/observe`, by class and by bytes | one report |
//! | [`bars`] | can the daily chart cache become `bars.v1` Parquet, byte-verified | lake generations (only with `--apply`) |
//! | [`retention`] | which files are deletion/archive candidates, and which are protected | one plan |
//! | [`symbols`] | which canonical id each listed security gets, and why | one report (lake generation only with `--apply` + approval) |
//!
//! # Three rules that shape every module here
//!
//! * **Dry run is the default.** Every entry point takes an explicit `apply`
//!   flag, and [`retention::apply_plan`] additionally refuses to run without an
//!   owner approval token file (`.claude/rules/workflow.md` §7 — deleting user
//!   data is the owner's decision, not a tool's).
//! * **A parse failure is a reported `SKIPPED`, never a silent drop.** Every
//!   file the converter cannot turn into bars appears in the report with the
//!   reason; the totals are the whole tree, not the part that happened to work.
//! * **Determinism.** Directory entries are sorted before use, every map is a
//!   `BTreeMap`, and no report carries a wall-clock field — two runs over an
//!   unchanged tree produce byte-identical JSON.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod bars;
pub mod error;
pub mod history;
pub mod inventory;
pub mod retention;
pub mod symbols;
pub mod us_daily;
pub mod us_history;
pub mod us_link;

use std::fs::{self, Metadata};
use std::io::Read;
use std::path::{MAIN_SEPARATOR_STR, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;
use sha2::{Digest, Sha256};

pub use error::MigrateError;

/// Writer identity recorded in every lake manifest this crate commits, and the
/// prefix of every report file name.
pub const TOOL_ID: &str = "stock-migrate";

/// Chunk size of a streaming digest, matching `stock_lake::layout`.
pub const DIGEST_CHUNK_BYTES: usize = 64 * 1024;

/// One file found under a scanned root.
///
/// `rel_path` is always `/` separated and relative to the scan root, so a report
/// produced on Windows and one produced on Linux compare equal.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct FileFact {
    /// Path relative to the scan root, `/` separated.
    pub rel_path: String,
    /// Size in bytes as the filesystem reports it.
    pub bytes: u64,
    /// Last modification time, nanoseconds since the Unix epoch.
    pub mtime_ns: i64,
}

/// Every file below `root`, sorted by [`FileFact::rel_path`].
///
/// Directories are descended in sorted order and symlinks are **not** followed:
/// a link is reported as the entry it is, with its own metadata, so a loop
/// cannot make the walk unbounded and a link's target is never counted twice.
/// A name that is not valid UTF-8 is an error, not a skipped file — an
/// inventory that silently omits entries is worse than no inventory.
pub fn walk_files(root: &Path) -> Result<Vec<FileFact>, MigrateError> {
    let mut pending = vec![(root.to_path_buf(), String::new())];
    let mut found = Vec::new();
    while let Some((dir, prefix)) = pending.pop() {
        for (name, path) in sorted_dir(&dir)? {
            let rel = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let meta = fs::symlink_metadata(&path).map_err(|err| MigrateError::io(&path, err))?;
            if meta.is_dir() {
                pending.push((path, rel));
            } else {
                found.push(FileFact {
                    rel_path: rel,
                    bytes: meta.len(),
                    mtime_ns: mtime_ns(&path, &meta)?,
                });
            }
        }
    }
    found.sort();
    Ok(found)
}

/// Directory entries as `(file_name, full_path)`, sorted by name.
///
/// A missing directory yields an empty list — a class of the inventory that has
/// never been created is genuinely zero files, and that is a different statement
/// from an unreadable directory, which is still an error.
pub fn sorted_dir(dir: &Path) -> Result<Vec<(String, PathBuf)>, MigrateError> {
    let reader = match fs::read_dir(dir) {
        Ok(reader) => reader,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(MigrateError::io(dir, err)),
    };
    let mut entries = Vec::new();
    for entry in reader {
        let entry = entry.map_err(|err| MigrateError::io(dir, err))?;
        let path = entry.path();
        let name = entry
            .file_name()
            .to_str()
            .ok_or_else(|| MigrateError::NonUtf8Path {
                path: path.display().to_string(),
            })?
            .to_string();
        entries.push((name, path));
    }
    entries.sort();
    Ok(entries)
}

/// Total bytes of every file below `root` (the root itself included when it is a
/// file).
pub fn tree_bytes(root: &Path) -> Result<u64, MigrateError> {
    let meta = fs::symlink_metadata(root).map_err(|err| MigrateError::io(root, err))?;
    if !meta.is_dir() {
        return Ok(meta.len());
    }
    Ok(walk_files(root)?.iter().map(|file| file.bytes).sum())
}

/// Newest modification time below `root`, or `None` when it holds no file.
pub fn newest_mtime_ns(root: &Path) -> Result<Option<i64>, MigrateError> {
    Ok(walk_files(root)?.iter().map(|file| file.mtime_ns).max())
}

/// Size, newest modification time and content digest of one file.
///
/// The digest streams in [`DIGEST_CHUNK_BYTES`] chunks, so a multi-GiB index
/// never lands in memory.
pub fn file_identity(path: &Path) -> Result<(u64, i64, String), MigrateError> {
    let meta = fs::symlink_metadata(path).map_err(|err| MigrateError::io(path, err))?;
    let mtime = mtime_ns(path, &meta)?;
    let mut file = fs::File::open(path).map_err(|err| MigrateError::io(path, err))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; DIGEST_CHUNK_BYTES];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|err| MigrateError::io(path, err))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok((meta.len(), mtime, hex::encode(hasher.finalize())))
}

/// Size, newest modification time and content digest of a whole directory.
///
/// The digest covers every file's relative path, size, modification time **and
/// content digest**, in sorted order — so a file added, removed, renamed,
/// re-stamped or edited all change it. An empty directory digests as the empty
/// list rather than as an error.
pub fn tree_identity(root: &Path) -> Result<(u64, i64, String), MigrateError> {
    let files = walk_files(root)?;
    let mut hasher = Sha256::new();
    let mut bytes = 0_u64;
    let mut newest = i64::MIN;
    for file in &files {
        let (_, _, digest) =
            file_identity(&root.join(file.rel_path.replace('/', MAIN_SEPARATOR_STR)))?;
        hasher.update(file.rel_path.as_bytes());
        hasher.update([0]);
        hasher.update(file.bytes.to_string().as_bytes());
        hasher.update([0]);
        hasher.update(file.mtime_ns.to_string().as_bytes());
        hasher.update([0]);
        hasher.update(digest.as_bytes());
        hasher.update(*b"\n");
        bytes += file.bytes;
        newest = newest.max(file.mtime_ns);
    }
    Ok((bytes, newest, hex::encode(hasher.finalize())))
}

/// Digest of a byte string, for the plan fingerprint a journal carries.
pub fn bytes_sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Modification time of `meta` as nanoseconds since the Unix epoch.
///
/// Pre-epoch stamps are negative rather than clamped to zero, and a stamp too
/// large for `i64` nanoseconds is an error — a silently wrong timestamp decides
/// whether a file is a deletion candidate.
pub fn mtime_ns(path: &Path, meta: &Metadata) -> Result<i64, MigrateError> {
    let modified = meta.modified().map_err(|err| MigrateError::io(path, err))?;
    system_time_to_ns(path, modified)
}

/// [`SystemTime`] as nanoseconds since the Unix epoch.
pub fn system_time_to_ns(path: &Path, time: SystemTime) -> Result<i64, MigrateError> {
    let (sign, delta) = match time.duration_since(UNIX_EPOCH) {
        Ok(delta) => (1_i64, delta),
        Err(err) => (-1_i64, err.duration()),
    };
    let ns = i64::try_from(delta.as_nanos()).map_err(|_| MigrateError::InvalidArgument {
        field: "mtime".to_string(),
        reason: format!(
            "{} has a modification time outside the i64 nanosecond range",
            path.display()
        ),
    })?;
    Ok(sign * ns)
}

/// RFC 3339 rendering of a nanosecond instant, for the human column of a report.
pub fn utc_string(ns: i64) -> String {
    DateTime::<Utc>::from_timestamp_nanos(ns).to_rfc3339_opts(SecondsFormat::Nanos, true)
}

/// Reads a UTF-8 file, naming the path in the error.
pub fn read_text(path: &Path) -> Result<String, MigrateError> {
    fs::read_to_string(path).map_err(|err| MigrateError::io(path, err))
}

/// Writes `value` as pretty JSON with a trailing newline into `dir/file_name`.
///
/// The directory is created if needed. The file is written whole and replaced by
/// rename, so a reader never sees a half-written report.
pub fn write_report<T: Serialize>(
    dir: &Path,
    file_name: &str,
    value: &T,
) -> Result<PathBuf, MigrateError> {
    fs::create_dir_all(dir).map_err(|err| MigrateError::io(dir, err))?;
    let path = dir.join(file_name);
    let tmp = dir.join(format!("{file_name}.tmp"));
    let mut bytes = serde_json::to_vec_pretty(value).map_err(|err| MigrateError::Json {
        path: path.display().to_string(),
        detail: err.to_string(),
    })?;
    bytes.push(b'\n');
    fs::write(&tmp, &bytes).map_err(|err| MigrateError::io(&tmp, err))?;
    fs::rename(&tmp, &path).map_err(|err| MigrateError::io(&path, err))?;
    Ok(path)
}

/// Relative, `/` separated form of `path` under `root`.
pub fn relative_slash(root: &Path, path: &Path) -> Result<String, MigrateError> {
    let rest = path
        .strip_prefix(root)
        .map_err(|_| MigrateError::InvalidArgument {
            field: "path".to_string(),
            reason: format!("{} is not below {}", path.display(), root.display()),
        })?;
    let mut parts = Vec::new();
    for part in rest.components() {
        let text = part
            .as_os_str()
            .to_str()
            .ok_or_else(|| MigrateError::NonUtf8Path {
                path: path.display().to_string(),
            })?;
        parts.push(text.to_string());
    }
    Ok(parts.join("/"))
}
