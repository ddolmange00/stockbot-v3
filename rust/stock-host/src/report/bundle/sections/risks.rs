//! Section `risks` (리스크): the filed risk factors and the filings and news with what the
//! disclosure kernel reads in each title (layout `risk_factors`, `risk_disclosures`).
//!
//! A filing's category and effect are `stock_strategy::disclosure`'s reading of its public title
//! — the same kernel the runner gates on, read here only to say what the title is; nothing of the
//! runner's state (holdings, lots) enters the bundle.

use serde_json::Value;
use stock_analysis::report::contract::{Cause, Grade, Unit};
use stock_strategy::disclosure::{Classification, classify, classify_8k};

use super::{doc_array, str_of};
use crate::report::bundle::sources::{Sources, filed_instant_ns};
use crate::report::bundle::{Builder, cause, row, table};

/// The kernel's effect of a classification, in words.
fn effect(c: &Classification) -> String {
    if c.reversed {
        return "제외 (정정·철회·해제)".into();
    }
    let mut parts = Vec::new();
    if c.blocks_entry() {
        parts.push("신규 매수 차단");
    }
    if c.exits() {
        parts.push("보유 청산");
    }
    if c.freezes() {
        parts.push("불타기 동결");
    }
    if parts.is_empty() {
        if c.severity > 0 {
            parts.push("촉매 (기록)");
        } else if c.warns() {
            parts.push("경고 (기록)");
        } else {
            parts.push("효과 없음");
        }
    }
    parts.join(" · ")
}

pub(super) fn fill(b: &mut Builder, s: &Sources) {
    b.missing(
        "risk_factors",
        "RISK_FACTORS_NOT_PRODUCED",
        "사업보고서 위험 절·10-K Item 1A 원문(risk_factors.v1, N6)이 아직 없음",
    );
    let Ok(doc) = &s.doc else {
        b.missing("disclosures", "DEEP_ANALYSIS_MISSING", "저장 분석 없음");
        b.missing("news", "DEEP_ANALYSIS_MISSING", "저장 분석 없음");
        return;
    };
    let mut rows = Vec::new();
    let disclosures = doc_array(doc, &["disclosures"]);
    let mut seen = std::collections::BTreeSet::new();
    for d in &disclosures {
        if rows.len() == 14 {
            break;
        }
        let filed = str_of(d, "filed_at");
        let receipt = str_of(d, "receipt_no");
        let Some(when) = filed_instant_ns(filed) else {
            continue;
        };
        if receipt.is_empty() || !seen.insert(receipt) {
            continue;
        }
        let title = str_of(d, "title");
        let reading = classify_8k(title).unwrap_or_else(|| classify(title));
        let source = format!("{} {receipt}", str_of(d, "form_type"));
        let url = d
            .get("source_url")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let text = |b: &mut Builder, col: &str, label: &str, value: &str, unit: Unit| {
            b.text(
                format!("DISC-{receipt}-{}", col.to_ascii_uppercase()),
                "disclosures",
                format!("공시 {label}"),
                value,
                unit,
                Grade::A,
                source.clone(),
                url.clone(),
                when,
            )
            .ok_or_else(|| cause("NOT_STATED", format!("공시 {label} 없음")))
        };
        let title_id = text(b, "title", "제목", title, Unit::Text);
        if let Ok(id) = &title_id {
            for (k, f) in d
                .get("findings")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .take(3)
                .enumerate()
            {
                b.text(
                    format!("{id}-F{k}"),
                    "disclosures",
                    format!("공시 사실 ({})", str_of(f, "category")),
                    str_of(f, "text"),
                    Unit::Text,
                    Grade::A,
                    format!("{receipt} {}", str_of(f, "source_locator")),
                    None,
                    when,
                );
            }
        }
        let digest = d
            .get("llm_digest")
            .and_then(|g| g.get("summary"))
            .and_then(Value::as_str)
            .filter(|t| !t.trim().is_empty());
        if let (Some(summary), Ok(id)) = (digest, &title_id) {
            b.context(
                format!("CTX-{id}"),
                id.clone(),
                "DISCLOSURE_DIGEST",
                summary,
            );
        }
        let digest_state = match digest {
            Some(_) => "요지 있음".to_owned(),
            None => match str_of(d, "llm_status") {
                "" => "요지 대기".to_owned(),
                status => format!("요지 대기 — {status}"),
            },
        };
        let date = filed.get(..10).unwrap_or(filed);
        let cells = vec![
            text(b, "filed_on", "날짜", date, Unit::Date),
            title_id,
            text(b, "category", "분류", reading.category, Unit::Text),
            text(b, "effect", "규칙 효과", &effect(&reading), Unit::Text),
            text(b, "digest", "요지 상태", &digest_state, Unit::Text),
        ];
        rows.push(row(receipt, title, cells));
    }
    if disclosures.is_empty() {
        b.missing(
            "disclosures",
            "DISCLOSURES_EMPTY",
            "저장 분석에 공시가 없음",
        );
    } else {
        b.ok("disclosures");
    }
    let news = doc_array(doc, &["news"]);
    let not_a_filing = || -> Result<String, Cause> {
        Err(cause("NOT_APPLICABLE", "뉴스 — 공시 커널이 읽지 않음"))
    };
    for (i, n) in news.iter().take(6).enumerate() {
        let published = str_of(n, "published_at");
        let Some(when) = filed_instant_ns(published) else {
            continue;
        };
        let id = |col: &str| format!("NEWS-{i}-{}", col.to_ascii_uppercase());
        let source = str_of(n, "source").to_owned();
        let url = n.get("url").and_then(Value::as_str).map(str::to_owned);
        let title = b
            .text(
                id("title"),
                "news",
                format!("뉴스 제목 ({source}, {published})"),
                str_of(n, "title"),
                Unit::Text,
                Grade::B,
                source.clone(),
                url.clone(),
                when,
            )
            .ok_or_else(|| cause("NOT_STATED", "뉴스 제목 없음"));
        let date = b
            .text(
                id("filed_on"),
                "news",
                "뉴스 날짜".into(),
                published.get(..10).unwrap_or(published),
                Unit::Date,
                Grade::B,
                source,
                url,
                when,
            )
            .ok_or_else(|| cause("NOT_STATED", "뉴스 날짜 없음"));
        rows.push(row(
            &format!("news{i}"),
            str_of(n, "title"),
            vec![date, title, not_a_filing(), not_a_filing(), not_a_filing()],
        ));
    }
    if news.is_empty() {
        b.missing("news", "NEWS_EMPTY", "저장 분석에 뉴스가 없음");
    } else {
        b.ok("news");
    }
    b.table(table(
        "risk_disclosures",
        "risks",
        "공시 · 뉴스",
        &["disclosures", "news"],
        vec![
            ("filed_on".into(), "날짜".into()),
            ("title".into(), "제목".into()),
            ("category".into(), "분류".into()),
            ("effect".into(), "규칙 효과 (차단 · 청산 · 동결 · 경고 · 촉매 · 제외)".into()),
            ("digest".into(), "요지 상태".into()),
        ],
        rows,
        Some(
            "공시 = A(1차), 뉴스 제목 = B(2차). 분류·효과 = 공시 제목에 대한 공시 커널의 읽기. 로컬 모델 요약은 \
             맥락(L)으로만 — 인용 근거 아님"
                .into(),
        ),
    ));
}
