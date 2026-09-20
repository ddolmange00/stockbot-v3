//! Single error type for every contract violation in this crate.
//!
//! Each variant names a rule from `STRATEGY.md` / `ARCHITECTURE.md`. Nothing here
//! is recoverable by substituting a default value — callers must surface the
//! failure (that is the point of `UNKNOWN` never being a number).

use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DomainError {
    /// `InstrumentId` / `VenueSymbol` symbol was empty or blank.
    #[error("instrument id must be a non-blank permanent identifier")]
    InvalidInstrumentId,

    /// PIT clocks broke `occurred <= available <= ingested <= decision`.
    #[error("PIT clocks must satisfy occurred <= available <= ingested <= decision")]
    PitOrderViolation,

    /// Tick size was zero or negative, so no rounding grid exists.
    #[error("tick size must be a positive integer in raw units")]
    InvalidTick,

    /// Probability was NaN, infinite, or outside `[0.0, 1.0]`.
    #[error("probability must be finite and within [0.0, 1.0]")]
    InvalidProb,

    /// `CapitalRequest::RiskBased` without `loss_at_invalidation` (STRATEGY.md §3-5).
    #[error("RISK_BASED capital request cannot compile without loss_at_invalidation")]
    MissingLossDefinition,

    /// Scenario had zero invalidation clauses; `price_stop: NONE` is allowed but
    /// "no invalidation at all" is not (STRATEGY.md §3-5).
    #[error("scenario requires at least one invalidation clause")]
    EmptyInvalidation,

    /// A state machine was asked for a transition its table forbids.
    #[error("illegal state transition")]
    InvalidTransition,

    /// Another process holds a live single-writer lease on this SQLite file.
    #[error("sqlite writer lease is held by another process")]
    LeaseHeld,

    /// Our fencing token is stale: someone else took the lease while we held a
    /// connection. Anything we were about to write is no longer authorized.
    #[error("sqlite writer lease was taken over; fencing token is stale")]
    LeaseLost,

    /// The database on disk was written by a different schema generation.
    #[error("sqlite schema version mismatch: found {found}, expected {expected}")]
    SchemaVersionMismatch {
        /// `PRAGMA user_version` read from the file.
        found: i64,
        /// Version this build of the DDL expects.
        expected: i64,
    },

    /// `planned_tranches` was zero, so the plan can never place an order.
    #[error("planned_tranches must be at least 1")]
    InvalidTranches,

    /// A lake partition date was not ISO `YYYY-MM-DD`.
    #[error("date must be ISO YYYY-MM-DD")]
    InvalidDate,

    /// A wire message omitted a field the domain type requires.
    #[error("required field is missing: {0}")]
    MissingField(String),

    /// A field was present but violated its contract (empty id, non-positive
    /// quantity, malformed hash, out-of-range bucket count, ...).
    #[error("invalid field {field}: {reason}")]
    InvalidField {
        /// Fully qualified field name.
        field: String,
        /// Why it was refused.
        reason: String,
    },

    /// A fixed-point scale outside `0..=numeric::MAX_SCALE`.
    #[error("scale must be within 0..=18")]
    InvalidScale,

    /// Rescaling would drop significant digits, so the value cannot be compared
    /// at the requested scale without changing it.
    #[error("rescaling would lose precision")]
    LossyRescale,

    /// A candidate id did not match `{instrument_id}:{strategy_id}:{epoch}`.
    #[error("candidate id must be '<instrument_id>:<strategy_id>:<discovery_epoch>'")]
    InvalidCandidateId,

    /// TOML parse or serialization failure while normalizing a strategy package.
    #[error("toml error: {0}")]
    Toml(String),

    /// Underlying SQLite failure (message preserved verbatim).
    #[error("sqlite error: {0}")]
    Sqlite(String),

    /// A contract string did not match any known variant.
    #[error("unknown contract code: {0}")]
    UnknownCode(String),

    /// `PM_PROTECTION` deadlines may not abstain — they must fall back to
    /// protection (STRATEGY.md §3-5 deadline/miss_policy).
    #[error("deadline class forbids this miss policy")]
    DeadlinePolicyViolation,

    /// Integer tick arithmetic left the `i64` range. Not in the S8 A spec list;
    /// added so rounding can neither panic nor report a wrong reason.
    #[error("integer tick arithmetic overflowed i64")]
    NumericOverflow,

    /// The host clock is before the unix epoch, so lease timing is unusable.
    /// Not in the S8 A spec list; added to avoid a silent `0` fallback.
    #[error("system clock error: {0}")]
    SystemClock(String),
}

impl From<rusqlite::Error> for DomainError {
    fn from(err: rusqlite::Error) -> Self {
        DomainError::Sqlite(err.to_string())
    }
}
