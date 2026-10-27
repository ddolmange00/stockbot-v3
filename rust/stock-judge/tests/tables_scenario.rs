//! The scenario machine (`strategies/judge/scenario.toml`, design appendix E, map F9-F12): the
//! BRK → BRK-PB revision, S7-7's refused revision (the support revision once, else closed), the
//! next support after an X close break, the zone's strengthening (D3: new legs) and weakening,
//! the pre-entry weakening record, a first scenario rebuilt on its restated D1 bar (lead
//! 2026-10-27); and `revise` refused in any other machine's table.

mod common;

use std::collections::BTreeMap;

use common::{Spelled, catalogue, chain_row, pattern};
use stock_judge::machines::{Pm, Scenario, ScenarioState};
use stock_judge::{
    AtomMatrix, ComposeOrder, JudgeError, Machine, MatrixInput, Outcome, Subject, Table,
    decide_batch,
};
use stock_strategy::eval::ColumnInput;

const SCENARIO: &str = include_str!("../../../strategies/judge/scenario.toml");

#[test]
fn the_scenario_table_loads_and_only_it_may_revise() {
    let catalogue = catalogue();
    let order = ComposeOrder::load(common::COMPOSE).expect("compose");
    let scenario = Table::<Scenario>::load(SCENARIO, &catalogue, &Spelled).expect("scenario");
    order
        .check_rows(
            Scenario::ID,
            scenario
                .rows()
                .iter()
                .map(|r| (r.id.as_str(), r.actions.as_slice())),
        )
        .expect("the scenario sells, raises and adds nothing");
    assert!(stock_judge::property::findings(&scenario, &catalogue).is_empty());

    let other = r#"
[table]
machine = "pm"
version = "pm.test.1"
events = ["bar"]

[[row]]
id = "r"
event = "bar"
when = "playbook_lot"
do = ["revise(WEAKENED)"]

[[row]]
id = "default"
when = "TRUE"
"#;
    let refused = Table::<Pm>::load(other, &catalogue, &Spelled).expect_err("a second writer");
    match refused {
        JudgeError::InRow { row, error } => {
            assert_eq!(row, "r");
            assert!(matches!(*error, JudgeError::Action { .. }), "{error}");
        }
        other => panic!("{other}"),
    }
}

/// | # | state | event | facts | row |
/// |---|---|---|---|---|
/// | 0 | Own | discovery | first revision, broke out since ready, the factory answers BRK-PB | s1 → BrkPb |
/// | 1 | Own | discovery | as 0, the factory refuses, a support band found | s2s → Support |
/// | 2 | Own | discovery | as 0, the factory refuses, no band | s2c → Closed |
/// | 3 | BrkPb | discovery | X broke on a D1 close since ready, a band found | s3 → Support |
/// | 4 | Own | discovery | broke out before ready (at the attach) | — |
/// | 5 | Support | zone_strengthen | — | s5 → Support (new legs) |
/// | 6 | Own | zone_weaken | — | s6 |
/// | 7 | Own | entry_wait | X model, the first break under the trigger line | s7 |
/// | 8 | Own | discovery | as 0, but the pair is not PB-BRK (`scan::after_breakout`'s first leg) | — |
/// | 9 | Own | entry_wait | as 7, on a view whose own bar is not the trigger lane's (read once) | — |
/// | 10 | Own | discovery | first revision, its D1 bar restated since ready, the rebuild differs | s4 (Own) |
/// | 11 | Own | discovery | as 10, the rebuild loses the structure | s4c → Closed |
/// | 12 | BrkPb | discovery | as 10, past the first revision (rebuilt once) | — |
/// | 13 | Own | discovery | as 10, the rebuild the same scenario (or unknown) | — |
/// | 14 | Own | discovery | as 10, and X broke since ready with a band below | s4 (before s3) |
#[test]
fn the_revisions_follow_the_traced_scenarios() {
    let catalogue = catalogue();
    let scenario = Table::<Scenario>::load(SCENARIO, &catalogue, &Spelled).expect("scenario");
    let subject = |state: ScenarioState, event: &str| -> Subject<Scenario> {
        Subject {
            state,
            event: Some(event.to_owned()),
        }
    };
    let subjects = vec![
        subject(ScenarioState::Own, "discovery"),
        subject(ScenarioState::Own, "discovery"),
        subject(ScenarioState::Own, "discovery"),
        subject(ScenarioState::BrkPb, "discovery"),
        subject(ScenarioState::Own, "discovery"),
        subject(ScenarioState::Support, "zone_strengthen"),
        subject(ScenarioState::Own, "zone_weaken"),
        subject(ScenarioState::Own, "entry_wait"),
        subject(ScenarioState::Own, "discovery"),
        subject(ScenarioState::Own, "entry_wait"),
        subject(ScenarioState::Own, "discovery"),
        subject(ScenarioState::Own, "discovery"),
        subject(ScenarioState::BrkPb, "discovery"),
        subject(ScenarioState::Own, "discovery"),
        subject(ScenarioState::Own, "discovery"),
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(
            15,
            [
                ("revisable_setup", pattern("TTTTT---T-TTTTT")),
                ("first_revision", pattern("TTTFT---T-TTFTT")),
                ("has_support", pattern("FFFFF---F-FFFFF")),
                ("pair_brk", pattern("TTTTT---F-FFFFF")),
                ("after_breakout_now", pattern("TTTTT---T-FFFFF")),
                ("after_breakout_at_ready", pattern("FFFFT---F-FFFFF")),
                ("brkpb_revision_ok", pattern("TFFFT---T-FFFFF")),
                ("brkpb_revision_refused", pattern("FTTFF---F-FFFFF")),
                ("next_support_found", pattern("FTFTF---F-FFFFT")),
                ("structure_floor_known", pattern("TTTTT---T-TTTTT")),
                ("x_close_broken_since_ready", pattern("FFFTF---F-FFFFT")),
                ("x_model", pattern("-------T-T-----")),
                ("trigger_break_first", pattern("-------T-T-----")),
                ("trigger_bar_own", pattern("-------T-F-----")),
                ("d1_basis_restated", pattern("FFFFF---F-TTTTT")),
                ("basis_rebuild_ok", pattern("FFFFF---F-TFTFT")),
                ("basis_rebuild_refused", pattern("FFFFF---F-FTFFF")),
            ],
        )
        .expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &scenario.predicates()).expect("atoms");
    let out = decide_batch(&scenario, &subjects, &atoms).expect("decided");
    let rows: Vec<String> = out.iter().map(chain_row).collect();
    assert_eq!(
        rows,
        [
            "s1", "s2s", "s2c", "s3", "default", "s5", "s6", "s7", "default", "default", "s4",
            "s4c", "default", "default", "s4"
        ]
    );
    let next = |index: usize| match &out[index].chain {
        Outcome::Decided(decision) => decision.next,
        Outcome::Unjudged { .. } => panic!("unjudged"),
    };
    assert_eq!(next(0), ScenarioState::BrkPb);
    assert_eq!(next(1), ScenarioState::Support);
    assert_eq!(next(2), ScenarioState::Closed);
    assert_eq!(next(3), ScenarioState::Support);
    assert_eq!(next(6), ScenarioState::Own);
    assert_eq!(next(10), ScenarioState::Own);
    assert_eq!(next(11), ScenarioState::Closed);
    assert_eq!(next(14), ScenarioState::Own);
    if let Outcome::Decided(decision) = &out[5].chain {
        let spelled: Vec<String> = decision
            .actions
            .iter()
            .map(|action| format!("{:?}({})", action.verb, action.args.join(", ")))
            .collect();
        assert_eq!(
            spelled,
            ["Revise(STRENGTHENED)", "LadderRevise(revised_legs)"]
        );
    }
}
