//! The ladder machine (`strategies/judge/ladder.toml`, design appendix D, map C.6-C.10) and its
//! re-arm latch (`ladder_rearm.toml`) on hand-traced rungs: a print's legs (traded through over
//! the floor sent marketable, through the floor written off, the next leg armed in the band,
//! a leg under a risen stop folded), a losing pyramid add withdrawn, the capital-action hold,
//! the re-arm and the partial-leg note on `mark_rearm`, the held profile entry withdrawn; the
//! main entry and what it withdraws, a pyramid's plan withdrawal, the scenario's close, the
//! drain and the clock's withdrawals; the latch keeping the first reason.

mod common;

use std::collections::BTreeMap;

use common::{COMPOSE, Spelled, catalogue, chain_row, pattern};
use stock_domain::numeric::Fixed;
use stock_judge::machines::{
    Ladder, LadderRearm as Rearm, LadderRearmState as RearmState, RungState,
};
use stock_judge::{
    Action, AtomMatrix, ComposeOrder, Machine, MatrixInput, Outcome, Subject, Table, decide_batch,
    waiting,
};
use stock_strategy::eval::{Column, ColumnInput, Kleene};

const LADDER: &str = include_str!("../../../strategies/judge/ladder.toml");
const REARM: &str = include_str!("../../../strategies/judge/ladder_rearm.toml");

fn rung(state: RungState, event: &str) -> Subject<Ladder> {
    Subject {
        state,
        event: Some(event.to_owned()),
    }
}

fn fixed(raw: i64, scale: u8) -> Option<Fixed> {
    Some(Fixed::new(raw, scale).expect("fixed"))
}

fn whole(values: &[Option<i64>]) -> Column {
    Column::Number(
        values
            .iter()
            .map(|value| value.and_then(|raw| fixed(raw, 0)))
            .collect(),
    )
}

fn input(subjects: usize, columns: Vec<(&str, Column)>) -> MatrixInput {
    MatrixInput {
        columns: ColumnInput::new(subjects, columns).expect("columns"),
        causes: BTreeMap::new(),
    }
}

fn chain_actions(decisions: &stock_judge::Decisions<Ladder>) -> Vec<String> {
    match &decisions.chain {
        Outcome::Decided(decision) => decision
            .actions
            .iter()
            .map(|action: &Action| format!("{:?}({})", action.verb, action.args.join(", ")))
            .collect(),
        Outcome::Unjudged { row, .. } => vec![format!("UNJUDGED:{row}")],
    }
}

#[test]
fn the_ladder_tables_load_and_every_add_is_ranked() {
    let catalogue = catalogue();
    let order = ComposeOrder::load(COMPOSE).expect("compose");
    let ladder = Table::<Ladder>::load(LADDER, &catalogue, &Spelled).expect("ladder");
    let rearm = Table::<Rearm>::load(REARM, &catalogue, &Spelled).expect("ladder.rearm");
    order
        .check_rows(
            Ladder::ID,
            ladder
                .rows()
                .iter()
                .map(|r| (r.id.as_str(), r.actions.as_slice())),
        )
        .expect("ladder ranked");
    order
        .check_rows(
            Rearm::ID,
            rearm
                .rows()
                .iter()
                .map(|r| (r.id.as_str(), r.actions.as_slice())),
        )
        .expect("ladder.rearm ranked");
    assert!(stock_judge::property::findings(&ladder, &catalogue).is_empty());
    assert!(stock_judge::property::findings(&rearm, &catalogue).is_empty());
}

/// Lots A (mark 115, stop 100, floor 105), B (mark 103), C (stop risen to 112), D (a V4 lot's
/// pyramid add), E (capital action suspected), F and G (`mark_rearm`), H (a profile lot holding
/// nothing, its entry hold pressing).
///
/// | # | lot | rung | state | event | trigger | ceiling | first | rows |
/// |---|---|---|---|---|---|---|---|---|
/// | 0 | A | leg 1 | Planned | mark | 120 | 121.2 | T | l9: traded through, over the floor → marketable |
/// | 1 | A | leg 2 | Planned | mark | 110 | 111.1 | F | — |
/// | 2 | A | leg 3 | Planned | mark | 104 | 105.04 | F | — |
/// | 3 | B | leg 1 | Planned | mark | 120 | 121.2 | F | l10: through the floor → written off |
/// | 4 | B | leg 3 | Planned | mark | 102 | 103.02 | T | l11: 103 within the band |
/// | 5 | C | leg 2 | Planned | mark | 110 | 111.1 | F | l8: under the stop 112 |
/// | 6 | D | pyramid | Working | mark | — | — | — | l2: 95 at or under the average 100 |
/// | 7 | E | leg 2 | Planned | mark | 110 | 111.1 | F | l1 |
/// | 8 | F | leg 2 | Reaped | mark_rearm | 110 | 111.1 | F | l7: re-armed |
/// | 9 | G | leg 2 | Reaped | mark_rearm | 110 | 111.1 | F | l6p: part-filled, noted |
/// | 10 | H | entry | Working | mark | — | — | — | l3: withdrawn |
/// | 11 | H | leg 1 | Planned | mark | 110 | 111.1 | F | l3n |
#[test]
fn a_print_moves_the_legs_as_the_traced_rungs() {
    let catalogue = catalogue();
    let ladder = Table::<Ladder>::load(LADDER, &catalogue, &Spelled).expect("ladder");
    let subjects = vec![
        rung(RungState::Planned, "mark"),
        rung(RungState::Planned, "mark"),
        rung(RungState::Planned, "mark"),
        rung(RungState::Planned, "mark"),
        rung(RungState::Planned, "mark"),
        rung(RungState::Planned, "mark"),
        rung(RungState::Working, "mark"),
        rung(RungState::Planned, "mark"),
        rung(RungState::Reaped, "mark_rearm"),
        rung(RungState::Reaped, "mark_rearm"),
        rung(RungState::Working, "mark"),
        rung(RungState::Planned, "mark"),
    ];
    let tick = input(
        12,
        vec![
            ("rung_is_leg", pattern("TTTTTT F TTT F T")),
            ("rung_is_pyramid", pattern("FFFFFF T FFF F F")),
            ("rung_is_entry", pattern("FFFFFF F FFF T F")),
            ("rung_is_main", pattern("FFFFFF F FFF F F")),
            ("lot_terminal", pattern("FFFFFF F FFF F F")),
            ("mark_before_rebase", pattern("FFFFFF F FFF F F")),
            ("x_exit_decided", pattern("FFFFFF F FFF F F")),
            ("ca_suspect_active", pattern("FFFFFF F TFF F F")),
            ("ladder_lot", pattern("TTTTTT F TTT T T")),
            ("held_entry_withdrawal", pattern("FFFFFF F FFF T T")),
            ("contradicted", pattern("FFFFFF F FFF F F")),
            ("lot_open_or_reducing", pattern("TTTTTT T TTT T T")),
            ("lot_holds_shares", pattern("TTTTTT T TTT F F")),
            ("entry_is_live", pattern("FFFFFF F FFF T T")),
            ("mark_actionable", pattern("TTTTTT T TTT T T")),
            ("x_model", pattern("FFFFFF F FTT F F")),
            ("profile_lot", pattern("FFFFFF F FFT T T")),
            ("leg_partially_filled", pattern("FFFFFF F FFT F F")),
            ("leg_partial_noted", pattern("FFFFFF F FFF F F")),
            ("rearm_allowed", pattern("FFFFFF F FTF F F")),
            ("rung_rearmable", pattern("FFFFFF F FTF F F")),
            ("first_planned_leg", pattern("TFFFTF F FFF F F")),
            (
                "mark",
                whole(&[
                    Some(115),
                    Some(115),
                    Some(115),
                    Some(103),
                    Some(103),
                    Some(115),
                    Some(95),
                    Some(115),
                    Some(115),
                    Some(115),
                    Some(115),
                    Some(115),
                ]),
            ),
            (
                "stop",
                whole(&[
                    Some(100),
                    Some(100),
                    Some(100),
                    Some(100),
                    Some(100),
                    Some(112),
                    Some(90),
                    Some(100),
                    Some(100),
                    Some(100),
                    Some(100),
                    Some(100),
                ]),
            ),
            ("avg_price", whole(&[Some(100); 12])),
            (
                "leg_trigger",
                whole(&[
                    Some(120),
                    Some(110),
                    Some(104),
                    Some(120),
                    Some(102),
                    Some(110),
                    None,
                    Some(110),
                    Some(110),
                    Some(110),
                    None,
                    Some(110),
                ]),
            ),
            ("ladder_floor", whole(&[Some(105); 12])),
            (
                "leg_arming_ceiling",
                Column::Number(vec![
                    fixed(1212, 1),
                    fixed(1111, 1),
                    fixed(10504, 2),
                    fixed(1212, 1),
                    fixed(10302, 2),
                    fixed(1111, 1),
                    None,
                    fixed(1111, 1),
                    fixed(1111, 1),
                    fixed(1111, 1),
                    None,
                    fixed(1111, 1),
                ]),
            ),
        ],
    );
    let atoms = AtomMatrix::build(&catalogue, &tick, &ladder.predicates()).expect("atoms");
    let out = decide_batch(&ladder, &subjects, &atoms).expect("decided");

    let rows: Vec<String> = out.iter().map(chain_row).collect();
    assert_eq!(
        rows,
        [
            "l9", "default", "default", "l10", "l11", "l8", "l2", "l1", "l7", "l6p", "l3", "l3n"
        ]
    );
    assert_eq!(chain_actions(&out[0]), ["AskAdd(LEG)"]);
    assert_eq!(chain_actions(&out[3]), ["DiscardRung(LADDER_DISCARD)"]);
    assert_eq!(
        chain_actions(&out[5]),
        [
            "DiscardRung(LADDER_UNDER_STOP)",
            "Emit(stop)",
            "Emit(average)"
        ]
    );
    assert_eq!(chain_actions(&out[6]), ["Cancel(ADD_OUT_OF_PROFIT)"]);
    assert_eq!(chain_actions(&out[8]), ["RearmRung()"]);
    assert_eq!(chain_actions(&out[9]), ["Record(LADDER_LEG_PARTIAL)"]);
    assert_eq!(chain_actions(&out[10]), ["Cancel(ENTRY_HOLD_WITHDRAWN)"]);
    // The held-entry lot's leg: nothing (the kernel ends the print there), no action.
    assert!(chain_actions(&out[11]).is_empty());
}

/// FLOW-1018 §1-9 (lead 10-19): a single T4 entry its package's `[entry] t4_hold` holds — a lot
/// with no ladder — is withdrawn as a profile's leg 1 when the hold presses (l3 stands before
/// l2n); not pressed, the lot with no ladder ends at l2n as before.
///
/// | # | lot | rung | state | event | held | row |
/// |---|---|---|---|---|---|---|
/// | 0 | no ladder | entry | Working | mark | T | l3: withdrawn |
/// | 1 | no ladder | entry | Working | mark | F | l2n |
/// Lead int78 (10-19): a print at or under the person's highest stop line in force (their
/// `stop`) folds every leg of theirs it came to — a planned one written off (l5f), a working one
/// asked to cancel (l5c), a carried-over one marked never to be laid again (l5r) — while the
/// system's leg under its stop only waits (l5).
///
/// | # | rung | state | event | the person's | rows |
/// |---|---|---|---|---|---|
/// | 0 | leg | Planned | mark | T | l5f: written off |
/// | 1 | leg | Working | mark | T | l5c: cancel |
/// | 2 | leg | Reaped | mark_rearm | T | l5r: marked |
/// | 3 | leg | Planned | mark | F | l5: waits |
#[test]
fn a_print_at_the_persons_highest_line_folds_their_legs() {
    let catalogue = catalogue();
    let ladder = Table::<Ladder>::load(LADDER, &catalogue, &Spelled).expect("ladder");
    let subjects = vec![
        rung(RungState::Planned, "mark"),
        rung(RungState::Working, "mark"),
        rung(RungState::Reaped, "mark_rearm"),
        rung(RungState::Planned, "mark"),
    ];
    let tick = input(
        4,
        vec![
            ("rung_is_leg", pattern("TTTT")),
            ("rung_is_pyramid", pattern("FFFF")),
            ("rung_is_entry", pattern("FFFF")),
            ("rung_is_main", pattern("FFFF")),
            ("rung_is_persons_leg", pattern("TTTF")),
            ("rung_is_persons_add", pattern("FFFF")),
            ("lot_terminal", pattern("FFFF")),
            ("mark_before_rebase", pattern("FFFF")),
            ("x_exit_decided", pattern("FFFF")),
            ("ca_suspect_active", pattern("FFFF")),
            ("ladder_lot", pattern("TTTT")),
            ("held_entry_withdrawal", pattern("FFFF")),
            ("contradicted", pattern("FFFF")),
            ("lot_open_or_reducing", pattern("TTTT")),
            ("lot_holds_shares", pattern("TTTT")),
            ("entry_is_live", pattern("FFFF")),
            ("mark_actionable", pattern("TTTT")),
            ("mark", whole(&[Some(97); 4])),
            ("stop", whole(&[Some(97); 4])),
            ("avg_price", whole(&[Some(100); 4])),
            ("leg_trigger", whole(&[Some(99); 4])),
        ],
    );
    let atoms = AtomMatrix::build(&catalogue, &tick, &ladder.predicates()).expect("atoms");
    let out = decide_batch(&ladder, &subjects, &atoms).expect("decided");
    let rows: Vec<String> = out.iter().map(chain_row).collect();
    assert_eq!(rows, ["l5f", "l5c", "l5r", "l5"]);
    assert_eq!(
        chain_actions(&out[0]),
        ["DiscardRung(LADDER_LEG_WITHDRAWN_BELOW_STOP)"]
    );
    assert_eq!(
        chain_actions(&out[1]),
        ["Cancel(LADDER_LEG_WITHDRAWN_BELOW_STOP)"]
    );
    assert_eq!(
        chain_actions(&out[2]),
        ["Record(LADDER_LEG_WITHDRAWN_BELOW_STOP)"]
    );
    assert!(chain_actions(&out[3]).is_empty(), "the system's leg waits");
}

#[test]
fn a_single_t4_entry_the_hold_presses_is_withdrawn() {
    let catalogue = catalogue();
    let ladder = Table::<Ladder>::load(LADDER, &catalogue, &Spelled).expect("ladder");
    let subjects = vec![
        rung(RungState::Working, "mark"),
        rung(RungState::Working, "mark"),
    ];
    let tick = input(
        2,
        vec![
            ("rung_is_entry", pattern("TT")),
            ("rung_is_leg", pattern("FF")),
            ("rung_is_pyramid", pattern("FF")),
            ("rung_is_main", pattern("FF")),
            ("lot_terminal", pattern("FF")),
            ("mark_before_rebase", pattern("FF")),
            ("x_exit_decided", pattern("FF")),
            ("ca_suspect_active", pattern("FF")),
            ("ladder_lot", pattern("FF")),
            ("held_entry_withdrawal", pattern("TF")),
            ("entry_is_live", pattern("TT")),
            ("mark_actionable", pattern("TT")),
        ],
    );
    let atoms = AtomMatrix::build(&catalogue, &tick, &ladder.predicates()).expect("atoms");
    let out = decide_batch(&ladder, &subjects, &atoms).expect("decided");
    let rows: Vec<String> = out.iter().map(chain_row).collect();
    assert_eq!(rows, ["l3", "l2n"]);
    assert_eq!(chain_actions(&out[0]), ["Cancel(ENTRY_HOLD_WITHDRAWN)"]);
    assert!(chain_actions(&out[1]).is_empty());
}

/// | # | rung | state | event | facts | row |
/// |---|---|---|---|---|---|
/// | 0 | main | Planned | main_trigger | — | l12 |
/// | 1 | leg | Working | main_sent | no X model | l13w |
/// | 2 | leg | Planned | main_sent | X model: the legs stay | — |
/// | 3 | leg | Planned | pyramid_armed | — | p1 |
/// | 4 | main | Working | pyramid_armed | — | p2 |
/// | 5 | entry | Working | pyramid_armed | entry live | p3 |
/// | 6 | leg | Planned | candidate_closed | — | l14 |
/// | 7 | pyramid | Working | drain | — | l16 |
/// | 8 | leg | Working | clock | warn freeze | w1 |
/// | 9 | entry | Working | clock | warn freeze, window open | — (the entry is not frozen) |
/// | 10 | main | Working | clock | window open, VI in force | w3b |
/// | 11 | leg | Working | clock | session unknown | w4 |
/// | 12 | pyramid | Working | clock | window open, VI resuming (not clear) | w2b |
/// | 13 | pyramid (absorption add) | Working | clock | warn freeze, window open | — (FLOW-1018 §1-5: the freeze does not withdraw it) |
#[test]
fn the_main_the_plan_withdrawals_and_the_clock_follow_the_traced_rungs() {
    let catalogue = catalogue();
    let ladder = Table::<Ladder>::load(LADDER, &catalogue, &Spelled).expect("ladder");
    let subjects = vec![
        rung(RungState::Planned, "main_trigger"),
        rung(RungState::Working, "main_sent"),
        rung(RungState::Planned, "main_sent"),
        rung(RungState::Planned, "pyramid_armed"),
        rung(RungState::Working, "pyramid_armed"),
        rung(RungState::Working, "pyramid_armed"),
        rung(RungState::Planned, "candidate_closed"),
        rung(RungState::Working, "drain"),
        rung(RungState::Working, "clock"),
        rung(RungState::Working, "clock"),
        rung(RungState::Working, "clock"),
        rung(RungState::Working, "clock"),
        rung(RungState::Working, "clock"),
        rung(RungState::Working, "clock"),
    ];
    let tick = input(
        14,
        vec![
            ("rung_is_leg", pattern("FTTTFF TF T FF T F F")),
            ("rung_is_main", pattern("TFFFTF FF F FT F F F")),
            ("rung_is_pyramid", pattern("FFFFFF FT F FF F T T")),
            ("rung_is_entry", pattern("FFFFFT FF F TF F F F")),
            ("x_model", pattern("FFTFFF FF F FF F F F")),
            ("entry_is_live", pattern("FFFFFT FF F TF F F F")),
            ("contradicted", pattern("FFFFFF FF F FF F F F")),
            ("unknown_recovery", pattern("FFFFFF FF F FF F F F")),
            ("warn_freeze", pattern("FFFFFF FF T TF F F T")),
            ("rung_is_absorb_add", pattern("FFFFFF FF F FF F F T")),
            ("add_window_open", pattern("------ -- T TT - T T")),
            (
                "vi_state",
                Column::Code(
                    [
                        "CLEAR", "CLEAR", "CLEAR", "CLEAR", "CLEAR", "CLEAR", "CLEAR", "CLEAR",
                        "CLEAR", "CLEAR", "ACTIVE", "CLEAR", "RESUMING", "CLEAR",
                    ]
                    .iter()
                    .map(|code| Some((*code).to_owned()))
                    .collect(),
                ),
            ),
            (
                "entry_unfilled_window_passed",
                pattern("FFFFFF FF F FF F F F"),
            ),
        ],
    );
    let atoms = AtomMatrix::build(&catalogue, &tick, &ladder.predicates()).expect("atoms");
    let out = decide_batch(&ladder, &subjects, &atoms).expect("decided");

    let rows: Vec<String> = out.iter().map(chain_row).collect();
    assert_eq!(
        rows,
        [
            "l12", "l13w", "default", "p1", "p2", "p3", "l14", "l16", "w1", "default", "w3b", "w4",
            "w2b", "default"
        ]
    );
    assert_eq!(chain_actions(&out[0]), ["AskAdd(MAIN)"]);
    assert_eq!(chain_actions(&out[1]), ["Cancel(MAIN_WITHDRAWS_LEGS)"]);
    assert_eq!(chain_actions(&out[4]), ["Cancel(PYRAMID_WITHDRAWS_PLAN)"]);
    assert_eq!(chain_actions(&out[11]), ["Cancel(LEG_WINDOW_CLOSED)"]);
}

/// The latch keeps the first reason: a kill on an X-model lot turns it off; a closed scenario
/// after that changes nothing; a lot without the X model keeps re-arming on (the ladder reads
/// `x_model` first anyway).
#[test]
fn the_rearm_latch_keeps_the_first_reason() {
    let catalogue = catalogue();
    let rearm = Table::<Rearm>::load(REARM, &catalogue, &Spelled).expect("ladder.rearm");
    let subject = |state: RearmState, event: &str| -> Subject<Rearm> {
        Subject {
            state,
            event: Some(event.to_owned()),
        }
    };
    let subjects = vec![
        subject(RearmState::On, "kill"),
        subject(RearmState::On, "candidate_closed"),
        subject(RearmState::OffKill, "candidate_closed"),
        subject(RearmState::On, "kill"),
    ];
    let tick = input(
        4,
        vec![
            ("x_model", pattern("TTTF")),
            ("kill_engaged", pattern("T--T")),
        ],
    );
    let atoms = AtomMatrix::build(&catalogue, &tick, &rearm.predicates()).expect("atoms");
    let out = decide_batch(&rearm, &subjects, &atoms).expect("decided");
    let next = |index: usize| match &out[index].chain {
        Outcome::Decided(decision) => decision.next,
        Outcome::Unjudged { .. } => panic!("unjudged"),
    };
    assert_eq!(next(0), RearmState::OffKill);
    assert_eq!(next(1), RearmState::OffScenarioClosed);
    assert_eq!(next(2), RearmState::OffKill);
    assert_eq!(next(3), RearmState::On);
}

/// Design §14-2 G13 (lead 6e 10-15): what a rung's rows wait for, mechanically from the table and
/// the matrix. Three working pyramid adds on a print: at or under the average the system's add is
/// withdrawn (l2) and waits for nothing on l2; a person's add (`rung_is_persons_add`) is not, and l2
/// waits on that atom; over the average l2 waits on `mark_le_avg`. For every row that applies to a
/// subject, the default row aside, it waits exactly when its lane is not true.
#[test]
fn what_a_rungs_rows_wait_for_is_the_matrix_read_by_branch() {
    let catalogue = catalogue();
    let ladder = Table::<Ladder>::load(LADDER, &catalogue, &Spelled).expect("ladder");
    let subjects = vec![rung(RungState::Working, "mark"); 3];
    let falses = || pattern("FFF");
    let tick = input(
        3,
        vec![
            ("rung_is_leg", falses()),
            ("rung_is_pyramid", pattern("TTT")),
            ("rung_is_persons_add", pattern("FTF")),
            ("rung_is_entry", falses()),
            ("rung_is_main", falses()),
            ("lot_terminal", falses()),
            ("mark_before_rebase", falses()),
            ("x_exit_decided", falses()),
            ("ca_suspect_active", falses()),
            // a ladder lot's rungs: l2n (NOT ladder_lot) would end the other two chains
            ("ladder_lot", pattern("TTT")),
            ("held_entry_withdrawal", falses()),
            ("contradicted", falses()),
            ("lot_open_or_reducing", pattern("TTT")),
            ("lot_holds_shares", pattern("TTT")),
            ("entry_is_live", falses()),
            ("mark_actionable", pattern("TTT")),
            ("x_model", falses()),
            ("profile_lot", falses()),
            ("leg_partially_filled", falses()),
            ("leg_partial_noted", falses()),
            ("rearm_allowed", falses()),
            ("rung_rearmable", falses()),
            ("first_planned_leg", falses()),
            ("mark", whole(&[Some(95), Some(95), Some(105)])),
            ("stop", whole(&[Some(90); 3])),
            ("avg_price", whole(&[Some(100); 3])),
            ("leg_trigger", whole(&[None; 3])),
            ("ladder_floor", whole(&[Some(105); 3])),
            ("leg_arming_ceiling", whole(&[None; 3])),
        ],
    );
    let atoms = AtomMatrix::build(&catalogue, &tick, &ladder.predicates()).expect("atoms");
    let out = decide_batch(&ladder, &subjects, &atoms).expect("decided");
    let rows: Vec<String> = out.iter().map(chain_row).collect();
    assert_eq!(rows, ["l2", "default", "default"]);

    let on_l2 = |index: usize| -> Vec<Vec<(String, Option<bool>)>> {
        waiting(&ladder, &subjects[index], index, &atoms)
            .into_iter()
            .filter(|waits| waits.row == "l2")
            .map(|waits| {
                assert_eq!(waits.code.as_deref(), Some("ADD_OUT_OF_PROFIT"));
                waits
                    .blocking
                    .into_iter()
                    .map(|atom| (atom.atom, atom.truth))
                    .collect()
            })
            .collect()
    };
    assert!(on_l2(0).is_empty(), "the system's losing add: l2 is true");
    assert_eq!(
        on_l2(1),
        [vec![("rung_is_persons_add".to_owned(), Some(true))]],
        "a person's add: the negated atom holds l2"
    );
    assert_eq!(
        on_l2(2),
        [vec![("mark_le_avg".to_owned(), Some(false))]],
        "over the average"
    );

    for (index, subject) in subjects.iter().enumerate() {
        let waits = waiting(&ladder, subject, index, &atoms);
        for row in ladder.rows() {
            if row.is_default() || !row.applies(subject.state, subject.event.as_deref()) {
                continue;
            }
            let lane = row.condition.evaluate_columns(atoms.atoms()).expect("lane");
            let true_now = Kleene::lane(&lane, index) == Some(true);
            let waits_on = waits.iter().any(|waits| waits.row == row.id);
            assert_eq!(
                waits_on, !true_now,
                "subject {index} row {}: waiting exactly when not true",
                row.id
            );
        }
    }
}
