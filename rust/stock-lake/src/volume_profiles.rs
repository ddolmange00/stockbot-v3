//! The point-in-time reader of `volume_profiles.v1`
//! (`stock_domain::canonical::VOLUME_PROFILES_DATASET`, STR-32 §1-1 E2): the
//! stored session profiles of the tickers a consumer asks, for a range of
//! sessions, read from the month partitions the range spans.
//!
//! # Point in time
//!
//! A row is read at a knowledge instant (`cutoff_ns`) when it was knowable by
//! then — its `available_at_ns` and its `ingested_at_ns` plus
//! [`VOLUME_PROFILE_ADMISSION_DELAY_NS`] (the `daily_values` grace) both at or
//! before the cutoff — and of a session's revisions the highest so knowable.
//! A backfilled session is knowable from the backfill, never from its session.
//!
//! # A session with no row
//!
//! No row means no stored profile: the ticker did not trade, the writer has
//! not reached the session, or it never asked the ticker. The reader never
//! fills one in; the consumer decides (the level engine builds a `D1` proxy
//! for a stretch with none, flagged `VP_FROM_D1`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use chrono::{Datelike, NaiveDate};
use stock_domain::canonical::{VOLUME_PROFILES_DATASET, visit_volume_profile_rows};
use stock_domain::lake::canonical_partition_segment;
use stock_domain::market::MarketId;

use crate::layout;
use crate::reader::{Verify, read_partition};

/// Grace after a row's commit before a live reader takes it (the
/// `daily_values` admission delay).
pub const VOLUME_PROFILE_ADMISSION_DELAY_NS: i64 = 15 * 60 * 1_000_000_000;

/// One stored session profile as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionProfile {
    /// The market-local session.
    pub session: NaiveDate,
    /// The revision read (the highest knowable at the cutoff).
    pub revision: u32,
    /// `M1` or `M5`.
    pub bar_source: String,
    /// Scale of the grid's prices.
    pub price_scale: u8,
    /// Bin width in raw ticks.
    pub bin_width: i64,
    /// Index of `volumes[0]`.
    pub first_bin: i64,
    /// Volume per bin from `first_bin` up.
    pub volumes: Vec<i64>,
    /// Σ `volumes`.
    pub total_volume: i64,
    /// Bars folded in.
    pub session_bars: u32,
    /// First and last bar starts.
    pub first_bar_ns: i64,
    /// Last bar start.
    pub last_bar_ns: i64,
    /// `HEALTHY` or `DEGRADED`.
    pub quality: String,
    /// Provider id of the bars.
    pub source_id: String,
}

/// The profiles read: ticker → its sessions, oldest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileWindow {
    /// Ticker → sessions ascending.
    pub profiles: BTreeMap<String, Vec<SessionProfile>>,
    /// `(partition, generation)` read.
    pub read: Vec<(String, u64)>,
}

/// `market=<M>/period=<YYYY-MM>` of every month from `first` to `last`.
fn months(market: MarketId, first: NaiveDate, last: NaiveDate) -> Vec<String> {
    let mut out = Vec::new();
    let (mut y, mut m) = (first.year(), first.month());
    while (y, m) <= (last.year(), last.month()) {
        out.push(canonical_partition_segment(
            market.code(),
            &format!("{y:04}-{m:02}"),
        ));
        (y, m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    }
    out
}

/// Reads the profiles of `tickers` (`None` = every ticker of the partitions)
/// for the sessions `first..=last` of `market` at `cutoff_ns` from the
/// canonical lake `root` (module doc). A month without a committed partition
/// holds nothing; a quarantined file or a `CURRENT` that moves during the read
/// is an error naming the partition.
pub fn read_profiles(
    root: &Path,
    market: MarketId,
    tickers: Option<&[&str]>,
    first: NaiveDate,
    last: NaiveDate,
    cutoff_ns: i64,
) -> Result<ProfileWindow, String> {
    if first > last {
        return Err(format!("first session {first} is after the last {last}"));
    }
    let only: Option<BTreeSet<&str>> = tickers.map(|t| t.iter().copied().collect());
    let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).ok_or("the epoch")?;
    let mut window = ProfileWindow::default();
    // ticker → session → the highest knowable revision
    let mut best: BTreeMap<String, BTreeMap<NaiveDate, SessionProfile>> = BTreeMap::new();
    for partition in months(market, first, last) {
        let what = |error: String| format!("{VOLUME_PROFILES_DATASET}/{partition}: {error}");
        let dir = layout::partition_dir(root, VOLUME_PROFILES_DATASET, &partition)
            .map_err(|e| what(e.to_string()))?;
        let Some(current) = layout::read_current(&dir).map_err(|e| what(e.to_string()))? else {
            continue;
        };
        let outcome = read_partition(root, VOLUME_PROFILES_DATASET, &partition, Verify::Sha256)
            .map_err(|e| what(e.to_string()))?;
        if let Some(bad) = outcome.quarantined.first() {
            return Err(what(format!(
                "{} quarantined file(s) in generation {} — {} ({})",
                outcome.quarantined.len(),
                outcome.generation,
                bad.path,
                bad.reason
            )));
        }
        if outcome.generation != current {
            return Err(what(format!(
                "CURRENT moved from {current} to {} while read",
                outcome.generation
            )));
        }
        window.read.push((partition.clone(), outcome.generation));
        for batch in &outcome.batches {
            visit_volume_profile_rows(batch, |row| {
                if only
                    .as_ref()
                    .is_some_and(|o| !o.contains(row.instrument_id))
                {
                    return Ok(());
                }
                let knowable = row.available_at_ns.max(
                    row.ingested_at_ns
                        .saturating_add(VOLUME_PROFILE_ADMISSION_DELAY_NS),
                );
                if knowable > cutoff_ns {
                    return Ok(());
                }
                let Some(session) = u64::try_from(row.session_date)
                    .ok()
                    .and_then(|days| epoch.checked_add_days(chrono::Days::new(days)))
                else {
                    return Ok(());
                };
                if session < first || session > last {
                    return Ok(());
                }
                let slot = best.entry(row.instrument_id.to_owned()).or_default();
                if slot
                    .get(&session)
                    .is_some_and(|held| held.revision >= row.revision)
                {
                    return Ok(());
                }
                slot.insert(
                    session,
                    SessionProfile {
                        session,
                        revision: row.revision,
                        bar_source: row.bar_source.to_owned(),
                        price_scale: row.price_scale,
                        bin_width: row.bin_width,
                        first_bin: row.first_bin,
                        volumes: row.volumes.to_vec(),
                        total_volume: row.total_volume,
                        session_bars: row.session_bars,
                        first_bar_ns: row.first_bar_ns,
                        last_bar_ns: row.last_bar_ns,
                        quality: row.quality.to_owned(),
                        source_id: row.source_id.to_owned(),
                    },
                );
                Ok(())
            })
            .map_err(|e| what(e.to_string()))?;
        }
    }
    window.profiles = best
        .into_iter()
        .map(|(ticker, sessions)| (ticker, sessions.into_values().collect()))
        .collect();
    Ok(window)
}
