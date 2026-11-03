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
//!
//! The months that moved are decoded [`DECODE_THREADS`] at a time: a cold start
//! decodes every month of both markets, and each lands under its own key, so
//! what the reader holds is the same however the decodes interleave.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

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
/// Month partitions decoded at once (2026-10-29: the desk's first tick decoded
/// all 404 `D1` months of both markets — ~400 MB of parquet, each verified and
/// decoded whole — one after another, and its atlas took 104–163 s). Bounded:
/// the runner shares the machine, and a US month is ~150 k rows decoded at once.
pub const DECODE_THREADS: usize = 2;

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

/// One instrument's bars within one month: its first and last trading date (`YYYYMMDD`) and how
/// many sessions — what [`Coverage`] sums over the months, kept as numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MonthCoverage {
    first: u32,
    last: u32,
    sessions: u32,
}

#[derive(Debug)]
struct Partition {
    generation: u64,
    /// Each instrument's coverage within the month, by instrument — the ids shared by every month
    /// ([`LakeCoverage::refresh`]). 2026-11-04: kept as a map of the id and both dates as strings,
    /// ~200 bytes an entry over 406 months of both markets (about 1.7 M entries) — now 28.
    summary: Box<[(Arc<str>, MonthCoverage)]>,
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
    /// The instrument ids the partitions' summaries share (one allocation an instrument).
    ids: std::collections::HashSet<Arc<str>>,
    last_poll_us: Option<i64>,
    /// Per market (`KR`, `US`).
    pub markets: BTreeMap<String, MarketCoverage>,
    /// `data/lake/canonical`, for `source.files`.
    pub rel: &'static str,
    /// Per market, the closes of the recent partitions (rebuilt when they move).
    pub series: BTreeMap<String, Arc<Series>>,
}

/// A coverage reading the lake on a thread of its own ([`Warming::start`]), taken back with what
/// its read said ([`Warming::land`]) — the desk's first tick reaches the atlas after every other
/// part, so the first decode of every month starts with the process instead (2026-11-03: the
/// first tick reached `atlas_lake` at 116 s and decoded both markets' 406 `D1` months for
/// 50.9 s).
#[derive(Debug)]
pub struct Warming(std::thread::JoinHandle<(LakeCoverage, bool)>);

impl Warming {
    /// A coverage of `<repo_root>/data/lake/canonical` refreshed at `now_us`
    /// ([`LakeCoverage::refresh`]) on a thread of its own; `None` when no thread starts (the
    /// reader then reads in place).
    pub fn start(repo_root: &Path, now_us: i64) -> Option<Warming> {
        let root = repo_root.to_path_buf();
        std::thread::Builder::new()
            .name("atlas-lake".to_string())
            .spawn(move || {
                let mut lake = LakeCoverage::new(&root);
                let changed = lake.refresh(now_us);
                (lake, changed)
            })
            .ok()
            .map(Warming)
    }

    /// The coverage as its read left it and whether that read changed it — waiting for what is
    /// left of the read; `None` when the thread panicked (the reader then reads in place).
    pub fn land(self) -> Option<(LakeCoverage, bool)> {
        self.0.join().ok()
    }
}

impl LakeCoverage {
    /// A reader over `<repo>/data/lake/canonical`.
    pub fn new(repo_root: &Path) -> LakeCoverage {
        LakeCoverage {
            root: repo_root.join("data").join(LAKE_CANONICAL),
            partitions: BTreeMap::new(),
            ids: std::collections::HashSet::new(),
            last_poll_us: None,
            markets: BTreeMap::new(),
            rel: "data/lake/canonical/bars",
            series: BTreeMap::new(),
        }
    }

    /// Re-reads moved partitions when [`LAKE_POLL_US`] has passed; whether
    /// the coverage or the kept closes changed.
    pub fn refresh(&mut self, now_us: i64) -> bool {
        self.refresh_with(now_us, DECODE_THREADS)
    }

    /// [`LakeCoverage::refresh`], the moved months decoded `threads` at a time.
    fn refresh_with(&mut self, now_us: i64, threads: usize) -> bool {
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
        // Each market's listing and pointers first, with the months to decode; then the decodes;
        // then each market's coverage over what is held.
        let mut listed: Vec<(&'static str, MarketCoverage, bool)> = Vec::new();
        let mut jobs: Vec<Decode> = Vec::new();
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
                jobs.push(Decode {
                    key,
                    market,
                    partition,
                    generation,
                    keep_closes,
                });
            }
            listed.push((market, coverage, moved));
        }
        for (job, mut partition) in jobs.iter().zip(decode_all(&self.root, &jobs, threads)) {
            for (id, _) in partition.summary.iter_mut() {
                match self.ids.get(&**id) {
                    Some(shared) => *id = Arc::clone(shared),
                    None => {
                        self.ids.insert(Arc::clone(id));
                    }
                }
            }
            self.partitions.insert(job.key.clone(), partition);
        }
        for (market, mut coverage, moved) in listed {
            if moved || !self.series.contains_key(market) {
                series_moved.push(market);
            }
            let mut merged: BTreeMap<&str, MonthCoverage> = BTreeMap::new();
            for ((m, _), partition) in &self.partitions {
                if m != market {
                    continue;
                }
                coverage.partitions += 1;
                if let Some(reason) = &partition.reason {
                    coverage.reasons.push(reason.clone());
                }
                for (instrument, month) in &partition.summary {
                    let entry = merged.entry(&**instrument).or_insert(MonthCoverage {
                        first: month.first,
                        last: month.last,
                        sessions: 0,
                    });
                    entry.first = entry.first.min(month.first);
                    entry.last = entry.last.max(month.last);
                    entry.sessions += month.sessions;
                }
            }
            coverage.instruments = merged
                .into_iter()
                .map(|(instrument, month)| {
                    (
                        instrument.to_string(),
                        Coverage {
                            first: date_text(month.first),
                            last: date_text(month.last),
                            sessions: month.sessions,
                        },
                    )
                })
                .collect();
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

/// One month partition [`LakeCoverage::refresh`] decodes.
struct Decode {
    key: (String, String),
    market: &'static str,
    partition: String,
    generation: u64,
    keep_closes: bool,
}

/// Decodes `jobs`, `threads` at a time (this thread one of them), each result at its job's index.
/// A helper thread the OS refuses leaves its share to the others; a decode that panics panics here.
fn decode_all(root: &Path, jobs: &[Decode], threads: usize) -> Vec<Partition> {
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(job) = jobs.get(index) else {
                break;
            };
            done.push((
                index,
                read_partition(
                    root,
                    job.market,
                    &job.partition,
                    job.generation,
                    job.keep_closes,
                ),
            ));
        }
        done
    };
    let mut done = std::thread::scope(|scope| {
        let helpers: Vec<_> = (1..threads.min(jobs.len()))
            .filter_map(|n| {
                std::thread::Builder::new()
                    .name(format!("atlas-lake-{n}"))
                    .spawn_scoped(scope, work)
                    .ok()
            })
            .collect();
        let mut done = work();
        for helper in helpers {
            match helper.join() {
                Ok(more) => done.extend(more),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        done
    });
    done.sort_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, partition)| partition).collect()
}

fn read_partition(
    root: &Path,
    market: &str,
    partition: &str,
    generation: u64,
    keep_closes: bool,
) -> Partition {
    let mut summary: BTreeMap<String, (u32, u32, std::collections::BTreeSet<u32>)> =
        BTreeMap::new();
    let mut closes = keep_closes.then(Series::new);
    let (read_generation, reason) = match read_committed_bars(root, partition) {
        Ok(Some(bars)) => {
            for row in &bars.rows {
                let Some(date) = local_date(market, row.ts_ns) else {
                    continue;
                };
                let Some(number) = date_number(&date) else {
                    continue;
                };
                if let Some(closes) = closes.as_mut() {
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
                    .or_insert_with(|| (number, number, Default::default()));
                entry.0 = entry.0.min(number);
                entry.1 = entry.1.max(number);
                entry.2.insert(number);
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
                    Arc::from(id),
                    MonthCoverage {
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
    use stock_domain::market::MarketId;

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

    /// 2026-10-29: the months are decoded several at a time. The coverage and the kept closes
    /// are those of one decode at a time, months that did not move are not decoded again, and a
    /// month whose generation moved is.
    #[test]
    fn months_decoded_at_once_hold_what_one_at_a_time_holds() {
        let root = std::env::temp_dir().join(format!("atlas-lake-decode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let lake = root.join("data").join(LAKE_CANONICAL);
        let commit = |market: MarketId, month: u32, close_base: i64| {
            commit_month(&lake, market, month, close_base);
        };
        for month in 1..=9 {
            commit(MarketId::Kr, month, 10_000);
            commit(MarketId::Us, month, 100);
        }
        let now = 1_900_000_000_000_000;
        let mut one = LakeCoverage::new(&root);
        let mut four = LakeCoverage::new(&root);
        assert!(one.refresh_with(now, 1));
        assert!(four.refresh_with(now, DECODE_THREADS));
        assert_eq!(four.markets, one.markets);
        assert_eq!(four.series, one.series);
        let kr = &four.markets["KR"];
        assert_eq!(kr.partitions, 9);
        assert!(kr.reasons.is_empty(), "{:?}", kr.reasons);
        assert_eq!(kr.instruments["BBB"].sessions, 36);
        assert_eq!(kr.instruments["BBB"].first, "2026-01-02");
        assert_eq!(kr.instruments["BBB"].last, "2026-09-07");
        assert_eq!(four.series["US"]["CCC"].len(), 36);

        // Nothing moved: nothing is decoded and nothing changed.
        let later = now + LAKE_POLL_US;
        assert!(!four.refresh_with(later, DECODE_THREADS));
        // One month moved: that month is decoded again, at once or one at a time alike.
        commit(MarketId::Us, 9, 500);
        let again = later + LAKE_POLL_US;
        assert!(one.refresh_with(again, 1));
        assert!(four.refresh_with(again, DECODE_THREADS));
        assert_eq!(four.markets, one.markets);
        assert_eq!(four.series, one.series);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A coverage warmed on its own thread (the desk's start, before the first tick) holds what
    /// one read in place holds and says it changed; the tick's refresh right after reads nothing
    /// again.
    #[test]
    fn a_coverage_warmed_apart_holds_what_one_read_in_place_holds() {
        let root = std::env::temp_dir().join(format!("atlas-lake-warm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let lake = root.join("data").join(LAKE_CANONICAL);
        for month in 1..=3 {
            commit_month(&lake, MarketId::Kr, month, 10_000);
            commit_month(&lake, MarketId::Us, month, 100);
        }
        let now = 1_900_000_000_000_000;
        let mut in_place = LakeCoverage::new(&root);
        assert!(in_place.refresh(now));
        let (mut warmed, changed) = Warming::start(&root, now)
            .expect("a thread")
            .land()
            .expect("landed");
        assert!(changed);
        assert_eq!(warmed.markets, in_place.markets);
        assert_eq!(warmed.series, in_place.series);
        assert!(
            !warmed.refresh(now),
            "the tick right after reads nothing again"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Commits `market`'s `D1` month `month` of 2026 to `lake`: three instruments, four sessions,
    /// closes from `close_base`.
    fn commit_month(lake: &Path, market: MarketId, month: u32, close_base: i64) {
        use stock_domain::arrow_schema::Timeframe;
        use stock_domain::lake::bars_partition;
        use stock_stream::pipeline::{BarRow, CommitUnit, LakeWriter, SOURCE_ID};
        let code = market.code();
        let mut rows = Vec::new();
        for (n, instrument) in ["AAA", "BBB", "CCC"].iter().enumerate() {
            for day in [2_u32, 3, 6, 7] {
                let label = chrono::NaiveDate::from_ymd_opt(2026, month, day)
                    .unwrap()
                    .and_hms_opt(if market == MarketId::Kr { 0 } else { 13 }, 30, 0)
                    .unwrap()
                    .and_utc()
                    .timestamp_nanos_opt()
                    .unwrap();
                let close = close_base + i64::try_from(n).unwrap() * 100 + i64::from(day);
                rows.push(BarRow {
                    instrument_id: (*instrument).to_string(),
                    market: code.to_string(),
                    ts_ns: label,
                    open: close,
                    high: close,
                    low: close,
                    close,
                    price_scale: 0,
                    volume: 1_000,
                    turnover: None,
                    pit_available_at_ns: label + 8 * 3_600_000_000_000,
                    quality: HEALTHY.to_string(),
                    source_id: SOURCE_ID.to_string(),
                    revision: 0,
                    ingested_at_ns: Some(label + 8 * 3_600_000_000_000),
                });
            }
        }
        let domain = bars_partition(market, Timeframe::D1, &format!("2026-{month:02}-01")).unwrap();
        let partition = stock_lake::layout::from_domain_partition("bars", &domain).unwrap();
        LakeWriter::new(lake, "atlas-lake-decode")
            .commit(&CommitUnit {
                partition,
                rows,
                source_revisions: Vec::new(),
            })
            .unwrap();
    }
}
