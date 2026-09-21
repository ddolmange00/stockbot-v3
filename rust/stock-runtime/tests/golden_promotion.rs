//! Promotion-evidence, gate and champion/challenger goldens
//! (`plan/impl/IMP-70-VALIDATION.md` §16, §17, `STRATEGY.md` §11,
//! `PLAN.md` S8 §G).
//!
//! The rows worth pinning are the ones a reviewer cannot check by reading: that
//! each `STRATEGY.md` §11 threshold fails **on its own** and passes on its own
//! boundary, that the one axis §11 writes with a strict `<` really is strict,
//! that MinBTL supports the two data lengths §11 states and refuses to
//! interpolate a third, that a bundle citing a trial nobody registered is
//! refused, that a registered row cannot be spliced across frozen evidence axes,
//! that the ideal shadow arm can never fill a promotion slot, that a
//! challenger missing any single §17 pass leaves the champion exactly where it
//! was, and that a promoted-past champion is still in the slot afterwards with
//! its open-position pin.

use stock_runtime::error::TrialError;
use stock_runtime::holdout::{
    AccessPurpose, Actor, HoldoutAccess, HoldoutLedger, OpenBudget, ResultRef, VersionTuple,
};
use stock_runtime::promotion::{
    COHORT_MAX_TOP_TRADE_SHARE, CalibrationRef, ChampionSlot, ChampionState, CohortGate,
    DataCoverage, DataCoverageWire, FillModelCalibration, FillModelCalibrationWire, GateAxis,
    MINBTL_FIVE_YEAR_MAX_CONFIGS, MINBTL_TWO_YEAR_MAX_CONFIGS, MinBtl, PassSet, PromotionEvidence,
    PromotionEvidenceParts, PromotionEvidenceWire, ReleaseBundleId, RiskMetrics, ShadowArm,
    ShadowResultRef, ShadowSummary, ShadowSummaryWire, TierGate, TierVerdict, UntouchedResult,
    UntouchedResultRef, Withheld,
};
use stock_runtime::trial::{
    CostModelVersion, ExecutionModelVersion, FeatureRevision, HoldoutId, LABEL_GENERATOR_VERSION,
    LabelPriceBasis, PackagePin, PackagePinWire, PolicyVersion, StrategyVersion, TimeRange,
    TimeRangeWire, TrialRegistry, TrialSpec, TrialSpecDraft, TrialSpecHash,
};
use stock_runtime::uncertainty::{
    ClusterProfileWire, UNCERTAINTY_METHOD_VERSION, UncertaintyReport, UncertaintyReportWire,
};

// ── fixtures ─────────────────────────────────────────────────────────────────

/// 64 lower-case hex characters, distinguishable at a glance in a failure.
fn hex64(c: char) -> String {
    core::iter::repeat_n(c, 64).collect()
}

/// One nanosecond-denominated day, the unit every instant fixture is built in.
const DAY: i64 = 86_400_000_000_000;

/// Epoch nanoseconds of `days` days.
const fn days(days: i64) -> i64 {
    days * DAY
}

fn package(id: &str, hash: char) -> PackagePin {
    PackagePin::new(id, hex64(hash), "3.1.0").expect("package pin")
}

fn champion_package() -> PackagePin {
    package("pkg-W19", 'b')
}

fn challenger_package() -> PackagePin {
    package("pkg-W27", 'a')
}

fn draft(trial_id: &str) -> TrialSpecDraft {
    TrialSpecDraft {
        trial_id: trial_id.to_string(),
        hypothesis_id: "hyp-kr-orb".to_string(),
        parent_strategy_version: Some("v1.2.0".to_string()),
        strategy_package: PackagePinWire {
            strategy_package_id: "pkg-W27".to_string(),
            package_hash: hex64('a'),
            package_version: "3.1.0".to_string(),
        },
        universe_snapshot: "univ-2026-09-01".to_string(),
        data_generations: vec!["gen-bars-7".to_string()],
        calendar_revision: "cal-r4".to_string(),
        corporate_action_revision: "ca-r9".to_string(),
        feature_revision: "feat-r12".to_string(),
        label_generator_version: LABEL_GENERATOR_VERSION.to_string(),
        label_price_basis: LabelPriceBasis::Adjusted,
        pm_policy_version: "pm-2.0".to_string(),
        capital_policy_version: "cap-1.4".to_string(),
        execution_model_version: "exec-0.9".to_string(),
        cost_model_version: "cost-1.1".to_string(),
        random_seed: Some(42),
        rng_algorithm_version: Some("chacha20.v1".to_string()),
        stream_partition_version: Some("stream.v1".to_string()),
        data_window: TimeRangeWire {
            start_ns: days(1_000),
            end_ns: days(1_400),
        },
        holdout_id: Some("holdout-2026H1".to_string()),
        preregistered_change_axis: "entry_threshold".to_string(),
        variants_tested: 7,
    }
}

fn spec(trial_id: &str) -> TrialSpec {
    TrialSpec::try_from(draft(trial_id)).expect("trial spec")
}

/// A registry holding three rows: the winner's ancestry and two dead siblings.
fn registry() -> TrialRegistry {
    let mut registry = TrialRegistry::new();
    for trial_id in ["trial-0001", "trial-0002", "trial-0003"] {
        registry.register(spec(trial_id));
    }
    registry
}

fn hash(trial_id: &str) -> TrialSpecHash {
    TrialSpecHash::derive(&spec(trial_id))
}

fn holdout() -> HoldoutId {
    HoldoutId::new("holdout-2026H1").expect("holdout id")
}

fn versions(strategy: &str) -> VersionTuple {
    VersionTuple::new(
        StrategyVersion::new(strategy).expect("strategy version"),
        FeatureRevision::new("feat-r12").expect("feature revision"),
        PolicyVersion::new("pm-2.0").expect("pm policy version"),
        CostModelVersion::new("cost-1.1").expect("cost model version"),
    )
}

const UNTOUCHED_REF: &str = "result://trial-0001/untouched";

/// A ledger with one recorded opening of the holdout, under the axes being
/// promoted.
fn ledger() -> HoldoutLedger {
    let mut ledger = HoldoutLedger::new();
    ledger
        .open(
            HoldoutAccess::new(
                holdout(),
                days(1_500),
                Actor::new("owner").expect("actor"),
                versions("3.1.0"),
                AccessPurpose::new("promotion check for pkg-W27").expect("purpose"),
                ResultRef::new(UNTOUCHED_REF).expect("result ref"),
            ),
            OpenBudget::new(1).expect("budget"),
        )
        .expect("open");
    ledger
}

/// A report with each §11 gate axis set explicitly, so a gate test can move one
/// axis at a time.
fn report(raw_n: u32, top_trade_share: f64, ci_low: f64, dsr: f64, pbo: f64) -> UncertaintyReport {
    UncertaintyReport::try_from(UncertaintyReportWire {
        raw_n,
        clusters: ClusterProfileWire {
            max_concurrency: 1,
            max_instrument_repeats: 1,
            max_sector_share: 0.25,
            concurrency_weighted_n: f64::from(raw_n),
            instrument_shrunk_n: f64::from(raw_n),
            effective_n: f64::from(raw_n),
        },
        mean_r: 0.25,
        median_r: 0.25,
        p10_r: -0.5,
        p90_r: 1.0,
        tail_loss: -0.75,
        sharpe: 0.5,
        skewness: 0.1,
        kurtosis: 3.0,
        top_trade_share,
        ci_low,
        ci_high: ci_low + 1.0,
        dsr,
        pbo,
        method_version: UNCERTAINTY_METHOD_VERSION.to_string(),
    })
    .expect("report")
}

/// A report that clears every §11 axis.
fn good_report() -> UncertaintyReport {
    report(60, 0.20, 0.05, 0.99, 0.05)
}

fn risk(net_r: f64, mdd_k: f64, concentration: f64, sharpe: f64) -> RiskMetrics {
    RiskMetrics::new(net_r, mdd_k, concentration, sharpe).expect("risk metrics")
}

/// Risk metrics that clear both tiers.
fn good_risk() -> RiskMetrics {
    risk(1.5, 1.0, 0.30, 0.8)
}

fn shadow(arm: ShadowArm, eligible: bool) -> ShadowSummary {
    ShadowSummary::new(
        arm,
        eligible,
        120,
        ShadowResultRef::new(format!("result://shadow/{}", arm.code())).expect("shadow result ref"),
        ExecutionModelVersion::new("exec-0.9").expect("execution model version"),
        CostModelVersion::new("cost-1.1").expect("cost model version"),
    )
    .expect("shadow summary")
}

fn parts() -> PromotionEvidenceParts {
    PromotionEvidenceParts {
        package: challenger_package(),
        trial_lineage: vec![hash("trial-0001")],
        failed_siblings: vec![hash("trial-0002"), hash("trial-0003")],
        untouched_result: UntouchedResult::new(
            holdout(),
            versions("3.1.0"),
            UntouchedResultRef::new(UNTOUCHED_REF).expect("untouched result ref"),
        ),
        realistic_shadow_result: shadow(ShadowArm::Realistic, true),
        stressed_shadow_result: shadow(ShadowArm::Stressed, true),
        fill_model_calibration: FillModelCalibration::new(
            ExecutionModelVersion::new("exec-0.9").expect("execution model version"),
            CostModelVersion::new("cost-1.1").expect("cost model version"),
            CalibrationRef::new("calib://exec-0.9/2026H1").expect("calibration ref"),
        ),
        data_coverage: DataCoverage::new(
            TimeRange::new(days(1_000), days(1_400)).expect("window"),
            998_500,
            spec("trial-0001").data_generations().to_vec(),
            FeatureRevision::new("feat-r12").expect("feature revision"),
        )
        .expect("data coverage"),
        effective_n: good_report(),
        risk_metrics: good_risk(),
        release_bundle_id: ReleaseBundleId::new("bundle-2026-09-21").expect("release bundle id"),
    }
}

fn evidence() -> PromotionEvidence {
    PromotionEvidence::new(parts(), &registry(), &ledger()).expect("evidence")
}

// ── Tier 1 ───────────────────────────────────────────────────────────────────

/// Every Tier 1 axis on its own boundary passes.
#[test]
fn tier1_passes_on_its_boundaries() {
    let verdict = TierGate::Tier1.evaluate(
        &report(30, 0.20, 0.05, 0.99, 0.05),
        &risk(0.0, 1.5, 0.50, 0.0),
    );
    assert_eq!(verdict, TierVerdict::Pass);
}

/// Each Tier 1 axis fails alone, and names only itself.
#[test]
fn each_tier1_axis_fails_alone() {
    let cases: [(RiskMetrics, UncertaintyReport, GateAxis); 4] = [
        (
            good_risk(),
            report(29, 0.20, 0.05, 0.99, 0.05),
            GateAxis::ClosedTrades,
        ),
        (
            risk(-0.000_1, 1.0, 0.30, 0.8),
            good_report(),
            GateAxis::NetR,
        ),
        (
            risk(1.5, 1.500_1, 0.30, 0.8),
            good_report(),
            GateAxis::MaxDrawdownK,
        ),
        (
            risk(1.5, 1.0, 0.500_1, 0.8),
            good_report(),
            GateAxis::Concentration,
        ),
    ];

    for (metrics, found, axis) in cases {
        let verdict = TierGate::Tier1.evaluate(&found, &metrics);
        assert_eq!(
            verdict,
            TierVerdict::Fail { failed: vec![axis] },
            "{}",
            axis.code()
        );
    }
}

/// A cohort that misses everything is told everything, in gate order.
#[test]
fn tier1_reports_every_failed_axis() {
    let verdict = TierGate::Tier1.evaluate(
        &report(10, 0.20, 0.05, 0.99, 0.05),
        &risk(-1.0, 9.0, 1.0, 0.0),
    );
    assert_eq!(
        verdict.codes(),
        vec!["N_CLOSED", "NET_R", "MDD_K", "CONCENTRATION"]
    );
    assert!(!verdict.is_pass());
}

// ── Tier 2 ───────────────────────────────────────────────────────────────────

/// Every Tier 2 axis on its own boundary passes — except the confidence bound,
/// which §11 writes as a strict inequality and which therefore needs to be above
/// zero, not at it.
#[test]
fn tier2_passes_on_its_boundaries() {
    let verdict = TierGate::Tier2.evaluate(
        &report(60, 0.20, f64::MIN_POSITIVE, 0.95, 0.20),
        &risk(1.5, 1.2, 0.40, 0.4),
    );
    assert_eq!(verdict, TierVerdict::Pass);
}

/// Each Tier 2 axis fails alone, and names only itself.
#[test]
fn each_tier2_axis_fails_alone() {
    let cases: [(UncertaintyReport, RiskMetrics, GateAxis); 6] = [
        (
            report(60, 0.20, 0.0, 0.99, 0.05),
            good_risk(),
            GateAxis::ConfidenceLowerBound,
        ),
        (good_report(), risk(1.5, 1.0, 0.30, 0.399), GateAxis::Sharpe),
        (
            good_report(),
            risk(1.5, 1.200_1, 0.30, 0.8),
            GateAxis::MaxDrawdownK,
        ),
        (
            good_report(),
            risk(1.5, 1.0, 0.400_1, 0.8),
            GateAxis::Concentration,
        ),
        (
            report(60, 0.20, 0.05, 0.949_9, 0.05),
            good_risk(),
            GateAxis::Dsr,
        ),
        (
            report(60, 0.20, 0.05, 0.99, 0.200_1),
            good_risk(),
            GateAxis::Pbo,
        ),
    ];

    for (found, metrics, axis) in cases {
        let verdict = TierGate::Tier2.evaluate(&found, &metrics);
        assert_eq!(
            verdict,
            TierVerdict::Fail { failed: vec![axis] },
            "{}",
            axis.code()
        );
    }
}

/// `CI 하한 > 0` is strict: a lower bound sitting exactly on zero fails.
#[test]
fn a_confidence_bound_of_exactly_zero_fails_tier2() {
    let verdict = TierGate::Tier2.evaluate(&report(60, 0.20, 0.0, 0.99, 0.05), &good_risk());
    assert_eq!(verdict.codes(), vec!["CI_LOWER"]);
}

/// Tier 2 evaluates only the axes §11 writes for it: a cohort far below Tier 1's
/// trade count still passes Tier 2 on Tier 2's own terms, and the caller is
/// expected to run both.
#[test]
fn tier2_does_not_silently_include_tier1() {
    let thin = report(4, 0.20, 0.05, 0.99, 0.05);
    assert_eq!(
        TierGate::Tier2.evaluate(&thin, &good_risk()),
        TierVerdict::Pass
    );
    assert_eq!(
        TierGate::Tier1.evaluate(&thin, &good_risk()).codes(),
        vec!["N_CLOSED"]
    );
}

// ── cohort gate ──────────────────────────────────────────────────────────────

/// `n_closed ≥ 50 ∧ disjoint cohort ≥ 2 ∧ top trade share < 30%`, each on its
/// boundary.
#[test]
fn the_cohort_gate_passes_on_its_boundaries() {
    let verdict = CohortGate::new(2).evaluate(&report(50, 0.299_9, 0.05, 0.99, 0.05));
    assert_eq!(verdict, TierVerdict::Pass);
}

/// One trade short, one cohort short, and a top trade share sitting exactly on
/// 30 % — each fails alone.
#[test]
fn each_cohort_axis_fails_alone() {
    assert_eq!(
        CohortGate::new(2)
            .evaluate(&report(49, 0.20, 0.05, 0.99, 0.05))
            .codes(),
        vec!["N_CLOSED"]
    );
    assert_eq!(
        CohortGate::new(1)
            .evaluate(&report(50, 0.20, 0.05, 0.99, 0.05))
            .codes(),
        vec!["DISJOINT_COHORTS"]
    );
    assert_eq!(
        CohortGate::new(2)
            .evaluate(&report(50, COHORT_MAX_TOP_TRADE_SHARE, 0.05, 0.99, 0.05))
            .codes(),
        vec!["TOP_TRADE_SHARE"]
    );
}

// ── MinBTL ───────────────────────────────────────────────────────────────────

/// `5년 → ≤ 45`, `2년 → ≤ 7`: on the bound and one past it.
#[test]
fn minbtl_pins_both_declared_data_lengths() {
    let five = MinBtl::new(5).expect("5y");
    assert_eq!(five.max_independent_configs(), MINBTL_FIVE_YEAR_MAX_CONFIGS);
    assert_eq!(five.evaluate(45), TierVerdict::Pass);
    assert_eq!(five.evaluate(46).codes(), vec!["MIN_BTL"]);

    let two = MinBtl::new(2).expect("2y");
    assert_eq!(two.max_independent_configs(), MINBTL_TWO_YEAR_MAX_CONFIGS);
    assert_eq!(two.evaluate(7), TierVerdict::Pass);
    assert_eq!(two.evaluate(8).codes(), vec!["MIN_BTL"]);
}

/// §11 gives two data lengths and no curve between them, so a third is refused
/// rather than interpolated.
#[test]
fn minbtl_refuses_an_undeclared_data_length() {
    for years in [0_u32, 1, 3, 4, 6, 10] {
        assert!(MinBtl::new(years).is_err(), "{years}");
    }
}

/// The bound is read against the execution-identity count, which is what a
/// re-registered specification does not move.
#[test]
fn minbtl_reads_the_registry_execution_count() {
    let mut registry = registry();
    let before = registry.distinct_trials();
    registry.register(spec("trial-0001"));
    assert_eq!(registry.distinct_trials(), before);
    assert_eq!(
        MinBtl::new(2).expect("2y").evaluate(before),
        TierVerdict::Pass
    );
}

// ── promotion evidence ───────────────────────────────────────────────────────

/// The happy path: all eleven §16 slots, proved against the registry and the
/// ledger, and readable back unchanged.
#[test]
fn a_complete_bundle_carries_all_eleven_slots() {
    let bundle = evidence();
    assert_eq!(
        serde_json::to_value(&bundle)
            .expect("serialize")
            .as_object()
            .expect("object")
            .len(),
        11
    );

    assert_eq!(bundle.package(), &challenger_package());
    assert_eq!(bundle.trial_lineage(), &[hash("trial-0001")]);
    assert_eq!(
        bundle.failed_siblings(),
        &[hash("trial-0002"), hash("trial-0003")]
    );
    assert_eq!(bundle.untouched_result().holdout_id(), &holdout());
    assert_eq!(bundle.realistic_shadow_result().arm(), ShadowArm::Realistic);
    assert_eq!(bundle.stressed_shadow_result().arm(), ShadowArm::Stressed);
    assert_eq!(
        bundle.fill_model_calibration().calibration_ref().as_str(),
        "calib://exec-0.9/2026H1"
    );
    assert_eq!(bundle.data_coverage().covered_ppm(), 998_500);
    assert_eq!(bundle.effective_n(), good_report());
    assert_eq!(bundle.risk_metrics(), good_risk());
    assert_eq!(bundle.release_bundle_id().as_str(), "bundle-2026-09-21");
}

// Cross-axis splice regressions for GPT-AUTO-CHECK-0019 P0-1.
fn bundle_parts(value: serde_json::Value) -> PromotionEvidenceParts {
    let wire = serde_json::from_value::<PromotionEvidenceWire>(value).expect("wire");
    PromotionEvidenceParts::try_from(wire).expect("valid inner evidence")
}

fn assert_lineage_mismatch(error: TrialError, expected_hash: &TrialSpecHash, expected_axis: &str) {
    match error {
        TrialError::LineageMismatch {
            hash,
            axis,
            lineage,
            bundle,
        } => {
            assert_eq!(hash, expected_hash.as_str());
            assert_eq!(axis, expected_axis);
            assert!(!lineage.is_empty());
            assert!(!bundle.is_empty());
            assert_ne!(lineage, bundle);
        }
        other => panic!("expected LineageMismatch on {expected_axis}, got {other:?}"),
    }
}

fn assert_bundle_axis(pointer: &str, value: serde_json::Value, axis: &str) {
    let mut wire = serde_json::to_value(evidence()).expect("serialize");
    *wire.pointer_mut(pointer).expect("existing axis") = value;
    let refused = PromotionEvidence::new(bundle_parts(wire), &registry(), &ledger())
        .expect_err("cross-axis splice");
    assert_lineage_mismatch(refused, &hash("trial-0001"), axis);
}

#[test]
fn gpt_probe_rejects_cross_package_execution_splice() {
    let mut trial = draft("probe-W27");
    trial.execution_model_version = "exec-A".to_string();
    let trial = TrialSpec::try_from(trial).expect("probe trial");
    let hash = TrialSpecHash::derive(&trial);
    let mut registry = TrialRegistry::new();
    registry.register(trial);
    let mut wire = serde_json::to_value(evidence()).expect("serialize");
    wire["package"]["strategy_package_id"] = serde_json::json!("pkg-DIFFERENT");
    wire["trial_lineage"] = serde_json::json!([hash.as_str()]);
    wire["failed_siblings"] = serde_json::json!([]);
    for slot in [
        "fill_model_calibration",
        "realistic_shadow_result",
        "stressed_shadow_result",
    ] {
        wire[slot]["execution_model_version"] = serde_json::json!("exec-DIFFERENT");
    }
    let refused = PromotionEvidence::new(bundle_parts(wire), &registry, &ledger())
        .expect_err("GPT probe must be refused");
    assert_eq!(
        refused,
        TrialError::LineageMismatch {
            hash: hash.as_str().to_string(),
            axis: "package_id",
            lineage: format!("{:?}", "pkg-W27"),
            bundle: format!("{:?}", "pkg-DIFFERENT"),
        }
    );
}

#[test]
fn lineage_rejects_package_id_mismatch() {
    assert_bundle_axis(
        "/package/strategy_package_id",
        serde_json::json!("pkg-DIFFERENT"),
        "package_id",
    );
}

#[test]
fn lineage_rejects_package_hash_mismatch() {
    assert_bundle_axis(
        "/package/package_hash",
        serde_json::json!(hex64('f')),
        "package_hash",
    );
}

#[test]
fn lineage_rejects_package_version_mismatch() {
    assert_bundle_axis(
        "/package/package_version",
        serde_json::json!("3.2.0"),
        "package_version",
    );
}

#[test]
fn lineage_rejects_data_generations_mismatch() {
    assert_bundle_axis(
        "/data_coverage/data_generations",
        serde_json::json!(["gen-bars-DIFFERENT"]),
        "data_generations",
    );
}

#[test]
fn lineage_rejects_feature_revision_mismatch() {
    assert_bundle_axis(
        "/data_coverage/feature_revision",
        serde_json::json!("feat-DIFFERENT"),
        "feature_revision",
    );
}

#[test]
fn lineage_rejects_data_window_mismatch() {
    assert_bundle_axis(
        "/data_coverage/window/start_ns",
        serde_json::json!(days(999)),
        "data_window",
    );
}

#[test]
fn lineage_rejects_execution_model_version_mismatch() {
    assert_bundle_axis(
        "/fill_model_calibration/execution_model_version",
        serde_json::json!("exec-DIFFERENT"),
        "execution_model_version",
    );
}

#[test]
fn lineage_rejects_cost_model_version_mismatch() {
    assert_bundle_axis(
        "/fill_model_calibration/cost_model_version",
        serde_json::json!("cost-DIFFERENT"),
        "cost_model_version",
    );
}

#[test]
fn lineage_rejects_holdout_id_mismatch() {
    assert_bundle_axis(
        "/untouched_result/holdout_id",
        serde_json::json!("holdout-DIFFERENT"),
        "holdout_id",
    );
}

#[test]
fn realistic_shadow_rejects_execution_model_version_mismatch() {
    assert_bundle_axis(
        "/realistic_shadow_result/execution_model_version",
        serde_json::json!("DIFFERENT"),
        "execution_model_version",
    );
}

#[test]
fn realistic_shadow_rejects_cost_model_version_mismatch() {
    assert_bundle_axis(
        "/realistic_shadow_result/cost_model_version",
        serde_json::json!("DIFFERENT"),
        "cost_model_version",
    );
}

#[test]
fn stressed_shadow_rejects_execution_model_version_mismatch() {
    assert_bundle_axis(
        "/stressed_shadow_result/execution_model_version",
        serde_json::json!("DIFFERENT"),
        "execution_model_version",
    );
}

#[test]
fn stressed_shadow_rejects_cost_model_version_mismatch() {
    assert_bundle_axis(
        "/stressed_shadow_result/cost_model_version",
        serde_json::json!("DIFFERENT"),
        "cost_model_version",
    );
}

#[test]
fn lineage_reports_first_axis_in_documented_order() {
    let original = serde_json::to_value(evidence()).expect("serialize");
    let mut wire = original.clone();
    let changes = [
        (
            "package_id",
            "/package/strategy_package_id",
            serde_json::json!("pkg-DIFFERENT"),
        ),
        (
            "package_hash",
            "/package/package_hash",
            serde_json::json!(hex64('f')),
        ),
        (
            "package_version",
            "/package/package_version",
            serde_json::json!("3.2.0"),
        ),
        (
            "data_generations",
            "/data_coverage/data_generations",
            serde_json::json!(["gen-bars-DIFFERENT"]),
        ),
        (
            "feature_revision",
            "/data_coverage/feature_revision",
            serde_json::json!("feat-DIFFERENT"),
        ),
        (
            "data_window",
            "/data_coverage/window/start_ns",
            serde_json::json!(days(999)),
        ),
        (
            "execution_model_version",
            "/fill_model_calibration/execution_model_version",
            serde_json::json!("exec-DIFFERENT"),
        ),
        (
            "cost_model_version",
            "/fill_model_calibration/cost_model_version",
            serde_json::json!("cost-DIFFERENT"),
        ),
        (
            "holdout_id",
            "/untouched_result/holdout_id",
            serde_json::json!("holdout-DIFFERENT"),
        ),
    ];
    for (_, pointer, value) in &changes {
        *wire.pointer_mut(pointer).expect("axis") = value.clone();
    }
    for (axis, pointer, _) in &changes {
        let refused = PromotionEvidence::new(bundle_parts(wire.clone()), &registry(), &ledger())
            .expect_err("remaining contradiction");
        assert_lineage_mismatch(refused, &hash("trial-0001"), axis);
        *wire.pointer_mut(pointer).expect("axis") =
            original.pointer(pointer).expect("axis").clone();
    }
    assert!(PromotionEvidence::new(bundle_parts(wire), &registry(), &ledger()).is_ok());

    // Group by axis across all carriers: shadow execution precedes calibration cost.
    let mut wire = original;
    wire["stressed_shadow_result"]["execution_model_version"] = serde_json::json!("exec-other");
    wire["fill_model_calibration"]["cost_model_version"] = serde_json::json!("cost-other");
    assert_lineage_mismatch(
        PromotionEvidence::new(bundle_parts(wire), &registry(), &ledger()).expect_err("axis order"),
        &hash("trial-0001"),
        "execution_model_version",
    );
}

#[test]
fn every_lineage_row_is_checked_in_declared_order() {
    let mut registry = registry();
    let mut wrong = draft("trial-wrong");
    wrong.feature_revision = "feat-other".to_string();
    let wrong = TrialSpec::try_from(wrong).expect("wrong feature trial");
    let wrong_hash = TrialSpecHash::derive(&wrong);
    registry.register(wrong);
    let mut later = draft("trial-later");
    later.strategy_package.strategy_package_id = "pkg-other".to_string();
    let later = TrialSpec::try_from(later).expect("wrong package trial");
    let later_hash = TrialSpecHash::derive(&later);
    registry.register(later);
    for (rows, expected_hash, expected_axis) in [
        (
            vec![hash("trial-0001"), wrong_hash.clone(), later_hash.clone()],
            &wrong_hash,
            "feature_revision",
        ),
        (
            vec![later_hash.clone(), wrong_hash.clone()],
            &later_hash,
            "package_id",
        ),
    ] {
        let mut parts = parts();
        parts.trial_lineage = rows;
        assert_lineage_mismatch(
            PromotionEvidence::new(parts, &registry, &ledger()).expect_err("later row"),
            expected_hash,
            expected_axis,
        );
    }
}

/// A lineage row that opened no holdout (DEV/VALIDATION work) is legitimate
/// lineage: it names no holdout to contradict, so the bundle is accepted. A row
/// that opened *another* holdout is still refused
/// (`lineage_rejects_holdout_id_mismatch`).
#[test]
fn lineage_without_a_holdout_is_accepted() {
    let mut trial = draft("no-holdout");
    trial.holdout_id = None;
    let trial = TrialSpec::try_from(trial).expect("no holdout trial");
    let hash = TrialSpecHash::derive(&trial);
    let mut registry = registry();
    registry.register(trial);
    let mut parts = parts();
    parts.trial_lineage.push(hash);
    PromotionEvidence::new(parts, &registry, &ledger()).expect("a holdout-less row binds");
}

/// GPT-AUTO-CHECK-8c-0014 P0: a *real* ledger opening under another version
/// tuple must not serve as this trial's untouched evidence. Each tuple member
/// is spliced on its own, with the ledger genuinely opened under the wrong
/// tuple so the holdout gate itself passes and only the cross-binding refuses.
#[test]
fn an_untouched_result_from_another_version_tuple_is_refused() {
    let cases: [(&str, VersionTuple); 4] = [
        (
            "untouched.strategy_version",
            VersionTuple::new(
                StrategyVersion::new("9.9.9").expect("v"),
                FeatureRevision::new("feat-r12").expect("f"),
                PolicyVersion::new("pm-2.0").expect("p"),
                CostModelVersion::new("cost-1.1").expect("c"),
            ),
        ),
        (
            "untouched.feature_revision",
            VersionTuple::new(
                StrategyVersion::new("3.1.0").expect("v"),
                FeatureRevision::new("feat-r99").expect("f"),
                PolicyVersion::new("pm-2.0").expect("p"),
                CostModelVersion::new("cost-1.1").expect("c"),
            ),
        ),
        (
            "untouched.pm_policy_version",
            VersionTuple::new(
                StrategyVersion::new("3.1.0").expect("v"),
                FeatureRevision::new("feat-r12").expect("f"),
                PolicyVersion::new("pm-9.9").expect("p"),
                CostModelVersion::new("cost-1.1").expect("c"),
            ),
        ),
        (
            "untouched.cost_model_version",
            VersionTuple::new(
                StrategyVersion::new("3.1.0").expect("v"),
                FeatureRevision::new("feat-r12").expect("f"),
                PolicyVersion::new("pm-2.0").expect("p"),
                CostModelVersion::new("cost-9.9").expect("c"),
            ),
        ),
    ];
    for (axis, wrong) in cases {
        let mut ledger = HoldoutLedger::new();
        ledger
            .open(
                HoldoutAccess::new(
                    holdout(),
                    days(1_500),
                    Actor::new("owner").expect("actor"),
                    wrong.clone(),
                    AccessPurpose::new("promotion check under another tuple").expect("purpose"),
                    ResultRef::new(UNTOUCHED_REF).expect("result ref"),
                ),
                OpenBudget::new(1).expect("budget"),
            )
            .expect("a legitimate opening under the wrong tuple");
        let mut parts = parts();
        parts.untouched_result = UntouchedResult::new(
            holdout(),
            wrong,
            UntouchedResultRef::new(UNTOUCHED_REF).expect("untouched result ref"),
        );
        let refused = PromotionEvidence::new(parts, &registry(), &ledger)
            .expect_err("the opening is real but under another tuple");
        assert_lineage_mismatch(refused, &hash("trial-0001"), axis);
    }
    // The matching tuple, opened for real, still binds.
    PromotionEvidence::new(parts(), &registry(), &ledger()).expect("consistent tuple");
}

#[test]
fn failed_sibling_from_another_package_is_refused() {
    let mut trial = draft("foreign-sibling");
    trial.strategy_package.strategy_package_id = "pkg-other".to_string();
    let trial = TrialSpec::try_from(trial).expect("sibling");
    let hash = TrialSpecHash::derive(&trial);
    let mut registry = registry();
    registry.register(trial);
    let mut parts = parts();
    parts.failed_siblings.push(hash.clone());
    assert_lineage_mismatch(
        PromotionEvidence::new(parts, &registry, &ledger()).expect_err("foreign sibling"),
        &hash,
        "package_id",
    );
}

#[test]
fn failed_sibling_may_have_different_execution_axes_in_the_same_package() {
    let mut trial = draft("execution-sibling");
    trial.execution_model_version = "exec-failed".to_string();
    trial.cost_model_version = "cost-failed".to_string();
    trial.strategy_package.package_hash = hex64('e');
    trial.strategy_package.package_version = "3.0.0".to_string();
    let trial = TrialSpec::try_from(trial).expect("sibling");
    assert_ne!(trial.execution_hash(), spec("trial-0001").execution_hash());
    let hash = TrialSpecHash::derive(&trial);
    let mut registry = registry();
    registry.register(trial);
    let mut parts = parts();
    parts.failed_siblings.push(hash.clone());
    let bundle =
        PromotionEvidence::new(parts, &registry, &ledger()).expect("failed search variant");
    assert!(bundle.failed_siblings().contains(&hash));
}

#[test]
fn lineage_mismatch_leaves_registry_and_ledger_unchanged() {
    let registry = registry();
    let ledger = ledger();
    let before_registry = format!("{registry:?}");
    let before_ledger = format!("{ledger:?}");
    for pointer in [
        "/package/strategy_package_id",
        "/stressed_shadow_result/cost_model_version",
        "/untouched_result/holdout_id",
    ] {
        let mut wire = serde_json::to_value(evidence()).expect("serialize");
        *wire.pointer_mut(pointer).expect("axis") = serde_json::json!("DIFFERENT");
        assert!(matches!(
            PromotionEvidence::new(bundle_parts(wire), &registry, &ledger),
            Err(TrialError::LineageMismatch { .. })
        ));
        assert_eq!(format!("{registry:?}"), before_registry);
        assert_eq!(format!("{ledger:?}"), before_ledger);
    }
    assert!(PromotionEvidence::new(parts(), &registry, &ledger).is_ok());
}

#[test]
fn data_coverage_round_trips_and_denies_unknown_or_missing_axes() {
    let original = parts().data_coverage;
    let value = serde_json::to_value(&original).expect("serialize");
    let wire: DataCoverageWire = serde_json::from_value(value.clone()).expect("wire");
    assert_eq!(DataCoverage::try_from(wire).expect("coverage"), original);
    for field in ["data_generations", "feature_revision"] {
        let mut missing = value.clone();
        missing.as_object_mut().expect("object").remove(field);
        assert!(serde_json::from_value::<DataCoverageWire>(missing).is_err());
    }
    let mut unknown = value;
    unknown["unknown"] = serde_json::json!(true);
    assert!(serde_json::from_value::<DataCoverageWire>(unknown).is_err());
}

#[test]
fn shadow_summary_round_trips_and_denies_unknown_or_missing_versions() {
    for arm in [ShadowArm::Realistic, ShadowArm::Stressed] {
        let original = shadow(arm, true);
        let value = serde_json::to_value(&original).expect("serialize");
        let wire: ShadowSummaryWire = serde_json::from_value(value.clone()).expect("wire");
        assert_eq!(ShadowSummary::try_from(wire).expect("summary"), original);
        for field in ["execution_model_version", "cost_model_version"] {
            let mut missing = value.clone();
            missing.as_object_mut().expect("object").remove(field);
            assert!(serde_json::from_value::<ShadowSummaryWire>(missing).is_err());
        }
        let mut unknown = value;
        unknown["unknown"] = serde_json::json!(true);
        assert!(serde_json::from_value::<ShadowSummaryWire>(unknown).is_err());
    }
}

#[test]
fn fill_calibration_round_trips_and_requires_cost_version() {
    let original = parts().fill_model_calibration;
    let value = serde_json::to_value(&original).expect("serialize");
    let wire: FillModelCalibrationWire = serde_json::from_value(value.clone()).expect("wire");
    assert_eq!(
        FillModelCalibration::try_from(wire).expect("calibration"),
        original
    );
    let mut missing = value.clone();
    missing
        .as_object_mut()
        .expect("object")
        .remove("cost_model_version");
    assert!(serde_json::from_value::<FillModelCalibrationWire>(missing).is_err());
    let mut unknown = value;
    unknown["unknown"] = serde_json::json!(true);
    assert!(serde_json::from_value::<FillModelCalibrationWire>(unknown).is_err());
}

/// A trial counted as both the ancestry and the multiplicity is refused.
#[test]
fn lineage_and_failed_siblings_must_be_disjoint() {
    let mut parts = parts();
    parts.failed_siblings.push(hash("trial-0001"));

    let refused =
        PromotionEvidence::new(parts, &registry(), &ledger()).expect_err("overlap must refuse");
    assert_eq!(
        refused,
        TrialError::LineageOverlap {
            hashes: vec![hash("trial-0001").as_str().to_string()],
        }
    );
}

/// A bundle may not cite an experiment the registry never recorded.
#[test]
fn every_cited_trial_must_be_registered() {
    let stranger = hash("trial-9999");

    let mut lineage_parts = parts();
    lineage_parts.trial_lineage = vec![stranger.clone()];
    assert_eq!(
        PromotionEvidence::new(lineage_parts, &registry(), &ledger()).expect_err("lineage"),
        TrialError::UnregisteredTrial {
            field: "promotion_evidence.trial_lineage",
            hash: stranger.as_str().to_string(),
        }
    );

    let mut sibling_parts = parts();
    sibling_parts.failed_siblings = vec![stranger.clone()];
    assert_eq!(
        PromotionEvidence::new(sibling_parts, &registry(), &ledger()).expect_err("siblings"),
        TrialError::UnregisteredTrial {
            field: "promotion_evidence.failed_siblings",
            hash: stranger.as_str().to_string(),
        }
    );
}

/// An empty lineage and a repeated one are both refused.
#[test]
fn the_lineage_must_be_non_empty_and_free_of_repeats() {
    let mut empty = parts();
    empty.trial_lineage.clear();
    assert!(PromotionEvidence::new(empty, &registry(), &ledger()).is_err());

    let mut repeated = parts();
    repeated.trial_lineage = vec![hash("trial-0001"), hash("trial-0001")];
    assert!(PromotionEvidence::new(repeated, &registry(), &ledger()).is_err());

    let mut repeated_sibling = parts();
    repeated_sibling.failed_siblings = vec![hash("trial-0002"), hash("trial-0002")];
    assert!(PromotionEvidence::new(repeated_sibling, &registry(), &ledger()).is_err());
}

/// A holdout nobody opened has produced no result to promote on.
#[test]
fn an_unopened_holdout_cannot_back_a_promotion() {
    let refused = PromotionEvidence::new(parts(), &registry(), &HoldoutLedger::new())
        .expect_err("untouched must refuse");
    assert_eq!(
        refused,
        TrialError::HoldoutUntouched {
            holdout_id: "holdout-2026H1".to_string(),
        }
    );
}

/// An axis that moved after the opening burns the holdout — *holdout 본 뒤 같은
/// version 그대로 "untouched"* is on the `IMP-70` 금지 list.
#[test]
fn a_burned_holdout_cannot_back_a_promotion() {
    let mut parts = parts();
    parts.untouched_result = UntouchedResult::new(
        holdout(),
        versions("3.2.0"),
        UntouchedResultRef::new(UNTOUCHED_REF).expect("untouched result ref"),
    );

    let refused = PromotionEvidence::new(parts, &registry(), &ledger()).expect_err("burned");
    assert_eq!(
        refused,
        TrialError::HoldoutBurned {
            holdout_id: "holdout-2026H1".to_string(),
            changed_axes: vec!["strategy_version"],
        }
    );
}

/// The cited result must be one the ledger actually recorded, not a reference
/// the bundle invented.
#[test]
fn the_untouched_result_ref_must_be_one_the_ledger_recorded() {
    let mut parts = parts();
    parts.untouched_result = UntouchedResult::new(
        holdout(),
        versions("3.1.0"),
        UntouchedResultRef::new("result://somewhere-else").expect("untouched result ref"),
    );

    let refused = PromotionEvidence::new(parts, &registry(), &ledger()).expect_err("result ref");
    assert!(matches!(
        refused,
        TrialError::InvalidField { ref field, .. }
            if field == "promotion_evidence.untouched_result.result_ref"
    ));
}

/// The ideal arm is never promotion evidence — at construction, and again in the
/// evidence slot.
#[test]
fn the_ideal_shadow_arm_is_never_promotion_evidence() {
    assert!(
        ShadowSummary::new(
            ShadowArm::Ideal,
            true,
            10,
            ShadowResultRef::new("result://shadow/IDEAL").expect("ref"),
            ExecutionModelVersion::new("exec-0.9").expect("execution model version"),
            CostModelVersion::new("cost-1.1").expect("cost model version"),
        )
        .is_err()
    );

    let mut parts = parts();
    parts.realistic_shadow_result = shadow(ShadowArm::Ideal, false);
    let refused = PromotionEvidence::new(parts, &registry(), &ledger()).expect_err("ideal arm");
    assert!(matches!(
        refused,
        TrialError::InvalidField { ref field, .. }
            if field == "promotion_evidence.realistic_shadow_result"
    ));
}

/// Each shadow slot carries the arm it is named for, and an arm that declares
/// itself ineligible does not fill one.
#[test]
fn each_shadow_slot_carries_its_own_arm() {
    let mut swapped = parts();
    swapped.realistic_shadow_result = shadow(ShadowArm::Stressed, true);
    assert!(PromotionEvidence::new(swapped, &registry(), &ledger()).is_err());

    let mut ineligible = parts();
    ineligible.stressed_shadow_result = shadow(ShadowArm::Stressed, false);
    let refused =
        PromotionEvidence::new(ineligible, &registry(), &ledger()).expect_err("ineligible");
    assert!(matches!(
        refused,
        TrialError::InvalidField { ref field, .. }
            if field == "promotion_evidence.stressed_shadow_result"
    ));
}

/// An arm that simulated nothing produced no result.
#[test]
fn a_shadow_arm_with_no_orders_is_refused() {
    assert!(
        ShadowSummary::new(
            ShadowArm::Realistic,
            true,
            0,
            ShadowResultRef::new("result://shadow/REALISTIC").expect("ref"),
            ExecutionModelVersion::new("exec-0.9").expect("execution model version"),
            CostModelVersion::new("cost-1.1").expect("cost model version"),
        )
        .is_err()
    );
}

/// A window with no usable data in it is not coverage evidence, and coverage
/// above 100 % is not coverage at all.
#[test]
fn data_coverage_refuses_an_impossible_ratio() {
    let window = TimeRange::new(days(1_000), days(1_400)).expect("window");
    let trial = spec("trial-0001");
    for (ppm, valid) in [(0, false), (1_000_001, false), (1_000_000, true)] {
        assert_eq!(
            DataCoverage::new(
                window,
                ppm,
                trial.data_generations().to_vec(),
                trial.feature_revision().clone()
            )
            .is_ok(),
            valid
        );
    }
    assert!(
        DataCoverage::new(window, 1_000_000, vec![], trial.feature_revision().clone()).is_err()
    );
}

/// Risk metrics refuse a NaN axis, a negative drawdown multiple and a
/// concentration outside `[0, 1]`.
#[test]
fn risk_metrics_refuse_impossible_axes() {
    assert!(RiskMetrics::new(f64::NAN, 1.0, 0.3, 0.8).is_err());
    assert!(RiskMetrics::new(1.0, f64::INFINITY, 0.3, 0.8).is_err());
    assert!(RiskMetrics::new(1.0, -0.1, 0.3, 0.8).is_err());
    assert!(RiskMetrics::new(1.0, 1.0, 1.1, 0.8).is_err());
    assert!(RiskMetrics::new(1.0, 1.0, 0.3, f64::NAN).is_err());
}

/// A bundle serialises, and the document re-proves itself against the registry
/// and the ledger to become the same bundle again. It cannot be restored from
/// bytes alone, which is the point.
#[test]
fn evidence_round_trips_through_re_proof() {
    let original = evidence();
    let text = serde_json::to_string(&original).expect("serialize");
    let wire: PromotionEvidenceWire = serde_json::from_str(&text).expect("deserialize");
    let restored_parts = PromotionEvidenceParts::try_from(wire).expect("parts");
    let restored =
        PromotionEvidence::new(restored_parts, &registry(), &ledger()).expect("re-proved");

    assert_eq!(original, restored);
}

/// A refused bundle changes nothing: the ledger it was checked against still
/// holds exactly the openings it held.
#[test]
fn a_refused_bundle_leaves_the_ledger_untouched() {
    let ledger = ledger();
    let before = ledger.open_count(&holdout());

    let mut parts = parts();
    parts.failed_siblings.push(hash("trial-0001"));
    assert!(PromotionEvidence::new(parts, &registry(), &ledger).is_err());

    assert_eq!(ledger.open_count(&holdout()), before);
    assert_eq!(ledger.accesses(&holdout()).len(), 1);
}

// ── champion / challenger ────────────────────────────────────────────────────

/// All four §17 passes: the challenger takes the slot, and the old champion is
/// still there as `NO_NEW` with its pin.
#[test]
fn four_passes_replace_the_champion_and_keep_the_old_one() {
    let mut slot = ChampionSlot::with_champion(champion_package());
    slot.register_challenger(challenger_package())
        .expect("register");

    slot.promote(&challenger_package(), &evidence(), PassSet::ALL)
        .expect("promote");

    assert_eq!(slot.champion(), Some(&challenger_package()));
    assert_eq!(
        slot.state(&challenger_package()),
        Some(ChampionState::Champion)
    );
    assert_eq!(slot.state(&champion_package()), Some(ChampionState::NoNew));
    assert_eq!(slot.packages().count(), 2);
}

/// Any one missing pass blocks the replacement, names that pass, and leaves the
/// slot exactly as it was.
#[test]
fn any_missing_pass_blocks_the_replacement() {
    let cases = [
        (
            PassSet {
                replay: false,
                ..PassSet::ALL
            },
            "REPLAY",
        ),
        (
            PassSet {
                validation: false,
                ..PassSet::ALL
            },
            "VALIDATION",
        ),
        (
            PassSet {
                untouched: false,
                ..PassSet::ALL
            },
            "UNTOUCHED",
        ),
        (
            PassSet {
                shadow: false,
                ..PassSet::ALL
            },
            "SHADOW",
        ),
    ];

    for (passes, code) in cases {
        let mut slot = ChampionSlot::with_champion(champion_package());
        slot.register_challenger(challenger_package())
            .expect("register");

        let refused = slot
            .promote(&challenger_package(), &evidence(), passes)
            .expect_err("must be blocked");
        assert_eq!(
            refused,
            TrialError::PromotionBlocked {
                missing: vec![code],
            }
        );
        assert_eq!(slot.champion(), Some(&champion_package()));
        assert_eq!(
            slot.state(&challenger_package()),
            Some(ChampionState::Challenger)
        );
    }
}

/// With nothing passed, all four are named, in §17's order.
#[test]
fn a_challenger_with_no_passes_is_told_all_four() {
    let mut slot = ChampionSlot::with_champion(champion_package());
    slot.register_challenger(challenger_package())
        .expect("register");

    let refused = slot
        .promote(&challenger_package(), &evidence(), PassSet::NONE)
        .expect_err("must be blocked");
    assert_eq!(
        refused,
        TrialError::PromotionBlocked {
            missing: vec!["REPLAY", "VALIDATION", "UNTOUCHED", "SHADOW"],
        }
    );
}

/// The evidence has to be about the package being promoted.
#[test]
fn evidence_for_another_package_is_refused() {
    let mut slot = ChampionSlot::with_champion(champion_package());
    let other = package("pkg-W31", 'c');
    slot.register_challenger(other.clone()).expect("register");

    let refused = slot
        .promote(&other, &evidence(), PassSet::ALL)
        .expect_err("mismatched evidence");
    assert!(matches!(
        refused,
        TrialError::InvalidField { ref field, .. }
            if field == "champion_slot.promote.evidence.package"
    ));
    assert_eq!(slot.champion(), Some(&champion_package()));
}

/// A package the slot never registered cannot be promoted, and a package that
/// has already been withheld is not a challenger any more.
#[test]
fn only_a_registered_challenger_can_be_promoted() {
    let mut slot = ChampionSlot::with_champion(champion_package());

    let refused = slot
        .promote(&challenger_package(), &evidence(), PassSet::ALL)
        .expect_err("never registered");
    assert_eq!(
        refused,
        TrialError::UnknownChallenger {
            package: "pkg-W27".to_string(),
        }
    );

    slot.register_challenger(challenger_package())
        .expect("register");
    slot.withhold(&challenger_package(), Withheld::Retired)
        .expect("withhold");
    assert!(
        slot.promote(&challenger_package(), &evidence(), PassSet::ALL)
            .is_err()
    );
    assert_eq!(slot.champion(), Some(&champion_package()));
}

/// Re-registering a package would reset a `NO_NEW` or `RETIRED` result to
/// `CHALLENGER`, which is deletion under another name.
#[test]
fn a_package_cannot_be_registered_twice() {
    let mut slot = ChampionSlot::new();
    slot.register_challenger(challenger_package())
        .expect("register");
    assert!(slot.register_challenger(challenger_package()).is_err());

    slot.withhold(&challenger_package(), Withheld::NoNew)
        .expect("withhold");
    assert!(slot.register_challenger(challenger_package()).is_err());
    assert_eq!(
        slot.state(&challenger_package()),
        Some(ChampionState::NoNew)
    );
}

/// Withholding moves a package; it never removes it.
#[test]
fn withholding_moves_a_package_without_deleting_it() {
    let mut slot = ChampionSlot::new();
    for (index, outcome) in [Withheld::NoNew, Withheld::Retired].into_iter().enumerate() {
        let pin = package(&format!("pkg-fail-{index}"), 'd');
        slot.register_challenger(pin.clone()).expect("register");
        slot.withhold(&pin, outcome).expect("withhold");
        assert_eq!(slot.state(&pin), Some(outcome.state()));
    }

    assert_eq!(slot.packages().count(), 2);
    assert_eq!(slot.challengers().count(), 0);
}

/// A champion that stops taking new entries leaves the slot without one, and
/// stays on the books with its pin.
#[test]
fn withholding_the_champion_empties_the_slot_without_losing_it() {
    let mut slot = ChampionSlot::with_champion(champion_package());

    slot.withhold(&champion_package(), Withheld::NoNew)
        .expect("withhold");

    assert_eq!(slot.champion(), None);
    assert_eq!(slot.state(&champion_package()), Some(ChampionState::NoNew));
    assert_eq!(slot.packages().count(), 1);
}

/// Withholding a package the slot has never seen is a wiring fault, not a
/// no-op.
#[test]
fn withholding_an_unknown_package_is_refused() {
    let mut slot = ChampionSlot::new();
    let refused = slot
        .withhold(&challenger_package(), Withheld::Retired)
        .expect_err("unknown");
    assert_eq!(
        refused,
        TrialError::UnknownChallenger {
            package: "pkg-W27".to_string(),
        }
    );
}

/// Successive promotions leave every earlier champion on the books as `NO_NEW`.
#[test]
fn every_superseded_champion_stays_in_the_slot() {
    let mut slot = ChampionSlot::with_champion(champion_package());
    slot.register_challenger(challenger_package())
        .expect("register first");
    slot.promote(&challenger_package(), &evidence(), PassSet::ALL)
        .expect("first promotion");

    let third = package("pkg-W31", 'c');
    slot.register_challenger(third.clone())
        .expect("register second");
    let mut third_parts = parts();
    third_parts.package = third.clone();
    let mut third_draft = draft("trial-third");
    third_draft.strategy_package = PackagePinWire {
        strategy_package_id: third.strategy_package_id().to_string(),
        package_hash: third.package_hash().to_string(),
        package_version: third.package_version().to_string(),
    };
    let third_spec = TrialSpec::try_from(third_draft).expect("third spec");
    third_parts.trial_lineage = vec![TrialSpecHash::derive(&third_spec)];
    third_parts.failed_siblings.clear();
    let mut registry = registry();
    registry.register(third_spec);
    let third_evidence =
        PromotionEvidence::new(third_parts, &registry, &ledger()).expect("third evidence");
    slot.promote(&third, &third_evidence, PassSet::ALL)
        .expect("second promotion");

    assert_eq!(slot.champion(), Some(&third));
    assert_eq!(
        slot.packages()
            .map(|(pin, state)| (pin.strategy_package_id().to_string(), state))
            .collect::<Vec<_>>(),
        vec![
            ("pkg-W19".to_string(), ChampionState::NoNew),
            ("pkg-W27".to_string(), ChampionState::NoNew),
            ("pkg-W31".to_string(), ChampionState::Champion),
        ]
    );
}

/// `PassSet::missing` is the §17 order, and `ALL` reports nothing missing.
#[test]
fn pass_set_reports_what_is_missing_in_contract_order() {
    assert!(PassSet::ALL.missing().is_empty());
    assert_eq!(
        PassSet::NONE.missing(),
        vec!["REPLAY", "VALIDATION", "UNTOUCHED", "SHADOW"]
    );
    assert_eq!(
        PassSet {
            replay: true,
            validation: false,
            untouched: true,
            shadow: false,
        }
        .missing(),
        vec!["VALIDATION", "SHADOW"]
    );
}

/// Arm codes are the same three strings `stock_execution` uses, and they parse
/// back.
#[test]
fn shadow_arm_codes_round_trip() {
    for arm in ShadowArm::ALL {
        assert_eq!(ShadowArm::from_code(arm.code()).expect("parse"), arm);
    }
    assert_eq!(
        ShadowArm::ALL.map(ShadowArm::code),
        ["IDEAL", "REALISTIC", "STRESSED"]
    );
    assert!(ShadowArm::from_code("PERFECT").is_err());
}
