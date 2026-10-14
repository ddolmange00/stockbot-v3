//! SEC Form N-PORT data sets → `relations.v1` `source=sec_nport` (fund/ETF → holding edges): the
//! Rust port of `stockbot_io.providers.us.sec_nport` (Python memory inventory §2 #17, lead 6e
//! 2026-10-15). The Python held every holding as a dict and a pending closure — 4.87 KB a
//! holding, the 10-11 run's 6.4 GB; here nothing is held per holding.
//!
//! * Source (keyless, a contact User-Agent): `…/form-n-port-data-sets/<YYYY>q<N>_nport.zip`, one
//!   data set per calendar quarter of filings (the 2026q3 zip: 462 MB, 14,066 submissions,
//!   5,627,083 holding rows). Column meanings: SEC `nport_readme.pdf`.
//! * Staging ([`load`]): the five tables into a SQLite file with the Python's own SQL — the
//!   winner rule (one filing per (series or registrant, report date): the latest `FILING_DATE`,
//!   then the larger accession), the winners' holdings, the identifiers reduced to one ISIN and
//!   one ticker a holding. Read row by row from the zip ([`Tsv`], Python `csv` semantics).
//! * Edges ([`edges`]): the holdings of the fund series whose class tickers resolve
//!   ([`resolve_funds`]) → `STAKE` from `nport_series:<SERIES_ID>` to the issuer's node
//!   ([`dst_node`]); the holding's ticker resolved once per distinct ticker; weight = the
//!   percentage of net assets as printed ([`exact_decimal`]); attrs = every non-empty source field
//!   ([`attrs_json`]). Streamed from the SQLite cursor in chunks.
//! * Partition: `source=sec_nport/period=<filing quarter>` (`stock_domain::lake::
//!   relations_quarter_segment`) — the quarter of the filing's `FILING_DATE`, the data set's own
//!   quarter for a filing whose date does not read (counted).
//! * Commit ([`commit_quarter`]): onto the committed partition, edge by edge — unchanged =
//!   held, changed = the next revision (`supersedes` the latest), new = revision 0 — with a
//!   compact map of the committed edges (key, revision, content digest) instead of their rows;
//!   a data set whose revision the partition's lineage already holds is not read again.
//!
//! Availability: the zip's `Last-Modified` when not after the receipt, else the receipt.
//! Text rules are Python's, so the rows are the Python rows: `str.strip`/`str.split` whitespace
//! ([`py_space`]), `Decimal(...).normalize()` ([`exact_decimal`]), `day_of` ([`day_of`]),
//! `node` ([`node`]) and the lake's canonical JSON.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Seek};
use std::path::Path;

use arrow::array::RecordBatch;
use chrono::{Datelike, NaiveDate};
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use stock_analysis::relations_lake::edge_id;
use stock_domain::canonical::{
    RELATIONS_DATASET, RelationRow, relations_batch, validate_partition,
    validate_relations_batches, visit_relation_rows,
};
use stock_domain::lake::relations_quarter_segment;
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::layout;
use stock_lake::reader::{Verify, read_manifest_at, read_partition};
use stock_lake::schema::RELATIONS_V1;

/// The `relations.v1` source (the partition's `source=`).
pub const SOURCE_ID: &str = "sec_nport";
/// The producer's version (the Python's was 1.1.0; same rows, filing-quarter partitions).
pub const PROVIDER_VERSION: &str = "2.0.0";
/// The writer recorded on a commit.
pub const WRITER: &str = "stock_filings_sec_nport";
/// The data set of quarter `q` is `<this><q>_nport.zip`.
pub const DATA_SET_URL_PREFIX: &str = "https://www.sec.gov/files/dera/data/form-n-port-data-sets/";
/// The page listing the published data sets.
pub const LISTING_URL: &str =
    "https://www.sec.gov/data-research/sec-markets-data/form-n-port-data-sets";
/// SEC's fund series → class ticker list.
pub const MF_TICKERS_URL: &str = "https://www.sec.gov/files/company_tickers_mf.json";
/// The relation kind and the source's label of it.
pub const RELATION_KIND: &str = "STAKE";
/// `source_relation_kind` of every edge.
pub const SOURCE_RELATION_KIND: &str = "N-PORT holding";
/// The holding columns staged, in the Python's order.
pub const HOLDING_COLUMNS: [&str; 15] = [
    "accession_number",
    "holding_id",
    "issuer_name",
    "issuer_lei",
    "issuer_title",
    "issuer_cusip",
    "balance",
    "unit",
    "currency_code",
    "currency_value",
    "percentage",
    "payoff_profile",
    "asset_cat",
    "issuer_type",
    "investment_country",
];
/// Edges per Arrow batch.
pub const EDGE_CHUNK: usize = 65_536;
/// `stock_domain::numeric` — the most decimal places a scaled value carries.
pub const MAX_SCALE: u32 = 18;

// ── Python's text rules ─────────────────────────────────────────────────────────────────────

/// Python's `str.isspace()` — what `str.strip()` and `str.split()` drop: Unicode `White_Space`
/// and the information separators U+001C–U+001F.
pub fn py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// Python's `str(value).strip()` (`as_text`).
pub fn py_strip(text: &str) -> &str {
    text.trim_matches(py_space)
}

/// `node(namespace, identifier)`: `<ns>:<id>` with the identifier's whitespace runs as one space
/// (Python `" ".join(identifier.split())`); `None` for a blank identifier.
pub fn node(namespace: &str, identifier: &str) -> Option<String> {
    let cleaned = identifier
        .split(py_space)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    (!cleaned.is_empty()).then(|| format!("{namespace}:{cleaned}"))
}

fn py_isalnum(text: &str) -> bool {
    !text.is_empty() && text.chars().all(char::is_alphanumeric)
}

/// The issuer's node: CUSIP (nine alphanumerics, not all zeros), else ISIN (twelve), else LEI
/// (twenty), else its name (else its title, else `unknown`) — Python `_dst_node`.
pub fn dst_node(cusip: &str, isin: &str, lei: &str, name: &str, title: &str) -> String {
    let cusip = py_strip(cusip).to_uppercase();
    if cusip.chars().count() == 9 && py_isalnum(&cusip) && cusip != "000000000" {
        return format!("cusip:{cusip}");
    }
    let isin = py_strip(isin).to_uppercase();
    if isin.chars().count() == 12 && py_isalnum(&isin) {
        return format!("isin:{isin}");
    }
    let lei = py_strip(lei).to_uppercase();
    if lei.chars().count() == 20 && py_isalnum(&lei) {
        return format!("lei:{lei}");
    }
    let name = py_strip(name);
    let title = py_strip(title);
    let label = if !name.is_empty() {
        name
    } else if !title.is_empty() {
        title
    } else {
        "unknown"
    };
    node("name", label).unwrap_or_else(|| "name:unknown".to_string())
}

/// `day_of`: `YYYY-MM-DD` (the first ten characters), `YYYYMMDD` (the first eight),
/// `DD-MON-YYYY` (SEC's data set form, `24-APR-2026`), `M/D/YYYY` — the Python `strptime`
/// shapes (a month or day of one or two digits) — else `None`.
pub fn day_of(text: &str) -> Option<NaiveDate> {
    let raw = py_strip(text);
    if raw.is_empty() {
        return None;
    }
    let head: String = raw.chars().take(10).collect();
    if let Some(day) = strptime(
        &head,
        &[
            Part::Year,
            Part::Lit('-'),
            Part::Month,
            Part::Lit('-'),
            Part::Day,
        ],
    ) {
        return Some(day);
    }
    let head: String = raw.chars().take(8).collect();
    if let Some(day) = strptime(&head, &[Part::Year, Part::Month, Part::Day]) {
        return Some(day);
    }
    if let Some(found) = day_mon_year(raw) {
        return found;
    }
    strptime(
        raw,
        &[
            Part::Month,
            Part::Lit('/'),
            Part::Day,
            Part::Lit('/'),
            Part::Year,
        ],
    )
}

#[derive(Clone, Copy)]
enum Part {
    Year,
    Month,
    Day,
    Lit(char),
}

/// Python `strptime` for `%Y`, `%m`, `%d` and literals: `%Y` four digits, `%m`
/// `1[0-2]|0[1-9]|[1-9]`, `%d` `3[01]|[12]\d|0[1-9]|[1-9]| [1-9]`, tried in that order with
/// backtracking, the whole text consumed, the date valid.
fn strptime(text: &str, parts: &[Part]) -> Option<NaiveDate> {
    fn walk(chars: &[char], parts: &[Part], fields: [u32; 3]) -> Option<NaiveDate> {
        let Some((part, rest)) = parts.split_first() else {
            return if chars.is_empty() {
                NaiveDate::from_ymd_opt(fields[0] as i32, fields[1], fields[2])
            } else {
                None
            };
        };
        let digit = |c: &char| c.is_ascii_digit();
        let value = |s: &[char]| -> u32 {
            s.iter()
                .filter(|c| c.is_ascii_digit())
                .fold(0, |acc, c| acc * 10 + c.to_digit(10).unwrap_or(0))
        };
        match part {
            Part::Lit(lit) => match chars.first() {
                Some(c) if c == lit => walk(&chars[1..], rest, fields),
                _ => None,
            },
            Part::Year => {
                if chars.len() >= 4 && chars[..4].iter().all(digit) {
                    let mut next = fields;
                    next[0] = value(&chars[..4]);
                    walk(&chars[4..], rest, next)
                } else {
                    None
                }
            }
            Part::Month | Part::Day => {
                let month = matches!(part, Part::Month);
                let index = if month { 1 } else { 2 };
                for alternative in 0..if month { 3 } else { 5 } {
                    let Some(width) = alternative_width(month, alternative, chars) else {
                        continue;
                    };
                    let mut next = fields;
                    next[index] = value(&chars[..width]);
                    if let Some(day) = walk(&chars[width..], rest, next) {
                        return Some(day);
                    }
                }
                None
            }
        }
    }
    let chars: Vec<char> = text.chars().collect();
    walk(&chars, parts, [0, 0, 0])
}

/// The width alternative `alternative` of `%m` (`1[0-2]|0[1-9]|[1-9]`) or `%d`
/// (`3[01]|[12]\d|0[1-9]|[1-9]| [1-9]`) takes from the front of `s`, if it matches.
fn alternative_width(month: bool, alternative: usize, s: &[char]) -> Option<usize> {
    let at = |i: usize| s.get(i).copied();
    let within = |i: usize, low: char, high: char| at(i).is_some_and(|c| (low..=high).contains(&c));
    let two = match (month, alternative) {
        (true, 0) => at(0) == Some('1') && within(1, '0', '2'),
        (true, 1) => at(0) == Some('0') && within(1, '1', '9'),
        (true, 2) | (false, 3) => return within(0, '1', '9').then_some(1),
        (false, 0) => at(0) == Some('3') && within(1, '0', '1'),
        (false, 1) => (at(0) == Some('1') || at(0) == Some('2')) && within(1, '0', '9'),
        (false, 2) => at(0) == Some('0') && within(1, '1', '9'),
        (false, 4) => at(0) == Some(' ') && within(1, '1', '9'),
        _ => false,
    };
    two.then_some(2)
}

/// `^(\d{1,2})-([A-Za-z]{3})-(\d{4})$` → `Some(date or None)` (an impossible date is `None`,
/// not another shape); `None` when the shape does not match.
fn day_mon_year(raw: &str) -> Option<Option<NaiveDate>> {
    const MONTHS: [&str; 12] = [
        "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
    ];
    let mut parts = raw.split('-');
    let (day, month, year) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some()
        || !(1..=2).contains(&day.len())
        || !day.bytes().all(|b| b.is_ascii_digit())
        || month.len() != 3
        || !month.bytes().all(|b| b.is_ascii_alphabetic())
        || year.len() != 4
        || !year.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let month = MONTHS
        .iter()
        .position(|m| m.eq_ignore_ascii_case(month))
        .map(|i| i as u32 + 1);
    Some(month.and_then(|m| NaiveDate::from_ymd_opt(year.parse().ok()?, m, day.parse().ok()?)))
}

/// `exact_decimal`: the printed number as `(raw, scale)` — Python `Decimal(text).normalize()`
/// (28 significant digits, half-even), the trailing zeros dropped, a scale of at most
/// [`MAX_SCALE`] and a raw inside `i64`; else `None` (blank, not a number, not finite, too fine,
/// too large).
pub fn exact_decimal(text: &str) -> Option<(i64, u8)> {
    let (negative, mut digits, mut exponent) = parse_decimal(py_strip(text))?;
    // Leading zeros carry nothing.
    let first = digits.iter().position(|d| *d != 0);
    let Some(first) = first else {
        return Some((0, 0));
    };
    digits.drain(..first);
    if digits.len() > 28 {
        let dropped = digits.split_off(28);
        exponent += dropped.len() as i64;
        let tail_nonzero = dropped[1..].iter().any(|d| *d != 0);
        let round_up = match dropped[0] {
            0..=4 => false,
            5 if !tail_nonzero => digits.last().is_some_and(|d| d % 2 == 1),
            _ => true,
        };
        if round_up {
            let mut index = digits.len();
            loop {
                if index == 0 {
                    digits.insert(0, 1);
                    break;
                }
                index -= 1;
                if digits[index] == 9 {
                    digits[index] = 0;
                } else {
                    digits[index] += 1;
                    break;
                }
            }
            if digits.len() > 28 {
                digits.pop();
                exponent += 1;
            }
        }
    }
    while digits.last() == Some(&0) {
        digits.pop();
        exponent += 1;
    }
    let scale = (-exponent).max(0);
    if scale > i64::from(MAX_SCALE) {
        return None;
    }
    let mut raw: i128 = 0;
    for digit in &digits {
        raw = raw.checked_mul(10)?.checked_add(i128::from(*digit))?;
    }
    if exponent > 0 {
        for _ in 0..exponent {
            raw = raw.checked_mul(10)?;
            if raw > i128::from(i64::MAX) + 1 {
                return None;
            }
        }
    }
    let raw = if negative { -raw } else { raw };
    let raw = i64::try_from(raw).ok()?;
    Some((raw, scale as u8))
}

/// Python `Decimal(text)` grammar → (negative, coefficient digits, exponent); `None` for
/// anything else (infinities and NaNs included — not finite). Underscores are dropped first, as
/// the pure-Python decimal does.
fn parse_decimal(text: &str) -> Option<(bool, Vec<u8>, i64)> {
    let cleaned: String = text.chars().filter(|c| *c != '_').collect();
    let mut chars = cleaned.chars().peekable();
    let negative = match chars.peek() {
        Some('-') => {
            chars.next();
            true
        }
        Some('+') => {
            chars.next();
            false
        }
        _ => false,
    };
    let mut digits = Vec::new();
    let mut fraction = 0_i64;
    let mut seen_point = false;
    let mut seen_digit = false;
    while let Some(c) = chars.peek().copied() {
        if let Some(d) = c.to_digit(10).filter(|_| c.is_ascii_digit()) {
            digits.push(d as u8);
            seen_digit = true;
            if seen_point {
                fraction += 1;
            }
            chars.next();
        } else if c == '.' && !seen_point {
            seen_point = true;
            chars.next();
        } else {
            break;
        }
    }
    if !seen_digit {
        return None;
    }
    let mut exponent = 0_i64;
    if let Some(c) = chars.peek().copied()
        && (c == 'e' || c == 'E')
    {
        chars.next();
        let sign = match chars.peek() {
            Some('-') => {
                chars.next();
                -1
            }
            Some('+') => {
                chars.next();
                1
            }
            _ => 1,
        };
        let mut any = false;
        let mut value: i64 = 0;
        while let Some(c) = chars.peek().copied() {
            if c.is_ascii_digit() {
                value = value
                    .saturating_mul(10)
                    .saturating_add(i64::from(c as u8 - b'0'));
                any = true;
                chars.next();
            } else {
                break;
            }
        }
        if !any {
            return None;
        }
        exponent = sign * value.min(i64::MAX / 4);
    }
    if chars.next().is_some() {
        return None;
    }
    Some((negative, digits, exponent.saturating_sub(fraction)))
}

/// The attrs a holding's edge carries: every non-empty field, sorted, as the lake's canonical
/// JSON (Python `canonical_json` = sorted `json.dumps`, re-serialized by `serde_json`).
pub fn attrs_json(fields: &[(&str, Option<&str>)]) -> String {
    let sorted: BTreeMap<&str, &str> = fields
        .iter()
        .filter_map(|(key, value)| value.filter(|v| !v.is_empty()).map(|v| (*key, v)))
        .collect();
    let mut map = serde_json::Map::new();
    for (key, value) in sorted {
        map.insert(
            key.to_string(),
            serde_json::Value::String(value.to_string()),
        );
    }
    serde_json::Value::Object(map).to_string()
}

// ── the data set's tables ───────────────────────────────────────────────────────────────────

/// A tab-separated table read record by record, as Python's `csv.DictReader` (`QUOTE_NONE`) over
/// `TextIOWrapper(encoding="utf-8", errors="replace", newline="")` reads it: a record ends at
/// `\r`, `\n` or `\r\n`; an empty record is skipped; fields split at tabs; a missing field is
/// empty; the header's names stripped and lower-cased (the last of two equal names wins).
pub struct Tsv<R: BufRead> {
    inner: R,
    header: Vec<String>,
    pending_cr: bool,
    line: Vec<u8>,
}

impl<R: BufRead> Tsv<R> {
    /// Reads the header.
    ///
    /// # Errors
    ///
    /// A read failure; a table with no header.
    pub fn new(inner: R) -> Result<Tsv<R>, String> {
        let mut tsv = Tsv {
            inner,
            header: Vec::new(),
            pending_cr: false,
            line: Vec::new(),
        };
        let header = tsv
            .next_record()?
            .ok_or_else(|| "a table with no header".to_string())?;
        tsv.header = header
            .into_iter()
            .map(|name| py_strip(&name).to_lowercase())
            .collect();
        Ok(tsv)
    }

    /// The position of column `name` (lower-case), the last when two share it.
    pub fn index(&self, name: &str) -> Option<usize> {
        self.header.iter().rposition(|column| column == name)
    }

    /// The next non-empty record's fields.
    ///
    /// # Errors
    ///
    /// A read failure.
    pub fn next_record(&mut self) -> Result<Option<Vec<String>>, String> {
        loop {
            self.line.clear();
            let mut ended = false;
            loop {
                // The buffer borrows the reader; what to consume is decided inside, then consumed.
                let (used, done) = {
                    let buffer = self.inner.fill_buf().map_err(|e| e.to_string())?;
                    if buffer.is_empty() {
                        break;
                    }
                    let mut used = 0;
                    if self.pending_cr {
                        self.pending_cr = false;
                        if buffer[0] == b'\n' {
                            used = 1;
                        }
                    }
                    let rest = &buffer[used..];
                    match rest.iter().position(|b| *b == b'\n' || *b == b'\r') {
                        Some(at) => {
                            self.line.extend_from_slice(&rest[..at]);
                            if rest[at] == b'\r' {
                                if rest.len() > at + 1 {
                                    used += usize::from(rest[at + 1] == b'\n');
                                } else {
                                    self.pending_cr = true;
                                }
                            }
                            (used + at + 1, true)
                        }
                        None => {
                            self.line.extend_from_slice(rest);
                            (buffer.len(), false)
                        }
                    }
                };
                self.inner.consume(used);
                if done {
                    ended = true;
                    break;
                }
            }
            if !ended && self.line.is_empty() {
                return Ok(None);
            }
            if self.line.is_empty() {
                continue;
            }
            let text = String::from_utf8_lossy(&self.line);
            return Ok(Some(text.split('\t').map(str::to_string).collect()));
        }
    }
}

/// One record's field by column position (Python: absent = empty).
pub fn field(record: &[String], at: Option<usize>) -> &str {
    at.and_then(|i| record.get(i)).map_or("", String::as_str)
}

/// The zip member whose base name, lower-cased, is `name` (Python
/// `n.lower().rsplit("/", 1)[-1] == name`).
///
/// # Errors
///
/// No such member.
pub fn member_index<R: Read + Seek>(
    archive: &zip::ZipArchive<R>,
    name: &str,
) -> Result<usize, String> {
    (0..archive.len())
        .find(|&i| {
            archive.name_for_index(i).is_some_and(|candidate| {
                candidate
                    .to_lowercase()
                    .rsplit('/')
                    .next()
                    .is_some_and(|base| base == name)
            })
        })
        .ok_or_else(|| format!("zip 에 {name} 이 없다"))
}

/// Reads table `name` of the zip record by record into `each`.
fn read_table<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    name: &str,
    mut each: impl FnMut(&Tsv<BufReader<zip::read::ZipFile<'_, R>>>, &[String]) -> Result<(), String>,
) -> Result<(), String> {
    let index = member_index(archive, name)?;
    let file = archive
        .by_index(index)
        .map_err(|e| format!("{name}: {e}"))?;
    let mut tsv = Tsv::new(BufReader::with_capacity(1 << 20, file))?;
    while let Some(record) = tsv.next_record()? {
        each(&tsv, &record)?;
    }
    Ok(())
}

// ── staging ─────────────────────────────────────────────────────────────────────────────────

/// What [`load`] staged.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoadReport {
    /// Submissions (distinct accessions).
    pub submissions: usize,
    /// Winners — one per (series or registrant, report date).
    pub winners: usize,
    /// Earlier filings an amendment replaced.
    pub losers: usize,
    /// Submissions whose filing or report date did not read.
    pub bad_dates: usize,
    /// The winners' holding rows staged.
    pub holding_rows: usize,
}

/// Stages the data set's tables into `db` (module doc) with the Python's SQL.
///
/// # Errors
///
/// A missing table, a read failure, SQLite.
pub fn load<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    db: &Connection,
) -> Result<LoadReport, String> {
    let sql = |e: rusqlite::Error| format!("sqlite: {e}");
    db.execute_batch(
        "PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF;
         CREATE TABLE sub (acc TEXT PRIMARY KEY, filing_date TEXT, sub_type TEXT, report_date TEXT,
           series_id TEXT, series_name TEXT, cik TEXT, registrant TEXT, net_assets TEXT);",
    )
    .map_err(sql)?;
    let mut report = LoadReport::default();
    let mut subs: BTreeMap<String, [String; 9]> = BTreeMap::new();
    read_table(archive, "submission.tsv", |tsv, record| {
        let acc = py_strip(field(record, tsv.index("accession_number")));
        if acc.is_empty() {
            return Ok(());
        }
        let filed = day_of(field(record, tsv.index("filing_date")));
        let reported = day_of(field(record, tsv.index("report_date")));
        if filed.is_none() || reported.is_none() {
            report.bad_dates += 1;
        }
        let iso = |day: Option<NaiveDate>| day.map(|d| d.to_string()).unwrap_or_default();
        subs.insert(
            acc.to_string(),
            [
                acc.to_string(),
                iso(filed),
                py_strip(field(record, tsv.index("sub_type"))).to_string(),
                iso(reported),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
            ],
        );
        Ok(())
    })?;
    read_table(archive, "registrant.tsv", |tsv, record| {
        if let Some(entry) = subs.get_mut(py_strip(field(record, tsv.index("accession_number")))) {
            entry[6] = py_strip(field(record, tsv.index("cik"))).to_string();
            entry[7] = py_strip(field(record, tsv.index("registrant_name"))).to_string();
        }
        Ok(())
    })?;
    read_table(archive, "fund_reported_info.tsv", |tsv, record| {
        if let Some(entry) = subs.get_mut(py_strip(field(record, tsv.index("accession_number")))) {
            entry[4] = py_strip(field(record, tsv.index("series_id"))).to_string();
            entry[5] = py_strip(field(record, tsv.index("series_name"))).to_string();
            entry[8] = py_strip(field(record, tsv.index("net_assets"))).to_string();
        }
        Ok(())
    })?;
    report.submissions = subs.len();
    db.execute_batch("BEGIN").map_err(sql)?;
    {
        let mut insert = db
            .prepare("INSERT INTO sub VALUES (?,?,?,?,?,?,?,?,?)")
            .map_err(sql)?;
        for row in subs.values() {
            insert
                .execute(rusqlite::params_from_iter(row.iter()))
                .map_err(sql)?;
        }
    }
    db.execute_batch(
        "COMMIT;
         CREATE TABLE win AS SELECT acc FROM (SELECT acc, ROW_NUMBER() OVER (PARTITION BY
           COALESCE(NULLIF(series_id,''), 'cik:' || cik), report_date ORDER BY filing_date DESC,
           acc DESC) AS n FROM sub WHERE report_date <> '') WHERE n = 1;
         CREATE UNIQUE INDEX win_acc ON win(acc);",
    )
    .map_err(sql)?;
    drop(subs);
    report.losers = db
        .query_row(
            "SELECT COUNT(*) FROM sub WHERE acc NOT IN (SELECT acc FROM win)",
            [],
            |row| row.get::<_, i64>(0),
        )
        .map_err(sql)? as usize;
    let winners: HashSet<String> = {
        let mut statement = db.prepare("SELECT acc FROM win").map_err(sql)?;
        statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(sql)?
            .collect::<Result<_, _>>()
            .map_err(sql)?
    };
    report.winners = winners.len();
    let columns = HOLDING_COLUMNS
        .iter()
        .map(|c| format!("{c} TEXT"))
        .collect::<Vec<_>>()
        .join(", ");
    db.execute_batch(&format!("CREATE TABLE hold ({columns}); BEGIN;"))
        .map_err(sql)?;
    {
        let marks = vec!["?"; HOLDING_COLUMNS.len()].join(",");
        let mut insert = db
            .prepare(&format!("INSERT INTO hold VALUES ({marks})"))
            .map_err(sql)?;
        let mut positions: Option<Vec<Option<usize>>> = None;
        read_table(archive, "fund_reported_holding.tsv", |tsv, record| {
            let at = positions
                .get_or_insert_with(|| HOLDING_COLUMNS.iter().map(|c| tsv.index(c)).collect());
            if !winners.contains(py_strip(field(record, at[0]))) {
                return Ok(());
            }
            insert
                .execute(rusqlite::params_from_iter(
                    at.iter().map(|position| py_strip(field(record, *position))),
                ))
                .map_err(sql)?;
            Ok(())
        })?;
    }
    db.execute_batch(
        "COMMIT;
         CREATE INDEX hold_id ON hold(holding_id);
         CREATE TABLE ident (holding_id TEXT, isin TEXT, ticker TEXT);
         BEGIN;",
    )
    .map_err(sql)?;
    {
        let mut insert = db
            .prepare("INSERT INTO ident VALUES (?,?,?)")
            .map_err(sql)?;
        read_table(archive, "identifiers.tsv", |tsv, record| {
            let isin = py_strip(field(record, tsv.index("identifier_isin")));
            let ticker = py_strip(field(record, tsv.index("identifier_ticker")));
            if !isin.is_empty() || !ticker.is_empty() {
                insert
                    .execute([
                        py_strip(field(record, tsv.index("holding_id"))),
                        isin,
                        ticker,
                    ])
                    .map_err(sql)?;
            }
            Ok(())
        })?;
    }
    db.execute_batch(
        "COMMIT;
         CREATE TABLE idn AS SELECT holding_id, MIN(NULLIF(isin,'')) AS isin,
           MIN(NULLIF(UPPER(TRIM(ticker)),'')) AS ticker FROM ident GROUP BY holding_id;
         CREATE UNIQUE INDEX idn_id ON idn(holding_id);",
    )
    .map_err(sql)?;
    report.holding_rows = db
        .query_row("SELECT COUNT(*) FROM hold", [], |row| row.get::<_, i64>(0))
        .map_err(sql)? as usize;
    Ok(report)
}

/// `company_tickers_mf.json` (`{"fields": [...], "data": [[cik, seriesId, classId, symbol], …]}`)
/// → each series' class tickers, in the file's order, upper-case, each once (Python
/// `series_ticker_map`).
///
/// # Errors
///
/// Not that shape.
pub fn series_ticker_map(body: &serde_json::Value) -> Result<Vec<(String, Vec<String>)>, String> {
    let (Some(fields), Some(data)) = (
        body.get("fields").and_then(serde_json::Value::as_array),
        body.get("data").and_then(serde_json::Value::as_array),
    ) else {
        return Err("company_tickers_mf.json 모양이 아니다(fields·data)".to_string());
    };
    let position = |name: &str| fields.iter().position(|f| f.as_str() == Some(name));
    let (Some(series_at), Some(symbol_at)) = (position("seriesId"), position("symbol")) else {
        return Err("company_tickers_mf.json 에 seriesId·symbol 칸이 없다".to_string());
    };
    let text = |value: &serde_json::Value| -> String {
        let raw = match value {
            serde_json::Value::Null => String::new(),
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        py_strip(&raw).to_string()
    };
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for row in data {
        let Some(row) = row.as_array() else {
            continue;
        };
        if row.len() <= series_at.max(symbol_at) {
            continue;
        }
        let series = text(&row[series_at]);
        let symbol = text(&row[symbol_at]).to_uppercase();
        if series.is_empty() || symbol.is_empty() {
            continue;
        }
        let slot = *at.entry(series.clone()).or_insert_with(|| {
            out.push((series.clone(), Vec::new()));
            out.len() - 1
        });
        if !out[slot].1.contains(&symbol) {
            out[slot].1.push(symbol);
        }
    }
    Ok(out)
}

/// A fund series whose class ticker resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fund {
    /// SEC series id.
    pub series: String,
    /// The class ticker that resolved (the first of the series' that did).
    pub ticker: String,
    /// Its symbol-master id.
    pub instrument_id: String,
}

/// The series whose class tickers resolve, each with its first resolving ticker (Python
/// `_edges`' fund list). `resolved` = ticker → instrument id.
pub fn resolve_funds(
    series_tickers: &[(String, Vec<String>)],
    resolved: &HashMap<String, String>,
) -> Vec<Fund> {
    series_tickers
        .iter()
        .filter_map(|(series, tickers)| {
            tickers.iter().find_map(|ticker| {
                resolved.get(ticker).map(|id| Fund {
                    series: series.clone(),
                    ticker: ticker.clone(),
                    instrument_id: id.clone(),
                })
            })
        })
        .collect()
}

/// Every class ticker of the map, once.
pub fn class_tickers(series_tickers: &[(String, Vec<String>)]) -> Vec<String> {
    let mut seen = HashSet::new();
    series_tickers
        .iter()
        .flat_map(|(_, tickers)| tickers.iter())
        .filter(|ticker| seen.insert(ticker.as_str()))
        .cloned()
        .collect()
}

/// Puts `funds` into the staging database (the edges' join) and returns the distinct tickers
/// of their holdings — the symbols to resolve once.
///
/// # Errors
///
/// SQLite.
pub fn stage_funds(db: &Connection, funds: &[Fund]) -> Result<Vec<String>, String> {
    let sql = |e: rusqlite::Error| format!("sqlite: {e}");
    db.execute_batch(
        "CREATE TEMP TABLE fund (series_id TEXT PRIMARY KEY, ticker TEXT, instrument_id TEXT);
         BEGIN;",
    )
    .map_err(sql)?;
    {
        let mut insert = db
            .prepare("INSERT OR IGNORE INTO fund VALUES (?,?,?)")
            .map_err(sql)?;
        for fund in funds {
            insert
                .execute([&fund.series, &fund.ticker, &fund.instrument_id])
                .map_err(sql)?;
        }
    }
    db.execute_batch("COMMIT").map_err(sql)?;
    let mut statement = db
        .prepare(
            "SELECT DISTINCT i.ticker FROM hold h JOIN sub s ON s.acc = h.accession_number
             JOIN fund f ON f.series_id = s.series_id JOIN idn i ON i.holding_id = h.holding_id
             WHERE i.ticker IS NOT NULL ORDER BY i.ticker",
        )
        .map_err(sql)?;
    statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(sql)?
        .collect::<Result<_, _>>()
        .map_err(sql)
}

/// A filing quarter, `(year, 1..=4)`.
pub type Quarter = (i32, u8);

/// `2026q3` → `(2026, 3)`.
pub fn parse_quarter(text: &str) -> Option<Quarter> {
    let (year, quarter) = text
        .trim()
        .to_lowercase()
        .split_once('q')
        .map(|(y, q)| (y.to_string(), q.to_string()))?;
    let year: i32 = (year.len() == 4).then(|| year.parse().ok()).flatten()?;
    let quarter: u8 = quarter.parse().ok().filter(|q| (1..=4).contains(q))?;
    Some((year, quarter))
}

/// `(2026, 3)` → `2026q3`.
pub fn quarter_name((year, quarter): Quarter) -> String {
    format!("{year:04}q{quarter}")
}

/// The calendar quarter of a day.
pub fn quarter_of(day: NaiveDate) -> Quarter {
    (day.year(), ((day.month() - 1) / 3 + 1) as u8)
}

/// The filing quarters the staged holdings of resolved funds fall in, each with its
/// `filing_date` range (`""` = unreadable, placed in `data_set`).
///
/// # Errors
///
/// SQLite.
pub fn edge_quarters(
    db: &Connection,
    data_set: Quarter,
) -> Result<BTreeMap<Quarter, usize>, String> {
    let sql = |e: rusqlite::Error| format!("sqlite: {e}");
    let mut statement = db
        .prepare(
            "SELECT s.filing_date, COUNT(*) FROM hold h JOIN sub s ON s.acc = h.accession_number
             JOIN fund f ON f.series_id = s.series_id GROUP BY s.filing_date",
        )
        .map_err(sql)?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(sql)?;
    let mut out = BTreeMap::new();
    for row in rows {
        let (filed, count) = row.map_err(sql)?;
        let quarter = day_of(&filed).map_or(data_set, quarter_of);
        *out.entry(quarter).or_insert(0) += count as usize;
    }
    Ok(out)
}

/// One holding's edge, owned until its batch is built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EdgeRow {
    /// `<accession>:<holding_id>`.
    pub source_edge_id: String,
    /// `nport_series:<SERIES_ID>`.
    pub src_node: String,
    /// The fund's id.
    pub src_instrument_id: String,
    /// The issuer's node.
    pub dst_node: String,
    /// The holding's ticker's id, when it resolved.
    pub dst_instrument_id: Option<String>,
    /// The report date, ISO.
    pub period: String,
    /// The percentage of net assets, exact.
    pub weight: Option<(i64, u8)>,
    /// Canonical attrs JSON.
    pub attrs_json: String,
    /// Its sha256.
    pub attrs_sha256: [u8; 32],
    /// The filing quarter it is partitioned by.
    pub quarter: Quarter,
}

/// What [`edges`] counted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EdgeReport {
    /// Edges made.
    pub edges: usize,
    /// Holdings without a readable report date — no edge (Python `bad_period`).
    pub bad_period: usize,
    /// Fund series that had holdings.
    pub series_with_holdings: usize,
    /// Edges whose holding's ticker resolved.
    pub resolved_holdings: usize,
    /// Edges placed in the data set's quarter because their filing date did not read.
    pub undated_filings: usize,
}

const EDGE_NAMES: [&str; 23] = [
    "series_id",
    "series_name",
    "fund_id",
    "accession",
    "filing_date",
    "sub_type",
    "report_date",
    "holding_id",
    "issuer_name",
    "issuer_lei",
    "issuer_title",
    "issuer_cusip",
    "balance",
    "unit",
    "currency_code",
    "currency_value",
    "percentage",
    "payoff_profile",
    "asset_cat",
    "issuer_type",
    "investment_country",
    "isin",
    "ticker",
];

/// The value of column `name` ([`EDGE_NAMES`]) of one edge query row; absent = empty.
fn cell<'a>(values: &'a [Option<String>], name: &str) -> &'a str {
    EDGE_NAMES
        .iter()
        .position(|n| *n == name)
        .and_then(|i| values.get(i))
        .and_then(|v| v.as_deref())
        .unwrap_or("")
}

/// Streams the edges of `quarter` (the holdings of staged funds filed in it) into `each`, in
/// chunks of [`EDGE_CHUNK`] (module doc). `holdings` = holding ticker → instrument id.
///
/// # Errors
///
/// SQLite; `each`'s own error.
pub fn edges(
    db: &Connection,
    quarter: Quarter,
    data_set: Quarter,
    holdings: &HashMap<String, String>,
    mut each: impl FnMut(Vec<EdgeRow>) -> Result<(), String>,
) -> Result<EdgeReport, String> {
    let sql = |e: rusqlite::Error| format!("sqlite: {e}");
    let holding_columns = HOLDING_COLUMNS[1..]
        .iter()
        .map(|c| format!("h.{c}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut statement = db
        .prepare(&format!(
            "SELECT s.series_id, s.series_name, f.instrument_id, s.acc, s.filing_date, s.sub_type,
               s.report_date, {holding_columns}, i.isin, i.ticker
             FROM hold h JOIN sub s ON s.acc = h.accession_number
             JOIN fund f ON f.series_id = s.series_id
             LEFT JOIN idn i ON i.holding_id = h.holding_id
             ORDER BY s.series_id, s.report_date, h.holding_id"
        ))
        .map_err(sql)?;
    let mut rows = statement.query([]).map_err(sql)?;
    let mut report = EdgeReport::default();
    let mut chunk = Vec::with_capacity(EDGE_CHUNK);
    let mut last_series: Option<String> = None;
    let mut values: Vec<Option<String>> = Vec::with_capacity(EDGE_NAMES.len());
    while let Some(row) = rows.next().map_err(sql)? {
        values.clear();
        for index in 0..EDGE_NAMES.len() {
            values.push(row.get::<_, Option<String>>(index).map_err(sql)?);
        }
        let value = |name: &str| cell(&values, name);
        let filed_quarter = day_of(value("filing_date")).map(quarter_of);
        let edge_quarter = filed_quarter.unwrap_or(data_set);
        if edge_quarter != quarter {
            continue;
        }
        let series = value("series_id");
        if last_series.as_deref() != Some(series) {
            report.series_with_holdings += 1;
            last_series = Some(series.to_string());
        }
        let Some(reported) = day_of(value("report_date")) else {
            report.bad_period += 1;
            continue;
        };
        let percentage = value("percentage");
        let weight = if percentage.is_empty() {
            None
        } else {
            exact_decimal(percentage)
        };
        let fields: Vec<(&str, Option<&str>)> = EDGE_NAMES
            .iter()
            .zip(&values)
            .filter(|(name, _)| **name != "fund_id")
            .map(|(name, value)| (*name, value.as_deref()))
            .collect();
        let attrs = attrs_json(&fields);
        let digest: [u8; 32] = Sha256::digest(attrs.as_bytes()).into();
        let ticker = value("ticker");
        let dst_instrument_id = (!ticker.is_empty())
            .then(|| holdings.get(ticker).cloned())
            .flatten();
        report.resolved_holdings += usize::from(dst_instrument_id.is_some());
        report.undated_filings += usize::from(filed_quarter.is_none());
        chunk.push(EdgeRow {
            source_edge_id: format!("{}:{}", value("accession"), value("holding_id")),
            src_node: node("nport_series", series)
                .ok_or_else(|| "nport_series: 빈 식별자".to_string())?,
            src_instrument_id: value("fund_id").to_string(),
            dst_node: dst_node(
                value("issuer_cusip"),
                value("isin"),
                value("issuer_lei"),
                value("issuer_name"),
                value("issuer_title"),
            ),
            dst_instrument_id,
            period: reported.to_string(),
            weight,
            attrs_json: attrs,
            attrs_sha256: digest,
            quarter: edge_quarter,
        });
        report.edges += 1;
        if chunk.len() >= EDGE_CHUNK {
            each(std::mem::replace(
                &mut chunk,
                Vec::with_capacity(EDGE_CHUNK),
            ))?;
        }
    }
    if !chunk.is_empty() {
        each(chunk)?;
    }
    Ok(report)
}

// ── the commit ──────────────────────────────────────────────────────────────────────────────

/// The release's revision as it goes into a generation's lineage:
/// `sec_nport:<quarter>:<sha256 of the zip, 16 hex>`.
pub fn release_revision(data_set: Quarter, zip_sha256_hex: &str) -> String {
    format!(
        "{SOURCE_ID}:{}:{}",
        quarter_name(data_set),
        &zip_sha256_hex[..16.min(zip_sha256_hex.len())]
    )
}

/// What [`commit_quarter`] did to one partition.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuarterWrite {
    /// The partition below `relations/`.
    pub partition: String,
    /// Edges offered.
    pub offered: usize,
    /// First revisions written.
    pub added: usize,
    /// Changed edges written as their next revision.
    pub revised: usize,
    /// Edges the partition held unchanged.
    pub held: usize,
    /// The partition's lineage already named this release: nothing was read or written.
    pub known_release: bool,
    /// The committed generation (none on a dry run or with nothing written).
    pub generation: Option<u64>,
}

/// An edge's content as the revision rule compares it (`relations.v1` content columns).
fn content_digest(
    weight: Option<(i64, u8)>,
    attrs_sha256: &[u8],
    src: Option<&str>,
    dst: Option<&str>,
    label: Option<&str>,
) -> [u8; 32] {
    let mut hash = Sha256::new();
    match weight {
        Some((raw, scale)) => {
            hash.update([1]);
            hash.update(raw.to_le_bytes());
            hash.update([scale]);
        }
        None => hash.update([0]),
    }
    hash.update(attrs_sha256);
    for text in [src, dst, label] {
        match text {
            Some(text) => {
                hash.update([1]);
                hash.update((text.len() as u64).to_le_bytes());
                hash.update(text.as_bytes());
            }
            None => hash.update([0]),
        }
    }
    hash.finalize().into()
}

/// The edges of one filing quarter onto its partition of the canonical lake `root` (module
/// doc): `produce` hands every edge of the quarter to the sink it is given; the partition's
/// committed edges are kept as `(source_edge_id → revision, content digest)` only, and its
/// batches are carried into the next generation unchanged.
///
/// # Errors
///
/// A partition that cannot be read, a row the contract refuses, a refused commit; `produce`'s
/// own error.
pub fn commit_quarter(
    root: &Path,
    quarter: Quarter,
    revision: &str,
    stamps: Stamps,
    dry_run: bool,
    produce: impl FnOnce(&mut dyn FnMut(Vec<EdgeRow>) -> Result<(), String>) -> Result<(), String>,
) -> Result<QuarterWrite, String> {
    let segment =
        relations_quarter_segment(SOURCE_ID, quarter.0, quarter.1).map_err(|e| e.to_string())?;
    let mut write = QuarterWrite {
        partition: segment.clone(),
        ..QuarterWrite::default()
    };
    let dir =
        layout::partition_dir(root, RELATIONS_DATASET, &segment).map_err(|e| e.to_string())?;
    let current = layout::read_current(&dir).map_err(|e| e.to_string())?;
    let mut lineage: Vec<String> = vec![revision.to_string()];
    if let Some(generation) = current {
        let manifest = read_manifest_at(root, RELATIONS_DATASET, &segment, generation)
            .map_err(|e| format!("{segment}: {e}"))?;
        if manifest.source_revisions().iter().any(|r| r == revision) {
            write.known_release = true;
            produce(&mut |chunk: Vec<EdgeRow>| {
                write.offered += chunk.len();
                write.held += chunk.len();
                Ok(())
            })?;
            return Ok(write);
        }
        lineage.extend(manifest.source_revisions().iter().cloned());
    }
    lineage.sort();
    lineage.dedup();
    // The committed edges: their batches (carried whole) and the compact latest-revision map.
    let (prev, mut batches): (u64, Vec<RecordBatch>) = match current {
        None => (0, Vec::new()),
        Some(_) => {
            let outcome = read_partition(root, RELATIONS_DATASET, &segment, Verify::Sha256)
                .map_err(|e| format!("{segment}: {e}"))?;
            if let Some(q) = outcome.quarantined.first() {
                return Err(format!(
                    "{segment}: generation {} has a file that did not verify ({}: {}) — not \
                     merged onto",
                    outcome.generation, q.path, q.reason
                ));
            }
            (outcome.generation, outcome.batches)
        }
    };
    let mut latest: HashMap<String, (u32, [u8; 32])> = HashMap::new();
    for batch in &batches {
        visit_relation_rows(batch, |row| {
            if row.relation_kind != RELATION_KIND {
                return Ok(());
            }
            let digest = content_digest(
                row.weight_raw.zip(row.weight_scale),
                row.attrs_sha256,
                row.src_instrument_id,
                row.dst_instrument_id,
                row.source_relation_kind,
            );
            let held = latest.get(row.source_edge_id).map(|h| h.0);
            if held.is_none_or(|revision| row.revision > revision) {
                latest.insert(row.source_edge_id.to_string(), (row.revision, digest));
            }
            Ok(())
        })
        .map_err(|e| format!("{segment}: {e}"))?;
    }
    let carried = batches.len();
    let mut sink = |chunk: Vec<EdgeRow>| -> Result<(), String> {
        write.offered += chunk.len();
        let mut kept: Vec<(EdgeRow, u32, Option<String>)> = Vec::with_capacity(chunk.len());
        for edge in chunk {
            let digest = content_digest(
                edge.weight,
                &edge.attrs_sha256,
                Some(&edge.src_instrument_id),
                edge.dst_instrument_id.as_deref(),
                Some(SOURCE_RELATION_KIND),
            );
            let (revision, supersedes) = match latest.get(&edge.source_edge_id) {
                Some((_, held)) if *held == digest => {
                    write.held += 1;
                    continue;
                }
                Some((prior, _)) => {
                    write.revised += 1;
                    (
                        prior + 1,
                        Some(edge_id(SOURCE_ID, &edge.source_edge_id, *prior)),
                    )
                }
                None => {
                    write.added += 1;
                    (0, None)
                }
            };
            // A claim offered twice in one run is written once.
            latest.insert(edge.source_edge_id.clone(), (revision, digest));
            kept.push((edge, revision, supersedes));
        }
        if kept.is_empty() || dry_run {
            return Ok(());
        }
        let ids: Vec<String> = kept
            .iter()
            .map(|(edge, revision, _)| edge_id(SOURCE_ID, &edge.source_edge_id, *revision))
            .collect();
        let rows: Vec<RelationRow<'_>> = kept
            .iter()
            .zip(&ids)
            .map(|((edge, revision, supersedes), id)| {
                relation_row(edge, id, *revision, supersedes.as_deref(), stamps)
            })
            .collect();
        batches.push(relations_batch(&rows).map_err(|e| format!("{segment}: {e}"))?);
        Ok(())
    };
    produce(&mut sink)?;
    if dry_run || batches.len() == carried {
        return Ok(write);
    }
    validate_relations_batches(&batches).map_err(|e| format!("{segment}: {e}"))?;
    validate_partition(RELATIONS_DATASET, &segment, &batches)
        .map_err(|e| format!("{segment}: {e}"))?;
    let manifest = commit_partition(&CommitRequest {
        root,
        dataset: RELATIONS_DATASET,
        partition: &segment,
        batches: &batches,
        schema_version: RELATIONS_V1,
        key_columns: &["edge_id"],
        expected_prev: prev,
        writer_id: WRITER,
        source_revisions: &lineage,
        heartbeat_rows: None,
    })
    .map_err(|e| format!("{segment}: {e}"))?;
    write.generation = Some(manifest.generation());
    Ok(write)
}

/// The run's instants every edge carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamps {
    /// The release's availability: the zip's `Last-Modified` when it is not after the receipt,
    /// else the receipt (`available_at`).
    pub available_at_ns: i64,
    /// The receipt (`ingested_at`).
    pub ingested_at_ns: i64,
}

impl Stamps {
    /// From the receipt and the zip's `Last-Modified` (Python `published_ns`); the flag says
    /// whether `Last-Modified` was the basis.
    pub fn of(received_ns: i64, last_modified_ns: Option<i64>) -> (Stamps, bool) {
        let basis = last_modified_ns.filter(|at| *at <= received_ns);
        (
            Stamps {
                available_at_ns: basis.unwrap_or(received_ns),
                ingested_at_ns: received_ns,
            },
            basis.is_some(),
        )
    }
}

/// The `relations.v1` row of one edge at `revision`.
pub fn relation_row<'a>(
    edge: &'a EdgeRow,
    id: &'a str,
    revision: u32,
    supersedes: Option<&'a str>,
    stamps: Stamps,
) -> RelationRow<'a> {
    RelationRow {
        edge_id: id,
        source_id: SOURCE_ID,
        source_edge_id: &edge.source_edge_id,
        relation_kind: RELATION_KIND,
        source_relation_kind: Some(SOURCE_RELATION_KIND),
        src_node: &edge.src_node,
        src_instrument_id: Some(&edge.src_instrument_id),
        dst_node: &edge.dst_node,
        dst_instrument_id: edge.dst_instrument_id.as_deref(),
        period: &edge.period,
        weight_raw: edge.weight.map(|w| w.0),
        weight_scale: edge.weight.map(|w| w.1),
        occurred_at_ns: None,
        available_at_ns: Some(stamps.available_at_ns),
        available_date: None,
        availability_policy: "EXACT",
        ingested_at_ns: stamps.ingested_at_ns,
        revision,
        supersedes,
        attrs_json: &edge.attrs_json,
        attrs_sha256: &edge.attrs_sha256,
        quality: "HEALTHY",
    }
}
