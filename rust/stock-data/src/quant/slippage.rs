//! Depth/size-aware slippage and the ADV participation cap — the Rust port of
//! `stockbot/shared/quant/slippage.py`.
//!
//! [`crate::cost`] charges a **flat** per-side slippage: right for a small order
//! in a liquid name, wrong for a large one, because a bigger order walks deeper
//! into the book. This module adds the size-aware term without touching the flat
//! model, so a caller that knows the order's notional and the name's liquidity
//! can get a slippage that grows with the participation ratio.
//!
//! Model (the impact terms of V2 `utils/slippage_model.py`):
//!
//! * **half-spread** — crossing the bid/ask costs `spread/2`, size-independent;
//! * **Almgren-Chriss taker impact** — a fixed bps for being the aggressor;
//! * **Bouchaud square-root law** — `Y · σ_bps · sqrt(notional / ADV)`, the one
//!   size-dependent term. Doubling size raises impact by `sqrt(2)`, not `2x`.
//!
//! The total is monotone non-decreasing in order size, which is the whole point
//! of the model. Commission and 증권거래세 stay in [`crate::cost`] so the two
//! never double-count.
//!
//! Float discipline: everything here is a **rate** (bps) or a **ratio**, so
//! `f64` is the contract type (`IMP-CODE-RULES.md` §3). Nothing in this module
//! produces a price or a quantity. Notional and ADV are floats for the same
//! reason Python has them as floats — they are the *statistical* liquidity
//! inputs of a bps estimate, not ledger money.
//!
//! Naming: Python spells the notional fields `*_krw`. The arithmetic is
//! currency-neutral (it only ever divides notional by ADV), so the suffix is
//! dropped here — the caller supplies both figures in one currency, whichever
//! it is.

use serde::Serialize;

use crate::error::KernelError;

/// Bouchaud square-root-law coefficient (dimensionless), V2 default.
pub const DEFAULT_BOUCHAUD_Y: f64 = 0.5;
/// Almgren-Chriss temporary taker impact in bps, V2 default.
pub const DEFAULT_TAKER_IMPACT_BPS: f64 = 1.0;
/// Default ADV participation ceiling, in **percent** (1.0 = 1% of ADV).
///
/// The ceiling is low on purpose: impact scales with `sqrt(participation)`, so
/// capping participation is the dominant lever (1% at σ = 200 bps is ~10 bps).
pub const DEFAULT_MAX_PARTICIPATION_PCT: f64 = 1.0;

/// Refuses a non-finite or negative rate/size (`_finite_nonneg`).
fn check_nonneg(name: &'static str, v: f64) -> Result<(), KernelError> {
    if !(v.is_finite() && v >= 0.0) {
        return Err(KernelError::InvalidParameter {
            name,
            reason: format!("must be finite >= 0, got {v}"),
        });
    }
    Ok(())
}

/// Coefficients of the depth/size-aware slippage model.
///
/// Both fields are finite and non-negative by construction; the fields are
/// private so a struct literal cannot bypass [`SizeAwareSlippageModel::new`].
#[derive(Copy, Clone, Debug, PartialEq, Serialize)]
pub struct SizeAwareSlippageModel {
    bouchaud_y: f64,
    taker_impact_bps: f64,
}

impl SizeAwareSlippageModel {
    /// Builds a model, refusing a non-finite or negative coefficient.
    ///
    /// # Errors
    ///
    /// [`KernelError::InvalidParameter`] naming the offending coefficient.
    pub fn new(bouchaud_y: f64, taker_impact_bps: f64) -> Result<Self, KernelError> {
        check_nonneg("bouchaud_y", bouchaud_y)?;
        check_nonneg("taker_impact_bps", taker_impact_bps)?;
        Ok(SizeAwareSlippageModel {
            bouchaud_y,
            taker_impact_bps,
        })
    }

    /// Square-root-law coefficient.
    pub const fn bouchaud_y(&self) -> f64 {
        self.bouchaud_y
    }

    /// Taker impact in bps.
    pub const fn taker_impact_bps(&self) -> f64 {
        self.taker_impact_bps
    }
}

impl Default for SizeAwareSlippageModel {
    /// `DEFAULT_SIZE_AWARE_SLIPPAGE` in Python — the V2 coefficients, which
    /// satisfy the invariants by inspection, so no fallible path is needed.
    fn default() -> Self {
        SizeAwareSlippageModel {
            bouchaud_y: DEFAULT_BOUCHAUD_Y,
            taker_impact_bps: DEFAULT_TAKER_IMPACT_BPS,
        }
    }
}

/// Bouchaud square-root market impact in bps:
/// `coefficient · sigma_daily_bps · sqrt(notional / adv)`.
///
/// `notional` is the order value in the same currency as `adv`, the average
/// daily traded value. The result is `0` at zero notional and rises concavely
/// with the participation ratio.
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] when `notional`, `sigma_daily_bps` or
/// `coefficient` is not finite `>= 0`, or `adv` is not finite `> 0` — a
/// non-positive ADV is undefined liquidity, so it fails loud rather than
/// dividing by zero.
pub fn square_root_impact_bps(
    notional: f64,
    adv: f64,
    sigma_daily_bps: f64,
    coefficient: f64,
) -> Result<f64, KernelError> {
    check_nonneg("notional", notional)?;
    if !(adv.is_finite() && adv > 0.0) {
        return Err(KernelError::InvalidParameter {
            name: "adv",
            reason: format!("must be finite > 0, got {adv}"),
        });
    }
    check_nonneg("sigma_daily_bps", sigma_daily_bps)?;
    check_nonneg("coefficient", coefficient)?;
    let participation = notional / adv;
    Ok(coefficient * sigma_daily_bps * participation.sqrt())
}

/// Per-side slippage in bps that grows with order size relative to liquidity.
///
/// `half-spread + taker impact + Bouchaud sqrt impact` for a market order. A
/// **limit** order (`is_market_order = false`) provides liquidity rather than
/// removing it, so it pays neither impact term — only the half-spread, charged
/// as a conservative reference. That branch returns before the liquidity inputs
/// are validated, exactly as in Python: a limit order's slippage does not depend
/// on them, so demanding them would refuse a call the model can answer.
///
/// Additive to, and non-overlapping with, the commission and tax in
/// [`crate::cost`].
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] on a malformed `spread_bps`, or — market
/// orders only — on the inputs [`square_root_impact_bps`] refuses.
pub fn size_aware_slippage_bps(
    notional: f64,
    adv: f64,
    sigma_daily_bps: f64,
    spread_bps: f64,
    is_market_order: bool,
    model: &SizeAwareSlippageModel,
) -> Result<f64, KernelError> {
    check_nonneg("spread_bps", spread_bps)?;
    let half_spread = spread_bps / 2.0;
    if !is_market_order {
        return Ok(half_spread);
    }
    let impact = model.taker_impact_bps
        + square_root_impact_bps(notional, adv, sigma_daily_bps, model.bouchaud_y)?;
    Ok(half_spread + impact)
}

// ── ADV participation cap ────────────────────────────────────────────────────

/// Why [`compute_liquidity_cap`] returned the notional it did.
///
/// Python carries a one-element `reason_codes` tuple; the code strings are
/// preserved verbatim by [`LiquidityCapReason::code`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum LiquidityCapReason {
    /// The participation ceiling bound — the order was reduced.
    ParticipationCapped,
    /// The requested notional was already inside the ceiling.
    LiquidityOk,
}

impl LiquidityCapReason {
    /// Every variant, in declaration order.
    pub const ALL: [LiquidityCapReason; 2] = [
        LiquidityCapReason::ParticipationCapped,
        LiquidityCapReason::LiquidityOk,
    ];

    /// Stable contract string — the exact token the Python tuple holds.
    pub const fn code(self) -> &'static str {
        match self {
            LiquidityCapReason::ParticipationCapped => "participation_capped",
            LiquidityCapReason::LiquidityOk => "liquidity_ok",
        }
    }
}

/// Liquidity-based order-notional cap (small-cap protection).
#[derive(Copy, Clone, Debug, PartialEq, Serialize)]
pub struct LiquidityCap {
    capped_notional: f64,
    participation_ratio: f64,
    impact_bps_estimate: Option<f64>,
    reason: LiquidityCapReason,
}

impl LiquidityCap {
    /// `min(base_notional, adv · max_participation_pct / 100)`.
    pub const fn capped_notional(&self) -> f64 {
        self.capped_notional
    }

    /// `base_notional / adv` — the **requested** participation, not the capped
    /// one, so the caller can see how far over the ceiling the request was.
    pub const fn participation_ratio(&self) -> f64 {
        self.participation_ratio
    }

    /// Square-root-law impact of the *capped* notional, when `sigma_daily_bps`
    /// was supplied. Diagnostic only — nothing weights a decision by it, and
    /// absent stays absent rather than becoming `0`.
    pub const fn impact_bps_estimate(&self) -> Option<f64> {
        self.impact_bps_estimate
    }

    /// Whether the ceiling bound.
    pub const fn reason(&self) -> LiquidityCapReason {
        self.reason
    }
}

/// Caps an order notional at a share of ADV.
///
/// `max_participation_pct` is a **percent** (`1.0` = 1% of ADV). When
/// `sigma_daily_bps` is supplied, the capped notional's square-root-law impact
/// is estimated and carried as a diagnostic axis.
///
/// The cap is computed as `adv * (pct / 100)` rather than `adv * pct / 100` so a
/// huge ADV cannot overflow on the way through, and a non-finite product is
/// refused instead of silently becoming an unbounded ceiling.
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] when `base_notional` is not finite `>= 0`,
/// `adv` or `max_participation_pct` is not finite `> 0`, the ceiling overflows,
/// or a supplied `sigma_daily_bps` is not finite `>= 0`.
pub fn compute_liquidity_cap(
    base_notional: f64,
    adv: f64,
    max_participation_pct: f64,
    sigma_daily_bps: Option<f64>,
) -> Result<LiquidityCap, KernelError> {
    check_nonneg("base_notional", base_notional)?;
    if !(adv.is_finite() && adv > 0.0) {
        return Err(KernelError::InvalidParameter {
            name: "adv",
            reason: format!("must be finite > 0 (liquidity undefined otherwise), got {adv}"),
        });
    }
    if !(max_participation_pct.is_finite() && max_participation_pct > 0.0) {
        return Err(KernelError::InvalidParameter {
            name: "max_participation_pct",
            reason: format!("must be finite > 0, got {max_participation_pct}"),
        });
    }

    let cap = adv * (max_participation_pct / 100.0);
    if !cap.is_finite() {
        return Err(KernelError::InvalidParameter {
            name: "max_participation_pct",
            reason: format!(
                "liquidity cap overflow (non-finite): adv={adv}, pct={max_participation_pct}"
            ),
        });
    }
    let capped = base_notional.min(cap);
    let participation = base_notional / adv;
    // Strict: any real reduction is reported as capped, with no epsilon slack.
    let reason = if capped < base_notional {
        LiquidityCapReason::ParticipationCapped
    } else {
        LiquidityCapReason::LiquidityOk
    };

    let impact = match sigma_daily_bps {
        None => None,
        Some(sigma) => {
            check_nonneg("sigma_daily_bps", sigma)?;
            Some(square_root_impact_bps(
                capped,
                adv,
                sigma,
                DEFAULT_BOUCHAUD_Y,
            )?)
        }
    };

    Ok(LiquidityCap {
        capped_notional: capped,
        participation_ratio: participation,
        impact_bps_estimate: impact,
        reason,
    })
}
