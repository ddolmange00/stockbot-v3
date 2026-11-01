//! Deep analyses in the lake (`analysis_deep.v1`): the store the producers write
//! (`stockbot/analysis/company_analysis_store.py` through `stockcore.analysis_deep_*`), the reader
//! `stock-surface` uses, and the converter from the old per-symbol JSON files
//! (`data/observe/company_analysis/<M>_<S>.json`) and from the first, per-market layout.
//!
//! A row holds one `company_analysis.v1` document's text verbatim (identity, cutoff, sha256 and
//! size as columns), so every document's own `analysis_id` still verifies. A market is split
//! into [`DEEP_BUCKETS`] partitions by symbol (`market=<M>/bucket=<NN>`, [`bucket_of`]): saving one
//! analysis rewrites the few dozen documents of its bucket, not the market, and reading one
//! instrument decodes only its bucket. Rows are appended, never replaced — a re-analysis adds a
//! row and the earlier revision stays (a past evaluation that pinned its `analysis_id` still finds
//! it, [`get`] with an id). The current analysis of an instrument is its row with the latest
//! `pit_cutoff`, ties to the later write.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use arrow::array::{Int64Array, RecordBatch, StringArray};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use stock_lake::analysis_schema::{
    ANALYSIS_DEEP_DATASET, ANALYSIS_DEEP_V1, analysis_deep_schema_v1,
};
use stock_lake::layout;

use crate::docstore::{self, AppendOutcome, DocRow, DocSpec};
use crate::error::{Result, invalid};
use crate::table::{Cell, Table, column, opt_i64};

/// Symbol buckets per market. Fixed: changing it moves every row to another partition.
pub const DEEP_BUCKETS: u32 = 32;

/// The dataset as the append path sees it.
pub const DEEP_SPEC: DocSpec = DocSpec {
    dataset: ANALYSIS_DEEP_DATASET,
    version: ANALYSIS_DEEP_V1,
    key_columns: &["instrument_id", "analysis_id"],
};

/// The only document schema this dataset holds.
pub const DOCUMENT_SCHEMA: &str = "company_analysis.v1";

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
    /// Where the row came from: the repository-relative path of an imported file, or
    /// `producer:<writer>` for a document the producer wrote here directly.
    pub source_path: String,
    /// sha256 of the document bytes.
    pub source_sha256: String,
    /// Size of the document bytes.
    pub source_bytes: i64,
    /// mtime of the imported file, UTC ns (`None` for a direct write).
    pub source_mtime_ns: Option<i64>,
    /// When the row was written.
    pub imported_at_ns: i64,
    /// The document text.
    pub document: String,
}

impl DeepRow {
    /// Newer than `other` as the current analysis of the same instrument.
    fn newer_than(&self, other: &DeepRow) -> bool {
        (self.pit_cutoff_ns, self.imported_at_ns) > (other.pit_cutoff_ns, other.imported_at_ns)
    }

    /// When the document was written: its old file's mtime for an imported file (the moment
    /// the producer wrote it), else the moment the row was written.
    pub fn written_at_ns(&self) -> i64 {
        self.source_mtime_ns.unwrap_or(self.imported_at_ns)
    }
}

impl DocRow for DeepRow {
    fn key(&self) -> String {
        format!("{}\u{1f}{}", self.instrument_id, self.analysis_id)
    }

    fn digest(&self) -> Option<&str> {
        Some(&self.source_sha256)
    }

    fn order(&self) -> (String, i64) {
        (self.instrument_id.clone(), self.pit_cutoff_ns)
    }

    fn batch(rows: &[Self]) -> Result<RecordBatch> {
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

    fn rows(batch: &RecordBatch) -> Result<Vec<Self>> {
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
}

/// Refuses an unknown market before any path is built from it.
pub fn check_market(market: &str) -> Result<()> {
    if matches!(market, "KR" | "US") {
        Ok(())
    } else {
        Err(invalid(format!("unsupported market {market:?}")))
    }
}

/// Bucket of a symbol: FNV-1a (32 bit) of its upper-case bytes, modulo [`DEEP_BUCKETS`].
pub fn bucket_of(symbol: &str) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in symbol.bytes() {
        hash ^= u32::from(byte.to_ascii_uppercase());
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash % DEEP_BUCKETS
}

/// Partition of one bucket of a market: `market=<M>/bucket=<NN>`.
pub fn deep_partition(market: &str, bucket: u32) -> String {
    format!("market={market}/bucket={bucket:02}")
}

/// The first layout (one partition per market, `market=<M>`) — read only, by [`convert`].
pub fn legacy_partition(market: &str) -> String {
    format!("market={market}")
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn pit_ns(text: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(&text.replace(' ', "T"))
        .ok()
        .and_then(|t| t.timestamp_nanos_opt())
}

/// A row for `text` — a `company_analysis.v1` document of `market` — or why it is refused.
/// `expected_symbol` (a file name's symbol) must match the document's identity when given.
pub fn document_row(
    text: String,
    market: &str,
    expected_symbol: Option<&str>,
    source_path: String,
    source_mtime_ns: Option<i64>,
    imported_at_ns: i64,
) -> std::result::Result<DeepRow, String> {
    let doc: Value = serde_json::from_str(&text).map_err(|e| format!("JSON 아님 — {e}"))?;
    let field = |key: &str| doc.get(key).and_then(Value::as_str).map(str::to_string);
    let identity = doc.get("identity");
    let symbol = identity
        .and_then(|i| i.get("symbol"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let doc_market = identity
        .and_then(|i| i.get("market"))
        .and_then(Value::as_str);
    let (Some(schema), Some(analysis_id), Some(revision), Some(pit), Some(symbol)) = (
        field("schema_version"),
        field("analysis_id"),
        field("revision"),
        field("pit_cutoff"),
        symbol,
    ) else {
        return Err(format!("{DOCUMENT_SCHEMA} 필수 필드 없음"));
    };
    if schema != DOCUMENT_SCHEMA
        || doc_market != Some(market)
        || symbol.is_empty()
        || expected_symbol.is_some_and(|e| e != symbol)
    {
        return Err(format!(
            "신원·스키마 불일치 ({schema} {doc_market:?}:{symbol})"
        ));
    }
    let Some(cutoff_ns) = pit_ns(&pit) else {
        return Err(format!("pit_cutoff {pit} 해석 불가"));
    };
    Ok(DeepRow {
        instrument_id: symbol,
        market: market.to_string(),
        analysis_id,
        revision,
        pit_cutoff: pit,
        pit_cutoff_ns: cutoff_ns,
        source_path,
        source_sha256: sha256_hex(text.as_bytes()),
        source_bytes: i64::try_from(text.len()).unwrap_or(i64::MAX),
        source_mtime_ns,
        imported_at_ns,
        document: text,
    })
}

// ── writing ─────────────────────────────────────────────────────────────────

/// What one [`put`] did.
#[derive(Clone, Debug, Default)]
pub struct PutReport {
    /// Documents offered.
    pub offered: usize,
    /// Rows added.
    pub added: usize,
    /// Documents already stored (same instrument and `analysis_id`).
    pub unchanged: usize,
    /// Documents refused, with why (`(index or name, reason)`).
    pub refused: Vec<(String, String)>,
    /// Each touched bucket partition.
    pub partitions: Vec<AppendOutcome>,
}

/// Appends rows to their buckets (one commit per bucket that gains a row).
pub fn put_rows(lake: &Path, market: &str, rows: Vec<DeepRow>, now_ns: i64) -> Result<PutReport> {
    check_market(market)?;
    let mut report = PutReport {
        offered: rows.len(),
        ..PutReport::default()
    };
    let mut by_bucket: BTreeMap<u32, Vec<DeepRow>> = BTreeMap::new();
    for row in rows {
        if row.market != market {
            return Err(invalid(format!(
                "row of {} offered to market {market}",
                row.market
            )));
        }
        by_bucket
            .entry(bucket_of(&row.instrument_id))
            .or_default()
            .push(row);
    }
    for (bucket, rows) in by_bucket {
        let outcome = docstore::append(
            lake,
            &DEEP_SPEC,
            &deep_partition(market, bucket),
            rows,
            now_ns,
        )?;
        report.added += outcome.added;
        report.unchanged += outcome.unchanged;
        report.partitions.push(outcome);
    }
    Ok(report)
}

/// Stores producer documents (`company_analysis.v1` texts of `market`) written by `writer`.
/// A refused document is reported, the others are stored.
pub fn put(
    lake: &Path,
    market: &str,
    documents: Vec<String>,
    writer: &str,
    now_ns: i64,
) -> Result<PutReport> {
    check_market(market)?;
    let offered = documents.len();
    let mut rows = Vec::with_capacity(offered);
    let mut refused = Vec::new();
    for (index, text) in documents.into_iter().enumerate() {
        match document_row(
            text,
            market,
            None,
            format!("producer:{writer}"),
            None,
            now_ns,
        ) {
            Ok(row) => rows.push(row),
            Err(why) => refused.push((format!("documents[{index}]"), why)),
        }
    }
    let mut report = put_rows(lake, market, rows, now_ns)?;
    report.offered = offered;
    report.refused = refused;
    Ok(report)
}

/// Exact immutable parent expected by a retrospective or dependent writer.
pub struct ExpectedParent<'a> {
    pub analysis_id: &'a str,
    pub document_sha256: &'a str,
}

/// Append one child only if the expected parent is still current, under the commit lock.
/// Exact retries are unchanged; a competing revision refuses the whole append.
pub fn put_if_current(
    lake: &Path,
    market: &str,
    document: String,
    writer: &str,
    expected: &ExpectedParent<'_>,
    now_ns: i64,
) -> Result<PutReport> {
    check_market(market)?;
    let child = document_row(
        document,
        market,
        None,
        format!("producer:{writer}"),
        None,
        now_ns,
    )
    .map_err(invalid)?;
    if expected.analysis_id.is_empty()
        || child.analysis_id == expected.analysis_id
        || expected.document_sha256.len() != 64
        || !expected
            .document_sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(invalid(
            "conditional analysis append requires a distinct exact parent/hash",
        ));
    }
    let partition = deep_partition(market, bucket_of(&child.instrument_id));
    let child_id = child.analysis_id.clone();
    let child_sha = child.source_sha256.clone();
    let symbol = child.instrument_id.clone();
    let child_cutoff = child.pit_cutoff_ns;
    let outcome = docstore::append_checked(
        lake,
        &DEEP_SPEC,
        &partition,
        vec![child],
        now_ns,
        |rows| {
            let parent = rows
                .iter()
                .find(|row| same_symbol(row, &symbol) && row.analysis_id == expected.analysis_id)
                .ok_or_else(|| invalid("ANALYSIS_PARENT_CHANGED: expected parent is absent"))?;
            if parent.source_sha256 != expected.document_sha256
                || child_cutoff < parent.pit_cutoff_ns
            {
                return Err(invalid(
                    "ANALYSIS_PARENT_CHANGED: parent hash/cutoff differs",
                ));
            }
            let current = current_row(rows, &symbol).expect("parent exists");
            if current.analysis_id == child_id && current.source_sha256 == child_sha {
                return Ok(());
            }
            if rows
                .iter()
                .any(|row| same_symbol(row, &symbol) && row.analysis_id == child_id)
            {
                return Err(invalid(
                    "ANALYSIS_CHILD_CONFLICT: child ID is already retained with different content or superseded",
                ));
            }
            if current.analysis_id != expected.analysis_id
                || current.source_sha256 != expected.document_sha256
            {
                return Err(invalid(
                    "ANALYSIS_PARENT_CHANGED: a competing analysis is current",
                ));
            }
            if child_cutoff == current.pit_cutoff_ns && now_ns <= current.imported_at_ns {
                return Err(invalid(
                    "conditional child write clock must follow its same-cutoff parent",
                ));
            }
            Ok(())
        },
    )?;
    Ok(PutReport {
        offered: 1,
        added: outcome.added,
        unchanged: outcome.unchanged,
        partitions: vec![outcome],
        ..PutReport::default()
    })
}

// ── reading ─────────────────────────────────────────────────────────────────

/// Keep an exact current source stable during a short derived-cache publication.
/// Uses the existing source writer lock, never a lock held over model generation.
/// The caller must release/drop it after the bounded publication operation.
pub fn lock_current_source(
    lake: &Path,
    market: &str,
    symbol: &str,
    expected: &ExpectedParent<'_>,
) -> Result<layout::PartitionLock> {
    check_market(market)?;
    if symbol.is_empty()
        || expected.analysis_id.is_empty()
        || expected.document_sha256.len() != 64
        || !expected
            .document_sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(invalid("invalid exact current source pin"));
    }
    let partition = deep_partition(market, bucket_of(symbol));
    let dir = layout::partition_dir(lake, DEEP_SPEC.dataset, &partition)?;
    let lock = docstore::acquire(lake, &DEEP_SPEC, &partition, &dir)?;
    let (_, rows) = read_bucket(lake, market, bucket_of(symbol))?;
    let current = current_row(&rows, symbol)
        .ok_or_else(|| invalid("ANALYSIS_SOURCE_CHANGED: current source is absent"))?;
    let rebuilt = document_row(
        current.document.clone(),
        market,
        Some(&current.instrument_id),
        current.source_path.clone(),
        current.source_mtime_ns,
        current.imported_at_ns,
    )
    .map_err(invalid)?;
    if &rebuilt != current {
        return Err(invalid(
            "current source columns differ from retained document",
        ));
    }
    if current.analysis_id != expected.analysis_id
        || current.source_sha256 != expected.document_sha256
    {
        return Err(invalid(
            "ANALYSIS_SOURCE_CHANGED: current source ID/hash differs",
        ));
    }
    // Refresh only after verifying the source, so bucket IO cannot consume the
    // publication operation's lease; heartbeat itself fence-checks both sides.
    lock.heartbeat(layout::now_ns()?)?;
    Ok(lock)
}

/// Committed rows of one bucket.
pub fn read_bucket(lake: &Path, market: &str, bucket: u32) -> Result<(Option<u64>, Vec<DeepRow>)> {
    check_market(market)?;
    docstore::read(lake, &DEEP_SPEC, &deep_partition(market, bucket))
}

/// Every committed row of a market (all buckets).
pub fn read_rows(lake: &Path, market: &str) -> Result<Vec<DeepRow>> {
    check_market(market)?;
    let mut rows = Vec::new();
    for bucket in 0..DEEP_BUCKETS {
        rows.extend(read_bucket(lake, market, bucket)?.1);
    }
    Ok(rows)
}

fn same_symbol(row: &DeepRow, symbol: &str) -> bool {
    row.instrument_id == symbol || row.instrument_id.eq_ignore_ascii_case(symbol)
}

/// Exactly the reader's strict newer-than rule: equal clocks retain the first row.
/// Dependent writers must not choose a different source from get/latest on a batch tie.
fn current_row<'a>(rows: &'a [DeepRow], symbol: &str) -> Option<&'a DeepRow> {
    rows.iter()
        .filter(|row| same_symbol(row, symbol))
        .reduce(|held, row| if row.newer_than(held) { row } else { held })
}

/// The current analysis of `symbol` — or, with `analysis_id`, that revision of it.
pub fn get(
    lake: &Path,
    market: &str,
    symbol: &str,
    analysis_id: Option<&str>,
) -> Result<Option<DeepRow>> {
    let (_, rows) = read_bucket(lake, market, bucket_of(symbol))?;
    let mut best: Option<DeepRow> = None;
    for row in rows {
        if !same_symbol(&row, symbol) || analysis_id.is_some_and(|id| id != row.analysis_id) {
            continue;
        }
        if best.as_ref().is_none_or(|b| row.newer_than(b)) {
            best = Some(row);
        }
    }
    Ok(best)
}

/// The current analysis of every instrument of a market, by instrument — folded one bucket at a
/// time, so only one bucket's revisions are held at once, never every revision of the market
/// (memory inventory #8: the current generation keeps each instrument's earlier revisions too).
/// The same rows in the same order meet the same strict newer-than rule as folding
/// [`read_rows`], so the result is the same.
pub fn latest(lake: &Path, market: &str) -> Result<BTreeMap<String, DeepRow>> {
    check_market(market)?;
    let mut out: BTreeMap<String, DeepRow> = BTreeMap::new();
    for bucket in 0..DEEP_BUCKETS {
        fold_latest(&mut out, read_bucket(lake, market, bucket)?.1);
    }
    Ok(out)
}

/// The current analysis of every instrument stored in bucket `bucket` (`0..DEEP_BUCKETS`), by
/// instrument — [`latest`]'s fold over one bucket, for a reader that walks a market a bucket at a
/// time and holds one bucket's documents at once.
pub fn latest_in_bucket(
    lake: &Path,
    market: &str,
    bucket: u32,
) -> Result<BTreeMap<String, DeepRow>> {
    Ok(latest_in_bucket_at(lake, market, bucket)?.1)
}

/// [`latest_in_bucket`] and the committed generation its rows were read at (`None` = nothing
/// committed in the bucket) — what a reader that keeps a summary of the bucket records as the
/// summary's ground.
pub fn latest_in_bucket_at(
    lake: &Path,
    market: &str,
    bucket: u32,
) -> Result<(Option<u64>, BTreeMap<String, DeepRow>)> {
    check_bucket(bucket)?;
    let (generation, rows) = read_bucket(lake, market, bucket)?;
    let mut out = BTreeMap::new();
    fold_latest(&mut out, rows);
    Ok((generation, out))
}

/// The committed generation of bucket `bucket` of `market` (`None` = nothing committed): its
/// `CURRENT` pointer, no row read.
pub fn bucket_generation(lake: &Path, market: &str, bucket: u32) -> Result<Option<u64>> {
    check_market(market)?;
    check_bucket(bucket)?;
    let dir = layout::partition_dir(lake, DEEP_SPEC.dataset, &deep_partition(market, bucket))?;
    Ok(layout::read_current(&dir)?)
}

/// The rows of `latest` (one bucket's [`latest_in_bucket_at`]) that [`latest_of`] keeps for
/// `symbols`, matched as [`get`] matches one — the same rows: [`latest_of`] filters a bucket's rows
/// by instrument and folds them by instrument, and every row of one instrument passes the filter or
/// none does.
pub fn latest_matching(
    latest: &BTreeMap<String, DeepRow>,
    symbols: &[String],
) -> BTreeMap<String, DeepRow> {
    latest
        .iter()
        .filter(|(_, row)| symbols.iter().any(|symbol| same_symbol(row, symbol)))
        .map(|(id, row)| (id.clone(), row.clone()))
        .collect()
}

/// The current analysis of each of `symbols` (matched as [`get`] matches one), by instrument —
/// only their buckets are read; a symbol with no analysis is absent. The same rows as
/// [`latest`] keeps for them.
pub fn latest_of(
    lake: &Path,
    market: &str,
    symbols: &[String],
) -> Result<BTreeMap<String, DeepRow>> {
    check_market(market)?;
    let buckets: BTreeSet<u32> = symbols.iter().map(|symbol| bucket_of(symbol)).collect();
    let mut out = BTreeMap::new();
    for bucket in buckets {
        let rows = read_bucket(lake, market, bucket)?
            .1
            .into_iter()
            .filter(|row| symbols.iter().any(|symbol| same_symbol(row, symbol)))
            .collect();
        fold_latest(&mut out, rows);
    }
    Ok(out)
}

/// The current analyses written at or after `since_ns` ([`DeepRow::written_at_ns`]), by instrument
/// — [`latest`] filtered, a bucket at a time, so only what passes is held (an instrument is stored
/// in its own bucket, [`bucket_of`]).
pub fn latest_written_since(
    lake: &Path,
    market: &str,
    since_ns: i64,
) -> Result<BTreeMap<String, DeepRow>> {
    check_market(market)?;
    let mut out = BTreeMap::new();
    for bucket in 0..DEEP_BUCKETS {
        let mut held = BTreeMap::new();
        fold_latest(&mut held, read_bucket(lake, market, bucket)?.1);
        out.extend(
            held.into_iter()
                .filter(|(_, row)| row.written_at_ns() >= since_ns),
        );
    }
    Ok(out)
}

/// The identity of an instrument's current analysis, without its document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeepIdentity {
    /// The instrument.
    pub symbol: String,
    /// The current analysis.
    pub analysis_id: String,
    /// Its producer revision.
    pub revision: String,
    /// Its `pit_cutoff`, verbatim.
    pub pit_cutoff: String,
    /// The same instant, UTC ns.
    pub pit_cutoff_ns: i64,
    /// [`DeepRow::written_at_ns`].
    pub written_at_ns: i64,
    /// [`DeepRow::source_path`].
    pub source_path: String,
}

/// The identity of every instrument's current analysis of a market, by instrument — a bucket at a
/// time, the documents dropped with their bucket ([`latest`] would hold every current document,
/// 564 MB of US text, only to strip them).
///
/// # Errors
///
/// A bucket that cannot be read.
pub fn index(lake: &Path, market: &str) -> Result<Vec<DeepIdentity>> {
    check_market(market)?;
    let mut out = Vec::new();
    for bucket in 0..DEEP_BUCKETS {
        for (symbol, row) in latest_in_bucket(lake, market, bucket)? {
            out.push(DeepIdentity {
                written_at_ns: row.written_at_ns(),
                symbol,
                analysis_id: row.analysis_id,
                revision: row.revision,
                pit_cutoff: row.pit_cutoff,
                pit_cutoff_ns: row.pit_cutoff_ns,
                source_path: row.source_path,
            });
        }
    }
    out.sort_by(|a, b| a.symbol.cmp(&b.symbol));
    Ok(out)
}

/// One `evidence.sections[]` statement of a stored analysis: the section, its source and its blank
/// reason, as the document states them (a non-string value as its JSON text).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SectionState {
    /// `section`.
    pub section: Option<String>,
    /// `source`.
    pub source: Option<String>,
    /// `blank_reason`.
    pub blank_reason: Option<String>,
}

/// What a refresh plan reads of an instrument's current analysis — never the document (memory
/// inventory §2 #1·#2: the US plan held every current document, 564 MB of text, twice).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeepState {
    /// The instrument.
    pub symbol: String,
    /// The current analysis.
    pub analysis_id: String,
    /// Its `pit_cutoff`, verbatim.
    pub pit_cutoff: String,
    /// The same instant, UTC ns.
    pub pit_cutoff_ns: i64,
    /// [`DeepRow::written_at_ns`].
    pub written_at_ns: i64,
    /// Its `evidence.sections[]`; `None` when the document does not read as an object of that
    /// shape (a reader treats it as missing).
    pub sections: Option<Vec<SectionState>>,
}

#[derive(serde::Deserialize)]
struct StateDoc {
    #[serde(default)]
    evidence: Option<StateEvidence>,
}

#[derive(serde::Deserialize)]
struct StateEvidence {
    #[serde(default)]
    sections: Option<Vec<StateSection>>,
}

#[derive(serde::Deserialize)]
struct StateSection {
    #[serde(default)]
    section: Option<Value>,
    #[serde(default)]
    source: Option<Value>,
    #[serde(default)]
    blank_reason: Option<Value>,
}

fn state_text(value: Option<Value>) -> Option<String> {
    match value? {
        Value::Null => None,
        Value::String(text) => Some(text),
        other => Some(other.to_string()),
    }
}

/// The sections a document states ([`DeepState::sections`]): only `evidence.sections[]` is
/// decoded, the rest of the document skipped.
pub fn section_states(document: &str) -> Option<Vec<SectionState>> {
    if !document.trim_start().starts_with('{') {
        return None;
    }
    let doc: StateDoc = serde_json::from_str(document).ok()?;
    Some(
        doc.evidence
            .and_then(|evidence| evidence.sections)
            .unwrap_or_default()
            .into_iter()
            .map(|s| SectionState {
                section: state_text(s.section),
                source: state_text(s.source),
                blank_reason: state_text(s.blank_reason),
            })
            .collect(),
    )
}

/// The state of every instrument's current analysis of a market, by instrument — a bucket at a
/// time, each document decoded only for its sections and dropped, so at most one bucket's
/// revisions are held ([`latest_in_bucket`]) and no document leaves this function.
///
/// # Errors
///
/// A bucket that cannot be read.
pub fn states(lake: &Path, market: &str) -> Result<Vec<DeepState>> {
    check_market(market)?;
    let mut out = Vec::new();
    for bucket in 0..DEEP_BUCKETS {
        for (symbol, row) in latest_in_bucket(lake, market, bucket)? {
            out.push(DeepState {
                sections: section_states(&row.document),
                written_at_ns: row.written_at_ns(),
                symbol,
                analysis_id: row.analysis_id,
                pit_cutoff: row.pit_cutoff,
                pit_cutoff_ns: row.pit_cutoff_ns,
            });
        }
    }
    out.sort_by(|a, b| a.symbol.cmp(&b.symbol));
    Ok(out)
}

/// `bucket` is one of the `0..DEEP_BUCKETS` partitions.
pub fn check_bucket(bucket: u32) -> Result<()> {
    if bucket < DEEP_BUCKETS {
        Ok(())
    } else {
        Err(invalid(format!(
            "bucket {bucket} is not one of the 0..{DEEP_BUCKETS} partitions"
        )))
    }
}

/// Folds `rows` into `out` by instrument: a row replaces the one held only when it is strictly
/// newer (equal clocks keep the first, as [`current_row`]).
fn fold_latest(out: &mut BTreeMap<String, DeepRow>, rows: Vec<DeepRow>) {
    for row in rows {
        match out.get(&row.instrument_id) {
            Some(held) if !row.newer_than(held) => {}
            _ => {
                out.insert(row.instrument_id.clone(), row);
            }
        }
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

/// The current document of one instrument as a [`DeepCache`] holds it.
#[derive(Clone, Debug)]
pub struct DeepDoc {
    /// `pit_cutoff`, UTC ns.
    pub pit_cutoff_ns: i64,
    /// When the row was written, UTC ns.
    pub imported_at_ns: i64,
    /// The document text.
    pub text: Arc<str>,
    /// Where the row came from ([`DeepRow::source_path`]).
    pub source_path: String,
    /// The partition read (`market=<M>/bucket=<NN>`).
    pub partition: String,
}

/// The current analyses of one bucket, at one generation.
#[derive(Debug)]
pub struct BucketSnapshot {
    /// Generation read.
    pub generation: u64,
    /// mtime of the partition's `CURRENT` when it was read — with the generation, what tells a
    /// partition re-created under the same path (generation numbers start again) from this one.
    stamp: Option<std::time::SystemTime>,
    latest: HashMap<String, DeepDoc>,
}

impl BucketSnapshot {
    /// Current document of `symbol`.
    pub fn get(&self, symbol: &str) -> Option<DeepDoc> {
        self.latest
            .get(symbol)
            .or_else(|| self.latest.get(&symbol.to_ascii_uppercase()))
            .cloned()
    }
}

/// Buckets held at once by a [`DeepCache`] (the rest are read again when asked).
pub const CACHED_BUCKETS: usize = 8;

/// Bucket snapshots shared by requests, keyed by (lake, market, bucket) and the committed
/// generation; at most [`CACHED_BUCKETS`] are held, the least recently used goes first.
#[derive(Debug, Default)]
pub struct DeepCache {
    held: Mutex<(u64, HeldBuckets)>,
}

/// Held snapshots by (lake, market, bucket), with their last-use tick.
type HeldBuckets = BTreeMap<(PathBuf, String, u32), (u64, Arc<BucketSnapshot>)>;

impl DeepCache {
    /// The process-wide cache.
    pub fn global() -> &'static DeepCache {
        static CACHE: OnceLock<DeepCache> = OnceLock::new();
        CACHE.get_or_init(DeepCache::default)
    }

    /// `(buckets held, documents, bytes of their text)` — the desk's `OPEN_CENSUS`
    /// (DESK-1101-RUN P3-3); at most [`CACHED_BUCKETS`] buckets, so the walk is short.
    pub fn census(&self) -> (usize, usize, usize) {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let (_, map) = &*held;
        let docs = map
            .values()
            .flat_map(|(_, snapshot)| snapshot.latest.values());
        let (mut count, mut bytes) = (0_usize, 0_usize);
        for doc in docs {
            count += 1;
            bytes += doc.text.len() + doc.source_path.len() + doc.partition.len();
        }
        (map.len(), count, bytes)
    }

    /// Current document of `symbol`, `None` when the instrument has none (or nothing was ever
    /// stored for its bucket).
    pub fn get(&self, lake: &Path, market: &str, symbol: &str) -> Result<Option<DeepDoc>> {
        check_market(market)?;
        let Some(snapshot) = self.bucket(lake, market, bucket_of(symbol))? else {
            return Ok(None);
        };
        Ok(snapshot.get(symbol))
    }

    fn bucket(
        &self,
        lake: &Path,
        market: &str,
        bucket: u32,
    ) -> Result<Option<Arc<BucketSnapshot>>> {
        let dir =
            layout::partition_dir(lake, ANALYSIS_DEEP_DATASET, &deep_partition(market, bucket))?;
        let Some(generation) = layout::read_current(&dir)? else {
            return Ok(None);
        };
        let stamp = std::fs::metadata(dir.join(layout::CURRENT_FILE))
            .and_then(|m| m.modified())
            .ok();
        let key = (lake.to_path_buf(), market.to_string(), bucket);
        {
            let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
            let (clock, map) = &mut *held;
            *clock += 1;
            let tick = *clock;
            if let Some((used, snapshot)) = map.get_mut(&key)
                && snapshot.generation == generation
                && snapshot.stamp == stamp
            {
                *used = tick;
                return Ok(Some(snapshot.clone()));
            }
        }
        let (read_generation, rows) = read_bucket(lake, market, bucket)?;
        let Some(read_generation) = read_generation else {
            return Ok(None);
        };
        let mut newest: HashMap<String, DeepRow> = HashMap::new();
        for row in rows {
            match newest.get(&row.instrument_id) {
                Some(held) if !row.newer_than(held) => {}
                _ => {
                    newest.insert(row.instrument_id.clone(), row);
                }
            }
        }
        let snapshot = Arc::new(BucketSnapshot {
            generation: read_generation,
            stamp,
            latest: newest
                .into_iter()
                .map(|(id, row)| {
                    let doc = DeepDoc {
                        pit_cutoff_ns: row.pit_cutoff_ns,
                        imported_at_ns: row.imported_at_ns,
                        text: Arc::from(row.document),
                        source_path: row.source_path,
                        partition: deep_partition(market, bucket),
                    };
                    (id, doc)
                })
                .collect(),
        });
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let (clock, map) = &mut *held;
        *clock += 1;
        map.insert(key, (*clock, snapshot.clone()));
        while map.len() > CACHED_BUCKETS {
            let Some(oldest) = map
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            map.remove(&oldest);
        }
        Ok(Some(snapshot))
    }
}

// ── converting the old stores ───────────────────────────────────────────────

/// What one conversion did.
#[derive(Clone, Debug, Default)]
pub struct ConvertReport {
    /// JSON files examined.
    pub files: usize,
    /// Bytes of those files.
    pub file_bytes: u64,
    /// Rows of the first (per-market) layout carried over.
    pub legacy_rows: usize,
    /// Rows added.
    pub added: usize,
    /// Rows already stored.
    pub unchanged: usize,
    /// Files refused, with why.
    pub refused: Vec<(String, String)>,
    /// Rows of the market after the conversion.
    pub rows: usize,
}

fn json_files(data_root: &Path, market: &str) -> Result<Vec<PathBuf>> {
    let folder = data_root.join("observe").join("company_analysis");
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
    Ok(paths)
}

fn mtime_ns(path: &Path) -> Option<i64> {
    std::fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_nanos()).ok())
}

/// Imports the rows of the first layout (`market=<M>`, if committed) and every
/// `observe/company_analysis/<M>_*.json` of `data_root` into the bucket partitions. A document
/// already stored (same instrument and `analysis_id`) adds nothing, so it can run again.
pub fn convert(data_root: &Path, lake: &Path, market: &str, now_ns: i64) -> Result<ConvertReport> {
    check_market(market)?;
    let mut report = ConvertReport::default();
    let (_, legacy) = docstore::read::<DeepRow>(lake, &DEEP_SPEC, &legacy_partition(market))?;
    report.legacy_rows = legacy.len();
    let mut rows = legacy;
    for path in json_files(data_root, market)? {
        report.files += 1;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        let bytes = std::fs::read(&path)?;
        report.file_bytes += bytes.len() as u64;
        let Ok(text) = String::from_utf8(bytes) else {
            report.refused.push((name, "UTF-8 아님".into()));
            continue;
        };
        let expected = name
            .trim_end_matches(".json")
            .split_once('_')
            .map(|(_, rest)| rest.to_string())
            .unwrap_or_default();
        match document_row(
            text,
            market,
            Some(&expected),
            format!("data/observe/company_analysis/{name}"),
            mtime_ns(&path),
            now_ns,
        ) {
            Ok(row) => rows.push(row),
            Err(why) => report.refused.push((name, why)),
        }
    }
    let put = put_rows(lake, market, rows, now_ns)?;
    report.added = put.added;
    report.unchanged = put.unchanged;
    report.rows = read_rows(lake, market)?.len();
    Ok(report)
}

/// What [`verify`] found.
#[derive(Clone, Debug, Default)]
pub struct VerifyReport {
    /// JSON files whose bytes are a row verbatim (sha256 equal): `(path, bytes)`.
    pub files_in_lake: Vec<(PathBuf, u64)>,
    /// JSON files that are not.
    pub files_not_in_lake: Vec<PathBuf>,
    /// Rows of the first layout (`market=<M>`).
    pub legacy_rows: usize,
    /// Of those, rows not in the bucket partitions (instrument and `analysis_id`).
    pub legacy_missing: Vec<String>,
    /// Rows in the bucket partitions.
    pub rows: usize,
    /// Rows whose document does not hash to their recorded `source_sha256`.
    pub corrupt_rows: Vec<String>,
}

/// Which old JSON files and which rows of the first layout are in the bucket partitions — the
/// check before either is deleted — and whether every stored row still hashes to its sha256.
pub fn verify(data_root: &Path, lake: &Path, market: &str) -> Result<VerifyReport> {
    check_market(market)?;
    let rows = read_rows(lake, market)?;
    let mut report = VerifyReport {
        rows: rows.len(),
        ..VerifyReport::default()
    };
    let mut shas = std::collections::HashSet::new();
    let mut keys = std::collections::HashSet::new();
    for row in &rows {
        if sha256_hex(row.document.as_bytes()) != row.source_sha256 {
            report
                .corrupt_rows
                .push(format!("{}:{}", row.instrument_id, row.analysis_id));
        }
        shas.insert(row.source_sha256.as_str());
        keys.insert(row.key());
    }
    for path in json_files(data_root, market)? {
        let bytes = std::fs::read(&path)?;
        if shas.contains(sha256_hex(&bytes).as_str()) {
            report.files_in_lake.push((path, bytes.len() as u64));
        } else {
            report.files_not_in_lake.push(path);
        }
    }
    let (_, legacy) = docstore::read::<DeepRow>(lake, &DEEP_SPEC, &legacy_partition(market))?;
    report.legacy_rows = legacy.len();
    for row in legacy {
        if !keys.contains(&row.key()) {
            report
                .legacy_missing
                .push(format!("{}:{}", row.instrument_id, row.analysis_id));
        }
    }
    Ok(report)
}
