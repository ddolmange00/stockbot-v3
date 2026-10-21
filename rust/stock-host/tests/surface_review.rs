//! `plan/UI.md` §18 — the portfolio and review read models over a state
//! directory the production writers filled.
//!
//! The fixture is `support/world.rs`'s two in-process services: a KR and a US
//! Shadow account; on KR one lot bought and sold through the whole execution
//! path (a closed trade with a realized outcome), its session's decision run
//! sealed by the runtime's own `seal_run`, a trial and its capsule registered
//! through the host, then a second lot bought and left open under a new run
//! with its position state. US is opened and left flat: the same depth with
//! nothing in it, stated as zero rows rather than as a missing section.
//!
//! Goldens live in `tests/fixtures/runtime/golden/` beside the §16 ones (the
//! desk's vitest and FIXTURE mode read them); `STOCK_HOST_UPDATE_GOLDEN=1`
//! rewrites them.

#[path = "support/world.rs"]
mod world;

#[path = "support/legacy_repo.rs"]
mod legacy_repo;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use stock_domain::candidate::CandidateId;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::market::MarketId;
use stock_domain::numeric::Money;
use stock_domain::scenario::Horizon;
use stock_execution::LotId;
use stock_host::composition::nav_history::{FLOW_BASIS_OPENING_IMMUTABLE, NavPoint};
use stock_host::execution::{CrashPoint, PositionCommit, RunLink, RunOpening, TickCommit};
use stock_host::legacy_import::Importer;
use stock_host::surface_http::briefing::NameIndex;
use stock_host::surface_http::runtime::review;
use stock_host::surface_http::runtime::{self, RuntimeConfig};
use stock_host::surface_http::{ServeConfig, parse_bind, start};
use stock_position::{
    LadderStage, PlannedLadder, PositionOpen, PositionState, Purpose, Reservation,
    ReservationClass, Sleeve,
};
use stock_runtime::event::EventId;
use stock_runtime::replay::ReplayMode;
use stock_runtime::tape::{CapitalOpening, StepItem, StepKind, TapeLink};
use stock_runtime::{ReproCapsule, TrialSpec, TrialSpecHash};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use world::*;

const EXIT: i64 = 1_100;
const EXIT_FEE: i64 = 60;
const SESSION_1: &str = "run:KR-ACCT-1:2023-11-15";
const SESSION_2: &str = "run:KR-ACCT-1:2023-11-16";
const LAKE_PINS: &str = include_str!("../../stock-runtime/tests/fixtures/lake_pin_evidence.json");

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

/// One tick that opens `run_id` with a two-link decision and carries `positions`.
fn open_run(world: &mut World, run_id: &str, positions: Vec<PositionCommit>) {
    let mut seq = world.runtime().runner_state().unwrap().issued_seq;
    let item = format!("cand-{run_id}");
    seq += 1;
    let root = link(run_id, StepKind::CandidateTransition, &item, seq, None);
    let root_id = root.link.link_id.clone();
    seq += 1;
    let child = link(
        run_id,
        StepKind::ScenarioRevision,
        &format!("scn-{run_id}"),
        seq,
        Some(&root_id),
    );
    let now = world.tick();
    let tick = TickCommit {
        tick_seq: u64::try_from(now.monotonic_ns).unwrap(),
        issued_seq: seq,
        journal: vec![json!({"tick": run_id})],
        runs: vec![RunOpening {
            run_id: run_id.into(),
            account_id: ACCOUNT_KR.into(),
            replay_mode: ReplayMode::Shadow,
            release_identity: "a".repeat(64),
        }],
        links: vec![root, child],
        positions,
        ..TickCommit::default()
    };
    world
        .runtime()
        .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
        .unwrap();
}

fn open_state(shares: i64, stop: i64) -> PositionState {
    PositionState::open(PositionOpen {
        pin: pin("W01"),
        instrument_id: instrument(),
        qty: qty(shares),
        avg_price: price(PRICE),
        initial_stop: Some(price(stop)),
        initial_risk_1r: money((PRICE - stop) * shares),
        ladder: PlannedLadder::empty(),
        sleeve: Sleeve::Swing,
        reservation: Reservation::new(ReservationClass::HardReserved, qty(shares), price(PRICE))
            .unwrap(),
        opened_at_seq: ordering(1),
        clock_ns: 1_000,
    })
    .unwrap()
}

/// The runner's trial id for a sealed run (`composition::runner::record_trials`).
fn trial_for(run_id: &str) -> TrialSpec {
    let evidence: Value = serde_json::from_str(LAKE_PINS).unwrap();
    let mut trial = evidence["trials"][0].clone();
    trial["trial_id"] = json!(format!("shadow:{run_id}:W01@1.0.0"));
    trial["hypothesis_id"] = json!("W01");
    serde_json::from_value(trial).unwrap()
}

fn capsule(spec: &TrialSpec) -> ReproCapsule {
    let evidence: Value = serde_json::from_str(LAKE_PINS).unwrap();
    let trial = &evidence["trials"][0];
    serde_json::from_value(json!({
        "release_bundle_id": "release-1",
        "trial_spec_hash": TrialSpecHash::derive(spec).as_str(),
        "package_set_hash": "b".repeat(64),
        "config_hash": "c".repeat(64),
        "dataset_generation_ids": trial["data_generations"],
        "dataset_restores": [],
        "input_snapshot": "FIXED",
        "universe_snapshot_id": trial["universe_snapshot"],
        "calendar_revision": trial["calendar_revision"],
        "corporate_action_revision": trial["corporate_action_revision"],
        "fill_model_version": "fill-1",
        "cost_model_version": trial["cost_model_version"],
        "seed": 42,
        "rng_algorithm_version": "chacha20.v1",
        "stream_partition_version": "stream.v1",
        "replay_mode": "SHADOW_REPLAY",
        "decision_tape_hash": "d".repeat(64),
        "terminal_accounting_hash": "e".repeat(64),
    }))
    .unwrap()
}

fn shadow_config(dir: &Path) -> PathBuf {
    let instrument = |id: &str, market: &str, symbol: &str| json!({"instrument_id": id, "venue_symbol": {"market": market, "symbol": symbol, "valid_from_ns": 0, "valid_to_ns": null}});
    let document = json!({
        "schema": "shadow_config.v1",
        "instruments": [instrument("KR:005930", "KR", "005930"), instrument("US:AAPL", "US", "AAPL")],
    });
    let path = dir.join("shadow_config.json");
    std::fs::write(&path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
    path
}

/// `hh:mm` KST of `date`, ns.
fn kst_at(date: &str, h: u32, m: u32) -> i64 {
    use chrono::TimeZone;
    let date = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap();
    chrono::FixedOffset::east_opt(9 * 3_600)
        .unwrap()
        .from_local_datetime(&date.and_hms_opt(h, m, 0).unwrap())
        .unwrap()
        .timestamp_nanos_opt()
        .unwrap()
}

/// The three arms of one KR candidate discovered 2023-11-13 10:00 KST
/// (`composition::counterfactual`): IMMEDIATE enters 11-14 at 10 010 and is
/// stopped 11-15; the runner never filled (ACTIVE_RULE 0 R); STARTER_ONLY is
/// a third of IMMEDIATE.
fn entry_arms() -> Vec<stock_host::composition::counterfactual::ArmRow> {
    use stock_host::composition::counterfactual::{
        ArmLabel, ArmPlan, CandidateArms, RunnerEntry, label_arms,
    };
    use stock_host::composition::valuation::ForwardBar;
    let price = |raw: i64| stock_domain::numeric::Price::new(raw, 0).unwrap();
    let session = |date: &str, o: i64, h: i64, l: i64, c: i64| ForwardBar {
        bar: stock_data::bar::Bar::new(
            kst_at(date, 9, 0),
            price(o),
            price(h),
            price(l),
            price(c),
            1_000,
        )
        .unwrap(),
        available_at_ns: kst_at(date, 15, 40),
    };
    let bars = [
        session("2023-11-14", 10_000, 10_100, 9_950, 10_050),
        session("2023-11-15", 9_800, 9_850, 9_650, 9_700),
    ];
    let params = stock_position::StrategyParams::canonical().unwrap();
    let fees =
        stock_execution::FeeSchedule::Kr(stock_data::cost::KrCostModel::default_2026().unwrap());
    let runner = RunnerEntry::NotEntered("HORIZON_EXPIRED".into(), kst_at("2023-11-15", 15, 0));
    let none = std::collections::BTreeSet::new();
    let discovered = kst_at("2023-11-13", 10, 0);
    let input = CandidateArms {
        candidate_id: "S04_SWING_BREAKOUT:KR:005930:arms-1",
        instrument_id: "KR:005930",
        strategy_id: "S04_SWING_BREAKOUT",
        package_version: "1.1.0",
        discovery_axis: "STRUCTURAL",
        market: stock_domain::market::MarketId::Kr,
        discovered_at_ns: discovered,
        ready_at_ns: discovered,
        plan: Ok(ArmPlan {
            entry: price(10_200),
            stop: price(9_700),
            target: None,
        }),
        params: Some(&params),
        fees: &fees,
        slippage: stock_domain::numeric::Fixed::new(5, 4).unwrap(),
        notional_cap: Some((200_000, 5_000)),
        bars: &bars,
        market_newest_ns: None,
        runner: &runner,
        written: &none,
        playbook: None,
    };
    label_arms(&input, kst_at("2023-11-15", 16, 0))
        .into_iter()
        .map(|(arm, label)| match label {
            ArmLabel::Labeled(row) => row,
            other => panic!("{arm:?}: {other:?}"),
        })
        .collect()
}

struct Fixture {
    world: World,
    config: RuntimeConfig,
    names: NameIndex,
    _repo: legacy_repo::LegacyRepo,
}

fn fixture() -> Fixture {
    let mut world = World::new();
    world.initialize(&kr());
    let now = world.tick();
    world
        .runtime()
        .initialize_execution_account(&us(), Money::new(1_500_000, 2).unwrap(), now)
        .unwrap();

    // Session 1: a round trip, then the run sealed on a flat book.
    let mut entry = ScriptAdapter::filling("fill-in-1");
    world.buy("W01", "i-in-1", "lot-kr-1", 30, &mut entry, 1);
    let mut exit = ScriptAdapter::filling_at("fill-out-1", EXIT, EXIT_FEE);
    world.sell(
        "W01",
        "i-out-1",
        "lot-kr-1",
        30,
        Purpose::Exit,
        &mut exit,
        20,
    );
    open_run(&mut world, SESSION_1, Vec::new());
    let now = world.tick();
    world
        .runtime()
        .seal_run(
            SESSION_1,
            CapitalOpening::new(i128::from(OPENING), 0, 0, 0).unwrap(),
            now,
        )
        .unwrap();
    let spec = trial_for(SESSION_1);
    let now = world.tick();
    world
        .runtime()
        .record_trial(&spec, now.unix_ns, now)
        .unwrap();
    let now = world.tick();
    world
        .runtime()
        .record_capsule(&capsule(&spec), now.unix_ns, now)
        .unwrap();

    // Session 2: a lot bought and held, its position state and management memory (the
    // entry's stage, X 960 over H 950, the zone machine not yet judged), the run open.
    let mut entry = ScriptAdapter::filling("fill-in-2");
    world.buy("W01", "i-in-2", "lot-kr-2", 20, &mut entry, 30);
    let lot = CandidateId::new("KR:005930", "W01", "1.0.0", "SWING", Horizon::Weeks, 1).unwrap();
    let mut memory = manage_sidecar(
        MarketId::Kr,
        &lot,
        "i-in-2",
        LadderStage::InitialRisk,
        ("2023-11-16", "2023-11-16", 1),
    );
    memory["entry_structure_lo"] = json!(price(960));
    open_run(
        &mut world,
        SESSION_2,
        vec![PositionCommit {
            position_id: format!("{ACCOUNT_KR}:lot-kr-2"),
            account_id: ACCOUNT_KR.into(),
            lot_id: LotId::new("lot-kr-2").unwrap(),
            state: open_state(20, 950),
            sidecar: memory,
            applied_cursor: 0,
            expected_row_version: None,
        }],
    );

    // KR's session-close NAV history (generation 20): session 1's close,
    // valued; the next one's, not valued (a lot had no mark). US has none.
    let book = OPENING + 30 * (EXIT - PRICE) - FEE - EXIT_FEE;
    for (session, valued) in [("2023-11-15", true), ("2023-11-16", false)] {
        let now = world.tick();
        let point = NavPoint {
            account_id: ACCOUNT_KR.into(),
            market: "KR".into(),
            session_date: session.parse().unwrap(),
            closed_at_ns: now.unix_ns - 1,
            recorded_at_ns: now.unix_ns,
            currency: "KRW".into(),
            scale: 0,
            account_revision: 1,
            book_at_cost_raw: book,
            flow_raw: 0,
            cumulative_flow_raw: 0,
            flow_adjusted_raw: book,
            flow_basis: FLOW_BASIS_OPENING_IMMUTABLE,
            valuation_nav: valued.then(|| book.to_string()),
            valuation_reason: (!valued).then(|| "1 lot(s) without a mark at the close".into()),
        };
        assert!(world.runtime().record_nav_point(&point).unwrap(), "written");
        assert!(
            !world.runtime().record_nav_point(&point).unwrap(),
            "a retry"
        );
    }

    // A KR candidate's U5 arms, labelled by the runner's kernel.
    let rows = entry_arms();
    assert_eq!(
        world.runtime().record_counterfactual_arms(&rows).unwrap(),
        3
    );

    let repo = legacy_repo::LegacyRepo::full("review-names");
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
    }
}

/// The poll's clock: just after the world's own instants.
const NOW_US: i64 = BASE_NS / 1_000 + 1_000_000;

fn normalized(value: &Value, state: &Path) -> Value {
    let text = state.display().to_string();
    let escaped = text.replace('\\', "\\\\");
    let raw = serde_json::to_string(value).unwrap();
    let raw = raw.replace(&escaped, "<state>").replace(&text, "<state>");
    serde_json::from_str(&raw).unwrap()
}

fn golden(name: &str, answer: runtime::Answer, state: &Path) -> Value {
    let (data, files) = answer.unwrap();
    // A golden pins the file, not this platform's separator.
    let text = state.display().to_string();
    let files: Vec<Value> = files
        .iter()
        .map(|f| {
            let path = f.path.replace(&text, "<state>").replace('\\', "/");
            json!({"name": f.name, "path": path, "status": f.status.code(), "blank_reason": f.blank_reason})
        })
        .collect();
    let actual = normalized(&json!({"data": data, "files": files}), state);
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/runtime/golden")
        .join(format!("{name}.json"));
    if std::env::var_os("STOCK_HOST_UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, serde_json::to_string_pretty(&actual).unwrap() + "\n").unwrap();
        return actual;
    }
    let text = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "missing golden {} — run with STOCK_HOST_UPDATE_GOLDEN=1 and review it",
            path.display()
        )
    });
    let expected: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(actual, expected, "golden {name} differs");
    actual
}

#[test]
fn golden_portfolio_and_review_for_both_markets() {
    let fx = fixture();
    let state = fx.world.dir.0.clone();
    let kr = golden(
        "runtime_portfolio_kr",
        review::portfolio(&fx.config, &fx.names, Some("KR"), NOW_US),
        &state,
    );
    let us = golden(
        "runtime_portfolio_us",
        review::portfolio(&fx.config, &fx.names, Some("US"), NOW_US),
        &state,
    );
    let kr_review = golden(
        "runtime_review_kr",
        review::review(&fx.config, &fx.names, Some("KR"), NOW_US),
        &state,
    );
    let us_review = golden(
        "runtime_review_us",
        review::review(&fx.config, &fx.names, Some("US"), NOW_US),
        &state,
    );
    // SB-52: no `null` of the four models without its reason beside it.
    for (name, model) in [
        ("runtime_portfolio_kr", &kr),
        ("runtime_portfolio_us", &us),
        ("runtime_review_kr", &kr_review),
        ("runtime_review_us", &us_review),
    ] {
        let unreasoned = stock_host::surface_http::blank::reasonless_nulls(&model["data"]);
        assert!(
            unreasoned.is_empty(),
            "{name}: null without a reason at {unreasoned:?}"
        );
    }

    // The U5 arms: the KR candidate's three rows, summarised by the runner's
    // kernel; one pair is no rate (NO_ESTIMATE), said in the sentence. US has
    // none, said so.
    let arms = &kr_review["data"]["entry_arms"];
    assert_eq!(arms["rows"], 3);
    assert_eq!(arms["candidates"], 1);
    assert_eq!(arms["recent"][0]["immediate"]["r_net_bp"], -11_037);
    assert_eq!(arms["recent"][0]["active_rule"]["status"], "NOT_ENTERED");
    assert_eq!(
        arms["recent"][0]["name"],
        kr_review["data"]["closed_trades"][0]["name"]
    );
    let pair = &arms["totals"][0]["comparisons"][0];
    assert_eq!(pair["rate"]["status"], "NO_ESTIMATE");
    assert!(pair["text"].as_str().unwrap().contains("표본 부족"));
    assert_eq!(us_review["data"]["entry_arms"]["rows"], 0);
    assert!(us_review["data"]["entry_arms"]["blank_reason"].is_string());

    // The closed trade's outcome is the execution kernel's: 30 × (1,100 −
    // 1,000) less the 50 entry and the 60 exit fee — the account's own
    // realized P&L, reconciled lot for lot.
    let realized = (30 * (EXIT - PRICE) - FEE - EXIT_FEE).to_string();
    let trade = &kr_review["data"]["closed_trades"][0];
    assert_eq!(kr_review["data"]["closed_trades_total_count"], 1);
    assert_eq!(trade["realized_pnl"], realized);
    assert_eq!(trade["lot_id"], "lot-kr-1");
    assert_eq!(trade["fills"].as_array().unwrap().len(), 2);
    assert_eq!(trade["fills"][1]["price"], EXIT.to_string());
    let (opened, closed) = (
        trade["opened_at"].as_str().expect("the entry fill's time"),
        trade["closed_at"].as_str().expect("the exit fill's time"),
    );
    assert!(opened <= closed);
    assert!(
        trade["fills"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["at"].is_string())
    );
    assert!(
        trade["sleeve"].is_null()
            && trade["blank_reason"]
                .as_str()
                .unwrap()
                .contains("position_state"),
        "no management state was committed for the closed lot, and that is said: {trade}"
    );
    let attribution = &kr["data"]["attribution"];
    assert_eq!(attribution["ledger_realized_total"], realized);
    assert_eq!(attribution["account_realized_pnl"], realized);
    assert_eq!(attribution["reconciled"], true);

    // The sealed session carries the books it was sealed on; the open one says why it has none.
    let sessions = kr_review["data"]["sessions"]["rows"].as_array().unwrap();
    assert_eq!(sessions.len(), 2);
    let sealed = sessions.iter().find(|s| s["run_id"] == SESSION_1).unwrap();
    assert_eq!(sealed["session"], "2023-11-15");
    assert_eq!(sealed["books"]["realized_pnl"], realized);
    assert_eq!(
        sealed["books"]["book_at_cost"],
        (OPENING + 30 * (EXIT - PRICE) - FEE - EXIT_FEE).to_string()
    );
    let open = sessions.iter().find(|s| s["run_id"] == SESSION_2).unwrap();
    assert!(open["sealed_at"].is_null() && open["books"].is_null());
    assert!(open["blank_reason"].is_string());

    // P2's NAV history (generation 20): KR's two session-close points, oldest
    // first; the drawdown of the flow-adjusted book; the valuation's drawdown
    // blank because the second close was not valued, saying which and why.
    // The equity-curve gap is gone for KR only — US has no point, says so and
    // names its sealed sessions' books as what is there instead.
    let nav = &kr["data"]["nav_history"];
    let points = nav["points"].as_array().unwrap();
    assert_eq!(
        points
            .iter()
            .map(|p| p["session_date"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["2023-11-15", "2023-11-16"]
    );
    assert_eq!(points[0]["flow_basis"], "OPENING_IMMUTABLE");
    assert_eq!(points[0]["flow_adjusted"], points[0]["book_at_cost"]);
    assert!(points[1]["valuation_nav"].is_null());
    assert!(points[1]["valuation_blank_reason"].is_string());
    assert_eq!(nav["drawdown"]["basis"], "FLOW_ADJUSTED_BOOK_AT_COST");
    assert_eq!(nav["drawdown"]["max_drawdown"], "0");
    assert!(nav["drawdown"]["blank_reason"].is_null());
    let valuation = nav["valuation_drawdown"]["blank_reason"].as_str().unwrap();
    assert!(
        valuation.contains("2023-11-16") && valuation.contains("without a mark"),
        "{valuation}"
    );
    assert!(nav["blank_reason"].is_null());
    let curve_gap = |p: &Value| {
        p["data"]["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["field"] == "equity_curve")
    };
    assert!(!curve_gap(&kr), "filled by the NAV history");
    assert!(curve_gap(&us), "still open without a point");
    let us_nav = &us["data"]["nav_history"];
    assert!(us_nav["points"].as_array().unwrap().is_empty());
    assert!(
        us_nav["blank_reason"]
            .as_str()
            .unwrap()
            .contains("봉인 세션")
    );

    // The trial the runner registers for the sealed run, with its capsule.
    let trial = &kr_review["data"]["trials"]["rows"][0];
    assert_eq!(trial["run_id"], SESSION_1);
    assert_eq!(trial["capsules"].as_array().unwrap().len(), 1);

    // The held lot: one SWING position whose cost is the account's deployed.
    assert_eq!(kr["data"]["holdings"].as_array().unwrap().len(), 1);
    assert_eq!(kr["data"]["allocation"]["sleeves_match_deployed"], true);
    let shares: i64 = kr["data"]["allocation"]["components"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["share_bp"].as_i64().unwrap())
        .sum();
    assert!(shares <= 10_000 && shares > 9_990, "{shares}");

    // US: the same model at the same depth, empty as a fact, not missing.
    assert_eq!(us["data"]["account"]["currency"], "USD");
    assert_eq!(us["data"]["holdings"], json!([]));
    assert_eq!(us["data"]["sessions"]["rows"], json!([]));
    assert_eq!(us["data"]["attribution"]["reconciled"], true);
    assert_eq!(us_review["data"]["closed_trades"], json!([]));
    assert_eq!(us_review["data"]["trials"]["rows"], json!([]));

    // Every zone that still misses a producer names it. P1 misses none since
    // generation 10: its valuation is the runner's (`valuation`) and its
    // combined view is `ui.runtime_account.v1.combined`. P4 misses none since
    // 2026-10-08: each holding carries its management state (`thesis`).
    for (model, zones) in [
        (&kr, ["P2", "P3", "P5", "P6"].as_slice()),
        (&kr_review, ["R1", "R2", "R3", "R4"].as_slice()),
    ] {
        for zone in zones {
            assert!(
                model["data"]["gaps"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|g| g["zone"] == *zone),
                "{zone}"
            );
        }
    }
    // P4's holding states its management memory: the runner's record of the lot.
    let thesis = &kr["data"]["holdings"][0]["thesis"];
    assert_eq!(thesis["basis"], "MANAGE_MEMORY");
    assert_eq!(thesis["memory"]["stage"], "INITIAL_RISK", "{thesis}");
    assert_eq!(thesis["memory"]["entry_structure_lo"], "960", "{thesis}");
    assert_eq!(kr["data"]["risk_budget"]["positions"], 1);
}

/// §16 `ui.runtime_measure.v1` over the same world: the goldens the desk's measurement page reads,
/// and SB-52 — every blank carries a closed-code reason, the model's own code kept as `cause`
/// (lead 6e 2026-10-14).
#[test]
fn golden_measure_for_both_markets() {
    use stock_host::surface_http::runtime::measure;
    let fx = fixture();
    let state = fx.world.dir.0.clone();
    // The repository root carries no analysis lake: the capture block says the producer has not
    // written a session (its aggregation is the measure.rs unit tests').
    let root = fx._repo.root();
    let kr = golden(
        "runtime_measure_kr",
        measure::measure_for(&fx.config, &fx.names, root, Some("KR"), None, NOW_US),
        &state,
    );
    let us = golden(
        "runtime_measure_us",
        measure::measure_for(&fx.config, &fx.names, root, Some("US"), None, NOW_US),
        &state,
    );
    for (name, model) in [("runtime_measure_kr", &kr), ("runtime_measure_us", &us)] {
        let unreasoned = stock_host::surface_http::blank::reasonless_nulls(&model["data"]);
        assert!(
            unreasoned.is_empty(),
            "{name}: null without a reason (or a code outside the closed five) at {unreasoned:?}"
        );
        assert_eq!(model["data"]["rule"], measure::MEASURE_RULE, "{name}");
        assert_eq!(model["data"]["recalibration"]["status"], "LOCKED", "{name}");
        let capture = &model["data"]["capture"]["blank_reason"];
        assert_eq!(
            (&capture["code"], &capture["cause"]),
            (&json!("NOT_READY"), &json!("CAPTURE_NOT_PRODUCED")),
            "{name}"
        );
    }
    // The US book has no session-close point: the weekly block says so, never a 0 % week.
    let weekly = &us["data"]["weekly"];
    assert_eq!(weekly["rows"], json!([]));
    assert_eq!(weekly["blank_reason"]["cause"], "NO_NAV_POINT");
}

#[test]
fn an_unconfigured_or_unknown_market_is_said_not_emptied() {
    let names = NameIndex::default();
    let empty = RuntimeConfig::default();
    let (data, _) = review::portfolio(&empty, &names, Some("KR"), NOW_US).unwrap();
    assert!(data["account"].is_null());
    assert!(data["holdings"].is_null() && data["sessions"].is_null());
    assert!(data["blank_reason"].is_string());
    let (data, _) = review::review(&empty, &names, Some("US"), NOW_US).unwrap();
    assert!(data["closed_trades"].is_null() && data["sessions"].is_null());
    assert!(data["blank_reason"].is_string());
    assert!(matches!(
        review::review(&empty, &names, Some("JP"), NOW_US),
        Err(runtime::Refused::Invalid(..))
    ));
    assert!(matches!(
        review::portfolio(&empty, &names, None, NOW_US),
        Err(runtime::Refused::Invalid(..))
    ));
}

/// A lot event that no longer replays is a defect and stops the
/// reconciliation from claiming anything — it never reads as a zero.
#[test]
fn a_ledger_that_does_not_replay_is_a_defect_not_a_zero() {
    let fx = fixture();
    // Corrupt one lot event in place (a test-only writer on a scratch copy).
    let copy = std::env::temp_dir().join(format!(
        "stock-host-review-corrupt-{}-{}",
        std::process::id(),
        NOW_US
    ));
    std::fs::create_dir_all(&copy).unwrap();
    for name in ["runtime.sqlite", "execution.sqlite"] {
        let conn = rusqlite::Connection::open(fx.world.dir.0.join(name)).unwrap();
        conn.execute("VACUUM INTO ?1", [copy.join(name).display().to_string()])
            .unwrap();
    }
    let conn = rusqlite::Connection::open(copy.join("runtime.sqlite")).unwrap();
    conn.execute(
        "UPDATE execution_lot_events SET allocator_json = '{}' WHERE fill_id = 'fill-out-1'",
        [],
    )
    .unwrap();
    drop(conn);
    let config = RuntimeConfig {
        state_dirs: vec![copy.clone()],
        shadow_configs: fx.config.shadow_configs.clone(),
    };
    let (data, _) = review::portfolio(&config, &fx.names, Some("KR"), NOW_US).unwrap();
    let attribution = &data["attribution"];
    assert!(attribution["reconciled"].is_null(), "{attribution}");
    assert!(attribution["reconciled_blank_reason"].is_string());
    assert!(
        data["row_defects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["table"] == "execution_lot_events"),
        "{}",
        data["row_defects"]
    );
    let _ = std::fs::remove_dir_all(&copy);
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
async fn the_server_serves_portfolio_and_review_as_runtime_source() {
    let fx = fixture();
    let repo = legacy_repo::LegacyRepo::full("review-http");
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
        for (path, schema) in [
            ("portfolio", "ui.runtime_portfolio.v1"),
            ("review", "ui.runtime_review.v1"),
        ] {
            let (status, body) =
                get(addr, &format!("/api/v1/runtime/{path}?market={market}")).await;
            assert_eq!(status, 200, "{path} {market}: {body}");
            assert_eq!(body["schema"], schema);
            assert_eq!(body["source"]["kind"], "RUNTIME");
            assert_eq!(body["data"]["market"], market);
        }
    }
    let (status, _) = get(addr, "/api/v1/runtime/review?market=JP").await;
    assert_eq!(status, 422);
    // `account=`: the named account, unknown 404, blank 422 (the account models' rule).
    for path in ["portfolio", "review"] {
        let (status, body) = get(
            addr,
            &format!("/api/v1/runtime/{path}?market=KR&account={ACCOUNT_KR}"),
        )
        .await;
        assert_eq!(status, 200, "{path}: {body}");
        let named = if path == "portfolio" {
            &body["data"]["account"]["account_id"]
        } else {
            &body["data"]["account_id"]
        };
        assert_eq!(named, ACCOUNT_KR, "{path}: {body}");
        let (status, body) = get(
            addr,
            &format!("/api/v1/runtime/{path}?market=KR&account=KR-NOBODY"),
        )
        .await;
        assert_eq!(status, 404, "{path}: {body}");
        let (status, body) = get(addr, &format!("/api/v1/runtime/{path}?market=KR&account=")).await;
        assert_eq!(status, 422, "{path}: {body}");
    }
    running.stop().await.unwrap();
}

/// The default account of the portfolio and review tabs is the market's
/// declared paper (모의투자) account (정민님 2026-10-21 — no Shadow account; the
/// account models' rule, `RuntimeRead::select_account`), `account=` names
/// another, and a market with several accounts but no paper declaration says
/// so instead of guessing.
#[test]
fn the_declared_paper_account_is_the_default_and_account_names_another() {
    let mut fx = fixture();
    let declared = fx.world.dir.0.join("paper_shadow_config.json");
    std::fs::write(
        &declared,
        serde_json::to_vec_pretty(&json!({
            "schema": "shadow_config.v1",
            "instruments": [],
            "paper": [{"account_id": "KR-PAPER-1", "market": "KR"}],
        }))
        .unwrap(),
    )
    .unwrap();
    fx.config.shadow_configs.push(declared);
    let now = fx.world.tick();
    let paper_kr =
        stock_execution::AccountKey::new("KR-PAPER-1", stock_domain::market::MarketId::Kr).unwrap();
    let paper_us =
        stock_execution::AccountKey::new("US-PAPER-1", stock_domain::market::MarketId::Us).unwrap();
    fx.world
        .runtime()
        .initialize_execution_account(&paper_kr, Money::new(100_000_000, 0).unwrap(), now)
        .unwrap();
    fx.world
        .runtime()
        .initialize_execution_account(&paper_us, Money::new(1_500_000, 2).unwrap(), now)
        .unwrap();

    // KR: the declared paper account is the default; `account=` names the other.
    let (data, _) = review::portfolio(&fx.config, &fx.names, Some("KR"), NOW_US).unwrap();
    assert_eq!(data["account"]["account_id"], "KR-PAPER-1", "{data}");
    let (data, _) = review::review(&fx.config, &fx.names, Some("KR"), NOW_US).unwrap();
    assert_eq!(data["account_id"], "KR-PAPER-1", "{data}");
    let (data, _) =
        review::portfolio_for(&fx.config, &fx.names, Some("KR"), Some(ACCOUNT_KR), NOW_US)
            .unwrap();
    assert_eq!(data["account"]["account_id"], ACCOUNT_KR, "{data}");
    // `account=` as the account models take it: unknown is nothing by that
    // id (404), blank is out of contract (422).
    for read in [review::review_for, review::portfolio_for] {
        match read(&fx.config, &fx.names, Some("KR"), Some("KR-NOBODY"), NOW_US) {
            Err(runtime::Refused::NotFound(reason)) => {
                assert!(reason.contains("KR-NOBODY"), "{reason}");
            }
            other => panic!("unknown account: {other:?}"),
        }
        assert!(matches!(
            read(&fx.config, &fx.names, Some("KR"), Some(""), NOW_US),
            Err(runtime::Refused::Invalid("INVALID_ACCOUNT", _))
        ));
    }

    // US: two accounts and no paper declaration — no default, and the reason
    // says how to name one.
    let (data, _) = review::portfolio(&fx.config, &fx.names, Some("US"), NOW_US).unwrap();
    assert!(data["account"].is_null(), "{data}");
    assert!(
        data["blank_reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("account=")),
        "{data}"
    );
    let (data, _) =
        review::portfolio_for(&fx.config, &fx.names, Some("US"), Some(ACCOUNT_US), NOW_US).unwrap();
    assert_eq!(data["account"]["account_id"], ACCOUNT_US, "{data}");
}
