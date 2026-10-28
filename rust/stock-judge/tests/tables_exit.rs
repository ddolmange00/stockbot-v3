//! The exit and extended tables (`strategies/judge/exit.toml`, `extended.toml`; design appendix
//! C) loaded against the catalogue (`strategies/judge/catalogue.toml`) and ranked by the compose
//! order (`compose.toml`), then read on hand-traced subjects. The reason registry is not wired
//! here; a code is accepted when it is spelled as one (`common::Spelled`).

mod common;

use std::collections::BTreeMap;

use common::{
    COMPOSE, EXIT, EXTENDED, Spelled, catalogue, chain_row, independent_rows, num, pattern,
};
use stock_domain::numeric::Price;
use stock_judge::machines::{Exit, ExitState, Extended, ExtendedState};
use stock_judge::{
    AtomMatrix, ComposeOrder, Machine, MachineDecisions, MatrixInput, Outcome, RaiseContext,
    Subject, Table, decide_batch, settle,
};
use stock_strategy::eval::{Column, ColumnInput};

#[test]
fn the_tables_load_and_every_sell_is_ranked_by_the_compose_order() {
    let catalogue = catalogue();
    let exit = Table::<Exit>::load(EXIT, &catalogue, &Spelled).expect("exit");
    let extended = Table::<Extended>::load(EXTENDED, &catalogue, &Spelled).expect("extended");
    let order = ComposeOrder::load(COMPOSE).expect("compose");
    order
        .check_rows(
            Exit::ID,
            exit.rows()
                .iter()
                .map(|row| (row.id.as_str(), row.actions.as_slice())),
        )
        .expect("exit ranked");
    order
        .check_rows(
            Extended::ID,
            extended
                .rows()
                .iter()
                .map(|row| (row.id.as_str(), row.actions.as_slice())),
        )
        .expect("extended ranked");
    assert!(stock_judge::property::findings(&exit, &catalogue).is_empty());
    assert!(stock_judge::property::findings(&extended, &catalogue).is_empty());
}

/// | # | state | event | mark_raw | stop | holds | suspected | deadline passed | close print | X confirmed | once a day | rows |
/// |---|---|---|---|---|---|---|---|---|---|---|---|
/// | 0 | Holding | mark | 95 | 100 | T | F | F | — | — | — | x3 |
/// | 1 | Holding | mark | 95 (not actionable) | 100 | T | F | F | — | — | — | x3 (the gate holds the print: g6p) |
/// | 2 | Holding | close_window | 110 | 100 | T | F | F | 90 | T | F | x7l |
/// | 3 | Holding | close_window | 110 | 100 | T | F | F | — | — | T | x7u |
/// | 4 | XBrokenProfit | mark | 110 | 100 | T | F | F | — | — | — | x8t |
/// | 5 | Holding | disclosure | 110 | 100 | T | F | F | — | — | — | — (noted) |
/// | 6 | Holding | mark | 95 | 100 | F | F | F | — | — | — | — (nothing held) |
/// | 7 | Holding | mark | 95 | 100 | T | T | T | — | — | — | — (a suspected print) |
#[test]
fn the_exit_table_follows_the_traced_subjects() {
    let catalogue = catalogue();
    let exit = Table::<Exit>::load(EXIT, &catalogue, &Spelled).expect("exit");
    let subject = |state: ExitState, event: &str| -> Subject<Exit> {
        Subject {
            state,
            event: Some(event.to_owned()),
        }
    };
    let subjects = vec![
        subject(ExitState::Holding, "mark"),
        subject(ExitState::Holding, "mark"),
        subject(ExitState::Holding, "close_window"),
        subject(ExitState::Holding, "close_window"),
        subject(ExitState::XBrokenProfit, "mark"),
        subject(ExitState::Holding, "disclosure"),
        subject(ExitState::Holding, "mark"),
        subject(ExitState::Holding, "mark"),
    ];
    let columns = ColumnInput::new(
        8,
        [
            (
                "mark_raw",
                Column::Number(vec![
                    num(95),
                    num(95),
                    num(110),
                    num(110),
                    num(110),
                    num(110),
                    num(95),
                    num(95),
                ]),
            ),
            ("stop", Column::Number(vec![num(100); 8])),
            ("avg_price", Column::Number(vec![num(100); 8])),
            (
                "close_window_print",
                Column::Number(vec![None, None, num(90), None, None, None, None, None]),
            ),
            ("lot_holds_shares", pattern("TTTTTTFT")),
            ("lot_exiting_or_terminal", pattern("FFFFFFFF")),
            ("accumulate_lot", pattern("FFFFFFFF")),
            ("price_suspected", pattern("FFFFFFFT")),
            ("deadline_passed", pattern("FFFFFFFT")),
            ("in_close_judgement_span", pattern("FFTTFFFF")),
            ("close_window_print_actionable", pattern("FFTFFFFF")),
            ("x_confirmed", pattern("FFTFFFFF")),
            ("x_judged_once_a_day", pattern("FFFTFFFF")),
            ("x_judged_today", pattern("FFFFFFFF")),
        ],
    )
    .expect("columns");
    let input = MatrixInput {
        columns,
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &exit.predicates()).expect("atoms");
    let out = decide_batch(&exit, &subjects, &atoms).expect("decided");

    // 0: 95 <= 100 on a lot that holds shares → the protective stop.
    assert_eq!(independent_rows(&out[0]), ["x3"]);
    // 1: the print cannot be acted on, the breach is seen on it: the request goes to the gate,
    //    which holds it after the session (g6p) and the reducer arms the deadline.
    assert_eq!(independent_rows(&out[1]), ["x3"]);
    // 2: the X close confirmed at 90 < 100 → the stop-loss exit by the average.
    let two = chain_row(&out[2]);
    assert_eq!(two, "x7l");
    if let Outcome::Decided(decision) = &out[2].chain {
        assert_eq!(decision.next, ExitState::XBrokenLoss);
        assert_eq!(decision.code.as_deref(), Some("EXIT_BY_AVG_STOP_LOSS"));
    }
    // 3: the US print not actionable, not judged today → NOT_READY.
    assert_eq!(chain_row(&out[3]), "x7u");
    // 4: the decision kept → tried again on the print.
    assert_eq!(chain_row(&out[4]), "x8t");
    // 5: no disclosure input → skip+note: no exit, the cause noted.
    assert!(out[5].independent.is_empty());
    assert!(
        atoms
            .noted()
            .any(|(name, subject)| name == "adverse_disclosure" && *subject == 5)
    );
    // 6: a lot holding no share has no breach (mark_step returns; the reducer arms nothing).
    assert!(out[6].independent.is_empty());
    // 7: a print the basis cannot explain decides nothing - not the breach, not the fallback.
    assert!(out[7].independent.is_empty());
}

/// FLOW-1018 §1-5 on the disclosure event: a reduce filing the lot has not trimmed on sells a
/// third (x1r, `sell.part(THIRD, ADVERSE)`); an exit filing on the same tick is x1's, and
/// compose ranks it first; a lot leaving, or no reduce filing, trims nothing.
///
/// | # | adverse | reduce filing | holds | exiting | rows | compose sell |
/// |---|---|---|---|---|---|---|
/// | 0 | T | T | T | F | x1 + x1r | x1 |
/// | 1 | F | T | T | F | x1r | x1r |
/// | 2 | F | T | T | T | — | — |
/// | 3 | F | F | T | F | — | — |
#[test]
fn a_reduce_filing_sells_a_third_and_an_exit_filing_wins_the_tick() {
    let catalogue = catalogue();
    let exit = Table::<Exit>::load(EXIT, &catalogue, &Spelled).expect("exit");
    let order = ComposeOrder::load(COMPOSE).expect("compose");
    let subjects: Vec<Subject<Exit>> = (0..4)
        .map(|_| Subject {
            state: ExitState::Holding,
            event: Some("disclosure".to_owned()),
        })
        .collect();
    let columns = ColumnInput::new(
        4,
        [
            ("adverse_disclosure", pattern("TFFF")),
            ("adverse_reduce_filing", pattern("TTTF")),
            ("lot_holds_shares", pattern("TTTT")),
            ("lot_exiting_or_terminal", pattern("FFTF")),
        ],
    )
    .expect("columns");
    let input = MatrixInput {
        columns,
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &exit.predicates()).expect("atoms");
    let out = decide_batch(&exit, &subjects, &atoms).expect("decided");
    assert_eq!(independent_rows(&out[0]), ["x1"]);
    assert_eq!(chain_row(&out[0]), "x1r");
    assert!(independent_rows(&out[1]).is_empty());
    assert_eq!(chain_row(&out[1]), "x1r");
    if let Outcome::Decided(decision) = &out[1].chain {
        assert_eq!(decision.code.as_deref(), Some("ADVERSE_REDUCE"));
        assert_eq!(decision.next, ExitState::Holding, "a trim moves no state");
    }
    assert_eq!(chain_row(&out[2]), "default");
    assert_eq!(chain_row(&out[3]), "default");

    let no_level = |_: &str| -> Option<Price> { None };
    let as_is = |level: Price| Some(level);
    let context = RaiseContext {
        mark: None,
        stop: None,
        level: &no_level,
        align: &as_is,
    };
    let sell = |i: usize| {
        let machines = [MachineDecisions::of(&out[i], ExitState::Holding)];
        settle(&order, &machines, &context)
            .expect("settled")
            .sell
            .map(|sell| (sell.row.row, sell.action.verb.spelling()))
    };
    assert_eq!(sell(0), Some(("x1".to_owned(), "sell.protective")));
    assert_eq!(sell(1), Some(("x1r".to_owned(), "sell.part")));
    assert_eq!(sell(2), None);
}

/// | # | state | event | ext low | breach line | orders here | session known | ATR known | old basis | mark | stop | row |
/// |---|---|---|---|---|---|---|---|---|---|---|---|
/// | 0 | Quiet | ext | 90 | 95 | T | T | T | F | — | 100 | e3 (stays Quiet: asked again until a sell goes) |
/// | 1 | Quiet | ext | 90 | 95 | F | T | T | F | — | 100 | e4 → BreachedUnorderable |
/// | 2 | BreachedUnorderable | first_regular_mark | — | — | — | — | — | — | 101 | 100 | e6 |
/// | 3 | Quiet | ext | — | 95 | T | T | T | — | — | 100 | — (no print) |
/// | 4 | Quiet | ext | 90 | 95 | T | T | T | T | — | 100 | — (a low of the old basis) |
/// | 5 | Quiet | ext | 90 | — | T | T | F | T | — | 100 | e1 (the ATR row holds on any low) |
///
/// And the exit machine's deadline sell on an observation (x2e, `ext_step`'s `fallback_in`): only
/// on a breach of a known session's low of the lot's basis.
///
/// | # | deadline passed | ext low | old basis | session known | x2e |
/// |---|---|---|---|---|---|
/// | 0 | T | 90 | F | T | sells |
/// | 1 | T | 96 | F | T | — |
/// | 2 | T | 90 | T | T | — |
/// | 3 | T | 90 | F | F | — |
/// | 4 | F | 90 | F | T | — |
#[test]
fn the_extended_table_sells_where_it_orders_and_judges_again_at_the_open_where_it_does_not() {
    let catalogue = catalogue();
    let extended = Table::<Extended>::load(EXTENDED, &catalogue, &Spelled).expect("extended");
    let event = |name: &str| Some(name.to_owned());
    let subjects = vec![
        Subject {
            state: ExtendedState::Quiet,
            event: event("ext"),
        },
        Subject {
            state: ExtendedState::Quiet,
            event: event("ext"),
        },
        Subject {
            state: ExtendedState::BreachedUnorderable,
            event: event("first_regular_mark"),
        },
        Subject {
            state: ExtendedState::Quiet,
            event: event("ext"),
        },
        Subject {
            state: ExtendedState::Quiet,
            event: event("ext"),
        },
        Subject {
            state: ExtendedState::Quiet,
            event: event("ext"),
        },
    ];
    let columns = ColumnInput::new(
        6,
        [
            (
                "ext_low_session",
                Column::Number(vec![num(90), num(90), None, None, num(90), num(90)]),
            ),
            (
                "ext_breach_line",
                Column::Number(vec![num(95), num(95), None, num(95), num(95), None]),
            ),
            (
                "mark",
                Column::Number(vec![None, None, num(101), None, None, None]),
            ),
            ("stop", Column::Number(vec![num(100); 6])),
            ("account_orders_session", pattern("TF-TTT")),
            ("ext_session_known", pattern("TT-TTT")),
            ("atr_at_entry_known", pattern("TT-TTF")),
            ("ext_low_present", pattern("TT-FTT")),
            ("ext_low_before_rebase", pattern("FF--TT")),
        ],
    )
    .expect("columns");
    let input = MatrixInput {
        columns,
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &extended.predicates()).expect("atoms");
    let out = decide_batch(&extended, &subjects, &atoms).expect("decided");

    assert_eq!(chain_row(&out[0]), "e3");
    assert_eq!(chain_row(&out[1]), "e4");
    if let Outcome::Decided(decision) = &out[1].chain {
        assert_eq!(decision.next, ExtendedState::BreachedUnorderable);
    }
    assert_eq!(chain_row(&out[2]), "e6");
    assert_eq!(chain_row(&out[3]), "default");
    assert_eq!(chain_row(&out[4]), "default");
    assert_eq!(chain_row(&out[5]), "e1");
    if let Outcome::Decided(decision) = &out[0].chain {
        assert_eq!(decision.next, ExtendedState::Quiet);
    }

    let exit = Table::<Exit>::load(EXIT, &catalogue, &Spelled).expect("exit");
    let subjects = vec![
        Subject {
            state: ExitState::Holding,
            event: event("ext"),
        };
        5
    ];
    let columns = ColumnInput::new(
        5,
        [
            ("deadline_passed", pattern("TTTTF")),
            (
                "ext_low_session",
                Column::Number(vec![num(90), num(96), num(90), num(90), num(90)]),
            ),
            ("ext_breach_line", Column::Number(vec![num(95); 5])),
            ("ext_low_before_rebase", pattern("FFTFF")),
            ("ext_session_known", pattern("TTTFT")),
        ],
    )
    .expect("columns");
    let input = MatrixInput {
        columns,
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &exit.predicates()).expect("atoms");
    let out = decide_batch(&exit, &subjects, &atoms).expect("decided");
    assert_eq!(independent_rows(&out[0]), ["x2e"]);
    for decided in &out[1..] {
        assert!(independent_rows(decided).is_empty());
    }
}

/// The starter's invalidation exit (map C7.3) and a kept EXIT_BY_AVG while a sell owns the way
/// out (`retry_invalidation_exit`, `retry_x_exit`: Exiting → nothing, the decision kept — FIX-1025
/// D1: the starter's want is no longer dropped while its sell works, so a refused sell is tried
/// again):
///
/// | # | state | event | invalidated | exiting | CA suspect | rows |
/// |---|---|---|---|---|---|---|
/// | 0 | Holding | candidate_closed | T | F | F | x6c → StarterExitWanted |
/// | 1 | Holding | candidate_closed | F | F | F | — |
/// | 2 | StarterExitWanted | mark | — | F | F | x6 |
/// | 3 | StarterExitWanted | mark | — | F | T | — (the ladder reads nothing on the print) |
/// | 4 | StarterExitWanted | mark | — | T | F | — (kept StarterExitWanted) |
/// | 5 | XBrokenLoss | mark | — | T | F | — |
/// | 6 | Holding | candidate_closed | T | F | F | — (2026-10-28, coordinator E: its stop at or over the average) |
#[test]
fn the_starter_exit_is_wanted_until_the_lot_is_closed() {
    let catalogue = catalogue();
    let exit = Table::<Exit>::load(EXIT, &catalogue, &Spelled).expect("exit");
    let subject = |state: ExitState, event: &str| -> Subject<Exit> {
        Subject {
            state,
            event: Some(event.to_owned()),
        }
    };
    let subjects = vec![
        subject(ExitState::Holding, "candidate_closed"),
        subject(ExitState::Holding, "candidate_closed"),
        subject(ExitState::StarterExitWanted, "mark"),
        subject(ExitState::StarterExitWanted, "mark"),
        subject(ExitState::StarterExitWanted, "mark"),
        subject(ExitState::XBrokenLoss, "mark"),
        subject(ExitState::Holding, "candidate_closed"),
    ];
    let columns = ColumnInput::new(
        7,
        [
            ("scenario_invalidated", pattern("TF----T")),
            ("ladder_lot", pattern("TTTTTTT")),
            ("lot_exiting_or_terminal", pattern("FFFFTTF")),
            ("ca_suspect_active", pattern("FFFTFFF")),
            ("stop_ge_avg", pattern("FF----T")),
        ],
    )
    .expect("columns");
    let input = MatrixInput {
        columns,
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &exit.predicates()).expect("atoms");
    let out = decide_batch(&exit, &subjects, &atoms).expect("decided");

    assert_eq!(chain_row(&out[0]), "x6c");
    if let Outcome::Decided(decision) = &out[0].chain {
        assert_eq!(decision.next, ExitState::StarterExitWanted);
        assert_eq!(decision.code.as_deref(), Some("THESIS_INVALIDATED"));
    }
    assert_eq!(chain_row(&out[1]), "default");
    assert_eq!(chain_row(&out[6]), "default", "a protected starter is kept");
    assert_eq!(independent_rows(&out[2]), ["x6"]);
    assert!(independent_rows(&out[3]).is_empty());
    assert_eq!(chain_row(&out[4]), "default");
    assert!(independent_rows(&out[4]).is_empty());
    if let Outcome::Decided(decision) = &out[4].chain {
        assert_eq!(decision.next, ExitState::StarterExitWanted);
    }
    assert_eq!(chain_row(&out[5]), "default");
}

/// The EXIT_BY_AVG branch at its boundary (`exit_by_avg`, now `close_window_print_lt_avg`):
/// the confirmed break's print under the lot's average is the stop-loss exit, at the average the
/// take-profit / break-even exit.
///
/// | # | close print | avg | row |
/// |---|---|---|---|
/// | 0 | 9,699 | 9,700 | x7l → XBrokenLoss |
/// | 1 | 9,700 | 9,700 | x7t → XBrokenProfit |
#[test]
fn the_exit_by_avg_branch_splits_at_the_average() {
    let catalogue = catalogue();
    let exit = Table::<Exit>::load(EXIT, &catalogue, &Spelled).expect("exit");
    let subjects = vec![
        Subject {
            state: ExitState::Holding,
            event: Some("close_window".to_owned()),
        };
        2
    ];
    let columns = ColumnInput::new(
        2,
        [
            (
                "close_window_print",
                Column::Number(vec![num(9_699), num(9_700)]),
            ),
            ("avg_price", Column::Number(vec![num(9_700); 2])),
            ("in_close_judgement_span", pattern("TT")),
            ("close_window_print_actionable", pattern("TT")),
            ("x_confirmed", pattern("TT")),
        ],
    )
    .expect("columns");
    let input = MatrixInput {
        columns,
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &exit.predicates()).expect("atoms");
    let out = decide_batch(&exit, &subjects, &atoms).expect("decided");
    assert_eq!(chain_row(&out[0]), "x7l");
    assert_eq!(chain_row(&out[1]), "x7t");
    if let Outcome::Decided(decision) = &out[1].chain {
        assert_eq!(decision.next, ExitState::XBrokenProfit);
    }
}

/// FLOW-1018 §1-7 '구현 10-18 — 프로필': a strong band's rejection at a profit takes the whole lot
/// (x11, kept decided: x11r on the next print), a swing lot's unclear verdict its half (x12), a day
/// lot's surge its third once its break-even stands (x13); a person's lot none of them; and every
/// one ranks after the protective rows and EXIT_BY_AVG, the whole take-profit before the parts; a
/// starter whose exit is wanted keeps that way out (x6) — no band take-profit over it.
///
/// | # | state | event | reject due | half due | surge part due | person | rows |
/// |---|---|---|---|---|---|---|---|
/// | 0 | Holding | bar | T | F | F | F | x11 → BandRejected |
/// | 1 | BandRejected | mark | — | — | — | — | x11r |
/// | 2 | Holding | bar | F | T | F | F | x12 |
/// | 3 | Holding | bar | F | F | T | F | x13 |
/// | 4 | Holding | bar | T | T | T | T | — (a person's lot) |
/// | 5 | StarterExitWanted | bar | T | F | F | F | — (x6's, on a print) |
#[test]
fn the_profile_sells_follow_the_traced_subjects() {
    let catalogue = catalogue();
    let exit = Table::<Exit>::load(EXIT, &catalogue, &Spelled).expect("exit");
    let subject = |state: ExitState, event: &str| -> Subject<Exit> {
        Subject {
            state,
            event: Some(event.to_owned()),
        }
    };
    let subjects = vec![
        subject(ExitState::Holding, "bar"),
        subject(ExitState::BandRejected, "mark"),
        subject(ExitState::Holding, "bar"),
        subject(ExitState::Holding, "bar"),
        subject(ExitState::Holding, "bar"),
        subject(ExitState::StarterExitWanted, "bar"),
    ];
    let columns = ColumnInput::new(
        6,
        [
            ("band_reject_due", pattern("T-FFTT")),
            ("band_half_due", pattern("F-TFTF")),
            ("day_surge_part_due", pattern("F-FTTF")),
            ("human_manual_lot", pattern("F-FFTF")),
            ("lot_qty_ge_2", pattern("T-TTTT")),
            ("lot_holds_shares", pattern("TTTTTT")),
            ("lot_exiting_or_terminal", pattern("FFFFFF")),
            ("accumulate_lot", pattern("FFFFFF")),
            ("price_suspected", pattern("FFFFFF")),
            ("deadline_passed", pattern("FFFFFF")),
            ("bar_judgeable", pattern("TTTTTT")),
            ("playbook_lot", pattern("TTTTTT")),
            ("stop", Column::Number(vec![num(90); 6])),
            ("mark_raw", Column::Number(vec![num(120); 6])),
        ],
    )
    .expect("columns");
    let input = MatrixInput {
        columns,
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &exit.predicates()).expect("atoms");
    let out = decide_batch(&exit, &subjects, &atoms).expect("decided");
    assert_eq!(chain_row(&out[0]), "x11");
    if let Outcome::Decided(decision) = &out[0].chain {
        assert_eq!(decision.next, ExitState::BandRejected);
    }
    assert_eq!(chain_row(&out[1]), "x11r");
    let parts = |i: usize| -> Vec<String> {
        independent_rows(&out[i])
            .into_iter()
            .filter(|row| matches!(row.as_str(), "x12" | "x13"))
            .collect()
    };
    assert_eq!(parts(2), ["x12"]);
    assert_eq!(parts(3), ["x13"]);
    assert_eq!(chain_row(&out[4]), "default");
    assert!(parts(4).is_empty(), "a person's lot sells none of them");
    assert_eq!(
        chain_row(&out[5]),
        "default",
        "a wanted starter exit is x6's"
    );
    let order = ComposeOrder::load(COMPOSE).expect("compose");
    let sells: Vec<String> = order.sells().iter().map(ToString::to_string).collect();
    let at = |row: &str| sells.iter().position(|sell| sell == row).expect(row);
    assert!(at("exit.x3") < at("exit.x11") && at("exit.x8t") < at("exit.x11"));
    assert!(at("exit.x11") < at("exit.x12") && at("exit.x12") < at("exit.x13"));
    assert!(at("exit.x13") < at("exit.x1r"), "{sells:?}");
}

/// G2 safety recheck (lead 10-18): the profile's take-profit sales wait while this session's prices
/// are suspected of a capital action the lot has not taken (`ca_suspect_active`, as x6), and in the
/// session a person cancelled one of them (`person_take_profit_held`) — x11, x11r, x12, x13 none;
/// the protective stop (x3) goes all the same.
#[test]
fn the_profile_sells_wait_for_a_suspected_action_and_a_persons_cancel() {
    let catalogue = catalogue();
    let exit = Table::<Exit>::load(EXIT, &catalogue, &Spelled).expect("exit");
    let subject = |state: ExitState, event: &str| -> Subject<Exit> {
        Subject {
            state,
            event: Some(event.to_owned()),
        }
    };
    let subjects = vec![
        subject(ExitState::Holding, "bar"),
        subject(ExitState::BandRejected, "mark"),
        subject(ExitState::Holding, "bar"),
        subject(ExitState::Holding, "bar"),
        subject(ExitState::Holding, "mark"),
    ];
    let columns = ColumnInput::new(
        5,
        [
            ("band_reject_due", pattern("T-FF-")),
            ("band_half_due", pattern("F-TF-")),
            ("day_surge_part_due", pattern("F-FT-")),
            ("ca_suspect_active", pattern("TFTFT")),
            ("person_take_profit_held", pattern("FTFTT")),
            ("human_manual_lot", pattern("FFFFF")),
            ("lot_qty_ge_2", pattern("TTTTT")),
            ("lot_holds_shares", pattern("TTTTT")),
            ("lot_exiting_or_terminal", pattern("FFFFF")),
            ("accumulate_lot", pattern("FFFFF")),
            ("price_suspected", pattern("FFFFF")),
            ("deadline_passed", pattern("FFFFF")),
            ("bar_judgeable", pattern("TTTTT")),
            ("playbook_lot", pattern("TTTTT")),
            ("stop", Column::Number(vec![num(90); 5])),
            // The last subject's print at 80, under its stop 90.
            (
                "mark_raw",
                Column::Number(vec![num(120), num(120), num(120), num(120), num(80)]),
            ),
        ],
    )
    .expect("columns");
    let input = MatrixInput {
        columns,
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &exit.predicates()).expect("atoms");
    let out = decide_batch(&exit, &subjects, &atoms).expect("decided");
    let sells = |i: usize| -> Vec<String> {
        let mut rows = independent_rows(&out[i]);
        rows.push(chain_row(&out[i]));
        rows.into_iter()
            .filter(|row| matches!(row.as_str(), "x11" | "x11r" | "x12" | "x13"))
            .collect()
    };
    for i in 0..4 {
        assert!(sells(i).is_empty(), "subject {i}: {:?}", sells(i));
    }
    assert_eq!(
        independent_rows(&out[4]),
        ["x3"],
        "the stop goes all the same"
    );
}
