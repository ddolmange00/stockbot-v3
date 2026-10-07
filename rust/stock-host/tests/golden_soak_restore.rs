//! Synthetic-window and real temporary-file drills; no actual five-day soak.
use std::collections::BTreeMap;

use sha2::{Digest, Sha256};
use stock_domain::time::Pit4;
use stock_execution::{
    BrokerOrderView, ExpectedOrder, FillProgress, LagBudget, OrderRecord, classify,
};
use stock_runtime::event::EventId;
use stock_runtime::release::ReleaseBundleIdentity;
use stock_runtime::replay::{ORDERING_RULE_V1, ReplayHashDraft, ReplayHashInput};
use stock_runtime::restore::*;
use stock_runtime::sla::MeasuredMetrics;
use stock_runtime::soak::*;
use stock_runtime::{
    CapitalOpening, DecisionTape, ReplayHash, StepItem, StepKind, TapeLink, TerminalAccounting,
};

#[path = "support/fault_soak.rs"]
mod support;
use support::{Scratch, evidence, order, ordering, release};

const MINUTE: u64 = 60_000_000_000;
const MIB: u64 = 1_048_576;

fn replay(record: &OrderRecord) -> DecisionTape {
    // Decision fingerprints are derived from the state actually read back.
    let fingerprint = hex::encode(Sha256::digest(serde_json::to_vec(record).unwrap()));
    // One chain of eight links, each caused by the one before it; only the
    // root reads the restored fact.
    let mut tape = DecisionTape::new();
    let mut parent = None;
    for (i, kind) in StepKind::ALL.iter().enumerate() {
        let item = StepItem::new(
            *kind,
            kind.code(),
            &fingerprint,
            ordering(i as u64 + 1),
            vec![],
        )
        .unwrap();
        let facts = if i == 0 {
            vec![EventId::new("restored-fact").unwrap()]
        } else {
            vec![]
        };
        let link = TapeLink::new(parent.take(), facts, item);
        parent = Some(link.link_id.clone());
        tape.push_link(link).unwrap();
    }
    tape.seal(
        TerminalAccounting::new(1_000, 0, 0, 0, 0, 0, 0).unwrap(),
        &CapitalOpening::new(1_000, 0, 0, 0).unwrap(),
    )
    .unwrap();
    tape
}

fn replay_hash(record: &OrderRecord, identity: &ReleaseBundleIdentity) -> ReplayHash {
    let state_hash = hex::encode(Sha256::digest(serde_json::to_vec(record).unwrap()));
    let input = ReplayHashInput::try_from(ReplayHashDraft {
        event_tape_ids: vec![EventId::new("restored-fact").unwrap()],
        semantic_fingerprint: state_hash.clone(),
        seed: 0,
        rng_algorithm_version: "fixture-deterministic-v1".into(),
        stream_partition_version: "fixture-single-stream-v1".into(),
        ordering_rule: ORDERING_RULE_V1,
        engine_build: identity.as_str().into(),
        release_bundle_id: Some(release().release_bundle_id().as_str().into()),
        numeric_mode: "fixture-integer-v1".into(),
        fill_model_version: "fixture-no-new-fills-v1".into(),
        cost_model_version: "fixture-zero-fees-v1".into(),
        corporate_action_revision: "fixture-no-actions-v1".into(),
        calendar_revision: "fixture-fixed-calendar-v1".into(),
        initial_account_state_hash: state_hash,
        adapter_capability_profile_hash: identity.as_str().into(),
        runtime_config_hash: identity.as_str().into(),
    })
    .unwrap();
    ReplayHash::derive(&input)
}

struct RestoreFixture {
    scratch: Scratch,
    identity: ReleaseBundleIdentity,
    bytes: Vec<u8>,
    restored: Vec<u8>,
    tape: DecisionTape,
    restored_tape: DecisionTape,
    replay_hash: ReplayHash,
    restored_replay_hash: ReplayHash,
    reconcile: RestoreReconcileObservation,
}

impl RestoreFixture {
    fn new() -> Self {
        let scratch = Scratch::new();
        let identity = release().identity();
        let record = order();
        let path = scratch.root.join("backup.sqlite");
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE fixture_state (release TEXT NOT NULL, body TEXT NOT NULL)")
            .unwrap();
        db.execute(
            "INSERT INTO fixture_state VALUES (?1, ?2)",
            rusqlite::params![identity.as_str(), serde_json::to_string(&record).unwrap()],
        )
        .unwrap();
        db.close().unwrap();
        let restored_path = scratch.root.join("restored/state.sqlite");
        std::fs::copy(&path, &restored_path).unwrap();
        let db = rusqlite::Connection::open_with_flags(
            &restored_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let (restored_identity, body): (String, String) = db
            .query_row("SELECT release, body FROM fixture_state", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .unwrap();
        assert_eq!(restored_identity, identity.as_str());
        let restored_record: OrderRecord = serde_json::from_str(&body).unwrap();
        let expected = ExpectedOrder::from_record(&restored_record, 1, 1).unwrap();
        let broker = BrokerOrderView::new(
            expected.key().clone(),
            record.state(),
            None,
            FillProgress::new(record.cumulative_filled(), record.remaining()).unwrap(),
            record.avg_fill_price(),
            Pit4::new(1, 1, 1, 1).unwrap(),
        )
        .unwrap();
        let finding = classify(
            Some(&expected),
            Some(&broker),
            LagBudget {
                now_ns: 1,
                query_attempts: 1,
                max_query_attempts: 3,
                max_missing_lag_ns: 10,
            },
        )
        .unwrap();
        assert!(finding.actions.is_empty(), "{finding:?}");
        Self {
            bytes: std::fs::read(path).unwrap(),
            restored: std::fs::read(restored_path).unwrap(),
            tape: replay(&record),
            restored_tape: replay(&restored_record),
            replay_hash: replay_hash(&record, &identity),
            restored_replay_hash: replay_hash(&restored_record, &identity),
            reconcile: RestoreReconcileObservation {
                release_identity: identity.clone(),
                expected_orders: 1,
                classified_orders: 1,
                unexplained_divergences: u64::from(finding.cause.is_some()),
                duplicate_orders: 0,
                evidence_refs: vec![evidence("fixture:mock-reconcile")],
            },
            scratch,
            identity,
        }
    }

    fn input(&self) -> RestoreDrillInput<'_> {
        RestoreDrillInput {
            scope: OfflineRestoreScope::new(
                self.scratch.root.clone(),
                self.scratch.root.join("restored"),
                evidence("fixture:temp-scope"),
            )
            .unwrap(),
            backup_generation: "backup-generation-1".into(),
            backup_release: self.identity.clone(),
            restored_release: self.identity.clone(),
            replay_release: self.identity.clone(),
            backup_sha256: hex::encode(Sha256::digest(&self.bytes)),
            backup_bytes: &self.bytes,
            restored_bytes: &self.restored,
            baseline_replay_hash: &self.replay_hash,
            restored_replay_hash: &self.restored_replay_hash,
            baseline_tape: &self.tape,
            restored_tape: &self.restored_tape,
            reconcile: self.reconcile.clone(),
            backup_evidence: evidence("fixture:backup-checksum"),
            replay_evidence: evidence("fixture:executed-replay"),
        }
    }

    fn report(&self) -> RestoreDrillReport {
        RestoreDrillReport::verify(&self.identity, self.input()).unwrap()
    }
}

fn spec(identity: ReleaseBundleIdentity) -> SoakSpec {
    SoakSpec {
        run_id: "synthetic-window".into(),
        release_identity: identity,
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
        .map(|p| (p, evidence(&format!("fixture:prerequisite:{p:?}"))))
        .collect(),
        measured: MeasuredMetrics::all(),
    }
}

fn samples(identity: &ReleaseBundleIdentity, count: usize) -> Vec<SoakSample> {
    (0..count)
        .map(|i| SoakSample {
            origin: SampleOrigin::OfflineFixture,
            run_id: "synthetic-window".into(),
            release_identity: identity.as_str().into(),
            host_fingerprint: "fixture-host".into(),
            boot_id: "fixture-boot".into(),
            sequence: i as u64,
            monotonic_ns: i as u64 * MINUTE,
            wall_time_ns: i as i64 * MINUTE as i64,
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
            evidence_refs: vec![format!("fixture:sample:{i}")],
        })
        .collect()
}

#[test]
fn temporary_sqlite_restore_replays_and_reconciles_the_same_release() {
    let fixture = RestoreFixture::new();
    let report = fixture.report();
    assert!(report.passed());
    assert_eq!(report.evidence_refs().len(), 4);
    report.verify_release(&fixture.identity).unwrap();
    assert!(
        report
            .verify_release(&ReleaseBundleIdentity::new("b".repeat(64)).unwrap())
            .is_err()
    );
}

#[test]
fn restore_rejects_foreign_release_on_every_evidence_axis() {
    let fixture = RestoreFixture::new();
    for axis in 0..4 {
        let mut input = fixture.input();
        let foreign = ReleaseBundleIdentity::new("b".repeat(64)).unwrap();
        match axis {
            0 => input.backup_release = foreign,
            1 => input.restored_release = foreign,
            2 => input.replay_release = foreign,
            _ => input.reconcile.release_identity = foreign,
        }
        assert_eq!(
            RestoreDrillReport::verify(&fixture.identity, input).unwrap_err(),
            RestoreError::ForeignRelease
        );
    }
}

#[test]
fn restore_checks_bytes_replay_and_reconcile_instead_of_accepting_labels() {
    let fixture = RestoreFixture::new();
    let mut corrupted = fixture.restored.clone();
    corrupted[0] ^= 1;
    let unsealed = DecisionTape::new();
    let mut input = fixture.input();
    input.restored_bytes = &corrupted;
    input.restored_tape = &unsealed;
    input.reconcile.classified_orders = 0;
    input.reconcile.duplicate_orders = 1;
    let report = RestoreDrillReport::verify(&fixture.identity, input).unwrap();
    assert_eq!(
        report.failures(),
        &[
            RestoreFailure::Checksum,
            RestoreFailure::Replay,
            RestoreFailure::Reconcile,
            RestoreFailure::DuplicateOrder
        ]
    );
    let mut input = fixture.input();
    input.reconcile.evidence_refs.clear();
    assert!(RestoreDrillReport::verify(&fixture.identity, input).is_err());
    let foreign_hash = ReplayHash::parse("b".repeat(64)).unwrap();
    let mut input = fixture.input();
    input.restored_replay_hash = &foreign_hash;
    assert_eq!(
        RestoreDrillReport::verify(&fixture.identity, input)
            .unwrap()
            .failures(),
        &[RestoreFailure::Replay]
    );
}

#[test]
fn restore_scope_refuses_escape_equal_and_relative_paths() {
    let fixture = Scratch::new();
    for path in [
        fixture.root.clone(),
        fixture.root.join("../foreign"),
        "relative/fixture".into(),
    ] {
        assert!(OfflineRestoreScope::new(fixture.root.clone(), path, evidence("scope")).is_err());
    }
}

#[test]
fn synthetic_five_day_report_is_explicitly_fixture_evidence() {
    let fixture = RestoreFixture::new();
    let rows = samples(&fixture.identity, (FIVE_DAYS_NS / MINUTE + 1) as usize);
    let report =
        SoakReport::reduce(spec(fixture.identity.clone()), &rows, &fixture.report()).unwrap();
    assert_eq!(report.result(), SoakResult::FixtureWindowSatisfied);
    assert_eq!(report.origin(), SampleOrigin::OfflineFixture);
    assert_eq!(report.elapsed_ns(), FIVE_DAYS_NS);
    let mut relabelled = spec(fixture.identity.clone());
    relabelled.origin = SampleOrigin::RecordedHost;
    assert!(SoakReport::reduce(relabelled, &rows, &fixture.report()).is_err());
    assert_eq!(report.rss().peak_bytes, 100 * MIB);
    assert_eq!(report.rss().slope_mib_per_hour, 0.0);
    assert!(
        report
            .verify_release(&ReleaseBundleIdentity::new("b".repeat(64)).unwrap())
            .is_err()
    );
    let report = SoakReport::reduce(
        spec(fixture.identity.clone()),
        &rows[..2],
        &fixture.report(),
    )
    .unwrap();
    assert_eq!(report.result(), SoakResult::Incomplete);
}

#[test]
fn regression_uses_all_samples_and_private_commit_and_retains_transient_peak() {
    let fixture = RestoreFixture::new();
    let mut rows = samples(&fixture.identity, 61);
    for (i, row) in rows.iter_mut().enumerate() {
        row.rss_bytes += i as u64 * MIB;
        row.private_commit_bytes += 2 * i as u64 * MIB;
    }
    let report =
        SoakReport::reduce(spec(fixture.identity.clone()), &rows, &fixture.report()).unwrap();
    assert!((report.rss().slope_mib_per_hour - 60.0).abs() < 1e-10);
    assert!((report.private_commit().slope_mib_per_hour - 120.0).abs() < 1e-10);
    assert_eq!(report.rss().p95_bytes, 157 * MIB);
    assert!(report.failures().contains(&SoakFailure::MemoryGrowth));
    let mut rows = samples(&fixture.identity, 20);
    rows[10].rss_bytes = 900 * MIB;
    let report =
        SoakReport::reduce(spec(fixture.identity.clone()), &rows, &fixture.report()).unwrap();
    assert_eq!(report.rss().peak_bytes, 900 * MIB);
    assert_eq!(report.rss().p95_bytes, 100 * MIB);
    assert_ne!(report.rss().slope_mib_per_hour, 0.0); // same endpoints do not imply zero slope
}

#[test]
fn missing_malformed_and_reset_counter_evidence_cannot_pass() {
    let fixture = RestoreFixture::new();
    let rows = samples(&fixture.identity, 3);
    for mutation in 0..11 {
        let mut bad = rows.clone();
        match mutation {
            0 => bad[1].evidence_refs.clear(),
            1 => bad[1].evidence_refs = vec![" ".into()],
            2 => bad[1].release_identity = "b".repeat(64),
            3 => bad[1].sequence = 100,
            4 => bad[1].monotonic_ns = 0,
            5 => bad[2].monotonic_ns = 10 * MINUTE,
            6 => bad[1].boot_id = "reboot".into(),
            7 => bad[1].counters.reconnects = 10,
            8 => bad[1].private_commit_bytes = 0,
            9 => bad[1].host_fingerprint = "foreign-host".into(),
            _ => bad[1].origin = SampleOrigin::RecordedHost,
        }
        assert!(
            SoakReport::reduce(spec(fixture.identity.clone()), &bad, &fixture.report()).is_err(),
            "mutation {mutation}"
        );
    }
    let mut json = serde_json::to_value(&rows[0]).unwrap();
    json.as_object_mut().unwrap().remove("private_commit_bytes");
    assert!(serde_json::from_value::<SoakSample>(json).is_err());
    let mut json = serde_json::to_value(&rows[0]).unwrap();
    json.as_object_mut().unwrap().remove("origin");
    assert!(serde_json::from_value::<SoakSample>(json).is_err());
    let mut json = serde_json::to_value(&rows[0]).unwrap();
    json["counters"]["duplicate_orders"] = (-1).into();
    assert!(serde_json::from_value::<SoakSample>(json).is_err());
    let mut declared = spec(fixture.identity.clone());
    declared.prerequisites = BTreeMap::new();
    assert!(SoakReport::reduce(declared, &rows, &fixture.report()).is_err());
}

#[test]
fn safety_incidents_restart_orphans_and_deadlines_force_reset() {
    let fixture = RestoreFixture::new();
    let mut rows = samples(&fixture.identity, 3);
    rows[1].orphan_count = 2; // last row is clean; the run is still unsafe
    rows[2].counters.pm_deadline_misses = 1;
    rows[2].counters.execution_deadline_misses = 1;
    rows[2].counters.restarts = 1;
    rows[2].counters.duplicate_orders = 1;
    rows[2].counters.reconcile_divergences = 1;
    rows[2].incidents.push(SoakIncident {
        id: "crash".into(),
        at_monotonic_ns: 2 * MINUTE,
        kind: SoakIncidentKind::ProcessCrash,
        evidence_refs: vec!["alert:crash".into()],
    });
    let report =
        SoakReport::reduce(spec(fixture.identity.clone()), &rows, &fixture.report()).unwrap();
    assert_eq!(report.result(), SoakResult::ResetRequired);
    assert_eq!(report.max_orphan_count(), 2);
    assert_eq!(report.counters(), &rows[2].counters);
    assert_eq!(report.incidents(), rows[2].incidents);
    assert!(report.evidence_refs().contains(&evidence("alert:crash")));
    for failure in [
        SoakFailure::Restart,
        SoakFailure::Orphan,
        SoakFailure::DuplicateOrder,
        SoakFailure::DeadlineBudget,
        SoakFailure::ReconcileDivergence,
        SoakFailure::Incident("crash".into()),
    ] {
        assert!(report.failures().contains(&failure));
    }
    rows[2].incidents[0].evidence_refs.clear();
    assert!(SoakReport::reduce(spec(fixture.identity.clone()), &rows, &fixture.report()).is_err());
}

#[test]
fn wall_clock_jumps_cannot_create_elapsed_soak_and_long_uptime_keeps_precision() {
    let fixture = RestoreFixture::new();
    let mut rows = samples(&fixture.identity, 3);
    for row in &mut rows {
        row.monotonic_ns += u64::MAX - 3 * MINUTE;
    }
    rows[1].wall_time_ns = FIVE_DAYS_NS as i64;
    rows[2].wall_time_ns = 0;
    rows[1].clock_healthy = false;
    let report =
        SoakReport::reduce(spec(fixture.identity.clone()), &rows, &fixture.report()).unwrap();
    assert_eq!(report.elapsed_ns(), 2 * MINUTE);
    assert_eq!(report.result(), SoakResult::ResetRequired);
    assert_eq!(report.rss().slope_mib_per_hour, 0.0);
}
