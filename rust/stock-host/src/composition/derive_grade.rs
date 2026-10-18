//! The daily screen behind the `STRATEGY.md` §3-3 candidate grade of an S04
//! candidate (`stock_strategy::candidate_grade`), as the runner reads it at a
//! decision instant from its [`BarStore`] — completed `D1` bars only, each
//! knowable at the instant (`available_at_ns ≤ now`).
//!
//! Not a published capability: no package requires it and no route carries
//! it. The runner reads it in two places — the §5-2 starter's grade and source
//! (`runner.rs` `starter_drafts`) and the display valuation's
//! `SCENARIO` document (`candidate_grade`, read by the desk's 발굴 후보 card).
//! Both ask the same function at their own instant.
//!
//! # The series (price basis)
//!
//! The lake's `D1` is exchange price beside migrated adjusted history; the
//! legacy screened **adjusted** history. Every series here is the
//! instrument's lane on its price basis as of the decision instant
//! (`derive_basis.rs`, DAT-13): the back-adjusted view of the lane with the
//! corporate-action factors knowable at that instant, and of it the **last
//! continuous segment** — cut where the view still cuts: a break no knowable
//! factor explains (the MEA-16 rule: KR outside the ±30 % limit, US below 0.56 /
//! above 1.79), an action without a factor, a bar of unknown basis, or a
//! calendar gap over 20 days. A split whose factor is knowable is one series
//! across its ex-date; one whose factor is not (or not yet) never enters a
//! window — an instrument split inside the window has a shorter history and is
//! judged on what it has (or not at all). While the ledger has no row (no
//! `corporate_actions` dataset) every view is the stored lane bit for bit and
//! its cuts are the MEA-16 cuts exactly.
//!
//! # Per instrument ([`ScreenFacts`])
//!
//! | fact | from | legacy |
//! |---|---|---|
//! | the history | the last segment, bars within [`ENGINE_HISTORY_DAYS`] calendar days of the as-of bar | `completed_daily_history` (`history_lookback_days = max(450, …)`, adjusted) |
//! | `scan` | the last [`SCAN_WINDOW`] bars: ATR(14), volume over the mean of the 20 before, the prior bar | `krx_bar_provider._build_bar` (`universe_window = 25`) |
//! | `trend_template` · `trend_state` | `stock_data::screen` | `trend_template.py` · `trend_state.py` |
//! | `engines` | `stock_data::screen::engines` once the history holds [`ENGINE_MIN_BARS`] | the daily specialists + `_tag_confluence_cohorts` |
//! | `rs` · `residual` · `dynamic` | the market's cross-section below | `KrxRsRatingProvider` · `KrxFactorMomentumProvider` / `UsFactorMomentumProvider` |
//! | `sector` | the market's sector cross-section below | `build_sector_rs_provider` + `sector_rs_vote` / `_build_sector_rs_pctiles` |
//! | `context` | the as-of traded value and the KR value master's market cap; KR floors 50억 / 2조 | `_screener_context` |
//! | `reference` | the sector and cap snapshots read (`derive_reference.rs`) | — |
//!
//! # The history it needs ([`daily_depth`])
//!
//! The longest window is the factor history: every bar within 620 / 700
//! calendar days (KR / US). The runner keeps that many `D1` bars per lane when
//! S04 is active (`runner.rs` boot) — at most the weekdays of the window,
//! 445 / 501 — so the residual momentum (`lookback 252 + skip 21 + beta 126 +
//! 2 = 401` sessions after date alignment), its `COUNTER_TREND_LEADER`
//! partition and the engines' 450-day history read what the legacy read. The
//! store holds only what the daily backfill reached
//! (`daily_history.from`): a shorter history leaves those maps unbuilt
//! (`NoMap`, undecided), never a shorter window.
//!
//! # The cross-section (KR and US)
//!
//! The members are the runner's universe of the market (benchmarks left out)
//! whose latest knowable `D1` bar is the as-of session. The liquid pool is
//! [`TOP_N`] of them:
//!
//! * **KR** (`KrxRsRatingProvider._select_top_n_liquid` over
//!   `filter_universe_rows`): market cap ≥ 1,000억 (`KR_MIN_MARKET_CAP_KRW`, the
//!   KIS value master snapshot — a member the snapshot does not list has none)
//!   and as-of traded value ≥ 50억 (`KR_MIN_TURNOVER_KRW`), ranked by traded
//!   value. The traded value is the official one — the bar's own, else the
//!   one observed beside it and knowable at the instant (`daily_values.rs`,
//!   the KRX board's `ACC_TRDVAL`) — and `close × volume` only where neither
//!   states it (`resolve_turnover_krw`'s proxy); the screeners' KR turnover
//!   floor reads the same value. Without a knowable value
//!   master snapshot there is no pool — every map is `NoMap`.
//! * **US** (`UsFactorMomentumProvider` over `us_scan`'s liquidity panel — the
//!   legacy's only US cross-section): last close ≥ $1 and the 20-session mean of
//!   `close × volume` ≥ $10M (`check_us_liquidity`), ranked by that mean.
//!
//! Over the pool: the RS rating (`rs_ratings`, closes of the last segment
//! within [`RS_HISTORY_DAYS`]), residual momentum with its down-day partition
//! (`COUNTER_TREND_LEADER`) date-aligned to the market's benchmark, and dynamic
//! momentum (closes within 620 / 700 calendar days, KR / US).
//!
//! # The sector cross-section (`plan/DAT.md` DAT-2)
//!
//! Each member is matched to its sector in the membership snapshot, then
//! `compute_sector_rs_map` aggregates the sectors (cap-weighted
//! [`SECTOR_RS_HORIZON`]-session returns, minus the market's, ranked; sectors
//! under three members dropped), members in id order:
//!
//! * **KR** (`build_sector_rs_provider`): every member the KIS sector snapshot
//!   classifies, its return over the window on the market's calendar — a close
//!   on the as-of session and on the session 21 before it, one continuous
//!   segment of its price basis between (the legacy cache dropped a
//!   mixed-basis series) — weighted by the KRX daily market cap of the as-of
//!   session, else the value master's.
//! * **US** (`us_scan` + `build_us_sector_members`): the members passing the
//!   liquidity panel above, their own 21-bar return, the sector and cap of
//!   [`US_SECTOR_SOURCE`] / [`US_CAP_SOURCE`] (the NASDAQ screener's until the
//!   T4.12 switch).
//!
//! Without a knowable membership snapshot, or without any cap snapshot, the
//! map is not built (`SectorReading::NoMap`, undecided). Recomputed with the
//! other maps when the as-of session, the member count, any member lane's
//! generation, the knowable reference rows or the price basis change, at most
//! once per instant and market.
//!
//! [`GradeBook::sector_snapshot`] reads that section for the runner's display
//! facts (`runtime.sqlite` generation 17, `runner_facts.rs`): the one a grade
//! of the basis session reads — through the same key, memo and cache, and the
//! instant the book computed it — never a second computation that could
//! differ.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use chrono::{DateTime, Duration, NaiveDate};
use stock_data::bar::{Bar, to_f64};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::factor::{
    DatedCloses, DynamicMomentumParams, ResidualMomentumParams, SymbolCloses,
    compute_dynamic_momentum_map, compute_residual_momentum_map, date_align,
};
use stock_data::screen::confluence::ScanBar;
use stock_data::screen::engines::{DailyEngines, EngineMarket, EngineRun, run_engines};
use stock_data::screen::pyf::{avg_volume, ohlcv_of, py_sum, wilder_atr};
use stock_data::screen::rs_rating::{RsMapMiss, RsRating, TOP_N, liquid_pool, rs_ratings};
use stock_data::screen::screeners::{
    KR_LIMIT_UP_MCAP_CAP, KR_THEME_TURNOVER_FLOOR, ScreenContext, TagState,
};
use stock_data::screen::trend_state::{self, TrendState, trend_state};
use stock_data::screen::trend_template::{self, trend_template};
use stock_data::sector_rs::SectorRsSignal;
use stock_data::sector_rs::{SectorMemberReturn, SectorRsLookup, SectorRsParams};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_strategy::candidate_grade::{
    ENGINE_TAGS, EngineScreen, FactorReading, ReferenceReading, RsReading, ScreenFacts,
    SectorReading, ZoneReading, sector_reading_of,
};
use stock_strategy::runner_facts::{SectionBasis, WHY_SECTOR_BELOW_FLOOR};

use super::bars::BarStore;
use super::daily_values::{DailyValueBook, filled};
use super::derive_basis::{BasisSeries, PriceBasisBook};
use super::derive_reference::{ReferenceBook, ReferenceSource, US_CAP_SOURCE, US_SECTOR_SOURCE};

/// `history_lookback_days` of the legacy daily history (`live_providers.py`).
pub const ENGINE_HISTORY_DAYS: i64 = 450;
/// `KrxRsRatingProvider.history_calendar_days`.
pub const RS_HISTORY_DAYS: i64 = 400;
/// `KrxFactorMomentumProvider.history_calendar_days`.
pub const FACTOR_HISTORY_DAYS_KR: i64 = 620;
/// `UsScanConfig.factor_history_calendar_days`.
pub const FACTOR_HISTORY_DAYS_US: i64 = 700;
/// `KrxBarProvider.universe_window`.
pub const SCAN_WINDOW: usize = 25;
/// The longest `min_bars` among the engines (VCP · 52-week pullback · tail
/// reversion: 253): below it the engine layer is not judged at all.
pub const ENGINE_MIN_BARS: usize = 253;
/// `KR_MIN_TURNOVER_KRW` (the RS pool's traded-value floor).
pub const KR_MIN_TURNOVER_KRW: f64 = 5e9;
/// `UsScanConfig.min_adv_usd`.
pub const US_MIN_ADV_USD: f64 = 10e6;
/// `UsScanConfig.min_price_usd`.
pub const US_MIN_PRICE_USD: f64 = 1.0;
/// `KR_MIN_MARKET_CAP_KRW` (`krx_universe.py`, the RS / factor pool's
/// market-cap floor).
pub const KR_MIN_MARKET_CAP_KRW: f64 = 100_000_000_000.0;
/// `SECTOR_RS_HORIZON_SESSIONS_DEFAULT` / `UsScanConfig.sector_rs_horizon_days`.
pub const SECTOR_RS_HORIZON: usize = 21;
/// How far back a member's recent bars are read for the liquidity panel and
/// the sector window, in calendar days (21 sessions and 20 bars fit with a
/// month of holidays to spare).
const RECENT_DAYS: i64 = 90;

const DAY_NS: i64 = 86_400_000_000_000;

/// The most weekdays any `dates` consecutive calendar dates hold.
const fn weekdays_within(dates: i64) -> usize {
    let rest = dates % 7;
    (dates / 7 * 5 + if rest > 5 { 5 } else { rest }) as usize
}

/// Sessions the residual momentum needs after date alignment with the
/// benchmark (`compute_residual_momentum_value`: lookback 252 + skip 21 +
/// beta window 126 + 2).
pub const RESIDUAL_MIN_SESSIONS: usize = 252 + 21 + 126 + 2;

/// The factor history of `market`, calendar days (the grade's longest window).
pub const fn factor_history_days(market: MarketId) -> i64 {
    if matches!(market, MarketId::Kr) {
        FACTOR_HISTORY_DAYS_KR
    } else {
        FACTOR_HISTORY_DAYS_US
    }
}

/// The completed `D1` bars the grade of `market` reads at most (module doc,
/// "The history it needs"): every bar within the factor history's calendar
/// window — its `days + 1` dates hold at most this many sessions. KR 445, US
/// 501. Covers the engines' [`ENGINE_HISTORY_DAYS`] and the RS
/// [`RS_HISTORY_DAYS`], both shorter.
pub const fn daily_depth(market: MarketId) -> usize {
    weekdays_within(factor_history_days(market) + 1)
}

/// Whether `market` runs the RS and screener layers: both markets (대표님
/// 2026-09-26 "US 동일 깊이"; the legacy US had neither).
pub const fn has_screener_layer(market: MarketId) -> bool {
    matches!(market, MarketId::Kr | MarketId::Us)
}

fn is_kr(market: MarketId) -> bool {
    matches!(market, MarketId::Kr)
}

/// What the engines gate on per market (`stock_data::screen::engines`).
fn engine_market(market: MarketId) -> EngineMarket {
    if is_kr(market) {
        EngineMarket::KR
    } else {
        EngineMarket::UNSTATED
    }
}

/// The knowable completed daily lane of `instrument` at `now_ns`.
fn knowable(bars: &BarStore, instrument: &str, now_ns: i64) -> Vec<Bar> {
    bars.completed(instrument, Timeframe::D1)
        .filter(|bar| bar.provenance.available_at_ns <= now_ns)
        .map(|bar| *bar.bar)
        .collect()
}

/// The bars of `series` within `days` calendar days of its last bar.
fn within_days(series: &[Bar], days: i64) -> &[Bar] {
    let Some(last) = series.last() else {
        return series;
    };
    let start = last.ts_ns().saturating_sub(days.saturating_mul(DAY_NS));
    let first = series.partition_point(|bar| bar.ts_ns() < start);
    &series[first..]
}

fn day_of(ts_ns: i64) -> NaiveDate {
    DateTime::from_timestamp_nanos(ts_ns).date_naive()
}

/// `bar` (of `instrument`, completed) with the official traded value the
/// book holds of its session knowable at `now_ns`, on KR when the bar is of a
/// trade and states none (`daily_values.rs` [`filled`]); else the bar as it
/// is — and every US bar: the US cross-section reads `close × volume`
/// (`check_us_liquidity`).
fn officially_valued(
    values: &DailyValueBook,
    market: MarketId,
    instrument: &str,
    bar: &Bar,
    now_ns: i64,
) -> Bar {
    if !is_kr(market) {
        return *bar;
    }
    let session = local_datetime(bar.ts_ns(), market_tz(market)).date_naive();
    values
        .value(market, instrument, session, now_ns)
        .and_then(|value| filled(bar, &value))
        .unwrap_or(*bar)
}

/// The as-of traded value of `bar` in money units: the turnover, else
/// `close × volume` (`resolve_turnover_krw`). A KR bar is read through
/// [`officially_valued`] first, so the proxy stands only where neither the
/// bar nor the book states the official value.
fn traded_value(bar: &Bar) -> f64 {
    match bar.turnover() {
        Some(t) => t as f64 / stock_data::bar::scale_factor(bar.price_scale()),
        None => to_f64(bar.close()) * bar.volume() as f64,
    }
}

/// The scan bar of `series` (module doc).
fn scan_bar(series: &[Bar]) -> Option<ScanBar> {
    if series.len() < SCAN_WINDOW {
        return None;
    }
    let window = ohlcv_of(&series[series.len() - SCAN_WINDOW..]);
    let atr = wilder_atr(&window, 14)?;
    let avg = avg_volume(&window[..SCAN_WINDOW - 1], 20)?;
    let (last, prior) = (window[SCAN_WINDOW - 1], window[SCAN_WINDOW - 2]);
    Some(ScanBar {
        open: last.open,
        high: last.high,
        low: last.low,
        close: last.close,
        prior_high: prior.high,
        prior_low: prior.low,
        prior_close: prior.close,
        atr,
        rvol: last.volume / avg,
    })
}

/// The engine layer's summary for the grade.
fn engine_screen(engines: &DailyEngines, scan: &ScanBar, market: MarketId) -> EngineScreen {
    let mut present = Vec::new();
    let mut undecided = Vec::new();
    for tag in ENGINE_TAGS {
        // No KRX limit: the limit-up distance is not judged, its tags are
        // undecided rather than absent.
        let state = if tag.starts_with("LIMIT_UP_") && !engine_market(market).krx_limits {
            TagState::Unknown
        } else {
            engines.tag_state(tag)
        };
        match state {
            TagState::Present => present.push(tag.to_owned()),
            TagState::Unknown => undecided.push(tag.to_owned()),
            TagState::Absent => {}
        }
    }
    let (support, resistance) = engines.confluence(scan.close, scan.atr);
    let zone = |r: Result<_, ()>| match r {
        Ok(zone) => ZoneReading::Decided { zone },
        Err(()) => ZoneReading::Undecided,
    };
    EngineScreen {
        present,
        undecided,
        voted: engines
            .engines
            .iter()
            .filter(|e| {
                e.worlds
                    .iter()
                    .any(|w| matches!(w, EngineRun::Voted { .. }))
            })
            .map(|e| e.engine)
            .collect(),
        support_zone: zone(support),
        resistance_zone: zone(resistance),
    }
}

fn context(market: MarketId, last: &Bar, market_cap: Option<f64>) -> ScreenContext {
    if is_kr(market) {
        ScreenContext {
            turnover: Some(traded_value(last)),
            turnover_floor: Some(KR_THEME_TURNOVER_FLOOR),
            market_cap,
            market_cap_cap: Some(KR_LIMIT_UP_MCAP_CAP),
        }
    } else {
        // The US money floors are 대표님's to state (KRW thresholds have no
        // USD value yet): undecided, whatever the cap.
        ScreenContext {
            turnover: Some(traded_value(last)),
            turnover_floor: None,
            market_cap,
            market_cap_cap: None,
        }
    }
}

/// The sources of `market`'s membership and cap snapshots (US: the T4.12
/// switch's [`US_SECTOR_SOURCE`] / [`US_CAP_SOURCE`]).
const fn membership_source(market: MarketId) -> ReferenceSource {
    if matches!(market, MarketId::Kr) {
        ReferenceSource::KisSectorMaster
    } else {
        US_SECTOR_SOURCE
    }
}

const fn cap_source(market: MarketId) -> ReferenceSource {
    if matches!(market, MarketId::Kr) {
        ReferenceSource::KisValueMaster
    } else {
        US_CAP_SOURCE
    }
}

/// `instrument`'s sector at `now_ns` in the membership snapshot the sector
/// cross-section reads (module doc, "The sector cross-section"): what the
/// §3-3 sector axis matches it to — the planner's concentration bucket too
/// (`runner.rs`). `None` when the snapshot does not classify it or none is
/// knowable.
pub fn sector_of(
    refs: &ReferenceBook,
    market: MarketId,
    instrument: &str,
    now_ns: i64,
) -> Option<String> {
    reference_reading(refs, market, instrument, now_ns).sector
}

/// The KR listing board of `instrument` as of `now_ns` (SB-56): the KIS sector master's
/// `board` on the snapshot the sector is read from; `None` outside KR or when not stated.
pub fn board_of(
    refs: &ReferenceBook,
    market: MarketId,
    instrument: &str,
    now_ns: i64,
) -> Option<String> {
    if market != MarketId::Kr {
        return None;
    }
    let source = membership_source(market);
    let day = refs.snapshot(source, now_ns)?;
    refs.on(source, instrument, day, now_ns)?
        .board
        .as_deref()
        .map(str::to_owned)
}

/// `instrument`'s sector code at `now_ns` in the same membership snapshot as [`sector_of`] — KR
/// the KIS 업종 index code its sector label names (`stock_features::sector_context`); `None` when
/// the row states none (every US row: the NASDAQ screener has no code).
pub fn sector_code_of(
    refs: &ReferenceBook,
    market: MarketId,
    instrument: &str,
    now_ns: i64,
) -> Option<String> {
    let source = membership_source(market);
    let day = refs.snapshot(source, now_ns)?;
    let fact = refs.on(source, instrument, day, now_ns)?;
    // A row without a sector label is unclassified (KIS `0000`): no code either.
    fact.sector.as_ref()?;
    fact.sector_code.as_deref().map(str::to_owned)
}

/// `instrument`'s market cap at `now_ns` (the same reference source the grade reads); `None`
/// when no row states one.
pub fn market_cap_of(
    refs: &ReferenceBook,
    market: MarketId,
    instrument: &str,
    now_ns: i64,
) -> Option<f64> {
    reference_reading(refs, market, instrument, now_ns).market_cap
}

/// Why the screen's blank facts are blank ([`ScreenFacts::blank_reasons`]): each history fact
/// `(key, blank, need)` the screen's `have` sessions could not fill — short of what it needs, or
/// its kernel refused the window — and the market cap the reference read did not state (no
/// snapshot knowable at the instant, or one that does not list the instrument).
fn blank_reasons(
    have: usize,
    history: [(&'static str, bool, usize); 3],
    reference: &ReferenceReading,
) -> BTreeMap<&'static str, String> {
    let mut reasons = BTreeMap::new();
    for (key, blank, need) in history {
        if blank {
            reasons.insert(
                key,
                if have < need {
                    format!("SCAN_SCREEN_HISTORY_SHORT{{have={have},need={need}}}")
                } else {
                    "SCAN_SCREEN_WINDOW_UNREADABLE".to_owned()
                },
            );
        }
    }
    if reference.market_cap.is_none() {
        reasons.insert(
            "market_cap_blank_reason",
            match reference.market_cap_as_of {
                None => "SCAN_MARKET_CAP_SNAPSHOT_MISSING".to_owned(),
                Some(as_of) => format!("SCAN_MARKET_CAP_NOT_LISTED{{as_of={as_of}}}"),
            },
        );
    }
    reasons
}

/// `instrument`'s membership and cap readings at `now_ns`.
fn reference_reading(
    refs: &ReferenceBook,
    market: MarketId,
    instrument: &str,
    now_ns: i64,
) -> ReferenceReading {
    let read = |source: ReferenceSource| {
        let as_of = refs.snapshot(source, now_ns);
        let fact = as_of.and_then(|day| refs.on(source, instrument, day, now_ns));
        (as_of, fact)
    };
    let (sector_as_of, sector) = read(membership_source(market));
    let (market_cap_as_of, cap) = read(cap_source(market));
    ReferenceReading {
        sector: sector.and_then(|fact| fact.sector.as_deref().map(str::to_owned)),
        sector_as_of,
        market_cap: cap.and_then(|fact| fact.market_cap),
        market_cap_as_of,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CrossKey {
    as_of: i64,
    members: usize,
    generations: u64,
    benchmark: u64,
    /// [`ReferenceBook::stamp`] of the market.
    reference: u64,
    /// [`PriceBasisBook::stamp`] of the market at the instant.
    basis: u64,
    /// [`DailyValueBook::stamp`] of a KR market at the instant (the pool's
    /// traded value reads it); 0 on US.
    values: u64,
}

/// The sector cross-section of one market and session.
#[derive(Clone, Debug)]
struct Sectors {
    lookup: SectorRsLookup,
    members: usize,
    /// Why a member of the universe is not in it.
    left_out: BTreeMap<String, &'static str>,
    /// The members it ranked from, as it read them (the display facts'
    /// member rows, [`GradeBook::sector_snapshot`]).
    rows: Vec<SectorMemberReturn>,
}

#[derive(Clone, Debug)]
struct Cross {
    key: CrossKey,
    pool: usize,
    ratings: Result<BTreeMap<String, RsRating>, RsMapMiss>,
    residual: Result<BTreeMap<String, FactorReading>, &'static str>,
    dynamic: Result<BTreeMap<String, FactorReading>, &'static str>,
    /// Pool members whose RS / factor window holds a price break (module
    /// doc): unrated there is undecided, not "no rating".
    rs_cut: BTreeSet<String>,
    factor_cut: BTreeSet<String>,
    sectors: Result<Sectors, &'static str>,
    /// The instant the book computed this cross-section.
    computed_at_ns: i64,
    /// Instruments of the market's universe then.
    universe: usize,
}

/// The sector cross-section the §3-3 grade reads for one market and basis
/// session, as the grade book holds it ([`GradeBook::sector_snapshot`]).
#[derive(Clone, Debug)]
pub struct SectorSnapshot {
    /// How the basis session was named: the benchmark's latest bar, or the
    /// latest section the book held.
    pub basis: SectionBasis,
    /// The basis session: the timestamp of its completed `D1` bar — the
    /// section's own session either way, never the instant it is read at.
    pub as_of_ns: i64,
    /// When the book computed the section — the computation, not the read.
    pub computed_at_ns: i64,
    /// Instruments of the market's universe then (benchmarks left out).
    pub universe: usize,
    /// Of them, those whose latest knowable `D1` bar was the basis session.
    pub with_bar: usize,
    /// The section, or why it could not be built.
    pub sectors: Result<SectorSnapshotRows, &'static str>,
}

/// A built section: its ranked rows, the members it ranked from and the
/// instruments it left out with why.
#[derive(Clone, Debug)]
pub struct SectorSnapshotRows {
    /// Every ranked sector, rank ascending.
    pub signals: Vec<SectorRsSignal>,
    /// The members, as the section read them.
    pub members: Vec<SectorMemberReturn>,
    /// The instruments with the session's bar it left out.
    pub left_out: BTreeMap<String, &'static str>,
}

fn snapshot_of(cross: &Cross, basis: SectionBasis) -> SectorSnapshot {
    SectorSnapshot {
        basis,
        as_of_ns: cross.key.as_of,
        computed_at_ns: cross.computed_at_ns,
        universe: cross.universe,
        with_bar: cross.key.members,
        sectors: match &cross.sectors {
            Ok(sectors) => Ok(SectorSnapshotRows {
                signals: sectors.lookup.sector_signals().to_vec(),
                members: sectors.rows.clone(),
                left_out: sectors.left_out.clone(),
            }),
            Err(why) => Err(*why),
        },
    }
}

const WHY_CUT: &str = "가격 단절(분할 추정 — DAT-13 수정계수 없음)로 횡단면 창 이력이 잘림";
const WHY_NO_CAP_SNAPSHOT: &str =
    "시총 스냅샷(KIS 밸류 마스터) 없음 — 유동성 풀 시총 1,000억 하한 판정 불가";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ScreenKey {
    as_of: i64,
    generation: u64,
    cross: Option<CrossKey>,
    /// [`PriceBasisBook::stamp`] of the market at the instant.
    basis: u64,
    /// [`DailyValueBook::stamp`] of a KR market at the instant (the
    /// context's traded value reads it); 0 on US.
    values: u64,
}

/// The runner's screens and cross-sections (module doc). A cache: every
/// answer is a function of the bar store and the reference rows at the
/// instant asked.
#[derive(Debug, Default)]
pub struct GradeBook {
    screens: BTreeMap<String, (ScreenKey, ScreenFacts)>,
    /// `(market, as-of)` → the cross-section.
    cross: BTreeMap<(&'static str, i64), Cross>,
    /// `(market, as-of)` → the key last measured, and the instant it was.
    memo: BTreeMap<(&'static str, i64), (i64, CrossKey)>,
    /// Sector membership and market caps (`derive_reference.rs`); empty =
    /// none knowable.
    references: ReferenceBook,
    /// The corporate-action price basis (`derive_basis.rs`); empty = no
    /// ledger, every lane its stored series.
    basis: PriceBasisBook,
    /// The official traded values beside the bars that carry none
    /// (`daily_values.rs`); empty = every bar as it is.
    values: DailyValueBook,
}

/// A member's recent knowable bars, oldest first: every one within
/// [`RECENT_DAYS`] of the as-of session, and never fewer than the last
/// [`SECTOR_RS_HORIZON`] + 1 (the liquidity panel's 20 and the US window read
/// the last bars whatever their age, as the legacy did).
fn recent(bars: &BarStore, instrument: &str, as_of: i64, now_ns: i64) -> Vec<Bar> {
    let since = as_of.saturating_sub(RECENT_DAYS.saturating_mul(DAY_NS));
    let mut kept: VecDeque<Bar> = VecDeque::new();
    for bar in bars
        .completed(instrument, Timeframe::D1)
        .filter(|bar| bar.provenance.available_at_ns <= now_ns)
    {
        kept.push_back(*bar.bar);
        while kept.len() > SECTOR_RS_HORIZON + 1 && kept.front().is_some_and(|b| b.ts_ns() < since)
        {
            kept.pop_front();
        }
    }
    kept.into()
}

/// The session `sessions` open days before `day` on `calendar`; `None` when
/// the calendar does not know a day on the way.
fn sessions_before(
    calendar: &dyn MarketCalendar,
    day: NaiveDate,
    sessions: usize,
) -> Option<NaiveDate> {
    let mut cursor = day;
    let mut left = sessions;
    // A year of calendar days is far more than 21 sessions need.
    for _ in 0..366 {
        cursor = cursor.checked_sub_signed(Duration::days(1))?;
        match calendar.is_open_day(cursor) {
            None => return None,
            Some(true) => {
                left -= 1;
                if left == 0 {
                    return Some(cursor);
                }
            }
            Some(false) => {}
        }
    }
    None
}

/// The 21-session return of `recent` (the member's recent bars on their price
/// basis, the last on the as-of session), %, or why there is none (module doc,
/// "The sector cross-section").
fn window_return(
    recent: &BasisSeries,
    market: MarketId,
    base: Option<NaiveDate>,
) -> Result<f64, &'static str> {
    let bars = &recent.bars;
    let start = if is_kr(market) {
        let base = base.ok_or("거래일 달력에 창 시작 세션이 없음")?;
        bars.iter()
            .position(|bar| day_of(bar.ts_ns()) == base)
            .ok_or("창 시작 세션 종가 없음")?
    } else {
        if bars.len() < SECTOR_RS_HORIZON + 1 {
            return Err("완료 일봉 22개 미만");
        }
        bars.len() - SECTOR_RS_HORIZON - 1
    };
    let window = &bars[start..];
    if !recent.continuous_from(start) {
        return Err(WHY_CUT);
    }
    let (first, last) = (
        to_f64(window[0].close()),
        to_f64(window[window.len() - 1].close()),
    );
    if !(first.is_finite() && first > 0.0 && last.is_finite() && last > 0.0) {
        return Err("창 양 끝 종가가 양수가 아님");
    }
    Ok((last / first - 1.0) * 100.0)
}

/// The US liquidity panel's mean traded value of `recent`, when it passes.
fn us_liquid(recent: &[Bar]) -> Option<f64> {
    let last = recent.last()?;
    let window = &recent[recent.len().saturating_sub(20)..];
    let adv = py_sum(
        window
            .iter()
            .map(|bar| to_f64(bar.close()) * bar.volume() as f64),
    ) / window.len() as f64;
    (to_f64(last.close()) >= US_MIN_PRICE_USD && adv >= US_MIN_ADV_USD && adv.is_finite())
        .then_some(adv)
}

impl GradeBook {
    /// A book that reads sector membership and market caps from `references`.
    pub fn with_references(mut self, references: ReferenceBook) -> GradeBook {
        self.references = references;
        self
    }

    /// The reference rows this book reads, to be refreshed by the runner's
    /// probe ([`ReferenceBook::refresh`]).
    pub fn references_mut(&mut self) -> &mut ReferenceBook {
        &mut self.references
    }

    /// The reference rows this book reads — also the caps of the KR session
    /// floor's cross-sections (`liquidity_floor.rs`).
    pub fn references(&self) -> &ReferenceBook {
        &self.references
    }

    /// A book that reads its lanes on `basis` (`derive_basis.rs`).
    pub fn with_price_basis(mut self, basis: PriceBasisBook) -> GradeBook {
        self.basis = basis;
        self
    }

    /// The price basis this book reads, to be refreshed by the runner's probe
    /// ([`PriceBasisBook::refresh`]).
    pub fn price_basis_mut(&mut self) -> &mut PriceBasisBook {
        &mut self.basis
    }

    /// The price basis this book reads.
    pub fn price_basis(&self) -> &PriceBasisBook {
        &self.basis
    }

    /// A book that reads the official traded values of `values`
    /// (`daily_values.rs`).
    pub fn with_daily_values(mut self, values: DailyValueBook) -> GradeBook {
        self.values = values;
        self
    }

    /// The official traded values this book reads, to be refreshed by the
    /// runner's probe ([`DailyValueBook::refresh`]).
    pub fn daily_values_mut(&mut self) -> &mut DailyValueBook {
        &mut self.values
    }

    /// The official traded values this book reads — also the US universe
    /// gate's, the KR §2 gate's and the §6 ADV's (`runner.rs`).
    pub fn daily_values(&self) -> &DailyValueBook {
        &self.values
    }

    /// [`DailyValueBook::stamp`] of `market` at `now_ns` where the book reads
    /// it (KR); 0 on US.
    fn values_stamp(&self, market: MarketId, now_ns: i64) -> u64 {
        if is_kr(market) {
            self.values.stamp(market, now_ns)
        } else {
            0
        }
    }

    /// The screen of `instrument` at `now_ns`; `None` without a knowable
    /// completed daily bar. `universe` lists the market's instruments for the
    /// cross-section — asked only when the section must be measured;
    /// `benchmark` is the market's benchmark instrument (the residual
    /// momentum's market series).
    pub fn screen<'u>(
        &mut self,
        bars: &BarStore,
        instrument: &str,
        market: MarketId,
        universe: &dyn Fn() -> Vec<&'u str>,
        benchmark: Option<&str>,
        now_ns: i64,
    ) -> Option<ScreenFacts> {
        let lane = knowable(bars, instrument, now_ns);
        let last = *lane.last()?;
        let as_of = last.ts_ns();
        let cross = has_screener_layer(market)
            .then(|| self.cross_key(bars, market, as_of, universe, benchmark, now_ns));
        let key = ScreenKey {
            as_of,
            generation: bars.generation(instrument, Timeframe::D1),
            cross,
            basis: self.basis.stamp(market, now_ns),
            values: self.values_stamp(market, now_ns),
        };
        if let Some((held, facts)) = self.screens.get(instrument)
            && *held == key
        {
            return Some(facts.clone());
        }
        let not_produced = "이 시장에는 횡단면 층이 없음";
        let (rs, residual, dynamic, sector) = match cross {
            None => (
                RsReading::NotProduced,
                FactorReading::NoMap { why: not_produced },
                FactorReading::NoMap { why: not_produced },
                SectorReading::NoMap { why: not_produced },
            ),
            Some(cross_key) => {
                let section = self.section(bars, market, cross_key, universe, benchmark, now_ns);
                let pool = section.pool;
                let rs = match &section.ratings {
                    Ok(map) => match map.get(instrument) {
                        Some(rating) => RsReading::Rated {
                            rating: *rating,
                            pool,
                        },
                        None if section.rs_cut.contains(instrument) => {
                            RsReading::Undecided { why: WHY_CUT }
                        }
                        None => RsReading::Unrated { pool },
                    },
                    Err(miss) => RsReading::NoMap { miss: *miss },
                };
                let cut = section.factor_cut.contains(instrument);
                let factor = |map: &Result<BTreeMap<String, FactorReading>, &'static str>| match map
                {
                    Ok(map) => match map.get(instrument) {
                        Some(reading) => *reading,
                        None if cut => FactorReading::NoMap { why: WHY_CUT },
                        None => FactorReading::Unrated { pool },
                    },
                    Err(why) => FactorReading::NoMap { why },
                };
                let sector = match &section.sectors {
                    Err(why) => SectorReading::NoMap { why },
                    Ok(sectors) => match sectors.lookup.get_sector_rs(instrument) {
                        Some(signal) => sector_reading_of(signal, sectors.members, !is_kr(market)),
                        None => SectorReading::Unranked {
                            why: sectors
                                .left_out
                                .get(instrument)
                                .copied()
                                .unwrap_or(WHY_SECTOR_BELOW_FLOOR),
                        },
                    },
                };
                (
                    rs,
                    factor(&section.residual),
                    factor(&section.dynamic),
                    sector,
                )
            }
        };
        let series = self
            .basis
            .series(market, instrument, &lane, bars.calendar(market), now_ns);
        let history = within_days(series.last_segment(), ENGINE_HISTORY_DAYS);
        let scan = scan_bar(history);
        let engines = if history.len() >= ENGINE_MIN_BARS {
            let f = ohlcv_of(history);
            let trend_down = trend_state(history)
                .ok()
                .flatten()
                .map(|t| t == TrendState::Downtrend);
            run_engines(history, &f, trend_down, engine_market(market))
                .ok()
                .zip(scan)
                .map(|(engines, scan)| engine_screen(&engines, &scan, market))
        } else {
            None
        };
        let momentum_52w = engines.as_ref().map(|e| {
            e.present
                .iter()
                .any(|t| t == "MOMENTUM_52W_BREAKOUT_DETECTED")
        });
        let reference = reference_reading(&self.references, market, instrument, now_ns);
        let template = trend_template(history).ok().flatten();
        let state = trend_state(history).ok().flatten();
        let blank_reasons = blank_reasons(
            history.len(),
            [
                ("scan_blank_reason", scan.is_none(), SCAN_WINDOW),
                (
                    "trend_template_blank_reason",
                    template.is_none(),
                    trend_template::MIN_BARS,
                ),
                (
                    "trend_state_blank_reason",
                    state.is_none(),
                    trend_state::MIN_BARS,
                ),
            ],
            &reference,
        );
        let facts = ScreenFacts {
            as_of_bar_ns: as_of,
            close: to_f64(last.close()),
            scan,
            trend_template: template,
            trend_state: state,
            momentum_52w,
            rs,
            residual,
            dynamic,
            sector,
            context: context(
                market,
                &officially_valued(&self.values, market, instrument, &last, now_ns),
                reference.market_cap,
            ),
            reference,
            engines,
            screener_layer: has_screener_layer(market),
            inputs: Default::default(),
            blank_reasons,
        };
        self.screens
            .insert(instrument.to_owned(), (key, facts.clone()));
        Some(facts)
    }

    /// The members whose latest knowable `D1` bar is `as_of`, in id order.
    fn members<'u>(
        bars: &BarStore,
        as_of: i64,
        universe: &dyn Fn() -> Vec<&'u str>,
        now_ns: i64,
    ) -> Vec<&'u str> {
        let mut members: Vec<&'u str> = universe()
            .into_iter()
            .filter(|member| {
                bars.latest_completed(member, Timeframe::D1)
                    .is_some_and(|bar| {
                        bar.bar.ts_ns() == as_of && bar.provenance.available_at_ns <= now_ns
                    })
            })
            .collect();
        members.sort_unstable();
        members.dedup();
        members
    }

    fn cross_key<'u>(
        &mut self,
        bars: &BarStore,
        market: MarketId,
        as_of: i64,
        universe: &dyn Fn() -> Vec<&'u str>,
        benchmark: Option<&str>,
        now_ns: i64,
    ) -> CrossKey {
        let slot = (market.code(), as_of);
        if let Some((at, key)) = self.memo.get(&slot)
            && *at == now_ns
        {
            return *key;
        }
        let members = Self::members(bars, as_of, universe, now_ns);
        let key = CrossKey {
            as_of,
            members: members.len(),
            generations: members
                .iter()
                .map(|member| bars.generation(member, Timeframe::D1))
                .fold(0_u64, u64::wrapping_add),
            benchmark: benchmark.map_or(0, |b| {
                bars.generation(b, Timeframe::D1)
                    .wrapping_add(bars.completed_len(b, Timeframe::D1) as u64)
            }),
            reference: self.references.stamp(market, now_ns),
            basis: self.basis.stamp(market, now_ns),
            values: self.values_stamp(market, now_ns),
        };
        // Only the latest two sessions of a market are kept.
        self.memo.insert(slot, (now_ns, key));
        prune(&mut self.memo, market.code());
        key
    }

    #[allow(clippy::too_many_arguments)]
    fn section<'u>(
        &mut self,
        bars: &BarStore,
        market: MarketId,
        key: CrossKey,
        universe: &dyn Fn() -> Vec<&'u str>,
        benchmark: Option<&str>,
        now_ns: i64,
    ) -> &Cross {
        let slot = (market.code(), key.as_of);
        let fresh = self.cross.get(&slot).is_some_and(|held| held.key == key);
        if !fresh {
            let members = Self::members(bars, key.as_of, universe, now_ns);
            let universe_size = universe().len();
            // Only each member's recent bars: the liquidity panel and the
            // sector window read no more, and a whole lane is copied for the
            // pool alone.
            let recents: BTreeMap<&str, Vec<Bar>> = members
                .iter()
                .map(|member| (*member, recent(bars, member, key.as_of, now_ns)))
                .collect();
            let pool = liquid(&recents, market, &self.references, &self.values, now_ns);
            let pool_size = pool.as_ref().map_or(0, Vec::len);
            // Each pool member's lane on its price basis (module doc, "The
            // series").
            let calendar = bars.calendar(market);
            let lanes: BTreeMap<&str, BasisSeries> = pool
                .iter()
                .flatten()
                .map(|member| {
                    let lane = knowable(bars, member, now_ns);
                    (
                        member.as_str(),
                        self.basis.series(market, member, &lane, calendar, now_ns),
                    )
                })
                .collect();
            let segments: BTreeMap<&str, &[Bar]> = lanes
                .iter()
                .map(|(member, series)| (*member, series.last_segment()))
                .collect();
            let closes: BTreeMap<String, Vec<f64>> = segments
                .iter()
                .map(|(member, seg)| {
                    let series = within_days(seg, RS_HISTORY_DAYS)
                        .iter()
                        .map(|bar| to_f64(bar.close()))
                        .collect();
                    ((*member).to_owned(), series)
                })
                .collect();
            let factor_days = factor_history_days(market);
            let factor_series: Vec<(String, Vec<Bar>)> = segments
                .iter()
                .map(|(member, seg)| ((*member).to_owned(), within_days(seg, factor_days).to_vec()))
                .collect();
            let cut_within = |days: i64| -> BTreeSet<String> {
                segments
                    .iter()
                    .filter(|(member, seg)| {
                        within_days(seg, days).len()
                            < within_days(&lanes[**member].bars, days).len()
                    })
                    .map(|(member, _)| (*member).to_owned())
                    .collect()
            };
            let rs_cut = cut_within(RS_HISTORY_DAYS);
            let factor_cut = cut_within(factor_days);
            let (ratings, residual, dynamic) = if pool.is_some() {
                let benchmark_lane = benchmark.map(|b| knowable(bars, b, now_ns));
                let (residual, dynamic) = factor_maps(
                    &factor_series,
                    benchmark_lane.as_deref(),
                    factor_days,
                    pool_size,
                );
                (rs_ratings(&closes), residual, dynamic)
            } else {
                (
                    Err(RsMapMiss::PoolInputMissing),
                    Err(WHY_NO_CAP_SNAPSHOT),
                    Err(WHY_NO_CAP_SNAPSHOT),
                )
            };
            let sectors = sector_section(
                bars,
                market,
                key.as_of,
                &recents,
                &self.references,
                &self.basis,
                now_ns,
            );
            self.cross.insert(
                slot,
                Cross {
                    key,
                    pool: pool_size,
                    ratings,
                    residual,
                    dynamic,
                    rs_cut,
                    factor_cut,
                    sectors,
                    computed_at_ns: now_ns,
                    universe: universe_size,
                },
            );
            prune(&mut self.cross, market.code());
        }
        &self.cross[&slot]
    }

    /// The sector cross-section the §3-3 grade reads for `market` at
    /// `now_ns`, at the basis session of the market's benchmark (its latest
    /// knowable completed `D1` bar) — through the same key, memo and cache a
    /// screen goes through ([`GradeBook::screen`]): what it returns is the
    /// section a grade of that session reads at `now_ns`, the cached one while
    /// its key holds, never a second computation that could differ. Without a
    /// benchmark bar to name the session, the latest section the book already
    /// holds — what the grade last read, as it read it. `None` without a
    /// screener layer, or with neither.
    pub fn sector_snapshot<'u>(
        &mut self,
        bars: &BarStore,
        market: MarketId,
        universe: &dyn Fn() -> Vec<&'u str>,
        benchmark: Option<&str>,
        now_ns: i64,
    ) -> Option<SectorSnapshot> {
        if !has_screener_layer(market) {
            return None;
        }
        let basis = benchmark.and_then(|b| knowable(bars, b, now_ns).last().map(|bar| bar.ts_ns()));
        if let Some(as_of) = basis {
            let key = self.cross_key(bars, market, as_of, universe, benchmark, now_ns);
            return Some(snapshot_of(
                self.section(bars, market, key, universe, benchmark, now_ns),
                SectionBasis::BenchmarkSession,
            ));
        }
        self.cross
            .iter()
            .filter(|((of, _), _)| *of == market.code())
            .max_by_key(|((_, as_of), _)| *as_of)
            .map(|(_, cross)| snapshot_of(cross, SectionBasis::GradeLastHeld))
    }
}

/// The liquid pool of the members (module doc), most liquid first; `None`
/// when the KR market-cap floor has no snapshot to read.
fn liquid(
    recents: &BTreeMap<&str, Vec<Bar>>,
    market: MarketId,
    refs: &ReferenceBook,
    values: &DailyValueBook,
    now_ns: i64,
) -> Option<Vec<String>> {
    let caps = is_kr(market).then(|| refs.snapshot(ReferenceSource::KisValueMaster, now_ns));
    if caps == Some(None) {
        return None;
    }
    let mut ranked: Vec<(String, Option<i128>)> = Vec::new();
    for (member, recent) in recents {
        let Some(last) = recent.last() else { continue };
        // Rank on a fixed-point copy of the value so ties break by id.
        let value = match caps {
            Some(Some(as_of)) => {
                let cap = refs
                    .on(ReferenceSource::KisValueMaster, member, as_of, now_ns)
                    .and_then(|fact| fact.market_cap);
                let traded = traded_value(&officially_valued(values, market, member, last, now_ns));
                (cap.is_some_and(|cap| cap >= KR_MIN_MARKET_CAP_KRW)
                    && traded >= KR_MIN_TURNOVER_KRW)
                    .then_some(traded)
            }
            _ => us_liquid(recent),
        };
        if let Some(v) = value
            && v.is_finite()
        {
            ranked.push(((*member).to_owned(), Some((v * 100.0) as i128)));
        }
    }
    Some(liquid_pool(&ranked, TOP_N))
}

/// The sector cross-section of `market` at the `as_of` session (module doc,
/// "The sector cross-section").
fn sector_section(
    bars: &BarStore,
    market: MarketId,
    as_of: i64,
    recents: &BTreeMap<&str, Vec<Bar>>,
    refs: &ReferenceBook,
    basis: &PriceBasisBook,
    now_ns: i64,
) -> Result<Sectors, &'static str> {
    let membership = refs
        .snapshot(membership_source(market), now_ns)
        .ok_or("섹터 소속 스냅샷 없음(이 시각에 알 수 있는 분류 없음)")?;
    let anchor = day_of(as_of);
    let (official, fallback) = if is_kr(market) {
        (
            Some(ReferenceSource::KrxOpenapiDaily),
            refs.snapshot(ReferenceSource::KisValueMaster, now_ns),
        )
    } else {
        (None, refs.snapshot(US_CAP_SOURCE, now_ns))
    };
    let official_known = official.is_some_and(|source| {
        recents
            .keys()
            .any(|member| refs.on(source, member, anchor, now_ns).is_some())
    });
    if !official_known && fallback.is_none() {
        return Err("시총 스냅샷 없음 — 섹터 가중 불가");
    }
    let base = if is_kr(market) {
        bars.calendar(market)
            .and_then(|calendar| sessions_before(calendar, anchor, SECTOR_RS_HORIZON))
    } else {
        None
    };
    if is_kr(market) && base.is_none() {
        return Err("거래일 달력에 창 시작 세션이 없음");
    }
    let mut rows: Vec<SectorMemberReturn> = Vec::new();
    let mut left_out: BTreeMap<String, &'static str> = BTreeMap::new();
    for (member, recent) in recents {
        let sector = refs
            .on(membership_source(market), member, membership, now_ns)
            .and_then(|fact| fact.sector.as_deref().map(str::to_owned));
        let Some(sector) = sector else {
            left_out.insert((*member).to_owned(), "섹터 분류 없음");
            continue;
        };
        if !is_kr(market) && us_liquid(recent).is_none() {
            left_out.insert((*member).to_owned(), "유동성 패널 미통과");
            continue;
        }
        let on_basis = basis.series(market, member, recent, bars.calendar(market), now_ns);
        let ret = match window_return(&on_basis, market, base) {
            Ok(ret) => ret,
            Err(why) => {
                left_out.insert((*member).to_owned(), why);
                continue;
            }
        };
        let cap = official
            .and_then(|source| refs.on(source, member, anchor, now_ns))
            .and_then(|fact| fact.market_cap)
            .or_else(|| {
                fallback
                    .and_then(|day| refs.on(cap_source(market), member, day, now_ns))
                    .and_then(|fact| fact.market_cap)
            });
        let Some(cap) = cap else {
            left_out.insert((*member).to_owned(), "시총 없음");
            continue;
        };
        rows.push(SectorMemberReturn {
            symbol: (*member).to_owned(),
            sector,
            market_cap_krw: cap,
            return_pct: ret,
        });
    }
    let members = rows.len();
    Ok(Sectors {
        lookup: SectorRsLookup::new(&rows, SectorRsParams::default()),
        members,
        left_out,
        rows,
    })
}

/// Residual momentum (with the down-day partition) and dynamic momentum over
/// the pool, as readings by member.
type FactorMap = Result<BTreeMap<String, FactorReading>, &'static str>;
fn factor_maps(
    series: &[(String, Vec<Bar>)],
    benchmark: Option<&[Bar]>,
    factor_days: i64,
    pool: usize,
) -> (FactorMap, FactorMap) {
    let symbol_closes: Vec<SymbolCloses> = series
        .iter()
        .map(|(id, lane)| SymbolCloses::new(id, lane.iter().map(Bar::close).collect()))
        .collect();
    // An empty map is a cross-section that could not rank (fewer than
    // `min_symbols` members with enough history, or no dispersion): no map,
    // never "every member unrated".
    let dynamic =
        match compute_dynamic_momentum_map(&symbol_closes, DynamicMomentumParams::default()) {
            Ok(map) if map.is_empty() => {
                Err("동적 모멘텀 횡단면 표본 부족(산출 종목 < 20 또는 분산 0)")
            }
            Ok(map) => Ok(map
                .signals()
                .iter()
                .map(|s| {
                    (
                        s.symbol.clone(),
                        FactorReading::Rated {
                            rating: s.rating,
                            is_leader: s.is_leader,
                            counter_trend_leader: false,
                            counter_trend_rated: false,
                            pool,
                        },
                    )
                })
                .collect()),
            Err(_) => Err("동적 모멘텀 횡단면 산출 거부"),
        };
    let residual = match benchmark {
        None => Err("기준지수가 지정되지 않음 — 잔차 모멘텀 산출 불가"),
        Some(lane) => {
            let spine = within_days(lane, factor_days);
            if spine.is_empty() {
                Err("기준지수 완료 일봉 없음")
            } else {
                let benchmark_dated: BTreeMap<NaiveDate, _> = spine
                    .iter()
                    .map(|bar| (day_of(bar.ts_ns()), bar.close()))
                    .collect();
                let dated: Vec<DatedCloses> = series
                    .iter()
                    .map(|(id, lane)| DatedCloses {
                        symbol: id.clone(),
                        closes: lane
                            .iter()
                            .map(|bar| (day_of(bar.ts_ns()), bar.close()))
                            .collect(),
                    })
                    .collect();
                match date_align(&dated, &benchmark_dated).and_then(|aligned| {
                    let (stocks, market) = aligned.into_parts();
                    compute_residual_momentum_map(
                        &stocks,
                        &market,
                        ResidualMomentumParams::default(),
                    )
                }) {
                    Ok(map) if map.is_empty() => Err(
                        "잔차 모멘텀 횡단면 표본 부족(산출 종목 < 20 또는 분산 0 — 종목과 기준지수가 함께 가진 완료 일봉 401 거래일 필요)",
                    ),
                    Ok(map) => Ok(map
                        .signals()
                        .iter()
                        .map(|s| {
                            (
                                s.symbol.clone(),
                                FactorReading::Rated {
                                    rating: s.rating,
                                    is_leader: s.is_leader,
                                    counter_trend_leader: s.is_counter_trend_leader,
                                    counter_trend_rated: s.down_rating.is_some(),
                                    pool,
                                },
                            )
                        })
                        .collect()),
                    Err(_) => Err("잔차 모멘텀 횡단면 산출 거부"),
                }
            }
        }
    };
    (residual, dynamic)
}

/// Keeps the two latest as-of sessions of `market` in a `(market, as-of)` map.
fn prune<V>(map: &mut BTreeMap<(&'static str, i64), V>, market: &'static str) {
    let sessions: Vec<i64> = map
        .keys()
        .filter(|(code, _)| *code == market)
        .map(|(_, as_of)| *as_of)
        .collect();
    if sessions.len() > 2 {
        for as_of in &sessions[..sessions.len() - 2] {
            map.remove(&(market, *as_of));
        }
    }
}
