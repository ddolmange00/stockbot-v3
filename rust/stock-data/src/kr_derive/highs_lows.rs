//! KOSPI 52-week new highs / new lows — the count behind the fear & greed "stock price strength"
//! (`plan/DAT.md` DAT-22 ①, derivation version 3.0.0; the Rust port of
//! `python/stockbot_io/derive/kr_highs_lows.py`).
//!
//! For one session `D`:
//!
//! * the board = that day's KRX KOSPI daily board (traded, with a change vs the previous close) —
//!   high, low, close and change as published;
//! * the history = lake `bars` (`market=KR/tf=D1`) **before** `D`, the 52 weeks
//!   `D − 364 days ≤ day < D`, each bar's highest revision whatever the source. `D` itself and
//!   anything after it is never read. A bar is one per symbol and session date: the reader hands
//!   in the lake's one-bar-per-session view (`stock_lake::d1_session`, reported beside the
//!   result), and a second label of a session that still arrives is counted
//!   ([`BarsHistory::split_labels`]);
//! * a new high = `D`'s high above every high in the window; a new low = `D`'s low below every low
//!   (equal is not counted).
//!
//! A day gets rows only when every window session carries the KRX whole-board coverage marker
//! (`coverage:D1:<day>:krx_openapi:ALL`) — a session = a day with any KR daily row in the lake, or
//! a day this run received a board for — and the lake's first session is within
//! [`REACH_DAYS`] of the window start. Otherwise the day gets a reason and no row (a value-less row
//! would take the first-receipt slot and block the value later).
//!
//! A symbol is counted only when its window bars are at least [`MIN_SHARE`] of the window's
//! sessions, no neighbouring closes in the window differ by more than the ±30 % KRX price limit
//! (beyond it is a corporate action on raw prices), and the day's base price (close − change)
//! equals the history's last close. Known limit: a base-price change inside the limit and inside
//! the window is not detected (until the adjustment layer, DAT-13).
//!
//! No judgement: counts only.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use chrono::{Datelike, NaiveDate};

use crate::bars_ingest::IngestError;
use crate::bars_ingest::decimal::{Dec, DecimalError};
use crate::bars_ingest::markers::{COVERAGE_SCOPE_ALL, bar_coverage_of};

/// Market.
pub const MARKET: &str = "KR";
/// Timeframe read.
pub const TIMEFRAME: &str = "D1";
/// New-highs feature.
pub const HIGH_ID: &str = "kr_breadth_kospi_high52w_close";
/// New-lows feature.
pub const LOW_ID: &str = "kr_breadth_kospi_low52w_close";
/// The source whose `ALL` coverage means "the whole board that day".
pub const BOARD_SOURCE: &str = "krx_openapi";
/// 52 weeks, `D` excluded.
pub const WINDOW_DAYS: i64 = 364;
/// The lake's first session may start this much after the window start.
pub const REACH_DAYS: i64 = 7;
/// A symbol's window bars ÷ the window sessions, lower bound.
pub const MIN_SHARE: f64 = 0.9;
/// KRX KOSPI price limit (±30 % since 2015-06-15).
pub const PRICE_LIMIT: f64 = 0.30;
/// Float slack of the limit comparison.
pub const RATIO_SLACK: f64 = 1e-9;
/// `date(1970, 1, 1).toordinal()`.
const EPOCH_ORDINAL: i64 = 719_163;
const KST_S: i64 = 9 * 3600;
const NS: i64 = 1_000_000_000;

/// A bar label (the session's open, UTC ns) → the Korean date's proleptic ordinal.
pub fn ordinal_of_ts(ts_ns: i64) -> i64 {
    (ts_ns.div_euclid(NS) + KST_S).div_euclid(86_400) + EPOCH_ORDINAL
}

/// `date.toordinal()`.
pub fn ordinal_of(date: NaiveDate) -> i64 {
    i64::from(date.num_days_from_ce())
}

/// `date.fromordinal()`.
pub fn date_of(ordinal: i64) -> NaiveDate {
    i32::try_from(ordinal)
        .ok()
        .and_then(NaiveDate::from_num_days_from_ce_opt)
        .unwrap_or(NaiveDate::MIN)
}

/// `int / 10**scale` as Python's correctly rounded true division.
fn ticks_to_f64(ticks: i64, scale: i64) -> f64 {
    if ticks.unsigned_abs() < (1u64 << 53) && (0..=22).contains(&scale) {
        ticks as f64 / 10f64.powi(scale as i32)
    } else {
        format!("{ticks}e-{scale}").parse().unwrap_or(f64::NAN)
    }
}

/// One symbol's daily bars, oldest first, with the running count of limit-breaking steps.
#[derive(Clone, Debug, Default)]
struct Series {
    days: Vec<i64>,
    highs: Vec<f64>,
    lows: Vec<f64>,
    closes: Vec<f64>,
    /// `jumps[j]` = steps 1..=j whose close ratio leaves the price limit (`jumps[0] = 0`).
    jumps: Vec<u32>,
}

/// What the lake says: sessions, whole-board sessions, and the wanted symbols' bars.
#[derive(Clone, Debug, Default)]
pub struct BarsHistory {
    trading: BTreeSet<i64>,
    covered: HashSet<i64>,
    series: HashMap<String, Series>,
    /// Partitions read.
    pub partitions: usize,
    /// A wanted symbol's rows of a session it already held under another label
    /// ([`HistoryBuilder::add_row`]) — one bar per session was kept, the count says how many
    /// others there were. Zero for a history read through the lake's one-bar-per-session view
    /// (`stock_lake::d1_session`); any other count is a reader that skipped it.
    pub split_labels: usize,
}

/// One bar row as the history reads it.
#[derive(Clone, Copy, Debug)]
pub struct BarPoint<'a> {
    /// `instrument_id`.
    pub instrument_id: &'a str,
    /// `ts_ns`.
    pub ts_ns: i64,
    /// `high` ticks.
    pub high: i64,
    /// `low` ticks.
    pub low: i64,
    /// `close` ticks.
    pub close: i64,
    /// `price_scale`.
    pub price_scale: i64,
    /// `revision`.
    pub revision: i64,
}

/// Day → (revision, label `ts_ns`, high, low, close) of one symbol.
type Points = BTreeMap<i64, (i64, i64, f64, f64, f64)>;

/// Collects partitions into a [`BarsHistory`] (`load_history`).
#[derive(Clone, Debug)]
pub struct HistoryBuilder {
    lo: i64,
    hi: i64,
    wanted: HashSet<String>,
    raw: HashMap<String, Points>,
    history: BarsHistory,
}

impl HistoryBuilder {
    /// Read `start..=end` (Korean dates) for `wanted` symbols.
    pub fn new(start: NaiveDate, end: NaiveDate, wanted: HashSet<String>) -> HistoryBuilder {
        HistoryBuilder {
            lo: ordinal_of(start),
            hi: ordinal_of(end),
            wanted,
            raw: HashMap::new(),
            history: BarsHistory::default(),
        }
    }

    /// The month partitions to read, as their first days.
    pub fn month_starts(start: NaiveDate, end: NaiveDate) -> Vec<NaiveDate> {
        let mut out = Vec::new();
        let mut at = start.with_day0(0).unwrap_or(start);
        while at <= end {
            out.push(at);
            at = at
                .checked_add_months(chrono::Months::new(1))
                .unwrap_or(NaiveDate::MAX);
        }
        out
    }

    /// One partition's lineage (its coverage markers).
    ///
    /// # Errors
    ///
    /// A malformed marker, or a coverage date that is not a date.
    pub fn add_lineage<S: AsRef<str>>(
        &mut self,
        source_revisions: &[S],
    ) -> Result<(), IngestError> {
        self.history.partitions += 1;
        let coverage = bar_coverage_of(source_revisions)?;
        for ((timeframe, day_iso), sources) in &coverage.coverage {
            if timeframe == TIMEFRAME
                && sources
                    .iter()
                    .any(|(source, scope)| source == BOARD_SOURCE && scope == COVERAGE_SCOPE_ALL)
            {
                let day = NaiveDate::parse_from_str(day_iso, "%Y-%m-%d").map_err(|_| {
                    IngestError::Runtime(format!("Invalid isoformat string: {day_iso:?}"))
                })?;
                self.history.covered.insert(ordinal_of(day));
            }
        }
        Ok(())
    }

    /// One bar row. A bar is one per symbol and session (the Korean date of its label); of a
    /// session's rows the highest revision is kept (the first of equals). A row of a session the
    /// symbol already holds under **another label** is counted in
    /// [`BarsHistory::split_labels`] — never dropped without a trace.
    pub fn add_row(&mut self, bar: BarPoint<'_>) {
        let BarPoint {
            instrument_id,
            ts_ns,
            high,
            low,
            close,
            price_scale,
            revision,
        } = bar;
        let day = ordinal_of_ts(ts_ns);
        if !(self.lo <= day && day <= self.hi) {
            return;
        }
        self.history.trading.insert(day);
        if !self.wanted.contains(instrument_id) {
            return;
        }
        let points = self.raw.entry(instrument_id.to_string()).or_default();
        let held = points.get(&day);
        if held.is_some_and(|held| held.1 != ts_ns) {
            self.history.split_labels += 1;
        }
        let replace = held.is_none_or(|held| revision > held.0);
        if replace {
            points.insert(
                day,
                (
                    revision,
                    ts_ns,
                    ticks_to_f64(high, price_scale),
                    ticks_to_f64(low, price_scale),
                    ticks_to_f64(close, price_scale),
                ),
            );
        }
    }

    /// The history.
    pub fn finish(mut self) -> BarsHistory {
        let low_ratio = 1.0 - PRICE_LIMIT - RATIO_SLACK;
        let high_ratio = 1.0 + PRICE_LIMIT + RATIO_SLACK;
        for (symbol, points) in self.raw {
            let mut series = Series::default();
            for (day, (_rev, _label, high, low, close)) in points {
                series.days.push(day);
                series.highs.push(high);
                series.lows.push(low);
                series.closes.push(close);
            }
            series.jumps.push(0);
            for pair in series.closes.windows(2) {
                let (previous, current) = (pair[0], pair[1]);
                let ratio = if previous > 0.0 {
                    current / previous
                } else {
                    f64::INFINITY
                };
                let outside = !(low_ratio <= ratio && ratio <= high_ratio);
                let last = *series.jumps.last().expect("seeded");
                series.jumps.push(last + u32::from(outside));
            }
            self.history.series.insert(symbol, series);
        }
        self.history
    }
}

/// One board line: the symbol and its published high, low, close and change (exact decimals).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardQuote {
    /// Symbol.
    pub symbol: String,
    /// High.
    pub high: Dec,
    /// Low.
    pub low: Dec,
    /// Close.
    pub close: Dec,
    /// Change vs the previous close (signed).
    pub change: Dec,
}

/// One day's count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DayCount {
    /// New highs.
    pub highs: u32,
    /// New lows.
    pub lows: u32,
    /// Symbols counted.
    pub counted: u32,
    /// Too little window history.
    pub short: u32,
    /// A limit-breaking step in the window.
    pub jumped: u32,
    /// Base price ≠ the history's last close.
    pub rebased: u32,
    /// Window sessions.
    pub window_sessions: usize,
}

fn decimal_error(err: DecimalError) -> IngestError {
    match err {
        DecimalError::InvalidOperation => IngestError::InvalidOperation,
        other => IngestError::Runtime(other.to_string()),
    }
}

fn bisect_left(values: &[i64], x: i64) -> usize {
    values.partition_point(|v| *v < x)
}

/// Count one day — `Ok(Err(reason))` when the window does not qualify (`count_day`).
///
/// # Errors
///
/// A board value Python cannot subtract (`inf - inf`, a signalling NaN).
pub fn count_day(
    day: NaiveDate,
    quotes: &[BoardQuote],
    history: &BarsHistory,
    board_days: &BTreeSet<i64>,
) -> Result<Result<DayCount, String>, IngestError> {
    let d = ordinal_of(day);
    let start = d - WINDOW_DAYS;
    let known_days: BTreeSet<i64> = history.trading.union(board_days).copied().collect();
    let sessions: Vec<i64> = known_days.range(start..d).copied().collect();
    if sessions.is_empty() {
        return Ok(Err(format!("{day}: 52주 창 안 거래일이 lake 에 없다")));
    }
    let uncovered: Vec<i64> = sessions
        .iter()
        .copied()
        .filter(|x| !history.covered.contains(x))
        .collect();
    if let (Some(first), Some(last)) = (uncovered.first(), uncovered.last()) {
        return Ok(Err(format!(
            "{day}: 52주 창 거래일 {}일 중 KRX 보드 전체 수집이 없는 날 {}일({}~{}) — bars 보드 백필(`scripts/ops/backfill_krx_board.py`)·매일 적재 뒤 다음 실행이 다시 본다",
            sessions.len(),
            uncovered.len(),
            date_of(*first),
            date_of(*last)
        )));
    }
    let known = *known_days.first().expect("sessions is not empty");
    if known > start + REACH_DAYS {
        return Ok(Err(format!(
            "{day}: lake bars 이력이 52주 창을 덮지 않는다(첫 거래일 {} > 창 시작 {})",
            date_of(known),
            date_of(start)
        )));
    }
    let need = (MIN_SHARE * sessions.len() as f64).ceil() as usize;
    let mut count = DayCount {
        highs: 0,
        lows: 0,
        counted: 0,
        short: 0,
        jumped: 0,
        rebased: 0,
        window_sessions: sessions.len(),
    };
    for quote in quotes {
        let Some(series) = history.series.get(&quote.symbol) else {
            count.short += 1;
            continue;
        };
        let i0 = bisect_left(&series.days, start);
        let i1 = bisect_left(&series.days, d);
        if i1 - i0 < need {
            count.short += 1;
            continue;
        }
        if series.jumps[i1 - 1] - series.jumps[i0] > 0 {
            count.jumped += 1;
            continue;
        }
        let last = series.closes[i1 - 1];
        let base = quote
            .close
            .sub(&quote.change)
            .map_err(decimal_error)?
            .to_f64();
        if (base - last).abs() > 1e-6 * 1.0f64.max(last.abs()) {
            count.rebased += 1;
            continue;
        }
        count.counted += 1;
        let window_high = series.highs[i0..i1]
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, py_max);
        let window_low = series.lows[i0..i1]
            .iter()
            .copied()
            .fold(f64::INFINITY, py_min);
        if quote.high.to_f64() > window_high {
            count.highs += 1;
        }
        if quote.low.to_f64() < window_low {
            count.lows += 1;
        }
    }
    Ok(Ok(count))
}

/// Python `max()` over floats keeps the first of equals and never picks a NaN after a number.
fn py_max(held: f64, x: f64) -> f64 {
    if x > held { x } else { held }
}

fn py_min(held: f64, x: f64) -> f64 {
    if x < held { x } else { held }
}

/// What a day produced, in order (`derive_rows`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DayEvent {
    /// A day with no rows and its reason (a `skipped` line).
    Skip(String),
    /// A counted day: two rows (`HIGH_ID` = `highs`, `LOW_ID` = `lows`, `sample_n` = `counted`),
    /// then, when some symbols were not counted, the `skipped` line that says so.
    Count {
        /// `YYYY-MM-DD`.
        day: String,
        /// The count.
        count: DayCount,
        /// The not-counted note.
        note: Option<String>,
    },
}

/// Count every board day (`quotes_by_day` keys are `YYYY-MM-DD`; a day with no quotes is
/// skipped silently, as in Python).
///
/// # Errors
///
/// As [`count_day`]; a key that is not a date.
pub fn derive_days(
    quotes_by_day: &BTreeMap<String, Vec<BoardQuote>>,
    history: &BarsHistory,
) -> Result<Vec<DayEvent>, IngestError> {
    let parse = |day: &str| {
        NaiveDate::parse_from_str(day, "%Y-%m-%d")
            .map_err(|_| IngestError::Runtime(format!("Invalid isoformat string: {day:?}")))
    };
    let mut board_days = BTreeSet::new();
    for (day, quotes) in quotes_by_day {
        if !quotes.is_empty() {
            board_days.insert(ordinal_of(parse(day)?));
        }
    }
    let both = format!("{HIGH_ID}·{LOW_ID}");
    let mut out = Vec::new();
    for (day_iso, quotes) in quotes_by_day {
        if quotes.is_empty() {
            continue;
        }
        let count = match count_day(parse(day_iso)?, quotes, history, &board_days)? {
            Err(reason) => {
                out.push(DayEvent::Skip(format!("{both} {reason}")));
                continue;
            }
            Ok(count) => count,
        };
        if count.counted == 0 {
            out.push(DayEvent::Skip(format!(
                "{both} {day_iso}: 셀 수 있는 종목 0개(이력 부족 {} · 가격 불연속 {} · 기준가 불일치 {}) — 행 없음",
                count.short, count.jumped, count.rebased
            )));
            continue;
        }
        let excluded = count.short + count.jumped + count.rebased;
        let note = (excluded > 0).then(|| {
            format!(
                "{both} {day_iso}: 보드 {}종목 중 {excluded}종목은 세지 않음(52주 이력 {WINDOW_DAYS}일 창 거래일 {}일의 90% 미만 {} · 가격제한폭 밖 불연속 {} · 기준가 ≠ 이력 마지막 종가 {})",
                count.counted + excluded,
                count.window_sessions,
                count.short,
                count.jumped,
                count.rebased
            )
        });
        out.push(DayEvent::Count {
            day: day_iso.clone(),
            count,
            note,
        });
    }
    Ok(out)
}

/// The history range `derive_rows` reads for these days: `(first − 364 days, last − 1 day)`.
///
/// # Errors
///
/// A key that is not a date.
pub fn history_range(
    quotes_by_day: &BTreeMap<String, Vec<BoardQuote>>,
) -> Result<Option<(NaiveDate, NaiveDate)>, IngestError> {
    let (Some(first), Some(last)) = (
        quotes_by_day.keys().next(),
        quotes_by_day.keys().next_back(),
    ) else {
        return Ok(None);
    };
    let parse = |day: &str| {
        NaiveDate::parse_from_str(day, "%Y-%m-%d")
            .map_err(|_| IngestError::Runtime(format!("Invalid isoformat string: {day:?}")))
    };
    let first = parse(first)?;
    let last = parse(last)?;
    Ok(Some((
        first - chrono::Duration::days(WINDOW_DAYS),
        last - chrono::Duration::days(1),
    )))
}
