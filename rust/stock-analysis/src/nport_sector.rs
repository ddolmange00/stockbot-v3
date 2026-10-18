//! The registered funds' positioning by atlas sector and report quarter (`ui.nport_sector_flow.v1`,
//! `docs/research/2026-10-15-nport-analysis-models.md` §3, lead 6e 2026-10-15 — the desk's
//! rotation map): computed once after an N-PORT run ([`compute`] → [`commit`], analysis lake
//! `nport_sector_flow.v1`, one partition per computation), read as of an instant
//! ([`load_sector_flow`] → [`sector_flow`]). The read model is the UI schema; the desk computes
//! nothing.
//!
//! * As of the computation's instant (the latest filing availability in the lake, or a given
//!   one): each fund's live filing per report date ([`crate::nport::latest_filings`]); per fund
//!   and report quarter (the report date's calendar quarter) its latest report. The last
//!   [`MAX_QUARTERS`] report quarters.
//! * Per (sector, quarter): the value of every live part (exact; rounded to cents when the exact
//!   sum leaves its range), the funds holding the sector, its instruments.
//! * Flow (the price effect out): the panel = the funds that reported both the quarter and the one
//!   before. Per panel fund and instrument, (shares Q − shares Q−1) × **the fund's own value per
//!   share in its Q report** (N-PORT's valuation at that fund's report date); a fund that sold out
//!   is priced at the instrument's implied price of the quarter (Σ value ÷ Σ shares of its live
//!   parts), else at its own Q−1 price; a position with none is counted `unpriced`. Shares are the
//!   `NS` balances. `flow_pct` = the flow ÷ the panel's value of the sector the quarter before.
//! * The fund × instrument pairing never sits in memory: the live parts are staged in a SQLite file
//!   and read back ordered by instrument, one instrument's parts at a time.
//! * Sectors ([`sector_map`]): the analysis lake's `instrument_reference` `sector` of the US
//!   sector source's rows ([`crate::compute::US_SECTOR_SOURCES`]: the NASDAQ screener's label until
//!   the T4.12 switch; the newest row of the ticker knowable at the instant) → the atlas
//!   taxonomy's `sectors[].us_sector` → its `id` — one classification for every quarter of a
//!   computation (as of the computation). An instrument without one is `UNMAPPED`.
//! * A quarter is `in_progress` while its report window (quarter end + [`FILING_WINDOW_DAYS`]) is
//!   later than the latest filing date read: more funds will report it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use arrow::array::{BooleanArray, Date32Array, Float64Array, Int32Array, Int64Array, StringArray};
use arrow::record_batch::RecordBatch;
use chrono::{Datelike, Duration, Months, NaiveDate};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use stock_domain::canonical::{NPORT_CONTRIBUTIONS_DATASET, visit_nport_contribution_rows};
use stock_domain::market::MarketId;
use stock_lake::analysis_schema::{
    INSTRUMENT_REFERENCE_DATASET, NPORT_SECTOR_FLOW_DATASET, NPORT_SECTOR_FLOW_V1,
    nport_sector_flow_schema_v1,
};
use stock_lake::layout;
use stock_lake::reader::{Verify, VisitError, visit_partition};
use stock_symbol::SymbolMaster;

use crate::compute::{CommitReport, US_SECTOR_SOURCES, commit_one};
use crate::error::{AnalysisError, Result, invalid};
use crate::ingest::read_committed;
use crate::nport::{
    DecimalSum, Filing, coverage_gaps, latest_filings, quarter_partitions, read_filings,
};
use crate::nport_models::{
    BlankReason, CoverageGap, Exact, Measured, Missing, Tickers, blank_if, lag_sentence,
    no_ticker_reason,
};
use crate::table::{Cell, Table, column, opt_bool, opt_date, opt_f64, opt_i32, opt_i64, opt_str};
use crate::time::{date_label, date32};

/// `ui.nport_sector_flow.v1`.
pub const SECTOR_SCHEMA: &str = "ui.nport_sector_flow.v1";
/// The computation's rule (on every row).
pub const RULE_VERSION: &str = "nport_sector_flow.2026-10-15.1";
/// The flow's price basis (module doc).
pub const PRICE_BASIS: &str = "IMPLIED_NPORT_VALUE_PER_SHARE";
/// The price basis in words.
pub const PRICE_BASIS_TEXT: &str = "각 펀드가 그 분기 보고에 적은 종목 가치 ÷ 주식 수(그 펀드 보고일의 N-PORT 평가)로 \
     주식 수 변화의 값을 매긴다. 다 판 펀드는 그 종목의 분기 내재 가격(산 제출 Σ가치 ÷ Σ주식 수), 그것도 없으면 그 펀드의 \
     직전 분기 가격.";
/// The atlas taxonomy file (the desk's).
pub const TAXONOMY_FILE: &str = "config/atlas_taxonomy.v1.json";
/// The sector of an instrument the taxonomy cannot place.
pub const UNMAPPED: &str = "UNMAPPED";
/// Report quarters a computation states, the latest last.
pub const MAX_QUARTERS: i32 = 12;
/// Instruments that drove a sector's flow, per quarter.
pub const DRIVERS: usize = 5;
/// The N-PORT filing deadline after a report date (Form N-PORT: 60 days).
pub const FILING_WINDOW_DAYS: i64 = 60;
/// Months of `instrument_reference` the sector map reads, the instant's month first.
pub const SECTOR_MONTHS: u32 = 3;

// ── quarters ────────────────────────────────────────────────────────────────────────────────

/// `YYYYqN` of a quarter index (year × 4 + quarter − 1).
pub fn quarter_label(index: i32) -> String {
    format!("{}q{}", index.div_euclid(4), index.rem_euclid(4) + 1)
}

/// The quarter index of `YYYYqN`.
pub fn parse_quarter(label: &str) -> Option<i32> {
    let (year, quarter) = label.split_once('q')?;
    let (year, quarter): (i32, i32) = (year.parse().ok()?, quarter.parse().ok()?);
    (1..=4).contains(&quarter).then_some(year * 4 + quarter - 1)
}

/// The quarter index of an ISO report date.
pub fn quarter_of_report(iso: &str) -> Option<i32> {
    let day = NaiveDate::parse_from_str(iso, "%Y-%m-%d").ok()?;
    Some(day.year() * 4 + i32::try_from(day.month0() / 3).ok()?)
}

/// The last day of a quarter index.
pub fn quarter_end(index: i32) -> Option<NaiveDate> {
    let (year, quarter) = (index.div_euclid(4), index.rem_euclid(4));
    let next = if quarter == 3 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, u32::try_from(quarter).ok()? * 3 + 4, 1)
    }?;
    next.pred_opt()
}

fn utc_day(ns: i64) -> NaiveDate {
    chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(ns).date_naive()
}

// ── the taxonomy and the sector map ─────────────────────────────────────────────────────────

/// One atlas sector.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct SectorDecl {
    /// `TECH` …
    pub id: String,
    /// Its Korean name.
    pub name: String,
    /// The NASDAQ screener's label it stands for.
    #[serde(default)]
    pub us_sector: Option<String>,
}

/// The atlas taxonomy's sectors (`config/atlas_taxonomy.v1.json`; a hand-versioned file, not a
/// PIT dataset — its `version` goes into every row).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Taxonomy {
    /// `atlas_taxonomy.v1`.
    pub schema: String,
    /// `1.1.0` …
    pub version: String,
    /// The sectors, in the file's order.
    pub sectors: Vec<SectorDecl>,
}

impl Taxonomy {
    /// Reads and checks the file.
    ///
    /// # Errors
    ///
    /// A file that cannot be read, is not `atlas_taxonomy.v1` or names no sector.
    pub fn load(path: &Path) -> Result<Taxonomy> {
        let text = std::fs::read_to_string(path)?;
        let taxonomy: Taxonomy =
            serde_json::from_str(&text).map_err(|e| invalid(format!("{}: {e}", path.display())))?;
        if taxonomy.schema != "atlas_taxonomy.v1" || taxonomy.sectors.is_empty() {
            return Err(invalid(format!(
                "{}: not an atlas_taxonomy.v1 file with sectors",
                path.display()
            )));
        }
        Ok(taxonomy)
    }

    /// The sector a NASDAQ screener label stands for.
    pub fn us(&self, label: &str) -> Option<&SectorDecl> {
        let label = label.trim();
        self.sectors
            .iter()
            .find(|s| s.us_sector.as_deref() == Some(label))
    }

    fn name(&self, id: &str) -> String {
        self.sectors
            .iter()
            .find(|s| s.id == id)
            .map_or_else(|| "섹터 매핑 없음".to_string(), |s| s.name.clone())
    }
}

/// A ticker as the sector map keys it: upper case, a class share's `/` as `.` (`BRK/B` = `BRK.B`).
pub fn ticker_key(ticker: &str) -> String {
    ticker.trim().to_ascii_uppercase().replace('/', ".")
}

/// Ticker key ([`ticker_key`]) → the taxonomy's sector id, from the analysis lake's US
/// `instrument_reference` rows knowable at `as_of_ns` (the instant's month and the
/// [`SECTOR_MONTHS`] − 1 before; the newest row of a ticker that states a sector).
///
/// # Errors
///
/// A partition that cannot be read or did not verify.
pub fn sector_map(
    analysis: &Path,
    taxonomy: &Taxonomy,
    as_of_ns: i64,
) -> Result<HashMap<String, String>> {
    let today = utc_day(as_of_ns);
    let mut newest: HashMap<String, ((i32, i64), String)> = HashMap::new();
    for back in 0..SECTOR_MONTHS {
        let Some(month) = today.checked_sub_months(Months::new(back)) else {
            continue;
        };
        let partition = format!("market=US/period={:04}-{:02}", month.year(), month.month());
        let dir = layout::partition_dir(analysis, INSTRUMENT_REFERENCE_DATASET, &partition)?;
        if layout::read_current(&dir)?.is_none() {
            continue;
        }
        let outcome = visit_partition(
            analysis,
            INSTRUMENT_REFERENCE_DATASET,
            &partition,
            Verify::Sha256,
            |batch| -> Result<()> {
                let ids = column::<StringArray>(&batch, "instrument_id")?;
                let sources = column::<StringArray>(&batch, "source_id")?;
                let sectors = column::<StringArray>(&batch, "sector")?;
                let days = column::<Date32Array>(&batch, "as_of_date")?;
                let available = column::<Int64Array>(&batch, "available_at_ns")?;
                let ingested = column::<Int64Array>(&batch, "ingested_at_ns")?;
                for i in 0..batch.num_rows() {
                    // One classification: the US sector source's rows only (T4.12 — another
                    // source's `sector` would mix taxonomies across tickers).
                    if !US_SECTOR_SOURCES.contains(&sources.value(i)) {
                        continue;
                    }
                    let Some(label) = opt_str(sectors, i) else {
                        continue;
                    };
                    let knowable = opt_i64(available, i).unwrap_or_else(|| ingested.value(i));
                    if knowable > as_of_ns {
                        continue;
                    }
                    let Some(sector) = taxonomy.us(label) else {
                        continue;
                    };
                    let rank = (days.value(i), knowable);
                    let key = ticker_key(ids.value(i));
                    match newest.get(&key) {
                        Some((held, _)) if *held >= rank => {}
                        _ => {
                            newest.insert(key, (rank, sector.id.clone()));
                        }
                    }
                }
                Ok(())
            },
        )
        .map_err(|e| match e {
            VisitError::Lake(e) => AnalysisError::from(e),
            VisitError::Visitor(e) => e,
        })?;
        if let Some(q) = outcome.quarantined.first() {
            return Err(invalid(format!(
                "{INSTRUMENT_REFERENCE_DATASET}/{partition}: {} did not verify ({})",
                q.path, q.reason
            )));
        }
    }
    Ok(newest
        .into_iter()
        .map(|(ticker, (_, sector))| (ticker, sector))
        .collect())
}

/// Instrument id → its US ticker at `at_ns` (the master's US listing valid then; of two, the one
/// that started last).
pub fn us_tickers(master: &SymbolMaster, at_ns: i64) -> HashMap<String, String> {
    let mut best: HashMap<String, (i64, String)> = HashMap::new();
    for listing in master.records() {
        if !listing.venue().is_some_and(|v| v.market() == MarketId::Us)
            || !listing.is_valid_at(at_ns)
        {
            continue;
        }
        let id = listing.instrument().as_str().to_string();
        match best.get(&id) {
            Some((from, _)) if *from >= listing.valid_from_ns() => {}
            _ => {
                best.insert(id, (listing.valid_from_ns(), listing.symbol().to_string()));
            }
        }
    }
    best.into_iter()
        .map(|(id, (_, ticker))| (id, ticker))
        .collect()
}

// ── the plan: which filing is each fund's report of each quarter ────────────────────────────

/// The live reports a computation reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// The knowledge instant.
    pub as_of_ns: i64,
    /// Accession → (holder index, quarter index): each fund's latest live report of a quarter.
    pub wanted: HashMap<String, (u32, i32)>,
    /// Holder index → the quarters it reported.
    pub reported: Vec<BTreeSet<i32>>,
    /// Quarter → (funds that reported it, the latest report date).
    pub quarters: BTreeMap<i32, (i64, String)>,
    /// The latest filing date among the reports.
    pub latest_filed: Option<String>,
}

impl Plan {
    /// Whether the holder reported both `quarter` and the one before (the flow's panel).
    pub fn in_panel(&self, holder: u32, quarter: i32) -> bool {
        self.reported
            .get(holder as usize)
            .is_some_and(|q| q.contains(&quarter) && q.contains(&(quarter - 1)))
    }

    /// The panel's size for `quarter`.
    pub fn panel(&self, quarter: i32) -> i64 {
        self.reported
            .iter()
            .filter(|q| q.contains(&quarter) && q.contains(&(quarter - 1)))
            .count() as i64
    }

    /// Whether `quarter`'s report window reaches past the latest filing read.
    pub fn in_progress(&self, quarter: i32) -> bool {
        let window = quarter_end(quarter).map(|end| end + Duration::days(FILING_WINDOW_DAYS));
        match (
            window,
            self.latest_filed
                .as_deref()
                .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()),
        ) {
            (Some(window), Some(filed)) => window > filed,
            _ => true,
        }
    }
}

/// The plan of `filings` as of `as_of_ns` (module doc): the last `max_quarters` report quarters.
pub fn plan(filings: &[Filing], as_of_ns: i64, max_quarters: i32) -> Plan {
    let live = latest_filings(filings, as_of_ns);
    let filed: HashMap<&str, Option<&str>> = filings
        .iter()
        .map(|f| (f.accession.as_str(), f.filing_date.as_deref()))
        .collect();
    let mut chosen: HashMap<(&str, i32), (&str, &str)> = HashMap::new();
    for ((holder, report), accession) in &live {
        let Some(quarter) = quarter_of_report(report) else {
            continue;
        };
        let slot = chosen
            .entry((holder.as_str(), quarter))
            .or_insert((report.as_str(), accession.as_str()));
        if report.as_str() > slot.0 {
            *slot = (report.as_str(), accession.as_str());
        }
    }
    let mut plan = Plan {
        as_of_ns,
        ..Plan::default()
    };
    let Some(latest) = chosen.keys().map(|(_, q)| *q).max() else {
        return plan;
    };
    let first = latest - max_quarters + 1;
    let mut sorted: Vec<_> = chosen
        .into_iter()
        .filter(|((_, q), _)| *q >= first)
        .collect();
    sorted.sort_unstable();
    let mut holders: HashMap<&str, u32> = HashMap::new();
    for ((holder, quarter), (report, accession)) in sorted {
        let next = u32::try_from(holders.len()).unwrap_or(u32::MAX);
        let index = *holders.entry(holder).or_insert(next);
        if index as usize == plan.reported.len() {
            plan.reported.push(BTreeSet::new());
        }
        plan.reported[index as usize].insert(quarter);
        plan.wanted.insert(accession.to_string(), (index, quarter));
        let entry = plan.quarters.entry(quarter).or_insert((0, String::new()));
        entry.0 += 1;
        if report > entry.1.as_str() {
            entry.1 = report.to_string();
        }
        if let Some(Some(day)) = filed.get(accession)
            && plan.latest_filed.as_deref().is_none_or(|held| *day > held)
        {
            plan.latest_filed = Some((*day).to_string());
        }
    }
    plan
}

// ── the flows ───────────────────────────────────────────────────────────────────────────────

/// One instrument's live parts: (quarter, holder) → (shares, value), each an exact sum.
pub type Cells = BTreeMap<(i32, u32), (DecimalSum, DecimalSum)>;

/// An instrument's flow in its sector's quarter.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Driver {
    /// The instrument.
    pub instrument_id: String,
    /// Its display ticker.
    pub ticker: Option<String>,
    /// Why `ticker` is `null` (the symbol master states no US ticker for it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ticker_blank_reason: Option<BlankReason>,
    /// Σ (shares Q − shares Q−1) × price over the panel (USD).
    pub flow_usd: f64,
    /// Σ (shares Q − shares Q−1) over the panel.
    pub shares_change: f64,
}

#[derive(Clone, Debug, Default)]
struct SectorQuarter {
    value: DecimalSum,
    holders: HashSet<u32>,
    instruments: i64,
    flow: f64,
    panel_prev_value: f64,
    panel_holders: HashSet<u32>,
    unpriced: i64,
    drivers: Vec<Driver>,
}

/// The sector sums of a computation, one instrument at a time ([`Flows::add`]).
#[derive(Clone, Debug, Default)]
pub struct Flows {
    by: BTreeMap<(String, i32), SectorQuarter>,
    /// Instruments added.
    pub instruments: usize,
    /// Of them, `UNMAPPED`.
    pub unmapped: usize,
    /// Panel positions without a price.
    pub unpriced: i64,
}

fn approx(sum: &DecimalSum) -> Option<f64> {
    sum.exact()
        .or_else(|| sum.rounded(6))
        .map(|(raw, scale)| raw as f64 / 10f64.powi(i32::from(scale)))
}

fn add_sum(into: &mut DecimalSum, part: &DecimalSum) {
    match part.exact().or_else(|| part.rounded(6)) {
        Some(pair) => into.add_exact(pair, part.count),
        None if part.count > 0 => into.add_out_of_range(part.count),
        None => {}
    }
}

fn trim(drivers: &mut Vec<Driver>) {
    drivers.sort_by(|a, b| {
        b.flow_usd
            .abs()
            .total_cmp(&a.flow_usd.abs())
            .then_with(|| a.instrument_id.cmp(&b.instrument_id))
    });
    drivers.truncate(DRIVERS);
}

impl Flows {
    /// Adds one instrument's parts in `sector` (module doc).
    pub fn add(
        &mut self,
        plan: &Plan,
        sector: &str,
        instrument: &str,
        ticker: Option<&str>,
        cells: &Cells,
    ) {
        self.instruments += 1;
        self.unmapped += usize::from(sector == UNMAPPED);
        let mut by_quarter: BTreeMap<i32, BTreeMap<u32, (f64, Option<f64>)>> = BTreeMap::new();
        for (&(quarter, holder), (shares, value)) in cells {
            let slot = self.by.entry((sector.to_string(), quarter)).or_default();
            add_sum(&mut slot.value, value);
            slot.holders.insert(holder);
            by_quarter
                .entry(quarter)
                .or_default()
                .insert(holder, (approx(shares).unwrap_or(0.0), approx(value)));
        }
        for quarter in by_quarter.keys() {
            if let Some(slot) = self.by.get_mut(&(sector.to_string(), *quarter)) {
                slot.instruments += 1;
            }
        }
        let implied: BTreeMap<i32, f64> = by_quarter
            .iter()
            .filter_map(|(quarter, holders)| {
                let (mut value, mut shares) = (0.0, 0.0);
                for (s, v) in holders.values() {
                    if let Some(v) = v
                        && *s > 0.0
                    {
                        value += v;
                        shares += s;
                    }
                }
                (shares > 0.0).then(|| (*quarter, value / shares))
            })
            .collect();
        let flowing: BTreeSet<i32> = by_quarter
            .keys()
            .flat_map(|q| [*q, q + 1])
            .filter(|q| plan.quarters.contains_key(q) && plan.quarters.contains_key(&(q - 1)))
            .collect();
        let empty = BTreeMap::new();
        for quarter in flowing {
            let now = by_quarter.get(&quarter).unwrap_or(&empty);
            let before = by_quarter.get(&(quarter - 1)).unwrap_or(&empty);
            let panel: BTreeSet<u32> = now
                .keys()
                .chain(before.keys())
                .copied()
                .filter(|holder| plan.in_panel(*holder, quarter))
                .collect();
            if panel.is_empty() {
                continue;
            }
            let slot = self.by.entry((sector.to_string(), quarter)).or_default();
            let (mut flow, mut change, mut priced) = (0.0, 0.0, false);
            for holder in panel {
                let (s_now, v_now) = now.get(&holder).copied().unwrap_or((0.0, None));
                let (s_before, v_before) = before.get(&holder).copied().unwrap_or((0.0, None));
                slot.panel_prev_value += v_before.unwrap_or(0.0);
                if s_now == 0.0 && s_before == 0.0 {
                    continue;
                }
                slot.panel_holders.insert(holder);
                let own = |s: f64, v: Option<f64>| v.filter(|_| s > 0.0).map(|v| v / s);
                let Some(price) = own(s_now, v_now)
                    .or_else(|| implied.get(&quarter).copied())
                    .or_else(|| own(s_before, v_before))
                else {
                    slot.unpriced += 1;
                    self.unpriced += 1;
                    continue;
                };
                flow += (s_now - s_before) * price;
                change += s_now - s_before;
                priced = true;
            }
            if priced {
                slot.flow += flow;
                slot.drivers.push(Driver {
                    instrument_id: instrument.to_string(),
                    ticker: ticker.map(str::to_string),
                    ticker_blank_reason: blank_if(ticker.as_ref(), no_ticker_reason),
                    flow_usd: flow,
                    shares_change: change,
                });
                if slot.drivers.len() > 4 * DRIVERS {
                    trim(&mut slot.drivers);
                }
            }
        }
    }
}

// ── the rows (`nport_sector_flow.v1`) ───────────────────────────────────────────────────────

/// One `nport_sector_flow.v1` row (`stock_lake::analysis_schema::nport_sector_flow_schema_v1`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowRow {
    /// `US`.
    pub market: String,
    /// The UTC day of the knowledge instant (the partition's).
    pub computed_on: i32,
    /// `QUARTER` · `SECTOR` · `DRIVER` · `GAP`.
    pub row_kind: String,
    /// `YYYYqN` (`GAP`: the data set).
    pub quarter: String,
    /// The sector id, or `UNMAPPED`.
    pub sector: Option<String>,
    /// Its name.
    pub sector_name: Option<String>,
    /// `DRIVER`: the instrument.
    pub instrument_id: Option<String>,
    /// `DRIVER`: its ticker.
    pub ticker: Option<String>,
    /// `SECTOR`: the value sum.
    pub value: Option<(i64, u8)>,
    /// `SECTOR`: its parts that were numbers.
    pub value_n: Option<i64>,
    /// `QUARTER`: funds that reported; `SECTOR`: funds holding it.
    pub funds: Option<i64>,
    /// `SECTOR`: instruments.
    pub instruments: Option<i64>,
    /// `QUARTER`: the panel; `SECTOR`: panel funds that held it either quarter.
    pub panel_funds: Option<i64>,
    /// `SECTOR`, `DRIVER`: the panel's flow (USD).
    pub flow_usd: Option<f64>,
    /// `SECTOR`: the panel's value of it the quarter before (USD).
    pub panel_value_prev_usd: Option<f64>,
    /// `DRIVER`: the panel's share change.
    pub shares_change: Option<f64>,
    /// `SECTOR`: panel positions without a price.
    pub unpriced: Option<i64>,
    /// `QUARTER`.
    pub in_progress: Option<bool>,
    /// `QUARTER`: the latest report date; `GAP`: the latest report date the data set touches.
    pub report_date_max: Option<i32>,
    /// The taxonomy's version.
    pub taxonomy_version: String,
    /// The knowledge instant.
    pub available_at_ns: i64,
    /// The contribution partitions' generations read.
    pub source_revision: String,
    /// [`RULE_VERSION`].
    pub rule_version: String,
    /// When it was computed.
    pub computed_at_ns: i64,
}

impl FlowRow {
    /// `<kind>|<quarter>[|<sector>[|<instrument>]]`.
    pub fn key(&self) -> String {
        let mut key = format!("{}|{}", self.row_kind, self.quarter);
        for part in [&self.sector, &self.instrument_id].into_iter().flatten() {
            key.push('|');
            key.push_str(part);
        }
        key
    }
}

/// What every row of a computation carries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stamp {
    /// The knowledge instant.
    pub available_at_ns: i64,
    /// The taxonomy's version.
    pub taxonomy_version: String,
    /// The contribution partitions' generations read.
    pub source_revision: String,
    /// When it was computed.
    pub computed_at_ns: i64,
}

/// The rows of a computation.
pub fn rows(
    plan: &Plan,
    flows: &Flows,
    taxonomy: &Taxonomy,
    gaps: &[(String, String)],
    stamp: &Stamp,
) -> Vec<FlowRow> {
    let base = FlowRow {
        market: "US".to_string(),
        computed_on: date32(utc_day(stamp.available_at_ns)),
        taxonomy_version: stamp.taxonomy_version.clone(),
        available_at_ns: stamp.available_at_ns,
        source_revision: stamp.source_revision.clone(),
        rule_version: RULE_VERSION.to_string(),
        computed_at_ns: stamp.computed_at_ns,
        ..FlowRow::default()
    };
    let day = |iso: &str| NaiveDate::parse_from_str(iso, "%Y-%m-%d").ok().map(date32);
    let mut out = Vec::new();
    for (quarter, (funds, latest)) in &plan.quarters {
        out.push(FlowRow {
            row_kind: "QUARTER".to_string(),
            quarter: quarter_label(*quarter),
            funds: Some(*funds),
            panel_funds: Some(plan.panel(*quarter)),
            in_progress: Some(plan.in_progress(*quarter)),
            report_date_max: day(latest),
            ..base.clone()
        });
    }
    for ((sector, quarter), slot) in &flows.by {
        if !plan.quarters.contains_key(quarter) {
            continue;
        }
        let label = quarter_label(*quarter);
        let flowing = plan.quarters.contains_key(&(quarter - 1)) && plan.panel(*quarter) > 0;
        let name = if sector == UNMAPPED {
            "섹터 매핑 없음".to_string()
        } else {
            taxonomy.name(sector)
        };
        let value = Exact::of_sum(&slot.value);
        out.push(FlowRow {
            row_kind: "SECTOR".to_string(),
            quarter: label.clone(),
            sector: Some(sector.clone()),
            sector_name: Some(name.clone()),
            value: value.raw.map(|raw| (raw, value.scale)),
            value_n: Some(value.n),
            funds: Some(slot.holders.len() as i64),
            instruments: Some(slot.instruments),
            panel_funds: Some(slot.panel_holders.len() as i64),
            flow_usd: flowing.then_some(slot.flow),
            panel_value_prev_usd: flowing.then_some(slot.panel_prev_value),
            unpriced: Some(slot.unpriced),
            ..base.clone()
        });
        let mut drivers = slot.drivers.clone();
        trim(&mut drivers);
        for driver in drivers {
            out.push(FlowRow {
                row_kind: "DRIVER".to_string(),
                quarter: label.clone(),
                sector: Some(sector.clone()),
                sector_name: Some(name.clone()),
                instrument_id: Some(driver.instrument_id),
                ticker: driver.ticker,
                flow_usd: Some(driver.flow_usd),
                shares_change: Some(driver.shares_change),
                ..base.clone()
            });
        }
    }
    for (data_set, end) in gaps {
        out.push(FlowRow {
            row_kind: "GAP".to_string(),
            quarter: data_set.clone(),
            report_date_max: day(end),
            ..base.clone()
        });
    }
    out
}

/// The partition of a computation: `market=US/computed=<YYYY-MM-DD>`.
pub fn partition(computed_on: i32) -> String {
    format!("market=US/computed={}", date_label(computed_on))
}

/// The rows as one batch, sorted by key.
///
/// # Errors
///
/// A row the contract refuses.
pub fn batch(rows: &[FlowRow]) -> Result<RecordBatch> {
    let table = Table::new(nport_sector_flow_schema_v1());
    let mut sorted: Vec<&FlowRow> = rows.iter().collect();
    sorted.sort_by_key(|r| r.key());
    let mut out = Vec::with_capacity(sorted.len());
    for r in sorted {
        let mut c = table.row();
        let s = |v: &str| Cell::Str(v.to_string());
        table.set(&mut c, "market", s(&r.market))?;
        table.set(&mut c, "computed_on", Cell::Date(r.computed_on))?;
        table.set(&mut c, "row_key", Cell::Str(r.key()))?;
        table.set(&mut c, "row_kind", s(&r.row_kind))?;
        table.set(&mut c, "quarter", s(&r.quarter))?;
        table.set(&mut c, "sector", Cell::opt_str(r.sector.clone()))?;
        table.set(&mut c, "sector_name", Cell::opt_str(r.sector_name.clone()))?;
        table.set(
            &mut c,
            "instrument_id",
            Cell::opt_str(r.instrument_id.clone()),
        )?;
        table.set(&mut c, "ticker", Cell::opt_str(r.ticker.clone()))?;
        table.set(&mut c, "value_raw", Cell::opt_i64(r.value.map(|v| v.0)))?;
        table.set(
            &mut c,
            "value_scale",
            Cell::opt_i32(r.value.map(|v| i32::from(v.1))),
        )?;
        table.set(&mut c, "value_n", Cell::opt_i64(r.value_n))?;
        table.set(&mut c, "funds", Cell::opt_i64(r.funds))?;
        table.set(&mut c, "instruments", Cell::opt_i64(r.instruments))?;
        table.set(&mut c, "panel_funds", Cell::opt_i64(r.panel_funds))?;
        table.set(&mut c, "flow_usd", Cell::opt_f64(r.flow_usd))?;
        table.set(
            &mut c,
            "panel_value_prev_usd",
            Cell::opt_f64(r.panel_value_prev_usd),
        )?;
        table.set(&mut c, "shares_change", Cell::opt_f64(r.shares_change))?;
        table.set(&mut c, "unpriced", Cell::opt_i64(r.unpriced))?;
        table.set(&mut c, "in_progress", Cell::opt_bool(r.in_progress))?;
        table.set(&mut c, "report_date_max", Cell::opt_date(r.report_date_max))?;
        table.set(&mut c, "taxonomy_version", s(&r.taxonomy_version))?;
        table.set(&mut c, "available_at_ns", Cell::I64(r.available_at_ns))?;
        table.set(&mut c, "source_revision", s(&r.source_revision))?;
        table.set(&mut c, "rule_version", s(&r.rule_version))?;
        table.set(&mut c, "computed_at_ns", Cell::I64(r.computed_at_ns))?;
        out.push(c);
    }
    table.batch(&out)
}

/// The rows of a batch.
///
/// # Errors
///
/// A column the contract does not have.
pub fn rows_of(batch: &RecordBatch) -> Result<Vec<FlowRow>> {
    let text = |name: &str| column::<StringArray>(batch, name);
    let (market, kind, quarter, sector, sector_name, instrument, ticker) = (
        text("market")?,
        text("row_kind")?,
        text("quarter")?,
        text("sector")?,
        text("sector_name")?,
        text("instrument_id")?,
        text("ticker")?,
    );
    let (taxonomy, revision, rule) = (
        text("taxonomy_version")?,
        text("source_revision")?,
        text("rule_version")?,
    );
    let int = |name: &str| column::<Int64Array>(batch, name);
    let float = |name: &str| column::<Float64Array>(batch, name);
    let computed_on = column::<Date32Array>(batch, "computed_on")?;
    let report_max = column::<Date32Array>(batch, "report_date_max")?;
    let value_scale = column::<Int32Array>(batch, "value_scale")?;
    let in_progress = column::<BooleanArray>(batch, "in_progress")?;
    let (value_raw, value_n, funds, instruments, panel, unpriced, available, computed_at) = (
        int("value_raw")?,
        int("value_n")?,
        int("funds")?,
        int("instruments")?,
        int("panel_funds")?,
        int("unpriced")?,
        int("available_at_ns")?,
        int("computed_at_ns")?,
    );
    let (flow, prev, change) = (
        float("flow_usd")?,
        float("panel_value_prev_usd")?,
        float("shares_change")?,
    );
    let owned = |array: &StringArray, i: usize| opt_str(array, i).map(str::to_string);
    let mut out = Vec::with_capacity(batch.num_rows());
    for i in 0..batch.num_rows() {
        out.push(FlowRow {
            market: market.value(i).to_string(),
            computed_on: computed_on.value(i),
            row_kind: kind.value(i).to_string(),
            quarter: quarter.value(i).to_string(),
            sector: owned(sector, i),
            sector_name: owned(sector_name, i),
            instrument_id: owned(instrument, i),
            ticker: owned(ticker, i),
            value: opt_i64(value_raw, i)
                .zip(opt_i32(value_scale, i).and_then(|s| u8::try_from(s).ok())),
            value_n: opt_i64(value_n, i),
            funds: opt_i64(funds, i),
            instruments: opt_i64(instruments, i),
            panel_funds: opt_i64(panel, i),
            flow_usd: opt_f64(flow, i),
            panel_value_prev_usd: opt_f64(prev, i),
            shares_change: opt_f64(change, i),
            unpriced: opt_i64(unpriced, i),
            in_progress: opt_bool(in_progress, i),
            report_date_max: opt_date(report_max, i),
            taxonomy_version: taxonomy.value(i).to_string(),
            available_at_ns: available.value(i),
            source_revision: revision.value(i).to_string(),
            rule_version: rule.value(i).to_string(),
            computed_at_ns: computed_at.value(i),
        });
    }
    Ok(out)
}

// ── the computation ─────────────────────────────────────────────────────────────────────────

/// What a computation reads.
pub struct SectorInputs<'a> {
    /// `…/lake/canonical` (`nport_contributions.v1`).
    pub canonical: &'a Path,
    /// The atlas taxonomy.
    pub taxonomy: &'a Taxonomy,
    /// Ticker key → sector id ([`sector_map`]).
    pub sectors: &'a HashMap<String, String>,
    /// Instrument id → ticker ([`us_tickers`]).
    pub tickers: Tickers<'a>,
    /// Where the staging file goes (removed at the end).
    pub scratch: &'a Path,
}

/// A computation's counts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ComputeReport {
    /// `FILING` rows read.
    pub filings: usize,
    /// Fund reports (one per fund and quarter).
    pub reports: usize,
    /// Report quarters.
    pub quarters: usize,
    /// Live parts staged.
    pub parts: u64,
    /// Instruments.
    pub instruments: usize,
    /// Of them, `UNMAPPED`.
    pub unmapped: usize,
    /// Panel positions without a price.
    pub unpriced: i64,
}

/// One computation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Computation {
    /// The knowledge instant.
    pub as_of_ns: i64,
    /// Its rows.
    pub rows: Vec<FlowRow>,
    /// Its counts.
    pub report: ComputeReport,
}

/// Removes the staging file when dropped.
struct Staging(PathBuf);

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn add_cell(sum: &mut DecimalSum, raw: Option<i64>, scale: Option<i64>, count: i64) {
    match raw.zip(scale.and_then(|s| u8::try_from(s).ok())) {
        Some(pair) => sum.add_exact(pair, count),
        None if count > 0 => sum.add_out_of_range(count),
        None => {}
    }
}

/// The computation as of `as_of_ns` (`None` = the latest filing availability in the lake);
/// `None` when the lake holds no filing.
///
/// # Errors
///
/// A partition that cannot be read or did not verify; the staging file.
pub fn compute(
    inputs: &SectorInputs<'_>,
    as_of_ns: Option<i64>,
    computed_at_ns: i64,
) -> Result<Option<Computation>> {
    let filings = read_filings(inputs.canonical)?;
    let Some(latest) = filings.iter().map(|f| f.available_at_ns).max() else {
        return Ok(None);
    };
    let as_of = as_of_ns.unwrap_or(latest);
    let plan = plan(&filings, as_of, MAX_QUARTERS);
    if plan.quarters.is_empty() {
        return Ok(None);
    }
    let mut report = ComputeReport {
        filings: filings.len(),
        reports: plan.wanted.len(),
        quarters: plan.quarters.len(),
        ..ComputeReport::default()
    };
    drop(filings);
    std::fs::create_dir_all(inputs.scratch)?;
    let path = inputs.scratch.join(format!(
        "nport_sector_{}_{computed_at_ns}.sqlite",
        std::process::id()
    ));
    let staging = Staging(path);
    let db = Connection::open(&staging.0)?;
    db.execute_batch(
        "PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF; PRAGMA temp_store=FILE;
         CREATE TABLE part (instrument TEXT NOT NULL, q INTEGER NOT NULL, holder INTEGER NOT NULL,
           shares_raw INTEGER, shares_scale INTEGER, shares_n INTEGER NOT NULL,
           value_raw INTEGER, value_scale INTEGER, value_n INTEGER NOT NULL);
         BEGIN;",
    )?;
    let mut revisions = Vec::new();
    {
        let mut insert =
            db.prepare("INSERT INTO part VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)")?;
        for partition in quarter_partitions(inputs.canonical, NPORT_CONTRIBUTIONS_DATASET)? {
            let mut failed: Option<AnalysisError> = None;
            let outcome = visit_partition(
                inputs.canonical,
                NPORT_CONTRIBUTIONS_DATASET,
                &partition,
                Verify::Sha256,
                |batch| {
                    visit_nport_contribution_rows(&batch, |row| {
                        if failed.is_some() || row.row_kind != "ISSUER" {
                            return Ok(());
                        }
                        let (Some(instrument), Some(&(holder, quarter))) =
                            (row.instrument_id, plan.wanted.get(row.accession))
                        else {
                            return Ok(());
                        };
                        match insert.execute(params![
                            instrument,
                            quarter,
                            holder,
                            row.shares_raw,
                            row.shares_scale.map(i64::from),
                            row.shares_n,
                            row.value_raw,
                            row.value_scale.map(i64::from),
                            row.value_n,
                        ]) {
                            Ok(_) => report.parts += 1,
                            Err(e) => failed = Some(e.into()),
                        }
                        Ok(())
                    })
                    .map_err(|e| invalid(format!("{partition}: {e}")))
                },
            )
            .map_err(|e| match e {
                VisitError::Lake(e) => AnalysisError::from(e),
                VisitError::Visitor(e) => e,
            })?;
            if let Some(e) = failed {
                return Err(e);
            }
            if let Some(q) = outcome.quarantined.first() {
                return Err(invalid(format!(
                    "{partition}: {} did not verify ({})",
                    q.path, q.reason
                )));
            }
            revisions.push(format!("{partition}@{}", outcome.generation));
        }
    }
    db.execute_batch("COMMIT;")?;
    let mut flows = Flows::default();
    {
        let mut statement = db.prepare(
            "SELECT instrument, q, holder, shares_raw, shares_scale, shares_n, value_raw,
               value_scale, value_n FROM part ORDER BY instrument, q, holder",
        )?;
        let mut cursor = statement.query([])?;
        let mut current: Option<String> = None;
        let mut cells = Cells::new();
        let finish = |instrument: &str, cells: &Cells, flows: &mut Flows| {
            let ticker = (inputs.tickers)(instrument);
            let sector = ticker
                .as_deref()
                .and_then(|t| inputs.sectors.get(&ticker_key(t)))
                .map_or(UNMAPPED, String::as_str);
            flows.add(&plan, sector, instrument, ticker.as_deref(), cells);
        };
        while let Some(row) = cursor.next()? {
            let instrument: String = row.get(0)?;
            if current.as_deref() != Some(instrument.as_str()) {
                if let Some(done) = current.take() {
                    finish(&done, &cells, &mut flows);
                }
                cells.clear();
                current = Some(instrument);
            }
            let (quarter, holder): (i32, u32) = (row.get(1)?, row.get(2)?);
            let cell = cells.entry((quarter, holder)).or_default();
            add_cell(&mut cell.0, row.get(3)?, row.get(4)?, row.get(5)?);
            add_cell(&mut cell.1, row.get(6)?, row.get(7)?, row.get(8)?);
        }
        if let Some(done) = current {
            finish(&done, &cells, &mut flows);
        }
    }
    drop(db);
    drop(staging);
    report.instruments = flows.instruments;
    report.unmapped = flows.unmapped;
    report.unpriced = flows.unpriced;
    let stamp = Stamp {
        available_at_ns: as_of,
        taxonomy_version: inputs.taxonomy.version.clone(),
        source_revision: revisions.join(","),
        computed_at_ns,
    };
    let gaps = coverage_gaps(inputs.canonical)?;
    Ok(Some(Computation {
        as_of_ns: as_of,
        rows: rows(&plan, &flows, inputs.taxonomy, &gaps, &stamp),
        report,
    }))
}

/// Commits a computation onto its partition (replaced whole; the same content, clock aside,
/// writes nothing).
///
/// # Errors
///
/// A row the contract refuses; the lake refused the commit.
pub fn commit(analysis: &Path, computation: &Computation) -> Result<CommitReport> {
    let Some(first) = computation.rows.first() else {
        return Err(invalid("nport_sector_flow: a computation without rows"));
    };
    commit_one(
        analysis,
        NPORT_SECTOR_FLOW_DATASET,
        NPORT_SECTOR_FLOW_V1,
        &partition(first.computed_on),
        batch(&computation.rows)?,
        &["row_key"],
        &[format!("rule:{RULE_VERSION}")],
    )
}

/// A computation and its commit, as a producer runs it ([`run`]).
#[derive(Clone, Debug)]
pub struct SectorRun<'a> {
    /// `…/lake/canonical` (the parts, the US symbol master).
    pub canonical: &'a Path,
    /// The analysis lake (`instrument_reference`, and the commit's).
    pub analysis: &'a Path,
    /// The atlas taxonomy file.
    pub taxonomy: &'a Path,
    /// Where the staging file goes.
    pub scratch: &'a Path,
    /// The knowledge instant (`None` = the latest filing availability).
    pub as_of_ns: Option<i64>,
    /// Compute and count; no commit.
    pub dry_run: bool,
    /// The clock.
    pub computed_at_ns: i64,
}

/// What [`run`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RunOutcome {
    /// The knowledge instant (`None` = the lake holds no filing: nothing computed).
    pub as_of_ns: Option<i64>,
    /// The taxonomy's version.
    pub taxonomy_version: Option<String>,
    /// Tickers with a sector at the instant.
    pub tickers_with_sector: usize,
    /// The computation's counts.
    pub report: ComputeReport,
    /// Rows written (or that would be).
    pub rows: usize,
    /// The partition.
    pub partition: Option<String>,
    /// Its generation (the current one when unchanged); `None` on a dry run.
    pub generation: Option<u64>,
    /// A new generation was written.
    pub written: bool,
}

/// Reads the taxonomy, resolves tickers (the US symbol master) and sectors (the analysis lake)
/// at the knowledge instant, computes, and — unless a dry run — commits.
///
/// # Errors
///
/// A file or partition that cannot be read; the US master not committed; a refused commit.
pub fn run(job: &SectorRun<'_>) -> Result<RunOutcome> {
    let taxonomy = Taxonomy::load(job.taxonomy)?;
    let as_of = match job.as_of_ns {
        Some(as_of) => Some(as_of),
        None => crate::nport::latest_availability(job.canonical)?,
    };
    let Some(as_of) = as_of else {
        return Ok(RunOutcome::default());
    };
    let master = stock_symbol::arrow_io::load_committed(job.canonical, MarketId::Us)
        .map_err(|e| invalid(format!("US symbol master: {e}")))?;
    if master.events().is_empty() {
        return Err(invalid("US symbol master not committed"));
    }
    let tickers = us_tickers(&master, as_of);
    drop(master);
    let sectors = sector_map(job.analysis, &taxonomy, as_of)?;
    let resolve = |id: &str| tickers.get(id).cloned();
    let inputs = SectorInputs {
        canonical: job.canonical,
        taxonomy: &taxonomy,
        sectors: &sectors,
        tickers: &resolve,
        scratch: job.scratch,
    };
    let mut outcome = RunOutcome {
        as_of_ns: Some(as_of),
        taxonomy_version: Some(taxonomy.version.clone()),
        tickers_with_sector: sectors.len(),
        ..RunOutcome::default()
    };
    let Some(computation) = compute(&inputs, Some(as_of), job.computed_at_ns)? else {
        return Ok(outcome);
    };
    outcome.report = computation.report.clone();
    outcome.rows = computation.rows.len();
    outcome.partition = computation.rows.first().map(|r| partition(r.computed_on));
    if !job.dry_run {
        let written = commit(job.analysis, &computation)?;
        outcome.generation = Some(written.generation);
        outcome.written = written.written;
    }
    Ok(outcome)
}

// ── the read model (`ui.nport_sector_flow.v1`) ──────────────────────────────────────────────

/// The computation a response was read from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Computed {
    /// Its partition's day.
    pub computed_on: String,
    /// Its knowledge instant.
    pub available_at_ns: i64,
    /// The contribution partitions' generations it read.
    pub source_revision: String,
}

/// The taxonomy a computation mapped with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TaxonomyRef {
    /// [`TAXONOMY_FILE`].
    pub file: &'static str,
    /// Its version.
    pub version: String,
}

/// A report quarter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct QuarterInfo {
    /// `YYYYqN`.
    pub quarter: String,
    /// Funds that reported it.
    pub funds: i64,
    /// Of them, funds that also reported the quarter before.
    pub panel_funds: i64,
    /// More funds will report it (module doc).
    pub in_progress: bool,
}

/// A sector's quarter.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SectorPoint {
    /// `YYYYqN`.
    pub quarter: String,
    /// The value its live parts sum to.
    pub value_usd: Exact,
    /// Its value / every sector's (the `UNMAPPED` value out; 0–1).
    pub share: Measured<f64>,
    /// `share` − the quarter before's.
    pub share_change: Measured<f64>,
    /// Funds holding it.
    pub holders: i64,
    /// Its instruments held.
    pub instruments: i64,
    /// `value_usd` − the quarter before's.
    pub value_change: Measured<Exact>,
    /// The panel's flow (USD; the price effect out).
    pub flow_usd: Measured<f64>,
    /// `flow_usd` / the panel's value of it the quarter before.
    pub flow_pct: Measured<f64>,
    /// Panel funds that held it either quarter.
    pub panel_funds: i64,
    /// Panel positions without a price.
    pub unpriced: i64,
    /// The instruments that drove the flow, |flow| first.
    pub drivers: Vec<Driver>,
}

/// One sector's quarters.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SectorSeries {
    /// `TECH` …
    pub sector: String,
    /// Its name.
    pub name: String,
    /// One point per quarter of [`SectorFlow::quarters`].
    pub points: Vec<SectorPoint>,
}

/// The value of instruments the taxonomy could not place.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UnmappedPoint {
    /// `YYYYqN`.
    pub quarter: String,
    /// Their value.
    pub value_usd: Exact,
    /// How many.
    pub instruments: i64,
}

/// `ui.nport_sector_flow.v1`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SectorFlow {
    /// [`SECTOR_SCHEMA`].
    pub schema: &'static str,
    /// `US`.
    pub market: &'static str,
    /// The instant.
    pub as_of_ns: i64,
    /// The computation read.
    pub computed: Option<Computed>,
    /// Why `computed` is `null` (`missing`'s cause).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub computed_blank_reason: Option<BlankReason>,
    /// The lag in words.
    pub lag: String,
    /// The data sets whose parts the computation's lake did not hold.
    pub coverage_gaps: Vec<CoverageGap>,
    /// The taxonomy.
    pub taxonomy: Option<TaxonomyRef>,
    /// Why `taxonomy` is `null` (`missing`'s cause).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taxonomy_blank_reason: Option<BlankReason>,
    /// [`PRICE_BASIS`].
    pub price_basis: &'static str,
    /// [`PRICE_BASIS_TEXT`].
    pub price_basis_text: &'static str,
    /// The quarters, oldest first.
    pub quarters: Vec<QuarterInfo>,
    /// The sectors, the largest in the latest quarter first.
    pub sectors: Vec<SectorSeries>,
    /// `UNMAPPED` per quarter.
    pub unmapped: Vec<UnmappedPoint>,
    /// Why there is nothing to show.
    pub missing: Option<Missing>,
}

fn f64_of(exact: &Exact) -> f64 {
    exact.as_f64().unwrap_or(0.0)
}

fn exact_of(row: Option<&FlowRow>) -> Exact {
    row.map_or_else(Exact::default, |r| Exact {
        raw: r.value.map(|v| v.0),
        scale: r.value.map_or(0, |v| v.1),
        n: r.value_n.unwrap_or(0),
    })
}

/// The response of a computation's `rows` as of `as_of_ns` (module doc).
pub fn sector_flow(rows: &[FlowRow], as_of_ns: i64) -> SectorFlow {
    let mut flow = SectorFlow {
        schema: SECTOR_SCHEMA,
        market: "US",
        as_of_ns,
        computed: None,
        computed_blank_reason: None,
        lag: lag_sentence(None, 0, as_of_ns),
        coverage_gaps: Vec::new(),
        taxonomy: None,
        taxonomy_blank_reason: None,
        price_basis: PRICE_BASIS,
        price_basis_text: PRICE_BASIS_TEXT,
        quarters: Vec::new(),
        sectors: Vec::new(),
        unmapped: Vec::new(),
        missing: None,
    };
    let Some(first) = rows.first() else {
        let missing = Missing::new(
            "NO_SECTOR_COMPUTATION",
            "no N-PORT sector computation is knowable as of the instant",
        );
        let why = BlankReason::of_missing(&missing);
        flow.computed_blank_reason = Some(why.clone());
        flow.taxonomy_blank_reason = Some(why);
        flow.missing = Some(missing);
        return flow;
    };
    flow.computed = Some(Computed {
        computed_on: date_label(first.computed_on),
        available_at_ns: first.available_at_ns,
        source_revision: first.source_revision.clone(),
    });
    flow.taxonomy = Some(TaxonomyRef {
        file: TAXONOMY_FILE,
        version: first.taxonomy_version.clone(),
    });
    let kind = |k: &'static str| rows.iter().filter(move |r| r.row_kind == k);
    let mut quarters: Vec<&FlowRow> = kind("QUARTER").collect();
    quarters.sort_by(|a, b| a.quarter.cmp(&b.quarter));
    flow.quarters = quarters
        .iter()
        .map(|r| QuarterInfo {
            quarter: r.quarter.clone(),
            funds: r.funds.unwrap_or(0),
            panel_funds: r.panel_funds.unwrap_or(0),
            in_progress: r.in_progress.unwrap_or(true),
        })
        .collect();
    let latest_report = quarters.iter().filter_map(|r| r.report_date_max).max();
    flow.lag = lag_sentence(
        latest_report.map(date_label).as_deref(),
        first.available_at_ns,
        as_of_ns,
    );
    flow.coverage_gaps = kind("GAP")
        .map(|r| CoverageGap {
            data_set: r.quarter.clone(),
            affects_report_dates_through: r.report_date_max.map(date_label).unwrap_or_default(),
        })
        .collect();
    let labels: Vec<String> = flow.quarters.iter().map(|q| q.quarter.clone()).collect();
    let sector_rows: HashMap<(&str, &str), &FlowRow> = kind("SECTOR")
        .filter_map(|r| Some(((r.sector.as_deref()?, r.quarter.as_str()), r)))
        .collect();
    let mut drivers: HashMap<(&str, &str), Vec<Driver>> = HashMap::new();
    for r in kind("DRIVER") {
        let (Some(sector), Some(instrument)) = (r.sector.as_deref(), r.instrument_id.as_deref())
        else {
            continue;
        };
        drivers
            .entry((sector, r.quarter.as_str()))
            .or_default()
            .push(Driver {
                instrument_id: instrument.to_string(),
                ticker: r.ticker.clone(),
                ticker_blank_reason: blank_if(r.ticker.as_ref(), no_ticker_reason),
                flow_usd: r.flow_usd.unwrap_or(0.0),
                shares_change: r.shares_change.unwrap_or(0.0),
            });
    }
    let mut names: BTreeMap<&str, &str> = BTreeMap::new();
    for r in kind("SECTOR") {
        if let (Some(sector), Some(name)) = (r.sector.as_deref(), r.sector_name.as_deref())
            && sector != UNMAPPED
        {
            names.insert(sector, name);
        }
    }
    // Every placed sector's value per quarter (the share's denominator).
    let total = |quarter: &str| -> f64 {
        names
            .keys()
            .filter_map(|s| sector_rows.get(&(*s, quarter)))
            .map(|r| f64_of(&exact_of(Some(*r))))
            .sum()
    };
    let totals: Vec<f64> = labels.iter().map(|q| total(q.as_str())).collect();
    let previous = |i: usize| -> Option<usize> {
        let before = i.checked_sub(1)?;
        (parse_quarter(&labels[before])? + 1 == parse_quarter(&labels[i])?).then_some(before)
    };
    for (sector, name) in &names {
        let mut points = Vec::with_capacity(labels.len());
        let share_of = |i: usize| -> Option<f64> {
            let value = f64_of(&exact_of(
                sector_rows.get(&(*sector, labels[i].as_str())).copied(),
            ));
            (totals[i] > 0.0).then(|| value / totals[i])
        };
        for (i, quarter) in labels.iter().enumerate() {
            let row = sector_rows.get(&(*sector, quarter.as_str())).copied();
            let value = exact_of(row);
            let before = previous(i);
            let before_row =
                before.and_then(|b| sector_rows.get(&(*sector, labels[b].as_str())).copied());
            let before_value = exact_of(before_row);
            let held_before = before_value.as_f64().is_some_and(|v| v != 0.0);
            let share = share_of(i).map_or_else(
                || {
                    Measured::missing(
                        "NO_SECTOR_VALUE",
                        "no placed sector held value this quarter",
                    )
                },
                |value| Measured::Known { value },
            );
            let share_change = match before {
                None => no_previous(),
                Some(_) if !held_before => absent(),
                Some(b) => match (share_of(i), share_of(b)) {
                    (Some(now), Some(then)) => Measured::Known { value: now - then },
                    _ => absent(),
                },
            };
            let value_change = match before {
                None => no_previous(),
                Some(_) if !held_before => absent(),
                Some(_) => Measured::Known {
                    value: difference(value, before_value),
                },
            };
            let flow_usd = match (before, row.and_then(|r| r.flow_usd)) {
                (_, Some(value)) => Measured::Known { value },
                (None, None) => no_previous(),
                (Some(_), None) => Measured::missing(
                    "NO_PANEL",
                    "no fund reported both the quarter and the one before",
                ),
            };
            let flow_pct = match (&flow_usd, row.and_then(|r| r.panel_value_prev_usd)) {
                (Measured::Known { value }, Some(base)) if base > 0.0 => Measured::Known {
                    value: value / base,
                },
                (Measured::Known { .. }, _) => absent(),
                (Measured::Missing(missing), _) => Measured::Missing(missing.clone()),
            };
            let mut driven = drivers
                .get(&(*sector, quarter.as_str()))
                .cloned()
                .unwrap_or_default();
            trim(&mut driven);
            points.push(SectorPoint {
                quarter: quarter.clone(),
                value_usd: value,
                share,
                share_change,
                holders: row.and_then(|r| r.funds).unwrap_or(0),
                instruments: row.and_then(|r| r.instruments).unwrap_or(0),
                value_change,
                flow_usd,
                flow_pct,
                panel_funds: row.and_then(|r| r.panel_funds).unwrap_or(0),
                unpriced: row.and_then(|r| r.unpriced).unwrap_or(0),
                drivers: driven,
            });
        }
        flow.sectors.push(SectorSeries {
            sector: (*sector).to_string(),
            name: (*name).to_string(),
            points,
        });
    }
    let latest_value =
        |series: &SectorSeries| series.points.last().map_or(0.0, |p| f64_of(&p.value_usd));
    flow.sectors.sort_by(|a, b| {
        latest_value(b)
            .total_cmp(&latest_value(a))
            .then_with(|| a.sector.cmp(&b.sector))
    });
    flow.unmapped = labels
        .iter()
        .map(|quarter| {
            let row = sector_rows.get(&(UNMAPPED, quarter.as_str())).copied();
            UnmappedPoint {
                quarter: quarter.clone(),
                value_usd: exact_of(row),
                instruments: row.and_then(|r| r.instruments).unwrap_or(0),
            }
        })
        .collect();
    flow
}

fn no_previous<T>() -> Measured<T> {
    Measured::missing("NO_PREVIOUS_QUARTER", "the first quarter")
}

fn absent<T>() -> Measured<T> {
    Measured::missing(
        "SECTOR_ABSENT_PREVIOUS",
        "the sector held no value the quarter before",
    )
}

/// `a − b` exactly (rounded to cents past the exact range).
fn difference(a: Exact, b: Exact) -> Exact {
    let mut sum = DecimalSum::default();
    for (value, sign) in [(a, 1), (b, -1)] {
        match value.raw {
            Some(raw) => sum.add_exact((raw.saturating_mul(sign), value.scale), value.n),
            None if value.n > 0 => sum.add_out_of_range(value.n),
            None => {}
        }
    }
    Exact::of_sum(&sum)
}

/// The rows of the latest computation of the analysis lake `analysis` knowable at `as_of_ns`
/// (empty = none).
///
/// # Errors
///
/// A partition that cannot be read or did not verify.
pub fn load_rows(analysis: &Path, as_of_ns: i64) -> Result<Vec<FlowRow>> {
    let dir = layout::partition_dir(analysis, NPORT_SECTOR_FLOW_DATASET, "market=US")?;
    let mut computed: Vec<String> = layout::list_dir(&dir)?
        .into_iter()
        .filter(|(name, is_dir)| *is_dir && name.starts_with("computed="))
        .map(|(name, _)| name)
        .collect();
    computed.sort_unstable();
    for name in computed.iter().rev() {
        let Some((_, batches)) = read_committed(
            analysis,
            NPORT_SECTOR_FLOW_DATASET,
            &format!("market=US/{name}"),
        )?
        else {
            continue;
        };
        let mut rows = Vec::new();
        for batch in &batches {
            rows.extend(rows_of(batch)?);
        }
        if rows.first().is_some_and(|r| r.available_at_ns <= as_of_ns) {
            return Ok(rows);
        }
    }
    Ok(Vec::new())
}

/// [`sector_flow`] of [`load_rows`].
///
/// # Errors
///
/// As [`load_rows`].
pub fn load_sector_flow(analysis: &Path, as_of_ns: i64) -> Result<SectorFlow> {
    Ok(sector_flow(&load_rows(analysis, as_of_ns)?, as_of_ns))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filing(holder: &str, report: &str, filed: &str, accession: &str, at: i64) -> Filing {
        Filing {
            holder: holder.to_string(),
            report_date: report.to_string(),
            filing_date: Some(filed.to_string()),
            accession: accession.to_string(),
            available_at_ns: at,
            ..Filing::default()
        }
    }

    fn taxonomy() -> Taxonomy {
        let decl = |id: &str, name: &str, us: &str| SectorDecl {
            id: id.to_string(),
            name: name.to_string(),
            us_sector: Some(us.to_string()),
        };
        Taxonomy {
            schema: "atlas_taxonomy.v1".to_string(),
            version: "1.1.0".to_string(),
            sectors: vec![
                decl("TECH", "정보기술", "Technology"),
                decl("FIN", "금융", "Finance"),
            ],
        }
    }

    fn cell(shares: i64, value: i64) -> (DecimalSum, DecimalSum) {
        let (mut s, mut v) = (DecimalSum::default(), DecimalSum::default());
        s.add_exact((shares, 0), 1);
        v.add_exact((value, 0), 1);
        (s, v)
    }

    const Q1: i32 = 2026 * 4;
    const Q2: i32 = 2026 * 4 + 1;

    /// F1 and F2 report both quarters (the panel), F3 only the second; F1's second report is
    /// amended (the amendment is live); a filing not yet available is not read.
    fn case() -> (Plan, Flows) {
        let filings = vec![
            filing("F1", "2026-03-31", "2026-05-20", "a1", 10),
            filing("F1", "2026-06-30", "2026-08-20", "a2", 10),
            filing("F1", "2026-06-30", "2026-08-25", "a2x", 20),
            filing("F2", "2026-03-31", "2026-05-20", "b1", 10),
            filing("F2", "2026-06-30", "2026-08-20", "b2", 10),
            filing("F3", "2026-06-30", "2026-08-20", "c2", 10),
            filing("F4", "2026-06-30", "2026-08-21", "d2", 99),
        ];
        let plan = plan(&filings, 50, MAX_QUARTERS);
        let (f1, f2, f3) = (0, 1, 2);
        let mut flows = Flows::default();
        // X (TECH): F1 adds 50 at its own 12.00; F2 sells its 50 out, priced at X's quarter
        // implied price (1,800 + 130) / (150 + 10) = 12.0625; F3 is not in the panel.
        let x: Cells = [
            ((Q1, f1), cell(100, 1_000)),
            ((Q2, f1), cell(150, 1_800)),
            ((Q1, f2), cell(50, 500)),
            ((Q2, f3), cell(10, 130)),
        ]
        .into_iter()
        .collect();
        flows.add(&plan, "TECH", "US-X", Some("X"), &x);
        // Z (FIN): F2 sells its 10 out and nobody holds Z in Q2 — its own Q1 price, 10.00.
        let z: Cells = [((Q1, f2), cell(10, 100))].into_iter().collect();
        flows.add(&plan, "FIN", "US-Z", Some("Z"), &z);
        let y: Cells = [((Q2, f3), cell(5, 50))].into_iter().collect();
        flows.add(&plan, UNMAPPED, "US-Y", None, &y);
        (plan, flows)
    }

    #[test]
    fn the_plan_takes_each_funds_live_report_per_quarter() {
        let (plan, _) = case();
        assert_eq!(plan.quarters.len(), 2);
        assert_eq!(plan.quarters[&Q1], (2, "2026-03-31".to_string()));
        assert_eq!(
            plan.quarters[&Q2],
            (3, "2026-06-30".to_string()),
            "F4 not yet"
        );
        assert_eq!(
            plan.wanted.get("a2x"),
            Some(&(0, Q2)),
            "the amendment is live"
        );
        assert_eq!(plan.wanted.get("a2"), None);
        assert_eq!((plan.panel(Q1), plan.panel(Q2)), (0, 2));
        assert!(plan.in_panel(0, Q2) && !plan.in_panel(2, Q2));
        assert_eq!(plan.latest_filed.as_deref(), Some("2026-08-25"));
        assert!(!plan.in_progress(Q1), "2026-05-30 is before 2026-08-25");
        assert!(plan.in_progress(Q2), "2026-08-29 is after 2026-08-25");
        assert_eq!(quarter_label(Q2), "2026q2");
        assert_eq!(parse_quarter("2026q2"), Some(Q2));
        assert_eq!(quarter_of_report("2026-12-31"), Some(2026 * 4 + 3));
        assert_eq!(
            quarter_end(2026 * 4 + 3),
            NaiveDate::from_ymd_opt(2026, 12, 31)
        );
        assert_eq!(ticker_key(" brk/b "), "BRK.B");
    }

    #[test]
    fn the_response_states_value_share_and_flow_per_sector() {
        let (plan, flows) = case();
        assert_eq!(
            (flows.instruments, flows.unmapped, flows.unpriced),
            (3, 1, 0)
        );
        let stamp = Stamp {
            available_at_ns: 1_791_389_601_000_000_000,
            taxonomy_version: "1.1.0".to_string(),
            source_revision: "source=sec_nport/period=2026q3@1".to_string(),
            computed_at_ns: 7,
        };
        let gaps = vec![("2025q3".to_string(), "2025-09-30".to_string())];
        let rows = rows(&plan, &flows, &taxonomy(), &gaps, &stamp);
        // Through the lake's contract and back.
        let mut back = rows_of(&batch(&rows).expect("batch")).expect("rows");
        let mut sorted = rows.clone();
        sorted.sort_by_key(FlowRow::key);
        back.sort_by_key(FlowRow::key);
        assert_eq!(back, sorted);

        let view = sector_flow(&rows, 1_791_900_000_000_000_000);
        assert_eq!(view.missing, None);
        assert_eq!(view.coverage_gaps[0].data_set, "2025q3");
        let quarters: Vec<(&str, i64, i64, bool)> = view
            .quarters
            .iter()
            .map(|q| (q.quarter.as_str(), q.funds, q.panel_funds, q.in_progress))
            .collect();
        assert_eq!(quarters, [("2026q1", 2, 0, false), ("2026q2", 3, 2, true)]);
        assert!(
            view.lag.starts_with("가장 늦은 보고일 2026-06-30"),
            "{}",
            view.lag
        );
        let order: Vec<&str> = view.sectors.iter().map(|s| s.sector.as_str()).collect();
        assert_eq!(
            order,
            ["TECH", "FIN"],
            "the larger in the latest quarter first"
        );
        let tech = &view.sectors[0];
        assert_eq!(tech.name, "정보기술");
        assert_eq!(tech.points[0].value_usd.raw, Some(1_500));
        assert_eq!(tech.points[0].share, Measured::Known { value: 0.9375 });
        assert_eq!(tech.points[0].share_change, no_previous());
        assert_eq!(tech.points[0].flow_usd, no_previous());
        let now = &tech.points[1];
        assert_eq!(now.value_usd.raw, Some(1_930));
        assert_eq!(now.share, Measured::Known { value: 1.0 });
        assert_eq!(now.share_change, Measured::Known { value: 0.0625 });
        assert_eq!(
            now.value_change,
            Measured::Known {
                value: Exact {
                    raw: Some(430),
                    scale: 0,
                    n: 4
                }
            }
        );
        assert_eq!(
            now.flow_usd,
            Measured::Known {
                value: 600.0 - 603.125
            }
        );
        assert_eq!(
            now.flow_pct,
            Measured::Known {
                value: -3.125 / 1_500.0
            }
        );
        assert_eq!((now.holders, now.instruments, now.panel_funds), (2, 1, 2));
        assert_eq!(
            now.drivers,
            [Driver {
                instrument_id: "US-X".to_string(),
                ticker: Some("X".to_string()),
                ticker_blank_reason: None,
                flow_usd: -3.125,
                shares_change: 0.0,
            }]
        );
        let fin = &view.sectors[1];
        assert_eq!(fin.points[1].value_usd, Exact::default(), "nothing held");
        assert_eq!(fin.points[1].share, Measured::Known { value: 0.0 });
        assert_eq!(
            fin.points[1].share_change,
            Measured::Known { value: -0.0625 }
        );
        assert_eq!(fin.points[1].flow_usd, Measured::Known { value: -100.0 });
        assert_eq!(fin.points[1].flow_pct, Measured::Known { value: -1.0 });
        assert_eq!(view.unmapped[1].value_usd.raw, Some(50));
        assert_eq!(view.unmapped[1].instruments, 1);
        assert_eq!(
            view.computed.as_ref().map(|c| c.computed_on.as_str()),
            Some("2026-10-07")
        );
        let none = sector_flow(&[], 5);
        assert!(none.computed.is_none() && none.computed_blank_reason.is_some());
        assert!(none.taxonomy.is_none() && none.taxonomy_blank_reason.is_some());
        assert_eq!(view.computed_blank_reason, None);
        assert_eq!(
            none.missing.map(|m| m.missing),
            Some("NO_SECTOR_COMPUTATION")
        );
    }

    #[test]
    fn a_position_without_any_price_is_counted() {
        let filings = vec![
            filing("F1", "2026-03-31", "2026-05-20", "a1", 1),
            filing("F1", "2026-06-30", "2026-08-20", "a2", 1),
        ];
        let plan = plan(&filings, 5, MAX_QUARTERS);
        let mut shares_only = DecimalSum::default();
        shares_only.add_exact((10, 0), 1);
        let w: Cells = [((Q1, 0), (shares_only, DecimalSum::default()))]
            .into_iter()
            .collect();
        let mut flows = Flows::default();
        flows.add(&plan, "TECH", "US-W", None, &w);
        assert_eq!(flows.unpriced, 1);
        let rows = rows(&plan, &flows, &taxonomy(), &[], &Stamp::default());
        let sector = rows
            .iter()
            .find(|r| r.row_kind == "SECTOR" && r.quarter == "2026q2")
            .expect("the exit's quarter");
        assert_eq!(sector.unpriced, Some(1));
        assert_eq!(
            sector.flow_usd,
            Some(0.0),
            "the panel exists; nothing priced"
        );
    }
}
