//! `ui.runtime_holding_events.v1` — the Rust Shadow runner's own holdings joined with the
//! collected event caches (STR-9), over a state directory the production writers filled.
//!
//! The book is `support/world.rs`'s two in-process services: a KR and a US Shadow account opened
//! through `initialize_execution_account`, one KR BUY through the whole execution path
//! (reserve → execd → fill → lot) and the runtime's own heartbeat. The event caches are the
//! collector's files (`kr_earnings_calendar.json`, `kr_holding_status.v1.json`) under a separate
//! repository root.
//!
//! Goldens (`tests/fixtures/runtime/golden/runtime_holding_events_*.json`, the desk's vitest and
//! FIXTURE mode read them) — `STOCK_HOST_UPDATE_GOLDEN=1` rewrites them.

#[path = "support/world.rs"]
mod world;

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::numeric::Money;
use stock_host::surface_http::briefing::NameIndex;
use stock_host::surface_http::runtime::holding_events::holding_events;
use stock_host::surface_http::runtime::{RuntimeConfig, local_date};
use world::*;

const SEC_US: i64 = 1_000_000;
/// Just after the world's own instants: the heartbeat is fresh.
const NOW_US: i64 = BASE_NS / 1_000 + SEC_US;

struct Fixture {
    world: World,
    config: RuntimeConfig,
    root: PathBuf,
}

fn shadow_config(dir: &Path) -> PathBuf {
    let instrument = |id: &str, market: &str, symbol: &str| json!({"instrument_id": id, "venue_symbol": {"market": market, "symbol": symbol, "valid_from_ns": 0, "valid_to_ns": null}});
    let path = dir.join("shadow_config.json");
    std::fs::write(
        &path,
        serde_json::to_vec(&json!({
            "schema": "shadow_config.v1",
            "instruments": [
                instrument("KR:005930", "KR", "005930"),
                instrument("KR:000660", "KR", "000660"),
                instrument("US:AAPL", "US", "AAPL"),
            ],
        }))
        .unwrap(),
    )
    .unwrap();
    path
}

fn fixture() -> Fixture {
    let mut world = World::new();
    world.initialize(&kr());
    let now = world.tick();
    world
        .runtime()
        .initialize_execution_account(&us(), Money::new(1_500_000, 2).unwrap(), now)
        .unwrap();
    let mut adapter = ScriptAdapter::filling("fill-kr-1");
    world.buy("W01", "i-kr-1", "lot-kr-1", 30, &mut adapter, 1);
    let now = world.tick();
    world
        .runtime()
        .write_runtime_heartbeat(4101, 7, ExecutionMode::Shadow, now)
        .unwrap();
    let root = world.dir.0.join("repo");
    std::fs::create_dir_all(root.join("data/state")).unwrap();
    let config = RuntimeConfig {
        state_dirs: vec![world.dir.0.clone()],
        shadow_configs: vec![shadow_config(&world.dir.0)],
    };
    Fixture {
        world,
        config,
        root,
    }
}

fn today() -> String {
    local_date("KR", NOW_US * 1_000).unwrap()
}

fn write(root: &Path, name: &str, value: &Value) {
    std::fs::write(
        root.join("data/state").join(name),
        serde_json::to_vec(value).unwrap(),
    )
    .unwrap();
}

/// The collector's files: the calendar covers the held 005930 (estimated for today) and a
/// symbol not held; the status file observed 005930 halted.
fn collect(root: &Path) {
    let today = today();
    write(
        root,
        "kr_earnings_calendar.json",
        &json!({
            "schema": "kr_earnings_calendar.v2",
            "kst_date": today, "generated_at_utc": "2023-11-14T21:00:00+00:00", "source": "test",
            "by_symbol": {
                "000660": {"symbol": "000660", "date": today, "basis": "pattern", "estimated": true,
                           "n_samples": 8, "deadline": "2024-01-14"},
                "005930": {"symbol": "005930", "date": today, "basis": "pattern", "estimated": true,
                           "n_samples": 8, "deadline": "2024-01-14"},
            },
            "unavailable": {},
        }),
    );
    write(
        root,
        "kr_holding_status.v1.json",
        &json!({
            "schema": "kr_holding_status.v1", "kst_date": today,
            "fetched_at_utc": "2023-11-14T21:00:00+00:00",
            "targets": {"status": "OK", "blank_reason": null, "symbols": ["005930"]},
            "lookup": {"status": "OK", "blank_reason": null},
            "rows": [{"symbol": "005930", "status": "OBSERVED",
                      "block_reasons": ["거래정지(temp_stop_yn)"]}],
        }),
    );
}

fn read(fx: &Fixture, market: &str, now_us: i64) -> (Value, Vec<(String, String)>) {
    let (data, files) = holding_events(
        &fx.config,
        &NameIndex::default(),
        &fx.root,
        Some(market),
        now_us,
    )
    .unwrap();
    let files = files
        .iter()
        .map(|f| (f.name.to_string(), f.status.code().to_string()))
        .collect();
    (data, files)
}

/// `{data, files}` with the state directory as `<state>` (a golden pins the file, not this
/// platform's separator or the temporary directory).
fn golden(name: &str, fx: &Fixture, market: &str, now_us: i64) -> Value {
    let (data, files) = holding_events(
        &fx.config,
        &NameIndex::default(),
        &fx.root,
        Some(market),
        now_us,
    )
    .unwrap();
    let state = fx.world.dir.0.display().to_string();
    let files: Vec<Value> = files
        .iter()
        .map(|f| {
            let path = f.path.replace(&state, "<state>").replace('\\', "/");
            json!({"name": f.name, "path": path, "status": f.status.code(), "blank_reason": f.blank_reason})
        })
        .collect();
    let raw = serde_json::to_string(&json!({"data": data, "files": files})).unwrap();
    let raw = raw
        .replace(&state.replace('\\', "\\\\"), "<state>")
        .replace(&state, "<state>");
    let actual: Value = serde_json::from_str(&raw).unwrap();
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
fn golden_holding_events_serving_and_stopped() {
    let fx = fixture();
    collect(&fx.root);
    let kr = golden("runtime_holding_events_kr", &fx, "KR", NOW_US);
    assert_eq!(kr["data"]["holdings_source"]["status"], "SERVING");
    let us = golden("runtime_holding_events_us", &fx, "US", NOW_US);
    assert_eq!(us["data"]["holdings"], json!([]));
    let stopped = golden(
        "runtime_holding_events_kr_stopped",
        &fx,
        "KR",
        NOW_US + 60 * SEC_US,
    );
    assert_eq!(stopped["data"]["holdings"], Value::Null);
    // SB-52: every blank says why (a stopped runner's book reason on every cell hanging on it).
    for (name, model) in [
        ("runtime_holding_events_kr", &kr),
        ("runtime_holding_events_us", &us),
        ("runtime_holding_events_kr_stopped", &stopped),
    ] {
        let unreasoned = stock_host::surface_http::blank::reasonless_nulls(&model["data"]);
        assert!(
            unreasoned.is_empty(),
            "{name}: null without a reason at {unreasoned:?}"
        );
    }
}

#[test]
fn kr_holdings_are_the_runners_lots_joined_with_the_collected_sources() {
    let fx = fixture();
    collect(&fx.root);
    let (data, files) = read(&fx, "KR", NOW_US);
    let source = &data["holdings_source"];
    assert_eq!(source["kind"], "RUST_RUNTIME");
    assert_eq!(source["status"], "SERVING", "{source}");
    assert_eq!(source["account_id"], ACCOUNT_KR);
    assert_eq!(source["heartbeat"]["execution_mode"], "SHADOW");
    let holdings = data["holdings"].as_array().unwrap();
    assert_eq!(holdings.len(), 1, "{data}");
    assert_eq!(holdings[0]["instrument_id"], "KR:005930");
    assert_eq!(holdings[0]["symbol"], "005930");
    assert_eq!(holdings[0]["lot_count"], 1);
    assert_eq!(data["symbols"], json!(["005930"]));

    let axes = &data["axes"];
    let earnings = &axes["earnings"];
    assert_eq!(earnings["status"], "LIVE", "{earnings}");
    // Only the held symbol, with the calendar's own labels.
    assert_eq!(earnings["rows"].as_array().unwrap().len(), 1);
    assert_eq!(earnings["rows"][0]["symbol"], "005930");
    assert_eq!(earnings["rows"][0]["estimated"], true);
    assert_eq!(data["earnings_today"], json!(["005930"]));
    assert_eq!(axes["trading_halt"]["status"], "LIVE");
    assert_eq!(axes["trading_halt"]["rows"][0]["symbol"], "005930");
    assert_eq!(axes["management_designation"]["rows"], json!([]));
    assert_eq!(axes["management_designation"]["symbol_count"], 1);
    // The ex-dividend axis reads the ledger (DAT-13): this world has none and its deployment no
    // KR calendar, so the axis is PARTIAL with both reasons — never "no dividend".
    assert_eq!(axes["ex_dividend"]["status"], "PARTIAL");
    let reason = axes["ex_dividend"]["blank_reason"].as_str().unwrap();
    assert!(reason.contains("배당 원장 행 없음"), "{reason}");
    assert_eq!(
        axes["ex_dividend"]["symbols_without_ledger_rows"],
        json!(["005930"])
    );
    assert_eq!(axes["accumulate_review"]["status"], "ABSENT");
    for name in ["runtime_db", "kr_earnings_calendar", "kr_holding_status"] {
        assert!(
            files.iter().any(|(n, s)| n == name && s == "OK"),
            "{name}: {files:?}"
        );
    }

    // The status file not collected yet: both status axes UNAVAILABLE, not "not designated".
    std::fs::remove_file(fx.root.join("data/state/kr_holding_status.v1.json")).unwrap();
    let (data, _) = read(&fx, "KR", NOW_US);
    assert_eq!(data["axes"]["trading_halt"]["status"], "UNAVAILABLE");
    assert_eq!(data["axes"]["trading_halt"]["rows"], Value::Null);
    // A damaged one is BROKEN; the earnings axis is unaffected.
    write(
        &fx.root,
        "kr_holding_status.v1.json",
        &json!({"schema": "other"}),
    );
    let (data, _) = read(&fx, "KR", NOW_US);
    assert_eq!(data["axes"]["management_designation"]["status"], "BROKEN");
    assert_eq!(data["axes"]["earnings"]["status"], "LIVE");
    // A held symbol the collection skipped: unobserved, so UNAVAILABLE with the reason.
    write(
        &fx.root,
        "kr_holding_status.v1.json",
        &json!({"schema": "kr_holding_status.v1", "kst_date": today(),
                "targets": {"status": "NOT_CONFIGURED", "blank_reason": "러너 배포 미지정"},
                "lookup": {"status": "OK"}, "rows": []}),
    );
    let (data, _) = read(&fx, "KR", NOW_US);
    let halt = &data["axes"]["trading_halt"];
    assert_eq!(halt["status"], "UNAVAILABLE");
    assert_eq!(halt["unobserved_symbols"], json!(["005930"]));
    assert!(
        halt["blank_reason"]
            .as_str()
            .unwrap()
            .contains("러너 배포 미지정")
    );
}

/// FIX-1025 E18: a lot whose shares are all sold (qty 0, the row not yet closed) is not a holding
/// — the desk said "보유 10종목" with 5 held.
#[test]
fn a_lot_sold_down_to_zero_is_not_a_holding() {
    let fx = fixture();
    collect(&fx.root);
    fx.world
        .db(stock_runtime::lifecycle::ServiceKind::Runtime)
        .execute(
            "UPDATE open_positions SET qty_raw = 0, state_revision = state_revision + 1",
            [],
        )
        .unwrap();
    let (data, _) = read(&fx, "KR", NOW_US);
    assert_eq!(data["holdings_source"]["status"], "SERVING", "{data}");
    assert_eq!(data["holdings"], json!([]), "{data}");
    assert_eq!(data["symbols"], json!([]), "{data}");
}

#[test]
fn each_market_reads_its_own_account() {
    let fx = fixture();
    collect(&fx.root);
    let (data, files) = read(&fx, "US", NOW_US);
    assert_eq!(data["holdings_source"]["status"], "SERVING");
    assert_eq!(data["holdings_source"]["account_id"], ACCOUNT_US);
    // The US account holds nothing: an empty list read from a serving runner, said so.
    assert_eq!(data["holdings"], json!([]));
    assert!(data["holdings_blank_reason"].as_str().is_some());
    assert_eq!(data["axes"]["trading_halt"]["status"], "UNSUPPORTED");
    // OVERHAUL-1103 O-17: the US earnings axis reads earnings_events.v1 — none written here.
    assert_eq!(data["axes"]["earnings"]["status"], "MISSING");
    assert_eq!(data["earnings_today"], Value::Null);
    // The KR caches are not a US source.
    assert!(
        !files.iter().any(|(n, _)| n.starts_with("kr_")),
        "{files:?}"
    );
}

#[test]
fn a_runner_that_stopped_is_not_serving_never_empty() {
    let fx = fixture();
    collect(&fx.root);
    // The heartbeat is a minute old: the runner is not running.
    let (data, _) = read(&fx, "KR", NOW_US + 60 * SEC_US);
    assert_eq!(data["holdings_source"]["status"], "RUNTIME_NOT_SERVING");
    assert!(
        data["holdings_source"]["blank_reason"]
            .as_str()
            .unwrap()
            .contains("heartbeat")
    );
    assert_eq!(data["holdings"], Value::Null, "unknown, not nothing held");
    assert_eq!(data["symbols"], Value::Null);
    assert_eq!(data["axes"]["earnings"]["status"], "NOT_READY");
    assert_eq!(data["axes"]["earnings"]["rows"], Value::Null);
    assert_eq!(data["axes"]["trading_halt"]["status"], "NOT_READY");
    assert_eq!(data["earnings_today"], Value::Null);
}

#[test]
fn a_damaged_or_absent_store_is_unreadable_and_nothing_is_written() {
    let fx = fixture();
    let dir = fx.world.dir.0.join("damaged");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("runtime.sqlite"),
        b"not a database at all, just bytes",
    )
    .unwrap();
    let config = RuntimeConfig {
        state_dirs: vec![dir.clone()],
        shadow_configs: vec![],
    };
    let (data, files) =
        holding_events(&config, &NameIndex::default(), &fx.root, Some("KR"), NOW_US).unwrap();
    assert_eq!(data["holdings_source"]["status"], "RUNTIME_UNREADABLE");
    assert_eq!(data["holdings"], Value::Null);
    assert!(
        files
            .iter()
            .any(|f| f.name == "runtime_db" && f.status.code() == "UNREADABLE")
    );
    let mut left: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(
        left,
        vec!["runtime.sqlite".to_string()],
        "the reader created files"
    );

    // No deployment named: NOT_CONFIGURED.
    let (data, _) = holding_events(
        &RuntimeConfig::default(),
        &NameIndex::default(),
        &fx.root,
        Some("KR"),
        NOW_US,
    )
    .unwrap();
    assert_eq!(data["holdings_source"]["status"], "NOT_CONFIGURED");
    assert_eq!(data["holdings"], Value::Null);
    // A market outside the contract is refused.
    assert!(
        holding_events(
            &fx.config,
            &NameIndex::default(),
            &fx.root,
            Some("JP"),
            NOW_US
        )
        .is_err()
    );
}

/// The `ex_dividend` join (DAT-13): a held venue symbol reaches its canonical id through the
/// ledger's ticker windows, only rows knowable at the request (DELIVERY clock) count, the KR
/// ex-date is placed on the calendar, and the KR ledger without DART dividend decisions is short.
#[test]
fn ex_dividend_joins_held_symbols_to_the_ledger_as_known_now() {
    use stock_data::adjust::{Cash, ExDateBasis, Knowable, RawAction};
    use stock_domain::canonical::{CorporateActionKind, date32_from_iso};
    use stock_domain::market::MarketId;
    use stock_domain::quality::Quality;
    use stock_host::legacy_import::desk_projection::holdings::{Book, DividendSource, Holding};
    use stock_host::surface_http::runtime::holding_events::dividend_source;

    let d = |iso: &str| date32_from_iso(iso).unwrap();
    let action =
        |id: &str, source: &str, record: &str, cash: Option<i64>, knowable: Knowable| RawAction {
            action_row_id: format!("{id}:DIVIDEND:r0"),
            action_id: id.into(),
            instrument_id: "KR-000000001".into(),
            kind: CorporateActionKind::Dividend,
            ex_date: None,
            record_date: Some(d(record)),
            ratio: None,
            cash: cash.map(|raw| Cash {
                raw,
                scale: 0,
                currency: "KRW".into(),
            }),
            knowable,
            ingested_at_ns: 0,
            source_id: source.into(),
            source_revision: "fixture".into(),
            revision: 0,
            supersedes: None,
            quality: Quality::Healthy,
        };
    // 2026-10-07 12:00 KST.
    let now_ns = 1_791_342_000_000_000_000;
    let ledger = stock_analysis::price_basis::Ledger::from_parts(
        vec![
            action("ksd:1", "kis_ksd", "2026-10-30", Some(361), Knowable::At(1)),
            // Received after the request: not read.
            action(
                "ksd:2",
                "kis_ksd",
                "2026-11-13",
                Some(100),
                Knowable::At(now_ns + 1),
            ),
        ],
        vec![("005930".into(), "KR-000000001".into(), 0, None)],
    );
    let held = |symbol: &str| Holding {
        instrument_id: format!("KR:{symbol}"),
        symbol: Some(symbol.into()),
        name: Value::Null,
        blank_reason: None,
        position_ids: vec!["p".into()],
        opened_at: None,
        strategies: vec![],
    };
    let book = Book::Held(vec![held("005930"), held("000660")]);
    let weekdays = |date: chrono::NaiveDate| {
        use chrono::Datelike;
        Some(!matches!(
            date.weekday(),
            chrono::Weekday::Sat | chrono::Weekday::Sun
        ))
    };
    let DividendSource::Read {
        by_symbol,
        coverage_gap,
        calendar_gap,
    } = dividend_source(&ledger, MarketId::Kr, &book, now_ns, &weekdays, None)
    else {
        panic!("read");
    };
    let (id, events) = &by_symbol["005930"];
    assert_eq!(id, "KR-000000001");
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].ex_date, Some(d("2026-10-29")));
    assert_eq!(
        events[0].ex_date_basis,
        Some(ExDateBasis::RecordDateSettlement)
    );
    assert!(!by_symbol.contains_key("000660"));
    assert!(coverage_gap.unwrap().contains("DART"), "KSD alone is short");
    assert_eq!(calendar_gap, None);
}
