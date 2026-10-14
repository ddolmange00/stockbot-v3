//! The arbitration machine (`strategies/judge/arbitration.toml`, design appendix F, A7) on
//! hand-traced requests of one batch: a starter superseded by a trigger of its instrument, a
//! second request of a claimed instrument, a starter and a trigger past the frame budget, a cash
//! denial with its competing opportunity, a sector denial, a grant.

mod common;

use std::collections::BTreeMap;

use common::{Spelled, catalogue, chain_row, independent_rows, pattern};
use stock_judge::{AtomMatrix, ComposeOrder, Machine, MatrixInput, Subject, Table, decide_batch};
use stock_strategy::eval::{Column, ColumnInput};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ArbitrationState {
    Requested,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Arbitration;

impl Machine for Arbitration {
    const ID: &'static str = "arbitration";
    type State = ArbitrationState;

    fn states() -> &'static [(&'static str, ArbitrationState)] {
        &[("Requested", ArbitrationState::Requested)]
    }
}

const ARBITRATION: &str = include_str!("../../../strategies/judge/arbitration.toml");

#[test]
fn the_arbitration_table_loads_ranks_nothing_and_has_no_unreachable_row() {
    let catalogue = catalogue();
    let order = ComposeOrder::load(common::COMPOSE).expect("compose");
    let table = Table::<Arbitration>::load(ARBITRATION, &catalogue, &Spelled).expect("arbitration");
    order
        .check_rows(
            Arbitration::ID,
            table
                .rows()
                .iter()
                .map(|r| (r.id.as_str(), r.actions.as_slice())),
        )
        .expect("arbitration sells, raises and adds nothing");
    assert!(stock_judge::property::findings(&table, &catalogue).is_empty());
}

/// | # | request | facts | rows |
/// |---|---|---|---|
/// | 0 | starter | a trigger of its instrument in the batch | a0 |
/// | 1 | trigger | an earlier request claimed the instrument | a1 |
/// | 2 | starter | past the frame budget | a2s (skipped, no record) |
/// | 3 | trigger | past the frame budget | a2 |
/// | 4 | trigger | INSUFFICIENT_CASH, alone it would be granted | a3 + a7c |
/// | 5 | trigger | SECTOR_CONCENTRATION | a6 |
/// | 6 | trigger | granted | — |
#[test]
fn each_request_follows_its_traced_result() {
    let catalogue = catalogue();
    let table = Table::<Arbitration>::load(ARBITRATION, &catalogue, &Spelled).expect("arbitration");
    let subjects = (0..7)
        .map(|_| Subject {
            state: ArbitrationState::Requested,
            event: Some("arbitrate".to_owned()),
        })
        .collect::<Vec<_>>();
    let denial = [
        "NONE",
        "NONE",
        "NONE",
        "NONE",
        "INSUFFICIENT_CASH",
        "SECTOR_CONCENTRATION",
        "NONE",
    ]
    .iter()
    .map(|code| Some((*code).to_owned()))
    .collect();
    let input = MatrixInput {
        columns: ColumnInput::new(
            7,
            [
                ("class_starter", pattern("TFTFFFF")),
                ("trigger_planned_same_instrument", pattern("TFFFFFF")),
                ("instrument_claimed_earlier", pattern("FTFFFFF")),
                ("beyond_frame_budget", pattern("FFTTFFF")),
                ("arb_competing", pattern("FFFFTFF")),
                ("arb_denial", Column::Code(denial)),
            ],
        )
        .expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &table.predicates()).expect("atoms");
    let out = decide_batch(&table, &subjects, &atoms).expect("decided");
    let rows: Vec<String> = out.iter().map(chain_row).collect();
    assert_eq!(rows, ["a0", "a1", "a2s", "a2", "a3", "a6", "default"]);
    assert_eq!(independent_rows(&out[4]), ["a7c"]);
    assert!(independent_rows(&out[5]).is_empty());
}
