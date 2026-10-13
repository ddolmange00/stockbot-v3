//! `ui.candidate_detail.v1` — `GET /api/v1/discover/candidate?market=KR|US&symbol=`
//! (`plan/UI.md` §17.1): why one scan row is a candidate, in the scan's own
//! evidence — the 시장 후보 page's information card.
//!
//! The list (`ui.discover.v1`) carries a row's summary; the scan file behind it
//! carries far more that neither the Python export nor the importer keep —
//! the playbook score's axes, the engine signals that fired and the
//! screeners that did not, each playbook's own levels, the scan-time ATR and
//! supply, the whole scenario match set with its confirmation and
//! invalidation predicates. This route reads that file on request: the one
//! the published `ui.discover.v1` of the market names (`scan.latest_file`), so
//! the card and the list never describe two scans. The file is read whole
//! and closed before it is parsed, and parsed again only when its length or
//! modification time changed (one file per market kept).
//!
//! Nothing here scores or judges. Values are the producer's, projected. Two
//! readings of producer vocabulary are made here, not in the page:
//!
//! * engine signals are grouped by the producer's own suffix grammar —
//!   `SCREENER_<name>_DIED_AT_<gate>` (a screener the name did not pass, and
//!   where), `…_EVALUATED_FALSE` (a detector that ran and did not fire —
//!   counted), `…_NOT_EVALUATED[:reason]`, `…_ASOF_<yyyymmdd>` (a data stamp),
//!   everything else detected;
//! * the level the entry label waits on (`levels.emphasis`): the producer's
//!   `entry_strategy` names what the entry waits for (`stockbot/strategies/
//!   matrix.py` `_INTENT_HINT` — 돌파 트리거 대기, 지지선/지지존 터치 대기, …),
//!   so a breakout wait is read at the scan strategy's own resistance and a
//!   support wait at its support (`playbook_levels`, else the flat
//!   `key_levels`). The flat `key_levels.support`/`resistance` pair is one
//!   playbook's merge and is never the emphasis by itself.

use std::sync::{Arc, Mutex, PoisonError};

use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::get;
use serde_json::{Map, Value, json};

use super::analysis::{Instrument, instrument, last, read_model};
use super::blank;
use super::envelope::SourceFile;
use super::materializer::{Model, Store};
use super::runtime::Answer;
use super::server::AppState;
use crate::legacy_import::{FileMeta, SourceStatus, is_contention, read_whole};

/// `ui.candidate_detail.v1`.
pub const CANDIDATE_DETAIL: &str = "ui.candidate_detail.v1";
/// KR scan files, repository-relative.
pub const KR_DIR: &str = "data/observe/candidates";
/// US scan files, repository-relative — retired with the US display scan
/// (STR-25 S4): the route answers the US with [`super::briefing::US_SCAN_RETIRED`].
pub const US_DIR: &str = "data/us/observe/candidates";

async fn detail_route(
    State(state): State<AppState>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
    headers: HeaderMap,
) -> Response {
    read_model(
        state,
        query,
        headers,
        super::envelope::SOURCE_KIND,
        CANDIDATE_DETAIL,
        |store, pairs, now_us| {
            let inst = instrument(last(pairs, "market"), last(pairs, "symbol"))?;
            read(store, &inst, now_us)
        },
    )
    .await
}

/// The route, merged into the server's router.
pub fn routes() -> Router<AppState> {
    Router::new().route("/api/v1/discover/candidate", get(detail_route))
}

// ── the file ─────────────────────────────────────────────────────────────────

/// One market's scan file as last parsed: its path, the version read, the
/// rows by symbol and the document head.
struct Parsed {
    path: String,
    meta: FileMeta,
    head: Map<String, Value>,
    rows: std::collections::BTreeMap<String, Map<String, Value>>,
}

static KR: Mutex<Option<Arc<Parsed>>> = Mutex::new(None);

/// The file name the published list names, when it is one of that market's
/// scan files (`<M>_<MODE>_<date>.json`, no directory part).
fn listed_file(store: &Store, market: &str) -> Result<Option<String>, String> {
    let Some(model) = Model::discover(market) else {
        return Ok(None);
    };
    let published = store.model(model);
    let envelope: Value = serde_json::from_slice(&published.body)
        .map_err(|error| format!("후보 목록 봉투를 읽을 수 없음 — {error}"))?;
    let name = envelope
        .pointer("/data/scan/latest_file")
        .and_then(Value::as_str)
        .map(str::to_string);
    Ok(name.filter(|name| {
        name.starts_with(&format!("{market}_"))
            && name.ends_with(".json")
            && !name.contains(['/', '\\'])
            && !name.contains("..")
    }))
}

fn parse(path: &str, meta: FileMeta, bytes: &[u8]) -> Result<Parsed, String> {
    let document: Value =
        serde_json::from_slice(bytes).map_err(|error| format!("후보 파일 손상 — {error}"))?;
    let Value::Object(mut doc) = document else {
        return Err("후보 파일이 JSON 객체가 아님".into());
    };
    let rows = match doc.remove("candidates") {
        Some(Value::Array(items)) => items
            .into_iter()
            .filter_map(|item| match item {
                Value::Object(row) => {
                    let symbol = row.get("symbol").and_then(Value::as_str)?.to_string();
                    Some((symbol, row))
                }
                _ => None,
            })
            .collect(),
        _ => return Err("후보 파일에 candidates 목록 없음".into()),
    };
    Ok(Parsed {
        path: path.to_string(),
        meta,
        head: doc,
        rows,
    })
}

/// The market's listed scan file, parsed (re-read only when it changed).
fn scan_file(store: &Store, market: &str) -> Result<Arc<Parsed>, (SourceStatus, String)> {
    if market != "KR" {
        return Err((
            SourceStatus::Missing,
            super::briefing::US_SCAN_RETIRED.to_string(),
        ));
    }
    let name = listed_file(store, market)
        .map_err(|reason| (SourceStatus::Unreadable, reason))?
        .ok_or_else(|| {
            (
                SourceStatus::Missing,
                "후보 목록이 가리키는 스캔 파일 없음 — 스캔 후보가 없거나 목록이 아직 만들어지지 않음".to_string(),
            )
        })?;
    let rel = format!("{KR_DIR}/{name}");
    let path = store.instrument().root().join(&rel);
    let slot = &KR;
    let metadata = std::fs::metadata(&path).map_err(|error| {
        (
            SourceStatus::Missing,
            format!("스캔 파일 {rel} 을 찾을 수 없음 — {error}"),
        )
    })?;
    let seen = FileMeta {
        len: metadata.len(),
        modified_us: metadata
            .modified()
            .ok()
            .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|elapsed| i64::try_from(elapsed.as_micros()).ok()),
    };
    if let Some(held) = slot.lock().unwrap_or_else(PoisonError::into_inner).as_ref()
        && held.path == rel
        && held.meta == seen
    {
        return Ok(Arc::clone(held));
    }
    let (meta, bytes) = read_whole(&path).map_err(|error| {
        if is_contention(&error) {
            (
                SourceStatus::Unreadable,
                format!("스캔 파일 {rel} 을 생산자가 쓰는 중 — 잠시 뒤 다시"),
            )
        } else {
            (
                SourceStatus::Unreadable,
                format!("스캔 파일 {rel} 읽기 실패 — {error}"),
            )
        }
    })?;
    let parsed =
        Arc::new(parse(&rel, meta, &bytes).map_err(|reason| (SourceStatus::Unreadable, reason))?);
    *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&parsed));
    Ok(parsed)
}

// ── the model ────────────────────────────────────────────────────────────────

/// `ui.candidate_detail.v1` of one row (module doc).
pub fn read(store: &Store, inst: &Instrument, now_us: i64) -> Answer {
    let market = inst.market;
    let symbol = inst.symbol.as_str();
    let (name, name_blank_reason) = match store.names().resolve(Some(market), symbol) {
        Ok((name, _)) => (Value::String(name), Value::Null),
        Err(reason) => (Value::Null, Value::String(reason)),
    };
    let head = json!({
        "market": market,
        "symbol": symbol,
        "name": name,
        "name_blank_reason": name_blank_reason,
    });
    let parsed = match scan_file(store, market) {
        Ok(parsed) => parsed,
        Err((status, reason)) => {
            let mut data = head;
            data["found"] = json!(false);
            data["blank_reason"] = json!(reason.clone());
            data["scan"] = Value::Null;
            let files = vec![SourceFile {
                name: "candidate_file",
                path: if market == "KR" { KR_DIR } else { US_DIR }.to_string(),
                mtime: None,
                status,
                blank_reason: Some(reason),
            }];
            return Ok((data, files));
        }
    };
    let file = SourceFile {
        name: "candidate_file",
        path: parsed.path.clone(),
        mtime: parsed
            .meta
            .modified_us
            .and_then(crate::legacy_import::py::rfc3339_micros),
        status: SourceStatus::Ok,
        blank_reason: None,
    };
    let mut data = head;
    data["scan"] = scan_head(&parsed.head, &parsed.path, now_us);
    match parsed.rows.get(symbol) {
        None => {
            data["found"] = json!(false);
            data["blank_reason"] = json!(format!("이 스캔({}) 후보에 {symbol} 없음", parsed.path));
        }
        Some(row) => {
            data["found"] = json!(true);
            data["blank_reason"] = Value::Null;
            project(row, market, &mut data);
        }
    }
    reason_scan_cells(&mut data, &parsed.path);
    Ok((data, vec![file]))
}

/// SB-52: why each blank cell of the card is blank. Nothing here is computed but two cells:
/// the emphasis level's distance (needs the level and the scan's `capture_price`) and the
/// scan's expiry verdict (needs a readable `expires_at`); every other cell is the scan file's
/// own value, blank where the producer's row (or the file's head) does not carry it.
fn reason_scan_cells(value: &mut Value, path: &str) {
    if let Some(items) = value.as_array_mut() {
        for item in items {
            reason_scan_cells(item, path);
        }
        return;
    }
    let Some(map) = value.as_object_mut() else {
        return;
    };
    for (key, child) in map.iter_mut() {
        if !key.ends_with("_reason") {
            reason_scan_cells(child, path);
        }
    }
    blank::reason_nulls(value, |key| match key {
        "distance_from_reference_pct" => blank::unjudgeable(
            "강조 레벨 가격 또는 스캔 기준가(capture_price)가 없어 거리를 계산하지 않음",
            "스캔 후보 행 playbook_levels·key_levels·capture_price",
            "값 없음",
        ),
        "expired" => blank::unjudgeable(
            "스캔 파일 머리에 만료 시각(expires_at)이 없거나 RFC 3339 로 읽지 못함",
            "스캔 후보 파일 expires_at",
            "시각 없음",
        ),
        _ => blank::unjudgeable(
            format!("스캔 후보 파일({path})에 {key} 값이 없음 — 생산자가 이 행에 쓰지 않음"),
            "스캔 후보 파일",
            "값 없음",
        ),
    });
}

fn scan_head(doc: &Map<String, Value>, path: &str, now_us: i64) -> Value {
    let evidence = doc.get("scan_run_evidence");
    let expires_at = doc.get("expires_at").and_then(Value::as_str);
    let expired = expires_at
        .and_then(|text| chrono::DateTime::parse_from_rfc3339(text).ok())
        .map(|at| at.timestamp_micros() <= now_us);
    json!({
        "file": path.rsplit('/').next(),
        "scan_mode": doc.get("scan_mode"),
        "trading_date": doc.get("trading_date"),
        "created_at": doc.get("created_at_utc"),
        "expires_at": expires_at,
        "expired": expired,
        "scan_run_id": evidence.and_then(|e| e.get("scan_run_id")),
        "generator_revision": evidence.and_then(|e| e.get("generator_revision")),
    })
}

fn number(value: Option<&Value>) -> Value {
    value
        .filter(|value| value.as_f64().is_some_and(f64::is_finite))
        .cloned()
        .unwrap_or(Value::Null)
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// Every numeric field of an object, kept as the producer wrote it.
fn numeric_fields(value: Option<&Value>) -> Value {
    let Some(object) = value.and_then(Value::as_object) else {
        return Value::Null;
    };
    Value::Object(
        object
            .iter()
            .filter(|(_, v)| v.as_f64().is_some_and(f64::is_finite))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    )
}

/// Engine signals by the producer's suffix grammar (module doc).
fn signals(votes: Option<&Value>) -> Value {
    let mut detected = Vec::new();
    let mut screener_misses = Vec::new();
    let mut not_evaluated = Vec::new();
    let mut stamps = Vec::new();
    let mut evaluated_false = 0usize;
    let mut engines = Vec::new();
    for vote in votes.and_then(Value::as_array).into_iter().flatten() {
        match vote {
            Value::String(code) => {
                if let Some((screener, gate)) = code.split_once("_DIED_AT_") {
                    screener_misses.push(json!({"screener": screener, "gate": gate}));
                } else if code.ends_with("_EVALUATED_FALSE") {
                    evaluated_false += 1;
                } else if let Some(at) = code.find("_NOT_EVALUATED") {
                    let reason = code[at..].split_once(':').map(|(_, reason)| reason);
                    not_evaluated.push(json!({"code": &code[..at], "reason": reason}));
                } else if code.rsplit_once("_ASOF_").is_some_and(|(_, date)| {
                    date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit())
                }) {
                    stamps.push(json!(code));
                } else {
                    detected.push(json!(code));
                }
            }
            Value::Object(engine) => engines.push(json!({
                "engine": engine.get("engine"),
                "family": engine.get("family"),
                "pctile": number(engine.get("pctile")),
                "raw": number(engine.get("raw")),
            })),
            _ => {}
        }
    }
    json!({
        "detected": detected,
        "screener_misses": screener_misses,
        "not_evaluated": not_evaluated,
        "evaluated_false_count": evaluated_false,
        "stamps": stamps,
        "engines": engines,
    })
}

/// The role the entry label waits on (module doc): `RESISTANCE` for a
/// breakout or its retest, `SUPPORT` for a support, reversal or trendline
/// wait; `None` for a label with no price level of its own.
fn waits_on(entry_strategy: &str) -> Option<&'static str> {
    match entry_strategy {
        "BREAKOUT_WAIT" | "RETEST_WAIT" => Some("RESISTANCE"),
        "SUPPORT_WAIT" | "REVERSAL_CONFIRM_WAIT" | "TRENDLINE_WAIT" => Some("SUPPORT"),
        _ => None,
    }
}

fn emphasis(row: &Map<String, Value>) -> Value {
    let entry = row.get("entry_strategy").and_then(Value::as_str);
    let playbook = row.get("scan_strategy").and_then(Value::as_str);
    let Some(entry) = entry else {
        return json!({
            "entry_strategy": null, "role": null, "playbook": playbook, "price": null, "basis": null,
            "blank_reason": "이 후보에는 진입 대기 라벨(entry_strategy)이 없음 — 강조할 레벨을 정하지 않음",
        });
    };
    let Some(role) = waits_on(entry) else {
        return json!({
            "entry_strategy": entry, "role": null, "playbook": playbook, "price": null, "basis": null,
            "blank_reason": "이 진입 대기 라벨은 지지·저항 가격 하나를 기다리지 않음",
        });
    };
    let key = if role == "RESISTANCE" {
        "resistance"
    } else {
        "support"
    };
    let own = playbook
        .and_then(|playbook| row.get("playbook_levels")?.get(playbook)?.get(key))
        .filter(|value| value.as_f64().is_some_and(f64::is_finite));
    let (price, basis) = match own {
        Some(price) => (price.clone(), json!("PLAYBOOK_LEVELS")),
        None => match number(row.get("key_levels").and_then(|levels| levels.get(key))) {
            Value::Null => (Value::Null, Value::Null),
            price => (price, json!("KEY_LEVELS")),
        },
    };
    let reference = number(row.get("capture_price")).as_f64();
    let distance = match (price.as_f64(), reference) {
        (Some(level), Some(reference)) if reference > 0.0 => {
            let pct = (level / reference - 1.0) * 100.0;
            pct.is_finite().then(|| (pct * 100.0).round() / 100.0)
        }
        _ => None,
    };
    json!({
        "entry_strategy": entry,
        "role": role,
        "playbook": playbook,
        "price": price,
        "basis": basis,
        "distance_from_reference_pct": distance,
        "blank_reason": if price.is_null() { json!("스캔이 이 역할의 레벨을 남기지 않음") } else { Value::Null },
    })
}

fn project(row: &Map<String, Value>, market: &str, data: &mut Value) {
    let evidence = row.get("candidate_evidence").and_then(Value::as_object);
    let grade = row
        .get("candidate_grade")
        .and_then(Value::as_object)
        .map(|grade| {
            let contract = grade.get("measurement_contract");
            json!({
                "grade": grade.get("grade"),
                "axes_hit": strings(grade.get("axes_hit")),
                "axes_missing": strings(grade.get("axes_missing")),
                "basis": grade.get("basis"),
                "rule_version": contract.and_then(|c| c.get("rule_version")),
                "measurement": contract.map(|c| json!({
                    "metric": c.get("metric"),
                    "horizon_days": c.get("horizon_days"),
                    "observation_unit": c.get("observation_unit"),
                    "min_observations": c.get("min_observations"),
                    "min_abs_t": c.get("min_abs_t"),
                })),
            })
        });
    let breakdown = row.get("score_breakdown").and_then(Value::as_object).map(|b| {
        json!({
            "playbook": b.get("playbook"),
            "score": number(b.get("score")),
            "axes": b.get("axes").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object).map(|axis| json!({
                "axis": axis.get("axis"),
                "weight": number(axis.get("weight")),
                "score": number(axis.get("score")),
                "state": axis.get("state"),
            })).collect::<Vec<_>>(),
        })
    });
    let supply = evidence
        .and_then(|e| e.get("supply_snapshot"))
        .and_then(Value::as_object)
        .map(|s| {
            json!({
                "data_date": s.get("data_date"),
                "foreign_net_buy": number(s.get("foreign_net_buy")),
                "institution_net_buy": number(s.get("institution_net_buy")),
                "source_unit": s.get("source_unit"),
            })
        });
    let playbook_levels: Map<String, Value> = row
        .get("playbook_levels")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(playbook, levels)| (playbook.clone(), numeric_fields(Some(levels))))
        .collect();
    let set = row.get("scenario_match_set").and_then(Value::as_object);
    let outcomes: Vec<Value> = set
        .and_then(|set| set.get("outcomes"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .map(|o| {
            let predicates = |key: &str| -> Vec<String> {
                o.get(key)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p.get("predicate_id").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect()
            };
            json!({
                "playbook": o.get("playbook"),
                "strategy_id": o.get("strategy_id"),
                "template_id": o.get("template_id"),
                "status": o.get("status"),
                "entry": number(o.get("entry")),
                "stop": number(o.get("stop")),
                "target": number(o.get("target")),
                "rr": number(o.get("rr")),
                "basis": o.get("basis"),
                "stop_floor_source": o.get("stop_floor_source"),
                "legs": o.get("legs").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object).map(|leg| json!({
                    "leg": leg.get("leg"), "entry_price": number(leg.get("entry_price")), "source": leg.get("source"),
                })).collect::<Vec<_>>(),
                "confirmation": predicates("confirmation"),
                "invalidation": predicates("invalidation"),
                "timeout": o.get("timeout").and_then(|t| t.get("predicate_id")),
                "valid_until": o.get("valid_until"),
                "rejection_reason": o.get("rejection_reason"),
                "rejection_evidence": strings(o.get("rejection_evidence")),
            })
        })
        .collect();
    let mut gaps = Vec::new();
    if market == "US" {
        gaps.push(json!({"field": "scenario_match", "reason": "미장 스캔에는 시나리오 정합(플레이북별 진입·손절) 생산자 없음"}));
        gaps.push(json!({"field": "entry_strategy", "reason": "미장 스캔에는 진입 대기 라벨 없음 — 플레이북 점수의 플레이북만"}));
    }
    let object = data.as_object_mut().expect("data is an object");
    object.insert(
        "why".into(),
        json!({
            "rank": row.get("rank"),
            "display_rank": evidence.and_then(|e| e.get("display_rank")),
            "origin": evidence.and_then(|e| e.get("origin")),
            "candidate_types": strings(row.get("candidate_types")),
            "scan_strategy": row.get("scan_strategy"),
            "scan_strategies": strings(row.get("scan_strategies")),
            "allowed_playbooks": strings(row.get("allowed_playbooks")),
            "entry_strategy": row.get("entry_strategy"),
            "style": row.get("style"),
            "thesis_type": row.get("thesis_type"),
            "expected_path": row.get("expected_path"),
            "thesis_state": row.get("thesis_state"),
            "thesis_days_tracked": row.get("thesis_days_tracked"),
            "sector": row.get("sector"),
            "grade": grade,
            "scores": {
                "context": number(row.get("context_score")),
                "swing": number(row.get("swing_context_score")),
                "intraday": number(row.get("intraday_potential_score")),
            },
            "playbook_score": breakdown,
            "family_scores": numeric_fields(row.get("engine_family_scores")),
            "signals": signals(row.get("engine_votes")),
            "approach": {
                "rvol": number(row.get("approach_facts").and_then(|a| a.get("rvol"))),
                "nearest_level_dist_atr": number(row.get("approach_facts").and_then(|a| a.get("nearest_level_dist_atr"))),
                "route": row.get("approach_route"),
            },
            "supply": supply,
            "capture": {
                "price": number(row.get("capture_price")),
                "volume": number(row.get("capture_volume")),
                "atr": number(row.get("atr_at_scan")),
                "market_cap": number(row.get(if market == "KR" { "market_cap_krw" } else { "market_cap_usd" })),
                "market_cap_currency": if market == "KR" { "KRW" } else { "USD" },
                "as_of": evidence.and_then(|e| e.get("pit_cutoff")),
            },
            "activation_required": strings(row.get("activation_required")),
            "risk_flags": strings(row.get("risk_flags")),
            "missing_capabilities": strings(evidence.and_then(|e| e.get("missing_capabilities"))),
        }),
    );
    object.insert(
        "levels".into(),
        json!({
            "key": numeric_fields(row.get("key_levels")),
            "playbook_levels": playbook_levels,
            "do_not_chase_above": number(row.get("do_not_chase_above")),
            "emphasis": emphasis(row),
        }),
    );
    object.insert(
        "scenario_match".into(),
        if set.is_some() || row.get("scenario_gap_reason").is_some() {
            json!({
                "evaluated_playbooks": strings(set.and_then(|s| s.get("evaluated_playbooks"))),
                "outcomes": outcomes,
                "gap_reason": row.get("scenario_gap_reason"),
                "template_id": row.get("scenario_template_id"),
                "invalidation": strings(row.get("invalidation")),
            })
        } else {
            Value::Null
        },
    );
    object.insert("gaps".into(), Value::Array(gaps));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signals_follow_the_producer_suffix_grammar() {
        let votes = json!([
            "POCKET_PIVOT_DETECTED",
            "VCP_EVALUATED_FALSE",
            "FIB_LEVEL_NOT_EVALUATED:UNUSABLE_DAILY_HISTORY",
            "SCREENER_SWING_QUALITY_DIED_AT_VOLUME_DRYUP_PULLBACK",
            "SHORT_SALE_DATA_ASOF_20260923",
            {"engine": "US_MOMENTUM_12_1", "family": "trend", "pctile": 99.7, "raw": 0.18},
        ]);
        let out = signals(Some(&votes));
        assert_eq!(out["detected"], json!(["POCKET_PIVOT_DETECTED"]));
        assert_eq!(out["evaluated_false_count"], 1);
        assert_eq!(out["not_evaluated"][0]["code"], "FIB_LEVEL");
        assert_eq!(out["not_evaluated"][0]["reason"], "UNUSABLE_DAILY_HISTORY");
        assert_eq!(
            out["screener_misses"][0]["screener"],
            "SCREENER_SWING_QUALITY"
        );
        assert_eq!(out["screener_misses"][0]["gate"], "VOLUME_DRYUP_PULLBACK");
        assert_eq!(out["stamps"], json!(["SHORT_SALE_DATA_ASOF_20260923"]));
        assert_eq!(out["engines"][0]["engine"], "US_MOMENTUM_12_1");
    }

    /// The live defect (2026-09-27, 072950 빛샘전자): a breakout wait whose
    /// flat `key_levels.support` (the weekly support 5 750) was the level the
    /// page put first. The emphasis is the scan strategy's own resistance.
    #[test]
    fn a_breakout_wait_emphasises_its_own_resistance_not_the_flat_support() {
        let row = json!({
            "entry_strategy": "BREAKOUT_WAIT",
            "scan_strategy": "SWING_BREAKOUT",
            "capture_price": 14030.0,
            "key_levels": {"support": 5750.0, "resistance": 11180.0},
            "playbook_levels": {"SWING_BREAKOUT": {"support": 5750.0, "resistance": 11180.0},
                                "SWING_PULLBACK_BUY": {"support": 13662.0}},
        });
        let out = emphasis(row.as_object().unwrap());
        assert_eq!(out["role"], "RESISTANCE");
        assert_eq!(out["price"], 11180.0);
        assert_eq!(out["basis"], "PLAYBOOK_LEVELS");
        assert_eq!(out["distance_from_reference_pct"], -20.31);

        let row = json!({
            "entry_strategy": "SUPPORT_WAIT",
            "scan_strategy": "SWING_PULLBACK_BUY",
            "key_levels": {"support": 5750.0},
            "playbook_levels": {"SWING_PULLBACK_BUY": {"support": 13662.0}},
        });
        let out = emphasis(row.as_object().unwrap());
        assert_eq!(out["role"], "SUPPORT");
        assert_eq!(out["price"], 13662.0);
    }
}
