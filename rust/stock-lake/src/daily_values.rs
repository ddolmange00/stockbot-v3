//! The point-in-time reader of `daily_values.v1`
//! (`stock_domain::canonical::DAILY_VALUES_DATASET`): the official traded value
//! of a session the producers observe beside the daily bars — US
//! `CONSOLIDATED` (`scripts/ops/backfill_us_values.py`, KIS `HHDFS76240000`
//! `tamt`), KR `KRX_ONLY` (`scripts/ops/backfill_kr_values.py`, the KRX board's
//! `ACC_TRDVAL`) — keyed like the bars by ticker and session.
//!
//! This module owns only the read: which committed rows a reader holds and
//! which of them it may read at an instant. How a value meets a bar (the bar's
//! own statement wins; the value fills only a bar of a trade without one) is
//! `stock_data::official_value`; the host's consumers (`stock-host`
//! `composition::daily_values`) and the Python panel bindings (`stock-py`) both
//! read through these two.
//!
//! # Point in time
//!
//! A value is read at a knowledge instant — a producer's `known_at`, a gate's
//! decision instant, a sizer's now — when it was knowable by then, and of a
//! session's revisions the highest so knowable ([`DailyValueBook::value`]). A
//! value is knowable from its `ingested_at_ns` plus
//! [`DAILY_VALUE_ADMISSION_DELAY_NS`] (lead decision 2026-10-05: the grace the
//! host's reference book admits its rows with): a live reader at an instant
//! reads only what was committed by it, so a value received before the instant
//! but committed after it is not read there — by a live host or by a replay of
//! the instant. The writer stages its rows (`ingested_at_ns`) when it holds the
//! commit lock, so the grace covers staging to commit and the probe. The value
//! read carries the generation it was read from and its `available_at_ns`.
//!
//! The basis is not filtered here: the row validator holds every row of a
//! market to that market's basis (`stock_domain::canonical::daily_value_basis`),
//! so a KR value is `KRX_ONLY` and a US value `CONSOLIDATED` by construction.
//!
//! # Reading
//!
//! [`DailyValueBook::refresh`] reads every `market=<M>/period=<YYYY>`
//! partition of the markets asked whose committed generation moved since it
//! was read. A partition read in part (a quarantined file), moved while read,
//! or holding a row of another market or year is refused, and what was read of
//! it before stays. [`DailyValueBook::stamp`] says when what the book answers
//! at an instant may have changed — a partition read again, or a row becoming
//! knowable — for a reader that caches what it computed from it.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use chrono::{Datelike, NaiveDate};
use stock_domain::canonical::{DAILY_VALUES_DATASET, visit_daily_value_rows};
use stock_domain::lake::canonical_partition_segment;
use stock_domain::market::MarketId;

use crate::layout;
use crate::reader::{Verify, read_partition};

/// A value is knowable from its `ingested_at_ns` plus this (module doc,
/// "Point in time"): fifteen minutes, the host's reference-book grace
/// (`stock-host` `derive_reference::REFERENCE_ADMISSION_DELAY_NS`, held equal
/// to this at compile time there). `[U]`.
pub const DAILY_VALUE_ADMISSION_DELAY_NS: i64 = 15 * 60 * 1_000_000_000;

/// One session's value as the book read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DailyValue {
    /// The traded value at `value_scale`, in the market's currency.
    pub value_raw: i64,
    /// Decimal scale of `value_raw`.
    pub value_scale: u8,
    /// When the value was received.
    pub available_at_ns: i64,
    /// When the book may read it: `ingested_at_ns` plus
    /// [`DAILY_VALUE_ADMISSION_DELAY_NS`].
    pub knowable_ns: i64,
    /// The row's revision.
    pub revision: u32,
    /// The generation of the partition it was read from.
    pub generation: u64,
}

impl DailyValue {
    /// The value in money units.
    pub fn amount(&self) -> f64 {
        self.value_raw as f64 / 10_f64.powi(i32::from(self.value_scale))
    }
}

/// One partition as read.
#[derive(Default)]
struct Partition {
    generation: u64,
    /// Ticker → session → its revisions, lowest first.
    values: HashMap<String, BTreeMap<NaiveDate, Vec<DailyValue>>>,
    /// Every value's `knowable_ns`, ascending ([`DailyValueBook::stamp`]).
    instants: Vec<i64>,
}

/// The values of the partitions read (module doc).
#[derive(Default)]
pub struct DailyValueBook {
    /// The canonical lake (`data/lake/canonical`); `None` reads nothing.
    root: Option<PathBuf>,
    /// `(market code, period year)` → what was read of it.
    partitions: BTreeMap<(&'static str, i32), Partition>,
    /// Bumped at every partition read ([`DailyValueBook::stamp`]).
    reads: u64,
}

impl core::fmt::Debug for DailyValueBook {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DailyValueBook")
            .field("root", &self.root)
            .field("partitions", &self.read())
            .finish()
    }
}

/// `market=<M>/period=<YYYY>`.
fn partition_name(market: &str, year: i32) -> String {
    canonical_partition_segment(market, &format!("{year:04}"))
}

/// The period years `market` has a partition of below `root`, ascending.
fn periods(root: &Path, market: MarketId) -> Result<Vec<i32>, String> {
    let dir = root
        .join(DAILY_VALUES_DATASET)
        .join(format!("market={}", market.code()));
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{}: {error}", dir.display())),
    };
    let mut years = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}: {error}", dir.display()))?;
        let name = entry.file_name();
        let Some(year) = name
            .to_str()
            .and_then(|name| name.strip_prefix("period="))
            .filter(|year| year.len() == 4)
            .and_then(|year| year.parse::<i32>().ok())
        else {
            continue;
        };
        years.push(year);
    }
    years.sort_unstable();
    Ok(years)
}

impl DailyValueBook {
    /// The values the canonical lake `root` holds; nothing is read until
    /// [`DailyValueBook::refresh`]. `None` reads nothing: every bar stands
    /// as it is.
    pub fn from_lake(root: Option<PathBuf>) -> DailyValueBook {
        DailyValueBook {
            root,
            partitions: BTreeMap::new(),
            reads: 0,
        }
    }

    /// Reads again every partition of `markets` whose committed generation
    /// moved since it was read (module doc, "Reading"); the partitions read,
    /// each with its generation. `Err` names what could not be read; what was
    /// read stays.
    pub fn refresh(&mut self, markets: &[MarketId]) -> Result<Vec<(String, u64)>, String> {
        self.refresh_where(markets, |_| true)
    }

    /// [`DailyValueBook::refresh`] of the period years in `years` only — a reader that needs a
    /// few sessions (the desk's 20-session floor reading, SB-70) holds those years' partitions,
    /// not the market's history (measured 2026-10-13 on the live lake: KR 2023–2026 held
    /// 153.6 MiB, peak 210.6 MiB while read). A partition read before and outside `years` stays.
    pub fn refresh_years(
        &mut self,
        markets: &[MarketId],
        years: std::ops::RangeInclusive<i32>,
    ) -> Result<Vec<(String, u64)>, String> {
        self.refresh_where(markets, |year| years.contains(&year))
    }

    /// [`DailyValueBook::refresh`] of the period years `wanted` keeps.
    fn refresh_where(
        &mut self,
        markets: &[MarketId],
        wanted: impl Fn(i32) -> bool,
    ) -> Result<Vec<(String, u64)>, String> {
        let Some(root) = self.root.clone() else {
            return Ok(Vec::new());
        };
        let mut read = Vec::new();
        let mut problems = Vec::new();
        for market in markets {
            let years = match periods(&root, *market) {
                Ok(years) => years,
                Err(problem) => {
                    problems.push(problem);
                    continue;
                }
            };
            for year in years.into_iter().filter(|year| wanted(*year)) {
                match self.read_period(&root, *market, year) {
                    Ok(Some(generation)) => {
                        read.push((partition_name(market.code(), year), generation));
                    }
                    Ok(None) => {}
                    Err(problem) => problems.push(problem),
                }
            }
        }
        if problems.is_empty() {
            Ok(read)
        } else {
            Err(problems.join("; "))
        }
    }

    /// One partition, when its committed generation moved: the generation
    /// read; `None` when it did not, or nothing is committed.
    fn read_period(
        &mut self,
        root: &Path,
        market: MarketId,
        year: i32,
    ) -> Result<Option<u64>, String> {
        let partition = partition_name(market.code(), year);
        let what = |error: String| format!("{DAILY_VALUES_DATASET}/{partition}: {error}");
        let dir = layout::partition_dir(root, DAILY_VALUES_DATASET, &partition)
            .map_err(|error| what(error.to_string()))?;
        let Some(current) = layout::read_current(&dir).map_err(|error| what(error.to_string()))?
        else {
            return Ok(None);
        };
        let key = (market.code(), year);
        if self
            .partitions
            .get(&key)
            .is_some_and(|held| held.generation == current)
        {
            return Ok(None);
        }
        let outcome = read_partition(root, DAILY_VALUES_DATASET, &partition, Verify::Sha256)
            .map_err(|error| what(error.to_string()))?;
        if let Some(first) = outcome.quarantined.first() {
            return Err(what(format!(
                "{} quarantined file(s) in generation {} — {} ({})",
                outcome.quarantined.len(),
                outcome.generation,
                first.path,
                first.reason
            )));
        }
        if outcome.generation != current {
            return Err(what(format!(
                "CURRENT moved from {current} to {} while read",
                outcome.generation
            )));
        }
        let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).ok_or("the epoch")?;
        let mut values: HashMap<String, BTreeMap<NaiveDate, Vec<DailyValue>>> = HashMap::new();
        let mut instants = Vec::new();
        let mut stray = None;
        for batch in &outcome.batches {
            visit_daily_value_rows(batch, |row| {
                let session = u64::try_from(row.session_date)
                    .ok()
                    .and_then(|days| epoch.checked_add_days(chrono::Days::new(days)))
                    .filter(|session| row.market == market.code() && session.year() == year);
                let Some(session) = session else {
                    stray.get_or_insert_with(|| row.value_id.to_owned());
                    return Ok(());
                };
                let knowable_ns = row
                    .ingested_at_ns
                    .saturating_add(DAILY_VALUE_ADMISSION_DELAY_NS);
                instants.push(knowable_ns);
                values
                    .entry(row.instrument_id.to_owned())
                    .or_default()
                    .entry(session)
                    .or_default()
                    .push(DailyValue {
                        value_raw: row.value_raw,
                        value_scale: row.value_scale,
                        available_at_ns: row.available_at_ns,
                        knowable_ns,
                        revision: row.revision,
                        generation: outcome.generation,
                    });
                Ok(())
            })
            .map_err(|error| what(error.to_string()))?;
        }
        if let Some(value_id) = stray {
            return Err(what(format!(
                "{value_id} is not of {} {year}",
                market.code()
            )));
        }
        for sessions in values.values_mut() {
            for revisions in sessions.values_mut() {
                revisions.sort_by_key(|value| value.revision);
            }
        }
        instants.sort_unstable();
        self.partitions.insert(
            key,
            Partition {
                generation: current,
                values,
                instants,
            },
        );
        self.reads = self.reads.wrapping_add(1);
        Ok(Some(current))
    }

    /// `instrument`'s value of `session` in `market` knowable at `cutoff_ns`:
    /// of the revisions knowable by then the highest (module doc, "Point in
    /// time"); `None` when none was.
    pub fn value(
        &self,
        market: MarketId,
        instrument: &str,
        session: NaiveDate,
        cutoff_ns: i64,
    ) -> Option<DailyValue> {
        self.partitions
            .get(&(market.code(), session.year()))?
            .values
            .get(instrument)?
            .get(&session)?
            .iter()
            .rev()
            .find(|value| value.knowable_ns <= cutoff_ns)
            .copied()
    }

    /// What the values of `market` say at `now_ns` — changes only when a
    /// value becomes knowable or a partition is read again; a reader caching
    /// what it computed from the book keys it with this.
    pub fn stamp(&self, market: MarketId, now_ns: i64) -> u64 {
        let known: usize = self
            .partitions
            .iter()
            .filter(|((code, _), _)| *code == market.code())
            .map(|(_, partition)| partition.instants.partition_point(|at| *at <= now_ns))
            .sum();
        self.reads.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ known as u64
    }

    /// Every partition held, with the generation it was read at, in partition
    /// order.
    pub fn read(&self) -> Vec<(String, u64)> {
        self.partitions
            .iter()
            .map(|((market, year), partition)| {
                (partition_name(market, *year), partition.generation)
            })
            .collect()
    }
}
