//! Trial registration, purge/embargo and outcome labelling
//! (`plan/impl/IMP-70-VALIDATION.md` §1, §2, §4, §13).
//!
//! [`crate::tape`] and [`crate::replay`] answer "was this the same run?".
//! This module answers the three questions that come before it:
//!
//! * **Which experiment is this, and has it been run before?** — [`TrialSpec`]
//!   is the immutable execution specification of `IMP-70` §1,
//!   [`TrialSpecHash`] is its identity, and [`TrialRegistry`] is the
//!   append-only ledger that `STRATEGY.md` §11 makes the definition of a trial:
//!   *"불변 trial registry(append-only, 해시 키)에 등록되지 않은 실행은 존재하지
//!   않는 것으로 본다. 같은 명세 재실행은 N 을 늘리지 않는다."* The multiplicity
//!   count that MinBTL and DSR deflate by is [`TrialRegistry::distinct_trials`],
//!   which is why re-registering one spec cannot move it.
//! * **May this training row be used against this test window?** —
//!   [`purge`] removes the training intervals whose label window reaches into a
//!   test window (§4, and §3's `label_window_end`), then the ones inside the
//!   version-managed embargo that follows it.
//! * **What did the trade actually do?** — [`label`] is §13's target-before-stop
//!   rule with its two refusals intact: a bar that touches both target and stop
//!   is [`LabelOutcome::Ambiguous`], and a path that ends before either is
//!   [`LabelOutcome::Censored`]. Neither is forced into a win or a loss. The
//!   result is a [`Labelled`], stamped with the [`LabelSpec`] that produced it
//!   (`IN-0087`), and the same two axes are in [`TrialSpec`] and its hash, so a
//!   changed label semantics can never reuse an old trial identity.
//!
//! Purity matches the rest of the crate: no clock, no I/O, no floating point.
//! Prices are [`stock_domain::numeric::Price`] integer ticks and time is an
//! explicit `_ns` argument, never a reading.
//!
//! # Vocabulary
//!
//! `stock-domain` carries no package-pin type — `package::PositionPin`
//! (`stock-domain/src/package.rs:130`) is the nearest one and it pins a *lot*,
//! carrying scenario, entry-decision and management-owner axes a trial has no
//! use for. `stock-execution` does define a `PackagePin`, but depending on it
//! would put an order-path crate underneath the runtime kernel. [`PackagePin`]
//! here is therefore local, and is exactly `PositionPin`'s three package axes
//! (`strategy_package_id`, `package_hash`, `package_version`) under the same
//! validation rules.
//!
//! # Framing
//!
//! [`TrialSpecHash`] uses the project's `<utf8 byte length>:<value>` framing —
//! the crate-private `tape::framed`, shared with [`crate::replay`] so the two
//! digests cannot drift apart. The field order is fixed by the code below and
//! pinned by `golden_trial::trial_spec_hash_pinned_digest`.

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};
use stock_domain::numeric::Price;

use crate::error::TrialError;
use crate::tape::{framed, framed_option};

/// Rule id that leads every [`TrialSpecHash`] input.
///
/// Changing the framing or the field order changes this string, so an old and a
/// new rule can never collide on one digest — and a registry holding both stays
/// honest about which specs were counted under which rule.
pub const TRIAL_SPEC_HASH_RULE_ID: &str = "trial_spec_hash.v2";

/// Rule id framed into every [`ExecutionSpecHash`] input.
///
/// A different rule from [`TRIAL_SPEC_HASH_RULE_ID`] on purpose: the two hashes
/// are derived from overlapping bytes, and the rule id is what keeps a row
/// digest from ever being mistaken for an execution digest.
pub const EXECUTION_SPEC_HASH_RULE_ID: &str = "execution_spec_hash.v2";

/// Rejects a blank or whitespace-only value.
///
/// The same rule `tape::non_blank` applies, re-stated for
/// [`TrialError`]: a caller registering a trial must be able to match on
/// [`TrialError::InvalidField`] without also handling the tape's causal-order
/// and seal variants.
fn non_blank(field: &str, value: String) -> Result<String, TrialError> {
    if value.trim().is_empty() {
        return Err(TrialError::invalid(field, "must not be blank"));
    }
    Ok(value)
}

/// Rejects anything that is not 64 lower-case hex characters — the shape every
/// sha256 in this system has, and exactly what `stock_domain::package`'s
/// `package_hash` emits.
fn sha256_hex(field: &str, value: String) -> Result<String, TrialError> {
    let looks_right = value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !looks_right {
        return Err(TrialError::invalid(
            field,
            "must be 64 lower-case hex characters",
        ));
    }
    Ok(value)
}

// ── identifiers ──────────────────────────────────────────────────────────────

/// Declares a validated string identifier: non-blank, `as_str`, `Display` and
/// transparent `Serialize`.
///
/// The generated `new` labels its refusal with `$field`. [`TrialSpec`] does not
/// call it — it validates with the exact field path of the axis it is filling
/// (`trial_spec.pm_policy_version` rather than `trial_spec.policy_version`) and
/// wraps the result — but both paths run the same [`non_blank`], so the rule
/// cannot drift between them.
macro_rules! trial_id {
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

trial_id!(
    /// Stable id of one registered trial.
    TrialId,
    "trial_spec.trial_id"
);
trial_id!(
    /// The hypothesis this trial tests. Shared by every sibling variant, which
    /// is what makes `failed_siblings` countable (`STRATEGY.md` §11 trial
    /// 정의).
    HypothesisId,
    "trial_spec.hypothesis_id"
);
trial_id!(
    /// A strategy version — the parent this trial descends from, when it has
    /// one.
    StrategyVersion,
    "trial_spec.parent_strategy_version"
);
trial_id!(
    /// The universe snapshot the trial ran against. Never "the current
    /// universe": `IMP-70` 금지 lists back-testing against today's universe
    /// first.
    UniverseSnapshotId,
    "trial_spec.universe_snapshot"
);
trial_id!(
    /// One immutable dataset generation the trial read.
    DatasetGenerationId,
    "trial_spec.data_generations[]"
);
trial_id!(
    /// Trading-calendar revision in force.
    CalendarRevision,
    "trial_spec.calendar_revision"
);
trial_id!(
    /// A generic revision id — the corporate-action revision, here.
    RevisionId,
    "trial_spec.corporate_action_revision"
);
trial_id!(
    /// Feature-definition revision.
    FeatureRevision,
    "trial_spec.feature_revision"
);
trial_id!(
    /// Which label generator produced the outcomes this trial learned from
    /// (`IN-0087`: *label generator version을 model/trial fingerprint에 포함*).
    /// The implementation this crate carries is [`LABEL_GENERATOR_VERSION`].
    LabelGeneratorVersion,
    "trial_spec.label_generator_version"
);
trial_id!(
    /// The named, portable RNG the stochastic components ran under — algorithm
    /// *and* version (`IN-0083`). A seed alone does not reproduce a run: Rust's
    /// `StdRng`/`SmallRng` are explicitly non-portable aliases whose algorithm
    /// may change between releases.
    RngAlgorithmVersion,
    "trial_spec.rng_algorithm_version"
);
trial_id!(
    /// The stream-partitioning scheme that assigned sub-streams to parallel
    /// samplers (`IN-0083`: *여러 worker 병렬 샘플링은 stable stream
    /// partitioning 사용* — worker count and order must not change the sample
    /// set).
    StreamPartitionVersion,
    "trial_spec.stream_partition_version"
);
trial_id!(
    /// A policy version: position management or capital allocation.
    PolicyVersion,
    "trial_spec.policy_version"
);
trial_id!(
    /// Execution-model version (`IMP-80` §3 fill model family).
    ExecutionModelVersion,
    "trial_spec.execution_model_version"
);
trial_id!(
    /// Cost-model version.
    CostModelVersion,
    "trial_spec.cost_model_version"
);
trial_id!(
    /// The holdout this trial is allowed to open, when it opens one
    /// (`IMP-70` §2 `FINAL_UNTOUCHED`).
    HoldoutId,
    "trial_spec.holdout_id"
);

// ── package pin ──────────────────────────────────────────────────────────────

/// Untrusted on-the-wire shape of [`PackagePin`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackagePinWire {
    /// Package id the trial ran.
    pub strategy_package_id: String,
    /// Content address of that package — 64 lower-case hex.
    pub package_hash: String,
    /// Declared package version.
    pub package_version: String,
}

/// The three package axes a trial pins.
///
/// Fields are private and [`PackagePin::new`] is the only way to build one —
/// including from serde — so a trial cannot be registered against a package
/// hash that is not a content address. The hash is what makes the trial
/// reproducible at all (`IMP-70` §12): a blank or truncated one would let two
/// different strategies register as the same experiment.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(try_from = "PackagePinWire")]
pub struct PackagePin {
    strategy_package_id: String,
    package_hash: String,
    package_version: String,
}

impl TryFrom<PackagePinWire> for PackagePin {
    type Error = TrialError;

    fn try_from(wire: PackagePinWire) -> Result<Self, Self::Error> {
        PackagePin::new(
            wire.strategy_package_id,
            wire.package_hash,
            wire.package_version,
        )
    }
}

impl PackagePin {
    /// The one construction path.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] for a blank id or version, or a
    /// `package_hash` that is not 64 lower-case hex.
    pub fn new(
        strategy_package_id: impl Into<String>,
        package_hash: impl Into<String>,
        package_version: impl Into<String>,
    ) -> Result<PackagePin, TrialError> {
        Ok(PackagePin {
            strategy_package_id: non_blank(
                "trial_spec.strategy_package.strategy_package_id",
                strategy_package_id.into(),
            )?,
            package_hash: sha256_hex(
                "trial_spec.strategy_package.package_hash",
                package_hash.into(),
            )?,
            package_version: non_blank(
                "trial_spec.strategy_package.package_version",
                package_version.into(),
            )?,
        })
    }

    /// Package id the trial ran.
    pub fn strategy_package_id(&self) -> &str {
        &self.strategy_package_id
    }

    /// Content address of that package.
    pub fn package_hash(&self) -> &str {
        &self.package_hash
    }

    /// Declared package version.
    pub fn package_version(&self) -> &str {
        &self.package_version
    }
}

// ── time range ───────────────────────────────────────────────────────────────

/// Untrusted on-the-wire shape of [`TimeRange`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimeRangeWire {
    /// Inclusive start, epoch nanoseconds.
    pub start_ns: i64,
    /// Exclusive end, epoch nanoseconds.
    pub end_ns: i64,
}

/// A half-open time window `[start_ns, end_ns)` in epoch nanoseconds.
///
/// `start_ns < end_ns` is enforced in the constructor rather than checked by
/// callers: a reversed or empty data window would make a trial whose §1 hash
/// differs from every other one while naming no data at all, and the registry
/// would count it as a distinct experiment.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(try_from = "TimeRangeWire")]
pub struct TimeRange {
    start_ns: i64,
    end_ns: i64,
}

impl TryFrom<TimeRangeWire> for TimeRange {
    type Error = TrialError;

    fn try_from(wire: TimeRangeWire) -> Result<Self, Self::Error> {
        TimeRange::new(wire.start_ns, wire.end_ns)
    }
}

impl TimeRange {
    /// Rejects a window that does not run forwards.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] when `end_ns <= start_ns`.
    pub const fn new(start_ns: i64, end_ns: i64) -> Result<TimeRange, TrialError> {
        if end_ns <= start_ns {
            return Err(TrialError::InvalidRange { start_ns, end_ns });
        }
        Ok(TimeRange { start_ns, end_ns })
    }

    /// Inclusive start, epoch nanoseconds.
    pub const fn start_ns(self) -> i64 {
        self.start_ns
    }

    /// Exclusive end, epoch nanoseconds.
    pub const fn end_ns(self) -> i64 {
        self.end_ns
    }
}

// ── label price basis ────────────────────────────────────────────────────────

/// Which price series the labels were read from (`IN-0087`: *corporate action
/// adjusted/raw policy를 label generator가 명시*).
///
/// A frozen two-variant contract rather than a boolean `adjusted` flag, so the
/// code string survives in a manifest and an unknown value is refused instead of
/// defaulting. It is a separate axis from
/// [`TrialSpec::corporate_action_revision`]: the revision says *which* corporate
/// actions were known, this says *whether they were applied to the prices the
/// label read*. Either one can change while the other stands still, and either
/// change makes a different label.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum LabelPriceBasis {
    /// Prices as the exchange printed them, no corporate-action adjustment.
    #[serde(rename = "RAW")]
    Raw,
    /// Prices adjusted for the corporate actions of
    /// [`TrialSpec::corporate_action_revision`].
    #[serde(rename = "ADJUSTED")]
    Adjusted,
}

impl LabelPriceBasis {
    /// Every basis, in declaration order.
    pub const ALL: [LabelPriceBasis; 2] = [LabelPriceBasis::Raw, LabelPriceBasis::Adjusted];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            LabelPriceBasis::Raw => "RAW",
            LabelPriceBasis::Adjusted => "ADJUSTED",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    ///
    /// # Errors
    ///
    /// [`TrialError::UnknownCode`] for anything that is not `RAW` or
    /// `ADJUSTED`.
    pub fn from_code(code: &str) -> Result<LabelPriceBasis, TrialError> {
        LabelPriceBasis::ALL
            .into_iter()
            .find(|basis| basis.code() == code)
            .ok_or_else(|| TrialError::UnknownCode(code.to_string()))
    }
}

impl core::fmt::Display for LabelPriceBasis {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

// ── trial spec ───────────────────────────────────────────────────────────────

/// Named, unvalidated inputs for a [`TrialSpec`] — and the spec's wire shape.
///
/// A struct literal rather than a twenty-two-argument constructor: most axes are
/// interchangeable `String`s, so positional construction is exactly the shape
/// where a `cost_model_version` silently lands in `execution_model_version` and
/// the hash still looks fine. One struct serves both roles, so a spec read from
/// JSON and a spec built in Rust cannot accept different documents.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrialSpecDraft {
    /// Stable id of this trial.
    pub trial_id: String,
    /// The hypothesis under test.
    pub hypothesis_id: String,
    /// Strategy version this one descends from, when it has a parent.
    pub parent_strategy_version: Option<String>,
    /// The strategy package, pinned by content address.
    pub strategy_package: PackagePinWire,
    /// Universe snapshot the trial ran against.
    pub universe_snapshot: String,
    /// Dataset generations the trial read — at least one.
    pub data_generations: Vec<String>,
    /// Trading-calendar revision.
    pub calendar_revision: String,
    /// Corporate-action revision.
    pub corporate_action_revision: String,
    /// Feature-definition revision.
    pub feature_revision: String,
    /// Which label generator produced the outcomes (`IN-0087`).
    pub label_generator_version: String,
    /// Whether those labels were read from adjusted or raw prices (`IN-0087`).
    pub label_price_basis: LabelPriceBasis,
    /// Position-management policy version.
    pub pm_policy_version: String,
    /// Capital policy version.
    pub capital_policy_version: String,
    /// Execution-model version.
    pub execution_model_version: String,
    /// Cost-model version.
    pub cost_model_version: String,
    /// Seed handed to every stochastic component, when the run used one.
    ///
    /// Present or absent together with [`TrialSpecDraft::rng_algorithm_version`]
    /// and [`TrialSpecDraft::stream_partition_version`] (`IN-0083`).
    pub random_seed: Option<u64>,
    /// The named, portable RNG that seed drives (`IN-0083`).
    pub rng_algorithm_version: Option<String>,
    /// The stable stream-partitioning scheme parallel samplers used
    /// (`IN-0083`).
    pub stream_partition_version: Option<String>,
    /// The data window the trial ran over.
    pub data_window: TimeRangeWire,
    /// The holdout this trial opens, when it opens one.
    pub holdout_id: Option<String>,
    /// The single axis this trial pre-registered as changed.
    pub preregistered_change_axis: String,
    /// How many variants were tried under this specification — at least one.
    pub variants_tested: u32,
}

/// The immutable execution specification of `IMP-70` §1.
///
/// Fields are private and [`TrialSpec::try_from`] is the only way to build one —
/// including from serde — because the whole construct rests on immutability:
/// [`TrialSpecHash`] is derived from these fields, the registry is keyed by that
/// hash, and `STRATEGY.md` §11 counts registered specs as the multiplicity that
/// DSR and MinBTL deflate by. A spec that could be edited after registration
/// would let one experiment change what it claimed to be without changing its
/// count.
///
/// Four axes beyond the §1 list are carried for provenance the frozen intake
/// notes require: `label_generator_version` and `label_price_basis` are
/// `IN-0087`'s *label generator version을 model/trial fingerprint에 포함* and
/// *corporate action adjusted/raw policy를 label generator가 명시*, so a trial
/// whose target/stop implementation or price basis changed can no longer reuse
/// an older identity; `rng_algorithm_version` and `stream_partition_version` are
/// `IN-0083`'s *RNG algorithm/version + seed를 trial manifest에 기록* and *stable
/// stream partitioning*, and they stand or fall together with `random_seed` —
/// a seeded run with no named algorithm, or an unseeded stochastic run, is not
/// promotion evidence and [`TrialSpec::try_from`] refuses to build one.
///
/// ```compile_fail,E0451
/// # use stock_runtime::trial::TrialSpec;
/// // No literal: every field is private outside the crate.
/// let forged = TrialSpec { variants_tested: 1, ..todo!() };
/// ```
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "TrialSpecDraft")]
pub struct TrialSpec {
    trial_id: TrialId,
    hypothesis_id: HypothesisId,
    parent_strategy_version: Option<StrategyVersion>,
    strategy_package: PackagePin,
    universe_snapshot: UniverseSnapshotId,
    data_generations: Vec<DatasetGenerationId>,
    calendar_revision: CalendarRevision,
    corporate_action_revision: RevisionId,
    feature_revision: FeatureRevision,
    label_generator_version: LabelGeneratorVersion,
    label_price_basis: LabelPriceBasis,
    pm_policy_version: PolicyVersion,
    capital_policy_version: PolicyVersion,
    execution_model_version: ExecutionModelVersion,
    cost_model_version: CostModelVersion,
    random_seed: Option<u64>,
    rng_algorithm_version: Option<RngAlgorithmVersion>,
    stream_partition_version: Option<StreamPartitionVersion>,
    data_window: TimeRange,
    holdout_id: Option<HoldoutId>,
    preregistered_change_axis: String,
    variants_tested: u32,
}

impl TryFrom<TrialSpecDraft> for TrialSpec {
    type Error = TrialError;

    /// # Errors
    ///
    /// [`TrialError::InvalidField`] for a blank axis, an empty
    /// `data_generations`, a `package_hash` that is not a digest,
    /// `variants_tested == 0`, or a `random_seed` /
    /// `rng_algorithm_version` / `stream_partition_version` triple that is
    /// only partly declared (`IN-0083`); [`TrialError::InvalidRange`] for a
    /// data window that does not run forwards.
    fn try_from(draft: TrialSpecDraft) -> Result<Self, Self::Error> {
        if draft.data_generations.is_empty() {
            return Err(TrialError::invalid(
                "trial_spec.data_generations",
                "must name at least one dataset generation",
            ));
        }
        if draft.variants_tested == 0 {
            return Err(TrialError::invalid(
                "trial_spec.variants_tested",
                "must be at least 1: the trial itself is one variant",
            ));
        }
        // `IN-0083`: a seed is only reproducible next to the named algorithm it
        // drives and the partitioning that hands sub-streams to workers, and a
        // stochastic run with no seed cannot be promotion evidence at all. The
        // three are therefore one declaration: all present, or all absent.
        let declared = [
            ("random_seed", draft.random_seed.is_some()),
            (
                "rng_algorithm_version",
                draft.rng_algorithm_version.is_some(),
            ),
            (
                "stream_partition_version",
                draft.stream_partition_version.is_some(),
            ),
        ];
        if declared.iter().any(|(_, present)| *present)
            && !declared.iter().all(|(_, present)| *present)
        {
            let missing = declared
                .iter()
                .filter(|(_, present)| !*present)
                .map(|(name, _)| *name)
                .collect::<Vec<&str>>()
                .join(", ");
            return Err(TrialError::invalid(
                "trial_spec.random_seed",
                &format!(
                    "IN-0083: random_seed, rng_algorithm_version and \
                     stream_partition_version are one declaration — a partly \
                     declared stochastic run is not reproducible evidence \
                     (missing: {missing})"
                ),
            ));
        }
        let data_generations = draft
            .data_generations
            .into_iter()
            .map(DatasetGenerationId::new)
            .collect::<Result<Vec<DatasetGenerationId>, TrialError>>()?;
        let parent_strategy_version = match draft.parent_strategy_version {
            None => None,
            Some(value) => Some(StrategyVersion::new(value)?),
        };
        let holdout_id = match draft.holdout_id {
            None => None,
            Some(value) => Some(HoldoutId::new(value)?),
        };
        let rng_algorithm_version = match draft.rng_algorithm_version {
            None => None,
            Some(value) => Some(RngAlgorithmVersion::new(value)?),
        };
        let stream_partition_version = match draft.stream_partition_version {
            None => None,
            Some(value) => Some(StreamPartitionVersion::new(value)?),
        };
        Ok(TrialSpec {
            trial_id: TrialId::new(draft.trial_id)?,
            hypothesis_id: HypothesisId::new(draft.hypothesis_id)?,
            parent_strategy_version,
            strategy_package: PackagePin::try_from(draft.strategy_package)?,
            universe_snapshot: UniverseSnapshotId::new(draft.universe_snapshot)?,
            data_generations,
            calendar_revision: CalendarRevision::new(draft.calendar_revision)?,
            corporate_action_revision: RevisionId::new(draft.corporate_action_revision)?,
            feature_revision: FeatureRevision::new(draft.feature_revision)?,
            label_generator_version: LabelGeneratorVersion::new(draft.label_generator_version)?,
            label_price_basis: draft.label_price_basis,
            pm_policy_version: PolicyVersion(non_blank(
                "trial_spec.pm_policy_version",
                draft.pm_policy_version,
            )?),
            capital_policy_version: PolicyVersion(non_blank(
                "trial_spec.capital_policy_version",
                draft.capital_policy_version,
            )?),
            execution_model_version: ExecutionModelVersion::new(draft.execution_model_version)?,
            cost_model_version: CostModelVersion::new(draft.cost_model_version)?,
            random_seed: draft.random_seed,
            rng_algorithm_version,
            stream_partition_version,
            data_window: TimeRange::try_from(draft.data_window)?,
            holdout_id,
            preregistered_change_axis: non_blank(
                "trial_spec.preregistered_change_axis",
                draft.preregistered_change_axis,
            )?,
            variants_tested: draft.variants_tested,
        })
    }
}

impl TrialSpec {
    /// Stable id of this trial.
    pub const fn trial_id(&self) -> &TrialId {
        &self.trial_id
    }

    /// The hypothesis under test.
    pub const fn hypothesis_id(&self) -> &HypothesisId {
        &self.hypothesis_id
    }

    /// Strategy version this one descends from.
    pub fn parent_strategy_version(&self) -> Option<&StrategyVersion> {
        self.parent_strategy_version.as_ref()
    }

    /// The pinned strategy package.
    pub const fn strategy_package(&self) -> &PackagePin {
        &self.strategy_package
    }

    /// Universe snapshot the trial ran against.
    pub const fn universe_snapshot(&self) -> &UniverseSnapshotId {
        &self.universe_snapshot
    }

    /// Dataset generations the trial read.
    pub fn data_generations(&self) -> &[DatasetGenerationId] {
        &self.data_generations
    }

    /// Trading-calendar revision.
    pub const fn calendar_revision(&self) -> &CalendarRevision {
        &self.calendar_revision
    }

    /// Corporate-action revision.
    pub const fn corporate_action_revision(&self) -> &RevisionId {
        &self.corporate_action_revision
    }

    /// Feature-definition revision.
    pub const fn feature_revision(&self) -> &FeatureRevision {
        &self.feature_revision
    }

    /// Which label generator produced the outcomes (`IN-0087`).
    pub const fn label_generator_version(&self) -> &LabelGeneratorVersion {
        &self.label_generator_version
    }

    /// Whether those labels were read from adjusted or raw prices (`IN-0087`).
    pub const fn label_price_basis(&self) -> LabelPriceBasis {
        self.label_price_basis
    }

    /// Position-management policy version.
    pub const fn pm_policy_version(&self) -> &PolicyVersion {
        &self.pm_policy_version
    }

    /// Capital policy version.
    pub const fn capital_policy_version(&self) -> &PolicyVersion {
        &self.capital_policy_version
    }

    /// Execution-model version.
    pub const fn execution_model_version(&self) -> &ExecutionModelVersion {
        &self.execution_model_version
    }

    /// Cost-model version.
    pub const fn cost_model_version(&self) -> &CostModelVersion {
        &self.cost_model_version
    }

    /// Seed handed to every stochastic component. Present exactly when
    /// [`TrialSpec::rng_algorithm_version`] and
    /// [`TrialSpec::stream_partition_version`] are (`IN-0083`).
    pub const fn random_seed(&self) -> Option<u64> {
        self.random_seed
    }

    /// The named, portable RNG the seed drives (`IN-0083`).
    pub fn rng_algorithm_version(&self) -> Option<&RngAlgorithmVersion> {
        self.rng_algorithm_version.as_ref()
    }

    /// The stable stream-partitioning scheme parallel samplers used
    /// (`IN-0083`).
    pub fn stream_partition_version(&self) -> Option<&StreamPartitionVersion> {
        self.stream_partition_version.as_ref()
    }

    /// The data window the trial ran over.
    pub const fn data_window(&self) -> TimeRange {
        self.data_window
    }

    /// The holdout this trial opens.
    pub fn holdout_id(&self) -> Option<&HoldoutId> {
        self.holdout_id.as_ref()
    }

    /// The single axis this trial pre-registered as changed.
    pub fn preregistered_change_axis(&self) -> &str {
        &self.preregistered_change_axis
    }

    /// How many variants were tried under this specification.
    pub const fn variants_tested(&self) -> u32 {
        self.variants_tested
    }

    /// The framed hash input, in the fixed field order of `IMP-70` §1.
    fn hash_input(&self) -> String {
        let mut buf = String::new();
        buf.push_str(TRIAL_SPEC_HASH_RULE_ID);
        buf.push('\n');
        for (field, value) in [
            ("trial_id", self.trial_id.as_str()),
            ("hypothesis_id", self.hypothesis_id.as_str()),
        ] {
            buf.push_str(field);
            buf.push('=');
            framed(&mut buf, value);
            buf.push('\n');
        }
        buf.push_str("parent_strategy_version=");
        framed_option(
            &mut buf,
            self.parent_strategy_version
                .as_ref()
                .map(StrategyVersion::as_str),
        );
        buf.push('\n');
        self.push_execution_axes(&mut buf);
        buf.push_str("holdout_id=");
        framed_option(&mut buf, self.holdout_id.as_ref().map(HoldoutId::as_str));
        buf.push('\n');
        for (field, value) in [
            (
                "preregistered_change_axis",
                self.preregistered_change_axis.as_str(),
            ),
            ("variants_tested", &self.variants_tested.to_string()),
        ] {
            buf.push_str(field);
            buf.push('=');
            framed(&mut buf, value);
            buf.push('\n');
        }
        buf
    }

    /// The bytes [`ExecutionSpecHash`] digests: the axes that decide *what
    /// replay runs* — `STRATEGY.md` §11 "고유 실행 명세(파라미터 벡터 · 유니버스 ·
    /// 기간 + 버전 축)". The lineage axes §11 lists separately (`trial_id` ·
    /// `hypothesis_id` · `parent_strategy_version` · `preregistered_change_axis`
    /// · `variants_tested` · `holdout_id`) describe *why* and *how many times*
    /// it ran, not what ran, and are left out. Two specs equal here are one
    /// trial for the overfitting gate, whatever their record ids say.
    ///
    /// The four provenance axes are on the execution side, not the lineage
    /// side: a different label generator or price basis makes different
    /// outcomes out of the same path (`IN-0087`), and a different RNG algorithm
    /// or stream partition makes a different sample out of the same seed
    /// (`IN-0083`). Either one is a different replay, so neither may share an
    /// execution identity with the run it replaced.
    fn execution_hash_input(&self) -> String {
        let mut buf = String::new();
        buf.push_str(EXECUTION_SPEC_HASH_RULE_ID);
        buf.push('\n');
        self.push_execution_axes(&mut buf);
        buf
    }

    /// Frames the execution axes, in §1 order, into `buf`. Shared by the row
    /// hash and the execution hash so the two cannot drift on which bytes an
    /// axis contributes.
    fn push_execution_axes(&self, buf: &mut String) {
        for (field, value) in [
            (
                "strategy_package.strategy_package_id",
                self.strategy_package.strategy_package_id(),
            ),
            (
                "strategy_package.package_hash",
                self.strategy_package.package_hash(),
            ),
            (
                "strategy_package.package_version",
                self.strategy_package.package_version(),
            ),
            ("universe_snapshot", self.universe_snapshot.as_str()),
        ] {
            buf.push_str(field);
            buf.push('=');
            framed(buf, value);
            buf.push('\n');
        }
        buf.push_str("data_generation_count=");
        framed(buf, &self.data_generations.len().to_string());
        buf.push('\n');
        for generation in &self.data_generations {
            buf.push_str("data_generation=");
            framed(buf, generation.as_str());
            buf.push('\n');
        }
        for (field, value) in [
            ("calendar_revision", self.calendar_revision.as_str()),
            (
                "corporate_action_revision",
                self.corporate_action_revision.as_str(),
            ),
            ("feature_revision", self.feature_revision.as_str()),
            (
                "label_generator_version",
                self.label_generator_version.as_str(),
            ),
            ("label_price_basis", self.label_price_basis.code()),
            ("pm_policy_version", self.pm_policy_version.as_str()),
            (
                "capital_policy_version",
                self.capital_policy_version.as_str(),
            ),
            (
                "execution_model_version",
                self.execution_model_version.as_str(),
            ),
            ("cost_model_version", self.cost_model_version.as_str()),
        ] {
            buf.push_str(field);
            buf.push('=');
            framed(buf, value);
            buf.push('\n');
        }
        buf.push_str("random_seed=");
        framed_option(buf, self.random_seed.map(|s| s.to_string()).as_deref());
        buf.push('\n');
        buf.push_str("rng_algorithm_version=");
        framed_option(
            buf,
            self.rng_algorithm_version
                .as_ref()
                .map(RngAlgorithmVersion::as_str),
        );
        buf.push('\n');
        buf.push_str("stream_partition_version=");
        framed_option(
            buf,
            self.stream_partition_version
                .as_ref()
                .map(StreamPartitionVersion::as_str),
        );
        buf.push('\n');
        for (field, value) in [
            ("data_window.start_ns", self.data_window.start_ns()),
            ("data_window.end_ns", self.data_window.end_ns()),
        ] {
            buf.push_str(field);
            buf.push('=');
            framed(buf, &value.to_string());
            buf.push('\n');
        }
    }

    /// The execution identity of this spec — see [`ExecutionSpecHash`].
    pub fn execution_hash(&self) -> ExecutionSpecHash {
        ExecutionSpecHash::derive(self)
    }
}

/// The digest of a [`TrialSpec`] — 64 lower-case hex characters.
///
/// The field is private and serde routes through [`TrialSpecHash::parse`], so a
/// truncated or upper-case digest cannot arrive from a struct literal or a JSON
/// document. It is the registry key, so a malformed one would split or merge
/// trial counts.
#[derive(
    Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(try_from = "String")]
pub struct TrialSpecHash(String);

impl TrialSpecHash {
    /// Derives the hash from every §1 axis.
    pub fn derive(spec: &TrialSpec) -> TrialSpecHash {
        TrialSpecHash(hex::encode(Sha256::digest(spec.hash_input().as_bytes())))
    }

    /// Accepts a previously derived hash.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] for anything that is not 64 lower-case hex.
    pub fn parse(value: impl Into<String>) -> Result<TrialSpecHash, TrialError> {
        Ok(TrialSpecHash(sha256_hex("trial_spec_hash", value.into())?))
    }

    /// The validated digest.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for TrialSpecHash {
    type Error = TrialError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        TrialSpecHash::parse(value)
    }
}

impl core::fmt::Display for TrialSpecHash {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The digest of a [`TrialSpec`]'s **execution** axes — 64 lower-case hex.
///
/// [`TrialSpecHash`] identifies a registered row: every §1 axis, lineage
/// included, so the registry stays an append-only audit of what was declared.
/// This hash identifies the *replay*: `STRATEGY.md` §11's "고유 실행 명세", the
/// thing the overfitting gate's `N` counts. Two rows that differ only in
/// `trial_id`, `variants_tested` or another lineage axis share one of these,
/// and [`TrialRegistry::distinct_trials`] counts them once (GPT-AUTO-CHECK-0020).
#[derive(
    Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(try_from = "String")]
pub struct ExecutionSpecHash(String);

impl ExecutionSpecHash {
    /// Derives the hash from the execution axes only.
    pub fn derive(spec: &TrialSpec) -> ExecutionSpecHash {
        ExecutionSpecHash(hex::encode(Sha256::digest(
            spec.execution_hash_input().as_bytes(),
        )))
    }

    /// Accepts a previously derived hash.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] for anything that is not 64 lower-case hex.
    pub fn parse(value: impl Into<String>) -> Result<ExecutionSpecHash, TrialError> {
        Ok(ExecutionSpecHash(sha256_hex(
            "execution_spec_hash",
            value.into(),
        )?))
    }

    /// The validated digest.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for ExecutionSpecHash {
    type Error = TrialError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        ExecutionSpecHash::parse(value)
    }
}

impl core::fmt::Display for ExecutionSpecHash {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

// ── registry ─────────────────────────────────────────────────────────────────

/// What a [`TrialRegistry::register`] call did.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Registered {
    /// `true` when this spec's **execution** identity had never been registered
    /// before — the call added one to the multiplicity count.
    ///
    /// `false` is not a failure: re-running a specification is legitimate and
    /// often necessary (`IMP-70` §11 uses it as the determinism check), and a
    /// new row that only re-labels a known replay (`trial_id`, lineage) is
    /// audit, not a new trial.
    pub first: bool,
    /// `true` when this exact row (every §1 axis) had never been stored — the
    /// call appended to the audit ledger.
    pub new_row: bool,
    /// How many distinct **execution** specifications the registry holds after
    /// this call.
    ///
    /// This is the `N` of `STRATEGY.md` §11's overfitting gate — the number
    /// MinBTL bounds and DSR deflates by — which is why neither a repeat
    /// registration nor a re-labelled row changes it.
    pub count_distinct: usize,
}

/// The rows registered under one execution identity, in registration order,
/// and the multiplicity they declare.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ExecutionLineage {
    rows: Vec<TrialSpecHash>,
    /// The largest `variants_tested` any row under this execution declared.
    ///
    /// The largest, not the sum: successive rows for one replay are revisions
    /// of the same declaration, and summing them would count the same siblings
    /// again with every re-registration (GPT-AUTO-CHECK-0020 P0-3).
    variants_declared: u32,
}

/// Append-only ledger of registered [`TrialSpec`]s.
///
/// Two keys, two questions. Rows are keyed by [`TrialSpecHash`] (every §1 axis)
/// and answer *what was declared*: there is no remove and no overwrite, because
/// `STRATEGY.md` §11 keeps failed siblings precisely as deleting them is how a
/// search of five hundred variants reports itself as one. Rows are grouped by
/// [`ExecutionSpecHash`] (the execution axes only) and answer *what was run*:
/// that group count is the `N` the overfitting gate deflates by. A row that
/// re-labels a known replay — another `trial_id`, a revised `variants_tested`,
/// another hypothesis — joins its group and adds nothing to `N` (`IMP-70` §1:
/// *같은 TrialSpec hash 재실행은 새로운 독립 trial count가 아니다*, read at the
/// execution identity per GPT-AUTO-CHECK-0020).
#[derive(Clone, Debug, Default)]
pub struct TrialRegistry {
    rows: BTreeMap<TrialSpecHash, TrialSpec>,
    executions: BTreeMap<ExecutionSpecHash, ExecutionLineage>,
}

impl TrialRegistry {
    /// An empty registry.
    pub fn new() -> TrialRegistry {
        TrialRegistry::default()
    }

    /// Registers a specification, or recognises it as one already held.
    pub fn register(&mut self, spec: TrialSpec) -> Registered {
        let row_hash = TrialSpecHash::derive(&spec);
        let execution_hash = spec.execution_hash();
        let variants = spec.variants_tested();
        let new_row = !self.rows.contains_key(&row_hash);
        let first = !self.executions.contains_key(&execution_hash);
        if new_row {
            let lineage = self.executions.entry(execution_hash).or_default();
            lineage.rows.push(row_hash.clone());
            lineage.variants_declared = lineage.variants_declared.max(variants);
            self.rows.insert(row_hash, spec);
        }
        Registered {
            first,
            new_row,
            count_distinct: self.executions.len(),
        }
    }

    /// How many distinct **execution** specifications are registered — the `N`
    /// of the overfitting gate.
    pub fn distinct_trials(&self) -> usize {
        self.executions.len()
    }

    /// How many rows the audit ledger holds, lineage included.
    pub fn rows(&self) -> usize {
        self.rows.len()
    }

    /// Total declared multiplicity: for each distinct execution, the largest
    /// `variants_tested` its rows declare, summed over executions.
    ///
    /// Taken over executions rather than rows or `register` calls: a repeat
    /// registration, a re-labelled row and a revised declaration must none of
    /// them inflate the count, for the same reason they must not inflate
    /// [`TrialRegistry::distinct_trials`].
    pub fn variants_tested_total(&self) -> u64 {
        self.executions
            .values()
            .map(|lineage| u64::from(lineage.variants_declared))
            .sum()
    }

    /// The rows registered under one execution identity, in registration
    /// order; [`None`] when nothing ran under it.
    pub fn lineage(&self, execution: &ExecutionSpecHash) -> Option<&[TrialSpecHash]> {
        self.executions
            .get(execution)
            .map(|lineage| lineage.rows.as_slice())
    }

    /// Whether this row hash is registered.
    pub fn contains(&self, hash: &TrialSpecHash) -> bool {
        self.rows.contains_key(hash)
    }

    /// The registered specification for a row hash.
    pub fn get(&self, hash: &TrialSpecHash) -> Option<&TrialSpec> {
        self.rows.get(hash)
    }

    /// Every registered row, ordered by row hash.
    pub fn iter(&self) -> impl Iterator<Item = (&TrialSpecHash, &TrialSpec)> {
        self.rows.iter()
    }
}

// ── data roles, intervals, purge/embargo ─────────────────────────────────────

/// What a data interval is allowed to be used for (`IMP-70` §2, §4).
///
/// §2 names the *ledger* vocabulary — `DEV`, `VALIDATION`, `FINAL_UNTOUCHED` —
/// which is what a `HoldoutAccess` row records. §4 needs a second distinction
/// §2 does not make: purge is defined between a **training** interval and an
/// evaluation interval, and `DEV` covers both sides of that split. These four
/// variants are the §4 vocabulary: [`DataRole::Train`] is the only role whose
/// rows a model fits on, and the other three are evaluation windows of
/// increasing scarcity ([`DataRole::Holdout`] being §2's `FINAL_UNTOUCHED`).
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum DataRole {
    /// Rows a model may fit on.
    #[serde(rename = "TRAIN")]
    Train,
    /// Candidate comparison (§2 `VALIDATION`).
    #[serde(rename = "VALIDATION")]
    Validation,
    /// Held-out evaluation inside the development cycle.
    #[serde(rename = "TEST")]
    Test,
    /// §2 `FINAL_UNTOUCHED`: opened a limited number of times, under a
    /// `HoldoutAccess` ledger row.
    #[serde(rename = "HOLDOUT")]
    Holdout,
}

impl DataRole {
    /// Every role, in declaration order.
    pub const ALL: [DataRole; 4] = [
        DataRole::Train,
        DataRole::Validation,
        DataRole::Test,
        DataRole::Holdout,
    ];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            DataRole::Train => "TRAIN",
            DataRole::Validation => "VALIDATION",
            DataRole::Test => "TEST",
            DataRole::Holdout => "HOLDOUT",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    ///
    /// # Errors
    ///
    /// [`TrialError::UnknownCode`] for anything that is not one of the four.
    pub fn from_code(code: &str) -> Result<DataRole, TrialError> {
        DataRole::ALL
            .into_iter()
            .find(|role| role.code() == code)
            .ok_or_else(|| TrialError::UnknownCode(code.to_string()))
    }

    /// Whether rows in this interval may be fitted on.
    pub const fn is_trainable(self) -> bool {
        matches!(self, DataRole::Train)
    }
}

impl core::fmt::Display for DataRole {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// One data interval and the forward horizon its labels reach into
/// (`IMP-70` §3 `label_window_end`, §4 "interval metadata 기준").
///
/// Fields are private and [`IntervalMeta::new`] is the only way to build one: a
/// negative horizon or a reversed window would make [`purge`] compute a smaller
/// forbidden zone than the data actually occupies, and purging *less* than the
/// truth is exactly the leak §4 exists to stop.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct IntervalMeta {
    role: DataRole,
    start_ns: i64,
    end_ns: i64,
    forward_horizon_ns: i64,
}

impl IntervalMeta {
    /// Rejects a reversed window or a negative forward horizon.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidRange`] when `end_ns <= start_ns`;
    /// [`TrialError::InvalidField`] when `forward_horizon_ns < 0` or the label
    /// window would overflow `i64`.
    pub fn new(
        role: DataRole,
        start_ns: i64,
        end_ns: i64,
        forward_horizon_ns: i64,
    ) -> Result<IntervalMeta, TrialError> {
        if end_ns <= start_ns {
            return Err(TrialError::InvalidRange { start_ns, end_ns });
        }
        if forward_horizon_ns < 0 {
            return Err(TrialError::invalid(
                "interval_meta.forward_horizon_ns",
                "must not be negative",
            ));
        }
        if end_ns.checked_add(forward_horizon_ns).is_none() {
            return Err(TrialError::invalid(
                "interval_meta.forward_horizon_ns",
                "label window end overflows i64",
            ));
        }
        Ok(IntervalMeta {
            role,
            start_ns,
            end_ns,
            forward_horizon_ns,
        })
    }

    /// What this interval may be used for.
    pub const fn role(self) -> DataRole {
        self.role
    }

    /// Inclusive start, epoch nanoseconds.
    pub const fn start_ns(self) -> i64 {
        self.start_ns
    }

    /// Exclusive end of the observation window, epoch nanoseconds.
    pub const fn end_ns(self) -> i64 {
        self.end_ns
    }

    /// How far past [`IntervalMeta::end_ns`] this interval's labels resolve.
    pub const fn forward_horizon_ns(self) -> i64 {
        self.forward_horizon_ns
    }

    /// End of the label window: `end_ns + forward_horizon_ns`
    /// (`IMP-70` §3 `label_window_end`).
    pub const fn label_window_end_ns(self) -> i64 {
        self.end_ns.saturating_add(self.forward_horizon_ns)
    }
}

/// The version-managed purge/embargo policy (`IMP-70` §4).
///
/// §4 forbids a fixed percentage: the embargo has to follow the forward horizon
/// and the market's structure, so both are *inputs* here and the policy carries
/// a `version` and a `structure_note` saying which structure it was derived
/// from. Fields are private and [`PurgeEmbargoSpec::new`] is the only way to
/// build one, so an unversioned or unexplained embargo cannot reach [`purge`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PurgeEmbargoSpec {
    version: String,
    horizon_ns: i64,
    embargo_ns: i64,
    structure_note: String,
}

impl PurgeEmbargoSpec {
    /// Rejects a blank version or note and a non-positive horizon or embargo.
    ///
    /// An embargo of zero is refused rather than defaulted: "no embargo" is a
    /// policy decision about a specific market structure, and §4 requires such a
    /// decision to be stated and versioned, not inferred from an unset field.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] for a blank `version` or `structure_note`,
    /// or a `horizon_ns`/`embargo_ns` that is not positive.
    pub fn new(
        version: impl Into<String>,
        horizon_ns: i64,
        embargo_ns: i64,
        structure_note: impl Into<String>,
    ) -> Result<PurgeEmbargoSpec, TrialError> {
        if horizon_ns <= 0 {
            return Err(TrialError::invalid(
                "purge_embargo_spec.horizon_ns",
                "must be positive",
            ));
        }
        if embargo_ns <= 0 {
            return Err(TrialError::invalid(
                "purge_embargo_spec.embargo_ns",
                "must be positive: a zero embargo is a versioned policy decision, not a default",
            ));
        }
        Ok(PurgeEmbargoSpec {
            version: non_blank("purge_embargo_spec.version", version.into())?,
            horizon_ns,
            embargo_ns,
            structure_note: non_blank("purge_embargo_spec.structure_note", structure_note.into())?,
        })
    }

    /// Policy version.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// The declared forward horizon, in nanoseconds.
    pub const fn horizon_ns(&self) -> i64 {
        self.horizon_ns
    }

    /// The declared embargo, in nanoseconds.
    pub const fn embargo_ns(&self) -> i64 {
        self.embargo_ns
    }

    /// Which market structure the embargo was derived from.
    pub fn structure_note(&self) -> &str {
        &self.structure_note
    }
}

/// Why a training interval was removed (`IMP-70` §4).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PurgeReason {
    /// Its label window overlaps a test window's label window: the row's
    /// outcome is partly decided inside the period being evaluated.
    OverlapsForwardHorizon,
    /// It starts inside the embargo that follows a test window: no overlap, but
    /// close enough that serial dependence still carries the test period's
    /// information.
    WithinEmbargo,
}

impl PurgeReason {
    /// Every reason, in declaration order.
    pub const ALL: [PurgeReason; 2] = [
        PurgeReason::OverlapsForwardHorizon,
        PurgeReason::WithinEmbargo,
    ];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            PurgeReason::OverlapsForwardHorizon => "OVERLAPS_FORWARD_HORIZON",
            PurgeReason::WithinEmbargo => "WITHIN_EMBARGO",
        }
    }
}

impl core::fmt::Display for PurgeReason {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// What [`purge`] decided about each training interval.
///
/// Both lists hold indices into the `train` slice and are sorted ascending, so
/// the result reads the same whatever order the caller assembled its intervals
/// in. Fields are private so that sortedness stays a guarantee rather than a
/// habit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PurgeResult {
    kept: Vec<usize>,
    purged: Vec<(usize, PurgeReason)>,
}

impl PurgeResult {
    /// Indices of the training intervals that survived, ascending.
    pub fn kept(&self) -> &[usize] {
        &self.kept
    }

    /// Indices of the removed training intervals with their reason, ascending
    /// by index.
    pub fn purged(&self) -> &[(usize, PurgeReason)] {
        &self.purged
    }

    /// The reason a given training index was removed, if it was.
    pub fn reason(&self, index: usize) -> Option<PurgeReason> {
        self.purged
            .iter()
            .find(|(idx, _)| *idx == index)
            .map(|(_, reason)| *reason)
    }
}

/// Removes the training intervals a test window makes unusable
/// (`IMP-70` §4).
///
/// Two rules, applied in this order per training interval:
///
/// 1. **Overlap.** The test window occupies `[start_ns, end_ns + horizon]`,
///    where `horizon = max(spec.horizon_ns, test.forward_horizon_ns)`. §4 says
///    the purge is decided on *interval metadata*, and it also says the embargo
///    policy is *version managed*; taking the larger of the two honours both and
///    can only ever purge more, never less. The training interval occupies its
///    own label window `[start_ns, label_window_end_ns]` (§3
///    `label_window_end`), because a training row whose outcome resolves inside
///    the test period leaks it even when the row itself is entirely before the
///    test. Closed-interval overlap of the two spans ⇒
///    [`PurgeReason::OverlapsForwardHorizon`].
/// 2. **Embargo.** Otherwise, a training interval that *starts* in
///    `(zone_end, zone_end + embargo_ns]` ⇒ [`PurgeReason::WithinEmbargo`]. The
///    embargo is forward-only: it protects against serial dependence carrying
///    the test period's information into the rows that immediately follow it.
///
/// Overlap wins over embargo whenever both fire, for any test interval, so the
/// reason does not depend on the order of `test`. The output is sorted by
/// training index, so it does not depend on the order of `train` either.
///
/// # Errors
///
/// [`TrialError::RoleMismatch`] when a `train` interval is not
/// [`DataRole::Train`], or a `test` interval is. Refused rather than computed:
/// §2's failure mode is role confusion, and a purge that quietly accepted the
/// holdout as training data would return a clean-looking answer for a leaked
/// experiment.
pub fn purge(
    train: &[IntervalMeta],
    test: &[IntervalMeta],
    spec: &PurgeEmbargoSpec,
) -> Result<PurgeResult, TrialError> {
    for interval in train {
        if !interval.role().is_trainable() {
            return Err(TrialError::RoleMismatch {
                side: "train",
                found: interval.role(),
            });
        }
    }
    for interval in test {
        if interval.role().is_trainable() {
            return Err(TrialError::RoleMismatch {
                side: "test",
                found: interval.role(),
            });
        }
    }

    let mut kept = Vec::new();
    let mut purged = Vec::new();
    for (index, candidate) in train.iter().enumerate() {
        let mut reason: Option<PurgeReason> = None;
        for window in test {
            let horizon = spec.horizon_ns().max(window.forward_horizon_ns());
            let zone_start = window.start_ns();
            let zone_end = window.end_ns().saturating_add(horizon);
            let overlaps =
                candidate.start_ns() <= zone_end && candidate.label_window_end_ns() >= zone_start;
            if overlaps {
                reason = Some(PurgeReason::OverlapsForwardHorizon);
                break;
            }
            let embargo_end = zone_end.saturating_add(spec.embargo_ns());
            if candidate.start_ns() > zone_end && candidate.start_ns() <= embargo_end {
                reason = Some(PurgeReason::WithinEmbargo);
            }
        }
        match reason {
            Some(reason) => purged.push((index, reason)),
            None => kept.push(index),
        }
    }
    Ok(PurgeResult { kept, purged })
}

// ── labelling ────────────────────────────────────────────────────────────────

/// Which direction the position was taken in.
///
/// `stock_position::Side` is the *order* side (BUY/SELL) and lives in a crate
/// this one does not depend on; this is the position's direction, which is what
/// decides whether the target is above or below the entry.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum LabelSide {
    /// Target above entry, stop below.
    #[serde(rename = "LONG")]
    Long,
    /// Target below entry, stop above.
    #[serde(rename = "SHORT")]
    Short,
}

impl LabelSide {
    /// Every side, in declaration order.
    pub const ALL: [LabelSide; 2] = [LabelSide::Long, LabelSide::Short];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            LabelSide::Long => "LONG",
            LabelSide::Short => "SHORT",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    ///
    /// # Errors
    ///
    /// [`TrialError::UnknownCode`] for anything that is not `LONG` or `SHORT`.
    pub fn from_code(code: &str) -> Result<LabelSide, TrialError> {
        LabelSide::ALL
            .into_iter()
            .find(|side| side.code() == code)
            .ok_or_else(|| TrialError::UnknownCode(code.to_string()))
    }
}

impl core::fmt::Display for LabelSide {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// Whether a bar is a tradable observation, and if not, why not.
///
/// A boolean `halted` flag cannot express a delisting, and `IMP-70` §13 names
/// all three censoring causes (`data end/delist/halt`), so the status is an
/// enum: a path that ends because the instrument stopped existing is a
/// different fact from one that ends because the data did.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum BarStatus {
    /// Ordinary tradable bar.
    #[serde(rename = "TRADING")]
    Trading,
    /// The instrument was halted over this bar.
    #[serde(rename = "HALTED")]
    Halted,
    /// The instrument was delisted at this bar.
    #[serde(rename = "DELISTED")]
    Delisted,
}

impl BarStatus {
    /// Every status, in declaration order.
    pub const ALL: [BarStatus; 3] = [BarStatus::Trading, BarStatus::Halted, BarStatus::Delisted];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            BarStatus::Trading => "TRADING",
            BarStatus::Halted => "HALTED",
            BarStatus::Delisted => "DELISTED",
        }
    }
}

impl core::fmt::Display for BarStatus {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// One bar of the forward path a label is read from.
///
/// Fields are private and [`LabelBar::new`] is the only way to build one: a bar
/// whose high is below its low, or whose close is outside its range, would make
/// the target/stop comparison answer a question about a bar that never traded.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct LabelBar {
    high: Price,
    low: Price,
    close: Price,
    status: BarStatus,
}

impl LabelBar {
    /// Rejects an inconsistent bar.
    ///
    /// # Errors
    ///
    /// [`TrialError::ScaleMismatch`] when `high`, `low` and `close` are not all
    /// at one scale; [`TrialError::InvalidField`] when `low <= 0`, `high < low`
    /// or `close` is outside `[low, high]`.
    pub fn new(
        high: Price,
        low: Price,
        close: Price,
        status: BarStatus,
    ) -> Result<LabelBar, TrialError> {
        same_scale("label.bar.low", high.scale(), low.scale())?;
        same_scale("label.bar.close", high.scale(), close.scale())?;
        // `Fixed` carries a sign; a traded price does not. A bar at or below
        // zero is not market data and must not enter the win/loss population.
        if low.raw() <= 0 {
            return Err(TrialError::invalid(
                "label.bar.low",
                "a traded price is positive",
            ));
        }
        if high.raw() < low.raw() {
            return Err(TrialError::invalid(
                "label.bar.high",
                "must not be below the bar's low",
            ));
        }
        if close.raw() < low.raw() || close.raw() > high.raw() {
            return Err(TrialError::invalid(
                "label.bar.close",
                "must lie within the bar's range",
            ));
        }
        Ok(LabelBar {
            high,
            low,
            close,
            status,
        })
    }

    /// Highest traded price of the bar.
    pub const fn high(self) -> Price {
        self.high
    }

    /// Lowest traded price of the bar.
    pub const fn low(self) -> Price {
        self.low
    }

    /// Closing price of the bar.
    pub const fn close(self) -> Price {
        self.close
    }

    /// Whether the bar is tradable, halted or the delisting point.
    pub const fn status(self) -> BarStatus {
        self.status
    }
}

/// Why a path produced no win and no loss (`IMP-70` §13).
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum CensorReason {
    /// The path ran out before either level was reached.
    #[serde(rename = "DATA_END")]
    DataEnd,
    /// The instrument was delisted before either level was reached.
    #[serde(rename = "DELIST")]
    Delist,
    /// The instrument was halted before either level was reached.
    #[serde(rename = "HALT")]
    Halt,
}

impl CensorReason {
    /// Every reason, in declaration order.
    pub const ALL: [CensorReason; 3] = [
        CensorReason::DataEnd,
        CensorReason::Delist,
        CensorReason::Halt,
    ];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            CensorReason::DataEnd => "DATA_END",
            CensorReason::Delist => "DELIST",
            CensorReason::Halt => "HALT",
        }
    }
}

impl core::fmt::Display for CensorReason {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// The outcome of one target-before-stop label (`IMP-70` §13).
///
/// The two non-binary variants are the point of the type.
/// [`LabelOutcome::Ambiguous`] is what a bar that touched both levels produces —
/// intrabar order is unknowable from OHLC, and `STRATEGY.md` §11 requires the
/// ambiguity to be *shown*, not resolved by a convention. [`LabelOutcome::Censored`]
/// is what an unfinished path produces. Neither may be folded into a win or a
/// loss: doing so is the cheapest way to manufacture an edge that does not
/// exist.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LabelOutcome {
    /// Target reached first.
    Win,
    /// Stop reached first.
    Loss,
    /// One bar touched both target and stop; which came first is unknowable
    /// from this data.
    Ambiguous,
    /// Neither level was reached before the path ended.
    Censored(CensorReason),
}

impl LabelOutcome {
    /// Stable contract string. The censored variant carries its reason:
    /// `CENSORED_DATA_END`, `CENSORED_DELIST`, `CENSORED_HALT`.
    pub const fn code(self) -> &'static str {
        match self {
            LabelOutcome::Win => "WIN",
            LabelOutcome::Loss => "LOSS",
            LabelOutcome::Ambiguous => "AMBIGUOUS",
            LabelOutcome::Censored(CensorReason::DataEnd) => "CENSORED_DATA_END",
            LabelOutcome::Censored(CensorReason::Delist) => "CENSORED_DELIST",
            LabelOutcome::Censored(CensorReason::Halt) => "CENSORED_HALT",
        }
    }

    /// Whether this outcome belongs in a win/loss population at all.
    ///
    /// `false` for [`LabelOutcome::Ambiguous`] and [`LabelOutcome::Censored`]:
    /// they are evidence about the path, not about the hypothesis, and a hit
    /// rate that silently drops or absorbs them reports a different experiment.
    pub const fn is_resolved(self) -> bool {
        matches!(self, LabelOutcome::Win | LabelOutcome::Loss)
    }
}

impl core::fmt::Display for LabelOutcome {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// The label generator this crate implements: `IMP-70` §13's target-before-stop
/// rule with ambiguity and censoring intact, as [`label`] computes it.
///
/// `IN-0087` puts the generator version in the trial fingerprint, which only
/// means anything if the version names the code that actually ran — so [`label`]
/// refuses a [`LabelSpec`] declaring any other generator rather than stamping a
/// claim it cannot honour. Changing the rule below means changing this string
/// in the same edit, which moves every [`TrialSpecHash`] that declared it.
pub const LABEL_GENERATOR_VERSION: &str = "target_before_stop.v1";

/// Which label generator ran, and on which price series (`IN-0087`).
///
/// Fields are private and [`LabelSpec::new`] is the only way to build one, so a
/// [`Labelled`] outcome always carries a validated provenance pair rather than
/// two loose strings a caller may have left empty.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LabelSpec {
    generator_version: LabelGeneratorVersion,
    price_basis: LabelPriceBasis,
}

impl LabelSpec {
    /// Rejects a blank generator version.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] for an empty or whitespace-only
    /// `generator_version`.
    pub fn new(
        generator_version: impl Into<String>,
        price_basis: LabelPriceBasis,
    ) -> Result<LabelSpec, TrialError> {
        Ok(LabelSpec {
            generator_version: LabelGeneratorVersion(non_blank(
                "label.spec.generator_version",
                generator_version.into(),
            )?),
            price_basis,
        })
    }

    /// The declared generator version.
    pub const fn generator_version(&self) -> &LabelGeneratorVersion {
        &self.generator_version
    }

    /// The price series the path was read from.
    pub const fn price_basis(&self) -> LabelPriceBasis {
        self.price_basis
    }
}

/// A label and the [`LabelSpec`] it was produced under.
///
/// The outcome never travels alone: `IN-0087` requires a label to be traceable
/// to the generator and price policy that made it, and a bare
/// [`LabelOutcome`] in a training row cannot say whether `WIN` came from an
/// adjusted or a raw path. Fields are private, so the stamp cannot be replaced
/// after the fact.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Labelled {
    outcome: LabelOutcome,
    spec: LabelSpec,
}

impl Labelled {
    /// What the path did.
    pub const fn outcome(&self) -> LabelOutcome {
        self.outcome
    }

    /// The generator version and price basis that produced it.
    pub const fn spec(&self) -> &LabelSpec {
        &self.spec
    }
}

/// Refuses two prices that are not at one scale.
fn same_scale(field: &str, expected: u8, found: u8) -> Result<(), TrialError> {
    if expected != found {
        return Err(TrialError::ScaleMismatch {
            field: field.to_string(),
            expected,
            found,
        });
    }
    Ok(())
}

/// Reads the target-before-stop label of one forward path (`IMP-70` §13).
///
/// Walks the path in order and stops at the first bar that decides it:
///
/// | bar | verdict |
/// |---|---|
/// | [`BarStatus::Halted`] | [`LabelOutcome::Censored`] `(Halt)` |
/// | [`BarStatus::Delisted`] | [`LabelOutcome::Censored`] `(Delist)` |
/// | touches target **and** stop | [`LabelOutcome::Ambiguous`] |
/// | touches target only | [`LabelOutcome::Win`] |
/// | touches stop only | [`LabelOutcome::Loss`] |
/// | path exhausted | [`LabelOutcome::Censored`] `(DataEnd)` |
///
/// A halted or delisted bar is censored *before* its prices are read: whatever
/// range such a bar reports, a level "touched" while the instrument could not
/// be traded is not a fill.
///
/// Comparisons are integer: `Price` is [`stock_domain::numeric::Fixed`] and
/// every price involved must be at one scale, so no rescaling — and therefore
/// no rounding — happens inside the decision.
///
/// # Provenance
///
/// `spec` is `IN-0087`'s label provenance and both halves behave differently.
/// [`LabelSpec::generator_version`] is *checked*: only
/// [`LABEL_GENERATOR_VERSION`] — the rule in the table above — is accepted, so
/// a row can never claim a generator this code does not implement.
/// [`LabelSpec::price_basis`] is *stamped*: adjusting prices for corporate
/// actions happens upstream, in whatever produced `path`, `entry`, `target` and
/// `stop`. This function compares the numbers it is given and records which
/// basis the caller says they are on; it cannot verify that claim, and a caller
/// that adjusts the path but declares [`LabelPriceBasis::Raw`] will be believed.
///
/// # Errors
///
/// [`TrialError::InvalidField`] for a `spec` naming another generator, an empty
/// path, or levels on the wrong side of the entry for the given [`LabelSide`];
/// [`TrialError::ScaleMismatch`] when `entry`, `target`, `stop` and every bar
/// are not all at one scale.
pub fn label(
    path: &[LabelBar],
    entry: Price,
    target: Price,
    stop: Price,
    side: LabelSide,
    spec: &LabelSpec,
) -> Result<Labelled, TrialError> {
    if spec.generator_version().as_str() != LABEL_GENERATOR_VERSION {
        return Err(TrialError::invalid(
            "label.spec.generator_version",
            &format!(
                "this generator is {LABEL_GENERATOR_VERSION}: a label may not be \
                 stamped with a version whose rule did not produce it"
            ),
        ));
    }
    if path.is_empty() {
        return Err(TrialError::invalid(
            "label.path",
            "must contain at least one bar",
        ));
    }
    let scale = entry.scale();
    same_scale("label.target", scale, target.scale())?;
    same_scale("label.stop", scale, stop.scale())?;
    for (field, level) in [
        ("label.entry", entry),
        ("label.target", target),
        ("label.stop", stop),
    ] {
        if level.raw() <= 0 {
            return Err(TrialError::invalid(field, "a price level is positive"));
        }
    }
    match side {
        LabelSide::Long => {
            if target.raw() <= entry.raw() {
                return Err(TrialError::invalid(
                    "label.target",
                    "a long target must be above the entry",
                ));
            }
            if stop.raw() >= entry.raw() {
                return Err(TrialError::invalid(
                    "label.stop",
                    "a long stop must be below the entry",
                ));
            }
        }
        LabelSide::Short => {
            if target.raw() >= entry.raw() {
                return Err(TrialError::invalid(
                    "label.target",
                    "a short target must be below the entry",
                ));
            }
            if stop.raw() <= entry.raw() {
                return Err(TrialError::invalid(
                    "label.stop",
                    "a short stop must be above the entry",
                ));
            }
        }
    }
    let stamped = |outcome: LabelOutcome| Labelled {
        outcome,
        spec: spec.clone(),
    };
    for (index, bar) in path.iter().enumerate() {
        // `LabelBar::new` already pinned high/low/close to one scale, so one
        // check per bar settles the whole bar against the entry's scale.
        same_scale(&format!("label.path[{index}]"), scale, bar.high().scale())?;
        match bar.status() {
            BarStatus::Halted => return Ok(stamped(LabelOutcome::Censored(CensorReason::Halt))),
            BarStatus::Delisted => {
                return Ok(stamped(LabelOutcome::Censored(CensorReason::Delist)));
            }
            BarStatus::Trading => {}
        }
        let (target_hit, stop_hit) = match side {
            LabelSide::Long => (
                bar.high().raw() >= target.raw(),
                bar.low().raw() <= stop.raw(),
            ),
            LabelSide::Short => (
                bar.low().raw() <= target.raw(),
                bar.high().raw() >= stop.raw(),
            ),
        };
        match (target_hit, stop_hit) {
            (true, true) => return Ok(stamped(LabelOutcome::Ambiguous)),
            (true, false) => return Ok(stamped(LabelOutcome::Win)),
            (false, true) => return Ok(stamped(LabelOutcome::Loss)),
            (false, false) => {}
        }
    }
    Ok(stamped(LabelOutcome::Censored(CensorReason::DataEnd)))
}
