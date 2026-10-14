//! Table properties (design §9), checked mechanically when a table loads.
//!
//! | # | property | where it holds |
//! |---|---|---|
//! | 1 | totality: every (state, event) ends in a true row or UNJUDGED | the default row, last and `TRUE`, required at load |
//! | 2 | protective dominance | `compose` (protective rows first, across machines) |
//! | 3 | raise-only | the effector and the reducer's invariant |
//! | 4 | determinism | by construction: no clock, no randomness, ordered collections |
//! | 5 | a protective row's `skip` atom has a protective skip basis | here — a refusal |
//! | 6 | every name exists | the loader (binder, verbs, levels, codes) |
//! | 7 | axis parameters resolve for the deployed set | the parameter resolver |
//! | 8 | no unreachable row | here — a warning |
//! | 9 | a protective row's U touches no other protective row | by construction: protective rows are independent ([`crate::decide`]) |
//! | 10 | an acting row (actions or a next state) that reads a `skip` atom under `NOT` - where an unknown read as false becomes true - names why that is safe (the predicate's `under_not`) | here — a refusal |
//! | 11 | a refusal-coded atom is read positively (the gate forces it true and names its first false one) | here — a refusal |

use crate::catalogue::{Catalogue, UnknownMeaning};
use crate::error::JudgeError;
use crate::table::{Machine, Row, Table};

/// How a finding weighs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    /// The table is refused.
    Refusal,
    /// The table loads; the finding is reported.
    Warning,
}

/// One property finding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    /// The property's number (module table).
    pub number: u8,
    /// How it weighs.
    pub severity: Severity,
    /// The row it is about.
    pub row: String,
    /// What breaks the property.
    pub detail: String,
}

/// Every finding on `table` (refusals and warnings).
pub fn findings<M: Machine>(table: &Table<M>, catalogue: &Catalogue) -> Vec<Finding> {
    let mut found = Vec::new();
    for row in table.rows() {
        if row.protective {
            for atom in row.condition.inputs() {
                let Some(predicate) = catalogue.predicate(atom) else {
                    continue;
                };
                if predicate.unknown() != UnknownMeaning::Hold
                    && predicate.protective_skip_basis().is_none()
                {
                    found.push(Finding {
                        number: 5,
                        severity: Severity::Refusal,
                        row: row.id.clone(),
                        detail: format!(
                            "`{atom}` reads U as false ({}) on a protective row without a \
                             protective skip basis",
                            predicate.unknown().code()
                        ),
                    });
                }
            }
        }
    }
    for row in table.rows() {
        let acts = !row.actions.is_empty() || row.next.is_some();
        let negated = row.condition.negated_inputs();
        for (atom, under_not) in row.condition.inputs().iter().zip(negated) {
            if !under_not {
                continue;
            }
            if row.refusal_codes.contains_key(atom) {
                found.push(Finding {
                    number: 11,
                    severity: Severity::Refusal,
                    row: row.id.clone(),
                    detail: format!(
                        "`{atom}` names a refusal code and is read under NOT: the gate forces \
                         it true and records its first false atom"
                    ),
                });
            }
            if !acts {
                continue;
            }
            let Some(predicate) = catalogue.predicate(atom) else {
                continue;
            };
            if predicate.unknown() != UnknownMeaning::Hold && predicate.under_not().is_none() {
                found.push(Finding {
                    number: 10,
                    severity: Severity::Refusal,
                    row: row.id.clone(),
                    detail: format!(
                        "`{atom}` reads U as false ({}) and is read under NOT on an acting row - \
                         an unknown makes the row true - without an under-NOT basis",
                        predicate.unknown().code()
                    ),
                });
            }
        }
    }
    let rows = table.rows();
    for (index, row) in rows.iter().enumerate() {
        if row.independent || row.is_default() {
            continue;
        }
        if let Some(cover) = rows[..index]
            .iter()
            .find(|earlier| !earlier.independent && covers(earlier, row))
        {
            found.push(Finding {
                number: 8,
                severity: Severity::Warning,
                row: row.id.clone(),
                detail: format!(
                    "unreachable: row `{}` above is TRUE wherever it applies",
                    cover.id
                ),
            });
        }
    }
    found
}

/// The refusals among the findings, as the loader reports them: the first refuses.
pub(crate) fn check_load<M: Machine>(
    table: &Table<M>,
    catalogue: &Catalogue,
) -> Result<(), JudgeError> {
    match findings(table, catalogue)
        .into_iter()
        .find(|finding| finding.severity == Severity::Refusal)
    {
        Some(finding) => Err(JudgeError::Property {
            number: finding.number,
            detail: finding.detail,
        }
        .in_row(&finding.row)),
        None => Ok(()),
    }
}

/// Whether `earlier` is unconditional (`TRUE`) wherever `later` applies.
fn covers<M: Machine>(earlier: &Row<M>, later: &Row<M>) -> bool {
    let unconditional = earlier
        .condition
        .source()
        .trim()
        .eq_ignore_ascii_case("TRUE");
    let states = earlier.states.is_empty()
        || (!later.states.is_empty()
            && later
                .states
                .iter()
                .all(|state| earlier.states.contains(state)));
    let event = earlier.events.is_empty()
        || (!later.events.is_empty()
            && later
                .events
                .iter()
                .all(|event| earlier.events.contains(event)));
    unconditional && states && event
}
