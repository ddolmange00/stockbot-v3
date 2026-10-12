//! Golden: one `D1` bar per instrument and session date (`stock_lake::d1_session`, DAT-6 ·
//! DAT-13, lead decision 2026-10-04).
//!
//! The case the rule exists for is real: on 2024-01-02 (the year's first session — KRX opened
//! 10:00) the KR lake holds, for 912 instruments, the migrated history row labelled 09:00 and the
//! KRX board row labelled 10:00.

mod common;

use std::cell::Cell;
use std::sync::Arc;

use arrow::array::{ArrayRef, Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array};
use common::{TempRoot, rows_of, schema};
use stock_domain::market::MarketId;
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::d1_session::{
    MissingSessions, SessionReport, SessionRow, SourceBasis, SupersededGap, day_label, normalize,
    read_d1_partition, select, select_marked,
};
use stock_lake::reader::{Verify, read_partition};

const DATASET: &str = "bars";
const PARTITION: &str = "market=KR/tf=D1/period=2024-01";
/// 2024-01-02 09:00 KST — the migration's label for every KR session.
const OPEN_0900: i64 = 1_704_153_600_000_000_000;
/// 2024-01-02 10:00 KST — the calendar's open of the year's first session.
const OPEN_1000: i64 = 1_704_157_200_000_000_000;
/// 2024-01-03 09:00 KST.
const NEXT_0900: i64 = OPEN_0900 + 86_400_000_000_000;
/// The migrated rows' receipt (2026-09-18) and the board backfill's (2026-10-03).
const MIGRATED_AT: i64 = 1_789_713_653_882_800_000;
const BOARD_AT: i64 = 1_791_050_977_586_875_400;

#[derive(Clone, Copy)]
struct Row {
    instrument: &'static str,
    ts_ns: i64,
    close: i64,
    available: i64,
    source: &'static str,
    revision: u32,
}

fn row(
    instrument: &'static str,
    ts_ns: i64,
    close: i64,
    available: i64,
    source: &'static str,
) -> Row {
    Row {
        instrument,
        ts_ns,
        close,
        available,
        source,
        revision: 0,
    }
}

fn batch(rows: &[Row]) -> RecordBatch {
    batch_in("KR", rows)
}

/// [`batch`] of `market`'s rows.
fn batch_in(market: &str, rows: &[Row]) -> RecordBatch {
    let columns: Vec<ArrayRef> = vec![
        Arc::new(
            rows.iter()
                .map(|r| Some(r.instrument))
                .collect::<StringArray>(),
        ),
        Arc::new(rows.iter().map(|_| Some(market)).collect::<StringArray>()),
        Arc::new(rows.iter().map(|r| Some(r.ts_ns)).collect::<Int64Array>()),
        Arc::new(
            rows.iter()
                .map(|r| Some(r.close - 100))
                .collect::<Int64Array>(),
        ),
        Arc::new(
            rows.iter()
                .map(|r| Some(r.close + 200))
                .collect::<Int64Array>(),
        ),
        Arc::new(
            rows.iter()
                .map(|r| Some(r.close - 300))
                .collect::<Int64Array>(),
        ),
        Arc::new(rows.iter().map(|r| Some(r.close)).collect::<Int64Array>()),
        Arc::new(rows.iter().map(|_| Some(0_u8)).collect::<UInt8Array>()),
        Arc::new(
            rows.iter()
                .map(|r| Some(r.close * 10))
                .collect::<Int64Array>(),
        ),
        Arc::new(rows.iter().map(|_| None::<i64>).collect::<Int64Array>()),
        Arc::new(
            rows.iter()
                .map(|r| Some(r.available))
                .collect::<Int64Array>(),
        ),
        Arc::new(
            rows.iter()
                .map(|_| Some("HEALTHY"))
                .collect::<StringArray>(),
        ),
        Arc::new(rows.iter().map(|r| Some(r.source)).collect::<StringArray>()),
        Arc::new(
            rows.iter()
                .map(|r| Some(r.revision))
                .collect::<UInt32Array>(),
        ),
    ];
    RecordBatch::try_new(Arc::new(schema()), columns).expect("bars batch")
}

fn session_rows(rows: &[Row]) -> Vec<SessionRow<'_>> {
    rows.iter()
        .map(|r| SessionRow {
            instrument_id: r.instrument,
            ts_ns: r.ts_ns,
            revision: r.revision,
            available_ns: r.available,
            source_id: r.source,
            open: r.close - 100,
            high: r.close + 200,
            low: r.close - 300,
            close: r.close,
            price_scale: 0,
            volume: r.close * 10,
        })
        .collect()
}

/// `krx_daily_history` is the migration's source, everything else a raw print.
fn lineage(source: &str) -> SourceBasis {
    if source == "krx_daily_history" {
        SourceBasis::Migrated
    } else {
        SourceBasis::Raw
    }
}

#[test]
fn a_delayed_open_session_reads_its_raw_print_and_counts_the_migrated_drop() {
    let rows = [
        row(
            "000100",
            OPEN_0900,
            67_800,
            MIGRATED_AT,
            "krx_daily_history",
        ),
        row("000100", OPEN_1000, 67_800, BOARD_AT, "krx_openapi"),
        row("000100", NEXT_0900, 68_000, BOARD_AT, "krx_openapi"),
        row("000200", OPEN_0900, 5_000, MIGRATED_AT, "krx_daily_history"),
    ];
    let selection = select(MarketId::Kr, &session_rows(&rows), &lineage, None);
    assert_eq!(selection.keep, vec![false, true, true, true]);
    let report = &selection.report;
    assert_eq!(report.split_sessions, 1);
    assert_eq!(report.migrated_dropped, 1);
    assert_eq!(report.rows_dropped, 1);
    assert!(report.unknown.is_empty());
    assert_eq!(
        report
            .by_day
            .keys()
            .map(|d| stock_lake::d1_session::day_label(*d))
            .collect::<Vec<_>>(),
        vec!["2024-01-02".to_string()]
    );
    assert_eq!(
        report.by_sources.get("krx_daily_history -> krx_openapi"),
        Some(&1)
    );
}

#[test]
fn the_migrated_row_holds_the_session_until_the_raw_print_is_known() {
    let rows = [
        row(
            "000100",
            OPEN_0900,
            67_800,
            MIGRATED_AT,
            "krx_daily_history",
        ),
        row("000100", OPEN_1000, 67_800, BOARD_AT, "krx_openapi"),
    ];
    // Between the migration and the board backfill: the raw print is not known yet.
    let before = select(
        MarketId::Kr,
        &session_rows(&rows),
        &lineage,
        Some(BOARD_AT - 1),
    );
    assert_eq!(before.keep, vec![true, false]);
    assert_eq!(before.report.later_dropped, 1);
    assert_eq!(before.report.migrated_dropped, 0);
    // Once it is, it is the session's bar.
    let after = select(MarketId::Kr, &session_rows(&rows), &lineage, Some(BOARD_AT));
    assert_eq!(after.keep, vec![false, true]);
    assert_eq!(after.report.migrated_dropped, 1);
}

#[test]
fn two_raw_prints_that_disagree_leave_the_session_unknown() {
    let rows = [
        row("000100", OPEN_0900, 67_800, MIGRATED_AT, "kis_daily_raw"),
        row("000100", OPEN_1000, 67_900, BOARD_AT, "krx_openapi"),
        row("000100", NEXT_0900, 68_000, BOARD_AT, "krx_openapi"),
    ];
    let selection = select(MarketId::Kr, &session_rows(&rows), &lineage, None);
    assert_eq!(
        selection.keep,
        vec![false, false, true],
        "no winner is picked"
    );
    let report = &selection.report;
    assert_eq!(report.unknown.len(), 1);
    let unknown = &report.unknown[0];
    assert_eq!(unknown.instrument_id, "000100");
    assert_eq!(stock_lake::d1_session::day_label(unknown.day), "2024-01-02");
    assert_eq!(
        unknown.labels,
        vec![
            (OPEN_0900, "kis_daily_raw".to_string()),
            (OPEN_1000, "krx_openapi".to_string())
        ]
    );
    assert!(unknown.reason.contains("disagree"), "{}", unknown.reason);
    assert_eq!(report.rows_dropped, 2);
}

#[test]
fn two_raw_prints_that_agree_keep_the_one_known_first() {
    let rows = [
        row("000100", OPEN_1000, 67_800, BOARD_AT, "krx_openapi"),
        row("000100", OPEN_0900, 67_800, MIGRATED_AT, "kis_daily_raw"),
    ];
    let selection = select(MarketId::Kr, &session_rows(&rows), &lineage, None);
    assert_eq!(selection.keep, vec![false, true]);
    assert_eq!(selection.report.agreeing_dropped, 1);
    assert!(selection.report.unknown.is_empty());
}

#[test]
fn a_kept_chain_keeps_every_revision_and_an_unknown_lineage_is_no_raw_print() {
    let mut corrected = row("000100", OPEN_1000, 67_900, BOARD_AT + 10, "krx_openapi");
    corrected.revision = 1;
    let rows = [
        row(
            "000100",
            OPEN_0900,
            67_800,
            MIGRATED_AT,
            "krx_daily_history",
        ),
        row("000100", OPEN_1000, 67_800, BOARD_AT, "krx_openapi"),
        corrected,
    ];
    let selection = select(MarketId::Kr, &session_rows(&rows), &lineage, None);
    assert_eq!(selection.keep, vec![false, true, true]);
    // The lineage cannot tell the sources apart: the two values are two unclassified prints.
    let unknown_lineage = |_: &str| SourceBasis::Unknown;
    let blind = select(MarketId::Kr, &session_rows(&rows), &unknown_lineage, None);
    assert_eq!(blind.keep, vec![false, false, false]);
    assert_eq!(blind.report.unknown.len(), 1);
}

#[test]
fn a_clean_read_is_untouched_and_never_reads_the_lineage() {
    let rows = [
        row("000100", OPEN_1000, 67_800, BOARD_AT, "krx_openapi"),
        row("000100", NEXT_0900, 68_000, BOARD_AT, "krx_openapi"),
    ];
    let asked = Cell::new(0);
    let marked = Cell::new(0);
    let (out, report) = normalize(
        MarketId::Kr,
        vec![batch(&rows)],
        &mut || {
            asked.set(asked.get() + 1);
            Ok(Box::new(lineage))
        },
        &mut || {
            marked.set(marked.get() + 1);
            Ok(MissingSessions::default())
        },
        None,
    )
    .expect("normalize");
    assert_eq!(
        asked.get(),
        0,
        "no split session or mixed chain, no lineage read"
    );
    assert_eq!(marked.get(), 0, "no rule 7 candidate, no manifest read");
    assert_eq!(report, SessionReport::default());
    assert_eq!(rows_of(&out).len(), 2);
}

fn commit(root: &std::path::Path, batches: &[RecordBatch], prev: u64, lineage: &[&str]) {
    commit_to(root, PARTITION, batches, prev, lineage);
}

/// [`commit`] into `partition`.
fn commit_to(
    root: &std::path::Path,
    partition: &str,
    batches: &[RecordBatch],
    prev: u64,
    lineage: &[&str],
) {
    let lineage: Vec<String> = lineage.iter().map(|s| (*s).to_string()).collect();
    commit_partition(&CommitRequest {
        root,
        dataset: DATASET,
        partition,
        batches,
        schema_version: stock_lake::schema::BARS_V1,
        key_columns: &["instrument_id", "ts_ns", "revision"],
        expected_prev: prev,
        writer_id: "golden-d1-session",
        source_revisions: &lineage,
        heartbeat_rows: None,
    })
    .expect("commit");
}

/// The lake as it is: generation 1 = the migration (09:00 rows), generation 2 = the KRX board
/// backfill that added a 10:00 row beside one of them.
#[test]
fn the_lake_read_resolves_the_split_session_from_the_migration_lineage() {
    let temp = TempRoot::new("d1-session");
    let root = temp.path();
    let migrated = batch(&[
        row(
            "000100",
            OPEN_0900,
            67_800,
            MIGRATED_AT,
            "krx_daily_history",
        ),
        row(
            "000100",
            NEXT_0900,
            68_000,
            MIGRATED_AT,
            "krx_daily_history",
        ),
        row("000200", OPEN_0900, 5_000, MIGRATED_AT, "krx_daily_history"),
    ]);
    commit(
        root,
        std::slice::from_ref(&migrated),
        0,
        &["id-scheme:raw", "legacy-chart-series:bars_kr"],
    );
    let board = batch(&[row("000100", OPEN_1000, 67_800, BOARD_AT, "krx_openapi")]);
    commit(
        root,
        &[migrated, board],
        1,
        &[
            "coverage:D1:2024-01-02:krx_openapi:ALL",
            "id-scheme:raw",
            "legacy-chart-series:bars_kr",
        ],
    );

    let raw = read_partition(root, DATASET, PARTITION, Verify::Sha256).expect("raw read");
    assert_eq!(rows_of(&raw.batches).len(), 4, "the lake keeps both rows");

    let read = read_d1_partition(root, DATASET, PARTITION, Verify::Sha256, None).expect("read");
    let kept: Vec<(String, i64)> = rows_of(&read.outcome.batches)
        .into_iter()
        .map(|(id, ts, _, _)| (id, ts))
        .collect();
    assert_eq!(
        kept,
        vec![
            ("000100".to_string(), NEXT_0900),
            ("000200".to_string(), OPEN_0900),
            ("000100".to_string(), OPEN_1000),
        ]
    );
    assert_eq!(read.sessions.split_sessions, 1);
    assert_eq!(read.sessions.migrated_dropped, 1);
    assert_eq!(read.sessions.rows_dropped, 1);

    // As of an instant before the board backfill, the migrated row is the session.
    let then = read_d1_partition(root, DATASET, PARTITION, Verify::Sha256, Some(BOARD_AT - 1))
        .expect("read then");
    assert!(
        rows_of(&then.outcome.batches)
            .iter()
            .any(|(id, ts, _, _)| id == "000100" && *ts == OPEN_0900)
    );
    assert_eq!(then.sessions.later_dropped, 1);
}

/// Rule 6: a chain whose value (top visible revision) traded nothing leaves the
/// view and is listed as a no-trade session — a fact, not a split or a gap; a
/// later revision that traded wins, and a read before it was known sees the
/// no-trade session.
#[test]
fn a_session_nothing_traded_in_is_no_bar_but_a_known_no_trade_session() {
    let rows = [
        row("005930", OPEN_0900, 70_000, BOARD_AT, "krx_board"),
        row("005930", NEXT_0900, 70_100, BOARD_AT, "krx_board"),
        Row {
            revision: 1,
            ..row("005930", NEXT_0900, 70_200, BOARD_AT + 10, "krx_board")
        },
        row("000660", OPEN_0900, 120_000, BOARD_AT, "krx_board"),
    ];
    let mut rows = session_rows(&rows);
    rows[0].volume = 0; // the previous close carried forward, nothing traded
    rows[1].volume = 0; // r0 untraded, r1 (a correction) traded
    let now = select(MarketId::Kr, &rows, &lineage, None);
    assert_eq!(now.keep, vec![false, true, true, true]);
    assert_eq!(now.report.no_trade_rows, 1);
    let days: Vec<(String, String)> = now
        .report
        .no_trade
        .iter()
        .map(|s| {
            (
                s.instrument_id.clone(),
                stock_lake::d1_session::day_label(s.day),
            )
        })
        .collect();
    assert_eq!(days, vec![("005930".to_string(), "2024-01-02".to_string())]);
    assert!(now.report.is_clean(), "no split session");
    assert!(!now.keeps_all());
    // Before the traded revision was known, 01-03 was a no-trade session too.
    let then = select(MarketId::Kr, &rows, &lineage, Some(BOARD_AT + 5));
    assert_eq!(then.keep, vec![false, false, false, true]);
    assert_eq!(then.report.no_trade.len(), 2);
    // A partition with no zero volume is untouched.
    let one = [row("000660", OPEN_0900, 120_000, BOARD_AT, "krx_board")];
    let traded = session_rows(&one);
    let clean = select(MarketId::Kr, &traded, &lineage, None);
    assert!(clean.keeps_all() && clean.report.no_trade.is_empty());
}

/// C0 (owner decision 2026-10-11): a raw print that corrected a migrated row is that bar's next
/// revision — one chain, never two prints of a session that disagree. The chain is kept whole at
/// every instant (which revision an instant reads is the reader's: the latest received by then).
#[test]
fn a_raw_correction_of_a_migrated_row_is_one_chain_at_every_instant() {
    let mut corrected = row("000100", OPEN_0900, 67_900, BOARD_AT, "krx_openapi");
    corrected.revision = 1;
    let rows = [
        row(
            "000100",
            OPEN_0900,
            67_800,
            MIGRATED_AT,
            "krx_daily_history",
        ),
        corrected,
    ];
    for as_of in [None, Some(BOARD_AT - 1), Some(BOARD_AT)] {
        let selection = select(MarketId::Kr, &session_rows(&rows), &lineage, as_of);
        assert_eq!(selection.keep, vec![true, true], "{as_of:?}");
        assert!(selection.report.unknown.is_empty(), "{as_of:?}");
        assert_eq!(selection.report.split_sessions, 0, "{as_of:?}");
    }
}

const US_JUNE: &str = "market=US/tf=D1/period=2024-06";
/// 2024-06-11 09:30 EDT, and the two sessions after it.
const US_0611: i64 = 1_718_112_600_000_000_000;
const US_0612: i64 = US_0611 + 86_400_000_000_000;
const US_0613: i64 = US_0612 + 86_400_000_000_000;
/// The yfinance ledger migration's receipt (2026-09-05) and the Tiingo raw backfill's (C0,
/// 2026-10-12 KST).
const YF_AT: i64 = 1_788_566_400_000_000_000;
const TIINGO_AT: i64 = 1_791_740_090_000_000_000;
const YF_LEGACY: &str = "legacy-chart-series:us_market_ohlcv_history:2024-06:0123456789abcdef";

/// SB-18(1) (C0, lead 2026-10-12): the Tiingo raw backfill corrected a lane's migrated yfinance
/// history session by session (`tiingo_eod` revision 1 over the `yfinance_adjusted_history` row),
/// and where Tiingo had no usable row it left the session `MISSING` — the migrated row is all the
/// session holds. Generation 1 = the ledger migration; generation 2 = the backfill: NUWE 06-11
/// corrected, 06-12 left `MISSING`, 06-13 re-observed at the same value (no row, no marker);
/// AAPL 06-12 `MISSING` from another writer, AAPL never corrected.
///
/// Rule 7 (`d1-session.2026-10-12.2`): NUWE 06-12 is a gap — before it (the golden recorded first,
/// `d1-session.2026-10-07.1`) every chain stayed and 06-12 read the migrated row between the
/// lane's raw prints, a row on another price basis wherever yfinance's adjustment and the
/// ledger's disagree (the 2026-10-12 desk check's spikes). 06-13 (re-observed, no marker) and
/// AAPL (never corrected) stay, and a read before the correction was received is unchanged.
#[test]
fn a_migrated_session_the_raw_backfill_left_missing_beside_its_corrections() {
    let temp = TempRoot::new("d1-session-c0");
    let root = temp.path();
    let yf = |instrument: &'static str, ts_ns: i64, close: i64| {
        row(instrument, ts_ns, close, YF_AT, "yfinance_adjusted_history")
    };
    let migrated = batch_in(
        "US",
        &[
            yf("AAPL", US_0612, 2_150_000),
            yf("NUWE", US_0611, 10_501_970),
            yf("NUWE", US_0612, 10_400_000),
            yf("NUWE", US_0613, 10_300_000),
        ],
    );
    commit_to(
        root,
        US_JUNE,
        std::slice::from_ref(&migrated),
        0,
        &["id-scheme:raw", YF_LEGACY],
    );
    let correction = batch_in(
        "US",
        &[Row {
            revision: 1,
            ..row("NUWE", US_0611, 71_400, TIINGO_AT, "tiingo_eod")
        }],
    );
    commit_to(
        root,
        US_JUNE,
        &[migrated, correction],
        1,
        &[
            "bar-status:D1:2024-06-12:MISSING:AAPL",
            "bar-status:D1:2024-06-12:MISSING:NUWE",
            "coverage:D1:2024-06-11:tiingo_eod:LISTED:1:0123456789abcdef",
            "coverage:D1:2024-06-12:tiingo_eod:LISTED:1:0123456789abcdef",
            "coverage:D1:2024-06-13:tiingo_eod:LISTED:1:0123456789abcdef",
            "id-scheme:raw",
            YF_LEGACY,
        ],
    );

    let read = read_d1_partition(root, DATASET, US_JUNE, Verify::Sha256, None).expect("read");
    let mut kept: Vec<(String, i64, u32)> = rows_of(&read.outcome.batches)
        .into_iter()
        .map(|(id, ts, _, revision)| (id, ts, revision))
        .collect();
    kept.sort();
    assert_eq!(
        kept,
        vec![
            ("AAPL".to_string(), US_0612, 0),
            ("NUWE".to_string(), US_0611, 0),
            ("NUWE".to_string(), US_0611, 1),
            ("NUWE".to_string(), US_0613, 0),
        ]
    );
    let june_12 = i64::from(stock_domain::canonical::date32_from_iso("2024-06-12").expect("date"));
    assert_eq!(
        read.sessions,
        SessionReport {
            superseded_gaps: vec![SupersededGap {
                instrument_id: "NUWE".to_string(),
                day: june_12,
            }],
            superseded_gap_rows: 1,
            ..SessionReport::default()
        }
    );
    assert_eq!(
        day_label(read.sessions.superseded_gaps[0].day),
        "2024-06-12"
    );

    // Before the correction was received the lane is the migrated history alone.
    let then = read_d1_partition(root, DATASET, US_JUNE, Verify::Sha256, Some(TIINGO_AT - 1))
        .expect("read then");
    assert_eq!(rows_of(&then.outcome.batches).len(), 5);
    assert_eq!(then.sessions, SessionReport::default());
}

/// Rule 7 before rule 6: a migrated session a corrected lane's raw source left missing is a gap
/// even when the migrated row says nothing traded (yfinance rounds a compounded reverse split's
/// volume to 0 — no fact of a session without trades); a lane that holds no raw correction keeps
/// its migrated rows, marker or not; only a correction visible at the read instant counts; and
/// without the markers ([`select`]) rule 7 states no session missing.
#[test]
fn rule_7_reads_a_gap_before_rule_6_and_only_in_a_visibly_corrected_lane() {
    let us_lineage = |source: &str| {
        if source == "yfinance_adjusted_history" {
            SourceBasis::Migrated
        } else {
            SourceBasis::Raw
        }
    };
    let yf = |instrument: &'static str, ts_ns: i64, close: i64| {
        row(instrument, ts_ns, close, YF_AT, "yfinance_adjusted_history")
    };
    let fixture = [
        yf("NUWE", US_0611, 10_501_970),
        Row {
            revision: 1,
            ..row("NUWE", US_0611, 71_400, TIINGO_AT, "tiingo_eod")
        },
        yf("NUWE", US_0612, 10_400_000),
        yf("PPCB", US_0612, 3_000),
    ];
    let mut rows = session_rows(&fixture);
    rows[2].volume = 0; // yfinance's volume, rounded to 0
    let missing = MissingSessions::from_lineage(&[
        "bar-status:D1:2024-06-12:MISSING:NUWE".to_string(),
        "bar-status:D1:2024-06-12:MISSING:PPCB".to_string(),
        "coverage:D1:2024-06-12:tiingo_eod:LISTED:2:0123456789abcdef".to_string(),
    ]);
    let now = select_marked(MarketId::Us, &rows, &us_lineage, &missing, None);
    assert_eq!(now.keep, vec![true, true, false, true]);
    assert_eq!(now.report.superseded_gap_rows, 1);
    assert_eq!(now.report.superseded_gaps.len(), 1);
    assert!(
        now.report.no_trade.is_empty(),
        "a gap, not a no-trade session"
    );
    // Before the correction was known the lane is uncorrected: the zero-volume row is rule 6's.
    let then = select_marked(
        MarketId::Us,
        &rows,
        &us_lineage,
        &missing,
        Some(TIINGO_AT - 1),
    );
    assert_eq!(then.keep, vec![true, true, false, true]);
    assert!(then.report.superseded_gaps.is_empty());
    assert_eq!(then.report.no_trade.len(), 1);
    // No markers known: nothing is stated missing.
    let unmarked = select(MarketId::Us, &rows, &us_lineage, None);
    assert!(unmarked.report.superseded_gaps.is_empty());
    assert_eq!(unmarked.report.no_trade.len(), 1);
}

/// SB-31: the lineage walk (earlier generations' files) is paid only when a
/// mixed-chain instrument has a session the markers state missing — a partition
/// with a correction but no such marker reads the manifest once and not the
/// lineage, and reads the same; with the marker the gap is as before.
#[test]
fn the_lineage_is_read_only_for_a_possible_rule_7_gap() {
    let yf = |instrument: &'static str, ts_ns: i64, close: i64| {
        row(instrument, ts_ns, close, YF_AT, "yfinance_adjusted_history")
    };
    let rows = [
        yf("NUWE", US_0611, 10_501_970),
        Row {
            revision: 1,
            ..row("NUWE", US_0611, 71_400, TIINGO_AT, "tiingo_eod")
        },
        yf("NUWE", US_0612, 10_400_000),
        yf("PPCB", US_0612, 3_000),
    ];
    let run = |entries: &[&str]| {
        let asked = Cell::new(0);
        let marked = Cell::new(0);
        let entries: Vec<String> = entries.iter().map(|e| (*e).to_string()).collect();
        let (out, report) = normalize(
            MarketId::Us,
            vec![batch_in("US", &rows)],
            &mut || {
                asked.set(asked.get() + 1);
                Ok(Box::new(|source: &str| {
                    if source == "yfinance_adjusted_history" {
                        SourceBasis::Migrated
                    } else {
                        SourceBasis::Raw
                    }
                }))
            },
            &mut || {
                marked.set(marked.get() + 1);
                Ok(MissingSessions::from_lineage(&entries))
            },
            None,
        )
        .expect("normalize");
        (rows_of(&out).len(), report, asked.get(), marked.get())
    };
    // A marker for the lane that holds no correction only: no possible gap, no lineage read.
    let (kept, report, asked, marked) = run(&["bar-status:D1:2024-06-12:MISSING:PPCB"]);
    assert_eq!((kept, asked, marked), (4, 0, 1));
    assert_eq!(report, SessionReport::default());
    // The corrected lane's session stated missing: the lineage is read and the gap listed.
    let (kept, report, asked, marked) = run(&[
        "bar-status:D1:2024-06-12:MISSING:NUWE",
        "bar-status:D1:2024-06-12:MISSING:PPCB",
    ]);
    assert_eq!((kept, asked, marked), (3, 1, 1));
    assert_eq!(report.superseded_gap_rows, 1);
    assert_eq!(day_label(report.superseded_gaps[0].day), "2024-06-12");
}
