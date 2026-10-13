//! Kernel-merged canonical rows: read → merge → commit in one call (`stockcore.merge_snapshot_commit`,
//! lead 46 2026-10-13 memory inventory #3 — the events, SEC events and DART fundamentals part).
//!
//! `ingest_kr_events.commit_partition_events`, `ingest_events`, `ingest_fundamentals` and
//! `_open_commit.commit_partition` (events) read the committed generation into Python dicts
//! (`lake_read_rows`), handed them to a kernel merge binding (`events_merge`,
//! `immutable_events_merge`, `fundamentals_merge` — `merge_io.rs`), which read them back into kernel
//! rows, and sent the whole snapshot back to `lake_commit_rows`. Here the committed generation stays
//! Arrow: its kernel rows are read from the columns — the cells `lake_read_rows` handed Python
//! (`lake_io::batch_to_rows`: dates as ISO text, digests as hex, the integer types as `int`), read as
//! `merge_io` read those dicts — and merged by the same `stock_data::rows_merge` kernel. The appended
//! rows are the caller's dicts, copied or with their revision columns replaced exactly where the dict
//! bindings did; the next generation is the committed batch and the appended rows interleaved in the
//! kernel's snapshot order, committed through `lake_commit_rows`' own path (`commit_batch`). Only the
//! appended rows go back to Python.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;

use arrow::array::{
    Array, ArrayRef, BooleanArray, Date32Array, FixedSizeBinaryArray, Float64Array, Int32Array,
    Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array,
};
use arrow::compute::{concat_batches, interleave_record_batch};
use arrow::datatypes::{DataType, Schema};
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use stock_data::rows_merge::events::{EventRow, EventSlot, Regress, merge_events};
use stock_data::rows_merge::fundamentals::{FundamentalRow, FundamentalSlot, merge_fundamentals};
use stock_data::rows_merge::immutable::{ImmutableRow, ImmutableSlot, merge_immutable};
use stock_data::rows_merge::scalar::Scalar;
use stock_domain::canonical as domain_canonical;
use stock_lake::error::LakeError;
use stock_lake::layout;
use stock_lake::reader::Verify;

use crate::lake_io::{
    RowsCommit, canonical_binding, commit_batch, encode_digest, lake_arg_err, lake_err,
    rows_to_batch, validate_rows_arg,
};
use crate::merge_io::{
    detail_status_of, dicts, event_row, immutable_row, items, merge_err, regress_of,
};

/// `payload_sha256`'s width (`lake_io`'s `FixedSizeBinary(32)` digest columns).
const DIGEST_BYTES: i32 = 32;

/// Which kernel merges the partition.
#[derive(Clone, Copy)]
enum Rule {
    /// `normalize/events.py` `merge_events` (`ingest_kr_events`, `_open_commit` events).
    Events(Regress),
    /// `ingest_events.py` `merge_rows` (SEC events: a replay must carry the same content).
    Immutable,
    /// `ingest_fundamentals.py` `merge_rows` (DART as-filed facts).
    DartFundamentals,
}

fn rule_of(rule: &str, dataset: &str, regress: Option<&str>) -> PyResult<Rule> {
    let (picked, wants) = match rule {
        "events" => (Rule::Events(regress_of(regress)?), "events"),
        "immutable_events" => (Rule::Immutable, "events"),
        "dart_fundamentals" => (Rule::DartFundamentals, "fundamentals"),
        other => {
            return Err(PyValueError::new_err(format!(
                "rule {other:?} 는 events|immutable_events|dart_fundamentals 밖이다"
            )));
        }
    };
    if regress.is_some() && !matches!(picked, Rule::Events(_)) {
        return Err(PyValueError::new_err(format!(
            "regress 는 events 규칙에만 쓴다 — rule {rule:?}"
        )));
    }
    if dataset != wants {
        return Err(PyValueError::new_err(format!(
            "rule {rule:?} 는 {wants} 의 병합이다 — dataset {dataset:?} 아님"
        )));
    }
    Ok(picked)
}

fn arrow_err(err: arrow::error::ArrowError) -> PyErr {
    PyRuntimeError::new_err(err.to_string())
}

// ── the committed generation ───────────────────────────────────────────────

/// A partition's committed generation as one batch of the contract schema.
struct Committed {
    generation: Option<u64>,
    batch: RecordBatch,
    source_revisions: Vec<String>,
}

/// Reads the generation `CURRENT` names (an empty batch when nothing is committed). A quarantined
/// file is a `RuntimeError` — the originals refused to merge onto a partial read.
fn read_committed(
    py: Python<'_>,
    root: &str,
    dataset: &str,
    partition: &str,
    contract: &Arc<Schema>,
) -> PyResult<Committed> {
    let root_path = Path::new(root);
    let dir = layout::partition_dir(root_path, dataset, partition).map_err(lake_arg_err)?;
    let Some(generation) = py.detach(|| layout::read_current(&dir)).map_err(lake_err)? else {
        return Ok(Committed {
            generation: None,
            batch: RecordBatch::new_empty(contract.clone()),
            source_revisions: Vec::new(),
        });
    };
    let (outcome, source_revisions) = py
        .detach(|| {
            let outcome = stock_lake::reader::read_generation(
                root_path,
                dataset,
                partition,
                generation,
                Verify::Sha256,
            )?;
            let manifest =
                stock_lake::reader::read_manifest_at(root_path, dataset, partition, generation)?;
            Ok::<_, LakeError>((outcome, manifest.source_revisions().to_vec()))
        })
        .map_err(lake_err)?;
    if !outcome.quarantined.is_empty() {
        return Err(PyRuntimeError::new_err(format!(
            "{partition}: 격리된 파일이 있거나 읽는 사이 generation 이 바뀌었다(generation {generation})"
        )));
    }
    // One schema for the interleave: the contract's (a file's own schema may carry metadata).
    let batches = outcome
        .batches
        .iter()
        .map(|batch| RecordBatch::try_new(contract.clone(), batch.columns().to_vec()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(arrow_err)?;
    let batch = concat_batches(contract, &batches).map_err(arrow_err)?;
    Ok(Committed {
        generation: Some(generation),
        batch,
        source_revisions,
    })
}

// ── committed rows as kernel rows ──────────────────────────────────────────

fn typed<'a, T: Array + 'static>(batch: &'a RecordBatch, name: &str) -> PyResult<&'a T> {
    batch
        .column_by_name(name)
        .and_then(|array| array.as_any().downcast_ref::<T>())
        .ok_or_else(|| PyRuntimeError::new_err(format!("열 {name} 이 없거나 계약 타입이 아니다")))
}

/// A non-nullable column's cell (`batch_to_rows` refused a null there too).
fn required(array: &dyn Array, name: &str, index: usize) -> PyResult<()> {
    if array.is_null(index) {
        return Err(PyRuntimeError::new_err(format!(
            "{name}[{index}] 가 null 이다 — 비-nullable 열이다"
        )));
    }
    Ok(())
}

fn iso_date(days: i32, name: &str, index: usize) -> PyResult<String> {
    domain_canonical::date32_to_iso(days)
        .map_err(|err| PyRuntimeError::new_err(format!("{name}[{index}] = {days}: {err}")))
}

fn cells_of<A: Array + 'static>(
    array: &ArrayRef,
    name: &str,
    cell: impl Fn(&A, usize) -> PyResult<Scalar>,
) -> PyResult<Vec<Scalar>> {
    let values = array
        .as_any()
        .downcast_ref::<A>()
        .ok_or_else(|| PyRuntimeError::new_err(format!("{name} 열이 계약 타입이 아니다")))?;
    (0..values.len())
        .map(|i| {
            if values.is_null(i) {
                Ok(Scalar::Null)
            } else {
                cell(values, i)
            }
        })
        .collect()
}

/// One column's cells as `merge_io::scalar` read the `lake_read_rows` dict values: `Utf8` → `str`,
/// the integer types → `int`, `Float64` → `float`, `Boolean` → `bool`, `Date32` → the ISO date,
/// `FixedSizeBinary(32)` → lowercase hex, null → `None`.
fn column_cells(array: &ArrayRef, name: &str) -> PyResult<Vec<Scalar>> {
    match array.data_type() {
        DataType::Utf8 => {
            cells_of::<StringArray>(array, name, |a, i| Ok(Scalar::Str(a.value(i).to_string())))
        }
        DataType::Int64 => cells_of::<Int64Array>(array, name, |a, i| Ok(Scalar::Int(a.value(i)))),
        DataType::Int32 => {
            cells_of::<Int32Array>(array, name, |a, i| Ok(Scalar::Int(i64::from(a.value(i)))))
        }
        DataType::UInt8 => {
            cells_of::<UInt8Array>(array, name, |a, i| Ok(Scalar::Int(i64::from(a.value(i)))))
        }
        DataType::UInt32 => {
            cells_of::<UInt32Array>(array, name, |a, i| Ok(Scalar::Int(i64::from(a.value(i)))))
        }
        DataType::Float64 => {
            cells_of::<Float64Array>(array, name, |a, i| Ok(Scalar::Float(a.value(i))))
        }
        DataType::Boolean => {
            cells_of::<BooleanArray>(array, name, |a, i| Ok(Scalar::Bool(a.value(i))))
        }
        DataType::Date32 => cells_of::<Date32Array>(array, name, |a, i| {
            iso_date(a.value(i), name, i).map(Scalar::Str)
        }),
        DataType::FixedSizeBinary(DIGEST_BYTES) => {
            cells_of::<FixedSizeBinaryArray>(array, name, |a, i| {
                Ok(Scalar::Str(encode_digest(a.value(i))))
            })
        }
        other => Err(PyRuntimeError::new_err(format!(
            "{name} 열의 Arrow 타입 {other:?} 은 병합 칸으로 읽지 못한다"
        ))),
    }
}

/// Every committed row as the `row.items()` of its `lake_read_rows` dict (schema order).
fn item_rows(batch: &RecordBatch) -> PyResult<Vec<Vec<(String, Scalar)>>> {
    let schema = batch.schema();
    let mut columns = Vec::with_capacity(schema.fields().len());
    for (field, array) in schema.fields().iter().zip(batch.columns()) {
        columns.push((
            field.name().clone(),
            column_cells(array, field.name())?.into_iter(),
        ));
    }
    let mut rows = Vec::with_capacity(batch.num_rows());
    for index in 0..batch.num_rows() {
        let mut row = Vec::with_capacity(columns.len());
        for (name, cells) in &mut columns {
            let value = cells
                .next()
                .ok_or_else(|| PyRuntimeError::new_err(format!("{name}[{index}] 가 없다")))?;
            row.push((name.clone(), value));
        }
        rows.push(row);
    }
    Ok(rows)
}

fn cell_of<'a>(row: &'a [(String, Scalar)], name: &str, index: usize) -> PyResult<&'a Scalar> {
    row.iter()
        .find(|(column, _)| column == name)
        .map(|(_, value)| value)
        .ok_or_else(|| PyRuntimeError::new_err(format!("커밋된 행 {index} 에 {name} 열이 없다")))
}

fn cell_text(row: &[(String, Scalar)], name: &str, index: usize) -> PyResult<String> {
    cell_of(row, name, index)?
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| PyRuntimeError::new_err(format!("{name}[{index}] 가 문자열이 아니다")))
}

/// The committed rows as `merge_io::event_row` read their dicts.
fn event_rows(batch: &RecordBatch, dart: bool) -> PyResult<Vec<EventRow>> {
    let source_id = typed::<StringArray>(batch, "source_id")?;
    let source_event_id = typed::<StringArray>(batch, "source_event_id")?;
    let event_kind = typed::<StringArray>(batch, "event_kind")?;
    let event_id = typed::<StringArray>(batch, "event_id")?;
    let revision = typed::<UInt32Array>(batch, "revision")?;
    let digest = typed::<FixedSizeBinaryArray>(batch, "payload_sha256")?;
    let available_date = typed::<Date32Array>(batch, "available_date")?;
    let available_at = typed::<Int64Array>(batch, "available_at_ns")?;
    let payload = typed::<StringArray>(batch, "payload_json")?;
    let mut out = Vec::with_capacity(batch.num_rows());
    for i in 0..batch.num_rows() {
        required(source_id, "source_id", i)?;
        required(source_event_id, "source_event_id", i)?;
        required(event_kind, "event_kind", i)?;
        required(event_id, "event_id", i)?;
        required(revision, "revision", i)?;
        required(digest, "payload_sha256", i)?;
        let detail_status = if dart {
            required(payload, "payload_json", i)?;
            detail_status_of(payload.value(i))?
        } else {
            None
        };
        out.push(EventRow {
            source_id: source_id.value(i).to_string(),
            source_event_id: source_event_id.value(i).to_string(),
            event_kind: event_kind.value(i).to_string(),
            revision: i64::from(revision.value(i)),
            payload_sha256: encode_digest(digest.value(i)),
            event_id: event_id.value(i).to_string(),
            available_date: if available_date.is_null(i) {
                None
            } else {
                Some(iso_date(available_date.value(i), "available_date", i)?)
            },
            available_at_ns: (!available_at.is_null(i)).then(|| available_at.value(i)),
            detail_status,
        });
    }
    Ok(out)
}

/// The committed rows as `merge_io::immutable_row` read their dicts.
fn immutable_rows(batch: &RecordBatch) -> PyResult<Vec<ImmutableRow>> {
    let rows = item_rows(batch)?;
    let mut out = Vec::with_capacity(rows.len());
    for (index, row) in rows.into_iter().enumerate() {
        let key = (
            cell_text(&row, "source_id", index)?,
            cell_text(&row, "source_event_id", index)?,
            cell_text(&row, "event_kind", index)?,
        );
        let available_at_ns = cell_of(&row, "available_at_ns", index)?.clone();
        out.push(ImmutableRow {
            key,
            items: row,
            available_at_ns,
        });
    }
    Ok(out)
}

// ── merge plans ────────────────────────────────────────────────────────────

/// What a merge appends and the next generation's order.
struct Plan<'py> {
    /// The rows this call appends (dicts).
    added: Bound<'py, PyList>,
    /// The next generation in the kernel's snapshot order: `(0, i)` = committed row `i`,
    /// `(1, k)` = `added[k]`.
    picks: Vec<(usize, usize)>,
}

fn appended_pick(position: &HashMap<usize, usize>, incoming: usize) -> PyResult<(usize, usize)> {
    position.get(&incoming).map(|k| (1, *k)).ok_or_else(|| {
        PyRuntimeError::new_err(format!(
            "스냅샷의 새 행 rows[{incoming}] 이 추가 목록에 없다"
        ))
    })
}

/// `events_merge`: a new identity copied, a new revision copied with `revision`/`supersedes`/
/// `event_id` replaced; `added` in arrival order. Sets `reobserved`, `revised`, `held` on `out`.
fn plan_events<'py>(
    py: Python<'py>,
    base: &RecordBatch,
    incoming: &[Bound<'py, PyDict>],
    policy: Regress,
    out: &Bound<'py, PyDict>,
) -> PyResult<Plan<'py>> {
    let dart = policy == Regress::DartDetailStatus;
    let held_rows = event_rows(base, dart)?;
    let new_rows: Vec<EventRow> = incoming
        .iter()
        .map(|row| event_row(row, dart))
        .collect::<PyResult<_>>()?;
    let merged = merge_events(&held_rows, &new_rows, policy);
    drop(held_rows);
    let added = PyList::empty(py);
    let mut position: HashMap<usize, usize> = HashMap::with_capacity(merged.added.len());
    for slot in &merged.added {
        let (i, row) = match slot {
            EventSlot::Incoming(i) => (*i, incoming[*i].copy()?),
            EventSlot::Revised {
                incoming: i,
                revision,
                supersedes,
                event_id,
            } => {
                let row = incoming[*i].copy()?;
                row.set_item("revision", *revision)?;
                row.set_item("supersedes", supersedes)?;
                row.set_item("event_id", event_id)?;
                (*i, row)
            }
            EventSlot::Existing(i) => {
                return Err(PyRuntimeError::new_err(format!(
                    "병합이 커밋된 행 {i} 을 새 행으로 돌려줬다"
                )));
            }
        };
        position.insert(i, added.len());
        added.append(row)?;
    }
    let picks = merged
        .rows
        .iter()
        .map(|slot| match slot {
            EventSlot::Existing(i) => Ok((0, *i)),
            EventSlot::Incoming(i) | EventSlot::Revised { incoming: i, .. } => {
                appended_pick(&position, *i)
            }
        })
        .collect::<PyResult<Vec<_>>>()?;
    out.set_item("reobserved", merged.reobserved)?;
    out.set_item("revised", merged.revised)?;
    out.set_item("held", merged.held)?;
    Ok(Plan { added, picks })
}

/// `immutable_events_merge`: the appended rows are the caller's own objects, in arrival order.
fn plan_immutable<'py>(
    py: Python<'py>,
    base: &RecordBatch,
    incoming: &[Bound<'py, PyDict>],
) -> PyResult<Plan<'py>> {
    let held_rows = immutable_rows(base)?;
    let new_rows: Vec<ImmutableRow> = incoming
        .iter()
        .map(immutable_row)
        .collect::<PyResult<_>>()?;
    let merged = merge_immutable(&held_rows, &new_rows).map_err(merge_err)?;
    drop(held_rows);
    let mut fresh: Vec<usize> = merged
        .rows
        .iter()
        .filter_map(|slot| match slot {
            ImmutableSlot::Incoming(i) => Some(*i),
            ImmutableSlot::Existing(_) => None,
        })
        .collect();
    fresh.sort_unstable();
    let added = PyList::empty(py);
    let mut position: HashMap<usize, usize> = HashMap::with_capacity(fresh.len());
    for i in fresh {
        position.insert(i, added.len());
        added.append(&incoming[i])?;
    }
    let picks = merged
        .rows
        .iter()
        .map(|slot| match slot {
            ImmutableSlot::Existing(i) => Ok((0, *i)),
            ImmutableSlot::Incoming(i) => appended_pick(&position, *i),
        })
        .collect::<PyResult<Vec<_>>>()?;
    Ok(Plan { added, picks })
}

/// `fundamentals_merge`: a new fact copied, a new revision copied with `revision`/`supersedes`/
/// `fact_id` replaced; `added` in arrival order.
fn plan_fundamentals<'py>(
    py: Python<'py>,
    base: &RecordBatch,
    incoming: &[Bound<'py, PyDict>],
) -> PyResult<Plan<'py>> {
    let held_rows: Vec<FundamentalRow> = item_rows(base)?
        .into_iter()
        .map(|cells| FundamentalRow { items: cells })
        .collect();
    let new_rows: Vec<FundamentalRow> = incoming
        .iter()
        .map(|row| Ok(FundamentalRow { items: items(row)? }))
        .collect::<PyResult<_>>()?;
    let merged = merge_fundamentals(&held_rows, &new_rows).map_err(merge_err)?;
    drop(held_rows);
    let mut fresh: Vec<(usize, &FundamentalSlot)> = merged
        .rows
        .iter()
        .filter_map(|slot| match slot {
            FundamentalSlot::Existing(_) => None,
            FundamentalSlot::Incoming(i) | FundamentalSlot::Revised { incoming: i, .. } => {
                Some((*i, slot))
            }
        })
        .collect();
    fresh.sort_unstable_by_key(|(i, _)| *i);
    let added = PyList::empty(py);
    let mut position: HashMap<usize, usize> = HashMap::with_capacity(fresh.len());
    for (i, slot) in fresh {
        let row = incoming[i].copy()?;
        if let FundamentalSlot::Revised {
            revision,
            supersedes,
            fact_id,
            ..
        } = slot
        {
            row.set_item("revision", *revision)?;
            row.set_item("supersedes", supersedes)?;
            row.set_item("fact_id", fact_id)?;
        }
        position.insert(i, added.len());
        added.append(row)?;
    }
    let picks = merged
        .rows
        .iter()
        .map(|slot| match slot {
            FundamentalSlot::Existing(i) => Ok((0, *i)),
            FundamentalSlot::Incoming(i) | FundamentalSlot::Revised { incoming: i, .. } => {
                appended_pick(&position, *i)
            }
        })
        .collect::<PyResult<Vec<_>>>()?;
    Ok(Plan { added, picks })
}

// ── the binding ────────────────────────────────────────────────────────────

/// One partition's read → kernel merge → commit (see the module doc).
///
/// `rule` = `"events"` (`merge_events`, with `regress` = `None` or `"dart_detail_status"`),
/// `"immutable_events"` (SEC: a replay with other content is the kernel's `RuntimeError`) or
/// `"dart_fundamentals"` (a conflicting replay or an older filing is a `RuntimeError`); `dataset`
/// must be the rule's (`events` / `fundamentals`). Lineage = `revisions` ∪ the committed
/// generation's, sorted. `verify_unchanged` (DART): when nothing is appended, the committed rows in
/// the merge's order are committed again as the retry of the current generation (`expected_prev`
/// = current − 1) — the lake's idempotent check verifies writer, bytes and lineage and returns that
/// generation's summary, as `ingest_fundamentals` did.
///
/// Returns `{"base_generation", "added", "partition_rows", "source_revisions", "commit"}` (+
/// `"reobserved"`, `"revised"`, `"held"` for `events`): `added` = the appended rows (dicts),
/// `commit` = `lake_commit_rows`' summary, `None` when nothing was committed or `write=False`
/// (the next generation is then still validated by the commit's rules — the dry run's check).
#[pyfunction]
#[pyo3(signature = (
    root,
    dataset,
    partition,
    rows,
    revisions,
    *,
    rule,
    writer_id,
    write=true,
    regress=None,
    verify_unchanged=false,
))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn merge_snapshot_commit<'py>(
    py: Python<'py>,
    root: &str,
    dataset: &str,
    partition: &str,
    rows: &Bound<'py, PyAny>,
    revisions: Vec<String>,
    rule: &str,
    writer_id: &str,
    write: bool,
    regress: Option<&str>,
    verify_unchanged: bool,
) -> PyResult<Bound<'py, PyDict>> {
    let picked = rule_of(rule, dataset, regress)?;
    let (schema_version, key_column) = canonical_binding(dataset)?;
    let contract =
        Arc::new(stock_lake::schema::expected_schema(dataset, schema_version).map_err(lake_err)?);
    let incoming = dicts(rows, "rows")?;
    let Committed {
        generation,
        batch: base,
        source_revisions: committed_revisions,
    } = read_committed(py, root, dataset, partition, &contract)?;

    let out = PyDict::new(py);
    let plan = match picked {
        Rule::Events(policy) => plan_events(py, &base, &incoming, policy, &out)?,
        Rule::Immutable => plan_immutable(py, &base, &incoming)?,
        Rule::DartFundamentals => plan_fundamentals(py, &base, &incoming)?,
    };
    drop(incoming);
    let source_revisions: Vec<String> = revisions
        .into_iter()
        .chain(committed_revisions)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    out.set_item("base_generation", generation)?;
    out.set_item("added", &plan.added)?;
    out.set_item("partition_rows", plan.picks.len())?;
    out.set_item("source_revisions", &source_revisions)?;
    out.set_item("commit", py.None())?;

    let expected_prev = if !plan.added.is_empty() {
        generation.unwrap_or(0)
    } else if !verify_unchanged {
        return Ok(out);
    } else if let Some(current) = generation {
        current.checked_sub(1).ok_or_else(|| {
            PyRuntimeError::new_err(format!("{partition}: CURRENT 가 generation 0 을 가리킨다"))
        })?
    } else {
        // Nothing committed and nothing to append (no rows): the original's `lake_commit_rows([])`
        // refusal, word for word.
        rows_to_batch(&contract, PyList::empty(py).as_any())?;
        return Ok(out);
    };

    // The next generation: the committed batch and the appended rows, in the kernel's order.
    let next = if plan.added.is_empty() {
        interleave_record_batch(&[&base], &plan.picks).map_err(arrow_err)?
    } else {
        let appended = rows_to_batch(&contract, plan.added.as_any())?;
        interleave_record_batch(&[&base, &appended], &plan.picks).map_err(arrow_err)?
    };
    drop(base);

    if !write {
        let (batches, _) = stock_lake::commit::collapse_rows(dataset, &[next]).map_err(lake_err)?;
        validate_rows_arg(dataset, partition, &batches)?;
        return Ok(out);
    }
    let target = RowsCommit {
        root,
        dataset,
        schema_version,
        key_columns: &[key_column],
        partition,
        writer_id,
        source_revisions: &source_revisions,
        expected_prev,
        validate_before_collapse: false,
        append_only: false,
    };
    let summary = commit_batch(py, target, next, None)?;
    out.set_item("commit", summary)?;
    Ok(out)
}

/// Registers the binding.
pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(merge_snapshot_commit, m)?)?;
    Ok(())
}
