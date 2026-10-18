//! `sec_documents`: the index page's exhibits against the Python `tests/unit/test_sec_filing_index.py`
//! page (the shape of AMD's 0000002488-26-000045 index, same expectations), the selection, the
//! rows and the reader's causes.

use super::*;
use crate::sec_filings::FilingRow;

const FOLDER: &str = "/Archives/edgar/data/2488/000000248826000045";

/// The Python test's index page: the site navigation first, then the "Document Format Files" table,
/// then the XBRL "Data Files" table.
fn amd_index() -> String {
    format!(
        r#"
<html><body>
<a href="https://www.sec.gov">SEC</a>
<a href="/index.htm">Home</a>
<a href="/edgar/searchedgar/companysearch.html">Company search</a>
<a href="/cgi-bin/browse-edgar?action=getcurrent">Latest filings</a>
<table class="tableFile" summary="Document Format Files">
 <tr><th>Seq</th><th>Description</th><th>Document</th><th>Type</th><th>Size</th></tr>
 <tr><td scope="row">1</td><td scope="row">8-K</td>
  <td scope="row"><a href="/ix?doc={FOLDER}/amd-20260223.htm">amd-20260223.htm</a> iXBRL</td>
  <td scope="row">8-K</td><td scope="row">35252</td></tr>
 <tr class="evenRow"><td scope="row">2</td><td scope="row">EX-4.1</td>
  <td scope="row"><a href="{FOLDER}/a41warrant.htm">a41warrant.htm</a></td>
  <td scope="row">EX-4.1</td><td scope="row">107828</td></tr>
 <tr><td scope="row">3</td><td scope="row">EX-10.1</td>
  <td scope="row"><a href="{FOLDER}/a101rights.htm">a101rights.htm</a></td>
  <td scope="row">EX-10.1</td><td scope="row">79774</td></tr>
 <tr class="evenRow"><td scope="row">4</td><td scope="row">PRESS RELEASE</td>
  <td scope="row"><a href="{FOLDER}/pressrelease.htm">pressrelease.htm</a></td>
  <td scope="row">EX-99.1</td><td scope="row">22613</td></tr>
 <tr><td scope="row">5</td><td scope="row">SLIDES</td>
  <td scope="row"><a href="/ix?doc={FOLDER}/slides.htm">slides.htm</a></td>
  <td scope="row">EX-99.2</td><td scope="row">9000</td></tr>
 <tr><td scope="row">6</td><td scope="row">EX-99.3</td>
  <td scope="row"><a href="/Archives/edgar/data/9999/000000999926000001/other.htm">other.htm</a></td>
  <td scope="row">EX-99.3</td><td scope="row">10</td></tr>
 <tr><td scope="row">8</td><td scope="row"></td>
  <td scope="row"><a href="{FOLDER}/amd_g1.jpg">amd_g1.jpg</a></td>
  <td scope="row">GRAPHIC</td><td scope="row">1</td></tr>
 <tr><td scope="row">&nbsp;</td><td scope="row">Complete submission text file</td>
  <td scope="row"><a href="{FOLDER}/0000002488-26-000045.txt">0000002488-26-000045.txt</a></td>
  <td scope="row">&nbsp;</td><td scope="row">1</td></tr>
</table>
<table class="tableFile" summary="Data Files">
 <tr><td scope="row">5</td><td scope="row">XBRL SCHEMA</td>
  <td scope="row"><a href="{FOLDER}/amd-20260223.xsd">amd-20260223.xsd</a></td>
  <td scope="row">EX-101.SCH</td><td scope="row">1</td></tr>
</table>
</body></html>
"#
    )
}

/// Only the declared `EX-99` exhibits of the filing's own folder, in table order, the viewer link
/// read as the document it names (`test_only_declared_ex99_exhibits_of_the_filing_folder_…`).
#[test]
fn the_index_declares_the_ex99_exhibits_of_the_folder() {
    let index = amd_index();
    let names = |limit| -> Vec<(String, String)> {
        exhibit_names(
            &index,
            2488,
            "0000002488-26-000045",
            "amd-20260223.htm",
            limit,
        )
        .into_iter()
        .map(|e| (e.name, e.declared))
        .collect()
    };
    let expected = [
        ("pressrelease.htm".to_owned(), "EX-99.1".to_owned()),
        ("slides.htm".to_owned(), "EX-99.2".to_owned()),
    ];
    assert_eq!(names(2), expected);
    assert_eq!(names(10), expected);
    assert!(names(0).is_empty());
    assert!(exhibit_names("", 2488, "0000002488-26-000045", "a.htm", 2).is_empty());
    assert!(exhibit_names("<html></html>", 2488, "0000002488-26-000045", "a.htm", 2).is_empty());
    assert_eq!(
        archive_url(
            2488,
            "0000002488-26-000045",
            &index_name("0000002488-26-000045")
        ),
        format!("https://www.sec.gov{FOLDER}/0000002488-26-000045-index.html")
    );
    // A relative link sits in the folder; an absolute URL of it too; the viewer's `doc` decoded.
    let relative = r#"<table class="tableFile"><tr><td>1</td><td>x</td>
        <td><a href="ex99.htm">ex99.htm</a></td><td>ex-99.1</td></tr>
        <tr><td>2</td><td>y</td><td><a href="https://www.sec.gov/ix?doc=%2FArchives%2Fedgar%2Fdata%2F2488%2F000000248826000045%2Fex99b.htm&amp;x=1">b</a></td><td>EX-99.2</td></tr></table>"#;
    let found: Vec<String> = exhibit_names(relative, 2488, "0000002488-26-000045", "a.htm", 5)
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(found, ["ex99.htm", "ex99b.htm"]);
}

/// The primary's name drops its rendering folder; the exhibit forms are the 8-K and 6-K family.
#[test]
fn names_urls_and_the_exhibit_forms() {
    assert_eq!(
        primary_name("xslSCHEDULE_13G_X02/primary_doc.xml"),
        "primary_doc.xml"
    );
    assert_eq!(primary_name(" aapl-20250927.htm "), "aapl-20250927.htm");
    assert_eq!(
        archive_url(320_193, "0000320193-25-000079", "aapl-20250927.htm"),
        "https://www.sec.gov/Archives/edgar/data/320193/000032019325000079/aapl-20250927.htm"
    );
    assert!(reads_exhibits("8-K") && reads_exhibits("8-K/A") && reads_exhibits("6-K/A"));
    assert!(!reads_exhibits("10-Q") && !reads_exhibits("DEF 14A"));
    assert_eq!(partition(320_193, 2026), "market=US/bucket=0705/year=2026"); // 320193 mod 1024
    assert_eq!(year_of(d("2025-12-31")), 2025);
    assert_eq!(bucket_of(1_024), 0);
}

fn d(text: &str) -> i32 {
    crate::time::parse_date(text).expect("a date")
}

fn at(text: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(text)
        .expect("an instant")
        .timestamp_nanos_opt()
        .expect("in range")
}

fn filing(accession: &str, form: &str, accepted: Option<&str>, document: &str) -> FilingRow {
    FilingRow {
        cik: 320_193,
        accession: accession.to_owned(),
        form: form.to_owned(),
        filing_date: d("2026-01-30"),
        report_date: None,
        accepted_at_ns: accepted.map(at),
        primary_document: Some(document.to_owned()),
        primary_doc_description: None,
        items: Some("2.02,9.01".to_owned()),
        size: None,
        is_xbrl: None,
        is_inline_xbrl: None,
        first_seen_ns: 1,
        last_seen_ns: 1,
        collected_at_ns: 1,
    }
}

/// Each set takes its latest accepted filings by the cutoff; a filing of two sets is wanted once;
/// a filing with no acceptance, accepted after the cutoff, or of another filer is not wanted.
#[test]
fn the_selection_takes_each_sets_latest_accepted() {
    let mut rows: Vec<FilingRow> = (0..14)
        .map(|i| {
            filing(
                &format!("0000320193-26-0000{i:02}"),
                "8-K",
                Some(&format!("2026-01-{:02}T21:00:00Z", i + 1)),
                "8k.htm",
            )
        })
        .collect();
    rows.push(filing(
        "0000320193-26-000100",
        "10-Q",
        Some("2026-01-20T12:00:00Z"),
        "q.htm",
    ));
    rows.push(filing("0000320193-26-000101", "10-K", None, "k.htm"));
    rows.push(filing(
        "0000320193-26-000102",
        "424B5",
        Some("2026-01-02T12:00:00Z"),
        "p.htm",
    ));
    rows.push(filing(
        "0000320193-26-000103",
        "SCHEDULE 13G",
        Some("2026-03-01T12:00:00Z"),
        "xslSCHEDULE_13G_X02/primary_doc.xml",
    ));
    let mut other = filing(
        "0000000001-26-000001",
        "8-K",
        Some("2026-01-15T12:00:00Z"),
        "o.htm",
    );
    other.cik = 1;
    rows.push(other);
    let cutoff = at("2026-02-01T00:00:00Z");
    let wanted = select(&rows, 320_193, cutoff);
    // The 12 latest disclosures (the 10-Q and 11 of the 14 8-Ks; the 10-Q is a periodic report too)
    // and the 424B5; the 10-K has no acceptance, the 13G is after the cutoff, the other filer's
    // 8-K is not this filer's.
    assert_eq!(wanted.len(), 13);
    let quarterly = wanted
        .iter()
        .find(|(f, _)| f.form == "10-Q")
        .expect("the 10-Q");
    assert_eq!(
        quarterly.1,
        Sets {
            disclosure: true,
            supply: false,
            periodic: true,
            schedule13: false
        }
    );
    assert!(wanted.iter().any(|(f, s)| f.form == "424B5" && s.supply));
    assert!(!wanted.iter().any(|(f, _)| f.form == "10-K" || f.cik == 1));
    // Latest accepted first (the 10-Q of 2026-01-20, then the 8-K of 2026-01-14).
    assert_eq!(wanted[0].0.accession, "0000320193-26-000100");
    assert_eq!(wanted[1].0.accession, "0000320193-26-000013");
    let eight_ks = wanted.iter().filter(|(f, _)| f.form == "8-K").count();
    assert_eq!(eight_ks, 11);
    let later = select(&rows, 320_193, at("2026-03-02T00:00:00Z"));
    assert!(
        later
            .iter()
            .any(|(f, s)| f.form == "SCHEDULE 13G" && s.schedule13)
    );
    assert_eq!(
        latest(&rows, 320_193, &DISCLOSURE_FORMS, cutoff, DISCLOSURE_LIST).len(),
        15
    );
}

/// A file's row: the text decoded with the replacement, the sha256 of the bytes, an exhibit cut to
/// its first characters (counted as characters, not bytes); no acceptance, no row.
#[test]
fn a_document_row_keeps_the_bytes_hash_and_cuts_an_exhibit_by_characters() {
    let eight_k = filing(
        "0000320193-26-000010",
        "8-K",
        Some("2026-01-29T21:30:00Z"),
        "form8-k.htm",
    );
    let bytes = b"<html>caf\xc3\xa9 \xff</html>";
    let primary = document_row(
        &eight_k,
        Role::Primary,
        "form8-k.htm",
        Some("8-K"),
        bytes,
        7,
    )
    .expect("a row");
    assert_eq!(primary.content, "<html>café \u{fffd}</html>");
    assert_eq!(primary.source_sha256, sha256_hex(bytes));
    assert_eq!(
        (primary.bytes, primary.chars, primary.truncated),
        (20, 19, false)
    );
    assert_eq!(primary.available_at_ns, at("2026-01-29T21:30:00Z"));
    assert_eq!(
        primary.url,
        "https://www.sec.gov/Archives/edgar/data/320193/000032019326000010/form8-k.htm"
    );
    let long = "é".repeat(EXHIBIT_CHARS + 5);
    let exhibit = document_row(
        &eight_k,
        Role::Exhibit,
        "ex99.htm",
        Some("EX-99.1"),
        long.as_bytes(),
        7,
    )
    .expect("a row");
    assert!(exhibit.truncated);
    assert_eq!(exhibit.content.chars().count(), EXHIBIT_CHARS);
    assert_eq!(
        exhibit.chars,
        i64::try_from(EXHIBIT_CHARS + 5).expect("fits")
    );
    let unaccepted = filing("0000320193-26-000011", "8-K", None, "x.htm");
    assert!(document_row(&unaccepted, Role::Primary, "x.htm", None, b"x", 7).is_none());
}

struct TempDir(std::path::PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_lake() -> TempDir {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("sa-sec-documents-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    TempDir(dir)
}

/// The rows append once and read back by filer; a filing's files assemble with the causes of what
/// is missing (the record's, else not fetched); the combined text is the Python disclosures'.
#[test]
fn rows_append_once_and_a_filing_names_what_it_lacks() {
    let lake = temp_lake();
    let cik = 2488;
    let mut eight_k = filing(
        "0000002488-26-000045",
        "8-K",
        Some("2026-02-23T21:05:00Z"),
        "amd-20260223.htm",
    );
    eight_k.cik = cik;
    let index = amd_index();
    let rows = vec![
        document_row(
            &eight_k,
            Role::Primary,
            "amd-20260223.htm",
            Some("8-K"),
            b"  <p>Item 2.02 Results</p>\n",
            5,
        )
        .expect("primary"),
        document_row(
            &eight_k,
            Role::Index,
            &index_name(&eight_k.accession),
            None,
            index.as_bytes(),
            5,
        )
        .expect("index"),
        document_row(
            &eight_k,
            Role::Exhibit,
            "pressrelease.htm",
            Some("EX-99.1"),
            b"<p>Record revenue</p>",
            5,
        )
        .expect("exhibit"),
    ];
    let first = put(&lake.0, rows.clone(), 10).expect("put");
    assert_eq!((first.added, first.unchanged), (3, 0));
    let again = put(&lake.0, rows.clone(), 11).expect("put again");
    assert_eq!((again.added, again.unchanged), (0, 3));
    let held = read_filer(&lake.0, cik).expect("read");
    assert_eq!(held.len(), 3);
    assert_eq!(
        read_filer_years(&lake.0, cik, [2026, 2026]).expect("2026"),
        held
    );
    assert!(
        read_filer_years(&lake.0, cik, [2025])
            .expect("2025")
            .is_empty()
    );
    assert!(
        read_filer(&lake.0, cik + 1024)
            .expect("same bucket")
            .is_empty()
    );
    // The second declared exhibit (slides.htm) is not held: the record says why.
    let mut record = FilerRecord {
        cik,
        read_at_ns: 10,
        rule_version: RULE_VERSION.to_owned(),
        outcome: "PARTIAL".to_owned(),
        filings: BTreeMap::new(),
    };
    record.filings.insert(
        eight_k.accession.clone(),
        FilingRecord {
            form: "8-K".to_owned(),
            kept: vec![
                "amd-20260223.htm".to_owned(),
                index_name(&eight_k.accession),
                "pressrelease.htm".to_owned(),
            ],
            exhibits: Some(exhibit_names(
                &index,
                cik,
                &eight_k.accession,
                "amd-20260223.htm",
                EXHIBITS_PER_FILING,
            )),
            missing: BTreeMap::from([(
                "slides.htm".to_owned(),
                "SEC_DOCUMENT_HTTP_404".to_owned(),
            )]),
            parsed: None,
        },
    );
    let assembled = filing_documents(&eight_k, &held, Some(&record));
    assert!(!assembled.complete());
    assert_eq!(assembled.exhibits.len(), 1);
    assert_eq!(
        assembled.missing,
        [Missing {
            document: "slides.htm".to_owned(),
            role: Role::Exhibit,
            cause: "SEC_DOCUMENT_HTTP_404".to_owned(),
        }]
    );
    assert_eq!(
        assembled.combined().as_deref(),
        Some(
            "<p>Item 2.02 Results</p>\n\n<h6>[EXHIBIT pressrelease.htm]</h6>\n<p>Record revenue</p>"
        )
    );
    assert!(!record.filings[&eight_k.accession].complete("amd-20260223.htm", "8-K"));
    // Without a record: the cause is that nothing was fetched.
    let bare = filing_documents(&eight_k, &held, None);
    assert_eq!(bare.missing[0].cause, CAUSE_NOT_FETCHED);
    // Nothing held: the primary and the index are missing, the exhibits unknown.
    let none = filing_documents(&eight_k, &[], None);
    assert!(none.primary.is_none() && none.combined().is_none());
    assert_eq!(
        none.missing
            .iter()
            .map(|m| (m.role, m.cause.as_str()))
            .collect::<Vec<_>>(),
        [
            (Role::Primary, CAUSE_NOT_FETCHED),
            (Role::Index, CAUSE_INDEX_NOT_HELD)
        ]
    );
    // The record reads back as written.
    let text = serde_json::to_string(&record).expect("json");
    let back: FilerRecord = serde_json::from_str(&text).expect("a record");
    assert_eq!(back, record);
    let legacy: FilingRecord =
        serde_json::from_str(r#"{"form":"10-Q","kept":["q.htm"]}"#).expect("defaults");
    assert!(legacy.complete("q.htm", "10-Q") && legacy.missing.is_empty());
}

/// The segment-facts reader (T4.1-C `load_with`): a held primary comes back whole — not cut at the
/// exhibit cap — as its decoded text and the sha256 of the bytes SEC served; a listed filing whose
/// primary is not held is `None` with its cause kept (the record's, else not fetched).
#[test]
fn the_segment_reader_hands_whole_primaries_and_keeps_why_not() {
    use crate::company_us::segment_facts::{Document, Filing};
    let lake = temp_lake();
    let cik = 320_193;
    let mut quarterly = filing(
        "0000320193-26-000005",
        "10-Q",
        Some("2026-01-30T21:31:00Z"),
        "aapl-20251227.htm",
    );
    quarterly.cik = cik;
    // A primary longer than the exhibit cap, with an invalid byte.
    let mut bytes = "x".repeat(EXHIBIT_CHARS + 10).into_bytes();
    bytes.push(0xff);
    let row = document_row(
        &quarterly,
        Role::Primary,
        "aapl-20251227.htm",
        Some("10-Q"),
        &bytes,
        5,
    )
    .expect("a row");
    assert!(!row.truncated);
    put(&lake.0, vec![row], 10).expect("put");
    let mut record = FilerRecord {
        cik,
        read_at_ns: 10,
        rule_version: RULE_VERSION.to_owned(),
        outcome: "PARTIAL".to_owned(),
        filings: BTreeMap::new(),
    };
    record.filings.insert(
        "0000320193-25-000079".to_owned(),
        FilingRecord {
            form: "10-K".to_owned(),
            missing: BTreeMap::from([("aapl-20250927.htm".to_owned(), CAUSE_TOO_LARGE.to_owned())]),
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
    let listed = |accession: &str, filed: &str, document: &str| Filing {
        accession: accession.to_owned(),
        form: "10-Q".to_owned(),
        filed_date: filed.to_owned(),
        accepted_at: format!("{filed}T21:31:00+00:00"),
        archive_url: archive_url(cik, accession, document),
    };
    let mut reader = PrimaryReader::new(&lake.0);
    let held = reader
        .segment_document(
            cik,
            &listed("0000320193-26-000005", "2026-01-30", "aapl-20251227.htm"),
        )
        .expect("held");
    assert_eq!(held, Document::from_bytes(&bytes));
    assert_eq!(held.text.chars().count(), EXHIBIT_CHARS + 11);
    assert!(
        reader
            .segment_document(
                cik,
                &listed("0000320193-25-000079", "2025-10-31", "aapl-20250927.htm")
            )
            .is_none()
    );
    assert!(
        reader
            .segment_document(
                cik,
                &listed("0000320193-25-000071", "2025-08-01", "aapl-20250628.htm")
            )
            .is_none()
    );
    assert!(
        reader
            .segment_document(cik, &listed("0000320193-25-000070", "bad", "a.htm"))
            .is_none()
    );
    let causes: Vec<(&str, &str)> = reader
        .missing
        .iter()
        .map(|m| (m.accession.as_str(), m.cause.as_str()))
        .collect();
    assert_eq!(
        causes,
        [
            ("0000320193-25-000079", CAUSE_TOO_LARGE),
            ("0000320193-25-000071", CAUSE_NOT_FETCHED),
            ("0000320193-25-000070", CAUSE_FILING_DATE),
        ]
    );
}
