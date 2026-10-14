//! Discovery's rows of a candidate's own machine (S6 E2b, judgment-layer design appendix E,
//! `strategies/judge/candidate.toml` on `discovery`): one subject per identity of a package's
//! rule with no open candidate (`d1`: a recordable live signal discovers it) and per open
//! candidate (`i1` / `i2`: an intraday setup candidate gives way to the daily judgment or ends
//! with its session; `c1`–`c4`: its composition attaches or closes it). The kernels stay the
//! planner's computation — the detection readers, `intraday_end`, the three compositions — and
//! their results are the machine's inputs ([`DiscoveryCtx`]); the decided rows are their effects
//! (`super`). The signal's liveness is the feature layer's (`detection_live`,
//! `breakout_detector`, `setup_pair_live` over the view's structure facts) by the rule's kind; a
//! momentum identity's, its rank book's.
//!
//! The universe is no discovery judgment: it is the boundary every producer's signal passes
//! after the planner (the runner's `gate_kr_discoveries` / `gate_us_discoveries`, on the
//! detection's session).

use std::collections::BTreeMap;

use stock_domain::arrow_schema::Timeframe;
use stock_domain::candidate::CandidateState;
use stock_domain::market::MarketId;
use stock_domain::quality::Quality;
use stock_features::{FactSnapshot, SetupContext, Sources, Subject, SubjectAnchors};
use stock_judge::columns::input_missing;
use stock_judge::machines::{Candidate, CandidateState as Phase};
use stock_judge::{Cell, Decisions, Machine, Outcome};
use stock_strategy::ir::NormalizedStrategyIr;
use stock_strategy::lifecycle::ScenarioFactory;
use stock_strategy::registry::capability::CapabilityId;
use stock_strategy::registry::policy::{DiscoveryKind, DiscoveryRule};

use super::super::TruthView;
use super::super::manage::judge::{self, Judgment, Number, StateArm, Truth};

/// Discovery's pass.
pub(in crate::composition) const DISCOVERY: &str = "discovery";

/// The rows discovery acts on.
pub(super) const DISCOVER: &str = "d1";
pub(super) const SUPERSEDED_BY_D1: &str = "i1";
pub(super) const SESSION_ENDED: &str = "i2";
pub(super) const ATTACH: &str = "c1";
pub(super) const CLOSES: [&str; 3] = ["c2", "c3", "c4"];

/// The feature layer's breakout detector column (a `detector_counted` reads it against the
/// rule's set).
const DETECTOR: &str = "breakout_detector";

/// How an intraday setup candidate ends (`super::intraday_end`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum IntradayEnd {
    /// The daily judgment of its session names its pair.
    SupersededByD1,
    /// Its session has ended.
    SessionEnded,
}

/// One identity or open candidate on discovery's pass, as the candidate table's host arms read
/// it (module doc).
pub(in crate::composition) struct DiscoveryCtx {
    /// What the feature layer reads of it.
    subject: Subject,
    /// Its package's rule.
    rule: DiscoveryRule,
    /// A momentum identity: a member of its market's ready rank book.
    momentum_ready: bool,
    /// The registry would record its signal (`signal_recordable`); unknown without a detection
    /// the planner reads.
    recordable: Cell<bool>,
    /// Of an `M15_SETUP_*` scope.
    intraday: bool,
    /// An intraday candidate's end, as `intraday_end` judged it.
    end: Option<IntradayEnd>,
    /// An `OBSERVING` candidate's composition (`compose_outcome`); `None` = not composed.
    compose: Option<&'static str>,
}

impl DiscoveryCtx {
    /// An identity in `scope` with no open candidate: `recordable` the registry's answer to its
    /// signal.
    pub(super) fn identity(
        subject: Subject,
        rule: DiscoveryRule,
        scope: &str,
        momentum_ready: bool,
        recordable: Cell<bool>,
    ) -> DiscoveryCtx {
        DiscoveryCtx {
            intraday: DiscoveryRule::is_m15_scope(scope),
            subject,
            rule,
            momentum_ready,
            recordable,
            end: None,
            compose: None,
        }
    }

    /// An open candidate: its intraday end and its composition's outcome.
    pub(super) fn record(
        subject: Subject,
        rule: DiscoveryRule,
        scope: &str,
        end: Option<IntradayEnd>,
        compose: Option<&'static str>,
    ) -> DiscoveryCtx {
        DiscoveryCtx {
            subject,
            rule,
            momentum_ready: false,
            // An open candidate's identity records no new signal.
            recordable: Ok(false),
            intraday: DiscoveryRule::is_m15_scope(scope),
            end,
            compose,
        }
    }
}

impl judge::Family for DiscoveryCtx {
    fn features(machine: &str, event: &str) -> &'static [&'static str] {
        if machine == Candidate::ID && event == DISCOVERY {
            &[DETECTOR]
        } else {
            &[]
        }
    }

    fn supplied(name: &str) -> Option<Truth<Self>> {
        match name {
            "signal_recordable" => judge::truth(|c, _| c.recordable.clone()),
            "intraday_scope" => judge::truth(|c, _| Ok(c.intraday)),
            "intraday_superseded_by_d1" => {
                judge::truth(|c, _| Ok(c.end == Some(IntradayEnd::SupersededByD1)))
            }
            "intraday_session_ended" => {
                judge::truth(|c, _| Ok(c.end == Some(IntradayEnd::SessionEnded)))
            }
            _ => None,
        }
    }

    fn state(name: &str) -> Option<StateArm<Self>> {
        match name {
            "rule_breakout" => Some(StateArm::Truth(|c, _| {
                Ok(c.rule.kind() == DiscoveryKind::Breakout)
            })),
            "rule_setups" => Some(StateArm::Truth(|c, _| {
                Ok(c.rule.kind() == DiscoveryKind::Setups)
            })),
            "rule_momentum" => Some(StateArm::Truth(|c, _| {
                Ok(c.rule.kind() == DiscoveryKind::IntradayMomentum)
            })),
            // The tag's `rule.detectors().contains(..)`: a detector the rule does not count
            // discovers nothing.
            "detector_counted" => Some(StateArm::Truth(|c, row| {
                let detector = row.code(DETECTOR).ok_or_else(|| input_missing(DETECTOR))?;
                Ok(c.rule.detectors().contains(&detector))
            })),
            "momentum_ready" => Some(StateArm::Truth(|c, _| Ok(c.momentum_ready))),
            "compose_outcome" => Some(StateArm::Code(|c, _| {
                c.compose
                    .map(str::to_owned)
                    .ok_or_else(|| input_missing("composition"))
            })),
            _ => None,
        }
    }

    fn param(_name: &str) -> Option<Number<Self>> {
        None
    }
}

impl judge::FeatureSubject for DiscoveryCtx {
    fn subject(&self) -> Subject {
        self.subject.clone()
    }
}

/// The feature layer's subject of `instrument`'s identity in `scope` under `rule`: a setup
/// rule's pair and scope (`setup_pair_live` reads them); no anchors, no parameters.
pub(super) fn subject(
    market: MarketId,
    instrument: &str,
    rule: DiscoveryRule,
    scope: &str,
    ir: &NormalizedStrategyIr,
) -> Subject {
    Subject {
        market,
        instrument: instrument.to_owned(),
        session: None,
        anchors: SubjectAnchors::default(),
        params: BTreeMap::new(),
        setup: (rule.kind() == DiscoveryKind::Setups).then(|| SetupContext {
            pair: rule.pair_of_scope(scope),
            scope: if DiscoveryRule::is_m15_scope(scope) {
                Timeframe::M15
            } else {
                Timeframe::D1
            },
            support: None,
            has_support: false,
            setup_v2: ScenarioFactory::of(ir) == Ok(ScenarioFactory::SetupV2),
            anchor_observed_ns: None,
            price_tf: ir.entry.price_timeframe(),
            // Only a setup rule's identity carries a setup context here.
            intraday_momentum: false,
        }),
        score: None,
    }
}

/// The view's structure facts as the feature layer reads them — the breakout, the daily and the
/// session's setups — each with the quality the view judged its capability at (the tag's
/// `healthy_fact`).
pub(super) fn sources(view: &TruthView, capabilities: &[&str]) -> Sources {
    let mut sources = Sources::default();
    for capability in capabilities {
        let id = CapabilityId((*capability).to_owned());
        let Some(fact) = view.facts.get(&id) else {
            continue;
        };
        sources.set_fact(
            view.market,
            &view.instrument,
            capability,
            FactSnapshot {
                capability_quality: view
                    .capabilities
                    .get(&id)
                    .map_or(Quality::Missing, |state| state.quality),
                occurred_ns: fact.occurred_at_ns,
                available_ns: fact.available_at_ns,
                values: fact.values.clone(),
                codes: fact.codes.clone(),
                flags: fact.flags.clone(),
            },
        );
    }
    sources
}

/// The table's state of an identity: its newest candidate's (`None` = never discovered).
pub(super) const fn phase(state: Option<CandidateState>) -> Phase {
    match state {
        None => Phase::Absent,
        Some(CandidateState::Discovered) => Phase::Discovered,
        Some(CandidateState::Observing) => Phase::Observing,
        Some(CandidateState::ScenarioReady) => Phase::ScenarioReady,
        Some(CandidateState::Closed) => Phase::Closed,
    }
}

/// The candidate machine on discovery's pass over `ctxs` (`states` theirs, in order).
pub(super) fn decide(
    judgment: &Judgment,
    ctxs: &[DiscoveryCtx],
    states: &[Phase],
    sources: Sources,
    now: i64,
) -> Result<Vec<Decisions<Candidate>>, String> {
    let judged = judge::matrix(judgment, Candidate::ID, DISCOVERY, ctxs, sources, now)
        .map_err(|error| error.to_string())?;
    let subjects: Vec<stock_judge::Subject<Candidate>> = states
        .iter()
        .map(|state| stock_judge::Subject {
            state: *state,
            event: Some(DISCOVERY.to_owned()),
        })
        .collect();
    stock_judge::decide_batch(&judgment.set().candidate, &subjects, &judged.atoms)
        .map_err(|error| error.to_string())
}

/// The row that decided `decided`: every row here decides on known values or skips an unknown,
/// so an undecided one is a defect.
pub(super) fn row(decided: &Decisions<Candidate>) -> Result<&str, String> {
    match &decided.chain {
        Outcome::Decided(decision) => Ok(decision.row.as_str()),
        Outcome::Unjudged { row, .. } => Err(format!("candidate.{row} undecided on discovery")),
    }
}
