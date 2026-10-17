//! The `company_analysis.v1` contract checks a score document rests on — what
//! `parse_company_analysis` (`stockbot/shared/contracts/company_analysis.py`) refused before
//! `analysis_scores.score_document` computed anything. A refusal is that document's failure, logged
//! and counted like any other (`analysis_scores.py` `score_one`, "계산 불가").
//!
//! Ported, with the Python messages:
//!
//! * the document — an object, `schema_version`, `analysis_id`, `revision`, an aware `pit_cutoff`,
//!   and `business_facts` · `financial_periods` · `disclosures` · `news` · `missing_capabilities`
//!   as arrays (`_array`), their items objects;
//! * `evidence` — `parse_instrument_evidence` whole (`InstrumentEvidence` and every
//!   `SourceEvidence`), the pins' ground;
//! * `identity` — `CompanyIdentity.from_dict` whole (the score document's market and symbol);
//! * every other section the parse reads is an object when present (each `from_dict`'s first check);
//! * the market and technical `daily_basis` — `DailyAnalysisBasis.from_dict` whole, its
//!   `revision` (`daily_basis_<sha256[:24]>` of its compact sorted JSON) included, and the two
//!   snapshots' own basis rules (`MarketSnapshot` / `TechnicalSnapshot`: bar revision, count, cutoff);
//! * `reprocessing` — `AnalysisReprocessingReceipt.from_dict` whole (the horizon block echoes it);
//! * `CompanyAnalysis.__post_init__` whole: identity ↔ evidence, cutoff ↔ evidence, schema, the
//!   reprocessing clock and basis, unique periods, missing capabilities, every evidence pin
//!   (`_require_revision`: each section's revisions must be pinned by a `LIVE`/`STALE` evidence
//!   section), the valuation receipt's instrument, the daily-basis agreements, derived metrics
//!   against the completed basis, the Piotroski original annual pair and its period basis, and
//!   `us_research` being US-only.
//!
//! Not ported — the per-field rules of each section's own `from_dict` / `__post_init__` (types,
//! ranges, orders and enums of the section fields: `FinancialPeriod`, `DisclosureFact` /
//! `FilingFinding` / `FilingDigest`, `MarketSnapshot`, `TechnicalSnapshot`, `ValuationSnapshot`,
//! `DerivedMetrics`, `PiotroskiSnapshot`, `GovernanceEvents`, `InvestorFlowSeries`, `NewsFact`,
//! `AnalysisFact` and the sections the formulas never read), and the nested receipts' own checks
//! (`FinancialFlowReceipt`, `CashFlowDerivation`, `ValuationInputReceipt`'s hash and view,
//! `CandidateAnalysisSource`, `UsResearchSnapshot`). A document the Python producers stored passed
//! them when it was written (they build it through the dataclasses); the formulas read a field of
//! the wrong type as missing. Where a pin or a cross-check reads a field, the field must have the
//! type the check compares (a non-text pin is refused).

use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::horizon::daily_basis_dict;
use super::{fromisoformat, iso_date};
use crate::py_compat::{Dumps, Layout, PyValue, py_strip};

/// A contract refusal: the Python `CompanyAnalysisContractError` message.
pub type Refusal = String;

type Checked<T> = std::result::Result<T, Refusal>;

/// `COMPANY_ANALYSIS_SCHEMA_VERSION`.
pub const SCHEMA_VERSION: &str = "company_analysis.v1";
/// `INSTRUMENT_SCHEMA_VERSION`.
const EVIDENCE_SCHEMA_VERSION: &str = "instrument_evidence.v1";
/// `_MARKETS` (identity and evidence).
const MARKETS: [&str; 3] = ["KR", "US", "CRYPTO"];
/// `EvidenceHealth`.
const HEALTHS: [&str; 6] = ["LIVE", "STALE", "EMPTY", "BROKEN", "OFFLINE", "UNSUPPORTED"];
/// The sections a price pin may name.
const PRICE: &[&str] = &["price_supply", "price_bars"];
/// The optional sections the parse reads, each an object when present: (key, message label).
const OBJECT_SECTIONS: [(&str, &str); 15] = [
    ("market_snapshot", "market_snapshot"),
    ("supply_snapshot", "supply snapshot"),
    ("short_interest", "short interest"),
    ("valuation", "valuation"),
    ("technicals", "technicals"),
    ("consensus", "consensus"),
    ("investor_flow", "investor_flow"),
    ("short_flow", "short_flow"),
    ("derived_metrics", "derived_metrics"),
    ("piotroski", "piotroski"),
    ("governance", "governance"),
    ("credit_balance", "credit_balance"),
    ("institutional_ownership", "institutional_ownership"),
    ("upcoming_earnings", "upcoming_earnings"),
    ("us_research", "us_research"),
];

// ── the Python value rules ─────────────────────────────────────────────────────────────────

/// `_text` / `_required_text`: a `str` that is not blank (`str.strip()`).
fn text_of<'a>(value: Option<&'a Value>, name: &str) -> Checked<&'a str> {
    match value {
        Some(Value::String(text)) if !py_strip(text).is_empty() => Ok(text.as_str()),
        _ => Err(format!("{name} must be a non-empty string")),
    }
}

/// `_optional_text`: `None` or [`text_of`].
fn optional_text(value: Option<&Value>, name: &str) -> Checked<()> {
    match value {
        None | Some(Value::Null) => Ok(()),
        _ => text_of(value, name).map(|_| ()),
    }
}

/// `value is None` for a stored field (absent or `null`).
fn is_none(value: Option<&Value>) -> bool {
    value.is_none_or(Value::is_null)
}

/// `datetime.fromisoformat(text.replace("Z", "+00:00"))` of an aware instant, as µs since the
/// epoch; `Err` naming why (`_iso`'s two messages).
fn instant(text: &str, name: &str) -> Checked<i64> {
    match fromisoformat(&text.replace('Z', "+00:00")) {
        None => Err(format!("{name} must be ISO-8601")),
        Some((_, None)) => Err(format!("{name} must include timezone")),
        Some((local, Some(offset))) => local
            .checked_sub(offset)
            .ok_or_else(|| format!("{name} must be ISO-8601")),
    }
}

/// `_iso`: [`text_of`], then an aware instant.
fn iso(value: Option<&Value>, name: &str) -> Checked<i64> {
    instant(text_of(value, name)?, name)
}

/// `isinstance(value, int) and not isinstance(value, bool)`.
fn int_of(value: Option<&Value>) -> Option<i64> {
    match value {
        Some(Value::Number(number)) if number.is_i64() || number.is_u64() => number.as_i64(),
        _ => None,
    }
}

/// A finite non-bool number (`_finite`'s accepted values; `serde_json` holds no NaN).
fn number_of(value: Option<&Value>) -> Option<f64> {
    match value {
        Some(Value::Number(number)) => number.as_f64(),
        _ => None,
    }
}

/// `datetime.strptime(text, "%Y-%m-%d")`: a four-digit year, a one- or two-digit month and day, a
/// real calendar date.
fn strptime_date(text: &str) -> Option<NaiveDate> {
    let mut parts = text.split('-');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    let digits = |part: &str, widths: std::ops::RangeInclusive<usize>| {
        widths.contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit())
    };
    if parts.next().is_some()
        || !digits(year, 4..=4)
        || !digits(month, 1..=2)
        || !digits(day, 1..=2)
    {
        return None;
    }
    NaiveDate::from_ymd_opt(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?)
}

/// `date.fromisoformat(text).isoformat() == text`.
fn canonical_date(text: &str) -> bool {
    iso_date(text).is_some_and(|day| day.format("%Y-%m-%d").to_string() == text)
}

/// The object of `name`, or `Err(message)` when it is present and not an object.
fn object_or<'a>(
    raw: &'a Map<String, Value>,
    name: &str,
    message: &str,
) -> Checked<Option<&'a Map<String, Value>>> {
    match raw.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(map)) => Ok(Some(map)),
        Some(_) => Err(message.to_string()),
    }
}

/// `_array(raw, name)`: the list (absent or not a list is refused).
fn array<'a>(raw: &'a Map<String, Value>, name: &str) -> Checked<&'a [Value]> {
    raw.get(name)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(|| format!("{name} must be an array"))
}

// ── evidence ───────────────────────────────────────────────────────────────────────────────

/// One `SourceEvidence` as the pins read it.
struct Source<'a> {
    section: Option<&'a str>,
    source: &'a str,
    revision: Option<&'a str>,
    health: &'a str,
    as_of: Option<i64>,
    members: Vec<&'a str>,
}

/// `SourceEvidence.from_dict` + `__post_init__`.
fn source_evidence(raw: &Value) -> Checked<Source<'_>> {
    let Some(doc) = raw.as_object() else {
        return Err("source evidence must be an object".into());
    };
    let health = match doc.get("health") {
        Some(Value::String(health)) if HEALTHS.contains(&health.as_str()) => health.as_str(),
        other => return Err(format!("unknown evidence health: {}", repr(other))),
    };
    let source = text_of(doc.get("source"), "source")?;
    let section = match doc.get("section") {
        None | Some(Value::Null) => None,
        value => Some(text_of(value, "section")?),
    };
    let revision = match doc.get("revision") {
        None | Some(Value::Null) => None,
        value => Some(text_of(value, "revision")?),
    };
    let as_of = match doc.get("as_of") {
        None | Some(Value::Null) => None,
        value => Some(iso(value, "as_of")?),
    };
    if let Some(coverage) = doc.get("coverage").filter(|v| !v.is_null())
        && !number_of(Some(coverage)).is_some_and(|c| (0.0..=1.0).contains(&c))
    {
        return Err("coverage must be finite and between 0 and 1".into());
    }
    if !is_none(doc.get("latency_ms")) && !int_of(doc.get("latency_ms")).is_some_and(|ms| ms >= 0) {
        return Err("latency_ms must be a non-negative integer".into());
    }
    optional_text(doc.get("blank_reason"), "blank_reason")?;
    optional_text(doc.get("error_code"), "error_code")?;
    let unique = "member_revisions must be a unique tuple of non-empty revisions";
    let members: Vec<&str> = match doc.get("member_revisions") {
        None => Vec::new(),
        Some(Value::Array(items)) => {
            let mut members = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    Value::String(text) if !py_strip(text).is_empty() => {
                        members.push(text.as_str())
                    }
                    _ => return Err(unique.into()),
                }
            }
            members
        }
        Some(_) => return Err(unique.into()),
    };
    if members.iter().collect::<HashSet<_>>().len() != members.len() {
        return Err(unique.into());
    }
    if !members.is_empty() && revision.is_none() {
        return Err("member_revisions require a manifest revision".into());
    }
    if health == "LIVE" && as_of.is_none() {
        return Err("LIVE source evidence requires as_of".into());
    }
    if matches!(health, "EMPTY" | "BROKEN" | "OFFLINE" | "UNSUPPORTED")
        && is_none(doc.get("blank_reason"))
        && is_none(doc.get("error_code"))
    {
        return Err(format!(
            "{health} source evidence requires blank_reason or error_code"
        ));
    }
    Ok(Source {
        section,
        source,
        revision,
        health,
        as_of,
        members,
    })
}

/// `parse_instrument_evidence` as the analysis reads it.
struct Evidence<'a> {
    symbol: &'a str,
    market: &'a str,
    pit_cutoff: &'a str,
    sections: Vec<Source<'a>>,
}

/// `parse_instrument_evidence` + `InstrumentEvidence.__post_init__`.
fn parse_evidence(raw: Option<&Value>) -> Checked<Evidence<'_>> {
    let Some(doc) = raw.and_then(Value::as_object) else {
        return Err("instrument evidence must be an object".into());
    };
    let Some(raw_sections) = doc.get("sections").and_then(Value::as_array) else {
        return Err("sections must be a list".into());
    };
    let sections = raw_sections
        .iter()
        .map(source_evidence)
        .collect::<Checked<Vec<_>>>()?;
    text_of(doc.get("evidence_set_id"), "evidence_set_id")?;
    let symbol = text_of(doc.get("symbol"), "symbol")?;
    let market = match doc.get("market") {
        Some(Value::String(market)) if MARKETS.contains(&market.as_str()) => market.as_str(),
        other => return Err(format!("unsupported market: {}", repr(other))),
    };
    let pit_cutoff = text_of(doc.get("pit_cutoff"), "pit_cutoff")?;
    let cutoff = instant(pit_cutoff, "pit_cutoff")?;
    if sections.is_empty() {
        return Err("sections must contain at least one source receipt".into());
    }
    if sections.iter().any(|item| item.section.is_none()) {
        return Err("instrument source receipts require section".into());
    }
    let names: HashSet<Option<&str>> = sections.iter().map(|item| item.section).collect();
    if names.len() != sections.len() {
        return Err("instrument section names must be unique".into());
    }
    for item in &sections {
        if item.as_of.is_some_and(|as_of| as_of > cutoff) {
            return Err(format!(
                "section '{}' as_of cannot exceed pit_cutoff",
                item.section.unwrap_or_default()
            ));
        }
    }
    if doc.get("schema_version").and_then(Value::as_str) != Some(EVIDENCE_SCHEMA_VERSION) {
        return Err(format!(
            "schema_version must be '{EVIDENCE_SCHEMA_VERSION}'"
        ));
    }
    Ok(Evidence {
        symbol,
        market,
        pit_cutoff,
        sections,
    })
}

/// `repr()` of a stored scalar in a message (`None` when absent).
fn repr(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => "None".into(),
        Some(Value::String(text)) => format!("'{text}'"),
        Some(other) => other.to_string(),
    }
}

/// The revisions `LIVE` / `STALE` evidence pins, by section (`usable_revisions`).
struct Pins<'a> {
    usable: HashMap<&'a str, HashSet<&'a str>>,
}

impl<'a> Pins<'a> {
    fn new(evidence: &Evidence<'a>) -> Pins<'a> {
        let mut usable: HashMap<&str, HashSet<&str>> = HashMap::new();
        for item in &evidence.sections {
            let Some(revision) = item.revision else {
                continue;
            };
            if !matches!(item.health, "LIVE" | "STALE") {
                continue;
            }
            let entry = usable
                .entry(item.section.unwrap_or(item.source))
                .or_default();
            entry.insert(revision);
            entry.extend(item.members.iter().copied());
        }
        Pins { usable }
    }

    /// `_require_revision(revision, sections, payload)`.
    fn require(&self, revision: Option<&Value>, sections: &[&str], payload: &str) -> Checked<()> {
        let revision = text_of(revision, &format!("{payload} revision"))?;
        if sections.iter().any(|section| {
            self.usable
                .get(*section)
                .is_some_and(|pins| pins.contains(revision))
        }) {
            Ok(())
        } else {
            Err(format!(
                "{payload} revision is not pinned by usable evidence"
            ))
        }
    }
}

// ── identity ───────────────────────────────────────────────────────────────────────────────

/// `CompanyIdentity.from_dict` + `__post_init__`; `(symbol, market)`.
fn parse_identity(raw: Option<&Value>) -> Checked<(&str, &str)> {
    let Some(doc) = raw.and_then(Value::as_object) else {
        return Err("identity must be an object".into());
    };
    let symbol = text_of(doc.get("symbol"), "symbol")?;
    let market = match doc.get("market") {
        Some(Value::String(market)) if MARKETS.contains(&market.as_str()) => market.as_str(),
        other => return Err(format!("unsupported market: {}", repr(other))),
    };
    text_of(doc.get("name"), "name")?;
    for name in [
        "corp_code",
        "sector",
        "industry",
        "industry_code",
        "ceo_name",
        "corp_class",
        "address",
    ] {
        optional_text(doc.get(name), name)?;
    }
    for name in ["market_cap_krw", "market_cap_usd"] {
        if !is_none(doc.get(name)) {
            match number_of(doc.get(name)) {
                None => return Err(format!("{name} must be finite when present")),
                Some(value) if value <= 0.0 => return Err(format!("{name} must be positive")),
                Some(_) => {}
            }
        }
    }
    if !is_none(doc.get("established_date")) {
        let established = text_of(doc.get("established_date"), "established_date")?;
        // `strptime("%Y-%m-%d")`, then `strftime` equality: a canonical calendar date.
        let Some(day) = strptime_date(established) else {
            return Err("established_date must be YYYY-MM-DD".into());
        };
        if day.format("%Y-%m-%d").to_string() != established {
            return Err("established_date must be canonical".into());
        }
    }
    if !is_none(doc.get("fiscal_month"))
        && !int_of(doc.get("fiscal_month")).is_some_and(|month| (1..=12).contains(&month))
    {
        return Err("fiscal_month must be 1..12".into());
    }
    for name in ["homepage_url", "ir_url"] {
        if is_none(doc.get(name)) {
            continue;
        }
        let url = text_of(doc.get(name), name)?;
        if !url.starts_with("https://") && !url.starts_with("http://") {
            return Err(format!("{name} must be HTTP(S)"));
        }
    }
    Ok((symbol, market))
}

// ── the daily analysis basis ───────────────────────────────────────────────────────────────

/// `DailyAnalysisBasis` fields (`from_dict` passes every stored key but `exclusions` as a keyword).
const BASIS_FIELDS: [&str; 12] = [
    "market",
    "cutoff",
    "source_bar_revision",
    "completed_bar_revision",
    "calendar_revision",
    "calendar_source",
    "completed_through",
    "completed_at",
    "included_count",
    "status",
    "blank_reason",
    "schema_version",
];
/// Its fields without a default.
const BASIS_REQUIRED: [&str; 10] = [
    "market",
    "cutoff",
    "source_bar_revision",
    "completed_bar_revision",
    "calendar_revision",
    "calendar_source",
    "completed_through",
    "completed_at",
    "included_count",
    "status",
];

/// A checked `DailyAnalysisBasis`.
struct Basis<'a> {
    raw: &'a Value,
    market: &'a str,
    cutoff: i64,
    status: &'a str,
    included_count: &'a Value,
    completed_through: &'a Value,
    /// `completed_bar_revision or source_bar_revision`.
    expected_bar: &'a str,
    /// `revision`.
    revision: String,
}

/// A basis revision field: `str` that is not blank.
fn basis_revision_text<'a>(doc: &'a Map<String, Value>, name: &str) -> Checked<&'a str> {
    match doc.get(name) {
        Some(Value::String(text)) if !py_strip(text).is_empty() => Ok(text.as_str()),
        _ => Err("daily analysis basis requires source/calendar revisions".into()),
    }
}

/// A basis field that is a non-empty `str` (Python truthiness of an optional text).
fn truthy_text<'a>(doc: &'a Map<String, Value>, name: &str) -> Option<&'a str> {
    doc.get(name)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

/// `DailyAnalysisBasis.from_dict` + `__post_init__` (a `ValueError` / `TypeError` there).
fn parse_daily_basis(raw: &Value) -> Checked<Basis<'_>> {
    let shape = "daily analysis basis must be an object with exclusions";
    let Some(doc) = raw.as_object() else {
        return Err(shape.into());
    };
    let Some(exclusions) = doc.get("exclusions").and_then(Value::as_array) else {
        return Err(shape.into());
    };
    if let Some(key) = doc
        .keys()
        .find(|key| *key != "exclusions" && !BASIS_FIELDS.contains(&key.as_str()))
    {
        return Err(format!(
            "daily analysis basis got an unexpected field {key}"
        ));
    }
    if let Some(key) = BASIS_REQUIRED.iter().find(|key| !doc.contains_key(**key)) {
        return Err(format!("daily analysis basis is missing {key}"));
    }
    let mut days: Vec<(&str, &str)> = Vec::with_capacity(exclusions.len());
    for row in exclusions {
        match (
            row.get("date").and_then(Value::as_str),
            row.get("reason").and_then(Value::as_str),
        ) {
            (Some(day), Some(reason)) => days.push((day, reason)),
            _ => return Err("daily basis exclusion rows require date and reason".into()),
        }
    }
    let schema = doc
        .get("schema_version")
        .map_or(Some("daily_analysis_basis.v1"), Value::as_str);
    let market = doc.get("market").and_then(Value::as_str);
    let Some(market) = market.filter(|m| matches!(*m, "KR" | "US")) else {
        return Err("unsupported daily analysis basis".into());
    };
    if schema != Some("daily_analysis_basis.v1") {
        return Err("unsupported daily analysis basis".into());
    }
    let source_bar = basis_revision_text(doc, "source_bar_revision")?;
    basis_revision_text(doc, "calendar_revision")?;
    basis_revision_text(doc, "calendar_source")?;
    let Some(cutoff_text) = doc.get("cutoff").and_then(Value::as_str) else {
        return Err("daily basis cutoff must include timezone".into());
    };
    let cutoff = instant(cutoff_text, "daily basis cutoff")
        .map_err(|_| "daily basis cutoff must include timezone".to_string())?;
    let Some(count) = int_of(doc.get("included_count")).filter(|count| *count >= 0) else {
        return Err("daily basis included_count must be nonnegative".into());
    };
    let status = match doc.get("status").and_then(Value::as_str) {
        Some(status @ ("READY" | "PARTIAL" | "NOT_READY")) => status,
        _ => return Err("invalid daily basis status".into()),
    };
    let mut previous = "";
    for (day, reason) in &days {
        if !canonical_date(day) || *day <= previous {
            return Err("daily basis exclusion dates must be canonical and ordered".into());
        }
        if !matches!(
            *reason,
            "FORMING" | "PRE_SESSION" | "FUTURE" | "CLOSED_SESSION" | "CALENDAR_UNKNOWN"
        ) {
            return Err("invalid daily basis exclusion reason".into());
        }
        previous = *day;
    }
    let ready = matches!(status, "READY" | "PARTIAL");
    if ready != (count > 0) {
        return Err("daily basis readiness/count mismatch".into());
    }
    let completed_bar = truthy_text(doc, "completed_bar_revision");
    if ready {
        let (Some(_), Some(through), Some(at)) = (
            completed_bar,
            truthy_text(doc, "completed_through"),
            truthy_text(doc, "completed_at"),
        ) else {
            return Err("ready daily basis requires completed set/date/clock".into());
        };
        if !canonical_date(through) {
            return Err("daily basis completed date must be canonical".into());
        }
        let known = instant(at, "daily basis completed_at")
            .map_err(|_| "daily basis completion must be known by cutoff".to_string())?;
        if known > cutoff {
            return Err("daily basis completion must be known by cutoff".into());
        }
        if days.iter().any(|(day, reason)| {
            *day <= through
                && matches!(
                    *reason,
                    "FORMING" | "PRE_SESSION" | "FUTURE" | "CALENDAR_UNKNOWN"
                )
        }) {
            return Err("daily basis has unproved rows inside completed set".into());
        }
    } else if [
        "completed_bar_revision",
        "completed_through",
        "completed_at",
    ]
    .iter()
    .any(|name| !is_none(doc.get(*name)))
    {
        return Err("not-ready daily basis cannot claim a completed set".into());
    }
    if status != "READY" && !super::truthy(doc.get("blank_reason")) {
        return Err("incomplete daily basis requires reason".into());
    }
    let canonical = Dumps {
        layout: Layout::Compact,
        sort_keys: true,
        non_finite_null: false,
    }
    .text(&PyValue::from(&daily_basis_dict(raw)));
    let digest = hex::encode(Sha256::digest(canonical.as_bytes()));
    Ok(Basis {
        raw,
        market,
        cutoff,
        status,
        included_count: doc.get("included_count").unwrap_or(&Value::Null),
        completed_through: doc.get("completed_through").unwrap_or(&Value::Null),
        expected_bar: completed_bar.unwrap_or(source_bar),
        revision: format!("daily_basis_{}", &digest[..24]),
    })
}

/// Two bases as dataclasses compare them (`to_dict` equality).
fn same_basis(left: Option<&Basis<'_>>, right: Option<&Basis<'_>>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => daily_basis_dict(left.raw) == daily_basis_dict(right.raw),
        _ => false,
    }
}

// ── the reprocessing receipt ───────────────────────────────────────────────────────────────

/// A checked `AnalysisReprocessingReceipt`.
struct Reprocessing<'a> {
    parent_analysis_id: &'a str,
    reprocessed_at: i64,
    basis_revision: &'a str,
    schema_version: &'a str,
}

/// `AnalysisReprocessingReceipt.from_dict` + `__post_init__`.
fn parse_reprocessing(raw: &Map<String, Value>) -> Checked<Reprocessing<'_>> {
    for name in [
        "parent_analysis_id",
        "reprocessed_at",
        "policy_revision",
        "basis_revision",
        "benchmark_status",
        "interpretation",
        "schema_version",
    ] {
        if !raw.contains_key(name) {
            return Err(format!("reprocessing requires {name}"));
        }
    }
    let parent_analysis_id = text_of(raw.get("parent_analysis_id"), "parent_analysis_id")?;
    let policy = text_of(raw.get("policy_revision"), "policy_revision")?;
    let basis_revision = text_of(raw.get("basis_revision"), "basis_revision")?;
    let reprocessed_at = iso(raw.get("reprocessed_at"), "reprocessed_at")?;
    let schema_version = match raw.get("schema_version").and_then(Value::as_str) {
        Some(schema @ ("analysis_reprocessing.v1" | "analysis_reprocessing.v2")) => schema,
        _ => return Err("unsupported analysis reprocessing receipt".into()),
    };
    if raw.get("interpretation").and_then(Value::as_str) != Some("RETROSPECTIVE_CORRECTION")
        || raw.get("benchmark_status").and_then(Value::as_str)
            != Some("NOT_REPROCESSED_NO_PIT_RECEIPT")
    {
        return Err("unsupported analysis reprocessing receipt".into());
    }
    if schema_version == "analysis_reprocessing.v1" {
        if !is_none(raw.get("parent_document_sha256")) || !is_none(raw.get("corrected_section")) {
            return Err("v1 reprocessing cannot claim source restoration metadata".into());
        }
    } else {
        let parent_sha = raw
            .get("parent_document_sha256")
            .and_then(Value::as_str)
            .filter(|sha| {
                sha.len() == 64 && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            });
        if policy != "sec_dimension_context_restoration.v1"
            || raw.get("corrected_section").and_then(Value::as_str) != Some("us_research")
            || parent_sha.is_none()
        {
            return Err("source restoration requires exact policy/section/parent SHA256".into());
        }
    }
    Ok(Reprocessing {
        parent_analysis_id,
        reprocessed_at,
        basis_revision,
        schema_version,
    })
}

// ── the document ───────────────────────────────────────────────────────────────────────────

/// `parse_company_analysis(doc)` succeeds — the checks listed in the module documentation.
///
/// # Errors
///
/// The first contract violation, in the Python's words.
pub fn check(doc: &Value) -> std::result::Result<(), Refusal> {
    let Some(raw) = doc.as_object() else {
        return Err("company analysis must be an object".into());
    };
    let evidence = parse_evidence(raw.get("evidence"))?;
    let reprocessing = object_or(raw, "reprocessing", "reprocessing must be an object")?
        .map(parse_reprocessing)
        .transpose()?;
    let (symbol, market) = parse_identity(raw.get("identity"))?;
    let business_facts = array(raw, "business_facts")?;
    let periods = array(raw, "financial_periods")?;
    let disclosures = array(raw, "disclosures")?;
    let news = array(raw, "news")?;
    let missing = array(raw, "missing_capabilities")?;
    for (rows, message) in [
        (business_facts, "business fact must be an object"),
        (periods, "financial period must be an object"),
        (disclosures, "disclosure must be an object"),
        (news, "news fact must be an object"),
    ] {
        if rows.iter().any(|row| !row.is_object()) {
            return Err(message.into());
        }
    }
    let mut sections: HashMap<&str, &Map<String, Value>> = HashMap::new();
    for (name, label) in OBJECT_SECTIONS {
        if let Some(section) = object_or(raw, name, &format!("{label} must be an object"))? {
            sections.insert(name, section);
        }
    }
    let section_of = |name: &str| sections.get(name).copied();
    let snapshot = section_of("market_snapshot");
    let technicals = section_of("technicals");
    // In the parse's order: the market snapshot (its basis, then its basis rules), then technicals.
    let market_basis = snapshot
        .and_then(|s| s.get("daily_basis").filter(|b| !b.is_null()))
        .map(parse_daily_basis)
        .transpose()?;
    if let (Some(snapshot), Some(basis)) = (snapshot, market_basis.as_ref()) {
        // `MarketSnapshot.__post_init__`'s basis rules.
        let price_at = iso(snapshot.get("price_as_of"), "price_as_of")?;
        if text_of(snapshot.get("bar_revision"), "bar_revision")? != basis.expected_bar {
            return Err("market bar revision differs from daily analysis basis".into());
        }
        if basis.cutoff > price_at {
            return Err("market daily basis is after price snapshot cutoff".into());
        }
    }
    let technical_basis = technicals
        .and_then(|t| t.get("daily_basis").filter(|b| !b.is_null()))
        .map(parse_daily_basis)
        .transpose()?;
    if let (Some(technicals), Some(basis)) = (technicals, technical_basis.as_ref()) {
        // `TechnicalSnapshot.__post_init__`'s basis rules.
        let as_of = iso(technicals.get("as_of"), "technical as_of")?;
        let bar = text_of(technicals.get("bar_revision"), "technical bar_revision")?;
        let completed = basis
            .raw
            .get("completed_bar_revision")
            .and_then(Value::as_str);
        if basis.status == "NOT_READY"
            || completed != Some(bar)
            || Some(basis.included_count) != technicals.get("bar_count")
        {
            return Err("technicals differ from completed daily basis".into());
        }
        if basis.cutoff > as_of {
            return Err("technical daily basis is after technical cutoff".into());
        }
    }

    // `CompanyAnalysis.__post_init__`.
    let analysis_id = text_of(raw.get("analysis_id"), "analysis_id")?;
    text_of(raw.get("revision"), "revision")?;
    let pit_text = text_of(raw.get("pit_cutoff"), "pit_cutoff")?;
    let pit_cutoff = instant(pit_text, "pit_cutoff")?;
    if symbol != evidence.symbol || market != evidence.market {
        return Err("identity must match instrument evidence".into());
    }
    if pit_text != evidence.pit_cutoff {
        return Err("pit_cutoff must match instrument evidence".into());
    }
    if raw.get("schema_version").and_then(Value::as_str) != Some(SCHEMA_VERSION) {
        return Err("unsupported company analysis schema".into());
    }
    let us_research = section_of("us_research");
    if let Some(receipt) = &reprocessing {
        if receipt.parent_analysis_id == analysis_id || receipt.reprocessed_at < pit_cutoff {
            return Err("reprocessing must preserve a distinct prior analysis and clock".into());
        }
        if receipt.schema_version == "analysis_reprocessing.v2" {
            let source = us_research
                .and_then(|u| u.get("source_revision"))
                .and_then(Value::as_str);
            if source != Some(receipt.basis_revision) {
                return Err("source restoration basis differs from US research".into());
            }
        } else if market_basis
            .as_ref()
            .is_none_or(|basis| basis.revision != receipt.basis_revision)
        {
            return Err("reprocessing basis differs from market basis".into());
        }
    }
    let labels: Vec<&Value> = periods
        .iter()
        .map(|period| period.get("period").unwrap_or(&Value::Null))
        .collect();
    for (i, label) in labels.iter().enumerate() {
        if labels[..i].contains(label) {
            return Err("financial periods must be unique".into());
        }
    }
    let mut capabilities: HashSet<&str> = HashSet::new();
    for item in missing {
        match item {
            Value::String(text) if !py_strip(text).is_empty() => {
                if !capabilities.insert(text) {
                    return Err("missing_capabilities must be unique".into());
                }
            }
            _ => return Err("missing_capabilities must contain non-empty strings".into()),
        }
    }

    let pins = Pins::new(&evidence);
    for fact in business_facts {
        pins.require(fact.get("source_revision"), &["business"], "business fact")?;
    }
    for period in periods {
        pins.require(
            period.get("source_revision"),
            &["fundamentals"],
            "financial period",
        )?;
    }
    for disclosure in disclosures {
        pins.require(
            disclosure.get("source_revision"),
            &["disclosures"],
            "disclosure",
        )?;
    }
    if let Some(snapshot) = snapshot {
        pins.require(snapshot.get("bar_revision"), PRICE, "market snapshot")?;
        if !is_none(snapshot.get("intraday_bar_revision")) {
            pins.require(
                snapshot.get("intraday_bar_revision"),
                PRICE,
                "market snapshot intraday bars",
            )?;
        }
        match snapshot.get("intraday_bar_revisions") {
            None | Some(Value::Null) => {}
            Some(Value::Object(by_interval)) => {
                for revision in by_interval.values() {
                    pins.require(Some(revision), PRICE, "market snapshot intraday bars")?;
                }
            }
            Some(_) => return Err("intraday_bar_revisions must be an object".into()),
        }
    }
    if let Some(supply) = section_of("supply_snapshot") {
        pins.require(
            supply.get("source_revision"),
            &["ownership"],
            "supply snapshot",
        )?;
    }
    if let Some(short) = section_of("short_interest") {
        pins.require(short.get("source_revision"), &["short"], "short interest")?;
    }
    if let Some(valuation) = section_of("valuation") {
        match valuation.get("input_receipt").filter(|r| !r.is_null()) {
            Some(receipt) => {
                let value: Option<Value> = receipt
                    .get("source_utf8")
                    .and_then(Value::as_str)
                    .and_then(|text| serde_json::from_str(text).ok());
                let Some(value) = value.filter(Value::is_object) else {
                    return Err("invalid valuation input receipt JSON".into());
                };
                if value.get("market").and_then(Value::as_str) != Some(market)
                    || value.get("instrument_id").and_then(Value::as_str) != Some(symbol)
                {
                    return Err("valuation input receipt belongs to another instrument".into());
                }
            }
            None => {
                pins.require(valuation.get("price_revision"), PRICE, "valuation price")?;
                pins.require(
                    valuation.get("fundamentals_revision"),
                    &["fundamentals"],
                    "valuation fundamentals",
                )?;
            }
        }
    }
    if let Some(technicals) = technicals {
        pins.require(technicals.get("bar_revision"), PRICE, "technicals price")?;
        if technical_basis.is_some()
            && (snapshot.is_none() || !same_basis(market_basis.as_ref(), technical_basis.as_ref()))
        {
            return Err("technical completed basis requires matching market receipt".into());
        }
    }
    if let Some(basis) = market_basis.as_ref() {
        if basis.market != market || basis.cutoff > pit_cutoff {
            return Err("daily analysis basis market/cutoff mismatch".into());
        }
        for name in ["source_bar_revision", "calendar_revision"] {
            pins.require(basis.raw.get(name), PRICE, "daily analysis basis")?;
        }
        pins.require(
            Some(&Value::String(basis.revision.clone())),
            PRICE,
            "daily analysis basis",
        )?;
        if technicals.is_some() && !same_basis(technical_basis.as_ref(), Some(basis)) {
            return Err("market and technical daily analysis bases differ".into());
        }
    }
    if let Some(source) = snapshot.and_then(|s| s.get("candidate_source").filter(|c| !c.is_null()))
    {
        if !source.is_object() {
            return Err("candidate source must be an object".into());
        }
        for name in ["input_revision", "candidate_id", "scan_run_id"] {
            pins.require(source.get(name), PRICE, "candidate analysis source")?;
        }
    }
    for (name, pinned, payload) in [
        ("consensus", "consensus", "consensus"),
        ("investor_flow", "investor_flow", "investor flow"),
        ("short_flow", "short_flow", "short flow"),
    ] {
        if let Some(section) = section_of(name) {
            pins.require(section.get("source_revision"), &[pinned], payload)?;
        }
    }
    if let Some(piotroski) = section_of("piotroski") {
        piotroski_pair(&pins, piotroski, periods)?;
    }
    for (name, pinned, payload) in [
        ("governance", "governance", "governance"),
        ("credit_balance", "credit_balance", "credit balance"),
        (
            "institutional_ownership",
            "institutional_ownership",
            "institutional ownership",
        ),
        ("upcoming_earnings", "earnings_event", "upcoming earnings"),
    ] {
        if let Some(section) = section_of(name) {
            pins.require(section.get("source_revision"), &[pinned], payload)?;
        }
    }
    if let Some(research) = us_research {
        if market != "US" {
            return Err("us_research is valid only for US instruments".into());
        }
        pins.require(
            research.get("source_revision"),
            &["us_research"],
            "US research snapshot",
        )?;
        let components = match research.get("components") {
            None => &[][..],
            Some(Value::Array(items)) => items.as_slice(),
            Some(_) => return Err("us_research.components must be an array".into()),
        };
        for component in components {
            let health = component.get("health").and_then(Value::as_str);
            if matches!(health, Some("LIVE" | "STALE")) && !is_none(component.get("revision")) {
                let key = component
                    .get("key")
                    .and_then(Value::as_str)
                    .unwrap_or("None");
                pins.require(
                    component.get("revision"),
                    &["us_research"],
                    &format!("US research component {key}"),
                )?;
            }
        }
    }
    if let Some(derived) = section_of("derived_metrics") {
        if let Some(basis) = market_basis.as_ref() {
            let bar = derived.get("bar_revision").and_then(Value::as_str);
            let drawdown = derived.get("drawdown").filter(|d| !d.is_null());
            let differs = bar != Some(basis.expected_bar)
                || drawdown.is_some_and(|drawdown| {
                    basis.status == "NOT_READY"
                        || drawdown.get("lookback_bars") != Some(basis.included_count)
                        || drawdown.get("window_end_date").unwrap_or(&Value::Null)
                            != basis.completed_through
                });
            if differs {
                return Err("derived metrics differ from completed daily basis".into());
            }
        }
        pins.require(
            derived.get("source_revision"),
            &["derived_metrics"],
            "derived metrics",
        )?;
        pins.require(derived.get("bar_revision"), PRICE, "derived metrics bars")?;
    }
    for item in news {
        pins.require(item.get("source_revision"), &["news"], "news fact")?;
    }
    Ok(())
}

/// The Piotroski pins and, with a prior revision, its original annual pair and period basis.
fn piotroski_pair(
    pins: &Pins<'_>,
    piotroski: &Map<String, Value>,
    periods: &[Value],
) -> Checked<()> {
    pins.require(
        piotroski.get("fundamentals_revision"),
        &["fundamentals"],
        "piotroski",
    )?;
    if is_none(piotroski.get("prior_fundamentals_revision")) {
        return Ok(());
    }
    pins.require(
        piotroski.get("prior_fundamentals_revision"),
        &["fundamentals"],
        "piotroski prior",
    )?;
    let mut receipts = 0usize;
    for (label, pin) in [
        ("current_period", "fundamentals_revision"),
        ("prior_period", "prior_fundamentals_revision"),
    ] {
        let (label, pin) = (piotroski.get(label), piotroski.get(pin));
        let matches: Vec<&Value> = periods
            .iter()
            .filter(|period| {
                period.get("period") == label
                    && period.get("source_revision") == pin
                    && period.get("period_type").and_then(Value::as_str) == Some("ANNUAL")
            })
            .collect();
        let [only] = matches.as_slice() else {
            return Err("piotroski original annual pair is not preserved".into());
        };
        receipts += usize::from(!is_none(only.get("flow_receipt")));
    }
    let expected = match receipts {
        2 => "REPORTED_ACCOUNT_DURATIONS",
        1 => "PARTIAL_ACCOUNT_DURATIONS",
        _ => "LEGACY_UNVERIFIED_ACCOUNT_PERIODS",
    };
    if piotroski.get("period_basis").and_then(Value::as_str) != Some(expected) {
        return Err("piotroski basis differs from original annual pair".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn document() -> Value {
        json!({
            "schema_version": "company_analysis.v1",
            "analysis_id": "a1", "revision": "r1", "pit_cutoff": "2026-10-14T06:30:00+00:00",
            "evidence": {
                "schema_version": "instrument_evidence.v1", "evidence_set_id": "e1",
                "symbol": "005930", "market": "KR", "pit_cutoff": "2026-10-14T06:30:00+00:00",
                "sections": [
                    {"source": "dart", "section": "fundamentals", "revision": "f1",
                     "as_of": "2026-10-14T06:00:00+00:00", "health": "LIVE"},
                    {"source": "kis", "section": "price_bars", "revision": "bars1",
                     "member_revisions": ["bars0"], "as_of": "2026-10-14T06:00:00+00:00",
                     "health": "STALE"},
                ],
            },
            "identity": {"symbol": "005930", "market": "KR", "name": "삼성전자"},
            "business_facts": [], "disclosures": [], "news": [], "missing_capabilities": [],
            "financial_periods": [{"period": "2025FY", "period_type": "ANNUAL", "fiscal_year": 2025,
                                   "fiscal_quarter": null, "statement_scope": "CONSOLIDATED",
                                   "currency": "KRW", "unit": 1, "source_revision": "f1",
                                   "coverage": 1.0, "proxy_fields": []}],
            "market_snapshot": {"price": 1.0, "price_as_of": "2026-10-14T06:00:00+00:00",
                                "bar_revision": "bars0"},
        })
    }

    // Every case below gave the same outcome and message from CPython's `parse_company_analysis`
    // (2026-10-18, this tree).
    #[test]
    fn a_pinned_document_passes() {
        assert_eq!(check(&document()), Ok(()));
    }

    #[test]
    fn an_unpinned_revision_or_a_broken_identity_is_refused() {
        let mut doc = document();
        doc["financial_periods"][0]["source_revision"] = json!("f2");
        assert_eq!(
            check(&doc),
            Err("financial period revision is not pinned by usable evidence".into())
        );
        let mut doc = document();
        doc["identity"]["symbol"] = json!("000660");
        assert_eq!(
            check(&doc),
            Err("identity must match instrument evidence".into())
        );
        let mut doc = document();
        doc["evidence"]["sections"][1]["health"] = json!("BROKEN");
        assert_eq!(
            check(&doc),
            Err("BROKEN source evidence requires blank_reason or error_code".into())
        );
        let mut doc = document();
        doc.as_object_mut().unwrap().remove("news");
        assert_eq!(check(&doc), Err("news must be an array".into()));
        let mut doc = document();
        doc["pit_cutoff"] = json!("2026-10-14T06:30:00");
        assert_eq!(check(&doc), Err("pit_cutoff must include timezone".into()));
    }

    #[test]
    fn the_basis_revision_is_the_python_hash() {
        // `DailyAnalysisBasis(...).revision` — computed in CPython 3.12 for this exact basis.
        let basis = json!({
            "market": "KR", "cutoff": "2026-10-14T06:30:00+00:00", "source_bar_revision": "bars0",
            "completed_bar_revision": "bars1", "calendar_revision": "cal1", "calendar_source": "XKRX",
            "completed_through": "2026-10-13", "completed_at": "2026-10-13T06:30:00+00:00",
            "included_count": 250, "exclusions": [{"date": "2026-10-14", "reason": "FORMING"}],
            "status": "READY",
        });
        let checked = parse_daily_basis(&basis).expect("a valid basis");
        assert_eq!(checked.expected_bar, "bars1");
        assert_eq!(checked.revision, "daily_basis_dcc2c85c13b2e3f2c65e194d");
        let mut late = basis.clone();
        late["completed_at"] = json!("2026-10-14T07:00:00+00:00");
        assert_eq!(
            parse_daily_basis(&late).err(),
            Some("daily basis completion must be known by cutoff".into())
        );
    }
}
