//! Bars ingest — the computation between a collector's parsed source values and a committed
//! `bars` generation (STR-25 S6; the Rust port of `python/stockbot_io/normalize/bars.py`,
//! `jobs/ingest_bars.py` `snapshot_for_commit` and the bar assembly of
//! `providers/kis_minute.py`).
//!
//! The collectors keep the source call and the source-text parse (`decimal_of`/`integer_of`
//! produce exact `Decimal`s); everything after that is here:
//!
//! * [`rows`] — exact decimals → integer ticks and the row's `price_scale`;
//! * [`merge`] — the snapshot merge with correction revisions and source conflicts;
//! * [`markers`] — the `coverage:`/`bar-status:` lineage markers and their parse;
//! * [`snapshot`] — the commit plan of one partition (status reconciliation, lineage union, the CAS
//!   slot);
//! * [`minute`] — the KIS 1-minute bar checks and the KR cumulative-turnover chain;
//! * [`panel`] — the daily panel the per-date ledgers' readers moved to (PIT revision choice, session
//!   row counts, collected sessions);
//! * [`scan`] — the partition scans the backfill jobs plan with (turnover ranking, other sources'
//!   last bar, held bars).
//!
//! The Python originals' observable behaviour is the contract, byte for byte: the same rows, the
//! same counts, the same lineage, and the same message text (messages are what job manifests
//! carry). `tests/golden_bars_ingest.rs` replays `tests/fixtures/bars_ingest_parity.json`, which
//! the Python originals produced. Where Python would round past its 28-digit context, this module
//! refuses instead ([`decimal::DecimalError::Precision`]) — no bar value comes near that.

pub mod decimal;
pub mod markers;
pub mod merge;
pub mod minute;
pub mod panel;
pub mod pyrepr;
pub mod rows;
pub mod scan;
pub mod snapshot;

use std::fmt;

/// The four ways the Python originals fail, kept apart because callers catch them apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IngestError {
    /// `NormalizeError` — a row or marker that breaks the contract.
    Normalize(String),
    /// `BarConflictError` — a committed bar this collection disagrees with in a way a correction
    /// does not explain.
    Conflict(String),
    /// `RuntimeError` — the lake state cannot take a snapshot (quarantine, id notation, `CURRENT`).
    Runtime(String),
    /// `decimal.InvalidOperation` — a NaN compared, `inf - inf`.
    InvalidOperation,
}

impl fmt::Display for IngestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IngestError::Normalize(m) | IngestError::Conflict(m) | IngestError::Runtime(m) => {
                f.write_str(m)
            }
            IngestError::InvalidOperation => f.write_str("[<class 'decimal.InvalidOperation'>]"),
        }
    }
}

impl std::error::Error for IngestError {}

/// `bars_schema` 14 columns, declaration order.
pub const BARS_COLUMNS: [&str; 14] = [
    "instrument_id",
    "market",
    "ts_ns",
    "open",
    "high",
    "low",
    "close",
    "price_scale",
    "volume",
    "turnover",
    "pit_available_at_ns",
    "quality",
    "source_id",
    "revision",
];
