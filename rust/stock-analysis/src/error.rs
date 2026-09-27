//! One error type for the crate; every variant names what failed, never a secret.

/// Why an ingest, compute or read did not complete.
#[derive(Debug, thiserror::Error)]
pub enum AnalysisError {
    /// The lake refused a read or a commit.
    #[error("lake: {0}")]
    Lake(#[from] stock_lake::error::LakeError),
    /// An Arrow array could not be built or read.
    #[error("arrow: {0}")]
    Arrow(#[from] arrow::error::ArrowError),
    /// The collector's staging file could not be read.
    #[error("staging: {0}")]
    Staging(#[from] rusqlite::Error),
    /// A file could not be read.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// A value broke the dataset contract (column, row and reason in the message).
    #[error("{0}")]
    Invalid(String),
    /// A committed file does not verify (named in the message) — the stored data, not the
    /// caller's input, is at fault.
    #[error("{0}")]
    Corrupt(String),
}

/// `Result` of this crate.
pub type Result<T> = std::result::Result<T, AnalysisError>;

pub(crate) fn invalid(message: impl Into<String>) -> AnalysisError {
    AnalysisError::Invalid(message.into())
}
