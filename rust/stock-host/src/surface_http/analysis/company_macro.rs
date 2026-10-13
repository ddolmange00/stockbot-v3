//! Read the exact backend macro review captured with company research.
//! No current-ledger join, LLM call, scoring, candidate selection or writes.
use std::io::{self, Read};
use std::path::Path;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::overview::{reason_each, reason_row, unexplained};
use super::{Instrument, overview::Stored};
use crate::legacy_import::py::{fromisoformat_utc, py_float_repr, rfc3339_micros};
use crate::legacy_import::{FileMeta, SourceStatus};
use crate::surface_http::blank;
use crate::surface_http::envelope::SourceFile;

const MAX_BYTES: u64 = 2 * 1024 * 1024;
const RULE: &str = "company-macro.v1.pit_conditional_review";
mod business;
mod candidate;
mod registration;

// Python's existing receipt contract uses json.dumps(ensure_ascii=False,
// sort_keys=True,separators=(",",":"),allow_nan=False). Integer/float and
// signed zero remain distinct; exponent width and notation follow Python.
fn python_json(value: &Value, out: &mut String) {
    match value {
        Value::Number(n) if n.is_f64() => out.push_str(&py_float_repr(n.as_f64().unwrap())),
        Value::Array(rows) => {
            out.push('[');
            for (i, row) in rows.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                python_json(row, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            out.push('{');
            for (i, (key, item)) in entries.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key).unwrap());
                out.push(':');
                python_json(item, out);
            }
            out.push('}');
        }
        _ => out.push_str(&serde_json::to_string(value).unwrap()),
    }
}

pub(super) fn hash(value: &Value) -> String {
    let mut text = String::new();
    python_json(value, &mut text);
    hex::encode(Sha256::digest(text.as_bytes()))
}

fn nonblank(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.trim().is_empty())
}

fn digest(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn valid_source_state(state: &Value, input: &Value) -> bool {
    if state["schema"] != "macro_source_state.v1" || state["status"] != input["status"] {
        return false;
    }
    match state["status"].as_str() {
        Some("READABLE") => {
            state == &json!({"schema": "macro_source_state.v1", "status": "READABLE"})
        }
        Some("NOT_READY") => {
            state.as_object().is_some_and(|map| map.len() == 4)
                && state["reason"] == "MACRO_LEDGER_MISSING"
                && state["reason"] == input["reason"]
                && matches!(
                    state["path_kind"].as_str(),
                    Some("ABSENT" | "DIRECTORY" | "OTHER")
                )
        }
        Some("BROKEN") => {
            let files = &state["files"];
            state.as_object().is_some_and(|map| map.len() == 4)
                && state["reason"] == input["reason"]
                && files.as_object().is_some_and(|map| {
                    map.len() == 2 && map.contains_key("database") && map.contains_key("wal")
                })
                && files["database"].is_object()
                && ["database", "wal"].iter().all(|key| {
                    let file = &files[key];
                    (*key == "wal" && file.is_null())
                        || (file.as_object().is_some_and(|map| map.len() == 2)
                            && digest(&file["sha256"])
                            && file["size_bytes"].as_u64().is_some())
                })
        }
        _ => false,
    }
}

fn clock(value: &Value) -> Option<i64> {
    value
        .as_str()
        .and_then(fromisoformat_utc)
        .filter(|(_, aware)| *aware)
        .map(|(time, _)| time)
}

// Verify the producer's retained reference capture. This proves neither
// historical availability or the bytes/vectors of the derived retrieval index.
fn valid_knowledge(advice: &Value) -> bool {
    let receipt = &advice["knowledge_input_receipt"];
    let requirement = &advice["knowledge_publication_source_requirement"];
    if receipt.is_null() && requirement.is_null() {
        return true; // Original research without this capture remains original.
    }
    let doc = &receipt["input_document"];
    let (Some(manifest), Some(selected), Some(documents)) = (
        doc["corpus_manifest"].as_array(),
        doc["selected_items"].as_array(),
        doc["selected_source_documents"].as_array(),
    ) else {
        return false;
    };
    let (Some(captured), Some(generated)) = (
        clock(&receipt["captured_at_utc"]),
        clock(&advice["generated_at_utc"]),
    ) else {
        return false;
    };
    if !matches!(
        receipt["schema"].as_str(),
        Some(
            "company_knowledge_input_receipt.v1"
                | "company_knowledge_input_receipt.v2"
                | "company_knowledge_input_receipt.v3"
        )
    ) || receipt["temporal_scope"]
        != "CURRENT_REFERENCE_CAPTURE_NOT_HISTORICAL_COMPANY_CUTOFF_AVAILABILITY"
        || captured > generated
        || receipt["input_document_sha256"] != hash(doc)
        || receipt["corpus_sha256"] != hash(&doc["corpus_manifest"])
        || receipt["input_sha256"] != hash(&doc["selected_items"])
        || receipt["input_sha256"] != advice["research_basis_receipt"]["knowledge_input_sha256"]
        || receipt["source_status"]
            != if manifest.is_empty() {
                "NO_CANONICAL_ITEMS_NOT_A_HEALTH_RECEIPT"
            } else {
                "READABLE_ITEMS"
            }
    {
        return false;
    }
    if receipt["schema"] != "company_knowledge_input_receipt.v3"
        && (doc.get("registration_capture").is_some()
            || receipt.get("registration_input_sha256").is_some()
            || advice["research_basis_receipt"]
                .get("knowledge_registration_sha256")
                .is_some())
    {
        return false;
    }
    let mut sources = std::collections::BTreeMap::new();
    for row in manifest {
        let Some(path) = row["path"].as_str() else {
            return false;
        };
        if row.as_object().is_none_or(|m| m.len() != 4)
            || !digest(&row["raw_sha256"])
            || !digest(&row["typed_sha256"])
            || row["size_bytes"].as_u64().is_none()
            || sources.insert(path, row).is_some()
        {
            return false;
        }
    }
    let mut chosen = std::collections::BTreeMap::new();
    for item in selected {
        let (Some(kind), Some(id)) = (item["kind"].as_str(), item["item_id"].as_str()) else {
            return false;
        };
        let path = format!("{kind}/{id}.json");
        if !sources
            .get(path.as_str())
            .is_some_and(|source| source["typed_sha256"] == hash(item))
            || chosen.insert(path, item).is_some()
        {
            return false;
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    for row in documents {
        let (Some(path), Some(text)) = (row["path"].as_str(), row["document_text"].as_str()) else {
            return false;
        };
        let Some(source) = sources.get(path) else {
            return false;
        };
        if !chosen.contains_key(path)
            || !seen.insert(path)
            || source["raw_sha256"] != hex::encode(Sha256::digest(text.as_bytes()))
            || source["size_bytes"].as_u64() != Some(text.len() as u64)
        {
            return false;
        }
    }
    if seen.len() != chosen.len() {
        return false;
    }
    if matches!(
        receipt["schema"].as_str(),
        Some("company_knowledge_input_receipt.v2" | "company_knowledge_input_receipt.v3")
    ) && (!valid_reference_corpus(doc, selected, &sources, captured)
        || !nonblank(&advice["source_analysis_id"])
        || !clock(&advice["source_pit_cutoff"]).is_some_and(|cutoff| cutoff <= generated)
        || advice["research_basis_receipt"]["source_analysis_id"] != advice["source_analysis_id"]
        || advice["research_basis_receipt"]["source_pit_cutoff"] != advice["source_pit_cutoff"])
    {
        return false;
    }
    if receipt["schema"] == "company_knowledge_input_receipt.v3"
        && !registration::valid(advice, manifest, captured)
    {
        return false;
    }
    let mut header = receipt.as_object().unwrap().clone();
    header.remove("input_document");
    requirement
        == &json!({"schema": "company_knowledge_publication_source.v1",
        "scope": "CANONICAL_REFERENCE_CORPUS_AND_SELECTED_INPUT_NOT_RETRIEVAL_INDEX_OR_WHOLE_GRAPH",
        "status": "REQUIRED_AT_CACHE_WRITE_NOT_A_SUCCESS_OR_AVAILABILITY_RECEIPT",
        "source_receipt": header, "input_document_path": "/knowledge_input_receipt/input_document"})
}

fn valid_reference_corpus(
    doc: &Value,
    selected: &[Value],
    sources: &std::collections::BTreeMap<&str, &Value>,
    captured: i64,
) -> bool {
    let (Some(corpus), Some(originals)) = (
        doc["corpus_items"].as_array(),
        doc["corpus_source_documents"].as_array(),
    ) else {
        return false;
    };
    let mut items = std::collections::BTreeMap::new();
    for item in corpus {
        let (Some(kind), Some(id)) = (item["kind"].as_str(), item["item_id"].as_str()) else {
            return false;
        };
        let path = format!("{kind}/{id}.json");
        if !sources
            .get(path.as_str())
            .is_some_and(|source| source["typed_sha256"] == hash(item))
            || items.insert(id, (path, item)).is_some()
        {
            return false;
        }
    }
    if items.len() != sources.len()
        || selected.iter().any(|item| {
            !items
                .get(item["item_id"].as_str().unwrap_or(""))
                .is_some_and(|(_, original)| *original == item)
        })
    {
        return false;
    }
    let mut seen = std::collections::BTreeSet::new();
    for original in originals {
        let (Some(path), Some(text)) = (
            original["path"].as_str(),
            original["document_text"].as_str(),
        ) else {
            return false;
        };
        let Some(source) = sources.get(path) else {
            return false;
        };
        if !seen.insert(path)
            || source["raw_sha256"] != hex::encode(Sha256::digest(text.as_bytes()))
            || source["size_bytes"].as_u64() != Some(text.len() as u64)
        {
            return false;
        }
    }
    if seen.len() != sources.len() {
        return false;
    }
    let retrieval = &doc["retrieval_receipt"];
    let request = &retrieval["request"];
    let date_policy = request["publication_date_policy"].as_str();
    if (request.get("publication_date_policy").is_some() && date_policy.is_none())
        || !matches!(date_policy, None | Some("UNZONED_DATE_24H_OFFSET_BOUND.v1"))
    {
        return false;
    }
    let Some(as_of) = clock(&request["as_of_utc"]).filter(|time| *time <= captured) else {
        return false;
    };
    let Some(publication_bound) = as_of.checked_add(if date_policy.is_some() {
        86_400_000_000
    } else {
        0
    }) else {
        return false;
    };
    let (Some(decisions), Some(limit), Some(budget), Some(used)) = (
        retrieval["decisions"].as_array(),
        request["limit"].as_i64(),
        request["char_budget"].as_i64(),
        retrieval["used_chars"].as_u64(),
    ) else {
        return false;
    };
    let ids: Vec<_> = selected
        .iter()
        .map(|item| item["item_id"].clone())
        .collect();
    if retrieval["schema"] != "knowledge_retrieval.v1.current_reference_selection"
        || retrieval["temporal_evidence"]
            != "DECLARED_REGISTRATION_AND_PUBLICATION_DATE_NOT_HISTORICAL_AVAILABILITY"
        || retrieval["selected_item_ids"] != json!(ids)
        || selected.len() as u64 > limit.max(0) as u64
        || used > budget.max(0) as u64
        || !matches!(
            retrieval["ranking_status"].as_str(),
            Some("RECENCY" | "RANKED" | "RECENCY_AFTER_ERROR")
        )
        || !retrieval["rankings"].is_array()
    {
        return false;
    }
    let mut described = std::collections::BTreeSet::new();
    let mut selected_count = 0;
    let mut selected_cost = 0;
    for row in decisions {
        let Some(id) = row["item_id"].as_str() else {
            return false;
        };
        let Some((path, item)) = items.get(id) else {
            return false;
        };
        let (Some(title), Some(content)) = (item["title"].as_str(), item["content"].as_str())
        else {
            return false;
        };
        let cost = (title.chars().count() + content.chars().count()) as u64;
        if !described.insert(id)
            || row["path"] != *path
            || row["char_cost"].as_u64() != Some(cost)
            || !matches!(
                row["status"].as_str(),
                Some(
                    "SELECTED"
                        | "KIND_FILTER"
                        | "METADATA_FILTER"
                        | "REGISTRATION_CLOCK_UNKNOWN"
                        | "REGISTERED_AFTER_REFERENCE_CLOCK"
                        | "PUBLICATION_DATE_UNKNOWN"
                        | "PUBLICATION_DATE_AFTER_REFERENCE_DAY"
                        | "PUBLICATION_DATE_DEFINITELY_AFTER_REFERENCE_CLOCK"
                        | "INJECTION_REJECTED"
                        | "STRATEGY_NOTE_CAP"
                        | "TOP_N_LIMIT"
                        | "CHAR_BUDGET"
                )
            )
        {
            return false;
        }
        let is_selected = selected.iter().any(|value| value["item_id"] == id);
        if is_selected != (row["status"] == "SELECTED") {
            return false;
        }
        if is_selected {
            if !clock(&item["registered_at"]).is_some_and(|registered| registered <= as_of)
                || row["rank"].as_u64().is_none_or(|rank| rank == 0)
                || (!item["published_date"].is_null()
                    && !item["published_date"].as_str().is_some_and(|day| {
                        day.len() == 10
                            && clock(&json!(format!("{day}T00:00:00Z")))
                                .is_some_and(|published| published <= publication_bound)
                    }))
            {
                return false;
            }
            selected_count += 1;
            selected_cost += cost;
        }
    }
    described.len() == items.len() && selected_count == selected.len() && selected_cost == used
}

fn reference_selection(advice: &Value) -> Value {
    if !matches!(
        advice["knowledge_input_receipt"]["schema"].as_str(),
        Some("company_knowledge_input_receipt.v2" | "company_knowledge_input_receipt.v3")
    ) {
        return Value::Null;
    }
    let doc = &advice["knowledge_input_receipt"]["input_document"];
    let retrieval = &doc["retrieval_receipt"];
    let ranks = retrieval["rankings"].as_array().unwrap();
    let degraded = ranks
        .iter()
        .filter(|group| group["status"] == "ERROR" || !group["embedding_error_type"].is_null())
        .count();
    let mut excluded = std::collections::BTreeMap::<&str, usize>::new();
    for row in retrieval["decisions"].as_array().unwrap() {
        let reason = row["status"].as_str().unwrap();
        if reason != "SELECTED" {
            *excluded.entry(reason).or_default() += 1;
        }
    }
    let mut result = json!({"schema": "ui.company_reference_selection.v1", "scope": "CURRENT_EXPLANATORY_REFERENCES_NOT_STOCK_CANDIDATES",
        "source_analysis_id": advice["source_analysis_id"], "research_generated_at_utc": advice["generated_at_utc"],
        "source_status": advice["knowledge_input_receipt"]["source_status"],
        "publication_date_policy": retrieval["request"].get("publication_date_policy").cloned().unwrap_or(json!("LEGACY_UTC_REFERENCE_DAY")),
        "temporal_evidence": retrieval["temporal_evidence"], "reference_as_of_utc": retrieval["request"]["as_of_utc"],
        "company_cutoff": advice["source_pit_cutoff"], "corpus_count": doc["corpus_items"].as_array().unwrap().len(),
        "selected_count": doc["selected_items"].as_array().unwrap().len(), "excluded_reasons": excluded,
        "ranking_status": retrieval["ranking_status"], "ranking_group_count": ranks.len(), "degraded_group_count": degraded,
        "index_error_type": retrieval["index_error_type"]});
    if advice["knowledge_input_receipt"]["schema"] == "company_knowledge_input_receipt.v3" {
        result["registration"] = registration::summary(
            &doc["registration_capture"],
            doc["selected_items"].as_array().unwrap(),
        );
        reason_row(&mut result["registration"], |_, key| {
            unexplained("참고자료 등록 대조", key)
        });
    }
    // The retrieval receipt (`company_knowledge_input_receipt.v2/.v3`): an index error type only
    // when the reference index failed.
    reason_row(&mut result, |_, key| match key {
        "index_error_type" => blank::not_applicable("참고자료 색인 오류 없음 — 오류 유형 칸 비움"),
        _ => blank::unjudgeable(
            "참고자료 검색 영수증에 이 칸 없음",
            "company_knowledge_input_receipt 검색 영수증",
            "칸 없음",
        ),
    });
    result
}

/// Why a cell of the captured macro review is blank (`company_macro_context.v1`,
/// `company_macro_context.py` `build_company_macro_context`, its `macro_economic_reading.v1`,
/// labor context and `macro_reaction_validation.v1`): a reason slot is empty where its row was
/// observed or verified, a labor component without an observation states why, a factor
/// without a declared expiry has no invalidation instant. The candidate review is reasoned by
/// its own projection ([`candidate::projection`]).
fn reason_review(review: &mut Value) {
    if let Some(factors) = review.get_mut("factors").and_then(Value::as_array_mut) {
        for factor in factors {
            reason_factor(factor);
        }
    }
    if let Some(paths) = review
        .get_mut("conditional_paths")
        .and_then(Value::as_array_mut)
    {
        for path in paths {
            if let Some(conditions) = path.get_mut("observed_conditions") {
                reason_row(conditions, |_, _| {
                    blank::unjudgeable(
                        "이 조건을 판정할 관측이 없음 — 해당 지표·반응 관측 없음",
                        "매크로 관측 조건",
                        "관측 없음",
                    )
                });
            }
            reason_row(path, |_, key| unexplained("매크로 조건부 경로", key));
        }
    }
    if let Some(excluded) = review.get_mut("excluded_events") {
        reason_each(excluded, |row, key| {
            let why = row
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("사유 칸 없음");
            match key {
                "event_id" => blank::unjudgeable(
                    format!("제외된 사건({why}) — 사건 id 를 읽지 못함"),
                    "매크로 사건 원장",
                    "id 없음",
                ),
                _ => unexplained("매크로 제외 사건", key),
            }
        });
    }
    if let Some(comparison) = review.pointer_mut("/company_inputs/business_comparison") {
        business::reason_document(comparison);
    }
    reason_row(review, |row, key| {
        let status = row
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match key {
            "reason" if status != "NOT_READY" => {
                blank::not_applicable(format!("검토 입력 관측됨({status}) — 미검토 사유 없음"))
            }
            "source" => blank::unjudgeable(
                "매크로 입력 영수증에 원천(source) 표기 없음",
                "company_macro_inputs",
                "표기 없음",
            ),
            _ => unexplained("매크로 검토", key),
        }
    });
}

/// [`reason_review`] of one selected factor: its economic reading, the labor components it
/// read, its reaction windows and its expiry.
fn reason_factor(factor: &mut Value) {
    if let Some(reading) = factor.get_mut("economic_reading") {
        if let Some(observation) = reading.get_mut("observation") {
            reason_row(observation, |row, key| {
                let why = row
                    .get("previous_unavailable_reason")
                    .and_then(Value::as_str);
                match (key, why) {
                    (
                        "previous_current_series" | "change_from_previous" | "previous_period",
                        Some(why),
                    ) => blank::unjudgeable(
                        format!("직전 기간 값 없음 — {why}"),
                        "공식 현재 계열 직전 기간",
                        "값 없음",
                    ),
                    (
                        "previous_current_series" | "change_from_previous" | "previous_period",
                        None,
                    ) => blank::unjudgeable(
                        "수집본에 직전 기간 현재 계열 값 없음 — 변화 산출 안 함",
                        "공식 현재 계열 직전 기간",
                        "값 없음",
                    ),
                    _ => unexplained("매크로 관측값", key),
                }
            });
        }
        if let Some(components) = reading.pointer_mut("/labor_context/components") {
            reason_each(components, |row, key| {
                match (key, row.get("reason").and_then(Value::as_str)) {
                    ("observation", Some(why)) => blank::not_ready(why, None, None, ""),
                    _ => unexplained("고용 구성 지표", key),
                }
            });
        }
        if let Some(components) = reading
            .pointer_mut("/source_receipt/labor_components/components")
            .and_then(Value::as_array_mut)
        {
            for component in components {
                for side in ["current", "previous"] {
                    if let Some(point) = component.get_mut(side) {
                        reason_row(point, |_, key| match key {
                            "value" => blank::unjudgeable(
                                "BLS 수집 영수증에 이 지표·기간 값 없음",
                                "BLS 공개 API 수집본",
                                "값 없음",
                            ),
                            _ => unexplained("고용 구성 수집 영수증", key),
                        });
                    }
                }
            }
        }
        reason_row(reading, |row, key| {
            match (key, row.get("status").and_then(Value::as_str)) {
                ("reason", Some("OBSERVED_FACTOR")) => {
                    blank::not_applicable("관측된 요인(OBSERVED_FACTOR) — 미관측 사유 없음")
                }
                _ => unexplained("매크로 경제 판독", key),
            }
        });
    }
    if let Some(axes) = factor
        .pointer_mut("/reaction/reaction_validation/axes")
        .and_then(Value::as_array_mut)
    {
        for axis in axes {
            if let Some(windows) = axis.get_mut("windows") {
                reason_each(windows, window_reason);
            }
            reason_row(axis, |_, key| match key {
                "measurement" => blank::not_applicable("지원 안 하는 반응 축 — 측정 정의 없음"),
                _ => blank::unjudgeable(
                    "반응 원천 영수증에 이 값 없음",
                    "반응 측정 영수증",
                    "값 없음",
                ),
            });
        }
    }
    reason_row(factor, |row, key| {
        match (key, row.get("condition_validity").and_then(Value::as_str)) {
            ("invalidates_at", Some("NO_DECLARED_EXPIRY")) => {
                blank::not_applicable("만료 선언 없음(NO_DECLARED_EXPIRY) — 무효화 시각 없음")
            }
            _ => unexplained("매크로 요인", key),
        }
    });
}

/// Why a reaction window cell is blank (`macro_interpretation.py`): a verified window has no
/// reason; an unverified one has no value and says why (`reason` / `reason_label`).
fn window_reason(row: &serde_json::Map<String, Value>, key: &str) -> Value {
    let status = row
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let why = row
        .get("reason_label")
        .and_then(Value::as_str)
        .or_else(|| row.get("reason").and_then(Value::as_str));
    match (key, why) {
        ("reason" | "reason_label", _)
            if matches!(status, "VERIFIED_RECEIPT" | "RECORDED_LEGACY") =>
        {
            blank::not_applicable(format!(
                "측정 영수증 대조 완료({status}) — 미검증 사유 없음"
            ))
        }
        ("value", Some(why)) => blank::unjudgeable(
            format!("반응 창 미검증 — {why}"),
            "반응 측정 영수증",
            "미검증",
        ),
        ("raw_value" | "bar_end_epoch" | "endpoint_close", _) => blank::unjudgeable(
            "반응 원천 영수증의 이 창에 이 값 없음",
            "반응 측정 영수증",
            "값 없음",
        ),
        ("reason_label", _) => blank::unjudgeable(
            "미검증 사유 코드에 설명 문장 없음",
            "반응 측정 영수증",
            "설명 없음",
        ),
        _ => unexplained("반응 창", key),
    }
}

fn captured(advice: &Value, inst: &Instrument) -> Result<(), &'static str> {
    if advice["schema_version"] != "company_research_advice.v1"
        || advice["market"] != inst.market
        || advice["symbol"] != inst.symbol
        || advice["execution_authority"] != "RESEARCH_ONLY"
        || advice["eligible_for_live"] != false
        || advice["order_calls"].as_u64() != Some(0)
    {
        return Err("연구의 종목·판본·권한이 맞지 않습니다");
    }
    let receipt = &advice["research_basis_receipt"];
    let review = &advice["macro_review"];
    if !receipt.is_object()
        || !review.is_object()
        || receipt["schema"] != "company_research_basis.v1"
        || review["schema"] != "company_macro_context.v1"
        || review["rule_version"] != RULE
        || review["authority"] != "EXPLANATION_ONLY"
        || review["trade_weight"].as_u64() != Some(0)
    {
        return Err("지원하는 매크로 수집 판본·연구 전용 권한이 필요합니다");
    }
    for key in [
        "source_analysis_id",
        "source_analysis_revision",
        "source_pit_cutoff",
        "evidence_set_id",
        "knowledge_fingerprint",
        "macro_rule_version",
        "prompt_revision",
    ] {
        if !nonblank(&receipt[key]) {
            return Err("연구 기준 영수증에 필수 출처가 없습니다");
        }
    }
    for key in [
        "analysis_document_sha256",
        "macro_review_sha256",
        "macro_input_sha256",
        "knowledge_input_sha256",
    ] {
        if !digest(&receipt[key]) {
            return Err("연구 기준 영수증의 지문이 손상됐습니다");
        }
    }
    if advice["research_basis_fingerprint"] != hash(receipt)
        || receipt["macro_review_sha256"] != hash(review)
    {
        return Err("당시 연구의 기준·매크로 내용 지문이 일치하지 않습니다");
    }
    for key in [
        "source_analysis_id",
        "source_analysis_revision",
        "source_pit_cutoff",
        "knowledge_fingerprint",
    ] {
        if receipt[key] != advice[key] {
            return Err("연구와 매크로의 원 분석 판본이 다릅니다");
        }
    }
    for (left, right) in [
        ("analysis_id", "source_analysis_id"),
        ("pit_cutoff", "source_pit_cutoff"),
        ("evidence_set_id", "evidence_set_id"),
        ("company_document_sha256", "analysis_document_sha256"),
        ("rule_version", "macro_rule_version"),
        ("input_sha256", "macro_input_sha256"),
    ] {
        if review[left] != receipt[right] {
            return Err("매크로 설명의 원 입력 계보가 다릅니다");
        }
    }
    if review["subject"]["market"] != inst.market || review["subject"]["symbol"] != inst.symbol {
        return Err("매크로 설명의 대상 기업이 다릅니다");
    }
    let cutoff = clock(&receipt["source_pit_cutoff"]).ok_or("연구 기준시점이 잘못됐습니다")?;
    if let Some(snapshot) = advice.get("macro_input_receipt") {
        let input = &snapshot["input_document"];
        let input_hash = hash(input);
        if !input.is_object()
            || input["schema"] != "company_macro_inputs.v1"
            || clock(&input["pit_cutoff"]) != Some(cutoff)
            || receipt["macro_input_sha256"] != input_hash
            || snapshot
                != &json!({"schema": "company_macro_input_receipt.v1",
                "status": "CAPTURED_TYPED_FOLD_NOT_RAW_LEDGER_BYTES_OR_COMMIT_AVAILABILITY",
                "input_sha256": input_hash, "input_document_sha256": input_hash, "input_document": input})
        {
            return Err("당시 매크로 전체 입력·기준·지문이 일치하지 않습니다");
        }
    }
    if let Some(requirement) = advice.get("macro_publication_source_requirement") {
        let snapshot = advice
            .get("macro_input_receipt")
            .ok_or("매크로 게시 조건의 원 입력이 없습니다")?;
        let mut source = snapshot
            .as_object()
            .ok_or("매크로 원 입력 영수증이 객체가 아닙니다")?
            .clone();
        source.remove("input_document");
        let mut expected = json!({"schema": "company_macro_publication_source.v1",
            "scope": "READABLE_MACRO_PIT_FOLD_ONLY_NOT_WHOLE_INPUT_GRAPH",
            "status": "REQUIRED_AT_CACHE_WRITE_NOT_A_SUCCESS_OR_AVAILABILITY_RECEIPT",
            "source_receipt": source, "input_document_path": "/macro_input_receipt/input_document"});
        if requirement["schema"] == "company_macro_publication_source.v2" {
            if !valid_source_state(&requirement["source_state"], &snapshot["input_document"]) {
                return Err("매크로 원천 상태·지문 조건이 잘못됐습니다");
            }
            expected["schema"] = json!("company_macro_publication_source.v2");
            expected["scope"] =
                json!("MACRO_PIT_INPUT_AND_COOPERATING_SOURCE_STATE_NOT_WHOLE_INPUT_GRAPH");
            expected["source_state"] = requirement["source_state"].clone();
        } else if snapshot["input_document"]["status"] != "READABLE" {
            return Err("구 매크로 게시 조건은 읽을 수 있는 원천만 지원합니다");
        }
        if requirement != &expected {
            return Err("매크로 게시 조건과 당시 원 입력이 다릅니다");
        }
    }
    if clock(&advice["generated_at_utc"]).is_none_or(|time| time < cutoff) {
        return Err("연구 생성시각이 없거나 기준시점 이전입니다");
    }
    let facts = &advice["fact_sheet"];
    if !facts.is_object() || !nonblank(&advice["model"]) || !nonblank(&advice["decision_packet_id"])
    {
        return Err("당시 연구 사실·모델·패킷 출처가 없습니다");
    }
    for (left, right) in [
        ("analysis_id", "source_analysis_id"),
        ("revision", "source_analysis_revision"),
        ("pit_cutoff", "source_pit_cutoff"),
        ("evidence_set_id", "evidence_set_id"),
    ] {
        if facts["analysis_lineage"][left] != receipt[right] {
            return Err("당시 연구 사실의 계보가 다릅니다");
        }
    }
    let expected = format!(
        "{}|{}|{}|{}",
        receipt["prompt_revision"].as_str().unwrap(),
        advice["model"].as_str().unwrap(),
        receipt["knowledge_fingerprint"].as_str().unwrap(),
        hash(facts)
    );
    if advice["source_fingerprint"] != expected {
        return Err("당시 연구 사실의 내용 지문이 다릅니다");
    }
    if let Some(doc) = review["company_inputs"].get("business_comparison")
        && !business::valid(doc, receipt, inst.market, &inst.symbol)
    {
        return Err("사업 구성 비교의 원입력·계정/차원·산술·분모가 맞지 않습니다");
    }
    if let Some(doc) = review.get("candidate_review")
        && !candidate::valid(doc, receipt, inst.market, &inst.symbol)
    {
        return Err("원 후보의 입력·판본·시각·조건·가격거리 영수증이 맞지 않습니다");
    }
    Ok(())
}

fn empty(status: &str, reason: &str) -> Value {
    json!({"schema": "ui.company_macro_review.v1", "status": status, "blank_reason": reason,
        "source_analysis_id": null, "source_analysis_revision": null, "source_pit_cutoff": null,
        "generated_at_utc": null, "decision_packet_id": null, "research_basis_receipt": null,
        "matches_current_deep_analysis": null, "macro_review": null})
}

pub(super) fn project(advice: &Value, inst: &Instrument, current: &Stored) -> Value {
    if advice["schema_version"] != "company_research_advice.v1"
        || advice["market"] != inst.market
        || advice["symbol"] != inst.symbol
        || advice["execution_authority"] != "RESEARCH_ONLY"
        || advice["eligible_for_live"] != false
        || advice["order_calls"].as_u64() != Some(0)
    {
        return empty("NOT_READY", "연구의 종목·판본·권한이 맞지 않습니다");
    }
    if !valid_knowledge(advice) {
        return empty(
            "NOT_READY",
            "당시 참고자료 원문·선택 입력 영수증이 맞지 않습니다",
        );
    }
    if advice.get("macro_review").is_none_or(Value::is_null) {
        let mut result = empty(
            "NOT_CAPTURED",
            "이 연구에는 당시 매크로 입력이 저장되지 않았습니다",
        );
        let references = reference_selection(advice);
        if !references.is_null() {
            result["reference_selection"] = references;
        }
        return result;
    }
    if let Err(reason) = captured(advice, inst) {
        return empty("NOT_READY", reason);
    }
    let receipt = &advice["research_basis_receipt"];
    // Compared only with a current analysis this read loaded (the research history view passes
    // none: it shows the capture, never a comparison — `research_history.rs` says so).
    let same_why = match current {
        Stored::Unreadable(why) => blank::unjudgeable(
            format!("현재 종목분석을 읽을 수 없음 — {why}"),
            "company_analysis",
            "읽기 실패",
        ),
        _ => blank::not_applicable(
            "현재 저장된 종목분석이 없는 읽기 — 당시 연구 입력을 현재 심층 분석과 대조하지 않음",
        ),
    };
    let same = match current {
        Stored::Loaded(doc) => {
            let mut original = doc.clone();
            original.remove("_source_document_sha256");
            Some(
                doc.get("analysis_id") == receipt.get("source_analysis_id")
                    && doc.get("revision") == receipt.get("source_analysis_revision")
                    && doc.get("pit_cutoff") == receipt.get("source_pit_cutoff")
                    && doc.get("evidence").and_then(|v| v.get("evidence_set_id"))
                        == receipt.get("evidence_set_id")
                    && receipt["analysis_document_sha256"] == hash(&Value::Object(original)),
            )
        }
        _ => None,
    };
    let mut result = json!({"schema": "ui.company_macro_review.v1", "status": "CAPTURED_RESEARCH_INPUT", "blank_reason": null,
        "source_analysis_id": advice["source_analysis_id"], "source_analysis_revision": advice["source_analysis_revision"],
        "source_pit_cutoff": advice["source_pit_cutoff"], "generated_at_utc": advice["generated_at_utc"],
        "decision_packet_id": advice["decision_packet_id"], "research_basis_receipt": receipt,
        "matches_current_deep_analysis": same, "macro_review": advice["macro_review"]});
    let references = reference_selection(advice);
    if !references.is_null() {
        result["reference_selection"] = references;
    }
    if let Some(doc) = advice["macro_review"]["company_inputs"].get("business_comparison") {
        result["business_comparison"] = business::projection(doc);
    }
    if let Some(doc) = advice["macro_review"].get("candidate_review") {
        result["macro_review"]["candidate_review"] = candidate::projection(doc);
    }
    reason_review(&mut result["macro_review"]);
    blank::reason_nulls(&mut result, |key| match key {
        "matches_current_deep_analysis" => same_why.clone(),
        _ => unexplained("매크로 검토 머리", key),
    });
    result
}

/// Bounded read of the producer's existing per-symbol cache, attributed to the opened file.
pub(super) fn read(root: &Path, inst: &Instrument, current: &Stored) -> (Value, SourceFile) {
    let relative = format!(
        "data/state/company_research_advice/{}_{}.json",
        inst.market, inst.symbol
    );
    let load = || -> io::Result<(FileMeta, Vec<u8>)> {
        let file = std::fs::File::open(root.join(&relative))?;
        let metadata = file.metadata()?;
        if metadata.is_dir() || metadata.len() > MAX_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "연구 캐시의 크기·형식이 잘못됐습니다",
            ));
        }
        let meta = FileMeta::of(&metadata);
        let mut bytes = Vec::with_capacity(meta.len as usize);
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "연구 캐시 크기 초과",
            ));
        }
        Ok((meta, bytes))
    };
    let (value, status, reason, mtime) = match load() {
        Ok((meta, bytes)) => {
            let value = match serde_json::from_slice::<Value>(&bytes) {
                Ok(advice) => project(&advice, inst, current),
                Err(_) => empty("NOT_READY", "연구 캐시를 JSON으로 읽을 수 없습니다"),
            };
            let bad = value["status"] == "NOT_READY";
            let reason = value["blank_reason"].as_str().map(str::to_string);
            (
                value,
                if bad {
                    SourceStatus::Unreadable
                } else {
                    SourceStatus::Ok
                },
                reason,
                meta.modified_us.and_then(rfc3339_micros),
            )
        }
        Err(error) => {
            let missing = error.kind() == io::ErrorKind::NotFound;
            let reason = if missing {
                "이 종목의 연구 캐시가 아직 없습니다".to_string()
            } else {
                format!("연구 캐시를 읽을 수 없습니다 — {error}")
            };
            (
                empty(
                    if missing {
                        "NOT_GENERATED"
                    } else {
                        "NOT_READY"
                    },
                    &reason,
                ),
                if missing {
                    SourceStatus::Missing
                } else {
                    SourceStatus::Unreadable
                },
                Some(reason),
                None,
            )
        }
    };
    (
        value,
        SourceFile {
            name: "company_research_advice",
            path: relative,
            mtime,
            status,
            blank_reason: reason,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    // The projection carries the producer's values unchanged and adds `*_blank_reason` beside
    // its blanks (SB-52): the documents compare without those keys.
    use crate::surface_http::analysis::overview::bare;

    fn fixture() -> Value {
        serde_json::from_str(include_str!(
            "../../../tests/fixtures/analysis/sources/company_macro_research_cases.json"
        ))
        .unwrap()
    }

    fn inst() -> Instrument {
        Instrument {
            market: "US",
            symbol: "FIX".into(),
        }
    }

    #[test]
    fn candidate_conditions_replay_actual_python_producers_and_refuse_resigned_wrong_distance() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/analysis/sources/company_candidate_research_cases.json"
        ))
        .unwrap();
        let inst = Instrument {
            market: "KR",
            symbol: "005930".into(),
        };
        for case in fixture["cases"].as_array().unwrap() {
            let advice = &case["research_document"];
            let out = project(advice, &inst, &Stored::Missing);
            if std::env::var_os("STOCKBOT_CANDIDATE_SURFACE_STDOUT").is_some() {
                println!(
                    "SB6_CANDIDATE_SURFACE {}",
                    json!({"name": case["name"], "surface_document": out})
                );
            }
            assert_eq!(
                out["status"], "CAPTURED_RESEARCH_INPUT",
                "{}: {}",
                case["name"], out["blank_reason"]
            );
            let shown = &out["macro_review"]["candidate_review"];
            let original = &advice["macro_review"]["candidate_review"];
            assert_eq!(shown, &candidate::projection(original));
            assert!(shown.get("source_inputs").is_none());
            if case["name"] == "observed" {
                assert!(
                    (shown["outcomes"][0]["price_distance_pct"].as_f64().unwrap() - 10.0).abs()
                        < 1e-12
                );
                assert_eq!(
                    bare(&shown["outcomes"][0]["scenario"]),
                    bare(&original["outcomes"][0]["scenario"])
                );
                let mut corrupt = advice.clone();
                corrupt["macro_review"]["candidate_review"]["outcomes"][0]["price_distance_pct"] =
                    json!(0.0);
                corrupt["research_basis_receipt"]["macro_review_sha256"] =
                    json!(hash(&corrupt["macro_review"]));
                corrupt["research_basis_fingerprint"] =
                    json!(hash(&corrupt["research_basis_receipt"]));
                assert_eq!(
                    project(&corrupt, &inst, &Stored::Missing)["status"],
                    "NOT_READY"
                );
            }
        }
    }

    #[test]
    fn v18_projected_facts_keep_full_business_input_and_export_the_actual_surface() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/analysis/sources/company_business_surface_case.json"
        ))
        .unwrap();
        let out = project(&fixture["research_document"], &inst(), &Stored::Missing);
        assert_eq!(
            out["status"], "CAPTURED_RESEARCH_INPUT",
            "{}",
            out["blank_reason"]
        );
        assert_eq!(
            bare(&out["macro_review"]),
            bare(&fixture["research_document"]["macro_review"])
        );
        assert_eq!(out["business_comparison"]["rows"][0]["yoy_pct"], 20.0);
        assert_eq!(
            out["business_comparison"]["rows"][0]["current_records"][0]["context_id"],
            "C1"
        );
        if let Some(expected) = fixture.get("surface_document") {
            assert_eq!(bare(&out), bare(expected));
        }
        // Explicit fixture capture only; ordinary tests neither publish nor write anything.
        if std::env::var_os("STOCKBOT_BUSINESS_SURFACE_STDOUT").is_some() {
            println!("SB6_BUSINESS_SURFACE={out}");
        }
    }

    #[test]
    fn actual_business_input_is_retained_in_research_without_current_source_join_or_trade_rights() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/analysis/sources/company_business_comparison_case.json"
        ))
        .unwrap();
        let out = project(&fixture["research_document"], &inst(), &Stored::Missing);
        assert_eq!(out["status"], "CAPTURED_RESEARCH_INPUT", "{out}");
        assert_eq!(
            bare(&out["macro_review"]["company_inputs"]["business_comparison"]),
            bare(&fixture["comparison"])
        );
        assert_eq!(
            out["macro_review"]["candidate_status"],
            "NOT_EVALUATED_STRATEGY_JOIN_REQUIRED"
        );
        assert_eq!(
            out["macro_review"]["company_effect_status"],
            "NOT_EVALUATED_EXPOSURES_REQUIRED"
        );
        assert_eq!(out["macro_review"]["trade_weight"], 0);
        assert_eq!(out["matches_current_deep_analysis"], Value::Null);
        assert!(!out.to_string().contains("knowledge_input_receipt"));
    }

    #[test]
    fn retained_registration_v3_matches_actual_producer_and_rejects_rehashed_false_links() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/analysis/sources/company_macro_knowledge_registration_case.json"
        )).unwrap();
        let inst = crate::surface_http::analysis::instrument(Some("KR"), Some("005930")).unwrap();
        let original = &fixture["research_document"];
        let out = project(original, &inst, &Stored::Missing);
        assert_eq!(out["status"], "CAPTURED_RESEARCH_INPUT", "{out}");
        assert_eq!(bare(&out), bare(&fixture["surface_document"]));
        let registration = &out["reference_selection"]["registration"];
        assert_eq!(registration["matched_count"], 1);
        assert_eq!(registration["unconfirmed_count"], 3);
        assert_eq!(registration["selected_unconfirmed_count"], 2);
        let public = out.to_string();
        assert!(
            !public.contains("latest_events")
                && !public.contains("registration_capture")
                && !public.contains("preparations")
        );
        let mut no_macro = original.clone();
        no_macro.as_object_mut().unwrap().remove("macro_review");
        let missing = project(&no_macro, &inst, &Stored::Missing);
        assert_eq!(missing["status"], "NOT_CAPTURED");
        assert_eq!(missing["reference_selection"], out["reference_selection"]);
        for mutation in [
            "future",
            "parent",
            "identity",
            "state",
            "downgrade",
            "null_date_policy",
            "borrow_declared_clock",
        ] {
            let mut bad = original.clone();
            let row = &mut bad["knowledge_input_receipt"]["input_document"]["registration_capture"]
                ["items"][0];
            match mutation {
                "future" => row["latest_events"][0]["observed_at_ns"] = json!(i64::MAX),
                "parent" => row["preparations"] = json!([]),
                "identity" => {
                    row["latest_events"][0]["item_id"] = json!("ffffffffffffffffffffffffffffffff")
                }
                "state" => {
                    row["status"] = json!("UNCONFIRMED_LOCAL_PUBLICATION");
                    row["reason"] = json!("LATEST_ATTEMPT_NOT_CONFIRMED_PUBLISHED");
                }
                "borrow_declared_clock" => {
                    row["latest_events"][0]["declared_registered_at"] = json!("invented");
                    row["preparations"][0]["declared_registered_at"] = json!("invented");
                }
                "downgrade" => {
                    bad["knowledge_input_receipt"]["schema"] =
                        json!("company_knowledge_input_receipt.v2")
                }
                _ => {
                    bad["knowledge_input_receipt"]["input_document"]["retrieval_receipt"]["request"]
                        ["publication_date_policy"] = Value::Null
                }
            }
            let doc = &bad["knowledge_input_receipt"]["input_document"];
            let input_hash = hash(doc);
            let registration_hash = hash(&doc["registration_capture"]);
            bad["knowledge_input_receipt"]["input_document_sha256"] = json!(input_hash);
            bad["knowledge_input_receipt"]["registration_input_sha256"] = json!(registration_hash);
            bad["research_basis_receipt"]["knowledge_registration_sha256"] =
                json!(registration_hash);
            bad["research_basis_fingerprint"] = json!(hash(&bad["research_basis_receipt"]));
            let mut header = bad["knowledge_input_receipt"].as_object().unwrap().clone();
            header.remove("input_document");
            bad["knowledge_publication_source_requirement"]["source_receipt"] =
                Value::Object(header);
            assert_eq!(
                project(&bad, &inst, &Stored::Missing)["status"],
                "NOT_READY",
                "{mutation}"
            );
        }
    }

    #[test]
    fn retained_python_reference_text_selection_and_requirement_are_verified() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/analysis/sources/company_macro_knowledge_publication_case.json"
        ))
        .unwrap();
        let inst = crate::surface_http::analysis::instrument(Some("KR"), Some("005930")).unwrap();
        let original = &fixture["research_document"];
        let out = project(original, &inst, &Stored::Missing);
        assert_eq!(out["status"], "CAPTURED_RESEARCH_INPUT", "{out}");
        assert_eq!(bare(&out["macro_review"]), bare(&original["macro_review"]));
        assert!(out.get("knowledge_input_receipt").is_none());
        for (pointer, replacement) in [
            (
                "/knowledge_input_receipt/input_document/selected_source_documents/0/document_text",
                json!("forged"),
            ),
            (
                "/knowledge_input_receipt/input_document/selected_items/0/content",
                json!("forged"),
            ),
            (
                "/knowledge_input_receipt/input_document/corpus_manifest/0/size_bytes",
                json!(false),
            ),
            (
                "/knowledge_input_receipt/captured_at_utc",
                json!("2099-01-01T00:00:00Z"),
            ),
            (
                "/knowledge_publication_source_requirement/status",
                json!("PUBLISHED"),
            ),
        ] {
            let mut invalid = original.clone();
            *invalid.pointer_mut(pointer).unwrap() = replacement;
            let out = project(&invalid, &inst, &Stored::Missing);
            assert_eq!(out["status"], "NOT_READY", "{pointer}");
            assert!(out["macro_review"].is_null());
        }
        let mut partial = original.clone();
        partial
            .as_object_mut()
            .unwrap()
            .remove("knowledge_input_receipt");
        assert_eq!(
            project(&partial, &inst, &Stored::Missing)["status"],
            "NOT_READY"
        );
    }

    #[test]
    fn retained_reference_v2_corpus_exclusions_and_public_summary_match_python_producer() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/analysis/sources/company_macro_knowledge_retrieval_case.json"
        ))
        .unwrap();
        let inst = crate::surface_http::analysis::instrument(Some("KR"), Some("005930")).unwrap();
        let original = &fixture["research_document"];
        let out = project(original, &inst, &Stored::Missing);
        assert_eq!(out["status"], "CAPTURED_RESEARCH_INPUT", "{out}");
        assert_eq!(bare(&out), bare(&fixture["surface_document"]));
        assert!(out.get("knowledge_input_receipt").is_none());
        assert_eq!(out["reference_selection"]["selected_count"], 1);
        assert_eq!(out["reference_selection"]["corpus_count"], 3);
        let dated = &fixture["new_date_policy_case"];
        let dated_out = project(&dated["research_document"], &inst, &Stored::Missing);
        assert_eq!(
            dated_out["status"], "CAPTURED_RESEARCH_INPUT",
            "{dated_out}"
        );
        assert_eq!(bare(&dated_out), bare(&dated["surface_document"]));
        assert_eq!(
            dated_out["reference_selection"]["publication_date_policy"],
            "UNZONED_DATE_24H_OFFSET_BOUND.v1"
        );
        let mut no_macro = original.clone();
        no_macro.as_object_mut().unwrap().remove("macro_review");
        let missing = project(&no_macro, &inst, &Stored::Missing);
        assert_eq!(missing["status"], "NOT_CAPTURED");
        assert!(missing["macro_review"].is_null());
        assert_eq!(missing["reference_selection"], out["reference_selection"]);
        for (pointer, replacement) in [
            (
                "/knowledge_input_receipt/input_document/corpus_source_documents/1/document_text",
                json!("forged excluded text"),
            ),
            (
                "/knowledge_input_receipt/input_document/retrieval_receipt/used_chars",
                json!(0),
            ),
            (
                "/knowledge_input_receipt/input_document/retrieval_receipt/decisions/0/status",
                json!("TOP_N_LIMIT"),
            ),
            (
                "/knowledge_input_receipt/input_document/retrieval_receipt/request/as_of_utc",
                json!("2099-01-01T00:00:00Z"),
            ),
        ] {
            let mut invalid = original.clone();
            *invalid.pointer_mut(pointer).unwrap() = replacement;
            let digest = hash(&invalid["knowledge_input_receipt"]["input_document"]);
            invalid["knowledge_input_receipt"]["input_document_sha256"] = json!(digest);
            invalid["knowledge_publication_source_requirement"]["source_receipt"]["input_document_sha256"] =
                json!(digest);
            assert_eq!(
                project(&invalid, &inst, &Stored::Missing)["status"],
                "NOT_READY",
                "{pointer}"
            );
        }
    }

    #[test]
    fn python_receipt_and_float_notation_are_verified_without_rewriting_values() {
        let fx = fixture();
        let edge = &fx["python_json_edge"];
        let mut text = String::new();
        python_json(&edge["value"], &mut text);
        assert_eq!(text, edge["canonical"]);
        assert_eq!(hash(&edge["value"]), edge["sha256"]);
        for case in fx["cases"].as_array().unwrap() {
            let original = case["research_document"].clone();
            let current = Stored::Loaded(case["analysis_document"].as_object().unwrap().clone());
            let out = project(&original, &inst(), &current);
            assert_eq!(bare(&out), bare(&case["surface_document"]));
            assert_eq!(out["status"], "CAPTURED_RESEARCH_INPUT");
            assert_eq!(out["matches_current_deep_analysis"], true);
            assert_eq!(bare(&out["macro_review"]), bare(&original["macro_review"]));
            assert_eq!(out["decision_packet_id"], original["decision_packet_id"]);
            assert!(out.get("fact_sheet").is_none());
            assert!(out.get("source_fingerprint").is_none());
        }
    }

    #[test]
    fn stale_research_keeps_original_conditions_and_packet_and_missing_current_is_unknown() {
        let fx = fixture();
        let case = &fx["cases"][0];
        let mut current = case["analysis_document"].as_object().unwrap().clone();
        current.insert("analysis_id".into(), json!("newer-analysis"));
        let out = project(
            &case["research_document"],
            &inst(),
            &Stored::Loaded(current),
        );
        assert_eq!(out["status"], "CAPTURED_RESEARCH_INPUT");
        assert_eq!(out["matches_current_deep_analysis"], false);
        assert_eq!(
            bare(&out["macro_review"]),
            bare(&case["research_document"]["macro_review"])
        );
        let unknown = project(
            &case["research_document"],
            &inst(),
            &Stored::Unreadable("bad".into()),
        );
        assert!(unknown["matches_current_deep_analysis"].is_null());
    }

    #[test]
    fn python_source_state_v2_keeps_unknown_states_and_rejects_forged_state_proof() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/analysis/sources/company_macro_source_state_cases.json"
        ))
        .unwrap();
        let inst = crate::surface_http::analysis::instrument(Some("KR"), Some("005930")).unwrap();
        for case in fixture["cases"].as_array().unwrap() {
            let original = &case["research_document"];
            let projected = project(original, &inst, &Stored::Missing);
            assert_eq!(
                projected["status"], "CAPTURED_RESEARCH_INPUT",
                "{}: {projected}",
                case["name"]
            );
            assert_eq!(
                bare(&projected["macro_review"]),
                bare(&original["macro_review"])
            );
            if case["name"] != "READABLE" {
                assert_eq!(projected["macro_review"]["status"], "NOT_READY");
                assert_eq!(projected["macro_review"]["factors"], json!([]));
            }
            let mut invalid = original.clone();
            invalid["macro_publication_source_requirement"]["source_state"]["status"] =
                json!("OBSERVED");
            assert_eq!(
                project(&invalid, &inst, &Stored::Missing)["status"],
                "NOT_READY"
            );
            if case["name"] == "BROKEN" {
                for (field, value) in [("sha256", json!("bad")), ("size_bytes", json!(false))] {
                    let mut invalid = original.clone();
                    invalid["macro_publication_source_requirement"]["source_state"]["files"]["database"]
                        [field] = value;
                    assert_eq!(
                        project(&invalid, &inst, &Stored::Missing)["status"],
                        "NOT_READY"
                    );
                }
            }
        }
    }

    #[test]
    fn actual_python_api_refresh_keeps_current_unknown_prior_and_pinned_packet() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/analysis/sources/company_macro_same_capture_case.json"
        ))
        .unwrap();
        let inst = crate::surface_http::analysis::instrument(Some("KR"), Some("005930")).unwrap();
        let original = &fixture["research_document"];
        let out = project(original, &inst, &Stored::Missing);
        assert_eq!(out["status"], "CAPTURED_RESEARCH_INPUT");
        assert_eq!(bare(&out["macro_review"]), bare(&original["macro_review"]));
        assert_eq!(
            out["decision_packet_id"],
            fixture["packet_document"]["packet_id"]
        );
        assert_eq!(
            bare(&out["macro_review"]),
            bare(&fixture["packet_document"]["macro_review"])
        );
        let cpi = out["macro_review"]["factors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|factor| factor["kind"] == "CPI")
            .unwrap();
        assert_eq!(cpi["economic_reading"]["status"], "OBSERVED_FACTOR");
        let observation = &cpi["economic_reading"]["observation"];
        assert_eq!(observation["value"], 0.3);
        assert!(observation["previous_current_series"].is_null());
        assert_eq!(observation["pace"], "UNKNOWN");
        for path in out["macro_review"]["conditional_paths"].as_array().unwrap() {
            assert!(path["observed_conditions"]["inflation_pace_lower"].is_null());
        }
        assert!(out.get("macro_input_receipt").is_none());
        let mut tampered = original.clone();
        let events = tampered["macro_input_receipt"]["input_document"]["events"]
            .as_array_mut()
            .unwrap();
        let event = events
            .iter_mut()
            .find(|event| event["kind"] == "CPI")
            .unwrap();
        assert_eq!(
            event["fold_policy_version"],
            "macro-fold.v2.same_capture_measurements"
        );
        event["actual_previous_current_series"] = json!(0.4);
        assert_eq!(
            project(&tampered, &inst, &Stored::Missing)["status"],
            "NOT_READY"
        );
    }

    #[test]
    fn full_python_macro_input_receipt_is_consumed_and_tampering_never_becomes_observed() {
        let case: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/analysis/sources/company_macro_publication_case.json"
        ))
        .unwrap();
        let inst = crate::surface_http::analysis::instrument(Some("KR"), Some("005930")).unwrap();
        let original = &case["research_document"];
        assert_eq!(
            project(original, &inst, &Stored::Missing)["status"],
            "CAPTURED_RESEARCH_INPUT"
        );
        for (pointer, replacement) in [
            (
                "/macro_input_receipt/input_document/events/0/actual",
                json!(0),
            ),
            ("/macro_input_receipt/input_document_sha256", json!("bad")),
            (
                "/macro_publication_source_requirement/status",
                json!("PUBLISHED"),
            ),
        ] {
            let mut advice = original.clone();
            *advice.pointer_mut(pointer).unwrap() = replacement;
            let projected = project(&advice, &inst, &Stored::Missing);
            assert_eq!(projected["status"], "NOT_READY", "{pointer}");
            assert!(projected["macro_review"].is_null());
        }
        let mut missing = original.clone();
        missing
            .as_object_mut()
            .unwrap()
            .remove("macro_input_receipt");
        assert_eq!(
            project(&missing, &inst, &Stored::Missing)["status"],
            "NOT_READY"
        );
    }

    #[test]
    fn corrupt_source_facts_receipts_and_authority_never_become_captured_or_normal() {
        let fx = fixture();
        for (pointer, replacement) in [
            ("/market", json!("KR")),
            ("/symbol", json!("OTHER")),
            ("/execution_authority", json!("EXECUTION")),
            ("/order_calls", json!(false)),
            ("/macro_review/trade_weight", json!(false)),
            ("/macro_review/authority", json!("EXECUTION")),
            ("/macro_review/conditional_paths/0/status", json!("CORRUPT")),
            ("/research_basis_fingerprint", json!("bad")),
            (
                "/research_basis_receipt/knowledge_input_sha256",
                json!("bad"),
            ),
            ("/fact_sheet/identity/name", json!("changed")),
            ("/generated_at_utc", json!("2020-01-01T00:00:00Z")),
        ] {
            let mut advice = fx["cases"][0]["research_document"].clone();
            *advice.pointer_mut(pointer).unwrap() = replacement;
            let out = project(&advice, &inst(), &Stored::Missing);
            assert_eq!(out["status"], "NOT_READY", "{pointer}");
            assert!(out["macro_review"].is_null(), "{pointer}");
            assert!(out["matches_current_deep_analysis"].is_null());
        }
        let mut old = fx["cases"][0]["research_document"].clone();
        old.as_object_mut().unwrap().remove("macro_review");
        assert_eq!(
            project(&old, &inst(), &Stored::Missing)["status"],
            "NOT_CAPTURED"
        );
        assert_eq!(
            project(&json!([]), &inst(), &Stored::Missing)["status"],
            "NOT_READY"
        );
    }
}
