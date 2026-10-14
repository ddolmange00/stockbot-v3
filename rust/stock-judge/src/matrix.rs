//! The atom matrix of one tick (design §5-1): `A[subject, predicate]` as Kleene columns.
//!
//! [`AtomMatrix::build`] evaluates every predicate a set of tables reads over all subjects at
//! once — a defined predicate through the guard language's column width, a supplied one read
//! from its column — and then applies the predicate's U meaning: `skip` and `skip+note` read
//! an undecidable subject as false (`skip+note` keeps the cause as a note), `hold` leaves it
//! undecidable for the row to stop at. The causes come from the producers ([`MatrixInput`]):
//! a subject's cause is the cause of each input it read that was undecidable for it - or
//! [`SCALE_OVERFLOW_CAUSE`] when it read none (a comparison of that subject's known operands
//! that no common scale holds: that subject alone is undecidable, the tick goes on).
//!
//! What a tick records is the matrix's hash, not the matrix (lead review 10-14 ②): the replay
//! recomputes the matrix from the same lake and compares hashes.

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};
use stock_strategy::eval::{Column, ColumnInput, Kleene};

use crate::catalogue::{Catalogue, UnknownMeaning};
use crate::error::JudgeError;

/// What a tick hands the judgment layer for one set of subjects.
#[derive(Clone, Debug)]
pub struct MatrixInput {
    /// One column per feature, parameter and state value a definition reads, and per predicate
    /// supplied directly; a name with no column is undecidable for every subject.
    pub columns: ColumnInput,
    /// The producers' cause of each undecidable cell, by `(name, subject)` (an `INPUT_*` family
    /// code, STAGE-BOUNDARIES §3).
    pub causes: BTreeMap<(String, usize), String>,
}

/// The atoms of one tick for one set of subjects.
#[derive(Clone, Debug)]
pub struct AtomMatrix {
    atoms: ColumnInput,
    predicates: BTreeSet<String>,
    causes: BTreeMap<(String, usize), Vec<String>>,
    noted: BTreeSet<(String, usize)>,
    hash: String,
}

impl AtomMatrix {
    /// Builds the atoms of `predicates` from `input` (module doc).
    pub fn build(
        catalogue: &Catalogue,
        input: &MatrixInput,
        predicates: &BTreeSet<String>,
    ) -> Result<AtomMatrix, JudgeError> {
        let subjects = input.columns.subjects();
        let tail = tail_mask(subjects);
        let mut columns = Vec::with_capacity(predicates.len());
        let mut causes = BTreeMap::new();
        let mut noted = BTreeSet::new();
        for name in predicates {
            let predicate = catalogue
                .predicate(name)
                .ok_or_else(|| JudgeError::Matrix(format!("`{name}` is no predicate")))?;
            let (mut lanes, read) = match predicate.definition() {
                Some(program) => (
                    program
                        .evaluate_columns(&input.columns)
                        .map_err(|error| JudgeError::from(error).in_predicate(name))?,
                    program.inputs().to_vec(),
                ),
                None => match input.columns.get(name) {
                    Some(Column::Bool(lanes)) => (lanes.clone(), vec![name.clone()]),
                    Some(_) => {
                        return Err(JudgeError::Matrix(format!(
                            "`{name}` is supplied as a column that is not boolean"
                        )));
                    }
                    None => (
                        vec![Kleene::all_unknown(); input.columns.words()],
                        vec![name.clone()],
                    ),
                },
            };
            let meaning = predicate.unknown();
            for subject in 0..subjects {
                if Kleene::lane(&lanes, subject).is_some() {
                    continue;
                }
                if meaning == UnknownMeaning::Skip {
                    continue;
                }
                let mut found: Vec<String> = read
                    .iter()
                    .filter(|input_name| undecidable(&input.columns, input_name, subject))
                    .map(|input_name| cause_of(input, input_name, subject))
                    .collect();
                if found.is_empty() && predicate.definition().is_some() {
                    // Every input known, yet undecidable: a comparison no common scale holds
                    // (the column evaluation leaves that subject alone undecidable).
                    found.push(SCALE_OVERFLOW_CAUSE.to_owned());
                }
                if meaning == UnknownMeaning::SkipNote {
                    noted.insert((name.clone(), subject));
                }
                causes.insert((name.clone(), subject), found);
            }
            if meaning != UnknownMeaning::Hold {
                let words = lanes.len();
                for (index, word) in lanes.iter_mut().enumerate() {
                    let mask = if index + 1 == words { tail } else { u64::MAX };
                    word.f |= !(word.t | word.f) & mask;
                }
            }
            columns.push((name.clone(), Column::Bool(lanes)));
        }
        let atoms = ColumnInput::new(subjects, columns)?;
        let hash = matrix_hash(predicates, &atoms, &causes);
        Ok(AtomMatrix {
            atoms,
            predicates: predicates.clone(),
            causes,
            noted,
            hash,
        })
    }

    /// The number of subjects.
    pub fn subjects(&self) -> usize {
        self.atoms.subjects()
    }

    /// The atom columns, as a row condition reads them.
    pub fn atoms(&self) -> &ColumnInput {
        &self.atoms
    }

    /// `subject`'s atom `predicate`: `Some(truth)`, or `None` when undecidable (a `hold` atom).
    pub fn truth(&self, predicate: &str, subject: usize) -> Option<bool> {
        match self.atoms.get(predicate) {
            Some(Column::Bool(lanes)) => Kleene::lane(lanes, subject),
            _ => None,
        }
    }

    /// The causes of `subject`'s atom `predicate` being undecidable (a `hold` atom) or read
    /// false for want of its input (a `skip+note` atom); empty otherwise.
    pub fn causes(&self, predicate: &str, subject: usize) -> &[String] {
        self.causes
            .get(&(predicate.to_owned(), subject))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// The atom columns with `names` true for every subject: a row condition read on them says
    /// whether the row failed only on those atoms (refusal codes, [`crate::decide`]).
    pub(crate) fn forced_true<'n>(
        &self,
        names: impl IntoIterator<Item = &'n str>,
    ) -> Result<ColumnInput, JudgeError> {
        let subjects = self.atoms.subjects();
        let forced: Vec<&str> = names.into_iter().collect();
        let mut columns = Vec::new();
        for name in &forced {
            let mut lanes = vec![Kleene::<u64>::all_true(); self.atoms.words()];
            if let Some(last) = lanes.last_mut() {
                last.t &= tail_mask(subjects);
            }
            columns.push(((*name).to_owned(), Column::Bool(lanes)));
        }
        let mut names = BTreeSet::new();
        for name in &forced {
            names.insert(*name);
        }
        for predicate in self.columns() {
            if !names.contains(predicate.as_str())
                && let Some(column) = self.atoms.get(predicate)
            {
                columns.push((predicate.clone(), column.clone()));
            }
        }
        Ok(ColumnInput::new(subjects, columns)?)
    }

    /// The predicates the matrix holds.
    fn columns(&self) -> impl Iterator<Item = &String> {
        self.predicates.iter()
    }

    /// The `skip+note` atoms read false for want of their input, by `(predicate, subject)`.
    pub fn noted(&self) -> impl Iterator<Item = &(String, usize)> {
        self.noted.iter()
    }

    /// The SHA-256 (hex) of every atom column and every cause: the tick's record of the
    /// matrix.
    pub fn hash(&self) -> &str {
        &self.hash
    }
}

/// The bits of the last word of `subjects` subjects that belong to one.
fn tail_mask(subjects: usize) -> u64 {
    match subjects % 64 {
        0 => u64::MAX,
        rest => (1u64 << rest) - 1,
    }
}

/// Whether `name` is undecidable for `subject`: no column, or no value in it.
fn undecidable(columns: &ColumnInput, name: &str, subject: usize) -> bool {
    match columns.get(name) {
        None => true,
        Some(Column::Bool(lanes)) => Kleene::lane(lanes, subject).is_none(),
        Some(Column::Number(values)) => values.get(subject).is_none_or(Option::is_none),
        Some(Column::Code(values)) => values.get(subject).is_none_or(Option::is_none),
    }
}

/// The producer's cause, or `INPUT_MISSING:<name>` when the producer gave none.
/// The cause of a defined predicate left undecidable with every input known: a comparison no
/// common scale holds (`stock_strategy::eval`, "Binding and widths").
pub const SCALE_OVERFLOW_CAUSE: &str = "SCALE_OVERFLOW";

fn cause_of(input: &MatrixInput, name: &str, subject: usize) -> String {
    input
        .causes
        .get(&(name.to_owned(), subject))
        .cloned()
        .unwrap_or_else(|| format!("INPUT_MISSING:{name}"))
}

fn matrix_hash(
    predicates: &BTreeSet<String>,
    atoms: &ColumnInput,
    causes: &BTreeMap<(String, usize), Vec<String>>,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(atoms.subjects().to_le_bytes());
    for name in predicates {
        hasher.update(name.as_bytes());
        hasher.update([0x1fu8]);
        if let Some(Column::Bool(lanes)) = atoms.get(name) {
            for lane in lanes {
                hasher.update(lane.t.to_le_bytes());
                hasher.update(lane.f.to_le_bytes());
            }
        }
        hasher.update([0x1eu8]);
    }
    for ((name, subject), found) in causes {
        hasher.update(format!(
            "{name}\u{1f}{subject}\u{1f}{}\u{1e}",
            found.join("\u{1d}")
        ));
    }
    hex::encode(hasher.finalize())
}
