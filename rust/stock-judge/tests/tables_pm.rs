//! The pm table (`strategies/judge/pm.toml`, design appendix B) on hand-traced subjects: the V4
//! ladder of a lot that is no playbook lot (the open Shadow lots), the playbook variants, the
//! refusal codes of an add that was asked for and refused (and none where the row does not
//! apply), and compose's V4 rule that a tick whose raise moved the stop adds nothing.

mod common;

use std::collections::BTreeMap;

use common::{PM, Spelled, catalogue, chain_row, independent_rows, num, pattern};
use stock_domain::numeric::Price;
use stock_judge::machines::{Pm, PmState};
use stock_judge::{
    AtomMatrix, ComposeOrder, Machine, MachineDecisions, MatrixInput, RaiseContext, Subject, Table,
    compose_add, decide_batch, settle,
};
use stock_strategy::eval::{Column, ColumnInput};

/// | atom | 0 V4 | 1 V4 | 2 V4 | 3 PULL | 4 V4 (no ⑥.5) | 5 PULL | 6 PULL |
/// |---|---|---|---|---|---|---|---|
/// | playbook_lot | F | F | F | T | F | T | T |
/// | reverse_signal_fires | T | F | F | F | F | F | F |
/// | structure_raise_ready | T | T | F | F | F | F | F |
/// | breakeven_raise_ready | F | T | F | F | F | F | F |
/// | pyramid_enabled | T | T | T | T | F | F | F |
/// | sleeve_swing | T | T | T | T | T | T | T |
/// | adds_lt_max | T | T | T | T | T | T | T |
/// | stop_ge_avg | T | T | F | T | T | F | F |
/// | new_high_close_and_mark, overheat_known, add_qty_ge_1, projected_stop_lt_mark | T | T | T | T | T | T | T |
/// | d1_close / overheat_line (overheat_clear) | 100 / 110 | 100 / 110 | 100 / 110 | 100 / 110 | 100 / 110 | 100 / 110 | 100 / 110 |
/// | pb_risk_defined, protected_zone_frozen, zone_raise_gt_stop | F | F | F | T | F | T | T |
/// | m5_reclaim_protected | F | F | F | T | F | T | F |
/// | zone_raise_ge_true_be | F | F | F | T | F | F | F |
/// | trigger_close / protected_zone_hi (trigger_close_gt_zone_hi) | — | — | — | 105 / 102 | — | 103 / 101 | — / 101 |
/// | pb_add_pullback_high_break, adds_lt_pb_max | F | F | F | T | F | F | F |
/// | pullback_high_broken | — | — | — | T | — | — | — |
/// | tick_rvol / rvol_min | — | — | — | 2 / 1 | — | — | — |
/// | m5_reclaim_protected_failed | F | F | F | F | F | F | T |
fn tick() -> (Vec<Subject<Pm>>, MatrixInput) {
    let subjects = (0..7)
        .map(|_| Subject {
            state: PmState::Live,
            event: Some("bar".to_owned()),
        })
        .collect();
    let all = "TTTTTTT";
    let columns = ColumnInput::new(
        7,
        [
            ("playbook_lot", pattern("FFFTFTT")),
            ("reverse_signal_fires", pattern("TFFFFFF")),
            ("structure_raise_ready", pattern("TTFFFFF")),
            ("breakeven_raise_ready", pattern("FTFFFFF")),
            ("pyramid_enabled", pattern("TTTTFFF")),
            ("sleeve_swing", pattern(all)),
            ("adds_lt_max", pattern(all)),
            ("stop_ge_avg", pattern("TTFTTFF")),
            ("new_high_close_and_mark", pattern(all)),
            ("overheat_known", pattern(all)),
            ("d1_close", Column::Number(vec![num(100); 7])),
            ("overheat_line", Column::Number(vec![num(110); 7])),
            ("add_qty_ge_1", pattern(all)),
            ("projected_stop_lt_mark", pattern(all)),
            ("pb_risk_defined", pattern("FFFTFTT")),
            ("protected_zone_frozen", pattern("FFFTFTT")),
            ("m5_reclaim_protected", pattern("FFFTFTF")),
            ("zone_raise_gt_stop", pattern("FFFTFTT")),
            ("zone_raise_ge_true_be", pattern("FFFTFFF")),
            ("m5_reclaim_protected_failed", pattern("FFFFFFT")),
            (
                "trigger_close",
                Column::Number(vec![None, None, None, num(105), None, num(103), None]),
            ),
            (
                "protected_zone_hi",
                Column::Number(vec![None, None, None, num(102), None, num(101), num(101)]),
            ),
            ("pb_add_pullback_high_break", pattern("FFFTFFF")),
            ("pullback_high_broken", pattern("---T---")),
            ("adds_lt_pb_max", pattern("FFFTFFF")),
            (
                "tick_rvol",
                Column::Number(vec![None, None, None, num(2), None, None, None]),
            ),
            ("rvol_min", Column::Number(vec![num(1); 7])),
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
    // 3: a PM-PULL lot - the support-confirmed true break-even (FLOW-1018 §1-6) and the
    // pullback-high add; the V4 rows do not apply, and nothing is recorded refused for them.
    assert_eq!(independent_rows(&out[3]), ["b1s_true", "b5_pull"]);
    assert!(out[3].refusals.is_empty());
    // 4: a V4 lot whose market does not pyramid, nothing else true: nothing (an ACCUMULATE lot
    //    is the bar scheduler's hold, not a pm row).
    assert!(independent_rows(&out[4]).is_empty());
    assert_eq!(chain_row(&out[4]), "default");
    // 5: a PM-PULL lot whose support-confirmed level is under the average plus the round trip:
    // the structural raise, never the true break-even (the two rows exclude each other).
    assert_eq!(independent_rows(&out[5]), ["b1s_struct"]);
    // 6: a PM-PULL lot whose protected zone's M5 reclaim was invalidated (FLOW-1018 §1-6): the
    // retirement row alone - no support-confirmed raise.
    assert_eq!(independent_rows(&out[6]), ["b1f"]);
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
