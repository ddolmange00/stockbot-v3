//! `us_research.equity_supply` — `build_equity_supply_component` (`sec_research.py`) over the
//! filer's view ([`super::sec_list::FilerView`]: `sec_filings.v1` and the primary documents of
//! `sec_documents.v1`):
//!
//! * The filings: [`SUPPLY_FORMS`] (S-1, S-1/A, S-3, S-3/A, 424B3, 424B5, 144, 144/A) accepted by
//!   the cutoff, the latest [`SUPPLY_DOCUMENTS`] by acceptance.
//! * Each one a record: the form and the acceptance; a Form 144 `FORM_144_PROPOSED_SALE` with its
//!   XML fields ([`xml_fields`]: units to sell, units outstanding, aggregate market value, the
//!   approximate sale day, the plan adoption day, the seller, the exchange), else
//!   `SEC_OFFERING_FILING`; `ATM_OFFERING` where the document says "at-the-market" / "at the market
//!   offering"; the 10b5-1 mark where a field names a plan adoption or the text says "10b5-1".
//! * Revision `sec_supply_` + sha256 of the CIK and the record ids; coverage 1.0.
//! * A filing whose primary document the dataset lacks keeps its list record (as the Python kept one
//!   whose fetch failed) and the component names the file and the fetcher's cause.

use crate::py_compat::{PyValue, is_py_space, py_float, py_strip};
pub use crate::sec_documents::{SUPPLY_DOCUMENTS, SUPPLY_FORMS};
use crate::sec_filings::WindowRead;

use super::research::{Component, labels, metric, record};
use super::sec_list::{self, FilerView, Filing, list_note};
use super::{Request, revision};

/// The component's key.
pub const KEY: &str = "equity_supply";
/// The record's note (the Python's).
pub const NOTE: &str = "제출·매각예정 고지이며 실제 발행·실제 매도 완료를 뜻하지 않습니다.";
/// The Form 144 fields read: (field, key, label, unit).
pub const FIELDS_144: [(&str, &str, &str, Option<&str>); 7] = [
    (
        "noofunitssold",
        "units_to_be_sold",
        "매각 예정 수량",
        Some("shares"),
    ),
    (
        "noofunitsoutstanding",
        "units_outstanding",
        "발행 주식수",
        Some("shares"),
    ),
    (
        "aggregatemarketvalue",
        "aggregate_market_value",
        "예정 시장가치",
        Some("USD"),
    ),
    ("approxsaledate", "approx_sale_date", "예정 매각일", None),
    (
        "planadoptiondate",
        "plan_adoption_date",
        "10b5-1 채택일",
        None,
    ),
    (
        "nameofpersonforwhoseaccountthesecuritiesaretobesold",
        "seller",
        "매각 예정자",
        None,
    ),
    ("securitiesexchangename", "exchange", "거래소", None),
];

fn tag_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-')
}

/// Python's `re.sub(r"\s+", " ", text)`.
pub fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        if is_py_space(c) {
            if !space {
                out.push(' ');
            }
            space = true;
        } else {
            out.push(c);
            space = false;
        }
    }
    out
}

/// The `<tag …>value</tag>` of `_xml_fields`' pattern at `text[at] == '<'`: (tag, value, the
/// index after the close tag).
fn field_at(text: &str, at: usize) -> Option<(&str, &str, usize)> {
    let rest = &text[at + 1..];
    let tag_len: usize = rest
        .chars()
        .take_while(|c| tag_char(*c))
        .map(char::len_utf8)
        .sum();
    if tag_len == 0 {
        return None;
    }
    let tag = &rest[..tag_len];
    let after = &rest[tag_len..];
    // `(?:\s[^>]*)?>`
    let open_end = if after.starts_with('>') {
        1
    } else {
        let first = after.chars().next().filter(|c| is_py_space(*c))?;
        first.len_utf8() + after[first.len_utf8()..].find('>')? + 1
    };
    let body = &after[open_end..];
    let value_len = body.find('<')?;
    let value = &body[..value_len];
    if value.is_empty() || value.contains('>') {
        return None;
    }
    let close = format!("</{tag}>");
    if !body[value_len..].starts_with(&close) {
        return None;
    }
    Some((
        tag,
        value,
        at + 1 + tag_len + open_end + value_len + close.len(),
    ))
}

/// `_xml_fields(text)`: every `<tag …>value</tag>` with a value free of `<` and `>`, by the tag's
/// local name case-folded, the value's whitespace runs one space, stripped, the empty dropped.
pub fn xml_fields(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find('<').map(|i| from + i) {
        match field_at(text, at) {
            Some((tag, value, end)) => {
                let key = tag.rsplit(':').next().unwrap_or_default().to_lowercase();
                let value = py_strip(&collapse(value)).to_string();
                if !value.is_empty() {
                    out.push((key, value));
                }
                from = end;
            }
            None => from = at + 1,
        }
    }
    out
}

/// One filing's record and id (module doc); `document` its primary document's text (`None` = not
/// held).
pub fn record_of(filing: &Filing, document: Option<&str>) -> (String, PyValue) {
    let document = document.unwrap_or_default();
    let lower = collapse(document).to_lowercase();
    let is_144 = filing.form.starts_with("144");
    let fields = if is_144 {
        xml_fields(document)
    } else {
        Vec::new()
    };
    let mut metrics = vec![
        metric("form", "양식", PyValue::from(filing.form.as_str()), None),
        metric(
            "accepted_at",
            "SEC 접수",
            PyValue::from(filing.accepted_at.as_str()),
            None,
        ),
    ];
    let mut kind = if is_144 {
        "FORM_144_PROPOSED_SALE"
    } else {
        "SEC_OFFERING_FILING"
    };
    if lower.contains("at-the-market") || lower.contains("at the market offering") {
        kind = "ATM_OFFERING";
        metrics.push(metric(
            "atm_text_present",
            "ATM 문구",
            PyValue::from("present"),
            None,
        ));
    }
    for (field, key, label, unit) in FIELDS_144 {
        let Some((_, raw)) = fields.iter().find(|(k, _)| k == field) else {
            continue;
        };
        let digits: String = raw
            .chars()
            .filter(|c| c.is_ascii_digit() || matches!(c, '.' | '-'))
            .collect();
        let value = match unit {
            Some(_) if !digits.is_empty() => {
                py_float(&digits).map_or_else(|| PyValue::from(raw.as_str()), PyValue::Float)
            }
            _ => PyValue::from(raw.as_str()),
        };
        metrics.push(metric(key, label, value, unit));
    }
    if fields.iter().any(|(k, _)| k.contains("planadoption")) || lower.contains("10b5-1") {
        metrics.push(metric(
            "rule_10b5_1",
            "10b5-1 계획 표식",
            PyValue::from("present"),
            None,
        ));
    }
    let id = format!("supply:{}", filing.accession);
    let value = record(
        &id,
        kind,
        &format!("{} · {}", filing.form, filing.filed_date),
        &filing.filed_date,
        &filing.archive_url,
        metrics,
        Some(NOTE),
    );
    (id, value)
}

/// The component of `request` for `cik` from its supply `filings`, each with its primary
/// document's text or, without one, the fetcher's cause (module doc); `list` whether the list is
/// held over them.
pub fn from_filings(
    request: &Request,
    cik: i64,
    filings: &[(&Filing, Result<&str, String>)],
    list: &WindowRead,
) -> Component {
    let mut records = Vec::new();
    let mut ids = Vec::new();
    let mut unread: Vec<String> = Vec::new();
    for (filing, text) in filings {
        if let Err(cause) = text {
            unread.push(format!(
                "{}/{} {cause}",
                filing.accession, filing.primary_document
            ));
        }
        let (id, value) = record_of(filing, text.as_ref().ok().copied());
        records.push(value);
        ids.push(id);
    }
    let mut parts: Vec<String> = Vec::new();
    if !unread.is_empty() {
        parts.push(format!(
            "원문 없음 {}/{}건 — 그 제출은 양식·접수만, ATM·144·10b5-1 미판독 ({}; sec_documents.v1 — \
             stock-filings sec-documents)",
            unread.len(),
            filings.len(),
            unread.join(", ")
        ));
    }
    if records.is_empty() {
        parts.push("PIT 이전 관련 SEC 제출이 없습니다.".to_string());
    }
    parts.extend(list_note(list));
    let digest: Vec<String> = std::iter::once(cik.to_string())
        .chain(ids.iter().cloned())
        .collect();
    let (label, _, _) = labels(KEY);
    Component {
        key: KEY,
        label: label.to_string(),
        source: "SEC submissions + filing documents".to_string(),
        cadence: "event-driven".to_string(),
        health: "LIVE",
        as_of: Some(request.pit_cutoff.clone()),
        revision: Some(revision("sec_supply_", &digest.join("|"))),
        records,
        record_ids: ids,
        blank_reason: (!parts.is_empty()).then(|| parts.join(" · ")),
        coverage: Some(1.0),
        stopped_sources: Vec::new(),
    }
}

/// The component of `request` from the filer's view, or why there is none (no filer, the lake).
pub fn component_of(
    request: &Request,
    sec: &std::result::Result<FilerView, super::Fail>,
) -> Component {
    match sec {
        Ok(view) => component(request, view),
        Err(super::Fail::Broken(kind)) => {
            Component::unavailable(KEY, &format!("{KEY} provider failed ({kind})"), true)
        }
        Err(super::Fail::Unavailable(why) | super::Fail::Empty(why)) => {
            Component::unavailable(KEY, why, false)
        }
    }
}

/// The component of `request` from the filer's `view` (module doc).
pub fn component(request: &Request, view: &FilerView) -> Component {
    let chosen = view.latest(&SUPPLY_FORMS, SUPPLY_DOCUMENTS);
    let list = view.list(&chosen, SUPPLY_DOCUMENTS);
    if list == WindowRead::NotRead && chosen.is_empty() {
        return Component::unavailable(KEY, &list_note(&list).unwrap_or_default(), false);
    }
    let mut held: Vec<(Filing, Result<String, String>)> = Vec::new();
    for row in &chosen {
        let Some(filing) = sec_list::filing_of(view.cik, row) else {
            continue;
        };
        let documents = view.documents_of(row);
        let text = match &documents.primary {
            Some(primary) => Ok(primary.content.clone()),
            None => Err(documents
                .missing
                .iter()
                .find(|m| m.role == crate::sec_documents::Role::Primary)
                .map_or_else(
                    || crate::sec_documents::CAUSE_NOT_FETCHED.to_string(),
                    |m| m.cause.clone(),
                )),
        };
        held.push((filing, text));
    }
    let filings: Vec<(&Filing, Result<&str, String>)> = held
        .iter()
        .map(|(f, text)| (f, text.as_deref().map_err(Clone::clone)))
        .collect();
    from_filings(request, view.cik, &filings, &list)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filing(form: &str) -> Filing {
        Filing {
            accession: "0001234567-26-000001".into(),
            form: form.into(),
            filed_date: "2026-10-01".into(),
            filing_day: crate::time::parse_date("2026-10-01").expect("a day"),
            accepted_ns: 1,
            accepted_at: "2026-10-01T20:01:02+00:00".into(),
            report_date: None,
            primary_document: "primary_doc.xml".into(),
            items: Vec::new(),
            archive_url:
                "https://www.sec.gov/Archives/edgar/data/1234567/000123456726000001/primary_doc.xml"
                    .into(),
        }
    }

    /// The tag scan keeps a value free of `<` / `>` under the matching close tag.
    #[test]
    fn xml_fields_are_the_pythons() {
        let fields = xml_fields(
            "<x:noOfUnitsSold a=\"1\">1,000\n shares</x:noOfUnitsSold><b>no</c><p><q>in</q></p><e></e>",
        );
        assert_eq!(
            fields,
            [
                ("noofunitssold".to_string(), "1,000 shares".to_string()),
                ("q".to_string(), "in".to_string())
            ]
        );
    }

    /// A Form 144's fields, the number of a unit field, the 10b5-1 mark from a field; an offering's
    /// ATM text.
    #[test]
    fn records_read_the_document() {
        let xml = "<edgarSubmission><noOfUnitsSold>1,000</noOfUnitsSold><approxSaleDate>10/02/2026</approxSaleDate>\
                   <planAdoptionDate>05/01/2026</planAdoptionDate><aggregateMarketValue>12.5.3</aggregateMarketValue></edgarSubmission>";
        let (id, value) = record_of(&filing("144"), Some(xml));
        assert_eq!(id, "supply:0001234567-26-000001");
        let text = crate::company_us::compact_sorted(&value);
        assert!(
            text.contains(r#""kind":"FORM_144_PROPOSED_SALE""#),
            "{text}"
        );
        assert!(text.contains(r#""key":"units_to_be_sold","label":"매각 예정 수량","unit":"shares","value":1000.0"#), "{text}");
        assert!(text.contains(r#""key":"aggregate_market_value","label":"예정 시장가치","unit":"USD","value":"12.5.3""#), "{text}");
        assert!(text.contains(r#""key":"rule_10b5_1""#), "{text}");
        // The Python's record of the same filing and document (`build_equity_supply_component`).
        assert_eq!(
            text,
            r#"{"kind":"FORM_144_PROPOSED_SALE","metrics":[{"key":"form","label":"양식","value":"144"},{"key":"accepted_at","label":"SEC 접수","value":"2026-10-01T20:01:02+00:00"},{"key":"units_to_be_sold","label":"매각 예정 수량","unit":"shares","value":1000.0},{"key":"aggregate_market_value","label":"예정 시장가치","unit":"USD","value":"12.5.3"},{"key":"approx_sale_date","label":"예정 매각일","value":"10/02/2026"},{"key":"plan_adoption_date","label":"10b5-1 채택일","value":"05/01/2026"},{"key":"rule_10b5_1","label":"10b5-1 계획 표식","value":"present"}],"note":"제출·매각예정 고지이며 실제 발행·실제 매도 완료를 뜻하지 않습니다.","period":"2026-10-01","record_id":"supply:0001234567-26-000001","source_url":"https://www.sec.gov/Archives/edgar/data/1234567/000123456726000001/primary_doc.xml","title":"144 · 2026-10-01"}"#
        );
        assert_eq!(
            revision("sec_supply_", "1234567|supply:0001234567-26-000001"),
            "sec_supply_ca6b69ee4037b219db0a7ce1"
        );
        let (_, atm) = record_of(&filing("424B5"), Some("<p>an At-The-Market  offering</p>"));
        assert!(crate::company_us::compact_sorted(&atm).contains(r#""kind":"ATM_OFFERING""#));
        let request = Request::new("ACME", 1_792_048_863_123_456_000);
        let f = filing("S-3");
        let c = from_filings(
            &request,
            1,
            &[(&f, Err("SEC_DOCUMENT_NOT_FETCHED".to_string()))],
            &WindowRead::Read { read_at_ns: 1 },
        );
        assert_eq!(
            c.record_ids.len(),
            1,
            "a filing without its document keeps its record"
        );
        assert!(
            c.blank_reason.as_deref().is_some_and(
                |b| b.contains("0001234567-26-000001/primary_doc.xml SEC_DOCUMENT_NOT_FETCHED")
            ),
            "{:?}",
            c.blank_reason
        );
        assert_eq!(
            c.revision,
            Some(revision("sec_supply_", "1|supply:0001234567-26-000001"))
        );
    }
}
