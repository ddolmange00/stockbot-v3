//! The closed candidates a runtime read states ([`closed_candidates`]): the timeline's newest
//! closes and the closes counted by instrument and reason.
//!
//! No index leads to a closed row of `candidate_record` (the one partial index holds the open
//! ones), so the two reads that stated them — `state = 'CLOSED' AND ended_at_ns >= ? ORDER BY
//! ended_at_ns DESC, candidate_id LIMIT ROW_CAP` and `state = 'CLOSED' GROUP BY instrument_id,
//! terminal_reason` — were each a scan of the whole table, every closed row of it, the documents
//! of every close in the window carried through the first one's sort; every importer tick that
//! read the runner's stores read them (2026-11-03: 45,683 rows, most closed; the tick's
//! `runtime_read` part p50 0.53 s over 11-01..11-03).
//!
//! **What the store promises.** `lifecycle.sql`: a row is never deleted
//! (`candidate_record_no_delete`), a closed row never changes again
//! (`candidate_record_closed_is_final`) and no row goes back to an open state
//! (`candidate_record_history_is_kept`). So the closed rows only grow, each as it was written, and
//! a new row takes a rowid above every one before it (SQLite's rule while no row is deleted).
//!
//! **What is kept.** Per database file, what the last read of it saw: its schema cookie, its last
//! rowid and the candidate there, the open rows' rowids (off the open index), every closed row's
//! key columns (counts and order — not its document) and the documents of the window's rows. A read
//! takes the closes since: the rows above the last rowid that are closed, and the rows open then
//! and not now, each by its rowid. It reads the whole table again when what it sees does not
//! follow what was kept — another schema cookie (a migration, a `VACUUM`, which renumbers rowids),
//! the last row gone or another candidate, fewer rows, a row open now that was kept closed (an
//! older snapshot than the kept one), or the counts not adding up to the table's (a row gone) —
//! and when no file is named (in memory).
//!
//! **Who reads it.** The runtime reads ([`closed_candidates`] — the importer tick's and a
//! request's) share one kept state per file, one reader at a time: each holds that file's lock
//! while it advances the state (a few rows by their rowid), so a second reader waits those
//! milliseconds and takes the state as the first left it. A reader whose snapshot is older than
//! the kept one reads whole, for itself: the kept state never goes back to an older snapshot.
//! Until 2026-11-04 the state was taken out while one read, and a reader that found none read the
//! whole table — every read beside another one a scan of every closed row. A reader whose reads
//! come one after another keeps its own ([`Closes`]: the alert feed's per market; the lists'
//! closes of the day per market, [`closed_since`]), so it never meets the tick's snapshots — a
//! lists read begins its transaction hundreds of milliseconds before it asks, and the tick moves
//! the shared state every second.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use rusqlite::{Connection, OptionalExtension};

use super::{Candidate, Defect, ROW_CAP, Sql};
use stock_strategy::lifecycle::CandidateRecordWire;

/// The closed candidates a runtime read states ([`closed_candidates`]).
#[derive(Debug, Default)]
pub(crate) struct ClosedCandidates {
    /// Closed at or after the window's start, `ended_at_ns` newest first then the id, at most
    /// [`ROW_CAP`] (a row that does not decode is a defect, as `candidate_rows` says it).
    pub(crate) recent: Vec<Candidate>,
    /// `(instrument, terminal reason, count)` of every closed candidate, by instrument then reason.
    pub(crate) counts: Vec<(String, String, i64)>,
}

/// One closed row's key columns: `(rowid, instrument, terminal reason, ended_at_ns, id)`.
type ClosedRow = (i64, String, String, i64, String);

/// A closed row's document as its owner reads it, or the defect's reason.
type Document = Result<Candidate, String>;

/// What the last read of one database file saw (module doc, "What is kept").
#[derive(Debug, Default)]
struct Kept {
    /// `PRAGMA schema_version`.
    schema: i64,
    /// The last rowid and the candidate there (`(0, "")` = no row).
    last: (i64, String),
    /// The open rows' rowids.
    open: HashSet<i64>,
    /// The closed rows' rowids.
    closed: HashSet<i64>,
    /// Closes by instrument, then by terminal reason.
    counts: BTreeMap<String, BTreeMap<String, i64>>,
    /// Every close, `ended_at_ns` newest first then the id — and its rowid (never the tie-break:
    /// ids are unique).
    order: BTreeSet<(Reverse<i64>, String, i64)>,
    /// The documents of the last window's rows, by id.
    documents: HashMap<String, Document>,
}

/// One file's kept read, locked while a reader advances it (module doc, "Who reads it").
type Slot = Arc<Mutex<Option<Kept>>>;

/// The kept reads, by database file (module doc); the map's lock is held only to find a file's.
static KEPT: LazyLock<Mutex<HashMap<String, Slot>>> = LazyLock::new(Mutex::default);

/// The kept read of `file` (an empty one the first time).
fn slot(file: &str) -> Slot {
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    Arc::clone(kept.entry(file.to_string()).or_default())
}

/// A reader's own kept closes (module doc, "Who reads it"): the alert feed's, per market — its
/// reads of a store come one after another, each on a newer snapshot.
#[derive(Debug, Default)]
pub(crate) struct Closes(Option<Kept>);

impl Closes {
    /// The rowids of `candidate_record`'s closed rows at `conn`'s snapshot that closed at or after
    /// `from` — the rows of `state = 'CLOSED' AND ended_at_ns >= from`, which no index serves (a
    /// scan of the table) — off what this reader kept and the closes since, or the whole table;
    /// `ended_at_ns` newest first, then the id.
    pub(crate) fn from(&mut self, conn: &Connection, from: i64) -> Sql<Vec<i64>> {
        let seen = Seen::read(conn)?;
        if self.0.as_ref().is_some_and(|kept| kept.ahead_of(&seen)) {
            return Ok(Kept::read(conn, seen)?.from(from));
        }
        Ok(bring(&mut self.0, conn, seen)?.from(from))
    }

    /// How many closed rows are kept (the census).
    pub(crate) fn count(&self) -> usize {
        self.0.as_ref().map_or(0, |kept| kept.closed.len())
    }
}

/// What a read sees before it takes the closes: the schema cookie, the last row, the open rows
/// and how many rows there are.
struct Seen {
    schema: i64,
    last: (i64, String),
    open: HashSet<i64>,
    rows: i64,
}

/// The last row (off the table's rowid order, read from its end).
const LAST_ROW: &str =
    "SELECT rowid, candidate_id FROM candidate_record ORDER BY rowid DESC LIMIT 1";
/// The open rows' rowids (off the open rows' index, `super::OPEN_ROWS`).
const OPEN_ROWIDS: &str = "SELECT rowid FROM candidate_record WHERE state <> 'CLOSED'";
/// How many rows (off the smallest whole index, the key's).
const ROW_COUNT: &str = "SELECT count(*) FROM candidate_record";
/// The rows written since a rowid that are closed (off the rowid).
const CLOSED_SINCE: &str = "WHERE rowid > ?1 AND state = 'CLOSED'";
/// One row by rowid, if closed.
const CLOSED_AT: &str = "WHERE rowid = ?1 AND state = 'CLOSED'";

impl Seen {
    fn read(conn: &Connection) -> Sql<Seen> {
        let schema = conn.query_row("PRAGMA schema_version", [], |r| r.get(0))?;
        let last = conn
            .query_row(LAST_ROW, [], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?
            .unwrap_or((0, String::new()));
        let mut stmt = conn.prepare(OPEN_ROWIDS)?;
        let open = stmt
            .query_map([], |r| r.get(0))?
            .collect::<Sql<HashSet<i64>>>()?;
        let rows = conn.query_row(ROW_COUNT, [], |r| r.get(0))?;
        Ok(Seen {
            schema,
            last,
            open,
            rows,
        })
    }
}

impl Kept {
    /// Every closed row, read whole, over what `seen` saw.
    fn read(conn: &Connection, seen: Seen) -> Sql<Kept> {
        let mut kept = Kept {
            schema: seen.schema,
            last: seen.last,
            open: seen.open,
            ..Kept::default()
        };
        for row in closed_rows(conn, "WHERE state = 'CLOSED'", None)? {
            kept.add(row);
        }
        Ok(kept)
    }

    /// The rowids of the closes at or after `from`, `ended_at_ns` newest first then the id.
    fn from(&self, from: i64) -> Vec<i64> {
        self.order
            .iter()
            .take_while(|(Reverse(ended), _, _)| *ended >= from)
            .map(|(_, _, rowid)| *rowid)
            .collect()
    }

    /// Whether what was kept is of a newer snapshot than `seen` (a row written or closed since
    /// it) — the same store, read by a transaction that began before the kept read's.
    fn ahead_of(&self, seen: &Seen) -> bool {
        seen.schema == self.schema
            && (seen.last.0 < self.last.0
                || seen.open.iter().any(|rowid| self.closed.contains(rowid)))
    }

    fn add(&mut self, (rowid, instrument, reason, ended, id): ClosedRow) {
        if !self.closed.insert(rowid) {
            return;
        }
        count_close(&mut self.counts, &instrument, &reason);
        self.order.insert((Reverse(ended), id, rowid));
    }

    /// Takes the closes since the kept read over what `seen` saw; `false` = what it sees does not
    /// follow what was kept (module doc), and nothing kept is to be trusted.
    fn advance(&mut self, conn: &Connection, seen: &Seen) -> Sql<bool> {
        if seen.schema != self.schema
            || seen.last.0 < self.last.0
            || seen.open.iter().any(|rowid| self.closed.contains(rowid))
        {
            return Ok(false);
        }
        if self.last.0 > 0 {
            let there: Option<String> = conn
                .query_row(
                    "SELECT candidate_id FROM candidate_record WHERE rowid = ?1",
                    [self.last.0],
                    |r| r.get(0),
                )
                .optional()?;
            if there.as_deref() != Some(self.last.1.as_str()) {
                return Ok(false);
            }
        }
        // Rows written since and closed already.
        for row in closed_rows(conn, CLOSED_SINCE, Some(self.last.0))? {
            self.add(row);
        }
        // Rows open then and not now: closed since.
        let mut closed_since: Vec<i64> = self.open.difference(&seen.open).copied().collect();
        closed_since.sort_unstable();
        for rowid in closed_since {
            let mut rows = closed_rows(conn, CLOSED_AT, Some(rowid))?;
            let Some(row) = rows.pop() else {
                return Ok(false);
            };
            self.add(row);
        }
        self.open.clone_from(&seen.open);
        self.last.clone_from(&seen.last);
        Ok(i64::try_from(self.closed.len() + self.open.len()).ok() == Some(seen.rows))
    }

    /// The window's closes, `ended_at_ns` newest first then the id, at most [`ROW_CAP`], read
    /// whole off `conn` once each (a closed row's document never changes); the defects as
    /// `candidate_rows` says them.
    fn window(
        &mut self,
        conn: &Connection,
        since: i64,
        defects: &mut Vec<Defect>,
    ) -> Sql<Vec<Candidate>> {
        let ids: Vec<&String> = self
            .order
            .iter()
            .take_while(|(Reverse(ended), _, _)| *ended >= since)
            .take(ROW_CAP)
            .map(|(_, id, _)| id)
            .collect();
        let mut documents = HashMap::with_capacity(ids.len());
        let mut stmt = conn.prepare(
            "SELECT instrument_id, record_json FROM candidate_record WHERE candidate_id = ?1",
        )?;
        let mut recent = Vec::with_capacity(ids.len());
        for id in ids {
            let document = match self.documents.remove(id) {
                Some(document) => document,
                None => {
                    let Some((instrument_id, json)) = stmt
                        .query_row([id], |r| {
                            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                        })
                        .optional()?
                    else {
                        // `candidate_record_no_delete` keeps every row; one gone is said, not dropped.
                        defects.push(Defect {
                            table: "candidate_record",
                            key: id.clone(),
                            reason: "보관한 종료 후보 행이 저장소에 없음".to_string(),
                        });
                        continue;
                    };
                    serde_json::from_str::<CandidateRecordWire>(&json)
                        .map(|record| Candidate {
                            instrument_id,
                            record,
                        })
                        .map_err(|error| format!("CandidateRecordWire 로 읽을 수 없음 — {error}"))
                }
            };
            match &document {
                Ok(candidate) => recent.push(candidate.clone()),
                Err(reason) => defects.push(Defect {
                    table: "candidate_record",
                    key: id.clone(),
                    reason: reason.clone(),
                }),
            }
            documents.insert(id.clone(), document);
        }
        self.documents = documents;
        Ok(recent)
    }

    fn counts(&self) -> Vec<(String, String, i64)> {
        self.counts
            .iter()
            .flat_map(|(instrument, by_reason)| {
                by_reason
                    .iter()
                    .map(move |(reason, count)| (instrument.clone(), reason.clone(), *count))
            })
            .collect()
    }
}

/// The key columns of the closed rows `filter` selects (its one argument `rowid`, if any).
fn closed_rows(conn: &Connection, filter: &str, rowid: Option<i64>) -> Sql<Vec<ClosedRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT rowid, instrument_id, terminal_reason, ended_at_ns, candidate_id FROM candidate_record {filter}"
    ))?;
    let map = |r: &rusqlite::Row<'_>| -> Sql<ClosedRow> {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
    };
    match rowid {
        Some(rowid) => stmt.query_map([rowid], map)?.collect(),
        None => stmt.query_map([], map)?.collect(),
    }
}

/// One more close of `instrument` for `reason` (the keys copied only when first seen).
fn count_close(
    counts: &mut BTreeMap<String, BTreeMap<String, i64>>,
    instrument: &str,
    reason: &str,
) {
    if let Some(by_reason) = counts.get_mut(instrument) {
        if let Some(count) = by_reason.get_mut(reason) {
            *count += 1;
            return;
        }
        by_reason.insert(reason.to_string(), 1);
        return;
    }
    counts.insert(
        instrument.to_string(),
        BTreeMap::from([(reason.to_string(), 1)]),
    );
}

/// The closed candidates of `candidate_record` at `conn`'s snapshot (module doc): the newest
/// closes from `since` on and the closes counted, as the two whole-table reads stated them — off
/// what the last read of the same file kept and the closes since, or the whole table.
pub(crate) fn closed_candidates(
    conn: &Connection,
    since: i64,
    defects: &mut Vec<Defect>,
) -> Sql<ClosedCandidates> {
    with_kept(conn, |kept, conn| {
        let recent = kept.window(conn, since, defects)?;
        Ok(ClosedCandidates {
            recent,
            counts: kept.counts(),
        })
    })
}

/// The rowids of `candidate_record`'s closed rows at `conn`'s snapshot that closed at or after
/// `from` — `state = 'CLOSED' AND ended_at_ns >= from`, which no index serves — off the closes
/// `reader` keeps of the file ([`Closes`], one per file and reader; the whole table when no file
/// is named); `ended_at_ns` newest first, then the id.
pub(crate) fn closed_since(conn: &Connection, reader: &str, from: i64) -> Sql<Vec<i64>> {
    let file = conn
        .path()
        .filter(|path| !path.is_empty())
        .map(str::to_string);
    let Some(file) = file else {
        return Closes::default().from(conn, from);
    };
    let slot = {
        let mut readers = READERS.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(readers.entry((file, reader.to_string())).or_default())
    };
    let mut closes = slot.lock().unwrap_or_else(PoisonError::into_inner);
    closes.from(conn, from)
}

/// The kept closes of [`closed_since`], by database file and reader.
type Readers = HashMap<(String, String), Arc<Mutex<Closes>>>;

static READERS: LazyLock<Mutex<Readers>> = LazyLock::new(Mutex::default);

/// `held` (a kept read, or none) brought to the snapshot `seen` of `conn` (module doc): advanced
/// by the closes since, or the whole table read when what it sees does not follow what was kept
/// or nothing was.
fn bring<'k>(held: &'k mut Option<Kept>, conn: &Connection, seen: Seen) -> Sql<&'k mut Kept> {
    let advanced = match held.take() {
        Some(mut kept) => kept.advance(conn, &seen)?.then_some(kept),
        None => None,
    };
    Ok(match advanced {
        Some(kept) => held.insert(kept),
        None => held.insert(Kept::read(conn, seen)?),
    })
}

/// `read` over the closed rows as `conn`'s snapshot holds them (module doc): the file's kept
/// state brought to it ([`bring`]) — the file's lock held throughout, so another reader of the
/// file waits for it instead of reading the table whole; a snapshot older than the kept state, or
/// no file named, reads the whole table for itself (nothing kept goes back).
fn with_kept<T>(conn: &Connection, read: impl FnOnce(&mut Kept, &Connection) -> Sql<T>) -> Sql<T> {
    let file = conn
        .path()
        .filter(|path| !path.is_empty())
        .map(str::to_string);
    let Some(file) = file else {
        let mut whole = Kept::read(conn, Seen::read(conn)?)?;
        return read(&mut whole, conn);
    };
    let slot = slot(&file);
    let mut held = slot.lock().unwrap_or_else(PoisonError::into_inner);
    let seen = Seen::read(conn)?;
    if held.as_ref().is_some_and(|kept| kept.ahead_of(&seen)) {
        let mut whole = Kept::read(conn, seen)?;
        return read(&mut whole, conn);
    }
    read(bring(&mut held, conn, seen)?, conn)
}

/// [`closed_candidates`] read whole, nothing kept used or kept (the tests' reference).
#[cfg(test)]
pub(crate) fn closed_candidates_whole(
    conn: &Connection,
    since: i64,
    defects: &mut Vec<Defect>,
) -> Sql<ClosedCandidates> {
    let mut kept = Kept::read(conn, Seen::read(conn)?)?;
    let recent = kept.window(conn, since, defects)?;
    Ok(ClosedCandidates {
        recent,
        counts: kept.counts(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_domain::sqlite::{self, LeasePolicy, WriterId};

    /// What a kept read reads every time is read off an index or the rowid, never a scan of the
    /// table's rows (most of them closed, each with its document): the plans SQLite makes for the
    /// runtime's own schema (no statistics, as the runner's store has none).
    #[test]
    fn a_kept_read_reads_no_row_it_does_not_need() {
        let dir = std::env::temp_dir().join(format!("host-closed-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(super::super::RUNTIME_DB);
        sqlite::open_with_wal_at(
            &path,
            WriterId::StockRuntime,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
            sqlite::durability_for(WriterId::StockRuntime),
            1_792_108_800_000_000_000,
            LeasePolicy::DEFAULT,
        )
        .and_then(|mut db| db.release_lease())
        .unwrap();
        let conn = Connection::open(&path).unwrap();
        let plan = |sql: &str| -> String {
            let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            let args = vec![1_i64; stmt.parameter_count()];
            let steps: Vec<String> = stmt
                .query_map(rusqlite::params_from_iter(args), |r| r.get::<_, String>(3))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            steps.join(" | ")
        };
        let columns = "SELECT rowid, instrument_id, terminal_reason, ended_at_ns, candidate_id \
                       FROM candidate_record";
        for (sql, wanted) in [
            (OPEN_ROWIDS.to_string(), "ix_candidate_record_open_identity"),
            (ROW_COUNT.to_string(), "COVERING INDEX"),
            (
                format!("{columns} {CLOSED_SINCE}"),
                "INTEGER PRIMARY KEY (rowid>?)",
            ),
            (
                format!("{columns} {CLOSED_AT}"),
                "INTEGER PRIMARY KEY (rowid=?)",
            ),
            (
                "SELECT instrument_id, record_json FROM candidate_record WHERE candidate_id = ?1"
                    .to_string(),
                "(candidate_id=?)",
            ),
        ] {
            let plan = plan(&sql);
            assert!(plan.contains(wanted), "{sql}: {plan}");
        }
        // The last row: the table read from its end, no sort.
        let last = plan(LAST_ROW);
        assert!(!last.contains("TEMP B-TREE"), "{last}");
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
