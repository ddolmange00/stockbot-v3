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
const S04_130: &str =
    include_str!("../../../../../strategies/packages/S04_SWING_BREAKOUT/1.3.0/strategy.toml");

mod price_basis;
mod runner_parity;
mod setup_packages;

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
        candidates: Some(Vec::new()),
        closed: None,
        grade: None,
        floor: None,
        open: Some(Vec::new()),
    }
}

/// The answer's identity as `scenario::identity` states it; `tracked = None` is a deployment
/// with no config to read the universe from, with that producer's reason.
fn identity(market: MarketId, symbol: &str, tracked: Option<bool>) -> Map<String, Value> {
    let tracked_blank_reason = tracked
        .is_none()
        .then_some("배포 설정 미지정 — 러너 유니버스를 읽을 곳이 없음");
    let Value::Object(map) = json!({
        "market": market.code(),
        "instrument": symbol,
        "symbol": symbol,
        "name": null,
        "name_blank_reason": "골든 — 종목 사전 없음",
        "read_only": scenario::read_only(),
        "runner": {"tracked": tracked, "tracked_blank_reason": tracked_blank_reason},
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
    active_version: Option<&'a str>,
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
        active_version: case.active_version,
    })
}

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/symbol_plan/golden")
}

/// The golden for `name`: the `data` (with a fixed identity) and no files. Every blank of every
/// plan golden carries its reason (SB-52, `blank::reasonless_nulls`).
fn golden(name: &str, identity: Map<String, Value>, data: &Value) {
    let mut data = data.clone();
    if let Value::Object(map) = &mut data {
        for (k, v) in identity {
            map.insert(k, v);
        }
    }
    let unreasoned = crate::surface_http::blank::reasonless_nulls(&data);
    assert!(
        unreasoned.is_empty(),
        "{name}: null without a reason at {unreasoned:?}"
    );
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
    for key in ["against", "observations"] {
        for item in data[key].as_array().into_iter().flatten() {
            texts.push(item["text"].as_str().unwrap().to_string());
        }
    }
    // G1 (lead 10-18): the ladder's column notes and refusals, the status reason and the gaps
    // are sentences too — no version number, no raw code (the package fields hold them).
    let ladder = &data["ladder"];
    for t in [
        &ladder["refusal"]["text"],
        &ladder["if_active"]["text"],
        &ladder["if_active"]["refusal"]["text"],
        &data["status_reason"]["reason"],
    ]
    .into_iter()
    .filter_map(Value::as_str)
    {
        texts.push(t.to_string());
    }
    for gap in data["gaps"].as_array().into_iter().flatten() {
        if let Some(t) = gap["reason"].as_str() {
            texts.push(t.to_string());
        }
    }
    for t in &texts {
        assert!(!has_version_number(t), "a version number in {t}");
        assert!(!has_raw_code(t), "a raw code in {t}");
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

/// Whether `text` holds a `\d+.\d+.\d+` run (a package version).
fn has_version_number(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    (0..chars.len()).any(|start| {
        let mut at = start;
        for part in 0..3 {
            let digits = chars[at..]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .count();
            if digits == 0 {
                return false;
            }
            at += digits;
            if part < 2 {
                if chars.get(at) != Some(&'.') {
                    return false;
                }
                at += 1;
            }
        }
        start == 0 || !chars[start - 1].is_ascii_digit()
    })
}

/// Whether `text` holds a `SCREAMING_SNAKE` token (a raw code — `[A-Z]{2,}_[A-Z0-9_]+`).
fn has_raw_code(text: &str) -> bool {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .any(|token| {
            let upper = token.chars().take_while(char::is_ascii_uppercase).count();
            upper >= 2
                && token[upper..].starts_with('_')
                && token.len() > upper + 1
                && token
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        })
}

#[test]
fn the_sentence_checks_catch_versions_and_codes() {
    assert!(has_version_number("지금 판본 1.0.0은"));
    assert!(has_version_number("(1.12.3)"));
    assert!(!has_version_number("손익비 1.5 · 0.5 ATR · 10,050원"));
    assert!(has_raw_code("시나리오 없음(NO_LIVE_DETECTION)"));
    assert!(!has_raw_code("V1 손절 · X·H · ATR 14 · 1R"));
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
        active_version: None,
        now_ns: at_ns("2026-09-25", 9),
    };
    let data = run(&case);
    assert_eq!(data["status"], "PLAN", "{data:#}");
    assert_eq!(data["basis"]["coordinates"], "REQUEST_EVALUATION");
    // Parity 6: the quantities are the reference account's, and the runner holds no candidate here.
    assert_eq!(data["basis"]["account"]["code"], "REFERENCE_ACCOUNT");
    assert_eq!(data["basis"]["account"]["runner_candidates"], 0);
    assert_eq!(
        data["basis"]["account"]["text"],
        "러너 후보 아님 — 참조 계좌 계획"
    );
    assert_eq!(data["basis"]["account"]["blank_reason"], Value::Null);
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
    // The "if active" column names the tranche policy, never a (retired) package version: by
    // its plain name for the title and the sentences, the id in its own field only (G1).
    assert_eq!(ladder["if_active"]["version"], Value::Null);
    assert_eq!(ladder["if_active"]["policy_name"], STARTER_LADDER_WORDS);
    assert_eq!(
        ladder["if_active"]["tranche_policy"],
        STARTER_LADDER_POLICIES[0]
    );
    for text in [
        ladder["text"].as_str().unwrap(),
        ladder["starter_blank_reason"]["text"].as_str().unwrap(),
        ladder["if_active"]["version_blank_reason"]["text"]
            .as_str()
            .unwrap(),
    ] {
        assert!(!text.contains(STARTER_LADDER_POLICIES[0]), "{text}");
        assert!(text.contains(STARTER_LADDER_WORDS), "{text}");
    }
    for line in data["summary"].as_array().unwrap() {
        let text = line["text"].as_str().unwrap();
        assert!(!text.contains(STARTER_LADDER_POLICIES[0]), "{text}");
    }
    // The package's 1R rate (flat): the runner's function, its basis stated.
    let rate = &data["package"]["risk_rate"];
    assert_eq!(rate["policy_id"], "NAV_RISK_0P5PCT_V1");
    assert_eq!(rate["rate_ppm"], 5_000);
    assert_eq!(rate["rate_bp"], 50);
    assert_eq!(rate["flat_bp"], 50);
    assert_eq!(rate["setup_risk_base_ppm"], Value::Null);
    assert_eq!(rate["basis"], RISK_RATE_BASIS);
    assert_eq!(
        crate::surface_http::blank::reasonless_nulls(rate),
        Vec::<String>::new()
    );
    assert!(
        ladder["text"].as_str().unwrap().contains("1트랜치"),
        "{ladder:#}"
    );
    // No card (not a candidate) on a package that grades nothing (`plan.rs` `ungraded`): the
    // runner takes the starter on its band alone (FIX-1025 C2).
    assert_eq!(
        ladder["if_active"]["starter"]["reason"],
        "STARTER_IMMEDIATE"
    );
    assert!(
        data["against"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| !a["code"].as_str().unwrap().contains("GRADE_")),
        "{}",
        data["against"]
    );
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
    let runner = RunnerView::from_read(&data_read, &grades, &["S04_SWING_BREAKOUT"]);
    assert!(runner.candidate.is_some() && runner.grade.is_some());
    let data = run(&Case {
        market: MarketId::Kr,
        ir: &ir,
        d1,
        runner,
        market_edge: Err("partition unreadable (golden)".into()),
        active_version: None,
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
        active_version: None,
        now_ns: at_ns("2026-09-25", 21),
    });
    assert_eq!(data["status"], "PLAN", "{data:#}");
    let first = data["summary"][0]["text"].as_str().unwrap();
    assert!(first.contains('$') && !first.contains('원'), "{first}");
    // The floor is the runner's per symbol and session: named, its number a
    // gap — never the legacy fixed 1000만 달러.
    let wait = data["wait"]["text"].as_str().unwrap();
    assert!(wait.contains("러너가 그 종목·세션에 정한 하한"), "{wait}");
    assert!(!wait.contains("1000만 달러"), "{wait}");
    assert!(
        data["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|gap| gap["field"] == "turnover_floor"),
        "{data:#}"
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
        active_version: None,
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
        active_version: None,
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
        active_version: None,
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
    // No card on a package that grades nothing: no grade refusal (`plan.rs` `ungraded`).
    assert!(!codes.iter().any(|c| c.contains("GRADE_")), "{codes:?}");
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
    let view = RunnerView::from_read(&data, &grades, &["S04_SWING_BREAKOUT"]);
    assert_eq!(
        view.candidate.unwrap()["candidate_id"],
        "X:S04_SWING_BREAKOUT:2"
    );
    assert_eq!(view.grade.unwrap()["grade"], "B");
    assert_eq!(view.tracked, Some(true));
}

// ── the §4-1 invalidation model (S04 1.3.0) ─────────────────────────────────

const CANDIDATE: &str = "000001:S04_SWING_BREAKOUT:1";
/// The X/H the runner froze when its 1.3.0 candidate became ready (under the
/// base, on an earlier day): X = the base's 9,550 floor, H = X − 0.5 × ATR
/// 136 = 9,482 → 9,480 on the KRX tick. Today's evaluation of the same bars
/// finds the nearer 9,950 zone (no room for a leg above it).
const FROZEN_X: &str = "9550";
const FROZEN_H: &str = "9480";

/// The runner's open candidate of `ir`'s version on today's evaluation of
/// the same bars — the scenario as the runner froze it (entry, stop, the
/// structure floor; `froze` = the `(floor, stop)` it froze on an earlier
/// day instead), graded A with an eligible source, Family F02.
fn runner_on(
    ir: &NormalizedStrategyIr,
    market: MarketId,
    d1: &[Bar],
    now_ns: i64,
    froze: Option<(Option<&str>, &str)>,
) -> RunnerView {
    let cal = calendar(market);
    let s04 = scenario::evaluate(&Evaluation {
        market,
        ir,
        d1,
        w1: &[],
        calendar: &cal,
        now_ns,
    });
    let s = &s04["scenario"];
    assert!(s.is_object(), "{s04:#}");
    let (floor, stop) = match froze {
        Some((floor, stop)) => (json!(floor), json!(stop)),
        None => (s["floor"].clone(), s["stop"].clone()),
    };
    let row = json!({
        "candidate_id": CANDIDATE,
        "strategy_id": "S04_SWING_BREAKOUT",
        "strategy_version": ir.identity.version,
        "state": "SCENARIO_READY",
        "entry_state": "WATCH",
        "last_why_not": null,
        "family": {"family": "F02_BREAKOUT_CONTINUATION", "at": "2026-09-25T00:00:00.000000Z"},
        "scenario": {
            "entry": s["entry"], "stop": stop, "structure_floor": floor, "target": null,
            "expiry_at": s["expiry_at"], "wait_label": "await_break_accept",
            "invalidation": ir.scenario.invalidation.iter()
                .map(|i| json!({"kind": i.kind.code(), "spec": i.spec}))
                .collect::<Vec<_>>(),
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
    let data = json!({
        "runtime_source": {"status": "READY", "blank_reason": null},
        "tracked": true, "tracked_blank_reason": null,
        "open": [row],
    });
    let grades = BTreeMap::from([(CANDIDATE.to_string(), grade)]);
    RunnerView::from_read(&data, &grades, &["S04_SWING_BREAKOUT"])
}

fn raw(value: &Value) -> i64 {
    value
        .as_str()
        .unwrap_or_else(|| panic!("a price, got {value}"))
        .parse()
        .unwrap()
}

/// KR, S04 1.3.0 active, the runner's candidate on the breakout: the stop is
/// the hard stop H, X the frozen structure floor, the ladder the §4-1 kernel's
/// (legs strictly between X and the starter, every tranche within 1R at the
/// planned average), reward/risk a multiplier, the three invalidations judged
/// on a held lot, no weakening cell (no record of it is written), and X/H and the two bands
/// on the chart.
#[test]
fn kr_x_model_plans_on_x_and_h() {
    let ir = ir(S04_130);
    assert!(matches!(plan_model(&ir), PlanModel::XModel(_)));
    let d1 = bars(&breakout_path(1), MarketId::Kr, 0, WICK);
    let now_ns = at_ns("2026-09-25", 9);
    let runner = runner_on(
        &ir,
        MarketId::Kr,
        &d1,
        now_ns,
        Some((Some(FROZEN_X), FROZEN_H)),
    );
    let row = runner.candidate.clone().unwrap();
    let data = run(&Case {
        market: MarketId::Kr,
        ir: &ir,
        d1,
        runner,
        market_edge: Err("partition unreadable (golden)".into()),
        now_ns,
        active_version: None,
    });
    assert_eq!(data["status"], "PLAN", "{data:#}");
    assert_eq!(data["basis"]["coordinates"], "RUNNER_CANDIDATE");
    assert_eq!(data["package"]["plan_model"], "X_MODEL");
    assert_eq!(data["package"]["version"], "1.3.0");
    let (x, h, trigger) = (
        raw(&row["scenario"]["structure_floor"]),
        raw(&row["scenario"]["stop"]),
        raw(&row["scenario"]["entry"]),
    );
    assert!(h < x && x < trigger, "H {h} < X {x} < T {trigger}");
    // Stop = H, X = the frozen floor, the cushion X − H.
    assert_eq!(data["stop"]["basis"], "HARD_STOP");
    assert_eq!(raw(&data["stop"]["price"]), h);
    let model = &data["invalidation_model"];
    assert_eq!(raw(&model["x"]), x);
    assert_eq!(raw(&model["hard_stop"]), h);
    assert_eq!(raw(&model["cushion"]), x - h);
    assert_eq!(model["cushion_atr"], 0.5);
    assert_eq!(model["confirm"]["status"], "READY");
    // The confirmation threshold is the runner's own (`manage.rs` x_broken).
    let below = raw(&model["confirm"]["below"]);
    let xp = Fixed::new(x, 0).unwrap();
    assert!(crate::composition::manage::x_broken(
        Fixed::new(below - 1, 0).unwrap(),
        xp,
        50
    ));
    assert!(!crate::composition::manage::x_broken(
        Fixed::new(below, 0).unwrap(),
        xp,
        50
    ));
    assert_eq!(model["width"]["too_wide"], false);
    // No weakening record is written (FIX-1025 B1): no cell for it.
    assert!(model.get("weakening").is_none(), "{model}");
    assert!(model.get("weakening_text").is_none(), "{model}");
    // The ladder: the §4-1 kernel's, legs strictly between X and the starter.
    let ladder = &data["ladder"];
    assert_eq!(ladder["model"], "X_MODEL", "{ladder:#}");
    assert_eq!(ladder["refusal"], Value::Null, "{ladder:#}");
    let rows = ladder["rows"].as_array().unwrap();
    assert_eq!(rows[0]["leg"], "STARTER");
    let starter_limit = raw(&ladder["starter"]["limit"]);
    let mut above = starter_limit;
    let mut legs = 0;
    for r in rows
        .iter()
        .filter(|r| r["leg"] == "LEG2" || r["leg"] == "LEG3")
    {
        let p = raw(&r["price"]);
        assert!(x < p && p < above, "X {x} < {p} < {above}: {ladder:#}");
        above = p;
        legs += 1;
    }
    assert!(legs >= 1, "{ladder:#}");
    let plan = &ladder["x_plan"];
    assert_eq!(plan["within_1r"], true);
    assert!(raw(&plan["planned_risk"]) <= raw(&plan["budget_1r"]));
    let qty: i64 = rows.iter().map(|r| r["qty_ref"].as_i64().unwrap()).sum();
    assert_eq!(qty, plan["planned_qty"].as_i64().unwrap());
    // Reward/risk: a multiplier, no floor (no target → ×1).
    assert_eq!(data["reward"]["rr_mult"], 1.0);
    assert_eq!(data["reward"]["rr_floor"], Value::Null);
    // The three invalidations, judged on a held lot.
    let inv = data["invalidation"].as_array().unwrap();
    assert_eq!(inv.len(), 3);
    assert!(
        inv.iter()
            .all(|i| i["evaluated_by_runner"] == true && i["stage"] == "HOLDING")
    );
    let codes = |key: &str| -> Vec<String> {
        data[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["code"].as_str().unwrap().to_string())
            .collect()
    };
    // No weakening record is read, so it is neither an observation nor a refusal.
    assert!(!codes("observations").contains(&"SCENARIO_WEAKENED".to_string()));
    assert!(!codes("against").contains(&"SCENARIO_WEAKENED".to_string()));
    assert!(!codes("against").contains(&"STOP_TOO_WIDE".to_string()));
    // The chart: X and H lines, the pullback band and the cushion.
    let lines = data["chart"]["lines"].as_array().unwrap();
    let line = |key: &str| {
        lines
            .iter()
            .find(|l| l["key"] == key)
            .map(|l| raw(&l["price"]))
    };
    assert_eq!(line("plan:x"), Some(x));
    assert_eq!(line("plan:stop"), Some(h));
    let zones = data["chart"]["zones"].as_array().unwrap();
    let zone = |key: &str| {
        zones
            .iter()
            .find(|z| z["key"] == key)
            .map(|z| (raw(&z["lo"]), raw(&z["hi"])))
    };
    assert_eq!(zone("plan:ladder_band"), Some((x, trigger)));
    assert_eq!(zone("plan:cushion"), Some((h, x)));
    assert_sentences(&data);
    assert_chart_is_the_plan(&data);
    golden(
        "symbol_plan_kr_x",
        identity(MarketId::Kr, "000001", Some(true)),
        &data,
    );
}

/// US, S04 1.3.0, outside the runner's universe: the same X/H plan in
/// dollars, and the close confirmation of X judged as the runner judges it in
/// the US (STR-27, `STRATEGY.md` §4-1 판정 시점 근사): the latest trade at one
/// fixed instant five minutes before the regular session's completion
/// (`manage.rs` `US_CLOSE_JUDGEMENT_LEAD_MINUTES`), the exit in the minutes
/// left.
#[test]
fn us_x_model_judges_the_close_at_one_fixed_instant() {
    let ir = ir(S04_130);
    let d1 = bars(&breakout_path(1), MarketId::Us, 2, WICK);
    let now_ns = at_ns("2026-09-25", 21);
    let cal = calendar(MarketId::Us);
    let s04 = scenario::evaluate(&Evaluation {
        market: MarketId::Us,
        ir: &ir,
        d1: &d1,
        w1: &[],
        calendar: &cal,
        now_ns,
    });
    let data = run(&Case {
        market: MarketId::Us,
        ir: &ir,
        d1,
        runner: untracked(),
        market_edge: Ok(None),
        now_ns,
        active_version: None,
    });
    assert_eq!(data["status"], "PLAN", "{data:#}");
    assert_eq!(data["basis"]["coordinates"], "REQUEST_EVALUATION");
    let model = &data["invalidation_model"];
    assert_eq!(model["confirm"]["status"], "READY");
    assert_eq!(model["confirm"]["blank_reason"], Value::Null);
    let confirm = model["confirm"]["text"].as_str().unwrap();
    assert!(
        confirm
            .contains("정규장 종료 5분 전(15:55 ET, 조기폐장일은 그날 종료 5분 전) 고정 시점 1회"),
        "{confirm}"
    );
    assert!(!confirm.contains("마지막 10분"), "{confirm}");
    assert_eq!(model["x_source"], "base_low");
    assert!(model.get("weakening").is_none(), "{model}");
    let close = data["invalidation"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["spec"] == "invalidation_line_close_break")
        .unwrap();
    assert_eq!(close["evaluated_by_runner"], true);
    assert!(
        !data["against"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["code"] == "X_CONFIRM_NOT_READY")
    );
    // The request evaluation's floor is X, its stop H.
    assert_eq!(s04["scenario"]["stop_basis"], "HARD_STOP");
    assert_eq!(model["x"], s04["scenario"]["floor"]);
    assert_eq!(data["stop"]["price"], s04["scenario"]["stop"]);
    let first = data["summary"][0]["text"].as_str().unwrap();
    assert!(first.contains('$') && !first.contains('원'), "{first}");
    assert_sentences(&data);
    assert_chart_is_the_plan(&data);
    golden(
        "symbol_plan_us_x",
        identity(MarketId::Us, "TEST", Some(false)),
        &data,
    );
}

/// Version-aware: a runner candidate pinned to 1.1.0 while 1.3.0 is active is
/// planned under 1.1.0's package (`read` passes it when the registry has it)
/// and says the runner does not work it; when that package cannot be read,
/// the pinned coordinates are not mixed with 1.3.0's model — the request
/// evaluation under the active package, with a gap.
#[test]
fn a_candidate_pinned_to_another_version_keeps_its_own_plan() {
    let old = ir(S04_110);
    let new = ir(S04_130);
    let d1 = bars(&breakout_path(1), MarketId::Kr, 0, WICK);
    let now_ns = at_ns("2026-09-25", 9);
    let data = run(&Case {
        market: MarketId::Kr,
        ir: &old,
        d1: d1.clone(),
        runner: runner_on(&old, MarketId::Kr, &d1, now_ns, None),
        market_edge: Ok(None),
        now_ns,
        active_version: Some("1.3.0"),
    });
    assert_eq!(data["basis"]["coordinates"], "RUNNER_CANDIDATE");
    assert_eq!(data["package"]["plan_model"], "STARTER_LADDER");
    assert_eq!(data["package"]["pinned_version"], "1.1.0");
    assert_eq!(data["package"]["active_version"], "1.3.0");
    assert_eq!(data["invalidation_model"], Value::Null);
    assert_eq!(data["stop"]["basis"], "BASE_LOW");
    assert_eq!(data["ladder"]["model"], "STARTER_LADDER");
    assert!(
        data["against"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["code"] == "PIN_NOT_ACTIVE")
    );
    assert_sentences(&data);
    let data = run(&Case {
        market: MarketId::Kr,
        ir: &new,
        d1: d1.clone(),
        runner: runner_on(&old, MarketId::Kr, &d1, now_ns, None),
        market_edge: Ok(None),
        now_ns,
        active_version: None,
    });
    assert_eq!(data["basis"]["coordinates"], "REQUEST_EVALUATION");
    assert_eq!(data["package"]["plan_model"], "X_MODEL");
    assert_eq!(data["stop"]["basis"], "HARD_STOP");
    // The gap names the other pin in words; the versions themselves sit only in
    // the package fields (bb58c71dd, the e2e5b7c4e sentence rule).
    assert!(
        data["gaps"].as_array().unwrap().iter().any(
            |g| g["field"] == "coordinates" && !g["reason"].as_str().unwrap().contains("1.1.0")
        ),
        "{:#}",
        data["gaps"]
    );
    assert!(
        data["package"].to_string().contains("1.1.0"),
        "{:#}",
        data["package"]
    );
    assert_sentences(&data);
}

/// The §4-1 width rule is the runner's (`plan.rs` `x_width_refusal`, the
/// `invalidation_model` golden's numbers): anchor 10,200, cap 8 % — H 9,384
/// (816 = 8.0 %) passes, H 9,380 (820) refuses; and every version's plan
/// model is the one the runner decides.
#[test]
fn the_width_rule_and_the_plan_models_are_the_runners() {
    let p = |raw: i64| Fixed::new(raw, 0).unwrap();
    assert!(!x_too_wide(p(10_200), p(9_384), 80_000));
    assert!(x_too_wide(p(10_200), p(9_380), 80_000));
    assert_eq!(plan_model(&ir(S04_100)), PlanModel::OneTranche);
    assert_eq!(plan_model(&ir(S04_110)), PlanModel::StarterLadder);
    let PlanModel::XModel(rules) = plan_model(&ir(S04_130)) else {
        panic!("1.3.0 is the X model");
    };
    assert_eq!(
        rules,
        XRules {
            width_cap_ppm: 80_000,
            cushion_atr_ppm: 500_000,
            confirm_tf: "D1",
            confirm_bars: 1,
            confirm_buffer_bps: 50,
            geometry: LadderGeometry::V1,
        }
    );
    let flat = risk_rate(&ir(S04_130), None, MarketId::Kr).unwrap();
    assert_eq!((flat.ppm, flat.tiers, flat.scope), (5_000, false, None));
    assert_eq!(flat.policy_id, "NAV_RISK_0P5PCT_V1");
    assert_eq!(ppm_ratio(500_000), "0.5");
    assert_eq!(ppm_ratio(1_250_000), "1.25");
    assert_eq!(ppm_pct(80_000), "8%");
    assert_eq!(part_pct(71, 212), "33.5%");
}

// ── the X-1 floor ───────────────────────────────────────────────────────────

/// A `ui.runtime_instrument.v1` `session_floor` as the runner published it.
fn session_floor(session: &str, set: Option<(f64, &str, Option<f64>, Option<f64>)>) -> Value {
    match set {
        Some((value, basis, quantile, share)) => json!({
            "status": "READY", "blank_reason": null, "session": session,
            "floor_status": "READY", "value": value, "basis": basis,
            "raw_quantile": quantile, "regular_share": share,
            "sample_sessions": if share.is_some() { 20 } else { 14 },
            "skipped_sessions": 0, "why": null,
        }),
        None => json!({
            "status": "READY", "blank_reason": null, "session": session,
            "floor_status": "NOT_READY", "value": null, "basis": null,
            "raw_quantile": null, "regular_share": null, "sample_sessions": 4,
            "skipped_sessions": 0,
            "why": "4 usable regular-session cross-sections, fewer than 10 (0 skipped)",
        }),
    }
}

fn tracked_with(floor: Option<Value>) -> RunnerView {
    RunnerView {
        status: "READY".into(),
        tracked: Some(true),
        floor,
        ..RunnerView::default()
    }
}

const KR_SET: (f64, &str, Option<f64>, Option<f64>) = (
    2_480_000_000.0,
    "regular_quantile_recalibrated",
    Some(2_480_000_000.0),
    None,
);
const KR_SET_WORDS: &str = "하한 24.8억 원(정규장 거래대금 분위, 단면 14개)";

/// The plan names the runner's floor for the session in progress — the
/// number and what it rests on — and otherwise the plain words and why:
/// not set (the runner's why), not set yet this session, outside the session,
/// the runner not read, the instrument not the runner's. Nothing here
/// computes a floor.
#[test]
fn the_turnover_floor_is_the_runners_for_the_session_in_progress() {
    let ir = ir(S04_100);
    let floor_of = |market: MarketId, runner: &RunnerView, now_ns: i64| {
        let cal = calendar(market);
        FloorView::of(&PlanInput {
            market,
            strategy_id: "S04_SWING_BREAKOUT",
            ir: &ir,
            d1: &[],
            w1: &[],
            calendar: &cal,
            now_ns,
            runner,
            market_edge: &Ok(None),
            active_version: None,
        })
    };
    // 11:00 KST and 18:00 KST of Friday 2026-09-25; 11:00 EDT of that day.
    let kr_open = at_ns("2026-09-25", 2);
    let kr_closed = at_ns("2026-09-25", 9);
    let us_open = at_ns("2026-09-25", 15);

    let kr = floor_of(
        MarketId::Kr,
        &tracked_with(Some(session_floor("2026-09-25", Some(KR_SET)))),
        kr_open,
    );
    assert_eq!(
        kr,
        FloorView::Set(format!("러너가 이 세션에 정한 {KR_SET_WORDS}"))
    );
    assert_eq!(kr.gap(), None);
    assert_eq!(
        kr.words(MarketId::Kr),
        format!("러너가 이 세션에 정한 {KR_SET_WORDS}")
    );

    let clamped = floor_of(
        MarketId::Kr,
        &tracked_with(Some(session_floor(
            "2026-09-25",
            Some((
                1_000_000_000.0,
                "regular_quantile_clamped_low",
                Some(820_000_000.0),
                None,
            )),
        ))),
        kr_open,
    );
    assert_eq!(
        clamped,
        FloorView::Set(
            "러너가 이 세션에 정한 하한 10.0억 원(정규장 거래대금 분위 8.2억을 하한까지 올림, 단면 14개)"
                .into()
        )
    );

    let us = floor_of(
        MarketId::Us,
        &tracked_with(Some(session_floor(
            "2026-09-25",
            Some((
                4_300_000.0,
                "regular_volume_share_of_threshold",
                None,
                Some(0.43),
            )),
        ))),
        us_open,
    );
    assert_eq!(
        us,
        FloorView::Set(
            "러너가 이 세션에 정한 하한 430만 달러(1000만 달러 × 정규장 거래소 체결 거래량 비중 43%, 최근 20세션 중앙값)"
                .into()
        )
    );

    // Not set: the runner's why.
    let unset = floor_of(
        MarketId::Kr,
        &tracked_with(Some(session_floor("2026-09-25", None))),
        kr_open,
    );
    assert_eq!(
        unset.gap(),
        Some(
            "러너가 이 세션(2026-09-25) 하한을 정하지 못함 — 4 usable regular-session cross-sections, fewer than 10 (0 skipped)"
        )
    );
    assert_eq!(unset.words(MarketId::Kr), "러너가 그 세션에 정한 하한");

    // Only an earlier session's: not this session's number.
    let earlier = floor_of(
        MarketId::Kr,
        &tracked_with(Some(session_floor("2026-09-24", Some(KR_SET)))),
        kr_open,
    );
    assert_eq!(
        earlier.gap(),
        Some(
            format!(
                "이 세션(2026-09-25) 하한은 러너가 아직 정하지 않음 — 개장 뒤 국장 첫 체결 때 정함 · 지난 세션(2026-09-24) {KR_SET_WORDS}"
            )
            .as_str()
        )
    );
    let none_yet = floor_of(MarketId::Us, &tracked_with(None), us_open);
    assert_eq!(
        none_yet.gap(),
        Some(
            "이 세션(2026-09-25) 하한은 러너가 아직 정하지 않음 — 개장 뒤 이 종목 첫 체결 때 정함"
        )
    );

    // Outside the session: the next one's is not set; the last one's is told.
    let closed = floor_of(
        MarketId::Kr,
        &tracked_with(Some(session_floor("2026-09-25", Some(KR_SET)))),
        kr_closed,
    );
    assert_eq!(
        closed.gap(),
        Some(
            format!(
                "장중이 아님 — 다음 세션 하한은 그 세션 개장 뒤 러너가 정함 · 지난 세션(2026-09-25) {KR_SET_WORDS}"
            )
            .as_str()
        )
    );

    // The runner not read; the instrument not the runner's.
    let unread = floor_of(
        MarketId::Kr,
        &RunnerView::unavailable("UNREADABLE", "runtime.sqlite 를 열 수 없음".into()),
        kr_open,
    );
    assert_eq!(
        unread.gap(),
        Some("러너 상태를 읽지 못해 세션 하한을 보일 수 없음 — runtime.sqlite 를 열 수 없음")
    );
    let outside = floor_of(MarketId::Kr, &untracked(), kr_open);
    assert!(
        outside
            .gap()
            .is_some_and(|why| why.starts_with("러너가 보지 않는 종목이라 세션 하한이 없음 — ")),
        "{outside:?}"
    );
}

/// A set floor reaches the plan's sentences — the trigger condition and the
/// waiting line carry its number — and the plan has no floor gap; unset, the
/// sentences keep the plain words and the gap says why.
#[test]
fn a_plan_names_the_runners_floor_in_its_entry_sentences() {
    let ir = ir(S04_100);
    let d1 = bars(&breakout_path(1), MarketId::Kr, 0, WICK);
    let plan = |runner: RunnerView| {
        run(&Case {
            market: MarketId::Kr,
            ir: &ir,
            d1: d1.clone(),
            runner,
            market_edge: Ok(None),
            active_version: None,
            now_ns: at_ns("2026-09-25", 2),
        })
    };
    let trigger_text = |data: &Value| -> String {
        data["wait"]["conditions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["code"] == "TRIGGER")
            .and_then(|c| c["text"].as_str())
            .unwrap_or_default()
            .to_string()
    };
    let floor_gaps = |data: &Value| -> Vec<String> {
        data["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|g| g["field"] == "turnover_floor")
            .filter_map(|g| g["reason"].as_str().map(str::to_string))
            .collect()
    };

    let set = plan(tracked_with(Some(session_floor(
        "2026-09-25",
        Some(KR_SET),
    ))));
    assert_eq!(set["status"], "PLAN", "{set:#}");
    assert!(!set["wait"]["trigger"].is_null(), "{set:#}");
    assert!(trigger_text(&set).contains(KR_SET_WORDS), "{set:#}");
    assert!(
        set["wait"]["text"].as_str().unwrap().contains(KR_SET_WORDS),
        "{set:#}"
    );
    assert!(floor_gaps(&set).is_empty(), "{set:#}");

    let unset = plan(tracked_with(Some(session_floor("2026-09-25", None))));
    assert!(
        trigger_text(&unset).contains("러너가 그 세션에 정한 하한 이상"),
        "{unset:#}"
    );
    assert_eq!(
        floor_gaps(&unset),
        [
            "러너가 이 세션(2026-09-25) 하한을 정하지 못함 — 4 usable regular-session cross-sections, fewer than 10 (0 skipped)"
        ]
    );
}

/// `plan.rs` `below_threshold` · `ungraded`: a card is judged whatever the package; with no card
/// only a `SETUP_V2` package (S04 1.6.0) refuses — 1.3.0 (no setup factory) takes the band.
#[test]
fn only_a_grading_package_refuses_a_candidate_with_no_card() {
    let v2 = ir(include_str!(
        "../../../../../strategies/packages/S04_SWING_BREAKOUT/1.6.0/strategy.toml"
    ));
    assert!(super::grades_entries(&v2));
    assert!(!super::grades_entries(&ir(S04_130)));
    assert_eq!(super::card_admitted(None, true), Err("GRADE_UNKNOWN"));
    assert_eq!(super::card_admitted(None, false), Ok(()));
    let c = json!({"grade": "C", "starter_grade": null});
    assert_eq!(
        super::card_admitted(Some(&c), false),
        Err("DESK_GRADE_NOT_ADMITTED")
    );
    let b = json!({"grade": "B", "starter_grade": "B"});
    assert_eq!(super::card_admitted(Some(&b), true), Ok(()));
}

/// FIX-1025 C2: the starter is the runner's — its card admitted, then the band. A B card (the
/// day record's `candidate_day.grade`, admitted by the default entry grades) is no grade refusal
/// (the retired AND chain refused anything but A); a C card is refused `DESK_GRADE_NOT_ADMITTED`, in
/// the starter and among `against`, the grade block naming the card and why it does not enter —
/// without its letter (2026-10-26: a grade outside the entry grades is not shown).
#[test]
fn the_starter_reads_the_runners_card_grade() {
    let ir = ir(S04_130);
    let d1 = bars(&breakout_path(1), MarketId::Kr, 0, WICK);
    let now_ns = at_ns("2026-09-25", 9);
    let card = |grade: &str, admitted: bool| {
        let mut doc = json!({
            "grade": if admitted { json!(grade) } else { Value::Null },
            "basis": "CANDIDATE_DAY", "card_session": "2026-09-24",
            "card_setup": "BREAKOUT_RETEST", "card_score_ppm": 700_000,
            "card_updated_at": "2026-09-24T00:00:00.000000Z",
            "starter_grade": if admitted { json!(grade) } else { Value::Null },
            "admitted_grades": "A·B", "admitted_basis": "DEPLOY",
            "rule_version": null, "a_reachable": null, "axes_hit": [], "axes_missing": [],
            "playbook": null, "source_eligible": null, "source_tags": [],
            "blank_reason": if admitted { Value::Null } else { json!("카드 등급이 러너 진입 등급(A·B) 밖 — 시험") },
        });
        crate::surface_http::blank::reason_nulls(&mut doc, |key| {
            crate::surface_http::blank::not_applicable(format!("{key} — 시험"))
        });
        doc
    };
    let plan = |doc: Value| {
        let mut runner = runner_on(
            &ir,
            MarketId::Kr,
            &d1,
            now_ns,
            Some((Some(FROZEN_X), FROZEN_H)),
        );
        runner.grade = Some(doc);
        run(&Case {
            market: MarketId::Kr,
            ir: &ir,
            d1: d1.clone(),
            runner,
            market_edge: Err("partition unreadable (golden)".into()),
            now_ns,
            active_version: None,
        })
    };
    let codes = |data: &Value| -> Vec<String> {
        data["against"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|a| a["code"].as_str().map(str::to_string))
            .collect()
    };
    let b = plan(card("B", true));
    assert!(
        !codes(&b).iter().any(|c| c.starts_with("GRADE_")),
        "{:?}",
        codes(&b)
    );
    let reason = b["ladder"]["starter"]["reason"].as_str().unwrap_or("");
    assert!(!reason.starts_with("GRADE_"), "{reason}");
    assert_eq!(b["now"]["grade"]["grade"], "B");
    assert_eq!(b["now"]["grade"]["basis"], "CANDIDATE_DAY");
    let c = plan(card("C", false));
    assert!(
        codes(&c).contains(&"DESK_GRADE_NOT_ADMITTED".to_string()),
        "{:?}",
        codes(&c)
    );
    assert_eq!(c["ladder"]["starter"]["reason"], "DESK_GRADE_NOT_ADMITTED");
    assert_eq!(c["ladder"]["starter"]["eligible_now"], false);
    assert_eq!(c["now"]["grade"]["grade"], Value::Null);
    assert_eq!(c["now"]["grade"]["basis"], "CANDIDATE_DAY");
    assert!(c["now"]["grade"]["starter_grade"].is_null());
    assert!(
        !c.to_string().contains("카드 등급 C"),
        "the letter of a grade outside the entry grades is not shown"
    );
    assert!(
        crate::surface_http::blank::reasonless_nulls(&c["now"]["grade"]).is_empty(),
        "{}",
        c["now"]["grade"]
    );
}
