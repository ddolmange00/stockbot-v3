//! `stock-broker-view recompute-capital` — the stored `capital_snapshot.v1`
//! samples restated as `capital_snapshot.v2`
//! ([`ledger::restate_capital_sample`]).
//!
//! v1 counted the holdings as Toss's KRW overview, which on the live account
//! is the KRW holdings alone, so its KRW curve left the US holdings out
//! (`docs/research/2026-10-11-paper-keyday-runbook.md` §7). Approved by PM
//! 97 (2026-10-11): the derived values recomputed from `snapshot_history`,
//! the snapshots as they are. A sample whose snapshot is not kept (the days
//! before the Rust service, 2026-09-28) stays v1 and is listed.
//!
//! The dry run (the default) opens the store read-only and writes nothing;
//! `--apply` writes the restated rows in one transaction (an identical row is
//! left alone, so a second run writes nothing). The service writes only
//! today's row: run this after the v2 build is installed and the service
//! restarted — before that, today's row goes back to v1 at its next cycle
//! and a second apply restates it again.
//!
//! The report names days, statuses and fields only — no amount.

use std::path::Path;

use rusqlite::{Connection, TransactionBehavior};
use serde::Serialize;
use serde_json::Value;

use crate::ledger::{self, Restatement};
use crate::store::{self, Reader, Store, StoreError};

/// One run's account of every stored sample.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Report {
    /// `DRY_RUN` (nothing written) or `APPLIED`.
    pub mode: &'static str,
    /// The store.
    pub store: String,
    /// Samples read.
    pub samples: usize,
    /// Days restated (to restate, on a dry run), status before and after.
    pub restated: Vec<RestatedDay>,
    /// Days already `capital_snapshot.v2`.
    pub current: Vec<String>,
    /// Days whose snapshot is not in `snapshot_history`: kept as v1.
    pub no_snapshot: Vec<String>,
    /// Days whose stored snapshot fails the snapshot contract: kept.
    pub snapshot_unreadable: Vec<String>,
    /// Days whose own figures did not come back: kept, with the fields.
    pub inputs_disagree: Vec<Disagreement>,
}

impl Report {
    /// Every v1 sample that has its snapshot was (or would be) restated.
    pub fn complete(&self) -> bool {
        self.snapshot_unreadable.is_empty() && self.inputs_disagree.is_empty()
    }
}

/// A restated day.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RestatedDay {
    /// The KST day.
    pub kst_date: String,
    /// v1's `status`.
    pub status_before: Option<String>,
    /// v2's `status`.
    pub status_after: Option<String>,
}

/// A day kept because its figures did not come back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Disagreement {
    /// The KST day.
    pub kst_date: String,
    /// The fields that differ.
    pub fields: Vec<&'static str>,
}

fn status_of(doc: &Value) -> Option<String> {
    doc.get("status")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// Reads every sample and its snapshot inside the caller's transaction and
/// decides each; the rows to write, `(kst_date, document)`.
fn plan(
    conn: &Connection,
    at_utc: &str,
    report: &mut Report,
) -> Result<Vec<(String, Value)>, StoreError> {
    let rows = store::capital_rows(conn)?;
    report.samples = rows.len();
    let mut writes = Vec::new();
    for (day, sample) in rows {
        let history = match sample.get("snapshot_id").and_then(Value::as_str) {
            Some(snapshot_id) => store::history_doc(conn, snapshot_id)?,
            None => None,
        };
        match ledger::restate_capital_sample(&sample, history.as_ref(), at_utc) {
            Restatement::Restated(doc) => {
                report.restated.push(RestatedDay {
                    kst_date: day.clone(),
                    status_before: status_of(&sample),
                    status_after: status_of(&doc),
                });
                writes.push((day, doc));
            }
            Restatement::Current => report.current.push(day),
            Restatement::NoSnapshot => report.no_snapshot.push(day),
            Restatement::SnapshotUnreadable => report.snapshot_unreadable.push(day),
            Restatement::InputsDisagree(fields) => report.inputs_disagree.push(Disagreement {
                kst_date: day,
                fields,
            }),
        }
    }
    Ok(writes)
}

/// What an apply would do — the store opened read-only, nothing written.
///
/// # Errors
///
/// No store at `db`, SQLite, or a stored document that is not JSON.
pub fn dry_run(db: &Path, at_utc: &str) -> Result<Report, StoreError> {
    let Some(mut reader) = Reader::open(db)? else {
        return Err(StoreError::Io(format!("{}: no store", db.display())));
    };
    let mut report = Report {
        mode: "DRY_RUN",
        store: db.display().to_string(),
        ..Report::default()
    };
    reader.within(|conn| plan(conn, at_utc, &mut report))?;
    Ok(report)
}

/// Restates every v1 sample that has its snapshot, in one write transaction
/// (`BEGIN IMMEDIATE`: the service's own write waits for it).
///
/// # Errors
///
/// No store at `db` (one is never created here), a file of another schema
/// (checked on a read-only handle before the writer opens — the writer's DDL
/// would otherwise create this store's tables in it), SQLite, or a stored
/// document that is not JSON; nothing is written then.
pub fn apply(db: &Path, at_utc: &str, now_us: i64) -> Result<Report, StoreError> {
    if Reader::open(db)?.is_none() {
        return Err(StoreError::Io(format!("{}: no store", db.display())));
    }
    let mut store = Store::open(db)?;
    let mut report = Report {
        mode: "APPLIED",
        store: db.display().to_string(),
        ..Report::default()
    };
    let tx = store
        .connection()
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    let writes = plan(&tx, at_utc, &mut report)?;
    for (day, doc) in &writes {
        store::put_keyed(&tx, "capital_samples", "kst_date", day, doc, now_us)?;
    }
    tx.commit()?;
    Ok(report)
}
