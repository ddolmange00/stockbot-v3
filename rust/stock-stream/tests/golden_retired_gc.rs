//! Golden: the retired partitions' gc (`stock_stream::retired_gc`, lead 6e
//! 2026-10-15) on temp lakes with a scratch runtime authority.
//!
//! Partitions are written by the collector's `LakeWriter` (one generation per
//! commit); retirement is `stock_lake::retire_partition`. Commit instants are
//! the real clock; "later" is a `now_ns` handed to the pass.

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
use stock_lake::retire::{RetireCause, RetireRequest, retire_partition};
use stock_runtime::TrialSpec;
use stock_runtime::lake_pins::{self, LakeGenerationRef};
use stock_stream::lake_gc::{self, GcMode, PinAuthority};
use stock_stream::pipeline::{BARS_DATASET, BarRow, CommitUnit, LakeWriter, SOURCE_ID};
use stock_stream::retired_gc::{
    PinVerdict, RETIRED_GC_GRACE_NS, RetiredGc, retired_partitions, run_retired,
};

const SECOND: i64 = 1_000_000_000;
const DAY: &str = "2026-09-21";
const RAW: &str = "id-scheme:raw";
const FIXTURE: &str = include_str!("../../stock-runtime/tests/fixtures/lake_pin_evidence.json");
const INSTRUMENTS: [&str; 8] = [
    "005930", "000660", "035420", "051910", "068270", "105560", "207940", "005380",
];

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

fn bars_partition(instrument: &str) -> String {
    let domain = bars_partition_bucketed(
        MarketId::Kr,
        Timeframe::S1,
        DAY,
        instrument,
        INTRADAY_DEFAULT_BUCKETS,
    )
    .expect("partition");
    layout::from_domain_partition(BARS_DATASET, &domain).expect("lake partition")
}

/// Three distinct bucket partitions with three generations each.
fn three_partitions(lake: &Path) -> Vec<String> {
    let mut writer = LakeWriter::new(lake, "golden-retired-gc");
    let mut parts: Vec<(String, &str)> = Vec::new();
    for instrument in INSTRUMENTS {
        let partition = bars_partition(instrument);
        if parts.iter().all(|(p, _)| *p != partition) {
            parts.push((partition, instrument));
        }
        if parts.len() == 3 {
            break;
        }
    }
    assert_eq!(parts.len(), 3, "three buckets");
    for (partition, instrument) in &parts {
        for second in 0..3 {
            writer
                .commit(&CommitUnit {
                    partition: partition.clone(),
                    rows: vec![bar_row(
                        instrument,
                        1_790_000_000 * SECOND + second * SECOND,
                    )],
                    source_revisions: vec![RAW.to_string()],
                })
                .expect("generation commits");
        }
    }
    parts.into_iter().map(|(p, _)| p).collect()
}

fn retire(lake: &Path, partition: &str, at: i64) {
    let successors = vec!["market=KR/tf=S1/date=2026-09-22/bucket=00".to_string()];
    retire_partition(&RetireRequest {
        root: lake,
        dataset: BARS_DATASET,
        partition,
        generation: 3,
        successors: &successors,
        cause: RetireCause::Moved,
        writer_id: "golden-retire",
        reason: "rows moved",
        now_ns: at,
    })
    .expect("retired");
}

fn generations(lake: &Path, partition: &str) -> Vec<u64> {
    let dir = layout::partition_dir(lake, BARS_DATASET, partition).expect("dir");
    let mut found: Vec<u64> = std::fs::read_dir(dir)
        .expect("partition exists")
        .flatten()
        .filter_map(|entry| {
            entry
                .file_name()
                .to_str()
                .and_then(layout::parse_generation_dir)
        })
        .collect();
    found.sort_unstable();
    found
}

fn current_exists(lake: &Path, partition: &str) -> bool {
    layout::current_path(&layout::partition_dir(lake, BARS_DATASET, partition).expect("dir"))
        .exists()
}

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

fn result_of<'a>(
    results: &'a [(stock_stream::retired_gc::RetiredPartition, RetiredGc)],
    partition: &str,
) -> &'a RetiredGc {
    &results
        .iter()
        .find(|(part, _)| part.partition == partition)
        .unwrap_or_else(|| panic!("{partition} was visited"))
        .1
}

/// A scratch `runtime.sqlite` with one registered trial that read
/// `generation` of `bars/partition`.
fn authority(root: &Path, partition: &str, generation: u64) -> PathBuf {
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
    body["trials"][0]["trial_id"] = serde_json::json!("golden-retired-gc");
    body["trials"][0]["data_generations"] = serde_json::json!([reference]);
    let spec: TrialSpec = serde_json::from_value(body["trials"][0].clone()).expect("trial spec");
    let row = lake_pins::trial_row(&spec, 1_700_000_000_000_000_000).expect("trial row");
    writer
        .write_transaction(|tx| research::record_trial(tx, &row))
        .expect("trial registered");
    writer.release_lease().expect("lease released");
    path
}

fn now() -> i64 {
    layout::now_ns().expect("clock")
}

/// The retired rule and the live rule side by side: a retired partition the
/// authority has no entry for is collected whole, `CURRENT` included, after
/// its grace from the retirement; a live partition with no entry is never
/// collected; a pinned retired generation stays and keeps `CURRENT`.
#[test]
fn an_unknown_retired_partition_is_collected_and_an_unknown_live_one_never_is() {
    let root = TempRoot::new("retired-gc");
    let lake = root.path().join("lake");
    std::fs::create_dir_all(&lake).expect("lake");
    let parts = three_partitions(&lake);
    let (retired, pinned_retired, live) = (&parts[0], &parts[1], &parts[2]);
    let retired_at = now();
    retire(&lake, retired, retired_at);
    retire(&lake, pinned_retired, retired_at);
    // The authority knows only `pinned_retired` (generation 3 read by a trial).
    let db = PinAuthority::Runtime(authority(root.path(), pinned_retired, 3));

    let listed = retired_partitions(&lake, BARS_DATASET).expect("list");
    assert_eq!(listed.len(), 2, "{listed:?}");

    // Inside the grace (every generation was committed just before the
    // retirement, so each is inside its own as well): nothing goes.
    let inside = run_retired(
        &lake,
        &listed,
        retired_at + RETIRED_GC_GRACE_NS / 2,
        &db,
        GcMode::Apply,
    )
    .expect("pass");
    let early = result_of(&inside, retired);
    assert_eq!(early.pins, Some(PinVerdict::UnknownRetired));
    assert!(early.collected.is_empty(), "{early:?}");
    assert_eq!(early.retained_in_grace, [1, 2, 3]);
    assert!(!early.current_removed);

    // Past it: the retired partition is gone, CURRENT included.
    let past = retired_at + RETIRED_GC_GRACE_NS + SECOND;
    let before = tree(&lake);
    let plan = run_retired(&lake, &listed, past, &db, GcMode::Plan).expect("plan");
    assert_eq!(tree(&lake), before, "a plan changes nothing");
    assert_eq!(result_of(&plan, retired).collected, [1, 2, 3]);
    let done = run_retired(&lake, &listed, past, &db, GcMode::Apply).expect("apply");
    let gone = result_of(&done, retired);
    assert_eq!(gone.collected, [1, 2, 3]);
    assert!(gone.current_removed);
    assert!(generations(&lake, retired).is_empty());
    assert!(!current_exists(&lake, retired));

    // The pinned retired generation stays, and CURRENT with it.
    let kept = result_of(&done, pinned_retired);
    assert_eq!(kept.pins, Some(PinVerdict::Pinned));
    assert_eq!(kept.retained_pinned, [3]);
    assert_eq!(generations(&lake, pinned_retired), [3]);
    assert!(current_exists(&lake, pinned_retired));

    // The live partition: not listed as retired, and the live sweep keeps it
    // whole — the authority has no entry for it.
    assert!(listed.iter().all(|part| part.partition != *live));
    let sweep = lake_gc::run_pass(
        &lake,
        &lake_gc::session_partitions(&lake, MarketId::Kr, DAY).expect("live partitions"),
        past,
        &db,
        GcMode::Apply,
        &AtomicBool::new(false),
    );
    let live_result = &sweep
        .iter()
        .find(|(part, _)| part.partition == *live)
        .expect("live visited")
        .1;
    assert_eq!(live_result.generations, 0, "{live_result:?}");
    assert!(
        live_result
            .skipped
            .as_deref()
            .is_some_and(|reason| reason.starts_with("no pin entry")),
        "{live_result:?}"
    );
    assert_eq!(generations(&lake, live), [1, 2, 3]);
}

#[test]
fn a_moved_current_stops_the_pass_before_anything_is_collected() {
    let root = TempRoot::new("retired-gc-moved");
    let lake = root.path().join("lake");
    std::fs::create_dir_all(&lake).expect("lake");
    let parts = three_partitions(&lake);
    let retired_at = now();
    retire(&lake, &parts[0], retired_at);
    retire(&lake, &parts[1], retired_at);
    let dir = layout::partition_dir(&lake, BARS_DATASET, &parts[1]).expect("dir");
    std::fs::write(layout::current_path(&dir), "4").expect("moved");
    let db = PinAuthority::Runtime(authority(root.path(), &parts[2], 1));
    let listed = retired_partitions(&lake, BARS_DATASET).expect("list");
    let past = retired_at + RETIRED_GC_GRACE_NS + SECOND;
    let err = run_retired(&lake, &listed, past, &db, GcMode::Apply).expect_err("refused");
    assert!(err.to_string().contains("CURRENT moved"), "{err}");
    assert_eq!(generations(&lake, &parts[0]), [1, 2, 3]);
    assert!(current_exists(&lake, &parts[0]));
}

#[test]
fn without_an_authority_nothing_is_collected() {
    let root = TempRoot::new("retired-gc-absent");
    let lake = root.path().join("lake");
    std::fs::create_dir_all(&lake).expect("lake");
    let parts = three_partitions(&lake);
    let retired_at = now();
    retire(&lake, &parts[0], retired_at);
    let listed = retired_partitions(&lake, BARS_DATASET).expect("list");
    let past = retired_at + RETIRED_GC_GRACE_NS + SECOND;
    let results =
        run_retired(&lake, &listed, past, &PinAuthority::Absent, GcMode::Apply).expect("pass");
    let outcome = result_of(&results, &parts[0]);
    assert!(outcome.collected.is_empty());
    assert!(outcome.skipped.is_some(), "{outcome:?}");
    assert_eq!(generations(&lake, &parts[0]), [1, 2, 3]);
}

#[test]
fn a_dataset_that_is_not_one_safe_component_is_refused_before_the_walk() {
    let root = TempRoot::new("retired-gc-dataset");
    let lake = root.path().join("lake");
    std::fs::create_dir_all(&lake).expect("lake");
    let outside = root.path().join("outside");
    std::fs::create_dir_all(&outside).expect("outside");
    let absolute = outside.display().to_string();
    for bad in [
        "..",
        "../outside",
        absolute.as_str(),
        "bars/../..",
        "",
        r"a\b",
    ] {
        assert!(
            retired_partitions(&lake, bad).is_err(),
            "{bad:?} must be refused before any directory is listed"
        );
    }
    assert!(retired_partitions(&lake, BARS_DATASET).is_ok());
}
