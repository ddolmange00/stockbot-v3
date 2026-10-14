//! Fixtures shared by the table tests: the data files, a code catalogue that accepts a code
//! spelled as one (84's registry is wired in the host; `src/reasons.rs`), column builders and
//! readers of a subject's decisions.
#![allow(dead_code)]

use stock_domain::numeric::Fixed;
use stock_judge::{Catalogue, CodeCatalogue, Decisions, Machine, Outcome};
use stock_strategy::eval::{Column, Kleene};

pub const CATALOGUE: &str = include_str!("../../../../strategies/judge/catalogue.toml");
pub const COMPOSE: &str = include_str!("../../../../strategies/judge/compose.toml");
pub const EXIT: &str = include_str!("../../../../strategies/judge/exit.toml");
pub const EXTENDED: &str = include_str!("../../../../strategies/judge/extended.toml");
pub const PM: &str = include_str!("../../../../strategies/judge/pm.toml");

/// A code spelled as one: letters, digits and `_` (the registry's spellings, upper-case codes
/// and the lower-case pyramid refusals).
pub struct Spelled;

impl CodeCatalogue for Spelled {
    fn knows(&self, _owner: &str, code: &str) -> bool {
        !code.is_empty()
            && code
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    }
}

pub fn catalogue() -> Catalogue {
    Catalogue::load(CATALOGUE).expect("catalogue")
}

pub fn num(raw: i64) -> Option<Fixed> {
    Some(Fixed::new(raw, 0).expect("fixed"))
}

pub fn truths(values: &[Option<bool>]) -> Column {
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

/// `T` / `F` / `-` per subject, left to right.
pub fn pattern(text: &str) -> Column {
    let values: Vec<Option<bool>> = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            'T' => Some(true),
            'F' => Some(false),
            _ => None,
        })
        .collect();
    truths(&values)
}

pub fn chain_row<M: Machine>(decisions: &Decisions<M>) -> String {
    match &decisions.chain {
        Outcome::Decided(decision) => decision.row.clone(),
        Outcome::Unjudged { row, .. } => format!("UNJUDGED:{row}"),
    }
}

pub fn independent_rows<M: Machine>(decisions: &Decisions<M>) -> Vec<String> {
    decisions
        .independent
        .iter()
        .map(|decision| decision.row.clone())
        .collect()
}
