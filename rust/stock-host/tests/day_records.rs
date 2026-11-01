//! The day's records in the tick's commit (FIX-1025 B6, runtime generation 29): what
//! `TickCommit::day` states is written in the tick's own transaction — an A/B candidate's row,
//! its later fall to C or D, a C/D list — a row outside the table's contract refuses the whole
//! tick before anything is written, and a restarted runtime hands the runner back what the file
//! holds for the market's latest session (`RunnerState::day_candidates`, `day_names`), so the
//! runner's book states nothing the file already says.
//!
//! The runner's side (`composition/day_book.rs`: the card a preview grades → `DayNote` → the
//! pending records) is unit-tested there; this file covers the host's write and read-back.

#[path = "support/world.rs"]
mod world;

use stock_domain::exec_mode::ExecutionMode;
use stock_domain::sqlite::day_records::{CandidateDay, CandidateNames};
use stock_host::execution::{CandidateDrop, CrashPoint, DayRecords, TickCommit};
use stock_host::service::HostError;
use stock_runtime::lifecycle::ServiceKind as K;
use world::*;

const SESSION: &str = "2026-10-26";
const STRATEGY: &str = "S04_SWING_BREAKOUT@1.9.0";

fn card(symbol: &str, grade: &str) -> CandidateDay {
    CandidateDay {
        session: SESSION.into(),
        market: "KR".into(),
        symbol: symbol.into(),
        strategy: STRATEGY.into(),
        setup: "BREAKOUT".into(),
        grade: grade.into(),
        score_ppm: 812_000,
        s_ppm: Some(640_000),
        p_ppm: Some(812_000),
        w_ppm: Some(250_000),
        indicators_json: r#"[{"id":"rs_rank","known":true,"side":"P"}]"#.into(),
        scenario_json: Some(r#"{"entry":"10000"}"#.into()),
        stock_grade: Some("A".into()),
        stock_grade_json: Some(r#"{"score_ppm":640000,"record":"STORY_RUN"}"#.into()),
    }
}

/// One tick that commits `day` and nothing else.
fn commit(world: &mut World, day: DayRecords) -> Result<(), HostError> {
    let issued_seq = world.runtime().runner_state().unwrap().issued_seq;
    commit_at(world, issued_seq, day)
}

/// [`commit`] at a stated `issued_seq` (no runner state read).
fn commit_at(world: &mut World, issued_seq: u64, day: DayRecords) -> Result<(), HostError> {
    let now = world.tick();
    let tick = TickCommit {
        tick_seq: u64::try_from(now.monotonic_ns).unwrap(),
        issued_seq,
        day,
        ..TickCommit::default()
    };
    world
        .runtime()
        .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
        .map(|_| ())
}

fn count(world: &World, sql: &str) -> i64 {
    world
        .db(K::Runtime)
        .query_row(sql, [], |r| r.get(0))
        .unwrap()
}

#[test]
fn a_tick_writes_the_days_records_and_a_restart_reads_them_back() {
    let mut world = World::new();
    commit(
        &mut world,
        DayRecords {
            candidates: vec![card("KRX:000100", "A")],
            dropped: Vec::new(),
            names: vec![CandidateNames {
                session: SESSION.into(),
                market: "KR".into(),
                grade: "C".into(),
                symbols: vec!["KRX:000300".into(), "KRX:000200".into()],
            }],
            ..DayRecords::default()
        },
    )
    .expect("the day's records commit");
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM candidate_day WHERE symbol = 'KRX:000100' AND grade = 'A' \
             AND last_grade IS NULL AND json_array_length(indicators_json) = 1"
        ),
        1
    );
    // The stock grade the gate judged it on, with its basis (DESK-1101 P1-1, generation 32).
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM candidate_day WHERE symbol = 'KRX:000100' AND stock_grade = 'A' \
             AND json_extract(stock_grade_json, '$.record') = 'STORY_RUN'"
        ),
        1
    );
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM candidate_day_names, json_each(symbols_json) WHERE grade = 'C'"
        ),
        2
    );

    // A later tick: the A name falls to C — its row stays as it was judged, the fall beside it.
    commit(
        &mut world,
        DayRecords {
            dropped: vec![CandidateDrop {
                session: SESSION.into(),
                market: "KR".into(),
                symbol: "KRX:000100".into(),
                strategy: STRATEGY.into(),
                grade: "C".into(),
            }],
            ..DayRecords::default()
        },
    )
    .expect("the fall commits");
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM candidate_day WHERE symbol = 'KRX:000100' AND grade = 'A' \
             AND last_grade = 'C'"
        ),
        1
    );

    // A restarted runtime hands the runner the latest session's records as the file holds them.
    world.restart_runtime();
    let state = world.runtime().runner_state().unwrap();
    assert_eq!(state.day_candidates.len(), 1, "{:?}", state.day_candidates);
    let held = &state.day_candidates[0];
    assert_eq!(held.row, card("KRX:000100", "A"));
    assert_eq!(held.last_grade.as_deref(), Some("C"));
    assert_eq!(
        state.day_names,
        vec![CandidateNames {
            session: SESSION.into(),
            market: "KR".into(),
            grade: "C".into(),
            symbols: vec!["KRX:000200".into(), "KRX:000300".into()],
        }]
    );
}

#[test]
fn a_day_record_outside_the_contract_refuses_the_whole_tick_and_writes_nothing() {
    let mut world = World::new();
    // A C card is a name, never a `candidate_day` row: the tick's other rows go with it.
    let refused = commit(
        &mut world,
        DayRecords {
            candidates: vec![card("KRX:000100", "A"), card("KRX:000200", "C")],
            dropped: Vec::new(),
            names: vec![CandidateNames {
                session: SESSION.into(),
                market: "KR".into(),
                grade: "D".into(),
                symbols: vec!["KRX:000300".into()],
            }],
            ..DayRecords::default()
        },
    );
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(count(&world, "SELECT count(*) FROM candidate_day"), 0);
    assert_eq!(count(&world, "SELECT count(*) FROM candidate_day_names"), 0);
}

fn note(kind: &str, at_ns: i64, text: &str) -> stock_domain::sqlite::day_records::LotNote {
    stock_domain::sqlite::day_records::LotNote {
        lot_id: "lot-1".into(),
        account_id: "KR-PAPER-1".into(),
        market: "KR".into(),
        symbol: "KR:005930".into(),
        strategy: STRATEGY.into(),
        kind: kind.into(),
        at_ns,
        rule: "BREAKEVEN_ARM".into(),
        text: text.into(),
        values_json: r#"{"level":"10450"}"#.into(),
    }
}

/// FIX-1025 B4: a lot's notes go in the tick's commit, each once — an ENTRY or EXIT of a lot
/// that has one, or a note in a slot already written, is skipped and the tick commits (a refused
/// tick would hold its protective sells too); a new raise of the same lot is a new row.
#[test]
fn a_lots_notes_are_written_once_and_a_restatement_never_refuses_the_tick() {
    let mut world = World::new();
    commit(
        &mut world,
        DayRecords {
            lot_notes: vec![
                note("ENTRY", BASE_NS + 1, "100주 진입"),
                note("STOP_RAISE", BASE_NS + 2, "손절 10,000 → 10,450"),
            ],
            ..DayRecords::default()
        },
    )
    .expect("the notes commit");
    commit(
        &mut world,
        DayRecords {
            lot_notes: vec![
                note("ENTRY", BASE_NS + 5, "다른 진입 문장"),
                note("STOP_RAISE", BASE_NS + 2, "같은 순간의 다른 문장"),
                note("STOP_RAISE", BASE_NS + 9, "손절 10,450 → 10,900"),
            ],
            ..DayRecords::default()
        },
    )
    .expect("a note already said is skipped, the tick commits");
    assert_eq!(
        count(&world, "SELECT count(*) FROM lot_note WHERE kind = 'ENTRY'"),
        1
    );
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM lot_note WHERE kind = 'STOP_RAISE' AND at_ns = 1700000000000000002 \
             AND text = '손절 10,000 → 10,450'"
        ),
        1,
        "what was said at its instant stays"
    );
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM lot_note WHERE kind = 'STOP_RAISE'"
        ),
        2
    );
}

fn account_day(as_of_ns: i64, total: i64) -> stock_domain::sqlite::day_records::AccountDay {
    stock_domain::sqlite::day_records::AccountDay {
        session: SESSION.into(),
        account_id: "KR-PAPER-1".into(),
        market: "KR".into(),
        currency: "KRW".into(),
        scale: 0,
        total_eval_raw: total,
        cash_raw: 50_000_000,
        orderable_raw: Some(42_000_000),
        realized_pnl_raw: None,
        fees_raw: Some(12_345),
        tax_raw: None,
        nav_raw: None,
        source: "VTTC8434R".into(),
        as_of_ns,
    }
}

/// FIX-1025 B4 (10-27): the account's session row is its first read after the close — a later
/// read (the 20:51-style evening read whose 금일제비용 the broker has zeroed) and an older one are
/// both skipped, the tick still commits, and the first read's total and fees stay.
#[test]
fn an_account_day_keeps_the_first_read_and_skips_later_and_older_ones() {
    let mut world = World::new();
    commit(
        &mut world,
        DayRecords {
            account_days: vec![account_day(BASE_NS + 10, 100_000_000)],
            ..DayRecords::default()
        },
    )
    .expect("the session row commits");
    let evening = stock_domain::sqlite::day_records::AccountDay {
        fees_raw: Some(0),
        ..account_day(BASE_NS + 20, 101_000_000)
    };
    for later in [evening, account_day(BASE_NS + 5, 99_000_000)] {
        commit(
            &mut world,
            DayRecords {
                account_days: vec![later],
                ..DayRecords::default()
            },
        )
        .expect("another read of the session is skipped, the tick commits");
    }
    assert_eq!(
        count(
            &world,
            "SELECT total_eval_raw FROM account_day WHERE session = '2026-10-26'"
        ),
        100_000_000
    );
    assert_eq!(
        count(
            &world,
            "SELECT fees_raw FROM account_day WHERE session = '2026-10-26'"
        ),
        12_345
    );
}

/// FIX-1025 B10: a closed lot's `position_state` row goes once its EXIT note is on record — not
/// before, and never an open lot's.
#[test]
fn a_closed_lot_row_goes_only_after_its_exit_note() {
    let mut world = World::new();
    // The rows below are this test's own, not a runner's: no runner state is read past them.
    let issued_seq = world.runtime().runner_state().unwrap().issued_seq;
    {
        let db = world.db(K::Runtime);
        for (position, lot, phase) in [
            ("KR-PAPER-1:lot-1", "lot-1", "CLOSED"),
            ("KR-PAPER-1:lot-2", "lot-2", "OPEN"),
        ] {
            db.execute(
                "INSERT INTO position_state (position_id, account_id, instrument_id, lot_id, \
                 applied_cursor, row_version, updated_at_ns, state_json, sidecar_json) \
                 VALUES (?1, 'KR-PAPER-1', 'KR:005930', ?2, 0, 1, 1, ?3, '{}')",
                rusqlite::params![
                    position,
                    lot,
                    format!(r#"{{"instrument_id":"KR:005930","pin":{{}},"phase":"{phase}"}}"#)
                ],
            )
            .unwrap();
        }
    }
    let pruned = || DayRecords {
        pruned: vec!["KR-PAPER-1:lot-1".into(), "KR-PAPER-1:lot-2".into()],
        ..DayRecords::default()
    };
    commit_at(&mut world, issued_seq, pruned()).expect("no EXIT note yet: nothing goes");
    assert_eq!(count(&world, "SELECT count(*) FROM position_state"), 2);
    commit_at(
        &mut world,
        issued_seq,
        DayRecords {
            lot_notes: vec![note("EXIT", BASE_NS + 30, "청산")],
            ..DayRecords::default()
        },
    )
    .expect("the EXIT note commits");
    commit_at(&mut world, issued_seq, pruned()).expect("the closed lot's row goes");
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM position_state WHERE position_id = 'KR-PAPER-1:lot-2'"
        ),
        1,
        "an open lot keeps its row"
    );
    assert_eq!(count(&world, "SELECT count(*) FROM position_state"), 1);
}

/// FIX-1025 E9 · E10 (the host's write): a tick's gate verdict lands on its candidate's day row
/// (once — the same codes again write nothing), a name verdict and an alert instant are their own
/// rows, a malformed display row is left out without refusing the tick, and the prune at a close
/// takes what is past the alert window.
#[test]
fn a_tick_writes_the_gate_verdicts_and_alert_instants_and_never_refuses_for_them() {
    use stock_domain::sqlite::day_records::{AlertEvent, CandidateGate, GateName, GateVerdict};
    let mut world = World::new();
    let verdict = |codes: &str, at_ns: i64| CandidateGate {
        session: SESSION.into(),
        market: "KR".into(),
        symbol: "KRX:000100".into(),
        strategy: STRATEGY.into(),
        gate: GateVerdict {
            verdict: "REFUSED".into(),
            codes: codes.into(),
            detail_json: format!(r#"{{"candidate_id":"c-1","at":{at_ns}}}"#),
            at_ns,
        },
    };
    let armed = |at_ns: i64| AlertEvent {
        market: "KR".into(),
        kind: "CANDIDATE_ARMED".into(),
        subject: "c-1".into(),
        symbol: Some("KRX:000100".into()),
        session: SESSION.into(),
        at_ns,
        code: "S04_SWING_BREAKOUT".into(),
        detail_json: "{}".into(),
    };
    commit(
        &mut world,
        DayRecords {
            candidates: vec![card("KRX:000100", "A")],
            gates: vec![verdict("GATE_4;RISK_LIMIT", 100)],
            gate_names: vec![GateName {
                session: SESSION.into(),
                market: "KR".into(),
                symbol: "KRX:000157".into(),
                kind: "UNIVERSE_EXCLUDED".into(),
                code: "BELOW_LIQUIDITY".into(),
                detail: Some("BELOW_LIQUIDITY: turnover under the floor".into()),
                strategy: Some("S04_SWING_BREAKOUT".into()),
                at_ns: 100,
            }],
            alerts: vec![armed(100)],
            ..DayRecords::default()
        },
    )
    .expect("the display rows commit with the card");
    let gate_sql = "SELECT count(*) FROM candidate_day WHERE symbol = 'KRX:000100' \
                    AND gate_codes = 'GATE_4;RISK_LIMIT' AND gate_at_ns = 100";
    assert_eq!(count(&world, gate_sql), 1);
    assert_eq!(count(&world, "SELECT count(*) FROM candidate_day_gate"), 1);
    assert_eq!(count(&world, "SELECT count(*) FROM alert_event"), 1);

    // The same verdict, later, with other numbers: the row keeps the first.
    commit(
        &mut world,
        DayRecords {
            gates: vec![verdict("GATE_4;RISK_LIMIT", 200)],
            alerts: vec![armed(100)],
            ..DayRecords::default()
        },
    )
    .expect("the repeat commits");
    assert_eq!(count(&world, gate_sql), 1, "the same codes write nothing");
    assert_eq!(count(&world, "SELECT count(*) FROM alert_event"), 1);

    // A malformed display row is left out; the tick and its other rows go in.
    commit(
        &mut world,
        DayRecords {
            gates: vec![CandidateGate {
                gate: GateVerdict {
                    verdict: "MAYBE".into(),
                    ..verdict("PASS", 300).gate
                },
                ..verdict("PASS", 300)
            }],
            alerts: vec![armed(300)],
            ..DayRecords::default()
        },
    )
    .expect("a malformed display row never refuses the tick");
    assert_eq!(
        count(&world, gate_sql),
        1,
        "the malformed verdict was left out"
    );
    assert_eq!(count(&world, "SELECT count(*) FROM alert_event"), 2);

    // The close's prune: the instants before it go.
    commit(
        &mut world,
        DayRecords {
            prune_before_ns: Some(200),
            ..DayRecords::default()
        },
    )
    .expect("the prune commits");
    assert_eq!(
        count(&world, "SELECT count(*) FROM alert_event WHERE at_ns = 300"),
        1
    );
    assert_eq!(count(&world, "SELECT count(*) FROM alert_event"), 1);
    assert_eq!(count(&world, "SELECT count(*) FROM candidate_day_gate"), 0);
    assert_eq!(
        count(&world, gate_sql),
        1,
        "the card's verdict is the card's"
    );
}
