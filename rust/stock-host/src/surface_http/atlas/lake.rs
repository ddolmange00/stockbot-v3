//! What the lake holds per instrument (`plan/UI.md` §21 "봇은 무엇을 아는가"):
//! the committed `D1` bars under `data/lake/canonical/bars/market=<M>/tf=D1/
//! period=YYYY-MM`, read with sha256 verification through
//! `stock_stream::pipeline::read_committed_bars` — the runner's own daily
//! decode. Per instrument: the first and last trading date with a bar and the
//! number of sessions with one.
//!
//! Daily bars change once a day, so the partition list and each `CURRENT` are
//! looked at every [`LAKE_POLL_US`] at most, and a partition is decoded again
//! only when its generation moved. A partition that fails to read, or whose
//! files are quarantined, is named in `reasons` — its instruments are not
//! counted as bar-less in silence.
//!
//! The newest [`RECENT_PERIODS`] month partitions also keep every row's close
//! with its point-in-time availability, quality and revision ([`DailyClose`])
//! — the relative-strength input of §21.1. Which of them is knowable at a
//! given instant is the reader's decision ([`usable_closes`]), not the lake's.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use stock_domain::lake::LAKE_CANONICAL;
use stock_stream::pipeline::{BARS_DATASET, read_committed_bars};

use crate::surface_http::runtime::local_date;

/// How often the lake is looked at (µs).
pub const LAKE_POLL_US: i64 = 60_000_000;
/// Month partitions whose closes are kept: the rotation model (§21.3) needs
/// warm-up 108 + lag 10 + trailing k 60 + 120 published ≈ 298 sessions, about
/// fourteen months; sixteen leave room for holidays and a month that has just
/// begun (4f 2026-10-08: ≈ +59 MB over five months, measured on the real lake).
pub const RECENT_PERIODS: usize = 16;
/// The quality a close must carry to be used.
pub const HEALTHY: &str = "HEALTHY";

/// One committed daily row of an instrument, as the relative-strength reader
/// needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DailyClose {
    /// Market-local trading date, `YYYYMMDD`.
    pub date: u32,
    /// Close, raw ticks at `scale`.
    pub close: i64,
    /// Decimal places of `close`.
    pub scale: u8,
    /// Instant the bar became knowable.
    pub pit_ns: i64,
    /// `quality == HEALTHY`.
    pub healthy: bool,
    /// Correction revision (`0` = first close).
    pub revision: u32,
}

/// Instrument → its rows, date then revision ascending.
pub type Series = BTreeMap<String, Vec<DailyClose>>;

/// `YYYY-MM-DD` → `YYYYMMDD`.
pub fn date_number(date: &str) -> Option<u32> {
    let digits: String = date.chars().filter(char::is_ascii_digit).collect();
    if digits.len() == 8 {
        digits.parse().ok()
    } else {
        None
    }
}

/// `YYYYMMDD` → `YYYY-MM-DD`.
pub fn date_text(date: u32) -> String {
    format!(
        "{:04}-{:02}-{:02}",
        date / 10_000,
        date / 100 % 100,
        date % 100
    )
}

/// The closes of `rows` knowable at `now_ns` — available by then, the highest
/// revision of each date, and only when that revision is `HEALTHY` — as
/// `(date → close, the earliest availability still in the future)`.
pub fn usable_closes(rows: &[DailyClose], now_ns: i64) -> (BTreeMap<u32, f64>, Option<i64>) {
    let mut best: BTreeMap<u32, DailyClose> = BTreeMap::new();
    let mut pending: Option<i64> = None;
    for row in rows {
        if row.pit_ns > now_ns {
            pending = Some(pending.map_or(row.pit_ns, |p| p.min(row.pit_ns)));
            continue;
        }
        let newer = best
            .get(&row.date)
            .is_none_or(|known| row.revision > known.revision);
        if newer {
            best.insert(row.date, *row);
        }
    }
    let closes = best
        .into_iter()
        .filter(|(_, row)| row.healthy)
        .map(|(date, row)| (date, row.close as f64 / 10f64.powi(i32::from(row.scale))))
        .collect();
    (closes, pending)
}

/// One instrument's daily coverage.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Coverage {
    /// First trading date with a bar.
    pub first: String,
    /// Last trading date with a bar.
    pub last: String,
    /// Sessions with a bar.
    pub sessions: u32,
}

#[derive(Debug)]
struct Partition {
    generation: u64,
    /// instrument → (first, last, sessions) within the month.
    summary: BTreeMap<String, Coverage>,
    /// Every row's close, kept for the newest [`RECENT_PERIODS`] only.
    closes: Option<Series>,
    reason: Option<String>,
}

/// One market's coverage and why part of it may be missing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarketCoverage {
    /// Whether the market's `D1` directory exists.
    pub present: bool,
    /// Month partitions committed.
    pub partitions: usize,
    /// Instrument → coverage.
    pub instruments: BTreeMap<String, Coverage>,
    /// Partitions that could not be (fully) read.
    pub reasons: Vec<String>,
}

/// The lake reader of the atlas.
#[derive(Debug)]
pub struct LakeCoverage {
    root: PathBuf,
    partitions: BTreeMap<(String, String), Partition>,
    last_poll_us: Option<i64>,
    /// Per market (`KR`, `US`).
    pub markets: BTreeMap<String, MarketCoverage>,
    /// `data/lake/canonical`, for `source.files`.
    pub rel: &'static str,
    /// Per market, the closes of the recent partitions (rebuilt when they move).
    pub series: BTreeMap<String, Arc<Series>>,
}

impl LakeCoverage {
    /// A reader over `<repo>/data/lake/canonical`.
    pub fn new(repo_root: &Path) -> LakeCoverage {
        LakeCoverage {
            root: repo_root.join("data").join(LAKE_CANONICAL),
            partitions: BTreeMap::new(),
            last_poll_us: None,
            markets: BTreeMap::new(),
            rel: "data/lake/canonical/bars",
            series: BTreeMap::new(),
        }
    }

    /// Re-reads moved partitions when [`LAKE_POLL_US`] has passed; whether
    /// the coverage or the kept closes changed.
    pub fn refresh(&mut self, now_us: i64) -> bool {
        if self
            .last_poll_us
            .is_some_and(|last| now_us.saturating_sub(last) < LAKE_POLL_US && now_us >= last)
        {
            return false;
        }
        self.last_poll_us = Some(now_us);
        let mut changed = false;
        let mut markets = BTreeMap::new();
        let mut series_moved: Vec<&'static str> = Vec::new();
        for market in ["KR", "US"] {
            let dir = self
                .root
                .join(BARS_DATASET)
                .join(format!("market={market}"))
                .join("tf=D1");
            let mut coverage = MarketCoverage {
                present: dir.is_dir(),
                ..MarketCoverage::default()
            };
            let mut periods: Vec<String> = match std::fs::read_dir(&dir) {
                Ok(entries) => entries
                    .filter_map(Result::ok)
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                    .filter_map(|e| e.file_name().into_string().ok())
                    .filter(|name| name.starts_with("period="))
                    .collect(),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                Err(error) => {
                    coverage
                        .reasons
                        .push(format!("{market} 일봉 폴더를 읽지 못함 — {error}"));
                    Vec::new()
                }
            };
            periods.sort();
            let keep: Vec<(String, String)> = periods
                .iter()
                .map(|p| (market.to_string(), p.clone()))
                .collect();
            let recent: Vec<String> = periods.iter().rev().take(RECENT_PERIODS).cloned().collect();
            let before = self.partitions.len();
            self.partitions
                .retain(|key, _| key.0 != market || keep.contains(key));
            let mut moved = self.partitions.len() != before;
            changed |= moved;
            for ((m, period), partition) in &mut self.partitions {
                if m == market && !recent.contains(period) && partition.closes.take().is_some() {
                    moved = true;
                }
            }
            for period in &periods {
                let partition = format!("market={market}/tf=D1/{period}");
                let current = stock_lake::layout::read_current(&dir.join(period));
                let key = (market.to_string(), period.clone());
                let generation = match current {
                    Ok(Some(generation)) => generation,
                    Ok(None) => continue,
                    Err(error) => {
                        coverage.reasons.push(format!("{partition}: {error}"));
                        continue;
                    }
                };
                let keep_closes = recent.contains(period);
                if self.partitions.get(&key).is_some_and(|p| {
                    p.generation == generation && (!keep_closes || p.closes.is_some())
                }) {
                    continue;
                }
                changed = true;
                moved = true;
                self.partitions.insert(
                    key,
                    read_partition(&self.root, market, &partition, generation, keep_closes),
                );
            }
            if moved || !self.series.contains_key(market) {
                series_moved.push(market);
            }
            for ((m, _), partition) in &self.partitions {
                if m != market {
                    continue;
                }
                coverage.partitions += 1;
                if let Some(reason) = &partition.reason {
                    coverage.reasons.push(reason.clone());
                }
                for (instrument, month) in &partition.summary {
                    let entry = coverage.instruments.entry(instrument.clone()).or_default();
                    if entry.sessions == 0 || month.first < entry.first {
                        entry.first = month.first.clone();
                    }
                    if month.last > entry.last {
                        entry.last = month.last.clone();
                    }
                    entry.sessions += month.sessions;
                }
            }
            markets.insert(market.to_string(), coverage);
        }
        changed |= markets != self.markets;
        self.markets = markets;
        for market in series_moved {
            let mut series = Series::new();
            for ((m, _), partition) in &self.partitions {
                if m != market {
                    continue;
                }
                for (instrument, rows) in partition.closes.iter().flatten() {
                    series
                        .entry(instrument.clone())
                        .or_default()
                        .extend_from_slice(rows);
                }
            }
            for rows in series.values_mut() {
                rows.sort_by_key(|r| (r.date, r.revision));
            }
            let fresh = Arc::new(series);
            if self
                .series
                .get(market)
                .is_none_or(|known| **known != *fresh)
            {
                changed = true;
            }
            self.series.insert(market.to_string(), fresh);
        }
        changed
    }
}

fn read_partition(
    root: &Path,
    market: &str,
    partition: &str,
    generation: u64,
    keep_closes: bool,
) -> Partition {
    let mut summary: BTreeMap<String, (String, String, std::collections::BTreeSet<String>)> =
        BTreeMap::new();
    let mut closes = keep_closes.then(Series::new);
    let (read_generation, reason) = match read_committed_bars(root, partition) {
        Ok(Some(bars)) => {
            for row in &bars.rows {
                let Some(date) = local_date(market, row.ts_ns) else {
                    continue;
                };
                if let (Some(closes), Some(number)) = (closes.as_mut(), date_number(&date)) {
                    closes
                        .entry(row.instrument_id.clone())
                        .or_default()
                        .push(DailyClose {
                            date: number,
                            close: row.close,
                            scale: row.price_scale,
                            pit_ns: row.pit_available_at_ns,
                            healthy: row.quality == HEALTHY,
                            revision: row.revision,
                        });
                }
                let entry = summary
                    .entry(row.instrument_id.clone())
                    .or_insert_with(|| (date.clone(), date.clone(), Default::default()));
                if date < entry.0 {
                    entry.0 = date.clone();
                }
                if date > entry.1 {
                    entry.1 = date.clone();
                }
                entry.2.insert(date);
            }
            let reason = (!bars.quarantined.is_empty()).then(|| {
                format!(
                    "{partition}: 검증 실패 파일 {}개 — {}",
                    bars.quarantined.len(),
                    bars.quarantined.join("; ")
                )
            });
            (bars.generation, reason)
        }
        Ok(None) => (generation, None),
        // Generation 0 never matches a `CURRENT`: a failed read is tried again.
        Err(error) => (0, Some(format!("{partition}: {error}"))),
    };
    Partition {
        generation: read_generation,
        summary: summary
            .into_iter()
            .map(|(id, (first, last, dates))| {
                (
                    id,
                    Coverage {
                        first,
                        last,
                        sessions: u32::try_from(dates.len()).unwrap_or(u32::MAX),
                    },
                )
            })
            .collect(),
        closes,
        reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(date: u32, close: i64, pit_ns: i64, healthy: bool, revision: u32) -> DailyClose {
        DailyClose {
            date,
            close,
            scale: 2,
            pit_ns,
            healthy,
            revision,
        }
    }

    #[test]
    fn a_close_is_used_only_once_knowable_healthy_and_at_its_latest_revision() {
        let rows = [
            row(20260924, 10_000, 10, true, 0),
            // A correction known at 30: from 30 on it replaces the first close.
            row(20260924, 10_100, 30, true, 1),
            // A degraded day is not a close.
            row(20260925, 10_500, 10, false, 0),
            // A bar not yet knowable at 20.
            row(20260926, 11_000, 50, true, 0),
        ];
        let (at_20, pending) = usable_closes(&rows, 20);
        assert_eq!(at_20, BTreeMap::from([(20260924, 100.0)]));
        assert_eq!(pending, Some(30));
        let (at_60, pending) = usable_closes(&rows, 60);
        assert_eq!(
            at_60,
            BTreeMap::from([(20260924, 101.0), (20260926, 110.0)])
        );
        assert_eq!(pending, None);
        assert_eq!(date_text(20260924), "2026-09-24");
        assert_eq!(date_number("2026-09-24"), Some(20260924));
    }
}
