//! The WAL keeper: checkpoints a service's file off the thread that writes, on
//! the integrity monitor's thread (FIX-1025 F6).
//!
//! 2026-10-25: `runtime.sqlite`'s WAL had grown to 30.8 GB beside an 8.35 GB
//! file. The writer's own autocheckpoint (PASSIVE, every 1000 pages, on the
//! commit that crosses it — inside `tick.commit`) copies frames only up to the
//! oldest reader's snapshot, and nothing ever shrinks the file: a WAL that
//! resets is reused from the start but keeps its size.
//!
//! The keeper owns one more connection to the same file, opened by
//! [`open_maintenance`]: read-write so it can checkpoint, and **nothing
//! else** — no writer lease (opening through `stock_domain::sqlite::open_with_wal*`
//! would claim the role again and bump the fencing token, so the real writer
//! could no longer write), no pragma, no statement but `wal_checkpoint`.
//!
//! It acts only on a WAL that has grown past [`TRUNCATE_ABOVE_BYTES`], which
//! the writer's autocheckpoint (~4 MB in steady state) never reaches, so a
//! healthy file sees no second checkpointer at all. Then:
//!
//! * `PASSIVE` — never waits on a reader or the writer; reports
//!   `(busy, log frames, checkpointed frames)`, which is the measurement of
//!   what pins the WAL;
//! * `TRUNCATE` only when that `PASSIVE` checkpointed every frame, with the
//!   connection's short busy timeout ([`MAINTENANCE_BUSY`]): it waits that long
//!   at most for readers to leave the WAL and gives up quietly (`busy = 1`).
//!   A truncated WAL is 0 bytes.
//!
//! Every checkpoint it runs is logged (`HOST_WAL_CHECKPOINT`).
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags};
use serde::Serialize;

/// How often the keeper reads the WAL's size.
pub(super) const CHECKPOINT_EVERY: Duration = Duration::from_secs(60);

/// A WAL at least this large is checkpointed by the keeper. 64 MiB is sixteen
/// times what the writer's autocheckpoint lets a healthy WAL reach.
pub(super) const TRUNCATE_ABOVE_BYTES: u64 = 64 * 1024 * 1024;

/// The maintenance connection's busy timeout: how long a `TRUNCATE` may wait
/// for readers, holding back the writer meanwhile.
pub(super) const MAINTENANCE_BUSY: Duration = Duration::from_millis(100);

/// Opens the keeper's connection: read-write (a checkpoint writes the main
/// file), never creating it, with a [`MAINTENANCE_BUSY`] busy timeout and
/// nothing else — no lease, no pragma, no schema statement.
pub(super) fn open_maintenance(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(MAINTENANCE_BUSY)?;
    Ok(conn)
}

/// `<db>-wal`.
pub(super) fn wal_path(db: &Path) -> PathBuf {
    let mut name = db.as_os_str().to_owned();
    name.push("-wal");
    PathBuf::from(name)
}

/// The WAL's size in bytes: `Some(0)` when there is no WAL file, `None` when
/// its size cannot be read.
pub(super) fn wal_bytes(db: &Path) -> Option<u64> {
    match std::fs::metadata(wal_path(db)) {
        Ok(meta) => Some(meta.len()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(0),
        Err(_) => None,
    }
}

/// One `wal_checkpoint` answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(super) struct Checkpoint {
    pub mode: &'static str,
    /// SQLite could not finish: a reader or the writer was in the way, or
    /// another checkpoint held the checkpoint lock.
    pub busy: bool,
    /// Frames in the WAL; `-1` when the file is not in WAL mode.
    pub log_frames: i64,
    /// Frames copied back into the database.
    pub checkpointed_frames: i64,
    pub ms: i64,
}

fn checkpoint(conn: &Connection, mode: &'static str) -> rusqlite::Result<Checkpoint> {
    let started = Instant::now();
    let (busy, log_frames, checkpointed_frames): (i64, i64, i64) =
        conn.query_row(&format!("PRAGMA wal_checkpoint({mode})"), [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?;
    Ok(Checkpoint {
        mode,
        busy: busy != 0,
        log_frames,
        checkpointed_frames,
        ms: i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX),
    })
}

/// What one keeper step did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(super) struct Kept {
    pub wal_bytes_before: Option<u64>,
    pub wal_bytes_after: Option<u64>,
    /// The checkpoints run, in order; empty when the WAL was below the
    /// threshold (or its size could not be read).
    pub checkpoints: Vec<Checkpoint>,
    /// The SQLite error that ended the step, if one did.
    pub error: Option<String>,
}

/// One keeper step on `db` through `conn` ([`open_maintenance`]): nothing
/// below `truncate_above` bytes; above it `PASSIVE`, then `TRUNCATE` only if
/// every frame was checkpointed.
pub(super) fn keep(conn: &Connection, db: &Path, truncate_above: u64) -> Kept {
    let before = wal_bytes(db);
    let mut kept = Kept {
        wal_bytes_before: before,
        wal_bytes_after: before,
        checkpoints: Vec::new(),
        error: None,
    };
    if before.is_none_or(|bytes| bytes < truncate_above) {
        return kept;
    }
    match checkpoint(conn, "PASSIVE") {
        Ok(passive) => {
            kept.checkpoints.push(passive);
            let caught_up = !passive.busy
                && passive.log_frames >= 0
                && passive.log_frames == passive.checkpointed_frames;
            if caught_up {
                match checkpoint(conn, "TRUNCATE") {
                    Ok(truncate) => kept.checkpoints.push(truncate),
                    Err(error) => kept.error = Some(error.to_string()),
                }
            }
        }
        Err(error) => kept.error = Some(error.to_string()),
    }
    kept.wal_bytes_after = wal_bytes(db);
    kept
}

#[cfg(test)]
mod tests {
    use super::{keep, open_maintenance, wal_bytes};

    struct Scratch(std::path::PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A WAL file with a few hundred frames written by a writer that stays
    /// open with the automatic checkpoint off, so the WAL keeps its frames.
    fn grown(tag: &str) -> (Scratch, std::path::PathBuf, rusqlite::Connection) {
        let dir = std::env::temp_dir().join(format!("wal-keeper-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        let db = dir.join("state.sqlite");
        let writer = rusqlite::Connection::open(&db).expect("writer");
        writer
            .execute_batch(
                "PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0;
                 CREATE TABLE t (k INTEGER PRIMARY KEY, v BLOB);",
            )
            .expect("schema");
        for k in 0..200 {
            writer
                .execute(
                    "INSERT INTO t (k, v) VALUES (?1, zeroblob(4096))",
                    rusqlite::params![k],
                )
                .expect("row");
        }
        (Scratch(dir), db, writer)
    }

    /// Below the threshold the keeper does nothing at all.
    #[test]
    fn a_small_wal_is_left_to_the_writer() {
        let (_scratch, db, _writer) = grown("small");
        let conn = open_maintenance(&db).expect("maintenance");
        let kept = keep(&conn, &db, u64::MAX);
        assert!(kept.checkpoints.is_empty(), "{kept:?}");
        assert!(kept.wal_bytes_before.is_some_and(|bytes| bytes > 0));
    }

    /// A reader holding an old snapshot: `PASSIVE` cannot checkpoint every
    /// frame, so no `TRUNCATE` is tried. Once the reader leaves, the next step
    /// checkpoints everything and truncates the WAL to 0 bytes.
    #[test]
    fn a_pinned_wal_is_measured_and_a_free_one_truncated() {
        let (_scratch, db, writer) = grown("pinned");
        let reader = rusqlite::Connection::open(&db).expect("reader");
        reader.execute_batch("BEGIN").expect("begin");
        let _: i64 = reader
            .query_row("SELECT count(*) FROM t", [], |row| row.get(0))
            .expect("snapshot");
        // The reader's snapshot ends here; these frames are newer than it.
        for k in 200..260 {
            writer
                .execute(
                    "INSERT INTO t (k, v) VALUES (?1, zeroblob(4096))",
                    rusqlite::params![k],
                )
                .expect("row");
        }

        let conn = open_maintenance(&db).expect("maintenance");
        let pinned = keep(&conn, &db, 1);
        assert_eq!(pinned.checkpoints.len(), 1, "{pinned:?}");
        let passive = pinned.checkpoints[0];
        assert_eq!(passive.mode, "PASSIVE");
        assert!(
            passive.log_frames > passive.checkpointed_frames,
            "the reader pins the newest frames: {passive:?}"
        );
        assert!(pinned.wal_bytes_after.is_some_and(|bytes| bytes > 0));

        reader.execute_batch("COMMIT").expect("end the snapshot");
        let free = keep(&conn, &db, 1);
        let modes: Vec<_> = free.checkpoints.iter().map(|c| c.mode).collect();
        assert_eq!(modes, ["PASSIVE", "TRUNCATE"], "{free:?}");
        assert!(!free.checkpoints[1].busy, "{free:?}");
        assert_eq!(free.wal_bytes_after, Some(0), "{free:?}");
        assert_eq!(wal_bytes(&db), Some(0));

        // The writer keeps writing after the truncation.
        writer
            .execute("INSERT INTO t (k, v) VALUES (999, x'00')", [])
            .expect("the writer is unaffected");
    }
}
