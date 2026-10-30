//! The shared basis cache continues a partition's lineage walk when the partition moves
//! (`price_basis::BasisCache::lineage`, `stock_lake::price_basis::LineageWalk`): what it holds
//! after each commit is what a fresh read of the partition gives.

use std::sync::Arc;

use arrow::array::{Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array};
use stock_analysis::price_basis::{BasisCache, BasisLineage, KEEP_WALK_FROM};
use stock_domain::arrow_schema::{Timeframe, bars_schema};
use stock_lake::commit::{CommitRequest, commit_partition};

const PARTITION: &str = "market=KR/tf=D1/period=2026-09";
const DAY: i64 = 86_400_000_000_000;

struct TempRoot(std::path::PathBuf);

impl TempRoot {
    fn new(tag: &str) -> TempRoot {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path =
            std::env::temp_dir().join(format!("sa-walk-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&path).expect("temp dir");
        TempRoot(path)
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One `D1` row per `(instrument, day, source)`.
fn batch(rows: &[(&str, i64, &str)]) -> RecordBatch {
    let ints = |f: &dyn Fn(i64) -> i64| -> Int64Array {
        rows.iter().map(|(_, day, _)| Some(f(*day))).collect()
    };
    RecordBatch::try_new(
        Arc::new(bars_schema(Timeframe::D1)),
        vec![
            Arc::new(rows.iter().map(|r| Some(r.0)).collect::<StringArray>()),
            Arc::new(rows.iter().map(|_| Some("KR")).collect::<StringArray>()),
            Arc::new(ints(&|day| day * DAY)),
            Arc::new(ints(&|day| 1_000 + day)),
            Arc::new(ints(&|day| 1_100 + day)),
            Arc::new(ints(&|day| 900 + day)),
            Arc::new(ints(&|day| 1_050 + day)),
            Arc::new(rows.iter().map(|_| Some(0_u8)).collect::<UInt8Array>()),
            Arc::new(ints(&|day| 10_000 + day)),
            Arc::new(rows.iter().map(|_| None::<i64>).collect::<Int64Array>()),
            Arc::new(ints(&|day| day * DAY + 1)),
            Arc::new(
                rows.iter()
                    .map(|_| Some("HEALTHY"))
                    .collect::<StringArray>(),
            ),
            Arc::new(rows.iter().map(|r| Some(r.2)).collect::<StringArray>()),
            Arc::new(rows.iter().map(|_| Some(0_u32)).collect::<UInt32Array>()),
        ],
    )
    .expect("bars batch")
}

fn commit(root: &std::path::Path, batches: &[RecordBatch], prev: u64, lineage: &[String]) {
    commit_partition(&CommitRequest {
        root,
        dataset: "bars",
        partition: PARTITION,
        batches,
        schema_version: stock_lake::schema::BARS_V1,
        key_columns: &["instrument_id", "ts_ns", "revision"],
        expected_prev: prev,
        writer_id: "basis-cache-walk",
        source_revisions: lineage,
        heartbeat_rows: None,
    })
    .expect("commit");
}

/// A partition walked past [`KEEP_WALK_FROM`] generations keeps its walk; each later commit —
/// ingest, a migration, ingest again — is read by continuing it, and the cache then holds what
/// `BasisLineage::read` of the partition gives.
#[test]
fn a_moved_partition_is_read_by_continuing_its_walk() {
    let temp = TempRoot::new("continue");
    let root = temp.0.as_path();
    let cache = BasisCache::global();
    let mut lineage = vec!["id-scheme:raw".to_string()];
    let mut rows: Vec<(&str, i64, &str)> = Vec::new();
    let mut generation = 0;
    let mut next = |rows: &[(&str, i64, &str)], lineage: &[String]| {
        commit(root, &[batch(rows)], generation, lineage);
        generation += 1;
        generation
    };

    // Raw prints, a migration at 3, then ingest generations past the threshold.
    rows.push(("005930", 20_000, "krx_openapi"));
    next(&rows, &lineage);
    lineage.push("coverage:D1:a".to_string());
    next(&rows, &lineage);
    rows.push(("005930", 19_990, "kis_daily_history"));
    lineage.push("legacy-chart-series:bars_a".to_string());
    next(&rows, &lineage);
    let mut at = 0;
    for day in 0..KEEP_WALK_FROM {
        rows.push(("000660", 20_001 + day as i64, "krx_openapi"));
        lineage.push(format!("coverage:D1:{day}"));
        at = next(&rows, &lineage);
    }

    let read = |at: u64| {
        let held = cache
            .lineage(root, &[(PARTITION.to_string(), at)])
            .expect("cached lineage");
        let fresh = BasisLineage::read(root, &[PARTITION.to_string()]).expect("fresh lineage");
        assert_eq!(held, fresh, "generation {at}");
        held
    };
    let first = read(at);
    assert_eq!(first.is_migrated("kis_daily_history"), Some(true));
    assert_eq!(first.is_migrated("krx_openapi"), Some(false));
    assert_eq!(
        cache.held_walk(root, PARTITION),
        Some(at),
        "the walk is kept"
    );

    // Ingest: the walk continues.
    rows.push(("000660", 30_000, "krx_openapi"));
    lineage.push("coverage:D1:later".to_string());
    let at = next(&rows, &lineage);
    read(at);
    assert_eq!(cache.held_walk(root, PARTITION), Some(at));

    // A second migration after the resume point, then ingest on top.
    rows.push(("035720", 19_980, "yfinance_adjusted_history"));
    lineage.push("legacy-chart-series:bars_b".to_string());
    next(&rows, &lineage);
    rows.push(("035720", 30_001, "krx_openapi"));
    lineage.push("coverage:D1:last".to_string());
    let at = next(&rows, &lineage);
    let last = read(at);
    assert_eq!(last.is_migrated("yfinance_adjusted_history"), Some(true));
    assert_eq!(cache.held_walk(root, PARTITION), Some(at));
}
