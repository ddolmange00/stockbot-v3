//! The HIDDEN_GEM producer's `acc_inputs.v1` snapshots in the analysis lake
//! (`acc_inputs_rows.v1`, `stock_lake::analysis_schema::acc_inputs_rows_schema_v1`).
//!
//! Until 2026-10-04 every producer run (`python/stockbot_io/jobs/ingest_acc_inputs.py`) wrote one
//! `<state>/acc_inputs/<M>/<as_of>.<produced_at_ns>.acc_inputs.v1.json` — about 22 MB per KR run,
//! re-read whole by every runner boot. Here a run is one immutable partition
//! `market=<M>/snapshot=<as_of_date>.<produced_at_ns>`: one row per input of an instrument, per
//! default input, and one `SNAPSHOT` row (schema doc). Each input object is kept verbatim in
//! `document`, so the snapshot read back ([`document`]) is the same `acc_inputs.v1` document —
//! the wire contract and its parser stay `stock-host` `composition::acc_inputs`
//! (`AccSnapshot::parse`), which this module does not reinterpret.
//!
//! # What a reader switching from the files does
//!
//! [`snapshot_names`] lists a market's snapshots under the **file names the JSON producer used**
//! (`<as_of_date>.<produced_at_ns>.acc_inputs.v1.json`, oldest first) and [`snapshot_bytes`]
//! returns a name's document bytes — the two calls `AccInputBook::refresh` makes on a directory
//! (`fs::read_dir` and `fs::read`). The bytes are the canonical serialisation (keys sorted), not
//! the producer's file bytes, so a snapshot's id digest differs from the file's; its contents do
//! not.
//!
//! A put of a snapshot already committed with the same rows is no change; a different snapshot
//! under the same partition (same market, as-of date and `produced_at_ns`) is refused.

use std::collections::BTreeMap;
use std::path::Path;

use arrow::array::{Date32Array, Int32Array, Int64Array, RecordBatch, StringArray};
use chrono::NaiveDate;
use serde_json::{Map, Value};
use stock_lake::analysis_schema::{
    ACC_INPUTS_DATASET, ACC_INPUTS_ROWS_V1, acc_inputs_rows_schema_v1,
};
use stock_lake::commit::{CommitRequest, FailPoint, commit_partition_locked};
use stock_lake::layout;

use crate::WRITER_ID;
use crate::docstore::{self, DocRow, DocSpec, sha256_hex};
use crate::error::{AnalysisError, Result, invalid};
use crate::table::{Cell, Table, column, opt_date, opt_i32, opt_str};
use crate::time::date32;

/// `schema` of the document.
pub const DOCUMENT_SCHEMA: &str = "acc_inputs.v1";
/// The JSON producer's file-name suffix, kept for [`snapshot_names`].
pub const FILE_SUFFIX: &str = ".acc_inputs.v1.json";

/// The dataset as the write path sees it.
pub const ACC_SPEC: DocSpec = DocSpec {
    dataset: ACC_INPUTS_DATASET,
    version: ACC_INPUTS_ROWS_V1,
    key_columns: &["row_key"],
};

const SCOPE_SNAPSHOT: &str = "SNAPSHOT";
const SCOPE_DEFAULTS: &str = "DEFAULTS";
const SCOPE_INSTRUMENT: &str = "INSTRUMENT";

/// One snapshot's identity.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SnapshotKey {
    /// `KR` | `US`.
    pub market: String,
    /// The session the inputs describe.
    pub as_of_date: NaiveDate,
    /// The producer's availability instant (UTC ns).
    pub produced_at_ns: i64,
}

impl SnapshotKey {
    /// `market=<M>/snapshot=<as_of_date>.<produced_at_ns>`.
    #[must_use]
    pub fn partition(&self) -> String {
        format!(
            "market={}/snapshot={}.{}",
            self.market, self.as_of_date, self.produced_at_ns
        )
    }

    /// The JSON producer's file name of this snapshot.
    #[must_use]
    pub fn file_name(&self) -> String {
        format!("{}.{}{FILE_SUFFIX}", self.as_of_date, self.produced_at_ns)
    }

    /// Parses a [`SnapshotKey::file_name`] of `market`.
    ///
    /// # Errors
    ///
    /// The name is not of that shape.
    pub fn from_file_name(market: &str, name: &str) -> Result<SnapshotKey> {
        let stem = name
            .strip_suffix(FILE_SUFFIX)
            .ok_or_else(|| invalid(format!("{name:?} is not an acc_inputs snapshot name")))?;
        let (day, ns) = stem
            .split_once('.')
            .ok_or_else(|| invalid(format!("{name:?} is not <date>.<ns>{FILE_SUFFIX}")))?;
        Ok(SnapshotKey {
            market: check_market(market)?.to_string(),
            as_of_date: NaiveDate::parse_from_str(day, "%Y-%m-%d")
                .map_err(|e| invalid(format!("{name:?}: {e}")))?,
            produced_at_ns: ns.parse().map_err(|e| invalid(format!("{name:?}: {e}")))?,
        })
    }
}

/// What one put did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PutReport {
    /// Partition below the dataset.
    pub partition: String,
    /// Rows of the snapshot.
    pub rows: usize,
    /// The partition's generation (the new one, or the one already there).
    pub generation: u64,
    /// `false` = the same snapshot was already committed (nothing written).
    pub added: bool,
}

/// One row of the dataset.
#[derive(Clone, Debug, PartialEq, Eq)]
struct AccRow {
    market: String,
    as_of_date: i32,
    as_of_ns: i64,
    produced_at_ns: i64,
    row_key: String,
    scope: String,
    instrument_id: Option<String>,
    input: Option<String>,
    status: Option<String>,
    quality: Option<String>,
    complete_from: Option<i32>,
    complete_through: Option<i32>,
    record_count: Option<i32>,
    document: String,
    source_sha256: Option<String>,
}

impl DocRow for AccRow {
    fn key(&self) -> String {
        self.row_key.clone()
    }

    fn order(&self) -> (String, i64) {
        (self.row_key.clone(), 0)
    }

    fn batch(rows: &[Self]) -> Result<RecordBatch> {
        let table = Table::new(acc_inputs_rows_schema_v1());
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let mut c = table.row();
            table.set(&mut c, "market", Cell::Str(r.market.clone()))?;
            table.set(&mut c, "as_of_date", Cell::Date(r.as_of_date))?;
            table.set(&mut c, "as_of_ns", Cell::I64(r.as_of_ns))?;
            table.set(&mut c, "produced_at_ns", Cell::I64(r.produced_at_ns))?;
            table.set(&mut c, "row_key", Cell::Str(r.row_key.clone()))?;
            table.set(&mut c, "scope", Cell::Str(r.scope.clone()))?;
            table.set(
                &mut c,
                "instrument_id",
                Cell::opt_str(r.instrument_id.clone()),
            )?;
            table.set(&mut c, "input", Cell::opt_str(r.input.clone()))?;
            table.set(&mut c, "status", Cell::opt_str(r.status.clone()))?;
            table.set(&mut c, "quality", Cell::opt_str(r.quality.clone()))?;
            table.set(&mut c, "complete_from", Cell::opt_date(r.complete_from))?;
            table.set(
                &mut c,
                "complete_through",
                Cell::opt_date(r.complete_through),
            )?;
            table.set(&mut c, "record_count", Cell::opt_i32(r.record_count))?;
            table.set(&mut c, "document", Cell::Str(r.document.clone()))?;
            table.set(
                &mut c,
                "source_sha256",
                Cell::opt_str(r.source_sha256.clone()),
            )?;
            out.push(c);
        }
        table.batch(&out)
    }

    fn rows(batch: &RecordBatch) -> Result<Vec<Self>> {
        let s = |name: &str| column::<StringArray>(batch, name);
        let i64s = |name: &str| column::<Int64Array>(batch, name);
        let dates = |name: &str| column::<Date32Array>(batch, name);
        let (market, row_key, scope, instrument, input, status, quality, document, sha) = (
            s("market")?,
            s("row_key")?,
            s("scope")?,
            s("instrument_id")?,
            s("input")?,
            s("status")?,
            s("quality")?,
            s("document")?,
            s("source_sha256")?,
        );
        let (as_of_date, from, through) = (
            dates("as_of_date")?,
            dates("complete_from")?,
            dates("complete_through")?,
        );
        let (as_of_ns, produced) = (i64s("as_of_ns")?, i64s("produced_at_ns")?);
        let count = column::<Int32Array>(batch, "record_count")?;
        let owned = |a: &StringArray, i: usize| opt_str(a, i).map(str::to_owned);
        Ok((0..batch.num_rows())
            .map(|i| AccRow {
                market: market.value(i).to_string(),
                as_of_date: as_of_date.value(i),
                as_of_ns: as_of_ns.value(i),
                produced_at_ns: produced.value(i),
                row_key: row_key.value(i).to_string(),
                scope: scope.value(i).to_string(),
                instrument_id: owned(instrument, i),
                input: owned(input, i),
                status: owned(status, i),
                quality: owned(quality, i),
                complete_from: opt_date(from, i),
                complete_through: opt_date(through, i),
                record_count: opt_i32(count, i),
                document: document.value(i).to_string(),
                source_sha256: owned(sha, i),
            })
            .collect())
    }
}

fn check_market(market: &str) -> Result<&str> {
    match market {
        "KR" | "US" => Ok(market),
        other => Err(invalid(format!("market {other:?} is not KR or US"))),
    }
}

fn text<'a>(object: &'a Map<String, Value>, key: &str) -> Result<&'a str> {
    object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(format!("`{key}` is not a string")))
}

fn instant(object: &Map<String, Value>, key: &str) -> Result<i64> {
    object
        .get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| invalid(format!("`{key}` is not an integer instant")))
}

fn optional_date(input: &Map<String, Value>, key: &str, at: &str) -> Result<Option<i32>> {
    match input.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(day)) => NaiveDate::parse_from_str(day, "%Y-%m-%d")
            .map(|d| Some(date32(d)))
            .map_err(|e| invalid(format!("{at}.{key} {day:?}: {e}"))),
        Some(other) => Err(invalid(format!("{at}.{key} is not a date: {other}"))),
    }
}

/// The rows of one `acc_inputs.v1` document (the top level checked, the inputs carried).
fn rows_of(bytes: &[u8]) -> Result<(SnapshotKey, Vec<AccRow>)> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|e| invalid(format!("not an {DOCUMENT_SCHEMA} document: {e}")))?;
    let Value::Object(mut top) = value else {
        return Err(invalid(format!(
            "an {DOCUMENT_SCHEMA} document is an object"
        )));
    };
    if text(&top, "schema")? != DOCUMENT_SCHEMA {
        return Err(invalid(format!("schema is not {DOCUMENT_SCHEMA}")));
    }
    let market = check_market(text(&top, "market")?)?.to_string();
    let as_of_date = NaiveDate::parse_from_str(text(&top, "as_of_date")?, "%Y-%m-%d")
        .map_err(|e| invalid(format!("as_of_date: {e}")))?;
    let as_of_ns = instant(&top, "as_of_ns")?;
    let produced_at_ns = instant(&top, "produced_at_ns")?;
    if as_of_ns <= 0 || produced_at_ns < as_of_ns {
        return Err(invalid(
            "produced_at_ns precedes as_of_ns, or a clock is not an instant",
        ));
    }
    let key = SnapshotKey {
        market: market.clone(),
        as_of_date,
        produced_at_ns,
    };
    let instruments = match top.remove("instruments") {
        Some(Value::Object(map)) => map,
        _ => return Err(invalid("`instruments` is not an object")),
    };
    let defaults = match top.remove("defaults") {
        None => None,
        Some(Value::Object(map)) => Some(map),
        Some(Value::Null) => None,
        Some(_) => return Err(invalid("`defaults` is not an object")),
    };
    if defaults.is_some() {
        // The snapshot row says the document had a `defaults` object (its inputs are rows).
        top.insert("defaults".to_string(), Value::Object(Map::new()));
    }
    let base = |row_key: String, scope: &str| AccRow {
        market: market.clone(),
        as_of_date: date32(as_of_date),
        as_of_ns,
        produced_at_ns,
        row_key,
        scope: scope.to_string(),
        instrument_id: None,
        input: None,
        status: None,
        quality: None,
        complete_from: None,
        complete_through: None,
        record_count: None,
        document: String::new(),
        source_sha256: None,
    };
    let input_row = |row_key: String,
                     scope: &str,
                     instrument: Option<&str>,
                     name: &str,
                     value: &Value|
     -> Result<AccRow> {
        let at = format!("{}.{name}", instrument.unwrap_or("defaults"));
        let Value::Object(object) = value else {
            return Err(invalid(format!("{at} is not an input object")));
        };
        let mut row = base(row_key, scope);
        row.instrument_id = instrument.map(str::to_owned);
        row.input = Some(name.to_string());
        row.status = Some(text(object, "status")?.to_string());
        row.quality = object
            .get("quality")
            .and_then(Value::as_str)
            .map(str::to_owned);
        row.complete_from = optional_date(object, "complete_from", &at)?;
        row.complete_through = optional_date(object, "complete_through", &at)?;
        row.record_count = object
            .get("records")
            .and_then(Value::as_array)
            .map(|records| i32::try_from(records.len()).unwrap_or(i32::MAX));
        row.document = serde_json::to_string(value).map_err(|e| invalid(e.to_string()))?;
        Ok(row)
    };
    let mut rows = Vec::new();
    let mut snapshot = base(SCOPE_SNAPSHOT.to_string(), SCOPE_SNAPSHOT);
    snapshot.document =
        serde_json::to_string(&Value::Object(top)).map_err(|e| invalid(e.to_string()))?;
    snapshot.source_sha256 = Some(sha256_hex(bytes));
    rows.push(snapshot);
    for (name, value) in defaults.iter().flatten() {
        rows.push(input_row(
            format!("{SCOPE_DEFAULTS}/{name}"),
            SCOPE_DEFAULTS,
            None,
            name,
            value,
        )?);
    }
    for (id, entry) in &instruments {
        if id.trim().is_empty() || id.contains('/') {
            return Err(invalid(format!("instrument id {id:?}")));
        }
        let Value::Object(inputs) = entry else {
            return Err(invalid(format!("{id} is not an object")));
        };
        if inputs.is_empty() {
            let mut row = base(format!("{SCOPE_INSTRUMENT}/{id}"), SCOPE_INSTRUMENT);
            row.instrument_id = Some(id.clone());
            row.document = "{}".to_string();
            rows.push(row);
        }
        for (name, value) in inputs {
            rows.push(input_row(
                format!("{SCOPE_INSTRUMENT}/{id}/{name}"),
                SCOPE_INSTRUMENT,
                Some(id),
                name,
                value,
            )?);
        }
    }
    rows.sort_by(|a, b| a.row_key.cmp(&b.row_key));
    Ok((key, rows))
}

/// Commits one `acc_inputs.v1` document as its snapshot partition (module doc).
///
/// # Errors
///
/// The document breaks the top-level contract, the partition holds a different snapshot, or the
/// lake refused the commit.
pub fn put(lake: &Path, document: &[u8]) -> Result<PutReport> {
    let (key, rows) = rows_of(document)?;
    let partition = key.partition();
    let dir = layout::partition_dir(lake, ACC_SPEC.dataset, &partition)?;
    let lock = docstore::acquire(lake, &ACC_SPEC, &partition, &dir)?;
    let (generation, committed) = docstore::read::<AccRow>(lake, &ACC_SPEC, &partition)?;
    if let Some(generation) = generation {
        let mut committed = committed;
        committed.sort_by(|a, b| a.row_key.cmp(&b.row_key));
        // The source digest differs when only the producer's byte layout does; compare the rest.
        let same = committed.len() == rows.len()
            && committed.iter().zip(&rows).all(|(a, b)| {
                a.row_key == b.row_key
                    && a.document == b.document
                    && (a.scope == SCOPE_SNAPSHOT || a == b)
            });
        drop(lock);
        if !same {
            return Err(invalid(format!(
                "{partition} already holds another snapshot (generation {generation})"
            )));
        }
        return Ok(PutReport {
            partition,
            rows: rows.len(),
            generation,
            added: false,
        });
    }
    let batch = AccRow::batch(&rows)?;
    let revisions = vec![format!("{DOCUMENT_SCHEMA}:{}", sha256_hex(document))];
    let request = CommitRequest {
        root: lake,
        dataset: ACC_SPEC.dataset,
        partition: &partition,
        batches: std::slice::from_ref(&batch),
        schema_version: ACC_SPEC.version,
        key_columns: ACC_SPEC.key_columns,
        expected_prev: 0,
        writer_id: WRITER_ID,
        source_revisions: &revisions,
        heartbeat_rows: None,
    };
    let manifest = commit_partition_locked(&request, FailPoint::None, &lock)?;
    drop(lock);
    Ok(PutReport {
        partition,
        rows: rows.len(),
        generation: manifest.generation(),
        added: true,
    })
}

/// A market's committed snapshots, oldest first (by `produced_at_ns`).
///
/// # Errors
///
/// The market directory cannot be listed, or a partition name is not a snapshot's.
pub fn snapshots(lake: &Path, market: &str) -> Result<Vec<SnapshotKey>> {
    let market = check_market(market)?;
    let mut out = Vec::new();
    for partition in docstore::child_partitions(lake, &ACC_SPEC, &format!("market={market}"))? {
        let Some(name) = partition
            .rsplit('/')
            .next()
            .and_then(|s| s.strip_prefix("snapshot="))
        else {
            continue;
        };
        out.push(SnapshotKey::from_file_name(
            market,
            &format!("{name}{FILE_SUFFIX}"),
        )?);
    }
    out.sort_by_key(|k| (k.produced_at_ns, k.as_of_date));
    Ok(out)
}

/// The `acc_inputs.v1` document of a committed snapshot (module doc: canonical bytes).
///
/// # Errors
///
/// Nothing is committed under `key`, a file does not verify, or a row breaks the contract.
pub fn document(lake: &Path, key: &SnapshotKey) -> Result<Vec<u8>> {
    let partition = key.partition();
    let (generation, rows) = docstore::read::<AccRow>(lake, &ACC_SPEC, &partition)?;
    if generation.is_none() {
        return Err(invalid(format!("{partition}: no snapshot committed")));
    }
    let corrupt = |message: String| AnalysisError::Corrupt(format!("{partition}: {message}"));
    let parse = |row: &AccRow| -> Result<Value> {
        serde_json::from_str(&row.document)
            .map_err(|e| corrupt(format!("{}: document is not JSON: {e}", row.row_key)))
    };
    let mut top = None;
    let mut defaults: Option<Map<String, Value>> = None;
    let mut instruments: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
    for row in &rows {
        match row.scope.as_str() {
            SCOPE_SNAPSHOT => match parse(row)? {
                Value::Object(map) => top = Some(map),
                _ => return Err(corrupt("the snapshot row is not an object".into())),
            },
            SCOPE_DEFAULTS => {
                let name = row
                    .input
                    .clone()
                    .ok_or_else(|| corrupt("a default without input".into()))?;
                defaults
                    .get_or_insert_with(Map::new)
                    .insert(name, parse(row)?);
            }
            SCOPE_INSTRUMENT => {
                let id = row
                    .instrument_id
                    .clone()
                    .ok_or_else(|| corrupt(format!("{}: no instrument", row.row_key)))?;
                let entry = instruments.entry(id).or_default();
                if let Some(name) = &row.input {
                    entry.insert(name.clone(), parse(row)?);
                }
            }
            other => return Err(corrupt(format!("unknown scope {other:?}"))),
        }
    }
    let mut top = top.ok_or_else(|| corrupt("no snapshot row".into()))?;
    if top.contains_key("defaults") {
        top.insert(
            "defaults".to_string(),
            Value::Object(defaults.unwrap_or_default()),
        );
    } else if defaults.is_some() {
        return Err(corrupt("default rows without a `defaults` object".into()));
    }
    top.insert(
        "instruments".to_string(),
        Value::Object(
            instruments
                .into_iter()
                .map(|(id, inputs)| (id, Value::Object(inputs)))
                .collect(),
        ),
    );
    serde_json::to_vec(&Value::Object(top)).map_err(|e| invalid(e.to_string()))
}

/// [`snapshots`] as the JSON producer's file names (the directory listing a reader replaces).
///
/// # Errors
///
/// See [`snapshots`].
pub fn snapshot_names(lake: &Path, market: &str) -> Result<Vec<String>> {
    Ok(snapshots(lake, market)?
        .iter()
        .map(SnapshotKey::file_name)
        .collect())
}

/// [`document`] by a [`snapshot_names`] name (the file read a reader replaces).
///
/// # Errors
///
/// See [`SnapshotKey::from_file_name`] and [`document`].
pub fn snapshot_bytes(lake: &Path, market: &str, name: &str) -> Result<Vec<u8>> {
    document(lake, &SnapshotKey::from_file_name(market, name)?)
}
