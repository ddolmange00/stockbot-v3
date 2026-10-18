//! The TP1 guard's tables (`plan/impl/FLOW-1018.md` §1-7; lead T1.7 decision: one lot, the
//! guard): `pm.tp1` on hand-traced prints — the touch guards half (and withdraws the legs), a
//! touch while a sale or a buy works is deferred and recorded and the guard set once nothing
//! blocks it, fewer than two shares waives it — and exit `x3g`, the guard's stop, ranked right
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

/// | # | state | actionable | mark / TP1 | ≥ 2 shares | blocked | row |
/// |---|---|---|---|---|---|---|
/// | 0 | Set | T | 110 / 108 | T | F | t1guard → Guarded |
/// | 1 | Set | T | 110 / 108 | T | T | t1defer → Deferred |
/// | 2 | Set | T | 110 / 108 | F | F | t1waive → Waived |
/// | 3 | Set | T | 105 / 108 | T | F | default |
/// | 4 | Deferred | T | 100 / 108 | T | F | d1guard → Guarded (the touch happened) |
/// | 5 | Deferred | T | 110 / 108 | T | T | default (still blocked) |
/// | 6 | Guarded | T | 110 / 108 | T | F | t0 |
/// | 7 | Set, a day lot | T | 110 / 108 | T | T | t1line → Lined (FLOW-1018 §1-7 '프로필': every share's stop to the line) |
/// | 8 | Deferred, a day lot | T | 100 / 108 | T | F | d1line → Lined |
/// | 9 | Lined | T | 110 / 108 | T | F | t0 |
#[test]
fn the_tp1_table_follows_the_traced_prints() {
    let catalogue = catalogue();
    let tp1 = Table::<Tp1>::load(TP1, &catalogue, &Spelled).expect("tp1");
    let subjects = vec![
        mark(Tp1State::Set),
        mark(Tp1State::Set),
        mark(Tp1State::Set),
        mark(Tp1State::Set),
        mark(Tp1State::Deferred),
        mark(Tp1State::Deferred),
        mark(Tp1State::Guarded),
        mark(Tp1State::Set),
        mark(Tp1State::Deferred),
        mark(Tp1State::Lined),
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(
            10,
            [
                ("mark_actionable", pattern("TTTTTTTTTT")),
                (
                    "mark_raw",
                    Column::Number(vec![
                        num(110),
                        num(110),
                        num(110),
                        num(105),
                        num(100),
                        num(110),
                        num(110),
                        num(110),
                        num(100),
                        num(110),
                    ]),
                ),
                ("tp1_line", Column::Number(vec![num(108); 10])),
                ("lot_qty_ge_2", pattern("TTFTTTTTTT")),
                ("tp1_guard_blocked", pattern("FTFFFTFTFF")),
                ("profile_day", pattern("FFFFFFFTTT")),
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
        [
            "t1guard", "t1defer", "t1waive", "default", "d1guard", "default", "t0", "t1line",
            "d1line", "t0"
        ]
    );
    let next = |i: usize| match &out[i].chain {
        Outcome::Decided(decision) => Some(decision.next),
        _ => None,
    };
    assert_eq!(next(0), Some(Tp1State::Guarded));
    assert_eq!(next(1), Some(Tp1State::Deferred));
    assert_eq!(next(2), Some(Tp1State::Waived));
    assert_eq!(next(4), Some(Tp1State::Guarded));
    assert_eq!(next(7), Some(Tp1State::Lined));
    assert_eq!(next(8), Some(Tp1State::Lined));
    if let Outcome::Decided(decision) = &out[7].chain {
        let verbs: Vec<(Verb, Vec<String>)> = decision
            .actions
            .iter()
            .map(|action| (action.verb, action.args.clone()))
            .collect();
        assert_eq!(
            verbs,
            [
                (Verb::RaiseStop, vec!["tp1_guard_line".to_owned()]),
                (Verb::WithdrawLegs, vec!["PM_TP1_LEGS_WITHDRAWN".to_owned()]),
            ],
            "a day lot's TP1 sells nothing either: every share's stop to the line"
        );
    }
    if let Outcome::Decided(decision) = &out[0].chain {
        let verbs: Vec<(Verb, Vec<String>)> = decision
            .actions
            .iter()
            .map(|action| (action.verb, action.args.clone()))
            .collect();
        assert_eq!(
            verbs,
            [
                (Verb::GuardSet, vec!["tp1_guard_line".to_owned()]),
                (Verb::WithdrawLegs, vec!["PM_TP1_LEGS_WITHDRAWN".to_owned()]),
            ],
            "TP1 sells nothing: the guard, and the legs withdrawn"
        );
    }
    if let Outcome::Decided(decision) = &out[1].chain {
        assert!(
            decision
                .actions
                .iter()
                .any(|action| action.verb == Verb::Record
                    && action.args == ["PM_TP1_GUARD_DEFERRED"]),
            "a deferred touch is recorded, never dropped"
        );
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
