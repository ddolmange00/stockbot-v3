//! The pm table (`strategies/judge/pm.toml`, design appendix B) on hand-traced subjects: the V4
//! ladder of a lot that is no playbook lot (the open Shadow lots), the playbook variants, the
//! refusal codes of an add that was asked for and refused (and none where the row does not
//! apply), and compose's V4 rule that a tick whose raise moved the stop adds nothing.

mod common;

use std::collections::BTreeMap;

use common::{PM, Spelled, catalogue, chain_row, independent_rows, num, pattern};
use stock_domain::numeric::Price;
use stock_judge::{
    AtomMatrix, ComposeOrder, Machine, MachineDecisions, MatrixInput, RaiseContext, Subject, Table,
    compose_add, decide_batch, settle,
};
use stock_strategy::eval::{Column, ColumnInput};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum PmState {
    Live,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Pm;

impl Machine for Pm {
    const ID: &'static str = "pm";
    type State = PmState;

    fn states() -> &'static [(&'static str, PmState)] {
        &[("Live", PmState::Live)]
    }
}

/// | atom | 0 V4 | 1 V4 | 2 V4 | 3 PULL | 4 ACC |
/// |---|---|---|---|---|---|
/// | playbook_lot | F | F | F | T | F |
/// | accumulate_lot | F | F | F | F | T |
/// | reverse_signal_fires | T | F | F | F | F |
/// | structure_raise_ready | T | T | F | F | F |
/// | breakeven_raise_ready | F | T | F | F | F |
/// | pyramid_enabled, sleeve_swing | T | T | T | T | T |
/// | adds_lt_max | T | T | T | T | T |
/// | stop_ge_avg | T | T | F | T | T |
/// | new_high_close_and_mark, overheat_known, add_qty_ge_1, projected_stop_lt_mark | T | T | T | T | T |
/// | d1_close / overheat_line (overheat_clear) | 100 / 110 | 100 / 110 | 100 / 110 | 100 / 110 | 100 / 110 |
/// | pb_risk_defined, pb_breakeven_armed | F | F | F | T | F |
/// | pb_add_pullback_high_break, adds_lt_pb_max | F | F | F | T | F |
/// | trail_close / trail_prev_close / pullback_high (pullback_high_broken) | — | — | — | 105 / 99 / 100 | — |
/// | tick_rvol / rvol_min | — | — | — | 2 / 1 | — |
fn tick() -> (Vec<Subject<Pm>>, MatrixInput) {
    let subjects = (0..5)
        .map(|_| Subject {
            state: PmState::Live,
            event: Some("bar".to_owned()),
        })
        .collect();
    let all = "TTTTT";
    let columns = ColumnInput::new(
        5,
        [
            ("playbook_lot", pattern("FFFTF")),
            ("accumulate_lot", pattern("FFFFT")),
            ("reverse_signal_fires", pattern("TFFFF")),
            ("structure_raise_ready", pattern("TTFFF")),
            ("breakeven_raise_ready", pattern("FTFFF")),
            ("pyramid_enabled", pattern(all)),
            ("sleeve_swing", pattern(all)),
            ("adds_lt_max", pattern(all)),
            ("stop_ge_avg", pattern("TTFTT")),
            ("new_high_close_and_mark", pattern(all)),
            ("overheat_known", pattern(all)),
            ("d1_close", Column::Number(vec![num(100); 5])),
            ("overheat_line", Column::Number(vec![num(110); 5])),
            ("add_qty_ge_1", pattern(all)),
            ("projected_stop_lt_mark", pattern(all)),
            ("pb_risk_defined", pattern("FFFTF")),
            ("pb_breakeven_armed", pattern("FFFTF")),
            ("pb_add_pullback_high_break", pattern("FFFTF")),
            (
                "trail_close",
                Column::Number(vec![None, None, None, num(105), None]),
            ),
            (
                "trail_prev_close",
                Column::Number(vec![None, None, None, num(99), None]),
            ),
            ("pullback_high", Column::Number(vec![num(100); 5])),
            ("adds_lt_pb_max", pattern("FFFTF")),
            (
                "tick_rvol",
                Column::Number(vec![None, None, None, num(2), None]),
            ),
            ("rvol_min", Column::Number(vec![num(1); 5])),
        ],
    )
    .expect("columns");
    (
        subjects,
        MatrixInput {
            columns,
            causes: BTreeMap::new(),
        },
    )
}

#[test]
fn the_pm_table_follows_the_traced_subjects() {
    let catalogue = catalogue();
    let table = Table::<Pm>::load(PM, &catalogue, &Spelled).expect("pm");
    assert!(stock_judge::property::findings(&table, &catalogue).is_empty());
    let order = ComposeOrder::load(common::COMPOSE).expect("compose");
    order
        .check_rows(
            Pm::ID,
            table
                .rows()
                .iter()
                .map(|row| (row.id.as_str(), row.actions.as_slice())),
        )
        .expect("ranked");
    let (subjects, input) = tick();
    let atoms = AtomMatrix::build(&catalogue, &input, &table.predicates()).expect("atoms");
    let out = decide_batch(&table, &subjects, &atoms).expect("decided");

    // 0: V4 - the reverse signal and the structure raise both true (compose sells).
    assert_eq!(independent_rows(&out[0]), ["v1", "v2", "v4"]);
    // 1: V4 - both raise stages and the structural add.
    assert_eq!(independent_rows(&out[1]), ["v2", "v3", "v4"]);
    // 2: V4 - the add asked and refused on the stop under the average.
    assert!(independent_rows(&out[2]).is_empty());
    assert_eq!(
        out[2].refusals,
        [("v4".to_owned(), "stop_below_average".to_owned())]
    );
    // 3: a PM-PULL lot - break-even and the pullback-high add; the V4 rows do not apply, and
    // nothing is recorded refused for them.
    assert_eq!(independent_rows(&out[3]), ["b1", "b5_pull"]);
    assert!(out[3].refusals.is_empty());
    // 4: ACCUMULATE - held.
    assert_eq!(chain_row(&out[4]), "a1");
}

fn price(raw: i64) -> Price {
    Price::new(raw, 0).expect("price")
}

/// Subject 1 composed: the structure raise (100) and break-even (100) tie → the structure row;
/// it moves the stop (90), so the V4 lot's structural add is suppressed this tick.
#[test]
fn a_v4_tick_whose_raise_moves_the_stop_adds_nothing() {
    let catalogue = catalogue();
    let table = Table::<Pm>::load(PM, &catalogue, &Spelled).expect("pm");
    let order = ComposeOrder::load(common::COMPOSE).expect("compose");
    let (subjects, input) = tick();
    let atoms = AtomMatrix::build(&catalogue, &input, &table.predicates()).expect("atoms");
    let out = decide_batch(&table, &subjects, &atoms).expect("decided");
    let machines = [MachineDecisions::of(&out[1], PmState::Live)];
    let levels = |name: &str| match name {
        "hl_less_cushion" | "breakeven" => Some(price(100)),
        _ => None,
    };
    let align = |level: Price| Some(level);
    let context = RaiseContext {
        mark: Some(price(120)),
        stop: Some(price(90)),
        level: &levels,
        align: &align,
        filter_each: true,
    };
    let settled = settle(&order, &machines, &context).expect("settled");
    assert_eq!(settled.raise.as_ref().expect("a raise").row.row, "v2");
    assert!(settled.raise_moves_stop);
    let asks = settled.asks.clone();
    let plan = compose_add(&order, settled, asks, false).expect("plan");
    assert!(plan.add.is_none());
    assert_eq!(plan.suppressed_adds.len(), 1);
}
