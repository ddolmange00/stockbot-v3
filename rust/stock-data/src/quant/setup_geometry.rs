//! Market-neutral setup geometry — the Rust port of
//! `stockbot/shared/quant/setup_geometry.py`.
//!
//! What lives here is the geometry that is true regardless of market or setup:
//! the ATR stop floor and the plan-coordinate fingerprint. What does **not**
//! live here is level selection, ladder placement and target derivation — KR
//! draws coordinates from multi-timeframe key-level confluence and US from the
//! prior range times a seed offset. Those are two different algorithms, not two
//! implementations of one rule, and merging them would be a redesign rather than
//! a de-duplication.
//!
//! No I/O, no clock, no env: every value arrives as an argument, because a
//! kernel that reads the process environment cannot promise "same input, same
//! coordinates".
//!
//! Float discipline: prices are integer ticks ([`Price`]). The Python original
//! carries a bare `float` stop, so [`StopFloor`] reports **both** — `stop_stat`
//! is the unrounded float Python produces (bit-identical, same operation order),
//! `stop_price` is that value placed back on the tick grid under an explicit
//! [`RoundMode`], because moving a stop by one tick is a risk decision and not a
//! formatting detail.

use serde::Serialize;
use sha2::{Digest, Sha256};
use stock_domain::numeric::{Fixed, Price, RoundMode};

use crate::bar::{scale_factor, to_f64};
use crate::error::KernelError;

/// `i64::MIN` as an exact `f64` (`-2^63`).
///
/// Mirrors the private bound in [`crate::indicators`]; both exist so an `f64`
/// that cannot survive the cast to `i64` is refused instead of saturating.
const I64_MIN_F64: f64 = -9_223_372_036_854_775_808.0;
/// `2^63` as an exact `f64`. `i64::MAX` is not representable, so the upper bound
/// is exclusive against this value.
const I64_BOUND_F64: f64 = 9_223_372_036_854_775_808.0;

/// The ATR stop-floor **distance** this plan actually applies (`0.0` = not
/// applied).
///
/// A distance rather than a price because the US plan uses the same number
/// twice — to widen the stop and to judge a rung (`leg2 - stop < floor`) — and
/// multiplying twice is how the two answers drift apart.
///
/// An absent, non-finite or non-positive `atr`, or a multiplier that is not
/// finite and positive, gives `0.0`: an honest "floor not applicable", not a
/// fabricated zero distance. The caller reads `0.0` as "no floor", never as
/// "a floor of zero width".
pub fn stop_atr_floor_distance(atr: Option<f64>, min_stop_atr: f64) -> f64 {
    let Some(atr) = atr else {
        return 0.0;
    };
    if !(atr.is_finite() && atr > 0.0) {
        return 0.0;
    }
    if !(min_stop_atr.is_finite() && min_stop_atr > 0.0) {
        return 0.0;
    }
    min_stop_atr * atr
}

/// Result of [`apply_stop_atr_floor`].
#[derive(Copy, Clone, Debug, PartialEq, Serialize)]
pub struct StopFloor {
    stop_stat: f64,
    stop_price: Price,
    floored: bool,
    floor_distance: f64,
}

impl StopFloor {
    /// The stop as the Python original computes it: an **unrounded** float, so a
    /// parity fixture can compare the two bit-for-bit.
    pub const fn stop_stat(&self) -> f64 {
        self.stop_stat
    }

    /// The stop on the tick grid, rounded from `stop_stat` under the caller's
    /// [`RoundMode`]. When the floor did not apply this is the input stop
    /// unchanged — no rounding is introduced where none was asked for.
    pub const fn stop_price(&self) -> Price {
        self.stop_price
    }

    /// Whether the floor actually moved the stop (provenance). Python names the
    /// same flag `widened`.
    pub const fn floored(&self) -> bool {
        self.floored
    }

    /// The floor distance that was in force, `0.0` when no floor applied.
    pub const fn floor_distance(&self) -> f64 {
        self.floor_distance
    }
}

/// Applies the ATR stop-distance floor. **Widen only.**
///
/// The rule is `stop' = min(stop, entry - k·atr)`. A stop tighter than the floor
/// sits inside the name's ordinary noise and gets scratched regardless of
/// direction, so it is pushed down (the 1R budget then shrinks the quantity on
/// its own); a stop already wider than the floor is left alone, which is the
/// same direction as the raise-only invariant.
///
/// A floored result that comes out `<= 0` is not blocked here — whether the plan
/// stands is the caller's final geometry gate (`leg1 > stop > 0`), which refuses
/// it with a reason instead of silently substituting one.
///
/// # Errors
///
/// [`KernelError::MixedScale`] when `entry` and `stop` are on different tick
/// grids, [`KernelError::NonFinite`] or [`KernelError::Overflow`] when the
/// floored stop cannot be placed back on the grid.
pub fn apply_stop_atr_floor(
    entry: Price,
    stop: Price,
    atr: Option<f64>,
    min_stop_atr: f64,
    mode: RoundMode,
) -> Result<StopFloor, KernelError> {
    let scale = entry.scale();
    if stop.scale() != scale {
        return Err(KernelError::MixedScale {
            left: scale,
            right: stop.scale(),
        });
    }

    let distance = stop_atr_floor_distance(atr, min_stop_atr);
    if distance <= 0.0 {
        return Ok(StopFloor {
            stop_stat: to_f64(stop),
            stop_price: stop,
            floored: false,
            floor_distance: 0.0,
        });
    }

    let floor_stop = to_f64(entry) - distance;
    if floor_stop < to_f64(stop) {
        return Ok(StopFloor {
            stop_stat: floor_stop,
            stop_price: to_price(floor_stop, scale, mode)?,
            floored: true,
            floor_distance: distance,
        });
    }
    Ok(StopFloor {
        stop_stat: to_f64(stop),
        stop_price: stop,
        floored: false,
        floor_distance: distance,
    })
}

/// Places a statistic back on the tick grid at `scale` under `mode`.
fn to_price(value: f64, scale: u8, mode: RoundMode) -> Result<Price, KernelError> {
    let scaled = value * scale_factor(scale);
    if !scaled.is_finite() {
        return Err(KernelError::NonFinite("floored stop"));
    }
    let rounded = match mode {
        RoundMode::Down => scaled.floor(),
        RoundMode::Up => scaled.ceil(),
        RoundMode::Nearest => scaled.round(),
    };
    if !(I64_MIN_F64..I64_BOUND_F64).contains(&rounded) {
        return Err(KernelError::Overflow);
    }
    Fixed::new(rounded as i64, scale).map_err(KernelError::from)
}

// ── plan coordinate fingerprint ──────────────────────────────────────────────

/// Fingerprint schema marker. Bump it when the coordinate axes change, so an old
/// and a new fingerprint are not misread as "the coordinates drifted".
pub const PLAN_FINGERPRINT_SCHEMA: &str = "plan_coords.v1";

/// Token for an absent coordinate. Distinct from the empty string so
/// "no target" and `target = ""` cannot collide.
const FP_ABSENT: &str = "~";

/// Field separator (ASCII unit separator), as in Python.
const FP_FIELD_SEP: char = '\x1f';
/// Invalidation-token separator (ASCII record separator), as in Python.
const FP_TOKEN_SEP: char = '\x1e';

/// Length of the truncated hex digest Python returns (`hexdigest()[:16]`).
const FP_HEX_LEN: usize = 16;

/// One coordinate as a fingerprint token — CPython `repr(float)` reproduced
/// byte for byte.
///
/// Rounding here would open a window where "the fingerprint matches but the
/// coordinates do not"; a fingerprint is an identity check, not a summary, so it
/// uses the round-trip-exact shortest representation.
///
/// The Python spelling has to be reproduced exactly, not merely equivalently,
/// because the bytes are hashed. Rust's `{:e}` supplies the same shortest
/// round-trip digits, and this function re-lays them out under CPython's rules:
/// decimal point position `decpt = exp + 1`; exponential form iff
/// `decpt <= -4 || decpt > 16`; exponent always signed and at least two digits
/// (`1e-05`, `1e+16`); a trailing `.0` whenever the fixed form has no fraction.
///
/// `None` and non-finite values both give [`FP_ABSENT`] — a NaN coordinate is
/// not a coordinate.
pub fn fp_num(v: Option<f64>) -> String {
    let Some(f) = v else {
        return FP_ABSENT.to_string();
    };
    if !f.is_finite() {
        return FP_ABSENT.to_string();
    }
    python_float_repr(f)
}

/// CPython `float_repr` layout over Rust's shortest round-trip digits.
fn python_float_repr(f: f64) -> String {
    // `{:e}` on a finite f64 always yields `[-]d[.ddd]e[-]dd`; the two `else`
    // arms below are unreachable, and returning the scientific spelling is a
    // refusal to `unwrap` rather than a fallback with an opinion.
    let scientific = format!("{f:e}");
    let Some((mantissa, exponent)) = scientific.split_once('e') else {
        return scientific;
    };
    let Ok(exp) = exponent.parse::<i32>() else {
        return scientific;
    };

    let sign = if mantissa.starts_with('-') { "-" } else { "" };
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let decpt = exp + 1;

    if decpt <= -4 || decpt > 16 {
        let Some(leading) = digits.chars().next() else {
            return scientific;
        };
        let mut out = String::from(sign);
        out.push(leading);
        if digits.len() > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        out.push(if exp < 0 { '-' } else { '+' });
        let magnitude = exp.unsigned_abs();
        if magnitude < 10 {
            out.push('0');
        }
        out.push_str(&magnitude.to_string());
        return out;
    }

    let mut out = String::from(sign);
    if decpt <= 0 {
        out.push_str("0.");
        for _ in 0..-decpt {
            out.push('0');
        }
        out.push_str(&digits);
    } else {
        let point = decpt as usize;
        if point >= digits.len() {
            out.push_str(&digits);
            for _ in 0..point - digits.len() {
                out.push('0');
            }
            out.push_str(".0");
        } else {
            out.push_str(&digits[..point]);
            out.push('.');
            out.push_str(&digits[point..]);
        }
    }
    out
}

/// Identity fingerprint of one set of plan coordinates (KR scenario record and
/// US scenario share it).
///
/// The same candidate on the same completed bar must fingerprint identically
/// across a rescan, a restart and a re-key. When it does not, that fact has to
/// reach the ledger, so the side that *changed* the coordinates does not
/// recompute the fingerprint: the plan's stamped fingerprint next to the current
/// coordinates is what makes "when did what drift" readable afterwards.
///
/// `invalidation` is hashed in **declaration order**, not sorted: the order is
/// the setup's declaration order, and a change of order is itself evidence that
/// the re-key drifted. Sorting would erase exactly that signal.
///
/// An empty `setup` is treated as absent, matching Python's `setup or "~"`.
///
/// Returns the first 16 hex characters of the sha256 over the framed payload.
pub fn plan_coordinate_fingerprint(
    setup: Option<&str>,
    entry1: Option<f64>,
    entry2: Option<f64>,
    stop: Option<f64>,
    target: Option<f64>,
    invalidation: &[&str],
) -> String {
    let setup_token = match setup {
        Some(s) if !s.is_empty() => s,
        _ => FP_ABSENT,
    };
    let fields: [String; 7] = [
        PLAN_FINGERPRINT_SCHEMA.to_string(),
        setup_token.to_string(),
        fp_num(entry1),
        fp_num(entry2),
        fp_num(stop),
        fp_num(target),
        invalidation.join(&FP_TOKEN_SEP.to_string()),
    ];
    let payload = fields.join(&FP_FIELD_SEP.to_string());
    let digest = hex::encode(Sha256::digest(payload.as_bytes()));
    digest[..FP_HEX_LEN].to_string()
}
