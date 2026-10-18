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
    let failed = component(
        7,
        "2026-05-02T00:00:00+00:00",
        vec![(filing(), Err("SEC_DOCUMENT_TOO_LARGE".to_string()))],
    );
    assert_eq!(failed.health, "BROKEN");
    assert_eq!(failed.as_of, None);
    assert!(
        failed
            .blank_reason
            .as_deref()
            .is_some_and(|r| r
                .starts_with("원문 수집/해석 실패 1/1건 (0001-26-000001 SEC_DOCUMENT_TOO_LARGE)")),
        "{:?}",
        failed.blank_reason
    );
}

struct TempLake(std::path::PathBuf);

impl Drop for TempLake {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_lake() -> TempLake {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("sa-segment-facts-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    TempLake(dir)
}

const NUMBERS: &[u8] =
    include_bytes!("../../../tests/fixtures/segment_facts/documents/numbers.htm");
const UNITS: &[u8] = include_bytes!("../../../tests/fixtures/segment_facts/documents/units.htm");

/// Through the document stage (`sec_documents.v1` rows of two committed fixture documents and the
/// fetcher's record) and its [`PrimaryReader`]: the held primaries give the component the same
/// records as their bytes do; the 10-K the fetcher refused (too large) and the 10-Q never fetched
/// are failures named with their causes; a stale list read makes it STALE; no list read at all is
/// UNSUPPORTED without asking for a document.
#[test]
fn the_document_stage_feeds_the_component_and_names_what_it_lacks() {
    use crate::sec_documents::{
        CAUSE_NOT_FETCHED, CAUSE_TOO_LARGE, FilerRecord, FilingRecord, RECORD_SOURCE, RULE_VERSION,
        Role, document_row, put, record_key,
    };
    let lake = temp_lake();
    let cik = 1_234_567;
    let at = |t: &str| {
        chrono::DateTime::parse_from_rfc3339(t)
            .expect("an instant")
            .timestamp_nanos_opt()
            .expect("in range")
    };
    let listed =
        |accession: &str, form: &str, filed: &str, accepted: &str, document: &str| FilingRow {
            cik,
            accession: accession.to_string(),
            form: form.to_string(),
            filing_date: crate::time::parse_date(filed).expect("a day"),
            report_date: None,
            accepted_at_ns: Some(at(accepted)),
            primary_document: Some(document.to_string()),
            primary_doc_description: None,
            items: None,
            size: None,
            is_xbrl: None,
            is_inline_xbrl: None,
            first_seen_ns: 1,
            last_seen_ns: 1,
            collected_at_ns: 1,
        };
    let numbers = listed(
        "0001234567-26-000005",
        "10-Q",
        "2026-05-01",
        "2026-05-01T12:00:00Z",
        "acme-numbers.htm",
    );
    let units = listed(
        "0001234567-26-000004",
        "10-Q",
        "2026-04-01",
        "2026-04-01T12:00:00Z",
        "acme-units.htm",
    );
    let large = listed(
        "0001234567-26-000003",
        "10-K",
        "2026-02-20",
        "2026-02-20T21:30:00Z",
        "acme-20251231.htm",
    );
    let unfetched = listed(
        "0001234567-25-000040",
        "10-Q",
        "2025-11-05",
        "2025-11-05T21:00:00Z",
        "acme-20250930.htm",
    );
    let fifth = listed(
        "0001234567-25-000030",
        "10-Q",
        "2025-08-06",
        "2025-08-06T21:00:00Z",
        "acme-20250630.htm",
    );
    let held = vec![
        document_row(
            &numbers,
            Role::Primary,
            "acme-numbers.htm",
            Some("10-Q"),
            NUMBERS,
            5,
        )
        .expect("a row"),
        document_row(
            &units,
            Role::Primary,
            "acme-units.htm",
            Some("10-Q"),
            UNITS,
            5,
        )
        .expect("a row"),
    ];
    put(&lake.0, held, 10).expect("put");
    let mut record = FilerRecord {
        cik,
        read_at_ns: 10,
        rule_version: RULE_VERSION.to_owned(),
        outcome: "PARTIAL".to_owned(),
        filings: BTreeMap::new(),
    };
    record.filings.insert(
        large.accession.clone(),
        FilingRecord {
            form: "10-K".to_owned(),
            missing: BTreeMap::from([("acme-20251231.htm".to_owned(), CAUSE_TOO_LARGE.to_owned())]),
            ..FilingRecord::default()
        },
    );
    crate::provider_cache::put(
        &lake.0,
        vec![
            crate::provider_cache::entry(
                RECORD_SOURCE,
                &record_key(cik),
                serde_json::to_string(&record).expect("json"),
                "test",
                10,
            )
            .expect("an entry"),
        ],
        10,
    )
    .expect("the record");
    let rows = vec![numbers, units, large, unfetched, fifth];
    let cutoff = at("2026-05-02T00:00:00Z");
    let pit = "2026-05-02T00:00:00+00:00";
    let filer = FilerRow {
        cik,
        read_at_ns: at("2026-05-01T23:00:00Z"),
        name: None,
        sic: None,
        sic_description: None,
        entity_type: None,
        category: None,
        fiscal_year_end: None,
        state_of_incorporation: None,
        tickers: Vec::new(),
        exchanges: Vec::new(),
        recent_count: 5,
        pages: 0,
        pages_read: 0,
        covered_from: Some(crate::time::parse_date("2025-01-01").expect("a day")),
        history_complete: true,
        collected_at_ns: 1,
    };
    let mut reader = PrimaryReader::new(&lake.0);
    let built = assemble(
        cik,
        cutoff,
        pit,
        &rows,
        std::slice::from_ref(&filer),
        |cik, f| read_primary(&mut reader, cik, f),
    );
    let direct: Vec<(Filing, std::result::Result<Document, String>)> = select(&rows, cik, cutoff)
        .into_iter()
        .map(|f| {
            let document = match f.accession.as_str() {
                "0001234567-26-000005" => Ok(Document::from_bytes(NUMBERS)),
                "0001234567-26-000004" => Ok(Document::from_bytes(UNITS)),
                "0001234567-26-000003" => Err(CAUSE_TOO_LARGE.to_string()),
                _ => Err(CAUSE_NOT_FETCHED.to_string()),
            };
            (f, document)
        })
        .collect();
    assert_eq!(built, component(cik, pit, direct));
    assert_eq!(
        (built.health, built.coverage, built.records.len()),
        ("LIVE", Some(0.5), 40)
    );
    assert!(
        built.blank_reason.as_deref().is_some_and(|r| r.starts_with(
            "원문 수집/해석 실패 2/4건 (0001234567-26-000003 SEC_DOCUMENT_TOO_LARGE, \
             0001234567-25-000040 SEC_DOCUMENT_NOT_FETCHED)"
        )),
        "{:?}",
        built.blank_reason
    );
    // A list read a month before the cutoff: a later report may be missing.
    let stale = FilerRow {
        read_at_ns: at("2026-04-01T00:00:00Z"),
        ..filer.clone()
    };
    let mut reader = PrimaryReader::new(&lake.0);
    let built = assemble(
        cik,
        cutoff,
        pit,
        &rows,
        std::slice::from_ref(&stale),
        |cik, f| read_primary(&mut reader, cik, f),
    );
    assert_eq!(built.health, "STALE");
    assert!(
        built
            .blank_reason
            .as_deref()
            .is_some_and(|r| r.starts_with("SEC 공시 목록 SEC_FILER_READ_STALE")),
        "{:?}",
        built.blank_reason
    );
    // A past cutoff is judged by what was known then: the read four days before it (not the later,
    // shallow one made after it), its age measured against that cutoff — not stale, whatever the
    // wall clock says.
    let earlier = FilerRow {
        read_at_ns: at("2026-04-01T00:00:00Z"),
        ..filer.clone()
    };
    let later = FilerRow {
        read_at_ns: at("2026-05-01T23:00:00Z"),
        covered_from: None,
        history_complete: false,
        ..filer.clone()
    };
    let mut reader = PrimaryReader::new(&lake.0);
    let past = assemble(
        cik,
        at("2026-04-05T00:00:00Z"),
        "2026-04-05T00:00:00+00:00",
        &rows,
        &[earlier, later],
        |cik, f| read_primary(&mut reader, cik, f),
    );
    assert_eq!(past.health, "LIVE", "{:?}", past.blank_reason);
    assert_eq!(past.coverage, Some(0.25));
    // No list read by the cutoff: unknown, not empty — nothing is asked for.
    let mut asked = 0;
    let unknown = assemble(cik, cutoff, pit, &rows, &[], |_, _| {
        asked += 1;
        Err(String::new())
    });
    assert_eq!((unknown.health, asked), ("UNSUPPORTED", 0));
    assert!(
        unknown
            .blank_reason
            .as_deref()
            .is_some_and(|r| r.contains("SEC_FILER_NOT_READ"))
    );
}
