//! The supply to the judgment layer: one column per name over a tick's subjects, with the cause of
//! every undecidable cell (`stock_judge::matrix::MatrixInput` — the host builds its `ColumnInput`
//! from the columns and keeps the causes as they are).

use std::collections::BTreeMap;

use stock_strategy::eval::{Column, Kleene};

use crate::anchors::Subject;
use crate::catalogue::{CATALOGUE, ColumnKind};
use crate::plan::plan;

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

/// The lanes and facts the families read (the lake's bars, the runtime's structure, session and
/// tape facts, the broker reconciliation, the KR status and VI states, the disclosures). Empty
/// until the families are built; a field added later keeps `Sources::default()` building.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct Sources {}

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
    /// Skeleton (crate doc): every cell is undecidable with `FEATURE_NOT_BUILT{feature=<name>}`
    /// until its family is built.
    pub fn subject_columns(
        &self,
        names: &[&str],
        subjects: &[Subject],
        as_of: AsOf,
    ) -> Result<Supplied, FeatureError> {
        let _ = (&self.sources, as_of);
        plan(CATALOGUE, names)?;
        let mut columns: Vec<(String, Column)> = Vec::new();
        let mut causes = BTreeMap::new();
        for name in names {
            if columns.iter().any(|(held, _)| held == name) {
                continue;
            }
            let spec = crate::catalogue::spec(name)
                .ok_or_else(|| FeatureError::UnknownColumn((*name).to_owned()))?;
            columns.push(((*name).to_owned(), undecidable(spec.kind, subjects.len())));
            for subject in 0..subjects.len() {
                causes.insert(
                    ((*name).to_owned(), subject),
                    format!("FEATURE_NOT_BUILT{{feature={name}}}"),
                );
            }
        }
        Ok((columns, causes))
    }
}

/// A column of `subjects` undecidable cells of `kind`.
fn undecidable(kind: ColumnKind, subjects: usize) -> Column {
    match kind {
        ColumnKind::Bool => Column::Bool(vec![Kleene::all_unknown(); subjects.div_ceil(64)]),
        ColumnKind::Number(_) => Column::Number(vec![None; subjects]),
        ColumnKind::Code(_) => Column::Code(vec![None; subjects]),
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
        assert_eq!(
            causes[&("mark".to_owned(), 69)],
            "FEATURE_NOT_BUILT{feature=mark}"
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
