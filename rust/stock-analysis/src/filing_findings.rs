//! The extraction half of `stockbot/analysis/filing_intelligence.py`, market-neutral (the US
//! company analysis reads SEC filings with it, the KR assembler DART filings): a filing's text →
//! bounded, source-addressable findings ranked by universal and sector risk. The evaluation half
//! (`_assess_evidence`, `filing_finding_assessment`, the deterministic gate) is
//! [`crate::score_formulas::filing_assessment`] — each finding is assessed by it, not by a copy.
//!
//! * [`filing_analysis_lenses`] — `filing_analysis_lenses(sector, industry, market_cap_usd=)`.
//! * [`evidence_units`] — `_evidence_units`: HTML/XHTML (a `<html|body|div|p|table|tr|td|h1-6`
//!   tag) through the structural extractor (`_StructuralTextExtractor`: block tags close a block,
//!   table cells joined by ` | `, `script` / `style` / `noscript` / `ix:hidden` hidden, a heading's
//!   text the section of the blocks after it), else one block per line (an `Item n.n` / `제 n 조` /
//!   `[EXHIBIT` line the section); a long block split into sentences (`_split_block`); a unit
//!   shorter than 30 characters (12 for a table row) dropped; the locator
//!   `section:<…>|block:<n>|part:<k>` cut to 260.
//! * [`build_filing_findings`] — `build_filing_findings(text, receipt_no=, sector=, industry=,
//!   market_cap_usd=, limit=, filing_item=, evidence_basis=)`: the rules of every sector, the
//!   sector's own and the micro-cap rule, an ASCII marker matched on `[a-z0-9]` boundaries; per unit
//!   the strongest rule of each category; the excerpt around the marker (520 characters), the
//!   contract cash direction; ranked by importance then position, de-duplicated by category and
//!   text, one per category first; ids `F-<receipt[-6:]>-<sha256[:10]>`.
//! * [`findings_summary`].
//!
//! Text is Python's: `str.lower()` (Rust's `to_lowercase`), `\s` = `str.isspace`, lengths in
//! characters. HTML is read as Python's `HTMLParser(convert_charrefs=True)` reads SEC documents
//! (tags, comments, declarations, `script`/`style` raw text, the references of
//! [`crate::business_us::unescape`]).

use std::sync::LazyLock;

use regex::Regex;
use sha2::{Digest, Sha256};

use crate::py_compat::{PyDict, PyValue, is_py_space, py_strip};
use crate::score_formulas::filing_assessment::{
    FILING_EXTRACTION_REVISION, FindingAssessment, assess_evidence, filing_sector_key,
};

/// `_UNIVERSAL_LENSES`.
pub const UNIVERSAL_LENSES: [&str; 5] = [
    "유동성·계속기업·현금 runway",
    "희석(ATM·shelf·워런트·전환증권·역분할)",
    "상장유지·거래정지·감사인·내부통제",
    "계약의 금액·지급방향·마일스톤·해지권·IP",
    "특수관계자·우발채무·소송",
];

/// `_SECTOR_LENSES[key]`.
pub fn sector_lenses(key: &str) -> &'static [&'static str] {
    match key {
        "BIO" => &[
            "임상 단계·endpoint·통계유의성·등록 환자·중단 여부",
            "FDA/EMA 허가·보완요구·clinical hold",
            "현금소진·runway·파트너십 economics·특허 만료",
        ],
        "SOFTWARE" => &[
            "ARR·NRR·RPO·billings·deferred revenue",
            "SBC·고객집중·해지율·클라우드 원가",
        ],
        "SEMICONDUCTOR" => &[
            "재고·주문·가동률·고객집중·수출통제",
            "capex·공급계약·공정 수율",
        ],
        "FINANCE" => &["CET1·NIM·예금·유동성", "NPL·charge-off·충당금·CRE 익스포저"],
        "INDUSTRIAL" => &[
            "backlog·수주금액·취소권·마진",
            "가동능력·원재료·환경부채·capex",
        ],
        "CONSUMER" => &[
            "동일점매출·traffic·ticket·gross margin",
            "재고·리스·점포수·프로모션",
        ],
        "ENERGY" => &["매장량·생산량·실현가격·hedge", "capex·breakeven·부채 만기"],
        "REIT" => &[
            "NOI·occupancy·rent spread·AFFO",
            "부채 만기·금리·cap rate·tenant concentration",
        ],
        _ => &[],
    }
}

/// A company of this market cap (USD) or less gets the micro-cap lens and rule.
pub const MICROCAP_USD: f64 = 300_000_000.0;
/// The micro-cap lens.
pub const MICROCAP_LENS: &str = "마이크로캡 오버레이: runway·ATM/shelf·워런트·상장유지·역분할";

/// The company a filing is read for.
#[derive(Clone, Copy, Debug, Default)]
pub struct Company<'a> {
    /// The sector stated.
    pub sector: Option<&'a str>,
    /// The industry stated.
    pub industry: Option<&'a str>,
    /// The market cap, USD.
    pub market_cap_usd: Option<f64>,
}

impl Company<'_> {
    fn microcap(&self) -> bool {
        self.market_cap_usd.is_some_and(|cap| cap < MICROCAP_USD)
    }
}

/// `filing_analysis_lenses(sector, industry, market_cap_usd=…)`.
pub fn filing_analysis_lenses(company: &Company<'_>) -> Vec<String> {
    let key = filing_sector_key(company.sector, company.industry);
    let mut out: Vec<String> = UNIVERSAL_LENSES.iter().map(|s| (*s).to_string()).collect();
    out.extend(sector_lenses(key).iter().map(|s| (*s).to_string()));
    if company.microcap() {
        out.push(MICROCAP_LENS.to_string());
    }
    out
}

/// One rule: (category, importance, markers).
type Rule = (&'static str, &'static str, &'static [&'static str]);

/// `_RULES`.
const RULES: [Rule; 20] = [
    (
        "going_concern",
        "CRITICAL",
        &["going concern", "substantial doubt", "계속기업", "존속능력"],
    ),
    (
        "listing",
        "CRITICAL",
        &[
            "delist",
            "listing compliance",
            "nasdaq minimum bid",
            "minimum bid price",
            "거래정지",
            "상장폐지",
            "관리종목",
        ],
    ),
    (
        "financial_restatement",
        "CRITICAL",
        &[
            "should no longer be relied",
            "restatement",
            "재작성",
            "신뢰하지",
        ],
    ),
    (
        "internal_control",
        "CRITICAL",
        &[
            "material weakness",
            "material weaknesses",
            "내부통제 취약",
            "내부통제의 중요한 취약점",
        ],
    ),
    (
        "liquidity",
        "HIGH",
        &[
            "cash runway",
            "liquidity",
            "cash and cash equivalents",
            "working capital deficit",
            "현금성자산",
            "유동성",
        ],
    ),
    (
        "dilution",
        "HIGH",
        &[
            "at-the-market",
            "shelf registration",
            "warrant",
            "convertible",
            "reverse stock split",
            "유상증자",
            "전환사채",
            "신주인수권",
            "주식병합",
        ],
    ),
    (
        "contract",
        "HIGH",
        &[
            "agreement",
            "contract value",
            "milestone payment",
            "termination right",
            "공급계약",
            "계약금액",
            "마일스톤",
            "해지권",
        ],
    ),
    (
        "trading_status",
        "HIGH",
        &[
            "trading halt",
            "trading resumed",
            "거래 재개",
            "매매거래정지",
        ],
    ),
    (
        "regulatory",
        "HIGH",
        &[
            "fda",
            "ema",
            "clinical hold",
            "approval",
            "품목허가",
            "임상시험",
            "보완요구",
        ],
    ),
    (
        "clinical",
        "HIGH",
        &[
            "primary endpoint",
            "secondary endpoint",
            "enrollment",
            "statistically significant",
            "환자 등록",
            "유효성 평가",
        ],
    ),
    (
        "capital_adequacy",
        "HIGH",
        &["cet1", "tier 1 capital", "capital ratio", "자기자본비율"],
    ),
    (
        "credit_quality",
        "HIGH",
        &[
            "nonperforming",
            "charge-off",
            "credit loss",
            "commercial real estate",
            "부실채권",
            "대손충당",
        ],
    ),
    (
        "customer_concentration",
        "HIGH",
        &[
            "customer concentration",
            "major customer",
            "고객 집중",
            "단일 고객",
        ],
    ),
    ("backlog", "MEDIUM", &["backlog", "order book", "수주잔고"]),
    ("inventory", "MEDIUM", &["inventory", "재고"]),
    (
        "operating_metrics",
        "MEDIUM",
        &[
            "arr",
            "net revenue retention",
            "remaining performance obligation",
            "same-store",
            "occupancy",
            "affo",
            "noi",
        ],
    ),
    ("related_party", "HIGH", &["related party", "특수관계자"]),
    (
        "auditor",
        "HIGH",
        &[
            "auditor",
            "independent registered public accounting firm",
            "감사인",
        ],
    ),
    (
        "litigation",
        "HIGH",
        &[
            "litigation",
            "lawsuit",
            "legal proceeding",
            "소송",
            "가처분",
        ],
    ),
    (
        "debt",
        "MEDIUM",
        &[
            "debt maturity",
            "credit facility",
            "covenant",
            "채무",
            "차입",
        ],
    ),
];

/// `_SECTOR_RULES[key]`.
fn sector_rules(key: &str) -> &'static [Rule] {
    match key {
        "BIO" => &[
            (
                "clinical",
                "HIGH",
                &[
                    "phase 1",
                    "phase 2",
                    "phase 3",
                    "pivotal trial",
                    "clinical trial",
                    "adverse event",
                ],
            ),
            (
                "regulatory",
                "HIGH",
                &[
                    "pdufa",
                    "complete response letter",
                    "breakthrough therapy",
                    "orphan drug",
                ],
            ),
            (
                "patent",
                "HIGH",
                &["patent expiry", "patent expiration", "exclusivity"],
            ),
        ],
        "SOFTWARE" => &[
            (
                "operating_metrics",
                "MEDIUM",
                &[
                    "annual recurring revenue",
                    "net retention",
                    "rpo",
                    "billings",
                    "deferred revenue",
                ],
            ),
            (
                "stock_compensation",
                "MEDIUM",
                &["stock-based compensation", "share-based compensation"],
            ),
            (
                "customer_concentration",
                "HIGH",
                &["largest customer", "top customer"],
            ),
        ],
        "SEMICONDUCTOR" => &[
            (
                "capacity",
                "MEDIUM",
                &[
                    "utilization",
                    "wafer capacity",
                    "fab capacity",
                    "process yield",
                ],
            ),
            (
                "export_control",
                "HIGH",
                &["export control", "entity list", "export restriction"],
            ),
            (
                "customer_concentration",
                "HIGH",
                &["foundry customer", "single customer"],
            ),
        ],
        "FINANCE" => &[
            (
                "capital_adequacy",
                "HIGH",
                &[
                    "common equity tier 1",
                    "risk-weighted assets",
                    "liquidity coverage ratio",
                ],
            ),
            (
                "credit_quality",
                "HIGH",
                &[
                    "net charge-off",
                    "non-performing",
                    "allowance for credit losses",
                    "cre exposure",
                ],
            ),
            (
                "operating_metrics",
                "MEDIUM",
                &[
                    "net interest margin",
                    "deposit outflow",
                    "uninsured deposits",
                ],
            ),
        ],
        "INDUSTRIAL" => &[
            (
                "backlog",
                "MEDIUM",
                &["book-to-bill", "order cancellation", "remaining backlog"],
            ),
            (
                "capacity",
                "MEDIUM",
                &["capacity expansion", "plant utilization", "raw material"],
            ),
        ],
        "CONSUMER" => &[
            (
                "operating_metrics",
                "MEDIUM",
                &[
                    "comparable sales",
                    "same store sales",
                    "customer traffic",
                    "average ticket",
                ],
            ),
            (
                "inventory",
                "MEDIUM",
                &["inventory markdown", "promotional activity"],
            ),
        ],
        "ENERGY" => &[
            (
                "reserves",
                "HIGH",
                &[
                    "proved reserves",
                    "reserve replacement",
                    "production volume",
                    "realized price",
                ],
            ),
            (
                "debt",
                "MEDIUM",
                &["hedging program", "breakeven", "drilling capex"],
            ),
        ],
        "REIT" => &[
            (
                "operating_metrics",
                "MEDIUM",
                &[
                    "same store noi",
                    "rent spread",
                    "lease expiration",
                    "tenant concentration",
                ],
            ),
            (
                "debt",
                "HIGH",
                &[
                    "debt maturity",
                    "weighted average interest rate",
                    "secured debt",
                ],
            ),
        ],
        _ => &[],
    }
}

/// The micro-cap rule.
const MICROCAP_RULE: Rule = (
    "microcap_financing",
    "HIGH",
    &[
        "equity line",
        "at-the-market",
        "shelf registration",
        "reverse split",
        "minimum bid",
    ],
);

/// `_IMPORTANCE_ORDER`.
pub fn importance_rank(importance: &str) -> i64 {
    match importance {
        "CRITICAL" => 4,
        "HIGH" => 3,
        "MEDIUM" => 2,
        "INFO" => 1,
        _ => 0,
    }
}

// ── text ────────────────────────────────────────────────────────────────────────────────────

/// `re.sub(r"[ \t\f\v]+", " ", text)`.
fn collapse_blanks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut run = false;
    for c in text.chars() {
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
}

/// `re.sub(r"\s+", " ", text)` (`\s` = `str.isspace`).
pub fn collapse_spaces(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut run = false;
    for c in text.chars() {
        if is_py_space(c) {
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
}

/// `re.sub(r"\s*\|\s*", " | ", text)` (leftmost matches, as the regex).
fn spaced_pipes(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let mut k = i;
        while k < chars.len() && is_py_space(chars[k]) {
            k += 1;
        }
        if k < chars.len() && chars[k] == '|' {
            let mut e = k + 1;
            while e < chars.len() && is_py_space(chars[e]) {
                e += 1;
            }
            out.push_str(" | ");
            i = e;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

fn prefix(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

/// Python's `len`.
fn len(text: &str) -> usize {
    text.chars().count()
}

// ── the structural extractor ───────────────────────────────────────────────────────────────

const BLOCK_TAGS: [&str; 15] = [
    "address", "article", "br", "div", "h1", "h2", "h3", "h4", "h5", "h6", "li", "p", "section",
    "table", "tr",
];
const HIDDEN_TAGS: [&str; 4] = ["script", "style", "noscript", "ix:hidden"];

fn is_heading(tag: &str) -> bool {
    matches!(tag, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
}

/// `_StructuralTextExtractor` (module doc): blocks of (section, text).
#[derive(Default)]
struct Structural {
    blocks: Vec<(Option<String>, String)>,
    parts: String,
    hidden: usize,
    heading: Option<String>,
    section: Option<String>,
}

impl Structural {
    fn flush(&mut self) {
        let joined = std::mem::take(&mut self.parts);
        let text = spaced_pipes(&collapse_blanks(&joined));
        let text = text.trim_matches(|c| matches!(c, ' ' | '|' | '\r' | '\n' | '\t'));
        if text.is_empty() {
            return;
        }
        self.blocks.push((self.section.clone(), text.to_string()));
        if self.heading.is_some() {
            self.section = Some(prefix(text, 180));
        }
    }

    fn start(&mut self, tag: &str) {
        if HIDDEN_TAGS.contains(&tag) {
            self.hidden += 1;
            return;
        }
        if self.hidden > 0 {
            return;
        }
        if BLOCK_TAGS.contains(&tag) {
            self.flush();
        }
        if is_heading(tag) {
            self.heading = Some(tag.to_string());
        } else if matches!(tag, "td" | "th") && !self.parts.is_empty() {
            self.parts.push_str(" | ");
        }
    }

    fn end(&mut self, tag: &str) {
        if HIDDEN_TAGS.contains(&tag) {
            self.hidden = self.hidden.saturating_sub(1);
            return;
        }
        if self.hidden > 0 {
            return;
        }
        if BLOCK_TAGS.contains(&tag) || is_heading(tag) {
            self.flush();
        }
        if self.heading.as_deref() == Some(tag) {
            self.heading = None;
        }
    }

    fn data(&mut self, text: &str) {
        if self.hidden == 0 && !text.is_empty() {
            self.parts.push_str(text);
        }
    }
}

/// The end of a tag starting at `text[0] == '<'`: the index after its `>`, quotes respected.
fn tag_end(text: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (i, b) in text.bytes().enumerate().skip(1) {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i + 1),
            None => {}
        }
    }
    None
}

/// The first `</name` in `text`, ASCII case ignored.
fn find_end_tag(text: &str, name: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let wanted = name.as_bytes();
    let mut from = 0;
    while let Some(at) = text[from..].find("</") {
        let start = from + at + 2;
        if bytes.len() >= start + wanted.len()
            && bytes[start..start + wanted.len()].eq_ignore_ascii_case(wanted)
        {
            return Some(from + at);
        }
        from = start;
    }
    None
}

/// The structural extractor's blocks of `html` (module doc).
fn structural_blocks(html: &str) -> Vec<(Option<String>, String)> {
    let mut ex = Structural::default();
    let mut rest = html;
    let mut data = String::new();
    let deliver = |data: &mut String, ex: &mut Structural| {
        if !data.is_empty() {
            ex.data(&crate::business_us::unescape(data));
            data.clear();
        }
    };
    while !rest.is_empty() {
        let Some(at) = rest.find('<') else {
            data.push_str(rest);
            break;
        };
        data.push_str(&rest[..at]);
        let tag = &rest[at..];
        if tag.starts_with("<!--") {
            deliver(&mut data, &mut ex);
            rest = tag.find("-->").map_or("", |end| &tag[end + 3..]);
            continue;
        }
        if tag.starts_with("<!") || tag.starts_with("<?") {
            deliver(&mut data, &mut ex);
            rest = tag.find('>').map_or("", |end| &tag[end + 1..]);
            continue;
        }
        let closing = tag.starts_with("</");
        let name_at = if closing { 2 } else { 1 };
        if !tag[name_at..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
        {
            data.push('<');
            rest = &tag[1..];
            continue;
        }
        let Some(end) = tag_end(tag) else {
            break;
        };
        deliver(&mut data, &mut ex);
        let name: String = tag[name_at..end]
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != '/' && *c != '>')
            .collect::<String>()
            .to_ascii_lowercase();
        let self_closing = !closing && tag[..end].trim_end_matches('>').ends_with('/');
        rest = &tag[end..];
        if closing {
            ex.end(&name);
            continue;
        }
        ex.start(&name);
        if self_closing {
            ex.end(&name);
            continue;
        }
        if name == "script" || name == "style" {
            // Raw text up to its end tag (no tags inside; hidden).
            rest = find_end_tag(rest, &name).map_or("", |stop| &rest[stop..]);
        }
    }
    deliver(&mut data, &mut ex);
    ex.flush();
    ex.blocks
}

static HTML_TAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)<\s*(?:html|body|div|p|table|tr|td|h[1-6])\b")
        .unwrap_or_else(|e| panic!("filing_findings html regex: {e}"))
});
static PLAIN_HEADING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:item\s+\d+(?:\.\d{1,2}|[a-z])?\b|제\s*\d+\s*조\b|\[exhibit\b)")
        .unwrap_or_else(|e| panic!("filing_findings heading regex: {e}"))
});
static SPLIT_AHEAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:Item\s+\d|제\s*\d+\s*조)")
        .unwrap_or_else(|e| panic!("filing_findings split regex: {e}"))
});

/// `_split_block(text)`: one unit for a table row or a block of at most 520 characters, else the
/// sentences (a whitespace run after `.`, `!`, `?`, `。`, or before `Item <n>` / `제 <n> 조`).
fn split_block(text: &str) -> Vec<String> {
    let normalized = collapse_blanks(text);
    let normalized = py_strip(&normalized);
    if normalized.is_empty() {
        return Vec::new();
    }
    if normalized.contains(" | ") || len(normalized) <= 520 {
        return vec![normalized.to_string()];
    }
    let mut out: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut chars = normalized.char_indices().peekable();
    let mut prev: Option<char> = None;
    while let Some((at, c)) = chars.next() {
        if !is_py_space(c) {
            current.push(c);
            prev = Some(c);
            continue;
        }
        // The whole whitespace run.
        let mut end = at + c.len_utf8();
        let mut run = String::from(c);
        while let Some(&(next_at, next)) = chars.peek() {
            if !is_py_space(next) {
                break;
            }
            run.push(next);
            end = next_at + next.len_utf8();
            chars.next();
        }
        let after_stop = matches!(prev, Some('.' | '!' | '?' | '。'));
        if after_stop || SPLIT_AHEAD.is_match(&normalized[end..]) {
            out.push(std::mem::take(&mut current));
        } else {
            current.push_str(&run);
        }
        prev = run.chars().last();
    }
    out.push(current);
    out.into_iter()
        .map(|part| py_strip(&part).to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

/// One evidence unit: its text and locator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    /// The text.
    pub text: String,
    /// `section:<…>|block:<n>|part:<k>`.
    pub locator: String,
}

/// `_evidence_units(text)` (module doc).
pub fn evidence_units(text: &str) -> Vec<Unit> {
    let blocks: Vec<(Option<String>, String)> = if HTML_TAG.is_match(text) {
        structural_blocks(text)
    } else {
        let mut blocks = Vec::new();
        let mut section: Option<String> = None;
        for line in text.split(['\r', '\n']) {
            let normalized = collapse_spaces(line);
            let normalized = py_strip(&normalized);
            if normalized.is_empty() {
                continue;
            }
            if PLAIN_HEADING.is_match(normalized) {
                section = Some(prefix(normalized, 180));
            }
            blocks.push((section.clone(), normalized.to_string()));
        }
        if blocks.is_empty() {
            let normalized = collapse_spaces(text);
            let normalized = py_strip(&normalized);
            if !normalized.is_empty() {
                blocks.push((None, normalized.to_string()));
            }
        }
        blocks
    };
    let mut units = Vec::new();
    for (index, (section, block)) in blocks.iter().enumerate() {
        for (k, part) in split_block(block).into_iter().enumerate() {
            let minimum = if part.contains(" | ") { 12 } else { 30 };
            if len(&part) < minimum {
                continue;
            }
            let mut locator = format!("block:{}", index + 1);
            if let Some(section) = section.as_deref().filter(|s| !s.is_empty()) {
                locator = format!("section:{section}|{locator}");
            }
            if k > 0 {
                locator.push_str(&format!("|part:{}", k + 1));
            }
            units.push(Unit {
                text: part,
                locator: prefix(&locator, 260),
            });
        }
    }
    units
}

// ── markers ─────────────────────────────────────────────────────────────────────────────────

fn ascii_word(b: u8) -> bool {
    b.is_ascii_lowercase() || b.is_ascii_digit()
}

/// The char index of the first match of `marker` in lowered `lower`: an ASCII marker on
/// `[a-z0-9]` boundaries (`(?<![a-z0-9])marker(?![a-z0-9])`), another a substring.
fn marker_at(lower: &str, marker: &str) -> Option<usize> {
    let wanted = marker.to_lowercase();
    if !marker.is_ascii() {
        return lower.find(&wanted).map(|at| lower[..at].chars().count());
    }
    let bytes = lower.as_bytes();
    let mut from = 0;
    while let Some(found) = lower[from..].find(&wanted) {
        let at = from + found;
        let end = at + wanted.len();
        let before = at == 0 || !ascii_word(bytes[at - 1]);
        let after = end >= bytes.len() || !ascii_word(bytes[end]);
        if before && after {
            return Some(lower[..at].chars().count());
        }
        // Next char boundary.
        from = at + lower[at..].chars().next().map_or(1, char::len_utf8);
    }
    None
}

/// `_markers_matcher(markers)(lower)`.
fn matches_any(lower: &str, markers: &[&str]) -> bool {
    markers.iter().any(|m| marker_at(lower, m).is_some())
}

/// `_evidence_excerpt(text, markers, limit=520)`.
fn evidence_excerpt(text: &str, markers: &[&str], limit: usize) -> String {
    let normalized = collapse_blanks(text);
    let normalized = py_strip(&normalized);
    let chars: Vec<char> = normalized.chars().collect();
    if chars.len() <= limit {
        return normalized.to_string();
    }
    let lower = normalized.to_lowercase();
    let anchor = markers
        .iter()
        .filter_map(|m| marker_at(&lower, m))
        .min()
        .unwrap_or(0);
    let start = anchor.saturating_sub(180).min(chars.len() - limit);
    let mut excerpt: Vec<char> = chars[start..start + limit].to_vec();
    if start > 0 {
        excerpt[0] = '…';
    }
    if start + limit < chars.len()
        && let Some(last) = excerpt.last_mut()
    {
        *last = '…';
    }
    excerpt.into_iter().collect()
}

/// `_contract_direction(sentence)`.
fn contract_direction(sentence: &str) -> Option<&'static str> {
    let lower = sentence.to_lowercase();
    if !["agreement", "contract", "계약"]
        .iter()
        .any(|m| lower.contains(m))
    {
        return None;
    }
    if [
        "paid by the company",
        "company shall pay",
        "지급하기로",
        "지급할 예정",
    ]
    .iter()
    .any(|m| lower.contains(m))
    {
        return Some("계약 현금방향: 회사의 지급/비용 가능성 — 매출 계약으로 오독 금지");
    }
    if [
        "payable to the company",
        "customer shall pay",
        "수령",
        "매출",
    ]
    .iter()
    .any(|m| lower.contains(m))
    {
        return Some("계약 현금방향: 회사 수취/매출 가능성 — 인식 조건 별도 확인");
    }
    None
}

/// `re.sub(r"\W+", "", text)`: letters, numbers and `_` kept.
pub fn word_chars(text: &str) -> String {
    static NON_WORD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[^\p{L}\p{N}_]+").unwrap_or_else(|e| panic!("filing_findings word regex: {e}"))
    });
    NON_WORD.replace_all(text, "").into_owned()
}

// ── findings ────────────────────────────────────────────────────────────────────────────────

/// One `FilingFinding`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    /// `finding_id`.
    pub finding_id: String,
    /// `category`.
    pub category: String,
    /// `importance`.
    pub importance: String,
    /// `text`.
    pub text: String,
    /// `filing_item`.
    pub filing_item: Option<String>,
    /// `evidence_basis` (`BODY` · `METADATA` · `STRUCTURED`).
    pub evidence_basis: Option<String>,
    /// `source_locator`.
    pub source_locator: Option<String>,
    /// `risk_level`.
    pub risk_level: Option<String>,
    /// `confirmation_status`.
    pub confirmation_status: Option<String>,
    /// `impact_direction`.
    pub impact_direction: Option<String>,
    /// `extraction_revision`.
    pub extraction_revision: Option<String>,
    /// `source_fingerprint`.
    pub source_fingerprint: Option<String>,
}

impl Finding {
    /// `FilingFinding.to_dict()`: the four required fields, then the stated optional ones.
    pub fn to_py(&self) -> PyValue {
        let mut d = PyDict::new();
        d.set("finding_id", self.finding_id.as_str());
        d.set("category", self.category.as_str());
        d.set("importance", self.importance.as_str());
        d.set("text", self.text.as_str());
        for (name, value) in [
            ("filing_item", &self.filing_item),
            ("evidence_basis", &self.evidence_basis),
            ("source_locator", &self.source_locator),
            ("risk_level", &self.risk_level),
            ("confirmation_status", &self.confirmation_status),
            ("impact_direction", &self.impact_direction),
            ("extraction_revision", &self.extraction_revision),
            ("source_fingerprint", &self.source_fingerprint),
        ] {
            if let Some(value) = value {
                d.set(name, value.as_str());
            }
        }
        PyValue::Dict(d)
    }

    /// `filing_finding_risk_rank(finding)`: its explicit semantics, else its evidence re-assessed
    /// ([`FindingAssessment::risk_rank`]).
    pub fn risk_rank(&self) -> i64 {
        let (category, status, direction, risk) = match &self.confirmation_status {
            Some(status) => (
                self.category.clone(),
                status.clone(),
                self.impact_direction
                    .clone()
                    .filter(|d| !d.is_empty())
                    .unwrap_or_else(|| "UNKNOWN".to_string()),
                self.risk_level.clone(),
            ),
            None => {
                let (category, status, direction, risk) =
                    assess_evidence(&self.category, &self.text, self.evidence_basis.as_deref());
                (
                    category,
                    status.to_string(),
                    direction.to_string(),
                    risk.map(str::to_string),
                )
            }
        };
        FindingAssessment {
            category,
            confirmation_status: status,
            impact_direction: direction,
            risk_level: risk,
            assessment_revision: self
                .extraction_revision
                .clone()
                .unwrap_or_else(|| FILING_EXTRACTION_REVISION.to_string()),
        }
        .risk_rank()
    }
}

fn sha_hex(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// The last `n` characters (`receipt_no[-n:]`).
pub fn tail(text: &str, n: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    chars[chars.len().saturating_sub(n)..].iter().collect()
}

/// `build_filing_findings(text, receipt_no=…, sector=…, industry=…, market_cap_usd=…, limit=…,
/// filing_item=…, evidence_basis=…)` (module doc).
pub fn build_filing_findings(
    text: &str,
    receipt_no: &str,
    company: &Company<'_>,
    limit: usize,
    filing_item: Option<&str>,
    evidence_basis: &str,
) -> Vec<Finding> {
    if limit == 0 {
        return Vec::new();
    }
    let key = filing_sector_key(company.sector, company.industry);
    let mut rules: Vec<Rule> = RULES.to_vec();
    rules.extend_from_slice(sector_rules(key));
    if company.microcap() {
        rules.push(MICROCAP_RULE);
    }
    let fingerprint = sha_hex(text);
    // (rank, position, category, importance, locator, sentence, confirmation, impact, risk)
    type Ranked = (
        i64,
        usize,
        String,
        String,
        String,
        String,
        String,
        String,
        Option<String>,
    );
    let mut ranked: Vec<Ranked> = Vec::new();
    for (index, unit) in evidence_units(text).iter().enumerate() {
        let lower = unit.text.to_lowercase();
        // The strongest rule of each category, categories in first-match order.
        let mut by_category: Vec<Rule> = Vec::new();
        for rule in rules.iter().filter(|r| matches_any(&lower, r.2)) {
            match by_category.iter_mut().find(|held| held.0 == rule.0) {
                Some(held) => {
                    if importance_rank(rule.1) > importance_rank(held.1) {
                        *held = *rule;
                    }
                }
                None => by_category.push(*rule),
            }
        }
        for (category, importance, markers) in by_category {
            let (category, confirmation, impact, risk) =
                assess_evidence(category, &unit.text, Some(evidence_basis));
            let mut bounded = evidence_excerpt(&unit.text, markers, 520);
            if let Some(direction) = contract_direction(&unit.text) {
                bounded = format!("{direction}. 근거: {bounded}");
                if len(&bounded) > 520 {
                    let head = prefix(&bounded, 519);
                    bounded = format!("{}…", head.trim_end_matches(is_py_space));
                }
            }
            let importance = if matches!(confirmation, "RESOLVED" | "NEGATED" | "REFERENCE") {
                "INFO"
            } else if category == "corporate_document_restatement" {
                "HIGH"
            } else {
                importance
            };
            ranked.push((
                importance_rank(importance),
                index,
                category,
                importance.to_string(),
                unit.locator.clone(),
                bounded,
                confirmation.to_string(),
                impact.to_string(),
                risk.map(str::to_string),
            ));
        }
    }
    // `ranked.sort(reverse=True)`: importance, then the earlier unit, then the category (desc).
    ranked.sort_by(|a, b| {
        (b.0, a.1)
            .cmp(&(a.0, b.1))
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| b.3.cmp(&a.3))
            .then_with(|| b.4.cmp(&a.4))
            .then_with(|| b.5.cmp(&a.5))
    });
    let mut candidates: Vec<Finding> = Vec::new();
    let mut seen: Vec<(String, String)> = Vec::new();
    for (_, _, category, importance, locator, sentence, confirmation, impact, risk) in ranked {
        let fp = (
            category.clone(),
            prefix(&word_chars(&sentence.to_lowercase()), 160),
        );
        if seen.contains(&fp) {
            continue;
        }
        seen.push(fp);
        let digest = sha_hex(&format!(
            "{FILING_EXTRACTION_REVISION}|{fingerprint}|{receipt_no}|{}|{evidence_basis}|{category}|{sentence}",
            filing_item.unwrap_or_default()
        ));
        candidates.push(Finding {
            finding_id: format!("F-{}-{}", tail(receipt_no, 6), &digest[..10]),
            category,
            importance,
            text: sentence,
            filing_item: filing_item.map(str::to_string),
            evidence_basis: Some(evidence_basis.to_string()),
            source_locator: Some(locator),
            risk_level: risk,
            confirmation_status: Some(confirmation),
            impact_direction: Some(impact),
            extraction_revision: Some(FILING_EXTRACTION_REVISION.to_string()),
            source_fingerprint: Some(fingerprint.clone()),
        });
    }
    // One finding per category first, then the rest by rank.
    let mut findings: Vec<Finding> = Vec::new();
    let mut categories: Vec<&str> = Vec::new();
    for finding in &candidates {
        if categories.contains(&finding.category.as_str()) {
            continue;
        }
        categories.push(&finding.category);
        findings.push(finding.clone());
        if findings.len() >= limit {
            return findings;
        }
    }
    let picked: Vec<String> = findings.iter().map(|f| f.finding_id.clone()).collect();
    findings.extend(
        candidates
            .iter()
            .filter(|f| !picked.contains(&f.finding_id))
            .cloned(),
    );
    findings.truncate(limit);
    findings
}

/// `findings_summary(findings, limit=…)`: `[id] text` of the first `max(1, limit)`, ` | `-joined.
pub fn findings_summary(findings: &[Finding], limit: usize) -> Option<String> {
    if findings.is_empty() {
        return None;
    }
    Some(
        findings
            .iter()
            .take(limit.max(1))
            .map(|f| format!("[{}] {}", f.finding_id, f.text))
            .collect::<Vec<_>>()
            .join(" | "),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Table cells joined, a heading the section of what follows, hidden content dropped, the
    /// unit floors (30 / 12).
    #[test]
    fn the_structural_extractor_keeps_rows_and_sections() {
        let html = "<html><body><h2>Item 2.02 Results</h2><script>var x='<p>';</script>\
            <p>Revenue grew strongly and the company   expects&nbsp;more growth.</p>\
            <table><tr><td>Backlog</td><td>$1.2 billion</td></tr><tr><td>x</td></tr></table>\
            <ix:hidden><p>hidden fact text that is long enough to count</p></ix:hidden><br/></body></html>";
        let units = evidence_units(html);
        let texts: Vec<&str> = units.iter().map(|u| u.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "Revenue grew strongly and the company expects\u{a0}more growth.",
                "Backlog | $1.2 billion"
            ]
        );
        assert_eq!(units[0].locator, "section:Item 2.02 Results|block:2");
        assert_eq!(units[1].locator, "section:Item 2.02 Results|block:3");
    }

    /// Python's split of a long block and its pipe spacing.
    #[test]
    fn long_blocks_split_into_sentences() {
        assert_eq!(spaced_pipes("a || b"), "a |  | b");
        assert_eq!(spaced_pipes(" |x| "), " | x | ");
        let long = format!("{} Done. Next  Item 2 x.  y", "w".repeat(530));
        let parts = split_block(&long);
        assert_eq!(parts.len(), 4);
        assert_eq!(&parts[1..], ["Next", "Item 2 x.", "y"]);
    }

    /// ASCII markers on word boundaries (`ema` is not in `remained`), the strongest rule per
    /// category, the excerpt and the stable ids.
    #[test]
    fn findings_follow_the_rules() {
        assert_eq!(marker_at("it remained", "ema"), None);
        assert_eq!(marker_at("the ema approved", "ema"), Some(4));
        assert_eq!(marker_at("유동성 위기", "유동성"), Some(0));
        let text = "The Company identified substantial doubt about its ability to continue as a going concern.\n\
                    The Company entered into an agreement under which the customer shall pay milestone amounts.";
        let company = Company::default();
        let found = build_filing_findings(text, "0000320193-26-000010", &company, 8, None, "BODY");
        let categories: Vec<&str> = found.iter().map(|f| f.category.as_str()).collect();
        assert_eq!(categories, ["going_concern", "contract"]);
        assert_eq!(found[0].confirmation_status.as_deref(), Some("CONFIRMED"));
        assert_eq!(found[0].risk_level.as_deref(), Some("CRITICAL"));
        assert!(
            found[1]
                .text
                .starts_with("계약 현금방향: 회사 수취/매출 가능성"),
            "{}",
            found[1].text
        );
        // The Python's ids, locators and fingerprint (`build_filing_findings` on the same text).
        assert_eq!(found[0].finding_id, "F-000010-50247473d7");
        assert_eq!(found[1].finding_id, "F-000010-8b976084c1");
        assert_eq!(found[1].source_locator.as_deref(), Some("block:2"));
        assert_eq!(
            found[0].source_fingerprint.as_deref(),
            Some("09c11fc563ca7cf36bf91f2d69801958888eaab612a84a6a494ee22ce2d61485")
        );
        assert_eq!(found[1].risk_level, None);
        assert_eq!(found[0].risk_rank(), 4);
        let again = build_filing_findings(text, "0000320193-26-000010", &company, 8, None, "BODY");
        assert_eq!(found, again);
        let summary = findings_summary(&found, 3).expect("summary");
        assert!(summary.starts_with(&format!("[{}] The Company identified", found[0].finding_id)));
        let lenses = filing_analysis_lenses(&Company {
            sector: Some("Health Care"),
            industry: Some("Biotechnology"),
            market_cap_usd: Some(1e8),
        });
        assert_eq!(lenses.len(), 5 + 3 + 1);
    }
}
