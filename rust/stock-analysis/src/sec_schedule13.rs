//! The structured Schedule 13D/G filings (`sec_schedule13.v1`, FINAL-FORM T4.1 —
//! `docs/research/2026-10-15-company-analysis-v1-contract-map.md` §2.6): each `SCHEDULE 13D`,
//! `SCHEDULE 13G` and `/A` filing a US filer in scope lists, as its primary XML
//! (`sec_documents.v1`, [`crate::sec_documents`]) states it — the Python
//! `stockbot/markets/us/sources/sec_schedule13.py` (`parse_schedule13_xml`, `fetch_major_holders`),
//! which requested the 40 latest on every analysis.
//!
//! * Parse ([`parse`], the Python `parse_schedule13_xml` field for field): the root must be
//!   `edgarSubmission`; each field is the **first** element in document order of its names with a
//!   non-blank text — the 13G and 13D spellings both (`issuerCik` · `issuerCIK`, `issuerCusip` ·
//!   `issuerCUSIP` · `issuerCusipNumber`, `reportingPersonBeneficiallyOwnedAggregateNumberOfShares`
//!   · `amountBeneficiallyOwned` · `aggregateAmountOwned`, `classPercent` · `percentOfClass`, …); the
//!   CUSIP only when the XML names exactly one (a multi-class filing is not one security's); a
//!   number as Python's `float` reads it, a non-finite one not stated; the event day as
//!   `MM/DD/YYYY` or `YYYY-MM-DD`; the issuer CIK when positive.
//! * Rows: one per filer × accession ([`Schedule13Row`]), the parse's [`Status`] beside the fields —
//!   a row that is not a holding (`XML_UNREADABLE`, `NOT_A_SCHEDULE`, `NO_REPORTER`) is kept so a
//!   reader of the filer's latest filings knows the file was read. Partition `market=US/bucket=<NN>`
//!   ([`crate::sec_filings::bucket_of`], CIK mod 64), merged per write ([`commit`]): a row is
//!   replaced only by a parse of another [`PARSER_REVISION`].
//! * Holders at a cutoff ([`holders_as_of`], the Python `fetch_major_holders`): of the filer's 40
//!   latest Schedule 13D/G accepted by the cutoff (`sec_filings.v1`), oldest first, each parsed
//!   holding whose subject is the filer (or not stated) — an `/A` takes the fields it leaves blank
//!   from the filing it amends (its `previousAccessionNumber`, else the one earlier holding of the
//!   same reporter) and replaces it; the holdings whose subject is the filer, latest filed first.
//!   A filing of the window with no row is named (not read yet), never dropped silently.
//! * The CUSIP the 13F link takes when the fails-to-deliver files name none ([`subject_cusips`]: the
//!   holders' distinct CUSIPs — the Python's second link takes it when exactly one).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use arrow::array::{Date32Array, Float64Array, Int64Array, ListArray, StringArray};
use arrow::record_batch::RecordBatch;
use quick_xml::Reader;
use quick_xml::events::Event;
use stock_lake::analysis_schema::{
    SEC_SCHEDULE13_DATASET, SEC_SCHEDULE13_V1, sec_schedule13_schema_v1,
};
use stock_lake::compaction::{DEFAULT_MIN_GRACE_NS, GcRequest, gc};

use crate::compute::{CommitReport, commit_one};
use crate::error::{Result, invalid};
use crate::ingest::read_committed;
use crate::sec_documents::{
    SCHEDULE13_DOCUMENTS, SCHEDULE13_FORMS, SecDocument, latest, list_read,
};
use crate::sec_filings::{self, FilingRow, WindowRead, bucket_of};
use crate::table::{Cell, Table, column, opt_date, opt_f64, opt_i64, opt_str, str_list};

/// The market.
pub const MARKET: &str = "US";
/// The source of every row.
pub const SOURCE_ID: &str = "sec_archives";
/// The parser's revision.
pub const PARSER_REVISION: &str = "sec_schedule13.2026-10-18.1";
/// The commit key.
const KEY_COLUMNS: [&str; 2] = ["cik", "accession"];
/// How long a quarantined writer's output is kept (the docstore's).
const QUARANTINE_GRACE_NS: i64 = 7 * 24 * 3_600 * 1_000_000_000;

/// The issuer's CIK, the 13G and 13D spellings.
const ISSUER_CIK_TAGS: [&str; 2] = ["issuerCik", "issuerCIK"];
/// The CUSIP, the 13G (`issuerCusip`, `issuerCusips/issuerCusipNumber`) and 13D (`issuerCUSIP`)
/// spellings.
const CUSIP_TAGS: [&str; 3] = ["issuerCusipNumber", "issuerCusip", "issuerCUSIP"];
/// The aggregate amount beneficially owned: the 13G spelling, the older one, the 13D spelling.
const SHARES_TAGS: [&str; 3] = [
    "reportingPersonBeneficiallyOwnedAggregateNumberOfShares",
    "amountBeneficiallyOwned",
    "aggregateAmountOwned",
];

/// What a parse found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Status {
    /// A holding.
    Parsed,
    /// The XML does not read (the Python `ET.ParseError`).
    XmlUnreadable,
    /// The root is not `edgarSubmission`.
    NotASchedule,
    /// No reporting (or filing) person is named.
    NoReporter,
}

impl Status {
    /// Its `status` code.
    pub fn code(self) -> &'static str {
        match self {
            Status::Parsed => "PARSED",
            Status::XmlUnreadable => "XML_UNREADABLE",
            Status::NotASchedule => "NOT_A_SCHEDULE",
            Status::NoReporter => "NO_REPORTER",
        }
    }

    /// The status of a `status` code.
    pub fn from_code(code: &str) -> Option<Status> {
        [
            Status::Parsed,
            Status::XmlUnreadable,
            Status::NotASchedule,
            Status::NoReporter,
        ]
        .into_iter()
        .find(|status| status.code() == code)
    }
}

/// What one XML states (module doc); every field `None` unless [`Status::Parsed`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Holding {
    /// The first reporting (or filing) person.
    pub reporter: Option<String>,
    /// Every reporting person, in order (else every filing person).
    pub reporters: Vec<String>,
    /// The subject's CIK, when positive.
    pub issuer_cik: Option<i64>,
    /// The subject's name.
    pub issuer_name: Option<String>,
    /// The subject's CUSIP when exactly one is named.
    pub cusip: Option<String>,
    /// Every distinct CUSIP named, upper case, sorted.
    pub cusips: Vec<String>,
    /// `securitiesClassTitle`.
    pub security_title: Option<String>,
    /// The event that requires the filing (Date32).
    pub event_date: Option<i32>,
    /// The aggregate amount beneficially owned.
    pub shares: Option<f64>,
    /// The percent of class.
    pub holding_pct: Option<f64>,
    /// `previousAccessionNumber` (an amendment's).
    pub previous_accession: Option<String>,
    /// `designateRulePursuantThisScheduleFiled` (13G).
    pub rule: Option<String>,
    /// Sole voting power.
    pub sole_voting_power: Option<f64>,
    /// Shared voting power.
    pub shared_voting_power: Option<f64>,
    /// Sole dispositive power.
    pub sole_dispositive_power: Option<f64>,
    /// Shared dispositive power.
    pub shared_dispositive_power: Option<f64>,
}

/// One element in document order: its local name and its own text (before its first child — the
/// `ElementTree` `.text`), trimmed.
struct Element {
    name: String,
    text: String,
}

/// `text` added to the open element's own text while no child of it has started.
fn push_text(open: &[(usize, bool)], out: &mut [Element], text: &str) {
    if let Some(&(at, false)) = open.last() {
        out[at].text.push_str(text);
    }
}

/// The elements of `xml` in document order, or why it does not read.
fn elements(xml: &str) -> std::result::Result<Vec<Element>, String> {
    let mut reader = Reader::from_str(xml);
    // Open elements: (index into `out`, a child has started).
    let mut open: Vec<(usize, bool)> = Vec::new();
    let mut out: Vec<Element> = Vec::new();
    let mut roots = 0_usize;
    loop {
        match reader.read_event() {
            Err(error) => return Err(format!("schedule 13 XML: {error}")),
            Ok(Event::Eof) => break,
            Ok(Event::Start(start)) => {
                if let Some(parent) = open.last_mut() {
                    parent.1 = true;
                } else {
                    roots += 1;
                }
                out.push(Element {
                    name: String::from_utf8_lossy(start.local_name().as_ref()).into_owned(),
                    text: String::new(),
                });
                open.push((out.len() - 1, false));
            }
            Ok(Event::Empty(empty)) => {
                if let Some(parent) = open.last_mut() {
                    parent.1 = true;
                } else {
                    roots += 1;
                }
                out.push(Element {
                    name: String::from_utf8_lossy(empty.local_name().as_ref()).into_owned(),
                    text: String::new(),
                });
            }
            Ok(Event::Text(chunk)) => {
                let text = chunk
                    .decode()
                    .map_err(|e| format!("schedule 13 XML: {e}"))?;
                if open.is_empty() && !text.trim().is_empty() {
                    return Err("schedule 13 XML: text outside the root".to_owned());
                }
                push_text(&open, &mut out, &text);
            }
            Ok(Event::CData(chunk)) => {
                let text = chunk
                    .decode()
                    .map_err(|e| format!("schedule 13 XML: {e}"))?;
                push_text(&open, &mut out, &text);
            }
            Ok(Event::GeneralRef(entity)) => {
                let resolved = if let Ok(Some(c)) = entity.resolve_char_ref() {
                    c.to_string()
                } else {
                    let name = entity
                        .decode()
                        .map_err(|e| format!("schedule 13 XML: {e}"))?;
                    match quick_xml::escape::resolve_xml_entity(&name) {
                        Some(resolved) => resolved.to_owned(),
                        // ElementTree refuses an undefined entity.
                        None => return Err(format!("schedule 13 XML: undefined entity &{name};")),
                    }
                };
                push_text(&open, &mut out, &resolved);
            }
            Ok(Event::End(_)) => {
                open.pop();
            }
            Ok(_) => {}
        }
    }
    if roots != 1 || !open.is_empty() {
        return Err("schedule 13 XML: not one root element".to_owned());
    }
    for element in &mut out {
        let trimmed = element.text.trim();
        if trimmed.len() != element.text.len() {
            element.text = trimmed.to_owned();
        }
    }
    Ok(out)
}

/// The first non-blank text among the elements named `names` (`_first_text`).
fn first_text(elements: &[Element], names: &[&str]) -> Option<String> {
    elements
        .iter()
        .find(|e| names.contains(&e.name.as_str()) && !e.text.is_empty())
        .map(|e| e.text.clone())
}

/// Underscores between digits removed (Python's numeric literals allow them); `None` when one is
/// elsewhere.
fn without_underscores(text: &str) -> Option<String> {
    if !text.contains('_') {
        return Some(text.to_owned());
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (i, c) in chars.iter().enumerate() {
        if *c == '_' {
            let between = i > 0
                && i + 1 < chars.len()
                && chars[i - 1].is_ascii_digit()
                && chars[i + 1].is_ascii_digit();
            if !between {
                return None;
            }
        } else {
            out.push(*c);
        }
    }
    Some(out)
}

/// A number as Python's `float` reads it, a non-finite one `None` (`_number`).
pub fn number(text: Option<&str>) -> Option<f64> {
    let text = without_underscores(text?.trim())?;
    text.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// An integer as Python's `int` reads it.
fn integer(text: &str) -> Option<i64> {
    let text = without_underscores(text.trim())?;
    let digits = text.strip_prefix('+').unwrap_or(&text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<i64>().ok()
}

/// The event day of `MM/DD/YYYY` or `YYYY-MM-DD` (one- or two-digit month and day, `strptime`'s
/// reading), Date32.
pub fn event_day(text: Option<&str>) -> Option<i32> {
    /// A run of digits of `widths` characters.
    fn part(p: &str, widths: std::ops::RangeInclusive<usize>) -> Option<u32> {
        if widths.contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()) {
            p.parse::<u32>().ok()
        } else {
            None
        }
    }
    /// The day of a year, month and day as written.
    fn day_of(y: &str, m: &str, d: &str) -> Option<i32> {
        let year = i32::try_from(part(y, 4..=4)?).ok()?;
        chrono::NaiveDate::from_ymd_opt(year, part(m, 1..=2)?, part(d, 1..=2)?)
            .map(crate::time::date32)
    }
    let text = text?.trim();
    let slashed: Vec<&str> = text.split('/').collect();
    if let [m, d, y] = slashed.as_slice()
        && let Some(day) = day_of(y, m, d)
    {
        return Some(day);
    }
    let dashed: Vec<&str> = text.split('-').collect();
    if let [y, m, d] = dashed.as_slice() {
        return day_of(y, m, d);
    }
    None
}

/// Parses one Schedule 13D/G primary XML (module doc).
pub fn parse(xml: &str) -> (Status, Holding) {
    let Ok(elements) = elements(xml) else {
        return (Status::XmlUnreadable, Holding::default());
    };
    if elements
        .first()
        .is_none_or(|root| root.name != "edgarSubmission")
    {
        return (Status::NotASchedule, Holding::default());
    }
    let first = |names: &[&str]| first_text(&elements, names);
    let Some(reporter) = first_text(&elements, &["reportingPersonName", "filingPersonName"]) else {
        return (Status::NoReporter, Holding::default());
    };
    let all = |name: &str| -> Vec<String> {
        elements
            .iter()
            .filter(|e| e.name == name && !e.text.is_empty())
            .map(|e| e.text.clone())
            .collect()
    };
    let mut reporters = all("reportingPersonName");
    if reporters.is_empty() {
        reporters = all("filingPersonName");
    }
    let cusips: BTreeSet<String> = elements
        .iter()
        .filter(|e| CUSIP_TAGS.contains(&e.name.as_str()) && !e.text.is_empty())
        .map(|e| e.text.to_uppercase())
        .collect();
    let cusip = (cusips.len() == 1)
        .then(|| cusips.iter().next().cloned())
        .flatten();
    let float = |names: &[&str]| number(first(names).as_deref());
    let holding = Holding {
        reporter: Some(reporter),
        reporters,
        issuer_cik: first_text(&elements, &ISSUER_CIK_TAGS)
            .and_then(|t| integer(&t))
            .filter(|cik| *cik > 0),
        issuer_name: first_text(&elements, &["issuerName"]),
        cusip,
        cusips: cusips.into_iter().collect(),
        security_title: first_text(&elements, &["securitiesClassTitle"]),
        event_date: event_day(
            first_text(
                &elements,
                &["eventDateRequiresFilingThisStatement", "dateOfEvent"],
            )
            .as_deref(),
        ),
        shares: float(&SHARES_TAGS[..]),
        holding_pct: float(&["classPercent", "percentOfClass"][..]),
        previous_accession: first_text(&elements, &["previousAccessionNumber"]),
        rule: first_text(&elements, &["designateRulePursuantThisScheduleFiled"]),
        sole_voting_power: float(&["soleVotingPower", "solePowerOrDirectToVote"][..]),
        shared_voting_power: float(&["sharedVotingPower", "sharedPowerOrDirectToVote"][..]),
        sole_dispositive_power: float(&["soleDispositivePower", "solePowerOrDirectToDispose"][..]),
        shared_dispositive_power: float(
            &["sharedDispositivePower", "sharedPowerOrDirectToDispose"][..],
        ),
    };
    (Status::Parsed, holding)
}

/// One `sec_schedule13.v1` row (the schema's doc).
#[derive(Clone, Debug, PartialEq)]
pub struct Schedule13Row {
    /// The filer whose list names the filing.
    pub cik: i64,
    /// The accession number.
    pub accession: String,
    /// The form (`SCHEDULE 13G/A` …).
    pub form: String,
    /// The filing day (Date32).
    pub filing_date: i32,
    /// The filing's SEC acceptance, UTC ns.
    pub available_at_ns: i64,
    /// The XML's file name.
    pub document: String,
    /// sha256 of the XML's bytes (its `sec_documents.v1` row).
    pub document_sha256: String,
    /// What the parse found.
    pub status: Status,
    /// The fields ([`Holding`]).
    pub holding: Holding,
    /// [`PARSER_REVISION`] of the parse.
    pub parser_revision: String,
    /// When it was parsed, UTC ns.
    pub computed_at_ns: i64,
}

/// The row of a Schedule 13D/G filing's primary XML `document` (its `sec_documents.v1` row) parsed
/// at `computed_at_ns`.
pub fn row_of(document: &SecDocument, computed_at_ns: i64) -> Schedule13Row {
    let (status, holding) = parse(&document.content);
    Schedule13Row {
        cik: document.cik,
        accession: document.accession.clone(),
        form: document.form.clone(),
        filing_date: document.filing_date,
        available_at_ns: document.available_at_ns,
        document: document.document.clone(),
        document_sha256: document.source_sha256.clone(),
        status,
        holding,
        parser_revision: PARSER_REVISION.to_owned(),
        computed_at_ns,
    }
}

/// `market=US/bucket=<NN>` (the `sec_filings` bucket).
pub fn partition(bucket: u32) -> String {
    sec_filings::partition(bucket)
}

/// The batch of `rows` (in the order given).
///
/// # Errors
///
/// A row the contract refuses.
pub fn batch(rows: &[Schedule13Row]) -> Result<RecordBatch> {
    let table = Table::new(sec_schedule13_schema_v1());
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let mut c = table.row();
        let s = |v: &str| Cell::Str(v.to_string());
        let o = |v: &Option<String>| Cell::opt_str(v.clone());
        let h = &r.holding;
        table.set(&mut c, "market", s(MARKET))?;
        table.set(&mut c, "cik", Cell::I64(r.cik))?;
        table.set(&mut c, "accession", s(&r.accession))?;
        table.set(&mut c, "form", s(&r.form))?;
        table.set(&mut c, "filing_date", Cell::Date(r.filing_date))?;
        table.set(&mut c, "available_at_ns", Cell::I64(r.available_at_ns))?;
        table.set(&mut c, "document", s(&r.document))?;
        table.set(&mut c, "document_sha256", s(&r.document_sha256))?;
        table.set(&mut c, "status", s(r.status.code()))?;
        table.set(&mut c, "reporter", o(&h.reporter))?;
        table.set(&mut c, "reporters", Cell::StrList(h.reporters.clone()))?;
        table.set(&mut c, "issuer_cik", Cell::opt_i64(h.issuer_cik))?;
        table.set(&mut c, "issuer_name", o(&h.issuer_name))?;
        table.set(&mut c, "cusip", o(&h.cusip))?;
        table.set(&mut c, "cusips", Cell::StrList(h.cusips.clone()))?;
        table.set(&mut c, "security_title", o(&h.security_title))?;
        table.set(&mut c, "event_date", Cell::opt_date(h.event_date))?;
        table.set(&mut c, "shares", Cell::opt_f64(h.shares))?;
        table.set(&mut c, "holding_pct", Cell::opt_f64(h.holding_pct))?;
        table.set(&mut c, "previous_accession", o(&h.previous_accession))?;
        table.set(&mut c, "rule", o(&h.rule))?;
        table.set(
            &mut c,
            "sole_voting_power",
            Cell::opt_f64(h.sole_voting_power),
        )?;
        table.set(
            &mut c,
            "shared_voting_power",
            Cell::opt_f64(h.shared_voting_power),
        )?;
        table.set(
            &mut c,
            "sole_dispositive_power",
            Cell::opt_f64(h.sole_dispositive_power),
        )?;
        table.set(
            &mut c,
            "shared_dispositive_power",
            Cell::opt_f64(h.shared_dispositive_power),
        )?;
        table.set(&mut c, "source_id", s(SOURCE_ID))?;
        table.set(&mut c, "parser_revision", s(&r.parser_revision))?;
        table.set(&mut c, "computed_at_ns", Cell::I64(r.computed_at_ns))?;
        out.push(c);
    }
    table.batch(&out)
}

/// The rows of one batch.
///
/// # Errors
///
/// A column the contract does not have, or a status it does not know.
pub fn rows_of(batch: &RecordBatch) -> Result<Vec<Schedule13Row>> {
    let s = |name: &str| column::<StringArray>(batch, name);
    let f = |name: &str| column::<Float64Array>(batch, name);
    let (accession, form, document, sha, status) = (
        s("accession")?,
        s("form")?,
        s("document")?,
        s("document_sha256")?,
        s("status")?,
    );
    let (reporter, issuer_name, cusip, title, previous, rule, parser) = (
        s("reporter")?,
        s("issuer_name")?,
        s("cusip")?,
        s("security_title")?,
        s("previous_accession")?,
        s("rule")?,
        s("parser_revision")?,
    );
    let (shares, pct, sole_vote, shared_vote, sole_dispose, shared_dispose) = (
        f("shares")?,
        f("holding_pct")?,
        f("sole_voting_power")?,
        f("shared_voting_power")?,
        f("sole_dispositive_power")?,
        f("shared_dispositive_power")?,
    );
    let cik = column::<Int64Array>(batch, "cik")?;
    let available = column::<Int64Array>(batch, "available_at_ns")?;
    let issuer_cik = column::<Int64Array>(batch, "issuer_cik")?;
    let computed = column::<Int64Array>(batch, "computed_at_ns")?;
    let filed = column::<Date32Array>(batch, "filing_date")?;
    let event = column::<Date32Array>(batch, "event_date")?;
    let reporters = column::<ListArray>(batch, "reporters")?;
    let cusips = column::<ListArray>(batch, "cusips")?;
    let owned = |array: &StringArray, k: usize| opt_str(array, k).map(str::to_owned);
    let mut out = Vec::with_capacity(batch.num_rows());
    for k in 0..batch.num_rows() {
        let code = status.value(k);
        out.push(Schedule13Row {
            cik: cik.value(k),
            accession: accession.value(k).to_owned(),
            form: form.value(k).to_owned(),
            filing_date: filed.value(k),
            available_at_ns: available.value(k),
            document: document.value(k).to_owned(),
            document_sha256: sha.value(k).to_owned(),
            status: Status::from_code(code)
                .ok_or_else(|| invalid(format!("sec_schedule13: unknown status {code:?}")))?,
            holding: Holding {
                reporter: owned(reporter, k),
                reporters: str_list(reporters, k),
                issuer_cik: opt_i64(issuer_cik, k),
                issuer_name: owned(issuer_name, k),
                cusip: owned(cusip, k),
                cusips: str_list(cusips, k),
                security_title: owned(title, k),
                event_date: opt_date(event, k),
                shares: opt_f64(shares, k),
                holding_pct: opt_f64(pct, k),
                previous_accession: owned(previous, k),
                rule: owned(rule, k),
                sole_voting_power: opt_f64(sole_vote, k),
                shared_voting_power: opt_f64(shared_vote, k),
                sole_dispositive_power: opt_f64(sole_dispose, k),
                shared_dispositive_power: opt_f64(shared_dispose, k),
            },
            parser_revision: parser.value(k).to_owned(),
            computed_at_ns: computed.value(k),
        });
    }
    Ok(out)
}

/// The current generation of one bucket and its rows.
fn held(lake: &Path, bucket: u32) -> Result<(Option<u64>, Vec<Schedule13Row>)> {
    let Some((generation, batches)) =
        read_committed(lake, SEC_SCHEDULE13_DATASET, &partition(bucket))?
    else {
        return Ok((None, Vec::new()));
    };
    let mut out = Vec::new();
    for batch in &batches {
        out.extend(rows_of(batch)?);
    }
    Ok((Some(generation), out))
}

/// Every row of one bucket (empty when nothing is committed).
///
/// # Errors
///
/// The partition cannot be read or did not verify.
pub fn read(lake: &Path, bucket: u32) -> Result<Vec<Schedule13Row>> {
    Ok(held(lake, bucket)?.1)
}

/// Every row of `cik` (its bucket read once).
///
/// # Errors
///
/// The partition cannot be read or did not verify.
pub fn read_filer(lake: &Path, cik: i64) -> Result<Vec<Schedule13Row>> {
    Ok(read(lake, bucket_of(cik))?
        .into_iter()
        .filter(|row| row.cik == cik)
        .collect())
}

/// `held` with `fresh` merged in (module doc): a key held keeps its row unless the fresh one is of
/// another parser revision. Ordered by CIK, then acceptance, then accession.
pub fn merge(held: Vec<Schedule13Row>, fresh: Vec<Schedule13Row>) -> Vec<Schedule13Row> {
    let mut rows: BTreeMap<(i64, String), Schedule13Row> = BTreeMap::new();
    for row in held {
        rows.insert((row.cik, row.accession.clone()), row);
    }
    for row in fresh {
        let key = (row.cik, row.accession.clone());
        let replace = rows
            .get(&key)
            .is_none_or(|kept| kept.parser_revision != row.parser_revision);
        if replace {
            rows.insert(key, row);
        }
    }
    let mut out: Vec<Schedule13Row> = rows.into_values().collect();
    out.sort_by(|a, b| {
        (a.cik, a.available_at_ns, &a.accession).cmp(&(b.cik, b.available_at_ns, &b.accession))
    });
    out
}

/// Merges `fresh` into one bucket ([`merge`]) and commits it (unchanged content writes nothing),
/// then collects the generations before the one it superseded once past the lake's grace; `None`
/// when `fresh` is empty.
///
/// # Errors
///
/// A row of another bucket; a partition that cannot be read; a row the contract refuses; the lake
/// refused the commit.
pub fn commit(
    lake: &Path,
    bucket: u32,
    fresh: Vec<Schedule13Row>,
    now_ns: i64,
) -> Result<Option<CommitReport>> {
    if fresh.is_empty() {
        return Ok(None);
    }
    if let Some(row) = fresh.iter().find(|row| bucket_of(row.cik) != bucket) {
        return Err(invalid(format!(
            "sec_schedule13: CIK {} is not of bucket {bucket}",
            row.cik
        )));
    }
    let (superseded, rows) = held(lake, bucket)?;
    let report = commit_one(
        lake,
        SEC_SCHEDULE13_DATASET,
        SEC_SCHEDULE13_V1,
        &partition(bucket),
        batch(&merge(rows, fresh))?,
        &KEY_COLUMNS,
        &[format!("rule:{PARSER_REVISION}")],
    )?;
    if report.written {
        let partition = partition(bucket);
        let pinned: Vec<u64> = superseded.into_iter().collect();
        // A failed collection leaves files, never rows: the next commit collects them.
        let _ = gc(&GcRequest {
            root: lake,
            dataset: SEC_SCHEDULE13_DATASET,
            partition: &partition,
            grace_ns: DEFAULT_MIN_GRACE_NS,
            min_grace_ns: DEFAULT_MIN_GRACE_NS,
            quarantine_grace_ns: QUARANTINE_GRACE_NS,
            now_ns,
            pinned: &pinned,
        });
    }
    Ok(Some(report))
}

// ── holders at a cutoff (`fetch_major_holders`) ─────────────────────────────

/// One holder of the filer at a cutoff (the contract's `MajorHolderChange`, typed).
#[derive(Clone, Debug, PartialEq)]
pub struct Holder {
    /// The filing that states the holding now (an amendment's own accession).
    pub accession: String,
    /// Its form.
    pub form: String,
    /// Its filing day (Date32).
    pub filing_date: i32,
    /// Its SEC acceptance, UTC ns.
    pub available_at_ns: i64,
    /// The reporter.
    pub reporter: String,
    /// The fields after the amendment chain (module doc); `issuer_cik` is the filer's.
    pub holding: Holding,
}

/// What the amendment chain over a window found ([`chain`]); every list latest filed first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chained {
    /// The holders, latest filed first (the Python `major_holders`).
    pub holders: Vec<Holder>,
    /// Of the window, the filings with no row (not read yet — the fetcher's record says why).
    pub not_read: Vec<String>,
    /// Of the window, the filings whose XML gave no holding, with the status code.
    pub unreadable: Vec<(String, &'static str)>,
    /// Of the window, the filings whose subject is another company (the filer's own holdings).
    pub other_issuer: Vec<String>,
}

/// The Schedule 13D/G of one filer at a cutoff ([`holders_as_of`]).
#[derive(Clone, Debug, PartialEq)]
pub struct HoldersRead {
    /// The chain over the window.
    pub chained: Chained,
    /// The window: the latest [`SCHEDULE13_DOCUMENTS`] Schedule 13D/G accepted by the cutoff, latest
    /// first.
    pub window: Vec<String>,
    /// Whether the filer's list is held over the window ([`crate::sec_documents::list_read`]).
    pub list: WindowRead,
}

/// The fields of `row` with the blanks taken from `previous` (an amendment's chain).
fn amended(row: &Holding, previous: &Holding) -> Holding {
    let pick_s = |a: &Option<String>, b: &Option<String>| a.clone().or_else(|| b.clone());
    let pick_f = |a: Option<f64>, b: Option<f64>| a.or(b);
    Holding {
        reporter: row.reporter.clone(),
        reporters: row.reporters.clone(),
        issuer_cik: row.issuer_cik.or(previous.issuer_cik),
        issuer_name: row.issuer_name.clone(),
        cusip: pick_s(&row.cusip, &previous.cusip),
        cusips: row.cusips.clone(),
        security_title: pick_s(&row.security_title, &previous.security_title),
        event_date: row.event_date.or(previous.event_date),
        shares: pick_f(row.shares, previous.shares),
        holding_pct: pick_f(row.holding_pct, previous.holding_pct),
        previous_accession: row.previous_accession.clone(),
        rule: pick_s(&row.rule, &previous.rule),
        sole_voting_power: pick_f(row.sole_voting_power, previous.sole_voting_power),
        shared_voting_power: pick_f(row.shared_voting_power, previous.shared_voting_power),
        sole_dispositive_power: pick_f(row.sole_dispositive_power, previous.sole_dispositive_power),
        shared_dispositive_power: pick_f(
            row.shared_dispositive_power,
            previous.shared_dispositive_power,
        ),
    }
}

/// The holders of `cik` from `window` (the latest filings, latest first) and the filer's `rows`
/// (the Python `fetch_major_holders` chain, module doc).
pub fn chain(cik: i64, window: &[&FilingRow], rows: &[Schedule13Row]) -> Chained {
    type Key = (String, Option<String>, Option<String>);
    let by_accession: BTreeMap<&str, &Schedule13Row> = rows
        .iter()
        .filter(|row| row.cik == cik)
        .map(|row| (row.accession.as_str(), row))
        .collect();
    let (mut not_read, mut unreadable, mut other) = (Vec::new(), Vec::new(), Vec::new());
    // The Python `states` dict: insertion order kept, a key written again keeps its place.
    let mut states: Vec<(Key, Holder)> = Vec::new();
    let mut chained: BTreeMap<String, Holder> = BTreeMap::new();
    for filing in window.iter().rev() {
        let Some(row) = by_accession.get(filing.accession.as_str()) else {
            not_read.push(filing.accession.clone());
            continue;
        };
        if row.status != Status::Parsed {
            unreadable.push((filing.accession.clone(), row.status.code()));
            continue;
        }
        let Some(reporter) = row.holding.reporter.clone() else {
            unreadable.push((filing.accession.clone(), Status::NoReporter.code()));
            continue;
        };
        if row.holding.issuer_cik.is_some_and(|issuer| issuer != cik) {
            other.push(filing.accession.clone());
            continue;
        }
        let amendment = filing.form.ends_with("/A");
        let mut previous = row
            .holding
            .previous_accession
            .as_deref()
            .and_then(|accession| chained.get(accession))
            .cloned();
        if previous.is_none() && amendment {
            let same: Vec<&Holder> = states
                .iter()
                .map(|(_, holder)| holder)
                .filter(|holder| holder.reporter == reporter)
                .collect();
            previous = (same.len() == 1).then(|| same[0].clone());
        }
        let mut holding = row.holding.clone();
        if let Some(previous) = previous.as_ref().filter(|_| amendment) {
            holding = amended(&row.holding, &previous.holding);
            let gone: Key = (
                previous.reporter.clone(),
                previous.holding.cusip.clone(),
                previous.holding.security_title.clone(),
            );
            states.retain(|(key, _)| *key != gone);
        }
        let holder = Holder {
            accession: filing.accession.clone(),
            form: filing.form.clone(),
            filing_date: filing.filing_date,
            available_at_ns: row.available_at_ns,
            reporter: reporter.clone(),
            holding,
        };
        let key: Key = (
            reporter,
            holder.holding.cusip.clone(),
            holder.holding.security_title.clone(),
        );
        match states.iter_mut().find(|(held, _)| *held == key) {
            Some(slot) => slot.1 = holder.clone(),
            None => states.push((key, holder.clone())),
        }
        chained.insert(holder.accession.clone(), holder);
    }
    let mut holders: Vec<Holder> = states
        .into_iter()
        .map(|(_, holder)| holder)
        .filter(|holder| holder.holding.issuer_cik == Some(cik))
        .collect();
    // Python's `sorted(..., reverse=True)` on the filing day keeps the insertion order of a tie.
    holders.sort_by(|a, b| b.filing_date.cmp(&a.filing_date));
    not_read.reverse();
    unreadable.reverse();
    other.reverse();
    Chained {
        holders,
        not_read,
        unreadable,
        other_issuer: other,
    }
}

/// The Schedule 13D/G holders of `cik` at `cutoff_ns` (module doc): `sec_filings.v1` and
/// `sec_filers.v1` of the filer's bucket and its `sec_schedule13.v1` rows, each read once.
///
/// # Errors
///
/// A partition that cannot be read.
pub fn holders_as_of(lake: &Path, cik: i64, cutoff_ns: i64) -> Result<HoldersRead> {
    let bucket = bucket_of(cik);
    let listed = sec_filings::read_filings(lake, bucket)?;
    let filers = sec_filings::read_filers(lake, bucket)?;
    let window = latest(
        &listed,
        cik,
        &SCHEDULE13_FORMS,
        cutoff_ns,
        SCHEDULE13_DOCUMENTS,
    );
    let list = list_read(&filers, cik, &window, SCHEDULE13_DOCUMENTS, cutoff_ns);
    let rows = if window.is_empty() {
        Vec::new()
    } else {
        read_filer(lake, cik)?
    };
    Ok(HoldersRead {
        chained: chain(cik, &window, &rows),
        window: window.iter().map(|f| f.accession.clone()).collect(),
        list,
    })
}

/// The holders' distinct CUSIPs (the Python's second 13F link takes the CUSIP when there is
/// exactly one).
pub fn subject_cusips(read: &HoldersRead) -> BTreeSet<String> {
    read.chained
        .holders
        .iter()
        .filter_map(|holder| holder.holding.cusip.clone())
        .filter(|cusip| !cusip.trim().is_empty())
        .collect()
}

#[cfg(test)]
mod tests;
