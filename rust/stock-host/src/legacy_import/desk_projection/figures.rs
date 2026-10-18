//! `public_figure_posts` from the verified-post store `data/state/public_figure_posts.sqlite3` and
//! its digest cache `data/state/public_figure_digest_cache/` — the Python
//! `readers._read_public_figure_posts` with what it calls, ported rule for rule: the read-time
//! classification template (`public_figure_feed.interpret_public_figure_post`), the original-text
//! digest projection (identity checks: schema, post id, prompt revision, document fingerprint)
//! and the observed-reaction verdict (`public_figure_digest.interpret_post_reactions`).
//!
//! The store is opened read-only (the Python reader opened it read-write and created its tables:
//! a store without the table reads here as no posts, the same section). A store that cannot be
//! read is `BROKEN` with the reason.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};
use serde_json::{Map, Value, json};

use super::super::py::{py_str, truthy};
use super::files::{FileCache, JsonRead};
use super::pyv::{finite, float_value, get, signed_pct, str_or_empty, utc_instant};

pub const STORE_FILENAME: &str = crate::desk_collect::public_figures::PUBLIC_FIGURE_STORE_FILE;
pub const CACHE_DIRNAME: &str = "public_figure_digest_cache";
const DOC_SCHEMA_VERSION: &str = "public_figure_doc.v2";
const DIGEST_SCHEMA_VERSION: &str = "public_figure_llm_digest.v1";
const DIGEST_PROMPT_REVISION: &str = "public_figure_digest.v1";
const REACTION_SCHEMA_VERSION: &str = "public_figure_reaction.v1";
const REACTION_POLICY_VERSION: &str = "figure-reaction.v1";
const REACTION_ELIGIBLE_DAYS: i64 = 60;

/// `INTRADAY_REACTION_AXES`: (axis, basis, label).
const INTRADAY_AXES: [(&str, &str, &str); 4] = [
    (
        "US2Y",
        "ZT=F 2년물 국채선물 가격 %변화 부호반전 — 수익률 방향 프록시(bp 아님)",
        "미국 2년물",
    ),
    ("DXY", "달러지수 %변화", "달러지수"),
    ("NQ", "나스닥100 선물 %변화", "나스닥"),
    ("USDKRW", "원/달러 환율 %변화(상승=원화 약세)", "원/달러"),
];

/// The store's 100 latest posts (`PublicFigureStore.latest(limit=100)`), or the error name.
pub fn read_posts(path: &Path) -> Result<Vec<Value>, String> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|_| "OperationalError".to_string())?;
    conn.busy_timeout(Duration::from_millis(500))
        .map_err(|_| "OperationalError".to_string())?;
    let mut stmt = match conn.prepare(
        "SELECT payload_json FROM public_figure_posts ORDER BY published_at_utc DESC LIMIT 100",
    ) {
        Ok(stmt) => stmt,
        // The Python store created the table on open: no table is no posts.
        Err(error) if error.to_string().contains("no such table") => return Ok(Vec::new()),
        Err(_) => return Err("OperationalError".to_string()),
    };
    let texts = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<String>>>())
        .map_err(|_| "OperationalError".to_string())?;
    texts
        .iter()
        .map(|text| serde_json::from_str::<Value>(text).map_err(|_| "JSONDecodeError".to_string()))
        .collect()
}

/// `public_figure_feed.interpret_public_figure_post(source)`.
fn interpret_post(source: &Map<String, Value>) -> Map<String, Value> {
    let person = str_or_empty(source.get("person_id")).to_uppercase();
    let title = match source.get("raw_title") {
        Some(value) if truthy(value) => py_str(value),
        _ => str_or_empty(source.get("title")),
    };
    let text = title.to_lowercase();
    let has = |tokens: &[&str]| tokens.iter().any(|token| text.contains(token));
    let value = if person == "FEDERAL_RESERVE_BOARD" {
        let why_entity = "미국 기준금리·달러 유동성의 공식 결정기관이라 한국 성장주와 외국인 수급의 할인율 배경을 바꿀 수 있습니다.";
        if has(&[
            "federal open market committee",
            "fomc",
            "minutes",
            "monetary policy",
            "interest rate",
            "economic outlook",
        ]) {
            json!({
                "category": "MONETARY_POLICY",
                "relevance": "HIGH",
                "why_entity": why_entity,
                "why_selected": "금리 경로와 위원들의 판단 근거를 확인할 수 있는 공식 통화정책 원문입니다.",
                "market_relevance": "미국 2년물·달러·나스닥의 확인 반응을 먼저 보고, 이후 원화와 국내 반도체·성장주의 동행 여부를 확인합니다.",
                "title_ko": "FOMC 의사록·통화정책 판단 근거 공개",
                "takeaway": "정책 결정문 자체가 아니라 당시 위원들이 물가·고용·금리 경로를 어떻게 판단했는지 확인하는 문서입니다. 매파·비둘기파 문구보다 시장금리의 실제 반응을 우선 확인합니다.",
                "transmission_path": "위원 판단 변화 → 미국 2년물·달러 → 나스닥/반도체 → 원·달러와 외국인 수급",
                "positive_case": "2년물과 달러가 함께 하락하면 국내 성장주 할인율 부담 완화 가능성",
                "risk_case": "2년물·달러가 함께 상승하면 원화와 외국인 수급, 고밸류 성장주에 부담",
                "watch_next": ["미국 2년물", "달러지수", "나스닥", "원/달러", "KR 반도체"],
                "decision_use": "CONTEXT_ONLY",
            })
        } else if has(&[
            "enforcement",
            "civil money penalty",
            "termination of enforcement action",
        ]) {
            json!({
                "category": "SUPERVISION_ENFORCEMENT",
                "relevance": "LOW",
                "why_entity": why_entity,
                "why_selected": "개별 금융기관 감독·제재 공지로, 광범위한 시장 브리핑과 직접 관련이 낮습니다.",
                "market_relevance": "대상 금융기관이 등록 종목과 연결되지 않으면 데스크 본문에서 제외합니다.",
                "watch_next": [],
                "decision_use": "CONTEXT_ONLY",
            })
        } else if has(&[
            "approval of application",
            "approves application",
            "application by",
            "bank holding company",
            "merger application",
        ]) {
            json!({
                "category": "BANK_SUPERVISION_CASE",
                "relevance": "LOW",
                "why_entity": why_entity,
                "why_selected": "개별 금융기관의 인가·합병 심사 결과로 거시 통화정책 신호가 아닙니다.",
                "market_relevance": "대상 금융기관이 보유·관심종목과 직접 연결될 때만 개별 이벤트로 봅니다.",
                "title_ko": "개별 금융기관 인가·심사 공지",
                "takeaway": "시장 전체 방향보다 해당 금융기관의 개별 규제 이벤트에 가깝습니다.",
                "transmission_path": "해당 금융기관 승인·심사 → 당사자 자본·사업구조 영향",
                "positive_case": "관심종목과 직접 연결되고 승인 조건이 사업 확장에 유리할 때만 재평가",
                "risk_case": "거시 금리 신호로 확대해석하면 안 됨",
                "watch_next": [],
                "decision_use": "CONTEXT_ONLY",
            })
        } else {
            json!({
                "category": "OFFICIAL_FED_UPDATE",
                "relevance": "MEDIUM",
                "why_entity": why_entity,
                "why_selected": "연준 공식 원문이지만 통화정책 직접성은 제목만으로 확정되지 않습니다.",
                "market_relevance": "금리·달러의 실제 반응이 없으면 단독 매매 근거로 사용하지 않습니다.",
                "title_ko": "연준 공식 일반 공지",
                "takeaway": "제목만으로 통화정책 변화는 확인되지 않았습니다. 원문 범위와 가격 반응을 추가 확인합니다.",
                "transmission_path": "공식 공지 → 정책 직접성 확인 → 금리·달러의 동행 반응 확인",
                "positive_case": "금리·달러 하락이 함께 확인될 때 성장주 부담 완화의 보조 근거",
                "risk_case": "가격 반응이 없거나 개별 감독 사안이면 시장 방향 판단에서 제외",
                "watch_next": ["미국 2년물", "달러지수"],
                "decision_use": "CONTEXT_ONLY",
            })
        }
    } else {
        json!({
            "category": "VERIFIED_OFFICIAL_UPDATE",
            "relevance": "MEDIUM",
            "why_entity": "도메인 소유 또는 상호링크로 검증된 공식 발신자입니다.",
            "why_selected": "시장 관련성은 원문과 연결 자산을 추가 확인해야 합니다.",
            "market_relevance": "가격·수급 확인 전에는 단독 매매 근거로 사용하지 않습니다.",
            "title_ko": "검증된 공식 발신자의 새 공지",
            "takeaway": "원문과 연결 자산을 확인하기 전에는 시장 방향을 확정할 수 없습니다.",
            "transmission_path": "공식 발언·문서 → 연결 산업·자산 확인 → 가격·수급 반응 확인",
            "positive_case": "연결 자산의 가격과 수급이 같은 방향으로 확인될 때 보조 근거",
            "risk_case": "연결 자산이 없거나 가격 반응이 없으면 브리핑 우선순위에서 제외",
            "watch_next": [],
            "decision_use": "CONTEXT_ONLY",
        })
    };
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// `_safe_post_id(post_id)`: a 64-hex identifier (else the cache path raises `ValueError`).
fn safe_post_id(post_id: &str) -> bool {
    post_id.len() == 64
        && post_id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn cache_file(cache_dir: &Path, prefix: &str, post_id: &str) -> PathBuf {
    cache_dir.join(format!("{prefix}{post_id}.json"))
}

/// `read_json_or_none` of a cache file: `Err` where Python raised `ValueError` (bad JSON).
fn read_cache(files: &mut FileCache, path: &Path) -> Result<Option<Value>, ()> {
    match &*files.read(path).1 {
        JsonRead::Missing => Ok(None),
        JsonRead::Loaded(value) => Ok(Some(value.clone())),
        JsonRead::Broken(_) => Err(()),
    }
}

/// `readers._figure_digest_projection(cache_dir, post_id)`.
fn digest_projection(files: &mut FileCache, cache_dir: &Path, post_id: &str) -> Value {
    // An empty or malformed id reads nothing (`_safe_post_id` raises `ValueError`).
    let (doc, raw) = if post_id.is_empty() || !safe_post_id(post_id) {
        (None, None)
    } else {
        let doc = read_cache(files, &cache_file(cache_dir, "doc_", post_id));
        let raw = doc
            .as_ref()
            .ok()
            .map(|_| read_cache(files, &cache_file(cache_dir, "llm_digest_", post_id)));
        match (doc, raw) {
            (Ok(doc), Some(Ok(raw))) => (doc, raw),
            _ => (None, None),
        }
    };
    let doc_record = doc.as_ref().and_then(Value::as_object).filter(|doc| {
        doc.get("schema_version").and_then(Value::as_str) == Some(DOC_SCHEMA_VERSION)
            && doc.get("post_id").and_then(Value::as_str) == Some(post_id)
    });
    if let Some(doc) = doc_record
        && doc.get("status").and_then(Value::as_str) == Some("REJECTED")
    {
        let reason = match doc.get("reject_reason") {
            Some(value) if truthy(value) => py_str(value),
            _ => "사유 미기록".to_string(),
        };
        return json!({"status": "DOC_REJECTED", "reason": format!("원문 수집 불가 — {reason}")});
    }
    let Some(raw) = raw.as_ref().and_then(Value::as_object).filter(|raw| {
        raw.get("schema_version").and_then(Value::as_str) == Some(DIGEST_SCHEMA_VERSION)
            && raw.get("post_id").and_then(Value::as_str) == Some(post_id)
    }) else {
        return json!({
            "status": "PENDING",
            "reason": "원문 AI 해석 대기 — 분석 워커의 로컬 LLM 슬롯이 아직 생산하지 않았습니다",
        });
    };
    if raw.get("prompt_revision").and_then(Value::as_str) != Some(DIGEST_PROMPT_REVISION) {
        return json!({
            "status": "STALE_IDENTITY",
            "reason": "해석 계약(프롬프트)이 갱신돼 재생산 대기 중입니다",
            "model": get(raw, "model"),
            "created_at_utc": get(raw, "created_at_utc"),
        });
    }
    if let Some(doc) = doc_record
        && doc.get("status").and_then(Value::as_str) == Some("FETCHED")
    {
        let expected: String = str_or_empty(doc.get("text_sha256"))
            .chars()
            .take(16)
            .collect();
        if !expected.is_empty()
            && raw.get("source_doc_fingerprint").and_then(Value::as_str) != Some(expected.as_str())
        {
            return json!({
                "status": "STALE_IDENTITY",
                "reason": "원문이 갱신돼 재생산 대기 중입니다",
                "model": get(raw, "model"),
                "created_at_utc": get(raw, "created_at_utc"),
            });
        }
    }
    let digest = raw.get("digest").and_then(Value::as_object);
    if raw.get("status").and_then(Value::as_str) != Some("PRODUCED") || digest.is_none() {
        let reason = match raw.get("reject_reason") {
            Some(value) if truthy(value) => py_str(value),
            _ => "다이제스트 폐기(사유 미기록)".to_string(),
        };
        return json!({
            "status": "REJECTED",
            "reason": reason,
            "model": get(raw, "model"),
            "created_at_utc": get(raw, "created_at_utc"),
        });
    }
    let digest = digest.cloned().unwrap_or_default();
    let key_points = match digest.get("key_points") {
        Some(value) if truthy(value) => value.clone(),
        _ => json!([]),
    };
    json!({
        "status": "PRODUCED",
        "summary": get(&digest, "summary"),
        "key_points": key_points,
        "stance": get(&digest, "stance"),
        "stance_evidence": get(&digest, "stance_evidence"),
        "model": get(raw, "model"),
        "prompt_revision": get(raw, "prompt_revision"),
        "created_at_utc": get(raw, "created_at_utc"),
        "source_truncated": doc_record.map_or(Value::Null, |doc| json!(doc.get("text_truncated").is_some_and(truthy))),
        "source_read_url": doc_record.map_or(Value::Null, |doc| match doc.get("followed_url") {
            Some(value) if truthy(value) => value.clone(),
            _ => get(doc, "source_url"),
        }),
        "authority": "CONTEXT_ONLY",
    })
}

/// `watch_axis_plan(category)` → (intraday axes, KR next-session axis).
fn watch_axis_plan(
    category: Option<&Value>,
) -> (&'static [(&'static str, &'static str, &'static str)], bool) {
    match str_or_empty(category).to_uppercase().as_str() {
        "MONETARY_POLICY" => (&INTRADAY_AXES, true),
        "OFFICIAL_FED_UPDATE" => (&INTRADAY_AXES[..2], false),
        _ => (&[], false),
    }
}

/// `dict(value or {})` (a non-mapping reads as empty).
fn dict_or_empty(value: Option<&Value>) -> Map<String, Value> {
    match value {
        Some(Value::Object(map)) => map.clone(),
        _ => Map::new(),
    }
}

/// `interpret_post_reactions(category, record)`.
fn interpret_reactions(category: Option<&Value>, record: Option<&Map<String, Value>>) -> Value {
    let (axes_plan, want_kr) = watch_axis_plan(category);
    if axes_plan.is_empty() {
        return Value::Null;
    }
    let intraday = dict_or_empty(record.and_then(|r| r.get("intraday")));
    let axes = match intraday.get("axes") {
        Some(Value::Object(map)) => map.clone(),
        _ => Map::new(),
    };
    let point = |axis: &str, window: &str| -> Option<f64> {
        let entry = axes.get(axis)?.as_object()?;
        finite(entry.get("points").and_then(|points| points.get(window)))
    };
    let gaps = dict_or_empty(intraday.get("gaps"));
    let axis_rows: Vec<Value> = axes_plan
        .iter()
        .map(|(axis, basis, label)| {
            let mut row = json!({
                "axis": axis, "label_ko": label,
                "p5": float_value(point(axis, "5")), "p30": float_value(point(axis, "30")),
                "basis": basis, "gap": get(&gaps, axis),
            });
            // The four intraday axes were Yahoo 5-minute bars: a stored value says so.
            if point(axis, "5").is_some() || point(axis, "30").is_some() {
                row["source_note"] = json!(super::macro_release::YAHOO_RETIRED_NOTE);
            }
            row
        })
        .collect();
    let us2y = point("US2Y", "30");
    let dxy = point("DXY", "30");
    let status = match intraday.get("status") {
        Some(value) if truthy(value) => py_str(value),
        _ => "PENDING_WINDOW".to_string(),
    };
    let (code, text) = match (us2y, dxy) {
        (Some(us2y), Some(dxy)) if us2y < 0.0 && dxy < 0.0 => (
            "POSITIVE_CONFIRMED",
            format!(
                "우호 조건 관측 — +30분 미 2년물(프록시) {}·달러지수 {} 동반 하락",
                signed_pct(us2y),
                signed_pct(dxy)
            ),
        ),
        (Some(us2y), Some(dxy)) if us2y > 0.0 && dxy > 0.0 => (
            "RISK_CONFIRMED",
            format!(
                "부담 조건 관측 — +30분 미 2년물(프록시) {}·달러지수 {} 동반 상승",
                signed_pct(us2y),
                signed_pct(dxy)
            ),
        ),
        (Some(us2y), Some(dxy)) => (
            "MIXED",
            format!(
                "혼재 — +30분 미 2년물(프록시) {}·달러지수 {} (동반 방향 아님, 방향 확정 보류)",
                signed_pct(us2y),
                signed_pct(dxy)
            ),
        ),
        _ => match status.as_str() {
            "UNAVAILABLE_HISTORY" | "UNAVAILABLE_SOURCE" => (
                "UNAVAILABLE",
                match intraday.get("reason") {
                    Some(value) if truthy(value) => py_str(value),
                    _ => "반응 관측 불가".to_string(),
                },
            ),
            "PARTIAL" | "T30M_WINDOW_MISSING" | "OBSERVED" => (
                "INCOMPLETE",
                "판정 축(2년물·달러)의 +30분 봉이 결손이라 판정을 보류합니다".to_string(),
            ),
            _ => (
                "PENDING",
                "발표 후 +30분 확인 창 관측 대기 중입니다".to_string(),
            ),
        },
    };
    let kr = if want_kr {
        dict_or_empty(record.and_then(|r| r.get("kr_next_session")))
    } else {
        let mut map = Map::new();
        map.insert("status".into(), json!("NOT_APPLICABLE"));
        map
    };
    json!({
        "confirmation": code,
        "confirmation_ko": text,
        "intraday_status": status,
        "as_of": get(&intraday, "captured_at_utc"),
        "axis_rows": axis_rows,
        "kr_next_session": {
            "status": match kr.get("status") {
                Some(value) if truthy(value) => value.clone(),
                _ => json!("PENDING_SESSION"),
            },
            "rows": match kr.get("rows") {
                Some(value) if truthy(value) => value.clone(),
                _ => json!([]),
            },
            "reason": get(&kr, "reason"),
            "basis": get(&kr, "basis"),
        },
        "policy_version": REACTION_POLICY_VERSION,
    })
}

/// `readers._figure_reaction_projection(cache_dir, post_id, category, published_at_utc, now)`.
fn reaction_projection(
    files: &mut FileCache,
    cache_dir: &Path,
    post_id: &str,
    category: Option<&Value>,
    published_at: Option<&Value>,
    now_us: i64,
) -> Value {
    let (axes, _) = watch_axis_plan(category);
    if axes.is_empty() {
        return Value::Null;
    }
    let raw = if !post_id.is_empty() && safe_post_id(post_id) {
        read_cache(files, &cache_file(cache_dir, "reaction_", post_id)).unwrap_or(None)
    } else {
        None
    };
    let record = raw.as_ref().and_then(Value::as_object).filter(|raw| {
        raw.get("schema_version").and_then(Value::as_str) == Some(REACTION_SCHEMA_VERSION)
    });
    if record.is_none()
        && let Some(published) = utc_instant(published_at)
        && now_us - published > REACTION_ELIGIBLE_DAYS * 86_400 * 1_000_000
    {
        return json!({
            "confirmation": "NOT_COLLECTED",
            "confirmation_ko": format!("관측 창({REACTION_ELIGIBLE_DAYS}일) 밖 발표라 반응을 수집하지 않습니다"),
            "axis_rows": [],
            "kr_next_session": {"status": "NOT_APPLICABLE", "rows": []},
        });
    }
    interpret_reactions(category, record)
}

/// `readers._read_public_figure_posts(state_dir, now)` over the read posts (`None` = no store).
pub fn section(
    posts: Option<&Result<Vec<Value>, String>>,
    files: &mut FileCache,
    state_dir: &Path,
    now_us: i64,
) -> Value {
    let Some(posts) = posts else {
        return json!({
            "schema": "public_figure_posts.v1", "status": "UNAVAILABLE", "as_of": null,
            "rows": [], "error": null, "blank_reason": "검증된 인물·기관 원문 스냅샷 없음",
        });
    };
    let broken = |name: &str| {
        json!({
            "schema": "public_figure_posts.v1", "status": "BROKEN", "as_of": null, "rows": [],
            "error": format!("public figure store unreadable: {name}"), "blank_reason": null,
        })
    };
    let posts = match posts {
        Ok(posts) => posts,
        Err(name) => return broken(name),
    };
    let cache_dir = state_dir.join(CACHE_DIRNAME);
    let mut rows = Vec::with_capacity(posts.len());
    for source in posts {
        let Some(source) = source.as_object() else {
            return broken("TypeError");
        };
        let url = str_or_empty(source.get("source_url"));
        let mut interpretation = match source.get("interpretation") {
            Some(Value::Object(stored)) => stored.clone(),
            _ => Map::new(),
        };
        interpretation.extend(interpret_post(source));
        let post_id = str_or_empty(source.get("post_id"));
        let relevance = str_or_empty(interpretation.get("relevance")).to_uppercase();
        let (original_digest, reaction_reading) = if relevance == "LOW" {
            (Value::Null, Value::Null)
        } else {
            (
                digest_projection(files, &cache_dir, &post_id),
                reaction_projection(
                    files,
                    &cache_dir,
                    &post_id,
                    interpretation.get("category"),
                    source.get("published_at_utc"),
                    now_us,
                ),
            )
        };
        let mapped: Vec<Value> = match source.get("mapped_symbols") {
            Some(Value::Array(symbols)) => {
                symbols.iter().filter(|s| s.is_string()).cloned().collect()
            }
            _ => Vec::new(),
        };
        rows.push(json!({
            "post_id": post_id,
            "person_id": str_or_empty(source.get("person_id")),
            "display_name": str_or_empty(source.get("display_name")),
            "platform": str_or_empty(source.get("platform")),
            "verification": str_or_empty(source.get("verification")),
            "published_at_utc": get(source, "published_at_utc"),
            "collected_at_utc": get(source, "collected_at_utc"),
            "source_url": if url.starts_with("https://") { json!(url) } else { Value::Null },
            "title": str_or_empty(source.get("raw_title")),
            "excerpt": str_or_empty(source.get("raw_excerpt")),
            "mapped_symbols": mapped,
            "interpretation": interpretation,
            "original_digest": original_digest,
            "reaction_reading": reaction_reading,
        }));
    }
    let as_of = rows
        .iter()
        .map(|row| str_or_empty(row.get("collected_at_utc")))
        .max()
        .filter(|text| !text.is_empty());
    let empty = rows.is_empty();
    json!({
        "schema": "public_figure_posts.v1",
        "status": if empty { "EMPTY" } else { "OBSERVED" },
        "as_of": as_of,
        "rows": rows,
        "error": null,
        "blank_reason": if empty { json!("최근 7일 검증 원문 없음") } else { Value::Null },
    })
}
