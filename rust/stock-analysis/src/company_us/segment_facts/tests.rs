use std::collections::HashMap;

use super::*;
use crate::py_compat::{Dumps, Layout};

const COMPACT: Dumps = Dumps {
    layout: Layout::Compact,
    sort_keys: false,
    non_finite_null: false,
};

fn ns() -> HashMap<String, String> {
    [
        (
            "ixt",
            "http://www.xbrl.org/inlineXBRL/transformation/2020-02-12",
        ),
        (
            "ixt15",
            "http://www.xbrl.org/inlineXBRL/transformation/2015-02-26",
        ),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect()
}

fn decode(
    raw: &str,
    scale: &str,
    sign: &str,
    format: &str,
) -> (Option<String>, Option<&'static str>) {
    let (value, reason) = decode_inline_number(raw, scale, sign, format, &ns(), false);
    (value.map(|v| COMPACT.text(&PyValue::Float(v))), reason)
}

/// (text, scale, sign, format, the value as Python prints it, the reason).
type DecodeCase = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
    Option<&'static str>,
);

/// `tests/unit/test_sec_research.py`'s cases, the signed zeros and the 28-digit context.
#[test]
fn numbers_decode_as_python() {
    let cases: [DecodeCase; 14] = [
        (
            "1.234,56",
            "3",
            "-",
            "ixt:num-comma-decimal",
            Some("-1234560.0"),
            None,
        ),
        (
            "1,234.56",
            "0",
            "",
            "",
            None,
            Some("INVALID_DECIMAL_WITHOUT_TRANSFORMATION"),
        ),
        (
            "1.234,56",
            "0",
            "",
            "ixt:num-dot-decimal",
            None,
            Some("INVALID_TRANSFORMED_NUMBER"),
        ),
        (
            "1",
            "0",
            "",
            "custom:guess",
            None,
            Some("UNSUPPORTED_TRANSFORMATION"),
        ),
        (
            "1",
            "9999",
            "",
            "",
            None,
            Some("NONFINITE_OR_UNDERFLOW_NUMBER"),
        ),
        (
            "1",
            "-9999",
            "",
            "",
            None,
            Some("NONFINITE_OR_UNDERFLOW_NUMBER"),
        ),
        ("1", "0", "+", "", None, Some("INVALID_SCALE_OR_SIGN")),
        ("1", "", "", "", None, Some("INVALID_SCALE_OR_SIGN")),
        (
            "1,23.56",
            "0",
            "",
            "ixt15:numdotdecimal",
            None,
            Some("INVALID_TRANSFORMED_NUMBER"),
        ),
        ("-0", "0", "", "", Some("-0.0"), None),
        ("0", "0", "-", "", Some("0.0"), None),
        ("-0", "0", "-", "", Some("0.0"), None),
        (
            "99999999999999999999999999995",
            "-10",
            "",
            "",
            Some("1e+19"),
            None,
        ),
        (
            "1\t234.5\n6",
            "0",
            "",
            "ixt:num-dot-decimal",
            Some("1234.56"),
            None,
        ),
    ];
    for (raw, scale, sign, format, value, reason) in cases {
        assert_eq!(
            decode(raw, scale, sign, format),
            (value.map(str::to_string), reason),
            "{raw:?} {scale:?} {sign:?} {format:?}"
        );
    }
    let nil = decode_inline_number("0", "0", "", "", &ns(), true);
    assert_eq!(nil, (None, Some("NIL_FACT")));
}

#[test]
fn dates_parse_as_cpython() {
    let day = |text: &str| fromisoformat_date(text).map(|d| d.format("%Y-%m-%d").to_string());
    assert_eq!(day("2025-09-27").as_deref(), Some("2025-09-27"));
    assert_eq!(day("20250927xy").as_deref(), Some("2025-09-27"));
    assert_eq!(day("2025-W39").as_deref(), Some("2025-09-22"));
    assert_eq!(day("2025W396").as_deref(), Some("2025-09-27"));
    assert_eq!(day("2025-0927xx"), None);
    assert_eq!(day("0000-01-01"), None);
    assert_eq!(day("2025-W53"), None);
    assert_eq!(day("2025-09-27 "), None);
}

const DOCUMENT: &str = r#"
      <html xmlns:xbrli="http://www.xbrl.org/2003/instance" xmlns:xbrldi="http://xbrl.org/2006/xbrldi"
            xmlns:ix="http://www.xbrl.org/2013/inlineXBRL" xmlns:iso4217="http://www.xbrl.org/2003/iso4217"
            xmlns:ixt="http://www.xbrl.org/inlineXBRL/transformation/2022-02-16"><body>
      <xbrli:unit id="USD"><xbrli:measure>iso4217:USD</xbrli:measure></xbrli:unit>
      <xbrli:context id="C1"><xbrli:period><xbrli:startDate>2026-01-01</xbrli:startDate><xbrli:endDate>2026-03-31</xbrli:endDate></xbrli:period>
      <xbrli:entity><xbrli:identifier scheme="http://www.sec.gov/CIK">0000000001</xbrli:identifier></xbrli:entity>
      <xbrli:scenario><xbrldi:explicitMember dimension="aapl:ProductAxis">aapl:IPhoneMember</xbrldi:explicitMember></xbrli:scenario></xbrli:context>
      <ix:nonFraction name="us-gaap:RevenueFromContractWithCustomerExcludingAssessedTax" contextRef="C1" unitRef="USD" scale="6" format="ixt:num-dot-decimal">10,000</ix:nonFraction>
      <ix:nonFraction name="us-gaap:RevenueFromContractWithCustomerExcludingAssessedTax" contextRef="NO_DIM" unitRef="USD">20</ix:nonFraction>
      </body></html>
    "#;

fn filing() -> Filing {
    Filing {
        accession: "0001-26-000001".to_string(),
        form: "10-Q".to_string(),
        filed_date: "2026-05-01".to_string(),
        accepted_at: "2026-05-01T12:00:00+00:00".to_string(),
        archive_url: "https://www.sec.gov/Archives/edgar/data/1/x.htm".to_string(),
    }
}

/// `test_inline_xbrl_segment_fact_requires_explicit_member`: one record, the member its title,
/// the value 10,000 × 10^6, its evidence pinned to the bytes.
#[test]
fn a_dimensioned_fact_is_one_observed_record() {
    let document = Document::from_bytes(DOCUMENT.as_bytes());
    let rows = extract(&document, &filing()).expect("extract");
    assert_eq!(rows.len(), 1);
    let record = rows[0].record.as_dict().expect("dict");
    assert_eq!(
        record.get("title").and_then(PyValue::as_str),
        Some("aapl:IPhoneMember")
    );
    let metrics = record
        .get("metrics")
        .and_then(PyValue::as_list)
        .expect("metrics");
    let value = metrics
        .iter()
        .filter_map(PyValue::as_dict)
        .find(|m| m.get("key").and_then(PyValue::as_str) == Some("value"))
        .expect("value");
    assert_eq!(value.get("value"), Some(&PyValue::Float(10_000_000_000.0)));
    assert_eq!(value.get("unit").and_then(PyValue::as_str), Some("USD"));
    let evidence = record
        .get("xbrl_evidence")
        .and_then(PyValue::as_dict)
        .expect("evidence");
    assert_eq!(
        evidence.get("document_sha256").and_then(PyValue::as_str),
        Some(document.sha256.as_str())
    );
    assert_eq!(
        evidence.get("value_status").and_then(PyValue::as_str),
        Some("OBSERVED")
    );
    // The entity identifier names CIK 1 and the archive URL CIK 1: verified.
    assert_eq!(evidence.get("exclusion_reason"), Some(&PyValue::Null));
    // `aapl` and `us-gaap` are not declared: no QName resolution.
    assert!(evidence.get("qname_resolution").is_none());
    assert!(!rows[0].not_ready);
}

fn row(accession: &str, form: &str, accepted: Option<i64>, document: Option<&str>) -> FilingRow {
    FilingRow {
        cik: 7,
        accession: accession.to_string(),
        form: form.to_string(),
        filing_date: 20_000,
        report_date: None,
        accepted_at_ns: accepted,
        primary_document: document.map(str::to_string),
        primary_doc_description: None,
        items: None,
        size: None,
        is_xbrl: None,
        is_inline_xbrl: None,
        first_seen_ns: 0,
        last_seen_ns: 0,
        collected_at_ns: 0,
    }
}

/// Periodic forms accepted by the cutoff, latest first, four; no acceptance, no document or
/// another filer's row is not one.
#[test]
fn the_filings_are_the_latest_four_periodic_accepted_by_the_cutoff() {
    let rows = vec![
        row("0000000007-26-000001", "10-Q", Some(10), Some("a.htm")),
        row("0000000007-26-000002", "10-K", Some(30), Some("dir/b.htm")),
        row("0000000007-26-000003", "8-K", Some(40), Some("c.htm")),
        row("0000000007-26-000004", "10-Q", Some(99), Some("d.htm")),
        row("0000000007-26-000005", "10-Q/A", None, Some("e.htm")),
        row("0000000007-26-000006", "10-K/A", Some(20), None),
        row("0000000007-26-000007", "10-Q", Some(5), Some("g.htm")),
        row("0000000007-26-000008", "10-Q", Some(6), Some("h.htm")),
        row("0000000007-26-000009", "10-Q", Some(7), Some("i.htm")),
        FilingRow {
            cik: 8,
            ..row("0000000008-26-000001", "10-Q", Some(50), Some("j.htm"))
        },
    ];
    let got = select(&rows, 7, 50);
    let accessions: Vec<&str> = got.iter().map(|f| f.accession.as_str()).collect();
    assert_eq!(
        accessions,
        [
            "0000000007-26-000002",
            "0000000007-26-000001",
            "0000000007-26-000009",
            "0000000007-26-000008"
        ]
    );
    assert_eq!(
        got[0].archive_url,
        "https://www.sec.gov/Archives/edgar/data/7/000000000726000002/b.htm"
    );
    assert_eq!(got[0].accepted_at, "1970-01-01T00:00:00+00:00");
}

/// No filing: LIVE, nothing, coverage 0 (Python's empty component); every listed document
/// missing: BROKEN without an as-of.
#[test]
fn empty_and_failed_components() {
    let none = component(7, "2026-05-02T00:00:00+00:00", Vec::new());
    assert_eq!(none.health, "LIVE");
    assert_eq!(none.coverage, Some(0.0));
    assert!(none.records.is_empty() && none.revision.is_some());
    let failed = component(7, "2026-05-02T00:00:00+00:00", vec![(filing(), None)]);
    assert_eq!(failed.health, "BROKEN");
    assert_eq!(failed.as_of, None);
    assert!(
        failed
            .blank_reason
            .as_deref()
            .is_some_and(|r| r.starts_with("원문 수집/해석 실패 1/1건"))
    );
}
