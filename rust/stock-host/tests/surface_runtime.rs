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
use stock_host::execution::{CandidateCommit, CrashPoint, PositionCommit, TickCommit};
use stock_host::legacy_import::Importer;
use stock_host::supervisor::health::{self, ChildHealth, ChildMeta, Phase, SupervisorHealth};
use stock_host::supervisor::legacy::LegacyScan;
use stock_host::surface_http::blank;
use stock_host::surface_http::briefing::NameIndex;
use stock_host::surface_http::models::ModelOutput;
use stock_host::surface_http::runtime::{self, RuntimeConfig, RuntimeRead};
use stock_host::surface_http::{ServeConfig, parse_bind, start};
use stock_position::{
    EntryOpen, LadderStage, OrderId, PlannedLadder, PositionOpen, PositionState, Reservation,
    ReservationClass, Sleeve,
};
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

/// G-07: a lot whose entry has not filled holds nothing (`OPEN` while its buy can fill) — the
/// row says it is not held and why; a lot with shares is held.
#[test]
fn a_lot_whose_entry_has_not_filled_is_not_held() {
    let row = |state: PositionState| {
        runtime::position_row(
            &runtime::read::Position {
                position_id: "KR-ACCT-1:lot-entry".into(),
                account_id: ACCOUNT_KR.into(),
                instrument_id: "KR:005930".into(),
                lot_id: "lot-entry".into(),
                applied_cursor: 1,
                row_version: 1,
                updated_at_ns: 1_000,
                state,
                state_raw: Value::Null,
                sidecar: json!({}),
            },
            &Default::default(),
            &NameIndex::default(),
        )
    };
    let waiting = PositionState::open_entry(EntryOpen {
        pin: pin("W01"),
        instrument_id: InstrumentId::new("KR:005930").unwrap(),
        order_id: OrderId::new("sim:entry-1").unwrap(),
        qty: qty(30),
        limit_price: price(1_000),
        initial_stop: Some(price(950)),
        initial_risk_1r: money(1_500),
        ladder: PlannedLadder::empty(),
        sleeve: Sleeve::Swing,
        reservation: Reservation::new(ReservationClass::HardReserved, qty(30), price(1_000))
            .unwrap(),
        opened_at_seq: ordering(1),
        clock_ns: 1_000,
    })
    .unwrap();
    let entry = row(waiting);
    assert_eq!(entry["held"], false, "{entry}");
    assert!(
        entry["not_held_reason"]
            .as_str()
            .is_some_and(|why| why.starts_with("진입 대기")),
        "{entry}"
    );
    let held = row(position_state("KR:005930", 30, 1_000, 950));
    assert_eq!(
        (held["held"].clone(), held["not_held_reason"].clone()),
        (json!(true), Value::Null)
    );
    // `{}` is no record the runner wrote: the row says it could not read it where it reads it.
    for key in ["scenario_revision_now", "zone"] {
        assert_eq!(held[key], Value::Null, "{held}");
        assert_eq!(
            held[format!("{key}_blank_reason")]["code"],
            "ERROR",
            "{held}"
        );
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
        orphan_count: Some(0),
        orphans: Vec::new(),
        degraded_children: Some(Vec::new()),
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
            restarts_total: Some(0),
            health_stale: false,
            drain_observed: false,
            unrecognised_output: 0,
            exit_code: if running { None } else { Some(3) },
            fault: None,
            adopted: None,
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
fn publish_display(world: &mut World) {
    let now = world.tick();
    world
        .runtime()
        .write_runtime_heartbeat(4101, 7, ExecutionMode::Shadow, now)
        .unwrap();
    // Generation 29 keeps no display valuation: the desk's marks are the collector's live quotes
    // (`live_view.v2.sqlite`). KR:005930 printed 1 020 three seconds before the read (fresh);
    // US:AAPL 23 210 two minutes before it (past the 30 s quote tolerance: STALE); US:MSFT none.
    let mut store = stock_stream::live::store::LiveStore::open(&world.dir.0).unwrap();
    let quote = |market: MarketId, symbol: &str, price: i64, at_ns: i64| {
        stock_stream::live::store::LiveQuote {
            market,
            symbol: symbol.to_string(),
            session: None,
            venue: "J".to_string(),
            source: stock_stream::live::store::QuoteSource::KisWs,
            price_scale: 0,
            facts: stock_stream::live::fetch::QuoteFacts {
                price: Some(price),
                quoted_at_ns: Some(at_ns),
                ..Default::default()
            },
            price_received_ns: Some(at_ns),
            book_received_ns: None,
        }
    };
    let now_ns = NOW_US * 1_000;
    for q in [
        quote(MarketId::Kr, "005930", 1_020, now_ns - 3_000_000_000),
        quote(MarketId::Us, "AAPL", 23_210, now_ns - 120_000_000_000),
    ] {
        store.write(None, Some(&q), &[]).unwrap();
    }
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
            scenario(&kr_ready, "kr-1", 1_050, 980, 1_150, expiry),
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
    let seq = world.runtime().runner_state().unwrap().issued_seq;
    let kr_position = format!("{ACCOUNT_KR}:lot-kr-1");
    // The lots' management memory: KR at its entry's stage, X 960 over H 950 (cushion 10), the
    // zone machine watching the resistance band over the price (TRADING-PIPELINE §12-1); US past
    // TP1, its zone machine not yet judged.
    let mut kr_memory = manage_sidecar(
        MarketId::Kr,
        &kr_ready,
        "i-kr-1",
        LadderStage::InitialRisk,
        ("2023-11-14", "2023-11-14", 1),
    );
    kr_memory["high_water"] = json!(price(1_010));
    kr_memory["entry_structure_lo"] = json!(price(960));
    kr_memory["zone"] = json!({
        "rev": pin("W01").originating_scenario_revision(),
        "cushion": 10,
        "watch": {"lo": price(1_040), "hi": price(1_060), "id": "res-kr-1", "strength_milli": 2_400},
        "last_m15_end_ns": decided + HOUR,
    });
    let us_lot = CandidateId::new("US:MSFT", "W01", "1.0.0", "SWING", Horizon::Weeks, 1).unwrap();
    let mut us_memory = manage_sidecar(
        MarketId::Us,
        &us_lot,
        "i-us-1",
        LadderStage::Tp1Locked,
        ("2023-11-13", "2023-11-14", 2),
    );
    us_memory["high_water"] = json!(price(43_100));
    us_memory["entry_structure_lo"] = json!(price(40_500));
    let tick = TickCommit {
        tick_seq: 0,
        issued_seq: seq,
        day: Default::default(),
        execution_cursor: None,
        candidates,
        families: vec![
            family("KR:005930", Family::F02BreakoutContinuation, t0 + HOUR),
            family("US:AAPL", Family::F04PullbackContinuation, t0 + HOUR + 40),
        ],
        allocations: Vec::new(),
        positions: vec![
            PositionCommit {
                position_id: kr_position.clone(),
                account_id: ACCOUNT_KR.into(),
                lot_id: LotId::new("lot-kr-1").unwrap(),
                state: position_state("KR:005930", 30, 1_000, 950),
                sidecar: kr_memory,
                applied_cursor: 0,
                expected_row_version: None,
            },
            PositionCommit {
                position_id: format!("{ACCOUNT_US}:lot-us-1"),
                account_id: ACCOUNT_US.into(),
                lot_id: LotId::new("lot-us-1").unwrap(),
                state: position_state("US:MSFT", 12, 41_500, 40_200),
                sidecar: us_memory,
                applied_cursor: 0,
                expected_row_version: None,
            },
        ],
        plans: Vec::new(),
        cancels: Vec::new(),
        holds: Vec::new(),
        human: Vec::new(),
        human_waits: Vec::new(),
        judge_view: Vec::new(),
    };
    let now = world.tick();
    let mut tick = tick;
    tick.tick_seq = u64::try_from(now.monotonic_ns).unwrap();
    world
        .runtime()
        .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
        .unwrap();
    publish_display(&mut world);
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

/// SB-52: a reasoned surface has no `null` without its reason beside it (`surface_http::blank`).
fn reasoned(name: &str, value: &Value) {
    let paths = blank::reasonless_nulls(value);
    assert!(
        paths.is_empty(),
        "{name}: null without a reason at {paths:?}"
    );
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
    reasoned("runtime_auto_kr", &kr.data);
    reasoned("runtime_auto_us", &us.data);
    let account_kr = runtime::account(&read, "KR", &fx.names);
    let account_us = runtime::account(&read, "US", &fx.names);
    model_golden("runtime_account_kr", &account_kr, &state);
    model_golden("runtime_account_us", &account_us, &state);
    reasoned("runtime_account_kr", &account_kr.data);
    reasoned("runtime_account_us", &account_us.data);
    let health = runtime::system(&read);
    model_golden("runtime_health", &health, &state);
    reasoned("runtime_health", &health.data);
    let safety_runner = normalized(&runtime::runner_block(&read), &state);
    golden("safety_runner_rust", &safety_runner);
    reasoned("safety_runner_rust", &safety_runner);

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
        // Generation 29 keeps no no-trade ledger and no decision tape: the model carries neither.
        assert!(data.get("no_trade").is_none(), "{market}");
        assert!(data.get("tape").is_none(), "{market}");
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
    // DESK-1101-RUN P0-9: a list row is what the page lists — who, its lane, the distance to
    // its lines; the scenario, the mark, the lot's valuation and thesis are the drawers' (below).
    for (data, market) in [(&kr.data, "KR"), (&us.data, "US")] {
        for (list, keys) in [
            ("waiting", &runtime::AUTO_CANDIDATE_KEYS[..]),
            ("positions", &runtime::AUTO_POSITION_KEYS[..]),
        ] {
            let row = data[list][0].as_object().unwrap();
            for key in keys {
                assert!(row.contains_key(*key), "{market} {list}: {key} {row:?}");
            }
            for key in row.keys() {
                let base = key.strip_suffix("_blank_reason").unwrap_or(key);
                assert!(
                    base == "blank_reason" || keys.contains(&base),
                    "{market} {list}: {key} is not listed"
                );
            }
        }
        for gone in [
            "scenario",
            "current",
            "decision",
            "valuation",
            "thesis",
            "sidecar",
            "zone",
        ] {
            assert!(data["waiting"][0].get(gone).is_none(), "{market}: {gone}");
            assert!(data["positions"][0].get(gone).is_none(), "{market}: {gone}");
        }
    }
    assert_eq!(
        kr.data["waiting"][0]["candidate_id"],
        fx.kr_ready.as_str(),
        "the KR waiting row is the ready candidate"
    );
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
        runtime::candidate(
            &fx.config,
            &fx.names,
            Some(fx.kr_ready.as_str()),
            NOW_US,
            None,
        ),
        &state,
    );
    // FIX-1025 E8: the decision tape's links and the no-trade records are not carried.
    for gone in ["tape_links", "no_trades", "decision_evidence"] {
        assert!(candidate["data"].get(gone).is_none(), "{gone}");
    }
    // ③: the runner's own record of the candidate is its detail — the capital rank of its setup
    // pair (or why there is none); generation 29 keeps no tags, the grade document is the card in
    // the runner's day record of the latest session (or why there is none), and the playbook card
    // is the runner's day record (`candidate_day`, E11).
    let data = &candidate["data"];
    // The ready candidate's scenario is its drawer's.
    assert_eq!(data["candidate"]["scenario"]["entry"], "1050");
    assert!(data.get("tags").is_none(), "{}", data["tags"]);
    assert!(
        data["capital_rank"]["rank"].is_u64()
            || data["capital_rank"]["rank_blank_reason"].is_object(),
        "{}",
        data["capital_rank"]
    );
    let grade = &data["candidate_grade"];
    assert!(
        (grade["grade"].is_string() && grade["basis"].is_string())
            || (grade["grade"].is_null() && grade["blank_reason"].is_string()),
        "{grade}"
    );
    assert!(
        data["score_card"].is_object() || data["score_card_blank_reason"].is_object(),
        "{}",
        data["score_card"]
    );
    let position = answer_golden(
        "runtime_position_kr",
        runtime::position(&fx.config, &fx.names, Some(&fx.kr_position), NOW_US, None),
        &state,
    );
    assert_eq!(position["data"]["position"]["qty"], "30");
    assert!(position["data"].get("decision_evidence").is_none());
    // The US drawers, at the same depth: the list rows say who and the distance, the drawers the
    // rest (DESK-1101-RUN P0-9).
    let us_candidate = us.data["waiting"][0]["candidate_id"]
        .as_str()
        .unwrap()
        .to_string();
    answer_golden(
        "runtime_candidate_us",
        runtime::candidate(&fx.config, &fx.names, Some(&us_candidate), NOW_US, None),
        &state,
    );
    let us_position = us.data["positions"][0]["position_id"]
        .as_str()
        .unwrap()
        .to_string();
    let us_lot = answer_golden(
        "runtime_position_us",
        runtime::position(&fx.config, &fx.names, Some(&us_position), NOW_US, None),
        &state,
    );
    assert_eq!(
        us_lot["data"]["position"]["position_id"].as_str(),
        Some(us_position.as_str())
    );

    // The display cells since generation 29 (FIX-1025 E4): the mark is the collector's live
    // quote, the distance the scenario's levels against it, the lot the runner's own figures at it.
    // The list row carries the distance; the mark is the candidate drawer's, the lot's figures
    // the position drawer's (DESK-1101-RUN P0-9).
    let drawer = |row: &Value| {
        runtime::candidate(
            &fx.config,
            &fx.names,
            row["candidate_id"].as_str(),
            NOW_US,
            None,
        )
        .unwrap()
        .0["candidate"]
            .clone()
    };
    let kr_row = &kr.data["waiting"][0];
    let kr_drawer = drawer(kr_row);
    assert_eq!(kr_drawer["current"]["price"], "1020");
    assert_eq!(kr_drawer["current"]["source"], runtime::display::LIVE_QUOTE);
    assert_eq!(kr_drawer["current"]["status"], "LIVE");
    // (1 050 − 1 020) / 1 020 = 2.941…% → 294 bp, floored.
    assert_eq!(kr_row["distance"]["entry"]["distance_bp"], 294);
    assert_eq!(
        kr_row["distance"], kr_drawer["distance"],
        "the drawer's distance"
    );
    let us_row = &us.data["waiting"][0];
    let us_drawer = drawer(us_row);
    assert_eq!(us_drawer["current"]["source"], runtime::display::LIVE_QUOTE);
    assert_eq!(us_drawer["current"]["status"], "STALE");
    assert!(us_drawer["current"]["blank_reason"].is_string());
    // (23 150 − 23 210) / 23 210 = −0.2585…% → −26 bp, floored.
    assert_eq!(us_row["distance"]["entry"]["distance_bp"], -26);
    assert_eq!(
        us_row["distance"], us_drawer["distance"],
        "the drawer's distance"
    );
    let lot = &position["data"]["position"]["valuation"];
    // 30 shares × 1 020 at the live quote; the lot's cost is the journal's.
    assert_eq!(lot["market_value"], "30600");
    assert_eq!(
        lot["cost_basis_source"],
        runtime::display::COST_BASIS_SOURCE
    );
    // This fixture's deployment file is the instrument map alone (no boot, no accounts), so it
    // does not read: the value and the gross stand, the fee-dependent cells say the schedule is
    // what is missing — not the row.
    assert!(lot["unrealized_gross"].is_string(), "{lot}");
    assert!(lot["blank_reason"].is_null(), "{lot}");
    for cell in [
        "close_fee",
        "unrealized_net",
        "close_fee_basis",
        "r_multiple_bp",
    ] {
        assert!(lot[cell].is_null(), "{cell}: {lot}");
        let why = lot[format!("{cell}_blank_reason")]["text"]
            .as_str()
            .unwrap_or_default();
        assert!(why.starts_with("청산 수수료 — 수수료 표"), "{cell}: {lot}");
    }
    // The account's NAV is the broker's (no execd status file in this fixture: said so).
    assert!(kr.data["valuation"]["nav_mark"].is_null());
    assert!(kr.data["valuation"]["blank_reason"].is_string());
    // The account's holdings are the broker's rows of that same balance answer (AGENTS §2): with no
    // broker answer they are blank with the broker's reason, never the runner journal's sum.
    let account = &kr.data["valuation"];
    assert!(account["market_value"].is_null(), "{account}");
    assert!(
        account["market_value_blank_reason"]["text"]
            .as_str()
            .is_some_and(|why| why.starts_with("증권사 보유 없음 — ")),
        "{account}"
    );
    let health = runtime::system(&read);
    assert_eq!(health.data["heartbeats"][0]["execution_mode"], "SHADOW");
    assert_eq!(health.data["heartbeats"][0]["status"], "LIVE");
    assert_eq!(health.data["execution_mode"]["mode"], "SHADOW");
    for gap in health.data["gaps"].as_array().unwrap() {
        assert_ne!(gap["field"], "runtime_heartbeat");
        assert_ne!(gap["field"], "execution_mode");
    }
}

/// 2026-10-28 (정민님 "보유주식 0주가 잡히는건 뭐지"): a fully sold lot keeps its open_positions row
/// at zero shares; the account feed lists held lots only, so the order ticket no longer reads such a
/// row as "보유 0주".
#[test]
fn the_account_feed_leaves_out_a_lot_sold_to_zero() {
    let fx = fixture();
    let lots_of = || {
        let read = RuntimeRead::poll(&fx.config, NOW_US);
        runtime::account(&read, "KR", &fx.names).data["lots"]
            .as_array()
            .expect("lots")
            .iter()
            .map(|lot| lot["position_id"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(lots_of(), vec![fx.kr_position.clone()]);
    let conn = rusqlite::Connection::open(fx.world.dir.0.join("runtime.sqlite")).unwrap();
    conn.execute(
        // As the runner seals a sold lot: shares to zero under the next state revision.
        "UPDATE open_positions SET qty_raw = 0, state_revision = state_revision + 1 WHERE position_id = ?1",
        [fx.kr_position.as_str()],
    )
    .unwrap();
    drop(conn);
    assert_eq!(lots_of(), Vec::<String>::new());
}

/// 2026-10-28: the desk's account feed (`ui.runtime_account.v1` — the phone portfolio and the
/// commander center's account panels) marks a held lot by the broker's 현재가 on the account's
/// holding row of the `broker_book` answer it shows (`BROKER_ROW`): fresh = LIVE; five minutes old
/// with only an older quote = STALE, said so; no row of the symbol = the chain as before (the
/// collector's print, stale). The position detail reads the same account's rows.
#[test]
fn the_account_feed_marks_a_held_lot_by_the_brokers_row() {
    use stock_host::execution::{BrokerBalanceFacts, BrokerCashObservation, BrokerHoldingFacts};
    let fx = fixture();
    let state = fx.world.dir.0.clone();
    // Ten minutes after the fixture's read: the collector's 005930 print (1 020) is stale.
    let now_us = NOW_US + 600_000_000;
    let now_ns = now_us * 1_000;
    let holding = |symbol: &str, instrument: Option<&str>, price: &str| BrokerHoldingFacts {
        symbol: symbol.to_string(),
        instrument_id: instrument.map(str::to_string),
        qty: Some(30),
        orderable_qty: Some(30),
        avg_price: Some("1000".to_string()),
        price: Some(price.to_string()),
        purchase_amount: Some("30000".to_string()),
        eval_amount: None,
        pnl: None,
        pnl_rate_pct: None,
    };
    let answer = |broker: Option<(Vec<BrokerHoldingFacts>, i64)>| {
        if let Some((holdings, as_of)) = broker {
            let status = stock_host::execution::kis_venue::PaperVenueStatus {
                account_id: ACCOUNT_KR.to_string(),
                venue: "KIS_PAPER",
                state: "ENABLED",
                reason_code: None,
                order_capability: true,
                new_risk_ready: true,
                degraded: Vec::new(),
                universe_generation: None,
                manual_intervention: Vec::new(),
                broker_cash: Some(BrokerCashObservation {
                    account_id: ACCOUNT_KR.to_string(),
                    market: MarketId::Kr,
                    venue: "KIS_PAPER".to_string(),
                    orderable_cash: Some(Money::new(1_000_000, 0).unwrap()),
                    deposit: Some(Money::new(1_000_000, 0).unwrap()),
                    as_of_ns: Some(as_of),
                    observed_at_ns: as_of,
                    valid_until_ns: now_ns + 50_000_000_000,
                    source_tr: "VTTC8908R".to_string(),
                    quality: Quality::Healthy,
                    daily_new_risk_sent: None,
                    reason: None,
                    balance: Some(BrokerBalanceFacts {
                        source_tr: "VTTC8434R".to_string(),
                        as_of_ns: as_of,
                        held_instruments: Some(u32::try_from(holdings.len()).unwrap()),
                        total_eval: Some(Money::new(1_030_000, 0).unwrap()),
                        fees_today: None,
                        buy_amount_today: None,
                        sell_amount_today: None,
                        unfilled_buy_amount: None,
                        unsettled_cash: None,
                        account_totals: std::collections::BTreeMap::new(),
                        holdings,
                        active_after: Vec::new(),
                        orders_read: None,
                    }),
                    reads: None,
                }),
                notices_connected: Some(true),
                account_truth: Some(Quality::Healthy),
            };
            write_status(&state, &[status], now_ns);
        }
        let read = RuntimeRead::poll(&fx.config, now_us);
        let account = runtime::account(&read, "KR", &fx.names).data;
        let (position, _) =
            runtime::position(&fx.config, &fx.names, Some(&fx.kr_position), now_us, None)
                .expect("position");
        (account, position)
    };
    let mark_of = |account: &Value| account["lots"][0]["valuation"]["mark"].clone();

    // Before any broker answer: the collector's print, ten minutes old (the chain as it was).
    let (before, _) = answer(None);
    let before = mark_of(&before);
    assert_eq!(before["source"], runtime::display::LIVE_QUOTE, "{before}");
    assert_eq!(before["status"], "STALE", "{before}");

    // Fresh (2 s): the broker's row, live, and the lot valued at it (30 × 1 015).
    let (fresh, position) = answer(Some((
        vec![holding("005930", Some("KR:005930"), "1015")],
        now_ns - 2_000_000_000,
    )));
    let lot = &fresh["lots"][0]["valuation"];
    assert_eq!(lot["mark"]["source"], runtime::display::BROKER_ROW, "{lot}");
    assert_eq!(lot["mark"]["price"], "1015", "{lot}");
    assert_eq!(lot["mark"]["status"], "LIVE", "{lot}");
    assert_eq!(lot["market_value"], "30450", "{lot}");
    // The row it took is the one the answer's own broker book shows.
    assert_eq!(fresh["broker_book"]["holdings"][0]["price"], "1015");
    let detail = &position["position"]["valuation"]["mark"];
    assert_eq!(detail["source"], runtime::display::BROKER_ROW, "{detail}");
    assert_eq!(detail["status"], "LIVE", "{detail}");

    // Five minutes old: newer than the stale print, so still the row — stale, said so.
    let (stale, position) = answer(Some((
        vec![holding("005930", Some("KR:005930"), "1015")],
        now_ns - 300_000_000_000,
    )));
    let mark = mark_of(&stale);
    assert_eq!(mark["source"], runtime::display::BROKER_ROW, "{mark}");
    assert_eq!(mark["status"], "STALE", "{mark}");
    assert!(
        mark["blank_reason"]
            .as_str()
            .is_some_and(|why| why.starts_with("증권사 잔고 현재가 기준(")),
        "{mark}"
    );
    let detail = &position["position"]["valuation"]["mark"];
    assert_eq!(detail["source"], runtime::display::BROKER_ROW, "{detail}");
    assert_eq!(detail["status"], "STALE", "{detail}");

    // No row of the symbol: the chain as before — never 0.
    let (none, position) = answer(Some((
        vec![holding("000660", Some("KR:000660"), "200000")],
        now_ns - 2_000_000_000,
    )));
    let mark = mark_of(&none);
    assert_eq!(mark["source"], before["source"], "{mark}");
    assert_eq!(mark["price"], before["price"], "{mark}");
    assert_eq!(mark["status"], "STALE", "{mark}");
    let detail = &position["position"]["valuation"]["mark"];
    assert_eq!(detail["source"], before["source"], "{detail}");
}

/// DESK-1101 P1-1: a list row states the stock grade its day row holds (runtime generation 32,
/// `candidate_day.stock_grade`) as stored — `UNGRADED` too; a day row written before generation
/// 32 holds none and the row says why, never a grade made up.
#[test]
fn a_list_row_states_the_stock_grade_its_day_row_holds() {
    let fx = fixture();
    let now_ns = NOW_US * 1_000;
    let strategy = format!(
        "{}@{}",
        fx.kr_ready.strategy_id(),
        fx.kr_ready.strategy_version()
    );
    let instrument = fx.kr_ready.instrument_id().to_owned();
    let conn = rusqlite::Connection::open(fx.world.dir.0.join("runtime.sqlite")).unwrap();
    let listed = |stock: Option<&str>| {
        conn.execute("DELETE FROM candidate_day", []).unwrap();
        conn.execute(
            "INSERT INTO candidate_day (session, market, symbol, strategy, setup, grade, score_ppm,
               indicators_json, first_seen_ns, updated_ns, stock_grade, stock_grade_json)
             VALUES ('2026-10-30', 'KR', ?1, ?2, 'PB_BRK', 'A', 800000, '[]', 1, 1, ?3, ?4)",
            rusqlite::params![instrument, strategy, stock, stock.map(|_| "{}")],
        )
        .unwrap();
        let kr = runtime::lists::runner_lists(&fx.config, &fx.names, "KR", now_ns, None).unwrap();
        let row = kr
            .rows
            .iter()
            .find(|r| r.candidate_id == fx.kr_ready.as_str())
            .expect("the ready candidate's row");
        serde_json::Value::Object(row.row.clone())
    };
    for code in ["S", "A", "UNGRADED"] {
        let row = listed(Some(code));
        assert_eq!(row["stock_grade"], code, "{row}");
        assert!(row.get("stock_grade_blank_reason").is_none(), "{row}");
    }
    let row = listed(None);
    assert!(row["stock_grade"].is_null(), "{row}");
    assert!(
        row["stock_grade_blank_reason"]["text"]
            .as_str()
            .is_some_and(|why| why.contains("세대 32")),
        "{row}"
    );
    assert!(
        blank::reasonless_nulls(&row).is_empty(),
        "{:?}",
        blank::reasonless_nulls(&row)
    );
}

/// FIX-1025 (정민님 "보이는 건 빠지면 안 됨"): the watch and candidate lists are the runner's own
/// list rule over its open candidates as generation 29 keeps them — the ready KR and US
/// candidates (entry `WATCH`) on the watch list, their scenario's entry against the live quote,
/// no day record for them (said so), today's move onto the list from the record's own step, the
/// held lot's symbol; every blank with its reason.
#[test]
fn the_lists_are_the_runners_rule_over_its_open_candidates() {
    let fx = fixture();
    let now_ns = NOW_US * 1_000;
    let kr = runtime::lists::runner_lists(&fx.config, &fx.names, "KR", now_ns, None).unwrap();
    let ids: Vec<(&str, &str)> = kr
        .rows
        .iter()
        .map(|r| (r.list, r.candidate_id.as_str()))
        .collect();
    assert_eq!(ids, [("WATCH", fx.kr_ready.as_str())], "{ids:?}");
    let row = serde_json::Value::Object(kr.rows[0].row.clone());
    assert_eq!(row["symbol"], "005930");
    assert_eq!(row["entry_state"], "WATCH");
    assert_eq!(row["entry"], "1050");
    // (1 050 − 1 020) / 1 020 at the collector's live quote, floored.
    assert_eq!(row["entry_distance_bp"], 294);
    assert_eq!(row["score_basis"], runtime::lists::SCORE_BASIS);
    assert!(row["grade"].is_null());
    assert!(row["grade_blank_reason"]["text"].is_string(), "{row}");
    // No lake read here: the screen is not judged, and says so.
    assert_eq!(row["first_filter"], "UNJUDGED");
    assert_eq!(row["list_reason"]["code"], "LISTS_ENTRY_WATCH");
    // A watch entry is on the list since its scenario was ready (the record's step drifts with
    // every evaluation; its readiness does not).
    assert_eq!(row["since_basis"], "SCENARIO_READY");
    assert!(row["since"].is_string(), "{row}");
    assert!(
        blank::reasonless_nulls(&row).is_empty(),
        "{:?}",
        blank::reasonless_nulls(&row)
    );
    let added: Vec<&str> = kr
        .moves
        .iter()
        .filter(|(_, id, _, _)| id == fx.kr_ready.as_str())
        .map(|(_, _, kind, _)| kind.as_str())
        .collect();
    assert_eq!(added, ["WATCH_ADDED"]);
    for (_, _, _, json) in &kr.moves {
        assert!(blank::reasonless_nulls(json).is_empty(), "{json}");
    }
    assert!(kr.held.contains("005930"));
    // US: the same depth.
    let us = runtime::lists::runner_lists(&fx.config, &fx.names, "US", now_ns, None).unwrap();
    let us_ids: Vec<&str> = us.rows.iter().map(|r| r.list).collect();
    assert_eq!(us_ids, ["WATCH"]);
    assert_eq!(us.rows[0].row["symbol"], "AAPL");
    assert_eq!(us.rows[0].row["entry_distance_bp"], -26);
    // The calendar's members, read for membership alone (2026-11-03), are these rows' lists.
    let members = runtime::lists::runner_members(&fx.config, now_ns, None).unwrap();
    for (market, runner) in [("KR", &kr), ("US", &us)] {
        let on = |list: &str| runner.symbols_on(list).into_iter().collect::<Vec<_>>();
        assert_eq!(members[market], (on("WATCH"), on("CANDIDATE")), "{market}");
    }
    assert_eq!(members["KR"].0, ["005930"]);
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
    let issued = "SELECT coalesce(max(issued), 0) FROM engine_sequence";
    let before: i64 = tx.query_row(issued, [], |r| r.get(0)).unwrap();
    let now = fx.world.tick();
    let stored = fx.world.runtime().runner_state().unwrap().issued_seq;
    let tick = TickCommit {
        tick_seq: u64::try_from(now.monotonic_ns).unwrap(),
        issued_seq: stored + 1,
        ..TickCommit::default()
    };
    fx.world
        .runtime()
        .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
        .expect("the writer commits while the reader's transaction is open");
    let during: i64 = tx.query_row(issued, [], |r| r.get(0)).unwrap();
    assert_eq!(during, before, "the reader keeps its snapshot");
    drop(tx);
    let after: i64 = conn.query_row(issued, [], |r| r.get(0)).unwrap();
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

/// The importer gate's restatement (`materializer` "# Change gate", `change_gate::Profile`): a
/// read kept over commits the gate says only restated rows moved reads the tick mark (the one
/// `idempotency_keys` row the read reads) again, and the `alerts` rows only when asked
/// (`Reread::Alerts`); the rest of the kept facts stand.
#[test]
fn a_kept_read_restates_the_tick_mark_and_reads_alerts_again_when_asked() {
    let mut fx = fixture();
    let first = RuntimeRead::poll(&fx.config, NOW_US);
    let facts = |read: &RuntimeRead| read.deployments[0].facts.clone().expect("runtime facts");
    let before = facts(&first);
    // A tick commit moves the tick mark.
    let now = fx.world.tick();
    let stored = fx.world.runtime().runner_state().unwrap().issued_seq;
    fx.world
        .runtime()
        .commit_tick(
            TickCommit {
                tick_seq: u64::try_from(now.monotonic_ns).unwrap(),
                issued_seq: stored + 1,
                ..TickCommit::default()
            },
            ExecutionMode::Shadow,
            now,
            CrashPoint::None,
        )
        .unwrap();
    // An alert row, as the runtime's observability writer stores one.
    let conn = rusqlite::Connection::open(fx.world.dir.0.join(runtime::read::RUNTIME_DB)).unwrap();
    conn.busy_timeout(Duration::from_secs(5)).unwrap();
    conn.execute(
        "INSERT INTO alerts (alert_id, fingerprint, severity, incident_id, first_seen_ns, last_seen_ns, count, state, evidence_json) \
         VALUES ('gate-alert', 'gate-alert', 'WARN', NULL, 1, 2, 1, 'OPEN', '{}')",
        [],
    )
    .unwrap();
    drop(conn);
    let (kept, done) = RuntimeRead::poll_reusing(
        &fx.config,
        NOW_US + 1_000_000,
        Some(first),
        &[runtime::Reread::Liveness],
    );
    assert_eq!(done, [runtime::Reread::Liveness]);
    let liveness = facts(&kept);
    assert_ne!(
        liveness.tick_at_ns, before.tick_at_ns,
        "the tick mark is restated"
    );
    assert!(liveness.tick_at_ns.is_some());
    assert_eq!(liveness.alerts.len(), before.alerts.len(), "alerts stand");
    assert_eq!(liveness.open.len(), before.open.len());
    let (kept, done) = RuntimeRead::poll_reusing(
        &fx.config,
        NOW_US + 2_000_000,
        Some(kept),
        &[runtime::Reread::Alerts],
    );
    assert_eq!(done, [runtime::Reread::Alerts]);
    let alerts = facts(&kept);
    assert!(
        alerts
            .alerts
            .iter()
            .any(|alert| alert.alert_id == "gate-alert"),
        "the alerts are read again"
    );
    assert_eq!(alerts.tick_at_ns, liveness.tick_at_ns);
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
    assert_eq!(
        runner["supervisor_stale"], true,
        "a serving supervisor that stopped writing"
    );
    assert_eq!(runner["lifecycle_state"], Value::Null);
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
    assert!(matches!(
        runtime::candidate(&fx.config, names, Some("nope"), NOW_US, None),
        Err(runtime::Refused::NotFound(_))
    ));
    assert!(matches!(
        runtime::position(&fx.config, names, Some("nope"), NOW_US, None),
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

/// Two accounts in KR (the fixture's deployment's and a paper deployment's):
/// no request fails. Without a paper declaration the market has no default
/// (two undeclared accounts — `account=` names one) and both are listed; with
/// the paper account declared it is the default (정민님 2026-10-21 — no Shadow
/// account) and the listing is the declared accounts; `account=` reads only
/// the named account, and an unknown account is not found.
#[test]
fn the_declared_paper_account_is_the_default_and_account_names_another() {
    let fx = fixture();
    let names = &fx.names;
    let alone = RuntimeRead::poll(&fx.config, NOW_US);
    let alone_auto = runtime::auto(&alone, "KR", names);
    let alone_account = runtime::account(&alone, "KR", names);
    assert_eq!(alone_auto.data["account_id"], ACCOUNT_KR);

    let paper = paper_deployment("PAPER");
    let mut config = fx.config.clone();
    config.state_dirs.push(paper.dir.0.clone());

    // Undeclared: two accounts, no default, both listed.
    let read = RuntimeRead::poll(&config, NOW_US);
    let auto = runtime::auto(&read, "KR", names);
    assert!(auto.data["account_id"].is_null(), "{}", auto.data);
    assert_eq!(auto.data["accounts"].as_array().unwrap().len(), 2);
    let listed = venue_of(&auto.data, PAPER_ACCOUNT);
    assert_eq!(listed["venue_kind"], "KIS_PAPER");
    assert_eq!(listed["execution_mode"], "PAPER");
    assert_eq!(listed["execution_mode_source"], "RUNTIME_HEARTBEAT");

    // Declared: the paper account is the default and the only one listed.
    config
        .shadow_configs
        .push(paper_shadow_config(&paper.dir.0, 60_000));
    let read = RuntimeRead::poll(&config, NOW_US);
    let auto = runtime::auto(&read, "KR", names);
    assert_eq!(
        auto.data["runtime_source"]["status"], "READY",
        "{}",
        auto.data["runtime_source"]
    );
    assert_eq!(auto.data["account_id"], PAPER_ACCOUNT);
    assert_eq!(auto.data["positions"], json!([]));
    let accounts: Vec<&str> = auto.data["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["account_id"].as_str())
        .collect();
    assert_eq!(accounts, [PAPER_ACCOUNT]);
    let account = runtime::account(&read, "KR", names);
    assert_eq!(account.data["account_id"], PAPER_ACCOUNT);
    // The US market is untouched by a KR account.
    assert_eq!(
        runtime::auto(&read, "US", names).data["account_id"],
        ACCOUNT_US
    );

    // account=KR-PAPER-1: that account's rows only, the broker fields declared.
    let (data, _) = runtime::auto_named(
        &config,
        names,
        Some("KR"),
        Some(PAPER_ACCOUNT),
        NOW_US,
        None,
    )
    .unwrap();
    assert_eq!(data["account_id"], PAPER_ACCOUNT);
    assert_eq!(data["account"]["account_id"], PAPER_ACCOUNT);
    assert_eq!(
        data["positions"],
        json!([]),
        "the fixture account's position is not the paper account's"
    );
    assert_eq!(data["runtime_source"]["status"], "READY");
    assert!(data["broker"].is_object(), "{}", data["broker"]);
    let gap_fields: Vec<&str> = data["gaps"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|g| g["field"].as_str())
        .collect();
    // FIX-1025 gaps sweep: the broker cells say why on themselves, not as a gaps list.
    assert!(
        data["broker"]["blank_reason"].is_string(),
        "{}",
        data["broker"]
    );
    for field in [
        "broker_cash",
        "broker_cash_as_of",
        "broker_order_id",
        "unknown_orders",
        "reconcile_divergence",
    ] {
        assert!(!gap_fields.contains(&field), "{field} in {gap_fields:?}");
    }
    let (data, _) = runtime::account_named(
        &config,
        names,
        Some("KR"),
        Some(PAPER_ACCOUNT),
        NOW_US,
        None,
    )
    .unwrap();
    assert_eq!(data["account"]["account_id"], PAPER_ACCOUNT);
    assert_eq!(data["account"]["opening"], OPENING.to_string());
    assert_eq!(data["lots"], json!([]));
    assert_eq!(data["orders"], json!([]));
    assert_eq!(data["fills"], json!([]));
    assert_eq!(data["combined"], Value::Null);
    assert!(data["combined_blank_reason"].is_string());
    // account= naming the fixture's account reads its own book, as alone.
    let (data, _) =
        runtime::account_named(&config, names, Some("KR"), Some(ACCOUNT_KR), NOW_US, None).unwrap();
    assert_eq!(data["lots"], alone_account.data["lots"]);

    // Unknown, other-market and empty accounts.
    assert!(matches!(
        runtime::account_named(&config, names, Some("KR"), Some("NOPE"), NOW_US, None),
        Err(runtime::Refused::NotFound(_))
    ));
    assert!(matches!(
        runtime::auto_named(
            &config,
            names,
            Some("US"),
            Some(PAPER_ACCOUNT),
            NOW_US,
            None
        ),
        Err(runtime::Refused::NotFound(_))
    ));
    assert!(matches!(
        runtime::auto_named(&config, names, Some("KR"), Some(""), NOW_US, None),
        Err(runtime::Refused::Invalid("INVALID_ACCOUNT", _))
    ));
    drop(paper);

    // A mode string outside the vocabulary is UNKNOWN with the raw string, and
    // two undeclared accounts leave no default.
    let odd = paper_deployment("YOLO");
    let mut config = fx.config.clone();
    config.state_dirs.push(odd.dir.0.clone());
    let read = RuntimeRead::poll(&config, NOW_US);
    let auto = runtime::auto(&read, "KR", names);
    assert!(auto.data["account_id"].is_null(), "{}", auto.data);
    let listed = venue_of(&auto.data, PAPER_ACCOUNT);
    assert_eq!(listed["venue_kind"], "UNKNOWN");
    assert_eq!(listed["execution_mode"], "YOLO");
    assert!(listed["blank_reason"].as_str().unwrap().contains("YOLO"));
}

/// Two KR accounts in one deployment: the process-wide heartbeat mode is not
/// pinned on either (the one without orders is UNKNOWN with the reason), and
/// without a paper declaration neither is the default; named, the
/// undetermined account is not presented as a Shadow book.
#[test]
fn a_heartbeat_mode_is_not_spread_over_two_accounts_of_one_deployment() {
    let mut fx = fixture();
    fx.world
        .initialize(&stock_execution::AccountKey::new("KR-ACCT-2", MarketId::Kr).unwrap());
    let read = RuntimeRead::poll(&fx.config, NOW_US);
    let auto = runtime::auto(&read, "KR", &fx.names);
    assert!(auto.data["account_id"].is_null(), "{}", auto.data);
    assert!(
        auto.data["broker_blank_reason"]
            .as_str()
            .is_some_and(|why| why.contains("account=")),
        "{}",
        auto.data
    );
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
    // The undetermined account, named, is not presented as a Shadow book.
    let (data, _) = runtime::account_named(
        &fx.config,
        &fx.names,
        Some("KR"),
        Some("KR-ACCT-2"),
        NOW_US,
        None,
    )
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

// ── the 모의투자 tab models (DESK2) ─────────────────────────────────────────

/// A `shadow_config.v1` declaring the paper account (`paper[]`) beside the
/// fixture's instruments; the lake root holds no contest list.
fn paper_shadow_config(dir: &Path, cash_validity_ms: u64) -> PathBuf {
    let document = json!({
        "schema": "shadow_config.v1",
        "instruments": [],
        "paper": [{
            "account_id": PAPER_ACCOUNT, "venue": "KIS_PAPER", "market": "KR", "money_scale": 0,
            "env_file": dir.join("paper.env"), "token_cache_dir": null, "approved_by": "test",
            "contest": "hantoo_mtb_2026", "contest_lake_root": dir.join("no-lake"),
            "cost_schedule": "KR-KIS-PAPER-CONTEST-2026", "cost_effective_from": "2026-10-12",
            "submit_wait_ms": 3000, "refresh_every_ms": 1000, "cash_max_age_ms": 30000,
            "cash_validity_ms": cash_validity_ms, "unknown_escalate_after_ms": 600000,
            "notice_backoff_ms": 1000, "buying_power_probe": null,
        }],
    });
    let path = dir.join("paper_shadow_config.json");
    std::fs::write(&path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
    path
}

/// `date hour:minute` KST as Unix ns.
fn kst_ns(date: &str, hour: i64, minute: i64) -> i64 {
    let (y, rest) = date.split_once('-').unwrap();
    let (m, d) = rest.split_once('-').unwrap();
    let (y, m, d): (i64, i64, i64) = (y.parse().unwrap(), m.parse().unwrap(), d.parse().unwrap());
    // Days since the epoch (proleptic Gregorian, Howard Hinnant's civil_from_days inverse).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    days * DAY + hour * HOUR + minute * 60_000_000_000 - 9 * HOUR
}

/// 2026-10-28 (정민님 "매수 0 매도 0 이딴 게 체결기록에 왜 있노"): the account's order and fill
/// record (`ui.runtime_account.v1` `orders` · `fills`) lists executions. Every zero source of the
/// live ledger is planted: a rejected order and an unfilled cancelled one (no row — counted by
/// state in `unexecuted_orders`, with the newest one's instant), a working order with nothing
/// filled (no row — the account's `open_orders`); a filled order, one cancelled after a partial
/// fill, one whose filled quantity says 0 but which has a fill row and one filled by the broker's
/// order answer alone are rows, each saying whether execd holds a fill row of it (`has_fill_row`,
/// read in the ledger — not from the capped fill list); every fill row has shares.
#[test]
fn the_account_record_lists_executions_and_counts_orders_that_executed_nothing() {
    let fx = fixture();
    let paper = paper_deployment("PAPER");
    let mut config = fx.config.clone();
    config.state_dirs.push(paper.dir.0.clone());
    config
        .shadow_configs
        .push(paper_shadow_config(&paper.dir.0, 60_000));
    let i = "KR:000660";
    {
        let conn = paper.db(stock_runtime::lifecycle::ServiceKind::Execd);
        conn.pragma_update(None, "ignore_check_constraints", true)
            .unwrap();
        conn.pragma_update(None, "foreign_keys", false).unwrap();
        let at = |minute| kst_ns("2026-10-28", 9, minute);
        plant_order(&conn, "o-broker", "i-0", i, "sc-0", 4, 4, "FILLED", at(0));
        plant_order(&conn, "o-filled", "i-1", i, "sc-1", 10, 10, "FILLED", at(1));
        plant_fill(&conn, "f-1", "o-filled", i, 10, 200_000, at(1));
        plant_order(
            &conn,
            "o-partial",
            "i-2",
            i,
            "sc-2",
            10,
            3,
            "CANCELLED",
            at(2),
        );
        plant_fill(&conn, "f-2", "o-partial", i, 3, 200_000, at(2));
        plant_order(&conn, "o-noted", "i-3", i, "sc-3", 5, 0, "CANCELLED", at(3));
        plant_fill(&conn, "f-3", "o-noted", i, 5, 200_000, at(3));
        plant_order(&conn, "o-rej-1", "i-4", i, "sc-4", 31, 0, "REJECTED", at(4));
        plant_order(&conn, "o-rej-2", "i-5", i, "sc-5", 31, 0, "REJECTED", at(6));
        plant_order(&conn, "o-cxl", "i-6", i, "sc-6", 93, 0, "CANCELLED", at(5));
        plant_order(&conn, "o-work", "i-7", i, "sc-7", 7, 0, "ACK", at(7));
    }
    let (data, _) = runtime::account_named(
        &config,
        &fx.names,
        Some("KR"),
        Some(PAPER_ACCOUNT),
        NOW_US,
        None,
    )
    .unwrap();
    let orders: Vec<(&str, &Value)> = data["orders"]
        .as_array()
        .expect("orders")
        .iter()
        .map(|o| (o["order_id"].as_str().unwrap(), &o["has_fill_row"]))
        .collect();
    let (yes, no) = (Value::Bool(true), Value::Bool(false));
    assert_eq!(
        orders,
        [
            ("o-noted", &yes),
            ("o-partial", &yes),
            ("o-filled", &yes),
            ("o-broker", &no)
        ],
        "{}",
        data["orders"]
    );
    let fills = data["fills"].as_array().expect("fills");
    assert_eq!(fills.len(), 3);
    for fill in fills {
        let qty = fill["qty"].as_str().unwrap();
        assert!(qty.bytes().any(|b| (b'1'..=b'9').contains(&b)), "{fill}");
    }
    assert_eq!(
        data["unexecuted_orders"],
        json!([
            {"state": "CANCELLED", "count": 1, "last_at": "2026-10-28T00:05:00.000000Z"},
            {"state": "REJECTED", "count": 2, "last_at": "2026-10-28T00:06:00.000000Z"},
        ])
    );
    assert_eq!(data["unexecuted_orders_blank_reason"], Value::Null);
}

/// Plants a PAPER BUY order of the paper account (the CHECK off, as the
/// helper plants the heartbeat).
#[allow(clippy::too_many_arguments)]
fn plant_order(
    conn: &rusqlite::Connection,
    order_id: &str,
    intent_id: &str,
    instrument: &str,
    scenario: &str,
    qty: i64,
    filled: i64,
    state: &str,
    at: i64,
) {
    conn.execute(
        "INSERT INTO orders (order_id, broker_order_id, intent_id, idempotency_key, account_id, market, instrument_id, side, \
         order_kind, qty_raw, qty_scale, limit_price_raw, price_scale, filled_qty_raw, state, execution_mode, scenario_id, \
         scenario_revision, rung_id, submitted_at_ns, updated_at_ns) \
         VALUES (?1, NULL, ?2, ?1, ?3, 'KR', ?4, 'BUY', 'LIMIT', ?5, 0, 70000, 0, ?6, ?7, 'PAPER', ?8, 1, NULL, ?9, ?9)",
        rusqlite::params![order_id, intent_id, PAPER_ACCOUNT, instrument, qty, filled, state, scenario, at],
    )
    .unwrap();
}

fn plant_fill(
    conn: &rusqlite::Connection,
    fill_id: &str,
    order_id: &str,
    instrument: &str,
    qty: i64,
    price: i64,
    at: i64,
) {
    conn.execute(
        "INSERT INTO fills (fill_id, order_id, broker_fill_id, account_id, instrument_id, side, qty_raw, qty_scale, \
         price_raw, price_scale, fee_raw, fee_scale, attribution, occurred_at_ns, ingested_at_ns) \
         VALUES (?1, ?2, ?1, ?3, ?4, 'BUY', ?5, 0, ?6, 0, 10, 0, 'ORDER_ID', ?7, ?7)",
        rusqlite::params![fill_id, order_id, PAPER_ACCOUNT, instrument, qty, price, at],
    )
    .unwrap();
}

/// `cash` = (주문가능현금, 예수금, 총평가금액, the answers' instant).
fn paper_status(
    cash: Option<(i64, i64, i64, i64)>,
) -> stock_host::execution::kis_venue::PaperVenueStatus {
    let now_ns = NOW_US * 1_000;
    stock_host::execution::kis_venue::PaperVenueStatus {
        account_id: PAPER_ACCOUNT.to_string(),
        venue: "KIS_PAPER",
        state: "ENABLED",
        reason_code: None,
        order_capability: true,
        new_risk_ready: true,
        degraded: Vec::new(),
        universe_generation: None,
        manual_intervention: vec!["i-manual".to_string()],
        broker_cash: cash.map(|(orderable, deposit, total, as_of)| {
            stock_host::execution::BrokerCashObservation {
                account_id: PAPER_ACCOUNT.to_string(),
                market: MarketId::Kr,
                venue: "KIS_PAPER".to_string(),
                orderable_cash: Some(Money::new(orderable, 0).unwrap()),
                deposit: Some(Money::new(deposit, 0).unwrap()),
                as_of_ns: Some(as_of),
                observed_at_ns: as_of,
                valid_until_ns: now_ns + 50_000_000_000,
                source_tr: "VTTC8908R".to_string(),
                quality: Quality::Healthy,
                daily_new_risk_sent: None,
                reason: None,
                balance: Some(stock_host::execution::BrokerBalanceFacts {
                    source_tr: "VTTC8434R".to_string(),
                    as_of_ns: as_of,
                    held_instruments: Some(1),
                    total_eval: Some(Money::new(total, 0).unwrap()),
                    fees_today: None,
                    buy_amount_today: None,
                    sell_amount_today: None,
                    unfilled_buy_amount: None,
                    unsettled_cash: None,
                    account_totals: std::collections::BTreeMap::new(),
                    holdings: Vec::new(),
                    active_after: Vec::new(),
                    orders_read: None,
                }),
                reads: None,
            }
        }),
        notices_connected: Some(true),
        account_truth: Some(Quality::Healthy),
    }
}

/// [`answer_golden`] of a model reading two deployments: the paper
/// deployment's folder is `<paper-state>`, the fixture's `<state>`.
fn paper_golden(name: &str, answer: runtime::Answer, state: &Path, paper_state: &Path) -> Value {
    let (data, files) = answer.unwrap();
    let files: Vec<Value> = files
        .iter()
        .map(|f| json!({"name": f.name, "path": f.path, "status": f.status.code(), "blank_reason": f.blank_reason}))
        .collect();
    let text = paper_state.display().to_string();
    let raw = serde_json::to_string(&json!({"data": data, "files": files}))
        .unwrap()
        .replace(&text.replace('\\', "\\\\"), "<paper-state>")
        .replace(&text, "<paper-state>");
    let mut out = normalized(&serde_json::from_str(&raw).unwrap(), state);
    fn slash(value: &mut Value) {
        match value {
            Value::String(text) if text.contains("<paper-state>") => {
                *text = text.replace('\\', "/")
            }
            Value::Object(map) => map.values_mut().for_each(slash),
            Value::Array(items) => items.iter_mut().for_each(slash),
            _ => {}
        }
    }
    slash(&mut out);
    // The status file names the writing process (`stock-execd:<pid>`).
    if let Some(producer) = out.pointer_mut("/data/venue/file/producer")
        && producer.is_string()
    {
        *producer = Value::String("stock-execd:<pid>".into());
    }
    golden(name, &out);
    out
}

/// Writes execd's status file with the production writer.
fn write_status(
    dir: &Path,
    statuses: &[stock_host::execution::kis_venue::PaperVenueStatus],
    at_ns: i64,
) {
    let mut file = stock_host::shadow_config::PaperStatusFile::new(dir, true);
    let at = stock_host::service::Time {
        monotonic_ns: at_ns,
        unix_ns: at_ns,
    };
    assert_eq!(file.step(statuses, at), None);
}

/// `ui.runtime_paper.v1` over the fixture's deployment and a paper
/// deployment: execd's status file (absent, fresh, stale, DISABLED), broker
/// cash, unknown orders, divergence and the contest conditions over planted
/// broker fills.
#[test]
fn the_paper_model_reads_execds_status_and_the_fills() {
    let fx = fixture();
    let names = &fx.names;
    let paper = paper_deployment("PAPER");
    let now_ns = NOW_US * 1_000;

    // Undeclared, no file: "모의 계좌 미선언", every broker figure a reason.
    let mut bare = fx.config.clone();
    bare.state_dirs.push(paper.dir.0.clone());
    let (data, files) =
        runtime::paper::paper_for(&bare, names, Some("KR"), Some(PAPER_ACCOUNT), NOW_US).unwrap();
    assert_eq!(data["venue_kind"], "KIS_PAPER");
    assert_eq!(data["venue"]["status"], "NOT_DECLARED");
    assert!(
        data["venue"]["blank_reason"]
            .as_str()
            .unwrap()
            .contains("모의 계좌 미선언")
    );
    assert_eq!(data["broker_cash"], Value::Null);
    assert!(data["broker_cash_blank_reason"].is_string());
    assert_eq!(data["contest"], Value::Null);
    assert!(
        data["contest_blank_reason"]
            .as_str()
            .unwrap()
            .contains("모의 계좌 선언")
    );
    assert_eq!(data["unknown_orders"], json!([]));
    assert_eq!(data["reconcile_divergence"], json!([]));
    assert!(files.iter().any(|f| f.name == "paper_venue_status"));

    // Declared; the Shadow book's own entry, scenario and price to compare with.
    let mut config = bare.clone();
    config
        .shadow_configs
        .push(paper_shadow_config(&paper.dir.0, 60_000));
    let shadow_db = fx.world.db(stock_runtime::lifecycle::ServiceKind::Execd);
    let (shadow_scenario, shadow_instrument): (String, String) = shadow_db
        .query_row(
            "SELECT scenario_id, instrument_id FROM orders WHERE account_id = ?1 AND side = 'BUY' LIMIT 1",
            [ACCOUNT_KR],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    let (shadow_price, shadow_scale): (i64, i64) = shadow_db
        .query_row(
            "SELECT price_raw, price_scale FROM fills WHERE account_id = ?1 AND side = 'BUY' LIMIT 1",
            [ACCOUNT_KR],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(shadow_scale, 0, "the fixture's KR prices are whole won");
    drop(shadow_db);
    {
        let conn = paper.db(stock_runtime::lifecycle::ServiceKind::Execd);
        conn.pragma_update(None, "ignore_check_constraints", true)
            .unwrap();
        // The send attempt is planted without its intent row.
        conn.pragma_update(None, "foreign_keys", false).unwrap();
        // One order filled in two pieces inside the contest window …
        let p = shadow_price;
        let i = shadow_instrument.as_str();
        plant_order(
            &conn,
            "o-p1",
            "i-p1",
            i,
            &shadow_scenario,
            30,
            30,
            "FILLED",
            kst_ns("2026-10-13", 9, 30),
        );
        plant_fill(
            &conn,
            "f-p1",
            "o-p1",
            i,
            10,
            p + 30,
            kst_ns("2026-10-13", 9, 31),
        );
        plant_fill(
            &conn,
            "f-p2",
            "o-p1",
            i,
            20,
            p + 60,
            kst_ns("2026-10-14", 9, 1),
        );
        // … one before it, one sent with no answer, one in UNKNOWN_RECOVERY.
        plant_order(
            &conn,
            "o-p0",
            "i-p0",
            "KR:000660",
            "sc-early",
            1,
            1,
            "FILLED",
            kst_ns("2026-10-02", 9, 0),
        );
        plant_fill(
            &conn,
            "f-p0",
            "o-p0",
            "KR:000660",
            1,
            200_000,
            kst_ns("2026-10-02", 9, 1),
        );
        plant_order(
            &conn,
            "o-p2",
            "i-p2",
            "KR:000660",
            "sc-2",
            5,
            0,
            "UNKNOWN_RECOVERY",
            kst_ns("2026-10-15", 10, 0),
        );
        conn.execute(
            "INSERT INTO execution_broker_submits (intent_id, account_id, venue, payload_hash, attempt_at_ns, outcome, \
             broker_order_id, msg_cd, msg, resolved_at_ns, broker_org_no) \
             VALUES ('i-p2', ?1, 'KIS_PAPER', ?2, ?3, 'UNKNOWN', NULL, NULL, NULL, ?3, NULL)",
            rusqlite::params![PAPER_ACCOUNT, "0".repeat(64), kst_ns("2026-10-15", 10, 0)],
        )
        .unwrap();
        for (id, state, resolved) in [
            ("rc-open", "DIVERGED_UNKNOWN", None),
            ("rc-manual", "MANUAL_INTERVENTION_REQUIRED", None),
            (
                "rc-done",
                "DIVERGED_KNOWN",
                Some(kst_ns("2026-10-16", 10, 0)),
            ),
        ] {
            conn.execute(
                "INSERT INTO execution_reconcile VALUES (?1, ?2, 'KR:000660', NULL, ?3, '{\"qty\":5}', '{\"qty\":0}', \
                 'pair reconcile', ?4, ?5)",
                rusqlite::params![id, PAPER_ACCOUNT, state, kst_ns("2026-10-15", 11, 0), resolved],
            )
            .unwrap();
        }
    }

    // Declared, no file yet: NOT_REPORTED; the contest counts the window's fills.
    let (data, _) =
        runtime::paper::paper_for(&config, names, Some("KR"), Some(PAPER_ACCOUNT), NOW_US).unwrap();
    assert_eq!(data["venue"]["status"], "NOT_REPORTED");
    assert_eq!(data["venue"]["declared"], true);
    let contest = &data["contest"];
    assert_eq!(contest["contest_id"], "hantoo_mtb_2026", "{data}");
    assert_eq!(
        contest["fills_in_window"], 2,
        "the 10-02 fill is before the window"
    );
    assert_eq!(contest["api_orders"]["value"], 1, "two pieces of one order");
    assert_eq!(contest["trading_days"]["value"], 2);
    assert_eq!(
        contest["trade_amount"]["buy"],
        (10 * (shadow_price + 30) + 20 * (shadow_price + 60)).to_string()
    );
    assert_eq!(
        contest["symbols"]["status"], "NOT_READY",
        "no contest list in the lake"
    );
    assert_eq!(contest["symbols"]["value"], Value::Null);
    assert_eq!(contest["return"]["status"], "NOT_READY");
    assert_eq!(contest["return"]["return_pct"], Value::Null);
    let sources: Vec<&str> = data["unknown_orders"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["source"].as_str())
        .collect();
    assert_eq!(
        sources,
        [
            "ORDER_UNKNOWN_RECOVERY",
            "SUBMIT_UNKNOWN",
            "RECONCILE_MANUAL_INTERVENTION"
        ]
    );
    let divergent: Vec<&str> = data["reconcile_divergence"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["reconcile_id"].as_str())
        .collect();
    assert_eq!(divergent.len(), 2);
    assert!(divergent.contains(&"rc-open") && divergent.contains(&"rc-manual"));
    assert!(
        !divergent.contains(&"rc-done"),
        "a resolved row is not a divergence"
    );

    // A fresh ENABLED status with the published cash.
    write_status(
        &paper.dir.0,
        &[paper_status(Some((
            95_000_000,
            96_000_000,
            99_990_000,
            now_ns - 5_000_000_000,
        )))],
        now_ns - 10_000_000_000,
    );
    let (data, _) =
        runtime::paper::paper_for(&config, names, Some("KR"), Some(PAPER_ACCOUNT), NOW_US).unwrap();
    assert_eq!(data["venue"]["status"], "REPORTED");
    assert_eq!(data["venue"]["state"], "ENABLED");
    assert_eq!(data["venue"]["account_truth"], "HEALTHY");
    assert_eq!(data["venue"]["file"]["freshness"], "FRESH");
    assert_eq!(data["venue"]["file"]["stale_after_sec"], 60);
    assert_eq!(data["broker_cash"]["orderable_cash"], "95000000");
    assert_eq!(data["broker_cash"]["deposit"], "96000000");
    assert_eq!(data["broker_cash"]["source_tr"], "VTTC8908R");
    assert_eq!(data["broker_cash"]["usable_now"], true);
    assert_eq!(data["broker_cash_blank_reason"], Value::Null);
    assert!(
        data["unknown_orders"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["source"] == "VENUE_MANUAL_INTERVENTION" && r["intent_id"] == "i-manual")
    );
    let paper_kr = paper_golden(
        "runtime_paper_kr",
        runtime::paper::paper_for(&config, names, Some("KR"), Some(PAPER_ACCOUNT), NOW_US),
        &fx.world.dir.0,
        &paper.dir.0,
    );
    reasoned("runtime_paper_kr", &paper_kr);
    // The contest return is the broker's 총평가금액 (tot_evlu_amt), not 예수금 + 보유 평가:
    // 예수금 96,000,000 still holds an unsettled buy, the broker's total 99,990,000 nets it.
    assert_eq!(data["broker_cash"]["total_eval"], "99990000");
    assert_eq!(data["broker_cash"]["total_eval_source_tr"], "VTTC8434R");
    let ret = &data["contest"]["return"];
    assert_eq!(ret["status"], "LIVE", "{ret}");
    assert_eq!(ret["total_eval"], "99990000");
    assert_eq!(ret["return_pct"], "-0.01");
    assert_eq!(ret["return_bp"], -1);
    assert_eq!(ret["inputs"]["total_eval"]["source_tr"], "VTTC8434R");
    assert_eq!(ret["inputs"]["total_eval"]["value"], "99990000");
    assert_eq!(ret["inputs"]["deposit"]["value"], "96000000");
    assert!(ret.get("definition_uncertain").is_none(), "{ret}");
    assert!(
        !data["gaps"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|g| g["field"] == "broker_total_eval"),
        "the broker total is carried now"
    );

    // The same file two minutes old: STALE with its time, the cash not usable.
    write_status(
        &paper.dir.0,
        &[paper_status(Some((
            95_000_000,
            96_000_000,
            99_990_000,
            now_ns - 125_000_000_000,
        )))],
        now_ns - 120_000_000_000,
    );
    let (data, files) =
        runtime::paper::paper_for(&config, names, Some("KR"), Some(PAPER_ACCOUNT), NOW_US).unwrap();
    assert_eq!(data["venue"]["file"]["freshness"], "STALE");
    assert!(
        data["venue"]["blank_reason"]
            .as_str()
            .unwrap()
            .contains("다시 쓰지 않음")
    );
    assert_eq!(data["broker_cash"]["usable_now"], false);
    assert_eq!(
        data["broker_cash"]["orderable_cash"], "95000000",
        "the figure stays, marked"
    );
    assert!(
        files
            .iter()
            .any(|f| f.name == "paper_venue_status" && f.status.code() == "STALE")
    );

    // DISABLED: its code, its age not judged, no broker figures.
    write_status(
        &paper.dir.0,
        &[
            stock_host::execution::kis_venue::PaperVenueStatus::disabled(
                PAPER_ACCOUNT,
                "PAPER_ENV_MISSING",
                "paper.env",
            ),
        ],
        now_ns - 3_600_000_000_000,
    );
    let (data, _) =
        runtime::paper::paper_for(&config, names, Some("KR"), Some(PAPER_ACCOUNT), NOW_US).unwrap();
    assert_eq!(data["venue"]["state"], "DISABLED");
    assert_eq!(data["venue"]["reason_code"], "PAPER_ENV_MISSING");
    assert_eq!(data["venue"]["file"]["freshness"], "NOT_JUDGED");
    assert_eq!(data["broker_cash"], Value::Null);
    assert!(
        data["broker_cash_blank_reason"]
            .as_str()
            .unwrap()
            .contains("DISABLED")
    );

    assert!(matches!(
        runtime::paper::paper_for(&config, names, Some("KR"), Some("NOPE"), NOW_US),
        Err(runtime::Refused::NotFound(_))
    ));
    assert!(matches!(
        runtime::paper::paper_for(&config, names, Some("KR"), Some(""), NOW_US),
        Err(runtime::Refused::Invalid("INVALID_ACCOUNT", _))
    ));
    drop(paper);
}

// ── the runner's paper accounts (ui.runtime_paper_accounts.v1) ─────────────

/// One account's line as the runner writes it (`shadow_config::RunnerPaper`):
/// `EXCLUDED` before its ledger opens, `OPEN` with the record it opened on.
fn runner_status(account: &str, open: bool) -> stock_host::shadow_config::PaperAccountStatus {
    use stock_host::shadow_config::{
        PAPER_ACCOUNT_EXCLUDED, PAPER_ACCOUNT_NOT_OPENED, PAPER_ACCOUNT_OPEN,
        PAPER_ACCOUNT_OPENING_SCHEMA, PaperAccountStatus, PaperOpeningRecord,
    };
    let now_ns = NOW_US * 1_000;
    PaperAccountStatus {
        account_id: account.to_string(),
        market: "KR",
        execution_mode: "PAPER",
        state: if open {
            PAPER_ACCOUNT_OPEN
        } else {
            PAPER_ACCOUNT_EXCLUDED
        },
        reason_code: (!open).then_some(PAPER_ACCOUNT_NOT_OPENED),
        detail: (!open).then(|| {
            "execd has sent no broker cash for the account (its venue not opened, DISABLED, or \
             not reporting yet)"
                .to_string()
        }),
        opening: open.then(|| PaperOpeningRecord {
            schema: PAPER_ACCOUNT_OPENING_SCHEMA.to_string(),
            account_id: account.to_string(),
            market: MarketId::Kr,
            execution_mode: "PAPER".to_string(),
            venue: "KIS_PAPER".to_string(),
            opening_cash: Money::new(100_000_000, 0).unwrap(),
            deposit_source_tr: "VTTC8434R".to_string(),
            deposit_as_of_ns: now_ns - 120_000_000_000,
            held_instruments: 0,
            cash_source_tr: "VTTC8908R".to_string(),
            cash_as_of_ns: now_ns - 119_000_000_000,
            observed_at_ns: now_ns - 118_000_000_000,
            opened_at_ns: now_ns - 117_000_000_000,
            config_sha256: "c0ffee".to_string(),
        }),
        tradable_instruments: open.then_some(3),
        // A stand-in for `load_contest_universe`'s refusal text.
        tradable_not_ready: (!open)
            .then(|| "the contest list's lake holds no relations".to_string()),
    }
}

/// `paper_account_status.json` as the runner writes it whole: the document
/// around the production status lines.
fn write_runner_accounts(
    dir: &Path,
    at_ns: i64,
    producer: &str,
    statuses: &[stock_host::shadow_config::PaperAccountStatus],
) {
    let document = json!({
        "schema": stock_host::shadow_config::PAPER_ACCOUNT_STATUS_SCHEMA,
        "produced_at_ns": at_ns,
        "producer": producer,
        "accounts": statuses,
    });
    std::fs::write(
        dir.join(stock_host::shadow_config::PAPER_ACCOUNT_STATUS_FILE),
        serde_json::to_vec_pretty(&document).unwrap(),
    )
    .unwrap();
}

fn runner_row<'v>(data: &'v Value, account: &str) -> &'v Value {
    data["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["account_id"] == account)
        .unwrap_or_else(|| panic!("{account} not in {}", data["accounts"]))
}

/// `ui.runtime_paper_accounts.v1` over the fixture's Shadow deployment and a
/// paper deployment (runtime heartbeat pid 4201): "모의 계좌 미선언" both from
/// no file and from a file the runner restated with no account; a declared
/// account `EXCLUDED`, then `OPEN` with its opening record, as the runner's
/// file states it, judged by whether the heartbeat's process wrote the file
/// (`FRESH`, another process `STALE`, no heartbeat or an odd producer
/// `NOT_JUDGED`); a declared account the file lacks or no file at all; an
/// unreadable file with and without a declaration.
#[test]
fn the_paper_accounts_model_reads_the_runners_status_file() {
    let fx = fixture();
    let state = fx.world.dir.0.clone();
    let paper = paper_deployment("PAPER");
    let now_ns = NOW_US * 1_000;
    let written_at = now_ns - 60_000_000_000;
    let status_file = paper
        .dir
        .0
        .join(stock_host::shadow_config::PAPER_ACCOUNT_STATUS_FILE);

    // The Shadow deployment alone: no declaration, no file.
    let alone = runtime::paper::paper_accounts_for(&fx.config, NOW_US);
    let (data, files) = alone.as_ref().map(|(d, f)| (d.clone(), f.clone())).unwrap();
    assert_eq!(data["status"], "NOT_DECLARED", "{data}");
    assert!(
        data["blank_reason"]
            .as_str()
            .unwrap()
            .contains("러너 상태 기록도 없음"),
        "{data}"
    );
    assert_eq!(data["accounts"], json!([]));
    assert_eq!(data["files"][0]["status"], "MISSING");
    assert!(
        files
            .iter()
            .any(|f| f.name == "paper_account_status" && f.status.code() == "MISSING")
    );
    reasoned("runtime_paper_accounts_none", &data);
    answer_golden("runtime_paper_accounts_none", alone, &state);

    // A file an earlier deployment's runner restated with no account.
    let mut both = fx.config.clone();
    both.state_dirs.push(paper.dir.0.clone());
    write_runner_accounts(&paper.dir.0, written_at, "stock-runtime:4201", &[]);
    let (data, _) = runtime::paper::paper_accounts_for(&both, NOW_US).unwrap();
    assert_eq!(data["status"], "NOT_DECLARED", "{data}");
    assert!(
        data["blank_reason"]
            .as_str()
            .unwrap()
            .contains("러너가 모의 계좌 없음으로 기록("),
        "{data}"
    );
    assert_eq!(data["files"][0]["status"], "MISSING");
    assert_eq!(data["files"][1]["status"], "LOADED");
    assert_eq!(data["files"][1]["accounts"], 0);
    assert_eq!(data["files"][1]["freshness"], "FRESH");
    reasoned("runtime_paper_accounts_restated", &data);
    paper_golden(
        "runtime_paper_accounts_restated",
        runtime::paper::paper_accounts_for(&both, NOW_US),
        &state,
        &paper.dir.0,
    );

    // Declared, and the runner left it out: no ledger yet.
    let mut config = both.clone();
    config
        .shadow_configs
        .push(paper_shadow_config(&paper.dir.0, 60_000));
    write_runner_accounts(
        &paper.dir.0,
        written_at,
        "stock-runtime:4201",
        &[runner_status(PAPER_ACCOUNT, false)],
    );
    let (data, files) = runtime::paper::paper_accounts_for(&config, NOW_US).unwrap();
    assert_eq!(data["status"], "DECLARED");
    assert_eq!(data["blank_reason"], Value::Null);
    let row = runner_row(&data, PAPER_ACCOUNT);
    assert_eq!(row["status"], "REPORTED");
    assert_eq!(row["declared"], true);
    assert_eq!(row["contest"], "hantoo_mtb_2026");
    assert_eq!(row["market"], "KR");
    assert_eq!(row["execution_mode"], "PAPER");
    assert_eq!(row["state"], "EXCLUDED");
    assert_eq!(row["reason_code"], "PAPER_ACCOUNT_NOT_OPENED");
    assert!(row["detail"].as_str().unwrap().contains("no broker cash"));
    assert_eq!(row["opening"], Value::Null);
    assert_eq!(row["tradable_instruments"], Value::Null);
    assert!(row["tradable_not_ready"].is_string());
    assert_eq!(row["file"]["freshness"], "FRESH");
    assert!(
        row["file"]["freshness_reason"]
            .as_str()
            .unwrap()
            .contains("pid 4201")
    );
    assert_eq!(row["file"]["age_sec"], 60);
    assert_eq!(row["blank_reason"], Value::Null);
    assert!(
        files
            .iter()
            .any(|f| f.name == "paper_account_status" && f.status.code() == "OK")
    );

    // Opened: planned, with the record its ledger opened on.
    write_runner_accounts(
        &paper.dir.0,
        written_at,
        "stock-runtime:4201",
        &[runner_status(PAPER_ACCOUNT, true)],
    );
    let out = paper_golden(
        "runtime_paper_accounts_kr",
        runtime::paper::paper_accounts_for(&config, NOW_US),
        &state,
        &paper.dir.0,
    );
    reasoned("runtime_paper_accounts_kr", &out["data"]);
    let row = runner_row(&out["data"], PAPER_ACCOUNT);
    assert_eq!(row["state"], "OPEN");
    assert_eq!(row["reason_code"], Value::Null);
    assert_eq!(row["opening"]["opening_cash"], "100000000");
    assert_eq!(row["opening"]["deposit_source_tr"], "VTTC8434R");
    assert_eq!(row["opening"]["cash_source_tr"], "VTTC8908R");
    assert_eq!(row["opening"]["held_instruments"], 0);
    assert!(row["opening"]["opened_at"].is_string());
    assert_eq!(row["tradable_instruments"], 3);
    assert_eq!(out["data"]["gaps"][0]["field"], "account_as_of");

    // Written by another process than the one beating now: STALE.
    write_runner_accounts(
        &paper.dir.0,
        written_at,
        "stock-runtime:999",
        &[runner_status(PAPER_ACCOUNT, true)],
    );
    let (data, files) = runtime::paper::paper_accounts_for(&config, NOW_US).unwrap();
    let row = runner_row(&data, PAPER_ACCOUNT);
    assert_eq!(row["file"]["freshness"], "STALE");
    let why = row["blank_reason"].as_str().unwrap();
    assert!(why.contains("pid 4201") && why.contains("pid 999"), "{why}");
    assert!(
        files
            .iter()
            .any(|f| f.name == "paper_account_status" && f.status.code() == "STALE")
    );

    // A producer that names no runtime pid: not judged.
    write_runner_accounts(
        &paper.dir.0,
        written_at,
        "someone",
        &[runner_status(PAPER_ACCOUNT, true)],
    );
    let (data, _) = runtime::paper::paper_accounts_for(&config, NOW_US).unwrap();
    assert_eq!(
        runner_row(&data, PAPER_ACCOUNT)["file"]["freshness"],
        "NOT_JUDGED"
    );

    // A deployment whose runtime never beat: not judged either.
    let quiet = World::new();
    write_runner_accounts(
        &quiet.dir.0,
        written_at,
        "stock-runtime:4201",
        &[runner_status(PAPER_ACCOUNT, false)],
    );
    let mut lone = fx.config.clone();
    lone.state_dirs = vec![quiet.dir.0.clone()];
    let (data, _) = runtime::paper::paper_accounts_for(&lone, NOW_US).unwrap();
    let row = runner_row(&data, PAPER_ACCOUNT);
    assert_eq!(row["file"]["freshness"], "NOT_JUDGED");
    assert!(
        row["file"]["freshness_reason"]
            .as_str()
            .unwrap()
            .contains("heartbeat 없음")
    );
    drop(quiet);

    // Declared, the file states another account only.
    write_runner_accounts(
        &paper.dir.0,
        written_at,
        "stock-runtime:4201",
        &[runner_status("KR-PAPER-2", false)],
    );
    let (data, _) = runtime::paper::paper_accounts_for(&config, NOW_US).unwrap();
    assert_eq!(runner_row(&data, "KR-PAPER-2")["declared"], false);
    // An excluded account the deployment does not declare: no contest, no opening record.
    reasoned("runtime_paper_accounts excluded", &data);
    let row = runner_row(&data, PAPER_ACCOUNT);
    assert_eq!(row["status"], "NOT_REPORTED");
    assert_eq!(row["state"], Value::Null);
    assert!(
        row["blank_reason"]
            .as_str()
            .unwrap()
            .contains("기록된 계좌: KR-PAPER-2")
    );

    // Declared, no file at all.
    std::fs::remove_file(&status_file).unwrap();
    let (data, _) = runtime::paper::paper_accounts_for(&config, NOW_US).unwrap();
    assert_eq!(data["status"], "DECLARED");
    let row = runner_row(&data, PAPER_ACCOUNT);
    assert_eq!(row["status"], "NOT_REPORTED");
    assert!(
        row["blank_reason"]
            .as_str()
            .unwrap()
            .contains("러너 상태 기록 없음")
    );

    // An unreadable file: the declared account cannot be said absent, and
    // without a declaration neither can "미선언".
    std::fs::write(
        &status_file,
        br#"{"schema":"paper_account_status.v0","accounts":[]}"#,
    )
    .unwrap();
    let (data, files) = runtime::paper::paper_accounts_for(&config, NOW_US).unwrap();
    assert_eq!(runner_row(&data, PAPER_ACCOUNT)["status"], "UNREADABLE");
    assert!(
        files
            .iter()
            .any(|f| f.name == "paper_account_status" && f.status.code() == "UNREADABLE")
    );
    let (data, _) = runtime::paper::paper_accounts_for(&both, NOW_US).unwrap();
    assert_eq!(data["status"], "UNREADABLE", "{data}");
    assert!(
        data["blank_reason"]
            .as_str()
            .unwrap()
            .contains("paper_account_status.v1")
    );
    drop(paper);
}

/// The deployed layout: the paper account beside the Shadow account in one
/// runtime. Before its first order the heartbeat cannot be pinned on it, so
/// only the `shadow_config.v1` `paper[]` declaration says it is the KIS paper
/// venue and the default account (정민님 2026-10-21 — no Shadow account), the
/// paper model reads it, and an order of another mode contradicts the
/// declaration.
#[test]
fn a_declared_paper_account_in_the_shadow_deployment_is_the_paper_venue() {
    let mut fx = fixture();
    fx.world
        .initialize(&stock_execution::AccountKey::new(PAPER_ACCOUNT, MarketId::Kr).unwrap());
    let names = &fx.names;

    // Undeclared: the second account is UNKNOWN (U6), never guessed from its name.
    let read = RuntimeRead::poll(&fx.config, NOW_US);
    let auto = runtime::auto(&read, "KR", names);
    assert_eq!(venue_of(&auto.data, PAPER_ACCOUNT)["venue_kind"], "UNKNOWN");

    // Declared: KIS_PAPER by the declaration, the default and the only one listed.
    let mut config = fx.config.clone();
    config
        .shadow_configs
        .push(paper_shadow_config(&fx.world.dir.0, 60_000));
    let read = RuntimeRead::poll(&config, NOW_US);
    let auto = runtime::auto(&read, "KR", names);
    assert_eq!(auto.data["account_id"], PAPER_ACCOUNT);
    let listed = venue_of(&auto.data, PAPER_ACCOUNT);
    assert_eq!(listed["venue_kind"], "KIS_PAPER", "{listed}");
    assert_eq!(listed["execution_mode"], "PAPER");
    assert_eq!(listed["execution_mode_source"], "SHADOW_CONFIG");
    assert_eq!(auto.data["accounts"].as_array().unwrap().len(), 1);
    let (portfolio, _) =
        runtime::portfolio::portfolio_for(&config, names, Some("KR"), None, NOW_US).unwrap();
    assert_eq!(portfolio["account"]["account_id"], PAPER_ACCOUNT);
    let (data, _) =
        runtime::paper::paper_for(&config, names, Some("KR"), Some(PAPER_ACCOUNT), NOW_US).unwrap();
    assert_eq!(data["venue_kind"], "KIS_PAPER");
    assert_eq!(data["venue"]["status"], "NOT_REPORTED");
    assert_eq!(data["contest"]["contest_id"], "hantoo_mtb_2026", "{data}");

    // An order of another mode on the declared account: UNKNOWN with why.
    {
        let conn = fx.world.db(stock_runtime::lifecycle::ServiceKind::Execd);
        conn.pragma_update(None, "ignore_check_constraints", true)
            .unwrap();
        plant_order(
            &conn,
            "o-odd",
            "i-odd",
            "KR:005930",
            "sc-odd",
            1,
            0,
            "SUBMITTED",
            BASE_NS,
        );
        conn.execute(
            "UPDATE orders SET execution_mode = 'SHADOW' WHERE order_id = 'o-odd'",
            [],
        )
        .unwrap();
    }
    let read = RuntimeRead::poll(&config, NOW_US);
    let auto = runtime::auto(&read, "KR", names);
    let listed = venue_of(&auto.data, PAPER_ACCOUNT);
    assert_eq!(listed["venue_kind"], "UNKNOWN");
    assert!(
        listed["blank_reason"]
            .as_str()
            .unwrap()
            .contains("모의 계좌로 선언"),
        "{listed}"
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
    for (route, schema) in [("paper", "ui.runtime_paper.v1")] {
        let (status, body) = get(
            addr,
            &format!("/api/v1/runtime/{route}?market=KR&account={ACCOUNT_KR}"),
        )
        .await;
        assert_eq!(
            (status, body["schema"].as_str()),
            (200, Some(schema)),
            "{body}"
        );
        assert_eq!(body["data"]["account_id"], ACCOUNT_KR);
        let (status, _) = get(
            addr,
            &format!("/api/v1/runtime/{route}?market=KR&account=NOPE"),
        )
        .await;
        assert_eq!(status, 404);
        let (status, _) = get(addr, &format!("/api/v1/runtime/{route}?market=KR")).await;
        assert_eq!(status, 422, "account= is required");
    }
    let (status, body) = get(addr, "/api/v1/runtime/paper-accounts").await;
    assert_eq!(
        (status, body["schema"].as_str()),
        (200, Some("ui.runtime_paper_accounts.v1")),
        "{body}"
    );
    assert_eq!(body["source"]["kind"], "RUNTIME");
    assert!(body["data"]["status"].is_string(), "{body}");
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
    // FIX-1025 E8: the no-trade route is gone.
    let (status, _) = get(addr, "/api/v1/runtime/no-trade?market=KR").await;
    assert_eq!(status, 404);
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
    // The P&L read: the paper account (default) and the Toss account answer, anything else is
    // out of contract.
    let (status, body) = get(addr, "/api/v1/runtime/pnl?market=KR").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["schema"], "ui.runtime_pnl.v1");
    assert_eq!(body["source"]["kind"], "RUNTIME");
    assert_eq!(body["data"]["basis"], "BROKER_ACCOUNT_DAY");
    let (status, body) = get(addr, "/api/v1/runtime/pnl?market=US&account=toss").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["basis"], "TOSS_PNL_SAMPLE");
    assert_eq!(body["data"]["flows_unknown"], true);
    let (status, _) = get(addr, "/api/v1/runtime/pnl?market=KR&account=nope").await;
    assert_eq!(status, 422);
    let (status, _) = get(addr, "/api/v1/runtime/pnl?market=JP").await;
    assert_eq!(status, 422);
    running.stop().await.unwrap();
}

/// An operator-stopped stack (2026-10-11 desk: `stockctl.json` phase STOPPED last written
/// 2026-10-04, `stock-runtime.json` exited with lifecycle STOPPED): the supervisor stops
/// writing once it has stopped, so its last document is the standing fact until the next
/// start, not a frozen one. `ui.safety.v1.runner` keeps that judgement — not running,
/// lifecycle STOPPED, the document's time and age — and staleness is its own mark, meaningful
/// only for a supervisor that should still be writing. The golden is pinned by the code
/// before the change first.
#[test]
fn an_operator_stopped_runner_is_stopped_not_unknown() {
    let mut fx = fixture();
    // A week before the poll, the stack stopped: the runtime exited, its last snapshot
    // says STOPPED, the supervisor's last phase is STOPPED.
    let stopped_ns = NOW_US * 1_000 - 7 * 24 * HOUR;
    publish_health(&mut fx.world, stopped_ns, false);
    let dir = fx.world.dir.0.clone();
    let health_dir = dir.join("health");
    let edit = |file: &str, change: &dyn Fn(&mut Value)| {
        let path = health_dir.join(file);
        let mut doc: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        change(&mut doc);
        health::publish(&dir, file, &serde_json::to_vec(&doc).unwrap()).unwrap();
    };
    edit("stockctl.json", &|doc| doc["phase"] = json!("STOPPED"));
    edit("stock-runtime.json", &|doc| {
        doc["snapshot"]["lifecycle_state"] = json!("STOPPED");
    });
    let runner = runtime::runner_block(&RuntimeRead::poll(&fx.config, NOW_US));
    golden("safety_runner_stopped", &normalized(&runner, &dir));
    reasoned("safety_runner_stopped", &runner);
    assert_eq!(runner["alive"], false, "{runner}");
    assert_eq!(runner["lifecycle_state"], "STOPPED");
    assert_eq!(runner["supervisor_phase"], "STOPPED");
    assert_eq!(
        runner["supervisor_stale"], false,
        "a stopped supervisor writes no more"
    );
    assert_eq!(runner["supervisor_age_sec"], 7.0 * 24.0 * 3600.0);
}

/// 11-02 후보 page: the runner alive and the executor's health document gone — 주문 권한 is not
/// known, and the block says why beside the blank (the desk showed "서버가 값도 사유도 보내지
/// 않음": the runner's own `blank_reason` is empty while it is alive). A stated flag carries no
/// such key (the `safety_runner_*` goldens).
#[test]
fn an_unknown_order_capability_states_its_cause() {
    let fx = fixture();
    let dir = fx.world.dir.0.clone();
    std::fs::remove_file(dir.join("health").join("stock-execd.json")).unwrap();
    let runner = runtime::runner_block(&RuntimeRead::poll(&fx.config, NOW_US));
    assert_eq!(runner["alive"], true, "{runner}");
    assert!(runner["blank_reason"].is_null(), "{runner}");
    assert!(runner["broker_write_capable"].is_null(), "{runner}");
    let why = runner["broker_write_capable_blank_reason"]
        .as_str()
        .unwrap_or_default();
    assert!(why.starts_with("집행기 건강 기록 없음"), "{runner}");
    reasoned("safety_runner_no_execd", &runner);
}

/// T2.5 `ui.sell_slot.v1` (lead decision 4): per account and instrument the one sell slot, from
/// what the production writers left. The KR lot (30 shares, stop 950, no entry ATR, no
/// take-profit line) holds no sell of ours: `NONE`, its structural stop with its shares and no
/// near-stop price (no entry ATR — that reason, never a zero), no take-profit watched, and the
/// bid's cause (this fixture's deployment states no quote tolerance). Asked without a symbol the
/// market's every held instrument comes; every blank says why.
#[test]
fn the_sell_slot_states_the_lots_stop_and_its_empty_slot() {
    use stock_host::surface_http::analysis::sell_slot;
    let fx = fixture();
    let ask = |list: &[(&str, &str)]| -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    };
    let (data, _) = sell_slot::read(
        &fx.config,
        &ask(&[("market", "KR"), ("symbol", "005930")]),
        NOW_US,
    )
    .unwrap();
    let slots = data["slots"].as_array().expect("slots");
    assert_eq!(slots.len(), 1, "{data}");
    let slot = &slots[0];
    assert_eq!(slot["account_id"], ACCOUNT_KR);
    assert_eq!(slot["instrument_id"], "KR:005930");
    assert_eq!(slot["symbol"], "005930");
    assert_eq!(slot["state"], "NONE");
    assert_eq!(slot["order"], Value::Null);
    assert_eq!(slot["order_blank_reason"]["code"], "NOT_APPLICABLE");
    assert_eq!(slot["take_profits"], json!([]));
    // FLOW-1018 §1-7 '구현 10-18 — 프로필': the system's take-profit is the strong-band judgment's
    // (x11 · x12 · x13), stated beside the slots — TP2 is no line a touch sells.
    assert_eq!(data["auto_take_profit"]["source"], "STRONG_BAND_JUDGMENT");
    assert_eq!(
        data["auto_take_profit"]["rows"].as_array().map(|rows| rows
            .iter()
            .map(|row| row["row"].clone())
            .collect::<Vec<_>>()),
        Some(vec![json!("x11"), json!("x12"), json!("x13")]),
        "{data}"
    );
    assert_eq!(slot["stops"][0]["kind"], "STRUCTURE");
    assert_eq!(slot["stops"][0]["price"], "950");
    assert_eq!(slot["stops"][0]["qty"], "30");
    assert_eq!(slot["stops"][0]["near_stop"], Value::Null);
    assert_eq!(
        slot["stops"][0]["near_stop_blank_reason"]["code"],
        "NOT_APPLICABLE"
    );
    assert!(
        slot["bid"].is_null() && slot["bid_blank_reason"].is_object(),
        "{slot}"
    );
    // 정민님 10-19 변경 2: the bid's distance to the line and the near-stop flag — no bid here, so
    // the distance carries the bid's own cause; no entry ATR, so `near` the ATR's.
    assert_eq!(slot["stops"][0]["distance_bp"], Value::Null);
    assert_eq!(
        slot["stops"][0]["distance_bp_blank_reason"],
        slot["bid_blank_reason"]
    );
    assert_eq!(slot["stops"][0]["near"], Value::Null);
    assert_eq!(
        slot["stops"][0]["near_blank_reason"]["code"],
        "NOT_APPLICABLE"
    );
    // Owner ticket design 2026-10-19: every stop row states its floor and its state and P&L (or
    // why not) — a lot without a person's lines has no line number — and the slot's lots carry
    // their lines (or why not).
    assert_eq!(slot["stops"][0]["floor"], "950");
    assert_eq!(slot["stops"][0]["n"], Value::Null);
    assert!(
        slot["stops"][0]["state"].is_string() || slot["stops"][0]["state_blank_reason"].is_object(),
        "{slot}"
    );
    assert_eq!(slot["lots"].as_array().map(Vec::len), Some(1), "{slot}");
    assert!(
        slot["lots"][0]["lines"].is_object() || slot["lots"][0]["lines_blank_reason"].is_object(),
        "{slot}"
    );
    assert_eq!(blank::reasonless_nulls(&data), Vec::<String>::new());
    let (market, _) = sell_slot::read(&fx.config, &ask(&[("market", "KR")]), NOW_US).unwrap();
    assert_eq!(
        market["slots"].as_array().map(Vec::len),
        Some(1),
        "the market's held instruments: {market}"
    );
    assert_eq!(blank::reasonless_nulls(&market), Vec::<String>::new());
    assert!(sell_slot::read(&fx.config, &ask(&[("market", "JP")]), NOW_US).is_err());
}

/// FIX-1025 C6(c): the system page lists an older version the revision holds `NO_NEW` beside its
/// strategy's member (`deployment_held`), flagged held, as well as the member itself.
#[test]
fn a_held_version_is_listed_beside_its_member() {
    let fx = fixture();
    let conn = rusqlite::Connection::open(fx.world.dir.0.join("runtime.sqlite")).unwrap();
    conn.pragma_update(None, "foreign_keys", false).unwrap();
    conn.execute_batch(
        "INSERT INTO active_pointer (id, revision) VALUES (1, 3);
         INSERT INTO deployment_member (revision, strategy_id, package_id, runtime_state)
           VALUES (3, 'S04', 'pkg-new', 'ACTIVE');
         INSERT INTO deployment_held (revision, strategy_id, package_id) VALUES (3, 'S04', 'pkg-old');",
    )
    .unwrap();
    drop(conn);
    let read = RuntimeRead::poll(&fx.config, NOW_US);
    let health = runtime::system(&read);
    let packages = &health.data["packages"];
    assert_eq!(packages["active_revision"], 3, "{packages}");
    let members = packages["members"].as_array().unwrap();
    let rows: Vec<(&str, &str, bool)> = members
        .iter()
        .map(|m| {
            (
                m["package_id"].as_str().unwrap(),
                m["runtime_state"].as_str().unwrap(),
                m["held"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![("pkg-new", "ACTIVE", false), ("pkg-old", "NO_NEW", true)]
    );
}

/// DESK-1101 P3-1, the importer tick's change gate over the production writers' stores
/// (`materializer` "# Change gate"): (a) a tick after which nothing committed reads no store and
/// builds no runner model (their republish is held), and a heartbeat alone is restated, not read;
/// (b) a kill latch — a row of another table — reads `runtime.sqlite` again on that tick and once
/// more on the next, then the gate keeps again, and the auto model shows the latch once its hold
/// passed; (c) the liveness rows still advance: the system model shows the restated heartbeat.
#[test]
fn the_tick_reads_the_runner_stores_again_only_when_a_row_besides_liveness_committed() {
    use std::sync::Arc;
    use stock_host::surface_http::hub::Hub;
    use stock_host::surface_http::materializer::{Materializer, Model, ProcessFacts};
    let mut fx = fixture();
    // An empty log on both stores, so no automatic checkpoint lands inside the test's commits.
    for db in ["runtime.sqlite", "execution.sqlite"] {
        let conn = rusqlite::Connection::open(fx.world.dir.0.join(db)).unwrap();
        let busy: i64 = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))
            .unwrap();
        assert_eq!(busy, 0, "{db}");
    }
    let repo = legacy_repo::LegacyRepo::full("change-gate");
    let mut m = Materializer::new(
        repo.root(),
        Arc::new(Hub::default()),
        ProcessFacts {
            bind: "127.0.0.1:0".into(),
            started_at_us: 0,
            poll: Duration::from_secs(1),
            assets: repo.root().join("dist"),
            runtime: fx.config.clone(),
        },
    );
    let s = 1_000_000;
    let t0 = NOW_US;
    m.tick(t0);
    m.tick(t0 + s);
    let start = m.gate_stats().clone();
    assert_eq!(
        start.runtime_read, 2,
        "the first read and its confirmation: {start:?}"
    );
    assert_eq!(start.runtime_kept, 0);
    // (a) Nothing committed: no store read, no runner model built (published at t0, held 5 s).
    let report = m.tick(t0 + 2 * s);
    let stats = m.gate_stats().clone();
    assert_eq!(stats.runtime_read, start.runtime_read, "{stats:?}");
    assert_eq!(stats.runtime_kept, 1);
    assert_eq!(
        stats.built.get("runtime_auto_kr"),
        start.built.get("runtime_auto_kr")
    );
    assert!(
        stats.kept.get("runtime_auto_kr").is_some_and(|n| *n >= 1),
        "{stats:?}"
    );
    assert!(
        report
            .invalidated
            .iter()
            .all(|(topic, _)| !topic.starts_with("runtime_")),
        "{:?}",
        report.invalidated
    );
    // A heartbeat alone: restated, not read.
    let now = fx.world.tick();
    fx.world
        .runtime()
        .write_runtime_heartbeat(4242, 99, ExecutionMode::Shadow, now)
        .unwrap();
    m.tick(t0 + 3 * s);
    let stats = m.gate_stats().clone();
    assert_eq!(stats.runtime_read, start.runtime_read, "{stats:?}");
    assert_eq!(stats.runtime_kept, 2);
    // (c) Past its hold the system model is built from the restated heartbeat.
    m.tick(t0 + 7 * s);
    let system: Value =
        serde_json::from_slice(&m.store().model(Model::RuntimeSystem).body).unwrap();
    let heartbeats = system["data"]["heartbeats"].as_array().unwrap();
    assert!(
        heartbeats.iter().any(|h| h["sequence"] == 99),
        "{heartbeats:?}"
    );
    assert_eq!(m.gate_stats().runtime_read, start.runtime_read);
    // (b) A kill latch moves runtime.sqlite: read on that tick and confirmed on the next.
    let auto: Value = serde_json::from_slice(&m.store().model(Model::RuntimeAutoKr).body).unwrap();
    assert_eq!(auto["data"]["control"]["state"], "ABSENT");
    fx.world.engage_kill();
    m.tick(t0 + 8 * s);
    let stats = m.gate_stats().clone();
    assert_eq!(stats.runtime_read, start.runtime_read + 1, "{stats:?}");
    assert!(
        stats.runtime_why.get("pages").is_some_and(|n| *n >= 1),
        "{stats:?}"
    );
    m.tick(t0 + 9 * s);
    let stats = m.gate_stats().clone();
    assert_eq!(stats.runtime_read, start.runtime_read + 2, "{stats:?}");
    let confirms = |stats: &stock_host::surface_http::materializer::GateStats| {
        stats.runtime_why.get("confirm").copied().unwrap_or(0)
    };
    assert_eq!(confirms(&stats), confirms(&start) + 1, "{stats:?}");
    m.tick(t0 + 10 * s);
    assert_eq!(m.gate_stats().runtime_read, start.runtime_read + 2);
    m.tick(t0 + 16 * s);
    let auto: Value = serde_json::from_slice(&m.store().model(Model::RuntimeAutoKr).body).unwrap();
    // The bare latch row (no `human_account_control` beside it) is read as the runtime's own reader
    // reads it: no longer `ABSENT`, never "not engaged".
    let control = &auto["data"]["control"];
    assert_ne!(control["state"], "ABSENT", "{control}");
    assert_ne!(control["kill"]["engaged"], false, "{control}");
}
