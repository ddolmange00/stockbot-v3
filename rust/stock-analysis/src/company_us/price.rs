//! `market_snapshot`, `technicals` (section `price_bars`) and `derived_metrics` — from the lake's
//! bars (contract map §2.2, lead 6e decisions 1–3 of 2026-10-15) instead of the KIS quote, daily
//! and minute REST calls of every analysis (`_load_market_once`, PUB:556-733).
//!
//! * **Basis**: the lake D1 view, capital-adjusted only (정민님's 2026-10-11 price policy; dividends
//!   not folded — the old documents' KIS `MODP=1` series folded them), after the view's last cut,
//!   at most [`MAX_BARS`] sessions, as known at the cutoff. The evidence names the basis
//!   ([`BASIS_NOTE`]) so a reader never compares it with an old document as equal. Bars the chart
//!   contract would refuse (non-finite, an impossible OHLC range) are left out and counted.
//! * **One read per batch**: [`read_daily_book`] decodes the D1 month partitions once for every
//!   ticker of a run (a month partition holds the whole market) — [`super::assemble_with`].
//! * **Completed bars** (`completed_daily_series`, `daily_analysis_basis.py`): a bar counts when its
//!   regular session (09:30–16:00 ET, 13:00 on early-close days, NYSE holidays — the
//!   `stock_data::calendar::us_rules` rules) had closed by the cutoff; FORMING · PRE_SESSION · FUTURE ·
//!   CLOSED_SESSION exclusions, the receipt (`DailyAnalysisBasis`) and its digests as the Python
//!   builds them. Both series are content-addressed (`bars_<sha>`) and stored in `chart_series.v1`
//!   with the document (the daily pin), the raw one named by the latest pointer as the Python store
//!   did.
//! * **Price** — never LIVE, `price_as_of` = the cutoff (the contract: the basis cutoff ≤ the price
//!   as-of), `provider_asof` = the print's own instant:
//!   - in a regular session: the latest completed minute the lake holds for it — the REST tape
//!     (`bars_rest`) in the session, the minute history (`bars`) after it ([`MINUTE_DATASETS`])
//!     (REFERENCE · `REGULAR`); none yet → the last session's close (REFERENCE ·
//!     `CLOSED_REFERENCE`);
//!   - between sessions: the last completed session's close — its D1 bar, else its last regular
//!     M1 minute (CLOSE · `CLOSED`).
//!
//!   No intraday chart pins (decision 3). The section is STALE when the completed bars do not reach
//!   the last completed session (the lake's D1 has not taken it yet).
//! * **Technicals** = the Python chain (`compute_technicals` → `attach_price_levels` →
//!   `attach_market_risk`) over the completed bars, on the shared kernels: `stock_data::screen::pyf`
//!   (SMA, Wilder ATR/RSI, Bollinger, the zigzag swings), `stock_data::screen::context` (the
//!   imputed volume-at-price overhead supply and value area) and `stock_data::factor` (beta and
//!   volatility against SPY's lake D1 on the shared dates — the Python's `S&P500(SPY)` benchmark).
//! * **Derived metrics**: the drawdown from the window's peak close / high (ties → the latest
//!   date) at the price; no market cap block (US: the identity's USD cap), no preferred spread.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use arrow::array::{Array, Int64Array, StringArray, UInt8Array, UInt32Array};
use chrono::{Datelike, NaiveDate, NaiveTime, TimeZone, Weekday};
use chrono_tz::America::New_York;
use chrono_tz::Asia::Seoul;
use stock_data::factor::{MARKET_RISK_MIN_OBS, MARKET_RISK_WINDOW_DAYS, compute_market_risk_f64};
use stock_data::screen::context::{OverheadBucket, overhead_supply_zone, value_area};
use stock_data::screen::pyf::{
    Ohlcv, bollinger_bands, finite_valid, nearest_swing_levels, sma, wilder_atr, wilder_rsi,
};
use stock_domain::market::MarketId;
use stock_lake::layout;
use stock_lake::reader::{StringEq, Verify, read_partition_where};

use crate::daily_view::{read_daily_panel, view_series};
use crate::error::{Result, invalid};
use crate::py_compat::{Dumps, Layout, PyDict, PyValue, isoformat_utc};
use crate::table::column;
use crate::time::{date_label, date_of, date32};

use super::{Evidence, Fail, Request, compact_sorted, revision};

/// The series' source label: the basis, stated.
pub const DAILY_SOURCE: &str = "lake_bars_d1_capital_adjusted";
/// The `price_bars` evidence source.
pub const SOURCE: &str = "lake_bars(d1_capital_adjusted+m1_regular)";
/// The raw series' session label.
pub const SESSION_RAW: &str = "US_AS_OF";
/// The completed series' session label (`{market}_COMPLETED_REGULAR`).
pub const SESSION_COMPLETED: &str = "US_COMPLETED_REGULAR";
/// Sessions kept at most (the Python's `_DAILY_TARGET_BARS`).
pub const MAX_BARS: usize = 1_000;
/// Calendar days read back from the cutoff (≥ [`MAX_BARS`] sessions).
const HISTORY_DAYS: i64 = 1_500;
/// The calendar named in the receipt (ASCII: it enters an `ensure_ascii` digest).
pub const CALENDAR_SOURCE: &str = "stock_data_calendar_us_rules:nyse_holidays+early_close_1300_et";
/// The benchmark lane.
pub const BENCHMARK: &str = "SPY";
/// The benchmark's label (`us_index_history.US_BENCHMARK_LABEL`).
pub const BENCHMARK_LABEL: &str = "S&P500(SPY)";
/// The basis note on the evidence.
pub const BASIS_NOTE: &str =
    "가격 기준: lake 일봉 자본조정(분할·병합) — 배당 미조정(옛 KIS MODP=1 문서와 지표 값 다름)";

const MA_WINDOWS: [usize; 5] = [5, 20, 60, 120, 240];
const RANGE_WINDOW: usize = 252;
const NS: i64 = 1_000_000_000;

/// One daily bar of the view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DayBar {
    /// `Date32`.
    pub day: i32,
    /// The prices and volume.
    pub ohlcv: Ohlcv,
}

impl DayBar {
    /// `YYYY-MM-DD`.
    pub fn date(&self) -> String {
        date_label(self.day)
    }
}

fn ohlcv(bars: &[DayBar]) -> Vec<Ohlcv> {
    bars.iter().map(|b| b.ohlcv).collect()
}

// ── the US calendar ─────────────────────────────────────────────────────────────────────────

/// NYSE trading days and early closes by year (`stock_data::calendar::us_rules`).
#[derive(Default)]
pub struct UsCalendar {
    holidays: BTreeMap<i32, BTreeSet<NaiveDate>>,
    early: BTreeMap<i32, BTreeSet<NaiveDate>>,
}

impl UsCalendar {
    /// Whether `date` is a trading day.
    pub fn trading(&mut self, date: NaiveDate) -> bool {
        if matches!(date.weekday(), Weekday::Sat | Weekday::Sun) {
            return false;
        }
        !self
            .holidays
            .entry(date.year())
            .or_insert_with(|| {
                stock_data::calendar::us_rules::us_market_holidays(date.year()).unwrap_or_default()
            })
            .contains(&date)
    }

    /// Whether `date` closes at 13:00 ET.
    pub fn early(&mut self, date: NaiveDate) -> bool {
        self.early
            .entry(date.year())
            .or_insert_with(|| {
                stock_data::calendar::us_rules::us_early_close_days(date.year()).unwrap_or_default()
            })
            .contains(&date)
    }

    /// The regular session of `day` (`Date32`) as UTC ns `(open, close)`; `None` = no session.
    pub fn bounds(&mut self, day: i32) -> Option<(i64, i64)> {
        let date = date_of(day)?;
        if !self.trading(date) {
            return None;
        }
        let at = |h: u32, m: u32| {
            New_York
                .from_local_datetime(&date.and_hms_opt(h, m, 0)?)
                .earliest()?
                .timestamp_nanos_opt()
        };
        let close = if self.early(date) {
            at(13, 0)?
        } else {
            at(16, 0)?
        };
        Some((at(9, 30)?, close))
    }

    /// The newest session that had closed by `cutoff_ns`, at most two weeks back: `(day, open,
    /// close)`.
    pub fn last_completed(&mut self, cutoff_ns: i64, from_day: i32) -> Option<(i32, i64, i64)> {
        (from_day - 14..=from_day).rev().find_map(|day| {
            self.bounds(day)
                .filter(|(_, close)| *close <= cutoff_ns)
                .map(|(open, close)| (day, open, close))
        })
    }
}

// ── the market a price section is of (company_kr shares these kernels) ─────────────────────

/// A market's regular sessions as the completed-bar receipt, the integrity count and the price
/// read them — [`UsCalendar`] (NYSE rules) or the KR calendar of `crate::company_kr`.
pub trait SessionCalendar {
    /// Whether `date` is a trading day.
    fn trading(&mut self, date: NaiveDate) -> bool;

    /// The regular session of `day` (`Date32`) as UTC ns `(open, close)`; `None` = no session.
    fn bounds(&mut self, day: i32) -> Option<(i64, i64)>;

    /// The calendar named in the receipt (`calendar_source`; ASCII — it enters a digest).
    fn source(&self) -> String;

    /// The newest session that had closed by `cutoff_ns`, at most two weeks back: `(day, open,
    /// close)`.
    fn last_completed(&mut self, cutoff_ns: i64, from_day: i32) -> Option<(i32, i64, i64)> {
        (from_day - 14..=from_day).rev().find_map(|day| {
            self.bounds(day)
                .filter(|(_, close)| *close <= cutoff_ns)
                .map(|(open, close)| (day, open, close))
        })
    }
}

impl SessionCalendar for UsCalendar {
    fn trading(&mut self, date: NaiveDate) -> bool {
        UsCalendar::trading(self, date)
    }

    fn bounds(&mut self, day: i32) -> Option<(i64, i64)> {
        UsCalendar::bounds(self, day)
    }

    fn source(&self) -> String {
        CALENDAR_SOURCE.to_string()
    }
}

/// What a market's price section states of its venue: the market code, the exchange zone and
/// the series labels (`build_chart_series` / `completed_daily_series`).
#[derive(Clone, Copy, Debug)]
pub struct Venue {
    /// `US` · `KR`.
    pub market: &'static str,
    /// The exchange time zone.
    pub tz: chrono_tz::Tz,
    /// Its IANA name (the series' `timezone`).
    pub timezone: &'static str,
    /// The raw series' session label.
    pub session_raw: &'static str,
    /// The completed series' session label (`{market}_COMPLETED_REGULAR`).
    pub session_completed: &'static str,
    /// The series' source label (the basis, stated).
    pub daily_source: &'static str,
}

/// The US venue (this module's constants).
pub const US_VENUE: Venue = Venue {
    market: "US",
    tz: New_York,
    timezone: "America/New_York",
    session_raw: SESSION_RAW,
    session_completed: SESSION_COMPLETED,
    daily_source: DAILY_SOURCE,
};

/// The cutoff's calendar day at the venue (`Date32`; `i32::MIN` when it has none).
pub fn local_day(venue: &Venue, cutoff_ns: i64) -> i32 {
    crate::time::session_date(venue.tz, cutoff_ns).map_or(i32::MIN, date32)
}

/// `expected_us_display_session`: `DAY` inside the KIS daytime venue (10:00–16:00 KST on a US
/// trading day), else the ET phase's name (`PRE` · `REGULAR` · `AFTER` · `CLOSED`).
pub fn expected_session(calendar: &mut UsCalendar, cutoff_ns: i64) -> String {
    let seconds = cutoff_ns.div_euclid(NS);
    let at = chrono::DateTime::from_timestamp(seconds, 0).unwrap_or_default();
    let kst = at.with_timezone(&Seoul);
    let day_open = NaiveTime::from_hms_opt(10, 0, 0).unwrap_or_default();
    let day_close = NaiveTime::from_hms_opt(16, 0, 0).unwrap_or_default();
    if (day_open..day_close).contains(&kst.time()) && calendar.trading(kst.date_naive()) {
        return "DAY".to_string();
    }
    let et = at.with_timezone(&New_York).date_naive();
    let (trading, early) = (calendar.trading(et), calendar.early(et));
    stock_data::calendar::session::us_session_phase(
        stock_data::calendar::session::local_minute(cutoff_ns, New_York),
        trading,
        early,
    )
    .code()
    .to_uppercase()
}

// ── reading ─────────────────────────────────────────────────────────────────────────────────

/// One ticker's view bars, or why there are none.
pub type Lane = std::result::Result<Vec<DayBar>, String>;

/// The D1 view of a batch at one cutoff ([`read_daily_book`]).
#[derive(Clone, Debug, Default)]
pub struct DailyBook {
    /// The cutoff it was read at.
    pub cutoff_ns: i64,
    /// Per ticker: the bars after the view's last cut, at most [`MAX_BARS`], oldest first.
    pub lanes: BTreeMap<String, Lane>,
    /// Per ticker: bars the chart contract would refuse, left out.
    pub dropped: BTreeMap<String, usize>,
}

impl DailyBook {
    /// The benchmark's closes by session.
    pub fn benchmark(&self) -> BTreeMap<i32, f64> {
        self.closes(BENCHMARK)
    }

    /// Lane `id`'s closes by session (empty when the book has no bars of it).
    pub fn closes(&self, id: &str) -> BTreeMap<i32, f64> {
        match self.lanes.get(id) {
            Some(Ok(bars)) => bars.iter().map(|b| (b.day, b.ohlcv.close)).collect(),
            _ => BTreeMap::new(),
        }
    }
}

/// The D1 view bars of `symbols` and the benchmark as known at `cutoff_ns`, sessions up to the
/// cutoff's New York day (module doc) — one decode of each month partition for the batch.
///
/// # Errors
///
/// The panel or its corporate-action basis cannot be read.
pub fn read_daily_book(canonical: &Path, symbols: &[String], cutoff_ns: i64) -> Result<DailyBook> {
    read_daily_book_in(
        canonical,
        MarketId::Us,
        &US_VENUE,
        symbols,
        &[BENCHMARK],
        cutoff_ns,
        MAX_BARS,
    )
}

/// [`read_daily_book`] of any market: the D1 view bars of `symbols` and the `lanes` beside them
/// (benchmarks) as known at `cutoff_ns`, sessions up to the cutoff's day at `venue`, at most
/// `max_bars` each.
///
/// # Errors
///
/// The panel or its corporate-action basis cannot be read.
pub fn read_daily_book_in(
    canonical: &Path,
    market: MarketId,
    venue: &Venue,
    symbols: &[String],
    lanes: &[&str],
    cutoff_ns: i64,
    max_bars: usize,
) -> Result<DailyBook> {
    let end_day = crate::time::session_date(venue.tz, cutoff_ns).ok_or_else(|| {
        invalid(format!(
            "company {}: the cutoff has no {} day",
            venue.market, venue.timezone
        ))
    })?;
    let start = end_day - chrono::Duration::days(HISTORY_DAYS);
    let mut wanted: HashSet<String> = symbols.iter().cloned().collect();
    for lane in lanes {
        wanted.insert((*lane).to_string());
    }
    let read = read_daily_panel(
        canonical,
        market,
        start,
        end_day,
        Some(wanted.clone()),
        Some(cutoff_ns),
    )?;
    let (views, refused) = view_series(canonical, market, &read, cutoff_ns)?;
    let mut book = DailyBook {
        cutoff_ns,
        ..DailyBook::default()
    };
    for id in wanted {
        if let Some(why) = refused.get(&id) {
            book.lanes.insert(id, Err(why.clone()));
            continue;
        }
        let Some(view) = views.get(&id) else {
            book.lanes.insert(id, Ok(Vec::new()));
            continue;
        };
        let from = view.cuts.iter().next_back().copied();
        let mut bars = Vec::with_capacity(view.days.len().min(max_bars));
        let mut dropped = 0_usize;
        for (i, day) in view.days.iter().enumerate() {
            if from.is_some_and(|cut| *day < cut) || *day > end_day {
                continue;
            }
            let bar = DayBar {
                day: date32(*day),
                ohlcv: Ohlcv {
                    open: view.open[i],
                    high: view.high[i],
                    low: view.low[i],
                    close: view.close[i],
                    volume: view.volume[i],
                },
            };
            if finite_valid(std::slice::from_ref(&bar.ohlcv)) {
                bars.push(bar);
            } else {
                dropped += 1;
            }
        }
        if bars.len() > max_bars {
            bars.drain(..bars.len() - max_bars);
        }
        if dropped > 0 {
            book.dropped.insert(id.clone(), dropped);
        }
        book.lanes.insert(id, Ok(bars));
    }
    Ok(book)
}

/// The regular-session minute datasets, by precedence at an equal minute: the provider's minute
/// history (`bars`, written after the day) over the collector's REST tape (`bars_rest`, written in
/// the session — `stock_stream::tape`). Extended-session and NXT minutes live elsewhere
/// (`bars_ext` · `bars_rest_ext` · `bars_nxt`) and are never a regular print.
pub const MINUTE_DATASETS: [(&str, u8); 2] = [("bars", 1), ("bars_rest", 0)];

/// The partitions of `dataset`'s M1 day `base` holding a committed generation: the day itself or
/// its `bucket=NN` children.
fn minute_partitions(canonical: &Path, dataset: &str, base: &str) -> Result<Vec<String>> {
    let dir = layout::partition_dir(canonical, dataset, base)?;
    if layout::read_current(&dir)?.is_some() {
        return Ok(vec![base.to_string()]);
    }
    let mut out = Vec::new();
    for (name, is_dir) in layout::list_dir(&dir)? {
        if is_dir
            && name.starts_with("bucket=")
            && layout::read_current(&dir.join(&name))?.is_some()
        {
            out.push(format!("{base}/{name}"));
        }
    }
    Ok(out)
}

/// The latest completed minute of `symbol` inside the regular session `bounds` of `day` in the
/// lake's regular minutes ([`MINUTE_DATASETS`]), knowable and received by the cutoff and received
/// after the minute ended (a row received before its end is a forming minute): `(close, minute end
/// ns)`. `None` when the lake holds none.
///
/// # Errors
///
/// A partition that cannot be read or did not verify.
pub fn last_minute(
    canonical: &Path,
    request: &Request,
    day: i32,
    bounds: (i64, i64),
) -> Result<Option<(f64, i64)>> {
    last_minute_in(canonical, super::MARKET, request, day, bounds)
}

/// [`last_minute`] in `market`'s M1 partitions (`market=<M>/tf=M1/date=<day>`).
///
/// # Errors
///
/// A partition that cannot be read or did not verify.
pub fn last_minute_in(
    canonical: &Path,
    market: &str,
    request: &Request,
    day: i32,
    bounds: (i64, i64),
) -> Result<Option<(f64, i64)>> {
    let base = format!("market={market}/tf=M1/date={}", date_label(day));
    let mut reads = Vec::new();
    for (dataset, rank) in MINUTE_DATASETS {
        for partition in minute_partitions(canonical, dataset, &base)? {
            reads.push((dataset, rank, partition));
        }
    }
    // ts → (dataset rank, revision, close) — of each minute the history's, then the highest
    // revision.
    let mut best: BTreeMap<i64, (u8, u32, f64)> = BTreeMap::new();
    for (dataset, rank, partition) in reads {
        let read = read_partition_where(
            canonical,
            dataset,
            &partition,
            Verify::Sha256,
            StringEq {
                column: "instrument_id",
                value: &request.symbol,
            },
        )?;
        if let Some(q) = read.quarantined.first() {
            return Err(invalid(format!(
                "{dataset}/{partition}: {} did not verify ({})",
                q.path, q.reason
            )));
        }
        for batch in &read.batches {
            let ids = column::<StringArray>(batch, "instrument_id")?;
            let ts = column::<Int64Array>(batch, "ts_ns")?;
            let close = column::<Int64Array>(batch, "close")?;
            let scale = column::<UInt8Array>(batch, "price_scale")?;
            let available = column::<Int64Array>(batch, "pit_available_at_ns")?;
            let quality = column::<StringArray>(batch, "quality")?;
            let revision = column::<UInt32Array>(batch, "revision")?;
            // `bars.v2`: the row's own receipt (`bars.v1` has none — its availability decides).
            let ingested = batch
                .column_by_name("ingested_at_ns")
                .and_then(|c| c.as_any().downcast_ref::<Int64Array>());
            for i in 0..batch.num_rows() {
                let end = ts.value(i) + 60 * NS;
                // A completed-bar observation of the regular session, knowable and received by
                // the cutoff (`lake_intraday.rs` "One minute row"; `ts_ns` labels the start).
                if ids.value(i) != request.symbol
                    || !matches!(quality.value(i), "HEALTHY" | "DEGRADED")
                    || ts.value(i) < bounds.0
                    || end > bounds.1
                    || end > request.cutoff_ns
                    || available.value(i) > request.cutoff_ns
                    || available.value(i) < end
                    || ingested.is_some_and(|c| !c.is_null(i) && c.value(i) > request.cutoff_ns)
                {
                    continue;
                }
                let value = close.value(i) as f64 / 10_f64.powi(i32::from(scale.value(i)));
                let key = (rank, revision.value(i));
                let slot = best.entry(ts.value(i)).or_insert((key.0, key.1, value));
                if key >= (slot.0, slot.1) {
                    *slot = (key.0, key.1, value);
                }
            }
        }
    }
    Ok(best
        .iter()
        .next_back()
        .map(|(ts, (_, _, close))| (*close, ts + 60 * NS))
        .filter(|(close, _)| close.is_finite() && *close > 0.0))
}

// ── series and the completed receipt ────────────────────────────────────────────────────────

fn bar_dict(bar: &DayBar) -> PyValue {
    let mut d = PyDict::new();
    d.set("date", bar.date());
    d.set("open", bar.ohlcv.open);
    d.set("high", bar.ohlcv.high);
    d.set("low", bar.ohlcv.low);
    d.set("close", bar.ohlcv.close);
    d.set("volume", bar.ohlcv.volume);
    PyValue::Dict(d)
}

/// A content-addressed `chart_series.v1` document (`build_chart_series._assemble`): its id and its
/// stored text (`json_document_text`).
pub fn series(
    request: &Request,
    session: &str,
    gap_count: Option<i64>,
    bars: &[DayBar],
) -> (String, String) {
    series_in(&US_VENUE, request, session, gap_count, bars)
}

/// [`series`] of `venue`'s market (its code, zone and source label).
pub fn series_in(
    venue: &Venue,
    request: &Request,
    session: &str,
    gap_count: Option<i64>,
    bars: &[DayBar],
) -> (String, String) {
    let mut content = PyDict::new();
    content.set("symbol", request.symbol.as_str());
    content.set("market", venue.market);
    content.set("interval", "1d");
    content.set("adjusted", true);
    content.set("timezone", venue.timezone);
    content.set("session", session);
    content.set("source", venue.daily_source);
    content.set("as_of", request.pit_cutoff.as_str());
    content.set("gap_count", gap_count.map_or(PyValue::Null, PyValue::Int));
    content.set("bars", PyValue::List(bars.iter().map(bar_dict).collect()));
    let id = revision("bars_", &compact_sorted(&PyValue::Dict(content.clone())));
    let mut doc = PyDict::new();
    doc.set("schema_version", "chart_series.v1");
    doc.set("bar_set_id", id.as_str());
    for (key, value) in content.entries() {
        doc.set(key.as_str(), value.clone());
    }
    let text = format!("{}\n", Dumps::WRITE_JSON.text(&PyValue::Dict(doc)));
    (id, text)
}

/// The calendar's sessions between the first and last bar and how many bars sit on one:
/// `(gap_count, coverage)` (`daily_series_integrity`).
pub fn integrity<C: SessionCalendar + ?Sized>(
    calendar: &mut C,
    bars: &[DayBar],
) -> (Option<i64>, Option<f64>) {
    let (Some(first), Some(last)) = (bars.first(), bars.last()) else {
        return (None, None);
    };
    let have: BTreeSet<i32> = bars.iter().map(|b| b.day).collect();
    let (mut expected, mut present) = (0_i64, 0_i64);
    for day in first.day..=last.day {
        if date_of(day).is_some_and(|d| calendar.trading(d)) {
            expected += 1;
            if have.contains(&day) {
                present += 1;
            }
        }
    }
    if expected == 0 {
        return (None, None);
    }
    (
        Some(expected - present),
        Some(present as f64 / expected as f64),
    )
}

/// The completed set and its receipt (`completed_daily_series` + `DailyAnalysisBasis.to_dict()`).
#[derive(Clone, Debug)]
pub struct Completed {
    /// The completed bars (empty = NOT_READY).
    pub bars: Vec<DayBar>,
    /// The completed series' id and text (`None` = NOT_READY).
    pub series: Option<(String, String)>,
    /// `DailyAnalysisBasis.to_dict()`.
    pub basis: PyValue,
    /// Its `revision` (`daily_basis_<sha>`).
    pub basis_revision: String,
    /// `calendar_revision`.
    pub calendar_revision: String,
    /// `blank_reason`.
    pub blank_reason: Option<String>,
    /// The last completed session's close instant (ns).
    pub completed_at_ns: Option<i64>,
}

/// The completed bars of `raw` (module doc).
pub fn complete(
    request: &Request,
    calendar: &mut UsCalendar,
    raw: &[DayBar],
    raw_id: &str,
    gap_count: Option<i64>,
) -> Completed {
    complete_in(&US_VENUE, request, calendar, raw, raw_id, gap_count)
}

/// [`complete`] at `venue` over `calendar` (its sessions and its `calendar_source`).
pub fn complete_in<C: SessionCalendar + ?Sized>(
    venue: &Venue,
    request: &Request,
    calendar: &mut C,
    raw: &[DayBar],
    raw_id: &str,
    gap_count: Option<i64>,
) -> Completed {
    let cutoff_day = date_label(local_day(venue, request.cutoff_ns));
    let calendar_source = calendar.source();
    let mut included: Vec<DayBar> = Vec::new();
    let mut excluded: Vec<(String, &'static str)> = Vec::new();
    let mut witnesses: Vec<PyValue> = Vec::new();
    let mut last_close: Option<i64> = None;
    for bar in raw {
        let date = bar.date();
        match calendar.bounds(bar.day) {
            None => {
                witnesses.push(PyValue::List(vec![
                    PyValue::from(date.as_str()),
                    PyValue::from("CLOSED"),
                ]));
                excluded.push((date, "CLOSED_SESSION"));
            }
            Some((open, close)) => {
                witnesses.push(PyValue::List(vec![
                    PyValue::from(date.as_str()),
                    PyValue::Int(open),
                    PyValue::Int(close),
                ]));
                if request.cutoff_ns < open {
                    let reason = if date == cutoff_day {
                        "PRE_SESSION"
                    } else {
                        "FUTURE"
                    };
                    excluded.push((date, reason));
                } else if request.cutoff_ns < close {
                    excluded.push((date, "FORMING"));
                } else {
                    included.push(*bar);
                    last_close = Some(close);
                }
            }
        }
    }
    // `json.dumps([calendar_source, witnesses], separators=(",", ":"))` (ASCII throughout).
    let witness_text = Dumps {
        layout: Layout::Compact,
        sort_keys: false,
        non_finite_null: false,
    }
    .text(&PyValue::List(vec![
        PyValue::from(calendar_source.as_str()),
        PyValue::List(witnesses),
    ]));
    let calendar_revision = revision("session_bounds_", &witness_text);
    let series = (!included.is_empty()).then(|| {
        series_in(
            venue,
            request,
            venue.session_completed,
            gap_count,
            &included,
        )
    });
    let corrupt = excluded.iter().any(|(_, r)| *r == "CLOSED_SESSION");
    let ready = series.is_some();
    let status = match (ready, corrupt) {
        (false, _) => "NOT_READY",
        (true, true) => "PARTIAL",
        (true, false) => "READY",
    };
    let blank_reason = match (ready, corrupt) {
        (false, _) => Some("기준 시각에 완료된 일봉 없음".to_string()),
        (true, true) => Some("원본의 휴장일 봉 제외 — 원천 자료 정합성 확인 필요".to_string()),
        (true, false) => None,
    };
    let text = |v: Option<String>| v.map_or(PyValue::Null, PyValue::Str);
    let mut basis = PyDict::new();
    basis.set("schema_version", "daily_analysis_basis.v1");
    basis.set("market", venue.market);
    basis.set("cutoff", request.pit_cutoff.as_str());
    basis.set("source_bar_revision", raw_id);
    basis.set(
        "completed_bar_revision",
        text(series.as_ref().map(|(id, _)| id.clone())),
    );
    basis.set("calendar_revision", calendar_revision.as_str());
    basis.set("calendar_source", calendar_source.as_str());
    basis.set(
        "completed_through",
        text(ready.then(|| included.last().map(DayBar::date)).flatten()),
    );
    basis.set(
        "completed_at",
        text(ready.then(|| last_close.map(isoformat_utc)).flatten()),
    );
    basis.set(
        "included_count",
        if ready { included.len() as i64 } else { 0 },
    );
    basis.set(
        "exclusions",
        PyValue::List(
            excluded
                .iter()
                .map(|(date, reason)| {
                    let mut e = PyDict::new();
                    e.set("date", date.as_str());
                    e.set("reason", *reason);
                    PyValue::Dict(e)
                })
                .collect(),
        ),
    );
    basis.set("status", status);
    basis.set("blank_reason", text(blank_reason.clone()));
    let basis = PyValue::Dict(basis);
    let basis_revision = revision("daily_basis_", &compact_sorted(&basis));
    Completed {
        bars: if ready { included } else { Vec::new() },
        series,
        basis,
        basis_revision,
        calendar_revision,
        blank_reason,
        completed_at_ns: if ready { last_close } else { None },
    }
}

// ── the price ───────────────────────────────────────────────────────────────────────────────

/// The price the document states (module doc).
#[derive(Clone, Debug, PartialEq)]
pub struct Quote {
    /// `price`.
    pub price: f64,
    /// `price_status`: REFERENCE · CLOSE.
    pub status: &'static str,
    /// `price_session`: REGULAR · CLOSED_REFERENCE · CLOSED.
    pub session: &'static str,
    /// `price_source`.
    pub source: &'static str,
    /// `provider_asof`: the print's own instant (ns).
    pub at_ns: i64,
    /// `regular_close`: the last completed session's close, when known.
    pub regular_close: Option<f64>,
    /// Why the section is STALE (the completed bars miss the last completed session).
    pub stale: Option<String>,
}

/// Chooses the price (module doc). `minute(day, bounds)` reads the lake's M1.
pub fn quote(
    request: &Request,
    calendar: &mut UsCalendar,
    completed: &[DayBar],
    completed_at_ns: Option<i64>,
    minute: &mut dyn FnMut(i32, (i64, i64)) -> Option<(f64, i64)>,
) -> Option<Quote> {
    quote_in(
        &US_VENUE,
        request,
        calendar,
        completed,
        completed_at_ns,
        minute,
    )
}

/// [`quote`] at `venue` over `calendar`.
pub fn quote_in<C: SessionCalendar + ?Sized>(
    venue: &Venue,
    request: &Request,
    calendar: &mut C,
    completed: &[DayBar],
    completed_at_ns: Option<i64>,
    minute: &mut dyn FnMut(i32, (i64, i64)) -> Option<(f64, i64)>,
) -> Option<Quote> {
    let today = local_day(venue, request.cutoff_ns);
    let forming = calendar
        .bounds(today)
        .filter(|(open, close)| *open <= request.cutoff_ns && request.cutoff_ns < *close);
    let last = calendar.last_completed(request.cutoff_ns, today);
    let newest = completed.last();
    // The last completed session's close: its D1 bar, else its last regular minute.
    let session_close: Option<(f64, i64, &'static str)> =
        last.and_then(|(day, open, close)| match newest {
            Some(bar) if bar.day == day => {
                Some((bar.ohlcv.close, close, "lake_d1_completed_close"))
            }
            _ => minute(day, (open, close)).map(|(p, at)| (p, at, "lake_m1_regular_close")),
        });
    let stale = match (last, newest) {
        (Some((day, _, _)), Some(bar)) if bar.day < day => Some(format!(
            "lake 일봉에 마지막 완료 세션 {} 없음 — 완료 봉은 {} 까지",
            date_label(day),
            bar.date()
        )),
        (Some((day, _, _)), None) => Some(format!(
            "lake 일봉에 마지막 완료 세션 {} 없음",
            date_label(day)
        )),
        _ => None,
    };
    let regular_close = session_close.map(|(p, _, _)| p);
    let fallback = || -> Option<(f64, i64, &'static str)> {
        session_close.or_else(|| {
            newest.map(|bar| {
                (
                    bar.ohlcv.close,
                    completed_at_ns.unwrap_or(request.cutoff_ns),
                    "lake_d1_completed_close",
                )
            })
        })
    };
    let quote = if let Some((open, close)) = forming {
        match minute(today, (open, close)) {
            Some((price, at_ns)) => Quote {
                price,
                status: "REFERENCE",
                session: "REGULAR",
                source: "lake_m1_regular",
                at_ns,
                regular_close,
                stale,
            },
            None => {
                let (price, at_ns, source) = fallback()?;
                Quote {
                    price,
                    status: "REFERENCE",
                    session: "CLOSED_REFERENCE",
                    source,
                    at_ns,
                    regular_close,
                    stale,
                }
            }
        }
    } else {
        let (price, at_ns, source) = fallback()?;
        Quote {
            price,
            status: "CLOSE",
            session: "CLOSED",
            source,
            at_ns,
            regular_close,
            stale,
        }
    };
    (quote.price.is_finite() && quote.price > 0.0).then_some(quote)
}

// ── the sections ────────────────────────────────────────────────────────────────────────────

/// The three sections' outcome.
#[derive(Clone, Debug)]
pub struct PriceSections {
    /// `price_bars` evidence.
    pub price_evidence: Evidence,
    /// `market_snapshot`.
    pub market_snapshot: Option<PyValue>,
    /// `technicals`.
    pub technicals: Option<PyValue>,
    /// `derived_metrics` evidence.
    pub derived_evidence: Evidence,
    /// `derived_metrics`.
    pub derived_metrics: Option<PyValue>,
    /// The `chart_series.v1` texts to store with the document: the completed set, then the raw
    /// one (`ChartSeriesStore.save(raw, input_series=(completed,))`).
    pub series: Vec<String>,
    /// The raw set the latest pointer names.
    pub latest: Option<String>,
    /// The completed set the payloads pin: its `bar_set_id` and bars (`None` = NOT_READY) — the
    /// earnings reactions' bars (`market.chart_series`).
    pub pinned: Option<(String, Vec<DayBar>)>,
}

fn opt(v: Option<f64>) -> PyValue {
    v.map_or(PyValue::Null, PyValue::Float)
}

/// The derived-metrics blank reasons (PUB:752-758).
const NO_MARKET_CAP: &str = "미장 시총은 USD 라 KRW 표준 블록(MarketCapStanding)에 넣지 않는다 — 값은 identity.market_cap_usd, NASDAQ 동일 산업 순위는 surface context.peers에 표시한다.";
const NO_PREFERRED: &str = "우선주 괴리는 한국 시장 구조 지표라 미장에 해당 없음.";
const NO_DERIVED: &str = "파생 지표 계산에 필요한 일봉 시계열이 없음";

fn failed(fail: &Fail) -> PriceSections {
    PriceSections {
        price_evidence: fail.evidence("price_bars", SOURCE),
        market_snapshot: None,
        technicals: None,
        derived_evidence: Evidence::unsupported("derived_metrics", NO_DERIVED),
        derived_metrics: None,
        series: Vec::new(),
        latest: None,
        pinned: None,
    }
}

/// The price sections of `request` from `book` (module doc).
pub fn load(
    lakes: super::Lakes<'_>,
    request: &Request,
    book: &std::result::Result<DailyBook, Fail>,
) -> PriceSections {
    let book = match book {
        Ok(book) if book.cutoff_ns == request.cutoff_ns => book,
        Ok(_) => return failed(&Fail::Broken("DailyBookCutoffMismatch".to_string())),
        Err(fail) => return failed(fail),
    };
    let raw = match book.lanes.get(&request.symbol) {
        Some(Ok(bars)) if !bars.is_empty() => bars,
        Some(Err(why)) => {
            return failed(&Fail::Unavailable(format!(
                "lake D1 보기가 이 종목을 거부함 — {why}"
            )));
        }
        _ => {
            return failed(&Fail::Unavailable(format!(
                "lake D1 에 {} 의 컷오프 이전 일봉이 없음(bars market=US tf=D1).",
                request.symbol
            )));
        }
    };
    let mut minute =
        |day: i32, bounds: (i64, i64)| last_minute(lakes.canonical, request, day, bounds);
    sections(
        request,
        raw,
        book.dropped.get(&request.symbol).copied(),
        &book.benchmark(),
        &mut minute,
    )
}

/// The lake's M1 reader [`sections`] asks: `minute(day, bounds)` → the print and its instant.
pub type MinuteRead<'a> = dyn FnMut(i32, (i64, i64)) -> Result<Option<(f64, i64)>> + 'a;

/// The price sections of `request` from its view bars `raw` (oldest first, not empty), the count
/// of bars left out of them, the benchmark's closes and the lake's M1 reader `minute(day,
/// bounds)` (module doc) — no I/O of its own.
pub fn sections(
    request: &Request,
    raw: &[DayBar],
    dropped: Option<usize>,
    bench: &BTreeMap<i32, f64>,
    minute: &mut MinuteRead<'_>,
) -> PriceSections {
    let mut calendar = UsCalendar::default();
    let (gap_count, coverage) = integrity(&mut calendar, raw);
    let (raw_id, raw_text) = series(request, SESSION_RAW, gap_count, raw);
    let completed = complete(request, &mut calendar, raw, &raw_id, gap_count);
    let bars = &completed.bars;
    let mut minute_failed = false;
    let mut minute = |day: i32, bounds: (i64, i64)| match minute(day, bounds) {
        Ok(found) => found,
        Err(_) => {
            minute_failed = true;
            None
        }
    };
    let Some(quote) = quote(
        request,
        &mut calendar,
        bars,
        completed.completed_at_ns,
        &mut minute,
    ) else {
        return failed(&Fail::Unavailable(format!(
            "기준 시각의 가격 없음 — 완료 일봉도 lake 분봉도 없음({})",
            completed.blank_reason.clone().unwrap_or_default()
        )));
    };
    let expected = expected_session(&mut calendar, request.cutoff_ns);
    let price_text = PyValue::Float(quote.price).py_str();
    let quote_revision = revision(
        "us_quote_",
        &format!(
            "{}|lake|{}|{price_text}|{}",
            request.symbol, request.pit_cutoff, quote.session
        ),
    );
    let pinned = completed
        .series
        .as_ref()
        .map_or_else(|| raw_id.clone(), |(id, _)| id.clone());
    let mut members = vec![raw_id.clone()];
    if let Some((id, _)) = &completed.series {
        members.push(id.clone());
    }
    members.push(completed.calendar_revision.clone());
    members.push(completed.basis_revision.clone());
    members.push(quote_revision);
    let manifest = revision("us_market_", &members.join("|"));
    let mut notes: Vec<String> = vec![BASIS_NOTE.to_string()];
    notes.extend(completed.blank_reason.clone());
    notes.extend(quote.stale.clone());
    if let Some(n) = dropped {
        notes.push(format!(
            "계약에 맞지 않는 일봉 {n}개 제외(비유한·불가능한 고저)"
        ));
    }
    if minute_failed {
        notes.push("lake 분봉을 읽지 못해 일봉 종가로 대체".to_string());
    }
    let price_evidence = Evidence::usable(
        "price_bars",
        SOURCE,
        manifest,
        members,
        &request.pit_cutoff,
        quote.stale.is_some(),
        coverage,
        Some(notes.join(" · ")),
    );
    let mut snap = PyDict::new();
    snap.set("price", quote.price);
    snap.set("price_as_of", request.pit_cutoff.as_str());
    snap.set("bar_revision", pinned.as_str());
    snap.set("foreign_net_buy_krw", PyValue::Null);
    snap.set("institution_net_buy_krw", PyValue::Null);
    snap.set("intraday_bar_revision", PyValue::Null);
    snap.set("intraday_interval", PyValue::Null);
    snap.set("intraday_bar_revisions", PyValue::Dict(PyDict::new()));
    snap.set("listed_shares", PyValue::Null);
    snap.set("shares_basis", PyValue::Null);
    snap.set("paid_in_capital_raw", PyValue::Null);
    snap.set("face_value", PyValue::Null);
    snap.set("reference_pbr", PyValue::Null);
    snap.set("price_currency", "USD");
    snap.set("price_session", quote.session);
    snap.set("expected_session", expected);
    snap.set("price_status", quote.status);
    snap.set("price_source", quote.source);
    snap.set(
        "provider_asof",
        isoformat_utc(quote.at_ns.min(request.cutoff_ns)),
    );
    snap.set("regular_close", opt(quote.regular_close));
    snap.set("daily_basis", completed.basis.clone());
    if let Some(bar) = bars.last() {
        snap.set("completed_close", bar.ohlcv.close);
    }
    let technicals = technicals(&completed, bench, quote.price, request);
    let (derived_evidence, derived_metrics) = derived(request, &completed, quote.price);
    let mut stored = Vec::new();
    if let Some((_, text)) = &completed.series {
        stored.push(text.clone());
    }
    stored.push(raw_text);
    let pinned = completed
        .series
        .as_ref()
        .map(|(id, _)| (id.clone(), completed.bars.clone()));
    PriceSections {
        price_evidence,
        market_snapshot: Some(PyValue::Dict(snap)),
        technicals,
        derived_evidence,
        derived_metrics,
        series: stored,
        latest: Some(raw_id),
        pinned,
    }
}

/// `derived_metrics_loader` (PUB:743-779): the drawdown over the completed set at the price.
fn derived(request: &Request, completed: &Completed, price: f64) -> (Evidence, Option<PyValue>) {
    let (Some((id, _)), false) = (completed.series.as_ref(), completed.bars.is_empty()) else {
        return (Evidence::unsupported("derived_metrics", NO_DERIVED), None);
    };
    let rev = revision(
        "us_derived_",
        &format!("{}|{id}|{}", request.symbol, PyValue::Float(price).py_str()),
    );
    let reasons = [
        ("market_cap", NO_MARKET_CAP),
        ("preferred_spread", NO_PREFERRED),
    ];
    let mut d = PyDict::new();
    d.set("as_of", request.pit_cutoff.as_str());
    d.set("source_revision", rev.as_str());
    d.set("bar_revision", id.as_str());
    d.set("drawdown", drawdown(&completed.bars, price));
    d.set("preferred_spread", PyValue::Null);
    d.set("market_cap", PyValue::Null);
    d.set(
        "blank_reasons",
        PyValue::List(
            reasons
                .iter()
                .map(|(block, why)| PyValue::List(vec![PyValue::from(*block), PyValue::from(*why)]))
                .collect(),
        ),
    );
    let note = reasons
        .iter()
        .map(|(block, why)| format!("{block}: {why}"))
        .collect::<Vec<_>>()
        .join("; ");
    (
        Evidence::usable(
            "derived_metrics",
            "derived_from_pinned_bars",
            rev.clone(),
            vec![rev, id.clone()],
            &request.pit_cutoff,
            false,
            Some(1.0),
            Some(note),
        ),
        Some(PyValue::Dict(d)),
    )
}

/// `compute_drawdown_from_high` (ties → the latest date). `bars` is not empty.
pub fn drawdown(bars: &[DayBar], price: f64) -> PyValue {
    let (mut pc, mut ph) = (0_usize, 0_usize);
    for (i, b) in bars.iter().enumerate() {
        if (b.ohlcv.close, b.day) >= (bars[pc].ohlcv.close, bars[pc].day) {
            pc = i;
        }
        if (b.ohlcv.high, b.day) >= (bars[ph].ohlcv.high, bars[ph].day) {
            ph = i;
        }
    }
    let (peak_close, peak_high) = (bars[pc].ohlcv.close, bars[ph].ohlcv.high);
    let mut d = PyDict::new();
    d.set("lookback_bars", bars.len() as i64);
    d.set("window_start_date", bars[0].date());
    d.set("window_end_date", bars[bars.len() - 1].date());
    d.set("price", price);
    d.set("peak_close", peak_close);
    d.set("peak_close_date", bars[pc].date());
    d.set("peak_high", peak_high);
    d.set("peak_high_date", bars[ph].date());
    d.set(
        "drawdown_from_close_pct",
        (peak_close - price) / peak_close * 100.0,
    );
    d.set(
        "drawdown_from_high_pct",
        (peak_high - price) / peak_high * 100.0,
    );
    d.set("peak_scope", "LOOKBACK_WINDOW");
    PyValue::Dict(d)
}

/// `derive_technicals` over the completed bars (module doc); `None` without completed bars.
pub fn technicals(
    completed: &Completed,
    bench: &BTreeMap<i32, f64>,
    price: f64,
    request: &Request,
) -> Option<PyValue> {
    technicals_in(&US_VENUE, completed, bench, BENCHMARK_LABEL, price, request)
}

/// [`technicals`] at `venue`, the beta against `bench` (closes by session) named
/// `benchmark_label`.
pub fn technicals_in(
    venue: &Venue,
    completed: &Completed,
    bench: &BTreeMap<i32, f64>,
    benchmark_label: &str,
    price: f64,
    request: &Request,
) -> Option<PyValue> {
    let (id, _) = completed.series.as_ref()?;
    let bars = &completed.bars;
    if bars.is_empty() {
        return None;
    }
    let series = ohlcv(bars);
    let closes: Vec<f64> = series.iter().map(|b| b.close).collect();
    let atr = wilder_atr(&series, 14);
    let band = bollinger_bands(&closes, 20, 2.0);
    let (high_252, low_252) = if series.len() >= RANGE_WINDOW {
        let w = &series[series.len() - RANGE_WINDOW..];
        (
            Some(w.iter().map(|b| b.high).fold(f64::NEG_INFINITY, f64::max)),
            Some(w.iter().map(|b| b.low).fold(f64::INFINITY, f64::min)),
        )
    } else {
        (None, None)
    };
    let supply = atr.and_then(|a| overhead_supply_zone(&series, price, a));
    let area = atr.and_then(|a| value_area(&series, price, a));
    // `_prior_session_bar`: the newest bar dated before the cutoff's local day.
    let today = local_day(venue, request.cutoff_ns);
    let prior = bars.iter().rev().find(|b| b.day < today);
    let (support, resistance) = nearest_swing_levels(&series, price);
    // `attach_market_risk`: the stock's bars joined with the benchmark's closes on the date.
    let (mut stock, mut market) = (Vec::new(), Vec::new());
    for b in bars {
        if let Some(close) = bench.get(&b.day) {
            stock.push(b.ohlcv.close);
            market.push(*close);
        }
    }
    let risk = if stock.len() < MARKET_RISK_MIN_OBS + 1 {
        None
    } else {
        compute_market_risk_f64(
            &stock,
            &market,
            MARKET_RISK_WINDOW_DAYS,
            MARKET_RISK_MIN_OBS,
        )
        .ok()
        .flatten()
    };
    let label = |bucket: OverheadBucket| match bucket {
        OverheadBucket::Heavy => "HEAVY",
        OverheadBucket::Light => "LIGHT",
        OverheadBucket::Clear => "CLEAR",
    };
    let zone = supply.and_then(|s| s.zone);
    let mut d = PyDict::new();
    d.set("as_of", request.pit_cutoff.as_str());
    d.set("price", price);
    d.set("bar_revision", id.as_str());
    d.set("bar_count", bars.len() as i64);
    d.set("atr14", opt(atr));
    d.set("rsi14", opt(wilder_rsi(&closes, 14)));
    for window in MA_WINDOWS {
        d.set(format!("sma{window}"), opt(sma(&closes, window)));
    }
    d.set("bb_lower", opt(band.map(|b| b.0)));
    d.set("bb_mid", opt(band.map(|b| b.1)));
    d.set("bb_upper", opt(band.map(|b| b.2)));
    d.set("high_252", opt(high_252));
    d.set("low_252", opt(low_252));
    d.set("prior_high", opt(prior.map(|b| b.ohlcv.high)));
    d.set("prior_low", opt(prior.map(|b| b.ohlcv.low)));
    d.set(
        "supply_bucket",
        supply.map_or(PyValue::Null, |s| PyValue::from(label(s.bucket))),
    );
    d.set("supply_zone_lo", opt(zone.map(|z| z.lo)));
    d.set("supply_zone_hi", opt(zone.map(|z| z.hi)));
    d.set("supply_zone_strength", opt(zone.map(|z| z.strength)));
    d.set("vp_poc", opt(area.map(|a| a.poc)));
    d.set("vp_vah", opt(area.map(|a| a.vah)));
    d.set("vp_val", opt(area.map(|a| a.val)));
    d.set("swing_support", opt(support));
    d.set("swing_resistance", opt(resistance));
    d.set("beta", opt(risk.map(|r| r.beta)));
    d.set(
        "beta_window_days",
        risk.map_or(PyValue::Null, |r| PyValue::Int(r.window_days as i64)),
    );
    d.set(
        "beta_sample",
        risk.map_or(PyValue::Null, |r| PyValue::Int(r.sample as i64)),
    );
    d.set(
        "beta_benchmark",
        risk.map_or(PyValue::Null, |_| PyValue::from(benchmark_label)),
    );
    d.set(
        "realized_vol_annual_pct",
        opt(risk.and_then(|r| r.realized_vol_annual).map(|v| v * 100.0)),
    );
    d.set(
        "residual_vol_annual_pct",
        opt(risk.and_then(|r| r.residual_vol_annual).map(|v| v * 100.0)),
    );
    d.set("daily_basis", completed.basis.clone());
    Some(PyValue::Dict(d))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> i32 {
        crate::time::parse_date(text).expect("day")
    }

    fn bar(date: &str, o: f64, h: f64, l: f64, c: f64, v: f64) -> DayBar {
        DayBar {
            day: day(date),
            ohlcv: Ohlcv {
                open: o,
                high: h,
                low: l,
                close: c,
                volume: v,
            },
        }
    }

    #[test]
    fn the_session_calendar_knows_holidays_and_early_closes() {
        let mut calendar = UsCalendar::default();
        assert_eq!(
            calendar.bounds(day("2026-07-03")),
            None,
            "Independence Day observed"
        );
        let (open, close) = calendar.bounds(day("2026-11-27")).expect("session");
        assert_eq!(
            close - open,
            (3 * 3_600 + 30 * 60) * NS,
            "early close 13:00"
        );
        let (open, close) = calendar.bounds(day("2026-10-14")).expect("session");
        assert_eq!(isoformat_utc(open), "2026-10-14T13:30:00+00:00");
        assert_eq!(isoformat_utc(close), "2026-10-14T20:00:00+00:00");
        // 2026-10-15T15:00Z = 11:00 ET (REGULAR), 00:00 KST next day.
        assert_eq!(
            expected_session(&mut calendar, 1_792_076_400_000_000_000),
            "REGULAR"
        );
        // 2026-10-15T03:00Z = 12:00 KST on a US trading day: the KIS daytime venue.
        assert_eq!(
            expected_session(&mut calendar, 1_792_033_200_000_000_000),
            "DAY"
        );
    }

    #[test]
    fn a_forming_bar_is_not_completed_and_the_price_is_a_reference() {
        // 2026-10-15T15:00Z = 11:00 ET, inside the session.
        let request = Request::new("AAPL", 1_792_076_400_000_000_000);
        let raw = vec![
            bar("2026-10-14", 10.0, 11.0, 9.0, 10.5, 100.0),
            bar("2026-10-15", 10.5, 11.0, 10.0, 10.8, 50.0),
        ];
        let mut calendar = UsCalendar::default();
        let done = complete(
            &request,
            &mut calendar,
            &raw,
            "bars_000000000000000000000000",
            Some(0),
        );
        assert_eq!(done.bars.len(), 1);
        let basis = done.basis.as_dict().expect("dict");
        assert_eq!(basis.get("status").and_then(PyValue::as_str), Some("READY"));
        let exclusions = basis
            .get("exclusions")
            .and_then(PyValue::as_list)
            .expect("list");
        assert_eq!(exclusions.len(), 1);
        assert_eq!(
            exclusions[0]
                .as_dict()
                .and_then(|e| e.get("reason"))
                .and_then(PyValue::as_str),
            Some("FORMING")
        );
        assert_eq!(
            basis.get("completed_at").and_then(PyValue::as_str),
            Some("2026-10-14T20:00:00+00:00")
        );
        // A minute of today in the lake → REFERENCE at that minute; yesterday's close known.
        let mut minutes = |d: i32, _: (i64, i64)| -> Option<(f64, i64)> {
            (d == day("2026-10-15")).then_some((10.9, 1_792_076_340_000_000_000))
        };
        let q = quote(
            &request,
            &mut calendar,
            &done.bars,
            done.completed_at_ns,
            &mut minutes,
        )
        .expect("quote");
        assert_eq!(
            (q.price, q.status, q.session),
            (10.9, "REFERENCE", "REGULAR")
        );
        assert_eq!(q.regular_close, Some(10.5));
        assert_eq!(q.stale, None);
        // No minute yet → the last close, still a reference (never LIVE).
        let mut none = |_: i32, _: (i64, i64)| -> Option<(f64, i64)> { None };
        let q = quote(
            &request,
            &mut calendar,
            &done.bars,
            done.completed_at_ns,
            &mut none,
        )
        .expect("quote");
        assert_eq!(
            (q.price, q.status, q.session),
            (10.5, "REFERENCE", "CLOSED_REFERENCE")
        );
    }

    #[test]
    fn between_sessions_the_price_is_the_close_and_a_missing_session_is_stale() {
        // 2026-10-15T23:00Z = 19:00 ET: the 10-15 session has closed.
        let request = Request::new("AAPL", 1_792_105_200_000_000_000);
        let bars = vec![bar("2026-10-14", 10.0, 11.0, 9.0, 10.5, 100.0)];
        let mut calendar = UsCalendar::default();
        let mut minutes = |d: i32, _: (i64, i64)| -> Option<(f64, i64)> {
            (d == day("2026-10-15")).then_some((10.7, 1_792_094_400_000_000_000))
        };
        let q = quote(&request, &mut calendar, &bars, Some(0), &mut minutes).expect("quote");
        assert_eq!((q.price, q.status, q.session), (10.7, "CLOSE", "CLOSED"));
        assert_eq!(q.source, "lake_m1_regular_close");
        assert!(q.stale.is_some(), "the D1 bar of 10-15 is not in yet");
        let with_bar = vec![bars[0], bar("2026-10-15", 10.5, 11.0, 10.0, 10.8, 50.0)];
        let q = quote(&request, &mut calendar, &with_bar, Some(0), &mut minutes).expect("quote");
        assert_eq!((q.price, q.source), (10.8, "lake_d1_completed_close"));
        assert_eq!(q.stale, None);
    }

    #[test]
    fn technicals_meet_the_contract_orderings() {
        let request = Request::new("AAPL", 1_792_105_200_000_000_000);
        let mut raw = Vec::new();
        let mut date = NaiveDate::from_ymd_opt(2025, 6, 2).expect("date");
        let mut calendar = UsCalendar::default();
        let mut i = 0_u32;
        while raw.len() < 300 {
            if calendar.trading(date) {
                let c = 100.0 + 10.0 * (f64::from(i) / 9.0).sin() + f64::from(i) * 0.05;
                raw.push(DayBar {
                    day: date32(date),
                    ohlcv: Ohlcv {
                        open: c - 0.5,
                        high: c + 1.5,
                        low: c - 1.5,
                        close: c,
                        volume: 1_000.0 + f64::from(i % 13) * 100.0,
                    },
                });
                i += 1;
            }
            date = date.succ_opt().expect("next");
        }
        let done = complete(
            &request,
            &mut calendar,
            &raw,
            "bars_000000000000000000000000",
            Some(0),
        );
        let price = done.bars.last().expect("bars").ohlcv.close;
        let t = technicals(&done, &BTreeMap::new(), price, &request).expect("technicals");
        let t = t.as_dict().expect("dict");
        let f = |k: &str| t.get(k).and_then(PyValue::as_number);
        assert!(f("bb_lower") <= f("bb_mid") && f("bb_mid") <= f("bb_upper"));
        assert!(f("vp_val") <= f("vp_poc") && f("vp_poc") <= f("vp_vah"));
        assert!(f("low_252") <= f("high_252"));
        assert_eq!(t.get("beta"), Some(&PyValue::Null), "no benchmark, no beta");
        let rsi = f("rsi14").expect("rsi");
        assert!((0.0..=100.0).contains(&rsi));
    }
}
