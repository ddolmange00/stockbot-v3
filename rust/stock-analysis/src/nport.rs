//! SEC N-PORT as a reader sees it (lead 6e 2026-10-15): the exact decimal rules the producer and
//! the readers share, the per-report resolution of `relations.v1` `source=sec_nport` edges, and
//! the holdings aggregate of a stock as of an instant from `nport_contributions.v1`.
//!
//! * Numbers ([`exact_decimal`], [`DecimalSum`]): Python's `Decimal(text).normalize()` — a
//!   printed number as `(raw, scale)`, 28 significant digits half-even, the trailing zeros
//!   dropped, a scale of at most 18 and a raw inside `i64` — and exact sums of such numbers (the
//!   Python producer's `_exact_sum`). Equal to Python whenever a running sum stays within 28
//!   significant digits, which every N-PORT balance and dollar value does.
//! * Reports ([`latest_filings`]): a fund (series, else filer — the data set's winner key) states
//!   its holdings for a report date in a filing; a later filing for the same report date (an
//!   NPORT-P/A, or a re-filing) restates the whole report. As of an instant the live report is the
//!   filing with the greatest `(filing date, accession)` among those available by then. An edge or
//!   a part of any other filing of that report is not live, whatever partition it sits in.
//! * The holdings aggregate ([`holdings_as_of`], [`aggregate`]): for a stock and a report date,
//!   over every fund's live filing, the funds holding it, their summed shares (`UNIT` = `NS`) and
//!   summed dollar value, each with how many holding rows were numbers — exact for any instant,
//!   never a judgment of whether a report date is "complete". The aggregate states how many
//!   filings went into it and the latest availability among them; a sum no part of which was a
//!   number, or that leaves the exact range, is `None` with its count.
//! * Coverage ([`Holdings::missing`]): a data set whose edges are in the lake but whose parts are
//!   not yet (the history before the parts existed, until `stock-filings sec-nport --received`
//!   backfills it) can hold filings for any report date up to its quarter's end; the report dates
//!   it could touch are named with that cause instead of a sum that may lack them.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use stock_domain::canonical::{
    NPORT_CONTRIBUTIONS_DATASET, NportContributionRow, RelationRow, visit_nport_contribution_rows,
};
use stock_domain::lake::RelationsPeriod;
use stock_lake::layout;
use stock_lake::reader::{StringEq, Verify, read_partition_where};
use stock_lake::retire::is_retired;

use crate::error::{Result, invalid};
use crate::py_compat::py_strip;

/// The N-PORT source (`relations.v1` and `nport_contributions.v1` `source=`).
pub const SOURCE_ID: &str = "sec_nport";
/// The most decimal places a scaled value carries (`stock_domain::numeric`).
pub const MAX_SCALE: i64 = 18;
/// Python's decimal context precision.
const PRECISION: usize = 28;

// ── exact decimals ──────────────────────────────────────────────────────────────────────────

/// Python `Decimal(text)` grammar → (negative, coefficient digits, exponent); `None` for anything
/// else, infinities and NaNs included (not finite). Underscores are dropped first, as the
/// pure-Python decimal does.
pub fn parse_decimal(text: &str) -> Option<(bool, Vec<u8>, i64)> {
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
        if c.is_ascii_digit() {
            digits.push(c as u8 - b'0');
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

/// `exact_decimal`: the printed number as `(raw, scale)` — Python `Decimal(text).normalize()`
/// (28 significant digits, half-even), the trailing zeros dropped, a scale of at most
/// [`MAX_SCALE`] and a raw inside `i64`; else `None` (blank, not a number, not finite, too fine,
/// too large). The text is stripped first (Python `str(value).strip()`).
pub fn exact_decimal(text: &str) -> Option<(i64, u8)> {
    let (negative, digits, exponent) = parse_decimal(py_strip(text))?;
    normalize(negative, digits, exponent)
}

fn normalize(negative: bool, mut digits: Vec<u8>, mut exponent: i64) -> Option<(i64, u8)> {
    let Some(first) = digits.iter().position(|d| *d != 0) else {
        return Some((0, 0));
    };
    digits.drain(..first);
    if digits.len() > PRECISION {
        let dropped = digits.split_off(PRECISION);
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
            if digits.len() > PRECISION {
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
    if scale > MAX_SCALE {
        return None;
    }
    let mut raw: i128 = 0;
    for digit in &digits {
        raw = raw.checked_mul(10)?.checked_add(i128::from(*digit))?;
    }
    for _ in 0..exponent.max(0) {
        raw = raw.checked_mul(10)?;
        if raw > i128::from(i64::MAX) + 1 {
            return None;
        }
    }
    let raw = i64::try_from(if negative { -raw } else { raw }).ok()?;
    Some((raw, scale as u8))
}

/// An exact running sum of decimal numbers (the Python producer's `Decimal` additions).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DecimalSum {
    coefficient: i128,
    exponent: i64,
    /// Numbers added.
    pub count: i64,
    out_of_range: bool,
}

impl DecimalSum {
    /// Adds one printed part (Python `_exact_sum`'s step: stripped, blank skipped, a non-number
    /// or a non-finite one skipped); `true` when it was a number.
    pub fn add_text(&mut self, text: &str) -> bool {
        let text = py_strip(text);
        if text.is_empty() {
            return false;
        }
        let Some((negative, digits, exponent)) = parse_decimal(text) else {
            return false;
        };
        let mut coefficient: i128 = 0;
        let mut fits = true;
        for digit in digits.iter().skip_while(|d| **d == 0) {
            match coefficient
                .checked_mul(10)
                .and_then(|c| c.checked_add(i128::from(*digit)))
            {
                Some(next) => coefficient = next,
                None => {
                    fits = false;
                    break;
                }
            }
        }
        self.count += 1;
        if !fits {
            self.out_of_range = true;
            return true;
        }
        self.add_scaled(if negative { -coefficient } else { coefficient }, exponent);
        true
    }

    /// Adds an exact `(raw, scale)` (a part another sum made).
    pub fn add_exact(&mut self, (raw, scale): (i64, u8), count: i64) {
        self.count += count;
        self.add_scaled(i128::from(raw), -i64::from(scale));
    }

    /// Adds another running sum: its parts and its count (`sec_13f`: an amendment's positions
    /// added to the manager's report).
    pub fn add_sum(&mut self, other: &DecimalSum) {
        self.count += other.count;
        if other.out_of_range {
            self.out_of_range = true;
            return;
        }
        self.add_scaled(other.coefficient, other.exponent);
    }

    /// A sum one of whose parts was out of the exact range: its count still counts.
    pub fn add_out_of_range(&mut self, count: i64) {
        self.count += count;
        self.out_of_range = true;
    }

    fn add_scaled(&mut self, coefficient: i128, exponent: i64) {
        if self.out_of_range || coefficient == 0 {
            return;
        }
        if self.coefficient == 0 {
            self.coefficient = coefficient;
            self.exponent = exponent;
            return;
        }
        let (mut a, mut b) = ((self.coefficient, self.exponent), (coefficient, exponent));
        if a.1 < b.1 {
            std::mem::swap(&mut a, &mut b);
        }
        // a has the larger exponent: bring it down to b's.
        let shift = a.1 - b.1;
        let scaled = u32::try_from(shift)
            .ok()
            .and_then(|s| 10_i128.checked_pow(s))
            .and_then(|p| a.0.checked_mul(p));
        match scaled.and_then(|a0| a0.checked_add(b.0)) {
            Some(sum) => {
                self.coefficient = sum;
                self.exponent = b.1;
            }
            None => self.out_of_range = true,
        }
    }

    /// The sum as `(raw, scale)` ([`exact_decimal`]'s rules); `None` when no number was added or
    /// the sum leaves the exact range.
    pub fn exact(&self) -> Option<(i64, u8)> {
        if self.count == 0 || self.out_of_range {
            return None;
        }
        let negative = self.coefficient < 0;
        let digits: Vec<u8> = self
            .coefficient
            .unsigned_abs()
            .to_string()
            .bytes()
            .map(|b| b - b'0')
            .collect();
        normalize(negative, digits, self.exponent)
    }
}

impl DecimalSum {
    /// The sum rounded half-even to `scale` places (trailing zeros dropped) — for a sum whose
    /// exact form leaves the `i64` / 18-place range (thousands of parts printed to many places);
    /// `None` when no number was added, a part was out of range, or the rounded sum leaves `i64`.
    pub fn rounded(&self, scale: u8) -> Option<(i64, u8)> {
        if self.count == 0 || self.out_of_range {
            return None;
        }
        let target = -i64::from(scale);
        let value = if self.exponent >= target {
            let shift = u32::try_from(self.exponent - target).ok()?;
            self.coefficient.checked_mul(10_i128.checked_pow(shift)?)?
        } else {
            let shift = u32::try_from(target - self.exponent).ok()?;
            let Some(unit) = 10_i128.checked_pow(shift) else {
                // |coefficient| < 2^127 < 10^39 / 2: rounds to zero.
                return Some((0, 0));
            };
            let (quotient, remainder) = (self.coefficient / unit, self.coefficient % unit);
            let twice = remainder.abs() * 2;
            if twice > unit || (twice == unit && quotient % 2 != 0) {
                quotient + self.coefficient.signum()
            } else {
                quotient
            }
        };
        let (mut raw, mut places) = (i64::try_from(value).ok()?, scale);
        while places > 0 && raw % 10 == 0 {
            raw /= 10;
            places -= 1;
        }
        Some((raw, places))
    }
}

/// Python `_exact_sum`: `|`-joined printed numbers → (their exact sum, how many were numbers).
pub fn exact_sum(joined: Option<&str>) -> (Option<(i64, u8)>, i64) {
    let mut sum = DecimalSum::default();
    for part in joined.unwrap_or_default().split('|') {
        sum.add_text(part);
    }
    (sum.exact(), sum.count)
}

// ── reports ─────────────────────────────────────────────────────────────────────────────────

/// One filing as the report rule reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filing {
    /// The fund it speaks for (series id, else `cik:<cik>`; an edge's `src_node`).
    pub holder: String,
    /// The report date (`YYYY-MM-DD`).
    pub report_date: String,
    /// The filing date (`YYYY-MM-DD`), when it reads.
    pub filing_date: Option<String>,
    /// The accession.
    pub accession: String,
    /// When it became knowable.
    pub available_at_ns: i64,
    /// The fund's name (series, else registrant), when the filing states it.
    pub holder_name: Option<String>,
    /// The fund's own instrument id, when its class ticker resolved.
    pub fund_instrument_id: Option<String>,
    /// The fund's net assets, exact.
    pub net_assets: Option<(i64, u8)>,
}

/// Each `(holder, report date)`'s live filing as of `as_of_ns` (module doc): the greatest
/// `(filing date, accession)` among the filings available by then.
pub fn latest_filings<'a>(
    filings: impl IntoIterator<Item = &'a Filing>,
    as_of_ns: i64,
) -> HashMap<(String, String), String> {
    let mut best: HashMap<(String, String), (Option<String>, String)> = HashMap::new();
    for filing in filings {
        if filing.available_at_ns > as_of_ns {
            continue;
        }
        let key = (filing.holder.clone(), filing.report_date.clone());
        let candidate = (filing.filing_date.clone(), filing.accession.clone());
        match best.get(&key) {
            Some(held) if *held >= candidate => {}
            _ => {
                best.insert(key, candidate);
            }
        }
    }
    best.into_iter()
        .map(|(key, (_, accession))| (key, accession))
        .collect()
}

/// The filing a `relations.v1` `sec_nport` edge belongs to: its holder (`src_node`), report date
/// (`period`), accession (`source_edge_id` before `:`), filing date (attrs) and availability.
pub fn edge_filing(row: &RelationRow<'_>) -> Option<Filing> {
    let accession = row.source_edge_id.split(':').next()?.to_string();
    let key = "\"filing_date\":\"";
    let filing_date = row.attrs_json.find(key).and_then(|start| {
        let rest = &row.attrs_json[start + key.len()..];
        rest.find('"').map(|end| rest[..end].to_string())
    });
    Some(Filing {
        holder: row.src_node.to_string(),
        report_date: row.period.to_string(),
        filing_date,
        accession,
        available_at_ns: row.available_at_ns?,
        holder_name: None,
        fund_instrument_id: row.src_instrument_id.map(str::to_string),
        net_assets: None,
    })
}

/// Whether a `sec_nport` edge is live as of the instant `live` was resolved for
/// ([`latest_filings`] over [`edge_filing`] of the edges read).
pub fn edge_is_live(row: &RelationRow<'_>, live: &HashMap<(String, String), String>) -> bool {
    edge_filing(row).is_some_and(|filing| {
        live.get(&(filing.holder, filing.report_date)) == Some(&filing.accession)
    })
}

// ── the holdings aggregate ──────────────────────────────────────────────────────────────────

/// One fund's part of a stock's holdings for a report date (an `ISSUER` row).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Part {
    /// The fund (series id, else `cik:<cik>`).
    pub holder: String,
    /// The series id, when there is one.
    pub series_id: Option<String>,
    /// The filing.
    pub accession: String,
    /// Its filing date (`YYYY-MM-DD`).
    pub filing_date: Option<String>,
    /// The report date (`YYYY-MM-DD`).
    pub report_date: String,
    /// The ticker the filing held it under.
    pub ticker: String,
    /// The stock.
    pub instrument_id: Option<String>,
    /// Holding rows.
    pub holdings_n: i64,
    /// Shares (`UNIT` = `NS`), exact, and how many rows were numbers.
    pub shares: (Option<(i64, u8)>, i64),
    /// Dollar value, exact, and how many rows were numbers.
    pub value: (Option<(i64, u8)>, i64),
    /// When it became knowable.
    pub available_at_ns: i64,
}

/// A stock's holdings for one report date as of an instant ([`aggregate`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Aggregate {
    /// The report date (`YYYY-MM-DD`).
    pub report_date: String,
    /// Funds holding it (distinct holders among the live filings).
    pub holders: i64,
    /// Summed shares and how many holding rows were numbers.
    pub shares: (Option<(i64, u8)>, i64),
    /// Summed dollar value and how many holding rows were numbers.
    pub value: (Option<(i64, u8)>, i64),
    /// The live filings that hold it, each with its part.
    pub parts: Vec<Part>,
    /// The latest availability among them.
    pub available_at_ns: i64,
}

/// The holdings of each `(instrument, report date)` from `parts` whose filing is live in
/// `live` ([`latest_filings`]).
pub fn aggregate<'a>(
    parts: impl IntoIterator<Item = &'a Part>,
    live: &HashMap<(String, String), String>,
) -> BTreeMap<(String, String), Aggregate> {
    let mut sums: BTreeMap<(String, String), (DecimalSum, DecimalSum, Aggregate)> = BTreeMap::new();
    for part in parts {
        let Some(instrument) = &part.instrument_id else {
            continue;
        };
        if live.get(&(part.holder.clone(), part.report_date.clone())) != Some(&part.accession) {
            continue;
        }
        let entry = sums
            .entry((instrument.clone(), part.report_date.clone()))
            .or_insert_with(|| {
                (
                    DecimalSum::default(),
                    DecimalSum::default(),
                    Aggregate {
                        report_date: part.report_date.clone(),
                        holders: 0,
                        shares: (None, 0),
                        value: (None, 0),
                        parts: Vec::new(),
                        available_at_ns: 0,
                    },
                )
            });
        for (sum, (exact, count)) in [(&mut entry.0, part.shares), (&mut entry.1, part.value)] {
            match exact {
                Some(exact) => sum.add_exact(exact, count),
                None if count > 0 => sum.add_out_of_range(count),
                None => {}
            }
        }
        entry.2.available_at_ns = entry.2.available_at_ns.max(part.available_at_ns);
        entry.2.parts.push(part.clone());
    }
    sums.into_iter()
        .map(|(key, (shares, value, mut aggregate))| {
            let mut holders: Vec<&str> =
                aggregate.parts.iter().map(|p| p.holder.as_str()).collect();
            holders.sort_unstable();
            holders.dedup();
            aggregate.holders = holders.len() as i64;
            aggregate.shares = (shares.exact(), shares.count);
            aggregate.value = (value.exact(), value.count);
            (key, aggregate)
        })
        .collect()
}

fn iso(days: i32) -> Result<String> {
    stock_domain::canonical::date32_to_iso(days).map_err(|e| invalid(e.to_string()))
}

fn filing_of(row: &NportContributionRow<'_>) -> Result<Filing> {
    Ok(Filing {
        holder: row.holder_key.to_string(),
        report_date: iso(row.report_date)?,
        filing_date: row.filing_date.map(iso).transpose()?,
        accession: row.accession.to_string(),
        available_at_ns: row.available_at_ns,
        holder_name: row.holder_name.map(str::to_string),
        fund_instrument_id: row.fund_instrument_id.map(str::to_string),
        net_assets: row.net_assets_raw.zip(row.net_assets_scale),
    })
}

fn part_of(row: &NportContributionRow<'_>) -> Result<Part> {
    Ok(Part {
        holder: row.holder_key.to_string(),
        series_id: row.series_id.map(str::to_string),
        accession: row.accession.to_string(),
        filing_date: row.filing_date.map(iso).transpose()?,
        report_date: iso(row.report_date)?,
        ticker: row.ticker.unwrap_or_default().to_string(),
        instrument_id: row.instrument_id.map(str::to_string),
        holdings_n: row.holdings_n,
        shares: (row.shares_raw.zip(row.shares_scale), row.shares_n),
        value: (row.value_raw.zip(row.value_scale), row.value_n),
        available_at_ns: row.available_at_ns,
    })
}

/// The live filing-quarter partitions of `dataset`'s `sec_nport` source below `lake`
/// (`…/lake/canonical`), oldest first — a retired one skipped.
pub fn quarter_partitions(lake: &Path, dataset: &str) -> Result<Vec<String>> {
    let dir = lake.join(dataset).join(format!("source={SOURCE_ID}"));
    let mut out = Vec::new();
    for (name, is_dir) in layout::list_dir(&dir)? {
        let Some(label) = name.strip_prefix("period=") else {
            continue;
        };
        if !is_dir
            || !matches!(
                RelationsPeriod::parse(label),
                Some(RelationsPeriod::Quarter { .. })
            )
            || is_retired(&dir.join(&name))
            || layout::read_current(&dir.join(&name))?.is_none()
        {
            continue;
        }
        out.push(format!("source={SOURCE_ID}/{name}"));
    }
    Ok(out)
}

/// One string column's rows of every live quarter partition of `nport_contributions.v1`, handed
/// to `each` (a row-group-pruned read per partition).
fn visit_contributions(
    lake: &Path,
    only: StringEq<'_>,
    mut each: impl FnMut(&NportContributionRow<'_>) -> Result<()>,
) -> Result<()> {
    for partition in quarter_partitions(lake, NPORT_CONTRIBUTIONS_DATASET)? {
        let outcome = read_partition_where(
            lake,
            NPORT_CONTRIBUTIONS_DATASET,
            &partition,
            Verify::Sha256,
            only,
        )?;
        if let Some(q) = outcome.quarantined.first() {
            return Err(invalid(format!(
                "{partition}: {} did not verify ({})",
                q.path, q.reason
            )));
        }
        for batch in &outcome.batches {
            let mut failed = None;
            visit_nport_contribution_rows(batch, |row| {
                if let Err(e) = each(row) {
                    failed = Some(e);
                }
                Ok(())
            })
            .map_err(|e| invalid(format!("{partition}: {e}")))?;
            if let Some(e) = failed {
                return Err(e);
            }
        }
    }
    Ok(())
}

/// Every filing of the lake's `nport_contributions.v1` (its `FILING` rows).
///
/// # Errors
///
/// A partition that cannot be read or did not verify.
pub fn read_filings(lake: &Path) -> Result<Vec<Filing>> {
    read_filings_where(lake, |_| true)
}

/// The filings whose `FILING` row `keep` accepts (a holder's or a fund's), the others never
/// held: a reader of one stock or one fund holds its filings, not the lake's.
///
/// # Errors
///
/// As [`read_filings`].
pub fn read_filings_where(
    lake: &Path,
    keep: impl Fn(&NportContributionRow<'_>) -> bool,
) -> Result<Vec<Filing>> {
    let mut out = Vec::new();
    visit_contributions(
        lake,
        StringEq {
            column: "row_kind",
            value: "FILING",
        },
        |row| {
            if keep(row) {
                out.push(filing_of(row)?);
            }
            Ok(())
        },
    )?;
    Ok(out)
}

/// The latest availability among the lake's filings — the knowledge instant of a computation
/// over all of them (`None` = no filing).
///
/// # Errors
///
/// As [`read_filings`].
pub fn latest_availability(lake: &Path) -> Result<Option<i64>> {
    let mut latest = None;
    visit_contributions(
        lake,
        StringEq {
            column: "row_kind",
            value: "FILING",
        },
        |row| {
            latest = latest.max(Some(row.available_at_ns));
            Ok(())
        },
    )?;
    Ok(latest)
}

/// Every filing's part for `instrument_id` (its `ISSUER` rows).
///
/// # Errors
///
/// As [`read_filings`].
pub fn read_parts(lake: &Path, instrument_id: &str) -> Result<Vec<Part>> {
    let mut out = Vec::new();
    visit_contributions(
        lake,
        StringEq {
            column: "instrument_id",
            value: instrument_id,
        },
        |row| {
            out.push(part_of(row)?);
            Ok(())
        },
    )?;
    Ok(out)
}

/// The filing quarters (`YYYYqN`) whose `sec_nport` edges are in the lake and whose parts are
/// not: the data sets a holdings sum cannot speak for yet (module doc, "Coverage").
///
/// # Errors
///
/// A source directory that cannot be listed.
pub fn missing_quarters(lake: &Path) -> Result<Vec<String>> {
    let label = |partition: &str| {
        partition
            .rsplit("period=")
            .next()
            .unwrap_or_default()
            .to_string()
    };
    let parts: Vec<String> = quarter_partitions(lake, NPORT_CONTRIBUTIONS_DATASET)?
        .iter()
        .map(|p| label(p))
        .collect();
    Ok(
        quarter_partitions(lake, stock_domain::canonical::RELATIONS_DATASET)?
            .iter()
            .map(|p| label(p))
            .filter(|quarter| !parts.contains(quarter))
            .collect(),
    )
}

/// The last day (`YYYY-MM-DD`) of a `YYYYqN` quarter.
fn quarter_end(quarter: &str) -> Option<String> {
    let (year, q) = quarter.split_once('q')?;
    Some(match q {
        "1" => format!("{year}-03-31"),
        "2" => format!("{year}-06-30"),
        "3" => format!("{year}-09-30"),
        "4" => format!("{year}-12-31"),
        _ => return None,
    })
}

/// A stock's holdings as of an instant ([`holdings_as_of`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holdings {
    /// One aggregate per report date, newest first.
    pub aggregates: Vec<Aggregate>,
    /// The data sets whose parts are not in the lake ([`missing_quarters`]) and the latest
    /// report date each could hold filings for (its quarter's end): an aggregate of a report date
    /// on or before one of those may lack that data set's filers.
    pub missing: Vec<(String, String)>,
}

impl Holdings {
    /// The data sets an aggregate of `report_date` may lack (none = it speaks for every data set
    /// the lake holds).
    pub fn missing_for(&self, report_date: &str) -> Vec<&str> {
        self.missing
            .iter()
            .filter(|(_, end)| report_date <= end.as_str())
            .map(|(quarter, _)| quarter.as_str())
            .collect()
    }
}

/// The holdings of `instrument_id` for each report date as of `as_of_ns`, newest report date
/// first, with the data sets they cannot speak for yet (module doc).
///
/// # Errors
///
/// As [`read_filings`].
pub fn holdings_as_of(lake: &Path, instrument_id: &str, as_of_ns: i64) -> Result<Holdings> {
    let filings = read_filings(lake)?;
    let live = latest_filings(&filings, as_of_ns);
    let parts = read_parts(lake, instrument_id)?;
    let mut aggregates: Vec<Aggregate> = aggregate(&parts, &live).into_values().collect();
    aggregates.sort_by(|a, b| b.report_date.cmp(&a.report_date));
    Ok(Holdings {
        aggregates,
        missing: coverage_gaps(lake)?,
    })
}

/// [`missing_quarters`] with each quarter's end: `(data set, the latest report date it can
/// touch)` ([`Holdings::missing`]).
///
/// # Errors
///
/// As [`missing_quarters`].
pub fn coverage_gaps(lake: &Path) -> Result<Vec<(String, String)>> {
    Ok(missing_quarters(lake)?
        .into_iter()
        .filter_map(|quarter| quarter_end(&quarter).map(|end| (quarter, end)))
        .collect())
}

/// The calendar quarter (`YYYYqN`) of an ISO date — the partition a filing of that filing date
/// sits in (its edges' and its parts').
pub fn quarter_of_date(iso: &str) -> Option<String> {
    let year: i32 = iso.get(..4)?.parse().ok()?;
    let month: u32 = iso.get(5..7)?.parse().ok()?;
    (iso.len() == 10 && (1..=12).contains(&month))
        .then(|| format!("{year}q{}", (month - 1) / 3 + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_decimal_is_pythons_normalize() {
        assert_eq!(exact_decimal(".976958147218"), Some((976_958_147_218, 12)));
        assert_eq!(exact_decimal("200.00"), Some((200, 0)));
        assert_eq!(exact_decimal(" -0.500 "), Some((-5, 1)));
        assert_eq!(exact_decimal("1E+3"), Some((1_000, 0)));
        assert_eq!(exact_decimal("0E-50"), Some((0, 0)));
        assert_eq!(exact_decimal("1_000.5"), Some((10_005, 1)));
        assert_eq!(exact_decimal("1e-19"), None, "scale 19");
        assert_eq!(exact_decimal("9223372036854775808"), None, "past i64");
        for bad in ["", "abc", "NaN", "Infinity", "1.2.3", "1e", "--1"] {
            assert_eq!(exact_decimal(bad), None, "{bad}");
        }
        // 29 significant digits round half-even to 28, then normalize.
        assert_eq!(
            exact_decimal("1000000000000000000.0000000005"),
            Some((1_000_000_000_000_000_000, 0))
        );
    }

    #[test]
    fn sums_are_exact_and_count_the_numbers() {
        assert_eq!(exact_sum(Some("1.10|2.2| |x|NaN|-0.3")), (Some((3, 0)), 3));
        assert_eq!(exact_sum(Some("")), (None, 0));
        assert_eq!(exact_sum(None), (None, 0));
        let mut sum = DecimalSum::default();
        sum.add_exact((25, 1), 2);
        sum.add_exact((5, 0), 1);
        assert_eq!((sum.exact(), sum.count), (Some((75, 1)), 3));
        // Rounded half-even: 7.5 → 8 at 0 places; 2.5 → 2; −2.5 → −2; 0.125 → 0.12.
        assert_eq!(sum.rounded(0), Some((8, 0)));
        assert_eq!(sum.rounded(3), Some((75, 1)), "nothing to round");
        let one = |raw: i64, scale: u8| {
            let mut s = DecimalSum::default();
            s.add_exact((raw, scale), 1);
            s
        };
        assert_eq!(one(25, 1).rounded(0), Some((2, 0)));
        assert_eq!(one(-25, 1).rounded(0), Some((-2, 0)));
        assert_eq!(one(-35, 1).rounded(0), Some((-4, 0)));
        assert_eq!(one(125, 3).rounded(2), Some((12, 2)));
        assert_eq!(one(126, 3).rounded(2), Some((13, 2)));
        // A sum whose exact form leaves i64 (25 significant digits) is stated to the cent.
        let mut wide = DecimalSum::default();
        for _ in 0..1_001 {
            wide.add_exact((9_123_456_789_012_345_671, 9), 1);
        }
        assert_eq!(wide.exact(), None, "9132580245801.358016671: 22 digits");
        assert_eq!(wide.rounded(2), Some((913_258_024_580_136, 2)));
        assert_eq!(DecimalSum::default().rounded(2), None);
    }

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

    fn part(holder: &str, accession: &str, shares: i64, at: i64) -> Part {
        Part {
            holder: holder.to_string(),
            series_id: Some(holder.to_string()),
            accession: accession.to_string(),
            filing_date: None,
            report_date: "2025-04-30".to_string(),
            ticker: "AAPL".to_string(),
            instrument_id: Some("US-000000015".to_string()),
            holdings_n: 1,
            shares: (Some((shares, 0)), 1),
            value: (Some((shares * 2, 0)), 1),
            available_at_ns: at,
        }
    }

    /// An original filed in quarter A and its amendment in quarter B (the 4 live pairs: an
    /// NPORT-P of 2025-06-26 and its NPORT-P/A of 2026-06-04): before B is knowable the original
    /// is the report; after, only the amendment — one fund, never two.
    #[test]
    fn an_amendment_in_a_later_quarter_replaces_its_original_at_its_availability() {
        let (a, b) = (100, 200);
        let filings = [
            filing("S1", "2025-04-30", "2025-06-26", "0001-25-000001", a),
            filing("S1", "2025-04-30", "2026-06-04", "0002-26-000001", b),
            filing("S2", "2025-04-30", "2025-06-27", "0003-25-000001", a),
        ];
        let parts = [
            part("S1", "0001-25-000001", 1_000, a),
            part("S1", "0002-26-000001", 1_100, b),
            part("S2", "0003-25-000001", 500, a),
        ];
        let before = aggregate(&parts, &latest_filings(&filings, b - 1));
        let after = aggregate(&parts, &latest_filings(&filings, b));
        let key = ("US-000000015".to_string(), "2025-04-30".to_string());
        assert_eq!(before[&key].holders, 2);
        assert_eq!(before[&key].shares, (Some((1_500, 0)), 2));
        assert_eq!(after[&key].holders, 2, "the amendment replaces, never adds");
        assert_eq!(after[&key].shares, (Some((1_600, 0)), 2));
        assert_eq!(after[&key].available_at_ns, b);
        assert!(
            after[&key]
                .parts
                .iter()
                .all(|p| p.accession != "0001-25-000001")
        );
        // Nothing knowable yet: nothing.
        assert!(aggregate(&parts, &latest_filings(&filings, a - 1)).is_empty());
    }

    #[test]
    fn a_report_date_names_the_data_sets_it_may_lack() {
        let holdings = Holdings {
            aggregates: Vec::new(),
            missing: vec![
                ("2025q3".to_string(), quarter_end("2025q3").expect("q3")),
                ("2026q1".to_string(), quarter_end("2026q1").expect("q1")),
            ],
        };
        assert_eq!(holdings.missing_for("2025-06-30"), ["2025q3", "2026q1"]);
        assert_eq!(holdings.missing_for("2025-12-31"), ["2026q1"]);
        assert!(holdings.missing_for("2026-06-30").is_empty());
    }

    /// The relations side of the same fixture: an original's edge (filed 2025-06-26, its data set
    /// knowable at A) and its amendment's edge (filed 2026-06-04, knowable at B) for one series
    /// and report date — one live edge at any instant, the amendment from B on.
    #[test]
    fn one_edge_of_an_amended_report_is_live_and_the_amendment_from_its_availability() {
        // The filing date is the attrs' (what `edge_filing` reads); the second argument names it.
        let row =
            |accession: &'static str, _filed: &str, at: i64, attrs: &'static str| RelationRow {
                edge_id: "sec_nport:x:0",
                source_id: SOURCE_ID,
                source_edge_id: accession,
                relation_kind: "STAKE",
                source_relation_kind: Some("N-PORT holding"),
                src_node: "nport_series:S000045644",
                src_instrument_id: Some("US-000000099"),
                dst_node: "cusip:037833100",
                dst_instrument_id: Some("US-000000015"),
                period: "2025-04-30",
                weight_raw: Some(71),
                weight_scale: Some(1),
                occurred_at_ns: None,
                available_at_ns: Some(at),
                available_date: None,
                availability_policy: "EXACT",
                ingested_at_ns: at,
                revision: 0,
                supersedes: None,
                attrs_json: attrs,
                attrs_sha256: &[0; 32],
                quality: "HEALTHY",
            };
        let (a, b) = (100, 200);
        let original = row(
            "0001752724-25-157741:11",
            "2025-06-26",
            a,
            r#"{"accession":"0001752724-25-157741","filing_date":"2025-06-26"}"#,
        );
        let amendment = row(
            "0002071691-26-013074:21",
            "2026-06-04",
            b,
            r#"{"accession":"0002071691-26-013074","filing_date":"2026-06-04"}"#,
        );
        let filings: Vec<Filing> = [&original, &amendment]
            .iter()
            .filter_map(|r| edge_filing(r))
            .collect();
        assert_eq!(filings[1].filing_date.as_deref(), Some("2026-06-04"));
        let before = latest_filings(&filings, b - 1);
        assert!(edge_is_live(&original, &before));
        assert!(!edge_is_live(&amendment, &before));
        let after = latest_filings(&filings, b);
        assert!(!edge_is_live(&original, &after));
        assert!(edge_is_live(&amendment, &after));
        assert!(!edge_is_live(&original, &latest_filings(&filings, a - 1)));
    }

    /// An amendment that no longer holds the stock removes the fund's part.
    #[test]
    fn an_amendment_without_the_stock_removes_its_part() {
        let filings = [
            filing("S1", "2025-04-30", "2025-06-26", "0001-25-000001", 100),
            filing("S1", "2025-04-30", "2026-06-04", "0002-26-000001", 200),
        ];
        let parts = [part("S1", "0001-25-000001", 1_000, 100)];
        assert_eq!(aggregate(&parts, &latest_filings(&filings, 150)).len(), 1);
        assert!(aggregate(&parts, &latest_filings(&filings, 250)).is_empty());
    }
}
