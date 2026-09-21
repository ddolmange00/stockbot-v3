//! Shared fixtures for the golden tests.
//!
//! Every test gets its own directory under the system temp dir and removes it on
//! drop, so a failing run leaves nothing behind for the next one to trip over.

// Each golden file uses a subset of these helpers; `cargo test` compiles this
// module once per test binary, so the unused half is genuinely unused there.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use arrow::array::{Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array};
use arrow::datatypes::Schema;
use stock_domain::arrow_schema::{Timeframe, bars_schema};
use stock_lake::commit::CommitRequest;
use stock_lake::compaction::{DEFAULT_MIN_GRACE_NS, GcReport, GcRequest};
use stock_lake::error::LakeError;
use stock_lake::layout;
use stock_lake::recover::{RecoveryReport, recover};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// A self-cleaning temp directory.
pub struct TempRoot {
    path: PathBuf,
}

impl TempRoot {
    /// Creates `<temp>/stock-lake-tests/<tag>-<pid>-<n>`.
    pub fn new(tag: &str) -> TempRoot {
        let seq = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir()
            .join("stock-lake-tests")
            .join(format!("{tag}-{}-{seq}", std::process::id()));
        fs::create_dir_all(&path).expect("create temp root");
        TempRoot { path }
    }

    /// The lake root to pass to the API.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        if let Err(err) = fs::remove_dir_all(&self.path)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            // Reported, not swallowed: a leaked temp tree is a real (if minor)
            // fact about the run.
            eprintln!("temp cleanup failed for {}: {err}", self.path.display());
        }
    }
}

/// Dataset used by every golden.
pub const DATASET: &str = "bars";
/// Partition used by every golden.
pub const PARTITION: &str = "market=KR/tf=D1/date=2026-09-20";
/// Schema contract of [`bars_schema`].
pub const SCHEMA_VERSION: &str = stock_lake::schema::BARS_V1;
/// Commit key: the full bar identity of `IMP-50-DATA.md` §8 that lives in the
/// row — instrument, interval timestamp and revision. Market and timeframe are
/// in the partition path.
pub const COMMIT_KEY: [&str; 3] = ["instrument_id", "ts_ns", "revision"];
/// Compaction key: the *effective* bar is one row per instrument and timestamp.
pub const COMPACT_KEY: [&str; 2] = ["instrument_id", "ts_ns"];
/// Column that decides which revision of a bar survives compaction.
pub const REVISION_COLUMN: &str = "revision";
/// Lock staleness threshold for recovery in tests: no test leaves a live lock,
/// so anything present is stale by definition.
pub const STALE_LOCK_NS: i64 = 0;

/// One bar row.
#[derive(Copy, Clone, Debug)]
pub struct BarRow {
    /// Permanent instrument id.
    pub instrument: &'static str,
    /// Interval timestamp.
    pub ts_ns: i64,
    /// Close in raw ticks.
    pub close: i64,
    /// Bar revision; a late tick inside the grace window re-issues the same
    /// interval as `revision + 1`.
    pub revision: u32,
}

/// Convenience constructor.
pub fn bar(instrument: &'static str, ts_ns: i64, close: i64, revision: u32) -> BarRow {
    BarRow {
        instrument,
        ts_ns,
        close,
        revision,
    }
}

/// The D1 bars schema.
pub fn schema() -> Schema {
    bars_schema(Timeframe::D1)
}

/// Builds a `bars` record batch.
pub fn bars_batch(rows: &[BarRow]) -> RecordBatch {
    let schema = Arc::new(schema());
    let instrument: StringArray = rows.iter().map(|r| Some(r.instrument)).collect();
    let market: StringArray = rows.iter().map(|_| Some("KR")).collect();
    let ts: Int64Array = rows.iter().map(|r| Some(r.ts_ns)).collect();
    let open: Int64Array = rows.iter().map(|r| Some(r.close - 100)).collect();
    let high: Int64Array = rows.iter().map(|r| Some(r.close + 200)).collect();
    let low: Int64Array = rows.iter().map(|r| Some(r.close - 300)).collect();
    let close: Int64Array = rows.iter().map(|r| Some(r.close)).collect();
    let price_scale: UInt8Array = rows.iter().map(|_| Some(0_u8)).collect();
    let volume: Int64Array = rows.iter().map(|r| Some(r.close * 10)).collect();
    let turnover: Int64Array = rows.iter().map(|_| None::<i64>).collect();
    let pit: Int64Array = rows
        .iter()
        .map(|r| Some(r.ts_ns + i64::from(r.revision)))
        .collect();
    let quality: StringArray = rows.iter().map(|_| Some("OK")).collect();
    let source: StringArray = rows.iter().map(|_| Some("KIS")).collect();
    let revision: UInt32Array = rows.iter().map(|r| Some(r.revision)).collect();

    RecordBatch::try_new(
        schema,
        vec![
            Arc::new(instrument),
            Arc::new(market),
            Arc::new(ts),
            Arc::new(open),
            Arc::new(high),
            Arc::new(low),
            Arc::new(close),
            Arc::new(price_scale),
            Arc::new(volume),
            Arc::new(turnover),
            Arc::new(pit),
            Arc::new(quality),
            Arc::new(source),
            Arc::new(revision),
        ],
    )
    .expect("bars batch")
}

/// A commit request with the golden defaults.
pub fn request<'a>(
    root: &'a Path,
    batches: &'a [RecordBatch],
    expected_prev: u64,
    writer_id: &'a str,
    source_revisions: &'a [String],
) -> CommitRequest<'a> {
    CommitRequest {
        root,
        dataset: DATASET,
        partition: PARTITION,
        batches,
        schema_version: SCHEMA_VERSION,
        key_columns: &COMMIT_KEY,
        expected_prev,
        writer_id,
        source_revisions,
        heartbeat_rows: None,
    }
}

/// Builds a batch of `rows` synthetic bars, one instrument, consecutive
/// intervals — enough rows to make the row-group cadence observable.
pub fn bars_batch_of(rows: usize) -> RecordBatch {
    let generated: Vec<BarRow> = (0..rows)
        .map(|index| bar("KRX:005930", index as i64, 70_000 + index as i64, 0))
        .collect();
    bars_batch(&generated)
}

/// `recover` with the test staleness threshold.
pub fn recover_partition(root: &Path) -> Result<RecoveryReport, LakeError> {
    recover(root, DATASET, PARTITION, STALE_LOCK_NS)
}

/// A gc request with no pins and no quarantine collection.
pub fn gc_request<'a>(root: &'a Path, grace_ns: i64, now_ns: i64) -> GcRequest<'a> {
    GcRequest {
        root,
        dataset: DATASET,
        partition: PARTITION,
        grace_ns,
        min_grace_ns: DEFAULT_MIN_GRACE_NS,
        quarantine_grace_ns: i64::MAX,
        now_ns,
        pinned: &[],
    }
}

/// The shortest `grace_ns` gc will accept.
pub const MIN_GRACE_NS: i64 = DEFAULT_MIN_GRACE_NS;

/// Runs gc with the given request.
pub fn run_gc(request: &GcRequest<'_>) -> Result<GcReport, LakeError> {
    stock_lake::compaction::gc(request)
}

/// `<root>/bars/<partition>`.
pub fn partition_dir(root: &Path) -> PathBuf {
    layout::partition_dir(root, DATASET, PARTITION).expect("partition path")
}

/// Generation directory names currently on disk, sorted.
pub fn generation_dirs(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = layout::list_dir(&partition_dir(root))
        .expect("list partition")
        .into_iter()
        .filter(|(name, is_dir)| *is_dir && layout::parse_generation_dir(name).is_some())
        .map(|(name, _)| name)
        .collect();
    names.sort();
    names
}

/// File names inside one generation directory, sorted.
pub fn generation_files(root: &Path, generation: u64) -> Vec<String> {
    let mut names: Vec<String> =
        layout::list_dir(&layout::generation_dir(&partition_dir(root), generation))
            .expect("list generation")
            .into_iter()
            .map(|(name, _)| name)
            .collect();
    names.sort();
    names
}

/// Entries under `_tmp`.
pub fn temp_entries(root: &Path) -> Vec<String> {
    layout::list_dir(&partition_dir(root).join(layout::TEMP_DIR))
        .expect("list temp")
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

/// Entries under `_manifests`, sorted.
pub fn manifest_entries(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = layout::list_dir(&partition_dir(root).join(layout::MANIFEST_DIR))
        .expect("list manifests")
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    names.sort();
    names
}

/// Entries under `_quarantine`, sorted.
pub fn quarantine_entries(root: &Path) -> Vec<String> {
    let mut names: Vec<String> =
        layout::list_dir(&partition_dir(root).join(layout::QUARANTINE_DIR))
            .expect("list quarantine")
            .into_iter()
            .map(|(name, _)| name)
            .collect();
    names.sort();
    names
}

/// Reads `CURRENT`.
pub fn current(root: &Path) -> Option<u64> {
    layout::read_current(&partition_dir(root)).expect("read CURRENT")
}

/// Raw manifest bytes of one generation.
pub fn manifest_bytes(root: &Path, generation: u64) -> Vec<u8> {
    fs::read(layout::manifest_path(&partition_dir(root), generation)).expect("manifest bytes")
}

/// Close prices of every row an outcome returned, in order.
pub fn closes(batches: &[RecordBatch]) -> Vec<i64> {
    let mut out = Vec::new();
    for batch in batches {
        let column = batch
            .column_by_name("close")
            .expect("close column")
            .as_any()
            .downcast_ref::<Int64Array>()
            .expect("close is Int64");
        for row in 0..batch.num_rows() {
            out.push(column.value(row));
        }
    }
    out
}

/// `(instrument_id, ts_ns, close, revision)` of every row, in order.
pub fn rows_of(batches: &[RecordBatch]) -> Vec<(String, i64, i64, u32)> {
    let mut out = Vec::new();
    for batch in batches {
        let instrument = batch
            .column_by_name("instrument_id")
            .expect("instrument column")
            .as_any()
            .downcast_ref::<StringArray>()
            .expect("instrument is Utf8");
        let ts = batch
            .column_by_name("ts_ns")
            .expect("ts column")
            .as_any()
            .downcast_ref::<Int64Array>()
            .expect("ts is Int64");
        let close = batch
            .column_by_name("close")
            .expect("close column")
            .as_any()
            .downcast_ref::<Int64Array>()
            .expect("close is Int64");
        let revision = batch
            .column_by_name("revision")
            .expect("revision column")
            .as_any()
            .downcast_ref::<UInt32Array>()
            .expect("revision is UInt32");
        for row in 0..batch.num_rows() {
            out.push((
                instrument.value(row).to_string(),
                ts.value(row),
                close.value(row),
                revision.value(row),
            ));
        }
    }
    out
}
