//! `stock_analysis::tag_edge` end to end on a synthetic canonical lake and runner state file:
//! the runner's `candidate_tag` rows (read-only) → forward session on the D1 bars knowable at the
//! as-of → the two layers → `tag_edge_obs` / `tag_edge_stats` → the desk's read.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{ArrayRef, Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array};
use chrono::{NaiveDate, TimeZone};
use rusqlite::{Connection, params};
use stock_analysis::tag_edge::{self, Outcome};
use stock_domain::arrow_schema::{Timeframe, bars_schema};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_strategy::candidate_tags::{CandidateTagsDoc, ScreenTags, TagStatus, registry};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sa-te-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&path).expect("temp dir");
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const NS: i64 = 1_000_000_000;
const HOUR: i64 = 3_600 * NS;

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

/// The sessions of the cohort: 1–4, 7–11 September (weekdays).
fn sessions() -> Vec<NaiveDate> {
    [1, 2, 3, 4, 7, 8, 9, 10, 11].into_iter().map(d).collect()
}

/// One bar row: (instrument, session, open, high, low, close, turnover, available_at).
type Row = (String, NaiveDate, i64, i64, i64, i64, Option<i64>, i64);

fn write_bars(lake: &Path, rows: &[Row]) {
    let mut months: BTreeMap<String, Vec<&Row>> = BTreeMap::new();
    for row in rows {
        months
            .entry(row.1.format("%Y-%m").to_string())
            .or_default()
            .push(row);
    }
    for (month, rows) in months {
        let n = rows.len();
        let i64s = |f: &dyn Fn(&Row) -> i64| -> ArrayRef {
            Arc::new(Int64Array::from_iter_values(rows.iter().map(|r| f(r))))
        };
        let columns: Vec<ArrayRef> = vec![
            Arc::new(StringArray::from_iter_values(
                rows.iter().map(|r| r.0.clone()),
            )),
            Arc::new(StringArray::from_iter_values(std::iter::repeat_n("KR", n))),
            i64s(&|r| kst(r.1, 9, 0)),
            i64s(&|r| r.2),
            i64s(&|r| r.3),
            i64s(&|r| r.4),
            i64s(&|r| r.5),
            Arc::new(UInt8Array::from_iter_values(std::iter::repeat_n(0u8, n))),
            i64s(&|_| 1_000),
            Arc::new(Int64Array::from_iter(rows.iter().map(|r| r.6))),
            i64s(&|r| r.7),
            Arc::new(StringArray::from_iter_values(std::iter::repeat_n(
                "HEALTHY", n,
            ))),
            Arc::new(StringArray::from_iter_values(std::iter::repeat_n(
                "krx_openapi",
                n,
            ))),
            Arc::new(UInt32Array::from_iter_values(std::iter::repeat_n(0u32, n))),
        ];
        let batch = RecordBatch::try_new(Arc::new(bars_schema(Timeframe::D1)), columns)
            .expect("bars batch");
        commit_partition(&CommitRequest {
            root: lake,
            dataset: "bars",
            partition: &format!("market=KR/tf=D1/period={month}"),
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
}

/// A runner state directory with `runtime.sqlite` at `generation`, holding `docs`.
fn runtime_state(dir: &Path, generation: i64, docs: &[CandidateTagsDoc]) {
    std::fs::create_dir_all(dir).unwrap();
    let conn = Connection::open(dir.join("runtime.sqlite")).unwrap();
    conn.execute_batch(
        "CREATE TABLE candidate_record (candidate_id TEXT PRIMARY KEY, instrument_id TEXT,
           strategy_id TEXT, created_at_ns INTEGER);",
    )
    .unwrap();
    if generation >= tag_edge::TAG_GENERATION {
        // The table as generations 15 to 28 had it (dropped at 29, `TAG_RETIRED_GENERATION`).
        conn.execute_batch(include_str!(
            "../../stock-domain/migrations/frozen/candidate_tags_15.sql"
        ))
        .unwrap();
    }
    for doc in docs {
        conn.execute(
            "INSERT INTO candidate_record VALUES (?1, ?2, ?3, ?4)",
            params![
                doc.candidate_id,
                doc.instrument_id,
                doc.strategy_id,
                doc.decided_at_ns
            ],
        )
        .unwrap();
        if generation >= tag_edge::TAG_GENERATION {
            conn.execute(
                "INSERT INTO candidate_tag VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    doc.candidate_id,
                    doc.instrument_id,
                    doc.market,
                    doc.strategy_id,
                    doc.status.code(),
                    doc.decided_at_ns,
                    doc.screened_at_ns,
                    doc.rule,
                    serde_json::to_string(doc).unwrap(),
                ],
            )
            .unwrap();
        }
    }
    conn.pragma_update(None, "user_version", generation)
        .unwrap();
}

fn tagged(
    id: &str,
    instrument: &str,
    market: &str,
    decided: i64,
    tags: &[&str],
) -> CandidateTagsDoc {
    CandidateTagsDoc::tagged(
        id,
        instrument,
        market,
        "S04_SWING_BREAKOUT",
        decided,
        decided + 60 * NS,
        decided - 24 * HOUR,
        &ScreenTags {
            present: tags.iter().map(|t| (*t).to_string()).collect(),
            undecided: vec!["SECTOR_LEADING".into()],
        },
    )
}

#[test]
fn the_runners_tags_are_judged_on_the_session_after_the_screen_and_stored() {
    let root = TempDir::new("run");
    let canonical = root.0.join("canonical");
    let analysis = root.0.join("analysis");
    let mut rows: Vec<Row> = Vec::new();
    // 100 fillers make every date a session (the legacy's trading-day probe floor).
    for day in sessions() {
        let available = kst(day, 18, 0);
        for j in 0..100 {
            rows.push((
                format!("F{j:03}"),
                day,
                1_000,
                1_010,
                990,
                1_000,
                None,
                available,
            ));
        }
    }
    let bar = |id: &str, day: u32, high: i64, low: i64, close: i64, turnover: Option<i64>| -> Row {
        (
            id.to_string(),
            d(day),
            close,
            high,
            low,
            close,
            turnover,
            kst(d(day), 18, 0),
        )
    };
    rows.extend([
        // X1: 2 → 3 Sep, +7 % high on 100억 turnover → HIT.
        bar("X1", 2, 10_100, 9_900, 10_000, Some(10_000_000_000)),
        bar("X1", 3, 10_700, 9_950, 10_400, Some(10_000_000_000)),
        // X2: discovered intraday on 3 Sep → judged 3 → 4 Sep, +2 % → MISS.
        bar("X2", 3, 20_100, 19_900, 20_000, Some(60_000_000_000)),
        bar("X2", 4, 20_400, 19_800, 20_100, Some(60_000_000_000)),
        // X3: a 2:1 split between 7 and 8 Sep (raw high far outside the ±30 % limit) → UNKNOWN.
        bar("X3", 7, 50_500, 49_500, 50_000, None),
        bar("X3", 8, 26_000, 24_500, 25_500, None),
        // X4: no bar on its forward session → UNKNOWN.
        bar("X4", 8, 5_000, 5_000, 5_000, None),
    ]);
    write_bars(&canonical, &rows);
    let docs = vec![
        tagged(
            "c1",
            "X1",
            "KR",
            kst(d(3), 8, 0),
            &["VCP_DETECTED", "RS_LEADER"],
        ),
        tagged("c2", "X2", "KR", kst(d(3), 10, 29), &["RS_LEADER"]),
        tagged("c3", "X3", "KR", kst(d(8), 8, 30), &["VCP_DETECTED"]),
        tagged("c4", "X4", "KR", kst(d(9), 8, 30), &["SWING_BREAKOUT"]),
        // Screened after the last knowable session → PENDING.
        tagged("c5", "X1", "KR", kst(d(11), 9, 30), &["VCP_DETECTED"]),
        CandidateTagsDoc::untagged(
            "c6",
            "X1",
            "KR",
            "S04_SWING_BREAKOUT",
            kst(d(2), 8, 0),
            kst(d(4), 8, 0),
            TagStatus::SessionPassed,
            Some(kst(d(3), 9, 0)),
            "passed",
        ),
        // Another market's row is not this market's.
        tagged("u1", "AAPL", "US", kst(d(3), 8, 0), &["RS_LEADER"]),
    ];
    let state = root.0.join("state");
    runtime_state(&state, tag_edge::TAG_GENERATION, &docs);
    let old_state = root.0.join("old");
    runtime_state(&old_state, 14, &[]);
    let missing = root.0.join("missing");

    // As of 12 Sep 08:00 KST: the 11 Sep bars (available 18:00 on 11 Sep) are knowable.
    let as_of = kst(d(12), 8, 0);
    let run = tag_edge::run_market(
        &canonical,
        &[state.clone(), old_state, missing],
        "KR",
        as_of,
        as_of,
    )
    .expect("the run");
    let statuses: Vec<&str> = run.sources.iter().map(|s| s.status).collect();
    assert_eq!(statuses, ["OK", "NOT_READY", "MISSING"]);
    assert_eq!(run.sources[0].rows, 6, "the US row is not read for KR");
    let outcome = |id: &str| {
        run.observations
            .iter()
            .find(|o| o.doc.candidate_id == id)
            .unwrap_or_else(|| panic!("{id}"))
            .judged
            .clone()
    };
    let c1 = outcome("c1");
    assert_eq!(c1.outcome, Outcome::Hit);
    assert_eq!(c1.forward_day, Some(stock_analysis::time::date32(d(3))));
    assert_eq!(c1.reference_day, Some(stock_analysis::time::date32(d(2))));
    assert!((c1.upside_pct.unwrap() - 7.0).abs() < 1e-9);
    let c2 = outcome("c2");
    assert_eq!(c2.outcome, Outcome::Miss);
    assert_eq!(
        c2.forward_day,
        Some(stock_analysis::time::date32(d(4))),
        "intraday → next session"
    );
    assert_eq!(outcome("c3").reason, Some("PRICE_BREAK"));
    assert_eq!(outcome("c4").reason, Some("FORWARD_BAR_MISSING"));
    assert_eq!(outcome("c5").outcome, Outcome::Pending);
    assert_eq!(outcome("c6").outcome, Outcome::Untagged);
    let verdict = run.verdict.as_ref().unwrap();
    assert_eq!(
        (verdict.known, verdict.unknown, verdict.overall_hits),
        (2, 2, 1)
    );
    let edges = run.edges.as_ref().unwrap();
    assert_eq!(edges.n_tags, registry().len());
    assert_eq!(edges.rows.len(), registry().len());

    // As of 3 Sep 12:00 KST nothing after the 2 Sep bars is knowable: c1's forward is pending.
    let early = tag_edge::run_market(
        &canonical,
        std::slice::from_ref(&state),
        "KR",
        kst(d(3), 12, 0),
        1,
    )
    .expect("the early run");
    let c1_early = early
        .observations
        .iter()
        .find(|o| o.doc.candidate_id == "c1")
        .unwrap();
    assert_eq!(c1_early.judged.outcome, Outcome::Pending);
    assert!(
        early
            .observations
            .iter()
            .all(|o| o.doc.candidate_id != "c5"),
        "a row screened after the as-of is not knowable to the run"
    );

    // Stored and read back as the desk reads it.
    let reports = tag_edge::commit_run(&analysis, &run).expect("commit");
    assert!(reports.iter().all(|r| r.written));
    let again = tag_edge::commit_run(&analysis, &run).expect("re-commit");
    assert!(
        again.iter().all(|r| !r.written),
        "unchanged content writes nothing"
    );
    let stored = tag_edge::read_run(&analysis, "KR")
        .expect("read")
        .expect("stored");
    assert_eq!(stored.head["as_of_date"], "2026-09-12");
    assert_eq!(stored.head["obs_rows"], 6);
    assert_eq!(stored.head["outcomes"]["HIT"], 1);
    assert_eq!(stored.head["outcomes"]["PENDING"], 1);
    assert_eq!(stored.head["unknown_reasons"]["PRICE_BREAK"], 1);
    assert_eq!(stored.edges.len(), registry().len());
    assert_eq!(stored.verdict.len(), verdict.per_tag.len());
    assert!(tag_edge::read_run(&analysis, "US").expect("read").is_none());

    // No readable tag rows: a head with the reason, no observations committed.
    let blank = tag_edge::run_market(&canonical, &[root.0.join("old")], "KR", as_of, as_of)
        .expect("the blank run");
    assert!(
        blank
            .blank_reason
            .as_deref()
            .unwrap()
            .contains("candidate_tag")
    );
    let other = root.0.join("analysis-blank");
    let reports = tag_edge::commit_run(&other, &blank).expect("commit the blank run");
    assert_eq!(reports.len(), 1, "only the head");
    let stored = tag_edge::read_run(&other, "KR")
        .expect("read")
        .expect("stored");
    assert!(
        stored.head["blank_reason"]
            .as_str()
            .unwrap()
            .contains("candidate_tag")
    );
    assert!(stored.edges.is_empty());
}
