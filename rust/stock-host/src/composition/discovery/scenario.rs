//! A ready candidate's revisions on discovery's pass (S6 E3b, judgment-layer design appendix E,
//! `strategies/judge/scenario.toml` on `discovery`; TRADING-PIPELINE §7-3, S7-7): `s1` the BRK pair
//! after its breakout to PB-BRK-PB; `s2s` / `s2c` that revision refused — the support revision
//! once on the same event, else the candidate closed `STRUCTURE_LOST`
//! (`SCENARIO_REVISION_REFUSED:<code>`); `s3` / `s3r` the next support after `X` broke on a D1
//! close since ready; `s4` / `s4c` a first scenario whose D1 bar was restated after it was built,
//! rebuilt on the attach path or, lost on the restated bar, closed.
//!
//! # A restated basis (`s4` / `s4c`, lead 2026-10-27)
//!
//! The US scenarios of 10-27 were built at 07:00 KST on 10-26 bars that still counted after-hours
//! prints; the final bars came at 20:20 and re-derived the facts, and nothing re-planned E, X or
//! H. The basis is read off the lane, stateless (a restart reads it the same): the instrument's
//! latest completed D1 bar is a later statement (`revision >= 1`) of a session completed by the
//! candidate's ready instant, received after it — the scenario read an earlier statement of that
//! bar, or none (a provisional US bar is withheld, `lake_daily.rs` "A provisional row").
//!
//! The rebuild is the attach path itself (`compose_setup`: the judged day's lines, the stage,
//! `setup_scenario_v2`) — the scenario as it would have been had the bar been final when it was
//! built; the same facts revise nothing; a detection that moved on, a horizon past or an input
//! missing is the ordinary machinery's (no revision, no close). Only a first revision is rebuilt,
//! and only once: the revision number is the machine's memory (`phase`), and the rebuild's own
//! revision is not first. A PB-BRK pair before its breakout is not rebuilt — its rebuilt scenario
//! would read as `BrkPb` and `s1` (the BRK → BRK-PB revision) would never fire; that is a fault
//! (`SCENARIO_REVISION_REFUSED`, reported once a day). A triggered or filled candidate is never
//! revised (`revisable_setup`, and the registry refuses anything past `ARMED`): a lot keeps the `X`
//! it froze.
//!
//! Each (candidate, restated bar revision) is composed at most once a boot (lead 2026-10-27, the
//! tick's latency): a rebuild that ran — revised, the same facts, lost, a detection moved on, a
//! horizon past, the PB-BRK fault — is handed to the runner with the plan
//! ([`super::DiscoveryPlan::basis_composed`]) and the scan keeps it
//! (`ScanRuntime::note_basis_composed`, memory only), so `d1_basis_restated` reads false for that
//! bar revision from the next pass on; a later revision of the bar is composed once again. Only a
//! rebuild that could not run (`compose_setup` waiting on an input) is tried on the next pass. A
//! restart composes each once more.
//!
//! # The machine's state
//!
//! [`phase`] reads it off the scenario and its setup, never off the revision count alone (lead
//! 2026-10-27): a support band's is `Support`; a PB-BRK pair's revised one is `BrkPb` (`s1`, or
//! `s4`'s rebuild after its breakout — the only revisions a ready PB-BRK pair's scenario takes
//! without a band); everything else is `Own`, the scenario as composed — `s4`'s rebuild of any
//! other pair among them.
//!
//! The breakout and the break are the feature layer's (`after_breakout_now`,
//! `after_breakout_at_ready`, `x_close_broken_since_ready`) over the D1 lane as the planner read it
//! (completed bars available by now, every quality and scale); the factories stay computation
//! (`setup_scenario_v2` at `AfterBreakout`, `next_support_v2`), run where the tag ran them — only
//! for a candidate their rows can reach, after the feature cells say so, in registry order — so
//! their faults are the tag's. The support's ceiling is `min(X, the latest D1 close since ready)`,
//! `X` when no D1 bar began since ready (lead 6e 10-14 ④, §7 F-17: the refused revision's support
//! chance even before one). A factory that cannot answer (its calendar, an input missing) leaves
//! the support unknown: no revision, no close (⑦).

use std::collections::BTreeMap;

use stock_data::bar::Bar;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::candidate::{CandidateId, CandidateTerminalReason};
use stock_domain::entry::EntryState;
use stock_domain::numeric::Price;
use stock_domain::time::Pit4;
use stock_features::{Sources, Subject, SubjectAnchors, params};
use stock_judge::columns::input_missing;
use stock_judge::machines::{Scenario, ScenarioState};
use stock_judge::{Machine, Outcome};
use stock_strategy::ir::NormalizedStrategyIr;
use stock_strategy::lifecycle::{
    CandidateRecord, FIRST_SCENARIO_REVISION, FactoryRefusal, ScenarioFactory, ScenarioFacts,
    SetupStage, V2Inputs, V2Source, next_support_v2, setup_scenario_v2,
};
use stock_strategy::playbook::{self, Playbook};
use stock_strategy::registry::policy::DiscoveryRule;

use super::super::manage::judge::{self, Judgment, Number, StateArm, Truth};
use super::super::scan::same_facts;
use super::super::{BarStore, TruthView};
use super::{
    Discovering, PlanFault, ScenarioNote, Setups, Step, compose_setup, confluence_bands, read_atr,
    scenario_note, weekly_atr,
};

/// `s4`'s revision kind, the cause its note names.
const D1_BASIS_REVISED: &str = "D1_BASIS_REVISED";

/// A restated D1 bar as the rebuild's memory keys it: its end and its revision.
pub(in crate::composition) type BasisBar = (i64, u32);

/// Discovery's pass.
pub(in crate::composition) const DISCOVERY: &str = "discovery";

/// What a ready candidate's revision does, as the rows decided it.
pub(super) enum Revision {
    /// The scenario's next revision and its note.
    Revise(Box<ScenarioFacts>, ScenarioNote),
    /// The candidate closed, with the code that says why.
    Close(CandidateTerminalReason, String),
}

/// A factory's answer.
enum Answer {
    /// Its scenario.
    Revised(Box<ScenarioFacts>, ScenarioNote),
    /// No revision of this kind (the same facts, no band within reach, or a defect its fault
    /// names).
    None,
    /// It refused, with the code.
    Refused(&'static str),
    /// The attach path on a restated bar lost the structure, with its code (`s4c`).
    Lost(String),
    /// It could not answer: its calendar, an input missing.
    Unknown,
}

/// One ready candidate as the scenario table's host arms read it on discovery's pass.
pub(in crate::composition) struct RevisionCtx {
    /// The machine's state of its scenario ([`phase`]).
    state: ScenarioState,
    /// What the feature layer reads of it (E, the detection, ready, X, the buffer).
    subject: Subject,
    /// A WATCH or ARMED candidate of a SetupV2 package on a D1 scope.
    revisable: bool,
    /// At its first revision.
    first: bool,
    /// A support scenario.
    support: bool,
    /// Its pair trades PB-BRK.
    pair_brk: bool,
    /// Its X is known.
    floor_known: bool,
    /// The after-breakout factory's answer; `None` = not reached.
    brkpb: Option<Answer>,
    /// The next support's answer; `None` = not reached.
    next: Option<Answer>,
    /// Its first scenario's D1 bar was restated after it was built, and that bar revision was not
    /// composed yet this boot (module doc, "A restated basis").
    restated: bool,
    /// The attach path's answer on the restated bar; `None` = not reached.
    basis: Option<Answer>,
}

impl judge::Family for RevisionCtx {
    fn features(_machine: &str, _event: &str) -> &'static [&'static str] {
        &[]
    }

    fn supplied(name: &str) -> Option<Truth<Self>> {
        match name {
            "revisable_setup" => judge::truth(|c, _| Ok(c.revisable)),
            "first_revision" => judge::truth(|c, _| Ok(c.first)),
            "has_support" => judge::truth(|c, _| Ok(c.support)),
            "pair_brk" => judge::truth(|c, _| Ok(c.pair_brk)),
            "structure_floor_known" => judge::truth(|c, _| Ok(c.floor_known)),
            "brkpb_revision_ok" => {
                judge::truth(|c, _| Ok(matches!(c.brkpb, Some(Answer::Revised(..)))))
            }
            "brkpb_revision_refused" => {
                judge::truth(|c, _| Ok(matches!(c.brkpb, Some(Answer::Refused(_)))))
            }
            // ⑦: a factory that could not answer neither revises nor closes (the row holds).
            "next_support_found" => judge::truth(|c, _| match &c.next {
                Some(Answer::Revised(..)) => Ok(true),
                Some(Answer::None | Answer::Refused(_) | Answer::Lost(_)) | None => Ok(false),
                Some(Answer::Unknown) => Err(input_missing("next_support")),
            }),
            "next_support_refused" => {
                judge::truth(|c, _| Ok(matches!(c.next, Some(Answer::Refused(_)))))
            }
            "d1_basis_restated" => judge::truth(|c, _| Ok(c.restated)),
            // ⑦: a rebuild that could not answer neither revises nor closes (s4 / s4c hold).
            "basis_rebuild_ok" => {
                judge::truth(|c, _| Ok(matches!(c.basis, Some(Answer::Revised(..)))))
            }
            "basis_rebuild_refused" => {
                judge::truth(|c, _| Ok(matches!(c.basis, Some(Answer::Lost(_)))))
            }
            _ => None,
        }
    }

    fn state(_name: &str) -> Option<StateArm<Self>> {
        None
    }

    fn param(_name: &str) -> Option<Number<Self>> {
        None
    }
}

impl judge::FeatureSubject for RevisionCtx {
    fn subject(&self) -> Subject {
        self.subject.clone()
    }
}

/// The scenario machine's state of a ready candidate's scenario of a package `ir` (module doc,
/// "The machine's state"): a support band's, else a PB-BRK pair's revised one, else as composed.
pub fn phase(record: &CandidateRecord, ir: &NormalizedStrategyIr) -> ScenarioState {
    let Some(scenario) = record.scenario() else {
        return ScenarioState::Own;
    };
    // A pre-breakout scenario (2026-10-28) is the pair's own, not a support band's.
    if scenario
        .coordinates()
        .support()
        .is_some_and(stock_domain::scenario::SupportRevision::is_band)
    {
        return ScenarioState::Support;
    }
    let pair_brk = ir
        .discovery
        .policy_ref
        .as_ref()
        .and_then(DiscoveryRule::of)
        .and_then(|rule| rule.pair_of_scope(record.id().structural_scope()))
        .is_some_and(|(setup, timing)| playbook::of_pair(setup, timing) == Some(Playbook::Brk));
    if pair_brk && scenario.revision() != FIRST_SCENARIO_REVISION {
        ScenarioState::BrkPb
    } else {
        ScenarioState::Own
    }
}

/// The D1 lane as the planner reads it for a revision: every completed bar available by now
/// (whatever its quality and scale), its end the bar's own.
fn held_d1(bars: &BarStore, instrument: &str, now: i64) -> Vec<(Bar, i64)> {
    bars.completed(instrument, Timeframe::D1)
        .filter(|bar| bar.provenance.available_at_ns <= now)
        .map(|bar| (*bar.bar, bar.provenance.occurred_at_ns))
        .collect()
}

/// `instrument`'s latest completed D1 bar available by `now` when it is a later statement of a
/// session completed by `ready`, received after it (module doc, "A restated basis").
fn d1_basis_restated(bars: &BarStore, instrument: &str, ready: i64, now: i64) -> Option<BasisBar> {
    bars.completed(instrument, Timeframe::D1)
        .filter(|bar| bar.provenance.available_at_ns <= now)
        .last()
        .filter(|bar| {
            bar.provenance.revision >= 1
                && bar.provenance.occurred_at_ns <= ready
                && bar.provenance.available_at_ns > ready
        })
        .map(|bar| (bar.provenance.occurred_at_ns, bar.provenance.revision))
}

/// The feature-layer subject of a ready candidate: its scenario's E and X, the detection and
/// ready, the invalidation model's buffer when the package states one.
fn subject(record: &CandidateRecord, package: &Discovering<'_>, view: &TruthView) -> Subject {
    let coordinates = record.scenario().map(|scenario| scenario.coordinates());
    let mut values = BTreeMap::new();
    if let Some(buffer) = stock_strategy::position_policy_params(package.ir)
        .ok()
        .and_then(|position| {
            position
                .invalidation_model()
                .map(|model| model.invalidation_confirm_buffer_bps())
        })
    {
        values.insert(params::INVALIDATION_BUFFER_BPS, i64::from(buffer));
    }
    Subject {
        market: view.market,
        instrument: view.instrument.clone(),
        session: None,
        anchors: SubjectAnchors {
            // The breakout columns read the line a breakout is confirmed over: a pre-breakout
            // scenario's pivot, not its `E` inside the base (2026-10-28).
            entry_e: coordinates.map(|coordinates| coordinates.breakout_line()),
            x: coordinates.and_then(|coordinates| coordinates.structure_floor()),
            ready_ns: record.ready_at_ns(),
            detected_ns: Some(record.created().occurred_at_ns()),
            ..SubjectAnchors::default()
        },
        params: values,
        setup: None,
        score: None,
    }
}

/// The ready candidates the revision rows can reach on a view, and the feature layer's supply
/// over them (module doc).
pub(super) struct Revisable<'r> {
    records: Vec<&'r CandidateRecord>,
    supply: stock_features::Supply,
    ctxs: Vec<RevisionCtx>,
    /// The restated bars rebuilt on this pass, by candidate (module doc, "A restated basis").
    composed: Vec<(CandidateId, BasisBar)>,
}

impl<'r> Revisable<'r> {
    /// `records` (each a ready candidate of a setup package on a D1 scope, `package` its),
    /// supplied on `view`'s D1 lane.
    pub(super) fn supply(
        judgment: &Judgment,
        records: Vec<&'r CandidateRecord>,
        view: &TruthView,
        packages: &[&Discovering<'_>],
        bars: &BarStore,
        now: i64,
    ) -> Result<Revisable<'r>, String> {
        let subjects: Vec<Subject> = records
            .iter()
            .zip(packages)
            .map(|(record, package)| subject(record, package, view))
            .collect();
        let mut sources = Sources::default();
        sources.set_bars(
            view.market,
            &view.instrument,
            Timeframe::D1,
            held_d1(bars, &view.instrument, now),
        );
        let supply = judge::supply(judgment, Scenario::ID, DISCOVERY, &subjects, sources, now)
            .map_err(|error| error.to_string())?;
        Ok(Revisable {
            records,
            supply,
            ctxs: Vec::new(),
            composed: Vec::new(),
        })
    }

    /// The restated bars rebuilt on this pass, by candidate — the plan hands them to the scan,
    /// which composes none of them again this boot (module doc, "A restated basis").
    pub(super) fn take_composed(&mut self) -> Vec<(CandidateId, BasisBar)> {
        std::mem::take(&mut self.composed)
    }

    /// The `index`-th candidate's arms: the factories run when its rows can reach them, in the
    /// tag's order (the after-breakout revision, then the next support), then the rebuild on a
    /// restated D1 bar over `setups` (the judged day's) unless the scan composed that bar revision
    /// already (`composed`), their faults into `faults`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn judge(
        &mut self,
        index: usize,
        package: &Discovering<'_>,
        view: &TruthView,
        setups: &Setups<'_>,
        composed: Option<BasisBar>,
        bars: &BarStore,
        at: Pit4,
        faults: &mut Vec<PlanFault>,
    ) {
        let record = self.records[index];
        let row = judge::row_of(&self.supply, index);
        let scenario = record.scenario();
        let coordinates = scenario.map(|scenario| scenario.coordinates());
        let revisable = matches!(record.entry(), Some(EntryState::Watch | EntryState::Armed))
            && ScenarioFactory::of(package.ir) == Ok(ScenarioFactory::SetupV2);
        let first = scenario.is_some_and(|scenario| scenario.revision() == FIRST_SCENARIO_REVISION);
        // A support band's scenario (`has_support`); the pre-breakout line is the pair's own.
        let support = coordinates.is_some_and(|coordinates| {
            coordinates
                .support()
                .is_some_and(stock_domain::scenario::SupportRevision::is_band)
        });
        let pair = package.rule.pair_of_scope(record.id().structural_scope());
        let pair_brk = pair
            .is_some_and(|(setup, timing)| playbook::of_pair(setup, timing) == Some(Playbook::Brk));
        let floor_known =
            coordinates.is_some_and(|coordinates| coordinates.structure_floor().is_some());
        // s1 / s2's reach: the BRK pair's first revision, broken out now and not at ready.
        let brkpb = (revisable
            && first
            && !support
            && pair_brk
            && row.truth("after_breakout_now") == Some(true)
            && row.truth("after_breakout_at_ready") == Some(false))
        .then(|| after_breakout(record, package, view, bars, faults));
        // s2's support after a refusal, s3's after X broke.
        let refused = matches!(brkpb, Some(Answer::Refused(_)));
        let next = (revisable
            && (refused || (floor_known && row.truth("x_close_broken_since_ready") == Some(true))))
        .then(|| next_support(record, package, view, bars, at, faults));
        // s4 / s4c's reach: a first scenario whose D1 bar was restated after it was built, that
        // bar revision not composed yet.
        let restated_bar = (revisable && first && !support)
            .then(|| {
                record.ready_at_ns().and_then(|ready| {
                    d1_basis_restated(bars, &view.instrument, ready, at.decision_at_ns())
                })
            })
            .flatten()
            .filter(|bar| composed != Some(*bar));
        let restated = restated_bar.is_some();
        let basis = restated_bar.map(|bar| {
            let (answer, ran) = rebuilt(record, package, view, setups, bars, at, pair_brk, faults);
            if ran {
                self.composed.push((record.id().clone(), bar));
            }
            answer
        });
        self.ctxs.push(RevisionCtx {
            state: phase(record, package.ir),
            subject: subject(record, package, view),
            revisable,
            first,
            support,
            pair_brk,
            floor_known,
            brkpb,
            next,
            restated,
            basis,
        });
    }

    /// Decides the rows over the judged candidates and maps each to its effect, in order.
    pub(super) fn decide(self, judgment: &Judgment) -> Result<Vec<Option<Revision>>, String> {
        // The rebuilds' memory left with `take_composed`.
        let Revisable {
            records,
            supply,
            ctxs,
            composed: _,
        } = self;
        if ctxs.len() != records.len() {
            return Err("a revisable candidate left unjudged".to_owned());
        }
        if ctxs.is_empty() {
            return Ok(Vec::new());
        }
        let judged = judge::matrix_over(judgment, Scenario::ID, DISCOVERY, &ctxs, supply)
            .map_err(|error| error.to_string())?;
        let subjects: Vec<stock_judge::Subject<Scenario>> = ctxs
            .iter()
            .map(|ctx| stock_judge::Subject {
                state: ctx.state,
                event: Some(DISCOVERY.to_owned()),
            })
            .collect();
        let decided = stock_judge::decide_batch(&judgment.set().scenario, &subjects, &judged.atoms)
            .map_err(|error| error.to_string())?;
        Ok(decided
            .into_iter()
            .zip(ctxs)
            .map(|(decided, ctx)| {
                let Outcome::Decided(row) = decided.chain else {
                    // ⑦: undecided = no revision, no close.
                    return None;
                };
                match (row.row.as_str(), ctx.brkpb, ctx.next, ctx.basis) {
                    ("s1", Some(Answer::Revised(facts, note)), _, _)
                    | ("s2s" | "s3", _, Some(Answer::Revised(facts, note)), _)
                    | ("s4", _, _, Some(Answer::Revised(facts, note))) => {
                        Some(Revision::Revise(facts, note))
                    }
                    // S7-7: refused, and no support band under X.
                    ("s2c", Some(Answer::Refused(code)), _, _) => Some(Revision::Close(
                        CandidateTerminalReason::StructureLost,
                        format!("SCENARIO_REVISION_REFUSED:{code}"),
                    )),
                    // The structure is lost on the restated bar.
                    ("s4c", _, _, Some(Answer::Lost(code))) => Some(Revision::Close(
                        CandidateTerminalReason::StructureLost,
                        format!("SCENARIO_REVISION_REFUSED:{code}"),
                    )),
                    // s3r: the refusal is the fault already named.
                    _ => None,
                }
            })
            .collect())
    }
}

/// The first scenario rebuilt on its restated D1 bar (module doc, "A restated basis"): the attach
/// path's answer — a scenario other than the current one revises, the same one does not; a lost
/// structure closes (`s4c`); a detection that moved on, a horizon past or an input missing is the
/// ordinary machinery's. A PB-BRK pair rebuilt before its breakout is not revised (a fault).
/// With the answer, whether the rebuild ran (`false`: `compose_setup` waits on an input).
#[allow(clippy::too_many_arguments)]
fn rebuilt(
    record: &CandidateRecord,
    package: &Discovering<'_>,
    view: &TruthView,
    setups: &Setups<'_>,
    bars: &BarStore,
    at: Pit4,
    pair_brk: bool,
    faults: &mut Vec<PlanFault>,
) -> (Answer, bool) {
    let Some(scenario) = record.scenario() else {
        return (Answer::Unknown, false);
    };
    let answer = match compose_setup(record, package, view, setups, bars, at, faults) {
        Step::AttachNoted(facts, mut note) => {
            if pair_brk && note.code != Playbook::BrkPb.code() {
                faults.push(PlanFault {
                    scope: view.instrument.clone(),
                    code: "SCENARIO_REVISION_REFUSED",
                    detail: format!(
                        "{}: {D1_BASIS_REVISED} not rebuilt — a PB-BRK pair before its breakout \
                         keeps its first revision (s1 reads it)",
                        record.id()
                    ),
                });
                Answer::None
            } else if same_facts(scenario, &facts) {
                Answer::None
            } else {
                note.detail.push_str(&format!(
                    " revision={} cause={D1_BASIS_REVISED}",
                    scenario.revision() + 1
                ));
                Answer::Revised(Box::new(facts), note)
            }
        }
        Step::Close(CandidateTerminalReason::StructureLost, code) => Answer::Lost(code),
        Step::Attach(_) | Step::Close(..) => Answer::Unknown,
        Step::Wait => return (Answer::Unknown, false),
    };
    (answer, true)
}

/// The BRK pair's scenario after its breakout (TRADING-PIPELINE §7-3, the tag's `revise_setup`
/// past its gates): the V2 factory at `AfterBreakout` over the latest D1 close's ATR, the price
/// lane's last close, the confluence bands.
fn after_breakout(
    record: &CandidateRecord,
    package: &Discovering<'_>,
    view: &TruthView,
    bars: &BarStore,
    faults: &mut Vec<PlanFault>,
) -> Answer {
    let ir = package.ir;
    let instrument = view.instrument.as_str();
    let (Some(scenario), Some((_, timing))) = (
        record.scenario(),
        package.rule.pair_of_scope(record.id().structural_scope()),
    ) else {
        return Answer::Unknown;
    };
    let coordinates = scenario.coordinates();
    // The tag's order: the ATR's fault before an X it could not find.
    let (Some(calendar), Some(daily)) = (
        bars.calendar(view.market),
        bars.latest_completed(instrument, Timeframe::D1),
    ) else {
        return Answer::Unknown;
    };
    let Some(atr) = read_atr(view, daily.bar.close().scale(), faults) else {
        return Answer::Unknown;
    };
    let (Some(last), Some(invalidation)) = (
        bars.latest_completed(instrument, ir.entry.price_timeframe()),
        coordinates.structure_floor(),
    ) else {
        return Answer::Unknown;
    };
    let inputs = V2Inputs {
        market: view.market,
        last_price: last.bar.close(),
        atr_14: atr,
        atr_w1: weekly_atr(ir, bars, instrument, daily.bar, calendar, atr.price_scale()),
        source: V2Source::Setup {
            // The pair's pivot: a pre-breakout scenario's `E` rests under it (2026-10-28).
            entry: coordinates.breakout_line(),
            invalidation,
            detected_at_ns: record.created().occurred_at_ns(),
            timing,
            stage: SetupStage::AfterBreakout,
        },
        levels: confluence_bands(view, faults),
    };
    match setup_scenario_v2(ir, record, &inputs, calendar) {
        Ok(v2) if v2.playbook == Playbook::BrkPb => {
            let mut note = scenario_note(record, view.market, &v2);
            note.detail.push_str(&format!(
                " revision={} cause=BRK_TO_BRK_PB",
                scenario.revision() + 1
            ));
            Answer::Revised(Box::new(v2.scenario.facts), note)
        }
        // OVERHAUL-1103 O-5: the factory draws every PB-BRK pair after its breakout as PB-BRK-PB,
        // a stop over its cap recorded (`stop_over_cap` on the note) — it no longer turns one into
        // a support pullback. Any other playbook is a defect, said, never a silent drop: no
        // revision, no close.
        Ok(v2) => {
            faults.push(PlanFault {
                scope: instrument.to_owned(),
                code: "SCENARIO_REVISION_REFUSED",
                detail: format!(
                    "{}: BRK_TO_BRK_PB drew {}, not {}",
                    record.id(),
                    v2.playbook.code(),
                    Playbook::BrkPb.code()
                ),
            });
            Answer::None
        }
        Err(FactoryRefusal::CalendarUnknown { .. }) => Answer::Unknown,
        Err(refusal) => {
            faults.push(PlanFault {
                scope: instrument.to_owned(),
                code: "SCENARIO_REVISION_REFUSED",
                detail: format!("{}: {}", record.id(), refusal.code()),
            });
            Answer::Refused(refusal.code())
        }
    }
}

/// The next support band under `X` (Lead 46 L2, S7-7; the tag's `revise_to_support` past its
/// gates): `next_support_v2` under `min(X, the latest D1 close since ready)` — `X` when no D1 bar
/// began since ready (④) — at depth + 1, the last price the price lane's newest bar after the
/// latest D1 one, else that D1 close.
fn next_support(
    record: &CandidateRecord,
    package: &Discovering<'_>,
    view: &TruthView,
    bars: &BarStore,
    at: Pit4,
    faults: &mut Vec<PlanFault>,
) -> Answer {
    let ir = package.ir;
    let instrument = view.instrument.as_str();
    let now = at.decision_at_ns();
    let (Some(scenario), Some((_, timing)), Some(ready)) = (
        record.scenario(),
        package.rule.pair_of_scope(record.id().structural_scope()),
        record.ready_at_ns(),
    ) else {
        return Answer::Unknown;
    };
    let coordinates = scenario.coordinates();
    let Some(x) = coordinates.structure_floor() else {
        return Answer::Unknown;
    };
    let last_since: Option<Price> = bars
        .completed(instrument, Timeframe::D1)
        .filter(|bar| bar.provenance.available_at_ns <= now && bar.bar.ts_ns() >= ready)
        .last()
        .map(|bar| bar.bar.close());
    let ceiling = match last_since {
        Some(close) if close.raw() < x.raw() => close,
        _ => x,
    };
    let (Some(calendar), Some(daily)) = (
        bars.calendar(view.market),
        bars.latest_completed(instrument, Timeframe::D1),
    ) else {
        return Answer::Unknown;
    };
    let Some(atr) = read_atr(view, daily.bar.close().scale(), faults) else {
        return Answer::Unknown;
    };
    // The last price only records staleness and reach: before the session's first bar on the
    // price lane, the latest D1 close stands for it — never an earlier session's last bar.
    let last_price = bars
        .latest_completed(instrument, ir.entry.price_timeframe())
        .filter(|last| last.provenance.occurred_at_ns > daily.provenance.occurred_at_ns)
        .map_or_else(|| daily.bar.close(), |last| last.bar.close());
    let inputs = V2Inputs {
        market: view.market,
        last_price,
        atr_14: atr,
        // FIX-1025 H1 (lead 10-25): the support revision takes the weekly stop rule too.
        atr_w1: weekly_atr(ir, bars, instrument, daily.bar, calendar, atr.price_scale()),
        source: V2Source::Setup {
            // The definition's line (the revision's provenance): a pre-breakout scenario's pivot.
            entry: coordinates.breakout_line(),
            invalidation: x,
            detected_at_ns: record.created().occurred_at_ns(),
            timing,
            stage: SetupStage::First,
        },
        levels: confluence_bands(view, faults),
    };
    // A support band's chain carries on; the pair's own scenario — a pre-breakout one among them,
    // its pivot the definition's `E` (2026-10-28) — starts one.
    let (from_entry, depth) = match coordinates.support() {
        Some(support) if support.is_band() => (support.from_entry, support.depth.saturating_add(1)),
        _ => (coordinates.breakout_line(), 1),
    };
    match next_support_v2(
        ir, record, &inputs, ceiling, from_entry, depth, now, calendar,
    ) {
        Ok(Some(v2)) => {
            let mut note = scenario_note(record, view.market, &v2);
            note.detail.push_str(&format!(
                " revision={} cause=SCENARIO_NEXT_SUPPORT depth={depth}",
                scenario.revision() + 1
            ));
            Answer::Revised(Box::new(v2.scenario.facts), note)
        }
        Ok(None) => Answer::None,
        Err(FactoryRefusal::CalendarUnknown { .. }) => Answer::Unknown,
        Err(refusal) => {
            faults.push(PlanFault {
                scope: instrument.to_owned(),
                code: "SCENARIO_REVISION_REFUSED",
                detail: format!("{}: {}", record.id(), refusal.code()),
            });
            Answer::Refused(refusal.code())
        }
    }
}
