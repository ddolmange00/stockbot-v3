//! Deep analyses in the lake (`analysis_deep.v1`): the converter from the old per-symbol JSON
//! files (`data/observe/company_analysis/<M>_<S>.json`) and the reader `stock-surface` uses.
//!
//! The converter moves each file's bytes verbatim into one row (identity, cutoff, sha256,
//! size and mtime as columns), so every document's own `analysis_id` still verifies and the
//! old file can be checked against the lake before it is deleted ([`verify`]). It is
//! incremental: a file whose sha256 is already a row adds nothing, a changed file adds a row
//! (the older revision stays — a past view keeps its document). Reading takes, per
//! instrument, the row with the latest `pit_cutoff`.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use arrow::array::{Int64Array, RecordBatch, StringArray};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use stock_lake::analysis_schema::{
    ANALYSIS_DEEP_DATASET, ANALYSIS_DEEP_V1, analysis_deep_schema_v1,
};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::layout;

use crate::WRITER_ID;
use crate::error::{Result, invalid};
use crate::ingest::read_committed;
use crate::table::{Cell, Table, column, opt_i64};

/// One deep analysis row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeepRow {
    /// Ticker.
    pub instrument_id: String,
    /// `KR` | `US`.
    pub market: String,
    /// The document's own content address.
    pub analysis_id: String,
    /// Producer revision label.
    pub revision: String,
    /// The document's `pit_cutoff`, verbatim.
    pub pit_cutoff: String,
    /// The same instant, UTC ns.
    pub pit_cutoff_ns: i64,
    /// Repository-relative path it was imported from.
    pub source_path: String,
    /// sha256 of the imported bytes.
    pub source_sha256: String,
    /// Size of the imported bytes.
    pub source_bytes: i64,
    /// mtime of the imported file, UTC ns.
    pub source_mtime_ns: Option<i64>,
    /// When it was imported.
    pub imported_at_ns: i64,
    /// The document text.
    pub document: String,
}

/// Partition of a market's deep analyses.
pub fn deep_partition(market: &str) -> String {
    format!("market={market}")
}

fn rows_of(batch: &RecordBatch) -> Result<Vec<DeepRow>> {
    let s = |name: &str| column::<StringArray>(batch, name);
    let (ids, markets, aids, revs, pits) = (
        s("instrument_id")?,
        s("market")?,
        s("analysis_id")?,
        s("revision")?,
        s("pit_cutoff")?,
    );
    let (paths, shas, docs) = (s("source_path")?, s("source_sha256")?, s("document")?);
    let pit_ns = column::<Int64Array>(batch, "pit_cutoff_ns")?;
    let bytes = column::<Int64Array>(batch, "source_bytes")?;
    let mtime = column::<Int64Array>(batch, "source_mtime_ns")?;
    let imported = column::<Int64Array>(batch, "imported_at_ns")?;
    Ok((0..batch.num_rows())
        .map(|i| DeepRow {
            instrument_id: ids.value(i).to_string(),
            market: markets.value(i).to_string(),
            analysis_id: aids.value(i).to_string(),
            revision: revs.value(i).to_string(),
            pit_cutoff: pits.value(i).to_string(),
            pit_cutoff_ns: pit_ns.value(i),
            source_path: paths.value(i).to_string(),
            source_sha256: shas.value(i).to_string(),
            source_bytes: bytes.value(i),
            source_mtime_ns: opt_i64(mtime, i),
            imported_at_ns: imported.value(i),
            document: docs.value(i).to_string(),
        })
        .collect())
}

fn batch_of(rows: &[DeepRow]) -> Result<RecordBatch> {
    let table = Table::new(analysis_deep_schema_v1());
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let mut c = table.row();
        let s = |v: &str| Cell::Str(v.to_string());
        table.set(&mut c, "instrument_id", s(&r.instrument_id))?;
        table.set(&mut c, "market", s(&r.market))?;
        table.set(&mut c, "analysis_id", s(&r.analysis_id))?;
        table.set(&mut c, "revision", s(&r.revision))?;
        table.set(&mut c, "pit_cutoff", s(&r.pit_cutoff))?;
        table.set(&mut c, "pit_cutoff_ns", Cell::I64(r.pit_cutoff_ns))?;
        table.set(&mut c, "source_path", s(&r.source_path))?;
        table.set(&mut c, "source_sha256", s(&r.source_sha256))?;
        table.set(&mut c, "source_bytes", Cell::I64(r.source_bytes))?;
        table.set(&mut c, "source_mtime_ns", Cell::opt_i64(r.source_mtime_ns))?;
        table.set(&mut c, "imported_at_ns", Cell::I64(r.imported_at_ns))?;
        table.set(&mut c, "document", s(&r.document))?;
        out.push(c);
    }
    table.batch(&out)
}

/// Committed deep rows of `market` (empty when none).
pub fn read_rows(lake: &Path, market: &str) -> Result<(Option<u64>, Vec<DeepRow>)> {
    match read_committed(lake, ANALYSIS_DEEP_DATASET, &deep_partition(market))? {
        Some((generation, batches)) => {
            let mut rows = Vec::new();
            for batch in &batches {
                rows.extend(rows_of(batch)?);
            }
            Ok((Some(generation), rows))
        }
        None => Ok((None, Vec::new())),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn pit_ns(text: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(&text.replace(' ', "T"))
        .ok()
        .and_then(|t| t.timestamp_nanos_opt())
}

/// What one conversion did.
#[derive(Clone, Debug, Default)]
pub struct ConvertReport {
    /// Files examined.
    pub files: usize,
    /// Bytes of those files.
    pub file_bytes: u64,
    /// Files already in the lake with the same sha256.
    pub unchanged: usize,
    /// Rows added.
    pub added: usize,
    /// Files refused, with why.
    pub refused: Vec<(String, String)>,
    /// Rows in the partition after the conversion.
    pub rows: usize,
    /// Generation committed or left in place.
    pub generation: Option<u64>,
}

/// Imports every `<market>_*.json` of `observe_dir/company_analysis` into `lake`.
pub fn convert(data_root: &Path, lake: &Path, market: &str, now_ns: i64) -> Result<ConvertReport> {
    let folder = data_root.join("observe").join("company_analysis");
    let (generation, mut rows) = read_rows(lake, market)?;
    let known: std::collections::HashSet<String> =
        rows.iter().map(|r| r.source_sha256.clone()).collect();
    let mut report = ConvertReport {
        generation,
        ..ConvertReport::default()
    };
    let mut paths: Vec<PathBuf> = match std::fs::read_dir(&folder) {
        Ok(entries) => entries
            .filter_map(std::result::Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.extension().is_some_and(|x| x == "json")
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with(&format!("{market}_")))
            })
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error.into()),
    };
    paths.sort();
    for path in paths {
        report.files += 1;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        let bytes = std::fs::read(&path)?;
        report.file_bytes += bytes.len() as u64;
        let sha = sha256_hex(&bytes);
        if known.contains(&sha) {
            report.unchanged += 1;
            continue;
        }
        let Ok(text) = String::from_utf8(bytes.clone()) else {
            report.refused.push((name, "UTF-8 아님".into()));
            continue;
        };
        let doc: Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(e) => {
                report.refused.push((name, format!("JSON 아님 — {e}")));
                continue;
            }
        };
        let field = |key: &str| doc.get(key).and_then(Value::as_str).map(str::to_string);
        let identity = doc.get("identity");
        let symbol = identity
            .and_then(|i| i.get("symbol"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let doc_market = identity
            .and_then(|i| i.get("market"))
            .and_then(Value::as_str);
        let expected = name
            .trim_end_matches(".json")
            .split_once('_')
            .map(|(_, rest)| rest)
            .unwrap_or_default()
            .to_string();
        let (Some(schema), Some(analysis_id), Some(revision), Some(pit), Some(symbol)) = (
            field("schema_version"),
            field("analysis_id"),
            field("revision"),
            field("pit_cutoff"),
            symbol,
        ) else {
            report
                .refused
                .push((name, "company_analysis.v1 필수 필드 없음".into()));
            continue;
        };
        if schema != "company_analysis.v1" || doc_market != Some(market) || symbol != expected {
            report.refused.push((
                name,
                format!("신원·스키마 불일치 ({schema} {doc_market:?}:{symbol})"),
            ));
            continue;
        }
        let Some(cutoff_ns) = pit_ns(&pit) else {
            report
                .refused
                .push((name, format!("pit_cutoff {pit} 해석 불가")));
            continue;
        };
        let mtime = std::fs::metadata(&path)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_nanos()).ok());
        rows.push(DeepRow {
            instrument_id: symbol,
            market: market.to_string(),
            analysis_id,
            revision,
            pit_cutoff: pit,
            pit_cutoff_ns: cutoff_ns,
            source_path: format!("data/observe/company_analysis/{name}"),
            source_bytes: i64::try_from(text.len()).unwrap_or(i64::MAX),
            source_sha256: sha,
            source_mtime_ns: mtime,
            imported_at_ns: now_ns,
            document: text,
        });
        report.added += 1;
    }
    report.rows = rows.len();
    if report.added > 0 {
        // One row per (instrument, analysis_id): a re-produced identical document is the same row.
        rows.sort_by(|a, b| {
            (&a.instrument_id, a.pit_cutoff_ns, &a.analysis_id).cmp(&(
                &b.instrument_id,
                b.pit_cutoff_ns,
                &b.analysis_id,
            ))
        });
        rows.dedup_by(|b, a| a.instrument_id == b.instrument_id && a.analysis_id == b.analysis_id);
        report.rows = rows.len();
        let batch = batch_of(&rows)?;
        let revisions = vec![
            "id-scheme:raw".to_string(),
            format!("deep-import:{}", rows.len()),
        ];
        let manifest = commit_partition(&CommitRequest {
            root: lake,
            dataset: ANALYSIS_DEEP_DATASET,
            partition: &deep_partition(market),
            batches: &[batch],
            schema_version: ANALYSIS_DEEP_V1,
            key_columns: &["instrument_id", "analysis_id"],
            expected_prev: generation.unwrap_or(0),
            writer_id: WRITER_ID,
            source_revisions: &revisions,
            heartbeat_rows: Some(64),
        })?;
        report.generation = Some(manifest.generation());
    }
    Ok(report)
}

/// Files of `market` whose bytes are in the lake verbatim (sha256 equal) — the old files a
/// deletion may remove — and those that are not.
#[allow(clippy::type_complexity)]
pub fn verify(
    data_root: &Path,
    lake: &Path,
    market: &str,
) -> Result<(Vec<(PathBuf, u64)>, Vec<PathBuf>)> {
    let (_, rows) = read_rows(lake, market)?;
    let known: std::collections::HashSet<&str> =
        rows.iter().map(|r| r.source_sha256.as_str()).collect();
    let folder = data_root.join("observe").join("company_analysis");
    let mut present = Vec::new();
    let mut absent = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&folder) {
        for entry in entries.filter_map(std::result::Result::ok) {
            let path = entry.path();
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_string();
            if !name.starts_with(&format!("{market}_")) || !name.ends_with(".json") {
                continue;
            }
            let bytes = std::fs::read(&path)?;
            if known.contains(sha256_hex(&bytes).as_str()) {
                present.push((path, bytes.len() as u64));
            } else {
                absent.push(path);
            }
        }
    }
    Ok((present, absent))
}

// ── reading ─────────────────────────────────────────────────────────────────

/// The newest deep document of every instrument of one market, at one generation.
#[derive(Debug)]
pub struct DeepSnapshot {
    /// Generation read.
    pub generation: u64,
    latest: HashMap<String, (i64, Arc<str>, String)>,
}

impl DeepSnapshot {
    /// Newest document of `symbol`: `(pit_cutoff_ns, text, source_path)`.
    pub fn get(&self, symbol: &str) -> Option<(i64, Arc<str>, String)> {
        self.latest
            .get(symbol)
            .or_else(|| self.latest.get(&symbol.to_ascii_uppercase()))
            .cloned()
    }

    /// Instruments held.
    pub fn len(&self) -> usize {
        self.latest.len()
    }

    /// Nothing held.
    pub fn is_empty(&self) -> bool {
        self.latest.is_empty()
    }
}

/// Parsed document of a deep row, or why not.
pub fn parse(text: &str) -> std::result::Result<Map<String, Value>, String> {
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(doc)) => Ok(doc),
        Ok(_) => Err("최상위가 객체가 아님".into()),
        Err(e) => Err(format!("JSON 아님 — {e}")),
    }
}

/// Deep snapshots shared by requests, keyed by (lake, market) and the committed generation.
#[derive(Debug, Default)]
pub struct DeepCache {
    held: Mutex<BTreeMap<(PathBuf, String), Arc<DeepSnapshot>>>,
}

impl DeepCache {
    /// The process-wide cache.
    pub fn global() -> &'static DeepCache {
        static CACHE: OnceLock<DeepCache> = OnceLock::new();
        CACHE.get_or_init(DeepCache::default)
    }

    /// The market's deep snapshot (`None` when nothing was imported).
    pub fn snapshot(&self, lake: &Path, market: &str) -> Result<Option<Arc<DeepSnapshot>>> {
        let dir = layout::partition_dir(lake, ANALYSIS_DEEP_DATASET, &deep_partition(market))?;
        let Some(generation) = layout::read_current(&dir)? else {
            return Ok(None);
        };
        let key = (lake.to_path_buf(), market.to_string());
        if let Some(held) = self
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            && held.generation == generation
        {
            return Ok(Some(held.clone()));
        }
        let (read_generation, rows) = read_rows(lake, market)?;
        let Some(read_generation) = read_generation else {
            return Ok(None);
        };
        let mut latest: HashMap<String, (i64, Arc<str>, String)> = HashMap::new();
        for row in rows {
            let newer = latest
                .get(&row.instrument_id)
                .is_none_or(|(ns, _, _)| row.pit_cutoff_ns > *ns);
            if newer {
                latest.insert(
                    row.instrument_id,
                    (row.pit_cutoff_ns, Arc::from(row.document), row.source_path),
                );
            }
        }
        let snapshot = Arc::new(DeepSnapshot {
            generation: read_generation,
            latest,
        });
        self.held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, snapshot.clone());
        Ok(Some(snapshot))
    }
}

/// Refuses an unknown market before any path is built from it.
pub fn check_market(market: &str) -> Result<()> {
    if matches!(market, "KR" | "US") {
        Ok(())
    } else {
        Err(invalid(format!("unsupported market {market:?}")))
    }
}
