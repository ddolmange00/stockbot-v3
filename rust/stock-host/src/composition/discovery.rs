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
//!    completed close of each planned breakout package's `discovery.primary_tf`:
//!    `F02_BREAKOUT_CONTINUATION` only when every such close confirms it. A
//!    Family is published only when it differs from the one the scan holds (no
//!    Family held counts as `UNRESOLVED`), at `at`. An instrument whose
//!    breakout fact is absent or not `HEALTHY` is not classified: whether a
//!    detection is live is not known.
//!
//! # Setup rules
//!
//! A package whose rule is of kind [`DiscoveryKind::Setups`] (STR-31,
//! `plan/impl/STR-31-setups.md` §1-§2-1) is discovered from the instrument's
//! `STRUCTURE.SETUPS` fact (`derive.rs`) instead of its breakout, and only with
//! the setup factory (`SETUP_SCENARIO_FACTORY_V1`; another factory beside such
//! a rule, or the setup factory beside the breakout rule, is the package's
//! fault `FACTORY_RULE_MISMATCH` and it is not planned for).
//!
//! 1. **Signals.** While the view reports the fact `HEALTHY` and it says
//!    `setups_judged`, every pair of the rule's [`DiscoveryRule::pairs`] the
//!    judged day names is a live detection in its own scope
//!    ([`DiscoveryRule::scope_of`], `D1_SETUP_<SETUP>_<Tn>`): a signal of the
//!    rule's horizon, its clocks the pair's (`occurred` = `<id>__detected_at_ns`,
//!    the judged session's completion; the fact's availability and receipt),
//!    under the breakout's recording rule — nothing while the scope's newest
//!    candidate is open, was discovered from this session's detection or a
//!    later one, or closed at or after the decision instant. A judged day that
//!    names no pair of the rule signals nothing; a fact that is not judged
//!    (`setups_judged` false — a window the lake does not judge) decides
//!    nothing.
//! 2. **Scenarios.** An `OBSERVING` candidate of a setup scope
//!    ([`DiscoveryRule::owns_scope`]) is composed from its pair
//!    ([`DiscoveryRule::pair_of_scope`]) on the judged day: its entry and
//!    invalidation lines as published (the factory rounds them),
//!    `<id>__detected_at_ns`, the pair's timing, `FEATURE.atr_14` (`HEALTHY`, on
//!    the daily bars' price scale) and the latest completed `entry.trigger_tf`
//!    close as the last price — [`SetupInputs`], [`setup_scenario`]. No judged
//!    day, or a missing input, waits; a judged day without the pair closes it
//!    as `STRUCTURE_LOST` with the factory's `SETUP_NOT_LIVE` (the factory's
//!    inputs cannot say the pair is absent, so the planner raises the
//!    refusal); a later detection of the pair supersedes it and an earlier one
//!    waits, as for the breakout; every factory refusal closes it as
//!    `STRUCTURE_LOST` with the refusal's code (`SETUP_NOT_LIVE`,
//!    `NO_INVALIDATION_STRUCTURE`, `DEGENERATE_STOP`, …). A stop over the
//!    pair's cap or 1.5 W1 ATR is no refusal (정민님 2026-11-03): the scenario
//!    attaches with a note saying so ([`STOP_OVER_CAP`], [`STOP_BEYOND_WEEKLY`]).
//! 3. **Family.** None: Family v0 knows the two breakout detectors only, and a
//!    setup package carries no eligible Family.
//!
//! **Intraday setups** (B v1, lead 46 2026-10-13). The same rules read the
//! session's `STRUCTURE.SETUPS_M15` (`derive.rs`, "Intraday setups") the same
//! way: every `T2`/`T4` pair of the rule it names is a detection in its own
//! scope `M15_SETUP_<SETUP>_<Tn>` ([`DiscoveryRule::m15_scope_of`]) — its own
//! identity, so the daily judgment of the session before (which did not name
//! it) does not close it — detected at the `M15` bar's end; none while the
//! pair's daily candidate is open (one candidate per instrument and pair). Its
//! scenario is composed from the intraday fact as a daily one from the daily
//! fact (a later boundary not naming the pair: `SETUP_NOT_LIVE`; a later
//! detection: `DETECTION_SUPERSEDED`). It ends with its session: an
//! `OBSERVING` or `SCENARIO_READY` one is closed `HORIZON_EXPIRED` with
//! `INTRADAY_SETUP_EXPIRED` once the session it was detected in has ended — a
//! filled lot is managed on — and `SUPERSEDED` with `SUPERSEDED_BY_D1` when
//! the daily judgment of that session names the same pair (its daily
//! candidate stands instead).
//!
//! # The candidate machine
//!
//! What the steps decide for a candidate is a candidate's own machine's
//! (`strategies/judge/candidate.toml` on `discovery`, [`candidate`]; S6 E2b):
//! one matrix per instrument's view over each identity of a planned package's
//! rule the view shows a detection in and no open candidate holds (`d1`: a
//! signal live by the rule's kind — the feature layer's `detection_live` with
//! the rule counting its `breakout_detector`, `setup_pair_live` of the scope's
//! pair — under the registry's recording rule above), then each open candidate
//! (`i1` / `i2` an intraday candidate's end, `c1`–`c4` the composition's
//! attach or close; the default row, a ready candidate's revision — the scenario
//! machine's, [`scenario`]); one
//! more over the momentum rule's identities (`momentum_ready`: its rank book's)
//! and observing candidates. The readers, `intraday_end`, the compositions and
//! the factories are its inputs; its rows decide, and their effects keep the
//! order the planner had: the signals, then the candidates in registry order.
//! The universe is no discovery judgment: the runner's gate on every
//! producer's signal, after the planner.
//!
//! # Closes
//!
//! An `OBSERVING` candidate that cannot get its scenario is closed, with a
//! code saying why ([`PlannedClose`]):
//!
//! | when | reason | code |
//! |---|---|---|
//! | the factory, the entry's tick rounding or a key-level kernel refuses | `STRUCTURE_LOST` | the refusal's code (`STALE_BREAKOUT`, `ENTRY_UNREACHABLE`, …, `KERNEL_REFUSED`; a setup's `SETUP_NOT_LIVE`, `NO_INVALIDATION_STRUCTURE`, `DEGENERATE_STOP`, …) |
//! | the calendar cannot place the latest `D1` bar in a trading week (it does not know a day of that week) | `STRUCTURE_LOST` | `CALENDAR_UNKNOWN` — the factory's code for a day the calendar does not know |
//! | the breakout fact is `HEALTHY` and no detection is live | `STRUCTURE_LOST` | `DETECTION_ENDED` |
//! | the setups fact is `HEALTHY`, judged and does not name the candidate's pair | `STRUCTURE_LOST` | `SETUP_NOT_LIVE` — the setup factory's code, which the planner raises for a pair its inputs cannot carry |
//! | the live detection (of the pair, for a setup) is a later one than the candidate was discovered from (an earlier one is not its own: it waits) | `SUPERSEDED` | `DETECTION_SUPERSEDED` |
//! | the facts would expire at or before the decision instant | `HORIZON_EXPIRED` | `HORIZON_EXPIRED` |
//!
//! `STRATEGY.md` §4: a candidate ends at its horizon, when its structure or
//! opportunity is no longer valid, or when its evidence is stale. The
//! runner's `Injected` carries the reason and the code, which is the close's
//! evidence.
//!
//! # The intraday momentum rule
//!
//! A package whose rule is of kind [`DiscoveryKind::IntradayMomentum`]
//! (`INTRADAY_MOMENTUM_V1`, `plan/impl/STR-32-playbooks.md` §3 `PB-MOM`) is
//! discovered from the KRX ranking lists ([`RankBook`], `ranks.rs`), which the
//! runner hands the call restricted to its KR universe — the views play no
//! part: a listed name is in no view until it is HOT. Its scenario is drawn by
//! the playbook factory's `PB-MOM` variant only (`SETUP_SCENARIO_FACTORY_V2`;
//! another factory is `FACTORY_RULE_MISMATCH`).
//!
//! 1. **Signals.** While the book is `Ready`, every member is a detection in
//!    the rule's one scope (`M1_INTRADAY_MOMENTUM`), horizon `INTRADAY`, its
//!    clocks its newest listing's (`occurred` = the answer's receipt, its
//!    availability and receipt) — unless the identity's newest candidate is
//!    open, or was created on this session's date (one candidate per name and
//!    session: a name that stays listed, or whose candidate closed, is not
//!    discovered again until the next session), or closed at or after the
//!    decision instant. Nothing else filters (정민님 2026-10-13 03:0x): the
//!    runner's universe gate applies the floors to the signal, the listings'
//!    change rate is recorded with the book (`runner.rs` `TickReport::ranks`).
//! 2. **Scenarios.** Every `OBSERVING` candidate of the rule — read from the
//!    registry, not the views — is composed from its instrument's completed
//!    M1 lane: the session's bars from its open, first bar the open's (else it
//!    waits, `MOM_M1_NOT_FROM_OPEN`: an ORB and a VWAP are read from the open
//!    only) — a name the socket did not carry from the open, or does not carry
//!    at all, takes the session's first minutes from the REST minute tape
//!    instead ([`RestMinutes`], SB-65 (a), lead 46 2026-10-13: prices that
//!    trade; KR too since 11-03, when the socket's slots go to the lots first),
//!    noted `m1_prefix=REST` — a US one's VWAP not read (`MOM_VWAP_DEGRADED`:
//!    an exchange-only volume, the breakout only, no VWAP line), a KR one's
//!    read (the KRX tape on both sides) — and
//!    [`stock_data::intraday_momentum::first_trigger`] on the bars
//!    completed after the candidate's discovery. A trigger draws the
//!    [`MomentumAnchor`]: `E` the range high or the reclaim close,
//!    `X` the latest confirmed M3 swing low under `E` (the pivot table's M3
//!    row) or the VWAP under its buffer, `stop_atr` the M3 ATR of the
//!    previous session's and this session's complete M3 buckets, else — fewer
//!    than 15 buckets held — the D1 ATR of the held daily bars (c2 2026-10-13:
//!    a warm-up wait would be a filter; the width cap judges the wider stop),
//!    `observed_at` the trigger bar's completion, `session_close` the
//!    session's completion. No trigger yet waits; the session's completion
//!    without one closes it `HORIZON_EXPIRED` (`MOM_SESSION_ENDED`), as does a
//!    candidate of an earlier session still observing; a factory refusal
//!    closes it `STRUCTURE_LOST` with the refusal's code.
//! 3. **Family.** None, as for the setup rules.
//!
//! # Faults
//!
//! Data that cannot be read — a `STRUCTURE.BREAKOUT` fact that claims a
//! detection without a positive level, a known detector or a `detected_at_ns`
//! at or before the fact's own instant, or lacks the `breakout_detected` flag;
//! a `STRUCTURE.SETUPS` fact without `setups_judged`, or naming a pair without
//! all of its keys, with lines not `0 < invalidation < entry`, a
//! `detected_at_ns` after the fact or a pair not `bucket_ready` and
//! `proximity_ok` (`SETUPS_UNREADABLE`); a `FEATURE.atr_14` that is not an
//! ATR — is a fault
//! of that instrument: it is named in [`DiscoveryPlan::faults`] and read as
//! unknown, which plans nothing for it. It never refuses the call.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use stock_data::bar::{Bar, to_f64};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::indicators::{AtrValue, wilder_atr};
use stock_data::intraday_momentum::{
    M1_NS, MOM_ATR_PERIOD, MomDecision, MomEntryKind, MomStopKind, VwapUse, first_trigger_with,
    invalidation_with, m3_atr, m3_bars,
};
use stock_data::resample::session_interval;
use stock_data::screen::setups::{self, Timing};
use stock_data::structure::breakout::{Detection, Detector, breakout_is_stale};
use stock_data::structure::key_levels::{KeyLevelInputs, build_key_levels, resolve_base_low};
use stock_data::structure::swings::{PivotTimeframe, pivot_params};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::candidate::{CandidateId, CandidateState, CandidateTerminalReason};
use stock_domain::error::DomainError;
use stock_domain::family::Family;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_domain::quality::Quality;
use stock_domain::scenario::Horizon;
use stock_domain::time::Pit4;
use stock_strategy::ir::{NormalizedStrategyIr, RawIdentity};
use stock_strategy::lifecycle::{
    BASE_MAX_ATR, BandState, BreakoutDetection, CandidateRecord, CandidateRegistry,
    DiscoverySignal, FIRST_EPOCH, FactoryRefusal, LevelBand, LevelInput, ScenarioFactory,
    ScenarioFacts, SetupInputs, SetupStage, SupportZone, SwingInputs, V2Inputs, V2Source,
    classify_family_v0, entry_unreachable, setup_scenario, setup_scenario_v2, swing_scenario,
    trigger_level,
};
use stock_strategy::lifecycle::{
    LegPlan, MomAtrSource, MomEntry, MomStop, MomentumAnchor, PlaybookScenario, weekly_stop_rule,
};
use stock_strategy::registry::capability::CapabilityId;
use stock_strategy::registry::policy::{DiscoveryKind, DiscoveryRule};
use stock_stream::facts::NormalizedFact;

use super::derive::{
    SETUP_BUCKET_READY, SETUP_DETECTED_AT_NS, SETUP_ENTRY, SETUP_FIRED, SETUP_INVALIDATION,
    SETUP_PROXIMITY_OK, SETUPS, SETUPS_JUDGED, SETUPS_M15, daily_lane, setup_key,
};
use super::derive_basis::PriceBasisBook;
use super::ranks::{RankBook, RankBookState};
use super::runner::{DecisionInputs, Injected};
use super::scan::{FamilyFact, ScanRuntime};
use super::{BarStore, TruthView};
use crate::service::HostError;

use candidate::{DiscoveryCtx, IntradayEnd};

pub(in crate::composition) mod candidate;
pub(in crate::composition) mod scenario;

pub use scenario::phase as scenario_state;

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
/// The level engine's bands (STR-32 1-1, af): the V2 factory's `X` and legs.
const CONFLUENCE: &str = "STRUCTURE.CONFLUENCE";

/// Close codes of the planner's own (module doc, "Closes").
const DETECTION_ENDED: &str = "DETECTION_ENDED";
const DETECTION_SUPERSEDED: &str = "DETECTION_SUPERSEDED";
const HORIZON_EXPIRED: &str = "HORIZON_EXPIRED";
/// An intraday setup candidate whose session ended unfilled (module doc, "Intraday setups").
pub const INTRADAY_SETUP_EXPIRED: &str = "INTRADAY_SETUP_EXPIRED";
/// An intraday setup candidate whose pair the daily judgment of its session names.
pub const SUPERSEDED_BY_D1: &str = "SUPERSEDED_BY_D1";
/// An intraday momentum candidate's session ended without its trigger.
const MOM_SESSION_ENDED: &str = "MOM_SESSION_ENDED";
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
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct PlanFault {
    pub scope: String,
    pub code: &'static str,
    pub detail: String,
}

/// The scenario note's record of a stop over the pair's width cap (정민님 2026-11-03: drawn and
/// sized on the risk budget, not refused — `SwingProvenance::stop_over_cap`).
pub const STOP_OVER_CAP: &str = "stop_over_cap";
/// The scenario note's record of a stop wider than 1.5 W1 ATR on the weekly stop rule
/// (정민님 2026-11-03: not refused — `SwingProvenance::stop_beyond_weekly`).
pub const STOP_BEYOND_WEEKLY: &str = "stop_beyond_weekly";

/// What `SETUP_SCENARIO_FACTORY_V2` decided for one attached scenario
/// (STR-32 WP3 (a)): `code` = the playbook (`PB_PULL`, …); `detail` = the
/// variant, where `X` came from, the stale and reach records, the legs' source,
/// the momentum ATR's and the wide-stop records (`stop_over_cap=1`,
/// `stop_beyond_weekly=1`) — the decision row of the scenario (the attach
/// itself writes none).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScenarioNote {
    pub candidate: CandidateId,
    pub instrument: String,
    pub market: MarketId,
    pub code: &'static str,
    pub detail: String,
}

/// The note of a V2 scenario (module doc of [`ScenarioNote`]).
fn scenario_note(
    record: &CandidateRecord,
    market: MarketId,
    v2: &PlaybookScenario,
) -> ScenarioNote {
    let legs = match &v2.legs {
        None => "none".to_owned(),
        Some(LegPlan::Bands(legs)) => format!(
            "bands[{}]",
            legs.iter()
                .map(|(price, k)| format!("sup{k}@{}", price.raw()))
                .collect::<Vec<_>>()
                .join(",")
        ),
        Some(LegPlan::Fallback(reason)) => format!("ladder_levels_fallback:{}", reason.code()),
    };
    let facts = &v2.scenario.facts;
    let mut detail = format!(
        "{} x_source={} x={} h={} e={} stale_breakout={} entry_unreachable={} legs={}",
        v2.variant.code(),
        v2.x_source.code(),
        facts.structure_floor.map_or(0, |x| x.raw()),
        facts.stop_price.map_or(0, |h| h.raw()),
        facts.entry_price.raw(),
        u8::from(v2.stale_breakout),
        u8::from(v2.entry_unreachable),
        legs,
    );
    if let Some(source) = v2.mom_atr_source {
        detail.push_str(&format!(" atr_source={}", source.code()));
    }
    // FIX-1025 H1: the weekly stop rule could not judge its 1.5 W1 ATR bound (recorded only).
    if v2.weekly_atr_unknown {
        detail.push_str(" weekly_atr=UNKNOWN");
    }
    // 정민님 2026-11-03: a stop over the cap or 1.5 W1 ATR is recorded, not refused.
    let provenance = &v2.scenario.provenance;
    if provenance.stop_over_cap {
        detail.push_str(&format!(" {STOP_OVER_CAP}=1"));
    }
    if provenance.stop_beyond_weekly {
        detail.push_str(&format!(" {STOP_BEYOND_WEEKLY}=1"));
    }
    ScenarioNote {
        candidate: record.id().clone(),
        instrument: record.id().instrument_id().to_owned(),
        market,
        code: v2.playbook.code(),
        detail,
    }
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
    /// What the V2 factory decided for each scenario it made.
    pub scenario_notes: Vec<ScenarioNote>,
    /// The next revision of a `SCENARIO_READY` candidate's scenario (TRADING-PIPELINE
    /// §7-3, the scenario machine's rows: [`scenario`]), with the instant it applies at.
    pub scenario_revisions: Vec<(CandidateId, ScenarioFacts, Pit4)>,
    /// The restated D1 bars (end, revision) a ready candidate's first scenario was rebuilt on
    /// this call, whatever the rebuild answered — the scan composes none of them again this boot
    /// ([`scenario`], "A restated basis"; `ScanRuntime::note_basis_composed`).
    pub basis_composed: Vec<(CandidateId, (i64, u32))>,
}

impl DiscoveryPlan {
    /// The runner's decision inputs, the faults with them (reported by the
    /// runner, `TickReport::discovery_faults`).
    pub fn into_injected(self) -> Injected {
        Injected {
            discovery_faults: self.faults,
            signals: self.signals,
            scenario_facts: self.scenario_facts,
            scenario_notes: self.scenario_notes,
            scenario_revisions: self.scenario_revisions,
            basis_composed: self.basis_composed,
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
    /// The candidate machine refused (the table set, a matrix), or decided a row its inputs do
    /// not carry — a defect.
    #[error("discovery: judgment refused: {0}")]
    Judgment(String),
}

impl DiscoveryError {
    /// Stable diagnostic code.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::ViewInstantMismatch { .. } => "VIEW_INSTANT_MISMATCH",
            Self::Domain(_) => "DOMAIN_REFUSED",
            Self::Judgment(_) => "JUDGMENT_REFUSED",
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

/// One `(setup, timing)` pair of `setups::SETUP_TIMINGS` — the pair a setup
/// rule lists and a setup candidate's scope names (STR-31 §2-1).
type SetupPair = (&'static str, Timing);

/// The instrument's setups on one view (module doc, "Setup rules").
enum Setups<'v> {
    /// No `HEALTHY` fact, a window the lake does not judge (`setups_judged`
    /// false), or one that cannot be read: nothing is decided.
    Unknown,
    /// The day was judged: its candidate-shaped pairs. A pair it does not
    /// name was decided not shaped.
    Judged(BTreeMap<SetupPair, SetupLive<'v>>),
}

/// One candidate-shaped pair of the judged day.
struct SetupLive<'v> {
    /// `<id>__entry`, `<id>__invalidation`: the lines, on the lane's basis,
    /// before the factory's tick rounding.
    entry: Price,
    invalidation: Price,
    /// `<id>__detected_at_ns`: the judged session's completion — the
    /// detection's identity and event instant.
    detected_at_ns: i64,
    /// The fact it was read from: availability and receipt.
    fact: &'v NormalizedFact,
}

/// What an `OBSERVING` candidate gets on this call.
enum Step {
    /// An input is missing: nothing yet.
    Wait,
    Attach(ScenarioFacts),
    /// A V2 scenario and what the factory decided on the way
    /// ([`ScenarioNote`], observation `SCENARIO_V2`).
    AttachNoted(ScenarioFacts, ScenarioNote),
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
    /// — the runner's, the one its daily facts read (module doc, step 2). No
    /// ranking lists: the intraday momentum rule discovers nothing.
    pub fn plan_on(
        &self,
        views: &[TruthView],
        bars: &BarStore,
        scan: &ScanRuntime,
        at: Pit4,
        basis: &PriceBasisBook,
    ) -> Result<DiscoveryPlan, DiscoveryError> {
        self.plan_ranked(views, bars, scan, at, basis, &[])
    }

    /// [`DiscoveryPlanner::plan_on`] with the KRX ranking lists `ranks`, the
    /// runner's KR universe only (module doc, "The intraday momentum rule").
    pub fn plan_ranked(
        &self,
        views: &[TruthView],
        bars: &BarStore,
        scan: &ScanRuntime,
        at: Pit4,
        basis: &PriceBasisBook,
        ranks: &[(MarketId, RankBook)],
    ) -> Result<DiscoveryPlan, DiscoveryError> {
        self.plan_momentum(
            views,
            bars,
            scan,
            at,
            basis,
            ranks,
            &RestMinutes::new(),
            &[],
        )
    }

    /// [`DiscoveryPlanner::plan_ranked`] with the US REST minutes `rest` of the
    /// observing momentum candidates (module doc, step 2; SB-65 (a)).
    #[allow(clippy::too_many_arguments)]
    pub fn plan_momentum(
        &self,
        views: &[TruthView],
        bars: &BarStore,
        scan: &ScanRuntime,
        at: Pit4,
        basis: &PriceBasisBook,
        ranks: &[(MarketId, RankBook)],
        rest: &RestMinutes,
        seeds: &[CatalystSeed],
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
            let factory = match ScenarioFactory::of(ir) {
                Ok(factory) => factory,
                Err(refusal) => {
                    plan.faults.push(PlanFault {
                        scope: strategy_id.to_string(),
                        code: refusal.code(),
                        detail: format!("{refusal}: no candidate of it could get a scenario"),
                    });
                    continue;
                }
            };
            // A breakout candidate's facts come from the swing factories, a
            // setup candidate's from a setup factory only (STR-31 §2-1; V2 =
            // the STR-32 playbook factory).
            let fits = match rule.kind() {
                DiscoveryKind::Breakout => {
                    !matches!(factory, ScenarioFactory::SetupV1 | ScenarioFactory::SetupV2)
                }
                DiscoveryKind::Setups => {
                    matches!(factory, ScenarioFactory::SetupV1 | ScenarioFactory::SetupV2)
                }
                DiscoveryKind::IntradayMomentum => matches!(factory, ScenarioFactory::SetupV2),
            };
            if !fits {
                plan.faults.push(PlanFault {
                    scope: strategy_id.to_string(),
                    code: "FACTORY_RULE_MISMATCH",
                    detail: format!(
                        "{} pins {factory:?} beside the discovery rule {}: no candidate of it \
                         could get a scenario",
                        strategy_id,
                        rule.pin()
                    ),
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
        let reads =
            |kind: DiscoveryKind| packages.iter().any(|package| package.rule.kind() == kind);
        let (breakouts, setup_rules) =
            (reads(DiscoveryKind::Breakout), reads(DiscoveryKind::Setups));
        for (instrument, view) in last {
            let breakout = if breakouts {
                read_breakout(view, &mut plan.faults)
            } else {
                Breakout::Unknown
            };
            let setups = if setup_rules {
                read_setups(view, &mut plan.faults)
            } else {
                Setups::Unknown
            };
            // The session's intraday setups (module doc, "Intraday setups").
            let intraday = if setup_rules {
                read_setups_of(view, SETUPS_M15, &mut plan.faults)
            } else {
                Setups::Unknown
            };
            decide_instrument(
                instrument,
                view,
                (&breakout, &setups, &intraday),
                &packages,
                bars,
                basis,
                scan,
                at,
                &mut plan,
            )?;
            family(
                instrument, view, &breakout, &packages, bars, scan, at, &mut plan,
            );
        }
        if reads(DiscoveryKind::IntradayMomentum) {
            momentum(&packages, ranks, bars, rest, seeds, scan, at, &mut plan)?;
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

    fn on_views_ranked(
        &mut self,
        views: &[TruthView],
        bars: &BarStore,
        scan: &ScanRuntime,
        at: Pit4,
        basis: &PriceBasisBook,
        ranks: &[(MarketId, RankBook)],
    ) -> crate::service::Result<Injected> {
        self.plan_ranked(views, bars, scan, at, basis, ranks)
            .map(DiscoveryPlan::into_injected)
            .map_err(|error| HostError::Composition(format!("{}: {error}", error.code())))
    }

    fn on_views_momentum(
        &mut self,
        views: &[TruthView],
        bars: &BarStore,
        scan: &ScanRuntime,
        at: Pit4,
        basis: &PriceBasisBook,
        ranks: &[(MarketId, RankBook)],
        rest: &RestMinutes,
        seeds: &[CatalystSeed],
    ) -> crate::service::Result<Injected> {
        self.plan_momentum(views, bars, scan, at, basis, ranks, rest, seeds)
            .map(DiscoveryPlan::into_injected)
            .map_err(|error| HostError::Composition(format!("{}: {error}", error.code())))
    }
}

/// SB-65 (a): per US instrument, its REST minute bars of the session, oldest
/// first — the collector's REST tape (`bars_rest`, `stock_stream::tape`) as
/// knowable at the decision, each minute complete (module doc, step 2).
pub type RestMinutes = BTreeMap<String, Vec<Bar>>;

/// A KR filing that seeds an intraday momentum candidate (정민님 2026-11-03 "공시 경로도
/// 후보 열어보자 · 모의매매 바로 적용"): first seen after the previous session's close, its
/// title a catalyst ([`catalyst_title`]). The candidate is the momentum rule's own — it enters
/// only when the rule's trigger fires on the session's minutes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalystSeed {
    pub market: MarketId,
    /// The KRX short code the filing names.
    pub instrument: String,
    /// The filing id (`rcept_no`).
    pub filing: String,
    pub title: String,
    /// The first poll that saw it.
    pub available_at_ns: i64,
}

/// Title words of a filing that seeds ([`catalyst_title`]): provisional results, a supply
/// contract, a key business matter for investors, a product approval, a buyback, a bonus issue.
const CATALYST_TITLES: [&str; 6] = [
    "잠정",
    "공급계약체결",
    "투자판단관련주요경영사항",
    "품목허가",
    "자기주식취득결정",
    "무상증자결정",
];
/// Title words that never seed: a correction, a cancellation or termination, a subsidiary's
/// matter, an extension, a rights issue riding a bonus issue (`유무상증자결정`: the kernel reads
/// no rights issue in it).
const CATALYST_EXCLUDED: [&str; 7] = ["정정", "취소", "해지", "철회", "자회사", "연장", "유무상"];
/// A kernel severity at or below this is adverse (`stock_strategy::disclosure` — rights
/// issues, CB/BW, audit opinions, capital reductions …): never a seed.
const CATALYST_ADVERSE: i16 = -40;

/// Whether a filing titled `title` seeds ([`CatalystSeed`]).
pub fn catalyst_title(title: &str) -> bool {
    let text = title.trim();
    CATALYST_TITLES.iter().any(|word| text.contains(word))
        && !CATALYST_EXCLUDED.iter().any(|word| text.contains(word))
        && stock_strategy::disclosure::classify(text).severity > CATALYST_ADVERSE
}

/// The seeds of `filings` (`(ticker, filing)`, KR): each KRX name once, at its earliest
/// catalyst filing, oldest first.
pub fn catalyst_seeds(
    filings: &[(String, stock_strategy::disclosure::PolledFiling)],
) -> Vec<CatalystSeed> {
    let mut first: BTreeMap<&str, &stock_strategy::disclosure::PolledFiling> = BTreeMap::new();
    for (ticker, filing) in filings {
        if !stock_stream::hot::is_krx_short_code(ticker) || !catalyst_title(&filing.title) {
            continue;
        }
        let kept = first.entry(ticker.as_str()).or_insert(filing);
        if (filing.available_at_ns, &filing.filing) < (kept.available_at_ns, &kept.filing) {
            *kept = filing;
        }
    }
    let mut seeds: Vec<CatalystSeed> = first
        .into_iter()
        .map(|(ticker, filing)| CatalystSeed {
            market: MarketId::Kr,
            instrument: ticker.to_owned(),
            filing: filing.filing.clone(),
            title: filing.title.trim().to_owned(),
            available_at_ns: filing.available_at_ns,
        })
        .collect();
    seeds.sort_by(|a, b| {
        (a.available_at_ns, &a.instrument).cmp(&(b.available_at_ns, &b.instrument))
    });
    seeds
}

/// The window a seed is read in at `now_ns`: from the previous open session's close of
/// `market`, while `now_ns` is on an open day before its session completes; `None` outside it.
pub fn seed_since(calendar: &dyn MarketCalendar, market: MarketId, now_ns: i64) -> Option<i64> {
    let today = local_datetime(now_ns, market_tz(market)).date_naive();
    if calendar.is_open_day(today) != Some(true) {
        return None;
    }
    let (_, complete) = session_bounds(calendar, market, today)?;
    if now_ns >= complete {
        return None;
    }
    let mut day = today;
    for _ in 0..15 {
        day = day.pred_opt()?;
        if calendar.is_open_day(day) == Some(true) {
            return session_bounds(calendar, market, day).map(|(_, close)| close);
        }
    }
    None
}

/// The momentum rule's session series (module doc, step 2): the lane's bars
/// of the session, or — a lane that does not start at the open, or no lane at
/// all, with REST minutes from the open — the REST minutes before the lane's
/// first bar, then the lane (`true`: prefixed). Only minutes complete by
/// `now_ns` and on the lane's price scale are taken; without a REST minute at
/// the open the lane stands as it is (and waits `MOM_M1_NOT_FROM_OPEN`). The
/// prefixed session's VWAP is [`rest_vwap_use`].
pub(crate) fn momentum_session(
    market: MarketId,
    lane: &[Bar],
    rest: Option<&[Bar]>,
    open_ns: i64,
    close_ns: i64,
    now_ns: i64,
) -> (Vec<Bar>, VwapUse, bool) {
    let as_is = || (lane.to_vec(), VwapUse::Read, false);
    if lane.first().is_some_and(|bar| bar.ts_ns() == open_ns) {
        return as_is();
    }
    let Some(rest) = rest else {
        return as_is();
    };
    let until = lane.first().map_or(close_ns, Bar::ts_ns);
    let scale = lane.first().map(|bar| bar.close().scale());
    let prefix: Vec<Bar> = rest
        .iter()
        .filter(|bar| bar.ts_ns() >= open_ns && bar.ts_ns() < until)
        .filter(|bar| bar.ts_ns().saturating_add(M1_NS) <= now_ns)
        .filter(|bar| scale.is_none_or(|scale| bar.close().scale() == scale))
        .copied()
        .collect();
    if prefix.first().map(Bar::ts_ns) != Some(open_ns) {
        return as_is();
    }
    let mut session = prefix;
    session.extend_from_slice(lane);
    (session, rest_vwap_use(market), true)
}

/// Whether a session the REST minutes open reads its VWAP. KR does: the REST
/// minutes (`FHKST03010200`, `FID_COND_MRKT_DIV_CODE=J`) and the socket's
/// prints (`H0STCNT0`; NXT is `bars_nxt`) are both the KRX tape, one volume
/// basis. US does not: an exchange-only volume (`MOM_VWAP_DEGRADED`, lead 46
/// 2026-10-13).
const fn rest_vwap_use(market: MarketId) -> VwapUse {
    match market {
        MarketId::Kr => VwapUse::Read,
        MarketId::Us => VwapUse::Degraded,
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

/// What one view tells the HOT demand (`hot_set.rs`, "Precedence inside a
/// rank"; lead 46, 2026-10-12 decisions b and c): the instrument's
/// `FEATURE.atr_14` while `HEALTHY` (in price units, the band's yardstick)
/// and, when its `STRUCTURE.SETUPS` day was judged, each candidate-shaped
/// pair's published entry line (`<id>__entry`, before the factory's
/// rounding) — the line an `OBSERVING` candidate of that pair will freeze.
/// `None` = not known on this view (no healthy fact, an unjudged window, or
/// one that cannot be read: the planner names that fault, this does not).
/// Precedence only: nothing here decides a candidate.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewHints {
    pub atr: Option<f64>,
    pub setup_lines: Option<BTreeMap<(&'static str, Timing), Price>>,
}

/// [`ViewHints`] of `view`, read as the planner reads it ([`read_setups`],
/// [`read_atr`]'s value).
pub fn view_hints(view: &TruthView) -> ViewHints {
    let atr = healthy_fact(view, ATR)
        .and_then(|fact| {
            fact.values.get(ATR_KEY).copied().or_else(|| {
                (fact.values.len() == 1)
                    .then(|| fact.values.values().next().copied())
                    .flatten()
            })
        })
        .map(to_f64)
        .filter(|atr| atr.is_finite() && *atr > 0.0);
    let setup_lines = match read_setups(view, &mut Vec::new()) {
        Setups::Judged(judged) => Some(
            judged
                .into_iter()
                .map(|(pair, live)| (pair, live.entry))
                .collect(),
        ),
        Setups::Unknown => None,
    };
    ViewHints { atr, setup_lines }
}

/// The nearest WATCH pair of the view's judged `STRUCTURE.SETUPS` day (`derive.rs` "Setups",
/// `watch__<id>__d_atr`): `|E − close| / ATR`, the smallest; `None` when the day was not
/// judged, the fact is not `HEALTHY`, or it names no WATCH pair (B v1, the `SETUP_WATCH` demand).
pub fn view_watch(view: &TruthView) -> Option<f64> {
    let fact = healthy_fact(view, SETUPS)?;
    if fact.flags.get(SETUPS_JUDGED) != Some(&true) {
        return None;
    }
    let suffix = format!("__{}", super::derive::SETUP_WATCH_D_ATR);
    fact.values
        .iter()
        .filter(|(key, _)| {
            key.starts_with(super::derive::SETUP_WATCH_PREFIX) && key.ends_with(&suffix)
        })
        .map(|(_, d_atr)| to_f64(*d_atr).abs())
        .filter(|d_atr| d_atr.is_finite())
        .min_by(f64::total_cmp)
}

/// The view's fact of `capability` while the view reports it `HEALTHY`.
fn healthy_fact<'v>(view: &'v TruthView, capability: &str) -> Option<&'v NormalizedFact> {
    let id = CapabilityId(capability.to_string());
    view.capabilities
        .get(&id)
        .filter(|state| state.quality == Quality::Healthy)?;
    view.facts.get(&id).map(AsRef::as_ref)
}

/// The view's setups (module doc, "Setup rules"), a fault for what cannot be
/// read: a judged fact names a pair only with all of its keys — positive
/// lines, the invalidation under the entry, a `detected_at_ns` (scale 0) at
/// or before the fact's own instant, and the three flags with `bucket_ready`
/// and `proximity_ok` set (the producer writes candidate-shaped pairs only).
fn read_setups<'v>(view: &'v TruthView, faults: &mut Vec<PlanFault>) -> Setups<'v> {
    read_setups_of(view, SETUPS, faults)
}

/// [`read_setups`] of `capability`: `STRUCTURE.SETUPS`, or the session's
/// `STRUCTURE.SETUPS_M15` (module doc, "Intraday setups") — the same keys.
fn read_setups_of<'v>(
    view: &'v TruthView,
    capability: &'static str,
    faults: &mut Vec<PlanFault>,
) -> Setups<'v> {
    let Some(fact) = healthy_fact(view, capability) else {
        return Setups::Unknown;
    };
    let mut fault = |detail: String| {
        faults.push(PlanFault {
            scope: view.instrument.clone(),
            code: "SETUPS_UNREADABLE",
            detail: format!("{capability} at {}: {detail}", fact.occurred_at_ns),
        });
        Setups::Unknown
    };
    match fact.flags.get(SETUPS_JUDGED) {
        None => return fault("no setups_judged flag".to_string()),
        // A window the lake does not judge: nothing was decided.
        Some(false) => return Setups::Unknown,
        Some(true) => {}
    }
    let mut judged = BTreeMap::new();
    for pair in setups::SETUP_TIMINGS {
        let id = setups::fact_id(pair.0, pair.1);
        let key = |field: &str| setup_key(&id, field);
        let (entry, invalidation, detected_at, fired, ready, reach) = (
            fact.values.get(&key(SETUP_ENTRY)).copied(),
            fact.values.get(&key(SETUP_INVALIDATION)).copied(),
            fact.values.get(&key(SETUP_DETECTED_AT_NS)).copied(),
            fact.flags.get(&key(SETUP_FIRED)).copied(),
            fact.flags.get(&key(SETUP_BUCKET_READY)).copied(),
            fact.flags.get(&key(SETUP_PROXIMITY_OK)).copied(),
        );
        let named = [entry, invalidation, detected_at]
            .iter()
            .any(Option::is_some)
            || [fired, ready, reach].iter().any(Option::is_some);
        if !named {
            continue;
        }
        let (Some(entry), Some(invalidation), Some(detected_at), Some(_), Some(true), Some(true)) =
            (entry, invalidation, detected_at, fired, ready, reach)
        else {
            return fault(format!(
                "{id}: a pair needs its lines, its detection instant and its flags, \
                 bucket_ready and proximity_ok set"
            ));
        };
        if invalidation.raw() <= 0 || entry.raw() <= 0 || to_f64(invalidation) >= to_f64(entry) {
            return fault(format!(
                "{id}: the lines are not 0 < invalidation < entry ({invalidation:?} / {entry:?})"
            ));
        }
        if detected_at.scale() != 0
            || detected_at.raw() <= 0
            || detected_at.raw() > fact.occurred_at_ns
        {
            return fault(format!(
                "{id}: a detected_at_ns {detected_at:?} not at or before the fact"
            ));
        }
        judged.insert(
            pair,
            SetupLive {
                entry,
                invalidation,
                detected_at_ns: detected_at.raw(),
                fact,
            },
        );
    }
    Setups::Judged(judged)
}

// ── 1. signals ───────────────────────────────────────────────────────────────

/// One subject of the candidate machine on discovery's pass, as the effector needs it (module
/// doc, "The candidate machine").
enum Judging<'r> {
    /// An identity with no open candidate: its signal, built from its detection, and the
    /// package it is for.
    Identity {
        instrument: String,
        strategy_id: String,
        signal: Result<DiscoverySignal, String>,
    },
    /// An open candidate: its intraday end, its composition and a ready one's revision, as the
    /// planner computed them where it always did.
    Record {
        record: &'r CandidateRecord,
        end: Option<(CandidateTerminalReason, String)>,
        step: Option<Box<Step>>,
        /// Its revision's place among the view's revisable candidates (`scenario`).
        revision: Option<usize>,
    },
}

/// The setup package a ready candidate's revision is judged under (TRADING-PIPELINE §7-3): its
/// own package's setup rule, on a D1 scope.
fn revising<'p, 's>(
    record: &CandidateRecord,
    packages: &'p [Discovering<'s>],
) -> Option<&'p Discovering<'s>> {
    let id = record.id();
    let scope = id.structural_scope();
    if record.state() != CandidateState::ScenarioReady || DiscoveryRule::is_m15_scope(scope) {
        return None;
    }
    packages.iter().find(|package| {
        package.strategy_id == id.strategy_id()
            && package.ir.identity.version == id.strategy_version()
            && package.rule.owns_scope(scope)
            && package.rule.kind() == DiscoveryKind::Setups
    })
}

/// The subjects of one matrix: what the effector needs, the host's arms, the table's states.
#[derive(Default)]
struct Subjects<'r> {
    judging: Vec<Judging<'r>>,
    ctxs: Vec<DiscoveryCtx>,
    states: Vec<stock_judge::machines::CandidateState>,
}

/// The composition's outcome as the candidate table reads it (`compose_outcome`): a close by
/// its reason's code (`STRUCTURE_LOST`, `SUPERSEDED`, `HORIZON_EXPIRED`).
fn outcome(step: &Step) -> &'static str {
    match step {
        Step::Wait => "WAIT",
        Step::Attach(_) | Step::AttachNoted(..) => "ATTACH",
        Step::Close(why, _) => why.code(),
    }
}

/// One identity of `package` in `scope` on the view, unless its newest candidate is open (that
/// candidate is its own subject) or the view shows no detection of it (nothing could signal).
/// Recordable under the registry's rule (module doc, step 1): not a detection delivered again,
/// not after a close at or after the decision instant — and an intraday pair's not while its
/// daily candidate is open.
#[allow(clippy::too_many_arguments)]
fn identity<'r>(
    instrument: &str,
    market: MarketId,
    package: &Discovering<'_>,
    scope: &str,
    (detected_at_ns, fact): (i64, &NormalizedFact),
    daily_open: bool,
    registry: &'r CandidateRegistry,
    now: i64,
    subjects: &mut Subjects<'r>,
) -> Result<(), DiscoveryError> {
    let horizon = package.rule.horizon();
    let newest = newest_candidate(registry, instrument, &package.ir.identity, scope, horizon)?;
    if newest.is_some_and(CandidateRecord::is_open) {
        return Ok(());
    }
    let recordable = !daily_open
        && newest.is_none_or(|record| {
            record.created().occurred_at_ns() < detected_at_ns
                && record
                    .terminal()
                    .is_none_or(|(_, closed_at_ns)| closed_at_ns < now)
        });
    subjects.ctxs.push(DiscoveryCtx::identity(
        candidate::subject(market, instrument, package.rule, scope, package.ir),
        package.rule,
        scope,
        false,
        Ok(recordable),
    ));
    subjects
        .states
        .push(candidate::phase(newest.map(CandidateRecord::state)));
    subjects.judging.push(Judging::Identity {
        instrument: instrument.to_owned(),
        strategy_id: package.strategy_id.to_owned(),
        signal: signal_of(instrument, scope, horizon, (detected_at_ns, fact), now),
    });
    Ok(())
}

/// The pair's live detection on the view: its instant and the fact.
fn live_pair<'v>(setups: &Setups<'v>, pair: &SetupPair) -> Option<(i64, &'v NormalizedFact)> {
    match setups {
        Setups::Judged(judged) => judged
            .get(pair)
            .map(|live| (live.detected_at_ns, live.fact)),
        Setups::Unknown => None,
    }
}

/// The candidate machine on one instrument's view (module doc, "The candidate machine"): the
/// identities of the planned packages' rules, then the open candidates — one matrix, the
/// effects in that order.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn decide_instrument(
    instrument: &str,
    view: &TruthView,
    (breakout, setups, intraday): (&Breakout<'_>, &Setups<'_>, &Setups<'_>),
    packages: &[Discovering<'_>],
    bars: &BarStore,
    basis: &PriceBasisBook,
    scan: &ScanRuntime,
    at: Pit4,
    plan: &mut DiscoveryPlan,
) -> Result<(), DiscoveryError> {
    let now = at.decision_at_ns();
    let market = view.market;
    let registry = scan.candidates();
    let mut subjects = Subjects::default();
    // 1. The identities, package by package in strategy-id order: the breakout scope; each
    // pair's daily scope, then its intraday one.
    for package in packages {
        match package.rule.kind() {
            DiscoveryKind::Breakout => {
                let (Some(scope), Breakout::Live(live)) =
                    (package.rule.structural_scope(), breakout)
                else {
                    continue;
                };
                identity(
                    instrument,
                    market,
                    package,
                    scope,
                    (live.detected_at_ns, live.fact),
                    false,
                    registry,
                    now,
                    &mut subjects,
                )?;
            }
            DiscoveryKind::Setups => {
                for pair in package.rule.pairs() {
                    let daily = package.rule.scope_of(*pair);
                    if let (Some(scope), Some(detection)) = (&daily, live_pair(setups, pair)) {
                        identity(
                            instrument,
                            market,
                            package,
                            scope,
                            detection,
                            false,
                            registry,
                            now,
                            &mut subjects,
                        )?;
                    }
                    if let (Some(scope), Some(detection)) =
                        (package.rule.m15_scope_of(*pair), live_pair(intraday, pair))
                    {
                        // One candidate per instrument and pair (module doc, "Intraday setups").
                        let daily_open = match &daily {
                            Some(daily) => newest_candidate(
                                registry,
                                instrument,
                                &package.ir.identity,
                                daily,
                                package.rule.horizon(),
                            )?
                            .is_some_and(CandidateRecord::is_open),
                            None => false,
                        };
                        identity(
                            instrument,
                            market,
                            package,
                            &scope,
                            detection,
                            daily_open,
                            registry,
                            now,
                            &mut subjects,
                        )?;
                    }
                }
            }
            // Read from the ranking lists, not the view (module doc, "The intraday momentum
            // rule").
            DiscoveryKind::IntradayMomentum => {}
        }
    }
    let identities = subjects.judging.len();
    // A ready setup candidate's revisions are the scenario machine's (`scenario`): the feature
    // layer's breakout and break over the view's D1 lane first, the factories then in registry
    // order below.
    let revised: Vec<(&CandidateRecord, &Discovering<'_>)> = registry
        .open_for_instrument(instrument)
        .into_iter()
        .filter_map(|record| revising(record, packages).map(|package| (record, package)))
        .collect();
    let mut revisable = scenario::Revisable::supply(
        scan.judgment(),
        revised.iter().map(|(record, _)| *record).collect(),
        view,
        &revised
            .iter()
            .map(|(_, package)| *package)
            .collect::<Vec<_>>(),
        bars,
        now,
    )
    .map_err(DiscoveryError::Judgment)?;
    let mut revised_at = 0;
    // 2. The open candidates in registry order, each computed where the planner always did:
    // an intraday one's end first, then a ready one's revision, an observing one's composition.
    let mut faults = Vec::new();
    for record in registry.open_for_instrument(instrument) {
        let id = record.id();
        let scope = id.structural_scope();
        let owns = |package: &Discovering<'_>| {
            package.strategy_id == id.strategy_id()
                && package.ir.identity.version == id.strategy_version()
                && package.rule.owns_scope(scope)
        };
        let Some(owner) = packages.iter().find(|package| owns(package)) else {
            continue;
        };
        // Composed from the registry (`momentum`), with or without a view.
        if owner.rule.kind() == DiscoveryKind::IntradayMomentum {
            continue;
        }
        let state = record.state();
        let end = if DiscoveryRule::is_m15_scope(scope)
            && matches!(
                state,
                CandidateState::Observing | CandidateState::ScenarioReady
            ) {
            intraday_end(record, owner, view, setups, bars, at)
        } else {
            None
        };
        let mut revision = None;
        let mut step = None;
        if end.is_none() && state == CandidateState::ScenarioReady {
            // TRADING-PIPELINE §7-3: a ready setup candidate's scenario may need its next
            // revision (the BRK pair after its breakout, the next support).
            if let Some(package) = revising(record, packages) {
                revisable.judge(
                    revised_at,
                    package,
                    view,
                    setups,
                    scan.basis_composed(id),
                    bars,
                    at,
                    &mut faults,
                );
                revision = Some(revised_at);
                revised_at += 1;
            }
        } else if end.is_none()
            && state == CandidateState::Observing
            && let Some(package) = packages
                .iter()
                .find(|package| owns(package) && package.rule.horizon() == id.horizon())
        {
            step = Some(match package.rule.kind() {
                DiscoveryKind::Breakout => compose(
                    record,
                    package.ir,
                    view,
                    breakout,
                    (bars, basis),
                    at,
                    &mut faults,
                ),
                // An intraday scope reads the session's fact (module doc, "Intraday setups").
                DiscoveryKind::Setups => compose_setup(
                    record,
                    package,
                    view,
                    if DiscoveryRule::is_m15_scope(scope) {
                        intraday
                    } else {
                        setups
                    },
                    bars,
                    at,
                    &mut faults,
                ),
                DiscoveryKind::IntradayMomentum => Step::Wait,
            });
        }
        let ended = end.as_ref().map(|(why, _)| {
            if *why == CandidateTerminalReason::Superseded {
                IntradayEnd::SupersededByD1
            } else {
                IntradayEnd::SessionEnded
            }
        });
        subjects.ctxs.push(DiscoveryCtx::record(
            candidate::subject(market, instrument, owner.rule, scope, owner.ir),
            owner.rule,
            scope,
            ended,
            step.as_ref().map(outcome),
        ));
        subjects.states.push(candidate::phase(Some(state)));
        subjects.judging.push(Judging::Record {
            record,
            end,
            step: step.map(Box::new),
            revision,
        });
    }
    plan.basis_composed.extend(revisable.take_composed());
    let revisions = revisable
        .decide(scan.judgment())
        .map_err(DiscoveryError::Judgment)?;
    let sources = candidate::sources(view, &[BREAKOUT, SETUPS, SETUPS_M15]);
    settle(
        scan,
        subjects,
        identities,
        (faults, revisions),
        sources,
        at,
        plan,
    )
}

/// Decides `subjects` and applies the rows (module doc, "The candidate machine"): the first
/// `identities` are identities, the rest open candidates; `faults` the candidates'
/// computations', reported after the identities' as the planner always did.
fn settle(
    scan: &ScanRuntime,
    subjects: Subjects<'_>,
    identities: usize,
    (faults, mut revisions): (Vec<PlanFault>, Vec<Option<scenario::Revision>>),
    sources: stock_features::Sources,
    at: Pit4,
    plan: &mut DiscoveryPlan,
) -> Result<(), DiscoveryError> {
    let Subjects {
        judging,
        ctxs,
        states,
    } = subjects;
    if ctxs.is_empty() {
        plan.faults.extend(faults);
        return Ok(());
    }
    let decided = candidate::decide(
        scan.judgment(),
        &ctxs,
        &states,
        sources,
        at.decision_at_ns(),
    )
    .map_err(DiscoveryError::Judgment)?;
    let defect = |what: &str| DiscoveryError::Judgment(what.to_owned());
    let mut faults = Some(faults);
    for (index, (judging, decided)) in judging.into_iter().zip(&decided).enumerate() {
        if index == identities
            && let Some(faults) = faults.take()
        {
            plan.faults.extend(faults);
        }
        let row = candidate::row(decided).map_err(DiscoveryError::Judgment)?;
        match judging {
            Judging::Identity {
                instrument,
                strategy_id,
                signal,
            } => {
                if row != candidate::DISCOVER {
                    continue;
                }
                match signal {
                    Ok(signal) => plan.signals.push((signal, strategy_id)),
                    Err(detail) => plan.faults.push(PlanFault {
                        scope: instrument,
                        code: "SIGNAL_REFUSED",
                        detail,
                    }),
                }
            }
            Judging::Record {
                record,
                end,
                step,
                revision,
            } => {
                let id = record.id().clone();
                match (row, end, step.map(|step| *step), revision) {
                    (
                        candidate::SUPERSEDED_BY_D1 | candidate::SESSION_ENDED,
                        Some((why, code)),
                        ..,
                    ) => {
                        plan.closes.push(PlannedClose {
                            candidate: id,
                            why,
                            code,
                        });
                    }
                    (candidate::ATTACH, _, Some(Step::Attach(facts)), _) => {
                        plan.scenario_facts.push((id, facts, at));
                    }
                    (candidate::ATTACH, _, Some(Step::AttachNoted(facts, note)), _) => {
                        plan.scenario_facts.push((id, facts, at));
                        plan.scenario_notes.push(note);
                    }
                    (row, _, Some(Step::Close(why, code)), _)
                        if candidate::CLOSES.contains(&row) =>
                    {
                        plan.closes.push(PlannedClose {
                            candidate: id,
                            why,
                            code,
                        });
                    }
                    (
                        candidate::SUPERSEDED_BY_D1
                        | candidate::SESSION_ENDED
                        | candidate::ATTACH
                        | candidate::DISCOVER,
                        ..,
                    ) => return Err(defect("a candidate row its inputs do not carry")),
                    (row, ..) if candidate::CLOSES.contains(&row) => {
                        return Err(defect("a close without the composition's"));
                    }
                    // The default row: a ready candidate's revision, as the scenario machine
                    // decided it.
                    (_, _, _, Some(index)) => {
                        match revisions.get_mut(index).and_then(Option::take) {
                            Some(scenario::Revision::Revise(facts, note)) => {
                                plan.scenario_revisions.push((id, *facts, at));
                                plan.scenario_notes.push(note);
                            }
                            Some(scenario::Revision::Close(why, code)) => {
                                plan.closes.push(PlannedClose {
                                    candidate: id,
                                    why,
                                    code,
                                });
                            }
                            None => {}
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    if let Some(faults) = faults {
        plan.faults.extend(faults);
    }
    Ok(())
}

/// The discovery hit of a live detection: the scope and horizon, the
/// detection's clocks (`occurred` = `detected_at_ns`, the fact's availability
/// and receipt), decided at `now`.
fn signal_of(
    instrument: &str,
    scope: &str,
    horizon: Horizon,
    (detected_at_ns, fact): (i64, &NormalizedFact),
    now: i64,
) -> Result<DiscoverySignal, String> {
    let id = InstrumentId::new(instrument).map_err(|error| error.to_string())?;
    let clocks = Pit4::new(
        detected_at_ns,
        fact.available_at_ns,
        fact.ingested_at_ns,
        now,
    )
    .map_err(|error| error.to_string())?;
    DiscoverySignal::new(id, scope, horizon, clocks).map_err(|error| error.to_string())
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

/// How an intraday setup candidate ends (module doc, "Intraday setups"), if it does now: the
/// daily judgment of the session it was detected in names its pair → `SUPERSEDED_BY_D1`; that
/// session has ended → `INTRADAY_SETUP_EXPIRED`. `None` while neither (or the calendar cannot
/// place its session).
fn intraday_end(
    record: &CandidateRecord,
    package: &Discovering<'_>,
    view: &TruthView,
    daily: &Setups<'_>,
    bars: &BarStore,
    at: Pit4,
) -> Option<(CandidateTerminalReason, String)> {
    let pair = package.rule.pair_of_scope(record.id().structural_scope())?;
    let calendar = bars.calendar(view.market)?;
    let detected = record.created().occurred_at_ns();
    let day = local_datetime(detected.saturating_sub(1), market_tz(view.market)).date_naive();
    let session = session_interval(Timeframe::D1, calendar, day)
        .ok()
        .flatten()?;
    if let Setups::Judged(judged) = daily
        && judged
            .get(&pair)
            .is_some_and(|live| live.detected_at_ns >= session.end_ns)
    {
        return Some((
            CandidateTerminalReason::Superseded,
            SUPERSEDED_BY_D1.to_owned(),
        ));
    }
    (at.decision_at_ns() >= session.end_ns).then(|| {
        (
            CandidateTerminalReason::HorizonExpired,
            INTRADAY_SETUP_EXPIRED.to_owned(),
        )
    })
}

/// The setup factory's inputs for one `OBSERVING` setup candidate and what the
/// factory makes of them (module doc, "Setup rules"): the pair its scope
/// names, read from the judged day's `STRUCTURE.SETUPS`; `FEATURE.atr_14` on
/// the daily bars' price scale; the latest completed `entry.trigger_tf` close
/// as the last price. The lines are the fact's, before rounding — the
/// factory rounds them and judges the stop (`SetupInputs`).
fn compose_setup(
    record: &CandidateRecord,
    package: &Discovering<'_>,
    view: &TruthView,
    setups: &Setups<'_>,
    bars: &BarStore,
    at: Pit4,
    faults: &mut Vec<PlanFault>,
) -> Step {
    let structure_lost =
        |code: &str| Step::Close(CandidateTerminalReason::StructureLost, code.to_string());
    let Setups::Judged(judged) = setups else {
        return Step::Wait;
    };
    // A setup candidate whose scope is no pair of its package's rule: the package's
    // configuration, never a wait that never ends (lead 6e 10-14 ⑤, §7 F-18) — named, and the
    // candidate is not composed.
    let Some(pair) = package.rule.pair_of_scope(record.id().structural_scope()) else {
        faults.push(PlanFault {
            scope: package.strategy_id.to_string(),
            code: "SETUP_PAIR_UNKNOWN",
            detail: format!(
                "{}: {} is no pair of {}",
                record.id(),
                record.id().structural_scope(),
                package.rule.pin()
            ),
        });
        return Step::Wait;
    };
    // The judged day no longer names the pair: it is not live. The factory's
    // own refusal for it — its inputs cannot say "absent", so the planner
    // raises it (`FactoryRefusal::SetupNotLive`).
    let Some(live) = judged.get(&pair) else {
        let refusal = FactoryRefusal::SetupNotLive {
            reason: "the judged day does not name the candidate's pair",
        };
        return structure_lost(refusal.code());
    };
    // The candidate's detection is the one its creation names; a later one
    // replaced it, an earlier one is not its own.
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
    let Some(calendar) = bars.calendar(view.market) else {
        return Step::Wait;
    };
    // The ATR was measured on the daily bars: their price scale.
    let Some(daily) = bars.latest_completed(instrument, Timeframe::D1) else {
        return Step::Wait;
    };
    let Some(atr) = read_atr(view, daily.bar.close().scale(), faults) else {
        return Step::Wait;
    };
    let ir = package.ir;
    // The last price is the price lane's (STR-32 WP2 `entry.price_tf`, else
    // the trigger TF — V1 packages are unchanged).
    let Some(last) = bars.latest_completed(instrument, ir.entry.price_timeframe()) else {
        return Step::Wait;
    };
    let facts = if ScenarioFactory::of(ir) == Ok(ScenarioFactory::SetupV2) {
        // STR-32 §2: a PB-BRK pair whose breakout a D1 close confirmed since its
        // detection is composed after the breakout — X the breakout band's
        // (`scan::after_breakout`, lead 46 pre-install review 3).
        let d1: Vec<Bar> = bars
            .completed(instrument, Timeframe::D1)
            .filter(|bar| bar.provenance.available_at_ns <= at.decision_at_ns())
            .map(|bar| *bar.bar)
            .collect();
        let stage =
            if super::scan::after_breakout(pair.0, pair.1, live.entry, live.detected_at_ns, &d1) {
                SetupStage::AfterBreakout
            } else {
                SetupStage::First
            };
        // STR-32 WP3: the playbook factory, with the level engine's bands.
        let inputs = V2Inputs {
            market: view.market,
            last_price: last.bar.close(),
            atr_14: atr,
            atr_w1: weekly_atr(ir, bars, instrument, daily.bar, calendar, atr.price_scale()),
            source: V2Source::Setup {
                entry: live.entry,
                invalidation: live.invalidation,
                detected_at_ns: live.detected_at_ns,
                timing: pair.1,
                stage,
            },
            levels: confluence_bands(view, faults),
        };
        return match setup_scenario_v2(ir, record, &inputs, calendar) {
            Ok(v2) if v2.scenario.facts.expiry_at_ns <= at.decision_at_ns() => Step::Close(
                CandidateTerminalReason::HorizonExpired,
                HORIZON_EXPIRED.to_string(),
            ),
            Ok(v2) => {
                let note = scenario_note(record, view.market, &v2);
                Step::AttachNoted(v2.scenario.facts, note)
            }
            Err(FactoryRefusal::CalendarUnknown { .. }) => Step::Wait,
            Err(refusal) => structure_lost(refusal.code()),
        };
    } else {
        let inputs = SetupInputs {
            market: view.market,
            last_price: last.bar.close(),
            entry: live.entry,
            invalidation: live.invalidation,
            detected_at_ns: live.detected_at_ns,
            timing: pair.1,
            atr_14: atr,
        };
        setup_scenario(ir, record, &inputs, calendar)
            .map(|scenario| (scenario.facts, scenario.provenance.stop_over_cap))
    };
    match facts {
        Ok((facts, _)) if facts.expiry_at_ns <= at.decision_at_ns() => Step::Close(
            CandidateTerminalReason::HorizonExpired,
            HORIZON_EXPIRED.to_string(),
        ),
        // Decision h (정민님 2026-10-13 03:0x; lead 46 pre-install review 10): the V1
        // setup factory's stale and reach gates are records — the scenario is attached
        // and its note says which held (the chase cap stops the order), as V2's does.
        // 정민님 2026-11-03: so is a stop over the pair's cap.
        Ok((facts, stop_over_cap)) => {
            let last_price = last.bar.close();
            let stale = breakout_is_stale(last_price, facts.entry_price).unwrap_or(false);
            let unreachable =
                entry_unreachable(last_price, facts.entry_price, atr).unwrap_or(false);
            if !(stale || unreachable || stop_over_cap) {
                return Step::Attach(facts);
            }
            let mut detail = format!(
                "SETUP_V1 e={} last={} stale_breakout={} entry_unreachable={}",
                facts.entry_price.raw(),
                last_price.raw(),
                u8::from(stale),
                u8::from(unreachable),
            );
            if stop_over_cap {
                detail.push_str(&format!(
                    " {STOP_OVER_CAP}=1 h={}",
                    facts.stop_price.map_or(0, |h| h.raw())
                ));
            }
            let note = ScenarioNote {
                candidate: record.id().clone(),
                instrument: record.id().instrument_id().to_owned(),
                market: view.market,
                code: stock_strategy::playbook::of_pair(pair.0, pair.1)
                    .map_or("SETUP_V1", |playbook| playbook.code()),
                detail,
            };
            Step::AttachNoted(facts, note)
        }
        // 정민님 2026-10-13 03:0x: an unknown calendar day is waited out, not a
        // lost structure — the candidate stays and the next view decides.
        Err(FactoryRefusal::CalendarUnknown { .. }) => Step::Wait,
        Err(refusal) => structure_lost(refusal.code()),
    }
}

/// `STRUCTURE.CONFLUENCE` (af's level engine, contract 221b3f23) as the V2
/// factory reads it: the support bands `sup1`…`sup5` under `conf_anchor`,
/// nearest first. A band whose keys are not all there is skipped (the fact
/// states no band by leaving its keys out); an unreadable state is a fault and
/// skips the band. No healthy fact = [`LevelInput::Absent`] ("사실 없음").
fn confluence_bands(view: &TruthView, faults: &mut Vec<PlanFault>) -> LevelInput {
    let Some(fact) = healthy_fact(view, CONFLUENCE) else {
        return LevelInput::Absent;
    };
    LevelInput::Bands(confluence_bands_of(fact, &view.instrument, faults))
}

/// The support bands of a `STRUCTURE.CONFLUENCE` fact ([`confluence_bands`]'s reading, whatever
/// its quality): the runner's discovery reads them off a healthy fact, the desk's published copy
/// (`runner_facts::confluence_doc`, generation 23) off the same fact, so both draw the same bands.
/// A band that cannot be read is a fault on `scope`.
pub(crate) fn confluence_bands_of(
    fact: &NormalizedFact,
    scope: &str,
    faults: &mut Vec<PlanFault>,
) -> Vec<LevelBand> {
    let mut bands = Vec::new();
    for k in 1_u8..=5 {
        let value = |field: &str| fact.values.get(&format!("sup{k}_{field}")).copied();
        let (Some(lo), Some(hi), Some(strength), Some(evidence_n)) = (
            value("lo"),
            value("hi"),
            value("strength"),
            value("evidence_n"),
        ) else {
            continue;
        };
        let state = fact
            .codes
            .get(&format!("sup{k}_state"))
            .and_then(|code| BandState::parse(code));
        let (Some(state), Ok(strength), Ok(evidence_n)) = (
            state,
            strength.normalize_to(3).map(|strength| strength.raw()),
            u32::try_from(evidence_n.raw()),
        ) else {
            faults.push(PlanFault {
                scope: scope.to_owned(),
                code: "CONFLUENCE_UNREADABLE",
                detail: format!("{CONFLUENCE} sup{k} at {}", fact.occurred_at_ns),
            });
            continue;
        };
        bands.push(LevelBand {
            k,
            lo,
            hi,
            strength,
            evidence_n,
            state,
            tfs: fact
                .codes
                .get(&format!("sup{k}_tfs"))
                .cloned()
                .unwrap_or_default(),
        });
    }
    bands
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

/// FIX-1025 H1: the W1 ATR14 of `instrument` for a package on the weekly stop rule
/// ([`weekly_stop_rule`]) — over the weekly bars that began before the week of `daily`
/// ([`weeks_before`]: no week still forming enters), at the D1 ATR's `scale`. `None` for a package
/// off the rule (not read), fewer than 15 such weeks, a week the calendar cannot place, or another
/// scale — the factory records it unknown, never a refusal.
pub(crate) fn weekly_atr(
    ir: &NormalizedStrategyIr,
    bars: &BarStore,
    instrument: &str,
    daily: &Bar,
    calendar: &dyn MarketCalendar,
    scale: u8,
) -> Option<AtrValue> {
    if !weekly_stop_rule(ir) {
        return None;
    }
    let weeks = held_bars(bars, instrument, Timeframe::W1)?;
    let weeks = weeks_before(weeks, daily, calendar, calendar.market())?;
    let atr = wilder_atr(weeks, 14).ok()??;
    (atr.price_scale() == scale).then_some(atr)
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

// ── the intraday momentum rule ───────────────────────────────────────────────

/// The intraday momentum rule's signals and scenarios (module doc, "The
/// intraday momentum rule"); `seeds` = the disclosure seeds ([`CatalystSeed`]), each
/// recorded as a list member is.
#[allow(clippy::too_many_arguments)]
fn momentum(
    packages: &[Discovering<'_>],
    ranks: &[(MarketId, RankBook)],
    bars: &BarStore,
    rest: &RestMinutes,
    seeds: &[CatalystSeed],
    scan: &ScanRuntime,
    at: Pit4,
    plan: &mut DiscoveryPlan,
) -> Result<(), DiscoveryError> {
    let now = at.decision_at_ns();
    let registry = scan.candidates();
    let rules: Vec<&Discovering<'_>> = packages
        .iter()
        .filter(|package| package.rule.kind() == DiscoveryKind::IntradayMomentum)
        .collect();
    let mut subjects = Subjects::default();
    // 1. The identities, from each market's lists on its own session date: a member of a ready
    // book (`momentum_ready`) of a rule with no open candidate, recordable once a session — not
    // the day its newest candidate was created, nor after a close at or after the decision
    // instant.
    // One identity per (market, name) a tick: a list member and a seed of the same name are one.
    let mut named: std::collections::BTreeSet<(&'static str, String)> =
        std::collections::BTreeSet::new();
    // The identity of `instrument` from a source whose newest clocks are `(ts, available,
    // ingested)`.
    let mut identity = |subjects: &mut Subjects,
                        market: MarketId,
                        instrument: &str,
                        (ts_ns, available_at_ns, ingested_at_ns): (i64, i64, i64)|
     -> Result<(), DiscoveryError> {
        if !named.insert((market.code(), instrument.to_owned())) {
            return Ok(());
        }
        let tz = market_tz(market);
        let today = local_datetime(now, tz).date_naive();
        for package in &rules {
            let Some(scope) = package.rule.structural_scope() else {
                continue;
            };
            let horizon = package.rule.horizon();
            let held =
                newest_candidate(registry, instrument, &package.ir.identity, scope, horizon)?;
            if held.is_some_and(CandidateRecord::is_open) {
                continue;
            }
            let recordable = held.is_none_or(|record| {
                local_datetime(record.created().occurred_at_ns(), tz).date_naive() != today
                    && record
                        .terminal()
                        .is_none_or(|(_, closed_at_ns)| closed_at_ns < now)
            });
            let clocks = Pit4::new(ts_ns, available_at_ns, ingested_at_ns, now)
                .map_err(|error| error.to_string());
            let signal = InstrumentId::new(instrument)
                .map_err(|error| error.to_string())
                .and_then(|id| {
                    clocks.and_then(|clocks| {
                        DiscoverySignal::new(id, scope, horizon, clocks)
                            .map_err(|error| error.to_string())
                    })
                });
            subjects.ctxs.push(DiscoveryCtx::identity(
                candidate::subject(market, instrument, package.rule, scope, package.ir),
                package.rule,
                scope,
                true,
                Ok(recordable),
            ));
            subjects
                .states
                .push(candidate::phase(held.map(CandidateRecord::state)));
            subjects.judging.push(Judging::Identity {
                instrument: instrument.to_owned(),
                strategy_id: package.strategy_id.to_owned(),
                signal,
            });
        }
        Ok(())
    };
    for (market, book) in ranks {
        if book.state != RankBookState::Ready {
            continue;
        }
        for (instrument, listings) in &book.members {
            let Some(newest) = listings.iter().max_by_key(|listing| listing.ts_ns) else {
                continue;
            };
            identity(
                &mut subjects,
                *market,
                instrument,
                (newest.ts_ns, newest.available_at_ns, newest.ingested_at_ns),
            )?;
        }
    }
    // The disclosure seeds: their clocks are the seed's instant on the session's date - a
    // filing of the previous evening is today's candidate (its own instant is the seed's
    // `available_at_ns`, kept in the runner's seed line).
    for seed in seeds {
        let midnight = local_midnight_ns(seed.market, now).unwrap_or(seed.available_at_ns);
        let at_ns = seed.available_at_ns.max(midnight).min(now);
        identity(
            &mut subjects,
            seed.market,
            &seed.instrument,
            (at_ns, at_ns, at_ns),
        )?;
    }
    let identities = subjects.judging.len();
    // 2. Scenarios, of every observing candidate of the rule.
    let mut faults = Vec::new();
    for record in registry
        .iter()
        .filter(|record| record.state() == CandidateState::Observing)
    {
        let id = record.id();
        let Some(package) = rules.iter().find(|package| {
            package.strategy_id == id.strategy_id()
                && package.ir.identity.version == id.strategy_version()
                && package.rule.owns_scope(id.structural_scope())
                && package.rule.horizon() == id.horizon()
        }) else {
            continue;
        };
        let instrument = id.instrument_id();
        let rest = rest.get(instrument).map(Vec::as_slice);
        let step = compose_momentum(record, package, bars, rest, at, &mut faults);
        // The market of the rule's lists (compose_momentum's own reading).
        let market = if stock_stream::hot::is_krx_short_code(instrument) {
            MarketId::Kr
        } else {
            MarketId::Us
        };
        subjects.ctxs.push(DiscoveryCtx::record(
            candidate::subject(
                market,
                instrument,
                package.rule,
                id.structural_scope(),
                package.ir,
            ),
            package.rule,
            id.structural_scope(),
            None,
            Some(outcome(&step)),
        ));
        subjects
            .states
            .push(candidate::phase(Some(CandidateState::Observing)));
        subjects.judging.push(Judging::Record {
            record,
            end: None,
            step: Some(Box::new(step)),
            revision: None,
        });
    }
    settle(
        scan,
        subjects,
        identities,
        (faults, Vec::new()),
        stock_features::Sources::default(),
        at,
        plan,
    )
}

/// `[open, completion)` of the regular session of `date`, in UTC ns.
fn session_bounds(
    calendar: &dyn MarketCalendar,
    market: MarketId,
    date: chrono::NaiveDate,
) -> Option<(i64, i64)> {
    use chrono::TimeZone;
    let hours = calendar.session_hours(date).ok()?;
    let midnight = market_tz(market)
        .from_local_datetime(&date.and_hms_opt(0, 0, 0)?)
        .single()?
        .timestamp_nanos_opt()?;
    let minute = |at: u16| midnight.checked_add(i64::from(at).checked_mul(M1_NS)?);
    Some((
        minute(hours.regular_open.minutes_since_midnight())?,
        minute(hours.session_complete.minutes_since_midnight())?,
    ))
}

/// The market-local midnight of the date of `now_ns`.
fn local_midnight_ns(market: MarketId, now_ns: i64) -> Option<i64> {
    use chrono::TimeZone;
    let date = local_datetime(now_ns, market_tz(market)).date_naive();
    market_tz(market)
        .from_local_datetime(&date.and_hms_opt(0, 0, 0)?)
        .single()?
        .timestamp_nanos_opt()
}

/// The scenario of one observing intraday momentum candidate (module doc, "The
/// intraday momentum rule", step 2).
fn compose_momentum(
    record: &CandidateRecord,
    package: &Discovering<'_>,
    bars: &BarStore,
    rest: Option<&[Bar]>,
    at: Pit4,
    faults: &mut Vec<PlanFault>,
) -> Step {
    let now = at.decision_at_ns();
    let instrument = record.id().instrument_id();
    // A KRX short code is six characters led by a digit; every other id is a US ticker (the two
    // markets' lists are the only source of the rule's candidates).
    let market = if stock_stream::hot::is_krx_short_code(instrument) {
        MarketId::Kr
    } else {
        MarketId::Us
    };
    // Closed at its session's end, with the reason it was still waiting
    // (lead 46 2026-10-13: a MOM candidate that never fired says why).
    let ended = |last_wait: &str| {
        Step::Close(
            CandidateTerminalReason::HorizonExpired,
            format!("{MOM_SESSION_ENDED}:last_wait={last_wait}"),
        )
    };
    let Some(calendar) = bars.calendar(market) else {
        return Step::Wait;
    };
    let tz = market_tz(market);
    let today = local_datetime(now, tz).date_naive();
    if local_datetime(record.created().occurred_at_ns(), tz).date_naive() != today {
        return ended("SESSION_ROLLED");
    }
    let Some((open_ns, close_ns)) = session_bounds(calendar, market, today) else {
        return Step::Wait;
    };
    let past_close = now >= close_ns;
    let kernel = |faults: &mut Vec<PlanFault>, error: String| {
        faults.push(PlanFault {
            scope: instrument.to_owned(),
            code: "MOM_KERNEL_REFUSED",
            detail: error,
        });
        Step::Close(
            CandidateTerminalReason::StructureLost,
            KERNEL_REFUSED.to_string(),
        )
    };
    // No socket lane: the session's REST minutes stand for it (KR 11-03 — the socket's slots go
    // to the lots first, 109 KR names on 11-02 waited here all day with the tape holding them).
    let m1: &[Bar] = match held_bars(bars, instrument, Timeframe::M1) {
        Some(m1) => m1,
        None if rest.is_some_and(|rest| !rest.is_empty()) => &[],
        None => {
            if past_close {
                return ended("NO_M1_LANE");
            }
            faults.push(PlanFault {
                scope: instrument.to_owned(),
                code: "MOM_NO_M1_LANE",
                detail: "no completed M1 bar held and no REST minute of the session read"
                    .to_owned(),
            });
            return Step::Wait;
        }
    };
    let from = m1.partition_point(|bar| bar.ts_ns() < open_ns);
    let lane = &m1[from..m1.partition_point(|bar| bar.ts_ns() < close_ns)];
    // SB-65 (a): a lane not from the open, or none, takes the REST minutes before it.
    let (session, vwap_use, prefixed) =
        momentum_session(market, lane, rest, open_ns, close_ns, now);
    let session = session.as_slice();
    let since = record.created().decision_at_ns();
    let trigger = match first_trigger_with(session, open_ns, since, vwap_use) {
        Ok(MomDecision::Fired(trigger)) => trigger,
        Ok(MomDecision::NotYet) if past_close => return ended("NO_TRIGGER"),
        Ok(MomDecision::NotYet) => return Step::Wait,
        Ok(MomDecision::Unknown(why)) => {
            if past_close {
                return ended(why.code());
            }
            faults.push(PlanFault {
                scope: instrument.to_owned(),
                code: why.code(),
                detail: format!(
                    "{} M1 bars of the session held, the first {} min after the open",
                    session.len(),
                    session
                        .first()
                        .map_or(-1, |bar| (bar.ts_ns() - open_ns) / M1_NS)
                ),
            });
            return Step::Wait;
        }
        Err(error) => return kernel(faults, error.to_string()),
    };
    let stop = match invalidation_with(
        session,
        open_ns,
        &trigger,
        &pivot_params(PivotTimeframe::M3),
        vwap_use,
    ) {
        Ok(Some(stop)) => stop,
        // No swing low, and no VWAP line from an exchange-only volume.
        Ok(None) if vwap_use == VwapUse::Degraded => {
            return Step::Close(
                CandidateTerminalReason::StructureLost,
                stock_data::intraday_momentum::MomUnknown::VwapDegraded
                    .code()
                    .to_string(),
            );
        }
        Ok(None) => {
            return Step::Close(
                CandidateTerminalReason::StructureLost,
                FactoryRefusal::NoInvalidationStructure {
                    reason: "the momentum invalidation is not under the entry",
                }
                .code()
                .to_string(),
            );
        }
        Err(error) => return kernel(faults, error.to_string()),
    };
    // The cushion's ATR: the M3 buckets of the previous session held and of
    // this one through the trigger; else the D1 ATR (module doc).
    let scale = trigger.entry.scale();
    let mut m3 = Vec::new();
    if let Some(previous) = m1[..from].last() {
        let date = local_datetime(previous.ts_ns(), tz).date_naive();
        if let Some((prev_open, prev_close)) = session_bounds(calendar, market, date) {
            let start = m1[..from].partition_point(|bar| bar.ts_ns() < prev_open);
            match m3_bars(&m1[start..from], prev_open, prev_close) {
                Ok(buckets) => m3.extend(buckets),
                Err(error) => return kernel(faults, error.to_string()),
            }
        }
    }
    match m3_bars(&session[..=trigger.index], open_ns, trigger.completed_ns) {
        Ok(buckets) => m3.extend(buckets),
        Err(error) => return kernel(faults, error.to_string()),
    }
    let daily_atr = held_bars(bars, instrument, Timeframe::D1)
        .and_then(|daily| wilder_atr(daily, MOM_ATR_PERIOD).ok().flatten());
    let (stop_atr, atr_source) = match m3_atr(&m3) {
        Ok(Some(atr)) => (atr, MomAtrSource::M3),
        Ok(None) => {
            let Some(atr) = daily_atr else {
                return Step::Wait;
            };
            faults.push(PlanFault {
                scope: instrument.to_owned(),
                code: "MOM_ATR_D1_FALLBACK",
                detail: format!(
                    "{} M3 buckets held, fewer than {}: the cushion reads the D1 ATR",
                    m3.len(),
                    MOM_ATR_PERIOD + 1
                ),
            });
            (atr, MomAtrSource::D1Fallback)
        }
        Err(error) => return kernel(faults, error.to_string()),
    };
    let Some(atr_14) = daily_atr else {
        return Step::Wait;
    };
    if stop_atr.price_scale() != scale || atr_14.price_scale() != scale {
        return kernel(
            faults,
            format!(
                "the ATRs' scales {} / {} are not the M1 lane's {scale}",
                stop_atr.price_scale(),
                atr_14.price_scale()
            ),
        );
    }
    // The last completed minute: the lane's, else (the REST minutes alone) the session's.
    let last_price = match bars.latest_completed(instrument, Timeframe::M1) {
        Some(last) => last.bar.close(),
        None => match session.last() {
            Some(bar) => bar.close(),
            None => return Step::Wait,
        },
    };
    let anchor = MomentumAnchor {
        entry_kind: match trigger.kind {
            MomEntryKind::OrbHigh => MomEntry::OrbHigh,
            MomEntryKind::VwapReclaim => MomEntry::VwapReclaim,
        },
        entry: trigger.entry,
        stop_kind: match stop.kind {
            MomStopKind::M3SwingLow => MomStop::M3SwingLow,
            MomStopKind::VwapBuffer => MomStop::VwapBuffer,
        },
        invalidation: stop.invalidation,
        stop_atr,
        atr_source,
        observed_at_ns: trigger.completed_ns,
        session_close_ns: close_ns,
    };
    let inputs = V2Inputs {
        market,
        last_price,
        atr_14,
        // FIX-1025 H1: `PB-MOM` keeps its anchor's stop — no weekly bound to read.
        atr_w1: None,
        source: V2Source::Momentum(anchor),
        levels: LevelInput::Absent,
    };
    match setup_scenario_v2(package.ir, record, &inputs, calendar) {
        Ok(scenario) if scenario.scenario.facts.expiry_at_ns <= now => ended("FIRED_AT_THE_CLOSE"),
        Ok(scenario) => {
            let mut note = scenario_note(record, market, &scenario);
            if prefixed {
                note.detail.push_str(" m1_prefix=REST");
            }
            Step::AttachNoted(scenario.scenario.facts, note)
        }
        Err(refusal) => Step::Close(
            CandidateTerminalReason::StructureLost,
            refusal.code().to_string(),
        ),
    }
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
    // Family v0 knows the two breakout detectors only: setup packages carry
    // no eligible Family and take no part (STR-31 §2-1).
    let mut primaries: Vec<Timeframe> = Vec::with_capacity(packages.len());
    for package in packages
        .iter()
        .filter(|package| package.rule.kind() == DiscoveryKind::Breakout)
    {
        let primary = package.ir.discovery.primary_tf;
        if !primaries.contains(&primary) {
            primaries.push(primary);
        }
    }
    if primaries.is_empty() {
        return;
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

    /// SB-65 (a, lead 46): a US name the socket took up mid-session — its lane
    /// begins after the open — takes the REST minutes before it: the session
    /// starts at the open, prefixed, its VWAP not read, and the opening-range
    /// breakout fires on it while a VWAP reclaim is held `MOM_VWAP_DEGRADED`.
    /// A lane from the open, or REST minutes that miss the open, stand as they
    /// are.
    #[test]
    fn a_us_lane_not_from_the_open_takes_the_rest_minutes_before_it() {
        let open = 1_000 * M1_NS;
        let close = open + 390 * M1_NS;
        let price = |raw: i64| Fixed::new(raw * 10_000, 4).expect("price");
        let bar = |minute: i64, low: i64, high: i64, last: i64| {
            Bar::new(
                open + minute * M1_NS,
                price(last),
                price(high),
                price(low),
                price(last),
                100,
            )
            .expect("bar")
        };
        // REST from the open; the socket's lane from minute 6.
        let rest = [
            bar(0, 100, 110, 108),
            bar(1, 104, 109, 107),
            bar(2, 104, 109, 108),
            bar(3, 104, 109, 108),
            bar(4, 104, 109, 109),
            bar(5, 105, 109, 109),
        ];
        let lane = [bar(6, 108, 113, 112)];
        let now = open + 7 * M1_NS;
        let (session, vwap_use, prefixed) =
            momentum_session(MarketId::Us, &lane, Some(&rest), open, close, now);
        assert!(prefixed);
        assert_eq!(vwap_use, VwapUse::Degraded);
        assert_eq!(session.len(), 7);
        assert_eq!(session[0].ts_ns(), open);
        let MomDecision::Fired(trigger) =
            first_trigger_with(&session, open, open + 2 * M1_NS, vwap_use).expect("decision")
        else {
            panic!("the breakout fires on the stitched session");
        };
        assert_eq!(trigger.kind, MomEntryKind::OrbHigh);

        // A dip and a reclaim: held, the VWAP is not read.
        let dip = [bar(0, 100, 110, 108), bar(1, 99, 106, 100)];
        let reclaim = [bar(2, 100, 107, 106)];
        let (session, vwap_use, prefixed) = momentum_session(
            MarketId::Us,
            &reclaim,
            Some(&dip),
            open,
            close,
            open + 3 * M1_NS,
        );
        assert!(prefixed);
        assert_eq!(
            first_trigger_with(&session, open, open, vwap_use).expect("decision"),
            MomDecision::Unknown(stock_data::intraday_momentum::MomUnknown::VwapDegraded)
        );

        // As they are: a lane from the open, REST that misses the open.
        let kept = |market, lane: &[Bar], rest: &[Bar]| {
            momentum_session(market, lane, Some(rest), open, close, now).2
        };
        assert!(!kept(MarketId::Us, &rest, &rest));
        assert!(!kept(MarketId::Us, &lane, &rest[1..]));
        // A REST minute not complete by the decision is not taken.
        let (session, _, prefixed) = momentum_session(
            MarketId::Us,
            &[],
            Some(&rest),
            open,
            close,
            open + 3 * M1_NS,
        );
        assert!(prefixed);
        assert_eq!(session.len(), 3, "minutes 0..=2 are complete at minute 3");
    }

    /// KR since 11-03: a name the socket carries from mid-session, or not at
    /// all, takes the REST minutes from the open — the KRX tape on both sides,
    /// so its VWAP is read and a reclaim fires as on a lane from the open.
    #[test]
    fn a_kr_name_without_a_lane_from_the_open_reads_the_rest_minutes() {
        let open = 1_000 * M1_NS;
        let close = open + 390 * M1_NS;
        let price = |raw: i64| Fixed::new(raw, 0).expect("price");
        let bar = |minute: i64, low: i64, high: i64, last: i64| {
            Bar::new(
                open + minute * M1_NS,
                price(last),
                price(high),
                price(low),
                price(last),
                100,
            )
            .expect("bar")
        };
        let rest = [
            bar(0, 100, 110, 108),
            bar(1, 104, 109, 107),
            bar(2, 104, 109, 108),
            bar(3, 104, 109, 108),
            bar(4, 104, 109, 109),
            bar(5, 105, 109, 109),
        ];
        let now = open + 7 * M1_NS;
        // No lane at all: the REST minutes alone, the VWAP read.
        let (session, vwap_use, prefixed) =
            momentum_session(MarketId::Kr, &[], Some(&rest), open, close, now);
        assert!(prefixed);
        assert_eq!(vwap_use, VwapUse::Read);
        assert_eq!(session.len(), 6);
        assert_eq!(session[0].ts_ns(), open);
        // A lane from minute 6: prefixed, the VWAP read.
        let lane = [bar(6, 108, 113, 112)];
        let (session, vwap_use, prefixed) =
            momentum_session(MarketId::Kr, &lane, Some(&rest), open, close, now);
        assert!(prefixed);
        assert_eq!(vwap_use, VwapUse::Read);
        assert_eq!(session.len(), 7);
        // The dip and the reclaim the US session holds `MOM_VWAP_DEGRADED`: fired.
        let dip = [
            bar(0, 100, 110, 108),
            bar(1, 99, 106, 100),
            bar(2, 100, 107, 106),
        ];
        let (session, vwap_use, _) =
            momentum_session(MarketId::Kr, &[], Some(&dip), open, close, open + 3 * M1_NS);
        let decision = first_trigger_with(&session, open, open, vwap_use).expect("decision");
        assert!(
            matches!(decision, MomDecision::Fired(ref trigger) if trigger.kind == MomEntryKind::VwapReclaim),
            "{decision:?}"
        );
    }

    /// 정민님 2026-11-03: a catalyst title seeds; a correction, a cancellation, a subsidiary's
    /// matter, a rights issue riding a bonus issue or an adverse filing never does.
    #[test]
    fn a_catalyst_title_seeds_and_an_adverse_or_corrected_one_does_not() {
        for title in [
            "단일판매ㆍ공급계약체결",
            "연결재무제표기준영업(잠정)실적(공정공시)",
            "자기주식취득결정",
            "투자판단관련주요경영사항(임상시험계획승인)",
            "무상증자결정",
        ] {
            assert!(catalyst_title(title), "{title}");
        }
        for title in [
            "[기재정정]단일판매ㆍ공급계약체결",
            "단일판매ㆍ공급계약해지",
            "단일판매ㆍ공급계약체결(자회사의 주요경영사항)",
            "유무상증자결정",
            "유상증자결정",
            "전환사채권발행결정",
            "주식등의대량보유상황보고서(일반)",
        ] {
            assert!(!catalyst_title(title), "{title}");
        }
    }

    /// Each KRX name seeds once, at its earliest catalyst filing; a US ticker and a filing
    /// that is no catalyst seed nothing.
    #[test]
    fn a_name_seeds_once_at_its_earliest_catalyst() {
        let filing = |id: &str, title: &str, at: i64| stock_strategy::disclosure::PolledFiling {
            date: date("2026-09-07"),
            filing: id.to_owned(),
            title: title.to_owned(),
            available_at_ns: at,
        };
        let filings = vec![
            (
                "005930".to_owned(),
                filing("2", "단일판매ㆍ공급계약체결", 20),
            ),
            ("005930".to_owned(), filing("1", "자기주식취득결정", 10)),
            ("000660".to_owned(), filing("3", "유상증자결정", 5)),
            ("AAPL".to_owned(), filing("4", "단일판매ㆍ공급계약체결", 1)),
            (
                "035720".to_owned(),
                filing("5", "연결재무제표기준영업(잠정)실적(공정공시)", 15),
            ),
        ];
        let seeds = catalyst_seeds(&filings);
        let got: Vec<(&str, &str, i64)> = seeds
            .iter()
            .map(|seed| {
                (
                    seed.instrument.as_str(),
                    seed.filing.as_str(),
                    seed.available_at_ns,
                )
            })
            .collect();
        assert_eq!(got, [("005930", "1", 10), ("035720", "5", 15)]);
        assert!(seeds.iter().all(|seed| seed.market == MarketId::Kr));
    }

    /// The seed window: from the previous open session's close, on an open day until its
    /// session completes; none after that, none on a closed day.
    #[test]
    fn the_seed_window_opens_at_the_previous_close_until_todays_completes() {
        use chrono::TimeZone;
        let calendar = september();
        let at = |day: &str, hour: u32, minute: u32| {
            market_tz(MarketId::Kr)
                .from_local_datetime(&date(day).and_hms_opt(hour, minute, 0).expect("time"))
                .single()
                .expect("kst")
                .timestamp_nanos_opt()
                .expect("ns")
        };
        let friday = session_bounds(&calendar, MarketId::Kr, date("2026-09-04"))
            .expect("bounds")
            .1;
        assert_eq!(
            seed_since(&calendar, MarketId::Kr, at("2026-09-07", 8, 0)),
            Some(friday)
        );
        assert_eq!(
            seed_since(&calendar, MarketId::Kr, at("2026-09-07", 13, 0)),
            Some(friday)
        );
        assert_eq!(
            seed_since(&calendar, MarketId::Kr, at("2026-09-07", 18, 0)),
            None
        );
        assert_eq!(
            seed_since(&calendar, MarketId::Kr, at("2026-09-05", 10, 0)),
            None
        );
    }
}
