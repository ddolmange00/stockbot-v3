//! Fact-checked verdicts on close-ratio breaks, as a view input
//! (`break_verdicts.v1`, `stock_domain::canonical::BREAK_VERDICTS_DATASET`;
//! owner decision 2026-10-10).
//!
//! A verdict is read **point in time** like a ledger row: from its
//! availability (the check instant), and on the `DELIVERY` clock only once we
//! had committed it too ([`AsOf::knows`]). A replay of an instant before the
//! check sees the break as pending. Of one session's revisions the latest the
//! instant can read is the verdict (a re-check supersedes the earlier one only
//! once it is knowable).
//!
//! What a verdict does to the series is the view's rule
//! (`super::view`, "Remaining breaks"): only a US break the factors leave
//! standing consults one.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use stock_domain::canonical::BreakVerdictRow;

use crate::adjust::action::{AsOf, Knowable};
use crate::error::KernelError;

/// The verdict a check reached (`BREAK_VERDICT_KINDS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum BreakVerdictKind {
    /// A dated market event moved the price: the series is continuous.
    RealMove,
    /// A stored bar is wrong: the series is cut there until the bar is corrected.
    DataError,
    /// A split the check confirmed.
    Split,
    /// A reverse split the check confirmed.
    ReverseSplit,
    /// A spin-off the check found.
    Spinoff,
    /// Another corporate event (a special cash distribution, a listing of a
    /// different security under the ticker).
    OtherAction,
}

impl BreakVerdictKind {
    /// Stable code (the dataset's `verdict`).
    pub const fn code(self) -> &'static str {
        match self {
            BreakVerdictKind::RealMove => "REAL_MOVE",
            BreakVerdictKind::DataError => "DATA_ERROR",
            BreakVerdictKind::Split => "SPLIT",
            BreakVerdictKind::ReverseSplit => "REVERSE_SPLIT",
            BreakVerdictKind::Spinoff => "SPINOFF",
            BreakVerdictKind::OtherAction => "OTHER_ACTION",
        }
    }

    /// The kind of a code.
    pub fn from_code(code: &str) -> Result<BreakVerdictKind, KernelError> {
        Ok(match code {
            "REAL_MOVE" => BreakVerdictKind::RealMove,
            "DATA_ERROR" => BreakVerdictKind::DataError,
            "SPLIT" => BreakVerdictKind::Split,
            "REVERSE_SPLIT" => BreakVerdictKind::ReverseSplit,
            "SPINOFF" => BreakVerdictKind::Spinoff,
            "OTHER_ACTION" => BreakVerdictKind::OtherAction,
            other => {
                return Err(KernelError::InvalidParameter {
                    name: "verdict",
                    reason: format!("unknown break verdict {other:?}"),
                });
            }
        })
    }

    /// A corporate action the check found (the ledger's to adjust for).
    pub const fn is_action(self) -> bool {
        matches!(
            self,
            BreakVerdictKind::Split
                | BreakVerdictKind::ReverseSplit
                | BreakVerdictKind::Spinoff
                | BreakVerdictKind::OtherAction
        )
    }
}

/// One committed verdict row, typed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BreakVerdict {
    /// Immutable row id.
    pub verdict_id: String,
    /// Permanent id.
    pub instrument_id: String,
    /// Session of the bar after the break (`Date32`, market-local).
    pub session_date: i32,
    /// The verdict.
    pub kind: BreakVerdictKind,
    /// When it became knowable (the check instant).
    pub available_at_ns: i64,
    /// Our commit.
    pub ingested_at_ns: i64,
    /// Row revision.
    pub revision: u32,
}

impl BreakVerdict {
    /// The typed view of a committed row (already validated by the reader).
    pub fn from_row(row: &BreakVerdictRow<'_>) -> Result<BreakVerdict, KernelError> {
        Ok(BreakVerdict {
            verdict_id: row.verdict_id.to_string(),
            instrument_id: row.instrument_id.to_string(),
            session_date: row.session_date,
            kind: BreakVerdictKind::from_code(row.verdict)?,
            available_at_ns: row.available_at_ns,
            ingested_at_ns: row.ingested_at_ns,
            revision: row.revision,
        })
    }

    /// Whether a view at `as_of` reads it ([`AsOf::knows`]: its availability,
    /// and on the `DELIVERY` clock our commit too).
    pub fn knowable(&self, as_of: &AsOf) -> bool {
        as_of.knows(Knowable::At(self.available_at_ns), self.ingested_at_ns)
    }

    /// The first instant a `DELIVERY` view reads it.
    pub fn knowable_from(&self) -> i64 {
        self.available_at_ns.max(self.ingested_at_ns)
    }
}

/// `instrument_id`'s verdicts a view at `as_of` reads, by session: the latest
/// knowable revision of each (rows of other instruments are ignored).
pub fn verdicts_as_of<'a>(
    verdicts: &'a [BreakVerdict],
    instrument_id: &str,
    as_of: &AsOf,
) -> BTreeMap<i32, &'a BreakVerdict> {
    let mut out: BTreeMap<i32, &BreakVerdict> = BTreeMap::new();
    for verdict in verdicts {
        if verdict.instrument_id != instrument_id || !verdict.knowable(as_of) {
            continue;
        }
        let slot = out.entry(verdict.session_date).or_insert(verdict);
        if (verdict.revision, &verdict.verdict_id) > (slot.revision, &slot.verdict_id) {
            *slot = verdict;
        }
    }
    out
}
