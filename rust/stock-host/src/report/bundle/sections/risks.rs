//! Section `risks` (리스크): the filed risk factors and the filings and news with what the
//! disclosure kernel reads in each title (layout `risk_factors`, `risk_disclosures`).
//!
//! The risk factors are `risk_factors.v1`'s (RPT-N6): the company's own words, never a reading of
//! this system. KR prefers the 증권신고서 of the last year (its 투자위험요소, the risks the issuer
//! must disclose); without one it shows the 사업보고서's 위험관리 및 파생거래 and says on every row
//! and in the note that it is financial risk management, not a list of business risks. US shows
//! the latest 10-K's Item 1A. More than [`SHOWN`] risks: the categories in turn.
//!
//! A filing's category and effect are `stock_strategy::disclosure`'s reading of its public title
//! — the same kernel the runner gates on, read here only to say what the title is; nothing of the
//! runner's state (holdings, lots) enters the bundle.

use serde_json::Value;
use stock_analysis::report::contract::{Cause, DisclosureDigest, Grade, Unit};
use stock_analysis::risk_factors::{ANNUAL_DAYS, Kind, REGISTRATION_DAYS, RiskRow, TENK_DAYS};
use stock_domain::market::MarketId;
use stock_strategy::disclosure::{Classification, classify, classify_8k};

use super::{doc_array, local_today, str_of};
use crate::report::bundle::sources::{DigestProducer, Sources, filed_instant_ns};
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

/// The layout's most rows of `risk_disclosures` (`stock_analysis::report::layout`).
const RISK_DISCLOSURE_ROWS: usize = 20;

/// `GOOD` · `BAD` · `NEUTRAL` in words.
fn tone_word(code: &str) -> &'static str {
    match code {
        "GOOD" => "호재",
        "BAD" => "악재",
        _ => "중립",
    }
}

/// The row of the recent days' headline tone counts of `activity` (`news_activity`), when they are
/// stated; `false` when not (the counts could not be read — `blank_reason` says why).
fn news_tone_row(
    b: &mut Builder,
    activity: &serde_json::Map<String, Value>,
    rows: &mut Vec<stock_analysis::report::contract::Row>,
) -> bool {
    let count = |key: &str| activity.get(key).and_then(Value::as_i64);
    let (Some(items), Some(good), Some(bad), Some(neutral)) = (
        count("recent_items"),
        count("recent_good"),
        count("recent_bad"),
        count("recent_neutral"),
    ) else {
        return false;
    };
    let text = |key: &str| {
        activity
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
    };
    let Some(when) = filed_instant_ns(text("as_of")) else {
        return false;
    };
    let days = count("recent_days").unwrap_or_default();
    let source = format!("news_tone {}", text("tone_rule"));
    let summary =
        format!("최근 {days}일 뉴스 제목 {items}건 — 호재 {good} · 악재 {bad} · 중립 {neutral}");
    let cell = |b: &mut Builder, col: &str, label: &str, value: &str, unit: Unit| {
        b.text(
            format!("NEWS-TONE-{}", col.to_ascii_uppercase()),
            "news",
            label.to_owned(),
            value,
            unit,
            Grade::B,
            source.clone(),
            None,
            when,
        )
        .ok_or_else(|| cause("NOT_STATED", format!("{label} 없음")))
    };
    let end = text("window_end");
    let cells = vec![
        cell(b, "filed_on", "뉴스 어조 창 끝", end, Unit::Date),
        cell(b, "title", "뉴스 제목 어조 수", &summary, Unit::Text),
        cell(
            b,
            "category",
            "뉴스 어조 판정",
            tone_word(text("tone")),
            Unit::Text,
        ),
        Err(cause("NOT_APPLICABLE", "뉴스 — 공시 커널이 읽지 않음")),
        Err(cause("NOT_APPLICABLE", "뉴스 — 공시 커널이 읽지 않음")),
    ];
    rows.push(row("news_tone", &summary, cells));
    true
}

/// A producer silent this long has stopped: its schedule (KR and US, `plan/UI.md` semantic table)
/// never leaves a weekend or a one-market holiday this long without a run.
const DIGEST_IDLE_AFTER_NS: i64 = 72 * 3_600 * 1_000_000_000;

/// Why filings wait for their digest, when the producer says (`DisclosureDigest::cause`).
fn digest_cause(producer: &DigestProducer, now_ns: i64) -> Option<Cause> {
    if let Some((since, why)) = &producer.paused {
        return Some(cause(
            "DIGEST_PAUSED",
            format!("공시 요지 작업(로컬 모델) 정지 — {since}부터 · {why}"),
        ));
    }
    match producer.last_run_ns {
        None => Some(cause(
            "DIGEST_PRODUCER_IDLE",
            "공시 요지 작업의 산출이 없음",
        )),
        Some(at) if now_ns.saturating_sub(at) > DIGEST_IDLE_AFTER_NS => Some(cause(
            "DIGEST_PRODUCER_IDLE",
            format!(
                "공시 요지 작업의 마지막 산출 {} — 72시간 넘게 돌지 않음",
                crate::report::bundle::rfc3339_ns(at)
            ),
        )),
        Some(_) if producer.llm_status.as_deref() != Some("AVAILABLE") => Some(cause(
            "DIGEST_LLM_UNAVAILABLE",
            format!(
                "공시 요지 작업의 마지막 실행에 로컬 모델 없음 ({})",
                producer.llm_status.as_deref().unwrap_or("상태 미표기")
            ),
        )),
        Some(_) => None,
    }
}

/// The risks the table shows at most (the layout's).
const SHOWN: usize = 15;

/// The rows of the latest filing of `kind` among `known` filed on or after `since`, in the
/// filing's order; empty when none.
fn latest_filing<'a>(known: &[&'a RiskRow], kind: Kind, since: Option<i32>) -> Vec<&'a RiskRow> {
    let Some((_, receipt)) = known
        .iter()
        .filter(|r| r.kind == kind && since.is_none_or(|day| r.filed_on >= day))
        .map(|r| (r.filed_on, r.receipt_no.as_str()))
        .max()
    else {
        return Vec::new();
    };
    let mut rows: Vec<&RiskRow> = known
        .iter()
        .copied()
        .filter(|r| r.kind == kind && r.receipt_no == receipt)
        .collect();
    rows.sort_by_key(|r| r.line_no);
    rows
}

/// At most [`SHOWN`] of a filing's `rows`: the categories in turn, each its first items, shown in
/// the filing's order.
fn shown<'a>(rows: &[&'a RiskRow]) -> Vec<&'a RiskRow> {
    if rows.len() <= SHOWN {
        return rows.to_vec();
    }
    let mut categories: Vec<Option<&str>> = Vec::new();
    for r in rows {
        if !categories.contains(&r.category.as_deref()) {
            categories.push(r.category.as_deref());
        }
    }
    let mut taken = vec![false; rows.len()];
    let mut count = 0;
    for round in 0.. {
        let before = count;
        for category in &categories {
            if count == SHOWN {
                break;
            }
            if let Some(i) = (0..rows.len())
                .filter(|&i| rows[i].category.as_deref() == *category)
                .nth(round)
            {
                taken[i] = true;
                count += 1;
            }
        }
        if count == SHOWN || count == before {
            break;
        }
    }
    rows.iter()
        .zip(&taken)
        .filter(|(_, taken)| **taken)
        .map(|(r, _)| *r)
        .collect()
}

/// The filing's page: DART's viewer, SEC's filing folder (the CIK from the cache key).
fn filing_url(r: &RiskRow) -> Option<String> {
    match r.kind {
        Kind::InvestmentRisk | Kind::FinancialRiskManagement => Some(format!(
            "https://dart.fss.or.kr/dsaf001/main.do?rcpNo={}",
            r.receipt_no
        )),
        Kind::TenKRiskFactor => {
            let cik = r.source_revision.split('_').nth(1)?;
            Some(format!(
                "https://www.sec.gov/Archives/edgar/data/{cik}/{}/",
                r.receipt_no.replace('-', "")
            ))
        }
    }
}

/// The `risk_factors` table (module doc): KR the latest 증권신고서's 투자위험요소 of a year, else
/// the latest 사업보고서's 위험관리 및 파생거래 labelled as financial risk management; US the latest
/// 10-K's Item 1A. A section that names no item is the input's cause, its words quoted.
fn risk_factors(b: &mut Builder, s: &Sources) {
    let all = match &s.risk_factors {
        Ok(rows) => rows,
        Err(why) => {
            b.missing("risk_factors", &why.code, why.detail.clone());
            return;
        }
    };
    let known: Vec<&RiskRow> = all
        .iter()
        .filter(|r| r.available_at_ns <= s.as_of_ns)
        .collect();
    // The fetchers' windows: an older section is stale, its company no longer filing.
    let today = stock_analysis::time::date32(local_today(s));
    let filing = match s.market {
        MarketId::Kr => {
            let registration = latest_filing(
                &known,
                Kind::InvestmentRisk,
                Some(today - REGISTRATION_DAYS),
            );
            if registration.is_empty() {
                latest_filing(
                    &known,
                    Kind::FinancialRiskManagement,
                    Some(today - ANNUAL_DAYS),
                )
            } else {
                registration
            }
        }
        MarketId::Us => latest_filing(&known, Kind::TenKRiskFactor, Some(today - TENK_DAYS)),
    };
    let Some(first) = filing.first().copied() else {
        let window = match s.market {
            MarketId::Kr => {
                "1년 안 증권신고서의 투자위험요소도, 1년 3개월 안 사업보고서의 위험관리 절도"
            }
            MarketId::Us => "550일 안 10-K Item 1A 가",
        };
        match known
            .iter()
            .max_by(|x, y| (x.filed_on, &x.receipt_no).cmp(&(y.filed_on, &y.receipt_no)))
        {
            Some(last) => b.missing(
                "risk_factors",
                "RISK_FACTORS_STALE",
                format!(
                    "위험 요인 원장에 {window} 없음 — 마지막은 {} {} ({})",
                    last.document,
                    stock_analysis::time::date_label(last.filed_on),
                    last.receipt_no
                ),
            ),
            None => b.missing(
                "risk_factors",
                "RISK_FACTORS_NOT_AVAILABLE",
                format!("위험 요인 원장에 이 시점까지 공시된 {window} 없음"),
            ),
        }
        return;
    };
    let section = match first.kind {
        Kind::InvestmentRisk => "투자위험요소",
        Kind::FinancialRiskManagement => "위험관리 및 파생거래",
        Kind::TenKRiskFactor => "Item 1A Risk Factors",
    };
    let document = format!(
        "{} {} {section} ({})",
        first.document,
        stock_analysis::time::date_label(first.filed_on),
        first.receipt_no
    );
    if first.title.is_none() {
        // The section names no item: its own words say why (a pointer, "Not applicable").
        let words = first.excerpt.as_deref().unwrap_or_default();
        let fallback = if first.kind == Kind::FinancialRiskManagement {
            " — 1년 안 증권신고서도 없음"
        } else {
            ""
        };
        b.missing(
            "risk_factors",
            "RISK_SECTION_NO_ITEMS",
            format!("{document}: 항목 없이 \"{words}\"{fallback}"),
        );
        return;
    }
    let source = match first.kind {
        Kind::TenKRiskFactor => format!("SEC {}", first.receipt_no),
        _ => format!("DART {}", first.receipt_no),
    };
    let url = filing_url(first);
    let picked = shown(&filing);
    let mut rows = Vec::new();
    for r in &picked {
        let key = format!("{}-{}", r.receipt_no, r.line_no);
        let number = r.line_no + 1;
        let text = |b: &mut Builder, col: &str, what: &str, value: Option<&str>| match value
            .filter(|v| !v.trim().is_empty())
        {
            Some(value) => b
                .text(
                    format!("RISK-{key}-{}", col.to_ascii_uppercase()),
                    "risk_factors",
                    format!("위험 요인 {number}번 {what}"),
                    value,
                    Unit::Text,
                    Grade::A,
                    source.clone(),
                    url.clone(),
                    r.available_at_ns,
                )
                .ok_or_else(|| cause("NOT_COMPUTABLE", what.to_owned())),
            None => Err(cause("NOT_STATED", format!("문서에 {what} 없음"))),
        };
        // Financial risk management is labelled so on every row: it is not a business risk.
        let category = match r.kind {
            Kind::FinancialRiskManagement => Some(match r.category.as_deref() {
                Some(top) => format!("재무위험 관리 · {top}"),
                None => "재무위험 관리".to_owned(),
            }),
            _ => r.category.clone(),
        };
        let title = r.title.as_deref().unwrap_or_default();
        let cells = vec![
            text(b, "category", "구분", category.as_deref()),
            text(b, "title", "제목", Some(title)),
            text(b, "excerpt", "원문 발췌", r.excerpt.as_deref()),
            text(b, "source", "출처 문서", Some(document.as_str())),
        ];
        rows.push(row(&key, title, cells));
    }
    let mut note = match first.kind {
        Kind::InvestmentRisk => format!(
            "{document} — 회사가 증권신고서에 적은 투자위험(사업 · 회사 · 기타), 각 상자의 제목과 요약 문단"
        ),
        Kind::FinancialRiskManagement => format!(
            "{document} — 1년 안 증권신고서가 없어 사업보고서의 위험관리 절을 보임. 재무위험(신용 · 유동성 · 시장 · 자본)을 \
             관리하는 방법이며 사업 위험 요인 목록이 아님"
        ),
        Kind::TenKRiskFactor => format!(
            "{document} — 회사가 10-K Item 1A 에 적은 위험 요인, 각 제목과 본문 앞부분(원문 영어)"
        ),
    };
    if picked.len() < filing.len() {
        note.push_str(&format!(
            " · {}개 중 {}개 — 구분마다 앞에서부터 차례로",
            filing.len(),
            picked.len()
        ));
    }
    b.ok("risk_factors");
    b.table(table(
        "risk_factors",
        "risks",
        "위험 요인 (증권신고서 · 사업보고서 / 10-K Item 1A)",
        &["risk_factors"],
        vec![
            ("category".into(), "구분".into()),
            ("title".into(), "위험 요인".into()),
            ("excerpt".into(), "원문 발췌".into()),
            ("source".into(), "출처 문서".into()),
        ],
        rows,
        Some(note),
    ));
}

pub(super) fn fill(b: &mut Builder, s: &Sources) {
    risk_factors(b, s);
    let Ok(doc) = &s.doc else {
        b.missing("disclosures", "DEEP_ANALYSIS_MISSING", "저장 분석 없음");
        b.missing("news", "DEEP_ANALYSIS_MISSING", "저장 분석 없음");
        return;
    };
    let mut rows = Vec::new();
    let disclosures = doc_array(doc, &["disclosures"]);
    let mut seen = std::collections::BTreeSet::new();
    let (mut shown, mut digested) = (0u32, 0u32);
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
                // The category goes beside the label as its code: the desk's glossary words it.
                let finding = b.text(
                    format!("{id}-F{k}"),
                    "disclosures",
                    "공시 사실".to_owned(),
                    str_of(f, "text"),
                    Unit::Text,
                    Grade::A,
                    format!("{receipt} {}", str_of(f, "source_locator")),
                    None,
                    when,
                );
                if let Some(finding) = finding {
                    b.mark_finding(&finding, str_of(f, "category"));
                }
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
        shown += 1;
        digested += u32::from(digest.is_some());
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
    b.set_disclosure_digest(DisclosureDigest {
        total: shown,
        digested,
        pending: shown - digested,
        cause: (digested < shown)
            .then(|| digest_cause(&s.digests, s.as_of_ns))
            .flatten(),
    });
    let news = doc_array(doc, &["news"]);
    let not_a_filing = || -> Result<String, Cause> {
        Err(cause("NOT_APPLICABLE", "뉴스 — 공시 커널이 읽지 않음"))
    };
    // The headline tone the analysis stated (news_activity, `stock_analysis::news_tone`): each kept
    // item's tone by its key — a US fact's `source_revision` is its item key.
    let activity = doc.get("news_activity").and_then(Value::as_object);
    let tones: std::collections::BTreeMap<&str, (&str, Vec<&str>)> = activity
        .and_then(|a| a.get("items"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|item| {
            let terms = item
                .get("terms")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            (str_of(item, "id"), (str_of(item, "tone"), terms))
        })
        .collect();
    let rule = activity
        .and_then(|a| a.get("tone_rule"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    // The recent days' tone counts first: KR's only news in the document (the Naver terms K1 keep
    // no article in it), US's ahead of its titles; the titles take what the layout's rows leave.
    // KR: the document's news is Naver search's (K1), whose terms (2.3) bar feeding its data or
    // anything derived from it — the tone counts too — to an AI (docs/research/
    // 2026-10-18-source-terms-addendum.md): nothing of it enters the bundle (정민님 2026-11-03).
    let kr_naver = s.market == MarketId::Kr;
    let summarised = !kr_naver && activity.is_some_and(|a| news_tone_row(b, a, &mut rows));
    let room = if kr_naver {
        0
    } else {
        RISK_DISCLOSURE_ROWS.saturating_sub(rows.len()).min(6)
    };
    for (i, n) in news.iter().take(room).enumerate() {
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
        let tone = match tones.get(str_of(n, "source_revision")) {
            Some((code, terms)) => {
                let word = tone_word(code);
                let label = if terms.is_empty() {
                    word.to_owned()
                } else {
                    format!("{word} ({})", terms.join(" · "))
                };
                b.text(
                    id("category"),
                    "news",
                    "뉴스 제목 어조".into(),
                    &label,
                    Unit::Text,
                    Grade::B,
                    format!("news_tone {rule}"),
                    None,
                    when,
                )
                .ok_or_else(|| cause("NOT_STATED", "뉴스 제목 어조 없음"))
            }
            // A document before the tone (no news_activity): no reading, as before.
            None if activity.is_none() => not_a_filing(),
            None => Err(cause(
                "NOT_STATED",
                "저장 분석의 news_activity 항목 목록에 없는 기사",
            )),
        };
        rows.push(row(
            &format!("news{i}"),
            str_of(n, "title"),
            vec![date, title, tone, not_a_filing(), not_a_filing()],
        ));
    }
    if kr_naver {
        b.missing(
            "news",
            "NOT_AN_AI_INPUT",
            "국장 뉴스(네이버 검색 수집분)는 약관(K1 §2.3)상 가공·파생물까지 AI 입력 금지 — 제목·어조 수를 넣지 않음",
        );
    } else if news.is_empty() && activity.is_none() {
        b.missing("news", "NEWS_EMPTY", "저장 분석에 뉴스가 없음");
    } else if !summarised && news.is_empty() {
        let why = activity
            .and_then(|a| a.get("blank_reason"))
            .and_then(Value::as_str)
            .unwrap_or("news_activity 의 최근 창 수 없음");
        b.missing(
            "news",
            "REPORT_NEWS_TONE_NOT_COUNTED",
            format!("최근 뉴스 제목 어조 수를 셀 수 없음 — {why}"),
        );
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
            "공시 = A(1차), 뉴스 제목 = B(2차). 분류·효과 = 공시 제목에 대한 공시 커널의 읽기, 뉴스의 분류 = 제목 \
             어조 사전(호재 · 악재 · 중립, 코드 규칙)의 읽기. 로컬 모델 요약은 맥락(L)으로만 — 인용 근거 아님"
                .into(),
        ),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_digest_cause_names_the_pause_first_then_silence_then_the_model() {
        let now = 100 * 3_600 * 1_000_000_000;
        let mut producer = DigestProducer {
            last_run_ns: Some(now - 1),
            llm_status: Some("AVAILABLE".into()),
            paused: None,
        };
        assert_eq!(
            digest_cause(&producer, now),
            None,
            "running: the rest wait their turn"
        );
        producer.llm_status = Some("UNAVAILABLE".into());
        assert_eq!(
            digest_cause(&producer, now).map(|c| c.code),
            Some("DIGEST_LLM_UNAVAILABLE".to_owned())
        );
        producer.last_run_ns = Some(now - DIGEST_IDLE_AFTER_NS - 1);
        assert_eq!(
            digest_cause(&producer, now).map(|c| c.code),
            Some("DIGEST_PRODUCER_IDLE".to_owned())
        );
        producer.paused = Some(("2026-10-05T02:10:04Z".into(), "개발 기간 정지".into()));
        let paused = digest_cause(&producer, now).expect("paused");
        assert_eq!(paused.code, "DIGEST_PAUSED");
        assert!(paused.detail.contains("2026-10-05") && paused.detail.contains("개발 기간 정지"));
    }

    fn risk(kind: Kind, receipt: &str, line_no: i32, filed_on: i32, category: &str) -> RiskRow {
        RiskRow {
            instrument_id: "000001".to_owned(),
            market: "KR".to_owned(),
            kind,
            receipt_no: receipt.to_owned(),
            line_no,
            category: Some(category.to_owned()),
            title: Some(format!("위험 {line_no}")),
            excerpt: Some("본문".to_owned()),
            document: "증권신고서(지분증권)".to_owned(),
            filed_on,
            available_at_ns: 0,
            source_id: "dart_riskdoc".to_owned(),
            source_revision: format!("riskdoc_{receipt}"),
            rule_version: "r".to_owned(),
            computed_at_ns: 0,
        }
    }

    /// The latest filing of a kind within the window is the table's, in the filing's order; past
    /// fifteen risks the categories take turns, each its first ones, shown in the filing's order.
    #[test]
    fn the_latest_filing_shows_its_categories_in_turn() {
        let mut rows = vec![risk(
            Kind::InvestmentRisk,
            "20250101000001",
            0,
            100,
            "사업위험",
        )];
        let mut line = 0;
        for (category, count) in [("사업위험", 10), ("회사위험", 9), ("기타위험", 14)] {
            for _ in 0..count {
                rows.push(risk(
                    Kind::InvestmentRisk,
                    "20260818000282",
                    line,
                    200,
                    category,
                ));
                line += 1;
            }
        }
        rows.push(risk(
            Kind::FinancialRiskManagement,
            "20260813000607",
            0,
            210,
            "위험관리",
        ));
        rows.reverse();
        let known: Vec<&RiskRow> = rows.iter().collect();
        let filing = latest_filing(&known, Kind::InvestmentRisk, Some(150));
        assert_eq!(filing.len(), 33);
        assert!(filing.windows(2).all(|w| w[0].line_no < w[1].line_no));
        assert!(filing.iter().all(|r| r.receipt_no == "20260818000282"));
        assert!(latest_filing(&known, Kind::InvestmentRisk, Some(201)).is_empty());
        assert_eq!(
            latest_filing(&known, Kind::FinancialRiskManagement, None).len(),
            1
        );
        let picked = shown(&filing);
        assert_eq!(picked.len(), SHOWN);
        assert!(picked.windows(2).all(|w| w[0].line_no < w[1].line_no));
        for category in ["사업위험", "회사위험", "기타위험"] {
            assert_eq!(
                picked
                    .iter()
                    .filter(|r| r.category.as_deref() == Some(category))
                    .count(),
                5,
                "{category}"
            );
        }
        assert_eq!(shown(&filing[..4]).len(), 4);
        assert_eq!(
            filing_url(filing[0]).as_deref(),
            Some("https://dart.fss.or.kr/dsaf001/main.do?rcpNo=20260818000282")
        );
    }
}
