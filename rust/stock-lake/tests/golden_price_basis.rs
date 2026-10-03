//! Golden: the migrated-history seam is read from generation lineage (DAT-13).

mod common;

use std::sync::Arc;

use arrow::array::{ArrayRef, RecordBatch, StringArray};
use common::{BarRow, TempRoot, bar, bars_batch};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::layout;
use stock_lake::price_basis::{committed_periods, is_migration_generation, migration_lineage};

const DATASET: &str = "bars";
const PARTITION: &str = "market=KR/tf=D1/period=2026-09";
const DAY: i64 = 86_400_000_000_000;

fn with_source(rows: &[BarRow], source: &str) -> RecordBatch {
    let batch = bars_batch(rows);
    let index = batch.schema().index_of("source_id").expect("source_id");
    let mut columns: Vec<ArrayRef> = batch.columns().to_vec();
    columns[index] = Arc::new(rows.iter().map(|_| Some(source)).collect::<StringArray>());
    RecordBatch::try_new(batch.schema(), columns).expect("batch")
}

fn commit(
    root: &std::path::Path,
    partition: &str,
    batches: &[RecordBatch],
    prev: u64,
    lineage: &[String],
) {
    commit_partition(&CommitRequest {
        root,
        dataset: DATASET,
        partition,
        batches,
        schema_version: stock_lake::schema::BARS_V1,
        key_columns: &["instrument_id", "ts_ns", "revision"],
        expected_prev: prev,
        writer_id: "golden-price-basis",
        source_revisions: lineage,
        heartbeat_rows: None,
    })
    .expect("commit");
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| (*v).to_string()).collect()
}

#[test]
fn migration_generations_are_told_apart_by_what_they_add() {
    let base = strings(&["id-scheme:raw"]);
    let migration = strings(&["id-scheme:raw", "legacy-chart-series:bars_a"]);
    assert!(is_migration_generation(&[], &migration));
    assert!(
        !is_migration_generation(&migration, &migration),
        "carried over, not added"
    );
    let ingest = strings(&[
        "id-scheme:raw",
        "legacy-chart-series:bars_a",
        "coverage:D1:2026-09-21:krx:all",
    ]);
    assert!(!is_migration_generation(&migration, &ingest));
    let mixed = strings(&[
        "id-scheme:raw",
        "legacy-chart-series:bars_b",
        "coverage:D1:x",
    ]);
    assert!(
        !is_migration_generation(&base, &mixed),
        "a mixed commit is not migration-only"
    );
    assert!(!is_migration_generation(&[], &base));
}

#[test]
fn migrated_sources_come_from_the_migration_generation() {
    let temp = TempRoot::new("price-basis");
    let root = temp.path();
    let legacy_rows = [
        bar("005930", DAY, 70_000, 0),
        bar("005930", 2 * DAY, 70_500, 0),
    ];
    let legacy = with_source(&legacy_rows, "kis_daily_history");
    let lineage1 = strings(&["id-scheme:raw", "legacy-chart-series:bars_a"]);
    commit(root, PARTITION, std::slice::from_ref(&legacy), 0, &lineage1);

    let ingest = with_source(&[bar("005930", 3 * DAY, 71_000, 0)], "krx_openapi");
    let mut lineage2 = lineage1.clone();
    lineage2.push("coverage:D1:2026-09-21:krx_openapi:all".to_string());
    commit(root, PARTITION, &[legacy, ingest], 1, &lineage2);

    let lineage = migration_lineage(root, DATASET, PARTITION).expect("lineage");
    assert_eq!(lineage.current, 2);
    assert_eq!(lineage.migration_generations, vec![1]);
    assert_eq!(
        lineage.migrated_sources.iter().cloned().collect::<Vec<_>>(),
        vec!["kis_daily_history".to_string()]
    );
    assert_eq!(lineage.is_migrated("kis_daily_history"), Some(true));
    assert_eq!(lineage.is_migrated("krx_openapi"), Some(false));

    // The migration generation's files collected: the lineage cannot answer
    // for an unknown source any more, and says so.
    let gen1 = layout::generation_dir(
        &layout::partition_dir(root, DATASET, PARTITION).expect("dir"),
        1,
    );
    std::fs::remove_dir_all(&gen1).expect("drop generation 1 files");
    let lineage = migration_lineage(root, DATASET, PARTITION).expect("lineage");
    assert_eq!(lineage.unreadable.len(), 1);
    assert_eq!(lineage.is_migrated("krx_openapi"), None);

    assert_eq!(
        committed_periods(root, DATASET, "KR").expect("periods"),
        Vec::<String>::new(),
        "tf=D1 sits between market and period for bars"
    );
}

#[test]
fn committed_periods_lists_year_partitions() {
    let temp = TempRoot::new("price-basis-periods");
    let root = temp.path();
    let rows = with_source(&[bar("005930", DAY, 70_000, 0)], "krx_openapi");
    for partition in ["market=KR/period=2026", "market=KR/period=2025"] {
        commit(
            root,
            partition,
            std::slice::from_ref(&rows),
            0,
            &strings(&["id-scheme:raw"]),
        );
    }
    assert_eq!(
        committed_periods(root, DATASET, "KR").expect("periods"),
        vec![
            "market=KR/period=2025".to_string(),
            "market=KR/period=2026".to_string()
        ]
    );
    assert!(
        committed_periods(root, DATASET, "US")
            .expect("none")
            .is_empty()
    );
}
