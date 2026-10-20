use std::collections::{BTreeMap, BTreeSet};

use chrono::DateTime;
use serde_json::json;
use stock_domain::{
    exec_mode::ExecutionMode as Mode, market::MarketId as Market, numeric::Fixed, quality::Quality,
    time::Clock,
};
use stock_host::{composition::*, service::Time};
use stock_provider::orchestrator::{
    fault_profile::FaultKind,
    registry::{ProviderId, ProviderRegistry},
};
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_strategy::registry::capability::CapabilityId;
use stock_stream::facts::NormalizedFact;

#[path = "support/world.rs"]
mod world;

const NS: i64 = 1_000_000_000;
fn instant(s: &str) -> i64 {
    DateTime::parse_from_rfc3339(s)
        .unwrap()
        .timestamp_nanos_opt()
        .unwrap()
}
fn start() -> i64 {
    instant("2026-09-22T01:00:00Z")
}
fn now(offset: i64) -> Time {
    Time {
        unix_ns: start() + offset,
        monotonic_ns: offset,
    }
}
fn provider(s: &str) -> ProviderId {
    ProviderId::new(s).unwrap()
}

fn document(mode: Mode) -> BootDocument {
    let route = |id: &str, primary: &str, fallback: Vec<&str>| {
        json!({
            "capability":id,"primary":primary,"fallback":fallback,"semantic_equivalence":"EXACT",
            "timestamp_semantics":"exchange_event_time","revision_policy":"append_revision","unit":"KRW",
            "class":"NEW_ENTRY","budget_priority":"REQUIRED_LIVE_TRUTH"
        })
    };
    let budget = json!({"req_per_sec":100,"concurrent":10,"daily_quota":100000,"monthly_quota":1000000,
        "monthly_cost_cap":{"raw":0,"scale":0},"cost_per_request":{"raw":0,"scale":0}});
    let registry = json!({"route":[route("kr-bars","KIS_WS",vec!["KIS_REST"]),route("kr-sector","SEC_EDGAR",vec![]),
        route("us-bars","US_FEED",vec![])],"budget":{"KIS_WS":budget,"KIS_REST":budget,"SEC_EDGAR":budget,"US_FEED":budget}});
    let row = json!({"auth":"KEYED","hysteresis_n":2,"requires_resync":true});
    let profile = json!({"provider":{"KIS_WS":row,"KIS_REST":row,"SEC_EDGAR":row,"US_FEED":row}});
    let calendar = CalendarInput {
        kr: KrCalendarInput {
            session_hours: Default::default(),
            provisional_days: Default::default(),
            revision: "kr-fixture-v1".into(),
            start: "2026-01-01".parse().unwrap(),
            end: "2026-12-31".parse().unwrap(),
            open_days: BTreeSet::from([
                "2026-09-22".parse().unwrap(),
                "2026-09-23".parse().unwrap(),
            ]),
        },
        us_revision: "nyse-fixture-v1".into(),
        us: None,
    };
    let binding = |route: &str, capability: &str, market| CapabilityBinding {
        route: route.into(),
        capability: capability.into(),
        market,
        freshness_ns: 10 * NS,
        freshness_clock: Clock::Event,
        conflict_tolerance: Fixed::new(0, 0).unwrap(),
    };
    BootDocument {
        runtime: RuntimeConfigSnapshot {
            schema: CONFIG_SCHEMA.into(),
            mode,
            provider_registry_hash: ProviderRegistry::from_json(&registry.to_string())
                .unwrap()
                .config_hash()
                .unwrap(),
            fault_profile_hash: digest(&serde_json::to_vec(&profile).unwrap()),
            calendar_hash: digest(&serde_json::to_vec(&calendar).unwrap()),
            session_revision: session_revision(),
            bindings: vec![
                binding("kr-bars", "OHLCV.S1", Market::Kr),
                binding("kr-sector", "SECTOR_RS.MAP", Market::Kr),
                binding("us-bars", "OHLCV.S1", Market::Us),
            ],
            common_required: vec!["kr-bars".into()],
            queue_capacity: 4,
            clock_tolerance_ns: NS,
        },
        provider_registry: registry,
        fault_profile: profile,
        calendar,
    }
}
fn boot(doc: &BootDocument) -> BootInputs {
    let bytes = serde_json::to_vec(doc).unwrap();
    BootInputs::load(&bytes, &digest(&bytes)).unwrap()
}
fn runtime() -> RuntimeComposition {
    RuntimeComposition::new(boot(&document(Mode::LiveDryRun)), now(0)).unwrap()
}
fn fact(route: &str, source: &str, t: i64, price: i64) -> NormalizedFact {
    NormalizedFact {
        provider: provider(source),
        route: route.into(),
        instrument: "KRX:005930".into(),
        market: Market::Kr,
        occurred_at_ns: start() + t,
        available_at_ns: start() + t,
        ingested_at_ns: start() + t,
        revision: 0,
        quality: Quality::Healthy,
        values: BTreeMap::from([("close".into(), Fixed::new(price, 0).unwrap())]),
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    }
}
/// One fact whose three source clocks are stated separately, so a test can say
/// "published late" or "delivered late" instead of collapsing both into `t`.
fn pit_fact(
    route: &str,
    source: &str,
    occurred: i64,
    available: i64,
    ingested: i64,
    price: i64,
    revision: u32,
) -> NormalizedFact {
    NormalizedFact {
        provider: provider(source),
        route: route.into(),
        instrument: "KRX:005930".into(),
        market: Market::Kr,
        occurred_at_ns: start() + occurred,
        available_at_ns: start() + available,
        ingested_at_ns: start() + ingested,
        revision,
        quality: Quality::Healthy,
        values: BTreeMap::from([("close".into(), Fixed::new(price, 0).unwrap())]),
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    }
}

/// The same boot document, with the optional disclosure-style route aged on
/// `sector_clock` instead of event time.
fn document_with(sector_clock: Clock) -> BootDocument {
    let mut doc = document(Mode::LiveDryRun);
    for binding in &mut doc.runtime.bindings {
        if binding.route == "kr-sector" {
            binding.freshness_clock = sector_clock;
        }
    }
    doc
}

/// Replays a recorded input journal on a fresh composition and returns the
/// evidence it produced: every drained view, plus the lane view as of each
/// record so that inputs which drain nothing (a conflict resolution) are still
/// compared.
fn replay(doc: &BootDocument, journal: &[RecordedInput]) -> Vec<String> {
    let mut rt = RuntimeComposition::new(boot(doc), now(0)).unwrap();
    let mut evidence = Vec::new();
    for record in journal {
        rt.apply(record.input.clone(), record.now).unwrap();
        for view in rt.drain(record.now).unwrap() {
            evidence.push(view.semantic_fingerprint().unwrap());
        }
        evidence.push(
            rt.view(Market::Kr, "KRX:005930", 0, record.now.unix_ns)
                .unwrap()
                .semantic_fingerprint()
                .unwrap(),
        );
    }
    evidence
}

fn recorded(input: RuntimeInput, t: i64) -> RecordedInput {
    RecordedInput { now: now(t), input }
}

/// Applies one input to a live composition and appends it to the journal, so
/// the journal is exactly what that run consumed rather than a second script.
fn play(
    rt: &mut RuntimeComposition,
    journal: &mut Vec<RecordedInput>,
    input: RuntimeInput,
    t: i64,
) {
    rt.apply(input.clone(), now(t)).unwrap();
    rt.drain(now(t)).unwrap();
    journal.push(recorded(input, t));
}

fn send(rt: &mut RuntimeComposition, f: NormalizedFact, t: i64) {
    assert!(matches!(rt.enqueue(f, now(t)).unwrap(), Admission::Queued));
    rt.drain(now(t)).unwrap();
}
fn quality(rt: &RuntimeComposition, id: &str, t: i64) -> Quality {
    rt.view(Market::Kr, "KRX:005930", 0, start() + t)
        .unwrap()
        .capabilities[&CapabilityId(id.into())]
        .quality
}

fn saved_lanes(rt: &RuntimeComposition) -> Vec<TruthLaneCheckpoint> {
    ["kr-bars", "kr-sector"]
        .into_iter()
        .filter_map(|route| rt.lane_checkpoint(route, "KRX:005930").unwrap())
        .collect()
}

fn truth_hash(rt: &RuntimeComposition, t: i64) -> String {
    rt.view(Market::Kr, "KRX:005930", 0, start() + t)
        .unwrap()
        .semantic_fingerprint()
        .unwrap()
}

#[test]
fn lane_checkpoint_resumes_observation_fault_reconnect_and_conflict_phases() {
    for phase in 0..7 {
        let mut uninterrupted = runtime();
        send(&mut uninterrupted, fact("kr-bars", "KIS_WS", 1, 100), 1);
        send(&mut uninterrupted, fact("kr-sector", "SEC_EDGAR", 1, 10), 1);
        if phase > 0 {
            send(&mut uninterrupted, fact("kr-bars", "KIS_WS", 2, 101), 2);
            send(&mut uninterrupted, fact("kr-sector", "SEC_EDGAR", 2, 11), 2);
        }
        match phase {
            2 => uninterrupted
                .provider_fault(&provider("KIS_WS"), FaultKind::Timeout, now(3))
                .unwrap(),
            3 => uninterrupted
                .reconnect(&provider("KIS_WS"), now(3))
                .unwrap(),
            4 => {
                uninterrupted
                    .reconnect(&provider("KIS_WS"), now(3))
                    .unwrap();
                uninterrupted
                    .resync_complete(&provider("KIS_WS"), now(4))
                    .unwrap();
                send(&mut uninterrupted, fact("kr-bars", "KIS_WS", 5, 102), 5);
            }
            5 => {
                send(&mut uninterrupted, fact("kr-bars", "KIS_REST", 3, 100), 3);
                send(&mut uninterrupted, fact("kr-bars", "KIS_WS", 3, 101), 3);
            }
            6 => uninterrupted.tick(now(11 * NS)).unwrap(),
            _ => {}
        }
        let captured = uninterrupted.clock();
        let rows: Vec<TruthLaneCheckpoint> =
            serde_json::from_slice(&serde_json::to_vec(&saved_lanes(&uninterrupted)).unwrap())
                .unwrap();
        let mut restored =
            RuntimeComposition::new(boot(&document(Mode::LiveDryRun)), captured).unwrap();
        restored
            .restore_lane_checkpoints(&rows, uninterrupted.checkpoint_delivery_watermark())
            .unwrap();
        assert_eq!(saved_lanes(&restored), rows, "phase {phase}");
        let offset = captured.unix_ns - start();
        assert_eq!(
            truth_hash(&restored, offset),
            truth_hash(&uninterrupted, offset),
            "phase {phase}"
        );
        for increment in 1..=3 {
            let t = offset + increment;
            let f = fact("kr-bars", "KIS_WS", t, 103 + increment);
            send(&mut uninterrupted, f.clone(), t);
            send(&mut restored, f, t);
            assert_eq!(
                truth_hash(&restored, t),
                truth_hash(&uninterrupted, t),
                "phase {phase}, next {increment}"
            );
        }
    }
}

#[test]
fn malformed_lane_batch_cannot_partially_restore_observations() {
    let mut source = runtime();
    for t in 1..=2 {
        send(&mut source, fact("kr-bars", "KIS_WS", t, 100), t);
        send(&mut source, fact("kr-sector", "SEC_EDGAR", t, 10), t);
    }
    let good = serde_json::to_value(saved_lanes(&source)).unwrap();
    for kind in 0..5 {
        let mut bad = good.clone();
        match kind {
            0 => {
                let duplicate = bad[0].clone();
                bad.as_array_mut().unwrap().push(duplicate);
            }
            1 => bad[1]["semantic_config_hash"] = json!("a".repeat(64)),
            2 => bad[1]["samples"][0]["instrument"] = json!("KRX:FOREIGN"),
            3 => bad[1]["observations"]["KIS_WS"] = json!(100),
            4 => bad[1]["samples"][0]["ingested_at_ns"] = json!(start() + 100),
            _ => unreachable!(),
        }
        let rows: Vec<TruthLaneCheckpoint> = serde_json::from_value(bad).unwrap();
        let mut destination =
            RuntimeComposition::new(boot(&document(Mode::LiveDryRun)), now(2)).unwrap();
        let before = truth_hash(&destination, 2);
        assert!(
            destination
                .restore_lane_checkpoints(&rows, source.checkpoint_delivery_watermark())
                .is_err(),
            "kind {kind}"
        );
        assert_eq!(truth_hash(&destination, 2), before);
        assert_eq!(destination.checkpoint_delivery_watermark(), 1);
        assert!(saved_lanes(&destination).is_empty());
    }
}

#[test]
fn delta_acknowledgement_keeps_new_faults_and_only_writes_changed_lanes() {
    let mut rt = runtime();
    send(&mut rt, fact("kr-bars", "KIS_WS", 1, 100), 1);
    send(&mut rt, fact("kr-sector", "SEC_EDGAR", 1, 10), 1);
    let first = rt.truth_checkpoint_delta().unwrap();
    assert_eq!(first.lanes().len(), 2);
    rt.provider_fault(&provider("KIS_WS"), FaultKind::Timeout, now(1))
        .unwrap();
    rt.acknowledge_truth_checkpoint(&first).unwrap();
    let fault = rt.truth_checkpoint_delta().unwrap();
    assert_eq!(fault.lanes().len(), 1);
    assert_eq!(fault.lanes()[0].route(), "kr-bars");
    rt.acknowledge_truth_checkpoint(&fault).unwrap();
    assert!(rt.truth_checkpoint_delta().unwrap().lanes().is_empty());
    send(&mut rt, fact("kr-bars", "KIS_WS", 2, 101), 2);
    rt.acknowledge_truth_checkpoint(&first).unwrap();
    assert_eq!(rt.truth_checkpoint_delta().unwrap().lanes().len(), 1);
    let current = rt.truth_checkpoint_delta().unwrap();
    rt.acknowledge_truth_checkpoint(&current).unwrap();
    send(&mut rt, fact("kr-bars", "KIS_WS", 2, 101), 3);
    assert!(
        rt.truth_checkpoint_delta().unwrap().lanes().is_empty(),
        "duplicate is not a new observation"
    );
}

#[test]
fn future_coverage_is_projected_at_receipt_and_does_not_invent_a_provider_lane() {
    let mut rt = runtime();
    let mark = CoveredSession {
        instrument: "KRX:005930".into(),
        occurred_at_ns: start() + 1,
        available_at_ns: start() + 2,
        ingested_at_ns: start() + 5,
    };
    rt.cover("kr-bars", std::slice::from_ref(&mark)).unwrap();
    assert!(rt.truth_checkpoint_delta().unwrap().lanes().is_empty());
    rt.tick(now(4)).unwrap();
    assert!(rt.truth_checkpoint_delta().unwrap().lanes().is_empty());
    rt.tick(now(5)).unwrap();
    let delta = rt.truth_checkpoint_delta().unwrap();
    assert_eq!(delta.lanes().len(), 1);
    let rows = delta.lanes().to_vec();
    let mut restored = RuntimeComposition::new(boot(&document(Mode::LiveDryRun)), now(5)).unwrap();
    restored.restore_lane_checkpoints(&rows, 1).unwrap();
    assert_eq!(saved_lanes(&restored), rows);
    assert_eq!(quality(&restored, "OHLCV.S1", 5), Quality::Missing);
    assert!(
        restored
            .with_derived_facts(&[])
            .err()
            .unwrap()
            .to_string()
            .contains("before the first input")
    );
    rt.acknowledge_truth_checkpoint(&delta).unwrap();
    rt.cover("kr-bars", &[mark]).unwrap();
    assert!(rt.truth_checkpoint_delta().unwrap().lanes().is_empty());
}

fn projection_tick(rt: &RuntimeComposition, seq: u64) -> stock_host::execution::TickCommit {
    stock_host::execution::TickCommit {
        tick_seq: seq,
        journal: vec![json!({"checkpoint_fixture":seq})],
        truth_checkpoint: Some(rt.truth_checkpoint_delta().unwrap()),
        ..Default::default()
    }
}

fn projection_document() -> BootDocument {
    let mut doc = document(Mode::LiveDryRun);
    doc.calendar.kr.start = "2023-01-01".parse().unwrap();
    doc.calendar.kr.end = "2023-12-31".parse().unwrap();
    doc.calendar.kr.open_days =
        BTreeSet::from(["2023-11-14".parse().unwrap(), "2023-11-15".parse().unwrap()]);
    doc.runtime.calendar_hash = digest(&serde_json::to_vec(&doc.calendar).unwrap());
    doc
}

fn projection_runtime(world: &world::World) -> RuntimeComposition {
    RuntimeComposition::new(boot(&projection_document()), world.now()).unwrap()
}

fn projection_send(
    world: &mut world::World,
    rt: &mut RuntimeComposition,
    route: &str,
    source: &str,
    price: i64,
) -> NormalizedFact {
    let at = world.tick();
    let mut f = fact(route, source, 0, price);
    f.occurred_at_ns = at.unix_ns;
    f.available_at_ns = at.unix_ns;
    f.ingested_at_ns = at.unix_ns;
    assert!(matches!(
        rt.enqueue(f.clone(), at).unwrap(),
        Admission::Queued
    ));
    rt.drain(at).unwrap();
    f
}

fn projection_hash(rt: &RuntimeComposition, at: Time) -> String {
    rt.view(Market::Kr, "KRX:005930", 0, at.unix_ns)
        .unwrap()
        .semantic_fingerprint()
        .unwrap()
}

#[test]
fn durable_projection_updates_only_changed_rows_and_restores_the_next_observation() {
    use stock_host::execution::CrashPoint;
    use stock_runtime::lifecycle::ServiceKind;
    let mut world = world::World::new();
    assert!(world.runtime().truth_checkpoint().unwrap().is_none());
    let mut rt = projection_runtime(&world);
    for t in 1..=2 {
        projection_send(&mut world, &mut rt, "kr-bars", "KIS_WS", 100 + t);
        projection_send(&mut world, &mut rt, "kr-sector", "SEC_EDGAR", 10 + t);
    }
    let first = projection_tick(&rt, 1);
    let at = world.now();
    world
        .runtime()
        .commit_tick(first.clone(), Mode::Shadow, at, CrashPoint::None)
        .unwrap();
    rt.acknowledge_truth_checkpoint(first.truth_checkpoint.as_ref().unwrap())
        .unwrap();
    projection_send(&mut world, &mut rt, "kr-bars", "KIS_WS", 105);
    let second = projection_tick(&rt, 2);
    assert_eq!(second.truth_checkpoint.as_ref().unwrap().lanes().len(), 1);
    let at = world.now();
    let receipt = world
        .runtime()
        .commit_tick(second.clone(), Mode::Shadow, at, CrashPoint::None)
        .unwrap();
    let stored = world.runtime().truth_checkpoint().unwrap().unwrap();
    assert_eq!(stored.journal_seq, *receipt.journal_seqs.last().unwrap());
    assert_eq!(
        stored.lanes,
        saved_lanes(&rt)
            .into_iter()
            .map(|row| {
                // Untouched rows keep their original capture, as an incremental store must.
                if row.route() == "kr-sector" {
                    first.truth_checkpoint.as_ref().unwrap().lanes()[1].clone()
                } else {
                    row
                }
            })
            .collect::<Vec<_>>()
    );
    let unchanged: i64 = world
        .db(ServiceKind::Runtime)
        .query_row(
            "SELECT tick_seq FROM truth_checkpoint_lane WHERE route='kr-sector'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(unchanged, 1);
    world.restart_runtime();
    assert_eq!(world.runtime().truth_checkpoint().unwrap().unwrap(), stored);
    let mut restored = projection_runtime(&world);
    restored.restore_truth_projection(&stored).unwrap();
    assert_eq!(
        projection_hash(&restored, world.now()),
        projection_hash(&rt, world.now())
    );
    for t in 4..=6 {
        let f = projection_send(&mut world, &mut rt, "kr-bars", "KIS_WS", 100 + t);
        restored.enqueue(f, world.now()).unwrap();
        restored.drain(world.now()).unwrap();
        assert_eq!(
            projection_hash(&restored, world.now()),
            projection_hash(&rt, world.now())
        );
    }
}

#[test]
fn checkpoint_and_journal_rollback_and_retry_as_one_tick() {
    use stock_host::execution::CrashPoint;
    let mut world = world::World::new();
    let mut rt = projection_runtime(&world);
    projection_send(&mut world, &mut rt, "kr-bars", "KIS_WS", 100);
    let tick = projection_tick(&rt, 1);
    let at = world.now();
    assert!(
        world
            .runtime()
            .commit_tick(tick.clone(), Mode::Shadow, at, CrashPoint::BeforeCommit)
            .is_err()
    );
    world.restart_runtime();
    assert!(world.runtime().truth_checkpoint().unwrap().is_none());
    assert!(
        world
            .runtime()
            .runner_journal(0, 0, 1024)
            .unwrap()
            .is_empty()
    );
    let at = world.now();
    assert!(
        world
            .runtime()
            .commit_tick(tick.clone(), Mode::Shadow, at, CrashPoint::AfterCommit)
            .is_err()
    );
    world.restart_runtime();
    let before = world.runtime().truth_checkpoint().unwrap().unwrap();
    let at = world.now();
    let replayed = world
        .runtime()
        .commit_tick(tick, Mode::Shadow, at, CrashPoint::None)
        .unwrap();
    assert!(replayed.replayed);
    assert_eq!(world.runtime().truth_checkpoint().unwrap().unwrap(), before);
    assert_eq!(world.runtime().runner_journal(0, 0, 1024).unwrap().len(), 1);
}

#[test]
fn malformed_checkpoint_is_a_read_only_refusal_and_corrupt_storage_is_not_truth() {
    use stock_host::execution::CrashPoint;
    use stock_runtime::lifecycle::ServiceKind;
    for corruption in 0..3 {
        let mut world = world::World::new();
        let mut rt = projection_runtime(&world);
        projection_send(&mut world, &mut rt, "kr-bars", "KIS_WS", 100);
        let good = projection_tick(&rt, 1);
        let mut bad = good.clone();
        let mut json = serde_json::to_value(bad.truth_checkpoint.take().unwrap()).unwrap();
        json["captured_at_ns"] = json!(start() + 100);
        bad.truth_checkpoint = Some(serde_json::from_value(json).unwrap());
        let at = world.now();
        assert!(
            world
                .runtime()
                .commit_tick(bad, Mode::Shadow, at, CrashPoint::None)
                .is_err()
        );
        assert!(
            world
                .runtime()
                .runner_journal(0, 0, 1024)
                .unwrap()
                .is_empty()
        );
        world
            .runtime()
            .commit_tick(good, Mode::Shadow, at, CrashPoint::None)
            .unwrap();
        let conn = world.db(ServiceKind::Runtime);
        match corruption {
            0 => conn
                .execute(
                    "UPDATE truth_checkpoint_lane SET checkpoint_digest=?1",
                    ["a".repeat(64)],
                )
                .unwrap(),
            1 => conn
                .execute("DELETE FROM truth_checkpoint_lane", [])
                .unwrap(),
            2 => conn
                .execute("UPDATE truth_checkpoint_header SET lane_count=99", [])
                .unwrap(),
            _ => unreachable!(),
        };
        assert!(
            world.runtime().truth_checkpoint().is_err(),
            "corruption {corruption}"
        );
    }
}

#[test]
fn checkpoint_keeps_the_latched_clock_protection() {
    use stock_host::execution::CrashPoint;
    let mut world = world::World::new();
    let mut rt = projection_runtime(&world);
    projection_send(&mut world, &mut rt, "kr-bars", "KIS_WS", 100);
    let at = world.tick();
    assert!(
        rt.tick(Time {
            unix_ns: at.unix_ns,
            monotonic_ns: at.monotonic_ns + 100 * NS
        })
        .is_err()
    );
    world
        .runtime()
        .commit_tick(projection_tick(&rt, 1), Mode::Shadow, at, CrashPoint::None)
        .unwrap();
    let saved = world.runtime().truth_checkpoint().unwrap().unwrap();
    let mut restored = projection_runtime(&world);
    restored.restore_truth_projection(&saved).unwrap();
    assert!(!restored.clock_healthy());
    assert!(restored.tick(world.tick()).is_err());
    assert!(!restored.clock_healthy());
}

#[test]
fn checkpoint_preserves_backpressure_until_an_actual_later_delivery_recovers_it() {
    let mut doc = document(Mode::LiveDryRun);
    doc.runtime.queue_capacity = 1;
    let mut rt = RuntimeComposition::new(boot(&doc), now(0)).unwrap();
    for t in 1..=2 {
        send(&mut rt, fact("kr-bars", "KIS_WS", t, 100), t);
    }
    rt.enqueue(fact("kr-bars", "KIS_WS", 3, 101), now(3))
        .unwrap();
    let rejected = rt
        .enqueue(fact("kr-bars", "KIS_WS", 4, 102), now(4))
        .unwrap();
    assert!(matches!(rejected, Admission::Backpressured(_)));
    assert!(
        rt.truth_checkpoint_delta().is_err(),
        "an undrained queue is not a checkpoint"
    );
    rt.drain(now(4)).unwrap();
    let rows = saved_lanes(&rt);
    let mut restored = RuntimeComposition::new(boot(&doc), now(4)).unwrap();
    restored
        .restore_lane_checkpoints(&rows, rt.checkpoint_delivery_watermark())
        .unwrap();
    assert_eq!(truth_hash(&restored, 4), truth_hash(&rt, 4));
    assert_ne!(quality(&restored, "OHLCV.S1", 4), Quality::Healthy);
    for t in 5..=7 {
        let f = fact("kr-bars", "KIS_WS", t, 100 + t);
        send(&mut rt, f.clone(), t);
        send(&mut restored, f, t);
        assert_eq!(truth_hash(&restored, t), truth_hash(&rt, t));
    }
    assert_eq!(quality(&restored, "OHLCV.S1", 7), Quality::Healthy);
}

#[test]
fn changing_checkpoint_configuration_starts_a_new_projection_epoch() {
    use stock_host::execution::CrashPoint;
    let mut world = world::World::new();
    let mut rt = projection_runtime(&world);
    projection_send(&mut world, &mut rt, "kr-bars", "KIS_WS", 100);
    projection_send(&mut world, &mut rt, "kr-sector", "SEC_EDGAR", 10);
    let first = projection_tick(&rt, 1);
    let at = world.now();
    world
        .runtime()
        .commit_tick(first.clone(), Mode::Shadow, at, CrashPoint::None)
        .unwrap();
    let mut doc = projection_document();
    doc.runtime.clock_tolerance_ns = 2 * NS;
    let mut changed = RuntimeComposition::new(boot(&doc), world.now()).unwrap();
    projection_send(&mut world, &mut changed, "kr-bars", "KIS_WS", 101);
    let tick = stock_host::execution::TickCommit {
        tick_seq: 2,
        journal: vec![json!({"new_configuration":true})],
        truth_checkpoint: Some(changed.truth_checkpoint_delta().unwrap()),
        ..Default::default()
    };
    let at = world.tick();
    world
        .runtime()
        .commit_tick(tick, Mode::Shadow, at, CrashPoint::None)
        .unwrap();
    let stored = world.runtime().truth_checkpoint().unwrap().unwrap();
    assert_eq!(stored.lanes.len(), 1);
    assert_eq!(stored.lanes[0].route(), "kr-bars");
    let mut fresh = projection_runtime(&world);
    assert!(fresh.restore_truth_projection(&stored).is_err());
    assert!(saved_lanes(&fresh).is_empty());
    assert_eq!(fresh.checkpoint_delivery_watermark(), 1);
}

#[test]
fn boot_requires_exact_complete_pins_and_known_capabilities() {
    let doc = document(Mode::LiveDryRun);
    let bytes = serde_json::to_vec(&doc).unwrap();
    assert!(BootInputs::load(&bytes, &"0".repeat(64)).is_err());
    for field in [
        "provider_registry_hash",
        "fault_profile_hash",
        "calendar_hash",
        "session_revision",
        "bindings",
        "clock_tolerance_ns",
    ] {
        let mut value = serde_json::to_value(&doc).unwrap();
        value["runtime"].as_object_mut().unwrap().remove(field);
        let bytes = serde_json::to_vec(&value).unwrap();
        assert!(
            BootInputs::load(&bytes, &digest(&bytes)).is_err(),
            "{field}"
        );
    }
    for replacement in [
        json!({"unexpected":true}),
        json!("LIMITED_LIVE"),
        json!("PRODUCTION_LIVE"),
    ] {
        let mut value = serde_json::to_value(&doc).unwrap();
        value["runtime"]["mode"] = replacement;
        let bytes = serde_json::to_vec(&value).unwrap();
        assert!(BootInputs::load(&bytes, &digest(&bytes)).is_err());
    }
    let mut unknown = doc.clone();
    unknown.runtime.bindings[0].capability = "MADE_UP".into();
    let bytes = serde_json::to_vec(&unknown).unwrap();
    assert!(BootInputs::load(&bytes, &digest(&bytes)).is_err());
    let mut bad_pin = doc.clone();
    bad_pin.runtime.session_revision = "a".repeat(64);
    let bytes = serde_json::to_vec(&bad_pin).unwrap();
    assert!(BootInputs::load(&bytes, &digest(&bytes)).is_err());
    assert_eq!(boot(&doc).config(), &doc.runtime);
}

#[test]
fn health_freshness_conflict_and_recovery_are_capability_scoped() {
    let mut rt = runtime();
    for t in [1, 2] {
        send(&mut rt, fact("kr-bars", "KIS_WS", t, 100), t);
        send(&mut rt, fact("kr-sector", "SEC_EDGAR", t, 1), t);
    }
    assert_eq!(quality(&rt, "OHLCV.S1", 2), Quality::Healthy);
    rt.provider_fault(&provider("SEC_EDGAR"), FaultKind::Timeout, now(3))
        .unwrap();
    assert_eq!(quality(&rt, "OHLCV.S1", 3), Quality::Healthy);
    assert_ne!(quality(&rt, "SECTOR_RS.MAP", 3), Quality::Healthy);
    send(&mut rt, fact("kr-sector", "SEC_EDGAR", 4, 1), 4);
    assert_ne!(quality(&rt, "SECTOR_RS.MAP", 4), Quality::Healthy);
    send(&mut rt, fact("kr-sector", "SEC_EDGAR", 5, 1), 5);
    assert_eq!(quality(&rt, "SECTOR_RS.MAP", 5), Quality::Healthy);
    // Fresh primary/fallback observations for the identical revision disagree.
    send(&mut rt, fact("kr-bars", "KIS_REST", 6, 100), 6);
    send(&mut rt, fact("kr-bars", "KIS_REST", 7, 101), 7);
    send(&mut rt, fact("kr-bars", "KIS_WS", 7, 100), 7);
    assert_eq!(quality(&rt, "OHLCV.S1", 7), Quality::Conflicted);
    send(&mut rt, fact("kr-bars", "KIS_WS", 8, 100), 8);
    assert_eq!(quality(&rt, "OHLCV.S1", 8), Quality::Conflicted);
    rt.tick(now(11 * NS)).unwrap();
    assert_eq!(quality(&rt, "SECTOR_RS.MAP", 11 * NS), Quality::Stale);
}

#[test]
fn exact_fallback_reconnect_flap_and_duplicates_need_real_recovery_evidence() {
    let mut rt = runtime();
    for t in [1, 2] {
        send(&mut rt, fact("kr-bars", "KIS_WS", t, 100), t);
    }
    rt.reconnect(&provider("KIS_WS"), now(3)).unwrap();
    assert_ne!(quality(&rt, "OHLCV.S1", 3), Quality::Healthy);
    rt.resync_complete(&provider("KIS_WS"), now(4)).unwrap();
    assert_ne!(quality(&rt, "OHLCV.S1", 4), Quality::Healthy);
    let clean = fact("kr-bars", "KIS_WS", 5, 100);
    send(&mut rt, clean.clone(), 5);
    send(&mut rt, clean, 6);
    assert_ne!(
        quality(&rt, "OHLCV.S1", 6),
        Quality::Healthy,
        "duplicate cannot heal"
    );
    rt.provider_fault(&provider("KIS_WS"), FaultKind::Timeout, now(7))
        .unwrap();
    send(&mut rt, fact("kr-bars", "KIS_WS", 8, 100), 8);
    assert_ne!(quality(&rt, "OHLCV.S1", 8), Quality::Healthy);
    send(&mut rt, fact("kr-bars", "KIS_WS", 9, 100), 9);
    assert_eq!(quality(&rt, "OHLCV.S1", 9), Quality::Healthy);
    for t in [10, 11] {
        send(&mut rt, fact("kr-bars", "KIS_REST", t, 100), t);
    }
    rt.provider_fault(&provider("KIS_WS"), FaultKind::AuthFail, now(12))
        .unwrap();
    assert_eq!(
        quality(&rt, "OHLCV.S1", 12),
        Quality::Healthy,
        "EXACT fallback"
    );
}

#[test]
fn bounded_backpressure_returns_ownership_and_does_not_stop_another_capability() {
    let mut doc = document(Mode::LiveDryRun);
    doc.runtime.queue_capacity = 1;
    let mut rt = RuntimeComposition::new(boot(&doc), now(0)).unwrap();
    for t in [1, 2] {
        send(&mut rt, fact("kr-sector", "SEC_EDGAR", t, 1), t);
    }
    assert!(matches!(
        rt.enqueue(fact("kr-bars", "KIS_WS", 3, 100), now(3))
            .unwrap(),
        Admission::Queued
    ));
    let rejected = fact("kr-bars", "KIS_WS", 4, 100);
    let Admission::Backpressured(returned) = rt.enqueue(rejected.clone(), now(4)).unwrap() else {
        panic!("backpressure")
    };
    assert_eq!(returned, rejected);
    assert_eq!(quality(&rt, "SECTOR_RS.MAP", 4), Quality::Healthy);
    rt.drain(now(4)).unwrap();
    send(&mut rt, returned, 5);
    assert_ne!(quality(&rt, "OHLCV.S1", 5), Quality::Healthy);
    send(&mut rt, fact("kr-bars", "KIS_WS", 6, 100), 6);
    assert_eq!(quality(&rt, "OHLCV.S1", 6), Quality::Healthy);
}

/// A run of enqueues at one instant sweeps freshness once, not once per fact
/// (the full KR board made the per-fact sweep 13 ms a fact, 2026-09-27). What
/// it leaves must be what a sweep before every enqueue leaves: the same
/// admissions, backpressure included, and the same drained views — the stale
/// sector lane charged, the bar lane's health, every capability's quality.
#[test]
fn a_run_of_enqueues_at_one_instant_leaves_what_a_sweep_per_fact_leaves() {
    let mut doc = document(Mode::LiveDryRun);
    doc.runtime.queue_capacity = 2;
    let warmed = || {
        let mut rt = RuntimeComposition::new(boot(&doc), now(0)).unwrap();
        for t in [1, 2] {
            send(&mut rt, fact("kr-bars", "KIS_WS", t, 100), t);
            send(&mut rt, fact("kr-sector", "SEC_EDGAR", t, 1), t);
        }
        rt
    };
    let at = 11 * NS;
    let run: Vec<NormalizedFact> = (0..4)
        .map(|k| fact("kr-bars", "KIS_WS", at - 4 + k, 100 + k))
        .collect();
    let admitted = |admission: Admission| matches!(admission, Admission::Queued);

    let mut once = warmed();
    let once_admitted: Vec<bool> = run
        .iter()
        .map(|f| admitted(once.enqueue(f.clone(), now(at)).unwrap()))
        .collect();
    let once_views = once.drain(now(at)).unwrap();

    let mut every = warmed();
    let every_admitted: Vec<bool> = run
        .iter()
        .map(|f| {
            // `tick` is a full sweep and clears the enqueue mark.
            every.tick(now(at)).unwrap();
            admitted(every.enqueue(f.clone(), now(at)).unwrap())
        })
        .collect();
    let every_views = every.drain(now(at)).unwrap();

    assert_eq!(once_admitted, [true, true, false, false]);
    assert_eq!(once_admitted, every_admitted);
    assert_eq!(
        serde_json::to_value(&once_views).unwrap(),
        serde_json::to_value(&every_views).unwrap()
    );
    assert_eq!(quality(&once, "SECTOR_RS.MAP", at), Quality::Stale);
    for id in ["OHLCV.S1", "SECTOR_RS.MAP"] {
        assert_eq!(quality(&once, id, at), quality(&every, id, at), "{id}");
    }
}

/// A DEGRADED datum is an observation "usable but below contract", not a
/// malformed body: common truth serves it — the view carries the datum and
/// reports DEGRADED — and the provider, which never faulted, reports HEALTHY
/// again on the next healthy datum. The next quality down is the failure
/// boundary: a STALE-marked datum is no observation, and nothing is served.
#[test]
fn a_degraded_datum_is_served_degraded_and_a_stale_marked_one_is_not_served() {
    let mut rt = runtime();
    let id = CapabilityId("OHLCV.S1".into());
    for t in [1, 2] {
        send(&mut rt, fact("kr-bars", "KIS_WS", t, 100), t);
    }
    assert_eq!(quality(&rt, "OHLCV.S1", 2), Quality::Healthy);

    let mut degraded = fact("kr-bars", "KIS_WS", 3, 101);
    degraded.quality = Quality::Degraded;
    send(&mut rt, degraded.clone(), 3);
    let view = rt.view(Market::Kr, "KRX:005930", 0, start() + 3).unwrap();
    assert_eq!(view.capabilities[&id].quality, Quality::Degraded);
    assert_eq!(view.facts.get(&id).map(AsRef::as_ref), Some(&degraded));

    send(&mut rt, fact("kr-bars", "KIS_WS", 4, 102), 4);
    assert_eq!(quality(&rt, "OHLCV.S1", 4), Quality::Healthy);

    let mut stale = fact("kr-bars", "KIS_WS", 5, 103);
    stale.quality = Quality::Stale;
    send(&mut rt, stale, 5);
    let view = rt.view(Market::Kr, "KRX:005930", 0, start() + 5).unwrap();
    assert_eq!(view.capabilities[&id].quality, Quality::Missing);
    assert!(!view.facts.contains_key(&id));
}

#[test]
fn calendar_identity_boundaries_dst_and_clock_fail_closed() {
    use stock_data::calendar::SessionState as Session;
    let rt = runtime();
    for (ts, expected) in [
        ("2026-03-06T14:29:59Z", Session::PreOpen),
        ("2026-03-06T14:30:00Z", Session::Regular),
        ("2026-03-09T13:30:00Z", Session::Regular),
        ("2026-11-02T14:30:00Z", Session::Regular),
        ("2026-11-27T17:59:59Z", Session::Regular),
        ("2026-11-27T18:00:00Z", Session::AfterHours),
    ] {
        let view = rt.view(Market::Us, "NASDAQ:AAPL", 0, instant(ts)).unwrap();
        assert_eq!(view.session, Some(expected), "{ts}");
        assert_eq!(view.session_revision, session_revision());
    }
    assert_eq!(
        rt.view(Market::Kr, "KRX:005930", 0, instant("2026-09-22T06:20:00Z"))
            .unwrap()
            .session,
        Some(Session::CloseAuction)
    );
    assert!(
        rt.view(Market::Kr, "KRX:005930", 0, instant("2027-01-04T01:00:00Z"))
            .unwrap()
            .session
            .is_none()
    );
    let mut bad_clock = runtime();
    assert!(
        bad_clock
            .tick(Time {
                unix_ns: start() + 10 * NS,
                monotonic_ns: 1
            })
            .is_err()
    );
    assert!(!bad_clock.clock_healthy());
    assert!(bad_clock.tick(now(2)).is_err());
    assert!(
        bad_clock
            .readiness(now(3))
            .unwrap()
            .iter()
            .all(|s| s.status() == stock_runtime::lifecycle::ConditionStatus::NotMet)
    );
}

// ------------------------------------------- GPT-0056 P0-5: PIT four clocks

/// A source that publishes late and a link that delivers late are two different
/// failures, and neither is the age of the event being reported. The binding
/// says which clock bounds the capability, all three survive serialization, and
/// a recorded journal replays to the same evidence byte for byte
/// (`STRATEGY.md` §3-6 `DELIVERY_REPLAY`).
#[test]
fn delayed_publication_and_ingestion_preserve_pit4_and_replay_parity() {
    // (a) Delayed publication: a disclosure about an hour-old event, released
    //     at +19s/+20s and received immediately. Aged from publication it is
    //     current; aged from the event it never can be.
    for (clock, healthy) in [(Clock::Knowledge, true), (Clock::Event, false)] {
        let mut rt = RuntimeComposition::new(boot(&document_with(clock)), now(0)).unwrap();
        send(
            &mut rt,
            pit_fact("kr-sector", "SEC_EDGAR", -3600 * NS, 19 * NS, 19 * NS, 1, 0),
            19 * NS,
        );
        send(
            &mut rt,
            pit_fact(
                "kr-sector",
                "SEC_EDGAR",
                -3600 * NS + NS,
                20 * NS,
                20 * NS,
                1,
                0,
            ),
            20 * NS,
        );
        assert_eq!(
            quality(&rt, "SECTOR_RS.MAP", 20 * NS) == Quality::Healthy,
            healthy,
            "{clock} clock on a late publication"
        );
    }

    // (b) Delayed delivery: published at +1s/+2s but only received at +19s/+20s.
    //     Knowledge time says it is long past its budget; ingest time says the
    //     link is current. Neither answer can be derived from the other, which
    //     is why `available_at_ns` alone was not enough.
    for (clock, healthy) in [(Clock::Engine, true), (Clock::Knowledge, false)] {
        let mut rt = RuntimeComposition::new(boot(&document_with(clock)), now(0)).unwrap();
        send(
            &mut rt,
            pit_fact("kr-sector", "SEC_EDGAR", NS, NS, 19 * NS, 1, 0),
            19 * NS,
        );
        send(
            &mut rt,
            pit_fact("kr-sector", "SEC_EDGAR", 2 * NS, 2 * NS, 20 * NS, 1, 0),
            20 * NS,
        );
        assert_eq!(
            quality(&rt, "SECTOR_RS.MAP", 20 * NS) == Quality::Healthy,
            healthy,
            "{clock} clock on a late delivery"
        );
    }

    // (c) `occurred <= available <= ingested <= decision` is refused, not
    //     clamped: each violation is look-ahead in a different disguise.
    let mut rt = RuntimeComposition::new(boot(&document_with(Clock::Knowledge)), now(0)).unwrap();
    for (occurred, available, ingested, label) in [
        (5 * NS, 4 * NS, 6 * NS, "published before it happened"),
        (2 * NS, 6 * NS, 5 * NS, "received before it was published"),
        (2 * NS, 3 * NS, 11 * NS, "received after the decision"),
    ] {
        assert!(
            rt.enqueue(
                pit_fact(
                    "kr-sector",
                    "SEC_EDGAR",
                    occurred,
                    available,
                    ingested,
                    1,
                    0
                ),
                now(10 * NS),
            )
            .is_err(),
            "{label}"
        );
    }

    // (d) The journal carries all three clocks through JSON and replays to the
    //     same evidence. A run whose delivery differs must not land on the same
    //     fingerprints, or the replay would not be reproducing delivery at all.
    let doc = document_with(Clock::Engine);
    let journal: Vec<RecordedInput> = [
        (pit_fact("kr-bars", "KIS_WS", NS, NS, NS, 100, 0), NS),
        (
            pit_fact("kr-sector", "SEC_EDGAR", -60 * NS, 2 * NS, 3 * NS, 1, 0),
            3 * NS,
        ),
        (
            pit_fact("kr-bars", "KIS_WS", 2 * NS, 2 * NS, 4 * NS, 101, 0),
            4 * NS,
        ),
        (
            pit_fact("kr-sector", "SEC_EDGAR", -30 * NS, 4 * NS, 5 * NS, 1, 0),
            5 * NS,
        ),
    ]
    .into_iter()
    .map(|(fact, t)| recorded(RuntimeInput::Fact { fact }, t))
    .collect();
    let bytes = serde_json::to_vec(&journal).unwrap();
    let text = String::from_utf8(bytes.clone()).unwrap();
    assert_eq!(text.matches("ingested_at_ns").count(), journal.len());
    let restored: Vec<RecordedInput> = serde_json::from_slice(&bytes).unwrap();
    let continuous = replay(&doc, &journal);
    assert!(!continuous.is_empty());
    assert_eq!(
        replay(&doc, &restored),
        continuous,
        "DELIVERY_REPLAY parity"
    );

    let mut later = journal.clone();
    later[2] = recorded(
        RuntimeInput::Fact {
            fact: pit_fact("kr-bars", "KIS_WS", 2 * NS, 2 * NS, 4 * NS - 1, 101, 0),
        },
        4 * NS,
    );
    assert_ne!(
        replay(&doc, &later),
        continuous,
        "a one-nanosecond delivery difference must be visible in the evidence"
    );
}

/// Execution freshness is a property of the data an order depends on. An
/// optional lane going quiet is evidence about that lane, not a reason to call
/// the required bar feed stale and deny a ready order.
#[test]
fn stale_optional_fact_cannot_age_execution_required_market_fact() {
    let mut rt = runtime();
    // The optional sector map is observed, then goes quiet for eighteen seconds.
    for t in [1, 2] {
        send(&mut rt, fact("kr-sector", "SEC_EDGAR", t, 1), t);
    }
    // The required bar lane keeps producing right up to the decision.
    for t in [19 * NS, 20 * NS] {
        send(&mut rt, fact("kr-bars", "KIS_WS", t, 100), t);
    }
    let view = rt
        .view(Market::Kr, "KRX:005930", 0, start() + 20 * NS)
        .unwrap();
    let required = BTreeSet::from([CapabilityId("OHLCV.S1".into())]);
    let optional = BTreeSet::from([CapabilityId("SECTOR_RS.MAP".into())]);

    assert_eq!(
        view.execution_market_event_ns(&required),
        Some(start() + 20 * NS),
        "the declared execution-critical lane is current"
    );
    assert_eq!(
        view.execution_market_event_ns(&optional),
        Some(start() + 2),
        "the optional lane is eighteen seconds behind"
    );
    // The whole-bundle minimum — what execution used to age itself from — is
    // the quiet optional lane, not the data any order here reads.
    assert_eq!(
        view.facts.values().map(|f| f.occurred_at_ns).min(),
        Some(start() + 2)
    );
    assert_eq!(quality(&rt, "OHLCV.S1", 20 * NS), Quality::Healthy);
    assert_ne!(quality(&rt, "SECTOR_RS.MAP", 20 * NS), Quality::Healthy);
    // Declaring nothing critical yields no age at all rather than a fresh one;
    // the caller states what that means, this view does not guess.
    assert_eq!(view.execution_market_event_ns(&BTreeSet::new()), None);
    let unobserved = BTreeSet::from([CapabilityId("FEATURE.atr_14".into())]);
    assert_eq!(view.execution_market_event_ns(&unobserved), None);
}

/// A latched disagreement is cleared by a correction that names the revision
/// which settled it — never by the next poll that happens to succeed — and the
/// correction replays like any other input.
#[test]
fn explicit_revisioned_conflict_resolution_replays_identically() {
    const RESOLUTION: &str = "KRX-CORRECTION-2026-09-22-0001";
    let doc = document(Mode::LiveDryRun);
    let mut rt = RuntimeComposition::new(boot(&doc), now(0)).unwrap();
    let mut journal: Vec<RecordedInput> = Vec::new();
    let bars = |source: &str, occurred: i64, price: i64, revision: u32| RuntimeInput::Fact {
        fact: pit_fact(
            "kr-bars", source, occurred, occurred, occurred, price, revision,
        ),
    };

    for t in [NS, 2 * NS] {
        play(&mut rt, &mut journal, bars("KIS_WS", t, 100, 0), t);
    }
    play(
        &mut rt,
        &mut journal,
        bars("KIS_REST", 6 * NS, 100, 0),
        6 * NS,
    );
    // Primary and fallback report different closes for the same revision of the
    // same instant. Nothing here may pick a winner.
    play(
        &mut rt,
        &mut journal,
        bars("KIS_REST", 7 * NS, 101, 0),
        7 * NS,
    );
    play(
        &mut rt,
        &mut journal,
        bars("KIS_WS", 7 * NS, 100, 0),
        7 * NS,
    );
    assert_eq!(quality(&rt, "OHLCV.S1", 7 * NS), Quality::Conflicted);

    // The source corrects itself: revision 1 of the same instant, both sides
    // agreeing. Ordinary success must not be allowed to clear the latch.
    play(
        &mut rt,
        &mut journal,
        bars("KIS_WS", 7 * NS, 100, 1),
        8 * NS,
    );
    play(
        &mut rt,
        &mut journal,
        bars("KIS_REST", 7 * NS, 100, 1),
        9 * NS,
    );
    assert_eq!(
        quality(&rt, "OHLCV.S1", 9 * NS),
        Quality::Conflicted,
        "agreement is not a resolution"
    );

    // A resolution must supersede the disputed revision, name data that was
    // actually ingested, carry provenance, and address a real lane.
    for (revision, id, instrument, label) in [
        (0, RESOLUTION, "KRX:005930", "does not supersede revision 0"),
        (1, RESOLUTION, "KRX:000660", "wrong instrument lane"),
        (2, RESOLUTION, "KRX:005930", "revision never ingested"),
        (1, "   ", "KRX:005930", "no provenance"),
    ] {
        assert!(
            rt.resolve_conflict("kr-bars", instrument, revision, id, now(10 * NS))
                .is_err(),
            "{label}"
        );
    }
    assert_eq!(quality(&rt, "OHLCV.S1", 10 * NS), Quality::Conflicted);

    play(
        &mut rt,
        &mut journal,
        RuntimeInput::ConflictResolved {
            route: "kr-bars".into(),
            instrument: "KRX:005930".into(),
            resolved_revision: 1,
            resolution_id: RESOLUTION.into(),
        },
        11 * NS,
    );
    assert_ne!(quality(&rt, "OHLCV.S1", 11 * NS), Quality::Conflicted);
    // The latch is consumed: the same resolution cannot be replayed as a
    // licence to clear a future disagreement.
    assert!(
        rt.resolve_conflict("kr-bars", "KRX:005930", 1, RESOLUTION, now(12 * NS))
            .is_err()
    );

    let bytes = serde_json::to_vec(&journal).unwrap();
    assert!(
        String::from_utf8(bytes.clone())
            .unwrap()
            .contains(RESOLUTION)
    );
    let restored: Vec<RecordedInput> = serde_json::from_slice(&bytes).unwrap();
    let evidence = replay(&doc, &journal);
    assert_eq!(replay(&doc, &restored), evidence);
    // Replacing the resolution with an ordinary tick at the same instant —
    // same journal length, same clock, no correction — leaves the lane
    // conflicted. The resolution is what changed the run, not the passage of
    // time or the agreeing revision that preceded it.
    let without: Vec<RecordedInput> = journal
        .iter()
        .map(|record| match record.input {
            RuntimeInput::ConflictResolved { .. } => recorded(RuntimeInput::Tick, 11 * NS),
            _ => record.clone(),
        })
        .collect();
    let ticked = replay(&doc, &without);
    assert_eq!(ticked.len(), evidence.len());
    assert_ne!(ticked, evidence);
    assert_eq!(ticked[..evidence.len() - 1], evidence[..evidence.len() - 1]);
}
