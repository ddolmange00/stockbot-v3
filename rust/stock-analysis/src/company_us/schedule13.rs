//! `governance.major_holders` — the structured Schedule 13D/G filings whose subject is the company
//! (`sec_schedule13.py`: `parse_schedule13_filings`, `parse_schedule13_xml`, the amendment chaining
//! of `SecSchedule13Client.fetch_major_holders`), as pure functions over the filings and their XML.
//!
//! * The filings: `SCHEDULE 13D`, `SCHEDULE 13D/A`, `SCHEDULE 13G`, `SCHEDULE 13G/A` accepted by the
//!   cutoff, the newest [`MAX_FILINGS`] by acceptance, read oldest first.
//! * One filing's XML ([`parse`]): the root `edgarSubmission`; each field the first element in
//!   document order of its names with text (ElementTree's `.text`: the text before the element's
//!   first child, stripped); the CUSIP only when the filing names exactly one; the event day
//!   `MM/DD/YYYY` or `YYYY-MM-DD`; a number as Python's `float()` reads it.
//! * The chaining ([`chain`]): a filing whose issuer is another company is left out (EDGAR lists a
//!   filer's own holdings in other issuers under its CIK); an amendment (`/A`) takes the fields it
//!   does not state from the filing it amends (its `previousAccessionNumber`, else the one held row
//!   of the same reporter) and replaces it; the held rows of this issuer, newest filed first.
//! * The source: the 13D/G dataset `stock-filings` collects (FINAL-FORM T4.1-A) — until it lands
//!   the governance section states the axis pending ([`super::pending`]).

use quick_xml::Reader;
use quick_xml::events::Event;

use crate::py_compat::{PyDict, PyValue, py_float, py_strip};

/// The forms read.
pub const FORMS: [&str; 4] = [
    "SCHEDULE 13D",
    "SCHEDULE 13D/A",
    "SCHEDULE 13G",
    "SCHEDULE 13G/A",
];
/// Filings read (`max_filings=40`).
pub const MAX_FILINGS: usize = 40;
/// The cause of the axis while the dataset is not collected.
pub const NOT_COLLECTED: &str = "SEC_SCHEDULE13_NOT_COLLECTED";

/// One filing's holding (the Python's `Schedule13Holding`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Holding {
    /// `accession_number`.
    pub accession: String,
    /// `filed_date` (`YYYY-MM-DD`).
    pub filed_date: String,
    /// `form`.
    pub form: String,
    /// `reporter`.
    pub reporter: String,
    /// `issuer_cik`.
    pub issuer_cik: Option<i64>,
    /// `cusip`.
    pub cusip: Option<String>,
    /// `security_title`.
    pub security_title: Option<String>,
    /// `event_date` (`YYYY-MM-DD`).
    pub event_date: Option<String>,
    /// `shares`.
    pub shares: Option<f64>,
    /// `holding_pct`.
    pub holding_pct: Option<f64>,
    /// `previous_accession`.
    pub previous_accession: Option<String>,
    /// `rule`.
    pub rule: Option<String>,
    /// `sole_voting_power`.
    pub sole_voting_power: Option<f64>,
    /// `shared_voting_power`.
    pub shared_voting_power: Option<f64>,
    /// `sole_dispositive_power`.
    pub sole_dispositive_power: Option<f64>,
    /// `shared_dispositive_power`.
    pub shared_dispositive_power: Option<f64>,
}

impl Holding {
    /// `MajorHolderChange.to_dict()` of `to_major_holder()`.
    pub fn to_py(&self) -> PyValue {
        let text = |v: &Option<String>| v.as_deref().map_or(PyValue::Null, PyValue::from);
        let mut d = PyDict::new();
        d.set("filed_date", self.filed_date.as_str());
        d.set("receipt_no", self.accession.as_str());
        d.set("reporter", self.reporter.as_str());
        d.set("report_type", self.form.as_str());
        d.set("shares", PyValue::from(self.shares));
        d.set("shares_change", PyValue::Null);
        d.set("holding_pct", PyValue::from(self.holding_pct));
        d.set("holding_pct_change", PyValue::Null);
        d.set("contract_shares", PyValue::Null);
        d.set("contract_pct", PyValue::Null);
        d.set("reason", PyValue::Null);
        d.set("event_date", text(&self.event_date));
        d.set(
            "issuer_cik",
            self.issuer_cik.map_or(PyValue::Null, PyValue::Int),
        );
        d.set("cusip", text(&self.cusip));
        d.set("security_title", text(&self.security_title));
        d.set("previous_accession", text(&self.previous_accession));
        d.set("rule", text(&self.rule));
        d.set("sole_voting_power", PyValue::from(self.sole_voting_power));
        d.set(
            "shared_voting_power",
            PyValue::from(self.shared_voting_power),
        );
        d.set(
            "sole_dispositive_power",
            PyValue::from(self.sole_dispositive_power),
        );
        d.set(
            "shared_dispositive_power",
            PyValue::from(self.shared_dispositive_power),
        );
        PyValue::Dict(d)
    }
}

/// Every element of `xml` in document order: (local name, ElementTree `.text`); `None` when the
/// reader cannot read it.
fn elements(xml: &str) -> Option<Vec<(String, String)>> {
    let mut reader = Reader::from_str(xml);
    let mut out: Vec<(String, String)> = Vec::new();
    // Open elements: (index in `out`, its text is still being read).
    let mut open: Vec<(usize, bool)> = Vec::new();
    let push_text = |out: &mut Vec<(String, String)>, open: &[(usize, bool)], text: &str| {
        if let Some((at, true)) = open.last() {
            out[*at].1.push_str(text);
        }
    };
    loop {
        match reader.read_event().ok()? {
            Event::Eof => break,
            Event::Start(start) => {
                if let Some(last) = open.last_mut() {
                    last.1 = false;
                }
                out.push((
                    String::from_utf8_lossy(start.local_name().as_ref()).into_owned(),
                    String::new(),
                ));
                open.push((out.len() - 1, true));
            }
            Event::Empty(empty) => {
                if let Some(last) = open.last_mut() {
                    last.1 = false;
                }
                out.push((
                    String::from_utf8_lossy(empty.local_name().as_ref()).into_owned(),
                    String::new(),
                ));
            }
            Event::End(_) => {
                open.pop();
            }
            Event::Text(chunk) => push_text(&mut out, &open, &chunk.decode().ok()?),
            Event::CData(chunk) => push_text(&mut out, &open, &chunk.decode().ok()?),
            Event::GeneralRef(entity) => {
                let text = if let Ok(Some(c)) = entity.resolve_char_ref() {
                    c.to_string()
                } else {
                    let name = entity.decode().ok()?;
                    quick_xml::escape::resolve_xml_entity(&name)?.to_string()
                };
                push_text(&mut out, &open, &text);
            }
            _ => {}
        }
    }
    Some(out)
}

/// `_first_text(root, *names)`: the first element (document order) of `names` with text.
fn first_text<'a>(elements: &'a [(String, String)], names: &[&str]) -> Option<&'a str> {
    elements
        .iter()
        .filter(|(name, _)| names.contains(&name.as_str()))
        .map(|(_, text)| py_strip(text))
        .find(|text| !text.is_empty())
}

/// `_number(value)`: Python's `float()`, finite.
fn number(text: Option<&str>) -> Option<f64> {
    text.and_then(py_float).filter(|v| v.is_finite())
}

/// `_event_date(value)`: `%m/%d/%Y`, else `%Y-%m-%d`.
fn event_date(text: Option<&str>) -> Option<String> {
    let text = text?;
    ["%m/%d/%Y", "%Y-%m-%d"]
        .iter()
        .find_map(|format| chrono::NaiveDate::parse_from_str(text, format).ok())
        .map(|d| d.format("%Y-%m-%d").to_string())
}

/// `parse_schedule13_xml(text, accession_number=…, filed_date=…, form=…)` (module doc).
pub fn parse(xml: &str, accession: &str, filed_date: &str, form: &str) -> Option<Holding> {
    let els = elements(xml)?;
    if els.first().map(|(name, _)| name.as_str()) != Some("edgarSubmission") {
        return None;
    }
    let reporter = first_text(&els, &["reportingPersonName", "filingPersonName"])?;
    let issuer_cik = first_text(&els, &["issuerCik", "issuerCIK"])
        .and_then(|t| t.parse::<i64>().ok())
        .filter(|cik| *cik > 0);
    let mut cusips: Vec<String> = els
        .iter()
        .filter(|(name, _)| {
            matches!(
                name.as_str(),
                "issuerCusipNumber" | "issuerCusip" | "issuerCUSIP"
            )
        })
        .map(|(_, text)| py_strip(text).to_uppercase())
        .filter(|text| !text.is_empty())
        .collect();
    cusips.sort();
    cusips.dedup();
    let text = |names: &[&str]| first_text(&els, names).map(str::to_string);
    Some(Holding {
        accession: accession.to_string(),
        filed_date: filed_date.to_string(),
        form: form.to_string(),
        reporter: reporter.to_string(),
        issuer_cik,
        cusip: (cusips.len() == 1).then(|| cusips.remove(0)),
        security_title: text(&["securitiesClassTitle"]),
        event_date: event_date(first_text(
            &els,
            &["eventDateRequiresFilingThisStatement", "dateOfEvent"],
        )),
        shares: number(first_text(
            &els,
            &[
                "reportingPersonBeneficiallyOwnedAggregateNumberOfShares",
                "amountBeneficiallyOwned",
                "aggregateAmountOwned",
            ],
        )),
        holding_pct: number(first_text(&els, &["classPercent", "percentOfClass"])),
        previous_accession: text(&["previousAccessionNumber"]),
        rule: text(&["designateRulePursuantThisScheduleFiled"]),
        sole_voting_power: number(first_text(
            &els,
            &["soleVotingPower", "solePowerOrDirectToVote"],
        )),
        shared_voting_power: number(first_text(
            &els,
            &["sharedVotingPower", "sharedPowerOrDirectToVote"],
        )),
        sole_dispositive_power: number(first_text(
            &els,
            &["soleDispositivePower", "solePowerOrDirectToDispose"],
        )),
        shared_dispositive_power: number(first_text(
            &els,
            &["sharedDispositivePower", "sharedPowerOrDirectToDispose"],
        )),
    })
}

/// The held rows of `cik` after the chaining (module doc) of `parsed` — each filing's holding,
/// **oldest acceptance first** — newest filed first.
pub fn chain(cik: i64, parsed: Vec<Holding>) -> Vec<Holding> {
    type Key = (String, Option<String>, Option<String>);
    // Python dict semantics: a key set again keeps its place; a popped one goes to the end.
    let mut states: Vec<(Key, Holding)> = Vec::new();
    let mut by_accession: Vec<(String, Holding)> = Vec::new();
    for mut row in parsed {
        if row.issuer_cik.is_some_and(|issuer| issuer != cik) {
            continue;
        }
        let amendment = row.form.ends_with("/A");
        let mut previous: Option<Holding> = by_accession
            .iter()
            .find(|(accession, _)| {
                Some(accession.as_str()) == row.previous_accession.as_deref().or(Some(""))
            })
            .map(|(_, held)| held.clone());
        if previous.is_none() && amendment {
            let same: Vec<&Holding> = states
                .iter()
                .map(|(_, held)| held)
                .filter(|held| held.reporter == row.reporter)
                .collect();
            if same.len() == 1 {
                previous = Some(same[0].clone());
            }
        }
        if let Some(prev) = previous.filter(|_| amendment) {
            macro_rules! inherit {
                ($($field:ident),*) => { $( if row.$field.is_none() { row.$field = prev.$field.clone(); } )* };
            }
            inherit!(
                issuer_cik,
                cusip,
                security_title,
                event_date,
                shares,
                holding_pct,
                rule,
                sole_voting_power,
                shared_voting_power,
                sole_dispositive_power,
                shared_dispositive_power
            );
            let gone: Key = (
                prev.reporter.clone(),
                prev.cusip.clone(),
                prev.security_title.clone(),
            );
            states.retain(|(key, _)| *key != gone);
        }
        let key: Key = (
            row.reporter.clone(),
            row.cusip.clone(),
            row.security_title.clone(),
        );
        match states.iter_mut().find(|(held, _)| *held == key) {
            Some(slot) => slot.1 = row.clone(),
            None => states.push((key, row.clone())),
        }
        match by_accession
            .iter_mut()
            .find(|(accession, _)| *accession == row.accession)
        {
            Some(slot) => slot.1 = row,
            None => by_accession.push((row.accession.clone(), row)),
        }
    }
    let mut out: Vec<Holding> = states
        .into_iter()
        .map(|(_, row)| row)
        .filter(|row| row.issuer_cik == Some(cik))
        .collect();
    // `sorted(..., key=filed_date, reverse=True)`, stable.
    out.sort_by(|a, b| b.filed_date.cmp(&a.filed_date));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xml(reporter: &str, issuer: &str, cusip: &str, shares: &str, previous: &str) -> String {
        format!(
            r#"<?xml version="1.0"?><edgarSubmission xmlns="http://www.sec.gov/edgar/schedule13g">
<headerData><previousAccessionNumber>{previous}</previousAccessionNumber></headerData>
<formData><coverPageHeader><securitiesClassTitle>Common Stock</securitiesClassTitle>
<eventDateRequiresFilingThisStatement>09/30/2026</eventDateRequiresFilingThisStatement>
<issuerInfo><issuerCik>{issuer}</issuerCik><issuerCusips><issuerCusipNumber>{cusip}</issuerCusipNumber></issuerCusips></issuerInfo></coverPageHeader>
<coverPageHeaderReportingPersonDetails><reportingPersonName>{reporter}</reportingPersonName>
<reportingPersonBeneficiallyOwnedAggregateNumberOfShares>{shares}</reportingPersonBeneficiallyOwnedAggregateNumberOfShares>
<classPercent>5.2</classPercent><soleVotingPower>1e3</soleVotingPower></coverPageHeaderReportingPersonDetails></formData></edgarSubmission>"#
        )
    }

    /// The 13G spellings, the one CUSIP upper case, the event day, Python's `float()`.
    #[test]
    fn a_schedule_reads_its_first_texts() {
        let row = parse(
            &xml("VANGUARD GROUP INC", "0000320193", "037833100", "1,000", ""),
            "0000102909-26-000001",
            "2026-10-05",
            "SCHEDULE 13G",
        )
        .expect("a holding");
        assert_eq!(row.reporter, "VANGUARD GROUP INC");
        assert_eq!(row.issuer_cik, Some(320_193));
        assert_eq!(row.cusip.as_deref(), Some("037833100"));
        assert_eq!(row.event_date.as_deref(), Some("2026-09-30"));
        assert_eq!(row.shares, None, "float('1,000') fails");
        assert_eq!(
            (row.holding_pct, row.sole_voting_power),
            (Some(5.2), Some(1_000.0))
        );
        assert_eq!(
            row.previous_accession, None,
            "an empty element states nothing"
        );
        // The Python's `to_major_holder().to_dict()` of the same XML.
        assert_eq!(
            crate::company_us::compact_sorted(&row.to_py()),
            r#"{"contract_pct":null,"contract_shares":null,"cusip":"037833100","event_date":"2026-09-30","filed_date":"2026-10-05","holding_pct":5.2,"holding_pct_change":null,"issuer_cik":320193,"previous_accession":null,"reason":null,"receipt_no":"0000102909-26-000001","report_type":"SCHEDULE 13G","reporter":"VANGUARD GROUP INC","rule":null,"security_title":"Common Stock","shared_dispositive_power":null,"shared_voting_power":null,"shares":null,"shares_change":null,"sole_dispositive_power":null,"sole_voting_power":1000.0}"#
        );
        assert!(parse("<ownershipDocument/>", "a", "2026-10-05", "SCHEDULE 13G").is_none());
        assert!(parse("<edgarSubmission><x>1</x></edgarSubmission>", "a", "d", "f").is_none());
    }

    /// Another issuer's filing is left out; an amendment inherits what it does not state and
    /// replaces the filing it amends; newest filed first.
    #[test]
    fn amendments_chain_to_the_filing_they_amend() {
        let holding = |accession: &str,
                       filed: &str,
                       form: &str,
                       reporter: &str,
                       issuer: Option<i64>,
                       shares: Option<f64>,
                       previous: Option<&str>| Holding {
            accession: accession.into(),
            filed_date: filed.into(),
            form: form.into(),
            reporter: reporter.into(),
            issuer_cik: issuer,
            cusip: issuer.map(|_| "037833100".to_string()),
            security_title: Some("Common Stock".into()),
            shares,
            previous_accession: previous.map(str::to_string),
            ..Holding::default()
        };
        let parsed = vec![
            holding(
                "a1",
                "2026-02-01",
                "SCHEDULE 13G",
                "BLACKROCK",
                Some(320_193),
                Some(100.0),
                None,
            ),
            holding(
                "a2",
                "2026-03-01",
                "SCHEDULE 13G",
                "OTHER CO",
                Some(999),
                Some(5.0),
                None,
            ),
            holding(
                "a3",
                "2026-04-01",
                "SCHEDULE 13G",
                "VANGUARD",
                Some(320_193),
                Some(200.0),
                None,
            ),
            holding(
                "a4",
                "2026-05-01",
                "SCHEDULE 13G/A",
                "BLACKROCK",
                None,
                None,
                Some("a1"),
            ),
        ];
        let held = chain(320_193, parsed);
        let ids: Vec<&str> = held.iter().map(|h| h.accession.as_str()).collect();
        assert_eq!(ids, ["a4", "a3"]);
        assert_eq!(
            (held[0].shares, held[0].issuer_cik),
            (Some(100.0), Some(320_193))
        );
        let text = crate::company_us::compact_sorted(&held[1].to_py());
        assert!(
            text.starts_with(r#"{"contract_pct":null,"contract_shares":null,"cusip":"037833100""#),
            "{text}"
        );
    }
}
