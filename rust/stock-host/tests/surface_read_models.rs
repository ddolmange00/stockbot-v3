//! `plan/UI.md` §14 read models over the legacy importer: Python parity,
//! goldens, the adopted review findings (S1/S2/S3) and hostile inputs
//! (missing, corrupt, stale, empty).
//!
//! `tests/fixtures/legacy/python_expected.json` was produced by
//! `gen_python_expected.py`, which called the real Python dashboard functions on
//! the same synthetic `sources/`; the Rust ports must give the same answers.
//! The Python dashboard is deleted (STR-25), so that file is a frozen golden.
//! Goldens live in `tests/fixtures/legacy/golden/`; set
//! `STOCK_HOST_UPDATE_GOLDEN=1` to rewrite them, then review the diff by eye.

#[path = "support/legacy_repo.rs"]
mod legacy_repo;

use legacy_repo::{FixedProcess, LegacyRepo, fixtures, now_a, now_b};
use serde_json::{Value, json};
use stock_host::legacy_import::py::{parse_iso_text, rfc3339_micros};
use stock_host::legacy_import::rules::{self, Snapshot, data_freshness, derive_alerts};
use stock_host::legacy_import::universe::{self, UniverseItem};
use stock_host::legacy_import::{Changed, Importer, Outcome, SourceId};
use stock_host::surface_http::briefing::{self, NameIndex, View};
use stock_host::surface_http::envelope::SourceFile;
use stock_host::surface_http::market_context::LakeFeatures;
use stock_host::surface_http::models::{self, Context, HealthFacts, ModelOutput};

fn python() -> Value {
    let text = std::fs::read_to_string(fixtures().join("python_expected.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn imported(repo: &LegacyRepo) -> Importer {
    let mut importer = Importer::new(repo.root());
    importer.poll_at(now_a());
    importer
}

fn at(text: &str) -> i64 {
    parse_iso_text(text).unwrap()
}

fn files_json(files: &[SourceFile]) -> Value {
    Value::Array(
        files
            .iter()
            .map(|file| {
                json!({
                    "name": file.name,
                    "path": file.path,
                    "status": file.status.code(),
                    "blank_reason": file.blank_reason,
                })
            })
            .collect(),
    )
}

fn golden(name: &str, actual: &Value) {
    let path = fixtures().join("golden").join(format!("{name}.json"));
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

fn model_golden(name: &str, output: &ModelOutput) {
    golden(
        name,
        &json!({"data": output.data, "files": files_json(&output.files)}),
    );
}

fn built_with(importer: &Importer, now: i64, process: &FixedProcess) -> (ModelOutput, ModelOutput) {
    let ctx = Context::new(importer, process, now);
    // The fixture root has no lake (never refreshed): VIX and the USD/KRW fallback say so. The
    // lake-backed items are `surface_market_context.rs`'s.
    let lake = LakeFeatures::new(importer.root());
    (models::safety(&ctx), models::index_strip(&ctx, &lake, None))
}

fn built(importer: &Importer, now: i64) -> (ModelOutput, ModelOutput) {
    built_with(importer, now, &FixedProcess::gone())
}

fn item<'a>(strip: &'a ModelOutput, key: &str) -> &'a Value {
    strip.data["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["key"] == key)
        .unwrap_or_else(|| panic!("no item {key}"))
}

fn reason(value: &Value) -> &str {
    value["blank_reason"].as_str().unwrap_or("")
}

// ------------------------------------------------------------ Python parity

#[test]
fn search_matches_python_universe_reader_case_by_case() {
    let repo = LegacyRepo::full("search-parity");
    let importer = imported(&repo);
    let cases = python()["search"].as_array().unwrap().clone();
    assert!(cases.len() >= 30);
    for case in cases {
        let query = case["q"].as_str().unwrap();
        let limit = case["limit"].as_i64().unwrap();
        let result = universe::search(
            &importer.sources.kr_master.outcome,
            &importer.sources.us_master.outcome,
            query,
            limit,
        );
        let actual = json!({
            "query": result.query,
            "results": result.results.iter().map(|row: &&UniverseItem| json!({
                "code": row.code, "name": row.name, "market": row.market,
                "analysis_market": row.analysis_market,
            })).collect::<Vec<_>>(),
            "universe_count": result.universe_count,
            "blank_reason": result.blank_reason,
        });
        let expected = json!({
            "query": case["query"],
            "results": case["results"],
            "universe_count": case["universe_count"],
            "blank_reason": case["blank_reason"],
        });
        assert_eq!(actual, expected, "search {query:?} limit {limit}");
    }
}

fn freshness_json(freshness: &rules::Freshness) -> Value {
    json!({
        "level": freshness.level,
        "reason": freshness.reason,
        "age_minutes": freshness.age_minutes,
        "broken_sections": freshness.broken_sections,
        "stale_sections": freshness.stale_sections,
        "unsupported_sections": freshness.unsupported_sections,
    })
}

fn python_freshness(expected: &Value) -> Value {
    json!({
        "level": expected["level"],
        "reason": expected["reason"],
        "age_minutes": expected["age_minutes"],
        "broken_sections": expected["broken_sections"],
        "stale_sections": expected["stale_sections"],
        "unsupported_sections": expected["unsupported_sections"],
    })
}

fn alerts_json(alerts: &[rules::Alert]) -> Value {
    Value::Array(
        alerts
            .iter()
            .map(|alert| json!({"code": alert.code, "severity": alert.severity, "detail": alert.detail}))
            .collect(),
    )
}

#[test]
fn freshness_and_alerts_match_python_at_both_clocks_and_offline() {
    let expected = python();
    let repo = LegacyRepo::full("freshness-parity");
    let importer = imported(&repo);
    for (tag, now) in [("A", now_a()), ("B", now_b())] {
        let snapshot = Snapshot::classify(&importer.sources.surface.outcome);
        let freshness = data_freshness(&snapshot, now);
        assert_eq!(
            freshness_json(&freshness),
            python_freshness(&expected["surface"][tag]["freshness"]),
            "freshness {tag}"
        );
        // The Python reader's FALLBACK_IN_USE alerts are dropped on the Rust side (FIX-1021 B6:
        // the FALLBACK level and its alerts went with the retired producers).
        let python_alerts: Vec<Value> = expected["surface"][tag]["alerts"]
            .as_array()
            .expect("python alerts")
            .iter()
            .filter(|alert| {
                !alert["code"]
                    .as_str()
                    .is_some_and(|code| code.starts_with("FALLBACK_IN_USE"))
            })
            .cloned()
            .collect();
        assert_eq!(
            alerts_json(&derive_alerts(&snapshot, &freshness)),
            Value::Array(python_alerts),
            "alerts {tag}"
        );
    }
    let empty = LegacyRepo::empty("freshness-offline");
    let importer = imported(&empty);
    let snapshot = Snapshot::classify(&importer.sources.surface.outcome);
    let freshness = data_freshness(&snapshot, now_a());
    assert_eq!(
        freshness_json(&freshness),
        python_freshness(&expected["surface"]["offline"]["freshness"])
    );
    assert_eq!(
        alerts_json(&derive_alerts(&snapshot, &freshness)),
        expected["surface"]["offline"]["alerts"]
    );
}

#[test]
fn owner_controls_and_watchdog_match_python() {
    let expected = python();
    let repo = LegacyRepo::full("rules-parity");
    let importer = imported(&repo);
    let s = &importer.sources;

    let owner = rules::owner_requests(&s.owner_requests.outcome);
    let python_owner = &expected["owner_requests"];
    assert_eq!(owner.status, python_owner["status"]);
    assert_eq!(json!(owner.open), python_owner["open_count"]);
    assert_eq!(json!(owner.attention), python_owner["attention_count"]);
    assert_eq!(json!(owner.blank_reason), python_owner["blank_reason"]);
    // Same rows, same order; `since` is the same instant, re-spelled RFC 3339 (§14).
    let python_items: Vec<Value> = python_owner["requests"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let since = row["since_utc"]
                .as_str()
                .and_then(parse_iso_text)
                .and_then(rfc3339_micros);
            json!([row["request_id"], row["title"], row["severity"], since])
        })
        .collect();
    let items: Vec<Value> = owner
        .items
        .iter()
        .map(|item| json!([item.id, item.title, item.severity, item.since]))
        .collect();
    assert_eq!(items, python_items);

    // The VIX term-structure parity (`expected["vix"]`) retired with the file's producer
    // (2026-10-18): VIX is the lake's KIS daily close.
    for (tag, now) in [("A", now_a()), ("B", now_b())] {
        let controls = &expected["controls"][tag];
        assert_eq!(
            json!(rules::kill_active(&s.kill_switch.outcome, now)),
            controls["kill_active"],
            "kill {tag}"
        );
        // The fixture pause has no auto_release_at, so the dashboard's shared
        // rule and the core reader agree on it.
        assert_eq!(
            json!(rules::pause_active(&s.entry_pause.outcome)),
            controls["entry_paused"],
            "pause {tag}"
        );
    }

    let watchdog = rules::runner_watchdog(&s.watchdog_stamp.outcome, &s.watchdog_ledger.outcome);
    let python_watchdog = &expected["watchdog"];
    assert_eq!(json!(watchdog.available), python_watchdog["available"]);
    assert_eq!(json!(watchdog.verdict), python_watchdog["verdict"]);
    assert_eq!(
        json!(watchdog.heartbeat_age_sec),
        python_watchdog["heartbeat_age_sec"]
    );
    assert_eq!(
        json!(watchdog.runner_alive),
        python_watchdog["runner_alive"]
    );
    assert_eq!(
        json!(watchdog.last_check_at),
        python_watchdog["last_check_at"]
    );
    assert_eq!(
        json!(watchdog.blank_reason),
        python_watchdog["blank_reason"]
    );
}

// ------------------------------------------------------------------ goldens

/// SB-52: every `null` a model publishes carries its reason.
fn reasoned(name: &str, output: &ModelOutput) {
    let unreasoned = stock_host::surface_http::blank::reasonless_nulls(&output.data);
    assert!(
        unreasoned.is_empty(),
        "{name}: null without a reason at {unreasoned:?}"
    );
}

#[test]
fn read_models_match_their_goldens() {
    let repo = LegacyRepo::full("golden");
    let importer = imported(&repo);
    let (safety, strip) = built(&importer, now_a());
    reasoned("safety_now_a", &safety);
    reasoned("index_strip_now_a", &strip);
    model_golden("safety_now_a", &safety);
    model_golden("index_strip_now_a", &strip);
    let (safety, strip) = built(&importer, now_b());
    reasoned("safety_now_b", &safety);
    reasoned("index_strip_now_b", &strip);
    // The legacy kill switch auto-released by now_b: off, so no reason of its own to show.
    assert_eq!(
        safety.data["kill"]["reason_blank_reason"]["code"],
        "NOT_APPLICABLE"
    );
    model_golden("safety_now_b", &safety);
    model_golden("index_strip_now_b", &strip);

    let s = &importer.sources;
    let dictionary = models::dictionary(&s.kr_master.outcome, &s.us_master.outcome);
    golden(
        "symbol_dictionary",
        &json!({"data": dictionary, "files": files_json(&models::symbol_files(&importer))}),
    );
    let result = universe::search(&s.kr_master.outcome, &s.us_master.outcome, "삼성", 30);
    golden("symbol_search_samsung", &models::search_data(&result));

    // Health: process facts pinned; sizes, parse times and mtimes vary by checkout.
    let symbol_files = models::symbol_files(&importer);
    let ctx = Context::new(&importer, &FixedProcess::gone(), now_a());
    let names = NameIndex::build(&s.kr_master.outcome, &s.us_master.outcome);
    let view = View::new(&ctx, &names);
    let stage1 = [
        briefing::automation(&view),
        briefing::candidates(&view, Some(briefing::TOP_CANDIDATES)),
        briefing::report_index(&view),
        briefing::event_radar(&view),
    ];
    let mut groups: Vec<&[SourceFile]> = vec![&safety.files, &strip.files, &symbol_files];
    groups.extend(stage1.iter().map(|output| &output.files[..]));
    let files = models::health_files(&groups);
    assert_eq!(files.len(), SourceId::ALL.len());
    let facts = HealthFacts {
        bind: "127.0.0.1:9120",
        started_at_us: now_a(),
        pid: 4242,
        poll_interval_ms: 1000,
        assets: std::path::Path::new("ui/desk/dist-absent-in-test"),
        read_models: vec![(
            "ui.safety.v1",
            "0123456789abcdef".into(),
            "2026-09-23T03:02:00.000000Z".into(),
        )],
        rust_authority: false,
    };
    // After the cutover the legacy bot's own files are listed apart, never as missing sources.
    let cut = models::health(
        &importer,
        &files,
        &HealthFacts {
            rust_authority: true,
            ..facts.clone()
        },
    );
    let retired: Vec<&str> = cut.data["retired_sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    assert_eq!(retired, models::RETIRED_WITH_RUST_AUTHORITY.to_vec());
    assert!(
        cut.data["sources"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| !retired.contains(&row["name"].as_str().unwrap()))
    );
    assert!(cut.files.iter().all(|file| !retired.contains(&file.name)));
    assert_eq!(cut.files.len(), files.len() - retired.len());
    let mut health = models::health(&importer, &files, &facts).data;
    assert_eq!(health["retired_sources"], json!([]));
    for row in health["sources"].as_array_mut().unwrap() {
        let row = row.as_object_mut().unwrap();
        for volatile in ["bytes", "parse_ms", "mtime"] {
            assert!(row.contains_key(volatile));
            row.remove(volatile);
        }
    }
    health["build"]["profile"] = json!("<profile>");
    golden("health", &health);
}

#[test]
fn safety_projects_the_status_block_faithfully() {
    let repo = LegacyRepo::full("safety");
    let importer = imported(&repo);
    let (safety, _) = built(&importer, now_a());
    let data = &safety.data;
    assert_eq!(data["mode"], "shadow");
    assert_eq!(data["env"], "prod");
    assert_eq!(data["order_capability"], "DISABLED");
    assert_eq!(data["order_capability_reason"], "SHADOW_READ_ONLY");
    assert_eq!(data["runner"]["pid"], 28256);
    assert_eq!(data["runner"]["alive"], false, "the recorded pid is gone");
    assert_eq!(data["runner"]["watchdog_verdict"], "healthy");
    assert_eq!(data["runner"]["heartbeat_age_sec"], 42.5);
    assert_eq!(
        data["runner"]["last_check_at"],
        "2026-09-23T02:58:00.000000Z"
    );
    assert_eq!(data["kill"]["active"], true);
    assert_eq!(data["kill"]["reason"], "operator:dashboard — 점검");
    // Inactive pause: its stale reason and timestamp are not shown.
    assert_eq!(data["entry"]["paused"], false);
    assert_eq!(data["entry"]["reason"], Value::Null);
    assert_eq!(data["entry"]["since"], Value::Null);
    assert_eq!(
        data["pending_control_requests"],
        json!(["a_exit.json", "b_exit.json"])
    );
    assert_eq!(data["owner_requests"]["open"], 4);
    assert_eq!(data["owner_requests"]["attention"], 3);
    assert_eq!(
        data["owner_requests"]["items"][0]["since"],
        "2026-09-21T00:00:00.000000Z"
    );
    assert_eq!(data["surface_snapshot"]["status"], "DEGRADED");
    assert_eq!(data["surface_snapshot"]["age_sec"], 119.8);
    assert_eq!(
        data["surface_snapshot"]["as_of"],
        "2026-09-23T03:00:00.250000Z"
    );
    // Every alert comes from the export and carries its time (S3), and an
    // occurrence id (§15 D12): the kill switch's own activation time, the
    // first export that showed a broken section or a fallback.
    for alert in data["alerts"].as_array().unwrap() {
        assert_eq!(alert["as_of"], "2026-09-23T03:00:00.250000Z");
        let onset = alert["onset"].as_str().unwrap();
        assert_eq!(
            alert["id"],
            models::alert_id(alert["code"].as_str().unwrap(), onset)
        );
        let expected = if alert["code"] == "KILL_SWITCH_ON" {
            ("PRODUCER", "2026-09-23T02:00:00.000000Z")
        } else {
            ("FIRST_SEEN", "2026-09-23T03:00:00.250000Z")
        };
        assert_eq!(
            (alert["onset_basis"].as_str().unwrap(), onset),
            expected,
            "{}",
            alert["code"]
        );
    }
    // The market session is `ui.market_session.v1` (the exchange calendar), not a safety field.
    assert!(data.get("market_session").is_none());
    assert_eq!(data["blank_reason"], Value::Null);
    // Two days later: the kill switch auto-released, the export and the
    // watchdog check are stale.
    let (later, _) = built(&importer, now_b());
    let later = &later.data;
    assert_eq!(later["kill"]["active"], false);
    assert_eq!(later["kill"]["reason"], Value::Null);
    assert_eq!(later["surface_snapshot"]["status"], "STALE");
    assert!(
        reason(later).starts_with("화면 데이터 낡음 — "),
        "S3: top-level reason"
    );
    assert_eq!(later["runner"]["watchdog_verdict"], Value::Null);
    assert_eq!(later["runner"]["heartbeat_age_sec"], Value::Null);
}

#[test]
fn index_strip_items_follow_the_documented_rules() {
    let repo = LegacyRepo::full("strip");
    let importer = imported(&repo);
    let (_, strip) = built(&importer, now_a());
    let kospi = item(&strip, "KOSPI");
    assert_eq!(kospi["value"], 2650.5);
    assert_eq!(kospi["status"], "LIVE");
    // A live KIS row has no session of its own (the market's is the calendar's).
    assert_eq!(kospi["session"], Value::Null);
    assert!(
        reason(kospi).contains("행에 세션 값 없음 — 장 구분은 거래소 달력(ui.market_session.v1)")
    );
    assert_eq!(kospi["as_of"], "2026-09-23T02:59:30.000000Z");
    assert_eq!(kospi["trade_date"], Value::Null);
    // The small chart = the index cache's valid bars (null weekend bars out), then the live
    // value as today's point — marked LIVE, never passed off as a close.
    assert_eq!(
        kospi["spark"],
        json!({
            "points": [
                {"date": "2026-09-18", "value": 2575.5, "kind": "CLOSE"},
                {"date": "2026-09-19", "value": 2590.0, "kind": "CLOSE"},
                {"date": "2026-09-22", "value": 2610.4, "kind": "CLOSE"},
                {"date": "2026-09-23", "value": 2650.5, "kind": "LIVE"}
            ],
            "source": "data/state/kospi_index_history.json"
        })
    );
    // A suspect row withholds the number and says why.
    let kosdaq = item(&strip, "KOSDAQ");
    assert_eq!(kosdaq["value"], Value::Null);
    assert_eq!(kosdaq["status"], "MISSING");
    // The plain-words head (memo 2026-10-12 §5.3) — this fixture row states no cross check, so
    // it reads as a range breach not confirmed by the daily cache — then the producer's reason.
    assert!(reason(kosdaq).starts_with("실시간 등락률이 역대 일간 범위를 넘고"));
    assert!(reason(kosdaq).contains("자세히: "));
    assert!(
        kosdaq["blank_label"]
            .as_str()
            .unwrap()
            .starts_with("확인 보류 · 원값 ")
    );
    // A withheld value adds no point; the history's closes still draw (rows of two left out).
    assert_eq!(
        kosdaq["spark"]["points"],
        json!([
            {"date": "2026-09-19", "value": 804.0, "kind": "CLOSE"},
            {"date": "2026-09-22", "value": 812.0, "kind": "CLOSE"}
        ])
    );
    // Night futures in a closed session are the session's close, with their own basis.
    let night = item(&strip, "KR_NIGHT_FUTURES");
    assert_eq!(night["value"], 351.2);
    assert_eq!(night["status"], "CLOSE");
    assert_eq!(night["session"], "CLOSED");
    assert_eq!(night["change_basis"], "기준가 대비");
    assert_eq!(night["change"], 1.2);
    assert_eq!(item(&strip, "KR200_PERP")["status"], "MISSING");
    assert_eq!(item(&strip, "USDKRW")["value"], 1350.5);
    assert_eq!(item(&strip, "USDKRW")["status"], "LIVE");
    // `fx_live` states no market time: the instant is the fetch, and the row says so.
    assert_eq!(
        item(&strip, "USDKRW")["as_of"],
        "2026-09-23T02:58:10.000000Z"
    );
    assert!(reason(item(&strip, "USDKRW")).contains("기준시각은 수집 시각(원천 시세 시각 아님)"));
    assert_eq!(item(&strip, "US_QQQ")["value"], 430);
    assert_eq!(item(&strip, "US_SPY")["session"], Value::Null);
    assert_eq!(item(&strip, "US_DIA")["status"], "MISSING");
    // The US index futures went with the Yahoo reads (2026-10-18), even where the export
    // still carries `us_market.futures_live`.
    let keys: Vec<&str> = strip.data["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["key"].as_str())
        .collect();
    assert_eq!(
        keys,
        [
            "KOSPI",
            "KOSDAQ",
            "KR_NIGHT_FUTURES",
            "KR200_PERP",
            "USDKRW",
            "US_SPY",
            "US_QQQ",
            "US_DIA",
            "VIX",
            "KR_FEAR_GREED"
        ]
    );
    // VIX is the lake's daily close; this root has no lake.
    let vix = item(&strip, "VIX");
    assert_eq!(vix["status"], "MISSING");
    assert_eq!(
        reason(vix),
        "VIX 일봉 없음(미장 시장 지표가 아직 수집되지 않음 — 수집 작업이 아직 기록을 남기지 않음) · lake features MKT:US us_idx_vix_ovrs_nmix_prpr"
    );
    assert_eq!(item(&strip, "KR_FEAR_GREED")["value"], 55.5);
    // Two days later every live value is STALE; a close stays a close (CLOSE before STALE).
    let (_, later) = built(&importer, now_b());
    assert_eq!(item(&later, "KOSPI")["status"], "STALE");
    assert_eq!(
        item(&later, "KOSPI")["value"],
        2650.5,
        "stale values stay visible"
    );
    // A stale value is not a point: its date is a fetch's, not the market's.
    assert_eq!(
        item(&later, "KOSPI")["spark"]["points"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(item(&later, "KR_NIGHT_FUTURES")["status"], "CLOSE");
}

// ------------------------------------------------------ adopted findings

/// S1: the runner is alive only when the recorded pid is a live process whose
/// command line names `stockbot.app.runner`.
#[test]
fn s1_runner_liveness_is_the_process_table_answer() {
    let repo = LegacyRepo::full("s1-runner");
    let importer = imported(&repo);
    let alive =
        |process: &FixedProcess| built_with(&importer, now_a(), process).0.data["runner"].clone();
    let runner = alive(&FixedProcess::running(
        r"C:\py\python.exe -m stockbot.app.runner --mode shadow",
    ));
    assert_eq!(runner["alive"], true);
    assert_eq!(runner["pid"], 28256);
    let reused = alive(&FixedProcess::running(r"C:\Windows\notepad.exe"));
    assert_eq!(reused["alive"], false, "a reused pid is not the runner");
    let denied = alive(&FixedProcess {
        state: Some(rules::ProcessState::Opaque),
        command: None,
    });
    assert_eq!(denied["alive"], Value::Null);
    assert!(reason(&denied).contains("명령줄 조회 불가"));
}

/// S1: a watchdog verdict older than three check intervals is not current.
#[test]
fn s1_a_stale_watchdog_check_is_not_shown_as_current() {
    let repo = LegacyRepo::full("s1-watchdog");
    let importer = imported(&repo);
    // The stamp was checked at 02:58 with a 300 s interval: 03:12 is still inside 3 × 300 s.
    let (fresh, _) = built(&importer, at("2026-09-23T03:12:00Z"));
    assert_eq!(fresh.data["runner"]["watchdog_verdict"], "healthy");
    let (stale, _) = built(&importer, at("2026-09-23T03:20:00Z"));
    let runner = &stale.data["runner"];
    assert_eq!(runner["watchdog_verdict"], Value::Null);
    assert_eq!(runner["heartbeat_age_sec"], Value::Null);
    assert_eq!(runner["last_check_at"], "2026-09-23T02:58:00.000000Z");
    assert!(reason(runner).contains("워치독 점검 2026-09-23 11:58:00 KST — 낡음"));
    // The sentence does not change while the check stays stale (§15: no "N분 전").
    let (later, _) = built(&importer, at("2026-09-23T03:40:00Z"));
    assert_eq!(later.data["runner"]["blank_reason"], runner["blank_reason"]);
}

/// S2-1: a live value without a time cannot be called live.
#[test]
fn s2_1_a_live_value_without_a_time_is_stale() {
    let repo = LegacyRepo::full("s2-1");
    repo.edit_snapshot(|document| {
        let index = &mut document["kr_index_live"]["index"];
        index.as_object_mut().unwrap().remove("fetched_at_utc");
    });
    let (_, strip) = built(&imported(&repo), now_a());
    let kospi = item(&strip, "KOSPI");
    assert_eq!(kospi["value"], 2650.5);
    assert_eq!(kospi["as_of"], Value::Null);
    assert_eq!(kospi["status"], "STALE");
    assert!(reason(kospi).contains("기준시각 없음"));
}

/// S2-2: the §14 order — CLOSE before STALE — and the 5-minute rule for live values.
#[test]
fn s2_2_status_order_close_values_and_the_five_minute_rule() {
    let repo = LegacyRepo::full("s2-2");
    repo.edit_snapshot(|document| {
        // A fresh export whose live KOSPI block is 10 minutes old.
        document["generated_at_utc"] = json!("2026-09-23T03:01:00+00:00");
        document["kr_index_live"]["index"]["fetched_at_utc"] = json!("2026-09-23T02:52:00+00:00");
        // KOSDAQ as a completed daily bar: a date, no time.
        document["kr_index_live"]["kosdaq"] = json!({
            "rows": [{"code": "", "name": "코스닥 종합", "current": 812.0, "change": 8.0,
                      "change_pct": 0.99, "suspect": false}],
            "fetched_at_utc": "2026-09-23T01:00:00+00:00", "source": "kis_daily_close",
            "data_date": "2026-09-22", "basis": "COMPLETED_DAILY_BAR"
        });
        // No live US rows: SPY falls back to the brief's confirmed close.
        document["us_market"]["index_live"]["rows"] = json!([]);
    });
    let (_, strip) = built(&imported(&repo), now_a());
    let kospi = item(&strip, "KOSPI");
    assert_eq!(kospi["status"], "STALE");
    assert!(reason(kospi).contains("기준시각 2026-09-23 11:52:00 KST — 실시간 값 5분 기준 초과"));
    let kosdaq = item(&strip, "KOSDAQ");
    assert_eq!(kosdaq["status"], "CLOSE");
    assert_eq!(kosdaq["trade_date"], "2026-09-22");
    assert_eq!(kosdaq["as_of"], Value::Null);
    assert!(reason(kosdaq).contains("일봉 종가 — 시각 없음"));
    let spy = item(&strip, "US_SPY");
    assert_eq!(spy["status"], "CLOSE");
    assert_eq!(spy["value"], 500.1);
    // the provider timestamp ts_epoch 1790089193 = 2026-09-22T14:59:53Z
    assert_eq!(spy["as_of"], "2026-09-22T14:59:53.000000Z");
    assert_eq!(spy["session"], Value::Null);
    let dia = item(&strip, "US_DIA");
    assert_eq!(dia["status"], "CLOSE");
    assert_eq!(dia["value"], 420.0);

    // A prior capture kept after the close is a close with its capture time.
    repo.edit_snapshot(|document| {
        document["kr_index_live"]["index"]["basis"] = json!("LAST_MEANINGFUL_CAPTURE");
    });
    let (_, strip) = built(&imported(&repo), now_a());
    let kospi = item(&strip, "KOSPI");
    assert_eq!(kospi["status"], "CLOSE");
    assert_eq!(kospi["as_of"], "2026-09-23T02:52:00.000000Z");
}

/// S2-2: night futures and the perp without their own change basis carry no move.
#[test]
fn s2_2_a_move_without_its_basis_is_withheld() {
    let repo = LegacyRepo::full("s2-2-basis");
    repo.edit_snapshot(|document| {
        let futures = document["kr_night_live"]["night_futures"]
            .as_object_mut()
            .unwrap();
        futures.remove("change_basis");
    });
    let (_, strip) = built(&imported(&repo), now_a());
    let night = item(&strip, "KR_NIGHT_FUTURES");
    assert_eq!(night["value"], 351.2);
    assert_eq!(night["change_basis"], Value::Null);
    assert_eq!(night["change"], Value::Null);
    assert_eq!(night["change_pct"], Value::Null);
    assert!(reason(night).contains("등락 기준(change_basis) 없음"));
}

/// S2-4: the dictionary is columnar; `name_ko` only where it adds a name.
#[test]
fn s2_4_the_dictionary_is_columnar() {
    let repo = LegacyRepo::full("s2-4");
    let importer = imported(&repo);
    let s = &importer.sources;
    let dictionary = models::dictionary(&s.kr_master.outcome, &s.us_master.outcome);
    assert_eq!(
        dictionary["columns"],
        json!([
            "code",
            "name",
            "name_en",
            "market",
            "analysis_market",
            "name_ko"
        ])
    );
    let rows = dictionary["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 22);
    assert_eq!(dictionary["universe_count"], 22);
    assert_eq!(
        rows[0],
        json!(["005930", "삼성전자", null, "KOSPI", "KR", null])
    );
    let aapl = rows.iter().find(|row| row[0] == "AAPL").unwrap();
    // name = name_ko = "애플": name_ko adds nothing and is null.
    assert_eq!(
        aapl,
        &json!(["AAPL", "애플", "APPLE INC", "NASDAQ", "US", null])
    );
}

/// S2-5: another installation's kill switch, pause and requests are not read as this one's.
#[test]
fn s2_5_a_state_directory_mismatch_withholds_the_controls() {
    let repo = LegacyRepo::full("s2-5");
    repo.edit_snapshot(|document| {
        document["producer_roots"]["state_dir_resolved"] = json!(r"C:\elsewhere\data\state");
    });
    let (safety, _) = built(&imported(&repo), now_a());
    let data = &safety.data;
    assert_eq!(data["kill"]["active"], Value::Null);
    assert_eq!(data["entry"]["paused"], Value::Null);
    assert_eq!(data["pending_control_requests"], Value::Null);
    let why = reason(&data["kill"]);
    assert!(
        why.starts_with("경로 불일치 — 생산자 〈C:\\elsewhere\\data\\state〉 ≠ 표면 〈"),
        "{why}"
    );
    assert!(reason(data).contains("pending_control_requests 읽지 않음 — 경로 불일치"));
}

/// S2-6: a PID file that cannot be read is unknown, not "not running".
#[test]
fn s2_6_an_unreadable_pid_file_is_unknown() {
    let repo = LegacyRepo::full("s2-6");
    repo.remove(SourceId::RunnerPid);
    std::fs::create_dir_all(repo.path(SourceId::RunnerPid)).unwrap();
    let (safety, _) = built(&imported(&repo), now_a());
    let runner = &safety.data["runner"];
    assert_eq!(runner["alive"], Value::Null);
    assert_eq!(runner["pid"], Value::Null);
    assert!(reason(runner).starts_with("PID 파일 판독 불가"));
}

/// S3: the pause follows the core reader (no auto release); an unknown order
/// capability is null, never "UNKNOWN".
#[test]
fn s3_pause_without_auto_release_and_unknown_capability_is_null() {
    let repo = LegacyRepo::full("s3");
    repo.write(
        SourceId::EntryPause,
        r#"{"active": true, "reason": "점검", "at": "2026-09-23T01:00:00+09:00", "auto_release_at": "2026-09-23T02:00:00Z"}"#,
    );
    repo.edit_snapshot(|document| {
        document["system"]
            .as_object_mut()
            .unwrap()
            .remove("order_capability");
    });
    let (safety, _) = built(&imported(&repo), now_a());
    let data = &safety.data;
    assert_eq!(data["entry"]["paused"], true);
    assert_eq!(data["entry"]["reason"], "점검");
    assert_eq!(data["entry"]["since"], "2026-09-22T16:00:00.000000Z");
    assert_eq!(data["order_capability"], Value::Null);
    assert_eq!(data["order_capability_reason"], Value::Null);
    assert!(reason(data).contains("order_capability·order_capability_reason 값 없음"));
}

// ------------------------------------------------------------------ hostile

#[test]
fn every_source_missing_is_honest_blank_not_zero() {
    let repo = LegacyRepo::empty("missing");
    let importer = imported(&repo);
    let (safety, strip) = built(&importer, now_a());
    let data = &safety.data;
    assert_eq!(data["mode"], Value::Null);
    assert_eq!(data["order_capability"], Value::Null);
    assert_eq!(data["order_capability_reason"], Value::Null);
    assert!(reason(data).contains("mode·env·order_capability·order_capability_reason 값 없음"));
    assert_eq!(data["kill"]["active"], false);
    assert_eq!(data["entry"]["paused"], false);
    assert_eq!(data["runner"]["alive"], false);
    assert_eq!(data["runner"]["watchdog_verdict"], Value::Null);
    assert_eq!(data["owner_requests"]["status"], "MISSING");
    assert_eq!(
        data["owner_requests"]["open"],
        Value::Null,
        "unknown is not 0"
    );
    assert_eq!(data["pending_control_requests"], json!([]));
    assert_eq!(data["surface_snapshot"]["status"], "OFFLINE");
    assert_eq!(data["alerts"][0]["code"], "DATA_OFFLINE");
    assert_eq!(data["alerts"][0]["as_of"], Value::Null);
    // No export, no producer fact: the occurrence begins when the importer first saw it.
    assert_eq!(data["alerts"][0]["onset"], "2026-09-23T03:02:00.000000Z");
    assert_eq!(data["alerts"][0]["onset_basis"], "FIRST_SEEN");
    for entry in &safety.files {
        assert_eq!(entry.status.code(), "MISSING", "{}", entry.name);
        assert!(entry.blank_reason.is_some(), "{}", entry.name);
        assert!(entry.mtime.is_none());
    }
    for item in strip.data["items"].as_array().unwrap() {
        assert_eq!(item["status"], "MISSING", "{}", item["key"]);
        assert_eq!(item["value"], Value::Null);
        assert!(item["blank_reason"].is_string(), "{}", item["key"]);
    }
    let result = universe::search(
        &importer.sources.kr_master.outcome,
        &importer.sources.us_master.outcome,
        "삼성",
        30,
    );
    assert_eq!(
        result.blank_reason.as_deref(),
        Some(
            "종목 마스터 캐시 없음(kis_sector_master.json — 스캔/앱 최초 기동 후 생성).; 미장 유니버스 마스터 없음(us_universe_master.json — 분석 워커 기동 후 생성).; '삼성' 일치 종목 없음"
        )
    );
}

#[test]
fn corrupt_files_are_unreadable_and_fail_safe() {
    let repo = LegacyRepo::full("corrupt");
    repo.write(
        SourceId::SurfaceSnapshot,
        "{\"schema_version\": \"surface_snapshot.v1\", ",
    );
    repo.write(SourceId::KillSwitch, "not json");
    repo.write(SourceId::EntryPause, "{\"active\": \"yes\"}");
    repo.write(SourceId::OwnerRequests, "[1, 2]");
    repo.write(SourceId::KisSectorMaster, "{");
    repo.write(SourceId::UsUniverseMaster, "[]");
    repo.write(SourceId::RunnerWatchdogStamp, "[\"not an object\"]");
    repo.write(
        SourceId::RunnerWatchdogLedger,
        "{\"action\": \"healthy\"}\n{broken\n",
    );
    repo.write(
        SourceId::KospiIndexHistory,
        "{\"bars\": {\"20260922\": [1, 2, 3, null]}}",
    );
    let importer = imported(&repo);
    let (safety, strip) = built(&importer, now_a());
    let data = &safety.data;
    assert_eq!(data["surface_snapshot"]["status"], "BROKEN");
    assert_eq!(data["alerts"][0]["code"], "DATA_BROKEN");
    assert_eq!(data["alerts"][0]["severity"], "critical");
    // A damaged kill switch is active; a malformed pause is paused.
    assert_eq!(data["kill"]["active"], true);
    assert!(reason(&data["kill"]).contains("fail-safe"));
    assert_eq!(data["entry"]["paused"], true);
    assert_eq!(data["owner_requests"]["status"], "UNREADABLE");
    assert_eq!(data["owner_requests"]["open"], Value::Null);
    assert_eq!(data["runner"]["watchdog_verdict"], Value::Null);
    let runner_reason = reason(&data["runner"]);
    assert!(runner_reason.contains("runner_watchdog_refresh.json: JSON object 아님"));
    assert!(runner_reason.contains("runner_watchdog.jsonl: 마지막 행 판독 불가"));
    let surface_file = &safety.files[0];
    assert_eq!(surface_file.status.code(), "UNREADABLE");
    assert!(
        surface_file
            .blank_reason
            .as_deref()
            .unwrap()
            .starts_with("표면 스냅샷 손상: ")
    );
    // Snapshot unusable → KOSPI falls back to the daily cache, whose close is not a number.
    let kospi = item(&strip, "KOSPI");
    assert_eq!(kospi["status"], "MISSING");
    assert!(reason(kospi).contains("지수 캐시 손상"));
    // VIX reads no repository file any more (the lake's daily close): nothing here can damage it.
    let vix = item(&strip, "VIX");
    assert_eq!(vix["status"], "MISSING");
    assert!(reason(vix).starts_with("VIX 일봉 없음("));
    let result = universe::search(
        &importer.sources.kr_master.outcome,
        &importer.sources.us_master.outcome,
        "x",
        30,
    );
    let search_reason = result.blank_reason.unwrap();
    assert!(
        search_reason.starts_with("종목 마스터 손상: "),
        "{search_reason}"
    );
    assert!(search_reason.contains("; 미장 유니버스 마스터가 비어 있음.; 'x' 일치 종목 없음"));
}

#[test]
fn another_schema_is_broken_not_live() {
    let repo = LegacyRepo::full("schema");
    repo.write(
        SourceId::SurfaceSnapshot,
        "{\"schema_version\": \"surface_snapshot.v0\", \"system\": {\"mode\": \"live\"}}",
    );
    let importer = imported(&repo);
    let (safety, _) = built(&importer, now_a());
    assert_eq!(safety.data["surface_snapshot"]["status"], "BROKEN");
    assert_eq!(
        safety.data["mode"],
        Value::Null,
        "a foreign schema is not read"
    );
    assert_eq!(
        safety.files[0].blank_reason.as_deref(),
        Some("표면 스냅샷 스키마 불일치(구/미지원 버전).")
    );
    assert_eq!(safety.files[0].status.code(), "UNREADABLE");
}

#[test]
fn a_snapshot_without_generated_at_is_stale_not_fresh() {
    let repo = LegacyRepo::full("no-generated-at");
    repo.write(
        SourceId::SurfaceSnapshot,
        "{\"schema_version\": \"surface_snapshot.v1\", \"generated_at_utc\": \"yesterday\"}",
    );
    let importer = imported(&repo);
    let (safety, _) = built(&importer, now_a());
    assert_eq!(safety.data["surface_snapshot"]["status"], "STALE");
    assert_eq!(safety.data["surface_snapshot"]["as_of"], Value::Null);
    assert_eq!(safety.data["surface_snapshot"]["age_sec"], Value::Null);
    assert_eq!(
        safety.data["surface_snapshot"]["blank_reason"],
        "스냅샷에 생성 시각이 없어 나이를 알 수 없다(신선하다고 가정하지 않는다)."
    );
}

#[test]
fn empty_universe_masters_say_so() {
    let repo = LegacyRepo::full("empty-universe");
    repo.write(SourceId::KisSectorMaster, "{\"markets\": {}}");
    repo.write(SourceId::UsUniverseMaster, "{\"symbols\": []}");
    let importer = imported(&repo);
    let s = &importer.sources;
    let result = universe::search(&s.kr_master.outcome, &s.us_master.outcome, "삼성", 30);
    assert_eq!(result.universe_count, 0);
    assert_eq!(
        result.blank_reason.as_deref(),
        Some("종목 마스터가 비어 있음.; 미장 유니버스 마스터가 비어 있음.; '삼성' 일치 종목 없음")
    );
    let dictionary = models::dictionary(&s.kr_master.outcome, &s.us_master.outcome);
    assert_eq!(dictionary["rows"], json!([]));
    assert_eq!(dictionary["universe_count"], 0);
    assert_eq!(
        dictionary["blank_reason"],
        "종목 마스터가 비어 있음.; 미장 유니버스 마스터가 비어 있음."
    );
}

#[test]
fn only_changed_sources_are_reimported() {
    let repo = LegacyRepo::full("reimport");
    let mut importer = Importer::new(repo.root());
    let first = importer.poll();
    for source in SourceId::ALL {
        assert!(
            first.contains(source),
            "{source:?} imported on the first poll"
        );
    }
    assert_eq!(importer.poll(), Changed::default(), "nothing changed");
    let generation = importer.sources.kill_switch.generation;
    repo.write(SourceId::KillSwitch, "{\"active\": false}");
    let changed = importer.poll();
    assert!(changed.contains(SourceId::KillSwitch));
    assert!(!changed.contains(SourceId::SurfaceSnapshot));
    assert_eq!(importer.sources.kill_switch.generation, generation + 1);
    assert!(matches!(
        importer.sources.kill_switch.outcome,
        Outcome::Loaded(Value::Object(_))
    ));
    repo.remove(SourceId::KillSwitch);
    assert!(importer.poll().contains(SourceId::KillSwitch));
    assert!(matches!(
        importer.sources.kill_switch.outcome,
        Outcome::Missing
    ));
    // The request directory is re-listed every poll: a different set of names is a change.
    repo.remove(SourceId::ControlRequests);
    std::fs::create_dir_all(repo.path(SourceId::ControlRequests)).unwrap();
    std::fs::write(repo.path(SourceId::ControlRequests).join("c.json"), "{}").unwrap();
    assert!(importer.poll().contains(SourceId::ControlRequests));
    assert!(matches!(
        &importer.sources.control_requests.outcome,
        Outcome::Loaded(names) if names == &vec!["c.json".to_string()]
    ));
}

#[test]
fn offline_snapshot_falls_back_to_the_daily_close() {
    let repo = LegacyRepo::empty("offline-daily");
    repo.install(SourceId::KospiIndexHistory);
    repo.install(SourceId::KosdaqIndexHistory);
    let importer = imported(&repo);
    let (_, strip) = built(&importer, now_a());
    let kospi = item(&strip, "KOSPI");
    assert_eq!(kospi["status"], "CLOSE");
    assert_eq!(kospi["value"], 2610.4);
    // CPython: (2610.4 - 2590.0) / 2590.0 * 100.0
    assert_eq!(kospi["change_pct"], 0.7876447876447911);
    assert_eq!(kospi["change"], Value::Null);
    assert_eq!(kospi["trade_date"], "2026-09-22");
    assert_eq!(kospi["as_of"], Value::Null);
    assert!(reason(kospi).contains("완료 일봉 종가 폴백"));
    assert!(reason(kospi).contains("일봉 종가 — 시각 없음"));
    // A bar shorter than four fields is skipped; 812.0 vs 804.0.
    let kosdaq = item(&strip, "KOSDAQ");
    assert_eq!(kosdaq["value"], 812.0);
    assert_eq!(kosdaq["change_pct"], 0.9950248756218906);
    let snapshot = Snapshot::classify(&importer.sources.surface.outcome);
    assert!(matches!(snapshot, Snapshot::Offline));
}
