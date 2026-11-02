//! Candidate → Scenario → Entry lifecycle kernel (`plan/impl/IMP-40-LIFECYCLE.md`
//! §1 `CandidateRegistry` · `ScenarioFactory` · `EntryEvaluator`, §4, §5).
//!
//! Five pieces, each pure: no clock, no I/O, no `f64` price or quantity (an
//! ATR multiple is a statistic, [`swing_v1`]), only `BTreeMap` / `Vec`
//! collections, and every instant is an argument.
//!
//! | piece | owns | refuses |
//! |---|---|---|
//! | [`CandidateRegistry`] | candidate identity and epochs, `DISCOVERED → OBSERVING → SCENARIO_READY → CLOSED`, the instants of those moves, the entry state and its moves after the trigger (`TRIGGERED → ORDER_PENDING → ACTIVE`, each release back to `WATCH`) with the order intent, the host's decision mark and why_not marker, the wire snapshot | a second open candidate for one identity, a signal older than the identity's last close, any mutation of a `CLOSED` record (revive), a skipped or backward transition, an instant before the record's floor, an expired or duplicate scenario, an order on an expired scenario or under a second intent |
//! | [`swing_v1`] | the coordinate labels of `SWING_SCENARIO_FACTORY_V1@1.0.0` read into [`ScenarioFacts`] (entry `trigger_level`, stop `base_low`, expiry `queue_ttl_5_trading_days`), chosen by the IR's scenario policy pin ([`ScenarioFactory::of`]) | another pin, a label without a rule, a calendar of another market, a stale breakout, an entry beyond reach, a degenerate entry or stop, an unknown calendar day ([`FactoryRefusal`]) |
//! | [`swing_v2`] | `SWING_SCENARIO_FACTORY_V2@1.0.0` (`STRATEGY.md` §4-1): the same entry, the invalidation line `X` (the base zone's low) as the structure floor and the hard stop `H = X − cushion` as the stop; [`swing_scenario`] picks V1 or V2 by the pin | as V1, plus no base zone below the entry (`NO_INVALIDATION_STRUCTURE`) and a package without `hard_stop_cushion_atr` |
//! | [`setup_scenario`] | `SETUP_SCENARIO_FACTORY_V1@1.0.0` (`plan/impl/STR-31-setups.md` §3): a setup candidate's own pair — `E` on the tick grid by its timing, `X` below it as the structure floor, `H = X − cushion` as the stop | a pair that is not the candidate's (`SETUP_NOT_LIVE`), `X` not under `E` (`NO_INVALIDATION_STRUCTURE`), and V2's gates; `E − H` over the package's cap is recorded (`SwingProvenance::stop_over_cap`, 2026-11-03), not refused |
//! | [`on_candidate_ready`] | revision [`FIRST_SCENARIO_REVISION`] of a candidate's [`ScenarioEnvelope`](stock_domain::scenario::ScenarioEnvelope), from the package IR and the coordinate facts | a coordinate the IR declares and the facts lack, a coordinate the IR does not declare, a package or horizon that is not the candidate's, a long geometry that is not `stop < entry < target` |
//! | [`classify_family_v0`] | an instrument's Family under [`FAMILY_CLASSIFIER_V0`]: `F02_BREAKOUT_CONTINUATION` or `UNRESOLVED` | a price rescale that leaves `i64` |
//!
//! What the kernel does **not** decide: the Entry FSM's step — a `WATCH` or
//! `ARMED` candidate on a scan is the entry machine's (`strategies/judge/entry.toml`
//! in `stock-judge`, over [`crate::eval::evaluate_entry`]'s verdicts), and the
//! registry records the move it decided ([`CandidateRegistry::apply_entry_move`]);
//! nor the discovery predicate. Discovery
//! signals are inputs until a producer exists, and the factory's market facts
//! (the breakout detection, the support zone, a setup candidate's pair, the
//! ATR) are the host's to read from its views. The mapping of the scan's decisions onto the `IMP-70` §15
//! why_not codes is the host's (`stock-host` `composition::scan`): the codes
//! belong to `stock-runtime`, which this crate does not depend on, so the
//! registry stores the host's code and decision digest as opaque text and
//! never interprets them.
//!
//! # Errors
//!
//! [`LifecycleError::code`] is stable:
//!
//! | code | raised by |
//! |---|---|
//! | `INVALID_SIGNAL` | [`DiscoverySignal::new`] |
//! | `ALREADY_OPEN` | [`CandidateRegistry::discover`] while the identity has an open candidate |
//! | `SIGNAL_PREDATES_CLOSE` | [`CandidateRegistry::discover`] with a signal knowable no later than the identity's last close |
//! | `EPOCH_EXHAUSTED` | [`CandidateRegistry::discover`] past `u32::MAX` epochs |
//! | `UNKNOWN_CANDIDATE` | every registry mutation of an id it does not hold |
//! | `CANDIDATE_CLOSED` | every mutation of a `CLOSED` record |
//! | `ILLEGAL_TRANSITION` | a candidate move `CandidateState::transition` refuses |
//! | `TRANSITION_NEEDS_INPUT` | [`CandidateRegistry::advance`] to `SCENARIO_READY` (needs a scenario) or `CLOSED` (needs a reason) |
//! | `SCENARIO_MISMATCH` | [`CandidateRegistry::attach_scenario`] with another candidate's or another horizon's envelope; [`CandidateRegistry::revise_scenario`] with another candidate's, horizon's or scenario's envelope, or a revision that is not the current one + 1 |
//! | `SCENARIO_REVISION_REFUSED` | [`CandidateRegistry::revise_scenario`] of a candidate that is not `SCENARIO_READY` with an entry at `WATCH` or `ARMED` |
//! | `DUPLICATE_SCENARIO_ID` | [`CandidateRegistry::attach_scenario`] with a scenario id another open candidate holds |
//! | `ALREADY_EXPIRED` | [`CandidateRegistry::attach_scenario`], [`CandidateRegistry::revise_scenario`] or [`CandidateRegistry::mark_ordered`] at or after the scenario's expiry |
//! | `NO_ENTRY` | an entry move, decision or why_not marker on a record without an entry state |
//! | `ENTRY_STATE_MISMATCH` | an entry move from any state but the record's ([`CandidateRegistry::apply_entry_move`]) or its own (`TRIGGERED` for [`CandidateRegistry::mark_ordered`] and [`CandidateRegistry::release_trigger`], `ORDER_PENDING` for [`CandidateRegistry::mark_active`] and [`CandidateRegistry::release_order`]) |
//! | `ILLEGAL_ENTRY_TRANSITION` | an entry move `EntryState::transition` refuses |
//! | `NOT_STEPPABLE` | [`CandidateRegistry::apply_entry_move`] from `TRIGGERED`, `ORDER_PENDING` or `ACTIVE` — those move by capital's and execution's methods only |
//! | `INSTANT_REGRESSION` | an instant before the record's floor ([`CandidateRecord::floor_ns`]) |
//! | `BLANK_WHY_NOT` | [`CandidateRegistry::note_why_not`] with a blank code; a release ([`CandidateRegistry::release_trigger`], [`CandidateRegistry::release_order`]) with a blank reason |
//! | `BLANK_INTENT` | [`CandidateRegistry::mark_ordered`] with a blank intent id |
//! | `INTENT_CONFLICT` | [`CandidateRegistry::mark_ordered`] on a record already ordered under another intent |
//! | `DUPLICATE_INTENT` | [`CandidateRegistry::mark_ordered`] with an intent another candidate holds |
//! | `BLANK_DECISION_READ` | [`CandidateRegistry::note_decision`] with a blank read |
//! | `DECISION_CONFLICT` | [`CandidateRegistry::note_decision`] with another read at the recorded decision instant |
//! | `REVISION_EXHAUSTED` | a record revision past `u32::MAX` |
//! | `INVALID_RECORD` | [`CandidateRegistry::restore`] of a record whose fields contradict its state or its identity |
//! | `DUPLICATE_RECORD` | [`CandidateRegistry::restore`] of one id twice |
//! | `DOMAIN_REFUSED` | a `stock-domain` constructor (`CandidateId::new`, …) |

mod candidate;
mod factory;
mod family;
mod scenario;

use stock_domain::candidate::CandidateState;
use stock_domain::entry::EntryState;
use stock_domain::error::DomainError;
use thiserror::Error;

pub use candidate::{
    CandidateRecord, CandidateRecordWire, CandidateRegistry, CandidateTerminalWire,
    CandidateTransition, DecisionMark, DiscoverySignal, EntryMove, FIRST_EPOCH, OrderMark,
    ScenarioRef,
};
pub use factory::v2::{
    BREAKOUT_STOP_WIDTH_CAP_PPM, BRK_PB_BAND_ATR_PPM, BandState, FallbackReason, LegPlan,
    LevelBand, LevelInput, MomAtrSource, MomEntry, MomStop, MomentumAnchor,
    PRE_BREAKOUT_OFFSET_ATR_PPM, PlaybookScenario, STOP_MAX_WEEKLY_ATR_PPM,
    STOP_MIN_DISTANCE_ATR_PPM, STRONG_SUPPORT_MIN_STRENGTH_MILLI, SetupStage, V2Inputs, V2Source,
    X_MIN_ROOM_ATR_PPM, XSource, next_support_v2, pick_legs, setup_scenario_v2,
    setup_scenario_v2_at, weekly_stop_rule,
};
pub use factory::{
    BASE_LOW, BASE_MAX_ATR, BreakoutDetection, FactoryRefusal, FloorSource, INVALIDATION_HARD_STOP,
    MIN_STOP_ATR, QUEUE_TTL_5_TRADING_DAYS, QUEUE_TTL_TRADING_DAYS, REACH_ATR_PER_SESSION,
    REACH_MAX_PERCENT_OF_PRICE, SETUP_ENTRY_LINE, STALE_BREAKOUT_PERCENT, STOP_BUFFER_ATR,
    ScenarioFactory, SetupInputs, SupportZone, SwingInputs, SwingProvenance, SwingScenario,
    TRIGGER_LEVEL, entry_unreachable, scenario_id, setup_scenario, setup_scenario_at,
    swing_scenario, swing_scenario_at, swing_v1, swing_v1_at, swing_v2, swing_v2_at, trigger_level,
};
pub use family::{FAMILY_CLASSIFIER_V0, classify_family_v0};
pub use scenario::{
    FIRST_SCENARIO_REVISION, ScenarioFacts, ScenarioRefusal, on_candidate_ready,
    on_candidate_revised,
};

/// Every refusal of the lifecycle kernel (codes in the module doc).
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum LifecycleError {
    /// A discovery signal field breaks the candidate identity contract.
    #[error("invalid discovery signal: {field} {reason}")]
    InvalidSignal {
        field: &'static str,
        reason: &'static str,
    },
    /// The identity already has an open candidate; a new epoch waits for it
    /// to close.
    #[error("candidate {candidate_id} is still open for this identity")]
    AlreadyOpen { candidate_id: String },
    /// The signal was knowable no later than the identity's last close: the
    /// old hit delivered again, not a new cycle.
    #[error("signal at {signal_at_ns} is not after {identity}'s last close at {closed_at_ns}")]
    SignalPredatesClose {
        identity: String,
        signal_at_ns: i64,
        closed_at_ns: i64,
    },
    /// No further discovery epoch fits `u32`.
    #[error("discovery epochs of {identity} are exhausted")]
    EpochExhausted { identity: String },
    /// No record carries this id.
    #[error("unknown candidate {candidate_id}")]
    UnknownCandidate { candidate_id: String },
    /// The record is `CLOSED`; re-opening it is the revive `STRATEGY.md` §3-5
    /// forbids, so nothing about it changes any more.
    #[error("candidate {candidate_id} is CLOSED and is never revived")]
    CandidateClosed { candidate_id: String },
    /// `CandidateState::transition` refused the move.
    #[error("candidate {candidate_id}: {from} -> {to} is not a candidate transition")]
    IllegalTransition {
        candidate_id: String,
        from: CandidateState,
        to: CandidateState,
    },
    /// The target state carries data a bare `advance` does not have.
    #[error("candidate {candidate_id}: {to} needs {needs}")]
    TransitionNeedsInput {
        candidate_id: String,
        to: CandidateState,
        needs: &'static str,
    },
    /// The envelope does not belong to this candidate.
    #[error("candidate {candidate_id}: {reason}")]
    ScenarioMismatch {
        candidate_id: String,
        reason: &'static str,
    },
    /// A revision of a candidate whose entry is not `WATCH` or `ARMED`
    /// ([`CandidateRegistry::revise_scenario`]).
    #[error("candidate {candidate_id}: scenario revision refused: {reason}")]
    ScenarioRevisionRefused {
        candidate_id: String,
        reason: &'static str,
    },
    /// Another open candidate holds this scenario id.
    #[error("scenario {scenario_id} is held by open candidate {holder}")]
    DuplicateScenarioId { scenario_id: String, holder: String },
    /// The scenario would be attached at or after its own expiry.
    #[error("candidate {candidate_id}: scenario expires at {expiry_at_ns}, attached at {at_ns}")]
    AlreadyExpired {
        candidate_id: String,
        expiry_at_ns: i64,
        at_ns: i64,
    },
    /// Entry state exists only from `SCENARIO_READY` on.
    #[error("candidate {candidate_id} has no entry state")]
    NoEntry { candidate_id: String },
    /// The move starts at another entry state than the record holds.
    #[error("candidate {candidate_id}: the move starts at {move_from}, the record is at {current}")]
    EntryStateMismatch {
        candidate_id: String,
        current: EntryState,
        move_from: EntryState,
    },
    /// `EntryState::transition` refused the move.
    #[error("{from} -> {to} is not an entry transition")]
    IllegalEntryTransition { from: EntryState, to: EntryState },
    /// The scan moves `WATCH` and `ARMED` only; the later states belong to
    /// capital, execution and position management.
    #[error("entry state {0} is not moved by the scan")]
    NotSteppable(EntryState),
    /// An instant before the record's floor.
    #[error("candidate {candidate_id}: instant {at_ns} precedes {floor_ns}")]
    InstantRegression {
        candidate_id: String,
        at_ns: i64,
        floor_ns: i64,
    },
    /// A why_not marker must name a code.
    #[error("candidate {candidate_id}: a why_not code must not be blank")]
    BlankWhyNot { candidate_id: String },
    /// A decision mark must name what it read.
    #[error("candidate {candidate_id}: a decision read must not be blank")]
    BlankDecisionRead { candidate_id: String },
    /// One instant has one decision: another read at the recorded instant.
    #[error("candidate {candidate_id}: another decision at {at_ns}")]
    DecisionConflict { candidate_id: String, at_ns: i64 },
    /// The record revision counter would leave `u32`.
    #[error("candidate {candidate_id}: revision counter exhausted")]
    RevisionExhausted { candidate_id: String },
    /// An order intent must be named.
    #[error("candidate {candidate_id}: an order intent id must not be blank")]
    BlankIntent { candidate_id: String },
    /// The record is ordered under another intent; one entry has one order.
    #[error("candidate {candidate_id} is ordered under {held}, not {offered}")]
    IntentConflict {
        candidate_id: String,
        held: String,
        offered: String,
    },
    /// Another candidate holds this order intent; one intent has one entry.
    #[error("order intent {intent_id} is held by candidate {holder}")]
    DuplicateIntent { intent_id: String, holder: String },
    /// A restored record whose fields contradict its state or identity.
    #[error("record {candidate_id}: {reason}")]
    InvalidRecord {
        candidate_id: String,
        reason: &'static str,
    },
    /// A restore listed one id twice.
    #[error("record {candidate_id} appears twice")]
    DuplicateRecord { candidate_id: String },
    /// A `stock-domain` constructor refused.
    #[error(transparent)]
    Domain(#[from] DomainError),
}

impl LifecycleError {
    /// Stable diagnostic code, one per variant.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::InvalidSignal { .. } => "INVALID_SIGNAL",
            Self::AlreadyOpen { .. } => "ALREADY_OPEN",
            Self::SignalPredatesClose { .. } => "SIGNAL_PREDATES_CLOSE",
            Self::EpochExhausted { .. } => "EPOCH_EXHAUSTED",
            Self::UnknownCandidate { .. } => "UNKNOWN_CANDIDATE",
            Self::CandidateClosed { .. } => "CANDIDATE_CLOSED",
            Self::IllegalTransition { .. } => "ILLEGAL_TRANSITION",
            Self::TransitionNeedsInput { .. } => "TRANSITION_NEEDS_INPUT",
            Self::ScenarioMismatch { .. } => "SCENARIO_MISMATCH",
            Self::ScenarioRevisionRefused { .. } => "SCENARIO_REVISION_REFUSED",
            Self::DuplicateScenarioId { .. } => "DUPLICATE_SCENARIO_ID",
            Self::AlreadyExpired { .. } => "ALREADY_EXPIRED",
            Self::NoEntry { .. } => "NO_ENTRY",
            Self::EntryStateMismatch { .. } => "ENTRY_STATE_MISMATCH",
            Self::IllegalEntryTransition { .. } => "ILLEGAL_ENTRY_TRANSITION",
            Self::NotSteppable(_) => "NOT_STEPPABLE",
            Self::InstantRegression { .. } => "INSTANT_REGRESSION",
            Self::BlankWhyNot { .. } => "BLANK_WHY_NOT",
            Self::BlankDecisionRead { .. } => "BLANK_DECISION_READ",
            Self::DecisionConflict { .. } => "DECISION_CONFLICT",
            Self::RevisionExhausted { .. } => "REVISION_EXHAUSTED",
            Self::BlankIntent { .. } => "BLANK_INTENT",
            Self::IntentConflict { .. } => "INTENT_CONFLICT",
            Self::DuplicateIntent { .. } => "DUPLICATE_INTENT",
            Self::InvalidRecord { .. } => "INVALID_RECORD",
            Self::DuplicateRecord { .. } => "DUPLICATE_RECORD",
            Self::Domain(_) => "DOMAIN_REFUSED",
        }
    }
}
