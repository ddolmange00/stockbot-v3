//! Golden: the day's records (runtime generation 29, FIX-1025 B6) — the A/B
//! candidates of a session, the C/D names, the lot notes and the broker's
//! account at the close.
//!
//! Each table is written, overwritten (or refused where it is append-only)
//! and read back after the file is closed and opened again: the same rows.
//! Generation 29 is not the release's yet, so the file is opened with the
//! current runtime DDL followed by [`sqlite::DAY_RECORDS_DDL`].

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use stock_domain::error::DomainError;
use stock_domain::sqlite::day_records::{
    self, AccountDay, CandidateDay, CandidateNames, LotNote, Noted, Written,
};
use stock_domain::sqlite::{self, WriterConnection, WriterId};

const MORNING_NS: i64 = 1_790_000_000_000_000_000;
const NOON_NS: i64 = MORNING_NS + 3 * 3_600 * 1_000_000_000;

/// Session-scoped scratch file; removed on drop (with its -wal/-shm siblings).
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        Scratch(std::env::temp_dir().join(format!(
            "stock-domain-day-records-{tag}-{}-{nanos}.sqlite",
            std::process::id()
        )))
    }

    fn open(&self) -> WriterConnection {
        let ddl = sqlite::RUNTIME_DDL.to_owned();
        sqlite::open_with_wal(
            &self.0,
            WriterId::StockRuntime,
            &ddl,
            sqlite::RUNTIME_SCHEMA_VERSION,
            sqlite::durability_for(WriterId::StockRuntime),
        )
        .expect("runtime ddl with the day records applies")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut name = self.0.clone().into_os_string();
            name.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(name));
        }
    }
}

fn candidate(symbol: &str, grade: &str, score_ppm: u32) -> CandidateDay {
    CandidateDay {
        session: "2026-10-26".to_string(),
        market: "KR".to_string(),
        symbol: symbol.to_string(),
        strategy: "S04".to_string(),
        setup: "PULLBACK".to_string(),
        grade: grade.to_string(),
        score_ppm,
        s_ppm: Some(640_000),
        p_ppm: Some(720_000),
        w_ppm: Some(300_000),
        indicators_json: INDICATORS.to_string(),
        scenario_json: Some(SCENARIO_1.to_string()),
        stock_grade: None,
        stock_grade_json: None,
    }
}

/// `row` with the stock grade `grade` and its basis `basis`.
fn graded(row: CandidateDay, grade: &str, basis: &str) -> CandidateDay {
    CandidateDay {
        stock_grade: Some(grade.to_string()),
        stock_grade_json: Some(basis.to_string()),
        ..row
    }
}

const GRADE_A: &str = r#"{"score_ppm":640000,"coverage_ppm":800000,"rule_id":"stock-grade.2026-10-29.2","record":"STORY_RUN","used":["eps_growth"],"missing":[{"id":"fcf_yield","cause":"NOT_SUPPLIED"}],"cause":null,"story_session":"2026-10-23","as_of_ns":null}"#;
const GRADE_A_DRIFT: &str = r#"{"score_ppm":660000,"coverage_ppm":800000,"rule_id":"stock-grade.2026-10-29.2","record":"STORY_RUN","used":["eps_growth"],"missing":[{"id":"fcf_yield","cause":"NOT_SUPPLIED"}],"cause":null,"story_session":"2026-10-23","as_of_ns":null}"#;
const GRADE_S: &str = r#"{"score_ppm":810000,"coverage_ppm":1000000,"rule_id":"stock-grade.2026-10-29.2","record":"FILL","used":["eps_growth","fcf_yield"],"missing":[],"cause":null,"story_session":"2026-10-26","as_of_ns":1790000000000000000}"#;
const UNGRADED: &str = r#"{"score_ppm":null,"coverage_ppm":null,"rule_id":"stock-grade.2026-10-29.2","record":"STORY_RUN","used":null,"missing":null,"cause":"STORY_NOT_SUPPLIED","story_session":null,"as_of_ns":null}"#;

/// DESK-1101 P1-1 (generation 32): a row states the stock grade with its basis and reads them
/// back; the same grade again — its basis drifted or not — is no rewrite and the morning's basis
/// stays; a moved grade is a rewrite carrying the new basis; a row stored without a grade (before
/// generation 32) is rewritten by the first that states one; a code outside S · A · B · C ·
/// UNGRADED, a basis that is no JSON object, or one of the two without the other is refused.
#[test]
fn a_stock_grade_is_stated_with_its_basis_and_only_its_change_rewrites_the_row() {
    let scratch = Scratch::new("stock-grade");
    let mut writer = scratch.open();
    let morning = graded(candidate("005930", "A", 812_000), "A", GRADE_A);
    let ungraded = graded(candidate("000660", "B", 655_000), "UNGRADED", UNGRADED);
    let before_32 = candidate("035420", "A", 701_000);
    let written = writer
        .write_transaction(|tx| {
            Ok((
                day_records::write_candidate_day(tx, &morning, MORNING_NS)?,
                day_records::write_candidate_day(tx, &ungraded, MORNING_NS)?,
                day_records::write_candidate_day(tx, &before_32, MORNING_NS)?,
                day_records::write_candidate_day(tx, &morning, MORNING_NS + 1)?,
                day_records::write_candidate_day(
                    tx,
                    &graded(morning.clone(), "A", GRADE_A_DRIFT),
                    MORNING_NS + 2,
                )?,
            ))
        })
        .expect("written");
    assert_eq!(
        written,
        (
            Written::Inserted,
            Written::Inserted,
            Written::Inserted,
            Written::Unchanged,
            Written::Unchanged
        ),
        "the same grade, its basis drifted or not, is no rewrite"
    );
    let row = |writer: &WriterConnection, symbol: &str| {
        writer
            .read(|conn| day_records::candidate_day(conn, "2026-10-26", "KR", symbol, "S04"))
            .expect("read")
            .expect("a row")
    };
    assert_eq!(
        row(&writer, "005930").row,
        morning,
        "the morning's basis stays"
    );
    assert_eq!(row(&writer, "000660").row, ungraded);
    assert_eq!(row(&writer, "035420").row.stock_grade, None);

    // The grade fill's record moves the grade: a rewrite with the new basis.
    let filled = graded(morning.clone(), "S", GRADE_S);
    let stated = graded(before_32.clone(), "B", GRADE_A);
    let written = writer
        .write_transaction(|tx| {
            Ok((
                day_records::write_candidate_day(tx, &filled, NOON_NS)?,
                day_records::write_candidate_day(tx, &stated, NOON_NS)?,
            ))
        })
        .expect("written");
    assert_eq!(written, (Written::Updated, Written::Updated));
    let after = row(&writer, "005930");
    assert_eq!(after.row, filled);
    assert_eq!(
        (after.first_seen_ns, after.updated_ns),
        (MORNING_NS, NOON_NS)
    );
    assert_eq!(
        row(&writer, "035420").row,
        stated,
        "a row before 32 gets its grade"
    );

    for (bad, field) in [
        (
            graded(candidate("051910", "A", 800_000), "D", GRADE_A),
            "candidate_day.stock_grade",
        ),
        (
            graded(candidate("051910", "A", 800_000), "a", GRADE_A),
            "candidate_day.stock_grade",
        ),
        (
            graded(candidate("051910", "A", 800_000), "A", "[]"),
            "candidate_day.stock_grade_json",
        ),
        (
            CandidateDay {
                stock_grade_json: None,
                ..graded(candidate("051910", "A", 800_000), "A", GRADE_A)
            },
            "candidate_day.stock_grade_json",
        ),
        (
            CandidateDay {
                stock_grade: None,
                ..graded(candidate("051910", "A", 800_000), "A", GRADE_A)
            },
            "candidate_day.stock_grade_json",
        ),
    ] {
        let refused = writer
            .write_transaction(|tx| day_records::write_candidate_day(tx, &bad, NOON_NS))
            .expect_err("a malformed stock grade");
        assert_eq!(invalid_field(refused), field, "{bad:?}");
    }
}

const INDICATORS: &str = r#"[
  {"id": "rs_3m_vs_sector_pp", "f_ppm": 810000, "weight_ppm": 200000, "status": "KNOWN"},
  {"id": "adv", "f_ppm": null, "weight_ppm": 100000, "status": "UNKNOWN"}
]"#;
const SCENARIO_1: &str = r#"{"scenario_id": "sc-1", "revision": 1, "E": "71200", "X": "68900"}"#;
const SCENARIO_2: &str = r#"{"scenario_id": "sc-1", "revision": 2, "E": "70800", "X": "68900"}"#;

fn invalid_field(err: DomainError) -> String {
    match err {
        DomainError::InvalidField { field, .. } => field,
        other => panic!("expected InvalidField, got {other:?}"),
    }
}

/// An A/B candidate is inserted by the morning batch, left alone when only its
/// score moves within the grade, rewritten when its grade or scenario changes
/// (first write kept), refused when it is not A/B, and read back the same
/// after a reopen.
#[test]
fn a_candidate_row_is_written_once_and_rewritten_only_on_a_grade_or_scenario_change() {
    let scratch = Scratch::new("candidate");
    let mut writer = scratch.open();
    let first = candidate("005930", "A", 812_000);
    let other = candidate("000660", "B", 655_000);
    let written = writer
        .write_transaction(|tx| {
            Ok((
                day_records::write_candidate_day(tx, &first, MORNING_NS)?,
                day_records::write_candidate_day(tx, &other, MORNING_NS)?,
                day_records::write_candidate_day(tx, &first, MORNING_NS + 1)?,
            ))
        })
        .expect("written");
    assert_eq!(
        written,
        (Written::Inserted, Written::Inserted, Written::Unchanged)
    );

    // The score drifts within the grade: the morning's row stays.
    let drifted = CandidateDay {
        score_ppm: 830_000,
        ..first.clone()
    };
    assert_eq!(
        writer
            .write_transaction(|tx| day_records::write_candidate_day(tx, &drifted, NOON_NS))
            .expect("drift"),
        Written::Unchanged
    );

    // The scenario's next revision is a new record of the same candidate.
    let revised = CandidateDay {
        score_ppm: 790_000,
        scenario_json: Some(SCENARIO_2.to_string()),
        ..first.clone()
    };
    assert_eq!(
        writer
            .write_transaction(|tx| day_records::write_candidate_day(tx, &revised, NOON_NS))
            .expect("revised"),
        Written::Updated
    );
    // A rewrite cannot be dated before the first write.
    let regraded = CandidateDay {
        grade: "B".to_string(),
        ..revised.clone()
    };
    let refused = writer
        .write_transaction(|tx| day_records::write_candidate_day(tx, &regraded, MORNING_NS - 1))
        .expect_err("before the first write");
    assert_eq!(invalid_field(refused), "candidate_day.updated_ns");
    // C and D are names only.
    let graded_c = candidate("035720", "C", 410_000);
    let refused = writer
        .write_transaction(|tx| day_records::write_candidate_day(tx, &graded_c, MORNING_NS))
        .expect_err("a C row");
    assert_eq!(invalid_field(refused), "candidate_day.grade");
    let not_an_array = CandidateDay {
        indicators_json: "{}".to_string(),
        ..candidate("035720", "A", 900_000)
    };
    let refused = writer
        .write_transaction(|tx| day_records::write_candidate_day(tx, &not_an_array, MORNING_NS))
        .expect_err("indicators not an array");
    assert_eq!(invalid_field(refused), "candidate_day.indicators_json");

    let before = writer
        .read(|conn| day_records::candidate_days(conn, "2026-10-26", "KR"))
        .expect("rows");
    drop(writer);
    let writer = scratch.open();
    let after = writer
        .read(|conn| day_records::candidate_days(conn, "2026-10-26", "KR"))
        .expect("rows");
    assert_eq!(after, before, "the reopen reads the same rows");
    let symbols: Vec<(&str, i64, i64)> = after
        .iter()
        .map(|stored| {
            (
                stored.row.symbol.as_str(),
                stored.first_seen_ns,
                stored.updated_ns,
            )
        })
        .collect();
    assert_eq!(
        symbols,
        vec![
            ("000660", MORNING_NS, MORNING_NS),
            ("005930", MORNING_NS, NOON_NS)
        ]
    );
    assert_eq!(
        after[1].row, revised,
        "the rewrite carries the noon card whole"
    );
    assert!(
        writer
            .read(|conn| day_records::candidate_days(conn, "2026-10-26", "US"))
            .expect("rows")
            .is_empty()
    );
}

/// A name that falls out of A/B keeps its row as judged, with the grade it fell
/// to and the instant of the first fall; a further fall moves only the grade, a
/// name never judged A/B has no row to mark, and a name graded A/B again is a
/// rewrite that clears the drop. The reopen reads the same.
#[test]
fn a_candidate_that_falls_out_of_a_and_b_keeps_its_row_with_the_drop() {
    let scratch = Scratch::new("dropped");
    let mut writer = scratch.open();
    let judged = candidate("005930", "A", 812_000);
    let later = NOON_NS + 1_000;
    let marks = writer
        .write_transaction(|tx| {
            day_records::write_candidate_day(tx, &judged, MORNING_NS)?;
            let mark = |tx: &rusqlite::Transaction<'_>, symbol: &str, grade: &str, at_ns: i64| {
                day_records::mark_candidate_dropped(
                    tx,
                    "2026-10-26",
                    "KR",
                    symbol,
                    "S04",
                    grade,
                    at_ns,
                )
            };
            Ok((
                mark(tx, "005930", "C", NOON_NS)?,
                mark(tx, "005930", "C", NOON_NS + 1)?,
                mark(tx, "005930", "D", later)?,
                mark(tx, "035720", "D", NOON_NS)?,
            ))
        })
        .expect("marked");
    assert_eq!(
        marks,
        (
            Some(Written::Updated),
            Some(Written::Unchanged),
            Some(Written::Updated),
            None
        )
    );
    let refused = writer
        .write_transaction(|tx| {
            day_records::mark_candidate_dropped(tx, "2026-10-26", "KR", "005930", "S04", "B", later)
        })
        .expect_err("B is not a drop");
    assert_eq!(invalid_field(refused), "candidate_day.last_grade");

    drop(writer);
    let mut writer = scratch.open();
    let stored = writer
        .read(|conn| day_records::candidate_days(conn, "2026-10-26", "KR"))
        .expect("rows");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].row, judged, "the row stays as it was judged");
    assert_eq!(
        (
            stored[0].updated_ns,
            stored[0].last_grade.as_deref(),
            stored[0].downgraded_ns
        ),
        (MORNING_NS, Some("D"), Some(NOON_NS))
    );

    // Graded A again with the same card: a new judgment, the drop cleared.
    assert_eq!(
        writer
            .write_transaction(|tx| day_records::write_candidate_day(tx, &judged, later + 1))
            .expect("re-graded"),
        Written::Updated
    );
    let stored = writer
        .read(|conn| day_records::candidate_days(conn, "2026-10-26", "KR"))
        .expect("rows");
    assert_eq!(
        (
            stored[0].updated_ns,
            stored[0].last_grade.as_deref(),
            stored[0].downgraded_ns
        ),
        (later + 1, None, None)
    );
}

/// The C/D names are one sorted, distinct list per grade: the same set in
/// another order writes nothing, a changed set replaces it, and the reopen
/// reads the same lists.
#[test]
fn the_c_and_d_names_are_one_sorted_list_per_grade() {
    let scratch = Scratch::new("names");
    let mut writer = scratch.open();
    let names = |grade: &str, symbols: &[&str]| CandidateNames {
        session: "2026-10-26".to_string(),
        market: "US".to_string(),
        grade: grade.to_string(),
        symbols: symbols.iter().map(|symbol| (*symbol).to_string()).collect(),
    };
    let writes = [
        (names("C", &["NVDA", "AAPL", "NVDA"]), MORNING_NS),
        (names("D", &["TSLA"]), MORNING_NS),
        (names("C", &["AAPL", "NVDA"]), NOON_NS),
        (names("D", &["TSLA", "BRK/B"]), NOON_NS),
    ];
    let written = writer
        .write_transaction(|tx| {
            writes
                .iter()
                .map(|(list, at_ns)| day_records::write_candidate_names(tx, list, *at_ns))
                .collect::<Result<Vec<_>, _>>()
        })
        .expect("written");
    assert_eq!(
        written,
        [
            Written::Inserted,
            Written::Inserted,
            Written::Unchanged,
            Written::Updated
        ]
    );
    let graded_a = names("A", &["MSFT"]);
    let refused = writer
        .write_transaction(|tx| day_records::write_candidate_names(tx, &graded_a, NOON_NS))
        .expect_err("A is a row, not a name");
    assert_eq!(invalid_field(refused), "candidate_day_names.grade");
    // An empty list is a list: it reads back as the grade with no names.
    let empty = CandidateNames {
        market: "KR".to_string(),
        ..names("C", &[])
    };
    assert_eq!(
        writer
            .write_transaction(|tx| day_records::write_candidate_names(tx, &empty, NOON_NS))
            .expect("empty"),
        Written::Inserted
    );
    drop(writer);

    let writer = scratch.open();
    let stored = writer
        .read(|conn| day_records::candidate_names(conn, "2026-10-26", "US"))
        .expect("lists");
    assert_eq!(
        stored,
        vec![
            names("C", &["AAPL", "NVDA"]),
            names("D", &["BRK/B", "TSLA"])
        ]
    );
    let stored = writer
        .read(|conn| day_records::candidate_names(conn, "2026-10-26", "KR"))
        .expect("lists");
    assert_eq!(stored, vec![empty]);
}

/// A lot note is appended once: the same note again records nothing, another
/// note in its slot is refused, a raw UPDATE is refused by the table, and the
/// lot's notes read back oldest first after a reopen.
#[test]
fn a_lot_note_is_append_only() {
    let scratch = Scratch::new("lot-note");
    let mut writer = scratch.open();
    let note = |kind: &str, at_ns: i64, text: &str| LotNote {
        lot_id: "lot-KR-005930-1".to_string(),
        account_id: "paper-kr".to_string(),
        market: "KR".to_string(),
        symbol: "005930".to_string(),
        strategy: "S04".to_string(),
        kind: kind.to_string(),
        at_ns,
        rule: "manage.2026-10-25.1".to_string(),
        text: text.to_string(),
        values_json: r#"{"stop":"69800"}"#.to_string(),
    };
    let entry = note("ENTRY", MORNING_NS, "눌림 지지 확인 뒤 E 체결");
    let raise = note("STOP_RAISE", NOON_NS, "손절을 본전 위로 올림");
    let later = note(
        "STOP_RAISE",
        NOON_NS + 60_000_000_000,
        "구조 저점 위로 손절 상향",
    );
    let written = writer
        .write_transaction(|tx| {
            Ok((
                day_records::record_lot_note(tx, &raise)?,
                day_records::record_lot_note(tx, &entry)?,
                day_records::record_lot_note(tx, &later)?,
                day_records::record_lot_note(tx, &entry)?,
            ))
        })
        .expect("noted");
    assert_eq!(
        written,
        (
            Noted::Inserted,
            Noted::Inserted,
            Noted::Inserted,
            Noted::AlreadyRecorded
        )
    );
    let rewritten = LotNote {
        text: "다른 사유".to_string(),
        ..entry.clone()
    };
    let refused = writer
        .write_transaction(|tx| day_records::record_lot_note(tx, &rewritten))
        .expect_err("another note in the slot");
    assert_eq!(invalid_field(refused), "lot_note.at_ns");
    let raw = writer
        .write_transaction(|tx| {
            tx.execute("UPDATE lot_note SET text = 'x'", [])?;
            Ok(())
        })
        .expect_err("the table refuses an update");
    assert!(
        matches!(&raw, DomainError::ImmutableRecord { table } if table == "lot_note"),
        "{raw:?}"
    );
    let unknown_kind = note("TRIM", NOON_NS, "x");
    let refused = writer
        .write_transaction(|tx| day_records::record_lot_note(tx, &unknown_kind))
        .expect_err("an unknown kind");
    assert_eq!(invalid_field(refused), "lot_note.kind");
    drop(writer);

    let writer = scratch.open();
    let stored = writer
        .read(|conn| day_records::lot_notes(conn, "lot-KR-005930-1"))
        .expect("notes");
    assert_eq!(stored, vec![entry, raise, later]);
}

/// The account's close is one row per session, written once: the same read
/// writes nothing, any other read of the session — later (an evening read
/// whose fees the broker has zeroed) or earlier — is refused and the first
/// stays, a value the broker did not report stays NULL (never 0), and the
/// reopen reads the first row.
#[test]
fn the_account_close_is_one_row_per_session_and_keeps_unreported_values_null() {
    let scratch = Scratch::new("account");
    let mut writer = scratch.open();
    let close = AccountDay {
        session: "2026-10-26".to_string(),
        account_id: "paper-us".to_string(),
        market: "US".to_string(),
        currency: "USD".to_string(),
        scale: 2,
        total_eval_raw: 1_532_017,
        cash_raw: 412_250,
        orderable_raw: Some(398_000),
        realized_pnl_raw: Some(-12_340),
        fees_raw: None,
        tax_raw: None,
        nav_raw: None,
        source: "kis.overseas.inquire_balance".to_string(),
        as_of_ns: NOON_NS,
    };
    let evening = AccountDay {
        total_eval_raw: 1_533_100,
        fees_raw: Some(0),
        as_of_ns: NOON_NS + 1_000_000_000,
        ..close.clone()
    };
    let earlier = AccountDay {
        as_of_ns: NOON_NS - 1_000_000_000,
        ..close.clone()
    };
    let written = writer
        .write_transaction(|tx| {
            Ok((
                day_records::write_account_day(tx, &close)?,
                day_records::write_account_day(tx, &close)?,
            ))
        })
        .expect("written");
    assert_eq!(written, (Written::Inserted, Written::Unchanged));
    for other in [&evening, &earlier] {
        let refused = writer
            .write_transaction(|tx| day_records::write_account_day(tx, other))
            .expect_err("another read of a session with its row");
        assert_eq!(invalid_field(refused), "account_day.session");
    }
    let nulls: (i64, i64, i64) = writer
        .read(|conn| {
            Ok(conn.query_row(
                "SELECT count(*), sum(fees_raw IS NULL), sum(nav_raw IS NULL) FROM account_day",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?)
        })
        .expect("counts");
    assert_eq!(nulls, (1, 1, 1));
    drop(writer);

    let writer = scratch.open();
    let stored = writer
        .read(|conn| day_records::account_day(conn, "2026-10-26", "paper-us", "US"))
        .expect("row");
    assert_eq!(stored, Some(close));
    assert_eq!(
        writer
            .read(|conn| day_records::account_day(conn, "2026-10-26", "paper-us", "KR"))
            .expect("row"),
        None
    );
}

/// Generation 31 (정민님 2026-10-28): a recorded close is corrected by appending — the first
/// correction is number 1, the same correction again writes nothing, another is number 2 — and
/// the recorded row stays as it was. A close with no row, or a correction at another scale than
/// the row's, is refused; the corrections read back oldest first after a reopen.
#[test]
fn a_recorded_close_is_corrected_by_appending_and_the_row_stays() {
    let scratch = Scratch::new("account-restate");
    let mut writer = scratch.open();
    let close = AccountDay {
        session: "2026-10-27".to_string(),
        account_id: "US-PAPER-1".to_string(),
        market: "US".to_string(),
        currency: "USD".to_string(),
        scale: 4,
        total_eval_raw: 976_551_890,
        cash_raw: 103_365_300,
        orderable_raw: Some(79_006_300),
        realized_pnl_raw: None,
        fees_raw: None,
        tax_raw: None,
        nav_raw: None,
        source: "US 합산".to_string(),
        as_of_ns: NOON_NS,
    };
    let fixed = day_records::AccountDayCorrection {
        session: close.session.clone(),
        account_id: close.account_id.clone(),
        market: close.market.clone(),
        scale: 4,
        total_eval_raw: 982_812_890,
        cash_raw: 109_626_300,
        orderable_raw: Some(109_626_300),
        approval: "owner 10-28".to_string(),
        cause: "before the batch".to_string(),
        applied_at_ns: NOON_NS + 1,
    };
    let refused = writer
        .write_transaction(|tx| day_records::restate_account_day(tx, &fixed))
        .expect_err("no recorded close yet");
    assert_eq!(invalid_field(refused), "account_day_restatement.session");
    let written = writer
        .write_transaction(|tx| {
            day_records::write_account_day(tx, &close)?;
            let first = day_records::restate_account_day(tx, &fixed)?;
            let again = day_records::restate_account_day(
                tx,
                &day_records::AccountDayCorrection {
                    applied_at_ns: NOON_NS + 2,
                    ..fixed.clone()
                },
            )?;
            let second = day_records::restate_account_day(
                tx,
                &day_records::AccountDayCorrection {
                    total_eval_raw: 982_812_891,
                    ..fixed.clone()
                },
            )?;
            Ok((first, again, second))
        })
        .expect("written");
    assert_eq!(
        written,
        (
            (Written::Inserted, 1),
            (Written::Unchanged, 1),
            (Written::Inserted, 2)
        )
    );
    let refused = writer
        .write_transaction(|tx| {
            day_records::restate_account_day(
                tx,
                &day_records::AccountDayCorrection {
                    scale: 2,
                    ..fixed.clone()
                },
            )
        })
        .expect_err("another scale");
    assert_eq!(invalid_field(refused), "account_day_restatement.scale");
    drop(writer);

    let writer = scratch.open();
    assert_eq!(
        writer
            .read(|conn| day_records::account_day(conn, "2026-10-27", "US-PAPER-1", "US"))
            .expect("row"),
        Some(close),
        "the recorded row stays"
    );
    let corrections = writer
        .read(|conn| day_records::account_day_restatements(conn, "2026-10-27", "US-PAPER-1", "US"))
        .expect("corrections");
    assert_eq!(
        corrections
            .iter()
            .map(|c| (c.restatement_no, c.correction.total_eval_raw))
            .collect::<Vec<_>>(),
        [(1, 982_812_890), (2, 982_812_891)]
    );
    assert_eq!(corrections[0].correction, fixed);
}

/// FIX-1025 E9: an A/B candidate's gate verdict is written when its codes move and only then (the
/// numbers of a verdict that stays are not a new record), never moves the card's `updated_ns`, and
/// a name without a row has no document to carry it. A name the gate left out is its own row,
/// once per code. Both read back after a reopen.
#[test]
fn a_gate_verdict_is_written_only_when_its_codes_move() {
    let scratch = Scratch::new("gate");
    let mut writer = scratch.open();
    let card = candidate("005930", "A", 812_000);
    let verdict = |codes: &str, at_ns: i64| day_records::CandidateGate {
        session: card.session.clone(),
        market: card.market.clone(),
        symbol: card.symbol.clone(),
        strategy: card.strategy.clone(),
        gate: day_records::GateVerdict {
            verdict: if codes == "PASS" { "PASS" } else { "REFUSED" }.to_string(),
            codes: codes.to_string(),
            detail_json: format!(r#"{{"outcome": "x", "at": {at_ns}}}"#),
            at_ns,
        },
    };
    let written = writer
        .write_transaction(|tx| {
            day_records::write_candidate_day(tx, &card, MORNING_NS)?;
            Ok((
                day_records::write_candidate_gate(tx, &verdict("GATE_3;SAFETY_DENY", MORNING_NS))?,
                day_records::write_candidate_gate(
                    tx,
                    &verdict("GATE_3;SAFETY_DENY", MORNING_NS + 15),
                )?,
                day_records::write_candidate_gate(tx, &verdict("PASS", NOON_NS))?,
                day_records::write_candidate_gate(
                    tx,
                    &day_records::CandidateGate {
                        symbol: "000660".to_string(),
                        ..verdict("PASS", NOON_NS)
                    },
                )?,
            ))
        })
        .expect("written");
    assert_eq!(
        written,
        (
            Some(Written::Inserted),
            Some(Written::Unchanged),
            Some(Written::Updated),
            None
        )
    );
    let refused = writer
        .write_transaction(|tx| {
            day_records::write_candidate_gate(
                tx,
                &day_records::CandidateGate {
                    gate: day_records::GateVerdict {
                        verdict: "MAYBE".to_string(),
                        ..verdict("PASS", NOON_NS).gate
                    },
                    ..verdict("PASS", NOON_NS)
                },
            )
        })
        .expect_err("an unknown verdict");
    assert_eq!(invalid_field(refused), "candidate_day.gate_verdict");

    let names = |at_ns: i64, code: &str| day_records::GateName {
        session: "2026-10-26".to_string(),
        market: "KR".to_string(),
        symbol: "000157".to_string(),
        kind: "UNIVERSE_EXCLUDED".to_string(),
        code: code.to_string(),
        detail: Some(format!("{code}: turnover below the floor")),
        strategy: Some("S04".to_string()),
        at_ns,
    };
    let written = writer
        .write_transaction(|tx| {
            Ok((
                day_records::write_gate_name(tx, &names(MORNING_NS, "BELOW_LIQUIDITY"))?,
                day_records::write_gate_name(tx, &names(MORNING_NS + 9, "BELOW_LIQUIDITY"))?,
                day_records::write_gate_name(tx, &names(NOON_NS, "DESIGNATED"))?,
            ))
        })
        .expect("names");
    assert_eq!(
        written,
        (Written::Inserted, Written::Unchanged, Written::Updated)
    );
    drop(writer);

    let writer = scratch.open();
    let stored = writer
        .read(|conn| day_records::candidate_days(conn, "2026-10-26", "KR"))
        .expect("rows");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].updated_ns, MORNING_NS, "the card did not move");
    let gate = stored[0].gate.clone().expect("a verdict");
    assert_eq!((gate.codes.as_str(), gate.at_ns), ("PASS", NOON_NS));
    let read = writer
        .read(|conn| day_records::gate_names(conn, MORNING_NS))
        .expect("names");
    assert_eq!(read, vec![names(NOON_NS, "DESIGNATED")]);
}

/// FIX-1025 E10: an alert instant is written once per (kind, subject, instant); a census is its
/// session's one row, rewritten when it moves; both go at the prune past the alert window.
#[test]
fn an_alert_instant_is_written_once_and_a_census_is_one_row() {
    let scratch = Scratch::new("alert");
    let mut writer = scratch.open();
    let armed = day_records::AlertEvent {
        market: "KR".to_string(),
        kind: "CANDIDATE_ARMED".to_string(),
        subject: "cand-1".to_string(),
        symbol: Some("005930".to_string()),
        session: "2026-10-26".to_string(),
        at_ns: MORNING_NS,
        code: "S04".to_string(),
        detail_json: "{}".to_string(),
    };
    let census = |at_ns: i64, judged: u32| day_records::AlertEvent {
        market: "KR".to_string(),
        kind: "JUNK_HEALTH".to_string(),
        subject: "KR:2026-10-26".to_string(),
        symbol: None,
        session: "2026-10-26".to_string(),
        at_ns,
        code: "OK".to_string(),
        detail_json: format!(r#"{{"judged": {judged}}}"#),
    };
    let written = writer
        .write_transaction(|tx| {
            Ok((
                day_records::write_alert_event(tx, &armed)?,
                day_records::write_alert_event(tx, &armed)?,
                day_records::write_alert_event(tx, &census(MORNING_NS, 10))?,
                day_records::write_alert_event(tx, &census(MORNING_NS + 5, 10))?,
                day_records::write_alert_event(tx, &census(NOON_NS, 12))?,
            ))
        })
        .expect("written");
    assert_eq!(
        written,
        (
            Written::Inserted,
            Written::Unchanged,
            Written::Inserted,
            Written::Unchanged,
            Written::Updated
        )
    );
    drop(writer);
    let mut writer = scratch.open();
    let read = writer
        .read(|conn| day_records::alert_events(conn, "KR", 0))
        .expect("rows");
    assert_eq!(read, vec![armed.clone(), census(NOON_NS, 12)]);
    // One kind alone (the census reader, the lists' arms): the same rows, the others left out.
    let (censuses, arms, none) = writer
        .read(|conn| {
            Ok((
                day_records::alert_events_of(conn, "KR", day_records::ALERT_CENSUS_KIND, 0)?,
                day_records::alert_events_of(conn, "KR", "CANDIDATE_ARMED", 0)?,
                day_records::alert_events_of(conn, "US", "CANDIDATE_ARMED", 0)?,
            ))
        })
        .expect("rows");
    assert_eq!(censuses, vec![census(NOON_NS, 12)]);
    assert_eq!(arms, vec![armed.clone()]);
    assert!(none.is_empty());
    let late = writer
        .read(|conn| day_records::alert_events_of(conn, "KR", "CANDIDATE_ARMED", MORNING_NS + 1))
        .expect("rows");
    assert!(late.is_empty(), "an instant before `since` is not read");
    let pruned = writer
        .write_transaction(|tx| day_records::prune_before(tx, MORNING_NS + 1))
        .expect("pruned");
    assert_eq!(pruned, (1, 0));
    let read = writer
        .read(|conn| day_records::alert_events(conn, "KR", 0))
        .expect("rows");
    assert_eq!(read, vec![census(NOON_NS, 12)]);
}
