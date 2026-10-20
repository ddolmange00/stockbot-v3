//! `stockcore` merge bindings — `stock_data::rows_merge` (events, features, immutable SEC events, DART
//! fundamentals) and the two daily-ingest partition reads of `stock_data::bars_ingest::scan`
//! (`day_states`, `held_bars`), exposed to the collectors (CLEAN-4, the STR-25 S6 pattern).
//!
//! No rule lives here: the kernel decides which rows a snapshot holds and in which order; this module
//! reads the cells it needs from the caller's dicts and hands the caller's own rows back — copied or
//! with the replaced columns exactly where the Python originals copied or replaced them. Errors keep
//! the originals' classes: `RuntimeError` (a conflicting replay, an older filing), `KeyError` (a
//! replayed column the committed row lacks), `TypeError` (a sort key Python could not compare).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use arrow::array::{Array, Int64Array, StringArray, UInt8Array, UInt32Array};
use pyo3::exceptions::{PyKeyError, PyRuntimeError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyList, PyString};

use stock_data::bars_ingest::markers::bar_coverage_of;
use stock_data::bars_ingest::scan::{self, HeldRow, ScanRow};
use stock_data::rows_merge::MergeError;
use stock_data::rows_merge::events::{EventRow, EventSlot, Regress, merge_events};
use stock_data::rows_merge::features::{FeatureRow, merge_features};
use stock_data::rows_merge::fundamentals::{FundamentalRow, FundamentalSlot, merge_fundamentals};
use stock_data::rows_merge::immutable::{ImmutableRow, merge_immutable};
use stock_data::rows_merge::scalar::Scalar;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_lake::layout;

use crate::bars_io::{DATASET, bars_partition_of, kernel_err, lake_err, read_partition, typed};

/// The regress policy name `dart_major_reports.regresses.policy` carries.
const DART_DETAIL_STATUS: &str = "dart_detail_status";

pub(crate) fn merge_err(err: MergeError) -> PyErr {
    match err {
        MergeError::Runtime(m) => PyRuntimeError::new_err(m),
        MergeError::MissingColumn(c) => PyKeyError::new_err(c),
        MergeError::Type(m) => PyTypeError::new_err(m),
    }
}

pub(crate) fn dicts<'py>(
    rows: &Bound<'py, PyAny>,
    what: &str,
) -> PyResult<Vec<Bound<'py, PyDict>>> {
    let mut out = Vec::new();
    for (i, item) in rows.try_iter()?.enumerate() {
        out.push(
            item?
                .cast_into::<PyDict>()
                .map_err(|_| PyTypeError::new_err(format!("{what}[{i}] 가 dict 가 아니다")))?,
        );
    }
    Ok(out)
}

fn cell<'py>(row: &Bound<'py, PyDict>, name: &str) -> PyResult<Bound<'py, PyAny>> {
    row.get_item(name)?
        .ok_or_else(|| PyKeyError::new_err(name.to_string()))
}

fn text(row: &Bound<'_, PyDict>, name: &str) -> PyResult<String> {
    cell(row, name)?.extract()
}

fn opt_text(row: &Bound<'_, PyDict>, name: &str) -> PyResult<Option<String>> {
    cell(row, name)?.extract()
}

fn opt_int(row: &Bound<'_, PyDict>, name: &str) -> PyResult<Option<i64>> {
    cell(row, name)?.extract()
}

/// A cell as the kernel compares it (Python `==` semantics live in [`Scalar`]).
fn scalar(value: &Bound<'_, PyAny>) -> PyResult<Scalar> {
    if value.is_none() {
        return Ok(Scalar::Null);
    }
    if value.is_instance_of::<PyBool>() {
        return Ok(Scalar::Bool(value.extract()?));
    }
    if value.is_instance_of::<PyInt>() {
        return Ok(Scalar::Int(value.extract()?));
    }
    if value.is_instance_of::<PyFloat>() {
        return Ok(Scalar::Float(value.extract()?));
    }
    if value.is_instance_of::<PyString>() {
        return Ok(Scalar::Str(value.extract()?));
    }
    Err(PyTypeError::new_err(format!(
        "병합 행의 칸 형식을 다루지 않는다: {}",
        value.get_type().name()?
    )))
}

pub(crate) fn items(row: &Bound<'_, PyDict>) -> PyResult<Vec<(String, Scalar)>> {
    row.iter()
        .map(|(k, v)| Ok((k.extract::<String>()?, scalar(&v)?)))
        .collect()
}

// ── events ─────────────────────────────────────────────────────────────────

/// `payload_json`'s `detail_status` when it is a string ([`Regress::DartDetailStatus`] reads it).
pub(crate) fn detail_status_of(payload: &str) -> PyResult<Option<String>> {
    Ok(serde_json::from_str::<serde_json::Value>(payload)
        .map_err(|e| PyValueError::new_err(format!("payload_json 이 JSON 이 아니다: {e}")))?
        .get("detail_status")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string))
}

/// The regress policy a caller names (`None` = every changed payload is the next revision).
pub(crate) fn regress_of(regress: Option<&str>) -> PyResult<Regress> {
    match regress {
        None => Ok(Regress::Never),
        Some(DART_DETAIL_STATUS) => Ok(Regress::DartDetailStatus),
        Some(other) => Err(PyValueError::new_err(format!(
            "모르는 regress 정책: {other:?}"
        ))),
    }
}

pub(crate) fn event_row(row: &Bound<'_, PyDict>, dart: bool) -> PyResult<EventRow> {
    let detail_status = if dart {
        let payload: String = text(row, "payload_json")?;
        detail_status_of(&payload)?
    } else {
        None
    };
    Ok(EventRow {
        source_id: text(row, "source_id")?,
        source_event_id: text(row, "source_event_id")?,
        event_kind: text(row, "event_kind")?,
        revision: cell(row, "revision")?.extract()?,
        payload_sha256: text(row, "payload_sha256")?,
        event_id: text(row, "event_id")?,
        available_date: opt_text(row, "available_date")?,
        available_at_ns: opt_int(row, "available_at_ns")?,
        detail_status,
    })
}

/// `normalize/events.py` `merge_events` — returns `{"snapshot", "added", "reobserved", "revised",
/// "held"}`; snapshot rows are copies (`dict(row)`), a new revision is the incoming row copied with
/// `revision`/`supersedes`/`event_id` replaced, and `added` holds the same objects as the snapshot.
#[pyfunction]
#[pyo3(signature = (existing, incoming, *, regress=None))]
fn events_merge<'py>(
    py: Python<'py>,
    existing: &Bound<'py, PyAny>,
    incoming: &Bound<'py, PyAny>,
    regress: Option<&str>,
) -> PyResult<Bound<'py, PyDict>> {
    let policy = regress_of(regress)?;
    let dart = policy == Regress::DartDetailStatus;
    let existing = dicts(existing, "existing")?;
    let incoming = dicts(incoming, "incoming")?;
    let ex: Vec<EventRow> = existing
        .iter()
        .map(|r| event_row(r, dart))
        .collect::<PyResult<_>>()?;
    let inc: Vec<EventRow> = incoming
        .iter()
        .map(|r| event_row(r, dart))
        .collect::<PyResult<_>>()?;
    let merged = merge_events(&ex, &inc, policy);
    let mut made: HashMap<usize, Bound<'py, PyDict>> = HashMap::new();
    let mut materialize = |slot: &EventSlot| -> PyResult<Bound<'py, PyDict>> {
        Ok(match slot {
            EventSlot::Existing(i) => existing[*i].copy()?,
            EventSlot::Incoming(i) => match made.get(i) {
                Some(row) => row.clone(),
                None => {
                    let row = incoming[*i].copy()?;
                    made.insert(*i, row.clone());
                    row
                }
            },
            EventSlot::Revised {
                incoming: i,
                revision,
                supersedes,
                event_id,
            } => match made.get(i) {
                Some(row) => row.clone(),
                None => {
                    let row = incoming[*i].copy()?;
                    row.set_item("revision", *revision)?;
                    row.set_item("supersedes", supersedes)?;
                    row.set_item("event_id", event_id)?;
                    made.insert(*i, row.clone());
                    row
                }
            },
        })
    };
    let added = PyList::empty(py);
    for slot in &merged.added {
        added.append(materialize(slot)?)?;
    }
    let snapshot = PyList::empty(py);
    for slot in &merged.rows {
        snapshot.append(materialize(slot)?)?;
    }
    let out = PyDict::new(py);
    out.set_item("snapshot", snapshot)?;
    out.set_item("added", added)?;
    out.set_item("reobserved", merged.reobserved)?;
    out.set_item("revised", merged.revised)?;
    out.set_item("held", merged.held)?;
    Ok(out)
}

// ── features ───────────────────────────────────────────────────────────────

fn feature_row(row: &Bound<'_, PyDict>) -> PyResult<FeatureRow> {
    Ok(FeatureRow {
        instrument_id: text(row, "instrument_id")?,
        ts_ns: cell(row, "ts_ns")?.extract()?,
        feature_id: text(row, "feature_id")?,
        feature_version: text(row, "feature_version")?,
        value_kind: text(row, "value_kind")?,
        value: cell(row, "value")?.extract()?,
        value_raw: opt_int(row, "value_raw")?,
        value_scale: opt_int(row, "value_scale")?,
        quality: text(row, "quality")?,
    })
}

/// `ingest_market_context.py` `merge_rows` — `{"snapshot", "added", "reobserved", "conflicts"}`; the
/// snapshot and `added` hold the caller's own row objects (no copies), as the original did.
#[pyfunction]
fn features_merge<'py>(
    py: Python<'py>,
    existing: &Bound<'py, PyAny>,
    incoming: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyDict>> {
    let existing = dicts(existing, "existing")?;
    let incoming = dicts(incoming, "incoming")?;
    let ex: Vec<FeatureRow> = existing.iter().map(feature_row).collect::<PyResult<_>>()?;
    let inc: Vec<FeatureRow> = incoming.iter().map(feature_row).collect::<PyResult<_>>()?;
    let merged = merge_features(&ex, &inc);
    let snapshot = PyList::empty(py);
    for slot in &merged.rows {
        match slot {
            stock_data::rows_merge::features::FeatureSlot::Existing(i) => {
                snapshot.append(&existing[*i])?
            }
            stock_data::rows_merge::features::FeatureSlot::Incoming(i) => {
                snapshot.append(&incoming[*i])?
            }
        }
    }
    let added = PyList::empty(py);
    for i in &merged.added {
        added.append(&incoming[*i])?;
    }
    let out = PyDict::new(py);
    out.set_item("snapshot", snapshot)?;
    out.set_item("added", added)?;
    out.set_item("reobserved", merged.reobserved)?;
    out.set_item("conflicts", merged.conflicts)?;
    Ok(out)
}

// ── immutable SEC events ───────────────────────────────────────────────────

/// One SEC event dict as [`merge_immutable`] reads it: its key, every column it names, the sort instant.
pub(crate) fn immutable_row(row: &Bound<'_, PyDict>) -> PyResult<ImmutableRow> {
    Ok(ImmutableRow {
        key: (
            text(row, "source_id")?,
            text(row, "source_event_id")?,
            text(row, "event_kind")?,
        ),
        items: items(row)?,
        available_at_ns: scalar(&cell(row, "available_at_ns")?)?,
    })
}

/// `ingest_events.py` `merge_rows` — `{"snapshot", "added"}` (the caller's own objects), or the
/// original's `RuntimeError` for a replay with different content.
#[pyfunction]
fn immutable_events_merge<'py>(
    py: Python<'py>,
    existing: &Bound<'py, PyAny>,
    incoming: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyDict>> {
    let existing = dicts(existing, "existing")?;
    let incoming = dicts(incoming, "incoming")?;
    let ex: Vec<ImmutableRow> = existing
        .iter()
        .map(immutable_row)
        .collect::<PyResult<_>>()?;
    let inc: Vec<ImmutableRow> = incoming
        .iter()
        .map(immutable_row)
        .collect::<PyResult<_>>()?;
    let merged = merge_immutable(&ex, &inc).map_err(merge_err)?;
    let snapshot = PyList::empty(py);
    for slot in &merged.rows {
        match slot {
            stock_data::rows_merge::immutable::ImmutableSlot::Existing(i) => {
                snapshot.append(&existing[*i])?
            }
            stock_data::rows_merge::immutable::ImmutableSlot::Incoming(i) => {
                snapshot.append(&incoming[*i])?
            }
        }
    }
    let out = PyDict::new(py);
    out.set_item("snapshot", snapshot)?;
    out.set_item("added", merged.added)?;
    Ok(out)
}

// ── DART fundamentals ──────────────────────────────────────────────────────

/// `ingest_fundamentals.py` `merge_rows` — `{"snapshot", "added"}`: committed rows as the caller's
/// objects, an added row copied (`dict(source)`), a new revision copied with
/// `revision`/`supersedes`/`fact_id` replaced.
#[pyfunction]
fn fundamentals_merge<'py>(
    py: Python<'py>,
    existing: &Bound<'py, PyAny>,
    incoming: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyDict>> {
    let existing = dicts(existing, "existing")?;
    let incoming = dicts(incoming, "incoming")?;
    let ex: Vec<FundamentalRow> = existing
        .iter()
        .map(|r| Ok(FundamentalRow { items: items(r)? }))
        .collect::<PyResult<_>>()?;
    let inc: Vec<FundamentalRow> = incoming
        .iter()
        .map(|r| Ok(FundamentalRow { items: items(r)? }))
        .collect::<PyResult<_>>()?;
    let merged = merge_fundamentals(&ex, &inc).map_err(merge_err)?;
    let snapshot = PyList::empty(py);
    for slot in &merged.rows {
        match slot {
            FundamentalSlot::Existing(i) => snapshot.append(&existing[*i])?,
            FundamentalSlot::Incoming(i) => snapshot.append(incoming[*i].copy()?)?,
            FundamentalSlot::Revised {
                incoming: i,
                revision,
                supersedes,
                fact_id,
            } => {
                let row = incoming[*i].copy()?;
                row.set_item("revision", *revision)?;
                row.set_item("supersedes", supersedes)?;
                row.set_item("fact_id", fact_id)?;
                snapshot.append(row)?;
            }
        }
    }
    let out = PyDict::new(py);
    out.set_item("snapshot", snapshot)?;
    out.set_item("added", merged.added)?;
    Ok(out)
}

// ── daily-ingest partition reads ───────────────────────────────────────────

/// `ingest_daily.py` `day_states`: `days` = `[(date_iso, the session's regular open ts_ns)]`;
/// `expected` = the explicit universe; `benchmark` = `(instrument_id, source_id, scope)`; `indexes` =
/// the market's other index instruments in that shape (their rows and markers are no stock evidence,
/// `scan::day_states`). Returns
/// `[(present, missing, bench_present)]` in `days` order. Each month partition is read once, in Rust;
/// an uncommitted one is `(False, [], False)` for its days. A day a stock source collected without
/// its `coverage:` marker is not present (`scan::DayState::present`, review E4-1). As in the original, a quarantined file is
/// not a refusal here — the job's commit path refuses it. A row counts for the session its label
/// falls on in the market's zone, whatever the label (`scan::day_states`).
#[pyfunction]
#[pyo3(signature = (root, market, days, *, expected=None, benchmark=None, indexes=None))]
fn bars_day_states(
    py: Python<'_>,
    root: &str,
    market: &str,
    days: Vec<(String, i64)>,
    expected: Option<Vec<String>>,
    benchmark: Option<(String, String, String)>,
    indexes: Option<Vec<(String, String, String)>>,
) -> PyResult<Vec<(bool, Vec<String>, bool)>> {
    let market_id =
        MarketId::from_code(market).map_err(|e| PyValueError::new_err(e.to_string()))?;
    let root_path = Path::new(root);
    let mut by_partition: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, (date_iso, _)) in days.iter().enumerate() {
        by_partition
            .entry(bars_partition_of(market_id, Timeframe::D1, date_iso)?)
            .or_default()
            .push(i);
    }
    let bench = benchmark
        .as_ref()
        .map(|(id, source, scope)| (id.as_str(), (source.as_str(), scope.as_str())));
    let indexes: Vec<(&str, (&str, &str))> = indexes
        .iter()
        .flatten()
        .map(|(id, source, scope)| (id.as_str(), (source.as_str(), scope.as_str())))
        .collect();
    let mut out = vec![(false, Vec::new(), false); days.len()];
    for (partition, indices) in by_partition {
        let dir = layout::partition_dir(root_path, DATASET, &partition).map_err(lake_err)?;
        if py
            .detach(|| layout::read_current(&dir))
            .map_err(lake_err)?
            .is_none()
        {
            continue;
        }
        let read = read_partition(py, root_path, &partition)?;
        let coverage = bar_coverage_of(&read.source_revisions).map_err(kernel_err)?;
        let collected = scan::provider_collections(&read.source_revisions);
        let mut rows: Vec<ScanRow<'_>> = Vec::new();
        for batch in &read.batches {
            let instrument = typed::<StringArray>(batch, "instrument_id")?;
            let ts = typed::<Int64Array>(batch, "ts_ns")?;
            let quality = typed::<StringArray>(batch, "quality")?;
            let source = typed::<StringArray>(batch, "source_id")?;
            let turnover = typed::<Int64Array>(batch, "turnover")?;
            let scale = typed::<UInt8Array>(batch, "price_scale")?;
            let revision = typed::<UInt32Array>(batch, "revision")?;
            for i in 0..batch.num_rows() {
                rows.push(ScanRow {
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
        let wanted: Vec<(String, i64)> = indices.iter().map(|&i| days[i].clone()).collect();
        let states = scan::day_states(
            &rows,
            &coverage,
            &collected,
            &wanted,
            expected.as_deref(),
            bench,
            &indexes,
            stock_data::calendar::market_tz(market_id),
        );
        for (&i, state) in indices.iter().zip(states) {
            out[i] = (state.present, state.missing, state.bench_present);
        }
    }
    Ok(out)
}

/// `backfill_krx_board.py`'s read of one partition: `None` when nothing is committed, else
/// `{"generation", "source_revisions", "quarantined": [{"path", "reason"}], "held": {ts_ns:
/// {instrument_id: {"close", "price_scale", "revision"}}}}` — the highest revision of each bar (the
/// first read of equal ones). The rows never cross into Python.
#[pyfunction]
fn bars_held_bars<'py>(
    py: Python<'py>,
    root: &str,
    market: &str,
    timeframe: &str,
    date_iso: &str,
) -> PyResult<Option<Bound<'py, PyDict>>> {
    let Some((_, read)) = crate::bars_io::read_optional(py, root, market, timeframe, date_iso)?
    else {
        return Ok(None);
    };
    let mut rows: Vec<HeldRow<'_>> = Vec::new();
    for batch in &read.batches {
        let instrument = typed::<StringArray>(batch, "instrument_id")?;
        let ts = typed::<Int64Array>(batch, "ts_ns")?;
        let close = typed::<Int64Array>(batch, "close")?;
        let scale = typed::<UInt8Array>(batch, "price_scale")?;
        let revision = typed::<UInt32Array>(batch, "revision")?;
        for i in 0..batch.num_rows() {
            rows.push(HeldRow {
                instrument_id: instrument.value(i),
                ts_ns: ts.value(i),
                close: close.value(i),
                price_scale: i64::from(scale.value(i)),
                revision: i64::from(revision.value(i)),
            });
        }
    }
    let held = PyDict::new(py);
    for (ts, slot) in scan::held_bars(&rows) {
        let inner = PyDict::new(py);
        for (instrument, bar) in slot {
            let row = PyDict::new(py);
            row.set_item("close", bar.close)?;
            row.set_item("price_scale", bar.price_scale)?;
            row.set_item("revision", bar.revision)?;
            inner.set_item(instrument, row)?;
        }
        held.set_item(ts, inner)?;
    }
    let quarantined = PyList::empty(py);
    for (path, reason) in &read.quarantined {
        let q = PyDict::new(py);
        q.set_item("path", path)?;
        q.set_item("reason", reason)?;
        quarantined.append(q)?;
    }
    let out = PyDict::new(py);
    out.set_item("generation", read.generation)?;
    out.set_item("source_revisions", read.source_revisions.clone())?;
    out.set_item("quarantined", quarantined)?;
    out.set_item("held", held)?;
    Ok(Some(out))
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(events_merge, m)?)?;
    m.add_function(wrap_pyfunction!(features_merge, m)?)?;
    m.add_function(wrap_pyfunction!(immutable_events_merge, m)?)?;
    m.add_function(wrap_pyfunction!(fundamentals_merge, m)?)?;
    m.add_function(wrap_pyfunction!(bars_day_states, m)?)?;
    m.add_function(wrap_pyfunction!(bars_held_bars, m)?)?;
    Ok(())
}
