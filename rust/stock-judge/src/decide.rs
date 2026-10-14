//! One table over a set of subjects (design §5-1): every row's condition evaluated once over
//! all subjects (column width), then each subject read down the rows.
//!
//! * **The chain** — the rows that are not independent, in order. A subject's first true row
//!   decides. A row that is undecidable for it (only a `hold` atom can leave a row undecidable:
//!   `skip` atoms were read false in the matrix) stops the chain: the subject is UNJUDGED at
//!   that row, with the undecidable atoms and their causes, and no row below is read — a
//!   missing input is never let through to the default row (design §4). The default row,
//!   last and `TRUE`, ends every chain that nothing stopped.
//! * **Independent rows** — protective triggers, raises, adds — are read apart: whatever the
//!   chain did, each that is true for the subject is a decision of its own, and one that is
//!   undecidable is reported UNJUDGED without stopping anything (property 9). `compose` decides
//!   among them.
//! * **Refusals** — a row with `refusal_codes` that is false for the subject only because of
//!   those atoms (the condition with them forced true is true) records the code of its first
//!   false one in the condition's reading order: an add that was asked for and refused, never
//!   a row that did not apply (design appendix B).

use stock_strategy::eval::Kleene;

use crate::action::Action;
use crate::error::JudgeError;
use crate::matrix::AtomMatrix;
use crate::table::{Machine, Row, Table};

/// One subject's place in a table: its state, and the event it is judged on (`None` = a tick
/// with no event of its own, which only rows without an event read).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subject<M: Machine> {
    /// The machine's state for this subject.
    pub state: M::State,
    /// The event judged.
    pub event: Option<String>,
}

/// One atom of a row's condition for one subject.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AtomTruth {
    /// The predicate.
    pub atom: String,
    /// `Some(truth)`, or `None` when undecidable.
    pub truth: Option<bool>,
    /// Why it is undecidable, or why it was read false for want of its input (`skip+note`).
    pub causes: Vec<String>,
}

/// Why a row decided what it did: its atoms, in the condition's reading order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Explanation {
    /// The atoms.
    pub atoms: Vec<AtomTruth>,
}

/// One decision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision<M: Machine> {
    /// The row that decided.
    pub row: String,
    /// The state after it.
    pub next: M::State,
    /// What it does.
    pub actions: Vec<Action>,
    /// The reason code it decides with.
    pub code: Option<String>,
    /// Its atoms.
    pub explanation: Explanation,
    /// Whether the row is a protective trigger (compose reads protective rows first).
    pub protective: bool,
}

/// What the chain did for a subject.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome<M: Machine> {
    /// A row decided (the default row included).
    Decided(Decision<M>),
    /// The chain stopped at an undecidable row: UNJUDGED.
    Unjudged {
        /// The row it stopped at.
        row: String,
        /// The row's undecidable atoms, with their causes.
        atoms: Vec<AtomTruth>,
    },
}

/// What one row of a subject's state waits for (design §14-2 G13): one branch of its condition
/// and the atoms that keep that branch from being true.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiting {
    /// The row.
    pub row: String,
    /// The reason code it decides with, when it has one.
    pub code: Option<String>,
    /// The branch's blocking atoms, in the condition's reading order: a positive literal not
    /// true, a negative one not false — each with its truth (`None` = undecidable) and causes.
    pub blocking: Vec<AtomTruth>,
}

/// Everything a table decided for one subject.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decisions<M: Machine> {
    /// The chain's outcome.
    pub chain: Outcome<M>,
    /// The independent rows that are true, in table order.
    pub independent: Vec<Decision<M>>,
    /// The independent rows that are undecidable — UNJUDGED, stopping nothing — with their
    /// undecidable atoms.
    pub independent_unjudged: Vec<(String, Vec<AtomTruth>)>,
    /// `(row, code)` for each row with refusal codes that was read and is false.
    pub refusals: Vec<(String, String)>,
}

/// Decides `table` for every subject (module doc). `subjects[i]` is the matrix's subject `i`.
pub fn decide_batch<M: Machine>(
    table: &Table<M>,
    subjects: &[Subject<M>],
    atoms: &AtomMatrix,
) -> Result<Vec<Decisions<M>>, JudgeError> {
    if subjects.len() != atoms.subjects() {
        return Err(JudgeError::Matrix(format!(
            "{} subjects against a matrix of {}",
            subjects.len(),
            atoms.subjects()
        )));
    }
    let lanes = table
        .rows()
        .iter()
        .map(|row| {
            row.condition
                .evaluate_columns(atoms.atoms())
                .map_err(|error| JudgeError::from(error).in_row(&row.id))
        })
        .collect::<Result<Vec<_>, _>>()?;
    // Each row with refusal codes, read again with those atoms forced true: where that is true
    // and the row is false, the row failed on a refusal atom.
    let gates = table
        .rows()
        .iter()
        .map(|row| {
            if row.refusal_codes.is_empty() {
                return Ok(None);
            }
            let forced = atoms.forced_true(row.refusal_codes.keys().map(String::as_str))?;
            row.condition
                .evaluate_columns(&forced)
                .map(Some)
                .map_err(|error| JudgeError::from(error).in_row(&row.id))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut decided = Vec::with_capacity(subjects.len());
    for (index, subject) in subjects.iter().enumerate() {
        let mut chain = None;
        let mut independent = Vec::new();
        let mut independent_unjudged = Vec::new();
        let mut refusals = Vec::new();
        for ((row, lane), gate) in table.rows().iter().zip(&lanes).zip(&gates) {
            if !row.applies(subject.state, subject.event.as_deref()) {
                continue;
            }
            if !row.independent && chain.is_some() {
                continue;
            }
            match Kleene::lane(lane, index) {
                Some(true) => {
                    let decision = decide_row(row, subject, index, atoms);
                    if row.independent {
                        independent.push(decision);
                    } else {
                        chain = Some(Outcome::Decided(decision));
                    }
                }
                Some(false) => {
                    let gated = gate
                        .as_ref()
                        .is_some_and(|gate| Kleene::lane(gate, index) == Some(true));
                    if gated && let Some(code) = first_refusal(row, index, atoms) {
                        refusals.push((row.id.clone(), code));
                    }
                }
                None => {
                    let undecided = explain(row, index, atoms)
                        .atoms
                        .into_iter()
                        .filter(|atom| atom.truth.is_none())
                        .collect();
                    if row.independent {
                        independent_unjudged.push((row.id.clone(), undecided));
                    } else {
                        chain = Some(Outcome::Unjudged {
                            row: row.id.clone(),
                            atoms: undecided,
                        });
                    }
                }
            }
        }
        // The default row applies to every subject and is `TRUE`: a chain nothing stopped
        // ends there. Its absence is a table the loader refused.
        let chain = chain.ok_or(JudgeError::NoDefaultRow)?;
        decided.push(Decisions {
            chain,
            independent,
            independent_unjudged,
            refusals,
        });
    }
    Ok(decided)
}

/// What the rows of subject `index`'s state wait for (design §14-2 G13): for each row of `table`
/// that applies to the subject's state and event — the default row aside, the chain's and the
/// independent ones alike — and is not true, one [`Waiting`] a branch of its condition
/// ([`Row::branches`]) with the literals that block it. A row with a branch wholly true is true
/// and waits for nothing (the branches are the condition's normal form, so this is exactly the
/// lane `decide_batch` reads). Mechanical, never a new judgement: the same table and matrix
/// give the same list. The rows of another event are not this matrix's to judge.
pub fn waiting<M: Machine>(
    table: &Table<M>,
    subject: &Subject<M>,
    index: usize,
    atoms: &AtomMatrix,
) -> Vec<Waiting> {
    let mut out = Vec::new();
    for row in table.rows() {
        if row.is_default() || !row.applies(subject.state, subject.event.as_deref()) {
            continue;
        }
        let inputs = row.condition.inputs();
        let offsets = row.condition.offsets();
        let mut blocked = Vec::with_capacity(row.branches.len());
        let mut holds = false;
        for branch in &row.branches {
            let mut blocking: Vec<(usize, AtomTruth)> = branch
                .iter()
                .filter_map(|&(slot, positive)| {
                    let atom = inputs[slot].as_str();
                    let truth = atoms.truth(atom, index);
                    (truth != Some(positive)).then(|| {
                        (
                            offsets[slot],
                            AtomTruth {
                                atom: atom.to_owned(),
                                truth,
                                causes: atoms.causes(atom, index).to_vec(),
                            },
                        )
                    })
                })
                .collect();
            if blocking.is_empty() {
                holds = true;
                break;
            }
            blocking.sort_by_key(|(offset, _)| *offset);
            blocked.push(blocking.into_iter().map(|(_, atom)| atom).collect());
        }
        if holds {
            continue;
        }
        out.extend(blocked.into_iter().map(|blocking| Waiting {
            row: row.id.clone(),
            code: row.code.clone(),
            blocking,
        }));
    }
    out
}

fn decide_row<M: Machine>(
    row: &Row<M>,
    subject: &Subject<M>,
    index: usize,
    atoms: &AtomMatrix,
) -> Decision<M> {
    Decision {
        row: row.id.clone(),
        next: row.next.unwrap_or(subject.state),
        actions: row.actions.clone(),
        code: row.code.clone(),
        explanation: explain(row, index, atoms),
        protective: row.protective,
    }
}

/// The row's atoms for subject `index`, in the condition's reading order.
fn explain<M: Machine>(row: &Row<M>, index: usize, atoms: &AtomMatrix) -> Explanation {
    Explanation {
        atoms: reading_order(row)
            .into_iter()
            .map(|atom| AtomTruth {
                truth: atoms.truth(atom, index),
                causes: atoms.causes(atom, index).to_vec(),
                atom: atom.to_owned(),
            })
            .collect(),
    }
}

/// The condition's atoms ordered by their first use in the source.
fn reading_order<M: Machine>(row: &Row<M>) -> Vec<&str> {
    let mut order: Vec<(usize, &str)> = row
        .condition
        .offsets()
        .iter()
        .copied()
        .zip(row.condition.inputs().iter().map(String::as_str))
        .collect();
    order.sort_unstable();
    order.into_iter().map(|(_, atom)| atom).collect()
}

/// The refusal code of the row's first false atom that has one, in reading order.
fn first_refusal<M: Machine>(row: &Row<M>, index: usize, atoms: &AtomMatrix) -> Option<String> {
    if row.refusal_codes.is_empty() {
        return None;
    }
    reading_order(row)
        .into_iter()
        .filter(|atom| atoms.truth(atom, index) == Some(false))
        .find_map(|atom| row.refusal_codes.get(atom).cloned())
}
