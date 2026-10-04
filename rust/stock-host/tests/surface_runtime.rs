//! `plan/UI.md` §16 — the runner-source read models (`source.kind =
//! "RUNTIME"`) over a state directory the production writers filled.
//!
//! The fixture is the two in-process services of `support/world.rs` (the
//! runtime owns `runtime.sqlite`, execd owns `execution.sqlite`): a KR and a
//! US Shadow account opened through `initialize_execution_account`, a KR BUY
//! through the whole execution path (reserve → execd → fill → lot), and one
//! `commit_tick` carrying generation-9 rows for both markets — candidates in
//! every lane the kernel's own `CandidateRegistry` produced, the Family, the
//! no-trade memory, a decision run and its links, position states and a
//! journal entry. The supervisor documents are the real `supervisor::health`
//! types serialised with the runtime's own `snapshot()`. The adapter only
//! reads what those writers left.
//!
//! Goldens live in `tests/fixtures/runtime/golden/` (the desk's vitest and its
//! FIXTURE mode read them — nothing on the UI side is hand-written); set
//! `STOCK_HOST_UPDATE_GOLDEN=1` to rewrite them, then review the diff by eye.

#[path = "support/world.rs"]
mod world;

#[path = "support/legacy_repo.rs"]
mod legacy_repo;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use stock_domain::candidate::{CandidateId, CandidateTerminalReason};
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::family::Family;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price};
use stock_domain::quality::Quality;
use stock_domain::scenario::{
    Horizon, Invalidation, InvalidationKind, ScenarioCoordinates, ScenarioEnvelope,
};
use stock_domain::time::Pit4;
use stock_execution::LotId;
use stock_host::composition::scan::FamilyFact;
use stock_host::execution::{
    CandidateCommit, CrashPoint, PositionCommit, RunLink, RunOpening, TickCommit,
};
use stock_host::legacy_import::Importer;
use stock_host::supervisor::health::{self, ChildHealth, ChildMeta, Phase, SupervisorHealth};
use stock_host::supervisor::legacy::LegacyScan;
use stock_host::surface_http::briefing::NameIndex;
use stock_host::surface_http::models::ModelOutput;
use stock_host::surface_http::runtime::{self, RuntimeConfig, RuntimeRead};
use stock_host::surface_http::{ServeConfig, parse_bind, start};
use stock_position::{
    PlannedLadder, PositionOpen, PositionState, Reservation, ReservationClass, Sleeve,
};
use stock_runtime::event::EventId;
use stock_runtime::no_trade::{Counterfactual, NoTradeReason, NoTradeRecord, NoTradeRecordDraft};
use stock_runtime::replay::ReplayMode;
use stock_runtime::tape::{StepItem, StepKind, TapeLink};
use stock_runtime::trial::PackagePin;
use stock_strategy::ir::RawIdentity;
use stock_strategy::lifecycle::{CandidateRecordWire, CandidateRegistry, DiscoverySignal};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use world::*;

// ── the fixture ─────────────────────────────────────────────────────────────

const HOUR: i64 = 3_600_000_000_000;
const DAY: i64 = 24 * HOUR;
/// The poll's clock: just after the world's own instants (`world::BASE_NS`).
const NOW_US: i64 = BASE_NS / 1_000 + 1_000_000;

fn pit(at_ns: i64) -> Pit4 {
    Pit4::new(at_ns, at_ns, at_ns, at_ns).unwrap()
}

fn identity() -> RawIdentity {
    RawIdentity {
        strategy_id: "W01".into(),
        version: "1.0.0".into(),
    }
}

fn discover(registry: &mut CandidateRegistry, instrument: &str, at_ns: i64) -> CandidateId {
    let signal = DiscoverySignal::new(
        InstrumentId::new(instrument).unwrap(),
        "base-1",
        Horizon::Days,
        pit(at_ns),
    )
    .unwrap();
    registry
        .discover(&signal, &identity(), DiscoveryAxis::Structural)
        .unwrap()
        .candidate_id
}

fn scenario(
    id: &CandidateId,
    tag: &str,
    entry: i64,
    stop: i64,
    target: i64,
    expiry_ns: i64,
) -> ScenarioEnvelope {
    ScenarioEnvelope::new(
        format!("scn-{tag}"),
        1,
        id.clone(),
        Horizon::Days,
        "돌파 뒤 눌림 확인".into(),
        vec!["BREAKOUT_RETEST".into()],
        ScenarioCoordinates::new(
            Price::new(entry, 0).unwrap(),
            Some(Price::new(stop, 0).unwrap()),
            Some(Price::new(target, 0).unwrap()),
            "M15 종가 돌파".into(),
            expiry_ns,
        )
        .unwrap(),
        vec![Invalidation {
            kind: InvalidationKind::PriceStop,
            spec: format!("close < {stop}"),
        }],
        "S04.pm.v1".into(),
        vec![],
    )
    .unwrap()
}

fn record_of(registry: &CandidateRegistry, id: &CandidateId) -> CandidateRecordWire {
    registry
        .records()
        .into_iter()
        .find(|record| &record.id == id)
        .unwrap()
}

fn no_trade(
    id: &CandidateId,
    instrument: &str,
    at_ns: i64,
    reason: NoTradeReason,
    quality: Quality,
    missing: &str,
) -> NoTradeRecord {
    NoTradeRecord::new(NoTradeRecordDraft {
        candidate_id: id.clone(),
        instrument_id: InstrumentId::new(instrument).unwrap(),
        decided_at: pit(at_ns),
        counterfactual: Counterfactual::Policy,
        reasons: vec![reason],
        evidence_refs: vec![format!("read_set:{at_ns}")],
        data_quality: quality,
        strategy_package: PackagePin::new("W01", "b".repeat(64), "1.0.0").unwrap(),
        missing_condition: Some(missing.into()),
        capital_denial: None,
        competing_opportunity: None,
        order_ref: None,
    })
    .unwrap()
}

fn position_state(instrument: &str, qty_raw: i64, avg: i64, stop: i64) -> PositionState {
    PositionState::open(PositionOpen {
        pin: pin("W01"),
        instrument_id: InstrumentId::new(instrument).unwrap(),
        qty: qty(qty_raw),
        avg_price: price(avg),
        initial_stop: Some(price(stop)),
        initial_risk_1r: money((avg - stop) * qty_raw),
        ladder: PlannedLadder::empty(),
        sleeve: Sleeve::Swing,
        reservation: Reservation::new(ReservationClass::HardReserved, qty(qty_raw), price(avg))
            .unwrap(),
        opened_at_seq: ordering(1),
        clock_ns: 1_000,
    })
    .unwrap()
}

fn link(run_id: &str, kind: StepKind, item: &str, seq: u64, parent: Option<&str>) -> RunLink {
    let facts = if parent.is_none() {
        vec![EventId::new(format!("fact-{item}")).unwrap()]
    } else {
        Vec::new()
    };
    RunLink {
        run_id: run_id.into(),
        link: TapeLink::new(
            parent.map(str::to_string),
            facts,
            StepItem::new(kind, item, "c".repeat(64), ordering(seq), Vec::new()).unwrap(),
        ),
    }
}

/// The shadow config instruments the runner maps markets from (the test
/// leaves `KR:999999` out on purpose: an unattributed candidate).
fn shadow_config(dir: &Path) -> PathBuf {
    let instrument = |id: &str, market: &str, symbol: &str| json!({"instrument_id": id, "venue_symbol": {"market": market, "symbol": symbol, "valid_from_ns": 0, "valid_to_ns": null}});
    let document = json!({
        "schema": "shadow_config.v1",
        "instruments": [
            instrument("KR:005930", "KR", "005930"),
            instrument("KR:000660", "KR", "000660"),
            instrument("KR:035720", "KR", "035720"),
            instrument("US:AAPL", "US", "AAPL"),
            instrument("US:MSFT", "US", "MSFT"),
            instrument("US:AMZN", "US", "AMZN"),
        ],
    });
    let path = dir.join("shadow_config.json");
    std::fs::write(&path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
    path
}

/// The supervisor documents `stockctl` publishes, from the real types and the
/// runtime's own snapshot; `observed_ns` is when the supervisor wrote them.
fn publish_health(world: &mut World, observed_ns: i64, runtime_running: bool) {
    let dir = world.dir.0.clone();
    let supervisor = SupervisorHealth {
        pid: 4100,
        start_time_ns: BASE_NS - HOUR,
        started_at_ns: BASE_NS - HOUR,
        observed_at_ns: observed_ns,
        phase: Phase::Serving,
        state_dir: dir.clone(),
        health_stale_after_ms: 15_000,
        legacy_daemon_detected: false,
        legacy_autostart_detected: false,
        legacy_scan_incomplete: false,
        legacy: LegacyScan::default(),
        services: vec![
            "STOCK_RUNTIME".into(),
            "STOCK_EXECD".into(),
            "STOCK_SURFACE".into(),
        ],
        fault: None,
    };
    health::publish(
        &dir,
        "stockctl.json",
        &serde_json::to_vec(&supervisor).unwrap(),
    )
    .unwrap();
    let child = |service: &str, pid: u32, snapshot: Option<Value>, running: bool| ChildHealth {
        service: service.into(),
        supervisor: ChildMeta {
            supervisor_pid: 4100,
            pid: Some(pid),
            start_time_ns: Some(BASE_NS - HOUR),
            started_at_ns: Some(BASE_NS - HOUR),
            last_snapshot_ns: Some(observed_ns - 2_000_000_000),
            observed_at_ns: observed_ns,
            running,
            restarts: 0,
            health_stale: false,
            drain_observed: false,
            unrecognised_output: 0,
            exit_code: if running { None } else { Some(3) },
            fault: None,
        },
        snapshot,
    };
    let runtime_snapshot = serde_json::to_value(world.runtime().snapshot()).unwrap();
    let execd_snapshot = serde_json::to_value(world.execd().snapshot()).unwrap();
    for (file, doc) in [
        (
            "stock-runtime.json",
            child(
                "STOCK_RUNTIME",
                4101,
                Some(runtime_snapshot),
                runtime_running,
            ),
        ),
        (
            "stock-execd.json",
            child("STOCK_EXECD", 4102, Some(execd_snapshot), true),
        ),
        (
            "stock-surface.json",
            child("STOCK_SURFACE", 4103, None, true),
        ),
    ] {
        health::publish(&dir, file, &serde_json::to_vec(&doc).unwrap()).unwrap();
    }
}

/// The runner's display facts (generation 10) as the runtime publishes them:
/// the producer's own functions over the world's own capital view and lots.
/// KR:005930 has a fresh S1 print (the KR lot and the KR scenario value
/// against it) and three completed daily bars; US:AAPL only a stale book
/// (its scenario's distances are marked stale); US:MSFT only its last daily
/// close. One forward outcome labels the KR refusal; the heartbeat says
/// SHADOW.
fn publish_display(
    world: &mut World,
    registry: &CandidateRegistry,
    kr_ready: &CandidateId,
    us_ready: &CandidateId,
    decided: i64,
) {
    use stock_execution::FeeSchedule;
    use stock_host::composition::valuation::{
        MarkSource, NoTradeLabel, OUTCOME_GENERATOR_VERSION, Observation, ValuationSnapshot,
        account_row, choose_mark, instrument_row, lot_row, scenario_row,
    };
    const SEC: i64 = 1_000_000_000;
    const MAX_AGE: i64 = 30 * SEC;
    let now = world.tick();
    let at = now.unix_ns;
    let observation = |source, raw: i64, scale: u8, as_of_ns: i64| Observation {
        source,
        price: Price::new(raw, scale).unwrap(),
        as_of_ns,
        quality: Quality::Healthy,
    };
    let kr_mark = choose_mark(
        "KR:005930",
        MarketId::Kr,
        &[
            observation(MarkSource::Trade, 1_020, 0, at - 2 * SEC),
            observation(MarkSource::D1Close, 1_000, 0, at - 20 * HOUR),
        ],
        at,
        MAX_AGE,
    )
    .unwrap();
    let us_book = choose_mark(
        "US:AAPL",
        MarketId::Us,
        &[observation(MarkSource::BookMid, 23_210, 0, at - 120 * SEC)],
        at,
        MAX_AGE,
    )
    .unwrap();
    let us_daily = choose_mark(
        "US:MSFT",
        MarketId::Us,
        &[observation(MarkSource::D1Close, 41_890, 0, at - 30 * HOUR)],
        at,
        MAX_AGE,
    )
    .unwrap();
    let host = world.runtime();
    let kr_fees = FeeSchedule::Kr(stock_data::cost::KrCostModel::default_2026().unwrap());
    let mut rows = Vec::new();
    for (key, fees) in [
        (kr(), kr_fees.clone()),
        (
            us(),
            FeeSchedule::Us(stock_data::cost::UsCostModel::default_2026().unwrap()),
        ),
    ] {
        let view = host.capital_view(&key, now).unwrap();
        let mut figures = Vec::new();
        for lot in host.open_lots(&key).unwrap() {
            let mark = (lot.instrument_id.as_str() == "KR:005930").then_some(&kr_mark);
            let (row, lot_figures) = lot_row(
                &lot,
                key.account_id(),
                key.market(),
                view.scale,
                &fees,
                Some(money(1_500)),
                mark,
                at,
            );
            rows.push(row);
            figures.push((lot_figures, mark.is_some_and(|m| m.stale)));
        }
        rows.push(account_row(&view, &figures, at));
    }
    for (id, market, mark) in [
        (kr_ready, MarketId::Kr, &kr_mark),
        (us_ready, MarketId::Us, &us_book),
    ] {
        let record = record_of(registry, id);
        rows.push(scenario_row(
            id.as_str(),
            id.instrument_id(),
            market,
            record.scenario.as_ref().unwrap(),
            Some(mark),
            at,
        ));
    }
    let bar = |day: i64, open: i64, high: i64, low: i64, close: i64| {
        stock_data::bar::Bar::new(
            BASE_NS - day * DAY,
            price(open),
            price(high),
            price(low),
            price(close),
            1_000,
        )
        .unwrap()
    };
    rows.push(instrument_row(
        "KR:005930",
        MarketId::Kr,
        &[
            bar(3, 990, 1_050, 980, 1_000),
            bar(2, 1_000, 1_080, 995, 1_060),
            bar(1, 1_060, 1_070, 960, 1_000),
        ],
        Some(&kr_mark),
        at,
    ));
    rows.push(instrument_row(
        "US:AAPL",
        MarketId::Us,
        &[],
        Some(&us_book),
        at,
    ));
    host.publish_valuation(&ValuationSnapshot {
        published_at_ns: at,
        marks: vec![kr_mark, us_book, us_daily],
        rows,
        unplaced: Vec::new(),
        refusals: Vec::new(),
    })
    .unwrap();
    host.write_runtime_heartbeat(4101, 7, ExecutionMode::Shadow, now)
        .unwrap();
    let written = host
        .record_no_trade_outcomes(&[NoTradeLabel {
            candidate_id: kr_ready.as_str().to_owned(),
            decided_at_ns: decided,
            generator_version: OUTCOME_GENERATOR_VERSION.to_owned(),
            labeled_at_ns: at,
            outcome: stock_runtime::no_trade::ForwardOutcome::new(
                decided + HOUR,
                20_000,
                "no_trade_forward_d1.v1 outcome=WIN fill=2023-11-16 exit=2023-11-17@76000 sessions=2 horizon=10 basis=GROSS_NO_FEES",
            )
            .unwrap(),
        }])
        .unwrap();
    assert_eq!(written, 1);
}

/// The state both markets' goldens read.
struct Fixture {
    world: World,
    config: RuntimeConfig,
    names: NameIndex,
    _repo: legacy_repo::LegacyRepo,
    kr_ready: CandidateId,
    kr_position: String,
}

fn fixture() -> Fixture {
    let mut world = World::new();
    world.initialize(&kr());
    let now = world.tick();
    world
        .runtime()
        .initialize_execution_account(&us(), Money::new(1_500_000, 2).unwrap(), now)
        .unwrap();
    // A KR BUY through the whole execution path: the lot, the fill, the account.
    let mut adapter = ScriptAdapter::filling("fill-kr-1");
    world.buy("W01", "i-kr-1", "lot-kr-1", 30, &mut adapter, 1);

    let t0 = BASE_NS - 6 * HOUR;
    let expiry = BASE_NS + 3 * DAY;
    let mut registry = CandidateRegistry::new();
    // KR: SCENARIO_READY (WATCH), OBSERVING, DISCOVERED-then-CLOSED, and one
    // the deployment does not name.
    let kr_ready = discover(&mut registry, "KR:005930", t0);
    registry
        .advance(
            &kr_ready,
            stock_domain::candidate::CandidateState::Observing,
            t0 + HOUR,
        )
        .unwrap();
    registry
        .attach_scenario(
            &kr_ready,
            scenario(&kr_ready, "kr-1", 71_000, 68_500, 76_000, expiry),
            t0 + 2 * HOUR,
        )
        .unwrap();
    let kr_observing = discover(&mut registry, "KR:000660", t0 + 10);
    registry
        .advance(
            &kr_observing,
            stock_domain::candidate::CandidateState::Observing,
            t0 + HOUR + 10,
        )
        .unwrap();
    let kr_closed = discover(&mut registry, "KR:035720", t0 + 20);
    registry
        .close(
            &kr_closed,
            CandidateTerminalReason::HorizonExpired,
            t0 + 3 * HOUR,
        )
        .unwrap();
    let unattributed = discover(&mut registry, "KR:999999", t0 + 30);
    // US: the same depth.
    let us_ready = discover(&mut registry, "US:AAPL", t0 + 40);
    registry
        .advance(
            &us_ready,
            stock_domain::candidate::CandidateState::Observing,
            t0 + HOUR + 40,
        )
        .unwrap();
    registry
        .attach_scenario(
            &us_ready,
            scenario(&us_ready, "us-1", 23_150, 22_400, 24_800, expiry + HOUR),
            t0 + 2 * HOUR + 40,
        )
        .unwrap();
    let us_discovered = discover(&mut registry, "US:MSFT", t0 + 50);
    let us_closed = discover(&mut registry, "US:AMZN", t0 + 60);
    registry
        .close(
            &us_closed,
            CandidateTerminalReason::StructureLost,
            t0 + 4 * HOUR,
        )
        .unwrap();

    let candidates: Vec<CandidateCommit> = [
        &kr_ready,
        &kr_observing,
        &kr_closed,
        &unattributed,
        &us_ready,
        &us_discovered,
        &us_closed,
    ]
    .into_iter()
    .map(|id| CandidateCommit {
        record: record_of(&registry, id),
        expected_row_version: None,
    })
    .collect();
    let family = |instrument: &str, family: Family, at: i64| FamilyFact {
        instrument: InstrumentId::new(instrument).unwrap(),
        family,
        at: pit(at),
    };
    let decided = t0 + 3 * HOUR;
    let mut seq = world.runtime().runner_state().unwrap().issued_seq;
    let entry_item = format!("{}@{decided}", kr_ready.as_str());
    let root_id = format!("CANDIDATE_TRANSITION:{entry_item}");
    seq += 1;
    let root = link(
        "run-kr-1",
        StepKind::CandidateTransition,
        &entry_item,
        seq,
        None,
    );
    seq += 1;
    let child = link(
        "run-kr-1",
        StepKind::ScenarioRevision,
        &format!("scn-kr-1@1@{decided}"),
        seq,
        Some(&root_id),
    );
    let kr_position = format!("{ACCOUNT_KR}:lot-kr-1");
    let tick = TickCommit {
        tick_seq: 0,
        issued_seq: seq,
        journal: vec![json!({"tick": 1, "source": "fixture"})],
        truth_checkpoint: None, // Explicit display fixture without a common-truth feed delta.
        candidates,
        families: vec![
            family("KR:005930", Family::F02BreakoutContinuation, t0 + HOUR),
            family("US:AAPL", Family::F04PullbackContinuation, t0 + HOUR + 40),
        ],
        no_trades: vec![
            no_trade(
                &kr_ready,
                "KR:005930",
                decided,
                NoTradeReason::EntryNotTriggered,
                Quality::Healthy,
                "can_trigger",
            ),
            no_trade(
                &us_ready,
                "US:AAPL",
                decided + 40,
                NoTradeReason::DataNotReady,
                Quality::Stale,
                "OHLCV.D1",
            ),
        ],
        allocations: Vec::new(),
        runs: vec![RunOpening {
            run_id: "run-kr-1".into(),
            account_id: ACCOUNT_KR.into(),
            replay_mode: ReplayMode::Shadow,
            release_identity: "a".repeat(64),
        }],
        links: vec![root, child],
        positions: vec![
            PositionCommit {
                position_id: kr_position.clone(),
                account_id: ACCOUNT_KR.into(),
                lot_id: LotId::new("lot-kr-1").unwrap(),
                state: position_state("KR:005930", 30, 1_000, 950),
                sidecar: json!({"stage": 0, "sessions_seen": 1}),
                applied_cursor: 0,
                expected_row_version: None,
            },
            PositionCommit {
                position_id: format!("{ACCOUNT_US}:lot-us-1"),
                account_id: ACCOUNT_US.into(),
                lot_id: LotId::new("lot-us-1").unwrap(),
                state: position_state("US:MSFT", 12, 41_500, 40_200),
                sidecar: json!({"stage": 1, "sessions_seen": 2}),
                applied_cursor: 0,
                expected_row_version: None,
            },
        ],
        plans: Vec::new(),
        cancels: Vec::new(),
    };
    let now = world.tick();
    let mut tick = tick;
    tick.tick_seq = u64::try_from(now.monotonic_ns).unwrap();
    world
        .runtime()
        .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
        .unwrap();
    publish_display(&mut world, &registry, &kr_ready, &us_ready, decided);
    publish_health(&mut world, BASE_NS, true);

    let repo = legacy_repo::LegacyRepo::full("runtime-names");
    let mut importer = Importer::new(repo.root());
    importer.poll_at(legacy_repo::now_a());
    let names = NameIndex::build(
        &importer.sources.kr_master.outcome,
        &importer.sources.us_master.outcome,
    );
    let config = RuntimeConfig {
        state_dirs: vec![world.dir.0.clone()],
        shadow_configs: vec![shadow_config(&world.dir.0)],
    };
    Fixture {
        world,
        config,
        names,
        _repo: repo,
        kr_ready,
        kr_position,
    }
}

// ── goldens ─────────────────────────────────────────────────────────────────

/// Every temp path becomes `<state>` and every writer pid `<pid>`: what a
/// golden pins is the shape and the facts, not this machine.
fn normalized(value: &Value, state: &Path) -> Value {
    let text = state.display().to_string();
    let escaped = text.replace('\\', "\\\\");
    let raw = serde_json::to_string(value).unwrap();
    let raw = raw.replace(&escaped, "<state>").replace(&text, "<state>");
    let mut out: Value = serde_json::from_str(&raw).unwrap();
    scrub_pids(&mut out);
    slash_state_paths(&mut out);
    out
}

/// A golden pins the file under `<state>`, not this platform's separator.
fn slash_state_paths(value: &mut Value) {
    match value {
        Value::String(text) if text.starts_with("<state>") => *text = text.replace('\\', "/"),
        Value::Object(map) => map.values_mut().for_each(slash_state_paths),
        Value::Array(items) => items.iter_mut().for_each(slash_state_paths),
        _ => {}
    }
}

fn scrub_pids(value: &mut Value) {
    match value {
        Value::Object(map) => {
            if map.contains_key("writer") && map.contains_key("heartbeat_at") {
                map.insert("pid".into(), Value::String("<pid>".into()));
            }
            for item in map.values_mut() {
                scrub_pids(item);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(scrub_pids),
        _ => {}
    }
}

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/runtime/golden")
}

fn golden(name: &str, actual: &Value) {
    let path = golden_dir().join(format!("{name}.json"));
    if std::env::var_os("STOCK_HOST_UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_string_pretty(actual).unwrap() + "\n").unwrap();
        return;
    }
    let text = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "missing golden {} — run with STOCK_HOST_UPDATE_GOLDEN=1 and review it",
            path.display()
        )
    });
    let expected: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(actual, &expected, "golden {name} differs");
}

fn files_json(output: &ModelOutput) -> Value {
    Value::Array(
        output
            .files
            .iter()
            .map(|f| json!({"name": f.name, "path": f.path, "status": f.status.code(), "blank_reason": f.blank_reason}))
            .collect(),
    )
}

fn model_golden(name: &str, output: &ModelOutput, state: &Path) {
    golden(
        name,
        &normalized(
            &json!({"data": output.data, "files": files_json(output)}),
            state,
        ),
    );
}

fn answer_golden(name: &str, answer: runtime::Answer, state: &Path) -> Value {
    let (data, files) = answer.unwrap();
    let files: Vec<Value> = files
        .iter()
        .map(|f| json!({"name": f.name, "path": f.path, "status": f.status.code(), "blank_reason": f.blank_reason}))
        .collect();
    let out = normalized(&json!({"data": data, "files": files}), state);
    golden(name, &out);
    out
}

#[test]
fn golden_runner_models_for_both_markets() {
    let fx = fixture();
    let state = fx.world.dir.0.clone();
    let read = RuntimeRead::poll(&fx.config, NOW_US);
    let kr = runtime::auto(&read, "KR", &fx.names);
    let us = runtime::auto(&read, "US", &fx.names);
    model_golden("runtime_auto_kr", &kr, &state);
    model_golden("runtime_auto_us", &us, &state);
    model_golden(
        "runtime_account_kr",
        &runtime::account(&read, "KR", &fx.names),
        &state,
    );
    model_golden(
        "runtime_account_us",
        &runtime::account(&read, "US", &fx.names),
        &state,
    );
    model_golden("runtime_health", &runtime::system(&read), &state);
    golden(
        "safety_runner_rust",
        &normalized(&runtime::runner_block(&read), &state),
    );

    // What the goldens must say, in words: both markets READY at one depth,
    // capital strictly per market, lanes in kernel order, the unattributed
    // candidate on both tabs, the runner alive.
    for (data, market, account) in [(&kr.data, "KR", ACCOUNT_KR), (&us.data, "US", ACCOUNT_US)] {
        assert_eq!(
            data["runtime_source"]["status"], "READY",
            "{market}: {}",
            data["runtime_source"]
        );
        assert_eq!(data["runtime_source"]["kind"], "RUNTIME");
        assert_eq!(
            data["runtime_source"]["deployments"][0]["runtime"]["generation"],
            stock_domain::sqlite::RUNTIME_SCHEMA_VERSION
        );
        assert_eq!(
            data["runtime_source"]["deployments"][0]["execution"]["generation"],
            stock_domain::sqlite::EXECUTION_SCHEMA_VERSION
        );
        assert!(data["runtime_source"]["as_of"].is_string());
        assert_eq!(data["account"]["account_id"], account);
        assert_eq!(data["waiting"].as_array().unwrap().len(), 1, "{market}");
        assert_eq!(data["positions"].as_array().unwrap().len(), 1, "{market}");
        assert_eq!(data["lanes"]["closed_total"], 1, "{market}");
        assert_eq!(data["unattributed"]["instruments"], json!(["KR:999999"]));
        let states: Vec<String> = data["lanes"]["open"]
            .as_array()
            .unwrap()
            .iter()
            .map(|lane| {
                format!(
                    "{}:{}",
                    lane["state"].as_str().unwrap(),
                    lane["entry_state"].as_str().unwrap_or("")
                )
            })
            .collect();
        assert_eq!(
            states,
            [
                "DISCOVERED:",
                "OBSERVING:",
                "SCENARIO_READY:WATCH",
                "SCENARIO_READY:ARMED",
                "SCENARIO_READY:TRIGGERED",
                "SCENARIO_READY:ORDER_PENDING",
                "SCENARIO_READY:ACTIVE"
            ]
        );
        assert_eq!(data["no_trade"]["counts"].as_array().unwrap().len(), 9);
        // 2026-09-29: the latest verdict per candidate and the reason mix per
        // date (each market's fixture has one record, on one date).
        let by_candidate = data["no_trade"]["by_candidate"].as_array().unwrap();
        assert_eq!(by_candidate.len(), 1, "{market}");
        assert_eq!(data["no_trade"]["by_candidate_total"], 1);
        assert_eq!(by_candidate[0]["verdicts"], 1);
        assert_eq!(by_candidate[0]["open"], true, "the candidate is still open");
        assert_eq!(by_candidate[0]["state"], "SCENARIO_READY");
        let by_date = data["no_trade"]["by_date"].as_array().unwrap();
        assert_eq!(by_date.len(), 1);
        assert_eq!(by_date[0]["total"], 1);
        assert_eq!(by_date[0]["candidates"], 1);
        let reason = if market == "KR" {
            "ENTRY_NOT_TRIGGERED"
        } else {
            "DATA_NOT_READY"
        };
        let counted: Vec<&Value> = by_date[0]["reasons"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["count"] != 0)
            .collect();
        assert_eq!(counted, vec![&json!({"reason": reason, "count": 1})]);
        // The funnel: stage names in order, each with its basis; a later
        // stage never counts more open candidates than an earlier one.
        let stages = data["funnel"]["stages"].as_array().unwrap();
        let names: Vec<&str> = stages
            .iter()
            .map(|s| s["stage"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "CANDIDATES",
                "SCENARIO_READY",
                "ARMED",
                "TRIGGERED",
                "ORDERS_WAITING",
                "ORDERS_TODAY",
                "FILLS_TODAY"
            ]
        );
        let open: Vec<i64> = stages[..4]
            .iter()
            .map(|s| s["count"].as_i64().unwrap())
            .collect();
        assert!(open.windows(2).all(|w| w[0] >= w[1]), "{open:?}");
        assert_eq!(stages[0]["basis"], "OPEN_NOW");
        assert_eq!(stages[6]["basis"], "TODAY");
    }
    assert_eq!(
        kr.data["funnel"]["stages"][6]["count"], 1,
        "the KR BUY filled today"
    );
    assert_eq!(kr.data["account"]["currency"], "KRW");
    assert_eq!(us.data["account"]["currency"], "USD");
    assert_eq!(us.data["account"]["opening"], "15000.00");
    assert_eq!(kr.data["waiting"][0]["scenario"]["entry"], "71000");
    assert_eq!(
        kr.data["today"]["fills"]["buy"], 1,
        "the KR BUY filled today"
    );
    assert_eq!(us.data["today"]["fills"]["buy"], 0);
    let runner = runtime::runner_block(&read);
    assert_eq!(runner["alive"], true, "{runner}");
    assert_eq!(runner["source"], "RUST_RUNTIME");
    assert_eq!(runner["pid"], 4101);
    assert_eq!(runner["heartbeat_age_sec"], 2.0);

    // The request-time routes, one golden each.
    answer_golden(
        "runtime_lane_kr_closed",
        runtime::lane(
            &fx.config,
            &fx.names,
            Some("KR"),
            Some("CLOSED"),
            None,
            None,
        ),
        &state,
    );
    let candidate = answer_golden(
        "runtime_candidate_kr",
        runtime::candidate(&fx.config, &fx.names, Some(fx.kr_ready.as_str()), NOW_US),
        &state,
    );
    assert_eq!(
        candidate["data"]["tape_links"].as_array().unwrap().len(),
        1,
        "the entry link names the candidate"
    );
    assert_eq!(candidate["data"]["no_trades"].as_array().unwrap().len(), 1);
    let position = answer_golden(
        "runtime_position_kr",
        runtime::position(&fx.config, &fx.names, Some(&fx.kr_position), NOW_US),
        &state,
    );
    assert_eq!(position["data"]["position"]["qty"], "30");

    // The runner's display facts, as the rows carry them (generation 10).
    let kr_row = &kr.data["waiting"][0];
    assert_eq!(kr_row["current"]["price"], "1020");
    assert_eq!(kr_row["current"]["source"], "TRADE");
    assert_eq!(kr_row["current"]["status"], "LIVE");
    assert_eq!(kr_row["distance"]["entry"]["price"], "71000");
    let us_row = &us.data["waiting"][0];
    assert_eq!(us_row["current"]["source"], "BOOK_MID");
    assert_eq!(
        us_row["current"]["status"], "STALE",
        "a 120 s book is past the 30 s tolerance"
    );
    let lot = &kr.data["positions"][0]["valuation"];
    assert_eq!(lot["market_value"], "30600");
    assert_eq!(lot["unrealized_gross"], "600");
    assert!(lot["close_fee"].as_str().is_some_and(|fee| fee != "0"));
    assert_eq!(kr.data["valuation"]["status"], "LIVE");
    assert!(kr.data["valuation"]["nav_mark"].is_string());
    assert_eq!(
        us.data["positions"][0]["valuation"]["blank_reason"],
        "러너가 이 로트의 평가를 게시하지 않음 — 열린 로트가 아님(수량 0) 또는 게시 전",
        "a position_state row with no open lot has no lot valuation"
    );
    let health = runtime::system(&read);
    assert_eq!(health.data["heartbeats"][0]["execution_mode"], "SHADOW");
    assert_eq!(health.data["heartbeats"][0]["status"], "LIVE");
    assert_eq!(health.data["execution_mode"]["mode"], "SHADOW");
    for gap in health.data["gaps"].as_array().unwrap() {
        assert_ne!(gap["field"], "runtime_heartbeat");
        assert_ne!(gap["field"], "execution_mode");
    }
    answer_golden(
        "runtime_no_trade_us",
        runtime::no_trade(
            &fx.config,
            &fx.names,
            Some("US"),
            None,
            None,
            None,
            None,
            NOW_US,
        ),
        &state,
    );
}

// ── hostile inputs ──────────────────────────────────────────────────────────

fn temp(tag: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("surface-runtime-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

/// A file of another generation (older or newer) is NOT_READY with the
/// generation it has — its sections are `null`, never empty — and a folder
/// with no database is MISSING, and the adapter creates nothing in it.
#[test]
fn another_generation_or_no_database_is_not_ready_never_empty() {
    for generation in [9_i64, 11] {
        let dir = temp(&format!("gen{generation}"));
        let conn = rusqlite::Connection::open(dir.join("runtime.sqlite")).unwrap();
        conn.pragma_update(None, "user_version", generation)
            .unwrap();
        drop(conn);
        let config = RuntimeConfig {
            state_dirs: vec![dir.clone()],
            shadow_configs: vec![],
        };
        let read = RuntimeRead::poll(&config, NOW_US);
        let auto = runtime::auto(&read, "KR", &NameIndex::default());
        let source = &auto.data["runtime_source"];
        assert_eq!(source["status"], "NOT_READY");
        assert_eq!(source["deployments"][0]["runtime"]["status"], "UNREADABLE");
        assert_eq!(
            source["deployments"][0]["runtime"]["generation"],
            generation
        );
        assert!(
            source["blank_reason"]
                .as_str()
                .unwrap()
                .contains(&format!("세대 {generation}")),
            "{source}"
        );
        for key in [
            "lanes",
            "waiting",
            "observing",
            "no_trade",
            "positions",
            "account",
        ] {
            assert_eq!(auto.data[key], Value::Null, "{key} is unknown, not empty");
        }
        let account = runtime::account(&read, "KR", &NameIndex::default());
        assert_eq!(account.data["lots"], Value::Null);
        assert_eq!(account.data["fills"], Value::Null);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    let dir = temp("empty");
    let config = RuntimeConfig {
        state_dirs: vec![dir.clone()],
        shadow_configs: vec![],
    };
    let read = RuntimeRead::poll(&config, NOW_US);
    let system = runtime::system(&read);
    assert_eq!(system.data["runtime_source"]["status"], "NOT_READY");
    assert_eq!(
        system.data["runtime_source"]["deployments"][0]["runtime"]["status"],
        "MISSING"
    );
    assert_eq!(system.data["supervisors"][0]["status"], "MISSING");
    let runner = runtime::runner_block(&read);
    assert_eq!(runner["alive"], Value::Null, "unknown is not dead");
    assert!(
        runner["blank_reason"]
            .as_str()
            .unwrap()
            .contains("stockctl.json")
    );
    let created: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
    assert!(created.is_empty(), "the adapter created {created:?}");
    std::fs::remove_dir_all(&dir).unwrap();

    // No deployment named at all: NOT_CONFIGURED, and the legacy runner stays.
    let read = RuntimeRead::poll(&RuntimeConfig::default(), NOW_US);
    let auto = runtime::auto(&read, "US", &NameIndex::default());
    assert_eq!(auto.data["runtime_source"]["status"], "NOT_CONFIGURED");
    assert_eq!(auto.data["lanes"], Value::Null);
    let mut safety = ModelOutput {
        data: json!({"runner": {"alive": false, "pid": 1}}),
        files: Vec::new(),
        volatile: &[],
    };
    runtime::apply_runner(&mut safety, &read);
    assert_eq!(
        safety.data["runner"],
        json!({"alive": false, "pid": 1, "source": "LEGACY_PID"})
    );
}

/// The reader never holds the writer back: with a read transaction of the
/// adapter's own connection open, the runtime still commits, and the
/// connection refuses to write.
#[test]
fn the_reader_never_blocks_the_runtime_writer() {
    let mut fx = fixture();
    let (file, conn) = runtime::read::open_checked(
        &fx.world.dir.0,
        runtime::read::RUNTIME_DB,
        stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
    );
    assert_eq!(file.status.code(), "OK");
    let conn = conn.unwrap();
    let tx = conn.unchecked_transaction().unwrap();
    let before: i64 = tx
        .query_row("SELECT count(*) FROM runner_journal", [], |r| r.get(0))
        .unwrap();
    let now = fx.world.tick();
    let issued = fx.world.runtime().runner_state().unwrap().issued_seq;
    let tick = TickCommit {
        tick_seq: u64::try_from(now.monotonic_ns).unwrap(),
        issued_seq: issued,
        journal: vec![json!({"tick": 2})],
        ..TickCommit::default()
    };
    fx.world
        .runtime()
        .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
        .expect("the writer commits while the reader's transaction is open");
    let during: i64 = tx
        .query_row("SELECT count(*) FROM runner_journal", [], |r| r.get(0))
        .unwrap();
    assert_eq!(during, before, "the reader keeps its snapshot");
    drop(tx);
    let after: i64 = conn
        .query_row("SELECT count(*) FROM runner_journal", [], |r| r.get(0))
        .unwrap();
    assert_eq!(after, before + 1);
    assert!(
        conn.execute("DELETE FROM engine_sequence", []).is_err(),
        "query_only"
    );
    let lease_pid: i64 = conn
        .query_row("SELECT pid FROM writer_lease", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        lease_pid,
        i64::from(std::process::id()),
        "the lease is still the runtime's"
    );
}

/// The runner reads alive only from a fresh supervisor document whose runtime
/// child runs: a frozen document is unknown, an exited child is dead.
#[test]
fn runner_liveness_follows_the_supervisor_documents() {
    let mut fx = fixture();
    // The supervisor stopped writing 16 s before the poll (budget 15 s).
    publish_health(&mut fx.world, NOW_US * 1_000 - 16_000_000_000, true);
    let runner = runtime::runner_block(&RuntimeRead::poll(&fx.config, NOW_US));
    assert_eq!(runner["alive"], Value::Null, "{runner}");
    assert!(
        runner["blank_reason"]
            .as_str()
            .unwrap()
            .contains("갱신되지 않음")
    );
    let system = runtime::system(&RuntimeRead::poll(&fx.config, NOW_US));
    assert_eq!(system.data["supervisors"][0]["status"], "STALE");
    assert!(
        system.data["services"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["status"] == "STALE")
    );

    publish_health(&mut fx.world, NOW_US * 1_000, false);
    let runner = runtime::runner_block(&RuntimeRead::poll(&fx.config, NOW_US));
    assert_eq!(runner["alive"], false);
    assert!(
        runner["blank_reason"]
            .as_str()
            .unwrap()
            .contains("종료(코드 3)"),
        "{runner}"
    );
}

/// Request-time parameters outside the contract are refused, unknown ids are
/// 404-shaped, and a lane is read in the kernel's vocabulary only.
#[test]
fn request_time_reads_refuse_what_the_contract_does_not_name() {
    let fx = fixture();
    let names = &fx.names;
    let invalid = |answer: runtime::Answer, code: &str| match answer {
        Err(runtime::Refused::Invalid(found, _)) => assert_eq!(found, code),
        other => panic!("expected {code}, got {other:?}"),
    };
    invalid(
        runtime::lane(&fx.config, names, Some("JP"), Some("CLOSED"), None, None),
        "INVALID_MARKET",
    );
    invalid(
        runtime::lane(&fx.config, names, Some("KR"), Some("WATCHING"), None, None),
        "INVALID_LANE",
    );
    invalid(
        runtime::lane(
            &fx.config,
            names,
            Some("KR"),
            Some("CLOSED:SOMETIME"),
            None,
            None,
        ),
        "INVALID_LANE",
    );
    invalid(
        runtime::lane(
            &fx.config,
            names,
            Some("KR"),
            Some("CLOSED"),
            None,
            Some("201"),
        ),
        "INVALID_LIMIT",
    );
    invalid(
        runtime::no_trade(
            &fx.config,
            names,
            Some("KR"),
            Some("BAD_LUCK"),
            None,
            None,
            None,
            NOW_US,
        ),
        "INVALID_REASON",
    );
    invalid(
        runtime::no_trade(
            &fx.config,
            names,
            Some("KR"),
            None,
            Some("2026-02-30"),
            None,
            None,
            NOW_US,
        ),
        "INVALID_DATE",
    );
    assert!(matches!(
        runtime::candidate(&fx.config, names, Some("nope"), NOW_US),
        Err(runtime::Refused::NotFound(_))
    ));
    assert!(matches!(
        runtime::position(&fx.config, names, Some("nope"), NOW_US),
        Err(runtime::Refused::NotFound(_))
    ));
    let (data, _) = runtime::lane(
        &fx.config,
        names,
        Some("US"),
        Some("SCENARIO_READY:WATCH"),
        None,
        None,
    )
    .unwrap();
    assert_eq!(data["total_count"], 1);
    assert_eq!(data["rows"][0]["instrument_id"], "US:AAPL");
}

// ── several accounts in one market (모의투자 tab, U6) ──────────────────────

const PAPER_ACCOUNT: &str = "KR-PAPER-1";

/// A second deployment holding one KR account whose runner heartbeat states
/// `mode`. The schema's CHECK does not admit `PAPER` yet (the paper venue is
/// another session's work), so the row is planted with the CHECK off — the
/// adapter must read whatever string the column holds.
fn paper_deployment(mode: &str) -> World {
    let mut paper = World::new();
    paper.initialize(&stock_execution::AccountKey::new(PAPER_ACCOUNT, MarketId::Kr).unwrap());
    drop(paper.execd.take());
    drop(paper.runtime.take());
    let conn = paper.db(stock_runtime::lifecycle::ServiceKind::Runtime);
    conn.pragma_update(None, "ignore_check_constraints", true)
        .unwrap();
    conn.execute(
        "INSERT INTO runtime_heartbeat (writer, pid, sequence, execution_mode, sent_at_ns, phase)
         VALUES ('STOCK_RUNTIME', 4201, 1, ?1, ?2, 'READY')",
        rusqlite::params![mode, BASE_NS],
    )
    .unwrap();
    paper
}

fn venue_of<'v>(data: &'v Value, account: &str) -> &'v Value {
    data["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["account_id"] == account)
        .unwrap_or_else(|| panic!("{account} not in {}", data["accounts"]))
}

/// Two accounts in KR (the Shadow deployment's and a paper deployment's):
/// no request fails, the default stays the Shadow account with the same book
/// as when it was alone, `account=` reads only the named account, and an
/// unknown account is not found.
#[test]
fn a_second_account_in_a_market_leaves_the_shadow_default_and_is_named_by_account() {
    let fx = fixture();
    let names = &fx.names;
    let alone = RuntimeRead::poll(&fx.config, NOW_US);
    let alone_auto = runtime::auto(&alone, "KR", names);
    let alone_account = runtime::account(&alone, "KR", names);
    assert_eq!(alone_auto.data["account_id"], ACCOUNT_KR);
    let shadow = venue_of(&alone_auto.data, ACCOUNT_KR);
    assert_eq!(shadow["venue_kind"], "SHADOW");
    assert_eq!(shadow["execution_mode"], "SHADOW");
    assert_eq!(alone_auto.data["broker"], Value::Null);

    let paper = paper_deployment("PAPER");
    let mut config = fx.config.clone();
    config.state_dirs.push(paper.dir.0.clone());
    let read = RuntimeRead::poll(&config, NOW_US);

    // Default: the Shadow account, READY, the same book; both accounts listed.
    let auto = runtime::auto(&read, "KR", names);
    assert_eq!(
        auto.data["runtime_source"]["status"], "READY",
        "{}",
        auto.data["runtime_source"]
    );
    assert_eq!(auto.data["account_id"], ACCOUNT_KR);
    for key in [
        "account",
        "control",
        "positions",
        "valuation",
        "today",
        "tape",
    ] {
        assert_eq!(auto.data[key], alone_auto.data[key], "{key}");
    }
    assert_eq!(auto.data["gaps"], alone_auto.data["gaps"]);
    assert_eq!(auto.data["accounts"].as_array().unwrap().len(), 2);
    let listed = venue_of(&auto.data, PAPER_ACCOUNT);
    assert_eq!(listed["venue_kind"], "KIS_PAPER");
    assert_eq!(listed["execution_mode"], "PAPER");
    assert_eq!(listed["execution_mode_source"], "RUNTIME_HEARTBEAT");
    assert_eq!(venue_of(&auto.data, ACCOUNT_KR)["venue_kind"], "SHADOW");
    let account = runtime::account(&read, "KR", names);
    assert_eq!(account.data["account_id"], ACCOUNT_KR);
    for key in [
        "account",
        "lots",
        "orders",
        "fills",
        "reservations",
        "gaps",
        "combined",
    ] {
        assert_eq!(account.data[key], alone_account.data[key], "{key}");
    }
    // The US market is untouched by a KR account.
    assert_eq!(
        runtime::auto(&read, "US", names).data["account_id"],
        ACCOUNT_US
    );

    // account=KR-PAPER-1: that account's rows only, the broker fields declared.
    let (data, _) =
        runtime::auto_named(&config, names, Some("KR"), Some(PAPER_ACCOUNT), NOW_US).unwrap();
    assert_eq!(data["account_id"], PAPER_ACCOUNT);
    assert_eq!(data["account"]["account_id"], PAPER_ACCOUNT);
    assert_eq!(
        data["positions"],
        json!([]),
        "the Shadow position is not the paper account's"
    );
    assert_eq!(data["runtime_source"]["status"], "READY");
    assert_eq!(
        data["broker"],
        json!({"broker_cash": null, "broker_cash_as_of": null, "broker_order_id": null,
               "unknown_orders": null, "reconcile_divergence": null})
    );
    let gap_fields: Vec<&str> = data["gaps"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|g| g["field"].as_str())
        .collect();
    for field in [
        "broker_cash",
        "broker_cash_as_of",
        "broker_order_id",
        "unknown_orders",
        "reconcile_divergence",
    ] {
        assert!(gap_fields.contains(&field), "{field} in {gap_fields:?}");
    }
    let (data, _) =
        runtime::account_named(&config, names, Some("KR"), Some(PAPER_ACCOUNT), NOW_US).unwrap();
    assert_eq!(data["account"]["account_id"], PAPER_ACCOUNT);
    assert_eq!(data["account"]["opening"], OPENING.to_string());
    assert_eq!(data["lots"], json!([]));
    assert_eq!(data["orders"], json!([]));
    assert_eq!(data["fills"], json!([]));
    assert_eq!(data["combined"], Value::Null);
    assert!(data["combined_blank_reason"].is_string());
    assert!(
        !data["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["field"] == "broker_account"),
        "a paper account is not called a Shadow book"
    );
    // account= naming the Shadow account is the default's book, read on request.
    let (data, _) =
        runtime::account_named(&config, names, Some("KR"), Some(ACCOUNT_KR), NOW_US).unwrap();
    assert_eq!(data["lots"], alone_account.data["lots"]);

    // Unknown, other-market and empty accounts.
    assert!(matches!(
        runtime::account_named(&config, names, Some("KR"), Some("NOPE"), NOW_US),
        Err(runtime::Refused::NotFound(_))
    ));
    assert!(matches!(
        runtime::auto_named(&config, names, Some("US"), Some(PAPER_ACCOUNT), NOW_US),
        Err(runtime::Refused::NotFound(_))
    ));
    assert!(matches!(
        runtime::auto_named(&config, names, Some("KR"), Some(""), NOW_US),
        Err(runtime::Refused::Invalid("INVALID_ACCOUNT", _))
    ));
    drop(paper);

    // A mode string outside the vocabulary is UNKNOWN with the raw string, and
    // it never becomes the default.
    let odd = paper_deployment("YOLO");
    let mut config = fx.config.clone();
    config.state_dirs.push(odd.dir.0.clone());
    let read = RuntimeRead::poll(&config, NOW_US);
    let auto = runtime::auto(&read, "KR", names);
    assert_eq!(auto.data["account_id"], ACCOUNT_KR);
    let listed = venue_of(&auto.data, PAPER_ACCOUNT);
    assert_eq!(listed["venue_kind"], "UNKNOWN");
    assert_eq!(listed["execution_mode"], "YOLO");
    assert!(listed["blank_reason"].as_str().unwrap().contains("YOLO"));
}

/// Two KR accounts in one deployment: the process-wide heartbeat mode is not
/// pinned on either; the one with SHADOW orders is the default, the other is
/// UNKNOWN with the reason.
#[test]
fn a_heartbeat_mode_is_not_spread_over_two_accounts_of_one_deployment() {
    let mut fx = fixture();
    fx.world
        .initialize(&stock_execution::AccountKey::new("KR-ACCT-2", MarketId::Kr).unwrap());
    let read = RuntimeRead::poll(&fx.config, NOW_US);
    let auto = runtime::auto(&read, "KR", &fx.names);
    assert_eq!(auto.data["account_id"], ACCOUNT_KR);
    let first = venue_of(&auto.data, ACCOUNT_KR);
    assert_eq!(
        (
            first["venue_kind"].as_str(),
            first["execution_mode_source"].as_str()
        ),
        (Some("SHADOW"), Some("ORDERS"))
    );
    let second = venue_of(&auto.data, "KR-ACCT-2");
    assert_eq!(second["venue_kind"], "UNKNOWN");
    assert_eq!(second["execution_mode"], Value::Null);
    assert!(
        second["blank_reason"]
            .as_str()
            .unwrap()
            .contains("귀속할 수 없고"),
        "{second}"
    );
    // The default model of the market still reads as the Shadow book …
    assert_eq!(auto.data["broker"], Value::Null);
    // … and the undetermined account, named, is not presented as one.
    let (data, _) =
        runtime::account_named(&fx.config, &fx.names, Some("KR"), Some("KR-ACCT-2"), NOW_US)
            .unwrap();
    assert!(data["broker"].is_object(), "{}", data["broker"]);
    assert!(
        !data["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["field"] == "broker_account")
    );
}

// ── HTTP ────────────────────────────────────────────────────────────────────

async fn get(addr: SocketAddr, path: &str) -> (u16, Value) {
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut raw))
        .await
        .expect("response within 10 s")
        .unwrap();
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8(raw[..split].to_vec()).unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    let mut body = raw[split + 4..].to_vec();
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        let mut out = Vec::new();
        let mut data = &body[..];
        loop {
            let end = data.windows(2).position(|w| w == b"\r\n").unwrap();
            let size = usize::from_str_radix(std::str::from_utf8(&data[..end]).unwrap().trim(), 16)
                .unwrap();
            data = &data[end + 2..];
            if size == 0 {
                break;
            }
            out.extend_from_slice(&data[..size]);
            data = &data[size + 2..];
        }
        body = out;
    }
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_server_serves_runner_models_as_runtime_source() {
    let fx = fixture();
    let repo = legacy_repo::LegacyRepo::full("runtime-http");
    let running = start(ServeConfig {
        bind: parse_bind("127.0.0.1:0").unwrap(),
        repo_root: repo.root().to_path_buf(),
        assets: repo.root().join("dist"),
        poll: Duration::from_millis(100),
        runtime: fx.config.clone(),
    })
    .await
    .unwrap();
    let addr = running.addr;
    for market in ["KR", "US"] {
        let (status, body) = get(addr, &format!("/api/v1/runtime/auto?market={market}")).await;
        assert_eq!(status, 200);
        assert_eq!(body["schema"], "ui.runtime_auto.v1");
        assert_eq!(body["source"]["kind"], "RUNTIME");
        assert_eq!(body["data"]["market"], market);
        let (status, body) = get(addr, &format!("/api/v1/runtime/account?market={market}")).await;
        assert_eq!(status, 200);
        assert_eq!(body["schema"], "ui.runtime_account.v1");
    }
    // account= is read on request: the named account, an unknown one 404, an empty one 422.
    for route in ["auto", "account"] {
        let (status, body) = get(
            addr,
            &format!("/api/v1/runtime/{route}?market=KR&account={ACCOUNT_KR}"),
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["schema"], format!("ui.runtime_{route}.v1"));
        assert_eq!(body["source"]["kind"], "RUNTIME");
        assert_eq!(body["data"]["account_id"], ACCOUNT_KR);
        let (status, body) = get(
            addr,
            &format!("/api/v1/runtime/{route}?market=KR&account=NOPE"),
        )
        .await;
        assert_eq!(
            (status, body["error_code"].as_str()),
            (404, Some("RUNTIME_NOT_FOUND"))
        );
        let (status, _) = get(addr, &format!("/api/v1/runtime/{route}?market=KR&account=")).await;
        assert_eq!(status, 422);
        let (status, _) = get(
            addr,
            &format!("/api/v1/runtime/{route}?market=JP&account={ACCOUNT_KR}"),
        )
        .await;
        assert_eq!(status, 422);
    }
    let (status, body) = get(addr, "/api/v1/runtime/system").await;
    assert_eq!(
        (status, body["schema"].as_str()),
        (200, Some("ui.runtime_health.v1"))
    );
    let (status, body) = get(addr, "/api/v1/safety").await;
    assert_eq!(status, 200);
    assert_eq!(
        body["source"]["kind"], "LEGACY_IMPORT",
        "the shell model keeps its source"
    );
    assert_eq!(body["data"]["runner"]["source"], "RUST_RUNTIME");
    let (status, _) = get(addr, "/api/v1/runtime/auto?market=JP").await;
    assert_eq!(status, 422);
    let (status, body) = get(
        addr,
        &format!(
            "/api/v1/runtime/candidate?id={}",
            fx.kr_ready.as_str().replace(':', "%3A").replace('@', "%40")
        ),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["schema"], "ui.runtime_candidate.v1");
    let (status, _) = get(addr, "/api/v1/runtime/position?id=missing").await;
    assert_eq!(status, 404);
    let (status, body) = get(addr, "/api/v1/runtime/lane?market=KR&lane=CLOSED").await;
    assert_eq!(status, 200);
    assert_eq!(body["data"]["total_count"], 1);
    // The server's clock is the wall clock: the fixture's refusals (world time)
    // are outside the 23-day window, and that is said, not shown as zero rows.
    let (status, body) = get(addr, "/api/v1/runtime/no-trade?market=KR").await;
    assert_eq!(status, 200);
    assert_eq!(body["schema"], "ui.runtime_no_trade.v1");
    assert_eq!(body["data"]["date"], Value::Null);
    assert_eq!(body["data"]["blank_reason"], "최근 23일 미진입 기록 없음");
    // Holding events: the fixture's heartbeat is world time, years before the wall clock — the
    // runner is not serving, so the holdings are unknown, not empty.
    let (status, body) = get(addr, "/api/v1/runtime/holding-events?market=KR").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["schema"], "ui.runtime_holding_events.v1");
    assert_eq!(body["source"]["kind"], "RUNTIME");
    assert_eq!(
        body["data"]["holdings_source"]["status"],
        "RUNTIME_NOT_SERVING"
    );
    assert_eq!(body["data"]["holdings"], Value::Null);
    let (status, _) = get(addr, "/api/v1/runtime/holding-events?market=JP").await;
    assert_eq!(status, 422);
    running.stop().await.unwrap();
}
