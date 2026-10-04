//! Golden: a `D1` writer cannot add a second bar for a session it already holds under another
//! label (`stock_data::bars_ingest::snapshot`, DAT-6 · lead decision 2026-10-04: a daily bar's
//! identity is `(instrument, session date)`).

use stock_data::bars_ingest::IngestError;
use stock_data::bars_ingest::merge::{BarRecord, RowSlot};
use stock_data::bars_ingest::snapshot::{CommittedGeneration, SnapshotRequest, plan_snapshot};

/// 2024-01-02 09:00 KST (the migration's label) and 10:00 KST (the calendar's open that day).
const OPEN_0900: i64 = 1_704_153_600_000_000_000;
const OPEN_1000: i64 = 1_704_157_200_000_000_000;
const DAY: i64 = 86_400_000_000_000;

fn record(instrument: &str, ts_ns: i64, close: i64, source: &str) -> RowSlot {
    RowSlot::Row(BarRecord {
        instrument_id: instrument.to_string(),
        market: "KR".to_string(),
        ts_ns,
        open: close,
        high: close,
        low: close,
        close,
        price_scale: 0,
        volume: 1_000,
        turnover: None,
        pit_available_at_ns: ts_ns + DAY,
        quality: "HEALTHY".to_string(),
        source_id: source.to_string(),
        revision: 0,
    })
}

fn committed(rows: Vec<RowSlot>) -> CommittedGeneration {
    CommittedGeneration {
        generation: 1,
        rows,
        source_revisions: vec![
            "id-scheme:raw".to_string(),
            "legacy-chart-series:bars_kr".to_string(),
        ],
        quarantined: Vec::new(),
    }
}

fn plan(
    timeframe: &str,
    rows: &[RowSlot],
    current: Option<i64>,
    held: Option<&CommittedGeneration>,
) -> Result<usize, IngestError> {
    let revisions = vec!["krx_openapi:2024-01-02".to_string()];
    let request = SnapshotRequest {
        timeframe,
        date_iso: "2024-01-02",
        day_ts: OPEN_1000,
        rows,
        revisions: &revisions,
        current,
        id_scheme: "raw",
        coverage: None,
        statuses: &[],
        extra_markers: &[],
    };
    plan_snapshot(&request, held).map(|plan| plan.added_rows)
}

#[test]
fn a_session_held_under_the_migration_label_refuses_a_second_bar() {
    let held = committed(vec![record(
        "000100",
        OPEN_0900,
        67_800,
        "krx_daily_history",
    )]);
    let board = [record("000100", OPEN_1000, 67_800, "krx_openapi")];
    match plan("D1", &board, Some(1), Some(&held)) {
        Err(IngestError::Conflict(message)) => {
            assert!(message.contains("2024-01-02"), "{message}");
            assert!(message.contains("krx_daily_history"), "{message}");
        }
        other => panic!("a second bar for a held session must be refused: {other:?}"),
    }
    // Another instrument's first bar of that session goes in.
    let other = [record("000200", OPEN_1000, 5_000, "krx_openapi")];
    assert_eq!(
        plan("D1", &other, Some(1), Some(&held)).expect("new session"),
        1
    );
    // The held label itself is a re-observation, not a second bar.
    let same = [record("000100", OPEN_0900, 67_800, "krx_daily_history")];
    assert_eq!(
        plan("D1", &same, Some(1), Some(&held)).expect("re-observation"),
        0
    );
}

#[test]
fn one_collection_cannot_carry_a_session_under_two_labels() {
    let rows = [
        record("000100", OPEN_0900, 67_800, "krx_openapi"),
        record("000100", OPEN_1000, 67_800, "krx_openapi"),
    ];
    assert!(matches!(
        plan("D1", &rows, None, None),
        Err(IngestError::Conflict(_))
    ));
}

#[test]
fn a_partition_already_split_takes_a_bar_at_either_held_label() {
    // A generation written before the check holds the session twice; a correction of the board
    // print (same label, same source, later receipt) is still a correction.
    let held = committed(vec![
        record("000100", OPEN_0900, 67_800, "krx_daily_history"),
        record("000100", OPEN_1000, 67_800, "krx_openapi"),
    ]);
    let RowSlot::Row(mut corrected) = record("000100", OPEN_1000, 67_900, "krx_openapi") else {
        unreachable!()
    };
    corrected.pit_available_at_ns += 1;
    assert_eq!(
        plan("D1", &[RowSlot::Row(corrected)], Some(1), Some(&held)).expect("correction"),
        1
    );
}

#[test]
fn an_intraday_partition_is_not_a_session_key() {
    let held = committed(vec![record("000100", OPEN_0900, 67_800, "kis_minute")]);
    let next_minute = [record(
        "000100",
        OPEN_0900 + 60_000_000_000,
        67_900,
        "kis_minute",
    )];
    assert_eq!(
        plan("M1", &next_minute, Some(1), Some(&held)).expect("minute bars"),
        1
    );
}
