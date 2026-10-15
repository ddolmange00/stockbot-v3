//! Why a catalogue, a table or a tick's evaluation is refused. A table refused at load is
//! refused whole — there is no partial table and no fallback to an earlier one.

use stock_strategy::eval::EvalError;
use thiserror::Error;

/// A refusal, with a stable code ([`JudgeError::code`]).
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum JudgeError {
    /// The table document does not parse into the table schema.
    #[error("table document: {0}")]
    Document(String),
    /// The table names another machine than the one it is loaded for.
    #[error("the table is for machine `{found}`, not `{expected}`")]
    MachineMismatch {
        /// The machine it is loaded for.
        expected: &'static str,
        /// The machine the document names.
        found: String,
    },
    /// A refusal inside one row.
    #[error("row `{row}`: {error}")]
    InRow {
        /// The row's id.
        row: String,
        /// The refusal.
        error: Box<JudgeError>,
    },
    /// A refusal inside one predicate of the catalogue.
    #[error("predicate `{predicate}`: {error}")]
    InPredicate {
        /// The predicate's name.
        predicate: String,
        /// The refusal.
        error: Box<JudgeError>,
    },
    /// The guard language's own refusal (`UNSUPPORTED`, `UNDECLARED_INPUT`, `TYPE_MISMATCH` …).
    #[error(transparent)]
    Eval(EvalError),
    /// A row condition with a comparison, a non-boolean literal or a non-boolean input.
    #[error("the condition is not boolean over predicate names")]
    RowNotBoolean,
    /// A row condition whose disjunctive normal form exceeds the cap
    /// ([`crate::table::MAX_ROW_BRANCHES`]): the display could not list what it waits for.
    #[error("the condition has more than {cap} branches in normal form")]
    RowBranches {
        /// The cap.
        cap: usize,
    },
    /// One name in two of the catalogue's lists (one namespace).
    #[error("`{name}` is named twice in the catalogue")]
    NameCollision {
        /// The name.
        name: String,
    },
    /// A predicate a row reads reads a parameter the table does not declare.
    #[error("parameter `{name}` is not declared by the table")]
    ParamUndeclared {
        /// The parameter.
        name: String,
    },
    /// A reason code the code catalogue does not hold.
    #[error("reason code `{code}` of `{owner}` is not registered")]
    CodeUnregistered {
        /// The owning machine family.
        owner: String,
        /// The code.
        code: String,
    },
    /// A state name the machine does not have.
    #[error("machine `{machine}` has no state `{name}`")]
    UnknownState {
        /// The machine.
        machine: &'static str,
        /// The name.
        name: String,
    },
    /// A row event the table header does not declare.
    #[error("event `{name}` is not declared by the table")]
    UnknownEvent {
        /// The event.
        name: String,
    },
    /// An action the vocabulary does not have, or with arguments it does not take.
    #[error("action `{text}`: {why}")]
    Action {
        /// The action as written.
        text: String,
        /// Why it is refused.
        why: &'static str,
    },
    /// A level function the catalogue does not provide.
    #[error("level function `{name}` is not provided")]
    LevelUnprovided {
        /// The name.
        name: String,
    },
    /// Two rows with one id.
    #[error("row id `{row}` repeats")]
    DuplicateRow {
        /// The id.
        row: String,
    },
    /// A table whose last row is not the default row.
    #[error("the last row is not the default row (any state, any event, TRUE, no change)")]
    NoDefaultRow,
    /// A table property (design §9) does not hold.
    #[error("property {number}: {detail}")]
    Property {
        /// The property's number in design §9.
        number: u8,
        /// What breaks it.
        detail: String,
    },
    /// The tick's inputs do not fit the atom matrix.
    #[error("atom matrix: {0}")]
    Matrix(String),
}

impl JudgeError {
    /// Stable code; a guard-language refusal keeps its own.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Document(_) => "TABLE_DOCUMENT",
            Self::MachineMismatch { .. } => "MACHINE_MISMATCH",
            Self::InRow { .. } => "IN_ROW",
            Self::InPredicate { .. } => "IN_PREDICATE",
            Self::Eval(error) => error.code(),
            Self::RowNotBoolean => "ROW_NOT_BOOLEAN",
            Self::RowBranches { .. } => "ROW_BRANCHES_OVER_CAP",
            Self::NameCollision { .. } => "NAME_COLLISION",
            Self::ParamUndeclared { .. } => "PARAM_UNDECLARED",
            Self::CodeUnregistered { .. } => "CODE_UNREGISTERED",
            Self::UnknownState { .. } => "UNKNOWN_STATE",
            Self::UnknownEvent { .. } => "UNKNOWN_EVENT",
            Self::Action { .. } => "ACTION_REFUSED",
            Self::LevelUnprovided { .. } => "LEVEL_UNPROVIDED",
            Self::DuplicateRow { .. } => "DUPLICATE_ROW",
            Self::NoDefaultRow => "NO_DEFAULT_ROW",
            Self::Property { number, .. } => match number {
                1 => "PROPERTY_1",
                2 => "PROPERTY_2",
                3 => "PROPERTY_3",
                4 => "PROPERTY_4",
                5 => "PROPERTY_5",
                6 => "PROPERTY_6",
                7 => "PROPERTY_7",
                8 => "PROPERTY_8",
                9 => "PROPERTY_9",
                _ => "PROPERTY",
            },
            Self::Matrix(_) => "MATRIX",
        }
    }

    /// The refusal tagged with the row it is in.
    pub fn in_row(self, row: &str) -> JudgeError {
        JudgeError::InRow {
            row: row.to_owned(),
            error: Box::new(self),
        }
    }

    /// The refusal tagged with the predicate it is in.
    pub fn in_predicate(self, predicate: &str) -> JudgeError {
        JudgeError::InPredicate {
            predicate: predicate.to_owned(),
            error: Box::new(self),
        }
    }
}

impl From<EvalError> for JudgeError {
    fn from(error: EvalError) -> JudgeError {
        JudgeError::Eval(error)
    }
}
