//! The supply to the judgment layer: one column per name over a tick's subjects, with the cause of
//! every undecidable cell (`stock_judge::matrix::MatrixInput` — the host builds its `ColumnInput`
//! from the columns and keeps the causes as they are), and what each subject's kernels recorded
//! (the decision row's explanation).

use std::collections::{BTreeMap, HashMap};

use stock_data::structure::playbook_entry::Record;
use stock_domain::quality::Quality;
use stock_strategy::disclosure::Hit;
use stock_strategy::eval::{Column, Kleene};
use stock_strategy::playbook::score::ScoreCard;

use crate::anchors::Subject;
use crate::catalogue::{CATALOGUE, ColumnKind};
use crate::families::{self, Cell, Ctx, Memo, Value, not_built, undefined};
use crate::plan::plan;
use crate::sources::Sources;

/// The columns of one supply and the cause of each undecidable cell, by `(name, subject)` — an
/// `INPUT_*` or `FEATURE_*` family code of the reason registry.
pub type Supplied = (Vec<(String, Column)>, BTreeMap<(String, usize), String>);

/// One supply: its columns, the cause of each undecidable cell and each subject's explanation.
#[derive(Clone, Debug, PartialEq)]
pub struct Supply {
    /// The columns, in the order asked, each once.
    pub columns: Vec<(String, Column)>,
    /// The cause of each undecidable cell, by `(name, subject)`.
    pub causes: BTreeMap<(String, usize), String>,
    explanations: Vec<Option<SubjectExplanation>>,
}

impl Supply {
    /// What subject `subject`'s kernels recorded in this supply; `None` when no column asked
    /// computed an entry verdict or a score card for it.
    pub fn explanation(&self, subject: usize) -> Option<&SubjectExplanation> {
        self.explanations.get(subject).and_then(Option::as_ref)
    }
}

/// What a subject's kernels recorded for the decision row (never a filter).
#[derive(Clone, Debug, PartialEq)]
pub struct SubjectExplanation {
    /// The entry verdict's records (`chase_exceeded` …; none from the timing kernel); `None` = no
    /// verdict (not asked, or the bars could not decide).
    pub entry_records: Option<Vec<Record>>,
    /// The playbook score card; `None` = not asked, or no table.
    pub score: Option<ScoreCard>,
    /// What the disclosure verdicts fired on; `None` = none asked fired or was unknown.
    pub disclosure: Option<DisclosureExplanation>,
    /// What `designation_state` blocked on or why it could not decide; `None` = clear or not
    /// asked.
    pub designation: Option<DesignationExplanation>,
    /// The reading of each invalidation condition column that holds (`invalid_*_condition` →
    /// the host's `InvalidMark.detail` text, the same words and numbers); empty = none held or
    /// none asked.
    pub invalid: BTreeMap<&'static str, String>,
    /// The broker truth row behind `truth_state` `LAPSED` / `DIVERGED` / `RECOVERING` /
    /// `UNREADABLE`; `None` = `MATCHED`, `MISSING`, no state or not asked.
    pub truth: Option<TruthExplanation>,
    /// The quote behind `quote_state` `AHEAD` / `STALE` / `UNHEALTHY`; `None` = `USABLE`,
    /// `ABSENT`, no state or not asked.
    pub quote: Option<QuoteExplanation>,
    /// The clear run behind `vi_state` `RESUMING`; `None` = any other state or not asked.
    pub vi: Option<ViExplanation>,
    /// The market event behind `market_event_age_ns` undefined `event_after_as_of`; `None` =
    /// an age, another cause or not asked.
    pub market_event: Option<MarketEventExplanation>,
}

/// The reconciliation row a `truth_state` other than `MATCHED` and `MISSING` read (de B4: the
/// gate's `TRUTH_LAPSED` text and the no-trade row's audit against `execution_truth`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TruthExplanation {
    /// The row's own state (`MATCHED` for a lapsed one, `DIVERGED_UNKNOWN`, …).
    pub state: String,
    /// When the reconciliation observed it, UTC ns.
    pub observed_ns: i64,
    /// Until when it held, UTC ns.
    pub valid_until_ns: i64,
}

/// The quote a `quote_state` `AHEAD`, `STALE` or `UNHEALTHY` read, and the age the venue's
/// preflight accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuoteExplanation {
    /// The instant the quote is as of, UTC ns.
    pub as_of_ns: i64,
    /// The runner's `quote_max_age_ns`.
    pub max_age_ns: i64,
    /// The quote's own quality (the record's for `UNHEALTHY`).
    pub quality: Quality,
}

/// The clear run a `vi_state` `RESUMING` read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViExplanation {
    /// The answer instant the run of `CLEAR` answers started at (the host's `last_active_ns`), UTC
    /// ns — a VI may have been in force until then.
    pub clear_since_ns: i64,
}

/// The market event an undefined `market_event_age_ns` (`event_after_as_of`) read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarketEventExplanation {
    /// The event's instant, after the supply's, UTC ns.
    pub at_ns: i64,
}

/// What a subject's KR designation verdict rests on (A16): the gate's hold details
/// (`DESIGNATION_BLOCK: <blocks>`, `DESIGNATION_UNKNOWN: <why>`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DesignationExplanation {
    /// `BLOCKED`: the blocking categories (`kr_status::Block::code`), sorted.
    pub blocks: Vec<&'static str>,
    /// `UNKNOWN`, `NO_SOURCE`, `NO_OBSERVATION`: why the fields cannot decide.
    pub unknown: Option<String>,
}

/// The filings a subject's disclosure verdicts fired on, each with the source read
/// (`dart_list_poll`, `sec_8k_events` or the snapshot's id), and why the gate could not clear.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DisclosureExplanation {
    /// `disclosure_gate` `BLOCKED`: the block filing.
    pub blocked: Option<(String, Hit)>,
    /// `disclosure_gate` `UNKNOWN`: why, named by the source read.
    pub unknown: Option<String>,
    /// `adverse_disclosure`: the exit filing.
    pub exit: Option<(String, Hit)>,
    /// `disclosure_freeze`: the 감자·유증 filing.
    pub freeze: Option<(String, Hit)>,
    /// `adverse_reduce_filing`: the reduce filing the lot has not trimmed on (FLOW-1018 §1-5).
    pub reduce: Option<(String, Hit)>,
}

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

    /// [`FeatureLayer::supply`]'s columns and causes.
    pub fn subject_columns(
        &self,
        names: &[&str],
        subjects: &[Subject],
        as_of: AsOf,
    ) -> Result<Supplied, FeatureError> {
        self.supply(names, subjects, as_of)
            .map(|supply| (supply.columns, supply.causes))
    }

    /// The columns `names` over `subjects` as of `as_of`, in the order asked, each once, the
    /// cause of each undecidable cell and each subject's explanation. A name the catalogue does
    /// not have refuses.
    ///
    /// Every column is made after the columns it reads (the plan), each once; a column whose
    /// family is not built yet is undecidable with `FEATURE_NOT_BUILT{feature=<name>}`. A kernel
    /// several columns read runs once per subject.
    pub fn supply(
        &self,
        names: &[&str],
        subjects: &[Subject],
        as_of: AsOf,
    ) -> Result<Supply, FeatureError> {
        let mut made: HashMap<&'static str, Vec<Cell>> = HashMap::new();
        let memo = Memo::default();
        for spec in plan(CATALOGUE, names)? {
            let ctx = Ctx {
                sources: &self.sources,
                as_of: as_of.at_ns,
                made: &made,
                memo: &memo,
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
        let explanations = subjects
            .iter()
            .enumerate()
            .map(|(i, subject)| memo.explanation(i, subject))
            .collect();
        Ok(Supply {
            columns,
            causes,
            explanations,
        })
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
                setup: None,
                score: None,
            })
            .collect()
    }

    #[test]
    fn the_supply_fits_the_judgment_layers_column_input_and_says_why_each_cell_is_blank() {
        let layer = FeatureLayer::new(Sources::default());
        let subjects = subjects(70);
        let names = ["res1_ready", "mark", "truth_state", "mark"];
        let (columns, causes) = layer
            .subject_columns(&names, &subjects, AsOf::at(1))
            .expect("supply");
        assert_eq!(
            columns
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["res1_ready", "mark", "truth_state"],
            "in the order asked, each once"
        );
        // The shapes the atom matrix takes: two truth words for 70 subjects, 70 values.
        let input = ColumnInput::new(subjects.len(), columns).expect("the judgment layer's shape");
        assert_eq!(input.subjects(), 70);
        assert_eq!(causes.len(), 3 * 70);
        // Each column says what its input lacks: no event price, no confluence fact.
        assert_eq!(
            causes[&("mark".to_owned(), 69)],
            "INPUT_MISSING{input=quote}"
        );
        assert_eq!(
            causes[&("res1_ready".to_owned(), 0)],
            "INPUT_MISSING{input=structure_confluence}"
        );
    }

    /// One instrument's subset supplies its subjects as the whole does and holds no other
    /// instrument's sources; a read broker truth stays read.
    #[test]
    fn a_subset_supplies_its_instrument_as_the_whole_does() {
        use stock_domain::arrow_schema::Timeframe;
        use stock_domain::quality::Quality;

        use crate::families::fixtures::{flat_days, lot};
        use crate::sources::QuoteObservation;

        let mut whole = Sources::default();
        for instrument in ["000001", "000002"] {
            whole.set_bars(
                MarketId::Kr,
                instrument,
                Timeframe::D1,
                flat_days(20, 10_000),
            );
        }
        whole.set_quote(
            MarketId::Kr,
            "000001",
            QuoteObservation {
                quality: Quality::Healthy,
                as_of_ns: 1,
            },
        );
        whole.set_quote_max_age_ns(30_000_000_000);
        whole.set_broker_truth(std::iter::empty());
        whole.set_sessions(MarketId::Kr, vec![(0, 1)]);
        let part = whole.subset(MarketId::Kr, "000001");
        assert!(part.bars(MarketId::Kr, "000002", Timeframe::D1).is_none());
        assert_eq!(part.sessions(MarketId::Kr), Some(&[(0, 1)][..]));
        let names = ["d1_close", "atr_14", "truth_state", "quote_state"];
        let at = AsOf::at(21 * crate::families::fixtures::DAY);
        let subject = [lot(0)];
        assert_eq!(
            FeatureLayer::new(part).supply(&names, &subject, at),
            FeatureLayer::new(whole).supply(&names, &subject, at)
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
