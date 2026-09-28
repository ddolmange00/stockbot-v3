//! `stock-broker-view migrate`: the Python producer's JSON files → a new
//! store, read back and compared.
//!
//! Every source file is read (never written, moved or deleted). A file is
//! *accepted* when the legacy reader of that table would have used it — the
//! same filters the readers apply (an order row has an `order_id`, a review a
//! `position_id`, a sample a `kst_date`, a flow row is a `capital_flow.v1`
//! object) — and *skipped* otherwise, with its name and why. Accepted rows go
//! into a store that must not exist yet, in one transaction. Then every table
//! is read back and each row's canonical JSON hash is compared with its
//! source's: the report carries per table the count of files seen, accepted,
//! skipped and stored, and the two digests (SHA-256 over the sorted
//! `key\thash` lines) — equal digests mean every accepted document arrived
//! unchanged.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rusqlite::params;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::py::canonical_json;
use crate::store::{self, Store, StoreError};

/// One table's result.
#[derive(Clone, Debug, Default, Serialize)]
pub struct TableReport {
    /// The legacy location.
    pub source: String,
    /// Files (or lines) seen.
    pub seen: usize,
    /// Accepted.
    pub accepted: usize,
    /// Stored (read back).
    pub stored: usize,
    /// Skipped: `name: why`.
    pub skipped: Vec<String>,
    /// Digest over the accepted source documents.
    pub source_digest: String,
    /// Digest over the stored documents.
    pub store_digest: String,
    /// `source_digest == store_digest && accepted == stored`.
    pub equal: bool,
}

/// The whole migration.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    /// The new store.
    pub store: String,
    /// Per table.
    pub tables: BTreeMap<String, TableReport>,
    /// Every table equal.
    pub equal: bool,
}

fn hash(value: &Value) -> String {
    hex::encode(Sha256::digest(canonical_json(value).as_bytes()))
}

fn digest(lines: &mut [String]) -> String {
    lines.sort();
    let mut hasher = Sha256::new();
    for line in lines.iter() {
        hasher.update(line.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

fn mtime_us(path: &Path) -> i64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX))
}

fn json_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    files
}

fn read_json(path: &Path) -> Result<Value, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| format!("not JSON ({e})"))
}

fn name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A keyed document table: `(key, doc, mtime)` rows from `dir`, accepted when
/// `key_of` names a key.
fn keyed_files(
    dir: &Path,
    key_of: impl Fn(&Value) -> Option<String>,
    report: &mut TableReport,
) -> Vec<(String, Value, i64)> {
    let mut rows = Vec::new();
    for path in json_files(dir) {
        report.seen += 1;
        match read_json(&path) {
            Ok(doc) => match key_of(&doc) {
                Some(key) => rows.push((key, doc, mtime_us(&path))),
                None => report
                    .skipped
                    .push(format!("{}: not a row of this table", name(&path))),
            },
            Err(why) => report.skipped.push(format!("{}: {why}", name(&path))),
        }
    }
    report.accepted = rows.len();
    rows
}

fn string_key(field: &'static str) -> impl Fn(&Value) -> Option<String> {
    move |doc| {
        doc.as_object()?;
        doc.get(field)?.as_str().map(str::to_string)
    }
}

/// `dated_log_partition_paths(learning, "capital_flows")`: legacy first, then
/// the dated partitions in name order.
fn flow_partitions(learning: &Path) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    let legacy = learning.join("capital_flows.jsonl");
    if legacy.is_file() {
        out.push((legacy, String::new()));
    }
    let mut dated: Vec<(PathBuf, String)> = std::fs::read_dir(learning)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter_map(|e| {
                    let file = e.file_name().to_string_lossy().into_owned();
                    let day = file
                        .strip_prefix("capital_flows-")?
                        .strip_suffix(".jsonl")?
                        .to_string();
                    e.path().is_file().then(|| (e.path(), day))
                })
                .collect()
        })
        .unwrap_or_default();
    dated.sort();
    out.extend(dated);
    out
}

/// Runs the migration from the files below `repo_root` into `target`, which
/// must not exist.
///
/// # Errors
///
/// The target exists, or the store refused a write. (A source file that
/// cannot be read is a skipped row in the report, not an error.)
pub fn migrate(repo_root: &Path, target: &Path) -> Result<Report, StoreError> {
    if target.exists() {
        return Err(StoreError::Io(format!(
            "{} exists — migrate writes a new store only",
            target.display()
        )));
    }
    let data = repo_root.join("data");
    let mut store = Store::open(target)?;
    let mut report = Report {
        store: target.display().to_string(),
        ..Report::default()
    };
    let mut expected: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();

    // Snapshot.
    let snapshot_path = data.join("state/external_broker_snapshot.json");
    let mut snap = TableReport {
        source: "data/state/external_broker_snapshot.json".into(),
        ..TableReport::default()
    };
    let snapshot = if snapshot_path.is_file() {
        snap.seen = 1;
        match read_json(&snapshot_path) {
            Ok(doc) if doc.get("snapshot_id").and_then(Value::as_str).is_some() => {
                snap.accepted = 1;
                Some((doc, mtime_us(&snapshot_path)))
            }
            Ok(_) => {
                snap.skipped
                    .push("external_broker_snapshot.json: no snapshot_id".into());
                None
            }
            Err(why) => {
                snap.skipped
                    .push(format!("external_broker_snapshot.json: {why}"));
                None
            }
        }
    } else {
        None
    };

    // Receipts, attempts.
    let receipts_root = data.join("ledger/external_broker_sync_receipts");
    let mut events_report = TableReport {
        source: "data/ledger/external_broker_sync_receipts/events".into(),
        ..TableReport::default()
    };
    let mut receipts = keyed_files(
        &receipts_root.join("events"),
        string_key("sync_id"),
        &mut events_report,
    );
    receipts.sort_by(|a, b| {
        let at = |doc: &Value| {
            doc.get("observed_at")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        (at(&a.1), &a.0).cmp(&(at(&b.1), &b.0))
    });
    let mut attempts_report = TableReport {
        source: "data/ledger/external_broker_sync_receipts/attempts".into(),
        ..TableReport::default()
    };
    let attempts = keyed_files(
        &receipts_root.join("attempts"),
        string_key("attempt_id"),
        &mut attempts_report,
    );

    // Orders, reviews, samples.
    let mut orders_report = TableReport {
        source: "data/state/toss_orders".into(),
        ..TableReport::default()
    };
    let orders = keyed_files(
        &data.join("state/toss_orders"),
        string_key("order_id"),
        &mut orders_report,
    );
    let mut reviews_report = TableReport {
        source: "data/state/toss_entry_reviews".into(),
        ..TableReport::default()
    };
    let reviews = keyed_files(
        &data.join("state/toss_entry_reviews"),
        string_key("position_id"),
        &mut reviews_report,
    );
    let mut pnl_report = TableReport {
        source: "data/learning/toss_pnl_samples".into(),
        ..TableReport::default()
    };
    let pnl = keyed_files(
        &data.join("learning/toss_pnl_samples"),
        string_key("kst_date"),
        &mut pnl_report,
    );
    let mut capital_report = TableReport {
        source: "data/learning/capital_samples".into(),
        ..TableReport::default()
    };
    let capital = keyed_files(
        &data.join("learning/capital_samples"),
        string_key("kst_date"),
        &mut capital_report,
    );

    // Flows.
    let mut flows_report = TableReport {
        source: "data/learning/capital_flows[-<day>].jsonl".into(),
        ..TableReport::default()
    };
    let mut flows: Vec<(String, String, Value, i64)> = Vec::new();
    for (path, partition) in flow_partitions(&data.join("learning")) {
        let at = mtime_us(&path);
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        for (index, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            flows_report.seen += 1;
            match serde_json::from_str::<Value>(line) {
                Ok(row)
                    if row.is_object()
                        && row.get("schema_version").and_then(Value::as_str)
                            == Some(crate::ledger::CAPITAL_FLOW_SCHEMA) =>
                {
                    flows.push((crate::ledger::flow_key(&row), partition.clone(), row, at));
                }
                _ => flows_report.skipped.push(format!(
                    "{}:{}: not a capital_flow.v1 row",
                    name(&path),
                    index + 1
                )),
            }
        }
    }
    flows_report.accepted = flows.len();

    // Write, one transaction.
    {
        let conn = store.connection();
        let tx = conn.transaction()?;
        for (_, doc, at) in &receipts {
            store::insert_receipt(&tx, doc, *at)?;
        }
        for (_, doc, at) in &attempts {
            store::insert_attempt(&tx, doc, *at)?;
        }
        for (_, doc, at) in &orders {
            store::put_order(&tx, doc, *at)?;
        }
        for (key, doc, at) in &reviews {
            store::put_keyed(&tx, "entry_reviews", "position_id", key, doc, *at)?;
        }
        for (key, doc, at) in &pnl {
            store::put_keyed(&tx, "pnl_samples", "kst_date", key, doc, *at)?;
        }
        for (key, doc, at) in &capital {
            store::put_keyed(&tx, "capital_samples", "kst_date", key, doc, *at)?;
        }
        for (key, partition, doc, at) in &flows {
            store::insert_flow(&tx, key, partition, doc, *at)?;
        }
        if let Some((doc, at)) = &snapshot {
            // The receipt that committed it, when one names it last.
            let sync_id = receipts
                .iter()
                .rev()
                .find(|(_, r, _)| r.get("snapshot_id") == doc.get("snapshot_id"))
                .map(|(key, _, _)| key.clone());
            store::put_snapshot(&tx, sync_id.as_deref(), doc, *at)?;
        }
        tx.commit()?;
    }

    // Read back.
    let lines = |rows: &[(String, Value, i64)]| -> Vec<String> {
        rows.iter()
            .map(|(k, d, _)| format!("{k}\t{}", hash(d)))
            .collect()
    };
    expected.insert("sync_receipts", lines(&receipts));
    expected.insert("sync_attempts", lines(&attempts));
    expected.insert("orders", lines(&orders));
    expected.insert("entry_reviews", lines(&reviews));
    expected.insert("pnl_samples", lines(&pnl));
    expected.insert("capital_samples", lines(&capital));
    expected.insert(
        "capital_flows",
        flows
            .iter()
            .enumerate()
            .map(|(i, (k, _, d, _))| format!("{:08}\t{k}\t{}", i + 1, hash(d)))
            .collect(),
    );
    expected.insert(
        "snapshot_latest",
        snapshot
            .iter()
            .map(|(d, _)| format!("1\t{}", hash(d)))
            .collect(),
    );
    let conn = store.connection();
    let read_back = |sql: &str, numbered: bool| -> Result<Vec<String>, StoreError> {
        let mut statement = conn.prepare(sql)?;
        let rows = statement.query_map(params![], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut out = Vec::new();
        for (index, row) in rows.enumerate() {
            let (key, text) = row?;
            let doc: Value =
                serde_json::from_str(&text).map_err(|e| StoreError::Doc(e.to_string()))?;
            out.push(if numbered {
                format!("{:08}\t{key}\t{}", index + 1, hash(&doc))
            } else {
                format!("{key}\t{}", hash(&doc))
            });
        }
        Ok(out)
    };
    let stored: BTreeMap<&'static str, Vec<String>> = [
        (
            "sync_receipts",
            read_back("SELECT sync_id, doc FROM sync_receipts", false)?,
        ),
        (
            "sync_attempts",
            read_back("SELECT attempt_id, doc FROM sync_attempts", false)?,
        ),
        (
            "orders",
            read_back("SELECT order_id, doc FROM orders", false)?,
        ),
        (
            "entry_reviews",
            read_back("SELECT position_id, doc FROM entry_reviews", false)?,
        ),
        (
            "pnl_samples",
            read_back("SELECT kst_date, doc FROM pnl_samples", false)?,
        ),
        (
            "capital_samples",
            read_back("SELECT kst_date, doc FROM capital_samples", false)?,
        ),
        (
            "capital_flows",
            read_back("SELECT flow_key, doc FROM capital_flows ORDER BY seq", true)?,
        ),
        (
            "snapshot_latest",
            read_back("SELECT '1', doc FROM snapshot_latest", false)?,
        ),
    ]
    .into_iter()
    .collect();
    let events_stored: usize = conn
        .query_row("SELECT COUNT(*) FROM position_events", [], |r| {
            r.get::<_, i64>(0)
        })?
        .try_into()
        .unwrap_or(0);
    let events_in_receipts: usize = receipts
        .iter()
        .map(|(_, d, _)| {
            d.get("events")
                .and_then(Value::as_array)
                .map_or(0, Vec::len)
        })
        .sum();

    for (table, mut table_report) in [
        ("snapshot_latest", snap),
        ("sync_receipts", events_report),
        ("sync_attempts", attempts_report),
        ("orders", orders_report),
        ("entry_reviews", reviews_report),
        ("pnl_samples", pnl_report),
        ("capital_samples", capital_report),
        ("capital_flows", flows_report),
    ] {
        let mut source = expected.remove(table).unwrap_or_default();
        let mut kept = stored.get(table).cloned().unwrap_or_default();
        table_report.stored = kept.len();
        table_report.source_digest = digest(&mut source);
        table_report.store_digest = digest(&mut kept);
        table_report.equal = table_report.source_digest == table_report.store_digest
            && table_report.accepted == table_report.stored;
        report.tables.insert(table.to_string(), table_report);
    }
    report.tables.insert(
        "position_events".into(),
        TableReport {
            source: "events[] of the receipts".into(),
            seen: events_in_receipts,
            accepted: events_in_receipts,
            stored: events_stored,
            equal: events_in_receipts == events_stored,
            ..TableReport::default()
        },
    );
    report.equal = report.tables.values().all(|t| t.equal);
    Ok(report)
}
