//! The scenario machine on the entry's wait (S6 E3a, judgment-layer design appendix E,
//! `strategies/judge/scenario.toml` on `entry_wait`): a `WATCH` or `ARMED` candidate of an X-model
//! package whose entry decision ended in a wait is weakened (`s7`, `SCENARIO_WEAKENED` — §4-1: a
//! fall back under the trigger weakens, it never invalidates) when the view's own trigger-lane
//! bar is the first since the touch to close under the trigger's break line — the feature layer's
//! `trigger_break_first` read once per trigger bar (`trigger_bar_own`, lead 6e 10-14 ③: the tag's
//! own-bar gate). A trigger lane the bar store cannot serve is that candidate's unknown — no
//! weakening — never its package's (§7 F-7).

use stock_features::Subject;
use stock_judge::machines::{Scenario, ScenarioState};
use stock_judge::{Cell, Machine, Outcome};
use stock_strategy::lifecycle::{CandidateRecord, FIRST_SCENARIO_REVISION};
use stock_strategy::registry::capability::CapabilityId;

use super::super::manage::judge::{self, Judgment, Number, StateArm, Truth};
use super::{Context, Package, PlanFailure, ScanError, own_bar};

/// The entry's wait.
pub(in crate::composition) const ENTRY_WAIT: &str = "entry_wait";
/// The weakening row.
const WEAKENED: &str = "s7";

/// One waiting candidate as the scenario table's host arms read it on `entry_wait`.
pub(in crate::composition) struct WaitCtx {
    /// What the feature layer reads of it (`trigger_break_first`: `E`, ready, the trigger lane).
    subject: Subject,
    /// Its package pins the §4-1 X/H scenario factory.
    x_model: bool,
    /// The view's own trigger-lane bar is the lane's latest completed one.
    own_bar: Cell<bool>,
}

impl judge::Family for WaitCtx {
    fn features(_machine: &str, _event: &str) -> &'static [&'static str] {
        &[]
    }

    fn supplied(name: &str) -> Option<Truth<Self>> {
        match name {
            "x_model" => judge::truth(|c, _| Ok(c.x_model)),
            "trigger_bar_own" => judge::truth(|c, _| c.own_bar.clone()),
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

impl judge::FeatureSubject for WaitCtx {
    fn subject(&self) -> Subject {
        self.subject.clone()
    }
}

/// Whether the view's own bar is its trigger lane's latest completed one (the tag's
/// `weakened_link` gate): the package binds `OHLCV.<trigger_tf>`, and `own_bar` finds the view's
/// fact as that bar; a lane the store cannot serve is unknown (the cause).
fn own_trigger_bar(package: &Package, context: &Context<'_>) -> Cell<bool> {
    let timeframe = package.ir.entry.trigger_tf;
    let capability = CapabilityId(format!("OHLCV.{}", timeframe.code()));
    let Some(requirement) = package.requirements.get(&capability) else {
        return Ok(false);
    };
    match own_bar(
        &capability,
        timeframe,
        requirement,
        context.view,
        context.bars,
    ) {
        Ok(bar) => Ok(bar.is_some()),
        Err(_) => Err(format!("BAR_STORE_UNFIT{{timeframe={}}}", timeframe.code())),
    }
}

/// The scenario machine's state of a candidate's scenario: a support's, else revised, else its
/// own.
fn phase(record: &CandidateRecord) -> ScenarioState {
    match record.scenario() {
        Some(scenario) if scenario.coordinates().support().is_some() => ScenarioState::Support,
        Some(scenario) if scenario.revision() != FIRST_SCENARIO_REVISION => ScenarioState::BrkPb,
        _ => ScenarioState::Own,
    }
}

/// For each of `waiting` (with its feature-layer subject), whether the scenario machine weakens
/// it on the entry's wait (module doc).
pub(super) fn weakened(
    judgment: &Judgment,
    package: &Package,
    waiting: Vec<(&CandidateRecord, Subject)>,
    context: &Context<'_>,
) -> Result<Vec<bool>, PlanFailure> {
    if waiting.is_empty() {
        return Ok(Vec::new());
    }
    let now = context.at.decision_at_ns();
    let own_bar = own_trigger_bar(package, context);
    let states: Vec<stock_judge::Subject<Scenario>> = waiting
        .iter()
        .map(|(record, _)| stock_judge::Subject {
            state: phase(record),
            event: Some(ENTRY_WAIT.to_owned()),
        })
        .collect();
    let subjects: Vec<Subject> = waiting.iter().map(|(_, subject)| subject.clone()).collect();
    let sources = super::entry::candidate_sources(context, true, &subjects);
    let ctxs: Vec<WaitCtx> = waiting
        .into_iter()
        .map(|(_, subject)| WaitCtx {
            subject,
            x_model: package.x_model,
            own_bar: own_bar.clone(),
        })
        .collect();
    let refused = |error: String| PlanFailure::Fatal(ScanError::Judgment(error));
    let judged = judge::matrix(judgment, Scenario::ID, ENTRY_WAIT, &ctxs, sources, now)
        .map_err(|error| refused(error.to_string()))?;
    let decided = stock_judge::decide_batch(&judgment.set().scenario, &states, &judged.atoms)
        .map_err(|error| refused(error.to_string()))?;
    Ok(decided
        .iter()
        .map(|decided| matches!(&decided.chain, Outcome::Decided(row) if row.row == WEAKENED))
        .collect())
}
