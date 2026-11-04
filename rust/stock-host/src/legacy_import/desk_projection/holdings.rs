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
//! | `earnings` | `kr_earnings_calendar.json` v2 by symbol (`desk_collect::kr_earnings`: filing pattern L3 / statutory L4) — the held symbols picked, each uncovered one with its cause | `ABSENT` |
//! | `management_designation`, `trading_halt` | `kr_holding_status.v1.json` (KIS `inquire-price` status per held symbol) | `UNSUPPORTED` |
//! | `ex_dividend` | canonical lake `corporate_actions` `DIVIDEND` rows (depository schedule `kis_ksd` · DART 현금ㆍ현물배당결정), as known now ([`DividendSource`], `stock_data::adjust::dividends`) — ex-date placed on the exchange calendar | the same ledger (Massive · Tiingo · KIS overseas rights) |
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
//! * `ex_dividend` lists the held symbols' cash dividends whose ex-date falls from
//!   [`EX_DIVIDEND_LOOKBACK_DAYS`] calendar days before today to [`EX_DIVIDEND_AHEAD_DAYS`] after
//!   (a gap a holder just saw, and the ones coming), each with its sources' agreement — a
//!   conflicted amount is shown as conflicted, never picked. The ledger is known to be short while
//!   a market's sources are not all collected (`PARTIAL` with the reason); a held symbol with no
//!   row has no known dividend in the ledger, which the axis says, not "no dividend".
//!
//! When the runner's holdings could not be read (not serving, no account, unreadable store) the
//! holdings are `null` and every holdings-dependent axis is `NOT_READY` with that reason — never
//! "nothing held". Pure: the caller reads the files and the book.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};
use stock_data::adjust::{Agreement, DividendEvent, ExDateBasis};
use stock_domain::canonical::date32_to_iso;

use super::super::py::py_clip;
use super::files::JsonRead;
use super::pyv::{get, str_only};

/// The collector's KIS status file under `data/state`.
pub const KR_HOLDING_STATUS_FILENAME: &str = "kr_holding_status.v1.json";
/// Its `schema`.
pub const KR_HOLDING_STATUS_SCHEMA: &str = "kr_holding_status.v1";
/// The KR earnings calendar cache under `data/state`.
pub const KR_EARNINGS_FILENAME: &str = crate::desk_collect::kr_earnings::KR_EARNINGS_CALENDAR_FILE;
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

/// `ex_dividend` shows ex-dates from this many calendar days before today…
pub const EX_DIVIDEND_LOOKBACK_DAYS: i64 = 7;
/// …to this many after.
pub const EX_DIVIDEND_AHEAD_DAYS: i64 = 30;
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

/// The dividend ledger as the caller read it for the held symbols.
#[derive(Clone, Debug, PartialEq)]
pub enum DividendSource {
    /// The ledger was read.
    Read {
        /// Held venue symbol → (canonical id, its dividend events as known now). A symbol the
        /// ledger names no row for is not in the map.
        by_symbol: BTreeMap<String, (String, Vec<DividendEvent>)>,
        /// Why the ledger is known to be short for this market (a source not collected yet).
        coverage_gap: Option<String>,
        /// Why KR ex-dates cannot be placed (no exchange calendar).
        calendar_gap: Option<String>,
    },
    /// The ledger could not be read.
    Broken(String),
}

/// The event sources (the caller reads the files and the ledger).
pub struct Sources<'a> {
    /// `kr_earnings_calendar.json`.
    pub earnings: &'a JsonRead,
    /// OVERHAUL-1103 O-17: the market's `earnings_events/<M>.json` (`earnings_events.v1`) — the US
    /// holdings' earnings axis, and a KR holding's announced IR day over its periodic estimate.
    pub events: &'a JsonRead,
    /// `kr_holding_status.v1.json`.
    pub status: &'a JsonRead,
    /// The corporate-action ledger's cash dividends.
    pub dividends: &'a DividendSource,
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
                    ("accumulate_review", _) => absent(ACCUMULATE_ABSENT),
                    _ => not_ready(reason),
                };
                axes.insert(axis.to_string(), value);
            }
            // SB-52: every cell hanging on the book says the book's reason.
            return json!({
                "trading_date": today,
                "holdings": null,
                "holdings_status": code,
                "holdings_blank_reason": reason,
                "symbols": null,
                "symbols_blank_reason": reason,
                "unattributed": null,
                "unattributed_blank_reason": reason,
                "axes": axes,
                "earnings_today": null,
                "earnings_today_blank_reason": reason,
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
        let (mut earnings, today_list) = kr_earnings(sources.earnings, &symbols, today);
        // OVERHAUL-1103 O-17: a holding's announced IR day stands for its periodic estimate.
        announced_kr(&mut earnings, sources.events, today);
        earnings_today = today_list;
        let (management, halt) = kr_status(sources.status, &symbols, today);
        axes.insert("management_designation".into(), management);
        axes.insert("trading_halt".into(), halt);
        axes.insert("earnings".into(), earnings);
    } else {
        for axis in ["management_designation", "trading_halt"] {
            axes.insert(
                axis.into(),
                json!({"status": "UNSUPPORTED", "blank_reason": US_STATUS_UNSUPPORTED, "rows": []}),
            );
        }
        // OVERHAUL-1103 O-17: the US holdings' next announced earnings (`earnings_events.v1`).
        let (earnings, today_list) = events_axis(sources.events, &symbols, today);
        earnings_today = today_list;
        axes.insert("earnings".into(), earnings);
    }
    axes.insert(
        "ex_dividend".into(),
        ex_dividend(sources.dividends, &symbols, today),
    );
    axes.insert("accumulate_review".into(), absent(ACCUMULATE_ABSENT));
    // SB-52: `earnings_today` is blank while the market's calendar cannot be read (the earnings
    // axis says why; OVERHAUL-1103 O-17: the US reads earnings_events.v1).
    let earnings_today_blank = earnings_today.is_null().then(|| {
        if market == "KR" || market == "US" {
            let axis = axes.get("earnings");
            let why = axis
                .and_then(|axis| axis.get("blank_reason"))
                .and_then(Value::as_str)
                .or_else(|| {
                    axis.and_then(|axis| axis.get("error"))
                        .and_then(Value::as_str)
                })
                .unwrap_or("실적 캘린더 캐시를 읽지 못함");
            crate::surface_http::blank::unjudgeable(
                format!("오늘 실적 목록을 정하지 못함 — {why}"),
                if market == "KR" {
                    "kr_earnings 캐시"
                } else {
                    "earnings_events 파일"
                },
                "읽지 못함",
            )
        } else {
            crate::surface_http::blank::not_applicable(format!(
                "{US_EARNINGS_ABSENT} — 오늘 실적 목록 없음"
            ))
        }
    });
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
        "earnings_today_blank_reason": earnings_today_blank,
    })
}

/// A held lot's event within this many calendar days is flagged ahead (about
/// `stock_strategy::playbook::earnings::HELD_LOOKAHEAD_SESSIONS` = 5 sessions).
const HELD_LOOKAHEAD_DAYS: i64 = 7;

/// The earnings events file read as `earnings_events.v1`, or the axis saying why not.
fn events_file(read: &JsonRead) -> Result<stock_strategy::playbook::earnings::EarningsFile, Value> {
    match read {
        JsonRead::Missing => Err(json!({"status": "MISSING", "rows": null,
            "blank_reason": "실적 일정 파일 없음 — desk-collect 의 earnings_events 첫 실행 전 (실적이 없다는 뜻이 아님)"})),
        JsonRead::Broken(reason) => Err(json!({"status": "BROKEN", "rows": null,
            "blank_reason": format!("실적 일정 파일을 읽지 못함 — {reason}")})),
        JsonRead::Loaded(value) => serde_json::from_value(value.clone()).map_err(|error| {
            json!({"status": "BROKEN", "rows": null,
                   "blank_reason": format!("실적 일정 파일이 earnings_events.v1 이 아님 — {error}")})
        }),
    }
}

/// One held symbol's next announced event as an axis row (date, hour, source, consensus, the
/// calendar days ahead and whether it is within [`HELD_LOOKAHEAD_DAYS`]; OVERHAUL-1103 O-17b: the
/// past reactions' risk and the rule's expectation of `row` in `market` beside it — the AI
/// bundle's values, a fact, never a sell rule).
fn event_row(
    symbol: &str,
    event: &stock_strategy::playbook::earnings::EarningsEvent,
    today: &str,
    of: Option<(
        &stock_strategy::playbook::earnings::InstrumentEarnings,
        &str,
    )>,
) -> Value {
    let days = chrono::NaiveDate::parse_from_str(today, "%Y-%m-%d")
        .ok()
        .map(|today| (event.date - today).num_days());
    // The desk's row shape (`ui/desk` `parseEarningsRow`: symbol · date · basis · estimated ·
    // n_samples · deadline); `basis` in words, as the desk shows an unknown basis verbatim.
    let basis = format!("{} · {}", event.source.ko(), event.hour.ko());
    let mut out = json!({
        "symbol": symbol,
        "date": event.date.to_string(),
        "basis": basis,
        "n_samples": null,
        "deadline": null,
        "hour": event.hour.code(),
        "hour_ko": event.hour.ko(),
        "source": event.source.code(),
        "estimated": event.estimated,
        "fiscal": event.fiscal,
        "eps_estimate": event.eps_estimate,
        "revenue_estimate": event.revenue_estimate,
        "days_ahead": days,
        "ahead_flag": days.is_some_and(|days| (0..=HELD_LOOKAHEAD_DAYS).contains(&days)),
        "note": stock_strategy::playbook::earnings::LOT_EARNINGS_AHEAD,
    });
    if let Some((row, market)) = of {
        out["reaction_risk"] = risk_json(row, market);
        out["rule_expectation"] = rule_json(row, market);
    }
    out
}

/// OVERHAUL-1103 O-17b: `symbol`'s industry this season as the holdings axis states it (words,
/// or why none) — a fact, no sell rule reads it.
fn season_json(file: &stock_strategy::playbook::earnings::EarningsFile, symbol: &str) -> Value {
    match stock_strategy::playbook::earnings::sector_season(file, symbol) {
        Ok(read) => {
            let mut out = json!({"words": read.words(), "reported": read.reported,
                                 "mean_gap_atr": read.mean_gap_atr});
            crate::surface_http::blank::reason_nulls(&mut out, |_| {
                crate::surface_http::blank::not_applicable("같은 업종 이번 시즌 발표한 다른 종목 없음")
            });
            out
        }
        Err(why) => json!({"words": null, "blank_reason": why}),
    }
}

/// OVERHAUL-1103 O-17b: the past reactions' risk of `row` in `market` as the holdings axis states
/// it — every null with its reason.
fn risk_json(row: &stock_strategy::playbook::earnings::InstrumentEarnings, market: &str) -> Value {
    match row.reaction_risk(market) {
        Some(risk) => {
            let mut out = json!({"gap_downs": risk.gap_downs, "measured": risk.measured,
                                 "p_big_gap_down_pct": risk.p_big_gap_down_pct,
                                 "words": risk.words()});
            crate::surface_http::blank::reason_nulls(&mut out, |_| {
                crate::surface_http::blank::not_applicable(
                    "측정상 확률은 미장 · 지난 반응 4번 측정일 때만 (국장 표본 작음)",
                )
            });
            out
        }
        None => json!({"words": null, "blank_reason": row.reactions_blank.clone()
            .unwrap_or_else(|| "측정된 지난 실적 반응 없음".to_owned())}),
    }
}

/// OVERHAUL-1103 O-17b: the rule's expectation of `row` in `market` as the holdings axis states it.
fn rule_json(row: &stock_strategy::playbook::earnings::InstrumentEarnings, market: &str) -> Value {
    let rule = stock_strategy::playbook::earnings::rule_expectation(row, market);
    let mut out = json!({"weak": rule.weak, "verdict": rule.verdict_ko(), "reasons": rule.reasons});
    crate::surface_http::blank::reason_nulls(&mut out, |_| {
        crate::surface_http::blank::not_applicable(crate::surface_http::analysis::earnings::RULE_NO_INPUT)
    });
    out
}

/// The next announced (not estimated) event of `symbol` on or after `today`.
fn next_announced<'f>(
    file: &'f stock_strategy::playbook::earnings::EarningsFile,
    symbol: &str,
    today: &str,
) -> Option<&'f stock_strategy::playbook::earnings::EarningsEvent> {
    let today = chrono::NaiveDate::parse_from_str(today, "%Y-%m-%d").ok()?;
    file.instruments
        .get(symbol)?
        .events
        .iter()
        .filter(|event| event.reacts())
        .find(|event| event.date >= today)
}

/// OVERHAUL-1103 O-17: the US holdings' earnings axis from `earnings_events.v1` and
/// `earnings_today` (the holdings reporting today; `null` while the file cannot be read). A holding
/// the file does not cover is uncovered with why, never "no earnings".
fn events_axis(read: &JsonRead, symbols: &[String], today: &str) -> (Value, Value) {
    let file = match events_file(read) {
        Ok(file) => file,
        Err(axis) => return (axis, Value::Null),
    };
    let mut rows = Vec::new();
    let mut uncovered = Map::new();
    let mut uncovered_symbols: Vec<String> = Vec::new();
    let mut today_list = Vec::new();
    for symbol in symbols {
        match next_announced(&file, symbol, today) {
            Some(event) => {
                if event.date.to_string() == today {
                    today_list.push(symbol.clone());
                }
                let mut row = event_row(
                    symbol,
                    event,
                    today,
                    file.instruments
                        .get(symbol)
                        .map(|row| (row, file.market.as_str())),
                );
                row["sector_season"] = season_json(&file, symbol);
                rows.push(row);
            }
            None => {
                let why = if file.instruments.contains_key(symbol) {
                    "발표일 확정 일정 없음 (일정 출처 읽기에 다음 발표가 없음)".to_owned()
                } else {
                    file.source_problem().map_or_else(
                        || "일정 출처가 이 종목을 읽지 않음".to_owned(),
                        |problem| format!("일정 출처를 읽지 못함 — {problem}"),
                    )
                };
                uncovered.insert(symbol.clone(), json!(why));
                uncovered_symbols.push(symbol.clone());
            }
        }
    }
    rows.sort_by(|a, b| a["date"].as_str().cmp(&b["date"].as_str()));
    let status = if symbols.is_empty() {
        "EMPTY"
    } else if file.source_problem().is_some() || !uncovered.is_empty() {
        "PARTIAL"
    } else {
        "LIVE"
    };
    (
        json!({"status": status, "rows": rows, "uncovered_symbols": uncovered_symbols,
               "uncovered_words": uncovered,
               "blank_reason": file.source_problem(),
               "source": stock_strategy::playbook::earnings::SCHEMA}),
        json!(today_list),
    )
}

/// OVERHAUL-1103 O-17: a KR holding's row of the periodic axis takes its announced IR day
/// (`earnings_events.v1` `DART_IR`) when one is known from today on — the reaction day's proxy
/// over the filing estimate. Nothing changes while the file does not read.
fn announced_kr(axis: &mut Value, events: &JsonRead, today: &str) {
    let Ok(file) = events_file(events) else {
        return;
    };
    let Some(rows) = axis.get_mut("rows").and_then(Value::as_array_mut) else {
        return;
    };
    for row in rows.iter_mut() {
        let Some(symbol) = row.get("symbol").and_then(Value::as_str).map(str::to_owned) else {
            continue;
        };
        if let Some(event) = next_announced(&file, &symbol, today) {
            let announced = event_row(
                &symbol,
                event,
                today,
                file.instruments
                    .get(&symbol)
                    .map(|row| (row, file.market.as_str())),
            );
            if let (Some(row), Some(announced)) = (row.as_object_mut(), announced.as_object()) {
                // The periodic row's own sample count and deadline stay.
                for (key, value) in announced
                    .iter()
                    .filter(|(key, _)| !matches!(key.as_str(), "n_samples" | "deadline"))
                {
                    row.insert(key.clone(), value.clone());
                }
                row.insert("sector_season".into(), season_json(&file, &symbol));
            }
        } else if let Some(held) = file.instruments.get(&symbol) {
            // OVERHAUL-1103 O-17b: no reacting event from today on — the past reactions' risk
            // and the rule's expectation still ride on the periodic row.
            if let Some(row) = row.as_object_mut() {
                row.insert("reaction_risk".into(), risk_json(held, &file.market));
                row.insert("rule_expectation".into(), rule_json(held, &file.market));
                row.insert("sector_season".into(), season_json(&file, &symbol));
            }
        }
    }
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
                       "blank_reason": "실적 캘린더 캐시 없음 — desk-collect 의 kr_earnings 첫 실행 전"}),
                Value::Null,
            );
        }
        JsonRead::Broken(reason) => {
            return (
                json!({"status": "BROKEN", "rows": null, "blank_reason": null,
                       "rows_blank_reason": crate::surface_http::blank::error(
                           "실적 캘린더 캐시를 읽지 못함", "kr_earnings 캐시", reason, None),
                       "error": py_clip(&format!("kr_earnings 캐시 손상: {reason}"), 300)}),
                Value::Null,
            );
        }
        JsonRead::Loaded(value) => match value.as_object() {
            Some(raw) => raw,
            None => {
                return (
                    json!({"status": "BROKEN", "rows": null, "blank_reason": null,
                           "rows_blank_reason": crate::surface_http::blank::error(
                               "실적 캘린더 캐시를 읽지 못함", "kr_earnings 캐시",
                               "JSON 객체가 아님", None),
                           "error": "kr_earnings 캐시가 JSON 객체가 아님"}),
                    Value::Null,
                );
            }
        },
    };
    // `kr_earnings_calendar.v2`: every KR instrument by symbol (`desk_collect::kr_earnings`) — this
    // view picks the holdings. A file of the earlier shape (a candidate list's rows) is not read.
    if raw.get("schema").and_then(Value::as_str)
        != Some(crate::desk_collect::kr_earnings::KR_EARNINGS_CALENDAR_SCHEMA)
    {
        return (
            json!({"status": "STALE", "rows": null,
                   "blank_reason": "실적 캘린더가 이전 판(후보 목록의 행) — 다음 수집이 종목별 판으로 다시 씀"}),
            Value::Null,
        );
    }
    let by_symbol = raw.get("by_symbol").and_then(Value::as_object);
    let unavailable = raw.get("unavailable").and_then(Value::as_object);
    let mut rows: Vec<&Map<String, Value>> = symbols
        .iter()
        .filter_map(|symbol| by_symbol?.get(symbol)?.as_object())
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
        .filter(|s| by_symbol.is_none_or(|rows| !rows.contains_key(*s)))
        .collect();
    // Why each: the axis' cause, else the instrument has no filed periods in the lake at all (no
    // periodic report received either).
    let uncovered_causes: Map<String, Value> = uncovered
        .iter()
        .map(|symbol| {
            let cause = unavailable
                .and_then(|causes| causes.get(*symbol))
                .cloned()
                .unwrap_or_else(|| {
                    json!({"owner": crate::desk_collect::kr_earnings::CAUSE_OWNER,
                           "code": crate::desk_collect::kr_earnings::NO_PERIODIC_FILING,
                           "args": {}})
                });
            ((*symbol).to_string(), cause)
        })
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
                kst_date.unwrap_or("(기록에 kst_date 없음)"),
                MAX_AGE_CALENDAR_DAYS
            )),
        )
    } else if !uncovered.is_empty() {
        (
            "PARTIAL",
            Some(format!(
                "보유 {}종목의 다음 정기보고서 제출일이 없음({})",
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
            "uncovered_causes": uncovered_causes,
            "kst_date": kst_date,
            "source": str_only(raw.get("source")),
            "freshness": fresh,
        }),
        json!(today_symbols),
    )
}

/// `raw × 10^-scale` as a plain decimal.
fn decimal(raw: i64, scale: u8) -> String {
    let digits = raw.unsigned_abs().to_string();
    let scale = usize::from(scale);
    let sign = if raw < 0 { "-" } else { "" };
    if scale == 0 {
        return format!("{sign}{digits}");
    }
    let padded = format!("{digits:0>width$}", width = scale + 1);
    let (int, frac) = padded.split_at(padded.len() - scale);
    format!("{sign}{int}.{frac}")
}

fn iso(day: Option<i32>) -> Value {
    day.and_then(|d| date32_to_iso(d).ok())
        .map_or(Value::Null, Value::from)
}

/// The `ex_dividend` axis: the held symbols' dividends with an ex-date (or, unplaced, a record
/// date) in the window around `today`.
fn ex_dividend(source: &DividendSource, symbols: &[String], today: &str) -> Value {
    let (by_symbol, coverage_gap, calendar_gap) = match source {
        DividendSource::Broken(reason) => {
            return json!({"status": "BROKEN", "rows": null, "blank_reason": null,
                          "rows_blank_reason": crate::surface_http::blank::error(
                              "기업행위 원장을 읽지 못함", "기업행위 원장(배당)", reason, None),
                          "error": py_clip(&format!("기업행위 원장 판독 실패: {reason}"), 300)});
        }
        DividendSource::Read {
            by_symbol,
            coverage_gap,
            calendar_gap,
        } => (by_symbol, coverage_gap, calendar_gap),
    };
    let Ok(day) = chrono::NaiveDate::parse_from_str(today, "%Y-%m-%d") else {
        return json!({"status": "BROKEN", "rows": null, "blank_reason": null,
                      "rows_blank_reason": crate::surface_http::blank::unjudgeable(
                          format!("오늘 날짜 {today:?} 를 날짜로 읽지 못해 배당락 창을 정하지 못함"),
                          "시장 현지 날짜", "형식 오류"),
                      "error": format!("오늘 날짜 판독 실패: {today:?}")});
    };
    let from = day - chrono::Duration::days(EX_DIVIDEND_LOOKBACK_DAYS);
    let to = day + chrono::Duration::days(EX_DIVIDEND_AHEAD_DAYS);
    let window = json!({
        "basis": "calendar_days",
        "from": from.format("%Y-%m-%d").to_string(),
        "to": to.format("%Y-%m-%d").to_string(),
    });
    let in_window = |d: Option<i32>| {
        d.and_then(stock_data::adjust::dividends::date_of)
            .is_some_and(|d| from <= d && d <= to)
    };
    let mut rows: Vec<(i32, String, Value)> = Vec::new();
    let mut ex_today: Vec<String> = Vec::new();
    for symbol in symbols {
        let Some((instrument, events)) = by_symbol.get(symbol) else {
            continue;
        };
        for event in events {
            let placed = event.ex_date.or(event.record_date);
            if !in_window(placed) {
                continue;
            }
            if event
                .ex_date
                .and_then(stock_data::adjust::dividends::date_of)
                == Some(day)
                && !ex_today.contains(symbol)
            {
                ex_today.push(symbol.clone());
            }
            let (agreement, conflicts) = match &event.agreement {
                Agreement::SingleSource => ("SINGLE_SOURCE", Vec::new()),
                Agreement::Agreed => ("AGREED", Vec::new()),
                Agreement::Conflicted { fields } => ("CONFLICTED", fields.clone()),
            };
            rows.push((
                placed.unwrap_or(i32::MAX),
                symbol.clone(),
                json!({
                    "symbol": symbol,
                    "instrument_id": instrument,
                    "ex_date": iso(event.ex_date),
                    "ex_date_basis": event.ex_date_basis.map(|basis| match basis {
                        ExDateBasis::Stated => "STATED",
                        ExDateBasis::RecordDateSettlement => "RECORD_DATE_SETTLEMENT",
                    }),
                    "record_date": iso(event.record_date),
                    "cash_per_share": event.cash.as_ref().map(|c| decimal(c.raw, c.scale)),
                    "currency": event.cash.as_ref().map(|c| c.currency.clone()),
                    "agreement": agreement,
                    "conflict_fields": conflicts,
                    "sources": event.sources,
                    "blank_reason": event.blank_reason,
                }),
            ));
        }
    }
    rows.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    let rows: Vec<Value> = rows.into_iter().map(|(_, _, row)| row).collect();
    let without_rows: Vec<&str> = symbols
        .iter()
        .map(String::as_str)
        .filter(|s| !by_symbol.contains_key(*s))
        .collect();
    let gaps: Vec<&str> = [coverage_gap, calendar_gap]
        .into_iter()
        .flatten()
        .map(String::as_str)
        .collect();
    let (status, reason) = if symbols.is_empty() {
        (
            "EMPTY",
            Some("배당락을 조회할 보유 종목이 없음".to_string()),
        )
    } else if !gaps.is_empty() {
        ("PARTIAL", Some(gaps.join(" · ")))
    } else if rows.is_empty() {
        (
            "LIVE",
            Some(format!(
                "보유 종목의 배당락이 {} ~ {} 안에 원장에 없음 — 원장 기준(수집된 배당 일정·공시)",
                from.format("%Y-%m-%d"),
                to.format("%Y-%m-%d")
            )),
        )
    } else {
        ("LIVE", None)
    };
    json!({
        "status": status,
        "blank_reason": reason,
        "rows": rows,
        "ex_today": ex_today,
        "symbols_without_ledger_rows": without_rows,
        "window": window,
        "rule": stock_data::adjust::DIVIDEND_RULE,
        "source": "lake corporate_actions DIVIDEND",
    })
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
                "rows_blank_reason": crate::surface_http::blank::error(
                    "종목상태 수집 파일을 읽지 못함", KR_HOLDING_STATUS_FILENAME, reason, None),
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
                    "rows_blank_reason": crate::surface_http::blank::error(
                        "종목상태 수집 파일 형식이 다름",
                        KR_HOLDING_STATUS_FILENAME,
                        &format!("{KR_HOLDING_STATUS_SCHEMA} 형식이 아님"),
                        None,
                    ),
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
                kst_date.unwrap_or("(기록에 kst_date 없음)"),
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

    fn no_dividends() -> DividendSource {
        DividendSource::Read {
            by_symbol: BTreeMap::new(),
            coverage_gap: None,
            calendar_gap: None,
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
                events: &JsonRead::Missing,
                status: &status,
                dividends: &no_dividends(),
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
            "schema": crate::desk_collect::kr_earnings::KR_EARNINGS_CALENDAR_SCHEMA,
            "kst_date": "2026-10-05", "source": "test",
            "by_symbol": {"005930": {"symbol": "005930", "date": "2026-10-05", "basis": "statutory"}},
            "unavailable": {},
        }));
        let status = JsonRead::Missing;
        let out = project(
            "KR",
            &book,
            &Sources {
                earnings: &earnings,
                events: &JsonRead::Missing,
                status: &status,
                dividends: &no_dividends(),
            },
            "2026-10-05",
        );
        let axis = &out["axes"]["earnings"];
        assert_eq!(axis["status"], "PARTIAL");
        assert_eq!(axis["uncovered_symbols"], json!(["000660"]));
        // Neither a row nor a cause from the axis: the instrument has no filed periods at all.
        assert_eq!(
            axis["uncovered_causes"]["000660"]["code"],
            crate::desk_collect::kr_earnings::NO_PERIODIC_FILING
        );
        // A statutory deadline is not an announcement date.
        assert_eq!(out["earnings_today"], json!([]));
    }

    #[test]
    fn ex_dividend_lists_the_window_and_shows_a_conflict_unpicked() {
        use stock_data::adjust::Cash;
        let d = |iso: &str| stock_domain::canonical::date32_from_iso(iso).unwrap();
        let event =
            |ex: Option<&str>, record: &str, cash: Option<(i64, u8)>, agreement| DividendEvent {
                instrument_id: "KR-000000001".into(),
                ex_date: ex.map(d),
                ex_date_basis: ex.map(|_| ExDateBasis::RecordDateSettlement),
                record_date: Some(d(record)),
                cash: cash.map(|(raw, scale)| Cash {
                    raw,
                    scale,
                    currency: "KRW".into(),
                }),
                agreement,
                sources: vec!["kis_ksd".into()],
                rows: vec![],
                blank_reason: None,
            };
        let mut by_symbol = BTreeMap::new();
        by_symbol.insert(
            "005930".to_string(),
            (
                "KR-000000001".to_string(),
                vec![
                    event(
                        Some("2026-06-29"),
                        "2026-06-30",
                        Some((361, 0)),
                        Agreement::Agreed,
                    ),
                    event(
                        Some("2026-09-29"),
                        "2026-09-30",
                        Some((3615, 1)),
                        Agreement::SingleSource,
                    ),
                    event(
                        Some("2026-10-05"),
                        "2026-10-06",
                        None,
                        Agreement::Conflicted {
                            fields: vec!["cash".into()],
                        },
                    ),
                    event(None, "2026-11-30", None, Agreement::SingleSource),
                    event(
                        Some("2026-12-29"),
                        "2026-12-31",
                        Some((1444, 0)),
                        Agreement::Agreed,
                    ),
                ],
            ),
        );
        let dividends = DividendSource::Read {
            by_symbol,
            coverage_gap: Some("DART 배당결정 수집 전".into()),
            calendar_gap: None,
        };
        let earnings = JsonRead::Missing;
        let status = JsonRead::Missing;
        let out = project(
            "KR",
            &Book::Held(vec![held("005930"), held("000660")]),
            &Sources {
                earnings: &earnings,
                events: &JsonRead::Missing,
                status: &status,
                dividends: &dividends,
            },
            "2026-10-05",
        );
        let axis = &out["axes"]["ex_dividend"];
        assert_eq!(axis["status"], "PARTIAL");
        assert_eq!(axis["blank_reason"], "DART 배당결정 수집 전");
        assert_eq!(axis["window"]["from"], "2026-09-28");
        assert_eq!(axis["window"]["to"], "2026-11-04");
        let rows = axis["rows"].as_array().unwrap();
        let ex: Vec<&Value> = rows.iter().map(|r| &r["ex_date"]).collect();
        assert_eq!(ex, [&json!("2026-09-29"), &json!("2026-10-05")]);
        assert_eq!(rows[0]["cash_per_share"], "361.5");
        assert_eq!(rows[1]["agreement"], "CONFLICTED");
        assert_eq!(rows[1]["conflict_fields"], json!(["cash"]));
        assert!(rows[1]["cash_per_share"].is_null());
        assert_eq!(axis["ex_today"], json!(["005930"]));
        assert_eq!(axis["symbols_without_ledger_rows"], json!(["000660"]));
        assert_eq!(decimal(5, 2), "0.05");
        assert_eq!(decimal(26, 0), "26");
    }

    #[test]
    fn an_unread_book_is_not_ready_on_every_holdings_axis() {
        let earnings = JsonRead::Missing;
        let status = JsonRead::Missing;
        let out = project(
            "US",
            &Book::Unread("RUNTIME_NOT_SERVING", "멈춤".into()),
            &Sources {
                earnings: &earnings,
                events: &JsonRead::Missing,
                status: &status,
                dividends: &no_dividends(),
            },
            "2026-10-05",
        );
        assert_eq!(out["axes"]["ex_dividend"]["status"], "NOT_READY");
    }

    /// OVERHAUL-1103 O-17: a US holding's next announced earnings (SHOP 11-03 before the open,
    /// held on 11-02) is a row of its earnings axis in the desk's row shape, flagged ahead, and on
    /// its day in `earnings_today`; a holding the file does not cover is uncovered, not eventless.
    #[test]
    fn a_us_holding_shows_its_next_announced_earnings() {
        use stock_strategy::playbook::earnings::{
            EarningsEvent, EarningsFile, EarningsHour, EarningsSource, InstrumentEarnings, SCHEMA,
        };
        let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 3).expect("a day");
        let mut instruments = BTreeMap::new();
        instruments.insert(
            "SHOP".to_owned(),
            InstrumentEarnings {
                symbol: "SHOP".to_owned(),
                read_day: day,
                read_at_ns: 1,
                events: vec![EarningsEvent {
                    date: day,
                    hour: EarningsHour::Bmo,
                    source: EarningsSource::FinnhubCalendar,
                    estimated: false,
                    reaction_proxy: false,
                    window_from: None,
                    window_to: None,
                    fiscal: Some("2026Q3".to_owned()),
                    eps_estimate: Some(0.4684),
                    revenue_estimate: Some(3.82e9),
                    detail: None,
                }],
                revisions: vec![],
                reported: vec![],
                reported_at_ns: None,
                reactions: vec![],
                reactions_blank: None,
                change_20d: None,
            },
        );
        let file = EarningsFile {
            schema: SCHEMA.to_owned(),
            market: "US".to_owned(),
            produced_at_ns: 1,
            stale_after_days: 10,
            sources: vec![],
            instruments,
            reaction_sources: vec![],
            sector_seasons: stock_strategy::playbook::earnings::SectorSeasons::default(),
            inputs: BTreeMap::new(),
        };
        let events = JsonRead::Loaded(serde_json::to_value(&file).expect("json"));
        let earnings = JsonRead::Missing;
        let status = JsonRead::Missing;
        let book = Book::Held(vec![held("SHOP"), held("AIG")]);
        let project_on = |today: &str| {
            project(
                "US",
                &book,
                &Sources {
                    earnings: &earnings,
                    events: &events,
                    status: &status,
                    dividends: &no_dividends(),
                },
                today,
            )
        };
        let before = project_on("2026-11-02");
        let axis = &before["axes"]["earnings"];
        assert_eq!(axis["status"], "PARTIAL", "{axis}");
        let row = &axis["rows"][0];
        assert_eq!(row["symbol"], "SHOP");
        assert_eq!(row["date"], "2026-11-03");
        assert_eq!(row["hour"], "BMO");
        assert_eq!(row["basis"], "발표 확정 · 장전");
        assert_eq!(row["estimated"], false);
        assert_eq!(row["n_samples"], Value::Null);
        assert_eq!(row["deadline"], Value::Null);
        assert_eq!(row["days_ahead"], 1);
        assert_eq!(row["ahead_flag"], true);
        // OVERHAUL-1103 O-17b: the past reactions' risk and the rule's expectation beside it.
        assert_eq!(
            row["reaction_risk"]["blank_reason"], "측정된 지난 실적 반응 없음",
            "{row}"
        );
        assert!(row["rule_expectation"]["verdict"].is_string(), "{row}");
        assert!(
            row["sector_season"]["blank_reason"]
                .as_str()
                .is_some_and(|why| why.starts_with("SECTOR_SEASON_NOT_BUILT")),
            "{row}"
        );
        assert_eq!(axis["uncovered_symbols"], json!(["AIG"]));
        assert_eq!(before["earnings_today"], json!([]));
        let on_the_day = project_on("2026-11-03");
        assert_eq!(on_the_day["earnings_today"], json!(["SHOP"]));
    }

    #[test]
    fn an_old_source_is_stale_and_an_undated_one_too() {
        assert!(freshness(Some("2026-10-01"), "2026-10-05").1);
        assert!(!freshness(Some("2026-10-02"), "2026-10-05").1);
        assert!(freshness(None, "2026-10-05").1);
    }
}
