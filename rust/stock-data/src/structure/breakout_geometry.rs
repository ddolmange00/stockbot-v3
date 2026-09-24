//! Candidate-scoped breakout geometry against a frozen trigger (S-4b,
//! `WAVE4_CONTRACT` C5/C6).
//!
//! A breakout candidate keeps one trigger for its whole life: the entry
//! coordinate its scenario froze when the candidate became ready. Every
//! question here is asked of *that* level and never of a per-instrument
//! resistance — two candidates of one instrument can hold different triggers.
//! The caller (the host's scan assembly) supplies the trigger and the completed
//! trigger-timeframe bars since the candidate's ready instant; this module only
//! compares.
//!
//! Legacy rules, ported with their meaning unchanged:
//!
//! * [`level_respect`] — the breakout branch of `LevelRespect.evaluate`
//!   (`stockbot/entry/activation/conditions.py:97,196-252`): PASS iff
//!   `price >= resistance × (1 + 0.1 %)`. Two deliberate differences (C5): the
//!   price is the latest completed trigger-TF close rather than the live tick,
//!   and there is no support-hold fallback — a ready breakout scenario always
//!   carries its trigger, so the fallback's precondition (no resistance) cannot
//!   arise.
//! * [`resistance_break`] — the watcher's breakout test
//!   (`stockbot/entry/watch/watcher.py:702-721`): below the trigger is WATCH
//!   (`:710`), at or above it the level is broken.
//! * [`touched`] and [`trigger_level_break`] — `trigger_level_break_intraday`
//!   (`stockbot/scenario/invalidation.py:101,577-598`): INVALIDATED iff
//!   `price < trigger × (1 − 0.5 %)`, and **suppressed before the first touch**
//!   for upward-trigger archetypes (`stockbot/entry/band_advance.py:87,93-95,
//!   155-181`, passed by the authoritative queue path at
//!   `stockbot/scenario/scenario_queue.py:1849,1868`). Python leaves a
//!   suppressed token unevaluated; here it is `false`, because the Rust scan
//!   closes a candidate on a true invalidation and a missing input would leave
//!   the guard undecidable for the whole pre-touch wait (C6). The touch is read
//!   off bar `high`s (C6): a completed bar whose high reached the trigger is the
//!   bar-level analogue of the tick that stamped `first_touch_at`.
//!
//! Exactness: Python multiplies floats (`level * (1.0 + 0.1 / 100.0)`); here
//! both sides are integers at their common scale, so `level_respect` is
//! `close × 10 000 >= trigger × 10 010` and the boundary is the exact decimal
//! one. Prices of different scales are widened to the larger scale (never
//! rounded), and an intermediate that leaves `i128` is
//! [`KernelError::Overflow`], never a wrapped or saturated comparison.
//!
//! A non-positive trigger or price is malformed input
//! ([`KernelError::InvalidParameter`]): a breakout level of zero has no
//! geometry, and answering `false` would read as a real verdict.

use stock_domain::numeric::Price;

use crate::error::KernelError;

/// Basis points per unit (`10 000 bp = 100 %`).
const BP_PER_UNIT: i64 = 10_000;

/// Clean-break buffer above the trigger: 10 bp = 0.1 %
/// (`conditions.py:97` `level_breakout_buffer_pct = 0.1`).
pub const LEVEL_BUFFER_BP: i64 = 10;

/// Failed-breakout buffer below the trigger: 50 bp = 0.5 %
/// (`invalidation.py:101` `trigger_break_buffer_pct = 0.5`).
pub const TRIGGER_BREAK_BUFFER_BP: i64 = 50;

/// Has the latest completed trigger-TF `close` cleared the frozen `trigger` by
/// the clean-break buffer? `close >= trigger × (1 + LEVEL_BUFFER_BP / 10 000)`,
/// exactly.
pub fn level_respect(close: Price, trigger: Price) -> Result<bool, KernelError> {
    let (close, trigger) = common_scale("close", close, trigger)?;
    Ok(times(close, BP_PER_UNIT)? >= times(trigger, BP_PER_UNIT + LEVEL_BUFFER_BP)?)
}

/// Has `close` reached the frozen `trigger`? `close >= trigger`.
///
/// Implied by [`level_respect`], which is stricter by the 10 bp buffer; kept as
/// its own answer because the legacy trigger condition is the watcher's plain
/// break, not the activation buffer.
pub fn resistance_break(close: Price, trigger: Price) -> Result<bool, KernelError> {
    let (close, trigger) = common_scale("close", close, trigger)?;
    Ok(close >= trigger)
}

/// Has any of `highs` reached the frozen `trigger`? `any(high >= trigger)`.
///
/// `highs` are the completed trigger-TF bars since the candidate's ready
/// instant, the bar being judged included; none (an empty window) is `false` —
/// no bar has reached the level yet. Every high is validated, not only the ones
/// before the first touch, so a malformed bar is refused wherever it sits.
pub fn touched<I>(highs: I, trigger: Price) -> Result<bool, KernelError>
where
    I: IntoIterator<Item = Price>,
{
    check_positive("trigger", trigger)?;
    let mut reached = false;
    for high in highs {
        let (high, level) = common_scale("highs", high, trigger)?;
        reached |= high >= level;
    }
    Ok(reached)
}

/// Failed breakout: has the candidate, after touching its trigger, closed back
/// below it by the failed-breakout buffer?
/// `touched && close < trigger × (1 − TRIGGER_BREAK_BUFFER_BP / 10 000)`,
/// exactly.
///
/// Before the touch the answer is `false`, not missing: waiting under the
/// trigger is the setup, not its failure (module doc, C6). The inputs are
/// validated either way.
pub fn trigger_level_break(
    touched: bool,
    close: Price,
    trigger: Price,
) -> Result<bool, KernelError> {
    let (close, trigger) = common_scale("close", close, trigger)?;
    if !touched {
        return Ok(false);
    }
    Ok(times(close, BP_PER_UNIT)? < times(trigger, BP_PER_UNIT - TRIGGER_BREAK_BUFFER_BP)?)
}

/// `(price, trigger)` as integers at their common (larger) scale, after
/// refusing a non-positive value of either (`name` labels `price`).
fn common_scale(
    name: &'static str,
    price: Price,
    trigger: Price,
) -> Result<(i128, i128), KernelError> {
    check_positive(name, price)?;
    check_positive("trigger", trigger)?;
    let scale = price.scale().max(trigger.scale());
    Ok((widen(price, scale)?, widen(trigger, scale)?))
}

/// `value` re-expressed at `scale` (`>= value.scale()`), exactly.
fn widen(value: Price, scale: u8) -> Result<i128, KernelError> {
    let factor = 10_i128
        .checked_pow(u32::from(scale - value.scale()))
        .ok_or(KernelError::Overflow)?;
    i128::from(value.raw())
        .checked_mul(factor)
        .ok_or(KernelError::Overflow)
}

/// `value × multiplier`, refusing an overflow instead of wrapping it.
fn times(value: i128, multiplier: i64) -> Result<i128, KernelError> {
    value
        .checked_mul(i128::from(multiplier))
        .ok_or(KernelError::Overflow)
}

fn check_positive(name: &'static str, value: Price) -> Result<(), KernelError> {
    if value.raw() <= 0 {
        return Err(KernelError::InvalidParameter {
            name,
            reason: format!("a breakout price must be positive, got raw {}", value.raw()),
        });
    }
    Ok(())
}
