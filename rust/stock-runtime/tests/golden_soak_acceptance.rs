//! `IMP-90` soak acceptance against the metrics the collector actually produced
//! (`plan/impl/IMP-90-FAULT-SOAK.md` Acceptance and 금지: "metrics 없는데
//! 안정적이었다고 주장").
//!
//! A counted acceptance axis — duplicate orders, restarts, orphans, reconcile
//! divergences, the two deadline counts — reads zero whether nothing happened
//! or nothing was counting. The spec carries the collector's measured set, and
//! a window with an axis nobody counted is reported but never accepted: the
//! boundary is all six declared (accepted) against any one missing (not).
//!
//! The restore drill below is a pure offline fixture: fixed bytes, one sealed
//! tape, one replay hash. No file is opened.
use sha2::{Digest, Sha256};
use stock_domain::time::OrderingKey;
use stock_runtime::event::EventId;
use stock_runtime::release::{EvidenceRef, ReleaseBundleIdentity};
use stock_runtime::replay::{ORDERING_RULE_V1, ReplayHashDraft, ReplayHashInput};
use stock_runtime::restore::{
    OfflineRestoreScope, RestoreDrillInput, RestoreDrillReport, RestoreReconcileObservation,
};
use stock_runtime::sla::{MeasuredMetrics, SlaMetric};
use stock_runtime::soak::{
    COUNTED_ACCEPTANCE_AXES, FIVE_DAYS_NS, ResourceGauges, SampleOrigin, SemanticLatencies,
    SoakCounters, SoakPrerequisite, SoakReport, SoakResult, SoakSample, SoakSpec,
};
use stock_runtime::{
    CapitalOpening, DecisionTape, ReplayHash, StepItem, StepKind, TapeLink, TerminalAccounting,
};

const MINUTE: u64 = 60_000_000_000;
const MIB: u64 = 1_048_576;
const RUN: &str = "acceptance-window";
/// The bytes the fixture "backs up" and "restores".
const STATE: &[u8] = b"restored runtime state";

fn identity() -> ReleaseBundleIdentity {
    ReleaseBundleIdentity::new("a".repeat(64)).expect("64 hex")
}

fn evidence(value: &str) -> EvidenceRef {
    EvidenceRef::new(value).expect("evidence")
}

fn ordering(sequence: u64) -> OrderingKey {
    OrderingKey {
        engine_delivery_seq: sequence,
        priority_class: 2,
        source_seq: sequence,
        stable_id: format!("fixture-{sequence}"),
    }
}

fn fingerprint() -> String {
    hex::encode(Sha256::digest(STATE))
}

/// One chain of eight links, each caused by the one before it, sealed.
fn tape() -> DecisionTape {
    let mut tape = DecisionTape::new();
    let mut parent = None;
    for (index, kind) in StepKind::ALL.iter().enumerate() {
        let item = StepItem::new(
            *kind,
            kind.code(),
            fingerprint(),
            ordering(index as u64 + 1),
            vec![],
        )
        .expect("item");
        let facts = if index == 0 {
            vec![EventId::new("restored-fact").expect("event id")]
        } else {
            vec![]
        };
        let link = TapeLink::new(parent.take(), facts, item);
        parent = Some(link.link_id.clone());
        tape.push_link(link).expect("link");
    }
    tape.seal(
        TerminalAccounting::new(1_000, 0, 0, 0, 0, 0, 0).expect("terminal"),
        &CapitalOpening::new(1_000, 0, 0, 0).expect("opening"),
    )
    .expect("seal");
    tape
}

fn replay_hash() -> ReplayHash {
    let input = ReplayHashInput::try_from(ReplayHashDraft {
        event_tape_ids: vec![EventId::new("restored-fact").expect("event id")],
        semantic_fingerprint: fingerprint(),
        seed: 0,
        rng_algorithm_version: "fixture-deterministic-v1".into(),
        stream_partition_version: "fixture-single-stream-v1".into(),
        ordering_rule: ORDERING_RULE_V1,
        engine_build: identity().as_str().into(),
        release_bundle_id: Some("offline-fixture".into()),
        numeric_mode: "fixture-integer-v1".into(),
        fill_model_version: "fixture-no-new-fills-v1".into(),
        cost_model_version: "fixture-zero-fees-v1".into(),
        corporate_action_revision: "fixture-no-actions-v1".into(),
        calendar_revision: "fixture-fixed-calendar-v1".into(),
        initial_account_state_hash: fingerprint(),
        adapter_capability_profile_hash: identity().as_str().into(),
        runtime_config_hash: identity().as_str().into(),
    })
    .expect("replay hash input");
    ReplayHash::derive(&input)
}

/// A passing offline restore drill.
fn restore() -> RestoreDrillReport {
    let root = std::env::temp_dir().join("stock-runtime-soak-acceptance");
    let tape = tape();
    let hash = replay_hash();
    let report = RestoreDrillReport::verify(
        &identity(),
        RestoreDrillInput {
            scope: OfflineRestoreScope::new(
                root.clone(),
                root.join("restored"),
                evidence("fixture:temp-scope"),
            )
            .expect("scope"),
            backup_generation: "backup-generation-1".into(),
            backup_release: identity(),
            restored_release: identity(),
            replay_release: identity(),
            backup_sha256: fingerprint(),
            backup_bytes: STATE,
            restored_bytes: STATE,
            baseline_replay_hash: &hash,
            restored_replay_hash: &hash,
            baseline_tape: &tape,
            restored_tape: &tape,
            reconcile: RestoreReconcileObservation {
                release_identity: identity(),
                expected_orders: 1,
                classified_orders: 1,
                unexplained_divergences: 0,
                duplicate_orders: 0,
                evidence_refs: vec![evidence("fixture:mock-reconcile")],
            },
            backup_evidence: evidence("fixture:backup-checksum"),
            replay_evidence: evidence("fixture:executed-replay"),
        },
    )
    .expect("restore drill");
    assert!(report.passed(), "the fixture drill passes");
    report
}

fn spec(measured: MeasuredMetrics) -> SoakSpec {
    SoakSpec {
        run_id: RUN.into(),
        release_identity: identity(),
        host_fingerprint: "fixture-host".into(),
        boot_id: "fixture-boot".into(),
        origin: SampleOrigin::OfflineFixture,
        pm_deadline_budget: 0,
        execution_deadline_budget: 0,
        max_memory_slope_mib_per_hour: 0.1,
        max_rss_bytes: 1_000 * MIB,
        max_private_commit_bytes: 1_000 * MIB,
        prerequisites: [
            SoakPrerequisite::FaultSuite,
            SoakPrerequisite::ResourceBenchmark,
            SoakPrerequisite::LegacyPathOff,
            SoakPrerequisite::MetricsAndAlerts,
            SoakPrerequisite::LogRetention,
            SoakPrerequisite::RestartRecovery,
        ]
        .into_iter()
        .map(|prerequisite| {
            (
                prerequisite,
                evidence(&format!("fixture:prerequisite:{prerequisite:?}")),
            )
        })
        .collect(),
        measured,
    }
}

fn samples(count: u64) -> Vec<SoakSample> {
    (0..count)
        .map(|index| SoakSample {
            origin: SampleOrigin::OfflineFixture,
            run_id: RUN.into(),
            release_identity: identity().as_str().into(),
            host_fingerprint: "fixture-host".into(),
            boot_id: "fixture-boot".into(),
            sequence: index,
            monotonic_ns: index * MINUTE,
            wall_time_ns: index as i64 * MINUTE as i64,
            clock_healthy: true,
            rss_bytes: 100 * MIB,
            private_commit_bytes: 200 * MIB,
            gauges: ResourceGauges::default(),
            semantic: SemanticLatencies::UNOBSERVED,
            counters: SoakCounters::default(),
            throughput: None,
            stages: None,
            orphan_count: 0,
            incidents: vec![],
            evidence_refs: vec![format!("fixture:sample:{index}")],
        })
        .collect()
}

/// A full five-day window.
fn five_days() -> Vec<SoakSample> {
    samples(FIVE_DAYS_NS / MINUTE + 1)
}

/// Every counted acceptance axis declared measured, and nothing else.
fn counted() -> MeasuredMetrics {
    COUNTED_ACCEPTANCE_AXES
        .into_iter()
        .fold(MeasuredMetrics::none(), MeasuredMetrics::with)
}

/// The six axes, named exactly.
#[test]
fn the_counted_acceptance_axes_are_the_six_zero_tolerance_counts() {
    assert_eq!(
        COUNTED_ACCEPTANCE_AXES,
        [
            SlaMetric::DuplicateOrders,
            SlaMetric::Restarts,
            SlaMetric::OrphanCount,
            SlaMetric::ReconcileDivergences,
            SlaMetric::PmDeadlineMisses,
            SlaMetric::ExecutionDeadlineMisses,
        ]
    );
    assert_eq!(spec(counted()).unmeasured_axes(), Vec::<SlaMetric>::new());
    assert_eq!(
        spec(MeasuredMetrics::none()).unmeasured_axes(),
        COUNTED_ACCEPTANCE_AXES.to_vec()
    );
    // Gauges are not acceptance axes: declaring them changes nothing here.
    assert_eq!(
        spec(MeasuredMetrics::none().with(SlaMetric::RssBytes)).unmeasured_axes(),
        COUNTED_ACCEPTANCE_AXES.to_vec()
    );
}

/// All six declared: a clean five-day window is accepted. Any one missing —
/// each in turn — and the same window is reported but not accepted, with the
/// missing axis named.
#[test]
fn a_zero_nobody_counted_cannot_be_accepted() {
    let window = five_days();
    let accepted = SoakReport::reduce(spec(counted()), &window, &restore()).expect("reduce");
    assert_eq!(accepted.result(), SoakResult::FixtureWindowSatisfied);
    assert!(accepted.unmeasured().is_empty());

    for missing in COUNTED_ACCEPTANCE_AXES {
        let declared = COUNTED_ACCEPTANCE_AXES
            .into_iter()
            .filter(|metric| *metric != missing)
            .fold(MeasuredMetrics::none(), MeasuredMetrics::with);
        let report = SoakReport::reduce(spec(declared), &window, &restore()).expect("reduce");
        assert_eq!(report.result(), SoakResult::NotMeasured, "{missing:?}");
        assert_eq!(report.unmeasured(), &[missing]);
        assert!(
            report.failures().is_empty(),
            "nothing failed; it was not counted"
        );
    }

    // The collector that exists today counts none of them.
    let report =
        SoakReport::reduce(spec(MeasuredMetrics::none()), &window, &restore()).expect("reduce");
    assert_eq!(report.result(), SoakResult::NotMeasured);
    assert_eq!(report.unmeasured(), &COUNTED_ACCEPTANCE_AXES);
}

/// A failure outranks an unmeasured axis — a positive count is evidence
/// whoever declared it — and an unmeasured axis outranks a short window,
/// because more days cannot make it acceptable.
#[test]
fn a_failure_outranks_an_unmeasured_axis_which_outranks_a_short_window() {
    let mut window = five_days();
    let last = window.len() - 1;
    window[last].counters.duplicate_orders = 1;
    let report =
        SoakReport::reduce(spec(MeasuredMetrics::none()), &window, &restore()).expect("reduce");
    assert_eq!(report.result(), SoakResult::ResetRequired);
    assert_eq!(report.unmeasured(), &COUNTED_ACCEPTANCE_AXES);

    let short = samples(3);
    let unmeasured =
        SoakReport::reduce(spec(MeasuredMetrics::none()), &short, &restore()).expect("reduce");
    assert_eq!(unmeasured.result(), SoakResult::NotMeasured);
    let counted_short = SoakReport::reduce(spec(counted()), &short, &restore()).expect("reduce");
    assert_eq!(counted_short.result(), SoakResult::Incomplete);
}
