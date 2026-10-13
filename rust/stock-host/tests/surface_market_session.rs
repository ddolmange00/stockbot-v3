//! `ui.market_session.v1` (`plan/UI.md` §14, the T4 session chip): both
//! markets' session at request time from the calendars the runner boots on.
//!
//! The calendars are built as `BootInputs::load` builds them: the KR table
//! (`TradingDaySet::kr` + the exported `kr_session_hours`) and the NYSE rule.
//! The KR open days are a fixture — the weekdays of 2025-11-03..=2026-12-31
//! minus the closures this file names (2026-09-24/25 as a holiday) — and the
//! one dated table is the KRX-cited 2025-11-13 CSAT hours as
//! `python/stockbot_io/normalize/kr_special_sessions.v1.json` states them
//! (540/590/600/980/1000/1200, completion 990).
//!
//! Goldens live in `tests/fixtures/market_session/golden/` (the desk's vitest
//! and its FIXTURE mode read them); set `STOCK_HOST_UPDATE_GOLDEN=1` to
//! rewrite them, then review the diff by eye.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use chrono::{Datelike, NaiveDate, Weekday};
use serde_json::{Value, json};
use stock_data::calendar::{
    LocalMinute, MarketCalendar, SessionHours, TradingDaySet, UsRuleCalendar,
};
use stock_domain::market::MarketId;
use stock_host::legacy_import::py::parse_iso_text;
use stock_host::surface_http::envelope::SourceFile;
use stock_host::surface_http::market_session::{self, MarketInput};
use stock_host::surface_http::runtime::RuntimeConfig;

const KR_REVISION: &str = "XKRX:fixture:2025-11-03..2026-12-31";
const US_REVISION: &str = "XNYS-rule:fixture";

fn date(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

fn at(text: &str) -> i64 {
    parse_iso_text(text).unwrap() * 1_000
}

fn minute(total: u16) -> LocalMinute {
    LocalMinute::new((total / 60) as u8, (total % 60) as u8).unwrap()
}

/// The KR boot table of the fixture.
fn kr() -> TradingDaySet {
    let (start, end) = (date("2025-11-03"), date("2026-12-31"));
    let closed: BTreeSet<NaiveDate> = ["2026-09-24", "2026-09-25"].into_iter().map(date).collect();
    let open: BTreeSet<NaiveDate> = start
        .iter_days()
        .take_while(|day| *day <= end)
        .filter(|day| !matches!(day.weekday(), Weekday::Sat | Weekday::Sun))
        .filter(|day| !closed.contains(day))
        .collect();
    let csat = SessionHours {
        pre_open: minute(540),
        open_auction: minute(590),
        regular_open: minute(600),
        close_auction: minute(980),
        after_hours: minute(1000),
        closed: minute(1200),
        session_complete: minute(990),
    };
    TradingDaySet::kr(open, (start, end), KR_REVISION)
        .unwrap()
        .with_session_hours(BTreeMap::from([(date("2025-11-13"), csat)]))
        .unwrap()
}

fn us() -> UsRuleCalendar {
    UsRuleCalendar::nyse(US_REVISION).unwrap()
}

fn both(now_ns: i64) -> Value {
    let (kr, us) = (kr(), us());
    let inputs: [MarketInput<'_>; 2] = [
        (MarketId::Kr, Ok(&kr as &dyn MarketCalendar)),
        (MarketId::Us, Ok(&us as &dyn MarketCalendar)),
    ];
    market_session::data(&inputs, now_ns)
}

fn market<'a>(data: &'a Value, code: &str) -> &'a Value {
    data["markets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["market"] == code)
        .unwrap()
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

/// The file the route names when the deployment was read.
fn deployment_files() -> Value {
    json!([{
        "name": "shadow_config",
        "path": "C:/stock/deploy/shadow_config.json",
        "status": "OK",
        "blank_reason": null,
    }])
}

fn golden(name: &str, actual: &Value) {
    // SB-52: every blank of the model says why.
    let unreasoned = stock_host::surface_http::blank::reasonless_nulls(&actual["data"]);
    assert!(
        unreasoned.is_empty(),
        "{name}: null without a reason at {unreasoned:?}"
    );
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/market_session/golden")
        .join(format!("{name}.json"));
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

fn states(row: &Value) -> Vec<(&str, &str, &str)> {
    row["phases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|phase| {
            (
                phase["state"].as_str().unwrap(),
                phase["from"].as_str().unwrap(),
                phase["until"].as_str().unwrap(),
            )
        })
        .collect()
}

/// A normal Wednesday noon KST: KR in continuous matching, the US night closed.
#[test]
fn a_normal_day_follows_the_standard_tables() {
    let data = both(at("2026-09-23T03:02:00Z"));
    let kr = market(&data, "KR");
    assert_eq!(kr["status"], "READY");
    assert_eq!(kr["state"], "REGULAR");
    assert_eq!(kr["session_date"], "2026-09-23");
    assert_eq!(kr["day"], "TRADING_DAY");
    assert_eq!(kr["special"], Value::Null);
    assert_eq!(
        states(kr),
        vec![
            (
                "PRE_OPEN",
                "2026-09-22T23:00:00.000000Z",
                "2026-09-22T23:50:00.000000Z"
            ),
            (
                "OPEN_AUCTION",
                "2026-09-22T23:50:00.000000Z",
                "2026-09-23T00:00:00.000000Z"
            ),
            (
                "REGULAR",
                "2026-09-23T00:00:00.000000Z",
                "2026-09-23T06:20:00.000000Z"
            ),
            (
                "CLOSE_AUCTION",
                "2026-09-23T06:20:00.000000Z",
                "2026-09-23T06:40:00.000000Z"
            ),
            (
                "AFTER_HOURS",
                "2026-09-23T06:40:00.000000Z",
                "2026-09-23T11:00:00.000000Z"
            ),
        ]
    );
    assert_eq!(kr["session_complete"], "2026-09-23T06:30:00.000000Z");
    assert_eq!(
        kr["next"],
        json!({"state": "CLOSE_AUCTION", "at": "2026-09-23T06:20:00.000000Z"})
    );
    assert_eq!(kr["calendar_revision"], KR_REVISION);
    let us = market(&data, "US");
    // 23:02 ET on Tuesday: after the 20:00 close; the next phase is Wednesday's pre-market.
    assert_eq!(us["state"], "CLOSED");
    assert_eq!(us["session_date"], "2026-09-22");
    assert_eq!(us["day"], "TRADING_DAY");
    assert_eq!(
        us["next"],
        json!({"state": "PRE_OPEN", "at": "2026-09-23T08:00:00.000000Z"})
    );
    // The US has no separate auctions: equal boundaries collapse.
    assert_eq!(
        states(us)
            .iter()
            .map(|(state, _, _)| *state)
            .collect::<Vec<_>>(),
        vec!["PRE_OPEN", "REGULAR", "AFTER_HOURS"]
    );
    assert_eq!(data["blank_reason"], Value::Null);
    golden(
        "market_session_now_a",
        &json!({"data": data, "files": deployment_files()}),
    );
}

/// The 2025 CSAT day: the dated KRX hours (10:00 open, 16:30 completion), the
/// standard ones nowhere, and the difference stated.
#[test]
fn a_csat_day_runs_the_calendars_dated_hours() {
    let data = both(at("2025-11-13T00:30:00Z"));
    let kr = market(&data, "KR");
    // 09:30 KST: the shifted pre-open (09:00-09:50), not the standard continuous session.
    assert_eq!(kr["state"], "PRE_OPEN");
    assert_eq!(
        kr["next"],
        json!({"state": "OPEN_AUCTION", "at": "2025-11-13T00:50:00.000000Z"})
    );
    assert_eq!(
        states(kr),
        vec![
            (
                "PRE_OPEN",
                "2025-11-13T00:00:00.000000Z",
                "2025-11-13T00:50:00.000000Z"
            ),
            (
                "OPEN_AUCTION",
                "2025-11-13T00:50:00.000000Z",
                "2025-11-13T01:00:00.000000Z"
            ),
            (
                "REGULAR",
                "2025-11-13T01:00:00.000000Z",
                "2025-11-13T07:20:00.000000Z"
            ),
            (
                "CLOSE_AUCTION",
                "2025-11-13T07:20:00.000000Z",
                "2025-11-13T07:40:00.000000Z"
            ),
            (
                "AFTER_HOURS",
                "2025-11-13T07:40:00.000000Z",
                "2025-11-13T11:00:00.000000Z"
            ),
        ]
    );
    assert_eq!(kr["session_complete"], "2025-11-13T07:30:00.000000Z");
    assert_eq!(
        kr["special"]["note"],
        "달력 지정 특별 장시간(KST) — 정규장 개장 10:00(평소 09:00) · 정규장 종료 16:30(평소 15:30)"
    );
    assert_eq!(kr["special"]["provisional"], false);
    let changed: Vec<&str> = kr["special"]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| change["boundary"].as_str().unwrap())
        .collect();
    assert_eq!(
        changed,
        vec![
            "pre_open",
            "open_auction",
            "regular_open",
            "close_auction",
            "after_hours",
            "session_complete"
        ],
        "20:00 is unchanged"
    );
    // 19:30 ET the evening before: the US after-market.
    let us = market(&data, "US");
    assert_eq!(us["state"], "AFTER_HOURS");
    assert_eq!(
        us["next"],
        json!({"state": "CLOSED", "at": "2025-11-13T01:00:00.000000Z"})
    );
    golden(
        "market_session_csat",
        &json!({"data": data, "files": deployment_files()}),
    );
}

/// The 2026 CSAT day as the export writes it before KRX announces it: the
/// provisional `[U]` row of `kr_special_sessions.v1.json` (regular
/// 10:00-16:30 from the cited 2017-2025 pattern, auctions 09:50/16:20
/// derived, 08:00/16:30/20:00 placeholders), the boot calendar marking the
/// day provisional. 09:30 KST is not the regular session; the note says the
/// hours are provisional — and does not when the calendar does not mark them.
#[test]
fn a_provisional_day_runs_its_hours_and_says_they_are_provisional() {
    let provisional = SessionHours {
        pre_open: minute(480),
        open_auction: minute(590),
        regular_open: minute(600),
        close_auction: minute(980),
        after_hours: minute(990),
        closed: minute(1200),
        session_complete: minute(990),
    };
    let kr = kr()
        .with_session_hours(BTreeMap::from([(date("2026-11-19"), provisional)]))
        .unwrap();
    let us = us();
    let inputs: [MarketInput<'_>; 2] = [
        (MarketId::Kr, Ok(&kr as &dyn MarketCalendar)),
        (MarketId::Us, Ok(&us as &dyn MarketCalendar)),
    ];
    let days = BTreeSet::from([date("2026-11-19")]);
    let now = at("2026-11-19T00:30:00Z");
    let data = market_session::data_marked(&inputs, &[(MarketId::Kr, &days)], now);
    let row = market(&data, "KR");
    assert_eq!(
        row["state"], "PRE_OPEN",
        "09:30 KST is not the regular session"
    );
    assert_eq!(
        row["next"],
        json!({"state": "OPEN_AUCTION", "at": "2026-11-19T00:50:00.000000Z"})
    );
    assert_eq!(row["session_complete"], "2026-11-19T07:30:00.000000Z");
    assert_eq!(row["special"]["provisional"], true);
    assert_eq!(
        row["special"]["note"],
        "잠정 특별 장시간(KST · 거래소 미발표, 과거 공표 패턴 [U]) — 정규장 개장 10:00(평소 09:00) · \
         정규장 종료 16:30(평소 15:30)"
    );
    golden(
        "market_session_provisional",
        &json!({"data": data, "files": deployment_files()}),
    );
    // Unmarked (a calendar that does not carry the marker): the same hours, not provisional.
    let plain = market_session::data(&inputs, now);
    let row = market(&plain, "KR");
    assert_eq!(row["special"]["provisional"], false);
    assert!(
        row["special"]["note"]
            .as_str()
            .unwrap()
            .starts_with("달력 지정 특별 장시간(KST)")
    );
    // The marker names a day: the day after is a standard day.
    let next = market_session::data_marked(
        &inputs,
        &[(MarketId::Kr, &days)],
        at("2026-11-20T01:30:00Z"),
    );
    assert_eq!(market(&next, "KR")["special"], Value::Null);
}

/// A weekday the table closes: a holiday whose name the calendar does not
/// carry, the next transition on the next trading day.
#[test]
fn a_holiday_is_closed_with_its_reason_and_the_next_session() {
    let data = both(at("2026-09-25T00:00:00Z"));
    let kr = market(&data, "KR");
    assert_eq!(kr["status"], "READY");
    assert_eq!(kr["state"], "CLOSED");
    assert_eq!(kr["day"], "HOLIDAY");
    assert_eq!(
        kr["day_reason"],
        format!("거래소 휴장일 — 달력({KR_REVISION})에 개장일로 없음(휴일 이름은 달력에 없음)")
    );
    assert_eq!(kr["phases"], json!([]));
    assert_eq!(kr["session_complete"], Value::Null);
    // Friday closed, the weekend, Monday 08:00 KST.
    assert_eq!(
        kr["next"],
        json!({"state": "PRE_OPEN", "at": "2026-09-27T23:00:00.000000Z"})
    );
    // 20:00 ET exactly: the after-market has ended.
    let us = market(&data, "US");
    assert_eq!(us["state"], "CLOSED");
    assert_eq!(
        us["next"],
        json!({"state": "PRE_OPEN", "at": "2026-09-25T08:00:00.000000Z"})
    );
    golden(
        "market_session_now_b",
        &json!({"data": data, "files": deployment_files()}),
    );

    let saturday = both(at("2026-09-26T03:00:00Z"));
    let kr = market(&saturday, "KR");
    assert_eq!(kr["day"], "WEEKEND");
    assert_eq!(kr["day_reason"], "주말(토요일) 휴장");
    // The fixture lists 2026-06-03 open; the kernel's measured closure list closes it.
    let election = both(at("2026-06-03T03:00:00Z"));
    let kr = market(&election, "KR");
    assert_eq!(kr["state"], "CLOSED");
    assert_eq!(kr["day"], "AD_HOC_CLOSURE");
}

/// KR's after-market (15:40-20:00) and the US pre-market at the same instant.
#[test]
fn the_after_market_is_after_hours_until_twenty() {
    let data = both(at("2026-09-23T08:30:00Z"));
    let kr = market(&data, "KR");
    assert_eq!(kr["state"], "AFTER_HOURS");
    assert_eq!(
        kr["next"],
        json!({"state": "CLOSED", "at": "2026-09-23T11:00:00.000000Z"})
    );
    let us = market(&data, "US");
    assert_eq!(us["state"], "PRE_OPEN");
    assert_eq!(
        us["next"],
        json!({"state": "REGULAR", "at": "2026-09-23T13:30:00.000000Z"})
    );
    golden(
        "market_session_after_market",
        &json!({"data": data, "files": deployment_files()}),
    );
}

/// The NYSE rule's early close (the day after Thanksgiving): 13:00 ET.
#[test]
fn a_us_early_close_is_stated() {
    let data = both(at("2026-11-27T18:30:00Z"));
    let us = market(&data, "US");
    assert_eq!(us["state"], "AFTER_HOURS");
    assert_eq!(us["session_complete"], "2026-11-27T18:00:00.000000Z");
    assert_eq!(
        us["special"]["note"],
        "달력 지정 특별 장시간(ET) — 정규장 종료 13:00(평소 16:00)"
    );
}

/// Unknown is not closed: no deployment, an unreadable one, a date past the
/// table, a next transition past it.
#[test]
fn a_calendar_it_cannot_read_is_not_ready() {
    let now = at("2026-09-23T03:02:00Z");
    let (data, files) = market_session::read(&RuntimeConfig::default(), now);
    for code in ["KR", "US"] {
        let row = market(&data, code);
        assert_eq!(row["status"], "NOT_READY", "{code}");
        assert_eq!(row["state"], Value::Null, "{code}");
        assert!(
            row["blank_reason"]
                .as_str()
                .unwrap()
                .contains("--shadow-config")
        );
    }
    assert_eq!(files[0].status.code(), "MISSING");
    golden(
        "market_session_not_ready",
        &json!({"data": data, "files": files_json(&files)}),
    );

    let absent: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/market_session/absent_shadow_config.json");
    let config = RuntimeConfig {
        state_dirs: Vec::new(),
        shadow_configs: vec![absent],
    };
    let (data, files) = market_session::read(&config, now);
    assert_eq!(market(&data, "KR")["status"], "NOT_READY");
    assert_eq!(files[0].status.code(), "UNREADABLE");
    assert!(
        files[0]
            .blank_reason
            .as_deref()
            .unwrap()
            .starts_with("배포 설정 읽기 실패")
    );

    // Past the KR table: KR is unknown, the US rule still answers.
    let data = both(at("2027-02-01T03:00:00Z"));
    let kr = market(&data, "KR");
    assert_eq!(kr["status"], "NOT_READY");
    assert_eq!(kr["state"], Value::Null);
    assert!(kr["blank_reason"].as_str().unwrap().contains("표 범위 밖"));
    assert_eq!(market(&data, "US")["status"], "READY");
    assert!(data["blank_reason"].as_str().unwrap().starts_with("KR "));

    // The last day of the table, after 20:00: the state is known, the next is not.
    let data = both(at("2026-12-31T12:00:00Z"));
    let kr = market(&data, "KR");
    assert_eq!(kr["status"], "READY");
    assert_eq!(kr["state"], "CLOSED");
    assert_eq!(kr["next"], Value::Null);
    assert!(
        kr["blank_reason"]
            .as_str()
            .unwrap()
            .contains("2027-01-01 가 없음 — 다음 전환 시각을 정하지 못함")
    );
}
