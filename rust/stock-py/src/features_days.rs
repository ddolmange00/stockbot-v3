//! Feature partitions read as days, not rows (lead 2026-10-14, Python memory inventory #18):
//! `data_completeness` turned a whole features month partition (`kr_est` ~166k rows, `kr_status`
//! ~115k) into a list of dicts to keep its distinct days. Each function here reads the partition's
//! committed generation in Rust — sha256-verified, as `lake_read_features` — refuses one with a
//! quarantined file (the probe's rule: a partial read is no measurement), and hands Python only
//! days (`YYYY-MM-DD`) and ids.
//!
//! A row's day is its `ts_ns` shifted by `utc_offset_s`: 0 = the UTC day (the probe's `_utc_day`),
//! 32400 = Korea's (`datetime.fromtimestamp(ts, Asia/Seoul)` — no daylight saving). `start` and
//! `end` (`YYYY-MM-DD`, inclusive) bound the days kept. `None` = nothing committed in the partition
//! (the probe's empty read).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use arrow::array::{Array, Float64Array, Int64Array, RecordBatch, StringArray};
use arrow::datatypes::DataType;
use chrono::{DateTime, NaiveDate};
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PySet};
use stock_domain::lake as domain_lake;
use stock_lake::error::LakeError;
use stock_lake::reader::{ReadOutcome, StringEq, Verify};

use crate::lake_io::{lake_arg_err, lake_err};

const NANOS_PER_SECOND: i64 = 1_000_000_000;
const SECONDS_PER_DAY: i64 = 86_400;

/// The window of days kept, as day numbers since 1970-01-01.
struct Window {
    first: i64,
    last: i64,
    offset_s: i64,
}

impl Window {
    fn parse(start: &str, end: &str, offset_s: i64) -> PyResult<Window> {
        let number = |text: &str| -> PyResult<i64> {
            let date = NaiveDate::parse_from_str(text, "%Y-%m-%d").map_err(|_| {
                PyValueError::new_err(format!("{text:?} 은 YYYY-MM-DD 날짜가 아니다"))
            })?;
            Ok(date.signed_duration_since(NaiveDate::default()).num_days())
        };
        if !(-SECONDS_PER_DAY..=SECONDS_PER_DAY).contains(&offset_s) {
            return Err(PyValueError::new_err(format!(
                "utc_offset_s {offset_s} 는 하루 안의 시차가 아니다"
            )));
        }
        Ok(Window {
            first: number(start)?,
            last: number(end)?,
            offset_s,
        })
    }

    /// The day number of `ts_ns`, when it is inside the window.
    fn day(&self, ts_ns: i64) -> Option<i64> {
        let day = (ts_ns.div_euclid(NANOS_PER_SECOND) + self.offset_s).div_euclid(SECONDS_PER_DAY);
        (self.first..=self.last).contains(&day).then_some(day)
    }
}

/// `YYYY-MM-DD` of a day number.
fn day_text(day: i64) -> PyResult<String> {
    day.checked_mul(SECONDS_PER_DAY)
        .and_then(|seconds| DateTime::from_timestamp(seconds, 0))
        .map(|at| at.date_naive().format("%Y-%m-%d").to_string())
        .ok_or_else(|| PyValueError::new_err(format!("날짜 번호 {day} 가 범위 밖")))
}

fn days_set<'py>(py: Python<'py>, days: &BTreeSet<i64>) -> PyResult<Bound<'py, PySet>> {
    let set = PySet::empty(py)?;
    for day in days {
        set.add(day_text(*day)?)?;
    }
    Ok(set)
}

/// The batches of a read, or `None` when nothing is committed; a quarantined file refuses it.
fn whole(
    partition: &str,
    read: Result<ReadOutcome, LakeError>,
) -> PyResult<Option<Vec<RecordBatch>>> {
    let outcome = match read {
        Ok(outcome) => outcome,
        Err(LakeError::NotCommitted { .. }) => return Ok(None),
        Err(err @ LakeError::InvalidArgument { .. }) => return Err(lake_arg_err(err)),
        Err(err) => return Err(lake_err(err)),
    };
    if !outcome.quarantined.is_empty() {
        return Err(PyRuntimeError::new_err(format!(
            "{}/{partition}: 격리된 파일이 있거나 읽는 사이 generation 이 바뀌었다",
            domain_lake::FEATURES_DATASET
        )));
    }
    Ok(Some(outcome.batches))
}

/// The committed generation of `features/partition` (every row).
fn read_all(py: Python<'_>, root: &str, partition: &str) -> PyResult<Option<Vec<RecordBatch>>> {
    let root = Path::new(root);
    let read = py.detach(|| {
        stock_lake::read_partition(
            root,
            domain_lake::FEATURES_DATASET,
            partition,
            Verify::Sha256,
        )
    });
    whole(partition, read)
}

/// The committed generation of `features/partition`, only the rows of `feature_id` (row groups whose
/// statistics cannot hold it are not decoded — `stock_lake::read_partition_where`).
fn read_feature(
    py: Python<'_>,
    root: &str,
    partition: &str,
    feature_id: &str,
) -> PyResult<Option<Vec<RecordBatch>>> {
    let root = Path::new(root);
    let read = py.detach(|| {
        stock_lake::read_partition_where(
            root,
            domain_lake::FEATURES_DATASET,
            partition,
            Verify::Sha256,
            StringEq {
                column: "feature_id",
                value: feature_id,
            },
        )
    });
    whole(partition, read)
}

/// A `Utf8` column of `batch` (cast when it was read as another string type).
fn text(batch: &RecordBatch, name: &str) -> PyResult<StringArray> {
    let column = batch
        .column_by_name(name)
        .ok_or_else(|| PyRuntimeError::new_err(format!("features 파티션에 {name} 열이 없다")))?;
    let cast = arrow::compute::cast(column, &DataType::Utf8)
        .map_err(|err| PyRuntimeError::new_err(format!("{name}: {err}")))?;
    cast.as_any()
        .downcast_ref::<StringArray>()
        .cloned()
        .ok_or_else(|| PyRuntimeError::new_err(format!("{name} 이 문자열로 바뀌지 않았다")))
}

fn int64<'a>(batch: &'a RecordBatch, name: &str) -> PyResult<&'a Int64Array> {
    batch
        .column_by_name(name)
        .and_then(|column| column.as_any().downcast_ref::<Int64Array>())
        .ok_or_else(|| {
            PyRuntimeError::new_err(format!("features 파티션의 {name} 열이 Int64 가 아니다"))
        })
}

fn float64<'a>(batch: &'a RecordBatch, name: &str) -> PyResult<&'a Float64Array> {
    batch
        .column_by_name(name)
        .and_then(|column| column.as_any().downcast_ref::<Float64Array>())
        .ok_or_else(|| {
            PyRuntimeError::new_err(format!("features 파티션의 {name} 열이 Float64 가 아니다"))
        })
}

/// A row whose quality is `MISSING` (a null quality is not — the probe's `row.get("quality") != "MISSING"`).
fn missing(quality: &StringArray, i: usize) -> bool {
    !quality.is_null(i) && quality.value(i) == "MISSING"
}

/// `market_feature_days`: feature id → the days in the window with a row of it (`skip_missing` =
/// leave out rows whose quality is `MISSING`). `None` = nothing committed.
#[pyfunction]
#[pyo3(signature = (root, partition, start, end, *, utc_offset_s=0, skip_missing=true))]
fn features_feature_days<'py>(
    py: Python<'py>,
    root: &str,
    partition: &str,
    start: &str,
    end: &str,
    utc_offset_s: i64,
    skip_missing: bool,
) -> PyResult<Option<Bound<'py, PyDict>>> {
    let window = Window::parse(start, end, utc_offset_s)?;
    let Some(batches) = read_all(py, root, partition)? else {
        return Ok(None);
    };
    let mut by_feature: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
    for batch in &batches {
        let ts = int64(batch, "ts_ns")?;
        let feature = text(batch, "feature_id")?;
        let quality = text(batch, "quality")?;
        for i in 0..batch.num_rows() {
            let Some(day) = window.day(ts.value(i)) else {
                continue;
            };
            if skip_missing && missing(&quality, i) {
                continue;
            }
            by_feature
                .entry(feature.value(i).to_owned())
                .or_default()
                .insert(day);
        }
    }
    let out = PyDict::new(py);
    for (feature, days) in &by_feature {
        out.set_item(feature, days_set(py, days)?)?;
    }
    Ok(Some(out))
}

/// `instrument_set_days`: the days in the window with any row (any quality). `None` = nothing
/// committed.
#[pyfunction]
#[pyo3(signature = (root, partition, start, end, *, utc_offset_s=0))]
fn features_set_days<'py>(
    py: Python<'py>,
    root: &str,
    partition: &str,
    start: &str,
    end: &str,
    utc_offset_s: i64,
) -> PyResult<Option<Bound<'py, PySet>>> {
    let window = Window::parse(start, end, utc_offset_s)?;
    let Some(batches) = read_all(py, root, partition)? else {
        return Ok(None);
    };
    let mut days = BTreeSet::new();
    for batch in &batches {
        let ts = int64(batch, "ts_ns")?;
        for i in 0..batch.num_rows() {
            if let Some(day) = window.day(ts.value(i)) {
                days.insert(day);
            }
        }
    }
    Ok(Some(days_set(py, &days)?))
}

/// `halted`: the rows of `feature_id` in the window — `{"seen": {day…}, "matched": {day: {instrument…}}}`:
/// every day with such a row, and per day the instruments whose row is not `MISSING` and whose
/// `value` equals `value` (`kr_status`'s halted code 58). `None` = nothing committed.
#[pyfunction]
#[pyo3(signature = (root, partition, feature_id, value, start, end, *, utc_offset_s=0))]
#[allow(clippy::too_many_arguments)]
fn features_value_days<'py>(
    py: Python<'py>,
    root: &str,
    partition: &str,
    feature_id: &str,
    value: f64,
    start: &str,
    end: &str,
    utc_offset_s: i64,
) -> PyResult<Option<Bound<'py, PyDict>>> {
    let window = Window::parse(start, end, utc_offset_s)?;
    let Some(batches) = read_feature(py, root, partition, feature_id)? else {
        return Ok(None);
    };
    let mut seen = BTreeSet::new();
    let mut matched: BTreeMap<i64, BTreeSet<String>> = BTreeMap::new();
    for batch in &batches {
        let ts = int64(batch, "ts_ns")?;
        let feature = text(batch, "feature_id")?;
        let quality = text(batch, "quality")?;
        let values = float64(batch, "value")?;
        let instrument = text(batch, "instrument_id")?;
        for i in 0..batch.num_rows() {
            // The filtered read keeps the feature's rows; checked again so a reader that did not
            // filter (no statistics) cannot widen the answer.
            if feature.value(i) != feature_id {
                continue;
            }
            let Some(day) = window.day(ts.value(i)) else {
                continue;
            };
            seen.insert(day);
            if !missing(&quality, i) && !values.is_null(i) && values.value(i) == value {
                matched
                    .entry(day)
                    .or_default()
                    .insert(instrument.value(i).to_owned());
            }
        }
    }
    let out = PyDict::new(py);
    out.set_item("seen", days_set(py, &seen)?)?;
    let by_day = PyDict::new(py);
    for (day, ids) in &matched {
        let set = PySet::empty(py)?;
        for id in ids {
            set.add(id)?;
        }
        by_day.set_item(day_text(*day)?, set)?;
    }
    out.set_item("matched", by_day)?;
    Ok(Some(out))
}

/// Registers the functions in `stockcore`.
pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(features_feature_days, m)?)?;
    m.add_function(wrap_pyfunction!(features_set_days, m)?)?;
    m.add_function(wrap_pyfunction!(features_value_days, m)?)?;
    Ok(())
}
