//! `ui.symbol_plan.v1` goldens and contract checks over synthetic completed
//! daily bars (`scenario.rs` tests' shape): KR and US live breakouts, the
//! starter version active with a runner candidate, no scenario, too little
//! history, and a plan with most of its evidence missing.
//!
//! Goldens: `tests/fixtures/symbol_plan/golden/*.json` (`{data, files}` — the
//! desk's vitest wraps them in the envelope). `STOCK_HOST_UPDATE_GOLDEN=1`
//! rewrites them; review the diff by eye.

use std::collections::BTreeSet;
use std::path::PathBuf;

use chrono::{Datelike, NaiveDate};
use stock_data::calendar::TradingDaySet;

use super::*;

const S04_100: &str =
    include_str!("../../../../../strategies/packages/S04_SWING_BREAKOUT/1.0.0/strategy.toml");
const S04_110: &str =
    include_str!("../../../../../strategies/packages/S04_SWING_BREAKOUT/1.1.0/strategy.toml");

/// The breakout fixture's wick above and below each body (raw units).
const WICK: i64 = 50;
/// The runner candidate's stop in the runner case: the one its scenario froze
/// when it became ready (under the base), not today's request-time stop.
const RUNNER_STOP: &str = "9560";

fn ir(source: &str) -> NormalizedStrategyIr {
    let ctx = crate::packages::context(0).expect("context");
    stock_strategy::compile(source, &ctx)
        .expect("S04 compiles")
        .frozen
        .ir
}

fn weekdays() -> (BTreeSet<NaiveDate>, (NaiveDate, NaiveDate)) {
    let (first, last) = (
        NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
        NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(),
    );
    let open = first
        .iter_days()
        .take_while(|day| *day <= last)
        .filter(|day| day.weekday().num_days_from_monday() < 5)
        .collect();
    (open, (first, last))
}

fn calendar(market: MarketId) -> TradingDaySet {
    let (open, range) = weekdays();
    match market {
        MarketId::Kr => TradingDaySet::kr(open, range, "plan-golden").expect("calendar"),
        MarketId::Us => TradingDaySet::new(
            MarketId::Us,
            open,
            BTreeSet::new(),
            BTreeSet::new(),
            range,
            "plan-golden",
        )
        .expect("calendar"),
    }
}

/// The weekday dates ending `last`, `n` of them, oldest first.
fn days(n: usize, last: NaiveDate) -> Vec<NaiveDate> {
    let mut out = Vec::new();
    let mut day = last;
    while out.len() < n {
        if day.weekday().num_days_from_monday() < 5 {
            out.push(day);
        }
        day = day.pred_opt().unwrap();
    }
    out.reverse();
    out
}

/// One synthetic bar per close: open = the previous close, a `wick` above
/// and below the body, `volume` (the last breakout bar's given apart).
struct Path {
    closes: Vec<i64>,
    volumes: Vec<i64>,
    /// The breakout bar's `(index, open, high, low)` override.
    breakout: Option<(usize, i64, i64, i64)>,
}

fn bars(path: &Path, market: MarketId, scale: u8, wick: i64) -> Vec<Bar> {
    let last = NaiveDate::from_ymd_opt(2026, 9, 25).unwrap();
    let dates = days(path.closes.len(), last);
    // The session's regular open as the bar label: 09:00 KST = 00:00 UTC,
    // 09:30 ET (EDT) = 13:30 UTC.
    let (hour, minute) = match market {
        MarketId::Kr => (0, 0),
        MarketId::Us => (13, 30),
    };
    let price = |raw: i64| Fixed::new(raw, scale).unwrap();
    path.closes
        .iter()
        .enumerate()
        .map(|(i, &close)| {
            let open = if i == 0 { close } else { path.closes[i - 1] };
            let (open, high, low) = match path.breakout {
                Some((at, o, h, l)) if at == i => (o, h, l),
                _ => (open, open.max(close) + wick, open.min(close) - wick),
            };
            let ts = dates[i]
                .and_hms_opt(hour, minute, 0)
                .unwrap()
                .and_utc()
                .timestamp_nanos_opt()
                .unwrap();
            Bar::new(
                ts,
                price(open),
                price(high),
                price(low),
                price(close),
                path.volumes[i],
            )
            .unwrap()
        })
        .collect()
}

/// A rising zigzag (every leg reverses more than 4 %), then a 9 500–10 000
/// base with two touches of each rail, a 52-week-high breakout three bars
/// before the last (close within 1 % of the high, up day, three times the
/// volume) and a pullback under the trigger — `unit` scales every price
/// (1 = won, 100 = cents of a dollar ≈ the same shape at $95–$100).
fn breakout_path(unit: i64) -> Path {
    let mut closes: Vec<i64> = Vec::new();
    let mut c = 5_000;
    // ~210 bars of waves: up 10 bars by +60, down 5 bars by -70.
    while closes.len() < 210 {
        for _ in 0..10 {
            c += 60;
            closes.push(c);
        }
        for _ in 0..5 {
            c -= 70;
            closes.push(c);
        }
    }
    // Climb to the base.
    while c < 9_500 {
        c += 50;
        closes.push(c);
    }
    // The base: 9 500 → 10 000 → 9 550 → 9 990 → 9 560 → 9 950 (rails touched twice).
    for (to, step) in [
        (10_000, 50),
        (9_550, -50),
        (9_990, 40),
        (9_560, -40),
        (9_950, 30),
    ] {
        while c != to {
            c = if step > 0 {
                (c + step).min(to)
            } else {
                (c + step).max(to)
            };
            closes.push(c);
        }
    }
    let n_before = closes.len();
    // The breakout bar, then three pullback bars (the last under the trigger).
    closes.extend([10_080, 10_040, 10_000, 9_960]);
    let mut volumes = vec![100_000; closes.len()];
    volumes[n_before] = 300_000;
    Path {
        closes: closes.iter().map(|c| c * unit).collect(),
        volumes,
        breakout: Some((n_before, 9_960 * unit, 10_090 * unit, 9_950 * unit)),
    }
}

/// A quiet sideways series: no detection fires on the last bar.
fn quiet_path() -> Path {
    let mut closes = Vec::new();
    let mut c = 9_000;
    while closes.len() < 300 {
        for _ in 0..8 {
            c += 60;
            closes.push(c);
        }
        for _ in 0..8 {
            c -= 60;
            closes.push(c);
        }
    }
    let n = closes.len();
    Path {
        closes,
        volumes: vec![100_000; n],
        breakout: None,
    }
}

fn at_ns(date: &str, hour_utc: u32) -> i64 {
    NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .unwrap()
        .and_hms_opt(hour_utc, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp_nanos_opt()
        .unwrap()
}

fn untracked() -> RunnerView {
    RunnerView {
        status: "READY".into(),
        blank_reason: None,
        tracked: Some(false),
        tracked_blank_reason: Some(
            "배포 설정에 이 종목 없음 — 러너 유니버스 밖 종목(러너가 보지 않음)".into(),
        ),
        candidate: None,
        grade: None,
    }
}

fn identity(market: MarketId, symbol: &str, tracked: Option<bool>) -> Map<String, Value> {
    let Value::Object(map) = json!({
        "market": market.code(),
        "instrument": symbol,
        "symbol": symbol,
        "name": null,
        "name_blank_reason": "골든 — 종목 사전 없음",
        "read_only": scenario::read_only(),
        "runner": {"tracked": tracked, "tracked_blank_reason": null},
    }) else {
        unreachable!()
    };
    map
}

struct Case<'a> {
    market: MarketId,
    ir: &'a NormalizedStrategyIr,
    d1: Vec<Bar>,
    runner: RunnerView,
    market_edge: Result<Option<Arc<MarketEdge>>, String>,
    now_ns: i64,
}

fn run(case: &Case<'_>) -> Value {
    let cal = calendar(case.market);
    compose(&PlanInput {
        market: case.market,
        strategy_id: "S04_SWING_BREAKOUT",
        ir: case.ir,
        d1: &case.d1,
        w1: &[],
        calendar: &cal,
        now_ns: case.now_ns,
        runner: &case.runner,
        market_edge: &case.market_edge,
    })
}

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/symbol_plan/golden")
}

/// The golden for `name`: the `data` (with a fixed identity) and no files.
fn golden(name: &str, identity: Map<String, Value>, data: &Value) {
    let mut data = data.clone();
    if let Value::Object(map) = &mut data {
        for (k, v) in identity {
            map.insert(k, v);
        }
    }
    let doc = json!({"data": data, "files": []});
    let path = golden_dir().join(format!("{name}.json"));
    let text = format!("{}\n", serde_json::to_string_pretty(&doc).unwrap());
    if std::env::var_os("STOCK_HOST_UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(golden_dir()).unwrap();
        std::fs::write(&path, &text).unwrap();
        return;
    }
    let held = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "golden {} missing — run with STOCK_HOST_UPDATE_GOLDEN=1",
            path.display()
        )
    });
    assert_eq!(
        held.replace("\r\n", "\n"),
        text,
        "golden {name} differs — rerun with STOCK_HOST_UPDATE_GOLDEN=1 and review"
    );
}

/// Every sentence is a filled template: no spec numbers, no model names, no
/// unfilled hole, no raw producer code where words are due.
fn assert_sentences(data: &Value) {
    let mut texts: Vec<String> = Vec::new();
    for line in data["summary"].as_array().unwrap() {
        texts.push(line["text"].as_str().unwrap().to_string());
    }
    for key in ["wait", "evidence", "stop", "ladder", "reward", "expiry"] {
        if let Some(t) = data[key]["text"].as_str() {
            texts.push(t.to_string());
        }
    }
    for item in data["against"].as_array().into_iter().flatten() {
        texts.push(item["text"].as_str().unwrap().to_string());
    }
    for t in &texts {
        assert!(!t.is_empty());
        assert!(!t.contains('§'), "spec number in {t}");
        assert!(!t.contains("ui."), "model name in {t}");
        assert!(!t.contains("{"), "unfilled template in {t}");
        assert!(
            !t.contains("NaN") && !t.contains("inf"),
            "non-finite in {t}"
        );
    }
    let n = data["summary"].as_array().unwrap().len();
    assert!((1..=5).contains(&n), "summary has {n} lines");
}

/// The chart's plan lines are the plan's own values: the trigger, the stop
/// and every placed leg (STR-24 인수 "화면 박스 = 러너 stop/leg 좌표 동일 값").
fn assert_chart_is_the_plan(data: &Value) {
    let lines = data["chart"]["lines"].as_array().unwrap();
    let line = |key: &str| {
        lines
            .iter()
            .find(|l| l["key"] == key)
            .map(|l| l["price"].clone())
    };
    assert_eq!(line("plan:trigger"), Some(data["wait"]["trigger"].clone()));
    assert_eq!(line("plan:stop"), Some(data["stop"]["price"].clone()));
    assert_eq!(
        line("plan:chase"),
        Some(data["wait"]["chase_limit"].clone())
    );
    let rows = if data["ladder"]["active"] == Value::Bool(true) {
        data["ladder"]["rows"].clone()
    } else {
        data["ladder"]["if_active"]["rows"].clone()
    };
    for row in rows.as_array().unwrap() {
        if let Some(leg @ ("LEG2" | "LEG3")) = row["leg"].as_str() {
            assert_eq!(
                line(&format!("plan:{}", leg.to_ascii_lowercase())),
                Some(row["price"].clone()),
                "{leg}"
            );
        }
    }
}

/// KR, a live 52-week-high breakout pulled back under its trigger, S04 1.0.0
/// active, the instrument outside the runner's universe: a plan from the
/// request-time evaluation whose stop is the scenario route's stop, one
/// tranche today and the 1.1.0 ladder in the "if active" column.
#[test]
fn kr_live_breakout_one_tranche_with_the_ladder_if_active() {
    let ir = ir(S04_100);
    let d1 = bars(&breakout_path(1), MarketId::Kr, 0, WICK);
    let case = Case {
        market: MarketId::Kr,
        ir: &ir,
        d1,
        runner: untracked(),
        market_edge: Ok(None),
        now_ns: at_ns("2026-09-25", 9),
    };
    let data = run(&case);
    assert_eq!(data["status"], "PLAN", "{data:#}");
    assert_eq!(data["basis"]["coordinates"], "REQUEST_EVALUATION");
    // The stop is the scenario route's, untouched.
    let cal = calendar(MarketId::Kr);
    let s04 = scenario::evaluate(&Evaluation {
        market: MarketId::Kr,
        ir: &ir,
        d1: &case.d1,
        w1: &[],
        calendar: &cal,
        now_ns: case.now_ns,
    });
    assert_eq!(data["stop"]["price"], s04["scenario"]["stop"]);
    assert_eq!(data["wait"]["trigger"], s04["scenario"]["entry"]);
    assert_eq!(
        data["reward"]["take_profit"][0]["price"],
        s04["scenario"]["take_profit"]["tp1"]
    );
    assert_eq!(
        data["reward"]["take_profit"][1]["price"],
        s04["scenario"]["take_profit"]["tp2"]
    );
    assert_eq!(data["reward"]["target"], Value::Null);
    // One tranche today; the ladder only in the 1.1.0 column.
    let ladder = &data["ladder"];
    assert_eq!(ladder["active"], false);
    assert_eq!(ladder["rows"].as_array().unwrap().len(), 1);
    assert_eq!(ladder["rows"][0]["leg"], "MAIN");
    assert_eq!(ladder["rows"][0]["share"], "1R 전부");
    assert_eq!(ladder["if_active"]["version"], LADDER_PACKAGE_VERSION);
    assert!(
        ladder["text"].as_str().unwrap().contains("1트랜치"),
        "{ladder:#}"
    );
    // No grade (not a candidate): the starter is not taken now, and says why.
    assert_eq!(ladder["if_active"]["starter"]["reason"], "GRADE_UNKNOWN");
    assert!(
        data["against"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["code"] == "NOT_TRACKED")
    );
    assert_eq!(data["evidence"]["edge"]["role"], "OBSERVE_ONLY");
    assert_sentences(&data);
    assert_chart_is_the_plan(&data);
    golden(
        "symbol_plan_kr",
        identity(MarketId::Kr, "000001", Some(false)),
        &data,
    );
}

/// The same bars with S04 1.1.0 active and a runner candidate graded A with
/// an eligible source: the coordinates are the runner's, the starter is due
/// now inside the band, and the ladder rows are the active plan.
#[test]
fn kr_runner_candidate_with_the_starter_version_active() {
    let ir = ir(S04_110);
    let d1 = bars(&breakout_path(1), MarketId::Kr, 0, WICK);
    let now_ns = at_ns("2026-09-25", 9);
    let cal = calendar(MarketId::Kr);
    let s04 = scenario::evaluate(&Evaluation {
        market: MarketId::Kr,
        ir: &ir,
        d1: &d1,
        w1: &[],
        calendar: &cal,
        now_ns,
    });
    let scenario = &s04["scenario"];
    let row = json!({
        "candidate_id": "000001:S04_SWING_BREAKOUT:1",
        "strategy_id": "S04_SWING_BREAKOUT",
        "state": "SCENARIO_READY",
        "entry_state": "WATCH",
        "last_why_not": null,
        "family": {"family": "F02_BREAKOUT_CONTINUATION", "at": "2026-09-25T00:00:00.000000Z"},
        "scenario": {
            "entry": scenario["entry"], "stop": RUNNER_STOP, "target": null,
            "expiry_at": scenario["expiry_at"], "wait_label": "await_break_accept",
            "invalidation": [
                {"kind": "PRICE_STOP", "spec": "trigger_level_break_intraday"},
                {"kind": "PRICE_STOP", "spec": "structure_break_intraday"},
                {"kind": "THESIS", "spec": "rvol_collapse"},
            ],
        },
    });
    let grade = json!({
        "grade": "A", "starter_grade": "A", "rule_version": "axes5:a3:b2:pb50",
        "a_reachable": false,
        "axes_hit": ["SCREENER_HIT", "CANDIDATE_TYPES", "PLAYBOOK_SCORE"],
        "axes_missing": [],
        "playbook": {"score": 71.25, "range": [71.25, 71.25], "axes": []},
        "source_eligible": true, "source_tags": ["SEPA_STAGE2"],
        "blank_reason": null,
    });
    let data_read = json!({
        "runtime_source": {"status": "READY", "blank_reason": null},
        "tracked": true, "tracked_blank_reason": null,
        "open": [row],
    });
    let grades = BTreeMap::from([("000001:S04_SWING_BREAKOUT:1".to_string(), grade)]);
    let runner = RunnerView::from_read(&data_read, &grades, "S04_SWING_BREAKOUT");
    assert!(runner.candidate.is_some() && runner.grade.is_some());
    let data = run(&Case {
        market: MarketId::Kr,
        ir: &ir,
        d1,
        runner,
        market_edge: Err("partition unreadable (golden)".into()),
        now_ns,
    });
    assert_eq!(data["status"], "PLAN", "{data:#}");
    assert_eq!(data["basis"]["coordinates"], "RUNNER_CANDIDATE");
    // The runner froze its own stop when the candidate became ready: it is the
    // one shown, and the answer says the bars of today give another.
    assert_eq!(data["stop"]["price"], RUNNER_STOP);
    assert!(
        data["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["field"] == "coordinates")
    );
    let ladder = &data["ladder"];
    assert_eq!(ladder["active"], true, "{ladder:#}");
    assert_eq!(ladder["if_active"], Value::Null);
    assert_eq!(ladder["starter"]["eligible_now"], true, "{ladder:#}");
    assert_eq!(ladder["starter"]["band_basis"], "RUNNER_FAMILY");
    // F02 = the breakout band (3 %).
    assert_eq!(ladder["starter"]["band_bp"], 300);
    let legs: Vec<&str> = ladder["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["leg"].as_str().unwrap())
        .collect();
    assert_eq!(legs, ["STARTER", "MAIN", "LEG2", "LEG3"], "{ladder:#}");
    // Every placed leg lies above the stop and below the starter, descending.
    let stop: i64 = data["stop"]["price"].as_str().unwrap().parse().unwrap();
    let mut previous = 9_960;
    for r in ladder["rows"].as_array().unwrap().iter().skip(2) {
        let p: i64 = r["price"].as_str().unwrap().parse().unwrap();
        assert!(stop < p && p < previous, "{ladder:#}");
        previous = p;
    }
    assert_eq!(data["now"]["grade"]["grade"], "A");
    assert_eq!(data["now"]["runner"]["family_eligible"], true);
    assert!(
        data["evidence"]["edge"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["market"].is_null())
    );
    assert_sentences(&data);
    assert_chart_is_the_plan(&data);
    golden(
        "symbol_plan_kr_runner",
        identity(MarketId::Kr, "000001", Some(true)),
        &data,
    );
}

/// US prices (cents, $95–$100) on the US grid: the same plan in dollars.
#[test]
fn us_live_breakout() {
    let ir = ir(S04_100);
    let d1 = bars(&breakout_path(1), MarketId::Us, 2, WICK);
    let data = run(&Case {
        market: MarketId::Us,
        ir: &ir,
        d1,
        runner: untracked(),
        market_edge: Ok(None),
        now_ns: at_ns("2026-09-25", 21),
    });
    assert_eq!(data["status"], "PLAN", "{data:#}");
    let first = data["summary"][0]["text"].as_str().unwrap();
    assert!(first.contains('$') && !first.contains('원'), "{first}");
    assert!(
        data["wait"]["text"]
            .as_str()
            .unwrap()
            .contains("1000만 달러")
    );
    assert_sentences(&data);
    assert_chart_is_the_plan(&data);
    golden(
        "symbol_plan_us",
        identity(MarketId::Us, "TEST", Some(false)),
        &data,
    );
}

/// No live detection: no plan, the detectors' unmet conditions and the
/// nearest resistance are what it waits for — never an empty answer.
#[test]
fn no_scenario_says_what_it_waits_for() {
    let ir = ir(S04_100);
    let d1 = bars(&quiet_path(), MarketId::Kr, 0, 10);
    let data = run(&Case {
        market: MarketId::Kr,
        ir: &ir,
        d1,
        runner: untracked(),
        market_edge: Ok(None),
        now_ns: at_ns("2026-09-25", 9),
    });
    assert_eq!(data["status"], "NO_PLAN", "{data:#}");
    assert_eq!(data["status_reason"]["code"], "NO_LIVE_DETECTION");
    assert_eq!(data["stop"]["price"], Value::Null);
    assert!(data["stop"]["blank_reason"].is_string());
    assert_eq!(data["ladder"]["rows"], json!([]));
    assert_eq!(data["chart"]["lines"], json!([]));
    let wait = data["wait"]["text"].as_str().unwrap();
    assert!(wait.contains("52주 신고가 돌파"), "{wait}");
    assert_sentences(&data);
    golden(
        "symbol_plan_none",
        identity(MarketId::Kr, "000002", Some(false)),
        &data,
    );
}

/// Too few completed bars to judge: NOT_READY with the scenario's reason.
#[test]
fn too_little_history_is_not_ready() {
    let ir = ir(S04_100);
    let mut path = quiet_path();
    path.closes.truncate(40);
    path.volumes.truncate(40);
    let d1 = bars(&path, MarketId::Kr, 0, 10);
    let data = run(&Case {
        market: MarketId::Kr,
        ir: &ir,
        d1,
        runner: untracked(),
        market_edge: Ok(None),
        now_ns: at_ns("2026-09-25", 9),
    });
    assert_eq!(data["status"], "NOT_READY", "{data:#}");
    assert_eq!(data["status_reason"]["code"], "INSUFFICIENT_HISTORY");
    assert_sentences(&data);
}

/// A plan with most of its evidence missing: the runner unreadable (no
/// candidate, no grade, no Family), the market statistics unreadable, the
/// weekly bars absent — each blank says why and the against list names it.
#[test]
fn a_plan_with_missing_evidence_says_what_is_missing() {
    let ir = ir(S04_110);
    let d1 = bars(&breakout_path(1), MarketId::Kr, 0, WICK);
    let data = run(&Case {
        market: MarketId::Kr,
        ir: &ir,
        d1,
        runner: RunnerView::unavailable(
            "UNREADABLE",
            "러너 상태 DB 를 읽지 못함 — 러너 후보·등급 없이 계산".into(),
        ),
        market_edge: Err("partition unreadable (golden)".into()),
        now_ns: at_ns("2026-09-25", 9),
    });
    assert_eq!(data["status"], "PLAN", "{data:#}");
    assert_eq!(data["now"]["grade"]["grade"], Value::Null);
    assert!(data["now"]["grade"]["blank_reason"].is_string());
    assert_eq!(data["now"]["runner"]["family"], Value::Null);
    assert!(data["now"]["runner"]["candidate_blank_reason"].is_string());
    // Family unknown: the runner's own fallback band (1.0 %) — stated.
    assert_eq!(data["ladder"]["starter"]["band_basis"], "FAMILY_UNKNOWN");
    assert_eq!(data["ladder"]["starter"]["band_bp"], 100);
    let codes: Vec<&str> = data["against"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["code"].as_str().unwrap())
        .collect();
    assert!(codes.contains(&"GRADE_UNKNOWN"), "{codes:?}");
    for item in data["evidence"]["edge"]["items"].as_array().unwrap() {
        if item["id"] == "breakout_retest" {
            assert!(
                item["market_blank_reason"]
                    .as_str()
                    .unwrap()
                    .contains("읽을 수 없음")
            );
        }
    }
    assert_sentences(&data);
    golden(
        "symbol_plan_gaps",
        identity(MarketId::Kr, "000001", None),
        &data,
    );
}

/// The ladder version this module names is the authored package whose
/// tranche policy plans the starter; 1.0.0 does not.
#[test]
fn the_ladder_version_is_the_authored_starter_package() {
    let with = ir(S04_110);
    assert_eq!(with.identity.version, LADDER_PACKAGE_VERSION);
    assert!(plans_starter(&with.capital_policy));
    assert!(!plans_starter(&ir(S04_100).capital_policy));
    // Both versions' guards are stated in words.
    for source in [S04_100, S04_110] {
        let ir = ir(source);
        for expr in [&ir.entry.can_arm, &ir.entry.can_trigger] {
            assert!(
                CONDITION_TEXTS.iter().any(|(text, _)| text == expr),
                "{expr}"
            );
        }
    }
}

#[test]
fn prices_and_percents_read_exactly() {
    assert_eq!(parse_price("10000", 0).unwrap().raw(), 10_000);
    assert_eq!(parse_price("584.7300", 4).unwrap().raw(), 5_847_300);
    assert_eq!(parse_price("584.73", 4).unwrap().raw(), 5_847_300);
    assert_eq!(parse_price("584.7301", 2), None);
    assert_eq!(parse_price("1e3", 0), None);
    assert_eq!(pct(-440), "-4.4%");
    assert_eq!(pct(5), "+0.1%");
    assert_eq!(pct(0), "0.0%");
    assert_eq!(pct_abs(300), "3.0%");
    let entry = Fixed::new(10_000, 0).unwrap();
    // The planner's chase limit: 10 000 × 1.03 on the KRX grid.
    assert_eq!(chase_limit(entry, 300, MarketId::Kr).unwrap().raw(), 10_300);
    assert_eq!(
        scaled(entry, LEVEL_BUFFER_BP, RoundMode::Up).unwrap().raw(),
        10_010
    );
    assert_eq!(
        scaled(entry, -TRIGGER_BREAK_BUFFER_BP, RoundMode::Up)
            .unwrap()
            .raw(),
        9_950
    );
    // A strict "below t" threshold is shown as ceil(t): for prices on the
    // grid, `close < 10 050 × 0.995 = 9 999.75` ⇔ `close < 10 000`.
    let trigger = Fixed::new(10_050, 0).unwrap();
    assert_eq!(
        scaled(trigger, -TRIGGER_BREAK_BUFFER_BP, RoundMode::Up)
            .unwrap()
            .raw(),
        10_000
    );
}

/// The runner view takes the S04 row that carries a scenario, never another
/// strategy's, and its grade by candidate id.
#[test]
fn the_runner_view_reads_the_s04_candidate_with_a_scenario() {
    let data = json!({
        "runtime_source": {"status": "READY", "blank_reason": null},
        "tracked": true, "tracked_blank_reason": null,
        "open": [
            {"candidate_id": "X:ACC_HIDDEN_GEM:1", "strategy_id": "ACC_HIDDEN_GEM", "scenario": {"entry": "1"}},
            {"candidate_id": "X:S04_SWING_BREAKOUT:1", "strategy_id": "S04_SWING_BREAKOUT", "scenario": null},
            {"candidate_id": "X:S04_SWING_BREAKOUT:2", "strategy_id": "S04_SWING_BREAKOUT", "scenario": {"entry": "2"}},
        ],
    });
    let grades = BTreeMap::from([("X:S04_SWING_BREAKOUT:2".to_string(), json!({"grade": "B"}))]);
    let view = RunnerView::from_read(&data, &grades, "S04_SWING_BREAKOUT");
    assert_eq!(
        view.candidate.unwrap()["candidate_id"],
        "X:S04_SWING_BREAKOUT:2"
    );
    assert_eq!(view.grade.unwrap()["grade"], "B");
    assert_eq!(view.tracked, Some(true));
}
