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
    }
}

/// One tick that commits `day` and nothing else.
fn commit(world: &mut World, day: DayRecords) -> Result<(), HostError> {
    let issued_seq = world.runtime().runner_state().unwrap().issued_seq;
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
        },
    );
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(count(&world, "SELECT count(*) FROM candidate_day"), 0);
    assert_eq!(count(&world, "SELECT count(*) FROM candidate_day_names"), 0);
}
