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
//! # Per instrument ([`ScreenFacts`])
//!
//! Over the instrument's knowable `D1` lane, its last bar the **as-of
//! session**:
//!
//! | fact | kernel | legacy |
//! |---|---|---|
//! | `close` | the as-of close | `bar.close` |
//! | `atr` | `wilder_atr(D1, 14)` over the lane | `bar.atr_14` |
//! | `rvol` | the as-of volume over the mean of the 20 volumes before it | `bar.rvol` (`krx_bar_provider._build_bar`) |
//! | `trend_template` · `trend_state` | `stock_data::screen` | `trend_template.py` · `trend_state.py` |
//! | `momentum_52w` | `breakout::momentum_52w` on the lane (`None` under 252 bars) | `MOMENTUM_52W_BREAKOUT_DETECTED` |
//! | `rs` | the market's cross-section below | `RS_LEADER` / `rs_rating` |
//!
//! # The RS cross-section (KR)
//!
//! `KrxRsRatingProvider`'s rule on the runner's universe of the market (the
//! instruments its views and its deployment name, benchmarks left out): the
//! members whose latest knowable `D1` bar is the as-of session, the
//! [`TOP_N`] most liquid of them by that session's traded value (the bar's
//! `turnover`, else `close × volume`), rated by `rs_ratings` over their
//! knowable closes up to the as-of session. Recomputed when the as-of session,
//! the member count or any member lane's generation changes, at most once per
//! instant and market.
//!
//! The legacy pool is the whole KRX board after `filter_universe_rows`
//! (market cap and turnover floors) on adjusted closes; this one is the
//! deployment's universe on the lake's daily bars. US has no RS layer and no
//! screener layer in the legacy (`US 는 screener/support 축 부재`, §3-3), and
//! none here ([`has_screener_layer`]).

use std::collections::BTreeMap;

use stock_data::bar::{Bar, to_f64};
use stock_data::indicators::{avg_volume, wilder_atr};
use stock_data::screen::rs_rating::{RsMapMiss, RsRating, TOP_N, liquid_pool, rs_ratings};
use stock_data::screen::trend_state::trend_state;
use stock_data::screen::trend_template::trend_template;
use stock_data::structure::breakout::{MOMENTUM_52W_MIN_BARS, momentum_52w};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_strategy::candidate_grade::{RsReading, ScreenFacts};

use super::bars::BarStore;

/// `wilder_atr` period (`bar.atr_14`).
pub const ATR_PERIOD: usize = 14;
/// The RVOL baseline: the 20 completed volumes before the as-of bar.
pub const RVOL_BASELINE: usize = 20;

/// Whether `market` has the legacy RS and screener layers (module doc).
pub const fn has_screener_layer(market: MarketId) -> bool {
    matches!(market, MarketId::Kr)
}

/// The knowable completed daily lane of `instrument` at `now_ns`.
fn knowable(bars: &BarStore, instrument: &str, now_ns: i64) -> Vec<Bar> {
    bars.completed(instrument, Timeframe::D1)
        .filter(|bar| bar.provenance.available_at_ns <= now_ns)
        .map(|bar| *bar.bar)
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CrossKey {
    as_of: i64,
    members: usize,
    generations: u64,
}

#[derive(Clone, Debug)]
struct Cross {
    key: CrossKey,
    pool: usize,
    ratings: Result<BTreeMap<String, RsRating>, RsMapMiss>,
}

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
    /// RS cross-section — asked only when the section must be measured.
    pub fn screen<'u>(
        &mut self,
        bars: &BarStore,
        instrument: &str,
        market: MarketId,
        universe: &dyn Fn() -> Vec<&'u str>,
        now_ns: i64,
    ) -> Option<ScreenFacts> {
        let lane = knowable(bars, instrument, now_ns);
        let last = lane.last()?;
        let as_of = last.ts_ns();
        let cross = has_screener_layer(market)
            .then(|| self.cross_key(bars, market, as_of, universe, now_ns));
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
        let rs = match cross {
            None => RsReading::NotProduced,
            Some(cross_key) => {
                let section = self.section(bars, market, cross_key, universe, now_ns);
                match &section.ratings {
                    Ok(map) => match map.get(instrument) {
                        Some(rating) => RsReading::Rated {
                            rating: *rating,
                            pool: section.pool,
                        },
                        None => RsReading::Unrated { pool: section.pool },
                    },
                    Err(miss) => RsReading::NoMap { miss: *miss },
                }
            }
        };
        let n = lane.len();
        let rvol = (n > RVOL_BASELINE)
            .then(|| avg_volume(&lane[..n - 1], RVOL_BASELINE).ok().flatten())
            .flatten()
            .filter(|avg| *avg > 0.0)
            .map(|avg| last.volume() as f64 / avg);
        let facts = ScreenFacts {
            as_of_bar_ns: as_of,
            close: to_f64(last.close()),
            atr: wilder_atr(&lane, ATR_PERIOD)
                .ok()
                .flatten()
                .map(|atr| atr.stat()),
            rvol,
            trend_template: trend_template(&lane).ok().flatten(),
            trend_state: trend_state(&lane).ok().flatten(),
            momentum_52w: (n >= MOMENTUM_52W_MIN_BARS)
                .then(|| momentum_52w(&lane).ok().map(|hit| hit.is_some()))
                .flatten(),
            rs,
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
        };
        // Only the latest two sessions of a market are kept.
        self.memo.insert(slot, (now_ns, key));
        prune(&mut self.memo, market.code());
        key
    }

    fn section<'u>(
        &mut self,
        bars: &BarStore,
        market: MarketId,
        key: CrossKey,
        universe: &dyn Fn() -> Vec<&'u str>,
        now_ns: i64,
    ) -> &Cross {
        let slot = (market.code(), key.as_of);
        let fresh = self.cross.get(&slot).is_some_and(|held| held.key == key);
        if !fresh {
            let members = Self::members(bars, key.as_of, universe, now_ns);
            let liquidity: Vec<(String, Option<i128>)> = members
                .iter()
                .map(|member| {
                    let traded = bars.latest_completed(member, Timeframe::D1).map(|bar| {
                        bar.bar.turnover().map_or_else(
                            || i128::from(bar.bar.close().raw()) * i128::from(bar.bar.volume()),
                            i128::from,
                        )
                    });
                    ((*member).to_owned(), traded)
                })
                .collect();
            let pool = liquid_pool(&liquidity, TOP_N);
            let closes: BTreeMap<String, Vec<f64>> = pool
                .iter()
                .map(|member| {
                    let series = knowable(bars, member, now_ns)
                        .into_iter()
                        .filter(|bar| bar.ts_ns() <= key.as_of)
                        .map(|bar| to_f64(bar.close()))
                        .collect();
                    (member.clone(), series)
                })
                .collect();
            self.cross.insert(
                slot,
                Cross {
                    key,
                    pool: pool.len(),
                    ratings: rs_ratings(&closes),
                },
            );
            prune(&mut self.cross, market.code());
        }
        &self.cross[&slot]
    }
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
