//! `disclosures` — the Python's `disclosure_loader` (PUB:1232-1259; `SecCompanyFilingClient.
//! fetch_disclosures` → `build_sec_disclosures`, `sec_company_filing.py`) over the filer's view
//! ([`super::sec_list::FilerView`]: `sec_filings.v1` and the files of `sec_documents.v1`):
//!
//! * The filings: [`DISCLOSURE_FORMS`] (8-K, 10-Q, 10-K, 20-F, 6-K, their `/A`, DEF 14A) accepted
//!   by the cutoff, the latest [`DISCLOSURE_LIST`]; the latest [`DISCLOSURE_DOCUMENTS`] read with
//!   their files ([`crate::sec_documents::FilingDocuments::combined`]: the primary and an 8-K / 6-K's
//!   EX-99 behind `<h6>[EXHIBIT <name>]</h6>`), the rest `NOT_REQUESTED`. A file the dataset lacks
//!   is named with the fetcher's cause ([`missing_note`]): a primary not fetched yet is the row's
//!   `METADATA_ONLY`, a primary whose read failed (`SEC_DOCUMENT_HTTP_<n>`, too large, transport)
//!   `FETCH_FAILED`.
//! * Per filing (`build_sec_disclosures`): each stated 8-K item's section ([`extract_8k_item_sections`])
//!   read for findings (5), the whole document read (8), the item-less `Item n.n` heading lines
//!   dropped, the metadata finding of each item ([`SEC_8K_ITEMS`], the 32-item registry), duplicates
//!   merged to the strongest evidence, sorted; the risk the items' and the findings' highest; the
//!   lenses, the deterministic block reasons (`SEC_8K_ITEM_1.03` / `3.01` / `4.02`), the summary.
//!   The extraction is [`crate::filing_findings`] (market-neutral), the assessment
//!   [`crate::score_formulas::filing_assessment`].
//! * The evidence: `sec_disclosures_manifest_` + sha256 of the symbol and every row's revision; its
//!   blank reason the Python's count of filings read, failed, out of budget and list-only, then the
//!   files missing with their causes and the list's read state.

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use regex::Regex;
use sha2::{Digest, Sha256};

use crate::filing_findings::{
    Company, Finding, build_filing_findings, filing_analysis_lenses, findings_summary,
    importance_rank, tail, word_chars,
};
use crate::py_compat::{PyDict, PyValue, py_strip};
use crate::sec_documents::{CAUSE_NOT_FETCHED, FilingDocuments, Missing, Role};
pub use crate::sec_documents::{DISCLOSURE_DOCUMENTS, DISCLOSURE_FORMS, DISCLOSURE_LIST};
use crate::sec_filings::WindowRead;
use crate::us_official_records::casefold;

use super::sec_list::{self, FilerView, Filing, list_note, list_stale};
use super::{Evidence, Loaded, Request, revision};

/// The evidence source.
pub const SOURCE: &str = "sec_submissions+filing_documents";

/// One `Sec8KItemSpec`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemSpec {
    /// `code`.
    pub code: &'static str,
    /// `label`.
    pub label: &'static str,
    /// `risk_level`.
    pub risk: &'static str,
    /// `deterministic_block`.
    pub block: bool,
    /// `lenses`.
    pub lenses: &'static [&'static str],
}

const fn spec(
    code: &'static str,
    label: &'static str,
    risk: &'static str,
    block: bool,
    lenses: &'static [&'static str],
) -> ItemSpec {
    ItemSpec {
        code,
        label,
        risk,
        block,
        lenses,
    }
}

/// `SEC_8K_ITEMS` (`sec_8k_items.py`): the canonical 32 items, their risk and lenses; three hard
/// blocks.
pub const SEC_8K_ITEMS: [ItemSpec; 32] = [
    spec(
        "1.01",
        "중요계약 체결",
        "CAUTION",
        false,
        &["계약 금액·현금방향·해지권·IP"],
    ),
    spec(
        "1.02",
        "중요계약 종료",
        "CAUTION",
        false,
        &["종료 사유·위약금·매출 영향"],
    ),
    spec(
        "1.03",
        "파산·법정관리",
        "CRITICAL",
        true,
        &["절차·채권자·유동성"],
    ),
    spec(
        "1.04",
        "광산안전 보고",
        "CAUTION",
        false,
        &["위반·중단·벌금"],
    ),
    spec(
        "1.05",
        "중대한 사이버보안 사고",
        "RISK",
        false,
        &["중대성·운영/재무 영향·복구"],
    ),
    spec(
        "2.01",
        "자산 취득·처분 완료",
        "CAUTION",
        false,
        &["대가·자금조달·재무제표 영향"],
    ),
    spec(
        "2.02",
        "영업실적 및 재무상태",
        "INFO",
        false,
        &["실적·가이던스·비GAAP 조정"],
    ),
    spec(
        "2.03",
        "직접금융 의무·부외약정",
        "CAUTION",
        false,
        &["원금·금리·만기·담보·covenant"],
    ),
    spec(
        "2.04",
        "채무불이행·의무 촉발",
        "RISK",
        false,
        &["default 규모·유예·가속상환"],
    ),
    spec(
        "2.05",
        "구조조정 비용",
        "CAUTION",
        false,
        &["현금비용·인원·완료시점·절감액"],
    ),
    spec(
        "2.06",
        "중요 자산 손상",
        "CAUTION",
        false,
        &["손상액·현금성 여부·원인"],
    ),
    spec(
        "3.01",
        "상장기준 미충족·상장폐지 통지",
        "CRITICAL",
        true,
        &["유예기간·개선계획·거래시장"],
    ),
    spec(
        "3.02",
        "미등록 주식 매각",
        "CAUTION",
        false,
        &["발행수·가격·희석·투자자"],
    ),
    spec(
        "3.03",
        "증권보유자 권리의 중요 변경",
        "CAUTION",
        false,
        &["의결권·배당·전환조건"],
    ),
    spec(
        "4.01",
        "회계감사인 변경",
        "RISK",
        false,
        &["사임/해임 사유·의견불일치·보고대상 사건"],
    ),
    spec(
        "4.02",
        "기존 재무제표 신뢰 철회",
        "CRITICAL",
        true,
        &["오류 기간·규모·재작성·내부통제"],
    ),
    spec(
        "5.01",
        "지배권 변경",
        "RISK",
        false,
        &["취득자·대가·자금원·이사회 변경"],
    ),
    spec(
        "5.02",
        "이사·임원 퇴임/선임·보상",
        "CAUTION",
        false,
        &["퇴임 사유·후임·보상·관련자"],
    ),
    spec(
        "5.03",
        "정관 변경·회계연도 변경",
        "CAUTION",
        false,
        &["변경 조항·주주권·효력일"],
    ),
    spec(
        "5.04",
        "직원복지계획 거래 일시중단",
        "RISK",
        false,
        &["blackout 기간·대상·내부자 제한"],
    ),
    spec(
        "5.05",
        "윤리강령 변경·면제",
        "CAUTION",
        false,
        &["변경/면제 대상·사유"],
    ),
    spec(
        "5.06",
        "shell company 지위 변경",
        "CAUTION",
        false,
        &["거래 구조·실질 사업·희석"],
    ),
    spec(
        "5.07",
        "주주총회 표결",
        "INFO",
        false,
        &["안건별 찬반·브로커 non-vote"],
    ),
    spec(
        "5.08",
        "주주 이사후보 추천 기한",
        "INFO",
        false,
        &["추천 기한·총회 일정"],
    ),
    spec(
        "6.01",
        "ABS 정보·계산자료",
        "INFO",
        false,
        &["pool 성과·가정"],
    ),
    spec(
        "6.02",
        "ABS servicer·trustee 변경",
        "CAUTION",
        false,
        &["변경 사유·업무 연속성"],
    ),
    spec(
        "6.03",
        "ABS 신용보강·유동성 변경",
        "CAUTION",
        false,
        &["보강 수준·유동성"],
    ),
    spec(
        "6.04",
        "ABS 배분 실패",
        "RISK",
        false,
        &["미지급 규모·원인·회수"],
    ),
    spec(
        "6.05",
        "ABS 증권법 정보 갱신",
        "INFO",
        false,
        &["갱신 내용·pool"],
    ),
    spec(
        "7.01",
        "Regulation FD 공시",
        "INFO",
        false,
        &["공개된 핵심 사실·가이던스"],
    ),
    spec(
        "8.01",
        "기타 중요사건",
        "INFO",
        false,
        &["사건 성격·금액·시점"],
    ),
    spec(
        "9.01",
        "재무제표·첨부자료",
        "INFO",
        false,
        &["첨부 exhibit 원문·재무표"],
    ),
];

/// `item_spec(code)`.
pub fn item_spec(code: &str) -> Option<&'static ItemSpec> {
    SEC_8K_ITEMS.iter().find(|s| s.code == code)
}

/// `_FORM_LABELS`.
fn form_label(form: &str) -> &'static str {
    match form {
        "10-Q" => "분기보고서",
        "10-Q/A" => "분기보고서 정정",
        "10-K" => "연차보고서",
        "10-K/A" => "연차보고서 정정",
        "20-F" => "외국기업 연차보고서",
        "20-F/A" => "외국기업 연차보고서 정정",
        "6-K" => "외국기업 수시보고",
        "6-K/A" => "외국기업 수시보고 정정",
        "DEF 14A" => "확정 위임장 권유서",
        _ => "SEC 제출문서",
    }
}

fn risk_rank(level: &str) -> i64 {
    match level {
        "INFO" => 1,
        "CAUTION" => 2,
        "RISK" => 3,
        "CRITICAL" => 4,
        _ => 0,
    }
}

static EXHIBIT_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?im)^\[EXHIBIT\s+[^\]]+\]\s*$")
        .unwrap_or_else(|e| panic!("disclosures exhibit regex: {e}"))
});
static ITEM_HEADING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bItem\s+(\d+\.\d{1,2})\b")
        .unwrap_or_else(|e| panic!("disclosures item regex: {e}"))
});
static ITEM_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^Item\s+\d+\.\d{1,2}\b")
        .unwrap_or_else(|e| panic!("disclosures line regex: {e}"))
});

fn strip_dots(text: &str) -> &str {
    text.trim_matches(|c| matches!(c, ' ' | '.' | ':' | '-'))
}

/// `extract_8k_item_sections(document)`: each 8-K item heading's longest substantive span (≥ 40
/// characters) of the primary document (exhibits behind their marker not attributed to an item).
pub fn extract_8k_item_sections(document: &str) -> HashMap<String, String> {
    let text = if document.contains('<') {
        crate::business_us::plain_text(document)
    } else {
        // `str.splitlines()`.
        document
            .split([
                '\n', '\r', '\u{0b}', '\u{0c}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{85}', '\u{2028}',
                '\u{2029}',
            ])
            .map(|line| {
                let collapsed: String = {
                    let mut out = String::new();
                    let mut run = false;
                    for c in line.chars() {
                        if matches!(c, ' ' | '\t' | '\u{0c}' | '\u{0b}') {
                            if !run {
                                out.push(' ');
                            }
                            run = true;
                        } else {
                            out.push(c);
                            run = false;
                        }
                    }
                    out
                };
                py_strip(&collapsed).to_string()
            })
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let primary = match EXHIBIT_LINE.find(&text) {
        Some(m) => &text[..m.start()],
        None => text.as_str(),
    };
    let headings: Vec<regex::Captures<'_>> = ITEM_HEADING.captures_iter(primary).collect();
    let mut best: HashMap<String, String> = HashMap::new();
    for (index, heading) in headings.iter().enumerate() {
        let (Some(whole), Some(code)) = (heading.get(0), heading.get(1)) else {
            continue;
        };
        let Some(code) = sec_list::normalize_8k_item(code.as_str()) else {
            continue;
        };
        let end = headings
            .get(index + 1)
            .and_then(|next| next.get(0))
            .map_or(primary.len(), |m| m.start());
        let mut raw = primary[whole.end()..end].trim_start_matches([' ', '.', ':', '-']);
        // A short first line is the heading's title, not the body.
        if let Some((title, body)) = raw.split_once('\n')
            && py_strip(title).chars().count() <= 240
        {
            raw = body;
        }
        let section = strip_dots(raw);
        if section.chars().count() >= 40 {
            let longer = best
                .get(&code)
                .is_none_or(|held| section.chars().count() > held.chars().count());
            if longer {
                best.insert(code, section.to_string());
            }
        }
    }
    best
}

/// `_metadata_findings(filing)`: one `METADATA` finding per 8-K item.
pub fn metadata_findings(filing: &Filing) -> Vec<Finding> {
    if !filing.form.starts_with("8-K") {
        return Vec::new();
    }
    filing
        .items
        .iter()
        .map(|code| {
            let spec = item_spec(code);
            let risk = spec.map_or("CAUTION", |s| s.risk);
            let label = spec.map_or("현재 32개 레지스트리에 없는 Item", |s| s.label);
            let digest = hex::encode(Sha256::digest(
                format!("{}|METADATA|{code}|{label}", filing.accession).as_bytes(),
            ));
            Finding {
                finding_id: format!("F-{}-{}", tail(&filing.accession, 6), &digest[..10]),
                category: if spec.is_some() {
                    "sec_8k_item"
                } else {
                    "sec_8k_unknown_item"
                }
                .to_string(),
                importance: match risk {
                    "CRITICAL" => "CRITICAL",
                    "RISK" => "HIGH",
                    "CAUTION" => "MEDIUM",
                    _ => "INFO",
                }
                .to_string(),
                text: format!(
                    "SEC submissions metadata에 8-K Item {code} ({label})가 기재됨. 이 근거는 Item 존재만 \
                     증명하며 본문 내용·금액·방향은 증명하지 않음."
                ),
                filing_item: Some(code.clone()),
                evidence_basis: Some("METADATA".to_string()),
                source_locator: None,
                risk_level: None,
                confirmation_status: Some("REFERENCE".to_string()),
                impact_direction: Some("UNKNOWN".to_string()),
                extraction_revision: Some("sec_item_metadata.v1".to_string()),
                source_fingerprint: None,
            }
        })
        .collect()
}

/// `_deduplicate_findings(findings)`: one per (category, word characters of the text case-folded),
/// the strongest attribution kept in the first one's place.
pub fn deduplicate_findings(findings: Vec<Finding>) -> Vec<Finding> {
    let basis_rank = |f: &Finding| match f.evidence_basis.as_deref() {
        Some("METADATA") => 0,
        Some("BODY") => 1,
        Some("STRUCTURED") => 2,
        _ => -1,
    };
    let priority = |f: &Finding| {
        (
            basis_rank(f),
            f.filing_item.is_some(),
            f.source_locator.is_some(),
        )
    };
    let mut out: Vec<((String, String), Finding)> = Vec::new();
    for finding in findings {
        let key = (
            finding.category.clone(),
            word_chars(&casefold(&finding.text)),
        );
        match out.iter_mut().find(|(held, _)| *held == key) {
            Some(slot) => {
                if priority(&finding) > priority(&slot.1) {
                    slot.1 = finding;
                }
            }
            None => out.push((key, finding)),
        }
    }
    out.into_iter().map(|(_, f)| f).collect()
}

/// `_filing_title(filing)`.
pub fn filing_title(filing: &Filing) -> String {
    if filing.form.starts_with("8-K") && !filing.items.is_empty() {
        let details: Vec<String> = filing
            .items
            .iter()
            .map(|item| {
                format!(
                    "{item} {}",
                    item_spec(item).map_or("미등록 SEC Item", |s| s.label)
                )
            })
            .collect();
        return format!("{} · {}", filing.form, details.join(" · "));
    }
    format!("{} · {}", filing.form, form_label(&filing.form))
}

/// One filing's document as read (`fetch_disclosures`): the combined text, or the status without
/// one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Read {
    /// `PARSED`: the primary document and its exhibits (`<h6>[EXHIBIT …]</h6>`-marked).
    Parsed(String),
    /// A status without a document: `FETCH_FAILED` · `NOT_REQUESTED` · `METADATA_ONLY`.
    Status(&'static str),
}

/// The read of one filing's files (`fetch_disclosures`): T4.1-A's combined text
/// ([`FilingDocuments::combined`]); without one, `METADATA_ONLY` when the primary is not fetched
/// yet, else `FETCH_FAILED` (its read failed, or it holds no text).
pub fn read_of(documents: &FilingDocuments) -> Read {
    if let Some(text) = documents.combined() {
        return Read::Parsed(text);
    }
    let not_fetched = documents
        .missing
        .iter()
        .any(|m| m.role == Role::Primary && m.cause == CAUSE_NOT_FETCHED);
    Read::Status(if not_fetched {
        "METADATA_ONLY"
    } else {
        "FETCH_FAILED"
    })
}

/// The files the read filings lack, by cause (`SEC_DOCUMENT_NOT_FETCHED 2건(…)`), `None` when none.
pub fn missing_note(missing: &[(&str, &Missing)]) -> Option<String> {
    if missing.is_empty() {
        return None;
    }
    let mut by: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (accession, file) in missing {
        by.entry(file.cause.as_str())
            .or_default()
            .push(format!("{accession}/{}", file.document));
    }
    let parts: Vec<String> = by
        .iter()
        .map(|(cause, files)| format!("{cause} {}건({})", files.len(), files.join(", ")))
        .collect();
    Some(format!(
        "원문 파일 없음: {} (sec_documents.v1 — stock-filings sec-documents)",
        parts.join(" · ")
    ))
}

/// `build_sec_disclosures(filings, documents=…, document_statuses=…, sector=…, industry=…,
/// market_cap_usd=…)` (module doc): `DisclosureFact.to_dict()` rows and their statuses.
pub fn build(
    filings: &[(&Filing, Read)],
    company: &Company<'_>,
) -> Vec<(PyValue, String, &'static str)> {
    let lenses = filing_analysis_lenses(company);
    let mut out = Vec::new();
    for (filing, read) in filings {
        if !DISCLOSURE_FORMS.contains(&filing.form.as_str()) {
            continue;
        }
        let document = match read {
            Read::Parsed(text) => Some(text.as_str()),
            Read::Status(_) => None,
        };
        let mut findings: Vec<Finding> = Vec::new();
        if let Some(document) = document {
            let sections = if filing.form.starts_with("8-K") {
                extract_8k_item_sections(document)
            } else {
                HashMap::new()
            };
            for code in &filing.items {
                if let Some(section) = sections.get(code) {
                    findings.extend(build_filing_findings(
                        section,
                        &filing.accession,
                        company,
                        5,
                        Some(code),
                        "BODY",
                    ));
                }
            }
            findings.extend(build_filing_findings(
                document,
                &filing.accession,
                company,
                8,
                None,
                "BODY",
            ));
            findings.retain(|f| !(f.filing_item.is_none() && ITEM_LINE.is_match(&f.text)));
        }
        findings.extend(metadata_findings(filing));
        let mut findings = deduplicate_findings(findings);
        // `sort(key=(importance, basis == BODY, finding_id), reverse=True)`, stable.
        findings.sort_by(|a, b| {
            let key = |f: &Finding| {
                (
                    importance_rank(&f.importance),
                    f.evidence_basis.as_deref() == Some("BODY"),
                    f.finding_id.clone(),
                )
            };
            key(b).cmp(&key(a))
        });
        let mut risk = filing
            .items
            .iter()
            .map(|item| item_spec(item).map_or("CAUTION", |s| s.risk))
            .fold(None::<&str>, |held, level| match held {
                Some(h) if risk_rank(h) >= risk_rank(level) => Some(h),
                _ => Some(level),
            })
            .unwrap_or("INFO");
        let body_rank = findings.iter().map(Finding::risk_rank).max().unwrap_or(0);
        if body_rank > risk_rank(risk) {
            risk = ["INFO", "CAUTION", "RISK", "CRITICAL"]
                .into_iter()
                .find(|level| risk_rank(level) == body_rank)
                .unwrap_or(risk);
        }
        let mut row_lenses: Vec<String> = Vec::new();
        for lens in lenses.iter().cloned().chain(
            filing
                .items
                .iter()
                .filter_map(|code| item_spec(code))
                .flat_map(|s| s.lenses.iter().map(|l| (*l).to_string())),
        ) {
            if !row_lenses.contains(&lens) {
                row_lenses.push(lens);
            }
        }
        let blocks: Vec<String> = filing
            .items
            .iter()
            .filter(|code| item_spec(code).is_some_and(|s| s.block))
            .map(|code| format!("SEC_8K_ITEM_{code}"))
            .collect();
        let source_revision = match document {
            Some(text) => format!(
                "sec:filing:{}:{}",
                filing.accession,
                &hex::encode(Sha256::digest(text.as_bytes()))[..16]
            ),
            None => format!("sec:filing:{}", filing.accession),
        };
        let status: &'static str = match *read {
            Read::Parsed(_) => "PARSED",
            Read::Status(status) => status,
        };
        let mut d = PyDict::new();
        d.set("receipt_no", filing.accession.as_str());
        d.set("title", filing_title(filing));
        d.set("filed_at", filing.accepted_at.as_str());
        d.set("risk_level", risk);
        d.set("source_revision", source_revision.as_str());
        d.set("form_type", filing.form.as_str());
        if !filing.items.is_empty() {
            d.set("filing_items", PyValue::str_list(&filing.items));
        }
        d.set("source_url", filing.archive_url.as_str());
        if let Some(summary) = findings_summary(&findings, 3) {
            d.set("summary_line", summary);
        }
        d.set("document_status", status);
        if !row_lenses.is_empty() {
            d.set("analysis_lenses", PyValue::str_list(&row_lenses));
        }
        if !findings.is_empty() {
            d.set(
                "findings",
                PyValue::List(findings.iter().map(Finding::to_py).collect()),
            );
        }
        if !blocks.is_empty() {
            d.set("deterministic_block_reasons", PyValue::str_list(&blocks));
        }
        out.push((PyValue::Dict(d), source_revision, status));
    }
    out
}

/// `_sec_disclosure_blank(facts)` of the rows' statuses.
pub fn blank_of(statuses: &[&str]) -> Option<String> {
    if statuses.is_empty() {
        return Some("조회 범위에 이 시점 전 SEC 공시가 없음.".to_string());
    }
    let read = statuses
        .iter()
        .filter(|s| matches!(**s, "PARSED" | "STRUCTURED"))
        .count();
    if read == statuses.len() {
        return None;
    }
    let failed = statuses.iter().filter(|s| **s == "FETCH_FAILED").count();
    let skipped = statuses.iter().filter(|s| **s == "NOT_REQUESTED").count();
    let other = statuses.len() - read - failed - skipped;
    let mut parts = vec![format!(
        "SEC 공시 {}건 중 본문 읽음 {read}건",
        statuses.len()
    )];
    if skipped > 0 {
        parts.push(format!("읽기 한도 밖 {skipped}건은 제목·항목만"));
    }
    if failed > 0 {
        parts.push(format!("본문 수집 실패 {failed}건(다음 실행 재시도)"));
    }
    if other > 0 {
        parts.push(format!("본문 없이 목록만 {other}건"));
    }
    Some(format!("{}.", parts.join(" · ")))
}

/// The section of `request` from the filings and their reads (module doc); `missing` the files the
/// read filings lack (accession, file), `list` whether the filer's list is held over the window.
pub fn section(
    request: &Request,
    filings: &[(&Filing, Read)],
    company: &Company<'_>,
    missing: &[(&str, &Missing)],
    list: &WindowRead,
) -> Loaded {
    let rows = build(filings, company);
    let members: Vec<String> = rows.iter().map(|r| r.1.clone()).collect();
    let statuses: Vec<&str> = rows.iter().map(|r| r.2).collect();
    let rev = revision(
        "sec_disclosures_manifest_",
        &format!("{}|{}", request.symbol, members.join("|")),
    );
    let mut parts: Vec<String> = Vec::new();
    parts.extend(blank_of(&statuses));
    parts.extend(missing_note(missing));
    parts.extend(list_note(list));
    let evidence = Evidence::usable(
        "disclosures",
        SOURCE,
        rev,
        members,
        &request.pit_cutoff,
        list_stale(list),
        Some(1.0),
        (!parts.is_empty()).then(|| parts.join(" · ")),
    );
    Loaded {
        evidence,
        payload: PyValue::List(rows.into_iter().map(|r| r.0).collect()),
    }
}

/// The section of `request` from the filer's `view` and the document's `identity` (module doc).
///
/// # Errors
///
/// The filer's list was never read and lists nothing (UNSUPPORTED with its cause).
pub fn load(
    request: &Request,
    view: &FilerView,
    identity: &PyValue,
) -> std::result::Result<Loaded, super::Fail> {
    let chosen = view.latest(&DISCLOSURE_FORMS, DISCLOSURE_LIST);
    let list = view.list(&chosen, DISCLOSURE_LIST);
    if list == WindowRead::NotRead && chosen.is_empty() {
        return Err(super::Fail::Unavailable(
            list_note(&list).unwrap_or_default(),
        ));
    }
    let documents: Vec<FilingDocuments> = chosen
        .iter()
        .take(DISCLOSURE_DOCUMENTS)
        .map(|row| view.documents_of(row))
        .collect();
    // The latest `DISCLOSURE_DOCUMENTS` read with their files, the rest `NOT_REQUESTED`.
    let mut filings: Vec<(Filing, Read)> = Vec::new();
    for (i, row) in chosen.iter().enumerate() {
        let Some(filing) = sec_list::filing_of(view.cik, row) else {
            continue;
        };
        let read = documents
            .get(i)
            .map_or(Read::Status("NOT_REQUESTED"), read_of);
        filings.push((filing, read));
    }
    let reads: Vec<(&Filing, Read)> = filings.iter().map(|(f, r)| (f, r.clone())).collect();
    let missing: Vec<(&str, &Missing)> = documents
        .iter()
        .flat_map(|d| {
            d.missing
                .iter()
                .map(move |m| (d.filing.accession.as_str(), m))
        })
        .collect();
    let field = |name: &str| {
        identity
            .as_dict()
            .and_then(|d| d.get(name))
            .and_then(PyValue::as_str)
    };
    let company = Company {
        sector: field("sector"),
        industry: field("industry"),
        market_cap_usd: identity
            .as_dict()
            .and_then(|d| d.get("market_cap_usd"))
            .and_then(PyValue::as_number),
    };
    Ok(section(request, &reads, &company, &missing, &list))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filing(accession: &str, form: &str, items: &[&str]) -> Filing {
        Filing {
            accession: accession.into(),
            form: form.into(),
            filed_date: "2026-10-01".into(),
            filing_day: crate::time::parse_date("2026-10-01").expect("a day"),
            accepted_ns: 1,
            accepted_at: "2026-10-01T20:05:00+00:00".into(),
            report_date: None,
            primary_document: "d.htm".into(),
            items: items.iter().map(|s| (*s).to_string()).collect(),
            archive_url: format!("https://www.sec.gov/Archives/edgar/data/1/{accession}/d.htm"),
        }
    }

    /// The Python's row of a case (`tests/fixtures/company_us/disclosures_python.jsonl`, written by
    /// `build_sec_disclosures` on the same filings and documents), compact and key-sorted.
    fn python_row(case: &str) -> String {
        let text = include_str!("../../tests/fixtures/company_us/disclosures_python.jsonl");
        text.lines()
            .filter_map(|line| crate::py_compat::loads(line).ok())
            .find(|v| {
                v.as_dict()
                    .and_then(|d| d.get("case"))
                    .and_then(PyValue::as_str)
                    == Some(case)
            })
            .and_then(|v| v.as_dict().and_then(|d| d.get("row")).cloned())
            .map(|row| crate::company_us::compact_sorted(&row))
            .unwrap_or_default()
    }

    /// The registry is the canonical 32 with three blocks.
    #[test]
    fn the_registry_is_complete() {
        assert_eq!(SEC_8K_ITEMS.len(), 32);
        let blocks: Vec<&str> = SEC_8K_ITEMS
            .iter()
            .filter(|s| s.block)
            .map(|s| s.code)
            .collect();
        assert_eq!(blocks, ["1.03", "3.01", "4.02"]);
        assert_eq!(item_spec("2.02").map(|s| s.risk), Some("INFO"));
    }

    /// The longest substantive span per item; the table of contents and an exhibit not attributed.
    #[test]
    fn item_sections_skip_the_table_of_contents() {
        let doc = "<p>Item 2.02 Results of Operations</p><p>Item 9.01 Exhibits</p>\
                   <p>Item 2.02 Results of Operations and Financial Condition</p>\
                   <p>On October 1, 2026 the Company announced its results for the third quarter.</p>\
                   <h6>[EXHIBIT ex99.htm]</h6><p>Item 8.01 Other events in the exhibit that should not count at all.</p>";
        let sections = extract_8k_item_sections(doc);
        // The span runs to the exhibit marker's line: its new line stays (`strip(" .:-")`).
        assert_eq!(
            sections.get("2.02").map(String::as_str),
            Some("On October 1, 2026 the Company announced its results for the third quarter.\n")
        );
        assert!(!sections.contains_key("8.01"));
        assert!(!sections.contains_key("9.01"));
    }

    /// A filing's files as T4.1-A's reader gives them: no primary held, the fetcher's `cause`.
    fn unread(accession: &str, cause: &str) -> FilingDocuments {
        FilingDocuments {
            filing: crate::sec_filings::FilingRow {
                cik: 1,
                accession: accession.into(),
                form: "8-K".into(),
                filing_date: crate::time::parse_date("2026-10-01").expect("a day"),
                report_date: None,
                accepted_at_ns: Some(1),
                primary_document: Some("d.htm".into()),
                primary_doc_description: None,
                items: None,
                size: None,
                is_xbrl: None,
                is_inline_xbrl: None,
                first_seen_ns: 1,
                last_seen_ns: 1,
                collected_at_ns: 1,
            },
            primary_name: "d.htm".into(),
            primary: None,
            index: None,
            exhibits: Vec::new(),
            missing: vec![Missing {
                document: "d.htm".into(),
                role: Role::Primary,
                cause: cause.into(),
            }],
        }
    }

    /// A metadata-only 8-K: its items' findings, title, risk, lenses and block; the evidence counts
    /// the list-only rows and names the missing file's cause.
    #[test]
    fn a_metadata_only_8k_is_the_pythons_row() {
        let request = Request::new("ACME", 1_792_048_863_123_456_000);
        let f = filing("0000000001-26-000123", "8-K", &["3.01", "9.01"]);
        let documents = unread("0000000001-26-000123", CAUSE_NOT_FETCHED);
        let read = read_of(&documents);
        assert_eq!(read, Read::Status("METADATA_ONLY"));
        assert_eq!(
            read_of(&unread("x", "SEC_DOCUMENT_HTTP_404")),
            Read::Status("FETCH_FAILED")
        );
        let missing: Vec<(&str, &Missing)> = documents
            .missing
            .iter()
            .map(|m| ("0000000001-26-000123", m))
            .collect();
        let loaded = section(
            &request,
            &[(&f, read)],
            &Company::default(),
            &missing,
            &WindowRead::Read { read_at_ns: 1 },
        );
        let rows = loaded.payload.as_list().expect("rows");
        let row = rows[0].as_dict().expect("row");
        assert_eq!(
            row.get("title").and_then(PyValue::as_str),
            Some("8-K · 3.01 상장기준 미충족·상장폐지 통지 · 9.01 재무제표·첨부자료")
        );
        assert_eq!(
            row.get("risk_level").and_then(PyValue::as_str),
            Some("CRITICAL")
        );
        assert_eq!(
            row.get("deterministic_block_reasons"),
            Some(&PyValue::str_list(&["SEC_8K_ITEM_3.01"]))
        );
        let findings = row
            .get("findings")
            .and_then(PyValue::as_list)
            .expect("findings");
        assert_eq!(findings.len(), 2);
        assert_eq!(
            row.get("source_revision").and_then(PyValue::as_str),
            Some("sec:filing:0000000001-26-000123")
        );
        assert_eq!(
            crate::company_us::compact_sorted(&rows[0]),
            python_row("meta")
        );
        let blank = loaded.evidence.blank_reason.expect("blank");
        assert!(!super::super::is_pending(&blank));
        assert!(
            blank.contains("SEC 공시 1건 중 본문 읽음 0건 · 본문 없이 목록만 1건."),
            "{blank}"
        );
        assert!(
            blank.contains("SEC_DOCUMENT_NOT_FETCHED 1건(0000000001-26-000123/d.htm)"),
            "{blank}"
        );
        assert_eq!(
            blank_of(&[]).as_deref(),
            Some("조회 범위에 이 시점 전 SEC 공시가 없음.")
        );
        assert_eq!(blank_of(&["PARSED"]), None);
    }

    /// A parsed 8-K: the item section's findings attributed to the item, the risk raised by a
    /// confirmed finding, the document digest in the revision.
    #[test]
    fn a_parsed_8k_reads_its_item_sections() {
        let f = filing("0000000001-26-000124", "8-K", &["3.01"]);
        let doc = "<p>Item 3.01 Notice of Delisting</p>\
                   <p>On September 30, 2026, the Company received a notification letter from Nasdaq stating that it no longer complies with the minimum bid price requirement.</p>";
        let rows = build(&[(&f, Read::Parsed(doc.into()))], &Company::default());
        let (row, revision, status) = &rows[0];
        assert_eq!(*status, "PARSED");
        assert!(revision.starts_with("sec:filing:0000000001-26-000124:"));
        let findings = row
            .as_dict()
            .and_then(|d| d.get("findings"))
            .and_then(PyValue::as_list)
            .expect("findings");
        let first = findings[0].as_dict().expect("finding");
        assert_eq!(
            first.get("category").and_then(PyValue::as_str),
            Some("listing")
        );
        assert_eq!(
            first.get("filing_item").and_then(PyValue::as_str),
            Some("3.01")
        );
        assert_eq!(
            first.get("confirmation_status").and_then(PyValue::as_str),
            Some("CONFIRMED")
        );
        assert_eq!(crate::company_us::compact_sorted(row), python_row("parsed"));
    }
}
