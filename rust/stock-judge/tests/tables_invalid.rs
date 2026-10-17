//! The invalid machine (`strategies/judge/invalid.toml`, map B.3) on hand-traced subjects: a
//! condition's first hold (its raise frozen, its code recorded) and its kept raise afterwards;
//! two conditions on one bar in the list's order; PULL L2 only with legs open; the entry bar
//! low and the gap midpoint frozen on the freeze event of the bar they price (decided before the
//! bar); an unknown condition skipped; the bar_step gate. Compose: the kept raise against the variant's breakeven, equal levels to the
//! variant's row (today's proposal is replaced only by a strictly higher level).

mod common;

use std::collections::BTreeMap;

use common::{COMPOSE, Spelled, catalogue, chain_row, independent_rows, pattern};
use stock_domain::numeric::Price;
use stock_judge::machines::{Invalid, InvalidState};
use stock_judge::{
    Action, AtomMatrix, ComposeOrder, Decided, Machine, MachineDecisions, MatrixInput,
    RaiseContext, RowRef, Subject, Table, Verb, decide_batch, settle,
};
use stock_strategy::eval::ColumnInput;

const INVALID: &str = include_str!("../../../strategies/judge/invalid.toml");

fn spelled(actions: &[Action]) -> Vec<String> {
    actions
        .iter()
        .map(|action| format!("{:?}({})", action.verb, action.args.join(", ")))
        .collect()
}

#[test]
fn the_invalid_table_loads_and_every_raise_is_ranked() {
    let catalogue = catalogue();
    let order = ComposeOrder::load(COMPOSE).expect("compose");
    let table = Table::<Invalid>::load(INVALID, &catalogue, &Spelled).expect("invalid");
    order
        .check_rows(
            Invalid::ID,
            table
                .rows()
                .iter()
                .map(|r| (r.id.as_str(), r.actions.as_slice())),
        )
        .expect("invalid ranked");
}

/// | # | lot | conditions (applies · taken · holds) | legs open | to freeze | rows |
/// |---|---|---|---|---|---|
/// | 0 | PB-BRK | B2 · F · T | — | — | brk_b2 |
/// | 1 | PB-BRK | B2 · T · T | — | — | brk_b2_kept |
/// | 2 | PB-RET | P2 · F · T, P3 · F · T | — | — | ret_p2, ret_p3 |
/// | 3 | PB-PULL | L1 · F · F, L2 · F · T | F | — | — |
/// | 4 | PB-PULL | L1 · T · T, L2 · F · T | T | — | pull_l2 |
/// | 5 | PB-MOM | M2 · F · T | — | entry bar low | freeze_entry_bar_low (freeze), mom_m2 (bar) |
/// | 6 | PB-EVT | E2 · F · U | — | gap midpoint | freeze_gap_mid (freeze) |
/// | 7 | PB-BRK, gate closed | B2 · F · T | — | — | — |
#[test]
fn the_conditions_follow_the_traced_subjects() {
    let catalogue = catalogue();
    let table = Table::<Invalid>::load(INVALID, &catalogue, &Spelled).expect("invalid");
    let on = |event: &str| {
        (0..8)
            .map(|_| Subject {
                state: InvalidState::Watching,
                event: Some(event.to_owned()),
            })
            .collect::<Vec<_>>()
    };
    let subjects = on("bar");
    let columns = vec![
        ("playbook_lot", pattern("TTTTTTTT")),
        ("invalid_ready", pattern("TTTTTTTF")),
        ("invalid_brk_b2_applies", pattern("TTFFFFFT")),
        ("invalid_brk_b2_taken", pattern("FTFFFFFF")),
        ("invalid_brk_b2_condition", pattern("TTFFFFFT")),
        ("invalid_ret_p2_applies", pattern("FFTFFFFF")),
        ("invalid_ret_p2_taken", pattern("FFFFFFFF")),
        ("invalid_ret_p2_condition", pattern("FFTFFFFF")),
        ("invalid_ret_p3_applies", pattern("FFTFFFFF")),
        ("invalid_ret_p3_taken", pattern("FFFFFFFF")),
        ("invalid_ret_p3_condition", pattern("FFTFFFFF")),
        ("invalid_pull_l1_applies", pattern("FFFTTFFF")),
        ("invalid_pull_l1_taken", pattern("FFFFTFFF")),
        ("invalid_pull_l1_condition", pattern("FFFFTFFF")),
        ("invalid_pull_l2_applies", pattern("FFFTTFFF")),
        ("invalid_pull_l2_taken", pattern("FFFFFFFF")),
        ("invalid_pull_l2_condition", pattern("FFFTTFFF")),
        ("legs_open", pattern("FFFFTFFF")),
        ("entry_bar_low_to_freeze", pattern("FFFFFTFF")),
        ("invalid_mom_m2_applies", pattern("FFFFFTFF")),
        ("invalid_mom_m2_taken", pattern("FFFFFFFF")),
        ("invalid_mom_m2_condition", pattern("FFFFFTFF")),
        ("gap_mid_to_freeze", pattern("FFFFFFTF")),
        ("invalid_evt_e2_applies", pattern("FFFFFFTF")),
        ("invalid_evt_e2_taken", pattern("FFFFFFFF")),
        ("invalid_evt_e2_condition", pattern("FFFFFF-F")),
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(8, columns).expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &table.predicates()).expect("atoms");
    let out = decide_batch(&table, &subjects, &atoms).expect("decided");
    let frozen = decide_batch(&table, &on("freeze"), &atoms).expect("decided");

    let rows: Vec<Vec<String>> = out.iter().map(independent_rows).collect();
    assert_eq!(rows[0], ["brk_b2"]);
    assert_eq!(rows[1], ["brk_b2_kept"]);
    assert_eq!(rows[2], ["ret_p2", "ret_p3"]);
    assert!(rows[3].is_empty(), "L2 with no leg open: {:?}", rows[3]);
    assert_eq!(rows[4], ["pull_l2"]);
    assert_eq!(rows[5], ["mom_m2"]);
    assert!(rows[6].is_empty(), "E2 unknown: {:?}", rows[6]);
    assert!(rows[7].is_empty(), "gate closed: {:?}", rows[7]);
    for decisions in out.iter().chain(&frozen) {
        assert_eq!(chain_row(decisions), "default");
    }
    // The freeze event before the bar: the entry bar low and the gap midpoint, nothing else.
    let freezes: Vec<Vec<String>> = frozen.iter().map(independent_rows).collect();
    assert_eq!(freezes[5], ["freeze_entry_bar_low"]);
    assert_eq!(freezes[6], ["freeze_gap_mid"]);
    for (i, row) in freezes
        .iter()
        .enumerate()
        .filter(|(i, _)| ![5, 6].contains(i))
    {
        assert!(row.is_empty(), "{i}: {row:?}");
    }

    // The first hold raises, freezes the level it raised to and records the code; the kept
    // row raises to the frozen level and records nothing.
    assert_eq!(
        spelled(&out[0].independent[0].actions),
        [
            "RaiseStop(brk_b2_raise)",
            "Freeze(brk_b2_raise)",
            "Record(PM_INVALID_BRK_B2)"
        ]
    );
    assert_eq!(
        spelled(&out[1].independent[0].actions),
        ["RaiseStop(brk_b2_raise)"]
    );
    // A wait-type condition withdraws the legs under its code.
    assert_eq!(
        spelled(&out[2].independent[0].actions),
        [
            "WithdrawLegs(PM_INVALID_RET_P2)",
            "Record(PM_INVALID_RET_P2)"
        ]
    );
    // PB-MOM's raise reads the entry bar low the freeze event froze: no second freeze.
    assert_eq!(
        spelled(&out[5].independent[0].actions),
        ["RaiseStop(entry_bar_low)", "Record(PM_INVALID_MOM_M2)"]
    );
    // An unknown condition is skipped, not noted.
    assert!(
        !atoms
            .noted()
            .any(|(name, _)| name == "invalid_evt_e2_condition")
    );
}

fn price(raw: i64) -> Price {
    Price::new(raw, 0).expect("price")
}

fn aligned(level: Price) -> Option<Price> {
    Some(level)
}

/// The kept B2 raise beside the variant's support-confirmed break-even (`pm.b1s_true`, FLOW-1018
/// §1-6) on a playbook lot, mark 200: at
/// equal levels the variant's row stands (`invalid_step` replaces the proposal only when
/// strictly higher); one unit higher, the kept raise wins.
#[test]
fn a_kept_raise_wins_only_when_strictly_higher() {
    let order = ComposeOrder::load(COMPOSE).expect("compose");
    let machines = || {
        vec![
            MachineDecisions {
                machine: "pm".to_owned(),
                decided: vec![Decided {
                    row: RowRef::parse("pm.b1s_true").expect("row"),
                    actions: vec![Action {
                        verb: Verb::RaiseStop,
                        args: vec!["protected_zone_lo_less_cushion".to_owned()],
                    }],
                    code: Some("BREAKEVEN_ARM".to_owned()),
                    protective: false,
                }],
                transition: None,
            },
            MachineDecisions {
                machine: "invalid".to_owned(),
                decided: vec![Decided {
                    row: RowRef::parse("invalid.brk_b2_kept").expect("row"),
                    actions: vec![Action {
                        verb: Verb::RaiseStop,
                        args: vec!["brk_b2_raise".to_owned()],
                    }],
                    code: Some("PM_INVALID_BRK_B2".to_owned()),
                    protective: false,
                }],
                transition: None,
            },
        ]
    };
    let equal = |name: &str| match name {
        "protected_zone_lo_less_cushion" | "brk_b2_raise" => Some(price(100)),
        _ => None,
    };
    let context = RaiseContext {
        mark: Some(price(200)),
        stop: Some(price(90)),
        level: &equal,
        align: &aligned,
        filter_each: false,
    };
    let settled = settle(&order, &machines(), &context).expect("settled");
    let raise = settled.raise.expect("a raise");
    assert_eq!(raise.row, RowRef::parse("pm.b1s_true").expect("row"));

    let higher = |name: &str| match name {
        "protected_zone_lo_less_cushion" => Some(price(100)),
        "brk_b2_raise" => Some(price(101)),
        _ => None,
    };
    let context = RaiseContext {
        level: &higher,
        ..context
    };
    let settled = settle(&order, &machines(), &context).expect("settled");
    let raise = settled.raise.expect("a raise");
    assert_eq!(
        raise.row,
        RowRef::parse("invalid.brk_b2_kept").expect("row")
    );
    assert_eq!(raise.level, price(101));
}
