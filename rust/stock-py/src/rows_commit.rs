//! Canonical rows: read → merge → commit in one call (`stockcore.rows_snapshot_commit`, lead 46
//! 2026-10-13 memory inventory #3).
//!
//! `stockbot_io.jobs._open_commit.commit_partition` read the committed generation into Python dicts,
//! merged there and sent the whole snapshot back to `lake_commit_rows` — `relations` `sec_nport`
//! 2026 is 1.75M rows, `investor_flows` 92 columns. Here the committed generation stays Arrow: the
//! merge reads its key, value and revision columns through Arrow's row format, the rows the merge
//! appends come from the caller's (small) incoming rows, and the next generation is the committed
//! batch plus the appended rows, sorted with a stable lexsort, committed through `lake_commit_rows`'
//! own path. Only the appended rows go back to Python.
//!
//! The rules are the Python originals', one [`Spec`] each (`_open_commit.py` `merge_*_rows`,
//! `normalize/relations.py` `merge_relations`): a logical key, the columns whose equality makes a
//! re-observation, the incoming order, the gates (a later revision already known → `held`; a coarser
//! bar source or resolution → `coarser`), whether a new row's revision is reset, the immutable row id and the final
//! sort. Equality is the Arrow encoding's (the lake's `batch_to_rows` ↔ `rows_to_batch` round trip
//! the Python compared through), except `daily_values`' value, compared as an exact decimal.

use std::collections::HashMap;
use std::sync::Arc;

use arrow::array::{Array, ArrayRef, Int64Array, RecordBatch, StringArray, UInt64Array};
use arrow::compute::{SortColumn, cast, concat_batches, lexsort_to_indices, take_record_batch};
use arrow::datatypes::{DataType, Schema};
use arrow::row::{RowConverter, Rows, SortField};
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use stock_lake::error::LakeError;
use stock_lake::layout;
use stock_lake::reader::Verify;

use crate::lake_io::{
    RowsCommit, canonical_binding, commit_batch, lake_arg_err, lake_err, rows_to_batch,
    validate_rows_arg,
};

/// The incoming rows' processing order.
#[derive(Clone, Copy)]
enum Order {
    /// As they came.
    Arrival,
    /// `(available_at_ns, instrument_id, session_date)`, stable.
    AvailableInstrumentSession,
    /// `(available_at_ns or 0, available_date or "", source_filing_id)`, stable (fundamentals).
    FundamentalsFiled,
}

/// What makes a re-observation.
#[derive(Clone, Copy)]
enum Compare {
    /// These columns all equal.
    Columns(&'static [&'static str]),
    /// `daily_values`: the exact decimal `value_raw × 10^-value_scale`, and these columns.
    DailyValue(&'static [&'static str]),
    /// `investor_flows`: `INVESTOR_FLOW_VALUES` (the source unit and 15 groups × 5 amounts).
    InvestorFlow,
    /// Every column (a receipt is never restated: a different one is refused).
    WholeRow,
}

/// The immutable row id of an appended row.
#[derive(Clone, Copy)]
enum IdKind {
    /// `src:market:instrument:session:metric:revision`.
    DailyValue,
    /// `src:market:instrument:session:revision` (investor flows, regular-session values).
    SourceMarketInstrumentSession,
    /// `market:instrument:session:r<revision>` (volume profiles, break verdicts).
    VolumeProfile,
    /// `market:instrument:session:method:r<revision>` (session deltas).
    SessionDelta,
    /// `src:series:session:<D or the snapshot ns>:r<revision>` (option chain observations,
    /// `stock_domain::canonical::options_chain_row_id`).
    OptionsChain,
    /// `src:fact:<sha256 of the identity json>`.
    Fundamentals,
    /// `src:<sha256(source_edge_id)[:24]>:<revision>` — recomputed for a restatement only.
    Relations,
    /// The row's own (receipts).
    Own,
}

/// One dataset's merge.
struct Spec {
    logical: &'static [&'static str],
    order: Order,
    compare: Compare,
    /// A new row's `revision`/`supersedes` are reset to `0`/`None` before it is judged.
    reset_new: bool,
    /// A row known at a later `available_at_ns` is not restated by an earlier one (`Some(true)` =
    /// a missing clock reads as 0).
    held: Option<bool>,
    /// The column whose coarser value never restates a finer one ([`rank_of`]): `volume_profiles`
    /// `bar_source`, `session_deltas` `resolution`.
    coarser: Option<&'static str>,
    /// A different row of the same key is refused, not restated (receipts).
    refuse_restatement: bool,
    id: IdKind,
    id_column: &'static str,
    sort: &'static [&'static str],
}

const INVESTOR_FLOW_GROUPS: [&str; 15] = [
    "foreign",
    "foreign_registered",
    "foreign_unregistered",
    "individual",
    "institution",
    "securities",
    "investment_trust",
    "private_fund",
    "bank",
    "insurance",
    "merchant_bank",
    "pension",
    "other_financial",
    "other_corporation",
    "other",
];

fn spec_of(dataset: &str) -> PyResult<Spec> {
    let spec = match dataset {
        "relations" => Spec {
            logical: &["source_id", "source_edge_id", "relation_kind"],
            order: Order::Arrival,
            compare: Compare::Columns(&[
                "weight_raw",
                "weight_scale",
                "attrs_sha256",
                "src_instrument_id",
                "dst_instrument_id",
                "source_relation_kind",
            ]),
            reset_new: false,
            held: None,
            coarser: None,
            refuse_restatement: false,
            id: IdKind::Relations,
            id_column: "edge_id",
            sort: &["source_edge_id", "relation_kind", "revision"],
        },
        "fundamentals" => Spec {
            logical: &[
                "instrument_id",
                "source_id",
                "metric_id",
                "fiscal_start",
                "fiscal_end",
                "fiscal_kind",
                "unit",
            ],
            order: Order::FundamentalsFiled,
            compare: Compare::Columns(&["value_raw", "value_scale", "currency"]),
            reset_new: false,
            held: Some(true),
            coarser: None,
            refuse_restatement: false,
            id: IdKind::Fundamentals,
            id_column: "fact_id",
            sort: &[
                "instrument_id",
                "fiscal_end",
                "metric_id",
                "revision",
                "fact_id",
            ],
        },
        "daily_values" => Spec {
            logical: &[
                "source_id",
                "market",
                "instrument_id",
                "session_date",
                "metric_id",
            ],
            order: Order::AvailableInstrumentSession,
            compare: Compare::DailyValue(&["volume", "basis", "currency"]),
            reset_new: true,
            held: Some(false),
            coarser: None,
            refuse_restatement: false,
            id: IdKind::DailyValue,
            id_column: "value_id",
            sort: &["instrument_id", "session_date", "metric_id", "revision"],
        },
        "investor_flows" => Spec {
            logical: &["source_id", "market", "instrument_id", "session_date"],
            order: Order::AvailableInstrumentSession,
            compare: Compare::InvestorFlow,
            reset_new: true,
            held: Some(false),
            coarser: None,
            refuse_restatement: false,
            id: IdKind::SourceMarketInstrumentSession,
            id_column: "flow_id",
            sort: &["instrument_id", "session_date", "revision"],
        },
        "volume_profiles" => Spec {
            logical: &["market", "instrument_id", "session_date"],
            order: Order::AvailableInstrumentSession,
            compare: Compare::Columns(&[
                "bar_source",
                "price_scale",
                "bin_width",
                "first_bin",
                "volumes",
                "total_volume",
                "session_bars",
                "first_bar_ns",
                "last_bar_ns",
                "quality",
            ]),
            reset_new: true,
            held: Some(false),
            coarser: Some("bar_source"),
            refuse_restatement: false,
            id: IdKind::VolumeProfile,
            id_column: "profile_id",
            sort: &["instrument_id", "session_date", "revision"],
        },
        // `merge_session_delta_rows`: one delta per ticker, session and method; the values are every
        // column but the ids, the clocks and `source_revision`. A coarser bar resolution (`M5`) never
        // restates a finer one (`M1`); a measured row (`S1`) only ever meets measured rows (the method
        // is in the key).
        "session_deltas" => Spec {
            logical: &["market", "instrument_id", "session_date", "method"],
            order: Order::AvailableInstrumentSession,
            compare: Compare::Columns(&[
                "resolution",
                "side_source",
                "buy_volume",
                "sell_volume",
                "other_volume",
                "path_high",
                "path_low",
                "units",
                "bars_volume",
                "first_unit_ns",
                "last_unit_ns",
                "rule",
                "source_id",
                "quality",
            ]),
            reset_new: true,
            held: Some(false),
            coarser: Some("resolution"),
            refuse_restatement: false,
            id: IdKind::SessionDelta,
            id_column: "delta_id",
            sort: &["instrument_id", "session_date", "method", "revision"],
        },
        // One observation per source, series, session and snapshot (`NULL` = the daily row); the
        // values are every column but the ids, the clocks and `source_revision` — a session the
        // exchange restated (another close, another open interest) is the next revision.
        "options_chain" => Spec {
            logical: &[
                "source_id",
                "instrument_id",
                "session_date",
                "observed_at_ns",
            ],
            order: Order::AvailableInstrumentSession,
            compare: Compare::Columns(&[
                "exchange_code",
                "decimal_scale",
                "close_raw",
                "open_raw",
                "high_raw",
                "low_raw",
                "bid_raw",
                "ask_raw",
                "theoretical_raw",
                "iv_raw",
                "delta_raw",
                "gamma_raw",
                "vega_raw",
                "theta_raw",
                "rho_raw",
                "underlying_raw",
                "volume",
                "open_interest",
                "open_interest_change",
                "null_reasons",
                "quality",
            ]),
            reset_new: true,
            held: Some(false),
            coarser: None,
            refuse_restatement: false,
            id: IdKind::OptionsChain,
            id_column: "row_id",
            sort: &[
                "session_date",
                "instrument_id",
                "observed_at_ns",
                "revision",
            ],
        },
        "regular_session_values" => Spec {
            logical: &["source_id", "market", "instrument_id", "session_date"],
            order: Order::AvailableInstrumentSession,
            compare: Compare::Columns(&[
                "regular_volume",
                "regular_value",
                "value_scale",
                "derivation",
                "daily_volume",
                "parts_gap",
                "regular_minutes",
                "extended_minutes",
                "rule",
            ]),
            reset_new: true,
            held: Some(false),
            coarser: None,
            refuse_restatement: false,
            id: IdKind::SourceMarketInstrumentSession,
            id_column: "row_id",
            sort: &["instrument_id", "session_date", "revision"],
        },
        // `commit_break_verdicts.merge`: a verdict checked again with the same reading is not
        // written again, a different reading is the next revision. The content is every column but
        // the key and the lineage (`verdict_id`, `source_revision`, `ingested_at_ns`, `revision`,
        // `supersedes`). The key's session names the partition, so this per-partition merge is the
        // job's cross-partition one.
        "break_verdicts" => Spec {
            logical: &["market", "instrument_id", "session_date"],
            order: Order::Arrival,
            compare: Compare::Columns(&[
                "ticker",
                "id_resolved_at",
                "verdict",
                "evidence_url",
                "evidence_kind",
                "evidence_summary",
                "confidence",
                "checker",
                "notes",
                "source_id",
                "checked_at_ns",
                "available_at_ns",
            ]),
            reset_new: false,
            held: None,
            coarser: None,
            refuse_restatement: false,
            id: IdKind::VolumeProfile,
            id_column: "verdict_id",
            sort: &["session_date", "instrument_id", "revision"],
        },
        "sec_fetch_receipts" | "dart_list_receipts" => Spec {
            logical: &["receipt_id"],
            order: Order::Arrival,
            compare: Compare::WholeRow,
            reset_new: false,
            held: None,
            coarser: None,
            refuse_restatement: true,
            id: IdKind::Own,
            id_column: "receipt_id",
            sort: &["receipt_id"],
        },
        other => {
            return Err(PyValueError::new_err(format!(
                "rows_snapshot_commit 은 {other} 의 병합 규칙을 갖지 않는다 (relations|fundamentals|\
                 daily_values|investor_flows|volume_profiles|session_deltas|options_chain|regular_session_values|\
                 break_verdicts|sec_fetch_receipts|dart_list_receipts)"
            )));
        }
    };
    Ok(spec)
}

/// `INVESTOR_FLOW_VALUES`: the source unit and the 15 groups × 5 amounts.
fn investor_flow_values() -> Vec<String> {
    let mut out = vec!["source_value_unit".to_string()];
    for group in INVESTOR_FLOW_GROUPS {
        for name in [
            "buy_qty",
            "sell_qty",
            "buy_value",
            "sell_value",
            "net_value",
        ] {
            out.push(format!("{group}_{name}"));
        }
    }
    out
}

pub(crate) fn column<'a>(batch: &'a RecordBatch, name: &str) -> PyResult<&'a ArrayRef> {
    batch
        .column_by_name(name)
        .ok_or_else(|| PyRuntimeError::new_err(format!("열 {name} 이 없다")))
}

pub(crate) fn as_i64(batch: &RecordBatch, name: &str) -> PyResult<Int64Array> {
    let array = cast(column(batch, name)?, &DataType::Int64).map_err(arrow_err)?;
    Ok(array
        .as_any()
        .downcast_ref::<Int64Array>()
        .expect("cast to Int64")
        .clone())
}

pub(crate) fn as_utf8(batch: &RecordBatch, name: &str) -> PyResult<StringArray> {
    let array = cast(column(batch, name)?, &DataType::Utf8).map_err(arrow_err)?;
    Ok(array
        .as_any()
        .downcast_ref::<StringArray>()
        .expect("cast to Utf8")
        .clone())
}

pub(crate) fn arrow_err(err: arrow::error::ArrowError) -> PyErr {
    PyRuntimeError::new_err(err.to_string())
}

/// Arrow's row format of `names` over both batches (one converter, so the bytes compare).
pub(crate) fn rows_of(
    schema: &Schema,
    names: &[String],
    a: &RecordBatch,
    b: &RecordBatch,
) -> PyResult<(Rows, Rows)> {
    let fields = names
        .iter()
        .map(|name| {
            schema
                .field_with_name(name)
                .map(|f| SortField::new(f.data_type().clone()))
                .map_err(|_| PyRuntimeError::new_err(format!("열 {name} 이 계약에 없다")))
        })
        .collect::<PyResult<Vec<_>>>()?;
    let converter = RowConverter::new(fields).map_err(arrow_err)?;
    let pick = |batch: &RecordBatch| -> PyResult<Vec<ArrayRef>> {
        names
            .iter()
            .map(|name| column(batch, name).cloned())
            .collect()
    };
    let ra = converter.convert_columns(&pick(a)?).map_err(arrow_err)?;
    let rb = converter.convert_columns(&pick(b)?).map_err(arrow_err)?;
    Ok((ra, rb))
}

/// `Decimal(raw).scaleb(-scale)` as `(raw, scale)` with trailing zeros stripped.
fn exact_decimal(raw: Option<i64>, scale: Option<i64>) -> Option<(i128, i64)> {
    let (mut raw, mut scale) = (i128::from(raw?), scale?);
    if raw == 0 {
        return Some((0, 0));
    }
    while scale > 0 && raw % 10 == 0 {
        raw /= 10;
        scale -= 1;
    }
    Some((raw, scale))
}

/// Where a known row is.
#[derive(Clone, Copy)]
enum Slot {
    Committed(usize),
    Incoming(usize),
}

struct Prev {
    slot: Slot,
    revision: i64,
    available_at: Option<i64>,
    rank: Option<u8>,
}

/// The fineness of a bar source or resolution: `M5` < `M1` < `S1` (a measured `S1` row never meets
/// a bar row — the method is in the `session_deltas` key — but it ranks without an error).
fn rank_of(source: &str) -> PyResult<u8> {
    match source {
        "M5" => Ok(0),
        "M1" => Ok(1),
        "S1" => Ok(2),
        other => Err(PyValueError::new_err(format!(
            "봉 원천·해상도 {other:?} 은 M5|M1|S1 밖이다"
        ))),
    }
}

/// `str(value)` of a dict cell (Python's f-string formatting of a str/int/date).
pub(crate) fn text(row: &Bound<'_, PyDict>, key: &str) -> PyResult<String> {
    match row.get_item(key)? {
        Some(value) => Ok(value.str()?.to_string()),
        None => Err(PyValueError::new_err(format!("{key} 키 누락"))),
    }
}

/// `canonical_rows_commit` — see the module doc. Returns `{"added", "notes", "partition_rows",
/// "commit"}`: `added` = the appended rows (dicts, with their `revision`/`supersedes`/id set), `commit`
/// = `lake_commit_rows`' summary, or `None` when nothing was appended or `write=False` (the next
/// generation is then still validated by the commit's rules, the dry run's check).
#[pyfunction]
#[pyo3(signature = (root, dataset, partition, rows, revisions, *, writer_id, write=true))]
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(crate) fn rows_snapshot_commit(
    py: Python<'_>,
    root: &str,
    dataset: &str,
    partition: &str,
    rows: &Bound<'_, PyAny>,
    revisions: Vec<String>,
    writer_id: &str,
    write: bool,
) -> PyResult<Py<PyDict>> {
    let spec = spec_of(dataset)?;
    let (schema_version, key_column) = canonical_binding(dataset)?;
    let contract =
        Arc::new(stock_lake::schema::expected_schema(dataset, schema_version).map_err(lake_err)?);

    // The incoming rows, each a shallow copy with the merge's own columns defaulted (the producers'
    // rows need not carry them; the Python merge set them on its copies too).
    let incoming: Vec<Bound<'_, PyDict>> = rows
        .try_iter()?
        .enumerate()
        .map(|(index, item)| {
            let item = item?;
            let row = item
                .cast::<PyDict>()
                .map_err(|_| PyValueError::new_err(format!("rows[{index}]: dict 가 아니다")))?
                .copy()?;
            let has = |name: &str| contract.field_with_name(name).is_ok();
            if spec.reset_new {
                row.set_item("revision", 0)?;
                row.set_item("supersedes", py.None())?;
            }
            if has("revision") && row.get_item("revision")?.is_none() {
                row.set_item("revision", 0)?;
            }
            if has("supersedes") && row.get_item("supersedes")?.is_none() {
                row.set_item("supersedes", py.None())?;
            }
            if row.get_item(spec.id_column)?.is_none() {
                row.set_item(spec.id_column, "")?;
            }
            Ok(row)
        })
        .collect::<PyResult<_>>()?;
    let inc_list = PyList::new(py, &incoming)?;
    let inc = rows_to_batch(&contract, inc_list.as_any())?;

    // The committed generation, as Arrow.
    let root_path = std::path::Path::new(root);
    let dir = layout::partition_dir(root_path, dataset, partition).map_err(lake_arg_err)?;
    let current = py.detach(|| layout::read_current(&dir)).map_err(lake_err)?;
    let (base, committed_revisions, expected_prev) = match current {
        None => (RecordBatch::new_empty(contract.clone()), Vec::new(), 0),
        Some(generation) => {
            let (outcome, held) = py
                .detach(|| {
                    let outcome = stock_lake::reader::read_generation(
                        root_path,
                        dataset,
                        partition,
                        generation,
                        Verify::Sha256,
                    )?;
                    let manifest = stock_lake::reader::read_manifest_at(
                        root_path, dataset, partition, generation,
                    )?;
                    Ok::<_, LakeError>((outcome, manifest.source_revisions().to_vec()))
                })
                .map_err(lake_err)?;
            if !outcome.quarantined.is_empty() {
                return Err(PyRuntimeError::new_err(format!(
                    "{partition}: 격리된 파일이 있거나 읽는 사이 generation 이 바뀌었다(generation {generation})"
                )));
            }
            let batches = outcome
                .batches
                .iter()
                .map(|batch| RecordBatch::try_new(contract.clone(), batch.columns().to_vec()))
                .collect::<Result<Vec<_>, _>>()
                .map_err(arrow_err)?;
            let base = concat_batches(&contract, &batches).map_err(arrow_err)?;
            (base, held, generation)
        }
    };

    // Keys, values, clocks.
    let logical: Vec<String> = spec.logical.iter().map(|s| (*s).to_string()).collect();
    let (key_base, key_inc) = rows_of(&contract, &logical, &base, &inc)?;
    let value_names: Vec<String> = match spec.compare {
        Compare::InvestorFlow => investor_flow_values(),
        Compare::Columns(names) | Compare::DailyValue(names) => {
            names.iter().map(|s| (*s).to_string()).collect()
        }
        Compare::WholeRow => contract.fields().iter().map(|f| f.name().clone()).collect(),
    };
    let (val_base, val_inc) = rows_of(&contract, &value_names, &base, &inc)?;
    let decimal = |batch: &RecordBatch| -> PyResult<Vec<Option<(i128, i64)>>> {
        let raw = as_i64(batch, "value_raw")?;
        let scale = as_i64(batch, "value_scale")?;
        Ok((0..batch.num_rows())
            .map(|i| {
                exact_decimal(
                    (!raw.is_null(i)).then(|| raw.value(i)),
                    (!scale.is_null(i)).then(|| scale.value(i)),
                )
            })
            .collect())
    };
    let (dec_base, dec_inc) = match spec.compare {
        Compare::DailyValue(_) => (decimal(&base)?, decimal(&inc)?),
        _ => (Vec::new(), Vec::new()),
    };
    // A dataset without revisions (receipts) reads every row at revision 0.
    let revisions_of = |batch: &RecordBatch| -> PyResult<Int64Array> {
        if contract.field_with_name("revision").is_ok() {
            as_i64(batch, "revision")
        } else {
            Ok(Int64Array::from(vec![0; batch.num_rows()]))
        }
    };
    let rev_base = revisions_of(&base)?;
    let clock = |batch: &RecordBatch| -> PyResult<Option<Int64Array>> {
        if spec.held.is_some() {
            Ok(Some(as_i64(batch, "available_at_ns")?))
        } else {
            Ok(None)
        }
    };
    let (avail_base, avail_inc) = (clock(&base)?, clock(&inc)?);
    let read_clock = |array: &Option<Int64Array>, i: usize| -> Option<i64> {
        array
            .as_ref()
            .and_then(|a| (!a.is_null(i)).then(|| a.value(i)))
    };
    let source_rank = |batch: &RecordBatch| -> PyResult<Vec<u8>> {
        let Some(rank_column) = spec.coarser else {
            return Ok(Vec::new());
        };
        let sources = as_utf8(batch, rank_column)?;
        (0..batch.num_rows())
            .map(|i| rank_of(sources.value(i)))
            .collect()
    };
    let (rank_base, rank_inc) = (source_rank(&base)?, source_rank(&inc)?);
    let id_base = as_utf8(&base, spec.id_column)?;

    // The latest known row of each logical key (the first of the highest revision).
    let mut latest: HashMap<Box<[u8]>, Prev> = HashMap::with_capacity(base.num_rows());
    for i in 0..base.num_rows() {
        let key: Box<[u8]> = key_base.row(i).as_ref().into();
        let revision = rev_base.value(i);
        if latest.get(&key).is_none_or(|p| revision > p.revision) {
            latest.insert(
                key,
                Prev {
                    slot: Slot::Committed(i),
                    revision,
                    available_at: read_clock(&avail_base, i),
                    rank: rank_base.get(i).copied(),
                },
            );
        }
    }

    // The incoming order.
    let order: Vec<usize> = match spec.order {
        Order::Arrival => (0..inc.num_rows()).collect(),
        Order::AvailableInstrumentSession => stable_order(
            &inc,
            &["available_at_ns", "instrument_id", "session_date"],
            false,
        )?,
        Order::FundamentalsFiled => stable_order(
            &inc,
            &["available_at_ns", "available_date", "source_filing_id"],
            true,
        )?,
    };

    let same = |slot: Slot, j: usize| -> bool {
        let (vals, dec) = match slot {
            Slot::Committed(i) => (val_base.row(i), dec_base.get(i)),
            Slot::Incoming(k) => (val_inc.row(k), dec_inc.get(k)),
        };
        vals == val_inc.row(j) && dec == dec_inc.get(j)
    };

    let mut appended: Vec<(usize, Bound<'_, PyDict>)> = Vec::new();
    let mut appended_ids: HashMap<usize, String> = HashMap::new();
    let (mut reobserved, mut revised, mut coarser, mut held) = (0_usize, 0_usize, 0_usize, 0_usize);
    for &j in &order {
        let key: Box<[u8]> = key_inc.row(j).as_ref().into();
        let row = &incoming[j];
        let previous = latest.get(&key);
        let mut restated = None;
        if let Some(p) = previous {
            if same(p.slot, j) {
                reobserved += 1;
                continue;
            }
            if spec.refuse_restatement {
                return Err(PyValueError::new_err(format!(
                    "receipt {} 가 다른 값으로 다시 왔다",
                    text(row, spec.id_column)?
                )));
            }
            if spec.coarser.is_some() && rank_inc[j] < p.rank.unwrap_or(0) {
                coarser += 1;
                continue;
            }
            if let Some(null_as_zero) = spec.held {
                let fill = |v: Option<i64>| if null_as_zero { v.or(Some(0)) } else { v };
                if fill(read_clock(&avail_inc, j)) < fill(p.available_at) {
                    held += 1;
                    continue;
                }
            }
            let previous_id = match p.slot {
                Slot::Committed(i) => id_base.value(i).to_string(),
                Slot::Incoming(k) => appended_ids.get(&k).cloned().unwrap_or_default(),
            };
            restated = Some((p.revision + 1, previous_id));
        }
        if let Some((revision, previous_id)) = &restated {
            row.set_item("revision", *revision)?;
            row.set_item("supersedes", previous_id.as_str())?;
            revised += 1;
        }
        let id = match spec.id {
            IdKind::DailyValue => format!(
                "{}:{}:{}:{}:{}:{}",
                text(row, "source_id")?,
                text(row, "market")?,
                text(row, "instrument_id")?,
                text(row, "session_date")?,
                text(row, "metric_id")?,
                text(row, "revision")?
            ),
            IdKind::SourceMarketInstrumentSession => format!(
                "{}:{}:{}:{}:{}",
                text(row, "source_id")?,
                text(row, "market")?,
                text(row, "instrument_id")?,
                text(row, "session_date")?,
                text(row, "revision")?
            ),
            IdKind::VolumeProfile => format!(
                "{}:{}:{}:r{}",
                text(row, "market")?,
                text(row, "instrument_id")?,
                text(row, "session_date")?,
                text(row, "revision")?
            ),
            IdKind::SessionDelta => format!(
                "{}:{}:{}:{}:r{}",
                text(row, "market")?,
                text(row, "instrument_id")?,
                text(row, "session_date")?,
                text(row, "method")?,
                text(row, "revision")?
            ),
            IdKind::OptionsChain => {
                let observed = match row.get_item("observed_at_ns")? {
                    Some(value) if !value.is_none() => value.str()?.to_string(),
                    _ => "D".to_string(),
                };
                format!(
                    "{}:{}:{}:{}:r{}",
                    text(row, "source_id")?,
                    text(row, "instrument_id")?,
                    text(row, "session_date")?,
                    observed,
                    text(row, "revision")?
                )
            }
            IdKind::Fundamentals => fundamentals_fact_id(py, row)?,
            IdKind::Relations if restated.is_some() => {
                let edge = text(row, "source_edge_id")?;
                let digest = sha256_hex(edge.as_bytes())?;
                format!(
                    "{}:{}:{}",
                    text(row, "source_id")?,
                    &digest[..24],
                    text(row, "revision")?
                )
            }
            IdKind::Relations | IdKind::Own => text(row, spec.id_column)?,
        };
        row.set_item(spec.id_column, id.as_str())?;
        let revision: i64 = match row.get_item("revision")? {
            Some(value) if !value.is_none() => value.extract()?,
            _ => 0,
        };
        latest.insert(
            key,
            Prev {
                slot: Slot::Incoming(j),
                revision,
                available_at: read_clock(&avail_inc, j),
                rank: rank_inc.get(j).copied(),
            },
        );
        appended_ids.insert(j, id);
        appended.push((j, row.clone()));
    }

    let notes = notes_of(dataset, reobserved, revised, coarser, held);
    let out = PyDict::new(py);
    let added = PyList::new(py, appended.iter().map(|(_, row)| row))?;
    out.set_item("added", &added)?;
    out.set_item("notes", notes)?;
    out.set_item("partition_rows", base.num_rows() + appended.len())?;
    out.set_item("commit", py.None())?;
    if appended.is_empty() {
        return Ok(out.unbind());
    }

    // The next generation: committed + appended, sorted stably by the spec's columns.
    let app = rows_to_batch(&contract, added.as_any())?;
    drop(incoming);
    let both = concat_batches(&contract, [&base, &app]).map_err(arrow_err)?;
    drop(base);
    let mut keys: Vec<SortColumn> = spec
        .sort
        .iter()
        .map(|name| {
            Ok(SortColumn {
                values: column(&both, name)?.clone(),
                options: None,
            })
        })
        .collect::<PyResult<_>>()?;
    keys.push(SortColumn {
        values: Arc::new(UInt64Array::from_iter_values(0..both.num_rows() as u64)),
        options: None,
    });
    let indices = lexsort_to_indices(&keys, None).map_err(arrow_err)?;
    drop(keys);
    let next = take_record_batch(&both, &indices).map_err(arrow_err)?;
    drop(both);

    if !write {
        let (batches, _) = stock_lake::commit::collapse_rows(dataset, &[next]).map_err(lake_err)?;
        validate_rows_arg(dataset, partition, &batches)?;
        return Ok(out.unbind());
    }
    let source_revisions: Vec<String> = revisions
        .into_iter()
        .chain(committed_revisions)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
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
    Ok(out.unbind())
}

/// The incoming rows' indices sorted by `names` (stable; `null_fill` = a null sorts as `0`/`""`, the
/// Python `or 0` / `or ""`).
fn stable_order(batch: &RecordBatch, names: &[&str], null_fill: bool) -> PyResult<Vec<usize>> {
    let mut keys = Vec::with_capacity(names.len() + 1);
    for name in names {
        let mut values = column(batch, name)?.clone();
        if null_fill && values.null_count() > 0 {
            values = match values.data_type() {
                DataType::Utf8 => {
                    let strings = as_utf8(batch, name)?;
                    Arc::new(
                        (0..strings.len())
                            .map(|i| {
                                Some(if strings.is_null(i) {
                                    ""
                                } else {
                                    strings.value(i)
                                })
                            })
                            .collect::<StringArray>(),
                    )
                }
                _ => {
                    let ints = as_i64(batch, name)?;
                    Arc::new(
                        (0..ints.len())
                            .map(|i| Some(if ints.is_null(i) { 0 } else { ints.value(i) }))
                            .collect::<Int64Array>(),
                    )
                }
            };
        }
        keys.push(SortColumn {
            values,
            options: None,
        });
    }
    keys.push(SortColumn {
        values: Arc::new(UInt64Array::from_iter_values(0..batch.num_rows() as u64)),
        options: None,
    });
    let indices = lexsort_to_indices(&keys, None).map_err(arrow_err)?;
    Ok(indices.values().iter().map(|i| *i as usize).collect())
}

/// `fundamentals_fact_id`: `src:fact:` + the sha256 of the identity's json, written by Python's own
/// `json.dumps` (sort_keys, `(",", ":")`, `ensure_ascii=False`) so the bytes are the original's.
fn fundamentals_fact_id(py: Python<'_>, row: &Bound<'_, PyDict>) -> PyResult<String> {
    let identity = PyDict::new(py);
    for key in [
        "instrument_id",
        "source_id",
        "metric_id",
        "fiscal_start",
        "fiscal_end",
        "fiscal_kind",
        "unit",
        "source_filing_id",
        "source_metric_id",
        "source_revision",
        "revision",
    ] {
        let value = row
            .get_item(key)?
            .ok_or_else(|| PyValueError::new_err(format!("{key} 키 누락")))?;
        identity.set_item(key, value)?;
    }
    let kwargs = PyDict::new(py);
    kwargs.set_item("sort_keys", true)?;
    kwargs.set_item("separators", (",", ":"))?;
    kwargs.set_item("ensure_ascii", false)?;
    let encoded: String = py
        .import("json")?
        .call_method("dumps", (identity,), Some(&kwargs))?
        .extract()?;
    Ok(format!(
        "{}:fact:{}",
        text(row, "source_id")?,
        sha256_hex(encoded.as_bytes())?
    ))
}

/// The lowercase hex sha256 of `bytes` (the lake's own digest, `layout::sha256_reader`).
fn sha256_hex(bytes: &[u8]) -> PyResult<String> {
    let mut reader = bytes;
    layout::sha256_reader(&mut reader)
        .map(|(digest, _)| digest)
        .map_err(|err| PyRuntimeError::new_err(err.to_string()))
}

/// The Python originals' notes, word for word.
fn notes_of(
    dataset: &str,
    reobserved: usize,
    revised: usize,
    coarser: usize,
    held: usize,
) -> Vec<String> {
    let mut notes = Vec::new();
    match dataset {
        "relations" => {
            if reobserved > 0 {
                notes.push(format!(
                    "재관측 간선 {reobserved}건 — 같은 내용, 첫 수신 유지"
                ));
            }
            if revised > 0 {
                notes.push(format!(
                    "재진술 revision {revised}건(가중치·attrs·판정 노드가 바뀜)"
                ));
            }
        }
        "fundamentals" => {
            if reobserved > 0 {
                notes.push(format!(
                    "재관측 사실 {reobserved}건 — 같은 값, 첫 제출 유지"
                ));
            }
            if revised > 0 {
                notes.push(format!(
                    "as-filed 정정 revision {revised}건(나중 제출의 다른 값)"
                ));
            }
            if held > 0 {
                notes.push(format!(
                    "더 이른 제출이 뒤늦게 옴 {held}건 — revision 순서를 지키려 쓰지 않음"
                ));
            }
        }
        "daily_values"
        | "investor_flows"
        | "volume_profiles"
        | "session_deltas"
        | "options_chain"
        | "regular_session_values" => {
            let (what, kind, late) = match dataset {
                "daily_values" => ("재관측 세션 값", "나중 수신의 다른 값", "더 이른 관측이"),
                "investor_flows" => ("재관측 세션 수급", "나중 수신의 다른 값", "더 이른 관측이"),
                "volume_profiles" => ("재관측 매물대", "나중 수신의 다른 값", "더 이른 관측이"),
                "session_deltas" => (
                    "재관측 세션 거래량 차",
                    "나중 수신의 다른 값",
                    "더 이른 관측이",
                ),
                "options_chain" => ("재관측 옵션 시세", "나중 수신의 다른 값", "더 이른 관측이"),
                _ => (
                    "재관측 정규장 하루",
                    "나중 작성의 다른 값",
                    "더 이른 작성이",
                ),
            };
            let first = if dataset == "regular_session_values" {
                "첫 작성 유지"
            } else {
                "첫 수신 유지"
            };
            if reobserved > 0 {
                notes.push(format!("{what} {reobserved}건 — 같은 값, {first}"));
            }
            if revised > 0 {
                notes.push(format!("정정 revision {revised}건({kind})"));
            }
            if coarser > 0 {
                let fact = if dataset == "session_deltas" {
                    "거래량 차"
                } else {
                    "매물대"
                };
                notes.push(format!(
                    "더 굵은 봉(M5)이 이미 있는 M1 {fact}를 정정하려 함 {coarser}건 — 쓰지 않음"
                ));
            }
            if held > 0 {
                notes.push(format!(
                    "{late} 뒤늦게 옴 {held}건 — revision 순서를 지키려 쓰지 않음"
                ));
            }
        }
        _ => {}
    }
    notes
}

/// Registers the binding.
pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(rows_snapshot_commit, m)?)?;
    Ok(())
}
