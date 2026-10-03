//! Single error type for the four provider-plane kernels.
//!
//! Every variant is a refusal and none of them carries a "use this instead"
//! value. A frame whose field count does not match its TR contract, a quote
//! whose sides disagree on scale, a bar stream whose clock went backwards and a
//! registry that names a provider it never budgeted are all reported to the
//! caller. What this crate must never do is continue as if the feed were
//! intact: that is how a truncated frame becomes a `0` price and an exhausted
//! budget becomes a quota storm.

use stock_domain::error::DomainError;
use thiserror::Error;

/// Failure of a provider-plane kernel. Never substituted by a default value.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProviderError {
    /// A saved book cannot be reconstructed under the active quote contract.
    #[error("invalid quote checkpoint: {reason}")]
    InvalidQuoteCheckpoint { reason: String },
    /// Tick aggregation memory could not be validated at the capture boundary.
    #[error("invalid aggregation checkpoint: {reason}")]
    InvalidAggregationCheckpoint { reason: String },
    /// A saved health state cannot be resumed under the current contract.
    #[error("invalid provider health checkpoint: {reason}")]
    InvalidHealthCheckpoint { reason: String },
    /// The dated session boundaries cannot classify a coherent trading session.
    #[error("invalid session hours: {reason}")]
    InvalidSessionHours {
        /// The calendar contract that was violated.
        reason: String,
    },

    /// A `stock-domain` contract violation surfaced through this crate.
    #[error(transparent)]
    Domain(#[from] DomainError),

    /// The realtime line did not have the `flag|tr_id|data_count|payload`
    /// shape, so no TR id can even be attributed to the failure.
    #[error("malformed realtime frame header: {0}")]
    FrameShape(String),

    /// A field of a realtime record violated its TR contract — wrong field
    /// count, non-numeric where an integer is required, out-of-range clock.
    ///
    /// `field` names the column (or `payload` for a whole-record count
    /// mismatch) so a wire change is attributable without a packet capture.
    #[error("malformed {tr} field {field}: {reason}")]
    Malformed {
        /// KIS TR id the record claimed to be.
        tr: String,
        /// Column name, or `payload` when the whole record is the wrong size.
        field: String,
        /// Why it was refused.
        reason: String,
    },

    /// The frame is well formed but this build cannot decode it — an encrypted
    /// payload, or a TR id with no parser. Decoding it "best effort" would
    /// invent data.
    #[error("unsupported realtime frame ({tr}): {reason}")]
    Unsupported {
        /// TR id, or the raw flag when the TR id itself is the problem.
        tr: String,
        /// Why this build refuses it.
        reason: String,
    },

    /// The TR is known but this build decodes a different schema version of it
    /// (the overseas feed's legacy 26-column form). Reported by schema id so a
    /// KIS layout change surfaces as UNSUPPORTED rather than shifted data
    /// (GPT-PROPOSAL-0002 §4·§8-5).
    #[error("unsupported {tr} schema {schema}: {reason}")]
    UnsupportedSchema {
        /// TR id.
        tr: String,
        /// Schema identifier this build refuses.
        schema: String,
        /// Why it is refused.
        reason: String,
    },

    /// A timestamp lay outside the day it claims to belong to, or an instant
    /// arrived before one already observed. Elapsed-time judgements (staleness,
    /// grace windows, token refill) are wrong rather than merely imprecise when
    /// the clock moves backwards.
    #[error("clock went backwards: now_ns {now_ns} precedes previous {previous_ns}")]
    ClockWentBackward {
        /// Instant supplied by this call.
        now_ns: i64,
        /// Latest instant this object had already observed.
        previous_ns: i64,
    },

    /// A datum claims to have been ingested after the instant it is being
    /// evaluated at. Accepting it would let a future quote pass a staleness
    /// check.
    #[error("{what} at {at_ns} is after now_ns {now_ns}")]
    TimestampFromFuture {
        /// Which clock is in the future.
        what: &'static str,
        /// Instant carried by the datum.
        at_ns: i64,
        /// Instant the evaluation runs at.
        now_ns: i64,
    },

    /// A tolerance, SLA or grace window was negative. Zero is meaningful
    /// ("no tolerance at all"); below zero is not.
    #[error("{what} must not be negative: {value}")]
    NegativeWindow {
        /// Which knob was refused.
        what: &'static str,
        /// The refused value.
        value: i64,
    },

    /// Two `Fixed` values that must be comparable carried different decimal
    /// scales and could not be reconciled losslessly.
    #[error("{what}: scales {left} and {right} are not reconcilable")]
    InconsistentScale {
        /// Where the mismatch was found.
        what: &'static str,
        /// Scale of the first value.
        left: u8,
        /// Scale of the second value.
        right: u8,
    },

    /// A quote contradicted itself: an empty depth ladder, a top of book that
    /// is not the best level, a ladder with a hole or a wrong-way step, or a
    /// correction with nothing to attach it to.
    #[error("quote is internally inconsistent: {reason}")]
    InconsistentQuote {
        /// Which invariant was broken.
        reason: String,
    },

    /// A quantity that must be positive (trade size, price on a live level)
    /// was zero or negative.
    #[error("{what} must be positive, got {value}")]
    NonPositive {
        /// Which quantity was refused.
        what: &'static str,
        /// The refused raw value.
        value: i64,
    },

    /// The aggregator was configured for a timeframe it does not aggregate.
    /// S8 E-3 owns the 1s and 1m live roll-up only; every higher timeframe has
    /// a single source of truth in `stock-data::resample`.
    #[error("timeframe {0} is not a live aggregation target (S1 and M1 only)")]
    UnsupportedTimeframe(&'static str),

    /// A trade for a different instrument reached a per-instrument aggregator.
    #[error("aggregator is bound to {bound}, received {received}")]
    InstrumentMismatch {
        /// Instrument the aggregator was bound to by its first trade.
        bound: String,
        /// Instrument that arrived.
        received: String,
    },

    /// A bar was assembled with a field set its status forbids (prices on a
    /// `MISSING` bar, or no prices on a `TRADED` one).
    #[error("bar status {status} is inconsistent with its fields: {reason}")]
    InconsistentBar {
        /// Status that was claimed.
        status: &'static str,
        /// Which field contradicted it.
        reason: String,
    },

    /// `start_session` was called twice, or after the first print had already
    /// opened the session frame. Re-anchoring it would move the close
    /// watermark backwards over bars that already shipped.
    #[error("a session frame is already open at interval {interval_start_ns}")]
    SessionAlreadyOpen {
        /// Interval the existing session frame starts at.
        interval_start_ns: i64,
    },

    /// A registry document could not be parsed as TOML or JSON.
    #[error("provider registry could not be parsed: {0}")]
    ConfigParse(String),

    /// A registry document listed the same capability twice; which route wins
    /// would depend on file order.
    #[error("capability {0} is declared more than once")]
    DuplicateCapability(String),

    /// A capability, provider id or semantic annotation was blank.
    #[error("registry field {field} must be non-blank (capability {capability})")]
    BlankRegistryField {
        /// Capability the offending route belongs to.
        capability: String,
        /// Field that was blank.
        field: &'static str,
    },

    /// A provider appeared twice in one route, or a fallback repeated the
    /// primary. Retry order would then depend on de-duplication luck.
    #[error("capability {capability} lists provider {provider} more than once")]
    DuplicateProviderRef {
        /// Capability the offending route belongs to.
        capability: String,
        /// Provider that repeated.
        provider: String,
    },

    /// A route named a provider with no budget entry. Calling a provider whose
    /// rate, quota and cost ceiling are unknown is exactly the quota storm
    /// IN-0046 exists to prevent.
    #[error("capability {capability} routes to provider {provider}, which has no budget entry")]
    UnbudgetedProvider {
        /// Capability the offending route belongs to.
        capability: String,
        /// Provider without a budget.
        provider: String,
    },

    /// A budget entry that no route references. Dead configuration silently
    /// diverges from the routes it is supposed to bound.
    #[error("budget entry {0} is not referenced by any capability route")]
    OrphanBudget(String),

    /// A budget number that cannot bound anything (`0` requests per second can
    /// never acquire, a negative cost cap is not a cap).
    #[error("budget for {provider}: {field} is invalid ({reason})")]
    InvalidBudget {
        /// Provider the budget belongs to.
        provider: String,
        /// Field that was refused.
        field: &'static str,
        /// Why it was refused.
        reason: String,
    },

    /// A capability was asked for that the registry does not route.
    #[error("capability {0} is not in the provider registry")]
    UnknownCapability(String),

    /// A provider was addressed that the ledger or health map does not know.
    #[error("provider {0} is not registered")]
    UnknownProvider(String),

    /// A caller asked for a more privileged budget class than the route
    /// declares. Research must not be able to spend the live-truth reserve.
    #[error("capability {capability} is declared {declared}, but the call asked for {requested}")]
    PriorityEscalation {
        /// Capability that was addressed.
        capability: String,
        /// Priority the registry declares.
        declared: crate::orchestrator::budget::BudgetPriority,
        /// Priority the caller asked for.
        requested: crate::orchestrator::budget::BudgetPriority,
    },

    /// A route declared `NONE` equivalence and listed fallbacks anyway.
    #[error("capability {capability} is NONE-equivalent but lists {fallbacks} fallback(s)")]
    ContradictoryEquivalence {
        /// Capability the offending route belongs to.
        capability: String,
        /// How many fallbacks were listed.
        fallbacks: usize,
    },

    /// The budget refused the call. `kind` names the ceiling that was hit so
    /// the caller can degrade the right class of work (IN-0046).
    #[error("provider {provider} budget exhausted: {kind}")]
    Exhausted {
        /// Provider that ran out.
        provider: String,
        /// Which ceiling was hit.
        kind: crate::orchestrator::budget::BudgetKind,
    },

    /// A permit was released twice, or was never issued by this ledger.
    /// Trusting the release would silently free a concurrency slot that is
    /// still in flight.
    #[error("permit {seq} for provider {provider} is not outstanding")]
    UnknownPermit {
        /// Provider the permit claimed to belong to.
        provider: String,
        /// Permit sequence number.
        seq: u64,
    },

    /// A fault-profile row is unusable: an incomplete kind table, or a
    /// hysteresis that cannot gate anything.
    #[error("fault profile is invalid: {reason}")]
    InvalidFaultProfile {
        /// Which rule was broken.
        reason: String,
    },

    /// A provider has no row for this fault kind in the active fault profile.
    /// A missing row is a profile gap, not a licence to pick a state.
    #[error("fault profile has no row for provider {provider} / fault {kind}")]
    MissingFaultRow {
        /// Provider that faulted.
        provider: String,
        /// Fault kind that had no row.
        kind: crate::orchestrator::fault_profile::FaultKind,
    },

    /// Integer arithmetic on nanosecond instants or tick values left its range.
    #[error("arithmetic overflowed in {0}")]
    Overflow(&'static str),

    /// A contract string did not match any known variant.
    #[error("unknown contract code: {0}")]
    UnknownCode(String),
}
