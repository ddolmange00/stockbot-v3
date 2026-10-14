//! The host's way to a [`MatrixInput`] (design §12-1 D): one column at a time, each cell a
//! value or the cause it is undecidable, so no column can be written without saying why a
//! cell is blank. The feature layer's columns (`stock_features::FeatureLayer::subject_columns`)
//! come in whole, with their causes.
//!
//! A cause is a code of the reason registry's input-state family (`INPUT_MISSING{input=…}`,
//! `INPUT_STALE{input=…,as_of=…}` …, `stock-reasons` `feature.toml`): the args the registry
//! row declares, `{k=v,…}` after the code.

use std::collections::BTreeMap;

use stock_domain::numeric::Fixed;
use stock_strategy::eval::{Column, ColumnInput, Kleene};

use crate::error::JudgeError;
use crate::matrix::MatrixInput;

/// One cell: its value, or why it is undecidable.
pub type Cell<T> = Result<T, String>;

/// A [`MatrixInput`] being built (module doc).
#[derive(Clone, Debug)]
pub struct MatrixInputBuilder {
    subjects: usize,
    columns: Vec<(String, Column)>,
    causes: BTreeMap<(String, usize), String>,
}

impl MatrixInputBuilder {
    /// A builder for `subjects` subjects.
    pub fn new(subjects: usize) -> MatrixInputBuilder {
        MatrixInputBuilder {
            subjects,
            columns: Vec::new(),
            causes: BTreeMap::new(),
        }
    }

    /// The number of subjects.
    pub fn subjects(&self) -> usize {
        self.subjects
    }

    /// A truth column: `cells[i]` is subject `i`'s.
    pub fn truths(
        &mut self,
        name: &str,
        cells: impl IntoIterator<Item = Cell<bool>>,
    ) -> Result<(), JudgeError> {
        let mut words = vec![Kleene::<u64>::all_unknown(); self.subjects.div_ceil(64)];
        let mut blanks = Vec::new();
        let mut count = 0usize;
        for (subject, cell) in cells.into_iter().enumerate() {
            count += 1;
            if subject >= self.subjects {
                continue;
            }
            let bit = 1u64 << (subject % 64);
            match cell {
                Ok(true) => words[subject / 64].t |= bit,
                Ok(false) => words[subject / 64].f |= bit,
                Err(cause) => blanks.push((subject, cause)),
            }
        }
        self.push(name, count, Column::Bool(words), blanks)
    }

    /// A number column.
    pub fn numbers(
        &mut self,
        name: &str,
        cells: impl IntoIterator<Item = Cell<Fixed>>,
    ) -> Result<(), JudgeError> {
        let (values, blanks) = split(cells);
        let count = values.len();
        self.push(name, count, Column::Number(values), blanks)
    }

    /// A code column.
    pub fn codes(
        &mut self,
        name: &str,
        cells: impl IntoIterator<Item = Cell<String>>,
    ) -> Result<(), JudgeError> {
        let (values, blanks) = split(cells);
        let count = values.len();
        self.push(name, count, Column::Code(values), blanks)
    }

    /// The feature layer's columns over the same subjects, with its causes.
    pub fn supplied(
        &mut self,
        columns: Vec<(String, Column)>,
        causes: BTreeMap<(String, usize), String>,
    ) -> Result<(), JudgeError> {
        for (name, column) in columns {
            if self.columns.iter().any(|(held, _)| *held == name) {
                return Err(JudgeError::Matrix(format!("`{name}` is supplied twice")));
            }
            self.columns.push((name, column));
        }
        self.causes.extend(causes);
        Ok(())
    }

    /// The input; a column that does not fit the subjects refuses (the guard language's
    /// `COLUMN_SHAPE`).
    pub fn build(self) -> Result<MatrixInput, JudgeError> {
        let columns = ColumnInput::new(self.subjects, self.columns)?;
        Ok(MatrixInput {
            columns,
            causes: self.causes,
        })
    }

    fn push(
        &mut self,
        name: &str,
        count: usize,
        column: Column,
        blanks: Vec<(usize, String)>,
    ) -> Result<(), JudgeError> {
        if count != self.subjects {
            return Err(JudgeError::Matrix(format!(
                "`{name}` has {count} cells for {} subjects",
                self.subjects
            )));
        }
        if self.columns.iter().any(|(held, _)| held == name) {
            return Err(JudgeError::Matrix(format!("`{name}` is supplied twice")));
        }
        self.columns.push((name.to_owned(), column));
        for (subject, cause) in blanks {
            self.causes.insert((name.to_owned(), subject), cause);
        }
        Ok(())
    }
}

/// The values of `cells`, and the cause of each blank one by subject.
fn split<T>(cells: impl IntoIterator<Item = Cell<T>>) -> (Vec<Option<T>>, Vec<(usize, String)>) {
    let mut values = Vec::new();
    let mut blanks = Vec::new();
    for (subject, cell) in cells.into_iter().enumerate() {
        match cell {
            Ok(value) => values.push(Some(value)),
            Err(cause) => {
                values.push(None);
                blanks.push((subject, cause));
            }
        }
    }
    (values, blanks)
}

/// A cause of the input-state family in the registry's one text form (`ReasonRef`'s,
/// `CODE{name=value,...}`), the form the feature layer writes and the desk reads back.
fn input_cause(code: &str, args: &[(&str, serde_json::Value)]) -> String {
    let reason = stock_reasons::Owner::from_id("feature")
        .and_then(|owner| stock_reasons::Reason::parse(owner, code));
    match reason {
        Some(reason) => stock_reasons::ReasonRef {
            reason,
            args: args
                .iter()
                .map(|(name, value)| ((*name).to_owned(), value.clone()))
                .collect(),
        }
        .to_string(),
        None => code.to_owned(),
    }
}

/// `INPUT_MISSING{input=<input>}`: the producer ran and the value is not there.
pub fn input_missing(input: &str) -> String {
    input_cause("INPUT_MISSING", &[("input", input.into())])
}

/// `INPUT_NOT_PRODUCED{input=<input>}`: nothing produced the value yet.
pub fn input_not_produced(input: &str) -> String {
    input_cause("INPUT_NOT_PRODUCED", &[("input", input.into())])
}

/// `INPUT_STALE{input=<input>,as_of=<ns>}`: the value is older than its limit.
pub fn input_stale(input: &str, as_of_ns: i64) -> String {
    input_cause(
        "INPUT_STALE",
        &[("input", input.into()), ("as_of", as_of_ns.into())],
    )
}

/// `INPUT_UNSUPPORTED{input=<input>}`: the value is of a kind the reader does not take.
pub fn input_unsupported(input: &str) -> String {
    input_cause("INPUT_UNSUPPORTED", &[("input", input.into())])
}
