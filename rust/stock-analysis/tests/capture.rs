//! `stock_analysis::capture` end to end on a synthetic canonical lake, a runner state directory
//! (`runtime.sqlite` with the lifecycle tables it reads, one `runner_observations.v1` file) and
//! the analysis lake it commits to (TRADING-PIPELINE §16 B).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{ArrayRef, Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::ipc::writer::StreamWriter;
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

fn candidate(id: &str) -> String {
    format!("KRX:{id}:S04_SWING_BREAKOUT@1.6.0:D1_BREAKOUT:DAYS:1")
}

/// A runner state directory: the four lifecycle tables, only the columns `capture` reads.
/// `active_in_session` = the runner left a trace on 09-11 (an entry and a refusal).
fn runtime_state(dir: &Path, active_in_session: bool) {
    std::fs::create_dir_all(dir).unwrap();
    let conn = Connection::open(dir.join("runtime.sqlite")).unwrap();
    conn.execute_batch(
        "CREATE TABLE candidate_record (candidate_id TEXT PRIMARY KEY, instrument_id TEXT NOT NULL,
           created_at_ns INTEGER NOT NULL, ended_at_ns INTEGER, terminal_reason TEXT,
           entry_state TEXT, record_json TEXT NOT NULL);
         CREATE TABLE decision_tape_link (link_id TEXT PRIMARY KEY, kind TEXT NOT NULL);
         CREATE TABLE no_trade_reason (candidate_id TEXT, decided_at_ns INTEGER, ordinal INTEGER,
           reason TEXT);
         CREATE TABLE no_trade_record (candidate_id TEXT, decided_at_ns INTEGER, record_json TEXT);",
    )
    .unwrap();
    let candidates: [(&str, i64, Option<&str>, i64); 3] = [
        // 000001: discovered 09-09, scenario ready 09-10, still watching on 09-11.
        ("000001", kst(d(9), 18, 0), Some("WATCH"), kst(d(10), 9, 30)),
        // 000004: entered 09-10, its lot open.
        ("000004", kst(d(8), 18, 0), Some("ACTIVE"), kst(d(9), 9, 30)),
        // 000005: entered in the session.
        (
            "000005",
            kst(d(10), 18, 0),
            Some("ACTIVE"),
            kst(d(10), 19, 0),
        ),
    ];
    for (id, created, entry_state, ready) in candidates {
        conn.execute(
            "INSERT INTO candidate_record VALUES (?1, ?2, ?3, NULL, NULL, ?4, ?5)",
            params![
                candidate(id),
                format!("KRX:{id}"),
                created,
                entry_state,
                serde_json::json!({"ready_at_ns": ready}).to_string()
            ],
        )
        .unwrap();
    }
    // 000005 enters in the session only when the runner is active in it (else the day before).
    let entered = if active_in_session {
        kst(d(11), 9, 31)
    } else {
        kst(d(10), 9, 31)
    };
    for (id, at) in [("000004", kst(d(10), 9, 31)), ("000005", entered)] {
        conn.execute(
            "INSERT INTO decision_tape_link VALUES (?1, 'ENTRY_PM_INTENT')",
            params![format!("ENTRY_PM_INTENT:entry:{}@{at}", candidate(id))],
        )
        .unwrap();
    }
    let refused = if active_in_session {
        kst(d(11), 9, 45)
    } else {
        kst(d(10), 9, 45)
    };
    conn.execute(
        "INSERT INTO no_trade_reason VALUES (?1, ?2, 0, 'SAFETY_DENY')",
        params![candidate("000001"), refused],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO no_trade_record VALUES (?1, ?2, ?3)",
        params![
            candidate("000001"),
            refused,
            serde_json::json!({"missing_condition": "STOP_TOO_WIDE 18.5%"}).to_string()
        ],
    )
    .unwrap();
}

fn observations(dir: &Path, rows: &[(i64, &str, &str, &str)]) {
    let obs = dir.join("runner_observations");
    std::fs::create_dir_all(&obs).unwrap();
    let schema = Arc::new(Schema::new_with_metadata(
        vec![
            Field::new("at_ns", DataType::Int64, false),
            Field::new("market", DataType::Utf8, true),
            Field::new("kind", DataType::Utf8, false),
            Field::new("instrument", DataType::Utf8, true),
            Field::new("code", DataType::Utf8, true),
            Field::new("detail", DataType::Utf8, true),
        ],
        HashMap::from([("schema".to_owned(), "runner_observations.v1".to_owned())]),
    ));
    let batch = RecordBatch::try_new(
        schema.clone(),
        vec![
            Arc::new(Int64Array::from_iter_values(rows.iter().map(|r| r.0))),
            Arc::new(StringArray::from_iter_values(rows.iter().map(|_| "KR"))),
            Arc::new(StringArray::from_iter_values(rows.iter().map(|r| r.1))),
            Arc::new(StringArray::from_iter_values(rows.iter().map(|r| r.2))),
            Arc::new(StringArray::from_iter_values(rows.iter().map(|r| r.3))),
            Arc::new(StringArray::from_iter_values(rows.iter().map(|_| "detail"))),
        ],
    )
    .unwrap();
    let file = std::fs::File::create(obs.join("2026-09-11_1_0.arrows")).unwrap();
    let mut writer = StreamWriter::try_new(file, &schema).unwrap();
    writer.write(&batch).unwrap();
    writer.finish().unwrap();
}

#[test]
fn each_mover_gets_its_deepest_stage_and_the_cause_short_of_an_entry() {
    let tmp = TempDir::new("stages");
    let canonical = tmp.0.join("canonical");
    let analysis = tmp.0.join("analysis");
    let state = tmp.0.join("state");
    write_bars(&canonical);
    runtime_state(&state, true);
    observations(
        &state,
        &[(
            kst(d(11), 8, 40),
            "UNIVERSE_EXCLUDED",
            "KRX:000002",
            "BELOW_MARKET_CAP",
        )],
    );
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
    assert_eq!(watched.cause_source.as_deref(), Some("NO_TRADE"));
    assert_eq!(watched.cause_code.as_deref(), Some("SAFETY_DENY"));
    assert_eq!(watched.cause_detail.as_deref(), Some("STOP_TOO_WIDE 18.5%"));
    assert_eq!(watched.watch_at_ns, Some(kst(d(10), 9, 30)));
    assert!((watched.change_pct - 20.0).abs() < 1e-9);
    let excluded = rows["000002"];
    assert_eq!(excluded.stage, Stage::None);
    assert_eq!(excluded.cause_source.as_deref(), Some("RUNNER_OBSERVATION"));
    assert_eq!(
        excluded.cause_code.as_deref(),
        Some("OUTSIDE_UNIVERSE:BELOW_MARKET_CAP")
    );
    let held = rows["000004"];
    assert_eq!(held.stage, Stage::Held);
    assert_eq!(held.cause_code, None);
    assert_eq!(
        held.held_lot.as_deref(),
        Some(format!("lot:{}@{}", candidate("000004"), kst(d(10), 9, 31)).as_str())
    );
    let entered = rows["000005"];
    assert_eq!(entered.stage, Stage::Entry);
    assert_eq!(entered.entry_at_ns, Some(kst(d(11), 9, 31)));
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
