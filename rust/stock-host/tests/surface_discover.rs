//! `plan/UI.md` §17 — the stage-4 read models of the 시장 후보 page: the Rust
//! runner's own candidates with the core screen (`ui.discover.v1`), the
//! watchlist heads (`ui.watchlist.v1`) and the screener blocks
//! (`ui.screener.v1`). The retired Python display scans are no source (③).
//!
//! The legacy side is the stage-1 fixture export with the watchlist columns
//! added (shapes copied from the Python export, synthetic values); the runner
//! side is a state directory the production writer filled
//! (`support/world.rs`): KR `005930` scenario-ready, KR `000660` observing,
//! KR `111111` discovered, US `AAPL` discovered.
//!
//! Goldens live in `tests/fixtures/discover/golden/` (the desk's vitest and
//! its FIXTURE mode read them); set `STOCK_HOST_UPDATE_GOLDEN=1` to rewrite
//! them, then review the diff by eye.

#[path = "support/world.rs"]
mod world;

#[path = "support/legacy_repo.rs"]
mod legacy_repo;

use std::path::{Path, PathBuf};

use legacy_repo::{FixedProcess, LegacyRepo, now_a};
use serde_json::{Value, json};
use stock_domain::candidate::{CandidateId, CandidateState};
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Money, Price};
use stock_domain::scenario::{
    Horizon, Invalidation, InvalidationKind, ScenarioCoordinates, ScenarioEnvelope,
};
use stock_domain::time::Pit4;
use stock_host::execution::{CandidateCommit, CrashPoint, TickCommit};
use stock_host::legacy_import::Importer;
use stock_host::surface_http::briefing::{self, NameIndex, View};
use stock_host::surface_http::discover::{self, DiscoverFiles};
use stock_host::surface_http::models::{Context, ModelOutput};
use stock_host::surface_http::runtime::{RuntimeConfig, RuntimeRead};
use stock_strategy::ir::RawIdentity;
use stock_strategy::lifecycle::{CandidateRecordWire, CandidateRegistry, DiscoverySignal};
use world::*;

const HOUR: i64 = 3_600_000_000_000;

fn pit(at_ns: i64) -> Pit4 {
    Pit4::new(at_ns, at_ns, at_ns, at_ns).unwrap()
}

fn discover_signal(registry: &mut CandidateRegistry, instrument: &str, at_ns: i64) -> CandidateId {
    let signal = DiscoverySignal::new(
        InstrumentId::new(instrument).unwrap(),
        "base-1",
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

fn record_of(registry: &CandidateRegistry, id: &CandidateId) -> CandidateRecordWire {
    registry
        .records()
        .into_iter()
        .find(|record| &record.id == id)
        .unwrap()
}

/// The runner's state: the KR and US Shadow accounts and four open candidates.
fn runner_world() -> (World, RuntimeConfig) {
    let mut world = World::new();
    world.initialize(&kr());
    let now = world.tick();
    world
        .runtime()
        .initialize_execution_account(&us(), Money::new(1_500_000, 2).unwrap(), now)
        .unwrap();
    let t0 = BASE_NS - 6 * HOUR;
    let mut registry = CandidateRegistry::new();
    let ready = discover_signal(&mut registry, "KR:005930", t0);
    registry
        .advance(&ready, CandidateState::Observing, t0 + HOUR)
        .unwrap();
    let scenario = ScenarioEnvelope::new(
        "scn-kr-1".into(),
        1,
        ready.clone(),
        Horizon::Days,
        "돌파 뒤 눌림 확인".into(),
        vec!["BREAKOUT_RETEST".into()],
        ScenarioCoordinates::new(
            Price::new(71_000, 0).unwrap(),
            Some(Price::new(68_500, 0).unwrap()),
            Some(Price::new(76_000, 0).unwrap()),
            "M15 종가 돌파".into(),
            BASE_NS + 72 * HOUR,
        )
        .unwrap(),
        vec![Invalidation {
            kind: InvalidationKind::PriceStop,
            spec: "close < 68500".into(),
        }],
        "S04.pm.v1".into(),
        vec![],
    )
    .unwrap();
    registry
        .attach_scenario(&ready, scenario, t0 + 2 * HOUR)
        .unwrap();
    let observing = discover_signal(&mut registry, "KR:000660", t0 + 10);
    registry
        .advance(&observing, CandidateState::Observing, t0 + HOUR + 10)
        .unwrap();
    let outside = discover_signal(&mut registry, "KR:111111", t0 + 20);
    let us_discovered = discover_signal(&mut registry, "US:AAPL", t0 + 30);
    let candidates: Vec<CandidateCommit> = [&ready, &observing, &outside, &us_discovered]
        .into_iter()
        .map(|id| CandidateCommit {
            record: record_of(&registry, id),
            expected_row_version: None,
        })
        .collect();
    let seq = world.runtime().runner_state().unwrap().issued_seq;
    let now = world.tick();
    let tick = TickCommit {
        tick_seq: u64::try_from(now.monotonic_ns).unwrap(),
        issued_seq: seq,
        journal: vec![json!({"tick": 1, "source": "discover-fixture"})],
        truth_checkpoint: None, // Explicit registry fixture, no common-truth feed delta.
        candidates,
        families: Vec::new(),
        no_trades: Vec::new(),
        allocations: Vec::new(),
        runs: Vec::new(),
        links: Vec::new(),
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
    let dir = world.dir.0.clone();
    let instrument = |id: &str, market: &str, symbol: &str| json!({"instrument_id": id, "venue_symbol": {"market": market, "symbol": symbol, "valid_from_ns": 0, "valid_to_ns": null}});
    let config_path = dir.join("shadow_config.json");
    std::fs::write(
        &config_path,
        serde_json::to_vec_pretty(&json!({
            "schema": "shadow_config.v1",
            "instruments": [
                instrument("KR:005930", "KR", "005930"),
                instrument("KR:000660", "KR", "000660"),
                instrument("KR:111111", "KR", "111111"),
                instrument("US:AAPL", "US", "AAPL"),
            ],
        }))
        .unwrap(),
    )
    .unwrap();
    let config = RuntimeConfig {
        state_dirs: vec![dir],
        shadow_configs: vec![config_path],
    };
    (world, config)
}

/// The stage-1 fixture repository with the stage-4 producer columns and files.
/// The KR HIDDEN_GEM producer snapshot (`tests/fixtures/acc_inputs/KR`, the
/// Python job's own output) re-dated to a Tuesday 2026-09-22 close, produced
/// that evening — before the tick (`now_a`, 2026-09-23 12:02 KST).
fn install_acc_snapshot(repo: &LegacyRepo) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/acc_inputs/KR");
    let source = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .find(|path| path.to_string_lossy().ends_with(".acc_inputs.v1.json"))
        .unwrap();
    let mut doc: Value = serde_json::from_slice(&std::fs::read(source).unwrap()).unwrap();
    let produced: i64 = 1_790_074_800_000_000_000; // 2026-09-22T11:00:00Z
    doc["as_of_date"] = json!("2026-09-22");
    doc["as_of_ns"] = json!(1_790_058_600_000_000_000_i64); // 15:30 KST
    doc["produced_at_ns"] = json!(produced);
    let folder = repo.root().join("data/state/acc_inputs/KR");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join(format!("2026-09-22.{produced}.acc_inputs.v1.json")),
        serde_json::to_vec(&doc).unwrap(),
    )
    .unwrap();
}

fn legacy() -> LegacyRepo {
    let repo = LegacyRepo::full("discover");
    install_acc_snapshot(&repo);
    repo.edit_snapshot(|doc| {
        doc["watchlist"]["rows"] = json!([
            {"symbol": "005930", "registered_at": "2026-09-18", "registration_source": "auto",
             "registration_reason": "screener:SCREENER_SEPA_STAGE2,SCREENER_THEME_LEADER",
             "last_seen": "2026-09-23", "active": true, "scan_strategy": "SCREENER_SEPA_STAGE2",
             "classification": null, "action_state": "setup_wait",
             "registration_provenance": {"source_context": "AUTO_SCAN", "market": "KR"},
             "price_basis": "live", "current_price": 70500.0, "current_price_asof": "2026-09-23T02:59:40+00:00",
             "current_price_stale": false, "change_pct": 0.71},
            {"symbol": "AAPL", "registered_at": "2026-09-19", "registration_source": "manual",
             "registration_reason": "수동 등록", "last_seen": "2026-09-22", "active": true,
             "classification": "CORE_ADMISSION", "action_state": "monitor", "registration_provenance": null,
             "price_basis": "close", "current_price": 231.5, "current_price_asof": "2026-09-22T20:00:00+00:00",
             "current_price_stale": true, "change_pct": -0.4},
            {"symbol": "000660", "registered_at": "2026-09-10", "registration_source": "auto",
             "registration_reason": null, "last_seen": "2026-09-11", "active": false,
             "price_basis": "live", "current_price": null, "current_price_asof": null,
             "current_price_stale": true, "change_pct": null},
            {"symbol": "ZZZZ9", "registered_at": "2026-09-01", "registration_source": "manual",
             "registration_reason": null, "active": true, "current_price": null},
            "not a row"
        ]);
        doc["watchlist_news"] = json!({
            "schema": "watchlist_news.v1", "status": "OK", "source": "Naver News Search API + Finnhub company-news",
            "generated_at_utc": "2026-09-23T02:58:00+00:00", "symbol_count": 3, "failed_symbols": ["ZZZZ9"],
            "blank_reason": null, "health": "LIVE", "as_of": "2026-09-23T02:58:00+00:00", "error": null, "error_code": null,
            "rows": [
                {"symbol": "005930", "market": "KR", "status": "OK", "items": [
                    {"title": "older", "url": "https://news.example/1", "published_at": "2026-09-22T09:00:00+09:00", "source": "Naver News Search"},
                    {"title": "newer", "url": "https://news.example/2", "published_at": "2026-09-23T10:00:00+09:00", "source": "Naver News Search"},
                    {"title": "plain http", "url": "http://news.example/3", "published_at": "2026-09-23T08:00:00+09:00", "source": "Naver News Search"},
                    {"title": "oldest", "url": "https://news.example/4", "published_at": "2026-09-20T09:00:00+09:00", "source": "Naver News Search"}
                ]},
                {"symbol": "AAPL", "market": "US", "status": "OK", "items": [
                    {"title": "Apple", "url": "https://news.example/a", "published_at": "2026-09-22T21:00:00+00:00", "source": "Finnhub"}
                ]}
            ]
        });
    });
    // The US core screen (its first rows) in the analysis lake, the KR tag-edge report; no KR core
    // screen. A screen is stored with the producers' writer (`stock_analysis::core_screen::put`).
    let lake = repo.root().join(discover::CORE_LAKE);
    let us_row = |symbol: &str,
                  name: &str,
                  sector: &str,
                  score: f64,
                  families: Value,
                  axes: Value,
                  flags: Value,
                  reasons: Value,
                  cap: Value| {
        let values: serde_json::Map<String, Value> = axes
            .as_object()
            .unwrap()
            .keys()
            .map(|k| (k.clone(), Value::Null))
            .collect();
        json!({
            "symbol": symbol, "name": name, "board": "", "sector": sector, "sector_code": "",
            "percentile_basis": "SECTOR", "sector_group_size": 40, "composite_score": score,
            "family_scores": families, "axis_percentiles": axes, "axis_values": values,
            "market_cap_100m": null, "median_turnover_krw": null, "close": null, "close_date": "",
            "fiscal_period_end": "", "months_accumulated": null, "flags": flags,
            "blank_reasons": reasons, "market": "US", "exchange": "NASDAQ", "market_cap_usd": cap
        })
    };
    let us_core = json!({
        "schema": "core_screen.v1", "market": "US", "trading_date": "2026-09-22",
        "generated_at_utc": "2026-09-23T01:00:00+00:00", "price_asof": "20260922",
        "value_asof": "20260922", "sector_asof": "20260922",
        "momentum_window": ["20250918", "20260325"],
        "weights": {"value": 0.35, "quality": 0.35, "momentum": 0.2}, "design_weight_covered": 0.9,
        "effective_axis_exposure": {}, "fiscal_vintage_counts": {},
        "missing_design_axes": ["investment_asset_growth_0.10"],
        "universe_count": 6177, "ranked_count": 2, "top_n": 50, "notes": [],
        "exclusion_reason_counts": {"sec_facts_missing": 1926, "family_missing:value": 2408, "sector_blank": 185},
        "rows": [
            us_row("AAPL", "Apple Inc. - Common Stock", "Technology", 96.9,
                   json!({"value": 95.8, "quality": 99.9, "momentum": 93.8}),
                   json!({"earnings_yield_ttm": 95.8, "book_to_price": null}),
                   json!(["thin_liquidity"]), json!(["book_to_price_unavailable"]), json!(3.5e12)),
            us_row("QQQQ1", "Producer Only Co", "Health Care", 95.1,
                   json!({"value": 90.0, "quality": 97.0, "momentum": 91.0}), json!({}),
                   json!([]), json!([]), Value::Null)
        ],
        "exclusions": [{"symbol": "X", "name": "", "reasons": ["sector_blank"]}],
        "realized_axis_exposure": {"price_yield": 0.4, "quality_non_price": 0.35, "momentum": 0.25}
    });
    stock_analysis::core_screen::put(&lake, &us_core.to_string(), 1).expect("store the US screen");
    // The KR tag edge as `stock-analysis tag-edge` commits it (one significant row of two).
    let edge_row = |tag: &str,
                    n_days: usize,
                    treat_n: u64,
                    treat: f64,
                    control: f64,
                    edge: f64,
                    q: Option<f64>,
                    sig: bool| {
        stock_analysis::tag_edge::EdgeRow {
            tag: tag.into(),
            family: "breakout_volume".into(),
            n_days,
            n_informative: n_days,
            treat_n,
            treat_hits: 0,
            control_n: 0,
            control_hits: 0,
            pooled_treat_rate: Some(treat),
            pooled_control_rate: Some(control),
            edge: Some(edge),
            odds_ratio_mh: None,
            p_value: q,
            q_value: q,
            significant: sig,
            all_days_zero_treatment: false,
        }
    };
    let day = chrono::NaiveDate::from_ymd_opt(2026, 9, 22).unwrap();
    let run = stock_analysis::tag_edge::MarketRun {
        market: "KR".into(),
        as_of_ns: 1_790_074_800_000_000_000,
        as_of_day: stock_analysis::time::date32(day),
        computed_at_ns: 1,
        sources: Vec::new(),
        cost: "test".into(),
        observations: Vec::new(),
        verdict: None,
        edges: Some(stock_analysis::tag_edge::EdgeReport {
            label: stock_analysis::tag_edge::EDGE_LABEL,
            fdr_method: "bhy",
            fdr_level: 0.1,
            n_tags: 99,
            n_tags_in_fdr_family: 55,
            fdr_families: std::collections::BTreeMap::from([("base", 55)]),
            n_significant: 1,
            rows: vec![
                edge_row(
                    "VOLUME_MONEY_SURGE_DETECTED",
                    8,
                    53,
                    0.528,
                    0.266,
                    0.259,
                    Some(0.03),
                    true,
                ),
                edge_row(
                    "GAPDOWN_RECLAIM_DETECTED",
                    8,
                    1,
                    1.0,
                    0.29,
                    0.73,
                    None,
                    false,
                ),
            ],
        }),
        lake_last_day: None,
        sessions: 0,
        blank_reason: None,
        d1_sessions: Default::default(),
    };
    stock_analysis::tag_edge::commit_run(&lake, &run).expect("store the KR tag edge");
    repo
}

struct Built {
    kr: ModelOutput,
    us: ModelOutput,
    watchlist: ModelOutput,
    screener: ModelOutput,
}

fn build(repo: &LegacyRepo, config: &RuntimeConfig) -> Built {
    let mut importer = Importer::new(repo.root());
    importer.poll_at(now_a());
    let ctx = Context::new(&importer, &FixedProcess::gone(), now_a());
    let s = &importer.sources;
    let names = NameIndex::build(&s.kr_master.outcome, &s.us_master.outcome);
    let view = View::new(&ctx, &names);
    let read = RuntimeRead::poll(config, now_a());
    let mut files = DiscoverFiles::default();
    files.refresh(repo.root(), config, now_a());
    // The ④ batch runs on its own thread: read the settled screen.
    assert!(files.charts.settle(std::time::Duration::from_secs(300)));
    Built {
        kr: discover::discover(&view, &read, &files, "KR"),
        us: discover::discover(&view, &read, &files, "US"),
        watchlist: discover::watchlist(&view, &read),
        screener: discover::screener(&view, &files),
    }
}

// ── goldens ─────────────────────────────────────────────────────────────────

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/discover/golden")
}

/// Temp paths become `<state>` (the runner's) and `<repo>` (the legacy root),
/// and a Windows path separator `/` — the goldens are the same on every OS.
fn normalized(value: &Value, state: &Path, repo: &Path) -> Value {
    let mut raw = serde_json::to_string(value).unwrap();
    for (path, token) in [(state, "<state>"), (repo, "<repo>")] {
        let text = path.display().to_string();
        raw = raw
            .replace(&text.replace('\\', "\\\\"), token)
            .replace(&text, token);
    }
    serde_json::from_str(&raw.replace("\\\\", "/")).unwrap()
}

fn golden(name: &str, output: &ModelOutput, state: &Path, repo: &Path) -> Value {
    let files: Vec<Value> = output
        .files
        .iter()
        .map(|f| json!({"name": f.name, "path": f.path, "status": f.status.code(), "blank_reason": f.blank_reason}))
        .collect();
    let actual = normalized(&json!({"data": output.data, "files": files}), state, repo);
    let path = golden_dir().join(format!("{name}.json"));
    if std::env::var_os("STOCK_HOST_UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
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
    fn first_difference(actual: &Value, expected: &Value, path: &str) -> Option<String> {
        if actual == expected {
            return None;
        }
        match (actual, expected) {
            (Value::Object(a), Value::Object(e)) => {
                let keys: std::collections::BTreeSet<_> = a.keys().chain(e.keys()).collect();
                for key in keys {
                    match (a.get(key), e.get(key)) {
                        (Some(a), Some(e)) => {
                            if let Some(diff) = first_difference(a, e, &format!("{path}/{key}")) {
                                return Some(diff);
                            }
                        }
                        (a, e) => {
                            return Some(format!("{path}/{key}: actual={a:?}, expected={e:?}"));
                        }
                    }
                }
            }
            (Value::Array(a), Value::Array(e)) if a.len() == e.len() => {
                for (i, (a, e)) in a.iter().zip(e).enumerate() {
                    if let Some(diff) = first_difference(a, e, &format!("{path}/{i}")) {
                        return Some(diff);
                    }
                }
            }
            _ => return Some(format!("{path}: actual={actual}, expected={expected}")),
        }
        None
    }
    if let Some(diff) = first_difference(&actual, &expected, "") {
        panic!("golden {name} differs at {diff}");
    }
    actual
}

#[test]
fn golden_discover_models_are_the_runners_list() {
    let (world, config) = runner_world();
    let repo = legacy();
    let built = build(&repo, &config);
    let state = world.dir.0.clone();
    let kr = golden("discover_kr", &built.kr, &state, repo.root())["data"].clone();
    let us = golden("discover_us", &built.us, &state, repo.root())["data"].clone();
    let watch = golden("watchlist", &built.watchlist, &state, repo.root())["data"].clone();
    let screener = golden("screener", &built.screener, &state, repo.root())["data"].clone();

    // The retired display scans are no source (③): no scan head, rows, funnel
    // or facets — the market's candidates are the runner's own discovery
    // (`KR:111111` as well), with each market's runner count.
    for key in [
        "scan",
        "rows",
        "funnel",
        "facets",
        "rows_blank_reason",
        "runner_join_blank_reason",
    ] {
        assert!(kr.get(key).is_none(), "KR {key}");
        assert!(us.get(key).is_none(), "US {key}");
    }
    for (market, runner) in [("KR", 3), ("US", 1)] {
        let counts = &kr["counts"][market];
        assert_eq!(counts, &json!({"runner": runner}), "{counts}");
    }
    for data in [&kr, &us] {
        assert!(
            !data["gaps"]
                .as_array()
                .unwrap()
                .iter()
                .any(|g| g["field"] == "scan")
        );
    }
    // SB-52: every blank of the four models says why.
    for (name, data) in [
        ("discover_kr", &kr),
        ("discover_us", &us),
        ("watchlist", &watch),
        ("screener", &screener),
    ] {
        let unreasoned = stock_host::surface_http::blank::reasonless_nulls(data);
        assert!(
            unreasoned.is_empty(),
            "{name}: null without a reason at {unreasoned:?}"
        );
    }
    assert_eq!(kr["runner"]["rows"].as_array().unwrap().len(), 3);
    let samsung = kr["runner"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["symbol"] == "005930")
        .unwrap();
    assert_eq!(samsung["state"], "SCENARIO_READY");
    assert_eq!(samsung["entry_state"], "WATCH");
    assert_eq!(kr["core"]["status"], "MISSING");
    assert!(kr["core"]["rows"].is_null());

    // The US: the runner's own discovery (AAPL) as the market's candidates.
    assert_eq!(us["runner"]["rows"].as_array().unwrap().len(), 1);
    assert_eq!(us["runner"]["rows"][0]["symbol"], "AAPL");
    assert_eq!(us["runner"]["rows"][0]["state"], "DISCOVERED");
    assert_eq!(us["core"]["status"], "PRESENT");
    assert_eq!(
        us["core"]["file"],
        "data/lake/analysis/core_screen/market=US/date=2026-09-22"
    );
    assert_eq!(
        us["core"]["rows"][1]["name"], "Producer Only Co",
        "producer name when the dictionary has none"
    );

    // The watchlist was the retired Python runner's: no rows, no counts, the
    // reason — and its section state says the producer is retired.
    assert!(watch["rows"].is_null() && watch["counts"].is_null());
    assert_eq!(watch["rows_blank_reason"], discover::WATCHLIST_RETIRED);
    assert_eq!(watch["state"]["health"], "RETIRED_PRODUCER");
    assert!(watch["gaps"][0]["field"] == "rows");

    // The screener: no receipts block (they were the retired scan's), the
    // significant tags only, one 종목 발굴 table per market (FIX-1021 B5) —
    // no separate factor or hidden-gem block.
    for market in ["KR", "US"] {
        let m = &screener["markets"][market];
        assert!(m.get("receipts").is_none());
        assert!(m.get("factor_screen").is_none() && m.get("hidden_gem").is_none());
    }
    let edge = &screener["markets"]["KR"]["tag_edge"];
    assert_eq!(edge["significant"].as_array().unwrap().len(), 1);
    assert_eq!(edge["report_date"], "2026-09-22");
    assert!(screener["markets"]["US"]["tag_edge"].is_null());

    // KR: the HIDDEN_GEM snapshot judged for the day after its as-of (no KR
    // core screen in the fixture): ① met (the interim cash-flow TTM), ② not
    // met (a broker opinion in six months), ③ met (a direct buyback whose
    // acquisition runs, an institutional streak) → 꿀종목 · 실적·재무 우량 · 촉매, no grade
    // while ④ is open.
    let kr = &screener["markets"]["KR"]["discover"];
    assert_eq!(kr["hidden_gem"]["decision_date"], "2026-09-23");
    assert_eq!(kr["hidden_gem"]["as_of_date"], "2026-09-22");
    assert!(kr["core_screen"].is_null());
    let samsung = kr["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["code"] == "005930")
        .expect("005930 stands in a group");
    assert_eq!(
        samsung["groups"],
        json!(["HIDDEN_GEM", "QUALITY", "CATALYST"])
    );
    // The buyback runs; the institution side bought 5 shares (5,000 = 1 % of the
    // 500,000 average traded value) on every session — a streak that counts.
    assert_eq!(samsung["catalyst_kinds"], json!(["BUYBACK", "FLOW_STREAK"]));
    assert_eq!(samsung["grade"], Value::Null);
    assert_eq!(samsung["conditions"]["quality"]["verdict"], "MET");
    assert_eq!(samsung["conditions"]["neglect"]["verdict"], "NOT_MET");
    assert_eq!(samsung["conditions"]["catalyst"]["verdict"], "MET");
    assert_eq!(samsung["conditions"]["chart"]["verdict"], "UNKNOWN");
    // A met condition carries the parts that meet it, each with value, source and as-of.
    let quality = samsung["conditions"]["quality"]["parts"].as_array().unwrap();
    assert_eq!(quality.len(), 4);
    for part in quality {
        assert_eq!(part["verdict"], "MET");
        assert!(!part["value"].as_str().unwrap().is_empty(), "{part}");
        assert!(part["source"].as_str().unwrap().contains("dart_openapi"), "{part}");
        assert_eq!(part["as_of"], "2026-06-30");
    }
    let buyback = &samsung["conditions"]["catalyst"]["parts"][0];
    assert_eq!(buyback["id"], "catalyst.buyback");
    assert!(buyback["value"].as_str().unwrap().contains("2026-08-20 공시"));
    // Every instrument the table does not list is counted, with the line.
    assert!(kr["undecided"]["line"].as_str().unwrap().starts_with("판정 불가 "));
    assert!(kr.get("open_rulings").is_none());
    // The US: no snapshot, the factor screen alone — 팩터 상위 rows, the
    // producer's raw values on each.
    let us = &screener["markets"]["US"]["discover"];
    assert!(us["hidden_gem"].is_null());
    assert!(
        us["hidden_gem_blank_reason"]["text"]
            .as_str()
            .unwrap()
            .contains("ingest_acc_inputs --market US")
    );
    assert_eq!(
        us["core_screen"]["exclusion_top"][0],
        json!({"reason": "family_missing:value", "count": 2408})
    );
    for row in us["rows"].as_array().unwrap() {
        assert_eq!(row["groups"], json!(["FACTOR_TOP"]), "{row}");
        assert!(row["factor"]["position"].as_i64().unwrap() <= discover::FACTOR_TOP);
        assert!(row["factor"].get("axis_values").is_some());
    }
}

/// Without a runner deployment the runner block is unknown (`null` + reason),
/// not "no runner candidate" (`[]`).
#[test]
fn an_unreadable_runner_is_unknown_not_empty() {
    let repo = legacy();
    let built = build(&repo, &RuntimeConfig::default());
    let kr = &built.kr.data;
    assert!(kr["runner"]["rows"].is_null());
    assert_eq!(kr["runner"]["runtime_source"]["status"], "NOT_CONFIGURED");
    assert_eq!(kr["counts"]["KR"]["runner"], Value::Null);
    assert!(built.watchlist.data["runner_join_blank_reason"].is_string());
}

/// No export: the discover models do not read it (the runner's list and the
/// core screen stand), and the watchlist's rows stay `null` with the reason.
#[test]
fn a_missing_export_leaves_the_runner_list() {
    let (_world, config) = runner_world();
    let repo = legacy();
    repo.remove(stock_host::legacy_import::SourceId::SurfaceSnapshot);
    let built = build(&repo, &config);
    assert_eq!(built.kr.data["runner"]["rows"].as_array().unwrap().len(), 3);
    assert_eq!(built.kr.data["counts"]["KR"]["runner"], 3);
    assert!(built.watchlist.data["rows"].is_null());
    assert!(built.watchlist.data["rows_blank_reason"].is_string());
}

/// Briefing H (`ui.candidate_row.v1`): each market is the runner's own open
/// candidates in the runner's order (no scan block), and `view=top5` keeps
/// the first rows and says how many there were.
#[test]
fn the_briefing_candidates_are_the_runners_own() {
    let (_world, config) = runner_world();
    let repo = legacy();
    let mut importer = Importer::new(repo.root());
    importer.poll_at(now_a());
    let ctx = Context::new(&importer, &FixedProcess::gone(), now_a());
    let s = &importer.sources;
    let names = NameIndex::build(&s.kr_master.outcome, &s.us_master.outcome);
    let view = View::new(&ctx, &names);
    let read = RuntimeRead::poll(&config, now_a());
    let mut top = briefing::candidates(&view, Some(2));
    discover::apply_runner_candidates(&mut top, &read, &names, Some(2));
    let kr = &top.data["markets"]["KR"];
    assert_eq!(
        kr.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["runner"]
    );
    let runner = &kr["runner"];
    assert_eq!(runner["order"], discover::RUNNER_ORDER);
    assert!(runner.get("not_in_scan").is_none());
    let rows = runner["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(runner["rows_total_count"], 3);
    assert_eq!(runner["rows_truncated"], true);
    let created: Vec<&str> = rows
        .iter()
        .map(|r| r["created_at"].as_str().unwrap())
        .collect();
    assert!(
        created[0] >= created[1],
        "newest discovered first: {created:?}"
    );
    assert!(rows.iter().all(|r| r.get("candidate_grade").is_some()));
    assert_eq!(
        top.data["markets"]["US"]["runner"]["rows"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(top.files.iter().any(|f| f.name == "runtime_db"));
}
