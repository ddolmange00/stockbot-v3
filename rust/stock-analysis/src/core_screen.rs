//! Core screens in the analysis lake (`core_screen.v1` + `core_screen_rows.v1`) — the
//! cross-sectional screen of one market and session (`stockbot/shared/contracts/core_screen.py`,
//! written by `scripts/run_core_screen.py` and, for US, [`crate::us_core_screen`]), which until
//! 2026-10-04 was one JSON file per session (`data/observe/core_screen/<M>_<date>.json`,
//! `data/us/observe/core_screen/US_<date>.json` — 2.5 MB KR, 4.7 MB US each).
//!
//! A screen is written as two commits, rows first:
//!
//! 1. its ranked rows, every field a column, to `core_screen_rows/market=<M>/date=<D>` — the
//!    partition **replaced whole** (a session screened again is that session's screen);
//! 2. its head (scalars as columns; the small maps and the exclusion list as JSON text) upserted
//!    into `core_screen/market=<M>/date=<D>`, keyed by the trading date. A head partition per
//!    session (not per year): the head carries the exclusion list (35 KB a US screen), and a year
//!    partition would rewrite every earlier head of the year on each screen. The stored dates are
//!    the partition directories ([`dates`] reads no file).
//!
//! Both carry the sha256 of the producer's document bytes. The head is the commit point: a reader
//! lists heads, and a head whose rows partition holds another digest (a run that died between the
//! two commits) is refused as a half-written screen, never served as a mix of two runs.
//!
//! [`get`] rebuilds the document with the producer's keys (the optional market-axis keys only
//! where the producer wrote them), so `CoreScreenSnapshot.from_dict(get(..))` is the snapshot that
//! was saved. The document is validated by its producer; this module checks only the shape it
//! stores and refuses anything else.

use std::path::Path;

use arrow::array::{
    Date32Array, Float64Array, Int32Array, Int64Array, ListArray, RecordBatch, StringArray,
};
use serde_json::{Map, Value, json};
use stock_lake::analysis_schema::{
    CORE_SCREEN_DATASET, CORE_SCREEN_ROWS_DATASET, CORE_SCREEN_ROWS_V1, CORE_SCREEN_V1,
    core_screen_rows_schema_v1, core_screen_schema_v1,
};
use stock_lake::commit::{CommitRequest, FailPoint, commit_partition_locked};
use stock_lake::compaction::{DEFAULT_MIN_GRACE_NS, GcRequest, gc};
use stock_lake::layout;

use crate::WRITER_ID;
use crate::docstore::{self, DocRow, DocSpec, sha256_hex};
use crate::error::{Result, invalid};
use crate::table::{Cell, Table, column, f64_list, opt_f64, opt_i32, opt_i64, opt_str, str_list};
use crate::time::{date_label, parse_date};

/// The document schema this dataset holds.
pub const DOCUMENT_SCHEMA: &str = "core_screen.v1";

/// The head dataset as the write path sees it.
pub const HEAD_SPEC: DocSpec = DocSpec {
    dataset: CORE_SCREEN_DATASET,
    version: CORE_SCREEN_V1,
    key_columns: &["trading_date"],
};

/// The rows dataset as the write path sees it.
pub const ROWS_SPEC: DocSpec = DocSpec {
    dataset: CORE_SCREEN_ROWS_DATASET,
    version: CORE_SCREEN_ROWS_V1,
    key_columns: &["rank"],
};

/// Head keys kept as JSON text (`head_json`), in the producer's order.
const HEAD_JSON_KEYS: [&str; 7] = [
    "weights",
    "design_weight_covered",
    "effective_axis_exposure",
    "fiscal_vintage_counts",
    "missing_design_axes",
    "notes",
    "exclusion_reason_counts",
];
/// Additive head keys the producer writes only when non-empty.
const HEAD_JSON_OPTIONAL: [&str; 2] = ["realized_axis_exposure", "family_row_counts"];

/// The head partition of a screen: `market=<M>/date=<YYYY-MM-DD>`.
pub fn head_partition(market: &str, trading_date: &str) -> String {
    format!("market={market}/date={trading_date}")
}

/// The rows partition of a screen: `market=<M>/date=<YYYY-MM-DD>`.
pub fn rows_partition(market: &str, trading_date: &str) -> String {
    format!("market={market}/date={trading_date}")
}

fn check_market(market: &str) -> Result<()> {
    if matches!(market, "KR" | "US") {
        Ok(())
    } else {
        Err(invalid(format!(
            "core screen: unsupported market {market:?}"
        )))
    }
}

fn text<'a>(doc: &'a Map<String, Value>, key: &str) -> Result<&'a str> {
    doc.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(format!("core screen: {key} is not text")))
}

fn int32(doc: &Map<String, Value>, key: &str) -> Result<i32> {
    doc.get(key)
        .and_then(Value::as_i64)
        .and_then(|n| i32::try_from(n).ok())
        .ok_or_else(|| invalid(format!("core screen: {key} is not an integer")))
}

/// One head row.
#[derive(Clone, Debug, PartialEq)]
struct HeadRow {
    market: String,
    trading_date: i32,
    generated_at_utc: String,
    price_asof: String,
    value_asof: String,
    sector_asof: String,
    momentum_start: String,
    momentum_end: String,
    universe_count: i32,
    ranked_count: i32,
    top_n: i32,
    head_json: String,
    exclusions_json: String,
    document_sha256: String,
    written_at_ns: i64,
}

impl DocRow for HeadRow {
    fn key(&self) -> String {
        date_label(self.trading_date)
    }

    fn digest(&self) -> Option<&str> {
        Some(&self.document_sha256)
    }

    fn order(&self) -> (String, i64) {
        (self.key(), self.written_at_ns)
    }

    fn batch(rows: &[Self]) -> Result<RecordBatch> {
        let table = Table::new(core_screen_schema_v1());
        let mut cells = Vec::with_capacity(rows.len());
        for row in rows {
            let mut c = table.row();
            table.set(&mut c, "market", Cell::Str(row.market.clone()))?;
            table.set(&mut c, "trading_date", Cell::Date(row.trading_date))?;
            table.set(
                &mut c,
                "generated_at_utc",
                Cell::Str(row.generated_at_utc.clone()),
            )?;
            table.set(&mut c, "price_asof", Cell::Str(row.price_asof.clone()))?;
            table.set(&mut c, "value_asof", Cell::Str(row.value_asof.clone()))?;
            table.set(&mut c, "sector_asof", Cell::Str(row.sector_asof.clone()))?;
            table.set(
                &mut c,
                "momentum_start",
                Cell::Str(row.momentum_start.clone()),
            )?;
            table.set(&mut c, "momentum_end", Cell::Str(row.momentum_end.clone()))?;
            table.set(&mut c, "universe_count", Cell::I32(row.universe_count))?;
            table.set(&mut c, "ranked_count", Cell::I32(row.ranked_count))?;
            table.set(&mut c, "top_n", Cell::I32(row.top_n))?;
            table.set(&mut c, "head_json", Cell::Str(row.head_json.clone()))?;
            table.set(
                &mut c,
                "exclusions_json",
                Cell::Str(row.exclusions_json.clone()),
            )?;
            table.set(
                &mut c,
                "document_sha256",
                Cell::Str(row.document_sha256.clone()),
            )?;
            table.set(&mut c, "written_at_ns", Cell::I64(row.written_at_ns))?;
            cells.push(c);
        }
        table.batch(&cells)
    }

    fn rows(batch: &RecordBatch) -> Result<Vec<Self>> {
        let s = |name: &str| column::<StringArray>(batch, name);
        let (market, generated, price, value, sector) = (
            s("market")?,
            s("generated_at_utc")?,
            s("price_asof")?,
            s("value_asof")?,
            s("sector_asof")?,
        );
        let (mom_start, mom_end, head_json, exclusions, sha) = (
            s("momentum_start")?,
            s("momentum_end")?,
            s("head_json")?,
            s("exclusions_json")?,
            s("document_sha256")?,
        );
        let date = column::<Date32Array>(batch, "trading_date")?;
        let i = |name: &str| column::<Int32Array>(batch, name);
        let (universe, ranked, top) = (i("universe_count")?, i("ranked_count")?, i("top_n")?);
        let written = column::<Int64Array>(batch, "written_at_ns")?;
        Ok((0..batch.num_rows())
            .map(|r| HeadRow {
                market: market.value(r).to_string(),
                trading_date: date.value(r),
                generated_at_utc: generated.value(r).to_string(),
                price_asof: price.value(r).to_string(),
                value_asof: value.value(r).to_string(),
                sector_asof: sector.value(r).to_string(),
                momentum_start: mom_start.value(r).to_string(),
                momentum_end: mom_end.value(r).to_string(),
                universe_count: universe.value(r),
                ranked_count: ranked.value(r),
                top_n: top.value(r),
                head_json: head_json.value(r).to_string(),
                exclusions_json: exclusions.value(r).to_string(),
                document_sha256: sha.value(r).to_string(),
                written_at_ns: written.value(r),
            })
            .collect())
    }
}

/// `{name: value}` → parallel `(names, values)` in the document's key order.
fn split_map(row: &Map<String, Value>, key: &str) -> Result<(Vec<String>, Vec<Option<f64>>)> {
    let map = row
        .get(key)
        .and_then(Value::as_object)
        .ok_or_else(|| invalid(format!("core screen row: {key} is not a map")))?;
    let mut names = Vec::with_capacity(map.len());
    let mut values = Vec::with_capacity(map.len());
    for (name, value) in map {
        names.push(name.clone());
        values.push(match value {
            Value::Null => None,
            other => Some(other.as_f64().ok_or_else(|| {
                invalid(format!("core screen row: {key}.{name} is not a number"))
            })?),
        });
    }
    Ok((names, values))
}

fn str_items(row: &Map<String, Value>, key: &str) -> Result<Vec<String>> {
    row.get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| invalid(format!("core screen row: {key} is not a list")))?
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_string)
                .ok_or_else(|| invalid(format!("core screen row: {key} holds a non-text item")))
        })
        .collect()
}

fn opt_number(row: &Map<String, Value>, key: &str) -> Result<Option<f64>> {
    match row.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_f64()
            .filter(|v| v.is_finite())
            .map(Some)
            .ok_or_else(|| invalid(format!("core screen row: {key} is not a finite number"))),
    }
}

fn opt_text(row: &Map<String, Value>, key: &str) -> Option<String> {
    row.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// The document's rows → one batch of `core_screen_rows.v1`.
fn rows_batch(market: &str, trading_date: i32, rows: &[Value], sha: &str) -> Result<RecordBatch> {
    let table = Table::new(core_screen_rows_schema_v1());
    let mut cells = Vec::with_capacity(rows.len());
    for (index, raw) in rows.iter().enumerate() {
        let row = raw
            .as_object()
            .ok_or_else(|| invalid(format!("core screen row {index} is not an object")))?;
        let t = |key: &str| -> Result<Cell> {
            Ok(Cell::Str(
                row.get(key)
                    .and_then(Value::as_str)
                    .ok_or_else(|| invalid(format!("core screen row {index}: {key} is not text")))?
                    .to_string(),
            ))
        };
        let (family_names, family_scores) = split_map(row, "family_scores")?;
        let (axis_names, axis_percentiles) = split_map(row, "axis_percentiles")?;
        let (value_names, axis_values) = split_map(row, "axis_values")?;
        if value_names != axis_names {
            return Err(invalid(format!(
                "core screen row {index}: axis_values keys differ from axis_percentiles keys"
            )));
        }
        let mut c = table.row();
        table.set(&mut c, "market", Cell::Str(market.to_string()))?;
        table.set(&mut c, "trading_date", Cell::Date(trading_date))?;
        table.set(
            &mut c,
            "rank",
            Cell::I32(i32::try_from(index + 1).map_err(|_| invalid("too many rows"))?),
        )?;
        for key in [
            "symbol",
            "name",
            "board",
            "sector",
            "sector_code",
            "percentile_basis",
            "close_date",
            "fiscal_period_end",
        ] {
            table.set(&mut c, key, t(key)?)?;
        }
        table.set(
            &mut c,
            "sector_group_size",
            Cell::I32(
                row.get("sector_group_size")
                    .and_then(Value::as_i64)
                    .and_then(|n| i32::try_from(n).ok())
                    .ok_or_else(|| {
                        invalid(format!("core screen row {index}: sector_group_size"))
                    })?,
            ),
        )?;
        table.set(
            &mut c,
            "composite_score",
            Cell::F64(
                row.get("composite_score")
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| invalid(format!("core screen row {index}: composite_score")))?,
            ),
        )?;
        table.set(&mut c, "family_names", Cell::StrList(family_names))?;
        table.set(&mut c, "family_scores", Cell::F64List(family_scores))?;
        table.set(&mut c, "axis_names", Cell::StrList(axis_names))?;
        table.set(&mut c, "axis_percentiles", Cell::F64List(axis_percentiles))?;
        table.set(&mut c, "axis_values", Cell::F64List(axis_values))?;
        table.set(
            &mut c,
            "market_cap_100m",
            match row.get("market_cap_100m") {
                None | Some(Value::Null) => Cell::Null,
                Some(value) => {
                    Cell::I64(value.as_i64().ok_or_else(|| {
                        invalid(format!("core screen row {index}: market_cap_100m"))
                    })?)
                }
            },
        )?;
        table.set(
            &mut c,
            "median_turnover_krw",
            Cell::opt_f64(opt_number(row, "median_turnover_krw")?),
        )?;
        table.set(&mut c, "close", Cell::opt_f64(opt_number(row, "close")?))?;
        table.set(
            &mut c,
            "months_accumulated",
            match row.get("months_accumulated") {
                None | Some(Value::Null) => Cell::Null,
                Some(value) => Cell::I32(
                    value
                        .as_i64()
                        .and_then(|n| i32::try_from(n).ok())
                        .ok_or_else(|| {
                            invalid(format!("core screen row {index}: months_accumulated"))
                        })?,
                ),
            },
        )?;
        table.set(&mut c, "flags", Cell::StrList(str_items(row, "flags")?))?;
        table.set(
            &mut c,
            "blank_reasons",
            Cell::StrList(str_items(row, "blank_reasons")?),
        )?;
        table.set(&mut c, "row_market", Cell::opt_str(opt_text(row, "market")))?;
        table.set(&mut c, "exchange", Cell::opt_str(opt_text(row, "exchange")))?;
        table.set(
            &mut c,
            "market_cap_usd",
            Cell::opt_f64(opt_number(row, "market_cap_usd")?),
        )?;
        table.set(
            &mut c,
            "median_dollar_volume_usd",
            Cell::opt_f64(opt_number(row, "median_dollar_volume_usd")?),
        )?;
        table.set(
            &mut c,
            "total_equity_asof",
            Cell::opt_str(opt_text(row, "total_equity_asof")),
        )?;
        table.set(
            &mut c,
            "shares_asof",
            Cell::opt_str(opt_text(row, "shares_asof")),
        )?;
        table.set(&mut c, "document_sha256", Cell::Str(sha.to_string()))?;
        cells.push(c);
    }
    table.batch(&cells)
}

fn number(value: Option<f64>) -> Value {
    value.map_or(Value::Null, |v| json!(v))
}

fn zip_map(names: Vec<String>, values: Vec<Option<f64>>) -> Value {
    Value::Object(
        names
            .into_iter()
            .zip(values)
            .map(|(name, value)| (name, number(value)))
            .collect(),
    )
}

/// One `core_screen_rows.v1` batch → `(rank, document row, digest)`.
fn read_rows(batch: &RecordBatch) -> Result<Vec<(i32, Value, String)>> {
    let s = |name: &str| column::<StringArray>(batch, name);
    let l = |name: &str| column::<ListArray>(batch, name);
    let f = |name: &str| column::<Float64Array>(batch, name);
    let rank = column::<Int32Array>(batch, "rank")?;
    let (symbol, name, board, sector, sector_code, basis) = (
        s("symbol")?,
        s("name")?,
        s("board")?,
        s("sector")?,
        s("sector_code")?,
        s("percentile_basis")?,
    );
    let group = column::<Int32Array>(batch, "sector_group_size")?;
    let score = f("composite_score")?;
    let (family_names, family_scores, axis_names, axis_pct, axis_values) = (
        l("family_names")?,
        l("family_scores")?,
        l("axis_names")?,
        l("axis_percentiles")?,
        l("axis_values")?,
    );
    let cap = column::<Int64Array>(batch, "market_cap_100m")?;
    let (turnover, close, usd_cap, dollar) = (
        f("median_turnover_krw")?,
        f("close")?,
        f("market_cap_usd")?,
        f("median_dollar_volume_usd")?,
    );
    let (close_date, fiscal) = (s("close_date")?, s("fiscal_period_end")?);
    let months = column::<Int32Array>(batch, "months_accumulated")?;
    let (flags, reasons) = (l("flags")?, l("blank_reasons")?);
    let (row_market, exchange, equity_asof, shares_asof, sha) = (
        s("row_market")?,
        s("exchange")?,
        s("total_equity_asof")?,
        s("shares_asof")?,
        s("document_sha256")?,
    );
    let mut out = Vec::with_capacity(batch.num_rows());
    for r in 0..batch.num_rows() {
        let axes = str_list(axis_names, r);
        let mut row = Map::new();
        row.insert("symbol".into(), json!(symbol.value(r)));
        row.insert("name".into(), json!(name.value(r)));
        row.insert("board".into(), json!(board.value(r)));
        row.insert("sector".into(), json!(sector.value(r)));
        row.insert("sector_code".into(), json!(sector_code.value(r)));
        row.insert("percentile_basis".into(), json!(basis.value(r)));
        row.insert("sector_group_size".into(), json!(group.value(r)));
        row.insert("composite_score".into(), json!(score.value(r)));
        row.insert(
            "family_scores".into(),
            zip_map(str_list(family_names, r), f64_list(family_scores, r)),
        );
        row.insert(
            "axis_percentiles".into(),
            zip_map(axes.clone(), f64_list(axis_pct, r)),
        );
        row.insert(
            "axis_values".into(),
            zip_map(axes, f64_list(axis_values, r)),
        );
        row.insert(
            "market_cap_100m".into(),
            opt_i64(cap, r).map_or(Value::Null, |v| json!(v)),
        );
        row.insert("median_turnover_krw".into(), number(opt_f64(turnover, r)));
        row.insert("close".into(), number(opt_f64(close, r)));
        row.insert("close_date".into(), json!(close_date.value(r)));
        row.insert("fiscal_period_end".into(), json!(fiscal.value(r)));
        row.insert(
            "months_accumulated".into(),
            opt_i32(months, r).map_or(Value::Null, |v| json!(v)),
        );
        row.insert("flags".into(), json!(str_list(flags, r)));
        row.insert("blank_reasons".into(), json!(str_list(reasons, r)));
        if let Some(value) = opt_str(row_market, r) {
            row.insert("market".into(), json!(value));
        }
        if let Some(value) = opt_str(exchange, r) {
            row.insert("exchange".into(), json!(value));
        }
        if let Some(value) = opt_f64(usd_cap, r) {
            row.insert("market_cap_usd".into(), json!(value));
        }
        if let Some(value) = opt_f64(dollar, r) {
            row.insert("median_dollar_volume_usd".into(), json!(value));
        }
        if let Some(value) = opt_str(equity_asof, r) {
            row.insert("total_equity_asof".into(), json!(value));
        }
        if let Some(value) = opt_str(shares_asof, r) {
            row.insert("shares_asof".into(), json!(value));
        }
        out.push((rank.value(r), Value::Object(row), sha.value(r).to_string()));
    }
    Ok(out)
}

/// What one [`put`] did.
#[derive(Clone, Debug, Default)]
pub struct PutOutcome {
    /// Market.
    pub market: String,
    /// Trading date, `YYYY-MM-DD`.
    pub trading_date: String,
    /// sha256 of the document bytes.
    pub document_sha256: String,
    /// Ranked rows written.
    pub rows: usize,
    /// Generation of the rows partition (`None` = it already held this document).
    pub rows_generation: Option<u64>,
    /// Generation of the head partition after the upsert.
    pub head_generation: Option<u64>,
    /// The session already held this exact document (nothing committed).
    pub unchanged: bool,
}

/// Replaces the rows partition with `batch` unless it already holds `sha` (under the partition
/// lock, read to commit). Returns the new generation, or `None` when nothing changed.
fn replace_rows(
    lake: &Path,
    partition: &str,
    batch: &RecordBatch,
    sha: &str,
    rows: usize,
    now_ns: i64,
) -> Result<Option<u64>> {
    let dir = layout::partition_dir(lake, ROWS_SPEC.dataset, partition)?;
    let lock = docstore::acquire(lake, &ROWS_SPEC, partition, &dir)?;
    let current = layout::read_current(&dir)?;
    if current.is_some() {
        let held = read_rows_partition(lake, partition)?;
        if held.len() == rows && held.iter().all(|(_, _, digest)| digest == sha) {
            drop(lock);
            return Ok(None);
        }
    }
    let revisions = vec![format!("{}:{sha}", ROWS_SPEC.dataset)];
    let request = CommitRequest {
        root: lake,
        dataset: ROWS_SPEC.dataset,
        partition,
        batches: std::slice::from_ref(batch),
        schema_version: ROWS_SPEC.version,
        key_columns: ROWS_SPEC.key_columns,
        expected_prev: current.unwrap_or(0),
        writer_id: WRITER_ID,
        source_revisions: &revisions,
        heartbeat_rows: Some(docstore::DOC_ROW_GROUP_ROWS * 64),
    };
    let manifest = commit_partition_locked(&request, FailPoint::None, &lock)?;
    drop(lock);
    // The generation just superseded stays until the next write (a reader may hold it).
    let pinned: Vec<u64> = current.into_iter().collect();
    let _ = gc(&GcRequest {
        root: lake,
        dataset: ROWS_SPEC.dataset,
        partition,
        grace_ns: DEFAULT_MIN_GRACE_NS,
        min_grace_ns: DEFAULT_MIN_GRACE_NS,
        quarantine_grace_ns: DEFAULT_MIN_GRACE_NS,
        now_ns,
        pinned: &pinned,
    });
    Ok(Some(manifest.generation()))
}

fn read_rows_partition(lake: &Path, partition: &str) -> Result<Vec<(i32, Value, String)>> {
    let dir = layout::partition_dir(lake, ROWS_SPEC.dataset, partition)?;
    if layout::read_current(&dir)?.is_none() {
        return Ok(Vec::new());
    }
    let outcome = stock_lake::reader::read_partition(
        lake,
        ROWS_SPEC.dataset,
        partition,
        stock_lake::reader::Verify::Sha256,
    )?;
    if !outcome.quarantined.is_empty() {
        return Err(crate::error::AnalysisError::Corrupt(format!(
            "{}/{partition} generation {} has files that do not verify",
            ROWS_SPEC.dataset, outcome.generation
        )));
    }
    let mut rows = Vec::new();
    for batch in &outcome.batches {
        rows.extend(read_rows(batch)?);
    }
    rows.sort_by_key(|(rank, _, _)| *rank);
    Ok(rows)
}

/// Stores one `core_screen.v1` document (`document` = the producer's JSON text) at `now_ns`.
pub fn put(lake: &Path, document: &str, now_ns: i64) -> Result<PutOutcome> {
    let parsed: Value = serde_json::from_str(document)
        .map_err(|error| invalid(format!("core screen: not JSON — {error}")))?;
    let doc = parsed
        .as_object()
        .ok_or_else(|| invalid("core screen: not a JSON object"))?;
    if text(doc, "schema")? != DOCUMENT_SCHEMA {
        return Err(invalid(format!(
            "core screen: schema is not {DOCUMENT_SCHEMA}"
        )));
    }
    let market = text(doc, "market")?.to_string();
    check_market(&market)?;
    let trading_date = text(doc, "trading_date")?.to_string();
    let day = parse_date(&trading_date)?;
    let window = doc
        .get("momentum_window")
        .and_then(Value::as_array)
        .filter(|w| w.len() == 2)
        .ok_or_else(|| invalid("core screen: momentum_window is not a pair"))?;
    let window_text = |i: usize| -> Result<String> {
        window[i]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| invalid("core screen: momentum_window holds a non-text item"))
    };
    let rows = doc
        .get("rows")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("core screen: rows is not a list"))?;
    let ranked = int32(doc, "ranked_count")?;
    if usize::try_from(ranked).ok() != Some(rows.len()) {
        return Err(invalid(format!(
            "core screen: ranked_count {ranked} but {} rows",
            rows.len()
        )));
    }
    let mut head_json = Map::new();
    for key in HEAD_JSON_KEYS {
        let value = doc
            .get(key)
            .ok_or_else(|| invalid(format!("core screen: {key} missing")))?;
        head_json.insert(key.to_string(), value.clone());
    }
    for key in HEAD_JSON_OPTIONAL {
        if let Some(value) = doc.get(key) {
            head_json.insert(key.to_string(), value.clone());
        }
    }
    let exclusions = doc
        .get("exclusions")
        .filter(|v| v.is_array())
        .ok_or_else(|| invalid("core screen: exclusions is not a list"))?;
    let sha = sha256_hex(document.as_bytes());
    let batch = rows_batch(&market, day, rows, &sha)?;
    let rows_generation = replace_rows(
        lake,
        &rows_partition(&market, &trading_date),
        &batch,
        &sha,
        rows.len(),
        now_ns,
    )?;
    let head = HeadRow {
        market: market.clone(),
        trading_date: day,
        generated_at_utc: text(doc, "generated_at_utc")?.to_string(),
        price_asof: text(doc, "price_asof")?.to_string(),
        value_asof: text(doc, "value_asof")?.to_string(),
        sector_asof: text(doc, "sector_asof")?.to_string(),
        momentum_start: window_text(0)?,
        momentum_end: window_text(1)?,
        universe_count: int32(doc, "universe_count")?,
        ranked_count: ranked,
        top_n: int32(doc, "top_n")?,
        head_json: serde_json::to_string(&Value::Object(head_json))
            .map_err(|error| invalid(error.to_string()))?,
        exclusions_json: serde_json::to_string(exclusions)
            .map_err(|error| invalid(error.to_string()))?,
        document_sha256: sha.clone(),
        written_at_ns: now_ns,
    };
    let outcome = docstore::upsert(
        lake,
        &HEAD_SPEC,
        &head_partition(&market, &trading_date),
        vec![head],
        now_ns,
    )?;
    Ok(PutOutcome {
        market,
        trading_date,
        document_sha256: sha,
        rows: rows.len(),
        unchanged: rows_generation.is_none() && outcome.added == 0 && outcome.replaced == 0,
        rows_generation,
        head_generation: outcome.generation,
    })
}

/// The committed head partitions of `market`, ascending (`market=<M>/date=<D>`).
fn head_partitions(lake: &Path, market: &str) -> Result<Vec<String>> {
    check_market(market)?;
    docstore::child_partitions(lake, &HEAD_SPEC, &format!("market={market}"))
}

/// The trading dates (`YYYY-MM-DD`, ascending) whose screen of `market` is stored — the committed
/// head partitions (no file is read).
pub fn dates(lake: &Path, market: &str) -> Result<Vec<String>> {
    let prefix = format!("market={market}/date=");
    head_partitions(lake, market)?
        .into_iter()
        .map(|partition| {
            partition
                .strip_prefix(&prefix)
                .filter(|day| parse_date(day).is_ok())
                .map(str::to_string)
                .ok_or_else(|| invalid(format!("core screen: unexpected partition {partition:?}")))
        })
        .collect()
}

fn document(lake: &Path, head: &HeadRow) -> Result<Value> {
    let label = date_label(head.trading_date);
    let rows = read_rows_partition(lake, &rows_partition(&head.market, &label))?;
    if usize::try_from(head.ranked_count).ok() != Some(rows.len())
        || rows.iter().any(|(_, _, sha)| *sha != head.document_sha256)
    {
        return Err(crate::error::AnalysisError::Corrupt(format!(
            "core screen {} {label}: the rows partition does not hold the head's document \
             (a screen whose second commit did not land)",
            head.market
        )));
    }
    let head_json: Map<String, Value> = serde_json::from_str(&head.head_json)
        .map_err(|error| invalid(format!("core screen head_json: {error}")))?;
    let exclusions: Value = serde_json::from_str(&head.exclusions_json)
        .map_err(|error| invalid(format!("core screen exclusions_json: {error}")))?;
    let mut doc = Map::new();
    doc.insert("schema".into(), json!(DOCUMENT_SCHEMA));
    doc.insert("market".into(), json!(head.market));
    doc.insert("trading_date".into(), json!(label));
    doc.insert("generated_at_utc".into(), json!(head.generated_at_utc));
    doc.insert("price_asof".into(), json!(head.price_asof));
    doc.insert("value_asof".into(), json!(head.value_asof));
    doc.insert("sector_asof".into(), json!(head.sector_asof));
    doc.insert(
        "momentum_window".into(),
        json!([head.momentum_start, head.momentum_end]),
    );
    for (key, value) in head_json {
        doc.insert(key, value);
    }
    doc.insert("universe_count".into(), json!(head.universe_count));
    doc.insert("ranked_count".into(), json!(head.ranked_count));
    doc.insert("top_n".into(), json!(head.top_n));
    doc.insert(
        "rows".into(),
        Value::Array(rows.into_iter().map(|(_, row, _)| row).collect()),
    );
    doc.insert("exclusions".into(), exclusions);
    Ok(Value::Object(doc))
}

/// The stored screen of `market` on `trading_date` (`YYYY-MM-DD`), `None` when none is stored.
pub fn get(lake: &Path, market: &str, trading_date: &str) -> Result<Option<Value>> {
    let day = parse_date(trading_date)?;
    check_market(market)?;
    let (_, rows) =
        docstore::read::<HeadRow>(lake, &HEAD_SPEC, &head_partition(market, trading_date))?;
    match rows.into_iter().find(|row| row.trading_date == day) {
        Some(head) => document(lake, &head).map(Some),
        None => Ok(None),
    }
}

/// The newest stored screen of `market` and its trading date.
pub fn latest(lake: &Path, market: &str) -> Result<Option<(String, Value)>> {
    let Some(day) = dates(lake, market)?.pop() else {
        return Ok(None);
    };
    Ok(get(lake, market, &day)?.map(|doc| (day, doc)))
}

/// A cheap change key of `market`'s stored screens: the newest head partition and its committed
/// generation (`None` when nothing is stored) — a reader re-reads only when it moved.
pub fn latest_key(lake: &Path, market: &str) -> Result<Option<(String, u64)>> {
    check_market(market)?;
    let partitions = head_partitions(lake, market)?;
    let Some(newest) = partitions.last() else {
        return Ok(None);
    };
    let dir = layout::partition_dir(lake, HEAD_SPEC.dataset, newest)?;
    Ok(layout::read_current(&dir)?.map(|generation| (newest.clone(), generation)))
}
