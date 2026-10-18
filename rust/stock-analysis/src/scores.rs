//! Stored score documents in the analysis lake (`analysis_scores.v1`): the horizon scores,
//! sleeves and metric verdicts the `analysis_scores` producer computes for each stored analysis
//! (`company_analysis_scores.v1`), and the converter from the old per-symbol files
//! (`data/observe/company_analysis_scores/<M>_<S>.json`).
//!
//! One row per instrument (the producer's current document), replaced when written again, in the
//! same symbol buckets as `analysis_deep` ([`crate::deep::bucket_of`]). Before replacement,
//! the old and incoming documents are committed to append-only `analysis_scores_history`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use arrow::array::{Int64Array, RecordBatch, StringArray};
use serde_json::Value;
use stock_lake::analysis_schema::{
    ANALYSIS_SCORES_DATASET, ANALYSIS_SCORES_HISTORY_DATASET, ANALYSIS_SCORES_HISTORY_V1,
    ANALYSIS_SCORES_V1, analysis_scores_schema_v1,
};

use crate::deep::{bucket_of, check_market, deep_partition};
use crate::docstore::{self, AppendOutcome, DocRow, DocSpec, mtime_ns, sha256_hex};
use crate::error::Result;
use crate::table::{Cell, Table, column, opt_str};

/// The dataset as the write path sees it.
pub const SCORES_SPEC: DocSpec = DocSpec {
    dataset: ANALYSIS_SCORES_DATASET,
    version: ANALYSIS_SCORES_V1,
    key_columns: &["instrument_id"],
};

/// Immutable score receipts use the same columns, keyed by instrument and document digest.
pub const SCORE_HISTORY_SPEC: DocSpec = DocSpec {
    dataset: ANALYSIS_SCORES_HISTORY_DATASET,
    version: ANALYSIS_SCORES_HISTORY_V1,
    key_columns: &["instrument_id", "document_sha256"],
};

/// A row of `analysis_scores_history` (crate-visible for the reference repoint of
/// [`crate::news_purge`], which rewrites receipts' analysis pins and nothing else).
#[derive(Clone)]
pub(crate) struct HistoryRow(pub(crate) ScoreRow);

impl DocRow for HistoryRow {
    fn key(&self) -> String {
        format!(
            "{}:{}:{}",
            self.0.instrument_id.len(),
            self.0.instrument_id,
            self.0.document_sha256
        )
    }

    fn order(&self) -> (String, i64) {
        (self.key(), self.0.written_at_ns)
    }

    fn batch(rows: &[Self]) -> Result<RecordBatch> {
        ScoreRow::batch(&rows.iter().map(|row| row.0.clone()).collect::<Vec<_>>())
    }

    fn rows(batch: &RecordBatch) -> Result<Vec<Self>> {
        Ok(ScoreRow::rows(batch)?.into_iter().map(Self).collect())
    }
}

/// The only document schema this dataset holds.
pub const DOCUMENT_SCHEMA: &str = "company_analysis_scores.v1";

/// The old folder, below the data root.
pub const LEGACY_SCORES_DIR: &str = "observe/company_analysis_scores";

/// One stored score document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScoreRow {
    /// Ticker.
    pub instrument_id: String,
    /// Market.
    pub market: String,
    /// The analysis the document rests on.
    pub analysis_id: Option<String>,
    /// The producer's formula revision.
    pub formula_revision: Option<String>,
    /// The document verbatim.
    pub document: String,
    /// sha256 of `document`.
    pub document_sha256: String,
    /// Where the row came from.
    pub source_path: String,
    /// When it was written (the old file's mtime for an import), UTC ns.
    pub written_at_ns: i64,
}

impl DocRow for ScoreRow {
    fn key(&self) -> String {
        self.instrument_id.clone()
    }

    fn digest(&self) -> Option<&str> {
        Some(&self.document_sha256)
    }

    fn order(&self) -> (String, i64) {
        (self.instrument_id.clone(), 0)
    }

    fn batch(rows: &[Self]) -> Result<RecordBatch> {
        let table = Table::new(analysis_scores_schema_v1());
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let mut c = table.row();
            let s = |v: &str| Cell::Str(v.to_string());
            table.set(&mut c, "instrument_id", s(&r.instrument_id))?;
            table.set(&mut c, "market", s(&r.market))?;
            table.set(&mut c, "analysis_id", Cell::opt_str(r.analysis_id.clone()))?;
            table.set(
                &mut c,
                "formula_revision",
                Cell::opt_str(r.formula_revision.clone()),
            )?;
            table.set(&mut c, "document", s(&r.document))?;
            table.set(&mut c, "document_sha256", s(&r.document_sha256))?;
            table.set(&mut c, "source_path", s(&r.source_path))?;
            table.set(&mut c, "written_at_ns", Cell::I64(r.written_at_ns))?;
            out.push(c);
        }
        table.batch(&out)
    }

    fn rows(batch: &RecordBatch) -> Result<Vec<Self>> {
        let s = |name: &str| column::<StringArray>(batch, name);
        let (ids, markets, aids, formulas, docs, shas, paths) = (
            s("instrument_id")?,
            s("market")?,
            s("analysis_id")?,
            s("formula_revision")?,
            s("document")?,
            s("document_sha256")?,
            s("source_path")?,
        );
        let written = column::<Int64Array>(batch, "written_at_ns")?;
        Ok((0..batch.num_rows())
            .map(|i| ScoreRow {
                instrument_id: ids.value(i).to_string(),
                market: markets.value(i).to_string(),
                analysis_id: opt_str(aids, i).map(str::to_string),
                formula_revision: opt_str(formulas, i).map(str::to_string),
                document: docs.value(i).to_string(),
                document_sha256: shas.value(i).to_string(),
                source_path: paths.value(i).to_string(),
                written_at_ns: written.value(i),
            })
            .collect())
    }
}

/// A row for `document` (a `company_analysis_scores.v1` JSON object of `market`), or why not.
pub fn score_row(
    document: String,
    market: &str,
    source_path: String,
    written_at_ns: i64,
) -> std::result::Result<ScoreRow, String> {
    let doc = match serde_json::from_str::<Value>(&document) {
        Ok(Value::Object(doc)) => doc,
        Ok(_) => return Err("최상위가 객체가 아님".into()),
        Err(e) => return Err(format!("JSON 아님 — {e}")),
    };
    let text = |key: &str| doc.get(key).and_then(Value::as_str).map(str::to_string);
    if text("schema").as_deref() != Some(DOCUMENT_SCHEMA) {
        return Err(format!("schema 가 {DOCUMENT_SCHEMA} 가 아님"));
    }
    let (Some(doc_market), Some(symbol)) = (text("market"), text("symbol")) else {
        return Err("market·symbol 없음".into());
    };
    if doc_market != market || symbol.is_empty() {
        return Err(format!("신원 불일치 ({doc_market}:{symbol})"));
    }
    let analysis_id = doc
        .get("analysis")
        .and_then(|a| a.get("analysis_id"))
        .and_then(Value::as_str)
        .map(str::to_string);
    Ok(ScoreRow {
        instrument_id: symbol,
        market: market.to_string(),
        analysis_id,
        formula_revision: text("formula_revision"),
        document_sha256: sha256_hex(document.as_bytes()),
        document,
        source_path,
        written_at_ns,
    })
}

/// Writes score documents (one commit per touched bucket; an instrument written again is
/// replaced).
pub fn put(
    lake: &Path,
    market: &str,
    rows: Vec<ScoreRow>,
    now_ns: i64,
) -> Result<Vec<AppendOutcome>> {
    check_market(market)?;
    let mut grouped: BTreeMap<String, Vec<ScoreRow>> = BTreeMap::new();
    for row in rows {
        grouped
            .entry(deep_partition(market, bucket_of(&row.instrument_id)))
            .or_default()
            .push(row);
    }
    let mut out = Vec::new();
    for (partition, rows) in grouped {
        let (_, current) = docstore::read::<ScoreRow>(lake, &SCORES_SPEC, &partition)?;
        let instruments: std::collections::HashSet<_> =
            rows.iter().map(|row| row.instrument_id.as_str()).collect();
        let archive = current
            .into_iter()
            .filter(|row| instruments.contains(row.instrument_id.as_str()))
            .chain(rows.iter().cloned())
            .map(HistoryRow)
            .collect();
        // Archive first: a failed history commit must leave the current score untouched.
        // Incoming receipts are archived by every writer before publishing; concurrent
        // cache writers cannot lose each other's receipts through a last-writer replacement.
        docstore::append(lake, &SCORE_HISTORY_SPEC, &partition, archive, now_ns)?;
        out.push(docstore::upsert(
            lake,
            &SCORES_SPEC,
            &partition,
            rows,
            now_ns,
        )?);
    }
    Ok(out)
}

/// All immutable score receipts for one instrument, including the initial legacy cache row
/// preserved on its first replacement. Does not manufacture absent historical receipts.
pub fn history(lake: &Path, market: &str, symbol: &str) -> Result<Vec<ScoreRow>> {
    check_market(market)?;
    let partition = deep_partition(market, bucket_of(symbol));
    let (_, rows) = docstore::read::<HistoryRow>(lake, &SCORE_HISTORY_SPEC, &partition)?;
    let mut rows: Vec<_> = rows
        .into_iter()
        .map(|row| row.0)
        .filter(|row| row.instrument_id == symbol)
        .collect();
    rows.sort_by(|a, b| {
        (a.written_at_ns, &a.document_sha256).cmp(&(b.written_at_ns, &b.document_sha256))
    });
    Ok(rows)
}

/// The stored document of `symbol`, or `None`.
pub fn get(lake: &Path, market: &str, symbol: &str) -> Result<Option<ScoreRow>> {
    check_market(market)?;
    let partition = deep_partition(market, bucket_of(symbol));
    let (_, rows) = docstore::read::<ScoreRow>(lake, &SCORES_SPEC, &partition)?;
    Ok(rows
        .into_iter()
        .find(|row| row.instrument_id == symbol || row.instrument_id.eq_ignore_ascii_case(symbol)))
}

/// Every stored document of a market, by instrument.
pub fn all(lake: &Path, market: &str) -> Result<BTreeMap<String, ScoreRow>> {
    check_market(market)?;
    let mut out = BTreeMap::new();
    for bucket in 0..crate::deep::DEEP_BUCKETS {
        out.extend(in_bucket(lake, market, bucket)?);
    }
    Ok(out)
}

/// The stored documents of `symbols` (matched as [`get`] matches one), by instrument — only their
/// buckets are read; a symbol with no document is absent.
pub fn of(lake: &Path, market: &str, symbols: &[String]) -> Result<BTreeMap<String, ScoreRow>> {
    check_market(market)?;
    let buckets: BTreeSet<u32> = symbols.iter().map(|symbol| bucket_of(symbol)).collect();
    let mut out = BTreeMap::new();
    for bucket in buckets {
        out.extend(
            in_bucket(lake, market, bucket)?
                .into_iter()
                .filter(|(id, _)| {
                    symbols
                        .iter()
                        .any(|symbol| id == symbol || id.eq_ignore_ascii_case(symbol))
                }),
        );
    }
    Ok(out)
}

/// The stored documents of one bucket (`0..DEEP_BUCKETS` — the instrument's `analysis_deep`
/// bucket), by instrument: [`all`] one bucket at a time.
pub fn in_bucket(lake: &Path, market: &str, bucket: u32) -> Result<BTreeMap<String, ScoreRow>> {
    check_market(market)?;
    crate::deep::check_bucket(bucket)?;
    let (_, rows) =
        docstore::read::<ScoreRow>(lake, &SCORES_SPEC, &deep_partition(market, bucket))?;
    Ok(rows
        .into_iter()
        .map(|row| (row.instrument_id.clone(), row))
        .collect())
}

// ── converting the old files ────────────────────────────────────────────────

/// What one conversion (or verification) found.
#[derive(Clone, Debug, Default)]
pub struct ConvertReport {
    /// Files examined.
    pub files: usize,
    /// Their bytes.
    pub bytes: u64,
    /// Documents added.
    pub added: usize,
    /// Documents replaced.
    pub replaced: usize,
    /// Documents already stored.
    pub unchanged: usize,
    /// Files refused (or, when verifying, not in the lake), with why.
    pub refused: Vec<(String, String)>,
}

fn legacy_files(data_root: &Path, market: &str) -> Result<Vec<PathBuf>> {
    let folder = data_root.join(LEGACY_SCORES_DIR);
    let mut paths: Vec<PathBuf> = match std::fs::read_dir(&folder) {
        Ok(entries) => entries
            .filter_map(std::result::Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(&format!("{market}_")) && n.ends_with(".json"))
            })
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error.into()),
    };
    paths.sort();
    Ok(paths)
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string()
}

/// Imports the old files of `market`. An instrument the new store wrote after the old file was
/// written keeps the new document.
pub fn convert(data_root: &Path, lake: &Path, market: &str, now_ns: i64) -> Result<ConvertReport> {
    let mut report = ConvertReport::default();
    let stored: HashMap<String, i64> = all(lake, market)?
        .into_iter()
        .map(|(id, row)| (id, row.written_at_ns))
        .collect();
    let mut rows = Vec::new();
    for path in legacy_files(data_root, market)? {
        let bytes = std::fs::read(&path)?;
        report.files += 1;
        report.bytes += bytes.len() as u64;
        let name = name_of(&path);
        let Ok(text) = String::from_utf8(bytes) else {
            report.refused.push((name, "UTF-8 아님".into()));
            continue;
        };
        let written = mtime_ns(&path).unwrap_or(0);
        match score_row(
            text,
            market,
            format!("data/{LEGACY_SCORES_DIR}/{name}"),
            written,
        ) {
            Ok(row) if name != format!("{market}_{}.json", row.instrument_id) => {
                report.refused.push((
                    name,
                    format!("파일 이름과 종목 {} 가 다름", row.instrument_id),
                ))
            }
            Ok(row)
                if stored
                    .get(&row.instrument_id)
                    .is_some_and(|&at| at > written) =>
            {
                report.unchanged += 1;
            }
            Ok(row) => rows.push(row),
            Err(why) => report.refused.push((name, why)),
        }
    }
    for outcome in put(lake, market, rows, now_ns)? {
        report.added += outcome.added;
        report.replaced += outcome.replaced;
        report.unchanged += outcome.unchanged;
    }
    Ok(report)
}

/// Checks every old file of `market` against the lake: in the lake when its instrument holds its
/// bytes verbatim, or a document the new store wrote after the file.
pub fn verify(data_root: &Path, lake: &Path, market: &str) -> Result<ConvertReport> {
    let mut report = ConvertReport::default();
    let stored = all(lake, market)?;
    for path in legacy_files(data_root, market)? {
        let bytes = std::fs::read(&path)?;
        report.files += 1;
        report.bytes += bytes.len() as u64;
        let name = name_of(&path);
        let symbol = name
            .trim_end_matches(".json")
            .split_once('_')
            .map(|(_, s)| s.to_string())
            .unwrap_or_default();
        match stored.get(&symbol) {
            Some(row) if row.document.as_bytes() == bytes.as_slice() => {}
            Some(row) if mtime_ns(&path).is_some_and(|m| row.written_at_ns > m) => {}
            Some(_) => report
                .refused
                .push((name, "lake 문서와 바이트가 다르고 파일이 더 새로움".into())),
            None => report.refused.push((name, "lake 에 없음".into())),
        }
    }
    Ok(report)
}
