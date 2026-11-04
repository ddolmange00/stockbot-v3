//! `disclosures` — the KR filings of the last [`LOOKBACK_DAYS`] read from the lakes, the retired
//! Python's `build_dart_disclosures_load` (`dart_analysis_loaders.py`) rule for rule (pinned by
//! `tests/fixtures/company_kr/disclosures_parity.json`), instead of the per-company DART list,
//! document and structured calls of every analysis:
//!
//! * The list: the filer's `dart_filings.v1` filings received in the [`HISTORY_DAYS`] before the
//!   cutoff's Seoul day and listed by the cutoff ([`Batch`](super::Batch)`.dart`, read once a
//!   batch); the last [`LOOKBACK_DAYS`] are the section's rows, the whole history finds the
//!   periodic report the audit opinion belongs to.
//! * Each title read once ([`enrich`] — `dart_disclosure_enrich.py`: its kind, the kernel's
//!   category and severity (`stock_strategy::disclosure::classify`, the runner's reading), the risk
//!   level, a one-line summary of the title's own words, the action and the sector focus).
//! * Originals: the [`MAX_DOCUMENTS`] riskiest ([`document_receipts`] — one rule, the collector
//!   `stock-filings dart-documents` fetches the same receipts) read from `filing_documents.v1` KR
//!   (parser [`dart_metrics::PARSER_REVISION`], written by the cutoff): bounded findings
//!   ([`crate::filing_findings::build_filing_findings`], market-neutral), a supply contract's or a
//!   preliminary result's numbers ([`dart_metrics`]), the source revision pinned by the original's
//!   fingerprint, the cached local-model digest when one of that original, model and prompt was
//!   produced (cache only — no model is called). A chosen filing whose original is not kept yet is
//!   `METADATA_ONLY` (the collector has not fetched it), a kept empty original `FETCH_FAILED`
//!   (DART had no document — the Python's rule), the rest `NOT_REQUESTED`.
//! * Structured risk ([`Structured`] — `dart_structured_risk.py`): the four hard events
//!   (`dfOcr` · `ctrcvsBgrq` · `bsnSp` · `dsRsOcr`) of the window from `events.v1` `dart_ds005`, and
//!   the audit opinion of the latest annual report (else the latest periodic one) from the
//!   provider cache (`structured_accnutAdtorNmNdAdtOpinion_<digest>`, the Python's key — the
//!   collector keeps it): merged into the filing of the same receipt or added as its own row.
//! * Rows sorted by the sector-weighted key ([`sort_key`]); the evidence's revision the Python's
//!   manifest; `LIVE`, or `STALE` when the list was not read completely through the day before the
//!   cutoff (the unread days named).
//!
//! # Deliberate differences
//!
//! * A delisting or a halt a merger, a share exchange or a tender offer caused reads as the kernel
//!   reads it (`delisting_merger` · `merger_halt` · `corporate_action_unfollowed`, lead 08
//!   2026-10-14); the Python kernel had no merger causes. Same kind (HARD), its own label.
//! * An audit row with a blank opinion cell is tagged `audit_opinion:BLANK_CELL` (the Python:
//!   `UNKNOWN`); a structured receipt that is PARTIAL names every unread endpoint, the audit's too
//!   (the Python fell back to `unknown`).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use stock_strategy::disclosure::{Classification, classify};

use crate::filing_findings::{
    Company, Finding, build_filing_findings, filing_analysis_lenses, findings_summary,
};
use crate::py_compat::{PyDict, PyValue, is_py_space, py_strip};
use crate::time::{date_label, date_of};

use super::dart_metrics::{self, head};
use super::{Evidence, Fail, Loaded, Outcome, Request, compact_sorted, kst_day, revision};

/// The evidence source.
pub const SOURCE: &str = "opendart_disclosure_list";
/// The evidence source with the structured endpoints.
pub const SOURCE_STRUCTURED: &str = "opendart_disclosure_list+structured_endpoints";
/// Days of filings shown (`disclosure_lookback_days`).
pub const LOOKBACK_DAYS: i32 = 90;
/// Days of filings read (`_DISCLOSURE_STATE_LOOKBACK_DAYS` — the periodic report's reach).
pub const HISTORY_DAYS: i32 = 450;
/// Originals read per company (`max_document_fetches`).
pub const MAX_DOCUMENTS: usize = 12;
/// The structured audit endpoint.
pub const AUDIT_ENDPOINT: &str = "accnutAdtorNmNdAdtOpinion";
/// The structured hard-event endpoints.
pub const HARD_EVENT_ENDPOINTS: [&str; 4] = ["dfOcr", "ctrcvsBgrq", "bsnSp", "dsRsOcr"];
/// The digest record's schema.
pub const DIGEST_SCHEMA: &str = "filing_llm_digest.v1";
/// The digest producer's model (`DEFAULT_LOCAL_LLM_MODEL`).
pub const DIGEST_MODEL: &str = "gemma4:12b";

// ── kinds and labels ────────────────────────────────────────────────────────────────────────

/// `KIND_HARD`.
pub const KIND_HARD: &str = "HARD";
/// `KIND_CAPITAL`.
pub const KIND_CAPITAL: &str = "CAPITAL";
/// `KIND_CATALYST`.
pub const KIND_CATALYST: &str = "CATALYST";
/// `KIND_EARNINGS`.
pub const KIND_EARNINGS: &str = "EARNINGS";
/// `KIND_OWNERSHIP`.
pub const KIND_OWNERSHIP: &str = "OWNERSHIP";
/// `KIND_OPS`.
pub const KIND_OPS: &str = "OPS";
/// `KIND_ROUTINE`.
pub const KIND_ROUTINE: &str = "ROUTINE";
/// `KIND_OTHER`.
pub const KIND_OTHER: &str = "OTHER";
/// `KIND_ORDER`.
pub const KIND_ORDER: [&str; 8] = [
    KIND_HARD,
    KIND_CAPITAL,
    KIND_CATALYST,
    KIND_EARNINGS,
    KIND_OWNERSHIP,
    KIND_OPS,
    KIND_OTHER,
    KIND_ROUTINE,
];

/// `KIND_LABEL_KO`.
pub fn kind_label(kind: &str) -> &str {
    match kind {
        KIND_HARD => "위험",
        KIND_CAPITAL => "자본·희석",
        KIND_CATALYST => "촉매",
        KIND_EARNINGS => "실적",
        KIND_OWNERSHIP => "지분",
        KIND_OPS => "운영·리스크",
        KIND_ROUTINE => "루틴",
        KIND_OTHER => "기타",
        other => other,
    }
}

/// `CATEGORY_LABEL_KO`, and the kernel's merger causes.
pub fn category_label(category: &str) -> Option<&'static str> {
    Some(match category {
        "audit_rejection" => "감사의견 거절·부적정",
        "embezzlement" => "횡령·배임",
        "delisting" => "상장폐지·관리종목",
        "bankruptcy" => "부도·회생",
        "trading_halt" => "거래정지",
        "capital_reduction" => "감자",
        "unfaithful_disclosure" => "불성실공시",
        "rights_issue" => "유상증자",
        "dilutive_bond" => "CB·BW 발행",
        "ownership_change" => "대량보유·최대주주",
        "inquiry" => "조회공시",
        "litigation" => "소송·가처분",
        "major_contract" => "공급·판매계약",
        "treasury_acquire" => "자사주 취득",
        "free_share" => "무상증자",
        "neutral" => "일반",
        "reversed" => "해제·철회(중화)",
        "delisting_merger" => "합병·공개매수 상장폐지",
        "corporate_action_cash_out" => "현금 합병 — 상장폐지, 증권사 정산 대기",
        "merger_halt" => "합병 심사 거래정지",
        "corporate_action_unfollowed" => "합병·주식교환(추적 불가)",
        _ => return None,
    })
}

const ROUTINE_MARKERS: [&str; 14] = [
    "임원ㆍ주요주주특정증권등소유상황보고서",
    "임원·주요주주특정증권등소유상황보고서",
    "대규모기업집단현황공시",
    "기업지배구조보고서공시",
    "지속가능경영보고서",
    "동일인등출자계열회사와의상품",
    "약관에의한금융거래",
    "기업설명회(IR)개최",
    "기업설명회개최",
    "분기보고서",
    "반기보고서",
    "사업보고서",
    "감사보고서",
    "연결감사보고서",
];

const EARNINGS_MARKERS: [&str; 6] = [
    "잠정실적",
    "영업(잠정)실적",
    "연결재무제표기준영업",
    "실적공시예고",
    "결산실적공시예고",
    "영업실적등에대한전망",
];

const CATALYST_MARKERS: [&str; 12] = [
    "투자판단관련주요경영사항",
    "단일판매ㆍ공급계약",
    "단일판매·공급계약",
    "공급계약체결",
    "수주",
    "특허",
    "품목허가",
    "임상",
    "신약",
    "기술이전",
    "라이선스",
    "계약체결",
];

const OPS_MARKERS: [&str; 14] = [
    "채무보증",
    "금전대여",
    "담보제공",
    "중대재해",
    "생산중단",
    "생산재개",
    "영업정지",
    "공장가동",
    "유형자산취득",
    "신규시설투자",
    "풍문또는보도에대한해명",
    "특수관계인에대한",
    "특수관계인으로부터",
    "특수관계인과의",
];

const CAPITAL_EXTRA_MARKERS: [&str; 12] = [
    "증권신고서",
    "투자설명서",
    "자기주식처분",
    "주식소각",
    "DR)발행",
    "증권예탁증권",
    "유상증자",
    "전환사채",
    "신주인수권부사채",
    "감자결정",
    "무상증자",
    "자기주식취득",
];

const OWNERSHIP_MARKERS: [&str; 6] = [
    "주식등의대량보유",
    "대량보유상황보고",
    "최대주주등소유주식변동",
    "최대주주변경",
    "공개매수",
    "임원ㆍ주요주주특정증권등거래계획",
];

/// `_ACTION_PATTERNS`: (needle, code, label), the first matching in this order.
const ACTION_PATTERNS: [(&str, &str, &str); 13] = [
    ("자진취하", "WITHDRAW", "자진취하"),
    ("취하", "WITHDRAW", "취하"),
    ("조기종료", "TERMINATE", "조기종료"),
    ("승인 만료", "EXPIRE", "승인 만료"),
    ("승인만료", "EXPIRE", "승인 만료"),
    ("품목허가 신청", "APPLY", "품목허가 신청"),
    ("허가 신청", "APPLY", "허가 신청"),
    ("시험계획 신청", "APPLY", "임상시험계획 신청"),
    ("변경신청", "AMEND", "변경신청"),
    ("승인", "APPROVE", "승인"),
    ("체결", "SIGN", "체결"),
    ("해지", "CANCEL", "해지"),
    ("해제", "LIFT", "해제"),
];

static PAREN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\(([^)]{4,200})\)").expect("a valid pattern"));
static YEAR_MONTH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^20\d{2}\.\d{2}$").expect("a valid pattern"));
static PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\[(?:기재정정|첨부정정|첨부추가|발행조건확정|연장결정|정정명령부과|정정제출요구)\]\s*",
    )
    .expect("a valid pattern")
});
static PERIODIC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?P<kind>사업|반기|분기)보고서\s*\(\s*(?P<year>\d{4})\.(?P<month>\d{2})\s*\)")
        .expect("a valid pattern")
});
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").expect("a valid pattern"));

// ── sector focus ────────────────────────────────────────────────────────────────────────────

/// `FOCUS_BIO`.
pub const FOCUS_BIO: &str = "bio";
/// `FOCUS_TECH`.
pub const FOCUS_TECH: &str = "tech";
/// `FOCUS_INDUSTRIAL`.
pub const FOCUS_INDUSTRIAL: &str = "industrial";
/// `FOCUS_FINANCE`.
pub const FOCUS_FINANCE: &str = "finance";
/// `FOCUS_CONSUMER`.
pub const FOCUS_CONSUMER: &str = "consumer";
/// `FOCUS_TRANSPORT`.
pub const FOCUS_TRANSPORT: &str = "transport";
/// `FOCUS_GENERAL`.
pub const FOCUS_GENERAL: &str = "general";

/// `resolve_sector_focus`: the KIS sector label (spaces dropped) → its focus.
pub fn resolve_sector_focus(sector: Option<&str>) -> &'static str {
    let s: String = sector.unwrap_or_default().replace(' ', "");
    let any = |tokens: &[&str]| tokens.iter().any(|t| s.contains(t));
    if s.is_empty() {
        FOCUS_GENERAL
    } else if any(&["제약", "바이오", "의료", "건강", "생명"]) {
        FOCUS_BIO
    } else if any(&[
        "전기·전자",
        "전기전자",
        "반도체",
        "소프트웨어",
        "인터넷",
        "통신",
        "IT",
        "디지털",
    ]) {
        FOCUS_TECH
    } else if any(&[
        "기계",
        "장비",
        "운송장비",
        "조선",
        "건설",
        "철강",
        "금속",
        "화학",
        "소재",
        "전기·가스",
        "전기가스",
    ]) {
        FOCUS_INDUSTRIAL
    } else if any(&["금융", "은행", "증권", "보험"]) {
        FOCUS_FINANCE
    } else if any(&[
        "음식료",
        "섬유",
        "의류",
        "유통",
        "서비스",
        "오락",
        "문화",
        "음식",
    ]) {
        FOCUS_CONSUMER
    } else if any(&["운송", "창고", "물류"]) {
        FOCUS_TRANSPORT
    } else {
        FOCUS_GENERAL
    }
}

/// `_FOCUS_KIND_WEIGHT[focus][kind]` (0 for a kind it does not weigh).
fn kind_weight(focus: &str, kind: &str) -> i64 {
    let table: [(&str, i64); 8] = match focus {
        FOCUS_BIO => [
            (KIND_HARD, 1100),
            (KIND_CATALYST, 920),
            (KIND_CAPITAL, 720),
            (KIND_EARNINGS, 640),
            (KIND_OPS, 520),
            (KIND_OWNERSHIP, 400),
            (KIND_OTHER, 200),
            (KIND_ROUTINE, 0),
        ],
        FOCUS_TECH => [
            (KIND_HARD, 1100),
            (KIND_CATALYST, 880),
            (KIND_EARNINGS, 760),
            (KIND_CAPITAL, 700),
            (KIND_OPS, 540),
            (KIND_OWNERSHIP, 420),
            (KIND_OTHER, 200),
            (KIND_ROUTINE, 0),
        ],
        FOCUS_INDUSTRIAL => [
            (KIND_HARD, 1100),
            (KIND_CATALYST, 900),
            (KIND_EARNINGS, 740),
            (KIND_OPS, 680),
            (KIND_CAPITAL, 640),
            (KIND_OWNERSHIP, 400),
            (KIND_OTHER, 200),
            (KIND_ROUTINE, 0),
        ],
        FOCUS_FINANCE => [
            (KIND_HARD, 1100),
            (KIND_CAPITAL, 860),
            (KIND_OWNERSHIP, 800),
            (KIND_EARNINGS, 720),
            (KIND_OPS, 500),
            (KIND_CATALYST, 420),
            (KIND_OTHER, 200),
            (KIND_ROUTINE, 0),
        ],
        FOCUS_CONSUMER => [
            (KIND_HARD, 1100),
            (KIND_EARNINGS, 820),
            (KIND_CAPITAL, 700),
            (KIND_CATALYST, 640),
            (KIND_OPS, 560),
            (KIND_OWNERSHIP, 420),
            (KIND_OTHER, 200),
            (KIND_ROUTINE, 0),
        ],
        FOCUS_TRANSPORT => [
            (KIND_HARD, 1100),
            (KIND_EARNINGS, 800),
            (KIND_OPS, 720),
            (KIND_CATALYST, 680),
            (KIND_CAPITAL, 640),
            (KIND_OWNERSHIP, 400),
            (KIND_OTHER, 200),
            (KIND_ROUTINE, 0),
        ],
        _ => [
            (KIND_HARD, 1100),
            (KIND_CAPITAL, 820),
            (KIND_CATALYST, 760),
            (KIND_EARNINGS, 700),
            (KIND_OPS, 560),
            (KIND_OWNERSHIP, 480),
            (KIND_OTHER, 220),
            (KIND_ROUTINE, 0),
        ],
    };
    table
        .iter()
        .find(|(k, _)| *k == kind)
        .map_or(0, |(_, w)| *w)
}

/// `_FOCUS_KIND_WHY[focus].get(kind)`.
fn kind_why(focus: &str, kind: &str) -> Option<&'static str> {
    Some(match (focus, kind) {
        (FOCUS_BIO, KIND_CATALYST) => "임상·허가·라이선스 등 파이프라인 이벤트",
        (FOCUS_BIO, KIND_CAPITAL) => "희석·자금조달이 연구비 런웨이에 직결",
        (FOCUS_BIO, KIND_EARNINGS) => "실적 가시성(아직 적자 구간이 흔함)",
        (FOCUS_BIO, KIND_HARD) => "존속·거래 가능 여부",
        (FOCUS_BIO, KIND_OPS) => "가동·안전·생산 이슈",
        (FOCUS_TECH, KIND_CATALYST) => "대형 공급·수주·기술 계약",
        (FOCUS_TECH, KIND_EARNINGS) => "사이클·가이던스 민감",
        (FOCUS_TECH, KIND_CAPITAL) => "설비·R&D 자금 조달",
        (FOCUS_TECH, KIND_HARD) => "존속·거래 가능 여부",
        (FOCUS_INDUSTRIAL, KIND_CATALYST) => "수주·공급계약이 실적의 선행지표",
        (FOCUS_INDUSTRIAL, KIND_OPS) => "생산·CAPEX·보증 부담",
        (FOCUS_INDUSTRIAL, KIND_EARNINGS) => "잠정실적·수주 반영",
        (FOCUS_INDUSTRIAL, KIND_HARD) => "존속·거래 가능 여부",
        (FOCUS_FINANCE, KIND_CAPITAL) => "자본비율·증자·사채",
        (FOCUS_FINANCE, KIND_OWNERSHIP) => "지배구조·지분 변동",
        (FOCUS_FINANCE, KIND_EARNINGS) => "실적·배당 가시성",
        (FOCUS_FINANCE, KIND_HARD) => "건전성·거래 가능 여부",
        (FOCUS_CONSUMER, KIND_EARNINGS) => "수요·마진 확인",
        (FOCUS_CONSUMER, KIND_CATALYST) => "계약·신제품 이벤트",
        (FOCUS_CONSUMER, KIND_CAPITAL) => "자금조달·자사주",
        (FOCUS_CONSUMER, KIND_HARD) => "존속·거래 가능 여부",
        (FOCUS_TRANSPORT, KIND_EARNINGS) => "운임·물동 민감 실적",
        (FOCUS_TRANSPORT, KIND_OPS) => "운항·설비·안전",
        (FOCUS_TRANSPORT, KIND_CATALYST) => "장기 운송·용선 계약",
        (FOCUS_TRANSPORT, KIND_HARD) => "존속·거래 가능 여부",
        (FOCUS_GENERAL, KIND_HARD) => "존속·거래 가능 여부",
        (FOCUS_GENERAL, KIND_CAPITAL) => "희석·자본 이벤트",
        (FOCUS_GENERAL, KIND_CATALYST) => "재료성 경영 공시",
        (FOCUS_GENERAL, KIND_EARNINGS) => "실적 공정공시",
        _ => return None,
    })
}

// ── the title ───────────────────────────────────────────────────────────────────────────────

/// `_risk_level(severity)`.
pub fn risk_level(severity: i16) -> &'static str {
    if severity <= -70 {
        "CRITICAL"
    } else if severity <= -40 {
        "RISK"
    } else if severity < 0 {
        "CAUTION"
    } else {
        "INFO"
    }
}

/// `_RISK_RANK`.
pub fn risk_rank(level: &str) -> i64 {
    match level {
        "CRITICAL" => 4,
        "RISK" => 3,
        "CAUTION" => 2,
        "INFO" => 1,
        _ => 0,
    }
}

fn strip_prefix(title: &str) -> String {
    PREFIX.replace(py_strip(title), "").into_owned()
}

fn detect_action(title: &str) -> (Option<&'static str>, Option<&'static str>) {
    ACTION_PATTERNS
        .iter()
        .find(|(needle, _, _)| title.contains(needle))
        .map_or((None, None), |(_, code, label)| (Some(*code), Some(*label)))
}

/// `_paren_payload`: the longest bracketed phrase of 4–200 characters that is not a `YYYY.MM`.
fn paren_payload(title: &str) -> Option<String> {
    let mut best: Option<String> = None;
    for m in PAREN.captures_iter(title) {
        let text = py_strip(m.get(1).map_or("", |g| g.as_str()));
        if text.is_empty() || YEAR_MONTH.is_match(text) {
            continue;
        }
        // Python's `max(key=len)`: the first of the longest.
        if best
            .as_ref()
            .is_none_or(|b| text.chars().count() > b.chars().count())
        {
            best = Some(text.to_string());
        }
    }
    best
}

/// `classify_disclosure_kind(title, classification)`.
pub fn classify_kind(title: &str, clf: &Classification) -> &'static str {
    let text = py_strip(title);
    if text.is_empty() {
        return KIND_OTHER;
    }
    let category = clf.category;
    if clf.blocks_entry()
        || clf.severity <= -40
        || matches!(
            category,
            "audit_rejection"
                | "embezzlement"
                | "delisting"
                | "bankruptcy"
                | "trading_halt"
                | "capital_reduction"
                | "unfaithful_disclosure"
                | "rights_issue"
                | "dilutive_bond"
        )
    {
        if matches!(
            category,
            "rights_issue"
                | "dilutive_bond"
                | "capital_reduction"
                | "treasury_acquire"
                | "free_share"
        ) {
            return KIND_CAPITAL;
        }
        if clf.severity <= -40 || clf.blocks_entry() {
            return KIND_HARD;
        }
    }
    let has = |markers: &[&str]| markers.iter().any(|m| text.contains(m));
    if has(&ROUTINE_MARKERS) {
        return KIND_ROUTINE;
    }
    if has(&EARNINGS_MARKERS) {
        return KIND_EARNINGS;
    }
    if category == "major_contract" || has(&CATALYST_MARKERS) {
        return KIND_CATALYST;
    }
    if category == "ownership_change" || has(&OWNERSHIP_MARKERS) {
        if text.contains("임원ㆍ주요주주특정증권등소유상황")
            || text.contains("임원·주요주주특정증권등소유상황")
        {
            return KIND_ROUTINE;
        }
        return KIND_OWNERSHIP;
    }
    if has(&CAPITAL_EXTRA_MARKERS) || matches!(category, "treasury_acquire" | "free_share") {
        return KIND_CAPITAL;
    }
    if has(&OPS_MARKERS) || matches!(category, "inquiry" | "litigation") {
        return KIND_OPS;
    }
    KIND_OTHER
}

/// `build_summary_line`: the title's own words rearranged (no estimated number).
pub fn summary_line(
    title: &str,
    kind: &str,
    clf: &Classification,
    action_label: Option<&str>,
) -> String {
    let clean = strip_prefix(title);
    let paren = paren_payload(&clean);
    let cat_base = |fallback: &'static str| -> String {
        if matches!(clf.category, "" | "neutral" | "reversed") {
            fallback.to_string()
        } else {
            category_label(clf.category)
                .filter(|l| !l.is_empty())
                .unwrap_or(fallback)
                .to_string()
        }
    };
    match kind {
        KIND_HARD => format!("{} — {}", cat_base("위험 공시"), head(&clean, 80)),
        KIND_CAPITAL => format!("{} — {}", cat_base("자본·희석 이벤트"), head(&clean, 80)),
        KIND_CATALYST => match (paren, action_label) {
            (Some(paren), label) => {
                let body = if paren.chars().count() <= 100 {
                    paren
                } else {
                    format!("{}…", head(&paren, 97))
                };
                format!("{}: {body}", label.unwrap_or("재료"))
            }
            (None, Some(label)) => format!("{label} — {}", head(&clean, 90)),
            (None, None) => format!("촉매 공시 — {}", head(&clean, 90)),
        },
        KIND_EARNINGS => format!("실적 관련 공시 — {}", head(&clean, 90)),
        KIND_OWNERSHIP => format!("지분·지배구조 변동 — {}", head(&clean, 90)),
        KIND_OPS => format!("운영·리스크 공시 — {}", head(&clean, 90)),
        KIND_ROUTINE => format!("정례 보고(요약 비대상) — {}", head(&clean, 60)),
        _ => head(&clean, 120),
    }
}

/// One title read (`EnrichedDisclosure`).
#[derive(Clone, Debug, PartialEq)]
pub struct Enriched {
    /// The kind ([`KIND_ORDER`]).
    pub kind: &'static str,
    /// The kernel's category.
    pub category: &'static str,
    /// The kernel's severity.
    pub severity: i16,
    /// [`risk_level`] of it.
    pub risk_level: &'static str,
    /// [`summary_line`].
    pub summary_line: String,
    /// The action code.
    pub action: Option<&'static str>,
    /// The action's words.
    pub action_label: Option<&'static str>,
    /// `kind:` · `cat:` · `focus:` · `action:` · `action_ko:` · `why:` · `kw:` (unique).
    pub filing_items: Vec<String>,
    /// [`kind_label`].
    pub kind_label: String,
    /// [`category_label`] (else the category).
    pub category_label: String,
    /// Why the kind matters to the sector.
    pub why_for_sector: Option<&'static str>,
}

/// `enrich_disclosure_title(title, sector=…)`.
pub fn enrich(title: &str, sector: Option<&str>) -> Enriched {
    let text = py_strip(title);
    let clf = classify(text);
    let kind = classify_kind(text, &clf);
    let (action, action_label) = detect_action(text);
    let summary = summary_line(text, kind, &clf, action_label);
    let focus = resolve_sector_focus(sector);
    let why = kind_why(focus, kind);
    let mut items: Vec<String> = vec![
        format!("kind:{kind}"),
        format!("cat:{}", clf.category),
        format!("focus:{focus}"),
    ];
    if let Some(action) = action {
        items.push(format!("action:{action}"));
    }
    if let Some(label) = action_label {
        items.push(format!("action_ko:{label}"));
    }
    if let Some(why) = why {
        items.push(format!("why:{why}"));
    }
    if !clf.matched_keyword.is_empty() {
        items.push(format!("kw:{}", clf.matched_keyword));
    }
    let mut unique: Vec<String> = Vec::new();
    for item in items {
        let token = py_strip(&item).to_string();
        if !token.is_empty() && !unique.contains(&token) {
            unique.push(token);
        }
    }
    Enriched {
        kind,
        category: clf.category,
        severity: clf.severity,
        risk_level: risk_level(clf.severity),
        summary_line: summary,
        action,
        action_label,
        filing_items: unique,
        kind_label: kind_label(kind).to_string(),
        category_label: category_label(clf.category)
            .unwrap_or(clf.category)
            .to_string(),
        why_for_sector: why,
    }
}

/// `sector_priority_score(kind, sector=…, action=…, category=…)`.
pub fn sector_priority_score(
    kind: &str,
    sector: Option<&str>,
    action: Option<&str>,
    category: &str,
) -> i64 {
    let focus = resolve_sector_focus(sector);
    let mut score = kind_weight(focus, kind);
    if focus == FOCUS_BIO
        && kind == KIND_CATALYST
        && action.is_some_and(|a| {
            matches!(
                a,
                "APPLY" | "APPROVE" | "WITHDRAW" | "TERMINATE" | "EXPIRE" | "AMEND"
            )
        })
    {
        score += 50;
    }
    if (focus == FOCUS_INDUSTRIAL || focus == FOCUS_TECH) && category == "major_contract" {
        score += 60;
    }
    if focus == FOCUS_FINANCE && kind == KIND_OWNERSHIP {
        score += 40;
    }
    if action.is_some_and(|a| matches!(a, "WITHDRAW" | "TERMINATE" | "EXPIRE" | "CANCEL")) {
        score += 30;
    }
    score
}

/// `KIND_ORDER.index(kind)`, 50 outside it.
pub fn kind_rank(kind: &str) -> usize {
    KIND_ORDER.iter().position(|k| *k == kind).unwrap_or(50)
}

/// `sort_enriched_key(...)`: `(-score, kind rank, filed_at, receipt)` ascending (the code's order
/// — the filing day ascending, whatever the Python comment says).
pub fn sort_key(
    kind: &str,
    filed_at: &str,
    sector: Option<&str>,
    action: Option<&str>,
    category: &str,
    receipt_no: &str,
) -> (i64, usize, String, String) {
    (
        -sector_priority_score(kind, sector, action, category),
        kind_rank(kind),
        filed_at.to_string(),
        receipt_no.to_string(),
    )
}

/// `dart_viewer_url`.
pub fn viewer_url(receipt_no: &str) -> String {
    format!("https://dart.fss.or.kr/dsaf001/main.do?rcpNo={receipt_no}")
}

// ── the filings and the originals ───────────────────────────────────────────────────────────

/// One listed filing (`DisclosureRecord`): the title, the receipt day `YYYYMMDD`, the receipt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// `report_nm`.
    pub report_nm: String,
    /// `rcept_dt` (`YYYYMMDD`).
    pub rcept_dt: String,
    /// `rcept_no`.
    pub rcept_no: String,
}

impl Record {
    fn valid(&self) -> bool {
        self.rcept_no.len() == 14
            && self.rcept_no.bytes().all(|b| b.is_ascii_digit())
            && self.rcept_dt.len() == 8
            && self.rcept_dt.bytes().all(|b| b.is_ascii_digit())
    }

    /// `rcept_dt` as `YYYY-MM-DDT00:00:00+09:00`.
    fn filed_at(&self) -> String {
        stamp(&self.rcept_dt)
    }
}

fn stamp(day: &str) -> String {
    format!(
        "{}-{}-{}T00:00:00+09:00",
        &day[..4.min(day.len())],
        day.get(4..6).unwrap_or_default(),
        day.get(6..8).unwrap_or_default()
    )
}

/// The record of a `dart_filings.v1` filing row.
pub fn record_of(row: &crate::dart_filings::FilingRow) -> Option<Record> {
    Some(Record {
        report_nm: row.report_nm.clone()?,
        rcept_dt: date_of(row.rcept_dt)?.format("%Y%m%d").to_string(),
        rcept_no: row.rcept_no.clone()?,
    })
}

/// The receipts whose originals are read ([`MAX_DOCUMENTS`] — `build_dart_disclosures_load`'s
/// fetch budget): of the valid `records`, the riskiest titles first, then the latest receipt
/// day, then the receipt. The collector (`stock-filings dart-documents`) fetches these.
pub fn document_receipts(records: &[Record]) -> Vec<String> {
    let mut ranked: Vec<(i64, &str, &str)> = records
        .iter()
        .filter(|r| r.valid())
        .map(|r| {
            let clf = classify(py_strip(&r.report_nm));
            (
                risk_rank(risk_level(clf.severity)),
                r.rcept_dt.as_str(),
                r.rcept_no.as_str(),
            )
        })
        .collect();
    ranked.sort_by(|a, b| b.cmp(a));
    let mut out: Vec<String> = Vec::new();
    for (_, _, receipt) in ranked {
        if out.len() == MAX_DOCUMENTS {
            break;
        }
        if !out.iter().any(|r| r == receipt) {
            out.push(receipt.to_string());
        }
    }
    out
}

/// `document_fingerprint`: the first 16 hex of the original's sha256.
pub fn fingerprint(document: &str) -> String {
    hex::encode(Sha256::digest(document.as_bytes()))[..16].to_string()
}

/// The digest of a kept digest record (`load_filing_digest`): `FilingDigest.to_dict()` when the
/// record is of this schema, receipt, original, model and prompt, was produced, and its digest
/// keeps the contract; else none.
pub fn digest_of(record: &Value, receipt_no: &str, fingerprint: &str) -> Option<PyValue> {
    let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
    if text(record, "schema_version").as_deref() != Some(DIGEST_SCHEMA)
        || text(record, "receipt_no").as_deref() != Some(receipt_no)
        || text(record, "source_doc_fingerprint").as_deref() != Some(fingerprint)
        || text(record, "model").as_deref() != Some(DIGEST_MODEL)
        || text(record, "prompt_revision").as_deref()
            != Some(crate::score_formulas::filing_assessment::FILING_DIGEST_PROMPT_REVISION)
        || text(record, "status").as_deref() != Some("PRODUCED")
    {
        return None;
    }
    let digest = record.get("digest")?;
    let summary = text(digest, "summary")?;
    let filled = |s: &str| !py_strip(s).is_empty();
    if !filled(&summary) || summary.chars().count() > 600 {
        return None;
    }
    let strings = |key: &str| -> Option<Vec<String>> {
        match digest.get(key) {
            None => Some(Vec::new()),
            Some(Value::Array(items)) => items
                .iter()
                .map(|v| v.as_str().filter(|s| filled(s)).map(str::to_string))
                .collect(),
            Some(_) => None,
        }
    };
    let keywords = strings("keywords")?;
    let unique = |items: &[String]| {
        let set: BTreeSet<&String> = items.iter().collect();
        set.len() == items.len()
    };
    if !(1..=8).contains(&keywords.len())
        || keywords.iter().any(|k| k.chars().count() > 40)
        || !unique(&keywords)
    {
        return None;
    }
    let cited = strings("cited_finding_ids")?;
    if !unique(&cited) {
        return None;
    }
    let mut d = PyDict::new();
    d.set("summary", summary.as_str());
    d.set("keywords", PyValue::str_list(&keywords));
    for key in [
        "model",
        "prompt_revision",
        "source_doc_fingerprint",
        "created_at",
    ] {
        let value = text(digest, key).filter(|s| filled(s))?;
        if key == "created_at" && chrono::DateTime::parse_from_rfc3339(&value).is_err() {
            return None;
        }
        d.set(key, value.as_str());
    }
    if !cited.is_empty() {
        d.set("cited_finding_ids", PyValue::str_list(&cited));
    }
    Some(PyValue::Dict(d))
}

// ── structured risk ─────────────────────────────────────────────────────────────────────────

/// One structured fact (`DartStructuredRiskFact`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StructuredFact {
    /// The endpoint.
    pub endpoint: String,
    /// The receipt.
    pub receipt_no: String,
    /// The filing day (`YYYYMMDD`).
    pub filed_date: String,
    /// The category.
    pub category: String,
    /// The title.
    pub title: String,
    /// The risk level.
    pub risk_level: String,
    /// The severity.
    pub severity: i64,
    /// A deterministic block.
    pub block_entry: bool,
    /// The summary.
    pub summary: String,
    /// Its filing items.
    pub filing_items: Vec<String>,
}

/// The structured load (`DartStructuredRiskLoad`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Structured {
    /// The facts, newest first.
    pub facts: Vec<StructuredFact>,
    /// `(endpoint, OK · NO_DATA · UNAVAILABLE · NOT_COLLECTED · ERROR)`.
    pub statuses: Vec<(String, String)>,
    /// Why an endpoint is not usable.
    pub errors: Vec<String>,
}

impl Structured {
    /// `evaluation_status`: COMPLETE when the audit is OK and every event endpoint OK or NO_DATA.
    pub fn evaluation_status(&self) -> &'static str {
        let audit = self
            .statuses
            .iter()
            .find(|(e, _)| e == AUDIT_ENDPOINT)
            .map(|(_, s)| s.as_str());
        let others = self
            .statuses
            .iter()
            .filter(|(e, _)| e != AUDIT_ENDPOINT)
            .all(|(_, s)| matches!(s.as_str(), "OK" | "NO_DATA"));
        if audit == Some("OK") && others {
            "COMPLETE"
        } else {
            "PARTIAL"
        }
    }

    /// `coverage`: the usable endpoints' share.
    pub fn coverage(&self) -> f64 {
        if self.statuses.is_empty() {
            return 0.0;
        }
        let usable = self
            .statuses
            .iter()
            .filter(|(e, s)| {
                if e == AUDIT_ENDPOINT {
                    s == "OK"
                } else {
                    matches!(s.as_str(), "OK" | "NO_DATA")
                }
            })
            .count();
        usable as f64 / self.statuses.len() as f64
    }
}

/// The periodic report a list names (`PeriodicReportRef`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeriodicRef {
    /// Its receipt.
    pub receipt_no: String,
    /// Its receipt day (`YYYYMMDD`).
    pub filed_date: String,
    /// The business year it reports.
    pub business_year: String,
    /// DART's report code (`11011` annual …).
    pub report_code: String,
    /// Its title.
    pub report_name: String,
}

/// `latest_periodic_report(records, as_of=…)`: the latest annual, half or quarter report the list
/// names, received by `as_of` (`YYYYMMDD`).
pub fn latest_periodic_report(records: &[&Record], as_of: &str) -> Option<PeriodicRef> {
    let mut best: Option<PeriodicRef> = None;
    for record in records {
        if !record.valid() || record.rcept_dt.as_str() > as_of {
            continue;
        }
        let Some(m) = PERIODIC.captures(&record.report_nm) else {
            continue;
        };
        let (kind, year, month) = (&m["kind"], &m["year"], &m["month"]);
        let code = match (kind, month) {
            ("사업", "12") => "11011",
            ("반기", "06") => "11012",
            ("분기", "03") => "11013",
            ("분기", "09") => "11014",
            _ => continue,
        };
        let candidate = PeriodicRef {
            receipt_no: record.rcept_no.clone(),
            filed_date: record.rcept_dt.clone(),
            business_year: year.to_string(),
            report_code: code.to_string(),
            report_name: record.report_nm.clone(),
        };
        if best.as_ref().is_none_or(|b| {
            (candidate.filed_date.as_str(), candidate.receipt_no.as_str())
                > (b.filed_date.as_str(), b.receipt_no.as_str())
        }) {
            best = Some(candidate);
        }
    }
    best
}

/// The report the audit opinion belongs to: the latest annual one, else the latest periodic one.
pub fn audit_report(records: &[&Record], as_of: &str) -> Option<PeriodicRef> {
    let annual: Vec<&Record> = records
        .iter()
        .copied()
        .filter(|r| {
            PERIODIC
                .captures(&r.report_nm)
                .is_some_and(|m| &m["kind"] == "사업")
        })
        .collect();
    latest_periodic_report(&annual, as_of).or_else(|| latest_periodic_report(records, as_of))
}

/// `str(value or "")` of a JSON cell.
fn py_text(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(false)) => String::new(),
        Some(Value::Bool(true)) => "True".to_string(),
        Some(Value::Number(n)) => match (n.as_i64(), n.as_f64()) {
            (Some(0), _) => String::new(),
            (Some(i), _) => i.to_string(),
            (None, Some(0.0)) => String::new(),
            (None, Some(f)) => PyValue::Float(f).py_str(),
            _ => n.to_string(),
        },
        Some(other) => other.to_string(),
    }
}

/// `_bounded(value, limit=…)`: white space collapsed, at most `limit` characters (the last `…`).
fn bounded(value: Option<&Value>, limit: usize) -> String {
    let raw = py_text(value);
    let text = SPACES.replace_all(&raw, " ");
    let text = py_strip(&text);
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let cut: String = text.chars().take(limit - 1).collect();
    format!("{}…", cut.trim_end_matches(is_py_space))
}

/// `_valid_receipt(value, fallback=…)`.
fn valid_receipt(value: Option<&Value>, fallback: &str) -> String {
    let text = py_text(value);
    let text = py_strip(&text);
    let ok = |t: &str| t.len() == 14 && t.bytes().all(|b| b.is_ascii_digit());
    if ok(text) {
        text.to_string()
    } else if ok(fallback) {
        fallback.to_string()
    } else {
        String::new()
    }
}

/// `_audit_facts(rows, report, as_of=…)`.
pub fn audit_facts(rows: &[Value], report: &PeriodicRef, as_of: &str) -> Vec<StructuredFact> {
    let mut out = Vec::new();
    for row in rows {
        let year = py_text(row.get("bsns_year"));
        let year = if year.is_empty() {
            report.business_year.clone()
        } else {
            year
        };
        if year != report.business_year {
            continue;
        }
        let receipt = valid_receipt(row.get("rcept_no"), &report.receipt_no);
        let filed = if receipt.is_empty() {
            report.filed_date.clone()
        } else {
            receipt[..8].to_string()
        };
        if receipt.is_empty() || filed.as_str() > as_of {
            continue;
        }
        let opinion = bounded(row.get("adt_opinion"), 180);
        let auditor = bounded(row.get("adtor"), 180);
        let normalized: String = opinion.chars().filter(|c| !c.is_whitespace()).collect();
        let (severity, risk, block) =
            if normalized.contains("의견거절") || normalized.contains("부적정") {
                (-100, "CRITICAL", true)
            } else if normalized.contains("한정") {
                (-80, "CRITICAL", true)
            } else if normalized.contains("적정") {
                (0, "INFO", false)
            } else {
                (-40, "CAUTION", false)
            };
        let mut details: Vec<String> = Vec::new();
        for (field, label) in [
            ("adt_reprt_spcmnt_matter", "감사보고서 특기사항"),
            ("emphs_matter", "강조사항"),
            ("core_adt_matter", "핵심감사사항"),
        ] {
            let value = bounded(row.get(field), 220);
            if !value.is_empty() {
                details.push(format!("{label}: {value}"));
            }
        }
        let mut summary = format!(
            "감사의견: {}",
            if opinion.is_empty() {
                "미표기"
            } else {
                opinion.as_str()
            }
        );
        if !auditor.is_empty() {
            summary.push_str(&format!(" / 감사인: {auditor}"));
        }
        if !details.is_empty() {
            summary.push_str(&format!(" / {}", details.join(" / ")));
        }
        let mut items = vec![
            format!("structured_endpoint:{AUDIT_ENDPOINT}"),
            format!(
                "audit_opinion:{}",
                if opinion.is_empty() {
                    "BLANK_CELL"
                } else {
                    opinion.as_str()
                }
            ),
        ];
        if block {
            items.push("deterministic_block:audit_opinion".to_string());
        }
        out.push(StructuredFact {
            endpoint: AUDIT_ENDPOINT.to_string(),
            receipt_no: receipt,
            filed_date: filed,
            category: "audit_opinion".to_string(),
            title: format!("{} 감사의견", report.report_name),
            risk_level: risk.to_string(),
            severity,
            block_entry: block,
            summary: head(&summary, 900),
            filing_items: items,
        });
    }
    out
}

/// One event endpoint's detail fields: (DART field, label).
type Fields = &'static [(&'static str, &'static str)];

const DF_OCR_FIELDS: Fields = &[
    ("df_cn", "내용"),
    ("df_amt", "금액"),
    ("df_bnk", "금융기관"),
    ("dfd", "발생일"),
    ("df_rs", "사유"),
];
const CTRCVS_FIELDS: Fields = &[
    ("apcnt", "신청인"),
    ("cpct", "관할법원"),
    ("rq_rs", "신청사유"),
    ("rqd", "신청일"),
    ("ft_ctp_sc", "향후대책"),
];
const BSN_SP_FIELDS: Fields = &[
    ("bsnsp_rm", "영업정지분야"),
    ("bsnsp_amt", "영업정지금액"),
    ("sl_vs", "매출액대비"),
    ("bsnsp_cn", "영향"),
    ("bsnsp_rs", "사유"),
    ("ft_ctp", "향후대책"),
    ("bsnspd", "정지일"),
];
const DS_RS_FIELDS: Fields = &[("ds_rs", "해산사유"), ("ds_rsd", "발생일")];

/// `_EVENT_SPECS[endpoint]`: (category, title, fields).
fn event_spec(endpoint: &str) -> Option<(&'static str, &'static str, Fields)> {
    Some(match endpoint {
        "dfOcr" => ("default_occurrence", "채무불이행 발생", DF_OCR_FIELDS),
        "ctrcvsBgrq" => ("bankruptcy_receivership", "회생·파산 신청", CTRCVS_FIELDS),
        "bsnSp" => ("business_suspension", "영업정지", BSN_SP_FIELDS),
        "dsRsOcr" => ("dissolution", "해산사유 발생", DS_RS_FIELDS),
        _ => return None,
    })
}

/// `_event_facts(endpoint, rows, begin=…, as_of=…)`.
pub fn event_facts(
    endpoint: &str,
    rows: &[Value],
    begin: &str,
    as_of: &str,
) -> Vec<StructuredFact> {
    let Some((category, title, fields)) = event_spec(endpoint) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for row in rows {
        let receipt = valid_receipt(row.get("rcept_no"), "");
        if receipt.is_empty() {
            continue;
        }
        let filed = receipt[..8].to_string();
        if filed.as_str() < begin || filed.as_str() > as_of {
            continue;
        }
        let parts: Vec<String> = fields
            .iter()
            .filter_map(|(key, label)| {
                let value = bounded(row.get(*key), 220);
                (!value.is_empty()).then(|| format!("{label}: {value}"))
            })
            .collect();
        let summary = if parts.is_empty() {
            format!("{title} 구조화 공시(상세 필드 미표기)")
        } else {
            parts.join(" / ")
        };
        out.push(StructuredFact {
            endpoint: endpoint.to_string(),
            receipt_no: receipt,
            filed_date: filed,
            category: category.to_string(),
            title: title.to_string(),
            risk_level: "CRITICAL".to_string(),
            severity: -95,
            block_entry: true,
            summary: head(&summary, 900),
            filing_items: vec![
                format!("structured_endpoint:{endpoint}"),
                format!("deterministic_block:{category}"),
            ],
        });
    }
    out
}

/// The provider-cache key of the audit request of `corp_code` for `report` (the Python's:
/// `structured_<endpoint>_` + sha256 of `<endpoint>|<str(request)>`[:24], the request the sorted
/// parameters as a Python `dict`) and that request.
pub fn audit_cache_key(corp_code: &str, report: &PeriodicRef) -> (String, PyDict) {
    let mut request = PyDict::new();
    request.set("bsns_year", report.business_year.as_str());
    request.set("corp_code", corp_code);
    request.set("reprt_code", report.report_code.as_str());
    let text = format!(
        "{AUDIT_ENDPOINT}|{}",
        PyValue::Dict(request.clone()).py_repr()
    );
    let digest = &hex::encode(Sha256::digest(text.as_bytes()))[..24];
    (format!("structured_{AUDIT_ENDPOINT}_{digest}"), request)
}

/// The rows of a kept structured answer (`{"endpoint", "request", "payload"}`): `OK` with its
/// rows, `NO_DATA`, or why not.
pub fn cached_rows(record: &Value) -> std::result::Result<(Vec<Value>, &'static str), String> {
    let payload = record
        .get("payload")
        .filter(|p| p.is_object())
        .ok_or_else(|| "payload is not an object".to_string())?;
    match payload.get("status").and_then(Value::as_str) {
        Some("013") => Ok((Vec::new(), "NO_DATA")),
        Some("000") => match payload.get("list") {
            Some(Value::Array(rows)) => Ok((
                rows.iter().filter(|r| r.is_object()).cloned().collect(),
                "OK",
            )),
            _ => Err("status=000 without list".to_string()),
        },
        other => Err(format!("DART status={}", other.unwrap_or("None"))),
    }
}

// ── the section ─────────────────────────────────────────────────────────────────────────────

/// What the section reads beside the list (module doc).
#[derive(Clone, Debug, Default)]
pub struct Originals {
    /// The kept originals by receipt (of [`dart_metrics::PARSER_REVISION`], written by the cutoff).
    pub documents: HashMap<String, String>,
    /// The kept digest records by receipt (written by the cutoff).
    pub digests: HashMap<String, Value>,
}

fn structured_finding(fact: &StructuredFact) -> (Finding, String) {
    let digest = hex::encode(Sha256::digest(
        format!("{}|{}|{}", fact.receipt_no, fact.endpoint, fact.summary).as_bytes(),
    ))[..10]
        .to_string();
    let importance = if fact.block_entry {
        "CRITICAL"
    } else if fact.risk_level == "CAUTION" {
        "HIGH"
    } else {
        "INFO"
    };
    let finding = Finding {
        finding_id: format!(
            "F-{}-{digest}",
            crate::filing_findings::tail(&fact.receipt_no, 6)
        ),
        category: fact.category.clone(),
        importance: importance.to_string(),
        text: fact.summary.clone(),
        filing_item: Some(fact.endpoint.clone()),
        evidence_basis: Some("STRUCTURED".to_string()),
        source_locator: None,
        risk_level: Some(fact.risk_level.clone()),
        confirmation_status: Some("CONFIRMED".to_string()),
        impact_direction: Some(if fact.risk_level != "INFO" {
            "ADVERSE".to_string()
        } else {
            "UNKNOWN".to_string()
        }),
        extraction_revision: Some("dart_structured_risk.v1".to_string()),
        source_fingerprint: Some(digest.clone()),
    };
    let revision = format!(
        "dart:structured:{}:{}:{digest}",
        fact.endpoint, fact.receipt_no
    );
    (finding, revision)
}

/// One row before it is written (`DisclosureFact`).
#[derive(Clone, Debug)]
struct Row {
    receipt_no: String,
    title: String,
    filed_at: String,
    risk_level: String,
    source_revision: String,
    form_type: String,
    filing_items: Vec<String>,
    summary_line: Option<String>,
    document_status: &'static str,
    lenses: Vec<String>,
    findings: Vec<Finding>,
    blocks: Vec<String>,
    digest: Option<PyValue>,
}

impl Row {
    fn to_py(&self) -> PyValue {
        let mut d = PyDict::new();
        d.set("receipt_no", self.receipt_no.as_str());
        d.set("title", self.title.as_str());
        d.set("filed_at", self.filed_at.as_str());
        d.set("risk_level", self.risk_level.as_str());
        d.set("source_revision", self.source_revision.as_str());
        d.set("form_type", self.form_type.as_str());
        if !self.filing_items.is_empty() {
            d.set("filing_items", PyValue::str_list(&self.filing_items));
        }
        d.set("source_url", viewer_url(&self.receipt_no));
        if let Some(line) = &self.summary_line {
            d.set("summary_line", line.as_str());
        }
        d.set("document_status", self.document_status);
        if !self.lenses.is_empty() {
            d.set("analysis_lenses", PyValue::str_list(&self.lenses));
        }
        if !self.findings.is_empty() {
            d.set(
                "findings",
                PyValue::List(self.findings.iter().map(Finding::to_py).collect()),
            );
        }
        if !self.blocks.is_empty() {
            d.set(
                "deterministic_block_reasons",
                PyValue::str_list(&self.blocks),
            );
        }
        if let Some(digest) = &self.digest {
            d.set("llm_digest", digest.clone());
        }
        PyValue::Dict(d)
    }
}

fn push_unique(items: &mut Vec<String>, item: &str) {
    if !items.iter().any(|i| i == item) {
        items.push(item.to_string());
    }
}

/// The section's rows and evidence from the window's `records`, the `sector`, the kept
/// `originals` and the `structured` load (`build_dart_disclosures_load` — module doc); the
/// evidence as the Python states it (the lake notes are [`load`]'s).
pub fn assemble(
    request: &Request,
    records: &[Record],
    sector: Option<&str>,
    originals: &Originals,
    structured: Option<&Structured>,
) -> (Vec<PyValue>, Evidence) {
    let company = Company {
        sector,
        industry: None,
        market_cap_usd: None,
    };
    let lenses = filing_analysis_lenses(&company);
    let prepared: Vec<(&Record, Enriched)> = records
        .iter()
        .filter(|r| r.valid())
        .map(|r| (r, enrich(&r.report_nm, sector)))
        .collect();
    let mut wanted: BTreeSet<String> = document_receipts(records).into_iter().collect();
    let mut rows: Vec<Row> = Vec::new();
    for (record, enriched) in &prepared {
        let mut summary = Some(enriched.summary_line.clone());
        let mut items = enriched.filing_items.clone();
        let mut status: &'static str = "NOT_REQUESTED";
        let mut findings: Vec<Finding> = Vec::new();
        let mut document: Option<&str> = None;
        if wanted.remove(&record.rcept_no) {
            match originals.documents.get(&record.rcept_no) {
                None => status = "METADATA_ONLY",
                Some(html) => {
                    status = if html.is_empty() {
                        "FETCH_FAILED"
                    } else {
                        "PARSED"
                    };
                    findings =
                        build_filing_findings(html, &record.rcept_no, &company, 8, None, "BODY");
                    if let Some(line) = findings_summary(&findings, 3) {
                        summary = Some(line);
                    }
                    if dart_metrics::title_wants_supply_metrics(&record.report_nm) {
                        if let Some(supply) = dart_metrics::parse_supply_contract_html(html) {
                            summary = Some(supply.summary_line());
                            for tag in supply.filing_tags() {
                                push_unique(&mut items, &tag);
                            }
                        }
                    } else if dart_metrics::title_wants_earnings_metrics(&record.report_nm)
                        && let Some(earnings) = dart_metrics::parse_preliminary_earnings_html(html)
                    {
                        summary = Some(earnings.summary_line());
                        for tag in earnings.filing_tags() {
                            push_unique(&mut items, &tag);
                        }
                    }
                    document = (!html.is_empty()).then_some(html.as_str());
                }
            }
        }
        let mut source_revision = format!("dart:disclosure:{}", record.rcept_no);
        let mut digest = None;
        if let Some(html) = document {
            let print = fingerprint(html);
            source_revision.push(':');
            source_revision.push_str(&print);
            digest = originals
                .digests
                .get(&record.rcept_no)
                .and_then(|r| digest_of(r, &record.rcept_no, &print));
        }
        rows.push(Row {
            receipt_no: record.rcept_no.clone(),
            title: record.report_nm.clone(),
            filed_at: record.filed_at(),
            risk_level: enriched.risk_level.to_string(),
            source_revision,
            form_type: enriched.kind.to_string(),
            filing_items: items,
            summary_line: summary,
            document_status: status,
            lenses: lenses.clone(),
            findings,
            blocks: Vec::new(),
            digest,
        });
    }
    if let Some(load) = structured {
        let mut by_receipt: HashMap<String, usize> = rows
            .iter()
            .enumerate()
            .map(|(i, r)| (r.receipt_no.clone(), i))
            .collect();
        for fact in &load.facts {
            let (finding, revision) = structured_finding(fact);
            match by_receipt.get(&fact.receipt_no).copied() {
                None => {
                    rows.push(Row {
                        receipt_no: fact.receipt_no.clone(),
                        title: fact.title.clone(),
                        filed_at: stamp(&fact.filed_date),
                        risk_level: fact.risk_level.clone(),
                        source_revision: revision,
                        form_type: "STRUCTURED".to_string(),
                        filing_items: fact.filing_items.clone(),
                        summary_line: Some(fact.summary.clone()),
                        document_status: "STRUCTURED",
                        lenses: lenses.clone(),
                        findings: vec![finding],
                        blocks: if fact.block_entry {
                            vec![fact.category.clone()]
                        } else {
                            Vec::new()
                        },
                        digest: None,
                    });
                    by_receipt.insert(fact.receipt_no.clone(), rows.len() - 1);
                }
                Some(at) => {
                    let current = &mut rows[at];
                    if risk_rank(&fact.risk_level) > risk_rank(&current.risk_level) {
                        current.risk_level = fact.risk_level.clone();
                    }
                    current.source_revision = format!("{}+{revision}", current.source_revision);
                    for item in &fact.filing_items {
                        push_unique(&mut current.filing_items, item);
                    }
                    let line = match &current.summary_line {
                        Some(held) if !fact.block_entry && !held.is_empty() => {
                            format!("{held} | {}", fact.summary)
                        }
                        _ => fact.summary.clone(),
                    };
                    current.summary_line = Some(head(&line, 1200));
                    if current.document_status != "PARSED" {
                        current.document_status = "STRUCTURED";
                    }
                    if !current.findings.contains(&finding) {
                        current.findings.push(finding);
                    }
                    if fact.block_entry {
                        push_unique(&mut current.blocks, &fact.category);
                    }
                }
            }
        }
    }
    let item_of = |row: &Row, prefix: &str| -> Option<String> {
        row.filing_items
            .iter()
            .find_map(|i| i.strip_prefix(prefix).map(str::to_string))
    };
    rows.sort_by_cached_key(|row| {
        let action = item_of(row, "action:");
        let category = item_of(row, "cat:").unwrap_or_else(|| "neutral".to_string());
        sort_key(
            if row.form_type.is_empty() {
                KIND_OTHER
            } else {
                &row.form_type
            },
            &row.filed_at,
            sector,
            action.as_deref(),
            &category,
            &row.receipt_no,
        )
    });
    let members: Vec<String> = rows.iter().map(|r| r.source_revision.clone()).collect();
    let receipt = structured.map(|load| {
        let mut d = PyDict::new();
        d.set(
            "statuses",
            PyValue::List(
                load.statuses
                    .iter()
                    .map(|(e, s)| PyValue::str_list(&[e.as_str(), s.as_str()]))
                    .collect(),
            ),
        );
        d.set("errors", PyValue::str_list(&load.errors));
        d.set("evaluation_status", load.evaluation_status());
        PyValue::Dict(d)
    });
    let mut manifest = PyDict::new();
    manifest.set("symbol", request.symbol.as_str());
    manifest.set("pit_cutoff", request.pit_cutoff.as_str());
    manifest.set("sector", sector.unwrap_or_default());
    manifest.set("members", PyValue::str_list(&members));
    manifest.set("structured", receipt.unwrap_or(PyValue::Null));
    let rev = revision(
        "dart_disclosure_manifest_",
        &compact_sorted(&PyValue::Dict(manifest)),
    );
    let (coverage, blank) = match structured {
        None => (1.0, None),
        Some(load) => {
            let count = load.statuses.len() as f64;
            let coverage = (1.0 + load.coverage() * count) / (1.0 + count);
            let blank = (load.evaluation_status() == "PARTIAL").then(|| {
                let unread: Vec<String> = load
                    .statuses
                    .iter()
                    .filter(|(e, s)| {
                        !matches!(s.as_str(), "OK" | "NO_DATA")
                            || (e == AUDIT_ENDPOINT && s != "OK")
                    })
                    .map(|(e, s)| format!("{e}={s}"))
                    .collect();
                head(
                    &format!("구조화 공시 일부 미확인: {}", unread.join(", ")),
                    700,
                )
            });
            (coverage, blank)
        }
    };
    let evidence = Evidence::usable(
        "disclosures",
        if structured.is_some() {
            SOURCE_STRUCTURED
        } else {
            SOURCE
        },
        rev,
        members,
        &request.pit_cutoff,
        false,
        Some(coverage),
        blank,
    );
    (rows.iter().map(Row::to_py).collect(), evidence)
}

// ── the lakes ───────────────────────────────────────────────────────────────────────────────

/// The batch's KR filings list ([`read_lists`]): each corp's filings of the history window
/// (listed by the cutoff), and the receipt days every class was completely read on.
#[derive(Clone, Debug, Default)]
pub struct Lists {
    /// Corp code → its filings.
    pub by_corp: HashMap<String, Vec<crate::dart_filings::FilingRow>>,
    /// The days (`Date32`) whose every class had a complete read by the cutoff.
    pub complete_days: BTreeSet<i32>,
}

/// The `dart_filings.v1` months of the history window at the cutoff's Seoul day `day` read once
/// for `corps` (module doc).
///
/// # Errors
///
/// A partition that cannot be read.
pub fn read_lists(
    analysis: &std::path::Path,
    corps: &BTreeSet<String>,
    day: i32,
    cutoff_ns: i64,
) -> crate::error::Result<Lists> {
    let (Some(from), Some(to)) = (date_of(day - HISTORY_DAYS), date_of(day)) else {
        return Ok(Lists::default());
    };
    let mut out = Lists::default();
    let mut classes: BTreeMap<i32, usize> = BTreeMap::new();
    for month in crate::dart_filings::months(from, to) {
        for row in crate::dart_filings::read_month(analysis, &month)? {
            if row.is_read() {
                if row.is_complete() && row.available_at_ns <= cutoff_ns {
                    *classes.entry(row.rcept_dt).or_default() += 1;
                }
                continue;
            }
            if row.available_at_ns > cutoff_ns
                || row.rcept_dt < day - HISTORY_DAYS
                || row.rcept_dt > day
            {
                continue;
            }
            if let Some(corp) = row.corp_code.clone().filter(|c| corps.contains(c)) {
                out.by_corp.entry(corp).or_default().push(row);
            }
        }
    }
    out.complete_days = classes
        .into_iter()
        .filter(|(_, n)| *n == crate::dart_filings::CLASSES.len())
        .map(|(d, _)| d)
        .collect();
    Ok(out)
}

/// The structured load of the filer at the cutoff (module doc): the audit opinion from the
/// provider cache, the hard events from the batch's DS005 decisions.
fn structured_load(
    lakes: super::Lakes<'_>,
    request: &Request,
    batch: &super::Batch,
    filer: &super::issuer::Filer,
    history: &[&Record],
) -> Structured {
    let day = kst_day(request);
    let as_of = date_of(day).map_or_else(String::new, |d| d.format("%Y%m%d").to_string());
    let begin =
        date_of(day - LOOKBACK_DAYS).map_or_else(String::new, |d| d.format("%Y%m%d").to_string());
    let mut load = Structured::default();
    match audit_report(history, &as_of) {
        None => {
            load.statuses
                .push((AUDIT_ENDPOINT.to_string(), "UNAVAILABLE".to_string()));
            load.errors
                .push("latest_periodic_report_not_found".to_string());
        }
        Some(report) => {
            let (key, _) = audit_cache_key(&filer.corp_code, &report);
            let found =
                crate::provider_cache::get(lakes.analysis, "dart", std::slice::from_ref(&key));
            let status = match found {
                Err(e) => {
                    load.errors.push(
                        format!("{AUDIT_ENDPOINT}:LakeReadError:{e}")
                            .chars()
                            .take(300)
                            .collect(),
                    );
                    "ERROR"
                }
                Ok(found) => match found
                    .get(&key)
                    .filter(|row| row.written_at_ns <= request.cutoff_ns)
                {
                    None => {
                        load.errors.push(format!(
                            "{AUDIT_ENDPOINT}:NOT_COLLECTED:{} {}년 {} — stock-filings dart-documents",
                            report.report_name, report.business_year, report.receipt_no
                        ));
                        "NOT_COLLECTED"
                    }
                    Some(row) => match serde_json::from_str::<Value>(&row.record)
                        .map_err(|e| e.to_string())
                        .and_then(|record| cached_rows(&record))
                    {
                        Err(why) => {
                            load.errors.push(
                                format!("{AUDIT_ENDPOINT}:DartStructuredApiError:{why}")
                                    .chars()
                                    .take(300)
                                    .collect(),
                            );
                            "ERROR"
                        }
                        Ok((_, "NO_DATA")) => "NO_DATA",
                        Ok((rows, _)) => {
                            let facts = audit_facts(&rows, &report, &as_of);
                            if facts.is_empty() {
                                load.errors.push("audit_opinion_rows_unusable".to_string());
                                load.facts.extend(facts);
                                "UNAVAILABLE"
                            } else {
                                load.facts.extend(facts);
                                "OK"
                            }
                        }
                    },
                },
            };
            load.statuses
                .push((AUDIT_ENDPOINT.to_string(), status.to_string()));
        }
    }
    let decisions: std::result::Result<Vec<&super::governance::Decision>, String> =
        match (&batch.decisions, batch.filer_ids.get(&filer.code)) {
            (Err(why), _) => Err(why.clone()),
            (Ok(_), None) => Err(format!(
                "KR 심볼 마스터에 {} 의 영구 id 없음 — events dart_ds005 를 연결할 수 없음",
                filer.code
            )),
            (Ok(by), Some(id)) => Ok(by.get(id).map(|v| v.iter().collect()).unwrap_or_default()),
        };
    for endpoint in HARD_EVENT_ENDPOINTS {
        match &decisions {
            Err(why) => {
                load.statuses
                    .push((endpoint.to_string(), "ERROR".to_string()));
                load.errors
                    .push(format!("{endpoint}:{why}").chars().take(300).collect());
            }
            Ok(held) => {
                let mut found = false;
                for decision in held.iter().filter(|d| d.endpoint == endpoint) {
                    found = true;
                    let rows: Vec<Value> = if decision.detail.is_empty() {
                        // The list names the filing, its detail is not held: the filing stands.
                        vec![serde_json::json!({"rcept_no": decision.receipt})]
                    } else {
                        decision.detail.clone()
                    };
                    load.facts
                        .extend(event_facts(endpoint, &rows, &begin, &as_of));
                }
                load.statuses.push((
                    endpoint.to_string(),
                    if found { "OK" } else { "NO_DATA" }.to_string(),
                ));
            }
        }
    }
    load.facts.sort_by(|a, b| {
        (&b.filed_date, &b.receipt_no, &b.endpoint).cmp(&(
            &a.filed_date,
            &a.receipt_no,
            &a.endpoint,
        ))
    });
    load
}

/// The disclosures section of `request` (module doc).
pub fn load(
    lakes: super::Lakes<'_>,
    request: &Request,
    batch: &super::Batch,
    filer: &super::issuer::Filer,
    sector: Option<&str>,
) -> Outcome {
    let lists = batch
        .dart
        .as_ref()
        .map_err(|why| Fail::Broken(why.clone()))?;
    let day = kst_day(request);
    if lists.complete_days.is_empty() && lists.by_corp.is_empty() {
        return Err(Fail::Unavailable(format!(
            "dart_filings.v1 에 {}~{} 사이 컷오프 이전 읽기 기록 없음 — stock-filings dart-filings 수집 전",
            date_label(day - HISTORY_DAYS),
            date_label(day)
        )));
    }
    let history: Vec<Record> = lists
        .by_corp
        .get(&filer.corp_code)
        .into_iter()
        .flatten()
        .filter_map(record_of)
        .collect();
    let history_refs: Vec<&Record> = history.iter().collect();
    let begin = day - LOOKBACK_DAYS;
    let recent: Vec<Record> = lists
        .by_corp
        .get(&filer.corp_code)
        .into_iter()
        .flatten()
        .filter(|row| row.rcept_dt >= begin && row.rcept_dt <= day)
        .filter_map(record_of)
        .collect();
    let receipts = document_receipts(&recent);
    let mut originals = Originals::default();
    let mut notes: Vec<String> = Vec::new();
    match crate::filings::get_documents(
        lakes.analysis,
        "KR",
        &receipts,
        Some(dart_metrics::PARSER_REVISION),
    ) {
        Ok(found) => {
            for (receipt, doc) in found {
                if doc.written_at_ns <= request.cutoff_ns {
                    originals.documents.insert(receipt, doc.document);
                }
            }
        }
        Err(e) => notes.push(format!(
            "filing_documents KR 읽기 실패({e}) — 원문 없이 제목만"
        )),
    }
    let parsed: Vec<String> = receipts
        .iter()
        .filter(|r| originals.documents.get(*r).is_some_and(|d| !d.is_empty()))
        .cloned()
        .collect();
    if !parsed.is_empty() {
        match crate::filings::get_digests(lakes.analysis, "KR", &parsed) {
            Ok(found) => {
                for (receipt, row) in found {
                    if row.written_at_ns <= request.cutoff_ns
                        && let Ok(record) = serde_json::from_str::<Value>(&row.record)
                    {
                        originals.digests.insert(receipt, record);
                    }
                }
            }
            Err(e) => notes.push(format!("filing_digests KR 읽기 실패({e}) — 요지 없이")),
        }
    }
    let missing = receipts
        .iter()
        .filter(|r| !originals.documents.contains_key(*r))
        .count();
    if missing > 0 {
        notes.push(format!(
            "원문을 읽을 공시 {}건 중 {missing}건 원문 미수집(filing_documents.v1 KR — stock-filings dart-documents 가 받음)",
            receipts.len()
        ));
    }
    let structured = structured_load(lakes, request, batch, filer, &history_refs);
    let (rows, mut evidence) = assemble(request, &recent, sector, &originals, Some(&structured));
    // The list's completeness over the shown window: STALE when not read through the day before.
    let unread: Vec<i32> = (begin..day)
        .filter(|d| !lists.complete_days.contains(d))
        .collect();
    let newest = lists.complete_days.range(..=day).next_back().copied();
    if newest.is_none_or(|n| n < day - 1) || !unread.is_empty() {
        let mut note = format!(
            "공시 목록 완전 읽기 {}일 / {}일",
            LOOKBACK_DAYS as usize - unread.len(),
            LOOKBACK_DAYS
        );
        if let Some(n) = newest {
            note.push_str(&format!(" · 마지막 완전 읽기 {}", date_label(n)));
        }
        if let (Some(first), Some(last)) = (unread.first(), unread.last()) {
            note.push_str(&format!(
                " · 못 읽은 날 {}건({}~{})",
                unread.len(),
                date_label(*first),
                date_label(*last)
            ));
        }
        notes.push(note);
        if newest.is_none_or(|n| n < day - 1) {
            evidence.health = super::Health::Stale;
        }
    }
    if !notes.is_empty() {
        let joined = notes.join(" · ");
        evidence.blank_reason = Some(match evidence.blank_reason.take() {
            Some(held) => format!("{held} · {joined}"),
            None => joined,
        });
    }
    Ok(Loaded {
        evidence,
        payload: PyValue::List(rows),
    })
}
