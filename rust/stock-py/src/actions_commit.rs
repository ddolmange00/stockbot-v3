//! The corporate-action ledger: read every committed partition of a market → merge → commit the
//! changed partitions in one call (`stockcore.corporate_actions_snapshot_commit`, memory inventory
//! §2 #20).
//!
//! `commit_corporate_actions` and `commit_fact_check_actions` read every
//! `corporate_actions/market=<M>/period=*` generation into Python dicts for
//! `normalize.corporate_actions.merge_actions` — the latest revision of a logical fact is looked up
//! across partitions (a restated row lands in its own contract partition, which can be another
//! year than the row it supersedes: DAT-13c) — and sent each changed partition's whole snapshot back
//! to `lake_commit_rows`. Here the committed generations stay Arrow: logical keys, contents and the
//! fact-check gate's terms are compared in Arrow's row format, the appended rows are the caller's
//! dicts (copied, or with `revision`/`supersedes`/`action_row_id` replaced exactly where
//! `merge_actions` replaced them), and each changed partition's next generation is its committed
//! batch plus its appended rows, sorted as `merge_actions` sorted them. Only the appended rows go
//! back to Python.
//!
//! The rule is `merge_actions`' (kept in Python as the parity tests' oracle):
//! * a logical fact = `(action_id, record_kind)`; its latest row = the highest revision over every
//!   committed partition (partitions in name order, rows in file order; of equal revisions the
//!   first);
//! * the content = every column but `action_row_id`, `revision`, `supersedes`; the same content as
//!   the latest row = unchanged;
//! * a latest row from the fact check (`source_id = fact_check`) is not restated by another source
//!   (`held_by_fact_check` — a source resending its event never reverts a correction);
//! * otherwise the next revision (`supersedes` = the latest row's id, `action_row_id` =
//!   `{action_id}:{action_kind}:r{revision}`) in the row's own partition; a new fact at revision 0
//!   in its partition;
//! * the same fact twice in one call is the caller's `ValueError`.
//!
//! Committed rows are never rewritten: a changed partition's next generation holds every committed
//! row, and each commit is a CAS on the generation this call read.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use arrow::array::{Array, Date32Array, RecordBatch, UInt64Array};
use arrow::compute::{SortColumn, concat_batches, lexsort_to_indices, take_record_batch};
use arrow::datatypes::Schema;
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use stock_domain::canonical as domain_canonical;
use stock_lake::error::LakeError;
use stock_lake::layout;
use stock_lake::reader::Verify;

use crate::lake_io::{
    RowsCommit, canonical_binding, commit_batch, lake_arg_err, lake_err, rows_to_batch,
    validate_rows_arg,
};
use crate::merge_io::dicts;
use crate::rows_commit::{arrow_err, as_i64, as_utf8, column, rows_of, text};

const DATASET: &str = domain_canonical::CORPORATE_ACTIONS_DATASET;
/// The columns a row's identity and lineage live in — not its content (`_LINEAGE_COLUMNS`).
const LINEAGE: [&str; 3] = ["action_row_id", "revision", "supersedes"];
/// `normalize.fact_check.SOURCE_ID`.
const FACT_CHECK: &str = "fact_check";
/// `commit_fact_check_actions._terms`: a fact-check row already in the ledger under any source.
const TERMS: [&str; 9] = [
    "instrument_id",
    "action_kind",
    "ex_date",
    "record_date",
    "pay_date",
    "ratio_num",
    "ratio_den",
    "cash_amount_raw",
    "cash_amount_scale",
];

/// One committed partition: where its rows sit in the ledger batch.
struct Held {
    partition: String,
    generation: u64,
    lineage: Vec<String>,
    start: usize,
    len: usize,
}

/// A changed partition's next generation.
struct Next {
    partition: String,
    batch: RecordBatch,
    expected_prev: u64,
    lineage: Vec<String>,
}

/// Every committed `corporate_actions/market=<market>/period=*` generation, in partition name
/// order, as one batch of the contract schema (`commit_corporate_actions.committed_partitions` +
/// `read_committed`). A quarantined file is a `RuntimeError`.
fn read_ledger(
    py: Python<'_>,
    root: &str,
    market: &str,
    contract: &Arc<Schema>,
) -> PyResult<(RecordBatch, Vec<Held>)> {
    let root_path = Path::new(root);
    let base = root_path.join(DATASET).join(format!("market={market}"));
    let mut names: Vec<String> = match std::fs::read_dir(&base) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .filter(|entry| entry.path().is_dir())
            .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
            .filter(|name| name.starts_with("period="))
            .collect(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(err) => {
            return Err(PyRuntimeError::new_err(format!(
                "{}: {err}",
                base.display()
            )));
        }
    };
    names.sort();
    let mut held = Vec::new();
    let mut batches = Vec::new();
    let mut start = 0;
    for name in names {
        let partition = format!("market={market}/{name}");
        let dir = layout::partition_dir(root_path, DATASET, &partition).map_err(lake_arg_err)?;
        let Some(generation) = py.detach(|| layout::read_current(&dir)).map_err(lake_err)? else {
            continue;
        };
        let (outcome, lineage) = py
            .detach(|| {
                let outcome = stock_lake::reader::read_generation(
                    root_path,
                    DATASET,
                    &partition,
                    generation,
                    Verify::Sha256,
                )?;
                let manifest = stock_lake::reader::read_manifest_at(
                    root_path, DATASET, &partition, generation,
                )?;
                Ok::<_, LakeError>((outcome, manifest.source_revisions().to_vec()))
            })
            .map_err(lake_err)?;
        if !outcome.quarantined.is_empty() {
            return Err(PyRuntimeError::new_err(format!(
                "{DATASET}/{partition} generation {generation} 에 검증 실패 파일 {}개 — 복구 \
                 전에는 읽지 않는다",
                outcome.quarantined.len()
            )));
        }
        let mut len = 0;
        for batch in &outcome.batches {
            len += batch.num_rows();
            batches.push(
                RecordBatch::try_new(contract.clone(), batch.columns().to_vec())
                    .map_err(arrow_err)?,
            );
        }
        held.push(Held {
            partition,
            generation,
            lineage,
            start,
            len,
        });
        start += len;
    }
    let ledger = concat_batches(contract, &batches).map_err(arrow_err)?;
    Ok((ledger, held))
}

fn dates<'a>(batch: &'a RecordBatch, name: &str) -> PyResult<&'a Date32Array> {
    column(batch, name)?
        .as_any()
        .downcast_ref::<Date32Array>()
        .ok_or_else(|| PyRuntimeError::new_err(format!("{name} 열이 계약 타입이 아니다")))
}

/// `merge_actions`' snapshot order: `(instrument_id, ex_date or record_date or "", action_row_id)`,
/// stable over the committed rows, then the appended ones (a missing date sorts first, as `""`).
fn snapshot(
    contract: &Arc<Schema>,
    committed: &RecordBatch,
    appended: &RecordBatch,
) -> PyResult<RecordBatch> {
    let both = concat_batches(contract, [committed, appended]).map_err(arrow_err)?;
    let ex = dates(&both, "ex_date")?;
    let record = dates(&both, "record_date")?;
    let day: Date32Array = (0..both.num_rows())
        .map(|i| {
            if !ex.is_null(i) {
                Some(ex.value(i))
            } else if !record.is_null(i) {
                Some(record.value(i))
            } else {
                None
            }
        })
        .collect();
    let keys = vec![
        SortColumn {
            values: column(&both, "instrument_id")?.clone(),
            options: None,
        },
        SortColumn {
            values: Arc::new(day),
            options: None,
        },
        SortColumn {
            values: column(&both, "action_row_id")?.clone(),
            options: None,
        },
        SortColumn {
            values: Arc::new(UInt64Array::from_iter_values(0..both.num_rows() as u64)),
            options: None,
        },
    ];
    let indices = lexsort_to_indices(&keys, None).map_err(arrow_err)?;
    take_record_batch(&both, &indices).map_err(arrow_err)
}

/// A KIS 예탁원 split or reverse split with an ex-date — what `split_filing_crosscheck` reads of
/// the ledger (`source_id`, `action_kind`, `instrument_id`, `ex_date`, `action_row_id`).
fn is_ksd_split(source: &str, kind: &str) -> bool {
    source == "kis_ksd" && matches!(kind, "SPLIT" | "REVERSE_SPLIT")
}

/// One market's corporate-action rows merged onto every committed partition and committed (see
/// the module doc).
///
/// `rows` = the candidates (dicts with every contract column); `partitions` = each candidate's
/// contract partition (`canonical_partition` of `partition_date`), or `None` when the row states
/// no date — refused (`ValueError`, `partition_date`'s words) only if the merge has to place it.
/// `revisions` = this run's lineage; each committed partition's lineage is added to it.
/// `gate = "fact_check"` first applies `commit_fact_check_actions.plan`'s gate: a correction
/// (an `action_id` not of the fact check's own `fact_check:` form) of a fact the ledger does not
/// hold is `refused`; a row whose terms (instrument, kind, ex/record/pay dates, ratio, cash) a
/// live latest row (not superseded) already states is `already` — neither is merged.
///
/// Every changed partition's next generation is validated by the commit's row rule before any is
/// written (`ValueError`). `write=False` stops there. Otherwise each is committed in partition
/// order with a CAS on the generation read; a commit that fails stops the rest and is reported in
/// `failed` (`{"partition", "error"}`), the ones before it in `commits`.
///
/// Returns `{"added": {partition: [rows]}, "unchanged", "revised": [row ids],
/// "held_by_fact_check": [row ids], "not_reproduced", "refused": [..], "already": [..],
/// "ksd_splits": [dicts], "commits": {partition: summary}, "failed"}`. `ksd_splits` = the committed
/// and appended KIS 예탁원 split / reverse-split rows with an ex-date, for the KR cross-check.
#[pyfunction]
#[pyo3(signature = (root, market, rows, partitions, revisions, *, writer_id, gate=None, write=true))]
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(crate) fn corporate_actions_snapshot_commit<'py>(
    py: Python<'py>,
    root: &str,
    market: &str,
    rows: &Bound<'py, PyAny>,
    partitions: Vec<Option<String>>,
    revisions: Vec<String>,
    writer_id: &str,
    gate: Option<&str>,
    write: bool,
) -> PyResult<Bound<'py, PyDict>> {
    if !matches!(market, "KR" | "US") {
        return Err(PyValueError::new_err(format!(
            "market {market:?} 은 KR|US 밖이다"
        )));
    }
    if gate.is_some_and(|g| g != FACT_CHECK) {
        return Err(PyValueError::new_err(format!(
            "gate {gate:?} 는 None|\"fact_check\" 밖이다"
        )));
    }
    let (schema_version, key_column) = canonical_binding(DATASET)?;
    let contract =
        Arc::new(stock_lake::schema::expected_schema(DATASET, schema_version).map_err(lake_err)?);
    let incoming = dicts(rows, "rows")?;
    if partitions.len() != incoming.len() {
        return Err(PyValueError::new_err(format!(
            "partitions {}개 ≠ rows {}개 — 행마다 파티션 하나",
            partitions.len(),
            incoming.len()
        )));
    }
    let inc = if incoming.is_empty() {
        RecordBatch::new_empty(contract.clone())
    } else {
        rows_to_batch(&contract, PyList::new(py, &incoming)?.as_any())?
    };
    let (ledger, held) = read_ledger(py, root, market, &contract)?;

    // The latest row of each logical fact, and the facts in their first-seen order.
    let key_names = vec!["action_id".to_string(), "record_kind".to_string()];
    let (key_l, key_i) = rows_of(&contract, &key_names, &ledger, &inc)?;
    let revision_l = as_i64(&ledger, "revision")?;
    let mut latest: HashMap<Box<[u8]>, usize> = HashMap::with_capacity(ledger.num_rows());
    let mut order: Vec<Box<[u8]>> = Vec::new();
    for i in 0..ledger.num_rows() {
        let key: Box<[u8]> = key_l.row(i).as_ref().into();
        match latest.entry(key) {
            Entry::Vacant(slot) => {
                order.push(slot.key().clone());
                slot.insert(i);
            }
            Entry::Occupied(mut slot) => {
                if revision_l.value(i) > revision_l.value(*slot.get()) {
                    slot.insert(i);
                }
            }
        }
    }
    let row_id_l = as_utf8(&ledger, "action_row_id")?;
    let source_l = as_utf8(&ledger, "source_id")?;

    // The fact-check gate.
    let mut keep: Vec<usize> = Vec::with_capacity(incoming.len());
    let (mut refused, mut already) = (Vec::<String>::new(), Vec::<String>::new());
    if gate.is_some() {
        let supersedes_l = as_utf8(&ledger, "supersedes")?;
        let superseded: HashSet<&str> = (0..ledger.num_rows())
            .filter(|&i| !supersedes_l.is_null(i) && !supersedes_l.value(i).is_empty())
            .map(|i| supersedes_l.value(i))
            .collect();
        let term_names: Vec<String> = TERMS.iter().map(|s| (*s).to_string()).collect();
        let (terms_l, terms_i) = rows_of(&contract, &term_names, &ledger, &inc)?;
        // `{terms: id for row in latest.values() if id not in superseded}` — of equal terms the last.
        let mut live: HashMap<Box<[u8]>, &str> = HashMap::new();
        for key in &order {
            let i = latest[key];
            let id = row_id_l.value(i);
            if !superseded.contains(id) {
                live.insert(terms_l.row(i).as_ref().into(), id);
            }
        }
        for (j, row) in incoming.iter().enumerate() {
            let action_id = text(row, "action_id")?;
            let corrects = !action_id.starts_with(&format!("{FACT_CHECK}:"));
            if corrects && !latest.contains_key(key_i.row(j).as_ref()) {
                refused.push(format!(
                    "{action_id}: 고칠 원장 행이 없다(커밋된 action_id 가 아님)"
                ));
                continue;
            }
            if let Some(id) = live.get(terms_i.row(j).as_ref()) {
                already.push(format!(
                    "{} {} {}: {id}",
                    text(row, "instrument_id")?,
                    text(row, "action_kind")?,
                    text(row, "ex_date")?
                ));
                continue;
            }
            keep.push(j);
        }
    } else {
        keep.extend(0..incoming.len());
    }

    // `merge_actions`.
    let content: Vec<String> = contract
        .fields()
        .iter()
        .map(|field| field.name().clone())
        .filter(|name| !LINEAGE.contains(&name.as_str()))
        .collect();
    let (content_l, content_i) = rows_of(&contract, &content, &ledger, &inc)?;
    let mut seen: HashSet<Box<[u8]>> = HashSet::with_capacity(keep.len());
    let mut added: BTreeMap<String, Vec<Bound<'py, PyDict>>> = BTreeMap::new();
    let mut unchanged = 0_usize;
    let (mut revised, mut held_by_fact_check) = (Vec::<String>::new(), Vec::<String>::new());
    for &j in &keep {
        let row = &incoming[j];
        let key: Box<[u8]> = key_i.row(j).as_ref().into();
        if !seen.insert(key.clone()) {
            return Err(PyValueError::new_err(format!(
                "한 정규화에 같은 논리 사실이 두 번: ('{}', '{}')",
                text(row, "action_id")?,
                text(row, "record_kind")?
            )));
        }
        let appended = match latest.get(&key).copied() {
            None => row.copy()?,
            Some(i) => {
                if content_l.row(i) == content_i.row(j) {
                    unchanged += 1;
                    continue;
                }
                if source_l.value(i) == FACT_CHECK && text(row, "source_id")? != FACT_CHECK {
                    held_by_fact_check.push(row_id_l.value(i).to_owned());
                    continue;
                }
                let revision = revision_l.value(i) + 1;
                let id = format!(
                    "{}:{}:r{revision}",
                    text(row, "action_id")?,
                    text(row, "action_kind")?
                );
                let next = row.copy()?;
                next.set_item("revision", revision)?;
                next.set_item("supersedes", row_id_l.value(i))?;
                next.set_item("action_row_id", id.as_str())?;
                revised.push(id);
                next
            }
        };
        let partition = partitions[j].clone().ok_or_else(|| {
            let id = text(&appended, "action_row_id").unwrap_or_default();
            PyValueError::new_err(format!(
                "{id}: 효력일도 알 수 있게 된 날도 없다 — 파티션 없음"
            ))
        })?;
        added.entry(partition).or_default().push(appended);
    }
    let not_reproduced = order.iter().filter(|key| !seen.contains(*key)).count();

    // The KR cross-check's ledger rows: committed, then appended.
    let ksd_splits = PyList::empty(py);
    {
        let kind_l = as_utf8(&ledger, "action_kind")?;
        let instrument_l = as_utf8(&ledger, "instrument_id")?;
        let ex_l = dates(&ledger, "ex_date")?;
        for i in 0..ledger.num_rows() {
            if ex_l.is_null(i) || !is_ksd_split(source_l.value(i), kind_l.value(i)) {
                continue;
            }
            let split = PyDict::new(py);
            split.set_item("source_id", source_l.value(i))?;
            split.set_item("action_kind", kind_l.value(i))?;
            split.set_item("instrument_id", instrument_l.value(i))?;
            split.set_item(
                "ex_date",
                domain_canonical::date32_to_iso(ex_l.value(i))
                    .map_err(|err| PyRuntimeError::new_err(format!("ex_date[{i}]: {err}")))?,
            )?;
            split.set_item("action_row_id", row_id_l.value(i))?;
            ksd_splits.append(split)?;
        }
        for row in added.values().flatten() {
            let has_ex = row
                .get_item("ex_date")?
                .is_some_and(|v| v.is_truthy().unwrap_or(false));
            if has_ex && is_ksd_split(&text(row, "source_id")?, &text(row, "action_kind")?) {
                let split = PyDict::new(py);
                for name in [
                    "source_id",
                    "action_kind",
                    "instrument_id",
                    "ex_date",
                    "action_row_id",
                ] {
                    split.set_item(name, row.get_item(name)?)?;
                }
                ksd_splits.append(split)?;
            }
        }
    }

    let out = PyDict::new(py);
    let added_out = PyDict::new(py);
    for (partition, rows) in &added {
        added_out.set_item(partition, PyList::new(py, rows)?)?;
    }
    out.set_item("added", added_out)?;
    out.set_item("unchanged", unchanged)?;
    out.set_item("revised", revised)?;
    out.set_item("held_by_fact_check", held_by_fact_check)?;
    out.set_item("not_reproduced", not_reproduced)?;
    out.set_item("refused", refused)?;
    out.set_item("already", already)?;
    out.set_item("ksd_splits", ksd_splits)?;
    let commits = PyDict::new(py);
    out.set_item("commits", &commits)?;
    out.set_item("failed", py.None())?;
    if added.is_empty() {
        return Ok(out);
    }

    // Every changed partition's next generation, judged by the commit's row rule before any is
    // written.
    let mut nexts: Vec<Next> = Vec::with_capacity(added.len());
    for (partition, rows) in &added {
        let place = held.iter().find(|h| &h.partition == partition);
        let committed = match place {
            Some(h) => ledger.slice(h.start, h.len),
            None => RecordBatch::new_empty(contract.clone()),
        };
        let appended = rows_to_batch(&contract, PyList::new(py, rows)?.as_any())?;
        let batch = snapshot(&contract, &committed, &appended)?;
        let (collapsed, _) =
            stock_lake::commit::collapse_rows(DATASET, std::slice::from_ref(&batch))
                .map_err(lake_err)?;
        validate_rows_arg(DATASET, partition, &collapsed)?;
        nexts.push(Next {
            partition: partition.clone(),
            batch,
            expected_prev: place.map_or(0, |h| h.generation),
            lineage: place.map(|h| h.lineage.clone()).unwrap_or_default(),
        });
    }
    drop(ledger);
    if !write {
        return Ok(out);
    }
    for next in nexts {
        let source_revisions: Vec<String> = revisions
            .iter()
            .cloned()
            .chain(next.lineage)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let target = RowsCommit {
            root,
            dataset: DATASET,
            schema_version,
            key_columns: &[key_column],
            partition: &next.partition,
            writer_id,
            source_revisions: &source_revisions,
            expected_prev: next.expected_prev,
            validate_before_collapse: false,
            append_only: false,
        };
        match commit_batch(py, target, next.batch, None) {
            Ok(summary) => commits.set_item(&next.partition, summary)?,
            Err(err) => {
                let failed = PyDict::new(py);
                failed.set_item("partition", &next.partition)?;
                failed.set_item(
                    "error",
                    format!("{}: {}", err.get_type(py).name()?, err.value(py)),
                )?;
                out.set_item("failed", failed)?;
                break;
            }
        }
    }
    Ok(out)
}

/// Registers the binding.
pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(corporate_actions_snapshot_commit, m)?)?;
    Ok(())
}
