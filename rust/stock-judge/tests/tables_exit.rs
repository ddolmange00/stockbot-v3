//! The exit and extended tables (`strategies/judge/exit.toml`, `extended.toml`; design appendix
//! C) loaded against the catalogue (`strategies/judge/catalogue.toml`) and ranked by the compose
//! order (`compose.toml`), then read on hand-traced subjects. The reason registry is not wired
//! here (84's `stock-reasons`); a code is accepted when it is spelled as one.

use std::collections::BTreeMap;

use stock_domain::numeric::Fixed;
use stock_judge::{
    AtomMatrix, Catalogue, CodeCatalogue, ComposeOrder, Decisions, Machine, MatrixInput, Outcome,
    Subject, Table, decide_batch,
};
use stock_strategy::eval::{Column, ColumnInput, Kleene};

const CATALOGUE: &str = include_str!("../../../strategies/judge/catalogue.toml");
const EXIT: &str = include_str!("../../../strategies/judge/exit.toml");
const EXTENDED: &str = include_str!("../../../strategies/judge/extended.toml");
const COMPOSE: &str = include_str!("../../../strategies/judge/compose.toml");

/// Until 84's registry is wired: a code spelled as one (upper-case words, `_`).
struct Spelled;

impl CodeCatalogue for Spelled {
    fn knows(&self, _owner: &str, code: &str) -> bool {
        !code.is_empty()
            && code
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ExitState {
    Holding,
    XBrokenLoss,
    XBrokenProfit,
    StarterExitWanted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Exit;

impl Machine for Exit {
    const ID: &'static str = "exit";
    type State = ExitState;

    fn states() -> &'static [(&'static str, ExitState)] {
        &[
            ("Holding", ExitState::Holding),
            ("XBrokenLoss", ExitState::XBrokenLoss),
            ("XBrokenProfit", ExitState::XBrokenProfit),
            ("StarterExitWanted", ExitState::StarterExitWanted),
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ExtendedState {
    Quiet,
    Breached,
    BreachedUnorderable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Extended;

impl Machine for Extended {
    const ID: &'static str = "extended";
    type State = ExtendedState;

    fn states() -> &'static [(&'static str, ExtendedState)] {
        &[
            ("Quiet", ExtendedState::Quiet),
            ("Breached", ExtendedState::Breached),
            ("BreachedUnorderable", ExtendedState::BreachedUnorderable),
        ]
    }
}

fn catalogue() -> Catalogue {
    Catalogue::load(CATALOGUE).expect("catalogue")
}

fn num(raw: i64) -> Option<Fixed> {
    Some(Fixed::new(raw, 0).expect("fixed"))
}

fn truths(values: &[Option<bool>]) -> Column {
    let mut words = vec![Kleene::<u64>::all_unknown(); values.len().div_ceil(64)];
    for (subject, value) in values.iter().enumerate() {
        let bit = 1u64 << (subject % 64);
        match value {
            Some(true) => words[subject / 64].t |= bit,
            Some(false) => words[subject / 64].f |= bit,
            None => {}
        }
    }
    Column::Bool(words)
}

fn chain_row<M: Machine>(decisions: &Decisions<M>) -> String {
    match &decisions.chain {
        Outcome::Decided(decision) => decision.row.clone(),
        Outcome::Unjudged { row, .. } => format!("UNJUDGED:{row}"),
    }
}

fn independent_rows<M: Machine>(decisions: &Decisions<M>) -> Vec<String> {
    decisions
        .independent
        .iter()
        .map(|decision| decision.row.clone())
        .collect()
}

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

/// | # | state | event | mark | mark_raw | stop | actionable | inputs ready | close print | avg | X confirmed | once a day | judged today | disclosure |
/// |---|---|---|---|---|---|---|---|---|---|---|---|---|---|
/// | 0 | Holding | mark | 95 | 95 | 100 | T | T | — | 100 | — | — | — | — |
/// | 1 | Holding | mark | — | 95 | 100 | F | T | — | 100 | — | — | — | — |
/// | 2 | Holding | close_window | 110 | 110 | 100 | T | T | 90 | 100 | T | F | F | — |
/// | 3 | Holding | close_window | 110 | 110 | 100 | T | T | — | 100 | — | T | F | — |
/// | 4 | XBrokenProfit | mark | 110 | 110 | 100 | T | T | — | 100 | — | — | — | — |
/// | 5 | Holding | disclosure | 110 | 110 | 100 | T | T | — | 100 | — | — | — | (none) |
#[test]
fn the_exit_table_follows_the_traced_subjects() {
    let catalogue = catalogue();
    let exit = Table::<Exit>::load(EXIT, &catalogue, &Spelled).expect("exit");
    let event = |name: &str| Some(name.to_owned());
    let subjects = vec![
        Subject {
            state: ExitState::Holding,
            event: event("mark"),
        },
        Subject {
            state: ExitState::Holding,
            event: event("mark"),
        },
        Subject {
            state: ExitState::Holding,
            event: event("close_window"),
        },
        Subject {
            state: ExitState::Holding,
            event: event("close_window"),
        },
        Subject {
            state: ExitState::XBrokenProfit,
            event: event("mark"),
        },
        Subject {
            state: ExitState::Holding,
            event: event("disclosure"),
        },
    ];
    let columns = ColumnInput::new(
        6,
        [
            (
                "mark",
                Column::Number(vec![num(95), None, num(110), num(110), num(110), num(110)]),
            ),
            (
                "mark_raw",
                Column::Number(vec![
                    num(95),
                    num(95),
                    num(110),
                    num(110),
                    num(110),
                    num(110),
                ]),
            ),
            ("stop", Column::Number(vec![num(100); 6])),
            ("avg_price", Column::Number(vec![num(100); 6])),
            (
                "close_window_print",
                Column::Number(vec![None, None, num(90), None, None, None]),
            ),
            (
                "mark_actionable",
                truths(&[
                    Some(true),
                    Some(false),
                    Some(true),
                    Some(true),
                    Some(true),
                    Some(true),
                ]),
            ),
            ("pm_inputs_ready", truths(&[Some(true); 6])),
            ("deadline_passed", truths(&[Some(false); 6])),
            (
                "in_close_judgement_span",
                truths(&[
                    Some(false),
                    Some(false),
                    Some(true),
                    Some(true),
                    Some(false),
                    Some(false),
                ]),
            ),
            (
                "close_window_print_actionable",
                truths(&[
                    Some(false),
                    Some(false),
                    Some(true),
                    Some(false),
                    Some(false),
                    Some(false),
                ]),
            ),
            (
                "x_confirmed",
                truths(&[
                    Some(false),
                    Some(false),
                    Some(true),
                    Some(false),
                    Some(false),
                    Some(false),
                ]),
            ),
            (
                "x_judged_once_a_day",
                truths(&[
                    Some(false),
                    Some(false),
                    Some(false),
                    Some(true),
                    Some(false),
                    Some(false),
                ]),
            ),
            ("x_judged_today", truths(&[Some(false); 6])),
        ],
    )
    .expect("columns");
    let input = MatrixInput {
        columns,
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &exit.predicates()).expect("atoms");
    let out = decide_batch(&exit, &subjects, &atoms).expect("decided");

    // 0: 95 <= 100, actionable, ready → the protective stop.
    assert_eq!(independent_rows(&out[0]), ["x3"]);
    // 1: the mark cannot be acted on, the raw print breaches → the deadline and the hold.
    assert_eq!(independent_rows(&out[1]), ["x3u"]);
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
}

/// | # | state | event | ext low | breach line | orders here | session known | ATR known | mark | stop |
/// |---|---|---|---|---|---|---|---|---|---|
/// | 0 | Quiet | ext | 90 | 95 | T | T | T | — | 100 |
/// | 1 | Quiet | ext | 90 | 95 | F | T | T | — | 100 |
/// | 2 | BreachedUnorderable | first_regular_mark | — | — | — | — | — | 101 | 100 |
/// | 3 | Quiet | ext | — | 95 | T | T | T | — | 100 |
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
    ];
    let columns = ColumnInput::new(
        4,
        [
            (
                "ext_low_session",
                Column::Number(vec![num(90), num(90), None, None]),
            ),
            (
                "ext_breach_line",
                Column::Number(vec![num(95), num(95), None, num(95)]),
            ),
            ("mark", Column::Number(vec![None, None, num(101), None])),
            ("stop", Column::Number(vec![num(100); 4])),
            (
                "account_orders_session",
                truths(&[Some(true), Some(false), None, Some(true)]),
            ),
            (
                "ext_session_known",
                truths(&[Some(true), Some(true), None, Some(true)]),
            ),
            (
                "atr_at_entry_known",
                truths(&[Some(true), Some(true), None, Some(true)]),
            ),
            (
                "ext_low_present",
                truths(&[Some(true), Some(true), None, Some(false)]),
            ),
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
}
