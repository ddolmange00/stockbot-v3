//! Disclosure originals and their local-LLM digests in the analysis lake
//! (`filing_documents.v1`, `filing_digests.v1`), and the converter from the old per-receipt JSON
//! cache files (`data/observe/dart_analysis_cache/doc_html_<receipt>.json`,
//! `llm_digest_<receipt>.json`).
//!
//! Documents are partitioned by a receipt-number hash into [`DOC_BUCKETS`] buckets — not by date:
//! filing days are skewed (2026-08-14, the half-year report deadline, alone is 662 documents and
//! 1.7 GB of the 2.9 GB cache), so a date partition would make one write rewrite a gigabyte. With
//! 1,024 buckets a partition holds a few documents (≈3 MB of text today), one write rewrites that
//! and a reader of one receipt decodes only that. Digests are small (≈1 KB) and go by receipt
//! month (`YYYYMMDDnnnnnn` carries the filing date). Rows are appended — a document extracted by a new parser revision, or a digest
//! produced again under another model or prompt, is another row; the reader takes the newest
//! write that matches what it asks for.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use arrow::array::{Date32Array, Int64Array, RecordBatch, StringArray};
use serde_json::{Map, Value};
use stock_lake::analysis_schema::{
    FILING_DIGESTS_DATASET, FILING_DIGESTS_V1, FILING_DOCUMENTS_DATASET, FILING_DOCUMENTS_V1,
    filing_digests_schema_v1, filing_documents_schema_v1,
};

use crate::docstore::{self, AppendOutcome, DocRow, DocSpec, fnv1a32, mtime_ns, sha256_hex};
use crate::error::{Result, invalid};
use crate::table::{Cell, Table, column, opt_i64, opt_str};
use crate::time::date32;

/// Receipt buckets of `filing_documents` (per market). Fixed: changing it moves every row.
pub const DOC_BUCKETS: u32 = 1024;

/// `filing_documents` as the append path sees it.
pub const DOCUMENT_SPEC: DocSpec = DocSpec {
    dataset: FILING_DOCUMENTS_DATASET,
    version: FILING_DOCUMENTS_V1,
    key_columns: &["receipt_no", "parser_revision"],
};

/// `filing_digests` as the append path sees it.
pub const DIGEST_SPEC: DocSpec = DocSpec {
    dataset: FILING_DIGESTS_DATASET,
    version: FILING_DIGESTS_V1,
    key_columns: &["receipt_no", "record_sha256"],
};

/// The old cache folder, below the data root.
pub const LEGACY_CACHE_DIR: &str = "observe/dart_analysis_cache";

fn check_market(market: &str) -> Result<()> {
    if matches!(market, "KR" | "US") {
        Ok(())
    } else {
        Err(invalid(format!("unsupported market {market:?}")))
    }
}

/// `(YYYY-MM, Date32)` of a receipt number, or why it is not one.
pub fn receipt_date(receipt_no: &str) -> Result<(String, i32)> {
    let digits = receipt_no.len() == 14 && receipt_no.bytes().all(|b| b.is_ascii_digit());
    let date = digits
        .then(|| chrono::NaiveDate::parse_from_str(&receipt_no[..8], "%Y%m%d").ok())
        .flatten();
    match date {
        Some(date) => Ok((date.format("%Y-%m").to_string(), date32(date))),
        None => Err(invalid(format!(
            "receipt_no {receipt_no:?} is not YYYYMMDD + 6 digits"
        ))),
    }
}

/// Partition of a receipt's documents: `market=<M>/bucket=<NNNN>`.
pub fn document_partition(market: &str, receipt_no: &str) -> Result<String> {
    check_market(market)?;
    receipt_date(receipt_no)?;
    let bucket = fnv1a32(receipt_no.bytes()) % DOC_BUCKETS;
    Ok(format!("market={market}/bucket={bucket:04}"))
}

/// Partition of a receipt's digests: `market=<M>/month=<YYYY-MM>`.
pub fn digest_partition(market: &str, receipt_no: &str) -> Result<String> {
    check_market(market)?;
    let (month, _) = receipt_date(receipt_no)?;
    Ok(format!("market={market}/month={month}"))
}

// ── rows ────────────────────────────────────────────────────────────────────

/// One original document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilingDocument {
    /// Receipt number.
    pub receipt_no: String,
    /// `KR` | `US`.
    pub market: String,
    /// Filing date (from the receipt), `Date32`.
    pub receipt_date: i32,
    /// Extractor revision that produced `document`.
    pub parser_revision: String,
    /// sha256 of the provider bytes `document` was extracted from.
    pub source_sha256: Option<String>,
    /// The extracted document.
    pub document: String,
    /// Other fields of the old cache record (a JSON object), if any.
    pub extra: Option<String>,
    /// Where the row came from: an imported file's repository path, or `producer:<writer>`.
    pub source_path: String,
    /// sha256 of the imported file's bytes.
    pub source_file_sha256: Option<String>,
    /// mtime of the imported file, UTC ns.
    pub source_mtime_ns: Option<i64>,
    /// When the row was written (the file's mtime for an import), UTC ns.
    pub written_at_ns: i64,
}

impl DocRow for FilingDocument {
    fn key(&self) -> String {
        format!("{}\u{1f}{}", self.receipt_no, self.parser_revision)
    }

    fn order(&self) -> (String, i64) {
        (self.receipt_no.clone(), self.written_at_ns)
    }

    fn batch(rows: &[Self]) -> Result<RecordBatch> {
        let table = Table::new(filing_documents_schema_v1());
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let mut c = table.row();
            let s = |v: &str| Cell::Str(v.to_string());
            table.set(&mut c, "receipt_no", s(&r.receipt_no))?;
            table.set(&mut c, "market", s(&r.market))?;
            table.set(&mut c, "receipt_date", Cell::Date(r.receipt_date))?;
            table.set(&mut c, "parser_revision", s(&r.parser_revision))?;
            table.set(
                &mut c,
                "source_sha256",
                Cell::opt_str(r.source_sha256.clone()),
            )?;
            table.set(&mut c, "document", s(&r.document))?;
            table.set(&mut c, "extra", Cell::opt_str(r.extra.clone()))?;
            table.set(&mut c, "source_path", s(&r.source_path))?;
            table.set(
                &mut c,
                "source_file_sha256",
                Cell::opt_str(r.source_file_sha256.clone()),
            )?;
            table.set(&mut c, "source_mtime_ns", Cell::opt_i64(r.source_mtime_ns))?;
            table.set(&mut c, "written_at_ns", Cell::I64(r.written_at_ns))?;
            out.push(c);
        }
        table.batch(&out)
    }

    fn rows(batch: &RecordBatch) -> Result<Vec<Self>> {
        let s = |name: &str| column::<StringArray>(batch, name);
        let (receipts, markets, parsers, shas) = (
            s("receipt_no")?,
            s("market")?,
            s("parser_revision")?,
            s("source_sha256")?,
        );
        let (docs, extras, paths, file_shas) = (
            s("document")?,
            s("extra")?,
            s("source_path")?,
            s("source_file_sha256")?,
        );
        let dates = column::<Date32Array>(batch, "receipt_date")?;
        let mtimes = column::<Int64Array>(batch, "source_mtime_ns")?;
        let written = column::<Int64Array>(batch, "written_at_ns")?;
        Ok((0..batch.num_rows())
            .map(|i| FilingDocument {
                receipt_no: receipts.value(i).to_string(),
                market: markets.value(i).to_string(),
                receipt_date: dates.value(i),
                parser_revision: parsers.value(i).to_string(),
                source_sha256: opt_str(shas, i).map(str::to_string),
                document: docs.value(i).to_string(),
                extra: opt_str(extras, i).map(str::to_string),
                source_path: paths.value(i).to_string(),
                source_file_sha256: opt_str(file_shas, i).map(str::to_string),
                source_mtime_ns: opt_i64(mtimes, i),
                written_at_ns: written.value(i),
            })
            .collect())
    }
}

/// One digest record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilingDigest {
    /// Receipt number.
    pub receipt_no: String,
    /// `KR` | `US`.
    pub market: String,
    /// Filing date (from the receipt), `Date32`.
    pub receipt_date: i32,
    /// The record's `schema_version`.
    pub schema_version: Option<String>,
    /// Identity of the document the digest read.
    pub source_doc_fingerprint: Option<String>,
    /// Model that produced it.
    pub model: Option<String>,
    /// Prompt revision.
    pub prompt_revision: Option<String>,
    /// When it was produced (the record's `created_at_utc`).
    pub created_at: Option<String>,
    /// `PRODUCED` | `REJECTED` | …
    pub status: Option<String>,
    /// The digest object (JSON), when produced.
    pub digest: Option<String>,
    /// The record verbatim.
    pub record: String,
    /// sha256 of `record`.
    pub record_sha256: String,
    /// Where the row came from.
    pub source_path: String,
    /// mtime of the imported file, UTC ns.
    pub source_mtime_ns: Option<i64>,
    /// When the row was written (the file's mtime for an import), UTC ns.
    pub written_at_ns: i64,
}

impl DocRow for FilingDigest {
    fn key(&self) -> String {
        format!("{}\u{1f}{}", self.receipt_no, self.record_sha256)
    }

    fn order(&self) -> (String, i64) {
        (self.receipt_no.clone(), self.written_at_ns)
    }

    fn batch(rows: &[Self]) -> Result<RecordBatch> {
        let table = Table::new(filing_digests_schema_v1());
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let mut c = table.row();
            let s = |v: &str| Cell::Str(v.to_string());
            let o = |v: &Option<String>| Cell::opt_str(v.clone());
            table.set(&mut c, "receipt_no", s(&r.receipt_no))?;
            table.set(&mut c, "market", s(&r.market))?;
            table.set(&mut c, "receipt_date", Cell::Date(r.receipt_date))?;
            table.set(&mut c, "schema_version", o(&r.schema_version))?;
            table.set(
                &mut c,
                "source_doc_fingerprint",
                o(&r.source_doc_fingerprint),
            )?;
            table.set(&mut c, "model", o(&r.model))?;
            table.set(&mut c, "prompt_revision", o(&r.prompt_revision))?;
            table.set(&mut c, "created_at", o(&r.created_at))?;
            table.set(&mut c, "status", o(&r.status))?;
            table.set(&mut c, "digest", o(&r.digest))?;
            table.set(&mut c, "record", s(&r.record))?;
            table.set(&mut c, "record_sha256", s(&r.record_sha256))?;
            table.set(&mut c, "source_path", s(&r.source_path))?;
            table.set(&mut c, "source_mtime_ns", Cell::opt_i64(r.source_mtime_ns))?;
            table.set(&mut c, "written_at_ns", Cell::I64(r.written_at_ns))?;
            out.push(c);
        }
        table.batch(&out)
    }

    fn rows(batch: &RecordBatch) -> Result<Vec<Self>> {
        let s = |name: &str| column::<StringArray>(batch, name);
        let o = |array: &StringArray, i: usize| opt_str(array, i).map(str::to_string);
        let (receipts, markets, schemas, fingerprints, models) = (
            s("receipt_no")?,
            s("market")?,
            s("schema_version")?,
            s("source_doc_fingerprint")?,
            s("model")?,
        );
        let (prompts, created, statuses, digests, records) = (
            s("prompt_revision")?,
            s("created_at")?,
            s("status")?,
            s("digest")?,
            s("record")?,
        );
        let (shas, paths) = (s("record_sha256")?, s("source_path")?);
        let dates = column::<Date32Array>(batch, "receipt_date")?;
        let mtimes = column::<Int64Array>(batch, "source_mtime_ns")?;
        let written = column::<Int64Array>(batch, "written_at_ns")?;
        Ok((0..batch.num_rows())
            .map(|i| FilingDigest {
                receipt_no: receipts.value(i).to_string(),
                market: markets.value(i).to_string(),
                receipt_date: dates.value(i),
                schema_version: o(schemas, i),
                source_doc_fingerprint: o(fingerprints, i),
                model: o(models, i),
                prompt_revision: o(prompts, i),
                created_at: o(created, i),
                status: o(statuses, i),
                digest: o(digests, i),
                record: records.value(i).to_string(),
                record_sha256: shas.value(i).to_string(),
                source_path: paths.value(i).to_string(),
                source_mtime_ns: opt_i64(mtimes, i),
                written_at_ns: written.value(i),
            })
            .collect())
    }
}

/// A document row for the producer's fields (`source_path` = `producer:<writer>`).
pub fn document_row(
    market: &str,
    receipt_no: &str,
    parser_revision: &str,
    source_sha256: Option<String>,
    document: String,
    writer: &str,
    now_ns: i64,
) -> Result<FilingDocument> {
    check_market(market)?;
    let (_, day) = receipt_date(receipt_no)?;
    if parser_revision.is_empty() {
        return Err(invalid("parser_revision is empty"));
    }
    Ok(FilingDocument {
        receipt_no: receipt_no.to_string(),
        market: market.to_string(),
        receipt_date: day,
        parser_revision: parser_revision.to_string(),
        source_sha256,
        document,
        extra: None,
        source_path: format!("producer:{writer}"),
        source_file_sha256: None,
        source_mtime_ns: None,
        written_at_ns: now_ns,
    })
}

fn text_field(doc: &Map<String, Value>, key: &str) -> Option<String> {
    doc.get(key).and_then(Value::as_str).map(str::to_string)
}

/// A digest row for `record` (a `filing_llm_digest.v1` JSON object), or why it is refused.
pub fn digest_row(
    market: &str,
    record: String,
    source_path: String,
    source_mtime_ns: Option<i64>,
    written_at_ns: i64,
) -> std::result::Result<FilingDigest, String> {
    let doc = match serde_json::from_str::<Value>(&record) {
        Ok(Value::Object(doc)) => doc,
        Ok(_) => return Err("최상위가 객체가 아님".into()),
        Err(e) => return Err(format!("JSON 아님 — {e}")),
    };
    let Some(receipt_no) = text_field(&doc, "receipt_no") else {
        return Err("receipt_no 없음".into());
    };
    let (_, day) = receipt_date(&receipt_no).map_err(|e| e.to_string())?;
    let digest = match doc.get("digest") {
        None | Some(Value::Null) => None,
        Some(value) => Some(value.to_string()),
    };
    Ok(FilingDigest {
        market: market.to_string(),
        receipt_date: day,
        schema_version: text_field(&doc, "schema_version"),
        source_doc_fingerprint: text_field(&doc, "source_doc_fingerprint"),
        model: text_field(&doc, "model"),
        prompt_revision: text_field(&doc, "prompt_revision"),
        created_at: text_field(&doc, "created_at_utc"),
        status: text_field(&doc, "status"),
        digest,
        record_sha256: sha256_hex(record.as_bytes()),
        record,
        receipt_no,
        source_path,
        source_mtime_ns,
        written_at_ns,
    })
}

// ── writing ─────────────────────────────────────────────────────────────────

/// What one put did.
#[derive(Clone, Debug, Default)]
pub struct PutReport {
    /// Rows added.
    pub added: usize,
    /// Rows already stored (same key).
    pub unchanged: usize,
    /// Each touched partition.
    pub partitions: Vec<AppendOutcome>,
}

fn put_grouped<R: DocRow>(
    lake: &Path,
    spec: &DocSpec,
    grouped: BTreeMap<String, Vec<R>>,
    now_ns: i64,
) -> Result<PutReport> {
    let mut report = PutReport::default();
    for (partition, rows) in grouped {
        let outcome = docstore::append(lake, spec, &partition, rows, now_ns)?;
        report.added += outcome.added;
        report.unchanged += outcome.unchanged;
        report.partitions.push(outcome);
    }
    Ok(report)
}

/// Appends documents (one commit per touched partition).
pub fn put_documents(lake: &Path, rows: Vec<FilingDocument>, now_ns: i64) -> Result<PutReport> {
    let mut grouped: BTreeMap<String, Vec<FilingDocument>> = BTreeMap::new();
    for row in rows {
        grouped
            .entry(document_partition(&row.market, &row.receipt_no)?)
            .or_default()
            .push(row);
    }
    put_grouped(lake, &DOCUMENT_SPEC, grouped, now_ns)
}

/// Appends digest records (one commit per touched partition).
pub fn put_digests(lake: &Path, rows: Vec<FilingDigest>, now_ns: i64) -> Result<PutReport> {
    let mut grouped: BTreeMap<String, Vec<FilingDigest>> = BTreeMap::new();
    for row in rows {
        grouped
            .entry(digest_partition(&row.market, &row.receipt_no)?)
            .or_default()
            .push(row);
    }
    put_grouped(lake, &DIGEST_SPEC, grouped, now_ns)
}

// ── reading ─────────────────────────────────────────────────────────────────

/// The newest document of each asked receipt (of `parser_revision` when given), by receipt;
/// each partition is read once.
pub fn get_documents(
    lake: &Path,
    market: &str,
    receipts: &[String],
    parser_revision: Option<&str>,
) -> Result<HashMap<String, FilingDocument>> {
    let mut by_partition: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for receipt in receipts {
        by_partition
            .entry(document_partition(market, receipt)?)
            .or_default()
            .push(receipt);
    }
    let mut out: HashMap<String, FilingDocument> = HashMap::new();
    for (partition, wanted) in by_partition {
        let (_, rows) = docstore::read::<FilingDocument>(lake, &DOCUMENT_SPEC, &partition)?;
        for row in rows {
            if !wanted.contains(&row.receipt_no.as_str())
                || parser_revision.is_some_and(|p| p != row.parser_revision)
            {
                continue;
            }
            match out.get(&row.receipt_no) {
                Some(held) if held.written_at_ns >= row.written_at_ns => {}
                _ => {
                    out.insert(row.receipt_no.clone(), row);
                }
            }
        }
    }
    Ok(out)
}

/// The newest digest record of each asked receipt, by receipt; each partition is read once.
pub fn get_digests(
    lake: &Path,
    market: &str,
    receipts: &[String],
) -> Result<HashMap<String, FilingDigest>> {
    let mut by_partition: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for receipt in receipts {
        by_partition
            .entry(digest_partition(market, receipt)?)
            .or_default()
            .push(receipt);
    }
    let mut out: HashMap<String, FilingDigest> = HashMap::new();
    for (partition, wanted) in by_partition {
        let (_, rows) = docstore::read::<FilingDigest>(lake, &DIGEST_SPEC, &partition)?;
        for row in rows {
            if !wanted.contains(&row.receipt_no.as_str()) {
                continue;
            }
            match out.get(&row.receipt_no) {
                Some(held) if held.written_at_ns >= row.written_at_ns => {}
                _ => {
                    out.insert(row.receipt_no.clone(), row);
                }
            }
        }
    }
    Ok(out)
}

// ── converting the old cache ────────────────────────────────────────────────

/// What one conversion (or verification) found.
#[derive(Clone, Debug, Default)]
pub struct ConvertReport {
    /// `doc_html_*.json` files examined.
    pub document_files: usize,
    /// Their bytes.
    pub document_bytes: u64,
    /// `llm_digest_*.json` files examined.
    pub digest_files: usize,
    /// Their bytes.
    pub digest_bytes: u64,
    /// Rows added.
    pub added: usize,
    /// Rows already stored.
    pub unchanged: usize,
    /// Files refused (or, when verifying, not in the lake), with why.
    pub refused: Vec<(String, String)>,
    /// Partitions touched (or read).
    pub partitions: usize,
}

/// Old cache files of one kind (`doc_html` | `llm_digest`) by partition, as
/// `(partition, [(receipt, path)])`.
fn legacy_files(
    data_root: &Path,
    market: &str,
    prefix: &str,
    partition_of: fn(&str, &str) -> Result<String>,
    report: &mut ConvertReport,
) -> Result<BTreeMap<String, Vec<(String, PathBuf)>>> {
    let folder = data_root.join(LEGACY_CACHE_DIR);
    let mut grouped: BTreeMap<String, Vec<(String, PathBuf)>> = BTreeMap::new();
    let entries = match std::fs::read_dir(&folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(grouped),
        Err(error) => return Err(error.into()),
    };
    let head = format!("{prefix}_");
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(receipt) = name
            .strip_prefix(&head)
            .and_then(|rest| rest.strip_suffix(".json"))
        else {
            continue;
        };
        match partition_of(market, receipt) {
            Ok(partition) => grouped
                .entry(partition)
                .or_default()
                .push((receipt.to_string(), entry.path())),
            Err(error) => report.refused.push((name, error.to_string())),
        }
    }
    for files in grouped.values_mut() {
        files.sort();
    }
    Ok(grouped)
}

fn repo_path(name: &str) -> String {
    format!("data/{LEGACY_CACHE_DIR}/{name}")
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string()
}

/// A document row for one old `doc_html_<receipt>.json` file, or why it is refused.
fn legacy_document(
    market: &str,
    receipt: &str,
    path: &Path,
    bytes: &[u8],
) -> std::result::Result<FilingDocument, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "UTF-8 아님".to_string())?;
    let mut doc = match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(doc)) => doc,
        Ok(_) => return Err("최상위가 객체가 아님".into()),
        Err(e) => return Err(format!("JSON 아님 — {e}")),
    };
    let (Some(Value::String(html)), Some(Value::String(parser)), Some(Value::String(inner))) = (
        doc.remove("html"),
        doc.remove("parser_revision"),
        doc.remove("receipt_no"),
    ) else {
        return Err("html·parser_revision·receipt_no 가 문자열이 아님".into());
    };
    if inner != receipt {
        return Err(format!("파일 이름 {receipt} 과 receipt_no {inner} 가 다름"));
    }
    let source_sha256 = match doc.remove("source_sha256") {
        None | Some(Value::Null) => None,
        Some(Value::String(sha)) => Some(sha),
        Some(other) => {
            doc.insert("source_sha256".into(), other);
            None
        }
    };
    let (_, day) = receipt_date(receipt).map_err(|e| e.to_string())?;
    let mtime = mtime_ns(path);
    Ok(FilingDocument {
        receipt_no: inner,
        market: market.to_string(),
        receipt_date: day,
        parser_revision: parser,
        source_sha256,
        document: html,
        extra: (!doc.is_empty()).then(|| Value::Object(doc).to_string()),
        source_path: repo_path(&file_name(path)),
        source_file_sha256: Some(sha256_hex(bytes)),
        source_mtime_ns: mtime,
        written_at_ns: mtime.unwrap_or(0),
    })
}

/// Imports every old `doc_html_*.json` and `llm_digest_*.json` of `data_root` into `lake`,
/// one partition at a time (memory = one partition's files). Already stored rows add nothing, so
/// it can run again (and pick up files the old writers added meanwhile).
pub fn convert(data_root: &Path, lake: &Path, market: &str) -> Result<ConvertReport> {
    check_market(market)?;
    let mut report = ConvertReport::default();
    let documents = legacy_files(
        data_root,
        market,
        "doc_html",
        document_partition,
        &mut report,
    )?;
    for (partition, files) in documents {
        let mut rows = Vec::with_capacity(files.len());
        for (receipt, path) in files {
            let bytes = std::fs::read(&path)?;
            report.document_files += 1;
            report.document_bytes += bytes.len() as u64;
            match legacy_document(market, &receipt, &path, &bytes) {
                Ok(row) => rows.push(row),
                Err(why) => report.refused.push((file_name(&path), why)),
            }
        }
        let outcome = docstore::append(lake, &DOCUMENT_SPEC, &partition, rows, now_ns())?;
        report.added += outcome.added;
        report.unchanged += outcome.unchanged;
        report.partitions += 1;
    }
    let digests = legacy_files(
        data_root,
        market,
        "llm_digest",
        digest_partition,
        &mut report,
    )?;
    for (partition, files) in digests {
        let mut rows = Vec::with_capacity(files.len());
        for (receipt, path) in files {
            let bytes = std::fs::read(&path)?;
            report.digest_files += 1;
            report.digest_bytes += bytes.len() as u64;
            let Ok(text) = String::from_utf8(bytes) else {
                report.refused.push((file_name(&path), "UTF-8 아님".into()));
                continue;
            };
            let mtime = mtime_ns(&path);
            match digest_row(
                market,
                text,
                repo_path(&file_name(&path)),
                mtime,
                mtime.unwrap_or(0),
            ) {
                Ok(row) if row.receipt_no == receipt => rows.push(row),
                Ok(row) => report.refused.push((
                    file_name(&path),
                    format!(
                        "파일 이름 {receipt} 과 receipt_no {} 가 다름",
                        row.receipt_no
                    ),
                )),
                Err(why) => report.refused.push((file_name(&path), why)),
            }
        }
        let outcome = docstore::append(lake, &DIGEST_SPEC, &partition, rows, now_ns())?;
        report.added += outcome.added;
        report.unchanged += outcome.unchanged;
        report.partitions += 1;
    }
    Ok(report)
}

/// The clock of the gc a conversion triggers (the conversion itself stamps rows with the old
/// files' mtimes, not with now).
fn now_ns() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_nanos()).ok())
        .unwrap_or(0)
}

/// Checks every old file against the lake: a document file is in the lake when a row of its
/// receipt and parser revision holds the same document, source sha256 and other fields and
/// records the file's sha256; a digest file when a row holds its bytes verbatim. `refused` lists
/// the files that are not.
pub fn verify(data_root: &Path, lake: &Path, market: &str) -> Result<ConvertReport> {
    check_market(market)?;
    let mut report = ConvertReport::default();
    let documents = legacy_files(
        data_root,
        market,
        "doc_html",
        document_partition,
        &mut report,
    )?;
    for (partition, files) in documents {
        let (_, rows) = docstore::read::<FilingDocument>(lake, &DOCUMENT_SPEC, &partition)?;
        let stored: HashMap<String, &FilingDocument> =
            rows.iter().map(|row| (row.key(), row)).collect();
        report.partitions += 1;
        for (receipt, path) in files {
            let bytes = std::fs::read(&path)?;
            report.document_files += 1;
            report.document_bytes += bytes.len() as u64;
            let verdict = legacy_document(market, &receipt, &path, &bytes).and_then(|file| {
                match stored.get(&file.key()) {
                    Some(row)
                        if row.document == file.document
                            && row.source_sha256 == file.source_sha256
                            && row.extra == file.extra
                            && row.source_file_sha256 == file.source_file_sha256 =>
                    {
                        Ok(())
                    }
                    Some(_) => {
                        Err("lake 행과 내용이 다름(파일이 바뀌었으면 convert 를 다시)".into())
                    }
                    None => Err("lake 에 없음".into()),
                }
            });
            if let Err(why) = verdict {
                report.refused.push((file_name(&path), why));
            }
        }
    }
    let digests = legacy_files(
        data_root,
        market,
        "llm_digest",
        digest_partition,
        &mut report,
    )?;
    for (partition, files) in digests {
        let (_, rows) = docstore::read::<FilingDigest>(lake, &DIGEST_SPEC, &partition)?;
        let stored: std::collections::HashSet<&str> =
            rows.iter().map(|row| row.record_sha256.as_str()).collect();
        report.partitions += 1;
        for (_receipt, path) in files {
            let bytes = std::fs::read(&path)?;
            report.digest_files += 1;
            report.digest_bytes += bytes.len() as u64;
            if !stored.contains(sha256_hex(&bytes).as_str()) {
                report
                    .refused
                    .push((file_name(&path), "lake 에 바이트 그대로 없음".into()));
            }
        }
    }
    Ok(report)
}
