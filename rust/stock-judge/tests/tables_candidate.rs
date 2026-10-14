//! The candidate machine (`strategies/judge/candidate.toml`, design appendix E, map E, F2-F8,
//! H11, H14) on hand-traced identities: a recordable live signal discovers, a repeated one does
//! not; a discovered candidate is observed; an intraday candidate ends with its session or
//! gives way to the daily judgment; the composition attaches, closes or waits; the scenario
//! expires; a restart releases an unplanned trigger.

mod common;

use std::collections::BTreeMap;

use common::{Spelled, catalogue, chain_row, pattern};
use stock_judge::machines::{Candidate, CandidateState};
use stock_judge::{
    AtomMatrix, ComposeOrder, Machine, MatrixInput, Outcome, Subject, Table, decide_batch,
};
use stock_strategy::eval::{Column, ColumnInput};

const CANDIDATE: &str = include_str!("../../../strategies/judge/candidate.toml");

#[test]
fn the_candidate_table_loads_ranks_nothing_and_has_no_unreachable_row() {
    let catalogue = catalogue();
    let order = ComposeOrder::load(common::COMPOSE).expect("compose");
    let candidate = Table::<Candidate>::load(CANDIDATE, &catalogue, &Spelled).expect("candidate");
    order
        .check_rows(
            Candidate::ID,
            candidate
                .rows()
                .iter()
                .map(|r| (r.id.as_str(), r.actions.as_slice())),
        )
        .expect("the candidate sells, raises and adds nothing");
    assert!(stock_judge::property::findings(&candidate, &catalogue).is_empty());
}

/// | # | state | event | facts | row |
/// |---|---|---|---|---|
/// | 0 | Absent | discovery | a live, recordable signal in the universe | d1 → Discovered |
/// | 1 | Closed | discovery | the detection delivered again (not recordable) | — |
/// | 2 | Discovered | scan | the package steps | o1 → Observing |
/// | 3 | Observing | discovery | M15, the daily judgment names the pair | i1 → Closed |
/// | 4 | ScenarioReady | discovery | M15, its session ended | i2 → Closed |
/// | 5 | Observing | discovery | composed: ATTACH | c1 → ScenarioReady |
/// | 6 | Observing | discovery | composed: STRUCTURE_LOST | c2 → Closed |
/// | 7 | Observing | discovery | composed: WAIT | — |
/// | 8 | ScenarioReady | clock | expired, the entry WATCH | e1 → Closed |
/// | 9 | ScenarioReady | restart | TRIGGERED, no registered intent | r1 |
/// | 10 | Absent | discovery | a breakout rule, a live detection its rule does not count | — |
/// | 11 | Absent | discovery | a setup rule, a live breakout but its pair not live | — |
/// | 12 | Absent | discovery | the momentum rule, a ready member, recordable | d1 → Discovered |
#[test]
fn identities_move_as_traced() {
    let catalogue = catalogue();
    let candidate = Table::<Candidate>::load(CANDIDATE, &catalogue, &Spelled).expect("candidate");
    let subject = |state: CandidateState, event: &str| -> Subject<Candidate> {
        Subject {
            state,
            event: Some(event.to_owned()),
        }
    };
    let subjects = vec![
        subject(CandidateState::Absent, "discovery"),
        subject(CandidateState::Closed, "discovery"),
        subject(CandidateState::Discovered, "scan"),
        subject(CandidateState::Observing, "discovery"),
        subject(CandidateState::ScenarioReady, "discovery"),
        subject(CandidateState::Observing, "discovery"),
        subject(CandidateState::Observing, "discovery"),
        subject(CandidateState::Observing, "discovery"),
        subject(CandidateState::ScenarioReady, "clock"),
        subject(CandidateState::ScenarioReady, "restart"),
        subject(CandidateState::Absent, "discovery"),
        subject(CandidateState::Absent, "discovery"),
        subject(CandidateState::Absent, "discovery"),
    ];
    let outcomes: Vec<Option<String>> = [
        None,
        None,
        None,
        None,
        None,
        Some("ATTACH"),
        Some("STRUCTURE_LOST"),
        Some("WAIT"),
        None,
        None,
        None,
        None,
        None,
    ]
    .iter()
    .map(|code| code.map(str::to_owned))
    .collect();
    let input = MatrixInput {
        columns: ColumnInput::new(
            13,
            [
                ("rule_breakout", pattern("TT--------TFF")),
                ("detection_live", pattern("TT--------TT-")),
                ("detector_counted", pattern("TT--------F--")),
                ("rule_setups", pattern("FF--------FTF")),
                ("setup_pair_live", pattern("-----------F-")),
                ("rule_momentum", pattern("FF--------FFT")),
                ("momentum_ready", pattern("------------T")),
                ("signal_recordable", pattern("TF--------TTT")),
                ("package_stepping", pattern("--T----------")),
                ("intraday_scope", pattern("---TTFFF-----")),
                ("intraday_superseded_by_d1", pattern("---TF--------")),
                ("intraday_session_ended", pattern("---FT--------")),
                ("compose_outcome", Column::Code(outcomes)),
                ("entry_open_for_expiry", pattern("--------T----")),
                ("scenario_expired", pattern("--------T----")),
                ("entry_triggered", pattern("---------T---")),
                ("trigger_unregistered", pattern("---------T---")),
            ],
        )
        .expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &candidate.predicates()).expect("atoms");
    let out = decide_batch(&candidate, &subjects, &atoms).expect("decided");
    let rows: Vec<String> = out.iter().map(chain_row).collect();
    assert_eq!(
        rows,
        [
            "d1", "default", "o1", "i1", "i2", "c1", "c2", "default", "e1", "r1", "default",
            "default", "d1"
        ]
    );
    let next = |index: usize| match &out[index].chain {
        Outcome::Decided(decision) => decision.next,
        Outcome::Unjudged { .. } => panic!("unjudged"),
    };
    assert_eq!(next(0), CandidateState::Discovered);
    assert_eq!(next(2), CandidateState::Observing);
    assert_eq!(next(3), CandidateState::Closed);
    assert_eq!(next(5), CandidateState::ScenarioReady);
    assert_eq!(next(8), CandidateState::Closed);
    assert_eq!(next(9), CandidateState::ScenarioReady);
    assert_eq!(next(12), CandidateState::Discovered);
}
