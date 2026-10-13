//! Golden: `regular_session_values.v1` bound to the lake — the KR kernels' regular-session day of
//! a ticker, beside its bar and keyed like it (`stock_domain::canonical::
//! REGULAR_SESSION_VALUES_DATASET`, owner decision 2026-10-12).
//!
//! The rows round-trip through Parquet under `market=KR/period=<session year>`; a re-derivation
//! that differs is the next revision proven against the committed generation; a derivation on the
//! wrong side of 2026-09-14, a PRE_AFTER_MARKET day that is not the daily bar's, a DAILY_LESS_AFTER
//! day over the daily, a US row, an id its own fields do not make and a row filed under another
//! year never become a generation.

mod common;

use arrow::array::RecordBatch;
use common::TempRoot;
use stock_domain::canonical::{
    RegularSessionValueRow, regular_session_value_id, regular_session_values_batch,
    visit_regular_session_value_rows,
};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::error::LakeError;
use stock_lake::reader::{Verify, read_partition};
use stock_lake::schema;

const REVISIONS: [String; 0] = [];
const DATASET: &str = "regular_session_values";
const PARTITION: &str = "market=KR/period=2026";
/// 2026-09-14 (the first session with the KRX after-market) as days since the epoch.
const ON: i32 = 20_710;
/// 2026-09-11, the session before it.
const BEFORE: i32 = 20_707;
/// 2026-09-14 15:30 KST, the session's completion.
const CLOSED_ON: i64 = 1_789_367_400_000_000_000;
/// 2026-09-11 15:30 KST.
const CLOSED_BEFORE: i64 = CLOSED_ON - 3 * 86_400_000_000_000;
/// 2026-10-12 20:10 KST, when the producer made the rows.
const MADE: i64 = 1_791_803_400_000_000_000;
const SOURCE: &str = "kr_kernel_day";

fn commit(
    root: &std::path::Path,
    partition: &str,
    batch: &RecordBatch,
    expected_prev: u64,
) -> Result<u64, LakeError> {
    let batches = [batch.clone()];
    commit_partition(&CommitRequest {
        root,
        dataset: DATASET,
        partition,
        batches: &batches,
        schema_version: schema::REGULAR_SESSION_VALUES_V1,
        key_columns: &["row_id"],
        expected_prev,
        writer_id: "kr-regular-session-values",
        source_revisions: &REVISIONS,
        heartbeat_rows: None,
    })
    .map(|manifest| manifest.generation())
}

fn id(session_iso: &str, revision: u32) -> String {
    regular_session_value_id(SOURCE, "KR", "005930", session_iso, revision)
}

/// 2026-09-14: the regular minutes, 34 shares under the 1,034 daily, the after-market's 34.
fn minutes_day<'a>(
    id: &'a str,
    revision: u32,
    supersedes: Option<&'a str>,
) -> RegularSessionValueRow<'a> {
    RegularSessionValueRow {
        row_id: id,
        market: "KR",
        instrument_id: "005930",
        id_scheme: "TICKER",
        permanent_id: None,
        session_date: ON,
        regular_volume: 1_000,
        regular_value: Some(70_000_000),
        value_scale: 0,
        currency: "KRW",
        derivation: "REGULAR_MINUTES",
        daily_volume: Some(1_034),
        parts_gap: Some(0),
        regular_minutes: Some(381),
        extended_minutes: Some(240),
        rule: "kr-kernel-day.2026-10-12.1",
        source_id: SOURCE,
        source_revision: "krx_openapi:005930:2026-09-14:r0|M1:gen-3|ext:gen-3",
        occurred_at_ns: CLOSED_ON,
        available_at_ns: MADE,
        ingested_at_ns: MADE + 1_000_000_000,
        quality: "HEALTHY",
        revision,
        supersedes,
    }
}

/// 2026-09-11: the daily bar's own volume, as the kernels read it before the change.
fn pre_day(id: &str) -> RegularSessionValueRow<'_> {
    RegularSessionValueRow {
        session_date: BEFORE,
        occurred_at_ns: CLOSED_BEFORE,
        derivation: "PRE_AFTER_MARKET",
        regular_volume: 900,
        regular_value: None,
        daily_volume: Some(900),
        parts_gap: None,
        regular_minutes: None,
        extended_minutes: None,
        source_revision: "krx_openapi:005930:2026-09-11:r0",
        ..minutes_day(id, 0, None)
    }
}

#[test]
fn days_round_trip_under_their_market_and_session_year() {
    let root = TempRoot::new("regular-session-values-round-trip");
    let on = id("2026-09-14", 0);
    let before = id("2026-09-11", 0);
    assert_eq!(on, "kr_kernel_day:KR:005930:2026-09-14:0");
    let batch = regular_session_values_batch(&[pre_day(&before), minutes_day(&on, 0, None)])
        .expect("valid days");
    assert_eq!(
        commit(root.path(), PARTITION, &batch, 0).expect("commit"),
        1
    );
    let outcome = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect("read");
    assert_eq!(outcome.batches[0], batch);
    let mut seen = Vec::new();
    visit_regular_session_value_rows(&outcome.batches[0], |row| {
        seen.push((
            row.session_date,
            row.regular_volume,
            row.derivation.to_owned(),
            row.parts_gap,
        ));
        Ok(())
    })
    .expect("the reader's rows validate");
    assert_eq!(
        seen,
        [
            (BEFORE, 900, "PRE_AFTER_MARKET".to_owned(), None),
            (ON, 1_000, "REGULAR_MINUTES".to_owned(), Some(0)),
        ]
    );

    // A re-derivation that differs (a minute restated) is the next revision of the same day.
    let second = id("2026-09-14", 1);
    let restated = RegularSessionValueRow {
        regular_volume: 1_001,
        parts_gap: Some(1),
        ..minutes_day(&second, 1, Some(&on))
    };
    let both =
        regular_session_values_batch(&[minutes_day(&on, 0, None), restated]).expect("lineage");
    assert_eq!(commit(root.path(), PARTITION, &both, 1).expect("commit"), 2);
}

#[test]
fn the_daily_less_after_day_is_an_upper_bound_from_the_change_on() {
    let on = id("2026-09-14", 0);
    let row = RegularSessionValueRow {
        derivation: "DAILY_LESS_AFTER",
        regular_volume: 1_000,
        regular_value: None,
        parts_gap: None,
        regular_minutes: None,
        extended_minutes: Some(240),
        ..minutes_day(&on, 0, None)
    };
    regular_session_values_batch(&[row]).expect("a valid DAILY_LESS_AFTER day");
}

#[test]
fn a_row_that_is_not_this_datasets_is_refused() {
    let on = id("2026-09-14", 0);
    let before = id("2026-09-11", 0);
    let refused =
        |row: RegularSessionValueRow<'_>, field: &str| match regular_session_values_batch(&[row]) {
            Err(error) => assert!(error.to_string().contains(field), "{field}: {error}"),
            Ok(_) => panic!("{field} must be refused"),
        };
    // The daily bar is the day only before the change, and only as it is.
    refused(
        RegularSessionValueRow {
            derivation: "PRE_AFTER_MARKET",
            regular_volume: 1_034,
            parts_gap: None,
            ..minutes_day(&on, 0, None)
        },
        "derivation",
    );
    refused(
        RegularSessionValueRow {
            regular_volume: 899,
            ..pre_day(&before)
        },
        "regular_volume",
    );
    refused(
        RegularSessionValueRow {
            derivation: "REGULAR_MINUTES",
            regular_minutes: Some(381),
            ..pre_day(&before)
        },
        "derivation",
    );
    // REGULAR_MINUTES states its minutes; DAILY_LESS_AFTER is not over the daily and has none.
    refused(
        RegularSessionValueRow {
            regular_minutes: None,
            ..minutes_day(&on, 0, None)
        },
        "regular_minutes",
    );
    refused(
        RegularSessionValueRow {
            derivation: "DAILY_LESS_AFTER",
            regular_volume: 1_035,
            parts_gap: None,
            regular_minutes: None,
            ..minutes_day(&on, 0, None)
        },
        "regular_volume",
    );
    refused(
        RegularSessionValueRow {
            derivation: "DAILY",
            ..minutes_day(&on, 0, None)
        },
        "derivation",
    );
    // A KR rule, in won; nothing traded is no traded value; counts are never negative.
    let us = regular_session_value_id(SOURCE, "US", "NVDA", "2026-09-14", 0);
    refused(
        RegularSessionValueRow {
            market: "US",
            instrument_id: "NVDA",
            ..minutes_day(&us, 0, None)
        },
        "market",
    );
    refused(
        RegularSessionValueRow {
            currency: "USD",
            ..minutes_day(&on, 0, None)
        },
        "currency",
    );
    refused(
        RegularSessionValueRow {
            regular_volume: 0,
            parts_gap: Some(-1_000),
            ..minutes_day(&on, 0, None)
        },
        "regular_value",
    );
    refused(
        RegularSessionValueRow {
            extended_minutes: Some(-1),
            ..minutes_day(&on, 0, None)
        },
        "extended_minutes",
    );
    // The id is its fields', never a writer's own; the day is the session it names, made after it.
    refused(minutes_day("005930-0914", 0, None), "row_id");
    refused(
        RegularSessionValueRow {
            occurred_at_ns: CLOSED_ON + 86_400_000_000_000,
            ..minutes_day(&on, 0, None)
        },
        "occurred_at_ns",
    );
    refused(
        RegularSessionValueRow {
            available_at_ns: CLOSED_ON - 1,
            ..minutes_day(&on, 0, None)
        },
        "available_at_ns",
    );
}

#[test]
fn a_misplaced_or_orphan_row_never_becomes_a_generation() {
    let root = TempRoot::new("regular-session-values-refusals");
    let on = id("2026-09-14", 0);
    let batch = regular_session_values_batch(&[minutes_day(&on, 0, None)]).expect("a valid day");
    match commit(root.path(), "market=KR/period=2025", &batch, 0) {
        Err(LakeError::InvalidArgument { field, .. }) => assert!(field.contains("session_date")),
        other => panic!("another year's partition must be refused, got {other:?}"),
    }
    let second = id("2026-09-14", 1);
    let orphan = regular_session_values_batch(&[minutes_day(&second, 1, Some(&on))])
        .expect("row rules pass in isolation");
    match commit(root.path(), PARTITION, &orphan, 0) {
        Err(LakeError::InvalidArgument { field, .. }) => assert!(field.contains("supersedes")),
        other => panic!("an orphan restatement must be refused, got {other:?}"),
    }
}

/// The book reads a day from its admission on (ingested + its own 120 s grace, two runner probes
/// — not the daily values' 15 min), the highest revision so knowable; a day the producer did not
/// write is unknown.
#[test]
fn the_book_reads_a_day_point_in_time() {
    use chrono::NaiveDate;
    use stock_domain::market::MarketId;
    use stock_lake::regular_session_values::{
        REGULAR_SESSION_ADMISSION_DELAY_NS, RegularSessionValueBook,
    };

    const _: () = assert!(REGULAR_SESSION_ADMISSION_DELAY_NS == 120_000_000_000);
    let root = TempRoot::new("regular-session-values-book");
    let on = id("2026-09-14", 0);
    let second = id("2026-09-14", 1);
    let first_admitted = MADE + 1_000_000_000 + 120_000_000_000;
    let restated = RegularSessionValueRow {
        regular_volume: 1_001,
        parts_gap: Some(1),
        ingested_at_ns: MADE + 86_400_000_000_000,
        available_at_ns: MADE + 86_400_000_000_000,
        ..minutes_day(&second, 1, Some(&on))
    };
    let both =
        regular_session_values_batch(&[minutes_day(&on, 0, None), restated]).expect("lineage");
    assert_eq!(commit(root.path(), PARTITION, &both, 0).expect("commit"), 1);

    let mut book = RegularSessionValueBook::from_lake(Some(root.path().to_path_buf()));
    assert_eq!(
        book.refresh(&[MarketId::Kr]).expect("read"),
        [(PARTITION.to_owned(), 1)]
    );
    let session = NaiveDate::from_ymd_opt(2026, 9, 14).unwrap();
    let at = |cutoff: i64| {
        book.day(MarketId::Kr, "005930", session, cutoff)
            .map(|day| (day.volume, day.derivation, day.revision))
    };
    assert_eq!(at(first_admitted - 1), None, "not yet admitted");
    assert_eq!(at(first_admitted), Some((1_000, "REGULAR_MINUTES", 0)));
    assert_eq!(
        at(MADE + 86_400_000_000_000 + 120_000_000_000 - 1),
        Some((1_000, "REGULAR_MINUTES", 0)),
        "the restatement is not read before its own admission"
    );
    assert_eq!(
        at(MADE + 86_400_000_000_000 + 120_000_000_000),
        Some((1_001, "REGULAR_MINUTES", 1))
    );
    // A ticker or a session the producer did not write is unknown, never 0.
    assert_eq!(book.day(MarketId::Kr, "000660", session, i64::MAX), None);
    assert_eq!(
        book.day(
            MarketId::Kr,
            "005930",
            session.succ_opt().unwrap(),
            i64::MAX
        ),
        None
    );
    // Nothing moved: a second refresh reads nothing.
    assert_eq!(book.refresh(&[MarketId::Kr]).expect("read"), []);
}

/// The evening write (lead 46, 2026-10-12): a REGULAR_MINUTES day from the minutes alone, the
/// daily bar not committed yet — `daily_volume` and `parts_gap` NULL; the morning restates it as
/// the next revision with both. The daily bar's own derivations need it: PRE_AFTER_MARKET and
/// DAILY_LESS_AFTER without one are refused, and so is a gap without a daily volume.
#[test]
fn the_evening_day_states_the_minutes_alone_and_the_morning_restates_it() {
    let root = TempRoot::new("regular-session-values-evening");
    let on = id("2026-09-14", 0);
    let evening = RegularSessionValueRow {
        daily_volume: None,
        parts_gap: None,
        extended_minutes: None,
        ..minutes_day(&on, 0, None)
    };
    let batch = regular_session_values_batch(std::slice::from_ref(&evening)).expect("evening");
    assert_eq!(
        commit(root.path(), PARTITION, &batch, 0).expect("commit"),
        1
    );
    let second = id("2026-09-14", 1);
    let morning = RegularSessionValueRow {
        available_at_ns: MADE + 12 * 3_600_000_000_000,
        ingested_at_ns: MADE + 12 * 3_600_000_000_000,
        ..minutes_day(&second, 1, Some(&on))
    };
    assert_eq!(
        morning.regular_volume, evening.regular_volume,
        "the volume stays"
    );
    let both = regular_session_values_batch(&[evening.clone(), morning]).expect("lineage");
    assert_eq!(commit(root.path(), PARTITION, &both, 1).expect("commit"), 2);

    let refused =
        |row: RegularSessionValueRow<'_>, field: &str| match regular_session_values_batch(&[row]) {
            Err(error) => assert!(error.to_string().contains(field), "{field}: {error}"),
            Ok(_) => panic!("{field} must be refused"),
        };
    let before = id("2026-09-11", 0);
    refused(
        RegularSessionValueRow {
            daily_volume: None,
            ..pre_day(&before)
        },
        "daily_volume",
    );
    refused(
        RegularSessionValueRow {
            derivation: "DAILY_LESS_AFTER",
            daily_volume: None,
            parts_gap: None,
            regular_minutes: None,
            ..minutes_day(&on, 0, None)
        },
        "daily_volume",
    );
    refused(
        RegularSessionValueRow {
            daily_volume: None,
            ..minutes_day(&on, 0, None)
        },
        "parts_gap",
    );
}

/// One row per (day, revision): two statements of one revision — a volume changed inside it — are
/// refused, never one of them kept.
#[test]
fn two_volumes_under_one_revision_are_refused() {
    let on = id("2026-09-14", 0);
    let changed = RegularSessionValueRow {
        regular_volume: 1_001,
        parts_gap: Some(1),
        ..minutes_day(&on, 0, None)
    };
    match regular_session_values_batch(&[minutes_day(&on, 0, None), changed]) {
        Err(error) => assert!(
            error
                .to_string()
                .contains("already states this logical fact at revision 0"),
            "{error}"
        ),
        Ok(_) => panic!("two statements of one revision must be refused"),
    }
}
