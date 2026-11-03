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

/// The canonical `investor_flows` the flow tab reads (DAT-29): 005930's four
/// settled sessions of `investor_flow_KR_005930.json` (million won → won; the
/// groups that file leaves blank are 0 here, the dataset has all 15) plus 100
/// filler tickers so every session is covered.
fn install_investor_flows(root: &Path) {
    use stock_domain::canonical::{
        FlowGroup, INVESTOR_FLOW_GROUPS, InvestorFlowRow, investor_flow_id, investor_flows_batch,
    };
    use stock_lake::commit::{CommitRequest, commit_partition};
    const MILLION: i64 = 1_000_000;
    let net = |qty: i64, million: i64| FlowGroup {
        buy_qty: Some(qty.max(0)),
        sell_qty: Some((-qty).max(0)),
        buy_value: Some(million.max(0) * MILLION),
        sell_value: Some((-million).max(0) * MILLION),
        net_value: Some(million * MILLION),
    };
    // (session, foreign, individual, institution, pension) as (qty, million won).
    let samsung: [(&str, [(i64, i64); 4]); 4] = [
        (
            "2026-08-28",
            [
                (120_000, 8_400),
                (-70_000, -4_900),
                (-50_000, -3_500),
                (12_000, 840),
            ],
        ),
        (
            "2026-08-31",
            [
                (-80_000, -5_600),
                (50_000, 3_500),
                (30_000, 2_100),
                (12_000, 840),
            ],
        ),
        (
            "2026-09-01",
            [
                (50_000, 3_500),
                (-60_000, -4_200),
                (10_000, 700),
                (12_000, 840),
            ],
        ),
        (
            "2026-09-02",
            [
                (210_000, 14_700),
                (-170_000, -11_900),
                (-40_000, -2_800),
                (12_000, 840),
            ],
        ),
    ];
    let index = |name: &str| {
        INVESTOR_FLOW_GROUPS
            .iter()
            .position(|g| *g == name)
            .unwrap()
    };
    let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).unwrap();
    for month in ["2026-08", "2026-09"] {
        let mut specs: Vec<(String, String, [FlowGroup; 15], i32, i64)> = Vec::new();
        for (session, values) in samsung.iter().filter(|(s, _)| s.starts_with(month)) {
            let day = NaiveDate::parse_from_str(session, "%Y-%m-%d").unwrap();
            let close = local(session, 15, 30, 9);
            let mut groups = [net(0, 0); 15];
            for (name, (qty, million)) in ["foreign", "individual", "institution", "pension"]
                .iter()
                .zip(values)
            {
                groups[index(name)] = net(*qty, *million);
            }
            let days = i32::try_from((day - epoch).num_days()).unwrap();
            specs.push(("005930".into(), (*session).to_owned(), groups, days, close));
            for filler in 1..=100 {
                specs.push((
                    format!("9{filler:05}"),
                    (*session).to_owned(),
                    [net(0, 0); 15],
                    days,
                    close,
                ));
            }
        }
        let ids: Vec<String> = specs
            .iter()
            .map(|(ticker, session, ..)| investor_flow_id("kis", "KR", ticker, session, 0))
            .collect();
        let rows: Vec<InvestorFlowRow<'_>> = specs
            .iter()
            .zip(&ids)
            .map(|((ticker, _, groups, days, close), id)| InvestorFlowRow {
                flow_id: id,
                market: "KR",
                instrument_id: ticker,
                id_scheme: "TICKER",
                permanent_id: None,
                session_date: *days,
                source_id: "kis",
                source_request: "FHPTJ04160001",
                source_value_unit: "KRW_MILLION",
                acquisition: "DAILY",
                source_revision: "kis:FHPTJ04160001:fixture",
                groups: *groups,
                occurred_at_ns: *close,
                available_at_ns: close + 3 * HOUR,
                ingested_at_ns: close + 3 * HOUR,
                quality: "HEALTHY",
                revision: 0,
                supersedes: None,
            })
            .collect();
        let batch = investor_flows_batch(&rows).expect("valid fixture rows");
        commit_partition(&CommitRequest {
            root: &root.join("data/lake/canonical"),
            dataset: "investor_flows",
            partition: &format!("market=KR/period={month}"),
            batches: &[batch],
            schema_version: stock_lake::schema::INVESTOR_FLOWS_V1,
            key_columns: &["flow_id"],
            expected_prev: 0,
            writer_id: "surface-analysis-fixture",
            source_revisions: &[],
            heartbeat_rows: None,
        })
        .expect("commit investor_flows fixture");
    }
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
    let issued = world.runtime().runner_state().unwrap().issued_seq;
    let tick = TickCommit {
        tick_seq: 0,
        issued_seq: issued,
        day: Default::default(),
        execution_cursor: None,
        candidates,
        families: Vec::new(),
        allocations: Vec::new(),
        positions: vec![PositionCommit {
            position_id: format!("{ACCOUNT_KR}:lot-kr-1"),
            account_id: ACCOUNT_KR.into(),
            lot_id: LotId::new("lot-kr-1").unwrap(),
            state: position_state("005930", 30, 271_000, 262_000),
            // The runner's own `ManageMemory` document (support/world.rs `manage_sidecar`): the
            // placeholder `{"stage": 0, …}` this fixture carried was never a sidecar the runner
            // writes, so the position surfaces published its decode error (tri2 2026-10-18).
            sidecar: manage_sidecar(
                stock_domain::market::MarketId::Kr,
                &kr_a,
                "i-kr-1",
                stock_position::LadderStage::InitialRisk,
                ("2023-11-14", "2023-11-14", 1),
            ),
            applied_cursor: 0,
            expected_row_version: None,
        }],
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
    install_investor_flows(repo.root());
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

#[test]
fn corrected_filing_assessment_reaches_overview_news_and_quick_without_rewriting_original() {
    let fx = fixture("filing-assessment");
    let root = fx.repo.root();
    let raw = std::fs::read_to_string(sources().join("company_analysis/KR_005930.json")).unwrap();
    let mut original: Value = serde_json::from_str(&raw).unwrap();
    original["analysis_id"] = json!("analysis_filing_surface_fixture");
    original["pit_cutoff"] = json!("2026-09-23T01:17:49+00:00");
    original["disclosures"] = json!([
        {"receipt_no":"header", "source_revision":"dart:header:r1", "title":"감사 표 제목",
         "filed_at":"2026-09-21T00:00:00+09:00", "risk_level":"CRITICAL",
         "findings":[{"finding_id":"F-header", "category":"going_concern", "importance":"CRITICAL",
                      "text":"계속기업 관련중요한 불확실성 | 강조사항", "source_locator":"block:4056"}],
         "llm_digest":{"summary":"과거 계속기업 경고", "model":"fixture", "created_at":"2026-09-21T01:00:00Z"}},
        {"receipt_no":"actual", "source_revision":"dart:actual:r1", "title":"실제 위험",
         "filed_at":"2026-09-20T00:00:00+09:00", "risk_level":"CRITICAL",
         "findings":[{"finding_id":"F-actual", "category":"going_concern", "importance":"CRITICAL",
                      "text":"실제 계속기업 불확실성 확인", "source_locator":"block:10"}]}
    ]);
    store_analysis(root, "KR", original.to_string());
    let mut score: Value = serde_json::from_str(
        &std::fs::read_to_string(sources().join("company_analysis_scores/KR_005930.json")).unwrap(),
    )
    .unwrap();
    score["analysis"]["analysis_id"] = original["analysis_id"].clone();
    let mut projection = json!({
        "schema_version":"filing_surface.v1", "analysis_id":original["analysis_id"],
        "assessment_revision":"filing_semantics.v2", "items":[]
    });
    for row in original["disclosures"].as_array().unwrap() {
        let header = row["receipt_no"] == "header";
        let mut finding = row["findings"][0].clone();
        finding["confirmation_status"] = json!(if header { "REFERENCE" } else { "CONFIRMED" });
        finding["risk_level"] = if header {
            Value::Null
        } else {
            json!("CRITICAL")
        };
        projection["items"].as_array_mut().unwrap().push(json!({
            "receipt_no":row["receipt_no"], "source_revision":row["source_revision"],
            "findings":[finding], "risk_level":if header {Value::Null} else {json!("CRITICAL")},
            "original_risk_level":"CRITICAL", "summary_status":"STALE_FACTS_OR_POLICY", "summary":null
        }));
    }
    score["horizon_decision_scores"]["filing_surface"] = projection;
    store_scores(root, "KR", score.to_string());
    for section in [Section::Overview, Section::News] {
        let (data, files) = overview::read(root, &fx.names, &kr_samsung(), section).unwrap();
        let items = if section == Section::Overview {
            &data["body"]["latest_disclosures"]
        } else {
            &data["body"]["disclosures"]["items"]
        };
        let header = &items[0];
        assert!(header["classification"]["risk_level"].is_null(), "{header}");
        assert_eq!(header["classification"]["original_risk_level"], "CRITICAL");
        assert_eq!(
            header["interpretation"]["summary_status"],
            "STALE_FACTS_OR_POLICY"
        );
        assert!(header["interpretation"]["meaning"].is_null());
        assert_eq!(
            header["interpretation"]["key_changes"][0]["source_locator"],
            "block:4056"
        );
        assert_eq!(items[1]["classification"]["risk_level"], "CRITICAL");
        assert!(files.iter().any(|f| f.name == "company_analysis_scores"));
    }
    let mut materializer = Materializer::new(
        root,
        Arc::new(Hub::default()),
        ProcessFacts {
            bind: "127.0.0.1:0".into(),
            started_at_us: 0,
            poll: Duration::from_millis(1000),
            assets: root.join("dist"),
            runtime: fx.config.clone(),
        },
    );
    materializer.prime();
    let (drawer, _) = quick::read(&materializer.store(), &kr_samsung(), ANALYSIS_NOW_US).unwrap();
    assert!(drawer["lead_disclosure"]["classification"]["risk_level"].is_null());
    assert!(drawer["lead_disclosure"]["interpretation"]["meaning"].is_null());
    let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    let stored = stock_analysis::deep::get(&lake, "KR", "005930", None)
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&stored.document).unwrap(),
        original
    );
    // Neither another original revision nor another finding roster can borrow the assessment.
    for field in ["source_revision", "finding_id"] {
        let mut wrong = score.clone();
        if field == "source_revision" {
            wrong["horizon_decision_scores"]["filing_surface"]["items"][0][field] =
                json!("different");
        } else {
            wrong["horizon_decision_scores"]["filing_surface"]["items"][0]["findings"][0][field] =
                json!("different");
        }
        store_scores(root, "KR", wrong.to_string());
        let (data, _) = overview::read(root, &fx.names, &kr_samsung(), Section::News).unwrap();
        assert!(
            data["body"]["disclosures"]["items"][0]["interpretation"]["summary_status"].is_null()
        );
    }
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

/// SB-52: every null of a published model carries its reason beside it.
fn reasoned(name: &str, data: &Value) {
    let unreasoned = stock_host::surface_http::blank::reasonless_nulls(data);
    assert!(
        unreasoned.is_empty(),
        "{name}: null without a reason at {unreasoned:?}"
    );
}

/// `value` without the `*_blank_reason` keys the surfaces add beside their blanks (SB-52): the
/// producer's values, for comparing a carried document with its source.
fn bare(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(key, _)| !key.ends_with("_blank_reason"))
                .map(|(key, item)| (key.clone(), bare(item)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(bare).collect()),
        other => other.clone(),
    }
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
fn sec_dimension_producer_evidence_survives_the_deep_lake_and_consensus_read() {
    let repo = legacy_repo::LegacyRepo::empty("xbrl-dimension");
    let root = repo.root();
    let cases: Value = serde_json::from_str(include_str!(
        "../../../ui/desk/src/lib/data/__fixtures__/xbrl_dimension_cases.json"
    ))
    .unwrap();
    let records: Vec<Value> = cases
        .as_array()
        .unwrap()
        .iter()
        .filter(|case| case["name"] != "legacy")
        .flat_map(|case| case["records"].as_array().unwrap().iter().cloned())
        .collect();
    let mut source: Value = serde_json::from_str(
        &std::fs::read_to_string(sources().join("company_analysis/US_NVDA.json")).unwrap(),
    )
    .unwrap();
    source["us_research"] = json!({
        "observed_at": "2026-05-02T00:00:00Z",
        "source_revision": "fixture:python:sec-dimension.v2",
        "components": [{
            "key": "segment_facts", "label": "공시 차원 값", "source": "SEC inline XBRL",
            "cadence": "10-Q / 10-K", "health": "LIVE", "as_of": "2026-05-02T00:00:00Z",
            "revision": "fixture:sec-segment", "records": records,
            "blank_reason": null, "coverage": 1.0
        }]
    });
    store_analysis(root, "US", source.to_string());
    let (result, _) =
        overview::read(root, &NameIndex::default(), &us_nvda(), Section::Consensus).unwrap();
    let actual = result["body"]["us_research"]["value"]["components"][0]["records"]
        .as_array()
        .unwrap();
    assert_eq!(actual.len(), records.len());
    for (row, original) in actual.iter().zip(&records) {
        assert_eq!(row["metrics"], original["metrics"]);
        let mut proof = row["xbrl_evidence"].clone();
        let mut expected = original["xbrl_evidence"].clone();
        let received_at =
            chrono::DateTime::parse_from_rfc3339(proof["accepted_at"].as_str().unwrap()).unwrap();
        let source_at =
            chrono::DateTime::parse_from_rfc3339(expected["accepted_at"].as_str().unwrap())
                .unwrap();
        assert_eq!(received_at, source_at);
        proof.as_object_mut().unwrap().remove("accepted_at");
        expected.as_object_mut().unwrap().remove("accepted_at");
        assert_eq!(proof, expected);
    }
    assert_eq!(actual[2]["xbrl_evidence"]["decoded_value"], 0.0);
    assert_eq!(actual[3]["xbrl_evidence"]["value_status"], "NOT_READY");
    assert!(actual[3]["xbrl_evidence"]["decoded_value"].is_null());
}

#[test]
fn financial_comparison_is_the_producers_exact_receipt_and_rejects_mixed_inputs() {
    let repo = legacy_repo::LegacyRepo::empty("financial-comparison");
    let root = repo.root();
    let source: Value = serde_json::from_str(
        &std::fs::read_to_string(sources().join("financial_comparison_case.json")).unwrap(),
    )
    .unwrap();
    let raw = source["analysis_document"].as_str().unwrap();
    let score = &source["research_document"];
    store_analysis(root, "KR", raw.into());
    store_scores(root, "KR", score.to_string());
    let names = NameIndex::default();
    let (result, files) = overview::read(root, &names, &kr_samsung(), Section::Financials).unwrap();
    // The producer's receipt, value for value (the block adds `*_blank_reason` beside blanks).
    assert_eq!(
        bare(&result["body"]["comparison"]["value"]),
        bare(&score["financial_comparison"])
    );
    assert_eq!(
        result["body"]["comparison"]["value"]["groups"][0]["quarters"][3]["metrics"]["interest_paid"]
            ["value"],
        0.0
    );
    assert!(
        result["body"]["comparison"]["value"]["groups"][0]["ttm"]["free_cash_flow"]["value"]
            .is_null()
    );
    assert!(
        files
            .iter()
            .any(|file| file.name == "company_analysis_scores")
    );
    for change in ["policy", "sha", "analysis", "cutoff", "input", "missing"] {
        let mut bad = score.clone();
        match change {
            "policy" => bad["financial_comparison"]["rule_version"] = json!("future-unknown"),
            "sha" => bad["analysis"]["file_sha256"] = json!("0".repeat(64)),
            "analysis" => bad["financial_comparison"]["analysis_id"] = json!("another-analysis"),
            "cutoff" => bad["financial_comparison"]["pit_cutoff"] = json!("2030-01-01T00:00:00Z"),
            "input" => {
                bad["financial_comparison"]["input_receipts"][0]["values"]["revenue"] = json!(0)
            }
            _ => {
                bad.as_object_mut().unwrap().remove("financial_comparison");
            }
        }
        store_scores(root, "KR", bad.to_string());
        let (rejected, _) =
            overview::read(root, &names, &kr_samsung(), Section::Financials).unwrap();
        assert!(
            rejected["body"]["comparison"]["value"].is_null(),
            "{change}"
        );
        assert!(
            rejected["body"]["comparison"]["blank_reason"].is_string(),
            "{change}"
        );
    }
}

#[test]
fn golden_financial_comparison_for_both_markets() {
    let fx = fixture("financial-comparison-golden");
    for (inst, tag) in [(kr_samsung(), "kr"), (us_nvda(), "us")] {
        let out = answer_golden(
            &format!("instrument_financials_{tag}"),
            overview::read(fx.repo.root(), &fx.names, &inst, Section::Financials),
            &fx,
        );
        reasoned(&format!("instrument_financials_{tag}"), &out["data"]);
        assert!(out["data"]["body"]["comparison"]["value"].is_object());
        assert_eq!(
            out["data"]["body"]["comparison"]["value"]["status"],
            "NOT_READY"
        );
    }
}

#[test]
fn overview_and_flow_use_the_pinned_analysis_rows_even_when_side_source_is_absent() {
    let fx = fixture("analysis-flow-basis");
    let root = fx.repo.root();
    let raw = std::fs::read_to_string(sources().join("company_analysis/KR_005930.json")).unwrap();
    let mut doc: Value = serde_json::from_str(&raw).unwrap();
    doc["analysis_id"] = json!("analysis_pinned_flow_basis");
    doc["pit_cutoff"] = json!("2026-09-23T01:00:00+00:00");
    doc["evidence"]["sections"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "section": "investor_flow", "source": "FHPTJ04160001", "health": "LIVE",
        "as_of": "2026-09-23T01:00:00+00:00", "revision": "settled-flow-r1"
        }));
    doc["investor_flow"] = json!({
        "as_of": "2026-09-23T01:00:00+00:00", "source_revision": "settled-flow-r1",
        "source": "FHPTJ04160001", "decomposed": false, "value_unit": "KIS_TR_PBMN", "qty_unit": "SHARES",
        "rows": [
            {"date": "2026-09-21", "foreign_net_qty": 0, "institution_net_qty": null},
            {"date": "2026-09-22", "foreign_net_qty": 123, "institution_net_qty": 456},
            {"date": "2026-09-23", "foreign_net_qty": 999999, "institution_net_qty": 999999}
        ]
    });
    store_analysis(root, "KR", doc.to_string());
    let side = root.join("data/observe/investor_flow/KR/005930.json");
    assert!(
        side.is_file(),
        "the fixture must contain the actual side source"
    );
    std::fs::remove_file(side).unwrap();
    let (overview, _) = overview::read(root, &fx.names, &kr_samsung(), Section::Overview).unwrap();
    let (flow, _) = overview::read(root, &fx.names, &kr_samsung(), Section::Flow).unwrap();
    let latest = &overview["body"]["investor_latest"];
    let daily = &flow["body"]["investor_daily"];
    assert_eq!(latest["date"], "2026-09-22");
    assert_eq!(latest["foreign_net_qty"], 123);
    assert_eq!(latest["institution_net_qty"], 456);
    assert_eq!(latest["decomposed"], false);
    assert_eq!(latest["source_revision"], daily["source_revision"]);
    assert_eq!(daily["rows"].as_array().unwrap().len(), 2);
    assert_eq!(
        flow["body"]["investor_flow"]["value"]["rows"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(daily["rows"][0]["foreign_net_qty"], 0);
    assert!(daily["rows"][0]["institution_net_qty"].is_null());
    assert_eq!(daily["analysis_basis"], "DEEP_ANALYSIS");
    assert_eq!(daily["analysis_id"], "analysis_pinned_flow_basis");
    // The canonical dataset's stats do not end on the pinned rows' session (2026-09-22): none,
    // with why — never another day's stats over these rows.
    assert!(daily["stats"].is_null());
    assert!(daily["stats_blank_reason"].is_string(), "{daily}");
    assert!(
        !overview["body"]["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["field"] == "investor_today")
    );
    // Original in-progress observation remains in the immutable source document.
    assert_eq!(doc["investor_flow"]["rows"].as_array().unwrap().len(), 3);
}

/// A KR analysis of 005930 whose pinned settled investor rows are `rows`, as of `as_of` (also
/// its `pit_cutoff`); `revision` is the evidence the analysis pins (`settled-flow-r1` = its own).
fn analysis_with_flow(id: &str, as_of: &str, revision: &str, rows: Value) -> String {
    let raw = std::fs::read_to_string(sources().join("company_analysis/KR_005930.json")).unwrap();
    let mut doc: Value = serde_json::from_str(&raw).unwrap();
    doc["analysis_id"] = json!(id);
    doc["pit_cutoff"] = json!(as_of);
    doc["evidence"]["sections"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "section": "investor_flow", "source": "FHPTJ04160001", "health": "LIVE",
            "as_of": as_of, "revision": revision
        }));
    doc["investor_flow"] = json!({
        "as_of": as_of, "source_revision": "settled-flow-r1",
        "source": "FHPTJ04160001", "decomposed": false, "value_unit": "KIS_TR_PBMN", "qty_unit": "SHARES",
        "rows": rows,
    });
    doc.to_string()
}

/// 2026-10-21 (투자자 일별 stuck on 10-16): the analysis runs before the morning D1 ingest, so
/// the canonical dataset (fixture: through 2026-09-02) is the fresher source whenever its last
/// session is at or after the analysis' own — shown with its own labels, the analysis' block
/// still cut at the analysis' settled rows.
#[test]
fn the_fresher_investor_flow_source_is_shown_with_its_own_labels() {
    let rows = |dates: &[&str]| {
        Value::Array(
            dates
                .iter()
                .map(|d| json!({"date": d, "foreign_net_qty": 7, "institution_net_qty": 8}))
                .collect(),
        )
    };
    let read = |tag: &str, text: String| {
        let fx = fixture(tag);
        let root = fx.repo.root();
        store_analysis(root, "KR", text);
        let (overview, _) =
            overview::read(root, &fx.names, &kr_samsung(), Section::Overview).unwrap();
        let (flow, _) = overview::read(root, &fx.names, &kr_samsung(), Section::Flow).unwrap();
        (overview, flow)
    };

    // Every analysis here is as of 2026-09-23 (after the fixture's own, so it is the one read).
    // Its settled rows end 2026-08-31: the dataset's 2026-09-02 is newer.
    let (overview, flow) = read(
        "analysis-flow-older",
        analysis_with_flow(
            "analysis_older_flow",
            "2026-09-23T01:00:00+00:00",
            "settled-flow-r1",
            rows(&["2026-08-28", "2026-08-31"]),
        ),
    );
    let daily = &flow["body"]["investor_daily"];
    assert_eq!(daily["source"], "investor_flows", "{daily}");
    assert_eq!(daily["through_session"], "2026-09-02");
    assert!(daily.get("analysis_basis").is_none());
    assert!(
        daily["stats"].is_object(),
        "the dataset's own stats: {daily}"
    );
    let latest = &overview["body"]["investor_latest"];
    assert_eq!(latest["date"], "2026-09-02");
    assert_eq!(latest["source"], "investor_flows");
    assert_eq!(latest["foreign_net_value"], 14_700_000_000_i64);
    // The analysis' own block: its settled rows only, saying which source the panel shows.
    let block = &flow["body"]["investor_flow"];
    assert!(block["value"]["rows"].is_array(), "{block}");
    assert_eq!(
        block["value"]["rows"].as_array().unwrap().len(),
        2,
        "{block}"
    );
    let note = block["note"].as_str().unwrap();
    assert!(
        note.contains("2026-08-31") && note.contains("investor_flows, 2026-09-02"),
        "{note}"
    );

    // Same last session (2026-09-02): the dataset, which adds the decomposed groups and stats.
    let (_, flow) = read(
        "analysis-flow-same",
        analysis_with_flow(
            "analysis_same_flow",
            "2026-09-23T01:00:00+00:00",
            "settled-flow-r1",
            rows(&["2026-09-01", "2026-09-02"]),
        ),
    );
    assert_eq!(flow["body"]["investor_daily"]["source"], "investor_flows");
    assert_eq!(
        flow["body"]["investor_daily"]["through_session"],
        "2026-09-02"
    );

    // The analysis' copy refused (its revision is not the evidence it pins): the dataset is
    // still shown; the analysis' block is blank with the analysis' own reason.
    let (_, flow) = read(
        "analysis-flow-refused",
        analysis_with_flow(
            "analysis_refused_flow",
            "2026-09-23T01:00:00+00:00",
            "another-revision",
            rows(&["2026-09-01", "2026-09-02"]),
        ),
    );
    assert_eq!(flow["body"]["investor_daily"]["source"], "investor_flows");
    let block = &flow["body"]["investor_flow"];
    assert!(block["value"].is_null(), "{block}");
    assert!(
        block["blank_reason"]
            .as_str()
            .unwrap()
            .contains("원천 판본"),
        "{block}"
    );
}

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
            // The KR overview and flow tabs carry the canonical investor-flow head and window
            // stats `refdata` builds — reasoned there (value_unit_note, complete_through,
            // stats sums and streak side), asserted here like every tab.
            reasoned(&format!("instrument_{name}_{tag}"), &out["data"]);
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
        "only settled sessions are in investor_flows"
    );
    // The settled rows come from the canonical dataset (won); the side file
    // still carries the intraday estimate.
    assert_eq!(latest["source"], "investor_flows");
    assert_eq!(latest["value_unit"], "KRW");
    assert_eq!(latest["foreign_net_value"], 14_700_000_000_i64);
    assert!(kr_files.iter().any(|f| f.name == "investor_flows"));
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
    reasoned("instrument_chart_kr", &kr_chart["data"]);
    assert_eq!(kr_chart["data"]["bar_count"], 4);
    assert_eq!(kr_chart["data"]["rows"][0][0], "2026-08-27");
    assert_eq!(kr_chart["data"]["last_trade_date"], "2026-09-02");
    let us_chart = answer_golden(
        "instrument_chart_us",
        chart::read_tf(&reads, &us_nvda(), chart::Tf::D1, 731, false),
        &fx,
    );
    reasoned("instrument_chart_us", &us_chart["data"]);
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
    reasoned("runtime_instrument_kr", &kr_bot["data"]);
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
    // Generation 29 keeps no no-trade ledger: the model carries none.
    assert!(data.get("no_trades").is_none());
    let us_bot = answer_golden(
        "runtime_instrument_us",
        bot::read(&fx.config, &fx.names, &us_nvda(), ANALYSIS_NOW_US),
        &fx,
    );
    reasoned("runtime_instrument_us", &us_bot["data"]);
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
    reasoned("runtime_instrument_untracked", &untracked["data"]);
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
        reasoned(&format!("symbol_quick_{tag}"), &out["data"]);
        assert_no_template(&out);
        let body = serde_json::to_vec(&out["data"]).unwrap();
        assert!(body.len() < 20 * 1024, "{tag} P-01 {} bytes", body.len());
    }
}

/// Desk <-> runner parity 2 (2026-10-11): the research blocks the runner reads
/// none of state `CONTEXT_ONLY` — the one field the desk's observation mark
/// reads; the blocks the runner has a counterpart for (the earnings schedule,
/// governance) state nothing, so the desk makes no claim about them.
#[test]
fn research_blocks_state_they_carry_no_decision_authority() {
    let fx = fixture("analysis-authority");
    let root = fx.repo.root();
    let inst = kr_samsung();
    let (overview, _) = overview::read(root, &fx.names, &inst, Section::Overview).unwrap();
    let body = &overview["body"];
    assert!(body["metric_evaluations"].is_object());
    assert_eq!(body["metric_evaluations"]["authority"], "CONTEXT_ONLY");
    assert_eq!(body["consensus"]["authority"], "CONTEXT_ONLY");
    assert!(body["upcoming_earnings"].get("authority").is_none());
    let (flow, _) = overview::read(root, &fx.names, &inst, Section::Flow).unwrap();
    for key in [
        "supply_snapshot",
        "investor_flow",
        "short_interest",
        "short_flow",
        "credit_balance",
        "institutional_ownership",
    ] {
        assert_eq!(flow["body"][key]["authority"], "CONTEXT_ONLY", "{key}");
    }
    assert!(flow["body"]["governance"].get("authority").is_none());
    let (consensus, _) = overview::read(root, &fx.names, &inst, Section::Consensus).unwrap();
    assert_eq!(consensus["body"]["consensus"]["authority"], "CONTEXT_ONLY");
    assert_eq!(
        consensus["body"]["us_research"]["authority"],
        "CONTEXT_ONLY"
    );
    assert!(
        consensus["body"]["upcoming_earnings"]
            .get("authority")
            .is_none()
    );
}

/// The instant 2026-11-04 01:00 UTC (KST 10:00 on 11-04, New York 20:00 on 11-03).
const EARNINGS_NOW_NS: i64 = 1_793_754_000 * NS;

fn store_earnings(root: &Path, market: &str, doc: &Value) {
    let dir = root.join("data/state/earnings_events");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{market}.json")), doc.to_string()).unwrap();
}

#[test]
fn the_consensus_tab_carries_the_instruments_row_of_the_earnings_events_file() {
    use stock_host::surface_http::analysis::earnings;
    let fx = fixture("analysis-earnings");
    let root = fx.repo.root();
    let nvda = us_nvda();
    // Not written yet: null with why, the source named MISSING — never "no earnings".
    let (consensus, files) = overview::read(root, &fx.names, &nvda, Section::Consensus).unwrap();
    assert!(consensus["earnings_events"].is_null());
    assert_eq!(
        consensus["earnings_events_blank_reason"]["code"],
        "NOT_READY"
    );
    let file = files
        .iter()
        .find(|f| f.name == "earnings_events")
        .expect("named");
    assert_eq!(file.status.code(), "MISSING");
    assert_eq!(file.path, "data/state/earnings_events/US.json");
    // The other tabs do not read it.
    let (news, files) = overview::read(root, &fx.names, &nvda, Section::News).unwrap();
    assert!(news.get("earnings_events").is_none());
    assert!(files.iter().all(|f| f.name != "earnings_events"));

    let read_at = EARNINGS_NOW_NS - 2 * DAY;
    store_earnings(
        root,
        "US",
        &json!({
            "schema": "earnings_events.v1", "market": "US", "produced_at_ns": EARNINGS_NOW_NS - HOUR,
            "stale_after_days": 10,
            "sources": [{"source": "finnhub_calendar", "status": "OK", "as_of_ns": read_at}],
            "instruments": {"NVDA": {
                "symbol": "NVDA", "read_day": "2026-11-01", "read_at_ns": read_at,
                "events": [
                    {"date": "2026-11-02", "hour": "AMC", "source": "FINNHUB_CALENDAR", "estimated": false},
                    {"date": "2026-11-05", "hour": "BMO", "source": "FINNHUB_CALENDAR", "estimated": false,
                     "fiscal": "2026Q3", "eps_estimate": 1.2345, "revenue_estimate": 5.4e10}
                ],
                "revisions": [{"read_day": "2026-10-25", "eps_estimate": 1.2}, {"read_day": "2026-11-01", "eps_estimate": 1.2345, "revenue_estimate": 5.4e10}],
                "reported": [{"period": "2026-07-31", "actual": 1.1, "estimate": 1.0, "surprise_pct": 10.0}],
                "reported_at_ns": read_at
            }}
        }),
    );
    let (value, why, file) = earnings::read(root, &nvda, EARNINGS_NOW_NS);
    assert!(why.is_null());
    assert_eq!(file.status.code(), "OK");
    // New York's day (11-03): the passed 11-02 event is not the next one; 11-05 is two days on.
    assert_eq!(value["today"], "2026-11-03");
    assert_eq!(value["next"]["date"], "2026-11-05");
    assert_eq!(value["next"]["days"], 2);
    assert_eq!(value["next"]["hour"], "BMO");
    assert_eq!(value["next"]["hour_text"], "장전");
    assert_eq!(value["next"]["estimated"], false);
    assert_eq!(value["next"]["fiscal"], "2026Q3");
    assert_eq!(value["next"]["eps_estimate"], 1.2345);
    assert_eq!(value["next"]["revenue_estimate"], 5.4e10);
    assert!(value["next"]["detail"].is_null());
    assert_eq!(
        value["next"]["detail_blank_reason"]["code"],
        "NOT_APPLICABLE"
    );
    assert_eq!(value["upcoming"].as_array().unwrap().len(), 1);
    assert_eq!(value["revisions"][0]["read_day"], "2026-10-25");
    assert!(value["revisions"][0]["revenue_estimate_blank_reason"].is_object());
    assert_eq!(value["reported"][0]["surprise_pct"], 10.0);
    assert_eq!(value["stale"], false);
    assert!(
        stock_host::surface_http::blank::reasonless_nulls(&value).is_empty(),
        "{value}"
    );
    // Through the route's read the same row stands beside the consensus.
    let (consensus, _) = overview::read(root, &fx.names, &nvda, Section::Consensus).unwrap();
    assert_eq!(consensus["earnings_events"]["next"]["date"], "2026-11-05");
    assert!(consensus.get("earnings_events_blank_reason").is_none());

    // A name the file does not hold, and a read older than the file's staleness.
    let other = analysis::instrument(Some("US"), Some("AAPL")).unwrap();
    let (value, why, file) = earnings::read(root, &other, EARNINGS_NOW_NS);
    assert!(value.is_null());
    assert_eq!(why["code"], "UNJUDGEABLE");
    assert!(why["text"].as_str().unwrap().contains("AAPL 없음"));
    assert_eq!(file.status.code(), "OK");
    let (value, _, _) = earnings::read(root, &nvda, read_at + 11 * DAY);
    assert_eq!(value["stale"], true);
    // Every event passed: no next, with why.
    let (value, _, _) = earnings::read(root, &nvda, EARNINGS_NOW_NS + 5 * DAY);
    assert!(value["next"].is_null());
    assert_eq!(value["next_blank_reason"]["code"], "NOT_APPLICABLE");

    // KR: Seoul's day (11-04), an estimated periodic-report day without a consensus.
    store_earnings(
        root,
        "KR",
        &json!({
            "schema": "earnings_events.v1", "market": "KR", "produced_at_ns": EARNINGS_NOW_NS - HOUR,
            "stale_after_days": 3, "sources": [],
            "instruments": {"005930": {
                "symbol": "005930", "read_day": "2026-11-04", "read_at_ns": EARNINGS_NOW_NS - HOUR,
                "events": [{"date": "2026-11-14", "hour": "UNKNOWN", "source": "KR_PERIODIC_PATTERN", "estimated": true,
                            "detail": "분기보고서"}]
            }}
        }),
    );
    let (value, why, _) = earnings::read(root, &kr_samsung(), EARNINGS_NOW_NS);
    assert!(why.is_null());
    assert_eq!(value["today"], "2026-11-04");
    assert_eq!(value["next"]["days"], 10);
    assert_eq!(value["next"]["estimated"], true);
    assert_eq!(value["next"]["hour_text"], "시각 미정");
    assert!(value["next"]["eps_estimate"].is_null());
    assert!(
        value["next"]["eps_estimate_blank_reason"]["text"]
            .as_str()
            .unwrap()
            .contains("KR_PERIODIC_PATTERN")
    );
    assert!(value["reported"].as_array().unwrap().is_empty());
    assert!(value["reported_at"].is_null());
    assert!(
        stock_host::surface_http::blank::reasonless_nulls(&value).is_empty(),
        "{value}"
    );

    // A file of another schema says so (UNREADABLE), never an empty schedule.
    store_earnings(
        root,
        "KR",
        &json!({"schema": "earnings_events.v0", "market": "KR"}),
    );
    let (value, why, file) = earnings::read(root, &kr_samsung(), EARNINGS_NOW_NS);
    assert!(value.is_null());
    assert_eq!(why["code"], "ERROR");
    assert_eq!(file.status.code(), "UNREADABLE");
}

#[test]
fn v18_business_comparisons_flow_through_consensus_with_unchanged_original_bytes() {
    let fx = fixture("company-business-consensus");
    let root = fx.repo.root();
    let case: Value = serde_json::from_str(include_str!(
        "fixtures/analysis/sources/company_business_surface_case.json"
    ))
    .unwrap();
    let inst = analysis::instrument(Some("US"), Some("FIX")).unwrap();
    store_analysis(root, "US", case["analysis_document"].to_string());
    let path = root.join("data/state/company_research_advice/US_FIX.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let bytes = serde_json::to_vec(&case["research_document"]).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    let (data, files) = overview::read(root, &fx.names, &inst, Section::Consensus).unwrap();
    let mut expected = case["surface_document"].clone();
    expected["matches_current_deep_analysis"] = json!(true);
    // The original values (the surface adds SB-52 reasons beside the blanks).
    assert_eq!(bare(&data["body"]["macro_review"]), bare(&expected));
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(
        files
            .iter()
            .find(|f| f.name == "company_research_advice")
            .unwrap()
            .status
            .code(),
        "OK"
    );
    // A stored research row claiming comparable values without the retained arithmetic is withheld.
    let mut damaged = case["research_document"].clone();
    damaged["macro_review"]["company_inputs"]["business_comparison"]["rows"][0]["yoy_pct"] =
        json!(900);
    std::fs::write(&path, serde_json::to_vec(&damaged).unwrap()).unwrap();
    let (data, _) = overview::read(root, &fx.names, &inst, Section::Consensus).unwrap();
    assert_eq!(data["body"]["macro_review"]["status"], "NOT_READY");
    assert!(
        data["body"]["macro_review"]
            .get("business_comparison")
            .is_none()
    );
}

#[test]
fn company_macro_research_cache_is_read_through_the_consensus_route_and_never_rejoined() {
    let fx = fixture("company-macro-research");
    let root = fx.repo.root();
    let cases: Value = serde_json::from_str(include_str!(
        "fixtures/analysis/sources/company_macro_research_cases.json"
    ))
    .unwrap();
    let case = &cases["cases"][0];
    let inst = analysis::instrument(Some("US"), Some("FIX")).unwrap();
    store_analysis(root, "US", case["analysis_document"].to_string());
    let path = root.join("data/state/company_research_advice/US_FIX.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let original = serde_json::to_vec(&case["research_document"]).unwrap();
    std::fs::write(&path, &original).unwrap();
    let (data, files) = overview::read(root, &fx.names, &inst, Section::Consensus).unwrap();
    assert_eq!(
        bare(&data["body"]["macro_review"]),
        bare(&case["surface_document"])
    );
    assert_eq!(std::fs::read(&path).unwrap(), original);
    let source = files
        .iter()
        .find(|f| f.name == "company_research_advice")
        .unwrap();
    assert_eq!(source.status.code(), "OK");
    assert!(source.mtime.is_some());
    assert!(data["body"]["macro_review"].get("fact_sheet").is_none());
    let mut damaged = case["research_document"].clone();
    damaged["fact_sheet"]["identity"]["name"] = json!("tampered");
    let bytes = serde_json::to_vec(&damaged).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    let (data, files) = overview::read(root, &fx.names, &inst, Section::Consensus).unwrap();
    assert_eq!(data["body"]["macro_review"]["status"], "NOT_READY");
    assert!(data["body"]["macro_review"]["macro_review"].is_null());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(
        files
            .iter()
            .find(|f| f.name == "company_research_advice")
            .unwrap()
            .status
            .code(),
        "UNREADABLE"
    );
    let (data, _) = overview::read(root, &fx.names, &kr_samsung(), Section::Consensus).unwrap();
    assert_eq!(data["body"]["macro_review"]["status"], "NOT_GENERATED");
}

#[test]
fn research_history_preserves_private_macro_and_reference_inputs_only_in_archive() {
    use analysis::research_history::{self, Query};
    use stock_analysis::artifacts;
    let repo = legacy_repo::LegacyRepo::empty("research-history-private-macro-input");
    let root = repo.root();
    let case: Value = serde_json::from_str(include_str!(
        "fixtures/analysis/sources/company_macro_knowledge_registration_case.json"
    ))
    .unwrap();
    let original = case["research_document"].clone();
    let lake = root.join("data/lake/analysis");
    let now = local("2026-10-02", 12, 0, 0);
    let row = artifacts::artifact_row(
        original.to_string(),
        "KR",
        "005930",
        "COMPANY_RESEARCH",
        "GENERATED_BEFORE_PUBLICATION",
        "fixture",
        now,
    )
    .unwrap();
    let sha = row.document_sha256.clone();
    artifacts::put(&lake, vec![row], now).unwrap();
    let inst = analysis::instrument(Some("KR"), Some("005930")).unwrap();
    let (data, _) = research_history::read(
        root,
        &inst,
        &Query::parse(&[("revision".into(), sha.clone())]).unwrap(),
    )
    .unwrap();
    assert!(
        data["selected"]["advice"]
            .get("macro_input_receipt")
            .is_none()
    );
    let public: Value =
        serde_json::from_str(data["selected"]["public_document"].as_str().unwrap()).unwrap();
    assert!(public.get("macro_input_receipt").is_none());
    assert!(public.get("knowledge_input_receipt").is_none());
    assert!(
        !public.to_string().contains("latest_events")
            && !public.to_string().contains("registration_capture")
    );
    assert!(
        data["selected"]["advice"]
            .get("knowledge_input_receipt")
            .is_none()
    );
    assert_eq!(
        data["selected"]["macro_review"]["status"],
        "CAPTURED_RESEARCH_INPUT"
    );
    assert_eq!(
        data["selected"]["macro_review"]["reference_selection"]["registration"]["unconfirmed_count"],
        3
    );
    let retained = artifacts::history(&lake, "KR", "005930", None, None).unwrap();
    assert_eq!(retained.len(), 1);
    assert_eq!(retained[0].document_sha256, sha);
    assert_eq!(
        serde_json::from_str::<Value>(&retained[0].document).unwrap(),
        original
    );
}

fn install_research_history(root: &Path) -> Vec<String> {
    use stock_analysis::artifacts;
    let cases: Value = serde_json::from_str(include_str!(
        "fixtures/analysis/sources/company_macro_research_cases.json"
    ))
    .unwrap();
    let lake = root.join("data/lake/analysis");
    cases["cases"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(i, case)| {
            let now = local("2026-10-02", 12, 0, 0) + i as i64;
            let row = artifacts::artifact_row(
                case["research_document"].to_string(),
                "US",
                "FIX",
                "COMPANY_RESEARCH",
                "GENERATED_BEFORE_PUBLICATION",
                "fixture",
                now,
            )
            .unwrap();
            let sha = row.document_sha256.clone();
            artifacts::put(&lake, vec![row], now).unwrap();
            sha
        })
        .collect()
}

#[test]
fn research_history_keeps_pinned_originals_without_current_analysis_and_has_exact_page_counts() {
    use analysis::research_history::{self, Query};
    use stock_host::surface_http::envelope::{Effort, Published};
    let repo = legacy_repo::LegacyRepo::empty("research-history");
    let root = repo.root();
    let inst = analysis::instrument(Some("US"), Some("FIX")).unwrap();
    let hashes = install_research_history(root);
    let read = |pairs: Vec<(String, String)>| {
        research_history::read(root, &inst, &Query::parse(&pairs).unwrap()).unwrap()
    };
    let (index, index_files) = read(vec![("limit".into(), "1".into())]);
    assert_eq!(
        (
            index["total"].as_u64(),
            index["shown"].as_u64(),
            index["remaining"].as_u64()
        ),
        (Some(2), Some(1), Some(1))
    );
    assert_eq!(index["records"][0]["document_sha256"], hashes[1]);
    let (page, _) = read(vec![
        ("limit".into(), "1".into()),
        ("offset".into(), "1".into()),
    ]);
    assert_eq!(page["records"][0]["document_sha256"], hashes[0]);
    assert!(page["next_offset"].is_null());
    assert_eq!(page["skipped"], 1);
    let (before, _) = read(vec![("as_of_ns".into(), "0".into())]);
    assert_eq!(before["total"], 0);
    let (selected, selected_files) = read(vec![("revision".into(), hashes[0].clone())]);
    assert_eq!(selected["selected"]["record"]["document_sha256"], hashes[0]);
    assert_eq!(
        selected["selected"]["macro_review"]["status"],
        "CAPTURED_RESEARCH_INPUT"
    );
    assert!(selected["selected"]["macro_review"]["matches_current_deep_analysis"].is_null());
    for key in ["fact_sheet", "macro_review", "source_fingerprint"] {
        assert!(selected["selected"]["advice"].get(key).is_none());
    }
    // `public_document` is the captured public fields as written; the structured `advice` beside
    // it is the same document with SB-52 reasons beside its blanks.
    let original: Value =
        serde_json::from_str(selected["selected"]["public_document"].as_str().unwrap()).unwrap();
    assert_eq!(bare(&original), bare(&selected["selected"]["advice"]));
    assert_eq!(selected["as_of_scope"], research_history::CAPTURE_SCOPE);
    let envelope = |data, files: Vec<_>| {
        let published = Published::build_kind(
            "LEGACY_IMPORT",
            analysis::COMPANY_RESEARCH_HISTORY,
            &data,
            &files,
            local("2026-10-02", 12, 1, 0) / 1000,
            String::new(),
            Effort::Dynamic,
        );
        serde_json::from_slice::<Value>(&published.body).unwrap()
    };
    let (full_index, full_files) = read(vec![]);
    let (other_selected, other_files) = read(vec![("revision".into(), hashes[1].clone())]);
    // The model's own data (the envelope's `source.files[].mtime` is the envelope's).
    for (name, data) in [
        ("index", &full_index),
        ("page_one", &index),
        ("selected", &selected),
        ("selected_other", &other_selected),
    ] {
        reasoned(&format!("company_research_history {name}"), data);
    }
    golden(
        "company_research_history",
        &json!({"index": envelope(full_index, full_files), "page_one": envelope(index.clone(), index_files),
            "selected": envelope(selected.clone(), selected_files), "selected_other": envelope(other_selected, other_files)}),
    );
    // A damaged current cache and a corrupt DEEP head are independent of the pinned archive.
    let current = root.join("data/state/company_research_advice/US_FIX.json");
    std::fs::create_dir_all(current.parent().unwrap()).unwrap();
    std::fs::write(&current, "{bad current cache").unwrap();
    let deep = root.join(overview::relative_path(&inst));
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("CURRENT"), "bad current head").unwrap();
    assert_eq!(
        read(vec![("revision".into(), hashes[0].clone())]).0,
        selected
    );
    assert_eq!(std::fs::read(&current).unwrap(), b"{bad current cache");
    assert!(matches!(
        research_history::read(
            root,
            &inst,
            &Query::parse(&[("revision".into(), "0".repeat(64))]).unwrap()
        ),
        Err(stock_host::surface_http::runtime::Refused::NotFound(_))
    ));
    for (key, value) in [
        ("limit", "0"),
        ("limit", "101"),
        ("as_of_ns", "-1"),
        ("as_of_ns", "00"),
        ("as_of_ns", "01790932800000000000"),
        ("as_of_ns", "9223372036854775808"),
        ("revision", "latest"),
        ("offset", "-1"),
        ("offset", "9007199254740992"),
    ] {
        assert!(Query::parse(&[(key.into(), value.into())]).is_err());
    }
    let artifact = stock_analysis::artifacts::history(
        &root.join("data/lake/analysis"),
        "US",
        "FIX",
        None,
        None,
    )
    .unwrap()[0]
        .clone();
    let partition = stock_lake::layout::partition_dir(
        &root.join("data/lake/analysis"),
        stock_analysis::artifacts::SPEC.dataset,
        &stock_analysis::artifacts::partition(&artifact).unwrap(),
    )
    .unwrap();
    std::fs::write(partition.join("CURRENT"), "corrupt").unwrap();
    assert!(matches!(
        research_history::read(root, &inst, &Query::parse(&[]).unwrap()),
        Err(stock_host::surface_http::runtime::Refused::Unavailable(_))
    ));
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
    assert_eq!(
        reads.intraday().rows(),
        3,
        "only the two instruments' rows are kept"
    );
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
        [
            "2026-08-27",
            "269500",
            "273500",
            "268500",
            "272500",
            2200,
            "597000000",
            "HEALTHY"
        ],
        [
            "2026-09-01",
            "274500",
            "277500",
            "273500",
            "276500",
            2600,
            "716650000",
            "HEALTHY"
        ],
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
    // Period returns (G5, 2026-10-14): the last close 112 900 against the closes 5·21·63·126 sessions
    // back (series bars 124 · 108 · 66 · 3); 252 sessions is beyond the 130 bars, so `y1` is null with its reason.
    let pr = &o["period_returns"];
    assert_eq!(pr["w1"], json!(0.44), "{pr}");
    assert_eq!(pr["m1"], json!(1.9), "{pr}");
    assert_eq!(pr["m3"], json!(5.91), "{pr}");
    assert_eq!(pr["m6"], json!(12.56), "{pr}");
    assert!(
        pr["y1"].is_null() && !pr["y1_blank_reason"].is_null(),
        "{pr}"
    );
    assert!(
        o["range_52w"]["blank_reason"]
            .as_str()
            .unwrap()
            .contains("252")
    );
}

/// The chart's zone list (STR-24) widens the old single swing lines without
/// moving them: on a 10 % triangle wave (period 40, lows 98 500 · highs
/// 111 000) the first support zone's floor is the swing support and the first
/// resistance zone's ceiling the swing resistance. Every swing low joins one
/// zone (`[98 500, 99 500]` — wick 1 000 inside 0.25–0.5 × ATR 2 500), touched
/// four times (bars 0–2, 38–42, 78–82, 118–119; the last run is still going,
/// so the latest reaction is the exit at bar 83).
#[test]
fn chart_zones_keep_the_swing_lines_as_their_edges() {
    let repo = legacy_repo::LegacyRepo::empty("analysis-zones");
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    let mut rows = kr_series("005930", 120, usize::MAX);
    for (i, (label, row)) in rows.iter_mut().enumerate() {
        let phase = i64::try_from(i % 40).unwrap();
        let close = 100_000 + if phase < 20 { phase } else { 40 - phase } * 500;
        *row = kr_row("005930", label, close, 1_000);
    }
    let first_day = rows[0].0.clone();
    install_series(&lake, rows);
    let reads = analysis::InstrumentReads::new(root);
    warm(&reads, root);

    let (data, _) = chart::read_tf(&reads, &kr_samsung(), chart::Tf::D1, 731, false).unwrap();
    let o = &data["overlays"];
    let zones = &o["zones"];
    assert!(
        zones["rule_version"]
            .as_str()
            .unwrap()
            .starts_with("sr-zones.")
    );
    assert_eq!(zones["level_sources"], "D1_ASOF_PRIOR_MA_TRENDLINE");
    assert_eq!(zones["per_side"], 3);
    let support = &zones["supports"][0];
    let resistance = &zones["resistances"][0];
    assert_eq!(support["lo"], o["swings"]["support"], "{zones:#}");
    assert_eq!(resistance["hi"], o["swings"]["resistance"], "{zones:#}");
    assert_eq!(support["lo"], "98500");
    assert_eq!(support["hi"], "99500");
    assert_eq!(support["state"], "ACTIVE");
    assert_eq!(support["role"], "SUPPORT");
    assert_eq!(support["rank"], 1);
    assert_eq!(support["created_at"], first_day.as_str());
    assert!(support["confirm_lag_bars"].as_u64().unwrap() >= 3);
    assert_eq!(support["touches"], 4);
    assert_eq!(support["last_reaction"]["direction"], "UP");
    assert_eq!(support["pivots"].as_array().unwrap().len(), 3);
    assert!(
        support["sources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s == "swing_low")
    );
    assert_eq!(resistance["lo"], "110000");
    assert_eq!(resistance["state"], "ACTIVE");
    assert_eq!(zones["broken"], json!([]));
    assert!(zones["supports"].as_array().unwrap().len() <= 3);
    assert!(zones["resistances"].as_array().unwrap().len() <= 3);
}

/// The observe-only structure overlay (DAT-25) on the same triangle wave:
/// every peak prints the same high 111 000 and every trough the same low
/// 98 500, and no close ever gets beyond them — equal highs (peaks 20/60/100)
/// and equal lows (troughs 40/80), no break, no sweep, and no order block.
/// The equal levels attach to the zones in a separate evidence list; the
/// zones' own sources stay the swing pivots and key levels.
#[test]
fn chart_structure_is_observe_only_evidence_beside_the_zones() {
    let repo = legacy_repo::LegacyRepo::empty("analysis-structure");
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    let mut rows = kr_series("005930", 120, usize::MAX);
    for (i, (label, row)) in rows.iter_mut().enumerate() {
        let phase = i64::try_from(i % 40).unwrap();
        let close = 100_000 + if phase < 20 { phase } else { 40 - phase } * 500;
        *row = kr_row("005930", label, close, 1_000);
    }
    install_series(&lake, rows);
    let reads = analysis::InstrumentReads::new(root);
    warm(&reads, root);

    let (data, _) = chart::read_tf(&reads, &kr_samsung(), chart::Tf::D1, 731, false).unwrap();
    let o = &data["overlays"];
    let s = &o["structure"];
    assert!(
        s["rule_version"]
            .as_str()
            .unwrap()
            .starts_with("market-structure."),
        "{s:#}"
    );
    assert_eq!(s["role"], "OBSERVE_ONLY");
    assert!(s["blank_reason"].is_null(), "{s:#}");
    assert_eq!(s["higher_tf"], "W1");
    assert!(
        o["rules"]["structure"]
            .as_str()
            .unwrap()
            .contains("관측 전용")
    );
    assert_eq!(s["breaks"], json!([]));
    assert_eq!(s["sweeps"], json!([]));
    assert_eq!(s["order_blocks"], json!([]));
    let equal = s["equal_levels"].as_array().unwrap();
    let of = |t: &str| -> Vec<&Value> { equal.iter().filter(|e| e["type"] == t).collect() };
    assert_eq!(of("EQH").len(), 2, "{s:#}");
    assert_eq!(of("EQL").len(), 1, "{s:#}");
    for e in of("EQH") {
        assert_eq!((&e["lo"], &e["hi"]), (&json!("111000"), &json!("111000")));
        assert!(e["taken_at"].is_null());
    }
    assert_eq!(of("EQL")[0]["lo"], "98500");

    let zones = &o["zones"];
    let evidence = s["zone_evidence"].as_array().unwrap();
    let sources_of = |zone: &Value| -> Vec<String> {
        evidence
            .iter()
            .find(|e| e["zone_id"] == zone["id"])
            .map(|e| {
                e["sources"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().to_string())
                    .collect()
            })
            .unwrap_or_default()
    };
    let support = &zones["supports"][0];
    let resistance = &zones["resistances"][0];
    assert!(
        sources_of(support).contains(&"equal_lows".to_string()),
        "{s:#}"
    );
    assert!(
        sources_of(resistance).contains(&"equal_highs".to_string()),
        "{s:#}"
    );
    for zone in [support, resistance] {
        assert!(
            zone["sources"]
                .as_array()
                .unwrap()
                .iter()
                .all(|v| !v.as_str().unwrap().starts_with("equal_")),
            "the zone's own sources are untouched: {zone:#}"
        );
    }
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
    assert_eq!(data["row_complete"][n - 1], false);
    assert!(data["overlays"]["change_pct"][n - 1].is_null());
    let before = data["overlays"].clone();
    assert_eq!(before["input_basis"]["completed_count"], n - 1);
    assert_eq!(
        before["input_basis"]["excluded"].as_array().unwrap().len(),
        1
    );
    assert_eq!(before["input_basis"]["analysis_link"], "NOT_LINKED");
    // The forming candle remains visible, but cannot poison any overlay or
    // the completed numerical input fingerprint (including last/support).
    let mut poison = bars.last().unwrap().clone();
    poison.open = 90_000_000;
    poison.high = 90_000_000;
    poison.low = 90_000_000;
    poison.close = 90_000_000;
    poison.volume = 900_000_000;
    store.write(None, None, &[poison]).unwrap();
    let (after, _) = chart::read_tf(&reads, &kr_samsung(), chart::Tf::M1, 100, true).unwrap();
    assert_eq!(after["rows"][n - 1][5], "90000000");
    assert_ne!(
        before["input_basis"]["input_sha256"],
        after["overlays"]["input_basis"]["input_sha256"]
    );
    assert_eq!(
        before["input_basis"]["completed_sha256"],
        after["overlays"]["input_basis"]["completed_sha256"]
    );
    for key in [
        "ma",
        "bollinger",
        "change_pct",
        "volume_profile",
        "swings",
        "range_52w",
    ] {
        assert_eq!(before[key], after["overlays"][key], "{key}");
    }
    // Five-minute bars keep the session of their first minute.
    let (m5, _) = chart::read_tf(&reads, &kr_samsung(), chart::Tf::M5, 100, true).unwrap();
    let sessions: Vec<&str> = m5["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap())
        .collect();
    assert!(sessions.ends_with(&["PRE", "REGULAR", "REGULAR", "AFTER"]));
    // Every fixture M5 group has fewer than five slots: completed M1 rows
    // alone do not make completed M5 windows.
    assert_eq!(m5["overlays"]["input_basis"]["status"], "NOT_READY");
    assert_eq!(m5["overlays"]["input_basis"]["completed_count"], 0);
    drop(store);
}

/// The extended-session minutes the backfill stores apart (`bars_ext`) join
/// the regular minutes with `ext=1` — each labelled by its start (pre-market
/// before the open, after-market from it), `LAKE`, with its source's volume
/// basis and quality — and stay out with `ext=0`. The 16:00 closing-cross
/// minute is regular; a US minute-history row written under the old blanket
/// `DEGRADED` is served at the quality its values earn.
#[test]
fn intraday_reads_the_extended_minutes_the_backfill_stored_apart() {
    use stock_domain::arrow_schema::Timeframe;
    use stock_domain::lake::BARS_EXT_DATASET;

    let repo = legacy_repo::LegacyRepo::empty("analysis-bars-ext");
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    let day = "2026-10-02";
    let minute = |h: u32, m: u32, volume: i64| {
        let ts = local(day, h, m, -4);
        BarRow {
            instrument_id: "NVDA".to_string(),
            market: "US".to_string(),
            ts_ns: ts,
            open: 1_800_000,
            high: 1_810_000,
            low: 1_790_000,
            close: 1_805_000,
            price_scale: 4,
            volume,
            turnover: Some(1_800_000 * volume),
            pit_available_at_ns: ts + 61 * NS,
            quality: "DEGRADED".to_string(),
            source_id: "kis_overseas_minute".to_string(),
            revision: 0,
            ingested_at_ns: Some(ts + 62 * NS),
        }
    };
    let partition = format!("market=US/tf=M1/date={day}");
    commit(
        &lake,
        &partition,
        vec![minute(15, 59, 501_129), minute(16, 0, 7_981_514)],
    );
    let mut extended = vec![minute(8, 0, 1_200), minute(16, 1, 1_313)];
    extended.sort_by_key(BarRow::key);
    LakeWriter::for_dataset(&lake, "fixture-analysis", BARS_EXT_DATASET, Timeframe::M1)
        .commit(&CommitUnit {
            partition: partition.clone(),
            rows: extended,
            source_revisions: Vec::new(),
        })
        .unwrap();
    // The REST tape's minutes of the day (`bars_rest_ext`, bucketed): 16:01
    // again (the backfill's stays) and 16:02, which only the tape has.
    let rest = |h: u32, m: u32, volume: i64| BarRow {
        source_id: "kis-rest".to_string(),
        quality: "HEALTHY".to_string(),
        ..minute(h, m, volume)
    };
    LakeWriter::for_dataset(
        &lake,
        "fixture-analysis",
        stock_lake::schema::BARS_REST_EXT_DATASET,
        Timeframe::M1,
    )
    .commit(&CommitUnit {
        partition: format!("{partition}/bucket=03"),
        rows: vec![rest(16, 1, 999), rest(16, 2, 908)],
        source_revisions: Vec::new(),
    })
    .unwrap();
    let reads = analysis::InstrumentReads::new(root);
    let column = |data: &Value, key: &str| -> Vec<String> {
        data[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect()
    };
    let cells = |data: &Value, index: usize| -> Vec<String> {
        data["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r[index].as_str().unwrap().to_string())
            .collect()
    };

    let (data, files) = chart::read_tf(&reads, &us_nvda(), chart::Tf::M1, 100, false).unwrap();
    assert_eq!(cells(&data, 1), ["15:59", "16:00"]);
    assert_eq!(column(&data, "sessions"), ["REGULAR", "REGULAR"]);
    assert_eq!(
        cells(&data, 8),
        ["HEALTHY", "HEALTHY"],
        "re-derived, not the old label"
    );
    assert_eq!(
        column(&data, "row_volume_basis"),
        ["EXCHANGE_PRINTS_ONLY", "EXCHANGE_PRINTS_ONLY"]
    );
    assert_eq!(data["extended"]["lake_rows"], 0);
    assert_eq!(data["extended"]["rest_rows"], 0);
    assert!(!files.iter().any(|f| f.name == "lake_bars_ext_m1"));

    let (data, files) = chart::read_tf(&reads, &us_nvda(), chart::Tf::M1, 100, true).unwrap();
    assert_eq!(
        cells(&data, 1),
        ["08:00", "15:59", "16:00", "16:01", "16:02"]
    );
    assert_eq!(
        column(&data, "sessions"),
        ["PRE", "REGULAR", "REGULAR", "AFTER", "AFTER"]
    );
    assert_eq!(column(&data, "row_sources"), ["LAKE"; 5]);
    assert_eq!(cells(&data, 8), ["HEALTHY"; 5]);
    // 16:01 is the backfill's (1,313), 16:02 the tape's.
    let volumes: Vec<i64> = data["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row[6].as_i64().unwrap())
        .collect();
    assert_eq!(volumes[3..], [1_313, 908]);
    assert_eq!(data["extended"]["lake_rows"], 2);
    assert_eq!(data["extended"]["rest_rows"], 1);
    assert_eq!(
        data["volume_bases"],
        json!([{"code": "EXCHANGE_PRINTS_ONLY", "text": "거래소 체결만(장외 제외)"}])
    );
    assert!(
        data["months_read"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d == &format!("bars_ext/date={day}"))
    );
    assert!(
        files
            .iter()
            .any(|f| f.name == "lake_bars_ext_m1" && f.status.code() == "OK")
    );
    assert!(
        files
            .iter()
            .any(|f| f.name == "lake_bars_rest_ext_m1" && f.status.code() == "OK")
    );
}

/// ⑩ (정민님 2026-10-13): the collector's regular-session REST tape (`bars_rest`) fills the minutes
/// the lake's `bars` does not hold — a desk-shown or searched instrument's — labelled `LAKE_REST`,
/// counted in `rest_rows`; a minute `bars` holds stays the lake's, with or without `ext`.
#[test]
fn intraday_reads_the_rest_tape_where_the_lake_has_no_minute() {
    use stock_domain::arrow_schema::Timeframe;

    let repo = legacy_repo::LegacyRepo::empty("analysis-bars-rest");
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    let day = "2026-10-02";
    let minute = |h: u32, m: u32, volume: i64, source: &str| {
        let ts = local(day, h, m, -4);
        BarRow {
            instrument_id: "NVDA".to_string(),
            market: "US".to_string(),
            ts_ns: ts,
            open: 1_800_000,
            high: 1_810_000,
            low: 1_790_000,
            close: 1_805_000,
            price_scale: 4,
            volume,
            turnover: Some(1_800_000 * volume),
            pit_available_at_ns: ts + 61 * NS,
            quality: "HEALTHY".to_string(),
            source_id: source.to_string(),
            revision: 0,
            ingested_at_ns: Some(ts + 62 * NS),
        }
    };
    let partition = format!("market=US/tf=M1/date={day}");
    commit(
        &lake,
        &partition,
        vec![minute(15, 59, 501_129, "kis_overseas_minute")],
    );
    LakeWriter::for_dataset(
        &lake,
        "fixture-analysis",
        stock_lake::schema::BARS_REST_DATASET,
        Timeframe::M1,
    )
    .commit(&CommitUnit {
        partition: format!("{partition}/bucket=03"),
        rows: vec![
            minute(15, 58, 4_200, "kis-rest"),
            minute(15, 59, 999, "kis-rest"),
        ],
        source_revisions: Vec::new(),
    })
    .unwrap();
    let reads = analysis::InstrumentReads::new(root);
    for ext in [false, true] {
        let (data, files) = chart::read_tf(&reads, &us_nvda(), chart::Tf::M1, 100, ext).unwrap();
        let sources: Vec<&str> = data["row_sources"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(sources, ["LAKE_REST", "LAKE"], "ext={ext}: {data}");
        // The regular tape's minute is a regular minute, not after-market.
        let sessions: Vec<&str> = data["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(sessions, ["REGULAR", "REGULAR"], "ext={ext}");
        let volumes: Vec<i64> = data["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row[6].as_i64().unwrap())
            .collect();
        // 15:59 is the lake's (501,129), 15:58 only the tape's.
        assert_eq!(volumes, [4_200, 501_129]);
        assert_eq!(data["rest_rows"], 1);
        assert!(
            files
                .iter()
                .any(|f| f.name == "lake_bars_rest_m1" && f.status.code() == "OK"),
            "{files:?}"
        );
    }
}

/// 2026-10-30 (a cold instrument's first minute chart): read through a reader that already read
/// another instrument of the same generations — their files kept, so no `CURRENT` or manifest is
/// read again, the partitions read on several threads, one instrument's pages decoded — the answer
/// is the one a fresh reader gives: every row and revision, session, source, quality, the
/// `extended` and `rest_rows` counts, `months_read`, `unread`, the source files. A new generation
/// of a partition (a revised and an added minute) is read again, for the instrument held and for
/// the other.
#[test]
fn a_cold_minute_chart_is_the_answer_a_fresh_reader_gives() {
    use stock_domain::arrow_schema::Timeframe;
    use stock_domain::lake::BARS_EXT_DATASET;
    use stock_lake::schema::{BARS_REST_DATASET, BARS_REST_EXT_DATASET};

    let repo = legacy_repo::LegacyRepo::empty("analysis-cold-minutes");
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    let minute = |symbol: &str, day: &str, (h, m): (u32, u32), volume: i64, source: &str| {
        let ts = local(day, h, m, -4);
        BarRow {
            instrument_id: symbol.to_string(),
            market: "US".to_string(),
            ts_ns: ts,
            open: 1_800_000,
            high: 1_810_000,
            low: 1_790_000,
            close: 1_800_000 + i64::from(m) * 100,
            price_scale: 4,
            volume,
            turnover: Some(1_800_000 * volume),
            pit_available_at_ns: ts + 61 * NS,
            quality: "HEALTHY".to_string(),
            source_id: source.to_string(),
            revision: 0,
            ingested_at_ns: Some(ts + 62 * NS),
        }
    };
    let write = |dataset: &'static str, partition: String, mut rows: Vec<BarRow>| {
        rows.sort_by_key(BarRow::key);
        LakeWriter::for_dataset(&lake, "fixture-analysis", dataset, Timeframe::M1)
            .commit(&CommitUnit {
                partition,
                rows,
                source_revisions: Vec::new(),
            })
            .unwrap();
    };
    const BACKFILL: &str = "kis_overseas_minute";
    const TAPE: &str = "kis-rest";
    let days = ["2026-10-01", "2026-10-02"];
    for day in days {
        let partition = format!("market=US/tf=M1/date={day}");
        let mut regular = Vec::new();
        for m in 30..35 {
            regular.push(minute("NVDA", day, (9, m), 1_000 + i64::from(m), BACKFILL));
        }
        for m in 30..33 {
            regular.push(minute("AMD", day, (9, m), 2_000 + i64::from(m), BACKFILL));
        }
        regular.push(minute("MSFT", day, (9, 30), 3_000, BACKFILL));
        commit(&lake, &partition, regular);
        write(
            BARS_EXT_DATASET,
            partition.clone(),
            vec![
                minute("NVDA", day, (8, 0), 11, BACKFILL),
                minute("NVDA", day, (16, 5), 12, BACKFILL),
                minute("AMD", day, (8, 1), 21, BACKFILL),
                minute("AMD", day, (16, 6), 22, BACKFILL),
            ],
        );
        // The tape's buckets: 09:34 of NVDA is the backfill's too (the backfill's stays).
        write(
            BARS_REST_DATASET,
            format!("{partition}/bucket=00"),
            vec![minute("MSFT", day, (9, 35), 3_100, TAPE)],
        );
        write(
            BARS_REST_DATASET,
            format!("{partition}/bucket=03"),
            vec![
                minute("NVDA", day, (9, 34), 9_999, TAPE),
                minute("NVDA", day, (9, 35), 1_035, TAPE),
            ],
        );
        write(
            BARS_REST_DATASET,
            format!("{partition}/bucket=07"),
            vec![
                minute("AMD", day, (9, 33), 2_033, TAPE),
                minute("AMD", day, (9, 34), 2_034, TAPE),
            ],
        );
        // 16:05 of NVDA is the backfill's too (the backfill's stays).
        write(
            BARS_REST_EXT_DATASET,
            format!("{partition}/bucket=03"),
            vec![
                minute("NVDA", day, (16, 5), 99, TAPE),
                minute("NVDA", day, (16, 7), 13, TAPE),
            ],
        );
        write(
            BARS_REST_EXT_DATASET,
            format!("{partition}/bucket=07"),
            vec![minute("AMD", day, (16, 8), 23, TAPE)],
        );
    }
    let nvda = us_nvda();
    let amd = analysis::instrument(Some("US"), Some("AMD")).unwrap();
    let shared = analysis::InstrumentReads::new(root);
    let same_as_fresh = |inst: &Instrument, ext: bool| -> Value {
        let (data, files) = chart::read_tf(&shared, inst, chart::Tf::M1, 100, ext).unwrap();
        let fresh = analysis::InstrumentReads::new(root);
        let (expected, expected_files) =
            chart::read_tf(&fresh, inst, chart::Tf::M1, 100, ext).unwrap();
        assert_eq!(data, expected, "{} ext={ext}", inst.symbol);
        assert_eq!(files, expected_files, "{} ext={ext}", inst.symbol);
        data
    };
    let minutes = |data: &Value| -> Vec<(String, String, i64, String)> {
        data["rows"]
            .as_array()
            .unwrap()
            .iter()
            .zip(data["row_sources"].as_array().unwrap())
            .map(|(row, source)| {
                (
                    row[0].as_str().unwrap().to_string(),
                    row[1].as_str().unwrap().to_string(),
                    row[6].as_i64().unwrap(),
                    source.as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    let day_of = |day: &str, rows: &[(&str, i64, &str)]| -> Vec<(String, String, i64, String)> {
        rows.iter()
            .map(|(hm, volume, source)| {
                (
                    day.to_string(),
                    (*hm).to_string(),
                    *volume,
                    (*source).to_string(),
                )
            })
            .collect()
    };

    let nvda_ext = same_as_fresh(&nvda, true);
    let amd_ext = same_as_fresh(&amd, true);
    let amd_day = |day: &str| {
        day_of(
            day,
            &[
                ("08:01", 21, "LAKE"),
                ("09:30", 2_030, "LAKE"),
                ("09:31", 2_031, "LAKE"),
                ("09:32", 2_032, "LAKE"),
                ("09:33", 2_033, "LAKE_REST"),
                ("09:34", 2_034, "LAKE_REST"),
                ("16:06", 22, "LAKE"),
                ("16:08", 23, "LAKE"),
            ],
        )
    };
    assert_eq!(
        minutes(&amd_ext),
        [amd_day(days[0]), amd_day(days[1])].concat()
    );
    assert_eq!(amd_ext["extended"]["lake_rows"], 4);
    assert_eq!(amd_ext["extended"]["rest_rows"], 2);
    assert_eq!(amd_ext["rest_rows"], 4);
    assert_eq!(amd_ext["unread"], json!([]));
    let read_days: Vec<&str> = amd_ext["months_read"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d.as_str().unwrap())
        .collect();
    assert_eq!(
        read_days,
        [
            "date=2026-10-02",
            "date=2026-10-01",
            "bars_rest/date=2026-10-02",
            "bars_rest/date=2026-10-01",
            "bars_ext/date=2026-10-02",
            "bars_ext/date=2026-10-01",
            "bars_rest_ext/date=2026-10-02",
            "bars_rest_ext/date=2026-10-01",
        ]
    );
    let nvda_day = |day: &str| {
        day_of(
            day,
            &[
                ("08:00", 11, "LAKE"),
                ("09:30", 1_030, "LAKE"),
                ("09:31", 1_031, "LAKE"),
                ("09:32", 1_032, "LAKE"),
                ("09:33", 1_033, "LAKE"),
                ("09:34", 1_034, "LAKE"),
                ("09:35", 1_035, "LAKE_REST"),
                ("16:05", 12, "LAKE"),
                ("16:07", 13, "LAKE"),
            ],
        )
    };
    assert_eq!(
        minutes(&nvda_ext),
        [nvda_day(days[0]), nvda_day(days[1])].concat()
    );
    same_as_fresh(&nvda, false);
    let amd_regular = same_as_fresh(&amd, false);
    assert_eq!(amd_regular["rows"].as_array().unwrap().len(), 10);
    assert_eq!(amd_regular["extended"]["lake_rows"], 0);
    assert_eq!(amd_regular["rest_rows"], 4);

    // New generations: the tape revises AMD's 09:34 and adds 09:35; the backfill revises its
    // 09:32 (a new revision of the label wins).
    let partition = format!("market=US/tf=M1/date={}", days[1]);
    write(
        BARS_REST_DATASET,
        format!("{partition}/bucket=07"),
        vec![
            minute("AMD", days[1], (9, 34), 7_034, TAPE),
            minute("AMD", days[1], (9, 35), 2_035, TAPE),
        ],
    );
    commit(
        &lake,
        &partition,
        vec![minute("AMD", days[1], (9, 32), 7_032, BACKFILL)],
    );
    let amd_after = same_as_fresh(&amd, true);
    let mut expected = amd_day(days[0]);
    expected.extend(day_of(
        days[1],
        &[
            ("08:01", 21, "LAKE"),
            ("09:30", 2_030, "LAKE"),
            ("09:31", 2_031, "LAKE"),
            ("09:32", 7_032, "LAKE"),
            ("09:33", 2_033, "LAKE_REST"),
            ("09:34", 7_034, "LAKE_REST"),
            ("09:35", 2_035, "LAKE_REST"),
            ("16:06", 22, "LAKE"),
            ("16:08", 23, "LAKE"),
        ],
    ));
    assert_eq!(minutes(&amd_after), expected);
    assert_eq!(amd_after["rest_rows"], 5);
    let nvda_after = same_as_fresh(&nvda, true);
    assert_eq!(minutes(&nvda_after), minutes(&nvda_ext));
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
    let history_hashes = install_research_history(fx.repo.root());
    let (status, history) = get(
        addr,
        "/api/v1/instrument/research/history?market=US&symbol=FIX",
    )
    .await;
    assert_eq!(status, 200, "{history}");
    assert_eq!(history["schema"], analysis::COMPANY_RESEARCH_HISTORY);
    assert_eq!(history["data"]["total"], 2);
    let (status, pinned) = get(
        addr,
        &format!(
            "/api/v1/instrument/research/history?market=US&symbol=FIX&revision={}",
            history_hashes[0]
        ),
    )
    .await;
    assert_eq!(status, 200, "{pinned}");
    assert_eq!(
        pinned["data"]["selected"]["record"]["document_sha256"],
        history_hashes[0]
    );
    assert!(pinned["data"]["selected"]["macro_review"]["matches_current_deep_analysis"].is_null());
    let (status, _) = get(
        addr,
        &format!(
            "/api/v1/instrument/research/history?market=US&symbol=FIX&revision={}",
            "0".repeat(64)
        ),
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = get(
        addr,
        "/api/v1/instrument/research/history?market=US&symbol=FIX&limit=101",
    )
    .await;
    assert_eq!(status, 422);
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
    let (status, body) = get(
        addr,
        "/api/v1/instrument/chart?market=KR&symbol=005930&tf=W1",
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["tf"], "W1");
    assert_eq!(body["data"]["basis"], "DAILY_BARS_ROLLED_UP");
    let (status, body) = get(
        addr,
        "/api/v1/instrument/chart?market=KR&symbol=005930&tf=MN1",
    )
    .await;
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
        shares_basis: None,
        shares_as_of: None,
        equity_as_of: None,
        fiscal_month: None,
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
        statements: Default::default(),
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
    // P-01 reads the page's layered document (lead 6e 10-14): the drawer's valuation is the
    // stage-1 one the page shows, never the deep document's own, and the layer is a source.
    {
        let mut materializer = Materializer::new(
            root,
            Arc::new(Hub::default()),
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
        let (drawer, drawer_files) = quick::read(&store, &kr_samsung(), ANALYSIS_NOW_US).unwrap();
        let page = &data["body"]["valuation"]["value"];
        let header = &drawer["header"]["valuation"]["value"];
        // The page's valuation is stage 1's (`merge_deep`), so agreeing is not the deep one twice.
        assert!(
            page["fundamentals_revision"]
                .as_str()
                .is_some_and(|r| r.starts_with("valuation_inputs:")),
            "{page}"
        );
        let keys = [
            "per",
            "pbr",
            "eps",
            "bps",
            "per_basis",
            "pbr_basis",
            "fundamentals_revision",
        ];
        for key in keys {
            assert_eq!(header[key], page[key], "{key}: drawer {header} page {page}");
        }
        assert!(
            drawer_files
                .iter()
                .any(|f| f.name == "analysis_universe" && f.status.code() == "OK")
        );
    }
    // A deep analysis with no stage 1 (US has no snapshot here) states no valuation of its own:
    // stage 1 is the only producer (8f `read::deep_alone`), and the empty block says so.
    let (us, _) = overview::read(root, &fx.names, &us_nvda(), Section::Overview).unwrap();
    let valuation = &us["body"]["valuation"];
    assert_eq!(valuation["value"], Value::Null, "{valuation}");
    assert!(
        valuation["blank_reason"]
            .as_str()
            .is_some_and(|why| why.contains("밸류에이션은 1단만 내고")),
        "{valuation}"
    );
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
    // A checksum-valid generation with an invalid original receipt is UNREADABLE, not absent.
    let mut bad = stock_analysis::compute::compute(&inputs).unwrap();
    let table = stock_analysis::table::Table::new(bad.universe.schema().as_ref().clone());
    use stock_analysis::table::Cell;
    let rows: Vec<_> = ["005930", "000660"]
        .iter()
        .map(|symbol| {
            let mut row = table.row();
            for (name, cell) in [
                ("instrument_id", Cell::Str((*symbol).into())),
                ("market", Cell::Str("KR".into())),
                ("as_of_date", Cell::Date(day)),
                ("pit_cutoff_ns", Cell::I64(inputs.computed_at_ns)),
                ("computed_at_ns", Cell::I64(inputs.computed_at_ns)),
                (
                    "rule_version",
                    Cell::Str(stock_analysis::COMPUTE_RULE_VERSION.into()),
                ),
                ("bar_count", Cell::I32(0)),
                ("fundamentals_periods", Cell::I32(0)),
                ("valuation_input_receipt", Cell::Str("{}".into())),
                ("valuation_input_sha256", Cell::Str("0".repeat(64))),
            ] {
                table.set(&mut row, name, cell).unwrap();
            }
            for field in table
                .schema()
                .fields()
                .iter()
                .filter(|f| f.name().ends_with("_health"))
            {
                table
                    .set(&mut row, field.name(), Cell::Str("EMPTY".into()))
                    .unwrap();
            }
            row
        })
        .collect();
    bad.universe = table.batch(&rows).unwrap();
    stock_analysis::compute::commit_outputs(&lake, "KR", bad, &[]).unwrap();
    let (unreadable, files) = overview::read(root, &fx.names, &absent, Section::Overview).unwrap();
    let source = files
        .iter()
        .find(|f| f.name == "analysis_universe")
        .unwrap();
    assert_eq!(source.status.code(), "UNREADABLE");
    assert!(
        source
            .blank_reason
            .as_deref()
            .is_some_and(|s| s.contains("hash mismatch"))
    );
    assert!(
        unreadable["blank_reason"]
            .as_str()
            .is_some_and(|s| s.contains("1단 분석 근거"))
    );
    let (retained_deep, files) =
        overview::read(root, &fx.names, &kr_samsung(), Section::Overview).unwrap();
    assert!(
        retained_deep["body"]["latest_disclosures"]
            .as_array()
            .is_some_and(|d| !d.is_empty())
    );
    assert!(
        files
            .iter()
            .any(|f| f.name == "analysis_universe" && f.status.code() == "UNREADABLE")
    );
}

// ── the chart's own statistics on the price basis (DAT-13) ──────────────────

/// 130 KR sessions of `symbol` from 2026-03-02, close 100 000 + 100·i, split 2:1 at session
/// [`SPLIT_AT`]: from there every print halves (exactly — the closes are even) and the volume
/// doubles. A close ratio of ½ is a price break under the KRX ±30 % limit.
const SPLIT_AT: usize = 70;

fn split_series(symbol: &str) -> Vec<(String, BarRow)> {
    kr_series(symbol, 130, usize::MAX)
        .into_iter()
        .enumerate()
        .map(|(i, (day, mut row))| {
            if i >= SPLIT_AT {
                row.open /= 2;
                row.high /= 2;
                row.low /= 2;
                row.close /= 2;
                row.volume *= 2;
            }
            (day, row)
        })
        .collect()
}

/// The ledger of the split below `lake`: the symbol master listing `symbol` under a minted KR
/// id, and the `corporate_actions` row of that id (2:1, ex on `ex_day`, public and received a
/// week before) — or, `elsewhere`, the same row of an id no ticker of the lake prints as.
fn commit_split_ledger(lake: &Path, symbol: &str, ex_day: &str, elsewhere: bool) {
    commit_split_ledger_with(lake, symbol, ex_day, elsewhere, None);
}

/// [`commit_split_ledger`] plus, with `factorless = Some(day)`, a second action of the same id
/// that its source flagged `CONFLICTED` (a 1:5 reverse split, ex on `day`, known a week before;
/// a split row without its ratio is refused at write): the resolution produces no factor
/// (`FactorStatus::Conflicted`), so the view cuts there (`ACTION_WITHOUT_FACTOR`).
fn commit_split_ledger_with(
    lake: &Path,
    symbol: &str,
    ex_day: &str,
    elsewhere: bool,
    factorless: Option<&str>,
) {
    use stock_domain::canonical::{CorporateActionRow, corporate_actions_batch};
    use stock_domain::market::MarketId;
    use stock_lake::commit::{CommitRequest, commit_partition};
    use stock_symbol::arrow_io::{self, CommitLedger};
    use stock_symbol::{Alias, EventKind, ListingEvent, NewListingEvent, SymbolMaster, Venue};

    let listed_ns = local("2025-01-02", 9, 0, 9);
    let mut master = SymbolMaster::new();
    let listed = master
        .mint(MarketId::Kr, "chart-basis", "chart-basis-rev")
        .expect("mint");
    let other = master
        .mint(MarketId::Kr, "chart-basis", "chart-basis-rev")
        .expect("mint");
    let listing = ListingEvent::new(NewListingEvent {
        event_id: format!("krx-{symbol}"),
        revision: 0,
        kind: EventKind::Listed,
        instrument: listed.clone(),
        provider_id: "kis".into(),
        alias: Alias::Venue {
            venue: Venue::Krx,
            provider_symbol: symbol.into(),
        },
        valid_from_ns: listed_ns,
        valid_to_ns: None,
        source_id: "symbol-master-fixture".into(),
        source_revision: "universe-1".into(),
        occurred_at_ns: listed_ns,
        available_at_ns: listed_ns,
        ingested_at_ns: listed_ns,
        supersedes: None,
    })
    .expect("listing");
    arrow_io::commit(&CommitLedger {
        root: lake,
        market: MarketId::Kr,
        period: "2025",
        events: &[listing],
        writer_id: "chart-basis",
        source_revisions: &[stock_symbol::id_scheme_marker("canonical")],
        expected_prev: 0,
    })
    .expect("the symbol master");
    let ex = stock_analysis::time::parse_date(ex_day).expect("ex day");
    let known_ns = local(ex_day, 9, 0, 9) - 7 * DAY;
    let id = if elsewhere { &other } else { &listed };
    let row = CorporateActionRow {
        action_row_id: "dart_ds005:chart-basis:SPLIT:r0",
        action_id: "dart_ds005:chart-basis",
        record_kind: "RAW_EVENT",
        instrument_id: id.as_str(),
        action_kind: "SPLIT",
        ex_date: Some(ex),
        record_date: None,
        pay_date: None,
        ratio_num: Some(2),
        ratio_den: Some(1),
        cash_amount_raw: None,
        cash_amount_scale: None,
        currency: None,
        announced_at_ns: None,
        effective_at_ns: None,
        available_at_ns: Some(known_ns),
        available_date: None,
        availability_policy: "EXACT",
        ingested_at_ns: known_ns,
        factor_price_num: None,
        factor_price_den: None,
        factor_qty_num: None,
        factor_qty_den: None,
        factor_policy_version: None,
        derived_from_action_id: None,
        source_id: "dart_ds005",
        source_revision: "dart_ds005:chart-basis:0",
        revision: 0,
        supersedes: None,
        quality: "HEALTHY",
    };
    let mut rows = vec![row];
    if let Some(day) = factorless {
        let ex = stock_analysis::time::parse_date(day).expect("ex day");
        let known_ns = local(day, 9, 0, 9) - 7 * DAY;
        rows.push(CorporateActionRow {
            action_row_id: "dart_ds005:chart-basis-nofactor:REVERSE_SPLIT:r0",
            action_id: "dart_ds005:chart-basis-nofactor",
            action_kind: "REVERSE_SPLIT",
            ex_date: Some(ex),
            ratio_num: Some(1),
            ratio_den: Some(5),
            quality: "CONFLICTED",
            available_at_ns: Some(known_ns),
            ingested_at_ns: known_ns,
            source_revision: "dart_ds005:chart-basis-nofactor:0",
            ..rows[0].clone()
        });
    }
    commit_partition(&CommitRequest {
        root: lake,
        dataset: "corporate_actions",
        partition: "market=KR/period=2026",
        batches: &[corporate_actions_batch(&rows).expect("batch")],
        schema_version: stock_lake::schema::CORPORATE_ACTIONS_V1,
        key_columns: &["action_row_id"],
        expected_prev: 0,
        writer_id: "chart-basis",
        source_revisions: &["fixture".to_string()],
        heartbeat_rows: None,
    })
    .expect("the corporate action");
}

/// The daily chart's `edge_stats` overlay of the split series in a fresh repository whose
/// lake holds `ledger` (`None`: no `corporate_actions` dataset; `Some(elsewhere)`).
fn split_edge(tag: &str, ledger: Option<bool>) -> Value {
    let repo = legacy_repo::LegacyRepo::empty(tag);
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    let rows = split_series("005930");
    let ex_day = rows[SPLIT_AT].0.clone();
    install_series(&lake, rows);
    if let Some(elsewhere) = ledger {
        commit_split_ledger(&lake, "005930", &ex_day, elsewhere);
    }
    daily_edge(root, &lake)
}

/// The daily chart's `edge_stats` overlay of `005930` once the month index is warm.
fn daily_edge(root: &Path, lake: &Path) -> Value {
    daily_chart(root, lake, chart::Tf::D1)["overlays"]["edge_stats"].clone()
}

/// The chart's own MEA-16 statistics read the instrument's price basis, the market
/// cross-section's: with the split's row in the lake the series is one segment across the
/// ex-date and `self.price_basis` names the factor; without a ledger — or with rows that reach
/// another instrument — the overlay is the stored bars' (two segments, a `PRICE_BREAK` cut),
/// byte for byte the same. The zones stay the drawn bars': identical either way.
#[test]
fn chart_edge_reads_the_instruments_price_basis() {
    let without = split_edge("edge-basis-none", None);
    let elsewhere = split_edge("edge-basis-elsewhere", Some(true));
    let with = split_edge("edge-basis-split", Some(false));

    assert_eq!(without["self"]["segments"], 2, "{:#}", without["self"]);
    assert_eq!(without["self"]["cuts"][0]["reason"], "PRICE_BREAK");
    assert!(without["self"].get("price_basis").is_none());
    assert_eq!(
        serde_json::to_vec(&elsewhere).unwrap(),
        serde_json::to_vec(&without).unwrap(),
        "rows that reach no lane change nothing"
    );

    assert_eq!(with["self"]["segments"], 1, "{:#}", with["self"]);
    assert_eq!(with["self"]["cuts"], json!([]));
    let basis = &with["self"]["price_basis"];
    assert_eq!(basis["policy"], "BACK_ADJUSTED", "{basis:#}");
    assert_eq!(basis["factors_applied"], 1);
    assert_eq!(basis["cuts"], 0);
    assert!(
        basis["factor_revision"]
            .as_str()
            .is_some_and(|r| r.starts_with("adj1:"))
    );
    assert_eq!(basis["blank_reason"], Value::Null);
    // The zones are the drawn bars' — since 2026-10-10 the view's, not the stored prints'
    // (`chart_serves_the_split_lane_on_its_back_adjusted_view` pins them against the lane
    // stored already adjusted).
    assert_ne!(with["zones"], without["zones"]);
    assert_eq!(with["market"], without["market"]);
}

/// The split series of [`split_edge`] whose months before the ex-date's are a provider's
/// adjusted history (a `stock-migrate` generation: `legacy-chart-series:` lineage, `source_id`
/// `legacy_kis_adjusted`, prices already halved and volume doubled) received — with
/// `fetched_on_ex_day` — on the ex-date at 11:00, or else each session at 16:05; the ex-date's
/// month and after the exchange's prints; the split's row in the ledger.
fn imported_edge(tag: &str, fetched_on_ex_day: bool) -> Value {
    let repo = legacy_repo::LegacyRepo::empty(tag);
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    let rows = split_series("005930");
    let ex_day = rows[SPLIT_AT].0.clone();
    install_imported(&lake, rows, &ex_day, fetched_on_ex_day);
    commit_split_ledger(&lake, "005930", &ex_day, false);
    daily_edge(root, &lake)
}

/// The split series `rows` below `lake` as [`imported_edge`] lays it out: the months before
/// `ex_day`'s a provider's adjusted history (`legacy-chart-series:` lineage, prices halved,
/// volume doubled), the rest the exchange's prints.
fn install_imported(
    lake: &Path,
    rows: Vec<(String, BarRow)>,
    ex_day: &str,
    fetched_on_ex_day: bool,
) {
    let ex_month = ex_day[..7].to_string();
    let fetched = local(ex_day, 11, 0, 9);
    let mut months: std::collections::BTreeMap<String, Vec<BarRow>> = Default::default();
    for (day, mut row) in rows {
        if day[..7] < *ex_month {
            row.open /= 2;
            row.high /= 2;
            row.low /= 2;
            row.close /= 2;
            row.volume *= 2;
            row.source_id = "legacy_kis_adjusted".into();
            if fetched_on_ex_day {
                row.pit_available_at_ns = fetched;
                row.ingested_at_ns = Some(fetched + NS);
            }
        }
        months.entry(day[..7].to_string()).or_default().push(row);
    }
    for (month, mut rows) in months {
        rows.sort_by_key(BarRow::key);
        let mut lineage = vec!["id-scheme:raw".to_string()];
        if month < ex_month {
            lineage.push("legacy-chart-series:005930".into());
        }
        LakeWriter::new(lake, "fixture-analysis")
            .commit(&CommitUnit {
                partition: format!("market=KR/tf=D1/period={month}"),
                rows,
                source_revisions: lineage,
            })
            .unwrap();
    }
}

/// DAT-13c's receipt-day horizon on the chart's own statistics: a provider's history fetched on
/// the ex-date already carries the split, so it is on the new basis — one segment, no cut, the
/// series the split's prints with the factor read (`self` as in
/// [`chart_edge_reads_the_instruments_price_basis`]). Taken as received each session it is
/// adjusted only through its last bar, the factor applies to it again and the series breaks
/// where the exchange's prints begin.
#[test]
fn chart_edge_reads_an_imported_history_through_the_day_it_was_received() {
    let split = split_edge("edge-basis-split-ref", Some(false));
    let fetched = imported_edge("edge-basis-imported", true);
    let each_day = imported_edge("edge-basis-imported-daily", false);

    assert_eq!(fetched["self"]["segments"], 1, "{:#}", fetched["self"]);
    assert_eq!(fetched["self"]["cuts"], json!([]));
    assert_eq!(fetched["self"]["groups"], split["self"]["groups"]);
    assert_eq!(fetched["self"]["bars"], split["self"]["bars"]);

    assert_eq!(each_day["self"]["segments"], 2, "{:#}", each_day["self"]);
}

// ── the chart is the DAT-13 view (2026-10-10 split / seam anomaly) ──────────

/// The optional warm over `symbol` of `market` below the repo `root` (FIX-1025 E12: it keeps
/// the chart's setups judgement ahead of a request).
fn prepare(root: &Path, market: &str, symbol: &str) {
    let _ = stock_host::surface_http::prepared::main(
        [
            "--repo-root",
            root.to_str().unwrap(),
            "--market",
            market,
            "--symbols",
            symbol,
        ]
        .map(String::from),
    );
}

/// `answer` with its setups' `prepared` note (the batch's instants) left out — what the chart
/// served before the setups were the batch's; the values are the batch's, judged on the same
/// bars (the digest).
fn without_prepared_note(mut answer: Value) -> Value {
    if let Some(setups) = answer
        .pointer_mut("/overlays/setups")
        .and_then(Value::as_object_mut)
    {
        let note = setups.remove("prepared");
        if let Some(note) = &note {
            assert!(
                (note["basis"] == "PREMARKET_BATCH" || note["basis"] == "ON_REQUEST")
                    && note.get("code").is_none(),
                "served from the kept judgement: {note}"
            );
        }
    }
    answer
}

/// The answer of `005930` at `tf` (overlays included, as the route serves it) once the month
/// index is warm, after the premarket batch kept its setups ([`prepare`]; the `prepared` note
/// left out, [`without_prepared_note`]).
fn daily_chart(root: &Path, lake: &Path, tf: chart::Tf) -> Value {
    let reads = analysis::InstrumentReads::new(root);
    prepare(root, "KR", "005930");
    for _ in 0..200 {
        reads.index().warm(lake, "KR");
        let (data, _) = chart::read_tf(&reads, &kr_samsung(), tf, 731, false).unwrap();
        if data["completeness"] == "COMPLETE" {
            return without_prepared_note(data);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("month index did not warm");
}

/// The `D1` and `W1` answers of the split series of [`split_edge`] (`ledger` as there).
fn split_chart(tag: &str, ledger: Option<bool>) -> (Value, Value) {
    let repo = legacy_repo::LegacyRepo::empty(tag);
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    let rows = split_series("005930");
    let ex_day = rows[SPLIT_AT].0.clone();
    install_series(&lake, rows);
    if let Some(elsewhere) = ledger {
        commit_split_ledger(&lake, "005930", &ex_day, elsewhere);
    }
    (
        daily_chart(root, &lake, chart::Tf::D1),
        daily_chart(root, &lake, chart::Tf::W1),
    )
}

/// What the split series is on the basis of its last bar, stored as such with no ledger: every
/// print before the ex-date halved and its volume doubled (turnover, a money amount, as
/// traded) — the series the view of [`split_chart`] must serve.
fn adjusted_reference(tag: &str) -> (Value, Value) {
    let repo = legacy_repo::LegacyRepo::empty(tag);
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    let rows: Vec<(String, BarRow)> = kr_series("005930", 130, usize::MAX)
        .into_iter()
        .map(|(day, mut row)| {
            row.open /= 2;
            row.high /= 2;
            row.low /= 2;
            row.close /= 2;
            row.volume *= 2;
            (day, row)
        })
        .collect();
    install_series(&lake, rows);
    (
        daily_chart(root, &lake, chart::Tf::D1),
        daily_chart(root, &lake, chart::Tf::W1),
    )
}

/// The imported-history lake of [`imported_edge`] (received on the ex-date), the split's row in
/// the ledger and, with `factorless = Some(i)`, an action without a factor ex on session `i`:
/// the `D1` answer.
fn imported_chart(tag: &str, factorless: Option<usize>) -> Value {
    let repo = legacy_repo::LegacyRepo::empty(tag);
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    let rows = split_series("005930");
    let ex_day = rows[SPLIT_AT].0.clone();
    let missing_day = factorless.map(|i| rows[i].0.clone());
    install_imported(&lake, rows, &ex_day, true);
    commit_split_ledger_with(&lake, "005930", &ex_day, false, missing_day.as_deref());
    daily_chart(root, &lake, chart::Tf::D1)
}

fn closes(answer: &Value) -> Vec<f64> {
    answer["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row[4].as_str().unwrap().parse::<f64>().unwrap())
        .collect()
}

/// The drawn overlays a chart answer carries (every one but the receipt and the
/// instrument's own statistics' basis note).
const DRAWN: [&str; 14] = [
    "ma",
    "ema",
    "rsi",
    "macd",
    "bollinger",
    "change_pct",
    "volume_profile",
    "vwap",
    "avwap",
    "swings",
    "zones",
    "structure",
    "patterns",
    "range_52w",
];

/// A split whose factor the ledger holds is served on the view (§7 of the 2026-10-10 split
/// research): the candles, the volume, the weekly roll-up and every drawn overlay of the split
/// lane are exactly those of the same lane stored already on its last bar's basis — no cliff on
/// the ex-date (stored: ×0.5); `applied_actions[]` names the factor. A lane no ledger row
/// reaches is the stored rows (`RAW_NO_ACTION`) and states its price break as a cut.
#[test]
fn chart_serves_the_split_lane_on_its_back_adjusted_view() {
    let (with, with_w1) = split_chart("chart-view-split", Some(false));
    let (without, _) = split_chart("chart-view-none", None);
    let (reference, reference_w1) = adjusted_reference("chart-view-reference");

    // Stored: the cliff, stated as a cut, the overlays as they always were.
    let raw = closes(&without);
    assert!((raw[SPLIT_AT] / raw[SPLIT_AT - 1] - 0.5).abs() < 0.01);
    assert_eq!(without["price_basis"]["code"], "RAW_NO_ACTION");
    assert_eq!(without["factor_revision"], Value::Null);
    assert_eq!(without["applied_actions"], json!([]));
    let ex_day = without["rows"][SPLIT_AT][0].clone();
    assert_eq!(
        without["cuts"].as_array().unwrap().len(),
        1,
        "{}",
        without["cuts"]
    );
    assert_eq!(without["cuts"][0]["trade_date"], ex_day);
    assert_eq!(without["cuts"][0]["reason"], "UNEXPLAINED_BREAK");
    assert_eq!(without["price_basis"]["overlay_from"], Value::Null);
    assert_eq!(
        without["overlays"]["input_basis"]["before_price_basis_cut"],
        Value::Null
    );

    // The view: continuous, volume rescaled, the factor named.
    let basis = &with["price_basis"];
    assert_eq!(basis["code"], "BACK_ADJUSTED", "{basis:#}");
    assert_eq!(basis["policy"], "BACK_ADJUSTED");
    assert_eq!(basis["blank_reason"], Value::Null);
    assert!(basis["as_of"].is_string());
    assert_eq!(with["cuts"], json!([]));
    assert!(
        with["factor_revision"]
            .as_str()
            .is_some_and(|r| r.starts_with("adj1:"))
    );
    let applied = with["applied_actions"].as_array().unwrap();
    assert_eq!(applied.len(), 1, "{applied:?}");
    assert_eq!(applied[0]["kind"], "SPLIT");
    assert_eq!(applied[0]["ex_date"], ex_day);
    assert_eq!(applied[0]["price_factor"], "1/2");
    let served = closes(&with);
    assert!(
        served.windows(2).all(|w| (w[1] / w[0] - 1.0).abs() < 0.3),
        "a close ratio no session can produce remains: {served:?}"
    );
    assert_eq!(
        with["rows"], reference["rows"],
        "the view is the adjusted series"
    );
    assert_eq!(
        with["rows"][0][5],
        json!(2_000),
        "volume ÷ the price multiplier"
    );
    assert_eq!(without["rows"][0][5], json!(1_000));
    assert_eq!(
        with_w1["rows"], reference_w1["rows"],
        "the weekly bars roll up the view"
    );
    assert_eq!(with_w1["price_basis"]["code"], "BACK_ADJUSTED");
    for key in DRAWN {
        assert_eq!(
            with["overlays"][key], reference["overlays"][key],
            "{key} is drawn from the view"
        );
        assert_eq!(
            with_w1["overlays"][key], reference_w1["overlays"][key],
            "W1 {key}"
        );
    }
    // The instrument's own statistics: the view, one segment, the zones the drawn ones.
    let (edge, reference_edge) = (
        &with["overlays"]["edge_stats"],
        &reference["overlays"]["edge_stats"],
    );
    assert_eq!(edge["self"]["segments"], 1);
    assert_eq!(edge["self"]["groups"], reference_edge["self"]["groups"]);
    assert_eq!(edge["zones"], reference_edge["zones"]);
    assert_eq!(edge["self"]["price_basis"]["factors_applied"], 1);
}

/// The 2024-08 US / 2023-09 KR seam shape: a provider's adjusted history (received on the
/// ex-date, so it already carries the split) followed by the exchange's prints, which still
/// split on the ex-date. Stored, the lane jumps ×2 where the prints begin and ×0.5 on the
/// ex-date; served, it is the one adjusted series. An action the ledger states without a
/// factor is a cut the answer names: the overlays start after it, the edge statistics count
/// two segments, and the rows are not moved across it.
#[test]
fn chart_view_joins_a_migrated_seam_and_names_a_factorless_cut() {
    let (reference, _) = adjusted_reference("chart-seam-reference");
    let joined = imported_chart("chart-seam-joined", None);
    assert_eq!(joined["price_basis"]["code"], "BACK_ADJUSTED");
    assert_eq!(joined["price_basis"]["migrated_volume_unverified"], true);
    assert_eq!(joined["cuts"], json!([]));
    assert_eq!(joined["rows"], reference["rows"], "seam and ex-date joined");

    const MISSING_AT: usize = 110;
    let cut = imported_chart("chart-seam-factorless", Some(MISSING_AT));
    let day = cut["rows"][MISSING_AT][0].clone();
    assert_eq!(cut["price_basis"]["code"], "BACK_ADJUSTED");
    let cuts = cut["cuts"].as_array().unwrap();
    assert_eq!(cuts.len(), 1, "{cuts:?}");
    assert_eq!(cuts[0]["trade_date"], day);
    assert_eq!(cuts[0]["reason"], "ACTION_WITHOUT_FACTOR");
    assert_eq!(cuts[0]["action_kind"], "REVERSE_SPLIT");
    assert_eq!(cuts[0]["ex_date"], day);
    assert!(cuts[0]["status"].is_string() && cuts[0]["text"].is_string());
    assert_eq!(cut["price_basis"]["overlay_from"], day);
    assert_eq!(
        cut["rows"], reference["rows"],
        "no factor: nothing moves across the cut"
    );
    let overlays = &cut["overlays"];
    let before = &overlays["input_basis"]["before_price_basis_cut"];
    assert_eq!(before["count"], MISSING_AT);
    assert_eq!(before["first_on_basis_label"], day);
    let ma5 = overlays["ma"][0]["values"].as_array().unwrap();
    assert!(ma5[..MISSING_AT + 4].iter().all(Value::is_null), "{ma5:?}");
    assert!(ma5[MISSING_AT + 4].is_number());
    assert_eq!(overlays["change_pct"][MISSING_AT - 1], Value::Null);
    assert_eq!(
        overlays["volume_profile"]["blank_reason"]
            .as_str()
            .map(|s| s.contains("최소")),
        Some(true),
        "20 bars on the basis — under the profile's minimum"
    );
    assert_eq!(overlays["edge_stats"]["self"]["segments"], 2);
    assert_eq!(overlays["edge_stats"]["self"]["bars"], 130);
}

/// A lane no ledger row reaches is served exactly as before the chart became a consumer of the
/// view: the golden `chart_unaffected_split_lane` was written by the chart of f8f42b8c (before
/// the change) for the stored split series without a ledger — its rows and every overlay,
/// `edge_stats` included (the receipt `input_basis` aside: it only gained a field; the `setups`
/// overlay of WP-E, 2026-10-11, and the SB-52 `*_blank_reason` keys beside the blanks were added
/// to it — additive, the values unchanged). A ledger whose rows reach another instrument
/// changes nothing.
#[test]
fn chart_of_a_lane_no_ledger_row_reaches_is_unchanged() {
    let pick = |answer: &Value| {
        let mut overlays = answer["overlays"].clone();
        overlays.as_object_mut().unwrap().remove("input_basis");
        json!({"rows": answer["rows"], "overlays": overlays})
    };
    let (without, without_w1) = split_chart("chart-unaffected-none", None);
    let (elsewhere, elsewhere_w1) = split_chart("chart-unaffected-elsewhere", Some(true));
    let shape = json!({"D1": pick(&without), "W1_rows": without_w1["rows"]});
    golden("chart_unaffected_split_lane", &shape);
    reasoned("chart_unaffected_split_lane", &shape);
    assert_eq!(
        json!({"D1": pick(&elsewhere), "W1_rows": elsewhere_w1["rows"]}),
        shape
    );
    assert_eq!(elsewhere["price_basis"]["code"], "RAW_NO_ACTION");
}

// ── minutes on the daily view's basis ───────────────────────────────────────

/// Sessions of the split series with minutes: six before the ex-date, six from it.
const MINUTE_SESSIONS: std::ops::Range<usize> = SPLIT_AT - 6..SPLIT_AT + 6;
/// Minutes per session (09:00–09:29 KST).
const MINUTES: u32 = 30;

/// The `M1` rows of [`split_series`]'s sessions `sessions`: minute `m` of session `i` closes at
/// the session's close + 20·(m − 15), opens 20 below, high/low ±40, volume 100 — every print
/// from [`SPLIT_AT`] on halved and its volume doubled, as the exchange prints a 2:1 split
/// (`halved_before` = the prints before it halved too: the lane stored on its last bar's
/// basis). Turnover = close × volume (a split does not move it).
fn split_minutes(
    symbol: &str,
    sessions: std::ops::Range<usize>,
    halved_before: bool,
) -> Vec<(String, BarRow)> {
    let daily = kr_series(symbol, 130, usize::MAX);
    let mut out = Vec::new();
    for i in sessions {
        let (day, base) = &daily[i];
        for m in 0..MINUTES {
            let mut row = base.clone();
            row.ts_ns = local(day, 9, m, 9);
            row.close = base.close + 20 * (i64::from(m) - 15);
            row.open = row.close - 20;
            row.high = row.close + 40;
            row.low = row.close - 40;
            row.volume = 100;
            row.pit_available_at_ns = row.ts_ns + 61 * NS;
            row.ingested_at_ns = Some(row.pit_available_at_ns + NS);
            if i >= SPLIT_AT || halved_before {
                row.open /= 2;
                row.high /= 2;
                row.low /= 2;
                row.close /= 2;
                row.volume *= 2;
            }
            row.turnover = Some(row.close * row.volume);
            out.push((day.clone(), row));
        }
    }
    out
}

/// The warmer reads the price basis a daily answer needs (2026-10-11: the first US chart paid
/// 14 s for it): after `warm`, the market's ledger and every held month's lineage are in the
/// shared cache, and a daily answer is served from them — the same ledger and lineage objects
/// afterwards, nothing read again.
#[test]
fn the_warmer_reads_the_price_basis_so_the_first_daily_answer_reads_nothing_more() {
    use stock_analysis::price_basis::BasisCache;
    use stock_domain::market::MarketId;

    let repo = legacy_repo::LegacyRepo::empty("chart-basis-warm");
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    let rows = split_series("005930");
    let ex_day = rows[SPLIT_AT].0.clone();
    install_series(&lake, rows);
    commit_split_ledger(&lake, "005930", &ex_day, false);
    let reads = analysis::InstrumentReads::new(root);
    let cache = BasisCache::global();
    assert!(cache.held_ledger(&lake, MarketId::Kr).is_none());
    reads.index().warm(&lake, "KR");

    let ledger = cache
        .held_ledger(&lake, MarketId::Kr)
        .expect("ledger read by the warmer");
    let dir = lake.join("bars").join("market=KR").join("tf=D1");
    let months: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| name.starts_with("period="))
        .collect();
    assert!(months.len() > 1);
    let lineages: Vec<(u64, Arc<_>)> = months
        .iter()
        .map(|month| {
            cache
                .held_lineage(&lake, &format!("market=KR/tf=D1/{month}"))
                .unwrap_or_else(|| panic!("lineage of {month} read by the warmer"))
        })
        .collect();

    let (answer, _) = chart::read_tf(&reads, &kr_samsung(), chart::Tf::D1, 300, false).unwrap();
    assert_eq!(answer["price_basis"]["code"], "BACK_ADJUSTED");
    assert!(Arc::ptr_eq(
        &ledger,
        &cache.held_ledger(&lake, MarketId::Kr).unwrap()
    ));
    for (month, (generation, lineage)) in months.iter().zip(&lineages) {
        let (now, held) = cache
            .held_lineage(&lake, &format!("market=KR/tf=D1/{month}"))
            .unwrap();
        assert_eq!(now, *generation);
        assert!(Arc::ptr_eq(&held, lineage), "{month} read again");
    }
}

/// Concurrent cold requests of a market's price basis share one read (2026-10-29: each read the
/// same ledger, the chart's `chart_basis` 16–20 s under load): every request gets the one ledger
/// read, and every month's lineage is held once at its generation.
#[test]
fn concurrent_cold_requests_share_one_price_basis_read() {
    use stock_analysis::price_basis::BasisCache;
    use stock_domain::market::MarketId;

    let repo = legacy_repo::LegacyRepo::empty("chart-basis-herd");
    let lake = chart::lake_root(repo.root());
    std::fs::create_dir_all(&lake).unwrap();
    let rows = split_series("005930");
    let ex_day = rows[SPLIT_AT].0.clone();
    install_series(&lake, rows);
    commit_split_ledger(&lake, "005930", &ex_day, false);
    let cache = BasisCache::global();
    assert!(cache.held_ledger(&lake, MarketId::Kr).is_none());
    let barrier = std::sync::Barrier::new(8);
    let ledgers: Vec<Arc<_>> = std::thread::scope(|s| {
        let readers: Vec<_> = (0..8)
            .map(|_| {
                s.spawn(|| {
                    barrier.wait();
                    cache.ledger(&lake, MarketId::Kr).expect("ledger")
                })
            })
            .collect();
        readers
            .into_iter()
            .map(|reader| reader.join().expect("reader"))
            .collect()
    });
    let held = cache.held_ledger(&lake, MarketId::Kr).expect("held");
    assert!(
        ledgers.iter().all(|ledger| Arc::ptr_eq(ledger, &held)),
        "one ledger read, shared by every request"
    );
}

/// Commits `rows` as one `M1` partition per trading day.
fn install_minutes(lake: &Path, rows: Vec<(String, BarRow)>) {
    let mut days: std::collections::BTreeMap<String, Vec<BarRow>> = Default::default();
    for (day, row) in rows {
        days.entry(day).or_default().push(row);
    }
    for (day, rows) in days {
        commit(lake, &format!("market=KR/tf=M1/date={day}"), rows);
    }
}

/// The `tf` answer of `005930` (the newest `limit` bars) once the month index is warm.
fn minute_chart(root: &Path, lake: &Path, tf: chart::Tf, limit: usize) -> Value {
    let reads = analysis::InstrumentReads::new(root);
    reads.index().warm(lake, "KR");
    chart::read_tf(&reads, &kr_samsung(), tf, limit, false)
        .unwrap()
        .0
}

/// The `M1` and `M5` answers of the split lane with minutes around the ex-date, `ledger` as in
/// [`split_edge`].
fn split_minute_chart(tag: &str, ledger: Option<bool>) -> (Value, Value) {
    let repo = legacy_repo::LegacyRepo::empty(tag);
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    let rows = split_series("005930");
    let ex_day = rows[SPLIT_AT].0.clone();
    install_series(&lake, rows);
    install_minutes(&lake, split_minutes("005930", MINUTE_SESSIONS, false));
    if let Some(elsewhere) = ledger {
        commit_split_ledger(&lake, "005930", &ex_day, elsewhere);
    }
    (
        minute_chart(root, &lake, chart::Tf::M1, 731),
        minute_chart(root, &lake, chart::Tf::M5, 731),
    )
}

/// A lane no ledger row reaches keeps its stored minutes: the golden
/// `minute_chart_unaffected_split_lane` was written by the chart of d8ef35ee (before the minutes
/// read the daily view) for the stored split minutes without a ledger — the `M1` and derived
/// `M5` rows and every overlay (the receipt `input_basis` aside; the `setups` overlay of WP-E,
/// 2026-10-11 — blank on minutes — and the SB-52 `*_blank_reason` keys beside the blanks were
/// added to it, values unchanged). A ledger whose rows reach another instrument changes nothing.
#[test]
fn minute_chart_of_a_lane_no_ledger_row_reaches_is_unchanged() {
    let pick = |answer: &Value| {
        let mut overlays = answer["overlays"].clone();
        overlays.as_object_mut().unwrap().remove("input_basis");
        json!({"rows": answer["rows"], "row_ts": answer["row_ts"], "overlays": overlays})
    };
    let (m1, m5) = split_minute_chart("minute-unaffected-none", None);
    let (m1_elsewhere, m5_elsewhere) =
        split_minute_chart("minute-unaffected-elsewhere", Some(true));
    assert_eq!(m1["bar_count"], 12 * MINUTES);
    assert_eq!(m5["bar_count"], 12 * MINUTES / 5);
    let shape = json!({"M1": pick(&m1), "M5": pick(&m5)});
    golden("minute_chart_unaffected_split_lane", &shape);
    reasoned("minute_chart_unaffected_split_lane", &shape);
    assert_eq!(
        json!({"M1": pick(&m1_elsewhere), "M5": pick(&m5_elsewhere)}),
        shape
    );
    // The stored minutes, the daily view's statement: no row reaches the lane, and the
    // stored daily rows' price break (the ex-date) is a cut at the session's first minute.
    assert_eq!(m1["price_basis"]["code"], "RAW_NO_ACTION");
    assert_eq!(m1["applied_actions"], json!([]));
    let cuts = m1["cuts"].as_array().unwrap();
    assert_eq!(cuts.len(), 1, "{cuts:?}");
    assert_eq!(cuts[0]["reason"], "UNEXPLAINED_BREAK");
    let ex = (SPLIT_AT - MINUTE_SESSIONS.start) * MINUTES as usize;
    assert_eq!(cuts[0]["trade_date"], m1["rows"][ex][0]);
    assert_eq!(cuts[0]["row_ts"], m1["row_ts"][ex]);
    assert_eq!(m1["price_basis"]["overlay_from"], Value::Null);
}

/// Every page of `tf` (`ext` = with the extended sessions) from the newest back, `limit` bars
/// each, on one reads (as the desk asks): the pages oldest first and each answer.
fn pages(
    reads: &analysis::InstrumentReads,
    inst: &Instrument,
    tf: chart::Tf,
    limit: usize,
    ext: bool,
) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut before: Option<i64> = None;
    for _ in 0..1_000 {
        let (data, _) = chart::read_tf_page(reads, inst, tf, limit, ext, before).unwrap();
        let older = data["older_cursor"].as_i64();
        assert_eq!(data["has_older"], older.is_some(), "{}", data["has_older"]);
        assert_eq!(data["before"], json!(before));
        out.insert(0, data);
        match older {
            Some(cursor) => {
                assert!(before.is_none_or(|b| cursor < b), "the cursor moves back");
                before = Some(cursor);
            }
            None => return out,
        }
    }
    panic!("paging did not end");
}

/// The rows, `row_ts` and sessions of `pages` joined oldest first.
fn joined(pages: &[Value]) -> (Vec<Value>, Vec<i64>) {
    let mut rows = Vec::new();
    let mut stamps = Vec::new();
    for page in pages {
        rows.extend(page["rows"].as_array().cloned().unwrap_or_default());
        stamps.extend(
            page["row_ts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t.as_i64().unwrap()),
        );
    }
    (rows, stamps)
}

/// Paging (`before` = the oldest served bar's `row_ts`): the pages of `M1` and of the derived
/// `M5`, joined, are exactly the one answer that holds every bar — no bar twice, none missing
/// across the day partitions — and the oldest page says `has_older: false`. Each page's cuts
/// are the full answer's that fall on its bars. An older page is bounded by its cold partitions:
/// an instrument whose only minutes are on the oldest day is reached by pages whose cursor
/// moves to the start of the oldest day each read.
#[test]
fn minute_pages_join_into_the_whole_history() {
    let repo = legacy_repo::LegacyRepo::empty("minute-pages");
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    let rows = split_series("005930");
    let ex_day = rows[SPLIT_AT].0.clone();
    install_series(&lake, rows);
    let mut minutes = split_minutes("005930", MINUTE_SESSIONS, false);
    // A second instrument with minutes on the oldest day only.
    let oldest_day = minutes[0].0.clone();
    for (day, row) in split_minutes(
        "005930",
        MINUTE_SESSIONS.start..MINUTE_SESSIONS.start + 1,
        false,
    ) {
        minutes.push((
            day,
            BarRow {
                instrument_id: "000660".into(),
                ..row
            },
        ));
    }
    install_minutes(&lake, minutes);
    commit_split_ledger(&lake, "005930", &ex_day, false);
    let reads = analysis::InstrumentReads::new(root);
    reads.index().warm(&lake, "KR");
    let samsung = kr_samsung();

    for (tf, limit, total) in [
        (chart::Tf::M1, 50, 12 * MINUTES as usize),
        (chart::Tf::M5, 7, 12 * MINUTES as usize / 5),
    ] {
        let (whole, _) = chart::read_tf(&reads, &samsung, tf, 1_000, false).unwrap();
        assert_eq!(whole["bar_count"], total);
        assert_eq!(whole["has_older"], false);
        assert_eq!(whole["older_cursor"], Value::Null);
        assert_eq!(whole["price_basis"]["code"], "BACK_ADJUSTED");
        let paged = pages(&reads, &samsung, tf, limit, false);
        assert_eq!(paged.len(), total.div_ceil(limit), "{}", tf.code());
        let (rows, stamps) = joined(&paged);
        assert!(
            stamps.windows(2).all(|w| w[0] < w[1]),
            "ascending, no bar twice"
        );
        assert_eq!(&rows, whole["rows"].as_array().unwrap(), "{}", tf.code());
        assert_eq!(json!(stamps), whole["row_ts"]);
        assert_eq!(paged[0]["has_older"], false);
        assert!(paged[1..].iter().all(|p| p["has_older"] == true));
        // Every page is on the one view.
        for page in &paged {
            assert_eq!(page["price_basis"]["code"], "BACK_ADJUSTED");
            assert_eq!(page["factor_revision"], whole["factor_revision"]);
        }
        let paged_cuts: Vec<Value> = paged
            .iter()
            .flat_map(|p| p["cuts"].as_array().unwrap().clone())
            .collect();
        assert_eq!(json!(paged_cuts), whole["cuts"]);
    }

    // The cold budget: a fresh cache, the cursor past the newest day — the pages walk back to
    // the only day 000660 has minutes on.
    let fresh = analysis::InstrumentReads::new(root);
    fresh.index().warm(&lake, "KR");
    let hynix = analysis::instrument(Some("KR"), Some("000660")).unwrap();
    let far = local("2026-07-01", 0, 0, 9) / NS;
    let (first, _) =
        chart::read_tf_page(&fresh, &hynix, chart::Tf::M1, 100, false, Some(far)).unwrap();
    assert_eq!(
        first["rows"],
        Value::Null,
        "six cold days, no bar of it yet"
    );
    assert_eq!(first["has_older"], true);
    let cursor = first["older_cursor"].as_i64().unwrap();
    assert!(cursor < far);
    let (next, _) =
        chart::read_tf_page(&fresh, &hynix, chart::Tf::M1, 100, false, Some(cursor)).unwrap();
    assert_eq!(next["bar_count"], MINUTES);
    assert_eq!(next["rows"][0][0], oldest_day);
    assert_eq!(next["has_older"], false);

    for bad in ["0", "-5", "1.5", "x", ""] {
        assert!(chart::parse_before(Some(bad)).is_err(), "{bad}");
    }
    assert_eq!(
        chart::parse_before(Some("1760000000")).unwrap(),
        Some(1_760_000_000)
    );
    assert_eq!(chart::parse_before(None).unwrap(), None);
}

/// The extended sessions page and adjust like the regular one (`ext=1`): with the backfill's
/// pre-market minutes (`bars_ext`, 08:30–08:39 of every minute session, split from the ex-date
/// like the prints) the pages of `M1` join into the one answer, and a pre-split pre-market
/// minute is put on the view's basis (×½, volume ×2) while one from the ex-date is the print.
#[test]
fn extended_minutes_page_and_take_the_session_factor() {
    use stock_domain::arrow_schema::Timeframe;
    use stock_domain::lake::BARS_EXT_DATASET;

    let repo = legacy_repo::LegacyRepo::empty("minute-pages-ext");
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    let rows = split_series("005930");
    let ex_day = rows[SPLIT_AT].0.clone();
    install_series(&lake, rows);
    let regular = split_minutes("005930", MINUTE_SESSIONS, false);
    // The first ten minutes of each session, half an hour earlier: 08:30–08:39 (NXT PRE).
    let mut pre: std::collections::BTreeMap<String, Vec<BarRow>> = Default::default();
    for (day, row) in &regular {
        let at = (row.ts_ns - local(day, 9, 0, 9)) / (60 * NS);
        if at < 10 {
            let mut early = row.clone();
            early.ts_ns -= 30 * 60 * NS;
            early.pit_available_at_ns -= 30 * 60 * NS;
            early.ingested_at_ns = early.ingested_at_ns.map(|ns| ns - 30 * 60 * NS);
            pre.entry(day.clone()).or_default().push(early);
        }
    }
    let first_pre = pre.values().next().unwrap()[0].clone();
    let ex_pre = pre[&ex_day][0].clone();
    for (day, mut rows) in pre {
        rows.sort_by_key(BarRow::key);
        LakeWriter::for_dataset(&lake, "fixture-analysis", BARS_EXT_DATASET, Timeframe::M1)
            .commit(&CommitUnit {
                partition: format!("market=KR/tf=M1/date={day}"),
                rows,
                source_revisions: Vec::new(),
            })
            .unwrap();
    }
    install_minutes(&lake, regular);
    commit_split_ledger(&lake, "005930", &ex_day, false);
    let reads = analysis::InstrumentReads::new(root);
    reads.index().warm(&lake, "KR");
    let samsung = kr_samsung();

    let (whole, _) = chart::read_tf(&reads, &samsung, chart::Tf::M1, 1_000, true).unwrap();
    assert_eq!(whole["bar_count"], 12 * (MINUTES + 10));
    assert_eq!(whole["extended"]["lake_rows"], 12 * 10);
    assert_eq!(whole["price_basis"]["code"], "BACK_ADJUSTED");
    assert_eq!(whole["cuts"], json!([]));
    let stamp = |ts_ns: i64| json!(ts_ns / NS);
    let row_at = |answer: &Value, ts_ns: i64| {
        let i = answer["row_ts"]
            .as_array()
            .unwrap()
            .iter()
            .position(|t| *t == stamp(ts_ns))
            .unwrap();
        (answer["rows"][i].clone(), answer["sessions"][i].clone())
    };
    let (early, session) = row_at(&whole, first_pre.ts_ns);
    assert_eq!(session, "PRE");
    assert_eq!(
        early[5],
        json!((first_pre.close / 2).to_string()),
        "pre-split ×½"
    );
    assert_eq!(early[6], json!(first_pre.volume * 2));
    let (on_ex, _) = row_at(&whole, ex_pre.ts_ns);
    assert_eq!(
        on_ex[5],
        json!(ex_pre.close.to_string()),
        "from the ex-date: the print"
    );

    let paged = pages(&reads, &samsung, chart::Tf::M1, 50, true);
    let (rows, stamps) = joined(&paged);
    assert!(stamps.windows(2).all(|w| w[0] < w[1]));
    assert_eq!(&rows, whole["rows"].as_array().unwrap());
    assert_eq!(json!(stamps), whole["row_ts"]);
}

/// The minutes of the split lane `rows_of` builds (daily bars `daily`, minutes `minutes`, the
/// ledger committed by `ledger`) — the `M1` and `M5` answers.
fn minute_answers(
    tag: &str,
    daily: Vec<(String, BarRow)>,
    minutes: Vec<(String, BarRow)>,
    ledger: impl FnOnce(&Path),
) -> (Value, Value) {
    let repo = legacy_repo::LegacyRepo::empty(tag);
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    install_series(&lake, daily);
    install_minutes(&lake, minutes);
    ledger(&lake);
    (
        minute_chart(root, &lake, chart::Tf::M1, 731),
        minute_chart(root, &lake, chart::Tf::M5, 731),
    )
}

/// The split lane stored already on its last bar's basis (daily and minutes halved before the
/// ex-date, volume doubled), no ledger: what the adjusted minutes must be.
fn minute_reference(tag: &str) -> (Value, Value) {
    let daily: Vec<(String, BarRow)> = kr_series("005930", 130, usize::MAX)
        .into_iter()
        .map(|(day, mut row)| {
            row.open /= 2;
            row.high /= 2;
            row.low /= 2;
            row.close /= 2;
            row.volume *= 2;
            (day, row)
        })
        .collect();
    minute_answers(
        tag,
        daily,
        split_minutes("005930", MINUTE_SESSIONS, true),
        |_| {},
    )
}

/// A split inside the minute window, its factor in the ledger: every minute before the ex-date
/// is put on the daily view's basis by its session's multiple (×½, volume ×2, turnover as
/// traded), so the `M1` and `M5` rows and every drawn overlay are those of the lane stored on
/// its last bar's basis — no cliff at the ex-session's first minute; the minutes from the
/// ex-date (the latest segment) are the stored prints; `applied_actions[]` names the factor.
#[test]
fn minutes_are_put_on_the_daily_views_basis() {
    let (m1, m5) = minute_answers(
        "minute-view-split",
        split_series("005930"),
        split_minutes("005930", MINUTE_SESSIONS, false),
        |lake| {
            let ex_day = split_series("005930")[SPLIT_AT].0.clone();
            commit_split_ledger(lake, "005930", &ex_day, false);
        },
    );
    let (reference, reference_m5) = minute_reference("minute-view-reference");
    let stored = split_minutes("005930", MINUTE_SESSIONS, false);

    assert_eq!(
        m1["price_basis"]["code"], "BACK_ADJUSTED",
        "{}",
        m1["price_basis"]
    );
    assert_eq!(m1["cuts"], json!([]));
    assert_eq!(m1["price_basis"]["overlay_from"], Value::Null);
    assert_eq!(
        m1["rows"], reference["rows"],
        "the minutes are the adjusted lane"
    );
    assert_eq!(
        m5["rows"], reference_m5["rows"],
        "M5 groups the adjusted minutes"
    );
    let ex = (SPLIT_AT - MINUTE_SESSIONS.start) * MINUTES as usize;
    let close = |i: usize| m1["rows"][i][5].as_str().unwrap().parse::<f64>().unwrap();
    assert!(
        (close(ex) / close(ex - 1) - 1.0).abs() < 0.01,
        "no cliff at the ex-date"
    );
    // Before: ×½ and the volume doubled, the turnover as traded; from the ex-date: stored.
    assert_eq!(m1["rows"][0][6], json!(200));
    assert_eq!(m1["rows"][0][5], json!((stored[0].1.close / 2).to_string()));
    assert_eq!(
        m1["rows"][0][7],
        json!(stored[0].1.turnover.unwrap().to_string())
    );
    for (i, (_, row)) in stored.iter().enumerate().skip(ex) {
        assert_eq!(
            m1["rows"][i][5],
            json!(row.close.to_string()),
            "latest segment = prints"
        );
        assert_eq!(m1["rows"][i][6], json!(row.volume));
    }
    let applied = m1["applied_actions"].as_array().unwrap();
    assert_eq!(applied.len(), 1, "{applied:?}");
    assert_eq!(applied[0]["kind"], "SPLIT");
    assert_eq!(applied[0]["price_factor"], "1/2");
    for key in DRAWN {
        assert_eq!(m1["overlays"][key], reference["overlays"][key], "{key}");
        assert_eq!(
            m5["overlays"][key], reference_m5["overlays"][key],
            "M5 {key}"
        );
    }
}

/// A migrated provider history (received on the ex-date, so already on the split's basis) in
/// the daily lane beside the minutes' exchange prints: the daily view's multiplier of such a
/// session is one (its factor is baked in), but its minutes are prints — they take the
/// factor itself (the daily multiplier over the `RAW` policy's), and the minutes are again the
/// adjusted lane's.
#[test]
fn minutes_of_a_migrated_daily_session_take_the_factor_itself() {
    let repo = legacy_repo::LegacyRepo::empty("minute-view-imported");
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    let rows = split_series("005930");
    let ex_day = rows[SPLIT_AT].0.clone();
    // The months before the ex-date's are the provider's (one minute session — the last of
    // May — among them).
    assert!(rows[MINUTE_SESSIONS.start].0[..7] < ex_day[..7]);
    install_imported(&lake, rows, &ex_day, true);
    install_minutes(&lake, split_minutes("005930", MINUTE_SESSIONS, false));
    commit_split_ledger(&lake, "005930", &ex_day, false);
    let m1 = minute_chart(root, &lake, chart::Tf::M1, 731);
    let (reference, _) = minute_reference("minute-view-imported-reference");
    assert_eq!(
        m1["price_basis"]["code"], "BACK_ADJUSTED",
        "{}",
        m1["price_basis"]
    );
    assert_eq!(m1["price_basis"]["migrated_volume_unverified"], true);
    assert_eq!(m1["cuts"], json!([]));
    assert_eq!(m1["rows"], reference["rows"]);
}

/// Where the daily view has no factor, the minutes are not joined: an action the ledger states
/// without one (a conflicted 1:5 reverse split inside the window of a lane that never split;
/// the ledger's split row is not knowable yet) is a cut at its ex-session's first minute — the
/// rows are not moved across it, the overlays start after it. (A conflicted row within the
/// match window of the split itself leaves the split without a factor too — then the daily view
/// cuts at both, and so do the minutes.) An ex-date past the daily view's last bar (the split,
/// its session's daily bar not committed yet) is a cut too: the minutes before it stay on the
/// view's basis, the ones from it are the prints (the runner's H1 rule) — no forward factor.
#[test]
fn minutes_are_cut_where_the_daily_view_has_no_factor() {
    let day_of = |i: usize| split_series("005930")[i].0.clone();
    let missing = SPLIT_AT + 3;
    let (reference, _) = minute_reference("minute-view-factorless-reference");
    let unsplit: Vec<(String, BarRow)> = kr_series("005930", 130, usize::MAX)
        .into_iter()
        .map(|(day, mut row)| {
            row.open /= 2;
            row.high /= 2;
            row.low /= 2;
            row.close /= 2;
            row.volume *= 2;
            (day, row)
        })
        .collect();
    let (m1, _) = minute_answers(
        "minute-view-factorless",
        unsplit,
        split_minutes("005930", MINUTE_SESSIONS, true),
        |lake| {
            commit_split_ledger_with(lake, "005930", "2026-12-01", false, Some(&day_of(missing)));
        },
    );
    let at = (missing - MINUTE_SESSIONS.start) * MINUTES as usize;
    assert_eq!(m1["price_basis"]["code"], "BACK_ADJUSTED");
    let cuts = m1["cuts"].as_array().unwrap();
    assert_eq!(cuts.len(), 1, "{cuts:?}");
    assert_eq!(cuts[0]["reason"], "ACTION_WITHOUT_FACTOR");
    assert_eq!(cuts[0]["action_kind"], "REVERSE_SPLIT");
    assert_eq!(cuts[0]["trade_date"], day_of(missing));
    assert_eq!(cuts[0]["row_ts"], m1["row_ts"][at]);
    assert_eq!(m1["price_basis"]["overlay_from"], day_of(missing));
    assert_eq!(
        m1["rows"], reference["rows"],
        "no factor: nothing moves across the cut"
    );
    let ma5 = m1["overlays"]["ma"][0]["values"].as_array().unwrap();
    assert!(ma5[..at + 4].iter().all(Value::is_null));
    assert!(ma5[at + 4].is_number());
    assert_eq!(
        m1["overlays"]["input_basis"]["before_price_basis_cut"]["count"],
        at
    );

    // The daily lane ends the session before the split; the minutes run past it.
    let (h1, _) = minute_answers(
        "minute-view-after-daily",
        split_series("005930")[..SPLIT_AT].to_vec(),
        split_minutes("005930", MINUTE_SESSIONS, false),
        |lake| commit_split_ledger(lake, "005930", &day_of(SPLIT_AT), false),
    );
    let ex = (SPLIT_AT - MINUTE_SESSIONS.start) * MINUTES as usize;
    let stored = split_minutes("005930", MINUTE_SESSIONS, false);
    assert_eq!(
        h1["price_basis"]["code"], "BACK_ADJUSTED",
        "{}",
        h1["price_basis"]
    );
    assert_eq!(h1["applied_actions"], json!([]));
    let cuts = h1["cuts"].as_array().unwrap();
    assert_eq!(cuts.len(), 1, "{cuts:?}");
    assert_eq!(cuts[0]["reason"], "EX_DATE_AFTER_DAILY_VIEW");
    assert_eq!(cuts[0]["trade_date"], day_of(SPLIT_AT));
    assert_eq!(cuts[0]["row_ts"], h1["row_ts"][ex]);
    assert_eq!(h1["price_basis"]["overlay_from"], day_of(SPLIT_AT));
    for (i, (_, row)) in stored.iter().enumerate() {
        assert_eq!(
            h1["rows"][i][5],
            json!(row.close.to_string()),
            "no forward factor"
        );
    }
}

// ── daily paging ────────────────────────────────────────────────────────────

/// Sessions of the long daily lane ([`wave_lane`]).
const LONG_SESSIONS: usize = 480;

/// `n` KR sessions of `005930` on weekdays from 2024-06-03 (two years, two dozen months): close
/// 100 000 + 100·i plus a 40-session triangle wave of ±12 000 and a jitter of up to ±2 200
/// (every price even, so a 2:1 split halves it exactly) so that the swings, zones and
/// oscillators have something to draw; from session
/// `split` on every print is halved and its volume doubled (a 2:1 split, as [`split_series`]).
fn wave_lane(n: usize, split: Option<usize>) -> Vec<(String, BarRow)> {
    let mut day = NaiveDate::from_ymd_opt(2024, 6, 3).unwrap();
    let mut out = Vec::new();
    while out.len() < n {
        if day.format("%u").to_string().parse::<u32>().unwrap() <= 5 {
            let i = out.len();
            let label = day.format("%Y-%m-%d").to_string();
            let step = i64::try_from(i).unwrap();
            let phase = step % 40;
            let wave = ((if phase < 20 { phase } else { 40 - phase }) - 10) * 1_200
                + (i64::try_from(i * 37 % 23).unwrap() - 11) * 200;
            let volume = 1_000 + (step % 7) * 100;
            let mut row = kr_row("005930", &label, 100_000 + step * 100 + wave, volume);
            if split.is_some_and(|at| i >= at) {
                row.open /= 2;
                row.high /= 2;
                row.low /= 2;
                row.close /= 2;
                row.volume *= 2;
            }
            out.push((label, row));
        }
        day = day.succ_opt().unwrap();
    }
    out
}

/// The session of [`wave_lane`] the split is ex on (the third of 2026 — the ledger fixture's
/// period) and the one the factorless action of [`long_lane`] is ex on (30 sessions later).
fn long_split_at() -> (usize, usize) {
    let at = wave_lane(LONG_SESSIONS, None)
        .iter()
        .position(|(day, _)| day.as_str() >= "2026-01-05")
        .unwrap()
        + 2;
    (at, at + 30)
}

/// The long split lane below a fresh repository (the split's row in the ledger; with
/// `factorless`, the conflicted action of [`commit_split_ledger_with`] too), the month index
/// warm: the repository (kept alive) and its reads.
fn long_lane(tag: &str, factorless: bool) -> (legacy_repo::LegacyRepo, analysis::InstrumentReads) {
    let repo = legacy_repo::LegacyRepo::empty(tag);
    let root = repo.root().to_path_buf();
    let lake = chart::lake_root(&root);
    std::fs::create_dir_all(&lake).unwrap();
    let (split, cut) = long_split_at();
    let rows = wave_lane(LONG_SESSIONS, Some(split));
    let ex_day = rows[split].0.clone();
    let cut_day = rows[cut].0.clone();
    install_series(&lake, rows);
    commit_split_ledger_with(
        &lake,
        "005930",
        &ex_day,
        false,
        factorless.then_some(cut_day.as_str()),
    );
    let reads = analysis::InstrumentReads::new(&root);
    prepare(&root, "KR", "005930");
    for _ in 0..200 {
        reads.index().warm(&lake, "KR");
        let (data, _) = chart::read_tf(&reads, &kr_samsung(), chart::Tf::D1, 10, false).unwrap();
        if data["completeness"] == "COMPLETE" {
            return (repo, reads);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("month index did not warm");
}

/// A daily-grain answer without the request's instant (`price_basis.as_of`, and the one the
/// instrument's own `edge_stats` state) and the paging fields the chart gained with the daily
/// pages (`row_ts`, `before`, `has_older`, `older_cursor`, the receipt's
/// `single_set_from_index`) — what the first page was before them; a removed cell's SB-52 reason
/// goes with it.
fn first_page_shape(answer: &Value) -> Value {
    let mut out = without_prepared_note(answer.clone());
    let object = out.as_object_mut().unwrap();
    for key in [
        "row_ts",
        "before",
        "has_older",
        "older_cursor",
        "before_blank_reason",
        "older_cursor_blank_reason",
    ] {
        object.remove(key);
    }
    if let Some(receipt) = out
        .pointer_mut("/overlays/input_basis")
        .and_then(Value::as_object_mut)
    {
        receipt.remove("single_set_from_index");
    }
    for path in ["/price_basis", "/overlays/edge_stats/self/price_basis"] {
        if let Some(basis) = out.pointer_mut(path).and_then(Value::as_object_mut) {
            basis.remove("as_of");
            basis.remove("as_of_blank_reason");
        }
    }
    out
}

/// The first page (no `before`) of every daily grain is what it was before the daily pages:
/// the golden `chart_daily_first_page` was written by the chart of 65f543d6 (before the change)
/// for the long split lane — `D1` (100 of 480 sessions, the split inside), `W1` (30), `MN1`
/// (10) — and the lane with a factorless action inside the page (`D1`, the cut and the overlays
/// after it): rows, overlays, basis, cuts, actions, counts, byte for byte (the `setups`
/// overlay of WP-E, 2026-10-11, and the SB-52 `*_blank_reason` keys beside the blanks were added
/// to it — additive, the values unchanged).
#[test]
fn daily_first_page_is_unchanged_by_paging() {
    let (_repo, reads) = long_lane("daily-first-page", false);
    let (_cut_repo, cut_reads) = long_lane("daily-first-page-cut", true);
    let samsung = kr_samsung();
    let page = |reads: &analysis::InstrumentReads, tf: chart::Tf, limit: usize| {
        first_page_shape(&chart::read_tf(reads, &samsung, tf, limit, false).unwrap().0)
    };
    let shape = json!({
        "D1": page(&reads, chart::Tf::D1, 100),
        "W1": page(&reads, chart::Tf::W1, 30),
        "MN1": page(&reads, chart::Tf::MN1, 10),
        "D1_cut": page(&cut_reads, chart::Tf::D1, 100),
    });
    assert_eq!(shape["D1"]["price_basis"]["code"], "BACK_ADJUSTED");
    assert_eq!(shape["D1"]["applied_actions"].as_array().unwrap().len(), 1);
    assert_eq!(shape["D1_cut"]["cuts"].as_array().unwrap().len(), 1);
    golden("chart_daily_first_page", &shape);
    reasoned("chart_daily_first_page", &shape);
}

// ── the forming daily bar ───────────────────────────────────────────────────

/// The session after the forming-bar lane's last committed bar ([`forming_lane`] ends on
/// Monday 2026-09-28): its minutes, no daily bar of it yet.
const FORMING_DAY: &str = "2026-09-29";

/// A KR minute of `symbol` on `day` at `h:m` KST from `source`: `ohlc` as given, the turnover
/// close × volume (inside the bar's range).
fn kr_minute(
    symbol: &str,
    day: &str,
    (h, m): (u32, u32),
    (open, high, low, close): (i64, i64, i64, i64),
    volume: i64,
    source: &str,
) -> BarRow {
    let ts = local(day, h, m, 9);
    BarRow {
        instrument_id: symbol.to_string(),
        market: "KR".to_string(),
        ts_ns: ts,
        open,
        high,
        low,
        close,
        price_scale: 0,
        volume,
        turnover: Some(close * volume),
        pit_available_at_ns: ts + 61 * NS,
        quality: "HEALTHY".to_string(),
        source_id: source.to_string(),
        revision: 0,
        ingested_at_ns: Some(ts + 62 * NS),
    }
}

/// Commits `rows` as the REST tape's regular minutes (`bars_rest`) of `day`.
fn commit_rest(lake: &Path, day: &str, mut rows: Vec<BarRow>) {
    use stock_domain::arrow_schema::Timeframe;
    rows.sort_by_key(BarRow::key);
    LakeWriter::for_dataset(
        lake,
        "fixture-analysis",
        stock_lake::schema::BARS_REST_DATASET,
        Timeframe::M1,
    )
    .commit(&CommitUnit {
        partition: format!("market=KR/tf=M1/date={day}/bucket=03"),
        rows,
        source_revisions: Vec::new(),
    })
    .unwrap();
}

/// 151 KR sessions of 005930 from 2026-03-02 to Monday 2026-09-28 below a fresh repository:
/// the repository (kept alive), its lake and the series.
fn forming_lane(tag: &str) -> (legacy_repo::LegacyRepo, PathBuf, Vec<(String, BarRow)>) {
    let repo = legacy_repo::LegacyRepo::empty(tag);
    let lake = chart::lake_root(repo.root());
    std::fs::create_dir_all(&lake).unwrap();
    let series = kr_series("005930", 151, usize::MAX);
    assert_eq!(series.last().unwrap().0, "2026-09-28");
    install_series(&lake, series.clone());
    (repo, lake, series)
}

/// The `tf` answer of 005930 on `reads` once the month index is warm (the setups' `prepared`
/// note left out).
fn warm_chart(reads: &analysis::InstrumentReads, lake: &Path, tf: chart::Tf) -> Value {
    for _ in 0..200 {
        reads.index().warm(lake, "KR");
        let (data, _) = chart::read_tf(reads, &kr_samsung(), tf, 731, false).unwrap();
        if data["completeness"] == "COMPLETE" {
            return without_prepared_note(data);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("month index did not warm");
}

/// `value` without any `as_of` (the request's instant) at any depth.
fn without_as_of(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(key, _)| !key.starts_with("as_of"))
                .map(|(key, item)| (key.clone(), without_as_of(item)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(without_as_of).collect()),
        other => other.clone(),
    }
}

/// 정민님 2026-11-01 ("당일봉도 실시간으로 — 토스처럼"): a daily-grain answer ends with the
/// session whose daily bar is not committed yet, summed from its regular-session minutes — the
/// lake's `bars` (09:00–09:02), the REST tape's `bars_rest` (09:03 and the 15:30 close; its
/// 09:02 is the lake's), never another instrument's — exactly: first open, extremes, last
/// close, volume and turnover summed. It is `forming_last`, `row_complete: false`, its sources'
/// row source (`LAKE_REST`), and enters no overlay: every drawn value, the single-set overlays,
/// the instrument's own statistics, the CVD sessions and the receipt's completed input are the
/// answer's without it. The weekly and monthly bars that hold it are `forming_last`; the
/// drawer's mini chart carries it. Once the day's daily bar is committed it is that bar alone.
#[test]
fn daily_answers_end_with_the_forming_bar_until_its_day_is_committed() {
    let (repo, lake, series) = forming_lane("chart-forming-daily");
    let root = repo.root();
    let reads = analysis::InstrumentReads::new(root);
    prepare(root, "KR", "005930");
    let before = warm_chart(&reads, &lake, chart::Tf::D1);
    assert_eq!(before["bar_count"], 151);
    assert_eq!(before["forming_last"], false);
    assert_eq!(before["forming_daily"]["state"], "NOT_APPENDED");
    assert_eq!(before["forming_daily"]["reason"], "NO_MINUTES");
    assert!(
        before["row_sources"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s == "LAKE")
    );

    commit(
        &lake,
        &format!("market=KR/tf=M1/date={FORMING_DAY}"),
        vec![
            kr_minute(
                "005930",
                FORMING_DAY,
                (9, 0),
                (110_000, 110_500, 109_800, 110_200),
                10,
                "kis_domestic_minute_history",
            ),
            kr_minute(
                "005930",
                FORMING_DAY,
                (9, 1),
                (110_200, 111_000, 110_100, 110_900),
                20,
                "kis_domestic_minute_history",
            ),
            kr_minute(
                "005930",
                FORMING_DAY,
                (9, 2),
                (110_900, 110_950, 110_300, 110_400),
                30,
                "kis_domestic_minute_history",
            ),
            kr_minute(
                "000660",
                FORMING_DAY,
                (9, 0),
                (1, 900_000, 1, 500_000),
                99_999,
                "kis_domestic_minute_history",
            ),
        ],
    );
    commit_rest(
        &lake,
        FORMING_DAY,
        vec![
            // The lake holds 09:02: the tape's stays out.
            kr_minute(
                "005930",
                FORMING_DAY,
                (9, 2),
                (1, 900_000, 1, 500_000),
                7_777,
                "kis-rest",
            ),
            kr_minute(
                "005930",
                FORMING_DAY,
                (9, 3),
                (110_400, 110_600, 109_500, 110_000),
                40,
                "kis-rest",
            ),
            kr_minute(
                "005930",
                FORMING_DAY,
                (15, 30),
                (110_000, 110_100, 110_000, 110_050),
                50,
                "kis-rest",
            ),
        ],
    );
    let after = warm_chart(&reads, &lake, chart::Tf::D1);
    reasoned("chart_forming_daily", &after);
    let n = 151;
    assert_eq!(after["bar_count"], n + 1);
    let rows = after["rows"].as_array().unwrap();
    eprintln!(
        "forming D1 excerpt: {}",
        json!({
            "rows_tail": &rows[n - 1..],
            "row_sources_tail": &after["row_sources"].as_array().unwrap()[n - 1..],
            "row_complete_tail": &after["row_complete"].as_array().unwrap()[n - 1..],
            "forming_last": after["forming_last"],
            "forming_daily": after["forming_daily"],
        })
    );
    assert_eq!(
        rows[n],
        json!([
            FORMING_DAY,
            "110000",
            "111000",
            "109500",
            "110050",
            150,
            "16534500",
            "HEALTHY"
        ])
    );
    assert_eq!(&rows[..n], before["rows"].as_array().unwrap().as_slice());
    assert_eq!(after["row_ts"][n], json!(local(FORMING_DAY, 9, 0, 9) / NS));
    assert_eq!(after["last_trade_date"], FORMING_DAY);
    assert_eq!(after["forming_last"], true);
    assert_eq!(after["row_complete"][n], false);
    assert_eq!(after["row_sources"][n], "LAKE_REST");
    assert_eq!(after["row_sources"][n - 1], "LAKE");
    let forming = &after["forming_daily"];
    assert_eq!(forming["state"], "APPENDED", "{forming}");
    assert_eq!(forming["trade_date"], FORMING_DAY);
    assert_eq!(forming["last_committed_trade_date"], "2026-09-28");
    assert_eq!(forming["minutes"], 5);
    assert_eq!(forming["first_minute"], "09:00");
    assert_eq!(forming["last_minute"], "15:30");
    assert_eq!(forming["opens_at_regular_open"], true);
    assert_eq!(
        forming["minute_sources"],
        json!([{"source": "LAKE", "minutes": 3}, {"source": "LAKE_REST", "minutes": 2}])
    );
    assert!(forming["reason"].is_null() && forming["reason_blank_reason"].is_object());

    // No overlay reads it: the per-row values are the answer's without it, null at it; the
    // single-set overlays, the instrument's own statistics and the receipt's completed input
    // are unchanged.
    let (with, without) = (row_overlays(&after), row_overlays(&before));
    assert_eq!(
        with.keys().collect::<Vec<_>>(),
        without.keys().collect::<Vec<_>>()
    );
    for (name, values) in &with {
        assert_eq!(&values[..n], without[name].as_slice(), "{name}");
        assert!(values[n].is_null(), "{name} at the forming bar");
    }
    for key in [
        "volume_profile",
        "swings",
        "zones",
        "structure",
        "patterns",
        "range_52w",
        "period_returns",
        "edge_stats",
        "setups",
    ] {
        assert_eq!(
            without_as_of(&after["overlays"][key]),
            without_as_of(&before["overlays"][key]),
            "{key}"
        );
    }
    let receipt = &after["overlays"]["input_basis"];
    assert_eq!(
        receipt["completed_sha256"],
        before["overlays"]["input_basis"]["completed_sha256"]
    );
    assert_eq!(receipt["completed_count"], n);
    assert_eq!(receipt["excluded"][0]["input_index"], n);
    assert_eq!(receipt["excluded"][0]["reason"], "INCOMPLETE_BAR_OR_PERIOD");
    let cvd = &after["overlays"]["cvd"];
    assert_eq!(cvd["delta"].as_array().unwrap().len(), n + 1);
    assert_eq!(
        &cvd["delta"].as_array().unwrap()[..n],
        before["overlays"]["cvd"]["delta"]
            .as_array()
            .unwrap()
            .as_slice()
    );
    assert_eq!(
        cvd["spans"].as_array().unwrap().last().unwrap()["cause"],
        "FORMING"
    );

    // The week and the month that hold it are forming; the drawer's mini chart carries it.
    let w1 = warm_chart(&reads, &lake, chart::Tf::W1);
    reasoned("chart_forming_weekly", &w1);
    assert_eq!(w1["forming_last"], true);
    assert_eq!(
        *w1["row_sources"].as_array().unwrap().last().unwrap(),
        "LAKE_REST"
    );
    assert_eq!(w1["bar_sessions"].as_array().unwrap().last().unwrap(), 2);
    assert_eq!(
        *w1["bar_last_trade_date"]
            .as_array()
            .unwrap()
            .last()
            .unwrap(),
        FORMING_DAY
    );
    // 09-28 (committed: open 114 500, high 116 000, low 113 500) and the forming 09-29.
    assert_eq!(
        w1["rows"].as_array().unwrap().last().unwrap(),
        &json!([
            "2026-09-28",
            "114500",
            "116000",
            "109500",
            "110050",
            1_150,
            "131534500",
            "HEALTHY"
        ])
    );
    assert_eq!(
        w1["row_complete"].as_array().unwrap().last().unwrap(),
        false
    );
    let mn1 = warm_chart(&reads, &lake, chart::Tf::MN1);
    assert_eq!(mn1["forming_last"], true);
    assert_eq!(
        *mn1["bar_last_trade_date"]
            .as_array()
            .unwrap()
            .last()
            .unwrap(),
        FORMING_DAY
    );
    assert_eq!(mn1["rows"].as_array().unwrap().last().unwrap()[4], "110050");
    let (mini, _) = chart::read(&reads, &kr_samsung(), 60).unwrap();
    assert_eq!(mini["bar_count"], 60);
    assert_eq!(mini["forming_last"], true);
    assert_eq!(mini["rows"][59], rows[n]);

    // The day's daily bar committed: that bar alone.
    let mut september: Vec<BarRow> = series
        .iter()
        .filter(|(day, _)| day.starts_with("2026-09"))
        .map(|(_, row)| row.clone())
        .collect();
    september.push(kr_row("005930", FORMING_DAY, 120_000, 5_000));
    commit(&lake, "market=KR/tf=D1/period=2026-09", september);
    let committed = warm_chart(&reads, &lake, chart::Tf::D1);
    reasoned("chart_forming_committed", &committed);
    assert_eq!(committed["bar_count"], n + 1);
    assert_eq!(
        committed["rows"][n],
        json!([
            FORMING_DAY,
            "119500",
            "121000",
            "118500",
            "120000",
            5_000,
            "600000000",
            "HEALTHY"
        ])
    );
    assert_eq!(committed["forming_last"], false);
    assert_eq!(committed["row_complete"][n], true);
    assert!(
        committed["row_sources"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s == "LAKE")
    );
    assert_eq!(committed["forming_daily"]["state"], "NOT_APPENDED");
    assert_eq!(committed["forming_daily"]["reason"], "NO_MINUTES");
    assert_eq!(
        warm_chart(&reads, &lake, chart::Tf::W1)["forming_last"],
        false
    );
}

/// The collector's live cache fills the forming daily bar's minutes the lake does not hold —
/// its regular session only (the NXT pre-market and after-market minutes stay out) and the
/// minute still forming too; a cache minute carries no turnover, so the bar has none. The bar's
/// row source is `LIVE`. (The cache keeps six days: today's minutes, KST.)
#[test]
fn the_forming_daily_bar_takes_the_live_caches_regular_minutes() {
    use stock_domain::market::MarketId;
    use stock_stream::live::DisplaySession;
    use stock_stream::live::fetch::LiveBar;
    use stock_stream::live::store::LiveStore;

    let (repo, lake, _) = forming_lane("chart-forming-live");
    let root = repo.root();
    let today = (chrono::Utc::now() + chrono::Duration::hours(9))
        .date_naive()
        .format("%Y-%m-%d")
        .to_string();
    commit(
        &lake,
        &format!("market=KR/tf=M1/date={today}"),
        vec![kr_minute(
            "005930",
            &today,
            (9, 0),
            (200_000, 201_000, 199_000, 200_500),
            10,
            "kis_domestic_minute_history",
        )],
    );
    let state = root.join("runtime-state");
    std::fs::create_dir_all(&state).unwrap();
    let cached = |(h, m): (u32, u32),
                  session: DisplaySession,
                  venue: &str,
                  (open, high, low, close): (i64, i64, i64, i64),
                  complete: bool| LiveBar {
        market: MarketId::Kr,
        symbol: "005930".into(),
        trade_date: today.clone(),
        ts_ns: local(&today, h, m, 9),
        session,
        venue: venue.into(),
        open,
        high,
        low,
        close,
        price_scale: 0,
        volume: 5,
        complete,
        received_ns: local(&today, h, m, 9) + 61 * NS,
    };
    let mut store = LiveStore::open(&state).unwrap();
    store
        .write(
            None,
            None,
            &[
                cached(
                    (8, 30),
                    DisplaySession::Pre,
                    "UN",
                    (300_000, 300_000, 300_000, 300_000),
                    true,
                ),
                // The lake holds 09:00: the cache's stays out.
                cached((9, 0), DisplaySession::Regular, "J", (1, 1, 1, 1), true),
                cached(
                    (9, 1),
                    DisplaySession::Regular,
                    "J",
                    (200_500, 202_000, 200_100, 201_500),
                    false,
                ),
                cached(
                    (16, 0),
                    DisplaySession::After,
                    "UN",
                    (100, 100, 100, 100),
                    true,
                ),
            ],
        )
        .unwrap();
    let reads = analysis::InstrumentReads::new(root).with_live_state(Some(state.clone()));
    let data = warm_chart(&reads, &lake, chart::Tf::D1);
    reasoned("chart_forming_live", &data);
    let n = 151;
    assert_eq!(data["bar_count"], n + 1, "{}", data["forming_daily"]);
    assert_eq!(
        data["rows"][n],
        json!([
            today, "200000", "202000", "199000", "201500", 15, null, "HEALTHY"
        ])
    );
    assert!(data["rows"][n].as_array().unwrap()[6].is_null());
    assert_eq!(data["row_sources"][n], "LIVE");
    assert_eq!(data["forming_last"], true);
    let forming = &data["forming_daily"];
    assert_eq!(forming["state"], "APPENDED", "{forming}");
    assert_eq!(forming["last_minute"], "09:01");
    assert_eq!(
        forming["minute_sources"],
        json!([{"source": "LAKE", "minutes": 1}, {"source": "LIVE", "minutes": 1}])
    );
    drop(store);
}

/// The forming day's prints are on another basis when a corporate action's ex-date past the
/// daily view's last bar reaches it (the minutes' `EX_DATE_AFTER_DAILY_VIEW` cut): no bar is
/// appended, and `forming_daily` says so with the cut — never a cliff drawn as a candle.
#[test]
fn no_forming_daily_bar_across_an_ex_date_past_the_daily_view() {
    let (repo, lake, _) = forming_lane("chart-forming-cut");
    let root = repo.root();
    commit(
        &lake,
        &format!("market=KR/tf=M1/date={FORMING_DAY}"),
        vec![
            kr_minute(
                "005930",
                FORMING_DAY,
                (9, 0),
                (57_000, 57_500, 56_800, 57_200),
                10,
                "kis_domestic_minute_history",
            ),
            kr_minute(
                "005930",
                FORMING_DAY,
                (9, 1),
                (57_200, 57_900, 57_100, 57_800),
                20,
                "kis_domestic_minute_history",
            ),
        ],
    );
    commit_split_ledger(&lake, "005930", FORMING_DAY, false);
    let reads = analysis::InstrumentReads::new(root);
    let data = warm_chart(&reads, &lake, chart::Tf::D1);
    reasoned("chart_forming_cut", &data);
    assert_eq!(
        data["price_basis"]["code"], "BACK_ADJUSTED",
        "{}",
        data["price_basis"]
    );
    assert_eq!(data["bar_count"], 151);
    assert_eq!(data["last_trade_date"], "2026-09-28");
    assert_eq!(data["forming_last"], false);
    let forming = &data["forming_daily"];
    assert_eq!(forming["state"], "NOT_APPENDED", "{forming}");
    assert_eq!(forming["reason"], "EX_DATE_AFTER_DAILY_VIEW");
    assert_eq!(forming["trade_date"], FORMING_DAY);
    assert_eq!(forming["minutes"], 2);
    assert_eq!(forming["cut"]["reason"], "EX_DATE_AFTER_DAILY_VIEW");
    assert_eq!(forming["cut"]["trade_date"], FORMING_DAY);
    assert!(forming["text"].as_str().unwrap().contains("효력일"));
    // The weekly bar of that week is the committed Monday alone, not forming.
    let w1 = warm_chart(&reads, &lake, chart::Tf::W1);
    assert_eq!(w1["forming_last"], false);
    assert_eq!(w1["bar_sessions"].as_array().unwrap().last().unwrap(), 1);
}

/// On a back-adjusted lane (a split inside it, its factor known) the forming daily bar is the
/// prints — the basis the view adjusts onto — and the view, the instrument's own statistics and
/// the drawn values are the answer's without it.
#[test]
fn the_forming_daily_bar_joins_a_back_adjusted_lane_as_printed() {
    let repo = legacy_repo::LegacyRepo::empty("chart-forming-adjusted");
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    let rows = split_series("005930");
    let ex_day = rows[SPLIT_AT].0.clone();
    let last = rows.last().unwrap().0.clone();
    assert_eq!(last, "2026-08-28");
    install_series(&lake, rows);
    commit_split_ledger(&lake, "005930", &ex_day, false);
    let reads = analysis::InstrumentReads::new(root);
    let before = warm_chart(&reads, &lake, chart::Tf::D1);
    assert_eq!(before["price_basis"]["code"], "BACK_ADJUSTED");
    let day = "2026-08-31";
    commit(
        &lake,
        &format!("market=KR/tf=M1/date={day}"),
        vec![
            kr_minute(
                "005930",
                day,
                (9, 0),
                (56_500, 56_900, 56_300, 56_800),
                100,
                "kis_domestic_minute_history",
            ),
            kr_minute(
                "005930",
                day,
                (9, 1),
                (56_800, 57_000, 56_700, 56_950),
                50,
                "kis_domestic_minute_history",
            ),
        ],
    );
    let after = warm_chart(&reads, &lake, chart::Tf::D1);
    reasoned("chart_forming_adjusted", &after);
    assert_eq!(after["price_basis"]["code"], "BACK_ADJUSTED");
    assert_eq!(after["factor_revision"], before["factor_revision"]);
    assert_eq!(
        after["forming_daily"]["state"], "APPENDED",
        "{}",
        after["forming_daily"]
    );
    let n = 130;
    assert_eq!(
        after["rows"][n],
        json!([
            day, "56500", "57000", "56300", "56950", 150, "8527500", "HEALTHY"
        ])
    );
    assert_eq!(
        &after["rows"].as_array().unwrap()[..n],
        before["rows"].as_array().unwrap().as_slice()
    );
    let edge = &after["overlays"]["edge_stats"];
    assert_eq!(
        without_as_of(edge),
        without_as_of(&before["overlays"]["edge_stats"])
    );
    assert!(
        !edge.to_string().contains("완료 봉 목록이 맞지 않음"),
        "the view is kept with the forming bar past it: {edge}"
    );
    let without = row_overlays(&before);
    for (name, values) in row_overlays(&after) {
        assert_eq!(values[..n], without[&name][..], "{name}");
        assert!(values[n].is_null(), "{name}");
    }
}

/// The per-row overlay values of a chart answer by name (`ma:5`, `bb:lower`, `rsi`, …), each as
/// long as its rows; an answer whose overlays drew nothing (every bar before the view's last
/// cut) gives nulls — what the desk joins in their place.
fn row_overlays(answer: &Value) -> std::collections::BTreeMap<String, Vec<Value>> {
    let n = answer["rows"].as_array().map_or(0, Vec::len);
    let o = &answer["overlays"];
    let mut out = std::collections::BTreeMap::new();
    let mut put = |key: String, values: &Value| {
        let values = values
            .as_array()
            .cloned()
            .unwrap_or_else(|| vec![Value::Null; n]);
        assert_eq!(values.len(), n, "{key}");
        out.insert(key, values);
    };
    for window in [5, 20, 60, 120] {
        let ma = o["ma"].as_array().and_then(|ma| {
            ma.iter()
                .find(|m| m["window"] == window)
                .map(|m| m["values"].clone())
        });
        put(format!("ma:{window}"), &ma.unwrap_or(Value::Null));
    }
    for (i, ema) in o["ema"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        put(format!("ema:{i}"), &ema["values"]);
    }
    for band in ["lower", "mid", "upper"] {
        put(format!("bb:{band}"), &o["bollinger"][band]);
    }
    put("rsi".into(), &o["rsi"]["values"]);
    for line in ["macd", "signal_line", "histogram"] {
        put(format!("macd:{line}"), &o["macd"][line]);
    }
    put("change".into(), &o["change_pct"]);
    out
}

/// The pages of `tf` joined oldest first: rows, `row_ts`, the per-row overlays and the
/// per-row fields of a daily-grain answer (`row_complete`, and on a roll-up `bar_sessions` /
/// `bar_last_trade_date`), with each page's `cuts[]` and `break_marks[]` in order.
fn joined_daily(pages: &[Value]) -> Value {
    let mut rows = Vec::new();
    let mut stamps = Vec::new();
    let mut overlays: std::collections::BTreeMap<String, Vec<Value>> = Default::default();
    let mut per_row: std::collections::BTreeMap<&str, Vec<Value>> = Default::default();
    let mut cuts = Vec::new();
    let mut marks = Vec::new();
    // A page that drew nothing names no EMA: every page gives every name (nulls where absent).
    let names: std::collections::BTreeSet<String> = pages
        .iter()
        .flat_map(|page| row_overlays(page).into_keys())
        .collect();
    for page in pages {
        rows.extend(page["rows"].as_array().cloned().unwrap_or_default());
        stamps.extend(page["row_ts"].as_array().cloned().unwrap());
        let n = page["rows"].as_array().map_or(0, Vec::len);
        let mut drawn = row_overlays(page);
        for name in &names {
            let values = drawn.remove(name).unwrap_or_else(|| vec![Value::Null; n]);
            overlays.entry(name.clone()).or_default().extend(values);
        }
        for key in ["row_complete", "bar_sessions", "bar_last_trade_date"] {
            if let Some(values) = page[key].as_array() {
                per_row
                    .entry(key)
                    .or_default()
                    .extend(values.iter().cloned());
            }
        }
        cuts.extend(page["cuts"].as_array().cloned().unwrap());
        marks.extend(page["break_marks"].as_array().cloned().unwrap());
    }
    json!({
        "rows": rows, "row_ts": stamps, "overlays": overlays, "per_row": per_row,
        "cuts": cuts, "break_marks": marks,
    })
}

/// [`joined_daily`] of the one long answer (every bar in one page).
fn whole_daily(answer: &Value) -> Value {
    joined_daily(std::slice::from_ref(answer))
}

/// The daily grains page like the minutes (`before` = the first served bar's `row_ts`): every
/// page of `D1` (37 bars), `W1` (9) and `MN1` (5) of the long split lane is a slice of the one
/// view — joined, the pages are exactly the one answer that holds all 480 sessions (rows,
/// `row_ts`, every per-row overlay value, completion and roll-up fields; no bar twice, none
/// missing), every page names the same `factor_revision`, and the oldest says `has_older:
/// false` (a cursor at or before the first bar gives an empty page that says so too). The split
/// (2:1, inside an older page) is joined on every page exactly as the lane stored on its last
/// bar's basis — a page re-based on its own last bar would leave the bars before the split
/// unhalved — and only the pages with bars before its ex-date name it in `applied_actions[]`.
/// An older `D1` page leaves the instrument's own `edge_stats` to the first page and says so.
#[test]
fn daily_pages_join_into_the_one_long_answer() {
    let (_repo, reads) = long_lane("daily-pages", false);
    let samsung = kr_samsung();
    let (split, _) = long_split_at();
    let ex_day = wave_lane(LONG_SESSIONS, None)[split].0.clone();
    // The lane stored already on its last bar's basis (no ledger): the view's reference.
    let reference_repo = legacy_repo::LegacyRepo::empty("daily-pages-reference");
    let reference_lake = chart::lake_root(reference_repo.root());
    std::fs::create_dir_all(&reference_lake).unwrap();
    install_series(&reference_lake, wave_lane(LONG_SESSIONS, Some(0)));
    let reference = daily_chart(reference_repo.root(), &reference_lake, chart::Tf::D1);

    for (tf, limit, total) in [
        (chart::Tf::D1, 37, LONG_SESSIONS),
        (chart::Tf::W1, 9, 96),
        (chart::Tf::MN1, 5, 23),
    ] {
        let code = tf.code();
        let (whole, _) = chart::read_tf(&reads, &samsung, tf, 1_000, false).unwrap();
        assert_eq!(whole["bar_count"], total, "{code}");
        assert_eq!(whole["has_older"], false);
        assert_eq!(whole["older_cursor"], Value::Null);
        assert_eq!(whole["before"], Value::Null);
        assert_eq!(whole["price_basis"]["code"], "BACK_ADJUSTED");
        let paged = pages(&reads, &samsung, tf, limit, false);
        assert_eq!(paged.len(), total.div_ceil(limit), "{code}");
        assert_eq!(paged[0]["has_older"], false);
        assert!(paged[1..].iter().all(|p| p["has_older"] == true));
        let (joined, all) = (joined_daily(&paged), whole_daily(&whole));
        let stamps: Vec<i64> = joined["row_ts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t.as_i64().unwrap())
            .collect();
        assert!(
            stamps.windows(2).all(|w| w[0] < w[1]),
            "{code}: ascending, no bar twice"
        );
        for key in ["rows", "row_ts", "per_row", "cuts", "break_marks"] {
            assert_eq!(joined[key], all[key], "{code} {key}");
        }
        for (key, values) in all["overlays"].as_object().unwrap() {
            assert!(
                tf != chart::Tf::D1 || values.as_array().unwrap().iter().any(Value::is_number),
                "{code} {key} draws something"
            );
            assert_eq!(&joined["overlays"][key], values, "{code} {key}");
        }
        for page in &paged {
            assert_eq!(page["factor_revision"], whole["factor_revision"], "{code}");
            assert_eq!(page["price_basis"]["code"], "BACK_ADJUSTED");
            assert_eq!(page["total_count"], total);
            let first_session = page["rows"][0][0].as_str().unwrap();
            let applied = page["applied_actions"].as_array().unwrap();
            if first_session < ex_day.as_str() {
                assert_eq!(applied.len(), 1, "{code} {first_session}");
                assert_eq!(applied[0]["ex_date"], json!(ex_day));
            } else {
                assert!(applied.is_empty(), "{code} {first_session}: {applied:?}");
            }
        }
        // The oldest cursor: nothing before it.
        let oldest = stamps[0];
        for before in [oldest, oldest - 86_400 * 30] {
            let (empty, _) =
                chart::read_tf_page(&reads, &samsung, tf, limit, false, Some(before)).unwrap();
            assert_eq!(empty["bar_count"], 0, "{code}");
            assert_eq!(empty["has_older"], false);
            assert_eq!(empty["older_cursor"], Value::Null);
            assert_eq!(empty["before"], before);
            assert_eq!(empty["factor_revision"], whole["factor_revision"]);
        }
    }

    // Anchored on the lane's last bar on every page: the pages are the reference lane.
    let paged = pages(&reads, &samsung, chart::Tf::D1, 37, false);
    let holding_split = paged
        .iter()
        .find(|p| {
            let rows = p["rows"].as_array().unwrap();
            rows.first().unwrap()[0].as_str().unwrap() < ex_day.as_str()
                && rows.last().unwrap()[0].as_str().unwrap() >= ex_day.as_str()
        })
        .expect("a page holds the ex-date");
    assert_eq!(
        holding_split["has_older"], true,
        "the split is inside an older page"
    );
    assert_eq!(joined_daily(&paged)["rows"], reference["rows"]);
    // The instrument's own statistics: the first page's.
    assert!(paged.last().unwrap()["overlays"]["edge_stats"]["self"].is_object());
    let older_edge = &paged[0]["overlays"]["edge_stats"];
    assert!(older_edge["self"].is_null());
    assert!(
        older_edge["blank_reason"]
            .as_str()
            .unwrap()
            .contains("지난 쪽")
    );
}

/// A page carries the cuts that fall on its bars and only those, and the view's last cut rules
/// every page's overlays: with an action without a factor inside the lane, the pages' `cuts[]`
/// join into the long answer's (one), `overlay_from` is the same on every page, and a page whose
/// bars all lie before the cut draws no value (as the long answer does not). A US lane's
/// unexplained ×2 close (no ledger: `RAW_NO_ACTION`, flagged `PENDING_VERIFICATION`, never cut)
/// is in `break_marks[]` of the one page that holds it.
#[test]
fn daily_pages_carry_the_cuts_and_marks_that_fall_on_them() {
    let (_repo, reads) = long_lane("daily-pages-cut", true);
    let samsung = kr_samsung();
    let (_, cut) = long_split_at();
    let cut_day = wave_lane(LONG_SESSIONS, None)[cut].0.clone();
    let (whole, _) = chart::read_tf(&reads, &samsung, chart::Tf::D1, 1_000, false).unwrap();
    assert_eq!(whole["cuts"].as_array().unwrap().len(), 1);
    assert_eq!(whole["cuts"][0]["trade_date"], json!(cut_day));
    let paged = pages(&reads, &samsung, chart::Tf::D1, 20, false);
    let (joined, all) = (joined_daily(&paged), whole_daily(&whole));
    for key in ["rows", "row_ts", "cuts", "overlays"] {
        assert_eq!(joined[key], all[key], "{key}");
    }
    for page in &paged {
        assert_eq!(page["price_basis"]["overlay_from"], json!(cut_day));
        let rows = page["rows"].as_array().unwrap();
        let (first, last) = (
            rows.first().unwrap()[0].as_str().unwrap(),
            rows.last().unwrap()[0].as_str().unwrap(),
        );
        let holds = first <= cut_day.as_str() && cut_day.as_str() <= last;
        assert_eq!(page["cuts"].as_array().unwrap().len(), usize::from(holds));
        if last < cut_day.as_str() {
            assert!(
                row_overlays(page)
                    .values()
                    .all(|values| values.iter().all(Value::is_null)),
                "{first}..{last} lies before the cut"
            );
            assert!(
                page["overlays"]["blank_reason"]
                    .as_str()
                    .unwrap()
                    .contains("단절")
            );
        }
    }

    // US: a ×2 close nothing explains — pending, continuous, marked on its page.
    let repo = legacy_repo::LegacyRepo::empty("daily-pages-marks");
    let lake = chart::lake_root(repo.root());
    std::fs::create_dir_all(&lake).unwrap();
    let mut months: std::collections::BTreeMap<String, Vec<BarRow>> = Default::default();
    let mut day = NaiveDate::from_ymd_opt(2025, 3, 3).unwrap();
    let mut jump_day = String::new();
    let mut i = 0i64;
    while i < 200 {
        if day.format("%u").to_string().parse::<u32>().unwrap() <= 5 {
            let label = day.format("%Y-%m-%d").to_string();
            let close = (10_000 + i * 10) * if i >= 120 { 2 } else { 1 };
            if i == 120 {
                jump_day = label.clone();
            }
            months
                .entry(label[..7].to_string())
                .or_default()
                .push(us_row("NVDA", &label, close, 5_000, 0));
            i += 1;
        }
        day = day.succ_opt().unwrap();
    }
    for (month, rows) in months {
        commit(&lake, &format!("market=US/tf=D1/period={month}"), rows);
    }
    let reads = analysis::InstrumentReads::new(repo.root());
    reads.index().warm(&lake, "US");
    let nvda = us_nvda();
    let (whole, _) = chart::read_tf(&reads, &nvda, chart::Tf::D1, 1_000, false).unwrap();
    assert_eq!(whole["completeness"], "COMPLETE");
    let marks = whole["break_marks"].as_array().unwrap();
    assert_eq!(marks.len(), 1, "{marks:?}");
    assert_eq!(marks[0]["status"], "PENDING_VERIFICATION");
    assert_eq!(marks[0]["trade_date"], json!(jump_day));
    assert_eq!(whole["cuts"], json!([]));
    let paged = pages(&reads, &nvda, chart::Tf::D1, 30, false);
    assert_eq!(paged.len(), 7);
    let joined = joined_daily(&paged);
    assert_eq!(joined["break_marks"], whole["break_marks"]);
    assert_eq!(joined["rows"], whole_daily(&whole)["rows"]);
    let marked: Vec<&Value> = paged
        .iter()
        .filter(|p| !p["break_marks"].as_array().unwrap().is_empty())
        .collect();
    assert_eq!(marked.len(), 1);
    assert!(
        marked[0]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row[0] == json!(jump_day))
    );
}

/// The repository's own lake (skipped without one; reads every month of both markets, so it
/// is `--ignored`): the 2026-10-10 research cases are continuous on the served view ±5 sessions
/// around each seam and ex-date (KR within the ±30 % limit, US inside the MEA-16 0.56–1.79
/// band), none of those dates is a cut, and the answer is `BACK_ADJUSTED`.
#[test]
#[ignore = "reads the repository lake (every month of both markets)"]
fn real_lake_split_cases_are_continuous_on_the_view() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let lake = chart::lake_root(&root);
    if !lake.join("corporate_actions").is_dir() || !lake.join("bars").is_dir() {
        eprintln!("no repository lake with a ledger — skipped");
        return;
    }
    let reads = analysis::InstrumentReads::new(&root);
    reads.index().warm(&lake, "KR");
    reads.index().warm(&lake, "US");
    let cases: [(&str, &str, &[&str]); 7] = [
        (
            "KR",
            "086520",
            &["2023-09-07", "2024-01-02", "2024-01-03", "2024-04-25"],
        ),
        ("KR", "010120", &["2026-04-13"]),
        ("KR", "000180", &["2026-04-27"]),
        ("KR", "001000", &["2026-09-11"]),
        ("US", "NFLX", &["2024-08-29", "2025-11-17"]),
        ("US", "LCID", &["2025-09-02"]),
        ("US", "LRCX", &["2024-10-03"]),
    ];
    for (market, symbol, dates) in cases {
        let inst = analysis::instrument(Some(market), Some(symbol)).unwrap();
        let (data, _) = chart::read_tf(&reads, &inst, chart::Tf::D1, 1_000, false).unwrap();
        assert_eq!(data["completeness"], "COMPLETE", "{symbol}");
        assert_eq!(
            data["price_basis"]["code"], "BACK_ADJUSTED",
            "{symbol}: {}",
            data["price_basis"]
        );
        let rows = data["rows"].as_array().unwrap();
        let close = |i: usize| rows[i][4].as_str().unwrap().parse::<f64>().unwrap();
        let cut_dates: Vec<&str> = data["cuts"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c["trade_date"].as_str())
            .collect();
        for date in dates {
            let at = rows
                .iter()
                .position(|row| row[0].as_str().is_some_and(|d| d >= *date))
                .unwrap_or_else(|| panic!("{symbol} {date} outside the window"));
            assert!(!cut_dates.contains(date), "{symbol} {date} is a cut");
            let (from, to) = (at.saturating_sub(5).max(1), (at + 6).min(rows.len()));
            for (i, row) in rows.iter().enumerate().take(to).skip(from) {
                let ratio = close(i) / close(i - 1);
                let inside = if market == "KR" {
                    (ratio - 1.0).abs() <= 0.305
                } else {
                    ratio > 0.56 && ratio < 1.79
                };
                let day = &row[0];
                eprintln!("{symbol} {day} close {} ×{ratio:.4}", row[4]);
                assert!(inside, "{symbol} {day}: ×{ratio}");
            }
        }
        eprintln!(
            "{symbol}: {} applied, {} cuts {:?}",
            data["applied_actions"].as_array().unwrap().len(),
            cut_dates.len(),
            cut_dates
        );
    }
}

/// One chart request's latency on the repository's lake, the month index warm (skipped without
/// a lake; `--ignored`): the first request of an instrument (the ledger and the months'
/// lineage read once per generation, then cached process-wide) and the median of the next
/// five — printed, nothing asserted beyond a served answer.
#[test]
#[ignore = "measures on the repository lake (every month of both markets)"]
fn real_lake_chart_request_latency() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let lake = chart::lake_root(&root);
    if !lake.join("bars").is_dir() {
        eprintln!("no repository lake — skipped");
        return;
    }
    let reads = analysis::InstrumentReads::new(&root);
    let warm = std::time::Instant::now();
    reads.index().warm(&lake, "KR");
    reads.index().warm(&lake, "US");
    eprintln!("index warm {:?}", warm.elapsed());
    for (market, symbol) in [
        ("US", "NFLX"),
        ("KR", "086520"),
        ("KR", "005930"),
        ("US", "AAPL"),
    ] {
        let inst = analysis::instrument(Some(market), Some(symbol)).unwrap();
        for tf in [chart::Tf::D1, chart::Tf::W1] {
            let mut took = Vec::new();
            for _ in 0..6 {
                let start = std::time::Instant::now();
                let (data, _) =
                    chart::read_tf(&reads, &inst, tf, chart::DEFAULT_BARS, false).unwrap();
                took.push(start.elapsed());
                assert!(data["rows"].is_array(), "{symbol}");
            }
            let first = took[0];
            let mut rest = took[1..].to_vec();
            rest.sort();
            eprintln!(
                "LATENCY {market} {symbol} {}: first {:?}, median of 5 {:?}",
                tf.code(),
                first,
                rest[2]
            );
        }
    }
}

/// The repository's own lake (skipped without one; `--ignored`): the desk's minute chart pages
/// back through every stored day — `005930` and `AAPL`, `M1` and the derived `M5`, the default
/// page size — until `has_older` is false, the pages join without a bar twice, the oldest page
/// reaches the market's oldest `M1` partition, and every page states the daily view's basis.
/// Prints the latency of the first page (cold partitions, then warm) and of each older page,
/// and what the intraday cache holds after it.
#[test]
#[ignore = "reads the repository lake (every minute partition of both markets)"]
fn real_lake_minute_pages_reach_the_oldest_partition() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let lake = chart::lake_root(&root);
    if !lake.join("bars/market=KR/tf=M1").is_dir() {
        eprintln!("no repository minute lake — skipped");
        return;
    }
    let oldest_day = |market: &str| {
        let mut days: Vec<String> =
            std::fs::read_dir(lake.join(format!("bars/market={market}/tf=M1")))
                .unwrap()
                .filter_map(|e| e.ok()?.file_name().into_string().ok())
                .filter_map(|n| n.strip_prefix("date=").map(str::to_string))
                .collect();
        days.sort();
        days[0].clone()
    };
    let reads = analysis::InstrumentReads::new(&root);
    let warm = std::time::Instant::now();
    reads.index().warm(&lake, "KR");
    reads.index().warm(&lake, "US");
    eprintln!("daily index warm {:?}", warm.elapsed());
    for (market, symbol) in [("KR", "005930"), ("US", "AAPL")] {
        let inst = analysis::instrument(Some(market), Some(symbol)).unwrap();
        for tf in [chart::Tf::M1, chart::Tf::M5] {
            let mut took = Vec::new();
            let start = std::time::Instant::now();
            let (first, _) = chart::read_tf(&reads, &inst, tf, chart::DEFAULT_BARS, false).unwrap();
            took.push(start.elapsed());
            let start = std::time::Instant::now();
            let _ = chart::read_tf(&reads, &inst, tf, chart::DEFAULT_BARS, false).unwrap();
            let again = start.elapsed();
            let mut stamps: Vec<i64> = first["row_ts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t.as_i64().unwrap())
                .collect();
            let mut oldest = first["rows"][0][0].as_str().unwrap_or("").to_string();
            let mut page = first.clone();
            let mut count = 1;
            while let Some(cursor) = page["older_cursor"].as_i64() {
                let start = std::time::Instant::now();
                let (older, _) = chart::read_tf_page(
                    &reads,
                    &inst,
                    tf,
                    chart::DEFAULT_BARS,
                    false,
                    Some(cursor),
                )
                .unwrap();
                took.push(start.elapsed());
                assert_eq!(older["price_basis"]["code"], first["price_basis"]["code"]);
                let ts: Vec<i64> = older["row_ts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|t| t.as_i64().unwrap())
                    .collect();
                assert!(
                    ts.last().is_none_or(|t| *t < stamps[0]),
                    "pages do not overlap"
                );
                stamps.splice(0..0, ts);
                if let Some(day) = older["rows"][0][0].as_str() {
                    oldest = day.to_string();
                }
                page = older;
                count += 1;
            }
            assert!(stamps.windows(2).all(|w| w[0] < w[1]));
            assert_eq!(oldest, oldest_day(market), "{symbol} {}", tf.code());
            let mut older_took = took[1..].to_vec();
            older_took.sort();
            eprintln!(
                "PAGES {market} {symbol} {}: {} pages, {} bars, oldest {oldest}, basis {} cuts {} applied {} · first page {:?} (warm again {:?}) · older pages: first {:?}, median {:?}, max {:?}",
                tf.code(),
                count,
                stamps.len(),
                first["price_basis"]["code"],
                first["cuts"].as_array().map_or(0, Vec::len),
                first["applied_actions"].as_array().map_or(0, Vec::len),
                took[0],
                again,
                took.get(1),
                older_took.get(older_took.len() / 2),
                older_took.last(),
            );
        }
    }
    eprintln!(
        "intraday cache: {} partitions, {} rows",
        reads.intraday().partitions(),
        reads.intraday().rows()
    );
}

/// The runner's own support zone (`runtime.sqlite` generation 17) reaches the
/// runner model as the runner published it — the anchor, the band below it,
/// its role and the fact's instants — and an instrument it published none for
/// says why instead of showing a zone.
/// FIX-1025 (the plan's starter grade): an open candidate's grade document is its card in the
/// runner's day record of the market's latest session — an A/B `candidate_day` row by
/// `(instrument, ID@VERSION)`, a C/D name (`candidate_day_names`) by instrument — written through
/// the tick's own day records; `starter_grade` is that grade when the runner's entry grades
/// (A · B by default) admit it, else `null` with why. KR and US alike.
#[test]
fn the_grade_document_is_the_runners_day_card() {
    use stock_domain::sqlite::day_records::{CandidateDay, CandidateNames};
    let mut world = World::new();
    fill_runner(&mut world);
    let issued = world.runtime().runner_state().unwrap().issued_seq;
    let day = stock_host::execution::DayRecords {
        candidates: vec![CandidateDay {
            session: "2023-11-14".into(),
            market: "KR".into(),
            symbol: "005930".into(),
            strategy: "S04@1.0.0".into(),
            setup: "BREAKOUT_RETEST".into(),
            grade: "B".into(),
            score_ppm: 712_000,
            s_ppm: None,
            p_ppm: Some(700_000),
            w_ppm: None,
            indicators_json: "[]".into(),
            scenario_json: None,
            stock_grade: None,
            stock_grade_json: None,
        }],
        dropped: Vec::new(),
        names: vec![CandidateNames {
            session: "2023-11-14".into(),
            market: "US".into(),
            grade: "C".into(),
            symbols: vec!["NVDA".into()],
        }],
        ..stock_host::execution::DayRecords::default()
    };
    let now = world.tick();
    let tick = TickCommit {
        tick_seq: u64::try_from(now.monotonic_ns).unwrap(),
        issued_seq: issued,
        day,
        execution_cursor: None,
        candidates: Vec::new(),
        families: Vec::new(),
        allocations: Vec::new(),
        positions: Vec::new(),
        plans: Vec::new(),
        cancels: Vec::new(),
        holds: Vec::new(),
        human: Vec::new(),
        human_waits: Vec::new(),
        judge_view: Vec::new(),
    };
    world
        .runtime()
        .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
        .unwrap();
    let config = RuntimeConfig {
        state_dirs: vec![world.dir.0.clone()],
        shadow_configs: vec![shadow_config(&world.dir.0)],
    };
    let kr = bot::read_grades(
        &config,
        &NameIndex::default(),
        &kr_samsung(),
        ANALYSIS_NOW_US,
    )
    .unwrap();
    assert!(!kr.is_empty());
    for doc in kr.values() {
        assert_eq!(doc["grade"], "B", "{doc}");
        assert_eq!(doc["basis"], "CANDIDATE_DAY");
        assert_eq!(doc["card_session"], "2023-11-14");
        assert_eq!(doc["card_setup"], "BREAKOUT_RETEST");
        assert_eq!(doc["starter_grade"], "B", "{doc}");
        assert_eq!(doc["admitted_grades"], "A·B");
        assert!(
            stock_host::surface_http::blank::reasonless_nulls(doc).is_empty(),
            "{doc}"
        );
    }
    let us = bot::read_grades(&config, &NameIndex::default(), &us_nvda(), ANALYSIS_NOW_US).unwrap();
    let doc = us.values().next().expect("NVDA's open candidate");
    // A C card is no candidate grade shown (2026-10-26): the letter is left out, the basis kept.
    assert_eq!(doc["grade"], Value::Null, "{doc}");
    assert_eq!(doc["grade_blank_reason"]["code"], "NOT_APPLICABLE", "{doc}");
    assert!(doc["blank_reason"].is_string(), "{doc}");
    assert_eq!(doc["basis"], "CANDIDATE_DAY_NAMES");
    assert!(doc["starter_grade"].is_null());
    assert!(
        doc["starter_grade_blank_reason"]["text"]
            .as_str()
            .is_some_and(|t| t.contains("A·B") && !t.contains("C")),
        "{doc}"
    );
    assert!(
        stock_host::surface_http::blank::reasonless_nulls(doc).is_empty(),
        "{doc}"
    );
}

#[test]
fn the_runner_zone_is_carried_with_its_instants() {
    use stock_domain::numeric::Fixed;
    use stock_strategy::runner_facts::{
        RUNNER_STRUCTURE_ZONE_SCHEMA, RunnerZoneDoc, ZONES_CAPABILITY, ZoneBand,
    };

    let fx = fixture("runner-zone");
    // 2023-11-14 22:13:20 KST.
    let occurred = BASE_NS - 9 * HOUR;
    let doc = RunnerZoneDoc {
        schema: RUNNER_STRUCTURE_ZONE_SCHEMA.to_owned(),
        capability: ZONES_CAPABILITY.to_owned(),
        instrument_id: "005930".to_owned(),
        market: "KR".to_owned(),
        route: "kr.structure.zones".to_owned(),
        provider: "DERIVED".to_owned(),
        occurred_at_ns: occurred,
        available_at_ns: occurred,
        ingested_at_ns: occurred + 1_000,
        revision: 0,
        quality: "HEALTHY".to_owned(),
        anchor: Some(Fixed::new(71_500, 0).unwrap()),
        zone: Some(ZoneBand {
            lo: Fixed::new(69_000, 0).unwrap(),
            hi: Fixed::new(70_000, 0).unwrap(),
            role: Some("SUPPORT".to_owned()),
        }),
        published_at_ns: occurred + 60_000_000_000,
    };
    doc.validate().unwrap();
    let conn = rusqlite::Connection::open(fx.world.dir.0.join("runtime.sqlite")).unwrap();
    conn.execute(
        "INSERT INTO runner_structure_zone
           (instrument_id, market, occurred_at_ns, available_at_ns, published_at_ns, has_zone,
            zone_json)
         VALUES (?1, 'KR', ?2, ?3, ?4, 1, ?5)",
        rusqlite::params![
            doc.instrument_id,
            doc.occurred_at_ns,
            doc.available_at_ns,
            doc.published_at_ns,
            serde_json::to_string(&doc).unwrap(),
        ],
    )
    .unwrap();
    drop(conn);

    let (data, _) = bot::read(&fx.config, &fx.names, &kr_samsung(), ANALYSIS_NOW_US).unwrap();
    let zone = &data["structure_zone"];
    assert_eq!(zone["status"], "READY", "{zone}");
    assert_eq!(zone["instrument_id"], "005930");
    assert_eq!(zone["anchor"], "71500");
    assert_eq!(zone["has_zone"], true);
    assert_eq!(
        (&zone["lo"], &zone["hi"]),
        (&json!("69000"), &json!("70000"))
    );
    assert_eq!(zone["role"], "SUPPORT");
    assert_eq!(
        zone["as_of_date"], "2023-11-14",
        "the anchoring bar's session"
    );
    assert!(
        zone["occurred_at"]
            .as_str()
            .unwrap()
            .starts_with("2023-11-14T13:13:20")
    );
    assert_eq!(zone["quality"], "HEALTHY");
    // NVDA is the runner's and has no zone published yet: why, no figure.
    let (nvda, _) = bot::read(&fx.config, &fx.names, &us_nvda(), ANALYSIS_NOW_US).unwrap();
    let none = &nvda["structure_zone"];
    assert_eq!(none["status"], "NOT_READY");
    assert!(none["anchor"].is_null() && none["lo"].is_null());
    assert!(
        none["blank_reason"]
            .as_str()
            .unwrap()
            .contains("지지 존을 아직 게시하지 않음"),
        "{none}"
    );
}

/// The runner's session X-1 floor (`runtime.sqlite` generation 17) reaches the
/// runner model as the runner published it — KR the session's own, for every
/// KR instrument; US the instrument's — with its session, what it rests on
/// and its instants, and an instrument it published none for says why
/// instead of showing a figure.
#[test]
fn the_runner_session_floor_is_carried_with_its_session_and_instants() {
    use stock_domain::market::MarketId;
    use stock_strategy::runner_facts::RunnerSessionFloorDoc;
    use stock_strategy::x1_floor::{X1Basis, X1Floor, X1FloorReading};

    let fx = fixture("runner-floor");
    let day = |text: &str| -> NaiveDate { text.parse().unwrap() };
    // 2023-11-14 11:13:20 KST, inside that session; set a second later.
    let as_of = BASE_NS - 20 * HOUR;
    let reading = X1Floor::Ready(X1FloorReading {
        value: 2.48e9,
        basis: X1Basis::RegularQuantileRecalibrated,
        raw_quantile: Some(2.48e9),
        regular_share: None,
        sample_sessions: 14,
        sample_first: Some(day("2023-10-24")),
        sample_last: Some(day("2023-11-13")),
        skipped_sessions: 0,
    });
    let doc = RunnerSessionFloorDoc {
        published_at_ns: as_of + 61 * NS,
        ..RunnerSessionFloorDoc::of(
            MarketId::Kr,
            day("2023-11-14"),
            None,
            &reading,
            Some(day("2023-11-01")),
            as_of,
            as_of + NS,
        )
    };
    doc.validate().unwrap();
    let conn = rusqlite::Connection::open(fx.world.dir.0.join("runtime.sqlite")).unwrap();
    conn.execute(
        "INSERT INTO runner_session_floor
           (market, session, instrument_id, status, floor_value, basis, regular_share,
            raw_quantile, sample_sessions, skipped_sessions, as_of_ns, computed_at_ns,
            published_at_ns, floor_json)
         VALUES ('KR', '2023-11-14', NULL, 'READY', ?1, ?2, NULL, ?3, 14, 0, ?4, ?5, ?6, ?7)",
        rusqlite::params![
            doc.value,
            doc.basis,
            doc.raw_quantile,
            doc.as_of_ns,
            doc.computed_at_ns,
            doc.published_at_ns,
            serde_json::to_string(&doc).unwrap(),
        ],
    )
    .unwrap();
    drop(conn);

    let (data, _) = bot::read(&fx.config, &fx.names, &kr_samsung(), ANALYSIS_NOW_US).unwrap();
    let floor = &data["session_floor"];
    assert_eq!(floor["status"], "READY", "{floor}");
    assert_eq!(
        (&floor["market"], &floor["session"], &floor["instrument_id"]),
        (&json!("KR"), &json!("2023-11-14"), &Value::Null)
    );
    assert_eq!(floor["floor_status"], "READY");
    assert_eq!(floor["value"], 2.48e9);
    assert_eq!(floor["basis"], "regular_quantile_recalibrated");
    assert_eq!(
        (&floor["sample_sessions"], &floor["anchor"]),
        (&json!(14), &json!("2023-11-01"))
    );
    assert!(
        floor["as_of"]
            .as_str()
            .unwrap()
            .starts_with("2023-11-14T02:13:20"),
        "{floor}"
    );
    // NVDA is the runner's and has no floor published: why, no figure.
    let (nvda, _) = bot::read(&fx.config, &fx.names, &us_nvda(), ANALYSIS_NOW_US).unwrap();
    let none = &nvda["session_floor"];
    assert_eq!(none["status"], "NOT_READY");
    assert!(none["value"].is_null() && none["session"].is_null());
    assert!(
        none["blank_reason"]
            .as_str()
            .unwrap()
            .contains("세션 하한을 아직 게시하지 않음"),
        "{none}"
    );
}

/// The repository's own lake (skipped without one; `--ignored`): the desk's daily chart pages
/// back through every stored month — `005930` and `AAPL`, `D1` / `W1` / `MN1`, the default page
/// size — until `has_older` is false; the pages join without a bar twice, every page names the
/// first page's `factor_revision`, and together they hold every bar of the lane (`total_count`), back to its first.
/// Prints the latency of the first page (cold, then warm) and of the older pages.
#[test]
#[ignore = "reads the repository lake (every month of both markets)"]
fn real_lake_daily_pages_reach_the_oldest_month() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let lake = chart::lake_root(&root);
    if !lake.join("bars/market=KR/tf=D1").is_dir() {
        eprintln!("no repository lake — skipped");
        return;
    }
    let oldest_month = |market: &str| {
        let mut months: Vec<String> =
            std::fs::read_dir(lake.join(format!("bars/market={market}/tf=D1")))
                .unwrap()
                .filter_map(|e| e.ok()?.file_name().into_string().ok())
                .filter_map(|n| n.strip_prefix("period=").map(str::to_string))
                .collect();
        months.sort();
        months[0].clone()
    };
    let reads = analysis::InstrumentReads::new(&root);
    let warm = std::time::Instant::now();
    reads.index().warm(&lake, "KR");
    reads.index().warm(&lake, "US");
    eprintln!("daily index warm {:?}", warm.elapsed());
    for (market, symbol) in [("KR", "005930"), ("US", "AAPL")] {
        let inst = analysis::instrument(Some(market), Some(symbol)).unwrap();
        for tf in [chart::Tf::D1, chart::Tf::W1, chart::Tf::MN1] {
            let start = std::time::Instant::now();
            let (first, _) = chart::read_tf(&reads, &inst, tf, chart::DEFAULT_BARS, false).unwrap();
            let cold = start.elapsed();
            let start = std::time::Instant::now();
            let _ = chart::read_tf(&reads, &inst, tf, chart::DEFAULT_BARS, false).unwrap();
            let again = start.elapsed();
            assert_eq!(first["completeness"], "COMPLETE", "{symbol}");
            let stamps_of = |page: &Value| -> Vec<i64> {
                page["row_ts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|t| t.as_i64().unwrap())
                    .collect()
            };
            let mut stamps = stamps_of(&first);
            let mut oldest = first["rows"][0][0].as_str().unwrap_or("").to_string();
            let mut page = first.clone();
            let mut took = Vec::new();
            let mut count = 1;
            while let Some(cursor) = page["older_cursor"].as_i64() {
                let start = std::time::Instant::now();
                let (older, _) = chart::read_tf_page(
                    &reads,
                    &inst,
                    tf,
                    chart::DEFAULT_BARS,
                    false,
                    Some(cursor),
                )
                .unwrap();
                took.push(start.elapsed());
                assert_eq!(older["factor_revision"], first["factor_revision"]);
                assert_eq!(older["price_basis"]["code"], first["price_basis"]["code"]);
                let ts = stamps_of(&older);
                assert!(
                    ts.last().is_some_and(|t| *t < stamps[0]),
                    "pages do not overlap"
                );
                stamps.splice(0..0, ts);
                oldest = older["rows"][0][0].as_str().unwrap().to_string();
                page = older;
                count += 1;
            }
            assert!(stamps.windows(2).all(|w| w[0] < w[1]));
            // Every bar of the lane, back to its first in the market's oldest stored months.
            assert_eq!(
                stamps.len(),
                first["total_count"].as_u64().unwrap() as usize
            );
            assert!(
                oldest[..7] >= *oldest_month(market),
                "{symbol} {}",
                tf.code()
            );
            took.sort();
            eprintln!(
                "DAILY PAGES {market} {symbol} {}: {count} pages, {} bars, oldest {oldest}, basis {} revision {} · first page {cold:?} (warm again {again:?}) · older pages: median {:?}, max {:?}",
                tf.code(),
                stamps.len(),
                first["price_basis"]["code"],
                first["factor_revision"],
                took.get(took.len() / 2),
                took.last(),
            );
        }
    }
}

// ── the lake scan and the chart cut a lane alike (the shared continuity gate) ──

/// The `D1` answer of `inst` (`market`) below `root` once its month index is warm.
fn whole_daily_answer(root: &Path, lake: &Path, market: &str, inst: &Instrument) -> Value {
    let reads = analysis::InstrumentReads::new(root);
    for _ in 0..200 {
        reads.index().warm(lake, market);
        let (data, _) = chart::read_tf(&reads, inst, chart::Tf::D1, 1_000, false).unwrap();
        if data["completeness"] == "COMPLETE" {
            return data;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("month index did not warm");
}

/// What the chart's view of `answer`'s lane is cut by: every session it holds (date and label
/// instant in seconds — `rows[][0]`, `row_ts`) and the view's own cuts (`cuts[].trade_date`),
/// the two inputs of the segments the setups block's continuity gate reads
/// (`AdjustedSeries::segments` in `chart/setups.rs` `lake_gates`: a cut, or more than
/// `DEFAULT_GAP_DAYS` between two labels). Not `overlays.edge_stats.self`: on a lane no ledger
/// row reaches, that is the stored bars' own view (`edge::instrument_edge`), not this one.
fn chart_lane_cuts(answer: &Value) -> Value {
    let rows = answer["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("no rows: {answer:#}"));
    let stamps = answer["row_ts"].as_array().unwrap();
    assert_eq!(rows.len(), stamps.len());
    let sessions: Vec<Value> = rows
        .iter()
        .zip(stamps)
        .map(|(row, ts)| json!([row[0], ts]))
        .collect();
    let view_cuts: Vec<Value> = answer["cuts"]
        .as_array()
        .unwrap_or_else(|| panic!("no view cuts: {answer:#}"))
        .iter()
        .map(|cut| cut["trade_date"].clone())
        .collect();
    json!({"sessions": sessions, "view_cuts": view_cuts})
}

/// The same of `id`'s lane as the lake's setups scan reads it at `now_ns`
/// (`stock_analysis::scan_setups::run`: `bars::load_d1`, `edge::MarketBasis::load`,
/// `edge::instrument_view`), and the segments its continuity gate reads
/// (`AdjustedSeries::segments` at `DEFAULT_GAP_DAYS`): how many, where each after the first
/// starts and why.
fn lake_lane_cuts(lake: &Path, market: &str, id: &str, now_ns: i64) -> (Value, Value) {
    use stock_analysis::edge::{MarketBasis, instrument_view};
    use stock_analysis::time::{date_label, market_tz};
    use stock_data::edge::segments::DEFAULT_GAP_DAYS;
    use stock_domain::market::MarketId;
    let market_id = if market == "KR" {
        MarketId::Kr
    } else {
        MarketId::Us
    };
    let bars = stock_analysis::bars::load_d1(lake, market, usize::MAX).unwrap();
    let basis = MarketBasis::load(lake, market_id, &bars, now_ns).unwrap();
    let tz = market_tz(market).unwrap();
    let (view, days) = instrument_view(id, tz, &bars.series[id], &bars.sources, &basis).unwrap();
    let sessions: Vec<Value> = view
        .bars
        .iter()
        .zip(&days)
        .map(|(bar, day)| json!([date_label(*day), bar.bar.ts_ns().div_euclid(NS)]))
        .collect();
    let view_cuts: Vec<String> = view
        .cuts
        .iter()
        .map(|cut| date_label(days[cut.index]))
        .collect();
    let segments = view.segments(DEFAULT_GAP_DAYS);
    let starts: Vec<Value> = segments
        .windows(2)
        .map(|pair| json!({"at": date_label(days[pair[1].start]), "reason": pair[0].tail.code()}))
        .collect();
    (
        json!({"sessions": sessions, "view_cuts": view_cuts}),
        json!({"segments": segments.len(), "cuts": starts}),
    )
}

/// The split series of [`split_edge`] below `lake`, the split's row in the ledger — or, with
/// `elsewhere`, rows that reach another instrument only; `ledger = None`: no ledger — and with
/// `factorless = Some(i)` an action its resolution leaves without a factor, ex on session `i`.
fn alike_split(lake: &Path, ledger: Option<bool>, factorless: Option<usize>) {
    let rows = split_series("005930");
    let ex_day = rows[SPLIT_AT].0.clone();
    let missing = factorless.map(|i| rows[i].0.clone());
    install_series(lake, rows);
    if let Some(elsewhere) = ledger {
        commit_split_ledger_with(lake, "005930", &ex_day, elsewhere, missing.as_deref());
    }
}

/// The imported-history lake of [`imported_edge`] below `lake`, the split's row in the ledger.
fn alike_imported(lake: &Path, fetched_on_ex_day: bool) {
    let rows = split_series("005930");
    let ex_day = rows[SPLIT_AT].0.clone();
    install_imported(lake, rows, &ex_day, fetched_on_ex_day);
    commit_split_ledger(lake, "005930", &ex_day, false);
}

/// 200 US weekday sessions of NVDA from 2025-03-03, no ledger: the close ×2 from the 120th on
/// (nothing explains it) and no session from 2025-05-26 to 2025-06-27 (a 38-day hole).
fn alike_us(lake: &Path) {
    let hole = NaiveDate::from_ymd_opt(2025, 5, 26).unwrap()
        ..NaiveDate::from_ymd_opt(2025, 6, 30).unwrap();
    let mut months: std::collections::BTreeMap<String, Vec<BarRow>> = Default::default();
    let mut day = NaiveDate::from_ymd_opt(2025, 3, 3).unwrap();
    let mut i = 0i64;
    while i < 200 {
        let weekday = day.format("%u").to_string().parse::<u32>().unwrap() <= 5;
        if weekday && !hole.contains(&day) {
            let label = day.format("%Y-%m-%d").to_string();
            let close = (10_000 + i * 10) * if i >= 120 { 2 } else { 1 };
            months
                .entry(label[..7].to_string())
                .or_default()
                .push(us_row("NVDA", &label, close, 5_000, 0));
            i += 1;
        }
        day = day.succ_opt().unwrap();
    }
    for (month, rows) in months {
        commit(lake, &format!("market=US/tf=D1/period={month}"), rows);
    }
}

/// The lake's setups scan and the chart's setups block judge a window's continuity with one
/// function (`scan_setups::judge_window`) on their own views' segments
/// (`AdjustedSeries::segments`, one function of the view's cuts and its bars' label instants);
/// this pins what both build those from. Each fixture lane is read by the lake scan's loader
/// and by the chart at one instant: the same sessions (date and label instant) and the same
/// view cuts — KR with the split's row in the ledger, with rows that reach another instrument
/// only, with no ledger, with an action its resolution leaves without a factor, with a
/// provider's adjusted history received on the ex-date and received each session; US with no
/// ledger, a ×2 close nothing explains and a 38-day hole; US with no ledger row but a
/// fact-checked `IDENTITY_CHANGE` (33's review: the shape the identity-change rows leave). One
/// instant: the chart reads its own clock, the lake the one just before the chart's request,
/// and every fixture row was public months before either, so both read one ledger. No fixture
/// here gives a US lane ledger rows. (5a ↔ 33 2026-10-11, in place of a ≥100-lane run on the
/// real lake.)
#[test]
fn the_lake_scan_and_the_chart_cut_a_lane_alike() {
    // Market, symbol, tag, and what writes the lane below the lake.
    type Lane = (&'static str, &'static str, &'static str, fn(&Path));
    let cases: [Lane; 8] = [
        ("KR", "005930", "alike-split", |lake| {
            alike_split(lake, Some(false), None)
        }),
        ("KR", "005930", "alike-elsewhere", |lake| {
            alike_split(lake, Some(true), None)
        }),
        ("KR", "005930", "alike-no-ledger", |lake| {
            alike_split(lake, None, None)
        }),
        ("KR", "005930", "alike-factorless", |lake| {
            alike_split(lake, Some(false), Some(SPLIT_AT + 30));
        }),
        ("KR", "005930", "alike-imported-on-ex-day", |lake| {
            alike_imported(lake, true)
        }),
        ("KR", "005930", "alike-imported-each-day", |lake| {
            alike_imported(lake, false)
        }),
        ("US", "NVDA", "alike-us", alike_us),
        ("US", "ABVX", "alike-us-identity-change", |lake| {
            identity_change_lane(lake, true);
        }),
    ];
    for (market, symbol, tag, setup) in cases {
        let repo = legacy_repo::LegacyRepo::empty(tag);
        let lake = chart::lake_root(repo.root());
        std::fs::create_dir_all(&lake).unwrap();
        setup(&lake);
        let inst = analysis::instrument(Some(market), Some(symbol)).unwrap();
        let now_ns = i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        )
        .unwrap();
        let (lake_side, cut) = lake_lane_cuts(&lake, market, symbol, now_ns);
        let chart_side = chart_lane_cuts(&whole_daily_answer(repo.root(), &lake, market, &inst));
        let sessions = |side: &Value| side["sessions"].as_array().map(Vec::len);
        assert_eq!(
            sessions(&chart_side),
            sessions(&lake_side),
            "{tag}: the chart served the whole lane"
        );
        assert_eq!(
            chart_side, lake_side,
            "{tag}: the chart (left), the lake scan (right)"
        );
        println!("{tag}: {cut}, view cuts {}", lake_side["view_cuts"]);
        // Each case is the one it says (the chart's side of these is pinned above too).
        let segments = cut["segments"].as_u64().unwrap();
        let view_cuts = lake_side["view_cuts"].as_array().unwrap().len();
        match tag {
            "alike-split" => assert_eq!((segments, view_cuts), (1, 0), "{tag}: {cut}"),
            "alike-imported-on-ex-day" => assert_eq!(segments, 1, "{tag}: {cut}"),
            "alike-elsewhere" | "alike-no-ledger" | "alike-imported-each-day" => {
                assert_eq!(segments, 2, "{tag}: {cut}");
                assert_eq!(cut["cuts"][0]["reason"], "PRICE_BREAK", "{tag}");
            }
            "alike-factorless" => assert!(view_cuts >= 1, "{tag}: {cut}"),
            "alike-us-identity-change" => {
                assert_eq!((segments, view_cuts), (2, 1), "{tag}: {cut}");
                assert_eq!(cut["cuts"][0]["reason"], "PRICE_BREAK", "{tag}");
            }
            _ => {
                assert_eq!(view_cuts, 0, "{tag}: {cut}");
                assert_eq!(cut["cuts"][0]["reason"], "CALENDAR_GAP", "{tag}");
            }
        }
    }
}

// ── SB-14: a lane no ledger row reaches reads its verdicts in its own statistics ──

/// A US lane no corporate-action row reaches below `lake`: 120 weekday sessions of ABVX from
/// 2026-03-02, a 20-session triangle wave of ±6 % (continuous) and, with `verdict`, the symbol
/// master listing ABVX from 2026-01-01 and a knowable fact-checked `IDENTITY_CHANGE` on the
/// 80th session, checked five sessions later — the shape af's `IDENTITY_CHANGE` rows leave
/// (2026-10-12). Returns that session (`YYYY-MM-DD`).
fn identity_change_lane(lake: &Path, verdict: bool) -> String {
    use stock_domain::canonical::{BreakVerdictRow, break_verdict_id, break_verdicts_batch};
    use stock_domain::market::MarketId;
    use stock_lake::commit::{CommitRequest, commit_partition};
    use stock_symbol::arrow_io::{self, CommitLedger};
    use stock_symbol::{Alias, EventKind, ListingEvent, NewListingEvent, SymbolMaster, Venue};

    let mut months: std::collections::BTreeMap<String, Vec<BarRow>> = Default::default();
    let mut labels: Vec<String> = Vec::new();
    let mut day = NaiveDate::from_ymd_opt(2026, 3, 2).unwrap();
    while labels.len() < 120 {
        if day.format("%u").to_string().parse::<u32>().unwrap() <= 5 {
            let i = i64::try_from(labels.len()).unwrap();
            let label = day.format("%Y-%m-%d").to_string();
            let close = 10_000 + ((i % 20) - 10).abs() * 60;
            months
                .entry(label[..7].to_string())
                .or_default()
                .push(us_row("ABVX", &label, close, 5_000, 0));
            labels.push(label);
        }
        day = day.succ_opt().unwrap();
    }
    for (month, rows) in months {
        commit(lake, &format!("market=US/tf=D1/period={month}"), rows);
    }
    let session = labels[80].clone();
    if !verdict {
        return session;
    }
    let listed_ns = local("2026-01-01", 9, 30, -4);
    let mut master = SymbolMaster::new();
    let id = master.mint(MarketId::Us, "sb14", "sb14-rev").expect("mint");
    let listing = ListingEvent::new(NewListingEvent {
        event_id: "nas-abvx".into(),
        revision: 0,
        kind: EventKind::Listed,
        instrument: id.clone(),
        provider_id: "kis".into(),
        alias: Alias::Venue {
            venue: Venue::Nas,
            provider_symbol: "ABVX".into(),
        },
        valid_from_ns: listed_ns,
        valid_to_ns: None,
        source_id: "symbol-master-fixture".into(),
        source_revision: "universe-1".into(),
        occurred_at_ns: listed_ns,
        available_at_ns: listed_ns,
        ingested_at_ns: listed_ns,
        supersedes: None,
    })
    .expect("listing");
    arrow_io::commit(&CommitLedger {
        root: lake,
        market: MarketId::Us,
        period: "2026",
        events: &[listing],
        writer_id: "sb14",
        source_revisions: &[stock_symbol::id_scheme_marker("canonical")],
        expected_prev: 0,
    })
    .expect("the symbol master");
    let checked = local(&labels[85], 18, 0, -4);
    let verdict_id = break_verdict_id("US", id.as_str(), &session, 0);
    let row = BreakVerdictRow {
        verdict_id: &verdict_id,
        market: "US",
        instrument_id: id.as_str(),
        ticker: "ABVX",
        id_resolved_at: "SESSION",
        session_date: stock_analysis::time::parse_date(&session).expect("session"),
        verdict: "IDENTITY_CHANGE",
        evidence_url: "https://example.com/abvx",
        evidence_kind: "news",
        evidence_summary: "fixture: the ticker passed to another company",
        confidence: "HIGH",
        checker: "fixture",
        notes: None,
        source_id: "fact_check",
        source_revision: "fixture",
        checked_at_ns: checked,
        available_at_ns: checked,
        ingested_at_ns: checked,
        revision: 0,
        supersedes: None,
    };
    commit_partition(&CommitRequest {
        root: lake,
        dataset: "break_verdicts",
        partition: "market=US/period=2026",
        batches: &[break_verdicts_batch(&[row]).expect("batch")],
        schema_version: stock_lake::schema::BREAK_VERDICTS_V1,
        key_columns: &["verdict_id"],
        expected_prev: 0,
        writer_id: "sb14",
        source_revisions: &["fixture".to_string()],
        heartbeat_rows: None,
    })
    .expect("the verdict");
    session
}

/// The instrument's own statistics as the chart states them (`overlays.edge_stats.self`): the
/// bars read, the segments and their cuts, and per event group its counts and first / last
/// event day.
fn self_stats(own: &Value) -> Value {
    let groups: Vec<Value> = own["groups"]
        .as_array()
        .unwrap_or_else(|| panic!("no groups: {own:#}"))
        .iter()
        .map(|g| {
            json!([
                g["kind"],
                g["side"],
                g["condition"],
                g["events"],
                g["fails"],
                g["timeouts"],
                g["ambiguous"],
                g["censored"],
                g["first"],
                g["last"],
            ])
        })
        .collect();
    json!({
        "bars": own["bars"],
        "from": own["from"],
        "to": own["to"],
        "segments": own["segments"],
        "cuts": own["cuts"],
        "groups": groups,
    })
}

/// The same of `id` from the lake's edge job on `lake` at `now_ns`
/// (`stock_analysis::edge::run_market_with` on `MarketBasis::load` — what `stock-analysis edge`
/// commits), its groups summarized as the chart summarizes its own.
fn lake_self_stats(lake: &Path, market: &str, id: &str, now_ns: i64) -> Value {
    use stock_analysis::edge::{MarketBasis, run_market_with, summarize_groups};
    use stock_analysis::time::date_label;
    use stock_domain::market::MarketId;
    let market_id = if market == "KR" {
        MarketId::Kr
    } else {
        MarketId::Us
    };
    let bars = stock_analysis::bars::load_d1(lake, market, usize::MAX).unwrap();
    let basis = MarketBasis::load(lake, market_id, &bars, now_ns).unwrap();
    let exclude = std::collections::HashSet::new();
    let run = run_market_with(market, &bars, &exclude, 1, None, &basis).unwrap();
    let (_, edge) = run
        .instruments
        .iter()
        .find(|(name, _)| name.as_str() == id)
        .unwrap_or_else(|| panic!("{id} is not in the run: {:?}", run.skipped));
    let groups: Vec<Value> = summarize_groups(
        &[edge.events.as_slice()],
        edge.sessions.iter().copied(),
        false,
    )
    .iter()
    .map(|g| {
        let s = &g.summary;
        json!([
            g.kind.code(),
            g.side.code(),
            g.condition.code(),
            s.events,
            s.fails,
            s.timeouts,
            s.ambiguous,
            s.censored,
            s.first_day.map(date_label),
            s.last_day.map(date_label),
        ])
    })
    .collect();
    let cuts: Vec<Value> = edge
        .cuts
        .iter()
        .map(|(day, why)| json!({"at": date_label(*day), "reason": why.code()}))
        .collect();
    json!({
        "bars": edge.sessions.len(),
        "from": edge.sessions.first().map(|day| date_label(*day)),
        "to": edge.sessions.last().map(|day| date_label(*day)),
        "segments": edge.segments,
        "cuts": cuts,
        "groups": groups,
    })
}

/// SB-14 (lead 97, 2026-10-12): on a lane no corporate-action row reaches, the instrument's own
/// statistics (`overlays.edge_stats.self`) read the chart's view of it, with the verdicts that
/// reach the lane, and start at its last `IDENTITY_CHANGE`: the bars before it are another
/// security's, not this instrument's history (the drawn view cuts there too). They are the lake
/// edge job's for the same instrument on the same fixture
/// (`stock_analysis::edge::instrument_edge_view`, one rule). Before, `self` read the stored bars
/// without the verdict: all 120 bars, one segment.
#[test]
fn own_statistics_start_at_the_identity_change_a_verdict_names() {
    for verdict in [false, true] {
        let repo = legacy_repo::LegacyRepo::empty(if verdict {
            "sb14-identity"
        } else {
            "sb14-plain"
        });
        let lake = chart::lake_root(repo.root());
        std::fs::create_dir_all(&lake).unwrap();
        let session = identity_change_lane(&lake, verdict);
        let inst = analysis::instrument(Some("US"), Some("ABVX")).unwrap();
        let now_ns = i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        )
        .unwrap();
        let answer = whole_daily_answer(repo.root(), &lake, "US", &inst);
        let own = &answer["overlays"]["edge_stats"]["self"];
        assert_eq!(
            answer["price_basis"]["code"], "RAW_NO_ACTION",
            "{verdict}: no action row reaches the lane"
        );
        if verdict {
            let cuts = answer["cuts"].as_array().unwrap();
            assert_eq!(cuts.len(), 1, "{cuts:?}");
            assert_eq!(cuts[0]["trade_date"], json!(session));
            assert_eq!(cuts[0]["reason"], "VERIFIED_IDENTITY_CHANGE");
            assert_eq!(own["from"], json!(session), "{own:#}");
            assert_eq!((&own["bars"], &own["segments"]), (&json!(40), &json!(1)));
            assert_eq!(own["cuts"], json!([]));
        } else {
            assert_eq!(answer["cuts"], json!([]));
            assert_eq!((&own["bars"], &own["segments"]), (&json!(120), &json!(1)));
        }
        assert_eq!(
            self_stats(own),
            lake_self_stats(&lake, "US", "ABVX", now_ns),
            "{verdict}: the chart (left), the lake's edge job (right)"
        );
    }
}

/// One `session_deltas.v1` row of 005930 for `day` (the chart CVD's daily source): `(buy, sell,
/// other)`, the bars' volume a measured row is compared with, the quality.
struct DeltaSpec {
    day: &'static str,
    measured: bool,
    volumes: (i64, i64, i64),
    bars_volume: i64,
    quality: &'static str,
}

/// Commits `specs` into 005930's 2026 year × bucket partition of `session_deltas`.
fn install_session_deltas(lake: &Path, specs: &[DeltaSpec]) {
    use stock_domain::canonical::{SessionDeltaRow, session_delta_id, session_deltas_batch};
    use stock_lake::commit::{CommitRequest, commit_partition};
    let ids: Vec<String> = specs
        .iter()
        .map(|s| {
            let method = if s.measured {
                "MEASURED_FLOW"
            } else {
                "APPROX_BARS"
            };
            session_delta_id("KR", "005930", s.day, method, 0)
        })
        .collect();
    let rows: Vec<SessionDeltaRow<'_>> = specs
        .iter()
        .zip(&ids)
        .map(|(s, id)| {
            let (buy, sell, other) = s.volumes;
            let net = buy - sell;
            let day = NaiveDate::parse_from_str(s.day, "%Y-%m-%d").unwrap();
            let session = i32::try_from(
                day.signed_duration_since(NaiveDate::from_ymd_opt(1970, 1, 1).unwrap())
                    .num_days(),
            )
            .unwrap();
            SessionDeltaRow {
                delta_id: id,
                market: "KR",
                instrument_id: "005930",
                id_scheme: "TICKER",
                session_date: session,
                method: if s.measured {
                    "MEASURED_FLOW"
                } else {
                    "APPROX_BARS"
                },
                resolution: if s.measured { "S1" } else { "M1" },
                side_source: if s.measured {
                    "CCLD_DVSN"
                } else {
                    "BAR_POLARITY"
                },
                buy_volume: buy,
                sell_volume: sell,
                other_volume: other,
                path_high: net.max(0),
                path_low: net.min(0),
                units: 3,
                bars_volume: s.bars_volume,
                first_unit_ns: local(s.day, 9, 0, 9),
                last_unit_ns: local(s.day, 15, 30, 9),
                rule: "volume-delta.2026-10-18.1",
                source_id: if s.measured { "trade_flow" } else { "lake_m1" },
                source_revision: "fixture",
                available_at_ns: local(s.day, 20, 0, 9),
                ingested_at_ns: local(s.day, 20, 0, 9),
                quality: s.quality,
                revision: 0,
                supersedes: None,
            }
        })
        .collect();
    let batch = session_deltas_batch(&rows).unwrap();
    let partition = stock_domain::lake::session_deltas_partition_segment("KR", "2026", "005930");
    commit_partition(&CommitRequest {
        root: lake,
        dataset: "session_deltas",
        partition: &partition,
        batches: &[batch],
        schema_version: stock_lake::schema::SESSION_DELTAS_V1,
        key_columns: &["delta_id"],
        expected_prev: 0,
        writer_id: "fixture-analysis",
        source_revisions: &[],
        heartbeat_rows: None,
    })
    .unwrap();
}

/// The daily CVD reads the stored session deltas (the owner's 10-18 pane): a measured session
/// whose coverage is in the band is measured, one below it is approximate and says why, a session
/// with no row has no value and the sum starts again after it, a DEGRADED source says so, the
/// month restarts the sum.
#[test]
fn the_daily_cvd_reads_the_stored_session_deltas() {
    let repo = legacy_repo::LegacyRepo::empty("analysis-cvd-daily");
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    // Sessions 2026-03-02 .. 2026-03-06 (Mon–Fri).
    install_series(&lake, kr_series("005930", 5, 99));
    let spec = |day, measured, volumes, bars_volume, quality| DeltaSpec {
        day,
        measured,
        volumes,
        bars_volume,
        quality,
    };
    install_session_deltas(
        &lake,
        &[
            spec("2026-03-02", false, (600, 300, 100), 1_000, "HEALTHY"),
            // Covered whole: measured wins over the bars' polarity.
            spec("2026-03-03", false, (700, 200, 0), 900, "HEALTHY"),
            spec("2026-03-03", true, (500, 400, 0), 900, "HEALTHY"),
            // The socket caught 15 % of the minutes' volume: approximate, and why.
            spec("2026-03-04", false, (200, 800, 0), 1_000, "HEALTHY"),
            spec("2026-03-04", true, (100, 50, 0), 1_000, "HEALTHY"),
            // 2026-03-05: no row.
            spec("2026-03-06", false, (400, 100, 0), 500, "DEGRADED"),
        ],
    );
    let reads = analysis::InstrumentReads::new(root);
    warm(&reads, root);
    let (data, _) = chart::read_tf(&reads, &kr_samsung(), chart::Tf::D1, 10, false).unwrap();
    let cvd = &data["overlays"]["cvd"];
    assert_eq!(cvd["period"], "MONTH", "{cvd:#}");
    assert_eq!(
        cvd["basis"],
        json!(["APPROX", "MEASURED", "APPROX", null, "APPROX"])
    );
    assert_eq!(cvd["delta"], json!([300, 100, -600, null, 300]));
    assert_eq!(
        cvd["cvd"],
        json!([
            [0, 300, 0, 300],
            [300, 400, 300, 400],
            [400, 400, -200, -200],
            null,
            [0, 300, 0, 300]
        ])
    );
    assert_eq!(cvd["fresh"], json!([true, false, false, false, true]));
    assert_eq!(
        cvd["coverage_ppm"],
        json!([null, 1_000_000, 150_000, null, null])
    );
    assert_eq!(
        cvd["quality"],
        json!(["HEALTHY", "HEALTHY", "HEALTHY", null, "DEGRADED"])
    );
    let causes: Vec<Value> = cvd["spans"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["cause"].clone())
        .collect();
    assert_eq!(
        causes,
        [
            Value::Null,
            Value::Null,
            json!("FLOW_PARTIAL"),
            json!("NO_LOWER_TIMEFRAME"),
            Value::Null
        ]
    );
    assert!(
        stock_host::surface_http::blank::reasonless_nulls(cvd).is_empty(),
        "{cvd:#}"
    );
}

/// The intraday CVD is measured per bar where the collector's seconds cover the bar's volume
/// (98–102 %), approximate where they cover only part of it or none, with why; the session starts
/// the sum at 0.
#[test]
fn the_intraday_cvd_measures_a_bar_the_socket_carried_whole() {
    use stock_host::surface_http::analysis::flow_intraday::FlowLake;
    use stock_stream::flow::{FlowCommitUnit, FlowRow, FlowWriter, SIDE_CCLD_DVSN};
    let repo = legacy_repo::LegacyRepo::empty("analysis-cvd-minute");
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    let bar = |minute: u32| {
        let mut row = kr_row(
            "005930",
            "2026-09-02",
            70_000 + i64::from(minute) * 100,
            100,
        );
        row.ts_ns = local("2026-09-02", 9, minute, 9);
        row
    };
    commit(
        &lake,
        "market=KR/tf=M1/date=2026-09-02/bucket=03",
        vec![bar(0), bar(1), bar(2)],
    );
    let second = |minute: u32, s: i64, buy: i64, sell: i64| {
        let ts = local("2026-09-02", 9, minute, 9) + s * NS;
        FlowRow {
            instrument_id: "005930".to_string(),
            market: "KR".to_string(),
            ts_ns: ts,
            buy_volume: buy,
            sell_volume: sell,
            other_volume: 0,
            trades: 1,
            cttr: None,
            side_source: SIDE_CCLD_DVSN.to_string(),
            pit_available_at_ns: ts,
            ingested_at_ns: ts,
            source_id: "fixture".to_string(),
            revision: 0,
        }
    };
    let partition = stock_stream::quotes::quotes_partition(
        stock_domain::market::MarketId::Kr,
        "2026-09-02",
        "005930",
        16,
    )
    .unwrap();
    FlowWriter::new(&lake, "fixture-analysis")
        .commit(&FlowCommitUnit {
            partition,
            // 09:00 whole (60 + 40 = the bar's 100), 09:01 half (50 of 100), 09:02 none.
            rows: vec![
                second(0, 5, 60, 0),
                second(0, 30, 0, 40),
                second(1, 10, 50, 0),
            ],
            source_revisions: vec!["fixture".to_string()],
        })
        .unwrap();
    let reads = analysis::InstrumentReads::new(root);
    let flow = FlowLake {
        root: lake.clone(),
        buckets: 16,
        basis: "DEFAULT",
        note: None,
    };
    let (data, _) = chart::read_tf_page_anchored(
        &reads,
        &kr_samsung(),
        chart::Tf::M1,
        100,
        false,
        None,
        None,
        Some(&flow),
    )
    .unwrap();
    let cvd = &data["overlays"]["cvd"];
    assert_eq!(cvd["period"], "SESSION", "{cvd:#}");
    assert_eq!(cvd["basis"], json!(["MEASURED", "APPROX", "APPROX"]));
    assert_eq!(cvd["resolution"], json!(["S1", "M1", "M1"]));
    assert_eq!(cvd["delta"], json!([20, 100, 100]));
    assert_eq!(
        cvd["cvd"],
        json!([[0, 60, 0, 20], [20, 120, 20, 120], [120, 220, 120, 220]])
    );
    assert_eq!(cvd["fresh"], json!([true, false, false]));
    assert_eq!(cvd["coverage_ppm"], json!([1_000_000, 500_000, null]));
    let causes: Vec<Value> = cvd["spans"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["cause"].clone())
        .collect();
    assert_eq!(
        causes,
        [Value::Null, json!("FLOW_PARTIAL"), json!("NOT_STREAMED")]
    );
    // Without the collector's lake: approximate only, and said so.
    let (bare, _) = chart::read_tf(&reads, &kr_samsung(), chart::Tf::M1, 100, false).unwrap();
    assert_eq!(
        bare["overlays"]["cvd"]["basis"],
        json!(["APPROX", "APPROX", "APPROX"])
    );
    assert_eq!(
        bare["overlays"]["cvd"]["spans"][0]["cause"],
        "NO_FLOW_SOURCE"
    );
}

/// FIX-1025 E12 (정민님 2026-10-25 "데스크 요청 들어올 때 그 종목만"): the chart's and the quick
/// drawer's setups are judged on the instrument's first request of the session and kept
/// (`prepared.basis = ON_REQUEST`) — the next request draws the kept judgement (the same
/// `computed_at`), so the kept lane and the route's agree on every judged input (the digest).
#[test]
fn the_chart_setups_are_judged_on_the_first_request_and_kept() {
    let repo = legacy_repo::LegacyRepo::empty("analysis-kept-setups");
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    install_series(&lake, kr_series("005930", 135, 120));
    let reads = analysis::InstrumentReads::new(root);
    warm(&reads, root);
    let setups = || {
        let (data, _) = chart::read_tf(&reads, &kr_samsung(), chart::Tf::D1, 100, false).unwrap();
        data["overlays"]["setups"].clone()
    };
    let mut materializer = Materializer::new(
        root,
        Arc::new(Hub::default()),
        ProcessFacts {
            bind: "127.0.0.1:0".into(),
            started_at_us: 0,
            poll: Duration::from_millis(1000),
            assets: root.join("dist"),
            runtime: Default::default(),
        },
    );
    materializer.prime();
    let store = materializer.store();
    warm(store.instrument(), root);
    let drawer = || {
        let (drawer, _) = quick::read(&store, &kr_samsung(), ANALYSIS_NOW_US).unwrap();
        drawer["mini_chart"]["overlays"]["setups"].clone()
    };
    let first = setups();
    assert_eq!(first["prepared"]["basis"], "ON_REQUEST", "{first}");
    assert!(first["items"].is_array(), "{first}");
    assert!(
        root.join(stock_host::surface_http::prepared::DB_FILE)
            .is_file()
    );
    let again = setups();
    assert_eq!(
        again["prepared"]["computed_at"], first["prepared"]["computed_at"],
        "the kept judgement: {again}"
    );
    let mini = drawer();
    assert_eq!(mini["prepared"]["basis"], "ON_REQUEST", "{mini}");
    assert!(mini["items"].is_array(), "{mini}");
}

/// FIX-1025 E12 measurement (lead 2026-10-25 "full-scale runtime on a fixture of 2,000
/// candidates"): the premarket batch over 2,000 KR names of 320 daily bars each — every name's
/// four kinds as the scheduled job computes them, the runs row's per-kind wall time printed.
/// Without a runner deployment the plan / outlook / scenario answers are their NOT_READY shapes
/// (cheaper than on the installed runner); the setups judgement is the full one. Ignored: run by
/// name (`--ignored batch_scale`) on a quiet machine.
#[test]
#[ignore = "measurement, not a check — run by name"]
fn batch_scale_two_thousand_names() {
    const NAMES: usize = 2_000;
    const BARS: usize = 320;
    let repo = legacy_repo::LegacyRepo::empty("analysis-batch-scale");
    let root = repo.root();
    let lake = chart::lake_root(root);
    std::fs::create_dir_all(&lake).unwrap();
    // Weekdays from 2025-06-02: 320 sessions end before the KR regular-session volume date.
    let mut days = Vec::new();
    let mut day = NaiveDate::from_ymd_opt(2025, 6, 2).unwrap();
    while days.len() < BARS {
        if day.format("%u").to_string().parse::<u32>().unwrap() <= 5 {
            days.push(day.format("%Y-%m-%d").to_string());
        }
        day = day.succ_opt().unwrap();
    }
    let mut months: std::collections::BTreeMap<String, Vec<BarRow>> = Default::default();
    for k in 0..NAMES {
        let symbol = format!("{:06}", 100_000 + k);
        let drift = i64::try_from(k % 7).unwrap() * 20 + 40;
        for (i, label) in days.iter().enumerate() {
            let i = i64::try_from(i).unwrap();
            let wobble = [0, 800, 1_600, 800, 0]
                [usize::try_from((i + i64::try_from(k).unwrap()) % 5).unwrap()];
            let close = 100_000 + i * drift + wobble;
            months
                .entry(label[..7].to_string())
                .or_default()
                .push(kr_row(&symbol, label, close, 1_000 + (i % 13) * 100));
        }
    }
    let built = std::time::Instant::now();
    for (month, rows) in months {
        commit(&lake, &format!("market=KR/tf=D1/period={month}"), rows);
    }
    println!("lake written in {:?}", built.elapsed());
    let clock = std::time::Instant::now();
    prepare_all(root, "KR");
    let took = clock.elapsed();
    let conn =
        rusqlite::Connection::open(root.join(stock_host::surface_http::prepared::DB_FILE)).unwrap();
    let (names, answered, failed, kind_ms): (i64, i64, i64, String) = conn
        .query_row(
            "SELECT names, answered, failed, kind_ms FROM runs WHERE market = 'KR'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    // Which kinds the fixture answered (a kind with no runner input answers nothing, keeps no row).
    let kept: Vec<(String, i64)> = conn
        .prepare(
            "SELECT kind, count(*) FROM prepared WHERE market = 'KR' GROUP BY kind ORDER BY kind",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    println!(
        "desk-prepare KR: {names} names, {answered} answered, {failed} failed, rows kept {kept:?}, \
         {took:?} wall ({:.1} ms a name), kind_ms {kind_ms}",
        took.as_secs_f64() * 1_000.0 / f64::from(u32::try_from(names).unwrap())
    );
    assert_eq!(names, i64::try_from(NAMES).unwrap());
}

/// The premarket batch over every name of `market` below `root`, as the scheduled job runs it.
fn prepare_all(root: &Path, market: &str) {
    let _ = stock_host::surface_http::prepared::main(
        ["--repo-root", root.to_str().unwrap(), "--market", market].map(String::from),
    );
}
