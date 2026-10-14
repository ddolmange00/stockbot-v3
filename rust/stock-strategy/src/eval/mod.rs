//! Entry-guard VM: `entry.can_arm`, `entry.can_trigger` and `entry.invalidate`
//! compiled over a **closed** grammar and evaluated to a three-valued
//! [`Verdict`] — `True`, `False` or `Undecidable`.
//!
//! The compiler binds the names a guard reads (stage 4,
//! [`crate::registry::inputs`]) but does not interpret its operators. This
//! module closes the grammar. A construct the tables below do not list is
//! refused when the program is compiled ([`EvalError::Unsupported`]), and every
//! identifier must bind, through [`crate::registry::inputs::bind`] at the
//! entry's trigger timeframe, to a capability the package declares — else
//! [`EvalError::UndeclaredInput`], the judgment of stage 4
//! (`capability.rs` `check_guards`) made again here. Nothing is widened so that
//! a canonical guard passes: a function call such as `break_of(resistance)` is
//! refused (the canonical S04 names the bool input `resistance_break`), and in
//! `hidden_gem_grade == A` the `A` is a name like any other, never an enum
//! literal — a code literal is quoted (`rvol_band == 'CONFIRMED'`).
//!
//! The module is pure: no I/O, no clock, no `f64`, and only `BTreeMap` / `Vec`
//! collections. One program and one [`EvalInput`] give one result, whatever
//! order the input slots were supplied in. The Entry FSM is the runtime's; this
//! module classifies one evaluation instant ([`EntryOutcome`]).
//!
//! # Grammar
//!
//! ```text
//! expr       = or
//! or         = and { "OR" and }
//! and        = not { "AND" not }
//! not        = "NOT" not | comparison
//! comparison = operand [ cmp operand ]
//! operand    = number | string | "TRUE" | "FALSE" | identifier | "(" expr ")"
//! cmp        = "==" | "!=" | "<" | "<=" | ">" | ">="
//! ```
//!
//! | token | form | value |
//! |---|---|---|
//! | identifier | `[A-Za-z_][A-Za-z0-9_]*`, not a reserved word, case-sensitive | the input of that name |
//! | number | `[0-9]+` or `[0-9]+.[0-9]+` | `Number`: raw = the digits, scale = the count of fraction digits (`2` → 2, 0 · `2.0` → 20, 1 · `1.50` → 150, 2) |
//! | string | `'…'` or `"…"`, no escapes | `Code`: the text between the quotes |
//! | `TRUE` `FALSE` | any letter case | `Bool` |
//! | `NOT` `AND` `OR` | any letter case | connectives |
//! | `==` `!=` `<` `<=` `>` `>=` | | comparisons |
//! | `(` `)` | | grouping |
//!
//! The reserved words are [`crate::registry::inputs::RESERVED_WORDS`]. ASCII
//! whitespace separates tokens and is otherwise ignored. A number must fit
//! `Fixed`: raw within `i64`, at most `MAX_SCALE` (18) fraction digits.
//!
//! ## Precedence, tightest first
//!
//! | level | operators | form |
//! |---|---|---|
//! | 1 | `==` `!=` `<` `<=` `>` `>=` | one comparison between two operands; a second is `COMPARISON_CHAIN` |
//! | 2 | `NOT` | prefix, repeatable (`NOT NOT a`) |
//! | 3 | `AND` | any number of operands |
//! | 4 | `OR` | any number of operands |
//!
//! `NOT a > b` is `NOT (a > b)`, `NOT a AND b` is `(NOT a) AND b`, and
//! `a OR b AND c` is `a OR (b AND c)`.
//!
//! ## Refused constructs
//!
//! Each is [`EvalError::Unsupported`] with its [`Construct`] and the byte
//! offset where the construct starts.
//!
//! | [`Construct`] | examples |
//! |---|---|
//! | `EMPTY_EXPRESSION` | `""`, `"   "` (offset 0) |
//! | `UNEXPECTED_CHARACTER` | `#`, `,`, `&&`, a lone `=` or `!`, `.` not before a digit, a non-ASCII byte outside a string |
//! | `UNTERMINATED_STRING` | `'X`, `'X"` |
//! | `MALFORMED_NUMBER` | `2.`, `.5`, `1.2.3` |
//! | `EXPONENT` | `1e5`, `1E+5` |
//! | `UNIT_SUFFIX` | `5bars`, `2.0x`, `1_000` |
//! | `NUMBER_OUT_OF_RANGE` | a raw beyond `i64`, more than 18 fraction digits |
//! | `SIGN` | `-1`, `+1`, `NOT -a` |
//! | `ARITHMETIC` | `a + 1`, `a - b`, `a * 2`, `a / 2` |
//! | `FUNCTION_CALL` | `break_of(resistance)`, `f (x)` |
//! | `MEMBERSHIP` | `a in b` (any letter case) |
//! | `CONDITIONAL` | `a ? b : c` |
//! | `COMPARISON_CHAIN` | `a < b < c`, `a == b == TRUE` |
//! | `EXPECTED_OPERAND` | `a >`, `a > > b`, `AND a`, `a == NOT b`, `()` |
//! | `MISSING_OPERATOR` | `a b`, `(a) (b)`, `a NOT b` |
//! | `UNBALANCED_PARENTHESIS` | `(a`, `a)` |
//! | `NESTING_TOO_DEEP` | more than [`MAX_NESTING`] open parentheses and `NOT`s |
//!
//! [`MAX_NESTING`] is a resource bound, not grammar: it keeps the recursive
//! parser and evaluator within a fixed stack depth. Flat `AND` / `OR` chains do
//! not nest.
//!
//! # Types
//!
//! | construct | operands | result |
//! |---|---|---|
//! | `NOT` `AND` `OR` | `Bool` | `Bool` |
//! | `<` `<=` `>` `>=` | `Number` and `Number` | `Bool` |
//! | `==` `!=` | two `Number`s, two `Code`s or two `Bool`s | `Bool` |
//! | the whole guard | — | must be `Bool` |
//!
//! Two numbers compare as integers after both are raised, with
//! `Fixed::normalize_to`, to the larger of their scales: `2.0` equals `2`,
//! `1.50` equals `1.5`. A rescale that leaves `i64` is
//! [`EvalError::ScaleOverflow`].
//!
//! Types are fixed when the program compiles, as far as the text decides them.
//! A literal has its own type. An identifier takes the type its use requires —
//! `close > 1` makes `close` a `Number`, a bare `close` in a boolean position a
//! `Bool`, `close == 'X'` a `Code` — and two identifiers compared with `==` or
//! `!=` share one type. Uses that disagree are [`EvalError::TypeMismatch`]
//! (`close > 1 AND close`). At evaluation, before anything is evaluated, every
//! value an input carries — whatever its quality — is checked against that
//! type: [`EvalError::InputTypeMismatch`]. Inputs that are only compared with
//! each other must carry one type; the first of them, by identifier, to carry a
//! value sets it.
//!
//! The three guards of an entry read one [`EvalInput`], so
//! [`EntryPrograms::compile`] also gives each input **name** one type across
//! them, once all three have compiled. Guards are merged in field order —
//! `can_arm`, `can_trigger`, `invalidate`: a type one guard fixes for a name
//! fixes it in the others, and reaches every input any guard compares with
//! that name by `==` / `!=`, however many guards the chain crosses. The first
//! guard whose typing contradicts the guards before it is refused as
//! `IN_GUARD` holding `TYPE_MISMATCH`, at the input's first use in that guard,
//! `expected` = what that guard requires of it and `found` = the type fixed
//! before (`can_arm = "volume > 0"` with `can_trigger = "volume"` refuses
//! `entry.can_trigger`: expected `BOOL`, found `NUMBER`). Inputs no guard fixes
//! keep their per-guard classes.
//!
//! # Three-valued logic
//!
//! An atom reading an input is **undecidable** when the [`EvalInput`] has no
//! slot for the input, the slot has no value, or its quality is anything but
//! `HEALTHY` (`STRATEGY.md` §5-1 "NA(데이터 부재) = 절대 PASS 아님"). A
//! comparison with an undecidable operand is undecidable. The connectives are
//! Kleene's:
//!
//! | a | b | `a AND b` | `a OR b` | `NOT a` |
//! |---|---|---|---|---|
//! | T | T | T | T | F |
//! | T | F | F | T | F |
//! | T | U | U | T | F |
//! | F | T | F | T | T |
//! | F | F | F | F | T |
//! | F | U | F | U | T |
//! | U | T | U | T | U |
//! | U | F | F | U | U |
//! | U | U | U | U | U |
//!
//! `AND` / `OR` over more operands fold the same table. Every operand is
//! evaluated — there is no short-circuit — so an error anywhere in a guard is
//! an error whatever the operand order. [`Verdict::Undecidable`] lists one
//! [`UndecidableReason`] per input that left it undecided, sorted by
//! identifier. Nothing here turns `Undecidable` into `False`.
//!
//! # Entry decision
//!
//! [`evaluate_entry`] evaluates the three guards and classifies them. The four
//! decided outcomes are exclusive propositions:
//!
//! ```text
//! Invalidated = invalidate
//! Triggered   = NOT invalidate AND can_arm AND can_trigger
//! Armed       = NOT invalidate AND can_arm AND NOT can_trigger
//! Inert       = NOT invalidate AND NOT can_arm
//! ```
//!
//! Evaluated in Kleene logic, the outcome is the proposition that is `True`;
//! when none is — then at least two are `U` — it is `Undecidable`. So an
//! `invalidate` that is `True` dominates everything, one that is `U` lets
//! nothing be decided, and [`InvalidationGuard::Absent`] is an `invalidate`
//! that is always `False`.
//!
//! | invalidate | can_arm | can_trigger | outcome |
//! |---|---|---|---|
//! | T | T | T | Invalidated |
//! | T | T | F | Invalidated |
//! | T | T | U | Invalidated |
//! | T | F | T | Invalidated |
//! | T | F | F | Invalidated |
//! | T | F | U | Invalidated |
//! | T | U | T | Invalidated |
//! | T | U | F | Invalidated |
//! | T | U | U | Invalidated |
//! | F | T | T | Triggered |
//! | F | T | F | Armed |
//! | F | T | U | Undecidable |
//! | F | F | T | Inert |
//! | F | F | F | Inert |
//! | F | F | U | Inert |
//! | F | U | T | Undecidable |
//! | F | U | F | Undecidable |
//! | F | U | U | Undecidable |
//! | U | T | T | Undecidable |
//! | U | T | F | Undecidable |
//! | U | T | U | Undecidable |
//! | U | F | T | Undecidable |
//! | U | F | F | Undecidable |
//! | U | F | U | Undecidable |
//! | U | U | T | Undecidable |
//! | U | U | F | Undecidable |
//! | U | U | U | Undecidable |
//!
//! # Binding and widths
//!
//! [`Program::compile_with`] takes a [`Binder`]: the one place a name meets what it reads. A
//! package guard binds through [`CapabilityBinder`] — [`Program::compile`] is exactly that —
//! and a judgment table binds to its own catalogue of predicates, features, parameters and
//! state values ([`UndeclaredCause::NotInCatalog`] for a name it does not know). Parsing,
//! typing and evaluation do not depend on the binder.
//!
//! A program evaluates one instant ([`Program::evaluate`], one [`EvalInput`]) or a column of
//! subjects at once ([`Program::evaluate_columns`], one [`ColumnInput`], 64 subjects a word).
//! Both read the one Kleene table of [`kleene`] and the one comparison, so a subject's lane
//! is the verdict [`Program::evaluate`] gives on that subject's values. A column carries no
//! quality: its producer leaves a subject it cannot vouch for undecidable, and the reasons
//! of an undecidable subject come from the producer (or from [`Program::evaluate`] on that
//! subject), not from the column. One difference is deliberate: a comparison whose two known
//! operands no common scale holds is refused by [`Program::evaluate`] (`SCALE_OVERFLOW`) but
//! leaves only that subject undecidable in [`Program::evaluate_columns`], so one subject's
//! overflow never refuses the others' verdicts.
//!
//! # Refusals
//!
//! [`Program::compile`] refuses in phases — syntax (lexing and parsing), then
//! names, then types — and within a phase at the first failure in source
//! order. [`EntryPrograms::compile`] compiles `can_arm`, `can_trigger` and
//! `invalidate` in that order and then unifies their input types;
//! [`evaluate_entry`] evaluates `invalidate`, `can_arm` and `can_trigger` in
//! that order. Both tag a guard's refusal with its [`Guard`]. Offsets are byte
//! offsets into the guard text.
//!
//! | code | raised by | carries |
//! |---|---|---|
//! | `UNSUPPORTED` | compile | [`Construct`], offset |
//! | `UNDECLARED_INPUT` | compile | identifier, offset of its first use, [`UndeclaredCause`] |
//! | `TYPE_MISMATCH` | compile, and entry-wide unification | offset, expected and found type |
//! | `SCALE_OVERFLOW` | evaluate | offset of the comparison operator, target scale, the domain error |
//! | `INPUT_TYPE_MISMATCH` | evaluate | input, expected and actual type |
//! | `INVALID_INPUT_NAME` | [`EvalInput::new`] | the name |
//! | `DUPLICATE_INPUT` | [`EvalInput::new`] | the name |
//! | `IN_GUARD` | [`EntryPrograms::compile`], [`evaluate_entry`] | the [`Guard`] and the refusal inside it |
//! | `ENTRY_MISMATCH` | [`EntryPrograms::compile`], [`evaluate_entry`] | the entry field the programs do not match |
//! | `COLUMN_SHAPE` | [`ColumnInput::new`] | the column's name |

mod bind;
mod evaluate;
pub mod kleene;
mod lexer;
mod parser;
mod value;

use std::collections::BTreeSet;

use stock_domain::arrow_schema::Timeframe;
use stock_domain::error::DomainError;
use thiserror::Error;

use crate::ir::{InvalidationGuard, NormalizedEntry, NormalizedStrategyIr};
use crate::registry::capability::{CapabilityId, CapabilityRegistry};

pub use kleene::{Bits, Kleene};
pub use value::{
    Column, ColumnInput, EvalInput, InputSlot, QualityOrMissing, UndecidableReason, Value,
    ValueType, Verdict,
};

/// Deepest nesting a guard may use: open parentheses plus `NOT`s at any one
/// point. A resource bound, not grammar — it keeps the recursive parser and
/// evaluator within a fixed stack depth. Flat `AND` / `OR` chains do not nest.
pub const MAX_NESTING: usize = 64;

/// What a guard is compiled against.
///
/// Runtime consumers build it with [`EvalContext::from_ir`] only; the fields
/// are public so that tests can compose a context for a scenario.
#[derive(Clone, Debug)]
pub struct EvalContext<'a> {
    /// `entry.trigger_tf`: a bar field (`close`, `volume`, …) reads
    /// `OHLCV.<trigger_tf>`.
    pub trigger_tf: Timeframe,
    /// `entry.price_tf` (STR-32 WP2): `setup_arm` and `setup_fire` read
    /// `OHLCV.<price_tf>` when declared ([`inputs::bind_entry`]).
    pub price_tf: Option<Timeframe>,
    /// The registry names bind through.
    pub registry: &'a CapabilityRegistry,
    /// `data_contract.required[]` ∪ `optional[]` — the set stage 4 checks guard
    /// inputs against.
    pub declared: BTreeSet<CapabilityId>,
}

impl<'a> EvalContext<'a> {
    /// The context of a compiled package: its `entry.trigger_tf` and every
    /// capability its data contract declares, required or optional.
    pub fn from_ir(ir: &NormalizedStrategyIr, registry: &'a CapabilityRegistry) -> EvalContext<'a> {
        let contract = &ir.data_contract;
        EvalContext {
            trigger_tf: ir.entry.trigger_tf,
            price_tf: ir.entry.price_tf,
            registry,
            declared: contract
                .required
                .iter()
                .chain(&contract.optional)
                .map(|requirement| requirement.capability.clone())
                .collect(),
        }
    }
}

/// Binds a program's identifiers when it compiles ([`Program::compile_with`], module doc
/// "Binding and widths").
pub trait Binder {
    /// What an identifier binds to.
    type Bound: Clone;
    /// Binds `identifier`, first used at byte `offset`; a refusal is the compile's.
    fn bind(&self, identifier: &str, offset: usize) -> Result<Self::Bound, EvalError>;
}

/// A package guard's binder: every name binds, through
/// [`crate::registry::inputs::bind_entry`] at the entry's trigger timeframe, to a capability
/// the package declares — else [`EvalError::UndeclaredInput`].
#[derive(Clone, Copy, Debug)]
pub struct CapabilityBinder<'c, 'a>(pub &'c EvalContext<'a>);

impl Binder for CapabilityBinder<'_, '_> {
    type Bound = CapabilityId;

    fn bind(&self, identifier: &str, offset: usize) -> Result<CapabilityId, EvalError> {
        bind::bind_capability(identifier, offset, self.0)
    }
}

/// One compiled guard: parsed, every name bound by its [`Binder`] (for a package guard, to a
/// declared capability), and typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program<B = CapabilityId> {
    source: String,
    root: parser::Node,
    /// Sorted and distinct; `Node::Input` slots index it.
    inputs: Vec<String>,
    /// Byte offset of each input's first use, parallel to `inputs`.
    offsets: Vec<usize>,
    /// What each input bound to, parallel to `inputs`.
    bindings: Vec<B>,
    /// What the program requires of each input, parallel to `inputs`. Within
    /// an [`EntryPrograms`] these are the entry-wide types.
    types: Vec<bind::InputType>,
}

impl Program {
    /// Compiles one guard expression of a package: [`Program::compile_with`] binding every
    /// name to a capability the package declares ([`CapabilityBinder`]). Refusal order: see
    /// the module doc.
    pub fn compile(expression: &str, ctx: &EvalContext<'_>) -> Result<Program, EvalError> {
        Program::compile_with(expression, &CapabilityBinder(ctx))
    }
}

impl<B: Clone> Program<B> {
    /// Compiles one expression, `binder` binding its names. Refusal order: see the module
    /// doc.
    pub fn compile_with<D: Binder<Bound = B>>(
        expression: &str,
        binder: &D,
    ) -> Result<Program<B>, EvalError> {
        let parsed = parser::parse(expression)?;
        let bound = bind::bind_names(&parsed.names, binder)?;
        let order = parsed.sorted();
        let mut inputs = Vec::with_capacity(order.len());
        let mut offsets = Vec::with_capacity(order.len());
        let mut bindings = Vec::with_capacity(order.len());
        for &first in &order {
            let (identifier, binding) = &bound[first];
            inputs.push((*identifier).to_owned());
            offsets.push(parsed.names[first].1);
            bindings.push(binding.clone());
        }
        let root = parsed.into_sorted_root();
        let types = bind::infer(&root, inputs.len())?;
        Ok(Program {
            source: expression.to_owned(),
            root,
            inputs,
            offsets,
            bindings,
            types,
        })
    }

    /// Evaluates the guard on `input`. Every value an input carries is
    /// type-checked first; the expression is then evaluated in Kleene logic.
    pub fn evaluate(&self, input: &EvalInput) -> Result<Verdict, EvalError> {
        evaluate::check_types(&self.inputs, &self.types, input)?;
        evaluate::verdict(&self.root, &self.inputs, input)
    }

    /// Evaluates the program over a column of subjects (module doc, "Binding and widths"):
    /// one Kleene lane each, 64 subjects a word (subject `i` = bit `i % 64` of word `i / 64`),
    /// the lanes past the last subject clear. Every column is type-checked first, as
    /// [`Program::evaluate`] checks every slot; an input with no column is undecidable for
    /// every subject.
    pub fn evaluate_columns(&self, input: &ColumnInput) -> Result<Vec<Kleene<u64>>, EvalError> {
        evaluate::check_column_types(&self.inputs, &self.types, input)?;
        evaluate::columns(&self.root, &self.inputs, input)
    }

    /// The identifiers the guard reads, sorted and distinct.
    pub fn inputs(&self) -> &[String] {
        &self.inputs
    }

    /// What each input bound to, in the order of [`Program::inputs`] — for a package guard
    /// the capability [`crate::registry::inputs::bind`] answered at compile time
    /// (`OHLCV.<trigger_tf>` for a bar field, `FEATURE.<id>` for a feature).
    pub fn bindings(&self) -> &[B] {
        &self.bindings
    }

    /// The expression as compiled.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The byte offset of each input's first use, in the order of [`Program::inputs`]: the
    /// reading order of the expression (the judgment layer records an add row's first false
    /// atom in it).
    pub fn offsets(&self) -> &[usize] {
        &self.offsets
    }

    /// Whether the program is boolean over its inputs alone: no comparison, every literal a
    /// boolean and every input typed `BOOL` — the shape of a judgment table's row condition.
    pub fn is_pure_boolean(&self) -> bool {
        pure_boolean(&self.root, &self.types)
    }

    /// For each input, in the order of [`Program::inputs`], whether a truth of it is read under
    /// an odd number of `NOT`s somewhere in the expression: where an unknown read as false
    /// becomes true (the judgment layer's loader checks such reads). An input inside a
    /// comparison is an operand, not a truth, and is not counted.
    pub fn negated_inputs(&self) -> Vec<bool> {
        let mut negated = vec![false; self.inputs.len()];
        mark_negated(&self.root, false, &mut negated);
        negated
    }

    /// The program's disjunctive normal form over its inputs — the judgment layer's display of
    /// what a row waits for (judgment-layer design §14-2 G13): each branch a conjunction of
    /// `(input, positive)` literals, an input by its index in [`Program::inputs`]; no branch is
    /// `FALSE`, one empty branch `TRUE`. Built by De Morgan and distribution alone, both of which
    /// hold in Kleene logic, so the program is true exactly when one branch has every literal
    /// true; a literal repeated in a branch is kept once, and nothing else is simplified (`x AND
    /// NOT x` stays: it is unknown, not false, for an unknown `x`). `None` for a program that is
    /// not pure boolean ([`Program::is_pure_boolean`]) or whose form exceeds `cap` branches.
    pub fn branches(&self, cap: usize) -> Option<Vec<Vec<(usize, bool)>>> {
        if !self.is_pure_boolean() {
            return None;
        }
        dnf(&self.root, true, cap)
    }
}

/// `node`'s disjunctive normal form, of `node` itself when `positive` else of its negation
/// ([`Program::branches`]); `None` past `cap` branches or on a node that is no truth.
fn dnf(node: &parser::Node, positive: bool, cap: usize) -> Option<Vec<Vec<(usize, bool)>>> {
    match node {
        parser::Node::Literal {
            value: Value::Bool(value),
            ..
        } => Some(if *value == positive {
            vec![Vec::new()]
        } else {
            Vec::new()
        }),
        parser::Node::Literal { .. } | parser::Node::Compare { .. } => None,
        parser::Node::Input { slot, .. } => Some(vec![vec![(*slot, positive)]]),
        parser::Node::Not { operand, .. } => dnf(operand, !positive, cap),
        parser::Node::And { operands, .. } | parser::Node::Or { operands, .. } => {
            // A conjunction: an AND read as it is, or an OR under a NOT (De Morgan).
            let conjunction = matches!(node, parser::Node::And { .. }) == positive;
            if conjunction {
                let mut product: Vec<Vec<(usize, bool)>> = vec![Vec::new()];
                for operand in operands {
                    let branches = dnf(operand, positive, cap)?;
                    let mut next = Vec::new();
                    for left in &product {
                        for right in &branches {
                            let mut branch = left.clone();
                            for literal in right {
                                if !branch.contains(literal) {
                                    branch.push(*literal);
                                }
                            }
                            next.push(branch);
                            if next.len() > cap {
                                return None;
                            }
                        }
                    }
                    product = next;
                }
                Some(product)
            } else {
                let mut sum = Vec::new();
                for operand in operands {
                    sum.extend(dnf(operand, positive, cap)?);
                    if sum.len() > cap {
                        return None;
                    }
                }
                Some(sum)
            }
        }
    }
}

fn mark_negated(node: &parser::Node, under_not: bool, negated: &mut [bool]) {
    match node {
        parser::Node::Input { slot, .. } => {
            if under_not {
                negated[*slot] = true;
            }
        }
        parser::Node::Not { operand, .. } => mark_negated(operand, !under_not, negated),
        parser::Node::And { operands, .. } | parser::Node::Or { operands, .. } => {
            for operand in operands {
                mark_negated(operand, under_not, negated);
            }
        }
        parser::Node::Literal { .. } | parser::Node::Compare { .. } => {}
    }
}

fn pure_boolean(node: &parser::Node, types: &[bind::InputType]) -> bool {
    match node {
        parser::Node::Literal { value, .. } => matches!(value, Value::Bool(_)),
        parser::Node::Input { slot, .. } => types[*slot] == bind::InputType::Known(ValueType::Bool),
        parser::Node::Not { operand, .. } => pure_boolean(operand, types),
        parser::Node::And { operands, .. } | parser::Node::Or { operands, .. } => {
            operands.iter().all(|operand| pure_boolean(operand, types))
        }
        parser::Node::Compare { .. } => false,
    }
}

/// One of the three entry guards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guard {
    CanArm,
    CanTrigger,
    Invalidate,
}

impl Guard {
    /// The guard's authoring path.
    pub const fn field(self) -> &'static str {
        match self {
            Self::CanArm => "entry.can_arm",
            Self::CanTrigger => "entry.can_trigger",
            Self::Invalidate => "entry.invalidate",
        }
    }

    fn tag(self, error: EvalError) -> EvalError {
        EvalError::InGuard {
            guard: self,
            error: Box::new(error),
        }
    }
}

impl core::fmt::Display for Guard {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.field())
    }
}

/// The three guards of one `entry`, compiled against one context.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryPrograms {
    trigger_tf: Timeframe,
    can_arm: Program,
    can_trigger: Program,
    /// `None` exactly when the entry's invalidation guard is
    /// [`InvalidationGuard::Absent`].
    invalidate: Option<Program>,
}

impl EntryPrograms {
    /// Compiles `can_arm`, `can_trigger` and `invalidate`, in that order, then
    /// gives each input name one type across the three (module doc, "Types").
    /// The context must be for the entry's own trigger timeframe.
    pub fn compile(
        entry: &NormalizedEntry,
        ctx: &EvalContext<'_>,
    ) -> Result<EntryPrograms, EvalError> {
        if entry.trigger_tf != ctx.trigger_tf {
            return Err(EvalError::EntryMismatch {
                field: "entry.trigger_tf",
            });
        }
        let compile = |guard: Guard, expression: &str| {
            Program::compile(expression, ctx).map_err(|error| guard.tag(error))
        };
        let mut can_arm = compile(Guard::CanArm, &entry.can_arm)?;
        let mut can_trigger = compile(Guard::CanTrigger, &entry.can_trigger)?;
        let mut invalidate = match &entry.invalidate {
            InvalidationGuard::Absent => None,
            InvalidationGuard::Expression(expression) => {
                Some(compile(Guard::Invalidate, expression)?)
            }
        };
        let mut guards: Vec<(Guard, &mut Program)> = [
            (Guard::CanArm, &mut can_arm),
            (Guard::CanTrigger, &mut can_trigger),
        ]
        .into_iter()
        .chain(
            invalidate
                .as_mut()
                .map(|program| (Guard::Invalidate, program)),
        )
        .collect();
        bind::unify_entry(&mut guards)?;
        Ok(EntryPrograms {
            trigger_tf: entry.trigger_tf,
            can_arm,
            can_trigger,
            invalidate,
        })
    }

    pub fn can_arm(&self) -> &Program {
        &self.can_arm
    }

    pub fn can_trigger(&self) -> &Program {
        &self.can_trigger
    }

    /// `None` when the entry declares no invalidation guard.
    pub fn invalidate(&self) -> Option<&Program> {
        self.invalidate.as_ref()
    }

    /// Refuses an entry these programs were not compiled from.
    fn check(&self, entry: &NormalizedEntry) -> Result<(), EvalError> {
        let invalidate_matches = match (&self.invalidate, &entry.invalidate) {
            (None, InvalidationGuard::Absent) => true,
            (Some(program), InvalidationGuard::Expression(expression)) => {
                program.source == *expression
            }
            (None, InvalidationGuard::Expression(_)) | (Some(_), InvalidationGuard::Absent) => {
                false
            }
        };
        let field = if self.trigger_tf != entry.trigger_tf {
            "entry.trigger_tf"
        } else if self.can_arm.source != entry.can_arm {
            "entry.can_arm"
        } else if self.can_trigger.source != entry.can_trigger {
            "entry.can_trigger"
        } else if !invalidate_matches {
            "entry.invalidate"
        } else {
            return Ok(());
        };
        Err(EvalError::EntryMismatch { field })
    }
}

/// What one evaluation instant says about an entry (table in the module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryOutcome {
    Invalidated,
    Undecidable,
    Triggered,
    Armed,
    Inert,
}

/// The three verdicts and the outcome they classify to. Built only by
/// [`evaluate_entry`], so the outcome always agrees with the verdicts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryDecision {
    invalidate: Verdict,
    can_arm: Verdict,
    can_trigger: Verdict,
    outcome: EntryOutcome,
}

impl EntryDecision {
    /// `False` when the entry declares no invalidation guard.
    pub fn invalidate(&self) -> &Verdict {
        &self.invalidate
    }

    pub fn can_arm(&self) -> &Verdict {
        &self.can_arm
    }

    pub fn can_trigger(&self) -> &Verdict {
        &self.can_trigger
    }

    pub fn outcome(&self) -> EntryOutcome {
        self.outcome
    }

    /// Every reason of every undecidable verdict, sorted by input and
    /// deduplicated (one input read by two guards is one slot, so its reason is
    /// identical): the inputs a data wait names.
    pub fn undecidable_reasons(&self) -> Vec<UndecidableReason> {
        let mut reasons: Vec<UndecidableReason> =
            [&self.invalidate, &self.can_arm, &self.can_trigger]
                .into_iter()
                .filter_map(|verdict| match verdict {
                    Verdict::Undecidable(reasons) => Some(reasons.iter().cloned()),
                    Verdict::True | Verdict::False => None,
                })
                .flatten()
                .collect();
        reasons.sort_by(|left, right| left.input.cmp(&right.input));
        reasons.dedup();
        reasons
    }
}

/// Evaluates the three guards of `entry` on `input` and classifies them.
///
/// `programs` must have been compiled from this entry
/// ([`EvalError::EntryMismatch`] otherwise). A refusal from any guard refuses
/// the whole decision, tagged with its [`Guard`]; it is never read as a
/// verdict.
pub fn evaluate_entry(
    entry: &NormalizedEntry,
    programs: &EntryPrograms,
    input: &EvalInput,
) -> Result<EntryDecision, EvalError> {
    programs.check(entry)?;
    let invalidate = match &programs.invalidate {
        None => Verdict::False,
        Some(program) => program
            .evaluate(input)
            .map_err(|error| Guard::Invalidate.tag(error))?,
    };
    let can_arm = programs
        .can_arm
        .evaluate(input)
        .map_err(|error| Guard::CanArm.tag(error))?;
    let can_trigger = programs
        .can_trigger
        .evaluate(input)
        .map_err(|error| Guard::CanTrigger.tag(error))?;
    let outcome = classify(&invalidate, &can_arm, &can_trigger);
    Ok(EntryDecision {
        invalidate,
        can_arm,
        can_trigger,
        outcome,
    })
}

/// The 27-row table of the module doc, in closed form.
fn classify(invalidate: &Verdict, can_arm: &Verdict, can_trigger: &Verdict) -> EntryOutcome {
    match (invalidate, can_arm, can_trigger) {
        (Verdict::True, _, _) => EntryOutcome::Invalidated,
        (Verdict::False, Verdict::True, Verdict::True) => EntryOutcome::Triggered,
        (Verdict::False, Verdict::True, Verdict::False) => EntryOutcome::Armed,
        (Verdict::False, Verdict::False, _) => EntryOutcome::Inert,
        (Verdict::Undecidable(_), _, _)
        | (Verdict::False, Verdict::Undecidable(_), _)
        | (Verdict::False, Verdict::True, Verdict::Undecidable(_)) => EntryOutcome::Undecidable,
    }
}

/// A construct outside the closed grammar ([`EvalError::Unsupported`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Construct {
    /// No token at all.
    EmptyExpression,
    /// A byte that starts no token of the grammar.
    UnexpectedCharacter,
    /// A string literal without its closing quote.
    UnterminatedString,
    /// `2.`, `.5`, `1.2.3`.
    MalformedNumber,
    /// `1e5`, `1E+5`.
    Exponent,
    /// A letter or `_` glued to a number: `5bars`, `2.0x`, `1_000`.
    UnitSuffix,
    /// A number that does not fit `Fixed`.
    NumberOutOfRange,
    /// A leading `+` or `-`.
    Sign,
    /// `+ - * /` between operands.
    Arithmetic,
    /// A name followed by `(`.
    FunctionCall,
    /// The word `in` where an operator belongs.
    Membership,
    /// `?` or `:`.
    Conditional,
    /// A comparison right after a comparison.
    ComparisonChain,
    /// An operator, `)` or the end where an operand belongs.
    ExpectedOperand,
    /// An operand, `(` or `NOT` right after a complete operand.
    MissingOperator,
    /// A `(` never closed, or a `)` never opened.
    UnbalancedParenthesis,
    /// More than [`MAX_NESTING`] open parentheses and `NOT`s.
    NestingTooDeep,
}

impl Construct {
    /// Stable diagnostic code.
    pub const fn code(self) -> &'static str {
        match self {
            Self::EmptyExpression => "EMPTY_EXPRESSION",
            Self::UnexpectedCharacter => "UNEXPECTED_CHARACTER",
            Self::UnterminatedString => "UNTERMINATED_STRING",
            Self::MalformedNumber => "MALFORMED_NUMBER",
            Self::Exponent => "EXPONENT",
            Self::UnitSuffix => "UNIT_SUFFIX",
            Self::NumberOutOfRange => "NUMBER_OUT_OF_RANGE",
            Self::Sign => "SIGN",
            Self::Arithmetic => "ARITHMETIC",
            Self::FunctionCall => "FUNCTION_CALL",
            Self::Membership => "MEMBERSHIP",
            Self::Conditional => "CONDITIONAL",
            Self::ComparisonChain => "COMPARISON_CHAIN",
            Self::ExpectedOperand => "EXPECTED_OPERAND",
            Self::MissingOperator => "MISSING_OPERATOR",
            Self::UnbalancedParenthesis => "UNBALANCED_PARENTHESIS",
            Self::NestingTooDeep => "NESTING_TOO_DEEP",
        }
    }
}

impl core::fmt::Display for Construct {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// Why an identifier is [`EvalError::UndeclaredInput`] — the two refusals of
/// stage 4's `check_guards`, under one code here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UndeclaredCause {
    /// No registered capability or feature answers to the name.
    NoProducer,
    /// The name reads this capability, which the package does not declare.
    NotDeclared(CapabilityId),
    /// No name of the catalogue the program is compiled against answers to it (a
    /// judgment table's binder).
    NotInCatalog,
}

impl core::fmt::Display for UndeclaredCause {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::NoProducer => f.write_str("no registered capability or feature answers to it"),
            Self::NotInCatalog => f.write_str("no name of the catalogue answers to it"),
            Self::NotDeclared(capability) => {
                write!(
                    f,
                    "it reads {capability}, which the package does not declare"
                )
            }
        }
    }
}

/// Every refusal of the guard VM (codes and phases in the module doc).
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum EvalError {
    /// A construct outside the grammar.
    #[error("unsupported {what} at offset {offset}")]
    Unsupported { what: Construct, offset: usize },
    /// An identifier that binds to no capability the package declares.
    #[error("undeclared input `{identifier}` at offset {offset}: {cause}")]
    UndeclaredInput {
        identifier: String,
        offset: usize,
        cause: UndeclaredCause,
    },
    /// An operand whose type the construct cannot take, decided at compile time.
    #[error("type mismatch at offset {offset}: expected {expected}, found {found}")]
    TypeMismatch {
        offset: usize,
        expected: ValueType,
        found: ValueType,
    },
    /// Raising a number to the common scale of a comparison leaves `i64`.
    #[error("comparison at offset {offset} cannot raise its operands to scale {scale}: {reason}")]
    ScaleOverflow {
        offset: usize,
        scale: u8,
        reason: DomainError,
    },
    /// An input carries a value of another type than the program requires.
    #[error("input `{input}` carries {actual}; the program reads it as {expected}")]
    InputTypeMismatch {
        input: String,
        expected: ValueType,
        actual: ValueType,
    },
    /// An [`EvalInput`] name that is not an identifier of the grammar.
    #[error("input name `{name}` is not an identifier of the guard grammar")]
    InvalidInputName { name: String },
    /// An [`EvalInput`] or [`ColumnInput`] name supplied more than once.
    #[error("input `{name}` is supplied more than once")]
    DuplicateInput { name: String },
    /// A [`ColumnInput`] column that does not fit its subjects (module doc, "Binding and
    /// widths").
    #[error("column `{name}` does not fit the column input's subjects")]
    ColumnShape { name: String },
    /// A refusal inside one entry guard.
    #[error("{guard}: {error}")]
    InGuard { guard: Guard, error: Box<EvalError> },
    /// [`EntryPrograms`] used with, or compiled for, an entry they do not
    /// match; `field` is the first entry field that differs.
    #[error("entry programs do not match {field}")]
    EntryMismatch { field: &'static str },
}

impl EvalError {
    /// Stable diagnostic code, one per variant.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Unsupported { .. } => "UNSUPPORTED",
            Self::UndeclaredInput { .. } => "UNDECLARED_INPUT",
            Self::TypeMismatch { .. } => "TYPE_MISMATCH",
            Self::ScaleOverflow { .. } => "SCALE_OVERFLOW",
            Self::InputTypeMismatch { .. } => "INPUT_TYPE_MISMATCH",
            Self::InvalidInputName { .. } => "INVALID_INPUT_NAME",
            Self::DuplicateInput { .. } => "DUPLICATE_INPUT",
            Self::ColumnShape { .. } => "COLUMN_SHAPE",
            Self::InGuard { .. } => "IN_GUARD",
            Self::EntryMismatch { .. } => "ENTRY_MISMATCH",
        }
    }
}

fn unsupported(what: Construct, offset: usize) -> EvalError {
    EvalError::Unsupported { what, offset }
}
