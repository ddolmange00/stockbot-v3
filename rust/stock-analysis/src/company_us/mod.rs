//! `stock-analysis company-us` — the US company analysis document (`company_analysis.v1`) assembled
//! from lake datasets (lead 6e 2026-10-15: C order, B end state; the contract map
//! `docs/research/2026-10-15-company-analysis-v1-contract-map.md`). It replaced the Python
//! producer (`stockbot/markets/us/analysis/produce_us_company_analysis.py`, deleted with T4.1-B
//! step 6), which called the providers on every analysis; the data jobs
//! `scripts/ops/data_jobs/company_analysis.py` (the batch) and `analysis_requests.py` (a desk
//! request) run it after their SEC pre-fetch and close the analysis jobs from its `--json` receipt.
//!
//! * One document = the Python contract (`stockbot/shared/contracts/company_analysis.py`
//!   `CompanyAnalysis.to_dict()`): the same keys in the same order, the same evidence sections in
//!   the same order (`identity, business, fundamentals, disclosures, price_bars, news, ownership,
//!   short, consensus, investor_flow, short_flow, derived_metrics, governance, credit_balance,
//!   institutional_ownership, earnings_event, us_research`), every payload revision pinned by its
//!   section, `missing_capabilities` by the Python builder's rule (`build_company_analysis.py`
//!   :369-410) and `analysis_id` = `analysis_` + sha256 of the compact `sort_keys` content
//!   (`content_analysis_id`). Values are [`PyValue`]s so an `int` stays an `int` and a `float` prints
//!   as Python prints it ([`crate::py_compat`]).
//! * Every source is read from the lake as of the cutoff (`available_at ≤ cutoff`): the document
//!   can be assembled again for a past cutoff, which the Python producer could not do (it attached
//!   the providers' current answers).
//! * A section this assembler cannot fill yet is UNSUPPORTED with the reason
//!   [`NOT_ASSEMBLED`] and named in [`Assembled::not_assembled`]; [`write`] refuses such a document
//!   unless asked for a partial one (no half-empty document replaces a stored one — the analysis
//!   job fails with the names instead). Every section is assembled since T4.1-B.
//! * The store is [`crate::deep::put`] — the same call the Python store reaches.

pub mod business;
pub mod capital_quality;
pub mod companyfacts;
pub mod consensus;
pub mod disclosures;
pub mod earnings;
pub mod equity_supply;
pub mod fundamentals;
pub mod governance;
pub mod identity;
pub mod news;
pub mod ownership;
pub mod price;
pub mod receipt;
pub mod research;
pub mod sec_list;
pub mod sector_official;
pub mod segment_facts;
pub mod short;

use std::path::Path;

use sha2::{Digest, Sha256};

use crate::error::{Result, invalid};
use crate::py_compat::{Dumps, Layout, PyDict, PyValue, isoformat_utc};

/// The document contract.
pub const SCHEMA: &str = "company_analysis.v1";
/// The evidence contract.
pub const EVIDENCE_SCHEMA: &str = "instrument_evidence.v1";
/// This assembler's revision; the document's `revision` = `company_analysis:<this>`.
pub const GENERATOR_REVISION: &str = "stock_analysis.company_us.v1";
/// The writer recorded on the stored rows (`producer:<this>`).
pub const WRITER: &str = "stock_analysis_company_us";
/// The market.
pub const MARKET: &str = "US";
/// The reason of a section this assembler does not fill yet.
pub const NOT_ASSEMBLED: &str =
    "Rust 조립기가 아직 이 구획을 채우지 않음 — 원천 수집·이식 진행 중(계약 대응표 §3)";

/// The reason of a part filled only in part while its source is still being collected:
/// [`NOT_ASSEMBLED`], then what is missing (a section's or component's `blank_reason`, a governance
/// axis's) — [`finish`] names it in [`Assembled::not_assembled`] as an unfilled one.
pub fn pending(detail: &str) -> String {
    format!("{NOT_ASSEMBLED} · {detail}")
}

/// A `blank_reason` of a part not (fully) assembled ([`NOT_ASSEMBLED`], [`pending`]).
pub fn is_pending(reason: &str) -> bool {
    reason.starts_with(NOT_ASSEMBLED)
}

/// The evidence sections, in the document's order.
pub const SECTIONS: [&str; 17] = [
    "identity",
    "business",
    "fundamentals",
    "disclosures",
    "price_bars",
    "news",
    "ownership",
    "short",
    "consensus",
    "investor_flow",
    "short_flow",
    "derived_metrics",
    "governance",
    "credit_balance",
    "institutional_ownership",
    "earnings_event",
    "us_research",
];

/// The lakes the assembler reads.
#[derive(Clone, Copy, Debug)]
pub struct Lakes<'a> {
    /// `<data>/lake/canonical` (bars, the symbol master).
    pub canonical: &'a Path,
    /// `<data>/lake/analysis` (the analysis datasets; the document store).
    pub analysis: &'a Path,
    /// `<data>/lake/features` (FINRA short interest and RegSHO).
    pub features: &'a Path,
}

/// One document to assemble.
#[derive(Clone, Debug)]
pub struct Request {
    /// The ticker, upper-case.
    pub symbol: String,
    /// The cutoff, UTC ns, truncated to the microsecond (a Python `datetime` holds no more).
    pub cutoff_ns: i64,
    /// `pit_cutoff`: Python `isoformat()` of the cutoff (`+00:00`).
    pub pit_cutoff: String,
    /// The name used when the reference has none.
    pub fallback_name: String,
}

impl Request {
    /// The request for `symbol` at `cutoff_ns`.
    pub fn new(symbol: &str, cutoff_ns: i64) -> Request {
        let symbol = crate::py_compat::py_strip(symbol).to_uppercase();
        let cutoff_ns = cutoff_ns - cutoff_ns.rem_euclid(1_000);
        Request {
            fallback_name: symbol.clone(),
            symbol,
            cutoff_ns,
            pit_cutoff: isoformat_utc(cutoff_ns),
        }
    }

    /// The cutoff's New York calendar day (`Date32`).
    pub fn et_day(&self) -> i32 {
        crate::time::session_date(chrono_tz::America::New_York, self.cutoff_ns)
            .map_or(i32::MIN, crate::time::date32)
    }

    /// The cutoff's UTC calendar day (`Date32`).
    pub fn utc_day(&self) -> i32 {
        crate::sec_13f::utc_day(self.cutoff_ns)
    }
}

// ── evidence ────────────────────────────────────────────────────────────────────────────────

/// `EvidenceHealth`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    /// `LIVE`.
    Live,
    /// `STALE`.
    Stale,
    /// `EMPTY`.
    Empty,
    /// `BROKEN`.
    Broken,
    /// `OFFLINE`.
    Offline,
    /// `UNSUPPORTED`.
    Unsupported,
}

impl Health {
    /// The contract's spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Health::Live => "LIVE",
            Health::Stale => "STALE",
            Health::Empty => "EMPTY",
            Health::Broken => "BROKEN",
            Health::Offline => "OFFLINE",
            Health::Unsupported => "UNSUPPORTED",
        }
    }

    /// LIVE or STALE: a payload may be pinned.
    pub fn usable(self) -> bool {
        matches!(self, Health::Live | Health::Stale)
    }
}

/// One `SourceEvidence`.
#[derive(Clone, Debug, PartialEq)]
pub struct Evidence {
    /// `source`.
    pub source: String,
    /// `section`.
    pub section: &'static str,
    /// `revision`.
    pub revision: Option<String>,
    /// `as_of`.
    pub as_of: Option<String>,
    /// `health`.
    pub health: Health,
    /// `coverage` ∈ [0, 1].
    pub coverage: Option<f64>,
    /// `blank_reason`.
    pub blank_reason: Option<String>,
    /// `error_code`.
    pub error_code: Option<String>,
    /// `member_revisions` (written only when not empty).
    pub member_revisions: Vec<String>,
}

impl Evidence {
    /// A usable section (`LIVE` / `STALE`).
    #[allow(clippy::too_many_arguments)]
    pub fn usable(
        section: &'static str,
        source: &str,
        revision: String,
        members: Vec<String>,
        as_of: &str,
        stale: bool,
        coverage: Option<f64>,
        blank_reason: Option<String>,
    ) -> Evidence {
        let mut unique: Vec<String> = Vec::with_capacity(members.len());
        for member in members {
            if !unique.contains(&member) {
                unique.push(member);
            }
        }
        Evidence {
            source: source.to_string(),
            section,
            revision: Some(revision),
            as_of: Some(as_of.to_string()),
            health: if stale { Health::Stale } else { Health::Live },
            coverage,
            blank_reason,
            error_code: None,
            member_revisions: unique,
        }
    }

    /// GEN `_unsupported`: no provider for the section, with why.
    pub fn unsupported(section: &'static str, reason: &str) -> Evidence {
        Evidence {
            source: format!("{section}_provider"),
            section,
            revision: None,
            as_of: None,
            health: Health::Unsupported,
            coverage: None,
            blank_reason: Some(reason.to_string()),
            error_code: None,
            member_revisions: Vec::new(),
        }
    }

    /// GEN `_empty`: the source answered nothing.
    pub fn empty(section: &'static str, reason: &str) -> Evidence {
        Evidence {
            health: Health::Empty,
            ..Evidence::unsupported(section, reason)
        }
    }

    /// GEN `_broken`: the source failed (`kind` names the failure, never its message).
    pub fn broken(section: &'static str, source: &str, kind: &str) -> Evidence {
        Evidence {
            source: source.to_string(),
            section,
            revision: None,
            as_of: None,
            health: Health::Broken,
            coverage: None,
            blank_reason: Some(format!("{section} provider failed ({kind})")),
            error_code: Some("PROVIDER_ERROR".to_string()),
            member_revisions: Vec::new(),
        }
    }

    /// `SourceEvidence.to_dict()`: `None` dropped, `member_revisions` only when not empty.
    pub fn to_py(&self) -> PyValue {
        let mut d = PyDict::new();
        d.set("source", self.source.as_str());
        d.set("section", self.section);
        if let Some(revision) = &self.revision {
            d.set("revision", revision.as_str());
        }
        if let Some(as_of) = &self.as_of {
            d.set("as_of", as_of.as_str());
        }
        d.set("health", self.health.as_str());
        if let Some(coverage) = self.coverage {
            d.set("coverage", coverage);
        }
        if let Some(reason) = &self.blank_reason {
            d.set("blank_reason", reason.as_str());
        }
        if let Some(code) = &self.error_code {
            d.set("error_code", code.as_str());
        }
        if !self.member_revisions.is_empty() {
            d.set(
                "member_revisions",
                PyValue::str_list(&self.member_revisions),
            );
        }
        PyValue::Dict(d)
    }
}

/// Why a section has no payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fail {
    /// No usable source (UNSUPPORTED), with why.
    Unavailable(String),
    /// The source answered nothing (EMPTY), with why.
    Empty(String),
    /// The source failed (BROKEN); the failure's kind.
    Broken(String),
}

impl Fail {
    /// The evidence of this failure.
    pub fn evidence(&self, section: &'static str, source: &str) -> Evidence {
        match self {
            Fail::Unavailable(why) => Evidence::unsupported(section, why),
            Fail::Empty(why) => Evidence::empty(section, why),
            Fail::Broken(kind) => Evidence::broken(section, source, kind),
        }
    }
}

impl From<crate::error::AnalysisError> for Fail {
    fn from(error: crate::error::AnalysisError) -> Fail {
        // The kind only: a message can carry a path.
        Fail::Broken(
            match error {
                crate::error::AnalysisError::Invalid(_) => "InvalidLakeData",
                _ => "LakeReadError",
            }
            .to_string(),
        )
    }
}

/// A section's outcome.
pub type Outcome = std::result::Result<Loaded, Fail>;

/// A loaded section.
#[derive(Clone, Debug)]
pub struct Loaded {
    /// Its evidence (LIVE / STALE).
    pub evidence: Evidence,
    /// Its payload.
    pub payload: PyValue,
}

/// The outcome as (evidence, payload).
pub fn settle(
    outcome: Outcome,
    section: &'static str,
    source: &str,
) -> (Evidence, Option<PyValue>) {
    match outcome {
        Ok(loaded) => (loaded.evidence, Some(loaded.payload)),
        Err(fail) => (fail.evidence(section, source), None),
    }
}

// ── the document ────────────────────────────────────────────────────────────────────────────

/// Every part of a document before it is finished ([`finish`]).
#[derive(Clone, Debug)]
pub struct Draft {
    /// Evidence per section, [`SECTIONS`] order.
    pub sections: Vec<Evidence>,
    /// `identity` (`CompanyIdentity.to_dict()`).
    pub identity: PyValue,
    /// `business_facts`.
    pub business_facts: Vec<PyValue>,
    /// `financial_periods`.
    pub financial_periods: Vec<PyValue>,
    /// `disclosures`.
    pub disclosures: Vec<PyValue>,
    /// `market_snapshot`.
    pub market_snapshot: Option<PyValue>,
    /// `supply_snapshot`.
    pub supply_snapshot: Option<PyValue>,
    /// `short_interest`.
    pub short_interest: Option<PyValue>,
    /// `news`.
    pub news: Vec<PyValue>,
    /// `news_activity` (written right after `news` when present; [`crate::news_activity`]).
    pub news_activity: Option<PyValue>,
    /// `technicals`.
    pub technicals: Option<PyValue>,
    /// `consensus`.
    pub consensus: Option<PyValue>,
    /// `investor_flow`.
    pub investor_flow: Option<PyValue>,
    /// `short_flow`.
    pub short_flow: Option<PyValue>,
    /// `derived_metrics`.
    pub derived_metrics: Option<PyValue>,
    /// `piotroski`.
    pub piotroski: Option<PyValue>,
    /// Why there is no Piotroski snapshot (a `missing_capabilities` code).
    pub piotroski_blank: Option<String>,
    /// `governance`.
    pub governance: Option<PyValue>,
    /// `credit_balance`.
    pub credit_balance: Option<PyValue>,
    /// `institutional_ownership`.
    pub institutional_ownership: Option<PyValue>,
    /// `upcoming_earnings`.
    pub upcoming_earnings: Option<PyValue>,
    /// `us_research`.
    pub us_research: Option<PyValue>,
    /// The `chart_series.v1` documents the payloads pin, stored before the document.
    pub charts: Vec<String>,
    /// The chart set the latest `(US, symbol, 1d)` pointer names.
    pub chart_latest: Option<String>,
}

/// A finished document.
#[derive(Clone, Debug)]
pub struct Assembled {
    /// The ticker.
    pub symbol: String,
    /// `analysis_id`.
    pub analysis_id: String,
    /// The stored text (`json.dumps(indent=2, ensure_ascii=False)` + new line).
    pub text: String,
    /// Each section's health.
    pub health: Vec<(&'static str, Health)>,
    /// The sections (and `us_research.<component>`s) this assembler did not fill
    /// ([`NOT_ASSEMBLED`]).
    pub not_assembled: Vec<String>,
    /// `missing_capabilities`.
    pub missing_capabilities: Vec<String>,
    /// The `chart_series.v1` documents to store with it ([`Draft::charts`]).
    pub charts: Vec<String>,
    /// The chart set the latest pointer names ([`Draft::chart_latest`]).
    pub chart_latest: Option<String>,
}

fn sha24(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))[..24].to_string()
}

/// `sha256(text)[:24]` with a prefix — the revision strings of the Python loaders.
pub fn revision(prefix: &str, text: &str) -> String {
    format!("{prefix}{}", sha24(text))
}

/// `json.dumps(value, sort_keys=True, ensure_ascii=False, separators=(",", ":"))`.
pub fn compact_sorted(value: &PyValue) -> String {
    Dumps {
        layout: Layout::Compact,
        sort_keys: true,
        non_finite_null: false,
    }
    .text(value)
}

fn list(items: Vec<PyValue>) -> PyValue {
    PyValue::List(items)
}

fn opt(value: Option<PyValue>) -> PyValue {
    value.unwrap_or(PyValue::Null)
}

/// The finished document of `request` from `draft` (module doc).
///
/// # Errors
///
/// The sections are not [`SECTIONS`] in order; a section name repeats.
pub fn finish(request: &Request, draft: Draft) -> Result<Assembled> {
    let names: Vec<&str> = draft.sections.iter().map(|e| e.section).collect();
    if names != SECTIONS {
        return Err(invalid(format!(
            "company-us: sections {names:?} are not the document's"
        )));
    }
    let sections: Vec<PyValue> = draft.sections.iter().map(Evidence::to_py).collect();
    let mut seed = PyDict::new();
    seed.set("symbol", request.symbol.as_str());
    seed.set("market", MARKET);
    seed.set("pit_cutoff", request.pit_cutoff.as_str());
    seed.set("sections", list(sections.clone()));
    let evidence_set_id = format!("evidence_{}", sha24(&compact_sorted(&PyValue::Dict(seed))));
    let mut evidence = PyDict::new();
    evidence.set("schema_version", EVIDENCE_SCHEMA);
    evidence.set("evidence_set_id", evidence_set_id.as_str());
    evidence.set("symbol", request.symbol.as_str());
    evidence.set("market", MARKET);
    evidence.set("pit_cutoff", request.pit_cutoff.as_str());
    evidence.set("sections", list(sections));

    // missing_capabilities (build_company_analysis.py:369-410), first-seen order.
    let mut missing: Vec<String> = Vec::new();
    let mut add = |name: &str| {
        if !missing.iter().any(|m| m == name) {
            missing.push(name.to_string());
        }
    };
    for item in &draft.sections {
        let degraded = matches!(
            item.health,
            Health::Broken | Health::Offline | Health::Stale | Health::Unsupported
        );
        if degraded && !(item.section == "ownership" && draft.institutional_ownership.is_some()) {
            add(item.section);
        }
    }
    if let Some(identity) = draft.identity.as_dict() {
        for name in ["sector", "industry", "market_cap_usd"] {
            if identity.get(name).is_none_or(|v| *v == PyValue::Null) {
                add(name);
            }
        }
    }
    if draft.supply_snapshot.is_none() && draft.institutional_ownership.is_none() {
        add("ownership");
    }
    if let Some(code) = &draft.piotroski_blank {
        add(code);
    }

    let revision_text = format!("company_analysis:{GENERATOR_REVISION}");
    let mut content = PyDict::new();
    content.set("revision", revision_text.as_str());
    content.set("pit_cutoff", request.pit_cutoff.as_str());
    content.set("evidence", PyValue::Dict(evidence.clone()));
    content.set("identity", draft.identity.clone());
    content.set("business_facts", list(draft.business_facts.clone()));
    content.set("financial_periods", list(draft.financial_periods.clone()));
    content.set("disclosures", list(draft.disclosures.clone()));
    content.set("market_snapshot", opt(draft.market_snapshot.clone()));
    content.set("supply_snapshot", opt(draft.supply_snapshot.clone()));
    content.set("short_interest", opt(draft.short_interest.clone()));
    content.set("news", list(draft.news.clone()));
    if let Some(activity) = &draft.news_activity {
        content.set("news_activity", activity.clone());
    }
    content.set("valuation", PyValue::Null);
    content.set("technicals", opt(draft.technicals.clone()));
    content.set("consensus", opt(draft.consensus.clone()));
    content.set("investor_flow", opt(draft.investor_flow.clone()));
    content.set("short_flow", opt(draft.short_flow.clone()));
    content.set("derived_metrics", opt(draft.derived_metrics.clone()));
    content.set("piotroski", opt(draft.piotroski.clone()));
    content.set("governance", opt(draft.governance.clone()));
    content.set("credit_balance", opt(draft.credit_balance.clone()));
    content.set(
        "institutional_ownership",
        opt(draft.institutional_ownership.clone()),
    );
    content.set("upcoming_earnings", opt(draft.upcoming_earnings.clone()));
    content.set("us_research", opt(draft.us_research.clone()));
    content.set("missing_capabilities", PyValue::str_list(&missing));
    let analysis_id = format!(
        "analysis_{}",
        sha24(&compact_sorted(&PyValue::Dict(content.clone())))
    );

    // `CompanyAnalysis.to_dict()` order.
    let mut doc = PyDict::new();
    doc.set("schema_version", SCHEMA);
    doc.set("analysis_id", analysis_id.as_str());
    for (key, value) in content.entries() {
        doc.set(key.as_str(), value.clone());
    }
    let text = format!("{}\n", Dumps::WRITE_JSON.text(&PyValue::Dict(doc)));
    let mut not_assembled: Vec<String> = draft
        .sections
        .iter()
        .filter(|e| e.blank_reason.as_deref().is_some_and(is_pending))
        .map(|e| e.section.to_string())
        .collect();
    if let Some(components) = draft
        .us_research
        .as_ref()
        .and_then(PyValue::as_dict)
        .and_then(|d| d.get("components"))
        .and_then(PyValue::as_list)
    {
        for component in components.iter().filter_map(PyValue::as_dict) {
            if component
                .get("blank_reason")
                .and_then(PyValue::as_str)
                .is_some_and(is_pending)
                && let Some(key) = component.get("key").and_then(PyValue::as_str)
            {
                not_assembled.push(format!("us_research.{key}"));
            }
        }
    }
    // A governance axis whose source is still being collected (`[axis, reason]` pairs).
    if let Some(reasons) = draft
        .governance
        .as_ref()
        .and_then(PyValue::as_dict)
        .and_then(|d| d.get("blank_reasons"))
        .and_then(PyValue::as_list)
    {
        for pair in reasons.iter().filter_map(PyValue::as_list) {
            if let [axis, reason] = pair
                && reason.as_str().is_some_and(is_pending)
                && let Some(axis) = axis.as_str()
            {
                not_assembled.push(format!("governance.{axis}"));
            }
        }
    }
    Ok(Assembled {
        symbol: request.symbol.clone(),
        analysis_id,
        text,
        health: draft
            .sections
            .iter()
            .map(|e| (e.section, e.health))
            .collect(),
        not_assembled,
        missing_capabilities: missing,
        charts: draft.charts,
        chart_latest: draft.chart_latest,
    })
}

// ── the US planned sections ─────────────────────────────────────────────────────────────────

/// `supply_snapshot` (section `ownership`): no US daily investor ledger (PUB:186-189).
pub const NO_SUPPLY: &str = concat!(
    "미국은 KR 같은 일별 투자자 순매수 원장이 없다 — SEC 13F 분기 보유는 별도 ",
    "institutional_ownership 축에 표시하며 일별 순매수로 변환하지 않는다."
);
/// `investor_flow` (PUB:198).
pub const NO_INVESTOR_FLOW: &str =
    "일별 투자자 분해는 미국 등가가 없다 — 13F를 일별 순매수로 변환하지 않는다.";
/// `credit_balance` (PUB:203).
pub const NO_CREDIT_BALANCE: &str = "종목별 신용잔고의 검증된 미국 등가 원장이 없어 UNSUPPORTED.";

/// The D1 view of a batch at one cutoff ([`price::read_daily_book`]), a failure carried as the
/// price section's ([`Fail`]): one read for every document of a run.
pub fn daily_book(
    lakes: Lakes<'_>,
    symbols: &[String],
    cutoff_ns: i64,
) -> std::result::Result<price::DailyBook, Fail> {
    let cutoff_ns = cutoff_ns - cutoff_ns.rem_euclid(1_000);
    let symbols: Vec<String> = symbols
        .iter()
        .map(|s| crate::py_compat::py_strip(s).to_uppercase())
        .collect();
    price::read_daily_book(lakes.canonical, &symbols, cutoff_ns).map_err(Fail::from)
}

/// Assembles `request`'s document from `lakes`, reading its D1 view alone ([`assemble_with`]).
///
/// # Errors
///
/// [`finish`]'s.
pub fn assemble(lakes: Lakes<'_>, request: &Request) -> Result<Assembled> {
    let book = daily_book(
        lakes,
        std::slice::from_ref(&request.symbol),
        request.cutoff_ns,
    );
    assemble_with(lakes, request, &book)
}

/// [`assemble`] that stops at `deadline`: the clock is read before the D1 view and after each
/// section's read, and past it the call returns `Ok(None)` with no work left running — a stop
/// lands at most one section's read after the deadline (the AI facts' per-name budget,
/// `stock-host` `report::bundle::sources::AssembleBudget`).
///
/// # Errors
///
/// [`finish`]'s.
pub fn assemble_until(
    lakes: Lakes<'_>,
    request: &Request,
    deadline: std::time::Instant,
) -> Result<Option<Assembled>> {
    let past = || std::time::Instant::now() >= deadline;
    if past() {
        return Ok(None);
    }
    let book = daily_book(
        lakes,
        std::slice::from_ref(&request.symbol),
        request.cutoff_ns,
    );
    assemble_unless(lakes, request, &book, &past)
}

/// Assembles `request`'s document from `lakes` and the batch's D1 view `book` (every section this
/// assembler fills; the others [`NOT_ASSEMBLED`]).
///
/// # Errors
///
/// [`finish`]'s.
pub fn assemble_with(
    lakes: Lakes<'_>,
    request: &Request,
    book: &std::result::Result<price::DailyBook, Fail>,
) -> Result<Assembled> {
    assemble_unless(lakes, request, book, &|| false)?
        .ok_or_else(|| crate::error::invalid("an assembly that cannot stop stopped"))
}

/// [`assemble_with`] that returns `Ok(None)` as soon as `stop` says so, read after each section.
fn assemble_unless(
    lakes: Lakes<'_>,
    request: &Request,
    book: &std::result::Result<price::DailyBook, Fail>,
    stop: &dyn Fn() -> bool,
) -> Result<Option<Assembled>> {
    let (identity_evidence, identity_payload) = identity::load(lakes, request);
    let funds = fundamentals::load(lakes, request);
    if stop() {
        return Ok(None);
    }
    // The ticker's filer (the reference's CIK as of the cutoff) and its SEC record, read once for
    // every SEC section (filings, files, 13D/G).
    let (cik, cik_fail): (Option<i64>, Option<Fail>) =
        match crate::statements::us::ciks(lakes.analysis, request.cutoff_ns) {
            Ok(ciks) => (ciks.get(&request.symbol).copied(), None),
            Err(error) => (None, Some(error.into())),
        };
    let sec: std::result::Result<sec_list::FilerView, Fail> = match (&cik_fail, cik) {
        (Some(fail), _) => Err(fail.clone()),
        (None, None) => Err(Fail::Unavailable(format!(
            "SEC 티커→CIK 맵에 {} 없음.",
            request.symbol
        ))),
        (None, Some(cik)) => {
            sec_list::read(lakes.analysis, cik, request.cutoff_ns).map_err(Fail::from)
        }
    };
    if stop() {
        return Ok(None);
    }
    let holder_cusips = sec
        .as_ref()
        .map(|view| crate::sec_schedule13::subject_cusips(&view.holders()))
        .unwrap_or_default();
    let (inst_evidence, inst_payload) = settle(
        ownership::institutional(lakes, request, &holder_cusips),
        "institutional_ownership",
        "sec_form13f_bulk",
    );
    if stop() {
        return Ok(None);
    }
    let (short_evidence, short_payload) =
        settle(short::interest(lakes, request), "short", "finra_shint");
    if stop() {
        return Ok(None);
    }
    let (flow_evidence, flow_payload) =
        settle(short::flow(lakes, request), "short_flow", "finra_regsho");
    if stop() {
        return Ok(None);
    }
    let prices = price::load(lakes, request, book);
    if stop() {
        return Ok(None);
    }
    // The 10-K Item 1 of the filer, else the Finnhub profile.
    let business = match &cik_fail {
        None => business::load(lakes, request, cik),
        Some(fail) => Err(fail.clone()),
    };
    let (business_evidence, business_payload) = settle(business, "business", business::SOURCE);
    if stop() {
        return Ok(None);
    }
    let (news_evidence, news_items, news_activity) = news::load(lakes, request);
    if stop() {
        return Ok(None);
    }
    let (consensus_evidence, consensus_payload) = settle(
        consensus::load(lakes, request),
        "consensus",
        consensus::SOURCE,
    );
    if stop() {
        return Ok(None);
    }
    // One calendar read: the upcoming event and the earnings history.
    let calendar = earnings::read_for(lakes, request);
    let (earnings_evidence, earnings_payload) = settle(
        calendar
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|read| earnings::upcoming_from(request, read)),
        "earnings_event",
        earnings::SOURCE,
    );
    let earnings_history = match &calendar {
        Ok(read) => earnings::history_from(
            request,
            read,
            prices
                .pinned
                .as_ref()
                .map(|(id, bars)| (id.as_str(), bars.as_slice())),
        ),
        Err(fail) => earnings::history_unavailable(fail),
    };
    if stop() {
        return Ok(None);
    }
    let inputs = research::Inputs {
        identity: &identity_payload,
        cik,
        periods: &funds.periods,
        sec: &sec,
    };
    let (research_evidence, research_payload) = settle(
        research::load(lakes, request, &inputs, earnings_history),
        "us_research",
        "sec+finnhub+us_official_research_bundle",
    );
    if stop() {
        return Ok(None);
    }
    // Form 4 (sec_filings + the kept XML), 13D/G, the capital observations of sec_facts.
    let (governance_evidence, governance_payload) = settle(
        sec.as_ref()
            .map_err(Clone::clone)
            .and_then(|view| governance::load(lakes, request, view).map_err(Fail::from)),
        "governance",
        governance::SOURCE,
    );
    if stop() {
        return Ok(None);
    }
    // The filer's 8-K / 10-Q / 10-K / 20-F / 6-K / DEF 14A of sec_filings + their files.
    let (disclosures_evidence, disclosures_payload) = settle(
        sec.as_ref()
            .map_err(Clone::clone)
            .and_then(|view| disclosures::load(request, view, &identity_payload)),
        "disclosures",
        disclosures::SOURCE,
    );
    if stop() {
        return Ok(None);
    }
    let draft = Draft {
        sections: vec![
            identity_evidence,
            business_evidence,
            funds.evidence,
            disclosures_evidence,
            prices.price_evidence,
            news_evidence,
            Evidence::unsupported("ownership", NO_SUPPLY),
            short_evidence,
            consensus_evidence,
            Evidence::unsupported("investor_flow", NO_INVESTOR_FLOW),
            flow_evidence,
            prices.derived_evidence,
            governance_evidence,
            Evidence::unsupported("credit_balance", NO_CREDIT_BALANCE),
            inst_evidence,
            earnings_evidence,
            research_evidence,
        ],
        identity: identity_payload,
        business_facts: business_payload
            .as_ref()
            .and_then(PyValue::as_list)
            .map(<[PyValue]>::to_vec)
            .unwrap_or_default(),
        financial_periods: funds.periods,
        disclosures: disclosures_payload
            .as_ref()
            .and_then(PyValue::as_list)
            .map(<[PyValue]>::to_vec)
            .unwrap_or_default(),
        market_snapshot: prices.market_snapshot,
        supply_snapshot: None,
        short_interest: short_payload,
        news: news_items,
        news_activity,
        technicals: prices.technicals,
        consensus: consensus_payload,
        investor_flow: None,
        short_flow: flow_payload,
        derived_metrics: prices.derived_metrics,
        piotroski: funds.piotroski,
        piotroski_blank: funds.piotroski_blank,
        governance: governance_payload,
        credit_balance: None,
        institutional_ownership: inst_payload,
        upcoming_earnings: earnings_payload,
        us_research: research_payload,
        charts: prices.series,
        chart_latest: prices.latest,
    };
    finish(request, draft).map(Some)
}

/// What [`write`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Written {
    /// Stored (new row).
    Added,
    /// The same `analysis_id` is already stored.
    Unchanged,
    /// Not stored: sections not assembled (the analysis job fails with their names).
    Partial(Vec<String>),
}

/// The latest pointer is not moved to a set of fewer than half the bars it names now
/// (`ChartSeriesStore._LATEST_DOWNGRADE_RATIO`).
const LATEST_DOWNGRADE_RATIO: i64 = 2;

/// Stores `assembled` in the analysis lake `analysis` — refused while sections are
/// [`NOT_ASSEMBLED`] unless `allow_partial`. The chart sets it pins first
/// ([`crate::charts::put_series`]; a pin never names a set not stored), the latest `1d` pointer
/// moved to its raw set unless that would halve the bars it names (`ChartSeriesStore.save`), then
/// the document ([`crate::deep::put`] — the call the Python store reaches).
///
/// # Errors
///
/// A chart set or the document refused; the lake refused a commit.
pub fn write(
    analysis: &Path,
    assembled: &Assembled,
    allow_partial: bool,
    now_ns: i64,
) -> Result<Written> {
    if !assembled.not_assembled.is_empty() && !allow_partial {
        return Ok(Written::Partial(assembled.not_assembled.clone()));
    }
    let mut rows = Vec::with_capacity(assembled.charts.len());
    for text in &assembled.charts {
        let row = crate::charts::series_row(
            text.clone(),
            format!("producer:{WRITER}"),
            None,
            None,
            now_ns,
        )
        .map_err(|why| {
            invalid(format!(
                "company-us {}: a chart set was refused ({why})",
                assembled.symbol
            ))
        })?;
        rows.push(row);
    }
    let latest_row = assembled
        .chart_latest
        .as_ref()
        .and_then(|id| rows.iter().find(|r| &r.bar_set_id == id).cloned());
    if !rows.is_empty() {
        crate::charts::put_series(analysis, rows, now_ns)?;
    }
    if let Some(row) = latest_row {
        let held = crate::charts::latest(analysis)?.into_iter().find(|p| {
            (p.market.as_str(), p.symbol.as_str(), p.interval.as_str())
                == (
                    row.market.as_str(),
                    row.symbol.as_str(),
                    row.interval.as_str(),
                )
        });
        let downgrade = held.as_ref().is_some_and(|p| {
            p.bar_set_id != row.bar_set_id && row.bar_count * LATEST_DOWNGRADE_RATIO < p.bar_count
        });
        let moved = held.as_ref().is_none_or(|p| p.bar_set_id != row.bar_set_id);
        if moved && !downgrade {
            crate::charts::put_latest(
                analysis,
                vec![crate::charts::latest_of(&row, now_ns)],
                now_ns,
            )?;
        }
    }
    let report = crate::deep::put(
        analysis,
        MARKET,
        vec![assembled.text.clone()],
        WRITER,
        now_ns,
    )?;
    if let Some((_, why)) = report.refused.first() {
        return Err(invalid(format!(
            "company-us {}: the store refused the document ({why})",
            assembled.symbol
        )));
    }
    Ok(if report.added > 0 {
        Written::Added
    } else {
        Written::Unchanged
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(request: &Request) -> Draft {
        Draft {
            sections: SECTIONS
                .iter()
                .map(|s| Evidence::unsupported(s, NOT_ASSEMBLED))
                .collect(),
            identity: identity::fallback(request),
            business_facts: Vec::new(),
            financial_periods: Vec::new(),
            disclosures: Vec::new(),
            market_snapshot: None,
            supply_snapshot: None,
            short_interest: None,
            news: Vec::new(),
            news_activity: None,
            technicals: None,
            consensus: None,
            investor_flow: None,
            short_flow: None,
            derived_metrics: None,
            piotroski: None,
            piotroski_blank: Some("piotroski_requires_two_annual_reports".to_string()),
            governance: None,
            credit_balance: None,
            institutional_ownership: None,
            upcoming_earnings: None,
            us_research: None,
            charts: Vec::new(),
            chart_latest: None,
        }
    }

    #[test]
    fn the_document_keeps_the_contract_order_and_missing_rule() {
        let request = Request::new(" aapl ", 1_791_000_000_123_456_789);
        assert_eq!(request.symbol, "AAPL");
        assert_eq!(request.pit_cutoff, isoformat_utc(1_791_000_000_123_456_000));
        let done = finish(&request, draft(&request)).expect("finish");
        assert_eq!(done.not_assembled.len(), 17);
        let doc = crate::py_compat::loads(&done.text).expect("json");
        let keys: Vec<&str> = doc
            .as_dict()
            .expect("dict")
            .entries()
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(
            &keys[..5],
            [
                "schema_version",
                "analysis_id",
                "revision",
                "pit_cutoff",
                "evidence"
            ]
        );
        assert_eq!(keys.last(), Some(&"missing_capabilities"));
        assert!(done.analysis_id.starts_with("analysis_") && done.analysis_id.len() == 33);
        // Every UNSUPPORTED section, then the identity gaps, then ownership, then the Piotroski code.
        assert_eq!(&done.missing_capabilities[..2], ["identity", "business"]);
        assert!(done.missing_capabilities.ends_with(&[
            "sector".to_string(),
            "industry".to_string(),
            "market_cap_usd".to_string(),
            "piotroski_requires_two_annual_reports".to_string()
        ]));
        // The same draft = the same document.
        assert_eq!(
            finish(&request, draft(&request))
                .expect("again")
                .analysis_id,
            done.analysis_id
        );
        let mut wrong = draft(&request);
        wrong.sections.swap(0, 1);
        assert!(finish(&request, wrong).is_err());
    }

    /// A part flagged [`pending`] — a section, a research component, a governance axis — is named
    /// not assembled even when it carries a payload.
    #[test]
    fn pending_parts_are_named_not_assembled() {
        let request = Request::new("AAPL", 1_791_000_000_123_456_789);
        let mut d = draft(&request);
        for e in &mut d.sections {
            *e = Evidence::unsupported(e.section, "no source");
        }
        d.sections[3].blank_reason = Some(pending("sec filing documents not collected"));
        let mut gov = PyDict::new();
        gov.set(
            "blank_reasons",
            PyValue::List(vec![
                PyValue::str_list(&["insider_trades", "none filed"]),
                PyValue::List(vec![
                    PyValue::from("major_holders"),
                    PyValue::from(pending("13D/G not collected")),
                ]),
            ]),
        );
        d.governance = Some(PyValue::Dict(gov));
        let done = finish(&request, d).expect("finish");
        assert_eq!(
            done.not_assembled,
            ["disclosures", "governance.major_holders"]
        );
        assert!(is_pending(NOT_ASSEMBLED) && !is_pending("no source"));
    }

    #[test]
    fn evidence_drops_what_is_not_stated() {
        let e = Evidence::usable(
            "short",
            "src",
            "r1".into(),
            vec!["r1".into(), "r1".into()],
            "2026-10-15T00:00:00+00:00",
            false,
            Some(1.0),
            None,
        );
        assert_eq!(
            compact_sorted(&e.to_py()),
            r#"{"as_of":"2026-10-15T00:00:00+00:00","coverage":1.0,"health":"LIVE","member_revisions":["r1"],"revision":"r1","section":"short","source":"src"}"#
        );
        let b = Evidence::broken("news", "finnhub", "LakeReadError");
        assert_eq!(
            b.blank_reason.as_deref(),
            Some("news provider failed (LakeReadError)")
        );
        assert_eq!(b.error_code.as_deref(), Some("PROVIDER_ERROR"));
    }
}
