//! Single error type for the pure kernel.
//!
//! Every variant is a refusal, never a substitute value: the legacy Python
//! kernels return `None` ("honest-None") where a value cannot be computed, and
//! this crate keeps that contract as `Ok(None)` for *insufficient data* and
//! `Err(KernelError)` for *malformed input* (mixed scales, an inverted bar, a
//! non-finite statistic). Neither is ever turned into `0`.

use stock_domain::error::DomainError;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum KernelError {
    /// A `stock-domain` contract violation surfaced through this crate.
    #[error(transparent)]
    Domain(#[from] DomainError),

    /// Two fixed-point inputs that must share a scale did not.
    #[error("fixed-point inputs must share one scale: found {left} and {right}")]
    MixedScale {
        /// Scale of the first operand.
        left: u8,
        /// Scale of the offending operand.
        right: u8,
    },

    /// OHLC relations were violated (`low <= min(open, close)`,
    /// `high >= max(open, close)`), or volume/turnover was negative.
    #[error("invalid bar: {0}")]
    InvalidBar(String),

    /// A window/period parameter was zero.
    #[error("window must be at least 1")]
    InvalidWindow,

    /// A statistic came out NaN/inf, or a float parameter was non-finite.
    #[error("non-finite value in {0}")]
    NonFinite(&'static str),

    /// A parameter violated its declared range (negative rate, negative
    /// threshold, period below the minimum, ...).
    #[error("invalid parameter {name}: {reason}")]
    InvalidParameter {
        /// Parameter name as it appears in the signature.
        name: &'static str,
        /// Why it was refused.
        reason: String,
    },

    /// Integer arithmetic left the `i64`/`i128` range.
    #[error("integer arithmetic overflowed")]
    Overflow,

    /// A corporate-action price factor, or a price or volume carried by one,
    /// is outside what the fixed-point types hold exactly: a factor whose terms
    /// cannot be brought under `adjust::ratio::TERM_LIMIT` without losing the
    /// value, a back-adjusted price past `i64`. Never saturated or clamped —
    /// the view cuts the series there (`adjust::view::CutReason::FactorOutOfRange`).
    #[error("price factor out of range: {0}")]
    FactorOutOfRange(String),

    /// Input bars were not in ascending timestamp order, or two bars shared a
    /// timestamp.
    #[error("bars must be strictly ascending by ts_ns (violation at index {0})")]
    UnorderedBars(usize),

    /// A calendar/session answer was requested outside the injected data
    /// range. The caller must treat it as UNKNOWN, not as "closed".
    #[error("calendar has no verdict for {0}")]
    CalendarUnknown(String),
}
