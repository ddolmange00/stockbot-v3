//! KR customers and suppliers from the companies' own 사업보고서 (RPT-N8,
//! `docs/research/2026-10-14-report-gaps-design.md` "RPT-N3–N8"): `relations.v1` edges of
//! `source_id` [`SOURCE_ID`], one per (filing, role, period, counterparty) — "this filing named
//! this counterparty as a customer / supplier of this period".
//!
//! * Input — `stock-filings dart-business`' cache (`bizdoc_<rcept_no>`): the latest 사업보고서 of
//!   every KR company with a DART corp code, its II. 사업의 내용 sections 2. 주요 제품 및 서비스,
//!   3. 원재료 및 생산설비 and 4. 매출 및 수주상황 (where the 매출처 and 매입처 tables are; the
//!   위험관리 및 파생거래 section's swap counterparties and the 주요계약 section are not read),
//!   and the cover (corp code, name, fiscal period). The DART corp registry (`corpcode_latest`,
//!   every company listed or not) names the counterparties.
//! * The table rules ([`extract`]) are the WIP Python oracle's (`dart_business_tables.py`,
//!   kr-relations 56c888ef9), rule for rule — each regex beside the Python line it mirrors: the
//!   column head decides the role (a role word → that role; a neutral head → the heading and the
//!   paragraphs before the table, buying or selling words on one side only; a weak head like
//!   `회사명` → only with an explicit counterparty word and never in a group-company table);
//!   classification words are not counterparties; a name needs entity evidence (a corporate mark,
//!   the registry, a public-body ending, a Latin name) or is anonymous (`A사`, `고객1`), else it
//!   is counted, not written; a share is read only from its own row of a table with no item
//!   column.
//! * Edge ([`normalize`]): `src` = the filer (`dart:<corp>`, its instrument); a 매출처 table →
//!   `CUSTOMER` (the filer sells to dst), a 매입처 table → `SUPPLIER` (dst sells to the filer).
//!   `dst` = the one registry company of exactly that normalized name (`dart:<corp>`, and its
//!   instrument when listed and resolvable then), else `name:<as written>`; an anonymous one is
//!   `anonymous:<filer corp>/<as written>` (never an instrument). No fuzzy match. Every place
//!   the filing names the same counterparty for the same role and period is one edge
//!   (`attrs.locators`). `period` = the report's fiscal end, or the year a column head names when
//!   it names another one. `weight` = the stated percentage when every place states the same one;
//!   never computed.
//! * Available: the receipt's Seoul date (`available_date`, `NEXT_SESSION` — DART states no
//!   instant); instruments resolved at that day's end (no later than the cache's receipt).
//! * Committed onto `relations/source=dart_business_table/period=<YYYY>` ([`commit`]): an edge the
//!   partition already holds with the same content is not written again; a changed one is the
//!   next revision (`supersedes`). Committed rows never change.
//! * Observation only (weight 0): no selection, sizing or score reads it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use arrow::array::RecordBatch;
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use stock_domain::canonical::{
    RELATIONS_DATASET, RelationRow, relation_period_year, relations_batch, validate_partition,
    validate_relations_batches, visit_relation_rows,
};
use stock_domain::lake::relations_partition_segment;
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::schema::RELATIONS_V1;

use crate::dart_grid::{GridTable, clean, head_labels, read_tables};
use crate::error::{Result, invalid};
use crate::ingest::read_committed;

/// The `relations.v1` source.
pub const SOURCE_ID: &str = "dart_business_table";

/// The rules' revision (the oracle's `dart_business_tables.v1`, read on sections 2–4 only).
pub const PARSER_REVISION: &str = "dart-business-tables.2026-10-15.1";

/// The commit's writer.
pub const WRITER_ID: &str = "stock_analysis_relations_kr";

/// A quoted cell's most characters (`QUOTE_LIMIT`).
const QUOTE_LIMIT: usize = 300;

// ── The oracle's vocabularies (dart_business_tables.py), verbatim ─────────────────────────────

/// `CUSTOMER_HEADS`.
const CUSTOMER_HEADS: [&str; 9] = [
    "매출처",
    "고객사",
    "고객명",
    "주요고객",
    "발주처",
    "판매처",
    "납품처",
    "수요처",
    "발주기관",
];
/// `SUPPLIER_HEADS`.
const SUPPLIER_HEADS: [&str; 8] = [
    "매입처",
    "구입처",
    "공급처",
    "공급사",
    "공급업체",
    "공급자",
    "조달처",
    "구매처",
];
/// `NEUTRAL_HEADS`.
const NEUTRAL_HEADS: [&str; 4] = ["거래처", "거래상대방", "거래상대", "거래선"];
/// `WEAK_HEADS`.
const WEAK_HEADS: [&str; 4] = ["회사명", "업체명", "상호", "법인명"];
/// `GROUP_TABLE_WORDS`.
const GROUP_TABLE_WORDS: [&str; 7] = [
    "계열",
    "종속",
    "연결대상",
    "연결회사",
    "관계기업",
    "자회사",
    "지배기업",
];
/// `_SELL_WORDS`.
const SELL_WORDS: [&str; 5] = ["매출", "판매", "수주", "납품", "고객"];
/// `_BUY_WORDS`.
const BUY_WORDS: [&str; 7] = [
    "매입",
    "원재료",
    "구매",
    "구입",
    "조달",
    "공급사",
    "공급업체",
];
/// `_EXPLICIT_WORDS`.
const EXPLICIT_WORDS: [&str; 7] = [
    "매출처",
    "매입처",
    "고객",
    "공급사",
    "공급업체",
    "구입처",
    "거래처",
];
/// `ITEM_HEADS`.
const ITEM_HEADS: [&str; 8] = [
    "품목",
    "품명",
    "제품",
    "원재료",
    "원자재",
    "상품",
    "부문",
    "사업부",
];
/// `SHARE_HEADS`.
const SHARE_HEADS: [&str; 4] = ["비율", "비중", "%", "점유율"];
/// `AMOUNT_HEADS`.
const AMOUNT_HEADS: [&str; 5] = ["매출액", "매입액", "금액", "매출", "매입"];
/// `NOT_A_COUNTERPARTY` (compared squashed, lowercase) — the oracle's 69 words.
const NOT_A_COUNTERPARTY: &[&str] = &[
    "합계",
    "계",
    "소계",
    "총계",
    "누계",
    "기타",
    "기타거래처",
    "기타매출처",
    "기타매입처",
    "기타고객",
    "기타업체",
    "국내",
    "해외",
    "수출",
    "내수",
    "수입",
    "국산",
    "국내외",
    "국내업체",
    "해외업체",
    "해외법인",
    "국내법인",
    "내부거래",
    "연결조정",
    "연결조정분",
    "내부거래제거",
    "없음",
    "해당없음",
    "해당사항없음",
    "n/a",
    "na",
    "구분",
    "계열회사",
    "관계회사",
    "특수관계자",
    "다수",
    "불특정다수",
    "일반소비자",
    "소비자",
    "개인",
    "개인고객",
    "일반고객",
    "소매고객",
    "대리점",
    "직판",
    "직접판매",
    "신규",
    "기존",
    "수용가",
    "관공서",
    "공공기관",
    "민간",
    "정부",
    "자체생산",
    "자체",
    "본사",
    "주요매출처",
    "주요매입처",
    "매출처",
    "매입처",
    "거래처",
    "고객",
    "공급처",
    "공급사",
    "구입처",
    "발주처",
    "미정",
    "비공개",
    "영업비밀",
];
/// `CORP_MARKS`.
const CORP_MARKS: [&str; 11] = [
    "㈜",
    "(주)",
    "\u{ff08}주\u{ff09}",
    "(株)",
    "주식회사",
    "(유)",
    "유한회사",
    "(재)",
    "재단법인",
    "(사)",
    "사단법인",
];

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|e| panic!("relations_kr regex {pattern:?}: {e}"))
}

// _ANONYMOUS
static ANONYMOUS: LazyLock<[Regex; 6]> = LazyLock::new(|| {
    [
        // re.compile(r"^[A-Za-z]\s*(사|社|업체|고객|고객사|기업)$")
        re(r"^[A-Za-z]\s*(사|社|업체|고객|고객사|기업)$"),
        // re.compile(r"^(고객|고객사|업체|거래처|매출처|매입처|공급사|기업|회사)\s*[A-Z0-9]{1,3}$")
        re(r"^(고객|고객사|업체|거래처|매출처|매입처|공급사|기업|회사)\s*[A-Z0-9]{1,3}$"),
        // re.compile(r"^(customer|client|supplier|vendor|company)\s*[a-z0-9]{1,3}$", re.IGNORECASE)
        re(r"(?i)^(customer|client|supplier|vendor|company)\s*[a-z0-9]{1,3}$"),
        // re.compile(r"^[A-Z]{1,2}$")
        re(r"^[A-Z]{1,2}$"),
        // re.compile(r"^([A-Z]{1,3}\d{0,2}|OO|○○|\*\*)\s*(사|社)(\s*외\s*\d+\s*개(사)?)?$")
        re(r"^([A-Z]{1,3}\d{0,2}|OO|○○|\*\*)\s*(사|社)(\s*외\s*\d+\s*개(사)?)?$"),
        // re.compile(r"^(주요)?(매출처|매입처|고객사?|거래처|공급사)\s*\d{1,2}$")
        re(r"^(주요)?(매출처|매입처|고객사?|거래처|공급사)\s*\d{1,2}$"),
    ]
});
// _LATIN_CORP = re.compile(r"\b(co|corp|corporation|inc|ltd|limited|llc|plc|gmbh|ag|sa|s\.a|bv|nv|pte|sdn|bhd|jsc|kk|spa|srl|"
//     r"company|group|holdings?)\b\.?", re.IGNORECASE)
static LATIN_CORP: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\b(co|corp|corporation|inc|ltd|limited|llc|plc|gmbh|ag|sa|s\.a|bv|nv|pte|sdn|bhd|jsc|kk|spa|srl|company|group|holdings?)\b\.?",
    )
});
// _PUBLIC_BODY = re.compile(r"(공사|공단|청|부|위원회|협회|조합|중앙회|대학교|학교|병원|연구원|진흥원|재단|시청|도청|군청|구청|"
//     r"교육청|공항|항만공사|한국전력|수자원|도로공사|철도|은행|거래소)$")
static PUBLIC_BODY: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(공사|공단|청|부|위원회|협회|조합|중앙회|대학교|학교|병원|연구원|진흥원|재단|시청|도청|군청|구청|교육청|공항|항만공사|한국전력|수자원|도로공사|철도|은행|거래소)$",
    )
});
// _FOOTNOTE = re.compile(r"(\(\s*\*+\s*\d*\s*\)|\*+\d*\)?|주\s*\d+\)|\(\s*주\s*\d+\s*\)|※)")
static FOOTNOTE: LazyLock<Regex> =
    LazyLock::new(|| re(r"(\(\s*\*+\s*\d*\s*\)|\*+\d*\)?|주\s*\d+\)|\(\s*주\s*\d+\s*\)|※)"));
// _LEADING_DASH = re.compile("^[-–—•ㆍ·\\s]+")
static LEADING_DASH: LazyLock<Regex> = LazyLock::new(|| re("^[-\u{2013}\u{2014}\u{2022}ㆍ·\\s]+"));
// _TRAILING = re.compile(r"\s*(?:외\s*\d*\s*(?:개사|개\s*업체|곳|社)?|등(?:\s*\d+\s*개사)?)\s*$")
static TRAILING: LazyLock<Regex> =
    LazyLock::new(|| re(r"\s*(?:외\s*\d*\s*(?:개사|개\s*업체|곳|社)?|등(?:\s*\d+\s*개사)?)\s*$"));
// _CAPTION = re.compile(r"^(\(?\s*단위|\[.*\]$|\(\s*\d{4}|<.*>$|기준일|\(기준)")
static CAPTION: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(\(?\s*단위|\[.*\]$|\(\s*\d{4}|<.*>$|기준일|\(기준)"));
// re.fullmatch(r"[\d.,%()\-\s~년월일분기반기제]*", name)
static NUMBERISH: LazyLock<Regex> = LazyLock::new(|| re(r"^[\d.,%()\-\s~년월일분기반기제]*$"));
// _YEAR = re.compile(r"(20\d{2})\s*년|'(\d{2})\s*년|(?<!\d)(20\d{2})(?!\d)")  — the lookarounds by hand
static YEAR: LazyLock<Regex> = LazyLock::new(|| re(r"(20\d{2})\s*년|'(\d{2})\s*년|(20\d{2})"));
// re.fullmatch(r"-?\d+(\.\d+)?", stripped)
static PERCENT: LazyLock<Regex> = LazyLock::new(|| re(r"^-?\d+(\.\d+)?$"));

/// `re.sub(r"\s+", "", text)`.
pub fn squash(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// `normalized_name`: corporate marks and spaces removed.
pub fn normalized_name(name: &str) -> String {
    let mut text = name.to_owned();
    for mark in CORP_MARKS {
        text = text.replace(mark, "");
    }
    squash(&text)
}

/// Whether the text after a comma starts a corporate tail
/// (`,(?!\s*(?:co\b|corp|inc|ltd|limited|llc|plc|gmbh|ag\b|s\.a|pte|sdn|jsc))`, IGNORECASE —
/// the one rule with a lookahead, by hand).
fn corporate_tail(after: &str) -> bool {
    let rest = after.trim_start().to_lowercase();
    let bounded = |word: &str| {
        rest.strip_prefix(word).is_some_and(|tail| {
            !tail
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
        })
    };
    [
        "corp", "inc", "ltd", "limited", "llc", "plc", "gmbh", "s.a", "pte", "sdn", "jsc",
    ]
    .iter()
    .any(|word| rest.starts_with(word))
        || bounded("co")
        || bounded("ag")
}

/// `_SPLIT.split(cell)`:
/// `\s*(?:\n|、|·|ㆍ|;|/|\s및\s|,(?!…))\s*` — the separators by hand (the spaces they take are
/// cleaned off each part anyway).
fn split_parts(cell: &str) -> Vec<String> {
    let chars: Vec<(usize, char)> = cell.char_indices().collect();
    let mut parts = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < chars.len() {
        let (at, ch) = chars[i];
        let next_at = chars.get(i + 1).map_or(cell.len(), |(p, _)| *p);
        let mut cut: Option<usize> = None; // the byte offset after the separator
        if matches!(ch, '\n' | '、' | '·' | 'ㆍ' | ';' | '/') {
            cut = Some(next_at);
        } else if ch == ',' && !corporate_tail(&cell[next_at..]) {
            cut = Some(next_at);
        } else if ch.is_whitespace()
            && chars.get(i + 1).is_some_and(|(_, c)| *c == '및')
            && chars.get(i + 2).is_some_and(|(_, c)| c.is_whitespace())
        {
            cut = Some(chars.get(i + 3).map_or(cell.len(), |(p, _)| *p));
            i += 2;
        }
        if let Some(after) = cut {
            parts.push(cell[start..at].to_owned());
            start = after;
        }
        i += 1;
    }
    parts.push(cell[start..].to_owned());
    parts
}

/// `split_names`.
pub fn split_names(cell: &str) -> Vec<String> {
    let mut names = Vec::new();
    for part in split_parts(cell) {
        let part = FOOTNOTE.replace_all(&part, "");
        let part = clean(&part);
        let part = LEADING_DASH.replace(&part, "");
        let part = TRAILING.replace(&part, "");
        let part = part.trim_matches(|c: char| matches!(c, ' ' | '.' | ':'));
        if !part.is_empty() {
            names.push(part.to_owned());
        }
    }
    names
}

/// NFKC's mapping of the full-width ASCII forms (`Ａ사` → `A사`) — the part of the oracle's
/// `unicodedata.normalize("NFKC", name)` the anonymous patterns can see.
fn half_width(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
            '\u{3000}' => ' ',
            _ => c,
        })
        .collect()
}

/// `is_anonymous`.
pub fn is_anonymous(name: &str) -> bool {
    let text = clean(&half_width(name));
    ANONYMOUS.iter().any(|pattern| pattern.is_match(&text))
}

/// `not_a_counterparty`.
fn not_a_counterparty(name: &str, label: &str) -> bool {
    let key = squash(name).to_lowercase();
    if (!key.is_empty() && NOT_A_COUNTERPARTY.contains(&key.as_str()))
        || key == squash(label).to_lowercase()
    {
        return true;
    }
    if ["기타", "합계", "소계", "총계"]
        .iter()
        .any(|prefix| key.starts_with(prefix))
    {
        return true;
    }
    if CAPTION.is_match(name) {
        return true;
    }
    key.chars().count() < 2 || NUMBERISH.is_match(name)
}

/// `entity_evidence`: `CORP_MARK`, `REGISTRY`, `PUBLIC_BODY`, `LATIN`, or none.
pub fn entity_evidence(name: &str, registry: &HashSet<String>) -> Option<&'static str> {
    if CORP_MARKS.iter().any(|mark| name.contains(mark)) || LATIN_CORP.is_match(name) {
        return Some("CORP_MARK");
    }
    let key = normalized_name(name);
    if registry.contains(&key) {
        return Some("REGISTRY");
    }
    if PUBLIC_BODY.is_match(&key) {
        return Some("PUBLIC_BODY");
    }
    let letters = name.chars().filter(char::is_ascii_alphabetic).count();
    if letters >= 3 && letters >= squash(name).chars().count() / 2 {
        return Some("LATIN");
    }
    None
}

/// `column_role`: (role, head kind `ROLE` · `NEUTRAL` · `WEAK` · `NONE`).
fn column_role(label: &str) -> (Option<&'static str>, &'static str) {
    let key = squash(label);
    if SUPPLIER_HEADS.iter().any(|w| key.contains(w)) {
        return (Some("SUPPLIER"), "ROLE");
    }
    if CUSTOMER_HEADS.iter().any(|w| key.contains(w)) {
        return (Some("CUSTOMER"), "ROLE");
    }
    if NEUTRAL_HEADS.iter().any(|w| key.contains(w)) {
        return (None, "NEUTRAL");
    }
    if WEAK_HEADS.iter().any(|w| key.contains(w)) {
        return (None, "WEAK");
    }
    (None, "NONE")
}

/// `context_role`: a neutral or weak head's role from the heading, the paragraphs and the heads.
fn context_role(table: &GridTable, labels: &[String], explicit: bool) -> Option<&'static str> {
    let mut joined = vec![table.heading.clone()];
    joined.extend(table.context.iter().cloned());
    joined.extend(labels.iter().cloned());
    let text = squash(&joined.join(" "));
    if explicit
        && (!EXPLICIT_WORDS.iter().any(|w| text.contains(w))
            || GROUP_TABLE_WORDS.iter().any(|w| text.contains(w)))
    {
        return None;
    }
    let buy = BUY_WORDS.iter().any(|w| text.contains(w));
    let sell = SELL_WORDS.iter().any(|w| text.contains(w));
    match (buy, sell) {
        (true, false) => Some("SUPPLIER"),
        (false, true) => Some("CUSTOMER"),
        _ => None,
    }
}

/// `_column_of`: the column paired with `own` (a share or an amount).
fn column_of(table: &GridTable, labels: &[String], words: &[&str], own: usize) -> Option<usize> {
    let found: Vec<usize> = labels
        .iter()
        .enumerate()
        .filter(|(c, label)| {
            *c != own && {
                let key = squash(label);
                words.iter().any(|w| key.contains(w))
            }
        })
        .map(|(c, _)| c)
        .collect();
    if found.is_empty() {
        return None;
    }
    if table.head_rows >= 2
        && let Some(first) = table.grid.first()
    {
        let group = first[own].1;
        let mut best: Option<usize> = None;
        for &c in &found {
            if first[c].1 == group && best.is_none_or(|b| c.abs_diff(own) < b.abs_diff(own)) {
                best = Some(c);
            }
        }
        if best.is_some() {
            return best;
        }
    }
    found
        .iter()
        .copied()
        .find(|&c| c > own)
        .or_else(|| found.first().copied())
}

/// One name a counterparty column states (`Counterparty`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Counterparty {
    /// `CUSTOMER` | `SUPPLIER`.
    pub role: &'static str,
    /// As written (footnote marks removed).
    pub name: String,
    /// An anonymous name (`A사`).
    pub anonymous: bool,
    /// `CORP_MARK` · `REGISTRY` · `PUBLIC_BODY` · `LATIN` · `ANONYMOUS`.
    pub evidence: &'static str,
    /// The table's ordinal.
    pub table: usize,
    /// The row.
    pub row: usize,
    /// The column's head.
    pub column: String,
    /// The stated share, when its row states it alone.
    pub share_text: Option<String>,
    /// The share column's head.
    pub share_column: Option<String>,
    /// The amount cell of its row, when the cell names one counterparty.
    pub amount_text: Option<String>,
    /// The table's heading.
    pub heading: String,
    /// `HEAD` (a role word) or `CONTEXT` (the paragraphs decided).
    pub role_basis: &'static str,
    /// The cell's text.
    pub cell_text: String,
}

/// What [`extract`] read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Extraction {
    /// The counterparties, in table and row order.
    pub counterparties: Vec<Counterparty>,
    /// Columns not read, with why.
    pub skipped: Vec<String>,
    /// Names without entity evidence: (role, name).
    pub unrecognized: Vec<(&'static str, String)>,
    /// Tables read.
    pub tables: usize,
}

/// `extract`: every counterparty of the document's tables; `registry` = the normalized names of
/// every DART company.
pub fn extract(document: &str, registry: &HashSet<String>) -> Extraction {
    let mut out = Extraction::default();
    for table in read_tables(document) {
        out.tables += 1;
        let start = table.head_rows.max(1);
        if table.grid.len() <= start {
            continue;
        }
        let labels = head_labels(&table);
        let item_table = labels.iter().any(|label| {
            let key = squash(label);
            ITEM_HEADS.iter().any(|w| key.contains(w))
        });
        for (c, label) in labels.iter().enumerate() {
            let (mut role, kind) = column_role(label);
            let mut basis = "HEAD";
            if matches!(kind, "NEUTRAL" | "WEAK") {
                role = context_role(&table, &labels, kind == "WEAK");
                basis = "CONTEXT";
                if role.is_none() {
                    if kind == "NEUTRAL" {
                        out.skipped.push(format!(
                            "표 {} 열 '{label}': 거래처 머리인데 매출/매입을 정할 근거가 없다",
                            table.index
                        ));
                    }
                    continue;
                }
            }
            let Some(role) = role else {
                continue;
            };
            let share_col = column_of(&table, &labels, &SHARE_HEADS, c);
            let amount_col = column_of(&table, &labels, &AMOUNT_HEADS, c);
            for r in start..table.grid.len() {
                let (cell, origin) = table.grid[r]
                    .get(c)
                    .map_or(("", -1), |(t, o)| (t.as_str(), *o));
                if cell.is_empty() {
                    continue;
                }
                if r > start && table.grid[r - 1][c].1 == origin {
                    continue; // one ROWSPAN cell, read once
                }
                let names: Vec<String> = split_names(cell)
                    .into_iter()
                    .filter(|name| !not_a_counterparty(name, label))
                    .collect();
                let mut share: Option<String> = None;
                if let Some(sc) = share_col
                    && names.len() == 1
                    && !item_table
                {
                    let (share_cell, share_origin) = &table.grid[r][sc];
                    let shared = (start..table.grid.len())
                        .any(|o| o != r && table.grid[o][sc].1 == *share_origin);
                    if !shared && !share_cell.is_empty() {
                        share = Some(share_cell.clone());
                    }
                }
                for name in &names {
                    let anonymous = is_anonymous(name);
                    let evidence = if anonymous {
                        Some("ANONYMOUS")
                    } else {
                        entity_evidence(name, registry)
                    };
                    let Some(evidence) = evidence else {
                        out.unrecognized.push((role, name.clone()));
                        continue;
                    };
                    out.counterparties.push(Counterparty {
                        role,
                        name: name.clone(),
                        anonymous,
                        evidence,
                        table: table.index,
                        row: r,
                        column: label.clone(),
                        share_text: share.clone(),
                        share_column: share.as_ref().and(share_col).map(|sc| labels[sc].clone()),
                        amount_text: amount_col
                            .filter(|_| names.len() == 1)
                            .map(|ac| table.text(r, ac).to_owned()),
                        heading: table.heading.clone(),
                        role_basis: basis,
                        cell_text: cell.to_owned(),
                    });
                }
            }
        }
    }
    out
}

// ── The edges ────────────────────────────────────────────────────────────────────────────────

/// One DART company of the registry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CorpEntry {
    /// The 8-digit corp code.
    pub corp_code: String,
    /// Its name.
    pub corp_name: String,
    /// Its 6-digit stock code, when listed.
    pub stock_code: Option<String>,
}

/// The DART corp registry (`corpCode.xml`): names matched exactly, after [`normalized_name`].
#[derive(Clone, Debug, Default)]
pub struct CorpRegistry {
    /// By corp code.
    pub by_code: HashMap<String, CorpEntry>,
    /// By normalized name (two characters or more).
    pub by_name: HashMap<String, Vec<CorpEntry>>,
    /// Every normalized name.
    pub names: HashSet<String>,
}

impl CorpRegistry {
    /// The registry of `entries`.
    pub fn new(entries: impl IntoIterator<Item = CorpEntry>) -> CorpRegistry {
        let mut registry = CorpRegistry::default();
        for entry in entries {
            let key = normalized_name(&entry.corp_name);
            if key.chars().count() >= 2 {
                registry
                    .by_name
                    .entry(key.clone())
                    .or_default()
                    .push(entry.clone());
                registry.names.insert(key);
            }
            registry.by_code.insert(entry.corp_code.clone(), entry);
        }
        registry
    }

    /// `(status, company)`: `LISTED` · `UNLISTED` (one company of that name) · `AMBIGUOUS` ·
    /// `NOT_IN_REGISTRY`.
    pub fn lookup(&self, name: &str) -> (&'static str, Option<&CorpEntry>) {
        match self.by_name.get(&normalized_name(name)).map(Vec::as_slice) {
            None | Some([]) => ("NOT_IN_REGISTRY", None),
            Some([entry]) => (
                if entry.stock_code.is_some() {
                    "LISTED"
                } else {
                    "UNLISTED"
                },
                Some(entry),
            ),
            Some(_) => ("AMBIGUOUS", None),
        }
    }

    /// The registry the dart-business cache keeps (`corpcode_latest`: `corps` =
    /// `[[corp_code, corp_name, stock_code | null], …]`).
    ///
    /// # Errors
    ///
    /// A record without its rows.
    pub fn from_record(record: &Value) -> Result<CorpRegistry> {
        let Some(rows) = record["corps"].as_array().filter(|rows| !rows.is_empty()) else {
            return Err(invalid("corpcode_latest: no corps"));
        };
        Ok(CorpRegistry::new(rows.iter().filter_map(|row| {
            let code = row[0].as_str()?.trim();
            let name = row[1].as_str()?.trim();
            let digits =
                |text: &str, n: usize| text.len() == n && text.bytes().all(|b| b.is_ascii_digit());
            (digits(code, 8) && !name.is_empty()).then(|| CorpEntry {
                corp_code: code.to_owned(),
                corp_name: name.to_owned(),
                stock_code: row[2]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| digits(s, 6))
                    .map(str::to_owned),
            })
        })))
    }
}

/// The cover of a kept 사업보고서 (`bizdoc_` fields).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentMeta {
    /// `rcept_no`.
    pub receipt_no: String,
    /// The receipt's day (Date32, Seoul).
    pub receipt_day: i32,
    /// The form's name (`사업보고서`).
    pub form: String,
    /// `FY` · `H` · `Q`.
    pub fiscal_kind: String,
    /// The fiscal period's start (Date32), when stated.
    pub period_from: Option<i32>,
    /// The fiscal period's end (Date32).
    pub period_to: i32,
    /// The filer's corp code.
    pub corp_code: String,
    /// The filer's name as the cover states it.
    pub corp_name: String,
}

/// One edge before its revision is known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EdgeDraft {
    /// `<rcept_no>:<kind>:<period>:<dst>`.
    pub source_edge_id: String,
    /// `CUSTOMER` | `SUPPLIER`.
    pub relation_kind: &'static str,
    /// The column's head.
    pub source_relation_kind: String,
    /// `dart:<filer corp>`.
    pub src_node: String,
    /// The filer's symbol-master id.
    pub src_instrument_id: String,
    /// `dart:<corp>` · `name:<as written>` · `anonymous:<filer corp>/<as written>`.
    pub dst_node: String,
    /// The counterparty's symbol-master id, when listed and resolved.
    pub dst_instrument_id: Option<String>,
    /// `YYYY-MM-DD` (the fiscal end) or `YYYY`.
    pub period: String,
    /// The stated percentage, exact (raw, scale).
    pub weight: Option<(i64, u8)>,
    /// The receipt's day.
    pub available_date: i32,
    /// When the document was received.
    pub ingested_at_ns: i64,
    /// The canonical attrs JSON.
    pub attrs_json: String,
    /// The resolution status (`LISTED` …), for the counters.
    pub status: &'static str,
}

/// What [`normalize`] made of one document.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Normalized {
    /// The edges.
    pub edges: Vec<EdgeDraft>,
    /// Names without entity evidence: (role, name).
    pub unrecognized: Vec<(&'static str, String)>,
    /// Why parts were not read.
    pub skipped: Vec<String>,
    /// The filer named as its own counterparty.
    pub own: usize,
}

/// `_claim_period`: the year a column head names when it is not the report's, else the fiscal
/// end.
fn claim_period(meta: &DocumentMeta, column: &str) -> String {
    let mut years: BTreeSet<i32> = BTreeSet::new();
    for caps in YEAR.captures_iter(column) {
        // (?<!\d)(20\d{2})(?!\d): a bare year not inside a longer number.
        if let Some(bare) = caps.get(3) {
            let before = column[..bare.start()].chars().next_back();
            let after = column[bare.end()..].chars().next();
            if before.is_some_and(|c| c.is_ascii_digit())
                || after.is_some_and(|c| c.is_ascii_digit())
            {
                continue;
            }
        }
        let year = if let Some(full) = caps.get(1).or_else(|| caps.get(3)) {
            full.as_str().parse::<i32>().ok()
        } else {
            caps.get(2)
                .and_then(|short| format!("20{}", short.as_str()).parse::<i32>().ok())
        };
        years.extend(year);
    }
    let end = crate::time::date_of(meta.period_to);
    if years.len() == 1
        && let (Some(year), Some(end)) = (years.first().copied(), end)
        && year != chrono::Datelike::year(&end)
    {
        return format!("{year:04}");
    }
    crate::time::date_label(meta.period_to)
}

/// `exact_decimal` of a percentage cell (`9.6%` → (96, 1)); `None` when it is not one number.
fn percent(text: Option<&str>) -> Option<(i64, u8)> {
    let stripped = text?.replace(['%', ','], "");
    let stripped = stripped.trim();
    if !PERCENT.is_match(stripped) {
        return None;
    }
    let (negative, digits) = match stripped.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, stripped),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let fraction = fraction.trim_end_matches('0');
    let mut joined = format!("{whole}{fraction}");
    let mut scale = u8::try_from(fraction.len()).ok()?;
    if fraction.is_empty() {
        // Decimal.normalize() drops a whole number's trailing zeros into the exponent, and the
        // oracle's scale is max(0, -exponent) — the raw keeps them.
        joined = whole.to_owned();
        scale = 0;
    }
    if scale > 18 {
        return None;
    }
    let digits = joined.trim_start_matches('0');
    let raw: i64 = if digits.is_empty() {
        0
    } else {
        digits.parse().ok()?
    };
    Some((if negative { -raw } else { raw }, scale))
}

/// The instant the instruments are resolved at: the receipt day's end in Seoul, no later than the
/// document's receipt (`resolve_ns`).
pub fn resolve_ns(receipt_day: i32, ingested_at_ns: i64) -> i64 {
    // The next Seoul day's 00:00 = (day + 1) × 24 h − 9 h in UTC; one nanosecond before it.
    let end_ns = (i64::from(receipt_day) + 1) * 86_400_000_000_000 - 9 * 3_600_000_000_000;
    (end_ns - 1).min(ingested_at_ns)
}

/// The `edge_id` of a revision (`<source>:<sha256(source_edge_id)[:24]>:<revision>`).
pub fn edge_id(source_edge_id: &str, revision: u32) -> String {
    let digest = hex::encode(Sha256::digest(source_edge_id.as_bytes()));
    format!("{SOURCE_ID}:{}:{revision}", &digest[..24])
}

/// `normalize_document` on one kept document: `business` = its sections 2–4, `resolve(stock
/// code, at_ns)` = the symbol-master id then.
pub fn normalize(
    meta: &DocumentMeta,
    business: &str,
    registry: &CorpRegistry,
    resolve: &dyn Fn(&str, i64) -> Option<String>,
    ingested_at_ns: i64,
) -> Normalized {
    let mut out = Normalized::default();
    let at_ns = resolve_ns(meta.receipt_day, ingested_at_ns);
    let filer = registry.by_code.get(&meta.corp_code);
    let Some(filer_instrument) = filer
        .and_then(|entry| entry.stock_code.as_deref())
        .and_then(|code| resolve(code, at_ns))
    else {
        out.skipped.push(format!(
            "{}: 제출사 {} 를 종목으로 판정하지 못함 — 날짜만 있는 가용은 제출사 시장이 정한다",
            meta.receipt_no, meta.corp_code
        ));
        return out;
    };
    let extraction = extract(business, &registry.names);
    out.unrecognized = extraction.unrecognized;
    out.skipped.extend(
        extraction
            .skipped
            .iter()
            .map(|line| format!("{}: {line}", meta.receipt_no)),
    );
    let filer_key = normalized_name(&meta.corp_name);
    struct Group<'a> {
        cp: &'a Counterparty,
        status: &'static str,
        entry: Option<&'a CorpEntry>,
        locators: Vec<Value>,
        shares: Vec<Option<String>>,
    }
    let mut groups: BTreeMap<(&'static str, String, String), Group<'_>> = BTreeMap::new();
    for cp in &extraction.counterparties {
        if normalized_name(&cp.name) == filer_key {
            out.own += 1;
            continue;
        }
        let (status, entry, dst) = if cp.anonymous {
            (
                "ANONYMOUS",
                None,
                format!("anonymous:{}/{}", meta.corp_code, cp.name),
            )
        } else {
            let (status, entry) = registry.lookup(&cp.name);
            if entry.is_some_and(|e| e.corp_code == meta.corp_code) {
                out.own += 1;
                continue;
            }
            let dst = match entry {
                Some(e) => format!("dart:{}", e.corp_code),
                None => format!("name:{}", cp.name),
            };
            (status, entry, dst)
        };
        let period = claim_period(meta, &cp.column);
        let group = groups
            .entry((cp.role, period, dst))
            .or_insert_with(|| Group {
                cp,
                status,
                entry,
                locators: Vec::new(),
                shares: Vec::new(),
            });
        group.locators.push(json!({
            "table": cp.table,
            "row": cp.row,
            "column": cp.column,
            "heading": cp.heading,
            "role_basis": cp.role_basis,
            "share_text": cp.share_text,
            "share_column": cp.share_column,
            "amount_text": cp.amount_text,
            "quote": cp.cell_text.chars().take(QUOTE_LIMIT).collect::<String>(),
        }));
        group.shares.push(cp.share_text.clone());
    }
    for ((kind, period, dst), group) in groups {
        let mut status = group.status;
        let mut dst_instrument = None;
        let reason = match status {
            "LISTED" => {
                dst_instrument = group
                    .entry
                    .and_then(|e| e.stock_code.as_deref())
                    .and_then(|code| resolve(code, at_ns));
                if dst_instrument.is_none() {
                    status = "LISTED_UNRESOLVED";
                    group
                        .entry
                        .and_then(|e| e.stock_code.as_deref())
                        .map(|code| format!("종목코드 {code} 를 접수일에 판정하지 못함"))
                } else {
                    None
                }
            }
            "AMBIGUOUS" => Some("같은 정규화 이름의 법인이 둘 이상 — 고르지 않는다".to_owned()),
            "NOT_IN_REGISTRY" => Some(
                "DART 법인 사전에 정확히 같은 이름이 없다(비법인·해외·옛 이름·표기 차이)"
                    .to_owned(),
            ),
            "ANONYMOUS" => Some("공시가 이름을 밝히지 않았다".to_owned()),
            "UNLISTED" => Some("비상장 법인".to_owned()),
            _ => None,
        };
        let stated: BTreeSet<&String> = group.shares.iter().flatten().collect();
        let weight = if stated.len() == 1 && group.shares.iter().all(Option::is_some) {
            percent(stated.first().map(|s| s.as_str()))
        } else {
            None
        };
        let filing = json!({
            "market": "KR",
            "rcept_no": meta.receipt_no,
            "form": meta.form,
            "fiscal_kind": meta.fiscal_kind,
            "receipt_date": crate::time::date_label(meta.receipt_day),
            "period_from": meta.period_from.map(crate::time::date_label),
            "period_to": crate::time::date_label(meta.period_to),
        });
        let attrs = json!({
            "basis": "EXPLICIT_TABLE",
            "provenance": "DISCLOSURE",
            "disclosed_by": format!("dart:{}", meta.corp_code),
            "filing": filing,
            "counterparty_as_written": group.cp.name,
            "evidence": group.cp.evidence,
            "resolution": {
                "status": status,
                "corp_code": group.entry.map(|e| e.corp_code.clone()),
                "stock_code": group.entry.and_then(|e| e.stock_code.clone()),
                "reason": reason,
            },
            "weight_unit": weight.map(|_| "PERCENT"),
            "locators": group.locators,
            "parser_revision": PARSER_REVISION,
        });
        out.edges.push(EdgeDraft {
            source_edge_id: format!("{}:{kind}:{period}:{dst}", meta.receipt_no),
            relation_kind: kind,
            source_relation_kind: group.cp.column.clone(),
            src_node: format!("dart:{}", meta.corp_code),
            src_instrument_id: filer_instrument.clone(),
            dst_node: dst,
            dst_instrument_id: dst_instrument,
            period,
            weight,
            available_date: meta.receipt_day,
            ingested_at_ns,
            attrs_json: attrs.to_string(),
            status,
        });
    }
    out
}

/// One partition's write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EdgeWrite {
    /// The partition below `relations/`.
    pub partition: String,
    /// Edges offered.
    pub offered: usize,
    /// First revisions written.
    pub added: usize,
    /// Changed edges written as their next revision.
    pub revised: usize,
    /// Edges the partition already held unchanged.
    pub held: usize,
    /// The committed generation (0 on a dry run or with nothing written).
    pub generation: u64,
}

/// What makes an edge's revision differ from the last (`CONTENT_COLUMNS`).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Content {
    weight_raw: Option<i64>,
    weight_scale: Option<u8>,
    attrs_sha256: Vec<u8>,
    src_instrument_id: Option<String>,
    dst_instrument_id: Option<String>,
    source_relation_kind: Option<String>,
}

/// Commits `edges` onto their partitions of the canonical lake `root` (module doc); `dry_run`
/// counts only.
///
/// # Errors
///
/// A partition that cannot be read, an edge the contract refuses, or a commit the lake refused.
pub fn commit(root: &Path, edges: &[EdgeDraft], dry_run: bool) -> Result<Vec<EdgeWrite>> {
    let mut groups: BTreeMap<String, Vec<&EdgeDraft>> = BTreeMap::new();
    for edge in edges {
        let year = relation_period_year(&edge.period).map_err(|e| invalid(e.to_string()))?;
        let segment =
            relations_partition_segment(SOURCE_ID, year).map_err(|e| invalid(e.to_string()))?;
        groups.entry(segment).or_default().push(edge);
    }
    let mut out = Vec::new();
    for (segment, incoming) in groups {
        let committed = read_committed(root, RELATIONS_DATASET, &segment)?;
        let (prev, batches): (u64, Vec<RecordBatch>) = committed.unwrap_or((0, Vec::new()));
        // The latest committed revision of each logical edge: (revision, edge id, content).
        let mut latest: HashMap<(String, String), (u32, String, Content)> = HashMap::new();
        for batch in &batches {
            visit_relation_rows(batch, |row| {
                let key = (row.source_edge_id.to_owned(), row.relation_kind.to_owned());
                let content = Content {
                    weight_raw: row.weight_raw,
                    weight_scale: row.weight_scale,
                    attrs_sha256: row.attrs_sha256.to_vec(),
                    src_instrument_id: row.src_instrument_id.map(str::to_owned),
                    dst_instrument_id: row.dst_instrument_id.map(str::to_owned),
                    source_relation_kind: row.source_relation_kind.map(str::to_owned),
                };
                if latest.get(&key).is_none_or(|held| row.revision > held.0) {
                    latest.insert(key, (row.revision, row.edge_id.to_owned(), content));
                }
                Ok(())
            })
            .map_err(|e| invalid(format!("{segment}: {e}")))?;
        }
        let mut write = EdgeWrite {
            partition: segment.clone(),
            offered: incoming.len(),
            ..EdgeWrite::default()
        };
        // (edge, revision, edge id, supersedes, attrs digest)
        let mut rows: Vec<(&EdgeDraft, u32, String, Option<String>, [u8; 32])> = Vec::new();
        for edge in incoming {
            let digest: [u8; 32] = Sha256::digest(edge.attrs_json.as_bytes()).into();
            let content = Content {
                weight_raw: edge.weight.map(|w| w.0),
                weight_scale: edge.weight.map(|w| w.1),
                attrs_sha256: digest.to_vec(),
                src_instrument_id: Some(edge.src_instrument_id.clone()),
                dst_instrument_id: edge.dst_instrument_id.clone(),
                source_relation_kind: Some(edge.source_relation_kind.clone()),
            };
            let key = (edge.source_edge_id.clone(), edge.relation_kind.to_owned());
            match latest.get(&key) {
                Some((_, _, held)) if *held == content => write.held += 1,
                Some((revision, prior, _)) => {
                    write.revised += 1;
                    let next = revision + 1;
                    rows.push((
                        edge,
                        next,
                        edge_id(&edge.source_edge_id, next),
                        Some(prior.clone()),
                        digest,
                    ));
                }
                None => {
                    write.added += 1;
                    rows.push((edge, 0, edge_id(&edge.source_edge_id, 0), None, digest));
                }
            }
        }
        if rows.is_empty() || dry_run {
            out.push(write);
            continue;
        }
        let relation_rows: Vec<RelationRow<'_>> = rows
            .iter()
            .map(|(edge, revision, id, supersedes, digest)| RelationRow {
                edge_id: id,
                source_id: SOURCE_ID,
                source_edge_id: &edge.source_edge_id,
                relation_kind: edge.relation_kind,
                source_relation_kind: Some(edge.source_relation_kind.as_str()),
                src_node: &edge.src_node,
                src_instrument_id: Some(edge.src_instrument_id.as_str()),
                dst_node: &edge.dst_node,
                dst_instrument_id: edge.dst_instrument_id.as_deref(),
                period: &edge.period,
                weight_raw: edge.weight.map(|w| w.0),
                weight_scale: edge.weight.map(|w| w.1),
                occurred_at_ns: None,
                available_at_ns: None,
                available_date: Some(edge.available_date),
                availability_policy: "NEXT_SESSION",
                ingested_at_ns: edge.ingested_at_ns,
                revision: *revision,
                supersedes: supersedes.as_deref(),
                attrs_json: &edge.attrs_json,
                attrs_sha256: digest,
                quality: "HEALTHY",
            })
            .collect();
        let batch =
            relations_batch(&relation_rows).map_err(|e| invalid(format!("{segment}: {e}")))?;
        let mut next = batches;
        next.push(batch);
        validate_relations_batches(&next).map_err(|e| invalid(format!("{segment}: {e}")))?;
        validate_partition(RELATIONS_DATASET, &segment, &next)
            .map_err(|e| invalid(format!("{segment}: {e}")))?;
        let source_revisions = vec![
            format!("parser:{PARSER_REVISION}"),
            "source:opendart document.xml".to_owned(),
        ];
        let manifest = commit_partition(&CommitRequest {
            root,
            dataset: RELATIONS_DATASET,
            partition: &segment,
            batches: &next,
            schema_version: RELATIONS_V1,
            key_columns: &["edge_id"],
            expected_prev: prev,
            writer_id: WRITER_ID,
            source_revisions: &source_revisions,
            heartbeat_rows: None,
        })
        .map_err(|e| invalid(format!("{segment}: {e}")))?;
        write.generation = manifest.generation();
        out.push(write);
    }
    Ok(out)
}

/// The II. 사업의 내용 sections the relations rules read (title keys, numbering removed).
pub const BUSINESS_SECTIONS: [&str; 3] = ["주요제품및서비스", "원재료및생산설비", "매출및수주상황"];

/// A `TITLE`'s key: its words (tags removed, entities decoded, line breaks dropped) without spaces
/// or punctuation, its leading numbering (`II.`, `4.`) removed.
fn title_key(inner: &str) -> String {
    let mut text = String::new();
    let mut in_tag = false;
    for c in inner.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                text.push(' ');
            }
            '\r' | '\n' => {}
            _ if !in_tag => text.push(c),
            _ => {}
        }
    }
    let key = crate::dart_tables::key(&crate::dart_tables::unescape(&text));
    key.trim_start_matches(|c: char| {
        c.is_ascii_alphanumeric() || ('\u{2160}'..='\u{217F}').contains(&c)
    })
    .to_owned()
}

/// The span of the `SECTION-<n>` around the first `TITLE` in `document[from..to]` whose
/// [`title_key`] is `wanted`.
fn section_span(document: &str, wanted: &str, from: usize, to: usize) -> Option<(usize, usize)> {
    let mut pos = from;
    while let Some(at) = document[pos..to].find("<TITLE").map(|i| pos + i) {
        let gt = document[at..to].find('>').map(|i| at + i)?;
        let close = document[gt..to].find("</TITLE>").map(|i| gt + i)?;
        if title_key(&document[gt + 1..close]) == wanted {
            let start = document[..at].rfind("<SECTION-")?;
            let level: String = document[start + "<SECTION-".len()..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            let end_tag = format!("</SECTION-{level}>");
            let end = document[close..].find(&end_tag).map(|i| close + i)?;
            return Some((start, end + end_tag.len()));
        }
        pos = close;
    }
    None
}

/// The [`BUSINESS_SECTIONS`] of a periodic report's II. 사업의 내용, verbatim, joined by a line
/// break — what `stock-filings dart-business` keeps (`business`); `None` when the report has
/// none of them.
pub fn business_sections(document: &str) -> Option<String> {
    let (start, end) = section_span(document, "사업의내용", 0, document.len())?;
    let parts: Vec<&str> = BUSINESS_SECTIONS
        .iter()
        .filter_map(|wanted| section_span(document, wanted, start, end))
        .filter_map(|(s, e)| document.get(s..e))
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// A periodic report's cover (`document_meta`): the form's `ACODE`, the filer's corp code and
/// name, the fiscal period (`YYYYMMDD`), read from the document's first 200,000 bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cover {
    /// `ACODE` (`11011` 사업보고서).
    pub form_code: String,
    /// `AREGCIK`.
    pub corp_code: String,
    /// The company's name on the cover.
    pub corp_name: String,
    /// `PERIODFROM`.
    pub period_from: Option<String>,
    /// `PERIODTO`.
    pub period_to: String,
}

/// The cover of `document` (`_ACODE`, `_COMPANY`, `_PERIOD`); `None` when it is not a periodic
/// report's or names no filer or period end.
pub fn cover(document: &str) -> Option<Cover> {
    let mut end = document.len().min(200_000);
    while !document.is_char_boundary(end) {
        end -= 1;
    }
    let head = &document[..end];
    // _ACODE = re.compile(r'<DOCUMENT-NAME\s+ACODE="(\d+)"')
    static ACODE: LazyLock<Regex> = LazyLock::new(|| re(r#"<DOCUMENT-NAME\s+ACODE="(\d+)""#));
    // _COMPANY = re.compile(r'<COMPANY-NAME\s+AREGCIK="(\d{8})"\s*>([^<]*)<')
    static COMPANY: LazyLock<Regex> =
        LazyLock::new(|| re(r#"<COMPANY-NAME\s+AREGCIK="(\d{8})"\s*>([^<]*)<"#));
    // _PERIOD = re.compile(r'AUNIT="PERIOD(FROM|TO)"\s+AUNITVALUE="(\d{8})"')
    static PERIOD: LazyLock<Regex> =
        LazyLock::new(|| re(r#"AUNIT="PERIOD(FROM|TO)"\s+AUNITVALUE="(\d{8})""#));
    let form_code = ACODE.captures(head)?.get(1)?.as_str().to_owned();
    form_of(&form_code)?;
    let company = COMPANY.captures(head)?;
    let mut periods: HashMap<String, String> = HashMap::new();
    for caps in PERIOD.captures_iter(head) {
        periods.insert(caps[1].to_owned(), caps[2].to_owned());
    }
    Some(Cover {
        form_code,
        corp_code: company.get(1)?.as_str().to_owned(),
        corp_name: clean(company.get(2)?.as_str()),
        period_from: periods.get("FROM").cloned(),
        period_to: periods.get("TO").cloned()?,
    })
}

/// The periodic forms a cover's `ACODE` names (`FORMS`): (name, fiscal kind).
pub fn form_of(code: &str) -> Option<(&'static str, &'static str)> {
    match code {
        "11011" => Some(("사업보고서", "FY")),
        "11012" => Some(("반기보고서", "H")),
        "11013" | "11014" => Some(("분기보고서", "Q")),
        _ => None,
    }
}

/// `YYYYMMDD` → Date32.
fn compact_day(text: &str) -> Option<i32> {
    let digits = text.trim();
    if digits.len() != 8 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    crate::time::parse_date(&format!(
        "{}-{}-{}",
        &digits[..4],
        &digits[4..6],
        &digits[6..8]
    ))
    .ok()
}

/// The cover of a kept `bizdoc_` record (`rcept_no`, `rcept_dt`, `form_code`, `corp_code`,
/// `corp_name`, `period_from`, `period_to`); `None` when it is not a periodic report's.
pub fn meta_of(record: &Value) -> Option<DocumentMeta> {
    let text = |name: &str| {
        record[name]
            .as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
    };
    let (form, fiscal_kind) = form_of(text("form_code")?)?;
    Some(DocumentMeta {
        receipt_no: text("rcept_no")?.to_owned(),
        receipt_day: text("rcept_dt")
            .and_then(compact_day)
            .or_else(|| text("rcept_no").and_then(|r| compact_day(r.get(..8)?)))?,
        form: form.to_owned(),
        fiscal_kind: fiscal_kind.to_owned(),
        period_from: text("period_from").and_then(compact_day),
        period_to: text("period_to").and_then(compact_day)?,
        corp_code: text("corp_code")?.to_owned(),
        corp_name: text("corp_name")?.to_owned(),
    })
}

/// Every cache entry of `source` / `kind` of the analysis lake `lake`.
pub(crate) fn cached(
    lake: &Path,
    source: &str,
    kind: &str,
) -> Result<Vec<crate::provider_cache::CacheRow>> {
    let mut out = Vec::new();
    for bucket in 0..crate::provider_cache::buckets_of(kind) {
        let partition = format!("source={source}/kind={kind}/bucket={bucket:04}");
        let (_, rows) = crate::docstore::read::<crate::provider_cache::CacheRow>(
            lake,
            &crate::provider_cache::CACHE_SPEC,
            &partition,
        )?;
        out.extend(rows);
    }
    Ok(out)
}

/// The cache key of what dart-business kept of a company's latest 사업보고서 ([`Kept`]).
pub fn kept_key(corp_code: &str) -> String {
    format!("bizcorp_{corp_code}")
}

/// What stock-filings dart-business kept of a company's latest 사업보고서, written with the
/// document (`bizcorp_<corp_code>`, a few hundred bytes): which pieces it had — what a reader
/// says of a company without segment or relation rows, one small cache read instead of the
/// documents' hundreds of megabytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    /// DART's receipt number (the document's cache key is `bizdoc_<rcept_no>`).
    pub rcept_no: String,
    /// The receipt day (`YYYYMMDD`).
    pub rcept_dt: String,
    /// The filing's name as listed.
    pub report_nm: String,
    /// II. 사업의 내용 sections 2–4 were found ([`business_sections`]).
    pub business: bool,
    /// The tagged segment table groups found (`crate::segments_kr::segment_tables`).
    pub segment_tables: usize,
}

impl Kept {
    /// The cache record.
    pub fn record(&self) -> Value {
        json!({"rcept_no": self.rcept_no, "rcept_dt": self.rcept_dt, "report_nm": self.report_nm,
            "business": self.business, "segment_tables": self.segment_tables})
    }

    /// A cache record read back; `None` when a field is missing.
    pub fn parse(record: &Value) -> Option<Kept> {
        Some(Kept {
            rcept_no: record["rcept_no"].as_str()?.to_owned(),
            rcept_dt: record["rcept_dt"].as_str()?.to_owned(),
            report_nm: record["report_nm"].as_str()?.to_owned(),
            business: record["business"].as_bool()?,
            segment_tables: usize::try_from(record["segment_tables"].as_u64()?).ok()?,
        })
    }
}

/// What dart-business kept of `corp_code`'s latest 사업보고서 in the analysis lake `lake`, or
/// `None` when it has not reached the company (one cache bucket read).
///
/// # Errors
///
/// A partition that cannot be read, or a record that does not parse.
pub fn kept(lake: &Path, corp_code: &str) -> Result<Option<Kept>> {
    let key = kept_key(corp_code);
    let Some(row) =
        crate::provider_cache::get(lake, "dart", std::slice::from_ref(&key))?.remove(&key)
    else {
        return Ok(None);
    };
    let record: Value =
        serde_json::from_str(&row.record).map_err(|e| invalid(format!("{key}: {e}")))?;
    Kept::parse(&record)
        .map(Some)
        .ok_or_else(|| invalid(format!("{key}: not a kept-report record")))
}

/// The DART corp registry the dart-business cache keeps (`corpcode_latest`), or why none.
///
/// # Errors
///
/// A partition that cannot be read, or no registry kept.
pub fn registry(lake: &Path) -> Result<CorpRegistry> {
    let Some(entry) = cached(lake, "dart", "corpcode")?
        .into_iter()
        .find(|row| row.cache_key == "corpcode_latest")
    else {
        return Err(invalid(
            "relations_kr: no corpcode_latest — stock-filings dart-business keeps it",
        ));
    };
    let record: Value = serde_json::from_str(&entry.record)
        .map_err(|e| invalid(format!("corpcode_latest: {e}")))?;
    CorpRegistry::from_record(&record)
}

/// What [`produce`] did.
#[derive(Clone, Debug, Default)]
pub struct RelationsRun {
    /// Documents in the cache.
    pub documents: usize,
    /// Documents not read, by why.
    pub unreadable: BTreeMap<String, usize>,
    /// Documents whose filer the symbol master does not resolve.
    pub filers_unresolved: usize,
    /// Counterparty names without entity evidence.
    pub unrecognized: usize,
    /// Columns skipped (a neutral head without a side).
    pub skipped_columns: usize,
    /// The filer named as its own counterparty.
    pub own: usize,
    /// Edges made, by resolution status.
    pub statuses: BTreeMap<String, usize>,
    /// The partitions' writes.
    pub writes: Vec<EdgeWrite>,
}

/// The KR run (module doc): every kept 사업보고서 of the analysis lake `analysis`, its edges
/// committed onto the canonical lake `canonical` when `commit_rows`.
///
/// # Errors
///
/// No registry, an unreadable partition or symbol master, or a commit the lake refused.
pub fn produce(analysis: &Path, canonical: &Path, commit_rows: bool) -> Result<RelationsRun> {
    use stock_domain::market::MarketId;
    use stock_symbol::{ResolveQuery, Resolver};

    let registry = registry(analysis)?;
    let master = stock_symbol::arrow_io::load_committed(canonical, MarketId::Kr)
        .map_err(|e| invalid(format!("KR symbol master: {e}")))?;
    let resolve = |code: &str, at_ns: i64| {
        master
            .resolve(&ResolveQuery::any_venue("kis", code, at_ns))
            .instrument()
            .map(|id| id.as_str().to_owned())
    };
    let mut run = RelationsRun::default();
    let mut edges = Vec::new();
    for entry in crate::provider_cache::entries(analysis, "dart", "bizdoc") {
        let entry = entry?;
        run.documents += 1;
        let Ok(record) = serde_json::from_str::<Value>(&entry.record) else {
            *run.unreadable.entry("JSON".to_owned()).or_default() += 1;
            continue;
        };
        let Some(meta) = meta_of(&record) else {
            *run.unreadable.entry("COVER".to_owned()).or_default() += 1;
            continue;
        };
        let Some(business) = record["business"].as_str().filter(|b| !b.trim().is_empty()) else {
            *run.unreadable
                .entry("NO_BUSINESS_SECTIONS".to_owned())
                .or_default() += 1;
            continue;
        };
        let normalized = normalize(&meta, business, &registry, &resolve, entry.written_at_ns);
        if normalized.edges.is_empty() && normalized.skipped.iter().any(|s| s.contains("제출사"))
        {
            run.filers_unresolved += 1;
        }
        run.unrecognized += normalized.unrecognized.len();
        run.skipped_columns += normalized
            .skipped
            .iter()
            .filter(|s| s.contains("거래처 머리"))
            .count();
        run.own += normalized.own;
        for edge in &normalized.edges {
            *run.statuses.entry(edge.status.to_owned()).or_default() += 1;
        }
        edges.extend(normalized.edges);
    }
    run.writes = commit(canonical, &edges, !commit_rows)?;
    Ok(run)
}

#[cfg(test)]
mod tests;
