//! The table interpreter on a toy machine: load refusals, the chain (first true row, UNJUDGED
//! at an undecidable `hold` row), independent and protective rows read apart, the U meanings
//! applied in the matrix, refusal codes in reading order, the table hash and property
//! findings. Every expected value is traced by hand in the comments.

use std::collections::{BTreeMap, BTreeSet};

use stock_domain::numeric::Fixed;
use stock_judge::{
    AtomMatrix, AtomTruth, Catalogue, CodeCatalogue, Decision, JudgeError, Machine, MatrixInput,
    Outcome, Severity, Subject, Table, UnknownMeaning, decide_batch, property,
};
use stock_strategy::eval::{Column, ColumnInput, Kleene, ValueType};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ToyState {
    A,
    B,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Toy;

impl Machine for Toy {
    const ID: &'static str = "toy";
    type State = ToyState;

    fn states() -> &'static [(&'static str, ToyState)] {
        &[("A", ToyState::A), ("B", ToyState::B)]
    }
}

struct Codes(BTreeSet<&'static str>);

impl CodeCatalogue for Codes {
    fn knows(&self, owner: &str, code: &str) -> bool {
        owner == "toy" && self.0.contains(code)
    }
}

fn codes() -> Codes {
    Codes(
        [
            "TOY_GUARD",
            "TOY_LIFT",
            "TOY_UP",
            "TOY_NOTE",
            "toy_q_false",
            "toy_h_false",
        ]
        .into_iter()
        .collect(),
    )
}

/// `p := x > lim` (hold) · `q := s` (skip) · `r` supplied (skip+note) · `g` supplied (skip, with
/// a protective basis) · `h` supplied (hold) · level `lvl`.
fn catalogue() -> Catalogue {
    Catalogue::builder()
        .feature("x", ValueType::Number)
        .param("lim", ValueType::Number)
        .state("s", ValueType::Bool)
        .defined("p", "x > lim", UnknownMeaning::Hold)
        .defined("q", "s", UnknownMeaning::Skip)
        .supplied("r", UnknownMeaning::SkipNote)
        .supplied("g", UnknownMeaning::Skip)
        .supplied("h", UnknownMeaning::Hold)
        .protective_skip_basis("g", "toy rule: no input, no trigger")
        .under_not("q", "toy rule: q is the state s, always known")
        .level("lvl")
        .build()
        .expect("catalogue")
}

const TABLE: &str = r#"
[table]
machine = "toy"
version = "toy.1"
params = ["lim"]
events = ["tick"]

[[row]]
id = "guard"
protective = true
when = "g"
do = ["record(TOY_GUARD)"]
code = "TOY_GUARD"

[[row]]
id = "lift"
independent = true
when = "q AND h"
do = ["raise_stop(lvl)"]
code = "TOY_LIFT"
refusal_codes = { q = "toy_q_false", h = "toy_h_false" }

[[row]]
id = "up"
state = ["A"]
event = "tick"
when = "p AND NOT q"
next = "B"
do = ["record(TOY_UP)"]
code = "TOY_UP"

[[row]]
id = "note"
state = ["A"]
when = "r"
code = "TOY_NOTE"

[[row]]
id = "default"
when = "TRUE"
"#;

fn load(source: &str) -> Result<Table<Toy>, JudgeError> {
    Table::load(source, &catalogue(), &codes())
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

/// | subject | state | event | x | lim | s | r | g | h |
/// |---|---|---|---|---|---|---|---|---|
/// | 0 | A | tick | 2 | 1 | F | F | T | T |
/// | 1 | A | tick | — (`INPUT_STALE:x`) | 1 | F | F | — | T |
/// | 2 | A | tick | 0 | 1 | T | — | F | — |
/// | 3 | B | tick | 0 | 1 | T | F | T | T |
/// | 4 | A | — | 0 | 1 | — | T | F | F |
fn tick() -> (Vec<Subject<Toy>>, MatrixInput) {
    let tick = Some("tick".to_owned());
    let subjects = vec![
        Subject {
            state: ToyState::A,
            event: tick.clone(),
        },
        Subject {
            state: ToyState::A,
            event: tick.clone(),
        },
        Subject {
            state: ToyState::A,
            event: tick.clone(),
        },
        Subject {
            state: ToyState::B,
            event: tick,
        },
        Subject {
            state: ToyState::A,
            event: None,
        },
    ];
    let columns = ColumnInput::new(
        5,
        [
            (
                "x",
                Column::Number(vec![num(2), None, num(0), num(0), num(0)]),
            ),
            ("lim", Column::Number(vec![num(1); 5])),
            (
                "s",
                truths(&[Some(false), Some(false), Some(true), Some(true), None]),
            ),
            (
                "r",
                truths(&[Some(false), Some(false), None, Some(false), Some(true)]),
            ),
            (
                "g",
                truths(&[Some(true), None, Some(false), Some(true), Some(false)]),
            ),
            (
                "h",
                truths(&[Some(true), Some(true), None, Some(true), Some(false)]),
            ),
        ],
    )
    .expect("columns");
    let causes = BTreeMap::from([(("x".to_owned(), 1), "INPUT_STALE:x".to_owned())]);
    (subjects, MatrixInput { columns, causes })
}

fn decided(outcome: &Outcome<Toy>) -> &Decision<Toy> {
    match outcome {
        Outcome::Decided(decision) => decision,
        Outcome::Unjudged { row, .. } => panic!("unjudged at {row}"),
    }
}

fn rows(decisions: &[Decision<Toy>]) -> Vec<&str> {
    decisions
        .iter()
        .map(|decision| decision.row.as_str())
        .collect()
}

#[test]
fn the_chain_the_independent_rows_and_the_refusals_follow_the_traced_tick() {
    let table = load(TABLE).expect("table");
    let catalogue = catalogue();
    let (subjects, input) = tick();
    let atoms = AtomMatrix::build(&catalogue, &input, &table.predicates()).expect("atoms");
    let out = decide_batch(&table, &subjects, &atoms).expect("decided");

    // 0: p = 2 > 1 T, q = F → up T → B. g T → guard. lift = q AND h = F, q first false.
    let zero = decided(&out[0].chain);
    assert_eq!(zero.row, "up");
    assert_eq!(zero.next, ToyState::B);
    assert_eq!(zero.code.as_deref(), Some("TOY_UP"));
    assert_eq!(rows(&out[0].independent), ["guard"]);
    assert_eq!(
        out[0].refusals,
        [("lift".to_owned(), "toy_q_false".to_owned())]
    );

    // 1: p U (x stale, hold) → up = U AND NOT F = U → UNJUDGED at up, note not read. g U is
    // skip → F → no guard. lift: q F → refused on q.
    match &out[1].chain {
        Outcome::Unjudged { row, atoms } => {
            assert_eq!(row, "up");
            assert_eq!(
                atoms,
                &[AtomTruth {
                    atom: "p".to_owned(),
                    truth: None,
                    causes: vec!["INPUT_STALE:x".to_owned()],
                }]
            );
        }
        Outcome::Decided(decision) => panic!("decided {}", decision.row),
    }
    assert!(out[1].independent.is_empty());
    assert_eq!(
        out[1].refusals,
        [("lift".to_owned(), "toy_q_false".to_owned())]
    );

    // 2: p F, q T → up F; r U skip+note → F → note F → default, stays A. lift = T AND U(h, hold)
    // = U → UNJUDGED apart, stopping nothing. r noted with the default cause.
    let two = decided(&out[2].chain);
    assert_eq!(two.row, "default");
    assert_eq!(two.next, ToyState::A);
    assert_eq!(out[2].independent_unjudged.len(), 1);
    assert_eq!(out[2].independent_unjudged[0].0, "lift");
    assert!(
        atoms
            .noted()
            .any(|(name, subject)| name == "r" && *subject == 2)
    );
    assert_eq!(atoms.causes("r", 2), ["INPUT_MISSING:r"]);

    // 3: state B — up and note do not apply → default. guard (g T) and lift (q T, h T), in
    // table order.
    assert_eq!(decided(&out[3].chain).row, "default");
    assert_eq!(rows(&out[3].independent), ["guard", "lift"]);

    // 4: no event — up needs `tick`; note r T → note, stays A. lift: q (s U, skip) F, h F → q
    // is first in reading order.
    let four = decided(&out[4].chain);
    assert_eq!(four.row, "note");
    assert_eq!(four.next, ToyState::A);
    assert_eq!(
        out[4].refusals,
        [("lift".to_owned(), "toy_q_false".to_owned())]
    );
}

#[test]
fn the_explanation_reads_the_atoms_in_the_condition_s_order() {
    let table = load(TABLE).expect("table");
    let (subjects, input) = tick();
    let atoms = AtomMatrix::build(&catalogue(), &input, &table.predicates()).expect("atoms");
    let out = decide_batch(&table, &subjects, &atoms).expect("decided");
    let explained: Vec<(&str, Option<bool>)> = decided(&out[0].chain)
        .explanation
        .atoms
        .iter()
        .map(|atom| (atom.atom.as_str(), atom.truth))
        .collect();
    assert_eq!(explained, [("p", Some(true)), ("q", Some(false))]);
}

fn refusal(source: &str) -> String {
    let error = load(source).expect_err("refused");
    match error {
        JudgeError::InRow { error, .. } => format!("IN_ROW:{}", error.code()),
        other => other.code().to_owned(),
    }
}

fn with_rows(rows: &str) -> String {
    format!(
        "[table]\nmachine = \"toy\"\nversion = \"v\"\nparams = [\"lim\"]\nevents = [\"tick\"]\n{rows}\n[[row]]\nid = \"default\"\nwhen = \"TRUE\"\n"
    )
}

#[test]
fn a_table_off_the_contract_is_refused_whole() {
    assert_eq!(
        refusal(&with_rows("[[row]]\nid = \"a\"\nwhen = \"x\"\n")),
        "IN_ROW:UNDECLARED_INPUT"
    );
    assert_eq!(
        refusal(&with_rows("[[row]]\nid = \"a\"\nwhen = \"p == q\"\n")),
        "IN_ROW:ROW_NOT_BOOLEAN"
    );
    assert_eq!(
        refusal(&with_rows(
            "[[row]]\nid = \"a\"\nwhen = \"p\"\ncode = \"NOT_A_CODE\"\n"
        )),
        "IN_ROW:CODE_UNREGISTERED"
    );
    assert_eq!(
        refusal(&with_rows(
            "[[row]]\nid = \"a\"\nstate = [\"C\"]\nwhen = \"p\"\n"
        )),
        "IN_ROW:UNKNOWN_STATE"
    );
    assert_eq!(
        refusal(&with_rows(
            "[[row]]\nid = \"a\"\nevent = \"bar\"\nwhen = \"p\"\n"
        )),
        "IN_ROW:UNKNOWN_EVENT"
    );
    assert_eq!(
        refusal(&with_rows(
            "[[row]]\nid = \"a\"\nwhen = \"p\"\ndo = [\"raise_stop(nope)\"]\n"
        )),
        "IN_ROW:LEVEL_UNPROVIDED"
    );
    assert_eq!(
        refusal(&with_rows(
            "[[row]]\nid = \"a\"\nwhen = \"p\"\ndo = [\"revise.weaken\"]\n"
        )),
        "IN_ROW:ACTION_REFUSED"
    );
    assert_eq!(
        refusal(&with_rows(
            "[[row]]\nid = \"a\"\nwhen = \"p\"\n[[row]]\nid = \"a\"\nwhen = \"q\"\n"
        )),
        "DUPLICATE_ROW"
    );
    assert_eq!(
        refusal(&with_rows(
            "[[row]]\nid = \"a\"\nprotective = true\nwhen = \"r\"\n"
        )),
        "IN_ROW:PROPERTY_5"
    );
    let without_params = "[table]\nmachine = \"toy\"\nversion = \"v\"\n[[row]]\nid = \"a\"\nwhen = \"p\"\n[[row]]\nid = \"default\"\nwhen = \"TRUE\"\n";
    assert_eq!(refusal(without_params), "IN_ROW:PARAM_UNDECLARED");
    let no_default =
        "[table]\nmachine = \"toy\"\nversion = \"v\"\n[[row]]\nid = \"a\"\nwhen = \"q\"\n";
    assert_eq!(refusal(no_default), "NO_DEFAULT_ROW");
    let other_machine = "[table]\nmachine = \"zone\"\nversion = \"v\"\n[[row]]\nid = \"default\"\nwhen = \"TRUE\"\n";
    assert_eq!(refusal(other_machine), "MACHINE_MISMATCH");
    assert_eq!(refusal("[table]\nmachine = \"toy\"\n"), "TABLE_DOCUMENT");
}

#[test]
fn a_catalogue_off_the_contract_is_refused() {
    let twice = Catalogue::builder()
        .feature("x", ValueType::Number)
        .supplied("x", UnknownMeaning::Hold)
        .build()
        .expect_err("x twice");
    assert_eq!(twice.code(), "NAME_COLLISION");

    let mistyped = Catalogue::builder()
        .feature("x", ValueType::Number)
        .defined("bad", "x", UnknownMeaning::Hold)
        .build()
        .expect_err("x is a number read as a boolean");
    match mistyped {
        JudgeError::InPredicate { predicate, error } => {
            assert_eq!(predicate, "bad");
            assert_eq!(error.code(), "INPUT_TYPE_MISMATCH");
        }
        other => panic!("{other:?}"),
    }
}

/// The hash is the table's identity: the same document hashes the same, surrounding blanks
/// in a condition do not count, and the row order (the priority) does.
#[test]
fn the_hash_is_the_canonical_table() {
    let first = load(TABLE).expect("table").hash().clone();
    assert_eq!(load(TABLE).expect("table").hash(), &first);
    let spaced = TABLE.replace("when = \"r\"", "when = \"  r \"");
    assert_eq!(load(&spaced).expect("table").hash(), &first);
    let swapped = with_rows(
        "[[row]]\nid = \"one\"\nwhen = \"q\"\ncode = \"TOY_UP\"\n[[row]]\nid = \"two\"\nwhen = \"p\"\ncode = \"TOY_UP\"\n",
    );
    let reordered = with_rows(
        "[[row]]\nid = \"two\"\nwhen = \"p\"\ncode = \"TOY_UP\"\n[[row]]\nid = \"one\"\nwhen = \"q\"\ncode = \"TOY_UP\"\n",
    );
    assert_ne!(
        load(&swapped).expect("table").hash(),
        load(&reordered).expect("table").hash()
    );
}

/// A row an unconditional row above always takes is reported (property 8) and the table
/// still loads.
#[test]
fn an_unreachable_row_is_a_warning() {
    let source = with_rows(
        "[[row]]\nid = \"always\"\nstate = [\"A\"]\nwhen = \"TRUE\"\ncode = \"TOY_UP\"\n[[row]]\nid = \"never\"\nstate = [\"A\"]\nwhen = \"q\"\ncode = \"TOY_NOTE\"\n",
    );
    let table = load(&source).expect("loads");
    let findings = property::findings(&table, &catalogue());
    assert!(findings.iter().any(|finding| finding.number == 8
        && finding.severity == Severity::Warning
        && finding.row == "never"));
}
