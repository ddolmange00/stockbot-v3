//! OPS-15 safety counters with a producer (stage-1 readiness §4.5): each axis
//! the runtime can decide is counted where it is decided, and the SLA report
//! shows a measured value and its producer — a breach in a fault fixture, a
//! measured zero in a clean one. The axes with no detector stay
//! `NOT_MEASURED`/`NO_PRODUCER` in both.
//!
//! The runtime and execd are the in-process two-service world
//! (`support/world.rs`): plans are committed through `HostService`, execd
//! drives them with scripted broker answers, and every frame crosses as the
//! transport would carry it. The supervisor's documents are written with its
//! own types (`supervisor::health`), naming this test process as the runtime.

#[path = "support/world.rs"]
mod world;

use stock_host::execution::ExecutionPlan;
use stock_host::observability::{
    PM_DEADLINE_PRODUCER, RECONCILE_PRODUCER, RESTARTS_PRODUCER, STAGE_INTENT_TO_EXECD_EVENT,
    STAGE_INTENT_TO_FILL, Sampler,
};
use stock_host::supervisor::health::{self, ChildHealth, ChildMeta};
use stock_position::{Purpose, Side};
use stock_runtime::event::EventId;
use stock_runtime::lifecycle::ServiceKind as K;
use stock_runtime::sla::{
    SlaBudget, SlaGap, SlaMetric, SlaReport, SlaStatus, SlaVerdict, evaluate_with_producers,
};
use stock_runtime::soak::SoakSample;
use stock_runtime::tape::{DecisionStep, StepItem, StepKind};
use world::*;

const SUPERVISOR_PID: u32 = 4_100;

/// The decision prefix of a PM exit whose `ENTRY_PM_INTENT` is `pm_id` — the
/// shape `composition::manage` gives every PM decision.
fn pm_decision(pm_id: &str) -> DecisionStep {
    let item = |kind: StepKind, id: String, seq: u64| {
        StepItem::new(kind, id, "c".repeat(64), ordering(seq), Vec::new()).unwrap()
    };
    DecisionStep::new(
        vec![EventId::new(format!("fact-{pm_id}")).unwrap()],
        vec![
            item(StepKind::CandidateTransition, format!("cand-{pm_id}"), 1),
            item(StepKind::ScenarioRevision, format!("scn-{pm_id}"), 2),
            item(StepKind::EntryPmIntent, pm_id.to_string(), 3),
        ],
    )
    .unwrap()
}

/// `World::sell`, with the PM decision a protective exit is committed under.
fn protective_exit(world: &mut World, intent: &str, pm_id: &str, adapter: &mut ScriptAdapter) {
    let held = world.local_qty();
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, held, orders);
    let revision = world.account_revision(ACCOUNT_KR);
    let mut exit: ExecutionPlan = plan(
        "W01",
        intent,
        "lot-1",
        &kr(),
        Side::Sell,
        held,
        Purpose::ProtectiveExit,
        revision,
        adapter.position_revision,
        30,
    );
    exit.decision = pm_decision(pm_id);
    let id = world.submit(exit).unwrap();
    world.pump();
    world.drive(&id, adapter).unwrap();
    world.pump();
}

/// The supervisor's documents for a platform whose runtime is this process,
/// with execd restarted `execd_restarts` times.
fn supervised(dir: &std::path::Path, execd_restarts: u64) {
    let child = |pid: u32, restarts_total: u64| ChildMeta {
        supervisor_pid: SUPERVISOR_PID,
        pid: Some(pid),
        running: true,
        restarts_total: Some(restarts_total),
        ..ChildMeta::default()
    };
    for (service, file, meta) in [
        (
            "STOCK_RUNTIME",
            "stock-runtime.json",
            child(std::process::id(), 0),
        ),
        (
            "STOCK_EXECD",
            "stock-execd.json",
            child(4_102, execd_restarts),
        ),
    ] {
        let document = ChildHealth {
            service: service.into(),
            supervisor: meta,
            snapshot: None,
        };
        health::publish(dir, file, &serde_json::to_vec(&document).unwrap()).unwrap();
    }
    let supervisor = serde_json::json!({
        "pid": SUPERVISOR_PID,
        "services": ["STOCK_RUNTIME", "STOCK_EXECD"],
    });
    health::publish(
        dir,
        "stockctl.json",
        &serde_json::to_vec(&supervisor).unwrap(),
    )
    .unwrap();
}

/// Two samples around everything `world` did, the runtime's tally absorbed
/// before each, judged under the budget the executable evaluates.
fn report(world: &mut World, sampler: &mut Sampler, before: &[SoakSample]) -> SlaReport {
    let mut window = before.to_vec();
    sampler.absorb_host(world.runtime().tally_mut());
    let now = world.tick();
    let snapshot = world.runtime().snapshot();
    window.push(sampler.observe(now, &snapshot, 100).expect("a sample"));
    evaluate_with_producers(
        &window,
        &SlaBudget::v3(),
        &sampler.measured(),
        &sampler.producers(),
        now.unix_ns,
    )
    .unwrap()
}

fn first_sample(world: &mut World, sampler: &mut Sampler) -> SoakSample {
    sampler.absorb_host(world.runtime().tally_mut());
    let now = world.tick();
    let snapshot = world.runtime().snapshot();
    sampler.observe(now, &snapshot, 100).expect("a sample")
}

fn find(report: &SlaReport, metric: SlaMetric) -> &SlaVerdict {
    report
        .verdicts
        .iter()
        .find(|verdict| verdict.metric == metric)
        .unwrap()
}

fn sampler(dir: &std::path::Path) -> Sampler {
    Sampler::new(
        dir,
        "safety-run",
        "a".repeat(64).as_str(),
        "test-host",
        "boot",
        1,
    )
    .unwrap()
}

/// The axes no code in this process detects: never a pass, never a zero.
fn assert_no_detector(report: &SlaReport) {
    for metric in [
        SlaMetric::DuplicateOrders,
        SlaMetric::OrphanCount,
        SlaMetric::ExecutionDeadlineMisses,
        SlaMetric::UniverseScanLatencyNs,
    ] {
        let verdict = find(report, metric);
        assert_eq!(verdict.status, SlaStatus::NotMeasured, "{verdict:?}");
        assert_eq!(verdict.gap, Some(SlaGap::NoProducer), "{verdict:?}");
        assert_eq!(verdict.observed, None, "{verdict:?}");
        assert_eq!(verdict.producer, None, "{verdict:?}");
    }
}

/// Fault fixture: a `PM_PROTECTION` fallback exit, a broker answer the
/// runtime's book disagrees with, and a restarted execd. Each breaks its zero
/// budget, measured, with its producer named.
#[test]
fn every_wired_axis_registers_its_breach() {
    let health_dir = world::Temp::new();
    supervised(&health_dir.0, 1);
    let mut world = World::new();
    let mut sampler = sampler(&health_dir.0);
    world.initialize(&kr());
    let first = first_sample(&mut world, &mut sampler);

    let mut entry = ScriptAdapter::filling("F-IN");
    world.buy("W01", "i-open", "lot-1", 10, &mut entry, 10);
    let mut exit = ScriptAdapter::filling("F-OUT");
    protective_exit(
        &mut world,
        "i-fallback",
        "pm:lot-1:PROTECTION_DEADLINE:1700000000000000042",
        &mut exit,
    );
    assert_eq!(world.local_qty(), 0, "the fallback exit filled");
    // The broker says five shares are held; the runtime's book holds none.
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, 5, orders);
    assert_eq!(
        world.count(
            K::Runtime,
            "SELECT count(*) FROM execution_truth WHERE state='DIVERGED_UNKNOWN'"
        ),
        1,
        "the runtime judged the answer divergent"
    );

    let report = report(&mut world, &mut sampler, &[first]);
    for (metric, observed, producer) in [
        (SlaMetric::PmDeadlineMisses, 1, PM_DEADLINE_PRODUCER),
        (SlaMetric::ReconcileDivergences, 1, RECONCILE_PRODUCER),
        (SlaMetric::Restarts, 1, RESTARTS_PRODUCER),
    ] {
        let verdict = find(&report, metric);
        assert_eq!(verdict.status, SlaStatus::Fail, "{verdict:?}");
        assert_eq!(verdict.observed, Some(observed), "{verdict:?}");
        assert_eq!(verdict.budget, Some(0), "the budget is the canon's");
        // The restart preceded the first sample; the other two rose in the
        // last interval.
        assert_eq!(
            verdict.latest_breach,
            metric != SlaMetric::Restarts,
            "{verdict:?}"
        );
        assert_eq!(verdict.producer.as_deref(), Some(producer), "{verdict:?}");
    }
    assert_no_detector(&report);

    // Work counts and the execution trace came from the same commits.
    let throughput = report.throughput.as_ref().expect("counted");
    assert_eq!(throughput.run_total.decisions, 2, "{throughput:?}");
    assert_eq!(throughput.run_total.intents, 2, "{throughput:?}");
    assert_eq!(throughput.run_total.fills, 2, "{throughput:?}");
    assert_eq!(throughput.window.fills, 2, "{throughput:?}");
    let stages = report.stages.as_ref().expect("timed");
    for stage in [STAGE_INTENT_TO_EXECD_EVENT, STAGE_INTENT_TO_FILL] {
        let timed = stages.iter().find(|timed| timed.stage == stage);
        assert_eq!(timed.map(|timed| timed.observations), Some(2), "{stages:?}");
    }
}

/// Clean fixture: an ordinary protective stop, a broker that agrees, a
/// platform nothing restarted. Each wired axis is a measured zero with its
/// producer — a PASS that was counted.
#[test]
fn every_wired_axis_reports_a_measured_zero() {
    let health_dir = world::Temp::new();
    supervised(&health_dir.0, 0);
    let mut world = World::new();
    let mut sampler = sampler(&health_dir.0);
    world.initialize(&kr());
    let first = first_sample(&mut world, &mut sampler);

    let mut entry = ScriptAdapter::filling("F-IN");
    world.buy("W01", "i-open", "lot-1", 10, &mut entry, 10);
    let mut exit = ScriptAdapter::filling("F-OUT");
    protective_exit(
        &mut world,
        "i-stop",
        "pm:lot-1:PROTECTIVE_STOP:1700000000000000042",
        &mut exit,
    );
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, 0, orders);
    assert_eq!(
        world.count(
            K::Runtime,
            "SELECT count(*) FROM execution_truth WHERE state='DIVERGED_UNKNOWN'"
        ),
        0
    );

    let report = report(&mut world, &mut sampler, &[first]);
    for (metric, producer) in [
        (SlaMetric::PmDeadlineMisses, PM_DEADLINE_PRODUCER),
        (SlaMetric::ReconcileDivergences, RECONCILE_PRODUCER),
        (SlaMetric::Restarts, RESTARTS_PRODUCER),
    ] {
        let verdict = find(&report, metric);
        assert_eq!(verdict.status, SlaStatus::Pass, "{verdict:?}");
        assert_eq!(verdict.observed, Some(0), "{verdict:?}");
        assert_eq!(verdict.gap, None, "{verdict:?}");
        assert_eq!(verdict.producer.as_deref(), Some(producer), "{verdict:?}");
    }
    assert_no_detector(&report);
    let throughput = report.throughput.as_ref().expect("counted");
    assert_eq!(throughput.run_total.intents, 2, "{throughput:?}");
}

/// A divergence is one per episode: the same disagreement restated is not a
/// second one, an agreeing answer ends the episode, and the next disagreement
/// counts again. A replayed frame is not an event.
#[test]
fn a_divergence_counts_once_per_episode() {
    let mut world = World::new();
    world.initialize(&kr());
    let mut entry = ScriptAdapter::filling("F-IN");
    world.buy("W01", "i-open", "lot-1", 10, &mut entry, 10);
    let count = |world: &mut World| world.runtime().tally_mut().reconcile_divergences();
    let fills = |world: &mut World| world.runtime().tally_mut().throughput().fills;
    assert_eq!(count(&mut world), 0);
    assert_eq!(fills(&mut world), 1);

    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, 3, orders.clone());
    assert_eq!(count(&mut world), 1);
    world.reconcile(ACCOUNT_KR, 4, orders.clone());
    assert_eq!(count(&mut world), 1, "still the same episode");
    world.reconcile(ACCOUNT_KR, 10, orders.clone());
    assert_eq!(count(&mut world), 1, "matched: the episode ends");
    world.reconcile(ACCOUNT_KR, 7, orders);
    assert_eq!(count(&mut world), 2, "a new episode");

    // A restarted runtime replays nothing it acknowledged, and starts its own
    // run: the carried-over divergence is the new run's first episode.
    world.restart_runtime();
    world.pump();
    assert_eq!(fills(&mut world), 0, "no replayed fill is a new fill");
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, 7, orders);
    assert_eq!(count(&mut world), 1);
}

/// Without the supervisor's documents naming this process, and without a
/// tally absorbed, nothing is declared: the counts stay `NO_PRODUCER`.
#[test]
fn an_unwired_sampler_declares_no_counter() {
    let health_dir = world::Temp::new();
    let mut sampler = sampler(&health_dir.0);
    let mut world = World::new();
    let now = world.tick();
    let snapshot = world.runtime().snapshot();
    let first = sampler.observe(now, &snapshot, 100).expect("a sample");
    assert_eq!(first.throughput, None, "not counted is null, not zero");
    for metric in [
        SlaMetric::PmDeadlineMisses,
        SlaMetric::ReconcileDivergences,
        SlaMetric::Restarts,
    ] {
        assert!(!sampler.measured().contains(metric), "{}", metric.code());
    }
    for axis in [
        "restarts",
        "pm_deadline_misses",
        "duplicate_orders",
        "execution_deadline_misses",
    ] {
        assert!(
            first
                .incidents
                .iter()
                .any(|incident| incident.id.contains(axis)),
            "{axis}: {:?}",
            first.incidents
        );
    }
    // A supervisor document about another process is not this platform's.
    supervised(&health_dir.0, 3);
    let runtime = health_dir.0.join("health").join("stock-runtime.json");
    let mut document: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&runtime).unwrap()).unwrap();
    document["supervisor"]["pid"] = 1.into();
    std::fs::write(&runtime, serde_json::to_vec(&document).unwrap()).unwrap();
    let now = world.tick();
    sampler.observe(now, &snapshot, 100).expect("a sample");
    assert!(!sampler.measured().contains(SlaMetric::Restarts));
}
