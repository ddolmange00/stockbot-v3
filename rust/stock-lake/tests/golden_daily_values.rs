//! Golden: `daily_values.v1` bound to the lake — the official traded value of
//! a session whose bar does not carry one, beside that bar and keyed like it
//! (`stock_domain::canonical::DAILY_VALUES_DATASET`).
//!
//! The rows round-trip through Parquet under `market=<M>/period=<session year>`;
//! a restatement is the next revision proven against the committed generation;
//! a row filed under another year, a KIS-spelled ticker, a permanent-id key, a
//! value on a session without a share traded, an id its own fields do not make
//! and an orphan restatement never become a generation.

mod common;

use arrow::array::RecordBatch;
use common::TempRoot;
use stock_domain::canonical::{
    DailyValueRow, daily_value_id, daily_values_batch, visit_daily_value_rows,
};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::error::LakeError;
use stock_lake::reader::{Verify, read_partition};
use stock_lake::schema;

const REVISIONS: [String; 0] = [];
/// 2026-09-14 as days since the epoch.
const SESSION: i32 = 20_710;
/// 2026-09-14 16:00 EDT, the session's completion.
const CLOSED: i64 = 1_789_416_000_000_000_000;
/// 2026-10-06 11:00 UTC, when the value was received.
const RECEIVED: i64 = 1_791_284_400_000_000_000;
const PARTITION: &str = "market=US/period=2026";
/// 2026-09-14 15:30 KST, the KR session's completion.
const CLOSED_KR: i64 = 1_789_367_400_000_000_000;

fn commit(
    root: &std::path::Path,
    partition: &str,
    batch: &RecordBatch,
    expected_prev: u64,
) -> Result<u64, LakeError> {
    let batches = [batch.clone()];
    commit_partition(&CommitRequest {
        root,
        dataset: "daily_values",
        partition,
        batches: &batches,
        schema_version: schema::DAILY_VALUES_V1,
        key_columns: &["value_id"],
        expected_prev,
        writer_id: "backfill-us-values",
        source_revisions: &REVISIONS,
        heartbeat_rows: None,
    })
    .map(|manifest| manifest.generation())
}

fn value<'a>(id: &'a str, revision: u32, supersedes: Option<&'a str>) -> DailyValueRow<'a> {
    DailyValueRow {
        value_id: id,
        market: "US",
        instrument_id: "NVDA",
        id_scheme: "TICKER",
        permanent_id: None,
        session_date: SESSION,
        metric_id: "TRADED_VALUE",
        source_metric_id: "tamt",
        value_raw: 2_195_516_409_500,
        value_scale: 2,
        currency: "USD",
        basis: "CONSOLIDATED",
        volume: Some(95_746_745),
        source_id: "kis_overseas_dailyprice",
        source_revision: "kis_overseas_dailyprice:2026-10-02:dailyprice:NAS:NVDA:20261002:ab12",
        occurred_at_ns: CLOSED,
        available_at_ns: RECEIVED,
        ingested_at_ns: RECEIVED + 1_000_000_000,
        quality: "HEALTHY",
        revision,
        supersedes,
    }
}

fn id(revision: u32) -> String {
    daily_value_id(
        "kis_overseas_dailyprice",
        "US",
        "NVDA",
        "2026-09-14",
        "TRADED_VALUE",
        revision,
    )
}

#[test]
fn values_round_trip_under_their_market_and_session_year() {
    let root = TempRoot::new("daily-values-round-trip");
    let first = id(0);
    assert_eq!(
        first,
        "kis_overseas_dailyprice:US:NVDA:2026-09-14:TRADED_VALUE:0"
    );
    let batch = daily_values_batch(&[value(&first, 0, None)]).expect("a valid value");
    assert_eq!(
        commit(root.path(), PARTITION, &batch, 0).expect("commit"),
        1
    );
    let outcome =
        read_partition(root.path(), "daily_values", PARTITION, Verify::Sha256).expect("read");
    assert_eq!(outcome.batches[0], batch);
    let mut seen = Vec::new();
    visit_daily_value_rows(&outcome.batches[0], |row| {
        seen.push((
            row.instrument_id.to_owned(),
            row.value_raw,
            row.basis.to_owned(),
        ));
        Ok(())
    })
    .expect("the reader's rows validate");
    assert_eq!(
        seen,
        [(
            "NVDA".to_owned(),
            2_195_516_409_500,
            "CONSOLIDATED".to_owned()
        )]
    );

    // A re-observation that differs is the next revision of the same value,
    // proven against the committed generation.
    let second = id(1);
    let restated = DailyValueRow {
        value_raw: 2_195_516_409_600,
        ..value(&second, 1, Some(&first))
    };
    let both = daily_values_batch(&[value(&first, 0, None), restated]).expect("lineage");
    assert_eq!(commit(root.path(), PARTITION, &both, 1).expect("commit"), 2);
}

#[test]
fn a_row_that_is_not_this_datasets_is_refused() {
    let first = id(0);
    let refused = |row: DailyValueRow<'_>, field: &str| match daily_values_batch(&[row]) {
        Err(error) => assert!(error.to_string().contains(field), "{field}: {error}"),
        Ok(_) => panic!("{field} must be refused"),
    };
    // KIS's own spelling is never stored — the bars' ticker is.
    let kis = daily_value_id(
        "kis_overseas_dailyprice",
        "US",
        "BRK/B",
        "2026-09-14",
        "TRADED_VALUE",
        0,
    );
    refused(
        DailyValueRow {
            instrument_id: "BRK/B",
            ..value(&kis, 0, None)
        },
        "instrument_id",
    );
    // Keyed by the ticker: a permanent-id key is another dataset's.
    refused(
        DailyValueRow {
            id_scheme: "PERMANENT",
            ..value(&first, 0, None)
        },
        "id_scheme",
    );
    // Nothing traded is no traded value.
    refused(
        DailyValueRow {
            volume: Some(0),
            ..value(&first, 0, None)
        },
        "value_raw",
    );
    // The id is its fields', never a writer's own.
    refused(value("nvda-0914", 0, None), "value_id");
    // The value is of the session it names, received after it closed.
    refused(
        DailyValueRow {
            occurred_at_ns: CLOSED + 86_400_000_000_000,
            ..value(&first, 0, None)
        },
        "occurred_at_ns",
    );
    refused(
        DailyValueRow {
            available_at_ns: CLOSED - 1,
            ..value(&first, 0, None)
        },
        "available_at_ns",
    );
    // A US value is in dollars, on a stated basis.
    refused(
        DailyValueRow {
            currency: "KRW",
            ..value(&first, 0, None)
        },
        "currency",
    );
    refused(
        DailyValueRow {
            basis: "EXCHANGE_ONLY",
            ..value(&first, 0, None)
        },
        "basis",
    );
    // A known basis of the other market is still not this market's.
    refused(
        DailyValueRow {
            basis: "KRX_ONLY",
            ..value(&first, 0, None)
        },
        "basis",
    );
    let kr = kr_id();
    refused(
        DailyValueRow {
            basis: "CONSOLIDATED",
            ..kr_value(&kr)
        },
        "basis",
    );
}

fn kr_id() -> String {
    daily_value_id(
        "krx_openapi",
        "KR",
        "005930",
        "2026-09-14",
        "TRADED_VALUE",
        0,
    )
}

/// A KRX board value (`ACC_TRDVAL`): the KRX venue's session, in won.
fn kr_value(id: &str) -> DailyValueRow<'_> {
    DailyValueRow {
        value_id: id,
        market: "KR",
        instrument_id: "005930",
        id_scheme: "TICKER",
        permanent_id: None,
        session_date: SESSION,
        metric_id: "TRADED_VALUE",
        source_metric_id: "ACC_TRDVAL",
        value_raw: 1_234_567_890_000,
        value_scale: 0,
        currency: "KRW",
        basis: "KRX_ONLY",
        volume: Some(15_000_000),
        source_id: "krx_openapi",
        source_revision: "krx_openapi:20260914:sto/stk_bydd_trd:ab12",
        occurred_at_ns: CLOSED_KR,
        available_at_ns: RECEIVED,
        ingested_at_ns: RECEIVED + 1_000_000_000,
        quality: "HEALTHY",
        revision: 0,
        supersedes: None,
    }
}

#[test]
fn a_kr_value_is_the_krx_venues_session_in_won() {
    let root = TempRoot::new("daily-values-kr");
    let first = kr_id();
    assert_eq!(first, "krx_openapi:KR:005930:2026-09-14:TRADED_VALUE:0");
    let batch = daily_values_batch(&[kr_value(&first)]).expect("a valid KR value");
    assert_eq!(
        commit(root.path(), "market=KR/period=2026", &batch, 0).expect("commit"),
        1
    );
    let outcome = read_partition(
        root.path(),
        "daily_values",
        "market=KR/period=2026",
        Verify::Sha256,
    )
    .expect("read");
    let mut seen = Vec::new();
    visit_daily_value_rows(&outcome.batches[0], |row| {
        seen.push((
            row.instrument_id.to_owned(),
            row.basis.to_owned(),
            row.currency.to_owned(),
        ));
        Ok(())
    })
    .expect("the reader's rows validate");
    assert_eq!(
        seen,
        [("005930".to_owned(), "KRX_ONLY".to_owned(), "KRW".to_owned())]
    );
}

#[test]
fn a_misplaced_or_orphan_row_never_becomes_a_generation() {
    let root = TempRoot::new("daily-values-refusals");
    let first = id(0);
    let batch = daily_values_batch(&[value(&first, 0, None)]).expect("a valid value");
    match commit(root.path(), "market=US/period=2025", &batch, 0) {
        Err(LakeError::InvalidArgument { field, .. }) => assert!(field.contains("session_date")),
        other => panic!("another year's partition must be refused, got {other:?}"),
    }
    match commit(root.path(), "market=KR/period=2026", &batch, 0) {
        Err(LakeError::InvalidArgument { .. }) => {}
        other => panic!("another market's partition must be refused, got {other:?}"),
    }
    let second = id(1);
    let orphan = daily_values_batch(&[value(&second, 1, Some(&first))])
        .expect("row rules pass in isolation");
    match commit(root.path(), PARTITION, &orphan, 0) {
        Err(LakeError::InvalidArgument { field, .. }) => assert!(field.contains("supersedes")),
        other => panic!("an orphan restatement must be refused, got {other:?}"),
    }
}
