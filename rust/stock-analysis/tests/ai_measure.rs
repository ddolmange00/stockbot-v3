//! `stock_analysis::ai_measure` end to end on a synthetic canonical lake, an AI selection file and
//! the batch's store: the verdict in force at the open → the windows on the D1 bars knowable at the
//! as-of → `ai_selection_outcome` → the desk's read and summary.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{ArrayRef, Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array};
use chrono::{NaiveDate, TimeZone};
use rusqlite::{Connection, params};
use stock_analysis::ai_measure::{
    self, COMPLETE, PENDING, VARIANT_AFTER, VARIANT_BEFORE, VARIANT_OPEN,
};
use stock_domain::arrow_schema::{Timeframe, bars_schema};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_strategy::playbook::ai_selection::{
    AiConfidence, AiFinalGrade, AiMissingCause, AiMissingRow, AiRunStatus, AiSelectionFile,
    AiSelectionRow, SCHEMA,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path =
            std::env::temp_dir().join(format!("sa-aim-{tag}-{}-{nanos}", std::process::id()));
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
    NaiveDate::from_ymd_opt(2026, 11, day).unwrap()
}

/// 2–6 and 9–13 November (weekdays).
fn sessions() -> Vec<NaiveDate> {
    [2, 3, 4, 5, 6, 9, 10, 11, 12, 13]
        .into_iter()
        .map(d)
        .collect()
}

/// (instrument, session, open, high, low, close, available_at).
type Row = (String, NaiveDate, i64, i64, i64, i64, i64);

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
            i64s(&|_| 1_000_000),
            Arc::new(Int64Array::from_iter(
                rows.iter().map(|_| Some(50_000_000_000_i64)),
            )),
            i64s(&|r| r.6),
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

fn review(symbol: &str, setup: &str, grade: AiFinalGrade, at: i64, id: &str) -> AiSelectionRow {
    AiSelectionRow {
        symbol: symbol.into(),
        setup: setup.into(),
        strategies: vec!["S06@1.6.0".into()],
        final_grade: grade,
        rank: (grade == AiFinalGrade::Final).then_some(1),
        confidence: AiConfidence::High,
        decided_at_ns: at,
        review_id: id.into(),
        bundle_hash: "00".repeat(32),
        earnings_view: None,
    }
}

/// The lake (100 fillers + `005930` + `000660` + KOSPI, every bar knowable at 18:00 of its day),
/// the session 3 Nov file and the store.
fn fixture(root: &Path) {
    let canonical = root.join("lake/canonical");
    let mut rows: Vec<Row> = Vec::new();
    for (i, day) in sessions().into_iter().enumerate() {
        let available = kst(day, 18, 0);
        for j in 0..100 {
            rows.push((format!("F{j:03}"), day, 1_000, 1_010, 990, 1_000, available));
        }
        // 005930: reference 2 Nov close 104; 3 Nov dips to 99 (fill at E 100), 4 Nov to 94 (H 95),
        // then 108 and on.
        let stock = [
            (104, 105, 103, 104),
            (103, 104, 99, 101),
            (100, 101, 94, 96),
            (96, 108, 95, 107),
            (107, 109, 106, 108),
            (108, 110, 107, 109),
            (109, 111, 108, 110),
            (110, 112, 109, 111),
            (111, 113, 110, 112),
            (112, 114, 111, 113),
        ][i];
        rows.push((
            "005930".into(),
            day,
            stock.0,
            stock.1,
            stock.2,
            stock.3,
            available,
        ));
        // 000660: flat at 200 (WATCH).
        rows.push(("000660".into(), day, 200, 202, 198, 200, available));
        // KOSPI: from 2,500, +10 a session.
        let k = 2_500 + 10 * i64::try_from(i).unwrap();
        rows.push(("KOSPI".into(), day, k, k + 15, k - 5, k + 10, available));
    }
    write_bars(&canonical, &rows);
    let state = root.join("state");
    let open = kst(d(3), 9, 0);
    let file = AiSelectionFile {
        schema: SCHEMA.into(),
        market: "KR".into(),
        session: "2026-11-03".into(),
        run_id: "run".into(),
        produced_at_ns: open - 3_600_000_000_000,
        model: "claude-opus-5-5".into(),
        prompt_revision: "p".into(),
        status: AiRunStatus::Partial,
        rows: vec![
            review(
                "KRX:005930",
                "PB_PULL",
                AiFinalGrade::Final,
                open - 3_600_000_000_000,
                "r-005930",
            ),
            review(
                "KRX:000660",
                "PB_PULL",
                AiFinalGrade::Watch,
                open - 3_600_000_000_000,
                "r-000660",
            ),
            // Decided after the open: not measured.
            review(
                "KRX:035420",
                "PB_BRK",
                AiFinalGrade::Final,
                open + 60_000_000_000,
                "r-035420",
            ),
        ],
        missing: vec![AiMissingRow {
            symbol: "KRX:051910".into(),
            setup: "PB_PULL".into(),
            cause: AiMissingCause::AiBudgetExhausted,
            detail: "day".into(),
            at_ns: open - 60_000_000_000,
        }],
    };
    let dir = state.join("ai_selection");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("KR-2026-11-03.json"),
        serde_json::to_string_pretty(&file).unwrap(),
    )
    .unwrap();
    // Another market's file and a stray name are not this market's.
    std::fs::write(dir.join("US-2026-11-03.json"), "{}").unwrap();
    std::fs::write(dir.join("KR-notes.txt"), "x").unwrap();
    let conn = Connection::open(state.join("ai_selection.sqlite")).unwrap();
    conn.execute_batch(
        "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO meta VALUES ('schema', 'ai_selection_store.v1');
         CREATE TABLE reviews (review_id TEXT PRIMARY KEY, answer_json TEXT NOT NULL);",
    )
    .unwrap();
    let check = serde_json::json!({"adjust_check": {
        "rule": "ai-adjust-check.2026-11-01.1",
        "before": {"entry": 100.0, "invalidation": 97.0, "stop": 95.0, "targets": [106.0]},
        "after": {"entry": 100.0, "invalidation": 97.0, "stop": 93.0, "targets": [106.0]},
        "changed": ["stop"], "failures": [], "valid": true,
        "risk_pct": 7.0, "rr1": 0.86, "x_room_atr": 1.5}});
    conn.execute(
        "INSERT INTO reviews VALUES (?1, ?2)",
        params!["r-005930", check.to_string()],
    )
    .unwrap();
}

#[test]
fn the_verdicts_are_measured_on_the_knowable_bars_and_stored() {
    let root = TempDir::new("run");
    fixture(&root.0);
    let state = root.0.join("state");
    let canonical = root.0.join("lake/canonical");
    let lake = root.0.join("lake/analysis");
    // As of 6 Nov 20:00: sessions 2–6 are knowable, 9 Nov's bars are not yet.
    let as_of = kst(d(6), 20, 0);
    let run = ai_measure::run(&state, &canonical, "KR", as_of).expect("run");
    assert_eq!(run.head.sessions, vec!["2026-11-03".to_owned()]);
    assert_eq!(run.head.files_unreadable.len(), 0, "{:?}", run.head);
    assert_eq!(run.head.store, "OK");
    assert_eq!(run.head.verdicts, 2);
    assert_eq!(run.head.decided_after_open, 1);
    assert_eq!(run.head.not_reviewed.get("AI_BUDGET_EXHAUSTED"), Some(&1));
    assert_eq!(
        run.head.reviews_unread, 1,
        "000660's review is not in the store"
    );
    assert_eq!(run.head.last_session.as_deref(), Some("2026-11-06"));
    let at = |symbol: &str, h: u32, variant: &str| {
        run.rows
            .iter()
            .find(|r| r.symbol == symbol && r.horizon == h && r.variant == variant)
            .unwrap_or_else(|| panic!("{symbol} {h} {variant}"))
    };
    // 3 sessions from 3 Nov: open 103 → close 107 (5 Nov); KOSPI open 2,510 → close 2,540.
    let o = at("KRX:005930", 3, VARIANT_OPEN);
    assert_eq!(o.status, COMPLETE);
    assert_eq!(o.instrument_id, "005930");
    assert_eq!(o.grade, "FINAL");
    let ret = (107.0 / 103.0 - 1.0) * 100.0;
    let bench = (2_540.0 / 2_510.0 - 1.0) * 100.0;
    assert!((o.ret_pct.unwrap() - ret).abs() < 1e-9, "{o:?}");
    assert!((o.excess_pct.unwrap() - (ret - bench)).abs() < 1e-9);
    // The scenario's own H 95 is hit on 4 Nov; the AI's H 93 holds and T1 106 is taken on 5 Nov.
    assert_eq!(
        at("KRX:005930", 3, VARIANT_BEFORE).exit.as_deref(),
        Some("STOP")
    );
    let after = at("KRX:005930", 3, VARIANT_AFTER);
    assert_eq!(after.exit.as_deref(), Some("TARGET"));
    assert!((after.exit_r.unwrap() - 6.0 / 7.0).abs() < 1e-9);
    // No store row: the scenario variant says so; the open variant is measured.
    assert_eq!(at("KRX:000660", 3, VARIANT_BEFORE).status, "NO_REVIEW");
    assert_eq!(at("KRX:000660", 3, VARIANT_OPEN).status, COMPLETE);
    // 5 sessions reach 9 Nov, whose bars are not knowable at the as-of: PENDING, never a miss.
    assert_eq!(at("KRX:005930", 5, VARIANT_OPEN).status, PENDING);
    assert_eq!(at("KRX:005930", 10, VARIANT_OPEN).status, PENDING);

    let report = ai_measure::commit(&lake, &run, as_of).expect("commit");
    assert!(report.written);
    // The same run again writes no generation.
    assert!(
        !ai_measure::commit(&lake, &run, as_of + 1)
            .expect("again")
            .written
    );
    let stored = ai_measure::read_run(&lake, "KR")
        .expect("read")
        .expect("stored");
    assert_eq!(stored.head, run.head);
    assert_eq!(stored.rows.len(), run.rows.len());
    let mut expected = run.rows.clone();
    expected.sort_by(|a, b| {
        (a.session, &a.symbol, &a.setup, a.horizon, &a.variant)
            .cmp(&(b.session, &b.symbol, &b.setup, b.horizon, &b.variant))
    });
    assert_eq!(stored.rows, expected);
    assert_eq!(
        ai_measure::current_generation(&lake, "KR").expect("gen"),
        Some(stored.generation)
    );
    assert!(ai_measure::read_run(&lake, "US").expect("us").is_none());
    let summary = ai_measure::summarize(&stored.rows);
    let h3 = &summary.horizons[0];
    let cell = |g: &str| h3.groups.iter().find(|c| c.group == g).expect("cell");
    assert_eq!(cell("FINAL").n, 1);
    assert_eq!(cell("FINAL").sample, "SMALL");
    assert_eq!(cell("WATCH").n, 1);
    assert_eq!(cell("REJECT").sample, "NONE");
    assert!(h3.final_minus_rest.is_some());
    assert_eq!(h3.counterfactual.n, 1);
    assert_eq!(
        summary.horizons[1].groups[0].not_measured.get(PENDING),
        Some(&1)
    );

    // Later, with 9–13 Nov knowable, the same files measure 5 and 10 sessions.
    let later = ai_measure::run(&state, &canonical, "KR", kst(d(13), 20, 0)).expect("later");
    let h5 = later
        .rows
        .iter()
        .find(|r| r.symbol == "KRX:005930" && r.horizon == 5 && r.variant == VARIANT_OPEN)
        .expect("h5");
    assert_eq!(h5.status, COMPLETE);
    assert!((h5.ret_pct.unwrap() - (109.0 / 103.0 - 1.0) * 100.0).abs() < 1e-9);
}

#[test]
fn a_session_not_yet_closed_is_not_read() {
    let root = TempDir::new("pit");
    fixture(&root.0);
    let state = root.0.join("state");
    let canonical = root.0.join("lake/canonical");
    // 5 Nov at noon: its bars (knowable from 18:00) are not read — the window 3–5 Nov is not
    // complete yet.
    let run = ai_measure::run(&state, &canonical, "KR", kst(d(5), 12, 0)).expect("run");
    assert_eq!(run.head.last_session.as_deref(), Some("2026-11-04"));
    let o = run
        .rows
        .iter()
        .find(|r| r.symbol == "KRX:005930" && r.horizon == 3 && r.variant == VARIANT_OPEN)
        .expect("row");
    assert_eq!(o.status, PENDING);
    assert_eq!(o.ret_pct, None);
}

#[test]
fn no_files_no_store_and_a_bad_file_are_stated() {
    let root = TempDir::new("empty");
    let state = root.0.join("state");
    let canonical = root.0.join("lake/canonical");
    let run = ai_measure::run(&state, &canonical, "KR", kst(d(6), 20, 0)).expect("run");
    assert!(run.rows.is_empty());
    assert!(run.head.sessions.is_empty());
    assert_eq!(run.head.store, "MISSING");
    // A HEAD-only partition commits and reads back as no rows.
    let lake = root.0.join("lake/analysis");
    ai_measure::commit(&lake, &run, 1).expect("commit");
    let stored = ai_measure::read_run(&lake, "KR")
        .expect("read")
        .expect("stored");
    assert!(stored.rows.is_empty());
    assert_eq!(stored.head.store, "MISSING");
    let summary = ai_measure::summarize(&stored.rows);
    assert!(
        summary
            .horizons
            .iter()
            .all(|h| h.groups.iter().all(|c| c.sample == "NONE"))
    );
    // A file that does not parse is named, not skipped silently.
    let dir = state.join("ai_selection");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("KR-2026-11-04.json"), "{not json").unwrap();
    let run = ai_measure::run(&state, &canonical, "KR", kst(d(6), 20, 0)).expect("run");
    assert_eq!(run.head.files_unreadable.len(), 1);
    assert!(run.head.files_unreadable[0].starts_with("KR-2026-11-04.json"));
}

/// DESK-1101-RUN P1-9: a D1 month of the window that does not read whole (here its file no longer
/// hashes to the manifest — a file of another column layout, one without the contracted
/// `turnover`, is quarantined the same way) is left off the tape and named with why; the market is
/// measured on the other months, never refused whole. The tag-edge reader refuses the same lake.
#[test]
fn a_month_that_does_not_read_is_named_not_the_market_refused() {
    let root = TempDir::new("short");
    fixture(&root.0);
    let state = root.0.join("state");
    let canonical = root.0.join("lake/canonical");
    let october = NaiveDate::from_ymd_opt(2026, 10, 30).unwrap();
    let available = kst(october, 18, 0);
    let mut rows: Vec<Row> = (0..100)
        .map(|j| {
            (
                format!("F{j:03}"),
                october,
                1_000,
                1_010,
                990,
                1_000,
                available,
            )
        })
        .collect();
    rows.push(("005930".into(), october, 104, 105, 103, 104, available));
    rows.push((
        "KOSPI".into(),
        october,
        2_490,
        2_505,
        2_485,
        2_500,
        available,
    ));
    write_bars(&canonical, &rows);
    let month = canonical.join("bars/market=KR/tf=D1/period=2026-10");
    let mut corrupted = 0;
    let mut dirs = vec![month.clone()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("month dir").flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "parquet") {
                std::fs::write(&path, b"not the committed bytes").unwrap();
                corrupted += 1;
            }
        }
    }
    assert!(corrupted > 0, "{}", month.display());

    let as_of = kst(d(6), 20, 0);
    let run = ai_measure::run(&state, &canonical, "KR", as_of).expect("the market is measured");
    assert_eq!(
        run.head.d1_months_short.keys().collect::<Vec<_>>(),
        vec!["2026-10"],
        "{:?}",
        run.head.d1_months_short
    );
    assert!(run.head.d1_months_short["2026-10"].starts_with("QUARANTINED"));
    // November is measured as before: 3 sessions from 3 Nov.
    let o = run
        .rows
        .iter()
        .find(|r| r.symbol == "KRX:005930" && r.horizon == 3 && r.variant == VARIANT_OPEN)
        .expect("row");
    assert_eq!(o.status, COMPLETE, "{o:?}");
    // The HEAD row keeps the months it names through a commit and a read.
    let lake = root.0.join("lake/analysis");
    ai_measure::commit(&lake, &run, 1).expect("commit");
    let stored = ai_measure::read_run(&lake, "KR")
        .expect("read")
        .expect("stored");
    assert_eq!(stored.head.d1_months_short, run.head.d1_months_short);

    let ids: std::collections::BTreeSet<String> = ["005930".to_owned()].into();
    assert!(
        stock_analysis::tag_edge::load_tape(
            &canonical,
            "KR",
            stock_analysis::time::date32(d(3)),
            &ids,
            as_of
        )
        .is_err(),
        "tag edge refuses a month that does not verify"
    );
}

/// D8: a verdict in force the batch wrote WATCH from the AI's FINAL (`demotion.cause`
/// `AI_ADJUST_INVALID`, 11-03 039200) is counted by its cause and measured as the WATCH it was.
#[test]
fn a_demoted_verdict_is_counted_by_its_cause() {
    let root = TempDir::new("demoted");
    let state = root.0.join("state");
    let open = kst(d(3), 9, 0);
    let file = AiSelectionFile {
        schema: SCHEMA.into(),
        market: "KR".into(),
        session: "2026-11-03".into(),
        run_id: "run".into(),
        produced_at_ns: open - 3_600_000_000_000,
        model: "m".into(),
        prompt_revision: "p".into(),
        status: AiRunStatus::Complete,
        rows: vec![
            review(
                "KRX:039200",
                "PB_REV",
                AiFinalGrade::Watch,
                open - 3_600_000_000_000,
                "r-039200",
            ),
            review(
                "KRX:005930",
                "PB_PULL",
                AiFinalGrade::Final,
                open - 3_600_000_000_000,
                "r-005930",
            ),
        ],
        missing: Vec::new(),
    };
    let dir = state.join("ai_selection");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("KR-2026-11-03.json"),
        serde_json::to_string(&file).unwrap(),
    )
    .unwrap();
    let conn = Connection::open(state.join("ai_selection.sqlite")).unwrap();
    conn.execute_batch(
        "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO meta VALUES ('schema', 'ai_selection_store.v1');
         CREATE TABLE reviews (review_id TEXT PRIMARY KEY, answer_json TEXT NOT NULL);",
    )
    .unwrap();
    let demoted = serde_json::json!({
        "adjust_check": {"before": {"entry": 37150.0, "invalidation": 35250.0, "stop": 33900.0,
                                    "targets": [40000.0]},
                         "after": {"entry": 36000.0, "invalidation": 35250.0, "stop": 33900.0,
                                   "targets": [40000.0]},
                         "changed": ["entry"], "valid": false},
        "demotion": {"from": "FINAL", "to": "WATCH", "cause": "AI_ADJUST_INVALID",
                     "failures": ["X_ROOM: 진입−무효선 750.0000 < 1.00 ATR (1786.0000)"]}});
    let kept = serde_json::json!({"adjust_check": {
        "before": {"entry": 100.0, "invalidation": 97.0, "stop": 95.0, "targets": [106.0]},
        "after": {"entry": 100.0, "invalidation": 97.0, "stop": 95.0, "targets": [106.0]},
        "changed": [], "valid": true}, "demotion": null});
    for (id, answer) in [("r-039200", demoted), ("r-005930", kept)] {
        conn.execute(
            "INSERT INTO reviews VALUES (?1, ?2)",
            params![id, answer.to_string()],
        )
        .unwrap();
    }
    let mut head = ai_measure::Head::default();
    let verdicts = ai_measure::collect(&state, "KR", &mut head).expect("collect");
    assert_eq!(verdicts.len(), 2);
    let watch = verdicts
        .iter()
        .find(|v| v.symbol == "KRX:039200")
        .expect("039200");
    assert_eq!(watch.grade, "WATCH");
    assert_eq!(head.demoted.get("AI_ADJUST_INVALID"), Some(&1), "{head:?}");
    assert_eq!(head.demoted.len(), 1);
    assert_eq!(head.reviews_unread, 0);
    // A head written before the count reads without it.
    let old: ai_measure::Head = serde_json::from_str(r#"{"rule":"r","market":"KR","benchmark":"KOSPI","cost_basis":"c","last_session":null,"sessions":[],"files_unreadable":[],"store":"OK","verdicts":0,"decided_after_open":0,"not_reviewed":{},"reviews_unread":0}"#).expect("old head");
    assert!(old.demoted.is_empty());
}
