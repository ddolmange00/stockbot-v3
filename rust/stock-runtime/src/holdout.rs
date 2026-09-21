//! The `FINAL_UNTOUCHED` open ledger (`plan/impl/IMP-70-VALIDATION.md` §2,
//! `STRATEGY.md` §11, `plan/MEA.md` MEA-15).
//!
//! [`crate::trial`] answers *which experiment is this*. This module answers the
//! one question that decides whether an experiment's result may back a
//! promotion: **has the final holdout already been looked at, and is what looked
//! at it still the thing being promoted?**
//!
//! §2 gives the ledger row — `holdout_id`, `opened_at`, `actor`,
//! `strategy_version`, `purpose`, `result_ref` — and one rule about it:
//!
//! > FINAL_UNTOUCHED 본 뒤 코드/feature/PM/cost가 바뀌면 더 이상 untouched라고
//! > 부르지 않는다.
//!
//! That rule is a comparison, so the row has to carry what it is compared
//! against: the four axes as they stood **at the moment the holdout was
//! opened**. [`VersionTuple`] is those four axes, and §2's `strategy_version`
//! is its first one rather than a second copy — two fields that must always
//! agree are two fields that can disagree. Everything else about the row is
//! §2's list verbatim; [`HoldoutAccess`] adds no seventh fact.
//!
//! [`HoldoutLedger`] is append-only in the strongest sense available in Rust:
//! there is no `remove`, no `clear`, no `&mut` reaching a recorded row, and a
//! refused [`HoldoutLedger::open`] leaves the ledger byte-identical
//! (`STRATEGY.md` §11 *결과 삭제 금지*). The two refusals are the two ways a
//! usage record stops being a usage record — a budget that keeps giving
//! (`TrialError::HoldoutExhausted`) and a clock that runs backwards
//! (`TrialError::HoldoutAccessRegression`).
//!
//! Purity matches the rest of the crate: no clock, no I/O, no floating point.
//! `opened_at_ns` is an argument, never a reading.

use std::collections::BTreeMap;

use crate::error::TrialError;
use crate::trial::{CostModelVersion, FeatureRevision, HoldoutId, PolicyVersion, StrategyVersion};

/// Rejects a blank or whitespace-only value.
///
/// The same rule `trial::non_blank` applies. It is re-stated rather than
/// shared because `trial`'s copy is module-private and this module may not
/// widen another module's surface; the error type and the message are
/// identical, so the two cannot drift into different notions of "blank".
fn non_blank(field: &str, value: String) -> Result<String, TrialError> {
    if value.trim().is_empty() {
        return Err(TrialError::invalid(field, "must not be blank"));
    }
    Ok(value)
}

/// Declares a validated string identifier: non-blank, `as_str`, `Display` and
/// transparent `Serialize`.
///
/// The same shape `trial::trial_id!` generates, for the three §2 row fields
/// that have no existing newtype. The macro is local because `macro_rules!` in
/// `trial` is not exported.
macro_rules! holdout_id {
    ($(#[$meta:meta])* $name:ident, $field:literal) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            #[doc = concat!("Rejects a blank `", $field, "`.")]
            ///
            /// # Errors
            ///
            /// [`TrialError::InvalidField`] for an empty or whitespace-only
            /// value.
            pub fn new(value: impl Into<String>) -> Result<$name, TrialError> {
                Ok($name(non_blank($field, value.into())?))
            }

            /// The validated value.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl core::fmt::Display for $name {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

holdout_id!(
    /// Who opened the holdout (`IMP-70` §2 `actor`).
    ///
    /// A person or an automated job, named. "The system" is not an actor: the
    /// point of the field is that a later reader can ask the opener what they
    /// were looking for.
    Actor,
    "holdout_access.actor"
);
holdout_id!(
    /// Why the holdout was opened (`IMP-70` §2 `purpose`).
    ///
    /// Free text rather than an enum: §2 fixes no vocabulary, and inventing one
    /// here would force every future opening into a list written before the
    /// openings existed. Blank is still refused — an unexplained opening of the
    /// final holdout is the thing the ledger exists to make impossible.
    AccessPurpose,
    "holdout_access.purpose"
);
holdout_id!(
    /// Where the result of this opening is recorded (`IMP-70` §2 `result_ref`).
    ///
    /// The reference is required, not optional: `STRATEGY.md` §11 forbids
    /// deleting results, and an opening whose result points nowhere is a
    /// deletion that never had to happen.
    ResultRef,
    "holdout_access.result_ref"
);

/// The four axes §2 watches, in the order it names them: *코드/feature/PM/cost*.
///
/// Public because it is the contract's own field order and
/// [`HoldoutStatus::Burned`] reports axis names drawn from it — a caller
/// rendering the refusal can match on these strings instead of parsing a
/// message.
pub const VERSION_AXES: [&str; 4] = [
    "strategy_version",
    "feature_revision",
    "pm_policy_version",
    "cost_model_version",
];

/// Untrusted on-the-wire shape of [`VersionTuple`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VersionTupleWire {
    /// Strategy version — §2's own `strategy_version` row field.
    pub strategy_version: String,
    /// Feature-definition revision.
    pub feature_revision: String,
    /// Position-management policy version.
    pub pm_policy_version: String,
    /// Cost-model version.
    pub cost_model_version: String,
}

/// The state of the four watched axes at one instant (`IMP-70` §2's
/// *코드/feature/PM/cost*).
///
/// Fields are private and [`VersionTuple::new`] takes the four already-validated
/// newtypes, so a tuple cannot carry a blank axis however it was built —
/// including from serde, which routes through [`VersionTuple::try_from`].
#[derive(
    Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(try_from = "VersionTupleWire")]
pub struct VersionTuple {
    strategy_version: StrategyVersion,
    feature_revision: FeatureRevision,
    pm_policy_version: PolicyVersion,
    cost_model_version: CostModelVersion,
}

impl TryFrom<VersionTupleWire> for VersionTuple {
    type Error = TrialError;

    /// # Errors
    ///
    /// [`TrialError::InvalidField`] for a blank axis.
    fn try_from(wire: VersionTupleWire) -> Result<Self, Self::Error> {
        Ok(VersionTuple::new(
            StrategyVersion::new(non_blank(
                "holdout_access.versions.strategy_version",
                wire.strategy_version,
            )?)?,
            FeatureRevision::new(non_blank(
                "holdout_access.versions.feature_revision",
                wire.feature_revision,
            )?)?,
            PolicyVersion::new(non_blank(
                "holdout_access.versions.pm_policy_version",
                wire.pm_policy_version,
            )?)?,
            CostModelVersion::new(non_blank(
                "holdout_access.versions.cost_model_version",
                wire.cost_model_version,
            )?)?,
        ))
    }
}

impl VersionTuple {
    /// Assembles the four axes. Each one validated itself on construction.
    pub const fn new(
        strategy_version: StrategyVersion,
        feature_revision: FeatureRevision,
        pm_policy_version: PolicyVersion,
        cost_model_version: CostModelVersion,
    ) -> VersionTuple {
        VersionTuple {
            strategy_version,
            feature_revision,
            pm_policy_version,
            cost_model_version,
        }
    }

    /// The strategy version — §2's `strategy_version` row field.
    pub const fn strategy_version(&self) -> &StrategyVersion {
        &self.strategy_version
    }

    /// Feature-definition revision.
    pub const fn feature_revision(&self) -> &FeatureRevision {
        &self.feature_revision
    }

    /// Position-management policy version.
    pub const fn pm_policy_version(&self) -> &PolicyVersion {
        &self.pm_policy_version
    }

    /// Cost-model version.
    pub const fn cost_model_version(&self) -> &CostModelVersion {
        &self.cost_model_version
    }

    /// Which axes differ, as a fixed-position flag per [`VERSION_AXES`] entry.
    pub(crate) fn axis_flags(&self, other: &VersionTuple) -> [bool; 4] {
        [
            self.strategy_version != other.strategy_version,
            self.feature_revision != other.feature_revision,
            self.pm_policy_version != other.pm_policy_version,
            self.cost_model_version != other.cost_model_version,
        ]
    }

    /// The names of the axes that differ, in [`VERSION_AXES`] order.
    ///
    /// Empty means the two tuples are the same state — which is exactly the
    /// condition §2 requires for a holdout result to still be called untouched.
    pub fn changed_axes(&self, other: &VersionTuple) -> Vec<&'static str> {
        VERSION_AXES
            .iter()
            .zip(self.axis_flags(other))
            .filter_map(|(name, changed)| changed.then_some(*name))
            .collect()
    }
}

/// Untrusted on-the-wire shape of [`HoldoutAccess`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HoldoutAccessWire {
    /// The holdout that was opened.
    pub holdout_id: String,
    /// When it was opened, epoch nanoseconds.
    pub opened_at_ns: i64,
    /// Who opened it.
    pub actor: String,
    /// The four watched axes as they stood at that moment.
    pub versions: VersionTupleWire,
    /// Why it was opened.
    pub purpose: String,
    /// Where the result of the opening is recorded.
    pub result_ref: String,
}

/// One recorded opening of a `FINAL_UNTOUCHED` interval (`IMP-70` §2
/// `HoldoutAccess`).
///
/// Fields are private and there is no setter: a row is written once and read
/// afterwards. `STRATEGY.md` §11 makes the ledger append-only precisely because
/// an editable usage record is not a usage record — an opening that could be
/// re-stamped with a later version tuple would report a burned holdout as
/// untouched.
///
/// The six §2 fields are all of it. `versions` is not a seventh fact: it *is*
/// §2's `strategy_version`, widened to the four axes the same paragraph makes
/// the untouched test depend on, and [`HoldoutAccess::strategy_version`] reads
/// it back.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "HoldoutAccessWire")]
pub struct HoldoutAccess {
    holdout_id: HoldoutId,
    opened_at_ns: i64,
    actor: Actor,
    versions: VersionTuple,
    purpose: AccessPurpose,
    result_ref: ResultRef,
}

impl TryFrom<HoldoutAccessWire> for HoldoutAccess {
    type Error = TrialError;

    /// # Errors
    ///
    /// [`TrialError::InvalidField`] for a blank id, actor, purpose,
    /// `result_ref` or version axis.
    fn try_from(wire: HoldoutAccessWire) -> Result<Self, Self::Error> {
        Ok(HoldoutAccess::new(
            HoldoutId::new(non_blank("holdout_access.holdout_id", wire.holdout_id)?)?,
            wire.opened_at_ns,
            Actor::new(wire.actor)?,
            VersionTuple::try_from(wire.versions)?,
            AccessPurpose::new(wire.purpose)?,
            ResultRef::new(wire.result_ref)?,
        ))
    }
}

impl HoldoutAccess {
    /// Assembles a row. Every string field validated itself on construction, so
    /// there is nothing left here that can fail.
    ///
    /// `opened_at_ns` is deliberately unconstrained on its own — an instant is
    /// only early or late relative to another one, and that comparison belongs
    /// to [`HoldoutLedger::open`], which holds the instants to compare it with.
    pub const fn new(
        holdout_id: HoldoutId,
        opened_at_ns: i64,
        actor: Actor,
        versions: VersionTuple,
        purpose: AccessPurpose,
        result_ref: ResultRef,
    ) -> HoldoutAccess {
        HoldoutAccess {
            holdout_id,
            opened_at_ns,
            actor,
            versions,
            purpose,
            result_ref,
        }
    }

    /// The holdout this opening read.
    pub const fn holdout_id(&self) -> &HoldoutId {
        &self.holdout_id
    }

    /// When it was opened, epoch nanoseconds.
    pub const fn opened_at_ns(&self) -> i64 {
        self.opened_at_ns
    }

    /// Who opened it.
    pub const fn actor(&self) -> &Actor {
        &self.actor
    }

    /// The four watched axes as they stood at the opening.
    pub const fn versions(&self) -> &VersionTuple {
        &self.versions
    }

    /// §2's `strategy_version` field: the first axis of [`HoldoutAccess::versions`].
    pub const fn strategy_version(&self) -> &StrategyVersion {
        self.versions.strategy_version()
    }

    /// Why it was opened.
    pub const fn purpose(&self) -> &AccessPurpose {
        &self.purpose
    }

    /// Where the result of this opening is recorded.
    pub const fn result_ref(&self) -> &ResultRef {
        &self.result_ref
    }
}

/// Untrusted on-the-wire shape of [`OpenBudget`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenBudgetWire {
    /// How many openings this holdout permits.
    pub max_opens: u32,
}

/// How many times a `FINAL_UNTOUCHED` interval may be opened (`IMP-70` §2
/// *승격 직전 제한 개봉*, `STRATEGY.md` §11 *제한 횟수만 개봉*).
///
/// `max_opens == 0` is refused rather than stored: a holdout nobody may open is
/// a holdout no promotion can ever cite, and declaring one is far more likely to
/// be a missing configuration value than an intent.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(try_from = "OpenBudgetWire")]
pub struct OpenBudget {
    max_opens: u32,
}

impl TryFrom<OpenBudgetWire> for OpenBudget {
    type Error = TrialError;

    /// # Errors
    ///
    /// [`TrialError::InvalidField`] when `max_opens == 0`.
    fn try_from(wire: OpenBudgetWire) -> Result<Self, Self::Error> {
        OpenBudget::new(wire.max_opens)
    }
}

impl OpenBudget {
    /// Rejects a budget of zero openings.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] when `max_opens == 0`.
    pub fn new(max_opens: u32) -> Result<OpenBudget, TrialError> {
        if max_opens == 0 {
            return Err(TrialError::invalid(
                "open_budget.max_opens",
                "must permit at least one opening",
            ));
        }
        Ok(OpenBudget { max_opens })
    }

    /// The permitted number of openings.
    pub const fn max_opens(self) -> u32 {
        self.max_opens
    }
}

/// What the ledger says about one holdout, read against the current four axes
/// (`IMP-70` §2).
///
/// Three states, not a boolean: "never opened" and "opened, and still the same
/// thing" are both *usable* but they are not the same evidence, and
/// `STRATEGY.md` §11 lets only the second one back a promotion — an untouched
/// holdout has produced no result to promote on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HoldoutStatus {
    /// No opening is recorded. The holdout is still final.
    Untouched,
    /// Opened, and every recorded opening saw the axes the caller is asking
    /// about.
    Opened {
        /// How many openings are recorded.
        count: u32,
        /// The most recent opening, epoch nanoseconds.
        last_opened_at_ns: i64,
    },
    /// Opened, and at least one watched axis has moved since — *더 이상
    /// untouched라고 부르지 않는다*.
    Burned {
        /// How many openings are recorded.
        count: u32,
        /// The axes that moved, in [`VERSION_AXES`] order, unioned over every
        /// recorded opening.
        changed_axes: Vec<&'static str>,
    },
}

/// Append-only ledger of `FINAL_UNTOUCHED` openings (`IMP-70` §2,
/// `STRATEGY.md` §11 *holdout_id 별 개봉 원장 append-only*).
///
/// `BTreeMap` rather than a hash map so iteration is in holdout-id order on
/// every run, and `Vec` per holdout so the openings keep the order they
/// happened in. There is no removal API and no `&mut` path to a recorded row:
/// the only mutation this type offers is [`HoldoutLedger::open`], which
/// appends.
#[derive(Clone, Debug, Default)]
pub struct HoldoutLedger {
    accesses: BTreeMap<HoldoutId, Vec<HoldoutAccess>>,
    /// The tightest budget any opening of this holdout was granted under.
    ///
    /// Recorded so the limit survives the call that declared it. `open`
    /// enforces the budget it is handed; this remembers the smallest one ever
    /// handed in, and [`HoldoutLedger::promotion_evidence`] checks the recorded
    /// openings against *that* — so raising the ceiling after the fact buys
    /// more openings but not a promotion.
    budget_floor: BTreeMap<HoldoutId, u32>,
}

impl HoldoutLedger {
    /// An empty ledger.
    pub fn new() -> HoldoutLedger {
        HoldoutLedger::default()
    }

    /// Records one opening of a holdout.
    ///
    /// Two refusals, checked before anything is written, so a refused call
    /// leaves the ledger exactly as it was:
    ///
    /// 1. **Budget.** The opening count already recorded must be below
    ///    `budget.max_opens` (§2 *제한 개봉*). The limit is checked first: a
    ///    spent holdout refuses every further row, however that row is stamped.
    /// 2. **Monotonicity.** `opened_at_ns` must not precede the last recorded
    ///    opening. Equal instants are accepted — two openings can share a
    ///    timestamp resolution — but a backwards one is refused, by the same
    ///    rule [`crate::error::RuntimeError::ClockRegression`] applies to the
    ///    writer lease: a clock that went backwards is an incident, never a
    ///    reordering of what already happened.
    ///
    /// # Errors
    ///
    /// [`TrialError::HoldoutExhausted`] when the budget is spent;
    /// [`TrialError::HoldoutAccessRegression`] when the instant runs backwards.
    pub fn open(&mut self, access: HoldoutAccess, budget: OpenBudget) -> Result<(), TrialError> {
        let holdout_id = access.holdout_id().clone();
        let recorded = self.open_count(&holdout_id);
        if recorded >= budget.max_opens() {
            return Err(TrialError::HoldoutExhausted {
                holdout_id: holdout_id.as_str().to_string(),
                max_opens: budget.max_opens(),
                recorded,
            });
        }
        if let Some(previous) = self
            .accesses
            .get(&holdout_id)
            .and_then(|rows| rows.last())
            .map(HoldoutAccess::opened_at_ns)
            && access.opened_at_ns() < previous
        {
            return Err(TrialError::HoldoutAccessRegression {
                holdout_id: holdout_id.as_str().to_string(),
                opened_at_ns: access.opened_at_ns(),
                previous_ns: previous,
            });
        }

        let floor = self
            .budget_floor
            .entry(holdout_id.clone())
            .or_insert(budget.max_opens());
        *floor = (*floor).min(budget.max_opens());

        self.accesses.entry(holdout_id).or_default().push(access);
        Ok(())
    }

    /// Every recorded opening of this holdout, in the order they happened.
    pub fn accesses(&self, holdout_id: &HoldoutId) -> &[HoldoutAccess] {
        self.accesses
            .get(holdout_id)
            .map_or(&[], |rows| rows.as_slice())
    }

    /// How many openings are recorded for this holdout.
    pub fn open_count(&self, holdout_id: &HoldoutId) -> u32 {
        u32::try_from(self.accesses(holdout_id).len()).unwrap_or(u32::MAX)
    }

    /// The tightest budget any opening of this holdout was granted under, once
    /// one has been.
    pub fn budget_floor(&self, holdout_id: &HoldoutId) -> Option<u32> {
        self.budget_floor.get(holdout_id).copied()
    }

    /// Every holdout with at least one recorded opening, in id order.
    pub fn holdouts(&self) -> impl Iterator<Item = &HoldoutId> {
        self.accesses.keys()
    }

    /// What the ledger says about this holdout, read against the axes as they
    /// stand now (`IMP-70` §2).
    ///
    /// The comparison is over *every* recorded opening, not just the last one:
    /// an axis that moved after the first opening and moved back before the
    /// second one still means the first result was produced by something else.
    /// The reported axes are the union, in [`VERSION_AXES`] order.
    pub fn status(&self, holdout_id: &HoldoutId, current: &VersionTuple) -> HoldoutStatus {
        let rows = self.accesses(holdout_id);
        let Some(last) = rows.last() else {
            return HoldoutStatus::Untouched;
        };
        let count = self.open_count(holdout_id);

        let mut changed = [false; 4];
        for row in rows {
            for (slot, moved) in changed.iter_mut().zip(row.versions().axis_flags(current)) {
                *slot |= moved;
            }
        }
        let changed_axes: Vec<&'static str> = VERSION_AXES
            .iter()
            .zip(changed)
            .filter_map(|(name, moved)| moved.then_some(*name))
            .collect();

        if changed_axes.is_empty() {
            HoldoutStatus::Opened {
                count,
                last_opened_at_ns: last.opened_at_ns(),
            }
        } else {
            HoldoutStatus::Burned {
                count,
                changed_axes,
            }
        }
    }

    /// Whether this holdout may back a promotion of the axes as they stand now
    /// (`IMP-70` §16 `untouched_result`, `STRATEGY.md` §11).
    ///
    /// `Ok` requires all three: an opening exists, every opening saw these axes,
    /// and the number of openings is within the tightest budget ever declared
    /// for this holdout. Each refusal names the reason, because they call for
    /// different things — run the holdout, start a new validation path for the
    /// new version, or explain why the limit was raised.
    ///
    /// # Errors
    ///
    /// [`TrialError::HoldoutUntouched`] when nothing is recorded — there is no
    /// result to promote on; [`TrialError::HoldoutBurned`] when a watched axis
    /// moved after an opening; [`TrialError::HoldoutExhausted`] when more
    /// openings are recorded than the tightest declared budget allowed.
    pub fn promotion_evidence(
        &self,
        holdout_id: &HoldoutId,
        current: &VersionTuple,
    ) -> Result<(), TrialError> {
        match self.status(holdout_id, current) {
            HoldoutStatus::Untouched => Err(TrialError::HoldoutUntouched {
                holdout_id: holdout_id.as_str().to_string(),
            }),
            HoldoutStatus::Burned { changed_axes, .. } => Err(TrialError::HoldoutBurned {
                holdout_id: holdout_id.as_str().to_string(),
                changed_axes,
            }),
            HoldoutStatus::Opened { count, .. } => {
                let floor = self.budget_floor(holdout_id).unwrap_or(count);
                if count > floor {
                    return Err(TrialError::HoldoutExhausted {
                        holdout_id: holdout_id.as_str().to_string(),
                        max_opens: floor,
                        recorded: count,
                    });
                }
                Ok(())
            }
        }
    }
}
