//! The scenario machine (`strategies/judge/scenario.toml`, design appendix E, map F9-F12): the
//! BRK → BRK-PB revision, S7-7's refused revision (the support revision once, else closed), the
//! next support after an X close break, the zone's strengthening (D3: new legs) and weakening,
//! the pre-entry weakening record; and `revise` refused in any other machine's table.

mod common;

use std::collections::BTreeMap;

use common::{Spelled, catalogue, chain_row, pattern};
use stock_judge::{
    AtomMatrix, ComposeOrder, JudgeError, Machine, MatrixInput, Outcome, Subject, Table,
    decide_batch,
};
use stock_strategy::eval::ColumnInput;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ScenarioState {
    Own,
    BrkPb,
    Support,
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Scenario;

impl Machine for Scenario {
    const ID: &'static str = "scenario";
    type State = ScenarioState;

    fn states() -> &'static [(&'static str, ScenarioState)] {
        &[
            ("Own", ScenarioState::Own),
            ("BrkPb", ScenarioState::BrkPb),
            ("Support", ScenarioState::Support),
            ("Closed", ScenarioState::Closed),
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Plain {
    Holding,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Pm;

impl Machine for Pm {
    const ID: &'static str = "pm";
    type State = Plain;

    fn states() -> &'static [(&'static str, Plain)] {
        &[("Holding", Plain::Holding)]
    }
}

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
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(
            8,
            [
                ("revisable_setup", pattern("TTTTT---")),
                ("first_revision", pattern("TTTFT---")),
                ("has_support", pattern("FFFFF---")),
                ("after_breakout_now", pattern("TTTTT---")),
                ("after_breakout_at_ready", pattern("FFFFT---")),
                ("brkpb_revision_ok", pattern("TFFFT---")),
                ("brkpb_revision_refused", pattern("FTTFF---")),
                ("next_support_found", pattern("FTFTF---")),
                ("structure_floor_known", pattern("TTTTT---")),
                ("x_close_broken_since_ready", pattern("FFFTF---")),
                ("x_model", pattern("-------T")),
                ("trigger_break_first", pattern("-------T")),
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
        ["s1", "s2s", "s2c", "s3", "default", "s5", "s6", "s7"]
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
