//! `plan/UI.md` §17 — the stage-4 read models of the 시장 후보 page: the Rust
//! runner's own candidates with the core screen (`ui.discover.v1`) and the screener blocks
//! (`ui.screener.v1`: the tag edge and the 꿀종목 list). The retired Python display scans are
//! no source (③); the retired watchlist's model (`ui.watchlist.v1`) went with its sections
//! (FIX-1021 B6).
//!
//! The legacy side is the stage-1 fixture export with the watchlist columns
//! added (shapes copied from the Python export, synthetic values); the runner
//! side is a state directory the production writer filled
//! (`support/world.rs`): KR `005930` scenario-ready, KR `000660` observing,
//! KR `111111` discovered, US `AAPL` discovered. The KR 꿀종목 rows are the
//! producer's own writer's (`stock_analysis::honey::rows_of`) committed to the
//! temporary root's features lake, with a symbol master naming their ids; the
//! US has no `scrin_honey` set.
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
        day: Default::default(),
        execution_cursor: None,
        candidates,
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

fn utc_ns(day: &str, hour: u32, minute: u32) -> i64 {
    chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
        .unwrap()
        .and_hms_opt(hour, minute, 0)
        .unwrap()
        .and_utc()
        .timestamp_nanos_opt()
        .unwrap()
}

/// The KR codes the 꿀종목 fixture names, in the symbol master's minting order.
const HONEY_CODES: [&str; 10] = [
    "005930", "000660", "111111", "222222", "444444", "666666", "333333", "777777", "555555",
    "888888",
];

/// The KR `scrin_honey` set as the story run commits it — the producer's own row writer
/// (`stock_analysis::honey::rows_of`) on story columns built here — and a symbol master naming the
/// ids (`KR-…` → KRX code). Two sessions, each run at 21:30 KST:
///
/// * 2026-09-21: `005930` S (listed since 2026-09-17 by its earlier run), `555555` S, `000660` A.
/// * 2026-09-22 21:30 KST: `005930` S (since carried), `000660` A, then a rerun an hour later
///   grading it S (the newest row of the session wins, listed since 2026-09-22), `111111` ·
///   `222222` · `444444` · `666666` S (`666666` without its price states), `333333` A, `777777`
///   with no company item known (no score). `555555` is not judged on 2026-09-22.
///
/// Every S company has the earnings (a turnaround) and the cash quality known and the three
/// filings items unknown (`WINDOW_SHORT`); the earnings-yield percentile sets the score.
fn install_honey(repo: &LegacyRepo) {
    use stock_analysis::feature_commit::{commit_features, month_of};
    use stock_analysis::honey::{Prior, SET_HONEY, rows_of};
    use stock_analysis::screen_sources::PriceStates;
    use stock_analysis::story_inputs::Cause;
    use stock_domain::lake::instrument_features_segment;
    use stock_domain::market::MarketId;
    use stock_symbol::arrow_io::{self, CommitLedger};
    use stock_symbol::{Alias, EventKind, ListingEvent, NewListingEvent, SymbolMaster, Venue};

    let listed_ns = utc_ns("2025-01-02", 0, 0);
    let mut master = SymbolMaster::new();
    let mut ids = std::collections::BTreeMap::new();
    let mut events = Vec::new();
    for code in HONEY_CODES {
        let id = master
            .mint(MarketId::Kr, "honey-fixture", "honey-fixture-rev")
            .expect("mint");
        events.push(
            ListingEvent::new(NewListingEvent {
                event_id: format!("krx-{code}"),
                revision: 0,
                kind: EventKind::Listed,
                instrument: id.clone(),
                provider_id: "kis".into(),
                alias: Alias::Venue {
                    venue: Venue::Krx,
                    provider_symbol: code.into(),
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
            .expect("listing"),
        );
        ids.insert(code, id.as_str().to_owned());
    }
    arrow_io::commit(&CommitLedger {
        root: &repo.root().join("data/lake/canonical"),
        market: MarketId::Kr,
        period: "2025",
        events: &events,
        writer_id: "honey-fixture",
        source_revisions: &[stock_symbol::id_scheme_marker("canonical")],
        expected_prev: 0,
    })
    .expect("the symbol master");

    let company = |pctile: Option<f64>| -> std::collections::BTreeMap<String, Result<f64, String>> {
        let Some(pctile) = pctile else {
            return std::collections::BTreeMap::new();
        };
        [
            ("eg_turnaround", Ok(1.0)),
            ("eg_oi_yoy_pct", Ok(12.0)),
            ("eg_rev_yoy_pct", Ok(5.0)),
            ("q_cash_quality", Ok(1.0)),
            ("q_ey_pctile", Ok(pctile)),
            ("q_earn_yield", Ok(0.08)),
            ("cf_count", Err("WINDOW_SHORT")),
            ("ac_clear", Err("WINDOW_SHORT")),
            ("it_treasury_60d", Err("WINDOW_SHORT")),
        ]
        .into_iter()
        .map(|(field, value)| (field.to_owned(), value.map_err(str::to_owned)))
        .collect()
    };
    let price = Ok(PriceStates {
        ext200_pct: 6.0,
        off_high_pct: -35.0,
        trend_up: true,
    });
    let mut rows = Vec::new();
    let mut write = |code: &str,
                     ts_ns: i64,
                     session: i64,
                     pctile: Option<f64>,
                     price: &Result<PriceStates, Cause>,
                     prior: Option<Prior>| {
        rows_of(
            MarketId::Kr,
            &ids[code],
            (ts_ns, ts_ns + 60_000_000_000),
            session,
            &company(pctile),
            price,
            prior.as_ref(),
            &mut rows,
        );
    };
    let old = utc_ns("2026-09-21", 12, 30);
    let new = utc_ns("2026-09-22", 12, 30);
    let rerun = utc_ns("2026-09-22", 13, 30);
    let since_0917 = Prior {
        session: 20_260_918,
        listed: true,
        since: Some(20_260_917),
    };
    write(
        "005930",
        old,
        20_260_921,
        Some(1.0),
        &price,
        Some(since_0917),
    );
    write("555555", old, 20_260_921, Some(1.0), &price, None);
    write("000660", old, 20_260_921, Some(0.0), &price, None);
    let carried = Prior {
        session: 20_260_921,
        listed: true,
        since: Some(20_260_917),
    };
    let not_listed = Prior {
        session: 20_260_921,
        listed: false,
        since: None,
    };
    write("005930", new, 20_260_922, Some(1.0), &price, Some(carried));
    write(
        "000660",
        new,
        20_260_922,
        Some(0.0),
        &price,
        Some(not_listed),
    );
    write(
        "000660",
        rerun,
        20_260_922,
        Some(0.75),
        &price,
        Some(not_listed),
    );
    write("111111", new, 20_260_922, Some(0.5), &price, None);
    write("222222", new, 20_260_922, Some(0.5), &price, None);
    write("444444", new, 20_260_922, Some(1.0), &price, None);
    write(
        "666666",
        new,
        20_260_922,
        Some(0.5),
        &Err(Cause::D1HistoryShort),
        None,
    );
    write("333333", new, 20_260_922, Some(0.0), &price, None);
    write("777777", new, 20_260_922, None, &price, None);
    // The evidence gate (honey.2026-10-27.2): the cash quality known, the earnings growth not —
    // scored, not graded (근거 부족), counted under `SHORT`.
    let mut no_growth = company(Some(0.75));
    no_growth.retain(|field, _| !field.starts_with("eg_"));
    rows_of(
        MarketId::Kr,
        &ids["888888"],
        (new, new + 60_000_000_000),
        20_260_922,
        &no_growth,
        &price,
        None,
        &mut rows,
    );
    commit_features(
        &repo.root().join("data/lake/features"),
        rows,
        |row| {
            Ok(instrument_features_segment(
                MarketId::Kr,
                SET_HONEY,
                &month_of(row.ts_ns)?,
            ))
        },
        "honey-fixture",
        &["fixture".to_string()],
        false,
    )
    .expect("the KR scrin_honey set");
}

fn legacy() -> LegacyRepo {
    let repo = LegacyRepo::full("discover");
    install_honey(&repo);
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
    files.refresh(repo.root());
    Built {
        kr: discover::discover(&view, &read, &files, "KR", None),
        us: discover::discover(&view, &read, &files, "US", None),
        screener: discover::screener(&view, &read, &files),
    }
}

/// The codes of a 꿀종목 block's rows, in its order.
fn honey_codes(block: &Value) -> Vec<&str> {
    block["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["code"].as_str().unwrap())
        .collect()
}

fn honey_row<'a>(block: &'a Value, code: &str) -> &'a Value {
    block["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["code"] == code)
        .unwrap_or_else(|| panic!("{code} listed"))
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
    // SB-52: every blank of the three models says why.
    for (name, data) in [
        ("discover_kr", &kr),
        ("discover_us", &us),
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

    // The screener: no receipts block (they were the retired scan's), the
    // significant tags only, one 꿀종목 list per market — the retired 종목 발굴
    // table's groups, factor cell and hidden-gem head are gone.
    for market in ["KR", "US"] {
        let m = &screener["markets"][market];
        assert!(m.get("receipts").is_none());
        assert!(m.get("factor_screen").is_none() && m.get("hidden_gem").is_none());
    }
    let edge = &screener["markets"]["KR"]["tag_edge"];
    assert_eq!(edge["significant"].as_array().unwrap().len(), 1);
    assert_eq!(edge["report_date"], "2026-09-22");
    assert!(screener["markets"]["US"]["tag_edge"].is_null());

    // KR: the newest session's run (2026-09-22), its newest row of each name (000660's rerun).
    let kr = &screener["markets"]["KR"]["discover"];
    for key in [
        "groups",
        "hidden_gem",
        "core_screen",
        "chart_batch",
        "undecided",
    ] {
        assert!(kr.get(key).is_none(), "retired {key}");
    }
    assert_eq!(kr["rule"], stock_strategy::playbook::story::HONEY_RULE);
    assert_eq!(kr["session"], "2026-09-22");
    assert_eq!(kr["produced_at"], "2026-09-22T13:31:00.000000Z");
    assert_eq!(
        kr["counts"],
        json!({
            "names": 9, "scored": 8, "listed": 6,
            "grades": {"S": 6, "A": 1, "B": 0, "C": 0, "SHORT": 1},
            "status": {"CANDIDATE": 0, "HELD": 0, "SETUP_BELOW": 0, "WAITING": 6},
            "tags": {"CHEAP": 5, "PULLBACK": 5, "NEAR_HIGH": 0},
        })
    );
    // The listed names only (grade S, not `333333` A or `777777` unscored; not `555555`, which
    // the newest session did not judge): one status (the runner holds no card or lot here), the
    // score high to low, then the code.
    assert_eq!(
        honey_codes(kr),
        ["005930", "444444", "000660", "111111", "222222", "666666"]
    );
    let samsung = honey_row(kr, "005930");
    assert_eq!(samsung["name"], "삼성전자");
    assert_eq!(samsung["grade"], "S");
    assert_eq!(samsung["status"], "WAITING");
    assert!(samsung["card_grade"].is_null());
    assert_eq!(samsung["card_grade_blank_reason"]["code"], "NOT_APPLICABLE");
    // `since` is the producer's carry; `days` counts both ends — calendar days, the fixture's
    // deployment having no trading-day calendar (the gap says why).
    assert_eq!(samsung["since"], "2026-09-17");
    assert_eq!(samsung["days"], 6);
    assert_eq!(kr["days_basis"], "CALENDAR_DAYS");
    let gaps = kr["gaps"].as_array().unwrap();
    assert!(gaps.iter().any(|g| g["field"] == "days"), "{gaps:?}");
    // No KR core screen in the fixture: no sector, and why.
    assert!(samsung["sector"].is_null());
    assert!(gaps.iter().any(|g| g["field"] == "sector"), "{gaps:?}");
    // Each company item: its f, or no f and the producer's cause.
    let items = samsung["items"].as_array().unwrap();
    let ids: Vec<&str> = items.iter().map(|i| i["id"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        [
            "earn_growth",
            "quality",
            "catalyst_filing",
            "insider_treasury",
            "adverse_clear"
        ]
    );
    assert_eq!(items[0]["f"], 1.0);
    assert!(items[0]["cause"].is_null());
    assert_eq!(items[2]["cause"], "WINDOW_SHORT");
    assert!(items[2]["f"].is_null());
    assert_eq!(
        samsung["tags"],
        json!({"cheap": true, "pullback": true, "near_high": false})
    );
    // 000660: its rerun graded it S, listed from this session.
    let hynix = honey_row(kr, "000660");
    assert_eq!(hynix["since"], "2026-09-22");
    assert_eq!(hynix["days"], 1);
    // 666666 without its price states: the cause, and the tags that need them unknown.
    let short = honey_row(kr, "666666");
    assert!(short["ext200_pct"].is_null());
    assert!(
        short["ext200_pct_blank_reason"]["text"]
            .as_str()
            .unwrap()
            .contains("D1_HISTORY_SHORT")
    );
    assert!(short["tags"]["cheap"].is_null() && short["tags"]["near_high"].is_null());
    // The rows page as the screener's other rows did (`/api/v1/screener/rows`).
    let mut published = built.screener.data.clone();
    let kept = discover::take_rows(&mut published, "s1".into());
    assert_eq!(
        published["markets"]["KR"]["discover"]["rows_paged"],
        json!({"total": 6, "snapshot": "s1"})
    );
    let page = discover::rows_page(&kept, "KR", 0);
    assert_eq!(page["rows"].as_array().unwrap().len(), 6);
    assert_eq!(page["page"]["total"], 6);
    // The US: no `scrin_honey` set — the block null with why, never an empty list.
    let us = &screener["markets"]["US"];
    assert!(us["discover"].is_null());
    assert_eq!(us["discover_blank_reason"]["code"], "NOT_READY");
    assert!(
        us["discover_blank_reason"]["text"]
            .as_str()
            .unwrap()
            .contains("scrin_honey")
    );
    let files: Vec<(&str, &str)> = built
        .screener
        .files
        .iter()
        .map(|f| (f.name, f.status.code()))
        .collect();
    assert!(files.contains(&("scrin_honey_kr", "OK")), "{files:?}");
    assert!(files.contains(&("scrin_honey_us", "MISSING")), "{files:?}");
}

/// The runner's own facts beside each 꿀종목 (CONTRACT §3): an A/B card in the runner's latest
/// day record = `CANDIDATE` with that card (the better of two), a held name = `HELD` (ahead of
/// its C name), a C/D name = `SETUP_BELOW`, else `WAITING`; the list in that order.
#[test]
fn honey_rows_carry_the_runners_status() {
    use stock_domain::sqlite::day_records::{CandidateDay, CandidateNames};
    let mut world = World::new();
    world.initialize(&kr());
    let mut fill = ScriptAdapter::filling("F-honey");
    world.buy("W01", "i-honey", "lot-honey", 10, &mut fill, 10);
    let card = |strategy: &str, setup: &str, grade: &str, score_ppm: u32| CandidateDay {
        session: "2026-09-23".into(),
        market: "KR".into(),
        symbol: "KR:000660".into(),
        strategy: strategy.into(),
        setup: setup.into(),
        grade: grade.into(),
        score_ppm,
        s_ppm: None,
        p_ppm: Some(score_ppm),
        w_ppm: None,
        indicators_json: "[]".into(),
        scenario_json: None,
        stock_grade: None,
        stock_grade_json: None,
    };
    let day = stock_host::execution::DayRecords {
        candidates: vec![
            card("S05_BREAKOUT@1.0.0", "BRK", "B", 690_000),
            card("S03S_SWING_PULLBACK_BUY@1.6.0", "PB_PULL", "A", 712_000),
        ],
        names: vec![CandidateNames {
            session: "2026-09-23".into(),
            market: "KR".into(),
            grade: "C".into(),
            symbols: vec!["KR:111111".into(), "KR:005930".into()],
        }],
        ..stock_host::execution::DayRecords::default()
    };
    let issued = world.runtime().runner_state().unwrap().issued_seq;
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
    let dir = world.dir.0.clone();
    let config_path = dir.join("shadow_config.json");
    let instruments: Vec<Value> = ["005930", "000660", "111111", "222222", "444444", "666666"]
        .into_iter()
        .map(|code| json!({"instrument_id": format!("KR:{code}"), "venue_symbol": {"market": "KR", "symbol": code, "valid_from_ns": 0, "valid_to_ns": null}}))
        .collect();
    std::fs::write(
        &config_path,
        serde_json::to_vec(&json!({"schema": "shadow_config.v1", "instruments": instruments}))
            .unwrap(),
    )
    .unwrap();
    let config = RuntimeConfig {
        state_dirs: vec![dir],
        shadow_configs: vec![config_path],
    };
    let repo = legacy();
    let built = build(&repo, &config);
    let kr = &built.screener.data["markets"]["KR"]["discover"];
    assert_eq!(
        honey_codes(kr),
        ["000660", "005930", "111111", "444444", "222222", "666666"]
    );
    let hynix = honey_row(kr, "000660");
    assert_eq!(hynix["status"], "CANDIDATE");
    assert_eq!(hynix["card_grade"], "A");
    assert_eq!(hynix["strategy"], "S03S_SWING_PULLBACK_BUY@1.6.0");
    assert_eq!(hynix["setup"], "PB_PULL");
    let samsung = honey_row(kr, "005930");
    assert_eq!(samsung["status"], "HELD");
    assert!(samsung["strategy"].is_null());
    let below = honey_row(kr, "111111");
    assert_eq!(below["status"], "SETUP_BELOW");
    assert!(below["card_grade"].is_null(), "no letter outside A/B");
    assert_eq!(below["card_grade_blank_reason"]["code"], "NOT_APPLICABLE");
    assert_eq!(honey_row(kr, "444444")["status"], "WAITING");
    assert_eq!(
        kr["counts"]["status"],
        json!({"CANDIDATE": 1, "HELD": 1, "SETUP_BELOW": 1, "WAITING": 3})
    );
    assert_eq!(kr["runner_session"], "2026-09-23");
    let unreasoned = stock_host::surface_http::blank::reasonless_nulls(&built.screener.data);
    assert!(unreasoned.is_empty(), "{unreasoned:?}");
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
    // The 꿀종목 rows stand; their runner status is unknown with why — never `WAITING`.
    let honey = &built.screener.data["markets"]["KR"]["discover"];
    assert_eq!(honey["rows"].as_array().unwrap().len(), 6);
    let row = &honey["rows"][0];
    assert!(row["status"].is_null());
    assert_eq!(row["status_blank_reason"]["code"], "UNJUDGEABLE");
    // Every status key stays, uncounted (null with why) — never 0.
    for status in ["CANDIDATE", "HELD", "SETUP_BELOW", "WAITING"] {
        assert!(honey["counts"]["status"][status].is_null(), "{status}");
        assert_eq!(
            honey["counts"]["status"][format!("{status}_blank_reason")]["code"],
            "UNJUDGEABLE"
        );
    }
    assert!(stock_host::surface_http::blank::reasonless_nulls(&built.screener.data).is_empty());
}

/// No export: the discover models do not read it (the runner's list and the
/// core screen stand).
#[test]
fn a_missing_export_leaves_the_runner_list() {
    let (_world, config) = runner_world();
    let repo = legacy();
    repo.remove(stock_host::legacy_import::SourceId::SurfaceSnapshot);
    let built = build(&repo, &config);
    assert_eq!(built.kr.data["runner"]["rows"].as_array().unwrap().len(), 3);
    assert_eq!(built.kr.data["counts"]["KR"]["runner"], 3);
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
    discover::apply_runner_candidates(&mut top, &read, &names, Some(2), None);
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
