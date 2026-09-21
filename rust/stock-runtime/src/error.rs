//! Single error type for every runtime-kernel refusal.
//!
//! Nothing here is recoverable by substituting a default. A refused envelope is
//! handed back to the caller unchanged (`IMP-CODE-RULES` §10): the runtime
//! kernel never discards an event to make an error go away, because a dropped
//! P0/P1/P2 event is exactly the failure `plan/impl/IMP-40-LIFECYCLE.md` §3
//! forbids.
//!
//! Queue admission failures are **not** in this enum — they carry the refused
//! envelope with them and live in [`crate::queue::Overload`]. What is here are
//! the construction-time refusals: a malformed id, a capacity of zero, a class
//! that has no in-process queue, a threshold table that is not ordered.

use thiserror::Error;

/// Every way the runtime kernel refuses to build or configure something.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RuntimeError {
    /// A field failed its own validation — a blank id, a zero capacity, a
    /// ratio above 100 %, a recovery count of zero.
    #[error("invalid field {field}: {reason}")]
    InvalidField {
        /// Dotted field path.
        field: String,
        /// Why it was refused.
        reason: String,
    },

    /// The envelope's [`stock_domain::time::OrderingKey::priority_class`] does
    /// not match the class its payload kind resolves to.
    ///
    /// Refused rather than corrected: the ordering key is what the whole system
    /// sorts by, so a mis-tagged key would make one event sort in a place no
    /// other component agrees with.
    #[error(
        "priority class mismatch: payload kind {kind} resolves to {expected} but the ordering key carries {found}"
    )]
    PriorityClassMismatch {
        /// Contract code of the payload kind.
        kind: &'static str,
        /// Class the payload kind resolves to, as `OrderingKey` encodes it.
        expected: u8,
        /// Class the ordering key actually carried.
        found: u8,
    },

    /// This priority class has no in-process queue. P5 research runs as its own
    /// process/job (`IMP-40` §3), so there is nothing here to construct.
    #[error("priority class {0} has no in-process queue")]
    OutOfProcess(&'static str),

    /// A contract string did not name a known variant.
    #[error("unknown code: {0}")]
    UnknownCode(String),
}

impl RuntimeError {
    /// Shorthand for [`RuntimeError::InvalidField`].
    pub(crate) fn invalid(field: &str, reason: &str) -> RuntimeError {
        RuntimeError::InvalidField {
            field: field.to_string(),
            reason: reason.to_string(),
        }
    }
}
