//! Promotion evidence and the champion/challenger slot
//! (`plan/impl/IMP-70-VALIDATION.md` §16, §17, `STRATEGY.md` §11,
//! `plan/MEA.md` MEA-15).
//!
//! [`crate::trial`] answers *which experiment is this*, [`crate::holdout`]
//! answers *may its holdout result still be cited*, and [`crate::uncertainty`]
//! answers *how much does this cohort actually say*. This module is where those
//! three meet a decision: **is this package allowed to replace the one that is
//! running?**
//!
//! Two contracts, kept apart on purpose.
//!
//! 1. **§16 evidence.** [`PromotionEvidence`] is the eleven-field bundle §16
//!    names, and nothing else. It is built once, validated against the trial
//!    registry and the holdout ledger, and read afterwards; there is no setter
//!    and no field-by-field constructor, because a bundle that could be amended
//!    after it was assembled is a bundle that can be made to agree with any
//!    outcome.
//! 2. **§17 replacement.** [`ChampionSlot::promote`] refuses to replace the
//!    champion until all four §17 passes — replay, validation, untouched,
//!    shadow — are in hand, and on success moves the old champion to
//!    [`ChampionState::NoNew`] rather than removing it. §17's *open position pin
//!    유지* is why: a superseded package still owns the positions it opened, so
//!    deleting its slot would orphan them.
//!
//! # The gates, and what they are not
//!
//! [`TierGate`], [`CohortGate`] and [`MinBtl`] carry `STRATEGY.md` §11's
//! thresholds as named constants and report **every** axis that failed, never
//! the first. A caller told only "Tier 2 failed" cannot tell a cohort that is
//! two trades short from one whose PBO says the result is search.
//!
//! They are profitability gates. `STRATEGY.md` §11 states that 수익성 기준과
//! 플랫폼 correctness 기준은 서로 덮지 못한다, so passing every gate here is not
//! a statement about determinism, reconciliation or the `PLAN.md` §6 LIVE gates,
//! and none of those is evaluated in this module.
//!
//! # Nothing is deleted
//!
//! `STRATEGY.md` §11 forbids deleting results (*미달 전략은 NO_NEW/RETIRED 로
//! 이동하되 결과 삭제 금지*). [`ChampionSlot`] therefore has no removal API at
//! all: [`ChampionSlot::withhold`] moves a package's state and
//! [`ChampionSlot::packages`] can still see it afterwards. A search that keeps
//! only its winner reports five hundred variants as one, which is exactly the
//! multiplicity §11's overfitting gate exists to count.
//!
//! Purity matches the rest of the crate: no clock, no I/O, no `unwrap`.

use std::collections::{BTreeMap, BTreeSet};

use crate::error::TrialError;
use crate::holdout::{HoldoutLedger, VersionTuple, VersionTupleWire};
use crate::trial::{
    CostModelVersion, DatasetGenerationId, ExecutionModelVersion, FeatureRevision, HoldoutId,
    PackagePin, PackagePinWire, TimeRange, TimeRangeWire, TrialRegistry, TrialSpecHash,
};
use crate::uncertainty::{UncertaintyReport, UncertaintyReportWire};

// ── thresholds ───────────────────────────────────────────────────────────────

/// Tier 1 (`STRATEGY.md` §11 *승격 Tier*): minimum closed trades, `n ≥ 30`.
pub const TIER1_MIN_CLOSED: u32 = 30;
/// Tier 1: minimum net R, `net ≥ 0`.
pub const TIER1_MIN_NET_R: f64 = 0.0;
/// Tier 1: maximum drawdown multiple, `MDD k ≤ 1.5`.
pub const TIER1_MAX_MDD_K: f64 = 1.5;
/// Tier 1: maximum concentration, `편중 ≤ 50%`.
pub const TIER1_MAX_CONCENTRATION: f64 = 0.50;

/// Tier 2 (`STRATEGY.md` §11, 실자본): minimum Sharpe, `Sharpe ≥ 0.4`.
pub const TIER2_MIN_SHARPE: f64 = 0.4;
/// Tier 2: maximum drawdown multiple, `MDD k ≤ 1.2`.
pub const TIER2_MAX_MDD_K: f64 = 1.2;
/// Tier 2: maximum concentration, `편중 ≤ 40%`.
pub const TIER2_MAX_CONCENTRATION: f64 = 0.40;
/// Tier 2: minimum Deflated Sharpe Ratio, `DSR 0.95`.
pub const TIER2_MIN_DSR: f64 = 0.95;
/// Tier 2: maximum probability of back-test overfitting, `PBO 0.20`.
pub const TIER2_MAX_PBO: f64 = 0.20;

/// Cohort promotion gate (`STRATEGY.md` §11 *승격 관문*): `n_closed ≥ 50`.
pub const COHORT_MIN_CLOSED: u32 = 50;
/// Cohort promotion gate: `disjoint cohort ≥ 2`.
pub const COHORT_MIN_DISJOINT: u32 = 2;
/// Cohort promotion gate: `top trade share < 30%` — strict, as §11 writes it.
pub const COHORT_MAX_TOP_TRADE_SHARE: f64 = 0.30;

/// MinBTL (`STRATEGY.md` §11 과적합 게이트): five years of data bound the family
/// at 45 independent configurations.
pub const MINBTL_FIVE_YEAR_MAX_CONFIGS: u32 = 45;
/// MinBTL: two years of data bound the family at 7.
pub const MINBTL_TWO_YEAR_MAX_CONFIGS: u32 = 7;

/// Parts per million denominator for [`DataCoverage::covered_ppm`].
pub const PPM: u32 = 1_000_000;

// ── identifiers ──────────────────────────────────────────────────────────────

/// Rejects a blank or whitespace-only value.
///
/// The same rule `trial::non_blank` and `holdout::non_blank` apply, re-stated
/// for the reason `holdout` gives: those copies are module-private and this
/// module may not widen another module's surface. The error type and the message
/// are identical, so the three cannot drift into different notions of "blank".
fn non_blank(field: &str, value: String) -> Result<String, TrialError> {
    if value.trim().is_empty() {
        return Err(TrialError::invalid(field, "must not be blank"));
    }
    Ok(value)
}

/// Declares a validated string identifier: non-blank, `as_str`, `Display`,
/// transparent `Serialize` and a `TryFrom<String>` for the wire shapes below.
macro_rules! promotion_id {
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

        impl TryFrom<String> for $name {
            type Error = TrialError;

            fn try_from(value: String) -> Result<$name, TrialError> {
                $name::new(value)
            }
        }

        impl core::fmt::Display for $name {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

promotion_id!(
    /// The release bundle this promotion ships under (`IMP-70` §16
    /// `release_bundle_id`, `IMP-CODE-RULES` §9 common log field).
    ///
    /// Required and non-blank: it is the id every log line, tape and order
    /// carries, so a promotion without one cannot be traced back from a live
    /// incident to the evidence that permitted it.
    ReleaseBundleId,
    "promotion_evidence.release_bundle_id"
);
promotion_id!(
    /// Where the fill model's calibration record lives (`IMP-70` §16
    /// `fill_model_calibration`, `IMP-80` §8).
    ///
    /// A reference rather than a copy of the calibration: §16 names the slot and
    /// fixes no schema for it, and re-modelling the calibration here would put a
    /// second, divergeable copy of `IMP-80`'s numbers in a crate that cannot
    /// recompute them.
    CalibrationRef,
    "promotion_evidence.fill_model_calibration.calibration_ref"
);
promotion_id!(
    /// Where a shadow arm's result is recorded.
    ShadowResultRef,
    "promotion_evidence.shadow_result.result_ref"
);
promotion_id!(
    /// Where the `FINAL_UNTOUCHED` opening's result is recorded — the same
    /// string a [`crate::holdout::HoldoutAccess`] row carries.
    UntouchedResultRef,
    "promotion_evidence.untouched_result.result_ref"
);

// ── shadow summary ───────────────────────────────────────────────────────────

/// Which shadow execution arm produced a result (`IMP-80` §9, ladder 80).
///
/// The three codes are `stock_execution`'s own — `IDEAL`, `REALISTIC`,
/// `STRESSED` — restated here rather than imported. `stock-execution` sits
/// *above* this crate in the dependency order (`ARCHITECTURE.md` §3), so
/// importing it would be a cycle; see the module's `SPEC_CONFLICT` note in
/// [`ShadowSummary`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
pub enum ShadowArm {
    /// Optimistic bound: no latency, no impact, no queue. Never promotion
    /// evidence.
    #[serde(rename = "IDEAL")]
    Ideal,
    /// One of the two headline arms for promotion.
    #[serde(rename = "REALISTIC")]
    Realistic,
    /// Realistic under a declared stress profile; the other headline arm.
    #[serde(rename = "STRESSED")]
    Stressed,
}

impl ShadowArm {
    /// Every arm, in declaration order.
    pub const ALL: [ShadowArm; 3] = [ShadowArm::Ideal, ShadowArm::Realistic, ShadowArm::Stressed];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            ShadowArm::Ideal => "IDEAL",
            ShadowArm::Realistic => "REALISTIC",
            ShadowArm::Stressed => "STRESSED",
        }
    }

    /// Parses a contract string.
    ///
    /// # Errors
    ///
    /// [`TrialError::UnknownCode`] for anything else.
    pub fn from_code(code: &str) -> Result<ShadowArm, TrialError> {
        ShadowArm::ALL
            .into_iter()
            .find(|arm| arm.code() == code)
            .ok_or_else(|| TrialError::UnknownCode(code.to_string()))
    }
}

impl core::fmt::Display for ShadowArm {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// Untrusted on-the-wire shape of [`ShadowSummary`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShadowSummaryWire {
    /// Arm contract string.
    pub arm: String,
    /// Whether the arm may be read as promotion evidence.
    pub promotion_eligible: bool,
    /// Simulated orders behind the result.
    pub n: u32,
    /// Where the full result is recorded.
    pub result_ref: String,
    /// Frozen execution model behind this arm.
    pub execution_model_version: String,
    /// Frozen cost model behind this arm.
    pub cost_model_version: String,
}

/// What one shadow arm produced, as §16's evidence bundle needs to read it.
///
/// **`SPEC_CONFLICT` — the shape of `realistic_shadow_result`.** §16 names the
/// two slots and fixes no type for them. The obvious candidate,
/// `stock_execution::shadow::ShadowTradeResult`, cannot be used: `stock-runtime`
/// is below `stock-execution` in the dependency order, so depending on it would
/// make a cycle. Chosen: a thin summary carrying exactly what the evidence check
/// needs — which arm, whether that arm is promotion-eligible, how many simulated
/// orders it covers, its execution/cost versions, and a reference to the full
/// result. Rejected alternatives:
/// (a) move the check into `stock-execution`, which would put the §16 bundle in
/// a crate that knows nothing about trials or holdouts; (b) invert the
/// dependency, which would make the runtime kernel depend on the execution
/// domain.
///
/// [`ShadowSummary::new`] refuses an [`ShadowArm::Ideal`] arm that claims to be
/// promotion-eligible, mirroring `stock_execution`'s own rule (`IMP-80` §9
/// 금지: *ideal P&L을 live promotion 기준으로 사용*). The two crates state the
/// same ban independently; neither relies on the other to enforce it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ShadowSummary {
    arm: ShadowArm,
    promotion_eligible: bool,
    n: u32,
    result_ref: ShadowResultRef,
    execution_model_version: ExecutionModelVersion,
    cost_model_version: CostModelVersion,
}

impl TryFrom<ShadowSummaryWire> for ShadowSummary {
    type Error = TrialError;

    /// # Errors
    ///
    /// [`TrialError::UnknownCode`] for an unknown arm, and whatever
    /// [`ShadowSummary::new`] refuses.
    fn try_from(wire: ShadowSummaryWire) -> Result<Self, Self::Error> {
        ShadowSummary::new(
            ShadowArm::from_code(&wire.arm)?,
            wire.promotion_eligible,
            wire.n,
            ShadowResultRef::new(wire.result_ref)?,
            ExecutionModelVersion::new(wire.execution_model_version)?,
            CostModelVersion::new(wire.cost_model_version)?,
        )
    }
}

impl ShadowSummary {
    /// The one construction path.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] when `n == 0` — an arm that simulated no
    /// order produced no result — or when an [`ShadowArm::Ideal`] summary claims
    /// to be promotion-eligible.
    pub fn new(
        arm: ShadowArm,
        promotion_eligible: bool,
        n: u32,
        result_ref: ShadowResultRef,
        execution_model_version: ExecutionModelVersion,
        cost_model_version: CostModelVersion,
    ) -> Result<ShadowSummary, TrialError> {
        if n == 0 {
            return Err(TrialError::invalid(
                "shadow_summary.n",
                "an arm that simulated no order produced no result",
            ));
        }
        if matches!(arm, ShadowArm::Ideal) && promotion_eligible {
            return Err(TrialError::invalid(
                "shadow_summary.promotion_eligible",
                "the IDEAL arm is never promotion evidence (IMP-80 §9)",
            ));
        }
        Ok(ShadowSummary {
            arm,
            promotion_eligible,
            n,
            result_ref,
            execution_model_version,
            cost_model_version,
        })
    }

    /// Which arm produced it.
    pub const fn arm(&self) -> ShadowArm {
        self.arm
    }

    /// Whether it may be read as promotion evidence.
    pub const fn promotion_eligible(&self) -> bool {
        self.promotion_eligible
    }

    /// Simulated orders behind the result.
    pub const fn n(&self) -> u32 {
        self.n
    }

    /// Where the full result is recorded.
    pub const fn result_ref(&self) -> &ShadowResultRef {
        &self.result_ref
    }

    /// Frozen execution model behind this arm.
    pub const fn execution_model_version(&self) -> &ExecutionModelVersion {
        &self.execution_model_version
    }

    /// Frozen cost model behind this arm.
    pub const fn cost_model_version(&self) -> &CostModelVersion {
        &self.cost_model_version
    }
}

// ── untouched result ─────────────────────────────────────────────────────────

/// Untrusted on-the-wire shape of [`UntouchedResult`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UntouchedResultWire {
    /// The `FINAL_UNTOUCHED` interval that was opened.
    pub holdout_id: String,
    /// The four watched axes being promoted.
    pub versions: VersionTupleWire,
    /// The `result_ref` of the opening that produced the result.
    pub result_ref: String,
}

/// §16's `untouched_result`: which holdout was opened, against which axes, and
/// where the result it produced is recorded.
///
/// Constructing one proves nothing on its own — the proof is
/// [`PromotionEvidence::new`] putting it to
/// [`crate::holdout::HoldoutLedger::promotion_evidence`], which is what refuses
/// a holdout that was never opened, one whose axes have moved since, or one
/// opened more times than its tightest declared budget allowed.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct UntouchedResult {
    holdout_id: HoldoutId,
    versions: VersionTuple,
    result_ref: UntouchedResultRef,
}

impl TryFrom<UntouchedResultWire> for UntouchedResult {
    type Error = TrialError;

    fn try_from(wire: UntouchedResultWire) -> Result<Self, Self::Error> {
        Ok(UntouchedResult::new(
            HoldoutId::new(non_blank(
                "promotion_evidence.untouched_result.holdout_id",
                wire.holdout_id,
            )?)?,
            VersionTuple::try_from(wire.versions)?,
            UntouchedResultRef::new(wire.result_ref)?,
        ))
    }
}

impl UntouchedResult {
    /// Assembles the three already-validated parts.
    pub const fn new(
        holdout_id: HoldoutId,
        versions: VersionTuple,
        result_ref: UntouchedResultRef,
    ) -> UntouchedResult {
        UntouchedResult {
            holdout_id,
            versions,
            result_ref,
        }
    }

    /// The holdout that was opened.
    pub const fn holdout_id(&self) -> &HoldoutId {
        &self.holdout_id
    }

    /// The four watched axes being promoted.
    pub const fn versions(&self) -> &VersionTuple {
        &self.versions
    }

    /// The `result_ref` of the opening that produced the result.
    pub const fn result_ref(&self) -> &UntouchedResultRef {
        &self.result_ref
    }
}

// ── fill-model calibration and data coverage ─────────────────────────────────

/// Untrusted on-the-wire shape of [`FillModelCalibration`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FillModelCalibrationWire {
    /// Which fill-model version was calibrated.
    pub execution_model_version: String,
    /// Which cost-model version the calibration used.
    pub cost_model_version: String,
    /// Where the calibration record lives.
    pub calibration_ref: String,
}

/// §16's `fill_model_calibration`: which fill/cost models, and where their
/// calibration record is (`IN-0017` version binding).
///
/// §16 fixes no inner schema, and `IMP-80` §8 owns the
/// calibration itself; carrying a reference keeps the one copy of those numbers
/// in the crate that can recompute them.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct FillModelCalibration {
    execution_model_version: ExecutionModelVersion,
    cost_model_version: CostModelVersion,
    calibration_ref: CalibrationRef,
}

impl TryFrom<FillModelCalibrationWire> for FillModelCalibration {
    type Error = TrialError;

    fn try_from(wire: FillModelCalibrationWire) -> Result<Self, Self::Error> {
        Ok(FillModelCalibration::new(
            ExecutionModelVersion::new(non_blank(
                "promotion_evidence.fill_model_calibration.execution_model_version",
                wire.execution_model_version,
            )?)?,
            CostModelVersion::new(wire.cost_model_version)?,
            CalibrationRef::new(wire.calibration_ref)?,
        ))
    }
}

impl FillModelCalibration {
    /// Assembles the already-validated model pins and calibration reference.
    pub const fn new(
        execution_model_version: ExecutionModelVersion,
        cost_model_version: CostModelVersion,
        calibration_ref: CalibrationRef,
    ) -> FillModelCalibration {
        FillModelCalibration {
            execution_model_version,
            cost_model_version,
            calibration_ref,
        }
    }

    /// Which fill-model version was calibrated.
    pub const fn execution_model_version(&self) -> &ExecutionModelVersion {
        &self.execution_model_version
    }

    /// Which cost-model version the calibration used.
    pub const fn cost_model_version(&self) -> &CostModelVersion {
        &self.cost_model_version
    }

    /// Where the calibration record lives.
    pub const fn calibration_ref(&self) -> &CalibrationRef {
        &self.calibration_ref
    }
}

/// Untrusted on-the-wire shape of [`DataCoverage`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DataCoverageWire {
    /// The window the evidence covers.
    pub window: TimeRangeWire,
    /// How much of it carried usable data, in parts per million.
    pub covered_ppm: u32,
    /// Dataset generations, in the trial's declared order.
    pub data_generations: Vec<String>,
    /// Feature definition used over this window.
    pub feature_revision: String,
}

/// §16's `data_coverage`: over which window, and how much of it was actually
/// covered, bound to the data generations and feature revision (`IN-0017`).
///
/// The ratio is integer parts per million rather than `f64`, following
/// [`crate::pressure`]: coverage is compared against thresholds, and a ratio
/// stored as a float is a ratio that can arrive as NaN. `covered_ppm == 0` is
/// refused — a window with no data in it is not coverage evidence.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct DataCoverage {
    window: TimeRange,
    covered_ppm: u32,
    data_generations: Vec<DatasetGenerationId>,
    feature_revision: FeatureRevision,
}

impl TryFrom<DataCoverageWire> for DataCoverage {
    type Error = TrialError;

    fn try_from(wire: DataCoverageWire) -> Result<Self, Self::Error> {
        DataCoverage::new(
            TimeRange::try_from(wire.window)?,
            wire.covered_ppm,
            wire.data_generations
                .into_iter()
                .map(DatasetGenerationId::new)
                .collect::<Result<Vec<_>, _>>()?,
            FeatureRevision::new(wire.feature_revision)?,
        )
    }
}

impl DataCoverage {
    /// Rejects a coverage of zero or one above 100 %.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] when `covered_ppm` is `0` or above [`PPM`],
    /// or no dataset generation is named. Generation order is preserved, as in
    /// [`crate::trial::TrialSpec`] and its execution hash; no sorting/deduplication.
    pub fn new(
        window: TimeRange,
        covered_ppm: u32,
        data_generations: Vec<DatasetGenerationId>,
        feature_revision: FeatureRevision,
    ) -> Result<DataCoverage, TrialError> {
        if covered_ppm == 0 {
            return Err(TrialError::invalid(
                "promotion_evidence.data_coverage.covered_ppm",
                "a window with no usable data in it is not coverage evidence",
            ));
        }
        if covered_ppm > PPM {
            return Err(TrialError::invalid(
                "promotion_evidence.data_coverage.covered_ppm",
                "must not exceed 1_000_000 parts per million",
            ));
        }
        if data_generations.is_empty() {
            return Err(TrialError::invalid(
                "promotion_evidence.data_coverage.data_generations",
                "must name at least one dataset generation",
            ));
        }
        Ok(DataCoverage {
            window,
            covered_ppm,
            data_generations,
            feature_revision,
        })
    }

    /// The window the evidence covers.
    pub const fn window(&self) -> TimeRange {
        self.window
    }

    /// How much of it carried usable data, in parts per million.
    pub const fn covered_ppm(&self) -> u32 {
        self.covered_ppm
    }

    /// Dataset generations, in the trial's declared order.
    pub fn data_generations(&self) -> &[DatasetGenerationId] {
        &self.data_generations
    }

    /// Feature definition used over this window.
    pub const fn feature_revision(&self) -> &FeatureRevision {
        &self.feature_revision
    }
}

// ── risk metrics ─────────────────────────────────────────────────────────────

/// Untrusted on-the-wire shape of [`RiskMetrics`].
#[derive(Copy, Clone, Debug, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RiskMetricsWire {
    /// Net R over the cohort, costs deducted.
    pub net_r: f64,
    /// Realised maximum drawdown as a multiple of the planned one.
    pub mdd_k: f64,
    /// Largest share of risk in one bucket, in `[0, 1]`.
    pub concentration: f64,
    /// Sharpe ratio, in the normalisation §11's Tier 2 gate means.
    pub sharpe: f64,
}

/// §16's `risk_metrics` and the four axes `STRATEGY.md` §11's Tier gates read
/// (`net ≥ 0`, `MDD k`, `편중`, `Sharpe`).
///
/// **`SPEC_CONFLICT` — which Sharpe.** §11 writes `Sharpe ≥ 0.4` without stating
/// a normalisation, and a per-trade Sharpe and an annualised one differ by
/// √(trades per year). Chosen: the gate reads the caller-supplied
/// [`RiskMetrics::sharpe`], so the normalisation is declared by whoever computed
/// it. Rejected: substituting [`UncertaintyReport::sharpe`], the per-trade ratio
/// the Deflated Sharpe expression uses — that would silently fix a
/// normalisation §11 never chose, and make the same cohort pass or fail
/// depending on a decision nobody wrote down.
#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize)]
pub struct RiskMetrics {
    net_r: f64,
    mdd_k: f64,
    concentration: f64,
    sharpe: f64,
}

impl TryFrom<RiskMetricsWire> for RiskMetrics {
    type Error = TrialError;

    fn try_from(wire: RiskMetricsWire) -> Result<Self, Self::Error> {
        RiskMetrics::new(wire.net_r, wire.mdd_k, wire.concentration, wire.sharpe)
    }
}

impl RiskMetrics {
    /// Rejects a non-finite axis, a negative drawdown multiple, or a
    /// concentration outside `[0, 1]`.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] naming the axis that failed.
    pub fn new(
        net_r: f64,
        mdd_k: f64,
        concentration: f64,
        sharpe: f64,
    ) -> Result<RiskMetrics, TrialError> {
        for (field, value) in [
            ("risk_metrics.net_r", net_r),
            ("risk_metrics.mdd_k", mdd_k),
            ("risk_metrics.concentration", concentration),
            ("risk_metrics.sharpe", sharpe),
        ] {
            if !value.is_finite() {
                return Err(TrialError::invalid(field, "must be finite"));
            }
        }
        if mdd_k < 0.0 {
            return Err(TrialError::invalid(
                "risk_metrics.mdd_k",
                "a drawdown multiple is not negative",
            ));
        }
        if !(0.0..=1.0).contains(&concentration) {
            return Err(TrialError::invalid(
                "risk_metrics.concentration",
                "must be a ratio in [0, 1]",
            ));
        }
        Ok(RiskMetrics {
            net_r,
            mdd_k,
            concentration,
            sharpe,
        })
    }

    /// Net R over the cohort, costs deducted.
    pub const fn net_r(self) -> f64 {
        self.net_r
    }

    /// Realised maximum drawdown as a multiple of the planned one.
    pub const fn mdd_k(self) -> f64 {
        self.mdd_k
    }

    /// Largest share of risk in one bucket.
    pub const fn concentration(self) -> f64 {
        self.concentration
    }

    /// Sharpe ratio, in the normalisation the caller declared.
    pub const fn sharpe(self) -> f64 {
        self.sharpe
    }
}

// ── promotion evidence ───────────────────────────────────────────────────────

/// The eleven §16 slots, already typed, before they are checked against the
/// registry and the ledger.
///
/// A struct rather than an eleven-argument constructor, for the reason
/// [`crate::availability::RowAvailabilityDraft`] gives — and because §16 is a
/// named list, so the code should read as that list.
#[derive(Clone, Debug, PartialEq)]
pub struct PromotionEvidenceParts {
    /// §16 `package`.
    pub package: PackagePin,
    /// §16 `trial_lineage` — the registered rows this package descends from.
    pub trial_lineage: Vec<TrialSpecHash>,
    /// §16 `failed_siblings` — the variants that died on the way.
    pub failed_siblings: Vec<TrialSpecHash>,
    /// §16 `untouched_result`.
    pub untouched_result: UntouchedResult,
    /// §16 `realistic_shadow_result`.
    pub realistic_shadow_result: ShadowSummary,
    /// §16 `stressed_shadow_result`.
    pub stressed_shadow_result: ShadowSummary,
    /// §16 `fill_model_calibration`.
    pub fill_model_calibration: FillModelCalibration,
    /// §16 `data_coverage`.
    pub data_coverage: DataCoverage,
    /// §16 `effective_n`.
    pub effective_n: UncertaintyReport,
    /// §16 `risk_metrics`.
    pub risk_metrics: RiskMetrics,
    /// §16 `release_bundle_id`.
    pub release_bundle_id: ReleaseBundleId,
}

/// Untrusted on-the-wire shape of [`PromotionEvidence`].
///
/// Deserialising reaches [`PromotionEvidenceParts`], never
/// [`PromotionEvidence`]: the bundle's validity is relative to a
/// [`TrialRegistry`] and a [`HoldoutLedger`], and neither can be reconstructed
/// from the document. A reader therefore has to re-prove the bundle against the
/// ledgers it holds, which is the honest outcome — a promotion that could be
/// restored from bytes alone would be a promotion nobody re-checked.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PromotionEvidenceWire {
    /// §16 `package`.
    pub package: PackagePinWire,
    /// §16 `trial_lineage`.
    pub trial_lineage: Vec<String>,
    /// §16 `failed_siblings`.
    pub failed_siblings: Vec<String>,
    /// §16 `untouched_result`.
    pub untouched_result: UntouchedResultWire,
    /// §16 `realistic_shadow_result`.
    pub realistic_shadow_result: ShadowSummaryWire,
    /// §16 `stressed_shadow_result`.
    pub stressed_shadow_result: ShadowSummaryWire,
    /// §16 `fill_model_calibration`.
    pub fill_model_calibration: FillModelCalibrationWire,
    /// §16 `data_coverage`.
    pub data_coverage: DataCoverageWire,
    /// §16 `effective_n`.
    pub effective_n: UncertaintyReportWire,
    /// §16 `risk_metrics`.
    pub risk_metrics: RiskMetricsWire,
    /// §16 `release_bundle_id`.
    pub release_bundle_id: String,
}

impl TryFrom<PromotionEvidenceWire> for PromotionEvidenceParts {
    type Error = TrialError;

    /// # Errors
    ///
    /// Whatever any of the eleven slots refuses.
    fn try_from(wire: PromotionEvidenceWire) -> Result<Self, Self::Error> {
        let mut trial_lineage = Vec::with_capacity(wire.trial_lineage.len());
        for hash in wire.trial_lineage {
            trial_lineage.push(TrialSpecHash::parse(hash)?);
        }
        let mut failed_siblings = Vec::with_capacity(wire.failed_siblings.len());
        for hash in wire.failed_siblings {
            failed_siblings.push(TrialSpecHash::parse(hash)?);
        }
        Ok(PromotionEvidenceParts {
            package: PackagePin::try_from(wire.package)?,
            trial_lineage,
            failed_siblings,
            untouched_result: UntouchedResult::try_from(wire.untouched_result)?,
            realistic_shadow_result: ShadowSummary::try_from(wire.realistic_shadow_result)?,
            stressed_shadow_result: ShadowSummary::try_from(wire.stressed_shadow_result)?,
            fill_model_calibration: FillModelCalibration::try_from(wire.fill_model_calibration)?,
            data_coverage: DataCoverage::try_from(wire.data_coverage)?,
            effective_n: UncertaintyReport::try_from(wire.effective_n)?,
            risk_metrics: RiskMetrics::try_from(wire.risk_metrics)?,
            release_bundle_id: ReleaseBundleId::new(wire.release_bundle_id)?,
        })
    }
}

/// `IMP-70` §16's promotion evidence bundle — all eleven fields, proved against
/// the trial registry and the holdout ledger.
///
/// Fields are private and [`PromotionEvidence::new`] is the only construction
/// path, so a bundle in hand is a bundle that passed every §16 check. What is
/// checked, in this order:
///
/// 1. `trial_lineage` is non-empty and free of duplicates.
/// 2. Every lineage hash is re-read from the registry and bound to the bundle
///    (`IN-0017`). Rows are checked in declared order, each in this fixed axis
///    order: `package_id`, `package_hash`, `package_version`, `data_generations`,
///    `feature_revision`, `data_window`, `execution_model_version`,
///    `cost_model_version`, `holdout_id` (only when the row opened a holdout —
///    a row that opened none contradicts nothing), then the untouched result's
///    version tuple against the row (`untouched.strategy_version` = package
///    version, `untouched.feature_revision`, `untouched.pm_policy_version`,
///    `untouched.cost_model_version`). Each model axis checks
///    calibration, realistic shadow, then stressed shadow. The first
///    contradiction wins.
///    Every failed sibling is then re-read and checked for the same package id.
///    Its other axes may differ: `STRATEGY.md` §11 says "한 축만 바꾸는 surgical
///    ablation 을 지원하고 실패 실험도 prereg·결과·사유와 함께 보존". Requiring the
///    winner's full execution identity would exclude those failed experiments.
/// 3. `failed_siblings` and `trial_lineage` are disjoint. A row counted as both
///    the ancestry and the multiplicity is counted twice by the overfitting gate
///    and once by nobody.
/// 4. `untouched_result` passes
///    [`crate::holdout::HoldoutLedger::promotion_evidence`] for the axes it
///    names, **and** the `result_ref` it cites is one the ledger actually
///    recorded.
/// 5. The two shadow slots carry the arms they are named for
///    ([`ShadowArm::Realistic`], [`ShadowArm::Stressed`]) and both are
///    promotion-eligible. `IMP-70` 금지 rules out calling a shadow period OOS;
///    `IMP-80` §9 rules out the ideal arm. Together that leaves exactly these
///    two.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct PromotionEvidence {
    package: PackagePin,
    trial_lineage: Vec<TrialSpecHash>,
    failed_siblings: Vec<TrialSpecHash>,
    untouched_result: UntouchedResult,
    realistic_shadow_result: ShadowSummary,
    stressed_shadow_result: ShadowSummary,
    fill_model_calibration: FillModelCalibration,
    data_coverage: DataCoverage,
    effective_n: UncertaintyReport,
    risk_metrics: RiskMetrics,
    release_bundle_id: ReleaseBundleId,
}

impl PromotionEvidence {
    /// Proves the eleven §16 slots against the registry and the ledger.
    ///
    /// Parts are consumed without normalisation. The bundle is built only
    /// after every check passes; on either outcome the registry and ledger
    /// remain unchanged. No partial evidence escapes an error.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] for an empty or duplicated lineage, a shadow
    /// slot carrying the wrong or an ineligible arm, or an `untouched_result`
    /// whose `result_ref` no recorded opening produced;
    /// [`TrialError::UnregisteredTrial`] for a lineage row or failed sibling the
    /// registry does not hold; [`TrialError::LineageMismatch`] for the first
    /// frozen-axis contradiction; [`TrialError::LineageOverlap`] when the two lists
    /// share a row; and whatever
    /// [`crate::holdout::HoldoutLedger::promotion_evidence`] refuses
    /// ([`TrialError::HoldoutUntouched`], [`TrialError::HoldoutBurned`],
    /// [`TrialError::HoldoutExhausted`]).
    pub fn new(
        parts: PromotionEvidenceParts,
        registry: &TrialRegistry,
        ledger: &HoldoutLedger,
    ) -> Result<PromotionEvidence, TrialError> {
        if parts.trial_lineage.is_empty() {
            return Err(TrialError::invalid(
                "promotion_evidence.trial_lineage",
                "a promotion descends from at least one registered trial",
            ));
        }
        let lineage: BTreeSet<&TrialSpecHash> = parts.trial_lineage.iter().collect();
        if lineage.len() != parts.trial_lineage.len() {
            return Err(TrialError::invalid(
                "promotion_evidence.trial_lineage",
                "must not list the same trial twice",
            ));
        }
        let siblings: BTreeSet<&TrialSpecHash> = parts.failed_siblings.iter().collect();
        if siblings.len() != parts.failed_siblings.len() {
            return Err(TrialError::invalid(
                "promotion_evidence.failed_siblings",
                "must not list the same trial twice",
            ));
        }

        for hash in &parts.trial_lineage {
            let spec = registry
                .get(hash)
                .ok_or_else(|| TrialError::UnregisteredTrial {
                    field: "promotion_evidence.trial_lineage",
                    hash: hash.as_str().to_string(),
                })?;
            for (axis, lineage, bundle) in [
                (
                    "package_id",
                    spec.strategy_package().strategy_package_id(),
                    parts.package.strategy_package_id(),
                ),
                (
                    "package_hash",
                    spec.strategy_package().package_hash(),
                    parts.package.package_hash(),
                ),
                (
                    "package_version",
                    spec.strategy_package().package_version(),
                    parts.package.package_version(),
                ),
            ] {
                check_lineage_axis(hash, axis, lineage, bundle)?;
            }
            check_lineage_axis(
                hash,
                "data_generations",
                spec.data_generations(),
                parts.data_coverage.data_generations(),
            )?;
            check_lineage_axis(
                hash,
                "feature_revision",
                spec.feature_revision(),
                parts.data_coverage.feature_revision(),
            )?;
            check_lineage_axis(
                hash,
                "data_window",
                &spec.data_window(),
                &parts.data_coverage.window(),
            )?;
            for version in [
                parts.fill_model_calibration.execution_model_version(),
                parts.realistic_shadow_result.execution_model_version(),
                parts.stressed_shadow_result.execution_model_version(),
            ] {
                check_lineage_axis(
                    hash,
                    "execution_model_version",
                    spec.execution_model_version(),
                    version,
                )?;
            }
            for version in [
                parts.fill_model_calibration.cost_model_version(),
                parts.realistic_shadow_result.cost_model_version(),
                parts.stressed_shadow_result.cost_model_version(),
            ] {
                check_lineage_axis(
                    hash,
                    "cost_model_version",
                    spec.cost_model_version(),
                    version,
                )?;
            }
            // A lineage row that opened a holdout must have opened *this* one;
            // a row that opened none (DEV/VALIDATION work) is legitimate
            // lineage and names no holdout to contradict (lead integration of
            // the Astra draft, which refused `None`).
            if let Some(opened) = spec.holdout_id() {
                check_lineage_axis(
                    hash,
                    "holdout_id",
                    opened,
                    parts.untouched_result.holdout_id(),
                )?;
            }
        }
        for hash in &parts.failed_siblings {
            let spec = registry
                .get(hash)
                .ok_or_else(|| TrialError::UnregisteredTrial {
                    field: "promotion_evidence.failed_siblings",
                    hash: hash.as_str().to_string(),
                })?;
            check_lineage_axis(
                hash,
                "package_id",
                spec.strategy_package().strategy_package_id(),
                parts.package.strategy_package_id(),
            )?;
        }

        let shared: Vec<String> = lineage
            .intersection(&siblings)
            .map(|hash| hash.as_str().to_string())
            .collect();
        if !shared.is_empty() {
            return Err(TrialError::LineageOverlap { hashes: shared });
        }

        let untouched = &parts.untouched_result;
        ledger.promotion_evidence(untouched.holdout_id(), untouched.versions())?;
        let cited = ledger
            .accesses(untouched.holdout_id())
            .iter()
            .any(|access| access.result_ref().as_str() == untouched.result_ref().as_str());
        if !cited {
            return Err(TrialError::invalid(
                "promotion_evidence.untouched_result.result_ref",
                "no recorded opening of this holdout produced it",
            ));
        }
        // After the ledger has vouched for the opening (a burned or exhausted
        // holdout reports as such first), the tuple it was opened under must be
        // the promoted trial's own axes.
        for hash in &parts.trial_lineage {
            let spec = registry
                .get(hash)
                .ok_or_else(|| TrialError::UnregisteredTrial {
                    field: "promotion_evidence.trial_lineage",
                    hash: hash.as_str().to_string(),
                })?;
            // The untouched result was produced under a version tuple; that
            // tuple must be the promoted trial's own axes, or a legitimate
            // opening under another strategy/feature/PM/cost version could be
            // spliced in as this candidate's untouched evidence
            // (GPT-AUTO-CHECK-8c-0014 P0, `STRATEGY.md` §11 "holdout 을 본 뒤
            // 전략·피처·PM·비용모델이 바뀌면 그 holdout 은 더 이상 untouched 가 아니다").
            let tuple = parts.untouched_result.versions();
            check_lineage_axis(
                hash,
                "untouched.strategy_version",
                spec.strategy_package().package_version(),
                tuple.strategy_version().as_str(),
            )?;
            check_lineage_axis(
                hash,
                "untouched.feature_revision",
                spec.feature_revision(),
                tuple.feature_revision(),
            )?;
            check_lineage_axis(
                hash,
                "untouched.pm_policy_version",
                spec.pm_policy_version(),
                tuple.pm_policy_version(),
            )?;
            check_lineage_axis(
                hash,
                "untouched.cost_model_version",
                spec.cost_model_version(),
                tuple.cost_model_version(),
            )?;
        }

        for (field, summary, expected) in [
            (
                "promotion_evidence.realistic_shadow_result",
                &parts.realistic_shadow_result,
                ShadowArm::Realistic,
            ),
            (
                "promotion_evidence.stressed_shadow_result",
                &parts.stressed_shadow_result,
                ShadowArm::Stressed,
            ),
        ] {
            if summary.arm() != expected {
                return Err(TrialError::invalid(
                    field,
                    &format!(
                        "must carry the {} arm, not {}",
                        expected.code(),
                        summary.arm().code()
                    ),
                ));
            }
            if !summary.promotion_eligible() {
                return Err(TrialError::invalid(
                    field,
                    "the arm declares itself ineligible as promotion evidence",
                ));
            }
        }

        Ok(PromotionEvidence {
            package: parts.package,
            trial_lineage: parts.trial_lineage,
            failed_siblings: parts.failed_siblings,
            untouched_result: parts.untouched_result,
            realistic_shadow_result: parts.realistic_shadow_result,
            stressed_shadow_result: parts.stressed_shadow_result,
            fill_model_calibration: parts.fill_model_calibration,
            data_coverage: parts.data_coverage,
            effective_n: parts.effective_n,
            risk_metrics: parts.risk_metrics,
            release_bundle_id: parts.release_bundle_id,
        })
    }

    /// §16 `package`: what is being promoted.
    pub const fn package(&self) -> &PackagePin {
        &self.package
    }

    /// §16 `trial_lineage`, in the order it was declared.
    pub fn trial_lineage(&self) -> &[TrialSpecHash] {
        &self.trial_lineage
    }

    /// §16 `failed_siblings`, in the order they were declared.
    pub fn failed_siblings(&self) -> &[TrialSpecHash] {
        &self.failed_siblings
    }

    /// §16 `untouched_result`.
    pub const fn untouched_result(&self) -> &UntouchedResult {
        &self.untouched_result
    }

    /// §16 `realistic_shadow_result`.
    pub const fn realistic_shadow_result(&self) -> &ShadowSummary {
        &self.realistic_shadow_result
    }

    /// §16 `stressed_shadow_result`.
    pub const fn stressed_shadow_result(&self) -> &ShadowSummary {
        &self.stressed_shadow_result
    }

    /// §16 `fill_model_calibration`.
    pub const fn fill_model_calibration(&self) -> &FillModelCalibration {
        &self.fill_model_calibration
    }

    /// §16 `data_coverage`.
    pub const fn data_coverage(&self) -> &DataCoverage {
        &self.data_coverage
    }

    /// §16 `effective_n`.
    ///
    /// The whole [`UncertaintyReport`], not the one number: `IMP-70` §14 says
    /// the effective sample size is read *together with* the concentration and
    /// dispersion axes, so a bundle carrying the number alone would satisfy §16
    /// by breaking §14.
    pub const fn effective_n(&self) -> UncertaintyReport {
        self.effective_n
    }

    /// §16 `risk_metrics`.
    pub const fn risk_metrics(&self) -> RiskMetrics {
        self.risk_metrics
    }

    /// §16 `release_bundle_id`.
    pub const fn release_bundle_id(&self) -> &ReleaseBundleId {
        &self.release_bundle_id
    }
}

/// Compares typed values before formatting diagnostics; no lossy string equality.
fn check_lineage_axis<T: PartialEq + core::fmt::Debug + ?Sized>(
    hash: &TrialSpecHash,
    axis: &'static str,
    lineage: &T,
    bundle: &T,
) -> Result<(), TrialError> {
    if lineage != bundle {
        return Err(TrialError::LineageMismatch {
            hash: hash.as_str().to_string(),
            axis,
            lineage: format!("{lineage:?}"),
            bundle: format!("{bundle:?}"),
        });
    }
    Ok(())
}

// ── gates ────────────────────────────────────────────────────────────────────

/// One threshold a promotion gate checks (`STRATEGY.md` §11).
///
/// Reported per axis rather than as a single verdict: a cohort two trades short
/// and a cohort whose PBO says the result is search call for entirely different
/// work, and a boolean cannot tell them apart.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
pub enum GateAxis {
    /// Closed trades in the cohort.
    #[serde(rename = "N_CLOSED")]
    ClosedTrades,
    /// Disjoint cohorts the result reproduces across.
    #[serde(rename = "DISJOINT_COHORTS")]
    DisjointCohorts,
    /// `IMP-70` §14 top trade share.
    #[serde(rename = "TOP_TRADE_SHARE")]
    TopTradeShare,
    /// Net R, costs deducted.
    #[serde(rename = "NET_R")]
    NetR,
    /// Maximum drawdown multiple.
    #[serde(rename = "MDD_K")]
    MaxDrawdownK,
    /// Risk concentration.
    #[serde(rename = "CONCENTRATION")]
    Concentration,
    /// Lower bound of the 95 % confidence interval on mean R.
    #[serde(rename = "CI_LOWER")]
    ConfidenceLowerBound,
    /// Sharpe ratio.
    #[serde(rename = "SHARPE")]
    Sharpe,
    /// Deflated Sharpe Ratio.
    #[serde(rename = "DSR")]
    Dsr,
    /// Probability of back-test overfitting.
    #[serde(rename = "PBO")]
    Pbo,
    /// MinBTL bound on independent configurations.
    #[serde(rename = "MIN_BTL")]
    IndependentConfigs,
}

impl GateAxis {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            GateAxis::ClosedTrades => "N_CLOSED",
            GateAxis::DisjointCohorts => "DISJOINT_COHORTS",
            GateAxis::TopTradeShare => "TOP_TRADE_SHARE",
            GateAxis::NetR => "NET_R",
            GateAxis::MaxDrawdownK => "MDD_K",
            GateAxis::Concentration => "CONCENTRATION",
            GateAxis::ConfidenceLowerBound => "CI_LOWER",
            GateAxis::Sharpe => "SHARPE",
            GateAxis::Dsr => "DSR",
            GateAxis::Pbo => "PBO",
            GateAxis::IndependentConfigs => "MIN_BTL",
        }
    }
}

impl core::fmt::Display for GateAxis {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// What a gate decided.
///
/// [`TierVerdict::Fail`] always names every axis that failed, in the gate's own
/// declaration order, and is never empty.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum TierVerdict {
    /// Every axis of this gate is satisfied.
    Pass,
    /// At least one is not.
    Fail {
        /// The axes that failed, in gate order — never empty.
        failed: Vec<GateAxis>,
    },
}

impl TierVerdict {
    /// Builds a verdict from the axes that failed.
    fn from_failures(failed: Vec<GateAxis>) -> TierVerdict {
        if failed.is_empty() {
            TierVerdict::Pass
        } else {
            TierVerdict::Fail { failed }
        }
    }

    /// Whether every axis passed.
    pub const fn is_pass(&self) -> bool {
        matches!(self, TierVerdict::Pass)
    }

    /// The axes that failed; empty on [`TierVerdict::Pass`].
    pub fn failed(&self) -> &[GateAxis] {
        match self {
            TierVerdict::Pass => &[],
            TierVerdict::Fail { failed } => failed,
        }
    }

    /// The contract strings of [`TierVerdict::failed`], in the same order.
    pub fn codes(&self) -> Vec<&'static str> {
        self.failed().iter().map(|axis| axis.code()).collect()
    }
}

/// `STRATEGY.md` §11's 승격 Tier gates.
///
/// **`SPEC_CONFLICT` — does Tier 2 subsume Tier 1?** §11 lists Tier 1 as
/// *Phase 1 졸업* and Tier 2 as *실자본*, each with its own axes, and states no
/// containment. Chosen: each variant evaluates exactly the axes §11 writes for
/// it, so a caller promoting to 실자본 runs both and reads both verdicts.
/// Rejected: making Tier 2 include Tier 1's axes, which would invent a
/// containment rule and hide which document a refusal came from.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize)]
pub enum TierGate {
    /// Tier 1 — `n ≥ 30`, `net ≥ 0`, `MDD k ≤ 1.5`, `편중 ≤ 50%`.
    Tier1,
    /// Tier 2 — `CI 하한 > 0`, `Sharpe ≥ 0.4`, `MDD k ≤ 1.2`, `편중 ≤ 40%`,
    /// `DSR 0.95`, `PBO 0.20`.
    Tier2,
}

impl TierGate {
    /// Evaluates every axis of this tier and reports all the failures.
    ///
    /// Boundaries follow §11's own operators: the `≥`/`≤` axes pass on equality,
    /// and the one axis §11 writes as a strict inequality — Tier 2's `CI 하한 >
    /// 0` — fails on it.
    pub fn evaluate(self, report: &UncertaintyReport, risk: &RiskMetrics) -> TierVerdict {
        let mut failed = Vec::new();
        match self {
            TierGate::Tier1 => {
                if report.raw_n() < TIER1_MIN_CLOSED {
                    failed.push(GateAxis::ClosedTrades);
                }
                if risk.net_r() < TIER1_MIN_NET_R {
                    failed.push(GateAxis::NetR);
                }
                if risk.mdd_k() > TIER1_MAX_MDD_K {
                    failed.push(GateAxis::MaxDrawdownK);
                }
                if risk.concentration() > TIER1_MAX_CONCENTRATION {
                    failed.push(GateAxis::Concentration);
                }
            }
            TierGate::Tier2 => {
                if report.ci_low() <= 0.0 {
                    failed.push(GateAxis::ConfidenceLowerBound);
                }
                if risk.sharpe() < TIER2_MIN_SHARPE {
                    failed.push(GateAxis::Sharpe);
                }
                if risk.mdd_k() > TIER2_MAX_MDD_K {
                    failed.push(GateAxis::MaxDrawdownK);
                }
                if risk.concentration() > TIER2_MAX_CONCENTRATION {
                    failed.push(GateAxis::Concentration);
                }
                if report.dsr() < TIER2_MIN_DSR {
                    failed.push(GateAxis::Dsr);
                }
                if report.pbo() > TIER2_MAX_PBO {
                    failed.push(GateAxis::Pbo);
                }
            }
        }
        TierVerdict::from_failures(failed)
    }
}

/// `STRATEGY.md` §11's 승격 관문: `n_closed ≥ 50 ∧ disjoint cohort ≥ 2 ∧ top
/// trade share < 30%`.
///
/// A separate gate from [`TierGate`] because §11 states it separately: it is the
/// cohort-level condition every promotion meets, and the Tier ladder is what a
/// cohort that has met it climbs. `disjoint_cohorts` is a count the cohort
/// builder supplies — two disjoint cohorts are a fact about how the trades were
/// partitioned, not something the trades themselves state.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize)]
pub struct CohortGate {
    disjoint_cohorts: u32,
}

impl CohortGate {
    /// Declares how many disjoint cohorts the result reproduces across.
    pub const fn new(disjoint_cohorts: u32) -> CohortGate {
        CohortGate { disjoint_cohorts }
    }

    /// How many disjoint cohorts were declared.
    pub const fn disjoint_cohorts(self) -> u32 {
        self.disjoint_cohorts
    }

    /// Evaluates the three §11 conditions and reports all the failures.
    ///
    /// `top trade share < 30%` is strict, as §11 writes it: a cohort whose
    /// largest trade is exactly 30 % of the total absolute R fails.
    pub fn evaluate(self, report: &UncertaintyReport) -> TierVerdict {
        let mut failed = Vec::new();
        if report.raw_n() < COHORT_MIN_CLOSED {
            failed.push(GateAxis::ClosedTrades);
        }
        if self.disjoint_cohorts < COHORT_MIN_DISJOINT {
            failed.push(GateAxis::DisjointCohorts);
        }
        if report.top_trade_share() >= COHORT_MAX_TOP_TRADE_SHARE {
            failed.push(GateAxis::TopTradeShare);
        }
        TierVerdict::from_failures(failed)
    }
}

/// `STRATEGY.md` §11's MinBTL bound: *5년 데이터 → 독립 구성 ≤ 45개, 2년 → ≤ 7개*.
///
/// **`SPEC_CONFLICT` — the two points and nothing between them.** §11 gives
/// exactly two data lengths and two bounds. Chosen: [`MinBtl::new`] accepts only
/// those two, and refuses every other length. Rejected: interpolating — the
/// relation is not linear in years (MinBTL grows with the observation count and
/// the return distribution), so a fitted curve through two points would be a
/// threshold this project invented while citing a paper it did not follow.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize)]
pub struct MinBtl {
    years: u32,
    max_configs: u32,
}

impl MinBtl {
    /// Accepts the two data lengths §11 states.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] for any other number of years.
    pub fn new(years: u32) -> Result<MinBtl, TrialError> {
        let max_configs = match years {
            5 => MINBTL_FIVE_YEAR_MAX_CONFIGS,
            2 => MINBTL_TWO_YEAR_MAX_CONFIGS,
            _ => {
                return Err(TrialError::invalid(
                    "min_btl.years",
                    "STRATEGY.md §11 states a bound for 2 and 5 years only",
                ));
            }
        };
        Ok(MinBtl { years, max_configs })
    }

    /// The declared data length in years.
    pub const fn years(self) -> u32 {
        self.years
    }

    /// The bound on independent configurations at that data length.
    pub const fn max_independent_configs(self) -> u32 {
        self.max_configs
    }

    /// Whether the family that produced this candidate is within the bound.
    ///
    /// `distinct_trials` is [`TrialRegistry::distinct_trials`] — the execution
    /// identity count, so re-running one specification does not consume the
    /// budget (`IMP-70` §1).
    pub fn evaluate(self, distinct_trials: usize) -> TierVerdict {
        let over = distinct_trials > self.max_configs as usize;
        TierVerdict::from_failures(if over {
            vec![GateAxis::IndependentConfigs]
        } else {
            Vec::new()
        })
    }
}

// ── champion / challenger ────────────────────────────────────────────────────

/// The four §17 passes a new version must hold before it may replace the
/// champion.
///
/// Public named fields rather than four positional booleans: `PassSet { replay:
/// true, validation: true, untouched: false, shadow: true }` says at the call
/// site which pass is missing, and four bare `true`s do not.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PassSet {
    /// §17 `replay` — the run reproduces (`IMP-70` §9, §11).
    pub replay: bool,
    /// §17 `validation` — it survived the VALIDATION split (§2).
    pub validation: bool,
    /// §17 `untouched` — the `FINAL_UNTOUCHED` opening backs it (§2, §16).
    pub untouched: bool,
    /// §17 `shadow` — the realistic and stressed arms back it (`IMP-80` §9).
    pub shadow: bool,
}

impl PassSet {
    /// All four passes held.
    pub const ALL: PassSet = PassSet {
        replay: true,
        validation: true,
        untouched: true,
        shadow: true,
    };

    /// None of them.
    pub const NONE: PassSet = PassSet {
        replay: false,
        validation: false,
        untouched: false,
        shadow: false,
    };

    /// The contract strings of the passes that are missing, in §17's order —
    /// empty when all four are held.
    pub fn missing(self) -> Vec<&'static str> {
        [
            (self.replay, "REPLAY"),
            (self.validation, "VALIDATION"),
            (self.untouched, "UNTOUCHED"),
            (self.shadow, "SHADOW"),
        ]
        .into_iter()
        .filter_map(|(held, code)| (!held).then_some(code))
        .collect()
    }
}

/// Where a package stands in the champion/challenger slot (`IMP-70` §17).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
pub enum ChampionState {
    /// The package new entries are attributed to.
    #[serde(rename = "CHAMPION")]
    Champion,
    /// Registered, and awaiting the four §17 passes.
    #[serde(rename = "CHALLENGER")]
    Challenger,
    /// §17 `NO_NEW`: superseded or withheld. It takes no new entry, and the
    /// positions it already opened stay pinned to it — which is why the slot
    /// keeps the package rather than removing it.
    #[serde(rename = "NO_NEW")]
    NoNew,
    /// Withdrawn from the ladder. Like [`ChampionState::NoNew`] it keeps its
    /// open-position pin; `STRATEGY.md` §11 forbids deleting the result either
    /// way.
    #[serde(rename = "RETIRED")]
    Retired,
}

impl ChampionState {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            ChampionState::Champion => "CHAMPION",
            ChampionState::Challenger => "CHALLENGER",
            ChampionState::NoNew => "NO_NEW",
            ChampionState::Retired => "RETIRED",
        }
    }
}

impl core::fmt::Display for ChampionState {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// Where a package goes when it does not become champion (`STRATEGY.md` §11
/// *미달 전략은 NO_NEW/RETIRED 로 이동하되 결과 삭제 금지*).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Withheld {
    /// Still on the books, taking no new entry.
    #[serde(rename = "NO_NEW")]
    NoNew,
    /// Withdrawn from the ladder.
    #[serde(rename = "RETIRED")]
    Retired,
}

impl Withheld {
    /// The state this outcome moves a package to.
    pub const fn state(self) -> ChampionState {
        match self {
            Withheld::NoNew => ChampionState::NoNew,
            Withheld::Retired => ChampionState::Retired,
        }
    }
}

/// `IMP-70` §17's champion/challenger slot.
///
/// One champion at a time, any number of challengers, and **no removal API**:
/// [`ChampionSlot::withhold`] and [`ChampionSlot::promote`] move states, and
/// every package ever registered stays visible through
/// [`ChampionSlot::packages`]. `BTreeMap` rather than a hash map so that
/// iteration is in package order on every run.
#[derive(Clone, Debug, Default)]
pub struct ChampionSlot {
    states: BTreeMap<PackagePin, ChampionState>,
    champion: Option<PackagePin>,
}

impl ChampionSlot {
    /// An empty slot: no champion, no challengers.
    pub fn new() -> ChampionSlot {
        ChampionSlot::default()
    }

    /// A slot that already has a champion — the package that was running when
    /// the ladder started.
    pub fn with_champion(champion: PackagePin) -> ChampionSlot {
        let mut states = BTreeMap::new();
        states.insert(champion.clone(), ChampionState::Champion);
        ChampionSlot {
            states,
            champion: Some(champion),
        }
    }

    /// Registers a package as a challenger.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] when the slot already knows this package —
    /// re-registering would silently reset a `NO_NEW` or `RETIRED` package to
    /// `CHALLENGER`, which is deletion of a result under another name.
    pub fn register_challenger(&mut self, package: PackagePin) -> Result<(), TrialError> {
        if self.states.contains_key(&package) {
            return Err(TrialError::invalid(
                "champion_slot.challenger",
                "this package is already recorded in the slot",
            ));
        }
        self.states.insert(package, ChampionState::Challenger);
        Ok(())
    }

    /// Replaces the champion with a challenger that holds all four §17 passes.
    ///
    /// Every check runs before anything is written, so a refused promotion
    /// leaves the slot byte-identical. On success the old champion moves to
    /// [`ChampionState::NoNew`] and stays in the slot — §17's *open position pin
    /// 유지*: a superseded package still owns the positions it opened.
    ///
    /// The four passes are inputs, not re-derivations. Whether the replay
    /// reproduced and whether the validation split was survived are facts this
    /// crate cannot recompute from an evidence bundle; what it can do is refuse
    /// to act while any of them is absent.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] when `evidence` describes a different
    /// package; [`TrialError::UnknownChallenger`] when the package is not a
    /// registered challenger; [`TrialError::PromotionBlocked`] naming every
    /// missing pass.
    pub fn promote(
        &mut self,
        challenger: &PackagePin,
        evidence: &PromotionEvidence,
        passes: PassSet,
    ) -> Result<(), TrialError> {
        if evidence.package() != challenger {
            return Err(TrialError::invalid(
                "champion_slot.promote.evidence.package",
                "the evidence bundle describes a different package",
            ));
        }
        if !matches!(self.states.get(challenger), Some(ChampionState::Challenger)) {
            return Err(TrialError::UnknownChallenger {
                package: challenger.strategy_package_id().to_string(),
            });
        }
        let missing = passes.missing();
        if !missing.is_empty() {
            return Err(TrialError::PromotionBlocked { missing });
        }

        if let Some(previous) = self.champion.take() {
            self.states.insert(previous, ChampionState::NoNew);
        }
        self.states
            .insert(challenger.clone(), ChampionState::Champion);
        self.champion = Some(challenger.clone());
        Ok(())
    }

    /// Moves a package to `NO_NEW` or `RETIRED` without deleting anything.
    ///
    /// Applies to the champion too: a champion that stops taking new entries
    /// leaves the slot without one, and its positions stay pinned to it.
    ///
    /// # Errors
    ///
    /// [`TrialError::UnknownChallenger`] when the slot has never seen this
    /// package — inventing the row would hide a wiring fault.
    pub fn withhold(&mut self, package: &PackagePin, outcome: Withheld) -> Result<(), TrialError> {
        if !self.states.contains_key(package) {
            return Err(TrialError::UnknownChallenger {
                package: package.strategy_package_id().to_string(),
            });
        }
        self.states.insert(package.clone(), outcome.state());
        if self.champion.as_ref() == Some(package) {
            self.champion = None;
        }
        Ok(())
    }

    /// The current champion, if there is one.
    pub fn champion(&self) -> Option<&PackagePin> {
        self.champion.as_ref()
    }

    /// What the slot says about one package.
    pub fn state(&self, package: &PackagePin) -> Option<ChampionState> {
        self.states.get(package).copied()
    }

    /// Every package the slot has ever seen, in package order, with its state.
    ///
    /// Nothing is ever dropped from this view: that is what makes
    /// `STRATEGY.md` §11's *결과 삭제 금지* checkable rather than promised.
    pub fn packages(&self) -> impl Iterator<Item = (&PackagePin, ChampionState)> {
        self.states.iter().map(|(pin, state)| (pin, *state))
    }

    /// The packages currently awaiting the §17 passes, in package order.
    pub fn challengers(&self) -> impl Iterator<Item = &PackagePin> {
        self.states
            .iter()
            .filter(|(_, state)| matches!(state, ChampionState::Challenger))
            .map(|(pin, _)| pin)
    }
}
