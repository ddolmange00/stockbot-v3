//! Golden: the collector's lake gc (`stock_stream::lake_gc`) on temp lakes.
//!
//! The partitions are written by the collector's own writers (`QuoteWriter`,
//! `LakeWriter`), one snapshot generation per commit, exactly as a session
//! writes them. Commit instants are the real clock; "later" is a `now_ns`
//! handed to gc, never a sleep.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use common::TempRoot;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake::{INTRADAY_DEFAULT_BUCKETS, bars_partition_bucketed};
use stock_domain::market::MarketId;
use stock_lake::compaction::{DEFAULT_MIN_GRACE_NS, GcRequest};
use stock_lake::layout;
use stock_lake::reader::{Verify, read_generation, read_manifest_at};
use stock_provider::quote::QuoteQualityKind;
use stock_stream::lake_gc::{
    self, GcMode, M1_RETENTION_SESSIONS, PartitionGc, PinAuthority, Retention, STREAM_DATASETS,
    STREAM_GC_GRACE_NS, StreamPartition,
};
use stock_stream::pipeline::{BARS_DATASET, BarRow, CommitUnit, LakeWriter, SOURCE_ID};
use stock_stream::quotes::{
    QUOTES_DATASET, QuoteCommitUnit, QuoteRow, QuoteWriter, quotes_partition,
};
use stock_stream::tape::TAPE_EXT_DATASET;

const SECOND: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * SECOND;
const DAY_ONE: &str = "2026-09-21";
const DAY_TWO: &str = "2026-09-22";
const RAW: &str = "id-scheme:raw";

/// 09:30 KST of `date` plus `seconds`, as epoch nanoseconds.
fn kst(date: &str, seconds: i64) -> i64 {
    let day = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").expect("date");
    let utc = day
        .and_hms_opt(0, 30, 0)
        .expect("09:30 KST is 00:30 UTC")
        .and_utc();
    utc.timestamp_nanos_opt().expect("in range") + seconds * SECOND
}

fn quote_row(date: &str, second: i64) -> QuoteRow {
    let ts = kst(date, second);
    QuoteRow {
        instrument_id: "005930".to_string(),
        market: "KR".to_string(),
        venue: "KRX".to_string(),
        ts_ns: ts,
        occurred_at_ns: ts,
        bid_price: Some(70_000),
        bid_size: Some(10),
        ask_price: Some(70_100),
        ask_size: Some(20),
        price_scale: Some(0),
        quality: QuoteQualityKind::Normal,
        pit_available_at_ns: ts + 100_000_000,
        ingested_at_ns: ts + 100_000_000,
        source_id: "kis-ws".to_string(),
        revision: 0,
        bid_depth: Some(10),
        ask_depth: Some(20),
        ladder: None,
    }
}

fn bar_row(instrument: &str, ts_ns: i64) -> BarRow {
    BarRow {
        instrument_id: instrument.to_string(),
        market: "KR".to_string(),
        ts_ns,
        open: 70_000,
        high: 70_100,
        low: 69_900,
        close: 70_000,
        price_scale: 0,
        volume: 10,
        turnover: Some(700_000),
        pit_available_at_ns: ts_ns + SECOND,
        quality: "HEALTHY".to_string(),
        source_id: SOURCE_ID.to_string(),
        revision: 0,
        ingested_at_ns: Some(ts_ns + SECOND),
    }
}

/// Commits `count` quote generations of `005930` on `date`; returns the
/// partition.
fn commit_quotes(root: &Path, date: &str, count: i64) -> String {
    let partition = quotes_partition(MarketId::Kr, date, "005930", INTRADAY_DEFAULT_BUCKETS)
        .expect("partition");
    let mut writer = QuoteWriter::new(root, "golden-lake-gc");
    for second in 0..count {
        writer
            .commit(&QuoteCommitUnit {
                partition: partition.clone(),
                rows: vec![quote_row(date, second)],
                source_revisions: vec![RAW.to_string()],
            })
            .expect("quote generation commits");
    }
    partition
}

/// The bucket partition below any of the bars-shaped datasets: the layout's
/// `bars` path, as the collector's writers spell it.
fn bars_partition(instrument: &str, tf: Timeframe, date: &str) -> String {
    let domain =
        bars_partition_bucketed(MarketId::Kr, tf, date, instrument, INTRADAY_DEFAULT_BUCKETS)
            .expect("partition");
    layout::from_domain_partition(BARS_DATASET, &domain).expect("lake partition")
}

/// Commits `count` generations of `instrument`'s bars into `writer`'s
/// dataset at `tf`; returns the partition.
fn commit_bars(
    writer: &mut LakeWriter,
    instrument: &str,
    tf: Timeframe,
    date: &str,
    count: i64,
) -> String {
    let partition = bars_partition(instrument, tf, date);
    let step = if tf == Timeframe::M1 { MINUTE } else { SECOND };
    for index in 0..count {
        writer
            .commit(&CommitUnit {
                partition: partition.clone(),
                rows: vec![bar_row(instrument, kst(date, 0) + index * step)],
                source_revisions: vec![RAW.to_string()],
            })
            .expect("bar generation commits");
    }
    partition
}

fn partition_dir(root: &Path, dataset: &str, partition: &str) -> PathBuf {
    layout::partition_dir(root, dataset, partition).expect("partition dir")
}

/// `gen-*` directories of a partition, by number.
fn generations(root: &Path, dataset: &str, partition: &str) -> Vec<u64> {
    let mut found: Vec<u64> = std::fs::read_dir(partition_dir(root, dataset, partition))
        .expect("partition exists")
        .flatten()
        .filter_map(|entry| {
            entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_prefix("gen-"))
                .and_then(|n| n.parse().ok())
        })
        .collect();
    found.sort_unstable();
    found
}

/// Bytes of the listed generations' directories.
fn bytes_of(root: &Path, dataset: &str, partition: &str, gens: &[u64]) -> u64 {
    let dir = partition_dir(root, dataset, partition);
    gens.iter()
        .map(|g| {
            std::fs::read_dir(layout::generation_dir(&dir, *g))
                .expect("generation dir")
                .flatten()
                .map(|f| f.metadata().expect("meta").len())
                .sum::<u64>()
        })
        .sum()
}

/// Every file below `root` with its size: what a plan must leave as it was.
fn tree(root: &Path) -> BTreeMap<String, u64> {
    fn walk(dir: &Path, base: &Path, out: &mut BTreeMap<String, u64>) {
        for entry in std::fs::read_dir(dir).expect("list").flatten() {
            let path = entry.path();
            if entry.file_type().expect("type").is_dir() {
                walk(&path, base, out);
            } else {
                let rel = path
                    .strip_prefix(base)
                    .expect("below")
                    .display()
                    .to_string();
                out.insert(rel, entry.metadata().expect("meta").len());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn committed_at(root: &Path, dataset: &str, partition: &str, generation: u64) -> i64 {
    read_manifest_at(root, dataset, partition, generation)
        .expect("manifest")
        .committed_at_ns()
}

fn result_of<'a>(
    results: &'a [(StreamPartition, PartitionGc)],
    dataset: &str,
    partition: &str,
) -> &'a PartitionGc {
    &results
        .iter()
        .find(|(part, _)| part.dataset.name == dataset && part.partition == partition)
        .unwrap_or_else(|| panic!("{dataset}/{partition} was visited"))
        .1
}

fn no_cancel() -> AtomicBool {
    AtomicBool::new(false)
}

/// (a) Many commits, then the session's passes: inside the grace the
/// generation a reader resolved before the last commit is still there and
/// reads whole; past it only `CURRENT` is left — of `bars` too: no pin is read
/// (FIX-1025 B5), so no runtime database is needed for it.
#[test]
fn a_session_pass_keeps_current_and_what_a_reader_may_still_hold() {
    let root = TempRoot::new("lake-gc-session");
    let quotes = commit_quotes(root.path(), DAY_ONE, 11);
    // A reader resolves CURRENT = 11; then the writer commits 12.
    let held = layout::read_current(&partition_dir(root.path(), QUOTES_DATASET, &quotes))
        .expect("current")
        .expect("committed");
    assert_eq!(held, 11);
    let mut writer = QuoteWriter::new(root.path(), "golden-lake-gc");
    writer
        .commit(&QuoteCommitUnit {
            partition: quotes.clone(),
            rows: vec![quote_row(DAY_ONE, 11)],
            source_revisions: vec![RAW.to_string()],
        })
        .expect("generation 12");
    let mut bars_writer = LakeWriter::new(root.path(), "golden-lake-gc-bars");
    let bars = commit_bars(&mut bars_writer, "005930", Timeframe::S1, DAY_ONE, 5);
    let last = committed_at(root.path(), QUOTES_DATASET, &quotes, 12);
    let partitions =
        lake_gc::session_partitions(root.path(), MarketId::Kr, DAY_ONE).expect("partitions");
    assert_eq!(partitions.len(), 2, "{partitions:?}");

    // Inside the grace: nothing goes.
    let inside = last + STREAM_GC_GRACE_NS / 2;
    let results = lake_gc::run_pass(
        root.path(),
        &partitions,
        inside,
        &PinAuthority::Absent,
        GcMode::Apply,
        &no_cancel(),
    );
    let outcome = result_of(&results, QUOTES_DATASET, &quotes);
    assert_eq!(outcome.generations, 0, "{outcome:?}");
    assert_eq!(outcome.retained_in_grace, 11);
    let read = read_generation(root.path(), QUOTES_DATASET, &quotes, held, Verify::Sha256)
        .expect("the held generation is still committed");
    assert!(read.quarantined.is_empty(), "{:?}", read.quarantined);
    assert_eq!(read.num_rows(), 11);

    // Past the grace: every superseded generation goes, CURRENT reads whole.
    let expected_bytes = bytes_of(
        root.path(),
        QUOTES_DATASET,
        &quotes,
        &(1..=11).collect::<Vec<_>>(),
    );
    let past = last + STREAM_GC_GRACE_NS + SECOND;
    let results = lake_gc::run_pass(
        root.path(),
        &partitions,
        past,
        &PinAuthority::Absent,
        GcMode::Apply,
        &no_cancel(),
    );
    let outcome = result_of(&results, QUOTES_DATASET, &quotes);
    assert_eq!(outcome.generations, 11, "{outcome:?}");
    assert_eq!(outcome.bytes, expected_bytes);
    assert_eq!(generations(root.path(), QUOTES_DATASET, &quotes), vec![12]);
    assert_eq!(
        manifest_files(root.path(), QUOTES_DATASET, &quotes),
        vec!["gen-0000000012.json"],
        "a collected generation takes its tombstone with it"
    );
    let current =
        stock_lake::reader::read_partition(root.path(), QUOTES_DATASET, &quotes, Verify::Sha256)
            .expect("CURRENT reads");
    assert_eq!((current.generation, current.num_rows()), (12, 12));
    assert!(current.quarantined.is_empty());

    // The bars partition goes by the same grace, with no authority.
    let bars_outcome = result_of(&results, BARS_DATASET, &bars);
    assert_eq!(
        (bars_outcome.generations, bars_outcome.skipped.as_deref()),
        (4, None),
        "{bars_outcome:?}"
    );
    assert_eq!(generations(root.path(), BARS_DATASET, &bars), vec![5]);
}

/// (b) The sweep's dry run changes nothing and counts what an apply removes;
/// (c) the apply removes exactly that set — and the date filter is
/// market-local.
#[test]
fn the_sweep_plans_without_touching_and_applies_exactly_the_plan() {
    let root = TempRoot::new("lake-gc-sweep");
    let day_one = commit_quotes(root.path(), DAY_ONE, 6);
    let day_two = commit_quotes(root.path(), DAY_TWO, 4);
    let mut ext = LakeWriter::for_dataset(
        root.path(),
        "golden-lake-gc-ext",
        TAPE_EXT_DATASET,
        Timeframe::M1,
    );
    let ext_partition = commit_bars(&mut ext, "005930", Timeframe::M1, DAY_ONE, 3);
    let newest = [
        committed_at(root.path(), QUOTES_DATASET, &day_one, 6),
        committed_at(root.path(), QUOTES_DATASET, &day_two, 4),
        committed_at(root.path(), TAPE_EXT_DATASET, &ext_partition, 3),
    ]
    .into_iter()
    .max()
    .expect("three");
    let now = newest + 3_600 * SECOND;

    let partitions = lake_gc::lake_partitions(root.path(), &STREAM_DATASETS, 0, now).expect("list");
    assert_eq!(partitions.len(), 3, "{partitions:?}");
    let before = tree(root.path());
    let plan = lake_gc::run_pass(
        root.path(),
        &partitions,
        now,
        &PinAuthority::Absent,
        GcMode::Plan,
        &no_cancel(),
    );
    assert_eq!(
        tree(root.path()),
        before,
        "the dry run removes nothing, locks nothing"
    );
    let expected = [
        (QUOTES_DATASET, &day_one, (1..=5).collect::<Vec<u64>>()),
        (QUOTES_DATASET, &day_two, vec![1, 2, 3]),
        (TAPE_EXT_DATASET, &ext_partition, vec![1, 2]),
    ];
    for (dataset, partition, gens) in &expected {
        let planned = result_of(&plan, dataset, partition);
        assert_eq!(
            planned.generations,
            gens.len() as u64,
            "{dataset}/{partition}"
        );
        assert_eq!(
            planned.bytes,
            bytes_of(root.path(), dataset, partition, gens)
        );
        assert!(planned.skipped.is_none(), "{planned:?}");
    }
    let totals = lake_gc::totals_by_dataset_market(&plan);
    let quotes_total = &totals[&(QUOTES_DATASET, "KR".to_string())];
    assert_eq!((quotes_total.partitions, quotes_total.generations), (2, 8));

    let applied = lake_gc::run_pass(
        root.path(),
        &partitions,
        now,
        &PinAuthority::Absent,
        GcMode::Apply,
        &no_cancel(),
    );
    for ((part, done), (planned_part, planned)) in applied.iter().zip(plan.iter()) {
        assert_eq!(part, planned_part);
        assert_eq!(
            (done.generations, done.bytes),
            (planned.generations, planned.bytes)
        );
    }
    assert_eq!(generations(root.path(), QUOTES_DATASET, &day_one), vec![6]);
    assert_eq!(generations(root.path(), QUOTES_DATASET, &day_two), vec![4]);
    assert_eq!(
        generations(root.path(), TAPE_EXT_DATASET, &ext_partition),
        vec![3]
    );

    // `--older-than-days 1` at noon KST of day two lists day one only.
    let noon_day_two = kst(DAY_TWO, 2 * 3_600 + 30 * 60);
    let older =
        lake_gc::lake_partitions(root.path(), &STREAM_DATASETS, 1, noon_day_two).expect("list");
    assert!(older.iter().all(|part| part.date == DAY_ONE), "{older:?}");
    assert_eq!(older.len(), 2);
}

/// `_manifests` entries of a partition, sorted.
fn manifest_files(root: &Path, dataset: &str, partition: &str) -> Vec<String> {
    let mut names: Vec<String> =
        std::fs::read_dir(partition_dir(root, dataset, partition).join(layout::MANIFEST_DIR))
            .expect("manifests")
            .flatten()
            .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
            .collect();
    names.sort();
    names
}

/// 2026-10-30: a pass removes each tombstone with its generation's data, so a
/// collected generation leaves no file (it left one per commit for a day:
/// 5,490 in one US `quotes` bucket of 10-29). Tombstones left behind — a
/// crash between a data deletion and its tombstone's removal, a lake written
/// before — are counted at any age by the tombstone pass's dry run without a
/// file touched, go a day later by the passes' own rule (dry run = apply), and
/// the post-session pass over earlier dates removes them and nothing else.
#[test]
fn collected_generations_leave_no_tombstone_and_left_ones_go_a_day_later() {
    let root = TempRoot::new("lake-gc-tombstones");
    let day_one = commit_quotes(root.path(), DAY_ONE, 5);
    let day_two = commit_quotes(root.path(), DAY_TWO, 3);
    let now = committed_at(root.path(), QUOTES_DATASET, &day_two, 3) + 3_600 * SECOND;
    let one_day = lake_gc::TOMBSTONE_PURGE_AGE_NS;

    // Day one's pass: four generations go, and no tombstone stays.
    let first = lake_gc::session_partitions(root.path(), MarketId::Kr, DAY_ONE).expect("list");
    let applied = lake_gc::run_pass(
        root.path(),
        &first,
        now,
        &PinAuthority::Absent,
        GcMode::Apply,
        &no_cancel(),
    );
    let done = result_of(&applied, QUOTES_DATASET, &day_one);
    assert_eq!((done.generations, done.tombstones), (4, 0));
    assert_eq!(
        manifest_files(root.path(), QUOTES_DATASET, &day_one),
        vec!["gen-0000000005.json"]
    );
    assert_eq!(generations(root.path(), QUOTES_DATASET, &day_one), vec![5]);

    // Day two as a lake written before: the lake's own gc, which keeps its
    // tombstones, took generation 1; generation 2 is pinned there and stays.
    let legacy = stock_lake::compaction::gc(&GcRequest {
        root: root.path(),
        dataset: QUOTES_DATASET,
        partition: &day_two,
        grace_ns: STREAM_GC_GRACE_NS,
        min_grace_ns: DEFAULT_MIN_GRACE_NS,
        quarantine_grace_ns: i64::MAX,
        now_ns: now,
        pinned: &[2],
    })
    .expect("gc as before");
    assert_eq!(legacy.collected, vec![1]);
    assert_eq!(
        manifest_files(root.path(), QUOTES_DATASET, &day_two),
        vec![
            "gen-0000000001.json.tombstone",
            "gen-0000000002.json",
            "gen-0000000003.json"
        ]
    );

    // The tombstone pass at any age counts it, touching nothing; the passes'
    // own rule does not yet.
    let second = lake_gc::session_partitions(root.path(), MarketId::Kr, DAY_TWO).expect("list");
    let before = tree(root.path());
    let any_age = lake_gc::tombstone_pass(root.path(), &second, now, 0, GcMode::Plan, &no_cancel());
    let counted = result_of(&any_age, QUOTES_DATASET, &day_two);
    assert_eq!((counted.generations, counted.tombstones), (0, 1));
    assert!(counted.tombstone_bytes > 0);
    let young = lake_gc::tombstone_pass(
        root.path(),
        &second,
        now,
        one_day,
        GcMode::Plan,
        &no_cancel(),
    );
    assert_eq!(result_of(&young, QUOTES_DATASET, &day_two).tombstones, 0);
    assert_eq!(tree(root.path()), before, "counting removes nothing");

    // A day later: a pass's dry run reports it (and the pinned generation it
    // would now collect, since a session pass reads no pin).
    let later = now + one_day + SECOND;
    let plan = lake_gc::run_pass(
        root.path(),
        &second,
        later,
        &PinAuthority::Absent,
        GcMode::Plan,
        &no_cancel(),
    );
    assert_eq!(tree(root.path()), before);
    let planned = result_of(&plan, QUOTES_DATASET, &day_two);
    assert_eq!((planned.generations, planned.tombstones), (1, 1));
    assert_eq!(planned.tombstone_bytes, counted.tombstone_bytes);

    // The post-session pass of a later date purges the earlier dates'
    // tombstones and collects nothing.
    let earlier =
        lake_gc::partitions_before(root.path(), MarketId::Kr, "2026-09-23").expect("list");
    assert_eq!(earlier.len(), 2, "{earlier:?}");
    let purged = lake_gc::purge_pass(root.path(), &earlier, later, &no_cancel());
    let done = result_of(&purged, QUOTES_DATASET, &day_two);
    assert_eq!(
        (done.generations, done.tombstones, done.tombstone_bytes),
        (0, 1, planned.tombstone_bytes)
    );
    assert_eq!(result_of(&purged, QUOTES_DATASET, &day_one).tombstones, 0);
    assert_eq!(
        manifest_files(root.path(), QUOTES_DATASET, &day_two),
        vec!["gen-0000000002.json", "gen-0000000003.json"]
    );
    assert_eq!(
        generations(root.path(), QUOTES_DATASET, &day_two),
        vec![2, 3],
        "the superseded generation is untouched by a tombstone pass"
    );
}

/// `bars_rest_coverage` is a collector dataset (2026-10-30: none of its
/// generations had been collected since 10-20): a session pass takes its
/// superseded generations by the same grace, `CURRENT` reads whole with every
/// statement, and it is kept as long as the `bars_rest` minutes it vouches
/// for.
#[test]
fn rest_coverage_is_collected_and_kept_as_long_as_its_minutes() {
    use stock_stream::rest_coverage::{
        BARS_REST_COVERAGE_DATASET, RestCoverage, RestCoverageUnit, RestCoverageWriter,
        read_committed_rest_coverage, rest_coverage_partition,
    };
    assert_eq!(
        lake_gc::stream_dataset(BARS_REST_COVERAGE_DATASET)
            .map(|dataset| (dataset.timeframe, dataset.retention)),
        lake_gc::stream_dataset(stock_stream::tape::TAPE_DATASET)
            .map(|dataset| (dataset.timeframe, dataset.retention)),
    );
    assert_eq!(
        lake_gc::stream_dataset(BARS_REST_COVERAGE_DATASET).map(|dataset| dataset.retention),
        Some(Retention::Sessions(M1_RETENTION_SESSIONS))
    );

    let root = TempRoot::new("lake-gc-rest-coverage");
    let partition =
        rest_coverage_partition(MarketId::Kr, DAY_ONE, "005930", INTRADAY_DEFAULT_BUCKETS)
            .expect("partition");
    let mut writer = RestCoverageWriter::new(root.path(), "golden-lake-gc-coverage");
    for minute in 1..=4 {
        let through = kst(DAY_ONE, 0) + minute * MINUTE;
        writer
            .commit(&RestCoverageUnit {
                partition: partition.clone(),
                statements: vec![RestCoverage {
                    instrument_id: "005930".to_string(),
                    market: "KR".to_string(),
                    through_end_ns: through,
                    received_ns: through + 2 * SECOND,
                }],
            })
            .expect("coverage generation commits");
    }
    let past = committed_at(root.path(), BARS_REST_COVERAGE_DATASET, &partition, 4)
        + STREAM_GC_GRACE_NS
        + SECOND;
    let partitions =
        lake_gc::session_partitions(root.path(), MarketId::Kr, DAY_ONE).expect("partitions");
    assert_eq!(partitions.len(), 1, "{partitions:?}");
    let results = lake_gc::run_pass(
        root.path(),
        &partitions,
        past,
        &PinAuthority::Absent,
        GcMode::Apply,
        &no_cancel(),
    );
    let outcome = result_of(&results, BARS_REST_COVERAGE_DATASET, &partition);
    assert_eq!(
        (outcome.generations, outcome.skipped.as_deref()),
        (3, None),
        "{outcome:?}"
    );
    assert_eq!(
        generations(root.path(), BARS_REST_COVERAGE_DATASET, &partition),
        vec![4]
    );
    assert_eq!(
        manifest_files(root.path(), BARS_REST_COVERAGE_DATASET, &partition),
        vec!["gen-0000000004.json"]
    );
    let (generation, rows) = read_committed_rest_coverage(root.path(), &partition)
        .expect("reads")
        .expect("committed");
    assert_eq!(generation, 4);
    assert_eq!(
        rows.iter().map(|row| row.revision).collect::<Vec<_>>(),
        [0, 1, 2, 3],
        "the snapshot holds every statement"
    );
}

/// The dated directories below `dataset`'s KR `tf=` directory, sorted.
fn dates_of(root: &Path, dataset: &str, tf: &str) -> Vec<String> {
    let dir = root
        .join(dataset)
        .join("market=KR")
        .join(format!("tf={tf}"));
    let mut dates: Vec<String> = std::fs::read_dir(&dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
                .filter_map(|name| name.strip_prefix("date=").map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    dates.sort();
    dates
}

/// FIX-1025 B11 (D3): at a session's pass the S1 datasets keep that session's
/// date only and the collector's M1 datasets the newest
/// [`M1_RETENTION_SESSIONS`] dates; a later date is never touched. The dry run
/// counts exactly what the apply removes and removes nothing; the kept
/// partitions read whole.
#[test]
fn retention_keeps_the_session_for_s1_and_the_newest_sessions_for_m1() {
    let root = TempRoot::new("lake-gc-retention");
    let dates = [
        "2026-09-10",
        "2026-09-11",
        "2026-09-14",
        "2026-09-15",
        "2026-09-16",
        "2026-09-17",
        "2026-09-18",
    ];
    let session = "2026-09-17";
    let later = "2026-09-18";
    let mut ext = LakeWriter::for_dataset(
        root.path(),
        "golden-lake-gc-ext",
        TAPE_EXT_DATASET,
        Timeframe::M1,
    );
    let mut quotes = BTreeMap::new();
    let mut minutes = BTreeMap::new();
    for date in dates {
        quotes.insert(date, commit_quotes(root.path(), date, 2));
        minutes.insert(
            date,
            commit_bars(&mut ext, "005930", Timeframe::M1, date, 2),
        );
    }

    let before = tree(root.path());
    let plan = lake_gc::retention_pass(
        root.path(),
        MarketId::Kr,
        session,
        GcMode::Plan,
        &no_cancel(),
    );
    assert_eq!(tree(root.path()), before, "a plan removes nothing");
    let planned = |dataset: &str| -> Vec<(String, u64)> {
        plan.iter()
            .filter(|drop| drop.dataset.name == dataset)
            .map(|drop| (drop.date.clone(), drop.partitions))
            .collect()
    };
    let earlier: Vec<(String, u64)> = dates
        .iter()
        .filter(|date| **date < session)
        .map(|date| ((*date).to_string(), 1))
        .collect();
    assert_eq!(
        planned(QUOTES_DATASET),
        earlier,
        "quotes: every earlier date"
    );
    let up_to_session = dates.iter().filter(|date| **date <= session).count();
    let dropped_m1: Vec<(String, u64)> = dates[..up_to_session - M1_RETENTION_SESSIONS]
        .iter()
        .map(|date| ((*date).to_string(), 1))
        .collect();
    assert_eq!(
        planned(TAPE_EXT_DATASET),
        dropped_m1,
        "M1: past the newest five"
    );
    let planned_bytes: u64 = plan.iter().map(|drop| drop.bytes).sum();
    assert!(planned_bytes > 0);

    let applied = lake_gc::retention_pass(
        root.path(),
        MarketId::Kr,
        session,
        GcMode::Apply,
        &no_cancel(),
    );
    assert!(
        applied.iter().all(|drop| drop.skipped.is_none()),
        "{applied:?}"
    );
    assert_eq!(
        applied.iter().map(|drop| drop.bytes).sum::<u64>(),
        planned_bytes,
        "the apply removes what the plan counted"
    );
    assert_eq!(
        dates_of(root.path(), QUOTES_DATASET, "S1"),
        [session, later]
    );
    let kept_m1: Vec<&str> = dates[up_to_session - M1_RETENTION_SESSIONS..].to_vec();
    assert_eq!(dates_of(root.path(), TAPE_EXT_DATASET, "M1"), kept_m1);
    for date in [session, later] {
        let read = stock_lake::reader::read_partition(
            root.path(),
            QUOTES_DATASET,
            &quotes[date],
            Verify::Sha256,
        )
        .expect("a kept partition reads");
        assert_eq!(read.num_rows(), 2);
    }
    let read = stock_lake::reader::read_partition(
        root.path(),
        TAPE_EXT_DATASET,
        &minutes[dates[up_to_session - M1_RETENTION_SESSIONS]],
        Verify::Sha256,
    )
    .expect("the oldest kept minute partition reads");
    assert_eq!(read.num_rows(), 2);

    // The S1 class holds the opening call's estimates too (FIX-1025 D4).
    assert_eq!(
        lake_gc::stream_dataset("open_auction")
            .map(|dataset| (dataset.timeframe, dataset.retention)),
        Some(("S1", Retention::Session))
    );

    // A second pass at the same session has nothing left to remove.
    let again = lake_gc::retention_pass(
        root.path(),
        MarketId::Kr,
        session,
        GcMode::Apply,
        &no_cancel(),
    );
    assert!(again.is_empty(), "{again:?}");
}

/// A partition whose lock is held is not removed: its date is skipped with
/// the reason, the partition stays whole, and the next pass removes it once
/// the lock is gone.
#[test]
fn retention_skips_a_locked_partition_and_takes_it_at_the_next_pass() {
    let root = TempRoot::new("lake-gc-retention-locked");
    let old = commit_quotes(root.path(), DAY_ONE, 2);
    commit_quotes(root.path(), DAY_TWO, 1);
    let dir = partition_dir(root.path(), QUOTES_DATASET, &old);
    let held = stock_lake::PartitionLock::acquire(&dir, "golden-holder", Duration::from_secs(1))
        .expect("the lock is free");
    let skipped = lake_gc::retention_pass(
        root.path(),
        MarketId::Kr,
        DAY_TWO,
        GcMode::Apply,
        &no_cancel(),
    );
    let [only] = skipped.as_slice() else {
        panic!("one date: {skipped:?}")
    };
    assert_eq!((only.date.as_str(), only.partitions), (DAY_ONE, 0));
    assert!(
        only.skipped
            .as_deref()
            .is_some_and(|reason| reason.contains("partition locked")),
        "{only:?}"
    );
    assert_eq!(generations(root.path(), QUOTES_DATASET, &old), vec![1, 2]);

    held.release().expect("released");
    let taken = lake_gc::retention_pass(
        root.path(),
        MarketId::Kr,
        DAY_TWO,
        GcMode::Apply,
        &no_cancel(),
    );
    assert!(
        taken
            .iter()
            .all(|drop| drop.skipped.is_none() && drop.partitions == 1),
        "{taken:?}"
    );
    assert_eq!(dates_of(root.path(), QUOTES_DATASET, "S1"), [DAY_TWO]);
}
