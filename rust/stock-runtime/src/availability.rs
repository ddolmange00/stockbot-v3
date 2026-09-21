//! Training-row availability (`plan/impl/IMP-70-VALIDATION.md` §3, `IN-0087`,
//! `plan/MEA.md` MEA-15).
//!
//! [`crate::trial::purge`] removes training *intervals* whose label window
//! reaches into a test window. This module answers the question one level down,
//! about a single row: **was everything this row states actually knowable by the
//! moment the model was fitted?**
//!
//! §3 gives five axes every row carries —
//!
//! ```text
//! feature_available_at_max
//! label_window_start
//! label_window_end
//! label_available_at
//! training_cutoff
//! ```
//!
//! — and two conditions over them:
//!
//! ```text
//! feature_available_at_max <= training_cutoff
//! label_available_at       <= training_cutoff
//! ```
//!
//! with one consequence: *위반 row 학습 금지*. The second condition is
//! `IN-0087`'s *live 아직 미성숙 label은 training set에 포함 금지* — a label whose
//! horizon has not finished resolving is not a fact yet, and a row carrying one
//! teaches the model the future.
//!
//! Both conditions are reported, never just the first: a row that fails both is
//! a different repair from a row that fails one, and stopping at the first
//! breach would hide half of it ([`AvailabilityViolation`] holds a list rather
//! than a single breach for exactly this reason).
//!
//! [`select_trainable`] is the batch form and keeps the caller's row order in
//! both of its lists, so a selection reads the same however the rows were
//! assembled — the same determinism rule [`crate::trial::PurgeResult`] follows.
//!
//! Purity matches the rest of the crate: no clock, no I/O, no floating point.
//! Every instant is an `_ns` argument.

use crate::error::TrialError;

/// Named, unvalidated inputs for a [`RowAvailability`] — and its wire shape.
///
/// A struct literal rather than a five-argument constructor: all five axes are
/// `i64` nanosecond instants, so positional construction is exactly the shape
/// where `label_window_end_ns` silently lands in `label_available_at_ns` and the
/// row still looks well formed. One struct serves both roles, so a row read from
/// JSON and a row built in Rust cannot accept different documents.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RowAvailabilityDraft {
    /// The latest `available_at` over every feature the row reads.
    pub feature_available_at_max_ns: i64,
    /// Start of the window the label is measured over.
    pub label_window_start_ns: i64,
    /// End of that window.
    pub label_window_end_ns: i64,
    /// When the label became a fact — never before its window ends.
    pub label_available_at_ns: i64,
    /// The cutoff of the split this row was prepared for.
    pub training_cutoff_ns: i64,
}

/// The five availability axes `IMP-70` §3 requires on every training row.
///
/// Fields are private and [`RowAvailability::try_from`] is the only way to build
/// one — including from serde — because the row *is* the leak check. §3 makes
/// the availability metadata authoritative ("purge/embargo 를 써도 availability
/// 메타가 정본", `STRATEGY.md` §11), so a row whose label window runs backwards
/// would pass a check about a window that never existed.
///
/// Three invariants, and deliberately no more:
/// `label_window_start_ns <= label_window_end_ns <= label_available_at_ns` —
/// a label cannot be known before the window it summarises has ended — and
/// `feature_available_at_max_ns >= 0`. §3 states no relation between
/// `training_cutoff_ns` and the rest, so none is enforced: whether the cutoff
/// precedes or follows the label window is the very thing
/// [`RowAvailability::check`] decides, and a constructor that refused one side
/// of it would turn a reportable violation into an unconstructable row.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "RowAvailabilityDraft")]
pub struct RowAvailability {
    feature_available_at_max_ns: i64,
    label_window_start_ns: i64,
    label_window_end_ns: i64,
    label_available_at_ns: i64,
    training_cutoff_ns: i64,
}

impl TryFrom<RowAvailabilityDraft> for RowAvailability {
    type Error = TrialError;

    /// # Errors
    ///
    /// [`TrialError::InvalidField`] for a negative
    /// `feature_available_at_max_ns`, a label window that runs backwards, or a
    /// `label_available_at_ns` before the window it summarises ends.
    fn try_from(draft: RowAvailabilityDraft) -> Result<Self, Self::Error> {
        if draft.feature_available_at_max_ns < 0 {
            return Err(TrialError::invalid(
                "row_availability.feature_available_at_max_ns",
                "must not be negative",
            ));
        }
        if draft.label_window_end_ns < draft.label_window_start_ns {
            return Err(TrialError::invalid(
                "row_availability.label_window_end_ns",
                "must not precede label_window_start_ns",
            ));
        }
        if draft.label_available_at_ns < draft.label_window_end_ns {
            return Err(TrialError::invalid(
                "row_availability.label_available_at_ns",
                "must not precede label_window_end_ns",
            ));
        }
        Ok(RowAvailability {
            feature_available_at_max_ns: draft.feature_available_at_max_ns,
            label_window_start_ns: draft.label_window_start_ns,
            label_window_end_ns: draft.label_window_end_ns,
            label_available_at_ns: draft.label_available_at_ns,
            training_cutoff_ns: draft.training_cutoff_ns,
        })
    }
}

impl RowAvailability {
    /// The latest `available_at` over every feature the row reads.
    pub const fn feature_available_at_max_ns(self) -> i64 {
        self.feature_available_at_max_ns
    }

    /// Start of the window the label is measured over.
    pub const fn label_window_start_ns(self) -> i64 {
        self.label_window_start_ns
    }

    /// End of that window.
    pub const fn label_window_end_ns(self) -> i64 {
        self.label_window_end_ns
    }

    /// When the label became a fact.
    pub const fn label_available_at_ns(self) -> i64 {
        self.label_available_at_ns
    }

    /// The cutoff of the split this row was prepared for (§3's fifth axis).
    ///
    /// Carried on the row because §3 requires it there, and it is the **only**
    /// cutoff this row is ever judged against: [`RowAvailability::check`] reads
    /// it, and a fold cutoff handed to [`RowAvailability::check_for_fold`] or
    /// [`select_trainable`] must equal it. A later cutoff cannot turn a row that
    /// was illegal for its recorded fold into a trainable one without minting
    /// a new row (GPT-AUTO-CHECK-0022 P0).
    pub const fn training_cutoff_ns(self) -> i64 {
        self.training_cutoff_ns
    }

    /// Whether this row may be fitted on, against the cutoff it records
    /// (`IMP-70` §3).
    ///
    /// # Errors
    ///
    /// [`AvailabilityViolation`] carrying every §3 condition the row breaks —
    /// both of them when both are broken.
    pub fn check(self) -> Result<(), AvailabilityViolation> {
        let training_cutoff_ns = self.training_cutoff_ns;
        let mut breaches = Vec::new();
        if self.feature_available_at_max_ns > training_cutoff_ns {
            breaches.push(AvailabilityBreach::FeatureAfterCutoff {
                feature_available_at_max_ns: self.feature_available_at_max_ns,
                training_cutoff_ns,
            });
        }
        if self.label_available_at_ns > training_cutoff_ns {
            breaches.push(AvailabilityBreach::LabelAfterCutoff {
                label_available_at_ns: self.label_available_at_ns,
                training_cutoff_ns,
            });
        }
        if breaches.is_empty() {
            return Ok(());
        }
        Err(AvailabilityViolation { breaches })
    }

    /// [`RowAvailability::check`] for a caller that names the fold it is
    /// assembling: the fold's cutoff must be the one the row records.
    ///
    /// A row is prepared for one split. Judging it against another cutoff is
    /// not a re-evaluation but a different row, so the mismatch is refused
    /// before either §3 condition is looked at, and the two instants are
    /// carried in the breach so the audit shows which fold asked.
    ///
    /// # Errors
    ///
    /// [`AvailabilityViolation`] with [`AvailabilityBreach::CutoffMismatch`]
    /// when `fold_cutoff_ns != self.training_cutoff_ns()`, else whatever
    /// [`RowAvailability::check`] refuses.
    pub fn check_for_fold(self, fold_cutoff_ns: i64) -> Result<(), AvailabilityViolation> {
        if fold_cutoff_ns != self.training_cutoff_ns {
            return Err(AvailabilityViolation {
                breaches: vec![AvailabilityBreach::CutoffMismatch {
                    recorded_cutoff_ns: self.training_cutoff_ns,
                    requested_cutoff_ns: fold_cutoff_ns,
                }],
            });
        }
        self.check()
    }
}

/// One §3 condition a row breaks.
///
/// The instants are carried, not just the verdict: a row rejected for being
/// 3 ms late and a row rejected for being three months late are different
/// findings, and a reason code alone cannot tell a pipeline bug from a fold
/// boundary.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum AvailabilityBreach {
    /// `feature_available_at_max > training_cutoff`: the row states a feature
    /// value that was not knowable when the model was fitted.
    FeatureAfterCutoff {
        /// The latest feature availability the row carries.
        feature_available_at_max_ns: i64,
        /// The cutoff it was checked against.
        training_cutoff_ns: i64,
    },
    /// `label_available_at > training_cutoff`: the label is not mature yet
    /// (`IN-0087` *live 아직 미성숙 label은 training set에 포함 금지*).
    LabelAfterCutoff {
        /// When the label becomes a fact.
        label_available_at_ns: i64,
        /// The cutoff it was checked against.
        training_cutoff_ns: i64,
    },
    /// The fold asked about a cutoff other than the one the row records: the
    /// row belongs to another split and cannot be laundered into this one.
    CutoffMismatch {
        /// The cutoff the row was prepared for.
        recorded_cutoff_ns: i64,
        /// The cutoff the caller asked about.
        requested_cutoff_ns: i64,
    },
}

impl AvailabilityBreach {
    /// Stable contract string, for the reject ledger a consumer writes.
    pub const fn code(self) -> &'static str {
        match self {
            AvailabilityBreach::FeatureAfterCutoff { .. } => "FEATURE_AFTER_CUTOFF",
            AvailabilityBreach::LabelAfterCutoff { .. } => "LABEL_IMMATURE",
            AvailabilityBreach::CutoffMismatch { .. } => "CUTOFF_MISMATCH",
        }
    }

    /// How far past the cutoff the row reaches, in nanoseconds — always
    /// positive for the two §3 conditions, since a breach is what constructed
    /// it; for a cutoff mismatch, `requested - recorded` (signed).
    pub const fn overshoot_ns(self) -> i64 {
        match self {
            AvailabilityBreach::FeatureAfterCutoff {
                feature_available_at_max_ns: at_ns,
                training_cutoff_ns,
            }
            | AvailabilityBreach::LabelAfterCutoff {
                label_available_at_ns: at_ns,
                training_cutoff_ns,
            } => at_ns.saturating_sub(training_cutoff_ns),
            AvailabilityBreach::CutoffMismatch {
                recorded_cutoff_ns,
                requested_cutoff_ns,
            } => requested_cutoff_ns.saturating_sub(recorded_cutoff_ns),
        }
    }
}

impl core::fmt::Display for AvailabilityBreach {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// Why a row may not be fitted on (`IMP-70` §3 *위반 row 학습 금지*).
///
/// A list rather than a single breach: §3 states two independent conditions and
/// a row can break both. Reporting only the first one found would make a row
/// look repairable by fixing one axis when it is not. The field is private, so
/// "non-empty, in condition order" stays a guarantee rather than a habit.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AvailabilityViolation {
    breaches: Vec<AvailabilityBreach>,
}

impl AvailabilityViolation {
    /// Every condition this row breaks, feature condition first — never empty.
    pub fn breaches(&self) -> &[AvailabilityBreach] {
        &self.breaches
    }

    /// The contract strings of [`AvailabilityViolation::breaches`], in the same
    /// order.
    pub fn codes(&self) -> Vec<&'static str> {
        self.breaches.iter().map(|b| b.code()).collect()
    }
}

impl core::fmt::Display for AvailabilityViolation {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.codes().join(", "))
    }
}

/// What [`select_trainable`] decided about each row.
///
/// Both lists hold indices into the input slice and are in the caller's order,
/// so the selection reads the same however the rows were assembled. Fields are
/// private so that ordering stays a guarantee.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    kept: Vec<usize>,
    rejected: Vec<(usize, AvailabilityViolation)>,
}

impl Selection {
    /// Indices of the rows that may be fitted on, ascending.
    pub fn kept(&self) -> &[usize] {
        &self.kept
    }

    /// Indices of the refused rows with their violations, ascending by index.
    pub fn rejected(&self) -> &[(usize, AvailabilityViolation)] {
        &self.rejected
    }

    /// Why the row at `index` was refused, if it was.
    pub fn violation(&self, index: usize) -> Option<&AvailabilityViolation> {
        self.rejected
            .iter()
            .find(|(at, _)| *at == index)
            .map(|(_, violation)| violation)
    }
}

/// Splits rows into the ones a model may be fitted on and the ones §3 forbids,
/// for the fold whose cutoff is `fold_cutoff_ns`.
///
/// Each row is judged by [`RowAvailability::check_for_fold`]: a row prepared
/// for another cutoff is rejected as `CUTOFF_MISMATCH`, never re-read under
/// this fold's cutoff (GPT-AUTO-CHECK-0022 P0 — a later cutoff must not admit
/// a row its own fold refused).
///
/// Deterministic and order-preserving: the rows are visited in the order given
/// and each index lands in exactly one list, so two callers holding the same
/// rows in the same order get the same selection, and a row's fate never depends
/// on its neighbours.
pub fn select_trainable(rows: &[RowAvailability], fold_cutoff_ns: i64) -> Selection {
    let mut kept = Vec::new();
    let mut rejected = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        match row.check_for_fold(fold_cutoff_ns) {
            Ok(()) => kept.push(index),
            Err(violation) => rejected.push((index, violation)),
        }
    }
    Selection { kept, rejected }
}
