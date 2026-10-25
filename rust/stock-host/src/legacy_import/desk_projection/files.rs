//! The sections projected from one durable JSON cache each (`readers.py` of the Python desk job,
//! the legacy export's own readers): KR market news, watchlist news, KR earnings, the KR macro
//! calendar, the open-gap forecast and the daily US market brief (merged with the live US axes),
//! plus the market-context fallback the briefing anchor and the board flows read.
//!
//! Where the Python reader raised out of the whole job on a damaged file (`read_json_or_none`
//! raises on bad JSON), the section here is `BROKEN` with the reason — one damaged cache never
//! blanks the other sections.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::super::py::{normalized_date, py_clip, py_round, py_str, truthy};
use super::super::{FileMeta, is_contention, read_whole};
use super::pyv::{
    finite, float_value, from_timestamp, get, is_int, isoformat_utc, str_only, str_or_empty,
    text_or_none, zulu_seconds,
};

/// One read of a small JSON file.
#[derive(Debug, Clone, PartialEq)]
pub enum JsonRead {
    /// The file does not exist.
    Missing,
    /// Parsed.
    Loaded(Value),
    /// Present but not readable or not JSON; the reason.
    Broken(String),
}

impl JsonRead {
    /// The parsed value.
    pub fn value(&self) -> Option<&Value> {
        match self {
            JsonRead::Loaded(value) => Some(value),
            JsonRead::Missing | JsonRead::Broken(_) => None,
        }
    }

    /// The parsed value when it is an object (`isinstance(raw, dict)`).
    pub fn object(&self) -> Option<&Map<String, Value>> {
        self.value().and_then(Value::as_object)
    }
}

/// Parsed small files by path, re-read only when their length/mtime change.
#[derive(Debug, Default)]
pub struct FileCache(HashMap<PathBuf, (Option<FileMeta>, Arc<JsonRead>)>);

impl FileCache {
    /// The file at `path`, read whole and closed before it is parsed (`read_whole`). A
    /// Windows sharing violation keeps the previous read.
    pub fn read(&mut self, path: &Path) -> (Option<FileMeta>, Arc<JsonRead>) {
        let meta = match std::fs::metadata(path) {
            Ok(metadata) if metadata.is_dir() => {
                let read = Arc::new(JsonRead::Broken(format!("{} is a directory", name(path))));
                return (None, read);
            }
            Ok(metadata) => Some(FileMeta::of(&metadata)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.0.remove(path);
                return (None, Arc::new(JsonRead::Missing));
            }
            Err(error) if is_contention(&error) => {
                if let Some((meta, read)) = self.0.get(path) {
                    return (*meta, Arc::clone(read));
                }
                return (
                    None,
                    Arc::new(JsonRead::Broken(format!("{}: {error}", name(path)))),
                );
            }
            Err(error) => {
                return (
                    None,
                    Arc::new(JsonRead::Broken(format!("{}: {error}", name(path)))),
                );
            }
        };
        if let Some((cached, read)) = self.0.get(path)
            && *cached == meta
        {
            return (meta, Arc::clone(read));
        }
        let read = match read_whole(path) {
            Ok((meta, bytes)) => {
                let parsed = match serde_json::from_slice::<Value>(&bytes) {
                    Ok(value) => JsonRead::Loaded(value),
                    Err(error) => JsonRead::Broken(format!("{}: {error}", name(path))),
                };
                let read = Arc::new(parsed);
                self.0
                    .insert(path.to_path_buf(), (Some(meta), Arc::clone(&read)));
                return (Some(meta), read);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => JsonRead::Missing,
            Err(error) if is_contention(&error) => {
                if let Some((meta, read)) = self.0.get(path) {
                    return (*meta, Arc::clone(read));
                }
                JsonRead::Broken(format!("{}: {error}", name(path)))
            }
            Err(error) => JsonRead::Broken(format!("{}: {error}", name(path))),
        };
        (meta, Arc::new(read))
    }
}

fn name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// `(raw.get(key) or [])[:limit]` as the element list (a string slices to its characters,
/// a non-sequence to nothing — where Python would raise).
fn head_list(value: Option<&Value>, limit: usize) -> Vec<Value> {
    match value {
        Some(Value::Array(items)) => items.iter().take(limit).cloned().collect(),
        Some(Value::String(text)) => text
            .chars()
            .take(limit)
            .map(|ch| Value::String(ch.to_string()))
            .collect(),
        _ => Vec::new(),
    }
}

/// `raw.get(key) or []` iterated (objects only are used by every caller).
fn rows_of(value: Option<&Value>) -> &[Value] {
    match value {
        Some(Value::Array(items)) => items,
        _ => &[],
    }
}

fn pick(row: &Map<String, Value>, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .map(|key| ((*key).to_string(), get(row, key)))
            .collect(),
    )
}

/// `readers._read_kr_market_news`.
pub fn kr_market_news(read: &JsonRead) -> Value {
    if let JsonRead::Broken(reason) = read {
        return json!({
            "schema": "kr_market_news.v1", "status": "BROKEN", "rows": [],
            "generated_at_utc": null, "source": null, "blank_reason": null,
            "error": py_clip(&format!("국장 시장 뉴스 캐시 손상: {reason}"), 300),
        });
    }
    let Some(raw) = read
        .object()
        .filter(|raw| raw.get("schema").and_then(Value::as_str) == Some("kr_market_news.v1"))
    else {
        return json!({
            "schema": "kr_market_news.v1", "status": "EMPTY", "rows": [],
            "generated_at_utc": null, "source": null,
            "blank_reason": "국장 시장 영향 뉴스 캐시 없음 — Naver 자격증명 또는 첫 수집 확인 필요",
        });
    };
    let rows: Vec<Value> = rows_of(raw.get("rows"))
        .iter()
        .filter_map(Value::as_object)
        .filter(|row| row.get("title").is_some_and(Value::is_string))
        .map(|row| {
            pick(
                row,
                &["market", "topic", "title", "url", "published_at", "source"],
            )
        })
        .collect();
    let status = match raw.get("status") {
        Some(value) if truthy(value) => py_str(value),
        _ => if rows.is_empty() { "EMPTY" } else { "OK" }.to_string(),
    };
    // Rows removed past the Naver terms' 21-day window carry their own reason
    // (`desk_collect::kr_market_news::expire_stored_rows`).
    let expired_reason = raw
        .get("expired_rows")
        .and_then(|expired| expired.get("reason"))
        .and_then(Value::as_str);
    let blank = match expired_reason {
        Some(reason) if rows.is_empty() => json!(reason),
        _ if rows.is_empty() => json!("수집된 국장 시장 영향 뉴스가 없습니다."),
        _ => Value::Null,
    };
    json!({
        "schema": "kr_market_news.v1",
        "status": status,
        "rows": rows.into_iter().take(80).collect::<Vec<_>>(),
        "generated_at_utc": get(raw, "generated_at_utc"),
        "source": str_only(raw.get("source")),
        "failed_topics": head_list(raw.get("failed_topics"), 10)
            .iter()
            .map(|value| Value::String(py_str(value)))
            .collect::<Vec<_>>(),
        "blank_reason": blank,
    })
}

/// `readers._read_watchlist_news`.
pub fn watchlist_news(read: &JsonRead) -> Value {
    let broken = |error: String| {
        json!({
            "schema": "watchlist_news.v1", "status": "BROKEN", "rows": [],
            "generated_at_utc": null, "source": null, "symbol_count": 0,
            "failed_symbols": [], "blank_reason": null, "error": error,
        })
    };
    let raw = match read {
        JsonRead::Broken(reason) => {
            return broken(py_clip(&format!("관심종목 뉴스 캐시 손상: {reason}"), 300));
        }
        JsonRead::Missing => {
            return json!({
                "schema": "watchlist_news.v1", "status": "EMPTY", "rows": [],
                "generated_at_utc": null, "source": null, "symbol_count": 0,
                "failed_symbols": [],
                "blank_reason": "관심종목 뉴스 캐시 없음 — 자격증명(KR=Naver·US=Finnhub) 또는 첫 수집 확인 필요",
            });
        }
        JsonRead::Loaded(raw) => raw,
    };
    let Some(raw) = raw
        .as_object()
        .filter(|raw| raw.get("schema").and_then(Value::as_str) == Some("watchlist_news.v1"))
    else {
        return json!({
            "schema": "watchlist_news.v1", "status": "BROKEN", "rows": [],
            "generated_at_utc": null, "source": null, "symbol_count": 0,
            "failed_symbols": [], "blank_reason": null,
            "error": "관심종목 뉴스 캐시 스키마 불일치(구/미지원 버전).",
        });
    };
    let mut rows = Vec::new();
    for row in rows_of(raw.get("rows")).iter().filter_map(Value::as_object) {
        if !row.get("symbol").is_some_and(Value::is_string) {
            continue;
        }
        let mut items = Vec::new();
        for item in rows_of(row.get("items"))
            .iter()
            .filter_map(Value::as_object)
        {
            if !item.get("title").is_some_and(Value::is_string) {
                continue;
            }
            items.push(pick(item, &["title", "url", "published_at", "source"]));
            if items.len() >= 5 {
                break;
            }
        }
        rows.push(json!({
            "symbol": get(row, "symbol"),
            "name": get(row, "name"),
            "market": get(row, "market"),
            "status": get(row, "status"),
            "fetched_at_utc": get(row, "fetched_at_utc"),
            "error": get(row, "error"),
            "items": items,
        }));
    }
    let status = match raw.get("status") {
        Some(value) if truthy(value) => py_str(value),
        _ => if rows.is_empty() { "EMPTY" } else { "OK" }.to_string(),
    };
    let count = rows.len();
    let blank = if rows.is_empty() {
        json!("관심종목이 없거나 아직 수집된 기사가 없습니다.")
    } else {
        Value::Null
    };
    json!({
        "schema": "watchlist_news.v1",
        "status": status,
        "rows": rows.into_iter().take(200).collect::<Vec<_>>(),
        "generated_at_utc": get(raw, "generated_at_utc"),
        "source": str_only(raw.get("source")),
        "symbol_count": count,
        "failed_symbols": head_list(raw.get("failed_symbols"), 20)
            .iter()
            .map(|value| Value::String(py_str(value)))
            .collect::<Vec<_>>(),
        "blank_reason": blank,
    })
}

/// `kr_earnings_calendar.v2` (`desk_collect::kr_earnings`): every KR instrument's next periodic
/// report by symbol and the causes of those without one, kept whole — the consumers pick the
/// symbols they show (the briefing's calendar: the runner's holdings and open candidates).
pub fn kr_earnings(read: &JsonRead) -> Value {
    if let JsonRead::Broken(reason) = read {
        return json!({
            "by_symbol": {}, "unavailable": {}, "kst_date": null, "status": "BROKEN",
            "blank_reason": null,
            "error": py_clip(&format!("kr_earnings 캐시 손상: {reason}"), 300),
        });
    }
    let Some(raw) = read.object() else {
        return json!({
            "by_symbol": {}, "unavailable": {}, "kst_date": null,
            "blank_reason": "kr_earnings 캐시 없음 — desk-collect 의 kr_earnings 첫 실행 전",
        });
    };
    if raw.get("schema").and_then(Value::as_str)
        != Some(crate::desk_collect::kr_earnings::KR_EARNINGS_CALENDAR_SCHEMA)
    {
        return json!({
            "by_symbol": {}, "unavailable": {}, "kst_date": get(raw, "kst_date"),
            "blank_reason": "kr_earnings 캐시가 이전 판(후보 목록의 행) — 다음 수집이 종목별 판으로 다시 씀",
        });
    }
    let map = |key: &str| {
        raw.get(key)
            .filter(|value| value.is_object())
            .cloned()
            .unwrap_or_else(|| json!({}))
    };
    json!({
        "by_symbol": map("by_symbol"),
        "unavailable": map("unavailable"),
        "kst_date": get(raw, "kst_date"),
        "source": str_only(raw.get("source")),
        "blank_reason": null,
    })
}

/// `kr_macro_calendar.KR_MACRO_KIND_LABELS`.
const KR_MACRO_KIND_LABELS: [(&str, &str); 3] = [
    ("CPI", "소비자물가동향"),
    ("EMPLOYMENT", "고용동향"),
    ("INDUSTRIAL_ACTIVITY", "산업활동동향"),
];
const KR_MACRO_ATTRIBUTION: &str = "국가데이터처(mods.go.kr) 보도계획";
/// The Bank of Korea meeting dates' cache below the state directory (`bok_mpc_schedule`: the
/// hand-declared table `config/bok_mpc_meetings.v1.json` copied by the desk job — BOK's
/// copyright notice asks approval for any automated use, so dates are entered by hand).
pub const BOK_MPC_FILE: &str = "bok_mpc_schedule.json";
const BOK_MPC_SCHEMA: &str = "bok_mpc_schedule.v1";
const BOK_MPC_LABEL: &str = "금융통화위원회 통화정책방향 결정회의";
const KR_MACRO_DAYS: i64 = 45;
const KR_MACRO_LIMIT: usize = 12;

/// The Bank of Korea meetings of the next [`KR_MACRO_DAYS`] days from [`BOK_MPC_FILE`] (dates
/// only — the announcement states no time), and why there are none when the table cannot say.
fn bok_mpc_upcoming(read: &JsonRead, now_us: i64) -> (Vec<(String, Value)>, Option<String>) {
    let doc = match read {
        JsonRead::Missing => {
            return (
                Vec::new(),
                Some(
                    "금통위 일정 캐시 없음 — 데스크 작업(bok_mpc_schedule)이 아직 표를 옮기지 않음"
                        .to_owned(),
                ),
            );
        }
        JsonRead::Broken(why) => {
            return (
                Vec::new(),
                Some(format!("금통위 일정 캐시를 읽을 수 없음 — {why}")),
            );
        }
        JsonRead::Loaded(doc) => doc,
    };
    if doc.get("schema").and_then(Value::as_str) != Some(BOK_MPC_SCHEMA) {
        return (
            Vec::new(),
            Some(format!("금통위 일정 캐시가 {BOK_MPC_SCHEMA} 가 아님")),
        );
    }
    let start = kst_date_of(now_us);
    let end = kst_date_of(now_us + KR_MACRO_DAYS * 86_400 * 1_000_000);
    let rows: Vec<(String, Value)> = doc
        .get("rows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .filter_map(|row| {
            let day = str_or_empty(row.get("scheduled_at_kst"));
            (start.as_str() <= day.as_str() && day.as_str() <= end.as_str()).then(|| {
                let mut out = Map::new();
                out.insert("label".into(), json!(BOK_MPC_LABEL));
                for key in [
                    "event_id",
                    "kind",
                    "title",
                    "scheduled_at_utc",
                    "scheduled_at_utc_blank_reason",
                    "scheduled_at_kst",
                    "source_url",
                    "attribution",
                    "quality",
                ] {
                    out.insert(key.into(), get(row, key));
                }
                out.insert("data_period".into(), Value::Null);
                // Sorted by the day's KST midnight in UTC (the 통계청 rows sort by their instant).
                (format!("{day}T00:00:00+09:00"), Value::Object(out))
            })
        })
        .collect();
    let why = rows.is_empty().then(|| {
        doc.get("blank_reason").and_then(Value::as_str).map_or_else(
            || format!("향후 {KR_MACRO_DAYS}일 내 금통위 회의 없음"),
            str::to_owned,
        )
    });
    (rows, why)
}

/// The KST calendar date (`YYYY-MM-DD`) of `us` µs since the epoch.
fn kst_date_of(us: i64) -> String {
    chrono::DateTime::from_timestamp_micros(us)
        .map(|at| {
            at.with_timezone(&chrono::FixedOffset::east_opt(9 * 3600).expect("+09:00"))
                .format("%Y-%m-%d")
                .to_string()
        })
        .unwrap_or_default()
}

/// `readers._read_kr_macro_calendar` → `kr_macro_calendar.load_kr_macro_upcoming(days=45,
/// limit=12)` at `now_us`, with the Bank of Korea meeting dates of the same window
/// ([`bok_mpc_upcoming`]) — a row carries its own `attribution` when it is not the 통계청's.
pub fn kr_macro_calendar(read: &JsonRead, bok: &JsonRead, now_us: i64) -> Value {
    let (bok_rows, bok_why) = bok_mpc_upcoming(bok, now_us);
    let mut section = kr_statistics_calendar(read, now_us);
    if let Some(map) = section.as_object_mut() {
        let mut merged: Vec<(String, Value)> = map
            .get("rows")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|row| (str_or_empty(row.get("scheduled_at_utc")), row.clone()))
            .collect();
        merged.extend(bok_rows);
        merged.sort_by(|a, b| a.0.cmp(&b.0));
        let rows: Vec<Value> = merged
            .into_iter()
            .take(KR_MACRO_LIMIT)
            .map(|(_, row)| row)
            .collect();
        if !rows.is_empty() {
            map.insert("status".into(), json!("OK"));
            map.insert("blank_reason".into(), Value::Null);
        }
        map.insert("rows".into(), Value::Array(rows));
        map.insert("bok_mpc_blank_reason".into(), json!(bok_why));
    }
    section
}

/// The 통계청 half of [`kr_macro_calendar`].
fn kr_statistics_calendar(read: &JsonRead, now_us: i64) -> Value {
    let raw = match read {
        JsonRead::Missing => {
            return json!({
                "status": "EMPTY", "rows": [], "attribution": KR_MACRO_ATTRIBUTION,
                "blank_reason": "KR 경제지표 캘린더 캐시 없음 — 수집 기본 OFF(KOGL_TYPE_UNCONFIRMED: KR_MACRO_CALENDAR_ENABLED 로 개방) 또는 첫 배치 전",
            });
        }
        JsonRead::Loaded(raw) => raw.as_object(),
        JsonRead::Broken(_) => None,
    };
    let Some(rows) = raw
        .and_then(|raw| raw.get("rows"))
        .and_then(Value::as_array)
    else {
        return json!({
            "status": "BROKEN", "rows": [], "attribution": KR_MACRO_ATTRIBUTION,
            "blank_reason": "KR 경제지표 캘린더 캐시를 읽을 수 없습니다.",
        });
    };
    let start = zulu_seconds(now_us).unwrap_or_default();
    let end = zulu_seconds(now_us + KR_MACRO_DAYS * 86_400 * 1_000_000).unwrap_or_default();
    let mut upcoming: Vec<(String, Value)> = Vec::new();
    for row in rows.iter().filter_map(Value::as_object) {
        let kind = str_or_empty(row.get("kind"));
        let Some((_, label)) = KR_MACRO_KIND_LABELS
            .iter()
            .find(|(known, _)| *known == kind)
        else {
            continue;
        };
        let at = str_or_empty(row.get("scheduled_at_utc"));
        if !(start.as_str() <= at.as_str() && at.as_str() <= end.as_str()) {
            continue;
        }
        let mut out = Map::new();
        out.insert("event_id".into(), get(row, "event_id"));
        out.insert("kind".into(), get(row, "kind"));
        out.insert("label".into(), json!(label));
        for key in [
            "title",
            "scheduled_at_utc",
            "scheduled_at_kst",
            "data_period",
            "source_url",
            "quality",
        ] {
            out.insert(key.into(), get(row, key));
        }
        upcoming.push((at, Value::Object(out)));
    }
    upcoming.sort_by(|a, b| a.0.cmp(&b.0));
    let empty = upcoming.is_empty();
    json!({
        "status": if empty { "EMPTY" } else { "OK" },
        "rows": upcoming.into_iter().take(KR_MACRO_LIMIT).map(|(_, row)| row).collect::<Vec<_>>(),
        "attribution": KR_MACRO_ATTRIBUTION,
        "blank_reason": if empty {
            json!(format!("향후 {KR_MACRO_DAYS}일 내 예정된 KR 주요 지표 발표 없음"))
        } else {
            Value::Null
        },
    })
}

/// `readers._read_versioned_section(..., "open_gap_forecast.json", schema="open_gap_forecast.v1")`.
pub fn open_gap_forecast(read: &JsonRead) -> Value {
    const SCHEMA: &str = crate::desk_collect::market_data::OPEN_GAP_FORECAST_SCHEMA;
    if let JsonRead::Broken(reason) = read {
        return json!({
            "schema": SCHEMA, "status": "BROKEN", "as_of": null, "rows": [],
            "error": py_clip(&format!("open_gap_forecast 캐시 손상: {reason}"), 300),
            "blank_reason": null,
        });
    }
    let Some(raw) = read
        .object()
        .filter(|raw| raw.get("schema").and_then(Value::as_str) == Some(SCHEMA))
    else {
        return json!({
            "schema": SCHEMA, "status": "UNAVAILABLE", "as_of": null, "rows": [],
            "error": null, "blank_reason": "검증된 시가 갭 모델 스냅샷 없음",
        });
    };
    let status = match raw.get("status") {
        Some(value) if truthy(value) => py_str(value),
        _ => "UNAVAILABLE".to_string(),
    };
    let mut inputs = Map::new();
    if let Some(rows) = raw.get("inputs_used").and_then(Value::as_object) {
        for (name, source) in rows {
            let Some(source) = source.as_object() else {
                continue;
            };
            let picked: Map<String, Value> = [
                "return_pct",
                "age_s",
                "quality",
                "weight",
                "feature_value",
                "normalization",
                // The walk-forward job's provenance (`open_gap_forecast.py`): where the value came
                // from, when it was recorded, and which leader sessions it spans.
                "source",
                "as_of",
                "sessions",
                "note",
            ]
            .iter()
            .filter_map(|key| {
                source
                    .get(*key)
                    .map(|value| ((*key).to_string(), value.clone()))
            })
            .collect();
            inputs.insert(name.clone(), Value::Object(picked));
        }
    }
    let excluded: Map<String, Value> = raw
        .get("excluded_inputs")
        .and_then(Value::as_object)
        .map(|excluded| {
            excluded
                .iter()
                .filter_map(|(name, reason)| {
                    reason.as_str().map(|reason| (name.clone(), json!(reason)))
                })
                .collect()
        })
        .unwrap_or_default();
    let n_train = match raw.get("n_train") {
        Some(value @ Value::Bool(_)) => value.clone(),
        value if is_int(value) => value.cloned().unwrap_or(Value::Null),
        _ => Value::Null,
    };
    json!({
        "schema": SCHEMA,
        "status": status,
        "as_of": str_only(raw.get("as_of")),
        "error": str_only(raw.get("error")),
        "blank_reason": str_only(raw.get("blank_reason")),
        "forecast_pct": float_value(finite(raw.get("forecast_pct"))),
        "interval_low": float_value(finite(raw.get("interval_low"))),
        "interval_high": float_value(finite(raw.get("interval_high"))),
        "prob_gap_up": float_value(finite(raw.get("prob_gap_up"))),
        "inputs_used": inputs,
        "excluded_inputs": excluded,
        "training_end_session": str_only(raw.get("training_end_session")),
        "n_train": n_train,
        "walk_forward_mae": float_value(finite(raw.get("walk_forward_mae"))),
        "direction_hit_rate": float_value(finite(raw.get("direction_hit_rate"))),
        "model_version": str_only(raw.get("model_version")),
        "target_session": str_only(raw.get("target_session")),
        "cutoff_at": str_only(raw.get("cutoff_at")),
        "interval_level": float_value(finite(raw.get("interval_level"))),
        "validation_summary": str_only(raw.get("validation_summary")),
        "model": gap_model(raw.get("model")),
        "authority": "OBSERVE_ONLY",
    })
}

/// The `model` block of `open_gap_forecast.v1` (`scripts/ops/data_jobs/open_gap_forecast.py`): the
/// spec, its fit and the walk-forward validation as the job measured them — copied key by key
/// (no recomputation); `null` when the snapshot carries none.
fn gap_model(value: Option<&Value>) -> Value {
    const KEYS: [&str; 15] = [
        "family",
        "round",
        "spec",
        "features",
        "estimator",
        "intercept",
        "coefficients",
        "band",
        "n_train",
        "train_first",
        "train_last",
        "walk_forward_window",
        "validation",
        "other_specs",
        "specs",
    ];
    let Some(model) = value.and_then(Value::as_object) else {
        return Value::Null;
    };
    Value::Object(
        KEYS.iter()
            .filter_map(|key| model.get(*key).map(|v| ((*key).to_string(), v.clone())))
            .collect(),
    )
}

fn http_url(value: Option<&Value>) -> Value {
    match value {
        Some(Value::String(url)) if url.starts_with("http://") || url.starts_with("https://") => {
            Value::String(url.clone())
        }
        _ => Value::Null,
    }
}

/// `value if isinstance(value, int) and not isinstance(value, bool) else None`.
fn int_or_none(value: Option<&Value>) -> Value {
    if is_int(value) {
        value.cloned().unwrap_or(Value::Null)
    } else {
        Value::Null
    }
}

/// `readers._read_us_market` — the daily US brief cache (yesterday's closes, news, earnings,
/// the economic calendar). The live axes are merged by [`merge_us_market`].
pub fn us_market_daily(read: &JsonRead) -> Value {
    let blank = |error: Option<String>| {
        let mut value = json!({
            "schema_version": null, "quotes": [], "news": [], "kst_date": null,
            "fetched_at_utc": null, "market_data_at_utc": null,
            "blank_reason": "us_market_brief 캐시 없음 — FINNHUB_API_KEY 미배선 또는 러너 미가동",
        });
        if let Some(error) = error {
            value["blank_reason"] = Value::Null;
            value["error"] = json!(py_clip(&format!("us_market_brief 캐시 손상: {error}"), 300));
        }
        value
    };
    let raw = match read {
        JsonRead::Broken(reason) => return blank(Some(reason.clone())),
        other => match other.object() {
            Some(raw) => raw,
            None => return blank(None),
        },
    };
    let mut quotes = Vec::new();
    for q in rows_of(raw.get("quotes"))
        .iter()
        .filter_map(Value::as_object)
    {
        quotes.push(json!({
            "symbol": str_or_empty(q.get("symbol")),
            "label": str_or_empty(q.get("label")),
            "current": float_value(finite(q.get("current"))),
            "prev_close": float_value(finite(q.get("prev_close"))),
            "change_pct": float_value(finite(q.get("change_pct"))),
            "ts_epoch": float_value(finite(q.get("ts_epoch"))),
        }));
    }
    let mut news = Vec::new();
    for n in rows_of(raw.get("news")).iter().filter_map(Value::as_object) {
        if !n.get("headline").is_some_and(truthy) {
            continue;
        }
        news.push(json!({
            "headline": py_str(&n["headline"]),
            "source": str_or_empty(n.get("source")),
            "ts_epoch": float_value(finite(n.get("ts_epoch"))),
            "url": http_url(n.get("url")),
            "summary": text_or_none(n.get("summary")),
        }));
    }
    let mut sectors = Vec::new();
    for s in rows_of(raw.get("sectors"))
        .iter()
        .filter_map(Value::as_object)
    {
        sectors.push(json!({
            "symbol": str_or_empty(s.get("symbol")),
            "label": str_or_empty(s.get("label")),
            "change_pct": float_value(finite(s.get("change_pct"))),
        }));
    }
    let mut earnings = Vec::new();
    for e in rows_of(raw.get("earnings"))
        .iter()
        .filter_map(Value::as_object)
    {
        if !e.get("date").is_some_and(truthy) || !e.get("symbol").is_some_and(truthy) {
            continue;
        }
        earnings.push(json!({
            "date": py_str(&e["date"]),
            "symbol": py_str(&e["symbol"]),
            "hour": str_only(e.get("hour")),
            "quarter": int_or_none(e.get("quarter")),
            "year": int_or_none(e.get("year")),
            "eps_estimate": float_value(finite(e.get("eps_estimate"))),
            "revenue_estimate": float_value(finite(e.get("revenue_estimate"))),
            "eps_prior_year_actual": float_value(finite(e.get("eps_prior_year_actual"))),
            "eps_prior_year_period": if e.get("eps_prior_year_period").is_some_and(truthy) {
                json!(py_str(&e["eps_prior_year_period"]))
            } else {
                Value::Null
            },
            "eps_yoy_status": match e.get("eps_yoy_status") {
                Some(value) if truthy(value) => py_str(value),
                _ => "UNAVAILABLE".to_string(),
            },
            "eps_yoy_delta": float_value(finite(e.get("eps_yoy_delta"))),
            "eps_yoy_pct": float_value(finite(e.get("eps_yoy_pct"))),
            "eps_yoy_reason": text_or_none(e.get("eps_yoy_reason")),
        }));
    }
    let mut econ = Vec::new();
    for e in rows_of(raw.get("econ_calendar"))
        .iter()
        .filter_map(Value::as_object)
    {
        if !e.get("date").is_some_and(truthy) || !e.get("name").is_some_and(truthy) {
            continue;
        }
        let stamp = |key: &str| {
            if e.get(key).is_some_and(truthy) {
                json!(py_str(&e[key]))
            } else {
                Value::Null
            }
        };
        let survey = match e.get("survey_consensus") {
            Some(value) => finite(Some(value)),
            None => finite(e.get("estimate")),
        };
        econ.push(json!({
            "event_id": text_or_none(e.get("event_id")),
            "date": py_str(&e["date"]),
            "name": py_str(&e["name"]),
            "actual": float_value(finite(e.get("actual"))),
            "estimate": float_value(finite(e.get("estimate"))),
            "survey_consensus": float_value(survey),
            "model_nowcast": float_value(finite(e.get("model_nowcast"))),
            "previous": float_value(finite(e.get("previous"))),
            "previous_initial": float_value(finite(e.get("previous_initial"))),
            "previous_revised": float_value(finite(e.get("previous_revised"))),
            "unit": text_or_none(e.get("unit")),
            "importance": text_or_none(e.get("importance")),
            "scheduled_at_utc": stamp("scheduled_at_utc"),
            "released_at_utc": stamp("released_at_utc"),
            "quality": text_or_none(e.get("quality")),
            "source_status": text_or_none(e.get("source_status")),
            "source_url": http_url(e.get("source_url")),
        }));
    }
    let latest_quote = quotes
        .iter()
        .filter_map(|q| q["ts_epoch"].as_f64())
        .filter(|ts| *ts > 0.0)
        .fold(None::<f64>, |max, ts| {
            Some(max.map_or(ts, |m: f64| m.max(ts)))
        });
    let market_data_at = latest_quote
        .and_then(from_timestamp)
        .and_then(isoformat_utc)
        .map_or(Value::Null, Value::String);
    let blank = if quotes.is_empty() && news.is_empty() {
        json!("캐시에 데이터 0(fetch 실패 지속)")
    } else {
        Value::Null
    };
    json!({
        "schema_version": if raw.get("schema_version").is_some_and(truthy) {
            json!(py_str(&raw["schema_version"]))
        } else {
            Value::Null
        },
        "quotes": quotes, "news": news, "sectors": sectors, "earnings": earnings,
        "econ_calendar": econ,
        "kst_date": str_only(raw.get("kst_date")),
        "fetched_at_utc": str_only(raw.get("fetched_at_utc")),
        "market_data_at_utc": market_data_at,
        "blank_reason": blank,
    })
}

/// `readers._merge_us_market_sections`: the daily brief and the live axes in one section whose
/// `as_of` is the latest observation of the parts (`daily.fetched_at_utc` is not overwritten).
pub fn merge_us_market(daily: Value, live: Map<String, Value>) -> Value {
    let Value::Object(mut merged) = daily else {
        return Value::Object(live);
    };
    let mut values: Vec<Option<Value>> = vec![merged.get("fetched_at_utc").cloned()];
    for key in ["index_live", "sectors_live"] {
        if let Some(block) = live.get(key).and_then(Value::as_object) {
            values.push(block.get("fetched_at_utc").cloned());
        }
    }
    for (key, value) in live {
        merged.insert(key, value);
    }
    let mut best: Option<(i64, String)> = None;
    for value in values.into_iter().flatten() {
        let Value::String(text) = value else { continue };
        if text.trim().is_empty() {
            continue;
        }
        let Some((instant, true)) = super::super::py::fromisoformat_utc(&text) else {
            continue;
        };
        if best.as_ref().is_none_or(|(at, _)| instant > *at) {
            best = Some((instant, text));
        }
    }
    if let Some((_, text)) = best {
        merged.insert("as_of".into(), Value::String(text));
    }
    Value::Object(merged)
}

/// The parts of `readers._read_market_context(None, state_dir)` the board flows and the
/// briefing anchor read: the stored index-cache fallback (`market_context_fallback.json`),
/// used only when it has a KOSPI or KOSDAQ board.
pub fn market_context(read: &JsonRead) -> Value {
    let fallback = read.object().filter(|raw| {
        !(raw.get("kospi").is_none_or(Value::is_null)
            && raw.get("kosdaq").is_none_or(Value::is_null))
    });
    let empty = Map::new();
    let mc = fallback.unwrap_or(&empty);
    let board = |name: &str| -> Value {
        let Some(b) = mc.get(name).and_then(Value::as_object) else {
            return Value::Null;
        };
        let fm = b.get("flow_metrics").and_then(Value::as_object);
        let metric = |key: &str| float_value(finite(fm.and_then(|fm| fm.get(key))));
        json!({
            "kr_flow_state": get(b, "kr_flow_state"),
            "flow_asof_session": str_only(b.get("flow_asof_session")),
            "flow_source": str_only(b.get("flow_source")),
            "flow": {
                "foreign_net_z20": metric("foreign_net_z20"),
                "inst_net_z20": metric("inst_net_z20"),
                "foreign_cum5_krw": metric("foreign_cum5_krw"),
                "foreign_cum20_krw": metric("foreign_cum20_krw"),
            },
        })
    };
    let investor_flow = mc
        .get("data_sources")
        .and_then(Value::as_object)
        .and_then(|sources| sources.get("investor_flow"))
        .filter(|value| value.is_string());
    json!({
        "asof_session": get(mc, "asof_session"),
        "computed_at_utc": get(mc, "computed_at_utc"),
        "data_sources": investor_flow.map_or(json!({}), |flow| json!({"investor_flow": flow})),
        "kospi": board("kospi"),
        "kosdaq": board("kosdaq"),
        "error": match read {
            JsonRead::Broken(reason) => json!(format!("시장 맥락 폴백 캐시 손상: {reason}")),
            _ => Value::Null,
        },
    })
}

/// `readers.build_market_flows_section`.
pub fn market_flows(context: &Value, freshness: &Value) -> Value {
    let mc = context.as_object();
    let source_contract = mc
        .and_then(|mc| mc.get("data_sources"))
        .and_then(Value::as_object)
        .and_then(|sources| sources.get("investor_flow"))
        .filter(|value| value.is_string())
        .cloned()
        .unwrap_or(Value::Null);
    let mut rows: Vec<Value> = Vec::new();
    let mut unanchored = false;
    for (key, label) in [("kospi", "KOSPI"), ("kosdaq", "KOSDAQ")] {
        let Some(board) = mc.and_then(|mc| mc.get(key)).and_then(Value::as_object) else {
            continue;
        };
        let empty = Map::new();
        let flow = board
            .get("flow")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let state = board.get("kr_flow_state");
        let has_fact = state.is_some_and(Value::is_string) || flow.values().any(|v| !v.is_null());
        if !has_fact {
            continue;
        }
        let as_of = board
            .get("flow_asof_session")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let source = board
            .get("flow_source")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let (Some(as_of), Some(source)) = (as_of, source) else {
            unanchored = true;
            continue;
        };
        rows.push(json!({
            "board": label,
            "state": str_only(state),
            "flow_asof_session": as_of,
            "source": source,
            "foreign_net_z20": float_value(finite(flow.get("foreign_net_z20"))),
            "inst_net_z20": float_value(finite(flow.get("inst_net_z20"))),
            "foreign_cum5_krw": float_value(finite(flow.get("foreign_cum5_krw"))),
            "foreign_cum20_krw": float_value(finite(flow.get("foreign_cum20_krw"))),
        }));
    }
    let supported = !rows.is_empty() && !unanchored;
    if !supported {
        rows.clear();
    }
    let source = rows
        .iter()
        .map(|row| format!("{}:{}", py_str(&row["board"]), py_str(&row["source"])))
        .collect::<Vec<_>>()
        .join(",");
    let as_of = rows
        .iter()
        .filter_map(|row| row["flow_asof_session"].as_str())
        .max()
        .map_or(Value::Null, |text| json!(text));
    json!({
        "status": if supported { "VALID" } else { "UNSUPPORTED" },
        "rows": rows,
        "source": if source.is_empty() { Value::Null } else { json!(source) },
        "source_contract": source_contract,
        "as_of": as_of,
        "computed_at_utc": mc.map_or(Value::Null, |mc| get(mc, "computed_at_utc")),
        "freshness": freshness,
        "blank_reason": if supported {
            Value::Null
        } else {
            json!("투자자 수급 provider 또는 board별 실제 as-of 거래일이 없어 현재 수급으로 표시할 수 없음.")
        },
        "error": mc.map_or(Value::Null, |mc| get(mc, "error")),
    })
}

/// `readers.build_briefing_session_section`.
pub fn briefing_session(
    context: &Value,
    market_flows: &Value,
    sector_flow_date: Option<&Value>,
) -> Value {
    // The retired scan's sector RS (`sector_rs`) is no anchor (FIX-1021 B6).
    let anchors: [(&str, Option<String>); 3] = [
        (
            "market_context",
            normalized_date(context.get("asof_session")),
        ),
        ("market_flows", normalized_date(market_flows.get("as_of"))),
        ("sector_flow", normalized_date(sector_flow_date)),
    ];
    let session_date = anchors.iter().filter_map(|(_, d)| d.clone()).max();
    // The retired KR display scan (`candidate_scan`, `intake_funnel`) is no source date any more
    // (③, lead 6e 2026-10-14): the anchors are the sources.
    let stale: Vec<Value> = match &session_date {
        Some(session) => anchors
            .iter()
            .filter_map(|(name, value)| {
                let value = value.as_ref()?;
                (value < session).then(
                    || json!({"section": name, "source_date": value, "session_date": session}),
                )
            })
            .collect(),
        None => Vec::new(),
    };
    let to_map = |pairs: &[(&str, Option<String>)]| -> Map<String, Value> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_string(), json!(value)))
            .collect()
    };
    json!({
        "schema": "briefing_session.v1",
        "status": if session_date.is_some() { "OBSERVED" } else { "UNAVAILABLE" },
        "session_date": session_date,
        "basis": if session_date.is_some() { json!("LATEST_COMPLETED_KR_SESSION") } else { Value::Null },
        "anchor_dates": to_map(&anchors),
        "source_dates": to_map(&anchors),
        "stale_sources": stale,
        "blank_reason": if session_date.is_some() {
            Value::Null
        } else {
            json!("완료된 국장 세션을 확인할 기준일이 없습니다.")
        },
        "error": null,
    })
}

/// The KR sector flow snapshot under the observe root (`sector_flow.v1`, written by
/// `scripts/ops/data_jobs/sector_flow.py` — task "STOCK Data sector_flow KR", weekdays 19:40 and
/// 22:10).
pub const SECTOR_FLOW_FILE: &str = "sector_flow_snapshot_KR.json";
const SECTOR_FLOW_SCHEMA: &str = "sector_flow.v1";
const SECTOR_FLOW_MISSING: &str = "업종 수급 스냅샷 없음 — 업종 수급 작업(STOCK Data sector_flow KR, 평일 19:40·22:10)이 아직 쓰지 않음";

/// The `sector_flow.v1` document checked the way its Python reader (`SectorFlowSnapshot.from_dict`)
/// refuses it — the envelope only; every row is passed through whole (`board`,
/// `board_blank_reason` and any later producer field arrive as written).
fn sector_flow_document(raw: &Value) -> Result<&Map<String, Value>, String> {
    let doc = raw.as_object().ok_or("문서가 객체가 아님")?;
    let text = |key: &str| {
        doc.get(key)
            .and_then(Value::as_str)
            .filter(|t| !t.trim().is_empty())
    };
    if text("schema_version") != Some(SECTOR_FLOW_SCHEMA) {
        return Err(format!("schema_version 이 {SECTOR_FLOW_SCHEMA} 아님"));
    }
    if text("market") != Some("KR") {
        return Err("market 이 KR 아님".into());
    }
    let canonical = text("data_date").is_some_and(|day| {
        chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
            .is_ok_and(|parsed| parsed.format("%Y-%m-%d").to_string() == day)
    });
    if !canonical {
        return Err("data_date 가 YYYY-MM-DD 아님".into());
    }
    if text("asof").is_none() {
        return Err("asof 없음".into());
    }
    if !matches!(text("source_unit"), Some("KIS_TR_PBMN" | "KRW")) {
        return Err("source_unit 이 KIS_TR_PBMN·KRW 아님".into());
    }
    let count = |key: &str| doc.get(key).and_then(Value::as_u64);
    match (count("universe_count"), count("covered_count")) {
        (Some(universe), Some(covered)) if covered <= universe => {}
        _ => {
            return Err(
                "universe_count·covered_count 가 0 이상 정수가 아니거나 covered > universe".into(),
            );
        }
    }
    match doc.get("sectors") {
        Some(Value::Array(rows)) if rows.iter().all(Value::is_object) => Ok(doc),
        _ => Err("sectors 가 객체 행 배열이 아님".into()),
    }
}

/// The `sector_flow` section from the live snapshot: a missing file is `PENDING` with the reason
/// (never an empty `LIVE`), a damaged or contract-violating one `BROKEN`, a snapshot without one
/// covered symbol `EMPTY`. Otherwise `VALID` until [`judge_sector_flow`] compares its `data_date`
/// with the completed session.
pub fn sector_flow(read: &JsonRead) -> Value {
    let blank = |status: &str, error: Value, reason: Value| {
        json!({
            "status": status, "schema_version": null, "market": null, "data_date": null,
            "asof": null, "source_unit": null, "universe_count": null, "covered_count": null,
            "sectors": null, "freshness": "unknown", "blank_reason": reason, "error": error,
        })
    };
    let raw = match read {
        JsonRead::Missing => return blank("PENDING", Value::Null, json!(SECTOR_FLOW_MISSING)),
        JsonRead::Broken(reason) => {
            let error = py_clip(&format!("sector_flow 스냅샷 손상: {reason}"), 300);
            return blank("BROKEN", json!(error), Value::Null);
        }
        JsonRead::Loaded(raw) => raw,
    };
    let doc = match sector_flow_document(raw) {
        Ok(doc) => doc,
        Err(why) => {
            let error = py_clip(&format!("sector_flow 스냅샷 계약 위반: {why}"), 300);
            return blank("BROKEN", json!(error), Value::Null);
        }
    };
    let empty = doc.get("covered_count").and_then(Value::as_u64) == Some(0);
    json!({
        "status": if empty { "EMPTY" } else { "VALID" },
        "schema_version": get(doc, "schema_version"),
        "market": get(doc, "market"),
        "data_date": get(doc, "data_date"),
        "asof": get(doc, "asof"),
        "source_unit": get(doc, "source_unit"),
        "universe_count": get(doc, "universe_count"),
        "covered_count": get(doc, "covered_count"),
        "sectors": get(doc, "sectors"),
        "freshness": "unknown",
        "blank_reason": if empty { json!("업종 수급 스냅샷의 수급 확보 종목 0 — 그 세션 투자자 수급이 아직 적재되지 않음") } else { Value::Null },
        "error": null,
    })
}

/// A `VALID` sector flow section judged against the last completed KR session the desk knows
/// (`briefing_session.session_date`, basis `LATEST_COMPLETED_KR_SESSION` — the same anchor the
/// interpretation brief is called stale against): older `data_date` = `STALE` with both dates in
/// the reason. Without a session date nothing is judged (`freshness` stays `unknown`).
pub fn judge_sector_flow(section: &mut Value, session_date: Option<&str>) {
    let Some(map) = section.as_object_mut() else {
        return;
    };
    if map.get("status").and_then(Value::as_str) != Some("VALID") {
        return;
    }
    let (Some(day), Some(session)) = (map.get("data_date").and_then(Value::as_str), session_date)
    else {
        return;
    };
    if day < session {
        let reason = format!(
            "업종 수급 기준일 {day} < 완료된 국장 세션 {session} — 업종 수급 작업(평일 19:40·22:10)이 그 세션을 아직 쓰지 않음(다음 실행 전 또는 실패)"
        );
        map.insert("status".into(), json!("STALE"));
        map.insert("freshness".into(), json!("stale"));
        map.insert("blank_reason".into(), json!(reason));
    } else {
        map.insert("freshness".into(), json!("fresh"));
    }
    map.insert("session_date".into(), json!(session));
}

/// `common.scan_freshness(_age_minutes(created_at_utc, now))` — fresh ≤ 26 h, recent ≤ 90 h of
/// the section's own time.
pub fn scan_freshness(created_at: Option<&Value>, now_us: i64) -> &'static str {
    let Some(at) = super::super::py::parse_iso_or_none(created_at) else {
        return "unknown";
    };
    let age = py_round((now_us - at) as f64 / 1e6 / 60.0, 1);
    if age <= 26.0 * 60.0 {
        "fresh"
    } else if age <= 90.0 * 60.0 {
        "recent"
    } else {
        "stale"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bok(status: &str, blank: Value) -> JsonRead {
        let row = |day: &str| {
            json!({
                "event_id": format!("KR:BOK:BOK_MPC:{day}"), "kind": "BOK_MPC",
                "title": "금융통화위원회 통화정책방향 결정회의", "scheduled_at_kst": day,
                "scheduled_at_utc": null,
                "scheduled_at_utc_blank_reason": "한국은행 공지에 발표 시각 없음 — 날짜만(시각을 지어내지 않음)",
                "source_url": "https://www.bok.or.kr/portal/singl/crncyPolicyDrcMtg/listYear.do?pYear=2026",
                "attribution": "한국은행 금융통화위원회 회의 일정 공지(사람이 날짜만 옮긴 표)",
                "quality": "DECLARED_SCHEDULE",
            })
        };
        JsonRead::Loaded(json!({
            "schema": "bok_mpc_schedule.v1", "status": status,
            "rows": [row("2026-01-15"), row("2026-10-22"), row("2026-11-26")],
            "blank_reason": blank,
        }))
    }

    /// 2026-10-18 03:00 UTC (12:00 KST), µs.
    const NOW_US: i64 = 1_792_292_400_000_000;

    #[test]
    fn the_bok_meeting_dates_join_the_kr_calendar_with_their_own_attribution() {
        let section = kr_macro_calendar(&JsonRead::Missing, &bok("OK", Value::Null), NOW_US);
        assert_eq!(section["status"], "OK");
        let rows = section["rows"].as_array().expect("rows");
        let days: Vec<&str> = rows
            .iter()
            .filter_map(|r| r["scheduled_at_kst"].as_str())
            .collect();
        assert_eq!(
            days,
            ["2026-10-22", "2026-11-26"],
            "the past meeting and the window's end apply"
        );
        assert_eq!(rows[0]["label"], "금융통화위원회 통화정책방향 결정회의");
        assert!(
            rows[0]["attribution"]
                .as_str()
                .unwrap()
                .starts_with("한국은행")
        );
        assert_eq!(rows[0]["scheduled_at_utc"], Value::Null);
        assert_eq!(section["bok_mpc_blank_reason"], Value::Null);
    }

    #[test]
    fn an_expired_table_or_a_missing_cache_says_why_there_is_no_meeting() {
        let later = NOW_US + 40 * 86_400 * 1_000_000; // 2026-11-27, past the last meeting
        let section = kr_macro_calendar(
            &JsonRead::Missing,
            &bok(
                "TABLE_EXPIRED",
                json!("금통위 일정 표 만료 — 사람이 표를 갱신해야 함"),
            ),
            later,
        );
        assert_eq!(section["rows"], json!([]));
        assert!(
            section["bok_mpc_blank_reason"]
                .as_str()
                .unwrap()
                .contains("만료")
        );
        let missing = kr_macro_calendar(&JsonRead::Missing, &JsonRead::Missing, NOW_US);
        assert!(
            missing["bok_mpc_blank_reason"]
                .as_str()
                .unwrap()
                .contains("캐시 없음")
        );
        assert_eq!(missing["status"], "EMPTY");
    }

    /// The walk-forward job's snapshot (`open_gap_forecast.py`) reaches the section as written:
    /// the target session, the band level, the validation line, the model block and each input's
    /// provenance — and the authority stays `OBSERVE_ONLY` whatever the file says.
    #[test]
    fn the_walk_forward_snapshot_keeps_its_validation_and_provenance() {
        let section = open_gap_forecast(&JsonRead::Loaded(json!({
            "schema": "open_gap_forecast.v1", "status": "OBSERVED", "as_of": "2026-10-25T02:30:39Z",
            "authority": "TRADE", "target_session": "2026-10-26", "cutoff_at": "2026-10-25T23:00:00Z",
            "forecast_pct": 0.277456, "interval_low": -1.470565, "interval_high": 1.997031,
            "interval_level": 0.8, "prob_gap_up": 0.6,
            "inputs_used": {"spy_pre": {
                "feature_value": -0.533385, "return_pct": -0.533385, "weight": 0.774251,
                "source": "SPY 시가 갭(직전 종가→시가, 미장 일봉)", "as_of": "2026-10-24T11:39:43Z",
                "sessions": ["2026-10-23"], "bars": [{"instrument": "SPY"}], "quality": "OK",
            }},
            "n_train": 2529, "walk_forward_mae": 1.188771, "direction_hit_rate": 0.807692,
            "model_version": "open-gap-wf.v1:C2",
            "validation_summary": "2차 명세 C2 · 검증 250세션",
            "model": {"spec": "C2", "round": 2, "n_train": 2529, "secret_extra": 1,
                      "walk_forward_window": {"first": "2025-10-10", "last": "2026-10-23", "n": 250},
                      "validation": {"mae": 1.188771, "mae_naive_zero": 1.573745, "passed": true}},
        })));
        assert_eq!(section["authority"], "OBSERVE_ONLY");
        assert_eq!(section["status"], "OBSERVED");
        assert_eq!(section["target_session"], "2026-10-26");
        assert_eq!(section["cutoff_at"], "2026-10-25T23:00:00Z");
        assert_eq!(section["interval_level"], 0.8);
        assert_eq!(section["validation_summary"], "2차 명세 C2 · 검증 250세션");
        assert_eq!(section["model"]["walk_forward_window"]["n"], 250);
        assert_eq!(section["model"]["validation"]["mae_naive_zero"], 1.573745);
        assert!(section["model"].get("secret_extra").is_none());
        let spy = &section["inputs_used"]["spy_pre"];
        assert_eq!(spy["sessions"], json!(["2026-10-23"]));
        assert_eq!(spy["as_of"], "2026-10-24T11:39:43Z");
        assert!(spy["source"].as_str().unwrap().starts_with("SPY"));
        assert!(spy.get("bars").is_none());
        // A snapshot of the old shape carries no model block: null, not an empty object.
        let old = open_gap_forecast(&JsonRead::Loaded(json!({
            "schema": "open_gap_forecast.v1", "status": "UNAVAILABLE_NO_APPROVED_MODEL",
        })));
        assert_eq!(old["model"], Value::Null);
        assert_eq!(old["validation_summary"], Value::Null);
    }
}
