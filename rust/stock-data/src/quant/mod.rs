//! Pure quant kernels — the Rust port of `stockbot/shared/quant/`.
//!
//! Everything under this module is `input -> output` with no I/O, no clock and
//! no env read. The Python originals are measurement and geometry primitives:
//! they report, they do not decide, and the port keeps that posture.
//!
//! * [`numeric`] — finite guards, exact summation, `Φ⁻¹` (`_numeric.py`);
//! * [`risk_metrics`] — VaR/CVaR, drawdown, de-risk throttle, R multiple;
//! * [`slippage`] — square-root impact and the ADV participation cap;
//! * [`setup_geometry`] — ATR stop floor and the plan-coordinate fingerprint;
//! * [`risk_sizer`] — tier ATR stop, risk-budget quantity and the eight-axis
//!   size multiplier (arithmetic only: it applies the budget, it does not
//!   decide to trade);
//! * [`trade_attribution`], [`limit_reaper`], [`candidate_grade`] — the rest of
//!   the package;
//! * [`multiple_testing`], [`stratified`] — the binomial tail, BH/BHY q-values
//!   and the exact stratified 2×2 test of the tag-edge measurement
//!   (`stockbot/learning/{multiple_testing,stratified_test}.py`).
//!
//! Float discipline (`plan/impl/IMP-CODE-RULES.md` §3): statistics, ratios,
//! rates and probabilities are `f64`; anything that is a price stays an
//! integer-tick `Fixed`.

pub mod candidate_grade;
pub mod limit_reaper;
pub mod multiple_testing;
pub mod numeric;
pub mod risk_metrics;
pub mod risk_sizer;
pub mod setup_geometry;
pub mod slippage;
pub mod stratified;
pub mod trade_attribution;

pub use numeric::{check_returns, erf, fmean, fsum, norm_ppf, stdev};
pub use risk_metrics::{
    MIN_TAIL_OBS, ThrottleRegime, ThrottleState, VarMethod, conditional_value_at_risk,
    drawdown_throttle, max_drawdown, norm_cdf, norm_pdf, percentile_linear, returns_to_equity,
    unrealized_r_multiple, value_at_risk,
};
pub use risk_sizer::{
    AdvBasis, AdvEstimate, Archetype, DEFAULT_STOP_BUFFER_ATR, DEFAULT_STOP_MIN_ATR, DEFAULT_TIER,
    MarketCapTier, NoEntryReason, RegimeState, RiskSizer, SizeMultBreakdown, SizeMultInputs,
    SizeMultParams, SizingCap, SizingParams, SizingRequest, SizingResult, StopBasis,
    TierBoundaries, average_daily_turnover, classify_market_cap_tier, default_atr_mult_by_tier,
    final_size_multiplier, plan_rr_ratio,
};
pub use setup_geometry::{
    PLAN_FINGERPRINT_SCHEMA, StopFloor, apply_stop_atr_floor, plan_coordinate_fingerprint,
    stop_atr_floor_distance,
};
pub use slippage::{
    DEFAULT_MAX_PARTICIPATION_PCT, LiquidityCap, LiquidityCapReason, SizeAwareSlippageModel,
    compute_liquidity_cap, size_aware_slippage_bps, square_root_impact_bps,
};
