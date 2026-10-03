//! One-session market breadth (advance/decline of the day's bars + top-N
//! market-cap concentration → a four-level health label) and the market-cap
//! Herfindahl index — the Rust port of
//! `stockbot/market_data/market_context/market_breadth.py` (`compute_market_breadth`)
//! and `krx_breadth_provider._hhi`.
//!
//! The multi-session internals (moving-average shares, 52-week highs/lows,
//! smoothed A/D) are [`crate::breadth`]; this module is the single-snapshot half
//! the KR market context reads beside them. Same honesty rules as the original:
//!
//! * a member with a non-finite or non-positive open/close is not counted on
//!   A/D; a non-finite or non-positive cap is not counted on concentration;
//! * fewer than `min_members` usable members, or a session with no advance and
//!   no decline at all (a flat or pre-open input), is no snapshot (`None`), never
//!   a fabricated `WEAK`;
//! * no usable cap = concentration `None` (unmeasurable), never `0.0`.
//!
//! Float discipline is CPython's: sums are the built-in `sum()` (Neumaier
//! compensated, [`crate::breadth::sum_py`]), rounding is `round(x, n)` on the
//! decimal expansion ([`crate::breadth::round_py`]), and the health verdict reads
//! the **unrounded** ratio and concentration, as the original does.
//!
//! Sources: `stockbot/market_data/market_context/market_breadth.py`,
//! `stockbot/markets/kr/sources/krx_breadth_provider.py` (`_hhi`).

use crate::breadth::{round_py, sum_py};
use crate::error::KernelError;

/// Thresholds — the Python `MarketBreadthParams` (V2 `BreadthEngine` constants).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarketBreadthParams {
    ad_strong: f64,
    ad_normal: f64,
    ad_weak: f64,
    top_n_concentration: usize,
    concentration_pct_max: f64,
    min_members: usize,
}

impl MarketBreadthParams {
    /// Builds parameters, refusing what the Python `__post_init__` refuses.
    pub fn new(
        ad_strong: f64,
        ad_normal: f64,
        ad_weak: f64,
        top_n_concentration: usize,
        concentration_pct_max: f64,
        min_members: usize,
    ) -> Result<MarketBreadthParams, KernelError> {
        if !(0.0 < ad_weak && ad_weak < ad_normal && ad_normal < ad_strong) {
            return Err(KernelError::InvalidParameter {
                name: "ad_weak/ad_normal/ad_strong",
                reason: "require 0 < ad_weak < ad_normal < ad_strong".to_string(),
            });
        }
        if top_n_concentration < 1 {
            return Err(KernelError::InvalidParameter {
                name: "top_n_concentration",
                reason: "must be >= 1".to_string(),
            });
        }
        if !(concentration_pct_max > 0.0 && concentration_pct_max <= 100.0) {
            return Err(KernelError::InvalidParameter {
                name: "concentration_pct_max",
                reason: "must be in (0, 100]".to_string(),
            });
        }
        if min_members < 1 {
            return Err(KernelError::InvalidParameter {
                name: "min_members",
                reason: "must be >= 1".to_string(),
            });
        }
        Ok(MarketBreadthParams {
            ad_strong,
            ad_normal,
            ad_weak,
            top_n_concentration,
            concentration_pct_max,
            min_members,
        })
    }

    /// Members a snapshot needs.
    pub const fn min_members(&self) -> usize {
        self.min_members
    }
}

impl Default for MarketBreadthParams {
    /// `2.0 / 1.2 / 0.8`, top 10, `40 %`, 20 members — the Python defaults.
    fn default() -> MarketBreadthParams {
        MarketBreadthParams {
            ad_strong: 2.0,
            ad_normal: 1.2,
            ad_weak: 0.8,
            top_n_concentration: 10,
            concentration_pct_max: 40.0,
            min_members: 20,
        }
    }
}

/// One member's inputs for the session: its bar's open and close and its market
/// cap (currency units; non-finite = unknown).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BreadthMember {
    /// Session open.
    pub open: f64,
    /// Session close.
    pub close: f64,
    /// Market cap; `NaN` when unknown.
    pub market_cap: f64,
}

/// The four-level label — `BreadthHealth`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BreadthHealth {
    /// A/D at or above `ad_strong`.
    Strong,
    /// A/D at or above `ad_normal`.
    Normal,
    /// A/D at or below `ad_weak`, or between weak and normal.
    Weak,
    /// Top-heavy (concentration at or above the cap) with sub-normal A/D.
    Deteriorating,
}

impl BreadthHealth {
    /// The Python literal.
    pub const fn code(self) -> &'static str {
        match self {
            BreadthHealth::Strong => "STRONG",
            BreadthHealth::Normal => "NORMAL",
            BreadthHealth::Weak => "WEAK",
            BreadthHealth::Deteriorating => "DETERIORATING",
        }
    }
}

/// `MarketBreadthSnapshot`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarketBreadthSnapshot {
    /// Members closing above their open.
    pub advance_count: usize,
    /// Members closing below their open.
    pub decline_count: usize,
    /// Members closing at their open.
    pub unchanged_count: usize,
    /// `adv / dec` (or `adv` when nothing declined), rounded to 3 decimals.
    pub advance_decline_ratio: f64,
    /// Top-N cap share in percent, rounded to 2 decimals; `None` = no usable cap.
    pub top_n_concentration_pct: Option<f64>,
    /// The same share unrounded — what the label read (a store that keeps only the rounded
    /// value cannot re-derive the label within `0.005` of the cut).
    pub top_n_concentration_exact: Option<f64>,
    /// Members counted on A/D.
    pub member_count: usize,
    /// The label.
    pub health: BreadthHealth,
}

impl MarketBreadthSnapshot {
    /// `health == STRONG`.
    pub fn is_bullish(&self) -> bool {
        self.health == BreadthHealth::Strong
    }

    /// `health in (WEAK, DETERIORATING)`.
    pub fn is_bearish(&self) -> bool {
        matches!(
            self.health,
            BreadthHealth::Weak | BreadthHealth::Deteriorating
        )
    }
}

/// `_classify_health` — top-heavy override first, then the A/D cuts. Reads the
/// unrounded ratio and concentration.
pub fn classify_health(
    ad_ratio: f64,
    concentration_pct: Option<f64>,
    params: &MarketBreadthParams,
) -> BreadthHealth {
    if concentration_pct.is_some_and(|c| c >= params.concentration_pct_max)
        && ad_ratio < params.ad_normal
    {
        return BreadthHealth::Deteriorating;
    }
    if ad_ratio >= params.ad_strong {
        return BreadthHealth::Strong;
    }
    if ad_ratio <= params.ad_weak {
        return BreadthHealth::Weak;
    }
    if ad_ratio >= params.ad_normal {
        return BreadthHealth::Normal;
    }
    BreadthHealth::Weak
}

/// `compute_market_breadth`. Concentration reads every member's cap (also of a
/// member left off A/D), largest first, as the original's `sorted(..., reverse=True)`.
pub fn compute_market_breadth(
    members: &[BreadthMember],
    params: &MarketBreadthParams,
) -> Option<MarketBreadthSnapshot> {
    let (mut adv, mut dec, mut unc) = (0usize, 0usize, 0usize);
    for m in members {
        if !(m.open.is_finite() && m.close.is_finite()) || m.open <= 0.0 || m.close <= 0.0 {
            continue;
        }
        if m.close > m.open {
            adv += 1;
        } else if m.close < m.open {
            dec += 1;
        } else {
            unc += 1;
        }
    }
    let usable = adv + dec + unc;
    if usable < params.min_members || (adv == 0 && dec == 0) {
        return None;
    }
    let ad_ratio = if dec > 0 {
        adv as f64 / dec as f64
    } else {
        adv as f64
    };
    let mut caps: Vec<f64> = members
        .iter()
        .map(|m| m.market_cap)
        .filter(|c| c.is_finite() && *c > 0.0)
        .collect();
    // Python's `sorted(..., reverse=True)` is a stable descending sort; equal caps
    // are indistinguishable floats, so the tie order cannot change a sum.
    caps.sort_by(|a, b| b.total_cmp(a));
    let total = sum_py(&caps);
    let concentration = if !caps.is_empty() && total > 0.0 {
        let top = sum_py(&caps[..caps.len().min(params.top_n_concentration)]);
        Some(top / total * 100.0)
    } else {
        None
    };
    let health = classify_health(ad_ratio, concentration, params);
    Some(MarketBreadthSnapshot {
        advance_count: adv,
        decline_count: dec,
        unchanged_count: unc,
        advance_decline_ratio: round_py(ad_ratio, 3),
        top_n_concentration_pct: concentration.map(|c| round_py(c, 2)),
        top_n_concentration_exact: concentration,
        member_count: usable,
        health,
    })
}

/// `_hhi` — the market-cap Herfindahl index `sum(share²)` over the usable caps,
/// in the order given, rounded to 6 decimals; `None` when no cap is usable (`0.0`
/// would claim a perfectly spread market).
pub fn concentration_hhi(caps: &[f64]) -> Option<f64> {
    let usable: Vec<f64> = caps
        .iter()
        .copied()
        .filter(|c| c.is_finite() && *c > 0.0)
        .collect();
    let total = sum_py(&usable);
    if usable.is_empty() || total <= 0.0 {
        return None;
    }
    let squares: Vec<f64> = usable
        .iter()
        .map(|cap| {
            let share = cap / total;
            share * share
        })
        .collect();
    Some(round_py(sum_py(&squares), 6))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(open: f64, close: f64, cap: f64) -> BreadthMember {
        BreadthMember {
            open,
            close,
            market_cap: cap,
        }
    }

    #[test]
    fn flat_or_thin_input_is_no_snapshot() {
        let p = MarketBreadthParams::default();
        assert!(compute_market_breadth(&vec![m(10.0, 10.0, 1.0); 30], &p).is_none());
        assert!(compute_market_breadth(&vec![m(10.0, 11.0, 1.0); 19], &p).is_none());
    }

    #[test]
    fn no_cap_is_unmeasurable_not_zero() {
        let p = MarketBreadthParams::default();
        let snap = compute_market_breadth(&vec![m(10.0, 11.0, f64::NAN); 25], &p).unwrap();
        assert_eq!(snap.top_n_concentration_pct, None);
        assert_eq!(snap.health, BreadthHealth::Strong);
        assert_eq!(concentration_hhi(&[f64::NAN, -1.0]), None);
        assert_eq!(concentration_hhi(&[1.0, 1.0]), Some(0.5));
    }
}
