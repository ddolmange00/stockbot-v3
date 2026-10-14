//! The contract types of the company report (`plan/impl/COMPANY-REPORT.md` §2, §3-1, §5): the
//! bundle the code builds (`company_report_bundle.v1`), the sentences the LLM returns, and the
//! stored document (`company_report.v1`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The bundle's schema.
pub const BUNDLE_SCHEMA: &str = "company_report_bundle.v1";
/// The stored document's schema.
pub const REPORT_SCHEMA: &str = "company_report.v1";
/// The checker's rules (`checker.rs`, `numbers.rs`). Bumped with any rule change.
pub const CHECKER_REVISION: &str = "report-checker.2026-10-14.1";

/// The report's sections, in their fixed order: `(id, title)`.
pub const SECTIONS: [(&str, &str); 10] = [
    ("cover", "투자 요약"),
    ("earnings", "실적"),
    ("statements", "재무제표 요약"),
    ("business", "사업"),
    ("valuation", "밸류에이션"),
    ("shareholder", "주주환원·지배구조"),
    ("dilution", "희석·오버행"),
    ("market", "수급·시장"),
    ("calendar", "이벤트 달력"),
    ("risks", "리스크"),
];

/// The title of a section id, `None` for an id outside [`SECTIONS`].
pub fn section_title(id: &str) -> Option<&'static str> {
    SECTIONS
        .iter()
        .find(|(section, _)| *section == id)
        .map(|(_, title)| *title)
}

/// A source's grade (ValueUp's evidence policy, mapped to this bot's sources).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Grade {
    /// Primary official: DART·SEC filings, exchange·KIS·KSD·FINRA data, and what the code
    /// computes from filed statements.
    A,
    /// Reliable secondary: consensus, allow-listed press, Finnhub·Alpha Vantage.
    B,
    /// Interested party: dispute parties, advocacy, short-seller research, press quoting them.
    C,
    /// Our own assumption (the valuation assumption table, dated, `[U]`).
    D,
}

/// What a numeric evidence value is measured in (`unit` of the bundle).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    /// Won (amounts and per-share prices).
    #[serde(rename = "KRW")]
    Krw,
    /// Dollars (amounts and per-share prices).
    #[serde(rename = "USD")]
    Usd,
    /// A percentage, the value in percent (12.3 = 12.3 %).
    Pct,
    /// Percentage points.
    Pp,
    /// Basis points.
    Bp,
    /// A multiple (PER 8.5 = 8.5).
    Multiple,
    /// A number of shares.
    Shares,
    /// A count (filings, peers, rank).
    Count,
    /// A number of days (working-capital days).
    Days,
    /// The value is text (a filing title, a setup name).
    Text,
    /// The value is a date (`YYYY-MM-DD`).
    Date,
}

/// An evidence value: a number in its [`Unit`], or text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum EvidenceValue {
    /// A finite number.
    Number(f64),
    /// Text (units `text` and `date`).
    Text(String),
}

/// One citable item of the bundle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Evidence {
    /// The id sentences and table cells cite (`FIN-2025A-REV`).
    pub id: String,
    /// The bundle input it belongs to (`financials_annual`).
    pub input: String,
    /// What it is, in Korean.
    pub label: String,
    /// The value.
    pub value: EvidenceValue,
    /// Its unit.
    pub unit: Unit,
    /// Decimal places the code states it with (`display`).
    #[serde(default)]
    pub decimals: Option<u32>,
    /// The value as the report shows it (`1조 2,000억원`, `12.3%`).
    pub display: String,
    /// The source's grade.
    pub grade: Grade,
    /// The source (`DART 사업보고서 rcept 20260315000123`).
    pub source: String,
    /// The source's address, when public.
    #[serde(default)]
    pub source_url: Option<String>,
    /// When the value became available (RFC 3339, UTC), at or before the bundle's `as_of`.
    pub available_at: String,
    /// A filing finding's category code (`stockbot.analysis.filing_intelligence`:
    /// `going_concern` …), on a finding's evidence only: a screen puts it in words through the
    /// desk glossary's `filingFindingCategory`, the one table of those words (lead 6e
    /// 2026-10-14) — the label says `공시 사실` alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finding_category: Option<String>,
}

impl Evidence {
    /// The numeric value, `None` for text and dates.
    pub fn number(&self) -> Option<f64> {
        match (&self.value, self.unit) {
            (_, Unit::Text | Unit::Date) => None,
            (EvidenceValue::Number(value), _) if value.is_finite() => Some(*value),
            _ => None,
        }
    }
}

/// A bundle input's state: present, or missing with its cause.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputState {
    /// The input id (`consensus`).
    pub id: String,
    /// `OK` | `MISSING`.
    pub status: String,
    /// Why it is missing.
    #[serde(default)]
    pub cause: Option<Cause>,
}

/// A cause code and its detail in the desk's words.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cause {
    /// The code (`PEER_FINANCIALS_MISSING`).
    pub code: String,
    /// The detail.
    pub detail: String,
}

/// A code-built table of the report.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Table {
    /// The table id (`earnings_annual`).
    pub id: String,
    /// The section it belongs to.
    pub section: String,
    /// Its title.
    pub title: String,
    /// The bundle inputs it reads.
    pub inputs: Vec<String>,
    /// Its columns.
    pub columns: Vec<Column>,
    /// Its rows.
    pub rows: Vec<Row>,
    /// A code-written note (the assumptions, the basis).
    #[serde(default)]
    pub note: Option<String>,
    /// Why the builder could not make the table at all — its first missing input's cause
    /// (`layout::shape`); every cell is then blank.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blank: Option<Cause>,
}

/// A table column.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Column {
    /// The column id (`2025A`).
    pub id: String,
    /// Its label.
    pub label: String,
}

/// A table row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Row {
    /// The row id (`revenue`).
    pub id: String,
    /// Its label.
    pub label: String,
    /// One cell per column.
    pub cells: Vec<Cell>,
}

/// A table cell: the evidence it shows, or why it is blank.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Cell {
    /// The evidence shown.
    Evidence {
        /// The evidence id.
        evidence_id: String,
    },
    /// Blank, with its cause.
    Blank {
        /// The cause.
        blank: Cause,
    },
}

/// A context item: a local-LLM digest or memo, readable, never citable (grade L).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Context {
    /// Its id (`CTX-…`).
    pub id: String,
    /// The evidence it digests.
    pub of: String,
    /// `DISCLOSURE_DIGEST` | `RISK_DIGEST` | `NEWS_MEMO`.
    pub kind: String,
    /// Always `L`.
    pub grade: String,
    /// The text.
    pub text: String,
}

/// The risks section's disclosure digests (G11): how many of its filings carry the local model's
/// digest, and — while some wait — why, when the producer says (`DIGEST_PAUSED{since, why}`: an
/// operator paused it; `DIGEST_PRODUCER_IDLE{last_run_at}`: it has not run; `DIGEST_LLM_UNAVAILABLE`:
/// it ran without its model). No cause = the producer runs and the rest wait their turn or sit below
/// its importance floor (each row says which).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisclosureDigest {
    /// The filings the section shows.
    pub total: u32,
    /// Those with a digest.
    pub digested: u32,
    /// Those without one.
    pub pending: u32,
    /// Why some wait, when the producer says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<Cause>,
}

/// The public-data bundle (`company_report_bundle.v1`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bundle {
    /// [`BUNDLE_SCHEMA`].
    pub schema: String,
    /// The builder's rule revision.
    pub builder_revision: String,
    /// `KR` | `US`.
    pub market: String,
    /// The ticker.
    pub symbol: String,
    /// The company name.
    pub name: String,
    /// The one instant every item is as of (RFC 3339, UTC).
    pub as_of: String,
    /// The content address of the inputs, evidence, tables and `as_of`.
    pub bundle_id: String,
    /// Every input's state.
    pub inputs: Vec<InputState>,
    /// Every citable item.
    pub evidence: Vec<Evidence>,
    /// The code-built tables.
    pub tables: Vec<Table>,
    /// Readable, never citable context.
    #[serde(default)]
    pub context: Vec<Context>,
    /// The risks section's digest state (G11) — the producer's, not the company's: outside the
    /// content id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disclosure_digest: Option<DisclosureDigest>,
}

impl Bundle {
    /// The evidence by id.
    pub fn registry(&self) -> BTreeMap<&str, &Evidence> {
        self.evidence.iter().map(|e| (e.id.as_str(), e)).collect()
    }
}

/// A sentence's role in its section.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Role {
    /// A short/mid/long-term view (`cover`, `kind = OPINION`, with a horizon).
    View,
    /// One of the three key points (`cover`).
    Point,
    /// Body text.
    Body,
}

/// A view's horizon.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Horizon {
    /// Short term.
    Short,
    /// Mid term.
    Mid,
    /// Long term.
    Long,
}

/// A view's stance: the LLM's opinion, never the bot's (`layout` module doc, "The opinion").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Stance {
    /// 매수 관점.
    Positive,
    /// 관망.
    Neutral,
    /// 비중 축소 관점.
    Negative,
}

impl Stance {
    /// The words a view of this stance opens with.
    pub const fn phrase(self) -> &'static str {
        match self {
            Stance::Positive => "매수 관점",
            Stance::Neutral => "관망",
            Stance::Negative => "비중 축소 관점",
        }
    }
}

/// What a sentence states.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Kind {
    /// A fact from the bundle.
    Fact,
    /// One of our assumptions (grade D).
    Assumption,
    /// An interpretation or opinion.
    Opinion,
    /// '확인 불가 — needs': no number, no evidence required.
    Unavailable,
}

/// A sentence as the LLM returns it (the one output schema of writing and rewriting).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftSentence {
    /// The section id.
    pub section: String,
    /// Its place in the section, from 0.
    pub index: u32,
    /// Its role.
    pub role: Role,
    /// A view's horizon.
    #[serde(default)]
    pub horizon: Option<Horizon>,
    /// A view's stance.
    #[serde(default)]
    pub stance: Option<Stance>,
    /// What it states.
    pub kind: Kind,
    /// The text.
    pub text: String,
    /// The evidence it cites.
    #[serde(default)]
    pub evidence_ids: Vec<String>,
    /// What would be needed (`UNAVAILABLE`).
    #[serde(default)]
    pub needs: Option<String>,
}

/// The LLM's answer (writing and rewriting alike).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    /// The sentences.
    pub sentences: Vec<DraftSentence>,
}

/// A sentence's check code (`plan/impl/COMPANY-REPORT.md` §3-2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CheckCode {
    /// Every rule holds.
    Pass,
    /// No evidence cited (not `UNAVAILABLE`).
    EvidenceMissing,
    /// A cited id the bundle does not register.
    EvidenceUnregistered,
    /// A number without a unit or counter.
    NumberUnitless,
    /// A number whose unit family no cited evidence has.
    NumberUnsourced,
    /// A number outside the rounding tolerance of every cited value of its family.
    NumberMismatch,
    /// Only grade-C evidence cited, without the attribution form.
    Attribution,
    /// A number in an `UNAVAILABLE` sentence.
    UnavailableWithNumber,
}

impl CheckCode {
    /// The contract code.
    pub const fn code(self) -> &'static str {
        match self {
            CheckCode::Pass => "PASS",
            CheckCode::EvidenceMissing => "EVIDENCE_MISSING",
            CheckCode::EvidenceUnregistered => "EVIDENCE_UNREGISTERED",
            CheckCode::NumberUnitless => "NUMBER_UNITLESS",
            CheckCode::NumberUnsourced => "NUMBER_UNSOURCED",
            CheckCode::NumberMismatch => "NUMBER_MISMATCH",
            CheckCode::Attribution => "ATTRIBUTION",
            CheckCode::UnavailableWithNumber => "UNAVAILABLE_WITH_NUMBER",
        }
    }
}

/// A sentence's check result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    /// The first failing rule, or `PASS`.
    pub code: CheckCode,
    /// Every failure, in the desk's words.
    pub details: Vec<String>,
}

/// A stored sentence: the draft, its check, and whether it was rewritten.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sentence {
    /// Its place in the section.
    pub index: u32,
    /// Its role.
    pub role: Role,
    /// A view's horizon.
    pub horizon: Option<Horizon>,
    /// A view's stance (absent from a document stored before the layout, 2026-10-14).
    #[serde(default)]
    pub stance: Option<Stance>,
    /// What it states.
    pub kind: Kind,
    /// The text.
    pub text: String,
    /// The evidence it cites.
    pub evidence_ids: Vec<String>,
    /// What would be needed (`UNAVAILABLE`).
    pub needs: Option<String>,
    /// Its check.
    pub check: Check,
    /// Rewritten once after a failed check.
    pub rewritten: bool,
}

/// A stored section.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Section {
    /// The section id.
    pub id: String,
    /// Its title.
    pub title: String,
    /// The bundle inputs its tables read, with their state.
    pub inputs: Vec<InputState>,
    /// Its tables' ids.
    pub tables: Vec<String>,
    /// Its sentences, in order.
    pub sentences: Vec<Sentence>,
}

/// The report's check summary.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckSummary {
    /// `PASS` | `PARTIAL`.
    pub status: String,
    /// Sentences.
    pub sentences: u32,
    /// Passed.
    pub passed: u32,
    /// Failed (after the rewrite).
    pub failed: u32,
    /// Rewritten.
    pub rewritten: u32,
    /// Sentences per code.
    pub codes: BTreeMap<String, u32>,
}

/// One engine call's usage and cost.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CallUsage {
    /// `WRITE` | `REWRITE`.
    pub purpose: String,
    /// The model.
    pub model: String,
    /// Uncached input tokens.
    pub input_tokens: u64,
    /// Output tokens (thinking included).
    pub output_tokens: u64,
    /// Input tokens written to the cache.
    pub cache_creation_input_tokens: u64,
    /// Input tokens read from the cache.
    pub cache_read_input_tokens: u64,
    /// The call's cost by the price table, USD (each attempt at its own model's row).
    pub cost_usd: f64,
    /// The model asked for, when a server-side fallback served the call instead (`model` is then
    /// the one that served).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_from: Option<String>,
    /// Why `cost_usd` is not the table's own figure: `UNPRICED_MODEL <model> …` — the table lacked a
    /// model that ran, charged at the table's dearest row (an upper bound, never 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_note: Option<String>,
}

/// The report's usage.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    /// Every call.
    pub calls: Vec<CallUsage>,
    /// Their cost, USD.
    pub cost_usd: f64,
    /// The price table's revision.
    pub price_revision: String,
}

/// The stored report (`company_report.v1`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// [`REPORT_SCHEMA`].
    pub schema: String,
    /// Content address of the document without this field.
    pub report_id: String,
    /// `KR` | `US`.
    pub market: String,
    /// The ticker.
    pub symbol: String,
    /// The company name.
    pub name: String,
    /// The bundle's `as_of`.
    pub as_of: String,
    /// The bundle's id.
    pub bundle_id: String,
    /// The model that wrote it.
    pub model: String,
    /// The prompt's revision.
    pub prompt_revision: String,
    /// [`CHECKER_REVISION`].
    pub checker_revision: String,
    /// When it was stored (RFC 3339, UTC).
    pub created_at: String,
    /// The sections, in [`SECTIONS`] order.
    pub sections: Vec<Section>,
    /// The check summary.
    pub check: CheckSummary,
    /// The usage.
    pub usage: Usage,
    /// The bundle, verbatim.
    pub bundle: Value,
}
