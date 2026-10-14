//! Values, inputs and verdicts of the guard VM.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;

use super::EvalError;
use super::kleene::Kleene;
use crate::registry::inputs;

/// The three value types of the guard grammar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ValueType {
    /// `TRUE` / `FALSE`, and the result of every comparison and connective.
    Bool,
    /// A [`Fixed`] decimal.
    Number,
    /// A string literal, or a categorical input.
    Code,
}

impl ValueType {
    /// Stable diagnostic spelling.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Bool => "BOOL",
            Self::Number => "NUMBER",
            Self::Code => "CODE",
        }
    }
}

impl core::fmt::Display for ValueType {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// A literal, or the value an input slot carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Bool(bool),
    /// Compared with another number on the larger of the two scales, as an
    /// integer; never converted to `f64`.
    Number(Fixed),
    Code(String),
}

impl Value {
    /// The type of this value.
    pub fn value_type(&self) -> ValueType {
        match self {
            Self::Bool(_) => ValueType::Bool,
            Self::Number(_) => ValueType::Number,
            Self::Code(_) => ValueType::Code,
        }
    }
}

/// One input as the runtime observed it at decision time.
///
/// Every combination is accepted and none is repaired: a slot without a value,
/// or with a quality other than [`Quality::Healthy`], makes each atom that
/// reads it undecidable ([`QualityOrMissing`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputSlot {
    pub value: Option<Value>,
    pub quality: Quality,
}

/// The inputs of one evaluation, keyed by identifier.
///
/// [`EvalInput::new`] refuses a name that is not an identifier of the grammar
/// and a name supplied twice. The slots live in a `BTreeMap`, so the order they
/// were supplied in cannot reach a verdict. A slot no program reads is allowed:
/// one input serves all three guards of an entry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EvalInput {
    slots: BTreeMap<String, InputSlot>,
}

impl EvalInput {
    /// Builds the input from `(identifier, slot)` pairs.
    pub fn new<I, S>(slots: I) -> Result<EvalInput, EvalError>
    where
        I: IntoIterator<Item = (S, InputSlot)>,
        S: Into<String>,
    {
        let mut map = BTreeMap::new();
        for (name, slot) in slots {
            let name = name.into();
            if !is_identifier(&name) {
                return Err(EvalError::InvalidInputName { name });
            }
            match map.entry(name) {
                Entry::Vacant(vacant) => {
                    vacant.insert(slot);
                }
                Entry::Occupied(occupied) => {
                    return Err(EvalError::DuplicateInput {
                        name: occupied.key().clone(),
                    });
                }
            }
        }
        Ok(EvalInput { slots: map })
    }

    /// The slot supplied for `name`, if any.
    pub fn get(&self, name: &str) -> Option<&InputSlot> {
        self.slots.get(name)
    }
}

/// `[A-Za-z_][A-Za-z0-9_]*` and not a reserved word: exactly what the lexer
/// reads as an identifier.
fn is_identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    let head = bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_');
    head && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        && !inputs::is_reserved(name)
}

/// One input's values over the subjects of a column evaluation
/// ([`super::Program::evaluate_columns`]). There is no quality: a producer that cannot vouch
/// for a subject's value leaves it undecidable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Column {
    /// Kleene truths, 64 subjects a word: subject `i` is bit `i % 64` of word `i / 64`; a
    /// subject whose two bits are clear is undecidable.
    Bool(Vec<Kleene<u64>>),
    /// One number per subject; `None` is undecidable.
    Number(Vec<Option<Fixed>>),
    /// One code per subject; `None` is undecidable.
    Code(Vec<Option<String>>),
}

impl Column {
    /// The type the column carries.
    pub fn value_type(&self) -> ValueType {
        match self {
            Self::Bool(_) => ValueType::Bool,
            Self::Number(_) => ValueType::Number,
            Self::Code(_) => ValueType::Code,
        }
    }
}

/// The inputs of one column evaluation: `subjects` subjects and one [`Column`] per
/// identifier, keyed — and therefore ordered — by identifier.
///
/// [`ColumnInput::new`] refuses a name that is not an identifier of the grammar, a name
/// supplied twice ([`EvalError::DuplicateInput`]) and a column that does not fit the subjects
/// ([`EvalError::ColumnShape`]): a value column of another length, a truth column of another
/// word count, a subject both true and false, or a bit set past the last subject.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ColumnInput {
    subjects: usize,
    columns: BTreeMap<String, Column>,
}

impl ColumnInput {
    /// Builds the input of `subjects` subjects from `(identifier, column)` pairs.
    pub fn new<I, S>(subjects: usize, columns: I) -> Result<ColumnInput, EvalError>
    where
        I: IntoIterator<Item = (S, Column)>,
        S: Into<String>,
    {
        let words = subjects.div_ceil(64);
        let tail = tail_mask(subjects);
        let mut map = BTreeMap::new();
        for (name, column) in columns {
            let name = name.into();
            if !is_identifier(&name) {
                return Err(EvalError::InvalidInputName { name });
            }
            let fits = match &column {
                Column::Bool(lanes) => {
                    lanes.len() == words
                        && lanes.iter().all(|lane| lane.t & lane.f == 0)
                        && lanes
                            .last()
                            .is_none_or(|last| (last.t | last.f) & !tail == 0)
                }
                Column::Number(values) => values.len() == subjects,
                Column::Code(values) => values.len() == subjects,
            };
            if !fits {
                return Err(EvalError::ColumnShape { name });
            }
            match map.entry(name) {
                Entry::Vacant(vacant) => {
                    vacant.insert(column);
                }
                Entry::Occupied(occupied) => {
                    return Err(EvalError::DuplicateInput {
                        name: occupied.key().clone(),
                    });
                }
            }
        }
        Ok(ColumnInput {
            subjects,
            columns: map,
        })
    }

    /// The number of subjects.
    pub fn subjects(&self) -> usize {
        self.subjects
    }

    /// The words a truth column of these subjects has.
    pub fn words(&self) -> usize {
        self.subjects.div_ceil(64)
    }

    /// The column supplied for `name`, if any.
    pub fn get(&self, name: &str) -> Option<&Column> {
        self.columns.get(name)
    }

    /// The bits of the last word that belong to a subject.
    pub(super) fn tail_mask(&self) -> u64 {
        tail_mask(self.subjects)
    }
}

/// The bits of the last word of `subjects` subjects that belong to one.
fn tail_mask(subjects: usize) -> u64 {
    match subjects % 64 {
        0 => u64::MAX,
        rest => (1u64 << rest) - 1,
    }
}

/// Three-valued result of one guard.
///
/// There is deliberately no conversion to `bool`: an undecidable guard is not a
/// false one (`STRATEGY.md` §5-1 "NA(데이터 부재) = 절대 PASS 아님"), so a
/// caller has to say what it does with each of the three.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    True,
    False,
    /// The inputs that left the guard undecided: one reason per input, sorted
    /// by identifier. Never empty when produced by this module.
    Undecidable(Vec<UndecidableReason>),
}

/// Why one input could not decide the atoms that read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndecidableReason {
    pub input: String,
    pub quality_or_missing: QualityOrMissing,
}

/// The state of an input slot that leaves its atoms undecidable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QualityOrMissing {
    /// The [`EvalInput`] has no slot for the input.
    NotSupplied,
    /// The slot carries no value; the quality it was reported with.
    NoValue(Quality),
    /// The slot carries a value whose quality is not [`Quality::Healthy`].
    Unhealthy(Quality),
}
