//! Kleene evaluation of a typed program.

use std::collections::BTreeMap;

use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;

use super::EvalError;
use super::bind::InputType;
use super::kleene::Kleene;
use super::lexer::CompareOp;
use super::parser::Node;
use super::value::{
    Column, ColumnInput, EvalInput, InputSlot, QualityOrMissing, UndecidableReason, Value,
    ValueType, Verdict,
};

/// Why each undecidable input is so, keyed — and therefore sorted — by name.
type Reasons = BTreeMap<String, QualityOrMissing>;

/// Checks every value an input carries against the type the program fixed for
/// it, before anything is evaluated. Quality exempts nothing: a mistyped datum
/// is a broken contract, not missing data. Inputs are visited in sorted order,
/// so the first input of a [`InputType::SameAs`] class to carry a value sets
/// the class's type.
pub(super) fn check_types(
    inputs: &[String],
    types: &[InputType],
    input: &EvalInput,
) -> Result<(), EvalError> {
    check_input_types(inputs, types, |name| {
        input
            .get(name)
            .and_then(|slot| slot.value.as_ref())
            .map(Value::value_type)
    })
}

/// [`check_types`] for a column evaluation: each column against its input's type.
pub(super) fn check_column_types(
    inputs: &[String],
    types: &[InputType],
    input: &ColumnInput,
) -> Result<(), EvalError> {
    check_input_types(inputs, types, |name| {
        input.get(name).map(Column::value_type)
    })
}

/// The one type check of both widths: `type_of` says what an input carries, if anything.
fn check_input_types(
    inputs: &[String],
    types: &[InputType],
    type_of: impl Fn(&str) -> Option<ValueType>,
) -> Result<(), EvalError> {
    let mut classes: BTreeMap<usize, ValueType> = BTreeMap::new();
    for (name, ty) in inputs.iter().zip(types) {
        let Some(actual) = type_of(name) else {
            continue;
        };
        let expected = match *ty {
            InputType::Known(expected) => expected,
            InputType::SameAs(class) => *classes.entry(class).or_insert(actual),
        };
        if expected != actual {
            return Err(EvalError::InputTypeMismatch {
                input: name.clone(),
                expected,
                actual,
            });
        }
    }
    Ok(())
}

/// Evaluates `root` on `input` and states the result as a [`Verdict`].
pub(super) fn verdict(
    root: &Node,
    inputs: &[String],
    input: &EvalInput,
) -> Result<Verdict, EvalError> {
    let evaluator = Evaluator { inputs, input };
    Ok(match evaluator.truth(root)? {
        Truth::True => Verdict::True,
        Truth::False => Verdict::False,
        Truth::Unknown(reasons) => Verdict::Undecidable(
            reasons
                .into_iter()
                .map(|(input, quality_or_missing)| UndecidableReason {
                    input,
                    quality_or_missing,
                })
                .collect(),
        ),
    })
}

enum Truth {
    True,
    False,
    Unknown(Reasons),
}

impl Truth {
    fn of(value: bool) -> Truth {
        if value { Truth::True } else { Truth::False }
    }

    /// The one-lane Kleene bits of this truth.
    fn bits(&self) -> Kleene<bool> {
        match self {
            Truth::True => Kleene::all_true(),
            Truth::False => Kleene::all_false(),
            Truth::Unknown(_) => Kleene::all_unknown(),
        }
    }
}

/// A comparison operand: a value, or the reasons it is undecidable.
enum Operand<'a> {
    Known(Scalar<'a>),
    Unknown(Reasons),
}

#[derive(Clone, Copy)]
enum Scalar<'a> {
    Bool(bool),
    Number(Fixed),
    Code(&'a str),
}

impl<'a> Scalar<'a> {
    fn of(value: &'a Value) -> Scalar<'a> {
        match value {
            Value::Bool(value) => Scalar::Bool(*value),
            Value::Number(value) => Scalar::Number(*value),
            Value::Code(value) => Scalar::Code(value),
        }
    }

    fn value_type(self) -> ValueType {
        match self {
            Scalar::Bool(_) => ValueType::Bool,
            Scalar::Number(_) => ValueType::Number,
            Scalar::Code(_) => ValueType::Code,
        }
    }
}

/// `AND` or `OR`.
#[derive(Clone, Copy)]
enum Connective {
    And,
    Or,
}

impl Connective {
    /// What folding no operand gives: `AND` true, `OR` false.
    fn identity<B: super::kleene::Bits>(self) -> Kleene<B> {
        match self {
            Connective::And => Kleene::all_true(),
            Connective::Or => Kleene::all_false(),
        }
    }

    /// One more operand folded in.
    fn fold<B: super::kleene::Bits>(self, folded: Kleene<B>, operand: Kleene<B>) -> Kleene<B> {
        match self {
            Connective::And => folded.and(operand),
            Connective::Or => folded.or(operand),
        }
    }
}

struct Evaluator<'a> {
    inputs: &'a [String],
    input: &'a EvalInput,
}

impl<'a> Evaluator<'a> {
    fn truth(&self, node: &'a Node) -> Result<Truth, EvalError> {
        match node {
            Node::Not { operand, .. } => Ok(match self.truth(operand)? {
                Truth::True => Truth::False,
                Truth::False => Truth::True,
                unknown @ Truth::Unknown(_) => unknown,
            }),
            Node::And { operands, .. } => self.connect(Connective::And, operands),
            Node::Or { operands, .. } => self.connect(Connective::Or, operands),
            Node::Compare {
                op,
                op_offset,
                left,
                right,
                ..
            } => self.compare(*op, *op_offset, left, right),
            Node::Literal { .. } | Node::Input { .. } => match self.operand(node)? {
                Operand::Known(Scalar::Bool(value)) => Ok(Truth::of(value)),
                Operand::Known(other) => Err(self.not_bool(node, other)),
                Operand::Unknown(reasons) => Ok(Truth::Unknown(reasons)),
            },
        }
    }

    /// Kleene `AND` / `OR` over every operand, through the one truth table
    /// ([`Kleene`]). None is skipped, so an error in any operand is an error
    /// whatever the operand order. An undecided result carries the reasons of
    /// every undecidable operand.
    fn connect(&self, connective: Connective, operands: &'a [Node]) -> Result<Truth, EvalError> {
        let mut folded = connective.identity::<bool>();
        let mut unknown = Reasons::new();
        for operand in operands {
            let truth = self.truth(operand)?;
            folded = connective.fold(folded, truth.bits());
            if let Truth::Unknown(reasons) = truth {
                unknown.extend(reasons);
            }
        }
        Ok(match folded.decided() {
            Some(value) => Truth::of(value),
            None => Truth::Unknown(unknown),
        })
    }

    fn operand(&self, node: &'a Node) -> Result<Operand<'a>, EvalError> {
        Ok(match node {
            Node::Literal { value, .. } => Operand::Known(Scalar::of(value)),
            Node::Input { slot, .. } => self.read(*slot),
            _ => match self.truth(node)? {
                Truth::True => Operand::Known(Scalar::Bool(true)),
                Truth::False => Operand::Known(Scalar::Bool(false)),
                Truth::Unknown(reasons) => Operand::Unknown(reasons),
            },
        })
    }

    /// An input decides only with a value of quality `HEALTHY`.
    fn read(&self, slot: usize) -> Operand<'a> {
        let name = &self.inputs[slot];
        let cause = match self.input.get(name) {
            None => QualityOrMissing::NotSupplied,
            Some(InputSlot {
                value: None,
                quality,
            }) => QualityOrMissing::NoValue(*quality),
            Some(InputSlot {
                value: Some(value),
                quality: Quality::Healthy,
            }) => return Operand::Known(Scalar::of(value)),
            Some(InputSlot {
                value: Some(_),
                quality,
            }) => QualityOrMissing::Unhealthy(*quality),
        };
        Operand::Unknown(Reasons::from([(name.clone(), cause)]))
    }

    fn compare(
        &self,
        op: CompareOp,
        op_offset: usize,
        left: &'a Node,
        right: &'a Node,
    ) -> Result<Truth, EvalError> {
        let (left, right) = match (self.operand(left)?, self.operand(right)?) {
            (Operand::Known(left), Operand::Known(right)) => (left, right),
            (Operand::Unknown(mut reasons), Operand::Unknown(more)) => {
                reasons.extend(more);
                return Ok(Truth::Unknown(reasons));
            }
            (Operand::Unknown(reasons), Operand::Known(_))
            | (Operand::Known(_), Operand::Unknown(reasons)) => return Ok(Truth::Unknown(reasons)),
        };
        Ok(Truth::of(compare_known(op, op_offset, left, right)?))
    }

    /// A non-boolean where a boolean is required. Unreachable once the program
    /// is typed and `check_types` has run; refused rather than read as false.
    fn not_bool(&self, node: &Node, found: Scalar<'_>) -> EvalError {
        match node {
            Node::Input { slot, .. } => EvalError::InputTypeMismatch {
                input: self.inputs[*slot].clone(),
                expected: ValueType::Bool,
                actual: found.value_type(),
            },
            _ => EvalError::TypeMismatch {
                offset: node.offset(),
                expected: ValueType::Bool,
                found: found.value_type(),
            },
        }
    }
}

/// The one comparison both widths make, of two known operands. Two numbers
/// compare as integers on the larger of their scales; codes and booleans only
/// with `==` / `!=`.
fn compare_known(
    op: CompareOp,
    op_offset: usize,
    left: Scalar<'_>,
    right: Scalar<'_>,
) -> Result<bool, EvalError> {
    let ordering = match (left, right) {
        (Scalar::Number(left), Scalar::Number(right)) => {
            let scale = left.scale().max(right.scale());
            let left = rescale(left, scale, op_offset)?;
            let right = rescale(right, scale, op_offset)?;
            left.raw().cmp(&right.raw())
        }
        (Scalar::Code(left), Scalar::Code(right)) if !op.is_ordering() => left.cmp(right),
        (Scalar::Bool(left), Scalar::Bool(right)) if !op.is_ordering() => left.cmp(&right),
        // Unreachable once the program is typed and the inputs type-checked;
        // refused rather than guessed.
        (left, right) => {
            let (expected, found) = if !op.is_ordering() {
                (left.value_type(), right.value_type())
            } else if left.value_type() == ValueType::Number {
                (ValueType::Number, right.value_type())
            } else {
                (ValueType::Number, left.value_type())
            };
            return Err(EvalError::TypeMismatch {
                offset: op_offset,
                expected,
                found,
            });
        }
    };
    Ok(op.holds(ordering))
}

// ── columns ─────────────────────────────────────────────────────────────────

/// Evaluates `root` over `input`'s subjects: one Kleene lane each, 64 a word,
/// through the same truth table and comparison as [`verdict`]. The lanes past
/// the last subject are clear.
pub(super) fn columns(
    root: &Node,
    inputs: &[String],
    input: &ColumnInput,
) -> Result<Vec<Kleene<u64>>, EvalError> {
    let evaluator = ColumnEvaluator { inputs, input };
    let mut lanes = evaluator.truth(root)?;
    let tail = input.tail_mask();
    if let Some(last) = lanes.last_mut() {
        last.t &= tail;
        last.f &= tail;
    }
    Ok(lanes)
}

/// A comparison operand over the subjects.
enum Cells<'a> {
    Constant(Scalar<'a>),
    Column(Option<&'a Column>),
    Truth(Vec<Kleene<u64>>),
}

impl Cells<'_> {
    /// Subject `subject`'s value, or `None` when it is undecidable.
    fn cell(&self, subject: usize) -> Option<Scalar<'_>> {
        match self {
            Cells::Constant(scalar) => Some(*scalar),
            Cells::Column(None) => None,
            Cells::Column(Some(Column::Bool(lanes))) | Cells::Truth(lanes) => {
                Kleene::lane(lanes, subject).map(Scalar::Bool)
            }
            Cells::Column(Some(Column::Number(values))) => {
                values.get(subject).copied().flatten().map(Scalar::Number)
            }
            Cells::Column(Some(Column::Code(values))) => values
                .get(subject)
                .and_then(|value| value.as_deref())
                .map(Scalar::Code),
        }
    }
}

struct ColumnEvaluator<'a> {
    inputs: &'a [String],
    input: &'a ColumnInput,
}

impl<'a> ColumnEvaluator<'a> {
    fn constant(&self, value: Kleene<u64>) -> Vec<Kleene<u64>> {
        vec![value; self.input.words()]
    }

    fn truth(&self, node: &'a Node) -> Result<Vec<Kleene<u64>>, EvalError> {
        match node {
            Node::Not { operand, .. } => Ok(self
                .truth(operand)?
                .into_iter()
                .map(Kleene::negate)
                .collect()),
            Node::And { operands, .. } => self.connect(Connective::And, operands),
            Node::Or { operands, .. } => self.connect(Connective::Or, operands),
            Node::Compare {
                op,
                op_offset,
                left,
                right,
                ..
            } => self.compare(*op, *op_offset, left, right),
            Node::Literal {
                value: Value::Bool(value),
                ..
            } => Ok(self.constant(if *value {
                Kleene::all_true()
            } else {
                Kleene::all_false()
            })),
            Node::Literal { value, .. } => Err(EvalError::TypeMismatch {
                offset: node.offset(),
                expected: ValueType::Bool,
                found: value.value_type(),
            }),
            Node::Input { slot, .. } => match self.input.get(&self.inputs[*slot]) {
                None => Ok(self.constant(Kleene::all_unknown())),
                Some(Column::Bool(lanes)) => Ok(lanes.clone()),
                Some(other) => Err(EvalError::InputTypeMismatch {
                    input: self.inputs[*slot].clone(),
                    expected: ValueType::Bool,
                    actual: other.value_type(),
                }),
            },
        }
    }

    /// Every operand folded word by word through the one truth table.
    fn connect(
        &self,
        connective: Connective,
        operands: &'a [Node],
    ) -> Result<Vec<Kleene<u64>>, EvalError> {
        let mut folded = self.constant(connective.identity::<u64>());
        for operand in operands {
            let lanes = self.truth(operand)?;
            for (word, lane) in folded.iter_mut().zip(lanes) {
                *word = connective.fold(*word, lane);
            }
        }
        Ok(folded)
    }

    fn cells(&self, node: &'a Node) -> Result<Cells<'a>, EvalError> {
        Ok(match node {
            Node::Literal { value, .. } => Cells::Constant(Scalar::of(value)),
            Node::Input { slot, .. } => Cells::Column(self.input.get(&self.inputs[*slot])),
            _ => Cells::Truth(self.truth(node)?),
        })
    }

    /// Each subject whose two operands are known compares through [`compare_known`]; a
    /// subject with an undecidable operand stays undecidable.
    fn compare(
        &self,
        op: CompareOp,
        op_offset: usize,
        left: &'a Node,
        right: &'a Node,
    ) -> Result<Vec<Kleene<u64>>, EvalError> {
        let left = self.cells(left)?;
        let right = self.cells(right)?;
        let mut lanes = self.constant(Kleene::all_unknown());
        for subject in 0..self.input.subjects() {
            if let (Some(left), Some(right)) = (left.cell(subject), right.cell(subject)) {
                let bit = 1u64 << (subject % 64);
                let word = &mut lanes[subject / 64];
                match compare_known(op, op_offset, left, right) {
                    Ok(true) => word.t |= bit,
                    Ok(false) => word.f |= bit,
                    // A pair no common scale holds leaves this subject alone undecidable: one
                    // subject's overflow never refuses the others (module doc, "Binding and
                    // widths").
                    Err(EvalError::ScaleOverflow { .. }) => {}
                    Err(other) => return Err(other),
                }
            }
        }
        Ok(lanes)
    }
}

/// Raises `value` to `scale` (never lowers it: `scale` is the larger of the two
/// operands' scales). Leaving `i64` is [`EvalError::ScaleOverflow`].
fn rescale(value: Fixed, scale: u8, offset: usize) -> Result<Fixed, EvalError> {
    value
        .normalize_to(scale)
        .map_err(|reason| EvalError::ScaleOverflow {
            offset,
            scale,
            reason,
        })
}
