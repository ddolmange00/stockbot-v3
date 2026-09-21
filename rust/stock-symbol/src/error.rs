//! One error type for the symbol master.
//!
//! The split that matters here is **error versus verdict**. "I do not know what
//! this ticker means" is not an error — it is
//! [`Resolution::Unknown`](crate::resolver::Resolution::Unknown), a value the
//! caller degrades on. An error is reserved for "the ledger itself does not make
//! sense": a malformed event, a duplicate event id, a superseded event that does
//! not exist, an id that is not the canonical shape, or a lake that refused.

use thiserror::Error;

/// Everything the symbol master can fail with.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum SymbolError {
    /// A string is not a canonical opaque id.
    #[error("{value:?} is not a canonical instrument id ({expected})")]
    InvalidCanonicalId {
        /// The rejected text.
        value: String,
        /// The shape it had to have.
        expected: &'static str,
    },

    /// The per-market sequence has no number left to hand out.
    #[error("{market} has issued every canonical id up to {max}; ids are never reused")]
    SequenceExhausted {
        /// Market code.
        market: &'static str,
        /// Largest sequence the id shape can hold.
        max: u32,
    },

    /// A field of an event is missing, blank, out of range or contradicts
    /// another field of the same event.
    #[error("invalid {field}: {reason}")]
    InvalidField {
        /// Field name as it appears on the wire.
        field: &'static str,
        /// Why it was refused.
        reason: String,
    },

    /// The ledger already holds this event id. The ledger is append-only, so a
    /// second event under the same id would silently rewrite history.
    #[error("event {event_id} is already in the ledger; corrections carry a new id + supersedes")]
    DuplicateEvent {
        /// The repeated id.
        event_id: String,
    },

    /// An event supersedes something the ledger does not hold, or something it
    /// already superseded.
    #[error("event {event_id} supersedes {supersedes}, which {reason}")]
    BadSupersedes {
        /// Event carrying the `supersedes` field.
        event_id: String,
        /// Id it names.
        supersedes: String,
        /// Why that id cannot be superseded.
        reason: &'static str,
    },

    /// A later event claims the same record with a revision that is not higher.
    ///
    /// The record key is `(provider, venue/scheme, symbol/code, instrument,
    /// valid_from_ns)`. Replacing one with an equal or lower revision is how a
    /// stale replay silently undoes a correction.
    #[error(
        "event {event_id} restates record {record} at revision {revision}, \
         which does not exceed the committed revision {committed}"
    )]
    StaleRevision {
        /// Event that was refused.
        event_id: String,
        /// Human rendering of the record key.
        record: String,
        /// Revision the event carried.
        revision: u32,
        /// Revision already installed.
        committed: u32,
    },

    /// A commit would change or drop an event the committed generation already
    /// holds.
    ///
    /// The ledger is append-only, and a lake generation is a *snapshot*: the
    /// next generation carries the whole ledger, so "append" means the
    /// committed events are still there, byte for byte, in the same ledger
    /// order, as a prefix of what is being written. A rewritten or reordered
    /// event would publish quietly — the new generation is well formed and
    /// nothing else would notice.
    #[error("symbol_master ledger is append-only: {reason}")]
    LedgerNotAppendOnly {
        /// Which event, and how it differs.
        reason: String,
    },

    /// A committed `symbol_master.v1` batch does not hold the columns the
    /// contract names, or holds a null in a non-nullable column.
    #[error("symbol_master.v1 batch: {reason}")]
    Batch {
        /// What was wrong.
        reason: String,
    },

    /// A domain contract (market code, PIT ordering) was violated.
    #[error(transparent)]
    Domain(#[from] stock_domain::error::DomainError),

    /// The lake refused a commit or a read.
    #[error(transparent)]
    Lake(#[from] stock_lake::error::LakeError),

    /// Arrow could not build or read a batch.
    #[error(transparent)]
    Arrow(#[from] arrow::error::ArrowError),
}

impl SymbolError {
    /// Short, stable code safe to log and count.
    pub const fn code(&self) -> &'static str {
        match self {
            SymbolError::InvalidCanonicalId { .. } => "INVALID_CANONICAL_ID",
            SymbolError::SequenceExhausted { .. } => "SEQUENCE_EXHAUSTED",
            SymbolError::InvalidField { .. } => "INVALID_FIELD",
            SymbolError::DuplicateEvent { .. } => "DUPLICATE_EVENT",
            SymbolError::BadSupersedes { .. } => "BAD_SUPERSEDES",
            SymbolError::StaleRevision { .. } => "STALE_REVISION",
            SymbolError::LedgerNotAppendOnly { .. } => "LEDGER_NOT_APPEND_ONLY",
            SymbolError::Batch { .. } => "BATCH",
            SymbolError::Domain(_) => "DOMAIN",
            SymbolError::Lake(_) => "LAKE",
            SymbolError::Arrow(_) => "ARROW",
        }
    }

    /// Builds an [`SymbolError::InvalidField`].
    pub fn field(field: &'static str, reason: impl Into<String>) -> SymbolError {
        SymbolError::InvalidField {
            field,
            reason: reason.into(),
        }
    }
}
