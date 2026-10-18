//! The point-in-time reader of `session_deltas.v1`
//! (`stock_domain::canonical::SESSION_DELTAS_DATASET`, owner decision
//! 2026-10-18): one ticker's stored session volume deltas, for the desk chart's
//! CVD pane on its daily, weekly and monthly bars.
//!
//! # One ticker across years
//!
//! The dataset is partitioned by session year and the ticker's hash bucket
//! (`stock_domain::lake::session_deltas_partition`), so a ticker's range is the
//! one bucket of each year it spans ([`partitions_for`]). The chart probes each
//! partition's committed generation ([`generation`], a read of `CURRENT` alone)
//! to know when what it holds is stale, and reads the ticker's rows of a
//! partition with [`read_ticker`]: only the row groups whose `instrument_id`
//! statistics can hold the ticker are decoded, every file verified by its
//! sha256.
//!
//! # Point in time
//!
//! A row is read at a knowledge instant (`cutoff_ns`) when it was knowable by
//! then — its `available_at_ns` and its `ingested_at_ns` plus
//! [`SESSION_DELTA_ADMISSION_DELAY_NS`] (the `volume_profiles` grace) both at or
//! before the cutoff — and of a (session, method)'s revisions the highest so
//! knowable. A backfilled session is knowable from the backfill, never from its
//! session.
//!
//! # A session with no row
//!
//! No row means no stored delta of that method: the ticker did not trade, the
//! writer has not reached the session, the socket did not cover it (measured),
//! or the writer refused it (a session of two side sources, no minute bars to
//! compare with). The reader never fills one in; the chart decides.

use std::collections::BTreeMap;
use std::path::Path;

use chrono::{Datelike, NaiveDate};
use stock_domain::canonical::{SESSION_DELTAS_DATASET, visit_session_delta_rows};
use stock_domain::error::DomainError;
use stock_domain::lake::session_deltas_partition_segment;
use stock_domain::market::MarketId;

use crate::error::LakeError;
use crate::layout;
use crate::reader::{StringEq, Verify, read_partition_where};
use crate::schema::domain_err;

/// Grace after a row's commit before a live reader takes it (the
/// `volume_profiles` admission delay).
pub const SESSION_DELTA_ADMISSION_DELAY_NS: i64 = 15 * 60 * 1_000_000_000;

/// `Date32` day 0 (1970-01-01) as chrono's days from the common era.
const EPOCH_DAYS_FROM_CE: i32 = 719_163;

/// One stored session delta as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionDelta {
    /// The market-local session.
    pub session: NaiveDate,
    /// `APPROX_BARS` or `MEASURED_FLOW`.
    pub method: String,
    /// `M1` · `M5` (approximate) or `S1` (measured).
    pub resolution: String,
    /// `BAR_POLARITY`, `CCLD_DVSN` or `BIVL_ASVL_DELTA`.
    pub side_source: String,
    /// Buy volume.
    pub buy: i64,
    /// Sell volume.
    pub sell: i64,
    /// Volume of no side.
    pub other: i64,
    /// Highest running `buy − sell` inside the session (≥ 0).
    pub path_high: i64,
    /// Lowest running `buy − sell` inside the session (≤ 0).
    pub path_low: i64,
    /// Bars or seconds folded.
    pub units: u32,
    /// The session's regular-session minute-bar volume (measured: the coverage
    /// is `(buy + sell + other) / bars_volume`).
    pub bars_volume: i64,
    /// First unit's start.
    pub first_unit_ns: i64,
    /// Last unit's start.
    pub last_unit_ns: i64,
    /// Provider id of the input.
    pub source_id: String,
    /// `HEALTHY` or `DEGRADED`.
    pub quality: String,
    /// The revision read (the highest knowable at the cutoff).
    pub revision: u32,
}

/// The partitions (below the dataset) holding `ticker`'s sessions of `market`
/// from `first` to `last`: its bucket of every year the range spans, oldest
/// first. Empty when `first` is after `last`.
pub fn partitions_for(
    market: MarketId,
    ticker: &str,
    first: NaiveDate,
    last: NaiveDate,
) -> Vec<String> {
    if first > last {
        return Vec::new();
    }
    (first.year()..=last.year())
        .map(|year| session_deltas_partition_segment(market.code(), &format!("{year:04}"), ticker))
        .collect()
}

/// The committed generation of one partition (its `CURRENT`, nothing else
/// read); `None` when nothing is committed.
pub fn generation(root: &Path, partition: &str) -> Result<Option<u64>, LakeError> {
    let dir = layout::partition_dir(root, SESSION_DELTAS_DATASET, partition)?;
    layout::read_current(&dir)
}

/// `ticker`'s deltas of one `partition` of the canonical lake `root` knowable at
/// `cutoff_ns` (module doc), sorted by (session, method). A partition with
/// nothing committed holds nothing. The rows come from the one generation
/// `CURRENT` named when the read began (a caller caching by [`generation`] reads
/// again when the probe moves). A quarantined file is
/// [`LakeError::DamagedGeneration`]; a row that no longer validates is
/// [`LakeError::InvalidArgument`] naming it — never a skipped row.
pub fn read_ticker(
    root: &Path,
    partition: &str,
    ticker: &str,
    cutoff_ns: i64,
) -> Result<Vec<SessionDelta>, LakeError> {
    let outcome = match read_partition_where(
        root,
        SESSION_DELTAS_DATASET,
        partition,
        Verify::Sha256,
        StringEq {
            column: "instrument_id",
            value: ticker,
        },
    ) {
        Ok(outcome) => outcome,
        Err(LakeError::NotCommitted { .. }) => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    if let Some(bad) = outcome.quarantined.first() {
        return Err(LakeError::DamagedGeneration {
            generation: outcome.generation,
            reason: format!(
                "{SESSION_DELTAS_DATASET}/{partition}: {} quarantined file(s) — {} ({})",
                outcome.quarantined.len(),
                bad.path,
                bad.reason
            ),
        });
    }
    // (session, method) → the highest knowable revision
    let mut best: BTreeMap<(NaiveDate, String), SessionDelta> = BTreeMap::new();
    for batch in &outcome.batches {
        visit_session_delta_rows(batch, |row| {
            if row.instrument_id != ticker {
                return Ok(());
            }
            let knowable = row.available_at_ns.max(
                row.ingested_at_ns
                    .saturating_add(SESSION_DELTA_ADMISSION_DELAY_NS),
            );
            if knowable > cutoff_ns {
                return Ok(());
            }
            let session = row
                .session_date
                .checked_add(EPOCH_DAYS_FROM_CE)
                .and_then(NaiveDate::from_num_days_from_ce_opt)
                .ok_or(DomainError::InvalidDate)?;
            let key = (session, row.method.to_owned());
            if best
                .get(&key)
                .is_some_and(|held| held.revision >= row.revision)
            {
                return Ok(());
            }
            best.insert(
                key,
                SessionDelta {
                    session,
                    method: row.method.to_owned(),
                    resolution: row.resolution.to_owned(),
                    side_source: row.side_source.to_owned(),
                    buy: row.buy_volume,
                    sell: row.sell_volume,
                    other: row.other_volume,
                    path_high: row.path_high,
                    path_low: row.path_low,
                    units: row.units,
                    bars_volume: row.bars_volume,
                    first_unit_ns: row.first_unit_ns,
                    last_unit_ns: row.last_unit_ns,
                    source_id: row.source_id.to_owned(),
                    quality: row.quality.to_owned(),
                    revision: row.revision,
                },
            );
            Ok(())
        })
        .map_err(|error| domain_err(SESSION_DELTAS_DATASET, error))?;
    }
    Ok(best.into_values().collect())
}
