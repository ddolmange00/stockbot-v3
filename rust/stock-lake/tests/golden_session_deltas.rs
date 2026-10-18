//! Golden: `session_deltas.v1` (owner decision 2026-10-18, the desk CVD pane) —
//! rows of both methods survive a real commit into their year × bucket partition
//! and read back through the ticker filter (Parquet round trip), the bucket is
//! the bars' bucket of the ticker, the point-in-time reader takes the highest
//! revision of each (session, method) knowable at the cutoff, and the row rules
//! refuse what a delta cannot be (a net outside its path, an approximate span
//! that is not its bars' volume, a measured row at a bar resolution, no unit, a
//! unit off the session, a row in another year's or bucket's partition).

mod common;

use std::sync::Arc;

use arrow::array::{ArrayRef, Int64Array, RecordBatch, StringArray, UInt32Array};
use chrono::NaiveDate;
use common::TempRoot;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::canonical::{SessionDeltaRow, session_delta_id, session_deltas_batch};
use stock_domain::lake::{
    INTRADAY_DEFAULT_BUCKETS, bars_partition_bucketed, session_deltas_partition,
    session_deltas_partition_segment,
};
use stock_domain::market::MarketId;
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::schema;
use stock_lake::session_deltas::{
    SESSION_DELTA_ADMISSION_DELAY_NS, generation, partitions_for, read_ticker,
};

/// 2026-09-14 as days since the epoch.
const S1: i32 = 20_710;
/// 15:30 KST of S1.
const CLOSE1: i64 = 1_789_367_400_000_000_000;
/// 09:00 KST of S1.
const OPEN1: i64 = CLOSE1 - 23_400 * 1_000_000_000;
/// The evening commit.
const EVENING: i64 = CLOSE1 + 3 * 3_600 * 1_000_000_000;
const TICKER: &str = "005930";
const RULE: &str = "volume-delta.2026-10-18.1";

fn session(day: i32) -> NaiveDate {
    NaiveDate::from_ymd_opt(1970, 1, 1).expect("epoch") + chrono::Days::new(day as u64)
}

fn partition(ticker: &str) -> String {
    session_deltas_partition_segment("KR", "2026", ticker)
}

/// One row's varying part: method, revision, signed volumes, the ingest clock.
struct Spec {
    method: &'static str,
    revision: u32,
    /// `(buy, sell, other)`.
    volumes: (i64, i64, i64),
    ingested: i64,
}

fn ids(spec: &Spec) -> (String, Option<String>) {
    let iso = session(S1).format("%Y-%m-%d").to_string();
    (
        session_delta_id("KR", TICKER, &iso, spec.method, spec.revision),
        (spec.revision > 0)
            .then(|| session_delta_id("KR", TICKER, &iso, spec.method, spec.revision - 1)),
    )
}

fn batch_of(specs: &[Spec]) -> RecordBatch {
    let ids: Vec<(String, Option<String>)> = specs.iter().map(ids).collect();
    let rows: Vec<SessionDeltaRow<'_>> = specs
        .iter()
        .zip(&ids)
        .map(|(spec, (id, supersedes))| {
            let (buy, sell, other) = spec.volumes;
            let measured = spec.method == "MEASURED_FLOW";
            let net = buy - sell;
            SessionDeltaRow {
                delta_id: id,
                market: "KR",
                instrument_id: TICKER,
                id_scheme: "TICKER",
                session_date: S1,
                method: spec.method,
                resolution: if measured { "S1" } else { "M1" },
                side_source: if measured {
                    "CCLD_DVSN"
                } else {
                    "BAR_POLARITY"
                },
                buy_volume: buy,
                sell_volume: sell,
                other_volume: other,
                path_high: net.max(0),
                path_low: net.min(0),
                units: if measured { 5_200 } else { 381 },
                // Measured: the minutes' volume, more than the socket caught.
                bars_volume: if measured {
                    buy + sell + other + 100
                } else {
                    buy + sell + other
                },
                first_unit_ns: OPEN1,
                last_unit_ns: CLOSE1,
                rule: RULE,
                source_id: if measured { "trade_flow" } else { "lake_m1" },
                source_revision: "bars/market=KR/tf=M1/date=2026-09-14@gen-7",
                available_at_ns: spec.ingested,
                ingested_at_ns: spec.ingested,
                quality: "HEALTHY",
                revision: spec.revision,
                supersedes: supersedes.as_deref(),
            }
        })
        .collect();
    session_deltas_batch(&rows).expect("batch")
}

fn commit(root: &std::path::Path, batch: RecordBatch, partition: &str) -> Result<(), String> {
    commit_partition(&CommitRequest {
        root,
        dataset: "session_deltas",
        partition,
        batches: &[batch],
        schema_version: schema::SESSION_DELTAS_V1,
        key_columns: &["delta_id"],
        expected_prev: 0,
        writer_id: "golden",
        source_revisions: &[],
        heartbeat_rows: None,
    })
    .map(|_| ())
    .map_err(|e| e.to_string())
}

#[test]
fn the_partition_is_the_year_and_the_bars_bucket_of_the_ticker() {
    let segment = partition(TICKER);
    let bars = bars_partition_bucketed(
        MarketId::Kr,
        Timeframe::M1,
        "2026-09-14",
        TICKER,
        INTRADAY_DEFAULT_BUCKETS,
    )
    .expect("bars partition");
    let bucket = bars.rsplit('/').next().expect("bucket segment");
    assert_eq!(segment, format!("market=KR/period=2026/{bucket}"));
    assert_eq!(
        session_deltas_partition(MarketId::Kr, "2026-09-14", TICKER).expect("partition"),
        format!("lake/canonical/session_deltas/{segment}")
    );
    // A range spans one partition per year; a reversed range none.
    let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day).expect("date");
    assert_eq!(
        partitions_for(MarketId::Kr, TICKER, d(2025, 12, 1), d(2026, 1, 31)),
        vec![
            session_deltas_partition_segment("KR", "2025", TICKER),
            segment.clone()
        ]
    );
    assert!(partitions_for(MarketId::Kr, TICKER, d(2026, 2, 1), d(2026, 1, 1)).is_empty());
}

#[test]
fn both_methods_survive_a_commit_and_the_reader_takes_the_newest_knowable_revision() {
    let root = TempRoot::new("session-deltas");
    let part = partition(TICKER);
    // Nothing committed: no generation, no rows, no error.
    assert_eq!(generation(root.path(), &part).expect("probe"), None);
    assert!(
        read_ticker(root.path(), &part, TICKER, i64::MAX)
            .expect("read")
            .is_empty()
    );

    let restated = EVENING + 86_400_000_000_000;
    let batch = batch_of(&[
        Spec {
            method: "APPROX_BARS",
            revision: 0,
            volumes: (600, 400, 0),
            ingested: EVENING,
        },
        Spec {
            method: "APPROX_BARS",
            revision: 1,
            volumes: (610, 400, 5),
            ingested: restated,
        },
        Spec {
            method: "MEASURED_FLOW",
            revision: 0,
            volumes: (550, 420, 30),
            ingested: EVENING,
        },
    ]);
    commit(root.path(), batch, &part).expect("commit");
    assert_eq!(generation(root.path(), &part).expect("probe"), Some(1));

    let grace = SESSION_DELTA_ADMISSION_DELAY_NS;
    // A minute before the grace ends nothing is knowable yet.
    assert!(
        read_ticker(root.path(), &part, TICKER, EVENING + grace - 60_000_000_000)
            .expect("read")
            .is_empty()
    );
    // After the evening commit's grace: revision 0 of each method, sorted by method.
    let evening = read_ticker(root.path(), &part, TICKER, EVENING + grace).expect("read");
    assert_eq!(
        evening
            .iter()
            .map(|d| (d.session, d.method.as_str(), d.revision))
            .collect::<Vec<_>>(),
        vec![
            (session(S1), "APPROX_BARS", 0),
            (session(S1), "MEASURED_FLOW", 0)
        ]
    );
    let approx = &evening[0];
    assert_eq!(
        (approx.buy, approx.sell, approx.other, approx.bars_volume),
        (600, 400, 0, 1_000)
    );
    assert_eq!(
        (approx.path_high, approx.path_low, approx.units),
        (200, 0, 381)
    );
    assert_eq!(
        (approx.resolution.as_str(), approx.side_source.as_str()),
        ("M1", "BAR_POLARITY")
    );
    let measured = &evening[1];
    assert_eq!(
        (
            measured.resolution.as_str(),
            measured.side_source.as_str(),
            measured.source_id.as_str()
        ),
        ("S1", "CCLD_DVSN", "trade_flow")
    );
    // The coverage is the reader's: 1,000 of the minutes' 1,100.
    assert_eq!(
        (
            measured.buy + measured.sell + measured.other,
            measured.bars_volume
        ),
        (1_000, 1_100)
    );
    // After the restatement: the approximate delta's revision 1.
    let later = read_ticker(root.path(), &part, TICKER, restated + grace).expect("read");
    assert_eq!(
        later
            .iter()
            .map(|d| (d.method.as_str(), d.revision, d.buy))
            .collect::<Vec<_>>(),
        vec![("APPROX_BARS", 1, 610), ("MEASURED_FLOW", 0, 550)]
    );
    // Another ticker of the partition's bucket has no rows here.
    assert!(
        read_ticker(root.path(), &part, "000660", i64::MAX)
            .expect("read")
            .is_empty()
    );
}

#[test]
fn a_row_in_another_years_or_buckets_partition_is_refused() {
    let good = || {
        batch_of(&[Spec {
            method: "APPROX_BARS",
            revision: 0,
            volumes: (5, 3, 0),
            ingested: EVENING,
        }])
    };
    let root = TempRoot::new("session-deltas-partition");
    assert!(commit(root.path(), good(), "market=KR/period=2025/bucket=00").is_err());
    let own = partition(TICKER);
    let other_bucket = (0..INTRADAY_DEFAULT_BUCKETS)
        .map(|b| format!("market=KR/period=2026/bucket={b:02}"))
        .find(|p| *p != own)
        .expect("another bucket");
    assert!(commit(root.path(), good(), &other_bucket).is_err());
    assert!(commit(root.path(), good(), "market=KR/period=2026-09").is_err());
    assert!(commit(root.path(), good(), &own).is_ok());
}

/// Replaces one column of `batch`.
fn with_column(batch: &RecordBatch, name: &str, column: ArrayRef) -> RecordBatch {
    let index = batch.schema().index_of(name).expect("column");
    let mut columns: Vec<ArrayRef> = batch.columns().to_vec();
    columns[index] = column;
    RecordBatch::try_new(batch.schema(), columns).expect("batch")
}

fn int(value: i64) -> ArrayRef {
    Arc::new(Int64Array::from(vec![value]))
}

fn utf8(value: &str) -> ArrayRef {
    Arc::new(StringArray::from(vec![value]))
}

#[test]
fn what_a_delta_cannot_be_is_refused_at_commit() {
    let approx = batch_of(&[Spec {
        method: "APPROX_BARS",
        revision: 0,
        volumes: (5, 3, 0),
        ingested: EVENING,
    }]);
    let measured = batch_of(&[Spec {
        method: "MEASURED_FLOW",
        revision: 0,
        volumes: (5, 3, 1),
        ingested: EVENING,
    }]);
    let cases: Vec<(&str, RecordBatch)> = vec![
        // net 2 is above the path's high
        (
            "a net outside its path",
            with_column(&approx, "path_high", int(1)),
        ),
        (
            "a high above the buy volume",
            with_column(&approx, "path_high", int(6)),
        ),
        ("a positive low", with_column(&approx, "path_low", int(1))),
        (
            "a negative volume",
            with_column(&approx, "other_volume", int(-1)),
        ),
        (
            "an approximate span that is not its bars' volume",
            with_column(&approx, "bars_volume", int(9)),
        ),
        (
            "bars that did not trade",
            with_column(&measured, "bars_volume", int(0)),
        ),
        (
            "a measured row at a bar resolution",
            with_column(&measured, "resolution", utf8("M1")),
        ),
        (
            "an approximate row of a feed's side",
            with_column(&approx, "side_source", utf8("CCLD_DVSN")),
        ),
        (
            "an unknown method",
            with_column(&approx, "method", utf8("GUESS")),
        ),
        (
            "no unit",
            with_column(&approx, "units", Arc::new(UInt32Array::from(vec![0]))),
        ),
        (
            "a unit off the session",
            with_column(
                &approx,
                "last_unit_ns",
                int(CLOSE1 + 12 * 3_600 * 1_000_000_000),
            ),
        ),
        ("no rule", with_column(&approx, "rule", utf8(""))),
        (
            "an id the row's fields do not make",
            with_column(&approx, "delta_id", utf8("KR:005930:2026-09-14:r0")),
        ),
    ];
    for (what, batch) in cases {
        let root = TempRoot::new("session-deltas-bad");
        assert!(
            commit(root.path(), batch, &partition(TICKER)).is_err(),
            "{what} was committed"
        );
    }
    // the good ones commit
    let root = TempRoot::new("session-deltas-good");
    commit(root.path(), approx, &partition(TICKER)).expect("approximate");
    let root = TempRoot::new("session-deltas-good-measured");
    commit(root.path(), measured, &partition(TICKER)).expect("measured");
}
