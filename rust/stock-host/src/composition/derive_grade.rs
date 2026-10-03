//! The daily screen behind the `STRATEGY.md` §3-3 candidate grade of an S04
//! candidate (`stock_strategy::candidate_grade`), as the runner reads it at a
//! decision instant from its [`BarStore`] — completed `D1` bars only, each
//! knowable at the instant (`available_at_ns ≤ now`).
//!
//! Not a published capability: no package requires it and no route carries
//! it. The runner reads it in two places — the §5-2 starter's grade and source
//! (`runner.rs` `plan_account_starters`) and the display valuation's
//! `SCENARIO` document (`candidate_grade`, read by the desk's 발굴 후보 card).
//! Both ask the same function at their own instant.
//!
//! # The series (price breaks)
//!
//! The lake's `D1` is exchange price beside migrated adjusted history, with no
//! adjustment-factor layer yet (DAT-13): a split is a close ratio no session can
//! produce. The legacy screened **adjusted** history. Every series here is
//! therefore the instrument's **last continuous segment**
//! (`stock_data::edge::segments::series_segments`, the MEA-16 cut: KR outside
//! the ±30 % limit, US below 0.56 / above 1.79, or a calendar gap over 20 days)
//! — a split never enters a window; an instrument split inside the window has a
//! shorter history and is judged on what it has (or not at all).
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
//! | `context` | the as-of traded value; KR floors 50억 / 2조 | `_screener_context` |
//!
//! # The cross-section (KR and US)
//!
//! The members are the runner's universe of the market (benchmarks left out)
//! whose latest knowable `D1` bar is the as-of session. The liquid pool is
//! [`TOP_N`] of them:
//!
//! * **KR** (`KrxRsRatingProvider._select_top_n_liquid`): as-of traded value
//!   (the bar's turnover, else `close × volume`) ≥ 50억 (`KR_MIN_TURNOVER_KRW`),
//!   ranked by it. The legacy's other floor (market cap ≥ 1,000억) has no input
//!   in the runner and is not applied.
//! * **US** (`UsFactorMomentumProvider` over `us_scan`'s liquidity panel — the
//!   legacy's only US cross-section): last close ≥ $1 and the 20-session mean of
//!   `close × volume` ≥ $10M (`check_us_liquidity`), ranked by that mean.
//!
//! Over the pool: the RS rating (`rs_ratings`, closes of the last segment
//! within [`RS_HISTORY_DAYS`]), residual momentum with its down-day partition
//! (`COUNTER_TREND_LEADER`) date-aligned to the market's benchmark, and dynamic
//! momentum (closes within 620 / 700 calendar days, KR / US). Recomputed when
//! the as-of session, the member count or any member lane's generation
//! changes, at most once per instant and market.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, NaiveDate};
use stock_data::bar::{Bar, to_f64};
use stock_data::edge::segments::{DEFAULT_GAP_DAYS, series_segments};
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
use stock_data::screen::trend_state::{TrendState, trend_state};
use stock_data::screen::trend_template::trend_template;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_strategy::candidate_grade::{
    ENGINE_TAGS, EngineScreen, FactorReading, RsReading, ScreenFacts, ZoneReading,
};

use super::bars::BarStore;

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

const DAY_NS: i64 = 86_400_000_000_000;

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

/// The last continuous segment of `lane` (module doc).
fn last_segment(lane: &[Bar], market: MarketId) -> &[Bar] {
    match series_segments(lane, is_kr(market), DEFAULT_GAP_DAYS).last() {
        Some(seg) => &lane[seg.start..seg.end],
        None => lane,
    }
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

/// The as-of traded value of `bar` in money units: the turnover, else
/// `close × volume` (`resolve_turnover_krw`).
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

fn context(market: MarketId, last: &Bar) -> ScreenContext {
    if is_kr(market) {
        ScreenContext {
            turnover: Some(traded_value(last)),
            turnover_floor: Some(KR_THEME_TURNOVER_FLOOR),
            market_cap: None,
            market_cap_cap: Some(KR_LIMIT_UP_MCAP_CAP),
        }
    } else {
        ScreenContext {
            turnover: Some(traded_value(last)),
            turnover_floor: None,
            market_cap: None,
            market_cap_cap: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CrossKey {
    as_of: i64,
    members: usize,
    generations: u64,
    benchmark: u64,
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
}

const WHY_CUT: &str = "가격 단절(분할 추정 — DAT-13 수정계수 없음)로 횡단면 창 이력이 잘림";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ScreenKey {
    as_of: i64,
    generation: u64,
    cross: Option<CrossKey>,
}

/// The runner's screens and cross-sections (module doc). A cache: every
/// answer is a function of the bar store at the instant asked.
#[derive(Debug, Default)]
pub struct GradeBook {
    screens: BTreeMap<String, (ScreenKey, ScreenFacts)>,
    /// `(market, as-of)` → the cross-section.
    cross: BTreeMap<(&'static str, i64), Cross>,
    /// `(market, as-of)` → the key last measured, and the instant it was.
    memo: BTreeMap<(&'static str, i64), (i64, CrossKey)>,
}

impl GradeBook {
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
        };
        if let Some((held, facts)) = self.screens.get(instrument)
            && *held == key
        {
            return Some(facts.clone());
        }
        let (rs, residual, dynamic) = match cross {
            None => (
                RsReading::NotProduced,
                FactorReading::NoMap {
                    why: "이 시장에는 횡단면 층이 없음",
                },
                FactorReading::NoMap {
                    why: "이 시장에는 횡단면 층이 없음",
                },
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
                (rs, factor(&section.residual), factor(&section.dynamic))
            }
        };
        let segment = last_segment(&lane, market);
        let history = within_days(segment, ENGINE_HISTORY_DAYS);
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
        let facts = ScreenFacts {
            as_of_bar_ns: as_of,
            close: to_f64(last.close()),
            scan,
            trend_template: trend_template(history).ok().flatten(),
            trend_state: trend_state(history).ok().flatten(),
            momentum_52w,
            rs,
            residual,
            dynamic,
            engines,
            context: context(market, &last),
            screener_layer: has_screener_layer(market),
        };
        self.screens
            .insert(instrument.to_owned(), (key, facts.clone()));
        Some(facts)
    }

    /// The members whose latest knowable `D1` bar is `as_of`.
    fn members<'u>(
        bars: &BarStore,
        as_of: i64,
        universe: &dyn Fn() -> Vec<&'u str>,
        now_ns: i64,
    ) -> Vec<&'u str> {
        universe()
            .into_iter()
            .filter(|member| {
                bars.latest_completed(member, Timeframe::D1)
                    .is_some_and(|bar| {
                        bar.bar.ts_ns() == as_of && bar.provenance.available_at_ns <= now_ns
                    })
            })
            .collect()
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
            let lanes: BTreeMap<&str, Vec<Bar>> = members
                .iter()
                .map(|member| (*member, knowable(bars, member, now_ns)))
                .collect();
            let pool = liquid(&lanes, market);
            let segments: BTreeMap<&str, &[Bar]> = pool
                .iter()
                .map(|member| {
                    (
                        member.as_str(),
                        last_segment(&lanes[member.as_str()], market),
                    )
                })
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
            let factor_days = if is_kr(market) {
                FACTOR_HISTORY_DAYS_KR
            } else {
                FACTOR_HISTORY_DAYS_US
            };
            let factor_series: Vec<(String, Vec<Bar>)> = segments
                .iter()
                .map(|(member, seg)| ((*member).to_owned(), within_days(seg, factor_days).to_vec()))
                .collect();
            let cut_within = |days: i64| -> BTreeSet<String> {
                segments
                    .iter()
                    .filter(|(member, seg)| {
                        within_days(seg, days).len() < within_days(&lanes[**member], days).len()
                    })
                    .map(|(member, _)| (*member).to_owned())
                    .collect()
            };
            let rs_cut = cut_within(RS_HISTORY_DAYS);
            let factor_cut = cut_within(factor_days);
            let benchmark_lane = benchmark.map(|b| knowable(bars, b, now_ns));
            let (residual, dynamic) = factor_maps(
                &factor_series,
                benchmark_lane.as_deref(),
                factor_days,
                pool.len(),
            );
            self.cross.insert(
                slot,
                Cross {
                    key,
                    pool: pool.len(),
                    ratings: rs_ratings(&closes),
                    residual,
                    dynamic,
                    rs_cut,
                    factor_cut,
                },
            );
            prune(&mut self.cross, market.code());
        }
        &self.cross[&slot]
    }
}

/// The liquid pool of `lanes` (module doc), most liquid first.
fn liquid(lanes: &BTreeMap<&str, Vec<Bar>>, market: MarketId) -> Vec<String> {
    let mut ranked: Vec<(String, Option<i128>)> = Vec::new();
    for (member, lane) in lanes {
        let Some(last) = lane.last() else { continue };
        // Rank on a fixed-point copy of the value so ties break by id.
        let value = if is_kr(market) {
            let traded = traded_value(last);
            (traded >= KR_MIN_TURNOVER_KRW).then_some(traded)
        } else {
            let window = &lane[lane.len().saturating_sub(20)..];
            let adv = py_sum(
                window
                    .iter()
                    .map(|bar| to_f64(bar.close()) * bar.volume() as f64),
            ) / window.len() as f64;
            (to_f64(last.close()) >= US_MIN_PRICE_USD && adv >= US_MIN_ADV_USD).then_some(adv)
        };
        if let Some(v) = value
            && v.is_finite()
        {
            ranked.push(((*member).to_owned(), Some((v * 100.0) as i128)));
        }
    }
    liquid_pool(&ranked, TOP_N)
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
                        "잔차 모멘텀 횡단면 표본 부족(산출 종목 < 20 또는 분산 0 — 이력 401 거래일 필요)",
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
