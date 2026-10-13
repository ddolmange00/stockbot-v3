//! `stockcore` bars-ingest bindings — `stock_data::bars_ingest` (row ticks, snapshot merge, lineage
//! markers, the commit plan, KIS 1-minute assembly) and `stock_data::kr_derive` (KOSPI 52-week
//! highs/lows, fear & greed) exposed to the collectors (STR-25 S6).
//!
//! No rule lives here: the computation is the crate's; this module converts values. The Python
//! side keeps the source calls, the source-text parse and the exchange calendar, and hands over
//! exact decimals as their `str()`.
//!
//! Errors keep the Python originals' four classes apart: every kernel failure is a `ValueError`
//! whose `args` are `(kind, message)` — `kind` ∈ `NormalizeError`, `BarConflictError`,
//! `RuntimeError`, `InvalidOperation` — and the Python wrapper (`normalize/bars.py`
//! `_kernel_error`) re-raises it as that class with that message. Lake I/O failures are
//! `RuntimeError` as in `lake_io`.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use arrow::array::{Array, Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array};
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyTuple};

use stock_data::bars_ingest::decimal::Dec;
use stock_data::bars_ingest::markers;
use stock_data::bars_ingest::merge::{BarRecord, MergedRow, RowSlot, merge_with_committed};
use stock_data::bars_ingest::minute::{MinuteFields, MinuteRecord, TurnoverMode, minute_day};
use stock_data::bars_ingest::rows::{TurnoverIn, bar_ticks};
use stock_data::bars_ingest::scan;
use stock_data::bars_ingest::snapshot::{
    CommittedGeneration, Snapshot, SnapshotRequest, plan_snapshot,
};
use stock_data::bars_ingest::{BARS_COLUMNS, IngestError};
use stock_data::kr_derive::{fear_greed, highs_lows};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake as domain_lake;
use stock_domain::market::MarketId;
use stock_lake::d1_session::{SessionReport, read_d1_partition};
use stock_lake::error::LakeError;
use stock_lake::layout;
use stock_lake::reader::Verify;

pub(crate) const DATASET: &str = "bars";

pub(crate) fn kernel_err(err: IngestError) -> PyErr {
    let (kind, message) = match err {
        IngestError::Normalize(m) => ("NormalizeError", m),
        IngestError::Conflict(m) => ("BarConflictError", m),
        IngestError::Runtime(m) => ("RuntimeError", m),
        IngestError::InvalidOperation => ("InvalidOperation", String::new()),
    };
    PyValueError::new_err((kind, message))
}

pub(crate) fn lake_err(err: LakeError) -> PyErr {
    PyRuntimeError::new_err(err.to_string())
}

fn decimal(text: &str) -> PyResult<Dec> {
    Dec::parse(text).map_err(|err| PyValueError::new_err(("NormalizeError", err.to_string())))
}

// ── rows ───────────────────────────────────────────────────────────────────

/// `bars_row`'s numbers: `(ticks [open, high, low, close], price_scale, turnover ticks)`.
///
/// `prices` = the four values' `str(Decimal)`; `turnover` = a decimal turnover's `str(Decimal)`
/// (it takes part in the scale) or `None` (an integer turnover is the caller's as it is).
#[pyfunction]
#[pyo3(signature = (instrument_id, prices, turnover=None))]
fn bars_ticks(
    instrument_id: &str,
    prices: Vec<String>,
    turnover: Option<String>,
) -> PyResult<(Vec<i128>, i32, Option<i128>)> {
    let [open, high, low, close]: [String; 4] = prices.try_into().map_err(|_| {
        PyValueError::new_err((
            "NormalizeError",
            format!("{instrument_id}: 가격 4개가 아니다"),
        ))
    })?;
    let prices = [
        decimal(&open)?,
        decimal(&high)?,
        decimal(&low)?,
        decimal(&close)?,
    ];
    let turnover = match turnover {
        None => TurnoverIn::None,
        Some(text) => TurnoverIn::Decimal(decimal(&text)?),
    };
    let ticks = bar_ticks(instrument_id, &prices, &turnover).map_err(kernel_err)?;
    Ok((ticks.prices.to_vec(), ticks.price_scale, ticks.turnover))
}

// ── dict rows ↔ records ────────────────────────────────────────────────────

fn row_type_err(what: &str, key: &str, detail: &str) -> PyErr {
    PyValueError::new_err(("NormalizeError", format!("{what}: {key} {detail}")))
}

fn need<'py>(row: &Bound<'py, PyDict>, key: &str) -> PyResult<Bound<'py, PyAny>> {
    row.get_item(key)?
        .ok_or_else(|| PyValueError::new_err(("NormalizeError", format!("{key} 키 누락"))))
}

fn int_of(row: &Bound<'_, PyDict>, what: &str, key: &str) -> PyResult<i64> {
    need(row, key)?
        .extract::<i64>()
        .map_err(|_| row_type_err(what, key, "가 정수가 아니다"))
}

fn text_of(row: &Bound<'_, PyDict>, what: &str, key: &str) -> PyResult<String> {
    need(row, key)?
        .extract::<String>()
        .map_err(|_| row_type_err(what, key, "가 문자열이 아니다"))
}

/// A row dict → a record, or the column-set mismatch Python reports for it.
fn slot_of(value: &Bound<'_, PyAny>, what: &str) -> PyResult<RowSlot> {
    let row = value.cast::<PyDict>().map_err(|_| {
        PyValueError::new_err(("NormalizeError", format!("{what} 가 dict 가 아니다")))
    })?;
    let mut keys: Vec<String> = Vec::with_capacity(row.len());
    for key in row.keys() {
        keys.push(key.extract::<String>().map_err(|_| {
            PyValueError::new_err(("NormalizeError", format!("{what} 의 키가 문자열이 아니다")))
        })?);
    }
    let present: HashSet<&str> = keys.iter().map(String::as_str).collect();
    if present.len() != BARS_COLUMNS.len() || !BARS_COLUMNS.iter().all(|c| present.contains(c)) {
        let mut missing: Vec<String> = BARS_COLUMNS
            .iter()
            .filter(|c| !present.contains(**c))
            .map(|c| (*c).to_string())
            .collect();
        missing.sort();
        let mut extra: Vec<String> = keys
            .iter()
            .filter(|k| !BARS_COLUMNS.contains(&k.as_str()))
            .cloned()
            .collect();
        extra.sort();
        let bar = match (
            row.get_item("instrument_id")?
                .and_then(|v| v.extract::<String>().ok()),
            row.get_item("ts_ns")?.and_then(|v| v.extract::<i64>().ok()),
        ) {
            (Some(instrument), Some(ts)) => Some((instrument, ts)),
            _ => None,
        };
        return Ok(RowSlot::Malformed {
            missing,
            extra,
            bar,
        });
    }
    let turnover = match row.get_item("turnover")? {
        Some(v) if v.is_none() => None,
        Some(v) => Some(
            v.extract::<i64>()
                .map_err(|_| row_type_err(what, "turnover", "가 정수가 아니다"))?,
        ),
        None => None,
    };
    Ok(RowSlot::Row(BarRecord {
        instrument_id: text_of(row, what, "instrument_id")?,
        market: text_of(row, what, "market")?,
        ts_ns: int_of(row, what, "ts_ns")?,
        open: int_of(row, what, "open")?,
        high: int_of(row, what, "high")?,
        low: int_of(row, what, "low")?,
        close: int_of(row, what, "close")?,
        price_scale: i32::try_from(int_of(row, what, "price_scale")?)
            .map_err(|_| row_type_err(what, "price_scale", "범위 밖"))?,
        volume: int_of(row, what, "volume")?,
        turnover,
        pit_available_at_ns: int_of(row, what, "pit_available_at_ns")?,
        quality: text_of(row, what, "quality")?,
        source_id: text_of(row, what, "source_id")?,
        revision: int_of(row, what, "revision")?,
    }))
}

fn slots_of<'py>(
    rows: &Bound<'py, PyAny>,
    label: impl Fn(usize) -> String,
) -> PyResult<(Vec<Bound<'py, PyAny>>, Vec<RowSlot>)> {
    let mut objects = Vec::new();
    let mut slots = Vec::new();
    for (index, value) in rows.try_iter()?.enumerate() {
        let value = value?;
        slots.push(slot_of(&value, &label(index))?);
        objects.push(value);
    }
    Ok((objects, slots))
}

fn record_dict<'py>(py: Python<'py>, r: &BarRecord) -> PyResult<Bound<'py, PyDict>> {
    let row = PyDict::new(py);
    row.set_item("instrument_id", &r.instrument_id)?;
    row.set_item("market", &r.market)?;
    row.set_item("ts_ns", r.ts_ns)?;
    row.set_item("open", r.open)?;
    row.set_item("high", r.high)?;
    row.set_item("low", r.low)?;
    row.set_item("close", r.close)?;
    row.set_item("price_scale", r.price_scale)?;
    row.set_item("volume", r.volume)?;
    row.set_item("turnover", r.turnover)?;
    row.set_item("pit_available_at_ns", r.pit_available_at_ns)?;
    row.set_item("quality", &r.quality)?;
    row.set_item("source_id", &r.source_id)?;
    row.set_item("revision", r.revision)?;
    Ok(row)
}

/// The caller's own row object, copied (`dict(row)`), or a record rebuilt as a dict.
enum Source<'a, 'py> {
    Objects(&'a [Bound<'py, PyAny>]),
    Records(&'a [RowSlot]),
}

fn merged_rows<'py>(
    py: Python<'py>,
    rows: &[MergedRow],
    committed: Source<'_, 'py>,
    fetched: &[Bound<'py, PyAny>],
) -> PyResult<Bound<'py, PyList>> {
    let copy = |value: &Bound<'py, PyAny>| -> PyResult<Bound<'py, PyDict>> {
        value.cast::<PyDict>()?.copy()
    };
    let out = PyList::empty(py);
    for row in rows {
        let dict = match row {
            MergedRow::Committed(i) => match &committed {
                Source::Objects(objects) => copy(&objects[*i])?,
                Source::Records(slots) => match &slots[*i] {
                    RowSlot::Row(record) => record_dict(py, record)?,
                    RowSlot::Malformed { .. } => {
                        return Err(PyRuntimeError::new_err("malformed committed row merged"));
                    }
                },
            },
            MergedRow::Fetched(i) => copy(&fetched[*i])?,
            MergedRow::Corrected {
                fetched: i,
                revision,
            } => {
                let dict = copy(&fetched[*i])?;
                dict.set_item("revision", *revision)?;
                dict
            }
        };
        out.append(dict)?;
    }
    Ok(out)
}

/// `merge_with_committed(committed, fetched)` → `{"rows", "carried_pit_rows", "added_rows",
/// "revised"}`. The rows are copies of the callers' dicts (a correction with its new revision).
#[pyfunction]
fn bars_merge<'py>(
    py: Python<'py>,
    committed: &Bound<'py, PyAny>,
    fetched: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyDict>> {
    let (committed_objects, committed_slots) = slots_of(committed, |i| format!("커밋된 행[{i}]"))?;
    let (fetched_objects, fetched_slots) = slots_of(fetched, |i| format!("rows[{i}]"))?;
    let merged = merge_with_committed(&committed_slots, &fetched_slots).map_err(kernel_err)?;
    let out = PyDict::new(py);
    out.set_item(
        "rows",
        merged_rows(
            py,
            &merged.rows,
            Source::Objects(&committed_objects),
            &fetched_objects,
        )?,
    )?;
    out.set_item("carried_pit_rows", merged.carried_pit_rows)?;
    out.set_item("added_rows", merged.added_rows)?;
    out.set_item("revised", merged.revised)?;
    Ok(out)
}

// ── lineage markers ─────────────────────────────────────────────────────────

/// `coverage:<tf>:<date>:<source_id>:<scope>`.
#[pyfunction]
fn bars_coverage_marker(timeframe: &str, date_iso: &str, source_id: &str, scope: &str) -> String {
    markers::coverage_marker(timeframe, date_iso, source_id, scope)
}

/// `LISTED:<n>:<sha16>` of a symbol list (order and repetition do not matter).
#[pyfunction]
fn bars_listed_scope(symbols: Vec<String>) -> String {
    markers::listed_scope(&symbols)
}

/// `bar-status:<tf>:<date>:<status>:<instrument_id>`.
#[pyfunction]
fn bars_status_marker(
    timeframe: &str,
    date_iso: &str,
    instrument_id: &str,
    status: &str,
) -> PyResult<String> {
    markers::bar_status_marker(timeframe, date_iso, instrument_id, status).map_err(kernel_err)
}

type CoverageOut = Vec<(String, String, Vec<(String, String)>)>;
type StatusesOut = Vec<(String, String, String, String)>;

/// Lineage → `(coverage [(tf, date, [(source_id, scope)])], statuses [(tf, date, instrument,
/// status)])`, both in first-seen order.
#[pyfunction]
fn bars_coverage_of(source_revisions: Vec<String>) -> PyResult<(CoverageOut, StatusesOut)> {
    let parsed = markers::bar_coverage_of(&source_revisions).map_err(kernel_err)?;
    Ok((
        parsed
            .coverage
            .into_iter()
            .map(|((tf, day), sources)| (tf, day, sources))
            .collect(),
        parsed
            .statuses
            .into_iter()
            .map(|((tf, day, instrument), status)| (tf, day, instrument, status))
            .collect(),
    ))
}

/// The id notation a lineage declares (`None` = no `id-scheme:` entry; several = joined by
/// `" + "`).
#[pyfunction]
fn bars_id_scheme_of(source_revisions: Vec<String>) -> Option<String> {
    stock_data::bars_ingest::snapshot::id_scheme_of(&source_revisions)
}

// ── the lake read ──────────────────────────────────────────────────────────

fn column<'a>(batch: &'a RecordBatch, name: &str) -> PyResult<&'a dyn Array> {
    batch
        .column_by_name(name)
        .map(|c| c.as_ref())
        .ok_or_else(|| PyRuntimeError::new_err(format!("bars 배치에 {name} 열이 없다")))
}

pub(crate) fn typed<'a, T: 'static>(batch: &'a RecordBatch, name: &str) -> PyResult<&'a T> {
    column(batch, name)?
        .as_any()
        .downcast_ref::<T>()
        .ok_or_else(|| PyRuntimeError::new_err(format!("{name} 열의 형식이 bars 계약과 다르다")))
}

fn not_null(array: &dyn Array, name: &str, index: usize) -> PyResult<()> {
    if array.is_null(index) {
        return Err(PyRuntimeError::new_err(format!(
            "{name}[{index}] 가 null 이다 — bars 스키마에서 비-nullable 열이다"
        )));
    }
    Ok(())
}

/// Record batches → slots (a `bars.v2` row carries `ingested_at_ns`, which the merge reports as
/// an extra column, as it does for the dict the Python reader returns).
fn slots_of_batches(batches: &[RecordBatch]) -> PyResult<Vec<RowSlot>> {
    let mut out = Vec::new();
    for batch in batches {
        let schema = batch.schema();
        let mut extra: Vec<String> = schema
            .fields()
            .iter()
            .map(|f| f.name().clone())
            .filter(|n| !BARS_COLUMNS.contains(&n.as_str()))
            .collect();
        extra.sort();
        let instrument = typed::<StringArray>(batch, "instrument_id")?;
        let market = typed::<StringArray>(batch, "market")?;
        let quality = typed::<StringArray>(batch, "quality")?;
        let source = typed::<StringArray>(batch, "source_id")?;
        let ts = typed::<Int64Array>(batch, "ts_ns")?;
        let open = typed::<Int64Array>(batch, "open")?;
        let high = typed::<Int64Array>(batch, "high")?;
        let low = typed::<Int64Array>(batch, "low")?;
        let close = typed::<Int64Array>(batch, "close")?;
        let volume = typed::<Int64Array>(batch, "volume")?;
        let turnover = typed::<Int64Array>(batch, "turnover")?;
        let pit = typed::<Int64Array>(batch, "pit_available_at_ns")?;
        let scale = typed::<UInt8Array>(batch, "price_scale")?;
        let revision = typed::<UInt32Array>(batch, "revision")?;
        for i in 0..batch.num_rows() {
            for (name, array) in [
                ("instrument_id", instrument as &dyn Array),
                ("market", market),
                ("quality", quality),
                ("source_id", source),
                ("ts_ns", ts),
                ("open", open),
                ("high", high),
                ("low", low),
                ("close", close),
                ("volume", volume),
                ("pit_available_at_ns", pit),
                ("price_scale", scale),
                ("revision", revision),
            ] {
                not_null(array, name, i)?;
            }
            if !extra.is_empty() {
                out.push(RowSlot::Malformed {
                    missing: Vec::new(),
                    extra: extra.clone(),
                    bar: Some((instrument.value(i).to_string(), ts.value(i))),
                });
                continue;
            }
            out.push(RowSlot::Row(BarRecord {
                instrument_id: instrument.value(i).to_string(),
                market: market.value(i).to_string(),
                ts_ns: ts.value(i),
                open: open.value(i),
                high: high.value(i),
                low: low.value(i),
                close: close.value(i),
                price_scale: i32::from(scale.value(i)),
                volume: volume.value(i),
                turnover: (!turnover.is_null(i)).then(|| turnover.value(i)),
                pit_available_at_ns: pit.value(i),
                quality: quality.value(i).to_string(),
                source_id: source.value(i).to_string(),
                revision: i64::from(revision.value(i)),
            }));
        }
    }
    Ok(out)
}

pub(crate) fn bars_partition_of(
    market: MarketId,
    timeframe: Timeframe,
    date_iso: &str,
) -> PyResult<String> {
    let domain = domain_lake::bars_partition(market, timeframe, date_iso)
        .map_err(|err| PyValueError::new_err(err.to_string()))?;
    layout::from_domain_partition(DATASET, &domain).map_err(lake_err)
}

/// `(dataset, partition)` of one market-day's bars: the regular `bars` partition, or with
/// `extended` the extended-session `bars_ext` one (`stock_domain::lake::bars_ext_partition`).
pub(crate) fn bars_dataset_partition_of(
    market: MarketId,
    timeframe: Timeframe,
    date_iso: &str,
    extended: bool,
) -> PyResult<(&'static str, String)> {
    if !extended {
        return Ok((DATASET, bars_partition_of(market, timeframe, date_iso)?));
    }
    let domain = domain_lake::bars_ext_partition(market, timeframe, date_iso)
        .map_err(|err| PyValueError::new_err(err.to_string()))?;
    let dataset = stock_lake::schema::BARS_EXT_DATASET;
    Ok((
        dataset,
        layout::from_domain_partition(dataset, &domain).map_err(lake_err)?,
    ))
}

pub(crate) struct ReadBack {
    pub(crate) generation: u64,
    pub(crate) batches: Vec<RecordBatch>,
    pub(crate) quarantined: Vec<(String, String)>,
    pub(crate) source_revisions: Vec<String>,
}

/// `lake_read_bars` without the dicts: the committed generation's batches and lineage — every
/// committed row, as a writer's snapshot must carry them. A reader of a `D1` partition reads
/// [`read_d1_view`] instead.
pub(crate) fn read_partition(py: Python<'_>, root: &Path, partition: &str) -> PyResult<ReadBack> {
    read_partition_in(py, root, DATASET, partition)
}

/// [`read_partition`] of a partition of `dataset` (`bars` or `bars_ext`).
pub(crate) fn read_partition_in(
    py: Python<'_>,
    root: &Path,
    dataset: &str,
    partition: &str,
) -> PyResult<ReadBack> {
    py.detach(|| {
        let outcome = stock_lake::read_partition(root, dataset, partition, Verify::Sha256)?;
        read_back(root, dataset, partition, outcome)
    })
    .map_err(lake_err)
}

fn read_back(
    root: &Path,
    dataset: &str,
    partition: &str,
    outcome: stock_lake::ReadOutcome,
) -> Result<ReadBack, LakeError> {
    let manifest =
        stock_lake::reader::read_manifest_at(root, dataset, partition, outcome.generation)?;
    Ok(ReadBack {
        generation: outcome.generation,
        quarantined: outcome
            .quarantined
            .iter()
            .map(|q| (q.path.to_string(), q.reason.to_string()))
            .collect(),
        batches: outcome.batches,
        source_revisions: manifest.source_revisions().to_vec(),
    })
}

/// A `D1` partition as a reader sees it: one bar per instrument and session date
/// (`stock_lake::d1_session` — the exchange print over migrated history, two disagreeing prints
/// of a session = no bar), split sessions resolved from what was known at `as_of` (`None` = every
/// committed row). What the rule dropped comes back beside the read.
pub(crate) fn read_d1_view(
    py: Python<'_>,
    root: &Path,
    partition: &str,
    as_of: Option<i64>,
) -> PyResult<(ReadBack, SessionReport)> {
    py.detach(|| {
        let read = read_d1_partition(root, DATASET, partition, Verify::Sha256, as_of)?;
        Ok::<_, LakeError>((
            read_back(root, DATASET, partition, read.outcome)?,
            read.sessions,
        ))
    })
    .map_err(lake_err)
}

/// `{"rule", "split_sessions", "migrated_dropped", "agreeing_dropped", "later_dropped",
/// "rows_dropped", "unknown": [{"instrument_id", "day": "YYYY-MM-DD", "reason"}],
/// "no_trade_sessions", "no_trade_rows", "no_trade_by_day": {"YYYY-MM-DD": sessions},
/// "no_trade": [(instrument_id, "YYYY-MM-DD")], "superseded_gap_sessions", "superseded_gap_rows",
/// "superseded_gaps": [(instrument_id, "YYYY-MM-DD")]}` — what the one-bar-per-session rule did
/// to a read (`no_trade_*` = rule 6: sessions nothing traded in, known session facts — a coverage
/// reader counts them as no-trade, not as gaps; `superseded_gap*` = rule 7: a corrected lane's
/// sessions the raw source left missing — unknown, a coverage reader counts them as gaps).
pub(crate) fn sessions_dict<'py>(
    py: Python<'py>,
    report: &SessionReport,
) -> PyResult<Bound<'py, PyDict>> {
    let out = PyDict::new(py);
    out.set_item("rule", stock_lake::d1_session::D1_SESSION_RULE)?;
    out.set_item("split_sessions", report.split_sessions)?;
    out.set_item("migrated_dropped", report.migrated_dropped)?;
    out.set_item("agreeing_dropped", report.agreeing_dropped)?;
    out.set_item("later_dropped", report.later_dropped)?;
    out.set_item("rows_dropped", report.rows_dropped)?;
    let unknown = PyList::empty(py);
    for session in &report.unknown {
        let item = PyDict::new(py);
        item.set_item("instrument_id", &session.instrument_id)?;
        item.set_item("day", stock_lake::d1_session::day_label(session.day))?;
        item.set_item("reason", &session.reason)?;
        unknown.append(item)?;
    }
    out.set_item("unknown", unknown)?;
    out.set_item("no_trade_sessions", report.no_trade.len())?;
    out.set_item("no_trade_rows", report.no_trade_rows)?;
    let mut by_day: std::collections::BTreeMap<i64, usize> = std::collections::BTreeMap::new();
    for session in &report.no_trade {
        *by_day.entry(session.day).or_insert(0) += 1;
    }
    let days = PyDict::new(py);
    for (day, n) in by_day {
        days.set_item(stock_lake::d1_session::day_label(day), n)?;
    }
    out.set_item("no_trade_by_day", days)?;
    let sessions = PyList::empty(py);
    for session in &report.no_trade {
        sessions.append((
            session.instrument_id.as_str(),
            stock_lake::d1_session::day_label(session.day),
        ))?;
    }
    out.set_item("no_trade", sessions)?;
    out.set_item("superseded_gap_sessions", report.superseded_gaps.len())?;
    out.set_item("superseded_gap_rows", report.superseded_gap_rows)?;
    let gaps = PyList::empty(py);
    for gap in &report.superseded_gaps {
        gaps.append((
            gap.instrument_id.as_str(),
            stock_lake::d1_session::day_label(gap.day),
        ))?;
    }
    out.set_item("superseded_gaps", gaps)?;
    Ok(out)
}

/// The committed generation of one `bars` partition, or `None` when nothing is committed.
pub(crate) fn read_optional(
    py: Python<'_>,
    root: &str,
    market: &str,
    timeframe: &str,
    date_iso: &str,
) -> PyResult<Option<(String, ReadBack)>> {
    read_optional_in(py, root, market, timeframe, date_iso, false)
}

/// [`read_optional`] of the regular (`extended = false`) or extended-session partition.
pub(crate) fn read_optional_in(
    py: Python<'_>,
    root: &str,
    market: &str,
    timeframe: &str,
    date_iso: &str,
    extended: bool,
) -> PyResult<Option<(String, ReadBack)>> {
    let market_id =
        MarketId::from_code(market).map_err(|err| PyValueError::new_err(err.to_string()))?;
    let tf =
        Timeframe::from_code(timeframe).map_err(|err| PyValueError::new_err(err.to_string()))?;
    let (dataset, partition) = bars_dataset_partition_of(market_id, tf, date_iso, extended)?;
    let root = Path::new(root);
    let dir = layout::partition_dir(root, dataset, &partition).map_err(lake_err)?;
    if py
        .detach(|| layout::read_current(&dir))
        .map_err(lake_err)?
        .is_none()
    {
        return Ok(None);
    }
    let read = read_partition_in(py, root, dataset, &partition)?;
    Ok(Some((partition, read)))
}

/// `[{'path': …, 'reason': …}]` — the Python repr of a read's quarantine list.
fn quarantine_repr(quarantined: &[(String, String)]) -> String {
    let items: Vec<String> = quarantined
        .iter()
        .map(|(path, reason)| {
            format!(
                "{{'path': {}, 'reason': {}}}",
                stock_data::bars_ingest::pyrepr::str_repr(path),
                stock_data::bars_ingest::pyrepr::str_repr(reason)
            )
        })
        .collect();
    format!("[{}]", items.join(", "))
}

fn refuse_quarantine(partition: &str, read: &ReadBack) -> PyResult<()> {
    if read.quarantined.is_empty() {
        return Ok(());
    }
    Err(PyValueError::new_err((
        "RuntimeError",
        format!(
            "{partition} 에 격리된 파일이 있다: {}",
            quarantine_repr(&read.quarantined)
        ),
    )))
}

fn scan_rows(batches: &[RecordBatch]) -> PyResult<Vec<scan::ScanRow<'_>>> {
    let mut out = Vec::new();
    for batch in batches {
        let instrument = typed::<StringArray>(batch, "instrument_id")?;
        let quality = typed::<StringArray>(batch, "quality")?;
        let source = typed::<StringArray>(batch, "source_id")?;
        let ts = typed::<Int64Array>(batch, "ts_ns")?;
        let turnover = typed::<Int64Array>(batch, "turnover")?;
        let scale = typed::<UInt8Array>(batch, "price_scale")?;
        let revision = typed::<UInt32Array>(batch, "revision")?;
        for i in 0..batch.num_rows() {
            out.push(scan::ScanRow {
                instrument_id: instrument.value(i),
                ts_ns: ts.value(i),
                price_scale: i64::from(scale.value(i)),
                turnover: (!turnover.is_null(i)).then(|| turnover.value(i)),
                quality: quality.value(i),
                source_id: source.value(i),
                revision: i64::from(revision.value(i)),
            });
        }
    }
    Ok(out)
}

/// `top_turnover`'s scan of one partition: the turnover ranking of its last session at or before
/// `limit_ns` (`[(symbol, turnover)]`, highest first), or `None` (nothing committed, or no session
/// at or before `limit_ns`). Quarantined files are not consulted, as before.
#[pyfunction]
fn bars_turnover_ranking(
    py: Python<'_>,
    root: &str,
    market: &str,
    timeframe: &str,
    date_iso: &str,
    limit_ns: i64,
) -> PyResult<Option<Vec<(String, f64)>>> {
    let Some((_, read)) = read_optional(py, root, market, timeframe, date_iso)? else {
        return Ok(None);
    };
    Ok(scan::turnover_ranking(&scan_rows(&read.batches)?, limit_ns))
}

/// One instrument's raw daily reference in `bars_day_refs`: `(close, high, low, price_scale)`.
type DayRef = (i64, i64, i64, u8);

/// One day's raw daily references of a `D1` partition: instrument → `(close, high, low,
/// price_scale)` of the highest-revision row whose `source_id` is one of `sources` and whose
/// `ts_ns` lies in `[start_ns, end_ns)` (the caller's local day). Empty when nothing is committed;
/// a quarantined file's rows are not there (as `lake_read_bars` returns them). Replaces reading
/// the whole month partition into Python dicts (`backfill_minute_bars.raw_daily_refs`, lead 46
/// 2026-10-13 memory inventory #2).
#[pyfunction]
#[pyo3(signature = (root, market, timeframe, date_iso, sources, start_ns, end_ns))]
#[allow(clippy::too_many_arguments)]
fn bars_day_refs(
    py: Python<'_>,
    root: &str,
    market: &str,
    timeframe: &str,
    date_iso: &str,
    sources: Vec<String>,
    start_ns: i64,
    end_ns: i64,
) -> PyResult<std::collections::HashMap<String, DayRef>> {
    let Some((_, read)) = read_optional(py, root, market, timeframe, date_iso)? else {
        return Ok(std::collections::HashMap::new());
    };
    let wanted: HashSet<&str> = sources.iter().map(String::as_str).collect();
    let mut best: std::collections::HashMap<String, (u32, DayRef)> =
        std::collections::HashMap::new();
    for batch in &read.batches {
        let instrument = typed::<StringArray>(batch, "instrument_id")?;
        let source = typed::<StringArray>(batch, "source_id")?;
        let ts = typed::<Int64Array>(batch, "ts_ns")?;
        let close = typed::<Int64Array>(batch, "close")?;
        let high = typed::<Int64Array>(batch, "high")?;
        let low = typed::<Int64Array>(batch, "low")?;
        let scale = typed::<UInt8Array>(batch, "price_scale")?;
        let revision = typed::<UInt32Array>(batch, "revision")?;
        for i in 0..batch.num_rows() {
            if !wanted.contains(source.value(i)) || !(start_ns..end_ns).contains(&ts.value(i)) {
                continue;
            }
            let row = (close.value(i), high.value(i), low.value(i), scale.value(i));
            // The highest revision wins; of equal revisions the later row (as the Python loop's `>=`).
            match best.get_mut(instrument.value(i)) {
                Some(held) if revision.value(i) < held.0 => {}
                Some(held) => *held = (revision.value(i), row),
                None => {
                    best.insert(instrument.value(i).to_owned(), (revision.value(i), row));
                }
            }
        }
    }
    Ok(best.into_iter().map(|(k, (_, v))| (k, v)).collect())
}

/// The instruments with a row in one partition (empty when nothing is committed); a quarantined
/// file is an error.
///
/// `extended` reads the extended-session (`bars_ext`) partition instead of `bars`;
/// `with_no_trade` adds the instruments the generation's lineage states `NO_TRADE` for that
/// timeframe and date (`bar-status:` — fetched whole, nothing printed): a writer that resumes
/// from the lake counts those as done, not as missing.
#[pyfunction]
#[pyo3(signature = (root, market, timeframe, date_iso, *, extended=false, with_no_trade=false))]
fn bars_instruments(
    py: Python<'_>,
    root: &str,
    market: &str,
    timeframe: &str,
    date_iso: &str,
    extended: bool,
    with_no_trade: bool,
) -> PyResult<HashSet<String>> {
    let Some((partition, read)) =
        read_optional_in(py, root, market, timeframe, date_iso, extended)?
    else {
        return Ok(HashSet::new());
    };
    refuse_quarantine(&partition, &read)?;
    let mut out = scan::instruments(&scan_rows(&read.batches)?);
    if with_no_trade {
        out.extend(no_trade_of(&read.source_revisions, timeframe, date_iso)?);
    }
    Ok(out)
}

/// The instruments a lineage states `NO_TRADE` for `(timeframe, date_iso)`.
fn no_trade_of(
    source_revisions: &[String],
    timeframe: &str,
    date_iso: &str,
) -> PyResult<std::collections::BTreeSet<String>> {
    let parsed = markers::bar_coverage_of(source_revisions).map_err(kernel_err)?;
    Ok(parsed
        .statuses
        .into_iter()
        .filter(|((tf, day, _), status)| {
            tf == timeframe && day == date_iso && status == markers::BAR_STATUS_NO_TRADE
        })
        .map(|((_, _, instrument), _)| instrument)
        .collect())
}

/// One market-day's minute volume per instrument, by session (`stock_data::volume_basis::
/// day_volumes`): `{instrument: {"regular", "pre", "after", "extended", "full_day",
/// "regular_minutes", "extended_minutes"}}`. The regular part reads `bars/…/tf=M1` (the close
/// minute included), the extended parts `bars_ext/…/tf=M1`; each part is its latest revision per
/// minute. A part not known — no committed partition, or (extended) neither a row nor a
/// `NO_TRADE` status for the instrument — is `None`, never `0`; `extended` and `full_day` are
/// `None` when a part they need is. `basis` = the stated volume basis of the rows' sources
/// (`stock_data::volume_basis::volume_basis`, `None` when not stated or when the day mixes
/// sources), so a consumer never adds this to a daily bar of another basis unknowingly. A
/// quarantined file is an error.
#[pyfunction]
fn bars_minute_volume<'py>(
    py: Python<'py>,
    root: &str,
    market: &str,
    date_iso: &str,
) -> PyResult<Bound<'py, PyDict>> {
    use stock_data::volume_basis::{VolumePartition, VolumeScope, day_volumes, volume_basis};
    let market_id =
        MarketId::from_code(market).map_err(|err| PyValueError::new_err(err.to_string()))?;
    let day = chrono::NaiveDate::parse_from_str(date_iso, "%Y-%m-%d")
        .map_err(|err| PyValueError::new_err(format!("date_iso {date_iso:?}: {err}")))?;
    let tz = stock_data::calendar::market_tz(market_id);
    let midnight =
        chrono::TimeZone::from_local_datetime(&tz, &day.and_hms_opt(0, 0, 0).expect("midnight"))
            .earliest()
            .ok_or_else(|| PyValueError::new_err(format!("{date_iso} has no local midnight")))?;
    let day_start_ns = midnight.timestamp() * 1_000_000_000;
    let tf = "M1";
    let mut reads = Vec::new();
    for extended in [false, true] {
        let read = read_optional_in(py, root, market, tf, date_iso, extended)?;
        if let Some((partition, read)) = &read {
            refuse_quarantine(partition, read)?;
        }
        reads.push(read.map(|(_, read)| read));
    }
    let mut parts: Vec<VolumePart<'_>> = Vec::new();
    let mut sources = std::collections::BTreeSet::new();
    for read in reads.iter().flatten() {
        let (rows, of) = volume_rows(&read.batches)?;
        sources.extend(of);
        parts.push(VolumePart {
            rows,
            no_trade: no_trade_of(&read.source_revisions, tf, date_iso)?,
        });
    }
    let mut parts = parts.iter();
    let mut next = |present: bool| {
        present.then(|| {
            let part = parts.next().expect("one part per read");
            VolumePartition {
                rows: &part.rows,
                no_trade: &part.no_trade,
            }
        })
    };
    let regular = next(reads[0].is_some());
    let extended = next(reads[1].is_some());
    let days = day_volumes(market_id, day_start_ns, regular, extended);
    let bases: std::collections::BTreeSet<Option<&str>> = sources
        .iter()
        .map(|source| volume_basis(market_id, source).map(|basis| basis.code()))
        .collect();
    let basis = match bases.len() {
        1 => bases.into_iter().next().flatten(),
        _ => None,
    };
    let out = PyDict::new(py);
    for (instrument, volume) in days {
        let item = PyDict::new(py);
        item.set_item("regular", volume.regular)?;
        item.set_item("pre", volume.pre)?;
        item.set_item("after", volume.after)?;
        item.set_item("extended", volume.volume(VolumeScope::Extended))?;
        item.set_item("full_day", volume.volume(VolumeScope::FullDay))?;
        item.set_item("regular_minutes", volume.regular_minutes)?;
        item.set_item("extended_minutes", volume.extended_minutes)?;
        item.set_item("basis", basis)?;
        out.set_item(instrument, item)?;
    }
    Ok(out)
}

/// The KR kernels' volume of one instrument-day (`stock_data::volume_basis::kr_kernel_day`, rule
/// `KR_KERNEL_DAY_RULE`): `session_iso`'s daily-bar volume (`None` before the bar is committed — the evening write) and the day's minute parts as
/// [`bars_minute_volume`] states them (`regular`, `after`; `None` = not known). A dict
/// `{"volume", "derivation", "gap", "rule"}`, or `None` when the day's regular volume is unknown —
/// the writer then writes no row (`regular_session_values.v1`).
#[pyfunction]
#[pyo3(signature = (session_iso, daily_volume=None, regular=None, after=None))]
fn kr_kernel_day<'py>(
    py: Python<'py>,
    session_iso: &str,
    daily_volume: Option<i64>,
    regular: Option<i64>,
    after: Option<i64>,
) -> PyResult<Option<Bound<'py, PyDict>>> {
    use stock_data::volume_basis::{DayVolume, KR_KERNEL_DAY_RULE, kr_kernel_day};
    let session = chrono::NaiveDate::parse_from_str(session_iso, "%Y-%m-%d")
        .map_err(|err| PyValueError::new_err(format!("session_iso {session_iso:?}: {err}")))?;
    let minutes = DayVolume {
        regular,
        pre: None,
        after,
        regular_minutes: 0,
        extended_minutes: 0,
    };
    let Some(day) = kr_kernel_day(session, daily_volume, Some(&minutes)) else {
        return Ok(None);
    };
    let out = PyDict::new(py);
    out.set_item("volume", day.volume)?;
    out.set_item("derivation", day.source.code())?;
    out.set_item("gap", day.gap)?;
    out.set_item("rule", KR_KERNEL_DAY_RULE)?;
    Ok(Some(out))
}

/// One read partition's rows and its `NO_TRADE` instruments.
struct VolumePart<'a> {
    rows: Vec<stock_data::volume_basis::MinuteVolumeRow<'a>>,
    no_trade: std::collections::BTreeSet<String>,
}

/// The day-volume columns of every row of a bars read (`bars.v1` or `v2`), and the rows'
/// distinct `source_id`s.
fn volume_rows(
    batches: &[RecordBatch],
) -> PyResult<(
    Vec<stock_data::volume_basis::MinuteVolumeRow<'_>>,
    std::collections::BTreeSet<&str>,
)> {
    let mut rows = Vec::new();
    let mut sources = std::collections::BTreeSet::new();
    for batch in batches {
        let instrument = typed::<StringArray>(batch, "instrument_id")?;
        let source = typed::<StringArray>(batch, "source_id")?;
        let ts = typed::<Int64Array>(batch, "ts_ns")?;
        let volume = typed::<Int64Array>(batch, "volume")?;
        let revision = typed::<UInt32Array>(batch, "revision")?;
        for i in 0..batch.num_rows() {
            sources.insert(source.value(i));
            rows.push(stock_data::volume_basis::MinuteVolumeRow {
                instrument_id: instrument.value(i),
                ts_ns: ts.value(i),
                volume: volume.value(i),
                revision: i64::from(revision.value(i)),
            });
        }
    }
    Ok((rows, sources))
}

/// Per instrument, the latest `ts_ns` of a row not from `source_id`, over the partitions of
/// `date_isos` (one day per partition, read in the given order; uncommitted ones are skipped, a
/// quarantined file is an error).
#[pyfunction]
fn bars_last_ts_of_other_sources(
    py: Python<'_>,
    root: &str,
    market: &str,
    timeframe: &str,
    date_isos: Vec<String>,
    source_id: &str,
) -> PyResult<std::collections::HashMap<String, i64>> {
    let mut out = std::collections::HashMap::new();
    for date_iso in &date_isos {
        let Some((partition, read)) = read_optional(py, root, market, timeframe, date_iso)? else {
            continue;
        };
        refuse_quarantine(&partition, &read)?;
        scan::last_ts_of_other_sources(&scan_rows(&read.batches)?, source_id, &mut out);
    }
    Ok(out)
}

/// The distinct `source_id`s of one partition's committed rows, sorted (empty when nothing is
/// committed; a quarantined file is an error).
#[pyfunction]
fn bars_sources(
    py: Python<'_>,
    root: &str,
    market: &str,
    timeframe: &str,
    date_iso: &str,
) -> PyResult<Vec<String>> {
    let Some((partition, read)) = read_optional(py, root, market, timeframe, date_iso)? else {
        return Ok(Vec::new());
    };
    refuse_quarantine(&partition, &read)?;
    Ok(scan::sources(&scan_rows(&read.batches)?))
}

/// Per instrument, the earliest `ts_ns` of a row not from `source_id`, over the partitions of
/// `date_isos` (one day per partition; uncommitted ones are skipped, a quarantined file is an error).
#[pyfunction]
fn bars_first_ts_of_other_sources(
    py: Python<'_>,
    root: &str,
    market: &str,
    timeframe: &str,
    date_isos: Vec<String>,
    source_id: &str,
) -> PyResult<std::collections::HashMap<String, i64>> {
    let mut out = std::collections::HashMap::new();
    for date_iso in &date_isos {
        let Some((partition, read)) = read_optional(py, root, market, timeframe, date_iso)? else {
            continue;
        };
        refuse_quarantine(&partition, &read)?;
        scan::first_ts_of_other_sources(&scan_rows(&read.batches)?, source_id, &mut out);
    }
    Ok(out)
}

/// `(instrument_id, ts_ns)` → `source_id` of the bars one partition holds (empty when nothing is
/// committed; the last-read row of a bar wins, as the Python dict did).
#[pyfunction]
fn bars_bar_sources(
    py: Python<'_>,
    root: &str,
    market: &str,
    timeframe: &str,
    date_iso: &str,
) -> PyResult<std::collections::HashMap<(String, i64), String>> {
    let Some((_, read)) = read_optional(py, root, market, timeframe, date_iso)? else {
        return Ok(std::collections::HashMap::new());
    };
    Ok(scan::bar_sources(&scan_rows(&read.batches)?))
}

/// `ingest_benchmarks._committed_view`'s read of one partition (lead 46 2026-10-13 memory inventory
/// #8b): `None` when nothing is committed, else `{"generation", "quarantined": [{"path", "reason"}],
/// "benchmark": [(ts_ns, revision, source_id)], "labels": [ts_ns]}` — `benchmark` = the rows of
/// `instrument_id` in read order (the job keeps, per session date, the highest revision, the later
/// of equal ones), `labels` = the distinct `ts_ns` of every other instrument's rows, ascending. The
/// session date of a `ts_ns` stays the caller's. A read with a quarantined file returns the
/// quarantine list and empty `benchmark`/`labels` — the caller refuses it. The rows never cross into
/// Python.
#[pyfunction]
fn bars_benchmark_view<'py>(
    py: Python<'py>,
    root: &str,
    market: &str,
    timeframe: &str,
    date_iso: &str,
    instrument_id: &str,
) -> PyResult<Option<Bound<'py, PyDict>>> {
    let Some((_, read)) = read_optional(py, root, market, timeframe, date_iso)? else {
        return Ok(None);
    };
    let quarantined = PyList::empty(py);
    for (path, reason) in &read.quarantined {
        let entry = PyDict::new(py);
        entry.set_item("path", path)?;
        entry.set_item("reason", reason)?;
        quarantined.append(entry)?;
    }
    let mut benchmark: Vec<(i64, i64, String)> = Vec::new();
    let mut labels: std::collections::BTreeSet<i64> = std::collections::BTreeSet::new();
    if read.quarantined.is_empty() {
        for batch in &read.batches {
            let instrument = typed::<StringArray>(batch, "instrument_id")?;
            let ts = typed::<Int64Array>(batch, "ts_ns")?;
            let revision = typed::<UInt32Array>(batch, "revision")?;
            let source = typed::<StringArray>(batch, "source_id")?;
            for i in 0..batch.num_rows() {
                if instrument.value(i) == instrument_id {
                    benchmark.push((
                        ts.value(i),
                        i64::from(revision.value(i)),
                        source.value(i).to_string(),
                    ));
                } else {
                    labels.insert(ts.value(i));
                }
            }
        }
    }
    let out = PyDict::new(py);
    out.set_item("generation", read.generation)?;
    out.set_item("quarantined", quarantined)?;
    out.set_item("benchmark", benchmark)?;
    out.set_item("labels", labels.into_iter().collect::<Vec<i64>>())?;
    Ok(Some(out))
}

// ── the commit plan ────────────────────────────────────────────────────────

/// What [`snapshot_plan`] reads besides the fetched rows (the two snapshot calls' shared keywords).
struct PlanRequest<'a> {
    root: &'a str,
    market: &'a str,
    timeframe: &'a str,
    date_iso: &'a str,
    revisions: &'a [String],
    current: Option<i64>,
    day_ts: i64,
    id_scheme: &'a str,
    coverage: Option<&'a str>,
    statuses: &'a [(String, String)],
    extra_markers: &'a [String],
    extended: bool,
}

/// The fetched rows (objects, for the copies `bars_snapshot` hands back), the committed
/// generation's rows (read in Rust when `current` names one, ≥ 1) and the plan.
fn snapshot_plan<'py>(
    py: Python<'py>,
    rows: &Bound<'py, PyAny>,
    r: &PlanRequest<'_>,
) -> PyResult<(Vec<Bound<'py, PyAny>>, Vec<RowSlot>, Snapshot)> {
    let (fetched_objects, fetched_slots) = slots_of(rows, |i| format!("rows[{i}]"))?;
    let committed = match r.current {
        Some(c) if c >= 1 => {
            let market_id = MarketId::from_code(r.market)
                .map_err(|err| PyValueError::new_err(err.to_string()))?;
            let tf = Timeframe::from_code(r.timeframe)
                .map_err(|err| PyValueError::new_err(err.to_string()))?;
            let (dataset, partition) =
                bars_dataset_partition_of(market_id, tf, r.date_iso, r.extended)?;
            let read = read_partition_in(py, Path::new(r.root), dataset, &partition)?;
            Some(CommittedGeneration {
                generation: read.generation,
                rows: slots_of_batches(&read.batches)?,
                source_revisions: read.source_revisions,
                quarantined: read.quarantined,
            })
        }
        _ => None,
    };
    let request = SnapshotRequest {
        timeframe: r.timeframe,
        date_iso: r.date_iso,
        day_ts: r.day_ts,
        rows: &fetched_slots,
        revisions: r.revisions,
        current: r.current,
        id_scheme: r.id_scheme,
        coverage: r.coverage,
        statuses: r.statuses,
        extra_markers: r.extra_markers,
    };
    let plan = plan_snapshot(&request, committed.as_ref()).map_err(kernel_err)?;
    Ok((
        fetched_objects,
        committed.map(|c| c.rows).unwrap_or_default(),
        plan,
    ))
}

/// `snapshot_for_commit` — the next generation of one `bars` partition (`stock_data::bars_ingest::
/// snapshot`). Reads the committed generation itself when `current` names one (≥ 1), so the
/// partition's rows never cross into Python except as the snapshot. Returns `{"rows",
/// "source_revisions", "carried_pit_rows", "added_rows", "expected_prev", "revised",
/// "no_trade_conflicts"}` (instruments called `NO_TRADE` whose bar is already a committed traded
/// row — skipped, the stored row kept).
#[pyfunction]
#[pyo3(signature = (
    root, market, timeframe, date_iso, rows, revisions, current, *, day_ts, id_scheme,
    coverage=None, statuses=Vec::new(), extra_markers=Vec::new(), extended=false,
))]
#[allow(clippy::too_many_arguments)]
fn bars_snapshot<'py>(
    py: Python<'py>,
    root: &str,
    market: &str,
    timeframe: &str,
    date_iso: &str,
    rows: &Bound<'py, PyAny>,
    revisions: Vec<String>,
    current: Option<i64>,
    day_ts: i64,
    id_scheme: &str,
    coverage: Option<String>,
    statuses: Vec<(String, String)>,
    extra_markers: Vec<String>,
    extended: bool,
) -> PyResult<Bound<'py, PyDict>> {
    let request = PlanRequest {
        root,
        market,
        timeframe,
        date_iso,
        revisions: &revisions,
        current,
        day_ts,
        id_scheme,
        coverage: coverage.as_deref(),
        statuses: &statuses,
        extra_markers: &extra_markers,
        extended,
    };
    let (fetched_objects, committed_rows, plan) = snapshot_plan(py, rows, &request)?;
    let out = PyDict::new(py);
    out.set_item(
        "rows",
        merged_rows(
            py,
            &plan.rows,
            Source::Records(&committed_rows),
            &fetched_objects,
        )?,
    )?;
    out.set_item("source_revisions", plan.source_revisions)?;
    out.set_item("carried_pit_rows", plan.carried_pit_rows)?;
    out.set_item("added_rows", plan.added_rows)?;
    out.set_item("expected_prev", plan.expected_prev)?;
    out.set_item("revised", plan.revised)?;
    out.set_item("no_trade_conflicts", plan.no_trade_conflicts)?;
    Ok(out)
}

/// `snapshot_for_commit` and `lake_commit_bars` in one call, the partition's rows never crossing
/// into Python (lead 46 2026-10-13: a 4-name KR minute refetch took the machine from 3.38 to
/// 0.21 GB free in 16 s — `bars_snapshot` hands the whole merged day partition back as dicts,
/// ≈ 2.3 KB a row measured, and `lake_commit_bars` parses them again). The plan is
/// [`bars_snapshot`]'s; the generation is written from the committed generation's Arrow rows
/// (`crate::lake_io::bar_row_of_record`, the same checks as a parsed row) and the fetched rows
/// (`lake_io::parse_row`, a correction at its new revision). Returns `{"source_revisions",
/// "carried_pit_rows", "added_rows", "expected_prev", "revised", "no_trade_conflicts",
/// "partition_rows", "commit"}` — `commit` is the manifest summary (`lake_commit_bars`'s
/// return), or `None` when nothing was written: the plan writes nothing (`expected_prev` =
/// `None`), `write` is false (a dry run's plan), or `idempotent_retry` is false and the plan is
/// the lake's idempotent retry (`expected_prev` = `current - 1`: no new row or marker and the
/// lineage already held — a job that refetches the same window each run treats that as
/// re-observed instead of risking a CAS conflict with another writer of the partition).
#[pyfunction]
#[pyo3(signature = (
    root, market, timeframe, date_iso, rows, revisions, current, *, day_ts, id_scheme, writer_id,
    coverage=None, statuses=Vec::new(), extra_markers=Vec::new(), extended=false, write=true,
    idempotent_retry=true,
))]
#[allow(clippy::too_many_arguments)]
fn bars_snapshot_commit<'py>(
    py: Python<'py>,
    root: &str,
    market: &str,
    timeframe: &str,
    date_iso: &str,
    rows: &Bound<'py, PyAny>,
    revisions: Vec<String>,
    current: Option<i64>,
    day_ts: i64,
    id_scheme: &str,
    writer_id: &str,
    coverage: Option<String>,
    statuses: Vec<(String, String)>,
    extra_markers: Vec<String>,
    extended: bool,
    write: bool,
    idempotent_retry: bool,
) -> PyResult<Bound<'py, PyDict>> {
    let request = PlanRequest {
        root,
        market,
        timeframe,
        date_iso,
        revisions: &revisions,
        current,
        day_ts,
        id_scheme,
        coverage: coverage.as_deref(),
        statuses: &statuses,
        extra_markers: &extra_markers,
        extended,
    };
    let (fetched_objects, committed_rows, plan) = snapshot_plan(py, rows, &request)?;
    let out = PyDict::new(py);
    out.set_item("partition_rows", plan.rows.len())?;
    out.set_item("source_revisions", plan.source_revisions.clone())?;
    out.set_item("carried_pit_rows", plan.carried_pit_rows)?;
    out.set_item("added_rows", plan.added_rows)?;
    out.set_item("expected_prev", plan.expected_prev)?;
    out.set_item("revised", plan.revised.clone())?;
    out.set_item("no_trade_conflicts", plan.no_trade_conflicts.clone())?;
    let retry = |prev: i64| current.is_some_and(|c| c >= 1 && prev == c - 1);
    let Some(expected_prev) = plan
        .expected_prev
        .filter(|prev| write && (idempotent_retry || !retry(*prev)))
    else {
        out.set_item("commit", py.None())?;
        return Ok(out);
    };
    let expected_prev = u64::try_from(expected_prev)
        .map_err(|_| PyRuntimeError::new_err(format!("expected_prev {expected_prev} < 0")))?;
    let market_id =
        MarketId::from_code(market).map_err(|err| PyValueError::new_err(err.to_string()))?;
    let tf =
        Timeframe::from_code(timeframe).map_err(|err| PyValueError::new_err(err.to_string()))?;
    let mut written = Vec::with_capacity(plan.rows.len());
    for (index, row) in plan.rows.iter().enumerate() {
        written.push(match row {
            MergedRow::Committed(i) => match &committed_rows[*i] {
                RowSlot::Row(record) => {
                    crate::lake_io::bar_row_of_record(record, index, market_id)?
                }
                RowSlot::Malformed { .. } => {
                    return Err(PyRuntimeError::new_err("malformed committed row merged"));
                }
            },
            MergedRow::Fetched(i) => {
                crate::lake_io::parse_row(&fetched_objects[*i], index, market_id)?
            }
            MergedRow::Corrected {
                fetched: i,
                revision,
            } => crate::lake_io::parse_row(&fetched_objects[*i], index, market_id)?
                .at_revision(*revision, index)?,
        });
    }
    drop(committed_rows);
    let summary = crate::lake_io::commit_bar_rows(
        py,
        root,
        market_id,
        tf,
        date_iso,
        &written,
        writer_id,
        &plan.source_revisions,
        expected_prev,
        None,
        extended,
    )?;
    out.set_item("commit", summary)?;
    Ok(out)
}

// ── KIS 1-minute ───────────────────────────────────────────────────────────

/// One record's parse: `("ok", value)` or `("err", NormalizeError text)`.
fn parsed<'py, T>(
    item: &Bound<'py, PyAny>,
    ok: impl FnOnce(&Bound<'py, PyAny>) -> PyResult<T>,
) -> PyResult<Result<T, String>> {
    let pair = item.cast::<PyTuple>()?;
    let tag: String = pair.get_item(0)?.extract()?;
    let value = pair.get_item(1)?;
    if tag == "err" {
        return Ok(Err(value.extract()?));
    }
    Ok(Ok(ok(&value)?))
}

/// One symbol-day of KIS 1-minute records (label order) → `{"bars": [(record, ts_ns, [o, h, l,
/// c], price_scale, volume, turnover, pit_available_at_ns, degraded)], "dropped", "degraded"}`.
///
/// A record = `(location, ts_ns, fetched_at_ns, amount, fields)` with `amount` =
/// `("ok", str(Decimal) | None)` / `("err", message)` and `fields` = `("ok", ([o, h, l, c] as
/// str(Decimal), volume))` / `("err", message)`. `cumulative` = KR (`acml_tr_pbmn` chain);
/// otherwise US (minute `eamt`; quality = the turnover check alone, `stock_data::volume_basis`).
#[pyfunction]
fn kis_minute_day<'py>(
    py: Python<'py>,
    records: &Bound<'py, PyAny>,
    cumulative: bool,
) -> PyResult<Bound<'py, PyDict>> {
    let mut parsed_records = Vec::new();
    for item in records.try_iter()? {
        let item = item?;
        let record = item.cast::<PyTuple>()?;
        let amount = parsed(&record.get_item(3)?, |v| {
            if v.is_none() {
                Ok(None)
            } else {
                Ok(Some(decimal(&v.extract::<String>()?)?))
            }
        })?;
        let fields = parsed(&record.get_item(4)?, |v| {
            let (prices, volume): (Vec<String>, i64) = v.extract()?;
            let prices: Vec<Dec> = prices.iter().map(|p| decimal(p)).collect::<PyResult<_>>()?;
            let prices: [Dec; 4] = prices.try_into().map_err(|_| {
                PyValueError::new_err(("NormalizeError", "가격 4개가 아니다".to_string()))
            })?;
            Ok(MinuteFields { prices, volume })
        })?;
        parsed_records.push(MinuteRecord {
            location: record.get_item(0)?.extract()?,
            ts_ns: record.get_item(1)?.extract()?,
            fetched_at_ns: record.get_item(2)?.extract()?,
            amount,
            fields,
        });
    }
    let mode = if cumulative {
        TurnoverMode::Cumulative
    } else {
        TurnoverMode::PerMinute
    };
    let day = minute_day(&parsed_records, mode).map_err(kernel_err)?;
    let bars = PyList::empty(py);
    for bar in &day.bars {
        bars.append((
            bar.record,
            bar.ts_ns,
            bar.ticks.prices.to_vec(),
            bar.ticks.price_scale,
            bar.volume,
            bar.ticks.turnover,
            bar.pit_available_at_ns,
            bar.degraded,
        ))?;
    }
    let out = PyDict::new(py);
    out.set_item("bars", bars)?;
    out.set_item("dropped", day.dropped)?;
    out.set_item("degraded", day.degraded)?;
    Ok(out)
}

// ── KR derivations ─────────────────────────────────────────────────────────

/// `(symbol, high, low, close, change)` as `str(Decimal)`.
type QuoteIn = (String, String, String, String, String);

/// KOSPI 52-week highs/lows over the lake (`derive/kr_highs_lows.py` `derive_rows`):
/// `quotes_by_day` = `{YYYY-MM-DD: [(symbol, high, low, close, change) as str(Decimal)]}`. Returns
/// the day events in day order: `("skip", line)` or `("count", day, highs, lows, counted,
/// note | None)`; then, whenever there were days to count, one `("d1_sessions", report)` — what the
/// one-bar-per-session view dropped from the months read ([`sessions_dict`]) plus
/// `"history_split_labels"` (rows of a session a symbol still held under another label, counted
/// by the kernel; zero through the view).
#[pyfunction]
fn kr_highs_lows<'py>(
    py: Python<'py>,
    lake_root: &str,
    quotes_by_day: BTreeMap<String, Vec<QuoteIn>>,
) -> PyResult<Bound<'py, PyList>> {
    let mut quotes: BTreeMap<String, Vec<highs_lows::BoardQuote>> = BTreeMap::new();
    for (day, list) in quotes_by_day {
        let mut parsed_quotes = Vec::with_capacity(list.len());
        for (symbol, high, low, close, change) in list {
            parsed_quotes.push(highs_lows::BoardQuote {
                symbol,
                high: decimal(&high)?,
                low: decimal(&low)?,
                close: decimal(&close)?,
                change: decimal(&change)?,
            });
        }
        quotes.insert(day, parsed_quotes);
    }
    let out = PyList::empty(py);
    let Some((start, end)) = highs_lows::history_range(&quotes).map_err(kernel_err)? else {
        return Ok(out);
    };
    let wanted: HashSet<String> = quotes
        .values()
        .flatten()
        .map(|q| q.symbol.clone())
        .collect();
    let mut builder = highs_lows::HistoryBuilder::new(start, end, wanted);
    let root = Path::new(lake_root);
    let mut sessions = SessionReport::default();
    for month in highs_lows::HistoryBuilder::month_starts(start, end) {
        let date_iso = month.to_string();
        let partition = bars_partition_of(MarketId::Kr, Timeframe::D1, &date_iso)?;
        let dir = layout::partition_dir(root, DATASET, &partition).map_err(lake_err)?;
        if py
            .detach(|| layout::read_current(&dir))
            .map_err(lake_err)?
            .is_none()
        {
            continue;
        }
        let (read, split) = read_d1_view(py, root, &partition, None)?;
        if !read.quarantined.is_empty() {
            return Err(PyValueError::new_err((
                "RuntimeError",
                format!(
                    "bars {partition} generation {} 에 격리된 파일이 있다 — 짧아진 이력으로 52주 비교를 하지 않는다",
                    read.generation
                ),
            )));
        }
        sessions.absorb(split);
        builder
            .add_lineage(&read.source_revisions)
            .map_err(kernel_err)?;
        for batch in &read.batches {
            let instrument = typed::<StringArray>(batch, "instrument_id")?;
            let ts = typed::<Int64Array>(batch, "ts_ns")?;
            let high = typed::<Int64Array>(batch, "high")?;
            let low = typed::<Int64Array>(batch, "low")?;
            let close = typed::<Int64Array>(batch, "close")?;
            let scale = typed::<UInt8Array>(batch, "price_scale")?;
            let revision = typed::<UInt32Array>(batch, "revision")?;
            for i in 0..batch.num_rows() {
                builder.add_row(highs_lows::BarPoint {
                    instrument_id: instrument.value(i),
                    ts_ns: ts.value(i),
                    high: high.value(i),
                    low: low.value(i),
                    close: close.value(i),
                    price_scale: i64::from(scale.value(i)),
                    revision: i64::from(revision.value(i)),
                });
            }
        }
    }
    let history = builder.finish();
    for event in highs_lows::derive_days(&quotes, &history).map_err(kernel_err)? {
        match event {
            highs_lows::DayEvent::Skip(line) => out.append(("skip", line))?,
            highs_lows::DayEvent::Count { day, count, note } => {
                out.append(("count", day, count.highs, count.lows, count.counted, note))?
            }
        }
    }
    let report = sessions_dict(py, &sessions)?;
    report.set_item("history_split_labels", history.split_labels)?;
    out.append(("d1_sessions", report))?;
    Ok(out)
}

fn feature_input(row: &Bound<'_, PyAny>) -> PyResult<fear_greed::FeatureInput> {
    let row = row.cast::<PyDict>()?;
    let opt = |key: &str| -> PyResult<Option<Bound<'_, PyAny>>> {
        Ok(row.get_item(key)?.filter(|v| !v.is_none()))
    };
    Ok(fear_greed::FeatureInput {
        instrument_id: opt("instrument_id")?.map(|v| v.extract()).transpose()?,
        feature_id: need(row, "feature_id")?.extract()?,
        feature_version: opt("feature_version")?.map(|v| v.extract()).transpose()?,
        ts_ns: need(row, "ts_ns")?.extract()?,
        quality: opt("quality")?.map(|v| v.extract()).transpose()?,
        value: opt("value")?.map(|v| v.extract()).transpose()?,
        value_raw: opt("value_raw")?.map(|v| v.extract()).transpose()?,
        value_scale: opt("value_scale")?.map(|v| v.extract()).transpose()?,
    })
}

/// KOSPI fear & greed (`derive/kr_fear_greed.py` `derive`): committed + this run's `features`
/// rows → `(rows [(feature_id, ts_ns, value, sample_n, quality | None)], skipped)`.
/// `session_open(day_iso) -> int` is the exchange calendar (its exception propagates as is).
#[pyfunction]
fn kr_fear_greed<'py>(
    py: Python<'py>,
    committed: &Bound<'py, PyAny>,
    incoming: &Bound<'py, PyAny>,
    session_open: &Bound<'py, PyAny>,
) -> PyResult<(Bound<'py, PyList>, Vec<String>)> {
    let committed: Vec<fear_greed::FeatureInput> = committed
        .try_iter()?
        .map(|r| feature_input(&r?))
        .collect::<PyResult<_>>()?;
    let incoming: Vec<fear_greed::FeatureInput> = incoming
        .try_iter()?
        .map(|r| feature_input(&r?))
        .collect::<PyResult<_>>()?;
    let mut open = |day: &str| -> PyResult<i64> { session_open.call1((day,))?.extract() };
    let out = fear_greed::derive(&committed, &incoming, &mut open)?;
    let rows = PyList::empty(py);
    for spec in out.rows {
        rows.append((
            spec.feature_id,
            spec.ts_ns,
            spec.value,
            spec.sample_n,
            spec.quality,
        ))?;
    }
    Ok((rows, out.skipped))
}

type SessionIn = (
    String,
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
);

/// Fear & greed component scores per session (`component_scores`): sessions =
/// `(day, kospi, vkospi, etf, breadth, pcr, credit, strength)`, oldest first → one list of the
/// seven scores (`COMPONENTS` order) per session.
#[pyfunction]
#[pyo3(signature = (sessions, daily=false))]
fn kr_fear_greed_scores(sessions: Vec<SessionIn>, daily: bool) -> Vec<Vec<Option<f64>>> {
    let sessions: Vec<fear_greed::Session> = sessions
        .into_iter()
        .map(
            |(day, kospi, vkospi, etf, breadth, pcr, credit, strength)| fear_greed::Session {
                day,
                kospi,
                vkospi,
                etf,
                breadth,
                pcr,
                credit,
                strength,
            },
        )
        .collect();
    fear_greed::component_scores(&sessions, daily)
        .into_iter()
        .map(|scores| scores.to_vec())
        .collect()
}

/// `(index, component count)` of component scores (`index_of`).
#[pyfunction]
fn kr_fear_greed_index(scores: Vec<Option<f64>>) -> (Option<f64>, usize) {
    fear_greed::index_of(&scores)
}

/// The fear & greed names and knobs callers read (the kernel owns them; the Python module takes
/// them from here so the two cannot drift).
#[pyfunction]
fn kr_fear_greed_constants(py: Python<'_>) -> PyResult<Bound<'_, PyDict>> {
    let out = PyDict::new(py);
    out.set_item("market", fear_greed::MARKET)?;
    out.set_item("index_id", fear_greed::INDEX_ID)?;
    out.set_item("daily_id", fear_greed::DAILY_ID)?;
    out.set_item("components", fear_greed::COMPONENTS.to_vec())?;
    out.set_item("daily_only", fear_greed::DAILY_ONLY.to_vec())?;
    out.set_item("ranked_daily", fear_greed::RANKED_DAILY.to_vec())?;
    out.set_item("recheck_sessions", fear_greed::RECHECK_SESSIONS)?;
    out.set_item("wait_sessions", fear_greed::WAIT_SESSIONS)?;
    out.set_item("derived_version", fear_greed::DERIVED_VERSION)?;
    let late = PyDict::new(py);
    for (name, field, source) in fear_greed::LATE_DAILY {
        let field = match field {
            fear_greed::Field::Strength => "strength",
            fear_greed::Field::Breadth => "breadth",
            fear_greed::Field::Pcr => "pcr",
            fear_greed::Field::Credit => "credit",
        };
        late.set_item(name, (field, source))?;
    }
    out.set_item("late_daily", late)?;
    Ok(out)
}

/// The 52-week highs/lows names and knobs callers read.
#[pyfunction]
fn kr_highs_lows_constants(py: Python<'_>) -> PyResult<Bound<'_, PyDict>> {
    let out = PyDict::new(py);
    out.set_item("market", highs_lows::MARKET)?;
    out.set_item("high_id", highs_lows::HIGH_ID)?;
    out.set_item("low_id", highs_lows::LOW_ID)?;
    out.set_item("board_source", highs_lows::BOARD_SOURCE)?;
    out.set_item("window_days", highs_lows::WINDOW_DAYS)?;
    out.set_item("min_share", highs_lows::MIN_SHARE)?;
    out.set_item("price_limit", highs_lows::PRICE_LIMIT)?;
    Ok(out)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(kr_fear_greed_constants, m)?)?;
    m.add_function(wrap_pyfunction!(kr_highs_lows_constants, m)?)?;
    m.add_function(wrap_pyfunction!(kr_fear_greed_scores, m)?)?;
    m.add_function(wrap_pyfunction!(kr_fear_greed_index, m)?)?;
    m.add_function(wrap_pyfunction!(bars_ticks, m)?)?;
    m.add_function(wrap_pyfunction!(bars_merge, m)?)?;
    m.add_function(wrap_pyfunction!(bars_coverage_marker, m)?)?;
    m.add_function(wrap_pyfunction!(bars_listed_scope, m)?)?;
    m.add_function(wrap_pyfunction!(bars_status_marker, m)?)?;
    m.add_function(wrap_pyfunction!(bars_coverage_of, m)?)?;
    m.add_function(wrap_pyfunction!(bars_id_scheme_of, m)?)?;
    m.add_function(wrap_pyfunction!(bars_snapshot, m)?)?;
    m.add_function(wrap_pyfunction!(bars_snapshot_commit, m)?)?;
    m.add_function(wrap_pyfunction!(bars_turnover_ranking, m)?)?;
    m.add_function(wrap_pyfunction!(bars_instruments, m)?)?;
    m.add_function(wrap_pyfunction!(bars_day_refs, m)?)?;
    m.add_function(wrap_pyfunction!(bars_minute_volume, m)?)?;
    m.add_function(wrap_pyfunction!(kr_kernel_day, m)?)?;
    m.add_function(wrap_pyfunction!(bars_last_ts_of_other_sources, m)?)?;
    m.add_function(wrap_pyfunction!(bars_first_ts_of_other_sources, m)?)?;
    m.add_function(wrap_pyfunction!(bars_sources, m)?)?;
    m.add_function(wrap_pyfunction!(bars_bar_sources, m)?)?;
    m.add_function(wrap_pyfunction!(bars_benchmark_view, m)?)?;
    m.add_function(wrap_pyfunction!(kis_minute_day, m)?)?;
    m.add_function(wrap_pyfunction!(kr_highs_lows, m)?)?;
    m.add_function(wrap_pyfunction!(kr_fear_greed, m)?)?;
    Ok(())
}
