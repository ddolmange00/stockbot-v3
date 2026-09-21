//! One error type for the three tools.
//!
//! The split that matters here is **error versus finding**. A file that cannot
//! be converted is not an error: it is a `SKIPPED` row in the report, with its
//! reason, and the run continues (`bars::SkipReason`). An error is reserved for
//! "the tool cannot answer the question at all" — an unreadable root, a
//! malformed rule file, a lake that refuses a commit, an approval token that is
//! not an approval.

use std::path::Path;

use thiserror::Error;

/// Everything the migration tools can fail with.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum MigrateError {
    /// Filesystem failure, with the path that caused it.
    #[error("{path}: {source}")]
    Io {
        /// Path being read, written or renamed.
        path: String,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },

    /// A JSON document could not be parsed or serialised.
    #[error("{path}: invalid JSON: {detail}")]
    Json {
        /// Document path.
        path: String,
        /// Parser message.
        detail: String,
    },

    /// The class-rule TOML could not be parsed.
    #[error("{path}: invalid TOML: {detail}")]
    Toml {
        /// Rule file path (or `<embedded>`).
        path: String,
        /// Parser message.
        detail: String,
    },

    /// A path name is not valid UTF-8, so it cannot appear in a report.
    #[error("{path}: path is not valid UTF-8")]
    NonUtf8Path {
        /// Lossy rendering of the offending path.
        path: String,
    },

    /// An argument is missing, contradictory or out of range.
    #[error("invalid {field}: {reason}")]
    InvalidArgument {
        /// Argument name.
        field: String,
        /// Why it was refused.
        reason: String,
    },

    /// `--apply` was asked for without a valid owner approval token.
    ///
    /// Deliberately its own variant: this is the one refusal an operator is
    /// most likely to hit, and it must never be confused with an IO failure.
    #[error("apply refused: {reason}")]
    ApprovalRefused {
        /// What was wrong with the approval file.
        reason: String,
    },

    /// The retention preflight found reasons not to execute the plan.
    ///
    /// Every reason is carried, not just the first: an operator who fixes one
    /// and re-runs only to hit the next has been told the truth one line at a
    /// time. Nothing has been mutated when this is returned.
    #[error("preflight refused the plan ({} problem(s)):\n  {}", failures.len(), failures.join("\n  "))]
    PreflightFailed {
        /// Every reason, sorted.
        failures: Vec<String>,
    },

    /// An apply journal cannot be used to resume.
    #[error("{path}: journal unusable: {reason}")]
    JournalInvalid {
        /// Journal path.
        path: String,
        /// Why it cannot be trusted.
        reason: String,
    },

    /// An injected stop point ended the apply after `index`.
    ///
    /// Only reachable through `retention::ApplyStop`, which exists so the resume
    /// path can be tested against a real half-applied tree.
    #[error("apply stopped after candidate {index} by an injected stop point")]
    ApplyStopped {
        /// Zero-based index of the last candidate that was applied and
        /// journalled.
        index: usize,
    },

    /// The lake refused a commit or a read.
    #[error(transparent)]
    Lake(#[from] stock_lake::error::LakeError),

    /// A domain contract (instrument id, market code, fixed-point scale) was
    /// violated.
    #[error(transparent)]
    Domain(#[from] stock_domain::error::DomainError),

    /// A pure-kernel contract (bar invariants, calendar) was violated.
    #[error(transparent)]
    Kernel(#[from] stock_data::error::KernelError),

    /// Arrow could not build or read a batch.
    #[error(transparent)]
    Arrow(#[from] arrow::error::ArrowError),
}

impl MigrateError {
    /// Wraps an IO error with the path it happened on.
    pub fn io(path: &Path, source: std::io::Error) -> MigrateError {
        MigrateError::Io {
            path: path.display().to_string(),
            source,
        }
    }

    /// Wraps a JSON parse failure with the document path.
    pub fn json(path: &Path, detail: impl std::fmt::Display) -> MigrateError {
        MigrateError::Json {
            path: path.display().to_string(),
            detail: detail.to_string(),
        }
    }

    /// Wraps an argument refusal.
    pub fn invalid(field: &str, reason: impl Into<String>) -> MigrateError {
        MigrateError::InvalidArgument {
            field: field.to_string(),
            reason: reason.into(),
        }
    }
}
