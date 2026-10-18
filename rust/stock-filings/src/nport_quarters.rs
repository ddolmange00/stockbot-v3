//! The one-time move of the `relations.v1` `sec_nport` year partitions into filing-quarter
//! partitions (lead 6e 2026-10-15; [`crate::sec_nport`], `stock_domain::lake::
//! QUARTERLY_RELATION_SOURCES`), and their retirement once the move is proven.
//!
//! * [`migrate`]: every live year partition (`source=sec_nport/period=YYYY`, not retired) read
//!   one batch at a time (`stock_lake::reader::visit_partition`) — a census first: each row's
//!   filing quarter from its attrs' `filing_date` (the data-set quarter: 14,066 of 14,066 in the
//!   2026q3 zip), a row without one refusing the whole move (nothing written); then each target
//!   quarter in turn: its rows of every year gathered, merged onto the quarter partition if one
//!   exists (the same row = already moved, another row under the same `edge_id` = refused) and
//!   committed through the lake's normal generation commit. One target quarter is held at a
//!   time, never a source partition whole.
//! * Parity, per year: the set of `source_edge_id` and the content of every row (all columns)
//!   before — the year partition — and after — read back from the quarter partitions, the rows
//!   whose `edge_id` came from that year — as order-free digests with their counts
//!   ([`Digests`]); equal or the year is not proven. A row moves unchanged, so equal is the only
//!   answer; rows a later release adds to a quarter are not the year's and are not counted.
//!   A year the record already covers at its current generation is not moved again.
//! * The record, [`RECORD_FILE`] under `relations/source=sec_nport/`
//!   (`nport_quarter_migration.v1`): per year partition the generation moved, its rows, the
//!   target quarters and their counts, both digests and whether they agree; [`retire`] adds
//!   which generation was retired and when.
//! * [`retire`]: only when every year partition's parity holds, at the generation moved —
//!   `stock_lake::retire::retire_partition` (the `RETIRED` marker; named reads and commits then
//!   refuse it, `stock-stream --lake-gc --retired` collects it after its grace). Any year without
//!   parity: nothing is marked.
//! * [`pending_years`]: the year partitions the record does not cover at their current
//!   generation — the N-PORT producer refuses to run while there is one (a re-offered edge
//!   would otherwise be written again as revision 0 beside the year partition's).
//!
//! The 4 amendment pairs filed across quarters (an NPORT-P and its NPORT-P/A, 2025q2 and 2026q2)
//! need nothing here: different accessions, so different edges in different quarters — the
//! report-level reader takes the latest filing. [`MigrationReport::amendments`] lists them.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use arrow::array::{BooleanArray, RecordBatch};
use arrow::compute::filter_record_batch;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use stock_domain::canonical::{
    RELATIONS_DATASET, RelationRow, validate_partition, validate_relations_batches,
    visit_relation_rows,
};
use stock_domain::lake::{RelationsPeriod, relations_quarter_segment};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::layout;
use stock_lake::reader::{Verify, VisitError, read_manifest_at, visit_partition};
use stock_lake::retire::{RetireCause, RetireRequest, is_retired, retire_partition};
use stock_lake::schema::RELATIONS_V1;

use crate::sec_nport::{Quarter, SOURCE_ID, day_of, quarter_name, quarter_of};

/// The record's file name, beside the source's partitions.
pub const RECORD_FILE: &str = "_quarter_migration.v1.json";
/// The record's schema.
pub const RECORD_SCHEMA: &str = "nport_quarter_migration.v1";
/// The writer recorded on the quarter commits and the retirement.
pub const WRITER: &str = "stock_filings_nport_quarters";

/// An order-free digest of a multiset of rows: the count and the 256-bit sum (four 64-bit lanes,
/// wrapping) of each row's sha256 — the same rows in any order and any batching give the same
/// value; a missing, extra or changed row does not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Multiset {
    /// Rows added.
    pub count: u64,
    lanes: [u64; 4],
}

impl Multiset {
    /// Adds one row's digest.
    pub fn add(&mut self, digest: &[u8; 32]) {
        self.count += 1;
        for (lane, chunk) in self.lanes.iter_mut().zip(digest.chunks_exact(8)) {
            let mut bytes = [0u8; 8];
            bytes.copy_from_slice(chunk);
            *lane = lane.wrapping_add(u64::from_le_bytes(bytes));
        }
    }

    /// The sum as hex.
    pub fn hex(&self) -> String {
        self.lanes
            .iter()
            .map(|lane| format!("{lane:016x}"))
            .collect()
    }
}

/// A year's two digests: the `source_edge_id` set and the full content.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Digests {
    /// Over `sha256(source_edge_id)`.
    pub source_edge_ids: Multiset,
    /// Over `sha256` of every column of the row.
    pub content: Multiset,
}

impl Digests {
    fn add(&mut self, row: &RelationRow<'_>) {
        self.source_edge_ids
            .add(&Sha256::digest(row.source_edge_id.as_bytes()).into());
        self.content.add(&row_digest(row));
    }
}

/// The sha256 of every column of a `relations.v1` row, each length- or presence-framed.
pub fn row_digest(row: &RelationRow<'_>) -> [u8; 32] {
    let mut hash = Sha256::new();
    let mut text = |value: Option<&str>| match value {
        Some(text) => {
            hash.update([1]);
            hash.update((text.len() as u64).to_le_bytes());
            hash.update(text.as_bytes());
        }
        None => hash.update([0]),
    };
    for value in [
        Some(row.edge_id),
        Some(row.source_id),
        Some(row.source_edge_id),
        Some(row.relation_kind),
        row.source_relation_kind,
        Some(row.src_node),
        row.src_instrument_id,
        Some(row.dst_node),
        row.dst_instrument_id,
        Some(row.period),
        Some(row.availability_policy),
        row.supersedes,
        Some(row.attrs_json),
        Some(row.quality),
    ] {
        text(value);
    }
    let mut number = |value: Option<i64>| match value {
        Some(n) => {
            hash.update([1]);
            hash.update(n.to_le_bytes());
        }
        None => hash.update([0]),
    };
    for value in [
        row.weight_raw,
        row.weight_scale.map(i64::from),
        row.occurred_at_ns,
        row.available_at_ns,
        row.available_date.map(i64::from),
        Some(row.ingested_at_ns),
        Some(i64::from(row.revision)),
    ] {
        number(value);
    }
    hash.update((row.attrs_sha256.len() as u64).to_le_bytes());
    hash.update(row.attrs_sha256);
    hash.finalize().into()
}

/// The first 16 bytes of `sha256(edge_id)` — the migration's origin key.
fn edge_key(edge_id: &str) -> [u8; 16] {
    let digest = Sha256::digest(edge_id.as_bytes());
    let mut key = [0u8; 16];
    key.copy_from_slice(&digest[..16]);
    key
}

/// The filing quarter of a row: its attrs' `filing_date` (canonical JSON, `"filing_date":"…"`).
pub fn filing_quarter(attrs_json: &str) -> Option<Quarter> {
    let key = "\"filing_date\":\"";
    let start = attrs_json.find(key)? + key.len();
    let end = start + attrs_json[start..].find('"')?;
    day_of(&attrs_json[start..end]).map(quarter_of)
}

/// One year partition's line of the record.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct YearRecord {
    /// The generation moved.
    pub generation: u64,
    /// Its rows.
    pub rows: u64,
    /// Target partition (below `relations/`) → rows of this year that went there.
    pub targets: BTreeMap<String, u64>,
    /// Before: `source_edge_id` set digest of the year partition.
    pub before_source_edge_ids: String,
    /// Before: content digest.
    pub before_content: String,
    /// After: the same over the quarter partitions' rows of this period year.
    pub after_source_edge_ids: String,
    /// After: content digest.
    pub after_content: String,
    /// After: rows of this period year across the quarter partitions.
    pub after_rows: u64,
    /// Both digests and the counts agree.
    pub parity: bool,
    /// When the move finished, UTC ns.
    pub migrated_at_ns: i64,
    /// The retirement: the generation the marker names and when it was written.
    pub retired: Option<Retired>,
}

/// A year partition's retirement as the record keeps it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Retired {
    /// The generation retired.
    pub generation: u64,
    /// When, UTC ns.
    pub retired_at_ns: i64,
}

/// The record ([`RECORD_FILE`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// [`RECORD_SCHEMA`].
    pub schema: String,
    /// Year partition (`period=YYYY`) → its line.
    pub years: BTreeMap<String, YearRecord>,
}

fn source_dir(lake: &Path) -> PathBuf {
    lake.join(RELATIONS_DATASET)
        .join(format!("source={SOURCE_ID}"))
}

/// The record, empty when none was written.
///
/// # Errors
///
/// A record that cannot be read or is not this schema.
pub fn read_record(lake: &Path) -> Result<Record, String> {
    let path = source_dir(lake).join(RECORD_FILE);
    let raw = match std::fs::read(&path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Record {
                schema: RECORD_SCHEMA.to_string(),
                years: BTreeMap::new(),
            });
        }
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let record: Record =
        serde_json::from_slice(&raw).map_err(|e| format!("{}: {e}", path.display()))?;
    if record.schema != RECORD_SCHEMA {
        return Err(format!(
            "{}: schema {:?}, not {RECORD_SCHEMA}",
            path.display(),
            record.schema
        ));
    }
    Ok(record)
}

fn write_record(lake: &Path, record: &Record) -> Result<(), String> {
    let dir = source_dir(lake);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(RECORD_FILE);
    let staging = dir.join(format!("{RECORD_FILE}.{}.tmp", std::process::id()));
    let mut bytes = serde_json::to_vec_pretty(record).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    std::fs::write(&staging, bytes).map_err(|e| format!("{}: {e}", staging.display()))?;
    std::fs::rename(&staging, &path).map_err(|e| format!("{}: {e}", path.display()))
}

/// One partition below `relations/`: `(segment, period, CURRENT, retired)`.
type Partition = (String, RelationsPeriod, Option<u64>, bool);

/// The source's partitions below `relations/`: `(segment, period, CURRENT, retired)`.
fn partitions(lake: &Path) -> Result<Vec<Partition>, String> {
    let dir = source_dir(lake);
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(label) = name.strip_prefix("period=") else {
            continue;
        };
        let Some(period) = RelationsPeriod::parse(label) else {
            continue;
        };
        let path = entry.path();
        let current = layout::read_current(&path).map_err(|e| e.to_string())?;
        out.push((
            format!("source={SOURCE_ID}/{name}"),
            period,
            current,
            is_retired(&path),
        ));
    }
    out.sort();
    Ok(out)
}

/// The live year partitions (committed, not retired) the record does not cover at their
/// current generation with parity — the producer's guard.
///
/// # Errors
///
/// The source directory or the record cannot be read.
pub fn pending_years(lake: &Path) -> Result<Vec<String>, String> {
    let record = read_record(lake)?;
    Ok(partitions(lake)?
        .into_iter()
        .filter(|(_, period, current, retired)| {
            matches!(period, RelationsPeriod::Year(_)) && current.is_some() && !retired
        })
        .filter(|(segment, _, current, _)| {
            let label = segment.rsplit('/').next().unwrap_or_default();
            record
                .years
                .get(label)
                .is_none_or(|line| !line.parity || Some(line.generation) != *current)
        })
        .map(|(segment, ..)| segment)
        .collect())
}

/// A `(series node, report date)` filed in more than one quarter: the accessions and their
/// quarters ([`MigrationReport::amendments`]).
pub type Amendment = (String, String, Vec<(String, String)>);

/// What [`migrate`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MigrationReport {
    /// Year partitions read (segment → generation).
    pub years: BTreeMap<String, u64>,
    /// Rows read.
    pub rows: u64,
    /// Rows whose filing date did not read (any = nothing written).
    pub undated: u64,
    /// Quarter partition → (rows moved there this run, rows already there, generation committed).
    pub quarters: BTreeMap<String, (u64, u64, Option<u64>)>,
    /// `(series node, report date)` with filings in more than one quarter: the accessions and
    /// their quarters.
    pub amendments: Vec<Amendment>,
    /// Year → parity.
    pub parity: BTreeMap<String, bool>,
}

fn lake_error<E: std::fmt::Display>(segment: &str) -> impl Fn(E) -> String + '_ {
    move |e| format!("{segment}: {e}")
}

fn visit_error(segment: &str, error: VisitError<String>) -> String {
    match error {
        VisitError::Lake(e) => format!("{segment}: {e}"),
        VisitError::Visitor(e) => format!("{segment}: {e}"),
    }
}

/// Moves the live year partitions of `lake` (`…/lake/canonical`) into filing-quarter partitions
/// and records the parity (module doc); `dry_run` reads and counts only.
///
/// # Errors
///
/// A partition that cannot be read or did not verify, a row the contract refuses, an `edge_id`
/// a quarter partition already holds with other content, a refused commit, the record. Rows
/// without a filing date are not an error but [`MigrationReport::undated`] — nothing is
/// written then.
pub fn migrate(lake: &Path, now_ns: i64, dry_run: bool) -> Result<MigrationReport, String> {
    let mut report = MigrationReport::default();
    let pending: BTreeSet<String> = pending_years(lake)?.into_iter().collect();
    let years: Vec<(String, u64)> = partitions(lake)?
        .into_iter()
        .filter_map(
            |(segment, period, current, retired)| match (period, current) {
                (RelationsPeriod::Year(_), Some(generation))
                    if !retired && pending.contains(&segment) =>
                {
                    Some((segment, generation))
                }
                _ => None,
            },
        )
        .collect();
    if years.is_empty() {
        return Ok(report);
    }
    // Census: each row's target, each year's "before" digests, the cross-quarter filings.
    let mut before: BTreeMap<String, Digests> = BTreeMap::new();
    let mut targets: BTreeMap<String, BTreeMap<Quarter, u64>> = BTreeMap::new();
    let mut filings: HashMap<(String, String), BTreeMap<String, Quarter>> = HashMap::new();
    // edge_id (sha256, 16 bytes) → the year partition it came from (index into `years`).
    let mut origin: HashMap<[u8; 16], usize> = HashMap::new();
    for (index, (segment, generation)) in years.iter().enumerate() {
        report.years.insert(segment.clone(), *generation);
        let digests = before.entry(segment.clone()).or_default();
        let counts = targets.entry(segment.clone()).or_default();
        let outcome = visit_partition(lake, RELATIONS_DATASET, segment, Verify::Sha256, |batch| {
            visit_relation_rows(&batch, |row| {
                report.rows += 1;
                digests.add(row);
                origin.insert(edge_key(row.edge_id), index);
                match filing_quarter(row.attrs_json) {
                    Some(quarter) => {
                        *counts.entry(quarter).or_insert(0) += 1;
                        let accession = row
                            .source_edge_id
                            .split(':')
                            .next()
                            .unwrap_or_default()
                            .to_string();
                        filings
                            .entry((row.src_node.to_string(), row.period.to_string()))
                            .or_default()
                            .insert(accession, quarter);
                    }
                    None => report.undated += 1,
                }
                Ok(())
            })
            .map_err(|e| e.to_string())
        })
        .map_err(|e| visit_error(segment, e))?;
        if let Some(q) = outcome.quarantined.first() {
            return Err(format!(
                "{segment}: {} did not verify ({})",
                q.path, q.reason
            ));
        }
        if outcome.generation != *generation {
            return Err(format!(
                "{segment}: CURRENT moved from {generation} to {} while reading",
                outcome.generation
            ));
        }
    }
    let mut amendments: Vec<Amendment> = filings
        .into_iter()
        .filter(|(_, accessions)| {
            accessions.len() > 1 && accessions.values().collect::<BTreeSet<_>>().len() > 1
        })
        .map(|((series, period), accessions)| {
            (
                series,
                period,
                accessions
                    .into_iter()
                    .map(|(accession, quarter)| (accession, quarter_name(quarter)))
                    .collect(),
            )
        })
        .collect();
    amendments.sort();
    report.amendments = amendments;
    if report.undated > 0 || dry_run {
        for counts in targets.values() {
            for (quarter, rows) in counts {
                let segment = relations_quarter_segment(SOURCE_ID, quarter.0, quarter.1)
                    .map_err(|e| e.to_string())?;
                report.quarters.entry(segment).or_default().0 += rows;
            }
        }
        return Ok(report);
    }
    // The move, one target quarter at a time.
    let all_quarters: BTreeSet<Quarter> = targets
        .values()
        .flat_map(|counts| counts.keys().copied())
        .collect();
    let mut record = read_record(lake)?;
    for quarter in &all_quarters {
        let segment = relations_quarter_segment(SOURCE_ID, quarter.0, quarter.1)
            .map_err(|e| e.to_string())?;
        let moved = move_quarter(lake, &segment, *quarter, &years)?;
        report.quarters.insert(segment, moved);
    }
    // Parity: read back every quarter partition; a row counts for the year its edge came from.
    let mut after: Vec<Digests> = vec![Digests::default(); years.len()];
    for (segment, period, current, _) in partitions(lake)? {
        if !matches!(period, RelationsPeriod::Quarter { .. }) || current.is_none() {
            continue;
        }
        let outcome = visit_partition(lake, RELATIONS_DATASET, &segment, Verify::Sha256, |batch| {
            visit_relation_rows(&batch, |row| {
                if let Some(index) = origin.get(&edge_key(row.edge_id)) {
                    after[*index].add(row);
                }
                Ok(())
            })
            .map_err(|e| e.to_string())
        })
        .map_err(|e| visit_error(&segment, e))?;
        if let Some(q) = outcome.quarantined.first() {
            return Err(format!(
                "{segment}: {} did not verify ({})",
                q.path, q.reason
            ));
        }
    }
    for (index, (segment, generation)) in years.iter().enumerate() {
        let label = segment.rsplit('/').next().unwrap_or_default().to_string();
        let was = before.get(segment).copied().unwrap_or_default();
        let now = after[index];
        let parity = was == now;
        report.parity.insert(label.clone(), parity);
        let mut line = YearRecord {
            generation: *generation,
            rows: was.content.count,
            targets: BTreeMap::new(),
            before_source_edge_ids: was.source_edge_ids.hex(),
            before_content: was.content.hex(),
            after_source_edge_ids: now.source_edge_ids.hex(),
            after_content: now.content.hex(),
            after_rows: now.content.count,
            parity,
            migrated_at_ns: now_ns,
            retired: None,
        };
        for (quarter, rows) in targets.get(segment).into_iter().flatten() {
            let target = relations_quarter_segment(SOURCE_ID, quarter.0, quarter.1)
                .map_err(|e| e.to_string())?;
            line.targets.insert(target, *rows);
        }
        record.years.insert(label, line);
    }
    record.schema = RECORD_SCHEMA.to_string();
    write_record(lake, &record)?;
    Ok(report)
}

/// Gathers `quarter`'s rows of every year partition and commits them onto its partition: rows
/// the partition already holds unchanged are not added again (a re-run); an `edge_id` it holds
/// with other content refuses. Returns (rows added, rows already there, generation).
fn move_quarter(
    lake: &Path,
    segment: &str,
    quarter: Quarter,
    years: &[(String, u64)],
) -> Result<(u64, u64, Option<u64>), String> {
    let dir =
        layout::partition_dir(lake, RELATIONS_DATASET, segment).map_err(lake_error(segment))?;
    let current = layout::read_current(&dir).map_err(lake_error(segment))?;
    // The quarter partition's rows (a re-run's), by edge_id → content digest.
    let mut held: HashMap<String, [u8; 32]> = HashMap::new();
    let mut batches: Vec<RecordBatch> = Vec::new();
    let mut lineage: BTreeSet<String> = BTreeSet::new();
    if let Some(generation) = current {
        let outcome = visit_partition(lake, RELATIONS_DATASET, segment, Verify::Sha256, |batch| {
            visit_relation_rows(&batch, |row| {
                held.insert(row.edge_id.to_string(), row_digest(row));
                Ok(())
            })
            .map_err(|e| e.to_string())?;
            batches.push(batch);
            Ok(())
        })
        .map_err(|e| visit_error(segment, e))?;
        if let Some(q) = outcome.quarantined.first() {
            return Err(format!(
                "{segment}: {} did not verify ({})",
                q.path, q.reason
            ));
        }
        let manifest = read_manifest_at(lake, RELATIONS_DATASET, segment, generation)
            .map_err(lake_error(segment))?;
        lineage.extend(manifest.source_revisions().iter().cloned());
    }
    let carried = batches.len();
    let (mut added, mut already) = (0_u64, 0_u64);
    for (year_segment, generation) in years {
        let manifest = read_manifest_at(lake, RELATIONS_DATASET, year_segment, *generation)
            .map_err(lake_error(year_segment))?;
        lineage.extend(manifest.source_revisions().iter().cloned());
        lineage.insert(format!(
            "nport_quarter_migration:v1:{year_segment}@gen{generation}"
        ));
        let outcome = visit_partition(
            lake,
            RELATIONS_DATASET,
            year_segment,
            Verify::Sha256,
            |batch| {
                let mut keep = Vec::with_capacity(batch.num_rows());
                visit_relation_rows(&batch, |row| {
                    let mine = filing_quarter(row.attrs_json) == Some(quarter);
                    let take = mine
                        && match held.get(row.edge_id) {
                            Some(digest) if *digest == row_digest(row) => {
                                already += 1;
                                false
                            }
                            Some(_) => {
                                return Err(stock_domain::error::DomainError::InvalidField {
                                    field: "edge_id".to_string(),
                                    reason: format!(
                                        "{} is already in {segment} with other content",
                                        row.edge_id
                                    ),
                                });
                            }
                            None => true,
                        };
                    keep.push(take);
                    Ok(())
                })
                .map_err(|e| e.to_string())?;
                let mask = BooleanArray::from(keep);
                let kept = filter_record_batch(&batch, &mask).map_err(|e| e.to_string())?;
                if kept.num_rows() > 0 {
                    added += kept.num_rows() as u64;
                    batches.push(kept);
                }
                Ok(())
            },
        )
        .map_err(|e| visit_error(year_segment, e))?;
        if let Some(q) = outcome.quarantined.first() {
            return Err(format!(
                "{year_segment}: {} did not verify ({})",
                q.path, q.reason
            ));
        }
    }
    if batches.len() == carried {
        return Ok((added, already, None));
    }
    validate_relations_batches(&batches).map_err(lake_error(segment))?;
    validate_partition(RELATIONS_DATASET, segment, &batches).map_err(lake_error(segment))?;
    let lineage: Vec<String> = lineage.into_iter().collect();
    let manifest = commit_partition(&CommitRequest {
        root: lake,
        dataset: RELATIONS_DATASET,
        partition: segment,
        batches: &batches,
        schema_version: RELATIONS_V1,
        key_columns: &["edge_id"],
        expected_prev: current.unwrap_or(0),
        writer_id: WRITER,
        source_revisions: &lineage,
        heartbeat_rows: None,
    })
    .map_err(lake_error(segment))?;
    Ok((added, already, Some(manifest.generation())))
}

/// What [`retire`] did: year partition → the retirement, or why it was not retired.
pub type RetireReport = BTreeMap<String, Result<Retired, String>>;

/// Retires every live year partition whose record line has parity at its current generation
/// (module doc) and records it. Any live year partition without such a line: nothing is retired
/// (`Err` with the years).
///
/// # Errors
///
/// The years without parity; the record; a refused retirement (the record keeps those already
/// done).
pub fn retire(lake: &Path, now_ns: i64) -> Result<RetireReport, String> {
    let pending = pending_years(lake)?;
    if !pending.is_empty() {
        return Err(format!(
            "parity not proven for {} — nothing retired",
            pending.join(", ")
        ));
    }
    let mut record = read_record(lake)?;
    let mut report = RetireReport::new();
    for (segment, period, current, retired) in partitions(lake)? {
        let (RelationsPeriod::Year(_), Some(generation)) = (period, current) else {
            continue;
        };
        let label = segment.rsplit('/').next().unwrap_or_default().to_string();
        let Some(line) = record.years.get_mut(&label) else {
            continue;
        };
        if retired {
            if let Some(done) = line.retired {
                report.insert(label, Ok(done));
            }
            continue;
        }
        let successors: Vec<String> = line.targets.keys().cloned().collect();
        let marker = retire_partition(&RetireRequest {
            root: lake,
            dataset: RELATIONS_DATASET,
            partition: &segment,
            generation,
            successors: &successors,
            cause: RetireCause::Moved,
            writer_id: WRITER,
            reason: "rows moved to filing-quarter partitions with per-year parity \
                     (stock-filings nport-quarters migrate)",
            now_ns,
        });
        match marker {
            Ok(marker) => {
                let done = Retired {
                    generation: marker.retired_generation,
                    retired_at_ns: marker.retired_at_ns,
                };
                line.retired = Some(done);
                report.insert(label, Ok(done));
            }
            Err(e) => {
                write_record(lake, &record)?;
                return Err(format!("{segment}: {e}"));
            }
        }
    }
    write_record(lake, &record)?;
    Ok(report)
}
