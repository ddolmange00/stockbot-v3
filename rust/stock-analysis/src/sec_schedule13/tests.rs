//! `sec_schedule13` against the repository's trimmed EDGAR primary documents
//! (`tests/fixtures/sec_schedule13*.xml`, the Python `tests/unit/test_sec_schedule13.py` fixtures —
//! the same expectations, field for field) and the Python chain cases.

use super::*;
use crate::sec_documents::{Role, SecDocument};
use crate::sec_filings::{FilerRow, FilingRow, WindowRead};

const AAPL_13G: &str = include_str!("../../../../tests/fixtures/sec_schedule13g_aapl.xml");
const INTC_13G: &str = include_str!("../../../../tests/fixtures/sec_schedule13g_intc.xml");
const CNI_13D: &str = include_str!("../../../../tests/fixtures/sec_schedule13d_cni.xml");

fn d(text: &str) -> i32 {
    crate::time::parse_date(text).expect("a date")
}

/// Noon UTC of a day, ns.
fn noon(text: &str) -> i64 {
    (i64::from(d(text)) * 86_400 + 12 * 3_600) * 1_000_000_000
}

/// The 13G spellings (`issuerCusipNumber`, the aggregate and the percent, the four powers, the
/// rule) read as the Python reads them (`test_schedule13_xml_preserves_beneficial_ownership_…`).
#[test]
fn the_13g_fields_read_as_the_python_reads_them() {
    let (status, row) = parse(AAPL_13G);
    assert_eq!(status, Status::Parsed);
    assert_eq!(row.reporter.as_deref(), Some("Vanguard Capital Management"));
    assert_eq!(row.reporters, ["Vanguard Capital Management"]);
    assert_eq!(row.issuer_cik, Some(320_193));
    assert_eq!(row.cusip.as_deref(), Some("037833100"));
    assert_eq!(row.security_title.as_deref(), Some("Common Stock"));
    assert_eq!(row.event_date, Some(d("2026-03-31")));
    assert_eq!(row.shares, Some(1_099_168_953.0));
    assert_eq!(row.holding_pct, Some(7.48));
    assert_eq!(row.sole_voting_power, Some(145_321_305.0));
    assert_eq!(row.shared_voting_power, Some(0.0));
    assert_eq!(row.sole_dispositive_power, Some(1_099_168_953.0));
    assert_eq!(row.rule.as_deref(), Some("Rule 13d-1(b)"));
    assert_eq!(row.issuer_name.as_deref(), Some("Apple Inc"));
    // Intel's 13G/A: `issuerCusip` (not `issuerCusipNumber`).
    let (status, row) = parse(INTC_13G);
    assert_eq!(status, Status::Parsed);
    assert_eq!(
        (row.issuer_cik, row.cusip.as_deref()),
        (Some(50_863), Some("458140100"))
    );
    assert_eq!(
        (row.shares, row.holding_pct),
        (Some(404_520_480.0), Some(8.11))
    );
    assert_eq!(row.reporter.as_deref(), Some("The Vanguard Group"));
}

/// The 13D spellings (`issuerCIK`, `issuerCUSIP`, `dateOfEvent`, `aggregateAmountOwned`,
/// `percentOfClass`) and `previousAccessionNumber`; the first reporting person is the reporter,
/// every one listed.
#[test]
fn the_13d_fields_read_as_the_python_reads_them() {
    let (status, row) = parse(CNI_13D);
    assert_eq!(status, Status::Parsed);
    assert_eq!(row.reporter.as_deref(), Some("TCI Fund Management Limited"));
    assert_eq!(
        row.reporters,
        ["TCI Fund Management Limited", "Christopher Hohn"]
    );
    assert_eq!(
        (row.issuer_cik, row.cusip.as_deref()),
        (Some(16_868), Some("136375102"))
    );
    assert_eq!(row.event_date, Some(d("2025-04-28")));
    assert_eq!(
        (row.shares, row.holding_pct),
        (Some(26_166_798.0), Some(4.2))
    );
    assert_eq!(
        row.previous_accession.as_deref(),
        Some("0000902664-21-004063")
    );
    assert_eq!(row.rule, None);
}

/// Several CUSIPs are no one CUSIP; another root, no reporter and unreadable XML are their own
/// statuses with no field.
#[test]
fn a_parse_that_gives_no_holding_names_why() {
    let several = r#"<edgarSubmission xmlns="http://www.sec.gov/edgar/schedule13g"><formData><coverPageHeader>
      <issuerInfo><issuerCik>0000050863</issuerCik><issuerCusips>
        <issuerCusipNumber>458140100</issuerCusipNumber><issuerCusipNumber>458140209</issuerCusipNumber>
      </issuerCusips></issuerInfo></coverPageHeader>
      <coverPageHeaderReportingPersonDetails><reportingPersonName>Holder</reportingPersonName>
      </coverPageHeaderReportingPersonDetails></formData></edgarSubmission>"#;
    let (status, row) = parse(several);
    assert_eq!(status, Status::Parsed);
    assert_eq!((row.issuer_cik, row.cusip), (Some(50_863), None));
    assert_eq!(row.cusips, ["458140100", "458140209"]);
    assert_eq!(parse("<ownershipDocument/>").0, Status::NotASchedule);
    assert_eq!(
        parse("<edgarSubmission><issuerCik>1</issuerCik></edgarSubmission>").0,
        Status::NoReporter
    );
    assert_eq!(
        parse("<edgarSubmission><a></b></edgarSubmission>").0,
        Status::XmlUnreadable
    );
    assert_eq!(
        parse("<edgarSubmission>&nbsp;</edgarSubmission>").0,
        Status::XmlUnreadable
    );
    assert_eq!(parse("not xml").0, Status::XmlUnreadable);
    let (status, blank) = parse("<edgarSubmission/>");
    assert_eq!((status, blank), (Status::NoReporter, Holding::default()));
}

/// Python's `float` and `int` readings, the two day spellings, a non-positive CIK not stated.
#[test]
fn numbers_days_and_ciks_read_as_python_reads_them() {
    assert_eq!(number(Some(" 1_000.5 ")), Some(1_000.5));
    assert_eq!(number(Some("1,000")), None);
    assert_eq!(number(Some("1__0")), None);
    assert_eq!(number(Some("nan")), None);
    assert_eq!(number(Some("-inf")), None);
    assert_eq!(number(Some("4.2e1")), Some(42.0));
    assert_eq!(number(None), None);
    assert_eq!(event_day(Some("4/8/2025")), Some(d("2025-04-08")));
    assert_eq!(event_day(Some("2025-04-28")), Some(d("2025-04-28")));
    assert_eq!(event_day(Some("2025/04/28")), None);
    assert_eq!(event_day(Some("02/30/2025")), None);
    let zero = "<edgarSubmission><reportingPersonName>H</reportingPersonName>\
                <issuerCik>0000000000</issuerCik></edgarSubmission>";
    assert_eq!(parse(zero).1.issuer_cik, None);
}

fn filing(cik: i64, accession: &str, form: &str, accepted: &str) -> FilingRow {
    FilingRow {
        cik,
        accession: accession.to_owned(),
        form: form.to_owned(),
        filing_date: d(&accepted[..10]),
        report_date: None,
        accepted_at_ns: Some(
            chrono::DateTime::parse_from_rfc3339(accepted)
                .expect("an instant")
                .timestamp_nanos_opt()
                .expect("in range"),
        ),
        primary_document: Some("xslSCHEDULE_13G_X02/primary_doc.xml".to_owned()),
        primary_doc_description: None,
        items: None,
        size: None,
        is_xbrl: None,
        is_inline_xbrl: None,
        first_seen_ns: 1,
        last_seen_ns: 1,
        collected_at_ns: 1,
    }
}

fn document(filing: &FilingRow, xml: &str) -> SecDocument {
    crate::sec_documents::document_row(
        filing,
        Role::Primary,
        "primary_doc.xml",
        Some(filing.form.as_str()),
        xml.as_bytes(),
        noon("2026-05-01"),
    )
    .expect("an accepted filing")
}

/// An amendment that names the filing it amends takes the identity it leaves blank before it is
/// keyed, and replaces it (`test_schedule13_amendment_inherits_identity_before_state_keying`).
#[test]
fn an_amendment_inherits_the_blanks_and_replaces_its_filing() {
    let initial_xml = "<edgarSubmission><reportingPersonName>Holder LLC</reportingPersonName>
      <issuerCik>0000320193</issuerCik>
      <issuerCusipNumber>037833100</issuerCusipNumber>
      <securitiesClassTitle>Common Stock</securitiesClassTitle>
      <classPercent>7.0</classPercent></edgarSubmission>";
    let amendment_xml = "<edgarSubmission><reportingPersonName>Holder LLC</reportingPersonName>
      <previousAccessionNumber>0001</previousAccessionNumber>
      <classPercent>7.5</classPercent></edgarSubmission>";
    let initial = filing(320_193, "0001", "SCHEDULE 13G", "2026-04-29T20:00:00Z");
    let amendment = filing(320_193, "0002", "SCHEDULE 13G/A", "2026-04-30T20:00:00Z");
    let rows = vec![
        row_of(&document(&initial, initial_xml), 5),
        row_of(&document(&amendment, amendment_xml), 5),
    ];
    let chained = chain(320_193, &[&amendment, &initial], &rows);
    assert_eq!(chained.holders.len(), 1);
    let holder = &chained.holders[0];
    assert_eq!(holder.accession, "0002");
    assert_eq!(holder.holding.cusip.as_deref(), Some("037833100"));
    assert_eq!(
        holder.holding.security_title.as_deref(),
        Some("Common Stock")
    );
    assert_eq!(holder.holding.holding_pct, Some(7.5));
    assert_eq!(holder.holding.issuer_cik, Some(320_193));
    assert!(chained.not_read.is_empty() && chained.other_issuer.is_empty());
}

/// The filer's own 13G on another company is read but is not its holder; a filing of the window
/// with no row is named as not read (`test_the_companys_own_filings_about_other_issuers_…`).
#[test]
fn the_filers_own_holdings_elsewhere_are_not_its_holders() {
    let on_mobileye = r#"<?xml version="1.0" encoding="UTF-8"?><edgarSubmission xmlns="http://www.sec.gov/edgar/schedule13g">
  <formData><coverPageHeader>
    <securitiesClassTitle>Class A Common Stock, $0.01 par value per share</securitiesClassTitle>
    <issuerInfo><issuerCik>0001910139</issuerCik><issuerName>Mobileye Global Inc.</issuerName>
      <issuerCusip>60741F104</issuerCusip></issuerInfo>
  </coverPageHeader>
  <coverPageHeaderReportingPersonDetails>
    <reportingPersonName>INTEL CORP</reportingPersonName>
    <classPercent>79.8</classPercent>
  </coverPageHeaderReportingPersonDetails></formData></edgarSubmission>"#;
    let vanguard = filing(
        50_863,
        "0000102909-26-000197",
        "SCHEDULE 13G/A",
        "2026-01-29T15:00:00Z",
    );
    let own = filing(
        50_863,
        "0000050863-25-000190",
        "SCHEDULE 13G/A",
        "2025-11-13T15:00:00Z",
    );
    let missing = filing(
        50_863,
        "0000050863-25-000100",
        "SCHEDULE 13G",
        "2025-06-01T15:00:00Z",
    );
    let rows = vec![
        row_of(&document(&vanguard, INTC_13G), 5),
        row_of(&document(&own, on_mobileye), 5),
    ];
    let chained = chain(50_863, &[&vanguard, &own, &missing], &rows);
    let holders: Vec<(&str, Option<&str>)> = chained
        .holders
        .iter()
        .map(|h| (h.reporter.as_str(), h.holding.cusip.as_deref()))
        .collect();
    assert_eq!(holders, [("The Vanguard Group", Some("458140100"))]);
    assert_eq!(chained.other_issuer, ["0000050863-25-000190"]);
    assert_eq!(chained.not_read, ["0000050863-25-000100"]);
}

struct TempDir(std::path::PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_lake(name: &str) -> TempDir {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("sa-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    TempDir(dir)
}

/// Rows commit and read back; a parse of the same revision does not replace a held row, another
/// revision does; a row of another bucket is refused; the holders at a cutoff come from the lake's
/// list, accepted by the cutoff only, and the subject's CUSIP is the link's.
#[test]
fn rows_commit_and_the_holders_are_read_as_of_a_cutoff() {
    let lake = temp_lake("sec-schedule13");
    let cik = 320_193;
    let bucket = bucket_of(cik);
    let early = filing(
        cik,
        "0002100119-26-000139",
        "SCHEDULE 13G",
        "2026-04-29T20:40:10Z",
    );
    let late = filing(
        cik,
        "0002100119-26-000200",
        "SCHEDULE 13G/A",
        "2026-06-01T20:00:00Z",
    );
    let reader = FilerRow {
        cik,
        read_at_ns: noon("2026-06-02"),
        name: None,
        sic: None,
        sic_description: None,
        entity_type: None,
        category: None,
        fiscal_year_end: None,
        state_of_incorporation: None,
        tickers: Vec::new(),
        exchanges: Vec::new(),
        recent_count: 2,
        pages: 0,
        pages_read: 0,
        covered_from: Some(d("2024-01-01")),
        history_complete: false,
        collected_at_ns: noon("2026-06-02"),
    };
    sec_filings::commit(
        &lake.0,
        bucket,
        vec![early.clone(), late.clone()],
        vec![reader],
        1,
    )
    .expect("the list");
    let amended = AAPL_13G.replace(
        "<classPercent>7.48</classPercent>",
        "<classPercent>7.9</classPercent>",
    );
    let rows = vec![
        row_of(&document(&early, AAPL_13G), 5),
        row_of(&document(&late, &amended), 5),
    ];
    let report = commit(&lake.0, bucket, rows.clone(), 10).expect("commit");
    assert!(report.is_some_and(|r| r.written));
    assert_eq!(read_filer(&lake.0, cik).expect("read"), rows);
    // The same revision again: nothing replaced, nothing written.
    let mut again = rows[0].clone();
    again.computed_at_ns = 99;
    again.holding.holding_pct = Some(1.0);
    let report = commit(&lake.0, bucket, vec![again], 11).expect("commit again");
    assert!(report.is_some_and(|r| !r.written));
    let mut stray = rows[0].clone();
    stray.cik = cik + 1;
    assert!(commit(&lake.0, bucket, vec![stray], 12).is_err());
    // Before the amendment's acceptance: the first filing alone.
    let before = holders_as_of(&lake.0, cik, noon("2026-05-15")).expect("as of May");
    assert_eq!(before.window, ["0002100119-26-000139"]);
    assert_eq!(before.chained.holders.len(), 1);
    assert_eq!(before.chained.holders[0].holding.holding_pct, Some(7.48));
    assert_eq!(
        subject_cusips(&before).into_iter().collect::<Vec<_>>(),
        ["037833100"]
    );
    // The filer's read (2026-06-02) is after the May cutoff: no read by then.
    assert_eq!(before.list, WindowRead::NotRead);
    // After it: the amendment replaces the holding (same reporter, CUSIP and title).
    let after = holders_as_of(&lake.0, cik, noon("2026-06-03")).expect("as of June");
    assert_eq!(after.window.len(), 2);
    assert_eq!(after.chained.holders.len(), 1);
    assert_eq!(after.chained.holders[0].accession, "0002100119-26-000200");
    assert_eq!(after.chained.holders[0].holding.holding_pct, Some(7.9));
    assert!(after.list.cause().is_none(), "{:?}", after.list);
    // Another filer of no list: an empty window and its cause.
    let none = holders_as_of(&lake.0, 7, noon("2026-06-03")).expect("no list");
    assert!(none.window.is_empty() && none.chained.holders.is_empty());
    assert_eq!(none.list.cause(), Some(sec_filings::CAUSE_NOT_READ));
}
