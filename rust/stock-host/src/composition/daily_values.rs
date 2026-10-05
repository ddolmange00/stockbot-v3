//! The official traded value of a session whose daily bar carries none —
//! `daily_values.v1` (`stock_domain::canonical::DAILY_VALUES_DATASET`, lead
//! decision 2026-10-05): what the writer (`scripts/ops/backfill_us_values.py`,
//! KIS `HHDFS76240000` `tamt`) observes beside the bars, keyed like them by
//! ticker and session, and how a reader of an official value takes it — the
//! US universe floors (`us_universe_gate.rs`: the runner's gate and the
//! monthly producer) and the `STRATEGY.md` §6 participation ADV
//! (`forecast_inputs::indicator_adv`).
//!
//! # Precedence
//!
//! A bar's own statement is the session's: a positive traded value on the
//! bar, or a bar of no volume and no value (nothing traded — an official 0,
//! `stock_strategy::us_universe`). The book's value gives only a bar of a
//! trade that carries none its official value ([`filled`]); a session
//! without a bar stays without one — the book holds no price. Where the bar
//! and the book both state a session the two are compared ([`Comparison`],
//! [`Disagreements`]): an observation, never a choice between them.
//!
//! # Point in time
//!
//! A value is read at a knowledge instant — the producer's `known_at`, the
//! gate's decision instant, the sizer's now — when it was knowable by then,
//! and of a session's revisions the highest so knowable
//! ([`DailyValueBook::value`]). A value is knowable from its `ingested_at_ns`
//! plus [`DAILY_VALUE_ADMISSION_DELAY_NS`], the grace the reference book the
//! gate reads the market cap from admits its rows with (`derive_reference.rs`,
//! lead decision 2026-10-05): a live host at an instant reads only what was
//! committed by it, so a value received before the instant but committed
//! after it is not read there — by the live host or by a replay of the
//! instant. The writer stages its rows (`ingested_at_ns`) when it holds the
//! commit lock, so the grace covers staging to commit and the probe. The value
//! read carries the generation it was read from and its `available_at_ns`,
//! which the producer's evidence records.
//!
//! # Reading
//!
//! [`DailyValueBook::refresh`] reads every `market=<M>/period=<YYYY>`
//! partition of the markets asked whose committed generation moved since it
//! was read: the producer once, the runner at boot and at every daily probe.
//! A partition read in part (a quarantined file), moved while read, or
//! holding a row of another market or year is refused, and what was read of
//! it before stays.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use chrono::{Datelike, NaiveDate};
use serde::Serialize;
use stock_data::bar::{Bar, scale_factor};
use stock_domain::canonical::{DAILY_VALUES_DATASET, visit_daily_value_rows};
use stock_domain::lake::canonical_partition_segment;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_lake::layout;
use stock_lake::reader::{Verify, read_partition};

use super::derive_reference::REFERENCE_ADMISSION_DELAY_NS;

/// A comparison whose [`Comparison::delta`] exceeds this disagrees (lead
/// decision 2026-10-05: 0.5 %).
pub const DISAGREEMENT_THRESHOLD: f64 = 0.005;

/// A value is knowable from its `ingested_at_ns` plus this (module doc,
/// "Point in time"): the reference book's grace, one number for the gate's
/// two books. `[U]`.
pub const DAILY_VALUE_ADMISSION_DELAY_NS: i64 = REFERENCE_ADMISSION_DELAY_NS;

/// One session's value as the book read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DailyValue {
    /// The traded value at `value_scale`, in the market's currency.
    pub value_raw: i64,
    pub value_scale: u8,
    /// When the value was received.
    pub available_at_ns: i64,
    /// When the book may read it: `ingested_at_ns` plus
    /// [`DAILY_VALUE_ADMISSION_DELAY_NS`].
    pub knowable_ns: i64,
    pub revision: u32,
    /// The generation of the partition it was read from.
    pub generation: u64,
}

impl DailyValue {
    /// The value in money units.
    pub fn amount(&self) -> f64 {
        self.value_raw as f64 / scale_factor(self.value_scale)
    }
}

/// One partition as read.
#[derive(Default)]
struct Partition {
    generation: u64,
    /// Ticker → session → its revisions, lowest first.
    values: HashMap<String, BTreeMap<NaiveDate, Vec<DailyValue>>>,
}

/// The values of the partitions read (module doc).
#[derive(Default)]
pub struct DailyValueBook {
    /// The canonical lake (`data/lake/canonical`); `None` reads nothing.
    root: Option<PathBuf>,
    /// `(market code, period year)` → what was read of it.
    partitions: BTreeMap<(&'static str, i32), Partition>,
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
        }
    }

    /// Reads again every partition of `markets` whose committed generation
    /// moved since it was read (module doc, "Reading"); the partitions read,
    /// each with its generation. `Err` names what could not be read; what was
    /// read stays.
    pub fn refresh(&mut self, markets: &[MarketId]) -> Result<Vec<(String, u64)>, String> {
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
            for year in years {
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
                values
                    .entry(row.instrument_id.to_owned())
                    .or_default()
                    .entry(session)
                    .or_default()
                    .push(DailyValue {
                        value_raw: row.value_raw,
                        value_scale: row.value_scale,
                        available_at_ns: row.available_at_ns,
                        knowable_ns: row
                            .ingested_at_ns
                            .saturating_add(DAILY_VALUE_ADMISSION_DELAY_NS),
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
        self.partitions.insert(
            key,
            Partition {
                generation: current,
                values,
            },
        );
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

/// The bar's own statement of its session's official traded value, in money
/// units: its positive traded value, or 0 for a bar of no volume and no value
/// (nothing traded); `None` for a bar of a trade without one.
pub fn bar_value(bar: &Bar) -> Option<f64> {
    match bar.turnover() {
        Some(value) if value > 0 => Some(value as f64 / scale_factor(bar.price_scale())),
        _ if bar.volume() == 0 => Some(0.0),
        _ => None,
    }
}

/// `bar` with `value` as its official traded value, when the bar is of a
/// trade and states none (module doc, "Precedence"): the value on the bar's
/// price grid — the grid raised to the value's scale when that is finer, each
/// price re-expressed on it exactly. `None` = the bar stands as it is: it
/// states its own value, the value is not positive (a trade of no value is no
/// official value), or no grid holds both exactly.
pub fn filled(bar: &Bar, value: &DailyValue) -> Option<Bar> {
    if bar_value(bar).is_some() || value.value_raw <= 0 {
        return None;
    }
    let scale = bar.price_scale().max(value.value_scale);
    let on = |price: Fixed| price.normalize_to(scale).ok();
    let turnover = Fixed::new(value.value_raw, value.value_scale)
        .ok()?
        .normalize_to(scale)
        .ok()?
        .raw();
    Bar::with_turnover(
        bar.ts_ns(),
        on(bar.open())?,
        on(bar.high())?,
        on(bar.low())?,
        on(bar.close())?,
        bar.volume(),
        Some(turnover),
    )
    .ok()
}

/// A session both its bar and the book state, in money units.
#[derive(Clone, Debug, PartialEq)]
pub struct Comparison {
    pub instrument: String,
    pub session: NaiveDate,
    /// The bar's own official value ([`bar_value`]); 0 for a bar that states
    /// nothing traded.
    pub bar: f64,
    /// The book's.
    pub book: f64,
}

impl Comparison {
    /// `|book − bar| / max(book, bar)`: in `[0, 1]` — a bar that states
    /// nothing traded beside a positive book value is 1 — and 0 when both
    /// are 0.
    pub fn delta(&self) -> f64 {
        let larger = self.bar.max(self.book);
        if larger > 0.0 {
            (self.book - self.bar).abs() / larger
        } else {
            0.0
        }
    }
}

/// The largest disagreement of a read.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Worst {
    pub instrument_id: String,
    pub session: NaiveDate,
    pub bar_value: f64,
    pub book_value: f64,
    pub delta: f64,
}

/// The comparisons of a read, as observed (module doc, "Precedence").
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Disagreements {
    /// Sessions compared.
    pub compared: usize,
    /// Of them, those whose delta exceeds [`DISAGREEMENT_THRESHOLD`].
    pub over_threshold: usize,
    /// The largest delta, the first in the order added among equals; `None`
    /// when nothing was compared.
    pub worst: Option<Worst>,
}

impl Disagreements {
    /// Counts one comparison.
    pub fn add(&mut self, comparison: &Comparison) {
        let delta = comparison.delta();
        self.compared += 1;
        if delta > DISAGREEMENT_THRESHOLD {
            self.over_threshold += 1;
        }
        if self.worst.as_ref().is_none_or(|worst| delta > worst.delta) {
            self.worst = Some(Worst {
                instrument_id: comparison.instrument.clone(),
                session: comparison.session,
                bar_value: comparison.bar,
                book_value: comparison.book,
                delta,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(scale: u8, volume: i64, turnover: Option<i64>) -> Bar {
        let p = |raw: i64| Fixed::new(raw, scale).expect("price");
        Bar::with_turnover(
            0,
            p(9_990),
            p(10_020),
            p(9_970),
            p(10_000),
            volume,
            turnover,
        )
        .expect("bar")
    }

    fn value(raw: i64, scale: u8) -> DailyValue {
        DailyValue {
            value_raw: raw,
            value_scale: scale,
            available_at_ns: 0,
            knowable_ns: DAILY_VALUE_ADMISSION_DELAY_NS,
            revision: 0,
            generation: 1,
        }
    }

    #[test]
    fn a_bar_of_a_trade_without_a_value_takes_the_books_on_its_grid() {
        // $20,000,000 at scale 0 onto a bar at price scale 2.
        let with = filled(&bar(2, 200_000, None), &value(20_000_000, 0)).expect("filled");
        assert_eq!(with.turnover(), Some(2_000_000_000));
        assert_eq!(with.price_scale(), 2);
        assert_eq!(with.close(), Fixed::new(10_000, 2).expect("price"));
        assert_eq!(bar_value(&with), Some(20_000_000.0));
        // A finer value raises the grid: every price re-expressed exactly.
        let with = filled(&bar(2, 200_000, None), &value(200_000_005, 1)).expect("filled");
        assert_eq!(with.price_scale(), 2);
        assert_eq!(with.turnover(), Some(2_000_000_050));
        let with = filled(&bar(2, 200_000, None), &value(20_000_000_505, 3)).expect("filled");
        assert_eq!(with.price_scale(), 3);
        assert_eq!(
            (with.open().raw(), with.high().raw(), with.low().raw()),
            (99_900, 100_200, 99_700)
        );
        assert_eq!(with.close(), Fixed::new(100_000, 3).expect("price"));
        assert_eq!(with.turnover(), Some(20_000_000_505));
        assert_eq!(bar_value(&with), Some(20_000_000.505));
        // A trade of no value is no official value.
        assert_eq!(filled(&bar(2, 200_000, None), &value(0, 0)), None);
        assert_eq!(filled(&bar(2, 200_000, Some(0)), &value(0, 0)), None);
        // `Some(0)` beside a trade states no value either: the book's fills it.
        assert!(filled(&bar(2, 200_000, Some(0)), &value(20_000_000, 0)).is_some());
        // No grid holds both: the bar stands as it is.
        assert_eq!(filled(&bar(2, 200_000, None), &value(i64::MAX, 0)), None);
    }

    #[test]
    fn a_bars_own_statement_stands_and_is_compared() {
        // Its own value, and nothing traded, both stand.
        let own = bar(2, 200_000, Some(2_000_000_000));
        assert_eq!(filled(&own, &value(21_000_000, 0)), None);
        assert_eq!(bar_value(&own), Some(20_000_000.0));
        let quiet = bar(2, 0, None);
        assert_eq!(filled(&quiet, &value(21_000_000, 0)), None);
        assert_eq!(bar_value(&quiet), Some(0.0));
        assert_eq!(bar_value(&bar(2, 200_000, None)), None);

        let compare = |instrument: &str, bar: f64, book: f64| Comparison {
            instrument: instrument.to_owned(),
            session: NaiveDate::from_ymd_opt(2026, 9, 14).expect("date"),
            bar,
            book,
        };
        let mut seen = Disagreements::default();
        seen.add(&compare("AGREE", 20_000_000.0, 20_000_000.0));
        // 0.4 % is within the threshold; 1 % is over it.
        seen.add(&compare("NEAR", 20_000_000.0, 20_080_000.0));
        seen.add(&compare("OVER", 20_000_000.0, 20_200_000.0));
        assert_eq!((seen.compared, seen.over_threshold), (3, 1));
        let worst = seen.worst.clone().expect("worst");
        assert_eq!(worst.instrument_id, "OVER");
        assert!((worst.delta - 200_000.0 / 20_200_000.0).abs() < 1e-12);
        // A bar of no trade beside a positive value is the whole of it.
        seen.add(&compare("QUIET", 0.0, 5_000_000.0));
        assert_eq!((seen.compared, seen.over_threshold), (4, 2));
        assert_eq!(seen.worst.as_ref().map(|w| w.delta), Some(1.0));
        assert_eq!(compare("ZERO", 0.0, 0.0).delta(), 0.0);
    }
}
