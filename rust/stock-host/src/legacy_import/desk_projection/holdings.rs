//! Holding events: the Rust Shadow runner's own holdings joined with the event sources the desk
//! collector writes (STR-9/STR-10 — "what is scheduled for what I hold").
//!
//! Until 2026-10-03 the Python axis `holding_events` joined these sources with the **legacy**
//! counterfactual ledger's held/target set (`shared.contracts.legacy_holdings`), which nothing
//! updates after the Rust cutover. The holdings are now the runner's (`open_positions` of the
//! market's Shadow account, read by `surface_http::runtime::holding_events` through the same
//! read-only, generation-checked adapter as `ui.runtime_account.v1`); the collector only collects
//! (`stockbot/analysis/holding_events.py`), and the join is this module:
//!
//! | axis | KR source | US |
//! |---|---|---|
//! | `earnings` | `kr_earnings_calendar.json` (DART pattern backcast L3 / statutory L4, labels kept) | `ABSENT` |
//! | `management_designation`, `trading_halt` | `kr_holding_status.v1.json` (KIS `inquire-price` status per held symbol) | `UNSUPPORTED` |
//! | `ex_dividend` | `ABSENT` (the depository schedule is collected but its fields are unconfirmed) | `ABSENT` |
//! | `accumulate_review` | `ABSENT` (no §7-2 review deadline in the runner's book) | `ABSENT` |
//!
//! Rules carried over from the Python axis:
//!
//! * A source that is not there is `ABSENT`/`MISSING`/`UNAVAILABLE` with its reason, never an
//!   empty "no events" list; a held symbol a source did not cover is listed as uncovered.
//! * The status axes use the four states `LIVE`/`DEGRADED`/`EMPTY`/`UNAVAILABLE`: a status that
//!   was not observed for half or more of the held symbols is `DEGRADED`, for all of them
//!   `UNAVAILABLE` (a failed lookup is not "not designated").
//! * `earnings_today` fires on `basis == "pattern"` only (a statutory deadline is not a date).
//! * A source older than [`MAX_AGE_CALENDAR_DAYS`] calendar days is `STALE`.
//!
//! When the runner's holdings could not be read (not serving, no account, unreadable store) the
//! holdings are `null` and every holdings-dependent axis is `NOT_READY` with that reason — never
//! "nothing held". Pure: the caller reads the files and the book.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use super::super::py::py_clip;
use super::files::JsonRead;
use super::pyv::{get, str_only};

/// The collector's KIS status file under `data/state`.
pub const KR_HOLDING_STATUS_FILENAME: &str = "kr_holding_status.v1.json";
/// Its `schema`.
pub const KR_HOLDING_STATUS_SCHEMA: &str = "kr_holding_status.v1";
/// The KR earnings calendar cache under `data/state`.
pub const KR_EARNINGS_FILENAME: &str = "kr_earnings_calendar.json";
/// A source dated more than this many calendar days before today is `STALE` (the dashboard's
/// calendar-day fallback for a once-a-day producer: a weekend plus one day).
pub const MAX_AGE_CALENDAR_DAYS: i64 = 3;

/// The axis keys, in the order the Python axis published them.
pub const AXES: [&str; 5] = [
    "ex_dividend",
    "management_designation",
    "trading_halt",
    "earnings",
    "accumulate_review",
];

const EX_DIVIDEND_KR: &str = "KR 배당 기준일·배당락일을 결합하지 않음 — 예탁원 배당 일정(kis_ksd)은 lake events 로 수집되지만 응답 칸이 실호출로 확인되지 않아 날짜를 읽지 않음. '배당락 없음'이 아니라 '소스 미결합'.";
const EX_DIVIDEND_US: &str = "미장 배당락·분할 일정을 결합하지 않음 — 해외 권리(kis_us_rights) 수집분은 해석 전. '배당락 없음'이 아니라 '소스 미결합'.";
const ACCUMULATE_ABSENT: &str = "Rust 러너 보유 원장에 §7-2 재평가 기한(편입일·논지 지평) 생산자 없음 — 레거시 편입 목표 원장은 컷오버 후 갱신되지 않아 쓰지 않음";
const US_EARNINGS_ABSENT: &str = "미장 실적 발표 일정 생산자 없음";
const US_STATUS_UNSUPPORTED: &str =
    "KIS 종목상태(관리종목·거래정지) 조회는 국내 종목 전용 — 미장 거래정지 생산자 없음";

/// One held instrument of the runner's book (its lots grouped).
#[derive(Clone, Debug, PartialEq)]
pub struct Holding {
    /// The permanent id.
    pub instrument_id: String,
    /// The venue symbol the deployment maps it to (`None` = not attributed).
    pub symbol: Option<String>,
    /// The display name (or `null`).
    pub name: Value,
    /// Why `symbol`/`name` is missing.
    pub blank_reason: Option<String>,
    /// The open lots (`open_positions.position_id`), oldest first.
    pub position_ids: Vec<String>,
    /// The oldest lot's opening, RFC 3339 UTC.
    pub opened_at: Option<String>,
    /// The managing strategies of the lots.
    pub strategies: Vec<String>,
}

/// The runner's book as one read found it.
#[derive(Clone, Debug, PartialEq)]
pub enum Book {
    /// The runner is serving and its holdings were read (possibly none).
    Held(Vec<Holding>),
    /// The holdings are unknown: `(code, reason)`.
    Unread(&'static str, String),
}

/// The event sources (the caller reads the files).
pub struct Sources<'a> {
    /// `kr_earnings_calendar.json`.
    pub earnings: &'a JsonRead,
    /// `kr_holding_status.v1.json`.
    pub status: &'a JsonRead,
}

fn absent(reason: &str) -> Value {
    json!({"status": "ABSENT", "blank_reason": reason, "rows": []})
}

fn not_ready(reason: &str) -> Value {
    json!({"status": "NOT_READY", "blank_reason": reason, "rows": null})
}

/// Calendar days from `date` to `today` (both `YYYY-MM-DD`).
fn age_days(date: &str, today: &str) -> Option<i64> {
    let parse = |text: &str| chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").ok();
    Some((parse(today)? - parse(date)?).num_days())
}

/// `{basis, date, age_days, max_age_days, stale}` of a source dated `date`.
fn freshness(date: Option<&str>, today: &str) -> (Value, bool) {
    let age = date.and_then(|date| age_days(date, today));
    let stale = age.is_none_or(|age| age > MAX_AGE_CALENDAR_DAYS);
    (
        json!({
            "basis": "calendar_days",
            "date": date,
            "age_days": age,
            "max_age_days": MAX_AGE_CALENDAR_DAYS,
        }),
        stale,
    )
}

/// The holdings and the axes for `market`, `today` being the market's local date.
pub fn project(market: &str, book: &Book, sources: &Sources<'_>, today: &str) -> Value {
    let holdings = match book {
        Book::Held(holdings) => holdings,
        Book::Unread(code, reason) => {
            let mut axes = Map::new();
            for axis in AXES {
                let value = match (axis, market) {
                    ("ex_dividend", "KR") => absent(EX_DIVIDEND_KR),
                    ("ex_dividend", _) => absent(EX_DIVIDEND_US),
                    ("accumulate_review", _) => absent(ACCUMULATE_ABSENT),
                    _ => not_ready(reason),
                };
                axes.insert(axis.to_string(), value);
            }
            return json!({
                "trading_date": today,
                "holdings": null,
                "holdings_status": code,
                "holdings_blank_reason": reason,
                "symbols": null,
                "unattributed": null,
                "axes": axes,
                "earnings_today": null,
            });
        }
    };
    let rows: Vec<Value> = holdings
        .iter()
        .map(|h| {
            json!({
                "instrument_id": h.instrument_id,
                "symbol": h.symbol,
                "name": h.name,
                "lot_count": h.position_ids.len(),
                "position_ids": h.position_ids,
                "opened_at": h.opened_at,
                "strategies": h.strategies,
                "blank_reason": h.blank_reason,
            })
        })
        .collect();
    // Symbols in book order, each once; an instrument without a venue symbol cannot be joined.
    let mut symbols: Vec<String> = Vec::new();
    for symbol in holdings.iter().filter_map(|h| h.symbol.as_ref()) {
        if !symbols.contains(symbol) {
            symbols.push(symbol.clone());
        }
    }
    let unattributed: Vec<&str> = holdings
        .iter()
        .filter(|h| h.symbol.is_none())
        .map(|h| h.instrument_id.as_str())
        .collect();
    let mut axes = Map::new();
    let earnings_today;
    if market == "KR" {
        let (earnings, today_list) = kr_earnings(sources.earnings, &symbols, today);
        earnings_today = today_list;
        let (management, halt) = kr_status(sources.status, &symbols, today);
        axes.insert("ex_dividend".into(), absent(EX_DIVIDEND_KR));
        axes.insert("management_designation".into(), management);
        axes.insert("trading_halt".into(), halt);
        axes.insert("earnings".into(), earnings);
    } else {
        earnings_today = Value::Null;
        axes.insert("ex_dividend".into(), absent(EX_DIVIDEND_US));
        for axis in ["management_designation", "trading_halt"] {
            axes.insert(
                axis.into(),
                json!({"status": "UNSUPPORTED", "blank_reason": US_STATUS_UNSUPPORTED, "rows": []}),
            );
        }
        axes.insert("earnings".into(), absent(US_EARNINGS_ABSENT));
    }
    axes.insert("accumulate_review".into(), absent(ACCUMULATE_ABSENT));
    json!({
        "trading_date": today,
        "holdings": rows,
        "holdings_status": "SERVING",
        "holdings_blank_reason": if holdings.is_empty() {
            json!("러너 장부에 열린 보유 없음(러너 가동 중 판독)")
        } else {
            Value::Null
        },
        "symbols": symbols,
        "unattributed": unattributed,
        "axes": axes,
        "earnings_today": earnings_today,
    })
}

const EARNINGS_FIELDS: [&str; 6] = [
    "symbol",
    "date",
    "basis",
    "estimated",
    "n_samples",
    "deadline",
];

/// The earnings axis and `earnings_today` (`null` while the calendar cannot be read).
fn kr_earnings(read: &JsonRead, symbols: &[String], today: &str) -> (Value, Value) {
    let raw = match read {
        JsonRead::Missing => {
            return (
                json!({"status": "MISSING", "rows": null,
                       "blank_reason": "실적 캘린더 캐시 없음 — kr_earnings 수집 첫 배치 전 또는 DART_API_KEY 미배선"}),
                Value::Null,
            );
        }
        JsonRead::Broken(reason) => {
            return (
                json!({"status": "BROKEN", "rows": null, "blank_reason": null,
                       "error": py_clip(&format!("kr_earnings 캐시 손상: {reason}"), 300)}),
                Value::Null,
            );
        }
        JsonRead::Loaded(value) => match value.as_object() {
            Some(raw) => raw,
            None => {
                return (
                    json!({"status": "BROKEN", "rows": null, "blank_reason": null,
                           "error": "kr_earnings 캐시가 JSON 객체가 아님"}),
                    Value::Null,
                );
            }
        },
    };
    let wanted: BTreeSet<&str> = symbols.iter().map(String::as_str).collect();
    let calendar: Vec<&Map<String, Value>> = raw
        .get("rows")
        .and_then(Value::as_array)
        .map(|rows| rows.iter().filter_map(Value::as_object).collect())
        .unwrap_or_default();
    let covered: BTreeSet<&str> = calendar
        .iter()
        .filter_map(|row| row.get("symbol").and_then(Value::as_str))
        .collect();
    let mut rows: Vec<&Map<String, Value>> = calendar
        .iter()
        .copied()
        .filter(|row| {
            row.get("symbol")
                .and_then(Value::as_str)
                .is_some_and(|s| wanted.contains(s))
        })
        .collect();
    let text = |row: &Map<String, Value>, key: &str| {
        row.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    rows.sort_by_key(|row| (text(row, "date"), text(row, "symbol")));
    let today_symbols: BTreeSet<String> = rows
        .iter()
        .filter(|row| {
            row.get("date").and_then(Value::as_str) == Some(today)
                && row.get("basis").and_then(Value::as_str) == Some("pattern")
        })
        .map(|row| text(row, "symbol"))
        .collect();
    let uncovered: Vec<&str> = symbols
        .iter()
        .map(String::as_str)
        .filter(|s| !covered.contains(s))
        .collect();
    let kst_date = raw.get("kst_date").and_then(Value::as_str);
    let (fresh, stale) = freshness(kst_date, today);
    let (status, reason) = if symbols.is_empty() {
        (
            "EMPTY",
            Some("실적을 조회할 보유 KR 종목이 없음".to_string()),
        )
    } else if stale {
        (
            "STALE",
            Some(format!(
                "실적 캘린더 기준일 {} — {}일 넘게 갱신되지 않음",
                kst_date.unwrap_or("미상"),
                MAX_AGE_CALENDAR_DAYS
            )),
        )
    } else if !uncovered.is_empty() {
        (
            "PARTIAL",
            Some(format!(
                "실적 캘린더가 보유 {}종목을 다루지 않음({}) — '실적 없음'이 아니라 '조회 안 됨'",
                uncovered.len(),
                uncovered.join(", ")
            )),
        )
    } else {
        ("LIVE", None)
    };
    let projected: Vec<Value> = rows
        .iter()
        .map(|row| {
            Value::Object(
                EARNINGS_FIELDS
                    .iter()
                    .map(|key| ((*key).to_string(), get(row, key)))
                    .collect(),
            )
        })
        .collect();
    (
        json!({
            "status": status,
            "blank_reason": reason,
            "rows": projected,
            "uncovered_symbols": uncovered,
            "kst_date": kst_date,
            "source": str_only(raw.get("source")),
            "freshness": fresh,
        }),
        json!(today_symbols),
    )
}

/// Half or more of the held symbols without a status is `DEGRADED` (`holding_events.py`
/// `STATUS_DEGRADED_FAILURE_RATE = 0.5`, as a ratio of integers).
const DEGRADED_NUM: usize = 1;
const DEGRADED_DEN: usize = 2;

/// The management-designation and trading-halt axes from the collected KIS status.
fn kr_status(read: &JsonRead, symbols: &[String], today: &str) -> (Value, Value) {
    let both = |value: Value| (value.clone(), value);
    let raw = match read {
        JsonRead::Missing => {
            return both(json!({
                "status": "UNAVAILABLE", "rows": null,
                "blank_reason": "보유 종목상태 수집 파일 없음 — holding_events 수집 축 첫 실행 전",
            }));
        }
        JsonRead::Broken(reason) => {
            return both(json!({
                "status": "BROKEN", "rows": null, "blank_reason": null,
                "error": py_clip(&format!("종목상태 수집 파일 손상: {reason}"), 300),
            }));
        }
        JsonRead::Loaded(value) => match value.as_object().filter(|raw| {
            raw.get("schema").and_then(Value::as_str) == Some(KR_HOLDING_STATUS_SCHEMA)
        }) {
            Some(raw) => raw,
            None => {
                return both(json!({
                    "status": "BROKEN", "rows": null, "blank_reason": null,
                    "error": format!("종목상태 수집 파일이 {KR_HOLDING_STATUS_SCHEMA} 형식이 아님"),
                }));
            }
        },
    };
    if symbols.is_empty() {
        return both(json!({
            "status": "EMPTY", "rows": [], "blank_reason": "상태를 조회할 보유 KR 종목이 없음",
            "symbol_count": 0, "failed": 0, "unobserved": 0,
        }));
    }
    let kst_date = raw.get("kst_date").and_then(Value::as_str);
    let (fresh, stale) = freshness(kst_date, today);
    let lookup = raw.get("lookup").and_then(Value::as_object);
    if lookup.and_then(|l| l.get("status")).and_then(Value::as_str) != Some("OK") {
        let reason = lookup
            .and_then(|l| l.get("blank_reason"))
            .and_then(Value::as_str)
            .unwrap_or("KIS 상태 조회 클라이언트가 없어 판독하지 않음");
        return both(json!({
            "status": "UNAVAILABLE", "rows": null,
            "blank_reason": format!("종목상태 수집 불가 — {reason}"),
            "symbol_count": symbols.len(), "failed": symbols.len(), "unobserved": 0,
            "kst_date": kst_date, "freshness": fresh,
        }));
    }
    let collected: BTreeMap<&str, &Map<String, Value>> = raw
        .get("rows")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(Value::as_object)
                .filter_map(|row| Some((row.get("symbol")?.as_str()?, row)))
                .collect()
        })
        .unwrap_or_default();
    let mut management = Vec::new();
    let mut halted = Vec::new();
    let mut failed = 0usize;
    let mut unobserved: Vec<&str> = Vec::new();
    for symbol in symbols {
        let Some(row) = collected.get(symbol.as_str()) else {
            unobserved.push(symbol);
            continue;
        };
        if row.get("status").and_then(Value::as_str) != Some("OBSERVED") {
            failed += 1;
            continue;
        }
        for reason in row
            .get("block_reasons")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            // `holding_events._status_rows`: the KIS block reason names the designation.
            if reason.contains("관리종목") {
                management.push(json!({"symbol": symbol, "reason": reason}));
            } else if reason.contains("거래정지") {
                halted.push(json!({"symbol": symbol, "reason": reason}));
            }
        }
    }
    let count = symbols.len();
    let missing = failed + unobserved.len();
    let targets_reason = raw
        .get("targets")
        .and_then(|t| t.get("blank_reason"))
        .and_then(Value::as_str);
    let unobserved_note = (!unobserved.is_empty()).then(|| {
        format!(
            "수집 대상에 없던 보유 {}종목({}){}",
            unobserved.len(),
            unobserved.join(", "),
            targets_reason.map_or(String::new(), |r| format!(" — 수집 대상 판독: {r}"))
        )
    });
    let (status, reason) = if missing == count {
        (
            "UNAVAILABLE",
            Some(format!(
                "보유 {count}종목 모두 상태 미판독(조회 실패 {failed} · 미수집 {}){}",
                unobserved.len(),
                unobserved_note
                    .as_ref()
                    .map_or(String::new(), |n| format!(" — {n}"))
            )),
        )
    } else if missing * DEGRADED_DEN >= count * DEGRADED_NUM {
        (
            "DEGRADED",
            Some(format!(
                "보유 {count}종목 중 {missing}종목 상태 미판독 — 아래 목록은 부분 판독{}",
                unobserved_note
                    .as_ref()
                    .map_or(String::new(), |n| format!(" ({n})"))
            )),
        )
    } else if stale {
        (
            "STALE",
            Some(format!(
                "종목상태 수집일 {} — {}일 넘게 갱신되지 않음",
                kst_date.unwrap_or("미상"),
                MAX_AGE_CALENDAR_DAYS
            )),
        )
    } else {
        ("LIVE", unobserved_note.clone())
    };
    let axis = |rows: Vec<Value>| {
        json!({
            "status": status,
            "blank_reason": reason,
            "rows": rows,
            "symbol_count": count,
            "failed": failed,
            "unobserved": unobserved.len(),
            "unobserved_symbols": unobserved,
            "kst_date": kst_date,
            "fetched_at_utc": str_only(raw.get("fetched_at_utc")),
            "freshness": fresh,
        })
    };
    (axis(management), axis(halted))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(symbol: &str) -> Holding {
        Holding {
            instrument_id: format!("KR:{symbol}"),
            symbol: Some(symbol.to_string()),
            name: Value::Null,
            blank_reason: None,
            position_ids: vec![format!("p-{symbol}")],
            opened_at: None,
            strategies: vec!["W01".into()],
        }
    }

    fn status_file(rows: Value) -> JsonRead {
        JsonRead::Loaded(json!({
            "schema": KR_HOLDING_STATUS_SCHEMA, "kst_date": "2026-10-05",
            "fetched_at_utc": "2026-10-04T23:00:00+00:00",
            "lookup": {"status": "OK", "blank_reason": null},
            "targets": {"status": "OK", "blank_reason": null},
            "rows": rows,
        }))
    }

    #[test]
    fn half_unobserved_is_degraded_and_a_failure_is_not_a_clean_name() {
        let book = Book::Held(vec![held("005930"), held("000660")]);
        let status = status_file(json!([
            {"symbol": "005930", "status": "OBSERVED", "block_reasons": ["관리종목(mang_issu_cls_code=Y)"]},
            {"symbol": "000660", "status": "FAILED", "error": "timeout"},
        ]));
        let earnings = JsonRead::Missing;
        let out = project(
            "KR",
            &book,
            &Sources {
                earnings: &earnings,
                status: &status,
            },
            "2026-10-05",
        );
        let management = &out["axes"]["management_designation"];
        assert_eq!(management["status"], "DEGRADED");
        assert_eq!(management["rows"][0]["symbol"], "005930");
        assert_eq!(management["failed"], 1);
        assert_eq!(out["axes"]["trading_halt"]["rows"], json!([]));
        assert_eq!(out["axes"]["earnings"]["status"], "MISSING");
        assert!(out["axes"]["earnings"]["rows"].is_null());
        assert!(out["earnings_today"].is_null());
    }

    #[test]
    fn a_held_symbol_the_calendar_skipped_is_uncovered_not_eventless() {
        let book = Book::Held(vec![held("005930"), held("000660")]);
        let earnings = JsonRead::Loaded(json!({
            "kst_date": "2026-10-05", "source": "test",
            "rows": [{"symbol": "005930", "date": "2026-10-05", "basis": "statutory"}],
        }));
        let status = JsonRead::Missing;
        let out = project(
            "KR",
            &book,
            &Sources {
                earnings: &earnings,
                status: &status,
            },
            "2026-10-05",
        );
        let axis = &out["axes"]["earnings"];
        assert_eq!(axis["status"], "PARTIAL");
        assert_eq!(axis["uncovered_symbols"], json!(["000660"]));
        // A statutory deadline is not an announcement date.
        assert_eq!(out["earnings_today"], json!([]));
    }

    #[test]
    fn an_old_source_is_stale_and_an_undated_one_too() {
        assert_eq!(freshness(Some("2026-10-01"), "2026-10-05").1, true);
        assert_eq!(freshness(Some("2026-10-02"), "2026-10-05").1, false);
        assert_eq!(freshness(None, "2026-10-05").1, true);
    }
}
