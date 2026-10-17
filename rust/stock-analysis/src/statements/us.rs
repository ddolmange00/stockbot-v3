//! The US statements (`statements.v1`, scope `US_GAAP`) from the SEC XBRL facts the lake keeps
//! (`sec_facts.v1`, [`crate::sec_facts`]) — no network.
//!
//! * Lines: [`US_GAAP`] names each line's tags in order; a period takes the first tag that states
//!   it (the SEC normalizer's `_merged_facts`), every filing of that tag for the period a
//!   revision. `FinanceCosts`, `BorrowingNet` and the treasury count are not mapped (the reader
//!   says the line is not filed). `NetIncomeLoss` is the parent's (US GAAP); `ProfitLoss` the
//!   whole, else `NetIncomeLoss`. An outflow (capital expenditure, dividends, buybacks) is its
//!   magnitude; the rest as filed.
//! * A period's labels come from its end and the filer's fiscal year-end month, never from the
//!   filing's `fy` / `fp` (a comparative column carries the later report's): the month is the
//!   most common end month of the annual net income, revenue and operating cash flow periods (a
//!   tie to the first counted), the fiscal year the year that month ends in, the quarter the
//!   nearest three-month boundary before it — the SEC normalizer's `_fye_month`,
//!   `_fiscal_year` and `_fiscal_quarter`, so the labels are `fundamental_periods`' (a 52/53-week
//!   year ending in the first days of the month after its year-end month is labelled the next
//!   year there too; a known limit of both).
//! * Durations (days from start to end): 80–100 a filed three months, 165–200 the first half and
//!   255–295 the first nine months year to date (only where the end is that quarter's), 350–385 a
//!   fiscal year (of two in one fiscal year, the one ending in the year-end month, else the
//!   later); an instant a balance (quarter `None` at the year's end). Anything else is counted
//!   and left out.
//! * Revisions: `available_date` = the filing's receipt, `source_period_end` = the filing's latest
//!   period end (its report period), `restated` = not the filing that first stated that period,
//!   `source_term` (one basis for a derivation) = the filing's fiscal year. Three months of a
//!   quarter filed only year to date, and every fourth quarter, are derived ([`super::series`]).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use chrono::{Datelike, NaiveDate};

use super::series::{Filed, SeriesReport, finish};
use super::{BUCKETS, Basis, Line, LineKind, Scope, StatementRow};
use crate::compute::{CommitReport, read_references, reference_months};
use crate::error::Result;
use crate::sec_facts::{self, FactRow};
use crate::time::{date32, market_tz, session_date};

/// The reference source that names a US instrument's filer (`issuer_code` = its SEC CIK —
/// `stockbot.analysis.universe_inputs.SRC_SEC_CIK`, from SEC's `company_tickers.json`).
pub const CIK_SOURCE: &str = "sec_company_tickers";

/// The producer's rule version.
pub const RULE_VERSION: &str = "statements-us.2026-10-14.1";

/// Each line's `us-gaap` tags, in order (module doc).
pub const US_GAAP: &[(Line, &[&str])] = &[
    (
        Line::Revenue,
        &[
            "RevenueFromContractWithCustomerExcludingAssessedTax",
            "RevenueFromContractWithCustomerIncludingAssessedTax",
            "Revenues",
            "SalesRevenueNet",
        ],
    ),
    (
        Line::CostOfSales,
        &[
            "CostOfRevenue",
            "CostOfGoodsAndServicesSold",
            "CostOfGoodsSold",
        ],
    ),
    (Line::Sga, &["SellingGeneralAndAdministrativeExpense"]),
    (Line::OperatingProfit, &["OperatingIncomeLoss"]),
    (
        Line::InterestExpense,
        &[
            "InterestExpense",
            "InterestExpenseNonoperating",
            "InterestExpenseDebt",
        ],
    ),
    (
        Line::PretaxIncome,
        &[
            "IncomeLossFromContinuingOperationsBeforeIncomeTaxesExtraordinaryItemsNoncontrollingInterest",
            "IncomeLossFromContinuingOperationsBeforeIncomeTaxesMinorityInterestAndIncomeLossFromEquityMethodInvestments",
        ],
    ),
    (Line::IncomeTax, &["IncomeTaxExpenseBenefit"]),
    (Line::NetIncome, &["ProfitLoss", "NetIncomeLoss"]),
    (Line::NetIncomeControlling, &["NetIncomeLoss"]),
    (
        Line::EpsBasic,
        &["EarningsPerShareBasic", "EarningsPerShareBasicAndDiluted"],
    ),
    (
        Line::EpsDiluted,
        &["EarningsPerShareDiluted", "EarningsPerShareBasicAndDiluted"],
    ),
    (Line::Depreciation, &["Depreciation"]),
    (Line::Amortisation, &["AmortizationOfIntangibleAssets"]),
    (
        Line::DepreciationAmortisation,
        &[
            "DepreciationDepletionAndAmortization",
            "DepreciationAndAmortization",
            "DepreciationAmortizationAndAccretionNet",
        ],
    ),
    (
        Line::OperatingCashFlow,
        &[
            "NetCashProvidedByUsedInOperatingActivities",
            "NetCashProvidedByUsedInOperatingActivitiesContinuingOperations",
        ],
    ),
    (
        Line::InvestingCashFlow,
        &[
            "NetCashProvidedByUsedInInvestingActivities",
            "NetCashProvidedByUsedInInvestingActivitiesContinuingOperations",
        ],
    ),
    (
        Line::FinancingCashFlow,
        &[
            "NetCashProvidedByUsedInFinancingActivities",
            "NetCashProvidedByUsedInFinancingActivitiesContinuingOperations",
        ],
    ),
    (
        Line::CapexPpe,
        &[
            "PaymentsToAcquirePropertyPlantAndEquipment",
            "PaymentsToAcquireProductiveAssets",
        ],
    ),
    (
        Line::CapexIntangible,
        &["PaymentsToAcquireIntangibleAssets"],
    ),
    (
        Line::DividendsPaid,
        &["PaymentsOfDividends", "PaymentsOfDividendsCommonStock"],
    ),
    (Line::Buybacks, &["PaymentsForRepurchaseOfCommonStock"]),
    (Line::Receivables, &["AccountsReceivableNetCurrent"]),
    (Line::Inventory, &["InventoryNet"]),
    (Line::CurrentAssets, &["AssetsCurrent"]),
    (Line::Ppe, &["PropertyPlantAndEquipmentNet"]),
    (Line::Intangibles, &["IntangibleAssetsNetExcludingGoodwill"]),
    (Line::Goodwill, &["Goodwill"]),
    (Line::Payables, &["AccountsPayableCurrent"]),
    (Line::EquityControlling, &["StockholdersEquity"]),
];

/// The lines whose values are outflows, kept as magnitudes.
const OUTFLOWS: [Line; 4] = [
    Line::CapexPpe,
    Line::CapexIntangible,
    Line::DividendsPaid,
    Line::Buybacks,
];

/// Three months (days from start to end).
const QUARTER_DAYS: std::ops::RangeInclusive<i32> = 80..=100;
/// The first half, year to date.
const HALF_DAYS: std::ops::RangeInclusive<i32> = 165..=200;
/// The first nine months, year to date.
const NINE_DAYS: std::ops::RangeInclusive<i32> = 255..=295;
/// A fiscal year (52/53 weeks too).
const ANNUAL_DAYS: std::ops::RangeInclusive<i32> = 350..=385;

/// The lines whose annual periods fix the fiscal year-end month (the normalizer's `_fye_month`
/// inputs, in its order).
const YEAR_END_LINES: [Line; 3] = [
    Line::NetIncomeControlling,
    Line::Revenue,
    Line::OperatingCashFlow,
];

fn day(date32: i32) -> Option<NaiveDate> {
    NaiveDate::from_num_days_from_ce_opt(date32.checked_add(719_163)?)
}

fn tags_of(line: Line) -> &'static [&'static str] {
    US_GAAP
        .iter()
        .find(|(mapped, _)| *mapped == line)
        .map(|(_, tags)| *tags)
        .unwrap_or(&[])
}

fn unit_of(line: Line) -> &'static str {
    if line.kind() == LineKind::PerShare {
        "USD/shares"
    } else {
        "USD"
    }
}

/// The fiscal year of a period ending `end` under year-end month `fye` (the normalizer's
/// `_fiscal_year`).
pub fn fiscal_year(end: NaiveDate, fye: u32) -> i32 {
    if end.month() <= fye {
        end.year()
    } else {
        end.year() + 1
    }
}

/// The fiscal quarter (1–4) of a period ending `end` (the normalizer's `_fiscal_quarter`: the
/// months to the year-end rounded to the nearest three).
pub fn fiscal_quarter(end: NaiveDate, fye: u32) -> i32 {
    let diff = (i64::from(fye) - i64::from(end.month())).rem_euclid(12);
    let nearest = [0_i64, 3, 6, 9, 12]
        .into_iter()
        .min_by_key(|boundary| (boundary - diff).abs())
        .unwrap_or(0);
    4 - i32::try_from((nearest % 12) / 3).unwrap_or(0)
}

/// Per period (start, end): the index of the tag that states it and its facts ([`merged`]).
type Merged<'a> = BTreeMap<(Option<i32>, i32), (usize, Vec<&'a FactRow>)>;

/// Of each period (start, end), the facts of the first of `tags` that states it.
fn merged<'a>(facts: &[&'a FactRow], tags: &[&str], unit: &str) -> Merged<'a> {
    let mut out: Merged<'a> = BTreeMap::new();
    for fact in facts {
        if fact.unit != unit {
            continue;
        }
        let Some(rank) = tags.iter().position(|tag| *tag == fact.tag) else {
            continue;
        };
        let slot = out
            .entry((fact.start, fact.end))
            .or_insert((rank, Vec::new()));
        if rank < slot.0 {
            *slot = (rank, vec![*fact]);
        } else if rank == slot.0 {
            slot.1.push(*fact);
        }
    }
    out
}

/// The filer's fiscal year-end month (module doc); `None` without an annual period.
pub fn year_end_month(facts: &[&FactRow]) -> Option<u32> {
    // Insertion order counts: a tie goes to the month counted first (`Counter.most_common`).
    let mut counts: Vec<(u32, usize)> = Vec::new();
    for line in YEAR_END_LINES {
        for (start, end) in merged(facts, tags_of(line), "USD").keys() {
            let Some(start) = start else { continue };
            if !ANNUAL_DAYS.contains(&(end - start)) {
                continue;
            }
            let Some(month) = day(*end).map(|d| d.month()) else {
                continue;
            };
            match counts.iter_mut().find(|(m, _)| *m == month) {
                Some((_, n)) => *n += 1,
                None => counts.push((month, 1)),
            }
        }
    }
    let best = counts.iter().map(|(_, n)| *n).max()?;
    counts
        .into_iter()
        .find(|(_, n)| *n == best)
        .map(|(month, _)| month)
}

/// Each US instrument's SEC CIK as of `now_ns`: of the [`CIK_SOURCE`] reference rows known by
/// then, each instrument's latest (two share classes of one filer are two instruments of one CIK).
///
/// # Errors
///
/// The references cannot be read.
pub fn ciks(lake: &Path, now_ns: i64) -> Result<BTreeMap<String, i64>> {
    let tz = market_tz("US")?;
    let Some(day) = session_date(tz, now_ns).map(date32) else {
        return Ok(BTreeMap::new());
    };
    let mut latest: BTreeMap<String, (i32, u32, i64)> = BTreeMap::new();
    for row in read_references(lake, "US", &reference_months(day, day))? {
        if row.source_id != CIK_SOURCE || row.as_of_date > day {
            continue;
        }
        let Some(cik) = row
            .text("issuer_code")
            .and_then(|code| code.trim().parse::<i64>().ok())
            .filter(|cik| *cik > 0)
        else {
            continue;
        };
        if latest
            .get(&row.instrument_id)
            .is_none_or(|held| (row.as_of_date, row.revision) > (held.0, held.1))
        {
            latest.insert(
                row.instrument_id.clone(),
                (row.as_of_date, row.revision, cik),
            );
        }
    }
    Ok(latest
        .into_iter()
        .map(|(instrument, (_, _, cik))| (instrument, cik))
        .collect())
}

/// What [`produce`] did.
#[derive(Clone, Debug, Default)]
pub struct UsRun {
    /// `sec_facts` buckets read.
    pub buckets: usize,
    /// Instruments written.
    pub instruments: usize,
    /// Instruments without a `us-gaap` annual period (no fiscal year-end month; not written).
    pub without_year_end: usize,
    /// Facts left out, by why (`instant_flow`, `duration_flow_balance`,
    /// `ytd_end_contradicts_fiscal_calendar`, `duration_outside_bands`, `annual_not_fiscal_year`,
    /// `bad_date`).
    pub skipped: BTreeMap<&'static str, usize>,
    /// Rows made.
    pub rows: usize,
    /// Rows by line.
    pub rows_by_line: BTreeMap<&'static str, usize>,
    /// The derivations.
    pub series: SeriesReport,
    /// The bucket commits (empty on a dry run).
    pub commits: Vec<CommitReport>,
}

/// The filed values of one instrument's facts (module doc); `None` without a fiscal year-end.
pub fn filed_values(facts: &[FactRow], run: &mut UsRun) -> Option<Vec<Filed>> {
    let gaap: Vec<&FactRow> = facts.iter().filter(|f| f.taxonomy == "us-gaap").collect();
    let fye = year_end_month(&gaap)?;
    // The report period of each filing: its latest fact end.
    let mut report_end: HashMap<&str, i32> = HashMap::new();
    for fact in &gaap {
        let end = report_end.entry(fact.accn.as_str()).or_insert(fact.end);
        *end = (*end).max(fact.end);
    }
    let mut out = Vec::new();
    for (line, tags) in US_GAAP {
        let balance = line.kind() == LineKind::Balance;
        let periods = merged(&gaap, tags, unit_of(*line));
        // Of two annual periods of one fiscal year, the one ending in the year-end month, else
        // the later.
        let mut annual: HashMap<i32, (Option<i32>, i32)> = HashMap::new();
        for (start, end) in periods.keys() {
            let (Some(s), Some(e)) = (start, day(*end)) else {
                continue;
            };
            if !ANNUAL_DAYS.contains(&(end - s)) {
                continue;
            }
            let year = fiscal_year(e, fye);
            let better = annual.get(&year).is_none_or(|(_, kept)| {
                let kept_month = day(*kept).is_some_and(|k| k.month() == fye);
                let this_month = e.month() == fye;
                (this_month && !kept_month) || (this_month == kept_month && *end > *kept)
            });
            if better {
                annual.insert(year, (*start, *end));
            }
        }
        for ((start, end), (_, filings)) in &periods {
            let Some(end_day) = day(*end) else {
                *run.skipped.entry("bad_date").or_default() += 1;
                continue;
            };
            let quarter_of_end = fiscal_quarter(end_day, fye);
            let (basis, quarter) = match start {
                None if balance => (
                    Basis::Balance,
                    (quarter_of_end != 4).then_some(quarter_of_end),
                ),
                None => {
                    *run.skipped.entry("instant_flow").or_default() += filings.len();
                    continue;
                }
                Some(_) if balance => {
                    *run.skipped.entry("duration_flow_balance").or_default() += filings.len();
                    continue;
                }
                Some(s) => {
                    let days = end - s;
                    if QUARTER_DAYS.contains(&days) {
                        (Basis::Filed3m, Some(quarter_of_end))
                    } else if HALF_DAYS.contains(&days) || NINE_DAYS.contains(&days) {
                        let wanted = if HALF_DAYS.contains(&days) { 2 } else { 3 };
                        if quarter_of_end != wanted {
                            *run.skipped
                                .entry("ytd_end_contradicts_fiscal_calendar")
                                .or_default() += filings.len();
                            continue;
                        }
                        (Basis::FiledYtd, Some(wanted))
                    } else if ANNUAL_DAYS.contains(&days) {
                        if annual.get(&fiscal_year(end_day, fye)) != Some(&(*start, *end)) {
                            *run.skipped.entry("annual_not_fiscal_year").or_default() +=
                                filings.len();
                            continue;
                        }
                        (Basis::FiledAnnual, None)
                    } else {
                        *run.skipped.entry("duration_outside_bands").or_default() += filings.len();
                        continue;
                    }
                }
            };
            // The filing that first stated the period (its own report).
            let first = filings
                .iter()
                .min_by(|a, b| (a.filed, &a.accn).cmp(&(b.filed, &b.accn)))
                .map(|f| f.accn.as_str());
            for fact in filings {
                let source_end = report_end
                    .get(fact.accn.as_str())
                    .copied()
                    .unwrap_or(fact.end);
                let source_term = fact
                    .fy
                    .map(i64::from)
                    .or_else(|| day(source_end).map(|d| i64::from(fiscal_year(d, fye))));
                out.push(Filed {
                    fiscal_year: fiscal_year(end_day, fye),
                    quarter,
                    start: *start,
                    end: *end,
                    basis,
                    scope: Scope::UsGaap,
                    line: *line,
                    value: if OUTFLOWS.contains(line) {
                        fact.value.abs()
                    } else {
                        fact.value
                    },
                    account: format!("us-gaap:{}", fact.tag),
                    receipt: fact.accn.clone(),
                    available: fact.filed,
                    restated: Some(fact.accn.as_str()) != first,
                    term: None,
                    source_end,
                    source_term,
                    derivation: None,
                });
            }
        }
    }
    Some(out)
}

/// The rows of one instrument's facts (`None` without a fiscal year-end month).
pub fn instrument_rows(
    instrument: &str,
    facts: &[FactRow],
    computed_at_ns: i64,
    run: &mut UsRun,
) -> Option<Vec<StatementRow>> {
    let cik = facts.first()?.cik;
    let filed = filed_values(facts, run)?;
    let mut series = SeriesReport::default();
    let rows: Vec<StatementRow> = finish(filed, &mut series)
        .into_iter()
        .map(|value| StatementRow {
            instrument_id: instrument.to_owned(),
            market: "US".to_owned(),
            issuer_code: cik.to_string(),
            fiscal_year: value.fiscal_year,
            fiscal_quarter: value.quarter,
            period_start: value.start,
            period_end: value.end,
            basis: value.basis,
            scope: value.scope,
            line: value.line,
            value: value.value,
            currency: "USD".to_owned(),
            source_account: value.account,
            source_revision: value.receipt,
            source_period_end: value.source_end,
            derivation: value.derivation,
            restated: value.restated,
            available_date: value.available,
            rule_version: RULE_VERSION.to_owned(),
            computed_at_ns,
        })
        .collect();
    run.series.add(&series);
    for row in &rows {
        *run.rows_by_line.entry(row.line.code()).or_default() += 1;
    }
    run.rows += rows.len();
    Some(rows)
}

/// The US run: every `sec_facts` bucket read once, its instruments' rows committed to the same
/// `statements` bucket when `commit` (each partition replaced whole; unchanged content writes
/// nothing).
///
/// # Errors
///
/// A bucket that cannot be read, or a commit the lake refused.
pub fn produce(lake: &Path, now_ns: i64, commit: bool) -> Result<UsRun> {
    let mut run = UsRun::default();
    for bucket in 0..BUCKETS {
        let Some(facts) = sec_facts::read(lake, bucket)? else {
            continue;
        };
        run.buckets += 1;
        let mut by_instrument: BTreeMap<String, Vec<FactRow>> = BTreeMap::new();
        for fact in facts {
            by_instrument
                .entry(fact.instrument_id.clone())
                .or_default()
                .push(fact);
        }
        let mut rows = Vec::new();
        for (instrument, facts) in &by_instrument {
            match instrument_rows(instrument, facts, now_ns, &mut run) {
                Some(made) => {
                    run.instruments += 1;
                    rows.extend(made);
                }
                None => run.without_year_end += 1,
            }
        }
        if commit && !rows.is_empty() {
            run.commits
                .push(super::commit(lake, "US", bucket, rows, RULE_VERSION)?);
        }
    }
    Ok(run)
}

#[cfg(test)]
mod tests;
