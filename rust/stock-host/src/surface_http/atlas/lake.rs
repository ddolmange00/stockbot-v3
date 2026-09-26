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

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use stock_domain::lake::LAKE_CANONICAL;
use stock_stream::pipeline::{BARS_DATASET, read_committed_bars};

use crate::surface_http::runtime::local_date;

/// How often the lake is looked at (µs).
pub const LAKE_POLL_US: i64 = 60_000_000;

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
        }
    }

    /// Re-reads moved partitions when [`LAKE_POLL_US`] has passed; whether
    /// the coverage changed.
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
            let before = self.partitions.len();
            self.partitions
                .retain(|key, _| key.0 != market || keep.contains(key));
            changed |= self.partitions.len() != before;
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
                if self
                    .partitions
                    .get(&key)
                    .is_some_and(|p| p.generation == generation)
                {
                    continue;
                }
                changed = true;
                self.partitions.insert(
                    key,
                    read_partition(&self.root, market, &partition, generation),
                );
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
        changed
    }
}

fn read_partition(root: &Path, market: &str, partition: &str, generation: u64) -> Partition {
    let mut summary: BTreeMap<String, (String, String, std::collections::BTreeSet<String>)> =
        BTreeMap::new();
    let (read_generation, reason) = match read_committed_bars(root, partition) {
        Ok(Some(bars)) => {
            for row in &bars.rows {
                let Some(date) = local_date(market, row.ts_ns) else {
                    continue;
                };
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
        reason,
    }
}
