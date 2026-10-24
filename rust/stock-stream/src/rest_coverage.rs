//! What the collector's REST minute tape received — the `bars_rest_coverage`
//! dataset (`bars_rest_coverage.v1`, lead 6e 2026-10-14; the input of the
//! feature layer's minute rollups and of the runner's tail reads).
//!
//! The tape writes only traded minutes to `bars_rest` (`crate::tape`, "A minute
//! is complete, or it is not written"): a minute with no row is either a
//! minute nobody traded or a minute the tape had not received yet. The tape
//! told them apart in memory (`LaneMark::last_seen_end_ns`), but that lived
//! only in the health snapshot, which no replay reads. This dataset states it
//! in the lake.
//!
//! # A row
//!
//! One statement of one instrument's lane, keyed by (`instrument_id`,
//! `revision`):
//!
//! * `through_end_ns` — the end of the newest complete minute the lane has
//!   received, every minute from the session's regular open through it
//!   received: a first contact pages back to the open before it goes live, and
//!   a live lane pages back to the newest minute it holds (`crate::tape`, the
//!   paging floor), so a live lane's minutes are contiguous. It is stated only
//!   when it passes the lane's newest bar end — a zero-volume tail (lead 6e
//!   2026-10-14): a bar already proves its own minute and every one before it
//!   received, so a liquid instrument writes almost no row and the live lane's
//!   lake writes do not double. Only a live lane (held from the open) states
//!   coverage.
//! * `pit_available_at_ns` / `ingested_at_ns` — the receipt of the page that
//!   proved it: the clock of the `bars.v2` rows of the same page.
//! * `revision` — each later `through_end_ns` of the instrument is the next;
//!   the same or an earlier one is no statement. A reader at decision time `t`
//!   takes, per instrument, the highest revision with `pit_available_at_ns <=
//!   t` ([`rows_as_of`]).
//!
//! # Reading it
//!
//! Received through at decision time `t` ([`received_through`]) = the later of
//! the instrument's newest `bars_rest` / `bars_rest_ext` bar end and its newest
//! statement's `through_end_ns` ([`rows_as_of`]), each received by `t`
//! (`pit_available_at_ns <= t`). A minute ending at or before it with no bar
//! was received and nobody traded; a minute after it was not received yet. An
//! instrument with neither has nothing received stated — never "no trade".
//!
//! # Where and when
//!
//! `bars_rest_coverage/market=<M>/tf=M1/date=<D>/bucket=<NN>` — the bucket of
//! the instrument's `bars_rest` partition ([`rest_coverage_partition`]). The
//! tape puts a poll's statement in the same batch as the poll's bars
//! (`crate::tape::TapeBatch::coverage`), and the collector commits it after
//! them (`crate::collector::commit_tape_batch`): a reader never sees coverage
//! whose bars are not committed — coverage may lag its bars (a failed commit),
//! never lead them. A generation is a snapshot of the session's statements
//! (every revision), seeded from the committed one on first touch, so a
//! restart is an uninterrupted run.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{Array, ArrayRef, Int64Array, RecordBatch, StringArray, UInt32Array};
use serde::{Deserialize, Serialize};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake::bars_partition_bucketed;
use stock_domain::market::MarketId;
use stock_lake::commit::{CommitRequest, commit_partition_recovering};
use stock_lake::layout;
use stock_lake::reader::{Verify, read_manifest_at, read_partition};
use stock_lake::schema::bars_rest_coverage_schema_v1;
pub use stock_lake::schema::{BARS_REST_COVERAGE_DATASET, BARS_REST_COVERAGE_V1};

use crate::error::StreamError;

/// Commit key of `bars_rest_coverage.v1`.
pub const REST_COVERAGE_COMMIT_KEY: [&str; 2] = ["instrument_id", "revision"];

/// What one poll of one live lane proved (module doc, "A row"): the tape's
/// statement, before the writer numbers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestCoverage {
    /// The instrument.
    pub instrument_id: String,
    /// Its market code (`KR` / `US`).
    pub market: String,
    /// The end of the newest complete minute received, from the open on.
    pub through_end_ns: i64,
    /// The receipt of the page that proved it.
    pub received_ns: i64,
}

/// One instrument's statements of one partition, in a tape batch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestCoverageUnit {
    /// The partition below [`BARS_REST_COVERAGE_DATASET`] (the instrument's
    /// `bars_rest` partition path).
    pub partition: String,
    /// The statements, in the order the tape made them.
    pub statements: Vec<RestCoverage>,
}

/// One committed coverage row, in the column order of `bars_rest_coverage.v1`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestCoverageRow {
    /// The instrument.
    pub instrument_id: String,
    /// Its market code (`KR` / `US`).
    pub market: String,
    /// The end of the newest complete minute received, from the open on.
    pub through_end_ns: i64,
    /// When a reader may first use it (the page's receipt).
    pub pit_available_at_ns: i64,
    /// When it was received (the page's receipt).
    pub ingested_at_ns: i64,
    /// [`crate::tape::TAPE_SOURCE_ID`].
    pub source_id: String,
    /// The instrument's statement number: each later `through_end_ns` is the next.
    pub revision: u32,
}

impl RestCoverageRow {
    /// The row contract.
    fn check(&self) -> Result<(), StreamError> {
        let bad = |reason: &str| StreamError::RestCoverageRow {
            reason: format!(
                "{} revision {}: {reason}",
                self.instrument_id, self.revision
            ),
        };
        if self.instrument_id.trim().is_empty() || self.market.trim().is_empty() {
            return Err(bad("blank instrument or market"));
        }
        if self.through_end_ns > self.pit_available_at_ns {
            return Err(bad("covers minutes past the receipt that proved it"));
        }
        if self.ingested_at_ns < self.pit_available_at_ns {
            return Err(bad("ingested before it was available"));
        }
        Ok(())
    }
}

/// The partition of `instrument_id`'s coverage on `market` for `date_iso`: its
/// `bars_rest` partition path (module doc, "Where and when").
///
/// # Errors
///
/// As [`bars_partition_bucketed`] and [`layout::from_domain_partition`].
pub fn rest_coverage_partition(
    market: MarketId,
    date_iso: &str,
    instrument_id: &str,
    buckets: u16,
) -> Result<String, StreamError> {
    let domain = bars_partition_bucketed(market, Timeframe::M1, date_iso, instrument_id, buckets)?;
    Ok(layout::from_domain_partition(
        crate::pipeline::BARS_DATASET,
        &domain,
    )?)
}

/// What a reader at `decision_ns` may use (module doc, "A row"): per
/// instrument, its highest revision received at or before `decision_ns`.
pub fn rows_as_of(rows: &[RestCoverageRow], decision_ns: i64) -> BTreeMap<String, RestCoverageRow> {
    let mut latest: BTreeMap<String, RestCoverageRow> = BTreeMap::new();
    for row in rows
        .iter()
        .filter(|row| row.pit_available_at_ns <= decision_ns)
    {
        match latest.get(&row.instrument_id) {
            Some(held) if held.revision >= row.revision => {}
            _ => {
                latest.insert(row.instrument_id.clone(), row.clone());
            }
        }
    }
    latest
}

/// Received through (module doc, "Reading it"): the later of the instrument's
/// newest bar end and its newest coverage statement, both already filtered to
/// what was received by the decision; `None` = nothing received stated.
pub fn received_through(
    newest_bar_end_ns: Option<i64>,
    coverage: Option<&RestCoverageRow>,
) -> Option<i64> {
    newest_bar_end_ns.max(coverage.map(|row| row.through_end_ns))
}

fn rows_to_batch<'a>(
    rows: impl ExactSizeIterator<Item = &'a RestCoverageRow>,
) -> Result<RecordBatch, StreamError> {
    let count = rows.len();
    let mut instrument = Vec::with_capacity(count);
    let mut market = Vec::with_capacity(count);
    let mut through = Vec::with_capacity(count);
    let mut available = Vec::with_capacity(count);
    let mut ingested = Vec::with_capacity(count);
    let mut source = Vec::with_capacity(count);
    let mut revision = Vec::with_capacity(count);
    for row in rows {
        row.check()?;
        instrument.push(row.instrument_id.clone());
        market.push(row.market.clone());
        through.push(row.through_end_ns);
        available.push(row.pit_available_at_ns);
        ingested.push(row.ingested_at_ns);
        source.push(row.source_id.clone());
        revision.push(row.revision);
    }
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(instrument)),
        Arc::new(StringArray::from(market)),
        Arc::new(Int64Array::from(through)),
        Arc::new(Int64Array::from(available)),
        Arc::new(Int64Array::from(ingested)),
        Arc::new(StringArray::from(source)),
        Arc::new(UInt32Array::from(revision)),
    ];
    Ok(RecordBatch::try_new(
        Arc::new(bars_rest_coverage_schema_v1()),
        columns,
    )?)
}

fn batch_to_rows(batch: &RecordBatch) -> Result<Vec<RestCoverageRow>, StreamError> {
    fn column<'a, T: Array + 'static>(
        batch: &'a RecordBatch,
        name: &str,
    ) -> Result<&'a T, StreamError> {
        batch
            .column_by_name(name)
            .and_then(|column| column.as_any().downcast_ref::<T>())
            .ok_or_else(|| StreamError::RestCoverageRow {
                reason: format!("committed batch has no usable column {name:?}"),
            })
    }
    let instrument = column::<StringArray>(batch, "instrument_id")?;
    let market = column::<StringArray>(batch, "market")?;
    let through = column::<Int64Array>(batch, "through_end_ns")?;
    let available = column::<Int64Array>(batch, "pit_available_at_ns")?;
    let ingested = column::<Int64Array>(batch, "ingested_at_ns")?;
    let source = column::<StringArray>(batch, "source_id")?;
    let revision = column::<UInt32Array>(batch, "revision")?;
    let mut rows = Vec::with_capacity(batch.num_rows());
    for index in 0..batch.num_rows() {
        let row = RestCoverageRow {
            instrument_id: instrument.value(index).to_string(),
            market: market.value(index).to_string(),
            through_end_ns: through.value(index),
            pit_available_at_ns: available.value(index),
            ingested_at_ns: ingested.value(index),
            source_id: source.value(index).to_string(),
            revision: revision.value(index),
        };
        row.check()?;
        rows.push(row);
    }
    Ok(rows)
}

/// Reads the committed generation of a `bars_rest_coverage` partition (every
/// revision; [`rows_as_of`] picks what a decision may use). `Ok(None)` =
/// nothing committed there.
///
/// # Errors
///
/// A lake failure, another schema, a row that breaks the contract, a file
/// that did not verify.
pub fn read_committed_rest_coverage(
    root: &Path,
    partition: &str,
) -> Result<Option<(u64, Vec<RestCoverageRow>)>, StreamError> {
    let partition_dir = layout::partition_dir(root, BARS_REST_COVERAGE_DATASET, partition)?;
    if layout::read_current(&partition_dir)?.is_none() {
        return Ok(None);
    }
    let outcome = read_partition(root, BARS_REST_COVERAGE_DATASET, partition, Verify::Sha256)?;
    if !outcome.quarantined.is_empty() {
        return Err(StreamError::RestCoverageRow {
            reason: format!(
                "partition {partition} generation {} has {} unreadable file(s)",
                outcome.generation,
                outcome.quarantined.len()
            ),
        });
    }
    let manifest = read_manifest_at(
        root,
        BARS_REST_COVERAGE_DATASET,
        partition,
        outcome.generation,
    )?;
    if manifest.schema_version() != BARS_REST_COVERAGE_V1 {
        return Err(StreamError::RestCoverageRow {
            reason: format!(
                "partition {partition} generation {} is {}; this decoder reads {BARS_REST_COVERAGE_V1}",
                outcome.generation,
                manifest.schema_version()
            ),
        });
    }
    let mut rows = Vec::new();
    for batch in &outcome.batches {
        rows.append(&mut batch_to_rows(batch)?);
    }
    Ok(Some((outcome.generation, rows)))
}

#[derive(Debug, Default)]
struct RestCoveragePartition {
    generation: u64,
    rows: BTreeMap<(String, u32), RestCoverageRow>,
}

impl RestCoveragePartition {
    /// The instrument's newest committed statement.
    fn latest(&self, instrument: &str) -> Option<&RestCoverageRow> {
        self.rows
            .range((instrument.to_string(), 0)..=(instrument.to_string(), u32::MAX))
            .next_back()
            .map(|(_, row)| row)
    }
}

/// Commits the tape's coverage statements, partition by partition (the
/// `CoverageWriter` rules: a generation is a snapshot seeded from the committed
/// one on first touch; a published revision is never overwritten — a statement
/// that does not move an instrument's `through_end_ns` forward is nothing, one
/// that does is the next revision). Synchronous `std::fs`: the caller keeps it
/// off the reactor.
#[derive(Debug)]
pub struct RestCoverageWriter {
    root: PathBuf,
    writer_id: String,
    source_id: &'static str,
    partitions: BTreeMap<String, RestCoveragePartition>,
}

impl RestCoverageWriter {
    /// Binds a writer identity to a lake root (`data/lake/canonical`).
    pub fn new(root: impl Into<PathBuf>, writer_id: impl Into<String>) -> RestCoverageWriter {
        RestCoverageWriter {
            root: root.into(),
            writer_id: writer_id.into(),
            source_id: crate::tape::TAPE_SOURCE_ID,
            partitions: BTreeMap::new(),
        }
    }

    /// Merges `unit`'s statements into its partition and commits the partition
    /// when one moved an instrument forward. Returns the rows appended.
    ///
    /// # Errors
    ///
    /// A row that breaks the contract, a committed generation that does not
    /// read, a lake failure.
    pub fn commit(&mut self, unit: &RestCoverageUnit) -> Result<u64, StreamError> {
        self.load(&unit.partition)?;
        let Some(state) = self.partitions.get_mut(&unit.partition) else {
            return Err(StreamError::RestCoverageRow {
                reason: format!("partition {} vanished after load", unit.partition),
            });
        };
        let mut appended = 0_u64;
        for statement in &unit.statements {
            let revision = match state.latest(&statement.instrument_id) {
                Some(held) if held.through_end_ns >= statement.through_end_ns => continue,
                Some(held) => held.revision.saturating_add(1),
                None => 0,
            };
            let row = RestCoverageRow {
                instrument_id: statement.instrument_id.clone(),
                market: statement.market.clone(),
                through_end_ns: statement.through_end_ns,
                pit_available_at_ns: statement.received_ns,
                ingested_at_ns: statement.received_ns,
                source_id: self.source_id.to_string(),
                revision,
            };
            row.check()?;
            state
                .rows
                .insert((statement.instrument_id.clone(), revision), row);
            appended += 1;
        }
        if appended == 0 {
            return Ok(0);
        }
        let batches = [rows_to_batch(state.rows.values())?];
        let manifest = commit_partition_recovering(&CommitRequest {
            root: &self.root,
            dataset: BARS_REST_COVERAGE_DATASET,
            partition: &unit.partition,
            batches: &batches,
            schema_version: BARS_REST_COVERAGE_V1,
            key_columns: &REST_COVERAGE_COMMIT_KEY,
            expected_prev: state.generation,
            writer_id: &self.writer_id,
            source_revisions: &[],
            heartbeat_rows: None,
        })?;
        state.generation = manifest.generation();
        Ok(appended)
    }

    fn load(&mut self, partition: &str) -> Result<(), StreamError> {
        if self.partitions.contains_key(partition) {
            return Ok(());
        }
        let mut state = RestCoveragePartition::default();
        if let Some((generation, rows)) = read_committed_rest_coverage(&self.root, partition)? {
            state.generation = generation;
            for row in rows {
                state
                    .rows
                    .insert((row.instrument_id.clone(), row.revision), row);
            }
        }
        self.partitions.insert(partition.to_string(), state);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: i64 = 60_000_000_000;

    fn row(instrument: &str, through: i64, at: i64, revision: u32) -> RestCoverageRow {
        RestCoverageRow {
            instrument_id: instrument.to_string(),
            market: "KR".to_string(),
            through_end_ns: through,
            pit_available_at_ns: at,
            ingested_at_ns: at,
            source_id: "kis-rest".to_string(),
            revision,
        }
    }

    #[test]
    fn a_reader_takes_the_newest_statement_received_by_its_instant() {
        let rows = [
            row("A", 5 * MINUTE, 5 * MINUTE + 2, 0),
            row("A", 6 * MINUTE, 6 * MINUTE + 2, 1),
            row("B", 6 * MINUTE, 6 * MINUTE + 3, 0),
        ];
        let at = rows_as_of(&rows, 6 * MINUTE + 2);
        assert_eq!(at["A"].through_end_ns, 6 * MINUTE);
        assert!(!at.contains_key("B"), "B was received after the instant");
        let earlier = rows_as_of(&rows, 6 * MINUTE);
        assert_eq!(earlier["A"].through_end_ns, 5 * MINUTE);
    }

    #[test]
    fn received_through_is_the_later_of_the_bars_and_the_coverage() {
        let tail = row("A", 7 * MINUTE, 7 * MINUTE + 2, 0);
        assert_eq!(
            received_through(Some(5 * MINUTE), Some(&tail)),
            Some(7 * MINUTE)
        );
        assert_eq!(
            received_through(Some(8 * MINUTE), Some(&tail)),
            Some(8 * MINUTE)
        );
        assert_eq!(received_through(Some(5 * MINUTE), None), Some(5 * MINUTE));
        assert_eq!(received_through(None, Some(&tail)), Some(7 * MINUTE));
        assert_eq!(received_through(None, None), None);
    }

    #[test]
    fn a_statement_past_its_receipt_is_refused() {
        assert!(row("A", 7 * MINUTE, 6 * MINUTE, 0).check().is_err());
        assert!(row("A", 6 * MINUTE, 6 * MINUTE, 0).check().is_ok());
    }
}
