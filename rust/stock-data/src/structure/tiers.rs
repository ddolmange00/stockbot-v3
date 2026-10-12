//! Structure tiers — the short, middle and long structure of one instrument
//! and how they line up (STR-32 §0-3 1, the `STRUCTURE.TIERS` kernel).
//!
//! A stock's regular session is 6.5 hours, so H4 is no natural unit: short =
//! M15, middle = H1, long = D1 (W1 standing in where D1 cannot decide). Each
//! tier is read off its own completed bars with the shared pivot table
//! ([`pivot_params`]), so a tier's pivots are the ones the level engine and
//! the zones see on that timeframe.
//!
//! # One tier ([`tier`])
//!
//! * **state** — the last two confirmed highs and lows: higher high and higher
//!   low = `UP`, lower (or equal) both = `DOWN`, mixed = `RANGE`; fewer than two
//!   of either = none, with the counts found (the fact names them).
//! * **strength** — the run of consecutive confirmed pivots, newest backward,
//!   each beyond the previous pivot of its kind in the state's direction
//!   (`pivot_run`, 0 for `RANGE`), and the slope of the 20-bar EMA of closes
//!   over [`SLOPE_BARS`] bars in parts per million (`slope_ppm`).
//! * **position** — the distance from the last close to the nearest zone
//!   wholly below it (S1) and wholly above it (R1) that is not broken, in ATRs
//!   of the tier's own timeframe; none without such a zone or an ATR.
//! * **last break** — the latest swing-depth break of structure of
//!   [`build_market_structure`] on the same pivots (`BOS`/`CHOCH`, `BULL`/`BEAR`).
//!
//! # Alignment ([`alignment`])
//!
//! Long-only reading of the three tiers [U, preregistered]: long `RANGE` =
//! `RANGE`; long `DOWN` = `COUNTER_TREND` (any long entry fights the long
//! tier); long `UP` with every present lower tier `UP` = `ALIGNED_UP`, with any
//! lower tier not `UP` = `PULLBACK_IN_UPTREND`. No long state = none. The tiers
//! that took part are returned beside it, so a reading on fewer tiers says so.
//!
//! Every number here is a statistic for display, ordering and the score's
//! components, measured before any weight (STR-32 §0-2); no gate reads it.

use serde::Serialize;

use crate::bar::{Bar, check_series, scale_factor};
use crate::error::KernelError;
use crate::indicators::{ema_series, wilder_atr};
use crate::structure::fvg::Bias;
use crate::structure::market_structure::{
    BreakKind, Depth, StructureParams, build_market_structure,
};
use crate::structure::swings::{PivotTimeframe, SwingKind, detect_confirmed_swings, pivot_params};
use crate::structure::zones::{ZoneParams, ZoneState, build_zones};

/// Rule label of the tiers.
pub const TIERS_RULE: &str = "structure-tiers.v0";
/// EMA window of a tier's slope.
pub const SLOPE_EMA: usize = 20;
/// Bars a tier's slope is measured over.
pub const SLOPE_BARS: usize = 5;
/// ATR period of a tier's S1/R1 distance.
pub const TIER_ATR_PERIOD: usize = 14;

/// A tier's structure state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum TierState {
    /// Higher high and higher low.
    Up,
    /// Lower (or equal) high and lower (or equal) low.
    Down,
    /// One higher, one not.
    Range,
}

impl TierState {
    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            TierState::Up => "UP",
            TierState::Down => "DOWN",
            TierState::Range => "RANGE",
        }
    }
}

/// One tier as of its last completed bar (module doc).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Tier {
    /// The timeframe read.
    pub tf: PivotTimeframe,
    /// The state, once two highs and two lows are confirmed.
    pub state: Option<TierState>,
    /// Confirmed highs found, at most 2.
    pub highs: usize,
    /// Confirmed lows found, at most 2.
    pub lows: usize,
    /// Consecutive pivots in the state's direction, newest backward.
    pub pivot_run: u32,
    /// 20-bar EMA slope over [`SLOPE_BARS`] bars, ppm; `None` while too short.
    pub slope_ppm: Option<i64>,
    /// Distance to the nearest zone below, in the tier's ATRs.
    pub s1_atr: Option<f64>,
    /// Distance to the nearest zone above, in the tier's ATRs.
    pub r1_atr: Option<f64>,
    /// The latest swing-depth break: its kind and direction.
    pub last_break: Option<(BreakKind, Bias)>,
}

/// The tier of `bars` (completed bars of `tf`, oldest first) — module doc.
pub fn tier(tf: PivotTimeframe, bars: &[Bar]) -> Result<Tier, KernelError> {
    check_series(bars)?;
    let params = pivot_params(tf);
    let swings = detect_confirmed_swings(bars, &params, None)?;
    let last_two = |kind: SwingKind| -> Vec<i64> {
        let mut prices: Vec<i64> = swings
            .iter()
            .rev()
            .filter(|s| s.swing.kind == kind)
            .take(2)
            .map(|s| s.swing.price.raw())
            .collect();
        prices.reverse();
        prices
    };
    let (highs, lows) = (last_two(SwingKind::High), last_two(SwingKind::Low));
    let state = match (highs.as_slice(), lows.as_slice()) {
        ([h0, h1], [l0, l1]) => Some(match (h1 > h0, l1 > l0) {
            (true, true) => TierState::Up,
            (false, false) => TierState::Down,
            _ => TierState::Range,
        }),
        _ => None,
    };
    // Newest backward: each pivot against the previous one of its kind.
    let mut pivot_run = 0_u32;
    if let Some(direction @ (TierState::Up | TierState::Down)) = state {
        let mut previous: [Option<i64>; 2] = [None, None];
        let mut steps: Vec<bool> = Vec::new();
        for confirmed in &swings {
            let slot = usize::from(confirmed.swing.kind == SwingKind::Low);
            let price = confirmed.swing.price.raw();
            if let Some(before) = previous[slot] {
                steps.push(match direction {
                    TierState::Up => price > before,
                    _ => price < before,
                });
            }
            previous[slot] = Some(price);
        }
        pivot_run =
            u32::try_from(steps.iter().rev().take_while(|step| **step).count()).unwrap_or(u32::MAX);
    }
    let closes: Vec<_> = bars.iter().map(Bar::close).collect();
    let ema = ema_series(&closes, SLOPE_EMA)?;
    let slope_ppm = match (
        ema.last().copied().flatten(),
        ema.len().checked_sub(SLOPE_BARS + 1),
    ) {
        (Some(now), Some(at)) => ema[at]
            .filter(|before| *before > 0.0)
            .map(|before| ((now - before) / before * 1e6).round() as i64),
        _ => None,
    };
    let (mut s1_atr, mut r1_atr) = (None, None);
    if let (Some(last), Some(atr)) = (bars.last(), wilder_atr(bars, TIER_ATR_PERIOD)?) {
        let unit = scale_factor(last.price_scale());
        let atr = atr.stat() * unit;
        if atr > 0.0 {
            let zones = build_zones(
                bars,
                None,
                Some(&ZoneParams {
                    swing: params,
                    ..ZoneParams::default()
                }),
            )?;
            let close = last.close().raw();
            s1_atr = zones
                .zones
                .iter()
                .filter(|zone| zone.state != ZoneState::Broken && zone.hi.raw() < close)
                .map(|zone| (close - zone.hi.raw()) as f64 / atr)
                .reduce(f64::min);
            r1_atr = zones
                .zones
                .iter()
                .filter(|zone| zone.state != ZoneState::Broken && zone.lo.raw() > close)
                .map(|zone| (zone.lo.raw() - close) as f64 / atr)
                .reduce(f64::min);
        }
    }
    let structure = build_market_structure(
        bars,
        None,
        bars.len(),
        Some(&StructureParams {
            swing: params,
            ..StructureParams::default()
        }),
    )?;
    let last_break = structure
        .breaks
        .iter()
        .rev()
        .find(|event| event.depth == Depth::Swing)
        .map(|event| (event.kind, event.direction));
    Ok(Tier {
        tf,
        state,
        highs: highs.len(),
        lows: lows.len(),
        pivot_run,
        slope_ppm,
        s1_atr,
        r1_atr,
        last_break,
    })
}

/// How the tiers line up (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Alignment {
    /// Long up, every present lower tier up.
    AlignedUp,
    /// Long up, a lower tier not up.
    PullbackInUptrend,
    /// Long down.
    CounterTrend,
    /// Long range.
    Range,
}

impl Alignment {
    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            Alignment::AlignedUp => "ALIGNED_UP",
            Alignment::PullbackInUptrend => "PULLBACK_IN_UPTREND",
            Alignment::CounterTrend => "COUNTER_TREND",
            Alignment::Range => "RANGE",
        }
    }
}

/// The alignment of the long tier (`d1`, `w1` standing in when D1 has no
/// state) with the present lower tiers, and the timeframes that took part,
/// longest first (module doc). `None` without a long state.
pub fn alignment(
    w1: Option<&Tier>,
    d1: Option<&Tier>,
    h1: Option<&Tier>,
    m15: Option<&Tier>,
) -> Option<(Alignment, Vec<PivotTimeframe>)> {
    let long = [d1, w1]
        .into_iter()
        .flatten()
        .find(|tier| tier.state.is_some())?;
    let long_state = long.state?;
    let lower: Vec<&Tier> = [h1, m15]
        .into_iter()
        .flatten()
        .filter(|tier| tier.state.is_some())
        .collect();
    let mut basis = vec![long.tf];
    basis.extend(lower.iter().map(|tier| tier.tf));
    let reading = match long_state {
        TierState::Range => Alignment::Range,
        TierState::Down => Alignment::CounterTrend,
        TierState::Up if lower.iter().all(|tier| tier.state == Some(TierState::Up)) => {
            Alignment::AlignedUp
        }
        TierState::Up => Alignment::PullbackInUptrend,
    };
    Some((reading, basis))
}
