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
//! own types (`supervisor::health`), naming this test process as the runtime;
//! execd's document carries execd's own serialized snapshot. The supervisor's
//! orphan judgement itself runs against real processes in `tests/stockctl.rs`.

#[path = "support/world.rs"]
mod world;

use stock_domain::sqlite::LeasePolicy;
use stock_host::execution::ExecutionPlan;
use stock_host::observability::{
    DUPLICATE_PRODUCER, EXECUTION_DEADLINE_PRODUCER, ORPHAN_PRODUCER, PM_DEADLINE_PRODUCER,
    RESTARTS_PRODUCER, STAGE_INTENT_TO_EXECD_EVENT, STAGE_INTENT_TO_FILL, Sampler,
};
use stock_host::supervisor::health::{self, ChildHealth, ChildMeta};
use stock_position::{OrderId, Purpose, Side};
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

const EXECD_PID: u32 = 4_102;

/// The supervisor's documents for a platform whose runtime is this process,
/// with execd restarted `execd_restarts` times, the supervisor's orphan
/// reading `orphan_count` (`None` = it could not judge one) and execd's own
/// last snapshot, as the supervisor republishes it.
fn supervised(
    dir: &std::path::Path,
    execd_restarts: u64,
    orphan_count: Option<u64>,
    execd: &stock_host::service::Snapshot,
) {
    supervised_execd(dir, execd_restarts, orphan_count, EXECD_PID, execd);
}

/// [`supervised`], with execd running as process `execd_pid`.
fn supervised_execd(
    dir: &std::path::Path,
    execd_restarts: u64,
    orphan_count: Option<u64>,
    execd_pid: u32,
    execd: &stock_host::service::Snapshot,
) {
    let child = |pid: u32, restarts_total: u64| ChildMeta {
        supervisor_pid: SUPERVISOR_PID,
        pid: Some(pid),
        start_time_ns: Some(1_700_000_000_000_000_000 + i64::from(pid)),
        running: true,
        restarts_total: Some(restarts_total),
        ..ChildMeta::default()
    };
    for (service, file, meta, snapshot) in [
        (
            "STOCK_RUNTIME",
            "stock-runtime.json",
            child(std::process::id(), 0),
            None,
        ),
        (
            "STOCK_EXECD",
            "stock-execd.json",
            child(execd_pid, execd_restarts),
            Some(serde_json::to_value(execd).unwrap()),
        ),
    ] {
        let document = ChildHealth {
            service: service.into(),
            supervisor: meta,
            snapshot,
        };
        health::publish(dir, file, &serde_json::to_vec(&document).unwrap()).unwrap();
    }
    let supervisor = serde_json::json!({
        "pid": SUPERVISOR_PID,
        "services": ["STOCK_RUNTIME", "STOCK_EXECD"],
        "orphan_count": orphan_count,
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

/// The axis no code detects: never a pass, never a zero.
fn assert_no_detector(report: &SlaReport) {
    let verdict = find(report, SlaMetric::UniverseScanLatencyNs);
    assert_eq!(verdict.status, SlaStatus::NotMeasured, "{verdict:?}");
    assert_eq!(verdict.gap, Some(SlaGap::NoProducer), "{verdict:?}");
    assert_eq!(verdict.observed, None, "{verdict:?}");
    assert_eq!(verdict.producer, None, "{verdict:?}");
}

/// Presents the broker naming `intent`'s order under a second, different
/// order id — the shape a duplicate order takes once it reaches execd: a
/// reconciliation listing that states the intent with another broker id.
/// Returns what `reconcile_execution` answered.
fn present_second_broker_id(world: &mut World, intent: &str) -> Result<(), String> {
    let held = world.local_qty();
    let mut orders = world.mirror();
    let order = orders
        .iter_mut()
        .find(|order| order.intent_id == intent)
        .expect("the intent is on the broker's list");
    order.broker_order_id = OrderId::new(format!("{}-DUP", order.broker_order_id)).unwrap();
    let observation = world.observation(ACCOUNT_KR, held, orders);
    let now = world.tick();
    world
        .execd()
        .reconcile_execution(observation, now)
        .map_err(|error| error.to_string())
}

/// Fault fixture: a `PM_PROTECTION` fallback exit, a broker answer the
/// runtime's book disagrees with, a restarted execd, a child a previous
/// supervisor left that is still running, and a second broker order for one
/// intent. Each breaks its zero budget, measured, with its producer named.
#[test]
fn every_wired_axis_registers_its_breach() {
    let health_dir = world::Temp::new();
    let mut world = World::new();
    world.initialize(&kr());
    let clean = world.execd().snapshot();
    supervised(&health_dir.0, 1, Some(1), &clean);
    let mut sampler = sampler(&health_dir.0);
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
            K::Execd,
            "SELECT count(*) FROM execution_truth WHERE state='DIVERGED_UNKNOWN'"
        ),
        1,
        "execd judged the answer divergent (its truth is its own, FIX-1025 A11)"
    );

    // The broker names the entry under a second order id. The reducer's
    // refusal is unchanged — the reconciliation fails and the book keeps the
    // first id — and execd counted the second order before refusing it.
    let original = world.broker_order_id("i-open");
    let refused = present_second_broker_id(&mut world, "i-open");
    assert!(
        refused.is_err(),
        "the second id is still refused: {refused:?}"
    );
    assert_eq!(
        world.broker_order_id("i-open"),
        original,
        "never re-pointed"
    );
    assert_eq!(world.execd().tally_mut().duplicate_orders(), 1);
    assert_eq!(world.runtime().tally_mut().duplicate_orders(), 0);
    let execd = world.execd().snapshot();
    assert_eq!(execd.duplicate_orders, 1, "execd publishes its count");
    supervised(&health_dir.0, 1, Some(1), &execd);

    let report = report(&mut world, &mut sampler, &[first]);
    for (metric, observed, producer) in [
        (SlaMetric::PmDeadlineMisses, 1, PM_DEADLINE_PRODUCER),
        (SlaMetric::Restarts, 1, RESTARTS_PRODUCER),
        (SlaMetric::OrphanCount, 1, ORPHAN_PRODUCER),
        (SlaMetric::DuplicateOrders, 1, DUPLICATE_PRODUCER),
    ] {
        let verdict = find(&report, metric);
        assert_eq!(verdict.status, SlaStatus::Fail, "{verdict:?}");
        assert_eq!(verdict.observed, Some(observed), "{verdict:?}");
        assert_eq!(verdict.budget, Some(0), "the budget is the canon's");
        // The restart preceded the first sample and counts no higher; the
        // counts rose in the last interval, and the orphan is still there.
        assert_eq!(
            verdict.latest_breach,
            metric != SlaMetric::Restarts,
            "{verdict:?}"
        );
        assert_eq!(verdict.producer.as_deref(), Some(producer), "{verdict:?}");
    }
    // FIX-1025 A11: the runtime sees no broker-truth verdict, so its divergence
    // count is a gap, not a reading.
    let divergences = find(&report, SlaMetric::ReconcileDivergences);
    assert_eq!(
        divergences.status,
        SlaStatus::NotMeasured,
        "{divergences:?}"
    );
    assert_eq!(divergences.observed, None, "{divergences:?}");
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
    let mut world = World::new();
    world.initialize(&kr());
    let clean = world.execd().snapshot();
    supervised(&health_dir.0, 0, Some(0), &clean);
    let mut sampler = sampler(&health_dir.0);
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
            K::Execd,
            "SELECT count(*) FROM execution_truth WHERE state='DIVERGED_UNKNOWN'"
        ),
        0
    );
    // Every order the runtime received was named once, under one id, on both
    // sides of the link.
    assert_eq!(world.runtime().tally_mut().duplicate_orders(), 0);
    let execd = world.execd().snapshot();
    assert_eq!(execd.duplicate_orders, 0);
    supervised(&health_dir.0, 0, Some(0), &execd);

    let report = report(&mut world, &mut sampler, &[first]);
    for (metric, producer) in [
        (SlaMetric::PmDeadlineMisses, PM_DEADLINE_PRODUCER),
        (SlaMetric::Restarts, RESTARTS_PRODUCER),
        (SlaMetric::OrphanCount, ORPHAN_PRODUCER),
        (SlaMetric::DuplicateOrders, DUPLICATE_PRODUCER),
        (
            SlaMetric::ExecutionDeadlineMisses,
            EXECUTION_DEADLINE_PRODUCER,
        ),
    ] {
        let verdict = find(&report, metric);
        assert_eq!(verdict.status, SlaStatus::Pass, "{verdict:?}");
        assert_eq!(verdict.observed, Some(0), "{verdict:?}");
        assert_eq!(verdict.gap, None, "{verdict:?}");
        assert_eq!(verdict.producer.as_deref(), Some(producer), "{verdict:?}");
    }
    // FIX-1025 A11: the runtime sees no broker-truth verdict, so its divergence
    // count is a gap, not a reading.
    let divergences = find(&report, SlaMetric::ReconcileDivergences);
    assert_eq!(
        divergences.status,
        SlaStatus::NotMeasured,
        "{divergences:?}"
    );
    assert_eq!(divergences.observed, None, "{divergences:?}");
    assert_no_detector(&report);
    let throughput = report.throughput.as_ref().expect("counted");
    assert_eq!(throughput.run_total.intents, 2, "{throughput:?}");
}

/// A divergence is one per episode: the same disagreement restated is not a
/// second one, an agreeing answer ends the episode, and the next disagreement
/// counts again. A replayed frame is not an event.
#[test]
#[ignore = "FIX-1025 A11: execd sends the runtime no broker-truth frame, so the runtime's             divergence count has no producer; the count moves to execd with the lead's             observability wiring"]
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
    let execd = world.execd().snapshot();
    supervised(&health_dir.0, 3, Some(2), &execd);
    let runtime = health_dir.0.join("health").join("stock-runtime.json");
    let mut document: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&runtime).unwrap()).unwrap();
    document["supervisor"]["pid"] = 1.into();
    std::fs::write(&runtime, serde_json::to_vec(&document).unwrap()).unwrap();
    let now = world.tick();
    sampler.observe(now, &snapshot, 100).expect("a sample");
    for metric in [
        SlaMetric::Restarts,
        SlaMetric::OrphanCount,
        SlaMetric::DuplicateOrders,
    ] {
        assert!(!sampler.measured().contains(metric), "{}", metric.code());
    }
}

/// The supervisor's orphan reading is a reading, not a count: it is what the
/// latest sample saw, it goes back to zero when the leftover is gone, and a
/// supervisor that could not judge a leftover (`null`) or predates the field
/// takes the axis out rather than offering a zero.
#[test]
fn an_orphan_reading_is_the_latest_and_unknown_is_not_zero() {
    let health_dir = world::Temp::new();
    let mut world = World::new();
    world.initialize(&kr());
    let execd = world.execd().snapshot();
    let mut sampler = sampler(&health_dir.0);
    let mut sample = |world: &mut World, orphans: Option<u64>| {
        supervised(&health_dir.0, 0, orphans, &execd);
        first_sample(world, &mut sampler)
    };
    let one = sample(&mut world, Some(1));
    assert_eq!(one.orphan_count, 1);
    let gone = sample(&mut world, Some(0));
    assert_eq!(gone.orphan_count, 0, "the leftover exited");
    let unknown = sample(&mut world, None);
    assert_eq!(unknown.orphan_count, 0, "a structural zero beside a gap");
    assert!(
        unknown
            .incidents
            .iter()
            .any(|incident| incident.id.contains("orphan_count")),
        "{:?}",
        unknown.incidents
    );
    assert!(!sampler.measured().contains(SlaMetric::OrphanCount));
    let report = evaluate_with_producers(
        &[one, gone, unknown],
        &SlaBudget::v3(),
        &sampler.measured(),
        &sampler.producers(),
        world.now().unix_ns,
    )
    .unwrap();
    let verdict = find(&report, SlaMetric::OrphanCount);
    assert_eq!(verdict.status, SlaStatus::NotMeasured, "{verdict:?}");
    assert_eq!(verdict.gap, Some(SlaGap::NoProducer), "{verdict:?}");
}

/// Execd counts from zero after a restart: what the execd before it counted
/// is kept, so a restart never erases a duplicate order from the run.
#[test]
fn a_restarted_execd_does_not_erase_a_duplicate_order() {
    let health_dir = world::Temp::new();
    let mut world = World::new();
    world.initialize(&kr());
    let mut entry = ScriptAdapter::filling("F-IN");
    world.buy("W01", "i-open", "lot-1", 10, &mut entry, 10);
    let mut sampler = sampler(&health_dir.0);
    let refused = present_second_broker_id(&mut world, "i-open");
    assert!(refused.is_err(), "{refused:?}");
    let counted = world.execd().snapshot();
    assert_eq!(counted.duplicate_orders, 1);
    supervised_execd(&health_dir.0, 0, Some(0), EXECD_PID, &counted);
    let before = first_sample(&mut world, &mut sampler);
    assert_eq!(before.counters.duplicate_orders, 1);

    // A new execd process, with a count of its own that starts at zero.
    let mut restarted = serde_json::to_value(&counted).unwrap();
    restarted["duplicate_orders"] = 0.into();
    let document = ChildHealth {
        service: "STOCK_EXECD".into(),
        supervisor: ChildMeta {
            supervisor_pid: SUPERVISOR_PID,
            pid: Some(EXECD_PID + 1),
            start_time_ns: Some(1_700_000_000_000_000_999),
            running: true,
            restarts_total: Some(1),
            ..ChildMeta::default()
        },
        snapshot: Some(restarted),
    };
    health::publish(
        &health_dir.0,
        "stock-execd.json",
        &serde_json::to_vec(&document).unwrap(),
    )
    .unwrap();
    let after = first_sample(&mut world, &mut sampler);
    assert_eq!(
        after.counters.duplicate_orders, 1,
        "kept across the restart"
    );
    assert!(sampler.measured().contains(SlaMetric::DuplicateOrders));
}

/// The intent `intent` committed for a 10-share BUY of `lot`. execd drives it
/// at once (its preflight sees a fresh reconcile) and its ACK and fill reach
/// the runtime `delay_ns` later on the engine clock (`None` = execd never
/// drives it, so no answer comes).
fn buy_answered_after(world: &mut World, intent: &str, lot: &str, delay_ns: Option<i64>, seq: u64) {
    let held = world.local_qty();
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, held, orders);
    let revision = world.account_revision(ACCOUNT_KR);
    let mut adapter = ScriptAdapter::filling(&format!("F-{intent}"));
    let plan = plan(
        "W01",
        intent,
        lot,
        &kr(),
        Side::Buy,
        10,
        Purpose::Add,
        revision,
        adapter.position_revision,
        seq,
    );
    let id = world.submit(plan).unwrap();
    world.pump();
    let Some(delay_ns) = delay_ns else {
        return;
    };
    world.drive(&id, &mut adapter).unwrap();
    world.step += delay_ns;
    world.pump();
}

/// OPS-15 execution deadline (owner decision 2026-10-08): the recorded order
/// intent to the broker's ACK, 5 s. An answer within it is no miss; an ACK
/// received 6 s after the commit is one, and so is an intent with no answer
/// 5 s after its commit — counted by the sweep, without waiting for an
/// event, and never again when its answer comes. The verdict is a FAIL
/// against the zero budget, the count observed and its producer named.
#[test]
fn a_late_or_missing_ack_misses_the_execution_deadline() {
    let health_dir = world::Temp::new();
    // A lease and heartbeat long enough for the engine clock to jump seconds
    // (missed heartbeats self-fence the writer).
    let lease = LeasePolicy::new(600_000_000_000, 100_000_000_000, 5_000);
    let mut world = World::with_lease(lease.unwrap());
    world.initialize(&kr());
    let clean = world.execd().snapshot();
    supervised(&health_dir.0, 0, Some(0), &clean);
    let mut sampler = sampler(&health_dir.0);
    let first = first_sample(&mut world, &mut sampler);

    buy_answered_after(&mut world, "i-prompt", "lot-1", Some(4_000_000_000), 10);
    assert_eq!(
        world.runtime().tally_mut().execution_deadline_misses(),
        0,
        "4 s is in time"
    );
    buy_answered_after(&mut world, "i-late", "lot-2", Some(6_000_000_000), 20);
    assert_eq!(
        world.runtime().tally_mut().execution_deadline_misses(),
        1,
        "6 s is late"
    );

    // No answer at all: a miss once 5 s have passed, at the sweep.
    buy_answered_after(&mut world, "i-silent", "lot-3", None, 30);
    let now = world.now().monotonic_ns;
    world
        .runtime()
        .tally_mut()
        .sweep_execution_deadlines(now + 4_000_000_000);
    assert_eq!(
        world.runtime().tally_mut().execution_deadline_misses(),
        1,
        "not yet"
    );
    world.step += 6_000_000_000;
    let now = world.now().monotonic_ns;
    world.runtime().tally_mut().sweep_execution_deadlines(now);
    world
        .runtime()
        .tally_mut()
        .sweep_execution_deadlines(now + 1);
    assert_eq!(
        world.runtime().tally_mut().execution_deadline_misses(),
        2,
        "once"
    );

    let execd = world.execd().snapshot();
    supervised(&health_dir.0, 0, Some(0), &execd);
    let report = report(&mut world, &mut sampler, &[first]);
    let verdict = find(&report, SlaMetric::ExecutionDeadlineMisses);
    assert_eq!(verdict.status, SlaStatus::Fail, "{verdict:?}");
    assert_eq!(verdict.observed, Some(2), "{verdict:?}");
    assert_eq!(verdict.budget, Some(0), "{verdict:?}");
    assert_eq!(
        verdict.producer.as_deref(),
        Some(EXECUTION_DEADLINE_PRODUCER),
        "{verdict:?}"
    );
}
