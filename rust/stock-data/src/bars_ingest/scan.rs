//! Scans over one committed `bars` partition that the backfill jobs plan with
//! (`scripts/ops/backfill_minute_bars.py` `top_turnover`·`held_symbols`,
//! `scripts/ops/backfill_us_daily.py` `other_source_last` and the commit's held-bar map,
//! `scripts/ops/migrate_us_ledgers.py` `first_ts_of_other_sources`).
//!
//! A US daily month partition holds ~6,000 symbols × ~21 sessions; reading it as Python dicts to
//! keep one column per row is what these replace. Rows are visited in the lake's read order
//! (manifest file order, then row order), which decides the ties below exactly as the Python loops
//! did.

use std::collections::{HashMap, HashSet};

/// The columns a scan reads from one row.
#[derive(Clone, Copy, Debug)]
pub struct ScanRow<'a> {
    /// `instrument_id`.
    pub instrument_id: &'a str,
    /// `ts_ns`.
    pub ts_ns: i64,
    /// `price_scale`.
    pub price_scale: i64,
    /// `turnover` ticks.
    pub turnover: Option<i64>,
    /// `quality`.
    pub quality: &'a str,
    /// `source_id`.
    pub source_id: &'a str,
    /// `revision`.
    pub revision: i64,
}

/// `int / 10**scale` as Python's correctly rounded true division.
fn ticks_to_f64(ticks: i64, scale: i64) -> f64 {
    if ticks.unsigned_abs() < (1u64 << 53) && (0..=22).contains(&scale) {
        ticks as f64 / 10f64.powi(scale as i32)
    } else {
        format!("{ticks}e-{scale}").parse().unwrap_or(f64::NAN)
    }
}

/// The turnover ranking of the partition's last session at or before `limit_ns`: every symbol's
/// `HEALTHY` row with a turnover on that session (its highest revision; of equal revisions, the
/// first read), as `(symbol, turnover)`, highest turnover first, then by symbol. `None` when no
/// row is at or before `limit_ns`.
pub fn turnover_ranking<'a>(rows: &[ScanRow<'a>], limit_ns: i64) -> Option<Vec<(String, f64)>> {
    let last = rows
        .iter()
        .map(|r| r.ts_ns)
        .filter(|ts| *ts <= limit_ns)
        .max()?;
    let mut best: HashMap<&str, (i64, f64)> = HashMap::new();
    for row in rows {
        if row.ts_ns != last || row.quality != "HEALTHY" {
            continue;
        }
        let Some(turnover) = row.turnover else {
            continue;
        };
        let value = ticks_to_f64(turnover, row.price_scale);
        if best
            .get(row.instrument_id)
            .is_none_or(|held| row.revision > held.0)
        {
            best.insert(row.instrument_id, (row.revision, value));
        }
    }
    let mut ranked: Vec<(String, f64)> = best
        .into_iter()
        .map(|(s, (_, v))| (s.to_string(), v))
        .collect();
    ranked.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });
    Some(ranked)
}

/// Per instrument, the latest `ts_ns` of a row from any source other than `source_id`.
pub fn last_ts_of_other_sources(
    rows: &[ScanRow<'_>],
    source_id: &str,
    into: &mut HashMap<String, i64>,
) {
    for row in rows {
        if row.source_id == source_id {
            continue;
        }
        let held = into.get(row.instrument_id).copied().unwrap_or(-1);
        if row.ts_ns > held {
            into.insert(row.instrument_id.to_string(), row.ts_ns);
        }
    }
}

/// Per instrument, the earliest `ts_ns` of a row from any source other than `source_id` (the
/// one-shot ledger migration writes its history only in front of it).
pub fn first_ts_of_other_sources(
    rows: &[ScanRow<'_>],
    source_id: &str,
    into: &mut HashMap<String, i64>,
) {
    for row in rows {
        if row.source_id == source_id {
            continue;
        }
        match into.get_mut(row.instrument_id) {
            Some(held) if *held <= row.ts_ns => {}
            Some(held) => *held = row.ts_ns,
            None => {
                into.insert(row.instrument_id.to_string(), row.ts_ns);
            }
        }
    }
}

/// `(instrument_id, ts_ns)` → the source of its last-read row.
pub fn bar_sources(rows: &[ScanRow<'_>]) -> HashMap<(String, i64), String> {
    let mut out = HashMap::with_capacity(rows.len());
    for row in rows {
        out.insert(
            (row.instrument_id.to_string(), row.ts_ns),
            row.source_id.to_string(),
        );
    }
    out
}

/// The instruments with any row.
pub fn instruments(rows: &[ScanRow<'_>]) -> HashSet<String> {
    rows.iter().map(|r| r.instrument_id.to_string()).collect()
}

/// The distinct `source_id`s with any row, sorted.
pub fn sources(rows: &[ScanRow<'_>]) -> Vec<String> {
    let set: std::collections::BTreeSet<&str> = rows.iter().map(|r| r.source_id).collect();
    set.into_iter().map(str::to_string).collect()
}
