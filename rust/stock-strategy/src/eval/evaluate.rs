//! Kleene evaluation of a typed program.

use std::collections::BTreeMap;

use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;

use super::EvalError;
use super::bind::InputType;
use super::lexer::CompareOp;
use super::parser::Node;
use super::value::{
    EvalInput, InputSlot, QualityOrMissing, UndecidableReason, Value, ValueType, Verdict,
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
    let mut classes: BTreeMap<usize, ValueType> = BTreeMap::new();
    for (name, ty) in inputs.iter().zip(types) {
        let Some(value) = input.get(name).and_then(|slot| slot.value.as_ref()) else {
            continue;
        };
        let actual = value.value_type();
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

/// Which truth value decides a connective on its own: a false operand decides
/// `AND`, a true one decides `OR`.
#[derive(Clone, Copy)]
enum Connective {
    And,
    Or,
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

    /// Kleene `AND` / `OR` over every operand. None is skipped, so an error in
    /// any operand is an error whatever the operand order.
    fn connect(&self, connective: Connective, operands: &'a [Node]) -> Result<Truth, EvalError> {
        let deciding = matches!(connective, Connective::Or);
        let mut decided = false;
        let mut unknown: Option<Reasons> = None;
        for operand in operands {
            match self.truth(operand)? {
                Truth::True => decided |= deciding,
                Truth::False => decided |= !deciding,
                Truth::Unknown(reasons) => unknown.get_or_insert_with(Reasons::new).extend(reasons),
            }
        }
        Ok(match (decided, unknown) {
            (true, _) => Truth::of(deciding),
            (false, Some(reasons)) => Truth::Unknown(reasons),
            (false, None) => Truth::of(!deciding),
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
        let ordering = match (left, right) {
            (Scalar::Number(left), Scalar::Number(right)) => {
                let scale = left.scale().max(right.scale());
                let left = rescale(left, scale, op_offset)?;
                let right = rescale(right, scale, op_offset)?;
                left.raw().cmp(&right.raw())
            }
            (Scalar::Code(left), Scalar::Code(right)) if !op.is_ordering() => left.cmp(right),
            (Scalar::Bool(left), Scalar::Bool(right)) if !op.is_ordering() => left.cmp(&right),
            // Unreachable once the program is typed and `check_types` has run;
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
        Ok(Truth::of(op.holds(ordering)))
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
