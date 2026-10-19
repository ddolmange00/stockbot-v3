//! A held lot's judgment (judgment-layer design §12-1, preservation map A–C): the lot's machines
//! over the shipped tables (`strategies/judge`, `stock_judge::TableSet`), composed, each request
//! through the `gate` table, then the effector.
//!
//! # One event, one lot
//!
//! ```text
//! scheduler   the event's skips: a lot gone, a print of the old basis (LIVE-12), a lot frozen
//!             on a contradiction or in unknown recovery (held once an episode, nothing judged
//!             - preservation map S3/S4, M2), an ACCUMULATE lot on a price event
//! observe     the lot's counters - memory, no decision: the session count, the focus watch, the
//!             LIVE-12 3b suspicion (its hold is the record), the high water, the streak
//! machines    MatrixInput: the judgment layer's columns from the lot (`Family` arms: one Rust
//!             expression per predicate the catalogue says the host supplies, per state value,
//!             per parameter), the feature layer's from `stock_features::FeatureLayer` over the
//!             lot's lanes → AtomMatrix → decide (one subject)
//! compose     one sell by the compose order, the highest raise, one add (`stock_judge::compose`)
//! gate        each request one subject, judged after the requests before it took effect (a sell
//!             now working on the instrument, the tick's cash): what `Work` always read
//! effector    reducer events, plans, tape links, holds, records (`effect`)
//! ```
//!
//! Held lots are judged one lot at a time in position-id order, a matrix of one subject: a lot's
//! gate reads what the lots before it did. The judgment layer's column width serves the scans.
//!
//! What a matrix of one table and one event reads is resolved once at boot ([`Judgment::boot`]):
//! every predicate the event's rows read, and for each the arm that supplies it - a definition's
//! values (the feature layer's, a parameter, a judgment-state value) or the host's own column. A
//! name no arm supplies refuses the boot: the coverage check is the boot itself.
//!
//! The scan judges its candidates with the same machinery (`super::super::scan::entry`: the
//! entry machine on `scan`, a candidate family of its own), so the boot resolves that matrix too
//! and the families, the rows and the matrix are the composition's.

mod bar;
mod clock;
mod close;
mod closed;
mod disclosure;
mod drain;
mod effect;
mod ext;
mod human;
mod invalid;
mod kill;
mod ladder_mark;
mod levels;
mod lot;
mod main;
mod mark;
mod memory;
mod pyramid;
mod request;
mod rung;
mod take_profit;
mod withdraw;
mod zone;

use std::collections::{BTreeMap, BTreeSet};

/// The raise guard's episode mark (`effect::raise`), which `rollback-memory` takes out.
pub(in crate::composition::manage) use effect::RAISE_OVER_PRICE_KEY;

use stock_data::calendar::MarketCalendar;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::numeric::Fixed;
use stock_features::{
    AsOf, ExtendedTape, FactSnapshot, FeatureLayer, SessionActivity, Sources, Subject,
    SubjectExplanation, Supply,
};
use stock_judge::catalogue::{Catalogue, NameKind};
use stock_judge::machines::{
    Arbitration, Candidate, Entry, Exit, Extended, Gate, Invalid, Ladder, LadderRearm, Pm,
    Scenario, Tp1, ZoneAdd, ZoneResist, ZoneSupport,
};
use stock_judge::{AtomMatrix, Cell, Decisions, Machine, MatrixInputBuilder, Outcome, TableSet};
use stock_strategy::eval::{Column, Kleene};
use stock_strategy::registry::capability::CapabilityId;

use super::{
    BarStore, Cause, HoldReason, ManageError, ManagedLot, STRUCTURE_CONFLUENCE, TruthView, Work,
    hold_with, readable_bars, session_activity,
};
use crate::composition::derive::{SESSION_TURNOVER, SESSION_VOLUME, TICK_RVOL};

use super::view::{TraceKey, Traces};
pub(super) use bar::bar_tick;
pub(super) use clock::clock_tick;
pub(super) use close::close_tick;
pub(super) use closed::closed_tick;
pub(super) use disclosure::disclosure_tick;
pub(super) use drain::drain_tick;
pub(super) use ext::ext_tick;
pub(super) use human::human_tick;
pub(super) use kill::kill_tick;
pub(super) use ladder_mark::ladder_mark_tick;
pub(super) use main::main_tick;
pub(super) use mark::mark_tick;
pub use rung::leg_rearms;
pub(super) use take_profit::tp_watch_tick;
pub use take_profit::{
    BandBasis, NEAR_STOP_DISARM_ATR_PPM, TP_ARM_ATR_PPM, TpWindow, near_stop_price, nearer_stop,
    tp_window,
};
pub(super) use withdraw::withdraw_tick;

/// The events of the exit table the host judges on so far (S6 slices: a print, a bar, the
/// clock, the close window, the judged day's settled close, an extended session's observation,
/// a human command, the candidate's close and a filing).
const EXIT_EVENTS: [&str; 9] = [
    "mark",
    "bar",
    "clock",
    "close_window",
    "d1_settled",
    "ext",
    "human",
    "candidate_closed",
    "disclosure",
];

/// The entry table's one event: the scan's evaluation of a candidate on a view.
pub(in crate::composition) const ENTRY_EVENT: &str = "scan";

/// The events of the extended table (an extended session's observation, the first regular print
/// after a breach the account could not order in - D6).
const EXTENDED_EVENTS: [&str; 2] = ["ext", "first_regular_mark"];

/// The events of the ladder table, each rung a subject: a print's re-arm then its legs, the main
/// trigger and its sent main entry, an armed pyramid's plan withdrawal, the candidate's close,
/// the drain, the clock's withdrawals.
const LADDER_EVENTS: [&str; 8] = [
    "mark_rearm",
    "mark",
    "main_trigger",
    "main_sent",
    "pyramid_armed",
    "candidate_closed",
    "drain",
    "clock",
];

/// A host column of one subject: its value, or why it is blank.
pub(in crate::composition) type Truth<C> = fn(&C, &FeatureRow<'_>) -> Cell<bool>;
/// A host number column.
pub(in crate::composition) type Number<C> = fn(&C, &FeatureRow<'_>) -> Cell<Fixed>;
/// A host code column.
pub(in crate::composition) type Code<C> = fn(&C, &FeatureRow<'_>) -> Cell<String>;

/// A judgment-state value's arm.
pub(in crate::composition) enum StateArm<C> {
    /// A truth.
    Truth(Truth<C>),
    /// A number.
    Number(Number<C>),
    /// A code.
    Code(Code<C>),
}

/// The subjects of one kind of matrix (a held lot, a request) and the host's arms for them. Each
/// arm is one Rust expression; every name the catalogue says the host supplies for the family's
/// tables has one, or the runtime does not boot.
pub(in crate::composition) trait Family: Sized {
    /// The feature layer's columns the arms and the level functions of `machine`'s matrix on
    /// `event` read beyond what the definitions read.
    fn features(machine: &str, event: &str) -> &'static [&'static str];

    /// The predicate `name`, when the host supplies it for this family.
    fn supplied(name: &str) -> Option<Truth<Self>>;

    /// The judgment-state value `name`.
    fn state(name: &str) -> Option<StateArm<Self>>;

    /// The parameter `name`, as the subject's axes resolve it.
    fn param(name: &str) -> Option<Number<Self>>;
}

/// A family whose subjects the feature layer reads ([`matrix`]); a family whose rows read no
/// feature column needs none ([`matrix_hosted`]: a candidate on the scan's events).
pub(in crate::composition) trait FeatureSubject {
    /// The subject as the feature layer reads it.
    fn subject(&self) -> Subject;
}

/// Truth arm (an explicit coercion site for a closure).
pub(in crate::composition) fn truth<C>(arm: Truth<C>) -> Option<Truth<C>> {
    Some(arm)
}

/// Number arm.
pub(in crate::composition) fn number<C>(arm: Number<C>) -> Option<Number<C>> {
    Some(arm)
}

/// One subject's row of the feature layer's columns: what an arm or a level function reads of
/// them.
pub(in crate::composition) struct FeatureRow<'a> {
    columns: &'a [(String, Column)],
    subject: usize,
}

impl FeatureRow<'_> {
    /// The number `name`, when the feature layer gave one.
    pub(in crate::composition) fn number(&self, name: &str) -> Option<Fixed> {
        match self.column(name)? {
            Column::Number(values) => values.get(self.subject).copied().flatten(),
            _ => None,
        }
    }

    /// The truth `name`.
    pub(in crate::composition) fn truth(&self, name: &str) -> Option<bool> {
        match self.column(name)? {
            Column::Bool(words) => Kleene::lane(words, self.subject),
            _ => None,
        }
    }

    /// The code `name`.
    pub(in crate::composition) fn code(&self, name: &str) -> Option<&str> {
        match self.column(name)? {
            Column::Code(values) => values.get(self.subject).and_then(|value| value.as_deref()),
            _ => None,
        }
    }

    fn column(&self, name: &str) -> Option<&Column> {
        self.columns
            .iter()
            .find(|(held, _)| held == name)
            .map(|(_, column)| column)
    }
}

/// What one table's matrix for one event reads, resolved at boot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Reads {
    /// Every predicate the event's rows read: what the matrix builds.
    predicates: BTreeSet<String>,
    /// The predicates the host supplies.
    supplied: Vec<String>,
    /// The judgment-state values the definitions read.
    states: Vec<String>,
    /// The parameters.
    params: Vec<String>,
    /// The feature layer's columns: its predicates, the values the definitions read and the
    /// family's own ([`Family::features`]).
    features: Vec<String>,
}

/// The tables the runtime boots on and what each matrix reads.
#[derive(Clone, Debug)]
pub struct Judgment {
    set: TableSet,
    reads: BTreeMap<(&'static str, &'static str), Reads>,
}

impl Judgment {
    /// Loads the shipped table set against the reason registry (design §12-1 B) and resolves
    /// every matrix the host builds: a set that fails a check, or a name no arm supplies,
    /// refuses the boot.
    ///
    /// # Errors
    ///
    /// [`ManageError::Judgment`] (or the table set's own refusal) naming what does not resolve.
    pub fn boot() -> Result<Judgment, ManageError> {
        let set = TableSet::shipped()?;
        let mut reads = BTreeMap::new();
        let catalogue = &set.catalogue;
        for event in EXIT_EVENTS {
            let predicates = set.exit.predicates_for(Some(event));
            let read = resolve::<lot::LotCtx<'static>>(catalogue, Exit::ID, event, predicates)?;
            reads.insert((Exit::ID, event), read);
        }
        for event in EXTENDED_EVENTS {
            let predicates = set.extended.predicates_for(Some(event));
            let read = resolve::<lot::LotCtx<'static>>(catalogue, Extended::ID, event, predicates)?;
            reads.insert((Extended::ID, event), read);
        }
        for event in LADDER_EVENTS {
            let predicates = set.ladder.predicates_for(Some(event));
            let read = resolve::<rung::RungCtx<'static>>(catalogue, Ladder::ID, event, predicates)?;
            reads.insert((Ladder::ID, event), read);
        }
        // The kill: the re-arm latch.
        let predicates = set.ladder_rearm.predicates_for(Some("kill"));
        let read = resolve::<lot::LotCtx<'static>>(catalogue, LadderRearm::ID, "kill", predicates)?;
        reads.insert((LadderRearm::ID, "kill"), read);
        // The candidate's close: the re-arm latch (the lot).
        let predicates = set.ladder_rearm.predicates_for(Some("candidate_closed"));
        let read = resolve::<lot::LotCtx<'static>>(
            catalogue,
            LadderRearm::ID,
            "candidate_closed",
            predicates,
        )?;
        reads.insert((LadderRearm::ID, "candidate_closed"), read);
        let predicates = set.pm.predicates_for(Some("bar"));
        let read = resolve::<lot::LotCtx<'static>>(catalogue, Pm::ID, "bar", predicates)?;
        reads.insert((Pm::ID, "bar"), read);
        // FLOW-1018 §1-7: the TP1 machine on a print.
        let predicates = set.tp1.predicates_for(Some("mark"));
        let read = resolve::<lot::LotCtx<'static>>(catalogue, Tp1::ID, "mark", predicates)?;
        reads.insert((Tp1::ID, "mark"), read);
        // The zone machine's three sub-machines on a bar, and the scenario's revisions of a held
        // lot they derive.
        for (machine, predicates) in [
            (ZoneResist::ID, set.zone_resist.predicates_for(Some("bar"))),
            (
                ZoneSupport::ID,
                set.zone_support.predicates_for(Some("bar")),
            ),
            (ZoneAdd::ID, set.zone_add.predicates_for(Some("bar"))),
        ] {
            let read = resolve::<lot::LotCtx<'static>>(catalogue, machine, "bar", predicates)?;
            reads.insert((machine, "bar"), read);
        }
        // The core invalidation's freeze event and its bar.
        for event in ["freeze", "bar"] {
            let predicates = set.invalid.predicates_for(Some(event));
            let read = resolve::<lot::LotCtx<'static>>(catalogue, Invalid::ID, event, predicates)?;
            reads.insert((Invalid::ID, event), read);
        }
        for event in ["zone_strengthen", "zone_weaken"] {
            let predicates = set.scenario.predicates_for(Some(event));
            let read = resolve::<lot::LotCtx<'static>>(catalogue, Scenario::ID, event, predicates)?;
            reads.insert((Scenario::ID, event), read);
        }
        // A candidate's scenario on the entry's wait (`scan::scenario`).
        let predicates = set
            .scenario
            .predicates_for(Some(crate::composition::scan::scenario::ENTRY_WAIT));
        let read = resolve::<crate::composition::scan::scenario::WaitCtx>(
            catalogue,
            Scenario::ID,
            crate::composition::scan::scenario::ENTRY_WAIT,
            predicates,
        )?;
        reads.insert(
            (Scenario::ID, crate::composition::scan::scenario::ENTRY_WAIT),
            read,
        );
        // ... and on discovery's pass (`discovery::scenario`).
        let predicates = set
            .scenario
            .predicates_for(Some(crate::composition::discovery::scenario::DISCOVERY));
        let read = resolve::<crate::composition::discovery::scenario::RevisionCtx>(
            catalogue,
            Scenario::ID,
            crate::composition::discovery::scenario::DISCOVERY,
            predicates,
        )?;
        reads.insert(
            (
                Scenario::ID,
                crate::composition::discovery::scenario::DISCOVERY,
            ),
            read,
        );
        let predicates = set.gate.predicates_for(Some("request"));
        let read = resolve::<request::RequestCtx<'static>>(
            catalogue,
            Gate::ID,
            "request",
            predicates.clone(),
        )?;
        // A trigger's request through the same rows (`plan::gate`): its own arms for the same
        // names — one matrix shape, whichever family a request is of.
        let entry = resolve::<crate::composition::plan::gate::EntryCtx<'static>>(
            catalogue,
            Gate::ID,
            "request",
            predicates,
        )?;
        if entry != read {
            return Err(ManageError::Judgment(format!(
                "the gate's request rows resolve differently for a lot ({read:?}) and an entry \
                 ({entry:?})"
            )));
        }
        reads.insert((Gate::ID, "request"), read);
        // One account's tick in one arbitration (`plan::arbitration`, A7).
        let predicates = set
            .arbitration
            .predicates_for(Some(crate::composition::plan::arbitration::ARBITRATE));
        let read = resolve::<crate::composition::plan::arbitration::ArbCtx>(
            catalogue,
            Arbitration::ID,
            crate::composition::plan::arbitration::ARBITRATE,
            predicates,
        )?;
        reads.insert(
            (
                Arbitration::ID,
                crate::composition::plan::arbitration::ARBITRATE,
            ),
            read,
        );
        // The venue's refusal of a candidate's own entry: the session's latch (`t0r`).
        let predicates = set
            .gate
            .predicates_for(Some(crate::composition::plan::gate::ENTRY_REJECTED));
        let read = resolve::<crate::composition::plan::gate::EntryCtx<'static>>(
            catalogue,
            Gate::ID,
            crate::composition::plan::gate::ENTRY_REJECTED,
            predicates,
        )?;
        reads.insert(
            (Gate::ID, crate::composition::plan::gate::ENTRY_REJECTED),
            read,
        );
        // The scan's: a candidate's entry on a view (`scan::entry`).
        let predicates = set.entry.predicates_for(Some(ENTRY_EVENT));
        let read = resolve::<crate::composition::scan::entry::CandidateCtx>(
            catalogue,
            Entry::ID,
            ENTRY_EVENT,
            predicates,
        )?;
        reads.insert((Entry::ID, ENTRY_EVENT), read);
        // A candidate's own machine on the scan's events (`scan::candidate`).
        for event in crate::composition::scan::candidate::EVENTS {
            let predicates = set.candidate.predicates_for(Some(event));
            let read = resolve::<crate::composition::scan::candidate::RecordCtx>(
                catalogue,
                Candidate::ID,
                event,
                predicates,
            )?;
            reads.insert((Candidate::ID, event), read);
        }
        // ... and on discovery's pass (`discovery::candidate`).
        let predicates = set
            .candidate
            .predicates_for(Some(crate::composition::discovery::candidate::DISCOVERY));
        let read = resolve::<crate::composition::discovery::candidate::DiscoveryCtx>(
            catalogue,
            Candidate::ID,
            crate::composition::discovery::candidate::DISCOVERY,
            predicates,
        )?;
        reads.insert(
            (
                Candidate::ID,
                crate::composition::discovery::candidate::DISCOVERY,
            ),
            read,
        );
        Ok(Judgment { set, reads })
    }

    /// The set.
    pub(in crate::composition) fn set(&self) -> &TableSet {
        &self.set
    }

    /// What the matrix of `machine` on `event` reads.
    fn reads(&self, machine: &'static str, event: &'static str) -> Result<&Reads, ManageError> {
        self.reads.get(&(machine, event)).ok_or_else(|| {
            ManageError::Judgment(format!(
                "no matrix of `{machine}` on `{event}` was resolved"
            ))
        })
    }

    /// The decision fingerprint's judgment part: the set's hashes by table.
    pub(super) fn fingerprint(&self) -> BTreeMap<&'static str, String> {
        self.set.fingerprint()
    }
}

/// Resolves what a matrix over `predicates` reads, against the family's arms (module doc).
fn resolve<F: Family>(
    catalogue: &Catalogue,
    machine: &str,
    event: &str,
    predicates: BTreeSet<String>,
) -> Result<Reads, ManageError> {
    let mut supplied = BTreeSet::new();
    let mut states = BTreeSet::new();
    let mut params = BTreeSet::new();
    let mut features: BTreeSet<String> = F::features(machine, event)
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    for name in &predicates {
        let predicate = catalogue.predicate(name).ok_or_else(|| {
            ManageError::Judgment(format!("`{name}` is no predicate of the catalogue"))
        })?;
        match predicate.definition() {
            Some(program) => {
                for bound in program.bindings() {
                    let target = match bound.kind {
                        NameKind::Feature => &mut features,
                        NameKind::Param => &mut params,
                        NameKind::State => &mut states,
                        NameKind::Predicate => {
                            return Err(ManageError::Judgment(format!(
                                "`{name}`'s definition reads the predicate `{}`",
                                bound.name
                            )));
                        }
                    };
                    target.insert(bound.name.clone());
                }
            }
            None if stock_features::spec(name).is_some() => {
                features.insert(name.clone());
            }
            None => {
                supplied.insert(name.clone());
            }
        }
    }
    let unarmed = |kind: &str, name: &str| {
        ManageError::Judgment(format!("the host supplies no {kind} `{name}`"))
    };
    for name in &supplied {
        F::supplied(name).ok_or_else(|| unarmed("predicate", name))?;
    }
    for name in &states {
        F::state(name).ok_or_else(|| unarmed("state value", name))?;
    }
    for name in &params {
        F::param(name).ok_or_else(|| unarmed("parameter", name))?;
    }
    for name in &features {
        if stock_features::spec(name).is_none() {
            return Err(ManageError::Judgment(format!(
                "`{name}` is no column of the feature layer"
            )));
        }
    }
    Ok(Reads {
        predicates,
        supplied: supplied.into_iter().collect(),
        states: states.into_iter().collect(),
        params: params.into_iter().collect(),
        features: features.into_iter().collect(),
    })
}

/// One matrix built: the atoms, and the feature layer's supply — its columns the level functions
/// read, each subject's explanation (the filing a verdict fired on …).
pub(in crate::composition) struct Judged {
    /// The atoms.
    pub(in crate::composition) atoms: AtomMatrix,
    supply: Supply,
}

impl Judged {
    /// Subject `subject`'s row of the feature layer's columns.
    pub(in crate::composition) fn row(&self, subject: usize) -> FeatureRow<'_> {
        FeatureRow {
            columns: &self.supply.columns,
            subject,
        }
    }

    /// What subject `subject`'s kernels recorded.
    pub(in crate::composition) fn explanation(
        &self,
        subject: usize,
    ) -> Option<&SubjectExplanation> {
        self.supply.explanation(subject)
    }
}

/// Builds the matrix of `machine` on `event` over `subjects` (module doc): the feature layer's
/// columns first — the host's arms read some of them — then the host's own.
pub(in crate::composition) fn matrix<F: Family + FeatureSubject>(
    judgment: &Judgment,
    machine: &'static str,
    event: &'static str,
    subjects: &[F],
    sources: Sources,
    now: i64,
) -> Result<Judged, ManageError> {
    let feature_subjects: Vec<Subject> = subjects.iter().map(FeatureSubject::subject).collect();
    let supply = supply(judgment, machine, event, &feature_subjects, sources, now)?;
    matrix_over(judgment, machine, event, subjects, supply)
}

/// The feature layer's supply of the matrix of `machine` on `event` over `subjects` at `now`: the
/// columns its definitions and its family's arms read ([`Family::features`]), and each subject's
/// explanation.
pub(in crate::composition) fn supply(
    judgment: &Judgment,
    machine: &'static str,
    event: &'static str,
    subjects: &[Subject],
    sources: Sources,
    now: i64,
) -> Result<Supply, ManageError> {
    let reads = judgment.reads(machine, event)?;
    let names: Vec<&str> = reads.features.iter().map(String::as_str).collect();
    FeatureLayer::new(sources)
        .supply(&names, subjects, AsOf::at(now))
        .map_err(|error| ManageError::Judgment(error.to_string()))
}

/// [`matrix_over`] for an event whose rows read no feature column — the boot resolved it, else
/// this refuses rather than judge them blind ([`lanes_unread`]): nothing is supplied, so the
/// subjects need no feature-layer subject.
pub(in crate::composition) fn matrix_hosted<F: Family>(
    judgment: &Judgment,
    machine: &'static str,
    event: &'static str,
    subjects: &[F],
    now: i64,
) -> Result<Judged, ManageError> {
    let sources = lanes_unread(judgment, machine, event)?;
    let supply = supply(judgment, machine, event, &[], sources, now)?;
    matrix_over(judgment, machine, event, subjects, supply)
}

/// Subject `subject`'s row of `supply`, before its matrix is built: what a host reads of the
/// feature layer to make an arm's value (the scan's guards).
pub(in crate::composition) fn row_of(supply: &Supply, subject: usize) -> FeatureRow<'_> {
    FeatureRow {
        columns: &supply.columns,
        subject,
    }
}

/// [`matrix`] over a supply already made ([`supply`]): the host's arms over `subjects`, whose
/// [`FeatureSubject::subject`]s the supply was made for, in order.
pub(in crate::composition) fn matrix_over<F: Family>(
    judgment: &Judgment,
    machine: &'static str,
    event: &'static str,
    subjects: &[F],
    supply: Supply,
) -> Result<Judged, ManageError> {
    let reads = judgment.reads(machine, event)?;
    let row = |subject: usize| FeatureRow {
        columns: &supply.columns,
        subject,
    };
    let missing = |name: &str| ManageError::Judgment(format!("no arm for `{name}`"));
    let mut builder = MatrixInputBuilder::new(subjects.len());
    for name in &reads.supplied {
        let arm = F::supplied(name).ok_or_else(|| missing(name))?;
        builder.truths(
            name,
            subjects
                .iter()
                .enumerate()
                .map(|(index, subject)| arm(subject, &row(index))),
        )?;
    }
    for name in &reads.states {
        match F::state(name).ok_or_else(|| missing(name))? {
            StateArm::Truth(arm) => builder.truths(
                name,
                subjects
                    .iter()
                    .enumerate()
                    .map(|(index, subject)| arm(subject, &row(index))),
            )?,
            StateArm::Number(arm) => builder.numbers(
                name,
                subjects
                    .iter()
                    .enumerate()
                    .map(|(index, subject)| arm(subject, &row(index))),
            )?,
            StateArm::Code(arm) => builder.codes(
                name,
                subjects
                    .iter()
                    .enumerate()
                    .map(|(index, subject)| arm(subject, &row(index))),
            )?,
        }
    }
    for name in &reads.params {
        let arm = F::param(name).ok_or_else(|| missing(name))?;
        builder.numbers(
            name,
            subjects
                .iter()
                .enumerate()
                .map(|(index, subject)| arm(subject, &row(index))),
        )?;
    }
    builder.supplied(supply.columns.clone(), supply.causes.clone())?;
    let input = builder.build()?;
    let atoms = AtomMatrix::build(&judgment.set.catalogue, &input, &reads.predicates)?;
    Ok(Judged { atoms, supply })
}

/// What the feature layer reads of one lot's instrument: its completed lanes the decision may
/// read (on the lot's price scale, the host's `readable_bars`), the session's activity and the
/// last market event — filled for the inputs the requested columns name (`stock_features::spec`).
pub(super) struct LotLanes<'a> {
    /// The lot.
    pub(super) lot: &'a ManagedLot,
    /// Its instrument's truth.
    pub(super) view: Option<&'a TruthView>,
    /// The bars.
    pub(super) bars: Option<&'a BarStore>,
    /// The package's trigger timeframe.
    pub(super) trigger_tf: Timeframe,
    /// The account's feature-layer inputs at the tick (`AccountGates::sources`).
    pub(super) sources: &'a Sources,
    /// The extended session observed and its tape, on an extended observation.
    pub(super) extended: Option<(&'a str, &'a ExtendedTape)>,
}

/// Holds `lot` UNJUDGED under `cause` for each row of `decided` an unknown left undecided — the
/// chain's, then the independent ones — named `<machine>.<row>: <atom>=<causes>,…` (once an
/// episode, as every hold).
pub(super) fn hold_unjudged<M: Machine>(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    cause: Cause,
    decided: &Decisions<M>,
) {
    let chain = match &decided.chain {
        Outcome::Unjudged { row, atoms } => Some((row, atoms)),
        Outcome::Decided(_) => None,
    };
    let independent = decided
        .independent_unjudged
        .iter()
        .map(|(row, atoms)| (row, atoms));
    for (row, atoms) in chain.into_iter().chain(independent) {
        let detail = atoms
            .iter()
            .map(|atom| format!("{}={}", atom.atom, atom.causes.join("+")))
            .collect::<Vec<_>>()
            .join(",");
        hold_with(
            work,
            lot,
            cause,
            HoldReason::Unjudged,
            Some(format!("{}.{row}: {detail}", M::ID)),
        );
    }
}

/// The sources of an event that carries no lanes (the kill): none — the boot resolved that its
/// rows read no feature column, else this refuses rather than judge them blind.
pub(super) fn lanes_unread(
    judgment: &Judgment,
    machine: &'static str,
    event: &'static str,
) -> Result<Sources, ManageError> {
    let reads = judgment.reads(machine, event)?;
    if reads.features.is_empty() {
        Ok(Sources::default())
    } else {
        Err(ManageError::Judgment(format!(
            "`{machine}` on `{event}` reads the feature columns {:?}, but the event carries no \
             lanes",
            reads.features
        )))
    }
}

/// The sources the feature layer reads for `lanes` at `now`, for the columns of `reads`: the
/// instrument's part of the account's (`Sources::subset` — the broker's row, the quote, VI,
/// designation, market event, disclosures, the M1 lane's receipt, the market's sessions), then
/// what the event carries — the bars (until the bar store moves to the layer), the session's
/// activity of its view, an extended session's tape.
pub(super) fn lot_sources(
    judgment: &Judgment,
    machine: &'static str,
    event: &'static str,
    lanes: &LotLanes<'_>,
    calendar: &dyn MarketCalendar,
    now: i64,
) -> Result<Sources, ManageError> {
    let reads = judgment.reads(machine, event)?;
    let inputs = inputs_of(&reads.features);
    let lot = lanes.lot;
    let market = lot.market();
    let instrument = lot.instrument();
    let scale = lot.state.avg_price().scale();
    let mut sources = lanes.sources.subset(market, instrument);
    if let Some(bars) = lanes.bars {
        for (input, tf) in [
            ("bars_d1", Timeframe::D1),
            ("bars_m15", Timeframe::M15),
            ("bars_m5", Timeframe::M5),
            ("bars_m1", Timeframe::M1),
            ("bars_trigger", lanes.trigger_tf),
        ] {
            if inputs.contains(input) {
                sources.set_bars(
                    market,
                    instrument,
                    tf,
                    readable_bars(bars, instrument, tf, scale, now),
                );
            }
        }
    }
    if inputs.contains("session_activity")
        && let Some(view) = lanes.view
        && let Some((fact, quality)) = session_activity(view, calendar, now)
    {
        sources.set_session_activity(
            market,
            instrument,
            SessionActivity {
                quality,
                turnover: fact.values.get(SESSION_TURNOVER).copied(),
                volume: fact.values.get(SESSION_VOLUME).copied(),
                tick_rvol: fact.values.get(TICK_RVOL).copied(),
                observed_ns: fact.occurred_at_ns,
            },
        );
    }
    if inputs.contains("bars_ext")
        && let Some((session, tape)) = lanes.extended
    {
        sources.set_extended(market, instrument, session, tape.clone());
    }
    // The view's STRUCTURE.CONFLUENCE fact (the zone machine's band), as the view holds it: its
    // own quality is what the tag's zone step judged (`zone_fact`).
    if inputs.contains("structure_confluence")
        && let Some(view) = lanes.view
        && let Some(fact) = view
            .facts
            .get(&CapabilityId(STRUCTURE_CONFLUENCE.to_owned()))
    {
        sources.set_fact(
            market,
            instrument,
            STRUCTURE_CONFLUENCE,
            FactSnapshot {
                capability_quality: fact.quality,
                occurred_ns: fact.occurred_at_ns,
                available_ns: fact.available_at_ns,
                values: fact.values.clone(),
                codes: fact.codes.clone(),
                flags: fact.flags.clone(),
            },
        );
    }
    Ok(sources)
}

/// The feature-layer inputs `columns` and the columns they read name (`ColumnSpec::input`).
fn inputs_of(columns: &[String]) -> BTreeSet<&'static str> {
    let mut inputs = BTreeSet::new();
    let mut todo: Vec<&str> = columns.iter().map(String::as_str).collect();
    let mut seen = BTreeSet::new();
    while let Some(name) = todo.pop() {
        if !seen.insert(name.to_owned()) {
            continue;
        }
        if let Some(spec) = stock_features::spec(name) {
            inputs.insert(spec.input);
            todo.extend(spec.reads.iter().copied());
        }
    }
    inputs
}

/// [`stock_judge::decide_batch`] for one lot's one `subject` on `atoms`, the machine's trace kept
/// in `traces` — its last chosen row and what its rows wait for, `judge_view`'s (design §14-2
/// G13; `view.rs`, "Last decision and waits").
pub(super) fn decide_lot<M: Machine>(
    traces: &Traces,
    lot: &ManagedLot,
    table: &stock_judge::Table<M>,
    subject: stock_judge::Subject<M>,
    atoms: &AtomMatrix,
    at_ns: i64,
) -> Result<Decisions<M>, ManageError> {
    let decided = stock_judge::decide_batch(table, std::slice::from_ref(&subject), atoms)?
        .into_iter()
        .next()
        .ok_or(ManageError::Internal("a decision for no lot"))?;
    traces.record(
        &lot.position_id,
        TraceKey::Machine(M::ID),
        table,
        &subject,
        0,
        &decided,
        atoms,
        at_ns,
    );
    Ok(decided)
}
