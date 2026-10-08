//! Point-in-time market caps for the rotation's group weights (`plan/UI.md`
//! §21.3 C, 97 2026-10-09): the KRX daily boards the analysis job and its
//! backfill (`scripts/ops/data_jobs/krx_cap_backfill.py`) put in the analysis
//! lake — `instrument_reference`, `market=KR`, source `krx_openapi_daily`,
//! one row per instrument and board date. The cap is that board date's value;
//! the row's `available_at` is when it was received (a backfill receives the
//! past late), which a reader states rather than hides.
//!
//! Kept per instrument as `(board date, cap)` at the highest revision of each
//! date, a positive cap only, with the set of board dates (a date with any
//! row). The partitions are read again only when one of their `CURRENT`
//! generations moved, looked at every [`LAKE_POLL_US`] at most, and only the
//! newest [`RECENT_PERIODS`] months — the rotation's axis.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use stock_lake::analysis_schema::{INSTRUMENT_REFERENCE_DATASET, REFERENCE_NUMBER_COLUMNS};

use super::lake::{LAKE_POLL_US, RECENT_PERIODS};
use super::supply::generations;

/// The source whose rows carry a KRX board's caps.
pub const KRX_DAILY: &str = "krx_openapi_daily";

/// One market's point-in-time caps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CapSet {
    /// Instrument code → `(YYYYMMDD, cap)`, date ascending.
    pub caps: BTreeMap<String, Vec<(u32, f64)>>,
    /// Board dates with any row (`YYYYMMDD`).
    pub days: BTreeSet<u32>,
    /// Why nothing could be read.
    pub blank: Option<String>,
}

impl CapSet {
    /// The cap of `code` on board date `day`, if that board gave one.
    pub fn on(&self, code: &str, day: u32) -> Option<f64> {
        let rows = self.caps.get(code)?;
        rows.binary_search_by_key(&day, |r| r.0).ok().map(|i| rows[i].1)
    }

    /// Whether every one of `days` has a board.
    pub fn covers(&self, days: &[u32]) -> bool {
        !days.is_empty() && days.iter().all(|d| self.days.contains(d))
    }
}

/// `YYYY-MM-DD` days-since-epoch → `YYYYMMDD`.
fn yyyymmdd(days: i32) -> Option<u32> {
    let d = stock_analysis::time::date_of(days)?;
    let text = d.format("%Y%m%d").to_string();
    text.parse().ok()
}

/// Builds the set from reference rows (other sources and markets are skipped).
pub fn cap_set(rows: &[stock_analysis::staging::ReferenceRow]) -> CapSet {
    let cap_at = REFERENCE_NUMBER_COLUMNS.iter().position(|c| *c == "market_cap");
    let mut best: BTreeMap<(String, u32), (u32, Option<f64>)> = BTreeMap::new();
    for row in rows {
        if row.source_id != KRX_DAILY || row.market != "KR" {
            continue;
        }
        let Some(day) = yyyymmdd(row.as_of_date) else {
            continue;
        };
        let cap = cap_at
            .and_then(|i| row.numbers.get(i).copied().flatten())
            .filter(|c| c.is_finite() && *c > 0.0);
        let key = (row.instrument_id.clone(), day);
        match best.get(&key) {
            Some((revision, _)) if *revision >= row.revision => {}
            _ => {
                best.insert(key, (row.revision, cap));
            }
        }
    }
    let mut out = CapSet::default();
    for ((code, day), (_, cap)) in best {
        out.days.insert(day);
        if let Some(cap) = cap {
            out.caps.entry(code).or_default().push((day, cap));
        }
    }
    out
}

/// Reads the KR caps from `<repo>/data/lake/analysis`, keeping them until a generation moves.
#[derive(Debug)]
pub struct CapReader {
    lake: PathBuf,
    key: Option<Result<Vec<(String, u64)>, String>>,
    last_poll_us: Option<i64>,
    /// The current set.
    pub set: Arc<CapSet>,
}

impl CapReader {
    /// A reader over `<repo>/data/lake/analysis`; nothing is read until [`CapReader::poll`].
    pub fn new(repo_root: &Path) -> CapReader {
        CapReader {
            lake: repo_root.join("data").join("lake").join("analysis"),
            key: None,
            last_poll_us: None,
            set: Arc::new(CapSet::default()),
        }
    }

    /// The newest [`RECENT_PERIODS`] month partitions and their generations.
    fn current_key(&self) -> Result<Vec<(String, u64)>, String> {
        let dir = self.lake.join(INSTRUMENT_REFERENCE_DATASET).join("market=KR");
        let mut all = generations(&dir)?;
        let keep = all.len().saturating_sub(RECENT_PERIODS);
        Ok(all.split_off(keep))
    }

    /// Looks at the lake when due; `true` when the set changed.
    pub fn poll(&mut self, now_us: i64) -> bool {
        let due = self
            .last_poll_us
            .is_none_or(|last| now_us < last || now_us - last >= LAKE_POLL_US);
        if !due {
            return false;
        }
        self.last_poll_us = Some(now_us);
        let key = self.current_key();
        if self.key.as_ref() == Some(&key) {
            return false;
        }
        let set = match &key {
            Err(error) => CapSet {
                blank: Some(format!("분석 lake 시총을 읽지 못함 — {error}")),
                ..CapSet::default()
            },
            Ok(partitions) if partitions.is_empty() => CapSet {
                blank: Some("분석 lake 에 국장 instrument_reference 파티션 없음".to_string()),
                ..CapSet::default()
            },
            Ok(partitions) => {
                let months: Vec<String> = partitions
                    .iter()
                    .filter_map(|(name, _)| name.strip_prefix("period=").map(str::to_string))
                    .collect();
                match stock_analysis::compute::read_references(&self.lake, "KR", &months) {
                    Ok(rows) => cap_set(&rows),
                    Err(error) => CapSet {
                        blank: Some(format!("분석 lake 시총을 읽지 못함 — {error}")),
                        ..CapSet::default()
                    },
                }
            }
        };
        self.key = Some(key);
        let changed = *self.set != set;
        self.set = Arc::new(set);
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_analysis::staging::ReferenceRow;
    use stock_lake::analysis_schema::REFERENCE_TEXT_COLUMNS;

    fn row(code: &str, day: &str, source: &str, cap: Option<f64>, revision: u32) -> ReferenceRow {
        let mut numbers = vec![None; REFERENCE_NUMBER_COLUMNS.len()];
        let at = REFERENCE_NUMBER_COLUMNS.iter().position(|c| *c == "market_cap").unwrap();
        numbers[at] = cap;
        ReferenceRow {
            instrument_id: code.into(),
            market: "KR".into(),
            as_of_date: stock_analysis::time::parse_date(day).unwrap(),
            source_id: source.into(),
            source_revision: format!("{source}:{day}:{revision}"),
            texts: vec![None; REFERENCE_TEXT_COLUMNS.len()],
            numbers,
            shares_basis: None,
            shares_as_of: None,
            equity_as_of: None,
            available_at_ns: Some(1),
            ingested_at_ns: 1,
            quality: "HEALTHY".into(),
            revision,
        }
    }

    #[test]
    fn the_latest_revision_of_each_board_date_counts_and_a_board_without_a_cap_still_covers() {
        let set = cap_set(&[
            row("005930", "2025-06-02", KRX_DAILY, Some(400.0), 0),
            row("005930", "2025-06-02", KRX_DAILY, Some(410.0), 1),
            row("005930", "2025-06-04", KRX_DAILY, Some(420.0), 0),
            // No cap that day (null or 0) — the board still covers the date.
            row("000020", "2025-06-03", KRX_DAILY, Some(0.0), 0),
            // Another source is not a KRX board.
            row("005930", "2025-06-03", "kis_value_master", Some(999.0), 0),
        ]);
        assert_eq!(set.on("005930", 20_250_602), Some(410.0));
        assert_eq!(set.on("005930", 20_250_603), None);
        assert_eq!(set.on("000020", 20_250_603), None);
        assert!(set.covers(&[20_250_602, 20_250_603, 20_250_604]));
        assert!(!set.covers(&[20_250_602, 20_250_605]));
        assert!(!set.covers(&[]));
    }
}
