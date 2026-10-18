//! The assessment half of `stockbot/analysis/filing_intelligence.py`, which the horizon scores read:
//! `filing_sector_key`, `filing_finding_assessment` (with `_assess_evidence` /
//! `_negated_or_resolved` for a legacy finding that carries no explicit semantics),
//! `filing_finding_risk_rank`, `deterministic_filing_gate` and the two revisions. The extraction
//! half (`build_filing_findings`, the HTML/text evidence units) is not here: it runs in the
//! producers before the analysis is stored.
//!
//! The regexes are the Python ones, matched as booleans (`re.search(...)` truthiness), so leftmost
//! match semantics do not matter. Python's `\b` is the boundary of `str.isalnum() or "_"`; Rust's
//! is the boundary of Unicode `\w` (which also counts marks, `Pc` and `Join_Control`, and not `No`
//! like `①`). `py_word_view` maps the characters on which the two disagree to stand-ins on
//! Python's side of the line before matching, one character for one — so `.{0,N}` still counts the
//! same characters and no pattern literal (ASCII and Hangul syllables) is touched.

use std::borrow::Cow;
use std::sync::LazyLock;

use serde_json::{Map, Value};

use super::{
    LazyRegex, collapse_ws, compile_regex, field, items, object, str_list, text, truthy, utc_date,
    utc_micros, utc_micros_text,
};
use crate::py_compat::{is_py_space, py_strip};

/// `FILING_EXTRACTION_REVISION`.
pub const FILING_EXTRACTION_REVISION: &str = "filing_semantics.v2";
/// `FILING_DIGEST_PROMPT_REVISION` (`filing_digest.v2:<extraction revision>`).
pub const FILING_DIGEST_PROMPT_REVISION: &str = "filing_digest.v2:filing_semantics.v2";
/// `deterministic_filing_gate`'s default `max_age_days`.
pub const GATE_MAX_AGE_DAYS: i64 = 90;

/// `_SECTOR_MARKERS`, same order (the first sector with a marker in the text wins).
const SECTOR_MARKERS: [(&str, &[&str]); 8] = [
    (
        "BIO",
        &[
            "bio",
            "pharma",
            "biotech",
            "health",
            "제약",
            "바이오",
            "의료",
        ],
    ),
    ("SEMICONDUCTOR", &["semiconductor", "chip", "반도체"]),
    (
        "SOFTWARE",
        &["software", "saas", "cloud", "소프트웨어", "인터넷"],
    ),
    (
        "FINANCE",
        &["bank", "financial", "insurance", "금융", "은행", "보험"],
    ),
    (
        "ENERGY",
        &["energy", "oil", "gas", "에너지", "석유", "가스"],
    ),
    ("REIT", &["reit", "real estate", "부동산"]),
    (
        "CONSUMER",
        &["consumer", "retail", "restaurant", "소비", "유통", "식품"],
    ),
    (
        "INDUSTRIAL",
        &[
            "industrial",
            "material",
            "construction",
            "산업",
            "소재",
            "건설",
        ],
    ),
];

/// `_RISK_ORDER`.
fn risk_order(level: Option<&str>) -> i64 {
    match level {
        Some("INFO") => 1,
        Some("CAUTION") => 2,
        Some("RISK") => 3,
        Some("CRITICAL") => 4,
        _ => 0,
    }
}

/// `filing_sector_key(sector, industry)`: the sector whose marker occurs in
/// `f"{sector or ''} {industry or ''}".lower()`, else `GENERAL`.
pub fn filing_sector_key(sector: Option<&str>, industry: Option<&str>) -> &'static str {
    let haystack = format!("{} {}", sector.unwrap_or(""), industry.unwrap_or("")).to_lowercase();
    SECTOR_MARKERS
        .iter()
        .find(|(_, markers)| markers.iter().any(|marker| haystack.contains(marker)))
        .map_or("GENERAL", |(key, _)| *key)
}

/// `filing_finding_assessment(finding)` — the finding's explicit semantics, or a legacy finding's
/// evidence re-assessed (the stored row is not rewritten).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindingAssessment {
    /// `category` (a legacy finding's may be re-assessed, e.g. `going_concern_resolved`).
    pub category: String,
    /// `confirmation_status`.
    pub confirmation_status: String,
    /// `impact_direction`.
    pub impact_direction: String,
    /// `risk_level` (`None` = no adverse risk established).
    pub risk_level: Option<String>,
    /// `assessment_revision` (the finding's extraction revision, else [`FILING_EXTRACTION_REVISION`]).
    pub assessment_revision: String,
}

impl FindingAssessment {
    /// The dict `filing_finding_assessment` returns.
    pub fn to_json(&self) -> Map<String, Value> {
        let mut map = Map::new();
        map.insert("category".into(), Value::String(self.category.clone()));
        map.insert(
            "confirmation_status".into(),
            Value::String(self.confirmation_status.clone()),
        );
        map.insert(
            "impact_direction".into(),
            Value::String(self.impact_direction.clone()),
        );
        map.insert(
            "risk_level".into(),
            self.risk_level.clone().map_or(Value::Null, Value::String),
        );
        map.insert(
            "assessment_revision".into(),
            Value::String(self.assessment_revision.clone()),
        );
        map
    }

    /// `filing_finding_risk_rank`: the risk order of a confirmed adverse (or mixed) finding, else 0.
    pub fn risk_rank(&self) -> i64 {
        if self.confirmation_status != "CONFIRMED"
            || !matches!(self.impact_direction.as_str(), "ADVERSE" | "MIXED")
        {
            return 0;
        }
        risk_order(self.risk_level.as_deref())
    }
}

/// `filing_finding_assessment(finding)` of a stored finding (`FilingFinding` JSON).
pub fn filing_finding_assessment(finding: &Value) -> FindingAssessment {
    let category = text(finding, "category").unwrap_or_default();
    let (category, status, direction, risk) =
        if let Some(status) = field(finding, "confirmation_status") {
            (
                category.to_string(),
                status.as_str().unwrap_or_default().to_string(),
                if truthy(finding.get("impact_direction")) {
                    text(finding, "impact_direction")
                        .unwrap_or_default()
                        .to_string()
                } else {
                    "UNKNOWN".to_string()
                },
                text(finding, "risk_level").map(str::to_string),
            )
        } else {
            let (category, status, direction, risk) = assess_evidence(
                category,
                text(finding, "text").unwrap_or_default(),
                text(finding, "evidence_basis"),
            );
            (
                category,
                status.to_string(),
                direction.to_string(),
                risk.map(str::to_string),
            )
        };
    FindingAssessment {
        category,
        confirmation_status: status,
        impact_direction: direction,
        risk_level: risk,
        assessment_revision: if truthy(finding.get("extraction_revision")) {
            text(finding, "extraction_revision")
                .unwrap_or_default()
                .to_string()
        } else {
            FILING_EXTRACTION_REVISION.to_string()
        },
    }
}

/// `filing_finding_risk_rank(finding)`.
pub fn filing_finding_risk_rank(finding: &Value) -> i64 {
    filing_finding_assessment(finding).risk_rank()
}

/// `FilingFinding.to_dict()`: the four required fields, then the optional ones that are not `None`.
pub fn finding_to_dict(finding: &Value) -> Map<String, Value> {
    let mut map = Map::new();
    for key in ["finding_id", "category", "importance", "text"] {
        map.insert(
            key.to_string(),
            finding.get(key).cloned().unwrap_or(Value::Null),
        );
    }
    for key in [
        "filing_item",
        "evidence_basis",
        "source_locator",
        "risk_level",
        "confirmation_status",
        "impact_direction",
        "extraction_revision",
        "source_fingerprint",
    ] {
        if let Some(value) = field(finding, key) {
            map.insert(key.to_string(), value.clone());
        }
    }
    map
}

/// `deterministic_filing_gate(disclosures, as_of=as_of, max_age_days=max_age_days)` over stored
/// disclosures (`DisclosureFact` JSON): only explicit block reasons (the row's
/// `deterministic_block_reasons` and `deterministic_block:<reason>` filing items) filed within
/// `max_age_days` UTC calendar days before `as_of` block; older ones are stale.
pub fn deterministic_filing_gate(
    disclosures: &[Value],
    as_of: Option<&str>,
    max_age_days: i64,
) -> Value {
    let cutoff = as_of.and_then(utc_micros_text);
    let cutoff_day = cutoff.and_then(utc_date);
    let mut reasons: Vec<String> = Vec::new();
    let mut receipts: Vec<String> = Vec::new();
    let mut stale_reasons: Vec<String> = Vec::new();
    let mut unknown_items: Vec<String> = Vec::new();
    for row in disclosures {
        let receipt = if truthy(row.get("receipt_no")) {
            super::py_str(row.get("receipt_no"))
        } else {
            String::new()
        };
        let filed_day = utc_micros(row.get("filed_at")).and_then(utc_date);
        let current = match (cutoff_day, filed_day) {
            (Some(cutoff), Some(filed)) => {
                (0..=max_age_days).contains(&cutoff.signed_duration_since(filed).num_days())
            }
            _ => false,
        };
        let mut row_reasons: Vec<String> = items(row, "deterministic_block_reasons")
            .iter()
            .map(|reason| super::py_str(Some(reason)))
            .filter(|reason| !reason.is_empty())
            .collect();
        let filing_items: Vec<String> = items(row, "filing_items")
            .iter()
            .map(|item| super::py_str(Some(item)))
            .filter(|item| !item.is_empty())
            .collect();
        for finding in items(row, "findings") {
            if text(finding, "category") == Some("sec_8k_unknown_item")
                && truthy(finding.get("filing_item"))
            {
                let code = super::py_str(finding.get("filing_item"));
                if !unknown_items.contains(&code) {
                    unknown_items.push(code);
                }
            }
        }
        for item in &filing_items {
            if let Some(reason) = item.strip_prefix("deterministic_block:") {
                row_reasons.push(reason.to_string());
            }
        }
        let mut seen: Vec<&String> = Vec::new();
        for reason in &row_reasons {
            if seen.contains(&reason) {
                continue;
            }
            seen.push(reason);
            if current {
                if !reasons.contains(reason) {
                    reasons.push(reason.clone());
                }
                if !receipt.is_empty() && !receipts.contains(&receipt) {
                    receipts.push(receipt.clone());
                }
            } else if !stale_reasons.contains(reason) {
                stale_reasons.push(reason.clone());
            }
        }
    }
    object([
        ("hard_block", Value::Bool(!reasons.is_empty())),
        (
            "status",
            Value::from(if cutoff.is_some() {
                "COMPLETE"
            } else {
                "AS_OF_REQUIRED"
            }),
        ),
        ("reasons", str_list(&reasons)),
        ("receipts", str_list(&receipts)),
        ("stale_reasons", str_list(&stale_reasons)),
        ("unknown_items", str_list(&unknown_items)),
        ("max_age_days", Value::from(max_age_days)),
    ])
}

// ── `_assess_evidence` ─────────────────────────────────────────────────────────────────────

/// A legacy `financial_restatement` that only names a control weakness.
static RESTATEMENT_WORDS: LazyRegex =
    LazyLock::new(|| compile_regex(r"restat|should no longer be relied|재작성|신뢰하지"));
/// A resolved (rather than merely negated) fact.
static RECOVERED: LazyRegex =
    LazyLock::new(|| compile_regex(r"alleviated|regained|restored|remediated|resolved|회복|해소"));
/// A table-of-contents line (`.... 12`).
static CONTENTS: LazyRegex = LazyLock::new(|| compile_regex(r"\.{3,}\s*\d+\s*$"));
/// A conditional statement about the adverse fact.
static HYPOTHETICAL: LazyRegex = LazyLock::new(|| {
    compile_regex(
        r"\b(?:if|could|may|might|would)\b.{0,100}(?:going concern|substantial doubt|restatement|material weakness)|(?:발생할\s*경우|발생할\s*수|가능성)",
    )
});
/// A financial-statement context.
static FINANCIAL: LazyRegex = LazyLock::new(|| {
    compile_regex(
        r"financial statements?|financial results?|accounting|internal control|재무제표|회계|재무보고",
    )
});
/// A corporate-document (charter, bylaws …) restatement.
static CORPORATE: LazyRegex = LazyLock::new(|| {
    compile_regex(
        r"(?:amendment and )?restatement of (?:our |the |its |an? )?(?:charter|articles|bylaws|by-laws|certificate|agreement)|(?:amended and restated).{0,30}(?:charter|articles|bylaws|by-laws|certificate|agreement)|정관.{0,20}재작성",
    )
});
/// A confirmed financial restatement.
static RESTATEMENT_CONFIRMED: LazyRegex = LazyLock::new(|| {
    compile_regex(
        r"should no longer be relied|\b(?:has|have|identified|exists?)\b.{0,80}material weakness|material weakness.{0,80}\b(?:identified|exists?)\b|\b(?:will|must|has|have|requires?|required|announced)\b.{0,100}restat|재무제표.{0,50}(?:재작성하기로|재작성하였|신뢰하지)",
    )
});
/// A confirmed material weakness.
static CONTROL_CONFIRMED: LazyRegex = LazyLock::new(|| {
    compile_regex(
        r"\b(?:has|have|identified|exists?)\b.{0,80}material weakness|material weakness.{0,80}\b(?:identified|exists?)\b|내부통제.{0,30}취약점.{0,15}(?:발견|존재|있음)",
    )
});
/// A confirmed going-concern doubt.
static GOING_CONCERN_CONFIRMED: LazyRegex = LazyLock::new(|| {
    compile_regex(
        r"\b(?:identified|raises?|raised|concluded|there is|there was|exists?)\b.{0,80}(?:substantial doubt|material uncertaint)|(?:substantial doubt|material uncertaint).{0,100}\b(?:exists?|was identified|has been raised)\b|(?:계속기업|존속능력).{0,80}(?:불확실성|의문).{0,30}(?:존재|제기|있습니다|있음|있다)",
    )
});
/// A confirmed listing or trading-status event.
static LISTING_CONFIRMED: LazyRegex = LazyLock::new(|| {
    compile_regex(
        r"received.{0,80}(?:notice|notification)|\bwas delisted\b|(?:nasdaq|exchange).{0,30}notified.{0,80}(?:no longer|non.compliance)|trading (?:was |is |has been )?halted|거래정지.{0,20}(?:결정|발생)|상장폐지.{0,20}결정",
    )
});
/// A dilutive issuance.
static DILUTION_CONFIRMED: LazyRegex = LazyLock::new(|| {
    compile_regex(
        r"\b(?:issued|issuance|offering|will issue|may issue|registered)\b|(?:유상증자|전환사채|신주인수권).{0,30}(?:발행|결정)",
    )
});
/// A confirmed liquidity or debt default.
static LIQUIDITY_CONFIRMED: LazyRegex = LazyLock::new(|| {
    compile_regex(
        r"working capital deficit|defaulted|breached.{0,30}covenant|유동성.{0,20}부족|채무불이행",
    )
});
/// A confirmed clinical/regulatory setback.
static CLINICAL_CONFIRMED: LazyRegex = LazyLock::new(|| {
    compile_regex(
        r"(?:placed|imposed).{0,40}clinical hold|(?:failed|did not meet).{0,40}endpoint|임상.{0,20}중단",
    )
});

/// `_negated_or_resolved` patterns of `going_concern` (`re.I`, any one).
static NEGATED_GOING_CONCERN: LazyRegex = LazyLock::new(|| {
    compile_regex(
        r"(?i)\bno\s+substantial\s+doubt\b|\b(?:has|have)\s+alleviated\s+substantial\s+doubt\b|\bdoes\s+not\s+raise\s+substantial\s+doubt\b|\bno\s+material\s+uncertaint(?:y|ies).{0,40}\bgoing\s+concern\b|계속기업.{0,30}(?:불확실성|의문).{0,12}(?:없|해소)|존속능력.{0,30}(?:의문|불확실성).{0,12}(?:없|해소)",
    )
});
/// `_negated_or_resolved` patterns of `listing`.
static NEGATED_LISTING: LazyRegex = LazyLock::new(|| {
    compile_regex(
        r"(?i)\bregained\s+compliance\b|\bcompliance\s+(?:has\s+been\s+)?restored\b|상장유지.{0,20}(?:충족|회복)",
    )
});
/// `_negated_or_resolved` patterns of `financial_restatement`.
static NEGATED_RESTATEMENT: LazyRegex = LazyLock::new(|| {
    compile_regex(
        r"(?i)\b(?:will|would|does)\s+not\s+require\s+(?:a\s+)?restatement\b|\bno\s+restatement\s+(?:is|was)\s+required\b|재작성.{0,15}(?:필요하지|불필요)",
    )
});
/// `_negated_or_resolved` patterns of `internal_control`.
static NEGATED_CONTROL: LazyRegex = LazyLock::new(|| {
    compile_regex(
        r"(?i)\bno\s+material\s+weakness(?:es)?\b|material\s+weakness(?:es)?.{0,40}\b(?:remediated|resolved)\b|내부통제.{0,30}취약점.{0,15}(?:없|해소)",
    )
});

/// Characters Python counts as word characters (`str.isalnum()`: letters `L*` and numbers `N*`,
/// or `_`) and Rust's Unicode `\w` does not (e.g. `①`, `½`).
static PY_WORD_ONLY: LazyRegex = LazyLock::new(|| compile_regex(r"[[\p{L}\p{N}_]--\w]"));
/// Characters Rust's Unicode `\w` counts and Python does not (combining marks, `Pc` other than
/// `_`, `Join_Control`, other alphabetic symbols such as `Ⓐ`).
static RUST_WORD_ONLY: LazyRegex = LazyLock::new(|| compile_regex(r"[\w--[\p{L}\p{N}_]]"));
/// Stand-in for [`PY_WORD_ONLY`]: a letter (`Lo`) no pattern spells.
const WORD_STAND_IN: &str = "\u{A66E}";
/// Stand-in for [`RUST_WORD_ONLY`]: a symbol (`Sc`) no pattern spells, not whitespace.
const NON_WORD_STAND_IN: &str = "\u{A4}";

/// The text with Python's word/non-word split (for `\b`), one character for one.
fn py_word_view(text: &str) -> Cow<'_, str> {
    if text.is_ascii() {
        return Cow::Borrowed(text);
    }
    let words = PY_WORD_ONLY.replace_all(text, WORD_STAND_IN);
    let view = RUST_WORD_ONLY
        .replace_all(&words, NON_WORD_STAND_IN)
        .into_owned();
    Cow::Owned(view)
}

/// `_negated_or_resolved(category, text)` over the lowered text's word view.
fn negated_or_resolved(category: &str, lower_view: &str) -> bool {
    let pattern: &LazyRegex = match category {
        "going_concern" => &NEGATED_GOING_CONCERN,
        "listing" => &NEGATED_LISTING,
        "financial_restatement" => &NEGATED_RESTATEMENT,
        "internal_control" => &NEGATED_CONTROL,
        _ => return false,
    };
    pattern.is_match(lower_view)
}

/// The labels of a KR audit-opinion table header row.
const AUDIT_LABELS: [&str; 8] = [
    "사업연도",
    "구분",
    "감사인",
    "감사의견",
    "의견변형사유",
    "계속기업관련중요한불확실성",
    "강조사항",
    "핵심감사사항",
];

/// `_assess_evidence(category, text, evidence_basis=...)`: (category, confirmation, direction,
/// adverse risk). Absence of proof stays `UNKNOWN`. The extraction half
/// (`crate::filing_findings::build_filing_findings`) assesses each finding with it.
pub fn assess_evidence(
    category: &str,
    text: &str,
    evidence_basis: Option<&str>,
) -> (String, &'static str, &'static str, Option<&'static str>) {
    let collapsed = collapse_ws(text);
    let text = py_strip(&collapsed);
    let lower = text.to_lowercase();
    let view = py_word_view(&lower);
    let mut category = category.to_string();
    if category == "financial_restatement"
        && lower.contains("material weakness")
        && !RESTATEMENT_WORDS.is_match(&view)
    {
        category = "internal_control".to_string();
    }
    if category.ends_with("_resolved") || negated_or_resolved(&category, &view) {
        let resolved = if category.ends_with("_resolved") {
            category
        } else {
            format!("{category}_resolved")
        };
        let recovered = RECOVERED.is_match(&view);
        return (
            resolved,
            if recovered { "RESOLVED" } else { "NEGATED" },
            if recovered { "FAVORABLE" } else { "UNKNOWN" },
            Some("INFO"),
        );
    }
    if evidence_basis == Some("METADATA") {
        return (category, "REFERENCE", "UNKNOWN", None);
    }
    let cells: Vec<String> = text
        .split('|')
        .map(|cell| cell.chars().filter(|ch| !is_py_space(*ch)).collect())
        .collect();
    let audit_header = cells.len() >= 3
        && cells
            .iter()
            .all(|cell| AUDIT_LABELS.contains(&cell.as_str()));
    let contents = CONTENTS.is_match(text);
    if audit_header || contents {
        return (category, "REFERENCE", "UNKNOWN", None);
    }
    let hypothetical = HYPOTHETICAL.is_match(&view);
    match category.as_str() {
        "financial_restatement" => {
            let financial = FINANCIAL.is_match(&view);
            let corporate = CORPORATE.is_match(&view);
            if corporate && !financial {
                return (
                    "corporate_document_restatement".to_string(),
                    "CONFIRMED",
                    "UNKNOWN",
                    None,
                );
            }
            if financial && !hypothetical && RESTATEMENT_CONFIRMED.is_match(&view) {
                return (category, "CONFIRMED", "ADVERSE", Some("CRITICAL"));
            }
        }
        "internal_control" if !hypothetical => {
            if CONTROL_CONFIRMED.is_match(&view) {
                return (category, "CONFIRMED", "ADVERSE", Some("CRITICAL"));
            }
        }
        "going_concern" if !hypothetical => {
            if GOING_CONCERN_CONFIRMED.is_match(&view) {
                return (category, "CONFIRMED", "ADVERSE", Some("CRITICAL"));
            }
        }
        "listing" | "trading_status" => {
            if !hypothetical && LISTING_CONFIRMED.is_match(&view) {
                return (category, "CONFIRMED", "ADVERSE", Some("CRITICAL"));
            }
        }
        "dilution" => {
            if DILUTION_CONFIRMED.is_match(&view) {
                return (category, "CONFIRMED", "ADVERSE", Some("RISK"));
            }
        }
        "liquidity" | "debt" => {
            if !hypothetical && LIQUIDITY_CONFIRMED.is_match(&view) {
                return (category, "CONFIRMED", "ADVERSE", Some("RISK"));
            }
        }
        // A guard that does not hold falls through to `_`, which does nothing — the old arm's
        // unmatched `if` (clippy collapsible_match).
        "regulatory" | "clinical" if !hypothetical && CLINICAL_CONFIRMED.is_match(&view) => {
            return (category, "CONFIRMED", "ADVERSE", Some("RISK"));
        }
        _ => {}
    }
    (category, "UNKNOWN", "UNKNOWN", None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn legacy(category: &str, text: &str) -> Value {
        json!({"finding_id": "F-1", "category": category, "importance": "HIGH", "text": text,
               "evidence_basis": "BODY"})
    }

    #[test]
    fn every_pattern_compiles() {
        for pattern in [
            &RESTATEMENT_WORDS,
            &RECOVERED,
            &CONTENTS,
            &HYPOTHETICAL,
            &FINANCIAL,
            &CORPORATE,
            &RESTATEMENT_CONFIRMED,
            &CONTROL_CONFIRMED,
            &GOING_CONCERN_CONFIRMED,
            &LISTING_CONFIRMED,
            &DILUTION_CONFIRMED,
            &LIQUIDITY_CONFIRMED,
            &CLINICAL_CONFIRMED,
            &NEGATED_GOING_CONCERN,
            &NEGATED_LISTING,
            &NEGATED_RESTATEMENT,
            &NEGATED_CONTROL,
            &PY_WORD_ONLY,
            &RUST_WORD_ONLY,
        ] {
            assert!(!pattern.as_str().is_empty());
        }
    }

    #[test]
    fn python_word_boundary_is_kept() {
        // `①` is a Python word character: no boundary between it and `issued`.
        assert_eq!(py_word_view("①issued"), "\u{A66E}issued");
        assert!(!DILUTION_CONFIRMED.is_match(&py_word_view("①issued")));
        assert!(DILUTION_CONFIRMED.is_match(&py_word_view("shares were issued.")));
    }

    #[test]
    fn legacy_findings_are_reassessed() {
        let doubt = legacy(
            "going_concern",
            "Management identified substantial doubt about the company's ability to continue.",
        );
        let assessed = filing_finding_assessment(&doubt);
        assert_eq!(assessed.confirmation_status, "CONFIRMED");
        assert_eq!(assessed.risk_rank(), 4);
        let negated = legacy("going_concern", "There is no substantial doubt.");
        assert_eq!(
            filing_finding_assessment(&negated).category,
            "going_concern_resolved"
        );
        assert_eq!(
            filing_sector_key(Some("전기전자"), Some("반도체 제조업")),
            "SEMICONDUCTOR"
        );
        assert_eq!(filing_sector_key(None, None), "GENERAL");
    }
}
