//! The entry machine (`strategies/judge/entry.toml`, design appendix G, map E): the kernel
//! table (stock-strategy lifecycle/entry.rs, state × classify's outcome) checked cell by cell
//! over every guard verdict of WATCH and ARMED, then the markers (the T4 hold, the chase cap),
//! the family gate before an arm or a trigger, and the blocked capabilities.

mod common;

use std::collections::BTreeMap;

use common::{Spelled, catalogue, chain_row, num, truths};
use stock_judge::{
    AtomMatrix, ComposeOrder, Machine, MatrixInput, Outcome, Subject, Table, decide_batch,
};
use stock_strategy::eval::{Column, ColumnInput};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum EntryState {
    Watch,
    Armed,
    Triggered,
    OrderPending,
    Active,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry;

impl Machine for Entry {
    const ID: &'static str = "entry";
    type State = EntryState;

    fn states() -> &'static [(&'static str, EntryState)] {
        &[
            ("Watch", EntryState::Watch),
            ("Armed", EntryState::Armed),
            ("Triggered", EntryState::Triggered),
            ("OrderPending", EntryState::OrderPending),
            ("Active", EntryState::Active),
        ]
    }
}

const ENTRY: &str = include_str!("../../../strategies/judge/entry.toml");

/// One cell of the kernel table: the state and the three guards' verdicts (`None` = undecidable).
type Cell = (EntryState, Option<bool>, Option<bool>, Option<bool>);

/// The kernel's classify (stock-strategy eval `classify`): `None` = undecidable.
fn outcome(invalidate: Option<bool>, arm: Option<bool>, trigger: Option<bool>) -> &'static str {
    match (invalidate, arm, trigger) {
        (Some(true), _, _) => "Invalidated",
        (Some(false), Some(true), Some(true)) => "Triggered",
        (Some(false), Some(true), Some(false)) => "Armed",
        (Some(false), Some(false), _) => "Inert",
        _ => "Undecidable",
    }
}

/// The kernel's table (lifecycle/entry.rs): the row the table must decide and the state after.
fn kernel(state: EntryState, outcome: &str) -> (&'static str, EntryState) {
    match (state, outcome) {
        (_, "Invalidated") => ("invalidate", EntryState::Watch),
        (_, "Undecidable") => ("UNJUDGED", state),
        (EntryState::Watch, "Inert") => ("w_wait", EntryState::Watch),
        (EntryState::Watch, _) => ("w_arm", EntryState::Armed),
        (_, "Inert") => ("a_disarm", EntryState::Watch),
        (_, "Armed") => ("a_wait", EntryState::Armed),
        _ => ("a_trigger", EntryState::Triggered),
    }
}

#[test]
fn the_entry_table_loads_ranks_nothing_and_has_no_unreachable_row() {
    let catalogue = catalogue();
    let order = ComposeOrder::load(common::COMPOSE).expect("compose");
    let entry = Table::<Entry>::load(ENTRY, &catalogue, &Spelled).expect("entry");
    order
        .check_rows(
            Entry::ID,
            entry
                .rows()
                .iter()
                .map(|r| (r.id.as_str(), r.actions.as_slice())),
        )
        .expect("entry sells, raises and adds nothing");
    assert!(stock_judge::property::findings(&entry, &catalogue).is_empty());
}

#[test]
fn every_cell_of_the_kernel_table_decides_the_same() {
    let catalogue = catalogue();
    let entry = Table::<Entry>::load(ENTRY, &catalogue, &Spelled).expect("entry");
    let verdicts = [Some(true), Some(false), None];
    let mut cells: Vec<Cell> = Vec::new();
    for state in [EntryState::Watch, EntryState::Armed] {
        for invalidate in verdicts {
            for arm in verdicts {
                for trigger in verdicts {
                    cells.push((state, invalidate, arm, trigger));
                }
            }
        }
    }
    let subjects = cells
        .iter()
        .map(|(state, ..)| Subject {
            state: *state,
            event: Some("scan".to_owned()),
        })
        .collect::<Vec<_>>();
    let column =
        |pick: fn(&Cell) -> Option<bool>| truths(&cells.iter().map(pick).collect::<Vec<_>>());
    let input = MatrixInput {
        columns: ColumnInput::new(
            cells.len(),
            [
                (
                    "entry_required_ready",
                    truths(&vec![Some(true); cells.len()]),
                ),
                ("entry_invalidate", column(|cell| cell.1)),
                ("entry_can_arm", column(|cell| cell.2)),
                ("entry_can_trigger", column(|cell| cell.3)),
            ],
        )
        .expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &entry.predicates()).expect("atoms");
    let out = decide_batch(&entry, &subjects, &atoms).expect("decided");
    assert_eq!(out.len(), 54);
    for (cell, decisions) in cells.iter().zip(&out) {
        let (state, invalidate, arm, trigger) = *cell;
        let (row, after) = kernel(state, outcome(invalidate, arm, trigger));
        let (got, got_after) = match &decisions.chain {
            Outcome::Decided(decision) => (decision.row.as_str(), decision.next),
            Outcome::Unjudged { .. } => ("UNJUDGED", state),
        };
        assert_eq!((got, got_after), (row, after), "cell {cell:?}");
    }
}

/// | # | state | arm | trigger | held | chased | family | row |
/// |---|---|---|---|---|---|---|---|
/// | 0 | Watch | F | — | T | — | — | w_held |
/// | 1 | Armed | F | — | — | T | — | a_chase → Watch |
/// | 2 | Armed | T | F | T | — | — | a_held_armed |
/// | 3 | Watch | T | F | — | — | mismatch | w_family |
/// | 4 | Armed | T | T | — | — | unresolved | a_family_unresolved |
/// | 5 | Watch | — | — | — | — | — | blocked capabilities: undecided at `blocked` |
#[test]
fn markers_the_family_gate_and_blocked_capabilities_follow_the_traced_entries() {
    let catalogue = catalogue();
    let entry = Table::<Entry>::load(ENTRY, &catalogue, &Spelled).expect("entry");
    let states = [
        EntryState::Watch,
        EntryState::Armed,
        EntryState::Armed,
        EntryState::Watch,
        EntryState::Armed,
        EntryState::Watch,
    ];
    let subjects = states
        .iter()
        .map(|state| Subject {
            state: *state,
            event: Some("scan".to_owned()),
        })
        .collect::<Vec<_>>();
    let t = Some(true);
    let f = Some(false);
    let input = MatrixInput {
        columns: ColumnInput::new(
            6,
            [
                ("entry_required_ready", truths(&[t, t, t, t, t, None])),
                ("entry_invalidate", truths(&[f, f, f, f, f, f])),
                ("entry_can_arm", truths(&[f, f, t, t, t, t])),
                ("entry_can_trigger", truths(&[None, None, f, f, t, t])),
                ("setup_fire", truths(&[t, f, t, f, f, f])),
                ("setup_hold_pressure", truths(&[t; 6])),
                ("tick_rvol", Column::Number(vec![num(2); 6])),
                ("anticipatory_rvol_min", Column::Number(vec![num(1); 6])),
                ("entry_chase_exceeded", truths(&[f, t, f, f, f, f])),
                ("entry_family_mismatch", truths(&[f, f, f, t, f, f])),
                ("entry_family_unresolved", truths(&[f, f, f, f, t, f])),
            ],
        )
        .expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &entry.predicates()).expect("atoms");
    let out = decide_batch(&entry, &subjects, &atoms).expect("decided");
    let rows: Vec<String> = out.iter().map(chain_row).collect();
    assert_eq!(
        rows,
        [
            "w_held",
            "a_chase",
            "a_held_armed",
            "w_family",
            "a_family_unresolved",
            "UNJUDGED:blocked"
        ]
    );
    if let Outcome::Decided(decision) = &out[1].chain {
        assert_eq!(decision.next, EntryState::Watch);
    }
}
