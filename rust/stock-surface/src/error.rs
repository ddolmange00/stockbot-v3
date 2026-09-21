//! The crate's refusal type.
//!
//! Nothing here is recoverable by substituting a default. A refused call leaves
//! the ledger it was called on **unchanged** (`IMP-CODE-RULES` §10), which is
//! what makes a retried HTTP request safe: either the command was judged, or
//! nothing happened at all.
//!
//! A [`SurfaceError`] is a *contract* failure — a malformed field, a transition
//! the lifecycle forbids, a wire row that contradicts itself. It is not how a
//! command gets refused on policy grounds: an expired command, a stale
//! revision or missing approval evidence is a durable
//! [`crate::command::Rejection`] with a reason code, because
//! `stock-domain/migrations/human.sql` keeps `REJECTED` rows and an operator
//! has to be able to read why.

use stock_domain::error::DomainError;
use stock_domain::human::HumanCommandState;
use thiserror::Error;

/// Every way this crate refuses to build, ingest or transition something.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SurfaceError {
    /// A field failed its own validation — a blank id, a non-positive
    /// timestamp, an expiry that is not after issue.
    #[error("invalid field {field}: {reason}")]
    InvalidField {
        /// Dotted field path.
        field: String,
        /// Why it was refused.
        reason: String,
    },

    /// A wire row omitted a field the domain type requires — a quantity scale
    /// without its raw value, a scenario revision without its id.
    #[error("required field is missing: {0}")]
    MissingField(String),

    /// A contract string did not name a known variant.
    #[error("unknown contract code: {0}")]
    UnknownCode(String),

    /// A transition was asked for a `command_id` the ledger has never seen.
    ///
    /// Durable-before-action (`IMP-60` §3): nothing may be dispatched or
    /// applied before the command exists as a `RECEIVED` row, so "no row" is a
    /// refusal rather than an implicit insert.
    #[error("no command row for {0}")]
    UnknownCommand(String),

    /// The same `command_id` arrived twice carrying a different command.
    ///
    /// A double click is idempotent because the two clicks are the same
    /// command; two different commands sharing an id are not a retry, and
    /// treating them as one would silently drop the second.
    #[error("command id {command_id} is already recorded with different contents")]
    CommandConflict {
        /// The id claimed twice.
        command_id: String,
    },

    /// The command lifecycle was asked for a transition it forbids —
    /// dispatching an applied command, applying one that was never dispatched,
    /// moving a terminal row.
    #[error("illegal command transition {from} -> {to}")]
    IllegalTransition {
        /// State the command was in.
        from: HumanCommandState,
        /// State the caller asked for.
        to: HumanCommandState,
    },

    /// A `human_decision_events` wire row asserted a `divergence` flag that
    /// does not follow from its own `human_action` and `brain_intent`.
    ///
    /// The flag is derived, never believed (`STRATEGY.md` §14): a row that
    /// could restate it would be able to hide a human override behind a
    /// "no divergence" zero.
    #[error("divergence is derived: row states {stated} but human/brain imply {derived}")]
    DivergenceMismatch {
        /// What the row claimed.
        stated: bool,
        /// What the two actions imply.
        derived: bool,
    },

    /// A `stock-domain` contract violation — a scale outside `0..=18`, a blank
    /// instrument id, an unknown quality code.
    #[error("domain contract: {0}")]
    Domain(#[from] DomainError),
}

impl SurfaceError {
    /// Shorthand for [`SurfaceError::InvalidField`].
    pub fn invalid_field(field: &str, reason: &str) -> SurfaceError {
        SurfaceError::InvalidField {
            field: field.to_string(),
            reason: reason.to_string(),
        }
    }
}

/// Rejects a blank or whitespace-only value, labelled with its field path.
pub(crate) fn non_blank(field: &str, value: String) -> Result<String, SurfaceError> {
    if value.trim().is_empty() {
        return Err(SurfaceError::invalid_field(field, "must not be blank"));
    }
    Ok(value)
}

/// Rejects a non-positive epoch-nanosecond timestamp.
///
/// Zero is refused along with negatives: a `0` here is what an unset field
/// looks like after a default, and a decision stamped at the unix epoch is not
/// a decision anyone made.
pub(crate) fn positive_ns(field: &str, value: i64) -> Result<i64, SurfaceError> {
    if value <= 0 {
        return Err(SurfaceError::invalid_field(
            field,
            "must be a positive epoch-nanosecond timestamp",
        ));
    }
    Ok(value)
}
