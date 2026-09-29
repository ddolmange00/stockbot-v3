//! `plan/UI.md` §19 — the 종목분석 read models, KR (005930) and US (NVDA) at
//! one depth.
//!
//! The fixture is what the producers write: the two stored analyses in
//! `tests/fixtures/analysis/sources/company_analysis/` (real producer files,
//! trimmed by `gen_sources.py` and checked by the producer's own contract),
//! daily bars committed by the platform's lake writer
//! (`stock_stream::pipeline::LakeWriter`), and a runner state directory the
//! production writers filled (`support/world.rs` — the runtime's own
//! `commit_tick` with candidates from the kernel's `CandidateRegistry`).
//!
//! Goldens live in `tests/fixtures/analysis/golden/` (the desk's vitest and its
//! FIXTURE mode read them); `STOCK_HOST_UPDATE_GOLDEN=1` rewrites them — review
//! the diff by eye.

#[path = "support/world.rs"]
mod world;

#[path = "support/legacy_repo.rs"]
mod legacy_repo;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::NaiveDate;
use serde_json::{Value, json};
use stock_domain::candidate::{CandidateId, CandidateState, CandidateTerminalReason};
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Money, Price};
use stock_domain::quality::Quality;
use stock_domain::scenario::{
    Horizon, Invalidation, InvalidationKind, ScenarioCoordinates, ScenarioEnvelope,
};
use stock_domain::time::Pit4;
use stock_execution::LotId;
use stock_host::execution::{CandidateCommit, CrashPoint, PositionCommit, TickCommit};
use stock_host::legacy_import::Importer;
use stock_host::surface_http::analysis::overview::{self, Section};
use stock_host::surface_http::analysis::{self, Instrument, bot, chart, quick};
use stock_host::surface_http::briefing::NameIndex;
use stock_host::surface_http::hub::Hub;
use stock_host::surface_http::materializer::{Materializer, ProcessFacts};
use stock_host::surface_http::runtime::{Answer, RuntimeConfig};
use stock_host::surface_http::{ServeConfig, parse_bind, start};
use stock_position::{
    PlannedLadder, PositionOpen, PositionState, Reservation, ReservationClass, Sleeve,
};
use stock_runtime::no_trade::{Counterfactual, NoTradeReason, NoTradeRecord, NoTradeRecordDraft};
use stock_runtime::trial::PackagePin;
use stock_strategy::ir::RawIdentity;
use stock_strategy::lifecycle::{CandidateRegistry, DiscoverySignal};
use stock_stream::pipeline::{BarRow, CommitUnit, LakeWriter};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use world::*;

const HOUR: i64 = 3_600_000_000_000;
const DAY: i64 = 24 * HOUR;
const NS: i64 = 1_000_000_000;
/// The request instant of the runner-source reads (the display facts are
/// judged for age against it): just after the world's own instants.
const ANALYSIS_NOW_US: i64 = BASE_NS / 1_000 + 1_000_000;

// ── the stored analyses ─────────────────────────────────────────────────────

fn sources() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/analysis/sources")
}

/// Stores a score document as the `analysis_scores` job does (`stock_analysis::scores::put`).
fn store_scores(root: &Path, market: &str, text: String) {
    let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    let row = stock_analysis::scores::score_row(text, market, "producer:fixture".into(), BASE_NS)
        .unwrap();
    stock_analysis::scores::put(&lake, market, vec![row], BASE_NS).unwrap();
}

/// Stores `text` as a producer does (`stockcore.analysis_deep_put` → `stock_analysis::deep::put`).
fn store_analysis(root: &Path, market: &str, text: String) {
    let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    let report = stock_analysis::deep::put(&lake, market, vec![text], "fixture", BASE_NS).unwrap();
    assert!(report.refused.is_empty(), "{:?}", report.refused);
}

fn install_analyses(root: &Path) {
    for (market, name) in [("KR", "KR_005930.json"), ("US", "US_NVDA.json")] {
        let text = std::fs::read_to_string(sources().join("company_analysis").join(name)).unwrap();
        store_analysis(root, market, text);
    }
    // The reference-data producers' score documents (plan/UI.md §23), written by
    // the producers themselves (`tests/fixtures/refdata/gen_refdata.py`), stored as the
    // `analysis_scores` job stores them (the analysis lake, `analysis_scores.v1`).
    for (market, name) in [("KR", "KR_005930.json"), ("US", "US_NVDA.json")] {
        store_scores(
            root,
            market,
            std::fs::read_to_string(sources().join("company_analysis_scores").join(name)).unwrap(),
        );
    }
    let flow = root.join("data/observe/investor_flow/KR");
    std::fs::create_dir_all(&flow).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/refdata/sources/investor_flow_KR_005930.json"),
        flow.join("005930.json"),
    )
    .unwrap();
}

// ── the lake ────────────────────────────────────────────────────────────────

/// `day` at `hour:minute` in a zone `offset_h` hours east of UTC.
fn local(day: &str, hour: u32, minute: u32, offset_h: i64) -> i64 {
    NaiveDate::parse_from_str(day, "%Y-%m-%d")
        .unwrap()
        .and_hms_opt(hour, minute, 0)
        .unwrap()
        .and_utc()
        .timestamp_nanos_opt()
        .unwrap()
        - offset_h * HOUR
}

/// The KRX daily row: labelled at 09:00 KST, received at 16:05.
fn kr_row(instrument: &str, day: &str, close: i64, volume: i64) -> BarRow {
    let received = local(day, 16, 5, 9);
    BarRow {
        instrument_id: instrument.to_string(),
        market: "KR".to_string(),
        ts_ns: local(day, 9, 0, 9),
        open: close - 500,
        high: close + 1_000,
        low: close - 1_500,
        close,
        price_scale: 0,
        volume,
        turnover: Some(close * volume),
        pit_available_at_ns: received,
        quality: "HEALTHY".to_string(),
        source_id: "krx_openapi".to_string(),
        revision: 0,
        ingested_at_ns: Some(received + NS),
    }
}

/// The US daily row: labelled at 09:30 EDT (UTC−4), received at 16:30.
fn us_row(instrument: &str, day: &str, close: i64, volume: i64, revision: u32) -> BarRow {
    let received = local(day, 16, 30, -4) + i64::from(revision) * HOUR;
    BarRow {
        instrument_id: instrument.to_string(),
        market: "US".to_string(),
        ts_ns: local(day, 9, 30, -4),
        open: close - 150,
        high: close + 250,
        low: close - 300,
        close,
        price_scale: 2,
        volume,
        turnover: None,
        pit_available_at_ns: received,
        quality: "HEALTHY".to_string(),
        source_id: "us_daily".to_string(),
        revision,
        ingested_at_ns: Some(received + NS),
    }
}

fn commit(lake: &Path, partition: &str, mut rows: Vec<BarRow>) {
    rows.sort_by_key(BarRow::key);
    LakeWriter::new(lake, "fixture-analysis")
        .commit(&CommitUnit {
            partition: partition.to_string(),
            rows,
            source_revisions: vec!["id-scheme:raw".to_string()],
        })
        .unwrap();
}

/// Two KR months and two US months; NVDA's 2026-09-01 has a correction
/// (revision 1) that must win.
fn install_lake(root: &Path) {
    let lake = root.join("data/lake/canonical");
    std::fs::create_dir_all(&lake).unwrap();
    commit(
        &lake,
        "market=KR/tf=D1/period=2026-08",
        vec![
            kr_row("005930", "2026-08-27", 270_000, 1_000),
            kr_row("005930", "2026-08-28", 272_500, 1_200),
            kr_row("000660", "2026-08-28", 610_000, 800),
            kr_row("035720", "2026-08-28", 48_000, 500),
        ],
    );
    commit(
        &lake,
        "market=KR/tf=D1/period=2026-09",
        vec![
            kr_row("005930", "2026-09-01", 275_000, 1_500),
            kr_row("005930", "2026-09-02", 276_500, 1_100),
            kr_row("000660", "2026-09-01", 615_000, 900),
        ],
    );
    commit(
        &lake,
        "market=US/tf=D1/period=2026-08",
        vec![us_row("NVDA", "2026-08-31", 22_725, 150_000, 0)],
    );
    commit(
        &lake,
        "market=US/tf=D1/period=2026-09",
        vec![
            us_row("NVDA", "2026-09-01", 22_900, 160_000, 0),
            us_row("NVDA", "2026-09-01", 22_921, 160_500, 1),
            us_row("NVDA", "2026-09-02", 22_850, 140_000, 0),
        ],
    );
}

// ── the runner ──────────────────────────────────────────────────────────────

fn pit(at_ns: i64) -> Pit4 {
    Pit4::new(at_ns, at_ns, at_ns, at_ns).unwrap()
}

fn discover(
    registry: &mut CandidateRegistry,
    instrument: &str,
    scope: &str,
    at_ns: i64,
) -> CandidateId {
    let signal = DiscoverySignal::new(
        InstrumentId::new(instrument).unwrap(),
        scope,
        Horizon::Days,
        pit(at_ns),
    )
    .unwrap();
    registry
        .discover(
            &signal,
            &RawIdentity {
                strategy_id: "S04".into(),
                version: "1.0.0".into(),
            },
            DiscoveryAxis::Structural,
        )
        .unwrap()
        .candidate_id
}

fn scenario(
    id: &CandidateId,
    tag: &str,
    entry: i64,
    stop: i64,
    target: i64,
    scale: u8,
    expiry_ns: i64,
) -> ScenarioEnvelope {
    ScenarioEnvelope::new(
        format!("scn-{tag}"),
        1,
        id.clone(),
        Horizon::Days,
        "20일 고점 돌파 뒤 눌림 확인".into(),
        vec!["BREAKOUT_RETEST".into()],
        ScenarioCoordinates::new(
            Price::new(entry, scale).unwrap(),
            Some(Price::new(stop, scale).unwrap()),
            Some(Price::new(target, scale).unwrap()),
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

fn refusal(id: &CandidateId, instrument: &str, at_ns: i64, reason: NoTradeReason) -> NoTradeRecord {
    NoTradeRecord::new(NoTradeRecordDraft {
        candidate_id: id.clone(),
        instrument_id: InstrumentId::new(instrument).unwrap(),
        decided_at: pit(at_ns),
        counterfactual: Counterfactual::Policy,
        reasons: vec![reason],
        evidence_refs: vec![format!("read_set:{at_ns}")],
        data_quality: if reason == NoTradeReason::DataNotReady {
            Quality::Stale
        } else {
            Quality::Healthy
        },
        strategy_package: PackagePin::new("S04", "b".repeat(64), "1.0.0").unwrap(),
        missing_condition: Some("can_trigger".into()),
        capital_denial: None,
        competing_opportunity: None,
        order_ref: None,
    })
    .unwrap()
}

fn position_state(instrument: &str, qty_raw: i64, avg: i64, stop: i64) -> PositionState {
    PositionState::open(PositionOpen {
        pin: pin("S04"),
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

/// The deployment names 005930, 000660 and NVDA by their raw tickers (the
/// deployment generator's id scheme) — 035720 is outside the universe.
fn shadow_config(dir: &Path) -> PathBuf {
    let instrument = |id: &str, market: &str| json!({"instrument_id": id, "venue_symbol": {"market": market, "symbol": id, "valid_from_ns": 0, "valid_to_ns": null}});
    let document = json!({
        "schema": "shadow_config.v1",
        "instruments": [instrument("005930", "KR"), instrument("000660", "KR"), instrument("NVDA", "US")],
    });
    let path = dir.join("shadow_config.json");
    std::fs::write(&path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
    path
}

/// 005930: two scenarios (A soonest expiry, B), one observing, one closed, a
/// refusal and an open position. NVDA: one scenario, one closed, a refusal.
fn fill_runner(world: &mut World) {
    world.initialize(&kr());
    let now = world.tick();
    world
        .runtime()
        .initialize_execution_account(&us(), Money::new(1_500_000, 2).unwrap(), now)
        .unwrap();
    let t0 = BASE_NS - 8 * HOUR;
    let expiry = BASE_NS + 3 * DAY;
    let mut registry = CandidateRegistry::new();
    let observing = |registry: &mut CandidateRegistry, instrument: &str, scope: &str, at: i64| {
        let id = discover(registry, instrument, scope, at);
        registry
            .advance(&id, CandidateState::Observing, at + HOUR)
            .unwrap();
        id
    };
    // KR: B expires after A, so the cards read A = kr_a, B = kr_b.
    let kr_b = observing(&mut registry, "005930", "base-2", t0);
    registry
        .attach_scenario(
            &kr_b,
            scenario(&kr_b, "kr-b", 280_000, 268_000, 300_000, 0, expiry + DAY),
            t0 + 2 * HOUR,
        )
        .unwrap();
    let kr_a = observing(&mut registry, "005930", "base-1", t0 + 10);
    registry
        .attach_scenario(
            &kr_a,
            scenario(&kr_a, "kr-a", 277_000, 269_500, 292_000, 0, expiry),
            t0 + 2 * HOUR + 10,
        )
        .unwrap();
    let _kr_watch = observing(&mut registry, "005930", "base-3", t0 + 20);
    let kr_closed = discover(&mut registry, "005930", "base-4", t0 + 30);
    registry
        .close(
            &kr_closed,
            CandidateTerminalReason::HorizonExpired,
            t0 + 3 * HOUR,
        )
        .unwrap();
    let _other = discover(&mut registry, "000660", "base-1", t0 + 40);
    let us_a = observing(&mut registry, "NVDA", "base-1", t0 + 50);
    registry
        .attach_scenario(
            &us_a,
            scenario(&us_a, "us-a", 23_100, 22_400, 24_800, 2, expiry + HOUR),
            t0 + 2 * HOUR + 50,
        )
        .unwrap();
    let us_closed = discover(&mut registry, "NVDA", "base-2", t0 + 60);
    registry
        .close(
            &us_closed,
            CandidateTerminalReason::StructureLost,
            t0 + 4 * HOUR,
        )
        .unwrap();
    let candidates: Vec<CandidateCommit> = registry
        .records()
        .into_iter()
        .map(|record| CandidateCommit {
            record,
            expected_row_version: None,
        })
        .collect();
    let decided = t0 + 5 * HOUR;
    let issued = world.runtime().runner_state().unwrap().issued_seq;
    let tick = TickCommit {
        tick_seq: 0,
        issued_seq: issued,
        journal: vec![json!({"tick": 1, "source": "fixture"})],
        candidates,
        families: Vec::new(),
        no_trades: vec![
            refusal(&kr_a, "005930", decided, NoTradeReason::EntryNotTriggered),
            refusal(&us_a, "NVDA", decided + 40, NoTradeReason::DataNotReady),
        ],
        allocations: Vec::new(),
        runs: Vec::new(),
        links: Vec::new(),
        positions: vec![PositionCommit {
            position_id: format!("{ACCOUNT_KR}:lot-kr-1"),
            account_id: ACCOUNT_KR.into(),
            lot_id: LotId::new("lot-kr-1").unwrap(),
            state: position_state("005930", 30, 271_000, 262_000),
            sidecar: json!({"stage": 0, "sessions_seen": 1}),
            applied_cursor: 0,
            expected_row_version: None,
        }],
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
}

// ── the fixture ─────────────────────────────────────────────────────────────

struct Fixture {
    world: World,
    repo: legacy_repo::LegacyRepo,
    config: RuntimeConfig,
    names: NameIndex,
}

fn fixture(tag: &str) -> Fixture {
    let mut world = World::new();
    fill_runner(&mut world);
    let repo = legacy_repo::LegacyRepo::full(tag);
    install_analyses(repo.root());
    install_lake(repo.root());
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
        repo,
        config,
        names,
    }
}

fn kr_samsung() -> Instrument {
    analysis::instrument(Some("KR"), Some("005930")).unwrap()
}

fn us_nvda() -> Instrument {
    analysis::instrument(Some("US"), Some("NVDA")).unwrap()
}

// ── goldens ─────────────────────────────────────────────────────────────────

/// Temp paths become `<repo>` / `<state>`: a golden pins shape and facts.
fn normalized(value: &Value, fx: &Fixture) -> Value {
    let mut raw = serde_json::to_string(value).unwrap();
    for (path, token) in [
        (fx.world.dir.0.clone(), "<state>"),
        (fx.repo.root().to_path_buf(), "<repo>"),
    ] {
        let text = path.display().to_string();
        raw = raw
            .replace(&text.replace('\\', "\\\\"), token)
            .replace(&text, token);
        // One golden on every platform: a separator after the token is `/`.
        raw = raw.replace(&format!("{token}\\\\"), &format!("{token}/"));
    }
    serde_json::from_str(&raw).unwrap()
}

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/analysis/golden")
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

fn answer_golden(name: &str, answer: Answer, fx: &Fixture) -> Value {
    let (data, files) = answer.unwrap();
    let files: Vec<Value> = files
        .iter()
        .map(|f| json!({"name": f.name, "path": f.path, "status": f.status.code(), "blank_reason": f.blank_reason}))
        .collect();
    let out = normalized(&json!({"data": data, "files": files}), fx);
    golden(name, &out);
    out
}

/// No response carries a rule sentence or a template (plan/UI.md §15).
fn assert_no_template(value: &Value) {
    match value {
        Value::Object(map) => {
            for key in [
                "summary_line",
                "analysis_lenses",
                "filing_items",
                "why_it_matters",
            ] {
                assert!(!map.contains_key(key), "{key} carried: {value}");
            }
            map.values().for_each(assert_no_template);
        }
        Value::Array(items) => items.iter().for_each(assert_no_template),
        _ => {}
    }
}

const SECTIONS: [(Section, &str); 7] = [
    (Section::Overview, "overview"),
    (Section::Financials, "financials"),
    (Section::News, "news"),
    (Section::Flow, "flow"),
    (Section::Consensus, "consensus"),
    (Section::Relations, "relations"),
    (Section::Evidence, "evidence"),
];

#[test]
fn golden_instrument_models_for_both_markets() {
    let fx = fixture("analysis-golden");
    let root = fx.repo.root();
    for (inst, tag) in [(kr_samsung(), "kr"), (us_nvda(), "us")] {
        for (section, name) in SECTIONS {
            let out = answer_golden(
                &format!("instrument_{name}_{tag}"),
                overview::read(root, &fx.names, &inst, section),
                &fx,
            );
            assert_no_template(&out);
            assert_eq!(out["files"][0]["status"], "OK", "{tag} {name}");
            assert!(out["data"]["analysis"]["analysis_id"].is_string());
        }
    }

    // The two legacy blocks are carried from the stored scores file of this
    // very analysis (plan/UI.md §23) — never computed here — and the KR
    // investor-flow file fills "외국인·기관" with its own date.
    let (kr_overview, kr_files) =
        overview::read(root, &fx.names, &kr_samsung(), Section::Overview).unwrap();
    let gaps: Vec<&str> = kr_overview["body"]["gaps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["field"].as_str().unwrap())
        .collect();
    assert!(!gaps.contains(&"horizon_decision_scores") && !gaps.contains(&"investment_sleeves"));
    assert!(!gaps.contains(&"investor_today"), "{gaps:?}");
    let horizon = &kr_overview["body"]["horizon_scores"];
    assert_eq!(
        horizon["aggregation_rule"],
        "NO_CROSS_HORIZON_OVERALL_SCORE"
    );
    assert!(horizon["scores"]["LONG_TERM"]["status"].is_string());
    assert!(kr_overview["body"]["sleeves"][0]["counter_evidence"].is_array());
    let latest = &kr_overview["body"]["investor_latest"];
    assert_eq!(
        latest["date"], "2026-09-02",
        "the unsettled 09-03 row never reached the file"
    );
    assert_eq!(latest["value_unit"], "KIS_TR_PBMN");
    assert!(kr_files.iter().any(|f| f.name == "investor_flow"));
    // Scores of another analysis are not shown: the gap names both ids.
    let original =
        std::fs::read_to_string(sources().join("company_analysis_scores/KR_005930.json")).unwrap();
    let mut doc: Value = serde_json::from_str(&original).unwrap();
    doc["analysis"]["analysis_id"] = json!("analysis_other");
    store_scores(root, "KR", doc.to_string());
    let (stale, _) = overview::read(root, &fx.names, &kr_samsung(), Section::Overview).unwrap();
    assert!(stale["body"]["horizon_scores"].is_null());
    let reason = stale["body"]["gaps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["field"] == "horizon_decision_scores")
        .unwrap()["reason"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(reason.contains("analysis_other"), "{reason}");
    store_scores(root, "KR", original);
    // The US has no investor-type flow source: said, not zero.
    let (us_overview, _) = overview::read(root, &fx.names, &us_nvda(), Section::Overview).unwrap();
    assert!(us_overview["body"]["investor_latest"].is_null());
    assert!(
        us_overview["body"]["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["field"] == "investor_today"
                && g["reason"].as_str().unwrap().contains("공개 원천 없음"))
    );
    // A DART row has a receipt day, not an instant.
    let first = &kr_overview["body"]["latest_disclosures"][0];
    assert_eq!(first["at"], Value::Null, "{first}");
    assert!(first["filed_date"].is_string());
    // KR has no technicals: the block says why rather than showing zeros.
    assert_eq!(kr_overview["body"]["technicals"]["value"], Value::Null);
    assert!(kr_overview["body"]["technicals"]["blank_reason"].is_string());
    // US: a SEC filing keeps its acceptance instant.
    let (us_news, _) = overview::read(root, &fx.names, &us_nvda(), Section::News).unwrap();
    let sec = &us_news["body"]["disclosures"]["items"][0];
    assert!(sec["at"].as_str().unwrap().ends_with('Z'), "{sec}");

    // Charts: completed daily bars, oldest first, the correction wins.
    let reads = analysis::InstrumentReads::new(root);
    warm(&reads, root);
    let kr_chart = answer_golden(
        "instrument_chart_kr",
        chart::read_tf(&reads, &kr_samsung(), chart::Tf::D1, 731, false),
        &fx,
    );
    assert_eq!(kr_chart["data"]["bar_count"], 4);
    assert_eq!(kr_chart["data"]["rows"][0][0], "2026-08-27");
    assert_eq!(kr_chart["data"]["last_trade_date"], "2026-09-02");
    let us_chart = answer_golden(
        "instrument_chart_us",
        chart::read_tf(&reads, &us_nvda(), chart::Tf::D1, 731, false),
        &fx,
    );
    assert_eq!(
        us_chart["data"]["rows"][1],
        json!([
            "2026-09-01",
            "227.71",
            "231.71",
            "226.21",
            "229.21",
            160500,
            null,
            "HEALTHY"
        ])
    );
    assert_eq!(
        reads.index().len(),
        4,
        "two months per market, each decoded once"
    );

    // The runner's view: A/B in expiry order, the observing one open without a card.
    let kr_bot = answer_golden(
        "runtime_instrument_kr",
        bot::read(&fx.config, &fx.names, &kr_samsung(), ANALYSIS_NOW_US),
        &fx,
    );
    let data = &kr_bot["data"];
    assert_eq!(
        data["runtime_source"]["status"], "READY",
        "{}",
        data["runtime_source"]
    );
    assert_eq!(data["tracked"], true);
    assert_eq!(data["scenario_cards"][0]["slot"], "A");
    assert_eq!(
        data["scenario_cards"][0]["candidate"]["scenario"]["entry"],
        "277000"
    );
    assert_eq!(
        data["scenario_cards"][1]["candidate"]["scenario"]["entry"],
        "280000"
    );
    assert_eq!(data["scenario_cards"].as_array().unwrap().len(), 2);
    assert_eq!(data["open"].as_array().unwrap().len(), 3);
    assert_eq!(data["closed_total_count"], 1);
    assert_eq!(data["positions"][0]["qty"], "30");
    assert_eq!(data["no_trades"].as_array().unwrap().len(), 1);
    let us_bot = answer_golden(
        "runtime_instrument_us",
        bot::read(&fx.config, &fx.names, &us_nvda(), ANALYSIS_NOW_US),
        &fx,
    );
    assert_eq!(
        us_bot["data"]["scenario_cards"][0]["candidate"]["scenario"]["entry"],
        "231.00"
    );
    assert_eq!(us_bot["data"]["positions"], json!([]));

    // Outside the runner's universe: said, not shown as an empty verdict.
    let outside = analysis::instrument(Some("KR"), Some("035720")).unwrap();
    let untracked = answer_golden(
        "runtime_instrument_untracked",
        bot::read(&fx.config, &fx.names, &outside, ANALYSIS_NOW_US),
        &fx,
    );
    assert_eq!(untracked["data"]["tracked"], false);
    assert!(
        untracked["data"]["scenario_blank_reason"]
            .as_str()
            .unwrap()
            .contains("유니버스 밖")
    );

    // P-01: one request, the same facts.
    let hub = Arc::new(Hub::default());
    let mut materializer = Materializer::new(
        root,
        hub,
        ProcessFacts {
            bind: "127.0.0.1:0".into(),
            started_at_us: 0,
            poll: Duration::from_millis(1000),
            assets: root.join("dist"),
            runtime: fx.config.clone(),
        },
    );
    materializer.prime();
    let store = materializer.store();
    warm(store.instrument(), root);
    for (inst, tag) in [(kr_samsung(), "kr"), (us_nvda(), "us")] {
        let out = answer_golden(
            &format!("symbol_quick_{tag}"),
            quick::read(&store, &inst, ANALYSIS_NOW_US),
            &fx,
        );
        assert_no_template(&out);
        let body = serde_json::to_vec(&out["data"]).unwrap();
        assert!(body.len() < 20 * 1024, "{tag} P-01 {} bytes", body.len());
    }
}

/// Hostile inputs: an absent analysis, one of another instrument, a lake
/// month whose file does not verify, no runner configured.
#[test]
fn missing_foreign_or_corrupt_sources_say_why() {
    let fx = fixture("analysis-hostile");
    let root = fx.repo.root();
    let absent = analysis::instrument(Some("KR"), Some("000660")).unwrap();
    let (data, files) = overview::read(root, &fx.names, &absent, Section::Overview).unwrap();
    assert_eq!(data["analysis"], Value::Null);
    assert!(data["blank_reason"].is_string());
    assert_eq!(files[0].status.code(), "MISSING");

    // A document that is not `company_analysis.v1` of its market is refused by the store and
    // never shown.
    let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    let mut foreign: Value = serde_json::from_str(
        &std::fs::read_to_string(sources().join("company_analysis/KR_005930.json")).unwrap(),
    )
    .unwrap();
    foreign["identity"]["symbol"] = json!("000660");
    foreign["schema_version"] = json!("company_analysis.v0");
    let report =
        stock_analysis::deep::put(&lake, "KR", vec![foreign.to_string()], "fixture", BASE_NS)
            .unwrap();
    assert_eq!((report.added, report.refused.len()), (0, 1));
    let (data, files) = overview::read(root, &fx.names, &absent, Section::Overview).unwrap();
    assert_eq!(data["analysis"], Value::Null);
    assert_eq!(files[0].status.code(), "MISSING");

    // A month whose parquet does not verify: its bars are missing and said so.
    let september = root.join("data/lake/canonical/bars/market=KR/tf=D1/period=2026-09");
    let generation = std::fs::read_to_string(september.join("CURRENT")).unwrap();
    let part = std::fs::read_dir(september.join(format!("gen-{}", generation.trim())))
        .unwrap()
        .find_map(|e| {
            let e = e.unwrap();
            e.file_name()
                .to_string_lossy()
                .ends_with(".parquet")
                .then(|| e.path())
        })
        .unwrap();
    let mut bytes = std::fs::read(&part).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0xFF;
    std::fs::write(&part, bytes).unwrap();
    let reads = analysis::InstrumentReads::new(root);
    warm(&reads, root);
    let (data, files) = chart::read(&reads, &kr_samsung(), 731).unwrap();
    assert_eq!(files[0].status.code(), "UNREADABLE");
    assert_eq!(data["bar_count"], 2, "August stays: {data}");
    assert!(!data["unread"].as_array().unwrap().is_empty());

    // No lake for the market at all.
    std::fs::remove_dir_all(root.join("data/lake/canonical/bars/market=US")).unwrap();
    let (data, files) = chart::read(&reads, &us_nvda(), 731).unwrap();
    assert_eq!(data["rows"], Value::Null);
    assert_eq!(files[0].status.code(), "MISSING");

    // No runner named: NOT_CONFIGURED, no empty verdict.
    let (data, _) = bot::read(
        &RuntimeConfig::default(),
        &fx.names,
        &kr_samsung(),
        ANALYSIS_NOW_US,
    )
    .unwrap();
    assert_eq!(data["runtime_source"]["status"], "NOT_CONFIGURED");
    assert_eq!(data["tracked"], Value::Null);
    assert!(data["scenario_blank_reason"].is_string());
}

// ── the month index ─────────────────────────────────────────────────────────

/// Warms both markets' month index to completion (a background warmer a
/// read started may hold a month for a moment — wait for it).
/// The intraday cache keeps a partition thinned to the instruments asked for
/// (2026-09-29): another instrument of the same partition is read from the
/// partition again — never answered "no rows" from the first one's cut — and
/// the first is still answered after it.
#[test]
fn the_intraday_cache_answers_every_instrument_of_a_partition() {
    let repo = legacy_repo::LegacyRepo::empty("analysis-intraday-thin");
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    let minute = |symbol: &str, m: u32, close: i64| {
        let mut row = kr_row(symbol, "2026-09-28", close, 10);
        row.ts_ns = local("2026-09-28", 9, m, 9);
        row.open = close;
        row.high = close;
        row.low = close;
        row
    };
    commit(
        &lake,
        "market=KR/tf=M1/date=2026-09-28",
        vec![
            minute("005930", 0, 284_500),
            minute("000660", 0, 150_000),
            minute("000660", 1, 151_000),
        ],
    );
    let reads = analysis::InstrumentReads::new(root);
    let hynix = analysis::instrument(Some("KR"), Some("000660")).unwrap();
    for (inst, rows) in [(kr_samsung(), 1), (hynix, 2), (kr_samsung(), 1)] {
        let (data, _) = chart::read_tf(&reads, &inst, chart::Tf::M1, 100, false).unwrap();
        assert_eq!(
            data["rows"].as_array().map_or(0, Vec::len),
            rows,
            "{}",
            inst.symbol
        );
    }
    assert_eq!(reads.intraday().rows(), 3, "only the two instruments' rows are kept");
}

/// `W1`/`MN1` are the completed daily bars rolled up (2026-09-29): the
/// fixture's four KR sessions — Thu 08-27, Fri 08-28, Mon 09-01, Tue 09-02 —
/// are two ISO weeks and two months; each bar takes the first open, the
/// extremes, the last close and the summed volume and turnover, and says how
/// many sessions it holds and its last trade date.
#[test]
fn weekly_and_monthly_bars_roll_up_the_daily_bars() {
    let fx = fixture("analysis-rollup");
    let root = fx.repo.root();
    let reads = analysis::InstrumentReads::new(root);
    warm(&reads, root);
    let expected_rows = json!([
        ["2026-08-27", "269500", "273500", "268500", "272500", 2200, "597000000", "HEALTHY"],
        ["2026-09-01", "274500", "277500", "273500", "276500", 2600, "716650000", "HEALTHY"],
    ]);
    for tf in [chart::Tf::W1, chart::Tf::MN1] {
        let (data, files) = chart::read_tf(&reads, &kr_samsung(), tf, 731, false).unwrap();
        assert_eq!(data["tf"], tf.code());
        assert_eq!(data["basis"], "DAILY_BARS_ROLLED_UP");
        assert_eq!(data["completeness"], "COMPLETE");
        assert_eq!(data["rows"], expected_rows, "{}", tf.code());
        assert_eq!(data["bar_sessions"], json!([2, 2]));
        assert_eq!(
            data["bar_last_trade_date"],
            json!(["2026-08-28", "2026-09-02"])
        );
        assert_eq!(data["last_trade_date"], "2026-09-02");
        assert_eq!(data["total_count"], 2);
        // The week of 09-01 is over by the test's clock; September 2026 is
        // over from October on (the monthly bar forms until then).
        if tf == chart::Tf::W1 {
            assert_eq!(data["forming_last"], false);
        } else {
            assert!(data["forming_last"].is_boolean());
        }
        assert!(data["rollup_rule"].as_str().is_some());
        assert_eq!(files[0].name, "lake_bars_d1");
    }
}

fn warm(reads: &analysis::InstrumentReads, root: &Path) {
    let lake = chart::lake_root(root);
    for _ in 0..200 {
        reads.index().warm(&lake, "KR");
        reads.index().warm(&lake, "US");
        let complete = [kr_samsung(), us_nvda()]
            .iter()
            .all(|inst| chart::read(reads, inst, 731).unwrap().0["completeness"] == "COMPLETE");
        if complete {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("month index did not warm");
}

/// A cold index answers from what it holds and says what it does not
/// (PARTIAL · NOT_READY, never a short series as a whole one); a new
/// generation of a month is read again, never served from the older one.
#[test]
fn a_cold_index_says_partial_and_follows_new_generations() {
    let fx = fixture("analysis-index");
    let root = fx.repo.root();
    let reads = analysis::InstrumentReads::new(root);

    // Cold: the request decodes the newest month itself, August is pending.
    let (data, files) = chart::read(&reads, &kr_samsung(), 731).unwrap();
    assert_eq!(data["completeness"], "PARTIAL", "{data}");
    assert_eq!(data["pending_months"], json!(["period=2026-08"]));
    assert_eq!(data["bar_count"], 2);
    assert!(data["completeness_blank_reason"].is_string());
    assert_eq!(files[0].status.code(), "OK");
    // An instrument whose bars are all in a pending month is NOT_READY: rows
    // null with the reason, not an empty series.
    let only_august = analysis::instrument(Some("KR"), Some("035720")).unwrap();
    let fresh = analysis::InstrumentReads::new(root);
    let (data, _) = chart::read(&fresh, &only_august, 731).unwrap();
    assert_eq!(data["completeness"], "NOT_READY", "{data}");
    assert_eq!(data["rows"], Value::Null);
    assert!(
        data["rows_blank_reason"]
            .as_str()
            .unwrap()
            .contains("준비 중")
    );

    warm(&reads, root);
    let (data, _) = chart::read(&reads, &kr_samsung(), 731).unwrap();
    assert_eq!(data["completeness"], "COMPLETE");
    assert_eq!(data["bar_count"], 4);

    // A new September generation (a new day) is read again at once.
    let lake = chart::lake_root(root);
    commit(
        &lake,
        "market=KR/tf=D1/period=2026-09",
        vec![
            kr_row("005930", "2026-09-01", 275_000, 1_500),
            kr_row("005930", "2026-09-02", 276_500, 1_100),
            kr_row("005930", "2026-09-03", 278_000, 900),
            kr_row("000660", "2026-09-01", 615_000, 900),
        ],
    );
    let (data, _) = chart::read(&reads, &kr_samsung(), 731).unwrap();
    assert_eq!(data["completeness"], "COMPLETE", "{data}");
    assert_eq!(data["bar_count"], 5);
    assert_eq!(data["last_trade_date"], "2026-09-03");
}

// ── overlays · intraday ─────────────────────────────────────────────────────

/// `n` KR sessions of `symbol` from 2026-03-02 on weekdays, close `base + i`
/// (ticks), high/low ±1 000 — except bar `spike`, whose volume is 100× so the
/// volume profile's heaviest bin must hold its price.
fn kr_series(symbol: &str, n: usize, spike: usize) -> Vec<(String, BarRow)> {
    let mut day = NaiveDate::from_ymd_opt(2026, 3, 2).unwrap();
    let mut out = Vec::new();
    while out.len() < n {
        if day.format("%u").to_string().parse::<u32>().unwrap() <= 5 {
            let i = out.len();
            let label = day.format("%Y-%m-%d").to_string();
            let close = 100_000 + i64::try_from(i).unwrap() * 100;
            let volume = if i == spike { 100_000 } else { 1_000 };
            out.push((label.clone(), kr_row(symbol, &label, close, volume)));
        }
        day = day.succ_opt().unwrap();
    }
    out
}

fn install_series(lake: &Path, rows: Vec<(String, BarRow)>) {
    let mut months: std::collections::BTreeMap<String, Vec<BarRow>> = Default::default();
    for (day, row) in rows {
        months.entry(day[..7].to_string()).or_default().push(row);
    }
    for (month, rows) in months {
        commit(lake, &format!("market=KR/tf=D1/period={month}"), rows);
    }
}

/// The chart route's overlays are computed from the served bars only, each
/// point from bars up to its own: a moving average is the plain mean of the
/// trailing closes (null until its window fills), the change is against the
/// previous close, the volume profile's heaviest bin holds the heavy bar, and
/// the 52-week range needs 252 sessions (said, not faked, below that).
#[test]
fn chart_overlays_follow_the_served_bars() {
    let repo = legacy_repo::LegacyRepo::empty("analysis-overlays");
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    install_series(&lake, kr_series("005930", 130, 120));
    let reads = analysis::InstrumentReads::new(root);
    warm(&reads, root);

    // The drawer's mini chart carries no overlays.
    let (mini, _) = chart::read(&reads, &kr_samsung(), 60).unwrap();
    assert!(mini.get("overlays").is_none());

    let (data, _) = chart::read_tf(&reads, &kr_samsung(), chart::Tf::D1, 100, false).unwrap();
    assert_eq!(data["bar_count"], 100);
    let o = &data["overlays"];
    assert_eq!(o["rule_version"], chart::OVERLAY_RULE);
    // Served bar k is series bar 30 + k; its close is 100 000 + (30 + k)·100.
    let ma20 = &o["ma"][1];
    assert_eq!(ma20["window"], 20);
    let values = ma20["values"].as_array().unwrap();
    assert_eq!(values.len(), 100);
    // Series bar 49 (served 19): mean of closes 30..=49 = 100 000 + 39.5·100.
    assert_eq!(values[19], json!(103_950.0));
    let ma120 = o["ma"][3]["values"].as_array().unwrap();
    assert!(
        ma120[88].is_null(),
        "window 120 is not full at series bar 118"
    );
    assert_eq!(ma120[89], json!(100_000.0 + 59.5 * 100.0));
    // Last close 112 900 against SMA20 111 950 (closes 110..=129).
    assert_eq!(ma20["last"], json!(111_950.0));
    assert_eq!(ma20["close_vs_pct"], json!(0.85));
    let change = o["change_pct"].as_array().unwrap();
    assert_eq!(change.len(), 100);
    assert_eq!(change[99], json!(0.09));
    let upper = o["bollinger"]["upper"].as_array().unwrap();
    assert_eq!(upper.len(), 100);
    assert!(upper[99].as_f64().unwrap() > values[99].as_f64().unwrap());

    let vp = &o["volume_profile"];
    assert_eq!(vp["bars_used"], 120);
    let bins = vp["bins"].as_array().unwrap();
    assert_eq!(bins.len(), 24);
    let share: f64 = bins.iter().map(|b| b["share"].as_f64().unwrap()).sum();
    assert!((share - 1.0).abs() < 1e-3, "{share}");
    let poc = &bins[vp["poc_index"].as_u64().unwrap() as usize];
    let spike_close = 100_000.0 + 120.0 * 100.0;
    assert!(
        poc["lo"].as_f64().unwrap() <= spike_close + 1_000.0
            && poc["hi"].as_f64().unwrap() >= spike_close - 1_500.0,
        "{poc}"
    );
    assert!(o["swings"]["pivots"].is_array());
    assert!(
        o["range_52w"]["blank_reason"]
            .as_str()
            .unwrap()
            .contains("252")
    );
}

/// Intraday reads the day partitions of `tf=M5` (bucketed or not): no
/// partition is 200 with rows null and "분봉 적재 전"; a committed one is
/// served with the market-local day and minute, and marks M5 available.
#[test]
fn intraday_bars_are_read_or_said_to_be_absent() {
    let repo = legacy_repo::LegacyRepo::empty("analysis-intraday");
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    install_series(&lake, kr_series("005930", 5, 0));
    let reads = analysis::InstrumentReads::new(root);

    let (data, files) = chart::read_tf(&reads, &kr_samsung(), chart::Tf::M5, 200, false).unwrap();
    assert_eq!(data["rows"], Value::Null);
    assert!(
        data["rows_blank_reason"]
            .as_str()
            .unwrap()
            .contains("분봉 적재 전")
    );
    assert_eq!(files[0].status.code(), "MISSING");
    let m5 = data["timeframes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["tf"] == "M5")
        .unwrap()
        .clone();
    assert_eq!(m5["available"], false);

    let bar = |minute: u32, close: i64| {
        let mut row = kr_row("005930", "2026-09-02", close, 10);
        row.ts_ns = local("2026-09-02", 9, minute, 9);
        row
    };
    commit(
        &lake,
        "market=KR/tf=M5/date=2026-09-02/bucket=03",
        vec![bar(0, 70_000), bar(5, 70_100), bar(10, 70_200)],
    );
    let (data, _) = chart::read_tf(&reads, &kr_samsung(), chart::Tf::M5, 200, false).unwrap();
    assert_eq!(data["tf"], "M5");
    assert_eq!(data["columns"][1], "local_time");
    assert_eq!(data["bar_count"], 3);
    assert_eq!(data["rows"][0][0], "2026-09-02");
    assert_eq!(data["rows"][2][1], "09:10");
    assert_eq!(data["rows"][2][5], "70200");
    assert!(data["overlays"]["ma"].is_array());
    assert!(data["overlays"]["range_52w"]["blank_reason"].is_string());
    let (daily, _) = chart::read_tf(&reads, &kr_samsung(), chart::Tf::D1, 10, false).unwrap();
    let m5 = daily["timeframes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["tf"] == "M5")
        .unwrap()
        .clone();
    assert_eq!(m5["available"], true);
}

/// The live cache fills what the lake does not hold, labelled by session:
/// `ext=0` keeps the regular session (the lake's minutes and the cache's
/// regular ones the lake lacks); `ext=1` adds the extended sessions. A minute
/// the lake holds is the lake's even when the cache holds it too; the newest
/// minute may be forming; the overlays follow the served series.
#[test]
fn intraday_merges_the_live_cache_by_session() {
    use stock_domain::market::MarketId;
    use stock_stream::live::DisplaySession;
    use stock_stream::live::fetch::LiveBar;
    use stock_stream::live::store::LiveStore;

    let repo = legacy_repo::LegacyRepo::empty("analysis-live-cache");
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    let minute = |h: u32, m: u32, close: i64| {
        let mut row = kr_row("005930", "2026-09-28", close, 10);
        row.ts_ns = local("2026-09-28", h, m, 9);
        row.open = close;
        row.high = close;
        row.low = close;
        row
    };
    commit(
        &lake,
        "market=KR/tf=M1/date=2026-09-28/bucket=03",
        vec![minute(9, 0, 284_500), minute(9, 1, 284_000)],
    );
    let state = root.join("runtime-state");
    std::fs::create_dir_all(&state).unwrap();
    let cached =
        |h: u32, m: u32, session: DisplaySession, venue: &str, close: i64, complete: bool| {
            LiveBar {
                market: MarketId::Kr,
                symbol: "005930".into(),
                trade_date: "2026-09-28".into(),
                ts_ns: local("2026-09-28", h, m, 9),
                session,
                venue: venue.into(),
                open: close,
                high: close,
                low: close,
                close,
                price_scale: 0,
                volume: 5,
                complete,
                received_ns: local("2026-09-28", h, m, 9) + 61 * NS,
            }
        };
    // The cache's timestamps are real instants; its retention reads "now",
    // so the fixture day must be within six days of the test's clock — the
    // bars are placed relative to today instead when it is not.
    let mut store = LiveStore::open(&state).unwrap();
    let today = chrono::Utc::now()
        .date_naive()
        .format("%Y-%m-%d")
        .to_string();
    let shift = local(&today, 0, 0, 0) - local("2026-09-28", 0, 0, 0);
    let bars: Vec<LiveBar> = [
        cached(8, 0, DisplaySession::Pre, "UN", 285_000, true),
        cached(9, 1, DisplaySession::Regular, "J", 1, true),
        cached(10, 0, DisplaySession::Regular, "J", 283_000, true),
        cached(16, 0, DisplaySession::After, "UN", 270_000, false),
    ]
    .into_iter()
    .map(|mut bar| {
        bar.ts_ns += shift;
        bar.received_ns += shift;
        // The shifted bar's trade date is the shifted day (the fixture only
        // passed on 2026-09-28 itself while this stayed the literal date).
        bar.trade_date = today.clone();
        bar
    })
    .collect();
    store.write(None, None, &bars).unwrap();
    // Shift the lake minutes the same way so the two series interleave.
    commit(
        &lake,
        &format!("market=KR/tf=M1/date={today}/bucket=03"),
        vec![
            {
                let mut r = minute(9, 0, 284_500);
                r.ts_ns += shift;
                r
            },
            {
                let mut r = minute(9, 1, 284_000);
                r.ts_ns += shift;
                r
            },
        ],
    );
    let reads = analysis::InstrumentReads::new(root).with_live_state(Some(state.clone()));

    let (data, files) = chart::read_tf(&reads, &kr_samsung(), chart::Tf::M1, 100, false).unwrap();
    let times: Vec<&str> = data["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r[0] == today.as_str())
        .map(|r| r[1].as_str().unwrap())
        .collect();
    assert_eq!(times, vec!["09:00", "09:01", "10:00"]);
    let n = data["rows"].as_array().unwrap().len();
    assert_eq!(data["sessions"].as_array().unwrap().len(), n);
    assert!(
        data["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s == "REGULAR")
    );
    assert_eq!(data["row_sources"][n - 1], "LIVE");
    assert_eq!(data["row_sources"][n - 2], "LAKE");
    // The lake's 09:01, not the cache's.
    assert_eq!(data["rows"][n - 2][5], "284000");
    assert_eq!(data["forming_last"], false);
    assert_eq!(data["extended"]["included"], false);
    assert!(
        files
            .iter()
            .any(|f| f.name == "live_view_cache" && f.status.code() == "OK")
    );

    let (data, _) = chart::read_tf(&reads, &kr_samsung(), chart::Tf::M1, 100, true).unwrap();
    let today_rows: Vec<(String, String, String)> = data["rows"]
        .as_array()
        .unwrap()
        .iter()
        .zip(data["sessions"].as_array().unwrap())
        .zip(data["row_sources"].as_array().unwrap())
        .filter(|((r, _), _)| r[0] == today.as_str())
        .map(|((r, s), src)| {
            (
                r[1].as_str().unwrap().to_string(),
                s.as_str().unwrap().to_string(),
                src.as_str().unwrap().to_string(),
            )
        })
        .collect();
    let row = |t: &str, s: &str, src: &str| (t.to_string(), s.to_string(), src.to_string());
    assert_eq!(
        today_rows,
        vec![
            row("08:00", "PRE", "LIVE"),
            row("09:00", "REGULAR", "LAKE"),
            row("09:01", "REGULAR", "LAKE"),
            row("10:00", "REGULAR", "LIVE"),
            row("16:00", "AFTER", "LIVE"),
        ]
    );
    assert_eq!(data["forming_last"], true);
    assert_eq!(data["extended"]["live_rows"], 3);
    let n = data["rows"].as_array().unwrap().len();
    assert_eq!(data["overlays"]["change_pct"].as_array().unwrap().len(), n);
    // Five-minute bars keep the session of their first minute.
    let (m5, _) = chart::read_tf(&reads, &kr_samsung(), chart::Tf::M5, 100, true).unwrap();
    let sessions: Vec<&str> = m5["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap())
        .collect();
    assert!(sessions.ends_with(&["PRE", "REGULAR", "REGULAR", "AFTER"]));
    drop(store);
}

// ── the routes ──────────────────────────────────────────────────────────────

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
async fn the_server_serves_instrument_models() {
    let fx = fixture("analysis-http");
    let running = start(ServeConfig {
        bind: parse_bind("127.0.0.1:0").unwrap(),
        repo_root: fx.repo.root().to_path_buf(),
        assets: fx.repo.root().join("dist"),
        poll: Duration::from_millis(100),
        runtime: fx.config.clone(),
    })
    .await
    .unwrap();
    let addr = running.addr;
    for (market, symbol) in [("KR", "005930"), ("US", "NVDA")] {
        for section in ["overview", "news", "evidence"] {
            let (status, body) = get(
                addr,
                &format!("/api/v1/instrument?market={market}&symbol={symbol}&section={section}"),
            )
            .await;
            assert_eq!(status, 200, "{body}");
            assert_eq!(body["schema"], "ui.instrument_overview.v1");
            assert_eq!(body["source"]["kind"], "LEGACY_IMPORT");
            assert_eq!(body["data"]["section"], section);
        }
        let (status, body) = get(
            addr,
            &format!("/api/v1/instrument/chart?market={market}&symbol={symbol}"),
        )
        .await;
        assert_eq!(
            (status, body["schema"].as_str()),
            (200, Some("ui.instrument_chart.v1"))
        );
        assert!(body["data"]["overlays"].is_object(), "{body}");
        let (status, body) = get(
            addr,
            &format!("/api/v1/instrument/chart?market={market}&symbol={symbol}&tf=M5"),
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["data"]["tf"], "M5");
        assert_eq!(body["data"]["rows"], Value::Null);
        let (status, body) = get(
            addr,
            &format!("/api/v1/runtime/instrument?market={market}&symbol={symbol}"),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(body["source"]["kind"], "RUNTIME");
        let (status, body) = get(
            addr,
            &format!("/api/v1/instrument/quick?market={market}&symbol={symbol}"),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(body["schema"], "ui.symbol_quick.v1");
        assert_eq!(body["source"]["kind"], "COMPOSITE");
    }
    // Weekly and monthly bars are the completed daily bars rolled up.
    let (status, body) = get(addr, "/api/v1/instrument/chart?market=KR&symbol=005930&tf=W1").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["tf"], "W1");
    assert_eq!(body["data"]["basis"], "DAILY_BARS_ROLLED_UP");
    let (status, body) = get(addr, "/api/v1/instrument/chart?market=KR&symbol=005930&tf=MN1").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["tf"], "MN1");
    for refused in [
        "/api/v1/instrument?market=JP&symbol=7203",
        "/api/v1/instrument?market=KR&symbol=..%2Fsecret",
        "/api/v1/instrument?market=KR&symbol=005930&section=everything",
        "/api/v1/instrument/chart?market=KR&symbol=005930&tf=H4",
        "/api/v1/instrument/chart?market=KR&symbol=005930&limit=0",
        "/api/v1/runtime/instrument?market=KR",
    ] {
        let (status, _) = get(addr, refused).await;
        assert_eq!(status, 422, "{refused}");
    }
    running.stop().await.unwrap();
}

/// Stage 1 (plan/UI.md §19 "1단"): an instrument without a stored deep analysis is served
/// from the analysis lake, and one with a deep analysis names the layer it was laid over.
#[test]
fn stage1_layer_serves_instruments_without_a_deep_analysis() {
    use stock_analysis::staging::ReferenceRow;
    use stock_lake::analysis_schema::{REFERENCE_NUMBER_COLUMNS, REFERENCE_TEXT_COLUMNS};

    let fx = fixture("analysis-stage1");
    let root = fx.repo.root();
    let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    let day = stock_analysis::time::parse_date("2026-09-02").unwrap();
    let reference = |symbol: &str| ReferenceRow {
        instrument_id: symbol.into(),
        market: "KR".into(),
        as_of_date: day,
        source_id: "kis_sector_master".into(),
        source_revision: format!("fixture:{symbol}"),
        texts: REFERENCE_TEXT_COLUMNS
            .iter()
            .map(|c| match *c {
                "name" => Some(symbol.to_string()),
                "sector" => Some("전기·전자".to_string()),
                "board" => Some("KOSPI".to_string()),
                _ => None,
            })
            .collect(),
        numbers: vec![None; REFERENCE_NUMBER_COLUMNS.len()],
        available_at_ns: None,
        ingested_at_ns: 1,
        quality: "HEALTHY".into(),
        revision: 0,
    };
    stock_analysis::ingest::ingest_reference(
        &lake,
        "KR",
        &[reference("005930"), reference("000660")],
    )
    .unwrap();
    let bars = stock_analysis::bars::load_d1(&root.join("data/lake/canonical"), "KR", 26).unwrap();
    let inputs = stock_analysis::compute::Inputs {
        market: "KR",
        bars: &bars,
        references: stock_analysis::compute::read_references(&lake, "KR", &["2026-09".to_string()])
            .unwrap(),
        periods: Vec::new(),
        benchmark: std::collections::BTreeMap::new(),
        benchmark_kosdaq: std::collections::BTreeMap::new(),
        computed_at_ns: (i64::from(day) + 1) * 86_400_000_000_000,
    };
    let output = stock_analysis::compute::compute(&inputs).unwrap();
    stock_analysis::compute::commit_outputs(&lake, "KR", output, &[]).unwrap();

    let absent = analysis::instrument(Some("KR"), Some("000660")).unwrap();
    let (data, files) = overview::read(root, &fx.names, &absent, Section::Overview).unwrap();
    assert_eq!(
        data["analysis"]["revision"],
        stock_analysis::read::STAGE1_REVISION
    );
    assert_eq!(data["blank_reason"], Value::Null);
    assert_eq!(files[0].status.code(), "MISSING", "no deep analysis stored");
    assert!(
        files
            .iter()
            .any(|f| f.name == "analysis_universe" && f.status.code() == "OK")
    );
    assert_eq!(
        data["body"]["metric_evaluations"]["schema"],
        "metric_evaluations.v1"
    );
    assert_eq!(
        data["body"]["snapshot"]["value"]["price"].as_f64(),
        Some(615_000.0)
    );
    let (news, _) = overview::read(root, &fx.names, &absent, Section::News).unwrap();
    assert!(
        news["body"]["news"]["blank_reason"]
            .as_str()
            .is_some_and(|r| r.contains("요청하면 채움"))
    );

    // The stored deep analysis stays authoritative for its own sections; its newer price stands.
    let (data, _) = overview::read(root, &fx.names, &kr_samsung(), Section::Overview).unwrap();
    assert_eq!(data["analysis"]["stage1"]["price_from_stage1"], false);
    // Its own id: the stored scores are this analysis' scores.
    assert!(data["body"]["horizon_scores"].is_object());
    assert_eq!(
        data["body"]["horizon_scores"]["analysis_basis"],
        Value::Null
    );

    // A deep price older than the stage-1 session: the layer's prices stand and the analysis is
    // renamed `<deep>+<stage1>`, on which the scores producer never writes. The scores are the
    // deep analysis' own — read on its id and said so, not hidden behind the layered id.
    {
        // The lake is append-only per (instrument, analysis_id): the older-priced analysis is a
        // new revision with a later cutoff, and its producer's scores name that revision.
        let original =
            std::fs::read_to_string(sources().join("company_analysis/KR_005930.json")).unwrap();
        let mut doc: Value = serde_json::from_str(&original).unwrap();
        doc["analysis_id"] = json!("analysis_layered_fixture");
        doc["pit_cutoff"] = json!("2026-09-22T23:17:49+00:00");
        doc["market_snapshot"]["price_as_of"] = json!("2026-08-03T06:30:00+00:00");
        store_analysis(root, "KR", doc.to_string());
        let scores =
            std::fs::read_to_string(sources().join("company_analysis_scores/KR_005930.json"))
                .unwrap();
        let mut scores: Value = serde_json::from_str(&scores).unwrap();
        scores["analysis"]["analysis_id"] = json!("analysis_layered_fixture");
        store_scores(root, "KR", scores.to_string());
        let (layered, _) =
            overview::read(root, &fx.names, &kr_samsung(), Section::Overview).unwrap();
        assert_eq!(layered["analysis"]["stage1"]["price_from_stage1"], true);
        let deep = &layered["analysis"]["stage1"]["deep_analysis_id"];
        assert!(deep.is_string(), "{deep}");
        assert_ne!(&layered["analysis"]["analysis_id"], deep);
        let hs = &layered["body"]["horizon_scores"];
        assert_eq!(hs["analysis_basis"], "DEEP_ANALYSIS", "{hs}");
        assert_eq!(&hs["analysis_id"], deep);
        assert!(hs["scores"].is_object());
        assert!(
            !layered["body"]["gaps"]
                .as_array()
                .is_some_and(|g| g.iter().any(|g| g["field"] == "horizon_decision_scores")),
            "{}",
            layered["body"]["gaps"]
        );
    }
    let (data, _) = overview::read(root, &fx.names, &kr_samsung(), Section::Overview).unwrap();
    assert!(
        data["body"]["latest_disclosures"]
            .as_array()
            .is_some_and(|d| !d.is_empty())
    );
}
