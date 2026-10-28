//! TP1's tables (`plan/impl/FLOW-1018.md` §1-7; 2026-10-29, the lead's PM-1): `pm.tp1` on
//! hand-traced prints — the touch makes the lot's first partial due (and withdraws the legs), an
//! older lot's deferred touch too — and exit `x3g`, an older lot's guard's stop, ranked right
//! after the lot's own stop.

mod common;

use std::collections::BTreeMap;

use common::{COMPOSE, EXIT, Spelled, catalogue, chain_row, independent_rows, num, pattern};
use stock_judge::machines::{Exit, ExitState, Tp1, Tp1State};
use stock_judge::{
    AtomMatrix, ComposeOrder, Machine, MatrixInput, Outcome, Subject, Table, Verb, decide_batch,
};
use stock_strategy::eval::{Column, ColumnInput};

const TP1: &str = include_str!("../../../strategies/judge/tp1.toml");

fn mark(state: Tp1State) -> Subject<Tp1> {
    Subject {
        state,
        event: Some("mark".to_owned()),
    }
}

#[test]
fn the_tp1_table_loads_and_its_rows_are_ranked() {
    let catalogue = catalogue();
    let tp1 = Table::<Tp1>::load(TP1, &catalogue, &Spelled).expect("tp1");
    assert!(stock_judge::property::findings(&tp1, &catalogue).is_empty());
    ComposeOrder::load(COMPOSE)
        .expect("compose")
        .check_rows(
            Tp1::ID,
            tp1.rows()
                .iter()
                .map(|row| (row.id.as_str(), row.actions.as_slice())),
        )
        .expect("ranked");
}

/// 2026-10-29 (the lead's PM-1): the touch makes the first partial due — no guard, no line.
///
/// | # | state | actionable | mark / TP1 | row |
/// |---|---|---|---|---|
/// | 0 | Set | T | 110 / 108 | t1part → PartDue |
/// | 1 | Set | T | 105 / 108 | default |
/// | 2 | Set | F | 110 / 108 | default (an unactionable print touches nothing) |
/// | 3 | Deferred (an older lot's) | T | 100 / 108 | d1part → PartDue (the touch happened) |
/// | 4 | Guarded (an older lot's) | T | 110 / 108 | t0 |
/// | 5 | Lined (an older lot's) | T | 110 / 108 | t0 |
/// | 6 | PartDue | T | 110 / 108 | t0 |
#[test]
fn the_tp1_table_follows_the_traced_prints() {
    let catalogue = catalogue();
    let tp1 = Table::<Tp1>::load(TP1, &catalogue, &Spelled).expect("tp1");
    let subjects = vec![
        mark(Tp1State::Set),
        mark(Tp1State::Set),
        mark(Tp1State::Set),
        mark(Tp1State::Deferred),
        mark(Tp1State::Guarded),
        mark(Tp1State::Lined),
        mark(Tp1State::PartDue),
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(
            7,
            [
                ("mark_actionable", pattern("TTFTTTT")),
                (
                    "mark_raw",
                    Column::Number(vec![
                        num(110),
                        num(105),
                        num(110),
                        num(100),
                        num(110),
                        num(110),
                        num(110),
                    ]),
                ),
                ("tp1_line", Column::Number(vec![num(108); 7])),
            ],
        )
        .expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &tp1.predicates()).expect("atoms");
    let out = decide_batch(&tp1, &subjects, &atoms).expect("decided");
    let rows: Vec<String> = out.iter().map(chain_row).collect();
    assert_eq!(
        rows,
        ["t1part", "default", "default", "d1part", "t0", "t0", "t0"]
    );
    let next = |i: usize| match &out[i].chain {
        Outcome::Decided(decision) => Some(decision.next),
        _ => None,
    };
    assert_eq!(next(0), Some(Tp1State::PartDue));
    assert_eq!(next(3), Some(Tp1State::PartDue));
    for i in [0, 3] {
        if let Outcome::Decided(decision) = &out[i].chain {
            let verbs: Vec<(Verb, Vec<String>)> = decision
                .actions
                .iter()
                .map(|action| (action.verb, action.args.clone()))
                .collect();
            assert_eq!(
                verbs,
                [
                    (Verb::Record, vec!["PM_TP1_PART_DUE".to_owned()]),
                    (Verb::WithdrawLegs, vec!["PM_TP1_LEGS_WITHDRAWN".to_owned()]),
                ],
                "the touch sells on the next bar (exit x14s / x14d): recorded, the legs withdrawn"
            );
        }
    }
}

/// | # | guard | mark_raw / guard line / stop | its stop sale works | rows |
/// |---|---|---|---|---|
/// | 0 | T | 106 / 106 / 95 | F | x3g |
/// | 1 | T | 106 / 106 / 95 | T | — (one sale at a time) |
/// | 2 | F | 106 / — / 95 | F | — (no guard: x3's alone) |
/// | 3 | T | 94 / 106 / 95 | F | x3, x3g (compose ranks x3 first) |
#[test]
fn x3g_sells_the_guarded_part_at_its_line_after_x3() {
    let catalogue = catalogue();
    let exit = Table::<Exit>::load(EXIT, &catalogue, &Spelled).expect("exit");
    let subjects = (0..4)
        .map(|_| Subject {
            state: ExitState::Holding,
            event: Some("mark".to_owned()),
        })
        .collect::<Vec<_>>();
    let input = MatrixInput {
        columns: ColumnInput::new(
            4,
            [
                (
                    "mark_raw",
                    Column::Number(vec![num(106), num(106), num(106), num(94)]),
                ),
                ("stop", Column::Number(vec![num(95); 4])),
                (
                    "guard_line",
                    Column::Number(vec![num(106), num(106), None, num(106)]),
                ),
                ("tp1_guard_set", pattern("TTFT")),
                ("tp1_guard_stop_selling", pattern("FTFF")),
                ("lot_holds_shares", pattern("TTTT")),
                ("lot_exiting_or_terminal", pattern("FFFF")),
                ("accumulate_lot", pattern("FFFF")),
                ("price_suspected", pattern("FFFF")),
                ("deadline_passed", pattern("FFFF")),
            ],
        )
        .expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &exit.predicates()).expect("atoms");
    let out = decide_batch(&exit, &subjects, &atoms).expect("decided");
    let protective = |i: usize| -> Vec<String> {
        independent_rows(&out[i])
            .into_iter()
            .filter(|row| row.starts_with("x3"))
            .collect()
    };
    assert_eq!(protective(0), ["x3g"]);
    assert!(protective(1).is_empty(), "{:?}", protective(1));
    assert!(protective(2).is_empty(), "{:?}", protective(2));
    assert_eq!(protective(3), ["x3", "x3g"]);
    let order = ComposeOrder::load(COMPOSE).expect("compose");
    let sells: Vec<String> = order.sells().iter().map(ToString::to_string).collect();
    let at = |row: &str| sells.iter().position(|sell| sell == row).expect(row);
    assert_eq!(at("exit.x3g"), at("exit.x3") + 1, "{sells:?}");
}
