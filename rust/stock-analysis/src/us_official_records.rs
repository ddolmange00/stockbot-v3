//! The US official-sector records the company analysis reads (`us_official_records.v1`,
//! company_analysis US port — 8f handover 2026-10-15): ClinicalTrials.gov studies, openFDA
//! Drugs@FDA applications and USAspending federal awards whose sponsor or recipient is the company,
//! read weekly by `stock-filings official-records` so the analysis reads the lake instead of
//! calling the three APIs live (the `sector_official` part of `us_research`).
//!
//! * `RECORD` rows: one per study (`ctgov:<NCT>`), application (`openfda:<number>`) or award
//!   (`usaspending:<award id>`) whose sponsor / recipient the retired Python's `_same_entity`
//!   matched to the company name — `kind`, `title`, `period` (the study's last update, the
//!   application's latest submission status, the award's start), `source_url`, and the per-kind
//!   fields (`status` + `phases` of a study, `sponsor`, `application_number` + `product_count` of an
//!   application, `award_amount` + `agency` of an award).
//! * `READ` rows: one per ticker, source and New York read day (`record_id` = `read|<YYYY-MM-DD>`)
//!   — `status` `OK` · `EMPTY` · `FAILED:<code>` (a ClinicalTrials.gov 403 is `FAILED:HTTP_403`, never
//!   "no trials"; `FAILED:UNRESOLVED` = the symbol master did not resolve the ticker, nothing asked),
//!   the records listed, the name queried, USAspending's window.
//! * `instrument_id` = the US symbol master's permanent id at the read (null on an unresolved
//!   read), `ticker` the symbol. The lake key is (`ticker`, `record_id`) — a null cannot key the
//!   lake; two share classes of one company each keep their records.
//! * PIT: a record's `available_at_ns` = the first receipt that listed it (kept on merge),
//!   `last_seen_ns` the latest. A reader keeps records with `available_at_ns` and `period` at or
//!   before its cutoff.
//! * Partition `market=US/source=<ctgov|openfda|usaspending>`, rows ordered by instrument. A commit
//!   merges the fresh rows into the source's partition and writes it whole.
//! * USAspending is read no more (lead T4.1 2026-10-18: its terms are unclear — the D&B
//!   systematic-access clause, `docs/research/2026-10-18-source-terms-addendum.md` B7): its stored
//!   partition stays (deleting it is the owner's call) and no reader shows it.
//! * The gate ([`gates`]) is the Python's words, shared by the collector and the company analysis
//!   so both open the same sources for a sector and industry.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use arrow::array::{Date32Array, Float64Array, Int64Array, RecordBatch, StringArray};
use chrono::NaiveDate;
use stock_lake::analysis_schema::{
    US_OFFICIAL_RECORDS_DATASET, US_OFFICIAL_RECORDS_V1, us_official_records_schema_v1,
};

use crate::compute::{CommitReport, commit_one};
use crate::error::{Result, invalid};
use crate::ingest::read_committed;
use crate::table::{Cell, Table, column, opt_date, opt_f64, opt_i64, opt_str};

/// The market.
pub const MARKET: &str = "US";
/// ClinicalTrials.gov.
pub const CTGOV: &str = "ctgov";
/// openFDA Drugs@FDA.
pub const OPENFDA: &str = "openfda";
/// USAspending.
pub const USASPENDING: &str = "usaspending";
/// Every source.
pub const SOURCES: [&str; 3] = [CTGOV, OPENFDA, USASPENDING];
/// A record row.
pub const RECORD: &str = "RECORD";
/// A read row.
pub const READ: &str = "READ";
/// A read that listed records.
pub const OK: &str = "OK";
/// A read that listed none.
pub const EMPTY: &str = "EMPTY";
/// A ticker the symbol master did not resolve (nothing asked).
pub const UNRESOLVED: &str = "FAILED:UNRESOLVED";
/// The lake key.
pub const KEY_COLUMNS: [&str; 2] = ["ticker", "record_id"];
/// The health gate (ClinicalTrials.gov and openFDA).
pub const HEALTH_WORDS: [&str; 7] = [
    "health",
    "biotech",
    "biotechnology",
    "pharma",
    "pharmaceutical",
    "therapeutic",
    "medical",
];
/// The federal gate (USAspending — read no more, module doc).
pub const FEDERAL_WORDS: [&str; 6] = [
    "aerospace",
    "defense",
    "defence",
    "industrial",
    "government",
    "contractor",
];

/// Python's `str.casefold` for what a company name or a sector holds: lower case, with the folds
/// that turn a character into ASCII letters (`ß` → `ss`, `ſ` → `s`, the `ﬀ`–`ﬆ` ligatures).
pub fn casefold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            'ß' | 'ẞ' => out.push_str("ss"),
            'ſ' => out.push('s'),
            'ﬀ' => out.push_str("ff"),
            'ﬁ' => out.push_str("fi"),
            'ﬂ' => out.push_str("fl"),
            'ﬃ' => out.push_str("ffi"),
            'ﬄ' => out.push_str("ffl"),
            'ﬅ' | 'ﬆ' => out.push_str("st"),
            other => out.extend(other.to_lowercase()),
        }
    }
    out
}

/// The Python's gate (`fetch_component`): `(health, federal)` — a word of [`HEALTH_WORDS`] /
/// [`FEDERAL_WORDS`] in `f"{sector or ''} {industry or ''}".casefold()`.
pub fn gates(sector: Option<&str>, industry: Option<&str>) -> (bool, bool) {
    let descriptor = casefold(&format!(
        "{} {}",
        sector.unwrap_or_default(),
        industry.unwrap_or_default()
    ));
    (
        HEALTH_WORDS.iter().any(|word| descriptor.contains(word)),
        FEDERAL_WORDS.iter().any(|word| descriptor.contains(word)),
    )
}

/// One `us_official_records.v1` row (module doc).
#[derive(Clone, Debug, PartialEq)]
pub struct OfficialRow {
    /// `US`.
    pub market: String,
    /// [`CTGOV`] · [`OPENFDA`] · [`USASPENDING`].
    pub source: String,
    /// [`RECORD`] · [`READ`].
    pub row_kind: String,
    /// The permanent id at the read (`None` on an unresolved read).
    pub instrument_id: Option<String>,
    /// The symbol.
    pub ticker: String,
    /// The query text sent (normalized for ClinicalTrials.gov and openFDA, as stated for USAspending).
    pub name_queried: String,
    /// `ctgov:<NCT>` · `openfda:<application>` · `usaspending:<award>` · `read|<YYYY-MM-DD>`.
    pub record_id: String,
    /// `CLINICAL_TRIAL` · `FDA_APPLICATION` · `FEDERAL_AWARD` (a record's).
    pub kind: Option<String>,
    /// The study title, the products (up to three), the award description (≤ 240 characters).
    pub title: Option<String>,
    /// The record's day (Date32).
    pub period: Option<i32>,
    /// The record's public page.
    pub source_url: Option<String>,
    /// A study's overall status; a read's `OK` · `EMPTY` · `FAILED:<code>`.
    pub status: Option<String>,
    /// A study's phases, joined.
    pub phases: Option<String>,
    /// The lead sponsor · the FDA sponsor · the award recipient.
    pub sponsor: Option<String>,
    /// An application's number.
    pub application_number: Option<String>,
    /// An application's products.
    pub product_count: Option<i64>,
    /// An award's amount (the JSON number, USD).
    pub award_amount: Option<f64>,
    /// An award's agency.
    pub agency: Option<String>,
    /// A read's records listed.
    pub items: Option<i64>,
    /// A USAspending read's window start (Date32).
    pub query_from: Option<i32>,
    /// A USAspending read's window end (Date32).
    pub query_to: Option<i32>,
    /// The first receipt that listed it, UTC ns.
    pub available_at_ns: i64,
    /// The latest receipt that listed it, UTC ns.
    pub last_seen_ns: i64,
    /// The endpoint.
    pub source_revision: String,
    /// The run that collected it, UTC ns.
    pub collected_at_ns: i64,
}

impl OfficialRow {
    /// A read row.
    pub fn is_read(&self) -> bool {
        self.row_kind == READ
    }

    fn order(&self) -> (&str, &str, &str) {
        (
            self.instrument_id.as_deref().unwrap_or_default(),
            &self.ticker,
            &self.record_id,
        )
    }
}

/// `market=US/source=<source>`.
pub fn partition(source: &str) -> String {
    format!("market={MARKET}/source={source}")
}

/// A read row's key.
pub fn read_key(day: NaiveDate) -> String {
    format!("read|{}", day.format("%Y-%m-%d"))
}

/// An empty row of `source` for `ticker` (the fields every row states).
#[allow(clippy::too_many_arguments)]
pub fn blank(
    source: &str,
    row_kind: &str,
    instrument: Option<&str>,
    ticker: &str,
    name_queried: &str,
    record_id: String,
    source_revision: &str,
    received_ns: i64,
    collected_ns: i64,
) -> OfficialRow {
    OfficialRow {
        market: MARKET.to_owned(),
        source: source.to_owned(),
        row_kind: row_kind.to_owned(),
        instrument_id: instrument.map(str::to_owned),
        ticker: ticker.to_owned(),
        name_queried: name_queried.to_owned(),
        record_id,
        kind: None,
        title: None,
        period: None,
        source_url: None,
        status: None,
        phases: None,
        sponsor: None,
        application_number: None,
        product_count: None,
        award_amount: None,
        agency: None,
        items: None,
        query_from: None,
        query_to: None,
        available_at_ns: received_ns,
        last_seen_ns: received_ns,
        source_revision: source_revision.to_owned(),
        collected_at_ns: collected_ns,
    }
}

/// The batch of `rows` (in the order given).
///
/// # Errors
///
/// A row the contract refuses (a non-finite amount).
pub fn batch(rows: &[OfficialRow]) -> Result<RecordBatch> {
    let table = Table::new(us_official_records_schema_v1());
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        if r.award_amount.is_some_and(|v| !v.is_finite()) {
            return Err(invalid(format!(
                "us_official_records: {} {} amount is not finite",
                r.ticker, r.record_id
            )));
        }
        let mut c = table.row();
        let s = |v: &str| Cell::Str(v.to_string());
        table.set(&mut c, "market", s(&r.market))?;
        table.set(&mut c, "source", s(&r.source))?;
        table.set(&mut c, "row_kind", s(&r.row_kind))?;
        table.set(
            &mut c,
            "instrument_id",
            Cell::opt_str(r.instrument_id.clone()),
        )?;
        table.set(&mut c, "ticker", s(&r.ticker))?;
        table.set(&mut c, "name_queried", s(&r.name_queried))?;
        table.set(&mut c, "record_id", s(&r.record_id))?;
        table.set(&mut c, "kind", Cell::opt_str(r.kind.clone()))?;
        table.set(&mut c, "title", Cell::opt_str(r.title.clone()))?;
        table.set(&mut c, "period", Cell::opt_date(r.period))?;
        table.set(&mut c, "source_url", Cell::opt_str(r.source_url.clone()))?;
        table.set(&mut c, "status", Cell::opt_str(r.status.clone()))?;
        table.set(&mut c, "phases", Cell::opt_str(r.phases.clone()))?;
        table.set(&mut c, "sponsor", Cell::opt_str(r.sponsor.clone()))?;
        table.set(
            &mut c,
            "application_number",
            Cell::opt_str(r.application_number.clone()),
        )?;
        table.set(&mut c, "product_count", Cell::opt_i64(r.product_count))?;
        table.set(&mut c, "award_amount", Cell::opt_f64(r.award_amount))?;
        table.set(&mut c, "agency", Cell::opt_str(r.agency.clone()))?;
        table.set(&mut c, "items", Cell::opt_i64(r.items))?;
        table.set(&mut c, "query_from", Cell::opt_date(r.query_from))?;
        table.set(&mut c, "query_to", Cell::opt_date(r.query_to))?;
        table.set(&mut c, "available_at_ns", Cell::I64(r.available_at_ns))?;
        table.set(&mut c, "last_seen_ns", Cell::I64(r.last_seen_ns))?;
        table.set(&mut c, "source_revision", s(&r.source_revision))?;
        table.set(&mut c, "collected_at_ns", Cell::I64(r.collected_at_ns))?;
        out.push(c);
    }
    table.batch(&out)
}

/// The rows of one batch.
///
/// # Errors
///
/// A column the contract does not have.
pub fn rows_of(batch: &RecordBatch) -> Result<Vec<OfficialRow>> {
    let s = |name: &str| column::<StringArray>(batch, name);
    let i = |name: &str| column::<Int64Array>(batch, name);
    let d = |name: &str| column::<Date32Array>(batch, name);
    let (market, source, kind_of_row, instrument, ticker, queried, record) = (
        s("market")?,
        s("source")?,
        s("row_kind")?,
        s("instrument_id")?,
        s("ticker")?,
        s("name_queried")?,
        s("record_id")?,
    );
    let (kind, title, url, status, phases, sponsor, application, agency, revision) = (
        s("kind")?,
        s("title")?,
        s("source_url")?,
        s("status")?,
        s("phases")?,
        s("sponsor")?,
        s("application_number")?,
        s("agency")?,
        s("source_revision")?,
    );
    let (products, items, available, last_seen, collected) = (
        i("product_count")?,
        i("items")?,
        i("available_at_ns")?,
        i("last_seen_ns")?,
        i("collected_at_ns")?,
    );
    let (period, from, to) = (d("period")?, d("query_from")?, d("query_to")?);
    let amount = column::<Float64Array>(batch, "award_amount")?;
    let owned = |array: &StringArray, k: usize| opt_str(array, k).map(str::to_owned);
    Ok((0..batch.num_rows())
        .map(|k| OfficialRow {
            market: market.value(k).to_owned(),
            source: source.value(k).to_owned(),
            row_kind: kind_of_row.value(k).to_owned(),
            instrument_id: owned(instrument, k),
            ticker: ticker.value(k).to_owned(),
            name_queried: queried.value(k).to_owned(),
            record_id: record.value(k).to_owned(),
            kind: owned(kind, k),
            title: owned(title, k),
            period: opt_date(period, k),
            source_url: owned(url, k),
            status: owned(status, k),
            phases: owned(phases, k),
            sponsor: owned(sponsor, k),
            application_number: owned(application, k),
            product_count: opt_i64(products, k),
            award_amount: opt_f64(amount, k),
            agency: owned(agency, k),
            items: opt_i64(items, k),
            query_from: opt_date(from, k),
            query_to: opt_date(to, k),
            available_at_ns: available.value(k),
            last_seen_ns: last_seen.value(k),
            source_revision: revision.value(k).to_owned(),
            collected_at_ns: collected.value(k),
        })
        .collect())
}

/// Every row of one source's partition (empty when nothing is committed).
///
/// # Errors
///
/// The partition cannot be read or did not verify.
pub fn read_source(lake: &Path, source: &str) -> Result<Vec<OfficialRow>> {
    let Some((_, batches)) = read_committed(lake, US_OFFICIAL_RECORDS_DATASET, &partition(source))?
    else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for batch in &batches {
        out.extend(rows_of(batch)?);
    }
    Ok(out)
}

/// `held` with `fresh` merged in (module doc): a record already held keeps its first receipt and
/// takes the later `last_seen_ns`; a read of a day already held is replaced by the later one.
/// Ordered by instrument, ticker, record.
pub fn merge(held: Vec<OfficialRow>, fresh: Vec<OfficialRow>) -> Vec<OfficialRow> {
    let mut rows: BTreeMap<(String, String), OfficialRow> = BTreeMap::new();
    for row in held.into_iter().chain(fresh) {
        match rows.entry((row.ticker.clone(), row.record_id.clone())) {
            Entry::Vacant(slot) => {
                slot.insert(row);
            }
            Entry::Occupied(mut slot) => {
                let kept = slot.get_mut();
                if kept.is_read() {
                    if row.available_at_ns >= kept.available_at_ns {
                        *kept = row;
                    }
                } else {
                    kept.last_seen_ns = kept.last_seen_ns.max(row.last_seen_ns);
                }
            }
        }
    }
    let mut out: Vec<OfficialRow> = rows.into_values().collect();
    out.sort_by(|a, b| a.order().cmp(&b.order()));
    out
}

/// Merges `fresh` into each source partition it touches ([`merge`]) and commits them (a partition
/// whose content did not change writes nothing).
///
/// # Errors
///
/// A row of an unknown source; a partition that cannot be read; a row the contract refuses; the
/// lake refused a commit (the sources before it stay committed).
pub fn commit(lake: &Path, fresh: Vec<OfficialRow>) -> Result<Vec<CommitReport>> {
    let mut by_source: BTreeMap<String, Vec<OfficialRow>> = BTreeMap::new();
    for row in fresh {
        if !SOURCES.contains(&row.source.as_str()) {
            return Err(invalid(format!(
                "us_official_records: unknown source {:?}",
                row.source
            )));
        }
        by_source.entry(row.source.clone()).or_default().push(row);
    }
    let mut out = Vec::new();
    for (source, rows) in by_source {
        let merged = merge(read_source(lake, &source)?, rows);
        out.push(commit_one(
            lake,
            US_OFFICIAL_RECORDS_DATASET,
            US_OFFICIAL_RECORDS_V1,
            &partition(&source),
            batch(&merged)?,
            &KEY_COLUMNS,
            &[format!("source:{source}")],
        )?);
    }
    Ok(out)
}

/// Each (ticker, source)'s last read day (its read rows).
///
/// # Errors
///
/// A partition that cannot be read.
pub fn read_days(lake: &Path) -> Result<HashMap<(String, String), NaiveDate>> {
    let mut out: HashMap<(String, String), NaiveDate> = HashMap::new();
    for source in SOURCES {
        for row in read_source(lake, source)? {
            let Some(day) = row
                .record_id
                .strip_prefix("read|")
                .and_then(|text| NaiveDate::parse_from_str(text, "%Y-%m-%d").ok())
            else {
                continue;
            };
            let last = out.entry((row.ticker, row.source)).or_insert(day);
            *last = (*last).max(day);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date")
    }

    fn record(ticker: &str, id: &str, at: i64) -> OfficialRow {
        OfficialRow {
            kind: Some("CLINICAL_TRIAL".into()),
            title: Some("A study".into()),
            period: Some(20_700),
            award_amount: Some(1.5),
            ..blank(
                CTGOV,
                RECORD,
                Some("US-000000015"),
                ticker,
                "acme",
                id.into(),
                "clinicaltrials.gov:/api/v2/studies",
                at,
                1,
            )
        }
    }

    /// A record seen again keeps its first receipt; a same-day read is replaced by the later one;
    /// two share classes keep their own rows.
    #[test]
    fn a_merge_keeps_the_first_receipt() {
        let read = |at: i64, status: &str| OfficialRow {
            status: Some(status.into()),
            ..blank(
                CTGOV,
                READ,
                Some("US-000000015"),
                "ACME",
                "acme",
                read_key(day("2026-10-15")),
                "e",
                at,
                1,
            )
        };
        let merged = merge(
            vec![record("ACME", "ctgov:NCT1", 100), read(100, OK)],
            vec![
                record("ACME", "ctgov:NCT1", 200),
                record("ACMEB", "ctgov:NCT1", 200),
                read(200, EMPTY),
            ],
        );
        assert_eq!(merged.len(), 3);
        let kept = merged
            .iter()
            .find(|r| r.ticker == "ACME" && !r.is_read())
            .unwrap();
        assert_eq!((kept.available_at_ns, kept.last_seen_ns), (100, 200));
        let read = merged.iter().find(|r| r.is_read()).unwrap();
        assert_eq!(read.status.as_deref(), Some(EMPTY));
    }

    /// The Python's gate words over `"<sector> <industry>"` case-folded; both can open.
    #[test]
    fn the_gates_read_sector_and_industry() {
        assert_eq!(
            gates(Some("Health Care"), Some("Biotechnology")),
            (true, false)
        );
        assert_eq!(
            gates(Some("Industrials"), Some("Aerospace & Defense")),
            (false, true)
        );
        assert_eq!(
            gates(Some("HEALTH Care"), Some("Government Services")),
            (true, true)
        );
        assert_eq!(gates(None, None), (false, false));
        assert_eq!(casefold("Straße"), "strasse");
    }

    /// A batch round-trips every column.
    #[test]
    fn a_batch_round_trips() {
        let rows = vec![record("ACME", "ctgov:NCT1", 100)];
        assert_eq!(rows_of(&batch(&rows).unwrap()).unwrap(), rows);
        let mut bad = rows[0].clone();
        bad.award_amount = Some(f64::NAN);
        assert!(batch(&[bad]).is_err());
    }
}
