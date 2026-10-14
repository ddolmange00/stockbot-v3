//! Candidate / scenario / entry scan (Shadow runner S-4a): the lifecycle
//! kernel (`stock_strategy::lifecycle`) assembled over common truth.
//!
//! The kernel owns every transition; this module decides only what the kernel
//! cannot: which packages run, which gates and input slots a view feeds, and
//! how a result becomes an `IMP-70` §15 no-trade row, an entry intent, a
//! closed candidate or a decision-tape link. Discovery signals
//! ([`ScanRuntime::on_signal`]), scenario coordinates
//! ([`ScanRuntime::on_scenario_facts`]) and the Family of an instrument
//! ([`ScanRuntime::on_family`]) are injected: their producers — the discovery
//! rule a package pins, the coordinate-label interpreter, the Family
//! classifier — are not part of this module (`super::discovery` runs them);
//! `on_family` is the classifier's hook.
//!
//! # Packages
//!
//! [`ScanRuntime::new`] loads every member of an [`ActiveSet`]:
//!
//! | member | discovery signal | open candidates |
//! |---|---|---|
//! | `ACTIVE`, guards ready | a new candidate | stepped |
//! | `NO_NEW` | nothing (empty output) | idle: no observation, no scenario, no step — TTL only |
//! | `RETIRED` | nothing (empty output) | idle, TTL only |
//! | `NOT_READY` (guards do not compile, a guard binds an undeclared capability) | `PackageNotReady` | idle, TTL only |
//! | identity broken (the IR is not the member it is filed under, the member's package id is not the verified hash, the no-trade pin is refused) | `PackageNotReady` | refused by [`ScanRuntime::restore`] |
//!
//! `NO_NEW` = loaded, no discovery, no stepping, TTL only. A package that does
//! not step also refuses a scenario for its candidates (`PACKAGE_IDLE`).
//!
//! # One view
//!
//! [`ScanRuntime::on_view`] takes a drained [`TruthView`], the [`BarStore`]
//! that has observed every view of the batch, the caller's engine delivery
//! sequence and the decision instant `at`, whose `decision_at_ns` must be the
//! view's. It touches the open candidates of `view.instrument` only — package
//! by package in strategy-id order, each package's candidates in id order.
//! [`ScanRuntime::on_views`] takes a drained batch of one instant and decides
//! each instrument on its **last** view (highest `delivery_seq`), which carries
//! every fact of the batch, and plans every instrument before applying any.
//!
//! Per candidate, in this order:
//!
//! 1. an instant before the candidate's floor (creation, observation,
//!    readiness, last step, last decision) is skipped — nothing is decidable
//!    before it;
//! 2. `DISCOVERED` → `OBSERVING` (stepping packages only); `OBSERVING` waits
//!    for its scenario; `ORDER_PENDING` / `ACTIVE` belong to capital,
//!    execution and position management ("After the trigger");
//! 3. a candidate already decided at this instant: the same decision mark
//!    ("Rows and evidence") is a no-op, another one is `VIEW_SUPERSEDED` —
//!    the whole view is refused rather than a second decision taken or the
//!    new view silently dropped;
//! 4. TTL — `at` ≥ scenario expiry for `WATCH`, `ARMED` and `TRIGGERED` (an
//!    intent that is not yet an order is unfilled): `EXPIRED` and closed. It
//!    applies to every package, stepping or not;
//! 5. `TRIGGERED` and non-stepping packages stop here;
//! 6. required capability readiness (`CapabilityGate::evaluate_aged` over the
//!    package's whole data contract — quality, session-time staleness,
//!    warmup; "Readiness"): anything blocked is `DATA_NOT_READY` without a
//!    step; optional capabilities never block;
//! 7. one entry step on the guard inputs — two when the first one arms;
//! 8. Family eligibility, only before a step that would arm or trigger.
//!
//! # Readiness
//!
//! Every declared capability (required ∪ optional) is judged once per
//! package and view (`WAVE4_CONTRACT` C11, C12):
//!
//! * **warmup** — an `OHLCV.<TF>` requirement is warm when the bar store holds
//!   `warmup_bars` completed bars of the instrument's lane, backfilled history
//!   included (`BarStore::completed_len`). Every other capability is
//!   producer-derived — its producer publishes nothing before its own warmup
//!   is met — so it is warm exactly when the view carries its fact, whatever
//!   `warmup_bars` says.
//! * **age** — session time: the regular-session time the market calendar
//!   (the bar store's, `BarStore::calendar`) counts from the capability's
//!   `observed_at_ns` to the decision instant
//!   (`stock_data::intraday::session_elapsed_ns`, early closes honoured), so a
//!   night, a weekend or a holiday ages nothing and `max_staleness_ms` is read
//!   in session time. The package's trigger lane (`OHLCV.<entry.trigger_tf>`,
//!   the lane its guards read) when it is intraday, and `SESSION.ACTIVITY`,
//!   never carry across a session open (C12 amendment, narrowed 2026-09-25):
//!   once a regular session has opened after their instant they have no age
//!   until they have an instant in the new session, and a `SESSION.ACTIVITY`
//!   fact has one only while its `session_start_ns` value (scale 0) is the
//!   regular open of the decision instant's local date. Every other lane — an
//!   intraday primary or context lane included — and daily and slower facts
//!   take the plain session-time age, so the only morning wait is the trigger
//!   lane's first bar. No calendar for the market, a day the calendar does
//!   not know, or an instant after the decision instant: no age.
//! * **quality** — the view's quality, worsened: `STALE` past
//!   `max_staleness_ms` or from before the decision's session, `MISSING`
//!   without an age.
//!
//! The gate reads the same judgement — a requirement is available when its
//! state is `HEALTHY`, warm, and aged within `max_staleness_ms` — so a slot, a
//! row's `data_quality` and the gate never disagree about staleness. Optional
//! capabilities never block, whatever `unknown_policy.on_optional_missing`
//! asks beyond that (`DEGRADE_GRADE`, `CONTINUE_WITHOUT`): their judgement is
//! a line of the decision mark like every declared capability's ("Rows and
//! evidence"), so a decision taken on a degraded optional input is told apart
//! from one that was not; scaling a grade down for it is capital's.
//!
//! # Guard inputs
//!
//! One [`EvalInput`] per candidate, one slot per identifier the package's
//! guards read (`Program::bindings`), by the identifier's source in
//! `registry::inputs`:
//!
//! | source | value | quality |
//! |---|---|---|
//! | bar field (`OHLCV.<trigger_tf>`) | the identifier's field of the latest completed bar in the [`BarStore`] (`open` `high` `low` `close` at the price scale, `volume` at scale 0, `turnover` at the price scale) — only when that bar is the view's own fact for the capability (same interval end and revision) and the lane holds the requirement's `warmup_bars` | the capability's judged quality, worsened by the bar's own quality |
//! | candidate-scoped (`OHLCV.<trigger_tf>`) | `BOOL`, the same latest completed bar against the candidate's own frozen trigger `T` (`scenario.coordinates().entry()`), by `stock_data::structure::breakout_geometry`: `level_respect` = `close >= T × 1.001`, `resistance_break` = `close >= T`, `trigger_level_break_intraday` = `touched && close < T × 0.995`, touched = a completed bar that began at or after the candidate's `ready_at_ns` has `high >= T` | as a bar field |
//! | T4 entry hold (`setup_hold`, STR-31 v1.15-b) | `BOOL`: [`hold_verdict`] acts (a ladder profile with `entry_hold = ON` governs the pair in the view's market) ∧ the session is held (`setup_entry::hold_pressure` over the session's completed trigger bars after ready ∧ the session's `SESSION.ACTIVITY` `tick_rvol` ≥ the package's `anticipatory_rvol_min`); every other pair, an undecided RVOL included, `FALSE` — never missing, so a C3 entry is never blocked by an unknown | as a bar field |
//! | setup pair (`OHLCV.<trigger_tf>`: `setup_arm` `setup_fire` `setup_needs_rvol` `setup_x_broken`) | `BOOL`, the pair's entry kernel (`stock_data::structure::setup_entry`, `plan/impl/STR-31-setups.md` §4) over the candidate's `E`/`X`/`H`, its `ready_at_ns`, the trigger lane's completed bars, the `D1` lane's and the calendar's session — "since ready" on the `M15` lane (with a `M1` trigger's bars after it) — see `setup_slot` | as a bar field; `setup_needs_rvol`, a constant of the pair, `HEALTHY` |
//! | any other | the view's fact datum keyed by the identifier (`values` → `NUMBER`, `codes` → `CODE`, `flags` → `BOOL`); for a capability exactly one identifier binds to (every `FEATURE.*`), the fact's datum when the fact carries exactly one | the capability's judged quality |
//!
//! * A slot without a value is `MISSING`, never `HEALTHY`: a missing fact or
//!   key, a bar the store does not hold, fewer completed bars than
//!   `warmup_bars`, an absent `turnover`. The guard VM makes every atom that
//!   reads such a slot undecidable.
//! * Before the touch `trigger_level_break_intraday` is `FALSE` with the bar's
//!   quality — waiting under the trigger is the setup, not its failure — never
//!   missing. It is missing only when nothing held touched and the lane no
//!   longer holds every bar since the candidate became ready (its oldest bar
//!   began after `ready_at_ns`): whether the trigger was touched is then
//!   unknown.
//! * A bar store that cannot answer the question at all — no capacity for the
//!   timeframe, a window beyond it, no market calendar for a calendar-bounded
//!   (`D1`, `W1`) timeframe — is a configuration fault, not missing data: the
//!   package is not ready for the view (`BAR_STORE_UNFIT`). Whether a
//!   timeframe can be held is the store's answer, asked per view; a package
//!   whose guard bars are `D1` loads like any other.
//! * A fact carries named `values` (`Fixed` → `NUMBER`), `codes` (text →
//!   `CODE`) and `flags` (`BOOL`), a name in one of them only, so a slot is
//!   found by name — `zone_hi` is the datum keyed `zone_hi`, typed by the map
//!   that holds it — never by position, and a multi-valued fact without the
//!   key supplies nothing. A guard that types an input differently from the
//!   datum it gets refuses at evaluation (`INPUT_TYPE_MISMATCH`, package not
//!   ready).
//!
//! # Results
//!
//! | result | output | candidate |
//! |---|---|---|
//! | TTL | `NoTrade` `EXPIRED`, `CandidateClosed` | `CLOSED` `HORIZON_EXPIRED` |
//! | a required capability blocked | `NoTrade` `DATA_NOT_READY` (condition `blocked required capabilities: <id>=<QUALITY>, …`) | unchanged |
//! | `Wait(DataNotReady)` | `NoTrade` `DATA_NOT_READY` (condition `undecidable inputs: <input>=<QUALITY>, …`) | entry unchanged |
//! | `Wait(NotTriggered)`, `Wait(Disarmed)` | `NoTrade` `ENTRY_NOT_TRIGGERED` (condition = the false guard) | entry per the kernel table |
//! | an arm or trigger, Family allowed | `Arm`: `Armed` (its tape link), and the same input is stepped again; `Trigger`: `EntryIntent` | `ARMED` / `TRIGGERED` |
//! | an arm or trigger, no Family fact and `UNRESOLVED` not eligible | `NoTrade` `DATA_NOT_READY` (condition `family=UNRESOLVED`) | unchanged |
//! | an arm or trigger, Family not eligible | `NoTrade` `FAMILY_MISMATCH` | unchanged |
//! | `Invalidate` | `NoTrade` `THESIS_INVALIDATED` (condition = the invalidation guard), `CandidateClosed` | `CLOSED` `THESIS_INVALIDATED` |
//!
//! Family eligibility follows `entry.eligible_families`: undeclared = no
//! check; declared = the instrument's latest injected Family knowable at the
//! decision instant must be in the list, and no Family at all counts as
//! `UNRESOLVED` (allowed only when the list names it, `STRATEGY.md` §3-5).
//!
//! No-trade rows are deduplicated per candidate on the why_not code: a row is
//! written when its code differs from the last one written for the candidate
//! (the registry's why_not marker), and at the close (`EXPIRED`,
//! `THESIS_INVALIDATED`). The same reason on consecutive views writes
//! nothing. A view that finds a package not ready marks its evaluated
//! candidates `PACKAGE_NOT_READY` (never a row), so the first row after
//! recovery is written again.
//!
//! # Rows and evidence
//!
//! Every row is `POLICY_COUNTERFACTUAL` with one reason, `decided_at` = `at`
//! and the pin `(strategy_id, package_hash, version)`. `data_quality`: the
//! worst quality of what blocked (gate), of the undecidable inputs (a
//! `NotSupplied` input or a `HEALTHY` slot without a value counts as
//! `MISSING`), `MISSING` for an absent Family, the worst slot quality for
//! `ENTRY_NOT_TRIGGERED` / `FAMILY_MISMATCH` / `THESIS_INVALIDATED`, and for
//! `EXPIRED` the worst required-capability quality of the view.
//!
//! What a decision read is its **read set**: the facts the view carries for
//! the package's declared capabilities (required ∪ optional), in capability
//! order, each by its fact id. The read set's digest is
//! `sha256("scan_read_set.v1\n" + "<len>:<fact id>\n"…)`; fact ids leave out
//! the ingest clock, so a replay or a re-delivered datum reproduces the same
//! digest. `evidence_refs` = `read_set:<digest>` then the fact ids;
//! `CandidateClosed` carries the same for an invalidation or a view-path
//! expiry. A timer expiry reads no view: its evidence is `timer:<at>` and
//! `scenario:<id>@<revision>`, its `data_quality` `MISSING`. A close requested
//! through [`ScanRuntime::close_candidate`] carries no evidence of the scan's
//! — the caller holds that provenance.
//!
//! A fact id is `fact:<route>:<instrument>:<occurred_at_ns>:<revision>:<sha256>`,
//! the digest framing every `NormalizedFact` field except the ingest clock —
//! the `same_datum` identity. `codes` and `flags` are framed after `values`,
//! one line per entry, so a fact that carries neither has the id it had
//! before either existed.
//!
//! A decided candidate records a **decision mark** for the instant (the
//! registry's `DecisionMark`): `sha256("scan_decision_mark.v1\n" +
//! "<len>:<line>\n"…)` over one line per declared capability — its fact id or
//! `-`, its judged quality at the instant ("Readiness"), and `warm` / `cold` —
//! plus, when the package declares `eligible_families`, the Family knowable at
//! the instant.
//! Like the fact ids it leaves the ingest clock out; unlike the read set it
//! covers every state the decision reads from the view, so two views of one
//! instant that would decide differently never share a mark.
//!
//! # Entry intents
//!
//! [`EntryIntentDraft`] carries the candidate, its scenario, the
//! [`PositionPin`], the [`DecisionStep`] prefix `market facts →
//! CANDIDATE_TRANSITION → SCENARIO_REVISION → ENTRY_PM_INTENT`, with the
//! capital and order links empty — the prefix `ExecutionPlan` accepts; capital
//! and execution append the rest — and the same three links as tape links
//! ("Tape links").
//!
//! | pin axis | value |
//! |---|---|
//! | `strategy_package_id`, `management_owner_strategy` | `strategy_id` (the no-trade pin rule; the netting owner rule) |
//! | `package_hash` | the verified package hash |
//! | `package_version` | `identity.version` |
//! | `scenario_id`, `scenario_revision` | the scenario's |
//! | `position_policy_version` | `position_policy.version` |
//! | `entry_decision_id` | `entry:<candidate_id>@<decision_at_ns>` |
//!
//! # Tape links
//!
//! A decision that arms or triggers is stamped on the decision tape
//! (`stock_runtime::tape`, rule `golden_decision_tape.v2`): an arm as the
//! link of [`ScanOutput::Armed`], a root of its own; a trigger as the draft's
//! three links, each the parent of the next. The scan returns links beside
//! its outputs and persists none. Read in output order, the links of one call
//! are in the order they were issued, each key after the one before, so a
//! runner records them as they come (`DecisionTape::push_link`).
//!
//! | link | item id | parent | `priority_class` |
//! |---|---|---|---|
//! | arm: `CANDIDATE_TRANSITION` | `entry-arm:<candidate_id>@<decision_at_ns>` | none | `CANDIDATE` → P4 |
//! | `CANDIDATE_TRANSITION` | `<candidate_id>@<decision_at_ns>` | none | `CANDIDATE` → P4 |
//! | `SCENARIO_REVISION` | `<scenario_id>@<revision>@<decision_at_ns>` | the candidate link | `SCENARIO` → P2 |
//! | `ENTRY_PM_INTENT` | `entry_decision_id` | the scenario link | `SCENARIO` → P2: an entry is judged against its scenario revision (`stock-runtime` `event.rs` table) |
//!
//! Every item id carries the decision instant, and a candidate is decided at
//! most once per instant, so an id is unique in a run although a candidate
//! may arm, disarm and arm again, or trigger again after a release ("After the
//! trigger"). `link_id` = `<KIND_CODE>:<item id>`
//! (`TapeLink::new`). A root's `market_fact_ids` are the read set's fact ids
//! (a decision that read none has no provenance and makes the package not
//! ready); the links under it name none, so the path carries the root's. The
//! draft's `DecisionStep` and its links are built from one set of items:
//! `assemble_paths(&draft.links)` is exactly `[draft.decision]`.
//!
//! Each link's `engine_delivery_seq` is the caller's `seq`, incremented before
//! use — an arm's before the trigger's on the same view: the P2 links after a
//! P4 one still sort later, because the sequence — not the class — carries
//! the order. A sequence past `u64::MAX` is refused (`SEQ_EXHAUSTED`), never
//! wrapped, and a supplied `seq` below the highest one the runtime has issued
//! is refused (`SEQ_REGRESSION`) before anything is decided; the high-water
//! mark travels in the snapshot. `source_seq` = `view.delivery_seq`,
//! `stable_id` = the item id, `semantic_fingerprint` =
//! `decision_semantic_fingerprint.v1(package ABI, read-set digest)` — one
//! decision, one fingerprint.
//!
//! # After the trigger
//!
//! From `TRIGGERED` on, the entry belongs to capital and execution, which move
//! it through the registry's four entry moves, passed through with the
//! kernel's refusal codes: [`ScanRuntime::mark_ordered`] (`TRIGGERED →
//! ORDER_PENDING` under the persisted order intent),
//! [`ScanRuntime::release_trigger`] (`TRIGGERED → WATCH` after a refusal),
//! [`ScanRuntime::mark_active`] (`ORDER_PENDING → ACTIVE` on the first fill)
//! and [`ScanRuntime::release_order`] (`ORDER_PENDING → WATCH` when the order
//! ended unfilled). The scan neither steps nor expires `ORDER_PENDING` and
//! `ACTIVE`: an order placed before the expiry may fill after it. A release
//! stores its reason as the why_not marker and leaves the entry at `WATCH`;
//! a later view on which the guards still hold arms and triggers again — a
//! new decision, with its own links and `entry_decision_id`.
//!
//! # Weakening (`STRATEGY.md` §4-1, `SWING_SCENARIO_FACTORY_V2` packages)
//!
//! Under the §4-1 invalidation model a breakout's fall back under its trigger
//! is not an invalidation (the package declares no `entry.invalidate`) but a
//! weakening: on the decision of a `WATCH`/`ARMED` candidate whose package
//! pins the X/H factory, when the view's own trigger-lane bar is the first one
//! since the touch whose close is under `T × 0.995`
//! (`breakout_geometry::trigger_level_break`, the old guard's own rule) — the
//! bar before it was not — the scan records `SCENARIO_WEAKENED`: a root
//! `CANDIDATE_TRANSITION` link `scenario-weakened:<candidate_id>@<decision_at_ns>`
//! ([`ScanOutput::Weakened`]) over the read set. The candidate, its entry
//! state and its scenario are unchanged; a later bar back over the trigger may
//! still arm and trigger it. A lane that no longer holds every bar since the
//! candidate became ready, and showed no touch, decides nothing.
//!
//! # Failure isolation
//!
//! A view is planned before anything changes. Expiries are planned first and
//! apply whatever else happens. A refusal while planning one package's
//! decisions — guards refusing to evaluate, a bar store unfit for the package,
//! a pin, row or step a constructor refuses — discards that package's
//! decisions for the view and answers `PackageNotReady`; the other packages
//! proceed. A caller error (an instant mismatch, a superseded view, a sequence
//! regression) or an exhausted sequence refuses the whole view with nothing
//! applied — for [`ScanRuntime::on_views`], the whole batch.
//!
//! # Time without a view
//!
//! [`ScanRuntime::on_timer`] expires every open candidate whose TTL has passed
//! across all instruments, with or without a view, and issues no sequence.
//! [`ScanRuntime::close_candidate`] closes one candidate for a reason its
//! caller (capital, execution, an operator) owns.
//!
//! # Restart
//!
//! [`ScanRuntime::snapshot`] is the registry's wire snapshot, the issued
//! sequence high-water mark and the latest Family per instrument
//! ([`ScanSnapshot`]); [`ScanRuntime::restore`] rebuilds the runtime over it.
//! An `ORDER_PENDING` or `ACTIVE` record keeps its order intent. Candidates
//! of a package that is loaded but does not step (`NO_NEW`, `RETIRED`,
//! `NOT_READY`) are kept, idle with TTL; an open candidate whose strategy is
//! absent from the active set, loaded at another version, or filed under a
//! broken identity is refused (`ORPHAN_CANDIDATE`).
//!
//! # Not decided here
//!
//! Regular-session gating of new risk is S-6 preflight's; the grade a
//! `DEGRADE_GRADE` package scales down on a degraded optional input is
//! capital's. The discovery rule, coordinate-label interpretation (with the
//! trading-day expiry) and the Family classifier behind `on_family` are
//! `super::discovery`'s.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

use chrono::Days;
use serde::{Deserialize, Serialize};
use stock_data::bar::Bar;
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::intraday::session_elapsed_ns;
use stock_data::resample::session_interval;
use stock_data::screen::setups::Timing;
use stock_data::structure::{breakout_geometry, playbook_entry, setup_entry};
use stock_domain::abi::SemanticAbiV1;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::candidate::{CandidateId, CandidateState, CandidateTerminalReason};
use stock_domain::entry::EntryState;
use stock_domain::error::DomainError;
use stock_domain::family::Family;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::scenario::{Horizon, ScenarioEnvelope};
use stock_domain::time::{OrderingKey, Pit4};
use stock_provider::orchestrator::health::worse_of;
use stock_runtime::RuntimeError;
use stock_runtime::config::digest;
use stock_runtime::event::{EventId, EventPayloadKind};
use stock_runtime::no_trade::{Counterfactual, NoTradeReason, NoTradeRecord, NoTradeRecordDraft};
use stock_runtime::tape::{DecisionStep, StepItem, StepKind, TapeLink};
use stock_runtime::trial::PackagePin;
use stock_strategy::eval::{
    EntryDecision, EntryPrograms, EvalContext, EvalInput, Guard, InputSlot, QualityOrMissing,
    UndecidableReason, Value, Verdict,
};
use stock_strategy::ir::{
    FamilyGate, NormalizedCapabilityRequirement, NormalizedStrategyIr, RuntimeState,
};
use stock_strategy::lifecycle::{
    CandidateRecord, CandidateRecordWire, CandidateRegistry, CandidateTransition, DiscoverySignal,
    EntryAction, EntryMove, EntryStep, LifecycleError, ScenarioFactory, ScenarioFacts,
    ScenarioRefusal, WaitReason, on_candidate_ready, on_candidate_revised, step_entry,
};
use stock_strategy::playbook::Playbook;
use stock_strategy::policy_params::{EntryHold, PositionPolicyParams};
use stock_strategy::registry::capability::{
    CapabilityGate, CapabilityId, CapabilityRegistry, FEATURE_FAMILY, RuntimeCapability,
};
use stock_strategy::registry::inputs::{self, BINDINGS, InputSource};
use stock_strategy::registry::policy::DiscoveryRule;
use stock_strategy::registry::store::{ActiveMember, ActiveSet};
use stock_stream::facts::NormalizedFact;

use super::{BarStore, BarsUnavailable, CompletedBar, TruthView, bar_timeframe, interval_ns};

/// The why_not marker a package-refused view leaves on the candidates it
/// could not decide, so the first row after recovery is written again. Not a
/// §15 code: no row ever carries it.
const PACKAGE_NOT_READY_MARK: &str = "PACKAGE_NOT_READY";
/// The why_not marker of a candidate whose T4 fire the entry hold keeps back
/// (STR-31 v1.15-b): its own marker so the held fire writes its no-trade row
/// (`ENTRY_NOT_TRIGGERED`, the condition naming `setup_hold`) — the offline
/// `HOLD_OFF` measurement's material — even after a morning's ordinary wait,
/// and the release writes one again.
const ENTRY_HELD_MARK: &str = "ENTRY_HELD";

/// The why-not marker of a fire the playbook kernel's chase cap held back (CODEMAP A9,
/// `playbook_entry` `chase_exceeded`): its own, so the row is written when the cap starts to
/// hold the fire — `ENTRY_NOT_TRIGGERED` is the row's reason.
pub const ENTRY_CHASE_MARK: &str = "ENTRY_CHASE_EXCEEDED";

/// The playbook entry kernel's record of a fire its chase cap held back.
const CHASE_EXCEEDED_RECORD: &str = "chase_exceeded";

/// The session-scoped activity capability (`registry::capability`): it never
/// carries across a session open (module doc, "Readiness").
const SESSION_ACTIVITY: &str = "SESSION.ACTIVITY";

/// The `SESSION.ACTIVITY` value naming the regular open of the session its
/// totals belong to (`WAVE4_CONTRACT` C12 amendment).
const SESSION_START_KEY: &str = "session_start_ns";

/// The candidate-scoped guard inputs (`registry::inputs`
/// `InputSource::Scenario`), evaluated against the candidate's frozen trigger.
const LEVEL_RESPECT: &str = "level_respect";
const RESISTANCE_BREAK: &str = "resistance_break";
const TRIGGER_LEVEL_BREAK: &str = "trigger_level_break_intraday";
/// A setup pair's candidate-scoped inputs ([`setup_slot`],
/// `plan/impl/STR-31-setups.md` §4).
const SETUP_ARM: &str = "setup_arm";
const SETUP_FIRE: &str = "setup_fire";
const SETUP_NEEDS_RVOL: &str = "setup_needs_rvol";
const SETUP_X_BROKEN: &str = "setup_x_broken";
const SETUP_HOLD: &str = "setup_hold";
/// The note a T4 fire carries when the hold's bar half and RVOL pressed
/// (whatever the profile — observe only outside one).
pub(crate) const SETUP_PRESS: &str = "setup_press";

/// 정민님 §19 ④: the note of a fire whose candidate waited on the watch list (its why_not
/// marker `WATCH_BELOW_THRESHOLD`, which the trigger clears): the planner states it on the
/// capital link of a card that cleared the score on this rescore.
pub(crate) const WATCH_PROMOTED_ON_RESCORE: &str = "watch_promoted_on_rescore";
/// The note a T4 fire carries when the session RVOL was undecided: the hold
/// was not judged, which is not "no pressure" (AGENTS.md §3).
pub(crate) const SETUP_HOLD_UNJUDGED: &str = "setup_hold_unjudged";
const SETUP_INPUTS: [&str; 5] = [
    SETUP_ARM,
    SETUP_FIRE,
    SETUP_NEEDS_RVOL,
    SETUP_X_BROKEN,
    SETUP_HOLD,
];
/// A `PB-MOM` candidate's inputs ([`mom_slot`], STR-32 §3; 02's
/// `S11_INTRADAY_MOMENTUM`).
const MOM_ARM: &str = "mom_arm";
const MOM_FIRE: &str = "mom_fire";
const MOM_X_BROKEN: &str = "mom_x_broken";
const MOM_INPUTS: [&str; 3] = [MOM_ARM, MOM_FIRE, MOM_X_BROKEN];

/// Rule id leading every read-set digest.
const READ_SET_RULE: &str = "scan_read_set.v1";

/// Rule id leading every decision mark.
const DECISION_MARK_RULE: &str = "scan_decision_mark.v1";

/// A triggered entry, handed to capital and execution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryIntentDraft {
    /// The candidate that triggered.
    pub candidate_id: CandidateId,
    /// The scenario revision the trigger was judged against.
    pub scenario: ScenarioEnvelope,
    /// What a position opened from it is pinned to.
    pub pin: PositionPin,
    /// `market facts → candidate → scenario → entry intent`.
    pub decision: DecisionStep,
    /// The same three items as tape links, root first, each the parent of the
    /// next (module doc, "Tape links"): `assemble_paths(&links)` is
    /// `[decision]`.
    pub links: Vec<TapeLink>,
    /// What the scan noted of the decision beside its guard (STR-31 v1.15-b:
    /// a T4 fire's `setup_press` / `setup_hold_unjudged` = 1); the planner
    /// states them on the request's `CAPITAL_DECISION` link. Empty for every
    /// other decision.
    pub notes: Vec<(&'static str, i128)>,
}

/// What a scan call produced, in the order it happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScanOutput {
    /// A §15 no-trade row.
    NoTrade(Box<NoTradeRecord>),
    /// `WATCH → ARMED`, and the tape link that records it: a root
    /// `CANDIDATE_TRANSITION` of its own (module doc, "Tape links").
    Armed {
        candidate_id: CandidateId,
        link: Box<TapeLink>,
    },
    /// A triggered entry.
    EntryIntent(Box<EntryIntentDraft>),
    /// `STRATEGY.md` §4-1 `SCENARIO_WEAKENED` (module doc, "Weakening"): a
    /// breakout back under its trigger — recorded, never an invalidation —
    /// and its tape link, a root `CANDIDATE_TRANSITION` of its own.
    Weakened {
        candidate_id: CandidateId,
        link: Box<TapeLink>,
    },
    /// A candidate ended, with what the closing decision read (module doc,
    /// "Rows and evidence").
    CandidateClosed {
        id: CandidateId,
        why: CandidateTerminalReason,
        evidence_refs: Vec<String>,
    },
    /// A package that cannot decide; the reason is `CODE: message`.
    PackageNotReady { strategy_id: String, error: String },
}

/// What [`ScanRuntime::on_scenario_facts`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScenarioAttach {
    /// The candidate became `SCENARIO_READY`.
    Attached(CandidateTransition),
    /// The candidate already carries exactly this scenario.
    Unchanged,
}

/// The latest injected Family of one instrument.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FamilyFact {
    pub instrument: InstrumentId,
    pub family: Family,
    pub at: Pit4,
}

/// Everything a restarted scan continues from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScanSnapshot {
    /// The candidate registry's records.
    pub records: Vec<CandidateRecordWire>,
    /// The highest `engine_delivery_seq` the runtime has issued; 0 = none.
    pub issued_seq: u64,
    /// The latest Family per instrument.
    pub families: Vec<FamilyFact>,
}

/// Why a scan call refused as a whole.
#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    /// The lifecycle kernel refused.
    #[error(transparent)]
    Lifecycle(#[from] LifecycleError),
    /// The scenario factory refused.
    #[error(transparent)]
    Scenario(#[from] ScenarioRefusal),
    /// No member of the active set carries this strategy id.
    #[error("scan: strategy {strategy_id} is not in the active set")]
    UnknownStrategy { strategy_id: String },
    /// A candidate whose package is not loaded at its version.
    #[error("scan: candidate {candidate_id} has no loaded package of its version")]
    OrphanCandidate { candidate_id: String },
    /// A signal for another horizon than the package's scenarios.
    #[error("scan: signal horizon {signal} is not {strategy_id}'s scenario horizon {package}")]
    HorizonMismatch {
        strategy_id: String,
        signal: Horizon,
        package: Horizon,
    },
    /// The candidate's package does not step, so its candidates stay idle.
    #[error("scan: package {strategy_id} does not step; its candidates stay idle")]
    PackageIdle { strategy_id: String },
    /// A scenario with other facts is already attached.
    #[error("scan: candidate {candidate_id} already carries another scenario")]
    ScenarioAlreadyAttached { candidate_id: String },
    /// `at` is not the view's decision instant.
    #[error("scan: decision instant {at_ns} is not the view's {view_ns}")]
    ViewInstantMismatch { view_ns: i64, at_ns: i64 },
    /// Another view of an instant the candidate was already decided at.
    #[error("scan: candidate {candidate_id} was decided at {at_ns} on another view")]
    ViewSuperseded { candidate_id: String, at_ns: i64 },
    /// A Family older than, or contradicting, the one stored.
    #[error(
        "scan: family of {instrument} at {at_ns} does not follow the stored one at {stored_at_ns}"
    )]
    FamilyRegression {
        instrument: String,
        stored_at_ns: i64,
        at_ns: i64,
    },
    /// A snapshot names one instrument's Family twice.
    #[error("scan: the snapshot carries two families for {instrument}")]
    DuplicateFamily { instrument: String },
    /// An `EXPIRED` row the scan cannot build — a defect in this module.
    #[error("scan: {0}")]
    RowRefused(String),
    /// The engine delivery sequence would pass `u64::MAX`.
    #[error("scan: the engine delivery sequence is exhausted")]
    SeqExhausted,
    /// The supplied sequence is below one this runtime already issued.
    #[error("scan: sequence {supplied} is below the issued {issued}")]
    SeqRegression { issued: u64, supplied: u64 },
    /// A plan and the registry disagree — a defect in this module.
    #[error("scan: internal contract broken: {0}")]
    Internal(&'static str),
}

impl ScanError {
    /// Stable diagnostic code; a kernel refusal keeps the kernel's code.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Lifecycle(error) => error.code(),
            Self::Scenario(refusal) => refusal.code(),
            Self::UnknownStrategy { .. } => "UNKNOWN_STRATEGY",
            Self::OrphanCandidate { .. } => "ORPHAN_CANDIDATE",
            Self::HorizonMismatch { .. } => "HORIZON_MISMATCH",
            Self::PackageIdle { .. } => "PACKAGE_IDLE",
            Self::ScenarioAlreadyAttached { .. } => "SCENARIO_ALREADY_ATTACHED",
            Self::ViewInstantMismatch { .. } => "VIEW_INSTANT_MISMATCH",
            Self::ViewSuperseded { .. } => "VIEW_SUPERSEDED",
            Self::FamilyRegression { .. } => "FAMILY_REGRESSION",
            Self::DuplicateFamily { .. } => "DUPLICATE_FAMILY",
            Self::RowRefused(_) => "ROW_REFUSED",
            Self::SeqExhausted => "SEQ_EXHAUSTED",
            Self::SeqRegression { .. } => "SEQ_REGRESSION",
            Self::Internal(_) => "INTERNAL",
        }
    }
}

// ── packages ─────────────────────────────────────────────────────────────────

/// A package's compiled guards and what they read.
struct Guards {
    programs: EntryPrograms,
    /// Identifier → capability, over the three guards, in identifier order.
    bindings: BTreeMap<String, CapabilityId>,
}

/// Whether a loaded package can decide.
enum Readiness {
    Ready(Box<Guards>),
    NotReady(String),
    Retired,
}

/// One loaded package.
struct Package {
    runtime_state: RuntimeState,
    ir: NormalizedStrategyIr,
    abi: SemanticAbiV1,
    package_hash: String,
    /// The package pin every no-trade row of this package carries.
    no_trade_pin: PackagePin,
    /// `data_contract.required[]` ∪ `optional[]` by capability: the read set's
    /// scope.
    requirements: BTreeMap<CapabilityId, NormalizedCapabilityRequirement>,
    readiness: Readiness,
    /// The package pins the §4-1 X/H scenario factory (module doc,
    /// "Weakening").
    x_model: bool,
}

impl Package {
    /// The guards, when the package steps: `ACTIVE` and ready.
    fn steps(&self) -> Option<&Guards> {
        match (&self.readiness, self.runtime_state) {
            (Readiness::Ready(guards), RuntimeState::Active) => Some(guards.as_ref()),
            _ => None,
        }
    }
}

/// Loads one member. `Err` is a broken identity (`CODE: message`); a package
/// that loads but cannot decide is `Readiness::NotReady`.
fn load(
    strategy_id: &str,
    member: &ActiveMember,
    capabilities: &CapabilityRegistry,
) -> Result<Package, String> {
    let compiled = &member.verified.compiled;
    let ir = &compiled.frozen.ir;
    if ir.identity.strategy_id != strategy_id {
        return Err(format!(
            "ACTIVE_SET_MISMATCH: member {strategy_id} holds package {}",
            ir.identity.strategy_id
        ));
    }
    if compiled.package_hash != member.package_id {
        return Err(format!(
            "ACTIVE_SET_MISMATCH: member package_id {} is not the verified hash {}",
            member.package_id, compiled.package_hash
        ));
    }
    let no_trade_pin = PackagePin::new(
        strategy_id,
        compiled.package_hash.as_str(),
        ir.identity.version.as_str(),
    )
    .map_err(|error| format!("PACKAGE_PIN_REFUSED: {error}"))?;
    let mut requirements = BTreeMap::new();
    for requirement in ir
        .data_contract
        .required
        .iter()
        .chain(&ir.data_contract.optional)
    {
        requirements
            .entry(requirement.capability.clone())
            .or_insert_with(|| requirement.clone());
    }
    let readiness = match member.runtime_state {
        RuntimeState::Retired => Readiness::Retired,
        RuntimeState::Active | RuntimeState::NoNew => {
            match guards(ir, &requirements, capabilities) {
                Ok(guards) => Readiness::Ready(Box::new(guards)),
                Err(reason) => Readiness::NotReady(reason),
            }
        }
    };
    Ok(Package {
        runtime_state: member.runtime_state,
        ir: ir.clone(),
        abi: compiled.abi.clone(),
        package_hash: compiled.package_hash.clone(),
        no_trade_pin,
        requirements,
        readiness,
        x_model: ScenarioFactory::of(ir).is_ok_and(ScenarioFactory::is_invalidation_model),
    })
}

/// Compiles the guards and checks what they read (`CODE: message` on refusal).
fn guards(
    ir: &NormalizedStrategyIr,
    requirements: &BTreeMap<CapabilityId, NormalizedCapabilityRequirement>,
    capabilities: &CapabilityRegistry,
) -> Result<Guards, String> {
    let context = EvalContext::from_ir(ir, capabilities);
    let programs = EntryPrograms::compile(&ir.entry, &context)
        .map_err(|error| format!("{}: {error}", error.code()))?;
    let mut bindings: BTreeMap<String, CapabilityId> = BTreeMap::new();
    let compiled = [programs.can_arm(), programs.can_trigger()]
        .into_iter()
        .chain(programs.invalidate());
    for program in compiled {
        for (identifier, capability) in program.inputs().iter().zip(program.bindings()) {
            if !requirements.contains_key(capability) {
                return Err(format!(
                    "UNDECLARED_BINDING: {identifier} reads {capability}, which the data contract does not declare"
                ));
            }
            if let Some(bound) = bindings.insert(identifier.clone(), capability.clone())
                && bound != *capability
            {
                return Err(format!(
                    "BINDING_CONFLICT: {identifier} reads both {bound} and {capability}"
                ));
            }
        }
    }
    Ok(Guards { programs, bindings })
}

// ── runtime ──────────────────────────────────────────────────────────────────

/// The scan: loaded packages, the candidate registry, the issued sequence
/// high-water mark and the latest Family per instrument.
pub struct ScanRuntime {
    packages: BTreeMap<String, Package>,
    not_ready: BTreeMap<String, String>,
    candidates: CandidateRegistry,
    issued_seq: u64,
    families: BTreeMap<String, FamilyFact>,
    /// Each waiting candidate's latest decision that waited, as the gate
    /// preview drafts it ([`PreviewSource`]). Memory only — not in the
    /// snapshot, not in any output: a restart starts it empty. Looked up by
    /// candidate only, never walked in order (`CandidateId` has no order).
    previews: HashMap<CandidateId, PreviewSource>,
}

impl ScanRuntime {
    /// Loads the active set (module doc, "Packages"). A package that cannot
    /// load or decide is isolated as not ready; it never fails the others.
    pub fn new(
        active: &ActiveSet,
        capabilities: &CapabilityRegistry,
    ) -> Result<ScanRuntime, ScanError> {
        let mut packages = BTreeMap::new();
        let mut not_ready = BTreeMap::new();
        for (strategy_id, member) in &active.members {
            match load(strategy_id, member, capabilities) {
                Ok(package) => {
                    if let Readiness::NotReady(reason) = &package.readiness {
                        not_ready.insert(strategy_id.clone(), reason.clone());
                    }
                    packages.insert(strategy_id.clone(), package);
                }
                Err(reason) => {
                    not_ready.insert(strategy_id.clone(), reason);
                }
            }
        }
        Ok(ScanRuntime {
            packages,
            not_ready,
            candidates: CandidateRegistry::new(),
            issued_seq: 0,
            families: BTreeMap::new(),
            previews: HashMap::new(),
        })
    }

    /// Rebuilds a scan from a [`ScanSnapshot`] (module doc, "Restart").
    pub fn restore(
        active: &ActiveSet,
        capabilities: &CapabilityRegistry,
        snapshot: ScanSnapshot,
    ) -> Result<ScanRuntime, ScanError> {
        let ScanSnapshot {
            records,
            issued_seq,
            families,
        } = snapshot;
        let mut runtime = ScanRuntime::new(active, capabilities)?;
        let candidates = CandidateRegistry::restore(records)?;
        for record in candidates.iter().filter(|record| record.is_open()) {
            runtime.package_of(record.id())?;
        }
        for fact in families {
            let instrument = fact.instrument.as_str().to_string();
            if runtime.families.insert(instrument.clone(), fact).is_some() {
                return Err(ScanError::DuplicateFamily { instrument });
            }
        }
        runtime.candidates = candidates;
        runtime.issued_seq = issued_seq;
        Ok(runtime)
    }

    /// Everything a restarted scan continues from.
    pub fn snapshot(&self) -> ScanSnapshot {
        ScanSnapshot {
            records: self.candidates.records(),
            issued_seq: self.issued_seq,
            families: self.families.values().cloned().collect(),
        }
    }

    /// The candidate registry.
    pub fn candidates(&self) -> &CandidateRegistry {
        &self.candidates
    }

    /// What the gate preview drafts `candidate` from: its latest decision
    /// that waited, while the candidate still waits ([`waits_for_entry`]);
    /// `None` before its first such decision of this process and once it
    /// triggered, closed or was ordered.
    pub(crate) fn preview_source(&self, candidate: &CandidateId) -> Option<&PreviewSource> {
        let record = self.candidates.get(candidate)?;
        waits_for_entry(record)
            .then(|| self.previews.get(candidate))
            .flatten()
    }

    /// Members that do not decide, with the reason: a broken identity or a
    /// package that is not ready.
    pub fn not_ready(&self) -> &BTreeMap<String, String> {
        &self.not_ready
    }

    /// The highest `engine_delivery_seq` this runtime has issued; 0 = none.
    pub const fn issued_seq(&self) -> u64 {
        self.issued_seq
    }

    /// The packages that step — `ACTIVE` and ready — with their IR, in
    /// strategy-id order: the only packages a discovery signal records a
    /// candidate for and a scenario is attached under
    /// ([`ScanRuntime::on_signal`], [`ScanRuntime::on_scenario_facts`]).
    pub fn stepping_packages(&self) -> impl Iterator<Item = (&str, &NormalizedStrategyIr)> {
        self.packages
            .iter()
            .filter(|(_, package)| package.steps().is_some())
            .map(|(strategy_id, package)| (strategy_id.as_str(), &package.ir))
    }

    /// Every loaded package's data contract judged on `view` at `at`, by the
    /// judgement a decision on that view takes (module doc, "Readiness"): the
    /// same ages, warmups and gate — nothing decided, nothing changed. A read
    /// for reports (`stock-research readiness`); the decision path does not
    /// call it.
    pub fn readiness(&self, view: &TruthView, bars: &BarStore, at: Pit4) -> Vec<PackageReadiness> {
        let context = Context {
            view,
            bars,
            calendar: bars.calendar(view.market),
            at,
            families: &self.families,
        };
        let mut out = Vec::with_capacity(self.packages.len());
        for (strategy_id, package) in &self.packages {
            let judgement = Judgement::judge(package, &context);
            let contract = &package.ir.data_contract;
            let declared = contract
                .required
                .iter()
                .map(|requirement| (requirement, true))
                .chain(
                    contract
                        .optional
                        .iter()
                        .map(|requirement| (requirement, false)),
                );
            let mut capabilities = Vec::with_capacity(package.requirements.len());
            for (requirement, required) in declared {
                let id = &requirement.capability;
                let Ok(judged) = judgement.get(id) else {
                    continue;
                };
                let quality = judgement
                    .requirement_quality(id)
                    .unwrap_or(Quality::Missing);
                let available = if required {
                    !judgement.blocked.contains(id)
                } else {
                    !judgement.degraded_optional.contains(id)
                };
                let fact = view.facts.get(id);
                capabilities.push(CapabilityReadiness {
                    capability: id.as_str().to_owned(),
                    required,
                    available,
                    quality: quality.code().to_owned(),
                    view_quality: view
                        .capabilities
                        .get(id)
                        .map(|state| state.quality.code().to_owned()),
                    warm: judged.warm,
                    observations: judged.observations,
                    warmup_bars: requirement.warmup_bars,
                    max_staleness_ms: requirement.max_staleness_ms,
                    age: ReadinessAge::of(judged.age),
                    fact_route: fact.map(|f| f.route.clone()),
                    fact_provider: fact.map(|f| f.provider.to_string()),
                    fact_occurred_at_ns: fact.map(|f| f.occurred_at_ns),
                });
            }
            let not_ready = match (&package.readiness, package.runtime_state) {
                (Readiness::Ready(_), RuntimeState::Active) => None,
                (Readiness::Ready(_), state) => Some(format!("runtime state {state:?}")),
                (Readiness::NotReady(reason), _) => Some(reason.clone()),
                (Readiness::Retired, _) => Some("RETIRED".to_owned()),
            };
            out.push(PackageReadiness {
                strategy_id: strategy_id.clone(),
                version: package.ir.identity.version.clone(),
                steps: package.steps().is_some(),
                not_ready,
                on_required_missing: contract.unknown_policy.on_required_missing.clone(),
                on_optional_missing: contract.unknown_policy.on_optional_missing.clone(),
                blocked: judgement
                    .blocked
                    .iter()
                    .map(|c| c.as_str().to_owned())
                    .collect(),
                degraded_optional: judgement
                    .degraded_optional
                    .iter()
                    .map(|c| c.as_str().to_owned())
                    .collect(),
                capabilities,
            });
        }
        out
    }

    /// The latest Family [`ScanRuntime::on_family`] took for `instrument`.
    pub fn family(&self, instrument: &str) -> Option<&FamilyFact> {
        self.families.get(instrument)
    }

    /// A discovery hit for `strategy_id`'s package.
    ///
    /// A stepping package records a new candidate; while its identity already
    /// has an open candidate the hit is the candidate being watched and
    /// changes nothing. A package that does not step records nothing; a
    /// not-ready one answers `PackageNotReady`. A signal older than the
    /// identity's last close is refused (`SIGNAL_PREDATES_CLOSE`). The
    /// candidate is read back through [`ScanRuntime::candidates`].
    pub fn on_signal(
        &mut self,
        signal: DiscoverySignal,
        strategy_id: &str,
    ) -> Result<Vec<ScanOutput>, ScanError> {
        if let Some(error) = self.not_ready.get(strategy_id) {
            return Ok(vec![ScanOutput::PackageNotReady {
                strategy_id: strategy_id.to_string(),
                error: error.clone(),
            }]);
        }
        let package = self
            .packages
            .get(strategy_id)
            .ok_or_else(|| ScanError::UnknownStrategy {
                strategy_id: strategy_id.to_string(),
            })?;
        if package.steps().is_none() {
            return Ok(Vec::new());
        }
        if signal.horizon() != package.ir.scenario.horizon {
            return Err(ScanError::HorizonMismatch {
                strategy_id: strategy_id.to_string(),
                signal: signal.horizon(),
                package: package.ir.scenario.horizon,
            });
        }
        match self.candidates.discover(
            &signal,
            &package.ir.identity,
            package.ir.discovery.discovery_axis,
        ) {
            Ok(_) | Err(LifecycleError::AlreadyOpen { .. }) => Ok(Vec::new()),
            Err(error) => Err(error.into()),
        }
    }

    /// The Family classifier's hook: the instrument's Family as of `at`.
    ///
    /// The latest one is kept per instrument. An older one, or another Family
    /// at the stored instant, is `FAMILY_REGRESSION`.
    pub fn on_family(
        &mut self,
        instrument: &InstrumentId,
        family: Family,
        at: Pit4,
    ) -> Result<(), ScanError> {
        if let Some(stored) = self.families.get(instrument.as_str()) {
            let stored_at_ns = stored.at.decision_at_ns();
            let at_ns = at.decision_at_ns();
            if at_ns < stored_at_ns || (at_ns == stored_at_ns && stored.family != family) {
                return Err(ScanError::FamilyRegression {
                    instrument: instrument.as_str().to_string(),
                    stored_at_ns,
                    at_ns,
                });
            }
        }
        self.families.insert(
            instrument.as_str().to_string(),
            FamilyFact {
                instrument: instrument.clone(),
                family,
                at,
            },
        );
        Ok(())
    }

    /// Builds the candidate's scenario from injected coordinate facts
    /// (`on_candidate_ready`) and makes it `SCENARIO_READY` at `at`.
    ///
    /// The same facts again are [`ScenarioAttach::Unchanged`]; other facts for
    /// a candidate that already has a scenario are
    /// `SCENARIO_ALREADY_ATTACHED`. A package that does not step refuses
    /// (`PACKAGE_IDLE`); the kernel refuses a scenario at or after its expiry,
    /// before the observation instant, or under a scenario id another open
    /// candidate holds.
    pub fn on_scenario_facts(
        &mut self,
        candidate: &CandidateId,
        facts: ScenarioFacts,
        at: Pit4,
    ) -> Result<ScenarioAttach, ScanError> {
        let record =
            self.candidates
                .get(candidate)
                .ok_or_else(|| LifecycleError::UnknownCandidate {
                    candidate_id: candidate.as_str().to_string(),
                })?;
        if record.state() == CandidateState::ScenarioReady
            && let Some(stored) = record.scenario()
        {
            return if same_facts(stored, &facts) {
                Ok(ScenarioAttach::Unchanged)
            } else {
                Err(ScanError::ScenarioAlreadyAttached {
                    candidate_id: candidate.as_str().to_string(),
                })
            };
        }
        let package = self.package_of(candidate)?;
        if package.steps().is_none() {
            return Err(ScanError::PackageIdle {
                strategy_id: candidate.strategy_id().to_string(),
            });
        }
        let scenario = on_candidate_ready(record, &facts, &package.ir)?;
        Ok(ScenarioAttach::Attached(self.candidates.attach_scenario(
            candidate,
            scenario,
            at.decision_at_ns(),
        )?))
    }

    /// Revises the candidate's scenario from injected coordinate facts
    /// (`on_candidate_revised`, TRADING-PIPELINE §7-3, lead 46 2026-10-13) at `at`: its
    /// next revision, the candidate still `SCENARIO_READY`. Facts equal to the current
    /// scenario's are [`ScenarioAttach::Unchanged`]. A package that does not step refuses
    /// (`PACKAGE_IDLE`); the kernel refuses a candidate whose entry is not `WATCH` or
    /// `ARMED` (`SCENARIO_REVISION_REFUSED`), another scenario, an instant before the
    /// record's floor or at or after the new expiry.
    pub fn on_scenario_revision(
        &mut self,
        candidate: &CandidateId,
        facts: ScenarioFacts,
        at: Pit4,
    ) -> Result<ScenarioAttach, ScanError> {
        let record =
            self.candidates
                .get(candidate)
                .ok_or_else(|| LifecycleError::UnknownCandidate {
                    candidate_id: candidate.as_str().to_string(),
                })?;
        if record
            .scenario()
            .is_some_and(|stored| same_facts(stored, &facts))
        {
            return Ok(ScenarioAttach::Unchanged);
        }
        let package = self.package_of(candidate)?;
        if package.steps().is_none() {
            return Err(ScanError::PackageIdle {
                strategy_id: candidate.strategy_id().to_string(),
            });
        }
        let scenario = on_candidate_revised(record, &facts, &package.ir)?;
        Ok(ScenarioAttach::Attached(self.candidates.revise_scenario(
            candidate,
            scenario,
            at.decision_at_ns(),
        )?))
    }

    /// Closes one candidate for a reason its caller owns (capital, execution,
    /// an operator). The output carries no evidence of the scan's.
    pub fn close_candidate(
        &mut self,
        candidate: &CandidateId,
        why: CandidateTerminalReason,
        at: Pit4,
    ) -> Result<ScanOutput, ScanError> {
        let evidence_refs = self
            .candidates
            .get(candidate)
            .and_then(watch_dropped)
            .into_iter()
            .collect();
        self.candidates.close(candidate, why, at.decision_at_ns())?;
        Ok(ScanOutput::CandidateClosed {
            id: candidate.clone(),
            why,
            evidence_refs,
        })
    }

    /// `TRIGGERED → ORDER_PENDING` under `intent_id` (module doc, "After the
    /// trigger"): capital's call once it granted the entry and persisted the
    /// order intent. `CandidateRegistry::mark_ordered`, its refusals as they
    /// are — `ALREADY_EXPIRED` at or after the scenario's expiry, idempotent
    /// under the same intent, `INTENT_CONFLICT` under another.
    pub fn mark_ordered(
        &mut self,
        candidate: &CandidateId,
        intent_id: &str,
        at: Pit4,
    ) -> Result<EntryMove, ScanError> {
        Ok(self
            .candidates
            .mark_ordered(candidate, at.decision_at_ns(), intent_id)?)
    }

    /// `TRIGGERED → WATCH` (module doc, "After the trigger"): capital's call
    /// after it refused the entry. `reason` becomes the why_not marker the
    /// scan's rows are deduplicated on. `CandidateRegistry::release_trigger`,
    /// its refusals as they are.
    pub fn release_trigger(
        &mut self,
        candidate: &CandidateId,
        reason: &str,
        at: Pit4,
    ) -> Result<EntryMove, ScanError> {
        Ok(self
            .candidates
            .release_trigger(candidate, at.decision_at_ns(), reason)?)
    }

    /// `ORDER_PENDING → ACTIVE` (module doc, "After the trigger"): execution's
    /// call on the entry order's first fill. `CandidateRegistry::mark_active`,
    /// its refusals as they are.
    pub fn mark_active(
        &mut self,
        candidate: &CandidateId,
        at: Pit4,
    ) -> Result<EntryMove, ScanError> {
        Ok(self
            .candidates
            .mark_active(candidate, at.decision_at_ns())?)
    }

    /// `ORDER_PENDING → WATCH` (module doc, "After the trigger"): execution's
    /// call when the entry order ended with no fill. `reason` becomes the
    /// why_not marker. `CandidateRegistry::release_order`, its refusals as
    /// they are.
    pub fn release_order(
        &mut self,
        candidate: &CandidateId,
        reason: &str,
        at: Pit4,
    ) -> Result<EntryMove, ScanError> {
        Ok(self
            .candidates
            .release_order(candidate, at.decision_at_ns(), reason)?)
    }

    /// Scans a drained batch of one instant: each instrument is decided on
    /// its last view (highest `delivery_seq`), instruments in id order. Every
    /// instrument is planned before any is applied, so a refusal leaves the
    /// whole batch unapplied.
    pub fn on_views(
        &mut self,
        views: &[TruthView],
        bars: &BarStore,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<Vec<ScanOutput>, ScanError> {
        let mut last: BTreeMap<&str, &TruthView> = BTreeMap::new();
        for view in views {
            check_instant(view, &at)?;
            let held = last.entry(view.instrument.as_str()).or_insert(view);
            if view.delivery_seq > held.delivery_seq {
                *held = view;
            }
        }
        self.check_seq(*seq)?;
        let mut cursor = *seq;
        let mut planned = Vec::new();
        for view in last.into_values() {
            planned.extend(self.plan_view(view, bars, at, &mut cursor)?);
        }
        self.apply_plans(planned, at, seq, cursor)
    }

    /// Scans the open candidates of `view.instrument` (module doc, "One
    /// view"). `seq` advances by the links the outputs carry.
    pub fn on_view(
        &mut self,
        view: &TruthView,
        bars: &BarStore,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<Vec<ScanOutput>, ScanError> {
        check_instant(view, &at)?;
        self.check_seq(*seq)?;
        let mut cursor = *seq;
        let planned = self.plan_view(view, bars, at, &mut cursor)?;
        self.apply_plans(planned, at, seq, cursor)
    }

    /// STR-31 v1.15-b (lead 46): whether an open candidate on
    /// `view.instrument` of a pair a ladder profile with `entry_hold = ON`
    /// governs is held at the view — a pressure bar not yet released and a
    /// decided session RVOL at or above the package's bar ([`hold_verdict`]).
    /// The runner hands it to the next management step, which withdraws the
    /// instrument's unfilled leg-1 order (`manage.rs` `withdraw_held_entry`).
    /// Reads only: changes nothing.
    pub fn entry_hold_pressed(&self, view: &TruthView, bars: &BarStore, at: Pit4) -> bool {
        let context = Context {
            view,
            bars,
            calendar: bars.calendar(view.market),
            at,
            families: &self.families,
        };
        self.candidates
            .open_for_instrument(&view.instrument)
            .into_iter()
            .any(|record| {
                let (Ok(package), Some(scenario)) =
                    (self.package_of(record.id()), record.scenario())
                else {
                    return false;
                };
                matches!(
                    hold_of(package, record, scenario, &context),
                    Ok(Some(HoldVerdict {
                        acts: true,
                        press: true,
                        ..
                    }))
                )
            })
    }

    /// Plans every package with an open candidate on `view.instrument`,
    /// changing nothing.
    fn plan_view(
        &self,
        view: &TruthView,
        bars: &BarStore,
        at: Pit4,
        cursor: &mut u64,
    ) -> Result<Vec<PackagePlan>, ScanError> {
        let mut groups: BTreeMap<&str, Vec<&CandidateRecord>> = BTreeMap::new();
        for record in self.candidates.open_for_instrument(&view.instrument) {
            groups
                .entry(record.id().strategy_id())
                .or_default()
                .push(record);
        }
        let context = Context {
            view,
            bars,
            calendar: bars.calendar(view.market),
            at,
            families: &self.families,
        };
        let mut planned = Vec::with_capacity(groups.len());
        for (strategy_id, records) in groups {
            let package = self.package_of(records[0].id())?;
            planned.push(plan_package(
                package,
                strategy_id,
                &records,
                &context,
                cursor,
            )?);
        }
        Ok(planned)
    }

    /// Applies planned packages in order and hands the caller the advanced
    /// sequence.
    fn apply_plans(
        &mut self,
        planned: Vec<PackagePlan>,
        at: Pit4,
        seq: &mut u64,
        cursor: u64,
    ) -> Result<Vec<ScanOutput>, ScanError> {
        let now = at.decision_at_ns();
        let mut outputs = Vec::new();
        for plan in planned {
            self.apply_package(plan, now, &mut outputs)?;
        }
        if cursor != *seq {
            self.issued_seq = cursor;
        }
        *seq = cursor;
        // A candidate that stopped waiting by any road drops its preview.
        let candidates = &self.candidates;
        self.previews
            .retain(|id, _| candidates.get(id).is_some_and(CandidateRecord::is_open));
        Ok(outputs)
    }

    /// Expires every open candidate whose TTL has passed at `at`, across all
    /// instruments and packages, without a view. `seq` is checked against the
    /// issued high-water mark; the timer issues no ordering key.
    pub fn on_timer(&mut self, at: Pit4, seq: u64) -> Result<Vec<ScanOutput>, ScanError> {
        self.check_seq(seq)?;
        let now = at.decision_at_ns();
        let mut plans = Vec::new();
        for record in self.candidates.iter().filter(|record| record.is_open()) {
            let (Some(entry), Some(scenario)) = (record.entry(), record.scenario()) else {
                continue;
            };
            if now < record.floor_ns()
                || !matches!(
                    entry,
                    EntryState::Watch | EntryState::Armed | EntryState::Triggered
                )
                || now < scenario.coordinates().expiry_at_ns()
            {
                continue;
            }
            let package = self.package_of(record.id())?;
            let mut evidence = vec![
                format!("timer:{now}"),
                format!(
                    "scenario:{}@{}",
                    scenario.scenario_id(),
                    scenario.revision()
                ),
            ];
            evidence.extend(watch_dropped(record));
            let row = expiry_row(package, record, &at, evidence.clone(), Quality::Missing)?;
            plans.push((record.id().clone(), CandidatePlan::Expire { row, evidence }));
        }
        let mut outputs = Vec::new();
        for (id, plan) in plans {
            self.apply(&id, plan, now, &mut outputs)?;
        }
        Ok(outputs)
    }

    /// Refuses a sequence below the one already issued.
    fn check_seq(&self, seq: u64) -> Result<(), ScanError> {
        if seq < self.issued_seq {
            return Err(ScanError::SeqRegression {
                issued: self.issued_seq,
                supplied: seq,
            });
        }
        Ok(())
    }

    /// The loaded package a candidate belongs to, at the candidate's version.
    fn package_of(&self, candidate: &CandidateId) -> Result<&Package, ScanError> {
        self.packages
            .get(candidate.strategy_id())
            .filter(|package| package.ir.identity.version == candidate.strategy_version())
            .ok_or_else(|| ScanError::OrphanCandidate {
                candidate_id: candidate.as_str().to_string(),
            })
    }

    /// Carries one package's plan into the registry and the outputs.
    fn apply_package(
        &mut self,
        plan: PackagePlan,
        now: i64,
        outputs: &mut Vec<ScanOutput>,
    ) -> Result<(), ScanError> {
        let PackagePlan {
            strategy_id,
            plans,
            refused,
        } = plan;
        if let Some((error, undecided)) = refused {
            outputs.push(ScanOutput::PackageNotReady { strategy_id, error });
            for id in &undecided {
                self.candidates.note_why_not(id, PACKAGE_NOT_READY_MARK)?;
            }
        }
        for (id, plan) in plans {
            self.apply(&id, plan, now, outputs)?;
        }
        Ok(())
    }

    /// Carries one candidate's plan into the registry and the outputs.
    fn apply(
        &mut self,
        id: &CandidateId,
        plan: CandidatePlan,
        now: i64,
        outputs: &mut Vec<ScanOutput>,
    ) -> Result<(), ScanError> {
        match plan {
            CandidatePlan::Observe => {
                self.candidates
                    .advance(id, CandidateState::Observing, now)?;
            }
            CandidatePlan::Expire { row, evidence } => {
                self.previews.remove(id);
                self.candidates
                    .note_why_not(id, NoTradeReason::Expired.code())?;
                self.candidates
                    .close(id, CandidateTerminalReason::HorizonExpired, now)?;
                outputs.push(ScanOutput::NoTrade(row));
                outputs.push(ScanOutput::CandidateClosed {
                    id: id.clone(),
                    why: CandidateTerminalReason::HorizonExpired,
                    evidence_refs: evidence,
                });
            }
            CandidatePlan::Decide {
                mark,
                steps,
                armed,
                weakened,
                finish,
                preview,
            } => {
                match preview {
                    Some(preview) => {
                        self.previews.insert(id.clone(), *preview);
                    }
                    None => {
                        self.previews.remove(id);
                    }
                }
                for step in &steps {
                    self.candidates.apply_entry_step(id, step, now)?;
                }
                self.candidates.note_decision(id, now, &mark)?;
                if let Some(link) = armed {
                    outputs.push(ScanOutput::Armed {
                        candidate_id: id.clone(),
                        link,
                    });
                }
                if let Some(link) = weakened {
                    outputs.push(ScanOutput::Weakened {
                        candidate_id: id.clone(),
                        link,
                    });
                }
                match finish {
                    Finish::Wait { marker, row } => {
                        let changed = self.candidates.note_why_not(id, &marker)?;
                        if changed != row.is_some() {
                            return Err(ScanError::Internal(
                                "the why_not marker disagrees with the planned row",
                            ));
                        }
                        if let Some(row) = row {
                            outputs.push(ScanOutput::NoTrade(row));
                        }
                    }
                    Finish::Trigger(draft) => outputs.push(ScanOutput::EntryIntent(draft)),
                    Finish::Invalidate { row, evidence } => {
                        self.candidates
                            .note_why_not(id, NoTradeReason::ThesisInvalidated.code())?;
                        self.candidates.close(
                            id,
                            CandidateTerminalReason::ThesisInvalidated,
                            now,
                        )?;
                        outputs.push(ScanOutput::NoTrade(row));
                        outputs.push(ScanOutput::CandidateClosed {
                            id: id.clone(),
                            why: CandidateTerminalReason::ThesisInvalidated,
                            evidence_refs: evidence,
                        });
                    }
                }
            }
        }
        Ok(())
    }
}

/// `at` must be the view's decision instant.
fn check_instant(view: &TruthView, at: &Pit4) -> Result<(), ScanError> {
    if at.decision_at_ns() != view.decision_at_ns {
        return Err(ScanError::ViewInstantMismatch {
            view_ns: view.decision_at_ns,
            at_ns: at.decision_at_ns(),
        });
    }
    Ok(())
}

/// Whether `facts` would build exactly the stored scenario (the rest of the
/// envelope comes from the same IR).
/// 정민님 §19 ④: the candidate waits on the watch list — its last trigger was released under
/// the threshold (`WATCH_BELOW_THRESHOLD`) and none came since. Its waits keep that mark as a
/// prefix (`WATCH_BELOW_THRESHOLD:<wait marker>`, [`marked_wait`]), so the list outlives a plain
/// wait — and a restart, the marker being the record's — until the next trigger clears it.
fn watching(record: &CandidateRecord) -> bool {
    record
        .last_why_not()
        .is_some_and(|marker| marker.starts_with(super::plan::WATCH_BELOW_THRESHOLD))
}

/// `watch:DROPPED` for a candidate that leaves the watch list with its scenario (정민님 §19 ④:
/// refused under the threshold, never cleared — [`watching`]): its expiry, its invalidation,
/// a close its caller owns.
fn watch_dropped(record: &CandidateRecord) -> Option<String> {
    watching(record).then(|| "watch:DROPPED".to_owned())
}

fn same_facts(stored: &ScenarioEnvelope, facts: &ScenarioFacts) -> bool {
    let coordinates = stored.coordinates();
    stored.scenario_id() == facts.scenario_id
        && coordinates.entry() == facts.entry_price
        && coordinates.stop() == facts.stop_price
        && coordinates.target() == facts.target_price
        && coordinates.expiry_at_ns() == facts.expiry_at_ns
        && coordinates.structure_floor() == facts.structure_floor
        && coordinates.support() == facts.support.as_ref()
}

// ── planning ─────────────────────────────────────────────────────────────────

/// Why planning a decision stopped: the package cannot decide on this view,
/// or the call as a whole is refused.
#[derive(Debug)]
pub(crate) enum PlanFailure {
    /// `CODE: why` — the package's decisions on this view are discarded.
    Package(String),
    /// The scan cannot go on (the sequence cursor ran out, …).
    Fatal(ScanError),
}

fn refused(code: &str, error: impl core::fmt::Display) -> PlanFailure {
    PlanFailure::Package(format!("{code}: {error}"))
}

/// One package's outcome for a view.
struct PackagePlan {
    strategy_id: String,
    /// Observations, expiries and decisions, in candidate id order.
    plans: Vec<(CandidateId, CandidatePlan)>,
    /// The package could not decide: the reason, and the candidates whose
    /// decisions were discarded.
    refused: Option<(String, Vec<CandidateId>)>,
}

/// What one candidate does, decided before anything changes.
enum CandidatePlan {
    Observe,
    Expire {
        row: Box<NoTradeRecord>,
        evidence: Vec<String>,
    },
    Decide {
        mark: String,
        steps: Vec<EntryStep>,
        /// The arm's tape link, when the first step armed.
        armed: Option<Box<TapeLink>>,
        /// §4-1 `SCENARIO_WEAKENED`'s tape link (module doc, "Weakening").
        weakened: Option<Box<TapeLink>>,
        finish: Finish,
        /// The gate preview's source, when the decision waited.
        preview: Option<Box<PreviewSource>>,
    },
}

/// How a decision ends.
enum Finish {
    /// `row` is `Some` exactly when `marker` differs from the candidate's
    /// marker; `marker` is the wait's no-trade code, or [`ENTRY_HELD_MARK`]
    /// for a held fire (the row itself carries the reason) — prefixed
    /// `WATCH_BELOW_THRESHOLD:` while the candidate waits on the watch list
    /// ([`watching`]).
    Wait {
        marker: String,
        row: Option<Box<NoTradeRecord>>,
    },
    Trigger(Box<EntryIntentDraft>),
    /// The `THESIS_INVALIDATED` row, always written: it is the close.
    Invalidate {
        row: Box<NoTradeRecord>,
        evidence: Vec<String>,
    },
}

/// What one candidate's classification says to do.
enum Class {
    Skip,
    Observe,
    Expire,
    Decide,
}

/// The view being scanned and what else a decision may read.
struct Context<'a> {
    view: &'a TruthView,
    bars: &'a BarStore,
    /// The view's market calendar, as the bar store holds it: the clock of
    /// every capability age (module doc, "Readiness").
    calendar: Option<&'a dyn MarketCalendar>,
    at: Pit4,
    families: &'a BTreeMap<String, FamilyFact>,
}

/// What a package's decisions read on one view (module doc, "Rows and
/// evidence").
struct ReadSet {
    /// The `read_set:` digest, over the fact ids alone.
    digest: String,
    fact_ids: Vec<EventId>,
    /// The decision mark.
    mark: String,
    /// The data contract, judged (module doc, "Readiness").
    judgement: Judgement,
}

impl ReadSet {
    fn refs(&self) -> Vec<String> {
        read_set_refs(&self.fact_ids)
    }
}

/// The evidence a decision over `fact_ids` cites (module doc, "Rows and
/// evidence"): `read_set:<digest>` over the fact ids in their read-set order,
/// then the fact ids. Capital's rows for a draft cite the read set its trigger
/// decided on through this (`super::plan`).
pub(crate) fn read_set_refs(fact_ids: &[EventId]) -> Vec<String> {
    let mut read = Framed::new(READ_SET_RULE);
    for id in fact_ids {
        read.line(id.as_str());
    }
    let mut refs = vec![format!("read_set:{}", read.finish())];
    refs.extend(fact_ids.iter().map(|id| id.as_str().to_string()));
    refs
}

/// The package's read set on the view: the facts of its declared
/// capabilities in capability order, their digest, the judged contract and
/// the decision mark.
fn read_set(package: &Package, context: &Context<'_>) -> Result<ReadSet, ScanError> {
    let view = context.view;
    let now = context.at.decision_at_ns();
    let judgement = Judgement::judge(package, context);
    let mut fact_ids = Vec::new();
    let mut read = Framed::new(READ_SET_RULE);
    let mut mark = Framed::new(DECISION_MARK_RULE);
    for capability in package.requirements.keys() {
        let fact_id = match view.facts.get(capability) {
            Some(fact) => Some(
                fact_event_id(fact).map_err(|_| ScanError::Internal("a fact id was refused"))?,
            ),
            None => None,
        };
        let judged = judgement.get(capability)?;
        mark.line(&format!(
            "{capability}|{}|{}|{}",
            fact_id.as_ref().map_or("-", EventId::as_str),
            judged.quality.code(),
            if judged.warm { "warm" } else { "cold" },
        ));
        if let Some(id) = fact_id {
            read.line(id.as_str());
            fact_ids.push(id);
        }
    }
    if let FamilyGate::Allow(_) = package.ir.entry.eligible_families {
        let family = known_family(context, now).map_or("-", Family::code);
        mark.line(&format!("family|{family}"));
    }
    Ok(ReadSet {
        digest: read.finish(),
        fact_ids,
        mark: mark.finish(),
        judgement,
    })
}

/// A rule id and length-framed lines, digested.
struct Framed(String);

impl Framed {
    fn new(rule: &str) -> Framed {
        Framed(format!("{rule}\n"))
    }

    fn line(&mut self, line: &str) {
        self.0.push_str(&line.len().to_string());
        self.0.push(':');
        self.0.push_str(line);
        self.0.push('\n');
    }

    fn finish(self) -> String {
        digest(self.0.as_bytes())
    }
}

/// The instrument's Family knowable at `now`, if one was injected.
fn known_family(context: &Context<'_>, now: i64) -> Option<Family> {
    context
        .families
        .get(context.view.instrument.as_str())
        .filter(|fact| fact.at.decision_at_ns() <= now)
        .map(|fact| fact.family)
}

/// Plans one package's candidates on one view. Expiries are planned first
/// and survive a refusal of the package's decisions.
fn plan_package(
    package: &Package,
    strategy_id: &str,
    records: &[&CandidateRecord],
    context: &Context<'_>,
    cursor: &mut u64,
) -> Result<PackagePlan, ScanError> {
    let now = context.at.decision_at_ns();
    let read = read_set(package, context)?;
    let mut plans = Vec::new();
    let mut decide = Vec::new();
    for record in records {
        match classify(package, record, now, &read.mark)? {
            Class::Skip => {}
            Class::Observe => plans.push((record.id().clone(), CandidatePlan::Observe)),
            Class::Expire => {
                let quality = read.judgement.contract_quality(package)?;
                let row = expiry_row(package, record, &context.at, read.refs(), quality)?;
                let mut evidence = read.refs();
                evidence.extend(watch_dropped(record));
                plans.push((record.id().clone(), CandidatePlan::Expire { row, evidence }));
            }
            Class::Decide => decide.push(*record),
        }
    }
    let mut refused_by = None;
    if let Some(guards) = package.steps() {
        let start = *cursor;
        let mut decided = Vec::with_capacity(decide.len());
        for record in &decide {
            match plan_decision(package, guards, record, context, &read, cursor) {
                Ok(plan) => decided.push((record.id().clone(), plan)),
                Err(PlanFailure::Package(reason)) => {
                    *cursor = start;
                    decided.clear();
                    refused_by = Some((
                        reason,
                        decide.iter().map(|record| record.id().clone()).collect(),
                    ));
                    break;
                }
                Err(PlanFailure::Fatal(error)) => return Err(error),
            }
        }
        plans.extend(decided);
    }
    plans.sort_by(|left, right| left.0.as_str().cmp(right.0.as_str()));
    Ok(PackagePlan {
        strategy_id: strategy_id.to_string(),
        plans,
        refused: refused_by,
    })
}

/// Steps 1–5 of the module doc for one candidate.
fn classify(
    package: &Package,
    record: &CandidateRecord,
    now: i64,
    mark: &str,
) -> Result<Class, ScanError> {
    if now < record.floor_ns() {
        return Ok(Class::Skip);
    }
    let stepping = package.steps().is_some();
    match record.state() {
        CandidateState::Discovered => {
            return Ok(if stepping {
                Class::Observe
            } else {
                Class::Skip
            });
        }
        CandidateState::Observing | CandidateState::Closed => return Ok(Class::Skip),
        CandidateState::ScenarioReady => {}
    }
    let (Some(entry), Some(scenario)) = (record.entry(), record.scenario()) else {
        return Err(ScanError::Internal(
            "a SCENARIO_READY record without its scenario or entry state",
        ));
    };
    if !matches!(
        entry,
        EntryState::Watch | EntryState::Armed | EntryState::Triggered
    ) {
        return Ok(Class::Skip);
    }
    if stepping
        && let Some(decided) = record.decision()
        && decided.at_ns == now
    {
        if decided.read == mark {
            return Ok(Class::Skip);
        }
        return Err(ScanError::ViewSuperseded {
            candidate_id: record.id().as_str().to_string(),
            at_ns: now,
        });
    }
    if now >= scenario.coordinates().expiry_at_ns() {
        return Ok(Class::Expire);
    }
    if entry == EntryState::Triggered || !stepping {
        return Ok(Class::Skip);
    }
    Ok(Class::Decide)
}

/// Steps 6–8 of the module doc for one candidate at `WATCH` or `ARMED`.
fn plan_decision(
    package: &Package,
    guards: &Guards,
    record: &CandidateRecord,
    context: &Context<'_>,
    read: &ReadSet,
    cursor: &mut u64,
) -> Result<CandidatePlan, PlanFailure> {
    let now = context.at.decision_at_ns();
    let (Some(entry), Some(scenario)) = (record.entry(), record.scenario()) else {
        return Err(PlanFailure::Fatal(ScanError::Internal(
            "a decided record without its scenario or entry state",
        )));
    };
    let decide = |finish| CandidatePlan::Decide {
        mark: read.mark.clone(),
        steps: Vec::new(),
        armed: None,
        weakened: None,
        finish,
        preview: Some(Box::new(PreviewSource::of(package, read, context))),
    };

    // Required capability readiness: the package's whole contract, judged
    // once for the view (module doc, "Readiness").
    let judgement = &read.judgement;
    if !judgement.blocked.is_empty() {
        let mut quality = Quality::Healthy;
        let mut blocked = Vec::with_capacity(judgement.blocked.len());
        for capability in &judgement.blocked {
            let found = judgement
                .requirement_quality(capability)
                .map_err(PlanFailure::Fatal)?;
            quality = worse_of(quality, found);
            blocked.push(format!("{capability}={}", found.code()));
        }
        let condition = format!("blocked required capabilities: {}", blocked.join(", "));
        let finish = wait(
            package,
            record,
            &context.at,
            NoTradeReason::DataNotReady,
            read,
            quality,
            condition,
        )?;
        return Ok(decide(finish));
    }

    let (input, slot_quality, records) = assemble(package, guards, record, context, judgement)?;
    let step = |state: EntryState| {
        step_entry(state, &package.ir.entry, &guards.programs, &input)
            .map_err(|error| refused(error.code(), error))
    };
    let first = step(entry)?;
    if matches!(first.action(), EntryAction::Arm | EntryAction::Trigger)
        && let Some((code, quality, condition)) =
            family_refusal(package, context, now, slot_quality)
    {
        let finish = wait(package, record, &context.at, code, read, quality, condition)?;
        return Ok(decide(finish));
    }
    // `WATCH` × `Triggered` arms; the same input is stepped again from
    // `ARMED` as a second, separate step. The arm's link takes its sequence
    // value before any link of the second step.
    let (armed, second) = if matches!(first.action(), EntryAction::Arm) {
        let link = arm_link(package, record, read, context, cursor)?;
        (Some(Box::new(link)), Some(step(first.to())?))
    } else {
        (None, None)
    };
    let last = second.as_ref().unwrap_or(&first);
    let finish = match last.action() {
        EntryAction::Wait(reason) => {
            let (code, quality, condition) = match reason {
                WaitReason::DataNotReady(reasons) => (
                    NoTradeReason::DataNotReady,
                    undecidable_quality(reasons),
                    undecidable_condition(reasons),
                ),
                WaitReason::NotTriggered | WaitReason::Disarmed => (
                    NoTradeReason::EntryNotTriggered,
                    slot_quality,
                    false_guard(guards, last.decision())?,
                ),
            };
            // A fire the T4 entry hold keeps back: its own marker
            // ([`ENTRY_HELD_MARK`]), so its row is written. CODEMAP A9: a fire the chase cap
            // kept back (`playbook_entry` `chase_exceeded`) the same ([`ENTRY_CHASE_MARK`]);
            // the kernel's records ride on the row's condition.
            let held = code == NoTradeReason::EntryNotTriggered
                && slot_true(&input, SETUP_FIRE)
                && slot_true(&input, SETUP_HOLD);
            let chased = code == NoTradeReason::EntryNotTriggered
                && records.contains(&(CHASE_EXCEEDED_RECORD, 1));
            let marker = if held {
                ENTRY_HELD_MARK
            } else if chased {
                ENTRY_CHASE_MARK
            } else {
                code.code()
            };
            let condition = if records.is_empty() {
                condition
            } else {
                let read: Vec<String> = records
                    .iter()
                    .map(|(label, value)| format!("{label}={value}"))
                    .collect();
                format!("{condition}; playbook_entry: {}", read.join(", "))
            };
            marked_wait(
                package,
                record,
                &context.at,
                code,
                marker,
                read,
                quality,
                condition,
            )?
        }
        EntryAction::Trigger => Finish::Trigger(Box::new(entry_intent(
            package, record, scenario, read, context, cursor, &records,
        )?)),
        EntryAction::Invalidate => Finish::Invalidate {
            row: no_trade(
                package,
                record,
                &context.at,
                NoTradeReason::ThesisInvalidated,
                read.refs(),
                slot_quality,
                invalidation_guard(guards)?,
            )
            .map_err(PlanFailure::Package)?,
            evidence: {
                let mut evidence = read.refs();
                evidence.extend(watch_dropped(record));
                evidence
            },
        },
        EntryAction::Arm => {
            return Err(PlanFailure::Fatal(ScanError::Internal(
                "an ARM step is always stepped again",
            )));
        }
    };
    // §4-1: a fall back under the trigger weakens; it never invalidates.
    let weakened = match finish {
        Finish::Wait { .. } => weakened_link(package, record, read, context, cursor)?.map(Box::new),
        _ => None,
    };
    let steps = match second {
        Some(second) => vec![first, second],
        None => vec![first],
    };
    let preview = matches!(finish, Finish::Wait { .. })
        .then(|| Box::new(PreviewSource::of(package, read, context)));
    Ok(CandidatePlan::Decide {
        mark: read.mark.clone(),
        steps,
        armed,
        weakened,
        finish,
        preview,
    })
}

/// §4-1 `SCENARIO_WEAKENED` (module doc, "Weakening"): the link, when the
/// view's own trigger-lane bar is the first since the touch whose close is
/// under the trigger's break line; `None` otherwise, for a package that is
/// not an X-model one, and when the touch cannot be known.
fn weakened_link(
    package: &Package,
    record: &CandidateRecord,
    read: &ReadSet,
    context: &Context<'_>,
    cursor: &mut u64,
) -> Result<Option<TapeLink>, PlanFailure> {
    if !package.x_model {
        return Ok(None);
    }
    let (Some(scenario), Some(ready_at_ns)) = (record.scenario(), record.ready_at_ns()) else {
        return Ok(None);
    };
    let timeframe = package.ir.entry.trigger_tf;
    let capability = CapabilityId(format!("OHLCV.{}", timeframe.code()));
    let Some(requirement) = package.requirements.get(&capability) else {
        return Ok(None);
    };
    if own_bar(
        &capability,
        timeframe,
        requirement,
        context.view,
        context.bars,
    )?
    .is_none()
    {
        return Ok(None);
    }
    let instrument = &context.view.instrument;
    let held = context.bars.completed_len(instrument, timeframe);
    let series = context
        .bars
        .bars(instrument, timeframe, held)
        .map_err(|unfit| refused("BAR_STORE_UNFIT", unfit))?;
    let trigger = scenario.coordinates().entry();
    let broken = |bars: &[Bar]| -> Result<Option<bool>, PlanFailure> {
        let Some(last) = bars.last() else {
            return Ok(Some(false));
        };
        let touched = breakout_geometry::touched(
            bars.iter()
                .filter(|bar| bar.ts_ns() >= ready_at_ns)
                .map(Bar::high),
            trigger,
        )
        .map_err(geometry)?;
        let covered = bars
            .first()
            .is_some_and(|oldest| oldest.ts_ns() <= ready_at_ns);
        if !touched && !covered {
            return Ok(None);
        }
        Ok(Some(
            breakout_geometry::trigger_level_break(touched, last.close(), trigger)
                .map_err(geometry)?,
        ))
    };
    if broken(series)? != Some(true) {
        return Ok(None);
    }
    let before = &series[..series.len().saturating_sub(1)];
    if broken(before)? != Some(false) {
        return Ok(None);
    }
    let market_fact_ids = decision_facts(read)?;
    let id = format!(
        "scenario-weakened:{}@{}",
        record.id(),
        context.at.decision_at_ns()
    );
    let item = keyed_item(
        StepKind::CandidateTransition,
        id,
        EventPayloadKind::Candidate,
        &fingerprint(package, read),
        context.view.delivery_seq,
        cursor,
    )?;
    Ok(Some(TapeLink::new(None, market_fact_ids, item)))
}

/// A wait: the row only when `code` differs from the candidate's marker.
fn wait(
    package: &Package,
    record: &CandidateRecord,
    at: &Pit4,
    code: NoTradeReason,
    read: &ReadSet,
    quality: Quality,
    condition: String,
) -> Result<Finish, PlanFailure> {
    marked_wait(
        package,
        record,
        at,
        code,
        code.code(),
        read,
        quality,
        condition,
    )
}

/// [`wait`] under `marker` ([`ENTRY_HELD_MARK`] for a held fire): the row
/// only when `marker` differs from the candidate's.
#[allow(clippy::too_many_arguments)]
fn marked_wait(
    package: &Package,
    record: &CandidateRecord,
    at: &Pit4,
    code: NoTradeReason,
    marker: &'static str,
    read: &ReadSet,
    quality: Quality,
    condition: String,
) -> Result<Finish, PlanFailure> {
    // 정민님 §19 ④: a watched candidate stays on the list through its waits.
    let marker = if watching(record) {
        format!("{}:{marker}", super::plan::WATCH_BELOW_THRESHOLD)
    } else {
        marker.to_owned()
    };
    let row = if record.last_why_not() == Some(marker.as_str()) {
        None
    } else {
        Some(
            no_trade(package, record, at, code, read.refs(), quality, condition)
                .map_err(PlanFailure::Package)?,
        )
    };
    Ok(Finish::Wait { marker, row })
}

/// Whether `identifier`'s slot of `input` reads `true`.
fn slot_true(input: &EvalInput, identifier: &str) -> bool {
    input
        .get(identifier)
        .is_some_and(|slot| matches!(slot.value, Some(Value::Bool(true))))
}

/// Family eligibility before a step that would arm or trigger: `None` =
/// allowed, otherwise the reason, the quality and the condition.
fn family_refusal(
    package: &Package,
    context: &Context<'_>,
    now: i64,
    slot_quality: Quality,
) -> Option<(NoTradeReason, Quality, String)> {
    let FamilyGate::Allow(eligible) = &package.ir.entry.eligible_families else {
        return None;
    };
    let known = known_family(context, now);
    let family = known.unwrap_or(Family::Unresolved);
    if eligible.contains(&family) {
        return None;
    }
    if known.is_none() {
        return Some((
            NoTradeReason::DataNotReady,
            Quality::Missing,
            "family=UNRESOLVED".to_string(),
        ));
    }
    let list: Vec<&str> = eligible.iter().map(|family| family.code()).collect();
    Some((
        NoTradeReason::FamilyMismatch,
        slot_quality,
        format!(
            "family={} not in eligible_families [{}]",
            family.code(),
            list.join(", ")
        ),
    ))
}

// ── readiness ────────────────────────────────────────────────────────────────

/// A capability's age as the gate measured it (module doc, "Readiness"), as
/// [`ScanRuntime::readiness`] reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReadinessAge {
    /// The view carries no state for the capability.
    NoState,
    /// Regular-session time from the capability's instant to the decision
    /// instant.
    Session {
        /// Nanoseconds.
        ns: i64,
    },
    /// Intraday or session-scoped data from before the decision's session.
    PriorSession,
    /// The capability's instant is after the decision instant.
    Future,
    /// Not measurable (no calendar, a day the calendar does not know, a
    /// `SESSION.ACTIVITY` fact without a readable session).
    Unknown,
}

impl ReadinessAge {
    const fn of(age: Option<Age>) -> ReadinessAge {
        match age {
            None => ReadinessAge::NoState,
            Some(Age::Session(ns)) => ReadinessAge::Session { ns },
            Some(Age::PriorSession) => ReadinessAge::PriorSession,
            Some(Age::Future) => ReadinessAge::Future,
            Some(Age::Unknown) => ReadinessAge::Unknown,
        }
    }
}

/// One declared capability of one package, judged on one view exactly as the
/// package's decision judges it (module doc, "Readiness").
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CapabilityReadiness {
    /// The capability id.
    pub capability: String,
    /// `data_contract.required` (else `optional`).
    pub required: bool,
    /// The gate's verdict: a required capability not blocked, an optional one
    /// not degraded.
    pub available: bool,
    /// The judged quality with warmup folded in (short of it = `MISSING`):
    /// what a blocked condition names.
    pub quality: String,
    /// The view's own state quality before ageing; `None` = no state.
    pub view_quality: Option<String>,
    /// `observations >= warmup_bars`.
    pub warm: bool,
    /// What the warmup is counted against: completed bars of the lane for
    /// `OHLCV.<TF>`; for a producer-derived capability `u32::MAX` once the view
    /// carries its fact and 0 before.
    pub observations: u32,
    /// The requirement's `warmup_bars`.
    pub warmup_bars: u32,
    /// The requirement's `max_staleness_ms`.
    pub max_staleness_ms: u64,
    /// The age the gate measured.
    pub age: ReadinessAge,
    /// The fact the view carries for the capability: its route.
    pub fact_route: Option<String>,
    /// Its provider.
    pub fact_provider: Option<String>,
    /// Its `occurred_at_ns`.
    pub fact_occurred_at_ns: Option<i64>,
}

/// One package's data contract judged on one view (module doc,
/// "Readiness") — [`ScanRuntime::readiness`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PackageReadiness {
    /// The strategy.
    pub strategy_id: String,
    /// Its version.
    pub version: String,
    /// The package steps (`ACTIVE` and ready): only then does its gate decide.
    pub steps: bool,
    /// Why it does not step, when it does not.
    pub not_ready: Option<String>,
    /// `unknown_policy.on_required_missing`, verbatim.
    pub on_required_missing: String,
    /// `unknown_policy.on_optional_missing`, verbatim.
    pub on_optional_missing: String,
    /// Required capabilities that are not available, in contract order: a
    /// non-empty list is `DATA_NOT_READY` for every new entry of the package.
    pub blocked: Vec<String>,
    /// Optional capabilities that are not available, in contract order: never
    /// a block.
    pub degraded_optional: Vec<String>,
    /// Every declared capability, required first, in contract order.
    pub capabilities: Vec<CapabilityReadiness>,
}

/// A capability's age at the decision instant (module doc, "Readiness").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Age {
    /// Regular-session time from the capability's instant to the decision
    /// instant, in nanoseconds.
    Session(i64),
    /// Intraday or session-scoped data from before the decision instant's
    /// session: a regular session opened after its instant, or a
    /// `SESSION.ACTIVITY` fact of another session.
    PriorSession,
    /// The capability's instant is after the decision instant.
    Future,
    /// Not measurable: no calendar for the market, a day the calendar does
    /// not know, a `SESSION.ACTIVITY` fact without a readable
    /// `session_start_ns`.
    Unknown,
}

impl Age {
    /// The age the gate reads: only a measured session-time age is fresh.
    const fn gate(self) -> Option<i64> {
        match self {
            Age::Session(ns) => Some(ns),
            Age::PriorSession | Age::Future | Age::Unknown => None,
        }
    }

    /// The quality this age leaves under a budget of `max_staleness_ms`:
    /// within it nothing is worsened, past it and from an earlier session the
    /// datum is `STALE`, and without an age it is `MISSING`.
    fn quality(self, max_staleness_ms: u64) -> Quality {
        match self {
            Age::Session(ns) if i128::from(ns) <= i128::from(max_staleness_ms) * 1_000_000 => {
                Quality::Healthy
            }
            Age::Session(_) | Age::PriorSession => Quality::Stale,
            Age::Future | Age::Unknown => Quality::Missing,
        }
    }
}

/// One declared capability as a package's decision reads it on one view.
#[derive(Clone, Copy, Debug)]
struct Judged {
    /// The view's quality, worsened by the age against the requirement's
    /// `max_staleness_ms`; `MISSING` without a state.
    quality: Quality,
    /// `observations >= warmup_bars` ([`observations`]).
    warm: bool,
    /// [`observations`], as the gate counted it.
    observations: u32,
    /// The capability's age at the decision instant; `None` without a state.
    age: Option<Age>,
}

/// A package's data contract judged on one view (module doc, "Readiness").
struct Judgement {
    judged: BTreeMap<CapabilityId, Judged>,
    /// Required capabilities that are not available, in contract order.
    blocked: Vec<CapabilityId>,
    /// Optional capabilities that are not available, in contract order: never
    /// a block (module doc, "Readiness"), a line of the readiness report.
    degraded_optional: Vec<CapabilityId>,
}

impl Judgement {
    /// Judges every declared capability once, and gates the contract on the
    /// same judgement (`CapabilityGate::evaluate_aged`).
    fn judge(package: &Package, context: &Context<'_>) -> Judgement {
        let view = context.view;
        let now = context.at.decision_at_ns();
        let mut judged = BTreeMap::new();
        let mut states: BTreeMap<CapabilityId, RuntimeCapability> = BTreeMap::new();
        let mut ages: BTreeMap<CapabilityId, Option<i64>> = BTreeMap::new();
        for (capability, requirement) in &package.requirements {
            let counted = observations(capability, view, context.bars);
            let warm = counted >= requirement.warmup_bars;
            let Some(state) = view.capabilities.get(capability) else {
                judged.insert(
                    capability.clone(),
                    Judged {
                        quality: Quality::Missing,
                        warm,
                        observations: counted,
                        age: None,
                    },
                );
                continue;
            };
            let age = age_of(
                capability,
                state,
                view,
                context.calendar,
                now,
                package.ir.entry.trigger_tf,
            );
            judged.insert(
                capability.clone(),
                Judged {
                    quality: worse_of(state.quality, age.quality(requirement.max_staleness_ms)),
                    warm,
                    observations: counted,
                    age: Some(age),
                },
            );
            states.insert(
                capability.clone(),
                RuntimeCapability {
                    observations: counted,
                    ..state.clone()
                },
            );
            ages.insert(capability.clone(), age.gate());
        }
        let gate = CapabilityGate::evaluate_aged(&package.ir.data_contract, &states, &ages);
        Judgement {
            judged,
            blocked: gate.blocked,
            degraded_optional: gate.degraded_optional,
        }
    }

    fn get(&self, capability: &CapabilityId) -> Result<&Judged, ScanError> {
        self.judged.get(capability).ok_or(ScanError::Internal(
            "a declared capability without its judgement",
        ))
    }

    /// The capability's judged quality — a slot's.
    fn quality(&self, capability: &CapabilityId) -> Result<Quality, ScanError> {
        Ok(self.get(capability)?.quality)
    }

    /// The judged quality with warmup as a quality: short of it is `MISSING`
    /// — every predicate of the gate, as a quality.
    fn requirement_quality(&self, capability: &CapabilityId) -> Result<Quality, ScanError> {
        let judged = self.get(capability)?;
        Ok(if judged.warm {
            judged.quality
        } else {
            worse_of(judged.quality, Quality::Missing)
        })
    }

    /// The worst required-capability quality.
    fn contract_quality(&self, package: &Package) -> Result<Quality, ScanError> {
        let mut worst = Quality::Healthy;
        for requirement in &package.ir.data_contract.required {
            worst = worse_of(worst, self.requirement_quality(&requirement.capability)?);
        }
        Ok(worst)
    }
}

/// What a requirement's `warmup_bars` is counted against (module doc,
/// "Readiness"): for `OHLCV.<TF>` the completed bars the bar store holds for
/// the instrument's lane, backfilled history included; any other capability
/// is producer-derived, so everything once the view carries its fact and
/// nothing before.
fn observations(capability: &CapabilityId, view: &TruthView, bars: &BarStore) -> u32 {
    match bar_timeframe(capability) {
        // More completed bars than `u32` holds are still past any warmup.
        Some(timeframe) => {
            u32::try_from(bars.completed_len(&view.instrument, timeframe)).unwrap_or(u32::MAX)
        }
        None if view.facts.contains_key(capability) => u32::MAX,
        None => 0,
    }
}

/// The capability's age at `now` for a package whose guards read
/// `trigger_tf` (module doc, "Readiness").
fn age_of(
    capability: &CapabilityId,
    state: &RuntimeCapability,
    view: &TruthView,
    calendar: Option<&dyn MarketCalendar>,
    now: i64,
    trigger_tf: Timeframe,
) -> Age {
    let from = state.observed_at_ns;
    if from > now {
        return Age::Future;
    }
    let Some(calendar) = calendar else {
        return Age::Unknown;
    };
    let activity = capability.as_str() == SESSION_ACTIVITY;
    // A calendar-bounded trigger lane (`D1`) is not intraday: plain age.
    let trigger_lane =
        bar_timeframe(capability) == Some(trigger_tf) && interval_ns(trigger_tf).is_some();
    if activity || trigger_lane {
        match session_opened(calendar, view.market, from, now) {
            None => return Age::Unknown,
            Some(true) => return Age::PriorSession,
            Some(false) => {}
        }
    }
    if activity {
        match activity_is_current(view.facts.get(capability), calendar, view.market, now) {
            None => return Age::Unknown,
            Some(false) => return Age::PriorSession,
            Some(true) => {}
        }
    }
    // Another market's calendar measures no age (`session_elapsed_ns`).
    session_elapsed_ns(calendar, view.market, from, now).map_or(Age::Unknown, Age::Session)
}

/// Whether a regular session opened in `(from, to]`: its open is after the
/// instant and not after the decision. `None` when the calendar does not know
/// a day on the way.
fn session_opened(
    calendar: &dyn MarketCalendar,
    market: MarketId,
    from: i64,
    to: i64,
) -> Option<bool> {
    let tz = market_tz(market);
    let last = local_datetime(to, tz).date_naive();
    let mut date = local_datetime(from, tz).date_naive();
    loop {
        if let Some(session) = session_interval(Timeframe::D1, calendar, date).ok()?
            && from < session.start_ns
            && session.start_ns <= to
        {
            return Some(true);
        }
        if date >= last {
            return Some(false);
        }
        date = date.checked_add_days(Days::new(1))?;
    }
}

/// Whether a `SESSION.ACTIVITY` fact describes the decision instant's session:
/// its `session_start_ns` (scale 0) is the regular open of `now`'s local date.
/// `None` when the fact carries no readable `session_start_ns` or the
/// calendar does not know the date; a closed date has no session to match.
fn activity_is_current(
    fact: Option<&NormalizedFact>,
    calendar: &dyn MarketCalendar,
    market: MarketId,
    now: i64,
) -> Option<bool> {
    let start = fact?
        .values
        .get(SESSION_START_KEY)
        .filter(|value| value.scale() == 0)?
        .raw();
    let date = local_datetime(now, market_tz(market)).date_naive();
    let session = session_interval(Timeframe::D1, calendar, date).ok()?;
    Some(session.is_some_and(|session| session.start_ns == start))
}

// ── guard inputs ─────────────────────────────────────────────────────────────

/// The [`EvalInput`] of one candidate, the worst quality among its slots (module doc, "Guard
/// inputs") and the playbook entry kernel's records of its fire slot (CODEMAP A9:
/// `playbook_entry::Verdict::records`, recorded on the decision, never a filter).
fn assemble(
    package: &Package,
    guards: &Guards,
    record: &CandidateRecord,
    context: &Context<'_>,
    judgement: &Judgement,
) -> Result<(EvalInput, Quality, Vec<playbook_entry::Record>), PlanFailure> {
    let mut slots = Vec::with_capacity(guards.bindings.len());
    let mut worst = Quality::Healthy;
    let mut records = Vec::new();
    for (identifier, bound) in &guards.bindings {
        let capability = bound;
        let requirement = package
            .requirements
            .get(capability)
            .ok_or(PlanFailure::Fatal(ScanError::Internal(
                "a bound capability without a requirement",
            )))?;
        let quality = judgement.quality(capability).map_err(PlanFailure::Fatal)?;
        let timeframe = bar_timeframe(capability);
        let slot = match (inputs::source(identifier), timeframe) {
            (Some(InputSource::Scenario), Some(timeframe)) => scenario_slot(
                package,
                identifier,
                capability,
                timeframe,
                requirement,
                record,
                context,
                quality,
                &mut records,
            )?,
            (Some(InputSource::Scenario), None) => {
                return Err(PlanFailure::Fatal(ScanError::Internal(
                    "a candidate-scoped input bound to a capability without bars",
                )));
            }
            (_, Some(timeframe)) => bar_slot(
                identifier,
                capability,
                timeframe,
                requirement,
                context,
                quality,
            )?,
            (_, None) => fact_slot(identifier, capability, context.view, quality),
        };
        worst = worse_of(worst, slot.quality);
        slots.push((identifier.clone(), slot));
    }
    let input = EvalInput::new(slots).map_err(|error| refused(error.code(), error))?;
    Ok((input, worst, records))
}

const fn missing() -> InputSlot {
    InputSlot {
        value: None,
        quality: Quality::Missing,
    }
}

/// The latest completed bar of the capability's lane, when it is the view's
/// own fact for the capability (same interval end and revision) and the lane
/// holds the requirement's `warmup_bars`; `None` when the view reports no bar
/// or the store does not hold that one — an older bar is not a substitute. A
/// store that cannot answer at all is `BAR_STORE_UNFIT`.
fn own_bar<'b>(
    capability: &CapabilityId,
    timeframe: Timeframe,
    requirement: &NormalizedCapabilityRequirement,
    view: &TruthView,
    bars: &'b BarStore,
) -> Result<Option<CompletedBar<'b>>, PlanFailure> {
    let Some(fact) = view.facts.get(capability) else {
        return Ok(None);
    };
    // `u32` always fits `usize` on the 32- and 64-bit targets this builds for.
    let depth = (requirement.warmup_bars as usize).max(1);
    match bars.bars(&view.instrument, timeframe, depth) {
        Ok(_) => {}
        // A window reaching a refused session is missing data, not a store
        // that cannot answer (`bars.rs`, "Refused sessions").
        Err(
            BarsUnavailable::NoInput { .. }
            | BarsUnavailable::Warmup { .. }
            | BarsUnavailable::Refused { .. },
        ) => {
            return Ok(None);
        }
        Err(unfit) => return Err(refused("BAR_STORE_UNFIT", unfit)),
    }
    Ok(bars
        .latest_completed(&view.instrument, timeframe)
        .filter(|latest| {
            latest.provenance.occurred_at_ns == fact.occurred_at_ns
                && latest.provenance.revision == fact.revision
        }))
}

fn bar_slot(
    identifier: &str,
    capability: &CapabilityId,
    timeframe: Timeframe,
    requirement: &NormalizedCapabilityRequirement,
    context: &Context<'_>,
    quality: Quality,
) -> Result<InputSlot, PlanFailure> {
    let Some(latest) = own_bar(
        capability,
        timeframe,
        requirement,
        context.view,
        context.bars,
    )?
    else {
        return Ok(missing());
    };
    let Some(value) =
        bar_field(latest.bar, identifier).map_err(|error| refused("BAR_VALUE_REFUSED", error))?
    else {
        return Ok(missing());
    };
    Ok(InputSlot {
        value: Some(Value::Number(value)),
        quality: worse_of(quality, latest.provenance.quality),
    })
}

/// A candidate-scoped input (module doc, "Guard inputs"): the latest
/// completed trigger-timeframe bar against the candidate's frozen trigger, or
/// a setup pair's entry kernel ([`setup_slot`]).
#[allow(clippy::too_many_arguments)]
fn scenario_slot(
    package: &Package,
    identifier: &str,
    capability: &CapabilityId,
    timeframe: Timeframe,
    requirement: &NormalizedCapabilityRequirement,
    record: &CandidateRecord,
    context: &Context<'_>,
    quality: Quality,
    records: &mut Vec<playbook_entry::Record>,
) -> Result<InputSlot, PlanFailure> {
    let (Some(scenario), Some(ready_at_ns)) = (record.scenario(), record.ready_at_ns()) else {
        return Err(PlanFailure::Fatal(ScanError::Internal(
            "a candidate-scoped input without the candidate's scenario",
        )));
    };
    if MOM_INPUTS.contains(&identifier) {
        return mom_slot(
            package,
            identifier,
            capability,
            timeframe,
            requirement,
            record,
            scenario,
            ready_at_ns,
            context,
            quality,
            records,
        );
    }
    if SETUP_INPUTS.contains(&identifier) {
        return setup_slot(
            package,
            identifier,
            capability,
            timeframe,
            requirement,
            record,
            scenario,
            ready_at_ns,
            context,
            quality,
            records,
        );
    }
    let Some(latest) = own_bar(
        capability,
        timeframe,
        requirement,
        context.view,
        context.bars,
    )?
    else {
        return Ok(missing());
    };
    let trigger = scenario.coordinates().entry();
    let close = latest.bar.close();
    let value = match identifier {
        LEVEL_RESPECT => breakout_geometry::level_respect(close, trigger).map_err(geometry)?,
        RESISTANCE_BREAK => {
            breakout_geometry::resistance_break(close, trigger).map_err(geometry)?
        }
        TRIGGER_LEVEL_BREAK => {
            let Some(touched) = touched_since(context, timeframe, ready_at_ns, trigger)? else {
                return Ok(missing());
            };
            breakout_geometry::trigger_level_break(touched, close, trigger).map_err(geometry)?
        }
        unknown => {
            return Err(refused(
                "SCENARIO_INPUT_UNSUPPORTED",
                format!("the scan evaluates no candidate-scoped input {unknown}"),
            ));
        }
    };
    Ok(InputSlot {
        value: Some(Value::Bool(value)),
        quality: worse_of(quality, latest.provenance.quality),
    })
}

/// A breakout-geometry kernel refused the candidate's prices.
fn geometry(error: stock_data::error::KernelError) -> PlanFailure {
    refused("GEOMETRY_REFUSED", error)
}

/// A setup pair's entry kernel (`plan/impl/STR-31-setups.md` §4,
/// `stock_data::structure::setup_entry`) for one candidate-scoped input:
///
/// | input | value |
/// |---|---|
/// | `setup_needs_rvol` | `true` for a T2 pair — a constant of the pair, supplied `HEALTHY` whatever the bars (without it `NOT setup_needs_rvol` stays undecided and holds every non-T2 guard) |
/// | `setup_arm`, `setup_fire` | the timing's arm and fire verdicts (`setup_entry::arm_fire`) |
/// | `setup_x_broken` | a completed `D1` close under `X × (1 − b)` or a trigger low at or under `H`, since `ready_at` (`setup_entry::x_broken`) |
///
/// The pair is the candidate's structural scope in its package's discovery
/// rule (`DiscoveryRule::pair_of_scope`); `E`, `X`, `H` the scenario's
/// `entry`, `structure_floor` and `stop`; `b` the package's
/// `invalidation_confirm_buffer_bps`. The bars: the trigger lane's completed
/// bars (the view's own latest bar, as every candidate-scoped input reads), the
/// `D1` lane's, and — for what is judged "since `ready_at`" (`setup_x_broken`,
/// T5) — the `M15` lane of completed bars, with a `M1` trigger's bars after
/// its last completed `M15` bar appended (contract v1.5: an `M1` lane holds the
/// current session only). An answer the held bars cannot give is `MISSING`.
#[allow(clippy::too_many_arguments)]
fn setup_slot(
    package: &Package,
    identifier: &str,
    capability: &CapabilityId,
    timeframe: Timeframe,
    requirement: &NormalizedCapabilityRequirement,
    record: &CandidateRecord,
    scenario: &ScenarioEnvelope,
    ready_at_ns: i64,
    context: &Context<'_>,
    quality: Quality,
    records: &mut Vec<playbook_entry::Record>,
) -> Result<InputSlot, PlanFailure> {
    let rule = package
        .ir
        .discovery
        .policy_ref
        .as_ref()
        .and_then(DiscoveryRule::of)
        .ok_or_else(|| {
            refused(
                "SETUP_PAIR_UNKNOWN",
                format!("{identifier} on a package whose discovery rule this build does not know"),
            )
        })?;
    let scope = record.id().structural_scope();
    let (setup, timing) = rule.pair_of_scope(scope).ok_or_else(|| {
        refused(
            "SETUP_PAIR_UNKNOWN",
            format!(
                "{identifier} on {scope}, which is no pair of {}",
                rule.pin()
            ),
        )
    })?;
    // TRADING-PIPELINE §7-3: a support scenario fires by its own timing (a pullback limit at E).
    let timing = stock_strategy::playbook::support_of(scenario.coordinates())
        .map_or(timing, |(_, timing)| timing);
    if identifier == SETUP_NEEDS_RVOL {
        return Ok(InputSlot {
            value: Some(Value::Bool(setup_entry::needs_rvol(timing))),
            quality: Quality::Healthy,
        });
    }
    let Some(latest) = own_bar(
        capability,
        timeframe,
        requirement,
        context.view,
        context.bars,
    )?
    else {
        return Ok(missing());
    };
    let coordinates = scenario.coordinates();
    let (Some(invalidation), Some(hard_stop)) = (coordinates.structure_floor(), coordinates.stop())
    else {
        return Err(refused(
            "SETUP_SCENARIO_INCOMPLETE",
            format!("{identifier} on a scenario without its invalidation line or hard stop"),
        ));
    };
    let buffer_bp = stock_strategy::position_policy_params(&package.ir)
        .ok()
        .and_then(|params| {
            params
                .invalidation_model()
                .map(|v3| v3.invalidation_confirm_buffer_bps())
        })
        .ok_or_else(|| {
            refused(
                "SETUP_SCENARIO_INCOMPLETE",
                format!("{identifier} on a package without the invalidation model"),
            )
        })?;
    let kernel_scenario = setup_entry::Scenario {
        entry: coordinates.entry(),
        invalidation,
        hard_stop,
        ready_at_ns,
        buffer_bp,
    };
    let trigger_lane = completed_lane(context, timeframe)?;
    let d1 = completed_lane(context, Timeframe::D1)?;
    let session = session_position(context, ready_at_ns);
    let since_ready = since_ready_lane(context, timeframe, trigger_lane)?;
    let kernel = |error| refused("SETUP_ENTRY_REFUSED", error);
    // STR-32 WP3: a package pinning SETUP_SCENARIO_FACTORY_V2 arms and fires by
    // its playbook's trigger table (`stock_data::structure::playbook_entry`) —
    // one definition + one confirmation — on the price lane (`timeframe`, the
    // package's `entry.price_tf`) and the confirmation lane (`entry.confirm_tf`).
    if (identifier == SETUP_ARM || identifier == SETUP_FIRE)
        && ScenarioFactory::of(&package.ir) == Ok(ScenarioFactory::SetupV2)
    {
        let Some(verdict) = playbook_verdict(
            package,
            &rule,
            (
                setup,
                timing,
                stock_strategy::playbook::support_of(scenario.coordinates())
                    .map(|(playbook, _)| playbook),
            ),
            record.created().occurred_at_ns(),
            &kernel_scenario,
            trigger_lane,
            d1,
            session,
            context,
        )?
        else {
            return Ok(missing());
        };
        let value = if identifier == SETUP_ARM {
            verdict.arm
        } else {
            records.extend(verdict.records.iter().copied());
            verdict.fire
        };
        return Ok(InputSlot {
            value: Some(Value::Bool(value)),
            quality: worse_of(quality, latest.provenance.quality),
        });
    }
    let value = if identifier == SETUP_X_BROKEN {
        let held = setup_entry::Held {
            trigger: &since_ready[..],
            d1,
            session,
        };
        setup_entry::x_broken(&kernel_scenario, &held).map_err(kernel)?
    } else if identifier == SETUP_HOLD {
        let verdict = hold_verdict(
            package,
            setup,
            timing,
            &kernel_scenario,
            trigger_lane,
            session,
            context.view,
        )?;
        Some(verdict.is_some_and(|verdict| verdict.acts && verdict.press))
    } else {
        let held = setup_entry::Held {
            trigger: if timing == Timing::SignalBar {
                &since_ready[..]
            } else {
                trigger_lane
            },
            d1,
            session,
        };
        setup_entry::arm_fire(timing, &kernel_scenario, &held)
            .map_err(kernel)?
            .map(|verdict| {
                if identifier == SETUP_ARM {
                    verdict.arm
                } else {
                    verdict.fire
                }
            })
    };
    let Some(value) = value else {
        return Ok(missing());
    };
    Ok(InputSlot {
        value: Some(Value::Bool(value)),
        quality: worse_of(quality, latest.provenance.quality),
    })
}

/// A `PB-MOM` candidate's inputs (STR-32 §3, `playbook_entry::Rule::Mom`):
/// `mom_arm` = `mom_fire` = a completed price-lane bar that began at or after
/// the anchor's trigger bar closed at or over `E`, under the rule's chase cap;
/// `mom_x_broken` = `setup_entry::x_broken` (a completed D1 close under
/// `X × (1 − b)` or a price-lane low at or under `H`, since ready). The anchor
/// bar is the one that ended at the candidate's discovery instant (02's
/// `observed_at` = the trigger bar's start + one price bar). `None` = `MISSING`.
#[allow(clippy::too_many_arguments)]
fn mom_slot(
    package: &Package,
    identifier: &str,
    capability: &CapabilityId,
    timeframe: Timeframe,
    requirement: &NormalizedCapabilityRequirement,
    _record: &CandidateRecord,
    scenario: &ScenarioEnvelope,
    ready_at_ns: i64,
    context: &Context<'_>,
    quality: Quality,
    records: &mut Vec<playbook_entry::Record>,
) -> Result<InputSlot, PlanFailure> {
    let Some(latest) = own_bar(
        capability,
        timeframe,
        requirement,
        context.view,
        context.bars,
    )?
    else {
        return Ok(missing());
    };
    let coordinates = scenario.coordinates();
    let (Some(invalidation), Some(hard_stop)) = (coordinates.structure_floor(), coordinates.stop())
    else {
        return Err(refused(
            "MOM_SCENARIO_INCOMPLETE",
            format!("{identifier} on a scenario without its invalidation line or hard stop"),
        ));
    };
    let params = stock_strategy::position_policy_params(&package.ir).ok();
    let model = params
        .as_ref()
        .and_then(|params| params.invalidation_model());
    let (Some(buffer_bp), Some(cushion_ppm)) = (
        model.map(|v3| v3.invalidation_confirm_buffer_bps()),
        model
            .map(|v3| v3.hard_stop_cushion_atr_ppm())
            .filter(|cushion| *cushion > 0),
    ) else {
        return Err(refused(
            "MOM_SCENARIO_INCOMPLETE",
            format!("{identifier} on a package without the invalidation model"),
        ));
    };
    let price = completed_lane(context, timeframe)?;
    let d1 = completed_lane(context, Timeframe::D1)?;
    let session = session_position(context, ready_at_ns);
    let kernel = |error| refused("PLAYBOOK_ENTRY_REFUSED", error);
    let scenario = setup_entry::Scenario {
        entry: coordinates.entry(),
        invalidation,
        hard_stop,
        ready_at_ns,
        buffer_bp,
    };
    let value = if identifier == MOM_X_BROKEN {
        let since = price.partition_point(|bar| bar.ts_ns() < ready_at_ns);
        let held = setup_entry::Held {
            trigger: &price[since..],
            d1,
            session,
        };
        setup_entry::x_broken(&scenario, &held).map_err(kernel)?
    } else {
        // The anchor's trigger bar (02's `MomentumAnchor::observed_at_ns`,
        // frozen on the scenario): it may fire on that very bar.
        let Some(observed) = coordinates.anchor_observed_at_ns() else {
            return Err(refused(
                "MOM_SCENARIO_INCOMPLETE",
                format!("{identifier} on a scenario without its anchor"),
            ));
        };
        let width = interval_ns(timeframe).unwrap_or(60_000_000_000);
        let anchor_bar_ns = observed - width;
        let cushion = i128::from(invalidation.raw()) - i128::from(hard_stop.raw());
        let atr_raw = i64::try_from(cushion * 1_000_000 / i128::from(cushion_ppm))
            .map_err(|_| refused("PLAYBOOK_ENTRY_REFUSED", "the ATR leaves i64"))?;
        let rule = package
            .ir
            .discovery
            .policy_ref
            .as_ref()
            .and_then(DiscoveryRule::of);
        let lines = playbook_entry::Lines {
            entry: coordinates.entry(),
            invalidation,
            hard_stop,
            atr: Price::new(atr_raw, coordinates.entry().scale())
                .map_err(|error| refused("PLAYBOOK_ENTRY_REFUSED", error))?,
            ready_at_ns,
            // A momentum anchor has no setup detection: PB-BRK-PB is not its rule.
            detected_at_ns: ready_at_ns,
            buffer_bp,
            chase_bp: rule
                .and_then(DiscoveryRule::entry_archetype)
                .map_or(0, |archetype| archetype.cap_bp()),
        };
        let lanes = playbook_entry::Lanes {
            price,
            confirm: &[],
            d1,
            session,
        };
        match playbook_entry::decide(playbook_entry::Rule::Mom { anchor_bar_ns }, &lines, &lanes)
            .map_err(kernel)?
        {
            Some(verdict) if identifier == MOM_ARM => Some(verdict.arm),
            Some(verdict) => {
                records.extend(verdict.records.iter().copied());
                Some(verdict.fire)
            }
            None => None,
        }
    };
    let Some(value) = value else {
        return Ok(missing());
    };
    Ok(InputSlot {
        value: Some(Value::Bool(value)),
        quality: worse_of(quality, latest.provenance.quality),
    })
}

/// The playbook trigger table's verdict for a V2 candidate (STR-32 §2, §0-1):
/// the pair's playbook picks the rule (PB-PULL on T4 rests at `E`, on another
/// timing waits for the M5 reclaim; PB-BRK one M1 close over `E`; PB-RET the
/// M5 retest hold; PB-REV the reclaim; PB-EVT its STR-31 timing); the D1 ATR
/// is read back from the scenario's cushion `X − H` (the factory's
/// `hard_stop_cushion_atr` × ATR, rounded up — the profile ladder reads it the
/// same way); the chase cap is the rule's archetype's (0 on T4). The
/// confirmation lane is cut to the current regular session after ready. `None`
/// = the bars cannot decide. A BRK pair whose breakout a D1 close confirmed
/// trades as PB-BRK-PB (`playbook_entry::breakout_confirmed`).
/// STR-32 §2 PB-BRK-PB: whether the setup pair `(setup, timing)` trades after its breakout — a
/// PB-BRK pair over whose `entry` a completed D1 bar that began at or after `detected_at_ns`
/// closed (`playbook_entry::breakout_confirmed`). `detected_at_ns` is the pair's detection
/// instant (its day's session completion, the candidate's creation): the one instant the
/// scan's trigger, the planner's card, discovery's scenario stage and the desk all read, so
/// a scenario composed after the breakout (`SetupStage::AfterBreakout`) also fires by the
/// PB-BRK-PB rule (lead 46 pre-install review 3). A breakout after the scenario was attached
/// keeps the PB-BRK scenario's `X`/`H` — the lifecycle has no revision yet.
pub fn after_breakout(
    setup: &str,
    timing: Timing,
    entry: Price,
    detected_at_ns: i64,
    d1: &[Bar],
) -> bool {
    stock_strategy::playbook::of_pair(setup, timing) == Some(Playbook::Brk)
        && playbook_entry::breakout_confirmed(entry, detected_at_ns, d1)
}

#[allow(clippy::too_many_arguments)]
fn playbook_verdict(
    package: &Package,
    rule: &DiscoveryRule,
    (setup, timing, support): (&'static str, Timing, Option<Playbook>),
    detected_at_ns: i64,
    scenario: &setup_entry::Scenario,
    price: &[Bar],
    d1: &[Bar],
    session: Option<setup_entry::SessionPosition>,
    context: &Context<'_>,
) -> Result<Option<playbook_entry::Verdict>, PlanFailure> {
    let kernel = |error| refused("PLAYBOOK_ENTRY_REFUSED", error);
    // TRADING-PIPELINE §7-3: a support scenario fires by its own playbook (a PB-PULL limit at its
    // E), never the pair's — and is no breakout to confirm.
    let playbook = support.or_else(|| stock_strategy::playbook::of_pair(setup, timing));
    let entry_rule = match playbook {
        Some(Playbook::Pull) if timing == Timing::LimitAtLine => playbook_entry::Rule::PullLimit,
        Some(Playbook::Pull) => playbook_entry::Rule::PullReclaim,
        // STR-32 §2 PB-BRK-PB: once a D1 close confirmed the breakout, the pair
        // waits for its first pullback and the M5 reclaim instead of chasing
        // the run ([`after_breakout`], from the detection instant).
        Some(Playbook::Brk | Playbook::BrkPb)
            if support.is_none()
                && after_breakout(setup, timing, scenario.entry, detected_at_ns, d1) =>
        {
            playbook_entry::Rule::BrkPb
        }
        Some(Playbook::Brk | Playbook::BrkPb) => playbook_entry::Rule::Brk,
        Some(Playbook::Ret) => playbook_entry::Rule::Ret,
        Some(Playbook::Rev) => playbook_entry::Rule::Rev,
        Some(Playbook::Evt) => playbook_entry::Rule::Evt(timing),
        Some(Playbook::Mom) | None => {
            return Err(refused(
                "PLAYBOOK_UNKNOWN",
                format!("{setup} {} has no setup playbook", timing.code()),
            ));
        }
    };
    let cushion_ppm = stock_strategy::position_policy_params(&package.ir)
        .ok()
        .and_then(|params| {
            params
                .invalidation_model()
                .map(|v3| v3.hard_stop_cushion_atr_ppm())
        })
        .filter(|cushion| *cushion > 0)
        .ok_or_else(|| {
            refused(
                "SETUP_SCENARIO_INCOMPLETE",
                "a V2 package without its hard_stop_cushion_atr",
            )
        })?;
    let cushion = i128::from(scenario.invalidation.raw()) - i128::from(scenario.hard_stop.raw());
    let atr_raw = i64::try_from(cushion * 1_000_000 / i128::from(cushion_ppm))
        .map_err(|_| refused("PLAYBOOK_ENTRY_REFUSED", "the ATR leaves i64"))?;
    let atr = Price::new(atr_raw, scenario.entry.scale())
        .map_err(|error| refused("PLAYBOOK_ENTRY_REFUSED", error))?;
    let chase_bp = match timing {
        Timing::LimitAtLine => 0,
        _ => rule
            .entry_archetype()
            .map_or(0, |archetype| archetype.cap_bp()),
    };
    // KR and US confirm alike on the confirmation lane (both markets' M1 and M5
    // from the REST minute tape since lead 6e 2026-10-14 decision 3).
    let confirm_all = completed_lane(
        context,
        package.ir.entry.confirm_tf.unwrap_or(Timeframe::M5),
    )?;
    let since = session.map_or(i64::MAX, |session| {
        session.open_ns.max(scenario.ready_at_ns)
    });
    let start = confirm_all.partition_point(|bar| bar.ts_ns() < since);
    let lines = playbook_entry::Lines {
        entry: scenario.entry,
        invalidation: scenario.invalidation,
        hard_stop: scenario.hard_stop,
        atr,
        ready_at_ns: scenario.ready_at_ns,
        detected_at_ns,
        buffer_bp: scenario.buffer_bp,
        chase_bp,
    };
    let lanes = playbook_entry::Lanes {
        price,
        confirm: &confirm_all[start..],
        d1,
        session,
    };
    playbook_entry::decide(entry_rule, &lines, &lanes).map_err(kernel)
}

/// The T4 entry hold of one candidate (`plan/impl/STR-31-setups.md` v1.15-b
/// §4 'T4 entry hold').
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HoldVerdict {
    /// A ladder profile with `entry_hold = ON` governs the pair in the view's
    /// market: the verdict holds leg 1 (else it is only noted).
    pub(crate) acts: bool,
    /// The session pressed: `hold_pressure` ∧ a decided RVOL at or above the
    /// package's `anticipatory_rvol_min`.
    pub(crate) press: bool,
    /// The session RVOL was undecided: not judged (`press` false).
    pub(crate) unjudged: bool,
}

/// [`hold_verdict`] for a candidate's scenario, from the view's own lanes —
/// what [`entry_intent`] notes on a fire. `None` = not a T4 setup pair.
fn hold_of(
    package: &Package,
    record: &CandidateRecord,
    scenario: &ScenarioEnvelope,
    context: &Context<'_>,
) -> Result<Option<HoldVerdict>, PlanFailure> {
    let Some(rule) = package
        .ir
        .discovery
        .policy_ref
        .as_ref()
        .and_then(DiscoveryRule::of)
    else {
        return Ok(None);
    };
    let Some((setup, timing)) = rule.pair_of_scope(record.id().structural_scope()) else {
        return Ok(None);
    };
    let timing = stock_strategy::playbook::support_of(scenario.coordinates())
        .map_or(timing, |(_, timing)| timing);
    if timing != Timing::LimitAtLine {
        return Ok(None);
    }
    let coordinates = scenario.coordinates();
    let (Some(invalidation), Some(hard_stop)) = (coordinates.structure_floor(), coordinates.stop())
    else {
        return Ok(None);
    };
    let Some(ready_at_ns) = record.ready_at_ns() else {
        return Ok(None);
    };
    let Some(buffer_bp) = stock_strategy::position_policy_params(&package.ir)
        .ok()
        .and_then(|params| {
            params
                .invalidation_model()
                .map(|v3| v3.invalidation_confirm_buffer_bps())
        })
    else {
        return Ok(None);
    };
    let kernel_scenario = setup_entry::Scenario {
        entry: coordinates.entry(),
        invalidation,
        hard_stop,
        ready_at_ns,
        buffer_bp,
    };
    let trigger_lane = completed_lane(context, Timeframe::M15)?;
    let session = session_position(context, ready_at_ns);
    hold_verdict(
        package,
        setup,
        timing,
        &kernel_scenario,
        trigger_lane,
        session,
        context.view,
    )
}

/// The T4 entry hold (`plan/impl/STR-31-setups.md` v1.15-b §4): the session's
/// completed trigger bars at or after ready and its open, the approach zone
/// `E + zone × ATR` (ATR = the scenario's own, its cushion `X − H` ÷ the
/// package's `hard_stop_cushion_atr`; zone = the governing profile's
/// `hold_zone_atr`, 1 ATR outside a profile), `n` = the package's
/// `anticipatory_confirm_bars`, the RVOL bar = its `anticipatory_rvol_min`.
/// `None` = not a T4 pair, or a package without the §4-1 ladder grammar.
#[allow(clippy::too_many_arguments)]
fn hold_verdict(
    package: &Package,
    setup: &str,
    timing: Timing,
    scenario: &setup_entry::Scenario,
    trigger_lane: &[Bar],
    session: Option<setup_entry::SessionPosition>,
    view: &TruthView,
) -> Result<Option<HoldVerdict>, PlanFailure> {
    if timing != Timing::LimitAtLine {
        return Ok(None);
    }
    let Ok(PositionPolicyParams::Ladder(ladder)) =
        stock_strategy::position_policy_params(&package.ir)
    else {
        return Ok(None);
    };
    let profile = ladder
        .profile()
        .filter(|profile| profile.governs(setup, timing, view.market));
    let acts = profile.is_some_and(|profile| profile.entry_hold() == EntryHold::On);
    let zone_ppm = profile.map_or(1_000_000, |profile| profile.hold_zone_atr_ppm());
    let cushion_ppm = ladder.v3().hard_stop_cushion_atr_ppm();
    let x = i128::from(scenario.invalidation.raw());
    let h = i128::from(scenario.hard_stop.raw());
    if cushion_ppm == 0 || x <= h {
        return Ok(None);
    }
    let zone_raw = (x - h) * i128::from(zone_ppm) / i128::from(cushion_ppm);
    let zone = Price::new(
        i64::try_from(zone_raw).map_err(|_| refused("SETUP_HOLD_REFUSED", "zone overflow"))?,
        scenario.invalidation.scale(),
    )
    .map_err(|error| refused("SETUP_HOLD_REFUSED", error))?;
    let from = session.map(|session| session.open_ns.max(scenario.ready_at_ns));
    let bars: Vec<Bar> = match from {
        Some(from) => trigger_lane
            .iter()
            .filter(|bar| bar.ts_ns() >= from)
            .copied()
            .collect(),
        None => Vec::new(),
    };
    let pressed =
        setup_entry::hold_pressure(scenario, ladder.anticipatory_confirm_bars(), zone, &bars)
            .map_err(|error| refused("SETUP_HOLD_REFUSED", error))?;
    let rvol = view
        .facts
        .get(&CapabilityId(SESSION_ACTIVITY.to_owned()))
        .and_then(|fact| fact.values.get("tick_rvol"))
        .copied();
    let (press, unjudged) = match rvol {
        Some(rvol) => {
            let scale = 10_i128.pow(u32::from(rvol.scale()));
            let at_least = i128::from(rvol.raw()) * 1_000_000
                >= i128::from(ladder.anticipatory_rvol_min_ppm()) * scale;
            (pressed && at_least, false)
        }
        None => (false, true),
    };
    Ok(Some(HoldVerdict {
        acts,
        press,
        unjudged,
    }))
}

/// Every completed bar the store holds of `timeframe` for the view's
/// instrument, oldest first; empty when the lane has no input yet, is warming
/// up or reaches a refused session (an unknown the kernel answers `None` on).
fn completed_lane<'b>(
    context: &Context<'b>,
    timeframe: Timeframe,
) -> Result<&'b [Bar], PlanFailure> {
    let instrument = &context.view.instrument;
    let held = context.bars.completed_len(instrument, timeframe);
    if held == 0 {
        return Ok(&[]);
    }
    match context.bars.bars(instrument, timeframe, held) {
        Ok(series) => Ok(series),
        Err(
            BarsUnavailable::NoInput { .. }
            | BarsUnavailable::Warmup { .. }
            | BarsUnavailable::Refused { .. },
        ) => Ok(&[]),
        Err(unfit) => Err(refused("BAR_STORE_UNFIT", unfit)),
    }
}

/// The bars a setup judges "since `ready_at`" on: the trigger lane itself,
/// except for an `M1` trigger — the `M15` lane of completed bars, then the
/// `M1` bars that began at or after the end of the last of them (contract
/// v1.5).
fn since_ready_lane<'b>(
    context: &Context<'b>,
    timeframe: Timeframe,
    trigger_lane: &'b [Bar],
) -> Result<Cow<'b, [Bar]>, PlanFailure> {
    if timeframe != Timeframe::M1 {
        return Ok(Cow::Borrowed(trigger_lane));
    }
    let m15 = completed_lane(context, Timeframe::M15)?;
    let width = interval_ns(Timeframe::M15).ok_or(PlanFailure::Fatal(ScanError::Internal(
        "the M15 interval has no fixed width",
    )))?;
    let after = m15.last().map(|bar| bar.ts_ns().saturating_add(width));
    let mut merged = m15.to_vec();
    merged.extend(
        trigger_lane
            .iter()
            .filter(|bar| after.is_none_or(|end| bar.ts_ns() >= end))
            .copied(),
    );
    Ok(Cow::Owned(merged))
}

/// The regular session the decision instant falls in, and its place among
/// the sessions that opened at or after `ready_at_ns` (`setup_entry::
/// SessionPosition`) — the calendar's answer; `None` outside a regular
/// session or without one.
fn session_position(
    context: &Context<'_>,
    ready_at_ns: i64,
) -> Option<setup_entry::SessionPosition> {
    let calendar = context.calendar?;
    let now = context.at.decision_at_ns();
    let tz = market_tz(context.view.market);
    let today = local_datetime(now, tz).date_naive();
    let session = session_interval(Timeframe::D1, calendar, today).ok()??;
    if !(session.start_ns <= now && now < session.end_ns) {
        return None;
    }
    let mut day = local_datetime(ready_at_ns, tz).date_naive();
    let mut after_ready = 0_u32;
    while day <= today {
        if let Ok(Some(opened)) = session_interval(Timeframe::D1, calendar, day)
            && opened.start_ns >= ready_at_ns
        {
            after_ready = after_ready.saturating_add(1);
        }
        day = day.succ_opt()?;
    }
    Some(setup_entry::SessionPosition {
        open_ns: session.start_ns,
        after_ready,
    })
}

/// Whether a completed bar of the lane that began at or after `ready_at_ns`
/// reached the trigger (`breakout_geometry::touched` over their highs).
/// `None` when none of them did and the lane no longer holds every bar since
/// `ready_at_ns` — its oldest bar began after it — so a touch may have left
/// the window: the answer is unknown.
fn touched_since(
    context: &Context<'_>,
    timeframe: Timeframe,
    ready_at_ns: i64,
    trigger: Price,
) -> Result<Option<bool>, PlanFailure> {
    let instrument = &context.view.instrument;
    let held = context.bars.completed_len(instrument, timeframe);
    let series = context
        .bars
        .bars(instrument, timeframe, held)
        .map_err(|unfit| refused("BAR_STORE_UNFIT", unfit))?;
    let reached = breakout_geometry::touched(
        series
            .iter()
            .filter(|bar| bar.ts_ns() >= ready_at_ns)
            .map(Bar::high),
        trigger,
    )
    .map_err(geometry)?;
    let covered = series
        .first()
        .is_some_and(|oldest| oldest.ts_ns() <= ready_at_ns);
    Ok((reached || covered).then_some(reached))
}

/// A bar field by its guard identifier (`registry::inputs` `Bar` rows).
fn bar_field(bar: &Bar, identifier: &str) -> Result<Option<Fixed>, DomainError> {
    Ok(match identifier {
        "open" => Some(bar.open()),
        "high" => Some(bar.high()),
        "low" => Some(bar.low()),
        "close" => Some(bar.close()),
        "volume" => Some(Fixed::new(bar.volume(), 0)?),
        "turnover" => match bar.turnover() {
            Some(turnover) => Some(Fixed::new(turnover, bar.price_scale())?),
            None => None,
        },
        _ => None,
    })
}

fn fact_slot(
    identifier: &str,
    capability: &CapabilityId,
    view: &TruthView,
    quality: Quality,
) -> InputSlot {
    let value = view
        .facts
        .get(capability)
        .and_then(|fact| fact_value(fact, identifier, capability));
    match value {
        Some(value) => InputSlot {
            value: Some(value),
            quality,
        },
        None => missing(),
    }
}

/// The datum keyed by the identifier, typed by the map that holds it; for a
/// capability exactly one identifier binds to, the fact's only datum.
fn fact_value(fact: &NormalizedFact, identifier: &str, capability: &CapabilityId) -> Option<Value> {
    let number = |value: &Fixed| Value::Number(*value);
    let code = |text: &String| Value::Code(text.clone());
    let flag = |flag: &bool| Value::Bool(*flag);
    let keyed = fact
        .values
        .get(identifier)
        .map(number)
        .or_else(|| fact.codes.get(identifier).map(code))
        .or_else(|| fact.flags.get(identifier).map(flag));
    if keyed.is_some() {
        return keyed;
    }
    if fact.values.len() + fact.codes.len() + fact.flags.len() == 1 && sole_identifier(capability) {
        return fact
            .values
            .values()
            .next()
            .map(number)
            .or_else(|| fact.codes.values().next().map(code))
            .or_else(|| fact.flags.values().next().map(flag));
    }
    None
}

/// Whether exactly one guard identifier binds to `capability`: every
/// `FEATURE.<id>` (its id is the identifier), and a registry capability with
/// one row in `registry::inputs::BINDINGS`.
fn sole_identifier(capability: &CapabilityId) -> bool {
    if capability.split().0 == FEATURE_FAMILY {
        return true;
    }
    BINDINGS
        .iter()
        .filter(|(_, source)| {
            matches!(source, InputSource::Capability(id) if *id == capability.as_str())
        })
        .count()
        == 1
}

// ── rows ─────────────────────────────────────────────────────────────────────

/// `fact:<route>:<instrument>:<occurred_at_ns>:<revision>:<sha256>` over
/// every field `NormalizedFact::same_datum` compares (module doc).
pub(crate) fn fact_event_id(fact: &NormalizedFact) -> Result<EventId, RuntimeError> {
    EventId::new(format!(
        "fact:{}:{}:{}:{}:{}",
        fact.route,
        fact.instrument,
        fact.occurred_at_ns,
        fact.revision,
        hex::encode(super::identity::fact_digest(fact))
    ))
}

/// `NotSupplied`, and a `HEALTHY` slot without a value, are `MISSING`.
const fn reason_quality(reason: &UndecidableReason) -> Quality {
    match reason.quality_or_missing {
        QualityOrMissing::NotSupplied | QualityOrMissing::NoValue(Quality::Healthy) => {
            Quality::Missing
        }
        QualityOrMissing::NoValue(quality) | QualityOrMissing::Unhealthy(quality) => quality,
    }
}

fn undecidable_quality(reasons: &[UndecidableReason]) -> Quality {
    reasons
        .iter()
        .map(reason_quality)
        .fold(Quality::Healthy, worse_of)
}

fn undecidable_condition(reasons: &[UndecidableReason]) -> String {
    let inputs: Vec<String> = reasons
        .iter()
        .map(|reason| format!("{}={}", reason.input, reason_quality(reason).code()))
        .collect();
    format!("undecidable inputs: {}", inputs.join(", "))
}

/// The guard whose `False` kept the entry waiting: the arm guard first.
fn false_guard(guards: &Guards, decision: &EntryDecision) -> Result<String, PlanFailure> {
    let (guard, program) = if *decision.can_arm() == Verdict::False {
        (Guard::CanArm, guards.programs.can_arm())
    } else if *decision.can_trigger() == Verdict::False {
        (Guard::CanTrigger, guards.programs.can_trigger())
    } else {
        return Err(PlanFailure::Fatal(ScanError::Internal(
            "a wait without a false arm or trigger guard",
        )));
    };
    Ok(format!("{}: {}", guard.field(), program.source()))
}

/// The invalidation guard that held and closed the candidate.
fn invalidation_guard(guards: &Guards) -> Result<String, PlanFailure> {
    let program = guards
        .programs
        .invalidate()
        .ok_or(PlanFailure::Fatal(ScanError::Internal(
            "an invalidation without an invalidation guard",
        )))?;
    Ok(format!(
        "{}: {}",
        Guard::Invalidate.field(),
        program.source()
    ))
}

/// One §15 row of the package (`CODE: message` on refusal).
fn no_trade(
    package: &Package,
    record: &CandidateRecord,
    at: &Pit4,
    reason: NoTradeReason,
    evidence_refs: Vec<String>,
    data_quality: Quality,
    missing_condition: String,
) -> Result<Box<NoTradeRecord>, String> {
    let instrument_id = InstrumentId::new(record.id().instrument_id())
        .map_err(|error| format!("NO_TRADE_REFUSED: {error}"))?;
    NoTradeRecord::new(NoTradeRecordDraft {
        candidate_id: record.id().clone(),
        instrument_id,
        decided_at: *at,
        counterfactual: Counterfactual::Policy,
        reasons: vec![reason],
        evidence_refs,
        data_quality,
        strategy_package: package.no_trade_pin.clone(),
        missing_condition: Some(missing_condition),
        capital_denial: None,
        competing_opportunity: None,
        order_ref: None,
    })
    .map(Box::new)
    .map_err(|error| format!("NO_TRADE_REFUSED: {error}"))
}

/// The `EXPIRED` row of a candidate whose TTL has passed.
fn expiry_row(
    package: &Package,
    record: &CandidateRecord,
    at: &Pit4,
    evidence_refs: Vec<String>,
    data_quality: Quality,
) -> Result<Box<NoTradeRecord>, ScanError> {
    let expiry_at_ns = record
        .scenario()
        .map(|scenario| scenario.coordinates().expiry_at_ns())
        .ok_or(ScanError::Internal("an expiry without a scenario"))?;
    let condition = format!(
        "scenario.coordinates.expiry: {} at {expiry_at_ns}",
        package.ir.scenario.coordinates.expiry
    );
    no_trade(
        package,
        record,
        at,
        NoTradeReason::Expired,
        evidence_refs,
        data_quality,
        condition,
    )
    .map_err(ScanError::RowRefused)
}

// ── entry intents and tape links ─────────────────────────────────────────────

fn entry_intent(
    package: &Package,
    record: &CandidateRecord,
    scenario: &ScenarioEnvelope,
    read: &ReadSet,
    context: &Context<'_>,
    cursor: &mut u64,
    records: &[playbook_entry::Record],
) -> Result<EntryIntentDraft, PlanFailure> {
    let source = DraftSource {
        strategy_id: package.ir.identity.strategy_id.as_str(),
        version: package.ir.identity.version.as_str(),
        package_hash: package.package_hash.as_str(),
        position_policy_version: package.ir.position_policy.version.as_str(),
        abi: &package.abi,
        fact_ids: &read.fact_ids,
        read_digest: read.digest.as_str(),
        decided_at_ns: context.at.decision_at_ns(),
        delivery_seq: context.view.delivery_seq,
    };
    let (mut draft, last) = draft_for(record, scenario, &source, *cursor)?;
    *cursor = last;
    // §19 ④: read before the trigger clears the marker.
    if watching(record) {
        draft.notes.push((WATCH_PROMOTED_ON_RESCORE, 1));
    }
    if let Some(verdict) = hold_of(package, record, scenario, context)? {
        if verdict.press {
            draft.notes.push((SETUP_PRESS, 1));
        }
        if verdict.unjudged {
            draft.notes.push((SETUP_HOLD_UNJUDGED, 1));
        }
    }
    // CODEMAP A9: the playbook entry kernel's records of the fire (`close_location_ppm`,
    // `brk_pb`, `volume_climax`, …) — recorded on the decision, never a filter.
    for &(label, value) in records {
        if !draft.notes.iter().any(|(known, _)| *known == label) {
            draft.notes.push((label, i128::from(value)));
        }
    }
    Ok(draft)
}

/// What an entry decision's draft is built from — flat values, so a reader
/// that previews a decision (the gate preview, `plan::judge_one`) drafts
/// exactly what the trigger drafts: the package's identity and ABI, the read
/// set the decision read, its instant and the view's delivery sequence.
pub(crate) struct DraftSource<'a> {
    /// `ir.identity.strategy_id`.
    pub(crate) strategy_id: &'a str,
    /// `ir.identity.version`.
    pub(crate) version: &'a str,
    /// The package hash the pin names.
    pub(crate) package_hash: &'a str,
    /// `ir.position_policy.version`.
    pub(crate) position_policy_version: &'a str,
    /// The package ABI: the decision fingerprint's first input.
    pub(crate) abi: &'a SemanticAbiV1,
    /// The read set's fact ids, in its order — the root link's provenance.
    pub(crate) fact_ids: &'a [EventId],
    /// The read set's digest.
    pub(crate) read_digest: &'a str,
    /// The decision instant.
    pub(crate) decided_at_ns: i64,
    /// The view's delivery sequence: each item's `source_seq`.
    pub(crate) delivery_seq: u64,
}

/// What the gate preview drafts a waiting candidate from ([`draft_for`]): the
/// package identity and the read set of the candidate's latest decision that
/// waited — owned, so it outlives the tick's views. The hook takes the ABI
/// from the active set ([`PreviewSource::draft_source`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PreviewSource {
    /// `ir.identity.strategy_id`.
    pub(crate) strategy_id: String,
    /// `ir.identity.version`.
    pub(crate) version: String,
    /// The package hash.
    pub(crate) package_hash: String,
    /// `ir.position_policy.version`.
    pub(crate) position_policy_version: String,
    /// The read set's fact ids, in its order.
    pub(crate) fact_ids: Vec<EventId>,
    /// The read set's digest.
    pub(crate) read_digest: String,
    /// The waiting decision's instant.
    pub(crate) decided_at_ns: i64,
    /// The view's delivery sequence.
    pub(crate) delivery_seq: u64,
}

impl PreviewSource {
    fn of(package: &Package, read: &ReadSet, context: &Context<'_>) -> PreviewSource {
        PreviewSource {
            strategy_id: package.ir.identity.strategy_id.clone(),
            version: package.ir.identity.version.clone(),
            package_hash: package.package_hash.clone(),
            position_policy_version: package.ir.position_policy.version.clone(),
            fact_ids: read.fact_ids.clone(),
            read_digest: read.digest.clone(),
            decided_at_ns: context.at.decision_at_ns(),
            delivery_seq: context.view.delivery_seq,
        }
    }

    /// The [`DraftSource`] of this source over `abi`, the package's.
    pub(crate) fn draft_source<'a>(&'a self, abi: &'a SemanticAbiV1) -> DraftSource<'a> {
        DraftSource {
            strategy_id: &self.strategy_id,
            version: &self.version,
            package_hash: &self.package_hash,
            position_policy_version: &self.position_policy_version,
            abi,
            fact_ids: &self.fact_ids,
            read_digest: &self.read_digest,
            decided_at_ns: self.decided_at_ns,
            delivery_seq: self.delivery_seq,
        }
    }
}

/// Whether `record` waits for its entry — `SCENARIO_READY`, `WATCH` or
/// `ARMED`: the candidates the gate preview judges
/// ([`ScanRuntime::preview_source`], `gate_preview.rs`).
pub(crate) fn waits_for_entry(record: &CandidateRecord) -> bool {
    record.state() == CandidateState::ScenarioReady
        && matches!(record.entry(), Some(EntryState::Watch | EntryState::Armed))
}

/// The entry draft of `record`'s trigger on `scenario` (module doc, "Tape
/// links"), its three items keyed from `seq + 1`: the draft and the last
/// sequence value its items took. Pure — no registry, no journal, no cursor
/// of the scan's: the trigger ([`entry_intent`]) writes the returned value
/// back, a preview drops it.
///
/// # Errors
///
/// [`PlanFailure::Package`] — `NO_MARKET_FACT` (the decision read no market
/// fact), `POSITION_PIN_REFUSED`, `DECISION_STEP_REFUSED`;
/// [`PlanFailure::Fatal`] when the sequence runs out.
pub(crate) fn draft_for(
    record: &CandidateRecord,
    scenario: &ScenarioEnvelope,
    source: &DraftSource<'_>,
    seq: u64,
) -> Result<(EntryIntentDraft, u64), PlanFailure> {
    if source.fact_ids.is_empty() {
        return Err(refused(
            "NO_MARKET_FACT",
            "the decision read no market fact",
        ));
    }
    let pin = PositionPin::new(
        source.strategy_id.to_string(),
        source.package_hash.to_string(),
        source.version.to_string(),
        scenario.scenario_id().to_string(),
        scenario.revision(),
        source.position_policy_version.to_string(),
        entry_decision_id(record.id().as_str(), source.decided_at_ns),
        source.strategy_id.to_string(),
    )
    .map_err(|error| refused("POSITION_PIN_REFUSED", error))?;
    let mut cursor = seq;
    let (decision, links) = entry_prefix(
        source.fact_ids.to_vec(),
        entry_links(record.id().as_str(), scenario, source.decided_at_ns),
        &stock_domain::fingerprint::compute(source.abi, source.read_digest),
        source.delivery_seq,
        &mut cursor,
    )?;
    Ok((
        EntryIntentDraft {
            candidate_id: record.id().clone(),
            scenario: scenario.clone(),
            pin,
            decision,
            links,
            notes: Vec::new(),
        },
        cursor,
    ))
}

/// The arm's tape link, a root `CANDIDATE_TRANSITION` of its own (module doc,
/// "Tape links").
fn arm_link(
    package: &Package,
    record: &CandidateRecord,
    read: &ReadSet,
    context: &Context<'_>,
    cursor: &mut u64,
) -> Result<TapeLink, PlanFailure> {
    let market_fact_ids = decision_facts(read)?;
    let id = format!("entry-arm:{}@{}", record.id(), context.at.decision_at_ns());
    let item = keyed_item(
        StepKind::CandidateTransition,
        id,
        EventPayloadKind::Candidate,
        &fingerprint(package, read),
        context.view.delivery_seq,
        cursor,
    )?;
    Ok(TapeLink::new(None, market_fact_ids, item))
}

/// `entry:<candidate_id>@<decision_at_ns>`: the pin's `entry_decision_id` and
/// the `ENTRY_PM_INTENT` item id.
fn entry_decision_id(candidate_id: &str, decided_at_ns: i64) -> String {
    format!("entry:{candidate_id}@{decided_at_ns}")
}

/// What a root link names: the read set's fact ids. A decision that read
/// none has no provenance.
fn decision_facts(read: &ReadSet) -> Result<Vec<EventId>, PlanFailure> {
    if read.fact_ids.is_empty() {
        return Err(refused(
            "NO_MARKET_FACT",
            "the decision read no market fact",
        ));
    }
    Ok(read.fact_ids.clone())
}

/// `decision_semantic_fingerprint.v1(package ABI, read-set digest)`.
fn fingerprint(package: &Package, read: &ReadSet) -> String {
    stock_domain::fingerprint::compute(&package.abi, &read.digest)
}

/// The three prefix links of an entry decision: kind, item id, payload class
/// (module doc, "Tape links").
fn entry_links(
    candidate_id: &str,
    scenario: &ScenarioEnvelope,
    decided_at_ns: i64,
) -> [(StepKind, String, EventPayloadKind); 3] {
    [
        (
            StepKind::CandidateTransition,
            format!("{candidate_id}@{decided_at_ns}"),
            EventPayloadKind::Candidate,
        ),
        (
            StepKind::ScenarioRevision,
            format!(
                "{}@{}@{decided_at_ns}",
                scenario.scenario_id(),
                scenario.revision()
            ),
            EventPayloadKind::Scenario,
        ),
        (
            StepKind::EntryPmIntent,
            entry_decision_id(candidate_id, decided_at_ns),
            EventPayloadKind::Scenario,
        ),
    ]
}

/// One link's item, keyed by the next sequence value (module doc, "Tape
/// links").
fn keyed_item(
    kind: StepKind,
    id: String,
    payload: EventPayloadKind,
    fingerprint: &str,
    source_seq: u64,
    cursor: &mut u64,
) -> Result<StepItem, PlanFailure> {
    *cursor = cursor
        .checked_add(1)
        .ok_or(PlanFailure::Fatal(ScanError::SeqExhausted))?;
    let ordering = OrderingKey {
        engine_delivery_seq: *cursor,
        priority_class: payload.priority_class().as_u8(),
        source_seq,
        stable_id: id.clone(),
    };
    StepItem::new(kind, id, fingerprint, ordering, Vec::new())
        .map_err(|error| refused("DECISION_STEP_REFUSED", error))
}

/// The prefix `links` form, keyed in order, as the path a draft carries and
/// as its tape links: one set of items, the first link a root naming
/// `market_fact_ids`, each later one caused by the one before it.
fn entry_prefix(
    market_fact_ids: Vec<EventId>,
    links: [(StepKind, String, EventPayloadKind); 3],
    fingerprint: &str,
    source_seq: u64,
    cursor: &mut u64,
) -> Result<(DecisionStep, Vec<TapeLink>), PlanFailure> {
    let mut items = Vec::with_capacity(links.len());
    for (kind, id, payload) in links {
        items.push(keyed_item(
            kind,
            id,
            payload,
            fingerprint,
            source_seq,
            cursor,
        )?);
    }
    let decision = DecisionStep::new(market_fact_ids.clone(), items.clone())
        .map_err(|error| refused("DECISION_STEP_REFUSED", error))?;
    let mut tape: Vec<TapeLink> = Vec::with_capacity(items.len());
    let mut root_facts = market_fact_ids;
    for item in items {
        let link = match tape.last() {
            None => TapeLink::new(None, core::mem::take(&mut root_facts), item),
            Some(parent) => TapeLink::new(Some(parent.link_id.clone()), Vec::new(), item),
        };
        tape.push(link);
    }
    Ok((decision, tape))
}

#[cfg(test)]
mod tests {
    use stock_domain::candidate::CandidateId;
    use stock_domain::human::{ActionActor, ActionProvenance, EconomicBook};
    use stock_domain::market::MarketId;
    use stock_domain::numeric::{Money, Price, Qty};
    use stock_domain::scenario::{Invalidation, InvalidationKind, ScenarioCoordinates};
    use stock_execution::{AccountKey, IntentId, LotId, StrategyId, StrategyIntent, TimeInForce};
    use stock_position::{Purpose, Side};

    use super::*;
    use crate::execution::ExecutionPlan;

    const STRATEGY: &str = "S04_SWING_BREAKOUT";

    fn scenario() -> ScenarioEnvelope {
        let candidate = CandidateId::new("KRX:005930", STRATEGY, "1.0.0", "BASE", Horizon::Days, 1)
            .expect("candidate id");
        let coordinates = ScenarioCoordinates::new(
            Price::new(1_000, 0).expect("price"),
            Some(Price::new(900, 0).expect("price")),
            None,
            "await".to_string(),
            1,
        )
        .expect("coordinates");
        ScenarioEnvelope::new(
            "SCN-1".to_string(),
            1,
            candidate,
            Horizon::Days,
            String::new(),
            Vec::new(),
            coordinates,
            vec![Invalidation {
                kind: InvalidationKind::PriceStop,
                spec: "base_low".to_string(),
            }],
            "1.0.0".to_string(),
            Vec::new(),
        )
        .expect("scenario")
    }

    /// The plan the shadow adapter goldens submit, carrying `decision`.
    fn plan(decision: DecisionStep, pin: PositionPin) -> ExecutionPlan {
        let intent = StrategyIntent::new(
            IntentId::new("int-1").expect("intent id"),
            StrategyId::new(STRATEGY).expect("strategy id"),
            pin,
            Some(LotId::new("lot-1").expect("lot id")),
            AccountKey::new("KR-ACCT-1", MarketId::Kr).expect("account"),
            InstrumentId::new("KRX:005930").expect("instrument"),
            Side::Buy,
            Qty::new(10, 0).expect("qty"),
            None,
            OrderingKey {
                engine_delivery_seq: 1,
                priority_class: 0,
                source_seq: 1,
                stable_id: "int-1".to_string(),
            },
        )
        .expect("the scan's pin is accepted by the netting owner rule")
        .with_provenance(ActionProvenance {
            book: EconomicBook::Shadow,
            actor: ActionActor::Auto,
        });
        ExecutionPlan {
            intents: vec![intent],
            intent_revision: 1,
            expected_account_revision: 0,
            expected_position_revision: 0,
            purpose: Purpose::Add,
            tif: TimeInForce::Day,
            reservation_price: Price::new(1_000, 0).expect("price"),
            fee_budget: Money::new(500, 0).expect("money"),
            decision,
            price_band: None,
            session: Default::default(),
        }
    }

    /// The producer and the consumers meet: the prefix `entry_prefix` builds
    /// passes `ExecutionPlan::order`'s decision-prefix check
    /// (`execution.rs`: an entry link, no capital link, no order link), its
    /// tape links assemble into exactly that prefix, and the same prefix with
    /// a capital link already in it does not pass.
    #[test]
    fn the_scan_prefix_passes_the_execution_plan_check() {
        let scenario = scenario();
        let candidate_id = scenario.candidate_id().as_str();
        let decision_id = entry_decision_id(candidate_id, 5);
        assert_eq!(
            decision_id,
            "entry:KRX:005930:S04_SWING_BREAKOUT@1.0.0:BASE:DAYS:1@5"
        );
        let fact = EventId::new("fact:kr-m15:KRX:005930:5:0:ab").expect("fact id");
        let mut cursor = 41;
        let (decision, links) = entry_prefix(
            vec![fact.clone()],
            entry_links(candidate_id, &scenario, 5),
            &"a".repeat(64),
            7,
            &mut cursor,
        )
        .expect("prefix");
        assert_eq!(cursor, 44);
        assert_eq!(
            decision.item(StepKind::EntryPmIntent).map(StepItem::id),
            Some(decision_id.as_str())
        );
        assert_eq!(
            stock_runtime::tape::assemble_paths(&links).expect("assemble"),
            std::slice::from_ref(&decision)
        );
        let pin = PositionPin::new(
            STRATEGY.to_string(),
            "b".repeat(64),
            "1.0.0".to_string(),
            scenario.scenario_id().to_string(),
            scenario.revision(),
            "1.0.0".to_string(),
            decision_id.clone(),
            STRATEGY.to_string(),
        )
        .expect("pin");
        assert!(plan(decision.clone(), pin.clone()).order().is_ok());

        let mut items: Vec<StepItem> = StepKind::ALL
            .into_iter()
            .filter_map(|kind| decision.item(kind).cloned())
            .collect();
        items.push(
            StepItem::new(
                StepKind::CapitalDecision,
                "capital-1",
                "a".repeat(64),
                OrderingKey {
                    engine_delivery_seq: 45,
                    priority_class: 2,
                    source_seq: 7,
                    stable_id: "capital-1".to_string(),
                },
                Vec::new(),
            )
            .expect("capital link"),
        );
        let with_capital = DecisionStep::new(vec![fact], items).expect("causal step");
        assert!(plan(with_capital, pin).order().is_err());
    }

    /// 2026-09-21 (Monday) 09:00 KST, the regular open.
    const MONDAY_OPEN: i64 = 1_789_948_800_000_000_000;
    const HOUR: i64 = 3_600_000_000_000;

    /// Monday 2026-09-21 through Friday 09-25 open, the weekend around them
    /// closed, nothing known past Sunday 09-27.
    fn kr_week() -> stock_data::calendar::TradingDaySet {
        let date = |text: &str| text.parse().expect("date");
        let open = [
            "2026-09-21",
            "2026-09-22",
            "2026-09-23",
            "2026-09-24",
            "2026-09-25",
        ]
        .into_iter()
        .map(date)
        .collect();
        stock_data::calendar::TradingDaySet::kr(
            open,
            (date("2026-09-19"), date("2026-09-27")),
            "scan-unit",
        )
        .expect("calendar")
    }

    /// Whether a regular session opened between two instants — the
    /// conversion the intraday reset rests on (C12 amendment): an open after
    /// the first instant and not after the second; an instant at the open
    /// belongs to that session; a day the calendar does not know leaves it
    /// unknown.
    #[test]
    fn a_session_opens_between_two_instants_only_after_the_first() {
        let calendar = kr_week();
        let opened = |from, to| session_opened(&calendar, MarketId::Kr, from, to);
        assert_eq!(opened(MONDAY_OPEN - 1, MONDAY_OPEN), Some(true));
        assert_eq!(opened(MONDAY_OPEN, MONDAY_OPEN + HOUR), Some(false));
        let friday_close = MONDAY_OPEN + 4 * 24 * HOUR + 6 * HOUR + HOUR / 2;
        assert_eq!(opened(friday_close, friday_close + 3 * 24 * HOUR), None);
    }

    fn fact(values: &[(&str, i64)]) -> NormalizedFact {
        NormalizedFact {
            provider: stock_provider::orchestrator::registry::ProviderId::new("P")
                .expect("provider"),
            route: "r".to_string(),
            instrument: "KRX:005930".to_string(),
            market: MarketId::Kr,
            occurred_at_ns: 1,
            available_at_ns: 1,
            ingested_at_ns: 1,
            revision: 0,
            quality: Quality::Healthy,
            values: values
                .iter()
                .map(|(name, raw)| ((*name).to_string(), Fixed::new(*raw, 0).expect("fixed")))
                .collect(),
            codes: BTreeMap::new(),
            flags: BTreeMap::new(),
        }
    }

    /// A slot is found by name. Only a capability exactly one identifier binds
    /// to may take a fact's lone value under another key; a multi-valued fact
    /// without the key, or a capability several identifiers share, supplies
    /// nothing.
    #[test]
    fn a_slot_is_found_by_name_and_a_lone_value_serves_a_sole_identifier() {
        let zones = CapabilityId("STRUCTURE.ZONES".to_string());
        let feature = CapabilityId("FEATURE.sma_20".to_string());
        let trend = CapabilityId("REGIME.TREND".to_string());
        let value = |raw| Some(Value::Number(Fixed::new(raw, 0).expect("fixed")));
        assert_eq!(
            fact_value(&fact(&[("zone_hi", 7)]), "zone_hi", &zones),
            value(7)
        );
        assert_eq!(fact_value(&fact(&[("level", 7)]), "zone_hi", &zones), None);
        assert_eq!(
            fact_value(&fact(&[("value", 9)]), "sma_20", &feature),
            value(9)
        );
        assert_eq!(
            fact_value(&fact(&[("a", 1), ("b", 2)]), "sma_20", &feature),
            None
        );
        assert_eq!(
            fact_value(&fact(&[("state", 3)]), "trend_state", &trend),
            value(3)
        );
    }

    /// A categorical or boolean datum reaches its slot typed by the map that
    /// holds it — `CODE`, `BOOL` — and a lone one serves a sole identifier the
    /// same way a lone number does; a fact with a second datum beside it does
    /// not.
    #[test]
    fn a_code_or_a_flag_reaches_its_slot_typed() {
        let zones = CapabilityId("STRUCTURE.ZONES".to_string());
        let trend = CapabilityId("REGIME.TREND".to_string());
        let mut datum = fact(&[("zone_hi", 7)]);
        datum
            .codes
            .insert("zone_kind".to_string(), "BASE".to_string());
        datum.flags.insert("zone_broken".to_string(), true);
        assert_eq!(
            fact_value(&datum, "zone_kind", &zones),
            Some(Value::Code("BASE".to_string()))
        );
        assert_eq!(
            fact_value(&datum, "zone_broken", &zones),
            Some(Value::Bool(true))
        );
        assert_eq!(fact_value(&datum, "zone_lo", &zones), None);
        let mut lone = fact(&[]);
        lone.codes.insert("state".to_string(), "UP".to_string());
        assert_eq!(
            fact_value(&lone, "trend_state", &trend),
            Some(Value::Code("UP".to_string()))
        );
        let mut lone_flag = fact(&[]);
        lone_flag.flags.insert("state".to_string(), false);
        assert_eq!(
            fact_value(&lone_flag, "trend_state", &trend),
            Some(Value::Bool(false))
        );
        let mut two = lone.clone();
        two.flags.insert("stale".to_string(), true);
        assert_eq!(fact_value(&two, "trend_state", &trend), None);
    }

    /// A fact without codes or flags keeps the id it had before either map
    /// existed — the literal was computed by the code before the change, and
    /// again by an independent re-implementation of the framing — and a code
    /// or a flag is part of the datum.
    #[test]
    fn a_fact_without_codes_or_flags_keeps_its_id() {
        let mut legacy = fact(&[("close", 70_100), ("volume", 1_200)]);
        legacy.provider =
            stock_provider::orchestrator::registry::ProviderId::new("KIS_WS").expect("provider");
        legacy.route = "kr-bars".to_string();
        legacy.occurred_at_ns = 1_790_384_401_000_000_000;
        legacy.available_at_ns = 1_790_384_402_000_000_000;
        legacy.ingested_at_ns = 1_790_384_406_000_000_000;
        assert_eq!(
            fact_event_id(&legacy).expect("id").as_str(),
            "fact:kr-bars:KRX:005930:1790384401000000000:0:\
             e75361946f11975ecf442bbf024bad66b3860aa189f78e73c1f0eb998d803415"
        );
        let mut coded = legacy.clone();
        coded
            .codes
            .insert("session".to_string(), "REGULAR".to_string());
        let mut flagged = legacy.clone();
        flagged.flags.insert("halted".to_string(), false);
        let ids = [&legacy, &coded, &flagged].map(|fact| fact_event_id(fact).expect("id"));
        assert_ne!(ids[0], ids[1], "a code is part of the datum");
        assert_ne!(ids[0], ids[2], "a flag is part of the datum");
        assert_ne!(ids[1], ids[2]);
    }

    /// A fact id leaves the ingest clock out: the same datum received twice
    /// is one id, and any other field moves it.
    #[test]
    fn a_fact_id_is_the_datum_without_its_ingest_clock() {
        let first = fact(&[("zone_hi", 7)]);
        let mut later = first.clone();
        later.ingested_at_ns = 99;
        assert_eq!(
            fact_event_id(&first).expect("id"),
            fact_event_id(&later).expect("id")
        );
        let mut corrected = first.clone();
        corrected.revision = 1;
        assert_ne!(
            fact_event_id(&first).expect("id"),
            fact_event_id(&corrected).expect("id")
        );
    }

    /// Same sequence value, P4 then P2: the causal order regresses — the trap
    /// incrementing the sequence before every link avoids.
    #[test]
    fn a_shared_sequence_value_would_regress_the_prefix() {
        let key = |class: u8, id: &str| OrderingKey {
            engine_delivery_seq: 9,
            priority_class: class,
            source_seq: 1,
            stable_id: id.to_string(),
        };
        let item = |kind: StepKind, class: u8, id: &str| {
            StepItem::new(kind, id, "a".repeat(64), key(class, id), Vec::new()).expect("item")
        };
        let regressed = DecisionStep::new(
            vec![EventId::new("fact:x").expect("fact id")],
            vec![
                item(StepKind::CandidateTransition, 4, "cand"),
                item(StepKind::ScenarioRevision, 2, "scn"),
            ],
        );
        assert!(regressed.is_err());
    }

    /// `after_breakout`: an A2 (PB-BRK) pair detected at the end of day 0 trades as PB-BRK-PB
    /// once a later D1 bar closed over its entry 1,000; the detection day's own close does
    /// not count, nor does any close at or under the entry; a C2 (PB-PULL) pair never does.
    #[test]
    fn a_breakout_pair_trades_after_its_breakout_from_the_detection_on() {
        const DAY: i64 = 86_400_000_000_000;
        let p = |raw: i64| Price::new(raw, 0).expect("price");
        let bar = |day: i64, close: i64| {
            Bar::new(day * DAY, p(close), p(close), p(close), p(close), 1).expect("bar")
        };
        let detected = DAY - 1;
        let entry = p(1_000);
        let a2 = ("A2_BOX_BREAKOUT", Timing::LineCross);
        assert!(!after_breakout(
            a2.0,
            a2.1,
            entry,
            detected,
            &[bar(0, 1_050), bar(1, 1_000)]
        ));
        assert!(after_breakout(
            a2.0,
            a2.1,
            entry,
            detected,
            &[bar(0, 990), bar(1, 1_010)]
        ));
        assert!(!after_breakout(
            "C2_EMA21_PULLBACK",
            Timing::LimitAtLine,
            entry,
            detected,
            &[bar(0, 990), bar(1, 1_010)]
        ));
    }
}
