//! A person's higher stop lines (owner ticket design 2026-10-19, lead 10-19): exit `x3h` — a print
//! at or under the highest of a person's stop lines above the lot's stop sells those lines'
//! shares, a protective partial sell like `x3g` — one sale at a time, never without such a line,
//! and ranked right after the TP1 guard's stop (the lot's own stop, its lowest line, first).

mod common;

use std::collections::BTreeMap;

use common::{COMPOSE, EXIT, Spelled, catalogue, independent_rows, num, pattern};
use stock_judge::machines::{Exit, ExitState};
use stock_judge::{AtomMatrix, ComposeOrder, MatrixInput, Subject, Table, decide_batch};
use stock_strategy::eval::{Column, ColumnInput};

/// | # | a higher line | mark_raw / highest line / stop | its sale works | rows |
/// |---|---|---|---|---|
/// | 0 | T | 98 / 98 / 95 | F | x3h |
/// | 1 | T | 98 / 98 / 95 | T | — (one sale at a time) |
/// | 2 | F | 98 / — / 95 | F | — (no higher line: x3's alone) |
/// | 3 | T | 94 / 98 / 95 | F | x3, x3h (compose ranks x3 first) |
/// | 4 | T | 99 / 98 / 95 | F | — (over the line) |
#[test]
fn x3h_sells_a_persons_higher_stop_lines_at_their_touch_after_x3() {
    let catalogue = catalogue();
    let exit = Table::<Exit>::load(EXIT, &catalogue, &Spelled).expect("exit");
    let subjects = (0..5)
        .map(|_| Subject {
            state: ExitState::Holding,
            event: Some("mark".to_owned()),
        })
        .collect::<Vec<_>>();
    let input = MatrixInput {
        columns: ColumnInput::new(
            5,
            [
                (
                    "mark_raw",
                    Column::Number(vec![num(98), num(98), num(98), num(94), num(99)]),
                ),
                ("stop", Column::Number(vec![num(95); 5])),
                (
                    "human_line",
                    Column::Number(vec![num(98), num(98), None, num(98), num(98)]),
                ),
                ("human_lines_set", pattern("TTFTT")),
                ("human_line_selling", pattern("FTFFF")),
                ("tp1_guard_set", pattern("FFFFF")),
                ("tp1_guard_stop_selling", pattern("FFFFF")),
                ("lot_holds_shares", pattern("TTTTT")),
                ("lot_exiting_or_terminal", pattern("FFFFF")),
                ("accumulate_lot", pattern("FFFFF")),
                ("price_suspected", pattern("FFFFF")),
                ("deadline_passed", pattern("FFFFF")),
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
    assert_eq!(protective(0), ["x3h"]);
    assert!(protective(1).is_empty(), "{:?}", protective(1));
    assert!(protective(2).is_empty(), "{:?}", protective(2));
    assert_eq!(protective(3), ["x3", "x3h"]);
    assert!(protective(4).is_empty(), "{:?}", protective(4));
    let order = ComposeOrder::load(COMPOSE).expect("compose");
    let sells: Vec<String> = order.sells().iter().map(ToString::to_string).collect();
    let at = |row: &str| sells.iter().position(|sell| sell == row).expect(row);
    assert_eq!(at("exit.x3h"), at("exit.x3g") + 1, "{sells:?}");
    assert!(at("exit.x3") < at("exit.x3h"));
}
