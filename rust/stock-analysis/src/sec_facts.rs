//! The SEC XBRL company facts the US statements are made from (`sec_facts.v1`, RPT-N1 —
//! `docs/research/2026-10-14-report-gaps-design.md` "RPT-N1" ③): of a filer's `companyfacts`
//! response, the facts of the tags [`crate::statements::us`] maps and the cover page's shares
//! outstanding, one row per instrument × fact × filing, as SEC states them.
//!
//! * Partition `market=US/bucket=<NN>` = [`crate::statements::bucket_of`] of the instrument: the
//!   statements producer reads one bucket of each at a time. A filer of two share classes (GOOG,
//!   GOOGL) has its facts in both instruments' rows.
//! * A fetch replaces the filer's rows of its instruments' buckets whole (`stock-filings
//!   sec-facts`); the other filers' rows stay as they were.
//! * The filing's labels (`fy`, `fp`, `form`, `filed`, `accn`, `frame`) are SEC's own: `fy` / `fp`
//!   name the filing, not the fact's period — a comparative column carries the later report's
//!   (the statements label a period from its end and the filer's fiscal year-end month instead).
//! * The cover page's `dei:EntityCommonStockSharesOutstanding` is always kept: a filer whose
//!   response states none of the mapped tags (a fund, an IFRS filer) still leaves a row that says
//!   it was read.
//! * Beside the statements' tags, the [`RESEARCH_TAGS`] the US company analysis reads (capital
//!   quality: R&D, share-based compensation, the weighted diluted shares; governance: the basic
//!   and diluted weighted shares, the shares repurchased, the antidilutive securities) are kept.
//!   The kept set is named by [`TAG_SET`]; `stock-filings sec-facts` reads a filer again whose
//!   last read kept another set, so a tag added here reaches every filer without a hand backfill.
//! * Point in time: a reader at a cutoff takes the facts [`filed_before`] it (the receipt day is
//!   all `companyfacts` states).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use arrow::array::{Array, Date32Array, Float64Array, Int32Array, Int64Array, StringArray};
use arrow::record_batch::RecordBatch;
use serde_json::Value;
use stock_lake::analysis_schema::{SEC_FACTS_DATASET, SEC_FACTS_V1, sec_facts_schema_v1};

use crate::compute::{CommitReport, commit_one};
use crate::error::{Result, invalid};
use crate::ingest::read_committed;
use crate::table::{Cell, Table, column, opt_date, opt_str};
use crate::time::parse_date;

/// The columns a row is one of (the commit's key): the instrument and [`row_key`] — the lake
/// refuses a NULL key column, and an instant has no `period_start`.
const KEY_COLUMNS: [&str; 2] = ["instrument_id", "row_key"];

/// The row's `row_key` (the schema's doc): taxonomy, tag, unit, start (absent for an instant),
/// end and accession — [`sort_key`] without the instrument.
fn row_key(r: &FactRow) -> String {
    let start = r.start.map(crate::time::date_label);
    let end = crate::time::date_label(r.end);
    crate::table::row_key(&[
        Some(r.taxonomy.as_str()),
        Some(r.tag.as_str()),
        Some(r.unit.as_str()),
        start.as_deref(),
        Some(end.as_str()),
        Some(r.accn.as_str()),
    ])
}

/// The cover page's shares outstanding (`dei`), kept for every filer.
pub const DEI_SHARES: &str = "EntityCommonStockSharesOutstanding";

/// The `us-gaap` tags the US company analysis reads beside the statements' (module doc), spelled
/// as the Python readers read them from `companyfacts` (`sec_research.py` `_RD_TAGS`,
/// `_SBC_TAGS`, `_DILUTED_SHARES_TAGS`; `sec_edgar_client.py` `_BASIC_SHARES_TAG`,
/// `_REPURCHASE_SHARES_TAG`, `_ANTIDILUTIVE_TAG` — `…ShareOutstandingBasicAndDiluted` is singular in
/// the taxonomy). Units: the expenses `USD`, the share counts `shares`. The dividends, capital
/// expenditure and repurchase amounts the same readers take are statements tags already
/// (`statements::us::US_GAAP` `DividendsPaid`, `CapexPpe`, `Buybacks`).
pub const RESEARCH_TAGS: [&str; 8] = [
    "ResearchAndDevelopmentExpense",
    "ShareBasedCompensation",
    "AllocatedShareBasedCompensationExpense",
    "WeightedAverageNumberOfDilutedSharesOutstanding",
    "WeightedAverageNumberOfShareOutstandingBasicAndDiluted",
    "WeightedAverageNumberOfSharesOutstandingBasic",
    "StockRepurchasedAndRetiredDuringPeriodShares",
    "AntidilutiveSecuritiesExcludedFromComputationOfEarningsPerShareAmount",
];

/// The kept tag set (the statements' tags, [`RESEARCH_TAGS`], [`DEI_SHARES`]): recorded with every
/// read (`asked_companyfacts_<cik>` `tags`); bump it with the set.
pub const TAG_SET: &str = "sec_facts_tags.2026-10-18.1";

/// One row of `sec_facts.v1` (the schema's doc).
#[derive(Clone, Debug, PartialEq)]
pub struct FactRow {
    /// Raw venue ticker.
    pub instrument_id: String,
    /// The filer.
    pub cik: i64,
    /// `us-gaap` · `ifrs-full` · `dei`.
    pub taxonomy: String,
    /// The XBRL tag.
    pub tag: String,
    /// The unit (`USD`, `USD/shares`, `shares` …).
    pub unit: String,
    /// The period's first day (Date32); `None` for an instant.
    pub start: Option<i32>,
    /// The period's last day (Date32).
    pub end: i32,
    /// As filed.
    pub value: f64,
    /// The filing's fiscal year label.
    pub fy: Option<i32>,
    /// The filing's fiscal period label (`FY`, `Q1` …).
    pub fp: Option<String>,
    /// The form (`10-K`, `10-Q/A` …).
    pub form: String,
    /// The receipt date (Date32).
    pub filed: i32,
    /// The accession number.
    pub accn: String,
    /// SEC's calendar frame (`CY2025Q3`), where it assigns one.
    pub frame: Option<String>,
    /// When the response was received, UTC ns.
    pub fetched_at_ns: i64,
}

/// Partition of one bucket: `market=US/bucket=<NN>`.
pub fn partition(bucket: u32) -> String {
    crate::statements::partition("US", bucket)
}

/// Whether a fact of `taxonomy:tag` is kept (module doc).
pub fn kept(taxonomy: &str, tag: &str) -> bool {
    match taxonomy {
        "us-gaap" => {
            RESEARCH_TAGS.contains(&tag)
                || crate::statements::us::US_GAAP
                    .iter()
                    .any(|(_, tags)| tags.contains(&tag))
        }
        "dei" => tag == DEI_SHARES,
        _ => false,
    }
}

/// What [`parse`] read of one response.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    /// Facts kept (per instrument once).
    pub facts: usize,
    /// Entries left out for a field SEC did not state well, by which.
    pub malformed: BTreeMap<&'static str, usize>,
    /// Entries stated twice for one key with two values (the first kept).
    pub conflicts: usize,
    /// The response has `ifrs-full` facts and no `us-gaap` ones (no statements rows are made).
    pub ifrs_only: bool,
}

/// The CIK a `companyfacts` response states (`cik`, a number or a decimal string), if it states
/// one — what [`parse`] checks, and what `stock-filings sec-facts` reports of a response it
/// refused (`cik_mismatch`).
pub fn stated_cik(body: &Value) -> Option<i64> {
    match &body["cik"] {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

/// The kept facts of a `companyfacts` response of `cik`, one copy per instrument (module doc).
///
/// # Errors
///
/// A body that is not a `companyfacts` response of `cik` (`cik_mismatch`: it states another CIK,
/// or none — [`stated_cik`]).
pub fn parse(
    body: &Value,
    cik: i64,
    instruments: &[String],
    fetched_at_ns: i64,
) -> std::result::Result<(Vec<FactRow>, Parsed), &'static str> {
    if stated_cik(body) != Some(cik) {
        return Err("cik_mismatch");
    }
    let Some(facts) = body["facts"].as_object() else {
        return Err("no_facts");
    };
    let mut parsed = Parsed {
        ifrs_only: facts.contains_key("ifrs-full") && !facts.contains_key("us-gaap"),
        ..Parsed::default()
    };
    // (taxonomy, tag, unit, start, end, accn) → the entry, first kept.
    type Key = (String, String, String, Option<i32>, i32, String);
    let mut seen: BTreeMap<Key, FactRow> = BTreeMap::new();
    for (taxonomy, concepts) in facts {
        let Some(concepts) = concepts.as_object() else {
            continue;
        };
        for (tag, concept) in concepts {
            if !kept(taxonomy, tag) {
                continue;
            }
            let Some(units) = concept["units"].as_object() else {
                *parsed.malformed.entry("units").or_default() += 1;
                continue;
            };
            for (unit, entries) in units {
                for entry in entries.as_array().into_iter().flatten() {
                    let date = |name: &str| entry[name].as_str().and_then(|t| parse_date(t).ok());
                    let Some(end) = date("end") else {
                        *parsed.malformed.entry("end").or_default() += 1;
                        continue;
                    };
                    let start = match &entry["start"] {
                        Value::Null => None,
                        _ => match date("start") {
                            Some(start) => Some(start),
                            None => {
                                *parsed.malformed.entry("start").or_default() += 1;
                                continue;
                            }
                        },
                    };
                    let Some(value) = entry["val"].as_f64().filter(|v| v.is_finite()) else {
                        *parsed.malformed.entry("val").or_default() += 1;
                        continue;
                    };
                    let (Some(filed), Some(accn), Some(form)) = (
                        date("filed"),
                        entry["accn"].as_str().filter(|a| !a.trim().is_empty()),
                        entry["form"].as_str().filter(|f| !f.trim().is_empty()),
                    ) else {
                        *parsed.malformed.entry("filing").or_default() += 1;
                        continue;
                    };
                    let row = FactRow {
                        instrument_id: String::new(),
                        cik,
                        taxonomy: taxonomy.clone(),
                        tag: tag.clone(),
                        unit: unit.clone(),
                        start,
                        end,
                        value,
                        fy: entry["fy"].as_i64().and_then(|y| i32::try_from(y).ok()),
                        fp: entry["fp"].as_str().map(str::to_owned),
                        form: form.trim().to_owned(),
                        filed,
                        accn: accn.trim().to_owned(),
                        frame: entry["frame"].as_str().map(str::to_owned),
                        fetched_at_ns,
                    };
                    let key = (
                        row.taxonomy.clone(),
                        row.tag.clone(),
                        row.unit.clone(),
                        row.start,
                        row.end,
                        row.accn.clone(),
                    );
                    match seen.get(&key) {
                        Some(held) => {
                            if held.value != row.value {
                                parsed.conflicts += 1;
                            }
                        }
                        None => {
                            seen.insert(key, row);
                        }
                    }
                }
            }
        }
    }
    parsed.facts = seen.len();
    let mut out = Vec::with_capacity(seen.len() * instruments.len());
    for instrument in instruments {
        out.extend(seen.values().map(|row| FactRow {
            instrument_id: instrument.clone(),
            ..row.clone()
        }));
    }
    Ok((out, parsed))
}

/// The batch of `rows` (in the order given).
///
/// # Errors
///
/// A row the contract refuses.
pub fn batch(rows: &[FactRow]) -> Result<RecordBatch> {
    let table = Table::new(sec_facts_schema_v1());
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let mut c = table.row();
        let s = |v: &str| Cell::Str(v.to_string());
        table.set(&mut c, "instrument_id", s(&r.instrument_id))?;
        table.set(&mut c, "cik", Cell::I64(r.cik))?;
        table.set(&mut c, "taxonomy", s(&r.taxonomy))?;
        table.set(&mut c, "tag", s(&r.tag))?;
        table.set(&mut c, "unit", s(&r.unit))?;
        table.set(&mut c, "period_start", Cell::opt_date(r.start))?;
        table.set(&mut c, "period_end", Cell::Date(r.end))?;
        if !r.value.is_finite() {
            return Err(invalid(format!(
                "sec_facts: {} {} {} is not finite",
                r.instrument_id, r.tag, r.end
            )));
        }
        table.set(&mut c, "value", Cell::F64(r.value))?;
        table.set(&mut c, "fy", r.fy.map_or(Cell::Null, Cell::I32))?;
        table.set(&mut c, "fp", Cell::opt_str(r.fp.clone()))?;
        table.set(&mut c, "form", s(&r.form))?;
        table.set(&mut c, "filed", Cell::Date(r.filed))?;
        table.set(&mut c, "accn", s(&r.accn))?;
        table.set(&mut c, "frame", Cell::opt_str(r.frame.clone()))?;
        table.set(&mut c, "fetched_at_ns", Cell::I64(r.fetched_at_ns))?;
        table.set(&mut c, "row_key", Cell::Str(row_key(r)))?;
        out.push(c);
    }
    table.batch(&out)
}

/// The rows of one batch.
///
/// # Errors
///
/// A column the contract does not have.
pub fn rows_of(batch: &RecordBatch) -> Result<Vec<FactRow>> {
    let s = |name: &str| column::<StringArray>(batch, name);
    let (instrument, taxonomy, tag, unit, fp, form, accn, frame) = (
        s("instrument_id")?,
        s("taxonomy")?,
        s("tag")?,
        s("unit")?,
        s("fp")?,
        s("form")?,
        s("accn")?,
        s("frame")?,
    );
    let cik = column::<Int64Array>(batch, "cik")?;
    let start = column::<Date32Array>(batch, "period_start")?;
    let end = column::<Date32Array>(batch, "period_end")?;
    let value = column::<Float64Array>(batch, "value")?;
    let fy = column::<Int32Array>(batch, "fy")?;
    let filed = column::<Date32Array>(batch, "filed")?;
    let fetched = column::<Int64Array>(batch, "fetched_at_ns")?;
    let mut out = Vec::with_capacity(batch.num_rows());
    for i in 0..batch.num_rows() {
        out.push(FactRow {
            instrument_id: instrument.value(i).to_owned(),
            cik: cik.value(i),
            taxonomy: taxonomy.value(i).to_owned(),
            tag: tag.value(i).to_owned(),
            unit: unit.value(i).to_owned(),
            start: opt_date(start, i),
            end: end.value(i),
            value: value.value(i),
            fy: (!fy.is_null(i)).then(|| fy.value(i)),
            fp: opt_str(fp, i).map(str::to_owned),
            form: form.value(i).to_owned(),
            filed: filed.value(i),
            accn: accn.value(i).to_owned(),
            frame: opt_str(frame, i).map(str::to_owned),
            fetched_at_ns: fetched.value(i),
        });
    }
    Ok(out)
}

/// The committed rows of one bucket; `None` when the bucket has none yet.
///
/// # Errors
///
/// A bucket that cannot be read.
pub fn read(lake: &Path, bucket: u32) -> Result<Option<Vec<FactRow>>> {
    let Some((_, batches)) = read_committed(lake, SEC_FACTS_DATASET, &partition(bucket))? else {
        return Ok(None);
    };
    let mut out = Vec::new();
    for batch in &batches {
        out.extend(rows_of(batch)?);
    }
    Ok(Some(out))
}

/// The committed rows of `instrument` (its bucket read once, [`crate::statements::bucket_of`]);
/// `None` when the bucket has none yet — an instrument of a committed bucket with no row was not
/// read (`stock-filings sec-facts` leaves the cover-page row of every filer it read).
///
/// # Errors
///
/// A bucket that cannot be read.
pub fn read_instrument(lake: &Path, instrument: &str) -> Result<Option<Vec<FactRow>>> {
    let Some(rows) = read(lake, crate::statements::bucket_of(instrument))? else {
        return Ok(None);
    };
    Ok(Some(
        rows.into_iter()
            .filter(|row| row.instrument_id == instrument)
            .collect(),
    ))
}

/// Whether a fact was public before `cutoff_ns` by the US readers' rule: filed on a UTC day before
/// the cutoff's (`sec_research.filter_companyfacts_pit` — `companyfacts` states the receipt day,
/// not the acceptance instant, so a fact filed on the cutoff's own day is left out).
pub fn filed_before(row: &FactRow, cutoff_ns: i64) -> bool {
    let day = i32::try_from(cutoff_ns.div_euclid(86_400_000_000_000)).unwrap_or(i32::MAX);
    row.filed < day
}

fn sort_key(row: &FactRow) -> (&str, &str, &str, &str, Option<i32>, i32, &str) {
    (
        &row.instrument_id,
        &row.taxonomy,
        &row.tag,
        &row.unit,
        row.start,
        row.end,
        &row.accn,
    )
}

/// Commits one bucket's rows (the partition replaced whole; unchanged content writes nothing).
/// The rows are put in key order first.
///
/// # Errors
///
/// Two rows of one key, or the lake refused the commit.
pub fn commit(lake: &Path, bucket: u32, mut rows: Vec<FactRow>) -> Result<CommitReport> {
    rows.sort_by(|a, b| sort_key(a).cmp(&sort_key(b)));
    if let Some(pair) = rows
        .windows(2)
        .find(|pair| sort_key(&pair[0]) == sort_key(&pair[1]))
    {
        return Err(invalid(format!(
            "sec_facts: two rows of {} {} {} {:?} {} {}",
            pair[0].instrument_id,
            pair[0].tag,
            pair[0].unit,
            pair[0].start,
            pair[0].end,
            pair[0].accn
        )));
    }
    commit_one(
        lake,
        SEC_FACTS_DATASET,
        SEC_FACTS_V1,
        &partition(bucket),
        batch(&rows)?,
        &KEY_COLUMNS,
        &[],
    )
}

/// One bucket after a fetch: `held` (the committed rows) without the rows of the filers in
/// `fetched`, with `fetched`'s rows of the bucket's instruments added.
pub fn replace_filers(held: Vec<FactRow>, fetched: &HashMap<i64, Vec<FactRow>>) -> Vec<FactRow> {
    let mut out: Vec<FactRow> = held
        .into_iter()
        .filter(|row| !fetched.contains_key(&row.cik))
        .collect();
    for rows in fetched.values() {
        out.extend(rows.iter().cloned());
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use serde_json::json;

    use super::{
        FactRow, RESEARCH_TAGS, batch, filed_before, kept, parse, replace_filers, rows_of,
        stated_cik,
    };

    fn body() -> serde_json::Value {
        json!({
            "cik": 320193,
            "entityName": "Apple Inc.",
            "facts": {
                "dei": {
                    "EntityCommonStockSharesOutstanding": {"units": {"shares": [
                        {"end": "2025-10-17", "val": 14_776_353_000_i64, "accn": "0000320193-25-000079",
                         "fy": 2025, "fp": "FY", "form": "10-K", "filed": "2025-10-31"}
                    ]}},
                    "EntityPublicFloat": {"units": {"USD": [
                        {"end": "2025-03-28", "val": 1, "accn": "a", "fy": 2025, "fp": "FY",
                         "form": "10-K", "filed": "2025-10-31"}
                    ]}}
                },
                "us-gaap": {
                    "NetIncomeLoss": {"units": {"USD": [
                        {"start": "2024-09-29", "end": "2025-09-27", "val": 112_010_000_000_i64,
                         "accn": "0000320193-25-000079", "fy": 2025, "fp": "FY", "form": "10-K",
                         "filed": "2025-10-31", "frame": "CY2025"},
                        {"start": "2024-09-29", "end": "2025-09-27", "val": 112_010_000_000_i64,
                         "accn": "0000320193-25-000079", "fy": 2025, "fp": "FY", "form": "10-K",
                         "filed": "2025-10-31"},
                        {"start": "2024-09-29", "end": "2025-09-27", "val": 1,
                         "accn": "0000320193-25-000079", "fy": 2025, "fp": "FY", "form": "10-K",
                         "filed": "2025-10-31"},
                        {"start": "2024-09-29", "end": "2025-09-27", "val": "x",
                         "accn": "b", "fy": 2025, "fp": "FY", "form": "10-K", "filed": "2025-10-31"},
                        {"end": "2025-09-27", "val": 1, "fy": 2025, "fp": "FY", "form": "10-K",
                         "filed": "2025-10-31"}
                    ]}},
                    "AccountsPayableCurrent": {"units": {"USD": [
                        {"end": "2025-09-27", "val": 69_860_000_000_i64,
                         "accn": "0000320193-25-000079", "fy": 2025, "fp": "FY", "form": "10-K",
                         "filed": "2025-10-31"}
                    ]}},
                    "NotAMappedTag": {"units": {"USD": [
                        {"end": "2025-09-27", "val": 1, "accn": "c", "fy": 2025, "fp": "FY",
                         "form": "10-K", "filed": "2025-10-31"}
                    ]}}
                }
            }
        })
    }

    /// The mapped tags and the cover page's shares are kept, once per instrument and fact; an
    /// entry stated twice keeps the first (a different value counted), a malformed one is left
    /// out; another filer's response refuses.
    #[test]
    fn a_response_keeps_the_mapped_facts_per_instrument() {
        let instruments = ["AAPL".to_owned(), "AAPL2".to_owned()];
        let (rows, parsed) = parse(&body(), 320_193, &instruments, 7).expect("parsed");
        assert_eq!(parsed.facts, 3);
        assert_eq!(rows.len(), 6);
        assert_eq!(parsed.conflicts, 1);
        assert_eq!(parsed.malformed.get("val"), Some(&1));
        assert_eq!(parsed.malformed.get("filing"), Some(&1));
        assert!(!parsed.ifrs_only);
        let income = rows
            .iter()
            .find(|row| row.tag == "NetIncomeLoss" && row.instrument_id == "AAPL")
            .expect("net income");
        assert_eq!(income.value, 112_010_000_000.0);
        assert_eq!(income.frame.as_deref(), Some("CY2025"));
        assert!(income.start.is_some());
        assert!(
            rows.iter()
                .any(|row| row.taxonomy == "dei" && row.unit == "shares")
        );
        assert!(!rows.iter().any(|row| row.tag == "EntityPublicFloat"));
        assert_eq!(parse(&body(), 1, &instruments, 7), Err("cik_mismatch"));
    }

    /// The CIK a response states — a number or a zero-padded string — and none when it states
    /// none (no `cik`, null, not a number): a response stating none is no response of the CIK
    /// asked either.
    #[test]
    fn a_response_states_its_cik_or_none() {
        assert_eq!(stated_cik(&json!({"cik": 759_828})), Some(759_828));
        assert_eq!(stated_cik(&json!({"cik": " 0000759828 "})), Some(759_828));
        assert_eq!(stated_cik(&json!({"entityName": "A FUND"})), None);
        assert_eq!(stated_cik(&json!({"cik": null})), None);
        assert_eq!(stated_cik(&json!({"cik": "CIK0000759828"})), None);
        let mut unstated = body();
        unstated.as_object_mut().expect("an object").remove("cik");
        assert_eq!(parse(&unstated, 320_193, &["AAPL".to_owned()], 7), Err("cik_mismatch"));
    }

    /// The research tags are kept beside the statements' (the share counts in `shares`), none of
    /// them is a statements tag already, and an unmapped tag still is not; a fact filed on the
    /// cutoff's UTC day is not public before it.
    #[test]
    fn the_research_tags_are_kept_and_read_before_the_cutoff_day() {
        for tag in RESEARCH_TAGS {
            assert!(kept("us-gaap", tag), "{tag}");
            assert!(
                !crate::statements::us::US_GAAP
                    .iter()
                    .any(|(_, tags)| tags.contains(&tag)),
                "{tag} is a statements tag already"
            );
        }
        assert!(!kept("ifrs-full", "ResearchAndDevelopmentExpense"));
        assert!(!kept("us-gaap", "NotAMappedTag"));
        let body = json!({"cik": 320193, "facts": {"us-gaap": {
            "WeightedAverageNumberOfDilutedSharesOutstanding": {"units": {"shares": [
                {"start": "2024-09-29", "end": "2025-09-27", "val": 15_004_697_000_i64,
                 "accn": "0000320193-25-000079", "fy": 2025, "fp": "FY", "form": "10-K",
                 "filed": "2025-10-31"}
            ]}},
            "ResearchAndDevelopmentExpense": {"units": {"USD": [
                {"start": "2024-09-29", "end": "2025-09-27", "val": 34_550_000_000_i64,
                 "accn": "0000320193-25-000079", "fy": 2025, "fp": "FY", "form": "10-K",
                 "filed": "2025-10-31"}
            ]}}
        }}});
        let (rows, parsed) = parse(&body, 320_193, &["AAPL".to_owned()], 7).expect("parsed");
        assert_eq!(parsed.facts, 2);
        let shares = rows
            .iter()
            .find(|row| row.unit == "shares")
            .expect("the diluted shares");
        assert_eq!(shares.value, 15_004_697_000.0);
        // Each research fact commits under its own non-null row_key.
        {
            use arrow::array::Array;
            let written = batch(&rows).expect("batch");
            let keys = crate::table::column::<arrow::array::StringArray>(&written, "row_key")
                .expect("row_key");
            assert_eq!(keys.null_count(), 0);
            assert_ne!(keys.value(0), keys.value(1));
        }
        // 2025-10-31 is Date32 20392; the cutoff 2025-10-31T23:00Z is that day, 2025-11-01 the next.
        let day_ns = |day: i64, hour: i64| (day * 86_400 + hour * 3_600) * 1_000_000_000;
        assert_eq!(shares.filed, 20_392);
        assert!(!filed_before(shares, day_ns(20_392, 23)));
        assert!(filed_before(shares, day_ns(20_393, 0)));
    }

    /// A batch reads back as written; a fetch replaces only its filers' rows.
    #[test]
    fn rows_read_back_and_a_fetch_replaces_its_filers() {
        let instruments = ["AAPL".to_owned()];
        let (rows, _) = parse(&body(), 320_193, &instruments, 7).expect("parsed");
        assert_eq!(rows_of(&batch(&rows).expect("batch")).expect("rows"), rows);
        let other = FactRow {
            instrument_id: "MSFT".to_owned(),
            cik: 789_019,
            ..rows[0].clone()
        };
        let mut held = rows.clone();
        held.push(other.clone());
        let refreshed: Vec<FactRow> = rows
            .iter()
            .map(|row| FactRow {
                fetched_at_ns: 9,
                ..row.clone()
            })
            .collect();
        let fetched = HashMap::from([(320_193, refreshed.clone())]);
        let out = replace_filers(held, &fetched);
        assert_eq!(out.len(), rows.len() + 1);
        assert!(out.contains(&other));
        assert!(
            out.iter()
                .filter(|row| row.cik == 320_193)
                .all(|row| row.fetched_at_ns == 9)
        );
    }
}
