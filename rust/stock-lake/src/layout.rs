//! On-disk names, the single-writer lock, and the small IO primitives every
//! other module shares.
//!
//! One partition directory looks like this:
//!
//! ```text
//! <root>/<dataset>/<partition>/
//!   CURRENT                              decimal generation, the only visibility switch
//!   CURRENT.tmp                          crash residue, never read
//!   _lock                                single-writer lock: writer_id, pid, acquired_at_ns
//!   _manifests/gen-0000000042.json       sealed manifest, zero padded so lexical = numeric
//!   _manifests/gen-0000000042.json.tmp   generation reservation, then the staged manifest
//!   _manifests/gen-0000000041.json.tombstone   gc'd generation: renamed before its data goes
//!                                        (recover reads it); removed after the data by
//!                                        `DeferredSweep::finish_removing_tombstones`, else kept
//!   _tmp/<writer_id>-<pid>-<ns>-<seq>/   in-flight write, invisible to readers
//!   _quarantine/<writer_id>-<pid>-<ns>-<seq>/  refused writer's output, never deleted by the loser
//!   gen-42/part-0000.parquet             data files of generation 42
//! ```
//!
//! Readers never list `gen-*`. They read `CURRENT`, then the manifest it names,
//! then only the files that manifest lists — that is what makes an orphaned
//! directory harmless instead of a phantom row source.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use crate::error::LakeError;

/// Directory holding sealed manifests.
pub const MANIFEST_DIR: &str = "_manifests";
/// Directory holding in-flight writer output.
pub const TEMP_DIR: &str = "_tmp";
/// Directory where a writer that lost the compare-and-swap parks its output.
/// Evidence of a single-writer violation is kept, never deleted by the loser.
pub const QUARANTINE_DIR: &str = "_quarantine";
/// Single-writer lock file.
pub const LOCK_FILE: &str = "_lock";
/// Staging name for an atomic lock rewrite (heartbeat, fence replacement).
pub const LOCK_TMP_FILE: &str = "_lock.tmp";
/// File naming the committed generation.
pub const CURRENT_FILE: &str = "CURRENT";
/// Staging name for [`CURRENT_FILE`].
pub const CURRENT_TMP_FILE: &str = "CURRENT.tmp";
/// Marker of a retired partition ([`crate::retire`]).
pub const RETIRED_FILE: &str = "RETIRED";
/// Staging name for [`RETIRED_FILE`].
pub const RETIRED_TMP_FILE: &str = "RETIRED.tmp";
/// Prefix of a generation data directory.
pub const GENERATION_PREFIX: &str = "gen-";
/// Suffix appended to a manifest when its data is garbage collected.
pub const TOMBSTONE_SUFFIX: &str = ".tombstone";
/// Staging suffix for any file written before a rename.
pub const TMP_SUFFIX: &str = ".tmp";
/// Manifest extension.
pub const MANIFEST_SUFFIX: &str = ".json";
/// Evidence file dropped beside quarantined output.
pub const QUARANTINE_EVIDENCE: &str = "QUARANTINE.json";
/// Digits a generation number is padded to in a manifest file name. Ten digits
/// keeps lexical order equal to numeric order for every generation this lake can
/// reach in its lifetime.
pub const GENERATION_PAD: usize = 10;
/// Chunk size for streaming digests. Large enough to keep syscalls cheap, small
/// enough that a multi-GiB Parquet file never lands in memory.
pub const DIGEST_CHUNK_BYTES: usize = 64 * 1024;

/// Bytes hashed between heartbeats. Hashing is the other long stretch of a
/// commit with no file being created, so the liveness stamp is refreshed every
/// 64 MiB — a second or two of work on any disk this runs on.
pub const HEARTBEAT_BYTES: u64 = 64 * 1024 * 1024;
/// How long a writer waits for the partition lock before giving up. Long enough
/// that two writers serialise instead of both failing, short enough that a dead
/// holder is noticed.
pub const LOCK_WAIT: Duration = Duration::from_secs(5);

/// Names this crate owns inside a partition directory. A partition path that
/// contains one of them would collide with the layout itself.
pub const RESERVED_SEGMENTS: [&str; 8] = [
    MANIFEST_DIR,
    TEMP_DIR,
    QUARANTINE_DIR,
    LOCK_FILE,
    LOCK_TMP_FILE,
    CURRENT_FILE,
    RETIRED_FILE,
    RETIRED_TMP_FILE,
];

/// `<root>/<dataset>/<partition>`.
pub fn partition_dir(root: &Path, dataset: &str, partition: &str) -> Result<PathBuf, LakeError> {
    check_name("dataset", dataset)?;
    check_relative("partition", partition)?;
    if let Some(first) = partition.split('/').next()
        && first == dataset
    {
        return Err(LakeError::InvalidArgument {
            field: "partition".to_string(),
            reason: format!(
                "{partition:?} repeats the dataset segment; pass the partition below the dataset \
                 (see layout::from_domain_partition)"
            ),
        });
    }
    let mut path = root.join(dataset);
    for segment in partition.split('/') {
        path.push(segment);
    }
    Ok(path)
}

/// Converts a `stock_domain::lake` partition path into the partition this crate
/// takes.
///
/// `stock_domain::lake::bars_partition` returns the whole path from the `data/`
/// root — `lake/canonical/bars/market=KR/tf=D1/period=2026-09` — because that
/// is the layout SSOT. The last segment is `date=` or `period=` depending on the
/// timeframe's grain, and this crate treats either as an opaque name. This crate
/// takes the lake root and the dataset as
/// separate arguments, so the domain path has to give up its first three
/// segments. Doing that by hand at every call site is how a partition ends up
/// nested one level deeper than its manifest says.
pub fn from_domain_partition(dataset: &str, domain_path: &str) -> Result<String, LakeError> {
    check_name("dataset", dataset)?;
    for lake_root in [
        stock_domain::lake::LAKE_CANONICAL,
        stock_domain::lake::LAKE_FEATURES,
        stock_domain::lake::LAKE_RAW,
    ] {
        let prefix = format!("{lake_root}/{dataset}/");
        if let Some(rest) = domain_path.strip_prefix(&prefix) {
            check_relative("partition", rest)?;
            return Ok(rest.to_string());
        }
    }
    Err(LakeError::InvalidArgument {
        field: "domain_path".to_string(),
        reason: format!(
            "{domain_path:?} does not start with one of \
             lake/{{canonical,features,raw}}/{dataset}/"
        ),
    })
}

/// `<partition>/gen-<n>`.
pub fn generation_dir(partition_dir: &Path, generation: u64) -> PathBuf {
    partition_dir.join(generation_dir_name(generation))
}

/// `gen-<n>`, unpadded — the form `plan/S8.md` §E spells for data directories.
pub fn generation_dir_name(generation: u64) -> String {
    format!("{GENERATION_PREFIX}{generation}")
}

/// `<partition>/_manifests/gen-<0000000n>.json`.
pub fn manifest_path(partition_dir: &Path, generation: u64) -> PathBuf {
    partition_dir
        .join(MANIFEST_DIR)
        .join(manifest_file_name(generation))
}

/// `gen-<0000000n>.json`.
pub fn manifest_file_name(generation: u64) -> String {
    format!("{GENERATION_PREFIX}{generation:0GENERATION_PAD$}{MANIFEST_SUFFIX}")
}

/// `<partition>/_manifests/gen-<0000000n>.json.tmp` — also the generation
/// reservation.
pub fn manifest_tmp_path(partition_dir: &Path, generation: u64) -> PathBuf {
    partition_dir
        .join(MANIFEST_DIR)
        .join(format!("{}{TMP_SUFFIX}", manifest_file_name(generation)))
}

/// `<partition>/_manifests/gen-<0000000n>.json.tombstone`.
pub fn tombstone_path(partition_dir: &Path, generation: u64) -> PathBuf {
    partition_dir.join(MANIFEST_DIR).join(format!(
        "{}{TOMBSTONE_SUFFIX}",
        manifest_file_name(generation)
    ))
}

/// `<partition>/CURRENT`.
pub fn current_path(partition_dir: &Path) -> PathBuf {
    partition_dir.join(CURRENT_FILE)
}

/// `<partition>/RETIRED`.
pub fn retired_path(partition_dir: &Path) -> PathBuf {
    partition_dir.join(RETIRED_FILE)
}

/// Parses `gen-<n>` back to `n`, rejecting any spelling this crate would not
/// have written (`gen-007`, `gen-`, `gen-x`). An unrecognised entry is reported,
/// never guessed at and never deleted.
pub fn parse_generation_dir(name: &str) -> Option<u64> {
    let digits = name.strip_prefix(GENERATION_PREFIX)?;
    let parsed: u64 = digits.parse().ok()?;
    (generation_dir_name(parsed) == name).then_some(parsed)
}

/// Parses `gen-<0000000n>.json` back to `n` with the same round-trip rule.
pub fn parse_manifest_file(name: &str) -> Option<u64> {
    let digits = name
        .strip_prefix(GENERATION_PREFIX)?
        .strip_suffix(MANIFEST_SUFFIX)?;
    let parsed: u64 = digits.parse().ok()?;
    (manifest_file_name(parsed) == name).then_some(parsed)
}

/// Reads the committed generation. `Ok(None)` means the partition exists (or
/// does not) but nothing was ever committed; a `CURRENT` that is present and
/// unreadable is an error, not a `None`.
pub fn read_current(partition_dir: &Path) -> Result<Option<u64>, LakeError> {
    let path = current_path(partition_dir);
    crate::opens::note(&path, crate::opens::Open::Current);
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(LakeError::io(&path, err)),
    };
    let trimmed = raw.trim();
    match trimmed.parse::<u64>() {
        Ok(0) | Err(_) => Err(LakeError::CorruptCurrent {
            path: path.display().to_string(),
            reason: format!("expected a decimal generation >= 1, found {trimmed:?}"),
        }),
        Ok(generation) => Ok(Some(generation)),
    }
}

/// Writes `bytes` to `path` and forces them to the device.
///
/// Windows has no way to fsync a directory handle, so the rename that follows is
/// ordered by NTFS metadata journaling rather than by an explicit directory
/// flush. See `README.md` "Windows 제약".
pub fn write_sync(path: &Path, bytes: &[u8]) -> Result<(), LakeError> {
    let mut file = File::create(path).map_err(|err| LakeError::io(path, err))?;
    file.write_all(bytes)
        .map_err(|err| LakeError::io(path, err))?;
    file.sync_all().map_err(|err| LakeError::io(path, err))?;
    Ok(())
}

/// Creates `path` with `create_new`, so exactly one caller can win, and writes
/// `bytes` into it.
pub fn create_new_sync(path: &Path, bytes: &[u8]) -> Result<(), LakeError> {
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(|err| LakeError::io(path, err))?;
    file.write_all(bytes)
        .map_err(|err| LakeError::io(path, err))?;
    file.sync_all().map_err(|err| LakeError::io(path, err))?;
    Ok(())
}

/// `std::fs::rename` replaces an existing destination file on both Windows and
/// unix; this wrapper only adds the path to the error.
pub fn rename(from: &Path, to: &Path) -> Result<(), LakeError> {
    fs::rename(from, to).map_err(|err| {
        LakeError::io(
            from,
            std::io::Error::new(
                err.kind(),
                format!("rename to {} failed: {err}", to.display()),
            ),
        )
    })
}

/// `create_dir_all` with the path attached to the error.
pub fn create_dir_all(path: &Path) -> Result<(), LakeError> {
    fs::create_dir_all(path).map_err(|err| LakeError::io(path, err))
}

/// `remove_dir_all` that treats "already gone" as done and every other failure
/// as an error.
pub fn remove_dir_all(path: &Path) -> Result<(), LakeError> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(LakeError::io(path, err)),
    }
}

/// `remove_file` with the same "already gone is done" rule.
pub fn remove_file(path: &Path) -> Result<(), LakeError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(LakeError::io(path, err)),
    }
}

/// Directory entries as `(name, is_dir)`, or an empty list when the directory
/// does not exist.
///
/// A name that is not valid UTF-8 is an error, not a lossy string: this crate
/// decides what to delete by comparing names, and a lossy conversion can make
/// two different entries compare equal.
pub fn list_dir(path: &Path) -> Result<Vec<(String, bool)>, LakeError> {
    let iter = match fs::read_dir(path) {
        Ok(iter) => iter,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(LakeError::io(path, err)),
    };
    let mut out = Vec::new();
    for entry in iter {
        let entry = entry.map_err(|err| LakeError::io(path, err))?;
        let file_type = entry
            .file_type()
            .map_err(|err| LakeError::io(&entry.path(), err))?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| LakeError::NonUtf8Name {
                path: path.display().to_string(),
            })?;
        out.push((name, file_type.is_dir()));
    }
    out.sort();
    Ok(out)
}

/// Streams `path` through sha256 in [`DIGEST_CHUNK_BYTES`] chunks and returns
/// `(hex digest, byte length)`. A whole-file `read` would put a day of M1 bars
/// in memory just to hash it.
///
/// `heartbeat` refreshes the lock every [`HEARTBEAT_BYTES`], so a multi-GiB
/// digest cannot make a live writer look abandoned. `None` is for callers that
/// hold no lock (the reader).
pub fn sha256_file(
    path: &Path,
    heartbeat: Option<&PartitionLock>,
) -> Result<(String, u64), LakeError> {
    let mut file = File::open(path).map_err(|err| LakeError::io(path, err))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; DIGEST_CHUNK_BYTES];
    let mut total: u64 = 0;
    let mut since_beat: u64 = 0;
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|err| LakeError::io(path, err))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        total += read as u64;
        since_beat += read as u64;
        if since_beat >= HEARTBEAT_BYTES {
            if let Some(lock) = heartbeat {
                lock.beat()?;
            }
            since_beat = 0;
        }
    }
    Ok((hex::encode(hasher.finalize()), total))
}

/// Streams a reader through sha256. Shared with the verifying reader, which
/// hashes and decodes from the same handle instead of opening the file twice.
pub fn sha256_reader<R: Read>(reader: &mut R) -> Result<(String, u64), std::io::Error> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; DIGEST_CHUNK_BYTES];
    let mut total: u64 = 0;
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        total += read as u64;
    }
    Ok((hex::encode(hasher.finalize()), total))
}

/// Nanoseconds since the unix epoch. A clock before the epoch is an error, not a
/// zero.
pub fn now_ns() -> Result<i64, LakeError> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| LakeError::SystemClock(err.to_string()))?;
    i64::try_from(elapsed.as_nanos())
        .map_err(|_| LakeError::SystemClock("nanoseconds since epoch exceed i64".to_string()))
}

/// Process-wide counter that makes two temp directories created in the same
/// clock tick distinct.
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Process-wide count of heartbeats written, so the liveness contract ("a beat
/// every row group and every [`HEARTBEAT_BYTES`]") is observable rather than
/// asserted in prose.
static BEAT_COUNT: AtomicU64 = AtomicU64::new(0);

/// Heartbeats this process has written since start.
pub fn beat_count() -> u64 {
    BEAT_COUNT.load(Ordering::Relaxed)
}

/// `<writer_id>-<pid>-<epoch_ns>-<counter>`: unique per host process, per tick
/// and per call without pulling in a uuid dependency.
pub fn temp_dir_name(writer_id: &str) -> Result<String, LakeError> {
    let ns = now_ns()?;
    let seq = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    Ok(format!("{writer_id}-{}-{ns}-{seq}", std::process::id()))
}

/// The single-writer lock on one partition.
///
/// `recover()` in particular assumes no writer is running: it deletes generation
/// directories that `CURRENT` cannot reach, and a writer that is three renames
/// into a commit owns exactly such a directory. The lock is what makes that
/// assumption true rather than hoped for.
///
/// **Liveness is proven by `heartbeat_ns`, not by age.** Committing a full
/// trading day can legitimately take minutes, so "this lock was taken a long
/// time ago" says nothing about whether its holder is alive — breaking it on age
/// alone deletes the generation directory a live writer is still filling. The
/// holder refreshes `heartbeat_ns` between long steps ([`PartitionLock::beat`])
/// and recovery only breaks a lock whose *heartbeat* has stopped.
///
/// The holder's `pid` is never a liveness signal on its own: std cannot open a
/// process handle, so this crate cannot read one. A process that can — the
/// collector, through `stock-process` — installs a probe
/// ([`crate::recover::install_liveness_probe`]), and the breaker then also
/// requires the recorded pid to be gone or reused before it breaks a silent
/// lock; a holder whose recorded process still runs is never broken. Without a
/// probe the heartbeat is the only signal.
///
/// Released on drop. A holder that dies without dropping leaves the file behind;
/// only [`crate::recover`] breaks it.
#[derive(Debug)]
pub struct PartitionLock {
    path: PathBuf,
    writer_id: String,
    pid: u32,
    acquired_at_ns: i64,
    fence: u64,
}

impl PartitionLock {
    /// Takes the lock, waiting up to `wait` for a live holder to finish.
    pub fn acquire(
        partition_dir: &Path,
        writer_id: &str,
        wait: Duration,
    ) -> Result<PartitionLock, LakeError> {
        Self::acquire_with(partition_dir, writer_id, wait, Self::try_acquire)
    }

    fn acquire_with(
        partition_dir: &Path,
        writer_id: &str,
        wait: Duration,
        mut try_acquire: impl FnMut(&Path, &str) -> Result<Option<PartitionLock>, LakeError>,
    ) -> Result<PartitionLock, LakeError> {
        create_dir_all(partition_dir)?;
        let path = partition_dir.join(LOCK_FILE);
        let deadline = Instant::now() + wait;
        loop {
            let transient_error = match try_acquire(&path, writer_id) {
                Ok(Some(lock)) => return Ok(lock),
                Ok(None) => None,
                // Native lock-name creation can briefly be refused during a Windows
                // handle handover. Retry only here, within the existing deadline;
                // never reinterpret an exhausted IO error as a stale lock to break.
                Err(err) if transient_lock_creation(&err) => Some(err),
                Err(err) => return Err(err),
            };
            if Instant::now() >= deadline {
                if let Some(err) = transient_error {
                    return Err(err);
                }
                return Err(LakeError::PartitionLocked {
                    partition: partition_dir.display().to_string(),
                    holder: Self::holder(partition_dir)?
                        .unwrap_or_else(|| "<lock disappeared>".to_string()),
                });
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn try_acquire(path: &Path, writer_id: &str) -> Result<Option<PartitionLock>, LakeError> {
        let now = now_ns()?;
        let pid = std::process::id();
        let fence = mint_fence(writer_id, pid, now);
        // The guard is constructed **only** after `create_new` wins. Building it
        // first would mean the losing branch drops a guard, and `Drop` deletes
        // the lock file — the other holder's.
        match create_new_sync(path, &lock_body(writer_id, pid, now, now, fence)?) {
            Ok(()) => Ok(Some(PartitionLock {
                path: path.to_path_buf(),
                writer_id: writer_id.to_string(),
                pid,
                acquired_at_ns: now,
                fence,
            })),
            Err(LakeError::Io { source, .. })
                if source.kind() == std::io::ErrorKind::AlreadyExists =>
            {
                Ok(None)
            }
            Err(err) => Err(err),
        }
    }

    /// This holder's fencing token.
    pub fn fence(&self) -> u64 {
        self.fence
    }

    /// Confirms this guard still owns the lock on disk.
    ///
    /// Everything a holder does to shared state goes through this first. Being
    /// broken by recovery is not something a process notices on its own: it was
    /// stopped, swapped out or merely slow, and when it resumes its in-memory
    /// guard still *looks* valid. Comparing the fence is the only way it can find
    /// out, and the answer has to arrive **before** the next rename, not after.
    pub fn verify(&self) -> Result<(), LakeError> {
        let found = Self::fence_of(&self.path)?;
        if found == Some(self.fence) {
            Ok(())
        } else {
            Err(LakeError::LockLost {
                expected: self.fence,
                found,
            })
        }
    }

    fn fence_of(path: &Path) -> Result<Option<u64>, LakeError> {
        let body = match fs::read_to_string(path) {
            Ok(body) => body,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(LakeError::io(path, err)),
        };
        let parsed: serde_json::Value = match serde_json::from_str(&body) {
            Ok(value) => value,
            Err(_) => return Ok(None),
        };
        Ok(parsed.get("fence").and_then(serde_json::Value::as_u64))
    }

    /// Refreshes the liveness stamp to `now_ns`.
    ///
    /// Fence-checked on both sides of the write: once before touching the
    /// staging file, and again immediately before the rename that publishes it.
    /// A holder broken between those two points must not overwrite the lock of
    /// the writer that replaced it.
    pub fn heartbeat(&self, now_ns: i64) -> Result<(), LakeError> {
        self.verify()?;
        let bytes = lock_body(
            &self.writer_id,
            self.pid,
            self.acquired_at_ns,
            now_ns,
            self.fence,
        )?;
        let staging = self.path.with_file_name(LOCK_TMP_FILE);
        write_sync(&staging, &bytes)?;
        if let Err(err) = self.verify() {
            remove_file(&staging)?;
            return Err(err);
        }
        rename(&staging, &self.path)?;
        BEAT_COUNT.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// Releases the lock, refusing if it is no longer ours.
    pub fn release(self) -> Result<(), LakeError> {
        self.verify()?;
        let path = self.path.clone();
        std::mem::forget(self);
        remove_file(&path)
    }

    /// Replaces a stale holder's lock with a fresh fence, invalidating the old
    /// one even if its owner never notices it was broken. Only recovery calls
    /// this.
    pub(crate) fn break_and_take(
        partition_dir: &Path,
        writer_id: &str,
    ) -> Result<PartitionLock, LakeError> {
        let path = partition_dir.join(LOCK_FILE);
        let now = now_ns()?;
        let pid = std::process::id();
        let fence = mint_fence(writer_id, pid, now);
        let staging = partition_dir.join(LOCK_TMP_FILE);
        write_sync(&staging, &lock_body(writer_id, pid, now, now, fence)?)?;
        rename(&staging, &path)?;
        Ok(PartitionLock {
            path,
            writer_id: writer_id.to_string(),
            pid,
            acquired_at_ns: now,
            fence,
        })
    }

    /// Refreshes the liveness stamp with the current clock.
    ///
    /// Called by the holder between long steps — after each Parquet file is
    /// written, after each digest, and around compaction's read/dedupe — so
    /// recovery can tell "still encoding" from "died mid encode".
    pub fn beat(&self) -> Result<(), LakeError> {
        self.heartbeat(now_ns()?)
    }

    /// Current lock body, if the partition is locked.
    pub fn holder(partition_dir: &Path) -> Result<Option<String>, LakeError> {
        let path = partition_dir.join(LOCK_FILE);
        match fs::read_to_string(&path) {
            Ok(body) => Ok(Some(body)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(LakeError::io(&path, err)),
        }
    }

    /// `heartbeat_ns` from the lock body, if it can be read.
    ///
    /// `Ok(None)` means "no usable liveness stamp": the lock is gone, or its body
    /// is mid-rewrite or unparsable. Callers must read that as **not stale** — a
    /// torn read of a heartbeat is not evidence that the writer died.
    pub fn heartbeat_ns(partition_dir: &Path) -> Result<Option<i64>, LakeError> {
        let Some(body) = Self::holder(partition_dir)? else {
            return Ok(None);
        };
        let parsed: serde_json::Value = match serde_json::from_str(&body) {
            Ok(value) => value,
            Err(_) => return Ok(None),
        };
        Ok(parsed
            .get("heartbeat_ns")
            .and_then(serde_json::Value::as_i64))
    }
}

fn transient_lock_creation(error: &LakeError) -> bool {
    cfg!(windows)
        && matches!(error, LakeError::Io { source, .. }
            if matches!(source.raw_os_error(), Some(5 | 32 | 33)))
}

/// Counter that keeps two fences minted in the same clock tick distinct.
static FENCE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// A fencing token: unique per acquisition and never zero, which is reserved for
/// "no fence on disk".
fn mint_fence(writer_id: &str, pid: u32, acquired_at_ns: i64) -> u64 {
    let seq = FENCE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let mut hasher = Sha256::new();
    hasher.update(writer_id.as_bytes());
    hasher.update(pid.to_le_bytes());
    hasher.update(acquired_at_ns.to_le_bytes());
    hasher.update(seq.to_le_bytes());
    let digest = hasher.finalize();
    let mut head = [0_u8; 8];
    head.copy_from_slice(&digest[..8]);
    u64::from_le_bytes(head) | 1
}

/// The `_lock` document. `acquired_at_ns` is diagnostics, `heartbeat_ns` is what
/// recovery judges liveness by, and `fence` is what every holder checks before it
/// changes anything.
fn lock_body(
    writer_id: &str,
    pid: u32,
    acquired_at_ns: i64,
    heartbeat_ns: i64,
    fence: u64,
) -> Result<Vec<u8>, LakeError> {
    let body = serde_json::json!({
        "writer_id": writer_id,
        "pid": pid,
        "acquired_at_ns": acquired_at_ns,
        "heartbeat_ns": heartbeat_ns,
        "fence": fence,
    });
    serde_json::to_vec(&body).map_err(|err| LakeError::InvalidArgument {
        field: "lock body".to_string(),
        reason: err.to_string(),
    })
}

impl Drop for PartitionLock {
    fn drop(&mut self) {
        // A holder that was broken and replaced must not delete its successor's
        // lock. Checking the fence here is what keeps a zombie's `drop` from
        // handing the partition to a third writer.
        match PartitionLock::fence_of(&self.path) {
            Ok(Some(fence)) if fence == self.fence => {
                if let Err(err) = fs::remove_file(&self.path)
                    && err.kind() != std::io::ErrorKind::NotFound
                {
                    eprintln!("failed to release {}: {err}", self.path.display());
                }
            }
            Ok(_) => eprintln!(
                "lock at {} is no longer fence {}; leaving it for its owner",
                self.path.display(),
                self.fence
            ),
            Err(err) => eprintln!(
                "could not read {} while releasing: {err}",
                self.path.display()
            ),
        }
    }
}

/// A single path component: no separators, no `..`, no shell-hostile characters.
/// Used for `dataset` and `writer_id`, both of which become directory names.
pub fn check_name(field: &str, value: &str) -> Result<(), LakeError> {
    if value.is_empty() {
        return Err(LakeError::InvalidArgument {
            field: field.to_string(),
            reason: "must not be empty".to_string(),
        });
    }
    let ok = value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '='));
    if !ok || value == "." || value == ".." {
        return Err(LakeError::InvalidArgument {
            field: field.to_string(),
            reason: format!("{value:?} is not a safe path component ([A-Za-z0-9._=-])"),
        });
    }
    Ok(())
}

/// A relative multi-segment path such as `market=KR/tf=M5/date=2026-09-20` or
/// `market=KR/tf=D1/period=2026-09`.
///
/// Refuses the names this crate owns (`_tmp`, `_manifests`, `_quarantine`,
/// `_lock`, `CURRENT`, `gen-*`) and a leading `lake` segment, which means the
/// caller passed a `stock_domain::lake` path instead of a partition — see
/// [`from_domain_partition`].
pub fn check_relative(field: &str, value: &str) -> Result<(), LakeError> {
    if value.is_empty() {
        return Err(LakeError::InvalidArgument {
            field: field.to_string(),
            reason: "must not be empty".to_string(),
        });
    }
    if value.contains('\\') {
        return Err(LakeError::InvalidArgument {
            field: field.to_string(),
            reason: "use '/' as the separator so the layout is identical on every OS".to_string(),
        });
    }
    for (index, segment) in value.split('/').enumerate() {
        check_name(field, segment)?;
        if RESERVED_SEGMENTS.contains(&segment) || parse_generation_dir(segment).is_some() {
            return Err(LakeError::InvalidArgument {
                field: field.to_string(),
                reason: format!("{segment:?} is a reserved layout name"),
            });
        }
        if index == 0 && segment == "lake" {
            return Err(LakeError::InvalidArgument {
                field: field.to_string(),
                reason: format!(
                    "{value:?} looks like a stock_domain::lake path; strip the lake root and \
                     dataset with layout::from_domain_partition"
                ),
            });
        }
    }
    Ok(())
}

impl PartitionLock {
    /// True when this lock guards `partition_dir`.
    pub fn guards(&self, partition_dir: &Path) -> bool {
        self.path == partition_dir.join(LOCK_FILE)
    }
}

#[cfg(all(test, windows))]
mod native_creation_tests {
    use super::*;

    struct OwnedTemp(PathBuf);
    impl OwnedTemp {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "stock-lake-lock-creation-{}-{}",
                std::process::id(),
                now_ns().unwrap()
            ));
            fs::create_dir_all(&root).unwrap();
            Self(root)
        }
    }
    impl Drop for OwnedTemp {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn transient_native_creation_refusal_can_still_acquire_a_real_fenced_lock() {
        let temp = OwnedTemp::new();
        for code in [5, 32, 33] {
            let dir = temp.0.join(code.to_string());
            let mut refuse_once = true;
            let guard = PartitionLock::acquire_with(
                &dir,
                "native-handover",
                Duration::from_secs(1),
                |path, writer| {
                    if std::mem::take(&mut refuse_once) {
                        return Err(LakeError::io(path, std::io::Error::from_raw_os_error(code)));
                    }
                    PartitionLock::try_acquire(path, writer)
                },
            )
            .unwrap();
            guard.verify().unwrap();
            assert!(guard.guards(&dir));
            assert!(matches!(
                PartitionLock::acquire(&dir, "other", Duration::ZERO),
                Err(LakeError::PartitionLocked { .. })
            ));
            drop(guard);
            assert!(!dir.join(LOCK_FILE).exists());
        }
    }

    #[test]
    fn exhausted_native_io_is_not_recovery_permission_and_keeps_the_existing_lock() {
        let temp = OwnedTemp::new();
        fs::write(temp.0.join(LOCK_FILE), b"existing owner evidence").unwrap();
        for code in [5, 32, 33, 6] {
            let error = PartitionLock::acquire_with(
                &temp.0,
                "refused",
                Duration::from_millis(15),
                |path, _| Err(LakeError::io(path, std::io::Error::from_raw_os_error(code))),
            )
            .unwrap_err();
            assert!(
                matches!(&error, LakeError::Io { source, .. } if source.raw_os_error() == Some(code))
            );
            assert_eq!(
                fs::read(temp.0.join(LOCK_FILE)).unwrap(),
                b"existing owner evidence"
            );
        }
    }
}
