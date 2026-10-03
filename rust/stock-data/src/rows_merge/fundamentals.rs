//! DART fundamentals merge — the port of `jobs/ingest_fundamentals.py` `merge_rows`.
//!
//! Logical fact = `(instrument_id, source_id, metric_id, fiscal_start, fiscal_end, fiscal_kind, unit)`.
//! Per incoming row:
//!
//! 1. a row of the same logical fact with the same `source_revision` is a replay: every column the
//!    incoming row names except `fact_id`, `ingested_at_ns`, `revision`, `supersedes` must equal the
//!    first such row's (`RuntimeError("immutable DART source revision has conflicting content")`);
//! 2. otherwise, when the fact has history, the incoming row is the next revision of the history's
//!    highest revision (the first of equal ones): refused when its `available_date` is earlier
//!    (`RuntimeError("older filing cannot supersede a newer filing")`), else `revision = latest + 1`,
//!    `supersedes = latest.fact_id`, `fact_id` rehashed ([`dart_fact_id`]);
//! 3. without history it is added as it is.
//!
//! Rows added in the batch join the history. The snapshot is sorted by `(instrument_id, fiscal_end,
//! metric_id, source_id, revision, fact_id)`, stable.

use std::cmp::Ordering;

use sha2::{Digest, Sha256};

use super::MergeError;
use super::scalar::{Scalar, canonical_json};

/// `dart_fundamentals.LOGICAL_COLUMNS`.
pub const LOGICAL_COLUMNS: [&str; 7] = [
    "instrument_id",
    "source_id",
    "metric_id",
    "fiscal_start",
    "fiscal_end",
    "fiscal_kind",
    "unit",
];
/// The columns a replay may differ in.
pub const IGNORED: [&str; 4] = ["fact_id", "ingested_at_ns", "revision", "supersedes"];

/// One row: every column it names, in the row's own order.
#[derive(Clone, Debug, PartialEq)]
pub struct FundamentalRow {
    /// `row.items()`.
    pub items: Vec<(String, Scalar)>,
}

impl FundamentalRow {
    /// The cell of a column (`KeyError` when the row lacks it).
    fn get(&self, name: &str) -> Result<&Scalar, MergeError> {
        self.items
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v)
            .ok_or_else(|| MergeError::MissingColumn(name.to_string()))
    }

    fn logical(&self) -> Result<Vec<Scalar>, MergeError> {
        LOGICAL_COLUMNS
            .iter()
            .map(|c| self.get(c).cloned())
            .collect()
    }
}

/// Where a snapshot row comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FundamentalSlot {
    /// `existing[i]` (the caller's object).
    Existing(usize),
    /// `incoming[i]` copied as it is.
    Incoming(usize),
    /// `incoming[i]` copied with the three revision columns replaced.
    Revised {
        /// Index into the incoming rows.
        incoming: usize,
        /// The new `revision`.
        revision: i64,
        /// `supersedes` = the previous latest's `fact_id`.
        supersedes: String,
        /// The rehashed `fact_id`.
        fact_id: String,
    },
}

/// The merge outcome.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FundamentalsMerged {
    /// The whole snapshot, sorted.
    pub rows: Vec<FundamentalSlot>,
    /// Rows added.
    pub added: usize,
}

/// `dart_fundamentals.fact_id(row)` — `"dart:fact:" + sha256(canonical JSON of the logical columns,
/// source_filing_id, source_metric_id, source_revision, revision)`.
///
/// # Errors
///
/// A missing column ([`MergeError::MissingColumn`]).
pub fn dart_fact_id(row: &FundamentalRow, revision: Option<i64>) -> Result<String, MergeError> {
    let revised = revision.map(Scalar::Int);
    let mut entries: Vec<(&str, &Scalar)> = Vec::with_capacity(11);
    for column in LOGICAL_COLUMNS {
        entries.push((column, row.get(column)?));
    }
    for column in ["source_filing_id", "source_metric_id", "source_revision"] {
        entries.push((column, row.get(column)?));
    }
    let revision_cell = match &revised {
        Some(cell) => cell,
        None => row.get("revision")?,
    };
    entries.push(("revision", revision_cell));
    let digest = Sha256::digest(canonical_json(&entries).as_bytes());
    Ok(format!("dart:fact:{}", hex::encode(digest)))
}

struct View<'a> {
    row: &'a FundamentalRow,
    revision: Scalar,
    fact_id: Scalar,
    available_date: Scalar,
    source_revision: Scalar,
}

/// `merge_rows(existing, incoming)` of the DART fundamentals job.
///
/// # Errors
///
/// A conflicting replay or an older filing ([`MergeError::Runtime`]), a missing column
/// ([`MergeError::MissingColumn`]), cells Python could not have compared ([`MergeError::Type`]).
pub fn merge_fundamentals(
    existing: &[FundamentalRow],
    incoming: &[FundamentalRow],
) -> Result<FundamentalsMerged, MergeError> {
    // History per logical fact, in snapshot (append) order: (logical key, slot index).
    let mut slots: Vec<FundamentalSlot> =
        (0..existing.len()).map(FundamentalSlot::Existing).collect();
    let mut views: Vec<View<'_>> = Vec::with_capacity(existing.len() + incoming.len());
    let mut keys: Vec<Vec<Scalar>> = Vec::with_capacity(existing.len() + incoming.len());
    for row in existing {
        views.push(View {
            row,
            revision: row.get("revision")?.clone(),
            fact_id: row.get("fact_id")?.clone(),
            available_date: row.get("available_date")?.clone(),
            source_revision: row.get("source_revision")?.clone(),
        });
        keys.push(row.logical()?);
    }
    let mut added = 0;
    for (i, source) in incoming.iter().enumerate() {
        let logical = source.logical()?;
        let source_revision = source.get("source_revision")?;
        let history: Vec<usize> = (0..views.len()).filter(|&j| keys[j] == logical).collect();
        if let Some(&first) = history
            .iter()
            .find(|&&j| views[j].source_revision == *source_revision)
        {
            let previous = &views[first];
            for (name, value) in &source.items {
                if IGNORED.contains(&name.as_str()) {
                    continue;
                }
                if previous.row.get(name)? != value {
                    return Err(MergeError::Runtime(
                        "immutable DART source revision has conflicting content".to_string(),
                    ));
                }
            }
            continue;
        }
        let available_date = source.get("available_date")?.clone();
        let mut view = View {
            row: source,
            revision: source.get("revision")?.clone(),
            fact_id: source.get("fact_id")?.clone(),
            available_date: available_date.clone(),
            source_revision: source_revision.clone(),
        };
        let slot = if history.is_empty() {
            FundamentalSlot::Incoming(i)
        } else {
            let mut latest = history[0];
            for &j in &history[1..] {
                if views[j].revision.py_cmp(&views[latest].revision) == Some(Ordering::Greater) {
                    latest = j;
                }
            }
            let previous = &views[latest];
            match available_date.py_cmp(&previous.available_date) {
                Some(Ordering::Less) => {
                    return Err(MergeError::Runtime(
                        "older filing cannot supersede a newer filing".to_string(),
                    ));
                }
                Some(_) => {}
                None => {
                    return Err(MergeError::Type(
                        "'<' not supported between available_date values".to_string(),
                    ));
                }
            }
            let revision = previous
                .revision
                .as_int()
                .ok_or_else(|| MergeError::Type("revision is not an int".to_string()))?
                + 1;
            let supersedes = previous
                .fact_id
                .as_str()
                .ok_or_else(|| MergeError::Type("fact_id is not a str".to_string()))?
                .to_string();
            let fact_id = dart_fact_id(source, Some(revision))?;
            view.revision = Scalar::Int(revision);
            view.fact_id = Scalar::Str(fact_id.clone());
            FundamentalSlot::Revised {
                incoming: i,
                revision,
                supersedes,
                fact_id,
            }
        };
        slots.push(slot);
        views.push(view);
        keys.push(logical);
        added += 1;
    }
    // Sort the slot indices by the Python key; a comparison Python could not make is a TypeError.
    let mut order: Vec<usize> = (0..slots.len()).collect();
    let mut failed = false;
    let cell = |j: usize, column: &str| -> Scalar {
        match column {
            "revision" => views[j].revision.clone(),
            "fact_id" => views[j].fact_id.clone(),
            _ => views[j].row.get(column).cloned().unwrap_or(Scalar::Null),
        }
    };
    order.sort_by(|&a, &b| {
        for column in [
            "instrument_id",
            "fiscal_end",
            "metric_id",
            "source_id",
            "revision",
            "fact_id",
        ] {
            let (x, y) = (cell(a, column), cell(b, column));
            match x.py_cmp(&y) {
                Some(Ordering::Equal) => continue,
                Some(order) => return order,
                None => {
                    failed = true;
                    return Ordering::Equal;
                }
            }
        }
        Ordering::Equal
    });
    if failed {
        return Err(MergeError::Type(
            "'<' not supported between the rows' sort columns".to_string(),
        ));
    }
    Ok(FundamentalsMerged {
        rows: order.into_iter().map(|j| slots[j].clone()).collect(),
        added,
    })
}
