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
//! A window that reaches a session of the benchmark whose daily row was
//! refused (`bars.rs`, "Refused sessions") gives no regime
//! ([`WindowRefusal::Refused`]): the store reads the benchmark only after that
//! session, and a window read without it is not the window.
//!
//! The flow axis is absent: the legacy read the foreign-investor flow from a
//! desk snapshot file the Python surface wrote, which the runner has no PIT
//! reading of, and `STRATEGY.md` §9 holds KR 수급 at CONFIRMATORY (weight 0).
//! Its only effect was demoting a `bull` to `sideways`; absent, it demotes
//! nothing (the legacy's own fail-open).
//!
//! KR only. The legacy US manage path passed no regime, and the volatility
//! kernel's absolute fallback is defined for KOSPI alone — a US manage regime
//! is a definition the canon does not have (`NOT_READY`, the owner's).
//!
//! The US **sizing** axes read a regime basis per instrument instead (대표님
//! 2026-10-06, `regime_basis.rs`): [`basis_regime_of`] — this window, floor,
//! stale rule, trend kernel and realized volatility over the basis's bars,
//! without the volatility label. The trend vote's thresholds (SMA200 distance
//! 1 %, SMA50/200 spread 0.5 %, SMA200 slope 0.5 %, 63-day return 3 %,
//! Donchian 0.66 / 0.34, ADX14 20) are relative to the series, none a KOSPI
//! level.
//!
//! # Boards
//!
//! Where the deployment names board benchmarks (SB-56, `runner.derivations.board_benchmarks`
//! — KR: KOSPI → the KOSPI index, KOSDAQ → the KOSDAQ index), a KR instrument's manage regime
//! and its §5-3 `regime_mult` / `vol_mult` read its own listing board's index, as its relative
//! strength and its `REGIME.COMPOSITE` do (`runner.rs` `regime_index`, `derive_regime.rs`
//! "Boards"; lead 6e 2026-10-14: one decision chain reads one regime): the same window, floor,
//! stale rule and kernels over that index's completed `D1` bars, the volatility label on the
//! rule without absolute cuts unless the index is the KOSPI benchmark ([`regime_of_on`]). A
//! name whose board is not stated reads no regime — never the KOSPI one in its place.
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
use stock_data::bar::{Bar, to_f64};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::indicators::wilder_rsi;
use stock_data::quant::risk_sizer::average_daily_turnover;
use stock_data::regime::{
    Board, TrendState, VolatilityState, compute_trend_state, compute_volatility_state,
    effective_manage_regime,
};
use stock_data::sector_rs::normalize_rank_strength;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_domain::quality::Quality;
use stock_position::policies::forecast::ForecastRegime;
use stock_strategy::candidate_grade::SectorReading;

use super::BarStore;
use super::daily_values::{DailyValueBook, filled};

// The window a benchmark's daily bars give a decision — its floor, its stale rule, the
// realized volatility — is the feature layer's (FEAT-SCORE-READINGS design §11 ③), read here
// as it was written here before it moved.
use stock_features::regime_window::window_of;
pub use stock_features::regime_window::{
    BasisRegime, REGIME_MIN_BARS, REGIME_WINDOW_DAYS, WindowRefusal, basis_regime_of,
    realized_vol_annual_pct,
};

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
/// volatility label, each `None` when its kernel could not decide, and the
/// index's realized volatility.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RegimeReading {
    /// `compute_trend_state` over the window.
    pub trend: Option<TrendState>,
    /// `compute_volatility_state` over the window, on the index's board rule (KOSPI's for the
    /// KR benchmark; module doc, "Boards").
    pub volatility: Option<VolatilityState>,
    /// [`realized_vol_annual_pct`] of the window's closes — the legacy
    /// `KospiRegime.realized_vol_annual_pct`, which the entry handed the
    /// `STRATEGY.md` §5-3 `vol_mult` as `kospi_realized_vol_pct`.
    pub realized_vol_annual_pct: Option<f64>,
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
    regime_of_on(bars, today, calendar, Board::Kospi)
}

/// [`regime_of`] with the volatility label on `board`'s rule (module doc, "Boards"): a KR
/// instrument's board index other than the KOSPI benchmark is read without the absolute cuts
/// (`Board::Kosdaq` — the cuts are the KOSPI index's).
pub fn regime_of_on(
    bars: &[(NaiveDate, Bar)],
    today: NaiveDate,
    calendar: &dyn MarketCalendar,
    board: Board,
) -> Option<RegimeReading> {
    let (window, _) = window_of(bars, today, calendar).ok()?;
    let trend = compute_trend_state(&window)
        .ok()
        .flatten()
        .map(|(state, _)| state);
    let volatility = compute_volatility_state(&window, board)
        .ok()
        .flatten()
        .map(|(state, _)| state);
    let closes: Vec<f64> = window.iter().map(|bar| to_f64(bar.close())).collect();
    Some(RegimeReading {
        trend,
        volatility,
        realized_vol_annual_pct: realized_vol_annual_pct(&closes),
    })
}

/// The regime a decision at `now_ns` reads from the completed `D1` bars of
/// `benchmark` knowable by then (module doc).
pub fn benchmark_regime(
    bars: &BarStore,
    benchmark: &str,
    calendar: &dyn MarketCalendar,
    now_ns: i64,
) -> Option<RegimeReading> {
    benchmark_regime_on(bars, benchmark, calendar, now_ns, Board::Kospi)
}

/// [`benchmark_regime`] of the index `benchmark` with its volatility on `board`'s rule
/// ([`regime_of_on`]; module doc, "Boards").
pub fn benchmark_regime_on(
    bars: &BarStore,
    benchmark: &str,
    calendar: &dyn MarketCalendar,
    now_ns: i64,
    board: Board,
) -> Option<RegimeReading> {
    let (dated, today) = benchmark_bars(bars, benchmark, calendar, now_ns);
    if refused_in_window(bars, benchmark, today).is_some() {
        return None;
    }
    regime_of_on(&dated, today, calendar, board)
}

/// The same bars as [`benchmark_regime`], read as a regime basis
/// ([`basis_regime_of`]: the window's size and as-of, and why it is refused)
/// — the KR basis's evidence on the capital link (`regime_basis.rs`). Its
/// trend and realized volatility are [`benchmark_regime`]'s, step for step.
pub fn benchmark_basis(
    bars: &BarStore,
    benchmark: &str,
    calendar: &dyn MarketCalendar,
    now_ns: i64,
) -> Result<BasisRegime, WindowRefusal> {
    let (dated, today) = benchmark_bars(bars, benchmark, calendar, now_ns);
    if let Some(session) = refused_in_window(bars, benchmark, today) {
        let earliest = today - Duration::days(REGIME_WINDOW_DAYS);
        return Err(WindowRefusal::Refused {
            bars: dated
                .iter()
                .filter(|(date, _)| *date >= earliest && *date < today)
                .count(),
            session,
        });
    }
    basis_regime_of(&dated, today, calendar)
}

/// The newest session of `benchmark` the store holds refused in the regime
/// window of `today` (`[today - 420 days, today)`).
fn refused_in_window(bars: &BarStore, benchmark: &str, today: NaiveDate) -> Option<NaiveDate> {
    let earliest = today - Duration::days(REGIME_WINDOW_DAYS);
    bars.refused_sessions(benchmark)
        .map(|(session, _)| session)
        .filter(|session| *session >= earliest && *session < today)
        .max()
}

/// `benchmark`'s completed `D1` bars knowable at `now_ns`, each with its
/// market-local session date, and that market-local date.
fn benchmark_bars(
    bars: &BarStore,
    benchmark: &str,
    calendar: &dyn MarketCalendar,
    now_ns: i64,
) -> (Vec<(NaiveDate, Bar)>, NaiveDate) {
    let tz = market_tz(calendar.market());
    let today = local_datetime(now_ns, tz).date_naive();
    let dated: Vec<(NaiveDate, Bar)> = bars
        .completed(benchmark, Timeframe::D1)
        .filter(|bar| {
            bar.provenance.occurred_at_ns <= now_ns && bar.provenance.available_at_ns <= now_ns
        })
        .map(|bar| (local_datetime(bar.bar.ts_ns(), tz).date_naive(), *bar.bar))
        .collect();
    (dated, today)
}

/// Completed daily closes the indicator RSI reads: the legacy indicator feed
/// asked KIS for the daily chart of the 80 calendar days before the trading
/// date (`kis_indicator_feed._FETCH_CALENDAR_DAYS`) and dropped today's bar.
pub const RSI_LOOKBACK_DAYS: i64 = 80;
/// Wilder RSI period (`kis_indicator_feed` `rsi_period`).
pub const RSI_PERIOD: usize = 14;
/// A daily baseline whose newest completed bar is older than this many
/// calendar days is stale and reads as no RSI
/// (`kis_indicator_feed` `max_bar_staleness_days`).
pub const RSI_MAX_STALENESS_DAYS: i64 = 6;

/// Sessions the legacy participation ceiling averaged
/// (`risk_sizer.average_daily_turnover`'s `window`).
pub const ADV_WINDOW: usize = 20;

/// The legacy indicator feed's daily baseline (`kis_indicator_feed._baseline`)
/// of `instrument` at `now`: the completed daily bars of the
/// [`RSI_LOOKBACK_DAYS`] calendar days before today (today's bar never),
/// knowable at `now`, decidable (`HEALTHY`/`DEGRADED`) and on `price_scale`,
/// oldest first; `None` when there is none or the newest is older than
/// [`RSI_MAX_STALENESS_DAYS`] (the feed's stale baseline, which sizes nothing).
pub fn indicator_baseline(
    bars: &BarStore,
    instrument: &str,
    market: MarketId,
    price_scale: u8,
    now: i64,
) -> Option<Vec<Bar>> {
    let tz = market_tz(market);
    let today = local_datetime(now, tz).date_naive();
    let earliest = today - Duration::days(RSI_LOOKBACK_DAYS);
    let daily: Vec<(NaiveDate, Bar)> = bars
        .completed(instrument, Timeframe::D1)
        .filter(|bar| {
            bar.provenance.occurred_at_ns <= now
                && bar.provenance.available_at_ns <= now
                && matches!(bar.provenance.quality, Quality::Healthy | Quality::Degraded)
                && bar.bar.price_scale() == price_scale
        })
        .map(|bar| (local_datetime(bar.bar.ts_ns(), tz).date_naive(), *bar.bar))
        .filter(|(date, _)| *date < today && *date >= earliest)
        .collect();
    let (last, _) = daily.last()?;
    if (today - *last).num_days() > RSI_MAX_STALENESS_DAYS {
        return None;
    }
    Some(daily.into_iter().map(|(_, bar)| bar).collect())
}

/// The legacy indicator feed's daily RSI (`kis_indicator_feed.get_rsi`) of
/// `instrument` at `now`: Wilder RSI(14) of the closes of its
/// [`indicator_baseline`]; `None` without one, with fewer than 15 closes, or
/// when its window reaches a refused session (`bars.rs`, "Refused sessions").
/// One reading for the exit forecast's momentum axis and the `STRATEGY.md`
/// §5-3 `overheat_mult` (the legacy entry's `rt.indicators.get_rsi(symbol)`).
pub fn indicator_rsi(
    bars: &BarStore,
    instrument: &str,
    market: MarketId,
    price_scale: u8,
    now: i64,
) -> Option<f64> {
    // The RSI smooths over the whole baseline: one that reaches a refused
    // session (`bars.rs`, "Refused sessions") is not the baseline. The ADV
    // reads only its last sessions, which the store's suffix already keeps
    // after the refused one, or too few.
    let today = local_datetime(now, market_tz(market)).date_naive();
    let earliest = today - Duration::days(RSI_LOOKBACK_DAYS);
    if bars
        .refused_sessions(instrument)
        .any(|(session, _)| session >= earliest && session < today)
    {
        return None;
    }
    let baseline = indicator_baseline(bars, instrument, market, price_scale, now)?;
    let closes: Vec<Price> = baseline.iter().map(Bar::close).collect();
    wilder_rsi(&closes, RSI_PERIOD).ok().flatten()
}

/// The `STRATEGY.md` §6 참여율 denominator of `instrument` at `now`: the
/// [`ADV_WINDOW`]-session average traded value of its [`indicator_baseline`]
/// (`order_loop._avg_turnover_krw` = `average_daily_turnover(get_completed_bars
/// (…))` — the reported traded value of a session where the bar carries one,
/// `close × volume` otherwise), in the instrument's currency; `None` without
/// a baseline or with fewer than [`ADV_WINDOW`] sessions in it (the legacy
/// `NaN`: not clipped, stamped `adv_absent`).
///
/// A bar of a trade without its reported value takes the official value
/// observed beside it and knowable at `now` (`daily_values.rs`, the US
/// universe floors' reading) before `close × volume` stands in for it. The
/// baseline is taken first and filled after: a filled bar may sit on a finer
/// grid, and the RSI's baseline keeps one price scale.
pub fn indicator_adv(
    bars: &BarStore,
    values: &DailyValueBook,
    instrument: &str,
    market: MarketId,
    price_scale: u8,
    now: i64,
) -> Option<f64> {
    let tz = market_tz(market);
    let baseline: Vec<Bar> = indicator_baseline(bars, instrument, market, price_scale, now)?
        .into_iter()
        .map(|bar| {
            let session = local_datetime(bar.ts_ns(), tz).date_naive();
            values
                .value(market, instrument, session, now)
                .and_then(|value| filled(&bar, &value))
                .unwrap_or(bar)
        })
        .collect();
    average_daily_turnover(&baseline, ADV_WINDOW).value()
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
