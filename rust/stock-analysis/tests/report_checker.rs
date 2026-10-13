//! The report checker against a synthetic bundle and fixed LLM sentences
//! (`plan/impl/COMPANY-REPORT.md` §3-2, §7): one golden per code.

use serde_json::json;
use stock_analysis::report::checker::{check_draft, summarize};
use stock_analysis::report::contract::{Bundle, CheckCode, Draft};

fn bundle() -> Bundle {
    serde_json::from_value(json!({
        "schema": "company_report_bundle.v1",
        "builder_revision": "test",
        "market": "KR", "symbol": "000001", "name": "가상기업",
        "as_of": "2026-10-13T12:00:00.000000Z",
        "bundle_id": "b1",
        "inputs": [ {"id": "financials_annual", "status": "OK"},
                    {"id": "segments", "status": "MISSING",
                     "cause": {"code": "SEGMENTS_NOT_FILED", "detail": "부문 공시 없음"}} ],
        "evidence": [
            {"id": "FIN-2025A-REV", "input": "financials_annual", "label": "2025 매출",
             "value": 1234567000000.0, "unit": "KRW", "decimals": 0, "display": "1조 2,346억원",
             "grade": "A", "source": "DART", "available_at": "2026-03-15T00:00:00.000000Z"},
            {"id": "FIN-2025A-OPM", "input": "financials_annual", "label": "2025 영업이익률",
             "value": 12.34, "unit": "pct", "decimals": 1, "display": "12.3%",
             "grade": "A", "source": "DART", "available_at": "2026-03-15T00:00:00.000000Z"},
            {"id": "VAL-PER", "input": "valuation", "label": "PER", "value": 8.46,
             "unit": "multiple", "decimals": 1, "display": "8.5배", "grade": "A",
             "source": "코드 계산", "available_at": "2026-10-13T00:00:00.000000Z"},
            {"id": "WC-DIO", "input": "statements", "label": "재고일수", "value": 45.0,
             "unit": "days", "decimals": 0, "display": "45일", "grade": "A",
             "source": "코드 계산", "available_at": "2026-03-15T00:00:00.000000Z"},
            {"id": "NEWS-1", "input": "news", "label": "분쟁 당사자 주장",
             "value": "경영진 교체 요구", "unit": "text", "display": "경영진 교체 요구",
             "grade": "C", "source": "성명서", "available_at": "2026-10-01T00:00:00.000000Z"}
        ],
        "tables": [],
        "context": [ {"id": "CTX-1", "of": "NEWS-1", "kind": "NEWS_MEMO", "grade": "L", "text": "…"} ]
    }))
    .expect("the synthetic bundle")
}

fn draft(sentences: serde_json::Value) -> Draft {
    serde_json::from_value(json!({ "sentences": sentences })).expect("a draft")
}

fn sentence(text: &str, kind: &str, ids: &[&str]) -> serde_json::Value {
    json!({"section": "earnings", "index": 0, "role": "BODY", "kind": kind,
           "text": text, "evidence_ids": ids})
}

fn codes(sentences: serde_json::Value) -> Vec<CheckCode> {
    check_draft(&draft(sentences).sentences, &bundle())
        .into_iter()
        .map(|check| check.code)
        .collect()
}

#[test]
fn every_code() {
    let got = codes(json!([
        // PASS: rounded amount, percent, multiple, days, a year and a quarter that are not checked.
        sentence("2025년 매출은 1조 2,346억원, 영업이익률은 12.3%다.", "FACT",
                 &["FIN-2025A-REV", "FIN-2025A-OPM"]),
        sentence("PER 8.5배는 3분기 기준이다.", "OPINION", &["VAL-PER"]),
        sentence("재고일수 45일.", "FACT", &["WC-DIO"]),
        // NUMBER_MISMATCH: 13.1% is not 12.34 at one decimal.
        sentence("영업이익률은 13.1%다.", "FACT", &["FIN-2025A-OPM"]),
        // EVIDENCE_UNREGISTERED: a context id is not citable.
        sentence("분쟁이 이어지고 있다.", "OPINION", &["CTX-1"]),
        // NUMBER_UNSOURCED: a multiple, but only an amount cited.
        sentence("PER 8.5배다.", "FACT", &["FIN-2025A-REV"]),
        // ATTRIBUTION: grade C only, stated as fact.
        sentence("경영진 교체가 필요하다.", "FACT", &["NEWS-1"]),
        // ...and attributed, it passes.
        sentence("성명서에 따르면 경영진 교체를 요구한다.", "FACT", &["NEWS-1"]),
        // NUMBER_UNITLESS.
        sentence("점수는 7이다.", "OPINION", &["VAL-PER"]),
        // EVIDENCE_MISSING.
        sentence("성장이 둔화된다.", "OPINION", &[]),
        // UNAVAILABLE without a number passes; with one it does not.
        {"section": "business", "index": 0, "role": "BODY", "kind": "UNAVAILABLE",
         "text": "확인 불가 — 부문별 매출 공시", "evidence_ids": [], "needs": "부문별 매출"},
        {"section": "business", "index": 1, "role": "BODY", "kind": "UNAVAILABLE",
         "text": "확인 불가 — 부문 3개", "evidence_ids": [], "needs": "부문"},
    ]));
    assert_eq!(
        got,
        vec![
            CheckCode::Pass,
            CheckCode::Pass,
            CheckCode::Pass,
            CheckCode::NumberMismatch,
            CheckCode::EvidenceUnregistered,
            CheckCode::NumberUnsourced,
            CheckCode::Attribution,
            CheckCode::Pass,
            CheckCode::NumberUnitless,
            CheckCode::EvidenceMissing,
            CheckCode::Pass,
            CheckCode::UnavailableWithNumber,
        ]
    );
}

#[test]
fn days_are_a_period_unless_a_days_value_is_cited() {
    // `20일 이동평균` cites no days value: a period, not checked.
    assert_eq!(
        codes(json!([sentence(
            "20일 이동평균 위에서 PER 8.5배.",
            "OPINION",
            &["VAL-PER"]
        )])),
        vec![CheckCode::Pass]
    );
    // Cited, it must match.
    assert_eq!(
        codes(json!([sentence("재고일수 60일.", "FACT", &["WC-DIO"])])),
        vec![CheckCode::NumberMismatch]
    );
}

#[test]
fn the_first_rule_broken_is_the_code_and_every_failure_is_listed() {
    let checks = check_draft(
        &draft(json!([sentence(
            "매출 9조원, 점수 7.",
            "FACT",
            &["FIN-2025A-REV", "NOPE"]
        )]))
        .sentences,
        &bundle(),
    );
    assert_eq!(checks[0].code, CheckCode::EvidenceUnregistered);
    assert_eq!(checks[0].details.len(), 3, "{:?}", checks[0].details);
    let summary = summarize(checks.iter().map(|check| (check, true)));
    assert_eq!(summary.status, "PARTIAL");
    assert_eq!((summary.failed, summary.rewritten), (1, 1));
    assert_eq!(summary.codes.get("EVIDENCE_UNREGISTERED"), Some(&1));
}
