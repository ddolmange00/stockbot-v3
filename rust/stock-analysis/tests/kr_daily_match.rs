//! `stock_analysis::kr_daily_match` end to end: a snapshot file in the evening job's column layout
//! (`scripts/ops/data_jobs/kr_daily_match.py`) and the lake's KRX official D1 rows → the report.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{ArrayRef, Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array};
use arrow::datatypes::{DataType, Field, Schema};
use chrono::{NaiveDate, TimeZone};
use parquet::arrow::ArrowWriter;
use stock_analysis::kr_daily_match::{self, DIR, REPORT_FILE};
use stock_domain::arrow_schema::{Timeframe, bars_schema};
use stock_lake::commit::{CommitRequest, commit_partition};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path =
            std::env::temp_dir().join(format!("sa-kdm-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&path).expect("temp dir");
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn kst(day: NaiveDate, h: u32, m: u32) -> i64 {
    chrono_tz::Asia::Seoul
        .from_local_datetime(&day.and_hms_opt(h, m, 0).unwrap())
        .single()
        .unwrap()
        .timestamp_nanos_opt()
        .unwrap()
}

fn d(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 11, day).unwrap()
}

/// (instrument, session, close, volume, source, revision).
type Official = (&'static str, NaiveDate, i64, i64, &'static str, u32);

fn write_official(lake: &Path, rows: &[Official]) {
    let n = rows.len();
    let i64s = |f: &dyn Fn(&Official) -> i64| -> ArrayRef {
        Arc::new(Int64Array::from_iter_values(rows.iter().map(f)))
    };
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from_iter_values(rows.iter().map(|r| r.0))),
        Arc::new(StringArray::from_iter_values(std::iter::repeat_n("KR", n))),
        i64s(&|r| kst(r.1, 9, 0)),
        i64s(&|r| r.2 - 10),
        i64s(&|r| r.2 + 20),
        i64s(&|r| r.2 - 30),
        i64s(&|r| r.2),
        Arc::new(UInt8Array::from_iter_values(std::iter::repeat_n(0u8, n))),
        i64s(&|r| r.3),
        Arc::new(Int64Array::from_iter(rows.iter().map(|r| Some(r.2 * r.3)))),
        i64s(&|r| kst(r.1, 18, 0)),
        Arc::new(StringArray::from_iter_values(std::iter::repeat_n(
            "HEALTHY", n,
        ))),
        Arc::new(StringArray::from_iter_values(rows.iter().map(|r| r.4))),
        Arc::new(UInt32Array::from_iter_values(rows.iter().map(|r| r.5))),
    ];
    let batch =
        RecordBatch::try_new(Arc::new(bars_schema(Timeframe::D1)), columns).expect("bars batch");
    commit_partition(&CommitRequest {
        root: lake,
        dataset: "bars",
        partition: "market=KR/tf=D1/period=2026-11",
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

/// (symbol, session, fetched_at, state, close, volume) — the job's columns, prices from the close.
type Snap = (
    &'static str,
    NaiveDate,
    i64,
    &'static str,
    Option<i64>,
    Option<i64>,
);

fn write_snapshot(path: &Path, rows: &[Snap]) {
    let schema = Arc::new(Schema::new(vec![
        Field::new("symbol", DataType::Utf8, true),
        Field::new("session", DataType::Utf8, true),
        Field::new("fetched_at_ns", DataType::Int64, true),
        Field::new("state", DataType::Utf8, true),
        Field::new("open", DataType::Int64, true),
        Field::new("high", DataType::Int64, true),
        Field::new("low", DataType::Int64, true),
        Field::new("close", DataType::Int64, true),
        Field::new("volume", DataType::Int64, true),
        Field::new("turnover", DataType::Int64, true),
    ]));
    let opt = |f: &dyn Fn(&Snap) -> Option<i64>| -> ArrayRef {
        Arc::new(Int64Array::from_iter(rows.iter().map(f)))
    };
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from_iter_values(rows.iter().map(|r| r.0))),
        Arc::new(StringArray::from_iter_values(
            rows.iter().map(|r| r.1.to_string()),
        )),
        opt(&|r| Some(r.2)),
        Arc::new(StringArray::from_iter_values(rows.iter().map(|r| r.3))),
        opt(&|r| r.4.map(|c| c - 10)),
        opt(&|r| r.4.map(|c| c + 20)),
        opt(&|r| r.4.map(|c| c - 30)),
        opt(&|r| r.4),
        opt(&|r| r.5),
        opt(&|r| r.4.zip(r.5).map(|(c, v)| c * v)),
    ];
    let batch = RecordBatch::try_new(Arc::clone(&schema), columns).expect("snapshot batch");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut writer =
        ArrowWriter::try_new(std::fs::File::create(path).unwrap(), schema, None).expect("writer");
    writer.write(&batch).expect("write");
    writer.close().expect("close");
}

#[test]
fn the_snapshots_are_judged_against_the_official_rows() {
    let root = TempDir::new("run");
    let state = root.0.join("state");
    let canonical = root.0.join("lake/canonical");
    write_official(
        &canonical,
        &[
            ("005930", d(3), 69_000, 900, "krx_openapi", 0),
            ("000660", d(3), 200_000, 50, "krx_openapi", 0),
            ("005930", d(4), 70_000, 1_000, "krx_openapi", 0),
            // A later revision wins; another source is not the official bar.
            ("000660", d(4), 199_000, 60, "krx_openapi", 0),
            ("000660", d(4), 201_000, 70, "krx_openapi", 1),
            ("035420", d(4), 180_000, 10, "kis_daily", 0),
        ],
    );
    let dir = state.join(DIR);
    // The 3 Nov evening run, and the 4 Nov evening run (which also carries 3 Nov as a basis read).
    write_snapshot(
        &dir.join("KIS-2026-11-03.parquet"),
        &[
            (
                "005930",
                d(3),
                kst(d(3), 18, 50),
                "OK",
                Some(69_000),
                Some(900),
            ),
            (
                "000660",
                d(3),
                kst(d(3), 18, 50),
                "OK",
                Some(200_000),
                Some(50),
            ),
        ],
    );
    write_snapshot(
        &dir.join("KIS-2026-11-04.parquet"),
        &[
            (
                "005930",
                d(4),
                kst(d(4), 18, 50),
                "OK",
                Some(70_000),
                Some(1_000),
            ),
            (
                "005930",
                d(3),
                kst(d(4), 18, 50),
                "OK",
                Some(69_000),
                Some(900),
            ),
            // The NXT-mixed volume the 10-28 measure saw: a mismatch.
            (
                "000660",
                d(4),
                kst(d(4), 18, 50),
                "OK",
                Some(201_000),
                Some(75),
            ),
            ("035420", d(4), kst(d(4), 18, 50), "NO_ROW", None, None),
        ],
    );
    std::fs::write(dir.join("KIS-2026-11-05.parquet"), b"not parquet").unwrap();
    let report = kr_daily_match::run(&state, &canonical, kst(d(5), 9, 0)).expect("run");
    assert_eq!(report.snapshots.len(), 2);
    assert_eq!(report.snapshots_unreadable.len(), 1, "{report:?}");
    assert!(report.snapshots_unreadable[0].starts_with("KIS-2026-11-05.parquet"));
    let verdicts: Vec<(&str, &str, usize)> = report
        .sessions
        .iter()
        .map(|s| (s.session.as_str(), s.verdict, s.official))
        .collect();
    assert_eq!(
        verdicts,
        [("2026-11-04", "MISMATCH", 2), ("2026-11-03", "MATCH", 2)]
    );
    let nov4 = report.sessions[0].evening.as_ref().expect("evening");
    assert_eq!((nov4.compared, nov4.mismatched), (2, 1));
    assert_eq!(nov4.by_field.get("volume"), Some(&1));
    assert_eq!(nov4.examples[0]["official"]["close"], 201_000);
    let nov3 = &report.sessions[1];
    assert_eq!(nov3.basis.as_ref().expect("basis").matched, 1);
    assert_eq!(report.consecutive_match, 0);
    assert!(!report.pass);
    let path = kr_daily_match::write_report(&state, &report).expect("write");
    assert_eq!(path, dir.join(REPORT_FILE));
    let doc: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).expect("json");
    assert_eq!(doc["schema"], "kr_daily_match.v1");
    assert_eq!(doc["sessions"][0]["verdict"], "MISMATCH");
}
