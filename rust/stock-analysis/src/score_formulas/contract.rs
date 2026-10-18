//! The `company_analysis.v1` contract a score document rests on — `parse_company_analysis`
//! (`stockbot/shared/contracts/company_analysis.py`, which stays: the producers build documents
//! through it) ported rule for rule, so a document the Python refuses is refused here, with the
//! Python's words where the refusal is a `CompanyAnalysisContractError`. A refusal is that
//! document's failure, logged and counted like any other (`score_formulas::batch`, "계산 불가").
//!
//! The order is the parse's: the evidence, the US research snapshot, then the analysis's fields as
//! the `CompanyAnalysis(...)` call evaluates them (each section's `from_dict` — the checks before its
//! constructor, its nested receipts, its `__post_init__`), then `CompanyAnalysis.__post_init__`
//! (identity ↔ evidence, the reprocessing receipt, unique periods and capabilities, every evidence
//! pin, the valuation receipt's instrument, the daily-basis agreements, the Piotroski original pair,
//! `us_research` being US-only). A refusal carries the Python exception's class ([`check_class`]):
//! the text of a `CompanyAnalysisContractError` and of a daily basis's `ValueError` is the Python's;
//! a `TypeError` that escapes the parse (an unhashable value in a set test, a value without a
//! length) is named in other words, but the one the flow receipt folds into its refusal keeps the
//! Python's text (`invalid financial flow receipt: unhashable type: 'list'`, `… fromisoformat:
//! argument must be str`).
//!
//! * [`evidence`] — `parse_instrument_evidence` (its own messages, re-raised as the analysis's);
//! * [`basis`] — `DailyAnalysisBasis`, `AnalysisReprocessingReceipt`;
//! * [`periods`] — `FinancialPeriod`, `FinancialFlowReceipt`, `CashFlowDerivation` / `CashFlowInput`;
//! * [`filings`] — `AnalysisFact`, `DisclosureFact` / `FilingFinding` / `FilingDigest`, `NewsFact`;
//! * [`market`] — `MarketSnapshot` / `CandidateAnalysisSource`, `SupplySnapshot`,
//!   `ShortInterestSnapshot`, `TechnicalSnapshot`;
//! * [`valuation`] — `ValuationSnapshot` / `ValuationInputReceipt`;
//! * [`derived`] — `DerivedMetrics` (drawdown, preferred spread, market cap), `PiotroskiSnapshot`;
//! * [`flows`] — consensus, investor flow, short flow, credit balance;
//! * [`ownership`] — governance events, institutional ownership, upcoming earnings;
//! * [`us_research`] — `UsResearchSnapshot` and its `XbrlDimensionEvidence`;
//! * [`py`] — the Python the checks run on.
//!
//! Known differences, none reachable by a document the producers write: `datetime.fromisoformat`
//! and `strptime` are read for the forms the producers write (no ISO week instants, no non-ASCII
//! digits); an integer beyond `u64` arrives as a float; a section's dict iterates in key order where
//! the Python iterates a stored dict in document order (the first of two refusals inside one dict can
//! differ — never whether the document is refused).

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

mod basis;
mod derived;
mod evidence;
mod filings;
mod flows;
mod market;
mod ownership;
mod periods;
mod py;
mod us_research;
mod valuation;

use basis::{Basis, parse_reprocessing, same_basis};
use evidence::{Evidence, MARKETS, parse_evidence};
use periods::Period;
use py::{
    Py, any_blank, array, ca, in_text_set, is_none, iso, nonblank, object, optional_text, positive,
    py_eq, repr, strptime_date, text,
};

/// A contract refusal: the Python exception's message.
pub type Refusal = String;

/// `COMPANY_ANALYSIS_SCHEMA_VERSION`.
pub const SCHEMA_VERSION: &str = "company_analysis.v1";
/// The sections a price pin may name.
const PRICE: &[&str] = &["price_supply", "price_bars"];

// ── identity ───────────────────────────────────────────────────────────────────────────────

/// `CompanyIdentity.from_dict` + `__post_init__`; `(symbol, market)`.
fn parse_identity(raw: Option<&Value>) -> Py<(&str, &str)> {
    let doc = object(raw, "identity must be an object")?;
    let symbol = text(doc.get("symbol"), "symbol")?;
    if !in_text_set(doc.get("market"), &MARKETS)? {
        return Err(ca(format!(
            "unsupported market: {}",
            repr(doc.get("market"))
        )));
    }
    let market = doc
        .get("market")
        .and_then(Value::as_str)
        .unwrap_or_default();
    text(doc.get("name"), "name")?;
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
    positive(doc.get("market_cap_krw"), "market_cap_krw")?;
    positive(doc.get("market_cap_usd"), "market_cap_usd")?;
    if !is_none(doc.get("established_date")) {
        // `strptime(_text(...))` inside `try ... except ValueError`: the `_text` refusal is caught too.
        let format = || ca("established_date must be YYYY-MM-DD");
        let established = nonblank(doc.get("established_date")).ok_or_else(format)?;
        let day = strptime_date(established).ok_or_else(format)?;
        if day.format("%Y-%m-%d").to_string() != established {
            return Err(ca("established_date must be canonical"));
        }
    }
    if !is_none(doc.get("fiscal_month"))
        && !py::strict_int(doc.get("fiscal_month")).is_some_and(|month| (1..=12).contains(&month))
    {
        return Err(ca("fiscal_month must be 1..12"));
    }
    for name in ["homepage_url", "ir_url"] {
        if is_none(doc.get(name)) {
            continue;
        }
        if !filings::http(text(doc.get(name), name)?) {
            return Err(ca(format!("{name} must be HTTP(S)")));
        }
    }
    Ok((symbol, market))
}

// ── the pins ───────────────────────────────────────────────────────────────────────────────

/// The revisions `LIVE` / `STALE` evidence pins, by section (`usable_revisions`).
struct Pins<'a> {
    usable: HashMap<&'a str, HashSet<&'a str>>,
}

impl<'a> Pins<'a> {
    fn new(evidence: &'a Evidence<'a>) -> Pins<'a> {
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
            entry.extend(item.members.iter().map(String::as_str));
        }
        Pins { usable }
    }

    /// `_require_revision(revision, sections, payload)` of a checked revision text.
    fn require(&self, revision: &str, sections: &[&str], payload: &str) -> Py<()> {
        if sections.iter().any(|section| {
            self.usable
                .get(*section)
                .is_some_and(|pins| pins.contains(revision))
        }) {
            Ok(())
        } else {
            Err(ca(format!(
                "{payload} revision is not pinned by usable evidence"
            )))
        }
    }

    /// [`Pins::require`] of a stored revision value (a checked `str`).
    fn require_value(&self, revision: &Value, sections: &[&str], payload: &str) -> Py<()> {
        self.require(revision.as_str().unwrap_or_default(), sections, payload)
    }
}

// ── the document ───────────────────────────────────────────────────────────────────────────

/// `raw.get(name)` when it is not `None`.
fn present<'a>(raw: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
    raw.get(name).filter(|v| !v.is_null())
}

/// `parse_company_analysis(doc)` succeeds — the checks listed in the module documentation.
///
/// # Errors
///
/// The first contract violation, in the Python's words.
pub fn check(doc: &Value) -> std::result::Result<(), Refusal> {
    check_class(doc).map_err(|(_, why)| why)
}

/// [`check`] with the Python exception class of the refusal: `CompanyAnalysisContractError`,
/// `ValueError` (the daily basis's own) or `TypeError` (also standing for the `AttributeError` /
/// `KeyError` a value of the wrong type raises — none of them is a `ValueError`).
///
/// # Errors
///
/// The first contract violation: its class and its text.
pub fn check_class(doc: &Value) -> std::result::Result<(), (&'static str, Refusal)> {
    parse(doc).map_err(|fail| (fail.class(), fail.message().to_string()))
}

fn parse(doc: &Value) -> Py<()> {
    let Some(raw) = doc.as_object() else {
        return Err(ca("company analysis must be an object"));
    };
    let evidence = parse_evidence(raw.get("evidence"))?;
    let us_research = match present(raw, "us_research") {
        Some(found) => Some(us_research::us_research(found)?),
        None => None,
    };
    // `CompanyAnalysis(...)`'s arguments, in order.
    let reprocessing = match present(raw, "reprocessing") {
        Some(found) => Some(parse_reprocessing(object(
            Some(found),
            "reprocessing must be an object",
        )?)?),
        None => None,
    };
    let (symbol, market) = parse_identity(raw.get("identity"))?;
    let business_facts = array(raw, "business_facts")?
        .iter()
        .map(filings::business_fact)
        .collect::<Py<Vec<_>>>()?;
    let periods = array(raw, "financial_periods")?
        .iter()
        .map(periods::parse_period)
        .collect::<Py<Vec<_>>>()?;
    let disclosures = array(raw, "disclosures")?
        .iter()
        .map(filings::disclosure)
        .collect::<Py<Vec<_>>>()?;
    let snapshot = match present(raw, "market_snapshot") {
        Some(found) => Some(market::market_snapshot(found)?),
        None => None,
    };
    let supply = present(raw, "supply_snapshot")
        .map(market::supply_snapshot)
        .transpose()?;
    let short = present(raw, "short_interest")
        .map(market::short_interest)
        .transpose()?;
    let news = array(raw, "news")?
        .iter()
        .map(filings::news_fact)
        .collect::<Py<Vec<_>>>()?;
    let valuation = present(raw, "valuation")
        .map(valuation::valuation)
        .transpose()?;
    let technicals = present(raw, "technicals")
        .map(market::technicals)
        .transpose()?;
    let consensus = present(raw, "consensus")
        .map(flows::consensus)
        .transpose()?;
    let investor_flow = present(raw, "investor_flow")
        .map(flows::investor_flow)
        .transpose()?;
    let short_flow = present(raw, "short_flow")
        .map(flows::short_flow)
        .transpose()?;
    let derived = present(raw, "derived_metrics")
        .map(derived::derived_metrics)
        .transpose()?;
    let piotroski = present(raw, "piotroski")
        .map(derived::piotroski)
        .transpose()?;
    let governance = present(raw, "governance")
        .map(ownership::governance)
        .transpose()?;
    let credit = present(raw, "credit_balance")
        .map(flows::credit_balance)
        .transpose()?;
    let institutional = present(raw, "institutional_ownership")
        .map(ownership::institutional_ownership)
        .transpose()?;
    let earnings = present(raw, "upcoming_earnings")
        .map(ownership::upcoming_earnings)
        .transpose()?;
    let missing = array(raw, "missing_capabilities")?;

    // `CompanyAnalysis.__post_init__`.
    let analysis_id = text(raw.get("analysis_id"), "analysis_id")?;
    text(raw.get("revision"), "revision")?;
    let pit_cutoff = iso(raw.get("pit_cutoff"), "pit_cutoff")?;
    if symbol != evidence.symbol || market != evidence.market {
        return Err(ca("identity must match instrument evidence"));
    }
    if raw.get("pit_cutoff").and_then(Value::as_str) != Some(evidence.pit_cutoff) {
        return Err(ca("pit_cutoff must match instrument evidence"));
    }
    if raw.get("schema_version").and_then(Value::as_str) != Some(SCHEMA_VERSION) {
        return Err(ca("unsupported company analysis schema"));
    }
    let market_basis: Option<&Basis<'_>> = snapshot.as_ref().and_then(|s| s.daily_basis.as_ref());
    if let Some(receipt) = &reprocessing {
        if receipt.parent_analysis_id == analysis_id || receipt.reprocessed_at < pit_cutoff {
            return Err(ca(
                "reprocessing must preserve a distinct prior analysis and clock",
            ));
        }
        if receipt.schema_version == "analysis_reprocessing.v2" {
            if us_research
                .as_ref()
                .is_none_or(|research| research.source_revision != receipt.basis_revision)
            {
                return Err(ca("source restoration basis differs from US research"));
            }
        } else if market_basis.is_none_or(|basis| basis.revision != receipt.basis_revision) {
            return Err(ca("reprocessing basis differs from market basis"));
        }
    }
    for (i, period) in periods.iter().enumerate() {
        if periods[..i].iter().any(|seen| seen.period == period.period) {
            return Err(ca("financial periods must be unique"));
        }
    }
    if any_blank(missing) {
        return Err(ca("missing_capabilities must contain non-empty strings"));
    }
    if missing
        .iter()
        .enumerate()
        .any(|(i, item)| missing[..i].contains(item))
    {
        return Err(ca("missing_capabilities must be unique"));
    }

    let pins = Pins::new(&evidence);
    for revision in &business_facts {
        pins.require(revision, &["business"], "business fact")?;
    }
    for period in &periods {
        pins.require(
            period.source_revision,
            &["fundamentals"],
            "financial period",
        )?;
    }
    for revision in &disclosures {
        pins.require(revision, &["disclosures"], "disclosure")?;
    }
    if let Some(snapshot) = &snapshot {
        pins.require(snapshot.bar_revision, PRICE, "market snapshot")?;
        if let Some(intraday) = snapshot.intraday_bar_revision {
            pins.require(intraday, PRICE, "market snapshot intraday bars")?;
        }
        for revision in &snapshot.intraday_pins {
            pins.require(revision, PRICE, "market snapshot intraday bars")?;
        }
    }
    if let Some(revision) = supply {
        pins.require(revision, &["ownership"], "supply snapshot")?;
    }
    if let Some(revision) = short {
        pins.require(revision, &["short"], "short interest")?;
    }
    if let Some(valuation) = &valuation {
        match &valuation.receipt {
            Some(receipt) => {
                if receipt.get("market").and_then(Value::as_str) != Some(market)
                    || receipt.get("instrument_id").and_then(Value::as_str) != Some(symbol)
                {
                    return Err(ca("valuation input receipt belongs to another instrument"));
                }
            }
            None => {
                pins.require_value(valuation.price_revision, PRICE, "valuation price")?;
                pins.require_value(
                    valuation.fundamentals_revision,
                    &["fundamentals"],
                    "valuation fundamentals",
                )?;
            }
        }
    }
    let technical_basis = technicals.as_ref().and_then(|t| t.daily_basis.as_ref());
    if let Some(technicals) = &technicals {
        pins.require(technicals.bar_revision, PRICE, "technicals price")?;
        if technical_basis.is_some()
            && (snapshot.is_none() || !same_basis(market_basis, technical_basis))
        {
            return Err(ca(
                "technical completed basis requires matching market receipt",
            ));
        }
    }
    if let Some(basis) = market_basis {
        if basis.market != market || basis.cutoff > pit_cutoff {
            return Err(ca("daily analysis basis market/cutoff mismatch"));
        }
        for name in ["source_bar_revision", "calendar_revision"] {
            pins.require_value(
                basis.raw.get(name).unwrap_or(&Value::Null),
                PRICE,
                "daily analysis basis",
            )?;
        }
        pins.require(&basis.revision, PRICE, "daily analysis basis")?;
        if technicals.is_some() && !same_basis(technical_basis, Some(basis)) {
            return Err(ca("market and technical daily analysis bases differ"));
        }
    }
    if let Some(source) = snapshot.as_ref().and_then(|s| s.candidate.as_ref()) {
        for pin in [
            source.input_revision,
            source.candidate_id,
            source.scan_run_id,
        ] {
            pins.require(pin, PRICE, "candidate analysis source")?;
        }
    }
    if let Some(revision) = consensus {
        pins.require(revision, &["consensus"], "consensus")?;
    }
    if let Some(revision) = investor_flow {
        pins.require(revision, &["investor_flow"], "investor flow")?;
    }
    if let Some(revision) = short_flow {
        pins.require(revision, &["short_flow"], "short flow")?;
    }
    if let Some(piotroski) = piotroski {
        piotroski_pair(&pins, piotroski, &periods)?;
    }
    if let Some(revision) = governance {
        pins.require(revision, &["governance"], "governance")?;
    }
    if let Some(revision) = credit {
        pins.require(revision, &["credit_balance"], "credit balance")?;
    }
    if let Some(revision) = institutional {
        pins.require(
            revision,
            &["institutional_ownership"],
            "institutional ownership",
        )?;
    }
    if let Some(revision) = earnings {
        pins.require(revision, &["earnings_event"], "upcoming earnings")?;
    }
    if let Some(research) = &us_research {
        if market != "US" {
            return Err(ca("us_research is valid only for US instruments"));
        }
        pins.require(
            research.source_revision,
            &["us_research"],
            "US research snapshot",
        )?;
        for component in &research.components {
            if let (true, Some(revision)) = (
                matches!(component.health, "LIVE" | "STALE"),
                component.revision,
            ) {
                pins.require(
                    revision,
                    &["us_research"],
                    &format!("US research component {}", component.key),
                )?;
            }
        }
    }
    if let Some(derived) = &derived {
        if let Some(basis) = market_basis {
            let differs = !py_eq(
                Some(&Value::String(derived.bar_revision.to_string())),
                Some(basis.expected_bar),
            ) || derived.drawdown.is_some_and(|drawdown| {
                basis.status == "NOT_READY"
                    || !py_eq(drawdown.get("lookback_bars"), Some(basis.included_count))
                    || !py_eq(
                        drawdown.get("window_end_date"),
                        Some(basis.completed_through),
                    )
            });
            if differs {
                return Err(ca("derived metrics differ from completed daily basis"));
            }
        }
        pins.require(
            derived.source_revision,
            &["derived_metrics"],
            "derived metrics",
        )?;
        pins.require(derived.bar_revision, PRICE, "derived metrics bars")?;
    }
    for revision in &news {
        pins.require(revision, &["news"], "news fact")?;
    }
    Ok(())
}

/// The Piotroski pins and, with a prior revision, its original annual pair and period basis.
fn piotroski_pair(
    pins: &Pins<'_>,
    piotroski: &Map<String, Value>,
    periods: &[Period<'_>],
) -> Py<()> {
    pins.require_value(
        piotroski
            .get("fundamentals_revision")
            .unwrap_or(&Value::Null),
        &["fundamentals"],
        "piotroski",
    )?;
    let Some(prior) = present(piotroski, "prior_fundamentals_revision") else {
        return Ok(());
    };
    pins.require_value(prior, &["fundamentals"], "piotroski prior")?;
    let mut receipts = 0usize;
    for (label, pin) in [
        ("current_period", "fundamentals_revision"),
        ("prior_period", "prior_fundamentals_revision"),
    ] {
        let (label, pin) = (piotroski.get(label), piotroski.get(pin));
        let matches: Vec<&Period<'_>> = periods
            .iter()
            .filter(|period| {
                label.and_then(Value::as_str) == Some(period.period)
                    && pin.and_then(Value::as_str) == Some(period.source_revision)
                    && period.period_type == "ANNUAL"
            })
            .collect();
        let [only] = matches.as_slice() else {
            return Err(ca("piotroski original annual pair is not preserved"));
        };
        receipts += usize::from(only.has_flow_receipt);
    }
    let expected = match receipts {
        2 => "REPORTED_ACCOUNT_DURATIONS",
        1 => "PARTIAL_ACCOUNT_DURATIONS",
        _ => "LEGACY_UNVERIFIED_ACCOUNT_PERIODS",
    };
    if piotroski.get("period_basis").and_then(Value::as_str) != Some(expected) {
        return Err(ca("piotroski basis differs from original annual pair"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::py::Fail;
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
        let mut doc = document();
        doc["evidence"]["pit_cutoff"] = json!("2026-10-14T06:30:00");
        assert_eq!(
            check(&doc),
            Err("pit_cutoff must include a timezone".into())
        );
        let mut doc = document();
        doc["identity"]["market"] = json!(["KR"]);
        assert!(matches!(parse(&doc), Err(Fail::Type(_))));
    }
}
