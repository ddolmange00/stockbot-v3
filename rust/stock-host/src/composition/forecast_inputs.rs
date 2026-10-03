//! The exit forecast's market-wide and cross-sectional inputs (`STRATEGY.md`
//! §7-1, the multi-axis forecast `stock_position::policies::forecast` that
//! drives ③.42 역신호, the ⑥ defer and the ⑥.5 conviction gate): what a bar
//! decision reads beyond its lot, its view and its instrument's bars. Pure —
//! the runner reads the bar store and the §3-3 screen and hands the result to
//! `ManageRuntime::on_bar` as a [`ForecastContext`].
//!
//! # Market regime (the forecast's regime bias, bull `+0.4` / bear `−0.5`)
//!
//! The legacy manage path read one regime for every KR lot
//! (`order_loop._manage_position`, `observe_loop` the same): the KOSPI index
//! feed (`KospiRegimeFeed.get_regime`) over the index's completed daily bars,
//! then `effective_manage_regime(trend, volatility, flow)`. Here, step for
//! step, over the completed `D1` bars of the benchmark the deployment names
//! for the market (`universe/benchmarks.v1.json`: KR `KOSPI`):
//!
//! | step | rule | legacy |
//! |---|---|---|
//! | window | bars knowable at the instant (`available_at ≤ now`) dated in `[today − 420 days, today)`, `today` the market-local date — today's bar never | `_FETCH_CALENDAR_DAYS = 420`, `completed = [b for b in bars if b.date < td]` |
//! | too short | fewer than 21 bars: no regime | `compute_kospi_regime` (`window + 1`) |
//! | stale | the calendar knows every day between the newest bar and today: more than one open day between them (both excluded) is stale; it does not: more than 11 calendar days is | `_is_stale` (`open_days_between`, `max_missed_open_days = 1`; the 11-day fallback) |
//! | trend | `stock_data::regime::compute_trend_state` (264 bars, else none) | `classify_kospi_state` |
//! | volatility | `stock_data::regime::compute_volatility_state(…, KOSPI)` | the feed's `compute_volatility_state(completed, board)` |
//! | manage regime | `effective_manage_regime(trend, volatility, None)` | `effective_manage_regime(state, vol, load_board_flow_state(…))` |
//!
//! The flow axis is absent: the legacy read the foreign-investor flow from a
//! desk snapshot file the Python surface wrote, which the runner has no PIT
//! reading of, and `STRATEGY.md` §9 holds KR 수급 at CONFIRMATORY (weight 0).
//! Its only effect was demoting a `bull` to `sideways`; absent, it demotes
//! nothing (the legacy's own fail-open).
//!
//! KR only. The legacy US manage path passed no regime, and the volatility
//! kernel's absolute fallback is defined for KOSPI alone — a US regime is a
//! definition the canon does not have (`NOT_READY`, the owner's).
//!
//! # Sector strength (the forecast's sector bias, `±0.3`)
//!
//! The legacy built the sector RS lookup once per session from the latest
//! completed session (`build_sector_rs_lookup_for_session` →
//! `build_sector_rs_provider`, the scan's own cross-section) and normalised
//! the lot's sector rank (`normalize_sector_strength`). Here it is the §3-3
//! grade's sector axis — the same cross-section, as of the instrument's latest
//! knowable completed daily bar (`derive_grade.rs`) — through the same rank
//! normalisation ([`sector_strength`]). An unranked instrument or a map not
//! built is no bias.

use chrono::{Duration, NaiveDate};
use stock_data::bar::Bar;
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::regime::{
    Board, TrendState, VolatilityState, compute_trend_state, compute_volatility_state,
    effective_manage_regime,
};
use stock_data::sector_rs::normalize_rank_strength;
use stock_domain::arrow_schema::Timeframe;
use stock_position::policies::forecast::ForecastRegime;
use stock_strategy::candidate_grade::SectorReading;

use super::BarStore;

/// `KospiRegimeFeed._FETCH_CALENDAR_DAYS`: the index history window.
pub const REGIME_WINDOW_DAYS: i64 = 420;
/// `compute_kospi_regime`'s floor: `_MA_WINDOW + 1` completed bars.
pub const REGIME_MIN_BARS: usize = 21;
/// `max_missed_open_days`: open days between the newest bar and today a
/// fresh history may miss.
pub const REGIME_MAX_MISSED_OPEN_DAYS: u32 = 1;
/// `max_bar_staleness_days`: the calendar-day fallback when the calendar does
/// not know a day between them.
pub const REGIME_MAX_STALENESS_DAYS: i64 = 11;

/// What a bar decision's exit forecast reads beyond the lot, the view and the
/// bar store. `Default` = nothing known: each input absent, contributing
/// nothing (the forecast's "absent = no contribution").
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ForecastContext {
    /// The market's manage regime ([`RegimeReading::manage_regime`]).
    pub regime: Option<ForecastRegime>,
    /// The instrument's sector strength in `[-1, 1]` ([`sector_strength`]).
    pub sector_strength: Option<f64>,
}

/// The index regime of one market at one instant: the trend label and the
/// volatility label, each `None` when its kernel could not decide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegimeReading {
    /// `compute_trend_state` over the window.
    pub trend: Option<TrendState>,
    /// `compute_volatility_state(…, KOSPI)` over the window.
    pub volatility: Option<VolatilityState>,
}

impl RegimeReading {
    /// `effective_manage_regime(trend, volatility, None)` as the forecast's
    /// regime (module doc).
    pub fn manage_regime(&self) -> Option<ForecastRegime> {
        effective_manage_regime(self.trend, self.volatility, None).map(|state| match state {
            TrendState::Bull => ForecastRegime::Bull,
            TrendState::Bear => ForecastRegime::Bear,
            TrendState::Sideways => ForecastRegime::Sideways,
        })
    }
}

/// The KOSPI regime of `bars` — every completed daily bar with its
/// market-local session date, oldest first — as a decision on `today` reads it
/// (module doc, "Market regime"). `None` when the window holds too few bars
/// or its newest is stale; a kernel that refuses the series leaves its label
/// `None` (the feed's own best-effort guard).
pub fn regime_of(
    bars: &[(NaiveDate, Bar)],
    today: NaiveDate,
    calendar: &dyn MarketCalendar,
) -> Option<RegimeReading> {
    let earliest = today - Duration::days(REGIME_WINDOW_DAYS);
    let window: Vec<Bar> = bars
        .iter()
        .filter(|(date, _)| *date >= earliest && *date < today)
        .map(|(_, bar)| *bar)
        .collect();
    if window.len() < REGIME_MIN_BARS {
        return None;
    }
    let newest = bars
        .iter()
        .filter(|(date, _)| *date >= earliest && *date < today)
        .map(|(date, _)| *date)
        .next_back()?;
    if stale(newest, today, calendar) {
        return None;
    }
    let trend = compute_trend_state(&window)
        .ok()
        .flatten()
        .map(|(state, _)| state);
    let volatility = compute_volatility_state(&window, Board::Kospi)
        .ok()
        .flatten()
        .map(|(state, _)| state);
    Some(RegimeReading { trend, volatility })
}

/// `_is_stale`: open days strictly between `newest` and `today` beyond the
/// tolerance when the calendar knows each of them, else the calendar-day
/// fallback.
fn stale(newest: NaiveDate, today: NaiveDate, calendar: &dyn MarketCalendar) -> bool {
    let mut missed: u32 = 0;
    let mut day = newest;
    loop {
        day = match day.succ_opt() {
            Some(next) => next,
            None => return true,
        };
        if day >= today {
            return missed > REGIME_MAX_MISSED_OPEN_DAYS;
        }
        match calendar.is_open_day(day) {
            Some(true) => missed += 1,
            Some(false) => {}
            None => return (today - newest).num_days() > REGIME_MAX_STALENESS_DAYS,
        }
    }
}

/// The regime a decision at `now_ns` reads from the completed `D1` bars of
/// `benchmark` knowable by then (module doc).
pub fn benchmark_regime(
    bars: &BarStore,
    benchmark: &str,
    calendar: &dyn MarketCalendar,
    now_ns: i64,
) -> Option<RegimeReading> {
    let tz = market_tz(calendar.market());
    let today = local_datetime(now_ns, tz).date_naive();
    let dated: Vec<(NaiveDate, Bar)> = bars
        .completed(benchmark, Timeframe::D1)
        .filter(|bar| {
            bar.provenance.occurred_at_ns <= now_ns && bar.provenance.available_at_ns <= now_ns
        })
        .map(|bar| (local_datetime(bar.bar.ts_ns(), tz).date_naive(), *bar.bar))
        .collect();
    regime_of(&dated, today, calendar)
}

/// The forecast's sector strength of a §3-3 sector reading: the legacy
/// `normalize_sector_strength` of its rank; `None` when the instrument is
/// not ranked or no map was built.
pub fn sector_strength(reading: &SectorReading) -> Option<f64> {
    match reading {
        SectorReading::Rated {
            rank, n_sectors, ..
        } => normalize_rank_strength(*rank, *n_sectors),
        SectorReading::Unranked { .. } | SectorReading::NoMap { .. } => None,
    }
}
