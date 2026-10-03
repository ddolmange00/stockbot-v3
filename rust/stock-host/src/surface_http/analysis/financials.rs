//! Display the producer's quarter/TTM calculation, never infer it from the shown rows.
use serde_json::{Value, json};

use super::overview::Doc;
use crate::legacy_import::py::fromisoformat_utc;
use crate::surface_http::refdata::InstrumentExtras;

const RULE: &str = "financial-comparison.v1.fiscal_flow_receipts";
const FIELD_RULE: &str = "financial-comparison.v2.exact_flow_duration";
const FIELDS: [&str; 6] = [
    "revenue",
    "operating_profit",
    "net_income",
    "operating_cash_flow",
    "free_cash_flow",
    "interest_paid",
];

fn same_time(left: Option<&Value>, right: Option<&Value>) -> bool {
    let instant = |v: Option<&Value>| {
        v.and_then(Value::as_str)
            .and_then(fromisoformat_utc)
            .filter(|(_, aware)| *aware)
            .map(|(time, _)| time)
    };
    instant(left).is_some() && instant(left) == instant(right)
}

fn receipt_matches(doc: &Doc<'_>, extras: &InstrumentExtras) -> Result<bool, &'static str> {
    let comparison = &extras.financial_comparison;
    if comparison.is_null() {
        return Err("최근 분기·TTM 계산이 아직 생산되지 않았습니다");
    }
    if comparison["schema"] != "financial_comparison.v1"
        || (comparison["rule_version"] != RULE && comparison["rule_version"] != FIELD_RULE)
        || comparison["authority"] != "RESEARCH_ONLY_NOT_EXECUTION"
        || comparison["status_basis"] != "TTM_ARITHMETIC_COMPLETENESS_ONLY"
    {
        return Err("지원하지 않는 재무 계산 판본 — 재산출 대기");
    }
    if !extras
        .financial_comparison_revision
        .as_str()
        .is_some_and(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
    {
        return Err("재무 계산 정책 지문이 없습니다 — 재산출 대기");
    }
    let source = &extras.financial_comparison_source;
    if doc.get("_source_document_sha256") != source.get("file_sha256")
        || source.get("file_sha256").and_then(Value::as_str).is_none()
    {
        return Err("재무 계산의 원 분석 내용 지문이 현재 원문과 다릅니다");
    }
    let layered = doc.get("stage1");
    let current = comparison.get("analysis_id") == doc.get("analysis_id");
    let deep = !current
        && layered.is_some_and(|stage| {
            stage["financials_from_stage1"] == false
                && stage.get("deep_analysis_id") == comparison.get("analysis_id")
        });
    let cutoff = if deep {
        layered.and_then(|stage| stage.get("deep_pit_cutoff"))
    } else {
        doc.get("pit_cutoff")
    };
    if (!current && !deep)
        || comparison.get("analysis_id") != source.get("analysis_id")
        || !same_time(comparison.get("pit_cutoff"), cutoff)
        || !same_time(comparison.get("pit_cutoff"), source.get("pit_cutoff"))
        || comparison.get("evidence_set_id") != source.get("evidence_set_id")
        || comparison.get("evidence_set_id")
            != doc.get("evidence").and_then(|v| v.get("evidence_set_id"))
    {
        return Err("재무 계산의 분석·근거·기준시점이 표시 자료와 다릅니다");
    }
    let periods = doc
        .get("financial_periods")
        .and_then(Value::as_array)
        .ok_or("원 재무 입력이 없습니다")?;
    let inputs = comparison["input_receipts"]
        .as_array()
        .ok_or("재무 계산의 원입력 영수증이 없습니다")?;
    if periods.len() != inputs.len() {
        return Err("재무 계산의 원입력 수가 표시 자료와 다릅니다");
    }
    for (index, (period, input)) in periods.iter().zip(inputs).enumerate() {
        if input["period_index"].as_u64() != Some(index as u64)
            || input["path"] != format!("/financial_periods/{index}")
        {
            return Err("재무 계산의 원입력 위치가 다릅니다");
        }
        for key in [
            "source_revision",
            "period",
            "fiscal_year",
            "fiscal_quarter",
            "statement_scope",
            "currency",
            "unit",
            "income_basis",
            "cash_flow_basis",
        ] {
            let actual = period.get(key).unwrap_or(&Value::Null);
            let expected = input.get(key).unwrap_or(&Value::Null);
            if actual != expected {
                return Err("재무 계산의 기간·범위·단위·원판본이 표시 자료와 다릅니다");
            }
        }
        if input.get("proxy_fields") != period.get("proxy_fields")
            || input.get("cash_flow_derivation") != period.get("cash_flow_derivation")
        {
            return Err("재무 계산의 대리 입력·현금흐름 차분 근거가 다릅니다");
        }
        for field in FIELDS {
            if period.get(field).unwrap_or(&Value::Null)
                != input["values"].get(field).unwrap_or(&Value::Null)
            {
                return Err("재무 계산의 원금액이 표시 자료와 다릅니다");
            }
        }
        if let Some(receipt) = period.get("flow_receipt") {
            if comparison["rule_version"] != FIELD_RULE
                || receipt["schema"] != "financial_flow_receipt.v1"
                || receipt["rule_version"] != "sec-financial-flow.v2.exact_duration"
                || receipt["publication_clock"] != "SEC_FILED_DATE_NOT_SYSTEM_AVAILABILITY"
                || input["flow_receipt_source"]["path"]
                    != format!("/financial_periods/{index}/flow_receipt")
                || input["flow_receipt_source"]["sha256"] != super::company_macro::hash(receipt)
                || input["flow_receipt_source"]["rule_version"] != receipt["rule_version"]
                || input["flow_receipt_source"]["publication_clock"] != receipt["publication_clock"]
                || input["flow_derivations"] != receipt["derived_fields"]
            {
                return Err("재무 계정별 기간의 원입력 지문·파생 근거가 다릅니다");
            }
            let fields = receipt["fields"]
                .as_object()
                .ok_or("원 계정별 기간이 없습니다")?;
            let projected = input["flow_periods"]
                .as_object()
                .ok_or("계정별 기간 표시 근거가 없습니다")?;
            if fields.len() != projected.len() {
                return Err("계정별 기간의 입력 수가 다릅니다");
            }
            for (name, field) in fields {
                let mut metadata = field
                    .as_object()
                    .ok_or("원 계정별 기간 형식이 다릅니다")?
                    .clone();
                metadata.remove("inputs");
                metadata.remove("excluded_predecessor");
                if projected.get(name) != Some(&Value::Object(metadata)) {
                    return Err("계정별 값·실제 보고 기간·제외 사유가 원입력과 다릅니다");
                }
            }
        } else if ["flow_receipt_source", "flow_periods", "flow_derivations"]
            .iter()
            .any(|key| input.get(key).is_some())
        {
            return Err("원입력에 없는 계정별 기간을 표시할 수 없습니다");
        }
    }
    Ok(deep)
}

pub(super) fn comparison_block(doc: &Doc<'_>, extras: &InstrumentExtras) -> Value {
    let fundamental = doc.block("financial_periods", "fundamentals");
    let (value, note, reason) = match receipt_matches(doc, extras) {
        Ok(deep) => (
            extras.financial_comparison.clone(),
            json!(if deep {
                "개별 분석의 재무 기준시점 — 최신 가격 관찰과 분리. 계산 충족은 원공시 독립 검증·매매 자격을 뜻하지 않습니다"
            } else {
                "동일 분석 원입력의 연구 계산. 계산 충족은 원공시 독립 검증·매매 자격을 뜻하지 않습니다"
            }),
            Value::Null,
        ),
        Err(reason) => (Value::Null, Value::Null, json!(reason)),
    };
    json!({"value": value, "evidence_section": "fundamentals", "health": fundamental["health"],
        "as_of": fundamental["as_of"], "note": note, "blank_reason": reason})
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn sec_flow_duration_metadata_matches_actual_python_sources_and_rejects_changes() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/analysis/sources/sec_financial_flow_cases.json"
        ))
        .unwrap();
        for case in fixture["cases"].as_array().unwrap() {
            let mut raw = case["analysis_document"].as_object().unwrap().clone();
            raw.insert(
                "_source_document_sha256".into(),
                case["analysis_document_sha256"].clone(),
            );
            let score = &case["research_document"];
            let make_extras = || InstrumentExtras {
                financial_comparison: score["financial_comparison"].clone(),
                financial_comparison_source: score["analysis"].clone(),
                financial_comparison_revision: score["financial_comparison_revision"].clone(),
                ..Default::default()
            };
            let extras = make_extras();
            let shown = comparison_block(&Doc::new(&raw), &extras);
            assert_eq!(
                shown["value"], extras.financial_comparison,
                "{}",
                case["name"]
            );
            let index = raw["financial_periods"]
                .as_array()
                .unwrap()
                .iter()
                .position(|p| p["fiscal_year"] == 2025 && p["fiscal_quarter"] == 2)
                .unwrap();
            for (path, value) in [
                (
                    "/flow_periods/operating_cash_flow/basis",
                    json!("forged-basis"),
                ),
                ("/flow_receipt_source/sha256", json!("f".repeat(64))),
                (
                    "/flow_receipt_source/path",
                    json!("/financial_periods/0/other"),
                ),
                ("/flow_derivations/free_cash_flow/value", json!(999)),
                ("/flow_periods/eps/reason", json!("wrong-exclusion")),
            ] {
                let mut changed = make_extras();
                *changed.financial_comparison["input_receipts"][index]
                    .pointer_mut(path)
                    .unwrap() = value;
                assert!(
                    comparison_block(&Doc::new(&raw), &changed)["value"].is_null(),
                    "{} {path}",
                    case["name"]
                );
            }
            let mut changed = make_extras();
            changed.financial_comparison["rule_version"] = json!(RULE);
            assert!(comparison_block(&Doc::new(&raw), &changed)["value"].is_null());
        }
    }

    #[test]
    fn price_layer_keeps_deep_financial_clock_but_new_financial_layer_requires_recalculation() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/analysis/sources/financial_comparison_case.json"
        ))
        .unwrap();
        let raw = fixture["analysis_document"].as_str().unwrap();
        let mut deep: serde_json::Map<String, Value> = serde_json::from_str(raw).unwrap();
        deep.insert(
            "_source_document_sha256".into(),
            json!(format!("{:x}", Sha256::digest(raw.as_bytes()))),
        );
        let score = &fixture["research_document"];
        let mut extras = InstrumentExtras {
            financial_comparison: score["financial_comparison"].clone(),
            financial_comparison_source: score["analysis"].clone(),
            financial_comparison_revision: score["financial_comparison_revision"].clone(),
            ..Default::default()
        };
        let mut stage = deep.clone();
        stage.insert("analysis_id".into(), json!("fresh-price-observation"));
        stage.insert("pit_cutoff".into(), json!("2026-07-31T06:30:00Z"));
        stage["market_snapshot"]["session_close_at"] = json!("2026-07-31T06:30:00Z");
        let (merged, report) = stock_analysis::read::merge_deep(&deep, &stage);
        assert!(report.price_from_stage1);
        assert!(!report.financials_from_stage1);
        let shown = comparison_block(&Doc::new(&merged), &extras);
        assert_eq!(shown["value"], extras.financial_comparison);
        assert!(
            shown["note"]
                .as_str()
                .unwrap()
                .contains("최신 가격 관찰과 분리")
        );
        assert_ne!(merged["pit_cutoff"], shown["value"]["pit_cutoff"]);

        stage["financial_periods"][5]["fiscal_year"] = json!(2027);
        let (newer, report) = stock_analysis::read::merge_deep(&deep, &stage);
        assert!(report.financials_from_stage1);
        assert!(comparison_block(&Doc::new(&newer), &extras)["value"].is_null());

        extras.financial_comparison["pit_cutoff"] = json!("2026-07-30T00:00:00");
        assert!(comparison_block(&Doc::new(&deep), &extras)["value"].is_null());
    }
}
