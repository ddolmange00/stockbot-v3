//! Goldens of the guard language's binding seam and its two evaluation widths (judgment layer
//! design §5-0, lead 6e 2026-10-14): the one Kleene table on both widths, `compile_with` through
//! a binder of one's own, the column evaluation agreeing subject by subject with the single
//! one, and the column input's shape refusals. The package guards' behaviour through
//! `Program::compile` stays pinned in `golden_eval.rs` (whose error table names `COLUMN_SHAPE`).

use std::collections::BTreeSet;

use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_strategy::eval::{
    Binder, Column, ColumnInput, EvalError, EvalInput, InputSlot, Kleene, Program, UndeclaredCause,
    Value, Verdict,
};

/// A catalogue binder: a name binds to itself when the catalogue has it.
struct Names(BTreeSet<&'static str>);

impl Binder for Names {
    type Bound = String;

    fn bind(&self, identifier: &str, offset: usize) -> Result<String, EvalError> {
        if self.0.contains(identifier) {
            Ok(identifier.to_owned())
        } else {
            Err(EvalError::UndeclaredInput {
                identifier: identifier.to_owned(),
                offset,
                cause: UndeclaredCause::NotInCatalog,
            })
        }
    }
}

fn names() -> Names {
    Names(["a", "b", "k", "x", "y"].into_iter().collect())
}

fn compile(expression: &str) -> Program<String> {
    Program::compile_with(expression, &names()).expect("compiles")
}

/// `None` = undecidable.
type K = Option<bool>;

fn bits(value: K) -> Kleene<bool> {
    match value {
        Some(true) => Kleene::all_true(),
        Some(false) => Kleene::all_false(),
        None => Kleene::all_unknown(),
    }
}

const ALL: [K; 3] = [Some(true), Some(false), None];

/// The module doc's table, row by row.
fn expected_and(a: K, b: K) -> K {
    match (a, b) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

fn expected_or(a: K, b: K) -> K {
    match (a, b) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), Some(false)) => Some(false),
        _ => None,
    }
}

/// The nine rows of `AND` / `OR` and the three of `NOT`, on one lane and on a word whose
/// lanes hold the nine pairs.
#[test]
fn the_one_truth_table_holds_on_both_widths() {
    let mut word_a = Kleene::<u64>::all_unknown();
    let mut word_b = Kleene::<u64>::all_unknown();
    let mut rows = Vec::new();
    for a in ALL {
        for b in ALL {
            let lane = rows.len();
            let bit = 1u64 << lane;
            match a {
                Some(true) => word_a.t |= bit,
                Some(false) => word_a.f |= bit,
                None => {}
            }
            match b {
                Some(true) => word_b.t |= bit,
                Some(false) => word_b.f |= bit,
                None => {}
            }
            assert_eq!(bits(a).and(bits(b)).decided(), expected_and(a, b));
            assert_eq!(bits(a).or(bits(b)).decided(), expected_or(a, b));
            assert_eq!(bits(a).negate().decided(), a.map(|value| !value));
            rows.push((a, b));
        }
    }
    let and = [word_a.and(word_b)];
    let or = [word_a.or(word_b)];
    let not = [word_a.negate()];
    for (lane, (a, b)) in rows.into_iter().enumerate() {
        assert_eq!(Kleene::lane(&and, lane), expected_and(a, b));
        assert_eq!(Kleene::lane(&or, lane), expected_or(a, b));
        assert_eq!(Kleene::lane(&not, lane), a.map(|value| !value));
    }
}

#[test]
fn compile_with_binds_through_the_binder_and_refuses_an_unknown_name() {
    let program = compile("b AND NOT a");
    assert_eq!(program.inputs(), ["a", "b"]);
    assert_eq!(program.bindings(), ["a", "b"]);
    assert!(program.is_pure_boolean());

    let refused = Program::compile_with("a AND c", &names()).expect_err("c is not catalogued");
    assert_eq!(
        refused,
        EvalError::UndeclaredInput {
            identifier: "c".to_owned(),
            offset: 6,
            cause: UndeclaredCause::NotInCatalog,
        }
    );
    assert_eq!(refused.code(), "UNDECLARED_INPUT");
}

#[test]
fn a_row_condition_is_pure_boolean_and_a_predicate_definition_is_not() {
    assert!(compile("a AND NOT b OR TRUE").is_pure_boolean());
    assert!(!compile("x > y").is_pure_boolean());
    assert!(!compile("a AND (x > 1)").is_pure_boolean());
    assert!(!compile("k == 'K'").is_pure_boolean());
}

#[test]
fn negated_inputs_count_the_nots_above_each_truth() {
    // a plain; b under one NOT; k under two; x twice, once under one NOT; y only compared.
    let program = compile("a AND NOT (b OR NOT k) AND (x OR NOT x) AND NOT (y > 1)");
    assert_eq!(program.inputs(), ["a", "b", "k", "x", "y"]);
    assert_eq!(program.negated_inputs(), [false, true, false, true, false]);
}

/// The judgment layer's display (design §14-2 G13): a row condition's disjunctive normal form —
/// De Morgan and distribution only, a literal kept once in a branch, nothing else simplified —
/// within a cap; none for a condition that is not pure boolean.
#[test]
fn a_pure_boolean_program_has_its_branches() {
    // Inputs sort a = 0, b = 1, k = 2, x = 3, y = 4.
    let branches = |expression: &str| compile(expression).branches(8);
    assert_eq!(
        branches("a AND (b OR NOT k)"),
        Some(vec![
            vec![(0, true), (1, true)],
            vec![(0, true), (2, false)]
        ])
    );
    assert_eq!(
        branches("NOT (a AND b)"),
        Some(vec![vec![(0, false)], vec![(1, false)]])
    );
    assert_eq!(
        branches("NOT (a OR NOT b)"),
        Some(vec![vec![(0, false), (1, true)]])
    );
    assert_eq!(branches("TRUE"), Some(vec![Vec::new()]));
    assert_eq!(branches("FALSE"), Some(Vec::new()));
    assert_eq!(branches("a AND a"), Some(vec![vec![(0, true)]]));
    assert_eq!(
        // x is this program's only input: index 0.
        branches("x AND NOT x"),
        Some(vec![vec![(0, true), (0, false)]]),
        "unknown for an unknown x: kept"
    );
    let eight = compile("(a OR b) AND (k OR x) AND (y OR a)");
    assert_eq!(eight.branches(8).map(|branches| branches.len()), Some(8));
    assert_eq!(eight.branches(7), None, "past the cap");
    assert_eq!(branches("x > y"), None, "not pure boolean");
}

fn number(raw: i64, scale: u8) -> Fixed {
    Fixed::new(raw, scale).expect("fixed")
}

/// One subject's values: two booleans, two numbers and a code, each possibly undecidable.
#[derive(Clone)]
struct Subject {
    a: K,
    b: K,
    x: Option<Fixed>,
    y: Option<Fixed>,
    k: Option<&'static str>,
}

/// Every combination of three values for each of the five inputs: 243 subjects, four words,
/// the fourth partly used.
fn subjects() -> Vec<Subject> {
    let xs = [Some(number(10, 1)), Some(number(2, 0)), None];
    let ys = [Some(number(15, 1)), Some(number(2, 0)), None];
    let ks = [Some("K"), Some("J"), None];
    let mut all = Vec::new();
    for a in ALL {
        for b in ALL {
            for x in xs {
                for y in ys {
                    for k in ks {
                        all.push(Subject { a, b, x, y, k });
                    }
                }
            }
        }
    }
    all
}

fn truth_column(values: impl Iterator<Item = K>, subjects: usize) -> Column {
    let mut words = vec![Kleene::<u64>::all_unknown(); subjects.div_ceil(64)];
    for (subject, value) in values.enumerate() {
        let bit = 1u64 << (subject % 64);
        match value {
            Some(true) => words[subject / 64].t |= bit,
            Some(false) => words[subject / 64].f |= bit,
            None => {}
        }
    }
    Column::Bool(words)
}

fn columns(all: &[Subject]) -> ColumnInput {
    ColumnInput::new(
        all.len(),
        [
            ("a", truth_column(all.iter().map(|s| s.a), all.len())),
            ("b", truth_column(all.iter().map(|s| s.b), all.len())),
            ("x", Column::Number(all.iter().map(|s| s.x).collect())),
            ("y", Column::Number(all.iter().map(|s| s.y).collect())),
            (
                "k",
                Column::Code(all.iter().map(|s| s.k.map(str::to_owned)).collect()),
            ),
        ],
    )
    .expect("column input")
}

/// The single evaluation's input for one subject: a known value is a `HEALTHY` slot, an
/// undecidable one has no slot.
fn single(subject: &Subject) -> EvalInput {
    let mut slots = Vec::new();
    let healthy = |value: Value| InputSlot {
        value: Some(value),
        quality: Quality::Healthy,
    };
    if let Some(a) = subject.a {
        slots.push(("a", healthy(Value::Bool(a))));
    }
    if let Some(b) = subject.b {
        slots.push(("b", healthy(Value::Bool(b))));
    }
    if let Some(x) = subject.x {
        slots.push(("x", healthy(Value::Number(x))));
    }
    if let Some(y) = subject.y {
        slots.push(("y", healthy(Value::Number(y))));
    }
    if let Some(k) = subject.k {
        slots.push(("k", healthy(Value::Code(k.to_owned()))));
    }
    EvalInput::new(slots).expect("input")
}

/// For every expression, each subject's lane of the column evaluation is the verdict the
/// single evaluation gives on that subject's values alone — the two widths read one table
/// and one comparison (numbers on the larger scale: 1.0 against 1.5, 2 against 2).
#[test]
fn the_column_evaluation_agrees_with_the_single_one_subject_by_subject() {
    let all = subjects();
    let input = columns(&all);
    let expressions = [
        "a AND b",
        "a OR NOT b",
        "NOT (a AND b) OR a",
        "x > y",
        "x >= 1.5 AND a",
        "x == y OR b",
        "k == 'K' OR b",
        "(x > y) == a",
        "a AND TRUE",
        "b OR FALSE",
        "NOT NOT a AND (b OR x < 2)",
    ];
    for expression in expressions {
        let program = compile(expression);
        let lanes = program.evaluate_columns(&input).expect("columns");
        assert_eq!(lanes.len(), all.len().div_ceil(64), "{expression}");
        for (index, subject) in all.iter().enumerate() {
            let verdict = program.evaluate(&single(subject)).expect("single");
            let expected = match verdict {
                Verdict::True => Some(true),
                Verdict::False => Some(false),
                Verdict::Undecidable(_) => None,
            };
            assert_eq!(
                Kleene::lane(&lanes, index),
                expected,
                "{expression}, subject {index}"
            );
        }
        let tail = all.len() % 64;
        let last = lanes.last().expect("a last word");
        assert_eq!(
            (last.t | last.f) >> tail,
            0,
            "{expression}: the tail is clear"
        );
    }
}

/// An input with no column is undecidable for every subject; a column of the wrong type is
/// refused as a slot of the wrong type is.
#[test]
fn a_missing_column_is_undecidable_and_a_mistyped_one_is_refused() {
    let input =
        ColumnInput::new(3, [("a", truth_column([Some(true); 3].into_iter(), 3))]).expect("input");
    let lanes = compile("a AND b")
        .evaluate_columns(&input)
        .expect("columns");
    assert_eq!(Kleene::lane(&lanes, 0), None);
    let lanes = compile("a OR b").evaluate_columns(&input).expect("columns");
    assert_eq!(Kleene::lane(&lanes, 2), Some(true));

    let mistyped =
        ColumnInput::new(1, [("a", Column::Number(vec![Some(number(1, 0))]))]).expect("input");
    let refused = compile("a AND b")
        .evaluate_columns(&mistyped)
        .expect_err("a is boolean");
    assert_eq!(refused.code(), "INPUT_TYPE_MISMATCH");
}

#[test]
fn a_column_that_does_not_fit_its_subjects_is_refused() {
    let shape = |subjects: usize, column: Column| {
        ColumnInput::new(subjects, [("a", column)])
            .expect_err("does not fit")
            .code()
    };
    assert_eq!(shape(2, Column::Number(vec![None])), "COLUMN_SHAPE");
    assert_eq!(
        shape(65, Column::Bool(vec![Kleene::all_unknown()])),
        "COLUMN_SHAPE"
    );
    let both = Kleene { t: 1u64, f: 1u64 };
    assert_eq!(shape(1, Column::Bool(vec![both])), "COLUMN_SHAPE");
    let past = Kleene { t: 0b100u64, f: 0 };
    assert_eq!(shape(2, Column::Bool(vec![past])), "COLUMN_SHAPE");

    let invalid = ColumnInput::new(1, [("1a", Column::Number(vec![None]))]).expect_err("name");
    assert_eq!(invalid.code(), "INVALID_INPUT_NAME");
    let twice = ColumnInput::new(
        1,
        [
            ("a", Column::Number(vec![None])),
            ("a", Column::Number(vec![None])),
        ],
    )
    .expect_err("twice");
    assert_eq!(twice.code(), "DUPLICATE_INPUT");
}

#[test]
fn one_subjects_overflow_leaves_it_alone_undecidable() {
    // Subject 0: i64::MAX at scale 0 against scale 18 - no common scale holds the pair.
    let input = ColumnInput::new(
        2,
        [
            (
                "x",
                Column::Number(vec![Some(number(i64::MAX, 0)), Some(number(2, 0))]),
            ),
            (
                "y",
                Column::Number(vec![Some(number(1, 18)), Some(number(1, 0))]),
            ),
        ],
    )
    .expect("input");
    let program = compile("x > y");
    let lanes = program.evaluate_columns(&input).expect("columns");
    assert_eq!(Kleene::lane(&lanes, 0), None);
    assert_eq!(Kleene::lane(&lanes, 1), Some(true));

    let healthy = |value: Fixed| InputSlot {
        value: Some(Value::Number(value)),
        quality: Quality::Healthy,
    };
    let one = EvalInput::new([
        ("x", healthy(number(i64::MAX, 0))),
        ("y", healthy(number(1, 18))),
    ])
    .expect("input");
    let refused = program
        .evaluate(&one)
        .expect_err("the single width refuses");
    assert_eq!(refused.code(), "SCALE_OVERFLOW");
}
