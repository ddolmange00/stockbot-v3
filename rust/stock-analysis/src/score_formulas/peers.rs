//! The market's comparison peers kept between runs — what scoring one instrument needs from every
//! other stored analysis of its market, so a request ([`super::batch`] with symbols) does not read
//! and lay the whole market again (US: 32 buckets, ≈ 560 MB of document text, and the full stage-1
//! decode, for one instrument's verdicts).
//!
//! **What is kept.** `<data-root>/state/analysis_scores/<M>.peers.parquet` ([`path`]): one row per
//! current stored analysis of the market (`instrument_id`, its bucket, the sha256 of its stored
//! deep text) with the comparison summary of that text laid over stage 1
//! ([`super::metric_evaluations::summarize`] — sector, cutoff and the 13 observations, every value
//! with its reason, as-of, period and unit), or, for an analysis that is not a peer, why
//! (`not_peer_reason`: it could not be laid over stage 1, or is not a JSON object). Columnar, one
//! file per market, ZSTD. The file's key (Parquet key-value metadata [`KEY_METADATA`]): [`SCHEMA`],
//! the market, the stage-1 key the documents were laid over ([`crate::read::stage1_key_text`],
//! `null` = no stage 1), the formula revision ([`super::document::formula_revision`], which moves
//! with the summary and verdict rules), and the generation each of the 32 `analysis_deep` buckets
//! was read at.
//!
//! **Who writes it.** The batch, once per market run, from its pass 1 ([`build`] over the full
//! stage-1 snapshot); a request that had to refresh it. Only with `commit` (a dry run writes
//! nothing). Written whole beside itself and renamed over (`stock_lake::layout::write_sync`, then
//! `rename`): a reader sees the old file or the new one.
//!
//! **The staleness rule** ([`for_request`]), exactly:
//!
//! 1. No file, an unreadable one, a different market, a different formula revision or a different
//!    stage-1 key than the lake's current one (`analysis_universe`'s newest committed date and the
//!    generations of its universe, evaluations and periods partitions), or `force` → the full read:
//!    the full stage-1 snapshot, every bucket read and laid ([`build`]) — the read the request path
//!    always did — and the file rewritten.
//! 2. Otherwise each bucket's generation is compared with the recorded one (its `CURRENT`; a bucket
//!    of a requested instrument is read whatever it says). A bucket that moved is read again: an
//!    analysis whose stored text has the recorded sha256 keeps its summary (same text over the same
//!    stage 1 = same laid text = same summary); a new or changed one is laid again; one no longer
//!    current is dropped. The stage-1 rows needed — the requested instruments' and the re-laid
//!    ones' — are read alone ([`crate::read::Snapshot::load_for`]: a full snapshot at this key was
//!    decoded and checked whole when the file was built). If that snapshot's key is no longer the
//!    file's (stage 1 committed meanwhile), rule 1 applies.
//!
//! The peers a request scores against are then the full read's, row for row and in the same order
//! (`tests/scores_peers.rs`, and `tests/pipeline.rs` over a committed stage 1).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{ArrayRef, Float64Array, RecordBatch, StringArray, UInt32Array};
use arrow::datatypes::{DataType, Field, Schema};
use parquet::arrow::ArrowWriter;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::metadata::KeyValue;
use parquet::file::properties::WriterProperties;
use serde_json::{Value, json};
use stock_lake::layout;

use super::batch::{JOB, Layer, Stage1};
use super::document::formula_revision;
use super::metric_evaluations::{PeerSummary, summarize};
use crate::deep::{self, DEEP_BUCKETS, DeepRow};
use crate::docstore::sha256_hex;
use crate::error::{Result, invalid};
use crate::evaluate::{METRICS, Observation};
use crate::read::{stage1_key, stage1_key_text};
use crate::table::{column, opt_f64, opt_str, u32_at};

/// The file's schema label.
pub const SCHEMA: &str = "analysis_score_peers.v1";

/// The Parquet key-value metadata entry that holds the file's key (JSON).
pub const KEY_METADATA: &str = "analysis_score_peers.key";

/// The text columns of one observation, after its `__value`.
const OBSERVATION_TEXTS: [&str; 4] = ["reason", "as_of", "period", "unit"];

/// Where `market`'s peers are kept: `<data-root>/state/analysis_scores/<M>.peers.parquet`, beside
/// the batch key.
pub fn path(data_root: &Path, market: &str) -> PathBuf {
    data_root
        .join("state")
        .join(JOB)
        .join(format!("{market}.peers.parquet"))
}

/// One current stored analysis of the market.
#[derive(Clone, Debug, PartialEq)]
pub struct PeerRow {
    /// The `analysis_deep` bucket its row was read from.
    pub bucket: u32,
    /// The stored row's instrument (the deep store's key).
    pub instrument_id: String,
    /// sha256 of the stored deep text.
    pub file_sha256: String,
    /// Its comparison summary laid over stage 1, or why it is not a peer.
    pub peer: std::result::Result<PeerSummary, String>,
}

/// One market's kept peers and the key they rest on.
#[derive(Clone, Debug, PartialEq)]
pub struct Artifact {
    /// `KR` · `US`.
    pub market: String,
    /// The stage-1 key the documents were laid over (`None` = no stage 1 committed).
    pub stage1: Option<String>,
    /// [`super::document::formula_revision`] when they were summarised.
    pub formula_revision: String,
    /// The generation each bucket (`0..DEEP_BUCKETS`, by index) was read at (`None` = nothing
    /// committed in it).
    pub generations: Vec<Option<u64>>,
    /// Every current analysis, in bucket then instrument order.
    pub rows: Vec<PeerRow>,
}

impl Artifact {
    /// The peers in the order the full read holds them: by instrument, a later bucket's row over an
    /// earlier one's, an analysis that is not a peer left out.
    pub fn summaries(&self) -> Vec<PeerSummary> {
        let mut held: BTreeMap<&str, &PeerSummary> = BTreeMap::new();
        for row in &self.rows {
            if let Ok(summary) = &row.peer {
                held.insert(row.instrument_id.as_str(), summary);
            }
        }
        held.into_values().cloned().collect()
    }

    /// Why these peers do not rest on `market`'s current inputs (`stage1` = the lake's current
    /// stage-1 key) — `None` when the buckets alone decide (rule 2 of the module documentation).
    pub fn stale_because(&self, market: &str, stage1: Option<&str>) -> Option<String> {
        if self.market != market {
            return Some(format!("다른 시장({})의 보관본", self.market));
        }
        if self.formula_revision != formula_revision() {
            return Some(format!(
                "공식 판본 다름({} → {})",
                self.formula_revision,
                formula_revision()
            ));
        }
        if self.generations.len() != DEEP_BUCKETS as usize {
            return Some(format!(
                "버킷 {}개 기록 — {DEEP_BUCKETS}개여야 함",
                self.generations.len()
            ));
        }
        if self.stage1.as_deref() != stage1 {
            return Some(format!(
                "1단 열쇠 다름({} → {})",
                self.stage1.as_deref().unwrap_or("None"),
                stage1.unwrap_or("None")
            ));
        }
        None
    }
}

// ── building ───────────────────────────────────────────────────────────────────────────────

/// A laid text → its summary, or why it is not a peer (the batch's pass-1 rule: a document that
/// cannot be laid or is not a JSON object is not a peer).
fn peer_of(laid: std::result::Result<String, String>) -> std::result::Result<PeerSummary, String> {
    let text = laid.map_err(|why| format!("1단 위에 겹치지 못함 — {why}"))?;
    match serde_json::from_str::<Value>(&text) {
        Ok(doc @ Value::Object(_)) => Ok(summarize(&doc)),
        Ok(_) => Err("최상위가 객체가 아님".to_string()),
        Err(error) => Err(format!(
            "JSON 아님 — {}",
            error.to_string().chars().take(160).collect::<String>()
        )),
    }
}

/// One stored analysis laid over `layer` and summarised.
fn lay_row(
    layer: &Layer,
    bucket: u32,
    instrument_id: String,
    document: String,
    file_sha256: String,
) -> PeerRow {
    let peer = peer_of(layer.lay(&instrument_id, document));
    PeerRow {
        bucket,
        instrument_id,
        file_sha256,
        peer,
    }
}

/// The full read: every bucket of `market`, a bucket at a time, each current analysis laid over
/// `layer` and summarised (the batch's pass 1; the request path when the kept peers do not hold) —
/// and the current rows of `symbols` met on the way ([`deep::latest_of`]'s rows).
///
/// # Errors
///
/// A bucket could not be read.
pub fn build(
    lake: &Path,
    market: &str,
    layer: &Layer,
    symbols: &[String],
) -> Result<(Artifact, BTreeMap<String, DeepRow>)> {
    let mut generations = Vec::with_capacity(DEEP_BUCKETS as usize);
    let mut rows = Vec::new();
    let mut asked = BTreeMap::new();
    for bucket in 0..DEEP_BUCKETS {
        let (generation, latest) = deep::latest_in_bucket_at(lake, market, bucket)?;
        generations.push(generation);
        asked.extend(deep::latest_matching(&latest, symbols));
        for (instrument_id, row) in latest {
            let file_sha256 = sha256_hex(row.document.as_bytes());
            rows.push(lay_row(
                layer,
                bucket,
                instrument_id,
                row.document,
                file_sha256,
            ));
        }
    }
    let artifact = Artifact {
        market: market.to_string(),
        stage1: layer.key().map(str::to_string),
        formula_revision: formula_revision().to_string(),
        generations,
        rows,
    };
    Ok((artifact, asked))
}

/// How a request got its peers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refresh {
    /// The kept peers as they were: no bucket moved.
    Kept,
    /// The kept peers with buckets read again.
    Buckets {
        /// The buckets whose generation moved.
        buckets: Vec<u32>,
        /// Their analyses laid again (new or changed stored text).
        relaid: usize,
    },
    /// The full read, and why the kept peers did not hold.
    Full(String),
}

impl Refresh {
    /// The job log's words for it.
    pub fn describe(&self) -> String {
        match self {
            Refresh::Kept => "보관본 그대로".to_string(),
            Refresh::Buckets { buckets, relaid } => format!(
                "보관본 + 버킷 {}개 다시 읽음({}) · 다시 겹친 문서 {relaid}개",
                buckets.len(),
                buckets
                    .iter()
                    .map(|bucket| format!("{bucket:02}"))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            Refresh::Full(why) => format!("전체 다시 읽음 — {why}"),
        }
    }
}

/// What a request scores with.
pub struct Requested {
    /// The stage-1 layer the requested documents are laid over: the full snapshot after a full
    /// read, the requested and re-laid instruments' rows otherwise (same key).
    pub layer: Layer,
    /// The peers, current ([`Artifact::summaries`]); to be kept when [`Requested::refresh`] is not
    /// [`Refresh::Kept`].
    pub artifact: Artifact,
    /// The current stored rows of the requested instruments ([`deep::latest_of`]'s).
    pub rows: BTreeMap<String, DeepRow>,
    /// How the peers were got.
    pub refresh: Refresh,
}

/// The peers and inputs of a request for `symbols` of `market` (the module documentation's rule):
/// `held` = the kept file as read (`Err` = why it could not be read), `stage1` = where a layer comes
/// from ([`Layer::load`]).
///
/// # Errors
///
/// The lake could not be read (stage 1, a bucket).
pub fn for_request(
    lake: &Path,
    market: &str,
    symbols: &[String],
    held: std::result::Result<Option<Artifact>, String>,
    force: bool,
    stage1: Stage1<'_>,
) -> Result<Requested> {
    let current =
        stage1_key(lake, market)?.map(|(date, generations)| stage1_key_text(&date, generations));
    let (held, why) = match held {
        _ if force => (None, "force".to_string()),
        Err(why) => (None, format!("보관본을 읽지 못함 — {why}")),
        Ok(None) => (None, "보관본 없음".to_string()),
        Ok(Some(held)) => match held.stale_because(market, current.as_deref()) {
            Some(why) => (None, why),
            None => (Some(held), String::new()),
        },
    };
    if let Some(held) = held {
        if let Some(found) = refresh(lake, market, symbols, held, stage1)? {
            return Ok(found);
        }
        return full(
            lake,
            market,
            symbols,
            stage1,
            "1단 스냅숏이 읽는 동안 바뀜".to_string(),
        );
    }
    full(lake, market, symbols, stage1, why)
}

/// Rule 1: the full stage-1 snapshot and every bucket.
fn full(
    lake: &Path,
    market: &str,
    symbols: &[String],
    stage1: Stage1<'_>,
    why: String,
) -> Result<Requested> {
    let layer = stage1(lake, market, None)?;
    let (artifact, rows) = build(lake, market, &layer, symbols)?;
    Ok(Requested {
        layer,
        artifact,
        rows,
        refresh: Refresh::Full(why),
    })
}

/// Rule 2: the kept peers with the moved buckets read again; `None` when the stage-1 snapshot read
/// for the re-laid documents is no longer the one the peers rest on.
fn refresh(
    lake: &Path,
    market: &str,
    symbols: &[String],
    held: Artifact,
    stage1: Stage1<'_>,
) -> Result<Option<Requested>> {
    let asked_buckets: BTreeSet<u32> = symbols
        .iter()
        .map(|symbol| deep::bucket_of(symbol))
        .collect();
    let mut generations = held.generations.clone();
    let mut fresh: BTreeMap<u32, BTreeMap<String, DeepRow>> = BTreeMap::new();
    let mut rows = BTreeMap::new();
    for bucket in 0..DEEP_BUCKETS {
        let at = bucket as usize;
        let recorded = held.generations[at];
        if !asked_buckets.contains(&bucket)
            && deep::bucket_generation(lake, market, bucket)? == recorded
        {
            continue;
        }
        let (generation, latest) = deep::latest_in_bucket_at(lake, market, bucket)?;
        rows.extend(deep::latest_matching(&latest, symbols));
        if generation != recorded {
            generations[at] = generation;
            fresh.insert(bucket, latest);
        }
    }
    let moved: Vec<u32> = fresh.keys().copied().collect();
    // In a moved bucket, an analysis whose stored text is the one summarised keeps its row.
    let mut kept: Vec<PeerRow> = Vec::new();
    let mut relay: Vec<(u32, String, String, String)> = Vec::new();
    {
        let known: HashMap<(u32, &str), &PeerRow> = held
            .rows
            .iter()
            .map(|row| ((row.bucket, row.instrument_id.as_str()), row))
            .collect();
        for (bucket, latest) in fresh {
            for (instrument_id, row) in latest {
                let file_sha256 = sha256_hex(row.document.as_bytes());
                match known.get(&(bucket, instrument_id.as_str())) {
                    Some(&old) if old.file_sha256 == file_sha256 => kept.push(old.clone()),
                    _ => relay.push((bucket, instrument_id, row.document, file_sha256)),
                }
            }
        }
    }
    let mut ids: Vec<String> = symbols.to_vec();
    ids.extend(
        relay
            .iter()
            .map(|(_, instrument_id, _, _)| instrument_id.clone()),
    );
    let layer = stage1(lake, market, Some(ids.as_slice()))?;
    if layer.key() != held.stage1.as_deref() {
        return Ok(None);
    }
    let relaid = relay.len();
    let mut out: Vec<PeerRow> = held
        .rows
        .into_iter()
        .filter(|row| !moved.contains(&row.bucket))
        .collect();
    out.extend(kept);
    out.extend(
        relay
            .into_iter()
            .map(|(bucket, instrument_id, document, file_sha256)| {
                lay_row(&layer, bucket, instrument_id, document, file_sha256)
            }),
    );
    out.sort_by(|a, b| (a.bucket, &a.instrument_id).cmp(&(b.bucket, &b.instrument_id)));
    let refresh = if moved.is_empty() {
        Refresh::Kept
    } else {
        Refresh::Buckets {
            buckets: moved,
            relaid,
        }
    };
    let artifact = Artifact {
        market: held.market,
        stage1: held.stage1,
        formula_revision: held.formula_revision,
        generations,
        rows: out,
    };
    Ok(Some(Requested {
        layer,
        artifact,
        rows,
        refresh,
    }))
}

// ── the file ───────────────────────────────────────────────────────────────────────────────

/// The file's columns: the row's identity, the summary's, then per metric of [`METRICS`] (in that
/// order) `<metric>__value` and its four texts.
fn schema() -> Schema {
    let mut fields = vec![
        Field::new("bucket", DataType::UInt32, false),
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("file_sha256", DataType::Utf8, false),
        Field::new("not_peer_reason", DataType::Utf8, true),
        Field::new("symbol", DataType::Utf8, true),
        Field::new("sector", DataType::Utf8, true),
        Field::new("pit_cutoff", DataType::Utf8, true),
    ];
    for spec in &METRICS {
        fields.push(Field::new(
            format!("{}__value", spec.key),
            DataType::Float64,
            true,
        ));
        for part in OBSERVATION_TEXTS {
            fields.push(Field::new(
                format!("{}__{part}", spec.key),
                DataType::Utf8,
                true,
            ));
        }
    }
    Schema::new(fields)
}

/// The summary of a row that is a peer.
fn summary_of(row: &PeerRow) -> Option<&PeerSummary> {
    row.peer.as_ref().ok()
}

/// Observation `k` of a row that is a peer.
fn observation_of(row: &PeerRow, k: usize) -> Option<&Observation> {
    summary_of(row).and_then(|summary| summary.observations.get(k))
}

/// The rows as one batch (every value as held: a float bit for bit, an absent one `NULL`).
fn encode(rows: &[PeerRow]) -> Result<RecordBatch> {
    let mut columns: Vec<ArrayRef> = vec![
        Arc::new(UInt32Array::from_iter_values(rows.iter().map(|r| r.bucket))),
        Arc::new(StringArray::from_iter_values(
            rows.iter().map(|r| r.instrument_id.as_str()),
        )),
        Arc::new(StringArray::from_iter_values(
            rows.iter().map(|r| r.file_sha256.as_str()),
        )),
        Arc::new(
            rows.iter()
                .map(|r| r.peer.as_ref().err().map(String::as_str))
                .collect::<StringArray>(),
        ),
        Arc::new(
            rows.iter()
                .map(|r| summary_of(r).map(|s| s.symbol.as_str()))
                .collect::<StringArray>(),
        ),
        Arc::new(
            rows.iter()
                .map(|r| summary_of(r).and_then(|s| s.sector.as_deref()))
                .collect::<StringArray>(),
        ),
        Arc::new(
            rows.iter()
                .map(|r| summary_of(r).and_then(|s| s.pit_cutoff.as_deref()))
                .collect::<StringArray>(),
        ),
    ];
    for k in 0..METRICS.len() {
        let values: Vec<Option<f64>> = rows
            .iter()
            .map(|r| observation_of(r, k).and_then(|o| o.value))
            .collect();
        columns.push(Arc::new(Float64Array::from(values)));
        columns.push(Arc::new(
            rows.iter()
                .map(|r| observation_of(r, k).and_then(|o| o.reason.as_deref()))
                .collect::<StringArray>(),
        ));
        columns.push(Arc::new(
            rows.iter()
                .map(|r| observation_of(r, k).and_then(|o| o.as_of.as_deref()))
                .collect::<StringArray>(),
        ));
        columns.push(Arc::new(
            rows.iter()
                .map(|r| observation_of(r, k).and_then(|o| o.period.as_deref()))
                .collect::<StringArray>(),
        ));
        columns.push(Arc::new(
            rows.iter()
                .map(|r| observation_of(r, k).and_then(|o| o.unit.as_deref()))
                .collect::<StringArray>(),
        ));
    }
    Ok(RecordBatch::try_new(Arc::new(schema()), columns)?)
}

/// The file's key, as JSON text.
fn key_text(artifact: &Artifact) -> String {
    json!({
        "schema": SCHEMA,
        "market": artifact.market,
        "stage1": artifact.stage1,
        "formula_revision": artifact.formula_revision,
        "generations": artifact.generations,
    })
    .to_string()
}

/// Writes `artifact` to `path`: encoded whole, written and synced beside it, renamed over — a reader
/// sees the old file or the new one.
///
/// # Errors
///
/// The encoding or a file operation failed (the old file, if any, stays).
pub fn write(path: &Path, artifact: &Artifact) -> Result<()> {
    let batch = encode(&artifact.rows)?;
    let properties = WriterProperties::builder()
        .set_compression(Compression::ZSTD(ZstdLevel::default()))
        .set_key_value_metadata(Some(vec![KeyValue::new(
            KEY_METADATA.to_string(),
            key_text(artifact),
        )]))
        .build();
    let failed = |error: parquet::errors::ParquetError| {
        invalid(format!("{}: parquet: {error}", path.display()))
    };
    let mut writer =
        ArrowWriter::try_new(Vec::<u8>::new(), batch.schema(), Some(properties)).map_err(failed)?;
    writer.write(&batch).map_err(failed)?;
    let bytes = writer.into_inner().map_err(failed)?;
    if let Some(parent) = path.parent() {
        layout::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("parquet.{}.tmp", std::process::id()));
    layout::write_sync(&tmp, &bytes)?;
    if let Err(error) = layout::rename(&tmp, path) {
        let _ = layout::remove_file(&tmp);
        return Err(error.into());
    }
    Ok(())
}

/// The kept peers at `path` (`None` when there is no file).
///
/// # Errors
///
/// The file could not be read or is not one of these files (its key, a column, a row): the caller
/// reads the market again.
pub fn read(path: &Path) -> Result<Option<Artifact>> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let unreadable = |what: String| invalid(format!("{}: {what}", path.display()));
    let builder = ParquetRecordBatchReaderBuilder::try_new(file)
        .map_err(|error| unreadable(format!("parquet: {error}")))?;
    let key = builder
        .metadata()
        .file_metadata()
        .key_value_metadata()
        .and_then(|entries| entries.iter().find(|entry| entry.key == KEY_METADATA))
        .and_then(|entry| entry.value.clone())
        .ok_or_else(|| unreadable(format!("no {KEY_METADATA}")))?;
    let reader = builder
        .build()
        .map_err(|error| unreadable(format!("parquet: {error}")))?;
    let mut batches: Vec<RecordBatch> = Vec::new();
    for batch in reader {
        batches.push(batch?);
    }
    let key = serde_json::from_str::<Value>(&key)
        .map_err(|error| unreadable(format!("{KEY_METADATA}: {error}")))?;
    if key.get("schema").and_then(Value::as_str) != Some(SCHEMA) {
        return Err(unreadable(format!(
            "schema {} — {SCHEMA} expected",
            key.get("schema").unwrap_or(&Value::Null)
        )));
    }
    let text_field = |name: &str| -> Result<String> {
        key.get(name)
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| unreadable(format!("{KEY_METADATA}.{name} missing")))
    };
    let market = text_field("market")?;
    let formula_revision = text_field("formula_revision")?;
    let stage1 = match key.get("stage1") {
        Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.clone()),
        _ => return Err(unreadable(format!("{KEY_METADATA}.stage1 missing"))),
    };
    let generations = key
        .get("generations")
        .and_then(Value::as_array)
        .ok_or_else(|| unreadable(format!("{KEY_METADATA}.generations missing")))?
        .iter()
        .map(|generation| match generation {
            Value::Null => Ok(None),
            other => other
                .as_u64()
                .map(Some)
                .ok_or_else(|| unreadable(format!("{KEY_METADATA}.generations holds {other}"))),
        })
        .collect::<Result<Vec<Option<u64>>>>()?;
    let mut rows = Vec::new();
    for batch in &batches {
        rows.extend(decode(batch)?);
    }
    if let Some(row) = rows.iter().find(|row| row.bucket >= DEEP_BUCKETS) {
        return Err(unreadable(format!(
            "{} in bucket {} — 0..{DEEP_BUCKETS}",
            row.instrument_id, row.bucket
        )));
    }
    rows.sort_by(|a, b| (a.bucket, &a.instrument_id).cmp(&(b.bucket, &b.instrument_id)));
    Ok(Some(Artifact {
        market,
        stage1,
        formula_revision,
        generations,
        rows,
    }))
}

/// The four text columns and the value column of one metric.
type MetricColumns<'a> = (
    &'a Float64Array,
    &'a StringArray,
    &'a StringArray,
    &'a StringArray,
    &'a StringArray,
);

/// One batch of the file → its rows.
fn decode(batch: &RecordBatch) -> Result<Vec<PeerRow>> {
    let text = |name: &str| column::<StringArray>(batch, name);
    let buckets = column::<UInt32Array>(batch, "bucket")?;
    let ids = text("instrument_id")?;
    let shas = text("file_sha256")?;
    let not_peer = text("not_peer_reason")?;
    let symbols = text("symbol")?;
    let sectors = text("sector")?;
    let cutoffs = text("pit_cutoff")?;
    let mut metrics: Vec<MetricColumns<'_>> = Vec::with_capacity(METRICS.len());
    for spec in &METRICS {
        let key = spec.key;
        metrics.push((
            column::<Float64Array>(batch, &format!("{key}__value"))?,
            text(&format!("{key}__reason"))?,
            text(&format!("{key}__as_of"))?,
            text(&format!("{key}__period"))?,
            text(&format!("{key}__unit"))?,
        ));
    }
    let owned = |array: &StringArray, i: usize| opt_str(array, i).map(str::to_string);
    (0..batch.num_rows())
        .map(|i| -> Result<PeerRow> {
            let peer = match owned(not_peer, i) {
                Some(why) => Err(why),
                None => {
                    let symbol = owned(symbols, i).ok_or_else(|| {
                        invalid(format!("peer row {} without symbol", ids.value(i)))
                    })?;
                    let observations = metrics
                        .iter()
                        .map(|&(value, reason, as_of, period, unit)| Observation {
                            value: opt_f64(value, i),
                            reason: owned(reason, i),
                            as_of: owned(as_of, i),
                            period: owned(period, i),
                            unit: owned(unit, i),
                        })
                        .collect();
                    Ok(PeerSummary {
                        symbol,
                        sector: owned(sectors, i),
                        pit_cutoff: owned(cutoffs, i),
                        observations,
                    })
                }
            };
            Ok(PeerRow {
                bucket: u32_at(buckets, i),
                instrument_id: ids.value(i).to_string(),
                file_sha256: shas.value(i).to_string(),
                peer,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(symbol: &str, value: Option<f64>) -> PeerSummary {
        PeerSummary {
            symbol: symbol.to_string(),
            sector: Some("전기·전자".to_string()),
            pit_cutoff: Some("2026-10-14T06:30:00Z".to_string()),
            observations: METRICS
                .iter()
                .map(|spec| match value {
                    Some(v) => Observation {
                        value: Some(v),
                        as_of: Some("2026-10-14T06:30:00Z".to_string()),
                        period: spec.has_history.then(|| "2025FY".to_string()),
                        unit: (spec.key == "market_cap").then(|| "KRW".to_string()),
                        ..Observation::default()
                    },
                    None => Observation::missing(format!("{} 값 없음", spec.key), None, None),
                })
                .collect(),
        }
    }

    fn artifact() -> Artifact {
        let mut generations = vec![None; DEEP_BUCKETS as usize];
        generations[3] = Some(7);
        generations[9] = Some(2);
        Artifact {
            market: "KR".to_string(),
            stage1: Some("2026-10-16:1:1:20".to_string()),
            formula_revision: formula_revision().to_string(),
            generations,
            rows: vec![
                PeerRow {
                    bucket: 3,
                    instrument_id: "005930".to_string(),
                    file_sha256: "a".repeat(64),
                    peer: Ok(summary("005930", Some(1.5e15))),
                },
                PeerRow {
                    bucket: 3,
                    instrument_id: "000660".to_string(),
                    file_sha256: "b".repeat(64),
                    peer: Err("1단 위에 겹치지 못함 — 읽기 실패".to_string()),
                },
                PeerRow {
                    bucket: 9,
                    instrument_id: "035420".to_string(),
                    file_sha256: "c".repeat(64),
                    peer: Ok(summary("035420", None)),
                },
            ],
        }
    }

    #[test]
    fn the_file_keeps_every_value_and_reason_as_held() {
        let dir = std::env::temp_dir().join(format!(
            "stock-analysis-peers-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let file = path(&dir, "KR");
        assert_eq!(read(&file).expect("no file is no error"), None);
        let mut kept = artifact();
        write(&file, &kept).expect("write");
        // `read` returns the rows in bucket then instrument order.
        kept.rows
            .sort_by(|a, b| (a.bucket, &a.instrument_id).cmp(&(b.bucket, &b.instrument_id)));
        let back = read(&file).expect("read").expect("a file");
        assert_eq!(back, kept);
        assert_eq!(
            back.summaries()
                .iter()
                .map(|s| s.symbol.as_str())
                .collect::<Vec<_>>(),
            vec!["005930", "035420"],
            "a row that is not a peer is left out, the rest by instrument"
        );
        std::fs::write(&file, b"not parquet").expect("overwrite");
        assert!(read(&file).is_err(), "an unreadable file is an error");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_key_that_moved_is_stale_with_its_reason() {
        let kept = artifact();
        assert_eq!(kept.stale_because("KR", Some("2026-10-16:1:1:20")), None);
        assert_eq!(
            kept.stale_because("KR", Some("2026-10-17:1:1:20")),
            Some("1단 열쇠 다름(2026-10-16:1:1:20 → 2026-10-17:1:1:20)".to_string())
        );
        assert_eq!(
            kept.stale_because("KR", None),
            Some("1단 열쇠 다름(2026-10-16:1:1:20 → None)".to_string())
        );
        assert!(
            kept.stale_because("US", Some("2026-10-16:1:1:20"))
                .is_some()
        );
        let mut old = kept;
        old.formula_revision = "0000000000000000".to_string();
        assert!(
            old.stale_because("KR", Some("2026-10-16:1:1:20"))
                .is_some_and(|why| why.starts_with("공식 판본 다름"))
        );
    }
}
