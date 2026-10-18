//! One pass over a market: every instrument's stage-1 analysis at the latest completed session.
//!
//! Inputs (all read-only): the market's D1 bars (canonical lake), `instrument_reference.v1`
//! and `fundamental_periods.v1` (analysis lake), and the board benchmarks' closes — the lake's
//! `KOSPI` / `SPY` series and, for a KOSDAQ name, the lake's `KOSDAQ` composite lane
//! ([`KR_KOSDAQ_LANE`], `benchmarks.v1.json` `board_benchmarks`), read with the bars as known at the
//! run (G2-T4 LOW 7: no longer the desk's `state/kosdaq_index_history.json`, which states no
//! receipt). Output: `analysis_universe.v3` and
//! `analysis_evaluations.v1` rows, committed by [`commit_outputs`].
//!
//! # Rules this module owns ([`crate::COMPUTE_RULE_VERSION`])
//!
//! * **Series break.** The lake's D1 is exchange price (KRX board, KIS `MODP=0`) beside
//!   migrated adjusted history. Each instrument is read on its **price basis** (DAT-13,
//!   [`crate::price_basis`], the same view the MEA-16 edge and the S04 grade read): the
//!   back-adjusted view of its bars as of the run with the market's corporate-action ledger
//!   ([`crate::edge::MarketBasis`] — `corporate_actions`, the symbol master, the months'
//!   migration lineage, the board's sessions), and only the bars **after** the view's last
//!   cut are used — a KR close-to-close ratio no session can produce that no knowable factor
//!   explains (outside the daily limit, the test of `stockbot_io/derive/kr_highs_lows.py`),
//!   an action without a factor, a bar of unknown basis, or a US bar a knowable fact-checked
//!   `DATA_ERROR` verdict names. A US ratio below 0.56 or above 1.79 that nothing explains is
//!   **not** a cut (owner decision 2026-10-10, `stock_data::adjust::view` "Remaining
//!   breaks"): US sessions have no price limit, the 2026-10-10 fact-check found most such
//!   sessions to be real moves, so the view flags them pending and the window reads across.
//!   A split whose factor is knowable is no cut: the window reaches across it on the last
//!   bar's basis (prices back-adjusted to the tick, volume by the same factor), and
//!   `bar_revision` then names the factor revision. An instrument no ledger row or verdict
//!   reaches is read as before the switch — the stored bars after the last stored KR break,
//!   bit for bit; a US one whole. The cut date and ratio are columns, so a short window is
//!   never presented as a whole one.
//! * **Valuation** — the one producer of the valuation numbers (G4; lead 6e 2026-10-14: the deep
//!   analysis writes none, the desk, the scores and the report read stage 1's through
//!   `read::merge_deep`): [`crate::valuation::basis`] — PER = last completed close ÷ the TTM EPS of
//!   the full statements, else the latest fiscal year's EPS; PBR = close ÷ BPS, the controlling
//!   equity over the listed shares less the treasury count (KR) where the statements state them,
//!   else the latest balance sheet's equity over the listed shares. Without periods the KIS
//!   master's annualized E/P and back-solved B/P (KR) or the SEC compact TTM net income and book
//!   against the screener market cap (US) stand, labelled as such. Every value carries its
//!   `*_basis` and its original inputs ([`crate::valuation_inputs`]); a non-positive denominator
//!   gives no value.
//! * **Indicators** are the `stock_data` kernels the chart route and the Python producer use.
//!   Supply zones and the value area are Python-only producers and are not computed here.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use arrow::array::RecordBatch;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use stock_data::bar::Bar;
use stock_data::factor::{MARKET_RISK_MIN_OBS, MARKET_RISK_WINDOW_DAYS, compute_market_risk};
use stock_data::indicators::{bollinger_bands, sma, wilder_atr, wilder_rsi};
use stock_data::structure::nearest_swing_levels;
use stock_domain::numeric::Price;
use stock_lake::analysis_schema::{
    ANALYSIS_EVALUATIONS_DATASET, ANALYSIS_EVALUATIONS_V1, ANALYSIS_UNIVERSE_DATASET,
    ANALYSIS_UNIVERSE_V4, FUNDAMENTAL_PERIODS_DATASET, INSTRUMENT_REFERENCE_DATASET,
    PIOTROSKI_CRITERIA, analysis_evaluations_schema_v1, analysis_universe_schema_v4,
};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::layout;

use crate::bars::{BarsLoad, RawBar};
use crate::edge::MarketBasis;
use crate::error::{Result, invalid};
use crate::evaluate::{self, Evaluation, METRICS, Observation, Peer, SectorIndex};
use crate::ingest::{periods_partition, read_committed};
use crate::piotroski::{self, PeriodInput, ReportedFlow};
use crate::staging::{PeriodRow, ReferenceRow, period_rows, reference_rows};
use crate::table::{Cell, Table};
use crate::time::{
    date_label, date32, day_start_ns, iso_utc, market_tz, month_label, session_date,
};
use crate::valuation::BasisPeriod;
use crate::valuation_inputs;
use crate::{COMPUTE_RULE_VERSION, WRITER_ID};

/// Moving-average windows (`company_analysis._MA_WINDOWS`).
const MA_WINDOWS: [usize; 5] = [5, 20, 60, 120, 240];
/// 52-week range window in sessions (`company_analysis._RANGE_WINDOW`).
const RANGE_WINDOW: usize = 252;
/// An instrument whose last bar is more than this many market sessions old is not in the
/// universe unless the reference names it.
const RECENT_SESSIONS: usize = 20;
/// Annual / quarterly periods kept per instrument (the deep producer's depth).
const MAX_ANNUAL: usize = 3;
const MAX_QUARTERLY: usize = 8;

/// Dataset of the financial periods (re-exported for readers).
pub const PERIODS_DATASET: &str = FUNDAMENTAL_PERIODS_DATASET;

/// The market benchmark instrument in the lake (`python/stockbot_io/universe/benchmarks.v1.json`).
pub fn lake_benchmark(market: &str) -> &'static str {
    if market == "US" { "SPY" } else { "KOSPI" }
}

/// The KOSDAQ composite lane of the KR D1 (`python/stockbot_io/universe/benchmarks.v1.json`
/// `board_benchmarks`, KIS 업종 1001): a KOSDAQ name's beta benchmark, a context lane.
pub const KR_KOSDAQ_LANE: &str = "KOSDAQ";

/// The id prefix of KR's sector index lanes in the lake (`KRIDX<KIS 업종 code>`,
/// `python/stockbot_io/universe/kr_sector_indexes.v1.json`, owner decision 12 2026-10-13).
pub const KR_SECTOR_INDEX_PREFIX: &str = "KRIDX";

/// The context lanes of `market` among `bars`' — the benchmark, KR's KOSDAQ composite and sector
/// indexes: index
/// lanes the lake holds beside the instruments, never an analysed instrument.
pub fn context_lanes<'b>(market: &str, bars: &'b BarsLoad) -> HashSet<&'b str> {
    let mut lanes: HashSet<&'b str> = HashSet::from([lake_benchmark(market)]);
    if market == "KR" {
        lanes.insert(KR_KOSDAQ_LANE);
        lanes.extend(
            bars.series
                .keys()
                .map(String::as_str)
                .filter(|id| id.starts_with(KR_SECTOR_INDEX_PREFIX)),
        );
    }
    lanes
}

/// Section health vocabulary (`EvidenceHealth`).
pub mod health {
    /// Observed for this session.
    pub const LIVE: &str = "LIVE";
    /// Observed, but older than this session.
    pub const STALE: &str = "STALE";
    /// The source answered with nothing usable.
    pub const EMPTY: &str = "EMPTY";
    /// No source covers it.
    pub const UNSUPPORTED: &str = "UNSUPPORTED";
}

/// Everything one run reads.
pub struct Inputs<'a> {
    /// `KR` | `US`.
    pub market: &'a str,
    /// D1 bars of the market.
    pub bars: &'a BarsLoad,
    /// Committed reference rows (any as-of ≤ the run's date is eligible).
    pub references: Vec<ReferenceRow>,
    /// Committed financial periods.
    pub periods: Vec<PeriodRow>,
    /// Benchmark closes by session date for KOSPI (or SPY).
    pub benchmark: BTreeMap<i32, f64>,
    /// KOSDAQ index closes by session date (KR only; empty when absent).
    pub benchmark_kosdaq: BTreeMap<i32, f64>,
    /// Wall clock of the run (UTC ns) — stamped, never used as an input.
    pub computed_at_ns: i64,
    /// What the full statements give the valuation basis at the run's known day, per instrument
    /// (`valuation::market_figures`, RPT-N1 / G4); empty = none read (the basis then reads the
    /// filed periods alone).
    pub statements: HashMap<String, crate::valuation::StatementFigures>,
}

/// One instrument's resolved identity.
#[derive(Clone, Debug, Default)]
pub(crate) struct Identity {
    pub(crate) name: Option<String>,
    pub(crate) name_local: Option<String>,
    pub(crate) sector: Option<String>,
    pub(crate) sector_code: Option<String>,
    pub(crate) industry: Option<String>,
    pub(crate) board: Option<String>,
    pub(crate) issuer_code: Option<String>,
    /// The fiscal month the reference states (KR, the KIS master's).
    pub(crate) fiscal_month: Option<i32>,
    pub(crate) sources: Vec<String>,
    pub(crate) listed_shares: Option<(f64, String, i32)>,
    pub(crate) market_cap_ref: Option<(f64, String, i32)>,
    pub(crate) book: Option<(f64, Option<f64>, String, i32)>,
    pub(crate) ttm_net_income: Option<(f64, i32)>,
    pub(crate) value_master: Option<(Option<f64>, Option<f64>, i32)>,
    pub(crate) newest_as_of: Option<i32>,
    pub(crate) known_ns: i64,
    pub(crate) valuation_refs: BTreeMap<&'static str, Value>,
}

/// Output of one instrument.
struct Row {
    cells: Vec<Cell>,
    peer: Peer,
    histories: Vec<Vec<(String, f64)>>,
    sector: Option<String>,
    market_cap: Option<f64>,
}

/// The US sector and industry source (T4.12): the NASDAQ screener (terms C6 forbid automated
/// capture) until the install step after a clean `scripts/ops/us_reference_parity.py --gate`
/// flips it to `sec_sic_sector` (SEC SIC × `config/us_sic_sector.v1.json`), with
/// `stock_host::composition::derive_reference::US_SECTOR_SOURCE`.
pub const US_SECTOR_SOURCES: &[&str] = &["nasdaq_screener"];
/// The US market cap source (T4.12): the NASDAQ screener until the same switch flips it to
/// `sec_shares_kis_close` (SEC count × KIS close), with `derive_reference::US_CAP_SOURCE`.
pub const US_CAP_SOURCE: &str = "nasdaq_screener";
/// The US listing master's rows: the KIS-built master's (`--us-master kis`, T4.12) when staged,
/// else the nasdaqtrader directory's — the job stages one of the two, named by the master's own
/// `source`.
pub const US_MASTER_SOURCES: &[&str] = &["kis_overseas_master", "nasdaq_symbol_directory"];

/// Whether the US sector and cap sources are the NASDAQ screener's (`nasdaq_screener`, before the
/// T4.12 switch) rather than the allowed ones (`sec_sic_sector`, `sec_shares_kis_close`).
pub fn us_reference_is_screener() -> bool {
    US_CAP_SOURCE == "nasdaq_screener"
}

/// The day cache of [`US_SECTOR_SOURCES`] / [`US_CAP_SOURCE`] under `<us observe>/universe`:
/// `nasdaq_screener.json` (the screener's) or `us_open_reference.json` (the `analysis_universe
/// --us-reference open` run's, `us_open_reference.write_open_cache`). Both state `fetched_date`
/// and rows of `symbol`, `sector`, `industry`, `marketCap`.
pub fn us_reference_cache() -> &'static str {
    if us_reference_is_screener() {
        "nasdaq_screener.json"
    } else {
        "us_open_reference.json"
    }
}

/// The US sector and cap sources in words (labels a reader shows: the source it read).
pub fn us_reference_label() -> &'static str {
    if us_reference_is_screener() {
        "NASDAQ screener"
    } else {
        "SEC SIC (config/us_sic_sector.v1.json) + SEC share count x KIS close"
    }
}

fn source_order(market: &str, column: &str) -> &'static [&'static str] {
    match (market, column) {
        ("KR", "name") => &["kis_sector_master", "kis_value_master", "krx_openapi_daily"],
        ("KR", "sector" | "sector_code" | "board") => &["kis_sector_master"],
        ("KR", "issuer_code") => &["opendart_corp_code"],
        ("US", "name" | "name_local" | "board") => US_MASTER_SOURCES,
        ("US", "sector" | "industry") => US_SECTOR_SOURCES,
        ("US", "issuer_code") => &["sec_company_tickers"],
        _ => &[],
    }
}

/// One instrument's identity from its reference rows: per column the stage-1 source order, the
/// latest as-of per source (then the highest revision).
pub(crate) fn resolve_identity(market: &str, rows: &[&ReferenceRow]) -> Identity {
    // Latest as-of per source (then highest revision).
    let mut latest: HashMap<&str, &ReferenceRow> = HashMap::new();
    for row in rows {
        let replace = latest
            .get(row.source_id.as_str())
            .is_none_or(|held| (row.as_of_date, row.revision) > (held.as_of_date, held.revision));
        if replace {
            latest.insert(row.source_id.as_str(), row);
        }
    }
    let mut id = Identity::default();
    let mut used: Vec<String> = Vec::new();
    let mut pick = |column: &str| -> Option<String> {
        for source in source_order(market, column) {
            if let Some(row) = latest.get(source)
                && let Some(text) = row.text(column)
            {
                if !used.iter().any(|u| u == source) {
                    used.push((*source).to_string());
                }
                return Some(text.to_string());
            }
        }
        None
    };
    id.name = pick("name");
    id.name_local = pick("name_local");
    id.sector = pick("sector");
    id.sector_code = pick("sector_code");
    id.industry = pick("industry");
    id.board = pick("board");
    id.issuer_code = pick("issuer_code");
    id.sources = used;
    if market == "KR" {
        if let Some(row) = latest.get("krx_openapi_daily") {
            if let Some(shares) = row.number("listed_shares") {
                id.listed_shares = Some((shares, "krx_openapi_daily".into(), row.as_of_date));
                id.valuation_refs
                    .insert("shares", valuation_inputs::reference(row, "listed_shares"));
            }
            if let Some(cap) = row.number("market_cap") {
                id.market_cap_ref = Some((cap, "krx_openapi_daily".into(), row.as_of_date));
                id.valuation_refs
                    .insert("cap", valuation_inputs::reference(row, "market_cap"));
            }
        }
        if let Some(row) = latest.get("kis_value_master") {
            id.fiscal_month = row.fiscal_month;
            if id.market_cap_ref.is_none()
                && let Some(cap) = row.number("market_cap")
            {
                id.market_cap_ref = Some((cap, "kis_value_master".into(), row.as_of_date));
                id.valuation_refs
                    .insert("cap", valuation_inputs::reference(row, "market_cap"));
            }
            id.value_master = Some((
                row.number("earnings_yield"),
                row.number("book_to_price"),
                row.as_of_date,
            ));
            id.valuation_refs.insert(
                "earnings_yield",
                valuation_inputs::reference(row, "earnings_yield"),
            );
            id.valuation_refs.insert(
                "book_to_price",
                valuation_inputs::reference(row, "book_to_price"),
            );
        }
    } else {
        if let Some(row) = latest.get(US_CAP_SOURCE)
            && let Some(cap) = row.number("market_cap")
        {
            id.market_cap_ref = Some((cap, US_CAP_SOURCE.into(), row.as_of_date));
            id.valuation_refs
                .insert("cap", valuation_inputs::reference(row, "market_cap"));
        }
        for source in ["sec_companyfacts_book", "sec_facts_compact"] {
            if id.book.is_none()
                && let Some(row) = latest.get(source)
                && let Some(equity) = row.number("book_equity")
            {
                id.book = Some((
                    equity,
                    row.number("listed_shares"),
                    source.into(),
                    row.as_of_date,
                ));
                id.valuation_refs.insert(
                    "book_equity",
                    valuation_inputs::reference(row, "book_equity"),
                );
                id.valuation_refs.insert(
                    "book_shares",
                    valuation_inputs::reference(row, "listed_shares"),
                );
            }
            if id.listed_shares.is_none()
                && let Some(row) = latest.get(source)
                && let Some(shares) = row.number("listed_shares")
            {
                id.listed_shares = Some((shares, source.into(), row.as_of_date));
                id.valuation_refs
                    .insert("shares", valuation_inputs::reference(row, "listed_shares"));
            }
        }
        if let Some(row) = latest.get("sec_facts_compact")
            && let Some(ni) = row.number("ttm_net_income")
        {
            id.ttm_net_income = Some((ni, row.as_of_date));
            id.valuation_refs.insert(
                "ttm_net_income",
                valuation_inputs::reference(row, "ttm_net_income"),
            );
        }
    }
    id.newest_as_of = latest.values().map(|r| r.as_of_date).max();
    id.known_ns = latest
        .values()
        .map(|r| r.available_at_ns.unwrap_or(r.ingested_at_ns))
        .max()
        .unwrap_or(0);
    id
}

/// Bars of one instrument after the series-break cut, at one price scale.
struct Series {
    bars: Vec<RawBar>,
    dates: Vec<i32>,
    break_date: Option<i32>,
    break_ratio: Option<f64>,
    sources: Vec<u16>,
    /// The view's factor revision when a knowable factor moved a bar
    /// (`AdjustedSeries::factor_revision`).
    factor_revision: Option<String>,
}

/// Bars at the series' largest scale (the lake may hold one series at two scales).
pub(crate) fn rescale(bars: &[RawBar]) -> Vec<RawBar> {
    let scale = bars.iter().map(|b| b.scale).max().unwrap_or(0);
    bars.iter()
        .map(|b| {
            if b.scale == scale {
                *b
            } else {
                let f = 10i64.pow(u32::from(scale - b.scale));
                RawBar {
                    open: b.open * f,
                    high: b.high * f,
                    low: b.low * f,
                    close: b.close * f,
                    scale,
                    ..*b
                }
            }
        })
        .collect()
}

/// The MEA-16 break rule on one stored pair (no factor between stored bars).
fn is_break(market: &str, bar: &RawBar, prev: &RawBar) -> bool {
    let units = |b: &RawBar| b.close as f64 / 10f64.powi(i32::from(b.scale));
    stock_data::edge::segments::is_series_break(
        market == "KR",
        bar.ts_ns,
        units(prev),
        units(bar),
        false,
    )
}

/// `symbol`'s bars on `basis` (module doc, "Series break"): with no ledger row reaching the
/// lane, the stored series cut after its last break ([`cut_series`]); otherwise the view's
/// bars after the view's last cut. A lane whose bars cannot be put on a view (a stored bar the
/// kernel refuses, a day the market cannot date) keeps the stored series' cut — no factor is
/// applied to what cannot be viewed.
fn cut_series_on(
    market: &str,
    tz: chrono_tz::Tz,
    symbol: &str,
    raw: &[RawBar],
    sources: &[String],
    basis: &MarketBasis,
) -> Series {
    let reached = raw
        .last()
        .is_some_and(|last| basis.ledger.reaches(symbol, last.ts_ns));
    if !reached {
        return cut_series(market, tz, raw);
    }
    let bars = rescale(raw);
    let kernel: Option<Vec<Bar>> = bars
        .iter()
        .map(|b| {
            let p = |v: i64| Price::new(v, b.scale).ok();
            Bar::new(
                b.ts_ns,
                p(b.open)?,
                p(b.high)?,
                p(b.low)?,
                p(b.close)?,
                b.volume,
            )
            .ok()
        })
        .collect();
    let days: Option<Vec<i32>> = bars
        .iter()
        .map(|b| session_date(tz, b.ts_ns).map(date32))
        .collect();
    let (Some(kernel), Some(days)) = (kernel, days) else {
        return cut_series(market, tz, raw);
    };
    let names: Vec<&str> = bars
        .iter()
        .map(|b| {
            sources
                .get(usize::from(b.source))
                .map_or("", String::as_str)
        })
        .collect();
    // DAT-13c: a migrated history is adjusted through the day its rows were received (the
    // same receipt-day horizon as `edge`'s lane basis).
    let received: Vec<i32> = bars
        .iter()
        .zip(&days)
        .map(|(b, day)| session_date(tz, b.available_ns).map_or(*day, date32))
        .collect();
    let bar_basis = basis.lineage.basis_received(&days, &names, &received);
    let Ok(view) = crate::price_basis::view(
        symbol,
        basis.market,
        &kernel,
        &days,
        Some(&bar_basis),
        &basis.ledger,
        &basis.sessions,
        &basis.as_of,
    ) else {
        return cut_series(market, tz, raw);
    };
    let start = view.cuts.last().map_or(0, |cut| cut.index);
    let kept: Vec<RawBar> = view.bars[start..]
        .iter()
        .zip(&bars[start..])
        .map(|(adjusted, stored)| RawBar {
            ts_ns: stored.ts_ns,
            open: adjusted.bar.open().raw(),
            high: adjusted.bar.high().raw(),
            low: adjusted.bar.low().raw(),
            close: adjusted.bar.close().raw(),
            volume: adjusted.bar.volume(),
            scale: view.scale,
            ..*stored
        })
        .collect();
    let break_ratio = (start > 0)
        .then(|| {
            let prev = view.bars[start - 1].bar.close().raw();
            (prev > 0).then(|| view.bars[start].bar.close().raw() as f64 / prev as f64)
        })
        .flatten()
        .filter(|r| r.is_finite());
    let mut kept_sources: Vec<u16> = kept.iter().map(|b| b.source).collect();
    kept_sources.sort_unstable();
    kept_sources.dedup();
    Series {
        break_date: (start > 0).then(|| days[start]),
        break_ratio,
        dates: days[start..].to_vec(),
        bars: kept,
        sources: kept_sources,
        factor_revision: (!view.applied.is_empty()).then(|| view.factor_revision.clone()),
    }
}

/// The stored series after its last price break (module doc, "Series break") — what every
/// lane no ledger row or verdict reaches is read as. A US lane has none: a US ratio nothing
/// explains is flagged pending by the view, never a cut (owner 2026-10-10).
fn cut_series(market: &str, tz: chrono_tz::Tz, raw: &[RawBar]) -> Series {
    let bars = rescale(raw);
    let mut start = 0;
    let mut break_ratio = None;
    let breaks_cut = market == "KR";
    for i in (1..bars.len()).rev().filter(|_| breaks_cut) {
        let prev = bars[i - 1].close;
        let ratio = if prev > 0 {
            bars[i].close as f64 / prev as f64
        } else {
            f64::NAN
        };
        if is_break(market, &bars[i], &bars[i - 1]) {
            start = i;
            break_ratio = Some(ratio).filter(|r| r.is_finite());
            break;
        }
    }
    let kept: Vec<RawBar> = bars[start..].to_vec();
    let dates: Vec<i32> = kept
        .iter()
        .map(|b| session_date(tz, b.ts_ns).map_or(i32::MIN, date32))
        .collect();
    let mut sources: Vec<u16> = kept.iter().map(|b| b.source).collect();
    sources.sort_unstable();
    sources.dedup();
    Series {
        break_date: (start > 0).then(|| dates.first().copied()).flatten(),
        break_ratio,
        bars: kept,
        dates,
        sources,
        factor_revision: None,
    }
}

fn kernel_bars(series: &Series) -> Option<Vec<Bar>> {
    series
        .bars
        .iter()
        .map(|b| {
            let p = |raw: i64| Price::new(raw, b.scale).ok();
            Bar::new(
                b.ts_ns,
                p(b.open)?,
                p(b.high)?,
                p(b.low)?,
                p(b.close)?,
                b.volume,
            )
            .ok()
        })
        .collect()
}

fn bar_revision(market: &str, symbol: &str, series: &Series) -> String {
    let mut hasher = Sha256::new();
    for b in &series.bars {
        for v in [
            b.ts_ns,
            b.open,
            b.high,
            b.low,
            b.close,
            b.volume,
            i64::from(b.revision),
            i64::from(b.scale),
        ] {
            hasher.update(v.to_le_bytes());
        }
    }
    let first = series
        .dates
        .first()
        .map_or_else(String::new, |d| date_label(*d));
    let last = series
        .dates
        .last()
        .map_or_else(String::new, |d| date_label(*d));
    // A view a factor moved names it (an unadjusted series' revision is what it always was).
    if let Some(revision) = &series.factor_revision {
        hasher.update(b"price-basis\0");
        hasher.update(revision.as_bytes());
    }
    format!(
        "lake_d1:{market}:{symbol}:{first}:{last}:{}",
        &hex::encode(hasher.finalize())[..16]
    )
}

/// The periods of one instrument an analysis at `as_of` may read, newest first per kind.
pub fn select_periods_for<'a>(rows: &[&'a PeriodRow], as_of: i32) -> Vec<&'a PeriodRow> {
    select_periods_limited(rows, as_of, MAX_ANNUAL, MAX_QUARTERLY)
}

/// [`select_periods_for`] keeping at most `max_annual` / `max_quarterly` periods of each kind
/// (`screen_inputs` reads five annual EPS for the SUE; the analysis reads three).
pub fn select_periods_limited<'a>(
    rows: &[&'a PeriodRow],
    as_of: i32,
    max_annual: usize,
    max_quarterly: usize,
) -> Vec<&'a PeriodRow> {
    // Per period label: prefer the full statement over the main accounts, then the latest
    // filing, then the highest revision.
    let rank = |r: &PeriodRow| -> (u8, i32, u32) {
        let source = match r.source_id.as_str() {
            "opendart_full_financial" | "sec_edgar_companyfacts" => 2,
            _ => 1,
        };
        (source, r.available_date.unwrap_or(i32::MIN), r.revision)
    };
    let mut by_period: BTreeMap<&str, &PeriodRow> = BTreeMap::new();
    for row in rows {
        if row.available_date.is_none_or(|d| d > as_of) {
            continue; // unknown publication date cannot establish PIT eligibility
        }
        let replace = by_period
            .get(row.period.as_str())
            .is_none_or(|held| rank(row) > rank(held));
        if replace {
            by_period.insert(row.period.as_str(), row);
        }
    }
    let mut annual: Vec<&PeriodRow> = by_period
        .values()
        .filter(|r| r.period_type == "ANNUAL")
        .copied()
        .collect();
    annual.sort_by_key(|r| std::cmp::Reverse(r.fiscal_year));
    annual.truncate(max_annual);
    let mut quarterly: Vec<&PeriodRow> = by_period
        .values()
        .filter(|r| r.period_type == "QUARTERLY")
        .copied()
        .collect();
    quarterly.sort_by(|a, b| {
        (b.fiscal_year, b.fiscal_quarter.unwrap_or(0))
            .cmp(&(a.fiscal_year, a.fiscal_quarter.unwrap_or(0)))
    });
    quarterly.truncate(max_quarterly);
    annual.extend(quarterly);
    annual
}

/// Period order key: (fiscal year, quarter; an annual period is the year's end).
fn period_end_key(r: &PeriodRow) -> (i32, i32) {
    (
        r.fiscal_year,
        if r.period_type == "ANNUAL" {
            4
        } else {
            r.fiscal_quarter.unwrap_or(0)
        },
    )
}

fn operating_margin(r: &PeriodRow) -> Option<f64> {
    if !r.same_flow_duration(&["revenue", "operating_profit"]) {
        return None;
    }
    match (r.number("revenue"), r.number("operating_profit")) {
        (Some(rev), Some(op)) if rev > 0.0 => Some(op / rev * 100.0).filter(|v| v.is_finite()),
        _ => None,
    }
}

type HistoryRead = fn(&PeriodRow) -> Option<f64>;

/// `(metric, Korean label, annual reader)` of the latest-annual metrics.
fn annual_metric(key: &str) -> Option<(&'static str, HistoryRead)> {
    Some(match key {
        "roa_pct" => ("ROA", |r| r.number("roa_pct")),
        "operating_margin_pct" => ("영업이익률", operating_margin),
        "gross_margin_pct" => ("매출총이익률", |r| r.number("gross_margin_pct")),
        "revenue_yoy_pct" => ("매출 증가율", |r| r.number("revenue_yoy_pct")),
        "debt_ratio_pct" => ("부채비율", |r| r.number("debt_ratio_pct")),
        "current_ratio_pct" => ("유동비율", |r| r.number("current_ratio_pct")),
        "interest_coverage" => ("이자보상배율", |r| r.number("interest_coverage")),
        _ => return None,
    })
}

struct Valuation {
    per: Option<f64>,
    per_basis: Option<String>,
    pbr: Option<f64>,
    pbr_basis: Option<String>,
    eps: Option<f64>,
    bps: Option<f64>,
    per_reason: Option<String>,
    pbr_reason: Option<String>,
    eps_reason: Option<String>,
    bps_reason: Option<String>,
    traces: BTreeMap<&'static str, Value>,
    shares_used: Option<(f64, String)>,
}

fn scope_label(scope: &str) -> &'static str {
    match scope {
        "CONSOLIDATED" => "연결",
        "SEPARATE" => "별도",
        // the source states no consolidation scope (`UNKNOWN`), or a code outside the two
        "UNKNOWN" => "연결·개별 표기 없음",
        _ => "연결·별도 밖 범위 코드",
    }
}

fn valuation(
    market: &str,
    known_day: i32,
    close: Option<f64>,
    market_cap: Option<f64>,
    id: &Identity,
    periods: &[&PeriodRow],
    figures: Option<&crate::valuation::StatementFigures>,
) -> Valuation {
    let mut v = Valuation {
        per: None,
        per_basis: None,
        pbr: None,
        pbr_basis: None,
        eps: None,
        bps: None,
        per_reason: None,
        pbr_reason: None,
        eps_reason: None,
        bps_reason: None,
        traces: BTreeMap::new(),
        shares_used: None,
    };
    let Some(close) = close else {
        let why = "가격(lake D1) 없음 — 밸류에이션 산출 불가".to_string();
        v.per_reason = Some(why.clone());
        v.pbr_reason = Some(why.clone());
        v.eps_reason = Some(why.clone());
        v.bps_reason = Some(why);
        return v;
    };
    let reference = |name| id.valuation_refs.get(name).cloned().unwrap_or(Value::Null);
    let cap_input = if market == "KR" && id.listed_shares.as_ref().is_some_and(|(s, _, _)| *s > 0.0)
    {
        json!({"kind":"DERIVED_MARKET_CAP", "method":"CLOSE_TIMES_LISTED_SHARES", "value":market_cap,
            "inputs":[reference("shares")]})
    } else {
        reference("cap")
    };
    let latest_annual = periods
        .iter()
        .filter(|r| r.period_type == "ANNUAL")
        .max_by_key(|r| r.fiscal_year)
        .copied();
    let latest_bs = periods
        .iter()
        .filter(|r| r.number("total_equity").is_some())
        .max_by_key(|r| period_end_key(r))
        .copied();
    // ── the basis (G4, `valuation::basis`): one definition with the deep analysis, the report
    // and the desk — the last completed close over the parent's TTM EPS (else the latest fiscal
    // year's), over the latest controlling equity (else the latest balance sheet's) per share
    // (KR: listed less treasury) ──
    let basis_periods: Vec<BasisPeriod> = periods.iter().copied().map(BasisPeriod::of).collect();
    let shares = id.listed_shares.as_ref().map(|(s, _, _)| *s);
    let basis = crate::valuation::basis(market, close, shares, &basis_periods, figures);
    // KR: the treasury count the per-share count subtracted (`valuation::basis`'s rule).
    let treasury = figures
        .and_then(|f| f.treasury_shares.as_ref())
        .filter(|t| market == "KR" && shares.is_some_and(|s| s - t.value > 0.0));
    let treasury_input = treasury.map(|t| {
        json!({"kind":valuation_inputs::TREASURY_KIND, "field":"treasury_shares_common",
            "value":t.value, "as_of":t.on, "source":t.source})
    });
    let ttm = basis
        .eps
        .as_ref()
        .ok()
        .filter(|eps| eps.period.is_none())
        .and(figures.and_then(|f| f.eps_ttm.as_ref()));
    if let Some(ttm) = ttm {
        let eps_input = json!({"kind":"STATEMENTS_TTM_EPS", "field":"eps", "value":ttm.value,
            "label":ttm.label, "through":ttm.through,
            "rule":"FY(N-1) + YTD(N,q) - YTD(N-1,q), filed parent EPS"});
        v.traces.insert(
            "eps",
            valuation_inputs::method("TTM_EPS", vec![eps_input.clone()]),
        );
        v.traces.insert(
            "per",
            valuation_inputs::method("PRICE_OVER_TTM_EPS", vec![eps_input]),
        );
        v.eps = Some(ttm.value);
        v.per_basis = Some(format!("종가 ÷ {}", ttm.label));
        match &basis.per {
            Ok(per) => v.per = Some(*per),
            Err(gap) => v.per_reason = Some(gap.detail.clone()),
        }
    } else if let Some(p) = latest_annual {
        let eps_input = valuation_inputs::period(p, "eps");
        v.traces.insert(
            "eps",
            valuation_inputs::method("ANNUAL_EPS", vec![eps_input.clone()]),
        );
        v.traces.insert(
            "per",
            valuation_inputs::method("PRICE_OVER_ANNUAL_EPS", vec![eps_input]),
        );
        match &basis.eps {
            Ok(eps) => {
                v.eps = Some(eps.value);
                v.per_basis = Some(format!(
                    "종가 ÷ {} ({})",
                    eps.basis,
                    scope_label(&p.statement_scope)
                ));
            }
            Err(gap) => v.eps_reason = Some(gap.detail.clone()),
        }
        match &basis.per {
            Ok(per) => v.per = Some(*per),
            Err(gap) => v.per_reason = Some(gap.detail.clone()),
        }
    }
    // The per-share count the BPS divides: the listed shares, less the treasury count (KR).
    let shares_used = |id: &Identity| {
        id.listed_shares
            .as_ref()
            .map(|(count, source, _)| match treasury {
                Some(t) => (
                    count - t.value,
                    valuation_inputs::LISTED_LESS_TREASURY.to_owned(),
                ),
                None => (
                    *count,
                    reference("shares")["shares_basis"]
                        .as_str()
                        .unwrap_or(source)
                        .to_owned(),
                ),
            })
    };
    let controlling = basis
        .bps
        .as_ref()
        .ok()
        .filter(|bps| bps.period.is_none())
        .and(figures.and_then(|f| f.equity_controlling.as_ref()));
    if let Some(equity) = controlling {
        let mut inputs = vec![
            json!({"kind":"STATEMENTS_EQUITY_CONTROLLING", "field":"equity_controlling",
                "value":equity.value, "as_of":equity.on, "source":equity.source}),
            reference("shares"),
        ];
        inputs.extend(treasury_input.clone());
        v.traces.insert(
            "bps",
            valuation_inputs::method("CONTROLLING_EQUITY_OVER_SHARES", inputs.clone()),
        );
        v.traces.insert(
            "pbr",
            valuation_inputs::method("PRICE_OVER_BOOK_PER_SHARE", inputs),
        );
        match &basis.bps {
            Ok(bps) if bps.value > 0.0 => {
                v.bps = Some(bps.value);
                v.pbr_basis = Some(format!("종가 ÷ ({})", bps.basis));
                v.shares_used = shares_used(id);
            }
            Ok(_) => v.bps_reason = Some(format!("{} 지배주주 자본 0 이하 — BPS 없음", equity.on)),
            Err(gap) => v.bps_reason = Some(gap.detail.clone()),
        }
        match &basis.pbr {
            Ok(pbr) => v.pbr = Some(*pbr),
            Err(gap) => v.pbr_reason = Some(gap.detail.clone()),
        }
    } else if let Some(p) = latest_bs {
        let mut inputs = vec![
            valuation_inputs::period(p, "total_equity"),
            reference("shares"),
        ];
        inputs.extend(treasury_input.clone());
        v.traces.insert(
            "bps",
            valuation_inputs::method("BALANCE_EQUITY_OVER_LISTED_SHARES", inputs.clone()),
        );
        v.traces.insert(
            "pbr",
            valuation_inputs::method("PRICE_OVER_BOOK_PER_SHARE", inputs),
        );
        match &basis.bps {
            Ok(bps) if bps.value > 0.0 => {
                v.bps = Some(bps.value);
                v.pbr_basis = Some(format!(
                    "종가 ÷ ({}) ({})",
                    bps.basis,
                    scope_label(&p.statement_scope)
                ));
                v.shares_used = shares_used(id);
            }
            Ok(_) => v.bps_reason = Some(format!("{} 자본 0 이하 — BPS 없음", p.period)),
            Err(gap) => v.bps_reason = Some(gap.detail.clone()),
        }
        match &basis.pbr {
            Ok(pbr) => v.pbr = Some(*pbr),
            Err(gap) => v.pbr_reason = Some(gap.detail.clone()),
        }
    }
    // Without statements: each market's references, labelled as the approximations they are.
    if market == "KR" {
        if let Some((ey, bp, as_of)) = id.value_master {
            if v.per.is_none() && latest_annual.is_none() {
                match ey {
                    Some(ey) if ey > 0.0 => {
                        v.traces.insert(
                            "per",
                            valuation_inputs::method(
                                "INVERSE_REFERENCE_EARNINGS_YIELD",
                                vec![reference("earnings_yield")],
                            ),
                        );
                        v.per = Some(1.0 / ey).filter(|v| v.is_finite() && *v > 0.0);
                        v.per_basis = Some(format!(
                            "KIS 마스터 연환산 순이익 ÷ 시총(E/P) 역수 — 근사({})",
                            date_label(as_of)
                        ));
                    }
                    Some(_) => {
                        v.per_reason = Some("KIS 마스터 연환산 순이익 0 이하 — PER 없음".into())
                    }
                    None => {}
                }
            }
            if v.pbr.is_none()
                && latest_bs.is_none()
                && let Some(bp) = bp.filter(|b| *b > 0.0)
            {
                v.traces.insert(
                    "pbr",
                    valuation_inputs::method(
                        "INVERSE_REFERENCE_BOOK_TO_PRICE",
                        vec![reference("book_to_price")],
                    ),
                );
                v.pbr = Some(1.0 / bp).filter(|v| v.is_finite() && *v > 0.0);
                v.pbr_basis = Some(format!(
                    "KIS 마스터 순이익÷ROE 역산 자기자본 ÷ 시총(B/P) 역수 — 근사(±17%, {})",
                    date_label(as_of)
                ));
            }
        }
    } else {
        if latest_annual.is_none()
            && let (Some((ni, as_of)), Some(cap)) = (id.ttm_net_income, market_cap)
        {
            v.traces.insert(
                "per",
                valuation_inputs::method(
                    "MARKET_CAP_OVER_COMPACT_TTM_NET_INCOME",
                    vec![cap_input.clone(), reference("ttm_net_income")],
                ),
            );
            if reference("ttm_net_income")["currency"] != "USD"
                || reference("cap")["currency"] != "USD"
            {
                v.per_reason =
                    Some("시가총액·TTM 순이익 원천 통화 미확인 또는 가격 통화와 불일치".into());
            } else if ni > 0.0 {
                v.per = Some(cap / ni).filter(|v| v.is_finite() && *v > 0.0);
                v.per_basis = Some(format!(
                    "스크리너 시총 ÷ SEC compact TTM 순이익({})",
                    date_label(as_of)
                ));
            } else {
                v.per_reason = Some("SEC TTM 순이익 0 이하 — PER 없음".into());
            }
        }
        if latest_bs.is_none() {
            match &id.book {
                Some((equity, Some(shares), source, as_of)) if *equity > 0.0 && *shares > 0.0 => {
                    let inputs = vec![reference("book_equity"), reference("book_shares")];
                    v.traces.insert(
                        "bps",
                        valuation_inputs::method(
                            "BOOK_EQUITY_OVER_REFERENCE_SHARES",
                            inputs.clone(),
                        ),
                    );
                    v.traces.insert(
                        "pbr",
                        valuation_inputs::method("PRICE_OVER_BOOK_PER_SHARE", inputs),
                    );
                    let bps = equity / shares;
                    v.bps = Some(bps).filter(|v| v.is_finite() && *v > 0.0);
                    v.pbr = v
                        .bps
                        .and_then(|bps| Some(close / bps).filter(|v| v.is_finite() && *v > 0.0));
                    if v.bps.is_some() {
                        v.shares_used = Some((
                            *shares,
                            reference("book_shares")["shares_basis"]
                                .as_str()
                                .unwrap_or(source)
                                .into(),
                        ));
                    }
                    v.pbr_basis = Some(format!(
                        "주가 ÷ (SEC 최신 자기자본 ÷ 주식수) — {source} {}",
                        date_label(*as_of)
                    ));
                }
                Some((equity, None, source, as_of)) if *equity > 0.0 => {
                    if let Some(cap) = market_cap {
                        v.traces.insert(
                            "pbr",
                            valuation_inputs::method(
                                "MARKET_CAP_OVER_BOOK_EQUITY",
                                vec![cap_input, reference("book_equity")],
                            ),
                        );
                        v.pbr = Some(cap / equity).filter(|v| v.is_finite() && *v > 0.0);
                        v.pbr_basis = Some(format!(
                            "스크리너 시총 ÷ SEC 자기자본 — {source} {}",
                            date_label(*as_of)
                        ));
                    }
                }
                Some(_) => v.pbr_reason = Some("SEC 자기자본 0 이하 — PBR 없음".into()),
                None => {}
            }
        }
    }
    if market == "US"
        && latest_bs.is_none()
        && id.book.is_some()
        && (reference("book_equity")["currency"] != "USD"
            || (v
                .traces
                .get("pbr")
                .is_some_and(|t| t["method"] == "MARKET_CAP_OVER_BOOK_EQUITY")
                && reference("cap")["currency"] != "USD"))
    {
        v.pbr = None;
        v.bps = None;
        v.shares_used = None;
        v.pbr_reason = Some("SEC 자본·시가총액 원천 통화 미확인 또는 가격 통화와 불일치".into());
        v.bps_reason = v.pbr_reason.clone();
    }
    let future_reference = |name| {
        id.valuation_refs
            .get(name)
            .and_then(|r| r["field_as_of"].as_str())
            .and_then(|s| crate::time::parse_date(s).ok())
            .is_some_and(|d| d > known_day)
    };
    if market == "US"
        && latest_bs.is_none()
        && (future_reference("book_equity") || (v.bps.is_some() && future_reference("book_shares")))
    {
        v.pbr = None;
        v.bps = None;
        v.shares_used = None;
        v.pbr_reason = Some("자본·주식수 원 기준일이 판단 기준일 이후 — 계산 보류".into());
        v.bps_reason = v.pbr_reason.clone();
    }
    // The listed shares a book per share divides by were stated after the judging day (the PER
    // reads no shares: the price over the EPS).
    if latest_bs.is_some() && future_reference("shares") {
        v.pbr = None;
        v.bps = None;
        v.shares_used = None;
        v.pbr_reason = Some("주식수 원 기준일이 판단 기준일 이후 — 계산 보류".into());
        v.bps_reason = v.pbr_reason.clone();
    }
    // A blank figure without its own reason: the basis's gap, or — a reference approximation
    // tried (its trace) — its inputs' range.
    let blank = |name: &str, gap: Option<&crate::valuation::Gap>, traced: bool| match gap {
        Some(gap) if !traced => gap.detail.clone(),
        _ => format!("{name} 필수 입력·분모 또는 산술 범위 확인 필요"),
    };
    if v.per.is_none() && v.per_reason.is_none() {
        let traced = v.traces.contains_key("per");
        v.per_reason = Some(blank("PER", basis.per.as_ref().err(), traced));
    }
    if v.pbr.is_none() && v.pbr_reason.is_none() {
        let traced = v.traces.contains_key("pbr");
        v.pbr_reason = Some(blank("PBR", basis.pbr.as_ref().err(), traced));
    }
    if v.eps.is_none() && v.eps_reason.is_none() {
        let traced = v.traces.contains_key("eps");
        v.eps_reason = Some(blank("EPS", basis.eps.as_ref().err(), traced));
    }
    if v.bps.is_none() && v.bps_reason.is_none() {
        let traced = v.traces.contains_key("bps");
        v.bps_reason = Some(blank("BPS", basis.bps.as_ref().err(), traced));
    }
    v
}

/// The Piotroski inputs of `annual` periods (shared with `screen_inputs`, one mapping).
pub fn piotroski_inputs(annual: &[&PeriodRow]) -> Vec<PeriodInput> {
    annual
        .iter()
        .map(|r| PeriodInput {
            period: r.period.clone(),
            fiscal_year: r.fiscal_year,
            scope: r.statement_scope.clone(),
            currency: r.currency.clone(),
            unit: r.unit,
            net_income: r.number("net_income"),
            operating_profit: r.number("operating_profit"),
            cfo: r.number("operating_cash_flow"),
            roa_pct: r.number("roa_pct"),
            debt_ratio: r.number("debt_ratio_pct"),
            current_ratio: r.number("current_ratio_pct"),
            capital_stock: r.number("capital_stock"),
            gross_margin: r.number("gross_margin_pct"),
            sales: r.number("revenue"),
            total_assets: r.number("total_assets"),
            source_revision: r.source_revision.clone(),
            reported_flows: r.flow_receipt.as_ref().map(|receipt| {
                receipt.value()["fields"]
                    .as_object()
                    .expect("validated receipt fields")
                    .iter()
                    .map(|(name, field)| ReportedFlow {
                        name: name.clone(),
                        basis: field["basis"].as_str().map(str::to_string),
                        start: field["start"]
                            .as_str()
                            .and_then(|s| crate::time::parse_date(s).ok()),
                        end: field["end"]
                            .as_str()
                            .and_then(|s| crate::time::parse_date(s).ok()),
                        value: field["value"].as_f64(),
                    })
                    .collect()
            }),
        })
        .collect()
}

fn set(table: &Table, cells: &mut [Cell], name: &str, cell: Cell) -> Result<()> {
    table.set(cells, name, cell)
}

/// The market's session date the run analyses: the newest session with bars for at least half
/// as many instruments as the busiest session of the last ten (a lone early bar of one
/// instrument does not move the whole market's date).
pub fn market_as_of(tz: chrono_tz::Tz, bars: &BarsLoad, exclude: &HashSet<&str>) -> Option<i32> {
    let mut counts: BTreeMap<i32, usize> = BTreeMap::new();
    for (id, series) in &bars.series {
        if exclude.contains(id.as_str()) {
            continue;
        }
        for bar in series.iter().rev().take(RECENT_SESSIONS) {
            if let Some(d) = session_date(tz, bar.ts_ns) {
                *counts.entry(date32(d)).or_default() += 1;
            }
        }
    }
    let recent: Vec<(i32, usize)> = counts.into_iter().rev().take(10).collect();
    let busiest = recent.iter().map(|(_, n)| *n).max()?;
    recent
        .into_iter()
        .find(|(_, n)| *n * 2 >= busiest)
        .map(|(d, _)| d)
}

/// The last market date whose inputs a run at `computed_at_ns` may read: the run's own market
/// date, never earlier than the session analysed.
pub fn known_day(tz: chrono_tz::Tz, as_of: i32, computed_at_ns: i64) -> i32 {
    session_date(tz, computed_at_ns)
        .map(date32)
        .map_or(as_of, |d| d.max(as_of))
}

/// What one run produced.
pub struct Output {
    /// Session date analysed.
    pub as_of_date: i32,
    /// `analysis_universe.v4` rows.
    pub universe: RecordBatch,
    /// `analysis_evaluations.v1` rows.
    pub evaluations: RecordBatch,
    /// Counters for the log.
    pub stats: BTreeMap<String, usize>,
}

/// Computes every instrument of `inputs.market`, every lane on its stored series (no
/// corporate-action ledger — [`compute_with`] on [`MarketBasis::none`]).
pub fn compute(inputs: &Inputs<'_>) -> Result<Output> {
    let market = stock_domain::market::MarketId::from_code(inputs.market)
        .map_err(|e| invalid(e.to_string()))?;
    compute_with(inputs, &MarketBasis::none(market))
}

/// Computes every instrument of `inputs.market` on the market's price basis `basis` (module
/// doc, "Series break").
#[allow(clippy::too_many_lines)]
pub fn compute_with(inputs: &Inputs<'_>, basis: &MarketBasis) -> Result<Output> {
    let market = inputs.market;
    let tz = market_tz(market)?;
    let benchmark_id = lake_benchmark(market);
    let exclude: HashSet<&str> = context_lanes(market, inputs.bars);
    let as_of = market_as_of(tz, inputs.bars, &exclude)
        .ok_or_else(|| invalid(format!("{market}: lake D1 에 최근 세션이 없음")))?;
    let as_of_start = day_start_ns(tz, as_of).unwrap_or(0);
    // What is known at the run: the analysis describes the latest completed session with every
    // input published up to the run's own market date (a weekend or holiday run reads the
    // masters refreshed after the session). Nothing dated after the run's date is read.
    let known_day = known_day(tz, as_of, inputs.computed_at_ns);

    let mut by_instrument_ref: BTreeMap<&str, Vec<&ReferenceRow>> = BTreeMap::new();
    for row in &inputs.references {
        if row.as_of_date <= known_day {
            by_instrument_ref
                .entry(row.instrument_id.as_str())
                .or_default()
                .push(row);
        }
    }
    let mut by_instrument_periods: HashMap<&str, Vec<&PeriodRow>> = HashMap::new();
    for row in &inputs.periods {
        by_instrument_periods
            .entry(row.instrument_id.as_str())
            .or_default()
            .push(row);
    }
    // Universe: every instrument the reference names, plus every instrument with a bar in
    // the last sessions (a listing the reference has not caught yet), benchmarks aside.
    let identity_sources: &[&str] = if market == "KR" {
        &["kis_sector_master", "krx_openapi_daily"]
    } else {
        US_MASTER_SOURCES
    };
    let mut universe: Vec<String> = by_instrument_ref
        .iter()
        .filter(|(_, rows)| {
            rows.iter()
                .any(|r| identity_sources.contains(&r.source_id.as_str()))
        })
        .map(|(id, _)| (*id).to_string())
        .collect();
    let named: HashSet<String> = universe.iter().cloned().collect();
    let recent_floor = {
        // The date `RECENT_SESSIONS` sessions before `as_of` (by the benchmark's calendar
        // when present, else calendar days × 1.5).
        let dates: Vec<i32> = inputs
            .benchmark
            .keys()
            .copied()
            .filter(|d| *d <= as_of)
            .collect();
        if dates.len() > RECENT_SESSIONS {
            dates[dates.len() - 1 - RECENT_SESSIONS]
        } else {
            as_of - i32::try_from(RECENT_SESSIONS * 3 / 2).unwrap_or(30)
        }
    };
    for (id, series) in &inputs.bars.series {
        if exclude.contains(id.as_str()) || named.contains(id) {
            continue;
        }
        let last = series
            .last()
            .and_then(|b| session_date(tz, b.ts_ns))
            .map(date32);
        if last.is_some_and(|d| d >= recent_floor && d <= as_of) {
            universe.push(id.clone());
        }
    }
    universe.sort();

    let table = Table::new(analysis_universe_schema_v4());
    let mut rows: Vec<Row> = Vec::with_capacity(universe.len());
    let mut stats: BTreeMap<String, usize> = BTreeMap::new();
    let mut count = |key: &str| *stats.entry(key.to_string()).or_default() += 1;

    for symbol in &universe {
        let refs = by_instrument_ref
            .get(symbol.as_str())
            .map_or(&[][..], Vec::as_slice);
        let id = resolve_identity(market, refs);
        let raw = inputs.bars.series.get(symbol);
        // Bars up to the session analysed (a later bar would be future information).
        let raw_until: Vec<RawBar> = raw
            .map(|s| {
                s.iter()
                    .copied()
                    .filter(|b| session_date(tz, b.ts_ns).is_some_and(|d| date32(d) <= as_of))
                    .collect()
            })
            .unwrap_or_default();
        let series = cut_series_on(market, tz, symbol, &raw_until, &inputs.bars.sources, basis);
        let bars = kernel_bars(&series).unwrap_or_default();
        let last = series.bars.last().copied();
        let close = last.map(|b| b.value(b.close));
        let close_date = series.dates.last().copied();
        let source_bar_revision =
            (!series.bars.is_empty()).then(|| bar_revision(market, symbol, &series));

        let mut cells = table.row();
        set(
            &table,
            &mut cells,
            "instrument_id",
            Cell::Str(symbol.clone()),
        )?;
        set(&table, &mut cells, "market", Cell::Str(market.to_string()))?;
        set(&table, &mut cells, "as_of_date", Cell::Date(as_of))?;
        set(
            &table,
            &mut cells,
            "computed_at_ns",
            Cell::I64(inputs.computed_at_ns),
        )?;
        set(
            &table,
            &mut cells,
            "rule_version",
            Cell::Str(COMPUTE_RULE_VERSION.to_string()),
        )?;
        set(&table, &mut cells, "name", Cell::opt_str(id.name.clone()))?;
        set(
            &table,
            &mut cells,
            "name_local",
            Cell::opt_str(id.name_local.clone()),
        )?;
        set(
            &table,
            &mut cells,
            "sector",
            Cell::opt_str(id.sector.clone()),
        )?;
        set(
            &table,
            &mut cells,
            "sector_code",
            Cell::opt_str(id.sector_code.clone()),
        )?;
        set(
            &table,
            &mut cells,
            "industry",
            Cell::opt_str(id.industry.clone()),
        )?;
        set(&table, &mut cells, "board", Cell::opt_str(id.board.clone()))?;
        set(
            &table,
            &mut cells,
            "issuer_code",
            Cell::opt_str(id.issuer_code.clone()),
        )?;
        set(
            &table,
            &mut cells,
            "identity_sources",
            Cell::opt_str((!id.sources.is_empty()).then(|| id.sources.join("+"))),
        )?;

        // ── market cap ──
        let currency = if market == "KR" { "KRW" } else { "USD" };
        let (market_cap, cap_source, cap_as_of) = match (&id.listed_shares, close, market) {
            (Some((shares, source, _)), Some(c), "KR") if *shares > 0.0 => (
                Some(c * shares),
                Some(format!("종가×{source} 상장주식수")),
                close_date,
            ),
            _ => match &id.market_cap_ref {
                Some((cap, source, d)) if *cap > 0.0 => {
                    (Some(*cap), Some(source.clone()), Some(*d))
                }
                _ => (None, None, None),
            },
        };
        set(&table, &mut cells, "market_cap", Cell::opt_f64(market_cap))?;
        set(
            &table,
            &mut cells,
            "market_cap_currency",
            Cell::opt_str(market_cap.map(|_| currency)),
        )?;
        set(
            &table,
            &mut cells,
            "market_cap_source",
            Cell::opt_str(cap_source),
        )?;
        set(
            &table,
            &mut cells,
            "market_cap_as_of",
            Cell::opt_date(cap_as_of),
        )?;
        set(
            &table,
            &mut cells,
            "listed_shares",
            Cell::opt_f64(id.listed_shares.as_ref().map(|s| s.0)),
        )?;
        set(
            &table,
            &mut cells,
            "shares_basis",
            Cell::opt_str(id.listed_shares.as_ref().map(|s| s.1.clone())),
        )?;

        // ── price and technicals ──
        set(&table, &mut cells, "close", Cell::opt_f64(close))?;
        set(&table, &mut cells, "close_date", Cell::opt_date(close_date))?;
        set(
            &table,
            &mut cells,
            "price_available_at_ns",
            Cell::opt_i64(last.map(|b| b.available_ns)),
        )?;
        set(
            &table,
            &mut cells,
            "price_currency",
            Cell::opt_str(close.map(|_| currency)),
        )?;
        set(
            &table,
            &mut cells,
            "bar_revision",
            Cell::opt_str(source_bar_revision.clone()),
        )?;
        set(
            &table,
            &mut cells,
            "bar_sources",
            Cell::opt_str((!series.sources.is_empty()).then(|| {
                series
                    .sources
                    .iter()
                    .filter_map(|i| inputs.bars.sources.get(usize::from(*i)))
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("+")
            })),
        )?;
        set(
            &table,
            &mut cells,
            "bar_count",
            Cell::I32(i32::try_from(series.bars.len()).unwrap_or(i32::MAX)),
        )?;
        set(
            &table,
            &mut cells,
            "bars_first_date",
            Cell::opt_date(series.dates.first().copied()),
        )?;
        set(
            &table,
            &mut cells,
            "series_break_date",
            Cell::opt_date(series.break_date),
        )?;
        set(
            &table,
            &mut cells,
            "series_break_ratio",
            Cell::opt_f64(series.break_ratio),
        )?;

        let closes: Vec<Price> = bars.iter().map(Bar::close).collect();
        let mut realized_vol = None;
        let mut vol_reason = None;
        if !bars.is_empty() {
            let scale = series.bars[0].scale;
            let unscale = |v: f64| v / 10f64.powi(i32::from(scale));
            let ok = |r: std::result::Result<Option<f64>, _>| r.ok().flatten();
            let atr = wilder_atr(&bars, 14)
                .ok()
                .flatten()
                .map(|a| unscale(a.stat()));
            set(&table, &mut cells, "atr14", Cell::opt_f64(atr))?;
            set(
                &table,
                &mut cells,
                "rsi14",
                Cell::opt_f64(ok(wilder_rsi(&closes, 14))),
            )?;
            for window in MA_WINDOWS {
                let value = ok(sma(&closes, window)).map(unscale);
                set(
                    &table,
                    &mut cells,
                    &format!("sma{window}"),
                    Cell::opt_f64(value),
                )?;
            }
            if let Ok(Some((lower, mid, upper))) = bollinger_bands(&closes, 20, 2.0) {
                set(
                    &table,
                    &mut cells,
                    "bb_lower",
                    Cell::opt_f64(Some(unscale(lower))),
                )?;
                set(
                    &table,
                    &mut cells,
                    "bb_mid",
                    Cell::opt_f64(Some(unscale(mid))),
                )?;
                set(
                    &table,
                    &mut cells,
                    "bb_upper",
                    Cell::opt_f64(Some(unscale(upper))),
                )?;
            }
            if series.bars.len() >= RANGE_WINDOW {
                let window = &series.bars[series.bars.len() - RANGE_WINDOW..];
                let hi = window.iter().map(|b| b.high).max().unwrap_or(0);
                let lo = window.iter().map(|b| b.low).min().unwrap_or(0);
                let last_bar = window[window.len() - 1];
                set(
                    &table,
                    &mut cells,
                    "high_252",
                    Cell::F64(last_bar.value(hi)),
                )?;
                set(&table, &mut cells, "low_252", Cell::F64(last_bar.value(lo)))?;
                if hi > lo {
                    let position = (last_bar.close - lo) as f64 / (hi - lo) as f64 * 100.0;
                    set(
                        &table,
                        &mut cells,
                        "week52_position_pct",
                        Cell::F64(position),
                    )?;
                }
            }
            // Prior session: the newest bar before the pit cutoff's session date — the pit
            // cutoff is the evening of the last session, so it is the bar before the last one
            // (`build_company_analysis._prior_session_bar`).
            if series.bars.len() >= 2 {
                let prior = series.bars[series.bars.len() - 2];
                set(
                    &table,
                    &mut cells,
                    "prior_high",
                    Cell::F64(prior.value(prior.high)),
                )?;
                set(
                    &table,
                    &mut cells,
                    "prior_low",
                    Cell::F64(prior.value(prior.low)),
                )?;
            }
            if let Some(close_price) = closes.last()
                && let Ok((support, resistance)) = nearest_swing_levels(&bars, *close_price)
            {
                let lb = series.bars[series.bars.len() - 1];
                set(
                    &table,
                    &mut cells,
                    "swing_support",
                    Cell::opt_f64(support.map(|p| lb.value(p.raw()))),
                )?;
                set(
                    &table,
                    &mut cells,
                    "swing_resistance",
                    Cell::opt_f64(resistance.map(|p| lb.value(p.raw()))),
                )?;
            }
            // Drawdown from the window's peak (ties → the most recent date).
            let (mut pc_i, mut ph_i) = (0usize, 0usize);
            for (i, b) in series.bars.iter().enumerate() {
                let (pc, ph) = (series.bars[pc_i], series.bars[ph_i]);
                if (b.close, series.dates[i]) >= (pc.close, series.dates[pc_i]) {
                    pc_i = i;
                }
                if (b.high, series.dates[i]) >= (ph.high, series.dates[ph_i]) {
                    ph_i = i;
                }
            }
            let (pc, ph) = (series.bars[pc_i], series.bars[ph_i]);
            if let Some(c) = close {
                let peak_close = pc.value(pc.close);
                let peak_high = ph.value(ph.high);
                set(&table, &mut cells, "peak_close", Cell::F64(peak_close))?;
                set(
                    &table,
                    &mut cells,
                    "peak_close_date",
                    Cell::Date(series.dates[pc_i]),
                )?;
                set(&table, &mut cells, "peak_high", Cell::F64(peak_high))?;
                set(
                    &table,
                    &mut cells,
                    "peak_high_date",
                    Cell::Date(series.dates[ph_i]),
                )?;
                set(
                    &table,
                    &mut cells,
                    "drawdown_from_close_pct",
                    Cell::opt_f64(
                        (peak_close > 0.0).then(|| (peak_close - c) / peak_close * 100.0),
                    ),
                )?;
                set(
                    &table,
                    &mut cells,
                    "drawdown_from_high_pct",
                    Cell::opt_f64((peak_high > 0.0).then(|| (peak_high - c) / peak_high * 100.0)),
                )?;
            }
            // Beta and volatility against the board's benchmark, joined on session dates.
            let (bench, bench_label) = match (market, id.board.as_deref()) {
                ("KR", Some("KOSDAQ")) => (&inputs.benchmark_kosdaq, "KOSDAQ"),
                ("KR", Some("KOSPI")) => (&inputs.benchmark, "KOSPI"),
                ("KR", _) => (&BTreeMap::new(), ""),
                _ => (&inputs.benchmark, benchmark_id),
            };
            if bench.is_empty() {
                vol_reason = Some(if bench_label.is_empty() {
                    "보드(KOSPI/KOSDAQ) 표기 없음 — 베타 벤치마크를 고르지 않음".to_string()
                } else {
                    format!(
                        "{bench_label} 지수 일봉이 lake 에 없음(bars market={market} tf=D1 {bench_label})"
                    )
                });
            } else {
                let mut stock: Vec<Price> = Vec::new();
                let mut index: Vec<Price> = Vec::new();
                for (b, d) in series.bars.iter().zip(&series.dates) {
                    if let Some(level) = bench.get(d)
                        && let (Ok(s), Some(m)) = (Price::new(b.close, b.scale), price_of(*level))
                    {
                        stock.push(s);
                        index.push(m);
                    }
                }
                if stock.len() < MARKET_RISK_MIN_OBS + 1 {
                    vol_reason = Some(format!(
                        "{bench_label} 과 날짜가 겹치는 봉 {}개 — 최소 {}개",
                        stock.len(),
                        MARKET_RISK_MIN_OBS + 1
                    ));
                } else if let Ok(Some(signal)) = compute_market_risk(
                    &stock,
                    &index,
                    MARKET_RISK_WINDOW_DAYS,
                    MARKET_RISK_MIN_OBS,
                ) {
                    set(&table, &mut cells, "beta", Cell::opt_f64(Some(signal.beta)))?;
                    set(
                        &table,
                        &mut cells,
                        "beta_window_days",
                        Cell::I32(i32::try_from(signal.window_days).unwrap_or(0)),
                    )?;
                    set(
                        &table,
                        &mut cells,
                        "beta_sample",
                        Cell::I32(i32::try_from(signal.sample).unwrap_or(0)),
                    )?;
                    set(
                        &table,
                        &mut cells,
                        "beta_benchmark",
                        Cell::Str(bench_label.to_string()),
                    )?;
                    realized_vol = signal.realized_vol_annual.map(|v| v * 100.0);
                    set(
                        &table,
                        &mut cells,
                        "realized_vol_annual_pct",
                        Cell::opt_f64(realized_vol),
                    )?;
                    set(
                        &table,
                        &mut cells,
                        "residual_vol_annual_pct",
                        Cell::opt_f64(signal.residual_vol_annual.map(|v| v * 100.0)),
                    )?;
                } else {
                    vol_reason = Some("시장 리스크 회귀가 성립하지 않음".to_string());
                }
            }
        }

        // ── fundamentals ──
        let period_rows = by_instrument_periods
            .get(symbol.as_str())
            .map_or(&[][..], Vec::as_slice);
        let periods = select_periods_for(period_rows, known_day);
        set(
            &table,
            &mut cells,
            "fiscal_month",
            Cell::opt_i32(
                crate::fiscal_calendar::fiscal_month_of(id.fiscal_month, &periods)
                    .and_then(|m| i32::try_from(m).ok()),
            ),
        )?;
        let annual: Vec<&PeriodRow> = {
            let mut a: Vec<&PeriodRow> = periods
                .iter()
                .filter(|r| r.period_type == "ANNUAL")
                .copied()
                .collect();
            a.sort_by_key(|x| x.fiscal_year);
            a
        };
        let mut fundamentals_sources: Vec<&str> =
            periods.iter().map(|r| r.source_id.as_str()).collect();
        fundamentals_sources.sort_unstable();
        fundamentals_sources.dedup();
        let fundamentals_revision = (!periods.is_empty()).then(|| {
            let mut hasher = Sha256::new();
            for r in &periods {
                hasher.update(r.source_revision.as_bytes());
                hasher.update([0x1f]);
                hasher.update(r.revision.to_le_bytes());
            }
            format!("periods:{}", &hex::encode(hasher.finalize())[..16])
        });
        let latest_period = periods.iter().max_by_key(|r| period_end_key(r)).copied();
        set(
            &table,
            &mut cells,
            "fundamentals_revision",
            Cell::opt_str(fundamentals_revision.clone()),
        )?;
        set(
            &table,
            &mut cells,
            "fundamentals_sources",
            Cell::opt_str(
                (!fundamentals_sources.is_empty()).then(|| fundamentals_sources.join("+")),
            ),
        )?;
        set(
            &table,
            &mut cells,
            "fundamentals_periods",
            Cell::I32(i32::try_from(periods.len()).unwrap_or(0)),
        )?;
        set(
            &table,
            &mut cells,
            "latest_annual_period",
            Cell::opt_str(annual.last().map(|r| r.period.clone())),
        )?;
        set(
            &table,
            &mut cells,
            "latest_period",
            Cell::opt_str(latest_period.map(|r| r.period.clone())),
        )?;
        set(
            &table,
            &mut cells,
            "fundamentals_available_date",
            Cell::opt_date(periods.iter().filter_map(|r| r.available_date).max()),
        )?;

        let val = valuation(
            market,
            known_day,
            close,
            market_cap,
            &id,
            &periods,
            inputs.statements.get(symbol.as_str()),
        );
        set(&table, &mut cells, "per", Cell::opt_f64(val.per))?;
        set(
            &table,
            &mut cells,
            "per_basis",
            Cell::opt_str(val.per_basis.clone()),
        )?;
        set(&table, &mut cells, "pbr", Cell::opt_f64(val.pbr))?;
        set(
            &table,
            &mut cells,
            "pbr_basis",
            Cell::opt_str(val.pbr_basis.clone()),
        )?;
        set(&table, &mut cells, "eps", Cell::opt_f64(val.eps))?;
        set(&table, &mut cells, "bps", Cell::opt_f64(val.bps))?;
        let quote = json!({"kind":"COMPLETED_D1", "price":close, "currency":close.map(|_| currency),
            "bar_revision":source_bar_revision, "date":close_date.map(date_label),
            "available_at_ns":last.map(|b| b.available_ns)});
        let (valuation_receipt, valuation_sha) = valuation_inputs::seal(
            symbol,
            market,
            quote,
            &[
                (
                    "per",
                    val.per,
                    val.traces.get("per").cloned(),
                    val.per_reason.clone(),
                ),
                (
                    "pbr",
                    val.pbr,
                    val.traces.get("pbr").cloned(),
                    val.pbr_reason.clone(),
                ),
                (
                    "bps",
                    val.bps,
                    val.traces.get("bps").cloned(),
                    val.bps_reason.clone().filter(|_| val.bps.is_none()),
                ),
                (
                    "eps",
                    val.eps,
                    val.traces.get("eps").cloned(),
                    val.eps_reason.clone().filter(|_| val.eps.is_none()),
                ),
            ],
        )?;
        set(
            &table,
            &mut cells,
            "valuation_fundamentals_revision",
            Cell::Str(format!("valuation_inputs:{valuation_sha}")),
        )?;
        set(
            &table,
            &mut cells,
            "valuation_input_receipt",
            Cell::Str(valuation_receipt),
        )?;
        set(
            &table,
            &mut cells,
            "valuation_input_sha256",
            Cell::Str(valuation_sha),
        )?;
        set(
            &table,
            &mut cells,
            "valuation_bps_shares",
            Cell::opt_f64(val.shares_used.as_ref().map(|(value, _)| *value)),
        )?;
        set(
            &table,
            &mut cells,
            "valuation_bps_shares_basis",
            Cell::opt_str(val.shares_used.map(|(_, source)| source)),
        )?;

        let piotroski = piotroski::score(&piotroski_inputs(&annual));
        if let Ok(score) = &piotroski {
            set(
                &table,
                &mut cells,
                "piotroski_f_score",
                Cell::I32(score.f_score),
            )?;
            set(
                &table,
                &mut cells,
                "piotroski_coverage",
                Cell::I32(score.coverage),
            )?;
            set(
                &table,
                &mut cells,
                "piotroski_current_period",
                Cell::Str(score.current_period.clone()),
            )?;
            set(
                &table,
                &mut cells,
                "piotroski_prior_period",
                Cell::Str(score.prior_period.clone()),
            )?;
            set(
                &table,
                &mut cells,
                "piotroski_cfo_proxy_used",
                Cell::Bool(score.cfo_proxy_used),
            )?;
            for (name, criterion) in PIOTROSKI_CRITERIA.iter().zip(score.criteria) {
                set(
                    &table,
                    &mut cells,
                    &format!("piotroski_{name}"),
                    Cell::opt_bool(criterion),
                )?;
            }
            let reasons: Vec<(&str, &str)> = PIOTROSKI_CRITERIA
                .iter()
                .zip(score.component_reasons)
                .filter_map(|(name, reason)| reason.map(|reason| (*name, reason)))
                .collect();
            for (name, value) in [
                (
                    "piotroski_current_fundamentals_revision",
                    score.fundamentals_revision.clone(),
                ),
                (
                    "piotroski_prior_fundamentals_revision",
                    score.prior_fundamentals_revision.clone(),
                ),
                ("piotroski_rule_version", piotroski::RULE_VERSION.into()),
                ("piotroski_period_basis", score.period_basis.into()),
                (
                    "piotroski_component_reasons",
                    serde_json::to_string(&reasons)
                        .map_err(|e| invalid(format!("Piotroski reasons: {e}")))?,
                ),
            ] {
                set(&table, &mut cells, name, Cell::Str(value))?;
            }
        }

        // ── section health ──
        let identity_health = if id.name.is_some() && id.sector.is_some() {
            if id.newest_as_of.is_some_and(|d| d + 7 < known_day) {
                health::STALE
            } else {
                health::LIVE
            }
        } else if id.name.is_some() {
            health::STALE
        } else {
            health::EMPTY
        };
        let identity_reason = match identity_health {
            health::LIVE => None,
            health::STALE if id.sector.is_none() => Some(match &id.sector_code {
                Some(code) => format!(
                    "KIS 업종 코드 {code} 의 이름을 업종 마스터가 해석하지 못함 — 섹터 비교 없음"
                ),
                None => "업종 분류 원천에 이 종목 없음(이름만 있음) — 섹터 비교 없음".to_string(),
            }),
            health::STALE => id.newest_as_of.map(|d| {
                format!(
                    "참조 원천 기준일 {} (분석일 {})",
                    date_label(d),
                    date_label(as_of)
                )
            }),
            _ => {
                Some("참조 원천(업종 마스터·명부)에 이 종목 없음 — 가격만 lake 에 있음".to_string())
            }
        };
        set(
            &table,
            &mut cells,
            "identity_health",
            Cell::Str(identity_health.to_string()),
        )?;
        set(
            &table,
            &mut cells,
            "identity_blank_reason",
            Cell::opt_str(identity_reason),
        )?;
        let (price_health, price_reason) = match close_date {
            None => (health::EMPTY, Some("lake D1 에 이 종목의 봉 없음".to_string())),
            Some(d) if d < as_of => (
                health::STALE,
                Some(format!("마지막 봉 {} — 시장 기준일 {} (거래정지·상장폐지 여부 확인)", date_label(d), date_label(as_of))),
            ),
            Some(_) => (
                health::LIVE,
                series.break_date.map(|d| {
                    format!(
                        "기업행위 추정 불연속({} 종가비 {:.3}) 이후 {}봉만 사용 — 수정 계수 계층(DAT-13) 전",
                        date_label(d),
                        series.break_ratio.unwrap_or(f64::NAN),
                        series.bars.len()
                    )
                }),
            ),
        };
        set(
            &table,
            &mut cells,
            "price_health",
            Cell::Str(price_health.to_string()),
        )?;
        set(
            &table,
            &mut cells,
            "price_blank_reason",
            Cell::opt_str(price_reason),
        )?;
        let (fund_health, fund_reason) = if periods.is_empty() {
            let why = if market == "KR" {
                if id.issuer_code.is_none() {
                    "OpenDART 고유번호 없음(우선주·리츠·스팩·외국기업 등) — 재무는 요청 시 심층 분석"
                } else {
                    "재무 수집 전(다중회사 주요계정·재무제표 캐시에 없음)"
                }
            } else if id.issuer_code.is_none() {
                "SEC CIK 없음 — 재무 없음"
            } else {
                "SEC companyfacts 수집 전 또는 정규화 가능한 기간 없음"
            };
            (health::EMPTY, Some(why.to_string()))
        } else {
            let partial = fundamentals_sources.contains(&"opendart_multi_account");
            (
                health::LIVE,
                partial.then(|| {
                    "일부 기간은 OpenDART 다중회사 주요계정 — 현금흐름·EPS·매출총이익·차입금 계정 없음".to_string()
                }),
            )
        };
        set(
            &table,
            &mut cells,
            "fundamentals_health",
            Cell::Str(fund_health.to_string()),
        )?;
        set(
            &table,
            &mut cells,
            "fundamentals_blank_reason",
            Cell::opt_str(fund_reason),
        )?;
        let val_health = if val.per.is_some() || val.pbr.is_some() {
            health::LIVE
        } else {
            health::EMPTY
        };
        let val_reason = if val.per.is_some() && val.pbr.is_some() {
            None
        } else {
            Some(
                [val.per_reason.clone(), val.pbr_reason.clone()]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · "),
            )
        };
        set(
            &table,
            &mut cells,
            "valuation_health",
            Cell::Str(val_health.to_string()),
        )?;
        set(
            &table,
            &mut cells,
            "valuation_blank_reason",
            Cell::opt_str(val_reason),
        )?;
        let (p_health, p_reason) = match &piotroski {
            Ok(_) => (health::LIVE, None),
            Err(code) => (health::EMPTY, Some((*code).to_string())),
        };
        set(
            &table,
            &mut cells,
            "piotroski_health",
            Cell::Str(p_health.to_string()),
        )?;
        set(
            &table,
            &mut cells,
            "piotroski_blank_reason",
            Cell::opt_str(p_reason),
        )?;

        // ── pit cutoff: every input of this row known ──
        let period_known = periods.iter().map(|r| r.ingested_at_ns).max().unwrap_or(0);
        let pit = [
            last.map_or(0, |b| b.available_ns),
            id.known_ns,
            period_known,
            as_of_start,
        ]
        .into_iter()
        .max()
        .unwrap_or(0);
        set(&table, &mut cells, "pit_cutoff_ns", Cell::I64(pit))?;

        // ── evaluation inputs (`metric_evaluations.summarize`) ──
        let pit_iso = Some(iso_utc(pit));
        let price_iso = last.map(|b| iso_utc(b.available_ns));
        let mut observations = Vec::with_capacity(METRICS.len());
        let mut histories: Vec<Vec<(String, f64)>> = vec![Vec::new(); METRICS.len()];
        // Python `_annual_periods`: ANNUAL, fiscal-year order, first of a year.
        let mut annual_unique: Vec<&PeriodRow> = Vec::new();
        for r in &annual {
            if !annual_unique.iter().any(|u| u.fiscal_year == r.fiscal_year) {
                annual_unique.push(r);
            }
        }
        for (k, spec) in METRICS.iter().enumerate() {
            let obs = match spec.key {
                "per" => match val.per {
                    Some(v) => Observation::value(v, price_iso.clone(), None),
                    None => Observation::missing(
                        val.per_reason.clone().unwrap_or_default(),
                        price_iso.clone(),
                        None,
                    ),
                },
                "pbr" => match val.pbr {
                    Some(v) => Observation::value(v, price_iso.clone(), None),
                    None => Observation::missing(
                        val.pbr_reason.clone().unwrap_or_default(),
                        price_iso.clone(),
                        None,
                    ),
                },
                "piotroski_f_score" => match &piotroski {
                    Err(_) => Observation::missing("분석 정본에 피오트로스키 없음", None, None),
                    Ok(score) if score.coverage != 9 => Observation::missing(
                        format!(
                            "9항목 중 {}항목만 관측 — 전 항목 관측 종목끼리만 비교",
                            score.coverage
                        ),
                        pit_iso.clone(),
                        Some(score.current_period.clone()),
                    ),
                    Ok(score) => Observation::value(
                        f64::from(score.f_score),
                        pit_iso.clone(),
                        Some(score.current_period.clone()),
                    ),
                },
                "drawdown_from_close_pct" => {
                    let value = if bars.is_empty() {
                        None
                    } else {
                        let c = close.unwrap_or(0.0);
                        let pc = series
                            .bars
                            .iter()
                            .zip(&series.dates)
                            .max_by(|a, b| (a.0.close, *a.1).cmp(&(b.0.close, *b.1)));
                        pc.map(|(b, _)| b.value(b.close))
                            .filter(|p| *p > 0.0)
                            .map(|p| (p - c) / p * 100.0)
                    };
                    match value {
                        Some(v) => Observation::value(v, pit_iso.clone(), None),
                        None => Observation::missing("분석 정본에 고점 대비 낙폭 없음", None, None),
                    }
                }
                "market_cap" => match market_cap {
                    Some(v) if v > 0.0 => Observation {
                        value: Some(v),
                        as_of: pit_iso.clone(),
                        unit: Some(currency.to_string()),
                        ..Observation::default()
                    },
                    _ => Observation::missing("기업 정보에 시가총액 없음", None, None),
                },
                "realized_vol_annual_pct" => match realized_vol {
                    Some(v) => Observation::value(v, price_iso.clone(), None),
                    None if bars.is_empty() => {
                        Observation::missing("분석 정본에 기술지표 없음", None, None)
                    }
                    None => Observation::missing(
                        vol_reason
                            .clone()
                            .unwrap_or_else(|| "기술지표에 값 없음".to_string()),
                        price_iso.clone(),
                        None,
                    ),
                },
                key => {
                    let Some((label, read)) = annual_metric(key) else {
                        return Err(invalid(format!("metric {key} has no reader")));
                    };
                    for r in &annual_unique {
                        if let Some(v) = read(r) {
                            histories[k].push((r.period.clone(), v));
                        }
                    }
                    match annual_unique.last() {
                        None => Observation::missing("연간 재무 기간 없음", None, None),
                        Some(latest) => match read(latest) {
                            Some(v) => {
                                Observation::value(v, pit_iso.clone(), Some(latest.period.clone()))
                            }
                            None => Observation::missing(
                                if key == "operating_margin_pct"
                                    && latest.flow_receipt.is_some()
                                    && !latest.same_flow_duration(&["revenue", "operating_profit"])
                                {
                                    format!(
                                        "최근 연간({}) 매출·영업이익의 기간 불일치 또는 기간 미확인 — 원 계정별 기간 확인 필요",
                                        latest.period
                                    )
                                } else {
                                    format!("최근 연간({})에 {label} 값 없음", latest.period)
                                },
                                pit_iso.clone(),
                                Some(latest.period.clone()),
                            ),
                        },
                    }
                }
            };
            observations.push(obs);
        }
        count(&format!("price_{price_health}"));
        count(&format!("fundamentals_{fund_health}"));
        count(&format!("valuation_{val_health}"));
        count(&format!("identity_{identity_health}"));
        rows.push(Row {
            peer: Peer {
                symbol: symbol.clone(),
                sector: id.sector.clone(),
                pit_cutoff: pit_iso,
                observations,
            },
            histories,
            sector: id.sector.clone(),
            market_cap,
            cells,
        });
    }

    // ── cross-section: sector market-cap rank ──
    let mut by_sector: HashMap<&str, Vec<(f64, usize)>> = HashMap::new();
    for (i, row) in rows.iter().enumerate() {
        if let (Some(sector), Some(cap)) = (row.sector.as_deref(), row.market_cap) {
            by_sector.entry(sector).or_default().push((cap, i));
        }
    }
    let mut ranks: Vec<(usize, i32, i32)> = Vec::new();
    for members in by_sector.values_mut() {
        members.sort_by(|a, b| b.0.total_cmp(&a.0));
        let n = i32::try_from(members.len()).unwrap_or(i32::MAX);
        for (rank, (_, i)) in members.iter().enumerate() {
            ranks.push((*i, i32::try_from(rank + 1).unwrap_or(i32::MAX), n));
        }
    }
    for (i, rank, n) in ranks {
        table.set(&mut rows[i].cells, "sector_cap_rank", Cell::I32(rank))?;
        table.set(&mut rows[i].cells, "sector_cap_peers", Cell::I32(n))?;
    }

    // ── verdicts ──
    let peers: Vec<Peer> = rows.iter().map(|r| r.peer.clone()).collect();
    let index = SectorIndex::new(&peers);
    let eval_table = Table::new(analysis_evaluations_schema_v1());
    let mut eval_rows: Vec<Vec<Cell>> = Vec::with_capacity(rows.len() * METRICS.len());
    for row in &rows {
        let evaluation = evaluate::evaluate(&row.peer, &row.histories, &peers, &index);
        eval_rows.extend(evaluation_cells(
            &eval_table,
            market,
            as_of,
            &row.peer.symbol,
            &evaluation,
        )?);
    }
    let universe_rows: Vec<Vec<Cell>> = rows.into_iter().map(|r| r.cells).collect();
    stats.insert("instruments".into(), universe_rows.len());
    stats.insert("evaluations".into(), eval_rows.len());
    Ok(Output {
        as_of_date: as_of,
        universe: table.batch(&universe_rows)?,
        evaluations: eval_table.batch(&eval_rows)?,
        stats,
    })
}

fn price_of(level: f64) -> Option<Price> {
    // Index levels are stored with at most 4 decimals; carried at scale 4.
    let raw = (level * 10_000.0).round();
    (raw.is_finite() && raw > 0.0)
        .then(|| Price::new(raw as i64, 4).ok())
        .flatten()
}

fn evaluation_cells(
    table: &Table,
    market: &str,
    as_of: i32,
    symbol: &str,
    evaluation: &Evaluation,
) -> Result<Vec<Vec<Cell>>> {
    let mut out = Vec::with_capacity(evaluation.metrics.len());
    for (order, m) in evaluation.metrics.iter().enumerate() {
        let mut c = table.row();
        let s = |v: &str| Cell::Str(v.to_string());
        table.set(&mut c, "instrument_id", s(symbol))?;
        table.set(&mut c, "market", s(market))?;
        table.set(&mut c, "as_of_date", Cell::Date(as_of))?;
        table.set(&mut c, "rule_version", s(evaluate::RULE_VERSION))?;
        table.set(
            &mut c,
            "evaluation_as_of",
            Cell::opt_str(evaluation.as_of.clone()),
        )?;
        table.set(
            &mut c,
            "universe_count",
            Cell::I32(i32::try_from(evaluation.universe_count).unwrap_or(i32::MAX)),
        )?;
        table.set(
            &mut c,
            "metric_order",
            Cell::I32(i32::try_from(order).unwrap_or(0)),
        )?;
        table.set(&mut c, "metric", s(m.metric))?;
        table.set(&mut c, "unit", Cell::opt_str(m.unit.clone()))?;
        table.set(&mut c, "direction", s(m.direction.code()))?;
        table.set(&mut c, "value", Cell::opt_f64(m.value))?;
        table.set(&mut c, "period", Cell::opt_str(m.period.clone()))?;
        table.set(&mut c, "value_as_of", Cell::opt_str(m.as_of.clone()))?;
        table.set(&mut c, "status", s(m.status))?;
        table.set(
            &mut c,
            "blank_reason",
            Cell::opt_str(m.blank_reason.clone()),
        )?;
        let sec = &m.sector;
        table.set(&mut c, "sector_status", s(sec.status))?;
        table.set(&mut c, "sector_group", Cell::opt_str(sec.group.clone()))?;
        table.set(
            &mut c,
            "sector_sample",
            Cell::opt_i32(sec.sample.and_then(|v| i32::try_from(v).ok())),
        )?;
        table.set(
            &mut c,
            "sector_min_sample",
            Cell::I32(i32::try_from(evaluate::MIN_SECTOR_SAMPLE).unwrap_or(0)),
        )?;
        table.set(&mut c, "sector_percentile", Cell::opt_f64(sec.percentile))?;
        table.set(
            &mut c,
            "sector_rank_high",
            Cell::opt_i32(sec.rank_high.and_then(|v| i32::try_from(v).ok())),
        )?;
        table.set(&mut c, "sector_median", Cell::opt_f64(sec.median))?;
        table.set(&mut c, "sector_position", Cell::opt_str(sec.position))?;
        table.set(&mut c, "sector_verdict", Cell::opt_str(sec.verdict))?;
        table.set(
            &mut c,
            "sector_peer_as_of_min",
            Cell::opt_str(sec.peer_as_of_min.clone()),
        )?;
        table.set(
            &mut c,
            "sector_peer_as_of_max",
            Cell::opt_str(sec.peer_as_of_max.clone()),
        )?;
        table.set(
            &mut c,
            "sector_blank_reason",
            Cell::opt_str(sec.blank_reason.clone()),
        )?;
        let own = &m.self_history;
        table.set(&mut c, "self_status", s(own.status))?;
        table.set(
            &mut c,
            "self_sample",
            Cell::opt_i32(own.sample.and_then(|v| i32::try_from(v).ok())),
        )?;
        table.set(
            &mut c,
            "self_min_sample",
            Cell::I32(i32::try_from(evaluate::MIN_SELF_SAMPLE).unwrap_or(0)),
        )?;
        table.set(&mut c, "self_periods", Cell::StrList(own.periods.clone()))?;
        table.set(
            &mut c,
            "self_values",
            Cell::F64List(own.values.iter().map(|v| Some(*v)).collect()),
        )?;
        table.set(&mut c, "self_percentile", Cell::opt_f64(own.percentile))?;
        table.set(&mut c, "self_position", Cell::opt_str(own.position))?;
        table.set(&mut c, "self_verdict", Cell::opt_str(own.verdict))?;
        table.set(
            &mut c,
            "self_blank_reason",
            Cell::opt_str(own.blank_reason.clone()),
        )?;
        out.push(c);
    }
    Ok(out)
}

// ── reading the inputs ──────────────────────────────────────────────────────

/// Committed reference rows of `market` for the as-of months `months` (`YYYY-MM`).
pub fn read_references(root: &Path, market: &str, months: &[String]) -> Result<Vec<ReferenceRow>> {
    let mut out = Vec::new();
    for month in months {
        let partition = format!("market={market}/period={month}");
        if let Some((_, batches)) = read_committed(root, INSTRUMENT_REFERENCE_DATASET, &partition)?
        {
            for batch in &batches {
                out.extend(reference_rows(batch)?);
            }
        }
    }
    Ok(out)
}

/// Committed financial periods of `market`.
pub fn read_periods(root: &Path, market: &str) -> Result<Vec<PeriodRow>> {
    let mut out = Vec::new();
    if let Some((_, batches)) = read_committed(
        root,
        FUNDAMENTAL_PERIODS_DATASET,
        &periods_partition(market),
    )? {
        for batch in &batches {
            out.extend(period_rows(batch)?);
        }
    }
    Ok(out)
}

/// `YYYY-MM` of the reference partitions a run reads: from the month before the session
/// analysed through the run's own month (sources refresh at least monthly; an older as-of is
/// stale anyway, and a run after a month turn still sees the masters refreshed that day).
pub fn reference_months(as_of: i32, known_day: i32) -> Vec<String> {
    let mut months: Vec<String> = Vec::new();
    let mut day = as_of - 31;
    while day <= known_day {
        let label = month_label(day);
        if !months.contains(&label) {
            months.push(label);
        }
        day += 1;
    }
    months
}

/// Closes of lake instrument `id` by session date.
pub fn lake_closes(bars: &BarsLoad, tz: chrono_tz::Tz, id: &str) -> BTreeMap<i32, f64> {
    bars.series
        .get(id)
        .map(|series| {
            series
                .iter()
                .filter_map(|b| session_date(tz, b.ts_ns).map(|d| (date32(d), b.value(b.close))))
                .collect()
        })
        .unwrap_or_default()
}

// ── committing ──────────────────────────────────────────────────────────────

/// Digest of a batch's values minus `skip` columns — equal digests are the same analysis.
pub fn content_digest(batch: &RecordBatch, skip: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for (i, field) in batch.schema().fields().iter().enumerate() {
        if skip.contains(&field.name().as_str()) {
            continue;
        }
        hasher.update(field.name().as_bytes());
        let data = batch.column(i).to_data();
        for buffer in data.buffers() {
            hasher.update(buffer.as_slice());
        }
        if let Some(nulls) = data.nulls() {
            hasher.update(nulls.buffer().as_slice());
        }
        for child in data.child_data() {
            for buffer in child.buffers() {
                hasher.update(buffer.as_slice());
            }
        }
    }
    format!("content:{}", &hex::encode(hasher.finalize())[..24])
}

/// What was committed.
#[derive(Clone, Debug)]
pub struct CommitReport {
    /// Dataset.
    pub dataset: &'static str,
    /// Partition.
    pub partition: String,
    /// New generation, or the current one when the content was unchanged.
    pub generation: u64,
    /// A new generation was written.
    pub written: bool,
}

pub(crate) fn commit_one(
    root: &Path,
    dataset: &'static str,
    schema_version: &str,
    partition: &str,
    batch: RecordBatch,
    key_columns: &[&str],
    extra_revisions: &[String],
) -> Result<CommitReport> {
    let digest = content_digest(&batch, &["computed_at_ns"]);
    let dir = layout::partition_dir(root, dataset, partition)?;
    let current = layout::read_current(&dir)?;
    if let Some(generation) = current {
        let manifest = stock_lake::reader::read_manifest_at(root, dataset, partition, generation)?;
        if manifest.source_revisions().contains(&digest) {
            return Ok(CommitReport {
                dataset,
                partition: partition.to_string(),
                generation,
                written: false,
            });
        }
    }
    let mut revisions = vec!["id-scheme:raw".to_string(), digest];
    revisions.extend(extra_revisions.iter().cloned());
    let manifest = commit_partition(&CommitRequest {
        root,
        dataset,
        partition,
        batches: &[batch],
        schema_version,
        key_columns,
        expected_prev: current.unwrap_or(0),
        writer_id: WRITER_ID,
        source_revisions: &revisions,
        heartbeat_rows: Some(512),
    })?;
    Ok(CommitReport {
        dataset,
        partition: partition.to_string(),
        generation: manifest.generation(),
        written: true,
    })
}

/// Commits one run's outputs to `market=<M>/date=<as-of>` of both datasets. A re-run whose
/// content is unchanged (clock aside) writes nothing.
pub fn commit_outputs(
    root: &Path,
    market: &str,
    output: Output,
    inputs_revisions: &[String],
) -> Result<Vec<CommitReport>> {
    let partition = format!("market={market}/date={}", date_label(output.as_of_date));
    Ok(vec![
        commit_one(
            root,
            ANALYSIS_UNIVERSE_DATASET,
            ANALYSIS_UNIVERSE_V4,
            &partition,
            output.universe,
            &["instrument_id", "as_of_date"],
            inputs_revisions,
        )?,
        commit_one(
            root,
            ANALYSIS_EVALUATIONS_DATASET,
            ANALYSIS_EVALUATIONS_V1,
            &partition,
            output.evaluations,
            &["instrument_id", "as_of_date", "metric"],
            inputs_revisions,
        )?,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The KR context lanes: the KOSPI benchmark and the KOSDAQ composite (a KOSDAQ name's beta
    /// benchmark, never an analysed instrument); the US one: SPY.
    #[test]
    fn the_board_benchmarks_are_context_lanes() {
        let bars = BarsLoad::default();
        let kr = context_lanes("KR", &bars);
        assert!(kr.contains("KOSPI") && kr.contains(KR_KOSDAQ_LANE));
        let us = context_lanes("US", &bars);
        assert!(us.contains("SPY") && !us.contains(KR_KOSDAQ_LANE));
    }
}
