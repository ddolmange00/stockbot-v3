//! `kr_etf_holdings.v1` — every KR ETF's composition (PDF) as KIS `FHKST121600C0` (ETF
//! 구성종목시세) states it when read (lead 6e 2026-10-15; the KR side of the fund positioning,
//! `docs/research/2026-10-15-nport-analysis-models.md` §4): the rows ([`EtfRow`]), their contract
//! batch, the day partition's merge commit ([`commit_day`]) and the readers.
//!
//! * One partition per Seoul day read (`market=KR/date=<YYYY-MM-DD>`). An ETF read again that day
//!   replaces its block; a failed read never replaces a block that was read.
//! * A row's numbers are exact as KIS prints them, in KIS's units (no conversion): the weight
//!   (`etf_cnfg_issu_rlim`, percent), the valuation in the ETF (`etf_vltn_amt`), the price
//!   (`stck_prpr`); the fund's NAV, net assets (`etf_ntas_ttam`) and creation-unit size
//!   (`etf_cu_unit_scrt_cnt`). The answer states no date of its own: `available_at_ns` is the
//!   instant it was received.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use arrow::array::{Date32Array, Int32Array, Int64Array, StringArray};
use arrow::record_batch::RecordBatch;
use stock_lake::analysis_schema::{
    KR_ETF_HOLDINGS_DATASET, KR_ETF_HOLDINGS_V1, kr_etf_holdings_schema_v1,
};

use crate::compute::{CommitReport, commit_one};
use crate::error::{Result, invalid};
use crate::ingest::read_committed;
use crate::table::{Cell, Table, column, opt_i32, opt_i64, opt_str};
use crate::time::date_label;

/// `source_id` of every row.
pub const SOURCE_ID: &str = "kis";
/// `source_revision` of every row: the TR.
pub const SOURCE_REVISION: &str = "FHKST121600C0";
/// A fund row's status when the answer was read.
pub const OK: &str = "OK";
/// A fund row's status when the answer listed no component.
pub const EMPTY: &str = "EMPTY";

/// One `kr_etf_holdings.v1` row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EtfRow {
    /// The Seoul day it was read (the partition's).
    pub as_of_date: i32,
    /// `FUND` · `COMPONENT`.
    pub row_kind: String,
    /// The ETF's 6-character code.
    pub etf_code: String,
    /// Its symbol-master id.
    pub etf_instrument_id: Option<String>,
    /// `COMPONENT`: its place in the answer, from 0.
    pub line_no: Option<i32>,
    /// `COMPONENT`: `stck_shrn_iscd` as printed (empty for cash and the like = `None`).
    pub component_code: Option<String>,
    /// `COMPONENT`: `hts_kor_isnm` as printed.
    pub component_name: Option<String>,
    /// `COMPONENT`: the symbol-master id of the KR listing with that code.
    pub component_instrument_id: Option<String>,
    /// `COMPONENT`: `etf_cnfg_issu_rlim` (percent).
    pub weight: Option<(i64, u8)>,
    /// `COMPONENT`: `etf_vltn_amt`.
    pub valuation: Option<(i64, u8)>,
    /// `stck_prpr`: the component's price, or the ETF's on a `FUND` row.
    pub price: Option<(i64, u8)>,
    /// `FUND`: `nav`.
    pub nav: Option<(i64, u8)>,
    /// `FUND`: `etf_ntas_ttam`.
    pub net_assets: Option<(i64, u8)>,
    /// `FUND`: `etf_cu_unit_scrt_cnt`.
    pub cu_units: Option<(i64, u8)>,
    /// `FUND`: `etf_cnfg_issu_cnt`.
    pub declared_components: Option<i64>,
    /// `FUND`: the component rows the answer carried.
    pub returned_components: Option<i64>,
    /// `FUND`: [`OK`] · [`EMPTY`] · `FAILED:<code>`.
    pub status: Option<String>,
    /// When the answer was received.
    pub available_at_ns: i64,
    /// When this run read it.
    pub collected_at_ns: i64,
}

impl EtfRow {
    /// `FUND|<etf>` · `COMPONENT|<etf>|<line>`.
    pub fn key(&self) -> String {
        match self.line_no {
            Some(line) => format!("{}|{}|{line:05}", self.row_kind, self.etf_code),
            None => format!("{}|{}", self.row_kind, self.etf_code),
        }
    }

    /// A `FUND` row whose answer was read (`OK` or `EMPTY`).
    pub fn is_read(&self) -> bool {
        self.row_kind == "FUND" && matches!(self.status.as_deref(), Some(OK | EMPTY))
    }
}

/// `market=KR/date=<YYYY-MM-DD>`.
pub fn partition(day: i32) -> String {
    format!("market=KR/date={}", date_label(day))
}

/// The rows as one batch, sorted by key.
///
/// # Errors
///
/// A row the contract refuses.
pub fn batch(rows: &[EtfRow]) -> Result<RecordBatch> {
    let table = Table::new(kr_etf_holdings_schema_v1());
    let mut sorted: Vec<&EtfRow> = rows.iter().collect();
    sorted.sort_by_key(|r| r.key());
    let mut out = Vec::with_capacity(sorted.len());
    for r in sorted {
        if r.row_kind != "FUND" && r.row_kind != "COMPONENT" {
            return Err(invalid(format!(
                "kr_etf_holdings: unknown row kind {:?}",
                r.row_kind
            )));
        }
        let mut c = table.row();
        table.set(&mut c, "market", Cell::Str("KR".to_string()))?;
        table.set(&mut c, "as_of_date", Cell::Date(r.as_of_date))?;
        table.set(&mut c, "row_key", Cell::Str(r.key()))?;
        table.set(&mut c, "row_kind", Cell::Str(r.row_kind.clone()))?;
        table.set(&mut c, "etf_code", Cell::Str(r.etf_code.clone()))?;
        table.set(
            &mut c,
            "etf_instrument_id",
            Cell::opt_str(r.etf_instrument_id.clone()),
        )?;
        table.set(&mut c, "line_no", Cell::opt_i32(r.line_no))?;
        table.set(
            &mut c,
            "component_code",
            Cell::opt_str(r.component_code.clone()),
        )?;
        table.set(
            &mut c,
            "component_name",
            Cell::opt_str(r.component_name.clone()),
        )?;
        table.set(
            &mut c,
            "component_instrument_id",
            Cell::opt_str(r.component_instrument_id.clone()),
        )?;
        for (name, value) in [
            ("weight", r.weight),
            ("valuation", r.valuation),
            ("price", r.price),
            ("nav", r.nav),
            ("net_assets", r.net_assets),
            ("cu_units", r.cu_units),
        ] {
            table.set(
                &mut c,
                &format!("{name}_raw"),
                Cell::opt_i64(value.map(|v| v.0)),
            )?;
            table.set(
                &mut c,
                &format!("{name}_scale"),
                Cell::opt_i32(value.map(|v| i32::from(v.1))),
            )?;
        }
        table.set(
            &mut c,
            "declared_components",
            Cell::opt_i64(r.declared_components),
        )?;
        table.set(
            &mut c,
            "returned_components",
            Cell::opt_i64(r.returned_components),
        )?;
        table.set(&mut c, "status", Cell::opt_str(r.status.clone()))?;
        table.set(&mut c, "available_at_ns", Cell::I64(r.available_at_ns))?;
        table.set(&mut c, "source_id", Cell::Str(SOURCE_ID.to_string()))?;
        table.set(
            &mut c,
            "source_revision",
            Cell::Str(SOURCE_REVISION.to_string()),
        )?;
        table.set(&mut c, "collected_at_ns", Cell::I64(r.collected_at_ns))?;
        out.push(c);
    }
    table.batch(&out)
}

/// The rows of a batch.
///
/// # Errors
///
/// A column the contract does not have.
pub fn rows_of(batch: &RecordBatch) -> Result<Vec<EtfRow>> {
    let text = |name: &str| column::<StringArray>(batch, name);
    let (kind, etf, etf_id, code, name, component_id, status) = (
        text("row_kind")?,
        text("etf_code")?,
        text("etf_instrument_id")?,
        text("component_code")?,
        text("component_name")?,
        text("component_instrument_id")?,
        text("status")?,
    );
    let day = column::<Date32Array>(batch, "as_of_date")?;
    let line = column::<Int32Array>(batch, "line_no")?;
    let int = |name: &str| column::<Int64Array>(batch, name);
    let (declared, returned, available, collected) = (
        int("declared_components")?,
        int("returned_components")?,
        int("available_at_ns")?,
        int("collected_at_ns")?,
    );
    let mut exact = Vec::new();
    for name in [
        "weight",
        "valuation",
        "price",
        "nav",
        "net_assets",
        "cu_units",
    ] {
        exact.push((
            int(&format!("{name}_raw"))?,
            column::<Int32Array>(batch, &format!("{name}_scale"))?,
        ));
    }
    let owned = |array: &StringArray, i: usize| opt_str(array, i).map(str::to_string);
    let mut out = Vec::with_capacity(batch.num_rows());
    for i in 0..batch.num_rows() {
        let value = |k: usize| {
            opt_i64(exact[k].0, i).zip(opt_i32(exact[k].1, i).and_then(|s| u8::try_from(s).ok()))
        };
        out.push(EtfRow {
            as_of_date: day.value(i),
            row_kind: kind.value(i).to_string(),
            etf_code: etf.value(i).to_string(),
            etf_instrument_id: owned(etf_id, i),
            line_no: opt_i32(line, i),
            component_code: owned(code, i),
            component_name: owned(name, i),
            component_instrument_id: owned(component_id, i),
            weight: value(0),
            valuation: value(1),
            price: value(2),
            nav: value(3),
            net_assets: value(4),
            cu_units: value(5),
            declared_components: opt_i64(declared, i),
            returned_components: opt_i64(returned, i),
            status: owned(status, i),
            available_at_ns: available.value(i),
            collected_at_ns: collected.value(i),
        });
    }
    Ok(out)
}

/// Every row of `day` in the analysis lake `analysis` (empty = none committed).
///
/// # Errors
///
/// The partition cannot be read or did not verify.
pub fn read_day(analysis: &Path, day: i32) -> Result<Vec<EtfRow>> {
    let Some((_, batches)) = read_committed(analysis, KR_ETF_HOLDINGS_DATASET, &partition(day))?
    else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for batch in &batches {
        out.extend(rows_of(batch)?);
    }
    Ok(out)
}

/// The ETFs `rows` holds a read answer of.
pub fn read_etfs(rows: &[EtfRow]) -> BTreeSet<String> {
    rows.iter()
        .filter(|r| r.is_read())
        .map(|r| r.etf_code.clone())
        .collect()
}

/// `held` with each ETF of `fresh` replaced by its fresh block — unless the fresh read failed and
/// `held` has a read one.
pub fn merge(held: Vec<EtfRow>, fresh: Vec<EtfRow>) -> Vec<EtfRow> {
    let mut blocks: BTreeMap<String, Vec<EtfRow>> = BTreeMap::new();
    for row in held {
        blocks.entry(row.etf_code.clone()).or_default().push(row);
    }
    let mut fresh_blocks: BTreeMap<String, Vec<EtfRow>> = BTreeMap::new();
    for row in fresh {
        fresh_blocks
            .entry(row.etf_code.clone())
            .or_default()
            .push(row);
    }
    for (etf, block) in fresh_blocks {
        let fresh_read = block.iter().any(EtfRow::is_read);
        let held_read = blocks
            .get(&etf)
            .is_some_and(|rows| rows.iter().any(EtfRow::is_read));
        if fresh_read || !held_read {
            blocks.insert(etf, block);
        }
    }
    blocks.into_values().flatten().collect()
}

/// Merges `fresh` into `day`'s partition ([`merge`]) and commits it (the same content writes
/// nothing).
///
/// # Errors
///
/// The partition cannot be read; a row the contract refuses; the lake refused the commit.
pub fn commit_day(analysis: &Path, day: i32, fresh: Vec<EtfRow>) -> Result<CommitReport> {
    if let Some(other) = fresh.iter().find(|r| r.as_of_date != day) {
        return Err(invalid(format!(
            "kr_etf_holdings: a row of {} in the partition of {}",
            date_label(other.as_of_date),
            date_label(day)
        )));
    }
    let rows = merge(read_day(analysis, day)?, fresh);
    commit_one(
        analysis,
        KR_ETF_HOLDINGS_DATASET,
        KR_ETF_HOLDINGS_V1,
        &partition(day),
        batch(&rows)?,
        &["row_key"],
        &[format!("source:{SOURCE_ID}:{SOURCE_REVISION}")],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fund(etf: &str, status: &str, at: i64) -> EtfRow {
        EtfRow {
            as_of_date: 20_741,
            row_kind: "FUND".to_string(),
            etf_code: etf.to_string(),
            etf_instrument_id: Some(format!("KR-{etf}")),
            price: Some((10_250, 0)),
            nav: Some((1_025_012, 2)),
            net_assets: Some((53_210, 0)),
            cu_units: Some((50_000, 0)),
            declared_components: Some(2),
            returned_components: Some(2),
            status: Some(status.to_string()),
            available_at_ns: at,
            collected_at_ns: at,
            ..EtfRow::default()
        }
    }

    fn component(etf: &str, line: i32, code: &str, weight: (i64, u8), at: i64) -> EtfRow {
        EtfRow {
            as_of_date: 20_741,
            row_kind: "COMPONENT".to_string(),
            etf_code: etf.to_string(),
            etf_instrument_id: Some(format!("KR-{etf}")),
            line_no: Some(line),
            component_code: (!code.is_empty()).then(|| code.to_string()),
            component_name: Some(format!("name {code}")),
            component_instrument_id: (!code.is_empty()).then(|| format!("KR-{code}")),
            weight: Some(weight),
            valuation: Some((123_456_789, 0)),
            price: Some((71_200, 0)),
            available_at_ns: at,
            collected_at_ns: at,
            ..EtfRow::default()
        }
    }

    #[test]
    fn rows_round_trip_through_the_contract() {
        let rows = vec![
            fund("069500", OK, 5),
            component("069500", 0, "005930", (301, 1), 5),
            component("069500", 1, "", (2, 1), 5),
        ];
        let mut back = rows_of(&batch(&rows).expect("batch")).expect("rows");
        back.sort_by_key(EtfRow::key);
        let mut sorted = rows.clone();
        sorted.sort_by_key(EtfRow::key);
        assert_eq!(back, sorted);
        assert_eq!(rows[1].key(), "COMPONENT|069500|00000");
        assert_eq!(partition(20_741), "market=KR/date=2026-10-15");
    }

    #[test]
    fn a_read_block_replaces_the_held_one_and_a_failure_never_does() {
        let held = vec![
            fund("069500", OK, 1),
            component("069500", 0, "005930", (301, 1), 1),
            fund("102110", "FAILED:HTTP", 1),
        ];
        let fresh = vec![
            fund("069500", "FAILED:HTTP", 2),
            fund("102110", OK, 2),
            component("102110", 0, "000660", (99, 1), 2),
        ];
        let merged = merge(held, fresh);
        let of = |etf: &str| -> Vec<(String, Option<String>, i64)> {
            merged
                .iter()
                .filter(|r| r.etf_code == etf)
                .map(|r| (r.row_kind.clone(), r.status.clone(), r.available_at_ns))
                .collect()
        };
        assert_eq!(
            of("069500"),
            [
                ("FUND".to_string(), Some(OK.to_string()), 1),
                ("COMPONENT".to_string(), None, 1)
            ],
            "the failed re-read keeps the block read"
        );
        assert_eq!(
            of("102110"),
            [
                ("FUND".to_string(), Some(OK.to_string()), 2),
                ("COMPONENT".to_string(), None, 2)
            ]
        );
        assert_eq!(
            read_etfs(&merged).into_iter().collect::<Vec<_>>(),
            ["069500", "102110"]
        );
    }
}
