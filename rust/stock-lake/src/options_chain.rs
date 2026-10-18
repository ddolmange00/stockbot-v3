//! The point-in-time reader of `options_chain.v1`
//! (`stock_domain::canonical::OPTIONS_CHAIN_DATASET`, `plan/impl/DESK-1018.md` §5.6): one
//! partition's option observations as the desk's macro panel and index popover read them.
//!
//! # One partition at a time
//!
//! The dataset is partitioned by underlying, source and period
//! (`stock_domain::lake::options_chain_partition_segment` — a month of the exchange's daily rows,
//! a day of the board snapshots). A reader probes a partition's committed generation
//! ([`generation`], a read of `CURRENT` alone) to know when what it holds is stale, and reads
//! the partition with [`read_observations`], every file verified by its sha256 and every row
//! validated again.
//!
//! # Point in time
//!
//! A row is read at a knowledge instant (`cutoff_ns`) when it was knowable by then — its
//! `available_at_ns` and its `ingested_at_ns` plus [`OPTIONS_CHAIN_ADMISSION_DELAY_NS`] both at
//! or before the cutoff — and of an observation's revisions (series, session, snapshot) the
//! highest so knowable. A backfilled session is knowable from the backfill, never from its
//! session.
//!
//! # A series with no row
//!
//! No row means the source stated nothing for that series that session (not listed, or the
//! writer has not reached the session). The reader never fills one in.

use std::collections::BTreeMap;
use std::path::Path;

use chrono::NaiveDate;
use stock_domain::canonical::{OPTIONS_CHAIN_DATASET, visit_options_chain_rows};
use stock_domain::error::DomainError;

use crate::error::LakeError;
use crate::layout;
use crate::reader::{Verify, read_partition};
use crate::schema::domain_err;

/// Grace after a row's commit before a live reader takes it (the `volume_profiles` admission
/// delay).
pub const OPTIONS_CHAIN_ADMISSION_DELAY_NS: i64 = 15 * 60 * 1_000_000_000;

/// `Date32` day 0 (1970-01-01) as chrono's days from the common era.
const EPOCH_DAYS_FROM_CE: i32 = 719_163;

/// One stored observation as read: the series, the source's values as numbers (raw ×
/// 10^-scale, for display — the exact raw value stays in the lake) and the reason of every blank.
#[derive(Clone, Debug, PartialEq)]
pub struct OptionObservation {
    /// The series id (`K200-202611-C-747.5`).
    pub instrument_id: String,
    /// The underlying (`K200`).
    pub underlying: String,
    /// `YYYYMM`.
    pub expiry_month: String,
    /// `CALL` · `PUT`.
    pub right: String,
    /// Strike × 1000.
    pub strike_milli: i64,
    /// The exchange's own code.
    pub exchange_code: Option<String>,
    /// The session (KST trading day).
    pub session: NaiveDate,
    /// `krx_open_api` · `kis_option_board`.
    pub source_id: String,
    /// The snapshot's instant (board rows).
    pub observed_at_ns: Option<i64>,
    /// Daily close / board current price.
    pub close: Option<f64>,
    /// Best bid (board).
    pub bid: Option<f64>,
    /// Best ask (board).
    pub ask: Option<f64>,
    /// Implied volatility, percent as the source states it.
    pub iv: Option<f64>,
    /// Delta (board).
    pub delta: Option<f64>,
    /// The source's theoretical price (board).
    pub theoretical: Option<f64>,
    /// The underlying index the source paired with the row.
    pub underlying_price: Option<f64>,
    /// Contracts traded.
    pub volume: Option<i64>,
    /// Open interest, contracts.
    pub open_interest: Option<i64>,
    /// Column → the code of its blank (`null_reasons`).
    pub null_reasons: BTreeMap<String, String>,
    /// The answer's receipt.
    pub available_at_ns: i64,
    /// `HEALTHY` or `DEGRADED`.
    pub quality: String,
    /// The revision read (the highest knowable at the cutoff).
    pub revision: u32,
}

impl OptionObservation {
    /// The strike in index points.
    #[allow(clippy::cast_precision_loss)]
    pub fn strike(&self) -> f64 {
        self.strike_milli as f64 / 1000.0
    }

    /// Why `column` is blank in this row (`None` when it holds a value).
    pub fn blank_code(&self, column: &str) -> Option<&str> {
        self.null_reasons.get(column).map(String::as_str)
    }
}

/// `raw × 10^-scale` as a display number.
#[allow(clippy::cast_precision_loss)]
fn decimal(raw: Option<i64>, scale: u8) -> Option<f64> {
    raw.map(|raw| raw as f64 / 10_f64.powi(i32::from(scale)))
}

/// The committed generation of one partition (its `CURRENT`, nothing else read); `None` when
/// nothing is committed.
pub fn generation(root: &Path, partition: &str) -> Result<Option<u64>, LakeError> {
    let dir = layout::partition_dir(root, OPTIONS_CHAIN_DATASET, partition)?;
    layout::read_current(&dir)
}

/// The observations of one `partition` of the canonical lake `root` knowable at `cutoff_ns`
/// (module doc), sorted by (session, expiry, strike, right, snapshot). A partition with nothing
/// committed holds nothing. A quarantined file is [`LakeError::DamagedGeneration`]; a row that no
/// longer validates is [`LakeError::InvalidArgument`] naming it — never a skipped row.
pub fn read_observations(
    root: &Path,
    partition: &str,
    cutoff_ns: i64,
) -> Result<Vec<OptionObservation>, LakeError> {
    let outcome = match read_partition(root, OPTIONS_CHAIN_DATASET, partition, Verify::Sha256) {
        Ok(outcome) => outcome,
        Err(LakeError::NotCommitted { .. }) => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    if let Some(bad) = outcome.quarantined.first() {
        return Err(LakeError::DamagedGeneration {
            generation: outcome.generation,
            reason: format!(
                "{OPTIONS_CHAIN_DATASET}/{partition}: {} quarantined file(s) — {} ({})",
                outcome.quarantined.len(),
                bad.path,
                bad.reason
            ),
        });
    }
    // (session, expiry, strike, right, snapshot) → the highest knowable revision
    type Key = (i32, String, i64, String, i64);
    let mut best: BTreeMap<Key, OptionObservation> = BTreeMap::new();
    for batch in &outcome.batches {
        visit_options_chain_rows(batch, |row| {
            let knowable = row.available_at_ns.max(
                row.ingested_at_ns
                    .saturating_add(OPTIONS_CHAIN_ADMISSION_DELAY_NS),
            );
            if knowable > cutoff_ns {
                return Ok(());
            }
            let key: Key = (
                row.session_date,
                row.expiry_month.to_owned(),
                row.strike_milli,
                row.right.to_owned(),
                row.observed_at_ns.unwrap_or(i64::MIN),
            );
            if best
                .get(&key)
                .is_some_and(|held| held.revision >= row.revision)
            {
                return Ok(());
            }
            let session = row
                .session_date
                .checked_add(EPOCH_DAYS_FROM_CE)
                .and_then(NaiveDate::from_num_days_from_ce_opt)
                .ok_or(DomainError::InvalidDate)?;
            let null_reasons = if row.null_reasons.is_empty() {
                BTreeMap::new()
            } else {
                row.null_reasons
                    .split(';')
                    .filter_map(|pair| pair.split_once('='))
                    .map(|(column, code)| (column.to_string(), code.to_string()))
                    .collect()
            };
            let scale = row.decimal_scale;
            best.insert(
                key,
                OptionObservation {
                    instrument_id: row.instrument_id.to_owned(),
                    underlying: row.underlying.to_owned(),
                    expiry_month: row.expiry_month.to_owned(),
                    right: row.right.to_owned(),
                    strike_milli: row.strike_milli,
                    exchange_code: row.exchange_code.map(str::to_owned),
                    session,
                    source_id: row.source_id.to_owned(),
                    observed_at_ns: row.observed_at_ns,
                    close: decimal(row.close_raw, scale),
                    bid: decimal(row.bid_raw, scale),
                    ask: decimal(row.ask_raw, scale),
                    iv: decimal(row.iv_raw, scale),
                    delta: decimal(row.delta_raw, scale),
                    theoretical: decimal(row.theoretical_raw, scale),
                    underlying_price: decimal(row.underlying_raw, scale),
                    volume: row.volume,
                    open_interest: row.open_interest,
                    null_reasons,
                    available_at_ns: row.available_at_ns,
                    quality: row.quality.to_owned(),
                    revision: row.revision,
                },
            );
            Ok(())
        })
        .map_err(|error| domain_err(OPTIONS_CHAIN_DATASET, error))?;
    }
    Ok(best.into_values().collect())
}
