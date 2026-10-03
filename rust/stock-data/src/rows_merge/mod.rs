//! Pre-commit merges of the non-bar collectors — the Rust port of the Python merges that decide what
//! a committed `events` / `features` / `fundamentals` generation becomes when a collection arrives
//! (`plan/DAT.md` CLEAN-4, following the STR-25 S6 bars-merge pattern):
//!
//! * [`events`] — `python/stockbot_io/normalize/events.py` `merge_events`: first receipt, the next
//!   revision when the payload changes, a hold when the new payload is less complete (DART);
//! * [`features`] — `jobs/ingest_market_context.py` `merge_rows`: first receipt wins, a changed value
//!   is a conflict line, never an overwrite (`_open_commit`, `ingest_symbol_features` share it);
//! * [`immutable`] — `jobs/ingest_events.py` `merge_rows`: SEC events are immutable, a replay must be
//!   the same content;
//! * [`fundamentals`] — `jobs/ingest_fundamentals.py` `merge_rows`: an as-filed DART source revision
//!   is immutable, a later filing of the same logical fact is the next revision (`fact_id` rehashed).
//!
//! A merge decides **which rows** the snapshot holds and in which order; the binding hands back the
//! caller's own rows (copied, or with the replaced columns). The Python originals' observable
//! behaviour — snapshot order, counts, message text, error class and text — is the contract:
//! `tests/golden_rows_merge.rs` replays `tests/fixtures/rows_merge_parity.json`, which the Python
//! originals produced (`tests/fixtures/gen_rows_merge_parity.py`).

pub mod events;
pub mod features;
pub mod fundamentals;
pub mod immutable;
pub mod scalar;

use std::fmt;

/// How a merge refuses, kept apart because the Python callers raised different classes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MergeError {
    /// `RuntimeError(message)`.
    Runtime(String),
    /// `KeyError(column)` — a replayed row names a column the committed row does not have.
    MissingColumn(String),
    /// `TypeError(message)` — a sort key Python could not have compared.
    Type(String),
}

impl fmt::Display for MergeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MergeError::Runtime(m) | MergeError::Type(m) => f.write_str(m),
            MergeError::MissingColumn(c) => {
                write!(f, "{}", crate::bars_ingest::pyrepr::str_repr(c))
            }
        }
    }
}

impl std::error::Error for MergeError {}
