//! Golden: the migrated-history seam is read from generation lineage (DAT-13).

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use arrow::array::{ArrayRef, RecordBatch, StringArray};
use common::{BarRow, TempRoot, bar, bars_batch};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::compaction::{DEFAULT_MIN_GRACE_NS, GcRequest, gc, gc_deferred};
use stock_lake::layout;
use stock_lake::price_basis::{
    committed_periods, is_migration_generation, lineage_generations, migration_lineage,
};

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

// ── carried raw rows, gc retention, a collected migration generation ───────

const RAW: &str = "kis_overseas_dailyprice";
const LEDGER: &str = "yfinance_adjusted_history";
const CHART: &str = "kis_us_daily_history";
const COVERAGE: &str = "coverage:D1:2026-09-01:kis_overseas_dailyprice:all";
const LEDGER_LINEAGE: &str = "legacy-chart-series:us_market_ohlcv_history:2026-09:0123456789abcdef";
const CHART_LINEAGE: &str = "legacy-chart-series:bars_us_chart";

/// A partition whose raw prints were committed **before** two migration
/// generations that carry them:
///
/// 1. raw prints `RAW` — an ingest generation;
/// 2. + the ledger history `LEDGER` — migration (adds only `LEDGER_LINEAGE`);
/// 3. + the chart series `CHART` — migration (adds only `CHART_LINEAGE`);
/// 4. + a later raw print — ingest;
/// 5. + another raw print — ingest (`CURRENT`).
fn carried_lake(root: &Path) {
    let raw = with_source(
        &[
            bar("AAA", 10 * DAY, 100_000, 0),
            bar("ZZZ", 10 * DAY, 50_000, 0),
        ],
        RAW,
    );
    let ledger = with_source(
        &[bar("AAA", DAY, 90_000, 0), bar("BBB", DAY, 40_000, 0)],
        LEDGER,
    );
    let chart = with_source(&[bar("CCC", 2 * DAY, 30_000, 0)], CHART);
    let later = with_source(&[bar("AAA", 11 * DAY, 101_000, 0)], RAW);
    let last = with_source(&[bar("AAA", 12 * DAY, 102_000, 0)], RAW);

    let mut lineage = strings(&["id-scheme:raw", COVERAGE]);
    commit(root, PARTITION, std::slice::from_ref(&raw), 0, &lineage);
    lineage.push(LEDGER_LINEAGE.to_string());
    commit(root, PARTITION, &[raw.clone(), ledger.clone()], 1, &lineage);
    lineage.push(CHART_LINEAGE.to_string());
    commit(
        root,
        PARTITION,
        &[raw.clone(), ledger.clone(), chart.clone()],
        2,
        &lineage,
    );
    lineage.push("coverage:D1:2026-09-11:kis_overseas_dailyprice:all".to_string());
    commit(
        root,
        PARTITION,
        &[raw.clone(), ledger.clone(), chart.clone(), later.clone()],
        3,
        &lineage,
    );
    lineage.push("coverage:D1:2026-09-12:kis_overseas_dailyprice:all".to_string());
    commit(
        root,
        PARTITION,
        &[raw, ledger, chart, later, last],
        4,
        &lineage,
    );
}

fn sources(values: &[&str]) -> BTreeSet<String> {
    values.iter().map(|v| (*v).to_string()).collect()
}

fn gc_request(root: &Path) -> GcRequest<'_> {
    GcRequest {
        root,
        dataset: DATASET,
        partition: PARTITION,
        grace_ns: DEFAULT_MIN_GRACE_NS,
        min_grace_ns: DEFAULT_MIN_GRACE_NS,
        quarantine_grace_ns: i64::MAX,
        // Every generation is far past its grace window.
        now_ns: i64::MAX - 1,
        pinned: &[],
    }
}

/// What gc without the lineage rule did to a generation: manifest renamed to
/// a tombstone, then its data deleted.
fn collect_by_hand(root: &Path, generation: u64) {
    let dir = layout::partition_dir(root, DATASET, PARTITION).expect("dir");
    std::fs::rename(
        layout::manifest_path(&dir, generation),
        layout::tombstone_path(&dir, generation),
    )
    .expect("tombstone");
    std::fs::remove_dir_all(layout::generation_dir(&dir, generation)).expect("drop data");
}

fn unreadable_at(lineage: &stock_lake::price_basis::MigrationLineage) -> Vec<u64> {
    lineage.unreadable.iter().map(|(g, _)| *g).collect()
}

#[test]
fn raw_rows_a_migration_generation_carries_stay_raw() {
    let temp = TempRoot::new("price-basis-carried");
    let root = temp.path();
    carried_lake(root);

    let lineage = migration_lineage(root, DATASET, PARTITION).expect("lineage");
    assert_eq!(lineage.current, 5);
    assert_eq!(lineage.migration_generations, vec![2, 3]);
    assert_eq!(
        lineage.migrated_sources,
        sources(&[CHART, LEDGER]),
        "only what each migration generation introduced — not the prints it carried"
    );
    assert!(lineage.unreadable.is_empty(), "{:?}", lineage.unreadable);
    assert_eq!(lineage.is_migrated(RAW), Some(false));
    assert_eq!(lineage.is_migrated(LEDGER), Some(true));
    assert_eq!(lineage.is_migrated(CHART), Some(true));
}

#[test]
fn gc_never_collects_a_migration_generation_or_the_one_before_it() {
    let temp = TempRoot::new("price-basis-gc");
    let root = temp.path();
    carried_lake(root);
    let before = migration_lineage(root, DATASET, PARTITION).expect("lineage");

    let deferred = gc_deferred(&gc_request(root)).expect("gc_deferred");
    assert_eq!(deferred.report().retained_lineage, vec![1, 2, 3]);
    assert_eq!(deferred.tombstoned(), &[4]);
    let report = deferred.finish().expect("finish");
    assert_eq!(report.collected, vec![4]);

    let report = gc(&gc_request(root)).expect("gc");
    assert_eq!(report.retained_lineage, vec![1, 2, 3]);
    assert!(report.collected.is_empty());

    let after = migration_lineage(root, DATASET, PARTITION).expect("lineage");
    assert_eq!(after, before, "the lake gc maintains reads the same basis");
    assert_eq!(after.is_migrated(RAW), Some(false));
    assert_eq!(after.is_migrated(LEDGER), Some(true));
}

#[test]
fn a_collected_migration_generation_reads_unknown_not_raw() {
    // The migration generation itself is gone. Generation 3 (the next
    // migration) has no predecessor to be told apart from any more, so both
    // legacy entries are unexplained there.
    let temp = TempRoot::new("price-basis-collected");
    let root = temp.path();
    carried_lake(root);
    collect_by_hand(root, 2);
    let lineage = migration_lineage(root, DATASET, PARTITION).expect("lineage");
    assert!(lineage.migration_generations.is_empty());
    assert!(lineage.migrated_sources.is_empty());
    assert_eq!(unreadable_at(&lineage), vec![3], "{:?}", lineage.unreadable);
    assert!(lineage.unreadable[0].1.contains("2 legacy lineage entries"));
    assert!(
        lineage.unreadable[0]
            .1
            .contains("generation 2 has no manifest")
    );
    assert_eq!(lineage.is_migrated(LEDGER), None, "unknown, never raw");
    assert_eq!(lineage.is_migrated(CHART), None);
    assert_eq!(lineage.is_migrated(RAW), None);

    // The generation before it is gone: what it introduced cannot be told.
    let temp = TempRoot::new("price-basis-collected-prior");
    let root = temp.path();
    carried_lake(root);
    collect_by_hand(root, 1);
    let lineage = migration_lineage(root, DATASET, PARTITION).expect("lineage");
    assert_eq!(lineage.migration_generations, vec![3]);
    assert_eq!(lineage.migrated_sources, sources(&[CHART]));
    assert_eq!(unreadable_at(&lineage), vec![2], "{:?}", lineage.unreadable);
    assert_eq!(
        lineage.is_migrated(RAW),
        None,
        "not migrated just because nothing before generation 2 is left"
    );
    assert_eq!(lineage.is_migrated(LEDGER), None);

    // The predecessor's manifest is there but its files are not.
    let temp = TempRoot::new("price-basis-prior-files");
    let root = temp.path();
    carried_lake(root);
    let dir = layout::partition_dir(root, DATASET, PARTITION).expect("dir");
    std::fs::remove_dir_all(layout::generation_dir(&dir, 1)).expect("drop data");
    let lineage = migration_lineage(root, DATASET, PARTITION).expect("lineage");
    assert_eq!(lineage.migration_generations, vec![2, 3]);
    assert_eq!(lineage.migrated_sources, sources(&[CHART]));
    assert_eq!(unreadable_at(&lineage), vec![2], "{:?}", lineage.unreadable);
    assert!(lineage.unreadable[0].1.contains("predecessor generation 1"));
    assert_eq!(lineage.is_migrated(RAW), None);
}

#[test]
fn a_legacy_entry_added_beside_ingest_lineage_is_unknown() {
    let temp = TempRoot::new("price-basis-mixed");
    let root = temp.path();
    let raw = with_source(&[bar("AAA", 10 * DAY, 100_000, 0)], RAW);
    let ledger = with_source(&[bar("AAA", DAY, 90_000, 0)], LEDGER);
    let mut lineage = strings(&["id-scheme:raw", COVERAGE]);
    commit(root, PARTITION, std::slice::from_ref(&raw), 0, &lineage);
    lineage.push(LEDGER_LINEAGE.to_string());
    lineage.push("coverage:D1:2026-09-11:kis_overseas_dailyprice:all".to_string());
    commit(root, PARTITION, &[raw, ledger], 1, &lineage);

    let lineage = migration_lineage(root, DATASET, PARTITION).expect("lineage");
    assert!(lineage.migration_generations.is_empty());
    assert_eq!(unreadable_at(&lineage), vec![2], "{:?}", lineage.unreadable);
    assert_eq!(lineage.is_migrated(LEDGER), None);
    assert_eq!(lineage.is_migrated(RAW), None);
}

#[test]
fn lineage_generations_keep_what_the_reader_needs() {
    let raw = strings(&["id-scheme:raw", COVERAGE]);
    let mut migration = raw.clone();
    migration.push(LEDGER_LINEAGE.to_string());
    let mut ingest = migration.clone();
    ingest.push("coverage:D1:x".to_string());
    let map = |entries: &[(u64, Option<&Vec<String>>)]| -> BTreeMap<u64, Option<Vec<String>>> {
        entries.iter().map(|(g, e)| (*g, e.cloned())).collect()
    };
    let keep = |generations: &[u64]| -> BTreeSet<u64> { generations.iter().copied().collect() };

    let all = map(&[
        (1, Some(&raw)),
        (2, Some(&migration)),
        (3, Some(&ingest)),
        (4, Some(&ingest)),
    ]);
    assert_eq!(lineage_generations(&all), keep(&[1, 2]));

    // A first generation that is a migration has no predecessor to keep.
    let imported = strings(&["id-scheme:raw", LEDGER_LINEAGE]);
    let mut imported_then = imported.clone();
    imported_then.push(COVERAGE.to_string());
    let first = map(&[(1, Some(&imported)), (2, Some(&imported_then))]);
    assert_eq!(lineage_generations(&first), keep(&[1]));

    // After a gap: a generation holding a legacy entry the nearest earlier one
    // does not might be the migration commit — kept; one that only carries
    // known entries is not.
    let gap_new = map(&[(1, Some(&raw)), (3, Some(&ingest)), (4, Some(&ingest))]);
    assert_eq!(lineage_generations(&gap_new), keep(&[3]));
    let gap_known = map(&[
        (2, Some(&migration)),
        (4, Some(&ingest)),
        (5, Some(&ingest)),
    ]);
    assert_eq!(lineage_generations(&gap_known), keep(&[2]));

    // An unreadable manifest is never a predecessor.
    let corrupt = map(&[(1, None), (2, Some(&migration)), (3, Some(&ingest))]);
    assert_eq!(lineage_generations(&corrupt), keep(&[2]));
}

// ── a walk continued after the partition moved ──────────────────────────────

/// Every commit (and every change gc or a lost file makes) followed by the kept
/// walk continued and by a fresh walk: the two read the same lineage — across
/// migration generations (one right after a resume point, so its predecessor's
/// rows come from the walk's own carry), a legacy entry added beside ingest
/// lineage, a generation tombstoned after it was walked, a manifest lost after
/// it was walked, a migration after a gap, and a `CURRENT` that went back.
#[test]
fn a_continued_walk_reads_what_a_fresh_walk_reads() {
    use stock_lake::price_basis::LineageWalk;

    let temp = TempRoot::new("price-basis-continued");
    let root = temp.path();
    let dir = layout::partition_dir(root, DATASET, PARTITION).expect("dir");
    let check = |walk: LineageWalk, what: &str| -> LineageWalk {
        let continued = walk.resume(root, DATASET, PARTITION).expect("continue");
        let fresh = migration_lineage(root, DATASET, PARTITION).expect("fresh walk");
        assert_eq!(continued.lineage(), &fresh, "{what}");
        assert_eq!(continued.walked(), fresh.current, "{what}");
        // Continued again with nothing moved: the same, nothing read.
        let again = continued
            .clone()
            .resume(root, DATASET, PARTITION)
            .expect("again");
        assert_eq!(again.lineage(), &fresh, "{what} (again)");
        continued
    };

    let raw = with_source(
        &[
            bar("AAA", 10 * DAY, 100_000, 0),
            bar("ZZZ", 10 * DAY, 50_000, 0),
        ],
        RAW,
    );
    let ledger = with_source(
        &[bar("AAA", DAY, 90_000, 0), bar("BBB", DAY, 40_000, 0)],
        LEDGER,
    );
    let chart = with_source(&[bar("CCC", 2 * DAY, 30_000, 0)], CHART);
    let later = with_source(&[bar("AAA", 11 * DAY, 101_000, 0)], RAW);
    let last = with_source(&[bar("AAA", 12 * DAY, 102_000, 0)], RAW);
    let extra = with_source(&[bar("DDD", 3 * DAY, 20_000, 0)], "provider_extra_history");

    let mut lineage = strings(&["id-scheme:raw", COVERAGE]);
    let mut batches = vec![raw];
    commit(root, PARTITION, &batches, 0, &lineage);
    let walk = check(LineageWalk::new(), "1: raw prints");
    assert_eq!(walk.walked(), 1);

    // 2: a migration generation — the walk stops on it.
    lineage.push(LEDGER_LINEAGE.to_string());
    batches.push(ledger);
    commit(root, PARTITION, &batches, 1, &lineage);
    let walk = check(walk, "2: migration");
    assert_eq!(walk.lineage().migration_generations, vec![2]);

    // 3: a migration right after the resume point.
    lineage.push(CHART_LINEAGE.to_string());
    batches.push(chart);
    commit(root, PARTITION, &batches, 2, &lineage);
    let walk = check(walk, "3: migration after a migration");
    assert_eq!(walk.lineage().migration_generations, vec![2, 3]);
    assert_eq!(walk.lineage().migrated_sources, sources(&[CHART, LEDGER]));

    // 4, 5: two ingest generations at once.
    lineage.push("coverage:D1:2026-09-11:kis_overseas_dailyprice:all".to_string());
    batches.push(later);
    commit(root, PARTITION, &batches, 3, &lineage);
    lineage.push("coverage:D1:2026-09-12:kis_overseas_dailyprice:all".to_string());
    batches.push(last);
    commit(root, PARTITION, &batches, 4, &lineage);
    let walk = check(walk, "4-5: ingest");

    // 6: a legacy entry beside ingest lineage — unexplained.
    let mut mixed = lineage.clone();
    mixed.push("legacy-chart-series:bars_mixed".to_string());
    mixed.push("coverage:D1:2026-09-13:kis_overseas_dailyprice:all".to_string());
    commit(root, PARTITION, &batches, 5, &mixed);
    let walk = check(walk, "6: legacy beside ingest");
    assert_eq!(unreadable_at(walk.lineage()), vec![6]);

    // gc (by hand, without the lineage rule) tombstones generation 4 after it
    // was walked: the walk sees it went and reads from generation 1 again.
    collect_by_hand(root, 4);
    let walk = check(walk, "4 tombstoned after it was walked");
    assert_eq!(unreadable_at(walk.lineage()), vec![6]);

    // 7: an ingest generation after the gap.
    commit(root, PARTITION, &batches, 6, &mixed);
    let walk = check(walk, "7: after a tombstone");

    // Generation 5's manifest lost after it was walked: generation 6's
    // unexplained entry now has no predecessor to be told by.
    std::fs::remove_file(layout::manifest_path(&dir, 5)).expect("lose manifest 5");
    let walk = check(walk, "5 lost after it was walked");
    assert!(
        walk.lineage().unreadable[0]
            .1
            .contains("generation 5 has no manifest"),
        "{:?}",
        walk.lineage().unreadable
    );

    // 8: a migration after the losses — its predecessor (7) is read from disk.
    let mut migrated = mixed.clone();
    migrated.push("legacy-chart-series:bars_extra".to_string());
    batches.push(extra);
    commit(root, PARTITION, &batches, 7, &migrated);
    let walk = check(walk, "8: migration after a gap");
    assert!(walk.lineage().migration_generations.contains(&8));
    assert!(
        walk.lineage()
            .migrated_sources
            .contains("provider_extra_history")
    );

    // 9: ingest on top, then CURRENT set back below the walk.
    let mut ingest = migrated.clone();
    ingest.push("coverage:D1:2026-09-14:kis_overseas_dailyprice:all".to_string());
    commit(root, PARTITION, &batches, 8, &ingest);
    let walk = check(walk, "9: ingest");
    std::fs::write(layout::current_path(&dir), b"3").expect("CURRENT back to 3");
    let walk = check(walk, "CURRENT below the walk");
    assert_eq!(walk.walked(), 3);
}
