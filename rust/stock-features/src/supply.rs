//! The supply to the judgment layer: one column per name over a tick's subjects, with the cause of
//! every undecidable cell (`stock_judge::matrix::MatrixInput` — the host builds its `ColumnInput`
//! from the columns and keeps the causes as they are).

use std::collections::{BTreeMap, HashMap};

use stock_strategy::eval::{Column, Kleene};

use crate::anchors::Subject;
use crate::catalogue::{CATALOGUE, ColumnKind};
use crate::families::{self, Cell, Ctx, Value, not_built, undefined};
use crate::plan::plan;
use crate::sources::Sources;

/// The columns of one supply and the cause of each undecidable cell, by `(name, subject)` — an
/// `INPUT_*` or `FEATURE_*` family code of the reason registry.
pub type Supplied = (Vec<(String, Column)>, BTreeMap<(String, usize), String>);

/// The instant a supply is as of: every value as the system knew it then (a bar once completed and
/// available, a fact once available, its latest revision) — the same in a live tick and its replay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AsOf {
    /// The instant, UTC ns.
    pub at_ns: i64,
}

impl AsOf {
    /// As of `at_ns`.
    pub const fn at(at_ns: i64) -> AsOf {
        AsOf { at_ns }
    }
}

/// Why a supply refuses (a caller's error, never a data gap — a gap is an undecidable cell with
/// its cause).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FeatureError {
    /// A name the catalogue does not have.
    #[error("no feature column `{0}`")]
    UnknownColumn(String),
    /// Columns that read each other.
    #[error("the feature columns read each other through `{0}`")]
    Cycle(String),
}

/// The feature layer of one process.
#[derive(Clone, Debug, Default)]
pub struct FeatureLayer {
    sources: Sources,
}

impl FeatureLayer {
    /// The layer over `sources`.
    pub fn new(sources: Sources) -> FeatureLayer {
        FeatureLayer { sources }
    }

    /// The columns `names` over `subjects` as of `as_of`, in the order asked, each once, and the
    /// cause of each undecidable cell. A name the catalogue does not have refuses.
    ///
    /// Every column is made after the columns it reads (the plan), each once; a column whose
    /// family is not built yet is undecidable with `FEATURE_NOT_BUILT{feature=<name>}`.
    pub fn subject_columns(
        &self,
        names: &[&str],
        subjects: &[Subject],
        as_of: AsOf,
    ) -> Result<Supplied, FeatureError> {
        let mut made: HashMap<&'static str, Vec<Cell>> = HashMap::new();
        for spec in plan(CATALOGUE, names)? {
            let ctx = Ctx {
                sources: &self.sources,
                as_of: as_of.at_ns,
                made: &made,
            };
            let cells = families::make(spec.name, &ctx, subjects)
                .unwrap_or_else(|| vec![Err(not_built(spec.name)); subjects.len()]);
            made.insert(spec.name, cells);
        }
        let mut columns: Vec<(String, Column)> = Vec::new();
        let mut causes = BTreeMap::new();
        for name in names {
            if columns.iter().any(|(held, _)| held == name) {
                continue;
            }
            let spec = crate::catalogue::spec(name)
                .ok_or_else(|| FeatureError::UnknownColumn((*name).to_owned()))?;
            let cells = made.get(spec.name).map_or(&[][..], Vec::as_slice);
            columns.push(((*name).to_owned(), column(spec.kind, cells, subjects.len())));
            for (subject, cell) in cells.iter().enumerate() {
                let cause = match cell {
                    Ok(value) if fits(spec.kind, value) => continue,
                    Ok(_) => undefined(name, "kind"),
                    Err(cause) => cause.clone(),
                };
                causes.insert(((*name).to_owned(), subject), cause);
            }
        }
        Ok((columns, causes))
    }
}

/// Whether `value` is a cell of a `kind` column.
fn fits(kind: ColumnKind, value: &Value) -> bool {
    matches!(
        (kind, value),
        (ColumnKind::Bool, Value::Bool(_))
            | (ColumnKind::Number(_), Value::Number(_))
            | (ColumnKind::Code(_), Value::Code(_))
    )
}

/// The `kind` column of `cells` over `subjects` subjects: a cell with no value (or not of the
/// kind) is undecidable.
fn column(kind: ColumnKind, cells: &[Cell], subjects: usize) -> Column {
    match kind {
        ColumnKind::Bool => {
            let mut words = vec![Kleene::<u64>::all_unknown(); subjects.div_ceil(64)];
            for (i, cell) in cells.iter().enumerate() {
                if let Ok(Value::Bool(truth)) = cell {
                    let bit = 1u64 << (i % 64);
                    if *truth {
                        words[i / 64].t |= bit;
                    } else {
                        words[i / 64].f |= bit;
                    }
                }
            }
            Column::Bool(words)
        }
        ColumnKind::Number(_) => Column::Number(
            (0..subjects)
                .map(|i| match cells.get(i) {
                    Some(Ok(Value::Number(value))) => Some(*value),
                    _ => None,
                })
                .collect(),
        ),
        ColumnKind::Code(_) => Column::Code(
            (0..subjects)
                .map(|i| match cells.get(i) {
                    Some(Ok(Value::Code(value))) => Some(value.clone()),
                    _ => None,
                })
                .collect(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use stock_domain::market::MarketId;
    use stock_strategy::eval::ColumnInput;

    use super::*;
    use crate::anchors::SubjectAnchors;

    fn subjects(n: usize) -> Vec<Subject> {
        (0..n)
            .map(|i| Subject {
                market: MarketId::Kr,
                instrument: format!("{i:06}"),
                session: None,
                anchors: SubjectAnchors::default(),
                params: std::collections::BTreeMap::new(),
            })
            .collect()
    }

    #[test]
    fn the_supply_fits_the_judgment_layers_column_input_and_says_why_each_cell_is_blank() {
        let layer = FeatureLayer::new(Sources::default());
        let subjects = subjects(70);
        let names = ["breakout_failed", "mark", "truth_state", "mark"];
        let (columns, causes) = layer
            .subject_columns(&names, &subjects, AsOf::at(1))
            .expect("supply");
        assert_eq!(
            columns
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["breakout_failed", "mark", "truth_state"],
            "in the order asked, each once"
        );
        // The shapes the atom matrix takes: two truth words for 70 subjects, 70 values.
        let input = ColumnInput::new(subjects.len(), columns).expect("the judgment layer's shape");
        assert_eq!(input.subjects(), 70);
        assert_eq!(causes.len(), 3 * 70);
        // A built column says what its input lacks (no event price), one not built says so.
        assert_eq!(
            causes[&("mark".to_owned(), 69)],
            "INPUT_MISSING{input=quote}"
        );
        assert_eq!(
            causes[&("breakout_failed".to_owned(), 0)],
            "FEATURE_NOT_BUILT{feature=breakout_failed}"
        );
    }

    #[test]
    fn an_unknown_name_refuses() {
        let layer = FeatureLayer::new(Sources::default());
        assert_eq!(
            layer.subject_columns(&["mark", "markk"], &subjects(1), AsOf::at(1)),
            Err(FeatureError::UnknownColumn("markk".into()))
        );
    }
}
