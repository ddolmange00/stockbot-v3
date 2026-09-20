//! Data-quality gates — pure port of `stockbot/market_data/gates/data_quality_gate.py`
//! (KR scan funnel) and `stockbot/market_data/us_gates.py` (US funnel).
//!
//! Both answer the same question in their own market's shape: *may this data be
//! scouted on?* Both refuse rather than repair. A broken row means the feed is
//! lying, and a lying feed is reported, never averaged away.
//!
//! **KR** ([`check_quality`]) classifies a scan's symbols in parallel:
//! CORRUPT **and** STALE are both collected and both reported, while the
//! scan-level verdict keeps the CORRUPT > STALE > OK priority. Collapsing to a
//! single status is what used to mask stale symbols whenever any corrupt symbol
//! existed, letting them pass silently into scouting.
//!
//! **US** ([`check_us_bars_quality`], [`check_us_liquidity`]) mirrors the KR
//! roles — look-ahead cut, bar integrity, freshness, depth, then a 20-session
//! liquidity floor — without importing them, because the US layer may not reach
//! into KR modules.
//!
//! What the type system already guarantees, and what therefore disappears from
//! the ported predicates:
//!
//! * OHLC are integer ticks ([`Price`]), so `math.isfinite` on a price and
//!   Python's `isinstance(v, (int, float))` are structural. What remains — the
//!   **positivity** and **ordering** checks (`open <= 0`, `high < low`, ...) —
//!   is implemented, because a gate must be able to *classify* a hostile bar,
//!   not refuse to hold one. [`Ohlc::new`] therefore enforces a shared scale and
//!   nothing else.
//! * `volume` is an `i64`, so only the `>= 0` half of Python's check survives.
//! * the four KR statistics (`market_cap_krw`, `atr_14`, `avg_volume_20`,
//!   `rvol`) stay `f64` and keep their full non-finite check: they are
//!   provider-computed statistics and NaN compares `False` against every
//!   inequality, which is exactly how a NaN bar used to be stamped OK.
//!
//! Dates arrive as [`NaiveDate`]. The Python gates parse `"%Y-%m-%d"` (KR) and
//! compare `"YYYYMMDD"` strings (US); zero-padded lexicographic order and civil
//! date order coincide, so the comparisons are unchanged, and the "unparseable
//! date ⇒ stale" branch survives as [`QualityBar::trading_date`] being `None`.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use stock_domain::numeric::Price;

use crate::bar::to_f64;
use crate::error::KernelError;

// ── shared bar shape ────────────────────────────────────────────────────────

/// The four prices of one bar at a single shared scale.
///
/// Deliberately **not** a [`crate::bar::Bar`]: `Bar::new` enforces
/// `low <= min(open, close) <= max(open, close) <= high` and positivity, which
/// are precisely the violations these gates exist to detect and report. The one
/// invariant enforced here is the shared scale, without which the integer
/// comparisons below would be meaningless.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Ohlc {
    open: Price,
    high: Price,
    low: Price,
    close: Price,
}

impl Ohlc {
    /// Builds an OHLC tuple, refusing mixed scales. Hostile values (negative,
    /// inverted) are accepted on purpose — classifying them is the gate's job.
    pub fn new(open: Price, high: Price, low: Price, close: Price) -> Result<Ohlc, KernelError> {
        let scale = open.scale();
        for price in [high, low, close] {
            if price.scale() != scale {
                return Err(KernelError::MixedScale {
                    left: scale,
                    right: price.scale(),
                });
            }
        }
        Ok(Ohlc {
            open,
            high,
            low,
            close,
        })
    }

    /// Open price.
    pub const fn open(self) -> Price {
        self.open
    }
    /// High price.
    pub const fn high(self) -> Price {
        self.high
    }
    /// Low price.
    pub const fn low(self) -> Price {
        self.low
    }
    /// Close price.
    pub const fn close(self) -> Price {
        self.close
    }
    /// Scale shared by the four prices.
    pub const fn scale(self) -> u8 {
        self.open.scale()
    }
}

// ── KR gate ─────────────────────────────────────────────────────────────────

/// Provider name used when the caller does not name one.
pub const DEFAULT_PROVIDER: &str = "pykrx";

/// Scan-level data-quality verdict.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum QualityStatus {
    /// No symbol was corrupt or stale.
    Ok,
    /// At least one symbol was stale and none was corrupt.
    Stale,
    /// At least one symbol was corrupt. Outranks [`QualityStatus::Stale`].
    Corrupt,
}

impl QualityStatus {
    /// Every variant, in declaration order.
    pub const ALL: [QualityStatus; 3] = [
        QualityStatus::Ok,
        QualityStatus::Stale,
        QualityStatus::Corrupt,
    ];

    /// Contract string, byte-identical to the Python status.
    pub const fn code(self) -> &'static str {
        match self {
            QualityStatus::Ok => "OK",
            QualityStatus::Stale => "STALE",
            QualityStatus::Corrupt => "CORRUPT",
        }
    }
}

/// The KR scanner's per-symbol bar, reduced to the fields the gate reads.
///
/// `trading_date == None` is the Python `strptime` failure: an unreadable date
/// is stale, never "probably today".
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct QualityBar {
    trading_date: Option<NaiveDate>,
    ohlc: Ohlc,
    volume: i64,
    stats: QualityBarStats,
}

/// The provider-computed statistics the corrupt check inspects.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct QualityBarStats {
    /// Market capitalisation in KRW.
    pub market_cap_krw: f64,
    /// 20-session average daily volume.
    pub avg_volume_20: f64,
    /// 14-session average true range.
    pub atr_14: f64,
    /// Relative volume (`volume / avg_volume_20`).
    pub rvol: f64,
}

impl QualityBar {
    /// Builds a scanner bar. Only [`Ohlc`]'s shared-scale invariant applies;
    /// every quality defect stays representable so the gate can name it.
    pub const fn new(
        trading_date: Option<NaiveDate>,
        ohlc: Ohlc,
        volume: i64,
        stats: QualityBarStats,
    ) -> QualityBar {
        QualityBar {
            trading_date,
            ohlc,
            volume,
            stats,
        }
    }

    /// Exchange-local trading date, or `None` when it could not be read.
    pub const fn trading_date(&self) -> Option<NaiveDate> {
        self.trading_date
    }
    /// The bar's prices.
    pub const fn ohlc(&self) -> Ohlc {
        self.ohlc
    }
    /// Traded volume.
    pub const fn volume(&self) -> i64 {
        self.volume
    }
    /// The provider-computed statistics.
    pub const fn stats(&self) -> QualityBarStats {
        self.stats
    }
}

/// File-stamp provenance written into a candidate file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataQuality {
    /// Scan-level verdict.
    pub status: QualityStatus,
    /// Provider that produced the bars.
    pub provider: String,
    /// The **winning-status** symbol list (see
    /// [`QualityResult::to_data_quality`]).
    pub stale_symbols: Vec<String>,
}

/// Parallel-collected data-quality report: corrupt **and** stale, both surfaced.
///
/// `corrupt_symbols` and `stale_symbols` are disjoint (a symbol is corrupt XOR
/// stale — corrupt wins per symbol). [`QualityResult::dirty_symbols`] is their
/// union: every symbol excluded from scouting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QualityResult {
    status: QualityStatus,
    provider: String,
    corrupt_symbols: Vec<String>,
    stale_symbols: Vec<String>,
}

impl QualityResult {
    /// Assembles a report. Symbol lists are stored as given; [`check_quality`]
    /// passes them sorted.
    pub fn new(
        status: QualityStatus,
        provider: &str,
        corrupt_symbols: Vec<String>,
        stale_symbols: Vec<String>,
    ) -> QualityResult {
        QualityResult {
            status,
            provider: provider.to_string(),
            corrupt_symbols,
            stale_symbols,
        }
    }

    /// Scan-level verdict (CORRUPT > STALE > OK).
    pub const fn status(&self) -> QualityStatus {
        self.status
    }
    /// Provider that produced the bars.
    pub fn provider(&self) -> &str {
        &self.provider
    }
    /// Symbols whose bar was corrupt.
    pub fn corrupt_symbols(&self) -> &[String] {
        &self.corrupt_symbols
    }
    /// Symbols whose bar was stale (and not corrupt).
    pub fn stale_symbols(&self) -> &[String] {
        &self.stale_symbols
    }

    /// Every symbol excluded from scouting (corrupt ∪ stale), sorted and deduped.
    pub fn dirty_symbols(&self) -> Vec<String> {
        let mut all: Vec<String> = self
            .corrupt_symbols
            .iter()
            .chain(self.stale_symbols.iter())
            .cloned()
            .collect();
        all.sort();
        all.dedup();
        all
    }

    /// File-stamp [`DataQuality`].
    ///
    /// `stale_symbols` carries the **winning-status** list (the corrupt list
    /// when the status is CORRUPT, otherwise the stale list), which reproduces
    /// the legacy single-status stamp byte for byte on any single-defect input
    /// — the candidate-file provenance contract.
    pub fn to_data_quality(&self) -> DataQuality {
        let winning = if self.status == QualityStatus::Corrupt {
            &self.corrupt_symbols
        } else {
            &self.stale_symbols
        };
        DataQuality {
            status: self.status,
            provider: self.provider.clone(),
            stale_symbols: winning.clone(),
        }
    }
}

/// Classifies a scan's bars: corrupt and stale collected in parallel.
///
/// `expected_bar_date` = the latest **completed** trading session the scan's
/// data should reflect. When supplied, a bar is stale unless its date is
/// exactly that session — weekend/holiday-safe, and it also catches a bar
/// *newer* than the session (a partial-bar leak or a future-dated row). This is
/// required for a premarket scan, where `trading_date` (today) is deliberately
/// ahead of the freshest completed bar and the legacy calendar-day heuristic
/// would mark the whole universe stale across a weekend.
///
/// When omitted, the legacy rule applies: stale iff the bar is more than one
/// calendar day behind `trading_date`.
///
/// An empty input is `STALE` — a scan with no bars has not seen the market.
///
/// Python's unused `now` parameter is dropped; the gate never reads a clock.
pub fn check_quality(
    bars: &BTreeMap<String, QualityBar>,
    trading_date: NaiveDate,
    provider: &str,
    expected_bar_date: Option<NaiveDate>,
) -> QualityResult {
    if bars.is_empty() {
        return QualityResult::new(QualityStatus::Stale, provider, Vec::new(), Vec::new());
    }
    let reference = expected_bar_date.unwrap_or(trading_date);
    let exact = expected_bar_date.is_some();

    let mut corrupt: Vec<String> = Vec::new();
    let mut stale: Vec<String> = Vec::new();
    for (symbol, bar) in bars {
        if is_corrupt(bar) {
            corrupt.push(symbol.clone());
        } else if is_stale(bar, reference, exact) {
            stale.push(symbol.clone());
        }
    }
    let status = if corrupt.is_empty() {
        if stale.is_empty() {
            QualityStatus::Ok
        } else {
            QualityStatus::Stale
        }
    } else {
        QualityStatus::Corrupt
    };
    corrupt.sort();
    stale.sort();
    QualityResult::new(status, provider, corrupt, stale)
}

/// Is this bar corrupt?
///
/// The non-finite check runs first and covers the four statistics: NaN compares
/// `false` against every inequality below, so a NaN bar would otherwise be
/// stamped healthy. Prices are integer ticks and volume an `i64`, so their
/// finiteness is structural (see the module docs).
pub fn is_corrupt(bar: &QualityBar) -> bool {
    let stats = bar.stats;
    let numerics = [
        stats.market_cap_krw,
        stats.atr_14,
        stats.avg_volume_20,
        stats.rvol,
    ];
    if !numerics.iter().all(|value| value.is_finite()) {
        return true;
    }
    let ohlc = bar.ohlc;
    let (open, high, low, close) = (
        ohlc.open().raw(),
        ohlc.high().raw(),
        ohlc.low().raw(),
        ohlc.close().raw(),
    );
    open <= 0
        || high <= 0
        || low <= 0
        || close <= 0
        || bar.volume < 0
        || high < low
        || high < open
        || high < close
        || low > open
        || low > close
        || stats.atr_14 < 0.0
        || stats.avg_volume_20 < 0.0
}

/// Is this bar older than the reference session?
///
/// * `exact` — stale iff the bar's date differs from `reference` (the latest
///   completed session), in either direction.
/// * otherwise — the legacy rule: stale iff the bar is more than one calendar
///   day behind `reference`.
///
/// An unreadable bar date (`None`) is stale, matching Python's `ValueError`
/// branch. The reference date cannot be unreadable here: it arrives parsed.
pub fn is_stale(bar: &QualityBar, reference: NaiveDate, exact: bool) -> bool {
    let Some(bar_date) = bar.trading_date else {
        return true;
    };
    if exact {
        return bar_date != reference;
    }
    // `bar < reference - 1 day` ⟺ the signed day difference is below -1.
    bar_date.signed_duration_since(reference).num_days() < -1
}

// ── US gates ────────────────────────────────────────────────────────────────

/// Default ceiling on a mid-series calendar gap, in sessions.
pub const DEFAULT_MAX_STALE_SESSIONS_GAP: i64 = 5;
/// Weekend/holiday slack added to the gap ceiling before it is enforced.
pub const HISTORY_HOLE_SLACK_DAYS: i64 = 4;
/// Sessions averaged by the liquidity floor.
pub const ADV_WINDOW: usize = 20;

/// One completed US daily bar.
///
/// As with [`QualityBar`], only the shared-scale invariant is enforced: the
/// integrity check must be able to hold and then reject a broken row.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct UsDailyBar {
    date: NaiveDate,
    ohlc: Ohlc,
    volume: i64,
}

impl UsDailyBar {
    /// Builds a daily bar.
    pub const fn new(date: NaiveDate, ohlc: Ohlc, volume: i64) -> UsDailyBar {
        UsDailyBar { date, ohlc, volume }
    }

    /// Exchange-local trading date.
    pub const fn date(&self) -> NaiveDate {
        self.date
    }
    /// The bar's prices.
    pub const fn ohlc(&self) -> Ohlc {
        self.ohlc
    }
    /// Traded volume.
    pub const fn volume(&self) -> i64 {
        self.volume
    }
}

/// Why a US daily history was refused. Renders byte-identically to Python.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum UsQualityReason {
    /// Every bar was dated after the latest completed session.
    NoCompletedBars,
    /// A row failed the integrity check.
    CorruptBar(NaiveDate),
    /// The completed dates were unsorted or contained a duplicate.
    UnsortedOrDuplicateDates,
    /// The newest completed bar is older than the latest completed session.
    StaleTail(NaiveDate),
    /// Fewer completed bars than required.
    ShortHistory(usize),
    /// A mid-series calendar gap wider than the ceiling.
    HistoryHole {
        /// Date before the gap.
        previous: NaiveDate,
        /// Date after the gap.
        current: NaiveDate,
    },
}

impl UsQualityReason {
    /// Stable prefix of [`UsQualityReason::message`].
    pub const fn code(&self) -> &'static str {
        match self {
            UsQualityReason::NoCompletedBars => "no_completed_bars",
            UsQualityReason::CorruptBar(_) => "corrupt_bar",
            UsQualityReason::UnsortedOrDuplicateDates => "unsorted_or_duplicate_dates",
            UsQualityReason::StaleTail(_) => "stale_tail",
            UsQualityReason::ShortHistory(_) => "short_history",
            UsQualityReason::HistoryHole { .. } => "history_hole",
        }
    }

    /// The Python reason string, byte for byte.
    pub fn message(&self) -> String {
        match self {
            UsQualityReason::NoCompletedBars | UsQualityReason::UnsortedOrDuplicateDates => {
                self.code().to_string()
            }
            UsQualityReason::CorruptBar(date) => format!("corrupt_bar:{}", ymd8(*date)),
            UsQualityReason::StaleTail(date) => format!("stale_tail:{}", ymd8(*date)),
            UsQualityReason::ShortHistory(count) => format!("short_history:{count}"),
            UsQualityReason::HistoryHole { previous, current } => {
                format!("history_hole:{}->{}", ymd8(*previous), ymd8(*current))
            }
        }
    }
}

/// `YYYYMMDD`, the shape the US feed's date strings carry.
fn ymd8(date: NaiveDate) -> String {
    date.format("%Y%m%d").to_string()
}

/// Quality verdict over a symbol's daily history.
///
/// `bars` is the usable completed-bar series (ascending, today's partial bar
/// cut). A failed verdict still carries what it saw; nothing is dropped
/// silently.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsBarsVerdict {
    /// Did the history pass?
    pub ok: bool,
    /// The completed-bar series the verdict was formed on.
    pub bars: Vec<UsDailyBar>,
    /// Why it failed.
    pub reason: Option<UsQualityReason>,
}

/// Thresholds for [`check_us_bars_quality`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct UsBarsSpec {
    /// Newest completed US session at scan time. Bars after it are cut.
    pub latest_completed: NaiveDate,
    /// Minimum completed bars required.
    pub min_bars: usize,
    /// Mid-series gap ceiling, in sessions.
    pub max_stale_sessions_gap: i64,
}

impl UsBarsSpec {
    /// Spec with the default gap ceiling.
    pub const fn new(latest_completed: NaiveDate, min_bars: usize) -> UsBarsSpec {
        UsBarsSpec {
            latest_completed,
            min_bars,
            max_stale_sessions_gap: DEFAULT_MAX_STALE_SESSIONS_GAP,
        }
    }
}

/// Is this row internally coherent?
///
/// Python additionally asserts `isinstance(..., (int, float))` and
/// `math.isfinite(...)` on every field; both are structural here (integer-tick
/// prices, `i64` volume), so what remains is positivity, `high >= low` and a
/// non-negative volume.
pub fn bar_is_sane(bar: &UsDailyBar) -> bool {
    let ohlc = bar.ohlc;
    if [ohlc.open(), ohlc.high(), ohlc.low(), ohlc.close()]
        .iter()
        .any(|price| price.raw() <= 0)
    {
        return false;
    }
    if ohlc.high().raw() < ohlc.low().raw() {
        return false;
    }
    bar.volume >= 0
}

/// Integrity and freshness verdict on a daily history.
///
/// * **look-ahead cut** — bars dated after `latest_completed` are dropped; a
///   partial today-bar must never feed momentum/RVOL math.
/// * **integrity** — a non-positive or inverted row fails the whole symbol: a
///   broken row means the feed is lying, and dropping the symbol is honest
///   where "fixing" its data is not.
/// * **freshness** — the newest completed bar must be `latest_completed`
///   itself; a lagging tail is a stale or halted symbol.
/// * **depth** — fewer than `min_bars` completed bars is insufficient history,
///   reported as such rather than scored as weak.
/// * **holes** — any single calendar gap wider than
///   `max_stale_sessions_gap + HISTORY_HOLE_SLACK_DAYS` fails the symbol.
pub fn check_us_bars_quality(bars: &[UsDailyBar], spec: &UsBarsSpec) -> UsBarsVerdict {
    let completed: Vec<UsDailyBar> = bars
        .iter()
        .copied()
        .filter(|bar| bar.date <= spec.latest_completed)
        .collect();
    if completed.is_empty() {
        return UsBarsVerdict {
            ok: false,
            bars: Vec::new(),
            reason: Some(UsQualityReason::NoCompletedBars),
        };
    }
    for bar in &completed {
        if !bar_is_sane(bar) {
            return UsBarsVerdict {
                ok: false,
                bars: Vec::new(),
                reason: Some(UsQualityReason::CorruptBar(bar.date)),
            };
        }
    }
    let dates: Vec<NaiveDate> = completed.iter().map(|bar| bar.date).collect();
    let mut ordered = dates.clone();
    ordered.sort_unstable();
    ordered.dedup();
    if dates != ordered {
        return UsBarsVerdict {
            ok: false,
            bars: Vec::new(),
            reason: Some(UsQualityReason::UnsortedOrDuplicateDates),
        };
    }
    let Some(newest) = completed.last().copied() else {
        return UsBarsVerdict {
            ok: false,
            bars: Vec::new(),
            reason: Some(UsQualityReason::NoCompletedBars),
        };
    };
    if newest.date != spec.latest_completed {
        return UsBarsVerdict {
            ok: false,
            bars: completed,
            reason: Some(UsQualityReason::StaleTail(newest.date)),
        };
    }
    if completed.len() < spec.min_bars {
        let count = completed.len();
        return UsBarsVerdict {
            ok: false,
            bars: completed,
            reason: Some(UsQualityReason::ShortHistory(count)),
        };
    }
    let ceiling = spec.max_stale_sessions_gap + HISTORY_HOLE_SLACK_DAYS;
    for pair in completed.windows(2) {
        let (previous, current) = (pair[0].date, pair[1].date);
        if current.signed_duration_since(previous).num_days() > ceiling {
            return UsBarsVerdict {
                ok: false,
                bars: completed,
                reason: Some(UsQualityReason::HistoryHole { previous, current }),
            };
        }
    }
    UsBarsVerdict {
        ok: true,
        bars: completed,
        reason: None,
    }
}

/// Why a symbol failed the liquidity floor.
#[derive(Clone, Debug, PartialEq)]
pub enum UsLiquidityReason {
    /// No completed bars to measure.
    NoBars,
    /// The last close is below the price floor.
    PriceBelowMin(Price),
    /// The 20-session average dollar volume is below the floor.
    AdvBelowMin(f64),
}

impl UsLiquidityReason {
    /// Stable prefix of [`UsLiquidityReason::message`].
    pub const fn code(&self) -> &'static str {
        match self {
            UsLiquidityReason::NoBars => "no_bars",
            UsLiquidityReason::PriceBelowMin(_) => "price_below_min",
            UsLiquidityReason::AdvBelowMin(_) => "adv_below_min",
        }
    }

    /// The Python reason string.
    ///
    /// The price is rendered through [`py_float_repr`] because Python
    /// interpolates `str(float)`; the ADV uses `{:.0}`, which rounds
    /// half-to-even in both languages.
    pub fn message(&self) -> String {
        match self {
            UsLiquidityReason::NoBars => self.code().to_string(),
            UsLiquidityReason::PriceBelowMin(price) => {
                format!("price_below_min:{}", py_float_repr(to_f64(*price)))
            }
            UsLiquidityReason::AdvBelowMin(adv) => format!("adv_below_min:{adv:.0}"),
        }
    }
}

/// `str(float)` as CPython renders it, for the ported reason strings.
///
/// Rust prints `3` where Python prints `3.0`, so an integral value gets its
/// `.0` back. The two agree over the magnitudes a USD price occupies; outside
/// roughly `[1e-4, 1e16)` Python switches to exponent notation and Rust does
/// not, which no price reaches.
pub fn py_float_repr(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.to_string();
    }
    let text = format!("{value}");
    if text.contains(['.', 'e', 'E']) {
        text
    } else {
        format!("{text}.0")
    }
}

/// Liquidity verdict on a completed-bar series.
#[derive(Clone, Debug, PartialEq)]
pub struct UsLiquidityVerdict {
    /// Did the symbol pass?
    pub ok: bool,
    /// 20-session average daily dollar volume, when it was computed.
    pub adv20_usd: Option<f64>,
    /// Why it failed.
    pub reason: Option<UsLiquidityReason>,
}

/// Thresholds for [`check_us_liquidity`], in USD.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct UsLiquidityParams {
    min_price_usd: f64,
    min_adv_usd: f64,
}

impl UsLiquidityParams {
    /// Builds the thresholds, refusing a non-finite one.
    ///
    /// Python would compare against a NaN threshold and pass every symbol;
    /// that silent opening of a gate is refused here instead.
    pub fn new(min_price_usd: f64, min_adv_usd: f64) -> Result<UsLiquidityParams, KernelError> {
        if !min_price_usd.is_finite() {
            return Err(KernelError::NonFinite("min_price_usd"));
        }
        if !min_adv_usd.is_finite() {
            return Err(KernelError::NonFinite("min_adv_usd"));
        }
        Ok(UsLiquidityParams {
            min_price_usd,
            min_adv_usd,
        })
    }

    /// Minimum last close.
    pub const fn min_price_usd(self) -> f64 {
        self.min_price_usd
    }
    /// Minimum 20-session average dollar volume.
    pub const fn min_adv_usd(self) -> f64 {
        self.min_adv_usd
    }
}

/// Local liquidity re-check on completed bars.
///
/// Server-side screens are point-in-time; this one is a 20-session average —
/// the durable illiquidity cut. `close * volume` is an imputed dollar volume
/// (official turnover units unconfirmed), which is what the KR filter does when
/// the official turnover column is absent.
pub fn check_us_liquidity(bars: &[UsDailyBar], params: &UsLiquidityParams) -> UsLiquidityVerdict {
    let Some(last) = bars.last() else {
        return UsLiquidityVerdict {
            ok: false,
            adv20_usd: None,
            reason: Some(UsLiquidityReason::NoBars),
        };
    };
    let close = last.ohlc.close();
    if to_f64(close) < params.min_price_usd {
        return UsLiquidityVerdict {
            ok: false,
            adv20_usd: None,
            reason: Some(UsLiquidityReason::PriceBelowMin(close)),
        };
    }
    let window = &bars[bars.len().saturating_sub(ADV_WINDOW)..];
    // Left-to-right accumulation, matching Python's `sum(...)` exactly.
    let mut total = 0.0_f64;
    for bar in window {
        total += to_f64(bar.ohlc.close()) * bar.volume as f64;
    }
    let adv = total / window.len() as f64;
    if adv < params.min_adv_usd {
        return UsLiquidityVerdict {
            ok: false,
            adv20_usd: Some(adv),
            reason: Some(UsLiquidityReason::AdvBelowMin(adv)),
        };
    }
    UsLiquidityVerdict {
        ok: true,
        adv20_usd: Some(adv),
        reason: None,
    }
}
