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

use common::TempRoot;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake::{INTRADAY_DEFAULT_BUCKETS, bars_partition_bucketed};
use stock_domain::market::MarketId;
use stock_domain::sqlite::research;
use stock_domain::sqlite::{self, WriterId};
use stock_lake::layout;
use stock_lake::reader::{Verify, read_generation, read_manifest_at};
use stock_provider::quote::QuoteQualityKind;
use stock_runtime::TrialSpec;
use stock_runtime::lake_pins::{self, LakeGenerationRef};
use stock_stream::lake_gc::{
    self, GcMode, PartitionGc, PinAuthority, STREAM_DATASETS, STREAM_GC_GRACE_NS, StreamPartition,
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
const FIXTURE: &str = include_str!("../../stock-runtime/tests/fixtures/lake_pin_evidence.json");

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
/// reads whole; past it only `CURRENT` is left. The trial-pinned `bars`
/// partition is not touched without a pin authority.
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
    let current =
        stock_lake::reader::read_partition(root.path(), QUOTES_DATASET, &quotes, Verify::Sha256)
            .expect("CURRENT reads");
    assert_eq!((current.generation, current.num_rows()), (12, 12));
    assert!(current.quarantined.is_empty());

    // The bars partition is the pin authority's: without one it is left whole.
    let bars_outcome = result_of(&results, BARS_DATASET, &bars);
    assert_eq!(bars_outcome.generations, 0);
    assert!(
        bars_outcome
            .skipped
            .as_deref()
            .is_some_and(|reason| reason.starts_with("no pin authority")),
        "{bars_outcome:?}"
    );
    assert_eq!(
        generations(root.path(), BARS_DATASET, &bars),
        vec![1, 2, 3, 4, 5]
    );
}

/// A scratch `runtime.sqlite` holding one registered trial that read
/// `generation` of `bars/partition`. Removed on drop.
struct Authority(PathBuf);

impl Authority {
    fn new(root: &Path, partition: &str, generation: u64) -> Authority {
        let path = root.join("runtime.sqlite");
        let mut writer = sqlite::open_with_wal(
            &path,
            WriterId::StockRuntime,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
            sqlite::durability_for(WriterId::StockRuntime),
        )
        .expect("runtime ddl applies");
        let reference = LakeGenerationRef::new(BARS_DATASET, partition, generation)
            .and_then(|r| r.generation_id())
            .expect("lake address");
        let mut body: serde_json::Value = serde_json::from_str(FIXTURE).expect("fixture");
        body["trials"][0]["trial_id"] = serde_json::json!("golden-lake-gc");
        body["trials"][0]["data_generations"] = serde_json::json!([reference]);
        let spec: TrialSpec =
            serde_json::from_value(body["trials"][0].clone()).expect("trial spec");
        let row = lake_pins::trial_row(&spec, 1_700_000_000_000_000_000).expect("trial row");
        writer
            .write_transaction(|tx| research::record_trial(tx, &row))
            .expect("trial registered");
        writer.release_lease().expect("lease released");
        Authority(path)
    }
}

/// Trial pins hold `bars` generations through gc, plan and apply alike; a
/// `bars` partition the authority has no entry for is skipped — and the plan
/// says what that holds back.
#[test]
fn trial_pins_hold_bars_generations_and_an_unknown_partition_is_skipped() {
    let root = TempRoot::new("lake-gc-pins");
    let lake = root.path().join("lake");
    std::fs::create_dir_all(&lake).expect("lake dir");
    let mut writer = LakeWriter::new(&lake, "golden-lake-gc-bars");
    let pinned = commit_bars(&mut writer, "005930", Timeframe::S1, DAY_ONE, 5);
    // Another instrument whose S1 partition is another bucket.
    let other_instrument = ["000660", "035420", "051910", "068270", "105560", "207940"]
        .into_iter()
        .find(|id| bars_partition(id, Timeframe::S1, DAY_ONE) != pinned)
        .expect("an instrument in another bucket");
    let unknown = commit_bars(&mut writer, other_instrument, Timeframe::S1, DAY_ONE, 5);
    let authority = Authority::new(root.path(), &pinned, 2);
    let pins = PinAuthority::Runtime(authority.0.clone());
    let now = committed_at(&lake, BARS_DATASET, &pinned, 5).max(committed_at(
        &lake,
        BARS_DATASET,
        &unknown,
        5,
    )) + 3_600 * SECOND;
    let partitions = lake_gc::session_partitions(&lake, MarketId::Kr, DAY_ONE).expect("partitions");

    let before = tree(&lake);
    let plan = lake_gc::run_pass(&lake, &partitions, now, &pins, GcMode::Plan, &no_cancel());
    assert_eq!(tree(&lake), before, "a plan changes nothing");
    let planned = result_of(&plan, BARS_DATASET, &pinned);
    assert_eq!(
        (planned.generations, planned.retained_pinned),
        (3, 1),
        "{planned:?}"
    );
    let blocked = result_of(&plan, BARS_DATASET, &unknown);
    assert_eq!(blocked.generations, 0);
    assert_eq!(blocked.blocked_generations, 4, "{blocked:?}");
    assert!(
        blocked
            .skipped
            .as_deref()
            .is_some_and(|r| r.starts_with("no pin entry"))
    );

    let applied = lake_gc::run_pass(&lake, &partitions, now, &pins, GcMode::Apply, &no_cancel());
    let done = result_of(&applied, BARS_DATASET, &pinned);
    assert_eq!(
        (done.generations, done.bytes),
        (planned.generations, planned.bytes)
    );
    assert_eq!(generations(&lake, BARS_DATASET, &pinned), vec![2, 5]);
    let read =
        read_generation(&lake, BARS_DATASET, &pinned, 2, Verify::Sha256).expect("pinned reads");
    assert!(read.quarantined.is_empty());
    assert_eq!(
        generations(&lake, BARS_DATASET, &unknown),
        vec![1, 2, 3, 4, 5]
    );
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

/// The tombstones a pass leaves are purged by a later one once they are a
/// day old — reported by the dry run, removed exactly by the apply — and the
/// collector's tombstone-only pass over earlier dates removes tombstones and
/// nothing else.
#[test]
fn tombstones_go_a_day_later_and_the_earlier_dates_pass_touches_nothing_else() {
    let root = TempRoot::new("lake-gc-tombstones");
    let day_one = commit_quotes(root.path(), DAY_ONE, 5);
    let day_two = commit_quotes(root.path(), DAY_TWO, 3);
    let now = committed_at(root.path(), QUOTES_DATASET, &day_two, 3) + 3_600 * SECOND;
    let one_day = lake_gc::TOMBSTONE_PURGE_AGE_NS;

    // Collect day one only; its four tombstones are young.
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
        manifest_files(root.path(), QUOTES_DATASET, &day_one).len(),
        5
    );

    // A day later: the dry run reports them, the apply removes exactly those.
    let later = now + one_day + SECOND;
    let before = tree(root.path());
    let plan = lake_gc::run_pass(
        root.path(),
        &first,
        later,
        &PinAuthority::Absent,
        GcMode::Plan,
        &no_cancel(),
    );
    assert_eq!(tree(root.path()), before);
    let planned = result_of(&plan, QUOTES_DATASET, &day_one);
    assert_eq!((planned.generations, planned.tombstones), (0, 4));
    assert!(planned.tombstone_bytes > 0);

    // The collector's post-session pass of day two purges day one's
    // tombstones and collects nothing there; day two is not "earlier".
    let earlier = lake_gc::partitions_before(root.path(), MarketId::Kr, DAY_TWO).expect("list");
    assert_eq!(earlier.len(), 1, "{earlier:?}");
    let purged = lake_gc::purge_pass(root.path(), &earlier, later, &no_cancel());
    let done = result_of(&purged, QUOTES_DATASET, &day_one);
    assert_eq!(
        (done.generations, done.tombstones, done.tombstone_bytes),
        (0, 4, planned.tombstone_bytes)
    );
    assert_eq!(
        manifest_files(root.path(), QUOTES_DATASET, &day_one),
        vec!["gen-0000000005.json"]
    );
    assert_eq!(generations(root.path(), QUOTES_DATASET, &day_one), vec![5]);
    // Day two's superseded generations are untouched by a tombstone pass.
    assert_eq!(
        generations(root.path(), QUOTES_DATASET, &day_two),
        vec![1, 2, 3]
    );
}

fn stamp_generation(db: &Path, version: i64) {
    rusqlite::Connection::open(db)
        .expect("open")
        .execute_batch(&format!("PRAGMA user_version = {version}"))
        .expect("stamp");
}

/// 2026-10-07: the runtime had not opened `runtime.sqlite` since a release
/// raised its generation (10 on disk, 17 in the build), and the apply refused
/// every trial-pinned partition as "runtime db unavailable" while the dry run
/// read the pins. Both now take an unmigrated file whose evidence tables are
/// this build's, honour its pins and leave its generation as it was; a
/// generation newer than the build is refused by both, with the reason kept.
#[test]
fn an_unmigrated_runtime_db_is_an_authority_and_a_newer_one_is_not() {
    let root = TempRoot::new("lake-gc-unmigrated");
    let lake = root.path().join("lake");
    std::fs::create_dir_all(&lake).expect("lake dir");
    let mut writer = LakeWriter::new(&lake, "golden-lake-gc-bars");
    let pinned = commit_bars(&mut writer, "005930", Timeframe::S1, DAY_ONE, 5);
    let authority = Authority::new(root.path(), &pinned, 2);
    let pins = PinAuthority::Runtime(authority.0.clone());
    let now = committed_at(&lake, BARS_DATASET, &pinned, 5) + 3_600 * SECOND;
    let partitions = lake_gc::session_partitions(&lake, MarketId::Kr, DAY_ONE).expect("list");

    stamp_generation(&authority.0, sqlite::RUNTIME_SCHEMA_VERSION + 1);
    for mode in [GcMode::Plan, GcMode::Apply] {
        let results = lake_gc::run_pass(&lake, &partitions, now, &pins, mode, &no_cancel());
        let totals = lake_gc::totals_by_dataset_market(&results);
        let total = &totals[&(BARS_DATASET, "KR".to_string())];
        assert_eq!(total.generations, 0, "{mode:?}");
        let detail = total.skip_details.values().next().expect("a reason");
        assert!(
            detail.contains(&format!("{}", sqlite::RUNTIME_SCHEMA_VERSION + 1)),
            "{mode:?}: {detail}"
        );
    }
    assert_eq!(
        generations(&lake, BARS_DATASET, &pinned),
        vec![1, 2, 3, 4, 5]
    );

    stamp_generation(&authority.0, 10);
    let plan = lake_gc::run_pass(&lake, &partitions, now, &pins, GcMode::Plan, &no_cancel());
    let planned = result_of(&plan, BARS_DATASET, &pinned);
    assert_eq!(
        (planned.generations, planned.retained_pinned),
        (3, 1),
        "{planned:?}"
    );
    let applied = lake_gc::run_pass(&lake, &partitions, now, &pins, GcMode::Apply, &no_cancel());
    let done = result_of(&applied, BARS_DATASET, &pinned);
    assert_eq!(done.generations, 3, "{done:?}");
    assert_eq!(generations(&lake, BARS_DATASET, &pinned), vec![2, 5]);
    let version: i64 = rusqlite::Connection::open(&authority.0)
        .expect("open")
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("version");
    assert_eq!(version, 10, "gc migrated nothing");
}
