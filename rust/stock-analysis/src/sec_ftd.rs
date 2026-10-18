//! SEC fails-to-deliver balances — `sec_ftd_balances.v1` (lead 6e 2026-10-15; it replaces the
//! manual SQLite index `data/observe/sec_ftd`, whose last file was `cnsfails202608b` read by hand on
//! 2026-09-16): the rows, the half-month partition and its commit (the producer is `stock-filings
//! sec-ftd`), and the reader the company analysis's `us_research.fails_to_deliver` component and
//! its 13F CUSIP link are built from ([`symbol_balances`]).
//!
//! * One SEC file = one half month (`cnsfails202609a.zip` = settlements 1–15 September, `b` the
//!   rest) = one partition `market=US/half=<YYYYMM><a|b>`, rows ordered by symbol.
//! * PIT: the half-month file is the balances' first publication. Its availability is the file's
//!   `Last-Modified` when not after the receipt, else the receipt — recorded in the partition's
//!   lineage (`sec_ftd_available_at_ns:<ns>`) beside its release (`sec_ftd:<half>:<zip sha 16>`).
//!   A reader sees the halves available by its cutoff and, in them, the settlements before the
//!   cutoff's UTC day (the legacy index refused the whole generation when it was built after the
//!   cutoff, and read every row of one before it).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use arrow::array::{Date32Array, Int32Array, Int64Array, RecordBatch, StringArray};
use serde::Serialize;
use sha2::{Digest, Sha256};
use stock_lake::analysis_schema::{
    SEC_FTD_BALANCES_DATASET, SEC_FTD_BALANCES_V1, sec_ftd_balances_schema_v1,
};
use stock_lake::layout;
use stock_lake::reader::{StringEq, Verify, read_partition_where};
use stock_lake::retire::is_retired;

use crate::compute::{CommitReport, commit_one};
use crate::error::{Result, invalid};
use crate::sec_13f::{lineage, utc_day};
use crate::table::{Cell, Table, column, opt_i32, opt_i64, opt_str};
use crate::time::{date_label, date32};

/// `source_id` of every row; the release revisions' prefix.
pub const SOURCE_ID: &str = "sec_ftd";
/// The lineage entry of a half's availability (`<prefix><ns>`).
pub const AVAILABLE_PREFIX: &str = "sec_ftd_available_at_ns:";

/// A half month of settlements.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Half {
    /// Year.
    pub year: i32,
    /// Month, 1–12.
    pub month: u32,
    /// `false` = days 1–15 (`a`), `true` = the rest (`b`).
    pub second: bool,
}

impl Half {
    /// `YYYYMM` + `a` · `b`.
    pub fn label(&self) -> String {
        format!(
            "{:04}{:02}{}",
            self.year,
            self.month,
            if self.second { 'b' } else { 'a' }
        )
    }

    /// The half of a [`Half::label`] (either case).
    pub fn parse(label: &str) -> Option<Half> {
        let bytes = label.as_bytes();
        if bytes.len() != 7 || !bytes[..6].iter().all(u8::is_ascii_digit) {
            return None;
        }
        let second = match bytes[6].to_ascii_lowercase() {
            b'a' => false,
            b'b' => true,
            _ => return None,
        };
        let year = label[..4].parse().ok()?;
        let month = label[4..6].parse().ok()?;
        (1..=12).contains(&month).then_some(Half {
            year,
            month,
            second,
        })
    }

    /// The half an SEC file name states (`cnsfails202609a.zip`, any case), else `None`.
    pub fn of_file_name(name: &str) -> Option<Half> {
        let lower = name.to_ascii_lowercase();
        Half::parse(lower.strip_prefix("cnsfails")?.strip_suffix(".zip")?)
    }

    /// Its first settlement day (`Date32`).
    pub fn first_day(&self) -> Option<i32> {
        chrono::NaiveDate::from_ymd_opt(self.year, self.month, if self.second { 16 } else { 1 })
            .map(date32)
    }

    /// Its last settlement day (`Date32`).
    pub fn last_day(&self) -> Option<i32> {
        if !self.second {
            return chrono::NaiveDate::from_ymd_opt(self.year, self.month, 15).map(date32);
        }
        let (year, month) = if self.month == 12 {
            (self.year + 1, 1)
        } else {
            (self.year, self.month + 1)
        };
        chrono::NaiveDate::from_ymd_opt(year, month, 1).map(|d| date32(d) - 1)
    }
}

/// `market=US/half=<label>`.
pub fn partition(half: Half) -> String {
    format!("market=US/half={}", half.label())
}

/// `sec_ftd:<half>:<zip sha256, first 16>` — a half's release.
pub fn release_revision(half: Half, zip_sha256_hex: &str) -> String {
    let short: String = zip_sha256_hex.chars().take(16).collect();
    format!("{SOURCE_ID}:{}:{short}", half.label())
}

/// One settlement day's balance of one CUSIP under one symbol.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BalanceRow {
    /// `SYMBOL`, stripped and upper-cased.
    pub symbol: String,
    /// `CUSIP`, stripped and upper-cased.
    pub cusip: String,
    /// `Date32` of `SETTLEMENT DATE`.
    pub settlement_date: i32,
    /// `QUANTITY (FAILS)` (the integer part, as the Python `int(float(...))`).
    pub quantity: i64,
    /// `DESCRIPTION`, stripped (absent when blank).
    pub description: Option<String>,
    /// `PRICE` as printed (absent when blank, not a number or negative).
    pub price: Option<(i64, u8)>,
    /// The zip member the line came from.
    pub source_member: String,
}

impl BalanceRow {
    fn key(&self) -> (i32, &str, &str) {
        (self.settlement_date, &self.cusip, &self.symbol)
    }
}

/// A half's rows as one batch (ordered by symbol, settlement day, CUSIP).
///
/// # Errors
///
/// A row the contract refuses.
pub fn batch(
    half: Half,
    revision: &str,
    available_at_ns: i64,
    collected_at_ns: i64,
    rows: &[BalanceRow],
) -> Result<RecordBatch> {
    let table = Table::new(sec_ftd_balances_schema_v1());
    let mut sorted: Vec<&BalanceRow> = rows.iter().collect();
    sorted.sort_by(|a, b| {
        (&a.symbol, a.settlement_date, &a.cusip).cmp(&(&b.symbol, b.settlement_date, &b.cusip))
    });
    let label = half.label();
    let mut out = Vec::with_capacity(sorted.len());
    for r in sorted {
        let mut c = table.row();
        table.set(&mut c, "market", Cell::Str("US".to_string()))?;
        table.set(&mut c, "half", Cell::Str(label.clone()))?;
        table.set(&mut c, "symbol", Cell::Str(r.symbol.clone()))?;
        table.set(&mut c, "cusip", Cell::Str(r.cusip.clone()))?;
        table.set(&mut c, "settlement_date", Cell::Date(r.settlement_date))?;
        table.set(&mut c, "quantity", Cell::I64(r.quantity))?;
        table.set(&mut c, "description", Cell::opt_str(r.description.clone()))?;
        table.set(&mut c, "price_raw", Cell::opt_i64(r.price.map(|p| p.0)))?;
        table.set(
            &mut c,
            "price_scale",
            Cell::opt_i32(r.price.map(|p| i32::from(p.1))),
        )?;
        table.set(&mut c, "source_member", Cell::Str(r.source_member.clone()))?;
        table.set(&mut c, "available_at_ns", Cell::I64(available_at_ns))?;
        table.set(&mut c, "source_id", Cell::Str(SOURCE_ID.to_string()))?;
        table.set(&mut c, "source_revision", Cell::Str(revision.to_string()))?;
        table.set(&mut c, "collected_at_ns", Cell::I64(collected_at_ns))?;
        out.push(c);
    }
    table.batch(&out)
}

/// The rows of a batch.
///
/// # Errors
///
/// A column the contract does not have.
pub fn rows_of(batch: &RecordBatch) -> Result<Vec<BalanceRow>> {
    let text = |name: &str| column::<StringArray>(batch, name);
    let (symbol, cusip, description, member) = (
        text("symbol")?,
        text("cusip")?,
        text("description")?,
        text("source_member")?,
    );
    let settled = column::<Date32Array>(batch, "settlement_date")?;
    let quantity = column::<Int64Array>(batch, "quantity")?;
    let price = column::<Int64Array>(batch, "price_raw")?;
    let scale = column::<Int32Array>(batch, "price_scale")?;
    Ok((0..batch.num_rows())
        .map(|i| BalanceRow {
            symbol: symbol.value(i).to_string(),
            cusip: cusip.value(i).to_string(),
            settlement_date: settled.value(i),
            quantity: quantity.value(i),
            description: opt_str(description, i).map(str::to_string),
            price: opt_i64(price, i).zip(opt_i32(scale, i).and_then(|s| u8::try_from(s).ok())),
            source_member: member.value(i).to_string(),
        })
        .collect())
}

/// `rows` with each (settlement day, CUSIP, symbol) once — the later line wins (the Python
/// `INSERT OR REPLACE`).
pub fn dedupe(rows: Vec<BalanceRow>) -> Vec<BalanceRow> {
    let mut last: HashMap<(i32, String, String), usize> = HashMap::new();
    for (i, row) in rows.iter().enumerate() {
        let (day, cusip, symbol) = row.key();
        last.insert((day, cusip.to_string(), symbol.to_string()), i);
    }
    rows.into_iter()
        .enumerate()
        .filter(|(i, row)| {
            let (day, cusip, symbol) = row.key();
            last.get(&(day, cusip.to_string(), symbol.to_string())) == Some(i)
        })
        .map(|(_, row)| row)
        .collect()
}

/// Commits one half (the partition replaced; the same content writes nothing): its rows (deduped)
/// stamped with `available_at_ns`, its lineage naming the release and the availability.
///
/// # Errors
///
/// No row; a row of another half; a row the contract refuses; the lake refused the commit.
pub fn commit_half(
    analysis: &Path,
    half: Half,
    revision: &str,
    available_at_ns: i64,
    collected_at_ns: i64,
    rows: Vec<BalanceRow>,
) -> Result<CommitReport> {
    let rows = dedupe(rows);
    if rows.is_empty() {
        return Err(invalid(format!(
            "sec_ftd_balances: {} has no row to commit",
            half.label()
        )));
    }
    commit_one(
        analysis,
        SEC_FTD_BALANCES_DATASET,
        SEC_FTD_BALANCES_V1,
        &partition(half),
        batch(half, revision, available_at_ns, collected_at_ns, &rows)?,
        &["settlement_date", "cusip", "symbol"],
        &[
            revision.to_string(),
            format!("{AVAILABLE_PREFIX}{available_at_ns}"),
        ],
    )
}

/// The halves whose partition is committed, oldest first (a retired one skipped).
///
/// # Errors
///
/// The dataset's directory cannot be listed.
pub fn halves(analysis: &Path) -> Result<Vec<Half>> {
    let dir = analysis.join(SEC_FTD_BALANCES_DATASET).join("market=US");
    let mut out = Vec::new();
    for (name, is_dir) in layout::list_dir(&dir)? {
        let Some(half) = name.strip_prefix("half=").and_then(Half::parse) else {
            continue;
        };
        let path = dir.join(&name);
        if !is_dir || is_retired(&path) || layout::read_current(&path)?.is_none() {
            continue;
        }
        out.push(half);
    }
    out.sort();
    Ok(out)
}

/// A committed half's release and availability (`None` = not committed).
///
/// # Errors
///
/// As [`lineage`]; a lineage without its release or availability.
pub fn half_release(analysis: &Path, half: Half) -> Result<Option<(String, i64)>> {
    let Some(entries) = lineage(analysis, SEC_FTD_BALANCES_DATASET, &partition(half))? else {
        return Ok(None);
    };
    let release = entries
        .iter()
        .find(|e| e.starts_with(&format!("{SOURCE_ID}:")))
        .cloned();
    let available = entries
        .iter()
        .find_map(|e| e.strip_prefix(AVAILABLE_PREFIX)?.parse::<i64>().ok());
    match (release, available) {
        (Some(release), Some(available)) => Ok(Some((release, available))),
        _ => Err(invalid(format!(
            "{}: the lineage names no release or availability",
            partition(half)
        ))),
    }
}

/// An exact number as the readers state it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Exact {
    /// The scaled integer.
    pub raw: i64,
    /// Decimal places.
    pub scale: u8,
}

/// One balance as the reader answers it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Balance {
    /// `YYYY-MM-DD`.
    pub settlement_date: String,
    /// The CUSIP the file printed beside the symbol.
    pub cusip: String,
    /// Fails outstanding.
    pub quantity: i64,
    /// The file's description.
    pub description: Option<String>,
    /// The previous day's close as printed.
    pub price: Option<Exact>,
    /// The half it came from.
    pub half: String,
}

/// The CUSIP the files printed beside a symbol (the Python `SecFtdCusip`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CusipLink {
    /// The CUSIP of the latest settlement in the look-back.
    pub cusip: String,
    /// That settlement (`YYYY-MM-DD`).
    pub settlement_date: String,
    /// Other CUSIPs the symbol carried in the look-back, latest first (a reverse split or a
    /// reorganisation issues a new CUSIP; the latest row is the security trading under the symbol).
    pub earlier_cusips: Vec<String>,
}

/// One symbol's balances as of a cutoff ([`symbol_balances`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SymbolRead {
    /// `sec_ftd:<sha256 of the visible halves' releases, 24>`.
    pub revision: String,
    /// The latest availability of the visible halves.
    pub as_of_ns: i64,
    /// Visible halves (available by the cutoff).
    pub halves: usize,
    /// The newest visible half.
    pub latest_half: String,
    /// The CUSIP link over the look-back, `None` when the symbol has no row there.
    pub cusip: Option<CusipLink>,
    /// The latest balances before the cutoff's day, latest first (CUSIP order within a day).
    pub rows: Vec<Balance>,
}

/// `symbol`'s balances as of `cutoff_ns` in the analysis lake `analysis`: the CUSIP link over the
/// `lookback_days` before the cutoff's UTC day and the latest `limit` balances; `None` when no
/// half is available by the cutoff.
///
/// # Errors
///
/// A partition that cannot be read or did not verify; a lineage without its release or
/// availability ([`half_release`]).
pub fn symbol_balances(
    analysis: &Path,
    symbol: &str,
    cutoff_ns: i64,
    lookback_days: i32,
    limit: usize,
) -> Result<Option<SymbolRead>> {
    let symbol = crate::py_compat::py_strip(symbol).to_uppercase();
    let cutoff_day = utc_day(cutoff_ns);
    let mut visible = Vec::new();
    for half in halves(analysis)? {
        let Some((release, available)) = half_release(analysis, half)? else {
            continue;
        };
        if available <= cutoff_ns && half.first_day().is_some_and(|d| d < cutoff_day) {
            visible.push((half, release, available));
        }
    }
    let Some(latest) = visible.last().map(|(half, _, _)| half.label()) else {
        return Ok(None);
    };
    // (day, cusip) → the balance of the latest half that states it.
    let mut found: BTreeMap<(i32, String), Balance> = BTreeMap::new();
    for (half, _, _) in &visible {
        let part = partition(*half);
        let read = read_partition_where(
            analysis,
            SEC_FTD_BALANCES_DATASET,
            &part,
            Verify::Sha256,
            StringEq {
                column: "symbol",
                value: &symbol,
            },
        )?;
        if let Some(q) = read.quarantined.first() {
            return Err(invalid(format!(
                "{SEC_FTD_BALANCES_DATASET}/{part}: {} did not verify ({})",
                q.path, q.reason
            )));
        }
        for batch in &read.batches {
            for row in rows_of(batch)? {
                if row.settlement_date >= cutoff_day {
                    continue;
                }
                found.insert(
                    (row.settlement_date, row.cusip.clone()),
                    Balance {
                        settlement_date: date_label(row.settlement_date),
                        cusip: row.cusip,
                        quantity: row.quantity,
                        description: row.description,
                        price: row.price.map(|(raw, scale)| Exact { raw, scale }),
                        half: half.label(),
                    },
                );
            }
        }
    }
    let since = cutoff_day - lookback_days;
    let mut last_by_cusip: BTreeMap<&str, i32> = BTreeMap::new();
    for (day, cusip) in found.keys() {
        if *day >= since {
            let entry = last_by_cusip.entry(cusip.as_str()).or_insert(*day);
            *entry = (*entry).max(*day);
        }
    }
    let mut ranked: Vec<(&str, i32)> = last_by_cusip.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    let cusip = ranked.first().map(|(cusip, day)| CusipLink {
        cusip: (*cusip).to_string(),
        settlement_date: date_label(*day),
        earlier_cusips: ranked[1..].iter().map(|(c, _)| (*c).to_string()).collect(),
    });
    let rows: Vec<Balance> = {
        let mut ordered: Vec<(&(i32, String), &Balance)> = found.iter().collect();
        ordered.sort_by(|a, b| b.0.0.cmp(&a.0.0).then_with(|| a.0.1.cmp(&b.0.1)));
        ordered
            .into_iter()
            .take(limit)
            .map(|(_, balance)| balance.clone())
            .collect()
    };
    let joined = visible
        .iter()
        .map(|(_, release, _)| release.as_str())
        .collect::<Vec<_>>()
        .join("|");
    let digest = hex::encode(Sha256::digest(joined.as_bytes()));
    Ok(Some(SymbolRead {
        revision: format!("{SOURCE_ID}:{}", &digest[..24]),
        as_of_ns: visible.iter().map(|(_, _, at)| *at).max().unwrap_or(0),
        halves: visible.len(),
        latest_half: latest,
        cusip,
        rows,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves_parse_from_the_sec_file_name_and_know_their_days() {
        let half = Half::of_file_name("CNSFAILS202609B.zip").expect("half");
        assert_eq!(half.label(), "202609b");
        assert_eq!(Half::parse("202609a").map(|h| h.second), Some(false));
        assert_eq!(Half::parse("202613a"), None);
        assert_eq!(Half::of_file_name("cnsfails202609.zip"), None);
        assert_eq!(
            half.first_day().map(date_label).as_deref(),
            Some("2026-09-16")
        );
        assert_eq!(
            half.last_day().map(date_label).as_deref(),
            Some("2026-09-30")
        );
        let december = Half::parse("202612b").expect("half");
        assert_eq!(
            december.last_day().map(date_label).as_deref(),
            Some("2026-12-31")
        );
        assert_eq!(partition(half), "market=US/half=202609b");
        assert_eq!(
            release_revision(half, "0c90519d0d0e959b86331c5f"),
            "sec_ftd:202609b:0c90519d0d0e959b"
        );
    }

    fn row(day: &str, cusip: &str, symbol: &str, quantity: i64, member: &str) -> BalanceRow {
        BalanceRow {
            symbol: symbol.to_string(),
            cusip: cusip.to_string(),
            settlement_date: crate::time::parse_date(day).expect("day"),
            quantity,
            description: Some("APPLE INC".to_string()),
            price: Some((21_050, 2)),
            source_member: member.to_string(),
        }
    }

    #[test]
    fn rows_round_trip_and_a_repeated_key_keeps_the_later_line() {
        let half = Half::parse("202607a").expect("half");
        let rows = dedupe(vec![
            row("2026-07-01", "037833100", "AAPL", 10, "one.txt"),
            row("2026-07-01", "594918104", "MSFT", 5, "one.txt"),
            row("2026-07-01", "037833100", "AAPL", 12, "two.txt"),
        ]);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().any(|r| r.symbol == "AAPL" && r.quantity == 12));
        let back = rows_of(&batch(half, "r", 1, 2, &rows).expect("batch")).expect("rows");
        assert_eq!(back[0].symbol, "AAPL");
        assert_eq!(back[0].price, Some((21_050, 2)));
        assert_eq!(back.len(), 2);
    }
}
