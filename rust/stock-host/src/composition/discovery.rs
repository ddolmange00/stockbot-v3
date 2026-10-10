//! Discovery planner (Shadow runner S-4b, `WAVE4_CONTRACT` C1, C14, C15): the
//! decision inputs the scan takes and does not produce — discovery signals,
//! scenario coordinates, Families and the closes of candidates whose scenario
//! cannot be built — derived from common truth and the completed-bar history
//! for every package that pins a discovery rule this build implements.
//!
//! Pure: no clock, no I/O, no SQL. Every instant is the tick's decision
//! instant (C17), so the same views, bars and scan state plan the same inputs.
//! Nothing is kept between calls: what has been signalled is read back from
//! the scan's candidate registry and the Family from the scan's own, both of
//! which the runner persists, so a restarted planner answers exactly as an
//! uninterrupted one (no checkpoint).
//!
//! # Packages
//!
//! A package is planned for when it steps (`ScanRuntime::stepping_packages`)
//! and its `discovery.policy_ref` names a rule [`DiscoveryRule::of`]
//! implements — never by strategy id (`IMP-30` 금지). A package without the pin
//! is never discovered for and gets no scenario or Family from here. A package
//! whose scenario policy pin has no producer ([`ScenarioFactory::of`]) is not
//! planned for either — a candidate it discovered could never get a scenario
//! — and is named in [`DiscoveryPlan::faults`].
//!
//! # One call
//!
//! The views are drained at one instant, the decision instant of `at` (another
//! instant refuses the call: `VIEW_INSTANT_MISMATCH`). Each instrument is
//! planned on its last view (highest `delivery_seq`), which carries every fact
//! of the batch, instruments in id order and packages in strategy-id order:
//!
//! 1. **Signals.** The instrument's live breakout is the view's
//!    `STRUCTURE.BREAKOUT` fact while the view reports it `HEALTHY` and the fact
//!    says `breakout_detected`: `breakout_level` (positive), `base_low` (none
//!    for the 52-week detector), `breakout_detector`, and `detected_at_ns`
//!    (scale 0, not after the fact's own instant) — the session completion of
//!    the `D1` bar the detection was made on, which identifies it: the
//!    producer republishes a live detection at each daily close of its window
//!    with that instant (`derive.rs`). For each package whose rule counts that
//!    detector, a [`DiscoverySignal`] of the rule's structural scope and
//!    horizon, its clocks the detection's (`occurred` = `detected_at_ns`, the
//!    fact's availability and receipt, `decision_at_ns` = the view's), unless
//!    the registry would not record it: the identity's newest candidate is
//!    open (the candidate being watched), or was discovered from this
//!    detection or a later one (the detection delivered again, its creation's
//!    `occurred_at_ns` at or after `detected_at_ns`), or closed at or after the
//!    decision instant.
//! 2. **Scenarios.** For each `OBSERVING` candidate of a planned package, of
//!    its rule's scope and horizon: the factory's inputs are composed —
//!    the live detection, `FEATURE.atr_14` (`HEALTHY`, on the breakout level's
//!    scale), the latest completed `entry.trigger_tf` close as the last price,
//!    the key levels of the bar store's completed `D1` bars and of its `W1`
//!    bars before the latest `D1` bar's own week — the legacy drops that week
//!    even when it is complete (`key_levels::weekly_swing_levels`), and so do
//!    the zones the host derives (`derive.rs`); a lane a corporate-action row
//!    reaches on the price basis the breakout and the ATR were derived on, as
//!    of the decision ([`DiscoveryPlanner::plan_on`]; `derive.rs`, "The price
//!    basis") —
//!    (`key_levels::build_key_levels` against the latest `D1` close, the
//!    detection as the detector levels), the entry
//!    ([`factory::trigger_level`]) and the base-low resolution there
//!    (`key_levels::resolve_base_low`, [`BASE_MAX_ATR`]) — and the pinned
//!    factory ([`ScenarioFactory::of`], [`swing_scenario`]: `swing_v1`, or the
//!    `STRATEGY.md` §4-1 X/H model `swing_v2`) builds the facts, which
//!    attach at `at`. A missing input waits (the candidate stays `OBSERVING`).
//! 3. **Family.** [`classify_family_v0`] over the live detection and the latest
//!    completed close of each planned package's `discovery.primary_tf`:
//!    `F02_BREAKOUT_CONTINUATION` only when every such close confirms it. A
//!    Family is published only when it differs from the one the scan holds (no
//!    Family held counts as `UNRESOLVED`), at `at`. An instrument whose
//!    breakout fact is absent or not `HEALTHY` is not classified: whether a
//!    detection is live is not known.
//!
//! # Closes
//!
//! An `OBSERVING` candidate that cannot get its scenario is closed, with a
//! code saying why ([`PlannedClose`]):
//!
//! | when | reason | code |
//! |---|---|---|
//! | the factory, the entry's tick rounding or a key-level kernel refuses | `STRUCTURE_LOST` | the refusal's code (`STALE_BREAKOUT`, `ENTRY_UNREACHABLE`, …, `KERNEL_REFUSED`) |
//! | the calendar cannot place the latest `D1` bar in a trading week (it does not know a day of that week) | `STRUCTURE_LOST` | `CALENDAR_UNKNOWN` — the factory's code for a day the calendar does not know |
//! | the breakout fact is `HEALTHY` and no detection is live | `STRUCTURE_LOST` | `DETECTION_ENDED` |
//! | the live detection is a later one than the candidate was discovered from (an earlier one is not its own: it waits) | `SUPERSEDED` | `DETECTION_SUPERSEDED` |
//! | the facts would expire at or before the decision instant | `HORIZON_EXPIRED` | `HORIZON_EXPIRED` |
//!
//! `STRATEGY.md` §4: a candidate ends at its horizon, when its structure or
//! opportunity is no longer valid, or when its evidence is stale. The
//! runner's `Injected` carries the reason and the code, which is the close's
//! evidence.
//!
//! # Faults
//!
//! Data that cannot be read — a `STRUCTURE.BREAKOUT` fact that claims a
//! detection without a positive level, a known detector or a `detected_at_ns`
//! at or before the fact's own instant, or lacks the `breakout_detected` flag;
//! a `FEATURE.atr_14` that is not an ATR — is a fault
//! of that instrument: it is named in [`DiscoveryPlan::faults`] and read as
//! unknown, which plans nothing for it. It never refuses the call.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use stock_data::bar::{Bar, to_f64};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::indicators::AtrValue;
use stock_data::resample::session_interval;
use stock_data::structure::breakout::{Detection, Detector};
use stock_data::structure::key_levels::{KeyLevelInputs, build_key_levels, resolve_base_low};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::candidate::{CandidateId, CandidateState, CandidateTerminalReason};
use stock_domain::error::DomainError;
use stock_domain::family::Family;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::quality::Quality;
use stock_domain::scenario::Horizon;
use stock_domain::time::Pit4;
use stock_strategy::ir::{NormalizedStrategyIr, RawIdentity};
use stock_strategy::lifecycle::{
    BASE_MAX_ATR, BreakoutDetection, CandidateRecord, CandidateRegistry, DiscoverySignal,
    FIRST_EPOCH, ScenarioFactory, ScenarioFacts, SupportZone, SwingInputs, classify_family_v0,
    swing_scenario, trigger_level,
};
use stock_strategy::registry::capability::CapabilityId;
use stock_strategy::registry::policy::DiscoveryRule;
use stock_stream::facts::NormalizedFact;

use super::derive::daily_lane;
use super::derive_basis::PriceBasisBook;
use super::runner::{DecisionInputs, Injected};
use super::scan::{FamilyFact, ScanRuntime};
use super::{BarStore, TruthView};
use crate::service::HostError;

/// The instrument's daily breakout (`registry::capability`) and its keys.
const BREAKOUT: &str = "STRUCTURE.BREAKOUT";
const DETECTED_KEY: &str = "breakout_detected";
const LEVEL_KEY: &str = "breakout_level";
const BASE_LOW_KEY: &str = "base_low";
const DETECTOR_KEY: &str = "breakout_detector";
const DETECTED_AT_KEY: &str = "detected_at_ns";

/// The daily ATR(14) feature and its key (`feature_registry` `atr_14`).
const ATR: &str = "FEATURE.atr_14";
const ATR_KEY: &str = "atr_14";

/// Close codes of the planner's own (module doc, "Closes").
const DETECTION_ENDED: &str = "DETECTION_ENDED";
const DETECTION_SUPERSEDED: &str = "DETECTION_SUPERSEDED";
const HORIZON_EXPIRED: &str = "HORIZON_EXPIRED";
/// A `stock-data` kernel refused while the inputs were composed — the
/// factory's own code for a kernel refusal.
const KERNEL_REFUSED: &str = "KERNEL_REFUSED";
/// The calendar cannot place the latest daily bar in a trading week — the
/// factory's code for a day the calendar does not know.
const CALENDAR_UNKNOWN: &str = "CALENDAR_UNKNOWN";

/// The discovery planner (module doc). It keeps no state.
#[derive(Clone, Copy, Debug, Default)]
pub struct DiscoveryPlanner;

/// A candidate the planner closes, why, and the code that says so (module
/// doc, "Closes").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedClose {
    pub candidate: CandidateId,
    pub why: CandidateTerminalReason,
    pub code: String,
}

/// An input the planner could not use, or a package it does not plan for
/// (module doc, "Faults"): `scope` is the instrument or the strategy id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanFault {
    pub scope: String,
    pub code: &'static str,
    pub detail: String,
}

/// Everything one call planned, in the order it was planned.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiscoveryPlan {
    /// Discovery hits, each with the strategy id it is for.
    pub signals: Vec<(DiscoverySignal, String)>,
    /// Scenario coordinates for an `OBSERVING` candidate, with the instant they
    /// attach at.
    pub scenario_facts: Vec<(CandidateId, ScenarioFacts, Pit4)>,
    /// Families that changed.
    pub families: Vec<FamilyFact>,
    /// Candidates whose scenario cannot be built.
    pub closes: Vec<PlannedClose>,
    /// Inputs that could not be used and packages not planned for.
    pub faults: Vec<PlanFault>,
}

impl DiscoveryPlan {
    /// The runner's decision inputs: everything but the faults, which
    /// `Injected` has no field for.
    pub fn into_injected(self) -> Injected {
        Injected {
            signals: self.signals,
            scenario_facts: self.scenario_facts,
            families: self.families,
            closes: self
                .closes
                .into_iter()
                .map(|close| (close.candidate, close.why, close.code))
                .collect(),
        }
    }
}

/// Why a call refused as a whole.
#[derive(Debug, thiserror::Error)]
pub enum DiscoveryError {
    /// A view of another instant than the decision's.
    #[error("discovery: view at {view_ns} is not the decision instant {at_ns}")]
    ViewInstantMismatch { view_ns: i64, at_ns: i64 },
    /// A candidate id of the registry's own numbering was refused — a defect.
    #[error("discovery: {0}")]
    Domain(#[from] DomainError),
}

impl DiscoveryError {
    /// Stable diagnostic code.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::ViewInstantMismatch { .. } => "VIEW_INSTANT_MISMATCH",
            Self::Domain(_) => "DOMAIN_REFUSED",
        }
    }
}

/// A package the planner runs for.
struct Discovering<'s> {
    strategy_id: &'s str,
    ir: &'s NormalizedStrategyIr,
    rule: DiscoveryRule,
}

/// The instrument's breakout on one view (module doc, step 1).
enum Breakout<'v> {
    /// No `HEALTHY` fact, or one that cannot be read.
    Unknown,
    /// A `HEALTHY` fact without a live detection.
    Ended,
    /// A live detection.
    Live(Live<'v>),
}

/// One live detection.
struct Live<'v> {
    detection: BreakoutDetection,
    detector: Detector,
    /// `detected_at_ns`: the detection's identity and event instant.
    detected_at_ns: i64,
    /// The fact it was read from: availability and receipt.
    fact: &'v NormalizedFact,
}

/// What an `OBSERVING` candidate gets on this call.
enum Step {
    /// An input is missing: nothing yet.
    Wait,
    Attach(ScenarioFacts),
    Close(CandidateTerminalReason, String),
}

impl DiscoveryPlanner {
    /// Plans the decision inputs due at `at` (module doc, "One call"), every
    /// daily lane read as stored — no ledger ([`DiscoveryPlanner::plan_on`]).
    pub fn plan(
        &self,
        views: &[TruthView],
        bars: &BarStore,
        scan: &ScanRuntime,
        at: Pit4,
    ) -> Result<DiscoveryPlan, DiscoveryError> {
        self.plan_on(views, bars, scan, at, &PriceBasisBook::default())
    }

    /// [`DiscoveryPlanner::plan`] with the scenarios' daily lanes on `basis`
    /// — the runner's, the one its daily facts read (module doc, step 2).
    pub fn plan_on(
        &self,
        views: &[TruthView],
        bars: &BarStore,
        scan: &ScanRuntime,
        at: Pit4,
        basis: &PriceBasisBook,
    ) -> Result<DiscoveryPlan, DiscoveryError> {
        let now = at.decision_at_ns();
        let mut last: BTreeMap<&str, &TruthView> = BTreeMap::new();
        for view in views {
            if view.decision_at_ns != now {
                return Err(DiscoveryError::ViewInstantMismatch {
                    view_ns: view.decision_at_ns,
                    at_ns: now,
                });
            }
            let held = last.entry(view.instrument.as_str()).or_insert(view);
            if view.delivery_seq > held.delivery_seq {
                *held = view;
            }
        }
        let mut plan = DiscoveryPlan::default();
        let mut packages = Vec::new();
        for (strategy_id, ir) in scan.stepping_packages() {
            let Some(rule) = ir.discovery.policy_ref.as_ref().and_then(DiscoveryRule::of) else {
                continue;
            };
            if let Err(refusal) = ScenarioFactory::of(ir) {
                plan.faults.push(PlanFault {
                    scope: strategy_id.to_string(),
                    code: refusal.code(),
                    detail: format!("{refusal}: no candidate of it could get a scenario"),
                });
                continue;
            }
            packages.push(Discovering {
                strategy_id,
                ir,
                rule,
            });
        }
        if packages.is_empty() {
            return Ok(plan);
        }
        for (instrument, view) in last {
            let breakout = read_breakout(view, &mut plan.faults);
            signals(instrument, &breakout, &packages, scan, at, &mut plan)?;
            scenarios(
                instrument, view, &breakout, &packages, bars, basis, scan, at, &mut plan,
            );
            family(
                instrument, view, &breakout, &packages, bars, scan, at, &mut plan,
            );
        }
        Ok(plan)
    }
}

impl DecisionInputs for DiscoveryPlanner {
    fn on_views(
        &mut self,
        views: &[TruthView],
        bars: &BarStore,
        scan: &ScanRuntime,
        at: Pit4,
    ) -> crate::service::Result<Injected> {
        self.on_views_on(views, bars, scan, at, &PriceBasisBook::default())
    }

    fn on_views_on(
        &mut self,
        views: &[TruthView],
        bars: &BarStore,
        scan: &ScanRuntime,
        at: Pit4,
        basis: &PriceBasisBook,
    ) -> crate::service::Result<Injected> {
        self.plan_on(views, bars, scan, at, basis)
            .map(DiscoveryPlan::into_injected)
            .map_err(|error| HostError::Composition(format!("{}: {error}", error.code())))
    }
}

// ── the breakout ─────────────────────────────────────────────────────────────

/// The view's breakout (module doc, step 1), a fault for what cannot be read.
fn read_breakout<'v>(view: &'v TruthView, faults: &mut Vec<PlanFault>) -> Breakout<'v> {
    let Some(fact) = healthy_fact(view, BREAKOUT) else {
        return Breakout::Unknown;
    };
    let mut fault = |detail: &str| {
        faults.push(PlanFault {
            scope: view.instrument.clone(),
            code: "BREAKOUT_UNREADABLE",
            detail: format!("{BREAKOUT} at {}: {detail}", fact.occurred_at_ns),
        });
        Breakout::Unknown
    };
    match fact.flags.get(DETECTED_KEY) {
        None => return fault("no breakout_detected flag"),
        Some(false) => return Breakout::Ended,
        Some(true) => {}
    }
    let Some(level) = fact
        .values
        .get(LEVEL_KEY)
        .copied()
        .filter(|level| level.raw() > 0)
    else {
        return fault("a detection without a positive breakout_level");
    };
    let base_low = fact.values.get(BASE_LOW_KEY).copied();
    if base_low.is_some_and(|low| low.raw() <= 0) {
        return fault("a non-positive base_low");
    }
    let Some(detector) = fact.codes.get(DETECTOR_KEY).and_then(|code| {
        Detector::ALL
            .into_iter()
            .find(|detector| detector.code() == code.as_str())
    }) else {
        return fault("a detection without a known breakout_detector");
    };
    let Some(detected_at_ns) = fact
        .values
        .get(DETECTED_AT_KEY)
        .filter(|at| at.scale() == 0 && at.raw() > 0 && at.raw() <= fact.occurred_at_ns)
        .map(|at| at.raw())
    else {
        return fault("a detection without a detected_at_ns at or before the fact");
    };
    Breakout::Live(Live {
        detection: BreakoutDetection {
            breakout_level: level,
            base_low,
            detector: detector.code().to_string(),
        },
        detector,
        detected_at_ns,
        fact,
    })
}

/// The view's fact of `capability` while the view reports it `HEALTHY`.
fn healthy_fact<'v>(view: &'v TruthView, capability: &str) -> Option<&'v NormalizedFact> {
    let id = CapabilityId(capability.to_string());
    view.capabilities
        .get(&id)
        .filter(|state| state.quality == Quality::Healthy)?;
    view.facts.get(&id)
}

// ── 1. signals ───────────────────────────────────────────────────────────────

fn signals(
    instrument: &str,
    breakout: &Breakout<'_>,
    packages: &[Discovering<'_>],
    scan: &ScanRuntime,
    at: Pit4,
    plan: &mut DiscoveryPlan,
) -> Result<(), DiscoveryError> {
    let Breakout::Live(live) = breakout else {
        return Ok(());
    };
    let now = at.decision_at_ns();
    let detected_at = live.detected_at_ns;
    for package in packages {
        if !package.rule.detectors().contains(&live.detector.code()) {
            continue;
        }
        let newest = newest_candidate(
            scan.candidates(),
            instrument,
            &package.ir.identity,
            package.rule.structural_scope(),
            package.rule.horizon(),
        )?;
        if let Some(record) = newest {
            let recorded = record.is_open()
                || record.created().occurred_at_ns() >= detected_at
                || record
                    .terminal()
                    .is_some_and(|(_, closed_at_ns)| closed_at_ns >= now);
            if recorded {
                continue;
            }
        }
        match signal_of(instrument, live, package.rule, now) {
            Ok(signal) => plan.signals.push((signal, package.strategy_id.to_string())),
            Err(detail) => plan.faults.push(PlanFault {
                scope: instrument.to_string(),
                code: "SIGNAL_REFUSED",
                detail,
            }),
        }
    }
    Ok(())
}

/// The discovery hit of a live detection: the rule's scope and horizon, the
/// detection's clocks, decided at `now`.
fn signal_of(
    instrument: &str,
    live: &Live<'_>,
    rule: DiscoveryRule,
    now: i64,
) -> Result<DiscoverySignal, String> {
    let id = InstrumentId::new(instrument).map_err(|error| error.to_string())?;
    let clocks = Pit4::new(
        live.detected_at_ns,
        live.fact.available_at_ns,
        live.fact.ingested_at_ns,
        now,
    )
    .map_err(|error| error.to_string())?;
    DiscoverySignal::new(id, rule.structural_scope(), rule.horizon(), clocks)
        .map_err(|error| error.to_string())
}

/// The newest candidate of an identity: the registry numbers the epochs of
/// one identity from [`FIRST_EPOCH`] on without a gap and keeps every record,
/// so the first epoch it does not hold ends the walk.
fn newest_candidate<'r>(
    registry: &'r CandidateRegistry,
    instrument: &str,
    identity: &RawIdentity,
    scope: &str,
    horizon: Horizon,
) -> Result<Option<&'r CandidateRecord>, DomainError> {
    let mut newest = None;
    for epoch in FIRST_EPOCH..=u32::MAX {
        let id = CandidateId::new(
            instrument,
            &identity.strategy_id,
            &identity.version,
            scope,
            horizon,
            epoch,
        )?;
        match registry.get(&id) {
            Some(record) => newest = Some(record),
            None => break,
        }
    }
    Ok(newest)
}

// ── 2. scenarios ─────────────────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
fn scenarios(
    instrument: &str,
    view: &TruthView,
    breakout: &Breakout<'_>,
    packages: &[Discovering<'_>],
    bars: &BarStore,
    basis: &PriceBasisBook,
    scan: &ScanRuntime,
    at: Pit4,
    plan: &mut DiscoveryPlan,
) {
    for record in scan.candidates().open_for_instrument(instrument) {
        if record.state() != CandidateState::Observing {
            continue;
        }
        let id = record.id();
        let Some(package) = packages.iter().find(|package| {
            package.strategy_id == id.strategy_id()
                && package.ir.identity.version == id.strategy_version()
                && package.rule.structural_scope() == id.structural_scope()
                && package.rule.horizon() == id.horizon()
        }) else {
            continue;
        };
        match compose(
            record,
            package.ir,
            view,
            breakout,
            (bars, basis),
            at,
            &mut plan.faults,
        ) {
            Step::Wait => {}
            Step::Attach(facts) => plan.scenario_facts.push((id.clone(), facts, at)),
            Step::Close(why, code) => plan.closes.push(PlannedClose {
                candidate: id.clone(),
                why,
                code,
            }),
        }
    }
}

/// The factory's inputs for one `OBSERVING` candidate and what the factory
/// makes of them (module doc, step 2 and "Closes").
fn compose(
    record: &CandidateRecord,
    ir: &NormalizedStrategyIr,
    view: &TruthView,
    breakout: &Breakout<'_>,
    (bars, basis): (&BarStore, &PriceBasisBook),
    at: Pit4,
    faults: &mut Vec<PlanFault>,
) -> Step {
    let structure_lost =
        |code: &str| Step::Close(CandidateTerminalReason::StructureLost, code.to_string());
    let live = match breakout {
        Breakout::Unknown => return Step::Wait,
        Breakout::Ended => return structure_lost(DETECTION_ENDED),
        Breakout::Live(live) => live,
    };
    // The candidate's detection is the one its creation names; a later live
    // one replaced it, an earlier one is not its own.
    match live.detected_at_ns.cmp(&record.created().occurred_at_ns()) {
        Ordering::Greater => {
            return Step::Close(
                CandidateTerminalReason::Superseded,
                DETECTION_SUPERSEDED.to_string(),
            );
        }
        Ordering::Less => return Step::Wait,
        Ordering::Equal => {}
    }
    let instrument = view.instrument.as_str();
    let level = live.detection.breakout_level;
    let Some(calendar) = bars.calendar(view.market) else {
        return Step::Wait;
    };
    let Some(atr) = read_atr(view, level.scale(), faults) else {
        return Step::Wait;
    };
    let Some(last) = bars.latest_completed(instrument, ir.entry.trigger_tf) else {
        return Step::Wait;
    };
    // The daily lane the breakout and the ATR were derived on: its price
    // basis as of the decision, from the view's last cut (`derive.rs`, "The
    // price basis"); the stored lane when no ledger row reaches it.
    let lane = match daily_lane(
        bars,
        basis,
        instrument,
        view.market,
        calendar,
        at.decision_at_ns(),
    ) {
        Ok(Some(lane)) => lane,
        // No lane, or one the store cannot hand out: nothing to compose yet.
        Ok(None) | Err(_) => return Step::Wait,
    };
    let d1: &[Bar] = &lane.bars;
    let Some(latest_d1) = d1.last() else {
        return Step::Wait;
    };
    let date = local_datetime(latest_d1.ts_ns(), market_tz(view.market)).date_naive();
    let Some(week) = session_interval(Timeframe::W1, calendar, date)
        .ok()
        .flatten()
    else {
        return structure_lost(CALENDAR_UNKNOWN);
    };
    let held_weeks = held_bars(bars, instrument, Timeframe::W1).unwrap_or_default();
    // Weeks of a view the calendar cannot roll: no zones there either
    // (`derive.rs`) — nothing to compose yet.
    let Ok(w1) = lane.weeks_before(held_weeks, &week, calendar) else {
        return Step::Wait;
    };
    let entry = match trigger_level(view.market, level) {
        Ok(entry) => entry,
        Err(refusal) => return structure_lost(refusal.code()),
    };
    let detections = [Detection {
        detector: live.detector,
        breakout_level: level,
        base_low: live.detection.base_low,
        bar_index: d1.len() - 1,
        bar_ts_ns: latest_d1.ts_ns(),
    }];
    let key_levels = match build_key_levels(
        &KeyLevelInputs {
            d1,
            w1: &w1,
            price: latest_d1.close(),
            atr: Some(atr),
            detections: &detections,
        },
        None,
    ) {
        Ok(key_levels) => key_levels,
        Err(_) => return structure_lost(KERNEL_REFUSED),
    };
    let resolution = match resolve_base_low(&key_levels, Some(entry), Some(atr), BASE_MAX_ATR) {
        Ok(resolution) => resolution,
        Err(_) => return structure_lost(KERNEL_REFUSED),
    };
    let inputs = SwingInputs {
        market: view.market,
        last_price: last.bar.close(),
        breakout: live.detection.clone(),
        support_zone: SupportZone {
            anchor: entry,
            resolution,
        },
        atr_14: atr,
    };
    // The factory the package pins: V1, or the §4-1 X/H model (V2).
    match swing_scenario(ir, record, &inputs, calendar) {
        Ok(scenario) if scenario.facts.expiry_at_ns <= at.decision_at_ns() => Step::Close(
            CandidateTerminalReason::HorizonExpired,
            HORIZON_EXPIRED.to_string(),
        ),
        Ok(scenario) => Step::Attach(scenario.facts),
        Err(refusal) => structure_lost(refusal.code()),
    }
}

/// `FEATURE.atr_14` as the statistic on `price_scale` — the scale of the bars
/// it was measured on, which the breakout level shares. A value that is not
/// an ATR (not positive, not finite) is a fault.
fn read_atr(view: &TruthView, price_scale: u8, faults: &mut Vec<PlanFault>) -> Option<AtrValue> {
    let fact = healthy_fact(view, ATR)?;
    let value = fact.values.get(ATR_KEY).copied().or_else(|| {
        (fact.values.len() == 1)
            .then(|| fact.values.values().next().copied())
            .flatten()
    })?;
    match AtrValue::new(to_f64(value), price_scale) {
        Ok(atr) => Some(atr),
        Err(error) => {
            faults.push(PlanFault {
                scope: view.instrument.clone(),
                code: "ATR_UNREADABLE",
                detail: format!("{ATR} at {}: {error}", fact.occurred_at_ns),
            });
            None
        }
    }
}

/// Every completed bar the store holds for the lane, oldest first; `None`
/// when it holds none or cannot answer.
fn held_bars<'b>(bars: &'b BarStore, instrument: &str, timeframe: Timeframe) -> Option<&'b [Bar]> {
    let held = bars.completed_len(instrument, timeframe);
    if held == 0 {
        return None;
    }
    bars.bars(instrument, timeframe, held).ok()
}

/// The weekly bars (oldest first) that began before the week of the daily
/// bar `day` (module doc, step 2): that week is left out even when it is
/// complete — a weekly bar begins at its week's open, so its own week's bar is
/// the first one not before it. `None` when the calendar cannot place `day` in
/// a trading week: a day of that week is unknown to it
/// (`resample::session_interval`).
pub(crate) fn weeks_before<'b>(
    weeks: &'b [Bar],
    day: &Bar,
    calendar: &dyn MarketCalendar,
    market: MarketId,
) -> Option<&'b [Bar]> {
    let date = local_datetime(day.ts_ns(), market_tz(market)).date_naive();
    let week = session_interval(Timeframe::W1, calendar, date).ok()??;
    Some(&weeks[..weeks.partition_point(|bar| bar.ts_ns() < week.start_ns)])
}

// ── 3. Family ────────────────────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
fn family(
    instrument: &str,
    view: &TruthView,
    breakout: &Breakout<'_>,
    packages: &[Discovering<'_>],
    bars: &BarStore,
    scan: &ScanRuntime,
    at: Pit4,
    plan: &mut DiscoveryPlan,
) {
    let live = match breakout {
        Breakout::Unknown => return,
        Breakout::Ended => None,
        Breakout::Live(live) => Some(&live.detection),
    };
    let mut primaries: Vec<Timeframe> = Vec::with_capacity(packages.len());
    for package in packages {
        let primary = package.ir.discovery.primary_tf;
        if !primaries.contains(&primary) {
            primaries.push(primary);
        }
    }
    let mut classified = Family::F02BreakoutContinuation;
    for timeframe in primaries {
        let close = bars
            .latest_completed(instrument, timeframe)
            .map(|latest| latest.bar.close());
        match classify_family_v0(live, close) {
            Ok(Family::F02BreakoutContinuation) => {}
            Ok(_) => classified = Family::Unresolved,
            Err(error) => {
                plan.faults.push(PlanFault {
                    scope: instrument.to_string(),
                    code: "FAMILY_REFUSED",
                    detail: error.to_string(),
                });
                return;
            }
        }
    }
    let held = scan
        .family(instrument)
        .map_or(Family::Unresolved, |fact| fact.family);
    if classified == held {
        return;
    }
    match InstrumentId::new(view.instrument.as_str()) {
        Ok(id) => plan.families.push(FamilyFact {
            instrument: id,
            family: classified,
            at,
        }),
        Err(error) => plan.faults.push(PlanFault {
            scope: instrument.to_string(),
            code: "FAMILY_REFUSED",
            detail: error.to_string(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use chrono::{Datelike, NaiveDate};
    use stock_data::calendar::TradingDaySet;
    use stock_domain::numeric::Fixed;

    use super::*;

    fn date(text: &str) -> NaiveDate {
        text.parse().expect("date")
    }

    /// Every weekday of 2026-08-31 through 10-02 open; nothing known after
    /// Friday 10-02, so the week of 09-28 has unknown days (its weekend).
    fn september() -> TradingDaySet {
        let (first, last) = (date("2026-08-31"), date("2026-10-02"));
        let open: BTreeSet<NaiveDate> = first
            .iter_days()
            .take_while(|day| *day <= last)
            .filter(|day| day.weekday().num_days_from_monday() < 5)
            .collect();
        TradingDaySet::kr(open, (first, last), "discovery-unit").expect("calendar")
    }

    /// A bar beginning at `date`'s 09:00 KST, the regular open (00:00 UTC).
    fn bar_at(date: NaiveDate) -> Bar {
        let ts_ns = date
            .and_hms_opt(0, 0, 0)
            .expect("midnight")
            .and_utc()
            .timestamp_nanos_opt()
            .expect("in range");
        let price = Fixed::new(100, 0).expect("price");
        Bar::new(ts_ns, price, price, price, price, 1).expect("bar")
    }

    /// The latest daily bar's own week is left out (the legacy drops the
    /// latest ISO week, `key_levels::weekly_swing_levels`): on the week's first
    /// day — its weekly bar begins at the very instant the day's does — and
    /// on its last, when the week is complete; every earlier week is kept. A
    /// week the calendar does not know every day of places nothing.
    #[test]
    fn the_latest_daily_bars_own_week_is_left_out() {
        let calendar = september();
        let weeks: Vec<Bar> = ["2026-09-07", "2026-09-14", "2026-09-21"]
            .map(|monday| bar_at(date(monday)))
            .to_vec();
        let kept = |day: &str| {
            weeks_before(&weeks, &bar_at(date(day)), &calendar, MarketId::Kr).map(<[Bar]>::len)
        };
        assert_eq!(kept("2026-09-21"), Some(2));
        assert_eq!(kept("2026-09-25"), Some(2));
        assert_eq!(kept("2026-09-28"), None);
    }
}
