//! Staged inputs → analysis lake generations (`instrument_reference.v1/v2`, `fundamental_periods.v1/v2`).
//!
//! A lake generation is a snapshot, so each commit carries the partition's committed rows plus
//! what the staging adds. A staged row whose key is already committed with the same values
//! adds nothing (a re-run of the same day commits no new generation); with other values it is
//! appended as `revision + 1` and the earlier row stays — a source restating a date, or a
//! corrected filing normalized again, never overwrites what a past computation read.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use arrow::array::RecordBatch;
use sha2::{Digest, Sha256};
use stock_lake::analysis_schema::{
    FUNDAMENTAL_PERIODS_DATASET, FUNDAMENTAL_PERIODS_V1, FUNDAMENTAL_PERIODS_V2,
    INSTRUMENT_REFERENCE_DATASET,
};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::layout;
use stock_lake::reader::{Verify, read_partition};

use crate::WRITER_ID;
use crate::error::{Result, invalid};
use crate::staging::{
    PeriodRow, ReferenceRow, period_batch, period_rows, reference_batch, reference_rows,
};
use crate::time::month_label;

/// What one ingest did to one partition.
#[derive(Clone, Debug, Default)]
pub struct PartitionReport {
    /// Dataset directory.
    pub dataset: String,
    /// Partition below the dataset.
    pub partition: String,
    /// Rows the staging offered.
    pub staged: usize,
    /// Rows already committed with the same values.
    pub unchanged: usize,
    /// Rows appended (new keys + restatements).
    pub added: usize,
    /// Of `added`, restatements of a committed key (`revision` > 0).
    pub restated: usize,
    /// Rows in the committed snapshot after this ingest.
    pub rows: usize,
    /// Generation committed, or the one left in place when nothing changed.
    pub generation: Option<u64>,
}

/// The reference partition of a row: `market=<M>/period=<as-of month>`.
pub fn reference_partition(market: &str, as_of_date: i32) -> String {
    format!("market={market}/period={}", month_label(as_of_date))
}

/// The periods partition of a market: `market=<M>`.
pub fn periods_partition(market: &str) -> String {
    format!("market={market}")
}

/// The generation `CURRENT` names for `dataset/partition` (`None` = nothing committed) — a few
/// bytes, no data file opened: what a reader keeping a decoded generation compares against.
///
/// # Errors
///
/// The partition path is invalid or `CURRENT` cannot be read.
pub fn committed_generation(root: &Path, dataset: &str, partition: &str) -> Result<Option<u64>> {
    let dir = layout::partition_dir(root, dataset, partition)?;
    Ok(layout::read_current(&dir)?)
}

/// Committed batches of a partition, or `None` when nothing is committed yet. A generation
/// with a quarantined file is refused: merging onto a short snapshot would drop its rows.
pub fn read_committed(
    root: &Path,
    dataset: &str,
    partition: &str,
) -> Result<Option<(u64, Vec<RecordBatch>)>> {
    let dir = layout::partition_dir(root, dataset, partition)?;
    let Some(current) = layout::read_current(&dir)? else {
        return Ok(None);
    };
    let outcome = read_partition(root, dataset, partition, Verify::Sha256)?;
    if !outcome.quarantined.is_empty() {
        return Err(invalid(format!(
            "{dataset}/{partition} generation {} has quarantined files ({}) — not merged onto",
            outcome.generation,
            outcome
                .quarantined
                .iter()
                .map(|q| q.path.clone())
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    if outcome.generation != current {
        return Err(invalid(format!(
            "{dataset}/{partition}: CURRENT moved from {current} to {} while reading",
            outcome.generation
        )));
    }
    Ok(Some((outcome.generation, outcome.batches)))
}

struct Merged<R> {
    rows: Vec<R>,
    unchanged: usize,
    added: usize,
    restated: usize,
}

fn merge<R: Clone, K: Ord + Clone>(
    existing: Vec<R>,
    incoming: &[R],
    key: impl Fn(&R) -> K,
    revision: impl Fn(&R) -> u32,
    with_revision: impl Fn(&R, u32) -> R,
    same: impl Fn(&R, &R) -> bool,
) -> Merged<R> {
    let mut latest: BTreeMap<K, R> = BTreeMap::new();
    for row in &existing {
        let k = key(row);
        let replace = latest
            .get(&k)
            .is_none_or(|held| revision(row) > revision(held));
        if replace {
            latest.insert(k, row.clone());
        }
    }
    let mut rows = existing;
    let (mut unchanged, mut added, mut restated) = (0, 0, 0);
    for row in incoming {
        let k = key(row);
        match latest.get(&k) {
            Some(held) if same(held, row) => unchanged += 1,
            Some(held) => {
                let next = with_revision(row, revision(held) + 1);
                latest.insert(k, next.clone());
                rows.push(next);
                added += 1;
                restated += 1;
            }
            None => {
                let first = with_revision(row, 0);
                latest.insert(k, first.clone());
                rows.push(first);
                added += 1;
            }
        }
    }
    Merged {
        rows,
        unchanged,
        added,
        restated,
    }
}

fn content_digest<'a>(revisions: impl Iterator<Item = &'a str>) -> String {
    let sorted: BTreeSet<&str> = revisions.collect();
    let mut hasher = Sha256::new();
    for revision in sorted {
        hasher.update(revision.as_bytes());
        hasher.update([0x1f]);
    }
    format!("content:{}", &hex::encode(hasher.finalize())[..16])
}

#[allow(clippy::too_many_arguments)]
fn commit(
    root: &Path,
    dataset: &str,
    partition: &str,
    schema_version: &str,
    key_columns: &[&str],
    batch: RecordBatch,
    expected_prev: u64,
    digest: String,
) -> Result<u64> {
    let source_revisions = vec!["id-scheme:raw".to_string(), digest];
    let manifest = commit_partition(&CommitRequest {
        root,
        dataset,
        partition,
        batches: &[batch],
        schema_version,
        key_columns,
        expected_prev,
        writer_id: WRITER_ID,
        source_revisions: &source_revisions,
        heartbeat_rows: None,
    })?;
    Ok(manifest.generation())
}

/// Commits the staged reference rows of `market`, one partition per as-of month.
pub fn ingest_reference(
    root: &Path,
    market: &str,
    staged: &[ReferenceRow],
) -> Result<Vec<PartitionReport>> {
    let mut by_partition: BTreeMap<String, Vec<ReferenceRow>> = BTreeMap::new();
    for row in staged {
        if row.market != market {
            return Err(invalid(format!(
                "reference row {} is market {} in a {market} ingest",
                row.instrument_id, row.market
            )));
        }
        by_partition
            .entry(reference_partition(market, row.as_of_date))
            .or_default()
            .push(row.clone());
    }
    let mut reports = Vec::new();
    for (partition, rows) in by_partition {
        let committed = read_committed(root, INSTRUMENT_REFERENCE_DATASET, &partition)?;
        let (generation, existing) = match committed {
            Some((generation, batches)) => {
                let mut existing = Vec::new();
                for batch in &batches {
                    existing.extend(reference_rows(batch)?);
                }
                (Some(generation), existing)
            }
            None => (None, Vec::new()),
        };
        let merged = merge(
            existing,
            &rows,
            ReferenceRow::key,
            |r| r.revision,
            |r, revision| ReferenceRow {
                revision,
                ..r.clone()
            },
            ReferenceRow::same_fact,
        );
        let mut report = PartitionReport {
            dataset: INSTRUMENT_REFERENCE_DATASET.to_string(),
            partition: partition.clone(),
            staged: rows.len(),
            unchanged: merged.unchanged,
            added: merged.added,
            restated: merged.restated,
            rows: merged.rows.len(),
            generation,
        };
        if merged.added > 0 {
            let mut snapshot = merged.rows;
            snapshot.sort_by_key(|r| (r.key(), r.revision));
            let digest = content_digest(snapshot.iter().map(|r| r.source_revision.as_str()));
            let version = crate::staging::reference_version(&snapshot);
            let batch = reference_batch(&snapshot)?;
            report.generation = Some(commit(
                root,
                INSTRUMENT_REFERENCE_DATASET,
                &partition,
                version,
                &["instrument_id", "as_of_date", "source_id", "revision"],
                batch,
                generation.unwrap_or(0),
                digest,
            )?);
        }
        reports.push(report);
    }
    Ok(reports)
}

/// Commits the staged financial periods of `market` (one partition per market).
pub fn ingest_periods(root: &Path, market: &str, staged: &[PeriodRow]) -> Result<PartitionReport> {
    let partition = periods_partition(market);
    if let Some(row) = staged.iter().find(|r| r.market != market) {
        return Err(invalid(format!(
            "period row {} is market {} in a {market} ingest",
            row.instrument_id, row.market
        )));
    }
    let committed = read_committed(root, FUNDAMENTAL_PERIODS_DATASET, &partition)?;
    let (generation, existing) = match committed {
        Some((generation, batches)) => {
            let mut existing = Vec::new();
            for batch in &batches {
                existing.extend(period_rows(batch)?);
            }
            (Some(generation), existing)
        }
        None => (None, Vec::new()),
    };
    let merged = merge(
        existing,
        staged,
        PeriodRow::key,
        |r| r.revision,
        |r, revision| PeriodRow {
            revision,
            ..r.clone()
        },
        PeriodRow::same_fact,
    );
    let mut report = PartitionReport {
        dataset: FUNDAMENTAL_PERIODS_DATASET.to_string(),
        partition: partition.clone(),
        staged: staged.len(),
        unchanged: merged.unchanged,
        added: merged.added,
        restated: merged.restated,
        rows: merged.rows.len(),
        generation,
    };
    if merged.added > 0 {
        let mut snapshot = merged.rows;
        snapshot.sort_by_key(|a| (a.key(), a.revision));
        let digest = content_digest(snapshot.iter().map(|r| r.source_revision.as_str()));
        let batch = period_batch(&snapshot)?;
        report.generation = Some(commit(
            root,
            FUNDAMENTAL_PERIODS_DATASET,
            &partition,
            if snapshot.iter().any(PeriodRow::has_receipts) {
                FUNDAMENTAL_PERIODS_V2
            } else {
                FUNDAMENTAL_PERIODS_V1
            },
            &["instrument_id", "period", "source_revision", "revision"],
            batch,
            generation.unwrap_or(0),
            digest,
        )?);
    }
    Ok(report)
}
