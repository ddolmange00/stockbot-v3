//! The deep producer's provider response cache in the analysis lake (`provider_cache.v1`) and
//! the converter from the old per-request JSON files (`data/observe/dart_analysis_cache/*.json`
//! other than the documents and digests [`crate::filings`] keeps).
//!
//! A cache, not a ledger: an entry is a key (the old file's stem, e.g.
//! `financial_00126380_2024_11011_CFS`) and the cached JSON verbatim; writing a key again
//! replaces its row. Keys are grouped by kind (the stem's leading word — `financial`,
//! `governance`, …) and hashed into [`buckets_of`] partitions per kind — sized from the old cache
//! (2026-09-28: financial 7,706 files / 863 MB, governance 22,585 / 94 MB, disclosures 9,628 /
//! 87 MB, structured 13,217 / 7 MB; treasury — RPT-N1's 자기주식 현황, ~2.6k filers × 8 reports of a
//! few KB, sized as governance) so a partition holds well under 1 MB of JSON: a read of one key
//! decodes that much (≈1–2 ms), a write rewrites only that. Bulk readers group their keys by
//! partition ([`cache_partition`]) and read each partition once.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use arrow::array::{Int64Array, RecordBatch, StringArray};
use stock_lake::analysis_schema::{
    PROVIDER_CACHE_DATASET, PROVIDER_CACHE_V1, provider_cache_schema_v1,
};

use crate::docstore::{self, AppendOutcome, DocRow, DocSpec, fnv1a32, mtime_ns, sha256_hex};
use crate::error::{Result, invalid};
use crate::table::{Cell, Table, column, opt_i64};

/// Key buckets of a kind. Fixed per kind: changing one moves that kind's rows.
///
/// A write rewrites each bucket it touches whole ([`docstore::upsert`]), so a kind of many large
/// entries gets many buckets: `bizdoc` (every KR company's latest 사업보고서 cut, ~200 KB each, about
/// 2,660 a year — RPT-N8), `tenk` (every US filer's latest 10-K cut — Item 1A and the segment and
/// customer facts, ~4–5 thousand filers) and `riskdoc` (the 위험관리 section, tens of KB) keep a
/// bucket near half a megabyte, where 16 would make every 20-document flush rewrite hundreds of
/// megabytes.
pub fn buckets_of(kind: &str) -> u32 {
    match kind {
        "financial" | "bizdoc" | "tenk" => 1024,
        "governance" | "disclosures" | "treasury" | "riskdoc" => 256,
        // `tenkcik`: one small ask record per US filer (~6 thousand), rewritten as asked.
        // `calendar`: Finnhub's earnings calendar of the US coverage (~1,100 names), a read of
        // ~2–3 KB a ticker daily near an event, else weekly (`stock-filings finnhub-pass`).
        "structured" | "tenkcik" | "calendar" => 64,
        "corp_codes" => 1,
        _ => 16,
    }
}

/// The dataset as the write path sees it.
pub const CACHE_SPEC: DocSpec = DocSpec {
    dataset: PROVIDER_CACHE_DATASET,
    version: PROVIDER_CACHE_V1,
    key_columns: &["cache_key"],
};

/// Kinds whose name is two words (the rest are the stem's first word).
const TWO_WORD_KINDS: [&str; 3] = ["business_document", "business_report", "corp_codes"];

/// Old-cache stems [`crate::filings`] converts instead.
const FILING_PREFIXES: [&str; 2] = ["doc_html_", "llm_digest_"];

/// One cache entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheRow {
    /// Provider family (`dart`).
    pub source: String,
    /// Response kind (partition).
    pub kind: String,
    /// The key.
    pub cache_key: String,
    /// The cached JSON verbatim.
    pub record: String,
    /// sha256 of `record`.
    pub record_sha256: String,
    /// Size of `record`.
    pub record_bytes: i64,
    /// Where the row came from.
    pub source_path: String,
    /// mtime of the imported file, UTC ns.
    pub source_mtime_ns: Option<i64>,
    /// When the entry was written (the file's mtime for an import), UTC ns.
    pub written_at_ns: i64,
}

impl DocRow for CacheRow {
    fn key(&self) -> String {
        self.cache_key.clone()
    }

    fn digest(&self) -> Option<&str> {
        Some(&self.record_sha256)
    }

    fn order(&self) -> (String, i64) {
        (self.cache_key.clone(), 0)
    }

    fn batch(rows: &[Self]) -> Result<RecordBatch> {
        let table = Table::new(provider_cache_schema_v1());
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let mut c = table.row();
            let s = |v: &str| Cell::Str(v.to_string());
            table.set(&mut c, "source", s(&r.source))?;
            table.set(&mut c, "kind", s(&r.kind))?;
            table.set(&mut c, "cache_key", s(&r.cache_key))?;
            table.set(&mut c, "record", s(&r.record))?;
            table.set(&mut c, "record_sha256", s(&r.record_sha256))?;
            table.set(&mut c, "record_bytes", Cell::I64(r.record_bytes))?;
            table.set(&mut c, "source_path", s(&r.source_path))?;
            table.set(&mut c, "source_mtime_ns", Cell::opt_i64(r.source_mtime_ns))?;
            table.set(&mut c, "written_at_ns", Cell::I64(r.written_at_ns))?;
            out.push(c);
        }
        table.batch(&out)
    }

    fn rows(batch: &RecordBatch) -> Result<Vec<Self>> {
        let s = |name: &str| column::<StringArray>(batch, name);
        let (sources, kinds, keys, records, shas, paths) = (
            s("source")?,
            s("kind")?,
            s("cache_key")?,
            s("record")?,
            s("record_sha256")?,
            s("source_path")?,
        );
        let bytes = column::<Int64Array>(batch, "record_bytes")?;
        let mtimes = column::<Int64Array>(batch, "source_mtime_ns")?;
        let written = column::<Int64Array>(batch, "written_at_ns")?;
        Ok((0..batch.num_rows())
            .map(|i| CacheRow {
                source: sources.value(i).to_string(),
                kind: kinds.value(i).to_string(),
                cache_key: keys.value(i).to_string(),
                record: records.value(i).to_string(),
                record_sha256: shas.value(i).to_string(),
                record_bytes: bytes.value(i),
                source_path: paths.value(i).to_string(),
                source_mtime_ns: opt_i64(mtimes, i),
                written_at_ns: written.value(i),
            })
            .collect())
    }
}

fn check_word(field: &str, value: &str) -> Result<()> {
    let ok = !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if ok {
        Ok(())
    } else {
        Err(invalid(format!(
            "{field} {value:?} is not [a-z0-9_]{{1,64}}"
        )))
    }
}

fn check_key(key: &str) -> Result<()> {
    let ok = !key.is_empty()
        && key.len() <= 200
        && !key.starts_with('.')
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
    if ok {
        Ok(())
    } else {
        Err(invalid(format!("cache key {key:?} is not [A-Za-z0-9_.-]+")))
    }
}

/// The kind of a key: a known two-word kind, else the key's first word (`[a-z0-9]`).
pub fn kind_of(key: &str) -> String {
    for kind in TWO_WORD_KINDS {
        if key == kind || key.starts_with(&format!("{kind}_")) {
            return kind.to_string();
        }
    }
    let head = key
        .split('_')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !head.is_empty() && head.bytes().all(|b| b.is_ascii_alphanumeric()) {
        head
    } else {
        "other".to_string()
    }
}

/// Partition of a key: `source=<S>/kind=<K>/bucket=<NNNN>`.
pub fn cache_partition(source: &str, key: &str) -> Result<String> {
    check_word("source", source)?;
    check_key(key)?;
    let kind = kind_of(key);
    let bucket = fnv1a32(key.bytes()) % buckets_of(&kind);
    Ok(format!("source={source}/kind={kind}/bucket={bucket:04}"))
}

/// An entry row (`source_path` = `producer:<writer>`).
pub fn entry(
    source: &str,
    key: &str,
    record: String,
    writer: &str,
    now_ns: i64,
) -> Result<CacheRow> {
    check_word("source", source)?;
    check_key(key)?;
    Ok(CacheRow {
        source: source.to_string(),
        kind: kind_of(key),
        cache_key: key.to_string(),
        record_sha256: sha256_hex(record.as_bytes()),
        record_bytes: i64::try_from(record.len()).unwrap_or(i64::MAX),
        record,
        source_path: format!("producer:{writer}"),
        source_mtime_ns: None,
        written_at_ns: now_ns,
    })
}

/// What one put did.
#[derive(Clone, Debug, Default)]
pub struct PutReport {
    /// Keys added.
    pub added: usize,
    /// Keys whose entry was replaced.
    pub replaced: usize,
    /// Keys already holding the same content.
    pub unchanged: usize,
    /// Each touched partition.
    pub partitions: Vec<AppendOutcome>,
}

/// Writes entries (one commit per touched partition; a key written again is replaced).
pub fn put(lake: &Path, rows: Vec<CacheRow>, now_ns: i64) -> Result<PutReport> {
    let mut grouped: BTreeMap<String, Vec<CacheRow>> = BTreeMap::new();
    for row in rows {
        grouped
            .entry(cache_partition(&row.source, &row.cache_key)?)
            .or_default()
            .push(row);
    }
    let mut report = PutReport::default();
    for (partition, rows) in grouped {
        let outcome = docstore::upsert(lake, &CACHE_SPEC, &partition, rows, now_ns)?;
        report.added += outcome.added;
        report.replaced += outcome.replaced;
        report.unchanged += outcome.unchanged;
        report.partitions.push(outcome);
    }
    Ok(report)
}

/// The entries of the asked keys (absent keys are absent), each partition read once.
pub fn get(lake: &Path, source: &str, keys: &[String]) -> Result<HashMap<String, CacheRow>> {
    let mut by_partition: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for key in keys {
        by_partition
            .entry(cache_partition(source, key)?)
            .or_default()
            .push(key);
    }
    let mut out = HashMap::new();
    for (partition, wanted) in by_partition {
        let (_, rows) = docstore::read::<CacheRow>(lake, &CACHE_SPEC, &partition)?;
        for row in rows {
            if wanted.contains(&row.cache_key.as_str()) {
                out.insert(row.cache_key.clone(), row);
            }
        }
    }
    Ok(out)
}

/// Every entry of `source` / `kind`, one bucket read at a time — a kind's whole cache is never
/// held at once; a bucket that cannot be read yields its error.
pub fn entries<'a>(
    lake: &'a Path,
    source: &'a str,
    kind: &'a str,
) -> impl Iterator<Item = Result<CacheRow>> + 'a {
    (0..buckets_of(kind)).flat_map(move |bucket| {
        let partition = format!("source={source}/kind={kind}/bucket={bucket:04}");
        match docstore::read::<CacheRow>(lake, &CACHE_SPEC, &partition) {
            Ok((_, rows)) => rows.into_iter().map(Ok).collect::<Vec<_>>(),
            Err(e) => vec![Err(e)],
        }
    })
}

// ── converting the old cache ────────────────────────────────────────────────

/// What one conversion (or verification) found.
#[derive(Clone, Debug, Default)]
pub struct ConvertReport {
    /// Files examined.
    pub files: usize,
    /// Their bytes.
    pub bytes: u64,
    /// Files by kind.
    pub kinds: BTreeMap<String, (usize, u64)>,
    /// Entries added.
    pub added: usize,
    /// Entries replaced (a file newer than the stored entry).
    pub replaced: usize,
    /// Entries already stored.
    pub unchanged: usize,
    /// Files refused (or, when verifying, not in the lake), with why.
    pub refused: Vec<(String, String)>,
    /// Partitions touched (or read).
    pub partitions: usize,
}

fn legacy_files(
    folder: &Path,
    report: &mut ConvertReport,
) -> Result<BTreeMap<String, Vec<(String, PathBuf)>>> {
    let mut grouped: BTreeMap<String, Vec<(String, PathBuf)>> = BTreeMap::new();
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(grouped),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(stem) = name.strip_suffix(".json") else {
            continue;
        };
        if FILING_PREFIXES.iter().any(|p| stem.starts_with(p)) {
            continue;
        }
        match cache_partition("dart", stem) {
            Ok(partition) => grouped
                .entry(partition)
                .or_default()
                .push((stem.to_string(), entry.path())),
            Err(error) => report.refused.push((name, error.to_string())),
        }
    }
    for files in grouped.values_mut() {
        files.sort();
    }
    Ok(grouped)
}

fn legacy_row(key: &str, path: &Path, bytes: Vec<u8>) -> std::result::Result<CacheRow, String> {
    let record = String::from_utf8(bytes).map_err(|_| "UTF-8 아님".to_string())?;
    if serde_json::from_str::<serde_json::Value>(&record).is_err() {
        return Err("JSON 아님".into());
    }
    let mtime = mtime_ns(path);
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    Ok(CacheRow {
        source: "dart".into(),
        kind: kind_of(key),
        cache_key: key.to_string(),
        record_sha256: sha256_hex(record.as_bytes()),
        record_bytes: i64::try_from(record.len()).unwrap_or(i64::MAX),
        record,
        source_path: format!("data/{}/{name}", crate::filings::LEGACY_CACHE_DIR),
        source_mtime_ns: mtime,
        written_at_ns: mtime.unwrap_or(0),
    })
}

fn now_ns() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_nanos()).ok())
        .unwrap_or(0)
}

/// Imports the old cache files of `data_root` (all but documents and digests) into `lake`, one
/// partition at a time. A stored entry newer than its file (written by the new store since) is
/// kept; an older one is replaced by the file.
pub fn convert(data_root: &Path, lake: &Path) -> Result<ConvertReport> {
    let mut report = ConvertReport::default();
    let folder = data_root.join(crate::filings::LEGACY_CACHE_DIR);
    for (partition, files) in legacy_files(&folder, &mut report)? {
        let (_, stored) = docstore::read::<CacheRow>(lake, &CACHE_SPEC, &partition)?;
        let newer: HashMap<&str, i64> = stored
            .iter()
            .map(|row| (row.cache_key.as_str(), row.written_at_ns))
            .collect();
        let mut rows = Vec::with_capacity(files.len());
        for (key, path) in files {
            let bytes = std::fs::read(&path)?;
            report.files += 1;
            report.bytes += bytes.len() as u64;
            let kind = report.kinds.entry(kind_of(&key)).or_default();
            kind.0 += 1;
            kind.1 += bytes.len() as u64;
            match legacy_row(&key, &path, bytes) {
                Ok(row)
                    if newer
                        .get(key.as_str())
                        .is_some_and(|&at| at > row.written_at_ns) =>
                {
                    report.unchanged += 1;
                }
                Ok(row) => rows.push(row),
                Err(why) => report.refused.push((
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string(),
                    why,
                )),
            }
        }
        let outcome = docstore::upsert(lake, &CACHE_SPEC, &partition, rows, now_ns())?;
        report.added += outcome.added;
        report.replaced += outcome.replaced;
        report.unchanged += outcome.unchanged;
        report.partitions += 1;
    }
    Ok(report)
}

/// Checks every old cache file against the lake: in the lake when its key holds its bytes
/// verbatim (sha256 equal). `refused` lists the files that are not.
pub fn verify(data_root: &Path, lake: &Path) -> Result<ConvertReport> {
    let mut report = ConvertReport::default();
    let folder = data_root.join(crate::filings::LEGACY_CACHE_DIR);
    for (partition, files) in legacy_files(&folder, &mut report)? {
        let (_, stored) = docstore::read::<CacheRow>(lake, &CACHE_SPEC, &partition)?;
        let by_key: HashMap<&str, (&str, i64)> = stored
            .iter()
            .map(|row| {
                (
                    row.cache_key.as_str(),
                    (row.record_sha256.as_str(), row.written_at_ns),
                )
            })
            .collect();
        report.partitions += 1;
        for (key, path) in files {
            let bytes = std::fs::read(&path)?;
            report.files += 1;
            report.bytes += bytes.len() as u64;
            let kind = report.kinds.entry(kind_of(&key)).or_default();
            kind.0 += 1;
            kind.1 += bytes.len() as u64;
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            match by_key.get(key.as_str()) {
                Some((sha, _)) if *sha == sha256_hex(&bytes) => {}
                // The store wrote the key after this file was last written: the file is stale.
                Some((_, at)) if mtime_ns(&path).is_some_and(|m| *at > m) => {}
                Some(_) => report.refused.push((
                    name,
                    "lake 항목과 바이트가 다르고 파일이 더 새로움 — convert 를 다시".into(),
                )),
                None => report.refused.push((name, "lake 에 없음".into())),
            }
        }
    }
    Ok(report)
}
