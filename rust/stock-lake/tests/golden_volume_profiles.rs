//! Golden: `volume_profiles.v1` (STR-32 §1-1 E2) — the one `List<Int64>`
//! column survives a real commit and read (Parquet round trip), the row rules
//! refuse what a profile cannot be (negative bin, a sum that is not the total,
//! a grid past `i64`, a NULL bin, a row in another month's partition), and the
//! point-in-time reader takes the highest revision knowable at the cutoff.

mod common;

use std::sync::Arc;

use arrow::array::{Array, ArrayRef, Int64Array, ListArray, RecordBatch};
use arrow::datatypes::Int64Type;
use chrono::NaiveDate;
use common::TempRoot;
use stock_domain::canonical::{VolumeProfileRow, volume_profile_id, volume_profiles_batch};
use stock_domain::market::MarketId;
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::schema;
use stock_lake::volume_profiles::{
    VOLUME_PROFILE_ADMISSION_DELAY_NS, VolumeProfileBook, read_profiles,
};

const PARTITION: &str = "market=KR/period=2026-09";
/// 2026-09-14 as days since the epoch.
const S1: i32 = 20_710;
/// 15:30 KST of S1.
const CLOSE1: i64 = 1_789_367_400_000_000_000;
/// 09:00 KST of S1.
const OPEN1: i64 = CLOSE1 - 23_400 * 1_000_000_000;
/// The evening commit.
const EVENING: i64 = CLOSE1 + 3 * 3_600 * 1_000_000_000;

fn session(day: i32) -> NaiveDate {
    NaiveDate::from_ymd_opt(1970, 1, 1).expect("epoch") + chrono::Days::new(day as u64)
}

struct Spec {
    ticker: &'static str,
    revision: u32,
    volumes: Vec<i64>,
    ingested: i64,
}

fn ids(spec: &Spec) -> (String, Option<String>) {
    let iso = session(S1).format("%Y-%m-%d").to_string();
    (
        volume_profile_id("KR", spec.ticker, &iso, spec.revision),
        (spec.revision > 0).then(|| volume_profile_id("KR", spec.ticker, &iso, spec.revision - 1)),
    )
}

fn batch_of(specs: &[Spec]) -> RecordBatch {
    let ids: Vec<(String, Option<String>)> = specs.iter().map(ids).collect();
    let rows: Vec<VolumeProfileRow<'_>> = specs
        .iter()
        .zip(&ids)
        .map(|(spec, (id, supersedes))| VolumeProfileRow {
            profile_id: id,
            market: "KR",
            instrument_id: spec.ticker,
            id_scheme: "TICKER",
            session_date: S1,
            bar_source: "M1",
            price_scale: 0,
            bin_width: 100,
            first_bin: 710,
            volumes: &spec.volumes,
            total_volume: spec.volumes.iter().sum(),
            session_bars: 381,
            first_bar_ns: OPEN1,
            last_bar_ns: CLOSE1,
            source_id: "lake_m1",
            source_revision: "bars/market=KR/tf=M1/date=2026-09-14@gen-7",
            available_at_ns: spec.ingested,
            ingested_at_ns: spec.ingested,
            quality: "HEALTHY",
            revision: spec.revision,
            supersedes: supersedes.as_deref(),
        })
        .collect();
    volume_profiles_batch(&rows).expect("batch")
}

fn commit(root: &std::path::Path, batch: RecordBatch, partition: &str) -> Result<(), String> {
    commit_partition(&CommitRequest {
        root,
        dataset: "volume_profiles",
        partition,
        batches: &[batch],
        schema_version: schema::VOLUME_PROFILES_V1,
        key_columns: &["profile_id"],
        expected_prev: 0,
        writer_id: "golden",
        source_revisions: &[],
        heartbeat_rows: None,
    })
    .map(|_| ())
    .map_err(|e| e.to_string())
}

#[test]
fn the_list_column_survives_a_commit_and_the_reader_takes_the_newest_knowable_revision() {
    let root = TempRoot::new("volume-profiles");
    let restated = EVENING + 86_400_000_000_000;
    let batch = batch_of(&[
        Spec {
            ticker: "005930",
            revision: 0,
            volumes: vec![2, 3, 3, 2],
            ingested: EVENING,
        },
        Spec {
            ticker: "005930",
            revision: 1,
            volumes: vec![2, 3, 4, 2, 1],
            ingested: restated,
        },
        Spec {
            ticker: "000660",
            revision: 0,
            volumes: vec![7],
            ingested: EVENING,
        },
    ]);
    commit(root.path(), batch, PARTITION).expect("commit");

    let day = session(S1);
    // after the evening commit's grace, before the restatement
    let cutoff = EVENING + VOLUME_PROFILE_ADMISSION_DELAY_NS;
    let window = read_profiles(root.path(), MarketId::Kr, None, day, day, cutoff).expect("read");
    assert_eq!(window.read, vec![(PARTITION.to_owned(), 1)]);
    let samsung = &window.profiles["005930"];
    assert_eq!(samsung.len(), 1);
    assert_eq!(
        (samsung[0].revision, samsung[0].volumes.clone()),
        (0, vec![2, 3, 3, 2])
    );
    assert_eq!(
        (
            samsung[0].first_bin,
            samsung[0].bin_width,
            samsung[0].total_volume
        ),
        (710, 100, 10)
    );
    // a minute before the grace ends nothing is knowable yet
    let early = read_profiles(
        root.path(),
        MarketId::Kr,
        None,
        day,
        day,
        cutoff - 60_000_000_000,
    )
    .expect("read");
    assert!(early.profiles.is_empty());
    // after the restatement: revision 1; one ticker asked
    let later = read_profiles(
        root.path(),
        MarketId::Kr,
        Some(&["005930"]),
        day,
        day,
        restated + VOLUME_PROFILE_ADMISSION_DELAY_NS,
    )
    .expect("read");
    assert_eq!(later.profiles.len(), 1);
    assert_eq!(later.profiles["005930"][0].volumes, vec![2, 3, 4, 2, 1]);
    // a month with no partition holds nothing, and is no error
    let october = NaiveDate::from_ymd_opt(2026, 10, 1).expect("date");
    let none =
        read_profiles(root.path(), MarketId::Kr, None, october, october, i64::MAX).expect("read");
    assert!(none.profiles.is_empty() && none.read.is_empty());
}

#[test]
fn a_row_in_another_months_partition_is_refused() {
    let root = TempRoot::new("volume-profiles-partition");
    let batch = batch_of(&[Spec {
        ticker: "005930",
        revision: 0,
        volumes: vec![1],
        ingested: EVENING,
    }]);
    assert!(commit(root.path(), batch, "market=KR/period=2026-10").is_err());
}

/// Replaces one column of `batch`.
fn with_column(batch: &RecordBatch, name: &str, column: ArrayRef) -> RecordBatch {
    let index = batch.schema().index_of(name).expect("column");
    let mut columns: Vec<ArrayRef> = batch.columns().to_vec();
    columns[index] = column;
    RecordBatch::try_new(batch.schema(), columns).expect("batch")
}

fn list(items: Vec<Option<i64>>) -> ArrayRef {
    Arc::new(ListArray::from_iter_primitive::<Int64Type, _, _>(vec![
        Some(items),
    ]))
}

#[test]
fn what_a_profile_cannot_be_is_refused_at_commit() {
    let good = batch_of(&[Spec {
        ticker: "005930",
        revision: 0,
        volumes: vec![2, 3],
        ingested: EVENING,
    }]);
    let cases: Vec<(&str, RecordBatch)> = vec![
        (
            "a negative bin",
            with_column(&good, "volumes", list(vec![Some(6), Some(-1)])),
        ),
        (
            "a NULL bin",
            with_column(&good, "volumes", list(vec![Some(5), None])),
        ),
        (
            "a sum that is not the total",
            with_column(&good, "total_volume", Arc::new(Int64Array::from(vec![4]))),
        ),
        ("no bins", with_column(&good, "volumes", list(vec![]))),
        (
            "a grid past i64",
            with_column(
                &good,
                "bin_width",
                Arc::new(Int64Array::from(vec![i64::MAX / 2])),
            ),
        ),
        (
            "a bin below price zero",
            with_column(&good, "first_bin", Arc::new(Int64Array::from(vec![-1]))),
        ),
    ];
    for (what, batch) in cases {
        let root = TempRoot::new("volume-profiles-bad");
        assert!(
            commit(root.path(), batch, PARTITION).is_err(),
            "{what} was committed"
        );
    }
    // the good one commits
    let root = TempRoot::new("volume-profiles-good");
    commit(root.path(), good.clone(), PARTITION).expect("good");
    assert_eq!(good.column_by_name("volumes").expect("volumes").len(), 1);
}

#[test]
fn the_book_reads_a_partition_once_per_generation_and_answers_at_the_cutoff() {
    let root = TempRoot::new("volume-profiles-book");
    let restated = EVENING + 86_400_000_000_000;
    let batch = batch_of(&[
        Spec {
            ticker: "005930",
            revision: 0,
            volumes: vec![2, 3, 3, 2],
            ingested: EVENING,
        },
        Spec {
            ticker: "005930",
            revision: 1,
            volumes: vec![2, 3, 4, 2, 1],
            ingested: restated,
        },
    ]);
    commit(root.path(), batch, PARTITION).expect("commit");

    let mut book = VolumeProfileBook::from_lake(Some(root.path().to_path_buf()));
    assert!(book.has_lake());
    let empty = book.stamp(MarketId::Kr, i64::MAX);
    assert_eq!(
        book.refresh(&[MarketId::Kr]).expect("refresh"),
        vec![(PARTITION.to_owned(), 1)]
    );
    // the same generation is not read again
    assert_eq!(book.refresh(&[MarketId::Kr]).expect("refresh"), vec![]);
    assert_eq!(book.read(), vec![(PARTITION.to_owned(), 1)]);
    assert_eq!(
        book.held_from(MarketId::Kr),
        NaiveDate::from_ymd_opt(2026, 9, 1)
    );
    assert_eq!(book.held_from(MarketId::Us), None);

    let day = session(S1);
    let grace = VOLUME_PROFILE_ADMISSION_DELAY_NS;
    assert_eq!(
        book.session(MarketId::Kr, "005930", day, EVENING + grace - 1),
        None
    );
    let first = book
        .session(MarketId::Kr, "005930", day, EVENING + grace)
        .expect("revision 0 knowable");
    assert_eq!((first.revision, &*first.volumes), (0, &[2u64, 3, 3, 2][..]));
    assert_eq!(
        (first.bar_source, first.bin_width, first.first_bin),
        ("M1", 100, 710)
    );
    let last = book
        .session(MarketId::Kr, "005930", day, restated + grace)
        .expect("revision 1 knowable");
    assert_eq!(last.revision, 1);
    assert_eq!(book.session(MarketId::Kr, "000660", day, i64::MAX), None);
    // the anchored-VWAP sums of revision 0: Σ 2 × bin low × volume over bins 710..713 of 100
    let sum = book
        .session_sum(MarketId::Kr, "005930", day, EVENING + grace)
        .expect("sums");
    assert_eq!(
        (sum.num2, sum.volume, sum.low_raw, sum.high_raw),
        (1_423_000, 10, 71_000, 71_400)
    );
    assert_eq!(book.sums_from(MarketId::Kr), book.held_from(MarketId::Kr));

    // the stamp moves when a row becomes knowable, not in between
    let before = book.stamp(MarketId::Kr, EVENING + grace - 1);
    let after_first = book.stamp(MarketId::Kr, EVENING + grace);
    assert_ne!(before, empty);
    assert_ne!(before, after_first);
    assert_eq!(after_first, book.stamp(MarketId::Kr, restated + grace - 1));

    // no lake: nothing read, nothing held
    let mut none = VolumeProfileBook::from_lake(None);
    assert!(!none.has_lake());
    assert_eq!(none.refresh(&[MarketId::Kr]).expect("refresh"), vec![]);
    assert_eq!(none.session(MarketId::Kr, "005930", day, i64::MAX), None);
}
