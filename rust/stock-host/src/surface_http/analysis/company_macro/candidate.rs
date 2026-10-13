//! Validate retained observation receipts, without evaluating runtime predicates.
use serde_json::{Map, Value, json};

use super::{clock, hash, nonblank};
use crate::surface_http::analysis::overview::{reason_each, reason_row, unexplained};
use crate::surface_http::blank;

const RULE: &str = "company-candidate.v1.exact_source_conditions";
const KIND: &str = "LEGACY_SCAN_SURFACE_OBSERVATIONS_NOT_RUNTIME_ELIGIBILITY";

fn positive(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| n.is_finite() && *n > 0.0)
}

fn predicates(value: &Value, nonempty: bool) -> bool {
    value.as_array().is_some_and(|rows| {
        (!nonempty || !rows.is_empty())
            && rows
                .iter()
                .all(|row| nonblank(&row["predicate_id"]) && nonblank(&row["evaluator"]))
    })
}

fn scenario_valid(row: &Value, pin: &Value, symbol: &Value) -> bool {
    if row["candidate_id"] != pin["candidate_id"]
        || row["scan_run_id"] != pin["scan_run_id"]
        || &row["symbol"] != symbol
        || ["scenario_id", "revision", "playbook", "strategy_revision"]
            .iter()
            .any(|key| !nonblank(&row[*key]))
        || !predicates(&row["confirmation"], false)
        || !predicates(&row["invalidation"], false)
        || !predicates(&row["freshness"], true)
        || !nonblank(&row["timeout"]["predicate_id"])
        || !nonblank(&row["timeout"]["evaluator"])
        || row["evidence_keys"].as_array().is_none_or(|rows| {
            rows.iter()
                .enumerate()
                .any(|(i, v)| !nonblank(v) || rows[..i].contains(v))
        })
        || clock(&row["pit_cutoff"])
            .zip(clock(&row["valid_until"]))
            .is_none_or(|(pit, until)| until <= pit)
    {
        return false;
    }
    match row["status"].as_str() {
        Some("REJECTED") => nonblank(&row["rejection_reason"]),
        Some("SUPPORTED") => {
            let Some((entry, stop)) = positive(&row["entry"]).zip(positive(&row["stop"])) else {
                return false;
            };
            entry > stop
                && (row["target"].is_null()
                    || positive(&row["target"]).is_some_and(|target| target > entry))
                && ["strategy_id", "strategy_revision", "template_id"]
                    .iter()
                    .all(|key| nonblank(&row[*key]))
                && row["rejection_reason"].is_null()
                && row["legs"].as_array().is_some_and(|legs| {
                    !legs.is_empty()
                        && positive(&legs[0]["entry_price"]) == Some(entry)
                        && legs.iter().enumerate().all(|(index, leg)| {
                            leg["leg"].as_u64() == Some(index as u64 + 1)
                                && nonblank(&leg["source"])
                                && positive(&leg["entry_price"])
                                    .is_some_and(|n| stop < n && n <= entry)
                        })
                })
        }
        _ => false,
    }
}

pub(super) fn valid(review: &Value, receipt: &Value, market: &str, symbol: &str) -> bool {
    let source = &review["source_inputs"];
    let company = &source["company_document"];
    let input = &source["candidate_inputs"];
    if review["schema"] != "company_candidate_review.v1"
        || review["rule_version"] != RULE
        || review["authority"] != "OBSERVATION_ONLY_NOT_SELECTION_OR_ENTRY"
        || review["trade_weight"].as_u64() != Some(0)
        || review["strategy_eligibility"]
            != "NOT_EVALUATED_RUNTIME_CAPABILITIES_AND_ACTIVATION_REQUIRED"
        || review["macro_suitability"] != "NOT_EVALUATED_COMPANY_EXPOSURES_REQUIRED"
        || !source.is_object()
        || !company.is_object()
        || !input.is_object()
        || hash(source) != review["source_input_sha256"]
        || hash(company) != receipt["analysis_document_sha256"]
        || company["identity"]["market"] != market
        || company["identity"]["symbol"] != symbol
        || company["analysis_id"] != receipt["source_analysis_id"]
        || company["pit_cutoff"] != receipt["source_pit_cutoff"]
    {
        return false;
    }
    let snapshot = &company["market_snapshot"];
    if review["subject"]
        != json!({"market": market, "symbol": symbol, "name": company["identity"]["name"]})
        || review["analysis_reference"]
            != json!({"analysis_id": company["analysis_id"], "revision": company["revision"],
            "pit_cutoff": company["pit_cutoff"], "evidence_set_id": company["evidence"]["evidence_set_id"]})
        || review["price_reference"]
            != json!({"value": snapshot["price"], "as_of": snapshot["price_as_of"],
            "bar_revision": snapshot["bar_revision"], "source_bar_revision": snapshot["daily_basis"]["source_bar_revision"]})
    {
        return false;
    }
    let pin = &snapshot["candidate_source"];
    let mut supplied = 0;
    let mut exact = Vec::new();
    let mut dispositions = Vec::new();
    let mut pinned = false;
    let gate = (|| -> Result<(), &str> {
        if input["schema"] != "company_candidate_inputs.v1" || input["status"] != "READABLE" {
            return Err(input["reason"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("CANDIDATE_SOURCE_NOT_CAPTURED"));
        }
        if input["source_kind"] != KIND {
            return Err("CANDIDATE_SOURCE_KIND_UNSUPPORTED");
        }
        if input["market"] != market || input["symbol"] != symbol {
            return Err("CANDIDATE_SOURCE_SUBJECT_MISMATCH");
        }
        let rows = input["rows"]
            .as_array()
            .filter(|rows| rows.iter().all(Value::is_object))
            .ok_or("CANDIDATE_SOURCE_ROWS_INVALID")?;
        supplied = rows.len();
        if !pin.is_object() {
            return Err("ORIGINAL_ANALYSIS_CANDIDATE_PIN_MISSING");
        }
        pinned = true;
        let (cutoff, created) = clock(&company["pit_cutoff"])
            .zip(clock(&input["created_at_utc"]))
            .ok_or("CANDIDATE_SOURCE_CLOCK_UNKNOWN")?;
        if created > cutoff {
            return Err("CANDIDATE_SOURCE_AFTER_ANALYSIS_CUTOFF");
        }
        let pit = clock(&pin["candidate_pit_cutoff"]).ok_or("CANDIDATE_SOURCE_CLOCK_UNKNOWN")?;
        if created < pit {
            return Err("CANDIDATE_SOURCE_BEFORE_CANDIDATE_CUTOFF");
        }
        for (index, row) in rows.iter().enumerate() {
            let matches = row["symbol"] == symbol
                && row["candidate_id"] == pin["candidate_id"]
                && row["scan_run_id"] == pin["scan_run_id"];
            dispositions.push(json!({"source_row_index": index, "source_row_sha256": hash(row),
                "reason": if matches { Value::Null } else { json!("EXACT_CANDIDATE_IDENTITY_MISMATCH") }}));
            if matches {
                exact.push((index, row));
            }
        }
        if exact.len() != 1 {
            return Err(if exact.is_empty() {
                "EXACT_CANDIDATE_NOT_IN_CAPTURED_SNAPSHOT"
            } else {
                "EXACT_CANDIDATE_AMBIGUOUS"
            });
        }
        let row = exact[0].1;
        if !company["reprocessing"].is_null() {
            return Err("REPROCESSED_ANALYSIS_RESEARCH_ONLY");
        }
        if pin["schema_version"] != "candidate_analysis_source.v2" {
            return Err("ORIGINAL_CANDIDATE_INPUT_DOCUMENT_NOT_PRESERVED");
        }
        let bar = &snapshot["daily_basis"]["source_bar_revision"];
        if !nonblank(bar) || &row["bar_revision"] != bar {
            return Err("CANDIDATE_ORIGINAL_BAR_INPUT_MISMATCH");
        }
        if clock(&row["scan_price_as_of"]) != Some(pit) {
            return Err("CANDIDATE_ORIGINAL_CUTOFF_MISMATCH");
        }
        let original: Value = pin["input_document"]
            .as_str()
            .and_then(|s| serde_json::from_str(s).ok())
            .ok_or("CANDIDATE_ORIGINAL_PRICE_MISMATCH")?;
        if positive(&row["scan_price"]) != positive(&original["current_price"]) {
            return Err("CANDIDATE_ORIGINAL_PRICE_MISMATCH");
        }
        if row["evidence_status"] != "VALID" || !nonblank(&row["feature_revision"]) {
            return Err("CANDIDATE_EVIDENCE_NOT_VALID");
        }
        if row["scenario_match_status"] != "VALID" {
            return Err("SCENARIO_MATCH_NOT_VALID");
        }
        let matched = &row["scenario_match_set"];
        let outcomes = matched["outcomes"]
            .as_array()
            .ok_or("SCENARIO_MATCH_CONTRACT_BROKEN")?;
        if matched["schema_version"] != "scenario_match_set.v1"
            || !nonblank(&matched["match_set_id"])
            || matched["evaluated_playbooks"]
                .as_array()
                .is_none_or(|playbooks| {
                    playbooks.len() != outcomes.len()
                        || playbooks.iter().enumerate().any(|(i, key)| {
                            !nonblank(key)
                                || playbooks[..i].contains(key)
                                || outcomes[i]["playbook"] != *key
                        })
                })
        {
            return Err("SCENARIO_MATCH_CONTRACT_BROKEN");
        }
        if matched["candidate_id"] != pin["candidate_id"]
            || matched["scan_run_id"] != pin["scan_run_id"]
            || matched["symbol"] != symbol
        {
            return Err("SCENARIO_MATCH_IDENTITY_MISMATCH");
        }
        if outcomes.is_empty() {
            return Err("NO_SCENARIO_OUTCOMES_IN_CAPTURED_CANDIDATE");
        }
        if outcomes
            .iter()
            .any(|row| !scenario_valid(row, pin, &company["identity"]["symbol"]))
        {
            return Err("SCENARIO_MATCH_CONTRACT_BROKEN");
        }
        if positive(&snapshot["price"]).is_none()
            || clock(&snapshot["price_as_of"]).is_none_or(|time| time > cutoff)
        {
            return Err("ANALYSIS_PRICE_MISSING_OR_AFTER_CUTOFF");
        }
        Ok(())
    })();
    if review["candidate_id"]
        != if pinned {
            pin["candidate_id"].clone()
        } else {
            Value::Null
        }
        || review["scan_run_id"]
            != if pinned {
                pin["scan_run_id"].clone()
            } else {
                Value::Null
            }
        || review["dispositions"] != json!(dispositions)
        || review["coverage"]["supplied_rows"].as_u64() != Some(supplied as u64)
        || review["coverage"]["exact_rows"].as_u64() != Some(exact.len() as u64)
    {
        return false;
    }
    if let Err(reason) = gate {
        return review["status"] == "HELD"
            && review["reason"] == reason
            && review["coverage"]["shown_outcomes"].as_u64() == Some(0)
            && review["outcomes"] == json!([]);
    }
    let (index, row) = exact[0];
    let original = row["scenario_match_set"]["outcomes"].as_array().unwrap();
    let Some(shown) = review["outcomes"].as_array() else {
        return false;
    };
    if shown.len() != original.len()
        || review["coverage"]["shown_outcomes"].as_u64() != Some(shown.len() as u64)
        || review["status"] != "RECORDED_SCENARIO_CONDITIONS"
        || !review["reason"].is_null()
    {
        return false;
    }
    let cutoff = clock(&company["pit_cutoff"]).unwrap();
    let pit = clock(&pin["candidate_pit_cutoff"]).unwrap();
    let price = positive(&snapshot["price"]).unwrap();
    original.iter().zip(shown).all(|(scenario, observation)| {
        let mut reason = if clock(&scenario["pit_cutoff"]) != Some(pit) { Some("SCENARIO_CUTOFF_DIFFERS_FROM_CANDIDATE") }
            else if pit > cutoff { Some("SCENARIO_AFTER_ANALYSIS_CUTOFF") }
            else if clock(&scenario["valid_until"]).unwrap() <= cutoff { Some("SCENARIO_EXPIRED_AT_ANALYSIS_CUTOFF") }
            else if scenario["status"] == "REJECTED" { Some("SCENARIO_REJECTED_BY_PRODUCER") } else { None };
        let mut distance = if reason.is_none() { Some((positive(&scenario["entry"]).unwrap() / price - 1.0) * 100.0) } else { None };
        if distance.is_some_and(|n| !n.is_finite()) { reason = Some("PRICE_DISTANCE_NUMERIC_RANGE"); distance = None; }
        observation == &json!({"source_row_index": index, "source_outcome_sha256": hash(scenario),
            "scenario": scenario, "status": if reason.is_some() { "HELD" } else { "CONDITIONAL_SETUP_OBSERVED" },
            "reason": reason, "price_distance_pct": distance,
            "price_distance_basis": "(ORIGINAL_SCENARIO_ENTRY / ORIGINAL_ANALYSIS_PRICE - 1) * 100",
            "confirmation_evaluation": "NOT_EVALUATED_RUNTIME_OWNED", "invalidation_evaluation": "NOT_EVALUATED_RUNTIME_OWNED"})
    })
}

pub(super) fn projection(review: &Value) -> Value {
    let mut public = review.clone();
    if let Some(map) = public.as_object_mut() {
        map.remove("source_inputs");
        map.insert(
            "source_input_reference".into(),
            json!({"source_input_sha256": review["source_input_sha256"],
            "source_path": "/macro_review/candidate_review/source_inputs"}),
        );
    }
    reason_projection(&mut public);
    public
}

/// Why a cell of the candidate review is blank (`company_candidate_review.v1`,
/// `company_candidate_review.py` `review_candidate_source`): a held review names its hold code
/// and stops before the cells it did not reach (the candidate pin, the outcomes); a recorded
/// review, an exact source row and an observed outcome have no hold reason; an outcome held by
/// its own code has no price distance; the original scenario (`ScenarioHypothesis`) keeps its
/// optional cells as written.
fn reason_projection(review: &mut Value) {
    let hold = review["reason"].as_str().map(str::to_string);
    let held = |what: &str| match &hold {
        Some(code) => blank::unjudgeable(
            format!("보류({code}) — {what} 확인 전에 멈춤"),
            "원 후보 입력",
            "보류",
        ),
        None => unexplained("원 후보 검토", what),
    };
    if let Some(outcomes) = review.get_mut("outcomes").and_then(Value::as_array_mut) {
        for outcome in outcomes {
            if let Some(scenario) = outcome.get_mut("scenario") {
                reason_row(scenario, scenario_reason);
            }
            reason_row(outcome, |row, key| {
                let code = row.get("reason").and_then(Value::as_str);
                match (key, code) {
                    ("reason", None) => blank::not_applicable(
                        "관찰된 조건부 셋업(CONDITIONAL_SETUP_OBSERVED) — 보류 사유 없음",
                    ),
                    ("price_distance_pct", Some(code)) => blank::unjudgeable(
                        format!("보류({code}) — 가격거리 산출 안 함"),
                        "원 시나리오 진입가 · 원 분석 가격",
                        "보류",
                    ),
                    _ => unexplained("원 후보 시나리오 결과", key),
                }
            });
        }
    }
    if let Some(rows) = review.get_mut("dispositions") {
        reason_each(rows, |_, key| match key {
            "reason" => blank::not_applicable(
                "정확한 원 후보 행(종목·후보 id·스캔 id 일치) — 제외 사유 없음",
            ),
            _ => unexplained("원 후보 행 처리", key),
        });
    }
    if let Some(price) = review.get_mut("price_reference") {
        reason_row(price, |_, key| match key {
            "source_bar_revision" => blank::unjudgeable(
                "원 분석 시세에 완료 일봉 기준(daily_basis) 없음 — 원 봉 판본 없음",
                "원 분석 market_snapshot.daily_basis",
                "영수증 없음",
            ),
            _ => blank::unjudgeable(
                "원 분석에 시세 스냅샷이 없어 가격 기준 칸 없음",
                "원 분석 market_snapshot",
                "블록 없음",
            ),
        });
    }
    reason_row(review, |row, key| {
        let status = row
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match key {
            "reason" => {
                blank::not_applicable(format!("시나리오 조건 기록됨({status}) — 보류 사유 없음"))
            }
            "candidate_id" | "scan_run_id" => held("원 후보 고정(pin)"),
            _ => unexplained("원 후보 검토", key),
        }
    });
}

/// Why a cell of an original scenario is blank (`ScenarioHypothesis`, scenario_match.py): a
/// supported scenario may have no fixed target (and then no reward/risk), a rejected one has no
/// prices, strategy or template; older files lack the stop-floor source.
fn scenario_reason(row: &Map<String, Value>, key: &str) -> Value {
    let rejected = row.get("status").and_then(Value::as_str) == Some("REJECTED");
    let why = row
        .get("rejection_reason")
        .and_then(Value::as_str)
        .unwrap_or("사유 칸 없음");
    match key {
        _ if rejected => {
            blank::not_applicable(format!("기각된 가설({why}) — 가격·전략·템플릿 칸 없음"))
        }
        "target" => blank::not_applicable("고정 목표가 없는 가설 — 목표가는 선택 칸"),
        "rr" if row.get("target").is_none_or(Value::is_null) => {
            blank::not_applicable("고정 목표가가 없어 손익비(rr) 없음")
        }
        "stop_floor_source" => {
            blank::unjudgeable("구 판본 — 손절 바닥 출처 표기 전", "원 시나리오", "칸 없음")
        }
        _ => blank::unjudgeable("원 시나리오에 이 칸 없음", "원 시나리오", "칸 없음"),
    }
}
