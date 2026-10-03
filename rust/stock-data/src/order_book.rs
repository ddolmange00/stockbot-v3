//! Order-book imbalance (OBI) — the multi-level queue imbalance of one book
//! snapshot (Cont, Kukanov & Stoikov 2014): over the top `K` levels,
//!
//! ```text
//! OBI = (Σᵢ₌₁..K bid_sizeᵢ − Σᵢ₌₁..K ask_sizeᵢ) / (Σ bid_sizeᵢ + Σ ask_sizeᵢ)   ∈ [−1, 1]
//! ```
//!
//! positive = bid-heavy (resting buy pressure deeper than sell pressure).
//!
//! A rule-for-rule port of
//! `stockbot/strategies/signals/flow_signals/order_book_imbalance.py`
//! (`compute_obi`, `ObiParams`; STR-25, 2026-10-03 — the Python was deleted
//! with it), pinned against the Python's own outputs by
//! `tests/fixtures/order_book_parity.json` (`gen_order_book_parity.py`):
//!
//! * no magic numbers — `K` and the tag threshold are [`ObiParams`]
//!   (defaults 5 levels and 0.3, the legacy's);
//! * honest absence — fewer than `K` levels, a non-finite or negative size
//!   among the first `K`, or an empty total (every level 0) is `None`, never
//!   a partial sum or a 0;
//! * a single snapshot, no state between ticks, no look-ahead.
//!
//! Observation scope, as the Python's (a weight-0 scan tag): nothing decides
//! on it. The collector persists the top-`K` depth sums of every book
//! (`quotes.v2` `bid_depth`/`ask_depth`, `stock_stream::quotes`) so a reader
//! can take [`obi_from_depth`] of any committed second.
//!
//! Pure: no clock, no I/O, no environment.

/// The legacy default `K`.
pub const DEFAULT_LEVELS: u8 = 5;
/// The legacy default tag threshold.
pub const DEFAULT_THRESHOLD: f64 = 0.3;
/// The KIS book is ten levels deep.
pub const MAX_LEVELS: u8 = 10;

/// Why parameters were refused — the Python's message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObiParamsError(pub &'static str);

impl std::fmt::Display for ObiParamsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for ObiParamsError {}

/// `ObiParams`: the top-`K` level count and the tag threshold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObiParams {
    levels: u8,
    threshold: f64,
}

impl ObiParams {
    /// `levels` in `1..=10`, `threshold` finite in `(0, 1)`.
    pub fn new(levels: u8, threshold: f64) -> Result<ObiParams, ObiParamsError> {
        if !(1..=MAX_LEVELS).contains(&levels) {
            return Err(ObiParamsError(
                "levels must be an int in [1, 10] (KIS book is 10-deep)",
            ));
        }
        if !(threshold.is_finite() && 0.0 < threshold && threshold < 1.0) {
            return Err(ObiParamsError("obi_threshold must be finite in (0, 1)"));
        }
        Ok(ObiParams { levels, threshold })
    }

    /// The top-`K` level count.
    pub const fn levels(self) -> u8 {
        self.levels
    }

    /// The tag threshold.
    pub const fn threshold(self) -> f64 {
        self.threshold
    }
}

impl Default for ObiParams {
    fn default() -> ObiParams {
        ObiParams {
            levels: DEFAULT_LEVELS,
            threshold: DEFAULT_THRESHOLD,
        }
    }
}

/// `ObiSignal`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObiSignal {
    /// In `[-1, 1]`.
    pub obi: f64,
    /// `Σ` of the top-`K` bid sizes.
    pub bid_depth: f64,
    /// `Σ` of the top-`K` ask sizes.
    pub ask_depth: f64,
    /// `K`.
    pub levels_used: u8,
    /// `obi ≥ +threshold`.
    pub is_bid_heavy: bool,
    /// `obi ≤ −threshold`.
    pub is_ask_heavy: bool,
}

/// The sum of the first `k` sizes, `None` when there are fewer than `k` or
/// any of them is non-finite or negative (never a partial sum).
pub fn sum_top(sizes: &[f64], k: usize) -> Option<f64> {
    if sizes.len() < k {
        return None;
    }
    let mut total = 0.0_f64;
    for &size in &sizes[..k] {
        if !size.is_finite() || size < 0.0 {
            return None;
        }
        total += size;
    }
    Some(total)
}

/// `compute_obi` over one snapshot's per-level sizes (best first).
pub fn compute_obi(bid_sizes: &[f64], ask_sizes: &[f64], params: ObiParams) -> Option<ObiSignal> {
    let k = usize::from(params.levels);
    let bid_depth = sum_top(bid_sizes, k)?;
    let ask_depth = sum_top(ask_sizes, k)?;
    signal(bid_depth, ask_depth, params)
}

/// OBI of already-summed top-`K` depths (what `quotes.v2` persists): the same
/// verdict as [`compute_obi`] of the levels they sum.
pub fn obi_from_depth(bid_depth: f64, ask_depth: f64, params: ObiParams) -> Option<ObiSignal> {
    if !(bid_depth.is_finite() && bid_depth >= 0.0 && ask_depth.is_finite() && ask_depth >= 0.0) {
        return None;
    }
    signal(bid_depth, ask_depth, params)
}

fn signal(bid_depth: f64, ask_depth: f64, params: ObiParams) -> Option<ObiSignal> {
    let total = bid_depth + ask_depth;
    if !(total.is_finite() && total > 0.0) {
        return None;
    }
    let obi = (bid_depth - ask_depth) / total;
    if !obi.is_finite() {
        return None;
    }
    Some(ObiSignal {
        obi,
        bid_depth,
        ask_depth,
        levels_used: params.levels,
        is_bid_heavy: obi >= params.threshold,
        is_ask_heavy: obi <= -params.threshold,
    })
}
