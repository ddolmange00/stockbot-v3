//! Limit-order reap decisions — the pure half of the resting-limit lifecycle.
//!
//! Port of `stockbot/shared/quant/limit_reaper.py`. It answers "should this
//! resting limit be cancelled, and why?" from times, prices and volume; it
//! issues no cancel, knows no broker, and reads no clock — `now` arrives as an
//! argument.
//!
//! Two contracts Python had to enforce at runtime are types here:
//!
//! * **timezone awareness**. Python rejected naive datetimes up front
//!   (`_require_aware`), because mixing naive and aware ones raises on
//!   subtraction. This port takes `i64` nanoseconds since the Unix epoch, which
//!   is an instant by construction, so that guard has nothing left to check and
//!   is gone. Coercing a persisted ISO string to UTC stays the caller's job;
//! * **finite prices**. [`Price`] is integer ticks, so the `math.isfinite`
//!   price guards disappear. The *non-positive* guards stay, and they keep
//!   Python's fail-open semantics: an unusable price yields "no reap", because a
//!   garbage feed must never fabricate a cancel on a live order. Only a
//!   malformed *threshold* fails loud — a bad threshold that silently disabled
//!   reaping is the failure this module refuses to have.
//!
//! The detail strings are byte-identical to Python's, so an audit log written
//! by either side reads the same; the `%g`/`repr` formatting they need lives
//! once, in [`crate::quant::candidate_grade`].

use std::cmp::Ordering;

use stock_domain::numeric::Price;

use crate::bar::to_f64;
use crate::error::KernelError;
use crate::quant::candidate_grade::{format_significant, split_scientific};

/// Why a resting limit is being reaped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum ReapTrigger {
    /// Rested past its useful life and never filled.
    #[serde(rename = "stale_timeout")]
    StaleTimeout,
    /// Price fell through the plan-level stop, invalidating the whole ladder.
    #[serde(rename = "plan_invalidated")]
    PlanInvalidated,
    /// Price broke below the setup's support (intraday approximation).
    #[serde(rename = "support_lost")]
    SupportLost,
    /// Setup RVOL dried up below the floor — the breakout lost its driver.
    #[serde(rename = "volume_gone")]
    VolumeGone,
}

impl ReapTrigger {
    /// Stable contract string, identical to the Python `StrEnum` value.
    pub const fn code(self) -> &'static str {
        match self {
            ReapTrigger::StaleTimeout => "stale_timeout",
            ReapTrigger::PlanInvalidated => "plan_invalidated",
            ReapTrigger::SupportLost => "support_lost",
            ReapTrigger::VolumeGone => "volume_gone",
        }
    }
}

/// Outcome of a reap query. `should_reap == false` means leave the order resting.
///
/// Python enforces "reap implies a trigger, no reap implies none" in
/// `__post_init__`; here the two constructors are the only way in, so the
/// contradictory state cannot be built at all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReapDecision {
    should_reap: bool,
    trigger: Option<ReapTrigger>,
    detail: String,
}

impl ReapDecision {
    /// Leave the order resting. Detail is empty — there is nothing notable.
    pub fn no_reap() -> ReapDecision {
        ReapDecision {
            should_reap: false,
            trigger: None,
            detail: String::new(),
        }
    }

    /// Reap, carrying the trigger and a short audit string.
    pub fn reap(trigger: ReapTrigger, detail: impl Into<String>) -> ReapDecision {
        ReapDecision {
            should_reap: true,
            trigger: Some(trigger),
            detail: detail.into(),
        }
    }

    /// Whether the resting order should be cancelled.
    pub const fn should_reap(&self) -> bool {
        self.should_reap
    }

    /// The reason, present exactly when [`ReapDecision::should_reap`] is true.
    pub const fn trigger(&self) -> Option<ReapTrigger> {
        self.trigger
    }

    /// Short human/audit string; empty when nothing is notable.
    pub fn detail(&self) -> &str {
        &self.detail
    }
}

/// Reap thresholds (prior-first; re-calibrated in shadow forward, not here).
///
/// `support_lost_buffer_pct` is how far below the setup support the intraday
/// price must fall to count as a support loss; `rvol_floor` is the RVOL at or
/// below which volume counts as gone. `forecast_gated` keeps the M-U7 gate:
/// `true` softens a volume-only reap and holds leg 2 when the exit forecast
/// leans out, `false` is the older price-only behaviour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReapParams {
    support_lost_buffer_pct: f64,
    rvol_floor: f64,
    forecast_gated: bool,
}

impl ReapParams {
    /// Builds reap params, refusing a buffer outside `[0, 100)` or a
    /// non-positive floor — a bad threshold must fail loud rather than silently
    /// disable the reap.
    ///
    /// # Errors
    ///
    /// [`KernelError::InvalidParameter`] for either bound.
    pub fn new(
        support_lost_buffer_pct: f64,
        rvol_floor: f64,
        forecast_gated: bool,
    ) -> Result<ReapParams, KernelError> {
        require_buffer_pct(support_lost_buffer_pct)?;
        require_rvol_floor(rvol_floor)?;
        Ok(ReapParams {
            support_lost_buffer_pct,
            rvol_floor,
            forecast_gated,
        })
    }

    /// Python's dataclass defaults: buffer `0.5%`, floor `1.0`, gate on.
    pub const fn default_prior() -> ReapParams {
        ReapParams {
            support_lost_buffer_pct: 0.5,
            rvol_floor: 1.0,
            forecast_gated: true,
        }
    }

    /// Support-loss buffer, percent below the support level.
    pub const fn support_lost_buffer_pct(&self) -> f64 {
        self.support_lost_buffer_pct
    }
    /// RVOL at or below which volume counts as gone.
    pub const fn rvol_floor(&self) -> f64 {
        self.rvol_floor
    }
    /// Whether the exit-forecast gate is on.
    pub const fn forecast_gated(&self) -> bool {
        self.forecast_gated
    }
}

/// Decides whether a resting limit submitted at `submitted_at_ns` is stale at
/// `now_ns` (both UTC nanoseconds).
///
/// Reaps once the rest time reaches `timeout_sec`, unless a prior reap attempt
/// (`last_reap_at_ns`) is still inside `cooldown_sec` — the dedup contract that
/// keeps a cancel in flight from re-firing every tick.
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] when `submitted_at_ns` is in the future
/// relative to `now_ns` (clock skew — left unhandled it reads as "not stale
/// yet" forever and silently disables the cleanup), or when either threshold is
/// negative; [`KernelError::NonFinite`] for a NaN/inf threshold.
pub fn decide_stale_timeout(
    submitted_at_ns: i64,
    now_ns: i64,
    timeout_sec: f64,
    last_reap_at_ns: Option<i64>,
    cooldown_sec: f64,
) -> Result<ReapDecision, KernelError> {
    require_non_negative_seconds("timeout_sec", timeout_sec)?;
    require_non_negative_seconds("cooldown_sec", cooldown_sec)?;

    let elapsed_ns = i128::from(now_ns) - i128::from(submitted_at_ns);
    if elapsed_ns < 0 {
        return Err(KernelError::InvalidParameter {
            name: "submitted_at_ns",
            reason: format!(
                "submitted_at_ns {submitted_at_ns} is in the future relative to now_ns {now_ns} \
                 (clock skew); refusing to evaluate staleness"
            ),
        });
    }
    let elapsed = ns_to_seconds(elapsed_ns);
    if elapsed < timeout_sec {
        return Ok(ReapDecision::no_reap()); // not stale yet
    }
    if let Some(last_reap_at_ns) = last_reap_at_ns {
        let since_reap = ns_to_seconds(i128::from(now_ns) - i128::from(last_reap_at_ns));
        if since_reap < cooldown_sec {
            // A reap was attempted recently; do not re-fire until it elapses.
            return Ok(ReapDecision::no_reap());
        }
    }
    Ok(ReapDecision::reap(
        ReapTrigger::StaleTimeout,
        format!("rested {elapsed:.0}s >= timeout {timeout_sec:.0}s"),
    ))
}

/// Decides whether the plan-level stop has been breached, which invalidates
/// every still-pending tranche of the ladder.
///
/// A non-positive stop or reference price yields no reap: an unusable price must
/// not fabricate an invalidation and cancel live ladders on a feed gap. The
/// caller gates data-staleness separately.
///
/// # Errors
///
/// [`KernelError::Overflow`] if the two prices cannot be compared at a shared
/// scale without leaving the integer range.
pub fn decide_plan_invalidation(
    plan_stop: Price,
    reference_price: Price,
) -> Result<ReapDecision, KernelError> {
    if plan_stop.raw() <= 0 || reference_price.raw() <= 0 {
        return Ok(ReapDecision::no_reap());
    }
    if cmp_prices(reference_price, plan_stop)? == Ordering::Greater {
        return Ok(ReapDecision::no_reap());
    }
    let price = to_f64(reference_price);
    let stop = to_f64(plan_stop);
    Ok(ReapDecision::reap(
        ReapTrigger::PlanInvalidated,
        format!("price {price:.2} <= plan_stop {stop:.2}"),
    ))
}

/// Decides whether the setup's support has been lost.
///
/// Fires when the observed intraday price falls below `support_level * (1 -
/// buffer_pct / 100)`. This is an intraday approximation — there is no confirmed
/// close — and the detail says so, so a reap log never claims a close-confirmed
/// break.
///
/// A missing or non-positive level or price yields no reap (fail-open, as in
/// Python); a `buffer_pct` outside `[0, 100)` fails loud, because at or above
/// 100 the threshold is non-positive and the reap could never fire.
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] or [`KernelError::NonFinite`] for a
/// malformed `buffer_pct`.
pub fn decide_support_lost(
    support_level: Option<Price>,
    reference_price: Option<Price>,
    buffer_pct: f64,
) -> Result<ReapDecision, KernelError> {
    require_buffer_pct(buffer_pct)?;
    let (Some(support_level), Some(reference_price)) = (support_level, reference_price) else {
        return Ok(ReapDecision::no_reap());
    };
    if support_level.raw() <= 0 || reference_price.raw() <= 0 {
        return Ok(ReapDecision::no_reap());
    }
    let support = to_f64(support_level);
    let price = to_f64(reference_price);
    let threshold = support * (1.0 - buffer_pct / 100.0);
    if price >= threshold {
        return Ok(ReapDecision::no_reap());
    }
    let buffer = format_repr(buffer_pct);
    Ok(ReapDecision::reap(
        ReapTrigger::SupportLost,
        format!(
            "price {price:.2} < {threshold:.2} \
             (support {support:.2}, buffer {buffer}%) (intraday_approx)"
        ),
    ))
}

/// Decides whether the setup's volume has dried up below `rvol_floor`.
///
/// `rvol` absent (no producer), non-finite or negative yields no reap: a missing
/// producer must not be read as "volume gone" and cancel a live order.
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] or [`KernelError::NonFinite`] for a floor
/// that is not finite and positive — a floor at or below zero could never fire,
/// which is a silent disable.
pub fn decide_volume_gone(rvol: Option<f64>, rvol_floor: f64) -> Result<ReapDecision, KernelError> {
    require_rvol_floor(rvol_floor)?;
    let Some(rvol) = rvol else {
        return Ok(ReapDecision::no_reap());
    };
    if !rvol.is_finite() || rvol < 0.0 || rvol >= rvol_floor {
        return Ok(ReapDecision::no_reap());
    }
    let seen = format_significant(rvol, 4);
    let floor = format_significant(rvol_floor, 4);
    Ok(ReapDecision::reap(
        ReapTrigger::VolumeGone,
        format!("rvol {seen} < floor {floor}"),
    ))
}

// --- shared helpers --------------------------------------------------------

/// Nanoseconds as seconds, for the two float thresholds this module compares
/// against. The division is the only lossy step and it is the same one Python's
/// `timedelta.total_seconds()` performs.
fn ns_to_seconds(ns: i128) -> f64 {
    ns as f64 / 1_000_000_000.0
}

/// Exact comparison of two prices, widening both to the larger scale. Widening
/// only, so no digit is dropped and no scale is guessed.
fn cmp_prices(left: Price, right: Price) -> Result<Ordering, KernelError> {
    let scale = left.scale().max(right.scale());
    Ok(widen_raw(left, scale)?.cmp(&widen_raw(right, scale)?))
}

fn widen_raw(value: Price, scale: u8) -> Result<i128, KernelError> {
    let factor = 10_i128
        .checked_pow(u32::from(scale - value.scale()))
        .ok_or(KernelError::Overflow)?;
    i128::from(value.raw())
        .checked_mul(factor)
        .ok_or(KernelError::Overflow)
}

/// Python's `repr()` of a finite float: shortest round-trip, positional while
/// the decimal exponent is in `-4..16`, scientific with a two-digit exponent
/// outside it, and always a visible `.0` on an integral value.
fn format_repr(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_string();
    }
    if value.is_infinite() {
        return if value < 0.0 { "-inf" } else { "inf" }.to_string();
    }
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0.0"
        } else {
            "0.0"
        }
        .to_string();
    }
    let scientific = format!("{value:e}");
    let Some((mantissa, exponent)) = split_scientific(&scientific) else {
        return scientific;
    };
    if (-4..16).contains(&exponent) {
        let mut text = format!("{value}");
        if !text.contains('.') {
            text.push_str(".0");
        }
        return text;
    }
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{mantissa}e{sign}{:02}", exponent.unsigned_abs())
}

fn require_non_negative_seconds(name: &'static str, value: f64) -> Result<(), KernelError> {
    if !value.is_finite() {
        return Err(KernelError::NonFinite(name));
    }
    if value < 0.0 {
        return Err(KernelError::InvalidParameter {
            name,
            reason: format!("must be >= 0, got {value}"),
        });
    }
    Ok(())
}

fn require_buffer_pct(value: f64) -> Result<(), KernelError> {
    if !value.is_finite() {
        return Err(KernelError::NonFinite("buffer_pct"));
    }
    if !(0.0..100.0).contains(&value) {
        return Err(KernelError::InvalidParameter {
            name: "buffer_pct",
            reason: format!("must be in [0, 100), got {value}"),
        });
    }
    Ok(())
}

fn require_rvol_floor(value: f64) -> Result<(), KernelError> {
    if !value.is_finite() {
        return Err(KernelError::NonFinite("rvol_floor"));
    }
    if value <= 0.0 {
        return Err(KernelError::InvalidParameter {
            name: "rvol_floor",
            reason: format!("must be > 0, got {value}"),
        });
    }
    Ok(())
}
