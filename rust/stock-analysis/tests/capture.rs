//! `stock_analysis::capture` end to end on a synthetic canonical lake, a runner state directory
//! (`runtime.sqlite` with the day's records and lot rows it reads) and the analysis lake it
//! commits to (TRADING-PIPELINE §16 B).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{ArrayRef, Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array};
use chrono::{NaiveDate, TimeZone};
use rusqlite::{Connection, params};
use stock_analysis::capture::{self, Stage};
use stock_domain::arrow_schema::{Timeframe, bars_schema};
use stock_domain::market::MarketId;
use stock_lake::commit::{CommitRequest, commit_partition};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path =
            std::env::temp_dir().join(format!("sa-cap-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&path).expect("temp dir");
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `h:m` KST of `day` as UTC ns.
fn kst(day: NaiveDate, h: u32, m: u32) -> i64 {
    chrono_tz::Asia::Seoul
        .from_local_datetime(&day.and_hms_opt(h, m, 0).unwrap())
        .single()
        .unwrap()
        .timestamp_nanos_opt()
        .unwrap()
}

fn d(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 9, day).unwrap()
}

fn date32(day: NaiveDate) -> i32 {
    stock_analysis::time::date32(day)
}

/// (instrument, previous close 09-10, close 09-11), KRW at scale 0.
const LANES: [(&str, i64, i64); 7] = [
    ("000001", 10_000, 12_000), // +20 % — a watched candidate refused
    ("000002", 10_000, 11_600), // +16 % — no candidate, excluded by the universe gate
    ("000003", 10_000, 10_500), // +5 % — not a mover
    ("000004", 10_000, 11_800), // +18 % — held since the day before
    ("000005", 10_000, 11_700), // +17 % — entered in the session
    ("000006", 10_000, 14_000), // +40 % — beyond the KR limit: the view cuts it, not a move
    ("000007", 10_000, 11_900), // +19 % — no candidate, no observation: the setup verdict
];

fn write_bars(lake: &Path) {
    let mut rows: Vec<(String, NaiveDate, i64)> = Vec::new();
    for (id, prev, close) in LANES {
        rows.push((id.to_owned(), d(10), prev));
        rows.push((id.to_owned(), d(11), close));
    }
    let n = rows.len();
    let i64s = |f: &dyn Fn(&(String, NaiveDate, i64)) -> i64| -> ArrayRef {
        Arc::new(Int64Array::from_iter_values(rows.iter().map(f)))
    };
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from_iter_values(
            rows.iter().map(|r| r.0.clone()),
        )),
        Arc::new(StringArray::from_iter_values(std::iter::repeat_n("KR", n))),
        i64s(&|r| kst(r.1, 9, 0)),
        i64s(&|r| r.2),
        i64s(&|r| r.2),
        i64s(&|r| r.2),
        i64s(&|r| r.2),
        Arc::new(UInt8Array::from_iter_values(std::iter::repeat_n(0u8, n))),
        i64s(&|_| 100_000),
        Arc::new(Int64Array::from_iter(
            rows.iter().map(|r| Some(r.2 * 100_000)),
        )),
        i64s(&|r| kst(r.1, 18, 0)),
        Arc::new(StringArray::from_iter_values(std::iter::repeat_n(
            "HEALTHY", n,
        ))),
        Arc::new(StringArray::from_iter_values(std::iter::repeat_n(
            "krx_openapi",
            n,
        ))),
        Arc::new(UInt32Array::from_iter_values(std::iter::repeat_n(0u32, n))),
    ];
    let batch =
        RecordBatch::try_new(Arc::new(bars_schema(Timeframe::D1)), columns).expect("bars batch");
    commit_partition(&CommitRequest {
        root: lake,
        dataset: "bars",
        partition: "market=KR/tf=D1/period=2026-09",
        batches: &[batch],
        schema_version: "bars.v1",
        key_columns: &["instrument_id", "ts_ns", "revision"],
        expected_prev: 0,
        writer_id: "test",
        source_revisions: &["id-scheme:raw".to_string()],
        heartbeat_rows: None,
    })
    .expect("commit bars");
}

/// A runner lot id: `lot:<candidate>@<entry ns>#<account>`.
fn lot(id: &str, at: i64) -> String {
    format!("lot:{id}:S04_SWING_BREAKOUT@1.8.0:D1_BREAKOUT:DAYS:1@{at}#KR-PAPER-1")
}

/// A runner state directory: the day's records and the lot rows (generation 29), only the
/// columns `capture` reads. `active_in_session` = the runner left its records on 09-11 (the A/B
/// rows, the C names and an entry); otherwise they are the day before's.
fn runtime_state(dir: &Path, active_in_session: bool) {
    std::fs::create_dir_all(dir).unwrap();
    let conn = Connection::open(dir.join("runtime.sqlite")).unwrap();
    conn.execute_batch(
        "CREATE TABLE candidate_day (session TEXT, market TEXT, symbol TEXT, strategy TEXT,
           first_seen_ns INTEGER, scenario_json TEXT, last_grade TEXT);
         CREATE TABLE candidate_day_names (session TEXT, market TEXT, grade TEXT,
           symbols_json TEXT);
         CREATE TABLE lot_note (lot_id TEXT, market TEXT, symbol TEXT, kind TEXT, at_ns INTEGER);
         CREATE TABLE position_state (lot_id TEXT, instrument_id TEXT, state_json TEXT);",
    )
    .unwrap();
    let day = if active_in_session { d(11) } else { d(10) };
    let session = day.format("%Y-%m-%d").to_string();
    // 000001: an A row with its scenario, never entered.
    conn.execute(
        "INSERT INTO candidate_day VALUES (?1, 'KR', '000001', 'S04_SWING_BREAKOUT', ?2, ?3, NULL)",
        params![session, kst(day, 8, 30), r#"{"E": "11900"}"#],
    )
    .unwrap();
    // 000003 (not a mover) and a US row: read, not reported.
    conn.execute(
        "INSERT INTO candidate_day VALUES (?1, 'US', '000002', 'S04_SWING_BREAKOUT', ?2, NULL, NULL)",
        params![session, kst(day, 8, 30)],
    )
    .unwrap();
    // 000002: a C name of the session.
    conn.execute(
        "INSERT INTO candidate_day_names VALUES (?1, 'KR', 'C', '[\"000002\", \"000003\"]')",
        params![session],
    )
    .unwrap();
    // 000004: entered 09-10 (its note), still open.
    let held = lot("000004", kst(d(10), 9, 31));
    conn.execute(
        "INSERT INTO lot_note VALUES (?1, 'KR', '000004', 'ENTRY', ?2)",
        params![held, kst(d(10), 9, 31)],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO position_state VALUES (?1, '000004', '{\"phase\": \"OPEN\"}')",
        params![held],
    )
    .unwrap();
    // 000005: a lot row only (entered before the notes existed): in the session when the runner
    // is active in it, else the day before.
    let entered = kst(day, 9, 31);
    conn.execute(
        "INSERT INTO position_state VALUES (?1, '000005', '{\"phase\": \"OPEN\"}')",
        params![lot("000005", entered)],
    )
    .unwrap();
    // 000007: entered 09-08, closed 09-09 — not held on 09-11, no other record.
    let closed = lot("000007", kst(d(8), 9, 31));
    conn.execute(
        "INSERT INTO lot_note VALUES (?1, 'KR', '000007', 'ENTRY', ?2), (?1, 'KR', '000007', 'EXIT', ?3)",
        params![closed, kst(d(8), 9, 31), kst(d(9), 10, 0)],
    )
    .unwrap();
}

#[test]
fn each_mover_gets_its_deepest_stage_and_the_cause_short_of_an_entry() {
    let tmp = TempDir::new("stages");
    let canonical = tmp.0.join("canonical");
    let analysis = tmp.0.join("analysis");
    let state = tmp.0.join("state");
    write_bars(&canonical);
    runtime_state(&state, true);
    let session = date32(d(11));
    let now = kst(d(11), 20, 0);
    let run = capture::run(
        &canonical,
        MarketId::Kr,
        session,
        std::slice::from_ref(&state),
        now,
    )
    .unwrap();
    let rows: BTreeMap<&str, &capture::CaptureRow> = run
        .rows
        .iter()
        .map(|row| (row.instrument_id.as_str(), row))
        .collect();
    assert_eq!(
        rows.keys().copied().collect::<Vec<_>>(),
        ["000001", "000002", "000004", "000005", "000007"],
        "the movers over 15 %, the +40 % one excluded"
    );
    assert!(
        run.excluded
            .iter()
            .any(|(id, why)| id == "000006" && why == "CUT_BEFORE_SESSION"),
        "{:?}",
        run.excluded
    );
    let watched = rows["000001"];
    assert_eq!(watched.stage, Stage::Watch);
    assert_eq!(watched.cause_source.as_deref(), Some("DAY_RECORD"));
    assert_eq!(watched.cause_code.as_deref(), Some("AB_NOT_ENTERED"));
    assert_eq!(
        watched.candidate_id.as_deref(),
        Some("000001:S04_SWING_BREAKOUT")
    );
    assert_eq!(watched.watch_at_ns, Some(kst(d(11), 8, 30)));
    assert!((watched.change_pct - 20.0).abs() < 1e-9);
    let named = rows["000002"];
    assert_eq!(
        named.stage,
        Stage::Candidate,
        "a C name; the US row of the same code is not this market's"
    );
    assert_eq!(named.candidate_id, None);
    assert_eq!(named.cause_source.as_deref(), Some("DAY_RECORD"));
    assert_eq!(named.cause_code.as_deref(), Some("GRADE_NOT_ADMITTED:C"));
    let held = rows["000004"];
    assert_eq!(held.stage, Stage::Held);
    assert_eq!(held.cause_code, None);
    assert_eq!(
        held.held_lot.as_deref(),
        Some(lot("000004", kst(d(10), 9, 31)).as_str())
    );
    assert_eq!(held.held_since_ns, Some(kst(d(10), 9, 31)));
    let entered = rows["000005"];
    assert_eq!(entered.stage, Stage::Entry);
    assert_eq!(entered.entry_at_ns, Some(kst(d(11), 9, 31)));
    assert_eq!(
        entered.entry_intent.as_deref(),
        Some(lot("000005", kst(d(11), 9, 31)).as_str())
    );
    let scanned = rows["000007"];
    assert_eq!(scanned.stage, Stage::None);
    assert_eq!(scanned.cause_source.as_deref(), Some("SETUP_SCAN"));
    assert!(
        scanned
            .cause_code
            .as_deref()
            .is_some_and(|code| code.starts_with("SETUPS_UNJUDGED:")),
        "two bars cannot be judged: {:?}",
        scanned.cause_code
    );
    assert!(run.rows.iter().all(|row| row.runner_seen));

    // Committed, read back row for row; a second commit of the same content writes nothing.
    let report = capture::commit(&analysis, "KR", session, &run).unwrap();
    assert!(report.written);
    let back = capture::read_session(&analysis, "KR", session)
        .unwrap()
        .unwrap();
    assert_eq!(back, run.rows);
    assert!(
        !capture::commit(&analysis, "KR", session, &run)
            .unwrap()
            .written
    );
    let range = capture::read_range(&analysis, "KR", session - 3, session).unwrap();
    assert_eq!(range.len(), 1);
    assert_eq!(range[0].0, d(11));
}

#[test]
fn a_session_without_a_runner_trace_is_not_counted_against_it() {
    let tmp = TempDir::new("idle");
    let canonical = tmp.0.join("canonical");
    let state = tmp.0.join("state");
    write_bars(&canonical);
    // The runner's last trace is the day before; nothing in the session.
    runtime_state(&state, false);
    let session = date32(d(11));
    let run = capture::run(
        &canonical,
        MarketId::Kr,
        session,
        std::slice::from_ref(&state),
        kst(d(11), 20, 0),
    )
    .unwrap();
    assert!(run.rows.iter().all(|row| !row.runner_seen));
    let idle: Vec<&capture::CaptureRow> = run
        .rows
        .iter()
        .filter(|row| row.stage == Stage::None)
        .collect();
    assert!(!idle.is_empty());
    for row in idle {
        assert_eq!(
            row.cause_code.as_deref(),
            Some("RUNNER_NOT_RUNNING"),
            "{row:?}"
        );
        assert!(row.setup_verdict.is_some(), "the setup fact is still kept");
    }
    // No state directory at all: the runtime is unreadable, never "not running".
    let run = capture::run(&canonical, MarketId::Kr, session, &[], kst(d(11), 20, 0)).unwrap();
    assert!(
        run.rows
            .iter()
            .all(|row| row.cause_code.as_deref() == Some("RUNTIME_UNREADABLE"))
    );
}
