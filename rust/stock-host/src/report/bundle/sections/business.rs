//! Section `business` (사업): the company profile, its segments and its customers and suppliers
//! (layout `profile`, `segments`, `relations`).

use serde_json::Value;
use stock_analysis::report::contract::{Grade, Unit};
use stock_domain::market::MarketId;

use super::{doc_array, doc_at, doc_path, str_of};
use crate::report::bundle::sources::Sources;
use crate::report::bundle::{Builder, cause, row, table};

pub(super) fn fill(b: &mut Builder, s: &Sources) {
    profile(b, s);
    b.missing(
        "segments",
        "SEGMENTS_NOT_PRODUCED",
        "부문별 매출·이익(segments.v1, N8)이 아직 생산되지 않음",
    );
    b.missing(
        "relations",
        "RELATIONS_NOT_PRODUCED",
        "주요 고객·공급사 관계(relations.v1, N8)가 아직 생산되지 않음",
    );
}

fn profile(b: &mut Builder, s: &Sources) {
    let doc = match &s.doc {
        Ok(doc) => doc,
        Err(c) => {
            b.missing("profile", &c.code, c.detail.clone());
            return;
        }
    };
    let at = doc_at(s);
    let identity = |key: &str| doc_path(doc, &["identity", key]);
    let text = |b: &mut Builder, rid: &str, label: &str, value: Option<String>, unit: Unit| {
        value
            .filter(|t| !t.trim().is_empty())
            .and_then(|t| {
                b.text(
                    format!("PROF-{}", rid.to_ascii_uppercase()),
                    "profile",
                    label.into(),
                    &t,
                    unit,
                    Grade::A,
                    "기업 기준 정보 (저장 분석 identity)".into(),
                    None,
                    at,
                )
            })
            .ok_or_else(|| {
                cause(
                    "PROFILE_FIELD_MISSING",
                    format!("저장 분석 identity 에 {label} 없음"),
                )
            })
    };
    // KR DART corp_class: Y = 유가증권시장, K = 코스닥, N = 코넥스; stage 1 states the board by
    // name (KOSPI, KOSDAQ, NASDAQ, NYSE).
    let exchange = identity("corp_class").and_then(Value::as_str).map(|c| {
        match (s.market, c) {
            (MarketId::Kr, "Y") => "KOSPI",
            (MarketId::Kr, "K") => "KOSDAQ",
            (MarketId::Kr, "N") => "KONEX",
            (_, other) => other,
        }
        .to_owned()
    });
    let fiscal_month = identity("fiscal_month")
        .and_then(Value::as_i64)
        .map(|m| format!("{m}월"));
    let facts: Vec<&Value> = doc_array(doc, &["business_facts"]);
    // Every business fact stays citable on its own (PROF-FACT-<i>); the overview cell joins them.
    let mut overview = Vec::new();
    for (i, fact) in facts.iter().take(6).enumerate() {
        let t = fact
            .get("text")
            .and_then(Value::as_str)
            .or_else(|| fact.as_str())
            .unwrap_or("");
        if b.text(
            format!("PROF-FACT-{i}"),
            "profile",
            "사업 내용 (공시 발췌)".into(),
            t,
            Unit::Text,
            Grade::A,
            format!("사업보고서 {}", str_of(fact, "receipt_no")),
            fact.get("source_url")
                .and_then(Value::as_str)
                .map(str::to_owned),
            at,
        )
        .is_some()
        {
            overview.push(t.trim().to_owned());
        }
    }
    let rows = vec![
        row(
            "exchange",
            "시장",
            vec![text(b, "exchange", "시장", exchange, Unit::Text)],
        ),
        row(
            "sector",
            "업종",
            vec![text(
                b,
                "sector",
                "업종",
                identity("sector")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                Unit::Text,
            )],
        ),
        row(
            "industry",
            "산업",
            vec![text(
                b,
                "industry",
                "산업",
                identity("industry")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                Unit::Text,
            )],
        ),
        row(
            "listed_on",
            "상장일",
            vec![Err(cause(
                "PROFILE_FIELD_NOT_PRODUCED",
                "상장일 — 종목 기준 정보의 상장일 필드를 아직 싣지 않음",
            ))],
        ),
        row(
            "fiscal_year_end",
            "결산월",
            vec![text(
                b,
                "fiscal_year_end",
                "결산월",
                fiscal_month,
                Unit::Text,
            )],
        ),
        row(
            "employees",
            "임직원 수",
            vec![Err(cause(
                "PROFILE_FIELD_NOT_PRODUCED",
                "임직원 수 — 사업보고서 직원 현황 / 10-K 를 아직 읽지 않음",
            ))],
        ),
        row(
            "description",
            "사업 개요",
            vec![text(
                b,
                "description",
                "사업 개요 (공시 발췌 모음)",
                (!overview.is_empty()).then(|| overview.join("\n")),
                Unit::Text,
            )],
        ),
    ];
    b.ok("profile");
    b.table(table(
        "profile",
        "business",
        "기업 개요",
        &["profile"],
        vec![("value".into(), "값".into())],
        rows,
        None,
    ));
}
